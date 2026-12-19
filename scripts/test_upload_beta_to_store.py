import hashlib
import json
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import upload_beta_to_store as uploader


class UploadBetaToStoreTests(unittest.TestCase):
    def make_bundle(self, directory, **overrides):
        installer = b"synthetic-beta-installer"
        version = overrides.pop("version", "1.2.0-beta.5")
        name = f"UGREEN-NasDiag-{version}-Setup.exe"
        (directory / name).write_bytes(installer)
        manifest = {
            "version": version,
            "package": f"{version}/{name}",
            "size": len(installer),
            "sha256": hashlib.sha256(installer).hexdigest(),
            "notes": "【问题修复】\n• 合成测试说明",
            "channel": "beta",
            "sig_v2": "c3ludGhldGlj",
        }
        manifest.update(overrides)
        (directory / "latest.json").write_text(json.dumps(manifest, ensure_ascii=False), encoding="utf-8")
        return name, installer

    def test_validate_bundle_accepts_valid_beta_and_rejects_mismatch(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            name, installer = self.make_bundle(root)
            bundle = uploader.validate_bundle(root)
            self.assertEqual(bundle["version"], "1.2.0-beta.5")
            self.assertEqual(bundle["installer_name"], name)
            self.assertEqual(bundle["installer_size"], len(installer))
            boundary, body = uploader.build_multipart(bundle)
            self.assertIn(boundary.encode(), body)
            self.assertLess(body.index(b'name="metadata"'), body.index(b'name="installer"'))
            self.assertLess(body.index(b'name="installer"'), body.index(b'name="verification"'))

        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            self.make_bundle(root, channel="stable")
            with self.assertRaises(RuntimeError):
                uploader.validate_bundle(root)

        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            self.make_bundle(root, sha256="0" * 64)
            with self.assertRaises(RuntimeError):
                uploader.validate_bundle(root)

    def test_validate_store_url_requires_clean_https(self):
        self.assertEqual(uploader.validate_store_url("https://ugd.linyue.vip/"), "https://ugd.linyue.vip")
        for bad in [
            "http://ugd.linyue.vip",
            "https://user:pass@ugd.linyue.vip",
            "https://ugd.linyue.vip?x=1",
            "https://ugd.linyue.vip#frag",
        ]:
            with self.assertRaises(RuntimeError):
                uploader.validate_store_url(bad)


if __name__ == "__main__":
    unittest.main()
