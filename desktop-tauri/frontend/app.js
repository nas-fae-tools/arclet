'use strict';
const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;
const currentWindow = window.__TAURI__.window.getCurrentWindow();
const $ = selector => document.querySelector(selector);
let tasks = new Map(), config = { open_mode: 'report', monitor_enabled: true }, monitor = { enabled: true, folders: [] }, selecting = false;
let choosingInput = false;
let documents = [], receivedDocuments = false;
const isDocument = entry => entry?.kind === 'flashing_link';
const openDocument = (task, reveal = false) => invoke('open_document', { id: task.id, reveal });
// 外部编辑不接管新文件；窗口重新获得焦点时只复核已登记文档，不扫描普通 TXT。
currentWindow.listen('tauri://focus', () => {
  if (documents.length) request('document_snapshot').then(rows => { documents = rows; scheduleRender(); }).catch(feedbackError);
}).catch(console.error);
async function deleteDocuments(entries) {
  const preview = await request('document_delete_preview', { document_ids: entries.map(entry => entry.id) });
  await fileOperations.open('documents', { document_preview: preview });
}
const selected = new Set(), autoOpened = new Map(), scopes = new Map();
let taskFilter = null, visibleTasks = [], listOrder, pageTails = [], moreUnits = [];
let selectionPool = [];
const batchSize = 50;
const deviceKey = task => task.serial?.trim() && ['固件', 'Windows', 'macOS', 'Linux', 'PC', '安卓', '鸿蒙', 'iOS', '播放器', 'Web', 'Apple TV'].includes(task.log_type) ? task.serial.trim().toLowerCase() + '\0' + task.log_type : '';
const customerKey = name => name?.trim().toLowerCase() || '';
const searchBox = $('#task-search');
const searchIndex = new WeakMap();
let searchTerms = [], searchScope, composingSearch = false, searchTimer;
const normalizeSearch = value => value.normalize('NFKC').toLowerCase().replaceAll('/', '\\');
function matchesFilter(task) {
  if (taskFilter?.failures && !finalFailure(task)) return false;
  if (taskFilter && !taskFilter.failures && task.serial?.trim().toLowerCase() !== taskFilter.value) return false;
  if (!searchTerms.length) return true;
  // 仅索引本地列表字段。任务事件替换对象，旧索引随对象释放，不访问日志或链接正文。
  let text = searchIndex.get(task);
  if (text === undefined) {
    const pc = ['Windows', 'Linux', 'macOS', 'PC'].includes(task.log_type) ? 'PC' : '';
    text = normalizeSearch([task.source, task.serial, task.customer, task.log_type, pc,
      task.output, task.report, task.client_archive?.[0]].join('\n'));
    searchIndex.set(task, text);
  }
  return searchTerms.every(term => text.includes(term));
}
const resultTime = task => task.extracted_at || task.time;
const newest = (a, b) => resultTime(b) - resultTime(a) || b.id.localeCompare(a.id);
const list = $('#task-list');
const hints = bindHints($('#main-hint'));
// 提示的 Esc 处理须先于搜索框注册，防止按一次同时关闭提示和清空关键词。
const toast = bindToast($('#feedback'));
let fileDragGesture = null, fileDragInFlight = false;
const fileDragControls = 'button,input,a,select,textarea,[data-action],.task-reason,.state[tabindex]';
const typeIcons = new Map([
  ['固件', 'firmware'], ['Windows', 'windows'], ['PC', 'windows'], ['macOS', 'macos'], ['Linux', 'linux'],
  ['安卓', 'android'], ['鸿蒙', 'harmony'], ['安卓／鸿蒙', 'mobile'], ['iOS', 'ios'],
  ['播放器', 'player'], ['Apple TV', 'player'], ['Web', 'web'],
]);
function fileKind(task) {
  if (isDocument(task)) return 'txt';
  if (task.directory) return 'folder';
  if (typeIcons.has(task.log_type)) return typeIcons.get(task.log_type);
  if (/\.xlog$/i.test(task.source)) return 'mobile';
  return /\.(tgz|tar\.gz|tgz.*\.temp)$/i.test(task.source) ? 'firmware' : 'archive';
}
function canStartDrag(task) {
  if (task.directory || task.state === 'deferred' || task.source_incomplete || task.sourceIncomplete) return false;
  if (isDocument(task)) return !task.error;
  return task.cloudId ? task.dragReady : Boolean(task.source_info || task.signature);
}

// 只在用户越过拖动阈值后启动系统拖放；批量勾选和键盘交互不参与。
list.addEventListener('pointerdown', event => {
  fileDragGesture = null;
  if (selecting || fileDragInFlight || event.pointerType !== 'mouse' || event.button !== 0 || event.target.closest(fileDragControls)) return;
  const row = event.target.closest('.task[data-file-drag]');
  if (!row) return;
  // 避免 WebView2 先为选中文字启动自己的系统拖放，与任务文件的拖放冲突。
  event.preventDefault();
  row.focus({ preventScroll: true });
  fileDragGesture = { row, pointer: event.pointerId, x: event.clientX, y: event.clientY };
});
list.addEventListener('dragstart', event => {
  if (event.target.closest('.task') && !event.target.closest('.task-reason')) event.preventDefault();
});
window.addEventListener('pointermove', event => {
  const gesture = fileDragGesture;
  if (!gesture || event.pointerId !== gesture.pointer) return;
  if (selecting || event.buttons !== 1 || !gesture.row.isConnected) { fileDragGesture = null; return; }
  if (Math.max(Math.abs(event.clientX - gesture.x), Math.abs(event.clientY - gesture.y)) < 5) return;
  fileDragGesture = null;
  fileDragInFlight = true;
  // 只交接行 ID 和展示类型，实际文件始终由核心按 ID 查找并固定。
  const {id, cloudId, fileDrag} = gesture.row.dataset;
  attempt(() => invoke('drag_task_file', { id, cloudId: cloudId ?? null, kind: fileDrag }))
    .finally(() => { fileDragInFlight = false; });
}, true);
for (const event of ['pointerup', 'pointercancel', 'blur']) {
  window.addEventListener(event, () => { fileDragGesture = null; }, true);
}
window.addEventListener('keydown', event => {
  if (event.key === 'Escape' && (fileDragGesture || fileDragInFlight)) {
    fileDragGesture = null;
    event.preventDefault();
  }
}, true);
let cloudTransfers = [], cloudIdentities = [];
const decodeLogins = new Set();
const cloudActive = row => !['失败', '已取消', '已下载', '已解密', '待继续', '已解密 · 待登记', '等待分析', '未登录', '授权已过期'].includes(row.stage);
const cloudRequest = (action, args = {}) => invoke('cloud_request', { action, args });
const openCloud = (serial = null) => invoke('open_cloud', { serial });
const sourceKey = path => path.replaceAll('/', '\\').replace(/^\\\\\?\\(?=[a-z]:\\)/i, '').replace(/\\+$/, '').toLowerCase();
const identities = new Map(), transferById = new Map();
function listTasks() {
  const retrying = new Set(cloudTransfers.filter(row => row.task_id && row.stage !== '已解密').map(row => row.task_id));
  const core = [...tasks.values()].filter(task => !retrying.has(task.id)).map(task => {
    const records = identities.get(sourceKey(task.source)) || [];
    if (!records.length) return task;
    const types = new Set(records.map(row => row.label).filter(Boolean));
    const serials = new Map(records.map(row => [row.serial.toLowerCase(), row.serial]));
    if (task.serial) serials.set(task.serial.toLowerCase(), task.serial);
    if (task.log_type && task.log_type !== 'PC') types.add(task.log_type);
    const projected = { ...task, serial: serials.size === 1 ? [...serials.values()][0] : '',
      log_type: types.size === 1 ? [...types][0] : '' };
    if (taskTiming.has(task)) taskTiming.set(projected, taskTiming.get(task));
    return projected;
  });
  const coreSources = new Set(core.map(task => sourceKey(task.source)));
  for (const row of cloudTransfers) {
    if (row.core || row.covered || row.source && (!row.local || row.stage === '已解密') && coreSources.has(sourceKey(row.source))) continue;
    const complete = ['已下载', '已解密'].includes(row.stage);
    const busy = cloudActive(row);
    core.push({ id: row.task_id && retrying.has(row.task_id) ? row.task_id : 'cloud-' + row.log.id, cloudId: row.log.id, source: row.source || row.log.name,
      serial: row.log.serial, log_type: row.log.label, customer: row.customer, time: Date.parse(row.log.created) || 0,
      state: complete ? 'succeeded' : busy ? 'waiting' : 'failed', stage: transferText(row),
      error: row.error, sourceIncomplete: row.source_incomplete, dragReady: row.drag_ready, cloudFailed: row.stage === '失败',
      decodeLogin: ['未登录', '授权已过期'].includes(row.stage), historical: row.stage === '已取消' });
  }
  return [...core, ...documents.map(document => ({ ...document, source: document.path, time: document.generated_at,
    state: 'succeeded', historical: true, log_type: '刷机包链接文档', error: document.unavailable || '' }))];
}
function transferText(row) {
  if (!cloudActive(row)) return row.stage;
  return row.stage + (!row.received ? '' : ' · ' + (row.total
    ? Math.min(100, Math.floor(row.received / row.total * 100)) + '%'
    : (row.received / 1048576).toFixed(1) + ' MiB'));
}
function updateCloud(state) {
  cloudTransfers = state.transfers;
  cloudIdentities = state.identities;
  transferById.clear();
  identities.clear();
  for (const row of cloudTransfers) {
    transferById.set(row.log.id, row);
    if (row.task_id && row.stage !== '已解密') selected.delete(row.task_id);
  }
  for (const record of cloudIdentities) {
    const key = sourceKey(record.source);
    if (!identities.has(key)) identities.set(key, []);
    identities.get(key).push(record);
  }
  scheduleRender();
}

