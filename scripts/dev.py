"""开发环境检查与依赖准备；只管理工具，不承担产品构建或发布。"""
from __future__ import annotations

import argparse
import os
from pathlib import Path
import platform
import re
import shutil
import subprocess
import sys
import tomllib

ROOT = Path(__file__).resolve().parents[1]
MIN_PYTHON_VERSION = (3, 15, 0)
MIN_INNO_VERSION = (7, 1, 0)


def resolve_tool(name):
    """显式安装器路径失败时保持错误，避免意外使用其它版本。"""
    if name == 'ISCC':
        override = os.environ.get('ISCC')
        if override:
            candidate = (ROOT / Path(override).expanduser()).resolve()
            if not candidate.is_file():
                raise RuntimeError(f'ISCC 指定的工具不存在：{candidate}')
            return str(candidate)
    found = shutil.which(name)
    if found:
        return str(Path(found).resolve())
    if name == 'ISCC':
        directories = (
            Path(os.environ.get('ProgramFiles', 'C:/Program Files')),
            Path(os.environ.get('ProgramFiles(x86)', 'C:/Program Files (x86)')),
            Path(os.environ.get('LOCALAPPDATA', Path.home() / 'AppData/Local')) / 'Programs',
        )
        for candidate in (ROOT / 'envs/inno/ISCC.exe',
                          *(directory / 'Inno Setup 7/ISCC.exe' for directory in directories)):
            if candidate.is_file():
                return str(candidate.resolve())
        raise RuntimeError('缺少 Inno Setup 7.1+，请安装或设置 ISCC 为编译器完整路径。')
    raise RuntimeError(f'缺少 {name}，请安装稳定 Rust（含 rustfmt、Clippy）和 Node.js，并加入 PATH。')


def inspect(arguments, *, env=None, input=None, check=True, timeout=30):
    """版本探测固定工作目录和超时；保留上游输出，补充可理解的中文错误。"""
    result = subprocess.run(arguments, cwd=ROOT, env=env, input=input, capture_output=True,
                            text=True, encoding='utf-8', errors='replace', timeout=timeout)
    output = (result.stdout + result.stderr).strip()
    if check and result.returncode:
        raise RuntimeError(f'检查工具失败（退出码 {result.returncode}）：{arguments[0]}\n{output}')
    return output


def numeric_version(value):
    if not re.fullmatch(r'\d+(?:\.\d+){1,3}', value):
        raise RuntimeError(f'无法识别稳定版本：{value}')
    return tuple(map(int, value.split('.')))


def check_environment(profile):
    if sys.version_info[:3] < MIN_PYTHON_VERSION or sys.version_info[3] != 'final':
        raise RuntimeError('需要稳定 Python 3.15+：https://www.python.org/downloads/')
    if platform.system() != 'Windows' or platform.machine().lower() not in ('amd64', 'x86_64'):
        raise RuntimeError('桌面开发和安装包构建需要 Windows x64。')

    tools = {name: resolve_tool(name) for name in ('rustc', 'cargo', 'node', 'npm.cmd')}
    native = ROOT / 'desktop-tauri/src-tauri'
    required = tomllib.loads((native / 'Cargo.toml').read_text(encoding='utf-8'))['package']['rust-version']
    compiler = inspect([tools['rustc'], '--version', '--verbose'])
    rust = re.search(r'^release: ([0-9.]+)$', compiler, re.MULTILINE)
    if not rust or numeric_version(rust[1]) < numeric_version(required) or 'host: x86_64-pc-windows-msvc' not in compiler:
        raise RuntimeError(f'需要稳定 Rust {required}+ 和 x86_64-pc-windows-msvc 工具链。')

    for arguments in ([tools['cargo'], 'fmt', '--version'], [tools['cargo'], 'clippy', '--version']):
        inspect(arguments)
    node = inspect([tools['node'], '--version']).removeprefix('v')
    if numeric_version(node) < (22, 0, 0):
        raise RuntimeError('需要支持 WebSocket 的稳定 Node.js 22+。')
    npm = inspect([tools['npm.cmd'], '--version'])
    print(f'Python {sys.version.split()[0]} | Rust {rust[1]} | Node.js {node} | npm {npm}')
    if profile == 'installer':
        tools['ISCC'] = resolve_tool('ISCC')
        version = inspect([tools['ISCC'], '--version'])
        if numeric_version(version) < MIN_INNO_VERSION:
            raise RuntimeError('需要稳定 Inno Setup 7.1.0+，请核对 ISCC 指向的编译器。')
        print(f'Inno Setup {version}（{tools["ISCC"]}）')
    return tools


def setup(profile):
    """仅恢复锁定的依赖，使用项目构建入口生成二进制。"""
    tools = check_environment(profile)
    subprocess.run([tools['cargo'], 'fetch', '--locked', '--manifest-path',
                    str(ROOT / 'desktop-tauri/src-tauri/Cargo.toml')], cwd=ROOT, check=True)
    subprocess.run([tools['npm.cmd'], 'ci', '--ignore-scripts', '--no-audit', '--no-fund'],
                   cwd=ROOT / 'desktop-tauri', check=True)
    print('依赖准备完成。')


def main(argv=None):
    parser = argparse.ArgumentParser(description='检查开发环境或准备项目依赖；基础工具请按官方指引安装')
    parser.add_argument('command', choices=('doctor', 'setup'), help='doctor 只检查；setup 允许下载项目依赖')
    parser.add_argument('--profile', required=True, choices=('desktop', 'installer'), help='明确本次开发范围')
    args = parser.parse_args(argv)
    try:
        if args.command == 'doctor':
            check_environment(args.profile)
            print('开发环境检查通过。')
        else:
            setup(args.profile)
        return 0
    except (RuntimeError, OSError, subprocess.SubprocessError) as error:
        action = '检查' if args.command == 'doctor' else '准备'
        print(f'开发环境{action}失败：{error}\n详细安装和排查步骤见 docs/DEVELOPMENT.md。', file=sys.stderr)
        return 1


if __name__ == '__main__':
    sys.stdout.reconfigure(encoding='utf-8')
    sys.stderr.reconfigure(encoding='utf-8')
    raise SystemExit(main())
