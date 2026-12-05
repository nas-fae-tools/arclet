// 通过隔离 Tauri/WebView2 的本机 CDP 验证真实程序，不接管鼠标，不替换核心结果。
import { spawn, execFileSync } from 'node:child_process';
import { once } from 'node:events';
import { mkdir, readFile, writeFile, copyFile, rename, utimes } from 'node:fs/promises';
import { resolve, join } from 'node:path';
import assert from 'node:assert/strict';

const executable = resolve(process.argv[2] || 'desktop-tauri/src-tauri/target/debug/nasdiag-tauri.exe');
const output = resolve(process.argv[3] || `dev-data/tauri/runtime-${Date.now()}`);
const port = Number(process.argv[4] || 9331);
await mkdir(output, { recursive: true });
const good = join(output, 'diag_真实规则样本.tgz');
const bad = join(output, 'diag_损坏包.tgz');
const fixture = {
  'log/kern.log': '2026-10-05T10:00:00+08:00 NAS-TEST kernel: DMI: UGREEN DXP4800 Plus/Default string\n2026-10-05T10:00:01+08:00 NAS-TEST kernel: BUG: kernel NULL pointer dereference\n',
  'sysinfo.json': JSON.stringify({ sn: 'SYNTHETIC-NAS-SN', systemVersion: 'TEST-FIRMWARE', disk: { devices: [{ disk_info: { name: 'sda', dev_name: '/dev/sda', slot: 'ata1', model: 'TEST-HDD', serial: 'SYNTHETIC-DISK-SN', size: 4000000000000 }, smart_info: { report: [{ id: 5, raw: 393216, raw_string: '0 (0 6)' }] } }] } }),
  'cmd/dmidecode.log': '# dmidecode 3.6\nHandle 0x01, DMI type 17, 92 bytes\nMemory Device\n Size: 16 GB\n Manufacturer: Test\n Part Number: M425R2GA3BB0-CQKOL\n Serial Number: SYNTHETIC-DIMM\n Type: DDR5\n',
  'log/syslog': '2026-10-05T10:00:00+08:00 NAS-TEST kernel: [ 0.000000] Linux version test\n2026-10-05T10:00:01+08:00 前mcu_ver:13後\n',
  'appLog/cloud_serv.slog': '2026-10-05 10:01:00 Build version = [1.2.3.0045]\n',
};
execFileSync('python', ['-c', `import tarfile, io, sys, json
with tarfile.open(sys.argv[1], "w:gz") as archive:
    for name, text in json.loads(sys.argv[2]).items():
        data = text.encode("utf-8")
        header = tarfile.TarInfo(name)
        header.size = len(data)
        archive.addfile(header, io.BytesIO(data))
`, good, JSON.stringify(fixture)]);
await writeFile(bad, 'broken archive');
const results = [], failures = [];
const delay = ms => new Promise(done => setTimeout(done, ms));
let child;