const newScope = () => ({ loaded: new Set(), folds: new Map(), scroll: 0 });
function historyScope() {
  if (searchScope) return searchScope;
  const key = taskFilter?.value || '';
  if (!scopes.has(key)) scopes.set(key, newScope());
  return scopes.get(key);
}
const finalFailure = task => task.state === 'failed' && (!task.cloudId || task.cloudFailed) && !task.waiting_retry;
function taskGroup(task) {
  if (isDocument(task)) return 'document:' + task.id;
  if (finalFailure(task)) return 'task:' + task.id;
  const customer = customerKey(task.customer), device = deviceKey(task);
  return customer ? 'customer:' + customer : device ? 'device:' + device : 'task:' + task.id;
}
function taskPinned(task) {
  return active(task) || (!task.historical && task.state !== 'succeeded' && !finalFailure(task));
}
function shownTasks(entries) {
  const order = config.task_order === 'oldest' ? -1 : 1;
  if (listOrder !== order) { scopes.clear(); if (searchScope) searchScope = newScope(); list.scrollTop = 0; listOrder = order; }
  const scope = historyScope();
  const pinned = [], units = [], families = new Map();
  const matching = entries.filter(matchesFilter);
  $('#task-search-count').textContent = searchScope ? matching.length + ' 项' : '';
  for (const task of matching.sort(newest)) {
    if (taskPinned(task)) { pinned.push({task}); continue; }
    // 搜索按记录分页，不让同客户、同设备的最新一行遮住旧命中。
    const key = searchScope ? task.id : taskGroup(task);
    if (!families.has(key)) {
      const unit = {task, key, children: []};
      families.set(key, unit);
      units.push(unit);
    } else families.get(key).children.push(task);
  }
  units.sort((a,b) => order * newest(a.task,b.task));
  pinned.sort((a,b) => priority(a.task) - priority(b.task) || order * newest(a.task,b.task));
  for (const key of scope.loaded) if (!families.has(key)) scope.loaded.delete(key);
  for (const key of scope.folds.keys()) if (!families.has(key)) scope.folds.delete(key);
  for (const unit of units) {
    if (scope.loaded.size < batchSize) scope.loaded.add(unit.key);
  }
  moreUnits = units.filter(unit => !scope.loaded.has(unit.key));
  pageTails = [];
  return [...pinned, ...units.filter(unit => scope.loaded.has(unit.key)).flatMap(unit => {
    const fold = scope.folds.get(unit.key);
    const children = unit.children.sort((a,b) => order * newest(a,b));
    const visible = fold?.open ? children.slice(0, fold.limit) : [];
    if (visible.length && visible.length < children.length) pageTails.push({key:unit.key, id:visible.at(-1).id});
    return [unit, ...visible.map(task => ({task, key:unit.key}))];
  })];
}
function priority(task) {
  return task.state === 'running' ? 0 : active(task) ? 1 : 2;
}
function loadHistory() {
  list.querySelectorAll('.task-reason:not([hidden])').forEach(tip => { tip.hidden = true; });
  const scope = historyScope();
  const bounds = list.getBoundingClientRect();
  let changed = false;
  for (const tail of pageTails) {
    const row = list.querySelector('[data-id="' + CSS.escape(tail.id) + '"]');
    const bottom = row?.getBoundingClientRect().bottom;
    if (bottom > bounds.top && bottom <= bounds.bottom + 64) {
      scope.folds.get(tail.key).limit += batchSize;
      changed = true;
    }
  }
  if (moreUnits.length && list.scrollHeight - list.scrollTop - list.clientHeight <= 64) {
    for (const unit of moreUnits.slice(0, batchSize)) scope.loaded.add(unit.key);
    changed = true;
  }
  if (changed) render();
}
list.addEventListener('scroll', loadHistory, { passive: true });
function changeFilter(label = '', failures = false) {
  const value = failures ? '\0failures' : label.trim().toLowerCase();
  if ((taskFilter?.value || '') === value) return;
  historyScope().scroll = list.scrollTop;
  taskFilter = value ? {value, label, failures} : null;
  $('#device-empty span').textContent = failures ? '暂无失败任务' : '这个设备暂无本地日志';
  if (searchScope) searchScope = newScope();
  selected.clear();
  render();
  list.scrollTop = historyScope().scroll;
}
$('#clear-device-filter').onclick = () => changeFilter();
function applySearch() {
  clearTimeout(searchTimer);
  const query = normalizeSearch(searchBox.value).trim().split(/\s+/).filter(Boolean);
  $('#task-search-clear').hidden = !searchBox.value;
  if (query.join(' ') === searchTerms.join(' ')) return;
  if (!searchScope) historyScope().scroll = list.scrollTop;
  searchTerms = query;
  searchScope = query.length ? newScope() : null;
  closeTaskMenu(false);
  selected.clear();
  render();
  list.scrollTop = historyScope().scroll;
}
function scheduleSearch() {
  clearTimeout(searchTimer);
  $('#task-search-clear').hidden = !searchBox.value;
  if (!searchBox.value.trim()) return applySearch();
  // 输入等待期间不能让旧勾选或已展开的批量菜单误操作上一组记录。
  if (selecting && selected.size) {
    closeTaskMenu(false);
    for (const id of selected) {
      const row = renderedRows.get(id)?.row;
      if (!row) continue;
      row.classList.remove('selected');
      row.querySelector('.task-check').checked = false;
    }
    selected.clear();
    updateSelection();
  }
  searchTimer = setTimeout(applySearch, 100);
}
function clearSearch() {
  searchBox.value = '';
  applySearch();
  searchBox.focus({preventScroll: true});
}
searchBox.addEventListener('compositionstart', () => { composingSearch = true; clearTimeout(searchTimer); });
searchBox.addEventListener('compositionend', () => { composingSearch = false; scheduleSearch(); });
searchBox.oninput = event => { if (!event.isComposing && !composingSearch) scheduleSearch(); };
searchBox.onkeydown = event => {
  if (event.isComposing || composingSearch) return;
  if (event.key === 'Enter') applySearch();
};
$('#task-search-clear').onclick = clearSearch;
document.addEventListener('keydown', event => {
  if (event.key === 'Escape' && !event.defaultPrevented && !event.isComposing && !composingSearch && !document.querySelector('dialog[open]')) {
    // 原生 search 控件也会响应 Esc，逐层关闭时不能连带清空关键词。
    if (!taskMenu.hidden) closeTaskMenu();
    else if (!monitorMenu.hidden) closeMonitor(true);
    else if ($('.task-reason:not([hidden])')) $('.task-reason:not([hidden])').hidden = true;
    else if (selecting && !batchBusy) {
      $('#selection').click();
      $('#selection').focus();
    }
    else if (searchBox.value) clearSearch();
    else if (taskFilter) changeFilter();
    else return;
    event.preventDefault();
    return;
  }
  if (!event.ctrlKey || event.altKey || event.shiftKey || event.key.toLowerCase() !== 'f' || document.querySelector('dialog[open]')) return;
  event.preventDefault();
  closeTaskMenu(false);
  closeMonitor();
  searchBox.focus();
  searchBox.select();
});
function renderFilter(entries) {
  const count = taskFilter ? entries.filter(matchesFilter).length : 0;
  const caption = $('#device-filter-caption');
  caption.textContent = taskFilter ? taskFilter.label + ' · ' + count + ' 份' : '';
  caption.dataset.hint = caption.textContent;
  $('#device-filter-bar').hidden = !taskFilter;
}
function icon(name) {
  const svg = document.createElementNS('http://www.w3.org/2000/svg', 'svg');
  svg.dataset.themeIcon = name;
  svg.setAttribute('aria-hidden', 'true');
  if (taskMenuPaths[name]) {
    const path = document.createElementNS(svg.namespaceURI, 'path');
    path.setAttribute('d', taskMenuPaths[name]);
    svg.setAttribute('viewBox', '0 0 24 24');
    svg.append(path);
  } else {
    const use = document.createElementNS(svg.namespaceURI, 'use');
    use.setAttribute('href', `assets/symbols.svg#icon-${name}`);
    svg.append(use);
  }
  return svg;
}
function feedback(text, kind) {
  $('#feedback-text').textContent = String(text);
  $('#feedback-log').hidden = kind !== 'error';
  toast.show(text, kind);
}
const feedbackError = error => feedback(error, 'error');
async function attempt(action) { try { return await action(); } catch (error) { feedbackError(error); return null; } }
const request = (method, args = {}) => invoke('core_request', { method, args });
const fileOperations = mountFileOperations(request, feedback);
const auxiliary = (label, section = null) => attempt(() => invoke('open_auxiliary', { label, section }));
async function openResult(task, report) { await attempt(() => invoke('open_result', { id: task.id, report })); }
const active = task => task && (task.waiting_retry || ['running', 'waiting', 'deferred'].includes(task.state));
const selectable = task => Boolean(task && !task.cloudId && !active(task) &&
  (isDocument(task) || tasks.has(task.id) && !active(tasks.get(task.id))));
