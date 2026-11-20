"""使用相同安装脚本和产物验收生命周期；测试 AppId、HKCU 键和数据目录全部隔离。"""
import argparse
import ctypes
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import uuid
import winreg

from dev import resolve_tool

sys.stdout.reconfigure(encoding='utf-8')
root = Path(__file__).resolve().parents[1]
parser = argparse.ArgumentParser()
parser.add_argument('--iscc', help='Inno 编译器路径；默认按 ISCC、PATH、仓库和标准安装目录查找')
parser.add_argument('--payload', default=str(root / 'dev-data/winui/app'))
parser.add_argument('--output', default=str(root / 'dev-data/winui/installation'))
options = parser.parse_args()
options.iscc = resolve_tool('ISCC', options.iscc)
payload, output = Path(options.payload).resolve(), Path(options.output).resolve()
output.mkdir(parents=True, exist_ok=True)
identity = uuid.uuid4().hex
test = Path(tempfile.gettempdir()) / ('ugreen-installer-' + identity)
test.mkdir()
installed = test / '旧安装 位置'
data = test / 'data'
data.mkdir()
config = data / 'config.json'
startup_key = 'Software\\UGREEN-Diagnostic-Installer-Tests\\' + test.name
context_key = startup_key + '\\Classes'
report_protocol_key = context_key + '\\ugreen-nasdiag-report'
report_protocol_command = report_protocol_key + '\\shell\\open\\command'
context_entries = ['AllFilesystemObjects', 'Directory']
uninstall_key = 'Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\UGREENTest-' + identity + '_is1'
installer = output / 'ugreen-installer-verification.exe'
checks, cases = [], []
completed = False


def check(condition, message):
    if not condition:
        raise AssertionError(message)
    checks.append(message)
    print(message, flush=True)


def run(command, expected=0, timeout=120):
    process = subprocess.run([str(arg) for arg in command], capture_output=True, timeout=timeout)
    cases.append(dict(command=[str(arg) for arg in command], exit=process.returncode))
    if expected is not None and process.returncode != expected:
        raise AssertionError(f'命令退出码 {process.returncode}：{command}\n{process.stdout.decode("utf-8", "replace")}\n{process.stderr.decode("utf-8", "replace")}')
    return process


def install(label, expected=0, directory=None, tasks=None):
    command = [installer, '/VERYSILENT', '/SUPPRESSMSGBOXES', '/SP-', '/NORESTART', f'/LOG={test / (label + ".log")}']
    if directory is not None:
        command.append(f'/DIR={directory}')
    if tasks is not None:
        command.append(f'/TASKS={tasks}')
    return run(command, expected)


def read_value(path, name):
    try:
        with winreg.OpenKey(winreg.HKEY_CURRENT_USER, path, 0, winreg.KEY_READ | winreg.KEY_WOW64_64KEY) as key:
            return winreg.QueryValueEx(key, name)[0]
    except FileNotFoundError:
        return None


def write_value(path, name, value):
    with winreg.CreateKeyEx(winreg.HKEY_CURRENT_USER, path, 0, winreg.KEY_WRITE | winreg.KEY_WOW64_64KEY) as key:
        winreg.SetValueEx(key, name, 0, winreg.REG_SZ, value)


def uninstall(label, expected=0):
    # 原生卸载器重新安装后可能是 unins001；以卸载登记为准，不猜测文件名。
    command = read_value(uninstall_key, 'UninstallString')
    executable = command.split('"')[1] if command.startswith('"') else command
    return run([executable, '/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART', f'/LOG={test / (label + ".log")}'], expected)


