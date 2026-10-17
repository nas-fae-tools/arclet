"""发布回归使用隔离文件、测试密钥与模拟传输，不上传或更改真实更新源。"""
import argparse
import base64
import contextlib
import hashlib
import io
import json
import os
from pathlib import Path
import shutil
import tempfile
import unittest
from unittest.mock import patch

from cryptography.hazmat.primitives import serialization
from cryptography.hazmat.primitives.asymmetric import ec

import create_release
import sign_manifest
import sync_nas


class ReleasePipelineTests(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory(prefix='nasdiag-pipeline-test-')
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name)
        self.source = self.root / 'source'
        self.source.mkdir()
        self.target = self.root / 'nas'
        self.target.mkdir()
        self.key = ec.generate_private_key(ec.SECP256R1())
        self.pem = self.key.private_bytes(serialization.Encoding.PEM, serialization.PrivateFormat.PKCS8,
                                          serialization.NoEncryption()).decode()
        self.data = b'isolated installer fixture'
        self.manifest = dict(version='1.0.12', package='1.0.12/UGREEN-NasDiag-1.0.12-Setup.exe',
                             size=len(self.data), sha256=hashlib.sha256(self.data).hexdigest(), notes='隔离验收')
        self.path = self.source / 'latest.json'
        self.path.write_text(json.dumps(self.manifest), encoding='utf-8')
        self.public = patch.object(sign_manifest, 'builtin_public_key', return_value=sign_manifest.public_key_base64(self.key))
        self.public.start()
        self.addCleanup(self.public.stop)
        with patch.dict(os.environ, {'TEST_SIGNING_KEY': self.pem}), contextlib.redirect_stdout(io.StringIO()):
            sign_manifest.sign(argparse.Namespace(key_env='TEST_SIGNING_KEY', manifest=str(self.path)))
        self.manifest = json.loads(self.path.read_text(encoding='utf-8'))
        (self.source / Path(self.manifest['package']).name).write_bytes(self.data)
        self.phases = []

    def test_environment_signing_matches_client_and_does_not_write_key(self):
        sign_manifest.verify(argparse.Namespace(manifest=str(self.path), public_key=''))
        self.assertIn('sig_v2', self.manifest)
        self.assertNotIn('sig', self.manifest)
        self.assertEqual(len(list(self.source.iterdir())), 2)
        self.assertNotIn('PRIVATE KEY', self.path.read_text(encoding='utf-8'))

    def test_legacy_signature_keeps_its_own_identity_during_migration(self):
        from cryptography.hazmat.primitives import hashes
        legacy_key = ec.generate_private_key(ec.SECP256R1())
        legacy = dict(self.manifest)
        del legacy['sig_v2']
        legacy['sig'] = base64.b64encode(sign_manifest.to_raw(legacy_key.sign(
            sign_manifest.canonical(legacy), ec.ECDSA(hashes.SHA256())))).decode()
        self.path.write_text(json.dumps(legacy), encoding='utf-8')
        def public_key(legacy=False):
            return sign_manifest.public_key_base64(legacy_key if legacy else self.key)
        with patch.object(sign_manifest, 'builtin_public_key', side_effect=public_key):
            sign_manifest.verify(argparse.Namespace(manifest=str(self.path), public_key=''))
            with patch.dict(os.environ, {'TEST_SIGNING_KEY': self.pem}):
                sign_manifest.sign(argparse.Namespace(key_env='TEST_SIGNING_KEY', manifest=str(self.path)))
            signed = json.loads(self.path.read_text(encoding='utf-8'))
            self.assertEqual(signed['sig'], legacy['sig'])
            self.assertIn('sig_v2', signed)
            sign_manifest.verify(argparse.Namespace(manifest=str(self.path), public_key=''))
            for field in ('sig', 'sig_v2'):
                changed = dict(signed)
                changed[field] = base64.b64encode(b'\0' * 64).decode()
                self.path.write_text(json.dumps(changed), encoding='utf-8')
                with self.assertRaises(SystemExit):
                    sign_manifest.verify(argparse.Namespace(manifest=str(self.path), public_key=''))

    def test_missing_or_wrong_signing_key_preserves_manifest(self):
        before = self.path.read_bytes()
        wrong = ec.generate_private_key(ec.SECP256R1()).private_bytes(
            serialization.Encoding.PEM, serialization.PrivateFormat.PKCS8, serialization.NoEncryption()).decode()
        for material in ('', 'invalid', wrong):
            with self.subTest(material='empty' if not material else 'invalid-or-wrong'), \
                 patch.dict(os.environ, {'TEST_SIGNING_KEY': material}), self.assertRaises(ValueError):
                sign_manifest.sign(argparse.Namespace(key_env='TEST_SIGNING_KEY', manifest=str(self.path)))
            self.assertEqual(self.path.read_bytes(), before)

    def test_select_only_successful_main_commit_ci(self):
        good = dict(databaseId=1, headSha='a' * 40, event='push', status='completed', conclusion='success')
        runs = [dict(good, databaseId=2, event='pull_request'), dict(good, databaseId=3, conclusion='failure'),
                dict(good, databaseId=4, headSha='b' * 40), good]
        self.assertEqual(create_release.choose_ci(runs, good['headSha']), 1)
        with self.assertRaises(ValueError):
            create_release.choose_ci(runs[:-1], good['headSha'])

    def test_repeated_draft_keeps_content_and_rejects_changed_notes(self):
        create_release.reconcile_manifest(self.manifest, dict(self.manifest, sig='another-signature'))
        with self.assertRaises(ValueError):
            create_release.reconcile_manifest(self.manifest, dict(self.manifest, notes='different'))

    def test_installer_verifier_receives_manifest_before_package(self):
        with patch.object(create_release, 'command') as command:
            create_release.check_package(self.source, self.manifest, Path('verifier.dll'))
        args = command.call_args.args[0]
        self.assertEqual(args[2], '--verify-release-installer')
        self.assertEqual(args[3], str(self.path))
        self.assertEqual(args[4], str(self.source / Path(self.manifest['package']).name))

    def test_corrupt_package_never_reaches_installer_verifier(self):
        (self.source / Path(self.manifest['package']).name).write_bytes(b'corrupt')
        with patch.object(create_release, 'command') as command, self.assertRaises(ValueError):
            create_release.check_package(self.source, self.manifest, Path('verifier.dll'))
        command.assert_not_called()

    def download(self, url, target, limit):
        content = (self.path if url.endswith('latest.json') else self.source / Path(self.manifest['package']).name).read_bytes()
        self.assertLessEqual(len(content), limit)
        target.write_bytes(content)

    def verify(self, verifier, mode, source, manifest):
        self.phases.append(mode)
        if mode == '--verify-release-installer':
            self.assertEqual(json.loads(Path(source).read_text(encoding='utf-8')), self.manifest)
            self.assertEqual(Path(manifest).read_bytes(), self.data)
        else:
            self.assertEqual((self.target / self.manifest['package']).read_bytes(), self.data)
            if mode == '--verify-update-candidate':
                self.assertFalse((self.target / 'latest.json').exists())
            else:
                self.assertEqual(json.loads((self.target / 'latest.json').read_text(encoding='utf-8')), self.manifest)

    def test_nas_checks_candidate_before_switching_manifest(self):
        with patch.object(sync_nas, 'download', side_effect=self.download), \
             patch.object(sync_nas, 'verify', side_effect=self.verify):
            sync_nas.sync('v1.0.12', Path('verifier.dll'), self.target)
        self.assertEqual(self.phases, ['--verify-release-installer', '--verify-update-candidate', '--verify-update-source'])
        self.assertFalse(list(self.root.glob('.nasdiag-publish-*')))

    def test_candidate_failure_keeps_old_manifest_and_complete_package(self):
        old = dict(self.manifest, version='1.0.11')
        (self.target / 'latest.json').write_text(json.dumps(old), encoding='utf-8')
        def fail(verifier, mode, source, manifest):
            if mode == '--verify-update-candidate':
                raise RuntimeError('模拟候选包下载失败')
        with patch.object(sync_nas, 'download', side_effect=self.download), \
             patch.object(sync_nas, 'verify', side_effect=fail), self.assertRaises(RuntimeError):
            sync_nas.sync('v1.0.12', Path('verifier.dll'), self.target)
        self.assertEqual(json.loads((self.target / 'latest.json').read_text()), old)
        self.assertEqual((self.target / self.manifest['package']).read_bytes(), self.data)
        self.assertFalse(list(self.root.glob('.nasdiag-publish-*')))

    def test_nas_rejects_downgrade_and_same_version_change(self):
        for old in (dict(self.manifest, version='1.0.13'), dict(self.manifest, notes='different')):
            with self.subTest(version=old['version']):
                (self.target / 'latest.json').write_text(json.dumps(old), encoding='utf-8')
                with patch.object(sync_nas, 'download', side_effect=self.download), \
                     patch.object(sync_nas, 'verify'), self.assertRaises(ValueError):
                    sync_nas.sync('v1.0.12', Path('verifier.dll'), self.target)
                self.assertFalse((self.target / '1.0.12').exists())
                self.assertEqual(json.loads((self.target / 'latest.json').read_text()), old)

    def test_nas_refuses_invalid_signature_before_downloading_package(self):
        self.path.write_text(json.dumps(dict(self.manifest, notes='tampered')), encoding='utf-8')
        with patch.object(sync_nas, 'download', side_effect=self.download) as download, \
             patch.object(sync_nas, 'verify') as verify, self.assertRaises(SystemExit):
            sync_nas.sync('v1.0.12', Path('verifier.dll'), self.target)
        self.assertEqual(download.call_count, 1)
        verify.assert_not_called()
        self.assertEqual(list(self.target.iterdir()), [])


