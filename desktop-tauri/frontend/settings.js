'use strict';
const { invoke } = window.__TAURI__.core;
const $ = selector => document.querySelector(selector);
const request = (method, args = {}) => invoke('core_request', { method, args });
let config = { watch_dirs: [] }, monitor = { folders: [] }, scanSequence = 0, ready = false;
let cleanupSchedule = {};
const watchFolderRows = new Map();
const localCheckTime = new Intl.DateTimeFormat('zh-CN', { dateStyle: 'medium', timeStyle: 'short' });
const pendingSettings = [];
function notice(text, kind = 'error') {
  const status = $('#notice');
  status.dataset.kind = kind;
  status.textContent = String(text);
}
const hints = bindHints($('#settings-hint'));
const feedbackPopup = $('#settings-feedback-popup');
const toast = bindToast(feedbackPopup);

// 操作回执用浮层，账号和表单错误留在对应设置项旁，切回页签仍可查看。
const settingsFeedback = new MutationObserver(records => {
  for (const { target } of records) {
    const node = target.nodeType === Node.TEXT_NODE ? target.parentElement : target;
    const message = node.closest?.('.settings-feedback');
    if (!message || message.closest('section[hidden]')) continue;
    const value = message.textContent.trim();
    if (!value) {
      if (feedbackPopup.dataset.source === message.id) toast.hide();
      continue;
    }
    feedbackPopup.dataset.source = message.id;
    toast.show(value, message.dataset.kind || 'error');
  }
});
settingsFeedback.observe($('.settings-content'), { subtree: true, childList: true, characterData: true });

const defaultTicketShifts = ['A1', 'A', 'C', 'B1', 'B'];
let pickingCloudDirectory = false;

let startupAllowed = false;

const settingsWindow = window.__TAURI__.window.getCurrentWindow();
const ticketGap = bindStepper('ticket-gap', 'ticket_gap', 2, 100, '0 关闭接待差值提醒');
const cloudHistory = bindStepper('cloud-history', 'cloud_serial_history_limit', 5, 10, '0 关闭历史建议');

let closing = false;
const closeButton = $('#close');
closeButton.onclick = () => settingsWindow.close();
closeButton.addEventListener('pointermove', () => closeButton.removeAttribute('data-ignore-hover'));
settingsWindow.onCloseRequested(async event => {
  event.preventDefault();
  if (closing) return;
  closing = true;
  try {
    if (shortcutTimer) saveShortcut();
    ticketGap.flush();
    cloudHistory.flush();
    await Promise.allSettled([configWrites, shortcutWrite, startupWrite]);
    for (const dialog of document.querySelectorAll('dialog[open]')) {
      const cancel = new Event('cancel', { cancelable: true });
      if (dialog.dispatchEvent(cancel)) dialog.close();
    }
    // 隐藏后复用 WebView，鼠标可能在窗口外移走，关闭按钮收不到离开事件。
    closeButton.blur();
    closeButton.toggleAttribute('data-ignore-hover', closeButton.matches(':hover'));
    await settingsWindow.hide();
  } catch (error) {
    notice(error);
  } finally {
    closing = false;
  }
});
$('#view-logs').onclick = () => invoke('open_auxiliary', { label: 'logs' }).catch(notice);
for (const button of [$('#project-repo'), $('#project-feedback')]) {
  button.onclick = async () => {
    if (button.ariaBusy === 'true') return;
    button.ariaBusy = 'true';
    try {
      await invoke('open_project', { feedback: button.id === 'project-feedback' });
    } catch (error) {
      notice(error);
    } finally {
      button.removeAttribute('aria-busy');
    }
  };
}
function showTab(name) {
  if (!['general', 'appearance', 'folders', 'shortcuts', 'tickets', 'cloud', 'about'].includes(name)) return;
  const content = $('.settings-content');
  if (name !== 'cloud' && $('#cloud-directory-menu').matches(':popover-open')) directoryMenu.close();
  if ($('#' + name).hidden) {
    hints.close();
    toast.hide();
    content.scrollTop = 0;
  }
  if (name === 'about') refreshWinuiRecovery();
  content.querySelectorAll(':scope > section').forEach(section => { section.hidden = section.id !== name; });
  document.querySelectorAll('[data-tab]').forEach(tab => {
    if (tab.dataset.tab === name) {
      tab.setAttribute('aria-current', 'page');
      tab.scrollIntoView({ block: 'nearest', inline: 'nearest' });
    } else tab.removeAttribute('aria-current');
  });
}
document.querySelectorAll('[data-tab]').forEach(button => {
  button.onclick = () => showTab(button.dataset.tab);
  button.onfocus = () => button.scrollIntoView({ block: 'nearest', inline: 'nearest' });
  button.onkeydown = event => {
    if (!['ArrowLeft', 'ArrowRight', 'Home', 'End'].includes(event.key)) return;
    event.preventDefault();
    const tabs = [...document.querySelectorAll('[data-tab]')];
    const index = event.key === 'Home' ? 0 : event.key === 'End' ? tabs.length - 1 :
      (tabs.indexOf(button) + (event.key === 'ArrowRight' ? 1 : -1) + tabs.length) % tabs.length;
    tabs[index].focus();
    showTab(tabs[index].dataset.tab);
  };
});
showTab(new URL(location.href).searchParams.get('tab') || 'general');
let configWrites = Promise.resolve(), savingPatch;
const mergeableSettings = new Set(['task_order', 'open_mode', 'close_mode', 'cloud_query_days',
  'cloud_list_type', 'ticket_gap', 'cloud_serial_history_limit', 'cloud_auto_clipboard']);