try:
    version = json.loads((payload / 'UGREEN-NasDiag.runtimeconfig.json').read_text())  # 实际自包含产物
    check(version['runtimeOptions'].get('includedFrameworks') is not None, '.NET 自包含运行时随安装目录部署')
    product = run([payload / 'UGREEN-NasDiag.exe', '-version']).stdout.decode('utf-8')
    check('UGREEN-NasDiag' in product, 'CLI 使用新的 UGREEN 程序名称')
    import re
    number = re.search(r'v(\d+\.\d+\.\d+)', product).group(1)
    run([options.iscc, '/Q', f'/DAppVersion={number}', f'/DAppSource={payload}', f'/DOutputPath={output}',
         f'/DVerificationId={identity}', f'/DVerificationRoot={test}', root / 'installer/ugreen.iss'])
    # 首次安装选择不同于编译默认值的旧位置；升级省略 /DIR，验证确实沿用登记位置。
    install('fresh-install', directory=installed)
    executable = installed / 'UGREEN-NasDiag.exe'
    core = installed / 'ugreen-diag-core.exe'
    check(executable.is_file() and core.is_file(), '当前用户首次安装部署前端和 Go 核心')
    check(read_value(uninstall_key, 'DisplayVersion') == number, '当前用户卸载信息登记正确版本')
    check(read_value(uninstall_key, 'DisplayName') == 'NAS诊断助手', '卸载列表使用短名称')
    check(read_value(uninstall_key, 'InstallLocation').rstrip('\\') == str(installed), '安装目录可包含中文及空格')
    check(read_value(startup_key, 'test') is None and not (test / 'startup.lnk').exists(), '新安装不开启自启')
    check(read_value(report_protocol_key, 'URL Protocol') == '' and
          read_value(report_protocol_command, '') == f'"{executable}" --open-report-folder "%1"', '首次安装注册报告目录协议')
    for entry in context_entries:
        key = context_key + '\\' + entry + '\\shell\\NasDiag.Analyze'
        check(read_value(key, 'MultiSelectModel') == 'Single' and
              read_value(key + '\\command', '') == f'"{executable}" --shell-analyze "%1"', '首次安装默认启用单选右键菜单，命令保留中文空格路径')
    for entry in context_entries:
        archive_key = context_key + '\\' + entry + '\\shell\\NasDiag.Archive'
        check(read_value(archive_key, 'MultiSelectModel') == 'Single' and
              read_value(archive_key + '\\command', '') == f'"{executable}" --shell-archive "%1"', '首次安装同时启用单选归档菜单')
    check((installed / 'Microsoft.WindowsAppRuntime.dll').exists() and (installed / 'coreclr.dll').exists(), 'Windows App SDK 和 .NET 运行文件完整部署')
    check(not list(installed.rglob('*.pdb')), '安装包不部署调试符号')
    run([executable, '-version'])
    check(True, '安装后的 CLI 可通过同名 EXE 执行')

    # 模拟旧安装登记版本和旧核心文件；升级须复用 AppId、恢复组件并保留用户内容。
    config_text = json.dumps(dict(autostart=True, open_mode='none', watch_dirs=[], hotkey_enabled=False, clean_enabled=False), ensure_ascii=False)
    config.write_text(config_text, encoding='utf-8')
    (data / 'processed.json').write_text('{"legacy":{"size":123,"time":1.5,"status":"ok"}}', encoding='utf-8')
    old = test / '旧版 程序'
    old.mkdir()
    old_exe = old / 'ugreen-NAS-Diag-Tools.exe'
    shutil.copy2(executable, old_exe)
    rule_text = '{"rules":[]}'
    (old / 'rules.json').write_text(rule_text, encoding='utf-8')
    write_value(startup_key, 'test', f'"{old_exe}" --silent')
    write_value(uninstall_key, 'DisplayVersion', '0.9.0')
    write_value(uninstall_key, 'DisplayName', 'UGREEN NAS 诊断助手')
    core.write_bytes(b'old core placeholder')
    owned_old = installed / 'ugreen-NAS-Diag-Tools.exe'
    owned_old.write_bytes(b'old frontend placeholder')
    for suffix in ('.dll', '.deps.json', '.runtimeconfig.json', '.pdb'):
        (installed / ('ugreen-NAS-Diag-Tools' + suffix)).write_text('old component', encoding='utf-8')
    # 模拟旧安装的快捷方式，位置限制在本次 TEMP 验证目录。
    # 通过实际apphost启用测试manifest的UTF-8 ACP，并读回目标；BOM只影响脚本解码，
    # 不能保证英文Windows的PowerShell COM快捷方式保留中文目标路径。
    fixture_executable = root / 'desktop/Ugreen.Desktop.Tests/bin/Release/net10.0-windows10.0.19041.0/Ugreen.Desktop.Tests.exe'
    if not fixture_executable.is_file():
        raise RuntimeError('缺少UTF-8快捷方式fixture程序，请先完成统一安装包构建与.NET检查。')
    run([fixture_executable, '--installer-shortcut-fixture', test])
    install('upgrade')
    check(core.read_bytes() == (payload / core.name).read_bytes(), '覆盖升级恢复旧核心文件')
    check(read_value(uninstall_key, 'DisplayVersion') == number, '覆盖升级更新原卸载登记')
    check(read_value(uninstall_key, 'InstallLocation').rstrip('\\') == str(installed), '改名升级沿用原安装位置')
    check(not owned_old.exists() and not list(installed.glob('ugreen-NAS-Diag-Tools.*')), '改名升级移除本安装旧前端组件')
    check((test / 'programs/NAS诊断助手/NAS诊断助手.lnk').is_file() and (test / 'desktop/NAS诊断助手.lnk').is_file(), '改名升级提供新的开始菜单和桌面快捷方式')
    check(not (test / 'programs/UGREEN NAS 诊断助手/UGREEN NAS 诊断助手.lnk').exists() and not (test / 'desktop/UGREEN NAS 诊断助手.lnk').exists(), '改名升级移除指向本安装的旧快捷方式')
    check(config.read_text(encoding='utf-8') == config_text, '升级保留有效配置和不自动打开选项')
    check((data / 'processed.json').read_text(encoding='utf-8').startswith('{"legacy"'), '升级保留原处理记录')
    check((installed / 'rules.json').read_text(encoding='utf-8') == rule_text, '从旧自启 EXE 旁迁移外部规则')
    check(read_value(startup_key, 'test') == f'"{executable}" --silent', '升级自启入口指向安装目录且静默启动')

    (installed / 'rules.json').write_text('user rule fixture', encoding='utf-8')
    install('reinstall')
    check(read_value(context_key + '\\Directory\\shell\\NasDiag.Analyze\\command', '') == f'"{executable}" --shell-analyze "%1"', '升级保留启用右键菜单的安装选择')
    check((installed / 'rules.json').read_text(encoding='utf-8') == 'user rule fixture', '重复安装保留现有外部规则')
    kernel = ctypes.WinDLL('kernel32', use_last_error=True)
    kernel.CreateMutexW.restype = ctypes.c_void_p
    kernel.CreateMutexW.argtypes = [ctypes.c_void_p, ctypes.c_int, ctypes.c_wchar_p]
    mutex = kernel.CreateMutexW(None, False, 'UGREEN-NAS-Diag-Tools-Test-' + identity)
    try:
        blocked = install('running-blocked', expected=None)
        check(blocked.returncode != 0, '静默安装在程序运行时拒绝覆盖')
        blocked = uninstall('running-uninstall-blocked', expected=None)
        check(blocked.returncode != 0 and read_value(startup_key, 'test') == f'"{executable}" --silent', '运行时取消卸载不修改自启入口')
    finally:
        kernel.CloseHandle.argtypes = [ctypes.c_void_p]
        kernel.CloseHandle(mutex)
    uninstall('uninstall')
    check(not executable.exists() and not core.exists(), '卸载移除程序组件')
    check(read_value(uninstall_key, 'DisplayVersion') is None, '卸载移除当前用户程序登记')
    check(read_value(startup_key, 'test') is None, '卸载移除本安装拥有的自启入口')
    check(read_value(report_protocol_key, 'URL Protocol') is None and read_value(report_protocol_command, '') is None,
          '卸载移除本安装拥有的报告目录协议')
    check(all(read_value(context_key + '\\' + entry + '\\shell\\' + verb, 'MultiSelectModel') is None
              for entry in context_entries for verb in ('NasDiag.Analyze', 'NasDiag.Archive')), '卸载移除本安装拥有的所有右键菜单')
    check(config.read_text(encoding='utf-8') == config_text and (data / 'processed.json').exists(), '卸载保留配置与处理记录')
    check((installed / 'rules.json').read_text(encoding='utf-8') == 'user rule fixture' and (old / 'rules.json').exists(), '卸载保留外部规则和旧目录')

    (installed / 'rules.json').unlink()  # 本脚本创建的测试文件，恢复有效规则以验证后续 CLI。
    install('install-again', directory=installed)
    check(read_value(startup_key, 'test') == f'"{executable}" --silent', '重新安装沿用保留的自启偏好')
    foreign = test / 'other.exe'
    foreign.write_text('fixture', encoding='utf-8')
    write_value(startup_key, 'test', f'"{foreign}" --silent')
    uninstall('uninstall-foreign-entry')
    check(read_value(startup_key, 'test') == f'"{foreign}" --silent', '卸载保留已改指向其它程序的同名入口')
    config.write_text('{"autostart":false,"open_mode":"none"}', encoding='utf-8')
    install('disabled-preference', directory=installed)
    check(read_value(startup_key, 'test') is None, '已有关闭偏好清除陈旧自启，不自动启用')
    # 保留最终安装，供真实 UI 与 CLI 验证使用；仅占用隔离测试 AppId。
    check(config.read_text(encoding='utf-8') == '{"autostart":false,"open_mode":"none"}', '禁用偏好升级不改写配置')
    install('context-menu-off', tasks='')
    check(all(read_value(context_key + '\\' + entry + '\\shell\\' + verb, 'MultiSelectModel') is None
              for entry in context_entries for verb in ('NasDiag.Analyze', 'NasDiag.Archive')), '安装时取消勾选移除本安装菜单')
    install('context-menu-off-upgrade')
    check(read_value(context_key + '\\Directory\\shell\\NasDiag.Analyze', 'MultiSelectModel') is None, '升级保留关闭菜单的安装选择')
    check(read_value(context_key + '\\Directory\\shell\\NasDiag.Archive', 'MultiSelectModel') is None, '关闭菜单的安装选择同时移除归档入口')
    check(read_value(report_protocol_command, '') == f'"{executable}" --open-report-folder "%1"', '关闭右键菜单仍保留报告目录协议')
    install('context-menu-on', tasks='contextmenu')
    installed = test / '迁移后的 安装目录'
    install('context-menu-relocated', directory=installed)
    executable = installed / 'UGREEN-NasDiag.exe'
    check(read_value(context_key + '\\Directory\\shell\\NasDiag.Analyze\\command', '') == f'"{executable}" --shell-analyze "%1"', '安装目录变化后菜单更新为新 EXE 路径')
    check(read_value(context_key + '\\Directory\\shell\\NasDiag.Archive\\command', '') == f'"{executable}" --shell-archive "%1"', '安装目录变化后归档菜单更新 EXE 路径')
    check(read_value(report_protocol_command, '') == f'"{executable}" --open-report-folder "%1"', '安装目录变化后报告协议更新 EXE 路径')
    foreign_menu = context_key + '\\Directory\\shell\\NasDiag.Analyze\\command'
    foreign_archive_menu = context_key + '\\Directory\\shell\\NasDiag.Archive\\command'
    write_value(foreign_menu, '', f'"{foreign}" --shell-analyze "%1"')
    write_value(foreign_archive_menu, '', f'"{foreign}" --shell-archive "%1"')
    write_value(report_protocol_command, '', f'"{foreign}" --open-report-folder "%1"')
    uninstall('context-menu-foreign-uninstall')
    check(read_value(foreign_menu, '') == f'"{foreign}" --shell-analyze "%1"', '卸载保留已改指向其它程序的同名菜单')
    check(read_value(foreign_archive_menu, '') == f'"{foreign}" --shell-archive "%1"', '卸载保留已改指向其它安装的归档菜单')
    check(read_value(report_protocol_command, '') == f'"{foreign}" --open-report-folder "%1"', '卸载保留已改指向其它安装的报告协议')
    install('context-menu-final-install', directory=installed, tasks='contextmenu')
    run(['powershell', '-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', root / 'scripts/verify_installer_close.ps1',
         '-Installer', installer, '-Executable', executable, '-TestRoot', test, '-Output', output / 'native-close'], timeout=360)
    check(True, '真实 WinUI 与核心通过原生关闭、取消、拒绝覆盖和安装后启动验收')
    completed = True
finally:
    record = dict(checks=checks, cases=cases, test_directory=str(test), executable=str(installed / 'UGREEN-NasDiag.exe'),
                  test_app_id='UGREENTest-' + identity, startup_registry=startup_key,
                  status='passed' if completed else 'incomplete')
    (output / 'installer-results.json').write_text(json.dumps(record, ensure_ascii=False, indent=2), encoding='utf-8')
    print(f'安装验收 {len(checks)} 项；测试目录：{test}', flush=True)
