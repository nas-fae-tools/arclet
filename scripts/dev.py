"""开发环境检查与依赖准备；只管理工具，不承担产品构建或发布。"""
from __future__ import annotations

import argparse
import json
import os
from pathlib import Path
import platform
import re
import shutil
import subprocess
import sys
import xml.etree.ElementTree as ET

ROOT = Path(__file__).resolve().parents[1]
GOVERSIONINFO_VERSION = 'v1.7.0'
MIN_PYTHON_VERSION = (3, 15, 0)
MIN_INNO_VERSION = (7, 1, 0)
TOOL_ENV = {'go': 'GO', 'dotnet': 'DOTNET', 'goversioninfo': 'GOVERSIONINFO', 'ISCC': 'ISCC'}
INSTALL_GUIDE = {
    'go': 'https://go.dev/doc/install；版本以 go.mod 为准',
    'dotnet': 'https://dotnet.microsoft.com/download/dotnet/10.0（安装 SDK）',
    'goversioninfo': '运行 python scripts/dev.py setup --profile desktop',
    'ISCC': 'https://jrsoftware.org/isdl.php（最新稳定 Inno Setup 7.1.0+）',
}


def resolve_tool(name, explicit=None):
    """所有构建与验收入口共用查找顺序；显式路径无效时拒绝回退，避免使用错工具。"""
    override = explicit or os.environ.get(TOOL_ENV[name])
    if override:
        candidate = Path(override).expanduser()
        if not candidate.is_absolute():
            candidate = ROOT / candidate
        if not candidate.is_file():
            raise RuntimeError(f'{TOOL_ENV[name]} 指定的工具不存在：{candidate}')
        return str(candidate.resolve())
    found = shutil.which(name)
    if found:
        return str(Path(found).resolve())
    suffix = '.exe' if platform.system() == 'Windows' else ''
    local = {
        'go': ROOT / 'envs/go/bin' / ('go' + suffix),
        'dotnet': ROOT / 'envs/dotnet' / ('dotnet' + suffix),
        'goversioninfo': ROOT / 'envs/tools' / ('goversioninfo' + suffix),
        'ISCC': ROOT / 'envs/inno/ISCC.exe',
    }
    candidates = [local[name]]
    if platform.system() == 'Windows':
        programs = Path(os.environ.get('ProgramFiles', 'C:/Program Files'))
        programs_x86 = Path(os.environ.get('ProgramFiles(x86)', 'C:/Program Files (x86)'))
        user_programs = Path(os.environ.get('LOCALAPPDATA', str(Path.home() / 'AppData/Local'))) / 'Programs'
        candidates += {
            'go': [programs / 'Go/bin/go.exe', user_programs / 'Go/bin/go.exe'],
            'dotnet': [programs / 'dotnet/dotnet.exe'],
            'goversioninfo': [],
            'ISCC': [directory / f'Inno Setup {major}/ISCC.exe'
                     for major in (7, 6) for directory in (programs_x86, programs, user_programs)],
        }[name]
    for candidate in candidates:
        if candidate.is_file():
            return str(candidate.resolve())
    raise RuntimeError(f'缺少 {name}；可设置 {TOOL_ENV[name]} 为完整工具路径。安装指引：{INSTALL_GUIDE[name]}')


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


def required_go_version():
    match = re.search(r'^go\s+(\S+)', (ROOT / 'go.mod').read_text(encoding='utf-8'), re.MULTILINE)
    if not match:
        raise RuntimeError('go.mod 缺少 Go 工具链版本')
    return match.group(1)