function placeSettingsError(control) {
  const error = $('#settings-error');
  const row = control?.closest('#watch-folders') || control?.closest('.setting-row, .folder-heading, #archive-row');
  if (row) row.after(error);
  else $('.settings-content > section:not([hidden])')?.append(error);
  return error;
}
function save(patch, errorSelector = '#settings-error', control = document.activeElement) {
  if (!ready) return Promise.resolve();
  const update = ['retention_days', 'cleanup_kinds', 'cleanup_enabled'].some(key => key in patch)
    && Object.keys(patch).length === 1 ? renderCleanupSettings : render;
  $(errorSelector).textContent = '';
  // 只覆盖队尾尚未发出的同一偏好。目录、清理、并发等操作仍按原顺序逐次确认。
  const keys = Object.keys(patch), last = pendingSettings.at(-1);
  if (keys.length === 1 && mergeableSettings.has(keys[0]) && last && last !== savingPatch
      && Object.keys(last).length === 1 && Object.hasOwn(last, keys[0])) {
    Object.assign(last, patch);
    update();
    return configWrites;
  }
  pendingSettings.push(patch);
  configWrites = configWrites.then(async () => {
    savingPatch = patch;
    try { config = await request('config', { config: patch }); }
    catch (error) {
      const message = errorSelector === '#settings-error' ? placeSettingsError(control) : $(errorSelector);
      message.textContent = String(error);
      if ('retention_days' in patch) $('#retention-days').value = Object.assign({}, config, ...pendingSettings.slice(1)).retention_days;
    }
    finally { savingPatch = null; pendingSettings.shift(); update(); }
  });
  update();
  return configWrites;
}
function pendingConfig() { return Object.assign({}, config, ...pendingSettings); }
$('#task-order').onchange = () => save({ task_order: $('#task-order').value });
$('#open-mode').onchange = () => save({ open_mode: $('#open-mode').value });
$('#analysis-limit').onchange = () => save({ analysis_limit: Number($('#analysis-limit').value) });
$('#close-mode').onchange = () => save({ close_mode: $('#close-mode').value });
$('#ball-enabled').onchange = () => save({ floating_ball: $('#ball-enabled').checked });
$('#cleanup-enabled').onchange = () => save({ cleanup_enabled: $('#cleanup-enabled').checked });
const cleanupKindButtons = [...document.querySelectorAll('#cleanup-kinds button')];
for (const button of cleanupKindButtons) {
  button.onclick = () => {
    const kind = button.dataset.cleanupKind;
    const selected = pendingConfig().cleanup_kinds;
    save({ cleanup_kinds: selected.includes(kind) ? selected.filter(item => item !== kind) : [...selected, kind] });
  };
}
$('#retention-days').onchange = () => {
  const control = $('#retention-days');
  if (!Number.isInteger(control.valueAsNumber) || control.valueAsNumber < 1 || control.valueAsNumber > 90) {
    control.value = pendingConfig().retention_days;
    placeSettingsError(control).textContent = '保留天数请输入 1 到 90 的整数。';
    return;
  }
  save({ retention_days: control.valueAsNumber });
};
$('#update-check').onchange = () => save({ update_check: $('#update-check').checked });
async function startupState() {
  const [allowed, enabled] = await invoke('startup_state');
  startupAllowed = allowed;
  $('#autostart').disabled = !startupAllowed;
  $('#autostart').dataset.hint = allowed ? '' : '仅安装版可修改系统自启';
  $('#autostart').checked = enabled;
}
let startupWrite;
$('#autostart').onchange = () => {
  const enabled = $('#autostart').checked;
  $('#autostart').disabled = true;
  $('#settings-error').textContent = '';
  startupWrite = invoke('set_startup', { enabled })
    .catch(error => { placeSettingsError($('#autostart')).textContent = String(error); })
    .finally(() => startupState().catch(notice))
    .finally(() => { startupWrite = null; });
};
const shortcutForm = $('#shortcut-form');
shortcutForm.onsubmit = event => event.preventDefault();
const shortcutKey = $('#shortcut-key');
const shortcutOther = $('#shortcut-other');
const shortcutModifiers = [...shortcutForm.querySelectorAll('[data-modifier]')];
const modifierAliases = {
  CTRL: 'Ctrl', CONTROL: 'Ctrl', ALT: 'Alt', OPTION: 'Alt', SHIFT: 'Shift',
  SUPER: 'Super', CMD: 'Super', COMMAND: 'Super', WIN: 'Super',
  CMDORCTRL: 'Ctrl', CMDORCONTROL: 'Ctrl', COMMANDORCTRL: 'Ctrl', COMMANDORCONTROL: 'Ctrl',
};
const defaultShortcut = 'Ctrl+Alt+O';
for (const [label, keys] of [
  ['字母', Array.from('ABCDEFGHIJKLMNOPQRSTUVWXYZ')],
  ['数字', Array.from('0123456789')],
  ['功能键', Array.from({ length: 24 }, (_, index) => 'F' + (index + 1))],
]) {
  const group = document.createElement('optgroup');
  group.label = label;
  group.append(...keys.map(key => new Option(key, key)));
  shortcutKey.append(group);
}
shortcutKey.add(new Option('其他按键…', 'other'));
let shortcutTimer = 0, shortcutWrite = Promise.resolve(), shortcutSequence = 0;
let preserveShortcutDraft = false;

