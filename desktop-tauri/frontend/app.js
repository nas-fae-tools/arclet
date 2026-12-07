'use strict';
const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;
const currentWindow = window.__TAURI__.window.getCurrentWindow();
const $ = selector => document.querySelector(selector);
let tasks = new Map(), config = { open_mode: 'report', monitor_enabled: true }, monitor = { enabled: true, folders: [] }, selecting = false;
let choosingInput = false;
const selected = new Set(), autoOpened = new Map(), scopes = new Map();
let taskFilter = null, visibleTasks = [], listOrder, pageTails = [], moreUnits = [];
const batchSize = 50;
const deviceKey = task => task.serial?.trim() && ['固件', 'Windows', 'macOS', 'Linux', 'PC', '安卓', '鸿蒙', 'iOS', '播放器', 'Web', 'Apple TV'].includes(task.log_type) ? task.serial.trim().toLowerCase() + '\0' + task.log_type : '';
const customerKey = name => name?.trim().toLowerCase() || '';
const matchesFilter = task => !taskFilter || task.serial?.trim().toLowerCase() === taskFilter.value;
const resultTime = task => task.extracted_at || task.time;
const newest = (a, b) => resultTime(b) - resultTime(a) || b.id.localeCompare(a.id);
const list = $('#task-list');
let cloudTransfers = [], cloudIdentities = [];
const decodeLogins = new Set();
const cloudActive = row => !['失败', '已取消', '已下载', '已解密', '待继续', '已解密 · 待登记', '等待分析', '未登录', '授权已过期'].includes(row.stage);
const cloudRequest = (action, args = {}) => invoke('cloud_request', { action, args });
const openCloud = (serial = null) => invoke('open_cloud', { serial });
const sourceKey = path => path.replaceAll('/', '\\').replace(/^\\\\\?\\(?=[a-z]:\\)/i, '').replace(/\\+$/, '').toLowerCase();
function listTasks() {
  const retrying = new Set(cloudTransfers.filter(row => row.task_id && row.stage !== '已解密').map(row => row.task_id));
  const core = [...tasks.values()].filter(task => !retrying.has(task.id)).map(task => {
    const records = cloudIdentities.filter(row => sourceKey(row.source) === sourceKey(task.source));
    if (!records.length) return task;
    const types = new Set(records.map(row => row.label).filter(Boolean));
    const serials = new Map(records.map(row => [row.serial.toLowerCase(), row.serial]));
    if (task.serial) serials.set(task.serial.toLowerCase(), task.serial);
    if (task.log_type && task.log_type !== 'PC') types.add(task.log_type);
    return { ...task, serial: serials.size === 1 ? [...serials.values()][0] : '',
      log_type: types.size === 1 ? [...types][0] : '' };
  });
  const coreSources = new Set(core.map(task => sourceKey(task.source)));
  for (const row of cloudTransfers) {
    if (row.core || row.covered || row.source && (!row.local || row.stage === '已解密') && coreSources.has(sourceKey(row.source))) continue;
    const complete = ['已下载', '已解密'].includes(row.stage);
    const busy = cloudActive(row);
    const progress = row.received ? ' · ' + (row.total
      ? Math.min(100, Math.floor(row.received / row.total * 100)) + '%'
      : (row.received / 1048576).toFixed(1) + ' MiB') : '';
    core.push({ id: row.task_id && retrying.has(row.task_id) ? row.task_id : 'cloud-' + row.log.id, cloudId: row.log.id, source: row.source || row.log.name,
      serial: row.log.serial, log_type: row.log.label, customer: row.customer, time: Date.parse(row.log.created) || 0,
      state: complete ? 'succeeded' : busy ? 'waiting' : 'failed', stage: row.stage + progress,
      error: row.error, decodeLogin: ['未登录', '授权已过期'].includes(row.stage), historical: false });
  }
  return core;
}
function updateCloud(state) {
  cloudTransfers = state.transfers;
  cloudIdentities = state.identities;
  render();
}