class CDP {
  constructor(ws) {
    this.ws = ws; this.sequence = 0; this.pending = new Map();
    ws.addEventListener('message', ({ data }) => {
      const message = JSON.parse(String(data));
      if (message.id) { const waiter = this.pending.get(message.id); if (waiter) { this.pending.delete(message.id); message.error ? waiter.reject(message.error) : waiter.resolve(message.result); } }
      else if (message.method === 'Runtime.exceptionThrown') failures.push(message.params.exceptionDetails);
    });
  }
  async send(method, params = {}) {
    const id = ++this.sequence;
    return new Promise((resolve, reject) => {
      const timeout = setTimeout(() => { this.pending.delete(id); reject(new Error(`CDP 超时：${method}`)); }, 30000);
      this.pending.set(id, { resolve: result => { clearTimeout(timeout); resolve(result); }, reject: error => { clearTimeout(timeout); reject(error); } });
      this.ws.send(JSON.stringify({ id, method, params }));
    });
  }
  async evaluate(expression) {
    const reply = await this.send('Runtime.evaluate', { expression, awaitPromise: true, returnByValue: true });
    if (reply.exceptionDetails) throw new Error(JSON.stringify(reply.exceptionDetails));
    return reply.result?.value;
  }
  async screenshot(name) { const result = await this.send('Page.captureScreenshot', { format: 'png', captureBeyondViewport: false }); await writeFile(join(output, name), Buffer.from(result.data, 'base64')); }
}
async function connect(label = 'main') {
  const until = Date.now() + 30000;
  while (Date.now() < until) {
    try {
      const targets = await (await fetch(`http://127.0.0.1:${port}/json/list`)).json();
      const target = targets.find(t => t.type === 'page' && (label === 'main' ? /tauri\.localhost\/?(?:index\.html)?$/.test(t.url) : t.url.split('?')[0].endsWith(`${label}.html`)));
      if (target) {
        const socket = new WebSocket(target.webSocketDebuggerUrl); await once(socket, 'open'); const cdp = new CDP(socket); await cdp.send('Runtime.enable');
        while (Date.now() < until) {
          if (await cdp.evaluate("Boolean(window.__TAURI__?.core) && document.readyState === 'complete'")) return cdp;
          await delay(50);
        }
        socket.close();
      }
    } catch { /* WebView2 尚在启动，继续有界等待。 */ }
    await delay(200);
  }
  throw new Error(`未找到真实 Tauri ${label} 页面`);
}
function launch() {
  child = spawn(executable, ['--data-dir', join(output, 'data')], { windowsHide: true, stdio: 'ignore', env: { ...process.env, WEBVIEW2_USER_DATA_FOLDER: join(output, 'webview2'), WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS: `--remote-debugging-port=${port}` } });
  child.on('error', error => { failures.push({ launch: String(error) }); });
}
function command(method, args = {}) { return `window.__TAURI__.core.invoke('core_request',${JSON.stringify({ method, args })})`; }
async function waitTasks(cdp, count) {
  const started = Date.now(); let until = started + 30000;
  while (Date.now() < until) {
    const snapshot = await cdp.evaluate(command('snapshot'));
    if (snapshot.tasks.length === count && snapshot.tasks.every(t => !t.waiting_retry && !['running', 'waiting', 'deferred'].includes(t.state))) return snapshot;
    // 普通文件 I/O 失败按产品默认 60 秒重试；有真实待重试任务时才延长，仍有总截止时间。
    if (snapshot.tasks.some(t => t.waiting_retry)) until = started + 210000;
    await delay(100);
  }
  throw new Error('真实任务未在截止时间内完成');
}
async function waitSnapshot(cdp, condition) {
  const until = Date.now() + 30000;
  while (Date.now() < until) { const snapshot = await cdp.evaluate(command('snapshot')); if (condition(snapshot)) return snapshot; await delay(50); }
  throw new Error('等待实际监控状态超时');
}
async function verifyMonitoring(main, settings) {
  const root = join(output, 'watch'); await mkdir(root, { recursive: true });
  for (const name of ['diag_已有一.tgz', 'diag_已有二.tgz']) await copyFile(good, join(root, name));
  let count = (await main.evaluate(command('snapshot'))).tasks.length;
  await main.evaluate(command('config', { config: { watch_dirs: [root], monitor_enabled: true } }));
  const ready = await waitSnapshot(main, s => s.monitor.folders[0]?.state === 'ready');
  assert.equal(ready.monitor.folders[0].mode, 'events'); assert.equal(ready.tasks.length, count);
  results.push('实际原生目录监听就绪，添加根仅登记已有包');
  const final = join(root, 'diag_新增旧时间戳.tgz'); await copyFile(good, final); await utimes(final, new Date('2020-01-01'), new Date('2020-01-01'));
  await delay(1000); assert.equal((await main.evaluate(command('snapshot'))).tasks.length, count, '最终包必须先等待稳定');
  await waitTasks(main, ++count);
  const temporary = join(root, 'diag_临时包.tgz（1）.temp'); await copyFile(good, temporary);
  await delay(2400); assert.equal((await main.evaluate(command('snapshot'))).tasks.length, count, '临时包不能使用最终包的 2 秒窗口');
  await waitTasks(main, ++count);
  results.push('默认稳定时限实跑：最终包 2 秒、临时包 6 秒，旧创建/修改日期不漏收');
  await main.evaluate(command('monitor', { enabled: false })); await waitSnapshot(main, s => !s.monitor.enabled);
  const paused = join(root, 'diag_暂停后新增.tgz'); await copyFile(good, paused); await delay(2400);
  assert.equal((await main.evaluate(command('snapshot'))).tasks.length, count);
  assert.ok((await main.evaluate("document.getElementById('monitor').textContent")).includes('已暂停'));
  await main.evaluate("document.getElementById('toggle-monitor').click()"); await waitSnapshot(main, s => s.monitor.enabled); await waitTasks(main, ++count);
  results.push('主窗口启停与后端生效快照一致，暂停不新增，恢复后核对并分析');
  await mkdir(join(root, 'Temp'), { recursive: true }); await copyFile(good, join(root, 'Temp/diag_排除.tgz'));
  const movedFrom = join(output, 'incoming'); await mkdir(movedFrom, { recursive: true });
  execFileSync('python', ['-c', 'import tarfile,sys; source=tarfile.open(sys.argv[1]); target=tarfile.open(sys.argv[2],"w:gz"); [(setattr(member,"name","diag_synthetic/"+member.name),target.addfile(member,source.extractfile(member))) for member in source]; target.close(); source.close()', good, join(movedFrom, 'hash.tgz')]);
  await rename(movedFrom, join(root, 'incoming')); await waitTasks(main, ++count);
  await delay(2400); assert.equal((await main.evaluate(command('snapshot'))).tasks.length, count);
  results.push('实际移入子目录发现哈希改名诊断包，Temp 与分析产物不重复入队');
  await main.evaluate(command('monitor', { enabled: false })); await waitSnapshot(main, s => !s.monitor.enabled);
  await settings.evaluate("document.querySelector('[data-tab=folders]').click()");
  await settings.evaluate("document.querySelector('.watch-folder button').click()");
  await waitSnapshot(main, s => s.tasks.length === count);
  for (let i = 0; i < 100 && await settings.evaluate("document.querySelectorAll('#candidate-list input').length") !== 2; i++) await delay(50);
  assert.equal(await settings.evaluate("document.querySelectorAll('#candidate-list input').length"), 2);
  assert.equal(await settings.evaluate("document.querySelectorAll('#candidate-list input:checked').length"), 0);
  assert.equal(await settings.evaluate("document.getElementById('scan-submit').disabled"), true);
  await settings.screenshot('10-scan-candidates.png'); await settings.evaluate("document.getElementById('cancel-scan').click()");
  assert.equal((await main.evaluate(command('snapshot'))).tasks.length, count);
  await settings.evaluate("document.querySelector('.watch-folder button').click()");
  for (let i = 0; i < 100 && await settings.evaluate("document.getElementById('scan-all').disabled"); i++) await delay(50);
  await settings.evaluate("document.getElementById('scan-all').click(); document.getElementById('scan-submit').click()");
  const batch = await waitTasks(main, count += 2);
  assert.ok(batch.tasks.slice(-2).every(t => t.suppress_auto_open && t.state === 'succeeded'));
  await settings.screenshot('11-directory-settings.png');
  results.push('真实候选选择：只读、默认不选、取消不入队、选择后稳定等待、批次保留完成策略');
  await main.evaluate(command('monitor', { enabled: true })); await waitSnapshot(main, s => s.monitor.enabled);
  const parked = join(output, 'watch-parked'); await rename(root, parked); await main.evaluate(command('scan'));
  await waitSnapshot(main, s => s.monitor.folders[0]?.state === 'unavailable');
  assert.ok((await main.evaluate("document.getElementById('monitor').textContent")).includes('需检查'));
  const warningCount = async () => (await main.evaluate("window.__TAURI__.core.invoke('runtime_logs')")).filter(t => t.includes('监控目录无法读取')).length;
  const warnings = await warningCount(); await main.evaluate(command('scan')); await delay(400); assert.equal(await warningCount(), warnings);
  await rename(parked, root); await main.evaluate(command('scan')); await waitSnapshot(main, s => s.monitor.folders[0]?.state === 'ready');
  results.push('目录消失与恢复显示实际状态，相同错误不重复刷日志');
  const locked = join(root, 'diag_写入占用.tgz'); const lockReady = join(output, 'writer.ready'); const release = join(output, 'writer.release'); await copyFile(good, locked);
  const writer = spawn('powershell.exe', ['-NoProfile', '-NonInteractive', '-Command', '$ErrorActionPreference="Stop"; $stream=[IO.File]::Open($env:NASDIAG_TEST_FILE,"Open","Write",[IO.FileShare]::ReadWrite -bor [IO.FileShare]::Delete); try { [IO.File]::WriteAllText($env:NASDIAG_TEST_READY,"ready"); while (!(Test-Path -LiteralPath $env:NASDIAG_TEST_RELEASE)) { Start-Sleep -Milliseconds 100 } } finally { $stream.Dispose() }'], { windowsHide: true, stdio: 'ignore', env: { ...process.env, NASDIAG_TEST_FILE: locked, NASDIAG_TEST_READY: lockReady, NASDIAG_TEST_RELEASE: release } });
  try {
    let held = false;
    for (let i = 0; i < 100; i++) { try { await readFile(lockReady); held = true; break; } catch {} await delay(50); }
    assert.ok(held, '隔离写句柄未能打开');
    const [id] = await main.evaluate(command('enqueue', { paths: [locked] })); ++count;
    await waitSnapshot(main, s => s.tasks.find(t => t.id === id)?.state === 'deferred');
    await main.evaluate(command('config', { config: { watch_dirs: [] } })); await waitSnapshot(main, s => !s.monitor.folders.length);
    await delay(2400); assert.equal((await main.evaluate(command('snapshot'))).tasks.find(t => t.id === id).state, 'deferred');
    await main.screenshot('12-waiting-write.png');
    const exit = once(writer, 'exit'); await writeFile(release, 'release'); await Promise.race([exit, delay(5000).then(() => { throw new Error('隔离写句柄未释放'); })]);
    const completed = await waitTasks(main, count); assert.equal(completed.tasks.find(t => t.id === id).runs, 1); assert.equal(completed.tasks.find(t => t.id === id).state, 'succeeded');
  } finally { await writeFile(release, 'release'); if (writer.exitCode === null) writer.kill(); }
  results.push('真实共享写句柄阻止分析；暂停并移除根后已入队任务仍以原 ID 完成');
  await main.evaluate(command('config', { config: { watch_dirs: [root], monitor_enabled: true } })); await waitSnapshot(main, s => s.monitor.folders[0]?.state === 'ready');
  const geometry = await main.evaluate("({ heights: [...document.querySelectorAll('.task')].map(r=>r.getBoundingClientRect().height), overflow: document.documentElement.scrollWidth > innerWidth })");
  assert.ok(geometry.heights.every(h => h === 48)); assert.equal(geometry.overflow, false);
  await main.screenshot('09-monitored-results.png');
  const finalSnapshot = await main.evaluate(command('snapshot'));
  return { count, root, tasks: finalSnapshot.tasks.map(({ id, source, state, attempt, runs, suppress_auto_open }) => ({ id, source, state, attempt, runs, suppress_auto_open })) };
}
async function close(cdp) {
  const exit = once(child, 'exit');
  await cdp.evaluate('window.__TAURI__.window.getCurrentWindow().close()').catch(() => {});
  await Promise.race([exit, delay(10000).then(() => { throw new Error('正常关闭未等到进程退出'); })]);
  cdp.ws.close();
}

