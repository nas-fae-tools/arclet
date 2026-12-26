"""环境回归使用隔离目录和模拟工具输出。"""
import tempfile
from pathlib import Path
import subprocess
import unittest
from unittest.mock import patch

import dev


class DevelopmentEnvironmentTests(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name)
        native = self.root / 'desktop-tauri/src-tauri'
        native.mkdir(parents=True)
        (native / 'Cargo.toml').write_text('[package]\nrust-version = "1.101"\n')
        self.enterContext(patch.object(dev, 'ROOT', self.root))
        self.enterContext(patch.object(dev.platform, 'system', return_value='Windows'))
        self.enterContext(patch.object(dev.platform, 'machine', return_value='AMD64'))

    def test_explicit_missing_iscc_does_not_fall_back(self):
        with patch.dict(dev.os.environ, ISCC='missing.exe'), patch.object(dev.shutil, 'which') as which:
            with self.assertRaisesRegex(RuntimeError, 'ISCC 指定的工具不存在'):
                dev.resolve_tool('ISCC')
        which.assert_not_called()

    def test_default_iscc_can_use_local_compiler(self):
        local = self.root / 'envs/inno/ISCC.exe'
        local.parent.mkdir(parents=True)
        local.touch()
        with patch.dict(dev.os.environ, ISCC=''), patch.object(dev.shutil, 'which', return_value=None):
            self.assertEqual(dev.resolve_tool('ISCC'), str(local.resolve()))

    def inspect_tool(self, arguments):
        tool, *_ = arguments
        return {
            'rustc': 'release: 1.101.0\nhost: x86_64-pc-windows-msvc',
            'cargo': 'ok',
            'node': 'v24.18.0',
            'npm.cmd': '11.16.0',
            'ISCC': '7.1.1',
        }[tool]

    def test_doctor_uses_rust_and_node_and_checks_inno_only_when_requested(self):
        with patch.object(dev, 'resolve_tool', side_effect=lambda tool: tool), \
             patch.object(dev, 'inspect', side_effect=self.inspect_tool) as inspect:
            self.assertNotIn('ISCC', dev.check_environment('desktop'))
            self.assertNotIn(['ISCC', '--version'], [call.args[0] for call in inspect.call_args_list])
            self.assertEqual(dev.check_environment('installer')['ISCC'], 'ISCC')

    def test_doctor_rejects_unsupported_rust_and_inno(self):
        for profile, tool, result in [('desktop', 'rustc', 'release: 1.100.0\nhost: x86_64-pc-windows-msvc'),
                                      ('installer', 'ISCC', '6.7.0')]:
            with self.subTest(tool=tool), patch.object(dev, 'resolve_tool', side_effect=lambda name: name), \
                 patch.object(dev, 'inspect', side_effect=lambda args: result if args[0] == tool else self.inspect_tool(args)):
                with self.assertRaises(RuntimeError):
                    dev.check_environment(profile)

    def test_setup_only_restores_locked_dependencies(self):
        tools = {'cargo': 'cargo', 'npm.cmd': 'npm.cmd'}
        with patch.object(dev, 'check_environment', return_value=tools), patch.object(subprocess, 'run') as run:
            dev.setup('desktop')
        self.assertEqual([call.args[0][1:3] for call in run.call_args_list],
                         [['fetch', '--locked'], ['ci', '--ignore-scripts']])
