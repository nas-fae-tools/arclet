# -*- coding: utf-8 -*-
"""统一 Windows 构建：先完成测试和版本校验，再替换交付产物；默认只在项目内构建。"""
import argparse
import ctypes
import datetime
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys

sys.stdout.reconfigure(encoding='utf-8')
sys.stderr.reconfigure(encoding='utf-8')

ROOT = Path(__file__).resolve().parent
NAME = 'ugreen-NAS-Diag-Tools'
VERSION = re.search(r'var Version = "(\d+\.\d+\.\d+)"',
                    (ROOT / 'internal/buildinfo/version.go').read_text(encoding='utf-8')).group(1)
MODULE = 'github.com/ugreen-nas-wqt/ugreen-nas-diag-tools'

def build():
    parser = argparse.ArgumentParser(description='构建 Go 单进程 NAS 诊断工具；不覆盖机器级程序')
    parser.add_argument('--no-deploy', action='store_true', help='仅本地构建（默认）')
    parser.parse_args()
    go = os.environ.get('GO') or shutil.which('go')
    gvi = os.environ.get('GOVERSIONINFO') or shutil.which('goversioninfo')
    if not gvi:
        local = ROOT / 'envs/tools/goversioninfo.exe'
        gvi = str(local) if local.is_file() else None
    if not go or not gvi:
        raise RuntimeError('缺少 Go 或 goversioninfo，请查看 README 的构建说明')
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
    cmd = ROOT / 'cmd/diag-tools'
    numbers = [int(part) for part in VERSION.split('.')]
    info = {
        'FixedFileInfo': {'FileVersion': dict(zip(('Major','Minor','Patch','Build'), numbers+[0])),
                          'ProductVersion': dict(zip(('Major','Minor','Patch','Build'), numbers+[0])),
                          'FileFlagsMask':'3f', 'FileFlags':'00', 'FileOS':'040004', 'FileType':'01', 'FileSubType':'00'},
        'StringFileInfo': {'FileVersion': VERSION+'.0', 'ProductVersion': VERSION, 'CompanyName':'UGREEN FAE Tools',
                          'FileDescription':'UGREEN NAS 诊断工具（监控与日志分析，Go 单进程）', 'InternalName':NAME,
                          'OriginalFilename':NAME+'.exe', 'ProductName':NAME, 'LegalCopyright':'Copyright (C) 2026 小王爷'},
        'VarFileInfo': {'Translation': {'LangID':'0804', 'CharsetID':'04B0'}}
    }
    metadata = cmd / 'versioninfo.generated.json'
    metadata.write_text(json.dumps(info, ensure_ascii=False, indent=2), encoding='utf-8')
    run(gvi, '-o', str(cmd/'resource_windows_amd64.syso'), '-manifest', str(cmd/'app.manifest'),
        '-icon', str(ROOT/'internal/desktop/assets/normal.ico'), str(metadata))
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
    # 沿用 Windows VersionInfo API 校验，避免字节串检查把错误版本当成通过。
    api = ctypes.windll.version
    size = api.GetFileVersionInfoSizeW(str(staged), None)
    if not size:
        raise RuntimeError('EXE 缺少 Windows 版本资源')
    buf = ctypes.create_string_buffer(size)
    if not api.GetFileVersionInfoW(str(staged), 0, size, buf):
        raise RuntimeError('读取 Windows 版本资源失败')
    for key, expected in [('FileVersion',VERSION+'.0'),('ProductVersion',VERSION),('OriginalFilename',NAME+'.exe')]:
        ptr = ctypes.c_void_p()
        length = ctypes.c_uint()
        if not api.VerQueryValueW(buf, f'\\StringFileInfo\\080404b0\\{key}', ctypes.byref(ptr), ctypes.byref(length)):
            raise RuntimeError(f'缺少版本字段：{key}')
        value = ctypes.wstring_at(ptr.value, length.value).rstrip('\0')
        if value != expected:
            raise RuntimeError(f'{key} 不一致：{value}，期望 {expected}')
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
