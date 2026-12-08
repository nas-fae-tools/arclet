"""构建 Rust + Tauri 桌面程序及本地 Inno 安装包。"""
import argparse
from pathlib import Path

from scripts.tauri_build import build_tauri


ROOT = Path(__file__).resolve().parent


def build():
    parser = argparse.ArgumentParser(description='本地构建 NAS诊断助手')
    parser.add_argument('--no-deploy', action='store_true', help='仅本地构建（默认）')
    parser.add_argument('--tauri', action='store_true', help='兼容已有 Tauri 构建命令')
    parser.add_argument('--installer', action='store_true', help='生成当前用户 Inno 安装包')
    parser.add_argument('--release-notes', default='', help='安装包更新说明，支持 @文件路径')
    parser.add_argument('--beta', type=int, metavar='N', help='构建第 N 个 Beta 安装包')
    options = parser.parse_args()
    if options.beta is not None and (not options.installer or not 1 <= options.beta <= 2**64 - 1):
        parser.error('--beta N 需要 --installer，N 须为正整数')
    build_tauri(ROOT, installer=options.installer, release_notes=options.release_notes, beta=options.beta)


if __name__ == '__main__':
    build()
