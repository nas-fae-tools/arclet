#!/usr/bin/env python3
"""在已配置共享访问的局域网 Windows 执行端，从指定 GitHub 正式 Release 同步 NAS。

使用只读 GitHub 授权，不需要生产签名私钥。固定使用诊断助手目录；上传前验证
签名、长度、SHA-256 与 PE，安装包匿名回读成功后才原子切换清单。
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
import uuid

import sign_manifest
from sign_manifest import validate_manifest, version

ROOT = Path(__file__).resolve().parents[1]
LAN_SOURCE = 'http://192.168.101.41:8788/nasdiag/'
TARGET = Path(r'\\192.168.101.41\docker\nasdiag-updates-lan\data\nasdiag')


def checked(command, label):
    result = subprocess.run(command, cwd=ROOT, capture_output=True, encoding='utf-8', errors='replace', timeout=600)
    if result.returncode:
        # 不回显认证输出或命令环境；只读凭据仅交给 GitHub CLI，不写入 NAS 或验收附件。
        raise RuntimeError(f'{label}失败（退出码 {result.returncode}），请核对 GitHub 仓库读取权限、网络及本地 main 历史')
    return result.stdout


def fetch_release(tag, directory):
    """授权下载指定正式版本，核对标签归属；不依赖公网 latest 或重新生成发布材料。"""
    if not re_tag(tag):
        raise ValueError('标签必须为 vX.Y.Z 正式版本')
    repo = os.environ.get('GITHUB_REPOSITORY') or checked(
        ['gh', 'repo', 'view', '--json', 'nameWithOwner', '--jq', '.nameWithOwner'], '读取仓库').strip()
    if not re.fullmatch(r'[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+', repo):
        raise ValueError('GitHub 仓库标识无效')
    release = json.loads(checked(['gh', 'api', f'repos/{repo}/releases/tags/{tag}'], '读取正式 Release'))
    if release['draft'] or release['prerelease'] or release['tag_name'] != tag:
        raise ValueError('只同步标签一致的非草稿正式 Release')
    reference = json.loads(checked(['gh', 'api', f'repos/{repo}/git/ref/tags/{tag}'], '读取发布标签'))['object']
    while reference['type'] == 'tag':
        reference = json.loads(checked(['gh', 'api', f'repos/{repo}/git/tags/{reference["sha"]}'], '解析发布标签'))['object']
    if reference['type'] != 'commit' or not re.fullmatch('[0-9a-f]{40}', reference['sha']):
        raise ValueError('发布标签没有指向有效提交')
    commit = reference['sha']
    checked(['git', 'merge-base', '--is-ancestor', commit, 'origin/main'], '核对标签已合入 main')
    go_version = checked(['git', 'show', f'{commit}:internal/buildinfo/version.go'], '读取 Go 版本')
    desktop_version = checked(['git', 'show', f'{commit}:desktop/Ugreen.Desktop/Ugreen.Desktop.csproj'], '读取桌面版本')
    notes = checked(['git', 'show', f'{commit}:docs/releases/{tag}.md'], '读取版本说明')
    if not notes.strip():
        raise ValueError('缺少标签对应的更新说明')
    if f'var Version = "{tag[1:]}"' in go_version:
        # 历史构建可能覆盖项目默认值，最终由生产客户端核对安装包 PE。
        declared = re.search(r'<Version>\s*([^<]+?)\s*</Version>', desktop_version)
        if not declared or declared.group(1) != tag[1:]:
            print('注意：标签源码的 WinUI 默认版本与统一版本不同；最终以安装包 PE 校验为准。')
    else:
        cargo = checked(['git', 'show', f'{commit}:desktop-tauri/src-tauri/Cargo.toml'], '读取 Tauri 版本')
        if tomllib.loads(cargo).get('package', {}).get('version') != tag[1:]:
            raise ValueError('标签与 Tauri 正式版本不一致')
    name = f'UGREEN-NasDiag-{tag[1:]}-Setup.exe'
    for filename in ('latest.json', name):
        assets = [asset for asset in release['assets'] if asset['name'] == filename and asset['state'] == 'uploaded']
        if len(assets) != 1:
            raise ValueError(f'Release 缺少唯一完整附件：{filename}，补齐后手动重试')
    checked(['gh', 'release', 'download', tag, '--repo', repo, '--pattern', 'latest.json',
             '--pattern', name, '--dir', str(directory)], '授权下载 Release 附件')
    manifest_path = directory / 'latest.json'
    if manifest_path.stat().st_size > 256 * 1024:
        raise ValueError('Release 清单超过客户端长度限制')
    manifest = json.loads(manifest_path.read_text(encoding='utf-8'))
    validate_manifest(manifest)
    if manifest['version'] != tag[1:]:
        raise ValueError('Release 清单版本与标签不一致')
    package = directory / name
    if package.stat().st_size != manifest['size'] or digest(package) != manifest['sha256'].lower():
        raise ValueError('GitHub 授权下载的安装包与清单长度或 SHA-256 不一致')
    sign_manifest.verify(argparse.Namespace(manifest=str(manifest_path), public_key=''))
    return manifest, commit, release['html_url']


def digest(path):
    with path.open('rb') as stream:
        return hashlib.file_digest(stream, 'sha256').hexdigest()


def check_destination(target, manifest):
    """每次切换前重新检查现有版本，保留同版本内容和更高版本。"""
    current = target / 'latest.json'
    package = target / manifest['package']
    for path in (current, package.parent, package):
        if path.is_symlink() or path.is_junction():
            raise ValueError('NAS 发布目标含链接，停止同步')
    if current.exists():
        previous = json.loads(current.read_text(encoding='utf-8'))
        if version(previous['version']) > version(manifest['version']):
            raise ValueError('NAS 已有更高版本，拒绝降级')
        if previous['version'] == manifest['version']:
            if any(previous.get(field) != manifest.get(field) for field in sign_manifest.FIELDS):
                raise ValueError('NAS 同版本内容不同，拒绝覆盖')
    if package.exists() and (package.stat().st_size != manifest['size'] or digest(package) != manifest['sha256'].lower()):
        raise ValueError('NAS 已有不同内容的同版本安装包，拒绝覆盖')


def verify(verifier, mode, source, manifest):
    subprocess.run(['dotnet', str(verifier), mode, source, str(manifest)], check=True, timeout=660)


def sync(tag, verifier, target=TARGET):
    if not re_tag(tag):
        raise ValueError('正式标签必须为 vX.Y.Z')
    if not target.is_dir():
        raise ValueError('NAS 发布目录不可访问；请管理员配置局域网执行端的共享权限，无需发布者输入密码')
    if target.is_symlink() or target.is_junction():
        raise ValueError('NAS 发布根不能是链接')
    with tempfile.TemporaryDirectory(prefix='nasdiag-sync-') as temporary:
        local = Path(temporary)
        manifest_path = local / 'latest.json'
        manifest, _, _ = fetch_release(tag, local)
        name = Path(manifest['package']).name
        package = local / name
        verify(verifier, '--verify-release-installer', str(manifest_path), package)
        check_destination(target, manifest)
        directory = target / manifest['version']
        if directory.is_symlink() or directory.is_junction():
            raise ValueError('NAS 版本目录不能是链接')
        directory.mkdir(exist_ok=True)
        # 暂存放在公开产品根外的同一共享目录中，避免 UGLink 分享列出半包。
        staging = target.parent / ('.nasdiag-publish-' + uuid.uuid4().hex)
        staging.mkdir()
        try:
            staged_package = staging / name
            shutil.copyfile(package, staged_package)
            if staged_package.stat().st_size != manifest['size'] or digest(staged_package) != manifest['sha256'].lower():
                raise ValueError('NAS 暂存安装包回读校验失败')
            destination = directory / name
            if not destination.exists():
                # Windows rename 在目标已存在时失败，不覆盖并发发布或历史安装包。
                staged_package.rename(destination)
            verify(verifier, '--verify-update-candidate', LAN_SOURCE, manifest_path)
            staged_manifest = staging / 'latest.json'
            shutil.copyfile(manifest_path, staged_manifest)
            check_destination(target, manifest)
            os.replace(staged_manifest, target / 'latest.json')
            verify(verifier, '--verify-update-source', LAN_SOURCE, manifest_path)
        finally:
            for filename in (name, 'latest.json'):
                (staging / filename).unlink(missing_ok=True)
            staging.rmdir()
    print(f'NAS {tag} 已同步；候选包及真实 LAN 更新源均通过生产客户端下载验收。')


def re_tag(tag):
    return bool(re.fullmatch(r'v(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)', tag))


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--tag', required=True)
    parser.add_argument('--verifier', type=Path, required=True)
    args = parser.parse_args()
    try:
        if sys.platform != 'win32':
            raise ValueError('NAS 同步执行端须为 Windows，以完成生产客户端 PE 和 LAN 验收')
        sync(args.tag, args.verifier.resolve())
    except (OSError, ValueError, RuntimeError, subprocess.SubprocessError) as error:
        print('NAS 同步未完成：' + str(error), file=sys.stderr)
        sys.exit(1)
