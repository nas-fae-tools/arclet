'use strict';
const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;
const currentWindow = window.__TAURI__.window.getCurrentWindow();
const $ = selector => document.querySelector(selector);
let tasks = new Map(), config = { open_mode: 'report', monitor_enabled: true }, monitor = { enabled: true, folders: [] }, selecting = false, detail = null, dropped = [];
const selected = new Set(), autoOpened = new Set();
function icon(name) { const svg = document.createElementNS('http://www.w3.org/2000/svg', 'svg'); const use = document.createElementNS(svg.namespaceURI, 'use'); use.setAttribute('href', `assets/symbols.svg#icon-${name}`); svg.append(use); return svg; }
function feedback(text) { $('#feedback-text').textContent = String(text); $('#feedback').hidden = false; }
async function attempt(action) { try { return await action(); } catch (error) { feedback(error); return null; } }
const request = (method, args = {}) => invoke('core_request', { method, args });
const auxiliary = (label, section = null) => attempt(() => invoke('open_auxiliary', { label, section }));
async function openResult(task, report) { await attempt(() => invoke('open_result', { id: task.id, report })); }
const active = task => task && (task.waiting_retry || ['running', 'waiting', 'deferred'].includes(task.state));
function renderMonitor() {
  const folders = monitor.folders || [];
  const warning = folders.some(folder => ['partial', 'unavailable'].includes(folder.state));
  const initializing = folders.some(folder => folder.state === 'initializing');
  const text = !monitor.enabled ? '自动监控已暂停' : !folders.length ? '未设置监控目录' : warning ? '监控目录需检查' : initializing ? '正在初始化监控' : '自动监控中';
  $('#monitor span').textContent = text;
  $('#monitor .dot').classList.toggle('paused', !monitor.enabled || !folders.length || warning || initializing);
  $('#monitor').title = folders.map(folder => `${folder.path}：${folder.error || (folder.mode === 'polling' ? '兼容轮询' : folder.state === 'ready' ? '原生监听已就绪' : '正在初始化')}`).join('\n') || '在目录管理中添加文件夹，启动时不会自动分析已有包。';
  $('#toggle-monitor').textContent = config.monitor_enabled ? '暂停自动分析' : '启用自动分析';
}
function render() {
  const rows = [...tasks.values()].sort((a, b) => b.time - a.time);
  $('#empty').hidden = rows.length > 0; $('#task-list').hidden = !rows.length;
  $('#task-list').replaceChildren();
  for (const task of rows) {
    const row = document.createElement('article'); row.className = `task${selected.has(task.id) ? ' selected' : ''}`; row.setAttribute('role', 'listitem'); row.dataset.id = task.id;
    if (selecting) { const check = document.createElement('input'); check.type = 'checkbox'; check.className = 'task-check'; check.checked = selected.has(task.id); check.setAttribute('aria-label', `选择 ${task.source}`); check.onchange = () => { check.checked ? selected.add(task.id) : selected.delete(task.id); render(); }; row.append(check); }
    const image = document.createElement('img'); image.src = 'assets/firmware.svg'; image.alt = '固件日志'; row.append(image);
    const text = document.createElement('div'); text.className = 'task-text';
    const name = document.createElement('span'); name.className = 'task-name'; name.textContent = task.source.split(/[\\/]/).pop(); name.title = task.source; text.append(name);
    const meta = document.createElement('div'); meta.className = 'task-meta';
    const type = document.createElement('span'); type.textContent = '固件'; meta.append(type);
    if (task.state !== 'succeeded') { const state = document.createElement('span'); state.className = `state ${active(task) ? 'running' : 'failed'}`; state.title = [task.stage, task.error].filter(Boolean).join('；'); state.tabIndex = 0; state.setAttribute('aria-label', state.title); state.textContent = `· ${task.waiting_retry ? task.stage : task.state === 'deferred' ? '等待文件写入' : task.state === 'running' ? task.stage : task.state === 'waiting' ? '等待分析' : task.state === 'interrupted' ? '已中断' : '分析失败'}`; meta.append(state); }
    const time = document.createElement('span'); time.textContent = `· ${new Date(task.time).toLocaleString('zh-CN', { month: '2-digit', day: '2-digit', hour: '2-digit', minute: '2-digit' })}`; meta.append(time); text.append(meta); row.append(text);
    const actions = document.createElement('div'); actions.className = 'task-actions';
    function button(action, title, image, callback) { const button = document.createElement('button'); button.className = 'icon-button'; button.dataset.action = action; button.title = title; button.setAttribute('aria-label', title); button.append(icon(image)); button.onclick = callback; actions.append(button); }
    if (task.state === 'succeeded') { button('report', '打开报告', 'report', () => openResult(task, true)); button('folder', '打开结果文件夹', 'folder', () => openResult(task, false)); }
    else if (task.state === 'interrupted') { button('retry', '重试', 'refresh', () => enqueue([task.source], false)); }
    button('more', '任务操作', 'more', () => { detail = task; $('#task-details').textContent = `${task.source}\n${[task.stage, task.error || task.summary].filter(Boolean).join('\n')}`; const failed = task.state === 'failed'; $('#copy-reason').hidden = !failed; $('#delete-pending').hidden = !failed; $('#retry').hidden = failed; $('#remove').hidden = failed; $('#retry').disabled = active(task); $('#remove').disabled = active(task); $('#task-dialog').showModal(); });
    row.oncontextmenu = event => { event.preventDefault(); actions.lastChild.click(); }; row.append(actions); $('#task-list').append(row);
  }
  $('#batch').hidden = !selecting || !rows.length; $('#selection-count').textContent = `已选择 ${selected.size} 项`; $('#remove-selected').disabled = selected.size === 0 || [...selected].some(id => active(tasks.get(id)) || !['succeeded','interrupted'].includes(tasks.get(id)?.state)); $('#selection').setAttribute('aria-pressed', String(selecting));
}
async function enqueue(paths, scan) {
  if (!paths.length) return;
  await attempt(async () => {
    if (scan) paths = await request('archive_inputs', { paths });
    if (!paths.length) { feedback('未找到符合现版命名规则的日志包。'); return; }
    const ids = await request('enqueue', { paths }); if (!ids.length) feedback('所选日志已在队列中。');
  });
}
async function choose(kind, scan) { $('#input-dialog').close(); const paths = await attempt(() => invoke('select_inputs', { kind })); if (paths) await enqueue(paths, scan); }
async function refresh() { const snapshot = await request('snapshot'); for (const task of snapshot.tasks) if (!tasks.has(task.id)) tasks.set(task.id, task); config = snapshot.config; monitor = snapshot.monitor; $('#completion').value = config.open_mode; render(); renderMonitor(); }
async function event(message) {
  if (message.event === 'task') {
    const task = message.data; tasks.set(task.id, task); render();
    if (task.state === 'succeeded' && !task.historical && !task.suppress_auto_open && !autoOpened.has(task.id)) {
      autoOpened.add(task.id);
      if (['report', 'both'].includes(config.open_mode)) await openResult(task, true);
      if (['folder', 'both'].includes(config.open_mode)) await openResult(task, false);
    }
  } else if (message.event === 'removed') { tasks.delete(message.data); selected.delete(message.data); render(); }
  else if (message.event === 'config') { config = message.data; $('#completion').value = config.open_mode; renderMonitor(); }
  else if (message.event === 'monitor_status') { monitor = message.data; renderMonitor(); }
}
$('#analyze').onclick = $('#empty-analyze').onclick = () => $('#input-dialog').showModal();
$('#pick-files').onclick = () => choose('files', true); $('#pick-folder').onclick = () => choose('folder', true); $('#pick-directory').onclick = () => choose('directory', false);
$('#settings').onclick = () => auxiliary('settings');
$('#manage').onclick = $('#folders').onclick = () => { $('#monitor-menu').hidden = true; auxiliary('settings', 'folders'); };
$('#monitor').onclick = () => { $('#monitor-menu').hidden = !$('#monitor-menu').hidden; };
$('#toggle-monitor').onclick = () => attempt(async () => { config = await request('monitor', { enabled: !config.monitor_enabled }); renderMonitor(); });
$('#completion').onchange = () => attempt(async () => { try { config = await request('config', { config: { open_mode: $('#completion').value } }); } finally { $('#completion').value = config.open_mode; } });
$('#selection').onclick = () => { selecting = !selecting; selected.clear(); render(); };
$('#select-all').onclick = () => { for (const task of tasks.values()) if (!active(task)) selected.add(task.id); render(); };
$('#remove-selected').onclick = () => attempt(() => request('remove', { task_ids: [...selected] }));
$('#retry').onclick = () => { $('#task-dialog').close(); enqueue([detail.source], false); };
$('#copy-reason').onclick = () => attempt(() => navigator.clipboard.writeText(detail.error || '未获取到失败原因'));
$('#remove').onclick = () => { $('#task-dialog').close(); attempt(() => request('remove', { task_ids: [detail.id] })); };
$('#feedback-log').onclick = () => auxiliary('logs'); $('#dismiss-feedback').onclick = () => { $('#feedback').hidden = true; };
document.querySelectorAll('[data-close]').forEach(button => { button.onclick = () => button.closest('dialog').close(); });
$('#minimize').onclick = () => attempt(() => currentWindow.minimize()); $('#maximize').onclick = () => attempt(() => currentWindow.toggleMaximize()); $('#close').onclick = () => currentWindow.close();
$('#drop-scan').onclick = () => { $('#drop-dialog').close(); enqueue(dropped, true); }; $('#drop-directory').onclick = () => { $('#drop-dialog').close(); enqueue(dropped, false); };
currentWindow.onDragDropEvent(({ payload }) => {
  $('.drop-overlay').hidden = !['enter', 'over'].includes(payload.type);
  if (payload.type === 'drop') {
    dropped = payload.paths;
    if (dropped.every(path => /\.(tgz|tar\.gz|tgz.*\.temp)$/i.test(path))) enqueue(dropped, true);
    else $('#drop-dialog').showModal();
  }
});
listen('closing', () => { document.body.classList.add('closing'); feedback('正在取消任务并等待文件写入结束…'); });
// 先监听再取快照；单 worker 事件与快照恢复使用同一 ID，不通过定时器伪造进度。
(async () => { await listen('core-event', ({ payload }) => event(payload)); await attempt(refresh); })();
