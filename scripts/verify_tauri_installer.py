"""使用独立 AppId 和用户数据验证 Tauri 安装及覆盖。"""
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import tomllib
import uuid
import winreg

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT))
from scripts.tauri_build import build_installer


def main():
    native = ROOT / 'desktop-tauri/src-tauri'
    target = Path(os.environ.get('CARGO_TARGET_DIR', native / 'target'))
    binaries = (native / target).resolve() / 'release'
    version = tomllib.loads((native / 'Cargo.toml').read_text(encoding='utf-8'))['package']['version']
    revision = subprocess.check_output(['git', 'rev-parse', 'HEAD'], cwd=ROOT, text=True).strip()
    identity = uuid.uuid4().hex
    test = Path(tempfile.gettempdir()).resolve() / ('ugreen-installer-' + identity)
    test.mkdir()
    data = test / 'data'
    data.mkdir()
    installed = test / '中文 安装目录'
    registration = r'Software\Microsoft\Windows\CurrentVersion\Uninstall\UGREENTest-' + identity + '_is1'
    installer = build_installer(ROOT, binaries, version, '', verification_root=test)
    executable = installed / 'UGREEN-NasDiag.exe'
    options = ['/VERYSILENT', '/SUPPRESSMSGBOXES', '/SP-', '/NORESTART']

    def run(program, *args):
        subprocess.run([program, *options, *args], timeout=180, check=True)

    def check_installed():
        with winreg.OpenKey(winreg.HKEY_CURRENT_USER, registration, 0, winreg.KEY_READ | winreg.KEY_WOW64_64KEY) as key:
            if winreg.QueryValueEx(key, 'DisplayVersion')[0] != version:
                raise ValueError('隔离安装登记的版本错误')
            if Path(winreg.QueryValueEx(key, 'InstallLocation')[0]) != installed:
                raise ValueError('覆盖安装没有沿用原目录')
            uninstall = Path(winreg.QueryValueEx(key, 'UninstallString')[0].strip('"'))
        info = json.loads(subprocess.check_output([executable, '--build-info'], timeout=15))
        if info != {'version': version, 'revision': revision, 'channel': 'stable'}:
            raise ValueError('安装后的主程序版本、提交或更新通道不符')
        if not (installed / 'ugreen-diag-core.exe').is_file() or uninstall.parent != installed:
            raise ValueError('核心助手或卸载器未正确安装')
        return uninstall

    run(installer, f'/DIR={installed}', f'/LOG={test / "fresh.log"}')
    check_installed()
    fixture = data / 'config.json'
    config = '{"autostart":true,"watch_dirs":[]}'
    fixture.write_text(config, encoding='utf-8')
    run(installer, f'/LOG={test / "upgrade.log"}')
    uninstall = check_installed()
    run(uninstall, f'/LOG={test / "uninstall.log"}')
    if executable.exists() or fixture.read_text(encoding='utf-8') != config:
        raise ValueError('卸载未移除程序，或测试数据发生变化')
    print(f'Tauri {version} 首次安装、覆盖和卸载通过。隔离日志目录 {test}')


if __name__ == '__main__':
    main()
