// 通过隔离 Tauri/WebView2 的本机 CDP 验证真实程序。部分原生鼠标用例需显式启用。
import { spawn, execFile, execFileSync } from 'node:child_process';
import { once } from 'node:events';
import { mkdir, readFile, writeFile, copyFile, rename, rmdir, utimes, stat, unlink } from 'node:fs/promises';
import { basename, resolve, join } from 'node:path';
import { createServer } from 'node:http';
import { promisify } from 'node:util';
import assert from 'node:assert/strict';

const executable = resolve(process.argv[2] || 'desktop-tauri/src-tauri/target/debug/nasdiag-tauri.exe');
const output = resolve(process.argv[3] || `dev-data/tauri/runtime-${Date.now()}`);
let port = Number(process.argv[4] || 9331) - 1;
await mkdir(output, { recursive: true });
const good = join(output, 'diag_真实规则样本.tgz');
const bad = join(output, 'diag_损坏包.tgz');
const fixture = {
  'mdstat.log': 'md2 : active raid5 sdb2[0] sdc2[1]\n  100 blocks [3/2] [UU_]\n',
  'appLog/photo_serv.slog': [
    '2026-10-05 10:01:00 [request_id=1] [Diff]Request: {"device_id":"phone1","backup_root_path":"/Photos/current","file_infos":[{"name":"IMG_8642.HEIC","path":"/DCIM/IMG_8642.HEIC"}]}',
    '2026-10-05 10:01:01 [request_id=1] [Diff]Response: success,{"is_backed_up":true,"records":[{"picture_id":123,"picture_path":"/Photos/old/IMG_8642.HEIC"}]}',
  ].join('\n'),
  'log/kern.log': '2026-10-05T10:00:00+08:00 NAS-TEST kernel: DMI: UGREEN DXP4800 Plus/Default string\n2026-10-05T10:00:01+08:00 NAS-TEST kernel: BUG: kernel NULL pointer dereference\n',
  'sysinfo.json': JSON.stringify({ sn: 'SYNTHETIC-NAS-SN', systemVersion: 'TEST-FIRMWARE', disk: { devices: [
    { disk_info: { name: 'sda', dev_name: '/dev/sda', slot: 'ata1', used_for: 'External Storage', model: 'TEST-HDD', serial: 'SYNTHETIC-DISK-SN', size: 4000000000000 }, smart_info: { report: [{ id: 5, raw: 393216, raw_string: '0 (0 6)' }] } },
    { disk_info: { name: 'sdb', dev_name: '/dev/sdb', slot: 'ata10', label: 'Hard Drive 10', used_for: 'Storage Pool 2', model: 'POOL-HDD', serial: 'POOL-SN-10', size: 4000000000000, temperature: 32, power_on_hours: 551 } },
    { disk_info: { name: 'sdc', dev_name: '/dev/sdc', slot: 'ata2', label: 'Hard Drive 2', used_for: 'Storage Pool 2', model: 'POOL-HDD', serial: 'POOL-SN-02', size: 4000000000000, temperature: 35, power_on_hours: 872 } },
    { disk_info: { name: 'nvme0n1', dev_name: '/dev/nvme0n1', slot: 'nvme1', used_for: 'SSD Cache 1', model: 'TEST-NVME', serial: 'CACHE-SN-01', size: 1000000000000 },
      smart_info: { report: [{ name: 'percentage_used', value: 12 }, { name: 'available_spare', value: 98 }] } },
  ] } }),
  'cmd/dmidecode.log': '# dmidecode 3.6\nHandle 0x01, DMI type 17, 92 bytes\nMemory Device\n Size: 16 GB\n Manufacturer: Test\n Part Number: M425R2GA3BB0-CQKOL\n Serial Number: SYNTHETIC-DIMM\n Type: DDR5\n',
  'log/syslog': '2026-10-05T10:00:00+08:00 NAS-TEST kernel: [ 0.000000] Linux version test\n2026-10-05T10:00:01+08:00 前mcu_ver:13後\n' +
    Array.from({length:101}, (_, i) => '2026-10-05T10:01:00+08:00 NAS-TEST earlyoom: sending SIGKILL to test-' + String.fromCharCode(65 + Math.floor(i / 26), 65 + i % 26) +
      ' </noscript><img src=x onerror=window.unescapedLog=true>\n').join(''),
  'log/syslog.1': Array.from({length:50}, (_, i) =>
    new Date(Date.UTC(2026, 7, i + 1)).toISOString().slice(0, 10) +
      'T10:00:00+08:00 NAS-TEST kernel: [ 0.000000] Linux version test\n').join(''),
  'appLog/ctl_serv.slog': '2026-10-05 10:00:00 {"uglink":"synthetic-uglink"}\n',
  'appLog/cloud_serv.slog': '2026-10-05 10:01:00 Build version = [1.2.3.0045]\n',
};
execFileSync('python', ['-c', `import tarfile, io, sys, json, sqlite3
files = json.loads(sys.argv[2])
devices = json.loads(files['sysinfo.json'])['disk']['devices']
db = sqlite3.connect(':memory:')
db.executescript('''
CREATE TABLE disk(id INTEGER,model TEXT,serial TEXT,type TEXT,size INTEGER,created_at TEXT,last_register_at TEXT);
CREATE TABLE disk_detection_result(id INTEGER,disk_id INTEGER,created_at TEXT,run_type INTEGER,status INTEGER,extra TEXT);
''')
for disk, kind, device, count in [(1, 'hdd', devices[0], 101), (2, 'nvme', devices[3], 51)]:
    info = device['disk_info']
    db.execute('INSERT INTO disk VALUES(?,?,?,?,?,?,?)', (disk,info['model'],info['serial'],kind,info['size'],'',''))
    for i in range(count):
        if disk == 1:
            extra = {'ata_smart_attributes':{'table':[
                {'id':197, 'name':'Current_Pending_Sector', 'raw':{'value':i+1}},
                {'id':1, 'name':'Test</noscript><!--smart-attrs-->', 'raw':{'value':0}}
            ]}}
        else:
            extra = {'nvme_smart_health_information_log':{'unsafe_shutdowns':i+1}}
        db.execute('INSERT INTO disk_detection_result VALUES(?,?,?,1,?,?)',
                   (disk*1000+i,disk,str(1700000000+i*3600),6 if i == 0 else 1,json.dumps(extra)))
db.commit()
with tarfile.open(sys.argv[1], "w:gz") as archive:
    files['storage_db'] = db.serialize()
    for name, text in files.items():
        data = text if isinstance(text, bytes) else text.encode("utf-8")
        header = tarfile.TarInfo(name)
        header.size = len(data)
        archive.addfile(header, io.BytesIO(data))
`, good, JSON.stringify(fixture)]);
await writeFile(bad, 'broken archive');
const results = [], failures = [];

