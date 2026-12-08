"""发布回归使用隔离文件、测试密钥与模拟传输，不上传或更改真实更新源。"""
import argparse
import base64
import contextlib
import hashlib
import io
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
from types import SimpleNamespace
import unittest
from unittest.mock import patch
import zipfile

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
        self.release = dict(tag_name='v1.0.12', draft=False, prerelease=False,
                            html_url='https://github.com/example/repo/releases/tag/v1.0.12',
                            assets=[dict(name=name, state='uploaded') for name in
                                    ('latest.json', Path(self.manifest['package']).name)])
        self.reference = dict(type='commit', sha='a' * 40)
        self.project_version = '1.0.12'
        environment = patch.dict(os.environ, {'GITHUB_REPOSITORY': 'example/repo'})
        environment.start()
        self.addCleanup(environment.stop)
        github = patch.object(sync_nas, 'checked', side_effect=lambda command, label:
                              ReleasePipelineTests.github_command(self, command, label))
        self.github = github.start()
        self.addCleanup(github.stop)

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
        self.assertEqual(create_release.choose_ci([dict(good, event='workflow_dispatch')], good['headSha']), 1)
        with self.assertRaises(ValueError):
            create_release.choose_ci([dict(good, event='workflow_dispatch', conclusion='failure')], good['headSha'])
        with self.assertRaises(ValueError):
            create_release.choose_ci(runs[:-1], good['headSha'])

    def test_repeated_draft_keeps_content_and_rejects_changed_notes(self):
        create_release.reconcile_manifest(self.manifest, dict(self.manifest, sig='another-signature'))
        with self.assertRaises(ValueError):
            create_release.reconcile_manifest(self.manifest, dict(self.manifest, notes='different'))

    def test_corrupt_package_never_reaches_installer_verifier(self):
        (self.source / Path(self.manifest['package']).name).write_bytes(b'corrupt')
        with patch.object(create_release, 'command') as command, self.assertRaises(ValueError):
            create_release.check_package(self.source, self.manifest, Path('verifier.dll'))
        command.assert_not_called()

    def test_build_subprocess_does_not_receive_signing_or_github_secrets(self):
        with patch.dict(os.environ, {'NASDIAG_MANIFEST_PRIVATE_KEY': 'test-secret', 'GH_TOKEN': 'test-token'}), \
             patch.object(subprocess, 'run', return_value=SimpleNamespace(returncode=0)) as run:
            create_release.command([sys.executable, 'build_release.py', '--installer'])
        environment = run.call_args.kwargs['env']
        self.assertNotIn('NASDIAG_MANIFEST_PRIVATE_KEY', environment)
        self.assertNotIn('GH_TOKEN', environment)

    def test_remote_git_uses_ephemeral_github_credentials(self):
        with patch.dict(os.environ, {'NASDIAG_MANIFEST_PRIVATE_KEY': 'test-secret', 'GH_TOKEN': 'test-token'}), \
             patch.object(subprocess, 'run', return_value=SimpleNamespace(returncode=0, stdout='')) as run:
            create_release.command(['git', 'push', 'origin', 'refs/tags/v1.0.12'])
        args = run.call_args.args[0]
        environment = run.call_args.kwargs['env']
        self.assertIn('credential.helper=!gh auth git-credential', args)
        self.assertIn('credential.helper=', args)
        self.assertNotIn('NASDIAG_MANIFEST_PRIVATE_KEY', environment)
        self.assertEqual(environment['GH_TOKEN'], 'test-token')
        self.assertEqual(environment['GIT_TERMINAL_PROMPT'], '0')

    def github_command(self, command, label):
        if command[:3] == ['gh', 'release', 'download']:
            self.assertEqual(command[3], 'v1.0.12')
            self.assertEqual(command[command.index('--repo') + 1], 'example/repo')
            destination = Path(command[command.index('--dir') + 1])
            for name in ('latest.json', Path(self.manifest['package']).name):
                (destination / name).write_bytes((self.source / name).read_bytes())
        elif command[:2] == ['gh', 'api']:
            if '/git/ref/tags/' in command[-1]:
                return json.dumps(dict(object=self.reference))
            if '/git/tags/' in command[-1]:
                return json.dumps(dict(object=dict(type='commit', sha='a' * 40)))
            return json.dumps(self.release)
        elif command[:2] == ['git', 'show']:
            if command[-1].endswith('version.go'):
                return 'var Version = "1.0.12"'
            if command[-1].endswith('.csproj'):
                return f'<Version>{self.project_version}</Version>'
            return '隔离验收'
        elif command[:3] != ['git', 'merge-base', '--is-ancestor']:
            self.fail('unexpected command: ' + repr(command))
        return ''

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

    def test_nas_checks_candidate_before_switching_and_reuses_existing_package(self):
        with patch.object(sync_nas, 'verify', side_effect=self.verify):
            sync_nas.sync('v1.0.12', Path('verifier.dll'), self.target)
        self.assertEqual(self.phases, ['--verify-release-installer', '--verify-update-candidate', '--verify-update-source'])
        self.assertFalse(list(self.root.glob('.nasdiag-publish-*')))
        package = self.target / self.manifest['package']
        modified = package.stat().st_mtime_ns
        with patch.object(sync_nas, 'verify'):
            sync_nas.sync('v1.0.12', Path('verifier.dll'), self.target)
        self.assertEqual(package.read_bytes(), self.data)
        self.assertEqual(package.stat().st_mtime_ns, modified)
        self.assertEqual(json.loads((self.target / 'latest.json').read_text()), self.manifest)
        self.assertFalse(list(self.root.glob('.nasdiag-publish-*')))

    def test_candidate_failure_keeps_old_manifest_and_complete_package(self):
        old = dict(self.manifest, version='1.0.11')
        (self.target / 'latest.json').write_text(json.dumps(old), encoding='utf-8')
        def fail(verifier, mode, source, manifest):
            if mode == '--verify-update-candidate':
                raise RuntimeError('模拟候选包下载失败')
        with patch.object(sync_nas, 'verify', side_effect=fail), self.assertRaises(RuntimeError):
            sync_nas.sync('v1.0.12', Path('verifier.dll'), self.target)
        self.assertEqual(json.loads((self.target / 'latest.json').read_text()), old)
        self.assertEqual((self.target / self.manifest['package']).read_bytes(), self.data)
        self.assertFalse(list(self.root.glob('.nasdiag-publish-*')))

    def test_nas_rejects_downgrade_and_same_version_change(self):
        for old in (dict(self.manifest, version='1.0.13'), dict(self.manifest, notes='different')):
            with self.subTest(version=old['version']):
                (self.target / 'latest.json').write_text(json.dumps(old), encoding='utf-8')
                with patch.object(sync_nas, 'verify'), self.assertRaises(ValueError):
                    sync_nas.sync('v1.0.12', Path('verifier.dll'), self.target)
                self.assertFalse((self.target / '1.0.12').exists())
                self.assertEqual(json.loads((self.target / 'latest.json').read_text()), old)

    def test_nas_refuses_invalid_signature_before_writing_target(self):
        self.path.write_text(json.dumps(dict(self.manifest, notes='tampered')), encoding='utf-8')
        with patch.object(sync_nas, 'verify') as verify, self.assertRaises(SystemExit):
            sync_nas.sync('v1.0.12', Path('verifier.dll'), self.target)
        verify.assert_not_called()
        self.assertEqual(list(self.target.iterdir()), [])

    def test_signed_release_uses_requested_tag_and_main_commit(self):
        destination = self.root / 'download'
        destination.mkdir()
        manifest, commit, url = sync_nas.fetch_release('v1.0.12', destination)
        self.assertEqual(manifest, self.manifest)
        self.assertEqual(commit, 'a' * 40)
        self.assertEqual(url, self.release['html_url'])
        self.assertEqual((destination / Path(manifest['package']).name).read_bytes(), self.data)
        self.assertEqual(list(self.target.iterdir()), [])

    def test_historical_project_default_drift_keeps_pe_verification(self):
        self.project_version = '1.0.9'
        with patch.object(sync_nas, 'verify') as verify:
            sync_nas.sync('v1.0.12', Path('verifier.dll'), self.target)
        self.assertEqual(verify.call_args_list[0].args[1], '--verify-release-installer')

    def test_annotated_release_tag_resolves_to_main_commit(self):
        self.reference = dict(type='tag', sha='b' * 40)
        with patch.object(sync_nas, 'verify'):
            sync_nas.sync('v1.0.12', Path('verifier.dll'), self.target)
        self.assertTrue(any('/git/tags/' in call.args[0][-1] for call in self.github.call_args_list))

    def test_draft_prerelease_and_tag_mismatch_never_write_nas(self):
        for changed in (dict(draft=True), dict(prerelease=True), dict(tag_name='v1.0.13')):
            with self.subTest(changed=changed):
                release = dict(self.release, **changed)
                with patch.object(self, 'release', release), patch.object(sync_nas, 'verify') as verify, \
                     self.assertRaisesRegex(ValueError, '非草稿正式'):
                    sync_nas.sync('v1.0.12', Path('verifier.dll'), self.target)
                verify.assert_not_called()
                self.assertEqual(list(self.target.iterdir()), [])

    def test_missing_duplicate_or_incomplete_assets_never_write_nas(self):
        assets = self.release['assets']
        for changed in ([], assets[:1], assets + assets[:1], [dict(assets[0], state='starter'), assets[1]]):
            with self.subTest(assets=changed), patch.dict(self.release, {'assets': changed}), \
                 patch.object(sync_nas, 'verify') as verify, self.assertRaisesRegex(ValueError, '唯一完整附件'):
                sync_nas.sync('v1.0.12', Path('verifier.dll'), self.target)
            verify.assert_not_called()
            self.assertEqual(list(self.target.iterdir()), [])

    def test_manifest_version_mismatch_never_writes_nas(self):
        changed = dict(self.manifest, version='1.0.13', package='1.0.13/UGREEN-NasDiag-1.0.13-Setup.exe')
        self.path.write_text(json.dumps(changed), encoding='utf-8')
        with patch.object(sync_nas, 'verify') as verify, self.assertRaisesRegex(ValueError, '版本与标签不一致'):
            sync_nas.sync('v1.0.12', Path('verifier.dll'), self.target)
        verify.assert_not_called()
        self.assertEqual(list(self.target.iterdir()), [])

    def test_corrupt_github_asset_never_writes_nas(self):
        (self.source / Path(self.manifest['package']).name).write_bytes(b'corrupt github bytes')
        with patch.object(sync_nas, 'verify') as verify, self.assertRaisesRegex(ValueError, 'GitHub 授权下载'):
            sync_nas.sync('v1.0.12', Path('verifier.dll'), self.target)
        verify.assert_not_called()
        self.assertEqual(list(self.target.iterdir()), [])

    def test_missing_read_permission_or_unmerged_tag_never_writes_nas(self):
        for failure in ('读取正式 Release', '核对标签已合入 main'):
            def denied(command, label):
                if label == failure:
                    raise RuntimeError(label + '失败，请核对 GitHub 仓库读取权限及本地 main 历史')
                return self.github_command(command, label)
            with self.subTest(phase=failure), patch.object(sync_nas, 'checked', side_effect=denied), \
                 patch.object(sync_nas, 'verify') as verify, self.assertRaises(RuntimeError):
                sync_nas.sync('v1.0.12', Path('verifier.dll'), self.target)
            verify.assert_not_called()
            self.assertEqual(list(self.target.iterdir()), [])