function resetShortcut() {
  if (!preserveShortcutDraft) {
    const parts = (config.hotkey || defaultShortcut).split('+').map(part => part.trim());
    const key = parts.pop();
    const modifiers = parts.map(part => modifierAliases[part.toUpperCase()]);
    shortcutModifiers.forEach(button => button.setAttribute('aria-pressed', String(modifiers.includes(button.dataset.modifier))));
    const simpleKey = key.toUpperCase().replace(/^(KEY|DIGIT)([A-Z0-9])$/, '$2');
    shortcutKey.value = [...shortcutKey.options].some(option => option.value === simpleKey) ? simpleKey : 'other';
    shortcutOther.value = shortcutKey.value === 'other' ? key : '';
  }
  $('#shortcut-enabled').checked = Boolean(config.hotkey);
  $('#shortcut-action').value = config.hotkey_action;
  renderShortcut();
}
function renderShortcut() {
  const enabled = $('#shortcut-enabled').checked;
  $('#shortcut-enabled').disabled = !ready;
  $('#shortcut-other-row').hidden = shortcutKey.value !== 'other';
  for (const control of [...shortcutModifiers, shortcutKey, shortcutOther, $('#shortcut-action')]) {
    control.disabled = !ready || !enabled;
  }
  const label = config.hotkey?.split('+').map(part => {
    const key = part.trim();
    const modifier = modifierAliases[key.toUpperCase()];
    return modifier === 'Super' ? 'Win' : modifier || key;
  }).join(' + ');
  $('#shortcut-applied').textContent = '当前组合：' + (label || '未启用');
}
function shortcutError(message = '') {
  $('#shortcut-error').textContent = message;
  $('#shortcut-error').hidden = !message;
}
function saveShortcut(cause = 'chord') {
  if (cause !== 'action') {
    clearTimeout(shortcutTimer);
    shortcutTimer = 0;
  }
  if (!ready) return;
  const sequence = ++shortcutSequence;
  const enabled = $('#shortcut-enabled').checked;
  const key = shortcutKey.value === 'other' ? shortcutOther.value.trim() : shortcutKey.value;
  const modifiers = shortcutModifiers.filter(button => button.getAttribute('aria-pressed') === 'true').map(button => button.dataset.modifier);
  const valid = Boolean(key && !key.includes('+') && modifiers.some(modifier => modifier !== 'Shift'));
  const action = $('#shortcut-action').value;
  if (cause !== 'action') shortcutError(enabled && !valid ? '请选择 Ctrl、Alt 或 Win 修饰键，以及一个有效按键。' : '');
  if (enabled && !valid && cause !== 'action') {
    if (cause === 'switch') $('#shortcut-enabled').checked = Boolean(config.hotkey);
    renderShortcut();
    return;
  }
  const combo = cause === 'action' ? null : enabled ? [...modifiers, key].join('+') : '';
  shortcutWrite = shortcutWrite.then(async () => {
    if (sequence !== shortcutSequence) return;
    const chosen = combo ?? config.hotkey;
    if (chosen === config.hotkey && action === config.hotkey_action) return;
    // 配置事件刷新已生效组合。编辑状态由最新一轮输入持有。
    try {
      await invoke('set_shortcut', { combo: chosen, action });
      config.hotkey = chosen;
      config.hotkey_action = action;
    } catch (error) {
      try {
        const { config: applied } = await request('settings_snapshot');
        config.hotkey = applied.hotkey;
        config.hotkey_action = applied.hotkey_action;
      } catch { /* 保留原操作的错误信息。 */ }
      if (sequence === shortcutSequence) {
        shortcutError(error);
        if (cause === 'switch') $('#shortcut-enabled').checked = Boolean(config.hotkey);
        if (cause === 'action') $('#shortcut-action').value = config.hotkey_action;
      }
    }
  }).finally(() => {
    renderShortcut();
  });
  renderShortcut();
}
function editShortcut() {
  preserveShortcutDraft = true;
  shortcutSequence++;
  shortcutError();
  clearTimeout(shortcutTimer);
  shortcutTimer = setTimeout(saveShortcut, 250);
  renderShortcut();
}
shortcutModifiers.forEach(button => {
  button.onclick = () => {
    button.setAttribute('aria-pressed', String(button.getAttribute('aria-pressed') !== 'true'));
    editShortcut();
  };
});
shortcutKey.onchange = editShortcut;
shortcutOther.oninput = editShortcut;
$('#shortcut-enabled').onchange = () => saveShortcut('switch');
$('#shortcut-action').onchange = () => saveShortcut('action');
$('#change-archive').onclick = async () => {
  try {
    const paths = await invoke('select_inputs', { kind: 'folder' });
    if (paths.length) await save({ archive_dir: paths[0] });
  } catch (error) { notice(error); }
};
$('#clear-archive').onclick = () => save({ archive_dir: '' });
$('#open-archive').onclick = () => invoke('open_archive_folder').catch(notice);
$('#monitor-enabled').onchange = () => save({ monitor_enabled: $('#monitor-enabled').checked });
$('#add-folder').onclick = async () => {
  try {
    const paths = await invoke('select_inputs', { kind: 'folder' });
    if (paths.length) await save({ watch_dirs: [...pendingConfig().watch_dirs, ...paths] });
  } catch (error) { notice(error); }
};
function renderCleanupSchedule(shown = pendingConfig()) {
  $('#cleanup-next-row').hidden = !shown.cleanup_enabled;
  const text = !shown.watch_dirs.length ? '未配置监控目录'
    : !shown.cleanup_kinds?.length ? '未选择清理范围'
    : cleanupSchedule.checking ? '正在检查'
    : cleanupSchedule.next_check ? localCheckTime.format(cleanupSchedule.next_check) : '';
  const value = $('#cleanup-next');
  if (value.textContent !== text) value.textContent = text;
}
function renderCleanupSettings(shown = pendingConfig()) {
  $('#cleanup-enabled').checked = shown.cleanup_enabled;
  $('#cleanup-kinds-row').hidden = !shown.cleanup_enabled;
  for (const button of cleanupKindButtons) {
    button.setAttribute('aria-pressed', String(shown.cleanup_kinds?.includes(button.dataset.cleanupKind) ?? false));
    button.disabled = !ready;
  }
  const retention = $('#retention-days');
  if (document.activeElement !== retention || retention.value === '') retention.value = shown.retention_days;
  retention.disabled = !ready || !shown.cleanup_enabled;
  renderCleanupSchedule(shown);
}
function render() {
  renderCloudSettings(pendingConfig());
  renderTicketSettings(pendingConfig());
  const shown = pendingConfig();
  $('#task-order').value = shown.task_order || 'newest';
  $('#open-mode').value = shown.open_mode;
  $('#analysis-limit').value = shown.analysis_limit ?? 2;
  $('#monitor-enabled').checked = shown.monitor_enabled;
  for (const label of ['analysis-limit', 'open-mode', 'close-mode', 'monitor-enabled', 'ball-enabled', 'cleanup-enabled', 'update-check', 'add-folder', 'change-archive']) {
    $('#' + label).disabled = !ready;
  }
  $('#close-mode').value = shown.close_mode;
  $('#ball-enabled').checked = shown.floating_ball;
  renderCleanupSettings(shown);
  $('#update-check').checked = shown.update_check;
  $('#archive-row').hidden = !shown.archive_dir;
  $('#archive-empty').hidden = Boolean(shown.archive_dir);
  $('#watch-empty').hidden = Boolean(shown.watch_dirs.length);
  $('#archive-path').textContent = shown.archive_dir;
  $('#archive-path').dataset.hint = shown.archive_dir || '';
  $('#open-archive').disabled = $('#clear-archive').disabled = !ready || !shown.archive_dir;
  renderWatchFolders(shown.watch_dirs);
}
function createWatchFolder(path) {
  const row = document.createElement('div'); row.className = 'watch-folder'; row.setAttribute('role', 'listitem');
  row.innerHTML = '<svg class="directory-icon" aria-hidden="true"><use href="assets/symbols.svg#icon-folder"/></svg>';
  const text = document.createElement('div'); text.className = 'watch-folder-text';
  const name = document.createElement('div'); name.className = 'watch-folder-name'; name.textContent = path; name.dataset.hint = path; name.tabIndex = 0;
  name.setAttribute('aria-label', path);
  const state = document.createElement('div'); state.className = 'watch-folder-state'; state.setAttribute('role', 'status');
  text.append(name, state); row.append(text);
  const scan = document.createElement('button'); scan.className = 'icon-button directory-action'; scan.dataset.hint = '扫描日志包（当前目录及两层子目录）'; scan.setAttribute('aria-label', `扫描 ${path} 及两层子目录中的日志包`); scan.innerHTML = '<svg><use href="assets/symbols.svg#icon-analyze"/></svg>'; row.append(scan);
  scan.firstElementChild.dataset.themeIcon = 'scan-folder';
  const cleanup = document.createElement('button');
  cleanup.className = 'icon-button directory-action'; cleanup.dataset.hint = '查找可清理项（当前目录及两层子目录）';
  cleanup.setAttribute('aria-label', '清理 ' + path);
  cleanup.innerHTML = '<svg aria-hidden="true" viewBox="0 0 24 24"><path d="M4 7h16M9 7V4h6v3m3 0-1 13H7L6 7m4 4v5m4-5v5"/></svg>';
  cleanup.firstElementChild.dataset.themeIcon = 'delete';
  row.append(cleanup);
  const remove = document.createElement('button'); remove.className = 'icon-button'; remove.dataset.hint = '移除监控目录（保留文件）'; remove.setAttribute('aria-label', `移除监控目录 ${path}，保留文件`); remove.innerHTML = '<svg><use href="assets/symbols.svg#icon-close"/></svg>'; remove.onclick = () => save({ watch_dirs: pendingConfig().watch_dirs.filter(p => p !== path) }); row.append(remove);
  const entry = { path, row, state, scan, cleanup, remove };
  scan.onclick = () => scanDirectory(entry, false);
  cleanup.onclick = () => scanDirectory(entry, true);
  row.onkeydown = event => {
    if (event.key === 'Escape' && entry.job && !entry.job.busy) {
      event.preventDefault();
      cancelDirectory(entry);
    }
  };
  return entry;
}
function renderWatchFolders(paths = pendingConfig().watch_dirs) {
  const list = $('#watch-folders');
  const focused = list.contains(document.activeElement) ? document.activeElement : null;
  const wanted = new Set(paths);
  for (const [path, entry] of watchFolderRows) {
    if (wanted.has(path)) continue;
    releaseDirectory(entry);
    entry.row.remove();
    watchFolderRows.delete(path);
  }
  const statuses = new Map(monitor.folders.map(folder => [folder.path.toLowerCase(), folder]));
  [...wanted].forEach((path, index) => {
    if (!watchFolderRows.has(path)) watchFolderRows.set(path, createWatchFolder(path));
    const { row, state, scan, cleanup, remove, job } = watchFolderRows.get(path);
    const status = statuses.get(path.toLowerCase());
    const text = status?.error || (!monitor.enabled ? '自动监控已暂停' : status?.state === 'ready'
      ? status.mode === 'polling' ? '已就绪 · 兼容轮询' : '已就绪 · 原生监听' : '正在初始化');
    const message = job?.message ?? text;
    if (state.textContent !== message) state.dataset.hint = state.textContent = message;
    scan.disabled = cleanup.disabled = !config.watch_dirs.includes(path) || Boolean(job?.busy || job?.scanning);
    remove.hidden = Boolean(job);
    const current = list.children[index];
    if (current !== row) list.insertBefore(row, current || null);
  });
  if (focused && document.activeElement !== focused) {
    (list.contains(focused) && !focused.disabled ? focused : $('#add-folder')).focus({ preventScroll: true });
  }
}
// 每个目录独立拥有请求和清单。旧请求迟到时只能释放自己的清单。
function releaseDirectory(entry) {
  const job = entry.job;
  if (!job) return;
  if (job.confirming) $('#cleanup-confirm').close('cancel');
  if (hints.owner === job.cancel || job.actions.contains(hints.owner)) hints.close();
  entry.job = null;
  clearTimeout(job.timer);
  if (job.scanning) request('cancel_folder_scan', { root: entry.path, request: job.request }).catch(notice);
  if (job.id != null && !job.busy) request('file_cancel', { id: job.id }).catch(notice);
  job.cancel.remove();
  job.actions.remove();
}
function cancelDirectory(entry) {
  if (!entry.job || entry.job.busy) return;
  const opener = entry.job.cleanup ? entry.cleanup : entry.scan;
  releaseDirectory(entry);
  renderWatchFolders();
  opener.focus({ preventScroll: true });
}
function directoryMessage(entry, message) {
  entry.job.message = entry.state.dataset.hint = entry.state.textContent = message;
}
function finishDirectory(entry, message, error = false) {
  const job = entry.job;
  if (job.busy) job.id = null; // 确认时核心已经取走清单。
  job.scanning = job.busy = false;
  job.actions.remove();
  job.cancel.disabled = false;
  job.cancel.dataset.hint = '收起结果';
  job.cancel.setAttribute('aria-label', `收起 ${entry.path} 的结果`);
  directoryMessage(entry, message);
  renderWatchFolders();
  if (!error) job.timer = setTimeout(() => {
    if (entry.job === job) { releaseDirectory(entry); renderWatchFolders(); }
  }, 4500);
}
async function scanDirectory(entry, cleanup) {
  if (entry.job?.busy || entry.job?.scanning) return;
  releaseDirectory(entry);
  const root = entry.path;
  const cancel = document.createElement('button');
  cancel.className = 'icon-button folder-cancel';
  cancel.innerHTML = entry.remove.innerHTML;
  cancel.setAttribute('aria-label', `取消扫描 ${root}`);
  cancel.onclick = () => cancelDirectory(entry);
  entry.remove.before(cancel);
  const actions = document.createElement('div'); actions.className = 'folder-actions';
  scanSequence = Math.max(scanSequence + 1, Date.now() * 1000);
  const job = entry.job = { request: scanSequence, cleanup, scanning: true, cancel, actions,
    message: cleanup ? '正在查找可清理项…' : '正在查找日志包…' };
  renderWatchFolders();
  cancel.focus({ preventScroll: true });
  cancel.dataset.hint = '取消扫描';
  try {
    const params = { root, request: job.request };
    const result = cleanup ? await request('file_preview', { ...params, kind: 'cleanup', task_ids: [] })
      : await request('scan_candidates', params);
    if (entry.job !== job) {
      if (cleanup) await request('file_cancel', { id: result.id });
      return;
    }
    job.scanning = false;
    if (hints.owner === cancel || document.activeElement === cancel) hints.close();
    job.id = result.id;
    const groups = { TGZ: [], ZIP: [] };
    for (const file of result.candidates || []) groups[/\.zip$/i.test(file.path) ? 'ZIP' : 'TGZ'].push(file.path);
    const counts = cleanup ? result.counts : { TGZ: groups.TGZ.length, ZIP: groups.ZIP.length };
    const total = Object.values(counts).reduce((a,b) => a + b, 0);
    if (!total) {
      finishDirectory(entry, cleanup ? '没有可清理的文件。' : '没有可分析的日志包。');
      return;
    }
    cancel.dataset.hint = '收起结果';
    cancel.setAttribute('aria-label', `收起 ${root} 的结果`);
    job.message = '';
    const choices = document.createElement('div'); choices.className = 'setting-toggle-group';
    choices.setAttribute('role', 'group'); choices.setAttribute('aria-label', cleanup ? '清理类型' : '分析类型');
    const action = document.createElement('button'); action.className = 'action-link folder-submit';
    if (cleanup) action.classList.add('destructive');
    const selected = new Set();
    const update = () => {
      const count = [...selected].reduce((sum, key) => sum + counts[key], 0);
      action.textContent = cleanup ? `删除 ${count} 项…` : `分析 ${count} 份`;
      action.disabled = !count;
      action.dataset.hint = cleanup ? '核对目录和所选类别后删除' : '立即加入分析队列';
    };
    const labels = cleanup ? { sources: '日志包', results: '解压结果（含报告）', documents: '链接文档', empty: '空客户目录' } : { TGZ: 'TGZ', ZIP: 'ZIP' };
    for (const [key, label] of Object.entries(labels)) {
      if (!counts[key]) continue;
      const button = document.createElement('button');
      button.dataset.category = key;
      button.textContent = `${label} ${counts[key]}`;
      if (!cleanup || key === 'results' || key === 'empty') selected.add(key);
      button.setAttribute('aria-pressed', String(selected.has(key)));
      button.onclick = () => {
        if (!selected.delete(key)) selected.add(key);
        button.setAttribute('aria-pressed', String(selected.has(key)));
        update();
      };
      choices.append(button);
    }
    update();
    action.onclick = async () => {
      if (!selected.size || job.busy || job.confirming || entry.job !== job) return;
      if (cleanup) {
        const dialog = $('#cleanup-confirm');
        const scope = [...selected].map(key => labels[key] + ' ' + counts[key] + ' 项');
        $('#cleanup-root').textContent = root;
        $('#cleanup-scope').textContent = '将删除' + scope.join('、') + '。';
        job.confirming = true;
        dialog.returnValue = 'cancel';
        dialog.showModal();
        await new Promise(resolve => dialog.addEventListener('close', resolve, {once: true}));
        job.confirming = false;
        if (entry.job !== job || dialog.returnValue !== 'delete') return;
      }
      job.busy = cancel.disabled = true;
      actions.hidden = true;
      directoryMessage(entry, cleanup ? '正在核对所选文件…' : '正在加入分析队列…');
      renderWatchFolders();
      try {
        if (cleanup) {
          const outcome = await request('file_confirm', { kind: 'cleanup', id: job.id,
            sources: selected.has('sources'), results: selected.has('results'), documents: selected.has('documents'), empty: selected.has('empty') });
          if (entry.job !== job) return;
          const failure = outcome.failures.length ? ' · 部分失败，请查看运行日志' : '';
          finishDirectory(entry, `已清理 ${outcome.completed} 项${failure}`, Boolean(failure));
        } else {
          const paths = [...selected].flatMap(key => groups[key]);
          const result = await request('scan_folder', { root, mode: 'selected', paths });
          if (entry.job === job) finishDirectory(entry, `已入队 ${result.queued} 份 · 已跳过 ${result.skipped} 份`);
        }
      } catch (error) {
        if (entry.job === job) finishDirectory(entry, String(error), true);
      }
    };
    actions.append(choices, action);
    entry.row.append(actions);
    renderWatchFolders();
  } catch (error) {
    if (entry.job === job) finishDirectory(entry, String(error), true);
  }
}
function directoryProgress({ event, data }) {
  for (const entry of watchFolderRows.values()) {
    const job = entry.job;
    if (event === 'folder_progress' && job?.scanning && job.request === data.request) {
      directoryMessage(entry, job.cleanup ? '正在核对清理范围…' : '正在核对日志包…');
    } else if (event === 'cleanup_progress' && job?.busy && job.cleanup && job.id === data.id) {
      if (data.stage === 'verify') directoryMessage(entry, `正在核对所选项目 · ${data.finished}/${data.total}`);
      else if (data.total) {
        const label = data.stage === 'documents' ? '清理链接文档' : '正在清理';
        directoryMessage(entry, `${label} · 已删除 ${data.completed}/${data.total} 项 · ${Math.floor(data.finished * 100 / data.total)}%`);
      }
    }
  }
}
let updateBusy = false, savingSource = false, savingBeta = false;
const betaSwitch = $('#receive-beta-updates');
const channelLabel = $('#update-channel');
function renderBetaPreference() {
  if (!savingBeta) betaSwitch.checked = Boolean(config.receive_beta_updates);
  channelLabel.textContent = config.receive_beta_updates ? 'Beta 通道' : '正式通道';
  betaSwitch.disabled = !ready || updateBusy || savingSource || savingBeta;
}
const sourceForm = $('#update-source-form');
const sourceInput = $('#update-source');
const externalSource = $('#update-source-external');
const editSource = $('#edit-update-source');
const sourceError = $('#update-source-error');
function updateTime(seconds) {
  const date = new Date(seconds * 1000);
  const today = new Date(Date.now());
  const clock = date.toLocaleTimeString('zh-CN', { hour: '2-digit', minute: '2-digit', hour12: false });
  if (date.toDateString() === today.toDateString()) return '今天 ' + clock;
  today.setDate(today.getDate() + 1);
  if (date.toDateString() === today.toDateString()) return '明天 ' + clock;
  return (date.getMonth() + 1) + '月' + date.getDate() + '日 ' + clock;
}
let lastUpdateState;
function renderUpdateTime() {
  const state = lastUpdateState;
  if (!state) return;
  const last = state.last_check ? '上次检查 ' + updateTime(state.last_check) : '';
  const retry = state.retry_at ? updateTime(state.retry_at) + ' 重试' : '';
  const message = state.state === 'available' ? '' : state.message;
  const info = $('#update-status');
  const summary = state.network_failed && state.state === 'error' ? '无法连接工具商店' : message;
  const source = state.external && ['available', 'current'].includes(state.state) ? '外网' : '';
  info.textContent = [summary, source, retry || last].filter(Boolean).join(' · ') || '尚未检查更新';
  info.title = [message, last, retry].filter(Boolean).join(' · ');
  $('#update-reminder-time').textContent = state.remind_at > Date.now() / 1000 && state.automatic !== false
    ? updateTime(state.remind_at) + ' 提醒' : '';
}
window.addEventListener('focus', renderUpdateTime);
$('#view-update').onclick = () => invoke('open_update').catch(error => { sourceError.textContent = String(error); });
function updateState(state) {
  lastUpdateState = state;
  updateBusy = ['checking', 'downloading', 'verifying', 'waiting'].includes(state.state);
  renderUpdateTime();
  $('#available-update').hidden = !state.candidate || state.skipped;
  if (state.candidate) {
    const channel = state.candidate.channel === 'beta' ? 'Beta' : '正式版';
    $('#available-version').textContent = '发现' + channel + ' v' + state.candidate.version;
  }
  $('#check-update').disabled = (updateBusy && state.state !== 'checking') || savingSource || state.state === 'unconfigured';
  renderBetaPreference();
  editSource.disabled = updateBusy || savingSource;
  sourceInput.disabled = externalSource.disabled = updateBusy || savingSource;
  $('#save-update-source').disabled = updateBusy || savingSource;
}
editSource.onclick = () => {
  sourceForm.hidden = !sourceForm.hidden;
  editSource.setAttribute('aria-expanded', String(!sourceForm.hidden));
  if (!sourceForm.hidden) {
    sourceInput.value = config.tool_store_url ?? '';
    externalSource.value = config.tool_store_external_url ?? '';
    sourceError.textContent = '';
    sourceInput.focus();
  }
};
sourceForm.onsubmit = async event => {
  event.preventDefault();
  if (savingSource || updateBusy) return;
  const draft = sourceInput.value;
  savingSource = true;
  renderBetaPreference();
  sourceError.textContent = '';
  editSource.disabled = sourceInput.disabled = externalSource.disabled = $('#save-update-source').disabled = $('#check-update').disabled = true;
  try {
    const saved = await invoke('save_update_source', { url: draft, externalUrl: externalSource.value });
    [config.tool_store_url, config.tool_store_external_url] = saved;
    sourceForm.hidden = true;
    editSource.setAttribute('aria-expanded', 'false');
  } catch (error) {
    sourceError.textContent = String(error);
  } finally {
    savingSource = false;
    updateState(await invoke('update_status'));
    if (sourceForm.hidden) editSource.focus();
    else sourceInput.focus();
  }
};
betaSwitch.onchange = async () => {
  const enabled = betaSwitch.checked;
  savingBeta = true;
  renderBetaPreference();
  sourceError.textContent = '';
  try {
    await invoke('save_beta_preference', { enabled });
    config.receive_beta_updates = enabled;
  } catch (error) {
    sourceError.textContent = String(error);
  } finally {
    savingBeta = false;
    renderBetaPreference();
  }
};
renderBetaPreference();
$('#check-update').onclick = () => invoke('check_update').catch(error => { sourceError.textContent = String(error); });
async function refresh() {
  const snapshot = await request('settings_snapshot');
  config = snapshot.config; monitor = snapshot.monitor; cleanupSchedule = snapshot.cleanup_schedule;
  ready = true;
  render(); resetShortcut();
  await startupState();
  const build = await invoke('desktop_build_info');
  const version = $('#app-version');
  version.textContent = build.revision ? build.version + ' · ' + build.revision.slice(0, 7) : build.version;
  if (build.revision) version.title = build.revision;
  updateState(await invoke('update_status'));
}
render();
renderShortcut();
(async () => {
  await window.__TAURI__.event.listen('tauri-update', ({ payload }) => updateState(payload));
  await window.__TAURI__.event.listen('settings-section', ({ payload }) => showTab(payload));
  await window.__TAURI__.event.listen('core-event', ({ payload }) => {
    if (payload.event === 'folder_progress' || payload.event === 'cleanup_progress') directoryProgress(payload);
    if (payload.event === 'config') {
      const shortcutChanged = config.hotkey !== payload.data.hotkey || config.hotkey_action !== payload.data.hotkey_action;
      const retentionOnly = Object.keys(payload.data).every(key => key === 'retention_days'
        || JSON.stringify(config[key]) === JSON.stringify(payload.data[key]));
      config = payload.data;
      renderBetaPreference();
      if (retentionOnly) renderCleanupSettings();
      else render();
      if (shortcutChanged && !shortcutPending && !shortcutTimer) resetShortcut();
      else if (shortcutChanged) renderShortcut();
    }
    if (payload.event === 'monitor_status') { monitor = payload.data; renderWatchFolders(); }
    if (payload.event === 'cleanup_schedule') { cleanupSchedule = payload.data; renderCleanupSchedule(); }
  });
  await refresh();
})().catch(notice);

