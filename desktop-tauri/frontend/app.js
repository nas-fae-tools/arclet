'use strict';
const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;
const currentWindow = window.__TAURI__.window.getCurrentWindow();
const $ = selector => document.querySelector(selector);
let tasks = new Map(), config = { open_mode: 'report', monitor_enabled: true }, monitor = { enabled: true, folders: [] }, selecting = false;
let choosingInput = false;
let documents = [], receivedDocuments = false, closing = false;
const isDocument = entry => entry?.kind === 'flashing_link';
const openDocument = (task, reveal = false) => invoke('open_document', { id: task.id, reveal });
// 外部编辑不接管新文件；窗口重新获得焦点时只复核已登记文档，不扫描普通 TXT。
let checkingDocuments = false;
async function checkDocuments(startup = false) {
  if (checkingDocuments || !documents.length || closing) return;
  const previous = documents;
  checkingDocuments = true;
  try {
    const rows = await request('document_snapshot', {startup});
    // 核验期间可能刚好删除或新增了文档，迟到的结果不能复活旧记录。
    if (documents !== previous || closing) return;
    documents = rows;
    scheduleRender();
  } finally {
    checkingDocuments = false;
  }
}
currentWindow.listen('tauri://focus', () => attempt(checkDocuments)).catch(console.error);
async function deleteDocuments(entries) {
  const preview = await request('document_delete_preview', { document_ids: entries.map(entry => entry.id) });
  await fileOperations.open('documents', { document_preview: preview });
}
const selected = new Set(), autoOpened = new Map(), scopes = new Map();
let taskFilter = null, visibleTasks = [], listOrder, pageTails = [], moreUnits = [];
let selectionPool = [];
const batchSize = 50;
const customerKey = name => name?.trim().toLowerCase() || '';
const searchBox = $('#task-search');
const searchIndex = new WeakMap();
let searchTerms = [], searchScope, composingSearch = false, searchTimer;
let searchMatches, renderedSource;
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
      task.output, task.report, task.client_archive?.[0], smartKeywords(task)].join('\n'));
    searchIndex.set(task, text);
  }
  return searchTerms.every(term => term.startsWith('smart:')
    ? task.smart?.disks.some(d => Object.hasOwn(d.values, term.slice(6))) : text.includes(term));
}
const resultTime = task => task.extracted_at || task.time;
const newest = (a, b) => resultTime(b) - resultTime(a) || b.id.localeCompare(a.id);
const list = $('#task-list');
const hints = bindHints($('#main-hint'));
// 提示的 Esc 处理须先于搜索框注册，防止按一次同时关闭提示和清空关键词。
const toast = bindToast($('#feedback'));
let fileDragGesture = null, fileDragInFlight = false, draggingRow = '';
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
  return task.cloudId ? task.dragReady : Boolean(task.dragReady || task.source_info || task.signature);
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
  draggingRow = id;
  attempt(() => invoke('drag_task_file', { id, cloudId: cloudId ?? null, kind: fileDrag }))
    .finally(() => { fileDragInFlight = false; draggingRow = ''; taskViewport.schedule(); });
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
function projectTask(task) {
  const records = identities.get(sourceKey(task.source));
  if (!records?.length) return withSerial(task);
  const types = new Set(records.map(row => row.label).filter(Boolean));
  if (task.log_type && task.log_type !== 'PC') types.add(task.log_type);
  const projected = withSerial({ ...task, log_type: types.size === 1 ? [...types][0] : task.log_type }, records);
  if (taskTiming.has(task)) taskTiming.set(projected, taskTiming.get(task));
  return projected;
}
function listTasks() {
  const retrying = new Set(cloudTransfers.filter(row => row.task_id && !row.core && row.stage !== '已解密').map(row => row.task_id));
  const core = [...tasks.values()].filter(task => !retrying.has(task.id)).map(projectTask);
  const coreSources = new Set(core.map(task => sourceKey(task.source)));
  for (const row of cloudTransfers) {
    if (row.core || row.covered || row.source && (!row.local || row.stage === '已解密') && coreSources.has(sourceKey(row.source))) continue;
    const complete = ['已下载', '已解密'].includes(row.stage);
    const busy = cloudActive(row);
    core.push(withSerial({ id: row.task_id && retrying.has(row.task_id) ? row.task_id : 'cloud-' + row.log.id, cloudId: row.log.id, source: row.source || row.log.name,
      serial: row.log.serial, log_type: row.log.label, customer: row.customer, time: Date.parse(row.log.created) || 0,
      state: complete ? 'succeeded' : busy ? 'waiting' : 'failed', stage: transferText(row),
      error: row.error, sourceIncomplete: row.source_incomplete, dragReady: row.drag_ready, cloudFailed: row.stage === '失败',
      decodeLogin: ['未登录', '授权已过期'].includes(row.stage), historical: row.stage === '已取消' }));
  }
  return [...core, ...documents.map(document => ({ ...document, source: document.path, time: document.generated_at,
    state: 'succeeded', historical: true, log_type: '刷机包链接文档', error: document.unavailable || '' }))];
}
function transferText(row) {
  if (row.stage === '失败' && row.decode_service_error) return '解密服务异常';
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
    if (row.task_id && cloudActive(row)) selected.delete(row.task_id);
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
  if (photos.choice) return photos.choice.scope;
  const key = taskFilter?.value || '';
  if (!scopes.has(key)) scopes.set(key, newScope());
  return scopes.get(key);
}
const finalFailure = task => task.state === 'failed' && (!task.cloudId || task.cloudFailed) && !task.waiting_retry;
function taskGroup(task) {
  if (isDocument(task)) return 'document:' + task.id;
  if (task.serial_conflict) return 'task:' + task.id;
  const serial = customerKey(task.serial), customer = customerKey(task.customer);
  if (serial) return 'device:' + serial;
  return customer ? 'customer:' + customer : 'task:' + task.id;
}
function taskPinned(task) {
  return active(task) || (!mobileTask(task) && !task.historical && task.state !== 'succeeded' && !finalFailure(task));
}
function shownTasks(entries) {
  const order = config.task_order === 'oldest' ? -1 : 1;
  const compare = photos.choice ? photos.compare : (a, b) => order * newest(a, b);
  if (listOrder !== order) { scopes.clear(); if (searchScope) searchScope = newScope(); list.scrollTop = 0; listOrder = order; }
  const scope = historyScope();
  const pinned = [], units = [], families = new Map();
  const matching = entries.filter(matchesFilter);
  searchMatches = searchTerms.length ? matching : null;
  $('#task-search-count').textContent = searchScope ? (historyReady ? matching.length + ' 项' : '搜索中…') : '';
  for (const task of matching.sort(photos.choice ? photos.compare : newest)) {
    if (taskPinned(task)) { pinned.push({task}); continue; }
    // 搜索按记录分页，不让同客户、同设备的最新一行遮住旧命中。
    const key = searchScope || photos.choice || taskFilter?.failures ? task.id : taskGroup(task);
    if (!families.has(key)) {
      const unit = {task, newest: task, key, children: []};
      families.set(key, unit);
      units.push(unit);
    } else {
      // 排序按组内最新时间，主行优先保留可直接打开报告的固件任务。
      const unit = families.get(key);
      if (historyPriority(task) < historyPriority(unit.task)) {
        unit.children.push(unit.task);
        unit.task = task;
      } else unit.children.push(task);
    }
  }
  units.sort((a,b) => compare(a.newest,b.newest));
  pinned.sort((a,b) => priority(a.task) - priority(b.task) || order * newest(a.task,b.task));
  for (const key of scope.loaded) if (!families.has(key)) scope.loaded.delete(key);
  // 重新分析会暂时把主行移到队首，保留同组仍在查看的相册摘要和展开位置。
  for (const key of scope.folds.keys()) {
    if (!families.get(key)?.children.length && !pinned.some(({task}) => taskGroup(task) === key)) scope.folds.delete(key);
  }
  // 补齐历史时可能出现更靠前的文档、云端关联或旧搜索命中，保留已交互的组并补足首屏。
  for (const unit of units.slice(0, batchSize)) scope.loaded.add(unit.key);
  moreUnits = units.filter(unit => !scope.loaded.has(unit.key));
  pageTails = [];
  return [...pinned, ...units.filter(unit => scope.loaded.has(unit.key)).flatMap(unit => {
    const fold = scope.folds.get(unit.key);
    const children = unit.children.sort(compare);
    const visible = fold?.open ? children.slice(0, fold.limit) : [];
    if (visible.length && visible.length < children.length) pageTails.push({key:unit.key, id:visible.at(-1).id});
    return [unit, ...visible.map(task => ({task, key:unit.key}))];
  })];
}
function priority(task) {
  return task.state === 'running' ? 0 : active(task) ? 1 : 2;
}
const taskViewport = mountTaskViewport(list, top => paintTasks(top));
function loadHistory() {
  list.querySelectorAll('.task-reason:not([hidden])').forEach(tip => { tip.hidden = true; });
  const scope = historyScope();
  const top = list.scrollTop, end = top + list.clientHeight + 64;
  let changed = false;
  for (const tail of pageTails) {
    const bottom = taskViewport.bottom(tail.id);
    if (bottom > top && bottom <= end) {
      scope.folds.get(tail.key).limit += batchSize;
      changed = true;
    }
  }
  if (moreUnits.length && taskViewport.height() <= end) {
    for (const unit of moreUnits.slice(0, batchSize)) scope.loaded.add(unit.key);
    changed = true;
  }
  if (changed) render(true, undefined, cachedEntries());
  else taskViewport.schedule();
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
  render(true, historyScope().scroll);
}
$('#clear-device-filter').onclick = () => changeFilter();
function cachedEntries() {
  return !renderFrame && renderedSource === tasks ? [...previousTasks.values()] : undefined;
}
function applySearch() {
  clearTimeout(searchTimer);
  const query = normalizeSearch(searchBox.value).trim().replace(/\bsmart\s*(5|197|198|199)\b/g, 'smart:$1').split(/\s+/).filter(Boolean);
  $('#task-search-clear').hidden = !searchBox.value;
  if (query.join(' ') === searchTerms.join(' ')) return;
  if (!searchScope) historyScope().scroll = list.scrollTop;
  // 仅在投影未变化且所有旧条件都被新条件覆盖时缩小候选集。SMART 条件按属性匹配。
  const narrower = searchMatches && searchTerms.every(old => query.some(term =>
    term === old || (!term.startsWith('smart:') && !old.startsWith('smart:') && term.includes(old))));
  const candidates = narrower && renderedSource === tasks ? searchMatches : cachedEntries();
  searchTerms = query;
  searchScope = query.length ? newScope() : null;
  closeTaskMenu(false);
  selected.clear();
  render(true, historyScope().scroll, candidates);
}
function scheduleSearch() {
  clearTimeout(searchTimer);
  $('#task-search-clear').hidden = !searchBox.value;
  if (!searchBox.value.trim()) return applySearch();
  // 输入等待期间不能让旧勾选或已展开的批量菜单误操作上一组记录。
  if (selecting && selected.size) {
    closeTaskMenu(false);
    selected.clear();
    for (const record of renderedRows.values()) paintCheck(record);
    updateSelection();
  }
  if (previousTasks.size <= 200) applySearch();
  else searchTimer = setTimeout(applySearch, 35);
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
  if (photos.visible()) return;
  if (event.key === 'Escape' && !event.defaultPrevented && !event.isComposing && !composingSearch && !document.querySelector('dialog[open]')) {
    // 原生 search 控件也会响应 Esc，逐层关闭时不能连带清空关键词。
    if (!taskMenu.hidden) closeTaskMenu();
    else if (!monitorMenu.hidden) closeMonitor(true);
    else if ($('.task-reason:not([hidden])')) $('.task-reason:not([hidden])').hidden = true;
    else if (photos.choice) {
      if (searchBox.value) clearSearch();
      else photos.cancelChoice();
    }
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
const iconTemplates = new Map();
function icon(name) {
  const template = iconTemplates.get(name);
  if (template) return template.cloneNode(true);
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
  iconTemplates.set(name, svg);
  return svg.cloneNode(true);
}
function feedback(text, kind) {
  if (closing && kind !== 'progress') return;
  $('#feedback-text').textContent = String(text);
  $('#feedback-log').hidden = kind !== 'error';
  toast.show(text, kind);
}
const feedbackError = error => feedback(error, 'error');
async function attempt(action) { try { return await action(); } catch (error) { feedbackError(error); return null; } }
async function runButton(button, action) {
  if (button.hasAttribute('aria-busy')) return;
  button.setAttribute('aria-busy', 'true');
  try { await attempt(action); }
  finally { button.removeAttribute('aria-busy'); }
}
const request = (method, args = {}) => invoke('core_request', { method, args });
const fileOperations = mountFileOperations(request, feedback);
const auxiliary = (label, section = null) => attempt(() => invoke('open_auxiliary', { label, section }));
async function openResult(task, report) { await attempt(() => invoke('open_result', { id: task.id, report })); }
const active = task => task && (task.waiting_retry || ['running', 'waiting', 'deferred'].includes(task.state));
function selectable(task) {
  if (!task || active(task)) return false;
  if (task.cloudId) {
    const row = transferById.get(task.cloudId);
    return mobileTask(task) && row && !row.core && !cloudActive(row);
  }
  return isDocument(task) || tasks.has(task.id) && !active(tasks.get(task.id));
}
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
  $('#empty strong').textContent = warning && monitor.enabled ? '监控目录需要检查'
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
  if (photos.choice) photos.cancelChoice();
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
  hints.close();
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
    const scopes = Object.fromEntries(entries.filter(task => !task.cloudId && !isDocument(task)).map(task => [task.id, [true, true]]));
    const available = Object.keys(scopes).length ? await request('batch_options', { scopes }) : {};
    for (const task of entries) {
      if (!task.cloudId || !selectable(task)) continue;
      const files = await cloudRequest('delete_options', {id: task.cloudId});
      available[task.id] = [files.sources, files.results];
    }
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
  if (result.mobile) return '已删除 ' + result.completed + ' 个文件或目录。';
  if (result.deleted_sources) parts.push(`${result.deleted_sources} 份原包`);
  if (result.deleted_results) parts.push(`${result.deleted_results} 份解压结果`);
  return `已删除 ${parts.join('、') || result.completed + ' 项'}。`;
}
function confirmSourceDeletion(plans) {
  const dialog = $('#delete-confirm');
  const parts = [];
  const count = predicate => plans.filter(predicate).length;
  const sources = count(p => p.sources);
  const mobile = count(p => p.results && mobileTask(p.task));
  const results = count(p => p.results && !mobileTask(p.task));
  if (sources) parts.push(sources + ' 项任务的原包');
  if (mobile) parts.push(mobile + ' 项任务的解密结果（含解密 ZIP 和目录）');
  if (results) parts.push(results + ' 项任务的解压结果（含报告）');
  $('#delete-scope').textContent = '将删除 ' + parts.join('、') + '。';
  dialog.returnValue = 'cancel';
  return new Promise(resolve => {
    dialog.addEventListener('close', () => resolve(dialog.returnValue === 'delete'), {once: true});
    dialog.showModal();
  });
}
// 已登记的解密任务由核心按任务 ID 处理，未登记的传输只能由云端模块按传输 ID 核实。
async function runMixedBatch(plans, remove) {
  const core = plans.filter(p => !p.task.cloudId);
  const total = {completed: 0, failures: [], mobile: plans.some(p => mobileTask(p.task))};
  if (core.length) {
    const ordinary = core.filter(p => !isDocument(p.task));
    const ids = ordinary.map(p => p.task.id);
    const docs = core.filter(p => isDocument(p.task)).map(p => p.task.id);
    const scopes = Object.fromEntries(ordinary.map(p => [p.task.id, [p.sources, p.results]]));
    const outcome = remove ? await request('batch_remove', {task_ids: ids, document_ids: docs})
      : await request('batch_delete', {scopes});
    Object.assign(total, outcome);
  }
  for (const {task, sources, results} of plans) {
    if (!task.cloudId) continue;
    try {
      if (!selectable(task)) throw new Error('移动端任务状态已变化，请重新选择。');
      const result = await cloudRequest(remove ? 'remove_task' : 'delete', {id: task.cloudId, sources, results});
      total.completed += result.removed ? 1 : result.completed;
      total.failures.push(...result.failures);
    } catch (error) { total.failures.push(String(error)); }
  }
  return total;
}
function removeSelected(entries) {
  return batchAction('移除', () => runMixedBatch(entries.map(task => ({task})), true));
}
async function runFileDeletion(entries, sources, results) {
  const batch = entries[0]?.batch;
  const plans = entries.filter(({task}) => !isDocument(task) && (!batch || selected.has(task.id) && selectable(task)))
    .map(entry => ({task: entry.task, sources: sources && entry.sources, results: results && entry.results}))
    .filter(p => p.sources || p.results);
  if (!plans.length) return feedback('选择已失效，请重新选择。');
  const mobile = plans.some(p => mobileTask(p.task));
  if ((batch && sources || mobile) && !await confirmSourceDeletion(plans)) return;
  if (batch || mobile) {
    if (plans.some(({task}) => !selectable(task) || batch && !selected.has(task.id)
      || previousTasks.get(task.id)?.cloudId !== task.cloudId)) return feedback('任务状态已变化，请重新选择删除范围。');
    if (batch) return batchAction('删除', () => runMixedBatch(plans, false));
  }
  const plan = plans[0];
  const scope = {sources: plan.sources, results: plan.results};
  const outcome = plan.task.cloudId ? await cloudRequest('delete', {id: plan.task.cloudId, ...scope})
    : await request('task_delete', {task_ids: [plan.task.id], ...scope});
  const completed = outcome.completed ? deletionSummary({...outcome, mobile}) : '';
  if (outcome.failures.length) feedbackError([completed, ...outcome.failures].filter(Boolean).join('\n'));
  else if (completed) feedback(completed, 'success');
}
function addDeleteOptions(panel, entries) {
  const documentEntries = entries.filter(entry => entry.documents);
  if (documentEntries.length) menuButton('删除刷机包链接文档（' + documentEntries.length + ' 份）…', () => deleteDocuments(documentEntries.filter(entry => !entry.batch || selected.has(entry.task.id)).map(entry => entry.task)), false, panel);
  const mobile = entries.some(e => mobileTask(e.task));
  const mobileOnly = entries.every(e => mobileTask(e.task));
  const options = [
    [mobileOnly ? '仅原始日志包' : '仅源日志包', true, false],
    [mobileOnly ? '仅解密结果' : mobile ? '仅解压和解密结果' : '仅解压结果（含报告）', false, true],
    [mobile ? '全部文件' : '源日志包和解压结果', true, true],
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
  if (row === highlighted && Boolean(menuTask) === row?.classList.contains('task-menu-target')
      && !selecting === row?.classList.contains('task-actions-visible')) return;
  const affected = [highlighted, row];
  highlighted = row;
  for (const entry of affected) {
    if (!entry) continue;
    entry.classList.toggle('task-menu-target', entry === row && Boolean(menuTask));
    entry.classList.toggle('task-actions-visible', !selecting && entry === row);
  }
}
const taskMenuPaths = {
  warning: 'M10.3 4L2.6 18a2 2 0 0 0 1.7 3h15.4a2 2 0 0 0 1.7-3L13.7 4a2 2 0 0 0-3.4 0ZM12 9v5m0 3v.3',
  picture: 'M5 3h14q2 0 2 2v14q0 2-2 2H5q-2 0-2-2V5q0-2 2-2ZM3 16l5-5 4 4 3-3 6 6M17 8a1.5 1.5 0 1 1-3 0 1.5 1.5 0 1 1 3 0',
  video: 'M5 4h14q2 0 2 2v12q0 2-2 2H5q-2 0-2-2V6q0-2 2-2ZM10 8.5v7l5.5-3.5Z',
  live: 'M21 12a9 9 0 1 1-18 0 9 9 0 1 1 18 0M17 12a5 5 0 1 1-10 0 5 5 0 1 1 10 0M13 12a1 1 0 1 1-2 0 1 1 0 1 1 2 0',
  back: 'M20 12H4m7-7-7 7 7 7', filter: 'M3 5h18l-7 8v5l-4 2v-7Z',
  link: 'M10 14a4 4 0 0 0 6 0l4-4a4.24 4.24 0 0 0-6-6l-2 2M14 10a4 4 0 0 0-6 0l-4 4a4.24 4.24 0 0 0 6 6l2-2',
  download: 'M12 3v12m-5-5 5 5 5-5M4 15v5h16v-5',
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
  if (action) button.onclick = () => { closeTaskMenu(); attempt(action); };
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
function menuGroup(label, graphic, trigger) {
  const parent = taskMenu.firstElementChild;
  trigger ??= menuButton(label, null, false, parent, graphic);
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
      key: 'retry', label: task.sourceIncomplete ? '重新下载原包' : task.stage === '已解密 · 待登记' ? '重试登记' : mobileTask(task) && task.dragReady ? '重新解密' : '重试', icon: 'refresh',
      run: () => cloudRequest('retry', { id: task.cloudId }),
    };
    return null;
  }
  if (mobileTask(task) && !task.output) {
    return { key: 'retry', label: '重新解密', icon: 'refresh', run: () => request('decode_input', {
      id: task.id, platform: task.log_type === 'iOS' ? 'iOS' : '安卓／鸿蒙',
    }) };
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
function disableDeletion(button, reason) {
  button.disabled = true;
  button.dataset.hint = reason;
  button.setAttribute('aria-description', reason);
}
function showMobileDeletion(button, entries) {
  const [{sources, results, reason}] = entries;
  if (!sources && !results) {
    disableDeletion(button, reason || '文件已移除或无法核验，请检查日志位置。');
    return;
  }
  button.disabled = false;
  delete button.dataset.hint;
  button.removeAttribute('aria-description');
  if (sources && results) {
    addDeleteOptions(menuGroup('删除文件', 'delete', button), entries);
  } else {
    button.querySelector('.task-menu-label').textContent = sources ? '删除日志包' : '删除解密结果';
    button.onclick = () => {
      closeTaskMenu();
      attempt(() => runFileDeletion(entries, sources, results));
    };
  }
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
  if (photos.running(task.id)) menuButton('停止核对', () => photos.running(task.id) && photos.stop(), false, panel, 'close');
  else if (photos.eligible(task)) menuButton('相册备份核对', () => photos.load([task]), photos.busy, panel, 'picture');

  let locate, reanalyze, directory;
  if (!task.cloudId) {
    locate = menuButton(task.directory ? '打开源目录' : '定位日志包',
      () => invoke('open_task_source', { id: task.id }), true, panel, 'locate');
    if (analyzed && primary?.key !== 'retry') {
      reanalyze = menuButton('重新分析', () => request('reanalyze', { id: task.id }), false, panel, 'refresh');
      reanalyze.hidden = !task.report;
    }
  }
  if (task.cloudId && mobileTask(task) && task.dragReady) {
    menuButton('定位日志包', () => cloudRequest('locate_mobile', {id: task.cloudId}), false, panel, 'locate');
  }
  const related = menuGroup('相关日志', 'related');
  if (task.serial?.trim()) menuButton('查看同设备日志', () => changeFilter(task.serial), false, related);
  const history = row.querySelector('.history-toggle[aria-expanded="false"]');
  if (history) menuButton(task.serial ? '展开该设备的日志' : '展开该客户的日志', () => history.click(), false, related);
  menuButton('查询云端日志', () => openCloud(task.serial), false, related);

  const pcLog = ['Windows', 'macOS', 'Linux', 'PC'].includes(task.log_type);
  const canDecode = !task.cloudId && !active(task) && !task.directory && !task.client_archive && /\.zip$/i.test(task.source);
  const checkLegacyZip = canDecode && task.historical && task.log_type === 'PC';
  const decodeButtons = [];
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
  // 在首次定位菜单前保留删除行。核验只更新本次打开的菜单，切换任务时丢弃旧响应。
  let mobileDelete;
  if (mobileTask(task)) {
    taskMenuSeparator();
    mobileDelete = menuButton('删除文件', null, true, panel, 'delete');
    disableDeletion(mobileDelete, active(task) ? '正在处理日志，请等待任务结束。' : '正在检查文件…');
  }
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
  if (mobileDelete && active(task)) return;
  taskDeleteOptions([task]).then(entries => {
    if (taskMenu.hidden || taskMenu.firstElementChild !== panel) return;
    const [{ sources, results }] = entries;
    if (mobileDelete) showMobileDeletion(mobileDelete, entries);
    else if (sources || results) {
      taskMenuSeparator();
      addDeleteOptions(menuGroup('删除文件', 'delete'), entries);
    }
    if (!taskMenu.querySelector('.task-submenu:not([hidden])')) positionMenu();
  }).catch(error => {
    if (taskMenu.hidden || taskMenu.firstElementChild !== panel) return;
    if (mobileDelete) disableDeletion(mobileDelete, String(error));
    else feedbackError(error);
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
        const record = renderedRows.get(element.closest('.task').dataset.id);
        const task = record?.progress || record?.task;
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
// 只压缩任务行的文案，悬浮提示和复制始终使用 taskReason 的完整内容。
function inlineFailure(task) {
  const reason = taskReason(task).trim();
  if (/日志包不完整或已损坏|日志包已?损坏|ZIP 结构不完整或已损坏|invalid (?:gzip|zip) header/i.test(reason)) return '日志包损坏';
  if (/日志下载不完整/.test(reason)) return '日志下载不完整';
  if (task.source_incomplete || task.sourceIncomplete || reason.includes('日志包不完整')) return '日志包不完整';
  if (/解密服务返回空\s*ZIP|解密结果为空/i.test(reason)) return '解密结果为空';
  if (/解密.*超时/.test(reason)) return '解密超时';
  if (/解密服务暂不可用/.test(reason)) return '解密服务不可用';
  if (/(?:授权|登录)已?过期/.test(reason)) return '登录已过期';
  if (/磁盘空间不足|os error 112\b|no space left on device/i.test(reason)) return '磁盘空间不足';
  if (/系统找不到指定的文件|文件不存在|os error 2\b|no such file or directory/i.test(reason)) return '文件不存在';
  if (/拒绝访问|访问被拒绝|os error 5\b/i.test(reason)) return '访问被拒绝';
  if (!task.error && !task.report_unavailable) return task.historical ? '未保存原因' : '原因未知';

  const summary = reason.replace(/^(?:(?:日志)?(?:分析|解密|下载|解压)?失败[：:]\s*)+/, '')
    .split(/[，,。；;：:\r\n（(]/, 1)[0].trim();
  if (!/\p{Script=Han}/u.test(summary) || summary === '失败') return task.stage === '解密服务异常' ? task.stage : '原因待确认';
  return summary.length > 10 ? summary.slice(0, 9) + '…' : summary;
}

// 只在行宽或内容变化时测量。折叠的原因仍保留自然宽度，扩宽窗口即可整段恢复。
const failureLayout = new ResizeObserver(entries => {
  // 批量读取所有宽度后再改折叠状态，避免每一行都触发一次同步布局。
  const changes = [];
  for (const {target: meta, contentRect} of entries) {
    if (!meta.isConnected || !contentRect.width) continue;
    const reason = meta.querySelector('.task-error');
    const parts = [...meta.children].filter(part => part.getClientRects().length);
    const gap = parseFloat(getComputedStyle(meta).columnGap);
    const needed = parts.reduce((sum, part) => sum + part.getBoundingClientRect().width, gap * (parts.length - 1));
    const folded = needed > contentRect.width;
    if (reason.classList.contains('folded') !== folded) changes.push({reason, folded});
  }
  for (const {reason, folded} of changes) reason.classList.toggle('folded', folded);
});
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
  searchMatches = null;
  if (!progress) fullRefresh = true;
  else progressRows.set(progress.id, progress);
  if (!renderFrame) renderFrame = requestAnimationFrame(() => {
    if (fullRefresh) return render(false);
    renderFrame = 0;
    // 阶段和字节变化不会改变排序、折叠或选择，只触碰对应行。
    for (const [id, progress] of progressRows) {
      const previous = previousTasks.get(id);
      if (!previous || previous.cloudId !== progress.cloudId) continue;
      const task = progress.cloudId ? progress : projectTask(progress);
      previousTasks.set(id, task);
      const record = renderedRows.get(id);
      if (!record) continue;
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
    || historyPriority(task) !== historyPriority(previous) || finalFailure(task) !== finalFailure(previous)
    || task.log_type !== previous.log_type || task.smart !== previous.smart || task.report !== previous.report
    || taskGroup(task) !== taskGroup(previous) || matchesFilter(task) !== matchesFilter(previous);
}
function rowChanged(task, previous) {
  if (task === previous) return false;
  if (task.cloudId && (task.stage === '已解密 · 待登记') !== (previous.stage === '已解密 · 待登记')) return true;
  return Object.keys(task).some(key => key !== 'stage' && key !== 'elapsed_ms'
    && task[key] !== previous[key] && JSON.stringify(task[key]) !== JSON.stringify(previous[key]))
    || Object.keys(previous).some(key => !(key in task));
}
function taskStateText(task) {
  if (isDocument(task)) return task.error ? '文档不可用' : '已保存';
  if (finalFailure(task)) return '失败';
  if (task.cloudId || mobileTask(task) && task.stage) return task.stage;
  if (mobileTask(task) && task.state === 'succeeded' && task.output) return '已解密';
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
  return '失败';
}

const taskDate = new Intl.DateTimeFormat('zh-CN', {
  year: 'numeric', month: 'numeric', day: 'numeric', hour: 'numeric', minute: '2-digit', second: '2-digit',
});
// 连续划过任务时只探测最后停留的行。键盘聚焦仍即时探测，真正打开前由核心重新核对。
let locationTimer;
function createTaskRow(task, key, children, fold) {
  // 只替换任务行的阶段和计时，队列状态、排序、自动打开逻辑仍由分析任务管理。
  const progress = photos.running(task.id);
  const timing = progress || task;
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
  const check = document.createElement('input');
  check.type = photos.choice ? 'radio' : 'checkbox';
  if (photos.choice) check.name = 'photo-input';
  check.className = 'task-check';
  check.hidden = !selecting;
  check.disabled = !selectable(task);
  check.checked = selected.has(task.id);
  check.setAttribute('aria-label', '选择 ' + task.source);
  row.append(check);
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
  state.className = 'state ' + (progress || active(task) ? 'running' : complete && !task.error ? 'succeeded' : 'failed');
  state.textContent = taskStateText(timing);
  if (!progress && !active(task) && (!task.decodeLogin || task.error) && (!complete || task.error || task.report_unavailable)) {
    const reason = document.createElement('span');
    reason.className = 'task-reason';
    const detail = taskReason(task);
    reason.textContent = detail === 'os error 112' ? '磁盘空间不足，请释放空间后重试。\n' + detail : detail;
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
    state.onblur = () => { if (!reason.matches(':hover')) hide(); };
    state.addEventListener('keydown', event => {
      if (event.key.toLowerCase() === 'c' && event.ctrlKey && getSelection().isCollapsed) {
        event.preventDefault();
        attempt(() => navigator.clipboard.writeText(taskReason(task)));
      }
    });
    reason.onpointerenter = () => clearTimeout(closeReason);
    reason.onpointerleave = hide;
  }
  meta.append(state);
  if (!progress && finalFailure(task)) {
    const message = inlineFailure(task);
    if (message) {
      const inline = document.createElement('span');
      inline.className = 'task-error folded';
      inline.textContent = '· ' + message;
      inline.setAttribute('aria-hidden', 'true');
      meta.append(inline);
      failureLayout.observe(meta);
    }
  }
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
  time.dataset.hint = (isDocument(task) ? '生成时间 · ' : task.extracted_at ? '解压时间 · ' : '处理时间 · ') + taskDate.format(date);
  meta.append(time);
  let duration;
  if ((timing.runs || timing.elapsed_ms) && timing.state !== 'waiting') {
    duration = document.createElement('span');
    duration.className = 'task-duration';
    if (timing.state === 'running' && timing.runs > 0 && taskTiming.has(timing)) duration.dataset.running = '';
    paintDuration(duration, timing);
    meta.append(duration);
  }
  if (!photos.choice && !progress) smartReminder(task, fold?.open ? [] : children, row, meta);
  if (children.length) historyControls(task, children, key, fold, meta);
  if (!state.hasAttribute('tabindex')) state.dataset.hint = [time.dataset.hint, duration?.textContent].filter(Boolean).join(' ');
  text.append(meta);
  if (progress || !selecting && photos.eligible(task)) photos.attach(task, text, meta);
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
  if (primary) button(primary.key, primary.label, primary.icon, event => runButton(event.currentTarget, primary.run));
  const locate = task.cloudId ? null : button('locate', isDocument(task) ? '定位文档' : '定位日志包', 'locate',
    event => runButton(event.currentTarget, () => isDocument(task) ? openDocument(task, true) : invoke('open_task_source', { id: task.id })));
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
  row.addEventListener('pointerenter', () => {
    pointerRow = task.id;
    updateTaskHighlight();
    clearTimeout(locationTimer);
    locationTimer = setTimeout(() => {
      if (row.isConnected && pointerRow === task.id) probe();
    }, 35);
  });
  row.addEventListener('pointerleave', () => {
    if (pointerRow === task.id) {
      pointerRow = '';
      clearTimeout(locationTimer);
    }
    updateTaskHighlight();
  });
  row.addEventListener('focusin', () => {
    if (pointerRow === task.id) clearTimeout(locationTimer);
    updateTaskHighlight();
    probe();
  });
  row.addEventListener('focusout', () => queueMicrotask(updateTaskHighlight));
  row.oncontextmenu = event => { event.preventDefault(); openMenu(event); };
  const canOpen = ['report', 'folder', 'document'].includes(primary?.key);
  row.ondblclick = event => {
    if (photos.choice && !event.target.closest('button')) photos.confirmChoice(task);
    if (!selecting && canOpen && !event.target.closest('button,input,.state,.history-toggle,.task-reason')) attempt(primary.run);
  };
  row.onkeydown = event => {
    if (event.isComposing || event.defaultPrevented) return;
    if (photos.choice && event.key === 'Enter' && !event.repeat && !event.target.closest('button')) {
      event.preventDefault();
      photos.confirmChoice(task);
      return;
    }
    if (!selecting && event.target === row && event.key === 'Enter' && canOpen && !event.repeat) {
      event.preventDefault();
      attempt(primary.run);
      return;
    }
    if (event.target === row && ['ArrowUp', 'ArrowDown', 'Home', 'End'].includes(event.key)) {
      event.preventDefault();
      const index = Number(row.ariaPosInSet) - 1;
      const next = {ArrowUp: index - 1, ArrowDown: index + 1, Home: 0, End: visibleTasks.length - 1}[event.key];
      if (visibleTasks[next]) revealTask(visibleTasks[next].id);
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
  row.style.setProperty('--action-count', actions.childElementCount);
  row.append(actions);
  return { row, state, duration, task, key, progress, photo: photos.result(task.id), children,
    expanded: Boolean(fold?.open), selecting, choice: Boolean(photos.choice), check, kind,
    groupButton: meta.querySelector('.history-select') };
}
function render(rebuild = true, targetTop, candidates) {
  cancelAnimationFrame(renderFrame);
  renderFrame = 0;
  fullRefresh = false;
  progressRows.clear();
  const entries = candidates ?? (photos.choice ? listTasks().filter(photos.candidate) : listTasks());
  const current = candidates ? previousTasks : new Map(entries.map(task => [task.id, task]));
  const reorder = rebuild || current.size !== previousTasks.size
    || entries.some(task => orderChanged(task, previousTasks.get(task.id)));
  if (reorder) {
    groupedRows = shownTasks(entries);
    targetTop = taskViewport.reset(groupedRows, targetTop ?? list.scrollTop, targetTop === undefined && list.scrollTop > 0);
    renderFilter(entries);
  }
  previousTasks = current;
  renderedSource = tasks;
  visibleTasks = groupedRows.map(({task}) => current.get(task.id));
  updatePool();
  if (showPartialHistory && groupedRows.length) $('#drop-area').removeAttribute('aria-busy');
  const empty = historyReady && !groupedRows.length;
  $('#photos-empty').hidden = !empty || !photos.choice || Boolean(searchScope);
  $('#empty').hidden = !empty || Boolean(photos.choice || taskFilter || searchScope);
  $('#device-empty').hidden = !empty || !taskFilter || Boolean(searchScope);
  $('#search-empty').hidden = !empty || !searchScope;
  list.hidden = !groupedRows.length;
  paintTasks(targetTop);
  updateSelection();
}
function updatePool() {
  const current = previousTasks;
  // 全选仍按可见行和分页范围；只有显式选择整组才纳入折叠的子行。
  selectionPool = [];
  if (selecting) {
    const candidates = visibleTasks.concat(moreUnits.map(unit => current.get(unit.task.id)));
    const expanded = historyScope().folds;
    for (const {key, children} of groupedRows) {
      const fold = expanded.get(key);
      if (!children) continue;
      if (fold?.open) {
        for (const child of children.slice(fold.limit)) candidates.push(current.get(child.id));
      } else {
        for (const child of children) if (selected.has(child.id)) candidates.push(current.get(child.id));
      }
    }
    selectionPool = candidates.filter(selectable);
  }
  if (selected.size) {
    const eligible = new Set(selectionPool.map(task => task.id));
    for (const id of selected) if (!eligible.has(id)) selected.delete(id);
  }
}
function paintTasks(targetTop) {
  const height = list.clientHeight;
  const scroll = targetTop ?? list.scrollTop;
  const top = Math.min(scroll, Math.max(0, taskViewport.height() - height));
  const focused = document.activeElement;
  const focusedTask = focused.closest('.task')?.dataset.id;
  const range = taskViewport.range(top, height, [focusedTask, menuTask, draggingRow, fileDragGesture?.row.dataset.id]);
  const mounted = new Set(range.map(item => item.id));
  for (const [id, record] of renderedRows) {
    if (mounted.has(id)) continue;
    unobserveTask(record.row);
    record.row.remove();
    renderedRows.delete(id);
  }
  let next = list.firstElementChild;
  const folds = historyScope().folds;
  for (const {index, id, before, after} of range) {
    const {key, children = []} = groupedRows[index];
    const task = previousTasks.get(id);
    const fold = folds.get(key);
    let record = renderedRows.get(id);
    if (!record || record.key !== key || record.children.length !== children.length
        || record.children !== children && children.some((child, i) => rowChanged(child, record.children[i]))
        || record.expanded !== Boolean(fold?.open) || record.choice !== Boolean(photos.choice)
        || record.progress !== photos.running(id) || record.photo !== photos.result(id)
        || record.photo && record.selecting !== selecting || rowChanged(task, record.task)
        || !record.progress && Boolean(record.duration) !== Boolean((task.runs || task.elapsed_ms) && task.state !== 'waiting')) {
      const oldRow = record?.row;
      record = createTaskRow(task, key, children, fold);
      renderedRows.set(id, record);
      if (oldRow) {
        if (next === oldRow) next = record.row;
        unobserveTask(oldRow);
        oldRow.replaceWith(record.row);
      }
      taskViewport.observe(record.row);
    } else if (!record.progress && record.task !== task) {
      record.task = task;
      const text = taskStateText(task);
      if (record.state.textContent !== text) record.state.textContent = text;
      if (record.duration && task.state !== 'running') paintDuration(record.duration, task);
    }
    const {row} = record;
    if (record.groupButton) record.groupButton.disabled = !historyReady;
    if (record.selecting !== selecting) {
      record.selecting = selecting;
      record.check.hidden = !selecting;
      if (record.groupButton) record.groupButton.hidden = !selecting;
      if (!selecting && canStartDrag(task)) row.dataset.fileDrag = record.kind;
      else delete row.dataset.fileDrag;
    }
    if (row.ariaPosInSet !== String(index + 1)) row.ariaPosInSet = String(index + 1);
    if (row.ariaSetSize !== String(groupedRows.length)) row.ariaSetSize = String(groupedRows.length);
    if (record.before !== before) {
      row.style.marginTop = before ? before + 'px' : '';
      record.before = before;
    }
    if (record.after !== after) {
      row.style.marginBottom = after ? after + 'px' : '';
      record.after = after;
    }
    paintCheck(record);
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
  if (!taskMenu.hidden && !restoreMenuFocus?.isConnected) closeTaskMenu(false);
  if (targetTop !== undefined) list.scrollTop = top;
  updateTaskHighlight();
  syncDurationTimer();
  photos.syncProgress();
}
function unobserveTask(row) {
  taskViewport.remove(row);
  failureLayout.unobserve(row.querySelector('.task-meta'));
}
function paintCheck({task, row, check, groupButton, children}) {
  const checked = selected.has(task.id);
  row.classList.toggle('selected', checked);
  if (check.checked !== checked) check.checked = checked;
  if (groupButton && selecting) {
    const label = checked && children.every(t => !selectable(t) || selected.has(t.id)) ? '取消整组' : '选择整组';
    if (groupButton.textContent !== label) groupButton.textContent = label;
  }
}
function syncSelection() {
  updatePool();
  for (const record of renderedRows.values()) paintCheck(record);
  updateSelection();
}
list.addEventListener('change', event => {
  if (!selecting || !event.target.matches('.task-check')) return;
  const id = event.target.closest('.task').dataset.id;
  if (!batchBusy) {
    if (photos.choice) selected.clear();
    if (event.target.checked && selectable(previousTasks.get(id))) selected.add(id);
    else selected.delete(id);
  }
  for (const record of renderedRows.values()) paintCheck(record);
  updateSelection();
});
list.addEventListener('click', event => {
  if (!selecting || batchBusy || event.detail >= 2 || event.target.closest(fileDragControls)) return;
  event.target.closest('.task')?.querySelector('.task-check').click();
});
function updateSelection() {
  $('#photos-confirm').hidden = !photos.choice;
  if (photos.choice) {
    $('#batch').hidden = true;
    $('#photos-selection-count').textContent = '已选择 ' + selected.size + ' 项';
    $('#photos-associate').disabled = selected.size !== 1;
    return;
  }
  $('#photos-selected').hidden = !selecting || selected.size !== 2 || !photos.pair(batchSelection());
  $('#photos-selected').disabled = batchBusy || photos.busy;
  $('#archive-selected').disabled = batchBusy || ![...selected].some(id => archivable(tasks.get(id)));
  $('#delete-selected').disabled = batchBusy || !selected.size;
  $('#batch').hidden = !selecting || !groupedRows.length;
  if (!batchBusy) $('#selection-count').textContent = '已选择 ' + selected.size + ' 项';
  $('#remove-selected').disabled = batchBusy || !selected.size;
  const loaded = visibleTasks.filter(selectable);
  const allLoaded = loaded.length > 0 && loaded.every(task => selected.has(task.id));
  $('#select-all').textContent = allLoaded ? '取消全选' : loaded.length < selectionPool.length ? '全选已加载' : '全选';
  $('#select-all').disabled = batchBusy || !loaded.length;
  $('#select-matches').hidden = !historyReady || !allLoaded || selected.size === selectionPool.length;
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
const historyStatus = $('#history-status');
const retryHistory = historyStatus.querySelector('button');
let historyAttempt = 0, showPartialHistory = false, coreListener;
function historyNotice(text, retry = false) {
  historyStatus.hidden = !text;
  historyStatus.querySelector('span').textContent = text;
  retryHistory.hidden = !retry;
}
function recordStartup(stage, started) {
  request('startup_status', {stage, elapsed: Math.round(performance.now() - started)}).catch(console.error);
}
async function loadInitialHistory() {
  const attemptId = ++historyAttempt;
  const started = performance.now();
  const current = () => !closing && attemptId === historyAttempt;
  const area = $('#drop-area');
  let subscription, subscribed = false;
  if (attemptId > 1) historyNotice('正在重新读取历史记录…');
  const partial = setTimeout(() => {
    if (!current()) return;
    showPartialHistory = true;
    if (groupedRows.length) area.removeAttribute('aria-busy');
  }, 1000);
  const slow = setTimeout(() => {
    if (!current()) return;
    area.removeAttribute('aria-busy');
    historyNotice('正在读取历史记录…');
    recordStartup('slow', started);
  }, 3000);
  const timeout = setTimeout(() => {
    if (!current()) return;
    // 订阅本身未响应时允许重试重新建立监听，迟到的旧监听由原请求注销。
    if (!subscribed && coreListener === subscription) coreListener = null;
    historyNotice('历史记录加载超时', true);
    recordStartup('timeout', started);
  }, 8000);
  try {
    // 先订阅再读快照。重试共用订阅，旧请求返回时不能覆盖新快照或任务事件。
    coreListener ??= listen('core-event', ({payload}) => event(payload));
    subscription = coreListener;
    const unlisten = await subscription;
    subscribed = true;
    if (coreListener !== subscription) {
      await unlisten();
      return;
    }
    if (!current()) return;
    const snapshot = await request('initialize', {defer_documents: true, paged: true});
    if (!current()) return;
    const merge = page => {
      for (const task of page.tasks) {
        if (!tasks.has(task.id) && !removedBeforeHistory.has(task.id)) rememberTask(task);
      }
    };
    merge(snapshot);
    if (!receivedDocuments) documents = snapshot.documents || [];
    if (!receivedConfig) applyConfig(snapshot.config);
    if (!receivedMonitor) monitor = snapshot.monitor;
    let cursor = snapshot.cursor;
    if (cursor) {
      area.removeAttribute('aria-busy');
      render();
      renderMonitor();
      recordStartup('first', started);
      // 后续页只合并未被事件更新或删除的记录。首屏可交互，补齐前不提供跨页全选。
      while (cursor && current()) {
        const page = await request('history_page', {cursor});
        if (!current()) return;
        merge(page);
        cursor = page.cursor;
      }
    }
    removedBeforeHistory.clear();
    historyReady = true;
    showPartialHistory = false;
    area.removeAttribute('aria-busy');
    historyNotice('');
    render();
    renderMonitor();
    recordStartup('ready', started);
    attempt(() => checkDocuments(true));
    attempt(restoreSmartHistory);
  } catch (error) {
    if (!current()) return;
    if (!subscribed && coreListener === subscription) coreListener = null;
    area.removeAttribute('aria-busy');
    historyNotice('历史记录加载失败', true);
    recordStartup('failed', started);
    feedbackError(error);
  } finally {
    clearTimeout(partial);
    clearTimeout(slow);
    clearTimeout(timeout);
  }
}
retryHistory.onclick = loadInitialHistory;
async function event(message) {
  if (message.event === 'photos_progress') return photos.progress(message.data);
  fileOperations.event(message);
  if (message.event === 'batch_progress' && batchBusy) {
    $('#selection-count').textContent = `删除 ${message.data.finished}/${message.data.total}`;
    return;
  }
  if (message.event === 'documents') { receivedDocuments = true; documents = message.data; scheduleRender(); return; }
  if (message.event === 'task') {
    const task = message.data;
    const previous = tasks.get(task.id);
    if (previous && (active(task) || previous.output !== task.output || previous.report !== task.report
      || previous.client_output_id !== task.client_output_id)) photos.invalidate(task.id);
    const finished = task.state === 'succeeded' && !task.historical && previous?.state !== 'succeeded';
    if (active(task)) autoOpened.delete(task.id);
    rememberTask(task);
    if (finished) {
      const projected = withSerial(task, identities.get(sourceKey(task.source)));
      const key = taskGroup(projected);
      for (const [filter, scope] of scopes) {
        if (!filter || customerKey(projected.serial) === filter) scope.loaded.add(key);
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
    photos.invalidate(message.data);
    if (!historyReady) removedBeforeHistory.add(message.data);
    tasks.delete(message.data);
    selected.delete(message.data);
    autoOpened.delete(message.data);
    scheduleRender();
  }
  else if (message.event === 'config') {
    const changedOrder = config.task_order !== message.data.task_order;
    applyConfig(message.data);
    renderMonitor();
    if (changedOrder) render();
  }
  else if (message.event === 'monitor_status') { receivedMonitor = true; monitor = message.data; renderMonitor(); }
}
$('#check-monitor').onclick = event => runButton(event.currentTarget, () => auxiliary('settings', 'folders'));
const photos = mountPhotos();
$('#photos-selected').onclick = () => photos.load(batchSelection());
$('#analyze').oncontextmenu = event => { event.preventDefault(); photos.pick(); };
$('#pick-input').onclick = $('#analyze').onclick = event => runButton(event.currentTarget, () => choose('mixed', true));
$('#settings').onclick = event => runButton(event.currentTarget, () => auxiliary('settings'));
$('#cloud').onclick = event => runButton(event.currentTarget, () => openCloud());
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
$('#selection').onclick = () => {
  selecting = !selecting;
  selected.clear();
  if (renderFrame || renderedSource !== tasks) return render();
  updatePool();
  paintTasks();
  updateSelection();
};
function selectTasks(acrossPages) {
  if (composingSearch || batchBusy || (acrossPages && !historyReady)) return;
  applySearch();
  const loaded = visibleTasks.filter(selectable);
  if (!acrossPages && loaded.every(task => selected.has(task.id))) selected.clear();
  else for (const task of acrossPages ? selectionPool : loaded) selected.add(task.id);
  syncSelection();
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
listen('closing', ({payload}) => {
  closing = true;
  document.body.classList.add('closing');
  $('#drop-area').removeAttribute('aria-busy');
  historyNotice('');
  feedback(payload || '正在取消任务并等待文件写入结束…', 'progress');
});
function applyConfig(value) {
  config = value;
  if (receivedConfig) return;
  receivedConfig = true;
  void attempt(readShellRequests);
}
async function readShellRequests() {
  // 取出即出队。首批配置就绪前保留资源管理器请求，避免误判归档目录为空。
  if (!receivedConfig) return;
  for (const action of await invoke('shell_requests')) {
    if (action.method === 'archive') await startArchive({ path: action.path });
  }
}
(async () => {
  // 窗口配色已经由原生首帧管理。外观资源和历史读取互不等待。
  void loadInitialHistory();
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