const batchSelection = () => selectionPool.filter(task => selected.has(task.id) && selectable(task));
let batchBusy = false;
const archivable = task => task && !isDocument(task) && !task.cloudId && !task.directory && !task.client_output_id && !/\.zip$/i.test(task.source) && !active(task) && task.state !== 'failed';
async function startArchive(params) {
  if (!config.archive_dir) {
    await auxiliary('settings', 'folders');
    feedback('请先设置归档目录，然后重新打开归档。');
    return;
  }
  await fileOperations.open('archive', params);
}
function renderMonitor() {
  const folders = monitor.folders || [];
  const warning = folders.some(folder => ['partial', 'unavailable'].includes(folder.state));
  const initializing = folders.some(folder => folder.state === 'initializing');
  const text = !monitor.enabled ? '自动监控已暂停' : !folders.length ? '未设置监控目录' : warning ? '监控目录需检查' : initializing ? '正在初始化监控' : '自动监控中';
  $('#monitor span').textContent = text;
  $('#check-monitor').hidden = !warning || !monitor.enabled;
  $('#pick-input strong').textContent = warning && monitor.enabled ? '监控目录需要检查'
    : monitor.enabled && folders.length ? '正在等待新日志' : '拖入日志包或已解压目录';
  $('#monitor .dot').classList.toggle('warning', monitor.enabled && warning);
  $('#monitor .dot').classList.toggle('paused', !monitor.enabled || !folders.length || warning || initializing);
  $('#monitor').dataset.hint = folders.map(folder => `${folder.path}：${folder.error || (folder.mode === 'polling' ? '兼容轮询' : folder.state === 'ready' ? '原生监听已就绪' : '正在初始化')}`).join('\n') || '在目录管理中添加文件夹，启动时不会自动分析已有包。';
  $('#toggle-monitor span:last-child').textContent = config.monitor_enabled ? '暂停监控' : '启用监控';
  $('#toggle-monitor path').setAttribute('d', config.monitor_enabled ? 'M8 5v14m8-14v14' : 'M7 4l12 8-12 8Z');
  $('#toggle-monitor').disabled = !config.watch_dirs?.length;
  $('#scan-monitor').disabled = !config.watch_dirs?.length || !config.monitor_enabled;
  const options = document.querySelectorAll('#completion-menu [data-mode]');
  options.forEach(item => item.setAttribute('aria-checked', String(item.dataset.mode === config.open_mode)));
  const activeOption = [...options].find(item => item.dataset.mode === config.open_mode);
  $('#completion-label').textContent = '完成后：' + (activeOption?.textContent || '打开报告');
}
const taskMenu = $('#task-menu');
let menuTask = '', pointerRow = '', restoreMenuFocus;
let lastFocusedTask = '';
listen('ball-show-failures', () => {
  if (selecting && !batchBusy) $('#selection').click();
  if (searchBox.value) clearSearch();
  changeFilter('失败任务', true);
  list.scrollTop = 0;
});
document.addEventListener('focusin', event => {
  lastFocusedTask = event.target.closest?.('.task')?.dataset.id || lastFocusedTask;
});
listen('ball-restore-main', () => {
  const root = document.documentElement;
  root.removeAttribute('data-keyboard-navigation');
  document.body.setAttribute('data-restored-by-ball', '');
  const row = lastFocusedTask ? document.getElementById('task-' + lastFocusedTask) : null;
  const bounds = row?.getBoundingClientRect();
  const viewport = list.getBoundingClientRect();
  const visible = bounds && bounds.bottom > viewport.top && bounds.top < viewport.bottom;
  (visible ? row : $('#drop-area')).focus({ preventScroll: true });
});
document.addEventListener('pointermove', event => {
  if (event.movementX || event.movementY) document.body.removeAttribute('data-restored-by-ball');
});
function closeTaskMenu(restore = true) {
  if (taskMenu.hidden) return;
  taskMenu.hidden = true;
  const row = document.getElementById('task-' + menuTask);
  menuTask = '';
  if (restore) {
    const target = restoreMenuFocus?.isConnected ? restoreMenuFocus :
      restoreMenuFocus?.dataset.action === 'more' ? row?.querySelector('[data-action="more"]') : row;
    target?.focus({ preventScroll: true });
  }
  updateTaskHighlight();
}
function removeTask(task) {
  if (isDocument(task)) return request('document_hide', { id: task.id });
  return task.cloudId ? cloudRequest('remove_task', { id: task.cloudId })
    : request('remove', { task_ids: [task.id] });
}
async function taskDeleteOptions(entries, batch = false) {
  if (batch) {
    const scopes = Object.fromEntries(entries.filter(task => !isDocument(task)).map(task => [task.id, [true, true]]));
    const available = Object.keys(scopes).length ? await request('batch_options', { scopes }) : {};
    return entries.filter(task => selected.has(task.id) && selectable(task)).map(task => {
      const [sources, results] = available[task.id] || [false, false];
      return {task, batch, sources, results, documents: isDocument(task) && !task.error};
    });
  }
  return Promise.all(entries.map(async task => ({
    task,
    ...(isDocument(task) ? { documents: !task.error, sources: false, results: false }
      : task.cloudId ? await cloudRequest('delete_options', { id: task.cloudId })
      : await request('task_delete_options', { task_ids: [task.id] })),
  })));
}
async function batchAction(label, action) {
  if (batchBusy) return;
  batchBusy = true;
  updateSelection();
  $('#selection-count').textContent = label + '中…';
  try {
    const result = await action();
    const summary = label === '删除' ? deletionSummary(result) : `已移除 ${result.completed} 项任务。`;
    if (result.failures.length) feedbackError((result.completed ? summary + '\n' : '') + result.failures.join('\n'));
    else if (result.completed) feedback(summary, 'success');
    else feedback('选择已失效，请重新选择。');
  } finally {
    batchBusy = false;
    updateSelection();
  }
}
function deletionSummary(result) {
  const parts = [];
  if (result.deleted_sources) parts.push(`${result.deleted_sources} 份原包`);
  if (result.deleted_results) parts.push(`${result.deleted_results} 份解压结果`);
  return `已删除 ${parts.join('、') || result.completed + ' 项'}。`;
}
function confirmSourceDeletion(scopes) {
  const dialog = $('#delete-confirm');
  const ranges = Object.values(scopes);
  const sources = ranges.filter(([source]) => source).length;
  const results = ranges.filter(([, result]) => result).length;
  $('#delete-scope').textContent = `将删除 ${sources} 项任务的原包` +
    (results ? `和 ${results} 项任务的解压结果（含报告）。` : '，保留解压结果和报告。');
  dialog.returnValue = 'cancel';
  return new Promise(resolve => {
    dialog.addEventListener('close', () => resolve(dialog.returnValue === 'delete'), {once: true});
    dialog.showModal();
  });
}
function removeSelected(entries) {
  return batchAction('移除', () => request('batch_remove', {
    task_ids: entries.filter(task => !isDocument(task)).map(task => task.id),
    document_ids: entries.filter(isDocument).map(task => task.id),
  }));
}
async function runFileDeletion(entries, sources, results) {
  if (entries[0]?.batch) {
    const scopes = Object.fromEntries(entries.filter(({task}) => !isDocument(task) && selected.has(task.id) && selectable(task))
      .map(entry => [entry.task.id, [sources && entry.sources, results && entry.results]])
      .filter(([, scope]) => scope.some(Boolean)));
    if (!Object.keys(scopes).length) return feedback('选择已失效，请重新选择。');
    if (sources && !await confirmSourceDeletion(scopes)) return;
    // 确认期间任务可能转入分析或云端传输，禁止对已离开选择范围的项目继续操作。
    if (Object.keys(scopes).some(id => !selected.has(id) || !selectable(tasks.get(id)))) {
      return feedback('任务状态已变化，请重新选择删除范围。');
    }
    return batchAction('删除', () => request('batch_delete', { scopes }));
  }
  const failures = [];
  let completed = '';
  for (const {task, sources: hasSource, results: hasResult} of entries) {
    // 文档不属于日志删除的任何 fallback；混合选择只操作菜单明确选择的类别。
    if (isDocument(task)) continue;
    const scope = { sources: sources && hasSource, results: results && hasResult };
    try {
      if (scope.sources || scope.results) {
        const outcome = task.cloudId
          ? await cloudRequest('delete', { id: task.cloudId, ...scope })
          : await request('task_delete', { task_ids: [task.id], ...scope });
        if (outcome.completed) completed = deletionSummary(outcome);
        failures.push(...outcome.failures);
      } else if (sources && !hasSource && !hasResult) {
        await removeTask(task);
        completed = '已移除任务。';
      }
    } catch (error) {
      failures.push(String(error));
    }
  }
  if (failures.length) feedbackError((completed ? completed + '\n' : '') + failures.join('\n'));
  else if (completed) feedback(completed, 'success');
}
function addDeleteOptions(panel, entries) {
  const documentEntries = entries.filter(entry => entry.documents);
  if (documentEntries.length) menuButton('删除刷机包链接文档（' + documentEntries.length + ' 份）…', () => deleteDocuments(documentEntries.filter(entry => !entry.batch || selected.has(entry.task.id)).map(entry => entry.task)), false, panel);
  const options = [
    ['仅源日志包', true, false],
    ['仅解压结果（含报告）', false, true],
    ['源日志包和解压结果', true, true],
  ];
  for (const [label, sources, results] of options) {
    if (sources && !entries.some(entry => entry.sources) || results && !entries.some(entry => entry.results)) continue;
    const count = entries.filter(entry => sources && entry.sources || results && entry.results).length;
    const title = entries[0].batch ? `${label}（${count} 项）${sources ? '…' : ''}` : label;
    const option = menuButton(title, () => runFileDeletion(entries, sources, results), false, panel);
    if (sources) option.classList.add('destructive');
  }
}

