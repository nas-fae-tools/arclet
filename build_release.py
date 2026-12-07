# -*- coding: utf-8 -*-
"""统一 Windows 构建：先完成测试和版本校验，再替换交付产物；默认只在项目内构建。"""
import argparse
import ctypes
import datetime
import json
import hashlib
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys

from scripts.dev import resolve_tool

sys.stdout.reconfigure(encoding='utf-8')
sys.stderr.reconfigure(encoding='utf-8')

ROOT = Path(__file__).resolve().parent
NAME = 'UGREEN-NasDiag'
VERSION = re.search(r'var Version = "(\d+\.\d+\.\d+)"',
                    (ROOT / 'internal/buildinfo/version.go').read_text(encoding='utf-8')).group(1)
MODULE = 'github.com/ugreen-nas-wqt/ugreen-nas-diag-tools'

def generate_windows_resources(executable_name, env):
    """两种 Go 产物都重新生成版本资源，避免沿用上次构建的版本或 EXE 名称。"""
    gvi = resolve_tool('goversioninfo')
    cmd = ROOT / 'cmd/diag-tools'
    numbers = [int(part) for part in VERSION.split('.')]
    info = {
        'FixedFileInfo': {'FileVersion': dict(zip(('Major','Minor','Patch','Build'), numbers+[0])),
                          'ProductVersion': dict(zip(('Major','Minor','Patch','Build'), numbers+[0])),
                          'FileFlagsMask':'3f', 'FileFlags':'00', 'FileOS':'040004', 'FileType':'01', 'FileSubType':'00'},
        'StringFileInfo': {'FileVersion': VERSION+'.0', 'ProductVersion': VERSION, 'CompanyName':'UGREEN FAE Tools',
                          'FileDescription':'NAS诊断助手', 'InternalName':Path(executable_name).stem,
                          'OriginalFilename':executable_name, 'ProductName':'NAS诊断助手', 'LegalCopyright':'Copyright (C) 2026 小王爷'},
        'VarFileInfo': {'Translation': {'LangID':'0804', 'CharsetID':'04B0'}}
    }
    metadata = cmd / 'versioninfo.generated.json'
    metadata.write_text(json.dumps(info, ensure_ascii=False, indent=2), encoding='utf-8')
    subprocess.run([gvi, '-o', str(cmd/'resource_windows_amd64.syso'), '-manifest', str(cmd/'app.manifest'),
                    '-icon', str(ROOT/'internal/desktop/assets/normal.ico'), str(metadata)], cwd=ROOT, env=env, check=True)

def verify_windows_version(executable, original_filename):
    # 用 Windows VersionInfo API 核对真实资源，两种构建均检查版本和文件名。
    api = ctypes.windll.version
    size = api.GetFileVersionInfoSizeW(str(executable), None)
    if not size:
        raise RuntimeError('EXE 缺少 Windows 版本资源')
    buf = ctypes.create_string_buffer(size)
    if not api.GetFileVersionInfoW(str(executable), 0, size, buf):
        raise RuntimeError('读取 Windows 版本资源失败')
    for key, expected in [('FileVersion',VERSION+'.0'),('ProductVersion',VERSION),('OriginalFilename',original_filename)]:
        ptr = ctypes.c_void_p()
        length = ctypes.c_uint()
        if not api.VerQueryValueW(buf, f'\\StringFileInfo\\080404b0\\{key}', ctypes.byref(ptr), ctypes.byref(length)):
            raise RuntimeError(f'缺少版本字段：{key}')
        value = ctypes.wstring_at(ptr.value, length.value).rstrip('\0')
        if value != expected:
            raise RuntimeError(f'{key} 不一致：{value}，期望 {expected}')

def trim_winui_languages(output):
    """SDK 默认复制所有原生 MUI；统一保留简体中文和英文回退，并兼容已有构建目录。"""
    for language in output.iterdir():
        if not language.is_dir() or language.name.casefold() in ('zh-cn', 'en-us'):
            continue
        resources = [language / name for name in ('Microsoft.ui.xaml.dll.mui', 'Microsoft.UI.Xaml.Phone.dll.mui')]
        if not any(resource.is_file() for resource in resources):
            continue
        # 只删除已知的 WinUI 语言文件；不沿目录链接操作，也不裁剪 PRI、XBF 或其他素材。
        if language.is_symlink() or language.is_junction():
            raise RuntimeError(f'构建语言目录是链接，请移除链接后重试：{language}')
        for resource in resources:
            resource.unlink(missing_ok=True)
        if not any(language.iterdir()):
            language.rmdir()

