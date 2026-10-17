#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""更新清单签名工具（ECDSA P-256 / SHA-256）。

发布流程：build_release.py 生成 release/latest.json 后，用私钥签名再上传；
客户端内置公钥，非 HTTPS 来源（局域网 NAS）必须带签名，任何来源带签名都必须验通过。

用法：
  python scripts/sign_manifest.py keygen --key 私钥.pem
      生成密钥对；stdout 打印可直接粘贴进 UpdateClient.ManifestPublicKey 的公钥。
  python scripts/sign_manifest.py sign --key 私钥.pem --manifest release/latest.json
      就地写入 "sig" 字段（签名覆盖 version/package/size/sha256/notes 的规范化文本）。
  python scripts/sign_manifest.py verify --manifest release/latest.json [--public-key <base64>]
      校验清单签名；不带 --public-key 时从客户端源码读取内置公钥。

私钥只在发布端保存，绝不入库；丢失私钥需要重新发布带新公钥的客户端版本。
"""
from __future__ import annotations

import argparse
import base64
import json
import os
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
CLIENT = ROOT / 'desktop/Ugreen.Desktop/UpdateClient.cs'
FIELDS = ('version', 'package', 'size', 'sha256', 'notes')


def canonical(manifest: dict) -> bytes:
    """与客户端 UpdateClient.CanonicalPayload 完全一致的规范化文本。"""
    missing = [key for key in FIELDS if key not in manifest]
    if missing:
        raise SystemExit(f'清单缺少字段：{", ".join(missing)}')
    parts = [str(manifest['version']), str(manifest['package']), str(manifest['size']),
             str(manifest['sha256']), str(manifest['notes'])]
    return '\n'.join(parts).encode('utf-8')


# 签名格式必须是 IEEE P1363（r‖s 各 32 字节）：.NET 的 ECDsa.VerifyData 默认按这个格式校验，
# 而 cryptography 默认输出 DER，这里统一转换，避免两端各按自己的默认值对不上。
SIGNATURE_SIZE = 32


def to_raw(der: bytes) -> bytes:
    from cryptography.hazmat.primitives.asymmetric.utils import decode_dss_signature
    r, s = decode_dss_signature(der)
    return r.to_bytes(SIGNATURE_SIZE, 'big') + s.to_bytes(SIGNATURE_SIZE, 'big')


def from_raw(raw: bytes) -> bytes:
    from cryptography.hazmat.primitives.asymmetric.utils import encode_dss_signature
    if len(raw) != SIGNATURE_SIZE * 2:
        raise SystemExit(f'签名长度应为 {SIGNATURE_SIZE * 2} 字节（P-256 的 r‖s），实际 {len(raw)}')
    return encode_dss_signature(int.from_bytes(raw[:SIGNATURE_SIZE], 'big'),
                                int.from_bytes(raw[SIGNATURE_SIZE:], 'big'))


def load_private_key(path: Path):
    try:
        from cryptography.hazmat.primitives.serialization import load_pem_private_key
    except ImportError:
        raise SystemExit('缺少 cryptography，请先运行 python scripts/dev.py setup')
    if not path.is_file():
        raise SystemExit(f'私钥不存在：{path}')
    return load_pem_private_key(path.read_bytes(), password=None)


def public_key_base64(key) -> str:
    from cryptography.hazmat.primitives import serialization
    der = key.public_key().public_bytes(serialization.Encoding.DER,
                                        serialization.PublicFormat.SubjectPublicKeyInfo)
    return base64.b64encode(der).decode('ascii')


def builtin_public_key() -> str:
    text = CLIENT.read_text(encoding='utf-8')
    match = re.search(r'ManifestPublicKey = "([A-Za-z0-9+/=]+)"', text)
    if not match:
        raise SystemExit('未能从 UpdateClient.cs 读取内置公钥')
    return match.group(1)


def keygen(args) -> None:
    from cryptography.hazmat.primitives import serialization
    from cryptography.hazmat.primitives.asymmetric import ec
    path = Path(args.key)
    if path.exists() and not args.force:
        raise SystemExit(f'私钥已存在：{path}（确要覆盖请加 --force）')
    path.parent.mkdir(parents=True, exist_ok=True)
    key = ec.generate_private_key(ec.SECP256R1())
    path.write_bytes(key.private_bytes(serialization.Encoding.PEM,
                                       serialization.PrivateFormat.PKCS8,
                                       serialization.NoEncryption()))
    print(f'私钥已写入：{path}（请离线保存，不要入库）')
    print('把下面这一行替换到 desktop/Ugreen.Desktop/UpdateClient.cs 的 ManifestPublicKey：')
    print(public_key_base64(key))


def sign(args) -> None:
    from cryptography.hazmat.primitives import hashes
    from cryptography.hazmat.primitives.asymmetric import ec
    # CI 通过受保护 Secret 提供既有私钥，仅在内存中解析，不写入产物或日志。
    key_env = getattr(args, 'key_env', None)
    if key_env:
        from cryptography.hazmat.primitives.serialization import load_pem_private_key
        material = os.environ.get(key_env, '')
        if not material:
            raise ValueError(f'缺少签名环境变量 {key_env}，请管理员完成一次性配置')
        try:
            key = load_pem_private_key(material.encode('utf-8'), password=None)
        except (ValueError, TypeError):
            raise ValueError('签名 Secret 不是有效的未加密 PEM 私钥') from None
    else:
        key = load_private_key(Path(args.key))
    if not isinstance(key, ec.EllipticCurvePrivateKey) or key.curve.name != 'secp256r1':
        raise SystemExit('私钥必须是 ECDSA P-256（secp256r1）')
    if public_key_base64(key) != builtin_public_key():
        raise ValueError('签名私钥与客户端内置公钥不匹配，拒绝修改清单')
    path = Path(args.manifest)
    manifest = json.loads(path.read_text(encoding='utf-8'))
    signature = to_raw(key.sign(canonical(manifest), ec.ECDSA(hashes.SHA256())))
    manifest['sig'] = base64.b64encode(signature).decode('ascii')
    path.write_text(json.dumps(manifest, ensure_ascii=False, indent=2) + '\n', encoding='utf-8')
    print(f'已签名：{path}（版本 {manifest["version"]}）')


def verify(args) -> None:
    from cryptography.exceptions import InvalidSignature
    from cryptography.hazmat.primitives import hashes
    from cryptography.hazmat.primitives.asymmetric import ec
    from cryptography.hazmat.primitives.serialization import load_der_public_key
    path = Path(args.manifest)
    manifest = json.loads(path.read_text(encoding='utf-8'))
    signature = manifest.get('sig')
    if not signature:
        raise SystemExit(f'清单没有 sig 字段：{path}')
    key = load_der_public_key(base64.b64decode(args.public_key or builtin_public_key()))
    try:
        key.verify(from_raw(base64.b64decode(signature)), canonical(manifest), ec.ECDSA(hashes.SHA256()))
    except InvalidSignature:
        raise SystemExit('签名校验失败')
    print(f'签名校验通过：{path}（版本 {manifest["version"]}）')


def main() -> None:
    parser = argparse.ArgumentParser(description='更新清单签名工具')
    sub = parser.add_subparsers(dest='command', required=True)
    gen = sub.add_parser('keygen', help='生成 ECDSA P-256 密钥对')
    gen.add_argument('--key', required=True, help='私钥输出路径（不要放仓库里）')
    gen.add_argument('--force', action='store_true', help='覆盖已存在的私钥')
    gen.set_defaults(func=keygen)
    sig = sub.add_parser('sign', help='给清单写入签名')
    identity = sig.add_mutually_exclusive_group(required=True)
    identity.add_argument('--key')
    identity.add_argument('--key-env', help='包含既有 PEM 私钥的环境变量名；私钥不落盘')
    sig.add_argument('--manifest', required=True)
    sig.set_defaults(func=sign)
    ver = sub.add_parser('verify', help='校验清单签名')
    ver.add_argument('--manifest', required=True)
    ver.add_argument('--public-key', default='', help='Base64 公钥；默认用客户端内置公钥')
    ver.set_defaults(func=verify)
    args = parser.parse_args()
    args.func(args)


if __name__ == '__main__':
    sys.exit(main())