def checked_go(prepare=False):
    """doctor 禁用 Go 隐式下载；旧启动器可以复用已缓存的项目工具链，setup 才允许下载。"""
    executable = resolve_tool('go')
    required = required_go_version()
    env = dict(os.environ) if prepare else dict(os.environ, GOTOOLCHAIN='local')
    output = inspect([executable, 'version'], env=env, timeout=None if prepare else 30)
    match = re.search(r'go version go(\d+\.\d+(?:\.\d+)?)\s', output)
    if match and numeric_version(match.group(1)) >= numeric_version(required):
        return executable, match.group(1)
    if not prepare:
        cache = Path(inspect([executable, 'env', 'GOMODCACHE'], env=env))
        host = {'Windows': 'windows', 'Linux': 'linux', 'Darwin': 'darwin'}[platform.system()]
        arch = {'amd64': 'amd64', 'x86_64': 'amd64', 'arm64': 'arm64', 'aarch64': 'arm64'}.get(platform.machine().lower())
        cached = cache / f'golang.org/toolchain@v0.0.1-go{required}.{host}-{arch}' / 'bin' / ('go.exe' if host == 'windows' else 'go')
        if cached.is_file():
            output = inspect([str(cached), 'version'], env=env)
            if f'go version go{required} ' in output:
                return str(cached), required
    raise RuntimeError(f'需要 Go {required}+，当前：{output}。安装匹配版本，或使用 GOTOOLCHAIN=auto 后运行 setup；doctor 不下载工具链。')


def windows_sdk(dotnet):
    """SDK 编译工具由项目 NuGet 引用恢复，避免依赖其它电脑预装的旧版 Windows Kits。"""
    project = ET.parse(ROOT / 'desktop/Ugreen.Desktop/Ugreen.Desktop.csproj')
    required = next(node.attrib['Version'] for node in project.iter('PackageReference')
                    if node.attrib['Include'] == 'Microsoft.Windows.SDK.BuildTools')
    cache = inspect([dotnet, 'nuget', 'locals', 'global-packages', '--list'],
                    env=dict(os.environ, DOTNET_GENERATE_ASPNET_CERTIFICATE='false')).split(': ', 1)[1].strip()
    binary_root = Path(cache) / 'microsoft.windows.sdk.buildtools' / required / 'bin'
    for candidate in binary_root.glob('10.*'):
        if all(
                (candidate / 'x64' / tool).is_file() for tool in ('makepri.exe', 'rc.exe')):
            return candidate
    raise RuntimeError(f'缺少项目要求的 Windows SDK BuildTools {required}；运行 setup --profile desktop 恢复 NuGet 工具。')


