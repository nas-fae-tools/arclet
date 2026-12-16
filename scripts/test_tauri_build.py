"""统一构建入口通过一条路径生成程序、正式包和 Beta 包。"""
import os
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import build_release
from scripts import sign_manifest, tauri_build


class TauriBuildTests(unittest.TestCase):
    def test_beta_requires_the_client_identity_for_secret_and_file(self):
        from cryptography.hazmat.primitives import serialization
        from cryptography.hazmat.primitives.asymmetric import ec

        key = ec.generate_private_key(ec.SECP256R1())
        pem = key.private_bytes(serialization.Encoding.PEM, serialization.PrivateFormat.PKCS8,
                                serialization.NoEncryption()).decode()
        with tempfile.TemporaryDirectory() as folder, patch.dict(os.environ, clear=True):
            root = Path(folder) / 'source'
            path = Path(folder) / 'test.pem'
            path.write_text(pem, encoding='ascii')
            os.environ['NASDIAG_BETA_KEY_PATH'] = str(path)
            for material in (pem, ''):
                with self.assertRaisesRegex(RuntimeError, '不匹配'):
                    tauri_build.beta_signing_key(root, material)
                public = sign_manifest.public_key_base64(key)
                with patch.object(sign_manifest, 'beta_public_key', return_value=public):
                    loaded = tauri_build.beta_signing_key(root, material)
                    self.assertEqual(sign_manifest.public_key_base64(loaded), public)
            os.environ['GITHUB_ACTIONS'] = 'true'
            with self.assertRaisesRegex(RuntimeError, 'NASDIAG_BETA_PRIVATE_KEY'):
                tauri_build.beta_signing_key(root, '')

    def test_version_mismatch_stops_before_dependency_restore(self):
        with tempfile.TemporaryDirectory() as folder:
            project = Path(folder) / 'desktop-tauri'
            native = project / 'src-tauri'
            native.mkdir(parents=True)
            (native / 'Cargo.toml').write_text('[package]\nversion="1.2.3"')
            (native / 'tauri.conf.json').write_text('{"version":"1.2.3"}')
            (project / 'package.json').write_text('{"version":"1.2.2"}')
            with self.assertRaisesRegex(RuntimeError, 'package.json'):
                tauri_build.project_version(project)

    def test_prepare_keeps_unchanged_sprite_and_refreshes_edited_symbols(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            prototype = root / 'desktop-tauri/prototype'
            (prototype / 'assets').mkdir(parents=True)
            (root / 'desktop-tauri/frontend/assets').mkdir(parents=True)
            (prototype / 'styles.css').touch()
            page = prototype / 'index.html'
            page.write_text('<svg class="symbols">old</svg>')
            tauri_build.prepare(root)
            sprite = root / 'dev-data/tauri/web/assets/symbols.svg'
            import os
            os.utime(sprite, (1000000000, 1000000000))
            tauri_build.prepare(root)
            self.assertEqual(sprite.stat().st_mtime, 1000000000)
            page.write_text('<svg class="symbols">new</svg>')
            tauri_build.prepare(root)
            self.assertEqual(sprite.read_text(), '<svg class="symbols">new</svg>')

    def test_default_and_compatibility_alias(self):
        for options in ([], ['--tauri', '--no-deploy']):
            with patch.object(sys, 'argv', ['build_release.py', *options]), \
                 patch.object(build_release, 'build_tauri') as build:
                build_release.build()
            build.assert_called_once_with(build_release.ROOT, installer=False, release_notes='', beta=None)

    def test_installer_and_beta(self):
        for options, beta in (([], None), (['--beta', '2'], 2)):
            arguments = ['build_release.py', '--installer', '--release-notes', '@notes.md', *options]
            with patch.object(sys, 'argv', arguments), patch.object(build_release, 'build_tauri') as build:
                build_release.build()
            build.assert_called_once_with(build_release.ROOT, installer=True, release_notes='@notes.md', beta=beta)

    def test_invalid_beta_stops_before_build(self):
        for options in (['--beta', '1'], ['--installer', '--beta', '0']):
            with patch.object(sys, 'argv', ['build_release.py', *options]), \
                 patch.object(build_release, 'build_tauri') as build, self.assertRaises(SystemExit):
                build_release.build()
            build.assert_not_called()
