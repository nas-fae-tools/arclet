#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""首次迁移桥接：把已签名新版同步到旧局域网源（NAS 共享目录 / 本地目录 / UNC 路径）。

新客户端仅访问工具商店；本脚本保留供旧客户端升级及授权历史维护。

先传安装包并回读校验，最后原子替换 latest.json，
避免客户端看到尚未传完的新版本。

用法：
  python scripts/publish_lan.py --release release --target "\\\\NAS\\共享\\nasdiag-updates-lan\\data\\nasdiag"
  python scripts/publish_lan.py --release release --target D:\\nasdiag-updates\\data\\nasdiag --key 私钥.pem

--key 给定时会先就地签名 release/latest.json（等同先跑 sign_manifest.py sign）。
"""
from __future__ import annotations

import argparse
import hashlib
import json
import shutil
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / 'scripts'))


def sha256(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open('rb') as stream:
        for chunk in iter(lambda: stream.read(1 << 20), b''):
            digest.update(chunk)
    return digest.hexdigest()


def main() -> None:
    parser = argparse.ArgumentParser(description='同步更新包与清单到局域网更新源')
    parser.add_argument('--release', default=str(ROOT / 'release'), help='本地发布材料目录')
    parser.add_argument('--target', required=True, help='局域网发布目录（NAS 共享目录/UNC/本地路径）')
    parser.add_argument('--key', default='', help='私钥路径；给定时先就地签名清单')
    args = parser.parse_args()

    release = Path(args.release)
    manifest_path = release / 'latest.json'
    if not manifest_path.is_file():
        raise SystemExit(f'缺少清单：{manifest_path}（先运行 python build_release.py --installer --no-deploy）')
    if args.key:
        import sign_manifest
        sign_manifest.sign(argparse.Namespace(key=args.key, manifest=str(manifest_path)))

    manifest = json.loads(manifest_path.read_text(encoding='utf-8'))
    version = str(manifest['version'])
    import re
    if not re.fullmatch(r'(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)', version):
        raise SystemExit('版本号必须是 X.Y.Z 正式版本')
    package_name = f'UGREEN-NasDiag-{version}-Setup.exe'
    package = release / package_name
    if not package.is_file():
        raise SystemExit(f'缺少安装包：{package}')
    if manifest.get('package') != f'{version}/{package_name}':
        raise SystemExit(f"清单 package 字段应为 {version}/{package_name}，实际 {manifest.get('package')}")
    if manifest['size'] != package.stat().st_size or manifest['sha256'].lower() != sha256(package):
        raise SystemExit('清单与安装包不一致，先重新生成发布材料')
    # 发布前使用客户端内置公钥验签，拒绝无签名、错误私钥及被篡改清单。
    import sign_manifest
    sign_manifest.verify(argparse.Namespace(manifest=str(manifest_path), public_key=''))

    target = Path(args.target)
    existing_feed = target / 'latest.json'
    if existing_feed.is_file():
        previous = json.loads(existing_feed.read_text(encoding='utf-8'))
        if tuple(map(int, previous['version'].split('.'))) > tuple(map(int, version.split('.'))):
            raise SystemExit('目标已有更高版本，拒绝降级最新清单')
        if previous['version'] == version and previous['sha256'].lower() != manifest['sha256'].lower():
            raise SystemExit('同版本安装包校验值不同，必须提升版本号')
    version_dir = target / version
    final_package = version_dir / package_name
    if final_package.is_file() and sha256(final_package) != manifest['sha256'].lower():
        raise SystemExit('目标已有不同内容的同版本安装包，拒绝覆盖')
    version_dir.mkdir(parents=True, exist_ok=True)
    temporary = version_dir / (package_name + '.part')
    print(f'上传安装包 → {temporary}')
    shutil.copyfile(package, temporary)
    if sha256(temporary) != manifest['sha256'].lower():
        temporary.unlink(missing_ok=True)
        raise SystemExit('上传后校验失败，已删除临时文件')
    final_package = version_dir / package_name
    temporary.replace(final_package)
    print(f'安装包就位：{final_package}（{final_package.stat().st_size} 字节，SHA-256 已核对）')

    feed_temporary = target / 'latest.json.part'
    feed_temporary.write_text(json.dumps(manifest, ensure_ascii=False, indent=2) + '\n', encoding='utf-8')
    feed_temporary.replace(target / 'latest.json')
    print(f'清单已原子替换：{target / "latest.json"}（版本 {version}，签名已验证）')
    print('仅旧客户端配置示例：' + json.dumps({'lan_update_source': 'http://<NAS 地址>:8788/nasdiag/'}, ensure_ascii=False))
    print('新版使用 tool_store_url=http://192.168.101.104:9863；不要把旧目录地址填写为工具商店。')


if __name__ == '__main__':
    main()