async function refreshWinuiRecovery() {
  try {
    const result = await invoke('winui_recovery', { confirm: false });
    $('#winui-recovery-row').hidden = !result.available;
    $('#winui-recovery-error').textContent = result.errors.join(' ');
  } catch (error) {
    $('#winui-recovery-error').textContent = String(error);
  }
}

$('#winui-recovery').onclick = async () => {
  const button = $('#winui-recovery');
  button.disabled = true;
  try {
    const preview = await invoke('winui_recovery', { confirm: false });
    if (!preview.available) return await refreshWinuiRecovery();
    const items = [
      ...preview.directories.map(path => '监控目录 · ' + path),
      ...(preview.archive ? ['归档目录 · ' + preview.archive] : []),
      ...(preview.download ? ['默认下载位置 · ' + preview.download] : []),
      ...(preview.history ? ['处理记录 · ' + preview.history + ' 条'] : []),
      ...(preview.reports ? ['旧报告入口 · ' + preview.reports + ' 条'] : []),
      ...(preview.cloud_downloads ? ['云端下载记录 · ' + preview.cloud_downloads + ' 条'] : []),
      ...(preview.cloud_serials ? ['序列号历史 · ' + preview.cloud_serials + ' 条'] : []),
      ...preview.accounts.map(account => account + ' · 待验证 WinUI 会话')
    ];
    $('#winui-recovery-items').replaceChildren(...items.map(text => {
      const item = document.createElement('li');
      item.textContent = text;
      return item;
    }));
    $('#winui-recovery-status').textContent = preview.errors.join(' ');
    $('#winui-recovery-dialog').showModal();
  } catch (error) {
    $('#winui-recovery-error').textContent = String(error);
  } finally { button.disabled = false; }
};