let highlighted = null;
function updateTaskHighlight() {
  const focus = document.activeElement;
  const focusedRow = focus.closest('.task')?.dataset.id;
  const id = menuTask || (focus.matches(':focus-visible') ? focusedRow : '') || pointerRow || focusedRow;
  const row = id ? document.getElementById('task-' + id) : null;
  if (row === highlighted && Boolean(menuTask) === row?.classList.contains('task-menu-target')) return;
  const affected = [highlighted, row];
  highlighted = row;
  for (const entry of affected) {
    if (!entry) continue;
    entry.classList.toggle('task-menu-target', entry === row && Boolean(menuTask));
    const showActions = !selecting && entry === row;
    entry.classList.toggle('task-actions-visible', showActions);
    if (showActions) {
      const actions = entry.querySelector('.task-actions');
      entry.style.setProperty('--action-width', actions.offsetWidth + 'px');
    }
  }
}
const taskMenuPaths = {
  locate: 'M10 19H3V5h7l2 3h9v3M3 10h10M20 16a4 4 0 1 1-8 0 4 4 0 1 1 8 0M19 19l3 3',
  report: 'M5 3h9l5 5v13H5zM14 3v5h5M9 17v-3m3 3v-6m3 6v-4',
  priority: 'M5 4h14M6 13l6-6 6 6M12 7v14',
  related: 'M17 10a7 7 0 1 1-14 0 7 7 0 1 1 14 0M15 15l6 6',
  copy: 'M8 8h12v13H8zM4 16V3h12v2', archive: 'M3 4h18v5H3zM5 9v11h14V9M10 13h4',
  remove: 'M4 6h16M4 11h11M4 16h5M13 18h8', delete: 'M4 7h16M9 7V4h6v3m3 0-1 13H7L6 7m4 4v5m4-5v5',
};
function menuButton(label, action, disabled = false, parent = taskMenu.firstElementChild, graphic = '') {
  const button = document.createElement('button');
  button.type = 'button';
  button.setAttribute('role', 'menuitem');
  button.tabIndex = -1;
  const text = document.createElement('span');
  text.className = 'task-menu-label';
  text.textContent = label;
  if (graphic) {
    const glyph = icon(graphic);
    glyph.classList.add('task-menu-icon');
    if (graphic === 'delete') button.classList.add('destructive');
    button.append(glyph);
  }
  button.append(text);
  button.disabled = disabled;
  button.onclick = () => { closeTaskMenu(); attempt(action); };
  parent.append(button);
  return button;
}
function dismissSubmenu() {
  const panel = taskMenu.querySelector('.task-submenu:not([hidden])');
  if (!panel) return;
  panel.hidden = true;
  panel.style.maxWidth = '';
  panel.style.right = '';
  panel.trigger.setAttribute('aria-expanded', 'false');
  return panel.trigger;
}
function taskMenuItems(panel) {
  return [...panel.querySelectorAll(':scope > button:not(:disabled, [hidden])')];
}
const taskMenuInset = 4;
function positionTaskPanel(panel, x, y, upFrom) {
  const { offsetWidth: width, offsetHeight: height } = panel;
  if (upFrom !== undefined && y + height > innerHeight - taskMenuInset) y = upFrom - height;
  panel.style.left = Math.max(taskMenuInset, Math.min(x, innerWidth - width - taskMenuInset)) + 'px';
  panel.style.top = Math.max(taskMenuInset, Math.min(y, innerHeight - height - taskMenuInset)) + 'px';
}
function placePointerTaskMenu(panel, x, y) {
  const { offsetWidth: width, offsetHeight: height } = panel;
  const left = x + width > innerWidth - taskMenuInset ? x - width : x;
  const top = y + height > innerHeight - taskMenuInset ? y - height : y;
  positionTaskPanel(panel, left, top);
}

function placeTaskMenu(panel, x, y, upFrom) {
  // 只在右半区预留子菜单空间，保持左侧文件名尽可能可见。
  const width = panel.offsetWidth;
  const right = innerWidth - taskMenuInset;
  let reserve = 0;
  for (const submenu of taskMenu.querySelectorAll('.task-submenu')) {
    submenu.hidden = false;
    const needed = submenu.offsetWidth;
    submenu.hidden = true;
    if (width + needed <= right - innerWidth / 2) reserve = Math.max(reserve, needed);
  }
  positionTaskPanel(panel, Math.max(innerWidth / 2, Math.min(x, right - width - reserve)), y, upFrom);
}
function menuGroup(label, graphic) {
  const parent = taskMenu.firstElementChild;
  const trigger = menuButton(label, () => {}, false, parent, graphic);
  const panel = document.createElement('div');
  panel.className = 'popover task-menu-panel task-submenu';
  panel.setAttribute('role', 'menu');
  panel.setAttribute('aria-label', label);
  panel.hidden = true;
  panel.trigger = trigger;
  taskMenu.append(panel);
  trigger.setAttribute('aria-haspopup', 'menu');
  trigger.setAttribute('aria-expanded', 'false');
  function expand(focus) {
    if (panel.hidden) {
      dismissSubmenu();
      const rowBounds = trigger.getBoundingClientRect();
      const bounds = parent.getBoundingClientRect();
      panel.hidden = false;
      trigger.setAttribute('aria-expanded', 'true');
      const leftSpace = bounds.left - taskMenuInset;
      const rightSpace = innerWidth - taskMenuInset - bounds.right;
      // 右侧放不下时用左侧；两边都不够宽时在较宽的一侧折行，保留主菜单。
      const openLeft = panel.offsetWidth > rightSpace && leftSpace > rightSpace;
      panel.style.maxWidth = Math.min(248, openLeft ? leftSpace : rightSpace) + 'px';
      positionTaskPanel(panel, openLeft ? bounds.left - panel.offsetWidth : bounds.right, rowBounds.top);
      if (openLeft) {
        // 异步更新菜单文案时仍紧贴主菜单，鼠标可以直接移入。
        panel.style.left = '';
        panel.style.right = innerWidth - bounds.left + 'px';
      }
    }
    if (focus) (taskMenuItems(panel)[0] || panel).focus({ preventScroll: true });
  }
  trigger.onpointerenter = () => expand(false);
  trigger.onclick = () => expand(true);
  trigger.onkeydown = event => {
    if (event.key !== 'ArrowRight') return;
    event.preventDefault();
    expand(true);
  };
  return panel;
}
function taskMenuSeparator() {
  const separator = document.createElement('hr');
  separator.setAttribute('role', 'separator');
  taskMenu.firstElementChild.append(separator);
}
async function loginForDecode(id) {
  if (decodeLogins.has(id)) return;
  decodeLogins.add(id);
  render();
  try {
    await cloudRequest('decode-login', { id });
  } catch (error) {
    if (String(error) !== '已取消') feedbackError(error);
  } finally {
    decodeLogins.delete(id);
    render();
  }
}

