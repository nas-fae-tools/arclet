"""使用独立 AppId 和用户数据验证 Tauri 安装及覆盖。"""
import argparse
import base64
import ctypes
from ctypes import wintypes
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import time
import tomllib
import uuid
import winreg

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT))
from scripts.tauri_build import build_installer, release_binaries


def wait_for(description, check, process=None, timeout=30):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline and (process is None or process.poll() is None):
        if result := check():
            return result
        time.sleep(0.1)
    code = process.poll() if process is not None else None
    raise RuntimeError(f'等待{description}失败，程序退出码：{code}')


def request_window_close(pid):
    """只向本次启动的应用主窗发送正常关闭请求。"""
    user32 = ctypes.WinDLL('user32', use_last_error=True)
    callback_type = ctypes.WINFUNCTYPE(wintypes.BOOL, wintypes.HWND, wintypes.LPARAM)
    user32.EnumWindows.argtypes = (callback_type, wintypes.LPARAM)
    user32.PostMessageW.argtypes = (wintypes.HWND, wintypes.UINT, wintypes.WPARAM, wintypes.LPARAM)
    user32.GetWindowThreadProcessId.argtypes = (wintypes.HWND, ctypes.POINTER(wintypes.DWORD))
    user32.GetWindowTextW.argtypes = (wintypes.HWND, wintypes.LPWSTR, ctypes.c_int)

    sent = False

    @callback_type
    def visit(hwnd, _):
        nonlocal sent
        owner = wintypes.DWORD()
        user32.GetWindowThreadProcessId(hwnd, ctypes.byref(owner))
        if owner.value == pid:
            title = ctypes.create_unicode_buffer(128)
            user32.GetWindowTextW(hwnd, title, len(title))
            if title.value == 'NAS诊断助手':
                sent = bool(user32.PostMessageW(hwnd, 0x0010, 0, 0))
                return False
        return True

    user32.EnumWindows(visit, 0)
    return sent


def close_window(process):
    wait_for('应用主窗口', lambda: request_window_close(process.pid), process)
    if process.wait(timeout=30) != 0:
        raise RuntimeError('应用未正常退出。')


def registry_value(path, name=''):
    try:
        with winreg.OpenKey(winreg.HKEY_CURRENT_USER, path, 0,
                            winreg.KEY_READ | winreg.KEY_WOW64_64KEY) as key:
            return winreg.QueryValueEx(key, name)[0]
    except FileNotFoundError:
        return None