$('#winui-recovery-cancel').onclick = () => $('#winui-recovery-dialog').close();
$('#winui-recovery-confirm').onclick = async () => {
  const dialog = $('#winui-recovery-dialog');
  const confirm = $('#winui-recovery-confirm');
  const cancel = $('#winui-recovery-cancel');
  confirm.disabled = cancel.disabled = true;
  dialog.oncancel = event => event.preventDefault();
  $('#winui-recovery-status').textContent = '正在恢复 WinUI 数据…';
  let errors = [];
  try {
    const result = await invoke('winui_recovery', { confirm: true });
    errors = result.errors;
    dialog.close();
    await refreshWinuiRecovery();
    if (!errors.length) notice('WinUI 数据恢复完成。', 'success');
  } catch (error) {
    errors = [String(error)];
    dialog.close();
  } finally {
    $('#winui-recovery-error').textContent = errors.join(' ');
    dialog.oncancel = null;
    confirm.disabled = cancel.disabled = false;
    if (!$('#winui-recovery-row').hidden) $('#winui-recovery').focus();
    else $('[data-tab=about]').focus();
  }
};

$('#export-diagnostics').onclick = async () => {
  const button = $('#export-diagnostics');
  button.disabled = true;
  try {
    const file = await invoke('export_diagnostics');
    if (file) notice('诊断日志已导出到 ' + file, 'success');
  } catch (error) { notice(error); }
  finally { button.disabled = false; }
};

