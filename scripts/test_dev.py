"""验证换环境时的失败边界、路径传递和依赖准备隔离，不依赖机器上安装的工具。"""
import contextlib
import io
import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest
from unittest.mock import patch

import dev


class DevelopmentEnvironmentTests(unittest.TestCase):
    """每例使用独立源码目录和模拟工具，检查不会下载或污染调用者环境。"""

    def setUp(self):
        directory = tempfile.TemporaryDirectory(prefix='ugreen-dev-')
        self.addCleanup(directory.cleanup)
        # Windows runner 的 TEMP 可能使用 8.3 短路径；与工具解析结果统一为真实绝对路径。
        self.root = (Path(directory.name) / '源码 中文 空格').resolve()
        self.root.mkdir()
        (self.root / 'go.mod').write_text('module example\n\ngo 1.27.2\n', encoding='utf-8')
        (self.root / 'global.json').write_text(json.dumps({'sdk': {'version': '10.0.401'}}), encoding='utf-8')
        self.start_patch(patch.object(dev, 'ROOT', self.root))
        self.start_patch(patch.dict(os.environ, {}, clear=True))
        self.start_patch(patch.object(dev.platform, 'machine', return_value='x86_64'))
        self.start_patch(patch.object(dev.Path, 'home', return_value=self.root))
        self.start_patch(patch.object(dev, 'MIN_PYTHON_VERSION', (3, 12, 0)))

    def start_patch(self, patcher):
        result = patcher.start()
        self.addCleanup(patcher.stop)
        return result

    def tool(self, relative):
        path = self.root / relative
        path.parent.mkdir(parents=True, exist_ok=True)
        path.touch()
        return str(path)

    def test_explicit_missing_tool_does_not_fall_back(self):
        os.environ['GO'] = 'missing go.exe'
        with patch.object(dev.shutil, 'which', return_value=self.tool('available/go.exe')):
            with self.assertRaisesRegex(RuntimeError, 'GO 指定的工具不存在'):
                dev.resolve_tool('go')

    def test_environment_path_and_local_tool_precedence(self):
        explicit = self.tool('指定 工具/go.exe')
        on_path = self.tool('PATH/go.exe')
        local = self.tool('envs/go/bin/go.exe')
        with patch.object(dev.platform, 'system', return_value='Windows'), patch.object(dev.shutil, 'which', return_value=on_path):
            os.environ['GO'] = explicit
            self.assertEqual(dev.resolve_tool('go'), explicit)
            del os.environ['GO']
            self.assertEqual(dev.resolve_tool('go'), on_path)
        with patch.object(dev.platform, 'system', return_value='Windows'), patch.object(dev.shutil, 'which', return_value=None):
            self.assertEqual(dev.resolve_tool('go'), local)

    def test_missing_tool_has_install_hint(self):
        with patch.object(dev.platform, 'system', return_value='Linux'), patch.object(dev.shutil, 'which', return_value=None):
            with self.assertRaisesRegex(RuntimeError, '缺少 go.*https://go.dev/doc/install'):
                dev.resolve_tool('go')

    def test_doctor_does_not_download_missing_go_toolchain(self):
        go = self.tool('go')
        completed = [subprocess.CompletedProcess([], 0, 'go version go1.26.5 linux/amd64\n', ''),
                     subprocess.CompletedProcess([], 0, str(self.root / 'cache') + '\n', '')]
        with patch.object(dev, 'resolve_tool', return_value=go), patch.object(dev.platform, 'system', return_value='Linux'), \
                patch.object(dev.platform, 'machine', return_value='x86_64'), patch.object(dev.subprocess, 'run', side_effect=completed) as run:
            with self.assertRaisesRegex(RuntimeError, 'doctor 不下载工具链'):
                dev.checked_go()
        self.assertEqual(len(run.call_args_list), 2)
        self.assertTrue(all(call.kwargs['env']['GOTOOLCHAIN'] == 'local' for call in run.call_args_list))
        self.assertFalse((self.root / 'cache').exists())

    def test_doctor_accepts_cached_project_toolchain(self):
        cached = self.tool('cache/golang.org/toolchain@v0.0.1-go1.27.2.linux-amd64/bin/go')
        completed = [subprocess.CompletedProcess([], 0, 'go version go1.26.5 linux/amd64\n', ''),
                     subprocess.CompletedProcess([], 0, str(self.root / 'cache') + '\n', ''),
                     subprocess.CompletedProcess([], 0, 'go version go1.27.2 linux/amd64\n', '')]
        with patch.object(dev, 'resolve_tool', return_value=self.tool('go')), patch.object(dev.platform, 'system', return_value='Linux'), \
                patch.object(dev.platform, 'machine', return_value='x86_64'), patch.object(dev.subprocess, 'run', side_effect=completed):
            self.assertEqual(dev.checked_go(), (cached, '1.27.2'))

    def test_desktop_on_non_windows_fails_before_any_command(self):
        with patch.object(dev.platform, 'system', return_value='Darwin'), patch.object(dev.subprocess, 'run') as run:
            with self.assertRaisesRegex(RuntimeError, '仅支持 Windows x64'):
                dev.setup('desktop')
        run.assert_not_called()

    def test_old_python_fails_before_any_command(self):
        with patch.object(dev, 'MIN_PYTHON_VERSION', (3, 15, 0)), \
                patch.object(dev.sys, 'version_info', (3, 14, 0, 'final', 0)), patch.object(dev.subprocess, 'run') as run:
            with self.assertRaisesRegex(RuntimeError, 'Python 3.15.0'):
                dev.check_environment('analyzer')
        run.assert_not_called()

    def test_preview_python_fails_before_any_command(self):
        with patch.object(dev.sys, 'version_info', (3, 16, 0, 'candidate', 1)), patch.object(dev.subprocess, 'run') as run:
            with self.assertRaisesRegex(RuntimeError, '稳定 Python'):
                dev.check_environment('analyzer')
        run.assert_not_called()

    def test_unsupported_platform_fails_before_any_command(self):
        with patch.object(dev.platform, 'system', return_value='FreeBSD'), patch.object(dev.subprocess, 'run') as run:
            with self.assertRaisesRegex(RuntimeError, '不支持当前平台'):
                dev.check_environment('analyzer')
        run.assert_not_called()

    def test_desktop_on_windows_arm_fails_before_any_command(self):
        with patch.object(dev.platform, 'system', return_value='Windows'), \
                patch.object(dev.platform, 'machine', return_value='arm64'), patch.object(dev.subprocess, 'run') as run:
            with self.assertRaisesRegex(RuntimeError, '仅支持 Windows x64'):
                dev.setup('desktop')
        run.assert_not_called()

    def test_dotnet_version_must_match_global_json(self):
        for version in ('9.0.400', '10.0.400', '11.0.100', '10.0.401-preview.1'):
            with self.subTest(version=version), patch.object(dev.platform, 'system', return_value='Windows'), \
                    patch.object(dev, 'checked_go', return_value=(self.tool('go.exe'), '1.27.2')), \
                    patch.object(dev, 'resolve_tool', return_value=self.tool('dotnet.exe')), \
                    patch.object(dev, 'inspect', return_value=version), contextlib.redirect_stdout(io.StringIO()):
                with self.assertRaises(RuntimeError):
                    dev.check_environment('desktop', prepare=True)

    def test_sdk_uses_restored_nuget_cache_with_unicode_path(self):
        project = self.root / 'desktop/Ugreen.Desktop/Ugreen.Desktop.csproj'
        project.parent.mkdir(parents=True)
        project.write_text('<Project><ItemGroup><PackageReference Include="Microsoft.Windows.SDK.BuildTools" '
                           'Version="10.0.28000.2705" /></ItemGroup></Project>', encoding='utf-8')
        cache = self.root / 'NuGet 缓存'
        binary_root = cache / 'microsoft.windows.sdk.buildtools/10.0.28000.2705/bin/10.0.28000.0'
        with patch.object(dev, 'inspect', return_value=f'global-packages: {cache}'):
            with self.assertRaisesRegex(RuntimeError, 'setup --profile desktop'):
                dev.windows_sdk('dotnet')
            for tool in ('makepri.exe', 'rc.exe'):
                self.tool(str(binary_root.relative_to(self.root) / 'x64' / tool))
            self.assertEqual(dev.windows_sdk('dotnet'), binary_root)

    def test_old_inno_is_rejected_without_compiling_installer(self):
        with patch.object(dev.platform, 'system', return_value='Windows'), \
                patch.object(dev, 'checked_go', return_value=(self.tool('go.exe'), '1.27.2')), \
                patch.object(dev, 'resolve_tool', side_effect=lambda name: self.tool(name + '.exe')), \
                patch.object(dev, 'inspect', side_effect=['10.0.401', 'Unknown option: --version']) as inspect, \
                contextlib.redirect_stdout(io.StringIO()):
            with self.assertRaisesRegex(RuntimeError, 'Inno Setup 7.1.0'):
                dev.check_environment('installer', prepare=True)
        self.assertEqual(inspect.call_args.args[0][1:], ['--version'])
        self.assertNotIn('input', inspect.call_args.kwargs)

    def test_setup_repeatedly_preserves_source_and_environment(self):
        original = (self.root / 'go.mod').read_bytes()
        os.environ['GOBIN'] = '用户原有目录'
        tools = {'go': self.tool('Go 工具/go.exe'), 'dotnet': self.tool('dotnet 工具/dotnet.exe')}
        with patch.object(dev, 'check_environment', return_value=tools), patch.object(dev.subprocess, 'run') as run, \
                contextlib.redirect_stdout(io.StringIO()):
            dev.setup('desktop')
            dev.setup('desktop')
        self.assertEqual((self.root / 'go.mod').read_bytes(), original)
        self.assertEqual(os.environ['GOBIN'], '用户原有目录')
        self.assertEqual(run.call_count, 8)
        for call in run.call_args_list:
            self.assertEqual(call.kwargs['cwd'], self.root)
            self.assertNotIn('shell', call.kwargs)
        restore = [call for call in run.call_args_list if call.args[0][1] == 'restore']
        self.assertTrue(all('源码 中文 空格' in call.args[0][2] for call in restore))
        self.assertTrue(all(call.kwargs['env']['DOTNET_GENERATE_ASPNET_CERTIFICATE'] == 'false' for call in restore))

    def test_dependency_failure_returns_nonzero_and_preserves_environment(self):
        with patch.object(dev, 'check_environment', return_value={'go': self.tool('go')}), \
                patch.object(dev.subprocess, 'run', side_effect=subprocess.CalledProcessError(1, ['go', 'mod', 'download'])), \
                contextlib.redirect_stdout(io.StringIO()), contextlib.redirect_stderr(io.StringIO()) as error:
            self.assertEqual(dev.main(['setup', '--profile', 'analyzer']), 1)
        self.assertIn('开发环境准备失败', error.getvalue())

    def test_profile_is_required(self):
        with contextlib.redirect_stderr(io.StringIO()), self.assertRaises(SystemExit) as error:
            dev.main(['doctor'])
        self.assertEqual(error.exception.code, 2)


if __name__ == '__main__':
    unittest.main()