function primaryTaskAction(task) {
  if (isDocument(task)) return task.error ? null : { key: 'document', label: '打开 TXT 文档', icon: 'report', run: () => openDocument(task) };
  if (task.cloudId) {
    if (task.decodeLogin) return null;
    if (active(task)) return { key: 'cancel', label: '取消下载或处理', icon: 'close', run: () => cloudRequest('cancel', { id: task.cloudId }) };
    if (task.state !== 'succeeded') return {
      key: 'retry', label: task.sourceIncomplete ? '重新下载原包' : task.stage === '已解密 · 待登记' ? '重试登记' : '重试', icon: 'refresh',
      run: () => cloudRequest('retry', { id: task.cloudId }),
    };
    return null;
  }
  if (task.state === 'succeeded') {
    if (task.report) return { key: 'report', label: '打开报告', icon: 'report', run: () => openResult(task, true) };
    if (task.client_output_id) return task.output ? { key: 'folder', label: '打开结果目录', icon: 'folder', run: () => openResult(task, false) } : null;
    return { key: 'retry', label: '重新分析', icon: 'refresh', run: () => request('reanalyze', { id: task.id }) };
  }
  if (task.state === 'interrupted' || finalFailure(task) && (!task.source_incomplete || /\.zip$/i.test(task.source))) {
    return { key: 'retry', label: /\.zip$/i.test(task.source) ? '重试解压' : '重试分析', icon: 'refresh', run: () => /\.zip$/i.test(task.source) ? request('retry_input', { id: task.id }) : enqueue([task.source], false) };
  }
  return null;
}
function showTaskMenu(task, row, event, anchor) {
  if (selecting) return;
  hints.close();
  closeTaskMenu(false);
  list.querySelectorAll('.task-reason:not([hidden])').forEach(tip => { tip.hidden = true; });
  const panel = document.createElement('div');
  panel.className = 'popover task-menu-panel';
  panel.setAttribute('role', 'menu');
  panel.setAttribute('aria-label', '任务操作');
  taskMenu.replaceChildren(panel);
  menuTask = task.id;
  restoreMenuFocus = anchor || row;
  const complete = task.state === 'succeeded';
  const primary = primaryTaskAction(task);
  if (isDocument(task)) {
    if (primary) menuButton(primary.label, primary.run, false, panel, primary.icon);
    menuButton('定位文档', () => openDocument(task, true), Boolean(task.error), panel, 'locate');
    menuButton('复制文档路径', async () => {
      const { path } = await request('document_details', { id: task.id });
      await navigator.clipboard.writeText(path);
    }, Boolean(task.error), panel, 'copy');
    menuButton('查看同设备记录', () => changeFilter(task.serial), false, panel);
    if (!task.error) menuButton('删除文档…', () => deleteDocuments([task]), false, panel, 'delete');
    menuButton('从列表移除', () => removeTask(task), false, panel, 'remove');
    taskMenu.hidden = false;
    const rect = (anchor || row).getBoundingClientRect();
    if (event.type === 'contextmenu' && event.clientX) placePointerTaskMenu(panel, event.clientX, event.clientY);
    else positionTaskPanel(panel, rect.left, rect.bottom + 4, rect.top - 4);
    taskMenuItems(panel)[0]?.focus({ preventScroll: true });
    updateTaskHighlight();
    return;
  }
  if (!task.cloudId && task.state === 'waiting' && !task.waiting_retry) {
    menuButton('优先分析', async () => {
      await request('prioritize', { id: task.id });
      feedback('已移到等待队列最前面。', 'success');
    }, false, panel, 'priority');
  }
  if (!task.cloudId && active(task)) {
    const label = task.state === 'running' ? '停止分析' : '取消等待';
    menuButton(label, () => request('stop_task', { id: task.id }), false, panel, 'close');
  }
  if (task.decodeLogin) menuButton('登录', () => loginForDecode(task.cloudId), decodeLogins.has(task.cloudId), panel);
  if (primary) menuButton(primary.label, primary.run, false, panel, primary.icon);
  const analyzed = complete && !task.cloudId && !task.client_output_id && !task.client_archive;
  if (analyzed && task.output) menuButton('打开解压目录', () => openResult(task, false), false, panel, 'folder');

  let locate, reanalyze, directory;
  if (!task.cloudId) {
    locate = menuButton(task.directory ? '打开源目录' : '定位日志包',
      () => invoke('open_task_source', { id: task.id }), true, panel, 'locate');
    if (analyzed && primary?.key !== 'retry') {
      reanalyze = menuButton('重新分析', () => request('reanalyze', { id: task.id }), false, panel, 'refresh');
      reanalyze.hidden = !task.report;
    }
  }
  const related = menuGroup('相关日志', 'related');
  if (task.serial?.trim()) menuButton('查看同设备日志', () => changeFilter(task.serial), false, related);
  const customerHistory = task.customer && row.querySelector('.history-toggle[aria-expanded="false"]');
  if (customerHistory) menuButton('展开该客户的日志', () => customerHistory.click(), false, related);
  menuButton('查询云端日志', () => openCloud(task.serial), false, related);

  const pcLog = ['Windows', 'macOS', 'Linux', 'PC'].includes(task.log_type);
  const canDecode = !task.cloudId && !active(task) && !task.directory && !task.client_archive && /\.zip$/i.test(task.source);
  const checkLegacyZip = canDecode && task.historical && task.log_type === 'PC';
  const copyError = !active(task) && (task.state === 'failed' && !task.decodeLogin || complete && task.error);
  const decodeButtons = [];
  if (copyError) {
    menuButton('查看失败原因', () => row.querySelector('.state')?.focus(), false, panel, 'report');
    menuButton('复制失败原因', () => navigator.clipboard.writeText(taskReason(task)), false, panel, 'copy');
  }
  if (!task.cloudId) {
    const copies = menuGroup('复制', 'copy');
    menuButton('复制源路径', () => copyLocation(task.id, 'source'), false, copies);
    if (complete) directory = menuButton('复制日志目录路径', () => copyLocation(task.id, 'directory'), true, copies);
  }
  if (archivable(task)) menuButton('归档原包…', () => startArchive({ task_ids: [task.id] }), false, panel, 'archive');
  if (canDecode && (!pcLog || checkLegacyZip)) {
    for (const platform of ['安卓／鸿蒙', 'iOS']) {
      const decode = menuButton('解密 ' + platform + ' 日志', () => request('decode_input', { id: task.id, platform }), false, panel);
      decode.hidden = checkLegacyZip;
      decodeButtons.push(decode);
    }
  }
  if (!active(task)) menuButton('从列表移除', () => removeTask(task), false, panel, 'remove');
  taskMenu.hidden = false;
  const rect = (anchor || row).getBoundingClientRect();
  const pointer = event.type === 'contextmenu' && (event.button === 2 || event.pointerType || event.clientX || event.clientY);
  const x = event.clientX, y = event.clientY;
  const positionMenu = () => {
    if (pointer) placePointerTaskMenu(panel, x, y);
    else if (anchor) placeTaskMenu(panel, rect.right - panel.offsetWidth, rect.bottom + 4, rect.top - 4);
    else positionTaskPanel(panel, rect.left, rect.bottom, rect.top);
  };
  positionMenu();
  taskMenuItems(panel)[0]?.focus({ preventScroll: true });
  updateTaskHighlight();
  taskDeleteOptions([task]).then(entries => {
    if (taskMenu.hidden || taskMenu.firstElementChild !== panel) return;
    const [{ sources, results }] = entries;
    if (sources || results) {
      taskMenuSeparator();
      addDeleteOptions(menuGroup('删除文件', 'delete'), entries);
    }
    if (!taskMenu.querySelector('.task-submenu:not([hidden])')) positionMenu();
  }).catch(error => {
    if (!taskMenu.hidden && taskMenu.firstElementChild === panel) feedbackError(error);
  });
  if (locate) request('source_details', { id: task.id, check_legacy_zip: checkLegacyZip, hint: true }).then(location => {
    if (taskMenu.hidden || !taskMenu.contains(locate)) return;
    locate.lastElementChild.textContent = location.label;
    locate.disabled = !location.location;
    if (directory) directory.disabled = !location.directory;
    if (reanalyze) reanalyze.hidden = !location.reanalyze;
    if (location.legacy_zip_can_decode) {
      for (const button of decodeButtons) button.hidden = false;
    }
    if (!taskMenu.querySelector('.task-submenu:not([hidden])')) positionMenu();
  }).catch(() => {});
}
document.addEventListener('pointerdown', event => {
  if (!taskMenu.hidden && !taskMenu.contains(event.target)) {
    if (event.target.closest('#delete-selected') === restoreMenuFocus) {
      event.preventDefault();
      return;
    }
    closeTaskMenu(false);
  }
  if (!monitorMenu.hidden && !event.target.closest('.monitor-wrap')) closeMonitor();
}, true);
window.addEventListener('blur', () => {
  closeTaskMenu(false);
  if (!monitorMenu.hidden) closeMonitor();
});
taskMenu.addEventListener('pointerover', event => {
  const item = event.target.closest('button');
  if (item?.parentElement === taskMenu.firstElementChild && !item.hasAttribute('aria-haspopup')) dismissSubmenu();
});
window.addEventListener('resize', () => closeTaskMenu());
taskMenu.addEventListener('keydown', event => {
  const panel = event.target.closest('.task-menu-panel');
  if (event.key === 'Escape' || event.key === 'ArrowLeft' && panel?.classList.contains('task-submenu')) {
    event.preventDefault();
    event.stopPropagation();
    const trigger = dismissSubmenu();
    if (trigger) trigger.focus(); else closeTaskMenu();
    return;
  }
  if (event.key === 'Tab') { closeTaskMenu(); return; }
  if (!panel || !['ArrowDown', 'ArrowUp', 'Home', 'End'].includes(event.key)) return;
  const items = taskMenuItems(panel);
  const index = items.indexOf(document.activeElement);
  const next = event.key === 'Home' ? 0 : event.key === 'End' ? items.length - 1 :
    (index + (event.key === 'ArrowDown' ? 1 : -1) + items.length) % items.length;
  event.preventDefault();
  if (panel === taskMenu.firstElementChild) dismissSubmenu();
  items[next]?.focus();
});
const taskTiming = new WeakMap();
let durationTimer = 0;
function rememberTask(task) {
  taskTiming.set(task, performance.now());
  tasks.set(task.id, task);
  if (active(task)) selected.delete(task.id);
}
function formatDuration(milliseconds, running) {
  const seconds = Math.max(0, milliseconds) / 1000;
  const whole = Math.floor(seconds);
  const prefix = running ? '已用 ' : '';
  const twoDigits = part => String(part).padStart(2, '0');
  if (seconds < 60) {
    const number = running ? (whole || '<1') : (seconds < 0.1 ? '<0.1' : seconds.toFixed(1));
    return prefix + number + ' 秒';
  }
  const minutes = twoDigits(Math.floor(whole / 60) % 60);
  const tail = twoDigits(whole % 60) + '秒';
  return prefix + (whole < 3600 ? Math.floor(whole / 60) + '分' + tail
    : Math.floor(whole / 3600) + '小时' + minutes + '分' + tail);
}
function paintDuration(element, task) {
  const running = task.state === 'running' && task.runs > 0 && taskTiming.has(task);
  const elapsed = (task.elapsed_ms || 0) + (running ? performance.now() - taskTiming.get(task) : 0);
  element.textContent = '· ' + formatDuration(elapsed, running);
  element.dataset.hint = '实际处理耗时：' + (elapsed / 1000).toFixed(3) + ' 秒\n处理次数：' + (task.runs || '未知');
}
function syncDurationTimer() {
  const visibleRunning = list.querySelector('.task-duration[data-running]');
  if (visibleRunning && !durationTimer) {
    durationTimer = setInterval(() => {
      for (const element of list.querySelectorAll('.task-duration[data-running]')) {
        const task = renderedRows.get(element.closest('.task').dataset.id)?.task;
        if (task) paintDuration(element, task);
      }
    }, 1000);
  }
  if (!visibleRunning && durationTimer) {
    clearInterval(durationTimer);
    durationTimer = 0;
  }
}
function taskReason(task) {
  return task.error || task.report_unavailable || (task.historical ? '上次失败，未保存原因' : '未获取到失败原因');
}
function positionTaskTip(tip, anchor) {
  const {left, top, bottom} = anchor.getBoundingClientRect();
  const width = Math.min(420, innerWidth - 24);
  tip.hidden = false;
  tip.style.width = width + 'px';
  tip.style.left = Math.min(left, innerWidth - width - 12) + 'px';
  const height = tip.offsetHeight;
  tip.style.top = (bottom + height + 8 <= innerHeight ? bottom + 5 : Math.max(6, top - height - 5)) + 'px';
}
const renderedRows = new Map();
let groupedRows = [], previousTasks = new Map(), renderFrame = 0, historyReady = false;
let receivedConfig = false, receivedMonitor = false;
const removedBeforeHistory = new Set();
const progressRows = new Map();
let fullRefresh = false;
function scheduleRender(progress) {
  if (!progress) fullRefresh = true;
  else progressRows.set(progress.id, progress);
  if (!renderFrame) renderFrame = requestAnimationFrame(() => {
    if (fullRefresh) return render(false);
    renderFrame = 0;
    // 阶段和字节变化不会改变排序、折叠或选择，只触碰对应行。
    for (const [id, task] of progressRows) {
      const record = renderedRows.get(id);
      if (!record || record.task.cloudId !== task.cloudId) continue;
      record.task = task;
      record.state.textContent = taskStateText(task);
      if (record.duration) paintDuration(record.duration, task);
    }
    progressRows.clear();
  });
}
function orderChanged(task, previous) {
  return !previous || resultTime(task) !== resultTime(previous)
    || taskPinned(task) !== taskPinned(previous) || priority(task) !== priority(previous)
    || taskGroup(task) !== taskGroup(previous) || matchesFilter(task) !== matchesFilter(previous);
}
function rowChanged(task, previous) {
  if (task.cloudId && (task.stage === '已解密 · 待登记') !== (previous.stage === '已解密 · 待登记')) return true;
  return Object.keys(task).some(key => key !== 'stage' && key !== 'elapsed_ms'
    && task[key] !== previous[key] && JSON.stringify(task[key]) !== JSON.stringify(previous[key]))
    || Object.keys(previous).some(key => !(key in task));
}
function taskStateText(task) {
  if (isDocument(task)) return task.error ? '文档不可用' : '已保存';
  if (task.cloudId || task.client_archive) return task.stage;
  if (task.state === 'succeeded') {
    if (task.error) return task.save_pending ? '结果记录未保存' : '重新分析未完成';
    if (task.client_output_id) return '已解压';
    return task.summary === '原报告不可用' ? '已完成 · 报告不可用' : '已完成';
  }
  if (task.waiting_retry) return task.stage;
  if (task.state === 'deferred' || task.stage === '等待文件写入') return '等待文件写入完成';
  if (task.state === 'running') return task.stage || '正在分析';
  if (task.state === 'waiting') return task.stage && task.stage !== '等待分析' ? task.stage : '排队中';
  if (task.state === 'interrupted') return '已中断';
  if (task.source_incomplete) return '日志包损坏或不完整，请重新获取';
  if (/磁盘空间|空间不足|os error 112/.test(task.error)) return '请释放磁盘空间后重试';
  if (/不存在|找不到|已移除/.test(task.error)) return '原文件不可用';
  return /\.zip$/i.test(task.source) ? '解压失败' : '分析失败';
}

