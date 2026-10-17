#!/usr/bin/env python3
"""由受维护 main 的成功 CI 产物创建正式 Release；重试复用已有附件，不重建或覆盖。

签名只使用仓库 Secret 中与客户端新签名公钥匹配的集中私钥。普通发布者不接触密钥，
也不需要输入服务器地址。VPS 与 NAS 同步由调用工作流串联，分端结果分别记录。
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile

import sign_manifest
from publish_vps import validate_manifest
from publish_vps_remote import version as version_tuple

ROOT = Path(__file__).resolve().parents[1]


def command(args):
    environment = {key: value for key, value in os.environ.items() if key != 'NASDIAG_MANIFEST_PRIVATE_KEY'}
    result = subprocess.run(args, cwd=ROOT, env=environment, capture_output=True, encoding='utf-8', timeout=600)
    if result.returncode:
        raise RuntimeError(f'{args[0]} 操作失败（退出码 {result.returncode}）；请检查工作流权限及网络')
    return result.stdout.strip()


def check_package(directory, manifest, verifier):
    """使用既有清单协议、完整性与生产 PE 校验，拒绝错误产品或损坏的 CI 附件。"""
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
    candidates = [run for run in runs if run['headSha'] == commit and run['event'] == 'push'
                  and run['status'] == 'completed' and run['conclusion'] == 'success']
    if not candidates:
        raise ValueError('当前 main 提交尚无成功的 Windows CI，请等待检查通过后重试')
    return candidates[0]['databaseId']


def reconcile_manifest(candidate, existing):
    # ECDSA 签名可随机变化；按既有五字段比较同一发布内容，保留已上传的有效签名。
    if any(candidate.get(field) != existing.get(field) for field in sign_manifest.FIELDS):
        raise ValueError('已有 Release 清单内容不同，禁止同版本覆盖；请提升版本号')


def publish(verifier):
    commit = command(['git', 'rev-parse', 'HEAD'])
    if commit != command(['git', 'rev-parse', 'origin/main']):
        raise ValueError('正式发布必须检出最新 main')
    version = re.search(r'var Version = "(\d+\.\d+\.\d+)"',
                        (ROOT / 'internal/buildinfo/version.go').read_text(encoding='utf-8')).group(1)
    tag = 'v' + version
    if f'<Version>{version}</Version>' not in (ROOT / 'desktop/Ugreen.Desktop/Ugreen.Desktop.csproj').read_text(encoding='utf-8'):
        raise ValueError('Go 与 WinUI 版本不同，请先同步版本')
    notes = ROOT / 'docs/releases' / (tag + '.md')
    if not notes.is_file() or not notes.read_text(encoding='utf-8').strip():
        raise ValueError('缺少本版更新说明')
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
                              '--event', 'push', '--commit', commit, '--limit', '20',
                              '--json', 'databaseId,headSha,event,status,conclusion']))
    run_id = choose_ci(runs, commit)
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
    with tempfile.TemporaryDirectory(prefix='nasdiag-release-') as temporary:
        work = Path(temporary)
        command(['gh', 'run', 'download', str(run_id), '--name', 'windows-release-candidate', '--dir', str(work / 'ci')])
        manifests = list((work / 'ci').rglob('latest.json'))
        if len(manifests) != 1:
            raise ValueError('CI 产物中没有唯一更新清单')
        directory = manifests[0].parent
        manifest = json.loads(manifests[0].read_text(encoding='utf-8'))
        if manifest.get('version') != version:
            raise ValueError('CI 产物版本与 main 不一致')
        sign_manifest.sign(argparse.Namespace(manifest=str(manifests[0]), key_env='NASDIAG_MANIFEST_PRIVATE_KEY'))
        manifest = json.loads(manifests[0].read_text(encoding='utf-8'))
        name = check_package(directory, manifest, verifier)
        assets = {a['name']: a for a in release['assets']} if release else {}
        if release and release['prerelease']:
            raise ValueError('该版本已存在预发行 Release，请使用新的正式版本号')
        existing = work / 'existing'
        existing.mkdir()
        for filename in ('latest.json', name):
            if filename not in assets:
                if release and not release['draft']:
                    raise ValueError('正式 Release 缺少附件，禁止将不完整发布当作成功')
                continue
            command(['gh', 'release', 'download', tag, '--pattern', filename, '--dir', str(existing)])
            if filename == 'latest.json':
                saved = json.loads((existing / filename).read_text(encoding='utf-8'))
                reconcile_manifest(manifest, saved)
                sign_manifest.verify(argparse.Namespace(manifest=str(existing / filename), public_key=''))
                manifests[0].write_bytes((existing / filename).read_bytes())
            else:
                with (existing / filename).open('rb') as stream:
                    digest = hashlib.file_digest(stream, 'sha256').hexdigest()
                if (existing / filename).stat().st_size != manifest['size'] or digest != manifest['sha256']:
                    raise ValueError('已有安装包与 CI 产物不同，禁止覆盖')
        if not refs:
            command(['git', 'tag', tag, commit])
            command(['git', 'push', 'origin', f'refs/tags/{tag}'])
        if not release:
            command(['gh', 'release', 'create', tag, '--verify-tag', '--draft', '--title', f'NAS诊断助手 {tag}',
                     '--notes-file', str(notes)])
        for filename in (name, 'latest.json'):
            if filename not in assets:
                command(['gh', 'release', 'upload', tag, str(directory / filename)])
        downloaded = work / 'downloaded'
        command(['gh', 'release', 'download', tag, '--pattern', name, '--pattern', 'latest.json', '--dir', str(downloaded)])
        check_package(downloaded, json.loads((downloaded / 'latest.json').read_text(encoding='utf-8')), verifier)
        if not release or release['draft']:
            command(['gh', 'release', 'edit', tag, '--draft=false', '--latest'])
    print(f'{tag} GitHub 正式 Release 已发布并完成附件回读；后续分端同步由工作流继续执行。')
    if os.environ.get('GITHUB_OUTPUT'):
        with open(os.environ['GITHUB_OUTPUT'], 'a', encoding='utf-8') as output:
            output.write(f'tag={tag}\n')


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--verifier', type=Path, required=True)
    args = parser.parse_args()
    try:
        publish(args.verifier.resolve())
    except (ValueError, OSError, RuntimeError, subprocess.TimeoutExpired) as error:
        print('正式发布未完成：' + str(error), file=sys.stderr)
        sys.exit(1)
