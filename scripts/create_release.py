#!/usr/bin/env python3
"""确认 main 的 CI 成功后构建正式 Release；重试复用草稿中的已签名候选，不覆盖附件。

签名只使用仓库 Secret 中与客户端新签名公钥匹配的集中私钥。普通发布者不接触密钥，
也不需要输入服务器地址。工具商店通过定时检查或管理员同步获取正式附件，另行验收更新源。
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
import tomllib
import zipfile

import sign_manifest
from sign_manifest import validate_manifest, version as version_tuple

ROOT = Path(__file__).resolve().parents[1]


def command(args):
    environment = {key: value for key, value in os.environ.items() if key != 'NASDIAG_MANIFEST_PRIVATE_KEY'}
    if len(args) > 1 and Path(args[1]).name in ('build_release.py', 'verify_winui_installer.py', 'verify_tauri_installer.py'):
        # 构建与隔离安装验收不需要任何发布凭据；输出保留在 Actions 日志供排错。
        environment.pop('GH_TOKEN', None)
        # Tauri 冷构建包含 Rust 测试、Clippy 和 Release 编译。
        timeout = 3600 if '--tauri' in args else 1800
        result = subprocess.run(args, cwd=ROOT, env=environment, timeout=timeout)
        if result.returncode:
            raise RuntimeError(f'{Path(args[1]).name} 失败（退出码 {result.returncode}）；请查看构建及隔离验收日志')
        return ''
    if args[:2] in (['git', 'ls-remote'], ['git', 'push']):
        # checkout 不持久化写令牌；只有需要访问远端时交由 gh 临时提供凭据。
        args = ['git', '-c', 'credential.helper=', '-c', 'credential.helper=!gh auth git-credential', *args[1:]]
        environment['GIT_TERMINAL_PROMPT'] = '0'
    result = subprocess.run(args, cwd=ROOT, env=environment, capture_output=True, encoding='utf-8', timeout=600)
    if result.returncode:
        raise RuntimeError(f'{args[0]} 操作失败（退出码 {result.returncode}）；请检查工作流权限及网络')
    return result.stdout.strip()


def check_package(directory, manifest, verifier):
    """使用既有清单协议、完整性与生产 PE 校验，拒绝错误产品或损坏的附件。"""
    name = validate_manifest(manifest)
    package = directory / name
    with package.open('rb') as stream:
        digest = hashlib.file_digest(stream, 'sha256').hexdigest()
    if package.stat().st_size != manifest['size'] or digest != manifest['sha256'].lower():
        raise ValueError('安装包长度或 SHA-256 与清单不一致')
    sign_manifest.verify(argparse.Namespace(manifest=str(directory / 'latest.json'), public_key=''))
    command(['dotnet', str(verifier), '--verify-release-installer', str(directory / 'latest.json'), str(package)])
    return name


def choose_ci(runs, commit):
    candidates = [run for run in runs if run['headSha'] == commit and run['event'] in ('push', 'workflow_dispatch')
                  and run['status'] == 'completed' and run['conclusion'] == 'success']
    if not candidates:
        raise ValueError('当前 main 提交尚无成功的 Windows CI，请在 main 手动运行 windows-ci.yml，检查通过后重试')
    return candidates[0]['databaseId']


def reconcile_manifest(candidate, existing):
    # ECDSA 签名可随机变化；按既有五字段比较同一发布内容，保留已上传的有效签名。
    if any(candidate.get(field) != existing.get(field) for field in sign_manifest.FIELDS):
        raise ValueError('已有 Release 清单内容不同，禁止同版本覆盖；请提升版本号')


def read_manifest(directory, expected_version, expected_notes, verifier):
    path = directory / 'latest.json'
    if path.stat().st_size > 256 * 1024:
        raise ValueError('更新清单超过客户端长度限制')
    manifest = json.loads(path.read_text(encoding='utf-8'))
    if not isinstance(manifest, dict) or manifest.get('version') != expected_version or manifest.get('notes') != expected_notes:
        raise ValueError('发布清单版本或更新说明与 main 不一致')
    check_package(directory, manifest, verifier)
    return manifest


def unpack_candidate(bundle, directory, expected_version, expected_notes, verifier):
    """仅解包固定的清单和版本包，先验证签名和长度，避免草稿附件写出临时目录。"""
    name = f'UGREEN-NasDiag-{expected_version}-Setup.exe'
    directory.mkdir()
    with zipfile.ZipFile(bundle) as archive:
        entries = archive.infolist()
        if len(entries) != 2 or {item.filename for item in entries} != {'latest.json', name}:
            raise ValueError('草稿候选包必须只包含唯一清单和当前版本安装包')
        if archive.getinfo('latest.json').file_size > 256 * 1024:
            raise ValueError('草稿候选包清单超过客户端长度限制')
        (directory / 'latest.json').write_bytes(archive.read('latest.json'))
        manifest = json.loads((directory / 'latest.json').read_text(encoding='utf-8'))
        if not isinstance(manifest, dict) or manifest.get('version') != expected_version or manifest.get('notes') != expected_notes:
            raise ValueError('草稿候选包的版本或更新说明与 main 不一致')
        validate_manifest(manifest)
        sign_manifest.verify(argparse.Namespace(manifest=str(directory / 'latest.json'), public_key=''))
        if archive.getinfo(name).file_size != manifest['size']:
            raise ValueError('草稿候选包中的安装包长度与签名清单不一致')
        with archive.open(name) as source, (directory / name).open('wb') as target:
            shutil.copyfileobj(source, target)
    return read_manifest(directory, expected_version, expected_notes, verifier)


def publish(verifier, *, tauri=False):
    commit = command(['git', 'rev-parse', 'HEAD'])
    if commit != command(['git', 'rev-parse', 'origin/main']):
        raise ValueError('正式发布必须检出最新 main')
    if tauri:
        native = ROOT / 'desktop-tauri/src-tauri'
        version = tomllib.loads((native / 'Cargo.toml').read_text(encoding='utf-8'))['package']['version']
        if not re.fullmatch(r'\d+\.\d+\.\d+', version):
            raise ValueError('Tauri 正式版本须为 X.Y.Z')
    else:
        version = re.search(r'var Version = "(\d+\.\d+\.\d+)"',
                            (ROOT / 'internal/buildinfo/version.go').read_text(encoding='utf-8')).group(1)
        if f'<Version>{version}</Version>' not in (ROOT / 'desktop/Ugreen.Desktop/Ugreen.Desktop.csproj').read_text(encoding='utf-8'):
            raise ValueError('Go 与 WinUI 版本不同，请先同步版本')
    tag = 'v' + version
    notes = ROOT / 'docs/releases' / (tag + '.md')
    if not notes.is_file() or not notes.read_text(encoding='utf-8').strip():
        raise ValueError('缺少本版更新说明')
    expected_notes = notes.read_text(encoding='utf-8')
    # 先检查签名身份，避免产物下载完才发现缺少一次性配置；不生成替代密钥。
    from cryptography.hazmat.primitives.serialization import load_pem_private_key
    material = os.environ.get('NASDIAG_MANIFEST_PRIVATE_KEY', '')
    if not material:
        raise ValueError('管理员尚未配置 NASDIAG_MANIFEST_PRIVATE_KEY；日常发布者无需提供私钥')
    try:
        key = load_pem_private_key(material.encode('utf-8'), password=None)
        matches = sign_manifest.public_key_base64(key) == sign_manifest.builtin_public_key()
    except (ValueError, TypeError):
        raise ValueError('签名 Secret 格式无效，请管理员核对集中签名身份') from None
    if not matches:
        raise ValueError('签名 Secret 与客户端公钥不匹配，停止发布')
    runs = json.loads(command(['gh', 'run', 'list', '--workflow', 'windows-ci.yml', '--branch', 'main',
                              '--commit', commit, '--limit', '20',
                              '--json', 'databaseId,headSha,event,status,conclusion']))
    run_id = choose_ci(runs, commit)
    print(f'main 提交的 Windows CI 已通过：{run_id}。')
    releases = json.loads(command(['gh', 'api', '--paginate', '--slurp', 'repos/{owner}/{repo}/releases?per_page=100']))
    for page in releases:
        for published in page:
            match = re.fullmatch(r'v(\d+\.\d+\.\d+)', published['tag_name'])
            if not published['draft'] and not published['prerelease'] and match and version_tuple(match[1]) > version_tuple(version):
                raise ValueError('GitHub 已有更高正式版本，拒绝将旧版设置为最新版本')
    release = next((r for page in releases for r in page if r['tag_name'] == tag), None)
    refs = command(['git', 'ls-remote', 'origin', f'refs/tags/{tag}', f'refs/tags/{tag}^{{}}']).splitlines()
    if refs:
        tagged = next((r.split()[0] for r in refs if r.endswith('^{}')), refs[0].split()[0])
        if tagged != commit:
            raise ValueError('已有标签指向其它提交，保留历史标签；请提升版本号')
    if release and not refs:
        raise ValueError('已有 Release 但未找到对应远端标签，请先核对发布状态')
    if release and release['prerelease']:
        raise ValueError('该版本已存在预发行 Release，请使用新的正式版本号')
    name = f'UGREEN-NasDiag-{version}-Setup.exe'
    candidate_name = f'nasdiag-release-candidate-{tag}.zip'
    assets = {}
    for asset in release['assets'] if release else []:
        filename = asset['name']
        if filename not in (candidate_name, 'latest.json', name):
            continue
        if filename in assets or asset.get('state') != 'uploaded':
            raise ValueError(f'Release 附件上传未完整或名称重复：{filename}；请核对后再重试')
        assets[filename] = asset
    final_count = sum(filename in assets for filename in ('latest.json', name))
    if release and not release['draft'] and (final_count != 2 or candidate_name in assets):
        raise ValueError('正式 Release 附件不完整或仍含临时候选，请先人工核对，不自动修改已发布附件')
    if candidate_name not in assets and final_count == 1:
        raise ValueError('草稿只含部分正式附件且缺少原候选包，不能安全重建；请人工核对')
    with tempfile.TemporaryDirectory(prefix='nasdiag-release-') as temporary:
        work = Path(temporary)
        built_manifest = None
        if not assets.get(candidate_name) and final_count == 0:
            # CI 已验证同一提交；新构建仍须执行真实隔离安装验收，完成后才创建标签和草稿。
            build = [sys.executable, str(ROOT / 'build_release.py'), '--installer', '--no-deploy',
                     '--release-notes', '@' + str(notes)]
            if tauri:
                command([*build, '--tauri'])
                command([sys.executable, str(ROOT / 'scripts/verify_tauri_installer.py')])
                built = ROOT / 'dev-data/tauri/installer' / version
            else:
                command(build)
                command([sys.executable, str(ROOT / 'scripts/verify_winui_installer.py'), '--output',
                         str(ROOT / 'dev-data/release-installer')])
                built = ROOT / 'release'
            unsigned = json.loads((built / 'latest.json').read_text(encoding='utf-8'))
            if unsigned.get('version') != version or unsigned.get('notes') != expected_notes:
                raise ValueError('重新构建的版本或更新说明与 main 不一致')
            sign_manifest.sign(argparse.Namespace(manifest=str(built / 'latest.json'), key_env='NASDIAG_MANIFEST_PRIVATE_KEY'))
            built_manifest = read_manifest(built, version, expected_notes, verifier)
            bundle = work / candidate_name
            with zipfile.ZipFile(bundle, 'w', compression=zipfile.ZIP_STORED, allowZip64=True) as archive:
                archive.write(built / 'latest.json', 'latest.json')
                archive.write(built / name, name)
            if not refs:
                command(['git', 'tag', tag, commit])
                command(['git', 'push', 'origin', f'refs/tags/{tag}'])
            if not release:
                command(['gh', 'release', 'create', tag, '--verify-tag', '--draft', '--title', f'NAS诊断助手 {tag}',
                         '--notes-file', str(notes)])
            command(['gh', 'release', 'upload', tag, str(bundle)])
            assets[candidate_name] = True

        if candidate_name in assets:
            candidate_download = work / 'candidate-download'
            command(['gh', 'release', 'download', tag, '--pattern', candidate_name, '--dir', str(candidate_download)])
            directory = work / 'candidate'
            manifest = unpack_candidate(candidate_download / candidate_name, directory, version, expected_notes, verifier)
            if built_manifest is not None:
                reconcile_manifest(built_manifest, manifest)
        else:
            directory = work / 'complete'
            command(['gh', 'release', 'download', tag, '--pattern', name, '--pattern', 'latest.json', '--dir', str(directory)])
            manifest = read_manifest(directory, version, expected_notes, verifier)

        if candidate_name in assets:
            existing = work / 'existing'
            existing.mkdir()
            for filename in ('latest.json', name):
                if filename not in assets:
                    continue
                command(['gh', 'release', 'download', tag, '--pattern', filename, '--dir', str(existing)])
                if filename == 'latest.json':
                    saved = json.loads((existing / filename).read_text(encoding='utf-8'))
                    reconcile_manifest(manifest, saved)
                    sign_manifest.verify(argparse.Namespace(manifest=str(existing / filename), public_key=''))
                else:
                    with (existing / filename).open('rb') as stream:
                        digest = hashlib.file_digest(stream, 'sha256').hexdigest()
                    if (existing / filename).stat().st_size != manifest['size'] or digest != manifest['sha256'].lower():
                        raise ValueError('已有安装包与已签名候选不同，禁止覆盖')
        for filename in (name, 'latest.json'):
            if filename not in assets:
                command(['gh', 'release', 'upload', tag, str(directory / filename)])
        downloaded = work / 'downloaded'
        command(['gh', 'release', 'download', tag, '--pattern', name, '--pattern', 'latest.json', '--dir', str(downloaded)])
        verified = read_manifest(downloaded, version, expected_notes, verifier)
        reconcile_manifest(manifest, verified)
        # 最终附件已独立回读并完成签名、哈希及 PE 校验，才删除本任务的草稿候选。
        if candidate_name in assets:
            command(['gh', 'release', 'delete-asset', tag, candidate_name, '--yes'])
        if not release or release['draft']:
            command(['gh', 'release', 'edit', tag, '--draft=false', '--latest'])
    print(f'{tag} GitHub 正式 Release 已发布并完成附件回读；请核验工具商店同步结果与客户端更新源。')
    if os.environ.get('GITHUB_OUTPUT'):
        with open(os.environ['GITHUB_OUTPUT'], 'a', encoding='utf-8') as output:
            output.write(f'tag={tag}\n')


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--verifier', type=Path, required=True)
    parser.add_argument('--tauri', action='store_true')
    args = parser.parse_args()
    try:
        publish(args.verifier.resolve(), tauri=args.tauri)
    except (ValueError, OSError, RuntimeError, subprocess.TimeoutExpired, zipfile.BadZipFile) as error:
        print('正式发布未完成：' + str(error), file=sys.stderr)
        sys.exit(1)