def build():
    parser = argparse.ArgumentParser(description='构建 NAS诊断助手；不覆盖机器级程序')
    parser.add_argument('--no-deploy', action='store_true', help='仅本地构建（默认）')
    parser.add_argument('--ui-preview', action='store_true', help='仅构建第一阶段 WinUI 预览，不替换正式 EXE')
    parser.add_argument('--winui', action='store_true', help='构建 WinUI 前端和 Go 核心到独立目录')
    parser.add_argument('--beta', type=int, metavar='N', help='构建下一正式版本的第 N 个 Beta 安装包')
    parser.add_argument('--tauri', action='store_true', help='构建独立 Rust/Tauri Windows 程序')
    parser.add_argument('--installer', action='store_true', help='构建当前用户 Inno 安装包')
    parser.add_argument('--release-notes', default='', help='安装包更新清单的纯文本说明，支持 @文件路径')
    options = parser.parse_args()
    if options.beta is not None and (not options.tauri or not options.installer or not 1 <= options.beta <= 2**64 - 1):
        parser.error('--beta N 需要 --tauri --installer，N 须为正整数')
    if options.tauri:
        if options.winui or options.ui_preview:
            raise RuntimeError('--tauri 不能与 WinUI 构建选项同时使用')
        from scripts.tauri_build import build_tauri
        build_tauri(ROOT, installer=options.installer, release_notes=options.release_notes, beta=options.beta)
        return
    if options.installer:
        if options.ui_preview: raise RuntimeError('界面预览不能打包为正式安装包')
        options.winui = True
        iscc = resolve_tool('ISCC')
    if options.ui_preview or options.winui:
        if options.ui_preview and options.winui:
            raise RuntimeError('--ui-preview 与 --winui 不能同时使用')
        # 第一阶段和正式构建共用入口，但产物完全隔离，避免把示例界面当成可分析的正式版。
        dotnet = resolve_tool('dotnet')
        output = ROOT / ('dev-data/winui-preview/app' if options.ui_preview else 'dev-data/winui/app')
        if options.installer and output.exists():
            # 正式安装包必须来自全新构建目录；部分 SDK 原生 DLL 不在 MSBuild 清理清单内。
            # 此路径固定在 dev-data 下，只存放可重建的程序产物，不是用户配置或诊断目录。
            try:
                shutil.rmtree(output)
            except PermissionError as error:
                raise RuntimeError('无法清理安装包构建目录，请先退出该目录中运行的程序后重试') from error
        output.mkdir(parents=True, exist_ok=True)
        if options.winui:
            go = resolve_tool('go')
            env = dict(os.environ, CGO_ENABLED='0', GOOS='windows', GOARCH='amd64')
            for args in [(go, 'test', './...'), (go, 'vet', './...')]:
                subprocess.run(args, cwd=ROOT, env=env, check=True)
            generate_windows_resources('ugreen-diag-core.exe', env)
            subprocess.run([go, 'build', '-trimpath', '-ldflags', f'-H=windowsgui -X {MODULE}/internal/buildinfo.Version={VERSION} -X {MODULE}/internal/buildinfo.BuildDate={datetime.date.today().isoformat()}',
                            '-o', str(output/'ugreen-diag-core.exe'), './cmd/diag-tools'], cwd=ROOT, env=env, check=True)
            verify_windows_version(output/'ugreen-diag-core.exe', 'ugreen-diag-core.exe')
        # 完整构建目录包含 WinUI 的 XBF/PRI 资源；当前 SDK 的普通 publish 会遗漏这些资源。
        command = [dotnet, 'build', str(ROOT / 'desktop/Ugreen.Desktop/Ugreen.Desktop.csproj'),
                   '-c', 'Release', '-r', 'win-x64', '--self-contained', 'true',
                   '-p:Platform=x64', f'-p:Version={VERSION}', '-p:RunAnalyzersDuringBuild=true',
                   f'-p:OutDir={output}{os.sep}']
        command.append(f'-p:DesktopPreview={str(options.ui_preview).lower()}')
        proc = subprocess.run(command, cwd=ROOT)
        if proc.returncode:
            raise RuntimeError(f'WinUI 构建失败（退出码 {proc.returncode}）')
        trim_winui_languages(output)
        # 改名前的前端不属于新产物；仅移除构建输出中的已知旧组件，防止安装包携带两个前端。
        for previous_name in ('ugreen-NAS-Diag-Tools', 'NasDiag'):
            for suffix in ('.exe', '.dll', '.deps.json', '.runtimeconfig.json', '.pdb'):
                (output / (previous_name + suffix)).unlink(missing_ok=True)
        if options.winui and not options.installer:
            # 系统自启验收只写隔离注册表键和临时快捷方式，不改用户实际启动入口。
            subprocess.run([dotnet, 'run', '--project', str(ROOT / 'desktop/Ugreen.Desktop.Tests'),
                            '-c', 'Release', '-p:RunAnalyzersDuringBuild=true'], cwd=ROOT, check=True)
        if options.installer:
            # 只打包已完成检查的自包含目录；配置、外部规则和诊断文件均不作为安装资源。
            subprocess.run([iscc, '/Q', f'/DAppVersion={VERSION}', f'/DAppSource={output}',
                            f'/DOutputPath={ROOT / "release"}', str(ROOT/'installer/ugreen.iss')], cwd=ROOT, check=True)
            package = ROOT / 'release' / f'{NAME}-{VERSION}-Setup.exe'
            notes = Path(options.release_notes[1:]).read_text(encoding='utf-8') if options.release_notes.startswith('@') else options.release_notes
            # 只生成本地发布材料。先上传完整版本包，最后替换清单；客户端不包含写入凭据。
            with package.open('rb') as content:
                digest = hashlib.file_digest(content, 'sha256').hexdigest()
            feed = {'version': VERSION, 'package': f'{VERSION}/{package.name}', 'size': package.stat().st_size,
                    'sha256': digest, 'notes': notes}
            (ROOT / 'release' / 'latest.json').write_text(json.dumps(feed, ensure_ascii=False, indent=2) + '\n', encoding='utf-8')
            subprocess.run([dotnet, 'run', '--project', str(ROOT / 'desktop/Ugreen.Desktop.Tests'),
                            '-c', 'Release', '-p:RunAnalyzersDuringBuild=true', '--', str(package)], cwd=ROOT, check=True)
            print(f'已生成安装包：{package}\n更新清单：{ROOT / "release/latest.json"}\n仅本地构建，未发布。')
        print(f'已构建：{output / (NAME + ".exe")}\n' + ('仅示例数据，未接入分析核心。' if options.ui_preview else 'WinUI 前端与 Go 核心已生成，请保留整个 app 目录。'))
        return
    go = resolve_tool('go')
    env = dict(os.environ, CGO_ENABLED='0', GOOS='windows', GOARCH='amd64')
    def run(*args):
        proc = subprocess.run(args, cwd=ROOT, env=env, capture_output=True)
        text = (proc.stdout + proc.stderr).decode('utf-8', 'replace')
        print(text.strip())
        if proc.returncode:
            raise RuntimeError(f'构建步骤失败（退出码 {proc.returncode}）：{args[0]}\n{text}')
        return text
    run(go, 'test', './...')
    run(go, 'vet', './...')
    generate_windows_resources(NAME+'.exe', env)
    release = ROOT / 'release'
    release.mkdir(exist_ok=True)
    staged = release / ('.build-'+NAME+'.exe')
    date = datetime.date.today().isoformat()
    run(go, 'build', '-trimpath', '-ldflags',
        f'-H=windowsgui -X {MODULE}/internal/buildinfo.Version={VERSION} -X {MODULE}/internal/buildinfo.BuildDate={date}',
        '-o', str(staged), './cmd/diag-tools')
    version = run(str(staged), '-version')
    if f'版本 v{VERSION}' not in version:
        raise RuntimeError('命令行版本与构建版本不一致')
    verify_windows_version(staged, NAME+'.exe')
    final = release / (NAME+'.exe')
    staged.replace(final)
    backup = release / 'backup'
    backup.mkdir(exist_ok=True)
    shutil.copy2(final, backup / f'{NAME}-v{VERSION}.exe')
    def numeric(path):
        return tuple(map(int, path.stem.rsplit('-v',1)[1].split('.')))
    archives = sorted(backup.glob(NAME+'-v*.exe'), key=numeric)
    for old in archives[:-8]:
        old.unlink()
    print(f'已构建：{final}\nWindows 版本：{VERSION}.0\n仅本地构建，未部署或发布。')

if __name__ == '__main__':
    try:
        build()
    except Exception as error:
        raise SystemExit(f'构建失败：{error}')