// 仅测试脚本构造独立数据登记，不给产品增加生成模拟或生产接口覆盖入口。
const readFileIdentity = `import ctypes, json, sys
from ctypes import wintypes
from pathlib import Path
class Info(ctypes.Structure):
    _fields_ = [('attributes',wintypes.DWORD),('creation',wintypes.FILETIME),('access',wintypes.FILETIME),('write',wintypes.FILETIME),('volume',wintypes.DWORD),('sizeHigh',wintypes.DWORD),('sizeLow',wintypes.DWORD),('links',wintypes.DWORD),('indexHigh',wintypes.DWORD),('indexLow',wintypes.DWORD)]
k = ctypes.WinDLL('kernel32', use_last_error=True)
k.CreateFileW.argtypes = [wintypes.LPCWSTR,wintypes.DWORD,wintypes.DWORD,ctypes.c_void_p,wintypes.DWORD,wintypes.DWORD,wintypes.HANDLE]
k.CreateFileW.restype = wintypes.HANDLE
k.GetFileInformationByHandle.argtypes = [wintypes.HANDLE,ctypes.POINTER(Info)]
k.CloseHandle.argtypes = [wintypes.HANDLE]
handle = k.CreateFileW(sys.argv[2], 0x80000000, 7, None, 3, 0x200000, None)
assert handle not in (None,ctypes.c_void_p(-1).value)
info = Info()
try: assert k.GetFileInformationByHandle(handle,ctypes.byref(info))
finally: k.CloseHandle(handle)
assert info.links == 1 and not info.attributes & (0x10|0x400)
identity = {'size':(info.sizeHigh<<32)|info.sizeLow,'write_time':(info.write.dwHighDateTime<<32)|info.write.dwLowDateTime,'identity':f'{info.volume:08X}:{info.indexHigh:08X}:{info.indexLow:08X}'}
`;
function seedDocument(historyPath, path, id = 'document-synthetic-runtime') {
  execFileSync('python', ['-c', readFileIdentity + `
history = Path(sys.argv[1])
session = json.loads(history.read_text(encoding='utf-8'))
record = {'id':sys.argv[3],'serial':'SYNTHETIC0000001','customer':'隔离文档客户','path':sys.argv[2],'generated_at':1796969813753,
          'identity':identity,'hidden':False}
session['documents'] = [row for row in session.get('documents',[]) if row['id'] != record['id']] + [record]
history.write_text(json.dumps(session,ensure_ascii=False),encoding='utf-8')
`, historyPath, path, id]);
}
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
  async screenshot(name) {
    let { data } = await this.send('Page.captureScreenshot', { format: 'png', captureBeyondViewport: false });
    // CDP 只截取 WebView 图层。为预览图补浅色底，避免深色查看器透出黑底，原生材质另行验收。
    if (await this.evaluate(hasMaterial)) {
      data = await this.evaluate(`(async () => {
        const image = new Image();
        image.src = 'data:image/png;base64,${data}';
        await image.decode();
        const canvas = document.createElement('canvas');
        canvas.width = image.naturalWidth;
        canvas.height = image.naturalHeight;
        const context = canvas.getContext('2d', { alpha: false });
        context.fillStyle = '#edf2f8';
        context.fillRect(0, 0, canvas.width, canvas.height);
        context.drawImage(image, 0, 0);
        return canvas.toDataURL().split(',')[1];
      })()`);
    }
    await writeFile(join(output, name), Buffer.from(data, 'base64'));
  }
}
async function connect(label = 'main') {
  const until = Date.now() + 30000;
  while (Date.now() < until) {
    try {
      const targets = await (await fetch(`http://127.0.0.1:${port}/json/list`)).json();
      const target = targets.find(t => t.type === 'page' && (label === 'main' ? /tauri\.localhost\/?(?:index\.html)?$/.test(t.url) : t.url.split('?')[0].endsWith(`/${label}.html`)));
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
function launch(args = []) {
  // 上个 WebView2 浏览器可能晚于宿主退出，重启时不要连到旧页面。
  port++;
  child = spawn(executable, ['--data-dir', join(output, 'data'), ...args], { windowsHide: true, stdio: 'ignore', env: { ...process.env, WEBVIEW2_USER_DATA_FOLDER: join(output, 'webview2-' + port), WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS: `--remote-debugging-port=${port}` } });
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
const hasMaterial = "document.documentElement.hasAttribute('data-material')";
async function verifyContinuousMaterial(page) {
  const panels = await page.evaluate(`(() => {
    const selectors = '#task-list, .photo-content, #cloud-rows, .setting-rows, .log-content pre, #history-items, .status-bubble main';
    return [...document.querySelectorAll(selectors)].filter(panel => {
      const style = getComputedStyle(panel);
      return style.backgroundColor !== 'rgba(0, 0, 0, 0)' || style.boxShadow !== 'none'
        || style.borderTopWidth !== '0px' && style.borderTopColor !== 'rgba(0, 0, 0, 0)';
    }).map(panel => panel.id || panel.className || panel.tagName);
  })()`);
  assert.deepEqual(panels, [], '原生模糊窗口的内容区应直接透出整窗材质');
}
async function verifyDefaultBackground(page, expected) {
  await page.evaluate('window.nasdiagThemeReady');
  for (let i = 0; i < 60 && await page.evaluate(hasMaterial) !== expected; i++) await delay(50);
  assert.equal(await page.evaluate(hasMaterial), expected);
  if (expected) await verifyContinuousMaterial(page);
  const colors = await page.evaluate(`[document.documentElement, document.body, document.querySelector('.titlebar')]
    .map(node => getComputedStyle(node).backgroundColor)`);
  assert.deepEqual(colors, expected
    ? ['rgba(0, 0, 0, 0)', 'rgba(240, 247, 255, 0.28)', 'rgba(0, 0, 0, 0)']
    : Array(3).fill('rgb(255, 255, 255)'));
}
async function verifyMaterialPicker(page, selector) {
  const input = 'document.querySelector(' + JSON.stringify(selector) + ')';
  const select = await page.evaluate(`(() => {
    const field = ${input};
    const { x, y, width, height } = field.getBoundingClientRect();
    return { x: x + width / 2, y: y + height / 2, value: field.value, custom: CSS.supports('appearance: base-select') };
  })()`);
  if (!select.custom) return;
  const point = { x: select.x, y: select.y, button: 'left', clickCount: 1 };
  await page.send('Input.dispatchMouseEvent', {type: 'mousePressed', ...point});
  await page.send('Input.dispatchMouseEvent', {type: 'mouseReleased', ...point});
  assert.equal(await page.evaluate(`(() => {
    const field = ${input};
    const picker = getComputedStyle(field, '::picker(select)');
    return field.matches(':open') && picker.backdropFilter !== 'none'
      && field.selectedOptions[0].checkVisibility() && picker.backgroundColor.startsWith('rgba(');
  })()`), true, selector + ' 展开时应能看到已选项和半透明列表');
  for (const type of ['keyDown', 'keyUp']) {
    await page.send('Input.dispatchKeyEvent', {type, key:'Escape', code:'Escape', windowsVirtualKeyCode:27});
  }
  assert.equal(await page.evaluate(input + ".matches(':open')"), false);
  assert.equal(await page.evaluate(input + '.value'), select.value);
}
async function verifySettingsAppearance(settings, main) {
  const material = await main.evaluate(hasMaterial);
  await verifyDefaultBackground(main, material);
  await verifyDefaultBackground(settings, material);
  await settings.evaluate("document.querySelector('[data-tab=appearance]').click()");
  for (let i = 0; i < 60 && await settings.evaluate("document.querySelectorAll('.theme-swatch').length") < 8; i++) await delay(50);
  assert.deepEqual(await settings.evaluate(`['#theme-frost', '#theme-opacity'].map(selector => {
    const input = document.querySelector(selector);
    return [input.checkVisibility(), input.valueAsNumber];
  })`), [[true, 72], [true, 100]]);
  for (const level of [0, 35, 72]) {
    const preview = await settings.evaluate(`(() => {
      const slider = document.querySelector('#theme-frost');
      slider.value = ${level};
      slider.dispatchEvent(new Event('input'));
      slider.dispatchEvent(new Event('change'));
      return document.body.style.getPropertyValue('--frost-tint');
    })()`);
    assert.equal(preview, (100 - level) + '%');
    const saved = "window.__TAURI__.core.invoke('appearance_state').then(s => s.preferences.frost)";
    for (let i = 0; i < 60 && await settings.evaluate(saved) !== level; i++) await delay(50);
    assert.equal(await settings.evaluate(saved), level);
    const tint = "document.body.style.getPropertyValue('--frost-tint')";
    for (let i = 0; i < 60 && await main.evaluate(tint) !== preview; i++) await delay(50);
    assert.equal(await main.evaluate(tint), preview);
    if (level === 0) await verifyDefaultBackground(main, false);
  }
  await verifyDefaultBackground(main, material);
  const layout = await settings.evaluate(`(() => {
    const content = document.querySelector('.settings-content');
    const filters = document.querySelector('#theme-filters');
    const backdrop = document.querySelector('#appearance-backdrop-bar');
    const cards = [...document.querySelectorAll('.theme-preview')];
    const importedBtn = document.querySelector('[data-theme-filter="imported"]');
    const contentRect = content.getBoundingClientRect();
    const lastRect = backdrop.getBoundingClientRect();
    return {
      overflowY: content.scrollHeight > content.clientHeight + 2,
      filtersVisible: filters.getBoundingClientRect().top >= contentRect.top - 1,
      backdropInView: lastRect.bottom <= contentRect.bottom + 2,
      importedHidden: importedBtn.hidden,
      previews: cards.map(preview => ({
        name: preview.nextElementSibling.textContent,
        height: preview.offsetHeight,
        width: preview.offsetWidth,
        cardWidth: preview.parentElement.clientWidth,
        base: getComputedStyle(preview.querySelector('.preview-window')).backgroundColor,
        menu: getComputedStyle(preview.querySelector('.preview-menu')).backgroundColor,
        selected: preview.querySelectorAll('.preview-selected').length,
        ballSrc: preview.querySelector('.preview-ball')?.getAttribute('src') || '',
        ballWidth: preview.querySelector('.preview-ball')?.naturalWidth || 0,
      })),
    };
  })()`);
  assert.equal(layout.overflowY, false, '8 套内置主题在默认 580×350 设置窗口内应一屏展示无需滚动');
  assert.equal(layout.filtersVisible, true);
  assert.equal(layout.backdropInView, true);
  assert.equal(layout.importedHidden, true, '无导入主题时应隐藏「已导入」筛选按钮');
  assert.deepEqual(layout.previews.map(item => [item.name, item.base, item.menu]), [
    ['默认主题', 'rgb(255, 255, 255)', 'rgb(243, 246, 250)'],
    ['暖纸', 'rgb(244, 239, 229)', 'rgb(255, 249, 239)'],
    ['竹影', 'rgb(237, 243, 239)', 'rgb(248, 251, 249)'],
    ['烟紫', 'rgb(242, 240, 247)', 'rgb(250, 249, 253)'],
    ['雾蓝', 'rgb(35, 48, 59)', 'rgb(46, 61, 73)'],
    ['暗夜模式', 'rgb(0, 0, 0)', 'rgb(20, 20, 20)'],
    ['松烟', 'rgb(22, 33, 29)', 'rgb(31, 46, 40)'],
    ['玄金', 'rgb(30, 27, 24)', 'rgb(41, 36, 32)'],
  ]);
  assert.ok(layout.previews.every(item => item.height === 54 && item.width >= item.cardWidth - 17 && item.selected === 1 && item.ballWidth === 256), JSON.stringify(layout.previews));
  assert.ok(layout.previews.every(item => !item.ballSrc.includes('/floating-ball/themes/')));
  assert.deepEqual(await settings.evaluate("[...document.querySelectorAll('[data-ball]')].map(button => button.dataset.ball)"), ['follow','default']);
  assert.deepEqual(await settings.evaluate("[...document.querySelectorAll('[data-ball]')].map(button => button.dataset.hint)"),
    ['悬浮球使用内置小弧。', '始终使用内置小弧形象']);
  assert.equal(await settings.evaluate(`getComputedStyle(
    document.querySelector('[data-tab=appearance]'), '::after').backgroundColor`), 'rgb(36, 137, 232)');
  await settings.screenshot('17-appearance.png');

  // 浅色/深色筛选按钮切换
  await settings.evaluate("document.querySelector('[data-theme-filter=light]').click()");
  assert.equal(await settings.evaluate("document.querySelectorAll('.theme-card').length"), 4);
  await settings.evaluate("document.querySelector('[data-theme-filter=dark]').click()");
  assert.equal(await settings.evaluate("document.querySelectorAll('.theme-card').length"), 4);
  await settings.evaluate("document.querySelector('[data-theme-filter=all]').click()");
  assert.equal(await settings.evaluate("document.querySelectorAll('.theme-card').length"), 8);

  // 暗夜模式下禁用背景图片与不透明度控件并给出说明
  await settings.evaluate("window.__TAURI__.core.invoke('appearance_change', { action: 'select', value: 'midnight' })");
  for (let i = 0; i < 30 && await settings.evaluate("document.body.dataset.palette") !== 'midnight'; i++) await delay(50);
  assert.equal(await settings.evaluate(hasMaterial), false);
  assert.deepEqual(await settings.evaluate(`({
    pick: document.querySelector('#theme-pick').disabled,
    opacity: document.querySelector('#theme-opacity').disabled,
    hint: document.querySelector('#appearance-backdrop-bar').dataset.hint || '',
  })`), { pick: true, opacity: true, hint: '暗夜模式使用纯黑底板，切换其他主题后恢复背景图片' });
  await settings.evaluate("window.__TAURI__.core.invoke('appearance_change', { action: 'select', value: 'system' })");
  for (let i = 0; i < 30 && await settings.evaluate("document.body.dataset.palette") !== 'system'; i++) await delay(50);
  assert.equal(await settings.evaluate("document.querySelector('#theme-opacity').disabled"), false);

  await settings.send('Emulation.setEmulatedMedia', { features: [{ name: 'prefers-color-scheme', value: 'dark' }] });
  await verifyDefaultBackground(settings, material);
  assert.deepEqual(await settings.evaluate(`({
    swatch: getComputedStyle(document.querySelector('.theme-preview[data-palette="system"] .preview-window')).backgroundColor,
    title: document.querySelector('.theme-card .theme-name').textContent,
    mode: getComputedStyle(document.documentElement).colorScheme
  })`), { swatch: 'rgb(255, 255, 255)', title: '默认主题', mode: 'light' });
  await settings.send('Emulation.setEmulatedMedia', { features: [{ name: 'forced-colors', value: 'active' }] });
  for (let i = 0; i < 60 && await settings.evaluate(hasMaterial); i++) await delay(50);
  assert.equal(await settings.evaluate(hasMaterial), false);
  assert.equal(await settings.evaluate(`(() => {
    const probe = document.createElement('span');
    probe.style.cssText = 'background-color: Canvas; forced-color-adjust: none';
    document.body.append(probe);
    const bodyColor = getComputedStyle(document.body).backgroundColor;
    const systemColor = getComputedStyle(probe).backgroundColor;
    probe.remove();
    return matchMedia('(forced-colors: active)').matches && bodyColor === systemColor;
  })()`), true);
  await settings.send('Emulation.setEmulatedMedia', { features: [] });
  await verifyDefaultBackground(settings, material);
  results.push(material ? '默认主题跨窗口材质、强制颜色回退和恢复' : '默认主题跨窗口实色及强制颜色回退');

  // 验证四套内置配色共用小弧、圣诞节/春节完整周期与优先级规则
  if (main) {
    const ball = await connect('ball');
    const waitBall = async expr => {
      for (let i = 0; i < 60; i++) { if (await ball.evaluate(expr)) return; await delay(50); }
      assert.fail('悬浮球切换超时: ' + expr + ' => ' + await ball.evaluate('images.idle?.src'));
    };
    for (const id of ['bamboo-shade', 'iris-mist', 'pine-ink', 'obsidian-gold']) {
      await settings.evaluate(`window.__TAURI__.core.invoke('appearance_change', { action: 'select', value: ${JSON.stringify(id)} })`);
      await waitBall("images.idle?.src.endsWith('/floating-ball/idle.webp') && images.idle.naturalWidth === 256");
    }
    await settings.evaluate("window.__TAURI__.core.invoke('appearance_change', { action: 'select', value: 'system' })");
    await waitBall("images.idle?.src.endsWith('/floating-ball/idle.webp') && images.idle.naturalWidth === 256");

    // 圣诞节：12-25 展示，12-24/12-26 回退默认
    await ball.evaluate("window.__nasdiagSetHolidayTestDate('2026-12-25')");
    await waitBall("images.idle?.src.includes('holidays/christmas/idle.webp') && images.idle.naturalWidth === 256");
    await main.evaluate("window.__nasdiagSetHolidayTestDate('2026-12-25'); document.querySelector('#empty img').decode()");
    assert.equal(await main.evaluate("document.querySelector('#empty img').src"), await ball.evaluate('images.idle.src'));
    await main.evaluate('window.__nasdiagSetHolidayTestDate(null)');
    await ball.evaluate("window.__nasdiagSetHolidayTestDate('2026-12-24')");
    await waitBall("images.idle?.src.endsWith('/floating-ball/idle.webp')");
    await ball.evaluate("window.__nasdiagSetHolidayTestDate('2026-12-26')");
    await waitBall("images.idle?.src.endsWith('/floating-ball/idle.webp')");

    // 春节：2026 除夕(02-16)至元宵(03-03)与 2027 除夕(02-05，紫金山天文台 GB/T 33661-2017)展示，前后一天回退默认
    for (const date of ['2026-02-16', '2026-02-17', '2026-03-03', '2027-02-05']) {
      await ball.evaluate(`window.__nasdiagSetHolidayTestDate(${JSON.stringify(date)})`);
      await waitBall("images.idle?.src.includes('holidays/spring-festival/idle.webp') && images.idle.naturalWidth === 256");
    }
    for (const date of ['2026-02-15', '2026-03-04']) {
      await ball.evaluate(`window.__nasdiagSetHolidayTestDate(${JSON.stringify(date)})`);
      await waitBall("images.idle?.src.endsWith('/floating-ball/idle.webp')");
    }

    // 旧主题仍可选，节日仍切换皮肤，旧动物形象不再作为独立选项。
    await ball.evaluate("window.__nasdiagSetHolidayTestDate('2026-12-25')");
    await settings.evaluate("window.__TAURI__.core.invoke('appearance_change', { action: 'select', value: 'bamboo-shade' })");
    await waitBall("images.idle?.src.includes('holidays/christmas/idle.webp')");
    await assert.rejects(settings.evaluate("window.__TAURI__.core.invoke('appearance_change', { action: 'ball', value: 'bamboo-shade' })"));
    await settings.evaluate("window.__TAURI__.core.invoke('appearance_change', { action: 'select', value: 'system' })");
    await ball.evaluate("window.__nasdiagSetHolidayTestDate(null)");
    await waitBall("images.idle?.src.endsWith('/floating-ball/idle.webp')");
    ball.ws.close();
  }

  await settings.evaluate("document.querySelector('[data-tab=general]').click()");
  assert.deepEqual(await settings.evaluate("['#close-mode', '#task-order', '#open-mode'].map(id => document.querySelector(id).offsetWidth)"), [144, 144, 144]);
  if (material) await verifyMaterialPicker(settings, '#analysis-limit');
  await settings.evaluate("document.querySelector('[data-tab=tickets]').click()");
  assert.equal(await settings.evaluate("document.querySelector('#ticket-mode').offsetWidth"), 144);
  results.push('八套内置主题 4×2 紧凑预览、筛选、暗夜模式禁用背景控件、专属悬浮球、圣诞/春节完整周期与高对比度回退');
}
async function verifyThemeKit(settings, main) {
  const wait = async (page, expression) => {
    for (let i = 0; i < 160; i++) {
      if (await page.evaluate(expression)) return;
      await delay(75);
    }
    assert.fail(expression + ': ' + await page.evaluate('document.body.innerText.slice(-400)'));
  };
  await settings.evaluate("$('[data-tab=appearance]').click(); $('#theme-ai').click()");
  assert.equal(await settings.evaluate("$('#theme-kit').open && $('#kit-save').offsetWidth > 0 && $('#kit-close').offsetHeight > 0"), true);
  await settings.screenshot('60-theme-kit.png');
  const prompt = await settings.evaluate("invoke('appearance_change',{action:'prompt'})");
  assert.ok(prompt.includes('35 张') && prompt.includes('settings_background') && prompt.includes('theme.json'));
  const sample = join(output, '潮汐微光.ugtheme');
  const native = process.env.NASDIAG_NATIVE_THEME_TEST === '1';
  // 只向本验收进程的文件对话框发送路径，不使用全局键鼠或系统剪贴板。
  async function choose(button, path, title) {
    await settings.evaluate(`document.getElementById(${JSON.stringify(button)}).click()`);
    await promisify(execFile)('python', ['-c', `
import sys,time,ctypes as c
from ctypes import wintypes as w
u=c.WinDLL('user32')
pid=int(sys.argv[1])
u.SendMessageW.argtypes=[w.HWND,w.UINT,w.WPARAM,w.LPARAM]
cb=c.WINFUNCTYPE(w.BOOL,w.HWND,w.LPARAM)
found=[]
@cb
def find(hwnd,_):
    owner=w.DWORD()
    u.GetWindowThreadProcessId(hwnd,c.byref(owner))
    if owner.value!=pid or not u.IsWindowVisible(hwnd):return True
    caption=c.create_unicode_buffer(256)
    u.GetClassNameW(hwnd,caption,256)
    if caption.value!='#32770':return True
    u.GetWindowTextW(hwnd,caption,256)
    if caption.value==sys.argv[3]:found.append(hwnd)
    return True
until=time.monotonic()+8
while time.monotonic()<until and not found:
    u.EnumWindows(find,0)
    time.sleep(.1)
assert len(found)==1, 'isolated file dialog not found'
edits=[]
@cb
def edit(hwnd,_):
    name=c.create_unicode_buffer(100)
    u.GetClassNameW(hwnd,name,100)
    if name.value=='Edit' and u.IsWindowVisible(hwnd):edits.append(hwnd)
    return True
u.EnumChildWindows(found[0],edit,0)
assert len(edits)==1, ('expected one filename field',edits)
value=c.create_unicode_buffer(sys.argv[2])
assert u.SendMessageW(edits[0],12,0,c.addressof(value))
time.sleep(.12)
u.PostMessageW(found[0],273,1,0)
`, String(child.pid), path, title], {timeout:12000});
  }
  if (native) {
    const kit = join(output,'NAS诊断助手-AI主题制作包.zip');
    const template = join(output,'NASDiag-主题模板.zip');
    await choose('kit-save',kit,'保存 AI 主题制作包');
    await wait(settings,"!$('#kit-save').disabled && $('#kit-message').textContent.includes('已保存')");
    await choose('theme-template',template,'保存基础主题模板');
    await wait(settings,"!$('#theme-template').disabled && $('#kit-message').textContent.includes('已保存')");
    execFileSync('python',['-c', `import zipfile,sys,pathlib
with zipfile.ZipFile(sys.argv[1]) as z, zipfile.ZipFile(sys.argv[3]) as template:
 assert z.testzip() is None and '完整主题示例/theme.json' in z.namelist()
 assert template.testzip() is None and 'theme.json' in template.namelist()
 assert z.read('08-悬浮球全状态制作表.md') == z.read('基础主题模板/08-悬浮球全状态制作表.md') == template.read('08-悬浮球全状态制作表.md')
 pathlib.Path(sys.argv[2]).write_bytes(z.read('潮汐微光.ugtheme'))`,kit,sample,template]);
  } else await copyFile(resolve('desktop-tauri/src-tauri/assets/theme-kit/tide.ugtheme'), sample);
  await settings.evaluate("$('#kit-close').click()");
  const change = (action,value,replace=false) => settings.evaluate(`invoke('appearance_change',${JSON.stringify({action,value,replace})})`);
  await wait(main, "document.body.dataset.palette === 'system'");
  const material = await main.evaluate(hasMaterial);
  await change('background', join(output, '01-empty.png'));
  for (const page of [settings, main]) {
    await wait(page, "document.documentElement.hasAttribute('data-theme-image')");
    assert.equal(await page.evaluate(hasMaterial), material);
  }
  assert.equal(await settings.evaluate("$('#theme-frost').checkVisibility()"), true);
  await settings.evaluate("invoke('appearance_change', {action:'opacity', opacity:0})");
  for (const page of [settings, main]) {
    await wait(page, "getComputedStyle(document.body, '::before').opacity === '0'");
    await verifyDefaultBackground(page, material);
  }
  await settings.evaluate("invoke('appearance_change', {action:'opacity', opacity:100})");
  await change('restore-background');
  for (const page of [settings, main]) {
    await wait(page, "!document.documentElement.hasAttribute('data-theme-image')");
    assert.equal(await page.evaluate("getComputedStyle(document.body, '::before').backgroundImage"), 'none');
    await verifyDefaultBackground(page, material);
  }
  results.push('主窗和设置的自定义背景不透明度与默认材质独立调节、同步和恢复');
  const checked = await change('preview',sample);
  assert.equal(checked.manifest.name,'潮汐微光');
  assert.equal(checked.ball_upgrade, null);
  assert.ok(checked.images['ball-offline-04'] && checked.images['icon-search'] && checked.images['settings-background']);
  await change('discard',checked.token);
  await assert.rejects(change('import',checked.token));
  if (native) {
    await choose('theme-import',sample,'导入主题');
    await wait(settings,"$('#theme-review').open && !$('#review-import').hidden && $('#review-samples img')?.naturalWidth > 0");
    await settings.screenshot('61-theme-review.png');
    await settings.evaluate("$('#review-import').click()");
  } else await change('import',(await change('preview',sample)).token);
  await wait(settings,"document.querySelectorAll('.theme-card').length === 9");
  assert.equal(await settings.evaluate("document.querySelector('[data-theme-filter=imported]').hidden"), false);
  await settings.evaluate("document.querySelector('[data-theme-filter=imported]').click()");
  assert.equal(await settings.evaluate("document.querySelectorAll('.theme-card').length"), 1);
  await settings.evaluate("document.querySelector('[data-theme-filter=all]').click()");
  assert.equal(await settings.evaluate("document.querySelectorAll('.theme-card').length"), 9);
  assert.equal(await settings.evaluate('document.body.dataset.palette'),'system');
  const button = "document.querySelector('.theme-card:last-child button[data-theme]')";
  await settings.send('Input.dispatchMouseEvent',{type:'mouseMoved',x:4,y:4});
  const removePoint = await settings.evaluate(`(() => {
    const remove = $('.theme-remove');
    remove.scrollIntoView({block:'center'});
    const {x,y,width,height} = remove.getBoundingClientRect();
    const card = remove.closest('.theme-card');
    if (matchMedia('(hover:hover) and (pointer:fine) and (forced-colors:none)').matches &&
        !card.matches(':focus-within') && getComputedStyle(remove).opacity !== '0') throw Error('闲置卡片不应常驻移除按钮');
    if (!remove.querySelector('svg') || y < card.querySelector('.theme-preview').getBoundingClientRect().bottom - 1
        || width < 26 || height < 26 || !remove.dataset.hint.includes('保留')) throw Error('主题移除入口覆盖预览或缺少提示');
    return {x:x+width/2,y:y+height/2};
  })()`);
  await settings.send('Input.dispatchMouseEvent',{type:'mouseMoved', ...removePoint});
  await wait(settings, "getComputedStyle($('.theme-remove')).opacity === '1' && $('.theme-remove').matches(':hover')");
  await settings.screenshot('63-theme-remove-hover.png');
  await settings.send('Input.dispatchMouseEvent',{type:'mouseMoved', x:4, y:4});
  await settings.evaluate(`${button}.focus()`);
  await settings.send('Input.dispatchKeyEvent',{type:'keyDown',key:'Tab',code:'Tab',windowsVirtualKeyCode:9});
  await settings.send('Input.dispatchKeyEvent',{type:'keyUp',key:'Tab',code:'Tab',windowsVirtualKeyCode:9});
  assert.equal(await settings.evaluate("document.activeElement === $('.theme-remove') && getComputedStyle(document.activeElement).opacity === '1'"), true);
  await settings.evaluate("document.activeElement.click()");
  assert.equal(await settings.evaluate("document.activeElement === $('#theme-confirm [value=cancel]') && $('#theme-confirm-text').textContent.includes('原始主题包') && !$('#settings-feedback-popup').matches(':popover-open')"), true);
  await settings.screenshot('64-theme-remove-confirm.png');
  await settings.send('Input.dispatchKeyEvent',{type:'keyDown',key:'Escape',code:'Escape',windowsVirtualKeyCode:27});
  await settings.send('Input.dispatchKeyEvent',{type:'keyUp',key:'Escape',code:'Escape',windowsVirtualKeyCode:27});
  await wait(settings, "!$('#theme-confirm').open && document.activeElement === $('.theme-remove')");
  assert.equal(await settings.evaluate('document.body.dataset.palette'),'system');
  await settings.evaluate(`${button}.click()`);
  await wait(main, "document.querySelector('.task-search .theme-icon')?.naturalWidth > 0 && document.querySelector('#cloud .theme-icon')?.naturalWidth > 0");
  await wait(settings, "getComputedStyle(document.body).getPropertyValue('--theme-image').includes('settings-background')");
  assert.equal(await main.evaluate("getComputedStyle(document.body).backgroundColor"),'rgb(10, 29, 50)');
  assert.equal(await main.evaluate(hasMaterial), false);
  await main.screenshot('62-theme-tide.png');
  await settings.evaluate("$('.theme-remove').click()");
  assert.equal(await settings.evaluate("$('#theme-confirm-text').textContent.includes('切回默认主题')"), true);
  await settings.evaluate("$('#theme-confirm [value=cancel]').click()");
  await wait(settings, "document.activeElement === $('.theme-remove')");
  const ball = await connect('ball');
  await ball.evaluate("['idle','offline','reception','information','update'].forEach(prepareFrames)");
  await wait(ball,"['idle','offline-04','reception-04','information-04','update-ready'].every(key => images[key].src.includes('nasdiag-theme.localhost/ball-'+key) && images[key].naturalWidth === 256)");
  const themedEmpty = "$('#empty img').src.includes('nasdiag-theme.localhost/ball-idle') && $('#empty img').naturalWidth === 256";
  await wait(main, themedEmpty);
  ball.ws.close();
  const duplicate = await change('preview',sample);
  assert.equal(duplicate.duplicate,'潮汐微光');
  await change('import',duplicate.token,true);
  assert.equal(await settings.evaluate("document.querySelectorAll('.theme-card').length"),9);
  await settings.evaluate("$('#theme-default').click()");
  await wait(main,"document.body.dataset.palette === 'system' && !document.querySelector('.task-search .theme-icon')");
  await settings.evaluate("$('.theme-remove').click(); $('#theme-confirm [value=confirm]').click()");
  await wait(settings,"document.querySelectorAll('.theme-card').length === 8");
  assert.equal(await settings.evaluate("document.querySelector('[data-theme-filter=imported]').hidden"), true);
  await wait(settings,"document.activeElement.matches('[data-theme]')");
  await change('import',(await change('preview',sample)).token);
  await wait(settings,"!!$('.theme-remove')");
  await settings.evaluate(`${button}.click()`);
  await wait(main,"!!document.querySelector('.task-search .theme-icon')");
  await settings.evaluate("$('.theme-remove').click(); $('#theme-confirm [value=confirm]').click()");
  await wait(settings, "document.querySelectorAll('.theme-card').length === 8 && document.activeElement.dataset.theme === 'system'");
  await wait(main, "document.body.dataset.palette === 'system' && !document.querySelector('.task-search .theme-icon')");
  const legacySample = resolve('desktop-tauri/src-tauri/assets/theme-kit/full-example.ugtheme');
  const legacy = await change('preview', legacySample);
  assert.equal(legacy.manifest.schema_version, 1);
  assert.deepEqual([legacy.ball_upgrade.old_frames, legacy.ball_upgrade.new_frames, legacy.ball_upgrade.files.length], [22, 35, 13]);
  const readCopied = id => settings.evaluate(`(async () => {
    let copied;
    Object.defineProperty(navigator.clipboard, 'write', { configurable: true, value: async ([item]) => {
      copied = await (await item.getType('text/plain')).text();
    } });
    try { await document.getElementById(${JSON.stringify(id)}).onclick(); }
    finally { delete navigator.clipboard.write; }
    return copied;
  })()`);
  const verifyUpgradeText = text => {
    for (const file of legacy.ball_upgrade.files) assert.ok(text.includes(file), file);
    assert.ok(text.includes(JSON.stringify(legacy.manifest.id)) && text.includes('schema_version 改为 2'));
  };
  if (native) {
    await change('discard', legacy.token);
    await choose('theme-import', legacySample, '导入主题');
    await wait(settings, "$('#theme-review').open && !$('#review-import').hidden && $('#review-result').textContent.includes('悬浮球需要升级到最新版')");
    verifyUpgradeText(await readCopied('review-copy'));
    await settings.evaluate("$('#review-import').click()");
  } else await change('import', legacy.token);
  await wait(settings, "document.querySelectorAll('.theme-card').length === 9");
  await settings.evaluate(`${button}.click()`);
  await wait(settings, "!$('#ball-upgrade').hidden && $('[data-ball=follow]').dataset.hint.includes('沿用主题待机图')");
  assert.equal(await settings.evaluate(`(() => {
    const hint = $('#ball-upgrade').getBoundingClientRect();
    const choices = $('#ball-options').getBoundingClientRect();
    const copy = $('#ball-upgrade-copy').getBoundingClientRect();
    const hit = document.elementFromPoint(copy.left + copy.width / 2, copy.top + copy.height / 2);
    return hint.width > 0 && hint.right <= choices.left && hint.top < choices.bottom && hit?.id === 'ball-upgrade-copy';
  })()`), true);
  verifyUpgradeText(await readCopied('ball-upgrade-copy'));
  await settings.screenshot('65-legacy-theme-upgrade.png');
  const legacyBall = await connect('ball');
  await wait(legacyBall, "images.idle?.src.includes('nasdiag-theme.localhost/ball-idle')");
  await legacyBall.evaluate("['offline','reception','information','update','work'].forEach(prepareFrames)");
  await wait(legacyBall, `images.idle?.src.includes('nasdiag-theme.localhost/ball-idle') && images.idle.naturalWidth === 256
    && ['offline-04','reception-04','information-04','update-ready'].every(key => images[key] === images.idle)
    && images['working-07']?.src.includes('nasdiag-theme.localhost/ball-working-07')`);
  await settings.evaluate("document.querySelector('[data-ball=default]').click()");
  await wait(legacyBall, "images.idle?.src.endsWith('/idle.webp') && images.idle.naturalWidth === 256");
  await wait(main, "$('#empty img').src.endsWith('/idle.webp') && $('#empty img').naturalWidth === 256");
  await settings.evaluate("document.querySelector('[data-ball=follow]').click()");
  await wait(legacyBall, "images.idle?.src.includes('nasdiag-theme.localhost/ball-idle')");
  await wait(main, themedEmpty);
  const upgradedFile = join(output, 'legacy-upgraded.ugtheme');
  const incompleteFile = join(output, 'legacy-incomplete.ugtheme');
  const colorFile = join(output, 'legacy-color-only.ugtheme');
  execFileSync('python', ['-X','utf8','-c', `
import json, sys, zipfile
legacy, latest, upgraded, incomplete, color_only, files = sys.argv[1:]
with zipfile.ZipFile(legacy) as old, zipfile.ZipFile(latest) as new:
    original = json.loads(old.read('theme.json'))
    directory = json.loads(new.read('theme.json'))['floating_ball']
    for path, extra in ((upgraded, json.loads(files)), (incomplete, json.loads(files)[:-1])):
        with zipfile.ZipFile(path, 'w') as out:
            out.writestr('theme.json', json.dumps({**original, 'schema_version': 2}))
            for name in old.namelist():
                if name != 'theme.json' and name not in extra:
                    out.writestr(name, old.read(name))
            for name in extra:
                out.writestr(name, new.read(directory + '/' + name.rsplit('/', 1)[1]))
    with zipfile.ZipFile(color_only, 'w') as out:
        out.writestr('theme.json', json.dumps({key: original[key] for key in ('schema_version', 'id', 'name', 'mode', 'colors')}))
`, legacySample, sample, upgradedFile, incompleteFile, colorFile, JSON.stringify(legacy.ball_upgrade.files)]);
  const colorOnly = await change('preview', colorFile);
  assert.equal(colorOnly.ball_upgrade, null);
  await change('discard', colorOnly.token);
  const lastFrame = legacy.ball_upgrade.files.at(-1);
  await assert.rejects(change('preview', incompleteFile), error => String(error).includes(lastFrame));
  const upgrade = await change('preview', upgradedFile);
  assert.equal(upgrade.duplicate, legacy.manifest.name);
  assert.equal(upgrade.ball_upgrade, null);
  await change('import', upgrade.token, true);
  await wait(settings, "$('#ball-upgrade').hidden && $('[data-ball=follow]').dataset.hint.includes('完整的主题状态动画')");
  await wait(legacyBall, "artworkSource('update-ready').includes('nasdiag-theme.localhost/ball-update-ready')");
  await legacyBall.evaluate("['offline','reception','information','update'].forEach(prepareFrames)");
  await wait(legacyBall, "['offline-04','reception-04','information-04','update-ready'].every(key => images[key]?.src.includes('nasdiag-theme.localhost/ball-'+key) && images[key].naturalWidth === 256)");
  legacyBall.ws.close();
  await settings.evaluate("$('.theme-remove').click(); $('#theme-confirm [value=confirm]').click()");
  await wait(settings, "document.querySelectorAll('.theme-card').length === 8");
  assert.ok((await stat(sample)).size > 0);
  results.push('AI 主题制作入口、导入、跨窗口应用、35 帧角色、旧包状态沿用主题待机图、形象切换及恢复默认');
  results.push('旧版悬浮球复制 13 个升级文件、同 ID 替换后提示自动消失、纯配色包无需升级、缺帧可定位');
  results.push('移除图标位于主题名称旁，确认默认取消，Esc 和移除后焦点正确，保留原始包');
  if (native) results.push('原生保存制作包与基础模板，核对全状态制作表一致，提取成品并原生导入');
}
async function verifyTicketLogin(settings) {
  await settings.evaluate("document.querySelector('[data-tab=tickets]').click()");
  assert.deepEqual(await settings.evaluate(`[
    document.querySelector('#ticket-account').textContent,
    document.querySelector('#ticket-login').textContent,
    document.querySelectorAll('#tickets input[type=password]').length
  ]`), ['未登录', '登录', 0]);
  await settings.screenshot('33-ticket-authorization.png');
  await settings.evaluate("document.querySelector('#ticket-login').onclick()");
  assert.match(await settings.evaluate("document.querySelector('#ticket-error').textContent"), /隔离预览/);
  const state = await settings.evaluate(`(async () => {
    const original = ticketAccountAction;
    const actions = [];
    ticketAccountAction = async action => {
      actions.push(action);
      ticketAccount({ username: action === 'login' ? '验收账号' : '', shifts: [] });
    };
    try {
      await document.querySelector('#ticket-login').onclick();
      const signedIn = !document.querySelector('#ticket-logout').hidden && document.querySelector('#ticket-login').hidden;
      await document.querySelector('#ticket-logout').onclick();
      return { signedIn, signedOut: !document.querySelector('#ticket-login').hidden, actions };
    } finally { ticketAccountAction = original; }
  })()`);
  assert.deepEqual(state, { signedIn: true, signedOut: true, actions: ['login', 'logout'] });
  await settings.evaluate("ticketAccount({expired:true, remember:true, error:'工单登录已失效，请重新登录。'})");
  assert.equal(await settings.evaluate("document.querySelector('#ticket-account').textContent"), '授权已过期');
  assert.equal(await settings.evaluate("document.querySelector('#ticket-remember').checked"), true);
  await settings.evaluate("ticketAccountAction('state')");
  results.push('真实工单设置提供独立网页授权入口，隔离模式阻止生产授权，模拟登录和退出更新账号行');
}
async function verifyTicketExclusions(settings) {
  await settings.evaluate("save({ticket_mode:'exclude_shifts',ticket_excluded_shifts:['旧班次']})");
  await settings.evaluate("ticketAccount({shifts:['A1','新增班次','新增班次']})");
  assert.deepEqual(await settings.evaluate("[...document.querySelectorAll('#ticket-excluded button')].map(button => button.textContent)"),
    ['A1', 'A', 'C', 'B1', 'B']);
  await settings.evaluate(`document.querySelector('[data-shift=A1]').click();
    document.querySelector('[data-shift=C]').click(); configWrites`);
  const checkSelection = () => settings.evaluate("[...document.querySelectorAll('#ticket-excluded [aria-pressed=true]')].map(button => button.textContent)");
  assert.deepEqual(await checkSelection(), ['A1', 'C']);
  assert.deepEqual((await settings.evaluate(command('snapshot'))).config.ticket_excluded_shifts, ['A1', 'C']);
  const colors = await settings.evaluate(`['A1', 'A'].map(shift => {
    const style = getComputedStyle(document.querySelector('[data-shift=' + shift + ']'));
    return [style.backgroundColor, style.color];
  })`);
  assert.deepEqual(colors[0], ['rgb(29, 95, 193)', 'rgb(255, 255, 255)']);
  assert.notEqual(colors[1][0], colors[0][0]);
  await settings.evaluate("save({ticket_mode:'same_shift'})");
  assert.ok(await settings.evaluate("document.querySelector('#ticket-excluded-row').hidden"));
  await settings.evaluate("save({ticket_mode:'smart'})");
  assert.deepEqual(await checkSelection(), []);
  await settings.evaluate("document.querySelector('[data-shift=B]').click(); configWrites");
  assert.deepEqual(await checkSelection(), ['B']);
  assert.deepEqual((await settings.evaluate(command('snapshot'))).config.ticket_smart_excluded_shifts, ['B']);
  await settings.evaluate("save({ticket_mode:'exclude_shifts'})");
  assert.deepEqual(await checkSelection(), ['A1', 'C']);
  const configFile = join(output, 'data', 'rust-session.json');
  const parkedFile = configFile + '.settings-test';
  await rename(configFile, parkedFile);
  try {
    await mkdir(configFile);
    try {
      await settings.evaluate("document.querySelector('[data-shift=A1]').click(); configWrites");
      assert.deepEqual(await checkSelection(), ['A1', 'C']);
      assert.match(await settings.evaluate("document.querySelector('#settings-error').textContent"), /失败/);
    } finally { await rmdir(configFile); }
  } finally { await rename(parkedFile, configFile); }
  await settings.evaluate("ticketAccount({shifts:[]}); save({ticket_excluded_shifts:['A1','C']})");
  await settings.screenshot('18-ticket-exclusions.png');
  results.push('五项排除班次可用，未登录可编辑，快速保存及写入失败回滚');
}
async function verifyTicketPanels(ball) {
  // 隔离账号没有真实排班。复用即将退出的测试窗口加载打包页面，验证模拟值班数据的渲染。
  const origin = await ball.evaluate('location.origin');
  // 页面加载完成时首次工单快照仍可能在路上。等真实空状态落地再注入模拟值班数据。
  async function waitInitialState(page, condition) {
    for (let i = 0; i < 80; i++) {
      if (await page.evaluate(condition)) return;
      await delay(50);
    }
    assert.fail('工单初始状态加载超时');
  }
  await ball.send('Page.navigate', {url: `${origin}/ticket-badge.html`});
  const badge = await connect('ticket-badge');
  await waitInitialState(badge, "document.querySelector('#badge').hasAttribute('aria-label')");
  const person = { name:'同事甲', shift:'A', count:6, online:true };
  const upcoming = { name:'同事乙', shift:'B1', starts:'18:00' };
  const view = { badge:'在线 3 · 接待 7 · 差 +2.9', badge_detail:['接待 7','均值 4.1','多 2.9'], reason:'smart_gap', fact:'建议挂起', people:[person], upcoming:[upcoming] };
  await badge.evaluate(`refresh({view:${JSON.stringify(view)}})`);
  assert.equal(await badge.evaluate("document.querySelector('#badge span').textContent"), view.badge);
  assert.equal(await badge.evaluate("document.querySelector('#badge').hasAttribute('title')"), false);
  assert.match(await badge.evaluate("document.querySelector('#badge').getAttribute('aria-label')"), /接待 7 · 均值 4.1 · 多 2.9\n建议挂起/);
  assert.equal(await badge.evaluate("document.querySelector('#badge').dataset.reminder"), 'smart_gap');
  assert.deepEqual(await badge.evaluate(`(() => {
    const marker = document.querySelector('#badge');
    const original = request;
    const actions = [];
    request = async action => actions.push(action);
    try {
      marker.dispatchEvent(new PointerEvent('pointerenter', {pointerType:'mouse'}));
      marker.click();
      marker.dispatchEvent(new PointerEvent('pointerleave', {pointerType:'mouse'}));
      marker.click();
      marker.dispatchEvent(new PointerEvent('pointerenter', {pointerType:'touch'}));
    } finally {
      request = original;
    }
    return actions;
  })()`), ['roster_hover', 'roster', 'roster_leave', 'roster']);
  await badge.send('Page.navigate', {url: `${origin}/ticket-roster.html`});
  badge.ws.close();
  const roster = await connect('ticket-roster');
  await waitInitialState(roster, "!!document.querySelector('#status').textContent");
  await roster.evaluate(`render({view:${JSON.stringify(view)}})`);
  assert.match(await roster.evaluate("document.querySelector('#roster').textContent"), /同事甲.*6$/);
  assert.match(await roster.evaluate("document.querySelector('#next-roster').textContent"), /同事乙.*B1.*18:00/);
  await roster.evaluate(`render({view:${JSON.stringify({...view, people:[person,{...upcoming,count:0}], upcoming:[]})}})`);
  assert.equal(await roster.evaluate("document.querySelector('#next-duty').hidden"), true);
  assert.equal(await roster.evaluate("document.querySelectorAll('#roster [role=listitem]').length"), 2);
  roster.ws.close();
  results.push('工单标记悬停预览与点击固定请求、无障碍详情，接班预告独立展示');
}
async function verifyCloudDirectory(settings) {
  await settings.evaluate("document.querySelector('[data-tab=cloud]').click()");
  assert.equal(await settings.evaluate("document.querySelector('#cloud-path').textContent"), '尚未设置');
  assert.ok(await settings.evaluate("document.querySelector('#cloud-open-folder').disabled"));
  assert.equal(await settings.evaluate("document.querySelector('#cloud-days').offsetWidth"), 144);
  assert.equal(await settings.evaluate("document.querySelector('#cloud-type').offsetWidth"), 144);
  await settings.screenshot('19-cloud-directory-empty.png');
  const first = join(output, '默认下载目录');
  const second = join(output, '测试下载目录_这里包含较长的中文名称以验证窄窗时不会遮挡右侧按钮');
  await mkdir(first);
  await mkdir(second);
  await settings.evaluate(`save(${JSON.stringify({ watch_dirs: [first, second], monitor_enabled: false })})`);
  await settings.evaluate("document.querySelector('#cloud-directory').focus()");
  await settings.send('Input.dispatchKeyEvent', {type:'keyDown', key:'ArrowDown', code:'ArrowDown', windowsVirtualKeyCode:40});
  await settings.send('Input.dispatchKeyEvent', {type:'keyUp', key:'ArrowDown', code:'ArrowDown', windowsVirtualKeyCode:40});
  assert.equal(await settings.evaluate("document.activeElement.getAttribute('aria-checked')"), 'true');
  await settings.send('Input.dispatchKeyEvent', {type:'keyDown', key:'ArrowDown', code:'ArrowDown', windowsVirtualKeyCode:40});
  await settings.send('Input.dispatchKeyEvent', {type:'keyUp', key:'ArrowDown', code:'ArrowDown', windowsVirtualKeyCode:40});
  assert.equal(await settings.evaluate("document.activeElement.dataset.hint"), second);
  const directoryHint = "$('#settings-hint').matches(':popover-open') && $('#settings-hint').textContent === document.activeElement.dataset.hint";
  for (let i = 0; i < 20 && !await settings.evaluate(directoryHint); i++) await delay(25);
  assert.equal(await settings.evaluate(directoryHint), true, '键盘选择被截断的目录时可查看完整路径');
  await settings.screenshot('66-directory-hint.png');
  await settings.send('Input.dispatchKeyEvent', {type:'keyDown', key:'Enter', code:'Enter', windowsVirtualKeyCode:13});
  await settings.send('Input.dispatchKeyEvent', {type:'keyUp', key:'Enter', code:'Enter', windowsVirtualKeyCode:13});
  await waitSnapshot(settings, snapshot => snapshot.config.cloud_download_dir === second);
  assert.equal(await settings.evaluate("document.activeElement.id"), 'cloud-directory');
  assert.equal(await settings.evaluate("$('#settings-hint').matches(':popover-open')"),false);
  await settings.screenshot('20-cloud-directory.png');
  await settings.evaluate("document.querySelector('#cloud-directory').click()");
  await settings.screenshot('21-cloud-directory-menu.png');
  await settings.send('Input.dispatchKeyEvent', {type:'keyDown', key:'Escape', code:'Escape', windowsVirtualKeyCode:27});
  await settings.send('Input.dispatchKeyEvent', {type:'keyUp', key:'Escape', code:'Escape', windowsVirtualKeyCode:27});
  assert.equal(await settings.evaluate("document.querySelector('#cloud-directory-menu').matches(':popover-open')"), false);
  assert.equal(await settings.evaluate("document.activeElement.id"), 'cloud-directory');
  await settings.evaluate(`save(${JSON.stringify({ watch_dirs: [first] })})`);
  assert.match(await settings.evaluate("document.querySelector('#cloud-path').textContent"), /已从监控清单移除/);
  assert.ok(await settings.evaluate("document.querySelector('#cloud-open-folder').disabled"));
  const dimensions = await settings.evaluate("window.__TAURI__.window.getCurrentWindow().innerSize()");
  try {
    await settings.evaluate("window.__TAURI__.window.getCurrentWindow().setSize(new window.__TAURI__.window.LogicalSize(480,340))");
    for (let i = 0; i < 20 && (await settings.evaluate('window.__TAURI__.window.getCurrentWindow().innerSize()')).width >= dimensions.width; i++) await delay(50);
    await delay(150);
    const narrow = await settings.evaluate(`(() => {
      const content = document.querySelector('.settings-content');
      const path = document.querySelector('#cloud-path');
      const button = document.querySelector('#cloud-open-folder');
      return { width: innerWidth, fits: content.scrollWidth === content.clientWidth,
        truncated: path.scrollWidth > path.clientWidth, hint: path.dataset.hint,
        height: path.getBoundingClientRect().height,
        right: button.getBoundingClientRect().right, vertical: content.scrollHeight > content.clientHeight };
    })()`);
    const resized = await settings.evaluate('window.__TAURI__.window.getCurrentWindow().innerSize()');
    assert.ok(resized.width < dimensions.width && narrow.fits && narrow.right < narrow.width, JSON.stringify(narrow));
    assert.ok(narrow.truncated);
    assert.ok(narrow.hint.endsWith(second));
    await settings.evaluate("document.querySelector('#cloud-path').focus()");
    const hintOpen = "document.querySelector('#settings-hint').matches(':popover-open')";
    for (let i = 0; i < 20 && !await settings.evaluate(hintOpen); i++) await delay(20);
    assert.equal(await settings.evaluate(hintOpen), true);
    assert.ok((await settings.evaluate("document.querySelector('#settings-hint').textContent")).endsWith(second));
    assert.equal(await settings.evaluate("document.querySelector('#cloud-path').getBoundingClientRect().height"), narrow.height);
    await settings.screenshot('22-cloud-directory-narrow.png');
    await settings.evaluate("document.activeElement.dispatchEvent(new KeyboardEvent('keydown', {key:'Escape', bubbles:true}))");
    assert.equal(await settings.evaluate(hintOpen), false);
  } finally {
    await settings.evaluate(`window.__TAURI__.window.getCurrentWindow().setSize(new window.__TAURI__.window.PhysicalSize(${dimensions.width}, ${dimensions.height}))`);
  }
  await settings.evaluate("save({watch_dirs:[], monitor_enabled:true})");
  results.push('下载位置菜单键盘选择与 Esc 返回焦点，真实保存路径，监控目录移除后禁用打开，最窄窗口长路径浮层保持正文高度');
}

async function verifySettingsAlignment(settings) {
  for (const tab of ['general', 'tickets', 'cloud']) {
    const geometry = await settings.evaluate(`(() => {
      document.querySelector('[data-tab=${tab}]').click();
      const section = document.getElementById('${tab}');
      const controls = [...section.querySelectorAll('.setting-row :is(button.action-link, select, .switch, .setting-stepper, #ticket-excluded)')]
        .filter(control => control.getClientRects().length && !control.matches('#cloud-directory'));
      return {
        ends: controls.map(control => control.getBoundingClientRect().right),
        widths: controls.filter(control => control.tagName === 'SELECT').map(control => control.offsetWidth)
      };
    })()`);
    assert.ok(geometry.ends.length >= 3 && Math.max(...geometry.ends) - Math.min(...geometry.ends) < 1, JSON.stringify(geometry));
    assert.ok(geometry.widths.length && geometry.widths.every(width => width === 144), JSON.stringify(geometry));
    await settings.screenshot('settings-aligned-' + tab + '.png');
  }
  const toastGeometry = await settings.evaluate(`(async () => {
    const layout = () => [...document.querySelectorAll('#cloud .setting-row')].map(row => row.getBoundingClientRect().toJSON());
    const before = layout();
    notice('设置操作反馈预览');
    await new Promise(requestAnimationFrame);
    const popup = document.querySelector('#settings-feedback-popup');
    const bounds = popup.getBoundingClientRect();
    return { before, after: layout(), shown: popup.matches(':popover-open'),
      centered: Math.abs(bounds.left + bounds.width / 2 - innerWidth / 2) <= 1,
      upper: bounds.top >= document.querySelector('.titlebar').getBoundingClientRect().bottom && bounds.top < innerHeight / 3 };
  })()`);
  assert.equal(toastGeometry.shown, true);
  assert.equal(toastGeometry.centered && toastGeometry.upper, true);
  assert.deepEqual(toastGeometry.after, toastGeometry.before);
  await settings.screenshot('settings-toast.png');
  await settings.evaluate("document.dispatchEvent(new KeyboardEvent('keydown', {key:'Escape'}))");
  assert.equal(await settings.evaluate("$('#settings-feedback-popup').matches(':popover-open')"), false);
  results.push('常规、工单、日志平台右边线对齐，下拉宽度统一，设置 Toast 出现时各行的位置与尺寸保持稳定');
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
  await mkdir(join(movedFrom,'second','third'),{recursive:true});
  await copyFile(good,join(movedFrom,'second','third','diag_too_deep.tgz'));
  await rename(join(movedFrom,'hash.tgz'),join(movedFrom,'second','hash.tgz'));
  await rename(movedFrom, join(root, 'incoming')); await waitTasks(main, ++count);
  const deep = join(root,'incoming','second','third','diag_too_deep.tgz');
  await copyFile(good,join(root,'incoming','second','third','diag_new.tgz'));
  assert.ok((await main.evaluate(command('archive_inputs',{paths:[root]}))).includes(deep));
  await delay(2400); assert.equal((await main.evaluate(command('snapshot'))).tasks.length, count);
  assert.ok((await main.evaluate(command('snapshot'))).tasks.some(t => t.source === join(root,'incoming','second','hash.tgz')));
  results.push('实际移入和新增：监控发现第二层改名日志，跳过第三层、Temp 与分析产物，主动选择文件夹仍可深扫');
  await main.evaluate(command('monitor', { enabled: false })); await waitSnapshot(main, s => !s.monitor.enabled);
  const tarGz = join(root, 'diag_合并.TAR.GZ');
  const tgzTemp = join(root, 'diag_合并临时.TGZ.TEMP');
  const zip = join(root, '客户端.ZIP');
  await copyFile(good, tarGz);
  await copyFile(good, tgzTemp);
  execFileSync('python', ['-c', 'import sys,zipfile; z=zipfile.ZipFile(sys.argv[1],"w"); z.writestr("logs/mainprocess_win32_1.log","UGREEN NAS synthetic"); z.writestr("logs/ugreennaspro_win32_1.log","UGREEN NAS synthetic"); z.close()', zip]);
  await settings.evaluate("document.querySelector('[data-tab=folders]').click()");
  await settings.evaluate("document.querySelector('.watch-folder button').click()");
  await waitSnapshot(main, s => s.tasks.length === count);
  const scanReady = "document.querySelector('#watch-folders .folder-submit')?.textContent";
  for (let i = 0; i < 100 && !await settings.evaluate(scanReady); i++) await delay(50);
  assert.deepEqual(await settings.evaluate(`[...document.querySelectorAll('#watch-folders [data-category]')]
    .map(button => [button.textContent,button.getAttribute('aria-pressed')])`), [['TGZ 4', 'true'], ['ZIP 1', 'true']]);
  assert.equal(await settings.evaluate(scanReady), '分析 5 份');
  const scanStatus = "$('#watch-folders .watch-folder-state')";
  assert.equal(await settings.evaluate(scanStatus + '.textContent'), '');
  assert.equal(await settings.evaluate("!!document.querySelector('dialog[open]')"), false);
  await settings.screenshot('10-scan-candidates.png');
  await settings.evaluate("document.querySelector('.folder-cancel').click()");
  assert.equal(await settings.evaluate("document.activeElement.getAttribute('aria-label').startsWith('扫描')"), true);
  assert.equal((await main.evaluate(command('snapshot'))).tasks.length, count);
  await settings.evaluate("document.querySelector('.watch-folder button').click()");
  for (let i = 0; i < 100 && !await settings.evaluate(scanReady); i++) await delay(50);
  assert.equal(await settings.evaluate("getComputedStyle(document.querySelector('[data-category=ZIP]'), '::before').content"), 'none');
  await settings.screenshot('directory-scan-types.png');
  await settings.evaluate("document.querySelector('[data-category=ZIP]').click(); renderWatchFolders()");
  assert.equal(await settings.evaluate(scanReady), '分析 4 份');
  assert.equal(await settings.evaluate(scanStatus + '.offsetHeight'), 0);
  await settings.evaluate("document.querySelector('.folder-submit').click()");
  const batch = await waitTasks(main, count += 4);
  assert.ok(batch.tasks.slice(-4).every(t => t.suppress_auto_open && t.state === 'succeeded'));
  assert.ok(batch.tasks.some(t => t.source === tarGz) && batch.tasks.some(t => t.source === tgzTemp));
  assert.ok(batch.tasks.every(t => t.source !== zip));
  await settings.evaluate("document.querySelector('.watch-folder button').click()");
  for (let i = 0; i < 100 && !await settings.evaluate(scanReady); i++) await delay(50);
  assert.deepEqual(await settings.evaluate("[...document.querySelectorAll('#watch-folders [data-category]')].map(button => button.dataset.category)"), ['ZIP']);
  await settings.evaluate("document.querySelector('.folder-submit').click()");
  const zipBatch = await waitTasks(main, ++count);
  assert.ok(zipBatch.tasks.some(t => t.source === zip && t.state === 'succeeded'));
  await settings.evaluate("document.querySelector('.watch-folder button').click()");
  const emptyScan = "document.querySelector('#watch-folders .watch-folder-state').textContent === '没有可分析的日志包。'";
  for (let i = 0; i < 100 && !await settings.evaluate(emptyScan); i++) await delay(50);
  assert.equal(await settings.evaluate(emptyScan), true);
  assert.equal(await settings.evaluate("!!document.querySelector('.folder-submit')"), false);
  await settings.evaluate("document.querySelector('.folder-cancel').click()");
  const directoryLayout = `(() => {
    const content = document.querySelector('.settings-content');
    const edges = [...document.querySelectorAll('#folders :is(.folder-heading > button, .watch-folder > button:last-child, .setting-row > input)')]
      .map(control => control.getBoundingClientRect().right);
    const title = document.querySelector('.titlebar');
    const tabs = document.querySelector('.settings-tabs');
    const firstTab = tabs.firstElementChild;
    const lastTab = tabs.lastElementChild;
    const row = document.querySelector('#folders .setting-row');
    const contentGap = row.getBoundingClientRect().top - tabs.getBoundingClientRect().bottom;
    const tabLeft = firstTab.getBoundingClientRect().left + parseFloat(getComputedStyle(firstTab).paddingLeft);
    const tabRight = lastTab.getBoundingClientRect().right - parseFloat(getComputedStyle(lastTab).paddingRight);
    const thumb = getComputedStyle(content, '::-webkit-scrollbar-thumb');
    const scrollbar = getComputedStyle(content, '::-webkit-scrollbar');
    return {
      scrollbar: content.offsetWidth - content.clientWidth,
      thumbWidth: parseFloat(scrollbar.width) - parseFloat(thumb.borderLeftWidth) - parseFloat(thumb.borderRightWidth),
      insets: [getComputedStyle(title).paddingLeft, getComputedStyle(tabs).paddingLeft,
        getComputedStyle(content).paddingLeft, getComputedStyle(content).marginRight,
        getComputedStyle(content).paddingBottom],
      tabsFit: tabs.scrollWidth <= tabs.clientWidth,
      contentGap: Math.round(contentGap),
      tabsAligned: Math.abs(tabLeft - row.querySelector('label').getBoundingClientRect().left) < 1
        && Math.abs(tabRight - row.querySelector('input').getBoundingClientRect().right) < 1,
      aligned: Math.max(...edges) - Math.min(...edges) <= 1,
      horizontalOverflow: content.scrollWidth > content.clientWidth,
      buttonsHidden: getComputedStyle(content, '::-webkit-scrollbar-button').display === 'none'
    };
  })()`;
  await settings.send('Input.dispatchMouseEvent', { type: 'mouseMoved', x: 5, y: 5 });
  const defaultLayout = await settings.evaluate(directoryLayout);
  assert.ok(defaultLayout.scrollbar >= 11 && defaultLayout.scrollbar <= 13, JSON.stringify(defaultLayout));
  assert.ok([2, 8].includes(defaultLayout.thumbWidth), JSON.stringify(defaultLayout));
  assert.deepEqual(defaultLayout.insets, ['10px', '8px', '8px', '8px', '5px']);
  assert.ok(defaultLayout.tabsFit && defaultLayout.tabsAligned, JSON.stringify(defaultLayout));
  assert.equal(defaultLayout.contentGap, 0);
  assert.equal(defaultLayout.aligned, true);
  assert.equal(defaultLayout.buttonsHidden, true);
  await settings.screenshot('11-directory-settings.png');
  const scrollbarPoint = await settings.evaluate(`(() => {
    const area = document.querySelector('.settings-content').getBoundingClientRect();
    return { x: area.right - 6, y: area.top + 44 };
  })()`);
  await settings.send('Input.dispatchMouseEvent', { type: 'mouseMoved', ...scrollbarPoint });
  await settings.screenshot('38-directory-scrollbar-hover.png');
  await settings.send('Input.dispatchMouseEvent', { type: 'mouseMoved', x: 5, y: 5 });
  const { thumbWidth: restingThumb, ...stableLayout } = defaultLayout;
  const { thumbWidth: currentThumb, ...afterHover } = await settings.evaluate(directoryLayout);
  assert.ok([2, 8].includes(currentThumb) && [2, 8].includes(restingThumb));
  assert.deepEqual(afterHover, stableLayout);

  const settingsSize = await settings.evaluate("window.__TAURI__.window.getCurrentWindow().innerSize()");
  try {
    await settings.evaluate("window.__TAURI__.window.getCurrentWindow().setSize(new window.__TAURI__.window.LogicalSize(480, 340))");
    for (let i = 0; i < 20 && (await settings.evaluate("window.__TAURI__.window.getCurrentWindow().innerSize()")).width >= settingsSize.width; i++) await delay(50);
    await delay(150);
    assert.ok((await settings.evaluate("window.__TAURI__.window.getCurrentWindow().innerSize()")).width < settingsSize.width);
    const narrowLayout = await settings.evaluate(directoryLayout);
    assert.ok(narrowLayout.aligned && !narrowLayout.horizontalOverflow && narrowLayout.buttonsHidden && narrowLayout.tabsFit && narrowLayout.tabsAligned,
      JSON.stringify(narrowLayout));
    assert.deepEqual(narrowLayout.insets, defaultLayout.insets);
    assert.equal(narrowLayout.contentGap, 0);
    assert.equal(await settings.evaluate(`(() => {
      const content = document.querySelector('.settings-content');
      content.scrollTop = content.scrollHeight;
      return document.querySelector('#retention-days').getBoundingClientRect().bottom <= content.getBoundingClientRect().bottom + 1;
    })()`), true);
    await settings.screenshot('37-directory-settings-narrow.png');
    await settings.evaluate("save({cleanup_enabled:true})");
    await settings.evaluate("$('#cleanup-kinds').scrollIntoView({block:'center'})");
    assert.equal((await settings.evaluate(directoryLayout)).horizontalOverflow, false);
    await settings.screenshot('37-directory-cleanup-narrow.png');
    await settings.evaluate("save({cleanup_enabled:false})");
  } finally {
    await settings.evaluate(`window.__TAURI__.window.getCurrentWindow().setSize(new window.__TAURI__.window.PhysicalSize(${settingsSize.width}, ${settingsSize.height}))`);
    await settings.evaluate("document.querySelector('.settings-content').scrollTop = 0");
  }
  const plan = (await settings.evaluate(command('snapshot'))).cleanup_schedule;
  assert.ok(plan.next_check > Date.now() && !plan.checking);
  await settings.evaluate("save({cleanup_enabled:true})");
  assert.equal(await settings.evaluate("$('#cleanup-next').textContent"),
    await settings.evaluate(`localCheckTime.format(${plan.next_check})`));
  const scopeButtons = "Array.from(document.querySelectorAll('#cleanup-kinds button'))";
  assert.deepEqual(await settings.evaluate(scopeButtons + ".map(button => [button.textContent, button.getAttribute('aria-pressed')])"),
    [['固件','false'], ['移动端','false'], ['PC','false'], ['播放器','false'], ['解压结果','true'], ['链接文档','false']]);
  await settings.evaluate("const scope = $('#cleanup-kinds'); scope.querySelector('[data-cleanup-kind=mobile]').click(); scope.querySelector('[data-cleanup-kind=player]').click(); configWrites");
  assert.deepEqual((await settings.evaluate(command('snapshot'))).config.cleanup_kinds, ['mobile','player','results']);
  const selectedColors = await settings.evaluate(scopeButtons + ".filter(button => button.getAttribute('aria-pressed') === 'true').map(button => getComputedStyle(button).backgroundColor)");
  assert.equal(selectedColors.length, 3);
  assert.equal(new Set(selectedColors).size, 1);
  const shiftColors = await settings.evaluate(`(() => {
    const shift = document.querySelector('#ticket-excluded button').cloneNode(true);
    shift.setAttribute('aria-pressed', 'true');
    $('#ticket-excluded').append(shift);
    const colors = [shift, $('#cleanup-kinds [aria-pressed=true]')].map(button => {
      const style = getComputedStyle(button);
      return [style.backgroundColor, style.color, style.borderColor];
    });
    shift.remove();
    return colors;
  })()`);
  assert.notEqual(selectedColors[0], 'rgba(0, 0, 0, 0)');
  assert.deepEqual(shiftColors[0], shiftColors[1]);
  assert.ok(await settings.evaluate(scopeButtons + ".every(button => getComputedStyle(button, '::before').content === 'none')"));
  await settings.evaluate("$('#cleanup-next').scrollIntoView({block:'nearest'})");
  await settings.screenshot('55-directory-cleanup-scope.png');
  await settings.evaluate("save({cleanup_kinds:[]})");
  assert.equal(await settings.evaluate("$('#cleanup-next').textContent"), '未选择清理范围');
  await settings.evaluate("save({cleanup_kinds:['results']})");
  const stableRetention = await settings.evaluate(`(async () => {
    const control = $('#retention-days');
    const content = $('.settings-content');
    control.focus();
    const button = $('.directory-action');
    const scroll = content.scrollTop;
    for (const days of [4, 5, 6]) {
      control.value = days;
      control.dispatchEvent(new Event('change'));
    }
    await configWrites;
    return [$('.directory-action') === button, document.activeElement === control,
      content.scrollTop === scroll, control.valueAsNumber];
  })()`);
  assert.deepEqual(stableRetention, [true, true, true, 6]);
  await settings.send('Input.dispatchKeyEvent', { type:'keyDown', key:'ArrowUp', code:'ArrowUp', windowsVirtualKeyCode:38 });
  await settings.send('Input.dispatchKeyEvent', { type:'keyUp', key:'ArrowUp', code:'ArrowUp', windowsVirtualKeyCode:38 });
  await waitSnapshot(settings, s => s.config.retention_days === 7);
  const increment = await settings.evaluate(`(() => {
    const control = $('#retention-days');
    control.scrollIntoView({block:'nearest'});
    const bounds = control.getBoundingClientRect();
    const style = getComputedStyle(control);
    return {x:bounds.right - parseFloat(style.paddingRight) - 7, y:bounds.top + bounds.height * .3};
  })()`);
  await settings.send('Input.dispatchMouseEvent', { type:'mouseMoved', ...increment });
  for (let index = 0; index < 2; index++) {
    await settings.send('Input.dispatchMouseEvent', { type:'mousePressed', button:'left', clickCount:1, ...increment });
    await settings.send('Input.dispatchMouseEvent', { type:'mouseReleased', button:'left', clickCount:1, ...increment });
  }
  await settings.evaluate('configWrites');
  assert.equal((await settings.evaluate(command('snapshot'))).config.retention_days, 9);
  assert.deepEqual((await settings.evaluate(command('snapshot'))).cleanup_schedule, plan);
  await settings.send('Input.dispatchKeyEvent', { type:'keyDown', key:'Escape', code:'Escape', windowsVirtualKeyCode:27 });
  await settings.send('Input.dispatchKeyEvent', { type:'keyUp', key:'Escape', code:'Escape', windowsVirtualKeyCode:27 });
  await settings.evaluate("$('#cleanup-next').scrollIntoView({block:'nearest'})");
  await settings.screenshot('54-directory-next-cleanup.png');
  const configFile = join(output, 'data', 'rust-session.json');
  const parkedConfig = configFile + '.retention-test';
  await rename(configFile, parkedConfig);
  try {
    await mkdir(configFile);
    try {
      await settings.evaluate("$('#retention-days').value = 8; $('#retention-days').onchange(); configWrites");
      assert.equal(await settings.evaluate("$('#retention-days').valueAsNumber"), 9);
      assert.match(await settings.evaluate("$('#settings-error').textContent"), /失败/);
    } finally { await rmdir(configFile); }
  } finally { await rename(parkedConfig, configFile); }
  await settings.evaluate("window.__TAURI__.event.emit('core-event', {event:'cleanup_schedule', data:{checking:true, next_check:null}})");
  assert.equal(await settings.evaluate("$('#cleanup-next').textContent"), '正在检查');
  await settings.evaluate(`window.__TAURI__.event.emit('core-event', {event:'cleanup_schedule', data:${JSON.stringify(plan)}})`);
  const roots = (await settings.evaluate(command('snapshot'))).config.watch_dirs;
  await settings.evaluate("save({watch_dirs:[]})");
  assert.equal(await settings.evaluate("$('#cleanup-next').textContent"), '未配置监控目录');
  await settings.evaluate(`save(${JSON.stringify({ watch_dirs: roots, cleanup_enabled: false, retention_days: 3 })})`);
  assert.equal(await settings.evaluate("$('#cleanup-next-row').hidden"), true);
  results.push('真实保留天数连续保存及键盘调节，保留目录按钮节点、键盘焦点和滚动，保存失败回滚；实际清理计划和模拟检查中事件显示正确');
  results.push('设置滚动条有 2 像素空闲滑块和内侧留边，目录管理默认和窄窗操作右对齐，可滚动至保留天数');
  results.push('TGZ、TGZ.TEMP、TAR.GZ 合并计数，ZIP 单列，按组入队和空结果，取消不入队');
  await main.evaluate(command('monitor', { enabled: true })); await waitSnapshot(main, s => s.monitor.enabled);
  const parked = join(output, 'watch-parked');
  // 配置落盘后监控线程仍可能短暂持有初始化扫描句柄；有界等待它释放，
  // 不强制关闭核心句柄，也不把真实持续占用当作成功。
  for (let attempt = 0; ; attempt++) {
    try { await rename(root, parked); break; }
    catch (error) { if (!['EPERM','EBUSY'].includes(error.code) || attempt >= 60) throw error; await delay(50); }
  }
  await main.evaluate(command('scan'));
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
    assert.equal(await main.evaluate("Boolean(document.getElementById(" + JSON.stringify('task-' + id) + ").querySelector('.task-duration'))"), false);
    await main.screenshot('12-waiting-write.png');
    const exit = once(writer, 'exit'); await writeFile(release, 'release'); await Promise.race([exit, delay(5000).then(() => { throw new Error('隔离写句柄未释放'); })]);
    const completed = await waitTasks(main, count); assert.equal(completed.tasks.find(t => t.id === id).runs, 1); assert.equal(completed.tasks.find(t => t.id === id).state, 'succeeded');
  } finally { await writeFile(release, 'release'); if (writer.exitCode === null) writer.kill(); }
  results.push('真实共享写句柄阻止分析；暂停并移除根后已入队任务仍以原 ID 完成');
  await main.evaluate(command('config', { config: { watch_dirs: [root], monitor_enabled: true } })); await waitSnapshot(main, s => s.monitor.folders[0]?.state === 'ready');
  const geometry = await main.evaluate("({ heights: [...document.querySelectorAll('.task')].map(r=>r.getBoundingClientRect().height), overflow: document.documentElement.scrollWidth > innerWidth })");
  assert.ok(geometry.heights.every(height => height >= 42 && height <= 43), JSON.stringify(geometry)); assert.equal(geometry.overflow, false);
  await main.screenshot('09-monitored-results.png');
  const finalSnapshot = await main.evaluate(command('snapshot'));
  return { count, root, tasks: finalSnapshot.tasks.map(({ id, source, state, attempt, runs, suppress_auto_open }) => ({ id, source, state, attempt, runs, suppress_auto_open })) };
}
async function seedFailedPhones() {
  const history = join(output, 'data', 'tauri-proadmin-downloads.json');
  for (const id of ['short', 'long', 'missing']) {
    const path = join(output, 'SYNTHETIC0000002_' + id + '_Logs.zip');
    await writeFile(path, 'isolated phone fixture');
    execFileSync('python', ['-c', readFileIdentity + `
history, source, key = Path(sys.argv[1]), Path(sys.argv[2]), sys.argv[3]
rows = json.loads(history.read_text(encoding='utf-8'))
rows[key] = {'log':{'id':key,'name':source.name,'file_path':'','kind':'client','label':'iOS','serial':'','created':'2026-12-25T19:30:00+08:00'},
             'stage':'失败','error':'解密失败：解密服务返回空 ZIP' if key == 'short' else '详细原因'*40,
             'root':str(source.parent),'local':True,'source':str(source),'identity':identity,'core':False,'received':0}
history.write_text(json.dumps(rows), encoding='utf-8')
`, history, path, id]);
    if (id === 'missing') await unlink(path);
  }
}
async function verifyFailedPhones(main) {
  const wait = async expression => {
    for (let i=0; i<100; i++) {
      if (await main.evaluate(expression)) return;
      await delay(40);
    }
    assert.fail(expression);
  };
  await wait("historyReady && cloudTransfers.some(row => row.log.id === 'short')");
  await main.evaluate("searchBox.value = 'SYNTHETIC0000002'; applySearch()");
  await wait("$('#task-cloud-short .task-meta')?.innerText.includes('解密结果为空')");
  assert.equal(await main.evaluate("$('#task-cloud-short .task-reason').textContent"), '解密失败：解密服务返回空 ZIP');
  // 在同一行收窄、还原，验证折叠只由可用宽度决定。
  await main.evaluate("$('#task-cloud-long .task-text').style.flex = '0 0 135px'");
  await wait("$('#task-cloud-long .task-error').classList.contains('folded')");
  assert.ok(await main.evaluate(`(() => {
    const row = $('#task-cloud-long');
    row.querySelector('.state').focus();
    return !row.querySelector('.task-meta').innerText.includes('详细原因') && row.querySelector('.task-reason').innerText === '详细原因'.repeat(40);
  })()`));
  await main.evaluate("$('#task-cloud-long .task-text').style.removeProperty('flex')");
  await wait("$('#task-cloud-long .task-meta').innerText.includes('详细原因')");
  for (const id of ['short', 'long', 'missing']) {
    const selector = '#task-cloud-' + id;
    assert.ok(await main.evaluate(`(() => {
      $('${selector} [data-action=more]').click();
      return !!$('#task-menu button.destructive') && !$('#task-menu').textContent.includes('失败原因');
    })()`));
    if (id === 'missing') {
      await wait("$('#task-menu button.destructive:disabled')?.dataset.hint.includes('不存在')");
      await main.evaluate("[...document.querySelectorAll('#task-menu button')].find(button => button.textContent === '从列表移除').click()");
      await wait("!$('#task-cloud-missing')");
      await main.evaluate('clearSearch(); toast.hide()');
      break;
    }
    await wait("$('#task-menu button.destructive:enabled')?.textContent === '删除日志包…'");
    const popup = await connect('task-menu');
    const menuId = await main.evaluate('taskPopup.id');
    const ready = `current?.id === ${menuId} && document.hasFocus() && !!taskMenu.querySelector('button.destructive:enabled')`;
    for (let i = 0; i < 100 && !await popup.evaluate(ready); i++) await delay(40);
    assert.ok(await popup.evaluate(ready));
    await popup.evaluate("taskMenu.querySelector('button.destructive').click()");
    popup.ws.close();
    await wait("$('#delete-confirm').open && document.activeElement.value === 'cancel'");
    await main.evaluate("$('#delete-confirm [value=delete]').click()");
    await wait(`!$('${selector}')`);
    await assert.rejects(stat(join(output, 'SYNTHETIC0000002_' + id + '_Logs.zip')), {code:'ENOENT'});
  }
  results.push('失败原因整段折叠与悬停全文，同目录连续删除两份手机日志，缺失文件保留置灰入口');
}

async function verifyHistoryStartup(main) {
  const wait = async (condition, timeout = 4000) => {
    const end = Date.now() + timeout;
    while (Date.now() < end) {
      if (await main.evaluate(condition)) return;
      await delay(50);
    }
    assert.fail(condition);
  };
  await wait("historyReady && !$('.task-skeleton').offsetHeight");
  // 在隔离窗口挂起一次订阅等待，走真实的降级和重试入口，再放行旧请求。
  await main.evaluate(`(() => {
    const listener = coreListener;
    coreListener = new Promise(resolve => { window.resumeHistory = () => resolve(() => {}); });
    historyReady = false;
    $('#drop-area').setAttribute('aria-busy', 'true');
    render();
    void loadInitialHistory();
    coreListener = listener;
  })()`);
  assert.ok(await main.evaluate("$('.task-skeleton span').offsetHeight === 42 && $('.task-skeleton').ariaHidden === 'true'"));
  await wait("!$('.task-skeleton').offsetHeight && !historyStatus.hidden && retryHistory.hidden", 5000);
  await wait("!retryHistory.hidden && historyStatus.innerText.includes('加载超时')", 7000);
  await main.screenshot('history-timeout.png');
  await main.evaluate('retryHistory.click()');
  await wait("historyReady && historyStatus.hidden && !$('#drop-area').hasAttribute('aria-busy')");
  await main.evaluate('window.resumeHistory(); delete window.resumeHistory');
  await wait("historyReady && historyStatus.hidden && !$('.task-skeleton').offsetHeight");
  results.push('历史读取缓慢时结束骨架占位，超时后可重试，迟到的订阅不覆盖重试结果');
}

async function verifyPhotoAudit(main) {
  async function waitFor(condition) {
    for (let i = 0; i < 100; i++) {
      if (await main.evaluate(condition)) return;
      await delay(50);
    }
    assert.fail(condition + ' ' + await main.evaluate('document.body.innerText.slice(-500)'));
  }
  await waitFor("!!document.querySelector('.task [data-action=report]')");
  const original = await main.evaluate('[screenX, screenY, outerWidth, outerHeight]');
  assert.equal(await main.evaluate("document.querySelectorAll('.photo-toggle').length"), 0);
  await main.evaluate("document.querySelector('.task [data-action=report]').closest('.task').dispatchEvent(new MouseEvent('contextmenu',{bubbles:true,clientX:150,clientY:100,button:2}))");
  assert.equal(await main.evaluate("[...document.querySelectorAll('.task-menu-label')].find(t => t.textContent === '相册备份核对').closest('button').click(); !!document.querySelector('.task .state.running') && !!document.querySelector('.photo-stop') && !document.querySelector('dialog[open]')"), true);
  const originalGeometry = 'JSON.stringify([screenX, screenY, outerWidth, outerHeight]) === ' + JSON.stringify(JSON.stringify(original));
  await waitFor("document.querySelector('.photo-toggle')?.ariaExpanded === 'false'");
  assert.ok(await main.evaluate(originalGeometry + " && !document.querySelector('.photo-summary')"));
  await main.evaluate("document.querySelector('.photo-toggle').click()");
  await waitFor("document.querySelector('.photo-summary')?.innerText.includes('1 项需核查')");
  await delay(200);
  assert.ok(await main.evaluate(originalGeometry));
  assert.ok(await main.evaluate(`(() => {
    const row = document.querySelector('.photo-summary').closest('.task');
    row.dispatchEvent(new PointerEvent('pointerenter'));
    const bar = row.querySelector('.task-actions').getBoundingClientRect();
    const toggle = row.querySelector('.photo-toggle');
    const box = toggle.getBoundingClientRect();
    return bar.bottom <= box.top && toggle.contains(document.elementFromPoint(box.x + box.width / 2, box.y + box.height / 2));
  })()`));
  await main.screenshot('photos-summary.png');
  await main.evaluate("document.querySelector('.photo-summary .photo-line:first-child button').click()");
  await waitFor('innerWidth >= Math.min(760, screen.availWidth - 20)');
  await waitFor("document.querySelector('.photo-row')?.innerText.includes('目标外跳过')");
  await waitFor("innerWidth < 760 || !!document.querySelector('#photos-side .photo-detail')");
  await main.screenshot('photos-list.png');
  assert.ok(await main.evaluate(`(() => {
    const link = $('#photos-link'), panel = $('#photos-confirm');
    link.click();
    const bounds = panel.getBoundingClientRect(), anchor = link.getBoundingClientRect();
    return !panel.hidden && !$('#photos').hidden && $('.workspace').hidden
      && document.activeElement === $('#photos-log-search') && bounds.width > 0
      && bounds.bottom <= innerHeight && bounds.top >= anchor.bottom && Math.abs(bounds.right - anchor.right) < 1;
  })()`), '关联面板应在当前明细页贴靠入口展开');
  assert.ok(await main.evaluate(`(() => {
    const original = previousTasks;
    const origin = [...original.values()].find(task => photos.result(task.id));
    const serial = 'SYNTHETIC0000001';
    const ready = { id: 'ready', serial: serial.toLowerCase(), log_type: '安卓', source: 'ready.zip',
      state: 'succeeded', client_output_id: 'output', output: 'decoded', time: 1 };
    const failed = { id: 'failed', serial, log_type: 'iOS', source: 'failed.zip', cloudId: 'transfer',
      dragReady: true, state: 'failed', cloudFailed: true, error: '合成失败原因', time: 2 };
    const rows = () => [...document.querySelectorAll('#photos-logs input')];
    try {
      previousTasks = new Map([{ ...origin, serial, serial_conflict: false }, ready, failed,
        { ...ready, id: 'other', serial: 'SYNTHETIC0000002' }, { ...ready, id: 'unknown', serial: '' },
        { ...ready, id: 'conflict', serial_conflict: true }, { ...failed, id: 'partial', dragReady: false },
        { ...failed, id: 'pending', state: 'waiting', cloudFailed: false, stage: '等待解密', time: 3 }
      ].map(task => [task.id, task]));
      photos.refreshChoice();
      const [first, pending, failure] = rows();
      if (rows().map(input => input.value).join() !== 'ready,pending,failed' || first.disabled
          || !pending.disabled || !failure.disabled || !failure.closest('label').title.includes(failed.error)) return false;
      failure.closest('label').dispatchEvent(new MouseEvent('dblclick'));
      pending.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true }));
      if ($('#photos-confirm').hidden || !$('#photos-associate').disabled) return false;
      rows()[0].click();
      if ($('#photos-associate').disabled) return false;
      previousTasks.set(ready.id, { ...failed, id: ready.id });
      $('#photos-associate').click();
      if ($('#photos-confirm').hidden || !$('#photos-associate').disabled || !rows().every(input => input.disabled)) return false;
      previousTasks.set(ready.id, ready);
      photos.refreshChoice();
      return rows()[0].value === ready.id && !rows()[0].disabled && $('#photos-associate').disabled;
    } finally {
      previousTasks = original;
      photos.refreshChoice();
    }
  })()`), '只显示同设备已下载的手机日志，失败和等待任务应可见且无法关联');
  await main.evaluate("$('#photos-link').click()");
  assert.ok(await main.evaluate("$('#photos-confirm').hidden && !$('#photos').hidden"));
  if (await main.evaluate(hasMaterial)) {
    await verifyMaterialPicker(main, '#photos-page');
    assert.equal(await main.evaluate("$('#photos').hidden"), false, 'Esc 关闭分类列表时应留在相册核对页');
    await main.evaluate("$('#photos-filter').click()");
    assert.ok(await main.evaluate(`(() => {
      const dialog = $('#photos-options');
      const color = getComputedStyle(dialog).backgroundColor;
      const controls = [$('#photos-page'), $('#photos-device'), $('#photos-form select')];
      return dialog.matches(':modal') && getComputedStyle($('.app-window')).filter.includes('blur(')
        && color.startsWith('rgba(') && Number.parseFloat(color.split(',').at(-1)) < .75
        && controls.every(field => getComputedStyle(field).appearance !== 'base-select'
          || getComputedStyle(field, '::picker-icon').alignSelf === 'center');
    })()`), '核对范围应透出窗口底色、虚化下方明细，三个下拉箭头均居中');
    await main.screenshot('photos-filter.png');
    await verifyMaterialPicker(main, '#photos-form select');
    assert.equal(await main.evaluate("$('#photos-options').open"), true);
    await main.evaluate("$('#photos-dismiss').click()");
    assert.equal(await main.evaluate("getComputedStyle($('.app-window')).filter"), 'none');
    results.push('相册核对范围透色、下拉选择与退出后恢复清晰');
  }
  assert.equal(await main.evaluate(`(() => {
    const search = $('#photos-search'), results = $('#photos-list'), row = results.querySelector('.photo-row');
    search.dispatchEvent(new CompositionEvent('compositionstart'));
    search.value = '没有这张照片';
    search.dispatchEvent(new InputEvent('input', {isComposing:true}));
    if (results.inert || !row.isConnected) return false;
    search.dispatchEvent(new CompositionEvent('compositionend'));
    if (!results.inert || !row.isConnected) return false;
    search.value = '';
    search.dispatchEvent(new InputEvent('input'));
    $('#photos-stats button:last-child').click();
    return results.inert && row.isConnected;
  })()`), true, '相册输入法组合时保留当前列表，查询中保留旧内容并暂停其交互');
  await waitFor("!$('#photos-list').inert && !!document.querySelector('.photo-row')");
  await main.evaluate("document.querySelector('.photo-row').click()");
  await waitFor("document.querySelector('.photo-detail')?.innerText.includes('/Photos/old/IMG_8642.HEIC')");
  await main.evaluate("document.querySelector('.photo-event button').click()");
  await waitFor("document.querySelector('.photo-raw')?.innerText.includes('[Diff]Request')");
  await main.screenshot('photos-detail.png');
  await main.evaluate("document.querySelector('#photos-notes').click()");
  assert.equal(await main.evaluate("document.querySelector('.photo-sub strong').innerText"), '相册备份核对by洛洛');
  await main.screenshot('photos-notes.png');
  await main.evaluate("document.querySelector('#photos-back').click()");
  await waitFor("!document.querySelector('.workspace').hidden && !!document.querySelector('.photo-summary')");
  await waitFor(originalGeometry);
  await main.evaluate("document.querySelector('.photo-summary .photo-line:last-child button').click()");
  await waitFor("document.querySelector('.photo-row')?.innerText.includes('IMG_8642')");
  assert.ok(await main.evaluate(originalGeometry));
  await main.evaluate("document.querySelector('#photos-back').click()");
  await main.evaluate("document.querySelector('.photo-toggle').click()");
  assert.equal(await main.evaluate("document.querySelector('.photo-toggle').ariaExpanded"), 'false');
  await waitFor(originalGeometry);
  assert.equal(await main.evaluate("document.querySelectorAll('.photo-summary').length"), 0);
  await main.evaluate("document.querySelector('.photo-toggle').click()");
  await waitFor("!!document.querySelector('.photo-summary')");
  await main.evaluate(`(() => {
    const link = $('.photo-summary .photo-line:last-child button:nth-child(2)');
    link.scrollIntoView({ block: 'nearest' });
    link.click();
  })()`);
  await waitFor("!document.querySelector('#photos-confirm').hidden && !document.querySelector('#photos-empty').hidden");
  assert.ok(await main.evaluate(originalGeometry));
  await main.evaluate("document.querySelector('#photos-manual').click()");
  assert.match(await main.evaluate("document.querySelector('#task-menu').innerText"), /选择已解密目录/);
  await main.evaluate(`(() => {
    for (let i = 0; i < 2; i++) document.activeElement.dispatchEvent(new KeyboardEvent('keydown', {key:'Escape', bubbles:true, cancelable:true}));
  })()`);
  assert.ok(await main.evaluate("$('#photos-confirm').hidden && !$('.workspace').hidden && !!$('.photo-summary')"));
  await main.evaluate("$('.photo-toggle').click()");
  await waitFor(originalGeometry);
  results.push('核对与摘要保持原窗、仅查看明细切换宽屏、返回复原、需核查和关联保持原窗');
}

async function close(cdp) {
  await cdp.evaluate(command('config', { config: { close_mode: 'exit' } }));
  const exit = once(child, 'exit');
  await cdp.evaluate('window.__TAURI__.window.getCurrentWindow().close()').catch(() => {});
  await Promise.race([exit, delay(10000).then(() => { throw new Error('正常关闭未等到进程退出'); })]);
  cdp.ws.close();
}

async function nativeClick(target, selector) {
  const [x, y] = await target.evaluate(`(async () => {
    const origin = await __TAURI__.window.getCurrentWindow().innerPosition();
    const r = document.querySelector(${JSON.stringify(selector)}).getBoundingClientRect();
    return [Math.round(origin.x + (r.left + r.width / 2) * devicePixelRatio),
      Math.round(origin.y + (r.top + r.height / 2) * devicePixelRatio)];
  })()`);
  execFileSync('python', ['-c', 'from ctypes import windll; import sys,time; u=windll.user32; u.SetProcessDPIAware(); u.SetCursorPos(int(sys.argv[1]),int(sys.argv[2])); time.sleep(.05); u.mouse_event(2,0,0,0,0); u.mouse_event(4,0,0,0,0)', String(x), String(y)]);
}

async function titlebarDrag(page) {
  const focused = () => page.evaluate('document.hasFocus()');
  for (let i = 0; i < 60 && !await focused(); i++) await delay(50);
  assert.equal(await focused(), true, '原生拖动前窗口应在前台');
  const outer = () => page.evaluate(`(async () => {
    const current = __TAURI__.window.getCurrentWindow();
    return { position: await current.outerPosition(), size: await current.outerSize() };
  })()`);
  return async (selector, direction, name) => {
    const before = await outer();
    const [x, y] = await page.evaluate(`(async () => {
      const origin = await __TAURI__.window.getCurrentWindow().innerPosition();
      const target = $(${JSON.stringify(selector)});
      const rect = target.getBoundingClientRect();
      let { left, right } = rect;
      if (target.matches('.cloud-title-path')) left = $('#folder').getBoundingClientRect().right;
      if (target.matches('.title-actions')) {
        left = $('#settings').getBoundingClientRect().right;
        right = $('.caption-buttons').getBoundingClientRect().left;
      }
      const x = (left + right) / 2, y = (rect.top + rect.bottom) / 2;
      if (document.elementFromPoint(x, y) !== target) throw new Error('鼠标起点没有命中标题栏拖动区');
      return [Math.round(origin.x + x * devicePixelRatio), Math.round(origin.y + y * devicePixelRatio)];
    })()`);
    execFileSync('python', ['-c', `from ctypes import windll
import sys, time
u = windll.user32
u.SetProcessDPIAware()
x, y, direction = map(int, sys.argv[1:])
u.SetCursorPos(x, y)
time.sleep(.08)
u.mouse_event(2, 0, 0, 0, 0)
try:
    time.sleep(.25)
    for step in range(1, 5):
        u.SetCursorPos(x + 16 * step * direction, y + 10 * step * direction)
        time.sleep(.05)
finally:
    u.mouse_event(4, 0, 0, 0, 0)
`, String(x), String(y), String(direction)]);
    const after = await outer();
    assert.ok((after.position.x - before.position.x) * direction > 30 &&
      (after.position.y - before.position.y) * direction > 20, `${name}应能拖动窗口`);
    assert.deepEqual(after.size, before.size, '拖动标题栏不应改变窗口尺寸');
  };
}

async function verifyCloudTitlebarDrag(cloud) {
  const drag = await titlebarDrag(cloud);
  await drag('.cloud-title-path', 1, '下载路径旁的空白处');
  await drag('.titlebar h1', -1, '标题文字');
  await nativeClick(cloud, '#folder');
  assert.equal(await cloud.evaluate("$('#cloud-directory-menu').matches(':popover-open')"), true, '目录按钮仍应打开菜单');
  await cloud.evaluate('directoryMenu.close()');
  await nativeClick(cloud, '#close');
  const visible = () => cloud.evaluate('__TAURI__.window.getCurrentWindow().isVisible()');
  for (let i = 0; i < 60 && await visible(); i++) await delay(50);
  assert.equal(await visible(), false, '关闭按钮仍应关闭小窗');
  results.push('Windows 原生鼠标验证云端日志标题和空白处可拖动，目录和关闭按钮仍可点击');
}

async function verifyBallWorkArtwork(ball) {
  const checkTrace = `(async () => {
    prepareFrames('work');
    await Promise.all(series.work.map(key => images[key].decode()));
    const savedTrace = traceAge;
    try {
      setArtwork('work', true, false, null);
      transition = null;
      // 按线段覆盖的位置采样，确认线头往右走，已经绘制的左半段保留。
      const sample = phase => {
        cancelAnimationFrame(animation);
        lastFrame = 0;
        traceAge = phase * 1700;
        draw(performance.now());
        const bright = (x, y) => {
          const pixels = ctx.getImageData(x * 4, y * 4, 12, 12).data;
          return pixels.some((channel, i) => i % 4 === 1 && channel > 160);
        };
        return [bright(13, 33), bright(49, 33), bright(28, 22), bright(33, 43)];
      };
      const frames = [sample(.17), sample(.8)];
      moveDragArtwork(12);
      pressed = frozen = true;
      try { frames.push(sample(.17), sample(.8)); }
      finally { pressed = frozen = false; finishDragArtwork(false); }
      return frames;
    } finally {
      traceAge = savedTrace;
      reportStatus();
    }
  })()`;
  await ball.send('Emulation.setEmulatedMedia', {features: [
    {name:'prefers-reduced-motion', value:'no-preference'}, {name:'forced-colors', value:'none'},
  ]});
  try {
    assert.deepEqual(await ball.evaluate(checkTrace), [
      [true,false,false,false], [true,true,true,true], [true,false,false,false], [true,true,true,true],
    ]);
    await ball.send('Emulation.setEmulatedMedia', {features: [
      {name:'prefers-reduced-motion', value:'reduce'}, {name:'forced-colors', value:'none'},
    ]});
    assert.deepEqual(await ball.evaluate(checkTrace), Array.from({length:4}, () => [true,true,true,true]));
  } finally {
    await ball.send('Emulation.setEmulatedMedia', {features:[]});
  }
  results.push('Windows WebView2 验证工作态诊断线从左到右绘制、拖动中继续绘制、减少动画时静止');
}

async function verifyBallTransferArtwork(ball) {
  const original = await ball.evaluate('JSON.stringify({downloads, update, config, duty})');
  const cases = [
    ['0%', {stage:'下载中', received:0, total:100}, 'download', 0],
    ['50%', {stage:'下载中', received:50, total:100}, 'download', .5],
    ['63%', {stage:'下载中', received:63, total:100}, 'download', .63],
    ['100%', {stage:'下载中', received:100, total:100}, 'download', 1],
    ['上传 42%', {stage:'上传中', received:42, total:100}, 'download', .42],
    ['未知总量', {stage:'下载结果', received:10}, 'download', null],
    ['获取结果', {stage:'获取结果'}, 'download', null],
    ['核验', {stage:'核验中'}, 'download', null],
    ['解压', {stage:'解压中'}, 'download', null],
    ['待登录', {stage:'授权已过期'}, 'authorization', null],
  ];
  const images = [];
  // 记录相同姿态的静态帧，避免过渡时间影响对照。
  await ball.send('Emulation.setEmulatedMedia', {
    features: [{name:'prefers-reduced-motion', value:'reduce'}],
  });
  try {
    for (const [label, fixture, state, fraction] of cases) {
      const image = await ball.evaluate(`(async () => {
        updateTransfers([{${JSON.stringify(fixture).slice(1,-1)}, log:{id:'test-progress',name:'test.zip'}}]);
        await Promise.all(series[requested].map(key => images[key].decode()));
        await new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)));
        for (let frame = 0; animation && frame < 10; frame++) await new Promise(requestAnimationFrame);
        return { state: requested, fraction: transfer?.fraction ?? null, animation, image: canvas.toDataURL() };
      })()`);
      assert.equal(image.state, state, label);
      assert.equal(image.fraction, fraction, label);
      assert.equal(image.animation, 0, label);
      images.push([label, image.image]);
    }
    const downloads = images.filter(([label]) => /^d+%$|未知总量/.test(label));
    assert.equal(new Set(downloads.map(([,image]) => image)).size, 1, '下载百分比仅显示在气泡中');
    assert.equal(new Set(images.map(([,image]) => image)).size, 6, '上传、下载、等待、核验、解压和授权姿态应有区别');
    assert.equal(await ball.evaluate(`(async () => {
      updateTransfers([{stage:'下载中',received:0,total:100,log:{id:'test-progress',name:'test.zip'}}]);
      const tick = (stage,received) => __TAURI__.event.emit('cloud-progress', {id:'test-progress', stage, received, total:100});
      await tick('下载中', 77);
      await tick('上传中', 12);
      await new Promise(requestAnimationFrame);
      return transfer?.fraction;
    })()`), .77, '增量更新只接受同 ID 同阶段的字节进度');
    const chart = await ball.evaluate(`(async () => {
      const entries = ${JSON.stringify(images)};
      const comparison = document.createElement('canvas');
      comparison.width = entries.length * 92 + 80;
      comparison.height = 234;
      const paint = comparison.getContext('2d');
      paint.textAlign = 'center';
      paint.font = '13px "Segoe UI", "Microsoft YaHei UI", sans-serif';
      for (const [size, top, title] of [[64, 0, '100%'], [80, 112, '125%']]) {
        paint.fillStyle = top ? '#182532' : '#eef4fb';
        paint.fillRect(0, top, comparison.width, top ? 122 : 112);
        paint.fillStyle = top ? '#eef4fb' : '#182532';
        paint.fillText(title, 36, top + 49);
        for (const [index, [label, data]] of entries.entries()) {
          const portrait = new Image();
          portrait.src = data;
          await portrait.decode();
          const x = 92 * index + 80 + (92 - size) / 2;
          paint.drawImage(portrait, x, top + 10, size, size);
          paint.fillText(label, x + size / 2, top + 29 + size);
        }
      }
      return comparison.toDataURL().split(',')[1];
    })()`);
    await writeFile(join(output, '悬浮球进度与阶段.png'), Buffer.from(chart, 'base64'));

    assert.equal(await ball.evaluate(`(() => {
      downloads = [];
      update = {state:'downloading', bytes:29, candidate:{size:100}};
      reportStatus();
      return transfer.percent === 29 && transfer.installer;
    })()`), true);
    assert.equal(await ball.evaluate(`(() => {
      updateTransfers([{stage:'下载中',received:63,total:100,log:{id:'cloud-priority',name:'test.zip'}}]);
      return transfer.percent === 63 && !transfer.installer;
    })()`), true);
    assert.equal(await ball.evaluate(`(() => {
      update = {state:'waiting'};
      reportStatus();
      return requested;
    })()`), 'paused', '准备安装优先于传输');
    assert.equal(await ball.evaluate(`(() => {
      downloads = [];
      update = {state:'available',candidate:{version:'99.0.0'}};
      config = {...config,monitor_enabled:false};
      duty = {available:true,self_online:true};
      reportStatus();
      return requested;
    })()`), 'paused', '监控暂停优先于值班及候选更新');
    assert.equal(await ball.evaluate(`(() => {
      updateTask({id:'ball-feedback',state:'running',source:'manual.tgz'});
      updateTask({id:'ball-feedback',state:'succeeded',source:'manual.tgz',completion_feedback:true});
      reportStatus();
      return requested;
    })()`), 'complete');
    await delay(760);
    assert.equal(await ball.evaluate('requested'), 'paused');
    assert.equal(await ball.evaluate(`(() => {
      updateTask({id:'ball-feedback',state:'running',source:'automatic.tgz'});
      updateTask({id:'ball-feedback',state:'succeeded',source:'automatic.tgz'});
      reportStatus();
      return requested;
    })()`), 'paused');
  } finally {
    await ball.evaluate(`(() => {
      ({downloads, update, config, duty} = ${original});
      tasks.delete('ball-feedback');
      stopCompletion();
      reportStatus();
    })()`);
    await ball.send('Emulation.setEmulatedMedia', {features:[]});
  }
  results.push('Windows WebView2 验证接收和上传姿态独立于进度、等比例对照、解密授权、更新优先级和手动完成回执');
}

async function verifyBallCloudShortcut(ball) {
  const { x, y, size, gap, scale } = await ball.evaluate(`(async () => {
    const ballWindow = __TAURI__.window.getCurrentWindow();
    const {x,y} = await ballWindow.innerPosition();
    const scale = await ballWindow.scaleFactor();
    return {x,y,scale,size:Math.round(64 * scale),gap:Math.round(4 * scale)};
  })()`);
  const native = (point = [], click = false) => JSON.parse(execFileSync('python', ['-c', `
from ctypes import windll, wintypes, byref
import sys, json
u = windll.user32
u.SetProcessDPIAware()
if len(sys.argv) > 1:
    u.SetCursorPos(int(sys.argv[1]), int(sys.argv[2]))
    if len(sys.argv) > 3:
        u.mouse_event(2, 0, 0, 0, 0)
        u.mouse_event(4, 0, 0, 0, 0)
# 入口按需创建，桌面上可能已有另一份程序的同名窗口。
def owned(title):
    hwnd = 0
    pid = wintypes.DWORD()
    while hwnd := u.FindWindowExW(None, hwnd, None, title):
        u.GetWindowThreadProcessId(hwnd, byref(pid))
        if pid.value == ${child.pid}:
            return hwnd
    return 0
shortcut = owned('云端日志')
effect = owned('云端日志悬停动效')
bounds = wintypes.RECT()
u.GetWindowRect(shortcut, byref(bounds))
print(json.dumps(dict(focus=u.GetForegroundWindow(), visible=bool(u.IsWindowVisible(shortcut)),
    effect=bool(u.IsWindowVisible(effect)), edges=[bounds.left,bounds.top,bounds.right,bounds.bottom])))
`, ...point.map(String), ...(click ? ['click'] : [])], {encoding:'utf8'}));
  const wait = async (test, message) => {
    for (let index=0; index<60; index++) {
      if (await test()) return;
      await delay(25);
    }
    assert.fail(message);
  };
  const center = [x + Math.floor(size / 2), y + Math.floor(size / 2)];
  const outside = [x - size, center[1]];
  const focus = native(outside).focus;
  native(center);
  native(outside);
  await delay(160);
  assert.equal(native().visible, false, '快速经过球体时不显示云朵');
  native(center);
  await wait(() => native().visible, '悬停球体后应显示云朵');
  const shortcut = await connect('ball-cloud');
  const { edges: [left, top, right, bottom] } = native();
  assert.equal(bottom + gap, y, '常规位置应在球体上方');
  assert.deepEqual([right-left,bottom-top], [Math.round(44*scale),Math.round(36*scale)]);
  assert.ok(Math.abs((left + right) / 2 - (x + size / 2)) < 1);
  const cloudPoint = [Math.floor((left + right)/2), Math.floor((top + bottom)/2)];
  const downloadMark = "document.querySelector('.cloud-download')";
  assert.equal(await shortcut.evaluate(`getComputedStyle(${downloadMark}).animationName`), 'cloud-download-pulse');
  assert.equal(await shortcut.evaluate("typeof cloudMotion === 'undefined' && typeof response === 'undefined'"), true, '云朵按钮不应保留光片周期形变逻辑');
  assert.equal(await ball.evaluate("ball.hasAttribute('data-hover')"), true, '悬停球体应标记 data-hover');
  assert.equal(await ball.evaluate("typeof cloudCue === 'undefined' && typeof drawCloudReception === 'undefined'"), true, '球体不应保留云端联动变形逻辑');
  assert.equal(native().focus, focus, '悬停球体不应激活应用窗口');
  // 连续采样悬停动作，确认会从动作切回或轮换而非永久定格，且不开启 shadowBlur。
  await ball.evaluate(`(() => {
    window.hoverKinds = new Set();
    window.hoverShadow = 0;
    const orig = draw;
    draw = now => {
      if (hoverAction) window.hoverKinds.add(hoverAction.kind);
      orig(now);
      window.hoverShadow = Math.max(window.hoverShadow, ctx.shadowBlur);
    };
  })()`);
  await delay(600);
  const hoverSample = await ball.evaluate('({kinds:[...hoverKinds], shadow:hoverShadow, filter:getComputedStyle(canvas).filter})');
  assert.equal(hoverSample.shadow, 0, '悬停球体不应在画布内叠加彩色 shadowBlur');
  assert.ok(hoverSample.filter.includes('drop-shadow'), `悬停应使用清晰中性外影：${hoverSample.filter}`);
  // 额外验证最常见的在线接待态（reception）下悬停仍能触发动作与弹性微倾，且减少动画下保留静态阴影反馈。
  const receptionCheck = await ball.evaluate(`(async () => {
    const prev = requested, prevTransition = transition, prevHover = hover;
    try {
      requested = 'reception';
      transition = null;
      prepareFrames('reception');
      setHoverArtwork(false);
      lastGreeting = -Infinity;
      setHoverArtwork(true);
      await new Promise(r => setTimeout(r, 80));
      return { action: hoverAction?.kind || null, tiltAge: hoverTiltAge, filter: getComputedStyle(canvas).filter };
    } finally {
      requested = prev; transition = prevTransition;
      if (prevHover !== hover) setHoverArtwork(prevHover);
    }
  })()`);
  assert.ok(['wink', 'lookup', 'look'].includes(receptionCheck.action), `在线接待态悬停应触发招呼动作：${JSON.stringify(receptionCheck)}`);
  assert.ok(receptionCheck.tiltAge < 260, `在线接待态悬停应触发弹性微倾：${JSON.stringify(receptionCheck)}`);
  // 额外验证接待差值态（information）下小弧不再画居中感叹号，而是右上角小圆点，且悬停动作正常生效。
  const infoCheck = await ball.evaluate(`(async () => {
    const prev = requested, prevTransition = transition, prevHover = hover, prevProfile = currentProfile;
    let centerStroke = 0, badgeArc = 0;
    const origStroke = ctx.stroke.bind(ctx);
    const origArc = ctx.arc.bind(ctx);
    try {
      currentProfile = 'default';
      requested = 'information';
      transition = null;
      informationAge = 500;
      prepareFrames('information');
      for (let i = 0; i < 20 && series.information.some(k => !images[k]?.complete); i++) {
        await new Promise(r => setTimeout(r, 20));
      }
      ctx.stroke = () => { if (ctx.lineWidth === 2.4) centerStroke++; return origStroke(); };
      ctx.arc = (x, y, r, ...rest) => { if (x === 52 && y === 13 && r === 3.5) badgeArc++; return origArc(x, y, r, ...rest); };
      setHoverArtwork(false);
      lastGreeting = -Infinity;
      setHoverArtwork(true);
      await new Promise(r => setTimeout(r, 80));
      draw(performance.now());
      return { action: hoverAction?.kind || null, tiltAge: hoverTiltAge, centerStroke, badgeArc };
    } finally {
      ctx.stroke = origStroke; ctx.arc = origArc;
      currentProfile = prevProfile; requested = prev; transition = prevTransition;
      if (prevHover !== hover) setHoverArtwork(prevHover);
    }
  })()`);
  assert.equal(infoCheck.centerStroke, 0, `小弧 information 态不应画居中感叹号：${JSON.stringify(infoCheck)}`);
  assert.ok(infoCheck.badgeArc >= 1, `小弧 information 态应显示右上角琥珀圆点：${JSON.stringify(infoCheck)}`);
  assert.ok(['wink', 'lookup', 'look'].includes(infoCheck.action), `information 态悬停应触发招呼动作：${JSON.stringify(infoCheck)}`);
  assert.ok(infoCheck.tiltAge < 260, `information 态悬停应触发弹性微倾：${JSON.stringify(infoCheck)}`);
  native(cloudPoint);
  const effect = await connect('ball-cloud-effect');
  assert.equal(await effect.evaluate("Boolean(document.querySelector('canvas'))"), false, '云端光片动画画布应已移除');
  await wait(() => effect.evaluate("!label.hidden && label.textContent === '云端日志'"), '移到云朵上应显示云端日志文字');
  native(outside);
  await wait(() => !native().visible, '鼠标离开后应收起云朵');
  await wait(async () => await shortcut.evaluate(`getComputedStyle(${downloadMark}).animationName`) === 'none', '隐藏后应停止下载箭头动画');
  assert.equal(await effect.evaluate('label.hidden'), true);

  for (const page of [ball, shortcut, effect]) {
    await page.send('Emulation.setEmulatedMedia', {features:[{name:'prefers-reduced-motion', value:'reduce'}]});
  }
  native(center);
  await wait(() => native().visible, '再次停在球体上应恢复云朵');
  assert.equal(await ball.evaluate('hoverAction === null'), true, '减少动画模式悬停球体时保持静态');
  native(cloudPoint);
  await wait(() => shortcut.evaluate("document.querySelector('button').matches(':hover')"), '减少动画模式下云朵应收到原生鼠标悬停');
  await wait(() => effect.evaluate('!label.hidden'), '减少动画模式下也应显示文字');
  assert.equal(await shortcut.evaluate(`getComputedStyle(${downloadMark}).animationName`), 'none');
  assert.equal(await shortcut.evaluate(`getComputedStyle(${downloadMark}).opacity`), '1');
  assert.equal(await shortcut.evaluate("getComputedStyle(document.querySelector('button')).outlineStyle"), 'solid');
  native(outside);
  await wait(() => !native().visible, '结束减少动画测试后应收起云朵');
  for (const page of [ball, shortcut, effect]) await page.send('Emulation.setEmulatedMedia', {features:[]});
  native(center);
  await wait(() => native().visible, '重新悬停应显示云朵');
  native(cloudPoint, true);
  const cloud = await connect('cloud');
  await wait(() => cloud.evaluate("document.hasFocus() && document.activeElement.id === 'serial'"), '点击云朵后应聚焦序列号');
  assert.equal(await cloud.evaluate("document.querySelector('#serial').value"), '');
  assert.equal((await (await fetch(`http://127.0.0.1:${port}/json/list`)).json()).filter(page => page.url.endsWith('/cloud.html')).length, 1);
  assert.equal(native().visible || native().effect, false, '直接点击时应立即清除浮层');
  await cloud.evaluate("document.querySelector('#close').click()");
  shortcut.ws.close();
  effect.ws.close();
  cloud.ws.close();
  results.push('Windows 原生鼠标验证无遮罩悬停轻抬、多动作轮换、云端文字提示、减少动画和点击聚焦序列号');
}

async function verifyWindowCenter(cdp, name) {
  // DOM 就绪不代表主题首帧已经显示；等待真实原生可见后再核对坐标，
  // 不能把窗口创建时的默认坐标误判成最终位置，也不放宽居中断言。
  for (let i = 0; i < 100; i++) {
    if (await cdp.evaluate('window.__TAURI__.window.getCurrentWindow().isVisible()')) break;
    await delay(50);
  }
  assert.equal(await cdp.evaluate('window.__TAURI__.window.getCurrentWindow().isVisible()'), true, name + '应完成首次显示');
  const startupPlacement = await cdp.evaluate(`(async () => {
    const {getCurrentWindow, currentMonitor} = window.__TAURI__.window;
    const appWindow = getCurrentWindow();
    const {workArea} = await currentMonitor();
    const bounds = await appWindow.outerSize();
    const position = await appWindow.outerPosition();
    return {position: {x: position.x, y: position.y}, expected: {
      x: workArea.position.x + Math.max(0, Math.floor((workArea.size.width - bounds.width) / 2)),
      y: workArea.position.y + Math.max(0, Math.floor((workArea.size.height - bounds.height) / 2))
    }};
  })()`);
  assert.deepEqual(startupPlacement.position, startupPlacement.expected, name + '应居中于显示器工作区');
  return startupPlacement;
}

async function verifyNativeFileDrag(main) {
  await main.evaluate(command('config', { config: { open_mode: 'none' } }));
  const documentPath = join(output, 'SYNTHETIC0000001.txt');
  await writeFile(documentPath, 'https://api-zh.ugnas.com/api/system/v1/ua/temp/flashing/downloadUrl?sn=SYNTHETIC0000001&tokenId=synthetic-only');
  await close(main);
  seedDocument(join(output, 'data', 'rust-session.json'), documentPath);
  launch();
  main = await connect();
  const source = join(output, 'diag_拖出 中文.tgz');
  await copyFile(good, source);
  await main.evaluate(command('config', { config: { open_mode: 'none' } }));
  let [id] = await main.evaluate(command('enqueue', { paths: [source] }));
  await waitTasks(main, 1);
  const uploads = [];
  const browserEvents = [];
  const server = createServer(async (request, response) => {
    if (request.url.startsWith('/drag-event?')) {
      browserEvents.push(request.url);
      response.end();
      return;
    }
    if (request.method === 'POST' && request.url === '/upload') {
      const chunks = [];
      for await (const chunk of request) chunks.push(chunk);
      uploads.push({ name: decodeURIComponent(request.headers['test-name']), count: request.headers['test-count'], bytes: Buffer.concat(chunks) });
      response.end('received');
      return;
    }
    response.setHeader('content-type', 'text/html; charset=utf-8');
    response.end(`<!doctype html><title>Arclet native drag upload test</title>
      <style>body{margin:0;height:100vh;display:grid;place-items:center;background:#e3effb;font:24px system-ui}</style>
      <p>Drop an actual file here</p><script>
      addEventListener('dragenter', event => navigator.sendBeacon('/drag-event?enter=' + Array.from(event.dataTransfer.types).join(',')));
      addEventListener('dragover', event => { event.preventDefault(); event.dataTransfer.dropEffect = 'copy'; });
      addEventListener('drop', async event => {
        event.preventDefault();
        const files = event.dataTransfer.files;
        navigator.sendBeacon('/drag-event?drop=' + files.length);
        if (!files.length) return;
        await fetch('/upload', {method: 'POST', headers: {'Test-Name': encodeURIComponent(files[0].name), 'Test-Count': String(files.length)}, body: files[0]});
      });</script>`);
  });
  server.listen(0, '127.0.0.1');
  await once(server, 'listening');
  const edgePath = process.env.NASDIAG_EDGE || 'C:/Program Files (x86)/Microsoft/Edge/Application/msedge.exe';
  const edge = spawn(edgePath, ['--no-first-run', '--no-default-browser-check', '--disable-features=msEdgeFirstRunExperience,msEdgeFRE,msWelcomePage', `--user-data-dir=${join(output, 'edge')}`, `--app=http://127.0.0.1:${server.address().port}/`], { stdio: 'ignore' });
  try {
    await once(edge, 'spawn');
    // 不给产品增加窗口移动权限；只移动本脚本启动的隔离实例。
    execFileSync('python', ['-c', `
from ctypes import windll, wintypes, byref, WINFUNCTYPE
import sys, time
u = windll.user32
u.SetProcessDPIAware()
pid = int(sys.argv[1])
@WINFUNCTYPE(wintypes.BOOL, wintypes.HWND, wintypes.LPARAM)
def move(hwnd, _):
    owner = wintypes.DWORD()
    u.GetWindowThreadProcessId(hwnd, byref(owner))
    if owner.value == pid and u.IsWindowVisible(hwnd):
        if u.IsZoomed(hwnd):
            u.ShowWindow(hwnd, 9)
            time.sleep(.2)
        assert u.SetWindowPos(hwnd, 0, 80, 90, 0, 0, 0x15), 'Could not place Arclet test window'
    return True
u.EnumWindows(move, 0)
time.sleep(.2)
`, String(child.pid)]);
    const rowPoint = () => main.evaluate(`(async () => {
      const window = __TAURI__.window.getCurrentWindow();
      const deadline = performance.now() + 3000;
      const name = () => document.getElementById(${JSON.stringify(`task-${id}`)})?.querySelector('.task-name');
      while (!name() && performance.now() < deadline) await new Promise(r => setTimeout(r, 30));
      const rect = name().getBoundingClientRect();
      const origin = await window.innerPosition();
      return [Math.round(origin.x + (rect.left + 32) * devicePixelRatio), Math.round(origin.y + (rect.top + rect.bottom) / 2 * devicePixelRatio)];
    })()`);
    await main.evaluate(`window.nativeDragEvents = []; for (const type of ['pointerdown', 'pointermove', 'pointerup', 'pointercancel', 'blur']) addEventListener(type, event => { if (window.nativeDragEvents.length < 100) window.nativeDragEvents.push([type, event.clientX, event.clientY, event.buttons, event.target?.className]); }, true); true`);
    // 原生鼠标运行期间必须让本地 HTTP 服务继续处理 Edge 的页面和上传请求。
    const icons = new Map();
    const drag = async mode => {
      const [x, y] = await rowPoint();
      const {stdout} = await promisify(execFile)('python', ['-c', `
from ctypes import windll, wintypes, byref, c_void_p, create_unicode_buffer, WINFUNCTYPE
import ctypes as c, json
import sys, time
u = windll.user32
u.SetProcessDPIAware()
class Cursor(c.Structure):
    _fields_ = [('size',wintypes.DWORD), ('flags',wintypes.DWORD), ('handle',wintypes.HANDLE), ('point',wintypes.POINT)]
class Icon(c.Structure):
    _fields_ = [('icon',wintypes.BOOL), ('x',wintypes.DWORD), ('y',wintypes.DWORD), ('mask',wintypes.HANDLE), ('color',wintypes.HANDLE)]
class Bitmap(c.Structure):
    _fields_ = [('type',c.c_long),('w',c.c_long),('h',c.c_long),('stride',c.c_long),('planes',c.c_ushort),('depth',c.c_ushort),('bits',c.c_void_p)]
def cursor(state=None):
    cur=Cursor(c.sizeof(Cursor)); info=Icon(); bitmap=Bitmap()
    assert u.GetCursorInfo(byref(cur)) and u.GetIconInfo(c_void_p(cur.handle),byref(info))
    try:
        if info.color:
            assert windll.gdi32.GetObjectW(c_void_p(info.color),c.sizeof(bitmap),byref(bitmap))
        geometry = [bitmap.w,bitmap.h,info.x,info.y,bitmap.depth]
        if not state or not info.color or bitmap.depth != 32: return geometry, None
        data = c.create_string_buffer(bitmap.stride * bitmap.h)
        assert windll.gdi32.GetBitmapBits(c_void_p(info.color),len(data),data)==len(data)
        # 仅采样独立的光标位图，不截取桌面内容。
        rgb = data.raw
        if mode == 'upload':
            from pathlib import Path
            Path(sys.argv[6] + '-' + state + '.bgra').write_bytes(rgb)
        return geometry, [sum(rgb[offset::4]) for offset in range(3)]
    finally:
        for handle in (info.color,info.mask):
            if handle: windll.gdi32.DeleteObject(c_void_p(handle))
original = wintypes.POINT(); u.GetCursorPos(byref(original))
x, y = map(int, sys.argv[1:3])
mode = sys.argv[3]
edge_pid = int(sys.argv[4])
app_pid = int(sys.argv[5])
edge = None
ball = None
main_hwnd = None
@WINFUNCTYPE(wintypes.BOOL, wintypes.HWND, wintypes.LPARAM)
def find(hwnd, _):
    global edge, ball, main_hwnd
    owner = wintypes.DWORD()
    u.GetWindowThreadProcessId(hwnd, byref(owner))
    title = create_unicode_buffer(256)
    u.GetWindowTextW(hwnd, title, len(title))
    if owner.value == edge_pid and u.IsWindowVisible(hwnd) and title.value.startswith('Arclet native drag upload test'):
        edge = hwnd
    if owner.value == app_pid and title.value.endswith('\u60ac\u6d6e\u7403'):
        ball = hwnd
    if owner.value == app_pid and title.value == 'NAS诊断助手' and u.IsWindowVisible(hwnd):
        main_hwnd = hwnd
    return True
for _ in range(100):
    u.EnumWindows(find, 0)
    if edge: break
    time.sleep(.1)
assert edge, 'Edge test window is missing'
assert main_hwnd, 'Main test window is missing'
assert u.SetWindowPos(main_hwnd, c_void_p(-1), 0,0,0,0,0x13)
if u.IsZoomed(edge) or u.IsIconic(edge): u.ShowWindow(edge, 9)
u.keybd_event(18, 0, 0, 0)
u.SetForegroundWindow(edge)
u.keybd_event(18, 0, 2, 0)
time.sleep(.15)
if u.GetForegroundWindow() == edge:
    u.keybd_event(27, 0, 0, 0)
    u.keybd_event(27, 0, 2, 0)
assert u.SetWindowPos(edge, c_void_p(-1), min(u.GetSystemMetrics(0) - 420, x + 680), 120, 410, 450, 0x10), 'Could not place Edge test window'
time.sleep(.35)
rect = wintypes.RECT()
assert u.GetWindowRect(edge, byref(rect)), 'Could not read Edge bounds'
destination = ((rect.left + rect.right) // 2, (rect.top + rect.bottom) // 2)
u.WindowFromPoint.argtypes = [wintypes.POINT]
u.WindowFromPoint.restype = wintypes.HWND
u.GetAncestor.restype = wintypes.HWND
for point in [destination, (rect.left + 55, rect.bottom - 55), (rect.right - 55, rect.bottom - 55), (rect.left + 55, rect.top + 130)]:
    hit = u.WindowFromPoint(wintypes.POINT(*point))
    if hit and u.GetAncestor(hit, 2) == edge:
        destination = point
        break
else:
    raise AssertionError('Edge test window is covered')
assert u.GetAncestor(u.WindowFromPoint(wintypes.POINT(x,y)),2) == main_hwnd, ('Arclet row is covered',x,y)
u.SetCursorPos(x, y)
time.sleep(.08)
rest, _ = cursor()
u.mouse_event(2, 0, 0, 0, 0)
try:
    time.sleep(.12)
    held, _ = cursor()
    u.SetCursorPos(x + 24, y + 2)
    time.sleep(.35)
    blocked, blocked_color = cursor('blocked')
    if mode == 'return': destination = (x, y)
    if mode == 'ball':
        assert ball, 'Arclet floating ball window is missing'
        # 主窗前台时默认隐藏悬浮球；仅在测试中把隔离实例的原生接收窗显示出来。
        assert u.SetWindowPos(ball, c_void_p(-1), x + 270, y + 110, 0, 0, 0x51)
        bounds = wintypes.RECT()
        assert u.GetWindowRect(ball, byref(bounds))
        destination = ((bounds.left + bounds.right) // 2, (bounds.top + bounds.bottom) // 2)
        assert u.GetAncestor(u.WindowFromPoint(wintypes.POINT(*destination)), 2) == ball
    for step in range(1, 9):
        u.SetCursorPos(x + 24 + (destination[0] - x - 24) * step // 8,
                       y + 2 + (destination[1] - y - 2) * step // 8)
        time.sleep(.045)
    # Edge 的渲染进程异步处理 dragover；在接收区内继续移动，让 OLE 取得最终效果。
    if mode in ('escape', 'upload'):
        for offset in (-8, -6, -4, -2, 0):
            u.SetCursorPos(destination[0] + offset, destination[1])
            time.sleep(.08)
    over, over_color = cursor('over')
    if mode == 'escape':
        u.keybd_event(27, 0, 0, 0)
        time.sleep(.08)
        u.keybd_event(27, 0, 2, 0)
    time.sleep(.25)
finally:
    u.mouse_event(4, 0, 0, 0, 0)
    time.sleep(.12)
    u.SetCursorPos(original.x,original.y)
print(json.dumps(dict(rest=rest,held=held,blocked=blocked,over=over,blockedColor=blocked_color,overColor=over_color)))
`, String(x), String(y), mode, String(edge.pid), String(child.pid), join(output, `cursor-${id}`)], { timeout: 15000 });
      const sample = JSON.parse(stdout);
      if (sample.blocked[2] === 0) {
        sample.debug = await main.evaluate(`({events:window.nativeDragEvents.slice(-20),focus:document.hasFocus(),row:{...document.getElementById(${JSON.stringify('task-' + id)})?.dataset},toast:$('#feedback-text').textContent})`);
      }
      await writeFile(join(output, `cursor-${id}-${mode}.json`), JSON.stringify(sample));
      assert.deepEqual(sample.held, sample.rest, '悬停和未移动按下使用同一光标');
      assert.notDeepEqual(sample.blocked,sample.rest, '开始拖出后才切换手形');
      assert.equal(sample.blocked[4],32,'原生拖放须使用彩色光标');
      if (mode === 'return' || mode === 'ball') assert.deepEqual(sample.overColor,sample.blockedColor,'回拖应保持禁放标记');
      if (mode === 'upload') {
        assert.deepEqual(sample.over,sample.blocked,'禁放和可投放光标的尺寸与热点一致');
        assert.notDeepEqual(sample.overColor,sample.blockedColor,`允许投放后应去掉禁放标记：${browserEvents.join(' ')}`);
        const kind = await main.evaluate(`document.getElementById(${JSON.stringify('task-' + id)}).dataset.fileDrag`);
        if (icons.has(kind)) assert.deepEqual(sample.overColor,icons.get(kind));
        icons.set(kind,sample.overColor);
      }
    };
    await drag('return');
    await delay(250);
    assert.equal((await main.evaluate(command('snapshot'))).tasks.length, 1);
    assert.equal(await main.evaluate("$('.drop-overlay').hidden"), true);
    const ball = await connect('ball');
    try {
      await ball.evaluate(`(async () => {
        window.nativeDropCount = 0;
        await __TAURI__.event.listen('ball-file-drop', ({ payload }) => {
          if (payload.type === 'enter' || payload.type === 'drop') window.nativeDropCount++;
        });
      })()`);
      await drag('ball');
      await delay(250);
      assert.equal(await ball.evaluate('window.nativeDropCount'), 0, '悬浮球不应转发本应用拖出的文件');
      assert.equal((await main.evaluate(command('snapshot'))).tasks.length, 1);
    } finally {
      ball.ws.close();
    }
    await drag('escape');
    await delay(250);
    assert.equal(uploads.length, 0, 'Esc 不应交给网页文件');
    const verifyUpload = async (index, file) => {
      await drag('upload');
      for (let wait = 0; wait < 50 && uploads.length <= index; wait++) await delay(100);
      if (uploads.length !== index + 1) {
        const details = await main.evaluate(`({ events: window.nativeDragEvents, toast: document.querySelector('.toast-message')?.textContent, pending: fileDragInFlight })`);
        await writeFile(join(output, 'drag-failure.json'), JSON.stringify({ ...details, browserEvents }, null, 2));
        assert.equal(uploads.length, index + 1, `Windows 原生拖放应让 Edge 实际上传：${details.toast} ${browserEvents.join(' ')}`);
      }
      assert.equal(uploads[index].name, basename(file));
      assert.equal(uploads[index].count, '1');
      assert.deepEqual(uploads[index].bytes, await readFile(file));
    };
    await verifyUpload(0, source);
    await verifyUpload(1, source);
    const archiveRoot = join(output, 'archive');
    await mkdir(archiveRoot);
    await main.evaluate(command('config', { config: { archive_dir: archiveRoot } }));
    const archive = await main.evaluate(command('file_preview', { kind: 'archive', task_ids: [id] }));
    const outcome = await main.evaluate(command('file_confirm', { kind: 'archive', id: archive.id }));
    assert.equal(outcome.completed, 1);
    const archived = await waitSnapshot(main, s => s.tasks.some(t => t.id === id && t.source !== source));
    const archivedPath = archived.tasks.find(t => t.id === id).source;
    await assert.rejects(readFile(source), { code: 'ENOENT' });
    const [newest] = await main.evaluate(command('enqueue', { paths: [good] }));
    await waitTasks(main, 2);
    await main.evaluate(`(async () => {
      const selector = ${JSON.stringify(`[data-id="${newest}"] .history-toggle`)};
      const until = performance.now() + 3000;
      while (!document.querySelector(selector) && performance.now() < until) await new Promise(r => setTimeout(r, 30));
      document.querySelector(selector).click();
    })()`);
    await verifyUpload(2, archivedPath);
    id = 'document-synthetic-runtime';
    await drag('return');
    await drag('escape');
    await delay(250);
    assert.equal(uploads.length, 3, '文档拖回本应用或 Esc 不应上传');
    await verifyUpload(3, documentPath);
    assert.deepEqual([...icons.keys()], ['firmware','txt']);
    assert.notDeepEqual(icons.get('firmware'), icons.get('txt'), '文档和固件拖出时应使用不同的类型图标');
  } finally {
    edge.kill();
    server.close();
  }
  results.push('真实 Windows 鼠标：拖回主窗或悬浮球不入队，Esc 不上传，Edge 连续两次完整上传中文空格文件名原包，并从历史子行上传单个已归档文件');
  results.push('真实 Windows 鼠标：独立刷机链接 TXT 拖入本机上传页，收到字节与合成正文完全一致');
  results.push('实测系统光标：悬停按下相同、开始拖动才显示手形、禁放标记切换、归档后类型一致且 TXT 图标不同');
  return main;
}

if (process.env.NASDIAG_NATIVE_FILE_DRAG_TEST === '1') {
  try {
    launch();
    let main = await connect();
    main = await verifyNativeFileDrag(main);
    await close(main);
    assert.equal(failures.length, 0, JSON.stringify(failures));
    await writeFile(join(output, 'results.json'), JSON.stringify({ executable, results }, null, 2));
    console.log(JSON.stringify({ output, passed: results }, null, 2));
  } catch (error) {
    if (child?.pid && child.exitCode === null) child.kill();
    throw error;
  }
} else try {
  launch(); const main = await connect();
  const startupPlacement = await verifyWindowCenter(main, '主窗口首次启动');
  results.push('真实主窗口冷启动在当前显示器工作区居中');
  await verifyHistoryStartup(main);
  if (process.env.NASDIAG_NATIVE_CLOUD_DRAG_TEST === '1') {
    const drag = await titlebarDrag(main);
    await drag('.title-actions', 1, '设置与最小化按钮之间的空白处');
    await drag('.titlebar', -1, '主窗口标题栏中部');
  }
  await main.evaluate(command('config', { config: { open_mode: 'none' } }));
  assert.deepEqual(await main.evaluate(`[...document.querySelectorAll('.commands button')].map(control => control.id)`),
    ['cloud', 'selection', 'analyze', 'analyze-photos']);
  assert.equal(await main.evaluate("document.querySelector('#empty #pick-input').getAttribute('aria-label')"), '选择日志包或文件夹');
  assert.deepEqual(await main.evaluate(`(() => {
    const original = choose, calls = [];
    try {
      choose = (...args) => calls.push(args);
      $('#empty').click();
      $('#empty img').click();
      $('#pick-input').click();
      return calls;
    } finally { choose = original; }
  })()`), [['mixed', true]]);
  await main.send('Input.dispatchMouseEvent', { type:'mouseMoved', x:5, y:50 });
  assert.equal(await main.evaluate(`(() => {
    const analyze = $('#analyze');
    const style = getComputedStyle(analyze);
    return [...document.querySelectorAll('.commands > button')].every(button =>
      button.offsetWidth === analyze.offsetWidth && button.offsetHeight === analyze.offsetHeight &&
      getComputedStyle(button).color === style.color && getComputedStyle(button).backgroundColor === style.backgroundColor)
      && style.backgroundColor === 'rgba(0, 0, 0, 0)' && analyze.getAttribute('aria-label') === '分析日志包或文件夹';
  })()`), true);
  assert.ok(await main.evaluate(`(() => {
    $('#analyze-photos').click();
    const picker = $('#photos-picker');
    const opened = picker.open && !!document.getElementById(picker.getAttribute('aria-labelledby'));
    picker.querySelector('.scan-footer button').click();
    return opened && !picker.open;
  })()`));
  const mainInsets = () => main.evaluate(`(() => {
    const workspace = document.querySelector('.workspace');
    const title = document.querySelector('.titlebar').getBoundingClientRect();
    const toolbar = document.querySelector('.toolbar').getBoundingClientRect();
    const area = document.querySelector('.task-area').getBoundingClientRect();
    return [area.left, innerWidth - area.right,
      parseFloat(getComputedStyle(workspace).paddingBottom),
      toolbar.top - title.bottom, area.top - toolbar.bottom].map(Math.round);
  })()`);
  assert.deepEqual(await mainInsets(), [8, 8, 5, 0, 0]);
  const versionVisible = "(async () => { const version = document.querySelector('#main-version'); " +
    "return version.textContent === 'v' + (await window.__TAURI__.core.invoke('desktop_build_info')).version " +
    "&& version.getBoundingClientRect().right <= document.querySelector('.title-actions').getBoundingClientRect().left; })()";
  for (let i = 0; i < 60 && !await main.evaluate(versionVisible); i++) await delay(50);
  assert.equal(await main.evaluate(versionVisible), true);
  await main.evaluate("document.querySelector('#empty img').decode()");
  assert.ok(await main.evaluate("$('#empty img').src.endsWith('/idle.webp') && !$('#empty img').draggable"));
  await main.screenshot('01-empty.png');
  results.push('主窗空态显示静态悬浮球');
  const drag = (event, paths = []) => main.evaluate(`window.__TAURI__.event.emit(
    'main-file-drop', ${JSON.stringify({ type: event, paths })}
  )`);
  const dropHidden = "document.querySelector('.drop-overlay').hidden";
  await drag('enter', [bad, good]);
  assert.equal(await main.evaluate(dropHidden), false);
  await main.screenshot('36-drop-hint.png');
  await drag('leave');
  assert.equal(await main.evaluate(dropHidden), true);
  assert.equal((await main.evaluate(command('snapshot'))).tasks.length, 0);
  await drag('enter', [bad, good]);
  await drag('drop', [bad, good]);
  const snapshot = await waitTasks(main, 2);
  const ids = snapshot.tasks.map(task => task.id);
  assert.equal(await main.evaluate(dropHidden), true);
  assert.equal(await main.evaluate("Boolean(document.querySelector('dialog[open]'))"), false);
  results.push('模拟 Windows 拖入事件，真实 WebView 验证提示、取消和直接整批入队');
  assert.equal(snapshot.tasks[0].state, 'failed'); assert.equal(snapshot.tasks[1].state, 'succeeded');
  const taskRows = "[...document.querySelectorAll('.task')].map(row => row.dataset.id)";
  for (const [order, expected] of [['oldest', ids], ['newest', [...ids].reverse()]]) {
    await main.evaluate(command('config', { config: { task_order: order } }));
    for (let i = 0; i < 30 && JSON.stringify(await main.evaluate(taskRows)) !== JSON.stringify(expected); i++) await delay(50);
    assert.deepEqual(await main.evaluate(taskRows), expected, order);
  }
  assert.deepEqual(await main.evaluate(`(() => {
    const common = {serial:'同设备', log_type:'固件', customer:'同客户'};
    return [
      taskGroup({...common,id:'failed',state:'failed'}) === taskGroup({...common,id:'done',state:'succeeded'}),
      taskPinned({state:'failed',waiting_retry:true}),
    ];
  })()`), [true, true]);
  results.push('最终失败随任务时间正反排序，同设备成功与失败共用分组；待重试仍置顶');
  const report = await readFile(snapshot.tasks[1].report, 'utf8');
  assert.ok(report.includes('nasdiag-tauri-report://locate-source/' + ids[1]));
  assert.ok(report.includes('href="https://ug.link/synthetic-uglink" target="_blank" rel="noopener noreferrer"'));
  for (const text of ['id="photos"', 'href="#photos"', '相册备份核对', '查重命中 1 次']) assert.ok(!report.includes(text), '诊断报告出现相册核对内容：' + text);
  const smartPoint = await main.evaluate(`(() => {
    const {x, y, width, height} = list.querySelector('.smart-reminder.media').getBoundingClientRect();
    return {x: x + width / 2, y: y + height / 2};
  })()`);
  const smartColors = `[...list.querySelectorAll('.smart-reminder.media, .smart-reminder.media svg')]
    .map(node => getComputedStyle(node).color)`;
  const danger = await main.evaluate("getComputedStyle(list.querySelector('.state.failed')).color");
  const [red, green, blue] = danger.match(/\d+/g).map(Number);
  assert.ok(red > green && red > blue, '默认主题的故障状态应为红色');
  assert.deepEqual(await main.evaluate(smartColors), [danger, danger]);
  await main.send('Input.dispatchMouseEvent', {type: 'mouseMoved', ...smartPoint});
  assert.equal(await main.evaluate("list.querySelector('.smart-reminder.media').matches(':hover')"), true);
  assert.deepEqual(await main.evaluate(smartColors), [danger, danger]);
  await delay(260);
  const tip = await main.evaluate("list.querySelector('.smart-tip:not([hidden])')?.getBoundingClientRect().toJSON()");
  assert.ok(tip && Math.min(Math.abs(tip.left - smartPoint.x - 10), Math.abs(tip.right - smartPoint.x + 10)) <= 2, 'SMART 预览贴近悬停点');
  await main.screenshot('smart-pointer.png');
  await main.send('Input.dispatchMouseEvent', {type: 'mouseMoved', x: 5, y: 5});
  results.push('SMART 硬盘告警图标和文字在常态、悬停时均显示红色');
  assert.deepEqual(await main.evaluate(`(() => {
    const reminder = list.querySelector('.smart-reminder');
    reminder.focus();
    const detail = list.querySelector('.smart-tip').innerText;
    reminder.blur();
    const counts = ['硬盘异常', 'SMART 5', 'SMART 199', 'SYNTHETIC-DISK-SN', ''].map(query => {
      searchBox.value = query;
      applySearch();
      return visibleTasks.length;
    });
    return [reminder.textContent, detail.includes('393216'), counts];
  })()`), ['硬盘 1', true, [1, 1, 0, 1, 2]]);
  await verifyPhotoAudit(main);
  await copyFile(snapshot.tasks[1].report, join(output, 'synthetic-report.html'));
  assert.ok(report.includes('空指针引用，内存或者程序bug')); assert.ok(report.includes('BUG: kernel NULL pointer dereference'));
  for (const obsolete of ['尚不等同于完整现版', '共用现版内置规则', '迁移首版']) assert.ok(!report.includes(obsolete), `报告不应夹带迁移实现说明：${obsolete}`);
  for (const expected of ['SYNTHETIC-NAS-SN', 'TEST-FIRMWARE', '393216', '<strong>外部存储</strong>', 'id="memory-table"', '>已列入</td>', 'id="boot-records"', '1.2.3.0045', 'id="infoTemplateTabs"', 'MCU版本', '前mcu_ver:13後']) assert.ok(report.includes(expected), `真实报告缺少 ${expected}`);
  results.push('真实结构化报告：设备、SMART、内存、开关机、应用、工单模板及中文紧邻版本号规则');
  results.push('真实 Tauri IPC → Rust 解包/规则扫描/失败继续/离线报告');
  await delay(300);
  const geometry = await main.evaluate(`(() => { const rows = [...document.querySelectorAll('.task')]; return { count: rows.length, heights: rows.map(r=>r.getBoundingClientRect().height), overflow: document.documentElement.scrollWidth > innerWidth, buttons: [...document.querySelectorAll('.task-actions')].map(r=>r.getBoundingClientRect().right), toolbar: document.querySelector('.commands').getBoundingClientRect().right }; })()`);
  assert.equal(geometry.count, 2); assert.ok(geometry.heights.every(height => height >= 42 && height <= 43), JSON.stringify(geometry)); assert.equal(geometry.overflow, false); assert.ok(geometry.buttons.every(x => Math.abs(x - geometry.toolbar) < 1));
  await main.screenshot('02-real-results.png'); results.push('真实主窗口：42–43 逻辑像素紧凑列表、按钮右对齐、无横向溢出');
  await main.evaluate("searchBox.focus(); searchBox.value = 'diag'; applySearch(); searchBox.select()");
  await main.screenshot('65-search-focused.png');
  await main.send('Emulation.setEmulatedMedia', { features: [{name:'forced-colors',value:'active'}] });
  assert.equal(await main.evaluate("matchMedia('(forced-colors: active)').matches && getComputedStyle($('.task-search')).outlineStyle === 'solid'"), true);
  await main.send('Emulation.setEmulatedMedia', { features: [] });
  await main.evaluate('clearSearch()');
  const controls = await main.evaluate(`(async () => {
    const normal = getComputedStyle($('.task-search')).backgroundColor;
    searchBox.focus(); searchBox.value = 'diag'; applySearch(); searchBox.select();
    const style = getComputedStyle($('.task-search'));
    const accent = getComputedStyle($('#clear-device-filter')).color;
    const neutral = style.boxShadow === 'none' && style.backgroundColor === normal && style.borderColor !== accent
      && getComputedStyle(searchBox).outlineStyle === 'none' && getComputedStyle(searchBox, '::selection').backgroundColor !== accent;
    const esc = () => searchBox.dispatchEvent(new KeyboardEvent('keydown',{key:'Escape',cancelable:true,bubbles:true}));
    feedback('提示'); esc();
    const layered = searchBox.value === 'diag' && !$('#feedback').matches(':popover-open');
    esc();
    const clean = !searchBox.value;
    const file = document.getElementById('task-' + ${JSON.stringify(ids[1])});
    const down = node => node.dispatchEvent(new PointerEvent('pointerdown',{bubbles:true, pointerType:'mouse',button:0,buttons:1,clientX:5,clientY:5}));
    down(file.querySelector('.task-name'));
    const armed = fileDragGesture?.row === file && getComputedStyle(file).cursor === 'default' && !fileDragInFlight;
    window.dispatchEvent(new PointerEvent('pointermove',{pointerType:'mouse',buttons:1,clientX:8,clientY:6}));
    const smallMove = Boolean(fileDragGesture) && !fileDragInFlight;
    window.dispatchEvent(new PointerEvent('pointerup'));
    down(file.querySelector('button'));
    const protectedAction = !fileDragGesture;
    $('#selection').click();
    const batch = document.getElementById(file.id);
    const name = batch.querySelector('.task-name');
    down(name); name.click();
    const multi = !fileDragGesture && selected.size === 1 && batch.querySelector('.task-check').checked && getComputedStyle(name).cursor === 'default';
    batch.focus();
    batch.dispatchEvent(new KeyboardEvent('keydown',{key:' ',bubbles:true,cancelable:true}));
    const keyboard = !selected.size && !batch.querySelector('.task-check').checked;
    $('#selection').click();
    const cases = [['固件','firmware'],['Windows','windows'],['macOS','macos'],['Linux','linux'],['安卓','android'],['iOS','ios'],['鸿蒙','harmony'],['安卓／鸿蒙','mobile'],['播放器','player'],['Web','web'],['','archive']];
    cases.push(['', 'folder', {directory:true}], ['', 'txt', {kind:'flashing_link'}]);
    const kinds = await Promise.all(cases.map(async ([log_type, expected, extra]) => {
      const task = {id:'icon-test',time:0,log_type,source:'example.zip',state:'succeeded',signature:{size:5},...extra};
      const {row} = createTaskRow(task, {key: ''}, null);
      const img = row.querySelector('img'); await img.decode();
      return row.dataset.fileDrag === (task.directory ? undefined : expected)
        && img.src.endsWith('/'+expected+'.png') && img.naturalWidth === img.naturalHeight && img.naturalWidth >= 64;
    }));
    const blocked = [{directory:true},{state:'deferred'},{source_incomplete:true},{cloudId:'loading',dragReady:false}]
      .every(fields => !canStartDrag({signature:{size:5},...fields}));
    // 恢复到列表容器，避免上一项的焦点或提示遮住后续行内操作。
    $('#drop-area').focus({preventScroll:true});
    return {neutral,layered,clean,armed,smallMove,protectedAction,multi,keyboard,blocked,icons:kinds.every(Boolean)};
  })()`);
  assert.ok(Object.values(controls).every(Boolean),JSON.stringify(controls));
  results.push('搜索聚焦和选字无强调色，Esc 先关闭提示；类型图标一致，轻微移动、按钮、多选和不可拖行不启动拖放');
  await main.send('Input.dispatchMouseEvent', { type:'mouseMoved', x:5, y:50 });
  const taskScrollbar = `(() => {
    const area = document.querySelector('#task-list');
    const bar = getComputedStyle(area, '::-webkit-scrollbar');
    const thumb = getComputedStyle(area, '::-webkit-scrollbar-thumb');
    return [area.offsetWidth - area.clientWidth, parseFloat(bar.width) - 2 * parseFloat(thumb.borderLeftWidth),
      getComputedStyle(area, '::-webkit-scrollbar-button').display];
  })()`;
  await main.evaluate(`(() => {
    const area = document.querySelector('#task-list');
    const row = area.querySelector('.task');
    for (let i = 0; i < 12; i++) {
      const sample = row.cloneNode(true);
      sample.dataset.scrollbarSample = '';
      area.append(sample);
    }
  })()`);
  assert.deepEqual(await main.evaluate(taskScrollbar), [12, 2, 'none']);
  await main.screenshot('60-main-scrollbar.png');
  const taskScrollbarPoint = await main.evaluate(`(() => {
    const area = document.querySelector('#task-list').getBoundingClientRect();
    return { x: area.right - 6, y: area.top + 24 };
  })()`);
  await main.send('Input.dispatchMouseEvent', { type: 'mouseMoved', ...taskScrollbarPoint });
  await main.evaluate('new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(() => resolve(true))))');
  // CSSOM 只能读到基本伪元素样式，悬停宽度以两张 WebView 截图核对。
  assert.equal((await main.evaluate(taskScrollbar))[0], 12);
  await main.screenshot('61-main-scrollbar-hover.png');
  await main.send('Input.dispatchMouseEvent', { type: 'mouseMoved', x: 5, y: 5 });
  await main.evaluate("document.querySelectorAll('[data-scrollbar-sample]').forEach(row => row.remove())");
  results.push('真实主窗口与设置共用滚动滑块样式，主列表静止 2 像素、悬停 8 像素，滑槽宽度保持 12 像素');
  const overlay = await main.evaluate(`(() => {
    const row = document.querySelector('[data-id="${ids[1]}"]');
    const text = row.querySelector('.task-text');
    const name = row.querySelector('.task-name');
    const actions = row.querySelector('.task-actions');
    const bounds = () => [row.offsetHeight, text.offsetWidth, name.offsetWidth,
      ...[...row.querySelector('.task-meta').children].map(node => [node.offsetLeft, node.offsetWidth])];
    const before = bounds();
    row.dispatchEvent(new PointerEvent('pointerenter'));
    return {
      before, during: bounds(), position: getComputedStyle(actions).position,
      background: [getComputedStyle(actions).backgroundColor, getComputedStyle(actions).backgroundImage],
      faded: getComputedStyle(name).maskImage !== 'none',
      firstLineOnly: [...actions.children].every(button => {
        const box = button.getBoundingClientRect();
        return box.width >= 32 && box.height >= 20 && box.bottom <= row.querySelector('.task-meta').getBoundingClientRect().top;
      }),
      overflow: getComputedStyle(name).textOverflow,
      buttons: [...actions.querySelectorAll('button')].map(button => button.dataset.action),
      timing: row.querySelector('.task-duration').textContent,
      time: row.querySelector('.task-time').textContent,
      timingHint: row.querySelector('.task-duration').dataset.hint,
      formats: [[55, false], [12340, false], [60500, false], [3661000, false], [900, true], [2810, true]]
        .map(([ms, running]) => formatDuration(ms, running)),
    };
  })()`);
  assert.deepEqual(overlay.before, overlay.during);
  assert.equal(overlay.position, 'absolute');
  assert.deepEqual(overlay.background, ['rgba(0, 0, 0, 0)', 'none']);
  assert.ok(overlay.faded);
  assert.ok(overlay.firstLineOnly && overlay.overflow === 'ellipsis', JSON.stringify(overlay));
  assert.deepEqual(overlay.buttons, ['report', 'locate', 'more']);
  assert.match(overlay.time, /^· [0-9]{2}:[0-9]{2}$/);
  assert.match(overlay.timingHint, /实际处理耗时：\d+\.\d{3} 秒\n处理次数：\d+/);
  assert.match(overlay.timing, /^· <?\d+(\.\d)? 秒$/);
  assert.deepEqual(overlay.formats, ['<0.1 秒', '12.3 秒', '1分00秒', '1小时01分01秒', '已用 <1 秒', '已用 2 秒']);
  await delay(130);
  await main.screenshot('30-task-actions.png');
  await main.evaluate(`document.querySelector('[data-id="${ids[1]}"] [data-action=more]').click()`);
  const menuOption = label => `[...document.querySelectorAll('#task-menu button')].find(button=>button.textContent.replace(/…$/, '') === '${label}' || button.textContent.startsWith('${label}（'))`;
  const waitDeleteMenu = async () => {
    for (let i = 0; i < 120 && !await main.evaluate(`Boolean(${menuOption('删除文件')})`); i++) await delay(50);
    assert.equal(await main.evaluate(`Boolean(${menuOption('删除文件')})`), true);
  };
  await waitDeleteMenu();
  const popup = await connect('task-menu');
  async function waitPopup() {
    const id = await main.evaluate('taskPopup?.id');
    assert.ok(id);
    for (let i = 0; i < 100; i++) {
      if (await popup.evaluate(`current?.id === ${id} && document.hasFocus() && Boolean(${menuOption('删除文件')})`)) return;
      await delay(50);
    }
    throw new Error('任务弹窗未显示或删除选项未就绪');
  }
  async function closePopup() {
    await popup.evaluate("document.activeElement.dispatchEvent(new KeyboardEvent('keydown', { key:'Escape', bubbles:true }))");
    for (let i = 0; i < 100; i++) {
      if (await main.evaluate('taskMenu.hidden && document.hasFocus()')) return;
      await delay(30);
    }
    throw new Error('关闭弹窗后主窗口未恢复焦点');
  }
  async function checkAnchor() {
    await waitPopup();
    const button = await main.evaluate(`(async () => {
      const pos = await currentWindow.innerPosition();
      const rect = restoreMenuFocus.getBoundingClientRect();
      return [pos.x + rect.right * devicePixelRatio, pos.y + (rect.bottom + 4) * devicePixelRatio, pos.y + innerHeight * devicePixelRatio];
    })()`);
    const menu = await popup.evaluate(`(async () => {
      const pos = await window.__TAURI__.window.getCurrentWindow().innerPosition();
      const rect = taskMenu.firstElementChild.getBoundingClientRect();
      return [pos.x + rect.right * devicePixelRatio, pos.y + rect.top * devicePixelRatio, pos.y + rect.bottom * devicePixelRatio];
    })()`);
    assert.ok(Math.abs(menu[0] - button[0]) <= 2 && Math.abs(menu[1] - button[1]) <= 2 && menu[2] > button[2], JSON.stringify({button, menu}));
  }
  await checkAnchor();
  const menuGeometry = await popup.evaluate(`(() => {
    const panel = document.querySelector('#task-menu > .task-menu-panel');
    const bounds = panel.getBoundingClientRect();
    const menuLabels = [...panel.querySelectorAll('button')].map(item => item.querySelector('.task-menu-label').textContent);
    const operations = [...panel.querySelectorAll('button')].find(item => item.querySelector('.task-menu-label').textContent === '复制');
    operations.focus();
    operations.dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowRight', bubbles: true }));
    const submenu = document.querySelector('.task-submenu:not([hidden])');
    return { menuLabels, submenu: !!submenu, width: bounds.width, menuRight: bounds.right,
      submenuLeft: submenu?.getBoundingClientRect().left, submenuRight: submenu?.getBoundingClientRect().right,
      viewport: innerWidth, submenuFocus: submenu?.contains(document.activeElement) };
  })()`);
  assert.ok(menuGeometry.submenu && menuGeometry.submenuFocus);
  assert.ok(menuGeometry.width < 174, JSON.stringify(menuGeometry));
  assert.ok(Math.abs(menuGeometry.submenuLeft - menuGeometry.menuRight) < 2 && menuGeometry.submenuRight <= menuGeometry.viewport, JSON.stringify(menuGeometry));
  assert.deepEqual(menuGeometry.menuLabels, ['打开报告', '打开解压目录', '相册备份核对', '定位日志包', '重新分析', '相关日志', '复制', '归档原包…', '从列表移除', '删除文件']);
  await popup.screenshot('31-task-menu.png');
  await popup.evaluate("document.activeElement.dispatchEvent(new KeyboardEvent('keydown', { key:'Escape', bubbles:true }))");
  await closePopup();
  assert.equal(await main.evaluate(`(() => {
    const row = document.querySelector('[data-id="${ids[1]}"]');
    const more = row.querySelector('[data-action=more]');
    const restored = document.activeElement === more;
    row.dispatchEvent(new PointerEvent('pointerleave'));
    const other = document.querySelector('[data-id="${ids[0]}"]');
    other.dispatchEvent(new PointerEvent('pointerenter'));
    const switched = getComputedStyle(row.querySelector('.task-actions')).visibility === 'hidden' && other.classList.contains('task-actions-visible');
    other.dispatchEvent(new PointerEvent('pointerleave'));
    const cleared = !list.querySelector('.task-actions-visible');
    row.dispatchEvent(new PointerEvent('pointerenter'));
    more.querySelector('svg').dispatchEvent(new MouseEvent('contextmenu', {bubbles:true, button:2, clientX:5, clientY:5}));
    return restored && switched && cleared;
  })()`), true);
  await checkAnchor();
  // 拦截系统剪贴板写入，同时检查跨窗口操作时主 WebView 已拿回焦点。
  await main.evaluate(`Object.defineProperty(navigator.clipboard, 'write', { configurable:true, value: async ([item]) => {
    const focused = document.hasFocus();
    window.menuCopy = [focused, await (await item.getType('text/plain')).text()];
  }}) && true`);
  try {
    await popup.evaluate(`${menuOption('复制')}.click(); ${menuOption('复制源路径')}.click()`);
    for (let i = 0; i < 100 && !await main.evaluate('!!window.menuCopy'); i++) await delay(40);
    assert.deepEqual(await main.evaluate('window.menuCopy'), [true, good]);
  } finally {
    await main.evaluate('delete navigator.clipboard.write; delete window.menuCopy');
  }
  results.push('更多左右键均从按钮下方跨主窗口展开，切换行及移出列表后旧行操作按钮立即隐藏');
  assert.deepEqual(await main.evaluate(`(() => {
    const row = document.querySelector('[data-id="${ids[1]}"]');
    const base = tasks.get(row.dataset.id);
    return ['Windows', 'macOS', 'Linux', 'PC', ''].map(log_type => {
      showTaskMenu({ ...base, log_type, source: 'test.zip' }, row, { type: 'test' });
      const labels = [...taskMenu.querySelectorAll('.task-menu-panel:first-child .task-menu-label')];
      const count = labels.filter(item => item.textContent.startsWith('解密 ')).length;
      closeTaskMenu(false);
      return count;
    });
  })()`), [0, 0, 0, 0, 2]);
  const points = await main.evaluate('[[12,12], [innerWidth/2,30], [innerWidth-12,12], [12,innerHeight-12], [innerWidth-12,innerHeight-12]]');
  for (const [x, y] of points) {
    await main.evaluate(`document.querySelector('[data-id="${ids[1]}"]').dispatchEvent(new MouseEvent('contextmenu', {bubbles:true, button:2, clientX:${x}, clientY:${y}}))`);
    await waitPopup();
    assert.equal(await popup.evaluate(`(() => {
      const bounds = taskMenu.firstElementChild.getBoundingClientRect();
      const {left, top, pointer} = current.anchor;
      const near = (a,b) => Math.abs(a-b) < 2;
      return pointer && (near(bounds.left,left) || near(bounds.right,left)) && (near(bounds.top,top) || near(bounds.bottom,top))
        && bounds.left >= 0 && bounds.top >= 0 && bounds.right <= innerWidth && bounds.bottom <= innerHeight;
    })()`), true);
    await closePopup();
  }
  results.push('任务行右键菜单在异步核验后仍贴合光标');
  const physicalMainSize = () => main.evaluate('window.__TAURI__.window.getCurrentWindow().innerSize()');
  const initialMainSize = await physicalMainSize();
  const noRightClipping = `(async () => {
    const size = await window.__TAURI__.window.getCurrentWindow().innerSize();
    const clipped = [...document.querySelectorAll('#close, #analyze, .task-actions')].some(control =>
      control.getBoundingClientRect().right * devicePixelRatio > size.width + 1);
    return !clipped && document.documentElement.scrollWidth <= innerWidth;
  })()`;
  assert.equal(await main.evaluate(noRightClipping), true);
  await main.evaluate("window.__TAURI__.window.getCurrentWindow().setSize(new window.__TAURI__.window.LogicalSize(520,350))");
  for (let i = 0; i < 60 && (await physicalMainSize()).width >= initialMainSize.width; i++) await delay(50);
  assert.ok((await physicalMainSize()).width < initialMainSize.width);
  await delay(200);
  assert.deepEqual(await mainInsets(), [8, 8, 5, 0, 0]);
  assert.equal(await main.evaluate(versionVisible), true);
  assert.equal(await main.evaluate(noRightClipping), true);
  await main.screenshot('50-main-minimum.png');
  await main.evaluate(`document.querySelector('[data-id="${ids[1]}"]').dispatchEvent(
    new MouseEvent('contextmenu', { bubbles: true, clientX: innerWidth - 20, clientY: 140 }))`);
  await waitDeleteMenu();
  await waitPopup();
  // 在弹窗工作区右缘验证左翻，不依赖测试机的屏幕分辨率。
  await popup.evaluate("current.anchor.left = innerWidth - 10; positionMenu()");
  const deleteGroup = menuOption('删除文件');
  const hoverPoint = await popup.evaluate(`(() => {
    const bounds = ${deleteGroup}.getBoundingClientRect();
    return { x: bounds.left + bounds.width / 2, y: bounds.top + bounds.height / 2 };
  })()`);
  await popup.send('Input.dispatchMouseEvent', { type: 'mouseMoved', x: 5, y: 50 });
  await popup.send('Input.dispatchMouseEvent', { type: 'mouseMoved', ...hoverPoint });
  const leftMenu = await popup.evaluate(`(() => {
    const menu = document.querySelector('#task-menu');
    const parent = menu.firstElementChild;
    const submenu = menu.querySelector('.task-submenu:not([hidden])');
    if (!submenu) return null;
    const bounds = submenu.getBoundingClientRect();
    return { parentVisible: !parent.hidden, focusStayed: parent.contains(document.activeElement),
      position: bounds.left >= 4 && Math.abs(bounds.right - parent.getBoundingClientRect().left) < 1,
      option: { x: bounds.right - 10, y: Math.min(${hoverPoint.y}, bounds.bottom - 5) } };
  })()`);
  assert.ok(leftMenu?.parentVisible && leftMenu.focusStayed && leftMenu.position, JSON.stringify(leftMenu));
  await popup.send('Input.dispatchMouseEvent', { type: 'mouseMoved', ...leftMenu.option });
  assert.equal(await popup.evaluate("Boolean(document.querySelector('.task-submenu:not([hidden]):hover'))"), true);
  await popup.screenshot('32-task-menu-left.png');
  assert.deepEqual(await popup.evaluate(`(() => {
    const menu = document.querySelector('#task-menu');
    const group = ${deleteGroup};
    group.focus();
    group.dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowRight', bubbles: true }));
    const focused = menu.querySelector('.task-submenu:not([hidden])').contains(document.activeElement);
    document.activeElement.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }));
    const restored = document.activeElement === group && !menu.querySelector('.task-submenu:not([hidden])');
    return { focused, restored };
  })()`), { focused: true, restored: true });
  await main.evaluate("document.querySelector('#task-list').dispatchEvent(new PointerEvent('pointerdown', { bubbles: true }))");
  assert.equal(await main.evaluate('taskMenu.hidden'), true);
  await main.evaluate(`window.__TAURI__.window.getCurrentWindow().setSize(
    new window.__TAURI__.window.PhysicalSize(${initialMainSize.width}, ${initialMainSize.height}))`);
  for (let i = 0; i < 60 && (await physicalMainSize()).width !== initialMainSize.width; i++) await delay(50);
  assert.deepEqual(await physicalMainSize(), initialMainSize);
  await delay(200);
  assert.equal(await main.evaluate(noRightClipping), true);
  results.push('真实 Windows 主窗口缩小及恢复，窄窗子菜单悬浮向左展开，键盘焦点恢复');
  await main.evaluate(`(() => {
    const row = document.querySelector('[data-id="${ids[0]}"]');
    row.focus();
    row.dispatchEvent(new KeyboardEvent('keydown', { key: 'F10', shiftKey: true, bubbles: true }));
  })()`);
  await waitPopup();
  const failureMenu = await popup.evaluate(`({
    labels: [...taskMenu.querySelectorAll('.task-menu-label')].map(item => item.textContent),
    focused: taskMenu.contains(document.activeElement)
  })`);
  await closePopup();
  assert.ok(failureMenu.focused && await main.evaluate(`document.activeElement.dataset.id === '${ids[0]}'`));
  assert.ok(!failureMenu.labels.some(label => label.includes('失败原因')));
  assert.equal(await main.evaluate(`document.querySelector('[data-id="${ids[0]}"] .state').textContent`), '失败');
  assert.equal(await main.evaluate(`document.querySelector('[data-id="${ids[0]}"] .task-error').textContent`), '· 日志包损坏');
  assert.match(await main.evaluate(`document.querySelector('[data-id="${ids[0]}"] .task-reason').textContent`), /请重新下载后分析/);
  const reasons = await main.evaluate(`[
    'os error 112', '解密服务请求超时，请稍后重试', '日志平台授权已过期，请重新登录。',
    '系统找不到指定的文件。 (os error 2)', '分析失败：设备型号不匹配，请重新选择。', '日志下载不完整，请重试。'
  ].map(error => inlineFailure({error}))`);
  assert.deepEqual(reasons, ['磁盘空间不足', '解密超时', '登录已过期', '文件不存在', '设备型号不匹配', '日志下载不完整']);
  assert.ok(failureMenu.labels.includes('从列表移除') && !failureMenu.labels.includes('归档原包…'));
  results.push('失败原因直接显示在任务行，右键保留移除和删除');
  await main.evaluate(`(() => {
    const row = document.querySelector('[data-id="${ids[0]}"]');
    row.dispatchEvent(new MouseEvent('contextmenu', { bubbles: true, clientX: 340, clientY: 135 }));
  })()`);
  await waitDeleteMenu();
  await waitPopup();
  await popup.evaluate(`${menuOption('删除文件')}.click()`);
  assert.equal(await popup.evaluate(`Boolean(${menuOption('仅源日志包')})`), true);
  assert.equal(await popup.evaluate(`Boolean(${menuOption('仅解压结果（含报告）')})`), false);
  assert.equal(await popup.evaluate(`Boolean(${menuOption('源日志包和解压结果')})`), false);
  await popup.screenshot('48-task-delete-source-only.png');
  await popup.evaluate(`${menuOption('仅源日志包')}.click()`);
  for (let i = 0; i < 100 && !await main.evaluate("$('#delete-confirm').open"); i++) await delay(40);
  assert.ok(await main.evaluate("$('#delete-confirm').open && document.activeElement.value === 'cancel'"));
  assert.ok((await main.evaluate("$('#delete-confirm details[open]').textContent")).includes(bad));
  for (const type of ['keyDown', 'keyUp']) {
    await main.send('Input.dispatchKeyEvent', {type, key:'Escape', code:'Escape', windowsVirtualKeyCode:27});
  }
  assert.ok(await main.evaluate("!$('#delete-confirm').open"));
  popup.ws.close();
  assert.ok(await readFile(bad));
  results.push('失败任务立即显示可用删除范围，Esc 退出后原包保留');
  await main.evaluate(`(() => {
    document.querySelector('#monitor').click();
    document.querySelector('#completion').click();
    document.querySelector('.task').dispatchEvent(new PointerEvent('pointerdown', { bubbles: true }));
  })()`);
  assert.equal(await main.evaluate("document.querySelector('#monitor-menu').hidden && document.querySelector('#completion-menu').hidden"), true);
  results.push('点击窗口内其他区域关闭监控菜单和完成后子菜单');
  await main.evaluate("document.querySelector('#monitor').click()");
  const mouseTo = async selector => {
    const point = await main.evaluate(`(() => {
      const bounds = document.querySelector('${selector}').getBoundingClientRect();
      return { x: bounds.left + bounds.width / 2, y: bounds.top + bounds.height / 2 };
    })()`);
    await main.send('Input.dispatchMouseEvent', { type: 'mouseMoved', ...point });
    return point;
  };
  const beforeHover = await main.evaluate('document.activeElement.id');
  await mouseTo('#completion');
  assert.equal(await main.evaluate("!$('#completion-menu').hidden && document.activeElement.id === " + JSON.stringify(beforeHover)), true);
  await mouseTo('#completion-menu [data-mode=folder]');
  assert.equal(await main.evaluate("!$('#completion-menu').hidden"), true);
  assert.ok(await main.evaluate("[...document.querySelectorAll('#monitor-menu, #completion-menu')].every(menu => menu.offsetWidth < 185)"));
  await main.screenshot('51-monitor-completion-hover.png');
  await mouseTo('#folders');
  assert.equal(await main.evaluate("$('#completion-menu').hidden && !$('#monitor-menu').hidden"), true);
  await main.evaluate(`(() => {
    const button = document.querySelector('#completion');
    button.focus();
    button.dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowRight', bubbles: true }));
  })()`);
  assert.equal(await main.evaluate("$('#completion-menu').contains(document.activeElement)"), true);
  await main.evaluate("document.activeElement.dispatchEvent(new KeyboardEvent('keydown', {key:'Escape', bubbles:true}))");
  assert.equal(await main.evaluate("$('#completion-menu').hidden && document.activeElement.id === 'completion'"), true);
  await main.evaluate("document.activeElement.dispatchEvent(new KeyboardEvent('keydown', {key:'Escape', bubbles:true}))");
  results.push('真实 WebView 鼠标悬停展开完成后选项，移向子菜单保持展开，移到同级菜单收起，方向键和 Esc 恢复焦点');

  await main.evaluate("document.getElementById('monitor').click(); document.getElementById('folders').click()");
  const settings = await connect('settings');
  const settingsPlacement = await verifyWindowCenter(settings, '首次打开设置窗口');
  assert.equal(await settings.evaluate("document.getElementById('folders').hidden"), false);
  await settings.screenshot('13-directory-entry.png');
  await settings.evaluate("document.querySelector('[data-tab=about]').click()");
  assert.equal(await settings.evaluate("document.querySelectorAll('#about img').length"), 0);
  await settings.screenshot('03-settings.png');
  const project = await settings.evaluate(`(() => {
    const content = document.querySelector('.settings-content');
    const repo = document.querySelector('#project-repo');
    const feedback = document.querySelector('#project-feedback');
    return [repo.textContent, repo.dataset.hint, feedback.textContent, feedback.dataset.hint,
      content.scrollHeight - content.clientHeight];
  })()`);
  assert.deepEqual(project.slice(0, 4), ['nas-fae-tools/arclet', 'https://github.com/nas-fae-tools/arclet', '提交问题与建议', '在 GitHub 上提交问题或功能建议']);
  assert.ok(project[4] <= 2, '关于页溢出 ' + project[4]);
  results.push('关于页项目链接、反馈提示和默认窗口布局');
  await settings.evaluate("$('#edit-update-source').click()");
  await settings.screenshot('settings-stores.png');
  assert.equal(await settings.evaluate(`(async () => {
    const previous = sourceInput.value;
    externalSource.value = 'https://store.invalid/updates?x=1';
    await sourceForm.onsubmit(new Event('submit'));
    if (sourceForm.hidden || !sourceError.textContent.includes('外网地址') || config.tool_store_url !== previous) return false;
    externalSource.value = 'https://store.invalid/updates/';
    await sourceForm.onsubmit(new Event('submit'));
    editSource.click();
    const saved = externalSource.value === 'https://store.invalid/updates' && sourceInput.value === previous;
    externalSource.value = '';
    await sourceForm.onsubmit(new Event('submit'));
    return saved && sourceForm.hidden && config.tool_store_external_url === '';
  })()`), true, '双地址保存、校验、回显和清空');
  results.push('主窗口目录管理入口直接打开对应设置页');
  await settings.evaluate("document.getElementById('view-logs').click()");
  const logs = await connect('logs');
  await verifyDefaultBackground(logs, await main.evaluate(hasMaterial));
  const logsPlacement = await verifyWindowCenter(logs, '运行日志窗口');
  await delay(100);
  const analysisLogs = await logs.evaluate("document.getElementById('text').textContent");
  assert.match(analysisLogs, /Rust/);
  assert.match(analysisLogs, /第 1 次处理耗时 \d+ 毫秒（正在解压日志包 \d+ 毫秒；正在扫描日志 \d+ 毫秒；正在解析设备、磁盘与硬件诊断 \d+ 毫秒；正在生成诊断报告 \d+ 毫秒）/);
  assert.equal(await logs.evaluate("document.querySelector('.titlebar h1').textContent"), '运行日志');
  const logBehavior = await logs.evaluate(`(async () => {
    const text = document.querySelector('#text');
    const before = text.textContent;
    const selection = getSelection();
    selection.selectAllChildren(text);
    await window.__TAURI__.event.emit('core-event', { event: 'log', data: { text: '合成日志选择验证' } });
    const paused = text.textContent === before && selection.toString() === before;
    selection.removeAllRanges();
    render();
    return paused && text.textContent.endsWith('合成日志选择验证');
  })()`);
  assert.equal(logBehavior, true);
  await logs.screenshot('04-runtime-logs.png');
  assert.equal(await logs.evaluate(`(async () => {
    const text = $('#text');
    const before = text.clientHeight;
    // 仅替代剪贴板写入，确认复制按钮反馈不挤压正文。
    let copied;
    Object.defineProperty(navigator.clipboard,'writeText',{configurable:true,value:async value => {copied=value;}});
    try { await $('#copy').onclick(); } finally { delete navigator.clipboard.writeText; }
    const notice = $('#notice');
    const shown = notice.matches(':popover-open') && notice.dataset.kind === 'success' && text.clientHeight === before;
    document.dispatchEvent(new KeyboardEvent('keydown',{key:'Escape',cancelable:true}));
    return shown && copied === text.textContent && !notice.matches(':popover-open');
  })()`), true);
  results.push('设置 → 独立运行日志，内容来自真实 Rust 事件');
  assert.ok(await logs.evaluate(String.raw`(() => {
    const text = $('#text');
    $('#follow').checked = false;
    lines.splice(0, lines.length, '长路径'.repeat(100), ...Array.from({length:1999}, (_, i) => '记录 ' + i));
    dropped = painted;
    render();
    const anchor = document.createRange();
    anchor.selectNodeContents(text.childNodes[40]);
    text.scrollTop = 450;
    const top = anchor.getBoundingClientRect().top;
    for (let i = 0; i < 12; i++) {
      lines.shift();
      lines.push('新事件');
      dropped = 1;
      render();
      if (Math.abs(anchor.getBoundingClientRect().top - top) > 1) return false;
    }
    $('#follow').checked = true;
    render();
    return text.textContent === lines.join('\n') && text.scrollHeight - text.scrollTop - text.clientHeight <= 1;
  })()`));
  results.push('运行日志移除含折行的旧记录后保持阅读位置，重新跟随回到底部');
  const ball = await connect('ball');
  await settings.evaluate('window.settingsReuseProbe = true');
  // DOM click 不会产生鼠标悬停和焦点，需模拟鼠标实际点击关闭按钮。
  const settingsClosePoint = await settings.evaluate(`(() => {
    const rect = document.querySelector('#close').getBoundingClientRect();
    return { x: rect.x + rect.width / 2, y: rect.y + rect.height / 2 };
  })()`);
  for (const type of ['mouseMoved', 'mousePressed', 'mouseReleased']) {
    await settings.send('Input.dispatchMouseEvent', { type, ...settingsClosePoint, button: 'left', clickCount: 1 });
  }
  await logs.evaluate("void setTimeout(() => window.__TAURI__.window.getCurrentWindow().close(), 100)");
  await delay(250);
  assert.equal(await main.evaluate(`(async () => {
    const window = await __TAURI__.webviewWindow.WebviewWindow.getByLabel('settings');
    return window ? window.isVisible() : null;
  })()`), false);
  await main.evaluate("document.querySelector('#minimize').click()");
  for (let i = 0; i < 30 && !(await ball.evaluate("window.__TAURI__.window.getCurrentWindow().isVisible()")); i++) await delay(100);
  assert.equal(await main.evaluate("window.__TAURI__.window.getCurrentWindow().isMinimized()"), true);
  assert.equal(await ball.evaluate("window.__TAURI__.window.getCurrentWindow().isVisible()"), true);
  assert.deepEqual(await ball.evaluate(`(async () => {
    const window = self.__TAURI__.window.getCurrentWindow();
    const scale = await window.scaleFactor();
    const { width, height } = await window.innerSize();
    return { width: Math.round(width / scale), height: Math.round(height / scale) };
  })()`), { width: 64, height: 64 });
  // 隔离前面坏包测试的提醒，逐个验证本地失败、云端失败和授权状态。
  await ball.evaluate('ignoredFailures.clear(); failedTasks.clear(); completedReport = null; reportStatus()');
  assert.deepEqual(await ball.evaluate(`(() => {
    updateTask({id:'local-failure',state:'failed'});
    reportStatus();
    const local = requested;
    updateTask({id:'local-failure',state:'interrupted'});
    const original = downloads;
    updateTransfers([{stage:'失败', log:{id:'failed-download'}}]);
    const cloud = requested;
    updateTransfers(original);
    return [local, cloud, warning];
  })()`), ['warning', 'warning', false]);
  await verifyBallTransferArtwork(ball);
  await verifyBallWorkArtwork(ball);
  if (process.env.NASDIAG_NATIVE_BALL_CLOUD_TEST === '1') await verifyBallCloudShortcut(ball);
  await ball.evaluate("updateTask({id:'bubble-waiting', state:'waiting'}); reportStatus()");
  const bubble = await connect('ball-status');
  await bubble.evaluate('window.nasdiagThemeReady');
  assert.equal(await bubble.evaluate(hasMaterial), await main.evaluate(hasMaterial));
  if (await bubble.evaluate(hasMaterial)) await verifyContinuousMaterial(bubble);
  const bubbleVisible = "window.__TAURI__.window.getCurrentWindow().isVisible()";
  const bubbleText = "document.querySelector('main').textContent";
  const waitBubble = async (visible, pattern) => {
    for (let i = 0; i < 60; i++) {
      if (await bubble.evaluate(bubbleVisible) === visible && (!pattern || pattern.test(await bubble.evaluate(bubbleText)))) return;
      await delay(50);
    }
    assert.fail('气泡状态不符：' + await bubble.evaluate(bubbleText));
  };
  await waitBubble(true, /排队 1/);
  await ball.evaluate(`updateTransfers([{ stage:'解密中', log:{ id:'ios', name:'ios.zip' } }])`);
  await waitBubble(true, /正在解密.*ios.zip/);
  assert.doesNotMatch(await bubble.evaluate(bubbleText), /100%/);
  await ball.evaluate(`updateTransfers([...downloads, { stage:'下载中', received:1048576, total:4194304, log:{ id:'firmware', label:'固件', name:'diag.tgz' } }])`);
  await waitBubble(true, /正在下载.*25%/);
  assert.doesNotMatch(await bubble.evaluate(bubbleText), /diag.tgz/);
  assert.equal(await bubble.evaluate("document.querySelector('.transferring').style.getPropertyValue('--progress')"), '25%');
  await bubble.screenshot('ball-transfer.png');
  await ball.evaluate('setHover(true)');
  await waitBubble(true, /正在下载.*25%.*diag.tgz/);
  await ball.evaluate("rateSample.time -= 1000; downloads[1].received = 2097152; reportStatus()");
  await waitBubble(true, /正在下载固件日志.*50%.*diag.tgz.*2.0 MiB.*4.0 MiB.*\/s/);
  await bubble.screenshot('ball-transfer-detail.png');
  await ball.evaluate('setHover(false); downloads[1].total = null; reportStatus()');
  await waitBubble(true, /^正在下载固件日志排队/);
  assert.equal(await bubble.evaluate("!!document.querySelector('.transferring.indeterminate')"), true);
  await ball.evaluate('updateTransfers([])');
  await ball.evaluate("tasks.delete('bubble-waiting'); reportStatus()");
  await ball.send('Input.dispatchMouseEvent', { type: 'mouseMoved', x: 1, y: 1 });
  await ball.evaluate('setHover(false)');
  await waitBubble(false);
  await ball.evaluate("updateTask({id:'bubble-waiting', state:'waiting'}); reportStatus()");
  await waitBubble(true, /排队 1/);
  await ball.evaluate("updateTask({id:'bubble-running', state:'running', stage:'正在扫描日志'.repeat(16), source:'synthetic.tgz'}); reportStatus()");
  await waitBubble(true, /正在扫描日志.*synthetic/);
  assert.equal(await bubble.evaluate(`(() => {
    const step = document.querySelector('.primary > span');
    return step.scrollWidth > step.clientWidth && getComputedStyle(step).textOverflow === 'ellipsis'
      && getComputedStyle(step.parentElement).transform === 'none';
  })()`), true, '超长阶段应省略显示，避免横向压扁文字');
  await ball.evaluate("updateTask({id:'bubble-running', state:'running', stage:'正在解压', elapsed_ms:8000, source:'synthetic-' + '很长的文件名'.repeat(10) + '-NAS.tar.gz'}); reportStatus()");
  await waitBubble(true, /正在解压.*排队 1/);
  await waitBubble(true, /正在解压synthetic.*….*NAS\.tar\.gz已用/);
  const elapsed = (await bubble.evaluate(bubbleText)).match(/已用 \d+ 秒/)[0];
  for (let i = 0; i < 40 && (await bubble.evaluate(bubbleText)).includes(elapsed); i++) await delay(50);
  assert.ok(!(await bubble.evaluate(bubbleText)).includes(elapsed), '未悬停时处理耗时仍应更新');
  await ball.send('Input.dispatchMouseEvent', { type: 'mouseMoved', x: 46, y: 30 });
  await ball.send('Input.dispatchMouseEvent', { type: 'mouseMoved', x: 1, y: 1 });
  await waitBubble(true, /正在解压.*排队 1/);
  await ball.evaluate("downloads = [{stage:'下载中', total:4, received:2, log:{name:'cloud.tgz'}}]; reportStatus()");
  await waitBubble(true, /正在下载.*50%.*正在解压.*排队 1/);
  await ball.evaluate("updateTask({id:'parallel-failure',state:'failed',source:'test.tgz'}); reportStatus()");
  await waitBubble(true, /处理失败 1 份.*正在下载.*正在解压/);
  await ball.evaluate("downloads.push({stage:'授权已过期',log:{id:'parallel-auth',name:'parallel.xlog'}}); reportStatus()");
  await waitBubble(true, /解密授权已过期.*处理失败 1 份.*正在下载\s*50%.*正在解压.*排队 1/);
  assert.equal(await bubble.evaluate("document.querySelectorAll('main > div').length"), 4);
  await bubble.screenshot('ball-parallel-warning.png');
  assert.equal(await ball.evaluate("requested === 'download' && warning"), true);
  await ball.evaluate(`for (let i=2;i<=4;i++) updateTask({id:'job'+i,state:'running',source:'task-'+i+'.tgz',stage:'正在扫描日志',elapsed_ms:500}); reportStatus()`);
  await waitBubble(true, /正在分析 4 份.*排队 1 份/);
  assert.equal(await bubble.evaluate("document.querySelectorAll('main > div').length"), 4);
  await ball.evaluate("failedTasks.delete('parallel-failure'); downloads = []; tasks.delete('bubble-waiting'); reportStatus()");
  await waitBubble(true, /task-4/);
  assert.equal(await bubble.evaluate("document.querySelectorAll('.job').length"), 4);
  await bubble.screenshot('ball-four-analyses.png');
  await ball.evaluate("for (let i=2;i<=4;i++) tasks.delete('job'+i); downloads = [{stage:'下载中',total:4,received:2,log:{name:'cloud.tgz'}}]; reportStatus()");
  await ball.evaluate("tasks.delete('bubble-running'); reportStatus()");
  await waitBubble(true, /正在下载.*50%/);
  await ball.evaluate('downloads = []; reportStatus()');
  await waitBubble(false);
  await ball.evaluate("downloads = [{stage:'授权已过期',log:{id:'bubble-auth-fixture',name:'手机日志.xlog'}}]; reportStatus()");
  await waitBubble(true, /解密授权已过期.*手机日志\.xlog.*登录并继续/);
  assert.deepEqual(await bubble.evaluate(`({
    rows: document.querySelector('main').childElementCount,
    height: document.querySelector('main').offsetHeight,
    action: document.querySelector('main').dataset.operation,
    clipPath: getComputedStyle(document.querySelector('.operation-detail button')).clipPath,
  })`), {rows:2,height:54,action:'login',clipPath:'none'});
  await bubble.screenshot('ball-action-login.png');
  await bubble.evaluate("document.querySelector('.operation-title button').click()");
  await waitBubble(false);
  await ball.evaluate(`downloads = []; updateTask({id:'bubble-action-retry', state:'failed', source:'retry.tgz', time:1}); reportStatus()`);
  await waitBubble(true, /处理失败.*retry\.tgz.*重试分析/);
  await bubble.screenshot('ball-action-retry.png');
  await ball.evaluate(`failedTasks.delete('bubble-action-retry');
    updateTask({id:'bubble-action-report', state:'running', source:'finished.tgz'});
    updateTask({id:'bubble-action-report', state:'succeeded', source:'finished.tgz', serial:'NAS-008', report:'fixture.html', completion_feedback:true});
    reportStatus()`);
  await waitBubble(true, /分析完成.*NAS-008.*打开报告/);
  await bubble.screenshot('ball-action-report.png');
  // WebView 截图不含系统非客户区，穿透切换后直接核对原生顶层窗口。
  execFileSync('python', ['-c', `
from ctypes import windll, wintypes, byref
user = windll.user32
pid = wintypes.DWORD()
hwnd = 0
while hwnd := user.FindWindowExW(None, hwnd, None, '小弧状态'):
    user.GetWindowThreadProcessId(hwnd, byref(pid))
    if pid.value == ${child.pid}:
        assert user.IsWindowVisible(hwnd)
        assert not user.GetWindowLongW(hwnd, -16) & 0x00cf0000, '气泡仍有系统窗口按钮或标题栏'
        break
else:
    raise AssertionError('未找到本次验收的操作气泡')
`]);
  await bubble.evaluate("document.querySelector('.operation-title button').click()");
  await waitBubble(false);
  results.push('54 DIP 双行操作气泡验证登录、重试、报告和关闭');

  // 独立实例停用商店联网。注入已发现版本的界面事件，验证真实气泡窗口与关闭行为。
  await ball.evaluate(`(async () => {
    window.savedUpdate = update;
    update = {state:'available', candidate:{version:'99.0.0'}};
    await window.__TAURI__.event.emitTo('ball', 'update-reminder', '99.0.0');
  })()`);
  await waitBubble(true, /发现新版本 v99[.]0[.]0.*查看更新/);
  await bubble.screenshot('ball-action-update.png');
  await bubble.evaluate("document.querySelector('.operation-title button').click()");
  await waitBubble(false);
  await ball.evaluate('update = window.savedUpdate; delete window.savedUpdate; reportStatus()');
  results.push('模拟新版本在小弧操作气泡显示并可关闭');

  await ball.send('Input.dispatchMouseEvent', { type: 'mouseMoved', x: 46, y: 30 });
  await ball.evaluate("updateTask({id:'bubble-waiting', state:'waiting'}); reportStatus()");
  await waitBubble(true, /排队 1/);
  await delay(350);
  await ball.evaluate("tasks.delete('bubble-waiting'); reportStatus()");
  await waitBubble(true, /就绪|监控已暂停/);
  await ball.evaluate(`window.restoreDuty = duty; window.restoreMonitor = config.monitor_enabled; config.monitor_enabled = true;
    duty = {available:true, self_online:true, shift:'A1 · 08:00–16:00', countdown:'距下班 2 小时 24 分钟',
      badge_detail:['接待 7','均值 8','少 1'], fact:'', reason:''}; reportStatus()`);
  await waitBubble(true, /在线.*距下班 2 小时 24 分钟接待 7均值 8少 1$/);
  assert.equal(await bubble.evaluate("document.querySelector('main').childElementCount"), 3);
  assert.equal(await bubble.evaluate("document.querySelector('main').offsetHeight"), 78);
  await bubble.screenshot('ball-duty.png');
  await ball.evaluate("duty = {...duty, reason:'smart_gap', badge_detail:['接待 7','均值 4.1','多 2.9'], fact:'建议挂起'}; reportStatus()");
  await waitBubble(true, /在线.*均值 4.1多 2.9建议挂起$/);
  assert.equal(await ball.evaluate('ball.dataset.state'), 'overload');
  assert.equal(await bubble.evaluate("document.querySelector('main').childElementCount"), 4);
  await bubble.screenshot('ball-duty-alert.png');
  await ball.evaluate("duty = {...duty, reason:'gap'}; reportStatus()");
  assert.equal(await ball.evaluate('ball.dataset.state'), 'overload');
  await ball.evaluate("duty = {...duty, reason:'alone', fact:'仅你在线'}; reportStatus()");
  assert.equal(await ball.evaluate('ball.dataset.state'), 'information');
  await ball.evaluate("duty = {...duty, reason:'smart_gap', self_online:false, fact:''}; reportStatus()");
  await waitBubble(true, /离线.*均值 4.1多 2.9$/);
  assert.equal(await ball.evaluate('ball.dataset.state'), 'information');
  results.push('在线接待达到差值阈值时小弧进入超负荷，独自在线和离线领先时仅提示');
  assert.equal(await bubble.evaluate("[...document.querySelectorAll('main > div')].every(row => row.scrollWidth <= row.clientWidth)"), true);
  await ball.evaluate("duty = {...duty, reason:'resume', resume_tied:true, badge_detail:['接待 7','均值 7','持平'], fact:'建议上线'}; reportStatus()");
  await waitBubble(true, /持平建议上线/);
  assert.equal(await ball.evaluate('ball.dataset.state'), 'offline');
  assert.equal(await bubble.evaluate("document.querySelector('main').dataset.reminder"), 'resume');
  await ball.evaluate("duty = {...duty, resume_tied:false, badge_detail:['接待 7','均值 8','少 1']}; reportStatus()");
  await waitBubble(true, /少 1建议上线/);
  assert.equal(await ball.evaluate('ball.dataset.state'), 'information');
  await ball.evaluate('duty = window.restoreDuty; config.monitor_enabled = window.restoreMonitor; reportStatus()');
  await waitBubble(true, /就绪|监控已暂停/);
  results.push('常规值班三行、挂起和上线提醒四行，长文件名保留首尾，异常与并行任务进度可同时查看');
  await ball.send('Input.dispatchMouseEvent', { type: 'mouseMoved', x: 1, y: 1 });
  await waitBubble(false);
  results.push('主窗最小化时排队、分析和下载气泡常驻，移开后耗时继续更新；任务结束后按悬停状态收起或切回空闲');
  await ball.send('Input.dispatchMouseEvent', { type: 'mouseMoved', x: 46, y: 30 });
  for (let i = 0; i < 30 && !(await bubble.evaluate(bubbleVisible)); i++) await delay(100);
  assert.equal(await bubble.evaluate(bubbleVisible), true);
  assert.deepEqual(await bubble.evaluate(`(async () => {
    const window = self.__TAURI__.window.getCurrentWindow();
    const scale = await window.scaleFactor();
    const { width, height } = await window.innerSize();
    return { width: Math.round(width / scale), height: Math.round(height / scale) };
  })()`), { width: 160, height: await bubble.evaluate("document.querySelector('main').childElementCount") === 2 ? 66 : 46 });
  const placement = "window.__TAURI__.window.getCurrentWindow().outerPosition()";
  const origin = await ball.evaluate(placement);
  const bubbleOrigin = await bubble.evaluate(placement);
  const scale = await ball.evaluate('window.__TAURI__.window.getCurrentWindow().scaleFactor()');
  const horizontalGap = bubbleOrigin.x < origin.x
    ? origin.x - (bubbleOrigin.x + Math.ceil(160 * scale))
    : bubbleOrigin.x - (origin.x + Math.round(64 * scale));
  assert.ok(horizontalGap >= 0 && horizontalGap <= Math.ceil(4 * scale), `气泡横向间距过大：${horizontalGap}px`);
  await ball.evaluate("updateTask({id:'bubble-waiting', state:'waiting'}); reportStatus()");
  await waitBubble(true, /排队 1/);
  await ball.send('Input.dispatchMouseEvent', { type: 'mousePressed', x: 46, y: 30, button: 'left', buttons: 1, clickCount: 1 });
  for (let i = 0; i < 30 && await bubble.evaluate(bubbleVisible); i++) await delay(100);
  assert.equal(await bubble.evaluate(bubbleVisible), false);
  assert.equal(await ball.evaluate("getComputedStyle(document.querySelector('#ball')).outlineStyle"), 'none');
  assert.equal(await ball.evaluate('dragPose === null'), true, '按下但未移动时不应触发拖动动效');
  await ball.send('Input.dispatchMouseEvent', { type: 'mouseMoved', x: 20, y: 23, button: 'left', buttons: 1 });
  assert.equal(await ball.evaluate('dragPose?.active && dragPose.direction < 0'), true);
  await ball.send('Input.dispatchMouseEvent', { type: 'mouseReleased', x: 20, y: 23, button: 'left', clickCount: 1 });
  assert.equal(await ball.evaluate('!dragPose || !dragPose.active'), true);
  let moved;
  for (let i = 0; i < 30; i++) {
    moved = await ball.evaluate(placement);
    if (Math.abs(moved.x - origin.x) >= 16) break;
    await delay(100);
  }
  assert.ok(Math.abs(moved.x - origin.x) >= 16, JSON.stringify({ origin, moved }));
  assert.equal(await main.evaluate("window.__TAURI__.window.getCurrentWindow().isMinimized()"), true);
  await waitBubble(true, /排队 1/);
  await ball.evaluate("tasks.delete('bubble-waiting'); reportStatus()");
  bubble.ws.close();
  const placementFile = join(output, 'data', 'floating-position.json');
  let savedPlacement;
  for (let i = 0; i < 30; i++) {
    const contents = await readFile(placementFile, 'utf8').catch(error => {
      if (error.code !== 'ENOENT') throw error;
      return '';
    });
    if (contents) { savedPlacement = JSON.parse(contents); break; }
    await delay(100);
  }
  assert.ok(savedPlacement, '拖动结束后未保存悬浮球位置');
  assert.ok(savedPlacement.monitor && [savedPlacement.x, savedPlacement.y].every(value => value >= 0 && value <= 1));
  await ball.send('Input.dispatchMouseEvent', { type: 'mousePressed', x: 30, y: 30, button: 'left', clickCount: 1 });
  await ball.send('Input.dispatchMouseEvent', { type: 'mouseReleased', x: 30, y: 30, button: 'left', clickCount: 1 });
  results.push('Windows WebView2 验证单击小弧直接恢复主窗口');
  for (let i = 0; i < 30 && (await main.evaluate("window.__TAURI__.window.getCurrentWindow().isMinimized()")); i++) await delay(100);
  assert.equal(await main.evaluate("window.__TAURI__.window.getCurrentWindow().isMinimized()"), false);
  assert.equal(await main.evaluate(`(() => {
    const button = $('#settings');
    button.click();
    return button.getAttribute('aria-busy') === 'true' && getComputedStyle(button).cursor === 'progress';
  })()`), true, '点击设置应立即显示处理中状态');
  const themeSettings = await connect('settings');
  // 复用的设置 WebView 可以在原生显示操作返回前连接，等本次打开请求完成再检查。
  const openingSettings = "$('#settings').hasAttribute('aria-busy')";
  for (let i = 0; i < 60 && await main.evaluate(openingSettings); i++) await delay(50);
  assert.equal(await main.evaluate(openingSettings), false, '打开设置后清除处理中状态');
  assert.equal(await themeSettings.evaluate(`document.activeElement.id !== 'close' &&
    getComputedStyle(document.querySelector('#close')).backgroundColor === 'rgba(0, 0, 0, 0)'`), true,
    '重开设置时关闭按钮应清除焦点和悬停高亮');
  await themeSettings.evaluate("window.__TAURI__.core.invoke('appearance_change', { action: 'select', value: 'midnight' })");
  for (let i = 0; i < 30 && await main.evaluate("document.body.dataset.palette") !== 'midnight'; i++) await delay(50);
  assert.equal(await main.evaluate("document.body.dataset.palette"), 'midnight');
  await themeSettings.evaluate("void setTimeout(() => document.querySelector('#close').click(), 100)");
  themeSettings.ws.close();
  await delay(200);
  await main.send('Input.dispatchMouseEvent', { type: 'mouseMoved', x: 130, y: 40 });
  const restoreTask = await main.evaluate("document.querySelector('.task').id");
  await main.evaluate("document.getElementById(" + JSON.stringify(restoreTask) + ").focus()");
  await main.evaluate("document.querySelector('#close').click()");
  for (let i = 0; i < 30 && await main.evaluate("window.__TAURI__.window.getCurrentWindow().isVisible()"); i++) await delay(100);
  assert.equal(await main.evaluate("window.__TAURI__.window.getCurrentWindow().isVisible()"), false);
  assert.equal(child.exitCode, null);
  if (process.env.NASDIAG_NATIVE_HISTORY_TEST === '1') {
    await nativeClick(ball, '#ball');
  } else {
    await ball.evaluate("document.querySelector('#ball').click()");
  }
  for (let i = 0; i < 30 && !(await main.evaluate("window.__TAURI__.window.getCurrentWindow().isVisible()")); i++) await delay(100);
  assert.equal(await main.evaluate("window.__TAURI__.window.getCurrentWindow().isVisible()"), true);
  const focus = await main.evaluate("({id:document.activeElement.id, outline:getComputedStyle(document.activeElement).outlineStyle})");
  assert.deepEqual(focus, {id:restoreTask, outline:'none'});
  const restoreRowColors = await main.evaluate("'[' + [getComputedStyle(document.activeElement).backgroundColor, getComputedStyle(document.body).backgroundColor].join('|') + ']'");
  assert.equal(restoreRowColors, '[rgba(0, 0, 0, 0)|rgb(0, 0, 0)]');
  results.push('暗夜模式鼠标恢复后，焦点任务行使用透明底，窗口保持纯黑');
  await main.screenshot('56-ball-restore-main.png');
  await main.send('Input.dispatchKeyEvent', {type:'keyDown', key:'Tab', code:'Tab', windowsVirtualKeyCode:9});
  await main.send('Input.dispatchKeyEvent', {type:'keyUp', key:'Tab', code:'Tab', windowsVirtualKeyCode:9});
  assert.equal(await main.evaluate("document.documentElement.hasAttribute('data-keyboard-navigation')"), true);
  await ball.screenshot('14-floating-ball.png').catch(() => {});
  ball.ws.close();
  results.push('WebView 指针拖动实际改变悬浮球窗口位置并保存，最小化后点击恢复、关闭隐藏及再次恢复');

  await main.evaluate("document.getElementById('settings').click()");
  const reopened = await connect('settings');
  assert.equal(await reopened.evaluate('window.settingsReuseProbe'), true);
  const settingsSnapshot = await reopened.evaluate(command('settings_snapshot'));
  assert.deepEqual(Object.keys(settingsSnapshot).sort(), ['cleanup_schedule', 'config', 'monitor']);
  const reopenedSettingsPlacement = await verifyWindowCenter(reopened, '重新打开设置窗口');
  await reopened.evaluate("window.__TAURI__.core.invoke('appearance_change', { action: 'select', value: 'system' })");
  results.push('设置窗口首次打开及关闭重开均居中于显示器工作区');
  assert.equal(await reopened.evaluate("document.querySelector('[data-tab=general]').getAttribute('aria-current')"), 'page');
  const initialStartup = await reopened.evaluate("window.__TAURI__.core.invoke('startup_state')");
  assert.deepEqual(initialStartup, [true, false]);
  await reopened.evaluate("window.__TAURI__.core.invoke('set_startup', { enabled: true })");
  assert.deepEqual(await reopened.evaluate("window.__TAURI__.core.invoke('startup_state')"), [true, true]);
  await reopened.evaluate("window.__TAURI__.core.invoke('set_startup', { enabled: false })");
  assert.deepEqual(await reopened.evaluate("window.__TAURI__.core.invoke('startup_state')"), [true, false]);
  assert.equal((await reopened.evaluate("window.__TAURI__.core.invoke('update_status')")).state, 'unconfigured');
  const initialCheck = settingsSnapshot.config.update_check;
  for (const enabled of [!initialCheck, initialCheck]) {
    await reopened.evaluate("document.querySelector('#update-check').click()");
    let updated;
    for (let i = 0; i < 60; i++) {
      updated = await reopened.evaluate("window.__TAURI__.core.invoke('update_status')");
      if (updated.automatic === enabled) break;
      await delay(50);
    }
    assert.equal(updated.automatic, enabled);
    assert.equal(updated.state, 'unconfigured');
  }
  results.push('关闭和重新开启自动检查立即同步到后台调度器，独立数据实例保持离线');
  results.push('隔离自启模拟读写复原，独立预览的更新联网保持停用');
  await reopened.evaluate(`(() => {
    const control = document.querySelector('#open-mode');
    for (const value of ['folder', 'report', 'both', 'none']) {
      control.value = value;
      control.dispatchEvent(new Event('change',{bubbles:true}));
    }
    document.querySelector('#ball-enabled').click();
    document.querySelector('#ball-enabled').click();
  })()`);
  await reopened.evaluate('configWrites');
  const immediatelySaved = await reopened.evaluate(command('snapshot'));
  assert.equal(immediatelySaved.config.analysis_limit, 2);
  await reopened.evaluate(`(() => {
    const limit = document.querySelector('#analysis-limit');
    limit.value = '4';
    limit.dispatchEvent(new Event('change'));
    return configWrites;
  })()`);
  assert.equal((await reopened.evaluate(command('snapshot'))).config.analysis_limit, 4);
  await reopened.evaluate("$('#analysis-limit').value = '2'; $('#analysis-limit').dispatchEvent(new Event('change')); configWrites");
  assert.equal(immediatelySaved.config.open_mode, 'none');
  assert.equal(immediatelySaved.config.floating_ball, true);
  assert.equal(await reopened.evaluate("document.querySelector('#notice').textContent"), '');
  assert.equal(await reopened.evaluate("document.querySelector('#settings-error').textContent"), '');
  await reopened.screenshot('15-settings-immediate.png');
  await reopened.evaluate("document.querySelector('[data-tab=shortcuts]').click(); document.querySelector('#shortcut-enabled').click()");
  await waitSnapshot(reopened, s => s.config.hotkey === 'Ctrl+Alt+O');
  await reopened.evaluate(`(() => {
    const key = document.querySelector('#shortcut-key');
    key.value = 'F8';
    key.dispatchEvent(new Event('change',{bubbles:true}));
    key.value = 'F9';
    key.dispatchEvent(new Event('change',{bubbles:true}));
  })()`);
  await waitSnapshot(reopened, s => s.config.hotkey === 'Ctrl+Alt+F9');
  await reopened.screenshot('16-shortcuts-immediate.png');
  await reopened.evaluate(`(() => {
    const key = document.querySelector('#shortcut-key');
    key.value = 'other';
    const other = document.querySelector('#shortcut-other');
    other.value = 'UnrecognizedKey';
    other.dispatchEvent(new Event('input',{bubbles:true}));
  })()`);
  for (let i = 0; i < 30 && await reopened.evaluate("document.querySelector('#shortcut-error').hidden"); i++) await delay(70);
  assert.equal(await reopened.evaluate("document.querySelector('#shortcut-error').hidden"), false);
  assert.equal(await reopened.evaluate("document.querySelector('#shortcut-other').value"), 'UnrecognizedKey');
  assert.equal((await reopened.evaluate(command('snapshot'))).config.hotkey, 'Ctrl+Alt+F9');
  await reopened.evaluate(`(() => {
    const action = document.querySelector('#shortcut-action');
    action.value = 'list';
    action.dispatchEvent(new Event('change',{bubbles:true}));
  })()`);
  await waitSnapshot(reopened, s => s.config.hotkey === 'Ctrl+Alt+F9' && s.config.hotkey_action === 'list');
  await reopened.evaluate("document.querySelector('#shortcut-enabled').click()");
  await waitSnapshot(reopened, s => s.config.hotkey === '');
  results.push('设置快速修改静默落盘，快捷键自动启停、合并编辑及无效组合保留已生效值');

  await reopened.evaluate("document.querySelector('[data-tab=tickets]').click()");
  await reopened.evaluate('configWrites');
  assert.deepEqual(await reopened.evaluate(`(() => {
    const decrease = document.querySelector('#ticket-gap-decrease');
    decrease.click();
    decrease.click();
    return [pendingSettings.length, pendingConfig().ticket_gap];
  })()`), [1, 0], '同一偏好连续修改只提交最后的值');
  await waitSnapshot(reopened, snapshot => snapshot.config.ticket_gap === 0);
  assert.equal(await reopened.evaluate("document.querySelector('#ticket-gap').value"), '0');
  assert.equal(await reopened.evaluate("document.querySelector('#ticket-gap-decrease').disabled"), true);
  await reopened.evaluate(`(() => {
    const input = document.querySelector('#ticket-gap');
    input.focus();
    input.dispatchEvent(new KeyboardEvent('keydown', {key: 'ArrowUp'}));
  })()`);
  await waitSnapshot(reopened, snapshot => snapshot.config.ticket_gap === 1);
  await reopened.evaluate(`(() => {
    const input = document.querySelector('#ticket-gap');
    input.value = '100';
    input.dispatchEvent(new Event('input'));
    input.dispatchEvent(new KeyboardEvent('keydown', {key: 'Enter'}));
  })()`);
  await waitSnapshot(reopened, snapshot => snapshot.config.ticket_gap === 100);
  assert.equal(await reopened.evaluate("document.querySelector('#ticket-gap-increase').disabled"), true);
  await reopened.evaluate(`(() => {
    const input = document.querySelector('#ticket-gap');
    input.value = '101';
    input.dispatchEvent(new Event('change'));
  })()`);
  assert.equal(await reopened.evaluate("document.querySelector('#ticket-gap').value"), '100');
  assert.match(await reopened.evaluate("$('#ticket-gap-error').innerText"), /0 到 100/);
  assert.ok(await reopened.evaluate("$('#ticket-gap').ariaInvalid === 'true' && $('#ticket-gap').getAttribute('aria-describedby') === 'ticket-gap-error'"));
  await reopened.screenshot('52-settings-inline-error.png');
  await reopened.evaluate("document.querySelector('#ticket-gap-decrease').click()");
  await waitSnapshot(reopened, snapshot => snapshot.config.ticket_gap === 99);
  assert.equal(await reopened.evaluate("$('#ticket-gap-error').textContent"), '');
  results.push('接待差值步进器支持连续点击、方向键、直接输入和越界恢复，取值 0 至 100');

  await verifySettingsAppearance(reopened, main);
  await verifyThemeKit(reopened, main);
  await reopened.evaluate("document.querySelector('[data-tab=tickets]').click()");
  await verifyTicketLogin(reopened);
  await verifyTicketExclusions(reopened);
  await verifyCloudDirectory(reopened);
  await verifySettingsAlignment(reopened);
  await reopened.evaluate("document.querySelector('[data-tab=cloud]').click()");
  // 隔离运行禁止恢复正式解密授权，用不同会话快照验证设置页，结束后还原实时状态。
  assert.deepEqual(await reopened.evaluate(`(async () => {
    const current = await window.__TAURI__.core.invoke('decode_account', { action: 'state' });
    const restored = { signed_in: true, remember: true, restored: true };
    try {
      return [restored, { ...restored, remember: false }, { ...restored, restored: false },
        { signed_in: false, expired: true }, { signed_in: false }].map(state => {
          showDecodeAccount(state);
          return [$('#decode-status').textContent, $('#decode-login').hidden, $('#decode-logout').hidden];
        });
    } finally { showDecodeAccount(current); }
  })()`), [
    ['已记住登录', true, false], ['仅本次使用', true, false], ['已登录', true, false],
    ['授权已过期', false, true], ['未登录', false, true]
  ]);
  assert.equal(await reopened.evaluate("document.querySelector('#decode-remember').checked"), true);
  await reopened.evaluate("document.querySelector('#decode-remember').click()");
  const decodeState = "window.__TAURI__.core.invoke('decode_account', {action:'state'})";
  for (let i = 0; i < 30 && (await reopened.evaluate(decodeState)).remember; i++) await delay(100);
  assert.equal((await reopened.evaluate(decodeState)).remember, false);
  await reopened.evaluate(`(() => {
    const input = document.querySelector('#cloud-history');
    input.value = '0';
    input.dispatchEvent(new Event('change'));
  })()`);
  await waitSnapshot(reopened, snapshot => snapshot.config.cloud_serial_history_limit === 0);
  assert.equal(await reopened.evaluate("document.querySelector('#cloud-history-decrease').disabled"), true);
  await reopened.screenshot('34-log-platform.png');
  results.push('解密记住登录默认开启且可单独关闭，序列号历史步进器支持关闭历史建议');

  const archiveRoot = join(output, 'archive'); await mkdir(archiveRoot);
  await main.evaluate(command('config', { config: { archive_dir: archiveRoot } }));
  const openArchiveFromMenu = `(() => {
    const row = document.querySelector('[data-id="${ids[1]}"]');
    row.querySelector('[data-action=more]').click();
    const archive = [...document.querySelectorAll('.task-menu-label')].find(item => item.textContent === '归档原包…');
    archive.closest('button').click();
  })()`;
  await main.evaluate(openArchiveFromMenu);
  for (let i = 0; i < 30 && await main.evaluate("document.querySelector('.file-confirm').disabled"); i++) await delay(100);
  assert.equal(await main.evaluate("document.activeElement.classList.contains('file-cancel')"), true);
  await main.evaluate("document.querySelector('.file-cancel').click()");
  assert.ok(await readFile(good));
  await main.evaluate(openArchiveFromMenu);
  for (let i = 0; i < 30 && await main.evaluate("document.querySelector('.file-confirm').disabled"); i++) await delay(100);
  await main.evaluate("document.querySelector('.file-confirm').click()");
  const archived = await waitSnapshot(main, s => s.tasks.some(t => t.source.toLowerCase().startsWith(archiveRoot.toLowerCase())));
  const archivedTask = archived.tasks.find(t => t.source.toLowerCase().startsWith(archiveRoot.toLowerCase()));
  assert.ok(await readFile(archivedTask.source));
  await assert.rejects(readFile(good), { code: 'ENOENT' });
  assert.ok(await readFile(archivedTask.report));
  await copyFile(archivedTask.source, good);
  results.push('真实归档界面预览默认取消、确认后移动原包并保留报告');
  await main.evaluate(`(() => {
    const row = document.querySelector('[data-id="${archivedTask.id}"]');
    row.querySelector('[data-action=more]').click();
    [...document.querySelectorAll('.task-menu-label')].find(item => item.textContent === '重新分析').closest('button').click();
  })()`);
  const regenerated = await waitSnapshot(main, s => s.tasks.some(t => t.id === archivedTask.id && t.state === 'succeeded'
    && t.report_info?.identity !== archivedTask.report_info?.identity));
  assert.equal(regenerated.tasks.length, archived.tasks.length);
  const regeneratedTask = regenerated.tasks.find(task => task.id === archivedTask.id);
  assert.equal(regeneratedTask.output, archivedTask.output);
  assert.equal(regeneratedTask.report, archivedTask.report);
  assert.ok((await readFile(regeneratedTask.report, 'utf8')).includes(archivedTask.id));
  assert.ok(await readFile(archivedTask.report));
  results.push('从任务菜单重新分析已归档日志，沿用原 ID、行数和结果目录，并切换到新版报告');
  assert.deepEqual(await main.evaluate(`(async () => {
    const oldOpen = openResult, oldMode = config.open_mode, calls = [];
    const task = {id:'synthetic-auto-open',source:'fixture.tgz',output:'fixture',report:'fixture/report.html',time:1000,runs:1};
    try {
      config.open_mode = 'both';
      openResult = async (row, report) => calls.push(report);
      for (let round=0;round<2;round++) {
        await event({event:'task',data:{...task,state:'running'}});
        await event({event:'task',data:{...task,state:'succeeded'}});
        await event({event:'task',data:{...task,state:'succeeded'}});
      }
      return calls;
    } finally {
      openResult = oldOpen; config.open_mode = oldMode;
      await event({event:'removed',data:task.id});
      render();
    }
  })()`), [true,false,true,false], '同一任务同路径重新完成时按轮次打开，重复事件不重复打开');
  const duplicate = join(output, 'diag_同设备历史.tgz');
  await copyFile(good, duplicate);
  const [duplicateId] = await main.evaluate(command('enqueue', { paths: [duplicate] }));
  await waitSnapshot(main, s => s.tasks.some(t => t.id === duplicateId && t.state === 'succeeded'));
  for (let i = 0; i < 100 && !await main.evaluate(`Boolean(document.querySelector('[data-id="${duplicateId}"] .history-toggle'))`); i++) await delay(50);
  const groupState = await main.evaluate(`(() => {
    const toggle = document.querySelector('[data-id="PLACE_NEW"] .history-toggle');
    toggle.click();
    const rows = [...document.querySelectorAll('.task[data-group]')];
    const other = document.querySelector('[data-id="PLACE_OTHER"]');
    other.dispatchEvent(new PointerEvent('pointerenter'));
    return {
      groupRows: rows.length, persistent: rows.every(row => getComputedStyle(row).boxShadow !== 'none'),
      otherActions: other.classList.contains('task-actions-visible'),
      iconHeight: rows[0].querySelector('.task-kind-icon').offsetHeight,
      aligned: ['.task-kind-icon', '.task-name'].every(selector =>
        rows[0].querySelector(selector).getBoundingClientRect().left ===
        rows[1].querySelector(selector).getBoundingClientRect().left)
    };
  })()`.replace('PLACE_NEW', duplicateId).replace('PLACE_OTHER', ids[0]));
  assert.deepEqual(groupState, { groupRows: 2, persistent: true, otherActions: true, iconHeight: 32, aligned: true });
  await main.screenshot('35-expanded-history.png');
  results.push('展开的同设备历史父行和子行图标、文件名左对齐，悬停其他任务时组标记仍可见');

  const copiedPaths = await main.evaluate(`(async () => {
    const id = ${JSON.stringify(archivedTask.id)};
    const row = list.querySelector('[data-id="' + id + '"]');
    if (!row?.dataset.group || row.querySelector('.history-toggle')) throw new Error('目标应是展开的聚合子行');
    const label = (panel, value) => [...panel.querySelectorAll('.task-menu-label')]
      .find(item => item.textContent === value)?.closest('button');
    const clipboard = navigator.clipboard;
    const original = Object.getOwnPropertyDescriptor(clipboard, 'write');
    let complete;
    Object.defineProperty(clipboard, 'write', { configurable: true, value: async ([item]) => {
      complete(await (await item.getType('text/plain')).text());
    }});
    try {
      const paths = [];
      for (const action of ['复制源路径', '复制日志目录路径']) {
        row.dispatchEvent(new MouseEvent('contextmenu', { bubbles: true, button: 2, clientX: 350, clientY: 140 }));
        const targets = list.querySelectorAll('.task-menu-target');
        if (targets.length !== 1 || targets[0] !== row || getComputedStyle(row).outlineStyle !== 'solid') {
          throw new Error('菜单应只标出当前聚合子行');
        }
        label(taskMenu.firstElementChild, '复制').click();
        const option = label(taskMenu.querySelector('.task-submenu:not([hidden])'), action);
        for (let i = 0; i < 120 && option.disabled; i++) await new Promise(resolve => setTimeout(resolve, 50));
        if (option.disabled) throw new Error(action + '未启用');
        const copied = new Promise(resolve => { complete = resolve; });
        option.click();
        paths.push(await Promise.race([copied, new Promise((_, reject) => setTimeout(() => reject(new Error(action + '未写入剪贴板')), 6000))]));
      }
      return paths;
    } finally {
      if (original) Object.defineProperty(clipboard, 'write', original);
      else delete clipboard.write;
    }
  })()`);
  assert.deepEqual(copiedPaths, [regeneratedTask.source, regeneratedTask.output]);
  results.push('展开的聚合子行分别复制本行源包与实际日志目录，校验写入剪贴板的文本');
  assert.equal(await main.evaluate(`(() => {
    const id = ${JSON.stringify(archivedTask.id)};
    const row = renderedRows.get(id).row;
    const entry = tasks.get(id);
    row.querySelector('[data-action=more]').click();
    if (taskMenu.hidden || !row.classList.contains('task-menu-target')) return false;
    try {
      tasks.set(id, { ...entry, error: '模拟任务刷新' });
      render();
      return !row.isConnected && renderedRows.get(id).row.isConnected
        && taskMenu.hidden && !list.querySelector('.task-menu-target');
    } finally {
      tasks.set(id, entry);
      render();
    }
  })()`), true);
  results.push('聚合子行重建后自动关闭旧菜单并取消目标边框');

  const cleanRoot = join(output, 'cleanup');
  await mkdir(cleanRoot);
  const customerFolder = join(cleanRoot, '合成客户');
  const unrelatedFolder = join(cleanRoot, '无关的空目录');
  await mkdir(customerFolder);
  await mkdir(unrelatedFolder);
  const downloadHistory = join(output, 'data', 'tauri-proadmin-downloads.json');
  const previousHistory = await readFile(downloadHistory).catch(error => {
    if (error.code !== 'ENOENT') throw error;
    return null;
  });
  await writeFile(downloadHistory, JSON.stringify({
    ...JSON.parse(previousHistory?.toString() || '{}'),
    'empty-customer': {log:{kind:'firmware'}, root:customerFolder, customer:'合成客户', source:join(customerFolder, 'diag_previous.tgz')},
  }));
  const cleanSource = join(cleanRoot, 'diag_cleanup.tgz');
  const unprocessed = join(cleanRoot, 'diag_unprocessed.tgz');
  const beyond = join(cleanRoot, 'a','b','c','diag_keep.tgz');
  await mkdir(join(cleanRoot,'a','b','c'),{recursive:true});
  await copyFile(good,beyond);
  await copyFile(good, cleanSource);
  await copyFile(good, unprocessed);
  await main.evaluate(command('config', { config: { watch_dirs: [cleanRoot], monitor_enabled: false } }));
  await main.evaluate(command('enqueue', { paths: [cleanSource] }));
  const cleanedTask = (await waitSnapshot(main, s => s.tasks.some(t => t.source === cleanSource && t.state === 'succeeded')))
    .tasks.find(t => t.source === cleanSource);
  // 用扩展路径保留尾点，并保留普通同名文件验证不会发生路径折叠。
  const samba = join(cleanedTask.output, 'samba');
  await mkdir(samba, { recursive: true });
  const trailing = '\\\\?\\' + join(samba, 'log.');
  await writeFile(trailing, 'exact Windows name');
  await writeFile(join(samba, 'log'), 'ordinary Windows name');
  const cleanButton = "document.querySelector('#watch-folders button[aria-label^=清理]')";
  const cleanClosed = "!document.querySelector('dialog[open], .folder-cancel') && document.activeElement === " + cleanButton;
  const waitFolder = async condition => {
    for (let i = 0; i < 100; i++) { if (await reopened.evaluate(condition)) return; await delay(50); }
    assert.fail(condition + ': ' + await reopened.evaluate("document.querySelector('#watch-folders').textContent"));
  };
  const cleanReady = "!!document.querySelector('.folder-submit')";
  const cleanDone = "document.querySelector('#watch-folders .watch-folder-state').textContent.startsWith('已清理')";
  await reopened.evaluate("document.querySelector('[data-tab=folders]').click()");
  assert.equal(await reopened.evaluate(cleanButton + ".click(); document.querySelector('.folder-cancel').click(); " + cleanClosed), true);
  await reopened.evaluate(cleanButton + '.click()');
  await waitFolder(cleanReady);
  assert.deepEqual(await reopened.evaluate(`(() => {
    renderWatchFolders();
    const state = $('#watch-folders .watch-folder-state');
    return [state.textContent, state.offsetHeight];
  })()`), ['', 0]);
  assert.deepEqual(await reopened.evaluate(`[...document.querySelectorAll('#watch-folders [data-category]')].map(b => [b.dataset.category, b.getAttribute('aria-pressed')])`), [['sources','false'],['results','true'],['empty','true']]);
  await reopened.send('Input.dispatchMouseEvent', { type:'mouseMoved', x:5, y:5 });
  assert.equal(await reopened.evaluate("getComputedStyle(document.querySelector('.folder-submit')).backgroundColor"), 'rgba(0, 0, 0, 0)');
  assert.equal(await reopened.evaluate("!document.querySelector('dialog[open]') && document.querySelector('.folder-submit').textContent === '删除 2 项…'"), true);
  await reopened.screenshot('39-directory-cleanup.png');
  const choiceStyles = `(() => {
    const button = document.querySelector('#watch-folders [data-category=sources]');
    const idle = getComputedStyle(button).backgroundColor;
    const width = button.offsetWidth;
    button.click();
    const selected = getComputedStyle(button);
    const result = [selected.backgroundColor !== idle,
      getComputedStyle(button, '::before').borderBottomWidth === '2px', width === button.offsetWidth];
    button.click();
    return result;
  })()`;
  assert.deepEqual(await reopened.evaluate(choiceStyles), [true, true, true]);
  await reopened.evaluate("window.__TAURI__.core.invoke('appearance_change', { action: 'select', value: 'midnight' })");
  await waitFolder("document.body.dataset.palette === 'midnight'");
  assert.deepEqual(await reopened.evaluate(choiceStyles), [true, true, true]);
  await reopened.screenshot('39-directory-cleanup-dark.png');
  await reopened.evaluate("window.__TAURI__.core.invoke('appearance_change', { action: 'select', value: 'system' })");
  await waitFolder("document.body.dataset.palette === 'system'");
  const clickControl = async selector => {
    const point = await reopened.evaluate(`(() => {
      const {x,y,width,height} = document.querySelector(${JSON.stringify(selector)}).getBoundingClientRect();
      return {x:x + width / 2,y:y + height / 2};
    })()`);
    await reopened.send('Input.dispatchMouseEvent', {type:'mousePressed', button:'left', clickCount:1, ...point});
    await reopened.send('Input.dispatchMouseEvent', {type:'mouseReleased', button:'left', clickCount:1, ...point});
  };
  await clickControl('.folder-cancel');
  assert.equal(await reopened.evaluate(cleanClosed), true);
  const scanControl = '#watch-folders button[aria-label^=扫描]';
  await clickControl(scanControl);
  await clickControl('.folder-cancel');
  await reopened.send('Input.dispatchMouseEvent', {type:'mouseMoved', x:5, y:5});
  await delay(180);
  const idleFolderActions = await reopened.evaluate(`[...document.querySelectorAll('.directory-action')].map(button => {
    const style = getComputedStyle(button);
    return [style.backgroundColor, style.outlineStyle];
  })`);
  assert.deepEqual(idleFolderActions, [['rgba(0, 0, 0, 0)', 'none'], ['rgba(0, 0, 0, 0)', 'none']]);
  await reopened.screenshot('44-directory-actions-rest.png');
  await reopened.evaluate("document.querySelector('.watch-folder-name').focus()");
  await reopened.send('Input.dispatchKeyEvent', {type:'keyDown', code:'Tab', key:'Tab', windowsVirtualKeyCode:9});
  await reopened.send('Input.dispatchKeyEvent', {type:'keyUp', code:'Tab', key:'Tab', windowsVirtualKeyCode:9});
  assert.equal(await reopened.evaluate(`document.activeElement === document.querySelector(${JSON.stringify(scanControl)})`), true);
  assert.deepEqual(await reopened.evaluate("['content', 'backgroundColor'].map(key => getComputedStyle(document.activeElement, '::after')[key])"),
    ['""', 'rgb(29, 95, 193)']);
  await reopened.screenshot('45-directory-actions-keyboard.png');
  await reopened.evaluate('document.activeElement.click()');
  assert.ok(await reopened.evaluate("!!document.querySelector('.folder-cancel') && !document.querySelector('dialog[open]')"));
  await reopened.send('Input.dispatchKeyEvent', {type:'keyDown', code:'Escape', key:'Escape', windowsVirtualKeyCode:27});
  await reopened.send('Input.dispatchKeyEvent', {type:'keyUp', code:'Escape', key:'Escape', windowsVirtualKeyCode:27});
  const focusAfterEscape = await reopened.evaluate(`(() => {
    const button = document.querySelector(${JSON.stringify(scanControl)});
    const style = getComputedStyle(button);
    return [document.activeElement === button, style.outlineStyle, getComputedStyle(button, '::after').content];
  })()`);
  assert.deepEqual(focusAfterEscape, [true, 'none', '""']);
  await reopened.screenshot('46-directory-actions-after-escape.png');
  await clickControl('#add-folder');
  // 仅向本次隔离进程的原生文件夹选择器发送关闭消息。
  const cancelPicker = `Add-Type @'
using System;
using System.Text;
using System.Runtime.InteropServices;
public static class FolderDialog {
    public delegate bool WindowCheck(IntPtr window, IntPtr data);
    [DllImport("user32.dll")] public static extern bool EnumWindows(WindowCheck check, IntPtr data);
    [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr window, out uint pid);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern int GetWindowText(IntPtr window, StringBuilder text, int size);
    [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr window, uint message, IntPtr wParam, IntPtr lParam);
    public static bool Cancel(uint pid) {
        bool canceled = false;
        EnumWindows((window, data) => {
            uint owner;
            GetWindowThreadProcessId(window, out owner);
            if (owner != pid) return true;
            var text = new StringBuilder(128);
            GetWindowText(window, text, text.Capacity);
            if (text.ToString() != "选择文件夹") return true;
            canceled = PostMessage(window, 0x10, IntPtr.Zero, IntPtr.Zero);
            return false;
        }, IntPtr.Zero);
        return canceled;
    }
}
'@
for ($attempt = 0; $attempt -lt 50; $attempt++) {
    if ([FolderDialog]::Cancel(${child.pid})) { exit 0 }
    Start-Sleep -Milliseconds 100
}
exit 1`;
  execFileSync('powershell.exe', ['-NoProfile', '-EncodedCommand', Buffer.from(cancelPicker, 'utf16le').toString('base64')]);
  await reopened.send('Input.dispatchMouseEvent', {type:'mouseMoved', x:5, y:5});
  await delay(180);
  assert.deepEqual(await reopened.evaluate(`(() => {
    const button = document.querySelector('#add-folder');
    const style = getComputedStyle(button);
    return [style.backgroundColor, style.outlineStyle, getComputedStyle(button, '::after').content];
  })()`), ['rgba(0, 0, 0, 0)', 'none', 'none']);
  await reopened.screenshot('47-directory-actions-picker-return.png');
  results.push('Tab 和 Esc 返回后保持焦点短线，鼠标操作关闭系统选择器后入口恢复透明');

  const settingsControls = await reopened.evaluate(`(() => {
    let count = 0;
    const lingering = [];
    for (const tab of document.querySelectorAll('[data-tab]')) {
      tab.click();
      for (const control of document.querySelectorAll('.settings-content :is(button, input[type=checkbox], select):not(:disabled)')) {
        if (!control.getClientRects().length) continue;
        const before = getComputedStyle(control).backgroundColor;
        control.focus({preventScroll:true});
        const style = getComputedStyle(control);
        count++;
        if (style.outlineStyle !== 'none' || style.backgroundColor !== before
            || getComputedStyle(control, '::after').content !== 'none') {
          lingering.push(control.id || control.title || control.textContent);
        }
        control.blur();
      }
    }
    document.querySelector('[data-tab=folders]').click();
    return {count, lingering};
  })()`);
  assert.ok(settingsControls.count >= 20);
  assert.deepEqual(settingsControls.lingering, []);
  results.push('遍查七个设置分类的 ' + settingsControls.count + ' 个可用按钮、开关和下拉控件，操作返回后没有额外描边或底色');
  await reopened.evaluate(cleanButton + '.click()');
  await waitFolder(cleanReady);
  await writeFile(join(samba, 'arrived-after-preview'), 'new');
  await reopened.evaluate("document.querySelector('.folder-submit').click()");
  assert.ok(await reopened.evaluate("$('#cleanup-confirm').open && document.activeElement.value === 'cancel' && $('#cleanup-scope').textContent.includes('含报告')"));
  // open 会先变成 false，等 close 事件让设置页释放确认状态后再模拟下一次点击。
  await reopened.evaluate(`new Promise(resolve => {
    $('#cleanup-confirm').addEventListener('close', () => resolve(), {once: true});
    document.activeElement.click();
  })`);
  assert.ok(await readFile(cleanedTask.report));
  const confirmCleanup = async () => {
    await reopened.evaluate("$('.folder-submit').click()");
    await waitFolder("$('#cleanup-confirm').open");
    await reopened.evaluate("$('#cleanup-confirm [value=delete]').click()");
  };
  await confirmCleanup();
  const cleanError = "document.querySelector('#watch-folders .watch-folder-state').textContent.includes('请重新确认')";
  for (let i = 0; i < 30 && !await reopened.evaluate(cleanError); i++) await delay(100);
  assert.equal(await reopened.evaluate(cleanError), true);
  assert.equal(await readFile(trailing, 'utf8'), 'exact Windows name');
  assert.ok((await stat(customerFolder)).isDirectory());
  await reopened.evaluate("document.querySelector('.folder-cancel').click()");
  assert.equal(await reopened.evaluate(cleanClosed), true);
  await reopened.evaluate(cleanButton + '.click()');
  await waitFolder(cleanReady);
  await confirmCleanup();
  await waitFolder(cleanDone);
  await assert.rejects(readFile(cleanedTask.report), { code: 'ENOENT' });
  await assert.rejects(readFile(trailing), { code: 'ENOENT' });
  await assert.rejects(stat(customerFolder), { code: 'ENOENT' });
  assert.ok((await stat(unrelatedFolder)).isDirectory());
  if (previousHistory) await writeFile(downloadHistory, previousHistory);
  else await unlink(downloadHistory);
  results.push('手动清理默认选中已登记的空客户目录，清单变化则整批停止，保留无关空目录');
  assert.ok(await readFile(cleanSource));
  assert.ok(await readFile(unprocessed));
  await reopened.evaluate(cleanButton + '.click()');
  await waitFolder(cleanReady);
  assert.equal(await reopened.evaluate("document.querySelector('.folder-submit').disabled && !document.querySelector('[data-category=results]')"), true);
  await reopened.evaluate("document.querySelector('[data-category=sources]').click()");
  await confirmCleanup();
  await waitFolder(cleanDone);
  await assert.rejects(readFile(cleanSource), { code: 'ENOENT' });
  await assert.rejects(readFile(unprocessed), { code: 'ENOENT' });
  assert.deepEqual(await readFile(beyond),await readFile(good));
  results.push('真实目录清理尾点与同名文件，变化后拒绝执行，取消关闭并恢复焦点，按类别清理');
  await main.evaluate(command('config', { config: { watch_dirs: [], monitor_enabled: true } }));
  const monitoring = await verifyMonitoring(main, reopened);
  reopened.ws.close();
  const children = JSON.parse(execFileSync('powershell.exe', ['-NoProfile', '-Command', `Get-CimInstance Win32_Process -Filter 'ParentProcessId = ${child.pid}' | Select-Object -ExpandProperty Name | ConvertTo-Json -Compress`], { windowsHide: true, encoding: 'utf8' }) || '[]');
  const processNames = Array.isArray(children) ? children : [children];
  assert.ok(processNames.every(name => !/^(go|ugreen-diag-core).*\.exe$/i.test(name)));
  results.push(`已检查运行子进程：${processNames.join(', ')}`);
  await close(main); settings.ws.close(); logs.ws.close();
  results.push('正常关闭真实进程，已等待 Rust worker 结束');
  await copyFile(good, join(monitoring.root, 'diag_停机期间新增.tgz'));
  launch(); const restored = await connect();
  const restartedPlacement = await verifyWindowCenter(restored, '主窗口重新启动');
  const history = await restored.evaluate(command('snapshot'));
  assert.deepEqual(history.config.ticket_excluded_shifts, ['A1', 'C']);
  assert.equal(history.config.cloud_serial_history_limit, 0);
  assert.equal((await restored.evaluate("window.__TAURI__.core.invoke('decode_account', {action:'state'})")).remember, false);
  assert.equal(history.tasks.length, monitoring.count); assert.ok(history.tasks.every(t => t.historical));
  await waitSnapshot(restored, s => s.monitor.folders[0]?.state === 'ready'); await delay(2400);
  assert.equal((await restored.evaluate(command('snapshot'))).tasks.length, monitoring.count);
  const historyTimes = await restored.evaluate("[...document.querySelectorAll('.task .task-time')].map(time => time.textContent)");
  assert.ok(historyTimes.length && historyTimes.every(time => /^· [0-9]{2}-[0-9]{2} [0-9]{2}:[0-9]{2}$/.test(time)));
  await restored.screenshot('05-restored.png');
  results.push('真实程序重启后主窗口仍居中，恢复历史，不重排队，停机期间新增包也先登记');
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
  assert.equal(await afterCancel.evaluate("document.querySelectorAll('.task-duration[data-running]').length"), 0);
  await afterCancel.screenshot('08-interrupted-restored.png'); await close(afterCancel);
  results.push('真实任务运行中关闭：等待 Rust worker 取消，重启恢复为中断且不重新入队');
  const shellInput = join(output, 'diag_shell_test.tgz');
  await copyFile(good, shellInput);
  launch(['--silent']); const silent = await connect(); const silentBall = await connect('ball');
  for (let i = 0; i < 30 && !(await silentBall.evaluate("window.__TAURI__.window.getCurrentWindow().isVisible()")); i++) await delay(100);
  assert.equal(await silent.evaluate("window.__TAURI__.window.getCurrentWindow().isVisible()"), false);
  assert.equal(await silentBall.evaluate("window.__TAURI__.window.getCurrentWindow().isVisible()"), true);
  assert.deepEqual(await silentBall.evaluate("window.__TAURI__.window.getCurrentWindow().outerPosition().then(p => [p.x,p.y])"), [moved.x, moved.y]);
  const overlayPages = async () => (await (await fetch(`http://127.0.0.1:${port}/json/list`)).json())
    .filter(page => page.type === 'page' && /\/(ball[^/]*|ticket-[^/]*)\.html$/.test(page.url));
  assert.deepEqual((await overlayPages()).map(page => new URL(page.url).pathname), ['/ball.html']);
  await silent.evaluate(command('config', {config:{floating_ball:false}}));
  for (let i = 0; i < 60 && (await overlayPages()).length; i++) await delay(50);
  assert.equal((await overlayPages()).length, 0, '关闭悬浮球应释放所属 WebView');
  const alertInput = join(output, 'diag_ball_alert.tgz');
  await copyFile(bad, alertInput);
  const [alertId] = await silent.evaluate(command('enqueue', {paths:[alertInput]}));
  await waitSnapshot(silent, state => state.tasks.some(task => task.id === alertId && task.state === 'failed'));
  await silent.evaluate(command('config', {config:{floating_ball:true}}));
  const rebuilt = await connect('ball');
  const restoredAlert = `initialized && visible && failedTasks.has(${JSON.stringify(alertId)}) && requested === 'warning'`;
  for (let i = 0; i < 60 && !await rebuilt.evaluate(restoredAlert); i++) await delay(50);
  assert.equal(await rebuilt.evaluate(restoredAlert), true, '重新开启应恢复托盘仍有效的坏包提醒');
  assert.deepEqual(await rebuilt.evaluate('window.__TAURI__.window.getCurrentWindow().outerPosition().then(p => [p.x,p.y])'), [moved.x, moved.y]);
  results.push('静默启动按需创建悬浮层，关闭释放并可恢复位置');
  await verifyTicketPanels(rebuilt);
  rebuilt.ws.close();
  await close(silent); silentBall.ws.close();
  launch(['--shell-archive', shellInput]); const shell = await connect();
  const archiveReady = "document.querySelector('dialog[open] .file-confirm:not(:disabled)')?.textContent === '归档'";
  for (let i = 0; i < 100 && !(await shell.evaluate(archiveReady)); i++) await delay(100);
  assert.ok(await shell.evaluate(archiveReady), JSON.stringify(await shell.evaluate(`({
    archiveDirectory: config.archive_dir,
    feedback: $('#feedback-text').textContent,
    dialog: document.querySelector('dialog').open,
    status: document.querySelector('.file-status').textContent,
    confirm: document.querySelector('.file-confirm').textContent
  })`)));
  assert.equal(await shell.evaluate("document.querySelector('.file-confirm').disabled"), false);
  assert.ok(await readFile(shellInput));
  await shell.evaluate("document.querySelector('.file-cancel').click()");
  assert.ok(await readFile(shellInput));
  await close(shell);
  results.push('实际静默启动显示悬浮球、重启恢复坐标，模拟资源管理器参数进入归档确认并可取消');
  launch(['--shell-analyze', shellInput]); const shellAnalyze = await connect();
  await waitSnapshot(shellAnalyze, s => s.tasks.some(t => t.source === shellInput && t.state === 'succeeded'));
  assert.equal(await shellAnalyze.evaluate('window.__TAURI__.window.getCurrentWindow().isVisible()'), false);
  results.push('模拟 Explorer 参数触发真实后台分析，主窗口保持隐藏');
  const expireRoot = join(output, 'expire');
  await mkdir(expireRoot);
  const aged = join(expireRoot, 'diag_aged.tgz');
  const recent = join(expireRoot, 'diag_recent.tgz');
  await copyFile(good, aged);
  await copyFile(good, recent);
  await shellAnalyze.evaluate(command('config', { config: { watch_dirs: [expireRoot], monitor_enabled: false, cleanup_enabled: true, retention_days: 3 } }));
  const expireIds = await shellAnalyze.evaluate(command('enqueue', { paths: [aged, recent] }));
  const expireState = await waitSnapshot(shellAnalyze, s => expireIds.every(id => s.tasks.some(t => t.id === id && t.state === 'succeeded')));
  const [agedTask, recentTask] = expireIds.map(id => expireState.tasks.find(t => t.id === id));
  await close(shellAnalyze);
  const historyPath = join(output, 'data', 'rust-session.json');
  const syntheticDocument = join(expireRoot, 'SYNTHETIC0000001.txt');
  await writeFile(syntheticDocument, 'https://api-zh.ugnas.com/api/system/v1/ua/temp/flashing/downloadUrl?sn=SYNTHETIC0000001&tokenId=synthetic-only');
  seedDocument(historyPath, syntheticDocument);
  // 保留历史中的 64 位 Windows 文件身份和时间戳，避免 JSON.parse 转为双精度。
  execFileSync('python', ['-c', `import json, sys
from pathlib import Path
path = Path(sys.argv[1])
session = json.loads(path.read_text(encoding='utf-8'))
next(task for task in session['tasks'] if task['id'] == sys.argv[2])['time'] -= 4 * 86400000
path.write_text(json.dumps(session, ensure_ascii=False), encoding='utf-8')
`, historyPath, agedTask.id]);
  await writeFile(join(output, 'data', 'tauri-proadmin-recent-serials.json'), JSON.stringify(
    Array.from({ length: 7 }, (_, index) => 'SYNTHETIC-NAS-' + (index + 1))));
  const mobileId = 'synthetic-needs-decode-login';
  await writeFile(join(output, 'data', 'tauri-proadmin-downloads.json'), JSON.stringify({
    [mobileId]: { log: {id: mobileId, serial:'SYNTHETIC-MOBILE', file_path:'pending.zip', name:'pending.zip', kind:'client', label:'iOS', created:'2026-10-05 10:00:00'},
      root: output, source:'', stage:'授权已过期', error:'', received:0, core:false }
  }));
  await seedFailedPhones();
  launch(); const expired = await connect();
  await waitSnapshot(expired, s => s.documents?.some(document => document.id === 'document-synthetic-runtime')
    && !s.cleanup_schedule.checking && !s.tasks.some(task => task.id === agedTask.id));
  await verifyFailedPhones(expired);
  const documentUI = await expired.evaluate(`(async () => {
    const until = performance.now() + 3000;
    const row = () => document.getElementById('task-document-synthetic-runtime');
    while (!row() && performance.now() < until) await new Promise(r => setTimeout(r, 30));
    row().querySelector('[data-action=more]').click();
    const menu = $('#task-menu').textContent;
    closeTaskMenu();
    const task = listTasks().find(isDocument);
    const details = await request('document_details', {id:task.id});
    return {name:row().querySelector('.task-name').textContent, meta:row().querySelector('.task-meta').textContent,
      menu, primary:primaryTaskAction(task).label, group:taskGroup(task), path:details.path};
  })()`);
  assert.equal(documentUI.name, 'SYNTHETIC0000001.txt');
  assert.match(documentUI.meta, /刷机包链接文档/);
  assert.match(documentUI.meta, /SYNTHETIC0000001/);
  assert.match(documentUI.menu, /打开 TXT 文档.*定位文档.*复制文档路径/);
  assert.doesNotMatch(documentUI.menu, /重新分析|解密|归档|打开报告|解压/);
  assert.equal(documentUI.primary, '打开 TXT 文档');
  assert.equal(documentUI.group, 'document:document-synthetic-runtime');
  assert.equal(documentUI.path, syntheticDocument);
  results.push('隔离真实程序恢复独立文档，设备/客户/类型正确，菜单和主操作不落入日志分析、解压或归档');
  await waitSnapshot(expired, s => s.tasks.some(t => t.id === recentTask.id) && !s.tasks.some(t => t.id === agedTask.id));
  await assert.rejects(readFile(agedTask.report), { code: 'ENOENT' });
  for (const file of [aged, recent, recentTask.report]) assert.ok(await readFile(file));
  const mobileRow = `document.getElementById(${JSON.stringify('task-cloud-' + mobileId)})`;
  for (let i = 0; i < 60 && !await expired.evaluate(`Boolean(${mobileRow})`); i++) await delay(50);
  assert.ok(await expired.evaluate(`Boolean(${mobileRow})`), '历史数据加载后应显示等待授权的任务');
  assert.deepEqual(await expired.evaluate(`[ ${mobileRow}.querySelector('.state').textContent,
    ${mobileRow}.querySelector('.task-login').textContent ]`), ['授权已过期', '登录']);
  assert.equal((await (await fetch(`http://127.0.0.1:${port}/json/list`)).json()).some(target => target.url.includes('/decode/index.html')), false);
  await expired.evaluate(`${mobileRow}.querySelector('.task-login').click()`);
  for (let i = 0; i < 60 && !await expired.evaluate("$('#feedback-text').textContent.includes('隔离预览禁用正式解密授权')"); i++) await delay(50);
  assert.match(await expired.evaluate("$('#feedback-text').textContent"), /隔离预览禁用正式解密授权/);
  const toastLayout = await expired.evaluate(`(() => {
    const bounds = () => $('#drop-area').getBoundingClientRect().toJSON();
    const before = bounds();
    const popup = $('#feedback');
    const shownBefore = popup.matches(':popover-open');
    const toastBounds = popup.getBoundingClientRect();
    const centered = Math.abs(toastBounds.left + toastBounds.width / 2 - innerWidth / 2) <= 1;
    const upper = toastBounds.top >= $('.titlebar').getBoundingClientRect().bottom && toastBounds.top < innerHeight / 3;
    document.querySelector('.toast-dismiss').click();
    return { before, after: bounds(), shownBefore, centered, upper, shownAfter: popup.matches(':popover-open') };
  })()`);
  assert.equal(toastLayout.shownBefore && toastLayout.centered && toastLayout.upper, true, JSON.stringify(toastLayout));
  assert.equal(toastLayout.shownAfter, false);
  assert.deepEqual(toastLayout.before, toastLayout.after);
  await expired.evaluate("feedback('已请求扫描。')");
  await expired.screenshot('main-toast.png');
  await expired.evaluate("$('.toast-dismiss').click()");
  results.push('主窗操作反馈使用可关闭的 Toast，显示与关闭时任务区尺寸一致');
  assert.equal(await expired.evaluate(`${mobileRow}.querySelector('.state').textContent`), '授权已过期');
  results.push('真实主列表重启恢复待授权解密任务，只在点击登录后调用授权入口，隔离模式保留任务');
  const customerRoot = join(output, '日志收集');
  const alternateRoot = join(output, '测试下载目录_' + '较长的中文文件夹名称'.repeat(7), '客户日志');
  const missingRoot = join(output, '模拟已拔出的下载目录');
  await mkdir(customerRoot);
  await mkdir(alternateRoot, { recursive: true });
  await mkdir(missingRoot);
  await expired.evaluate(command('config', { config: {
    watch_dirs: [customerRoot, alternateRoot, missingRoot], cloud_download_dir: customerRoot, monitor_enabled: false, cleanup_enabled: false,
    // 隔离验收使用合成序列号，避免读取操作者的剪贴板。
    cloud_serial_history_limit: 7, cloud_auto_clipboard: false
  } }));
  await rmdir(missingRoot);
  await expired.evaluate("window.__TAURI__.core.invoke('open_cloud', {serial:null})");
  const cloud = await connect('cloud');
  const cloudPlacement = await verifyWindowCenter(cloud, '首次打开云端日志');
  const cloudReady = "document.querySelector('#download-path').textContent.length && document.activeElement.id === 'serial'";
  for (let i = 0; i < 60 && !await cloud.evaluate(cloudReady); i++) await delay(50);
  assert.equal(await cloud.evaluate(cloudReady), true);
  for (let i = 0; i < 100 && !await cloud.evaluate('!layoutWriting && !layoutFrame && !layoutPending'); i++) await delay(50);
  const loginHeight = await cloud.evaluate('innerHeight');
  assert.ok(loginHeight >= 120 && loginHeight < 180, String(loginHeight));
  assert.deepEqual(await cloud.evaluate("({width: innerWidth, sameHeight: $('#serial').offsetHeight === $('#customer').offsetHeight})"),
    { width: 480, sameHeight: true });
  assert.equal(await cloud.evaluate("!$('#cloud-login-row').hidden && $('#cloud-login-row').textContent === '登录日志平台后即可查询和下载日志。'"), true);
  const pathAligned = `(() => {
    const title = $('.titlebar h1').getBoundingClientRect();
    const path = $('#download-path').getBoundingClientRect();
    const close = $('#close').getBoundingClientRect();
    return Math.abs(title.bottom - path.bottom) <= 3
      && path.left >= title.right && path.left - title.right <= 12 && path.right <= close.left;
  })()`;
  assert.equal(await cloud.evaluate(pathAligned), true);
  const bottomInset = await cloud.evaluate("innerHeight - $('#cloud-selection').getBoundingClientRect().bottom");
  assert.ok(bottomInset >= 5 && bottomInset <= 8, String(bottomInset));
  await cloud.evaluate(`(() => {
    window.cloudPathFixture = platform;
    const directory = ${JSON.stringify('C:\\测试\\Downloads')};
    platformState({ ...platform, directory, watch_dirs: [directory] });
  })()`);
  assert.equal(await cloud.evaluate("$('#download-path').textContent"), 'C:\\测试\\Downloads');
  assert.equal(await cloud.evaluate(pathAligned), true);
  await cloud.screenshot('53-cloud-compact-short-path.png');
  if (process.env.NASDIAG_NATIVE_CLOUD_DRAG_TEST === '1') {
    await verifyCloudTitlebarDrag(cloud);
    await expired.evaluate("window.__TAURI__.core.invoke('open_cloud', {serial:null})");
  }
  await cloud.evaluate('platformState(window.cloudPathFixture); delete window.cloudPathFixture');
  await cloud.evaluate("input.value = 'SYNTHETIC-DIRECTORY'; customer.value = '客户A'; customer.dispatchEvent(new Event('input')); picks.add('existing-draft'); $('#folder').focus()");
  const cloudKey = async (key, windowsVirtualKeyCode) => {
    for (const eventType of ['keyDown', 'keyUp']) {
      await cloud.send('Input.dispatchKeyEvent', { type:eventType, key, code:key, windowsVirtualKeyCode });
    }
  };
  const menuHeight = await cloud.evaluate('innerHeight');
  await cloudKey('ArrowDown', 40);
  assert.deepEqual(await cloud.evaluate("[innerHeight, $('#cloud-directory-menu').matches(':popover-open'), document.activeElement.getAttribute('aria-checked')]"),
    [menuHeight, true, 'true']);
  await cloud.screenshot('55-cloud-download-directory-menu.png');
  await cloudKey('ArrowDown', 40);
  await cloudKey('Enter', 13);
  await waitSnapshot(cloud, s => s.config.cloud_download_dir === alternateRoot);
  const draft = await cloud.evaluate("[input.value, customer.value, type.value, [...picks], $('#folder').dataset.hint, $('#download-path').textContent]");
  assert.deepEqual(draft.slice(0, 5), ['SYNTHETIC-DIRECTORY', '客户A', '', ['existing-draft'], join(alternateRoot, '客户A')]);
  assert.match(draft[5], /^[A-Za-z]:\\.*….*客户A$/);
  await expired.evaluate("document.getElementById('settings').click()");
  const syncedSettings = await connect('settings');
  await syncedSettings.evaluate("document.querySelector('[data-tab=cloud]').click()");
  for (let i = 0; i < 100 && await syncedSettings.evaluate("$('#cloud-path').textContent") !== alternateRoot; i++) await delay(50);
  assert.equal(await syncedSettings.evaluate("$('#cloud-path').textContent"), alternateRoot);
  await syncedSettings.evaluate(`save(${JSON.stringify({ cloud_download_dir: customerRoot })})`);
  assert.equal(await cloud.evaluate("$('#folder').dataset.hint"), join(customerRoot, '客户A'));
  await syncedSettings.evaluate("$('#close').click()");
  await cloud.evaluate("$('#folder').click()");
  await cloudKey('End', 35);
  await cloudKey('Enter', 13);
  for (let i = 0; i < 60 && !await cloud.evaluate("$('#cloud-message').textContent"); i++) await delay(50);
  assert.match(await cloud.evaluate("$('#cloud-message').textContent"), /无法|监控文件夹/);
  assert.equal((await cloud.evaluate(command('snapshot'))).config.cloud_download_dir, customerRoot);
  await cloud.evaluate("message(); picks.clear(); input.value = ''; customer.value = ''; updatePath(); $('#folder').click()");
  await cloudKey('Escape', 27);
  assert.equal(await cloud.evaluate("!$('#cloud-directory-menu').matches(':popover-open') && document.activeElement === $('#folder')"), true);
  await cloud.evaluate("$('#folder').click()");
  await cloud.send('Input.dispatchMouseEvent', { type:'mousePressed', button:'left', clickCount:1, x:25, y:45 });
  await cloud.send('Input.dispatchMouseEvent', { type:'mouseReleased', button:'left', clickCount:1, x:25, y:45 });
  assert.equal(await cloud.evaluate("$('#cloud-directory-menu').matches(':popover-open')"), false);
  results.push('真实云端路径下拉保持窗口高度，键盘选择保存后与设置互相同步，保留查询草稿，失效路径由 Rust 拒绝');
  await cloud.evaluate("input.value = 'SYNTHETIC-SN'; input.dispatchEvent(new Event('input'))");
  for (let i = 0; i < 60 && await cloud.evaluate('innerHeight') <= loginHeight; i++) await delay(50);
  assert.ok(await cloud.evaluate(`innerHeight > ${loginHeight} && !$('#filters').hidden`));
  await cloud.evaluate("input.value = ''; input.dispatchEvent(new Event('input'))");
  // 原生 fit_cloud_height 对 1 物理像素差不重排，避免缩放舍入造成来回抖动。
  for (let i = 0; i < 60 && !await cloud.evaluate(`Math.abs(innerHeight - ${loginHeight}) * devicePixelRatio <= 1`); i++) await delay(50);
  assert.ok(await cloud.evaluate(`Math.abs(innerHeight - ${loginHeight}) * devicePixelRatio <= 1 && $('#filters').hidden`), JSON.stringify(await cloud.evaluate(`({height:innerHeight,initial:${loginHeight},filtersHidden:$('#filters').hidden,layoutWriting,layoutPending})`)));
  await cloud.send('Emulation.setEmulatedMedia', { features: [{name:'prefers-color-scheme', value:'dark'}] });
  await verifyDefaultBackground(cloud, await expired.evaluate(hasMaterial));
  await cloud.send('Emulation.setEmulatedMedia', { features: [] });
  assert.equal(await cloud.evaluate("$('#folder').dataset.hint"), customerRoot);
  assert.equal(await cloud.evaluate("type.value"), '');
  assert.equal(await cloud.evaluate("!recentToggle.hidden && recent.hidden"), true);
  await cloud.evaluate("input.click()");
  assert.equal(await cloud.evaluate("recent.hidden"), true);
  const cloudTargets = await (await fetch(`http://127.0.0.1:${port}/json/list`)).json();
  assert.ok(!cloudTargets.some(target => target.url.endsWith('/cloud-history.html')));
  await cloud.evaluate("input.value = platform.recent[0]; input.dispatchEvent(new Event('input'))");
  for (let i = 0; i < 60 && await cloud.evaluate('innerHeight') <= loginHeight; i++) await delay(50);
  assert.ok(await cloud.evaluate(`innerHeight > ${loginHeight}`));
  await cloud.evaluate("window.historyTestHeight = innerHeight; recentToggle.click()");
  const cloudHistory = await connect('cloud-history');
  await cloudHistory.evaluate('window.nasdiagThemeReady');
  assert.equal(await cloudHistory.evaluate(hasMaterial), await cloud.evaluate(hasMaterial));
  if (await cloudHistory.evaluate(hasMaterial)) await verifyContinuousMaterial(cloudHistory);
  const visibleHistory = "window.__TAURI__.window.getCurrentWindow().isVisible()";
  for (let i = 0; i < 80 && !await cloudHistory.evaluate(visibleHistory); i++) await delay(50);
  assert.equal(await cloudHistory.evaluate(visibleHistory), true);
  assert.equal(await cloud.evaluate("innerHeight === historyTestHeight && document.activeElement === input"), true);
  assert.equal(await cloudHistory.evaluate(`(() => {
    const list = document.querySelector('#history-items');
    return list.children.length === 7 && list.clientHeight <= 142 && list.scrollHeight > list.clientHeight;
  })()`), true);
  await cloud.evaluate("input.dispatchEvent(new CompositionEvent('compositionstart')); input.value = 'NAS-7'; input.dispatchEvent(new InputEvent('input', {isComposing:true}))");
  assert.equal(await cloudHistory.evaluate("document.querySelector('#history-items').children.length"), 7);
  await cloud.evaluate("input.dispatchEvent(new CompositionEvent('compositionend'))");
  for (let i = 0; i < 60 && await cloudHistory.evaluate("document.querySelector('#history-items').children.length") !== 1; i++) await delay(50);
  assert.match(await cloudHistory.evaluate("document.querySelector('#history-items').textContent"), /NAS-7/);
  await cloud.evaluate("input.dispatchEvent(new KeyboardEvent('keydown', {key:'Escape'})); input.value = platform.recent[0]; input.dispatchEvent(new KeyboardEvent('keydown', {key:'ArrowDown'}))");
  for (let i = 0; i < 60 && await cloudHistory.evaluate("document.querySelector('#history-items').children.length") !== 7; i++) await delay(50);
  assert.equal(await cloudHistory.evaluate("document.querySelector('#history-items').children.length"), 7);
  const historyGeometry = await cloud.evaluate(`(async () => {
    const { getCurrentWindow, currentMonitor } = window.__TAURI__.window;
    const origin = await getCurrentWindow().innerPosition();
    const { workArea } = await currentMonitor();
    const { left, top, width, height } = input.getBoundingClientRect();
    return { origin, workArea, anchor: [left, top, width, height].map(value => Math.round(value * devicePixelRatio)),
      gap: Math.round(3 * devicePixelRatio) };
  })()`);
  const readHistoryBounds = () => cloudHistory.evaluate(`(async () => {
    const window = __TAURI__.window.getCurrentWindow();
    return { position: await window.outerPosition(), size: await window.outerSize() };
  })()`);
  const historyBounds = await readHistoryBounds();
  assert.equal(historyBounds.position.x, historyGeometry.origin.x + historyGeometry.anchor[0]);
  assert.equal(historyBounds.size.width, historyGeometry.anchor[2]);
  await cloudHistory.screenshot('46-cloud-recent.png');
  const { origin: historyOrigin, workArea, gap, anchor } = historyGeometry;
  const edgeTop = workArea.position.y + workArea.size.height - anchor[3] - gap - 1;
  await cloud.evaluate(`request('history_layout', { visible: true,
    anchor: ${JSON.stringify([anchor[0], edgeTop - historyOrigin.y, ...anchor.slice(2)])}, rows: 5 })`);
  const flipped = await readHistoryBounds();
  assert.equal(flipped.position.y + flipped.size.height + gap, edgeTop);
  assert.equal(await cloud.evaluate("innerHeight === historyTestHeight && document.activeElement === input"), true);
  results.push('真实 Windows 历史下拉贴合输入框并保持焦点和窗口尺寸，模拟靠近屏幕底部的锚点验证原生窗口向上翻转');
  await cloud.evaluate("input.dispatchEvent(new KeyboardEvent('keydown', {key:'Escape'}))");
  assert.equal(await cloud.evaluate("recent.hidden && document.activeElement === input"), true);
  if (process.env.NASDIAG_NATIVE_HISTORY_TEST === '1') {
    const waitVisible = async (wanted) => {
      for (let i = 0; i < 60 && await cloudHistory.evaluate(visibleHistory) !== wanted; i++) await delay(50);
      assert.equal(await cloudHistory.evaluate(visibleHistory), wanted);
    };
    await waitVisible(false);
    assert.equal(await cloud.evaluate("request('history_foreground')"), true, '云端日志需要处于 Windows 前台');
    await nativeClick(cloud, '#recent-toggle');
    await waitVisible(true);
    await nativeClick(cloud, '#recent-toggle');
    await waitVisible(false);
    await nativeClick(cloud, '#recent-toggle');
    await waitVisible(true);
    const expectedSerial = await cloudHistory.evaluate("document.querySelector('#history-items button').textContent");
    await nativeClick(cloudHistory, '#history-items button');
    await waitVisible(false);
    assert.equal(await cloud.evaluate('input.value'), expectedSerial);
    assert.equal(await cloud.evaluate('document.activeElement === input'), true);
    await cloud.evaluate("input.value = ''; input.dispatchEvent(new Event('input'))");
    results.push('Windows 原生鼠标连续开关历史下拉，点击历史项后回填并恢复输入焦点');
  }
  const cloudFlow = await cloud.evaluate(`(async () => {
    const original = request;
    const actions = [];
    let finishQuery;
    request = (action, args) => {
      if (['window_layout','history_layout'].includes(action)) return original(action, args);
      actions.push([action, args]);
      if (action === 'query') return new Promise(resolve => { finishQuery = resolve; });
      if (action === 'start' || action === 'latest') return Promise.resolve({queued:0, existing:[{id:'firmware',path:'synthetic.tgz'}]});
      throw new Error('Unexpected action: ' + action);
    };
    const key = (key, extra = {}) => input.dispatchEvent(new KeyboardEvent('keydown', {key, ...extra}));
    const wait = () => new Promise(resolve => setTimeout(resolve, 10));
    try {
      key('ArrowDown');
      key('Enter', {isComposing:true});
      const composingDidNotSelect = actions.length === 0 && !recent.hidden;
      key('Enter');
      const selectionOnlyQueried = actions.length === 1 && actions[0][0] === 'query' && recent.hidden;
      key('Enter');
      finishQuery({epoch:4,rows:[]});
      await wait();
      const empty = $('#cloud-message').textContent;
      const noDownload = actions.length === 1 && input.value === 'SYNTHETIC-NAS-1';
      type.value = 'client';
      type.dispatchEvent(new Event('change'));
      finishQuery({epoch:5,rows:[
        {firmware:false,log:{id:'pc',kind:'client',name:'client.zip',label:'Windows',created:''}},
        {firmware:false,log:{id:'ios',kind:'client',name:'mobile.zip',label:'iOS',created:''}}
      ]});
      await wait();
      key('Enter');
      await wait();
      const client = actions.at(-1);
      document.querySelectorAll('#cloud-rows input')[1].click();
      key('Enter');
      await wait();
      const chosen = actions.at(-1);
      if (chosen[0] !== 'start' || chosen[1].ids.join() !== 'ios') throw new Error('Enter 未下载勾选的客户端日志');
      type.value = 'player';
      type.dispatchEvent(new Event('change'));
      key('Enter');
      finishQuery({epoch:7,rows:[{firmware:false,log:{id:'video',kind:'player',name:'player.zip',label:'播放器',created:''}}]});
      await wait();
      const player = actions.at(-1);
      type.value = '';
      type.dispatchEvent(new Event('change'));
      finishQuery({epoch:6,rows:[{firmware:true,log:{id:'firmware',name:'synthetic.tgz',label:'固件',created:''}}]});
      await wait();
      key('Enter');
      await wait();
      const latest = actions.at(-1);
      return {composingDidNotSelect, selectionOnlyQueried, empty, noDownload,
        client: [client[0], client[1].epoch, client[1].ids], player: [player[0], player[1].epoch, player[1].ids],
        latest: [latest[0], latest[1].epoch, latest[1].type]};
    } finally {
      request = original;
      input.value = '';
      input.dispatchEvent(new Event('input'));
    }
  })()`);
  assert.deepEqual(cloudFlow, {
    composingDidNotSelect: true, selectionOnlyQueried: true, empty: '下载失败：当前条件下没有日志。',
    noDownload: true, client: ['start', 5, ['pc']], player: ['start', 7, ['video']], latest: ['latest', 6, '']
  });
  results.push('真实 WebView 验证历史下拉和焦点。模拟云接口验证回车优先历史及勾选，其次下载筛选类型的最新日志，全部类型默认固件');
  const clipboardFlow = await cloud.evaluate(`(async () => {
    const original = request;
    const serials = ['SYNTHETIC0000001', 'SYNTHETIC0000002'];
    const queries = [];
    let candidates = serials, finish, cancelled = false;
    request = async (action, args) => {
      if (action === 'clipboard_serials') return candidates;
      if (action === 'query') {
        queries.push(args.serial);
        return new Promise(resolve => { finish = resolve; });
      }
      if (action === 'cancel_query') { cancelled = true; return; }
      return original(action, args);
    };
    try {
      $('#clear-serial').click();
      await readClipboard(true);
      const choices = suggestions.map(item => item.textContent);
      suggestions[1].click();
      candidates = [serials[1]];
      await readClipboard(false);
      customer.value = '合成客户';
      const query = runningQuery.promise;
      $('#clear-serial').click();
      finish({ rows: [], epoch: 1 });
      await query;
      return { choices, queries, cancelled, cleared: !input.value && !customer.value && !queryResult
        && !picks.size && $('#filters').hidden && $('#clear-serial').hidden };
    } finally { request = original; }
  })()`);
  assert.deepEqual(clipboardFlow, { choices: ['SYNTHETIC0000001', 'SYNTHETIC0000002'],
    queries: ['SYNTHETIC0000002'], cancelled: true, cleared: true });
  const flashingFlow = await cloud.evaluate(`(async () => {
    const original = request;
    const actions = [];
    let generations = 0;
    request = async (action, args = {}) => {
      if (['window_layout','history_layout'].includes(action)) return original(action, args);
      actions.push(action);
      if (action === 'flashing_prepare' || action === 'flashing_retarget') return {id:1, serial:args.serial, path:'synthetic.txt', overwrite:false};
      if (action === 'flashing_execute') { generations++; return {pending_save:true,id:1,serial:'SYNTHETIC0000001',error:'合成磁盘写入失败'}; }
      if (action === 'flashing_save') return {saved:true};
      if (action === 'flashing_discard') return true;
      throw new Error('Unexpected action: ' + action);
    };
    try {
      input.value = 'SYNTHETIC0000001'; rows=[]; picks.clear(); renderRows();
      const before = [!$('#cloud-selection').hidden, $('#cloud-selection-controls').hidden, !$('#generate-flashing').disabled, $('#download').disabled];
      await generateFlashing();
      const retry = $('#generate-flashing').textContent;
      customer.value = '换目录重试客户';
      await generateFlashing();
      return {before,retry,generations,actions,done:flashingIntent === null};
    } finally {
      request = original;
      flashingIntent = null; flashingBusy = flashingLogin = false;
      input.value = customer.value = ''; selection();
    }
  })()`);
  assert.deepEqual(flashingFlow, {before:[true,true,true,true],retry:'重试保存',generations:1,
    actions:['flashing_prepare','flashing_execute','flashing_retarget','flashing_save'],done:true});
  await assert.rejects(cloud.evaluate("request('flashing_prepare', {serial:'SYNTHETIC0000001',root:platform.directory,customer:''})"), /隔离预览禁用生产白名单/);
  results.push('合成云接口验证无日志生成入口、保存失败原位重试且不再次生成；真实隔离程序拒绝生产白名单请求');
  const cloudLoginFlow = await cloud.evaluate(`(async () => {
    const originalRequest = request, initialPlatform = platform;
    const actions = [];
    request = async (action, args) => {
      if (['window_layout','history_layout'].includes(action)) return originalRequest(action, args);
      actions.push({action, args});
      if (action === 'query') {
        if (!platform.username) throw '日志平台授权已过期，请重新登录。';
        return {epoch:7, rows:[]};
      }
      if (action === 'login') return true;
      throw new Error('Unexpected action: ' + action);
    };
    try {
      input.value = 'SYNTHETIC-AUTH';
      customer.value = '验收客户';
      type.value = 'client';
      const args = filters();
      await queryLogs(args);
      const beforeLogin = [$('#cloud-login-row').textContent, $('#login').textContent, actions.length];
      $('#login').click();
      await window.__TAURI__.event.emit('cloud-auth-closed');
      const afterCancel = [input.value, customer.value, type.value, !$('#cloud-login-row').hidden];
      $('#login').click();
      platformState({...platform, username:'验收账号', expired:false});
      await runningQuery.promise;
      return {beforeLogin, afterCancel, actions:actions.map(entry => entry.action),
        sameFilters: Object.keys(args).every(key => actions.at(-1).args[key] === args[key])};
    } finally {
      request = originalRequest;
      input.value = customer.value = '';
      type.value = '';
      input.dispatchEvent(new Event('input'));
      platformState(initialPlatform);
    }
  })()`);
  assert.deepEqual(cloudLoginFlow, {
    beforeLogin:['登录已过期，重新登录后即可查询和下载日志。','重新登录',1],
    afterCancel:['SYNTHETIC-AUTH','验收客户','client',true],
    actions:['query','login','login','query'], sameFilters:true
  });
  results.push('模拟日志平台过期时显示状态，点击才请求授权，取消保留输入，再登录续接原查询');
  const supersededQuery = await cloud.evaluate(`(async () => {
    const original = request, pendingRequests = [], actions = [];
    const fixture = id => ({firmware:true,log:{id,name:id+'.tgz',label:'固件',created:''}});
    request = async (action, args) => {
      if (['window_layout', 'history_layout'].includes(action)) return original(action, args);
      actions.push({action,args});
      if (action === 'query') return new Promise(resolve => pendingRequests.push(resolve));
      if (action === 'cancel_query') return true;
      throw Error('Unexpected action: ' + action);
    };
    try {
      input.value = 'SUPERSEDED-NAS';
      type.value = '';
      const a = queryLogs(filters());
      const samePromise = a === queryLogs(filters());
      type.value = 'firmware';
      const b = queryLogs(filters());
      const previous = [fixture('new'), ...Array.from({length:8}, (_, i) => fixture('log-' + i))];
      pendingRequests[1]({epoch:12, rows:previous});
      await b;
      pendingRequests[0]({epoch:11, rows:[fixture('old')]});
      await a;
      const newestSurvived = queryResult.epoch === 12 && rows[0].log.id === 'new';
      $('#cloud-rows input').click();
      $('#cloud-rows').scrollTop = 100;
      const refresh = $('#refresh-query');
      refresh.click();
      const refreshing = refresh.disabled && !$('#query-progress').hidden && $('#download').disabled;
      refresh.click();
      pendingRequests[2]({epoch:13, rows:[fixture('uploaded'), ...previous]});
      await runningQuery.promise;
      const refreshed = actions[2].action === 'query' && queryKey(actions[2].args) === queryKey(actions[1].args)
        && !refresh.disabled && $('#cloud-rows').scrollTop === 0 && rows[0].log.id === 'uploaded'
        && picks.has('new') && picks.size === 1;
      input.value = 'SUPERSEDED-NAS-2';
      input.dispatchEvent(new Event('input'));
      const cancelRevision = actions.at(-1).args.revision;
      const c = queryLogs(filters());
      await window.__TAURI__.event.emit('cloud-closed');
      for (let i = 0; runningQuery && i < 30; i++) await new Promise(resolve => setTimeout(resolve,10));
      pendingRequests[3]({epoch:14, rows:[fixture('closed')]});
      await c;
      return {samePromise, newestSurvived, refreshing, refreshed, cancelled:actions[3].action === 'cancel_query',
        ordered:cancelRevision < actions[4].args.revision, closedRows:rows.length};
    } finally {
      request = original;
      input.value = '';
      input.dispatchEvent(new Event('input'));
      type.value = '';
    }
  })()`);
  assert.deepEqual(supersededQuery, {samePromise:true, newestSurvived:true, refreshing:true, refreshed:true, cancelled:true, ordered:true, closedRows:0});
  results.push('连续查询复用同条件，过期及关窗后的响应不会改写结果，取消与新查询按编号排序');
  const duplicateDownload = await cloud.evaluate(`(async () => {
    const original = request;
    const root = platform.directory;
    const oldPath = root + '/original.tgz';
    const fixtures = [false, true].map((firmware, index) => ({
      firmware, log: {id:String(index), name:index ? 'new.tgz' : 'original.tgz', label:'固件', created:''}
    }));
    const calls = [];
    request = async (action, args) => {
      if (['window_layout','history_layout'].includes(action)) return original(action,args);
      if (action === 'query') return {epoch:42, rows:fixtures};
      calls.push([action, args]);
      if (action === 'start') return {queued:Number(args.ids.includes('1')), existing:[{id:'0',path:oldPath}]};
      if (action === 'open_existing') return true;
      throw new Error('Unexpected action: ' + action);
    };
    try {
      input.value = 'SYNTHETIC-DUPLICATE';
      customer.value = '验收客户';
      updatePath();
      const pathPreview = $('#folder').dataset.hint;
      await queryLogs(filters());
      const selectionStates = [];
      const toggle = selector => {
        $('#cloud-rows ' + selector).click();
        selectionStates.push([picks.size, $('#all').indeterminate, $('#download').disabled]);
      };
      toggle('.cloud-log-name');
      toggle('.cloud-log-meta');
      toggle('input');
      await run('start', {ids:[...picks],epoch:42});
      const exclusive = [picks.size, input.readOnly, customer.readOnly, customer.value, $('#cloud-message').textContent];
      toggle('.cloud-existing');
      toggle('.cloud-log-choice');
      toggle('.cloud-log:last-child .cloud-log-name');
      const allSelected = $('#all').checked && !$('#all').indeterminate && $('#selection-summary').textContent === '2 份 · 已选 2';
      const firstRow = $('#cloud-rows').firstElementChild;
      $('#all').click();
      if (picks.size || firstRow.querySelector('input').checked) throw new Error('取消全选未同步到行');
      $('#all').click();
      if (firstRow !== $('#cloud-rows').firstElementChild || !firstRow.querySelector('input').checked) throw new Error('全选重建了云端行或未同步勾选');
      await run('start', {ids:[...picks],epoch:42});
      return {exclusive, pathPreview, selectionStates, allSelected, allowedAgain: !busy && !handingOff && !input.readOnly && !customer.readOnly,
        mixed:[picks.size, customer.value, $('#cloud-message').textContent], calls};
    } finally {
      request = original;
      input.value = customer.value = '';
      input.dispatchEvent(new Event('input'));
      updatePath();
    }
  })()`);
  assert.deepEqual(duplicateDownload.exclusive, [0, false, false, '验收客户', '日志已下载，可打开原保存目录。']);
  assert.equal(duplicateDownload.pathPreview, join(customerRoot, '验收客户'));
  assert.deepEqual(duplicateDownload.mixed, [0, '', '新日志已开始下载，已下载的日志可打开原保存目录。']);
  assert.equal(duplicateDownload.allowedAgain, true);
  assert.deepEqual(duplicateDownload.selectionStates, [[1,true,false],[0,false,true],[1,true,false],[0,false,true],[1,true,false],[2,false,false]]);
  assert.ok(duplicateDownload.allSelected);
  assert.deepEqual(duplicateDownload.calls.map(([action])=>action), ['start','open_existing','start']);
  assert.equal(duplicateDownload.calls[0][1].customer, '验收客户');
  results.push('模拟云端混合批次与全部重复，核对原位置入口、标题路径、取消勾选和控件恢复');
  await cloud.screenshot('40-cloud-default.png');
  await cloud.evaluate("$('#customer').focus()");
  await cloud.send('Input.insertText', { text: '客户A' });
  assert.equal(await cloud.evaluate("$('#folder').dataset.hint"), join(customerRoot, '客户A'));
  assert.ok(await cloud.evaluate("$('#download-path').scrollWidth <= $('#download-path').clientWidth"));
  assert.equal(await cloud.evaluate(pathAligned), true);
  assert.ok((await cloud.evaluate("$('#download-path').textContent")).endsWith('客户A'));
  await cloud.screenshot('41-cloud-customer.png');

  assert.equal(await cloud.evaluate(`(() => {
    $('#customer').dispatchEvent(new KeyboardEvent('keydown', { key:'Enter', isComposing:true, cancelable:true }));
    return document.activeElement.id;
  })()`), 'customer');
  await cloud.send('Input.dispatchKeyEvent', {type:'keyDown', key:'Enter', code:'Enter', windowsVirtualKeyCode:13});
  await cloud.send('Input.dispatchKeyEvent', {type:'keyUp', key:'Enter', code:'Enter', windowsVirtualKeyCode:13});
  assert.equal(await cloud.evaluate("document.activeElement.id"), 'serial');
  await cloud.evaluate("$('#close').click()");
  for (let i = 0; i < 60 && await cloud.evaluate("$('#customer').value"); i++) await delay(50);
  assert.equal(await cloud.evaluate("$('#customer').value"), '');
  await cloud.evaluate("new Promise(resolve => { const until = performance.now() + 3000; const timer = setInterval(() => { if ((!layoutWriting && !layoutFrame) || performance.now() > until) { clearInterval(timer); resolve(true); } }, 20); })");
  await expired.evaluate("window.__TAURI__.core.invoke('open_cloud', {serial:null})");
  const reopenedCloudPlacement = await verifyWindowCenter(cloud, '重新打开云端日志');
  await cloud.evaluate("$('#close').click()");
  results.push('云端日志首次打开及关闭重开均居中，运行日志首次显示居中');
  results.push('云端小窗宽 480，紧贴输入框和登录提示，验证路径、默认焦点、中文输入、Enter 和关闭后清空，输入法组合态用模拟事件');

  const groupEdges = await expired.evaluate(`(() => {
    const previous = tasks, transfers = cloudTransfers;
    const rows = ['a','b'].flatMap((serial, index) => ['固件','安卓'].map((log_type, i) => ({
      id: serial + i, source: serial + i + '.zip', serial, log_type, time: 10 - index, state: 'succeeded'
    })));
    tasks = new Map(rows.map(task => [task.id, task]));
    cloudTransfers = [];
    render();
    const groups = [...list.querySelectorAll('[data-group]')];
    const gap = groups[2].getBoundingClientRect().top - groups[1].getBoundingClientRect().bottom;
    const edges = groups.map(row => [row.hasAttribute('data-group-start'), row.hasAttribute('data-group-end')]);
    tasks = previous;
    cloudTransfers = transfers;
    render();
    return {gap, edges};
  })()`);
  assert.deepEqual(groupEdges.edges, [[true,false],[false,true],[true,false],[false,true]]);
  assert.ok(Math.abs(groupEdges.gap - 5) < 1, '相邻设备间距为 5 DIP');
  results.push('相邻设备组独立收口，组间隔 5 DIP');
  const platformGroup = await expired.evaluate(`(() => {
    const previous = tasks, transfers = cloudTransfers;
    const entry = (id, log_type, time, state = 'succeeded') => ({
      id, source: id + '.zip', serial: 'TEST000000000000', log_type, time, state
    });
    const phone = (id, prefix, time, state) => ({...entry(id, 'iOS', time, state),
      source: 'TEST000000000000_user_iPhone_' + prefix + '-abcd-1234-9876-0123456789ab_2026-12-05_17_37_14_Logs.zip'});
    const rows = [entry('firm','固件',5), entry('oldfirm','固件',1), entry('win','Windows',6),
      entry('oldwin','Windows',2,'failed'), phone('ios','12345678',8,'failed'),
      phone('older','12345678',3), phone('second','87654321',7)];
    tasks = new Map(rows.map(task => [task.id, task]));
    cloudTransfers = [];
    render();
    const ids = () => [...list.querySelectorAll('[data-group]')].map(row => row.dataset.id);
    const visible = ids();
    list.querySelector('[data-id=win] .history-failures').click();
    render();
    const expanded = ids();
    $('#selection').click();
    list.querySelector('[data-id=firm] .history-select').click();
    const selectedIds = batchSelection().map(task => task.id).sort();
    $('#selection').click();
    tasks = previous;
    cloudTransfers = transfers;
    render();
    return {visible, expanded, selectedIds};
  })()`);
  assert.deepEqual(platformGroup, {
    visible: ['firm','win','ios','second'], expanded: ['firm','win','oldwin','ios','second'],
    selectedIds: ['firm','ios','older','oldfirm','oldwin','second','win']
  });

  const customerGroup = await expired.evaluate(`(() => {
    const previous = tasks;
    const previousTransfers = cloudTransfers;
    cloudTransfers = [];
    const entry = (id, name, serial, log_type, customer, time) => ({
      id, source:name, serial, log_type, customer, time, state:'succeeded', report:'sample.html'
    });
    tasks = new Map(Object.entries({
      a1: entry('a1', 'diag_客户A_固件日志.tgz', 'SYNTHETIC-NAS-1', '固件', '客户A', 20000),
      a2: entry('a2', 'diag_客户A_客户端.zip', 'SYNTHETIC-NAS-2', 'Windows', '客户A', 18000),
      b1: entry('b1', 'diag_客户B_固件日志.tgz', 'SYNTHETIC-NAS-1', '固件', '客户B', 16000),
      n1: entry('n1', 'diag_未标记_固件日志.tgz', 'SYNTHETIC-NAS-1', '固件', '', 12000),
    }));
    window.restoreCustomerFixture = () => {
      tasks = previous;
      cloudTransfers = previousTransfers;
      changeFilter();
      render();
    };
    render();
    const count = list.querySelectorAll('.task').length;
    const toggle = list.querySelector('[data-id=a1] .history-toggle');
    const label = toggle.textContent;
    const row = toggle.closest('.task');
    const layout = () => [toggle.offsetLeft, row.querySelector('.task-name').offsetWidth, row.querySelector('.task-time').offsetWidth];
    const beforeHover = layout();
    row.dispatchEvent(new PointerEvent('pointerenter'));
    if (layout().some((value, i) => value !== beforeHover[i])) throw new Error('悬停改变了分组行的布局');
    row.dispatchEvent(new PointerEvent('pointerleave'));
    $('#selection').click();
    list.querySelector('[data-id=a1] .history-select').click();
    const selectedGroup = batchSelection().map(t => t.id).sort();
    list.querySelector('[data-id=a1] .history-select').click();
    if (selected.size) throw new Error('整组取消后仍有选择');
    $('#selection').click();
    list.querySelector('[data-id=a1] .history-toggle').click();
    return { count, label, selectedGroup, documentIndependent: !document.getElementById('task-document-synthetic-runtime').dataset.group,
      expanded: [...list.querySelectorAll('[data-group]')].map(row => row.dataset.id) };
  })()`);
  assert.deepEqual(customerGroup, { count: 3, label: '历史 2 份 ▸', selectedGroup: ['a1','b1','n1'], documentIndependent: true, expanded: ['a1','b1','n1'] });
  await expired.screenshot('42-customer-history.png');
  for (const opener of ["row.querySelector('[data-action=more]').click()", "row.dispatchEvent(new MouseEvent('contextmenu', {bubbles:true, clientX:150, clientY:144}))"]) {
    const expanded = await expired.evaluate(`(() => {
      const toggle = list.querySelector('[data-id=a1] .history-toggle');
      toggle.click();
      const row = list.querySelector('[data-id=a1]');
      ${opener};
      [...document.querySelectorAll('#task-menu > .task-menu-panel:first-child .task-menu-label')].find(item => item.textContent === '相关日志').closest('button').click();
      [...document.querySelectorAll('.task-menu-label')].find(label => label.textContent === '展开该平台的历史日志').closest('button').click();
      return { visible: [...list.querySelectorAll('.task')].map(task => task.dataset.id),
        grouped: [...list.querySelectorAll('[data-group]')].map(task => task.dataset.id),
        filterHidden: $('#device-filter-bar').hidden };
    })()`);
    assert.deepEqual(expanded, { visible: ['document-synthetic-runtime', 'a1', 'b1', 'n1', 'a2'], grouped: ['a1', 'b1', 'n1'], filterHidden: true });
  }
  await expired.screenshot('43-customer-expanded-in-list.png');
  const searchProbe = await expired.evaluate(`(async () => {
    const query = value => { searchBox.value = value; searchBox.dispatchEvent(new InputEvent('input')); searchBox.dispatchEvent(new KeyboardEvent('keydown', {key:'Enter'})); };
    document.dispatchEvent(new KeyboardEvent('keydown', {key:'f',ctrlKey:true,bubbles:true}));
    const focused = document.activeElement === searchBox;
    searchBox.dispatchEvent(new CompositionEvent('compositionstart'));
    searchBox.value = '客户'; searchBox.dispatchEvent(new InputEvent('input',{isComposing:true}));
    await new Promise(resolve => setTimeout(resolve,150));
    const held = !searchScope;
    searchBox.value = '客户a  PC'; searchBox.dispatchEvent(new CompositionEvent('compositionend'));
    await new Promise(resolve => setTimeout(resolve,180));
    const older = visibleTasks.map(t => t.id);
    query('SYNTHETIC-NAS-1');
    const serial = visibleTasks.map(t => t.id).sort();
    query('链接文档');
    const doc = visibleTasks.map(t => t.id);
    searchBox.dispatchEvent(new KeyboardEvent('keydown',{key:'Escape',cancelable:true,bubbles:true}));
    const restored = list.querySelectorAll('[data-group]').length;
    changeFilter('SYNTHETIC-NAS-1'); query('客户B');
    const intersection = visibleTasks.map(t => t.id);
    query('无此文件');
    const empty = !$('#search-empty').hidden && $('#empty').hidden && $('#device-empty').hidden;
    $('#task-search-clear').click(); changeFilter();
    return {focused,held,older,serial,doc,restored,intersection,empty};
  })()`);
  assert.deepEqual(searchProbe,{focused:true,held:true,older:['a2'],serial:['a1','b1','n1'],doc:['document-synthetic-runtime'],restored:3,intersection:['b1'],empty:true});
  results.push('主窗搜索：中文组合输入、空格多词、设备交集、文档、旧记录、无结果和分组恢复');
  await expired.evaluate("window.restoreCustomerFixture()");
  const batchProbe = await expired.evaluate(`(async () => {
    const previous = tasks, transfers = cloudTransfers, savedDocuments = documents;
    try {
      documents = [];
      tasks = new Map();
      for (let i = 0; i < 5000; i++) {
        const id = 'fixture-' + i;
        tasks.set(id, {id, state:'succeeded', historical:true, source:id+'.tgz', time:10000-i});
      }
      const busy = {id:'busy-fixture',source:'active.tgz',state:'running',stage:'正在解压',time:20000,runs:1};
      rememberTask(busy);
      cloudTransfers = [{log:{id:'canceled',name:'old.zip'},stage:'已取消',received:10,total:10}];
      const canceled = listTasks().find(task => task.cloudId === 'canceled');
      if (taskPinned(canceled) || canceled.stage !== '已取消') throw new Error('取消后仍置顶或显示传输进度');
      cloudTransfers = [{log:{id:'pending',name:'download.tgz'},stage:'下载中',received:1,total:10}];
      const start = performance.now();
      $('#selection').click();
      const rendered = performance.now();
      $('#select-all').click();
      const selectedMs = performance.now() - rendered;
      const expected = visibleTasks.filter(item => !item.cloudId && item.state === 'succeeded');
      const valid = expected.length === 50 && selected.size === expected.length && expected.every(t => selected.has(t.id));
      if ($('#select-matches').hidden) throw new Error('缺少跨页选择');
      $('#select-matches').click();
      if (selected.size !== 5000 || batchSelection().length !== 5000) throw new Error('跨页选择数量不正确');
      $('#select-all').click();
      if (selected.size) throw new Error('取消全选后仍存在隐藏选择');
      $('#select-all').click();
      const row = renderedRows.get(busy.id).row;
      const focus = renderedRows.get(expected[0].id).row.querySelector('input');
      focus.focus({preventScroll:true});
      const lastScroll = list.scrollTop;
      const tick = performance.now();
      for (let i=1; i<=100; i++) await event({event:'task',data:{...busy, stage:'进度 '+i,elapsed_ms:i}});
      const eventMs = performance.now()-tick;
      await new Promise(requestAnimationFrame);
      const stable = row === renderedRows.get(busy.id).row && row.textContent.includes('进度 100')
        && focus === document.activeElement && lastScroll === list.scrollTop;
      await event({event:'task',data:{...expected[0],state:'waiting'}});
      const invalidated = !selected.has(expected[0].id);
      list.scrollTop = 215;
      const scroll = list.scrollTop;
      const began = performance.now();
      searchBox.value = 'FIXTURE-4999'; applySearch();
      const searchMs = performance.now() - began;
      const found = visibleTasks.length === 1 && visibleTasks[0].id === 'fixture-4999' && !selected.size;
      $('#select-all').click();
      const scoped = selected.size === 1 && selected.has('fixture-4999');
      clearSearch();
      const restored = scroll > 0 && list.scrollTop === scroll && !selected.size;
      const first = renderedRows.get(busy.id).row;
      $('#selection').click();
      if (first !== renderedRows.get(busy.id).row) throw new Error('退出多选意外重建任务行');
      const lastId = visibleTasks.at(-1).id;
      if (renderedRows.has(lastId)) throw new Error('列表首屏仍挂载全部逻辑行');
      const key = name => document.activeElement.dispatchEvent(new KeyboardEvent('keydown', {key:name, bubbles:true}));
      first.focus({preventScroll:true});
      key('End');
      for (let i = 0; i < 30 && visibleTasks.length < 100; i++) await new Promise(requestAnimationFrame);
      const last = document.activeElement;
      if (last.dataset.id !== lastId || visibleTasks.length < 100 || list.childElementCount >= visibleTasks.length) {
        throw new Error('End 未定位并加载下一页，或逻辑行未虚拟化');
      }
      key('ContextMenu');
      if (taskMenu.hidden || menuTask !== lastId) throw new Error('键盘菜单目标错误');
      list.scrollTop = 0;
      await new Promise(requestAnimationFrame);
      await new Promise(requestAnimationFrame);
      if (!last.isConnected) throw new Error('滚动移除了正在使用的菜单目标');
      closeTaskMenu();
      key('Home');
      if (document.activeElement.dataset.id !== busy.id) throw new Error('Home 未恢复首行焦点');
      return {valid, stable, invalidated, found, scoped, restored, searchMs, renderMs:rendered-start, selectedMs, eventMs};
    } finally {
      tasks = previous; cloudTransfers = transfers; documents = savedDocuments;
      selected.clear(); selecting = false; render();
    }
  })()`);
  await writeFile(join(output,'batch-probe.json'), JSON.stringify(batchProbe));
  assert.ok(batchProbe.valid && batchProbe.invalidated && batchProbe.stable && batchProbe.found && batchProbe.scoped && batchProbe.restored, JSON.stringify(batchProbe));
  results.push('合成 5000 条历史、100 次进度、跨页多选、虚拟滚动、键盘菜单及焦点恢复');
  const heldSource = recent + '.held';
  await rename(recent, heldSource);
  await expired.evaluate(`(() => {
    $('#selection').click();
    selected.add(${JSON.stringify(recentTask.id)});
    render();
    $('#delete-selected').click();
  })()`);
  for (let i = 0; i < 120 && !await expired.evaluate(`${menuOption('仅解压结果（含报告）')}?.disabled === false`); i++) await delay(50);
  assert.equal(await expired.evaluate(`Boolean(${menuOption('仅源日志包')})`), false);
  assert.equal(await expired.evaluate(`Boolean(${menuOption('源日志包和解压结果')})`), false);
  await expired.screenshot('47-task-delete-result-only.png');
  await expired.evaluate("document.activeElement.dispatchEvent(new KeyboardEvent('keydown', {key:'Escape', bubbles:true}))");
  await rename(heldSource, recent);
  await expired.evaluate("$('#delete-selected').click()");
  for (let i = 0; i < 120 && !await expired.evaluate(`${menuOption('源日志包和解压结果')}?.disabled === false`); i++) await delay(50);
  assert.equal(await expired.evaluate(`getComputedStyle(${menuOption('源日志包和解压结果')}).display`), 'flex');
  await expired.screenshot('47-task-delete-menu.png');
  const enter = async () => {
    for (const type of ['keyDown', 'keyUp']) {
      await expired.send('Input.dispatchKeyEvent', { type, key: 'Enter', code: 'Enter', windowsVirtualKeyCode: 13, text: type === 'keyDown' ? '\r' : '' });
    }
  };
  await expired.evaluate(`${menuOption('仅源日志包')}.focus()`);
  await enter();
  assert.ok(await expired.evaluate("$('#delete-confirm').open && document.activeElement.value === 'cancel' && document.documentElement.hasAttribute('data-keyboard-navigation')"));
  await expired.screenshot('batch-delete-confirm.png');
  await enter();
  assert.ok(await expired.evaluate("!$('#delete-confirm').open"));
  assert.ok((await stat(recent)).isFile());
  await expired.evaluate("$('#delete-selected').click()");
  for (let i = 0; i < 120 && !await expired.evaluate(`${menuOption('仅源日志包')}?.disabled === false`); i++) await delay(50);
  results.push('批量删除原包时键盘焦点可见，连续 Enter 默认取消并保留原包');
  // 菜单打开后撤走原包，制造实际执行时的身份变化。日志必须早于错误提示可读取。
  await rename(recent, heldSource);
  await expired.evaluate(`${menuOption('仅源日志包')}.click()`);
  assert.equal(await expired.evaluate("$('#delete-confirm').open && document.activeElement.value === 'cancel'"), true);
  await expired.evaluate("$('#delete-confirm [value=delete]').click()");
  for (let i = 0; i < 120 && !await expired.evaluate("$('#feedback-text').textContent.includes('所选文件已移除')"); i++) await delay(50);
  assert.match(await expired.evaluate("$('#feedback-text').textContent"), /所选文件已移除/);
  await expired.evaluate("$('#feedback-log').click()");
  const deletionLogs = await connect('logs');
  for (let i = 0; i < 30 && !await deletionLogs.evaluate("document.querySelector('#text').textContent.includes('删除任务文件失败')"); i++) await delay(50);
  assert.match(await deletionLogs.evaluate("document.querySelector('#text').textContent"), /删除任务文件失败：所选文件已移除/);
  await deletionLogs.screenshot('47-task-delete-runtime-log.png');
  await deletionLogs.evaluate("void setTimeout(() => document.querySelector('#close').click(), 50)");
  deletionLogs.ws.close();
  await rename(heldSource, recent);
  await expired.evaluate("$('#delete-selected').click()");
  for (let i = 0; i < 120 && !await expired.evaluate(`${menuOption('仅解压结果（含报告）')}?.disabled === false`); i++) await delay(50);
  await expired.evaluate(`${menuOption('仅解压结果（含报告）')}.click()`);
  assert.ok(await expired.evaluate("$('#delete-confirm').open && $('#delete-confirm details').textContent.includes('含报告')"));
  await expired.evaluate("$('#delete-confirm [value=delete]').click()");
  for (let i = 0; i < 120 && !await expired.evaluate("$('#feedback-text').textContent === '已删除 1 份解压结果。'"); i++) await delay(50);
  assert.equal(await expired.evaluate("$('#feedback-text').textContent"), '已删除 1 份解压结果。');
  assert.equal(await expired.evaluate("taskMenu.hidden && !document.querySelector('dialog[open]')"), true);
  await assert.rejects(readFile(recentTask.report), { code: 'ENOENT' });
  assert.ok(await readFile(recent));
  await waitSnapshot(expired, s => s.tasks.some(t => t.id === recentTask.id && !t.output && !t.report));
  // 删除报告后，同设备仍有报告的任务会成为主行。展开历史，核实原任务仍可访问。
  await expired.evaluate(`revealTask(${JSON.stringify(recentTask.id)})`);
  assert.equal(await expired.evaluate(`Boolean(document.getElementById(${JSON.stringify('task-' + recentTask.id)}))`), true);
  results.push('批量菜单仅显示可删范围，单独删除解压结果后保留原包和主窗口任务行');
  cloudHistory.ws.close();
  cloud.ws.close();
  results.push('真实主列表用合成任务验证同设备跨企微名称展开、不同 SN 隔离、右键及更多菜单都在列表原位展开，其他任务保持可见');
  if (process.env.NASDIAG_IOS_FIXTURE) {
    const copy = join(output, '隔离-iOS-原包.zip');
    const xlog = join(output, '合成移动端.xlog');
    const encoded = await readFile(process.env.NASDIAG_IOS_FIXTURE);
    await writeFile(copy, encoded);
    await writeFile(xlog, 'synthetic xlog');
    const ids = await expired.evaluate(command('enqueue', { paths: [copy, xlog] }));
    assert.equal(ids.length, 2);
    const snapshot = () => expired.evaluate("cloudRequest('state')");
    let mobile;
    for (let i = 0; i < 80; i++) {
      mobile = (await snapshot()).transfers.filter(row => ids.includes(row.log.id));
      if (mobile.length === 2 && mobile.every(row => row.stage === '未登录')) break;
      await delay(50);
    }
    assert.deepEqual(mobile.map(row => row.log.label).sort(), ['iOS', '安卓／鸿蒙'].sort());
    assert.ok(mobile.every(row => row.stage === '未登录' && row.local));
    assert.deepEqual(await expired.evaluate(command('enqueue', { paths: [copy, xlog] })), []);
    assert.deepEqual(await readFile(copy), encoded);
    results.push('真实 iOS 原包隔离副本及合成 XLOG 分流到解密等候授权，原包完整，重复提交无新增');
  }
  // 密集同级目录只能作为只读扫描样本，不用实际客户目录验收清理。
  const denseRoot = join(output, 'dense-root');
  await mkdir(denseRoot);
  for (let i = 0; i < 256; i++) {
    const path = join(denseRoot, 'synthetic-' + i);
    await mkdir(path);
    await copyFile(good, join(path, 'diag_sample.tgz'));
  }
  await expired.evaluate(command('config', {config:{watch_dirs:[denseRoot], cleanup_enabled:false, monitor_enabled:true}}));
  const denseStart = performance.now();
  const baseline = await waitSnapshot(expired, s => s.monitor.folders.some(f => f.path === denseRoot && f.state === 'ready'));
  const baselineMs = performance.now() - denseStart;
  const scanStart = performance.now();
  const dense = await expired.evaluate(command('scan_candidates',{root:denseRoot, request:987654}));
  const scanMs = performance.now() - scanStart;
  assert.equal(dense.found, 256);
  assert.equal(dense.candidates.length, 256);
  assert.equal(baseline.tasks.some(t => t.source.startsWith(denseRoot)),false);
  await writeFile(join(output,'dense-probe.json'),JSON.stringify({baselineMs,scanMs,found:dense.found}));
  results.push('256 个同级合成目录：启动登记不入队、手动扫描无漏项');
  await close(expired);
  results.push('模拟资源管理器分析参数成功，真实进程启动时只清理合成过期结果，保留源包和未过期报告');
  assert.equal(failures.length, 0, JSON.stringify(failures));
  await writeFile(join(output, 'results.json'), JSON.stringify({ executable, results, startupPlacement, restartedPlacement, settingsPlacement, reopenedSettingsPlacement, logsPlacement, cloudPlacement, reopenedCloudPlacement, geometry, monitoring, tasks: snapshot.tasks.map(t => ({ state: t.state, summary: t.summary, error: t.error })), exceptions: failures }, null, 2));
  console.log(JSON.stringify({ output, passed: results }, null, 2));
} catch (error) {
  await writeFile(join(output, 'failure.json'), JSON.stringify({ error: String(error), results, exceptions: failures }, null, 2));
  console.error(error); process.exitCode = 1;
  // 只结束本脚本启动的隔离实例；不接触现版或其他会话进程。
  if (child?.pid && child.exitCode === null) child.kill();
}
