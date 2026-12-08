"""统一构建入口通过一条路径生成程序、正式包和 Beta 包。"""
import sys
import unittest
from pathlib import Path
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import build_release


class TauriBuildTests(unittest.TestCase):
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