function renderCloudSettings(config) {
  const path = config.cloud_download_dir || '';
  const unavailable = path && !config.watch_dirs.some(root => root.toLowerCase() === path.toLowerCase());
  const pathLabel = $('#cloud-path');
  pathLabel.textContent = unavailable ? '已从监控清单移除 · ' + path : path || '尚未设置';
  pathLabel.dataset.hint = pathLabel.textContent;
  if (path) pathLabel.tabIndex = 0;
  else pathLabel.removeAttribute('tabindex');
  $('#cloud-directory').disabled = !ready || pickingCloudDirectory;
  $('#cloud-open-folder').disabled = !ready || !path || Boolean(unavailable);
  $('#cloud-days').value = config.cloud_query_days || 1;
  $('#cloud-type').value = config.cloud_list_type ?? '';
  $('#cloud-auto-clipboard').checked = config.cloud_auto_clipboard ?? true;
  cloudHistory.render(config.cloud_serial_history_limit ?? 5);
}
const cloudRequest = (action, args = {}) => invoke('cloud_request', { action, args });
function cloudAccount(state) {
  $('#cloud-account').textContent = state.username ? '已登录 · ' + state.username : state.expired ? '授权已过期' : '未登录';
  $('#cloud-error').textContent = state.auth_error || '';
  $('#cloud-login').hidden = Boolean(state.username);
  $('#cloud-logout').hidden = !state.username;
  $('#cloud-remember').checked = state.remember;
}
async function cloudAccountAction(action, args) {
  try {
    const state = await cloudRequest(action, args);
    if (state && typeof state === 'object') cloudAccount(state);
  } catch (error) {
    $('#cloud-error').textContent = String(error);
    if (action === 'remember') $('#cloud-remember').checked = !args.enabled;
  }
}
$('#cloud-login').onclick = () => cloudAccountAction('login');
function showDecodeAccount({ signed_in: signedIn, remember, restored, expired, error }) {
  $('#decode-remember').checked = remember;
  $('#decode-error').textContent = error || '';
  const status = $('#decode-status');
  if (!signedIn) status.textContent = expired ? '授权已过期' : '未登录';
  else if (restored) status.textContent = remember ? '已记住登录' : '仅本次使用';
  else status.textContent = '已登录';
  $('#decode-login').hidden = signedIn;
  $('#decode-logout').hidden = !signedIn;
}
async function decodeAccount(action, enabled = null) {
  const button = $('#decode-' + action);
  if (button?.disabled) return;
  if (button) button.disabled = true;
  $('#decode-error').textContent = '';
  try {
    showDecodeAccount(await invoke('decode_account', { action, enabled }));
  } catch (error) {
    if (action === 'remember') $('#decode-remember').checked = !enabled;
    if (String(error) !== '已取消') $('#decode-error').textContent = String(error);
  } finally {
    if (button) button.disabled = false;
  }
}
$('#decode-login').onclick = () => decodeAccount('login');
$('#decode-remember').onchange = event => decodeAccount('remember', event.target.checked);
$('#decode-logout').onclick = () => decodeAccount('logout');
window.__TAURI__.event.listen('mobile-session', ({ payload }) => showDecodeAccount(payload))
  .then(() => decodeAccount('state')).catch(notice);
