"""隔离 AppId 验证安装助手、父进程交接及更新后监控；不连接正式服务器或写正式用户配置。"""
import argparse
import ctypes
from ctypes import wintypes
import hashlib
import io
import json
import os
import re
from pathlib import Path
import shutil
import socket
import subprocess
import sys
import tarfile
import tempfile
import time
import uuid
import winreg

from dev import resolve_tool

sys.stdout.reconfigure(encoding='utf-8')
root = Path(__file__).resolve().parents[1]
parser = argparse.ArgumentParser()
parser.add_argument('--iscc', help='Inno 编译器路径；默认按 ISCC、PATH、仓库和标准安装目录查找')
parser.add_argument('--payload', default=str(root / 'dev-data/winui/app'))
parser.add_argument('--output', default=str(root / 'dev-data/monitor-update/installation-update'))
options = parser.parse_args()
iscc = resolve_tool('ISCC', options.iscc)
payload, output = Path(options.payload).resolve(), Path(options.output).resolve()
output.mkdir(parents=True, exist_ok=True)
identity = uuid.uuid4().hex
test = Path(tempfile.gettempdir()) / ('ugreen-installer-' + identity)
test.mkdir()
installed, data, packages = test / '安装 程序', test / 'data', test / 'packages'
data.mkdir(); packages.mkdir()
key_name = 'Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\UGREENTest-' + identity + '_is1'
checks = []
parent = helper = waiting_core = None
status = 'failed'

def check(condition, message):
    assert condition, message
    checks.append(message)
    print(message, flush=True)

def run(arguments):
    result = subprocess.run([str(value) for value in arguments], capture_output=True, timeout=120)
    assert result.returncode == 0, (arguments, result.stdout.decode('utf-8','replace'), result.stderr.decode('utf-8','replace'))
    return result

def value(name):
    with winreg.OpenKey(winreg.HKEY_CURRENT_USER, key_name, 0, winreg.KEY_READ | winreg.KEY_WOW64_64KEY) as key:
        return winreg.QueryValueEx(key, name)[0]

def installed_window():
    result = []
    user, kernel = ctypes.windll.user32, ctypes.windll.kernel32
    user.GetWindowThreadProcessId.argtypes = [wintypes.HWND, ctypes.POINTER(wintypes.DWORD)]
    user.GetWindowTextW.argtypes = [wintypes.HWND, wintypes.LPWSTR, ctypes.c_int]
    user.PostMessageW.argtypes = [wintypes.HWND, wintypes.UINT, wintypes.WPARAM, wintypes.LPARAM]
    kernel.OpenProcess.restype = wintypes.HANDLE
    kernel.OpenProcess.argtypes = [wintypes.DWORD, wintypes.BOOL, wintypes.DWORD]
    kernel.QueryFullProcessImageNameW.argtypes = [wintypes.HANDLE, wintypes.DWORD, wintypes.LPWSTR, ctypes.POINTER(wintypes.DWORD)]
    kernel.CloseHandle.argtypes = [wintypes.HANDLE]
    callback_type = ctypes.WINFUNCTYPE(wintypes.BOOL, wintypes.HWND, wintypes.LPARAM)
    def visit(window, _):
        process = wintypes.DWORD()
        user.GetWindowThreadProcessId(window, ctypes.byref(process))
        handle = kernel.OpenProcess(0x1000, False, process.value)
        if handle:
            try:
                size = wintypes.DWORD(32768); name = ctypes.create_unicode_buffer(size.value)
                if kernel.QueryFullProcessImageNameW(handle,0,name,ctypes.byref(size)) and os.path.normcase(name.value) == os.path.normcase(str(installed / 'UGREEN-NasDiag.exe')):
                    title = ctypes.create_unicode_buffer(256)
                    user.GetWindowTextW(window,title,256)
                    if title.value == 'NAS诊断助手' or title.value.startswith('NAS诊断助手 v'): result.append(window)
            finally: kernel.CloseHandle(handle)
        return True
    user.EnumWindows(callback_type(visit),0)
    return result