function historyScope() {
  const key = taskFilter?.value || '';
  if (!scopes.has(key)) scopes.set(key, { loaded: new Set(), folds: new Map(), scroll: 0 });
  return scopes.get(key);
}
function shownTasks() {
  const order = config.task_order === 'oldest' ? -1 : 1;
  if (listOrder !== order) { scopes.clear(); list.scrollTop = 0; listOrder = order; }
  const scope = historyScope();
  const pinned = [], units = [], families = new Map();
  for (const task of listTasks().sort(newest)) {
    if (!matchesFilter(task)) continue;
    if (active(task) || (!task.historical && task.state !== 'succeeded')) { pinned.push({task}); continue; }
    const family = deviceKey(task);
    const customer = customerKey(task.customer);
    const key = customer ? 'customer:' + customer : family ? 'device:' + family : 'task:' + task.id;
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
    const children = [...unit.children].sort((a,b) => order * newest(a,b));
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
function changeFilter(label = '') {
  const value = label.trim().toLowerCase();
  if ((taskFilter?.value || '') === value) return;
  historyScope().scroll = list.scrollTop;
  taskFilter = value ? {value, label} : null;
  selected.clear();
  render();
  list.scrollTop = historyScope().scroll;
}
$('#clear-device-filter').onclick = () => changeFilter();
function renderFilter() {
  const count = taskFilter ? listTasks().filter(matchesFilter).length : 0;
  const caption = $('#device-filter-caption');
  caption.textContent = taskFilter ? taskFilter.label + ' · ' + count + ' 份' : '';
  caption.title = caption.textContent;
  $('#device-filter-bar').hidden = !taskFilter;
}
function icon(name) { const svg = document.createElementNS('http://www.w3.org/2000/svg', 'svg'); const use = document.createElementNS(svg.namespaceURI, 'use'); use.setAttribute('href', `assets/symbols.svg#icon-${name}`); svg.append(use); return svg; }
const toast = bindToast($('#feedback'));
function feedback(text, kind) {
  $('#feedback-text').textContent = String(text);
  toast.show(text, kind);
}
const feedbackError = error => feedback(error, 'error');
async function attempt(action) { try { return await action(); } catch (error) { feedbackError(error); return null; } }
const request = (method, args = {}) => invoke('core_request', { method, args });
const fileOperations = mountFileOperations(request, feedback);
const auxiliary = (label, section = null) => attempt(() => invoke('open_auxiliary', { label, section }));
async function openResult(task, report) { await attempt(() => invoke('open_result', { id: task.id, report })); }
const active = task => task && (task.waiting_retry || ['running', 'waiting', 'deferred'].includes(task.state));
const archivable = task => task && !task.cloudId && !task.directory && !task.client_output_id && !/\.zip$/i.test(task.source) && !active(task) && task.state !== 'failed';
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
  $('#monitor .dot').classList.toggle('warning', monitor.enabled && warning);
  $('#monitor .dot').classList.toggle('paused', !monitor.enabled || !folders.length || warning || initializing);
  $('#monitor').title = folders.map(folder => `${folder.path}：${folder.error || (folder.mode === 'polling' ? '兼容轮询' : folder.state === 'ready' ? '原生监听已就绪' : '正在初始化')}`).join('\n') || '在目录管理中添加文件夹，启动时不会自动分析已有包。';
  $('#toggle-monitor span:last-child').textContent = config.monitor_enabled ? '暂停监控' : '启用监控';
  $('#toggle-monitor .menu-glyph').textContent = config.monitor_enabled ? 'Ⅱ' : '▷';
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
document.addEventListener('focusin', event => {
  lastFocusedTask = event.target.closest?.('.task')?.dataset.id || lastFocusedTask;
});
listen('ball-restore-main', () => {
  const root = document.documentElement;
  root.removeAttribute('data-keyboard-navigation');
  document.body.setAttribute('data-restored-by-ball', '');
  const row = lastFocusedTask && document.getElementById('task-' + lastFocusedTask);
  (row || $('#drop-area')).focus({ preventScroll: true });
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
  return task.cloudId ? cloudRequest('remove_task', { id: task.cloudId })
    : request('remove', { task_ids: [task.id] });
}
async function taskDeleteOptions(entries) {
  return Promise.all(entries.map(async task => ({
    task,
    ...(task.cloudId ? await cloudRequest('delete_options', { id: task.cloudId })
      : await request('task_delete_options', { task_ids: [task.id] })),
  })));
}
async function runFileDeletion(entries, sources, results) {
  const failures = [];
  let completed = false;
  for (const {task, sources: hasSource, results: hasResult} of entries) {
    const scope = { sources: sources && hasSource, results: results && hasResult };
    try {
      if (scope.sources || scope.results) {
        const outcome = task.cloudId
          ? await cloudRequest('delete', { id: task.cloudId, ...scope })
          : await request('task_delete', { task_ids: [task.id], ...scope });
        completed ||= Boolean(outcome.completed);
        failures.push(...outcome.failures);
      } else if (sources && !hasSource && !hasResult) {
        await removeTask(task);
        completed = true;
      }
    } catch (error) {
      failures.push(String(error));
    }
  }
  if (failures.length) feedbackError((completed ? '部分任务已处理。\n' : '') + failures.join('\n'));
  else if (completed) feedback('已删除。', 'success');
}
function addDeleteOptions(panel, entries) {
  const options = [
    ['仅源日志包', true, false],
    ['仅解压结果（含报告）', false, true],
    ['源日志包和解压结果', true, true],
  ];
  for (const [label, sources, results] of options) {
    if (sources && !entries.some(entry => entry.sources) || results && !entries.some(entry => entry.results)) continue;
    menuButton(label, () => runFileDeletion(entries, sources, results), false, panel);
  }
}

function updateTaskHighlight() {
  const focus = document.activeElement;
  const focusedRow = focus.closest('.task')?.dataset.id;
  const id = menuTask || (focus.matches(':focus-visible') ? focusedRow : '') || pointerRow || focusedRow;
  const row = id && document.getElementById('task-' + id);
  const group = row?.dataset.group;
  for (const entry of list.children) {
    entry.classList.toggle('task-group-active', Boolean(group && entry.dataset.group === group));
    const showActions = !selecting && entry === row;
    entry.classList.toggle('task-actions-visible', showActions);
    if (showActions) {
      const actions = entry.querySelector('.task-actions');
      entry.style.setProperty('--action-width', actions.offsetWidth + 'px');
    }
  }
}
const taskMenuGlyphs = {
  report: '\uE8A5', folder: '\uE8B7', refresh: '\uE72C', locate: '\uE721', back: '\uE72B',
  copy: '\uE8C8', archive: '\uE74E', remove: '\uE738', delete: '\uE74D', close: '\uE711',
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
    const glyph = document.createElement('span');
    glyph.className = 'task-menu-icon';
    glyph.textContent = taskMenuGlyphs[graphic];
    glyph.setAttribute('aria-hidden', 'true');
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
  panel.style.width = '';
  panel.firstElementChild.hidden = true;
  taskMenu.firstElementChild.hidden = false;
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
  const back = menuButton('返回任务操作', () => {}, false, panel, 'back');
  back.classList.add('task-menu-back');
  back.hidden = true;
  back.onclick = () => dismissSubmenu()?.focus({ preventScroll: true });
  trigger.setAttribute('aria-haspopup', 'menu');
  trigger.setAttribute('aria-expanded', 'false');
  function expand(focus) {
    if (panel.hidden) {
      dismissSubmenu();
      const rowBounds = trigger.getBoundingClientRect();
      const bounds = parent.getBoundingClientRect();
      panel.hidden = false;
      trigger.setAttribute('aria-expanded', 'true');
      const fitsRight = bounds.right + panel.offsetWidth <= innerWidth - taskMenuInset;
      // 原位切换由点击或键盘触发，鼠标掠过其余菜单项时仍能继续选择。
      if (!fitsRight && !focus) {
        dismissSubmenu();
        return;
      }
      back.hidden = fitsRight;
      if (fitsRight) {
        positionTaskPanel(panel, bounds.right, rowBounds.top);
      } else {
        parent.hidden = true;
        panel.style.width = bounds.width + 'px';
        positionTaskPanel(panel, bounds.left, bounds.top);
      }
    }
    panel.onexpand?.();
    if (focus) (taskMenuItems(panel).find(item => item !== back) || panel).focus({ preventScroll: true });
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
  if (task.cloudId) {
    if (task.decodeLogin) return null;
    if (active(task)) return { key: 'cancel', label: '取消下载或处理', icon: 'close', run: () => cloudRequest('cancel', { id: task.cloudId }) };
    if (task.state !== 'succeeded') return {
      key: 'retry', label: task.stage === '已解密 · 待登记' ? '重试登记' : '重试', icon: 'refresh',
      run: () => cloudRequest('retry', { id: task.cloudId }),
    };
    return null;
  }
  if (task.state === 'succeeded') {
    if (task.report) return { key: 'report', label: '打开报告', icon: 'report', run: () => openResult(task, true) };
    if (task.client_output_id) return { key: 'folder', label: '打开结果目录', icon: 'folder', run: () => openResult(task, false) };
    return { key: 'retry', label: '重新分析', icon: 'refresh', run: () => request('reanalyze', { id: task.id }) };
  }
  if (task.state === 'interrupted' || task.state === 'failed' && /\.zip$/i.test(task.source)) {
    return { key: 'retry', label: /\.zip$/i.test(task.source) ? '重试解压' : '重试分析', icon: 'refresh', run: () => /\.zip$/i.test(task.source) ? request('retry_input', { id: task.id }) : enqueue([task.source], false) };
  }
  return null;
}
function showTaskMenu(task, row, event, anchor) {
  if (selecting) return;
  closeTaskMenu(false);
  list.querySelectorAll('.task-reason:not([hidden])').forEach(tip => { tip.hidden = true; });
  const panel = document.createElement('div');
  panel.className = 'popover task-menu-panel';
  panel.setAttribute('role', 'menu');
  panel.setAttribute('aria-label', '任务操作');
  taskMenu.replaceChildren(panel);
  menuTask = task.id;
  restoreMenuFocus = anchor || row;
  const failed = task.state === 'failed';
  const complete = task.state === 'succeeded';
  const primary = primaryTaskAction(task);
  if (task.decodeLogin) menuButton('登录', () => loginForDecode(task.cloudId), decodeLogins.has(task.cloudId), panel);
  if (failed && !task.decodeLogin || complete && task.error) menuButton('复制失败原因', () => navigator.clipboard.writeText(taskReason(task)), false, panel, 'copy');
  if (primary) menuButton(primary.label, primary.run, false, panel, primary.icon);
  if (!task.cloudId && !active(task) && !task.directory && !task.client_archive && /\.zip$/i.test(task.source)) {
    const decode = menuGroup('解密移动端日志', 'folder');
    for (const platform of ['安卓／鸿蒙', 'iOS']) {
      menuButton(platform, () => request('decode_input', { id: task.id, platform }), false, decode);
    }
  }
  if (complete && !task.cloudId && !task.client_output_id) {
    if (task.output) menuButton('打开解压目录', () => openResult(task, false), false, panel, 'folder');
    if (task.report) menuButton('重新分析', () => request('reanalyze', { id: task.id }), false, panel, 'refresh');
  }
  const locate = !task.cloudId && menuButton(task.directory ? '打开源目录' : '定位日志包',
    () => invoke('open_task_source', { id: task.id }), true, panel, 'locate');
  if (panel.childElementCount) taskMenuSeparator();
  const device = menuGroup('同设备日志', 'locate');
  menuButton('查看本地日志', () => changeFilter(task.serial), !task.serial?.trim(), device);
  menuButton('查询云端日志', () => openCloud(task.serial), false, device);
  const customerHistory = task.customer && row.querySelector('.history-toggle[aria-expanded="false"]');
  if (customerHistory) menuButton('展开该客户的日志', () => customerHistory.click(), false, panel, 'folder');
  let directory;
  if (!task.cloudId) {
    const copy = menuGroup('复制', 'copy');
    if (complete) directory = menuButton('日志目录路径', () => copyLocation(task, 'directory'), true, copy);
    menuButton('源路径', () => copyLocation(task, 'source'), false, copy);
  }
  const infoCount = panel.childElementCount;
  if (archivable(task)) menuButton('归档原包…', () => startArchive({ task_ids: [task.id] }), false, panel, 'archive');
  const allowRemove = !active(task) && (task.cloudId || ['succeeded', 'interrupted'].includes(task.state));
  if (allowRemove) menuButton('从列表移除', () => removeTask(task), false, panel, 'remove');
  if (panel.childElementCount > infoCount) {
    const separator = document.createElement('hr');
    separator.setAttribute('role', 'separator');
    panel.children[infoCount].before(separator);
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
  taskDeleteOptions([task]).then(entries => {
    if (taskMenu.hidden || taskMenu.firstElementChild !== panel) return;
    const [{ sources, results }] = entries;
    if (panel.childElementCount === infoCount) taskMenuSeparator();
    if (!sources && !allowRemove) menuButton('从列表移除', () => removeTask(task), false, panel, 'remove');
    if (sources || results) addDeleteOptions(menuGroup('删除文件', 'delete'), entries);
    if (!taskMenu.querySelector('.task-submenu:not([hidden])')) positionMenu();
  }).catch(error => {
    if (!taskMenu.hidden && taskMenu.firstElementChild === panel) feedbackError(error);
  });
  if (locate) request('source_details', { id: task.id }).then(location => {
    if (!taskMenu.contains(locate)) return;
    locate.lastElementChild.textContent = location.label;
    locate.disabled = !location.location;
    if (directory) directory.disabled = !location.directory;
    if (!taskMenu.hidden && !taskMenu.querySelector('.task-submenu:not([hidden])')) {
      positionMenu();
    }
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
  element.title = '实际处理耗时：' + (elapsed / 1000).toFixed(3) + ' 秒\n处理次数：' + (task.runs || '未知');
}
function syncDurationTimer() {
  const visibleRunning = list.querySelector('.task-duration[data-running]');
  if (visibleRunning && !durationTimer) {
    durationTimer = setInterval(() => {
      for (const element of list.querySelectorAll('.task-duration[data-running]')) {
        const task = tasks.get(element.closest('.task').dataset.id);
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
  return task.error || (task.historical ? '上次失败，未保存原因' : '未获取到失败原因');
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
function render() {
  renderFilter();
  const scrolled = list.scrollTop;
  const previousOrder = listOrder;
  const rows = shownTasks();
  visibleTasks = rows.map(row => row.task);
  const available = new Set(visibleTasks.map(task => task.id));
  for (const id of selected) if (!available.has(id)) selected.delete(id);
  $('#empty').hidden = rows.length > 0 || Boolean(taskFilter);
  $('#device-empty').hidden = rows.length > 0 || !taskFilter;
  list.hidden = !rows.length;
  const focused = document.activeElement;
  const focusedTask = focused.closest('.task')?.dataset.id;
  let nextFocus;
  list.replaceChildren();
  for (const {task, key, children = []} of rows) {
    const row = document.createElement('article');
    row.className = 'task' + (selected.has(task.id) ? ' selected' : '');
    row.setAttribute('role', 'listitem');
    row.dataset.id = task.id;
    row.id = 'task-' + task.id;
    row.tabIndex = 0;
    const fold = historyScope().folds.get(key);
    if (fold?.open) {
      row.dataset.group = key.replace('\0', ':');
      row.classList.toggle('task-history-child', !children.length);
    }
    if (selecting) {
      const check = document.createElement('input');
      check.type = 'checkbox';
      check.className = 'task-check';
      check.checked = selected.has(task.id);
      check.disabled = Boolean(task.cloudId) || active(task);
      check.setAttribute('aria-label', '选择 ' + task.source);
      check.onchange = () => { check.checked ? selected.add(task.id) : selected.delete(task.id); render(); };
      row.append(check);
    }
    const image = document.createElement('img');
    image.src = task.log_type === 'Windows' || task.log_type === 'PC' ? 'assets/windows.svg' : 'assets/firmware.svg';
    image.className = 'task-kind-icon';
    image.alt = '';
    row.append(image);
    const text = document.createElement('div');
    text.className = 'task-text';
    const name = document.createElement('span');
    name.className = 'task-name';
    name.textContent = task.source.split(/[\\/]/).pop();
    name.title = name.textContent;
    text.append(name);
    const meta = document.createElement('div');
    meta.className = 'task-meta';
    if (task.customer) {
      const customer = document.createElement('span');
      customer.className = 'task-customer';
      customer.textContent = customer.title = task.customer;
      customer.tabIndex = 0;
      customer.dataset.action = 'customer';
      customer.setAttribute('aria-label', '企微名称：' + task.customer);
      const tip = document.createElement('span');
      tip.className = 'task-reason';
      tip.textContent = task.customer;
      tip.hidden = true;
      customer.onfocus = () => {
        if (customer.scrollWidth > customer.clientWidth && taskMenu.hidden) positionTaskTip(tip, customer);
      };
      customer.onblur = () => { tip.hidden = true; };
      customer.addEventListener('keydown', event => { if (event.key === 'Escape') tip.hidden = true; });
      row.append(tip);
      meta.append(customer);
    }
    if (task.log_type) {
      const type = document.createElement('span');
      type.textContent = task.log_type;
      meta.append(type);
    }
    const state = document.createElement('span');
    const complete = task.state === 'succeeded';
    state.className = 'state ' + (complete && !task.error ? 'succeeded' : active(task) ? 'running' : 'failed');
    state.textContent = task.cloudId || task.client_archive ? task.stage : complete ? (task.error ? '重新分析未完成' : task.client_output_id ? '已解压' : task.summary === '原报告不可用' ? '已完成 · 报告不可用' : '已完成') : task.waiting_retry ? task.stage
      : task.state === 'deferred' ? '等待文件写入' : task.state === 'running' ? task.stage
      : task.state === 'waiting' ? (task.stage || '等待分析') : task.state === 'interrupted' ? '已中断' : '分析失败';
    if (!active(task) && (!task.decodeLogin || task.error) && (!complete || task.error)) {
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
        if (event.key === 'Escape') hide();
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
    time.title = (task.extracted_at ? '解压时间 · ' : '处理时间 · ') + date.toLocaleString('zh-CN');
    meta.append(time);
    if ((task.runs || task.elapsed_ms) && task.state !== 'waiting') {
      const duration = document.createElement('span');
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
      if (task.customer) toggle.title = task.customer + ' · 共 ' + (children.length + 1) + ' 份';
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
      button.title = title;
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
    const locate = task.cloudId ? null : button('locate', '定位日志包', 'analyze', () => attempt(() => invoke('open_task_source', { id: task.id })));
    if (locate) locate.disabled = true;
    function openMenu(event) { showTaskMenu(task, row, event, null); }
    const more = button('more', '更多', 'more', event => showTaskMenu(task, row, event, event.currentTarget));
    more.setAttribute('aria-haspopup', 'menu');
    let probing = false;
    function probe() {
      if (!locate || selecting || probing) return;
      probing = true;
      request('source_location', { id: task.id }).then(location => {
        if (!row.isConnected) return;
        locate.disabled = !location.location;
        locate.title = location.label;
        locate.setAttribute('aria-label', location.label);
      }).catch(() => {}).finally(() => { probing = false; });
    }
    row.addEventListener('pointerenter', () => { pointerRow = task.id; updateTaskHighlight(); probe(); });
    row.addEventListener('pointerleave', () => { if (pointerRow === task.id) pointerRow = ''; updateTaskHighlight(); });
    row.addEventListener('focusin', () => { updateTaskHighlight(); probe(); });
    row.addEventListener('focusout', () => queueMicrotask(updateTaskHighlight));
    row.oncontextmenu = event => { event.preventDefault(); openMenu(event); };
    row.onkeydown = event => {
      if (event.key === 'ContextMenu' || (event.shiftKey && event.key === 'F10')) {
        event.preventDefault();
        openMenu(event);
      }
    };
    row.append(actions);
    list.append(row);
    if (task.id === menuTask) restoreMenuFocus = row;
    if (task.id === focusedTask) {
      const action = focused.dataset.action;
      nextFocus = (action ? row.querySelector('[data-action="' + action + '"]') :
        row.querySelector(focused.matches('.task-check') ? '.task-check' : '.state[tabindex]')) || row;
    }
  }
  if (focusedTask) (nextFocus || $('#selection')).focus({ preventScroll: true });
  if (menuTask && !visibleTasks.some(task => task.id === menuTask)) closeTaskMenu(false);
  list.scrollTop = listOrder === previousOrder ? scrolled : 0;
  updateTaskHighlight();
  syncDurationTimer();
  $('#archive-selected').disabled = ![...selected].some(id => archivable(tasks.get(id)));
  $('#delete-selected').disabled = !selected.size;
  $('#batch').hidden = !selecting || !rows.length;
  $('#selection-count').textContent = '已选择 ' + selected.size + ' 项';
  $('#remove-selected').disabled = selected.size === 0;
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
async function refresh() { const snapshot = await request('snapshot'); for (const task of snapshot.tasks) if (!tasks.has(task.id)) rememberTask(task); config = snapshot.config; monitor = snapshot.monitor; render(); renderMonitor(); }
async function event(message) {
  fileOperations.event(message);
  if (message.event === 'task') {
    const task = message.data;
    const finished = task.state === 'succeeded' && !task.historical && tasks.get(task.id)?.state !== 'succeeded';
    rememberTask(task);
    if (finished) {
      const group = deviceKey(task);
      const key = group ? 'device:' + group : 'task:' + task.id;
      for (const [filter, scope] of scopes) {
        if (!filter || task.serial?.trim().toLowerCase() === filter) scope.loaded.add(key);
      }
    }
    render();
    if (task.state === 'succeeded' && !task.historical && !task.error && !task.suppress_auto_open && autoOpened.get(task.id) !== task.report) {
      autoOpened.set(task.id, task.report);
      if (task.report && ['report', 'both'].includes(config.open_mode)) await openResult(task, true);
      if (['folder', 'both'].includes(config.open_mode) || !task.report && config.open_mode === 'report') await openResult(task, false);
    }
  } else if (message.event === 'removed') { tasks.delete(message.data); selected.delete(message.data); autoOpened.delete(message.data); render(); }
  else if (message.event === 'config') { config = message.data; renderMonitor(); render(); }
  else if (message.event === 'monitor_status') { monitor = message.data; renderMonitor(); }
}
$('#analyze').onclick = () => choose('mixed', true);
$('#settings').onclick = () => auxiliary('settings');
$('#cloud').onclick = () => attempt(() => openCloud());
listen('cloud-state', ({ payload }) => updateCloud(payload)).catch(feedbackError);
cloudRequest('state').then(updateCloud).catch(feedbackError);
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
$('#select-all').onclick = () => { for (const task of visibleTasks) selected.add(task.id); render(); };
$('#remove-selected').onclick = () => attempt(async () => {
  for (const task of visibleTasks.filter(task => selected.has(task.id))) await removeTask(task);
});
$('#archive-selected').onclick = () => startArchive({ task_ids: [...selected] });
$('#delete-selected').onclick = async event => {
  const anchor = event.currentTarget;
  if (!taskMenu.hidden && restoreMenuFocus === anchor) return closeTaskMenu();
  closeTaskMenu(false);
  const entries = visibleTasks.filter(task => selected.has(task.id));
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
    const available = await taskDeleteOptions(entries);
    if (!current()) return;
    addDeleteOptions(panel, available);
    const withoutFiles = available.filter(entry => !entry.sources && !entry.results);
    if (withoutFiles.length) {
      menuButton('从列表移除', () => runFileDeletion(withoutFiles, true, false), false, panel, 'remove');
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
async function copyLocation(task, field) {
  const location = await request('source_details', { id: task.id });
  if (!location[field]) throw new Error('日志位置已不存在或暂不可访问。');
  await navigator.clipboard.writeText(location[field]);
}
$('#feedback-log').onclick = () => auxiliary('logs');
$('#minimize').onclick = () => attempt(() => currentWindow.minimize()); $('#maximize').onclick = () => attempt(() => currentWindow.toggleMaximize()); $('#close').onclick = () => currentWindow.close();
window.__TAURI__.app.getVersion().then(version => {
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