try {
  launch(); const main = await connect();
  await main.evaluate(command('config', { config: { open_mode: 'none' } }));
  await main.screenshot('01-empty.png');
  const ids = await main.evaluate(command('enqueue', { paths: [bad, good] }));
  assert.equal(ids.length, 2);
  const snapshot = await waitTasks(main, 2);
  assert.equal(snapshot.tasks[0].state, 'failed'); assert.equal(snapshot.tasks[1].state, 'succeeded');
  const report = await readFile(snapshot.tasks[1].report, 'utf8');
  assert.ok(report.includes('空指针引用，内存或者程序bug')); assert.ok(report.includes('BUG: kernel NULL pointer dereference'));
  for (const obsolete of ['尚不等同于完整现版', '共用现版内置规则', '迁移首版']) assert.ok(!report.includes(obsolete), `报告不应夹带迁移实现说明：${obsolete}`);
  for (const expected of ['SYNTHETIC-NAS-SN', 'TEST-FIRMWARE', '393216', 'id="memory-table"', '>已列入</td>', 'id="boot-records"', '1.2.3.0045', 'id="infoTemplateTabs"', 'MCU版本', '前mcu_ver:13後']) assert.ok(report.includes(expected), `真实报告缺少 ${expected}`);
  results.push('真实结构化报告：设备、SMART、内存、开关机、应用、原工单模板及 Go 正则兼容');
  results.push('真实 Tauri IPC → Rust 解包/规则扫描/失败继续/离线报告');
  await delay(300);
  const geometry = await main.evaluate(`(() => { const rows = [...document.querySelectorAll('.task')]; return { count: rows.length, heights: rows.map(r=>r.getBoundingClientRect().height), overflow: document.documentElement.scrollWidth > innerWidth, buttons: [...document.querySelectorAll('.task-actions')].map(r=>r.getBoundingClientRect().right), toolbar: document.querySelector('.commands').getBoundingClientRect().right }; })()`);
  assert.equal(geometry.count, 2); assert.ok(geometry.heights.every(h => h === 48)); assert.equal(geometry.overflow, false); assert.ok(geometry.buttons.every(x => Math.abs(x - geometry.toolbar) < 1));
  await main.screenshot('02-real-results.png'); results.push('真实主窗口：48px 紧凑列表、按钮右对齐、无横向溢出');
  const failureMenu = await main.evaluate(`(() => { const row = document.querySelector('[data-id="${ids[0]}"]'); row.querySelector('[data-action="more"]').click(); const result = { copy: !document.getElementById('copy-reason').hidden, retryHidden: document.getElementById('retry').hidden, removeHidden: document.getElementById('remove').hidden, deleteDisabled: document.getElementById('delete-pending').disabled }; document.getElementById('task-dialog').close(); return result; })()`);
  assert.ok(failureMenu.copy && failureMenu.retryHidden && failureMenu.removeHidden && failureMenu.deleteDisabled);
  results.push('失败项沿用现版操作范围，未迁移的删除入口明确禁用');
  await main.send('Emulation.setDeviceMetricsOverride', { width: 600, height: 300, deviceScaleFactor: 1, mobile: false });
  assert.equal(await main.evaluate('document.documentElement.scrollWidth > innerWidth'), false);
  await main.screenshot('06-compact-viewport.png'); await main.send('Emulation.clearDeviceMetricsOverride');
  results.push('真实 WebView 600×300 CSS 视口无横向溢出（不代表系统缩放验收）');
  await main.evaluate("document.getElementById('monitor').click(); document.getElementById('folders').click()");
  const settings = await connect('settings');
  assert.equal(await settings.evaluate("document.getElementById('folders').hidden"), false);
  await settings.screenshot('13-directory-entry.png');
  await settings.evaluate("document.querySelector('[data-tab=about]').click()"); await settings.screenshot('03-settings.png');
  results.push('主窗口目录管理入口直接打开对应设置页');
  await settings.evaluate("document.getElementById('view-logs').click()");
  const logs = await connect('logs'); await delay(100);
  assert.ok((await logs.evaluate("document.getElementById('text').textContent")).includes('Rust'));
  await logs.screenshot('04-runtime-logs.png');
  results.push('设置 → 独立运行日志，内容来自真实 Rust 事件');
  const monitoring = await verifyMonitoring(main, settings);
  const children = JSON.parse(execFileSync('powershell.exe', ['-NoProfile', '-Command', `Get-CimInstance Win32_Process -Filter 'ParentProcessId = ${child.pid}' | Select-Object -ExpandProperty Name | ConvertTo-Json -Compress`], { windowsHide: true, encoding: 'utf8' }) || '[]');
  const processNames = Array.isArray(children) ? children : [children];
  assert.ok(processNames.every(name => !/^(go|ugreen-diag-core).*\.exe$/i.test(name)));
  results.push(`运行子进程未发现 Go 核心：${processNames.join(', ')}`);
  await close(main); settings.ws.close(); logs.ws.close();
  results.push('正常关闭真实进程，已等待 Rust worker 结束');
  await copyFile(good, join(monitoring.root, 'diag_停机期间新增.tgz'));
  launch(); const restored = await connect(); const history = await restored.evaluate(command('snapshot'));
  assert.equal(history.tasks.length, monitoring.count); assert.ok(history.tasks.every(t => t.historical));
  await waitSnapshot(restored, s => s.monitor.folders[0]?.state === 'ready'); await delay(2400);
  assert.equal((await restored.evaluate(command('snapshot'))).tasks.length, monitoring.count);
  await restored.screenshot('05-restored.png');
  results.push('真实程序重启后恢复历史，不重排队，停机期间新增包也先登记');
  const large = join(output, 'diag_退出取消验证.tgz');
  execFileSync('python', ['-c', 'import tarfile,io,sys; b=b"2026-10-05 10:00:00 kernel: ordinary heartbeat\\n"*1000000; t=tarfile.open(sys.argv[1],"w:gz"); h=tarfile.TarInfo("log/kern.log"); h.size=len(b); t.addfile(h,io.BytesIO(b)); t.close()', large]);
  const activeIds = await restored.evaluate(command('enqueue', { paths: [large] }));
  let active; const activeUntil = Date.now() + 10000;
  do {
    active = (await restored.evaluate(command('snapshot'))).tasks.find(t => t.id === activeIds[0]);
    if (active?.state === 'running') break;
    await delay(10);
  } while (Date.now() < activeUntil);
  assert.equal(active?.state, 'running', '必须在真实任务运行期间验证退出取消');
  await restored.screenshot('07-real-running.png'); await close(restored);
  launch(); const afterCancel = await connect(); const cancelled = await afterCancel.evaluate(command('snapshot'));
  assert.equal(cancelled.tasks.find(t => t.id === activeIds[0]).state, 'interrupted');
  assert.ok(cancelled.tasks.every(t => !t.waiting_retry && !['running', 'waiting', 'deferred'].includes(t.state)));
  await afterCancel.screenshot('08-interrupted-restored.png'); await close(afterCancel);
  results.push('真实任务运行中关闭：等待 Rust worker 取消，重启恢复为中断且不重新入队');
  assert.equal(failures.length, 0, JSON.stringify(failures));
  await writeFile(join(output, 'results.json'), JSON.stringify({ executable, results, geometry, monitoring, tasks: snapshot.tasks.map(t => ({ state: t.state, summary: t.summary, error: t.error })), exceptions: failures }, null, 2));
  console.log(JSON.stringify({ output, passed: results }, null, 2));
} catch (error) {
  await writeFile(join(output, 'failure.json'), JSON.stringify({ error: String(error), results, exceptions: failures }, null, 2));
  console.error(error); process.exitCode = 1;
  // 只结束本脚本启动的隔离实例；不接触现版或其他会话进程。
  if (child?.pid && child.exitCode === null) child.kill();
}
