"""构建分流必须在旧 WinUI/Go 工具解析前执行，不碰旧版产物或更新清单。"""
import sys
from pathlib import Path
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import build_release


class TauriBuildTests(unittest.TestCase):
    def test_rust_build_and_installer_do_not_resolve_go_or_winui_tools(self):
        for extra, installer in (([], False), (['--installer'], True)):
            with self.subTest(installer=installer, release_notes=""), \
                    patch.object(sys, 'argv', ['build_release.py', '--tauri', *extra]), \
                    patch('scripts.tauri_build.build_tauri') as build, \
                    patch.object(build_release, 'resolve_tool', side_effect=AssertionError('触发了旧版工具链')):
                build_release.build()
                build.assert_called_once_with(build_release.ROOT, installer=installer, release_notes="")

    def test_mixed_frontend_build_is_rejected_before_mutation(self):
        for option in ('--winui', '--ui-preview'):
            with self.subTest(option=option), patch.object(sys, 'argv', ['build_release.py', '--tauri', option]), \
                    patch('scripts.tauri_build.build_tauri') as build:
                with self.assertRaises(RuntimeError):
                    build_release.build()
                build.assert_not_called()


if __name__ == '__main__':
    unittest.main()
