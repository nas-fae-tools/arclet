"""发布回归只操作 TEMP 和模拟 Release/SSH，不连接生产服务或改用户配置。"""
from concurrent.futures import ThreadPoolExecutor
import contextlib
import hashlib
import io
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

from cryptography.hazmat.primitives import hashes
from cryptography.hazmat.primitives import serialization
from cryptography.hazmat.primitives.asymmetric import ec
from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey
import publish_vps as publisher
import publish_vps_remote as remote
import sign_manifest


class LocalPublisher:
    """用真实隔离文件操作替代 SSH；保留上传顺序及中断、损坏后的恢复行为。"""

    def __init__(self, root):
        self.root = root
        self.upload_failure = False
        self.corrupt = False

    def remote(self, action, manifest, token):
        return remote.perform(self.root, {'action': action, 'manifest': manifest, 'token': token})

    def upload(self, source, target):
        target = self.root / target.relative_to(remote.PUBLISH_ROOT)
        if self.upload_failure:
            target.write_bytes(b'partial upload')
            raise RuntimeError('模拟上传中断')
        shutil.copyfile(source, target)
        if self.corrupt and source.suffix == '.exe':
            target.write_bytes(b'corrupt package')


class PublicationTests(unittest.TestCase):
    """验证不可覆盖、不可降级、包先于清单及失败后可恢复，避免测试镜像命令文本。"""

    def setUp(self):
        temporary = tempfile.TemporaryDirectory(prefix='ugreen-publisher-tests-')
        self.addCleanup(temporary.cleanup)
        self.directory = Path(temporary.name).resolve()
        self.materials = self.directory / 'release'
        self.materials.mkdir()
        self.target = self.directory / 'vps'
        self.target.mkdir()
        self.data = b'isolated package bytes'
        self.key = ec.generate_private_key(ec.SECP256R1())
        self.manifest = self.feed('1.0.11')
        self.package = self.materials / Path(self.manifest['package']).name
        self.package.write_bytes(self.data)
        self.write_manifest()
        self.old = self.feed('1.0.7')
        (self.target / 'latest.json').write_text(json.dumps(self.old), encoding='utf-8')
        self.transport = LocalPublisher(self.target)
        self.report = {'phase': '', 'vps': {}}
        self.verified = []

    def feed(self, number):
        feed = {'version': number, 'package': f'{number}/UGREEN-NasDiag-{number}-Setup.exe',
                'size': len(self.data), 'sha256': hashlib.sha256(self.data).hexdigest(), 'notes': '隔离测试说明'}
        import base64
        feed['sig'] = base64.b64encode(sign_manifest.to_raw(self.key.sign(sign_manifest.canonical(feed), ec.ECDSA(hashes.SHA256())))).decode('ascii')
        return feed

    def write_manifest(self):
        (self.materials / 'latest.json').write_text(json.dumps(self.manifest, ensure_ascii=False), encoding='utf-8')

    def latest(self):
        return json.loads((self.target / 'latest.json').read_text(encoding='utf-8'))

    def verify(self, mode, source, path):
        expected = json.loads(path.read_text(encoding='utf-8'))
        if mode == '--verify-update-candidate':
            self.assertEqual(self.latest(), self.old)
        else:
            self.assertEqual(self.latest(), expected)
        self.assertEqual(source, publisher.SOURCE)
        self.verified.append(mode)

    def publish(self, verify=None):
        publisher.publish(self.transport, self.materials, self.manifest, verify or self.verify, self.report)

    def final_package(self, manifest=None):
        return self.target / (manifest or self.manifest)['package']

    def test_package_is_verified_before_manifest_and_real_source_afterwards(self):
        self.publish()
        self.assertEqual(self.latest(), self.manifest)
        self.assertEqual(self.final_package().read_bytes(), self.data)
        self.assertEqual(self.verified, ['--verify-update-candidate', '--verify-update-source'])
        self.assertFalse(list(self.target.rglob('*.part')))

    def test_rerun_keeps_existing_package_and_revalidates(self):
        self.publish()
        timestamp = self.final_package().stat().st_mtime_ns
        self.old = self.manifest
        self.publish()
        self.assertEqual(self.final_package().stat().st_mtime_ns, timestamp)
        self.assertEqual(len(self.verified), 4)

    def test_upload_interruption_preserves_old_feed_and_rerun_recovers(self):
        self.transport.upload_failure = True
        with self.assertRaisesRegex(RuntimeError, '上传中断'):
            self.publish()
        self.assertEqual(self.latest(), self.old)
        self.assertFalse(list(self.target.rglob('*.part')))
        self.transport.upload_failure = False
        self.publish()
        self.assertEqual(self.latest(), self.manifest)

    def test_corrupt_upload_never_activates(self):
        self.transport.corrupt = True
        with self.assertRaisesRegex(ValueError, '上传后安装包'):
            self.publish()
        self.assertEqual(self.latest(), self.old)
        self.assertFalse(self.final_package().exists())

    def test_failed_public_candidate_download_keeps_old_feed(self):
        def failure(*args):
            raise RuntimeError('模拟公网下载失败')
        with self.assertRaisesRegex(RuntimeError, '公网下载失败'):
            self.publish(failure)
        self.assertEqual(self.latest(), self.old)
        self.assertTrue(self.final_package().is_file())
        self.publish()
        self.assertEqual(self.latest(), self.manifest)

    def test_failure_after_switch_is_not_reported_as_verified_and_rerun_recovers(self):
        def failure(mode, *args):
            if mode == '--verify-update-source':
                raise RuntimeError('模拟真实清单验收失败')
        with self.assertRaisesRegex(RuntimeError, '真实清单验收失败'):
            self.publish(failure)
        self.assertEqual(self.latest(), self.manifest)
        self.assertNotEqual(self.report['vps']['status'], '通过')
        self.old = self.manifest
        self.publish()
        self.assertEqual(self.report['vps']['status'], '通过')

    def test_higher_latest_only_backfills_history(self):
        self.old = self.feed('1.0.12')
        (self.target / 'latest.json').write_text(json.dumps(self.old), encoding='utf-8')
        before = (self.target / 'latest.json').read_bytes()
        self.publish()
        self.assertEqual((self.target / 'latest.json').read_bytes(), before)
        self.assertTrue(self.final_package().is_file())
        self.assertEqual(self.report['vps']['version'], '1.0.12')

    def test_same_version_different_feed_hash_is_rejected(self):
        existing = dict(self.manifest, sha256='0' * 64)
        (self.target / 'latest.json').write_text(json.dumps(existing), encoding='utf-8')
        with self.assertRaisesRegex(ValueError, '同版本'):
            self.publish()
        self.assertEqual(self.latest(), existing)

    def test_existing_conflicting_package_is_not_overwritten(self):
        self.final_package().parent.mkdir()
        self.final_package().write_bytes(b'previous immutable package')
        with self.assertRaisesRegex(ValueError, '拒绝覆盖'):
            self.publish()
        self.assertEqual(self.final_package().read_bytes(), b'previous immutable package')
        self.assertEqual(self.latest(), self.old)

    def test_install_race_never_overwrites_existing_package(self):
        token = 'a' * 32
        self.transport.remote('inspect', self.manifest, token)
        self.transport.upload(self.package, remote.PUBLISH_ROOT / '1.0.11' / f'.{self.package.name}.{token}.part')
        self.final_package().write_bytes(b'another publisher')
        with self.assertRaisesRegex(ValueError, '拒绝覆盖'):
            self.transport.remote('install', self.manifest, token)
        self.assertEqual(self.final_package().read_bytes(), b'another publisher')

    def test_activation_rechecks_latest_changed_after_inspection(self):
        def newer(mode, source, path):
            if mode == '--verify-update-candidate':
                self.old = self.feed('1.0.12')
                (self.target / 'latest.json').write_text(json.dumps(self.old), encoding='utf-8')
            else:
                self.verify(mode, source, path)
        self.publish(newer)
        self.assertEqual(self.latest()['version'], '1.0.12')

    def test_concurrent_activation_cannot_downgrade(self):
        requests = []
        for index, number in enumerate(('1.0.12', '1.0.13')):
            feed = self.feed(number)
            token = str(index + 1) * 32
            self.final_package(feed).parent.mkdir()
            self.final_package(feed).write_bytes(self.data)
            (self.target / f'.latest.{token}.part').write_text(json.dumps(feed), encoding='utf-8')
            requests.append({'action': 'activate', 'manifest': feed, 'token': token})
        code = 'import json,sys; from pathlib import Path; import publish_vps_remote as r; r.perform(Path(sys.argv[1]),json.loads(sys.argv[2]))'
        def activate(request):
            result = subprocess.run([sys.executable, '-c', code, str(self.target), json.dumps(request)],
                                    cwd=Path(remote.__file__).parent, capture_output=True, timeout=30)
            self.assertEqual(result.returncode, 0, result.stderr.decode('utf-8', 'replace'))
        with ThreadPoolExecutor(max_workers=2) as pool:
            list(pool.map(activate, requests))
        self.assertEqual(self.latest()['version'], '1.0.13')

    def test_linked_version_directory_cannot_write_outside_target(self):
        outside = self.directory / 'outside'
        outside.mkdir()
        try:
            self.final_package().parent.symlink_to(outside, target_is_directory=True)
        except OSError:
            self.skipTest('当前账号不能创建符号链接')
        with self.assertRaisesRegex(ValueError, '链接'):
            self.publish()
        self.assertFalse(list(outside.iterdir()))
        self.assertEqual(self.latest(), self.old)

    def mock_download(self, command, label, **kwargs):
        if command[:3] == ['gh', 'release', 'download']:
            target = Path(command[command.index('--dir') + 1])
            shutil.copyfile(self.package, target / self.package.name)
            shutil.copyfile(self.materials / 'latest.json', target / 'latest.json')
            return ''
        if command[:2] == ['gh', 'api']:
            if '/git/ref/tags/' in command[-1]:
                return json.dumps({'object': {'type': 'commit', 'sha': 'a' * 40}})
            return json.dumps(self.release)
        if command[:2] == ['git', 'show']:
            if command[-1].endswith('version.go'):
                return 'var Version = "1.0.11"'
            if command[-1].endswith('.csproj'):
                return f'<Version>{getattr(self, "project_version", "1.0.11")}</Version>'
            return '本版更新说明'
        return ''

    def fetch(self):
        target = self.directory / 'download'
        target.mkdir()
        self.release = getattr(self, 'release', {'tag_name': 'v1.0.11', 'draft': False, 'prerelease': False,
            'html_url': 'https://github.com/example/repo/releases/tag/v1.0.11',
            'assets': [{'name': name, 'state': 'uploaded'} for name in ('latest.json', self.package.name)]})
        with patch.dict(os.environ, {'GITHUB_REPOSITORY': 'example/repo'}), \
             patch.object(publisher, 'checked', side_effect=self.mock_download), \
             patch.object(sign_manifest, 'builtin_public_key', return_value=sign_manifest.public_key_base64(self.key)), \
             contextlib.redirect_stdout(io.StringIO()):
            return publisher.fetch_release('v1.0.11', target)

    def test_signed_release_is_verified_before_any_vps_write(self):
        manifest, commit, url = self.fetch()
        self.assertEqual(manifest, self.manifest)
        self.assertEqual(commit, 'a' * 40)
        self.assertEqual(self.latest(), self.old)

    def test_historical_project_default_drift_keeps_final_pe_verification_available(self):
        self.project_version = '1.0.9'
        manifest, _, _ = self.fetch()
        self.assertEqual(manifest['version'], '1.0.11')

    def test_release_missing_required_asset_is_rejected(self):
        self.release = {'tag_name': 'v1.0.11', 'draft': False, 'prerelease': False, 'assets': []}
        with self.assertRaisesRegex(ValueError, '缺少唯一完整附件'):
            self.fetch()

    def test_draft_and_prerelease_are_rejected(self):
        for state in ('draft', 'prerelease'):
            self.release = {'tag_name': 'v1.0.11', 'draft': state == 'draft', 'prerelease': state == 'prerelease'}
            with self.assertRaisesRegex(ValueError, '非草稿正式'):
                self.fetch()
            (self.directory / 'download').rmdir()

    def test_tampered_signature_never_reaches_vps(self):
        self.manifest['notes'] = '签名后的篡改内容'
        self.write_manifest()
        with self.assertRaisesRegex(SystemExit, '签名校验失败'):
            self.fetch()
        self.assertEqual(self.latest(), self.old)

    def test_corrupt_github_asset_is_rejected(self):
        self.package.write_bytes(b'corrupt github bytes')
        with self.assertRaisesRegex(ValueError, 'GitHub 授权下载'):
            self.fetch()

    def test_missing_credentials_returns_failure_report_without_network(self):
        result = self.directory / 'result.json'
        with patch.dict(os.environ, {}, clear=True), \
             patch.object(sys, 'argv', ['publish_vps.py', '--tag', 'v1.0.11', '--verifier', 'absent.dll', '--result', str(result)]), \
             patch.object(publisher, 'checked') as commands, contextlib.redirect_stderr(io.StringIO()):
            self.assertEqual(publisher.main(), 1)
        commands.assert_not_called()
        report = json.loads(result.read_text(encoding='utf-8'))
        self.assertEqual(report['vps']['status'], '未开始')
        self.assertIn('VPS_SSH_PRIVATE_KEY', report['error'])
        self.assertIn('待手动', report['nas']['status'])

    def test_host_key_or_auth_failure_does_not_upload_or_switch_feed(self):
        key = self.directory / 'identity'
        hosts = self.directory / 'known_hosts'
        key.write_text('isolated identity', encoding='utf-8')
        hosts.write_text('isolated host key', encoding='utf-8')
        transport = publisher.SshPublisher('example.test', '922', 'nasdiag-publisher', key, hosts)
        failed = subprocess.CompletedProcess([], 255, b'', b'Host key verification failed')
        with patch.object(publisher.subprocess, 'run', return_value=failed), \
             patch.object(transport, 'upload') as upload, contextlib.redirect_stdout(io.StringIO()):
            with self.assertRaisesRegex(RuntimeError, '主机密钥'):
                publisher.publish(transport, self.materials, self.manifest, self.verify, self.report)
        upload.assert_not_called()
        self.assertEqual(self.latest(), self.old)

    def test_manifest_path_escape_and_invalid_tag_are_rejected(self):
        for value in ('../1.0.11', '1.0.11-rc.1', '01.0.11', '1.0.11/../../'):
            with self.assertRaises(ValueError):
                publisher.validate_manifest(dict(self.manifest, version=value))
        with self.assertRaisesRegex(ValueError, '路径'):
            publisher.validate_manifest(dict(self.manifest, package='../outside.exe'))

    def test_ssh_failures_are_actionable_without_exposing_key_path(self):
        key = self.directory / 'identity'
        hosts = self.directory / 'known_hosts'
        key.write_text('isolated identity', encoding='utf-8')
        hosts.write_text('isolated host key', encoding='utf-8')
        transport = publisher.SshPublisher('example.test', '922', 'nasdiag-publisher', key, hosts)
        private_location = 'C:\\private-credentials\\identity'
        cases = [('bad permissions', '私钥.*权限'), ('invalid format', '私钥格式'),
                 ('Host key verification failed', '主机密钥'), ('Permission denied (publickey)', '账号认证'),
                 ('Connection refused', '连接失败')]
        for detail, message in cases:
            with self.subTest(detail=detail):
                failure = subprocess.CompletedProcess([], 255, b'', f'{private_location}: {detail}'.encode())
                with patch.object(publisher.subprocess, 'run', return_value=failure), \
                     patch.object(transport, 'upload') as upload, contextlib.redirect_stdout(io.StringIO()):
                    with self.assertRaisesRegex(RuntimeError, message) as error:
                        publisher.publish(transport, self.materials, self.manifest, self.verify, self.report)
                self.assertNotIn(private_location, str(error.exception))
                upload.assert_not_called()
                self.assertEqual(self.latest(), self.old)

    @unittest.skipUnless(os.name == 'nt', 'Windows OpenSSH 私钥权限验证')
    def test_windows_temporary_identity_can_be_loaded_by_openssh(self):
        private = Ed25519PrivateKey.generate().private_bytes(
            serialization.Encoding.PEM, serialization.PrivateFormat.OpenSSH,
            serialization.NoEncryption()).decode('ascii')
        environment = {'VPS_SSH_HOST': 'example.test', 'VPS_SSH_PORT': '922',
                       'VPS_SSH_USER': 'nasdiag-publisher', 'VPS_SSH_PRIVATE_KEY': private,
                       'VPS_SSH_KNOWN_HOSTS': 'isolated host key', 'GITHUB_STEP_SUMMARY': ''}

        def transport(host, port, user, key, hosts):
            self.assertNotIn(b'\r', key.read_bytes())
            loaded = subprocess.run(['ssh-keygen', '-y', '-P', '', '-f', str(key)],
                                    capture_output=True, timeout=15)
            self.assertEqual(loaded.returncode, 0, 'Windows OpenSSH 无法读取本次临时身份')
            return self.transport

        run = subprocess.run

        def command(arguments, **kwargs):
            if arguments[0] == 'dotnet':
                return subprocess.CompletedProcess(arguments, 0, b'', b'')
            return run(arguments, **kwargs)

        arguments = ['publish_vps.py', '--tag', 'v1.0.11', '--verifier', __file__,
                     '--result', str(self.directory / 'result.json')]
        with patch.dict(os.environ, environment), patch.object(sys, 'argv', arguments), \
             patch.object(publisher, 'fetch_release', return_value=(self.manifest, 'a' * 40, 'isolated release')), \
             patch.object(publisher, 'resolve_tool', return_value='dotnet'), \
             patch.object(publisher, 'SshPublisher', side_effect=transport) as created, \
             patch.object(publisher.subprocess, 'run', side_effect=command), \
             patch.object(publisher, 'publish'), contextlib.redirect_stdout(io.StringIO()):
            self.assertEqual(publisher.main(), 0)
        created.assert_called_once()


if __name__ == '__main__':
    unittest.main()
