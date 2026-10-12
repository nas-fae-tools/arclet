#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""VPS 上的标准库文件操作；由发布端通过 SSH 传入，不安装服务或保存凭据。

安装包用同目录硬链接原子就位且绝不覆盖，清单在文件锁内重新核对版本再替换。
所有路径只从正式版本和本次随机临时名生成，拒绝链接和发布目录之外的路径。
"""
import hashlib
import json
import os
from pathlib import Path, PurePosixPath
import re
import stat
import sys

PUBLISH_ROOT = PurePosixPath('/opt/stacks/nasdiag-updates/data/nasdiag')


def version(value):
    if not isinstance(value, str) or not re.fullmatch(r'(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)', value):
        raise ValueError('版本号必须是 X.Y.Z 正式版本')
    return tuple(map(int, value.split('.')))


def regular(path):
    """缺失文件允许后续创建；已存在的文件不得为链接、目录或特殊文件。"""
    if path.is_symlink() or (path.exists() and not stat.S_ISREG(path.stat().st_mode)):
        raise ValueError('发布文件不是普通文件，已停止操作')


def package_info(path):
    regular(path)
    if not path.exists():
        return None
    digest = hashlib.sha256()
    with path.open('rb') as content:
        for block in iter(lambda: content.read(1024 * 1024), b''):
            digest.update(block)
    return {'size': path.stat().st_size, 'sha256': digest.hexdigest()}


def read_feed(path):
    regular(path)
    if not path.exists():
        return None
    if path.stat().st_size > 256 * 1024:
        raise ValueError('现有更新清单过大，需维护者检查')
    feed = json.loads(path.read_text(encoding='utf-8'))
    if not isinstance(feed, dict):
        raise ValueError('现有更新清单不是 JSON 对象，需维护者检查')
    version(feed['version'])
    if not isinstance(feed.get('sha256'), str) or not re.fullmatch('[0-9a-fA-F]{64}', feed['sha256']):
        raise ValueError('现有清单校验值无效，需维护者检查')
    return feed


def check_previous(previous, manifest):
    if previous and previous['version'] == manifest['version'] and previous['sha256'].lower() != manifest['sha256'].lower():
        raise ValueError('同版本安装包校验值不同，必须提升版本号')


def perform(root, request):
    """操作前核对真实路径；activate 的锁覆盖最后一次版本检查与原子替换。"""
    root = Path(root).absolute()
    if not root.is_dir() or root.resolve() != root:
        raise ValueError('发布目录缺失或包含链接，请维护者检查专用目录')
    manifest = request['manifest']
    version(manifest['version'])
    name = f"UGREEN-NasDiag-{manifest['version']}-Setup.exe"
    if manifest['package'] != f"{manifest['version']}/{name}":
        raise ValueError('安装包路径与版本不一致')
    token = request['token']
    if not re.fullmatch('[0-9a-f]{32}', token):
        raise ValueError('临时文件标识无效')
    directory = root / manifest['version']
    if directory.is_symlink() or (directory.exists() and (not directory.is_dir() or directory.resolve() != directory)):
        raise ValueError('版本目录包含链接或不是目录')
    final = directory / name
    temporary = directory / f'.{name}.{token}.part'
    feed_temporary = root / f'.latest.{token}.part'
    latest = root / 'latest.json'
    expected = {'size': manifest['size'], 'sha256': manifest['sha256'].lower()}
    action = request['action']
    if action == 'inspect':
        previous = read_feed(latest)
        check_previous(previous, manifest)
        installed = package_info(final)
        if installed is not None and installed != expected:
            raise ValueError('目标已有不同内容的同版本安装包，拒绝覆盖')
        directory.mkdir(exist_ok=True, mode=0o755)
        regular(temporary)
        regular(feed_temporary)
        return {'manifest': previous, 'package': installed}
    if action == 'install':
        if package_info(temporary) != expected:
            raise ValueError('上传后安装包长度或 SHA-256 不一致，清单未切换')
        temporary.chmod(0o644)
        regular(final)
        try:
            # link 在目标已存在时失败，不会像 rename/replace 一样覆盖已发布的包。
            os.link(temporary, final)
        except FileExistsError:
            if package_info(final) != expected:
                raise ValueError('目标已有不同内容的同版本安装包，拒绝覆盖')
        temporary.unlink()
        return {'package': expected}
    if action == 'activate':
        regular(feed_temporary)
        if json.loads(feed_temporary.read_text(encoding='utf-8')) != manifest:
            raise ValueError('上传后清单与 Release 不一致，清单未切换')
        lock_path = root / '.publish.lock'
        regular(lock_path)
        with lock_path.open('a+b') as lock:
            # 生产 VPS 使用 flock；Windows 分支用于本地隔离文件回归。
            if os.name == 'nt':
                import msvcrt
                lock.seek(0)
                msvcrt.locking(lock.fileno(), msvcrt.LK_LOCK, 1)
            else:
                import fcntl
                fcntl.flock(lock, fcntl.LOCK_EX)
            previous = read_feed(latest)
            check_previous(previous, manifest)
            if package_info(final) != expected:
                raise ValueError('安装包尚未完整就位，清单未切换')
            if previous and version(previous['version']) > version(manifest['version']):
                feed_temporary.unlink()
                return {'manifest': previous, 'historical': True}
            feed_temporary.chmod(0o644)
            os.replace(feed_temporary, latest)
            return {'manifest': manifest, 'historical': False}
    if action == 'cleanup':
        for path in (temporary, feed_temporary):
            regular(path)
            path.unlink(missing_ok=True)
        return {}
    raise ValueError('未知发布操作')


if __name__ == '__main__':
    try:
        print(json.dumps(perform(PUBLISH_ROOT, json.load(sys.stdin)), ensure_ascii=True))
    except (OSError, ValueError, KeyError) as error:
        print(json.dumps({'error': str(error)}, ensure_ascii=True))
        sys.exit(1)