try:
    with socket.socket() as gate:
        gate.bind(('127.0.0.1',53217))
    version = re.search(r'var Version = "(\d+\.\d+\.\d+)"',
                        (root / 'internal/buildinfo/version.go').read_text(encoding='utf-8')).group(1)
    run([iscc,'/Q',f'/DAppVersion={version}',f'/DAppSource={payload}',f'/DOutputPath={packages}',
         f'/DVerificationId={identity}',f'/DVerificationRoot={test}',root / 'installer/ugreen.iss'])
    installer = packages / 'ugreen-installer-verification.exe'
    run([installer,'/VERYSILENT','/SUPPRESSMSGBOXES','/NORESTART',f'/DIR={installed}'])
    executable, core = installed / 'UGREEN-NasDiag.exe', installed / 'ugreen-diag-core.exe'
    check(executable.is_file() and core.is_file(),'隔离安装部署完整前端、核心及运行时')
    watch = test / '监控 日志'; watch.mkdir()
    archive = watch / 'diag_before-update.tgz'
    with tarfile.open(archive,'w:gz') as package:
        body = b'ordinary diagnostic log\n'
        entry = tarfile.TarInfo('var/log/messages'); entry.size=len(body)
        package.addfile(entry,io.BytesIO(body))
    config = dict(watch_dirs=[str(watch)], monitor_enabled=True, close_to_tray=False, autostart=False, open_mode='none',
                  clean_enabled=False, update_check=False, hotkey_enabled=False)
    (data / 'config.json').write_text(json.dumps(config,ensure_ascii=False),encoding='utf-8')
    (installed / 'rules.json').write_bytes((root / 'internal/analyzer/rules.json').read_bytes())
    rules = (installed / 'rules.json').read_bytes()
    with winreg.OpenKey(winreg.HKEY_CURRENT_USER,key_name,0,winreg.KEY_WRITE | winreg.KEY_WOW64_64KEY) as key:
        winreg.SetValueEx(key,'DisplayVersion',0,winreg.REG_SZ,'0.9.0')
    # 用真实核心独立保持运行，验证父窗口先退出时仍不能覆盖它。
    waiting_core = subprocess.Popen([str(core),'--core-service','--data-dir',str(test / '等待 核心')],stdin=subprocess.PIPE,stdout=subprocess.DEVNULL,stderr=subprocess.PIPE)
    parent = subprocess.Popen([str(executable),'--preview-page=update','--data-dir',str(data)])
    time.sleep(2)
    helper_path = packages / 'nasdiag-update-helper.exe'
    shutil.copy2(payload / 'ugreen-diag-core.exe',helper_path)
    request = dict(parent=parent.pid,core=waiting_core.pid,executable=str(executable),installer=str(installer),version=version,
                   sha256=hashlib.sha256(installer.read_bytes()).hexdigest(),data_dir=str(data),test_root=str(test))
    rejected = subprocess.run([str(helper_path),'--apply-update'],input=json.dumps(dict(request,sha256='0'*64)).encode(),capture_output=True,timeout=15)
    check(rejected.returncode != 0 and value('DisplayVersion')=='0.9.0','校验失败拒绝安装，保留原程序和安装包')
    helper = subprocess.Popen([str(helper_path),'--apply-update'],stdin=subprocess.PIPE,stdout=subprocess.PIPE,stderr=subprocess.PIPE)
    helper.stdin.write((json.dumps(request)+'\n').encode()); helper.stdin.flush(); helper.stdin.close(); helper.stdin=None
    check(helper.stdout.readline().decode().strip()=='ready','助手确认安装身份、文件校验和父进程句柄后就绪')
    time.sleep(0.3)
    check(helper.poll() is None and parent.poll() is None and value('DisplayVersion')=='0.9.0','父进程未退出时不覆盖安装，不强制终止程序')
    # 这里只终止本测试创建的示例父窗口，它不运行分析任务；生产助手自身不会终止父进程。
    parent.terminate(); parent.wait(timeout=10)
    time.sleep(0.3)
    check(helper.poll() is None and waiting_core.poll() is None and value('DisplayVersion')=='0.9.0','前端退出后仍等待真实核心结束，期间不覆盖安装')
    waiting_core.stdin.write(b'{"id":"stop","method":"shutdown"}\n'); waiting_core.stdin.flush()
    waiting_core.communicate(timeout=15)
    _, errors = helper.communicate(timeout=90)
    check(helper.returncode==0, '覆盖安装并重启成功：'+errors.decode('utf-8','replace'))
    check(value('DisplayVersion')==version and core.read_bytes()==(payload / 'ugreen-diag-core.exe').read_bytes(),'覆盖更新登记版本，并通过前端与核心版本复核')
    check(value('InstallLocation').rstrip('\\')==str(installed),'更新保留原安装位置和隔离 AppId')
    check((installed / 'rules.json').read_bytes()==rules,'更新保留用户外部规则')
    deadline=time.monotonic()+30
    ready=False
    while time.monotonic()<deadline:
        log=data / 'monitor.log'
        if log.exists() and f'监控已就绪：{watch}' in log.read_text(encoding='utf-8'):
            ready=True
            break
        time.sleep(0.2)
    check(ready and installed_window(),'更新后真实窗口和监控目录已就绪')
    # 已有包只登记，不补扫；用后续新包的成功结果证明监控正在工作，避免仅等待后断言无结果。
    new_archive=watch / 'diag_after-update.tgz'
    shutil.copyfile(archive,new_archive)
    deadline=time.monotonic()+30
    records={}
    while time.monotonic()<deadline:
        # Windows 普通读句柄阻止原子替换；先等完成日志，再读索引，避免验收轮询干扰核心保存。
        log=data / 'monitor.log'
        if log.exists() and 'diag_after-update.tgz：已完成' in log.read_text(encoding='utf-8'):
            records=json.loads((data / 'processed.json').read_text(encoding='utf-8'))
            break
        time.sleep(0.2)
    check(records.get(str(new_archive).lower(),{}).get('status')=='ok' and (watch / 'diag_after-update/report/report.html').exists(),'更新后新增包正常分析，生成真实报告和处理记录')
    check(str(archive).lower() not in records and not (watch / 'diag_before-update').exists(),'更新不补扫此前已有包，不创建旧包处理记录或解压结果')
    current=json.loads((data / 'config.json').read_text(encoding='utf-8'))
    check(current['monitor_enabled'] and current['watch_dirs']==config['watch_dirs'] and current['open_mode']=='none','更新保留监控和完成后偏好')
    status='passed'
finally:
    for window in installed_window(): ctypes.windll.user32.PostMessageW(window,0x10,0,0)
    time.sleep(1)
    if parent and parent.poll() is None: parent.terminate(); parent.wait(timeout=10)
    if helper and helper.poll() is None: helper.terminate(); helper.wait(timeout=10)
    if waiting_core and waiting_core.poll() is None: waiting_core.terminate(); waiting_core.wait(timeout=10)
    try:
        command=value('UninstallString')
        uninstall=command.split('"')[1] if command.startswith('"') else command
        run([uninstall,'/VERYSILENT','/SUPPRESSMSGBOXES','/NORESTART'])
    except FileNotFoundError: pass
    (output / 'update-results.json').write_text(json.dumps(dict(status=status,checks=checks,test_root=str(test),
        limits=['没有连接正式更新源；模拟旧版安装登记，未使用历史正式安装包']),ensure_ascii=False,indent=2),encoding='utf-8')
print(f'在线更新隔离安装验收通过：{len(checks)} 项。')
