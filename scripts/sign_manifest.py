#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""更新清单签名工具（ECDSA P-256 / SHA-256）。

发布流程：build_release.py 生成 release/latest.json 后，用私钥签名再上传；
客户端内置公钥，非 HTTPS 来源（局域网 NAS）必须带签名，任何来源带签名都必须验通过。

用法：
  python scripts/sign_manifest.py keygen --key 私钥.pem
      仅在已授权的身份初始化或迁移中生成密钥对；日常发版不生成或更换身份。
  python scripts/sign_manifest.py sign --key 私钥.pem --manifest release/latest.json
      就地写入 "sig_v2" 字段（签名覆盖 version/package/size/sha256/notes 的规范化文本）。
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
PUBLIC_KEYS = ROOT / 'desktop-tauri/src-tauri/assets'
FIELDS = ('version', 'package', 'size', 'sha256', 'notes')


def version(value):
    if not isinstance(value, str) or not re.fullmatch(r'(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)', value):
        raise ValueError('版本号必须是 X.Y.Z 正式版本')
    return tuple(map(int, value.split('.')))


def validate_manifest(manifest):
    """正式发布与 NAS 同步共用清单校验；签名真实性仍由 verify 独立核对。"""
    if not isinstance(manifest, dict):
        raise ValueError('更新清单必须是 JSON 对象')
    version(manifest.get('version'))
    if manifest.get('channel') is not None:
        raise ValueError('正式发布清单不能包含测试渠道')
    name = f"UGREEN-NasDiag-{manifest['version']}-Setup.exe"
    if manifest.get('package') != f"{manifest['version']}/{name}":
        raise ValueError('清单安装包路径与版本不一致')
    if type(manifest.get('size')) is not int or manifest['size'] <= 0:
        raise ValueError('清单缺少有效的安装包长度')
    if not isinstance(manifest.get('sha256'), str) or not re.fullmatch('[0-9a-fA-F]{64}', manifest['sha256']):
        raise ValueError('清单缺少有效的 SHA-256')
    signatures = [manifest.get(field) for field in ('sig', 'sig_v2')]
    if (not isinstance(manifest.get('notes'), str)
            or not any(isinstance(value, str) and value.strip() for value in signatures)
            or any(value is not None and not isinstance(value, str) for value in signatures)):
        raise ValueError('Release 必须提供更新说明和已签名清单，请使用集中发布工作流生成最终附件')
    return name


def canonical(manifest: dict) -> bytes:
    """与 Rust 更新模块共用的规范化签名文本。"""
    missing = [key for key in FIELDS if key not in manifest]
    if missing:
        raise SystemExit(f'清单缺少字段：{", ".join(missing)}')
    parts = [str(manifest['version']), str(manifest['package']), str(manifest['size']),
             str(manifest['sha256']), str(manifest['notes'])]
    if manifest.get('channel') == 'beta':
        parts.insert(0, 'nasdiag-beta')
    return '\n'.join(parts).encode('utf-8')


# 更新协议使用 IEEE P1363（r‖s 各 32 字节），cryptography 默认输出 DER。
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


def builtin_public_key(legacy=False, release_version=None) -> str:
    if legacy:
        name = 'release-legacy.spki.b64'
    elif release_version is not None and version(release_version) >= (1, 1, 4):
        name = 'release-rotated.spki.b64'
    else:
        name = 'release-current.spki.b64'
    return (PUBLIC_KEYS / name).read_text(encoding='ascii').strip()


def beta_public_key() -> str:
    return (PUBLIC_KEYS / 'release-beta.spki.b64').read_text(encoding='ascii').strip()


def secret_key(material):
    from cryptography.hazmat.primitives.serialization import load_pem_private_key
    try:
        return load_pem_private_key(material.encode('utf-8'), password=None)
    except (ValueError, TypeError):
        raise ValueError('签名 Secret 不是有效的未加密 PEM 私钥') from None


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
    print('以下是新身份公钥；仅可用于已授权并完成兼容验证的身份迁移，不能直接覆盖现有信任身份：')
    print(public_key_base64(key))


def sign(args) -> None:
    from cryptography.hazmat.primitives import hashes
    from cryptography.hazmat.primitives.asymmetric import ec
    # CI 通过 Secret 提供集中保管的当前私钥，仅在内存中解析，不写入产物或日志。
    key_env = getattr(args, 'key_env', None)
    if key_env:
        material = os.environ.get(key_env, '')
        if not material:
            raise ValueError(f'缺少签名环境变量 {key_env}，请管理员完成一次性配置')
        key = secret_key(material)
    else:
        key = load_private_key(Path(args.key))
    if not isinstance(key, ec.EllipticCurvePrivateKey) or key.curve.name != 'secp256r1':
        raise SystemExit('私钥必须是 ECDSA P-256（secp256r1）')
    path = Path(args.manifest)
    manifest = json.loads(path.read_text(encoding='utf-8'))
    if manifest.get('channel') is not None:
        raise ValueError('正式签名工具不能给 Beta 清单签名，请通过 --beta 构建')
    if public_key_base64(key) != builtin_public_key(release_version=manifest['version']):
        raise ValueError('签名私钥与本版本内置公钥不匹配，拒绝修改清单')
    # 历史签名如仍存在，必须有效；不能给带有失效旧签名的清单再签名，使旧客户端被阻断。
    if manifest.get('sig'):
        verify_signature(manifest, 'sig', builtin_public_key(legacy=True))
    signature = to_raw(key.sign(canonical(manifest), ec.ECDSA(hashes.SHA256())))
    manifest['sig_v2'] = base64.b64encode(signature).decode('ascii')
    path.write_text(json.dumps(manifest, ensure_ascii=False, indent=2) + '\n', encoding='utf-8')
    print(f'已签名：{path}（版本 {manifest["version"]}）')


def verify_signature(manifest, field, public_key) -> None:
    """按字段固定选择签名身份；不根据清单提供的公钥扩展客户端信任。"""
    from cryptography.exceptions import InvalidSignature
    from cryptography.hazmat.primitives import hashes
    from cryptography.hazmat.primitives.asymmetric import ec
    from cryptography.hazmat.primitives.serialization import load_der_public_key
    key = load_der_public_key(base64.b64decode(public_key, validate=True))
    try:
        key.verify(from_raw(base64.b64decode(manifest[field], validate=True)), canonical(manifest), ec.ECDSA(hashes.SHA256()))
    except InvalidSignature:
        raise SystemExit('签名校验失败')


def verify(args) -> None:
    path = Path(args.manifest)
    manifest = json.loads(path.read_text(encoding='utf-8'))
    fields = [field for field in ('sig', 'sig_v2') if isinstance(manifest.get(field), str) and manifest[field].strip()]
    if any(manifest.get(field) is not None and not isinstance(manifest[field], str) for field in ('sig', 'sig_v2')):
        raise SystemExit('清单签名必须是 Base64 字符串')
    if not fields:
        raise SystemExit(f'清单没有有效签名字段：{path}')
    public = args.public_key
    if manifest.get('channel') == 'beta':
        if fields != ['sig_v2'] or not re.fullmatch(r'\d+\.\d+\.\d+-beta\.[1-9]\d*', manifest['version']):
            raise SystemExit('Beta 清单版本或签名字段无效')
        public = public or beta_public_key()
    if not public and version(manifest['version']) >= (1, 1, 4) and 'sig_v2' not in fields:
        raise SystemExit('清单缺少新发布者签名')
    for field in fields:
        verify_signature(manifest, field, public or builtin_public_key(
            legacy=field == 'sig', release_version=manifest['version']))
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
