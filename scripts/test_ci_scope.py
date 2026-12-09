"""验证普通改动、安装交接、手动选择与真实 PR 合并差异，测试不构建或安装产品。"""
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

import ci_scope


class CiScopeTests(unittest.TestCase):
    def setUp(self):
        # 临时仓库的 Git 操作不能继承调用方的工作树、索引或 Git 配置覆盖。
        self.git_env = {key: value for key, value in os.environ.items() if not key.startswith('GIT_')}

    def test_change_scope(self):
        regular = (
            'desktop-tauri/frontend/settings.js',
            'desktop-tauri/src-tauri/src/analyzer.rs',
            'desktop-tauri/src-tauri/src/watch.rs',
            'docs/USAGE.md',
        )
        installer = (
            'installer/nasdiag.iss', 'build_release.py',
            'desktop-tauri/src-tauri/src/update_apply.rs',
            'desktop-tauri/src-tauri/src/installer.rs',
            'desktop-tauri/src-tauri/Cargo.lock',
            'desktop-tauri/src-tauri/assets/release-current.spki.b64',
            'scripts/verify_tauri_installer.py',
            '.github/workflows/release.yml',
        )
        for path in regular:
            self.assertFalse(ci_scope.requires_installer([path]), path)
        for path in installer:
            self.assertTrue(ci_scope.requires_installer([path]), path)
        self.assertFalse(ci_scope.requires_installer([]))
        self.assertTrue(ci_scope.requires_installer([*regular, *installer]))

    def run_scope(self, root, event='pull_request', full=''):
        output = root / 'output.txt'
        output.unlink(missing_ok=True)
        result = subprocess.run(
            [os.sys.executable, str(Path(ci_scope.__file__).resolve())], cwd=root,
            env=dict(self.git_env, GITHUB_EVENT_NAME=event, FULL_CHECK=full, GITHUB_OUTPUT=str(output)),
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
                subprocess.run(['git', *args], cwd=root, env=self.git_env, check=True, capture_output=True)

            git('init', '-b', 'main')
            git('config', 'user.name', 'CI scope test')
            git('config', 'user.email', 'ci-scope@example.invalid')
            (root / 'installer').mkdir()
            (root / 'installer/setup.iss').write_text('setup', encoding='utf-8')
            git('add', '.')
            git('commit', '-m', 'base')
            git('switch', '-c', 'ui')
            (root / '界面.js').write_text('ui', encoding='utf-8')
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