def verify_update_handoff(from_binaries, to_binaries, test_key):
    """用两个本地 Beta 程序执行真实安装交接。应用须内置同一个临时 Beta 公钥。"""
    from cryptography.hazmat.primitives import hashes
    from cryptography.hazmat.primitives.asymmetric import ec
    from scripts.sign_manifest import canonical, load_private_key, to_raw

    def identity(exe):
        return json.loads(subprocess.check_output([exe, '--build-info'], timeout=15))

    current, candidate = [identity(path / 'nasdiag-tauri.exe') for path in (from_binaries, to_binaries)]
    current_base, current_number = current['version'].split('-beta.')
    next_base, next_number = candidate['version'].split('-beta.')
    if current_base != next_base or int(current_number) >= int(next_number):
        raise ValueError('请提供同一基础版本的两个递增 Beta 构建。')
    test = Path(tempfile.gettempdir()).resolve() / ('ugreen-installer-' + uuid.uuid4().hex)
    data = test / 'data'
    cache = data / 'rust-v1' / 'nasdiag-update-handoff'
    cache.mkdir(parents=True)
    installed = test / '安装 程序'
    exe = installed / 'UGREEN-NasDiag.exe'
    options = ['/VERYSILENT', '/SUPPRESSMSGBOXES', '/SP-', '/NORESTART']
    env = {**os.environ, 'WEBVIEW2_USER_DATA_FOLDER': str(test / 'webview2')}
    (data / 'config.json').write_text('{"close_to_tray":false,"tool_store_url":""}', encoding='utf-8')
    first = build_installer(ROOT, from_binaries, current['version'], '', verification_root=test)
    subprocess.run([first, *options, f'/DIR={installed}', f'/LOG={test / "fresh.log"}'], check=True, timeout=180)
    version = candidate['version']
    setup = build_installer(ROOT, to_binaries, version, '', verification_root=test)
    package = cache / f'UGREEN-NasDiag-{version}-Setup.exe'
    shutil.copyfile(setup, package)
    helper = cache / 'nasdiag-update-helper.exe'
    shutil.copyfile(exe, helper)
    with package.open('rb') as file:
        digest = hashlib.file_digest(file, 'sha256').hexdigest()
    manifest = dict(version=version, channel='beta', package=f'{version}/{package.name}',
                    size=package.stat().st_size, sha256=digest, notes='隔离更新交接')
    signature = load_private_key(test_key).sign(canonical(manifest), ec.ECDSA(hashes.SHA256()))
    manifest['sig_v2'] = base64.b64encode(to_raw(signature)).decode('ascii')
    parent = subprocess.Popen([exe, '--data-dir', data, '--installer-test-root', test], env=env)
    processes = [parent]
    try:
        session = data / 'rust-v1' / 'rust-session.json'
        wait_for('应用加载隔离会话', session.is_file, parent)
        request = dict(parent=parent.pid, exe=str(exe), test_root=str(test), data=str(cache.parent),
                       package=str(package), manifest=manifest, receive_beta_updates=True)
        rejection = subprocess.run([helper, '--apply-update'], capture_output=True, timeout=15,
                                   input=json.dumps({**request, 'manifest': {**manifest, 'size': 1}}).encode())
        if (not rejection.stdout.startswith('更新安装失败：更新清单签名校验失败。'.encode())
                or identity(exe) != current):
            raise ValueError('签名材料被修改时，更新助手应拒绝安装。')
        with (test / 'helper-stdout.log').open('wb') as stdout:
            update = subprocess.Popen([helper, '--apply-update'], stdin=subprocess.PIPE, stdout=stdout, env=env)
            processes.append(update)
            update.stdin.write(json.dumps(request).encode())
            update.stdin.close()
            output = Path(stdout.name)
            wait_for('更新助手接收', lambda: output.read_bytes().startswith(b'ready'), update)
        if parent.poll() is not None or update.poll() is not None or identity(exe) != current:
            raise ValueError('更新助手应等待父进程退出再覆盖。')
        close_window(parent)
        if update.wait(timeout=180) != 0 or identity(exe) != candidate:
            raise ValueError('更新交接后未安装目标 Beta。')
        # 重新启动的 PID 由同路径的隔离安装唯一确定。
        query = '$p=$env:NASDIAG_TEST_EXE; Get-CimInstance Win32_Process | Where-Object ExecutablePath -eq $p | Select-Object -ExpandProperty ProcessId'
        def restarted_pid():
            result = subprocess.check_output(['powershell.exe', '-NoProfile', '-Command', query],
                                             env={**env, 'NASDIAG_TEST_EXE': str(exe)}, timeout=10)
            return result.strip()
        pid = int(wait_for('更新后重新启动', restarted_pid))
        wait_for('更新后窗口关闭请求', lambda: request_window_close(pid))
        wait_for('更新后应用退出', lambda: not restarted_pid())
        print(f'已验证无效签名拒绝、等待退出、覆盖和重新启动。日志目录 {test}')
    finally:
        for process in reversed(processes):
            if process.poll() is None:
                process.kill()
                process.wait(timeout=10)
        uninstall = registry_value(
            r'Software\Microsoft\Windows\CurrentVersion\Uninstall\UGREENTest-'
            + test.name.removeprefix('ugreen-installer-') + '_is1', 'UninstallString')
        if uninstall:
            subprocess.run([uninstall.strip('"'), *options], check=True, timeout=90)


