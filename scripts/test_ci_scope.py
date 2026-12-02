"""验证普通改动、安装交接、手动选择与真实 PR 合并差异，测试不构建或安装产品。"""
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

import ci_scope


class CiScopeTests(unittest.TestCase):
    def test_change_scope(self):
        for path in (
            'desktop/Ugreen.Desktop/SettingsWindow.xaml',
            'desktop/Ugreen.Desktop/MainWindow.Core.cs',
            'desktop/Ugreen.Desktop/TicketStatus.cs',
            'internal/analyzer/report.go', 'internal/bridge/server.go',
            'internal/monitor/store.go', 'docs/USAGE.md',
        ):
            with self.subTest(path=path):
                self.assertFalse(ci_scope.requires_installer([path]))
        for path in (
            'installer/ugreen.iss', 'internal/updater/apply_windows.go',
            'desktop/Ugreen.Desktop/UpdateInstallation.cs',
            'desktop/Ugreen.Desktop/InstallerStartup.cs',
            'desktop/Ugreen.Desktop/Ugreen.Desktop.csproj',
            'go.sum', 'global.json', 'build_release.py',
            'scripts/dev.py', 'scripts/verify_winui_installer.py',
            '.github/workflows/windows-ci.yml',
        ):
            with self.subTest(path=path):
                self.assertTrue(ci_scope.requires_installer(['docs/USAGE.md', path]))

    def run_scope(self, root, event='pull_request', full=''):
        output = root / 'output.txt'
        output.unlink(missing_ok=True)
        result = subprocess.run(
            [os.sys.executable, str(Path(ci_scope.__file__).resolve())], cwd=root,
            env=dict(os.environ, GITHUB_EVENT_NAME=event, FULL_CHECK=full, GITHUB_OUTPUT=str(output)),
            capture_output=True,
        )
        return result.returncode, output.read_text(encoding='utf-8') if output.exists() else ''

    def test_manual_full_and_regular_without_git(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            self.assertEqual(self.run_scope(root, 'workflow_dispatch', 'true'), (0, 'installer=true\n'))
            self.assertEqual(self.run_scope(root, 'workflow_dispatch', 'false'), (0, 'installer=false\n'))

    def test_missing_merge_parent_fails_without_skipping(self):
        with tempfile.TemporaryDirectory() as temporary:
            code, output = self.run_scope(Path(temporary))
            self.assertNotEqual(code, 0)
            self.assertEqual(output, '')

    def test_pr_merge_and_move_out_of_installer(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)

            def git(*args):
                subprocess.run(['git', *args], cwd=root, check=True, capture_output=True)

            git('init', '-b', 'main')
            git('config', 'user.name', 'CI scope test')
            git('config', 'user.email', 'ci-scope@example.invalid')
            (root / 'installer').mkdir()
            (root / 'installer/setup.iss').write_text('setup', encoding='utf-8')
            git('add', '.')
            git('commit', '-m', 'base')
            git('switch', '-c', 'ui')
            (root / '界面.cs').write_text('ui', encoding='utf-8')
            git('add', '.')
            git('commit', '-m', 'ui')
            git('switch', 'main')
            git('merge', '--no-ff', 'ui', '-m', 'merge ui')
            self.assertEqual(self.run_scope(root), (0, 'installer=false\n'))
            git('switch', '-c', 'move')
            git('mv', 'installer/setup.iss', 'archived.txt')
            git('commit', '-m', 'move setup out')
            git('switch', 'main')
            git('merge', '--no-ff', 'move', '-m', 'merge move')
            self.assertEqual(self.run_scope(root), (0, 'installer=true\n'))
            # 与 checkout 的 fetch-depth: 2 一致，确认无需拉取完整历史。
            shallow = root / 'shallow'
            git('clone', '--depth', '2', '--single-branch', '--branch', 'main', root.as_uri(), str(shallow))
            self.assertEqual(self.run_scope(shallow), (0, 'installer=true\n'))


if __name__ == '__main__':
    unittest.main()