$('#cloud-logout').onclick = () => cloudAccountAction('logout');
$('#cloud-remember').onchange = event => cloudAccountAction('remember', { enabled: event.target.checked });
$('#cloud-open-folder').onclick = () => {
  $('#cloud-directory-error').textContent = '';
  return cloudRequest('open_directory').catch(error => { $('#cloud-directory-error').textContent = String(error); });
};
$('#cloud-days').onchange = event => save({ cloud_query_days: Number(event.target.value) });
$('#cloud-type').onchange = event => save({ cloud_list_type: event.target.value });
$('#cloud-auto-clipboard').onchange = event => save({ cloud_auto_clipboard: event.target.checked });

const cloudDirectoryButton = $('#cloud-directory');
const directoryMenu = mountDirectoryMenu(cloudDirectoryButton, $('#cloud-directory-menu'), {
  directories: () => {
    const { watch_dirs: roots, cloud_download_dir: active } = pendingConfig();
    return { roots, active };
  },
  select: path => save({ cloud_download_dir: path }, '#cloud-directory-error'),
  add: addCloudDirectory,
});
$('.settings-content').addEventListener('scroll', () => directoryMenu.close());
async function addCloudDirectory() {
  pickingCloudDirectory = true;
  $('#cloud-directory-error').textContent = '';
  renderCloudSettings(pendingConfig());
  try {
    const path = await cloudRequest('choose_directory');
    if (!path) return;
    const roots = pendingConfig().watch_dirs;
    const existing = roots.find(root => root.toLowerCase() === path.toLowerCase());
    await save(existing ? { cloud_download_dir: existing } : { watch_dirs: [...roots, path], cloud_download_dir: path }, '#cloud-directory-error');
  } catch (error) { $('#cloud-directory-error').textContent = String(error); }
  finally {
    pickingCloudDirectory = false;
    renderCloudSettings(pendingConfig());
    if (document.activeElement === document.body && !$('#cloud').hidden) cloudDirectoryButton.focus();
  }
}
window.__TAURI__.event.listen('cloud-state', ({ payload }) => cloudAccount(payload)).catch(notice);
cloudRequest('state').then(cloudAccount).catch(notice);

