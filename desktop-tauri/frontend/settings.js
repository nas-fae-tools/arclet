'use strict';
const { invoke } = window.__TAURI__.core;
const $ = selector => document.querySelector(selector);
const request = (method, args = {}) => invoke('core_request', { method, args });
let config = { watch_dirs: [] }, monitor = { folders: [] }, scanRoot = '', scanSequence = 0, ready = false;
let cleanupSchedule = {};
const watchFolderRows = new Map();
const localCheckTime = new Intl.DateTimeFormat('zh-CN', { dateStyle: 'medium', timeStyle: 'short' });
const pendingSettings = [];
function notice(text, kind = 'error') {
  const status = $('#notice');
  status.dataset.kind = kind;
  status.textContent = String(text);
}
const fileOperations = mountFileOperations(request, notice);
const hint = $('#settings-hint');
const feedbackPopup = $('#settings-feedback-popup');
const toast = bindToast(feedbackPopup);
let hintTimer, hintOwner;
function closeSettingsHint() {
  clearTimeout(hintTimer);
  if (hintOwner?.getAttribute('aria-describedby') === hint.id) hintOwner.removeAttribute('aria-describedby');
  hintOwner = null;
  hint.hidePopover();
}
function showSettingsHint(owner, message, delay = 0) {
  closeSettingsHint();
  if (!message) return;
  hintTimer = setTimeout(() => {
    if (!owner.getClientRects().length || $('dialog[open]')) return;
    hintOwner = owner;
    hint.textContent = message;
    if (!owner.hasAttribute('aria-describedby')) owner.setAttribute('aria-describedby', hint.id);
    hint.showPopover();
    const bounds = owner.getBoundingClientRect();
    const left = Math.max(8, Math.min(bounds.left, innerWidth - hint.offsetWidth - 8));
    const top = bounds.bottom + hint.offsetHeight + 4 <= innerHeight - 5
      ? bounds.bottom + 4 : bounds.top - hint.offsetHeight - 4;
    hint.style.left = left + 'px';
    hint.style.top = Math.max(5, top) + 'px';
  }, delay);
}
document.addEventListener('pointerover', event => {
  const owner = event.target.closest('[data-hint]');
  if (owner && !owner.contains(event.relatedTarget)) showSettingsHint(owner, owner.dataset.hint, 250);
});
document.addEventListener('pointerout', event => {
  const owner = event.target.closest('[data-hint]');
  if (owner && !owner.contains(event.relatedTarget)) closeSettingsHint();
});
document.addEventListener('focusin', ({ target }) => {
  if (!(target instanceof HTMLElement)) return;
  const label = target.id ? document.querySelector('label[for="' + CSS.escape(target.id) + '"][data-hint]') : null;
  showSettingsHint(target, target.dataset.hint || label?.dataset.hint);
});
document.addEventListener('focusout', closeSettingsHint);
document.addEventListener('pointerdown', closeSettingsHint);
document.addEventListener('scroll', closeSettingsHint, true);
window.addEventListener('resize', closeSettingsHint);
document.addEventListener('keydown', event => {
  if (event.key !== 'Escape') return;
  closeSettingsHint();
  toast.hide();
});

// 现有错误与状态节点继续负责无障碍播报，浮层只负责呈现。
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
for (const root of [$('.settings-content'), $('#scan-dialog')]) {
  settingsFeedback.observe(root, { subtree: true, childList: true, characterData: true });
}
$('#scan-dialog').addEventListener('close', () => {
  if (feedbackPopup.dataset.source === 'scan-error') toast.hide();
});

const defaultTicketShifts = ['A1', 'A', 'C', 'B1', 'B'];
let pickingCloudDirectory = false;

let cleanupRoot = '', startupAllowed = false;

const settingsWindow = window.__TAURI__.window.getCurrentWindow();
const ticketGap = bindStepper('ticket-gap', 'ticket_gap', 2, 100, '0 关闭接待差值提醒');
const cloudHistory = bindStepper('cloud-history', 'cloud_serial_history_limit', 5, 10, '0 关闭历史建议', '#cloud-history-error');

