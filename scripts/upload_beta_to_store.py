"""将本地构建并已签名的 NAS 诊断助手 Beta 产物直接上传到工具商店。"""
import argparse
import hashlib
import json
import os
import re
import sys
import urllib.error
import urllib.parse
import urllib.request
import uuid
from pathlib import Path

DEFAULT_STORE_URL = "https://ugd.linyue.vip"
BETA_VERSION = re.compile(r"^(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)-beta\.[1-9][0-9]*$")
SHA256 = re.compile(r"^[0-9a-f]{64}$")
API_KEY = re.compile(r"^[0-9a-f]{64}$")
TOOL_ID = re.compile(r"^[A-Za-z0-9_-]{1,64}$")
MAX_MANIFEST_BYTES = 512 * 1024


class NoRedirect(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, request, file, code, message, headers, new_url):
        raise RuntimeError("商店接口发生重定向，请将 TOOL_STORE_URL 配置为最终 HTTPS 根地址")


def validate_store_url(root):
    parsed = urllib.parse.urlsplit(root)
    if (
        parsed.scheme != "https"
        or not parsed.hostname
        or parsed.username is not None
        or parsed.password is not None
        or parsed.query
        or parsed.fragment
    ):
        raise RuntimeError("TOOL_STORE_URL 必须是无凭据、查询和片段的 HTTPS 根地址")
    return root.rstrip("/")


def validate_bundle(directory):
    folder = Path(directory).resolve()
    manifest_path = folder / "latest.json"
    if not manifest_path.is_file():
        raise RuntimeError(f"缺少签名清单：{manifest_path}")
    manifest_bytes = manifest_path.read_bytes()
    if len(manifest_bytes) > MAX_MANIFEST_BYTES:
        raise RuntimeError("latest.json 超过 512 KiB 限制")
    manifest = json.loads(manifest_bytes.decode("utf-8"))
    if not isinstance(manifest, dict):
        raise RuntimeError("latest.json 格式无效")
    if manifest.get("channel") != "beta":
        raise RuntimeError("仅允许上传 channel 为 beta 的签名清单")
    version = manifest.get("version")
    if not isinstance(version, str) or not BETA_VERSION.fullmatch(version):
        raise RuntimeError("Beta 版本号须为 X.Y.Z-beta.N（N 为正整数）")
    installer_name = f"UGREEN-NasDiag-{version}-Setup.exe"
    if manifest.get("package") != f"{version}/{installer_name}":
        raise RuntimeError("latest.json 的 package 字段与安装包文件名不符")
    sig = manifest.get("sig_v2")
    if not isinstance(sig, str) or not sig.strip():
        raise RuntimeError("latest.json 缺少有效的 sig_v2 签名")
    expected_size = manifest.get("size")
    expected_hash = manifest.get("sha256")
    if type(expected_size) is not int or expected_size <= 0:
        raise RuntimeError("latest.json 的 size 字段无效")
    if not isinstance(expected_hash, str) or not SHA256.fullmatch(expected_hash):
        raise RuntimeError("latest.json 的 sha256 字段无效")
    installer_path = folder / installer_name
    if not installer_path.is_file():
        raise RuntimeError(f"缺少安装包：{installer_path}")
    actual_size = installer_path.stat().st_size
    if actual_size != expected_size:
        raise RuntimeError(f"安装包大小不符：实际 {actual_size}，清单 {expected_size}")
    digest = hashlib.sha256()
    with installer_path.open("rb") as handle:
        for chunk in iter(lambda: handle.read(1024 * 1024), b""):
            digest.update(chunk)
    actual_hash = digest.hexdigest()
    if actual_hash != expected_hash:
        raise RuntimeError(f"安装包 SHA256 不符：实际 {actual_hash}，清单 {expected_hash}")
    return {
        "version": version,
        "installer_name": installer_name,
        "installer_size": actual_size,
        "installer_path": installer_path,
        "manifest_bytes": manifest_bytes,
    }


