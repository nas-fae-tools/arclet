// 在独立、无头 Edge 中验证真实生成报告；不接管鼠标、不使用用户浏览器配置或剪贴板。
import { spawn } from 'node:child_process';
import { once } from 'node:events';
import { mkdir, readFile, writeFile } from 'node:fs/promises';
import { join, resolve } from 'node:path';
import { pathToFileURL } from 'node:url';
import assert from 'node:assert/strict';

const report = resolve(process.argv[2] || '');
if (!process.argv[2]) throw new Error('需要 verify_tauri_runtime.mjs 生成的合成结构化报告路径');
const output = resolve(process.argv[3] || `dev-data/tauri/report-${Date.now()}`);
const edge = process.argv[4] || 'C:/Program Files (x86)/Microsoft/Edge/Application/msedge.exe';
const port = Number(process.argv[5] || 9341);
await mkdir(output, { recursive: false });
const delay = ms => new Promise(done => setTimeout(done, ms));
const child = spawn(edge, ['--headless=new', '--disable-gpu', '--no-first-run', '--no-default-browser-check', `--remote-debugging-port=${port}`, `--user-data-dir=${join(output, 'profile')}`, pathToFileURL(report).href], { windowsHide: true, stdio: 'ignore' });
const exited = once(child, 'exit');
let socket, sequence = 0;
const pending = new Map(), exceptions = [], results = [];
function send(method, params = {}) {
  const id = ++sequence;
  return new Promise((resolve, reject) => {
    const timeout = setTimeout(() => { pending.delete(id); reject(new Error(`CDP 超时：${method}`)); }, 15000);
    pending.set(id, { resolve: value => { clearTimeout(timeout); resolve(value); }, reject });
    socket.send(JSON.stringify({ id, method, params }));
  });
}
async function evaluate(expression) {
  const reply = await send('Runtime.evaluate', { expression, returnByValue: true, awaitPromise: true });
  if (reply.exceptionDetails) throw new Error(JSON.stringify(reply.exceptionDetails));
  return reply.result?.value;
}
try {
  const until = Date.now() + 30000;
  while (Date.now() < until) {
    try {
      const targets = await (await fetch(`http://127.0.0.1:${port}/json/list`)).json();
      const target = targets.find(t => t.type === 'page' && t.url === pathToFileURL(report).href);
      if (target) { socket = new WebSocket(target.webSocketDebuggerUrl); await once(socket, 'open'); break; }
    } catch { /* 只等待本脚本启动的无头浏览器，有界重试。 */ }
    await delay(100);
  }
  assert.ok(socket, '未找到合成报告页面');
  socket.addEventListener('message', ({ data }) => {
    const message = JSON.parse(String(data));
    if (message.id) {
      const waiter = pending.get(message.id);
      if (waiter) { pending.delete(message.id); message.error ? waiter.reject(message.error) : waiter.resolve(message.result); }
    } else if (message.method === 'Runtime.exceptionThrown') exceptions.push(message.params.exceptionDetails);
  });
  await send('Runtime.enable');
  while (Date.now() < until && !await evaluate("document.readyState === 'complete' && typeof filterAll === 'function'")) await delay(50);
  // 模拟后续大段日志尚未到达，直接比较此时可见的列宽和完整页面列宽。
  const raw = await readFile(report, 'utf8');
  const cut = raw.indexOf('<script>', raw.indexOf('class="foot"'));
  assert.ok(cut > 0);
  const initial = await evaluate(`(async () => {
    const frame = document.createElement('iframe');
    frame.style.cssText = 'position:fixed;left:0;top:0;width:100vw;height:100vh;border:0';
    const loaded = new Promise(resolve => frame.onload = resolve);
    frame.srcdoc = ${JSON.stringify(raw.slice(0,cut))};
    document.body.append(frame);
    await loaded;
    try {
      const doc = frame.contentDocument;
      const widths = root => [...root.querySelectorAll('.disk-table')].filter(t => t.offsetWidth)
        .map(t => [...t.rows[0].cells].map(c => c.offsetWidth));
      return {visible: getComputedStyle(doc.querySelector('.storage-overview')).visibility === 'visible',
        controls: !!doc.querySelector('.storage-switch').offsetWidth, early: widths(doc), final: widths(document)};
    } finally { frame.remove(); }
  })()`);
  assert.ok(initial.visible && initial.controls && initial.early.length);
  assert.deepEqual(initial.early, initial.final);
  assert.ok(await evaluate("!!document.querySelector('[data-view=disks][aria-pressed=true]') && !!document.querySelector('.disk-list #disk-hdd-0')"));
  results.push('首次打开默认硬盘视图，页尾脚本执行前视图按钮和硬盘列宽已就位');
  assert.equal(await evaluate("document.querySelectorAll('#memory-table tbody tr').length"), 1);
  assert.ok(await evaluate("document.getElementById('boot-records').textContent.includes('开机 1 次')"));
  assert.equal(await evaluate(`(async () => {
    const times = [...document.querySelectorAll('#boot-records tbody tr td:first-child button')];
    if (!times.length) return false;
    const clipboard = navigator.clipboard;
    const original = Object.getOwnPropertyDescriptor(clipboard, 'writeText');
    try {
      let copied;
      Object.defineProperty(clipboard, 'writeText', {configurable: true, value: async value => { copied = value; }});
      for (const button of times) {
        const timestamp = button.textContent;
        filterAll(timestamp.slice(0, 10));
        for (let frame = 0; frame < 60 && !button.querySelector('mark.search-hit'); frame++) await new Promise(requestAnimationFrame);
        if (!button.querySelector('mark.search-hit')) return false;
        copied = undefined;
        button.click();
        await Promise.resolve();
        if (copied !== timestamp || button.textContent !== timestamp || !document.getElementById('copyToast')?.textContent.includes('已复制')) return false;
      }
      return true;
    } finally {
      filterAll('');
      if (original) Object.defineProperty(clipboard, 'writeText', original);
      else delete clipboard.writeText;
    }
  })()`), true);
  results.push('开关机时间可搜索、高亮；点击高亮后的时间复制完整时间戳，原文和提示均正常');
  assert.ok(await evaluate("document.querySelectorAll('.attention-link').length > 0 && [...document.querySelectorAll('.attention-link')].every(a => document.getElementById(a.getAttribute('href').slice(1)))"), '重点关注必须定位到本次真实证据');
  results.push('真实报告载入原样式与脚本，内存和启动结构化数据存在');
  const templates = await evaluate(String.raw`(() => {
    const basic = document.getElementById('sysinfoText'), after = document.getElementById('afterSalesText');
    const before = [basic.value, after.value];
    document.getElementById('afterSalesTab').click();
    const switched = document.getElementById('sysinfoPanel').hidden && !document.getElementById('afterSalesPanel').hidden;
    after.value += '\nLOCAL-EDIT-TEST';
    let copied = '';
    const copy = copyReportText;
    try {
      copyReportText = value => { copied = value; };
      document.getElementById('templateCopyButton').click();
    } finally { copyReportText = copy; }
    document.getElementById('sysinfoTab').click();
    return { before, switched, copied: copied === after.value, preserved: after.value.endsWith('LOCAL-EDIT-TEST'), restored: !document.getElementById('sysinfoPanel').hidden && document.getElementById('afterSalesPanel').hidden };
  })()`);
  assert.ok(templates.before[0].includes('固件版本：TEST-FIRMWARE') && templates.before[1].includes('设备SN号：SYNTHETIC-NAS-SN'));
  assert.ok(templates.switched && templates.preserved && templates.restored && templates.copied);
  results.push('原工单和售后模板数据、页签切换及临时编辑保持正常');
  assert.ok(await evaluate("filterAll('SYNTHETIC-DISK-SN'); document.querySelectorAll('mark.search-hit').length > 0"));
  assert.ok(await evaluate("filterAll('NO-SUCH-SYNTHETIC-ITEM'); document.getElementById('report-search-status').textContent.includes('未找到')"));
  assert.ok(await evaluate("document.getElementById('search-clear').click(); document.querySelectorAll('mark.search-hit').length === 0 && [...document.querySelectorAll('[data-report-search]')].every(item => !item.hidden || view.sources.has(item))"));
  assert.equal(await evaluate(`(async () => {
    const input = document.querySelector('#q');
    input.focus();
    const field = getComputedStyle(input.closest('.search-field'));
    if (field.boxShadow !== 'none' || !input.matches(':focus')) return false;
    const folds = [...document.querySelectorAll('details')].map(node => [node, node.open]);
    input.dispatchEvent(new CompositionEvent('compositionstart'));
    input.value = 'SYNTHETIC-DISK-SN';
    input.dispatchEvent(new InputEvent('input', {isComposing:true}));
    await new Promise(resolve => setTimeout(resolve, 220));
    if (document.querySelector('mark.search-hit')) return false;
    input.dispatchEvent(new CompositionEvent('compositionend'));
    for (let frame = 0; frame < 60 && !document.querySelector('mark.search-hit'); frame++) await new Promise(requestAnimationFrame);
    if (!document.querySelector('mark.search-hit')) return false;
    input.value = '日志';
    input.dispatchEvent(new InputEvent('input'));
    input.value = '';
    input.dispatchEvent(new InputEvent('input'));
    if (!folds.every(([node, open]) => node.open === open)) return false;
    await new Promise(resolve => setTimeout(resolve, 220));
    return !document.querySelector('mark.search-hit') && folds.every(([node, open]) => node.open === open);
  })()`), true, '输入法组合期间不应搜索，清空立即还原展开状态并取消尚未完成的搜索');
  results.push('原报告搜索、高亮、无结果提示和清空恢复正常');
  assert.equal(await evaluate(`(async () => {
    const block = document.querySelector('.match');
    const raw = block.querySelector('.evidence-full, pre:not(.evidence-preview)');
    const original = raw.textContent;
    const rule = block.closest('details[data-report-search]');
    const open = rule.open, top = scrollY, copy = copyReportText;
    try {
      filterAll(raw.querySelector('.hl').textContent);
      if (!rule.open || rule.hidden) return false;
      block.scrollIntoView({behavior:'instant', block:'center'});
      for (let i = 0; i < 60 && !raw.querySelector('mark.search-hit'); i++) await new Promise(requestAnimationFrame);
      if (!raw.querySelector('mark.search-hit')) return false;
      let copied;
      copyReportText = value => { copied = value; };
      block.querySelector('.evidence-copy').click();
      filterAll('');
      return copied.endsWith(original) && rule.open === open && !raw.querySelector('mark') && raw.textContent === original;
    } finally {
      copyReportText = copy;
      filterAll('');
      scrollTo({top, behavior:'instant'});
    }
  })()`), true, '证据滚入视口后应高亮，复制和清空搜索保留完整原文');
  results.push('滚动到证据后高亮，复制全文并恢复原始展开状态');
  assert.equal(await evaluate(`(() => {
    if (document.querySelector('#report-details,[aria-controls=report-details]')) return false;
    const button = document.querySelector('.report-actions button[data-path]');
    const original = window.copyReportText;
    let copied;
    try {
      window.copyReportText = value => { copied = value; };
      button.click();
      return !!copied && copied === button.dataset.path && !document.querySelector('.report-header').innerText.includes(copied)
        && document.querySelector('.report-actions a').textContent === '打开日志目录';
    } finally { window.copyReportText = original; }
  })()`), true);
  results.push('页首直接提供打开日志目录和复制路径操作');
  assert.ok(await evaluate(`(() => {
    document.querySelector('.attention-link[href="#raid-0"]').click();
    const raid = document.getElementById('raid-0');
    const table = raid.closest('.storage-group').querySelector('table');
    const headings = [...table.rows[0].cells].filter(c => c.offsetWidth).map(c => c.innerText);
    const ok = raid.offsetWidth && raid.innerText.includes('降级')
      && document.querySelector('[data-view=storage][aria-pressed=true]')
      && headings.join('|') === '盘位|设备|型号|序列号|阵列状态'
      && !localStorage.getItem('nasdiag.storageView');
    history.replaceState(null, '', location.pathname + location.search);
    return ok;
  })()`));
  results.push('降级提醒自动切到精简的存储视图，保留原视图偏好');
  assert.ok(await evaluate(`(async () => {
    const row = document.getElementById('disk-hdd-0');
    const metric = row.querySelector('span.bad');
    const table = row.closest('table');
    const compact = () => !metric.offsetWidth && Math.abs(row.cells[5].getBoundingClientRect().right - table.getBoundingClientRect().right) < 2;
    if (!compact()) return false;
    filterAll('393216');
    for (let i = 0; i < 60 && !metric.querySelector('mark'); i++) await new Promise(requestAnimationFrame);
    const visible = !!metric.querySelector('mark')?.offsetWidth;
    filterAll('');
    return visible && compact();
  })()`));
  results.push('搜索 SMART 数值时显示命中列，清空后恢复五列成员表');
  assert.equal(await evaluate(`(async () => {
    const row = document.getElementById('disk-hdd-0');
    const group = row.closest('.storage-group');
    filterAll('SYNTHETIC-DISK-SN');
    const visible = group && !row.closest('details') && row.getClientRects().length > 0
      && document.querySelectorAll('.storage-group:not([hidden])').length === 1;
    const original = window.copyReportText;
    const copied = [];
    try {
      window.copyReportText = value => copied.push(value);
      const [model, serial] = row.querySelectorAll('.disk-copy');
      for (let frame = 0; frame < 30 && !serial.querySelector('mark.search-hit'); frame++) {
        await new Promise(requestAnimationFrame);
      }
      model.click();
      serial.querySelector('mark.search-hit').click();
      const raw = JSON.parse('{' + row.querySelector('[hidden]').textContent.trim().replace(/,$/, '') + '}');
      if (copied.length !== 2 || copied[0] !== raw.model || copied[1] !== raw.serial) return false;
      const slot = row.querySelector('.disk-slot button');
      if (!slot || slot.tabIndex !== 0) return false;
      slot.click();
      if (copied[2] !== row.querySelector('[hidden]').textContent) return false;
    } finally {
      window.copyReportText = original;
      filterAll('');
    }
    return visible && document.querySelectorAll('.storage-group[hidden]').length === 0;
  })()`), true);
  results.push('按序列号过滤存储组，型号和高亮的序列号分别复制原值，清空恢复全部存储组');
  const diskView = await evaluate(`(async () => {
    const controls = document.querySelector('.storage-switch');
    const storage = controls.querySelector('[data-view=storage]');
    const disks = controls.querySelector('[data-view=disks]');
    const row = document.getElementById('disk-hdd-2');
    const group = row.closest('.storage-group');
    const original = [...group.querySelectorAll('tr[id]')];
    const input = document.getElementById('q');
    const selected = () => controls.querySelector('[aria-pressed=true]').dataset.view;
    const result = {initial:selected()};
    disks.click();
    result.mode = selected();
    const tables = [...document.querySelectorAll('.disk-list table')];
    result.labels = tables.map(table => [...table.querySelectorAll('.disk-slot b')].map(b => b.textContent));
    result.owners = tables.map(table => [...table.querySelectorAll('tr[id]')].map(r => r.cells[5].textContent));
    result.metrics = tables[0].rows[0].innerText.includes('SMART 199') && tables[1].rows[0].innerText.includes('累计写入')
      && tables[1].rows[1].cells[9].textContent === '12%' && tables[1].rows[1].cells[10].textContent === '98%';
    result.unique = document.querySelectorAll('#disk-hdd-2').length === 1 && !group.getClientRects().length;
    const values = [];
    const copy = window.copyReportText;
    try {
      window.copyReportText = value => values.push(value);
      const [model, serial] = row.querySelectorAll('.disk-copy');
      const raw = row.querySelector('[hidden]').textContent;
      const queries = ['ata2', '硬盘2', model.textContent, serial.textContent];
      result.counts = queries.map(query => {
        input.value = query;
        filterAll(query);
        return [...document.querySelectorAll('.disk-list tr[id]')].filter(r => r.getClientRects().length).length;
      });
      for (let i = 0; i < 60 && !serial.querySelector('mark'); i++) await new Promise(requestAnimationFrame);
      serial.querySelector('mark').click();
      model.click();
      row.querySelector('.disk-slot button').click();
      result.copied = values.join('|') === [serial.textContent, model.textContent, raw].join('|');
      storage.click();
      result.restored = row.cells.length === 12 && original.every((r, i) => group.querySelectorAll('tr[id]')[i] === r);
      disks.click();
      result.filtered = row.cells.length === 13 && row.getClientRects().length > 0 && !original[0].getClientRects().length;
    } finally {
      window.copyReportText = copy;
      document.getElementById('search-clear').click();
      storage.click();
    }
    return result;
  })()`);
  assert.deepEqual(diskView, {
    initial:'storage', mode:'disks', labels:[['ata1', '硬盘2', '硬盘10'], ['nvme1']],
    owners:[['外部存储', '存储池2', '存储池2'], ['SSD缓存1']], metrics:true, unique:true,
    counts:[1, 1, 2, 1], copied:true, restored:true, filtered:true,
  });
  results.push('硬盘视图分表、自然排序、所属和逐盘筛选正确，切换保留高亮复制、原始顺序和唯一锚点');
  await evaluate("window.beforeReload = true");
  await send('Page.reload');
  const storageUntil = Date.now() + 10000;
  while (Date.now() < storageUntil && !await evaluate("!window.beforeReload && document.readyState === 'complete'")) await delay(50);
  assert.ok(await evaluate("!window.beforeReload && !!document.querySelector('[data-view=storage][aria-pressed=true]')"));
  results.push('重新打开报告恢复手动选择的存储视图');
  const { version } = JSON.parse(await readFile(new URL('../desktop-tauri/package.json', import.meta.url), 'utf8'));
  assert.ok(await evaluate("document.querySelector('.meta').textContent.includes('工具 ' + " + JSON.stringify(version) +
    ") && document.querySelector('.foot').textContent.endsWith(" + JSON.stringify(version) + ")"));
  await send('Emulation.setDeviceMetricsOverride', { width: 440, height: 840, deviceScaleFactor: 1, mobile: false });
  assert.ok(await evaluate("document.documentElement.scrollWidth === document.documentElement.clientWidth"));
  assert.equal(await evaluate("getComputedStyle(document.querySelector('.report-tools')).flexWrap"), 'wrap');
  assert.ok(await evaluate(`(async () => {
    window.scrollTo({top:0, behavior:'instant'});
    await new Promise(requestAnimationFrame);
    const menu = document.querySelector('.chapter-menu');
    const more = document.querySelector('.chapter-more');
    if (more.hidden || document.querySelector('.report-origin').open) return false;
    more.click();
    const first = menu.querySelector('a:not([hidden])');
    const box = first.getBoundingClientRect();
    const hit = first.contains(document.elementFromPoint(box.x + box.width / 2, box.y + box.height / 2));
    document.querySelector('#q').focus();
    if (!hit || !menu.hidden) return false;
    location.hash = 'disk-hdd-0';
    await new Promise(requestAnimationFrame);
    await new Promise(requestAnimationFrame);
    const row = document.querySelector('.disk-list tr:target');
    const metric = row.querySelector('span.bad').getBoundingClientRect();
    const visible = metric.left >= row.cells[1].getBoundingClientRect().right
      && metric.right <= row.closest('.table-scroll').getBoundingClientRect().right;
    history.replaceState(null, '', location.pathname + location.search);
    window.scrollTo({top:0, behavior:'instant'});
    const scroller = row.closest('.table-scroll');
    return visible && scroller.scrollWidth > scroller.clientWidth
      && localStorage.getItem('nasdiag.storageView') === 'storage';
  })()`));
  results.push('窄屏章节首项可点击，离焦收起，SMART 异常值在固定列右侧可见');
  assert.equal(await evaluate(`(async () => {
    document.querySelector('[data-view=disks]').click();
    document.querySelector('.attention-link[href="#disk-hdd-0"]').click();
    await new Promise(requestAnimationFrame);
    await new Promise(requestAnimationFrame);
    const row = document.querySelector('.disk-list tr:target');
    const metric = row.querySelector('span.bad').getBoundingClientRect();
    const visible = metric.left >= row.cells[1].getBoundingClientRect().right
      && metric.right <= row.closest('.table-scroll').getBoundingClientRect().right
      && document.documentElement.scrollWidth === document.documentElement.clientWidth;
    history.replaceState(null, '', location.pathname + location.search);
    document.querySelector('[data-view=storage]').click();
    window.scrollTo({top:0, behavior:'instant'});
    return visible;
  })()`), true);
  results.push('硬盘视图窄屏点击 SMART 提醒自动露出异常列');
  assert.equal(await evaluate(`(() => {
    const section = document.querySelector('#boot-records');
    section.open = true;
    const content = section.querySelector('.table-scroll');
    return content.scrollWidth > content.clientWidth
      && document.documentElement.scrollWidth === document.documentElement.clientWidth;
  })()`), true);
  results.push('窄屏章节导航和搜索换行，宽表格独立滚动，页首和页尾使用构建版本');
  await send('Emulation.setDeviceMetricsOverride', { width: 1280, height: 900, deviceScaleFactor: 1, mobile: false });
  const image = await send('Page.captureScreenshot', { format: 'png', captureBeyondViewport: false });
  await writeFile(join(output, 'report.png'), Buffer.from(image.data, 'base64'));
  assert.equal(await evaluate(`(async () => {
    const chapters = [...document.querySelectorAll('nav.toc a:not([hidden])')];
    const target = chapters.at(-2);
    const frame = () => new Promise(resolve => requestAnimationFrame(resolve));
    document.documentElement.style.scrollBehavior = 'auto';
    target.click();
    await frame(); await frame();
    if (target.getAttribute('aria-current') !== 'location') return false;
    chapters.at(-1).click();
    await frame(); await frame();
    return chapters.at(-1).getAttribute('aria-current') === 'location';
  })()`), true);
  assert.equal(await evaluate(`document.title.includes('SYNTHETIC-NAS-SN') && [...document.querySelectorAll('.mcu-version .dsub')].some(node => node.textContent === '固件版本记录')`), true);
  results.push('页底连续章节高亮与点击目标一致，设备序列号进入标题，MCU 匹配规则收进详情');
  assert.equal(await evaluate(`(async () => {
    location.hash = 'disk-hdd-0';
    await new Promise(requestAnimationFrame);
    const row = document.querySelector('.disk-table tr:target');
    const reduced = matchMedia('(prefers-reduced-motion: reduce)').matches;
    return row?.querySelector('.bad')?.textContent === '393216' && getComputedStyle(row).animationName === (reduced ? 'none' : 'smart-focus')
      && row.getBoundingClientRect().top >= 0 && row.getBoundingClientRect().bottom <= innerHeight;
  })()`), true);
  results.push('SMART 提醒锚点定位到异常盘位并高亮');
  await evaluate("document.querySelector('[data-view=disks]').click(); window.beforeReload = true");
  await send('Page.reload');
  const reloadUntil = Date.now() + 10000;
  while (Date.now() < reloadUntil && !await evaluate("!window.beforeReload && document.readyState === 'complete'")) await delay(50);
  assert.ok(await evaluate("!window.beforeReload && document.querySelector('[data-view=disks][aria-pressed=true]') && document.querySelector('.disk-list tr:target')?.id === 'disk-hdd-0'"));
  results.push('重新打开带 SMART 锚点的离线报告，恢复硬盘视图和定位目标');
  assert.equal(exceptions.length, 0, JSON.stringify(exceptions));
  await writeFile(join(output, 'results.json'), JSON.stringify({ report, results, exceptions }, null, 2));
  console.log(JSON.stringify({ output, passed: results }, null, 2));
} finally {
  if (socket) { await send('Browser.close').catch(() => {}); socket.close(); }
  if (child.exitCode === null) {
    await Promise.race([exited, delay(10000)]);
    if (child.exitCode === null) child.kill();
  }
}