class NasCommandTests(unittest.TestCase):
    def test_github_read_failure_reports_action_without_authentication_output(self):
        result = SimpleNamespace(returncode=1, stdout='', stderr='private authentication output')
        with patch.object(subprocess, 'run', return_value=result), \
             self.assertRaisesRegex(RuntimeError, 'GitHub 仓库读取权限') as error:
            sync_nas.checked(['gh', 'api', 'repos/example/repo/releases/tags/v1.0.12'], '读取正式 Release')
        self.assertNotIn(result.stderr, str(error.exception))


class CreateReleaseIntegrationTests(unittest.TestCase):
    """以真实签名和文件串联草稿恢复流程；GitHub 与构建只在内存中模拟。"""
    def setUp(self):
        ReleasePipelineTests.setUp(self)
        (self.root / 'internal/buildinfo').mkdir(parents=True)
        (self.root / 'internal/buildinfo/version.go').write_text('var Version = "1.0.12"')
        (self.root / 'desktop/Ugreen.Desktop').mkdir(parents=True)
        (self.root / 'desktop/Ugreen.Desktop/Ugreen.Desktop.csproj').write_text('<Version>1.0.12</Version>')
        (self.root / 'docs/releases').mkdir(parents=True)
        (self.root / 'docs/releases/v1.0.12.md').write_text('隔离验收', encoding='utf-8')
        self.commit = 'a' * 40
        self.remote = None
        self.assets = {}
        self.mutations = []
        self.ref = ''
        self.builds = 0
        self.installer_checks = 0
        self.build_data = self.data
        self.fail_after = ''
        self.fail_before = ''
        self.fail_verify_download = False
        self.fail_installer = False
        self.ci_conclusion = 'success'
        self.candidate = 'nasdiag-release-candidate-v1.0.12.zip'
        self.package = 'UGREEN-NasDiag-1.0.12-Setup.exe'

    def test_tauri_release_uses_tauri_candidate_and_isolated_installer(self):
        native = self.root / 'desktop-tauri/src-tauri'
        native.mkdir(parents=True)
        (native / 'Cargo.toml').write_text('[package]\nversion = "1.0.12"', encoding='utf-8')
        (self.root / 'internal/buildinfo/version.go').unlink()
        self.run_publish(tauri=True)
        self.assertEqual((self.builds, self.installer_checks), (1, 1))
        self.assertTrue((self.root / 'dev-data/tauri/installer/1.0.12' / self.package).is_file())
        self.assertFalse(self.remote['draft'])

    def add_asset(self, name, content, state='uploaded'):
        self.assets[name] = content
        self.remote['assets'].append(dict(name=name, state=state))

    def checkpoint(self, label):
        if self.fail_after == label:
            self.fail_after = ''
            raise RuntimeError('模拟中断：' + label)

    def command(self, args):
        if args[:2] == ['git', 'rev-parse']:
            return self.commit
        if args[:3] == ['gh', 'run', 'list']:
            return json.dumps([dict(databaseId=123, headSha=self.commit, event='push', status='completed',
                                    conclusion=self.ci_conclusion)])
        if args[:2] == ['gh', 'api']:
            return json.dumps([[self.remote] if self.remote else []])
        if args[:2] == ['git', 'ls-remote']:
            return self.ref
        if Path(args[0]).name.lower().startswith('python') and args[1].endswith('build_release.py'):
            self.builds += 1
            output = (self.root / 'dev-data/tauri/installer/1.0.12' if '--tauri' in args else self.root / 'release')
            output.mkdir(parents=True, exist_ok=True)
            manifest = dict(self.manifest, size=len(self.build_data), sha256=hashlib.sha256(self.build_data).hexdigest())
            manifest.pop('sig_v2')
            (output / 'latest.json').write_text(json.dumps(manifest), encoding='utf-8')
            (output / self.package).write_bytes(self.build_data)
        elif Path(args[0]).name.lower().startswith('python') and Path(args[1]).name in ('verify_winui_installer.py', 'verify_tauri_installer.py'):
            self.installer_checks += 1
            if self.fail_installer:
                raise RuntimeError('模拟隔离安装验收失败')
        elif args[0] == 'dotnet':
            self.assertEqual(args[2], '--verify-release-installer')
            self.assertEqual(Path(args[3]).name, 'latest.json')
            self.assertEqual(Path(args[4]), Path(args[3]).parent / self.package)
            self.assertEqual(json.loads(Path(args[3]).read_text(encoding='utf-8'))['version'], '1.0.12')
            if self.fail_verify_download and Path(args[3]).parent.name == 'downloaded':
                raise RuntimeError('模拟最终附件 PE 验收失败')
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
            self.assertNotIn(filename, self.assets)
            if self.fail_before == 'upload:' + filename:
                self.fail_before = ''
                raise RuntimeError('模拟上传前中断')
            self.add_asset(filename, Path(args[-1]).read_bytes())
            self.mutations.append('upload:' + filename)
            self.checkpoint('upload:' + filename)
        elif args[:3] == ['gh', 'release', 'delete-asset']:
            filename = args[4]
            del self.assets[filename]
            self.remote['assets'] = [asset for asset in self.remote['assets'] if asset['name'] != filename]
            self.mutations.append('delete:' + filename)
            self.checkpoint('delete:' + filename)
        elif args[:3] == ['gh', 'release', 'edit']:
            self.remote['draft'] = False
            self.mutations.append('publish')
            self.checkpoint('publish')
        elif args[0] == 'git' and args[1] in ('tag', 'push'):
            self.mutations.append(args[1])
            if args[1] == 'push':
                self.ref = self.commit + '\trefs/tags/v1.0.12'
        else:
            self.fail('unexpected command: ' + repr(args[:3]))
        return ''

    def run_publish(self, secret=None, *, tauri=False):
        with patch.object(create_release, 'ROOT', self.root), \
             patch.object(create_release, 'command', side_effect=self.command), \
             patch.dict(os.environ, {'NASDIAG_MANIFEST_PRIVATE_KEY': self.pem if secret is None else secret,
                                     'GITHUB_OUTPUT': ''}), contextlib.redirect_stdout(io.StringIO()):
            create_release.publish(Path('verifier.dll'), tauri=tauri)

    def test_complete_flow_verifies_assets_and_retries_lost_publish_response(self):
        self.fail_after = 'publish'
        with self.assertRaisesRegex(RuntimeError, '模拟中断'):
            self.run_publish()
        self.assertEqual(self.mutations, ['tag', 'push', 'create', 'upload:' + self.candidate,
                                         'upload:' + self.package, 'upload:latest.json',
                                         'delete:' + self.candidate, 'publish'])
        self.assertFalse(self.remote['draft'])
        self.assertEqual(self.assets[self.package], self.data)
        self.assertEqual((self.builds, self.installer_checks), (1, 1))
        before = list(self.mutations)
        self.build_data = b'do not rebuild a published version'
        self.run_publish()
        self.assertEqual((self.builds, self.installer_checks), (1, 1))
        self.assertEqual(self.mutations, before)
        self.assertEqual(self.assets[self.package], self.data)

    def test_retries_reuse_original_candidate_or_complete_assets(self):
        for failure in ('upload:' + self.candidate, 'upload:' + self.package,
                        'upload:latest.json', 'delete:' + self.candidate):
            with self.subTest(failure=failure):
                # 沿同一份草稿逐段中断和恢复，避免每个阶段重新签名、叠加补丁并重复完整发布。
                self.fail_after = failure
                with self.assertRaisesRegex(RuntimeError, '模拟中断'):
                    self.run_publish()
                self.assertTrue(self.remote['draft'])
                self.build_data = b'a nondeterministic rebuild must not be used'
                self.assertEqual((self.builds, self.installer_checks), (1, 1))
                if self.package in self.assets:
                    self.assertEqual(self.assets[self.package], self.data)
        self.run_publish()
        self.assertEqual((self.builds, self.installer_checks), (1, 1))
        self.assertEqual(self.assets[self.package], self.data)
        self.assertNotIn(self.candidate, self.assets)
        self.assertFalse(self.remote['draft'])

    def test_missing_signing_secret_changes_no_remote_state(self):
        with self.assertRaisesRegex(ValueError, '尚未配置'):
            self.run_publish(secret='')
        self.assertEqual(self.mutations, [])

    def test_unsuccessful_ci_never_builds_or_changes_remote(self):
        self.ci_conclusion = 'failure'
        with self.assertRaisesRegex(ValueError, '尚无成功'):
            self.run_publish()
        self.assertEqual(self.builds, 0)
        self.assertEqual(self.mutations, [])

    def test_failed_installer_acceptance_never_creates_tag_or_draft(self):
        self.fail_installer = True
        with self.assertRaisesRegex(RuntimeError, '隔离安装验收失败'):
            self.run_publish()
        self.assertEqual((self.builds, self.installer_checks), (1, 1))
        self.assertEqual(self.mutations, [])

    def test_empty_draft_can_rebuild_before_any_candidate_or_final_upload(self):
        self.fail_before = 'upload:' + self.candidate
        with self.assertRaisesRegex(RuntimeError, '上传前中断'):
            self.run_publish()
        self.assertEqual(self.assets, {})
        self.build_data = b'new build before any release asset existed'
        self.run_publish()
        self.assertEqual(self.builds, 2)
        self.assertEqual(self.assets[self.package], self.build_data)
        self.assertEqual(self.mutations.count('tag'), 1)
        self.assertFalse(self.remote['draft'])

    def test_existing_tag_from_other_commit_is_preserved(self):
        self.ref = 'b' * 40 + '\trefs/tags/v1.0.12'
        with self.assertRaisesRegex(ValueError, '标签指向其它提交'):
            self.run_publish()
        self.assertEqual(self.mutations, [])

    def test_draft_content_conflict_is_not_overwritten(self):
        self.fail_after = 'upload:' + self.candidate
        with self.assertRaises(RuntimeError):
            self.run_publish()
        self.add_asset('latest.json', json.dumps(dict(self.manifest, notes='other content')).encode())
        before = list(self.mutations)
        with self.assertRaises((ValueError, SystemExit)):
            self.run_publish()
        self.assertEqual(self.mutations, before)

    def test_incomplete_legacy_draft_is_not_rebuilt_or_overwritten(self):
        self.remote = dict(tag_name='v1.0.12', draft=True, prerelease=False, assets=[])
        self.ref = self.commit + '\trefs/tags/v1.0.12'
        self.add_asset('latest.json', self.path.read_bytes())
        with self.assertRaisesRegex(ValueError, '候选.*缺失|缺少.*候选'):
            self.run_publish()
        self.assertEqual(self.builds, 0)
        self.assertEqual(self.mutations, [])

    def test_complete_legacy_draft_reuses_signed_assets(self):
        self.remote = dict(tag_name='v1.0.12', draft=True, prerelease=False, assets=[])
        self.ref = self.commit + '\trefs/tags/v1.0.12'
        original = self.path.read_bytes()
        self.add_asset('latest.json', original)
        self.add_asset(self.package, self.data)
        self.run_publish()
        self.assertEqual(self.assets['latest.json'], original)
        self.assertEqual(self.builds, 0)
        self.assertEqual(self.mutations, ['publish'])

    def test_incomplete_candidate_upload_stops_without_deleting(self):
        self.remote = dict(tag_name='v1.0.12', draft=True, prerelease=False, assets=[])
        self.ref = self.commit + '\trefs/tags/v1.0.12'
        self.add_asset(self.candidate, b'incomplete', state='starter')
        with self.assertRaisesRegex(ValueError, '附件.*完整|上传.*完整'):
            self.run_publish()
        self.assertEqual(self.mutations, [])
        self.assertEqual(self.builds, 0)

    def test_candidate_with_unexpected_zip_members_is_rejected(self):
        self.fail_after = 'upload:' + self.candidate
        with self.assertRaises(RuntimeError):
            self.run_publish()
        with io.BytesIO(self.assets[self.candidate]) as data:
            with zipfile.ZipFile(data, 'a') as archive:
                archive.writestr('../unexpected', b'unsafe')
            self.assets[self.candidate] = data.getvalue()
        before = list(self.mutations)
        with self.assertRaisesRegex(ValueError, '候选包'):
            self.run_publish()
        self.assertEqual(self.mutations, before)

    def test_tampered_candidate_signature_stops_before_final_upload(self):
        self.fail_after = 'upload:' + self.candidate
        with self.assertRaises(RuntimeError):
            self.run_publish()
        with zipfile.ZipFile(io.BytesIO(self.assets[self.candidate])) as old:
            manifest = json.loads(old.read('latest.json'))
            package = old.read(self.package)
        manifest['sha256'] = '0' * 64
        data = io.BytesIO()
        with zipfile.ZipFile(data, 'w') as changed:
            changed.writestr('latest.json', json.dumps(manifest))
            changed.writestr(self.package, package)
        self.assets[self.candidate] = data.getvalue()
        before = list(self.mutations)
        with self.assertRaises(SystemExit):
            self.run_publish()
        self.assertEqual(self.mutations, before)

    def test_conflicting_existing_package_is_not_overwritten(self):
        self.fail_after = 'upload:' + self.candidate
        with self.assertRaises(RuntimeError):
            self.run_publish()
        self.add_asset(self.package, b'different package')
        before = list(self.mutations)
        with self.assertRaisesRegex(ValueError, '禁止覆盖'):
            self.run_publish()
        self.assertEqual(self.mutations, before)
        self.assertEqual(self.assets[self.package], b'different package')

    def test_failed_final_verification_keeps_candidate_and_draft(self):
        self.fail_verify_download = True
        with self.assertRaisesRegex(RuntimeError, 'PE 验收失败'):
            self.run_publish()
        self.assertTrue(self.remote['draft'])
        self.assertIn(self.candidate, self.assets)
        self.assertNotIn('publish', self.mutations)
        self.fail_verify_download = False
        self.run_publish()
        self.assertEqual(self.builds, 1)
        self.assertFalse(self.remote['draft'])

    def test_newer_formal_release_prevents_latest_downgrade(self):
        self.remote = dict(tag_name='v1.0.13', draft=False, prerelease=False, assets=[])
        with self.assertRaisesRegex(ValueError, '已有更高正式版本'):
            self.run_publish()
        self.assertEqual(self.mutations, [])


if __name__ == '__main__':
    unittest.main()