function createTaskRow(task, key, children, fold) {
  const row = document.createElement('article');
  row.className = 'task' + (selected.has(task.id) ? ' selected' : '');
  row.setAttribute('role', 'listitem');
  row.dataset.id = task.id;
  if (task.cloudId) row.dataset.cloudId = task.cloudId;
  const kind = fileKind(task);
  if (!selecting && canStartDrag(task)) row.dataset.fileDrag = kind;
  row.id = 'task-' + task.id;
  row.tabIndex = 0;
  if (fold?.open) {
    row.dataset.group = key.replace('\0', ':');
    row.classList.toggle('task-history-child', !children.length);
  }
  if (selecting) {
    const check = document.createElement('input');
    check.type = 'checkbox';
    check.className = 'task-check';
    check.checked = selected.has(task.id);
    check.disabled = !selectable(task);
    check.setAttribute('aria-label', '选择 ' + task.source);
    check.onchange = () => {
      if (!batchBusy && check.checked && selectable(task)) selected.add(task.id);
      else if (!batchBusy) selected.delete(task.id);
      check.checked = selected.has(task.id);
      row.classList.toggle('selected', check.checked);
      updateSelection();
    };
    row.append(check);
    row.onclick = event => {
      if (!event.target.closest(fileDragControls) && !batchBusy && event.detail < 2) check.click();
    };
  }
  const image = document.createElement('img');
  image.src = `assets/file-types/${kind}.png`;
  image.className = 'task-kind-icon';
  image.alt = '';
  image.draggable = false;
  row.append(image);
  const text = document.createElement('div');
  text.className = 'task-text';
  const name = document.createElement('span');
  name.className = 'task-name';
  name.textContent = task.source.split(/[\\/]/).pop();
  name.dataset.hint = name.textContent;
  // 首尾分列，由浏览器在实际可用宽度内截断中段，保持完整文件名可复制。
  const tail = name.textContent.match(/.{5,9}(?:\.tar\.gz|\.tgz\.temp|\.[\da-z]+)$/iu)?.[0];
  if (tail && name.textContent.length > tail.length + 8) {
    const prefix = document.createElement('span');
    prefix.textContent = name.textContent.slice(0, -tail.length);
    name.replaceChildren(prefix, tail);
  }
  text.append(name);
  const meta = document.createElement('div');
  meta.className = 'task-meta';
  if (task.customer) {
    const customer = document.createElement('span');
    customer.className = 'task-customer';
    customer.textContent = customer.dataset.hint = task.customer;
    customer.tabIndex = 0;
    customer.dataset.action = 'customer';
    customer.setAttribute('aria-label', '企微名称：' + task.customer);
    meta.append(customer);
  }
  if (task.log_type) {
    const type = document.createElement('span');
    type.textContent = task.log_type;
    meta.append(type);
  }
  if (isDocument(task)) { const serial = document.createElement('span'); serial.textContent = task.serial; meta.append(serial); }
  const state = document.createElement('span');
  const complete = task.state === 'succeeded';
  state.className = 'state ' + (complete && !task.error ? 'succeeded' : active(task) ? 'running' : 'failed');
  state.textContent = taskStateText(task);
  if (!active(task) && (!task.decodeLogin || task.error) && (!complete || task.error || task.report_unavailable)) {
    const reason = document.createElement('span');
    reason.className = 'task-reason';
    reason.textContent = taskReason(task);
    state.tabIndex = 0;
    state.setAttribute('aria-description', reason.textContent);
    reason.hidden = true;
    let closeReason;
    const hide = () => { reason.hidden = true; };
    const show = () => {
      if (!taskMenu.hidden) return;
      clearTimeout(closeReason);
      positionTaskTip(reason, state);
    };
    row.append(reason);
    state.onpointerenter = show;
    state.onpointerleave = () => { if (document.activeElement !== state) closeReason = setTimeout(hide, 120); };
    state.onfocus = show;
    state.onblur = hide;
    state.addEventListener('keydown', event => {
      if (event.key.toLowerCase() === 'c' && event.ctrlKey) {
        event.preventDefault();
        attempt(() => navigator.clipboard.writeText(taskReason(task)));
      }
    });
    reason.onpointerenter = () => clearTimeout(closeReason);
    reason.onpointerleave = hide;
  }
  meta.append(state);
  if (task.decodeLogin) {
    const login = document.createElement('button');
    login.type = 'button';
    login.className = 'action-link task-login';
    login.dataset.action = 'decode-login';
    login.textContent = '登录';
    login.setAttribute('aria-label', '登录日志解密');
    login.disabled = decodeLogins.has(task.cloudId);
    login.onclick = () => loginForDecode(task.cloudId);
    meta.append(login);
  }
  const time = document.createElement('time');
  time.className = 'task-time';
  const date = new Date(resultTime(task));
  time.dateTime = date.toISOString();
  const twoDigits = part => String(part).padStart(2, '0');
  const day = task.historical ? twoDigits(date.getMonth() + 1) + '-' + twoDigits(date.getDate()) + ' ' : '';
  time.textContent = '· ' + day + twoDigits(date.getHours()) + ':' + twoDigits(date.getMinutes());
  time.dataset.hint = (isDocument(task) ? '生成时间 · ' : task.extracted_at ? '解压时间 · ' : '处理时间 · ') + date.toLocaleString('zh-CN');
  meta.append(time);
  let duration;
  if ((task.runs || task.elapsed_ms) && task.state !== 'waiting') {
    duration = document.createElement('span');
    duration.className = 'task-duration';
    if (task.state === 'running' && task.runs > 0 && taskTiming.has(task)) duration.dataset.running = '';
    paintDuration(duration, task);
    meta.append(duration);
  }
  if (children.length) {
    const toggle = document.createElement('button');
    toggle.type = 'button';
    toggle.className = 'history-toggle';
    toggle.dataset.action = 'history';
    toggle.textContent = '共 ' + (children.length + 1) + ' 份 ' + (fold?.open ? '▾' : '▸');
    toggle.setAttribute('aria-expanded', String(Boolean(fold?.open)));
    if (task.customer) toggle.dataset.hint = task.customer + ' · 共 ' + (children.length + 1) + ' 份';
    toggle.onclick = () => {
      historyScope().folds.set(key, {open: !fold?.open, limit: fold?.limit ?? batchSize});
      render();
    };
    meta.append(toggle);
  }
  text.append(meta);
  row.append(text);
  const actions = document.createElement('div');
  actions.className = 'task-actions';
  function button(action, title, image, callback) {
    const button = document.createElement('button');
    button.className = 'icon-button';
    button.dataset.action = action;
    button.dataset.hint = title;
    button.setAttribute('aria-label', title);
    const graphic = icon(image);
    graphic.setAttribute('aria-hidden', 'true');
    button.append(graphic);
    button.onclick = callback;
    actions.append(button);
    return button;
  }
  const primary = primaryTaskAction(task);
  if (primary) button(primary.key, primary.label, primary.icon, () => attempt(primary.run));
  const locate = task.cloudId ? null : button('locate', isDocument(task) ? '定位文档' : '定位日志包', 'locate', () => attempt(() => isDocument(task) ? openDocument(task, true) : invoke('open_task_source', { id: task.id })));
  if (locate) locate.disabled = isDocument(task) ? Boolean(task.error) : true;
  function openMenu(event) { showTaskMenu(task, row, event, null); }
  const more = button('more', '更多', 'more', event => showTaskMenu(task, row, event, event.currentTarget));
  more.setAttribute('aria-haspopup', 'menu');
  let probing = false;
  function probe() {
    if (!locate || selecting || probing || isDocument(task)) return;
    probing = true;
    request('source_location', { id: task.id }).then(location => {
      if (!row.isConnected) return;
      locate.disabled = !location.location;
      locate.dataset.hint = location.label;
      locate.setAttribute('aria-label', location.label);
    }).catch(() => {}).finally(() => { probing = false; });
  }
  row.addEventListener('pointerenter', () => { pointerRow = task.id; updateTaskHighlight(); probe(); });
  row.addEventListener('pointerleave', () => { if (pointerRow === task.id) pointerRow = ''; updateTaskHighlight(); });
  row.addEventListener('focusin', () => { updateTaskHighlight(); probe(); });
  row.addEventListener('focusout', () => queueMicrotask(updateTaskHighlight));
  row.oncontextmenu = event => { event.preventDefault(); openMenu(event); };
  const canOpen = !selecting && ['report', 'folder', 'document'].includes(primary?.key);
  row.ondblclick = event => {
    if (canOpen && !event.target.closest('button,input,.state,.history-toggle,.task-reason')) attempt(primary.run);
  };
  row.onkeydown = event => {
    if (event.isComposing || event.defaultPrevented) return;
    if (event.target === row && event.key === 'Enter' && canOpen && !event.repeat) {
      event.preventDefault();
      attempt(primary.run);
      return;
    }
    if (event.target === row && ['ArrowUp', 'ArrowDown', 'Home', 'End'].includes(event.key)) {
      event.preventDefault();
      const target = { ArrowUp: row.previousElementSibling, ArrowDown: row.nextElementSibling,
        Home: list.firstElementChild, End: list.lastElementChild }[event.key];
      target?.focus();
      return;
    }
    if (selecting && event.target === row && event.key === ' ') {
      event.preventDefault();
      if (!batchBusy && !event.repeat) row.querySelector('.task-check').click();
      return;
    }
    if (event.key === 'ContextMenu' || (event.shiftKey && event.key === 'F10')) {
      event.preventDefault();
      openMenu(event);
    }
  };
  row.append(actions);
  return { row, state, duration, task, key, count: children.length, expanded: Boolean(fold?.open), selecting };
}
function render(rebuild = true) {
  cancelAnimationFrame(renderFrame);
  renderFrame = 0;
  fullRefresh = false;
  progressRows.clear();
  const entries = listTasks();
  const current = new Map(entries.map(task => [task.id, task]));
  const reorder = rebuild || current.size !== previousTasks.size
    || entries.some(task => orderChanged(task, previousTasks.get(task.id)));
  if (reorder) {
    groupedRows = shownTasks(entries);
    renderFilter(entries);
  }
  previousTasks = current;
  visibleTasks = groupedRows.map(({task}) => current.get(task.id));
  const available = new Set(visibleTasks.map(task => task.id));
  // 全选只记录 ID。展开的历史也可能有多页，折叠的历史仅在搜索时参与选择。
  selectionPool = [];
  if (selecting) {
    const candidates = visibleTasks.concat(moreUnits.map(unit => current.get(unit.task.id)));
    const expanded = historyScope().folds;
    for (const {key, children} of groupedRows) {
      const fold = expanded.get(key);
      if (children && fold?.open) {
        for (const child of children.slice(fold.limit)) candidates.push(current.get(child.id));
      }
    }
    selectionPool = candidates.filter(selectable);
  }
  if (selected.size) {
    const eligible = new Set(selectionPool.map(task => task.id));
    for (const id of selected) if (!eligible.has(id)) selected.delete(id);
  }
  const empty = historyReady && !groupedRows.length;
  $('#empty').hidden = !empty || Boolean(taskFilter || searchScope);
  $('#device-empty').hidden = !empty || !taskFilter || Boolean(searchScope);
  $('#search-empty').hidden = !empty || !searchScope;
  list.hidden = !groupedRows.length;
  const focused = document.activeElement;
  const focusedTask = focused.closest('.task')?.dataset.id;
  const scroll = list.scrollTop;
  const viewport = reorder && scroll ? list.getBoundingClientRect() : null;
  const anchor = viewport && document.elementFromPoint(viewport.left + 6, viewport.top + 2)?.closest('.task');
  const anchorId = anchor?.dataset.id;
  const anchorTop = anchor?.getBoundingClientRect().top;
  for (const [id, record] of renderedRows) {
    if (available.has(id)) continue;
    record.row.remove();
    renderedRows.delete(id);
  }
  let next = list.firstElementChild;
  const folds = historyScope().folds;
  for (const {task: entry, key, children = []} of groupedRows) {
    const task = current.get(entry.id);
    const fold = folds.get(key);
    let record = renderedRows.get(task.id);
    if (!record || record.key !== key || record.count !== children.length
        || record.expanded !== Boolean(fold?.open) || record.selecting !== selecting
        || rowChanged(task, record.task)
        || Boolean(record.duration) !== Boolean((task.runs || task.elapsed_ms) && task.state !== 'waiting')) {
      const oldRow = record?.row;
      record = createTaskRow(task, key, children, fold);
      renderedRows.set(task.id, record);
      if (oldRow) {
        if (next === oldRow) next = record.row;
        oldRow.replaceWith(record.row);
      }
    } else if (record.task !== task) {
      record.task = task;
      const text = taskStateText(task);
      if (record.state.textContent !== text) record.state.textContent = text;
      if (record.duration && task.state !== 'running') paintDuration(record.duration, task);
    }
    const {row} = record;
    row.classList.toggle('selected', selected.has(task.id));
    const check = row.querySelector('.task-check');
    if (check) check.checked = selected.has(task.id);
    if (task.decodeLogin) row.querySelector('.task-login').disabled = decodeLogins.has(task.cloudId);
    if (row !== next) list.insertBefore(row, next);
    next = row.nextElementSibling;
  }
  if (focusedTask && document.activeElement !== focused) {
    const row = renderedRows.get(focusedTask)?.row;
    const selector = focused.dataset.action ? '[data-action="' + CSS.escape(focused.dataset.action) + '"]'
      : focused.matches('.task-check') ? '.task-check' : focused.matches('.state') ? '.state[tabindex]' : null;
    (selector && row?.querySelector(selector) || row || $('#selection')).focus({ preventScroll: true });
  }
  // 列表刷新可能重建同一 ID 的行；旧菜单的选项和位置不再对应当前行。
  if (menuTask && !restoreMenuFocus?.isConnected) closeTaskMenu(false);
  const anchorRow = renderedRows.get(anchorId)?.row;
  if (anchorRow) list.scrollTop += anchorRow.getBoundingClientRect().top - anchorTop;
  else if (list.scrollTop !== scroll) list.scrollTop = scroll;
  updateTaskHighlight();
  syncDurationTimer();
  updateSelection();
}
function updateSelection() {
  $('#archive-selected').disabled = batchBusy || ![...selected].some(id => archivable(tasks.get(id)));
  $('#delete-selected').disabled = batchBusy || !selected.size;
  $('#batch').hidden = !selecting || !groupedRows.length;
  if (!batchBusy) $('#selection-count').textContent = '已选择 ' + selected.size + ' 项';
  $('#remove-selected').disabled = batchBusy || !selected.size;
  const loaded = visibleTasks.filter(selectable);
  const allLoaded = loaded.length > 0 && loaded.every(task => selected.has(task.id));
  $('#select-all').textContent = allLoaded ? '取消全选' : loaded.length < selectionPool.length ? '全选已加载' : '全选';
  $('#select-all').disabled = batchBusy || !loaded.length;
  $('#select-matches').hidden = !allLoaded || selected.size === selectionPool.length;
  $('#select-matches').textContent = `选择全部 ${selectionPool.length} 项`;
  $('#select-matches').disabled = $('#selection').disabled = batchBusy;
  $('#selection').dataset.hint = selecting ? '退出多选（Esc）' : '选择多个任务';
  $('#selection').setAttribute('aria-pressed', String(selecting));
}
async function enqueue(paths, scan) {
  if (!paths.length) return;
  await attempt(async () => {
    if (scan) paths = await request('archive_inputs', { paths });
    if (!paths.length) { feedback('未找到符合现版命名规则的日志包。'); return; }
    const ids = await request('enqueue', { paths }); if (!ids.length) feedback('所选日志已在队列中。');
  });
}
async function choose(kind, scan) {
  if (choosingInput) return;
  choosingInput = true;
  const caller = document.activeElement;
  $('#analyze').disabled = true;
  try {
    const paths = await attempt(() => invoke('select_inputs', { kind }));
    if (paths?.length) await enqueue(paths, scan);
  } finally {
    choosingInput = false;
    $('#analyze').disabled = false;
    if (document.activeElement === document.body && caller instanceof HTMLElement) {
      (caller.getClientRects().length ? caller : $('#analyze')).focus();
    }
  }
}
async function refresh() {
  const snapshot = await request('snapshot');
  await window.nasdiagThemeReady;
  if (!document.hidden) {
    // 让已套用主题的工具栏提交一帧，再填充历史列表。
    await new Promise(resolve => {
      const fallback = setTimeout(resolve, 100);
      requestAnimationFrame(() => requestAnimationFrame(() => {
        clearTimeout(fallback);
        resolve();
      }));
    });
  }
  for (const task of snapshot.tasks) {
    if (!tasks.has(task.id) && !removedBeforeHistory.has(task.id)) rememberTask(task);
  }
  removedBeforeHistory.clear();
  if (!receivedDocuments) documents = snapshot.documents || [];
  if (!receivedConfig) config = snapshot.config;
  if (!receivedMonitor) monitor = snapshot.monitor;
  historyReady = true;
  $('#drop-area').removeAttribute('aria-busy');
  render();
  renderMonitor();
}
async function event(message) {
  fileOperations.event(message);
  if (message.event === 'batch_progress' && batchBusy) {
    $('#selection-count').textContent = `删除 ${message.data.finished}/${message.data.total}`;
    return;
  }
  if (message.event === 'documents') { receivedDocuments = true; documents = message.data; scheduleRender(); return; }
  if (message.event === 'task') {
    const task = message.data;
    const previous = tasks.get(task.id);
    const finished = task.state === 'succeeded' && !task.historical && previous?.state !== 'succeeded';
    if (active(task)) autoOpened.delete(task.id);
    rememberTask(task);
    if (finished) {
      const key = taskGroup(task);
      for (const [filter, scope] of scopes) {
        if (!filter || task.serial?.trim().toLowerCase() === filter) scope.loaded.add(key);
      }
    }
    scheduleRender(previous && active(task) && !rowChanged(task, previous) ? task : null);
    if (finished && task.error) feedbackError(task.error);
    const completion = `${task.time}:${task.runs}:${task.report}`;
    if (finished && task.output && !task.error && !task.suppress_auto_open && autoOpened.get(task.id) !== completion) {
      autoOpened.set(task.id, completion);
      if (task.report && ['report', 'both'].includes(config.open_mode)) await openResult(task, true);
      if (['folder', 'both'].includes(config.open_mode) || !task.report && config.open_mode === 'report') await openResult(task, false);
    }
  } else if (message.event === 'removed') {
    if (!historyReady) removedBeforeHistory.add(message.data);
    tasks.delete(message.data);
    selected.delete(message.data);
    autoOpened.delete(message.data);
    scheduleRender();
  }
  else if (message.event === 'config') {
    receivedConfig = true;
    const changedOrder = config.task_order !== message.data.task_order;
    config = message.data;
    renderMonitor();
    if (changedOrder) render();
  }
  else if (message.event === 'monitor_status') { receivedMonitor = true; monitor = message.data; renderMonitor(); }
}
$('#check-monitor').onclick = () => auxiliary('settings', 'folders');
$('#pick-input').onclick = $('#analyze').onclick = () => choose('mixed', true);
$('#empty').onclick = event => {
  if (event.target === event.currentTarget) $('#pick-input').click();
};
$('#settings').onclick = () => auxiliary('settings');
$('#cloud').onclick = () => attempt(() => openCloud());
(async () => {
  let received = false;
  await listen('cloud-state', ({ payload }) => { received = true; updateCloud(payload); });
  await listen('cloud-progress', ({ payload }) => {
    const row = transferById.get(payload.id);
    if (!row || row.stage !== payload.stage) return;
    row.received = payload.received;
    row.total = payload.total;
    const task = previousTasks.get(row.task_id || 'cloud-' + payload.id);
    if (task?.cloudId === payload.id) scheduleRender({...task, stage: transferText(row)});
  });
  const state = await cloudRequest('state');
  if (!received) updateCloud(state);
})().catch(feedbackError);
const monitorButton = $('#monitor');
const monitorMenu = $('#monitor-menu');
const completionButton = $('#completion');
const completionMenu = $('#completion-menu');