def check_environment(profile, *, prepare=False):
    """基础工具检查与可准备依赖分开：新检出缺少资源工具时，仍能执行 setup。"""
    if sys.version_info[:3] < MIN_PYTHON_VERSION or sys.version_info[3] != 'final':
        required_python = '.'.join(map(str, MIN_PYTHON_VERSION))
        raise RuntimeError(f'需要稳定 Python {required_python}+：https://www.python.org/downloads/')
    system = platform.system()
    if system not in ('Windows', 'Linux', 'Darwin'):
        raise RuntimeError(f'不支持当前平台：{system}')
    if profile != 'analyzer' and (system != 'Windows' or platform.machine().lower() not in ('amd64', 'x86_64')):
        raise RuntimeError(f'{profile} 仅支持 Windows x64；当前为 {system}/{platform.machine()}，分析器开发请使用 analyzer。')
    tools = {}
    errors = []
    print(f'仓库：{ROOT}\n范围：{profile}；平台：{system}/{platform.machine()}\nPython：{sys.version.split()[0]}（{sys.executable}）', flush=True)
    try:
        tools['go'], go_version = checked_go(prepare)
        print(f'Go：{go_version}（{tools["go"]}）；项目要求 {required_go_version()}+', flush=True)
    except (RuntimeError, OSError, subprocess.TimeoutExpired) as error:
        errors.append(str(error))
    if profile != 'analyzer':
        try:
            dotnet = resolve_tool('dotnet')
            selected = inspect([dotnet, '--version'], env=dict(os.environ, DOTNET_GENERATE_ASPNET_CERTIFICATE='false'))
            required = json.loads((ROOT / 'global.json').read_text(encoding='utf-8'))['sdk']['version']
            if numeric_version(selected)[:2] != numeric_version(required)[:2] or numeric_version(selected) < numeric_version(required):
                raise RuntimeError(f'.NET SDK 不匹配：{selected}；请按 global.json 安装稳定 .NET 10 SDK。')
            tools['dotnet'] = dotnet
            print(f'.NET SDK：{selected}（{tools["dotnet"]}）', flush=True)
        except (RuntimeError, OSError, subprocess.TimeoutExpired) as error:
            errors.append(str(error))
        if not prepare:
            if 'dotnet' in tools:
                try:
                    print(f'Windows SDK：{windows_sdk(tools["dotnet"])}', flush=True)
                except (RuntimeError, OSError, subprocess.TimeoutExpired) as error:
                    errors.append(str(error))
            try:
                tools['goversioninfo'] = resolve_tool('goversioninfo')
                if 'go' in tools:
                    info = inspect([tools['go'], 'version', '-m', tools['goversioninfo']], env=dict(os.environ, GOTOOLCHAIN='local'))
                    if not re.search(r'\bmod\s+github.com/josephspurrier/goversioninfo\s+' + re.escape(GOVERSIONINFO_VERSION) + r'\s', info):
                        raise RuntimeError(f'goversioninfo 版本不匹配；需要 {GOVERSIONINFO_VERSION}，请运行 setup 并检查 GOVERSIONINFO/PATH。')
                print(f'goversioninfo：{tools["goversioninfo"]}', flush=True)
            except (RuntimeError, OSError, subprocess.TimeoutExpired) as error:
                errors.append(str(error))
    if profile == 'installer':
        try:
            tools['ISCC'] = resolve_tool('ISCC')
            # Inno 7.1 提供只读版本接口；不再用故意失败的编译探测版本。
            info = inspect([tools['ISCC'], '--version'], check=False)
            version = re.fullmatch(r'\d+\.\d+\.\d+', info)
            if not version or numeric_version(info) < MIN_INNO_VERSION:
                raise RuntimeError('需要最新稳定 Inno Setup 7.1.0+；安装指引：' + INSTALL_GUIDE['ISCC'])
            print(f'Inno Setup：{info}（{tools["ISCC"]}）', flush=True)
        except (RuntimeError, OSError, subprocess.TimeoutExpired) as error:
            errors.append(str(error))
    if errors:
        raise RuntimeError('\n'.join(errors))
    return tools


def setup(profile):
    """仅恢复依赖与仓库工具；不持久修改环境变量，不运行安装器、不改用户配置。"""
    tools = check_environment(profile, prepare=True)

    def run(arguments, env=None):
        print('准备依赖：' + ' '.join(map(str, arguments)), flush=True)
        subprocess.run(arguments, cwd=ROOT, env=env, check=True)

    run([tools['go'], 'mod', 'download'])
    if profile != 'analyzer':
        binary_directory = ROOT / 'envs/tools'
        binary_directory.mkdir(parents=True, exist_ok=True)
        run([tools['go'], 'install', 'github.com/josephspurrier/goversioninfo/cmd/goversioninfo@' + GOVERSIONINFO_VERSION],
            dict(os.environ, GOBIN=str(binary_directory), GOOS='windows', GOARCH='amd64', CGO_ENABLED='0'))
        for project in ('Ugreen.Desktop', 'Ugreen.Desktop.Tests'):
            # 桌面项目不需要 HTTPS 开发证书，禁止 SDK 首次使用时注册无关的用户证书。
            run([tools['dotnet'], 'restore', str(ROOT / 'desktop' / project / (project + '.csproj'))],
                dict(os.environ, DOTNET_GENERATE_ASPNET_CERTIFICATE='false'))
    print('依赖准备完成。请运行 doctor 检查最终工具选择，再按开发指南执行测试或构建。', flush=True)


def main(argv=None):
    parser = argparse.ArgumentParser(description='检查开发环境或准备项目依赖；基础工具请按官方指引安装')
    parser.add_argument('command', choices=('doctor', 'setup'), help='doctor 只检查；setup 允许下载项目依赖')
    parser.add_argument('--profile', required=True, choices=('analyzer', 'desktop', 'installer'), help='明确本次开发范围')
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