let closing = false;
$('#close').onclick = () => settingsWindow.close();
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
    // 保存后只隐藏，保留已加载的 WebView 供下次打开。
    await settingsWindow.hide();
  } catch (error) {
    notice(error);
  } finally {
    closing = false;
  }
});
$('#view-logs').onclick = () => invoke('open_auxiliary', { label: 'logs' }).catch(notice);
function showTab(name) {
  if (!['general', 'appearance', 'folders', 'shortcuts', 'tickets', 'cloud', 'about'].includes(name)) return;
  const content = $('.settings-content');
  if (name !== 'cloud' && $('#cloud-directory-menu').matches(':popover-open')) directoryMenu.close();
  if ($('#' + name).hidden) {
    closeSettingsHint();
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
});
showTab(new URL(location.href).searchParams.get('tab') || 'general');
let configWrites = Promise.resolve();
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
  pendingSettings.push(patch);
  $(errorSelector).textContent = '';
  configWrites = configWrites.then(async () => {
    try { config = await request('config', { config: patch }); }
    catch (error) {
      const message = errorSelector === '#settings-error' ? placeSettingsError(control) : $(errorSelector);
      message.textContent = String(error);
      if ('retention_days' in patch) $('#retention-days').value = Object.assign({}, config, ...pendingSettings.slice(1)).retention_days;
    }
    finally { pendingSettings.shift(); update(); }
  });
  update();
  return configWrites;
}
function pendingConfig() { return Object.assign({}, config, ...pendingSettings); }
$('#task-order').onchange = () => save({ task_order: $('#task-order').value });
$('#open-mode').onchange = () => save({ open_mode: $('#open-mode').value });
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
  $('#monitor-enabled').checked = shown.monitor_enabled;
  for (const label of ['open-mode', 'close-mode', 'monitor-enabled', 'ball-enabled', 'cleanup-enabled', 'update-check', 'add-folder', 'change-archive']) {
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
  if (cleanupRoot && !config.watch_dirs.includes(cleanupRoot)) {
    cleanupRoot = '';
    fileOperations.invalidate('cleanup');
  }
  renderWatchFolders(shown.watch_dirs);
  if (scanRoot && !config.watch_dirs.includes(scanRoot)) { cancelScan(); notice('该监控目录已移除，候选清单已关闭。', 'info'); }
}
function createWatchFolder(path) {
  const row = document.createElement('div'); row.className = 'watch-folder'; row.setAttribute('role', 'listitem');
  row.innerHTML = '<svg class="directory-icon" aria-hidden="true"><use href="assets/symbols.svg#icon-folder"/></svg>';
  const text = document.createElement('div'); text.className = 'watch-folder-text';
  const name = document.createElement('div'); name.className = 'watch-folder-name'; name.textContent = path; name.dataset.hint = path; name.tabIndex = 0;
  name.setAttribute('aria-label', path);
  const state = document.createElement('div'); state.className = 'watch-folder-state';
  text.append(name, state); row.append(text);
  const scan = document.createElement('button'); scan.className = 'icon-button directory-action'; scan.dataset.hint = '扫描日志包…'; scan.setAttribute('aria-label', `扫描 ${path} 中的已有日志包`); scan.innerHTML = '<svg><use href="assets/symbols.svg#icon-analyze"/></svg>'; scan.onclick = () => scanCandidates(path, scan); row.append(scan);
  const cleanup = document.createElement('button');
  cleanup.className = 'icon-button directory-action'; cleanup.dataset.hint = '清理日志包、解压结果和已登记链接文档…';
  cleanup.setAttribute('aria-label', '清理 ' + path);
  cleanup.innerHTML = '<svg aria-hidden="true" viewBox="0 0 24 24"><path d="M4 7h16M9 7V4h6v3m3 0-1 13H7L6 7m4 4v5m4-5v5"/></svg>';
  cleanup.onclick = () => { cleanupRoot = path; fileOperations.open('cleanup', { root: path }, cleanup); };
  row.append(cleanup);
  const remove = document.createElement('button'); remove.className = 'icon-button'; remove.dataset.hint = '移除监控目录（保留文件）'; remove.setAttribute('aria-label', `移除监控目录 ${path}，保留文件`); remove.innerHTML = '<svg><use href="assets/symbols.svg#icon-close"/></svg>'; remove.onclick = () => save({ watch_dirs: pendingConfig().watch_dirs.filter(p => p !== path) }); row.append(remove);
  return { row, state, scan, cleanup };
}
function renderWatchFolders(paths = pendingConfig().watch_dirs) {
  const list = $('#watch-folders');
  const focused = list.contains(document.activeElement) ? document.activeElement : null;
  const wanted = new Set(paths);
  for (const [path, entry] of watchFolderRows) {
    if (wanted.has(path)) continue;
    entry.row.remove();
    watchFolderRows.delete(path);
  }
  const statuses = new Map(monitor.folders.map(folder => [folder.path.toLowerCase(), folder]));
  [...wanted].forEach((path, index) => {
    if (!watchFolderRows.has(path)) watchFolderRows.set(path, createWatchFolder(path));
    const { row, state, scan, cleanup } = watchFolderRows.get(path);
    const status = statuses.get(path.toLowerCase());
    const text = status?.error || (!monitor.enabled ? '自动监控已暂停' : status?.state === 'ready'
      ? status.mode === 'polling' ? '已就绪 · 兼容轮询' : '已就绪 · 原生监听' : '正在初始化');
    if (state.textContent !== text) state.dataset.hint = state.textContent = text;
    const disabled = !config.watch_dirs.includes(path);
    if (scan.disabled !== disabled) scan.disabled = cleanup.disabled = disabled;
    const current = list.children[index];
    if (current !== row) list.insertBefore(row, current || null);
  });
  if (focused && document.activeElement !== focused) {
    (list.contains(focused) && !focused.disabled ? focused : $('#add-folder')).focus({ preventScroll: true });
  }
}
const scanTypes = ['TGZ', 'ZIP'];
const scanGroups = new Map();
let scanSubmitting = false;
let scanReturnLabel = '';
function scanSelection() {
  return [...$('#candidate-list').querySelectorAll('input:checked')].flatMap(input => scanGroups.get(input.value));
}
function updateScanSelection() {
  const count = scanSelection().length;
  $('#scan-submit').textContent = scanSubmitting ? '正在加入…' : count ? `分析 ${count} 个` : '分析所选';
  $('#scan-submit').disabled = scanSubmitting || !count;
  $('#scan-cancel').disabled = scanSubmitting;
  $('#candidate-list').querySelectorAll('input').forEach(input => { input.disabled = scanSubmitting; });
}
function cancelScan() {
  ++scanSequence;
  scanRoot = '';
  scanGroups.clear();
  $('#scan-dialog').close();
  const opener = [...$('#watch-folders').querySelectorAll('button')].find(button => button.getAttribute('aria-label') === scanReturnLabel);
  (opener || $('#add-folder')).focus({ preventScroll: true });
}
$('#scan-cancel').onclick = cancelScan;
$('#scan-dialog').addEventListener('cancel', event => {
  event.preventDefault();
  if (!scanSubmitting) cancelScan();
});
async function scanCandidates(root, opener) {
  const sequence = ++scanSequence;
  scanRoot = root;
  scanReturnLabel = opener.getAttribute('aria-label');
  scanGroups.clear();
  const list = $('#candidate-list');
  const status = $('#scan-description');
  list.replaceChildren();
  list.hidden = true;
  status.textContent = '正在扫描…';
  $('#scan-error').textContent = '';
  updateScanSelection();
  $('#scan-dialog').showModal();
  try {
    const result = await request('scan_candidates', { root });
    if (sequence !== scanSequence || !config.watch_dirs.includes(root)) return;
    for (const file of result.candidates) {
      // 候选已由 Rust 识别。固件的三种文件后缀在这里共用一组。
      const type = file.path.toLowerCase().endsWith('.zip') ? 'ZIP' : 'TGZ';
      if (!scanGroups.has(type)) scanGroups.set(type, []);
      scanGroups.get(type).push(file.path);
    }
    for (const type of scanTypes) {
      const paths = scanGroups.get(type);
      if (!paths) continue;
      list.append(fileCategory(type, type + ' 日志', paths.length, false));
    }
    list.hidden = !scanGroups.size;
    status.textContent = scanGroups.size ? '' : '没有可分析的日志包。';
  } catch (error) {
    if (sequence === scanSequence) {
      status.textContent = '';
      $('#scan-error').textContent = String(error);
    }
  }
}
$('#candidate-list').onchange = updateScanSelection;
$('#scan-submit').onclick = async () => {
  const paths = scanSelection();
  if (!paths.length || scanSubmitting) return;
  scanSubmitting = true;
  $('#scan-error').textContent = '';
  updateScanSelection();
  try {
    const result = await request('scan_folder', { root: scanRoot, mode: 'selected', paths });
    cancelScan();
    notice(`已入队 ${result.queued} 个 · 已跳过 ${result.skipped} 个`, result.queued ? 'success' : 'info');
  } catch (error) {
    $('#scan-error').textContent = String(error);
  } finally {
    scanSubmitting = false;
    if ($('#scan-dialog').open) updateScanSelection();
  }
};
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
const editSource = $('#edit-update-source');
const sourceError = $('#update-source-error');
function updateState(state) {
  updateBusy = ['checking', 'downloading', 'verifying', 'waiting'].includes(state.state);
  $('#update-status').textContent = state.message || '尚未检查更新';
  $('#check-update').disabled = updateBusy || savingSource || state.state === 'unconfigured';
  renderBetaPreference();
  editSource.disabled = updateBusy || savingSource;
  sourceInput.disabled = updateBusy || savingSource;
  $('#save-update-source').disabled = updateBusy || savingSource;
}
editSource.onclick = () => {
  sourceForm.hidden = !sourceForm.hidden;
  editSource.setAttribute('aria-expanded', String(!sourceForm.hidden));
  if (!sourceForm.hidden) {
    sourceInput.value = config.tool_store_url ?? '';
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
  editSource.disabled = sourceInput.disabled = $('#save-update-source').disabled = $('#check-update').disabled = true;
  try {
    config.tool_store_url = await invoke('save_update_source', { url: draft });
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
    fileOperations.event(payload);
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
  if (error) $('#decode-error').textContent = error;
  $('#decode-status').textContent = restored ? '已记住 · 待验证' : signedIn ? '已登录' : expired ? '授权已过期' : '未登录';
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

function bindStepper(id, key, fallback, max, hint, errorSelector = '#settings-error') {
  const input = $('#' + id);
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
      const message = errorSelector === '#settings-error' ? placeSettingsError(input) : $(errorSelector);
      message.textContent = '请输入 0 到 ' + max + ' 的整数。';
    } else if (next !== saved) {
      if (errorSelector !== '#settings-error') $(errorSelector).textContent = '';
      save({ [key]: next }, errorSelector, input);
    } else {
      render(saved);
    }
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
  $('#ticket-excluded-row').hidden = !['exclude_shifts', 'smart'].includes(config.ticket_mode);
  document.querySelector('label[for="ticket-gap"]').dataset.hint = config.ticket_mode === 'smart'
    ? '按已上班时长折算接待量；领先达到此门槛时提醒，0 关闭差值提醒'
    : '0 关闭接待差值提醒，1–100 设置提醒阈值';
  const exclusionKey = mode => mode === 'smart' ? 'ticket_smart_excluded_shifts' : 'ticket_excluded_shifts';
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
