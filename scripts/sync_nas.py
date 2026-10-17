#!/usr/bin/env python3
"""在已配置共享访问的局域网 Windows 执行端，从公网拉取已签名正式包并同步 NAS。

不需要 GitHub 下载凭据或生产签名私钥。固定使用诊断助手来源和目录；上传前验证
签名、长度、SHA-256 与 PE，安装包匿名回读成功后才原子切换清单。
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import urllib.request
import uuid

import sign_manifest
from publish_vps import validate_manifest
from publish_vps_remote import version

SOURCE = 'https://nasdiag.linyue.vip/nasdiag/'
LAN_SOURCE = 'http://192.168.101.41:8788/nasdiag/'
TARGET = Path(r'\\192.168.101.41\docker\nasdiag-updates-lan\data\nasdiag')


class NoRedirect(urllib.request.HTTPRedirectHandler):
    """发布材料只接受固定更新源，不把下载权限或信任扩展到重定向目标。"""
    def redirect_request(self, request, fp, code, msg, headers, newurl):
        raise ValueError('更新源返回重定向，停止同步并检查服务地址')


def download(url, target, limit):
    with urllib.request.build_opener(NoRedirect).open(url, timeout=30) as response, target.open('xb') as output:
        if response.status != 200:
            raise ValueError('更新源没有返回完整文件')
        size = 0
        while block := response.read(1024 * 1024):
            size += len(block)
            if size > limit:
                raise ValueError('更新源响应超过允许长度')
            output.write(block)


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
        download(SOURCE + 'latest.json', manifest_path, 256 * 1024)
        manifest = json.loads(manifest_path.read_text(encoding='utf-8'))
        name = validate_manifest(manifest)
        if manifest['version'] != tag[1:]:
            raise ValueError('公网最新版本与本次标签不同，停止同步并核对 VPS 发布结果')
        sign_manifest.verify(argparse.Namespace(manifest=str(manifest_path), public_key=''))
        package = local / name
        download(SOURCE + manifest['package'], package, manifest['size'])
        if package.stat().st_size != manifest['size'] or digest(package) != manifest['sha256'].lower():
            raise ValueError('公网安装包与清单不一致')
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
    import re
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