function menuItems(menu) {
  return [...menu.querySelectorAll('[role^="menuitem"]')].filter(item => !item.disabled && item.getClientRects().length);
}
function showPopup(trigger, popup, open, restoreFocus = false) {
  popup.hidden = !open;
  trigger.setAttribute('aria-expanded', String(open));
  if (open) menuItems(popup)[0]?.focus();
  else if (restoreFocus) trigger.focus();
}
function showCompletion(open, restoreFocus = false, hover = false) {
  let inline = false;
  if (open) {
    completionMenu.hidden = false;
    completionMenu.classList.remove('inline-menu');
    completionMenu.style.top = completionButton.offsetTop + 'px';
    inline = completionMenu.getBoundingClientRect().right > innerWidth - 4;
  }
  $('#monitor-menu-items').hidden = inline;
  $('#completion-back').hidden = !inline;
  completionMenu.classList.toggle('inline-menu', inline);
  completionMenu.hidden = !open;
  completionButton.setAttribute('aria-expanded', String(open));
  if (open && (!hover || inline)) {
    (completionMenu.querySelector('[aria-checked="true"]') || menuItems(completionMenu)[0])?.focus();
  } else if (!open && restoreFocus) {
    completionButton.focus();
  }
}
function closeMonitor(restoreFocus = false) {
  showCompletion(false);
  showPopup(monitorButton, monitorMenu, false, restoreFocus);
}
function monitorPopup() {
  if (monitorMenu.hidden) {
    showPopup(monitorButton, monitorMenu, true);
  } else closeMonitor(true);
}
monitorButton.onclick = monitorPopup;
completionButton.onclick = () => {
  if (completionMenu.hidden) showCompletion(true);
  else (completionMenu.querySelector('[aria-checked="true"]') || menuItems(completionMenu)[0])?.focus();
};
$('#monitor-menu-items').addEventListener('pointerover', event => {
  if (event.pointerType !== 'mouse') return;
  const item = event.target.closest('[role="menuitem"]');
  if (item === completionButton && completionMenu.hidden) {
    showCompletion(true, false, true);
  } else if (item && item !== completionButton && !completionMenu.hidden) {
    showCompletion(false, completionMenu.contains(document.activeElement));
  }
});
$('#completion-back').onclick = () => showCompletion(false, true);
$('#folders').onclick = () => {
  closeMonitor(document.activeElement === $('#folders'));
  auxiliary('settings', 'folders');
};
monitorButton.addEventListener('keydown', event => {
  if (!['ArrowDown', 'ArrowUp'].includes(event.key)) return;
  event.preventDefault();
  if (monitorMenu.hidden) monitorPopup();
  if (event.key === 'ArrowUp') menuItems(monitorMenu).at(-1)?.focus();
});
monitorMenu.addEventListener('keydown', event => {
  const inSubmenu = completionMenu.contains(event.target);
  const scope = inSubmenu ? completionMenu : monitorMenu;
  if (event.key === 'Tab') { closeMonitor(true); return; }
  if (event.key === 'Escape') {
    event.preventDefault();
    event.stopPropagation();
    if (inSubmenu) showCompletion(false, true); else closeMonitor(true);
    return;
  }
  if (event.key === 'ArrowRight' && event.target === completionButton) {
    event.preventDefault();
    showCompletion(true);
    return;
  }
  if (event.key === 'ArrowLeft' && inSubmenu) {
    event.preventDefault();
    showCompletion(false, true);
    return;
  }
  if (!['ArrowDown', 'ArrowUp', 'Home', 'End'].includes(event.key)) return;
  event.preventDefault();
  const items = menuItems(scope).filter(item => inSubmenu || !completionMenu.contains(item));
  const current = items.indexOf(document.activeElement);
  const offset = event.key === 'ArrowUp' ? -1 : 1;
  const index = event.key === 'Home' ? 0 : event.key === 'End' ? items.length - 1 : (current + offset + items.length) % items.length;
  items[index]?.focus();
});
$('#toggle-monitor').onclick = () => {
  closeMonitor(true);
  attempt(async () => {
    config = await request('monitor', { enabled: !config.monitor_enabled });
    renderMonitor();
  });
};
$('#scan-monitor').onclick = () => {
  closeMonitor(true);
  attempt(async () => { await request('scan'); feedback('已请求扫描。', 'success'); });
};
completionMenu.querySelectorAll('[data-mode]').forEach(item => {
  item.onclick = () => {
    closeMonitor(true);
    attempt(async () => {
      config = await request('config', { config: { open_mode: item.dataset.mode } });
      renderMonitor();
    });
  };
});
$('#selection').onclick = () => { selecting = !selecting; selected.clear(); render(); };
function selectTasks(acrossPages) {
  if (composingSearch || batchBusy) return;
  applySearch();
  const loaded = visibleTasks.filter(selectable);
  if (!acrossPages && loaded.every(task => selected.has(task.id))) selected.clear();
  else for (const task of acrossPages ? selectionPool : loaded) selected.add(task.id);
  for (const task of loaded) {
    const row = renderedRows.get(task.id).row;
    row.classList.toggle('selected', selected.has(task.id));
    row.querySelector('.task-check').checked = selected.has(task.id);
  }
  updateSelection();
}
$('#select-all').onclick = () => selectTasks(false);
$('#select-matches').onclick = () => {
  selectTasks(true);
  $('#select-all').focus();
};
$('#remove-selected').onclick = () => attempt(() => removeSelected(batchSelection()));
$('#archive-selected').onclick = () => startArchive({ task_ids: batchSelection().filter(archivable).map(task => task.id) });
$('#delete-selected').onclick = async event => {
  const anchor = event.currentTarget;
  if (!taskMenu.hidden && restoreMenuFocus === anchor) return closeTaskMenu();
  closeTaskMenu(false);
  const entries = batchSelection();
  const panel = document.createElement('div');
  panel.className = 'popover task-menu-panel';
  panel.setAttribute('role', 'menu');
  panel.setAttribute('aria-label', '删除所选任务文件');
  panel.hidden = true;
  taskMenu.replaceChildren(panel);
  restoreMenuFocus = anchor;
  taskMenu.hidden = false;
  const current = () => !taskMenu.hidden && taskMenu.firstElementChild === panel;
  try {
    const available = await taskDeleteOptions(entries, true);
    if (!current()) return;
    addDeleteOptions(panel, available);
    const withoutFiles = available.filter(entry => !entry.sources && !entry.results && !isDocument(entry.task));
    if (withoutFiles.length) {
      menuButton('从列表移除', () => removeSelected(withoutFiles.map(entry => entry.task).filter(task => selected.has(task.id) && selectable(task))), false, panel, 'remove');
    }
    panel.hidden = false;
    const bounds = anchor.getBoundingClientRect();
    positionTaskPanel(panel, bounds.right - panel.offsetWidth, bounds.bottom + 4, bounds.top - 4);
    taskMenuItems(panel)[0]?.focus({ preventScroll: true });
  } catch (error) {
    if (current()) {
      closeTaskMenu();
      feedbackError(error);
    }
  }
};
async function copyLocation(id, field) {
  // 在菜单点击时启动剪贴板写入；目录重新核验可能较慢，不能等 IPC 返回才使用点击授权。
  const text = request(field === 'directory' ? 'source_details' : 'source_location', { id }).then(location => {
    if (!location[field]) throw new Error('日志位置已不存在或暂不可访问。');
    return new Blob([location[field]], { type: 'text/plain' });
  });
  await Promise.all([text, navigator.clipboard.write([new ClipboardItem({ 'text/plain': text })])]);
  feedback(field === 'directory' ? '已复制日志目录路径。' : '已复制源路径。', 'success');
}
$('#feedback-log').onclick = () => {
  toast.hide();
  void auxiliary('logs', 'latest');
};
$('#minimize').onclick = () => attempt(() => currentWindow.minimize()); $('#maximize').onclick = () => attempt(() => currentWindow.toggleMaximize()); $('#close').onclick = () => currentWindow.close();
invoke('desktop_build_info').then(({version}) => {
  $('#main-version').textContent = 'v' + version;
}).catch(console.error);
const dropHint = $('.drop-overlay');
// 与 WinUI 一样，拖放保留输入本身，目录作为已解压日志交给核心校验。
listen('main-file-drop', ({ payload }) => {
  dropHint.hidden = payload.type !== 'enter' || !payload.paths.length;
  if (payload.type === 'drop') void enqueue(payload.paths, false);
}).catch(feedbackError);
listen('closing', () => { document.body.classList.add('closing'); feedback('正在取消任务并等待文件写入结束…', 'progress'); });
// 先监听再取快照；单 worker 事件与快照恢复使用同一 ID，不通过定时器伪造进度。
async function readShellRequests() {
  for (const action of await invoke('shell_requests')) {
    if (action.method === 'archive') await startArchive({ path: action.path });
  }
}
(async () => {
  await listen('core-event', ({ payload }) => event(payload));
  await attempt(refresh);
  await listen('shell-request', () => attempt(readShellRequests));
  await listen('shell-feedback', ({ payload }) => feedback(payload));
  await attempt(readShellRequests);

})();

// 原生更新窗口等待当前文件操作对话框关闭。
let updateDialogOpen = false;
const trackUpdateDialogs = new MutationObserver(() => {
  const active = Boolean(document.querySelector('dialog[open]'));
  if (active !== updateDialogOpen) {
    updateDialogOpen = active;
    invoke('update_dialog_state', { active }).catch(console.error);
  }
});
trackUpdateDialogs.observe(document.body, { subtree: true, attributes: true, attributeFilter: ['open'] });