def build_multipart(bundle):
    boundary = f"nasdiag-beta-{uuid.uuid4().hex}"
    parts = []
    meta = json.dumps(
        {
            "beta": True,
            "installer_name": bundle["installer_name"],
            "installer_size": bundle["installer_size"],
        },
        ensure_ascii=False,
    ).encode("utf-8")
    parts.append(
        f"--{boundary}\r\n"
        f'Content-Disposition: form-data; name="metadata"\r\n'
        f"Content-Type: application/json\r\n\r\n".encode("utf-8")
        + meta
        + b"\r\n"
    )
    parts.append(
        f"--{boundary}\r\n"
        f'Content-Disposition: form-data; name="installer"; filename="{bundle["installer_name"]}"\r\n'
        f"Content-Type: application/octet-stream\r\n\r\n".encode("utf-8")
        + bundle["installer_path"].read_bytes()
        + b"\r\n"
    )
    parts.append(
        f"--{boundary}\r\n"
        f'Content-Disposition: form-data; name="verification"; filename="latest.json"\r\n'
        f"Content-Type: application/json\r\n\r\n".encode("utf-8")
        + bundle["manifest_bytes"]
        + b"\r\n"
    )
    parts.append(f"--{boundary}--\r\n".encode("utf-8"))
    return boundary, b"".join(parts)


def upload(store_url, tool_id, api_key, bundle, timeout=180, opener=None):
    root = validate_store_url(store_url)
    if not TOOL_ID.fullmatch(tool_id):
        raise RuntimeError("工具 ID 格式无效")
    if not API_KEY.fullmatch(api_key):
        raise RuntimeError("请通过 TOOL_STORE_API_KEY 环境变量提供 64 位十六进制 API 密钥")
    boundary, body = build_multipart(bundle)
    url = f"{root}/api/tools/{tool_id}/updates/import"
    request = urllib.request.Request(
        url,
        data=body,
        method="POST",
        headers={
            "Authorization": f"Bearer {api_key}",
            "Content-Type": f"multipart/form-data; boundary={boundary}",
            "Accept": "application/json",
        },
    )
    client = opener or urllib.request.build_opener(NoRedirect())
    try:
        with client.open(request, timeout=timeout) as response:
            payload = response.read(1024 * 1024 + 1)
    except urllib.error.HTTPError as error:
        raw = error.read(65536)
        error.close()
        detail = ""
        try:
            detail = json.loads(raw.decode("utf-8")).get("error", "")
        except Exception:
            pass
        message = f"商店拒绝上传（HTTP {error.code}）"
        if detail:
            message += f"：{detail}"
        raise RuntimeError(message) from None
    result = json.loads(payload.decode("utf-8"))
    if not isinstance(result, dict):
        raise RuntimeError("商店返回格式无效")
    return result


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--dir", required=True, help="包含安装包与 latest.json 的本地 Beta 产物目录")
    parser.add_argument(
        "--url",
        default=os.environ.get("TOOL_STORE_URL", DEFAULT_STORE_URL),
        help="工具商店 HTTPS 根地址（默认读取 TOOL_STORE_URL）",
    )
    parser.add_argument(
        "--tool-id",
        default=os.environ.get("TOOL_STORE_TOOL_ID", ""),
        help="工具商店中的 NAS 诊断助手工具 ID（默认读取 TOOL_STORE_TOOL_ID）",
    )
    parser.add_argument("--dry-run", action="store_true", help="仅做本地预检，不发送上传请求")
    args = parser.parse_args(argv)
    bundle = validate_bundle(args.dir)
    if args.dry_run:
        print(
            json.dumps(
                {
                    "ok": True,
                    "dry_run": True,
                    "version": bundle["version"],
                    "installer": bundle["installer_name"],
                    "size": bundle["installer_size"],
                },
                ensure_ascii=False,
            )
        )
        return 0
    if not args.tool_id:
        raise RuntimeError("请通过 --tool-id 或 TOOL_STORE_TOOL_ID 指定商店中的工具 ID")
    api_key = os.environ.get("TOOL_STORE_API_KEY", "").strip()
    result = upload(args.url, args.tool_id, api_key, bundle)
    print(json.dumps(result, ensure_ascii=False))
    return 0


if __name__ == "__main__":
    try:
        raise SystemExit(main())
    except RuntimeError as error:
        print(str(error), file=sys.stderr)
        raise SystemExit(1)