class CreateReleaseIntegrationTests(unittest.TestCase):
    """以真实签名文件串联草稿恢复流程；GitHub 命令只在内存中模拟。"""
    def setUp(self):
        ReleasePipelineTests.setUp(self)
        (self.root / 'internal/buildinfo').mkdir(parents=True)
        (self.root / 'internal/buildinfo/version.go').write_text('var Version = "1.0.12"')
        (self.root / 'desktop/Ugreen.Desktop').mkdir(parents=True)
        (self.root / 'desktop/Ugreen.Desktop/Ugreen.Desktop.csproj').write_text('<Version>1.0.12</Version>')
        (self.root / 'docs/releases').mkdir(parents=True)
        (self.root / 'docs/releases/v1.0.12.md').write_text('Release notes')
        self.commit = 'a' * 40
        self.remote = None
        self.assets = {}
        self.mutations = []
        self.ref = ''

    def command(self, args):
        if args[:2] == ['git', 'rev-parse']:
            return self.commit
        if args[:3] == ['gh', 'run', 'list']:
            return json.dumps([dict(databaseId=123, headSha=self.commit, event='push', status='completed', conclusion='success')])
        if args[:2] == ['gh', 'api']:
            return json.dumps([[self.remote] if self.remote else []])
        if args[:2] == ['git', 'ls-remote']:
            return self.ref
        if args[:3] == ['gh', 'run', 'download']:
            shutil.copytree(self.source, Path(args[-1]) / 'release')
        elif args[0] == 'dotnet':
            self.assertEqual(args[2], '--verify-release-installer')
            self.assertEqual(json.loads(Path(args[3]).read_text(encoding='utf-8'))['version'], '1.0.12')
            self.assertEqual(Path(args[4]).read_bytes(), self.data)
        elif args[:3] == ['gh', 'release', 'download']:
            destination = Path(args[args.index('--dir') + 1])
            destination.mkdir(exist_ok=True)
            for index, argument in enumerate(args):
                if argument == '--pattern':
                    filename = args[index + 1]
                    (destination / filename).write_bytes(self.assets[filename])
        elif args[:3] == ['gh', 'release', 'create']:
            self.remote = dict(tag_name='v1.0.12', draft=True, prerelease=False, assets=[])
            self.mutations.append('create')
        elif args[:3] == ['gh', 'release', 'upload']:
            filename = Path(args[-1]).name
            self.assets[filename] = Path(args[-1]).read_bytes()
            self.mutations.append('upload:' + filename)
        elif args[:3] == ['gh', 'release', 'edit']:
            self.remote['draft'] = False
            self.mutations.append('publish')
        elif args[0] == 'git' and args[1] in ('tag', 'push'):
            self.mutations.append(args[1])
        else:
            self.fail('unexpected command: ' + repr(args[:3]))
        return ''

    def run_publish(self, secret=None):
        with patch.object(create_release, 'ROOT', self.root), \
             patch.object(create_release, 'command', side_effect=self.command), \
             patch.dict(os.environ, {'NASDIAG_MANIFEST_PRIVATE_KEY': self.pem if secret is None else secret,
                                     'GITHUB_OUTPUT': ''}), contextlib.redirect_stdout(io.StringIO()):
            create_release.publish(Path('verifier.dll'))

    def test_complete_flow_checks_downloaded_assets_before_publication(self):
        self.run_publish()
        self.assertEqual(self.mutations, ['tag', 'push', 'create', 'upload:UGREEN-NasDiag-1.0.12-Setup.exe',
                                         'upload:latest.json', 'publish'])
        self.assertFalse(self.remote['draft'])
        self.assertEqual(self.assets['UGREEN-NasDiag-1.0.12-Setup.exe'], self.data)

    def test_partial_draft_reuses_existing_signed_manifest(self):
        original = self.path.read_bytes()
        self.remote = dict(tag_name='v1.0.12', draft=True, prerelease=False, assets=[dict(name='latest.json')])
        self.assets['latest.json'] = original
        self.ref = self.commit + '\trefs/tags/v1.0.12'
        self.run_publish()
        self.assertEqual(self.assets['latest.json'], original)
        self.assertEqual(self.mutations, ['upload:UGREEN-NasDiag-1.0.12-Setup.exe', 'publish'])

    def test_missing_signing_secret_changes_no_remote_state(self):
        with self.assertRaisesRegex(ValueError, '尚未配置'):
            self.run_publish(secret='')
        self.assertEqual(self.mutations, [])

    def test_existing_tag_from_other_commit_is_preserved(self):
        self.ref = 'b' * 40 + '\trefs/tags/v1.0.12'
        with self.assertRaisesRegex(ValueError, '标签指向其它提交'):
            self.run_publish()
        self.assertEqual(self.mutations, [])

    def test_draft_content_conflict_is_not_overwritten(self):
        self.remote = dict(tag_name='v1.0.12', draft=True, prerelease=False, assets=[dict(name='latest.json')])
        self.assets['latest.json'] = json.dumps(dict(self.manifest, notes='other content')).encode()
        with self.assertRaisesRegex(ValueError, '禁止同版本覆盖'):
            self.run_publish()
        self.assertEqual(self.mutations, [])

    def test_newer_formal_release_prevents_latest_downgrade(self):
        self.remote = dict(tag_name='v1.0.13', draft=False, prerelease=False, assets=[])
        with self.assertRaisesRegex(ValueError, '已有更高正式版本'):
            self.run_publish()
        self.assertEqual(self.mutations, [])


if __name__ == '__main__':
    unittest.main()