const ticketRequest = (action, args = {}) => invoke('ticket_request', { action, args });

function bindStepper(id, key, fallback, max, hint) {
  const input = $('#' + id);
  const errorSelector = '#' + id + '-error';
  const message = $(errorSelector);
  const decrease = $('#' + id + '-decrease');
  const increase = $('#' + id + '-increase');
  let editing = false, timer;
  function value() {
    const number = input.valueAsNumber;
    return Number.isInteger(number) && number >= 0 && number <= max ? number : null;
  }
  function render(saved) {
    if (!editing) input.value = saved;
    const shown = value() ?? saved;
    input.disabled = !ready;
    decrease.disabled = !ready || shown === 0;
    increase.disabled = !ready || shown === max;
    input.dataset.hint = hint;
  }
  function submit(finish) {
    clearTimeout(timer);
    const next = value();
    const saved = pendingConfig()[key] ?? fallback;
    if (next === null && !finish) return;
    editing = false;
    if (next === null) {
      render(saved);
      input.setAttribute('aria-invalid', 'true');
      message.textContent = '请输入 0 到 ' + max + ' 的整数，已恢复为 ' + saved + '。';
      message.scrollIntoView({block: 'nearest'});
      return;
    }
    input.removeAttribute('aria-invalid');
    message.textContent = '';
    if (next !== saved) save({ [key]: next }, errorSelector, input);
    else render(saved);
  }
  function step(delta, button) {
    const current = value() ?? pendingConfig()[key] ?? fallback;
    input.value = Math.max(0, Math.min(max, current + delta));
    const focused = document.activeElement === button;
    submit(true);
    if (focused && button.disabled) input.focus();
  }
  input.oninput = () => {
    editing = true;
    render(pendingConfig()[key] ?? fallback);
    clearTimeout(timer);
    timer = setTimeout(() => submit(false), 350);
  };
  input.onchange = () => submit(true);
  input.onblur = () => { if (editing) submit(true); };
  input.onkeydown = event => {
    if (event.key === 'ArrowUp' || event.key === 'ArrowDown') {
      event.preventDefault();
      step(event.key === 'ArrowUp' ? 1 : -1);
    } else if (event.key === 'Enter') {
      event.preventDefault();
      submit(true);
    }
  };
  decrease.onclick = () => step(-1, decrease);
  increase.onclick = () => step(1, increase);
  return { render, flush: () => { if (editing) submit(true); } };
}

function renderTicketSettings(config) {
  ticketGap.render(config.ticket_gap ?? 2);
  $('#ticket-resume').checked = Boolean(config.ticket_resume);
  $('#ticket-mode').value = config.ticket_mode || 'same_shift';
  document.querySelector('label[for="ticket-mode"]').dataset.hint = config.ticket_mode === 'smart'
    ? '均值按今天的上班时长折算，扣除排定休息。计算方式为同事接待总量 ÷ 同事上班总时长 × 本人上班时长。' : '';
  $('#ticket-excluded-row').hidden = !['exclude_shifts', 'smart'].includes(config.ticket_mode);
  document.querySelector('label[for="ticket-gap"]').dataset.hint = config.ticket_mode === 'smart'
    ? '领先达到阈值立即提醒，离线时也提示差值。设为 0 关闭差值提醒。'
    : '0 关闭接待差值提醒，1–100 设置提醒阈值';
  const exclusionKey = mode => mode === 'smart' ? 'ticket_smart_excluded_shifts' : 'ticket_excluded_shifts';
  document.querySelector('label[for="ticket-resume"]').dataset.hint = config.ticket_mode === 'smart'
    ? '离线时，接待量不高于均值就提醒上线。' : '离线时，接待量不高于比较范围内最低值就提醒上线。';
  const excluded = config[exclusionKey(config.ticket_mode)] || [];
  const container = $('#ticket-excluded');
  const shifts = defaultTicketShifts;
  const existing = [...container.children];
  if (shifts.length !== existing.length || shifts.some((shift, index) => shift !== existing[index].dataset.shift)) {
    const focused = document.activeElement?.dataset.shift;
    const buttons = shifts.map(shift => {
      const button = document.createElement('button');
      button.type = 'button';
      button.dataset.shift = shift;
      button.textContent = shift;
      button.dataset.hint = '排除 ' + shift + ' 班';
      button.setAttribute('aria-label', button.dataset.hint);
      button.onclick = () => {
        // 连续点击读取最新的待保存配置，避免覆盖还在提交中的选择。
        const config = pendingConfig();
        const key = exclusionKey(config.ticket_mode);
        const previous = (config[key] || []).filter(code => shifts.includes(code));
        save({ [key]: previous.includes(shift)
          ? previous.filter(code => code !== shift) : [...previous, shift] });
      };
      return button;
    });
    container.replaceChildren(...buttons);
    buttons.find(button => button.dataset.shift === focused)?.focus();
  }
  for (const button of container.children) {
    button.disabled = !ready;
    button.setAttribute('aria-pressed', String(excluded.includes(button.dataset.shift)));
  }
}
function ticketAccount(state) {
  const account = $('#ticket-account');
  account.textContent = state.username ? '已登录 · ' + state.username : state.expired ? '授权已过期' : '未登录';
  account.dataset.hint = account.textContent;
  $('#ticket-logout').hidden = !state.username;
  $('#ticket-login').hidden = Boolean(state.username);
  $('#ticket-remember').checked = state.remember;
  $('#ticket-error').textContent = state.error || '';
}
async function ticketAccountAction(action, args) {
  try { ticketAccount(await ticketRequest(action, args)); }
  catch (error) {
    $('#ticket-error').textContent = String(error);
    if (action === 'remember') $('#ticket-remember').checked = !args.enabled;
  }
}
$('#ticket-login').onclick = () => ticketAccountAction('login');
$('#ticket-logout').onclick = () => ticketAccountAction('logout');
$('#ticket-remember').onchange = event => ticketAccountAction('remember', { enabled: event.target.checked });
$('#ticket-resume').onchange = event => save({ ticket_resume: event.target.checked });
$('#ticket-mode').onchange = event => save({ ticket_mode: event.target.value });
window.__TAURI__.event.listen('ticket-state', ({ payload }) => ticketAccount(payload)).catch(notice);
ticketRequest('state').then(ticketAccount).catch(notice);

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