def main(beta=None):
    native = ROOT / 'desktop-tauri/src-tauri'
    binaries = release_binaries(ROOT)
    version = tomllib.loads((native / 'Cargo.toml').read_text(encoding='utf-8'))['package']['version']
    if beta is not None:
        version = f'{version}-beta.{beta}'
    revision = subprocess.check_output(['git', 'rev-parse', 'HEAD'], cwd=ROOT, text=True).strip()
    identity = uuid.uuid4().hex
    test = Path(tempfile.gettempdir()).resolve() / ('ugreen-installer-' + identity)
    test.mkdir()
    data = test / 'data'
    data.mkdir()
    installed = test / '安装 程序'
    registration = r'Software\Microsoft\Windows\CurrentVersion\Uninstall\UGREENTest-' + identity + '_is1'
    installer = build_installer(ROOT, binaries, version, '', verification_root=test)
    executable = installed / 'UGREEN-NasDiag.exe'
    options = ['/VERYSILENT', '/SUPPRESSMSGBOXES', '/SP-', '/NORESTART']
    classes = rf'Software\UGREEN-Diagnostic-Installer-Tests\{test.name}\Classes'
    context = classes + r'\Directory\shell\NasDiag.Analyze\command'
    archive = classes + r'\Directory\shell\NasDiag.Archive\command'
    protocol = classes + r'\nasdiag-tauri-report\shell\open\command'
    monitor = test / 'logs-to-watch'
    monitor.mkdir()
    old_report = monitor / 'diag_fixture' / 'report' / 'report.html'
    old_report.parent.mkdir(parents=True)
    old_report.write_text('隔离历史报告', encoding='utf-8')
    old_source = monitor / 'diag_fixture.tgz'
    old_source.write_bytes(b'isolated legacy package')
    fixture = data / 'config.json'
    config = json.dumps(dict(autostart=False, watch_dirs=[str(monitor)], monitor_enabled=False,
                             close_to_tray=False, tool_store_url=''))
    fixture.write_text(config, encoding='utf-8')
    history = data / 'processed.json'
    records = json.dumps({str(old_source): dict(status='ok', time=1700000000,
                                                output_dir=str(old_report.parent.parent))})
    history.write_text(records, encoding='utf-8')

    def run(program, *args):
        subprocess.run([program, *options, *args], timeout=180, check=True)

    def check_installed():
        with winreg.OpenKey(winreg.HKEY_CURRENT_USER, registration, 0, winreg.KEY_READ | winreg.KEY_WOW64_64KEY) as key:
            if winreg.QueryValueEx(key, 'DisplayVersion')[0] != version:
                raise ValueError('隔离安装登记的版本错误')
            if winreg.QueryValueEx(key, 'Publisher')[0] != 'Arclet':
                raise ValueError('隔离安装登记的发布者不是 Arclet')
            if Path(winreg.QueryValueEx(key, 'InstallLocation')[0]) != installed:
                raise ValueError('覆盖安装没有沿用原目录')
            uninstall = Path(winreg.QueryValueEx(key, 'UninstallString')[0].strip('"'))
        info = json.loads(subprocess.check_output([executable, '--build-info'], timeout=15))
        if info != {'version': version, 'revision': revision, 'channel': 'beta' if beta is not None else 'stable'}:
            raise ValueError('安装后的主程序版本、提交或更新通道不符')
        if not (installed / 'ugreen-diag-core.exe').is_file() or uninstall.parent != installed:
            raise ValueError('核心助手或卸载器未正确安装')
        return uninstall

    run(installer, f'/DIR={installed}', '/TASKS=contextmenu', f'/LOG={test / "fresh.log"}')
    check_installed()
    for key, flag in ((context, '--shell-analyze'), (archive, '--shell-archive'),
                      (protocol, '--open-report-folder')):
        command = registry_value(key)
        if not command or not command.startswith(f'"{executable}" {flag} "%1"'):
            raise ValueError(f'隔离注册表入口未正确登记：{flag}')
    env = {**os.environ, 'WEBVIEW2_USER_DATA_FOLDER': str(test / 'webview2')}
    process = subprocess.Popen([executable, '--data-dir', data, '--installer-test-root', test],
                               env=env, creationflags=subprocess.CREATE_NO_WINDOW)
    try:
        session = data / 'rust-v1' / 'rust-session.json'
        wait_for('旧数据导入完成', session.is_file, process)
        imported = json.loads(session.read_text(encoding='utf-8'))
        if (imported['config']['watch_dirs'] != [str(monitor)]
                or not any(Path(task['source']) == old_source for task in imported['tasks'])):
            raise ValueError('旧监控目录或处理历史未恢复。')
        before = executable.read_bytes()
        blocked = subprocess.run([installer, *options, f'/LOG={test / "blocked.log"}'], timeout=60)
        if blocked.returncode == 0 or process.poll() is not None or executable.read_bytes() != before:
            raise ValueError('应用运行期间的静默安装未拒绝覆盖。')
        close_window(process)
    finally:
        if process.poll() is None:
            process.terminate()
            process.wait(timeout=10)
    run(installer, '/TASKS=', f'/LOG={test / "upgrade.log"}')
    uninstall = check_installed()
    if registry_value(context) is not None or registry_value(archive) is not None or registry_value(protocol) is None:
        raise ValueError('关闭右键菜单时应独立保留报告协议。')
    run(uninstall, f'/LOG={test / "uninstall.log"}')
    if (executable.exists() or registry_value(protocol) is not None
            or fixture.read_text(encoding='utf-8') != config or history.read_text(encoding='utf-8') != records
            or not session.is_file() or not old_source.is_file() or not old_report.is_file()):
        raise ValueError('卸载未移除程序，或测试数据发生变化')
    print(f'Tauri {version} 隔离安装、旧数据导入、运行中拒绝覆盖、系统入口和卸载通过。日志目录 {test}')


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument('--beta', type=int, help='验收指定序号的 Beta 安装包')
    mode.add_argument('--beta-handoff', nargs=3, type=Path, metavar=('FROM', 'TO', 'TEST_KEY'))
    arguments = parser.parse_args()
    if arguments.beta_handoff:
        verify_update_handoff(*(path.resolve(strict=True) for path in arguments.beta_handoff))
    else:
        main(arguments.beta)
