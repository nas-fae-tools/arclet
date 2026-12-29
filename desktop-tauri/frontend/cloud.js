'use strict';
const { invoke } = window.__TAURI__.core;
const { emitTo, listen } = window.__TAURI__.event;
const { getCurrentWindow } = window.__TAURI__.window;
const current = getCurrentWindow();
const $ = selector => document.querySelector(selector);
bindHints($('#cloud-hint'));
function request(action, args = {}) {
  return invoke('cloud_request', { action, args });
}
const input = $('#serial'), customer = $('#customer'), type = $('#type'), from = $('#from'), to = $('#to');
const picks = new Set();
let platform, rows = [], pending, sequence = 0, suggestions = [], busy = false;
let lastDevice = '', handingOff = false;
let clipboardRevision = 0, showingClipboard = false;
// 与日志查询/下载意图分开；完整链接始终只在 Rust 内存中，WebView 不接收链接。
let flashingIntent = null, flashingBusy = false, flashingLogin = false;
async function confirmFlashing(text, accept = '确认') {
  const dialog = $('#flashing-confirm');
  $('#flashing-confirm-text').textContent = text;
  $('#flashing-confirm-ok').textContent = accept;
  // 空态小窗也必须容得下覆盖/对账确认；关闭后交回原有内容高度计算。
  await request('window_layout', { height: Math.max(280, innerHeight) });
  lastLayout = '';
  return new Promise(resolve => {
    const done = value => { dialog.close(); resize(); resolve(value); };
    $('#flashing-confirm-ok').onclick = () => done(true);
    $('#flashing-cancel').onclick = () => done(false);
    dialog.oncancel = event => { event.preventDefault(); done(false); };
    dialog.showModal();
    $('#flashing-cancel').focus();
  });
}
function flashingControls() {
  const locked = flashingBusy || flashingLogin || handingOff;
  $('#clipboard-serial').disabled = locked || Boolean(flashingIntent);
  $('#clear-serial').disabled = locked;
  $('#refresh-query').disabled = locked || busy || Boolean(flashingIntent);
  input.readOnly = locked;
  customer.readOnly = locked;
  directoryButton.disabled = locked || !platform;
  for (const control of [from, to, type, $('#all'), ...presetButtons]) control.disabled = locked;
  if ($('#cloud-rows').inert !== locked) $('#cloud-rows').inert = locked;
  $('#close').disabled = flashingBusy;
  $('#generate-flashing').textContent = flashingBusy ? '正在生成…' : flashingIntent?.pendingSave ? '重试保存' : '生成刷机包链接';
  $('#generate-flashing').disabled = locked || handingOff || busy || !/^[A-Z0-9]{16}$/.test(input.value.trim().toUpperCase());
}
async function flashingResult(result) {
  if (result.saved) {
    flashingIntent = null;
    message(result.locate_error || '刷机包链接文档已保存并登记。');
  } else if (result.pending_save) {
    flashingIntent = { ...flashingIntent, id: result.id, pendingSave: true };
    message(result.error + ' 链接已保留，可调整目录或企微名称后点击「重试保存」。');
  } else if (result.candidate) {
    if (await confirmFlashing(`序列号：${result.serial}\n后台创建时间：${result.created}\n${result.warning}`, '确认保存候选')) {
      await flashingResult(await request('flashing_accept_candidate', { id: result.id, overwrite: true }));
    } else {
      await request('flashing_discard');
      flashingIntent = null;
      message('未保存对账候选，请人工核对平台；没有再次生成。');
    }
  }
}
async function generateFlashing() {
  if (flashingBusy || handingOff || busy || !/^[A-Z0-9]{16}$/.test(input.value.trim().toUpperCase())) return;
  flashingBusy = true;
  closeSuggestions();
  directoryMenu.close();
  flashingControls();
  try {
    const retry = Boolean(flashingIntent?.pendingSave);
    if (!flashingIntent || retry) {
      const fixed = retry ? { ...flashingIntent, root: platform.directory, customer: customer.value.trim() }
        : { serial: input.value.trim().toUpperCase(), root: platform.directory, customer: customer.value.trim() };
      const target = await request(retry ? 'flashing_retarget' : 'flashing_prepare', fixed);
      if (target.saved) { await flashingResult(target); return; }
      flashingIntent = { ...fixed, ...target, pendingSave: retry };
    }
    if (flashingIntent.overwrite && !await confirmFlashing(`同名 TXT 已存在：\n${flashingIntent.path}\n覆盖将更新这份文档。是否继续？`, '覆盖文档')) {
      if (!retry) { await request('flashing_discard'); flashingIntent = null; }
      return;
    }
    message(retry ? '正在重试保存，未再次生成链接…' : '正在查询白名单并生成刷机包链接，请等待…');
    await flashingResult(await request(retry ? 'flashing_save' : 'flashing_execute', { id: flashingIntent.id, overwrite: true }));
  } catch (error) {
    const reason = String(error);
    if (reason.startsWith('尚未登录日志平台') || reason.startsWith('日志平台授权已过期')) {
      flashingLogin = true;
      platform = { ...platform, username: null, expired: reason.startsWith('日志平台授权已过期') };
      renderCloudAccount();
      message('请登录日志平台，授权成功后继续本次固定设备和目录的生成；取消登录不会生成。');
    } else {
      message(reason);
      if (!flashingIntent?.pendingSave) {
        await request('flashing_discard').catch(() => {});
        flashingIntent = null;
      }
    }
  } finally {
    flashingBusy = false;
    selection();
  }
}
let layoutFrame = 0, layoutPending = false, layoutWriting = false, lastLayout = '';
let fullPath = '', savingDirectory = false;
let historyReady = false, historyLayout = Promise.resolve(), historyRevision = 0;
const graphemes = new Intl.Segmenter('zh', { granularity: 'grapheme' });
const measurement = document.createElement('canvas').getContext('2d');
let activeSuggestion = -1, queryResult, runningQuery, queuedEnter;
const recent = $('#recent'), recentToggle = $('#recent-toggle');
const directoryButton = $('#folder');
const directoryMenu = mountDirectoryMenu(directoryButton, $('#cloud-directory-menu'), {
  directories: () => ({ roots: platform.watch_dirs, active: platform.directory }),
  select: saveDirectory,
  alignStart: true,
});
function existingLink(id, path) {
  const link = document.createElement('button');
  link.type = 'button';
  link.className = 'action-link cloud-existing';
  link.dataset.hint = path;
  link.textContent = path;
  link.onclick = () => request('open_existing', { id }).catch(message);
  return link;
}
function message(text = '', existing = []) {
  const status = $('#cloud-message');
  status.replaceChildren(String(text), ...existing.map(row => existingLink(row.id, row.path)));
  status.hidden = !text;
  resize();
}
function resize() {
  layoutPending = true;
  if (layoutWriting || layoutFrame) return;
  layoutFrame = requestAnimationFrame(async () => {
    layoutFrame = 0;
    layoutWriting = true;
    try {
      while (layoutPending) {
        layoutPending = false;
        fitPath();
        const content = $('.cloud-content');
        const visible = [...content.children].filter(child => !child.hidden && child.tagName !== 'DIALOG');
        const count = visible.reduce((height, child) => height + (child.id === 'cloud-rows'
          ? Math.min(336, child.scrollHeight) : child.getBoundingClientRect().height), 0);
        const style = getComputedStyle(content);
        const padding = parseFloat(style.paddingTop) + parseFloat(style.paddingBottom);
        const gap = parseFloat(style.rowGap) * Math.max(0, visible.length - 1);
        const height = Math.max($('#flashing-confirm').open ? 280 : 0,
          Math.ceil($('.titlebar').offsetHeight + count + padding + gap));
        const key = JSON.stringify([height, innerWidth]);
        if (key !== lastLayout) {
          await request('window_layout', { height });
          lastLayout = key;
        }
      }
    } catch (error) {
      console.error(error);
    } finally {
      layoutWriting = false;
    }
  });
}
function fitPath() {
  const label = $('#download-path');
  if (!fullPath) return;
  measurement.font = getComputedStyle(label).font;
  const arrow = $('.cloud-directory-chevron');
  const width = $('.cloud-title-path').clientWidth - arrow.offsetWidth
    - parseFloat(getComputedStyle(arrow).marginInlineEnd) - parseFloat(getComputedStyle(directoryButton).columnGap);
  const fits = text => {
    if (measurement.measureText(text).width > width) return false;
    label.textContent = text;
    // 画布只预估字宽，缩放和字体回退时以按钮内的实际布局为准。
    return label.scrollWidth <= label.clientWidth;
  };
  if (fits(fullPath)) return;
  const parts = Array.from(graphemes.segment(fullPath), part => part.segment);
  const disk = /^[A-Za-z]:[\\/]/.test(fullPath) ? 3 : 1;
  const leaf = fullPath.split(/[\\/]/).filter(Boolean).at(-1) || '';
  const suffix = Array.from(graphemes.segment(leaf)).length;
  for (let kept = parts.length - 1; kept >= disk; kept--) {
    const tail = Math.min(kept - disk, Math.max(suffix, Math.floor(kept / 2)));
    const text = parts.slice(0, kept - tail).join('') + '…' + parts.slice(parts.length - tail).join('');
    if (fits(text)) return;
  }
  label.textContent = parts.slice(0, disk).join('') + '…';
}
const presetButtons = [...document.querySelectorAll('#date-presets button[data-range]')];
function shiftDate(text, offset) {
  const date = new Date(text + 'T00:00:00Z');
  date.setUTCDate(date.getUTCDate() + offset);
  return date.toISOString().slice(0, 10);
}
function presetRange(key) {
  if (!platform?.today) return null;
  if (key === 'today') return [platform.today, platform.today];
  if (key === 'yesterday') {
    const day = shiftDate(platform.today, -1);
    return [day, day];
  }
  const days = Number(key);
  if (!Number.isInteger(days) || days < 1 || days > 7) return null;
  return [shiftDate(platform.today, -(days - 1)), platform.today];
}
function syncDatePresets() {
  for (const button of presetButtons) {
    const range = presetRange(button.dataset.range);
    button.setAttribute('aria-pressed', String(Boolean(range && from.value === range[0] && to.value === range[1])));
  }
}
function defaults() {
  from.value = shiftDate(platform.today, -(platform.days - 1));
  to.value = platform.today;
  type.value = platform.type;
  syncDatePresets();
}
function updatePath() {
  const root = platform?.directory;
  const available = root && platform.watch_dirs.some(path => path.toLowerCase() === root.toLowerCase());
  const name = customer.value.trim();
  const path = available && name ? root.replace(/[\\/]+$/, '') + '\\' + name : root;
  fullPath = available ? path : '';
  const label = $('#download-path');
  label.textContent = fullPath || (root ? '下载目录不可用' : '未设置下载目录');
  directoryButton.dataset.hint = path || label.textContent;
  directoryButton.disabled = flashingBusy || flashingLogin || !platform;
  directoryButton.setAttribute('aria-label', '更改下载目录 · ' + (path || label.textContent));
  fitPath();
}
function syncDirectory(config) {
  if (!platform) return;
  const { cloud_download_dir: directory, watch_dirs: roots } = config;
  if (directory === platform.directory && JSON.stringify(roots) === JSON.stringify(platform.watch_dirs)) return;
  directoryMenu.close();
  platform = { ...platform, directory, watch_dirs: roots };
  updatePath();
}
async function saveDirectory(path) {
  if (savingDirectory) return;
  savingDirectory = true;
  try {
    const config = await invoke('core_request', { method: 'config', args: { config: { cloud_download_dir: path } } });
    syncDirectory(config);
  } catch (error) {
    message(error);
  } finally {
    savingDirectory = false;
  }
}
function renderCloudAccount() {
  if (!platform) return;
  $('#cloud-login-row').hidden = Boolean(platform.username);
  $('#cloud-account-status').textContent = platform.expired ? '登录已过期，' : '';
  $('#login').textContent = platform.expired ? '重新登录' : '登录日志平台';
}

function platformState(state) {
  const signedIn = Boolean(platform?.username);
  platform = state;
  updatePath();
  recentToggle.hidden = !state.recent?.length;
  if (recentToggle.hidden && !showingClipboard) closeSuggestions();
  renderCloudAccount();
  resize();
  if (!signedIn && state.username && flashingLogin) {
    flashingLogin = false;
    flashingControls();
    generateFlashing();
  }
  if (state.auth_error && !state.username) message(state.auth_error);
  if (!signedIn && state.username && pending) {
    const next = pending;
    pending = null;
    if (next.action === 'query' || next.action === 'latest') {
      if (next.action === 'latest' || next.downloadAfterLogin) {
        queryResult = null;
        downloadLatest(next.args);
      } else {
        queryLogs(next.args);
      }
    } else {
      run(next.action, next.args);
    }
  }
  selection();
}
function selection() {
  const count = picks.size;
  $('#all').checked = rows.length > 0 && count === rows.length;
  $('#all').indeterminate = count > 0 && count < rows.length;
  $('#selection-summary').textContent = rows.length + ' 份 · 已选 ' + count;
  $('#download').disabled = busy || flashingBusy || flashingLogin || Boolean(flashingIntent) || queryResult?.key !== queryKey(currentFilters()) || !count;
  flashingControls();
}
function renderRows() {
  const list = $('#cloud-rows');
  list.replaceChildren(...rows.map(({log, downloaded}) => {
    const row = document.createElement('div');
    row.className = 'cloud-log';
    row.setAttribute('role', 'listitem');
    const check = document.createElement('input');
    check.type = 'checkbox';
    check.checked = picks.has(log.id);
    check.setAttribute('aria-label', '选择 ' + log.name);
    check.onchange = () => { if (check.checked) picks.add(log.id); else picks.delete(log.id); selection(); };
    const text = document.createElement('span');
    text.className = 'cloud-log-text';
    const name = document.createElement('span');
    name.className = 'cloud-log-name';
    name.textContent = log.name;
    const meta = document.createElement('span');
    meta.className = 'cloud-log-meta';
    meta.textContent = [log.label, downloaded ? '已下载' : '', log.created].filter(Boolean).join(' · ');
    text.append(name, meta);
    // 用原生标签扩大勾选区域，目录按钮独立放在标签外。
    const choice = document.createElement('label');
    choice.className = 'cloud-log-choice';
    choice.dataset.hint = log.name;
    choice.append(check, text);
    row.append(choice);
    if (downloaded) {
      const link = existingLink(log.id, downloaded);
      link.textContent = '打开原保存目录';
      link.dataset.hint = '打开原保存目录 · ' + downloaded;
      link.setAttribute('aria-label', '打开原保存目录 ' + downloaded);
      row.append(link);
    }
    return row;
  }));
  list.hidden = $('#cloud-selection-controls').hidden = !rows.length;
  selection();
  resize();
}
function currentFilters() {
  return { serial: input.value.trim(), from: from.value, to: to.value, type: type.value };
}
function filters() {
  const args = currentFilters();
  const { serial } = args;
  if (lastDevice !== serial.toLowerCase()) {
    picks.clear();
    rows = [];
    lastDevice = serial.toLowerCase();
    renderRows();
  }
  $('#filters').hidden = !serial;
  $('#date-presets').hidden = !serial;
  $('#refresh-query').hidden = !serial;
  $('#clear-serial').hidden = !input.value;
  syncDatePresets();
  renderCloudAccount();
  return args;
}
function queryKey(args) {
  return JSON.stringify([args.serial.toLowerCase(), args.from, args.to, args.type]);
}

function queryLogs(args) {
  if (!args.serial || handingOff || flashingBusy || flashingLogin || flashingIntent) return;
  const key = queryKey(args);
  if (runningQuery?.key === key) return runningQuery.promise;
  if (queryResult?.key !== key) {
    if (queryResult || runningQuery) {
      rows = [];
      picks.clear();
      renderRows();
    }
  }
  queryResult = null;
  const promise = run('query', args);
  runningQuery = { key, promise };
  promise.finally(() => { if (runningQuery?.promise === promise) runningQuery = null; });
  return promise;
}

async function downloadLatest(args = filters()) {
  if (!args.serial || handingOff || flashingBusy || flashingLogin || flashingIntent || queuedEnter) return;
  const key = queryKey(args);
  const intent = { key };
  queuedEnter = intent;
  try {
    let result = queryResult?.key === key ? queryResult : null;
    if (!result) {
      const promise = runningQuery?.key === key ? runningQuery.promise : queryLogs(args);
      result = await promise;
    }
    if (!result || queuedEnter !== intent || queryKey(filters()) !== key || picks.size) return;
    if (!result.rows.length) return message('下载失败：当前条件下没有日志。');
    if (args.type === 'client' || args.type === 'player') {
      // 查询按上传时间倒序返回。只采用当前类型，提交时仍由核心核对查询批次和日志编号。
      const latest = result.rows.find(row => row.log.kind === args.type);
      if (!latest) return message('当前条件下没有所选类型的日志。');
      return await run('start', { ids: [latest.log.id], epoch: result.epoch });
    }
    if (!result.rows.some(row => row.firmware)) return message('当前条件下没有可下载的固件日志。');
    await run('latest', { ...args, epoch: result.epoch });
  } finally {
    if (queuedEnter === intent) queuedEnter = null;
  }
}

async function run(action, args) {
  if (handingOff || flashingBusy || flashingLogin || flashingIntent || !args.serial && action !== 'start') return;
  const download = action !== 'query';
  if (download) {
    args = { ...args, customer: args.customer ?? customer.value.trim() };
    handingOff = true;
    input.readOnly = customer.readOnly = true;
    for (const control of [from, to, type]) control.disabled = true;
  }
  const id = ++sequence;
  pending = null;
  busy = true;
  $('#query-progress').hidden = action === 'start';
  selection();
  message();
  try {
    const result = await request(action, download ? args : { ...args, revision: id });
    if (id !== sequence || !download && queryKey(args) !== queryKey(currentFilters())) return;
    if (action === 'query') {
      rows = result.rows;
      queryResult = { key: queryKey(args), epoch: result.epoch, rows };
      const present = new Set(rows.map(row => row.log.id));
      for (const key of picks) if (!present.has(key)) picks.delete(key);
      renderRows();
      if (!rows.length) {
        message(platform?.today && args.to < platform.today
          ? `当前日期范围（${args.from} 至 ${args.to}）未包含今天，当前条件下没有日志。`
          : '当前条件下没有日志。');
      }
      return queryResult;
    } else {
      if (result.queued) {
        customer.value = '';
        updatePath();
        picks.clear();
      }
      if (result.existing.length) {
        const paths = new Map(result.existing.map(row => [row.id, row.path]));
        for (const id of paths.keys()) picks.delete(id);
        rows = rows.map(row => ({ ...row, downloaded: paths.get(row.log.id) || row.downloaded }));
        renderRows();
        message(result.queued ? '新日志已开始下载，已下载的日志可打开原保存目录。' :
          '日志已下载，可打开原保存目录。');
      } else {
        input.value = '';
        filters();
        queryResult = null;
        defaults();
      }
    }
  } catch (error) {
    if (id !== sequence) return;
    const reason = String(error);
    if (reason.startsWith('尚未登录日志平台') || reason.startsWith('日志平台授权已过期')) {
      pending = { action, args, downloadAfterLogin: action === 'query' && queuedEnter?.key === queryKey(args) };
      platform = { ...platform, username: null, expired: platform?.expired || reason.startsWith('日志平台授权已过期') };
      renderCloudAccount();
      resize();
    } else {
      message(reason);
    }
  } finally {
    if (download) {
      handingOff = false;
      input.readOnly = customer.readOnly = false;
      for (const control of [from, to, type]) control.disabled = false;
    }
    if (id === sequence || download && !runningQuery) {
      busy = false;
      $('#query-progress').hidden = true;
      selection();
    }
  }
}
function syncHistoryPopup(restoreFocus = false) {
  if (!historyReady) {
    if (!recent.hidden) request('history_prepare').catch(error => {
      closeSuggestions();
      message(error);
    });
    return;
  }
  const revision = ++historyRevision;
  historyLayout = historyLayout.then(async () => {
    if (revision !== historyRevision) return;
    const visible = !recent.hidden;
    if (!visible) {
      await request('history_layout', { visible: false, restore_focus: restoreFocus });
      if (restoreFocus && revision === historyRevision) input.focus();
      return;
    }
    const bounds = input.getBoundingClientRect();
    const anchor = [bounds.left, bounds.top, bounds.width, bounds.height]
      .map(value => Math.round(value * devicePixelRatio));
    await emitTo('cloud-history', 'cloud-history-items', {
      items: suggestions.map(option => option.textContent), active: activeSuggestion, revision
    });
    if (revision === historyRevision) await request('history_layout', { visible, anchor, rows: suggestions.length || 1 });
  }).catch(message);
}

function closeSuggestions(restoreFocus = false) {
  if (recent.hidden) return;
  showingClipboard = false;
  recent.hidden = true;
  recentToggle.setAttribute('aria-expanded', 'false');
  input.setAttribute('aria-expanded', 'false');
  input.removeAttribute('aria-activedescendant');
  activeSuggestion = -1;
  suggestions = [];
  syncHistoryPopup(restoreFocus === true);
}

function highlightSuggestion(index) {
  activeSuggestion = index;
  for (const [position, option] of suggestions.entries()) {
    option.setAttribute('aria-selected', String(position === index));
  }
  const active = suggestions[index];
  if (active) {
    input.setAttribute('aria-activedescendant', active.id);
    // 可访问性列表跟随输入焦点，滚动由独立弹窗负责。
  } else {
    input.removeAttribute('aria-activedescendant');
  }
  syncHistoryPopup();
}

function showSuggestions(filter = '', candidates = null) {
  if ((!candidates && recentToggle.hidden) || handingOff || flashingBusy || flashingLogin || flashingIntent) return;
  showingClipboard = Boolean(candidates);
  const needle = filter.trim().toLowerCase();
  const items = candidates ?? platform.recent.filter(serial => serial.toLowerCase().includes(needle));
  suggestions = items.map((serial, index) => {
    const option = document.createElement('div');
    option.id = 'recent-option-' + index;
    option.setAttribute('role', 'option');
    option.textContent = option.title = serial;
    option.onpointerdown = event => event.preventDefault();
    option.onclick = () => {
      if (candidates) return selectClipboardSerial(serial);
      input.value = serial;
      queuedEnter = null;
      closeSuggestions(true);
      input.focus();
      queryLogs(filters());
    };
    return option;
  });
  const empty = document.createElement('div');
  empty.className = 'cloud-recent-empty';
  empty.textContent = '没有匹配的历史序列号';
  recent.replaceChildren(...(suggestions.length ? suggestions : [empty]));
  recent.hidden = false;
  recentToggle.setAttribute('aria-expanded', 'true');
  input.setAttribute('aria-expanded', 'true');
  highlightSuggestion(-1);
}
$('#cloud-form').onsubmit = event => event.preventDefault();
customer.oninput = () => {
  if (pending?.action !== 'query') pending = null;
  updatePath();
};
const composing = event => event.isComposing || event.keyCode === 229;
customer.onkeydown = event => {
  if (event.key !== 'Enter' || composing(event)) return;
  event.preventDefault();
  input.focus();
};
input.addEventListener('paste', () => {
  if (recent.hidden) setTimeout(() => queryLogs(filters()), 0);
});
async function serialChanged(clear = false) {
  if (flashingBusy || flashingLogin) return;
  ++clipboardRevision;
  if (showingClipboard) closeSuggestions();
  if (flashingIntent?.pendingSave) {
    const changed = input.value;
    input.value = flashingIntent.serial;
    if (!await confirmFlashing('切换序列号会放弃本次尚未保存的刷机链接，后台白名单不会撤销。是否放弃？', '放弃并切换')) { selection(); return; }
    try { await request('flashing_discard'); } catch (error) { message(error); return; }
    flashingIntent = null;
    input.value = changed;
  }
  if (clear) {
    customer.value = '';
    updatePath();
  }
  const hadQuery = runningQuery || queryResult;
  ++sequence;
  if (hadQuery) request('cancel_query', { revision: sequence }).catch(() => {});
  pending = null;
  runningQuery = null;
  busy = false;
  $('#query-progress').hidden = true;
  queryResult = null;
  queuedEnter = null;
  filters();
  selection();
  message();
}
input.oninput = async event => {
  await serialChanged();
  if (!recent.hidden && !composing(event)) showSuggestions(input.value);
};
input.addEventListener('compositionend', () => { if (!recent.hidden) showSuggestions(input.value); });
$('#clear-serial').onclick = () => {
  closeSuggestions();
  input.value = '';
  input.focus();
  serialChanged(true);
};
$('#clipboard-serial').onclick = () => readClipboard(false);
$('#refresh-query').onclick = async () => {
  closeSuggestions();
  const result = await queryLogs(filters());
  if (result && result === queryResult) $('#cloud-rows').scrollTop = 0;
};
recentToggle.onpointerdown = event => event.preventDefault();
recentToggle.onclick = () => {
  if (recent.hidden) showSuggestions(); else closeSuggestions();
  input.focus();
};
input.onkeydown = event => {
  if (composing(event)) return;
  if (event.key === 'Enter') {
    event.preventDefault();
    if (!event.repeat) {
      if (!recent.hidden && suggestions[activeSuggestion]) {
        suggestions[activeSuggestion].click();
      } else if (showingClipboard) {
        highlightSuggestion(0);
      } else if (picks.size) {
        closeSuggestions();
        $('#download').click();
      } else {
        closeSuggestions();
        downloadLatest();
      }
    }
  }
  if (event.key === 'ArrowDown' || event.key === 'ArrowUp' && !recent.hidden) {
    event.preventDefault();
    if (recent.hidden) showSuggestions();
    if (suggestions.length) {
      const direction = event.key === 'ArrowDown' ? 1 : -1;
      const next = activeSuggestion < 0 ? (direction > 0 ? 0 : suggestions.length - 1)
        : (activeSuggestion + direction + suggestions.length) % suggestions.length;
      highlightSuggestion(next);
    }
  }
  if (event.key === 'Escape' || event.key === 'Tab') closeSuggestions();
};
document.addEventListener('pointerdown', event => {
  if (!event.target.closest('.serial-field, #recent')) closeSuggestions();
});
current.listen('tauri://blur', () => {
  directoryMenu.close();
  // 点击原生下拉时 WebView 可短暂失焦，只有切到其他窗口才收起。
  if (!recent.hidden) {
    const revision = historyRevision;
    request('history_foreground').then(foreground => {
      if (!foreground && revision === historyRevision) closeSuggestions();
    }).catch(message);
  }
}).catch(message);
for (const control of [from, to, type]) control.onchange = () => {
  queuedEnter = null;
  syncDatePresets();
  queryLogs(filters());
};
for (const button of presetButtons) button.onclick = () => {
  const range = presetRange(button.dataset.range);
  if (!range || flashingBusy || flashingLogin || handingOff) return;
  [from.value, to.value] = range;
  queuedEnter = null;
  syncDatePresets();
  queryLogs(filters());
};
$('#all').onchange = () => {
  picks.clear();
  if ($('#all').checked) for (const row of rows) picks.add(row.log.id);
  for (const check of $('#cloud-rows').querySelectorAll('input[type=checkbox]')) check.checked = $('#all').checked;
  selection();
};
$('#download').onclick = () => {
  if (!busy && queryResult?.key === queryKey(currentFilters())) run('start', { ids: [...picks], epoch: queryResult.epoch });
};
$('#generate-flashing').onclick = generateFlashing;
$('#login').onclick = () => request('login').catch(message);
listen('cloud-history-ready', () => {
  historyReady = true;
  if (!recent.hidden) syncHistoryPopup();
}).catch(message);
listen('cloud-history-choice', ({ payload }) => {
  if (!recent.hidden && payload.revision === historyRevision) {
    suggestions.find(option => option.textContent === payload.serial)?.click();
  }
}).catch(message);
$('#close').onclick = () => current.close();
listen('cloud-state', event => platformState(event.payload)).catch(message);
listen('cloud-progress', ({payload}) => {
  const row = platform?.transfers?.find(row => row.log.id === payload.id);
  if (row?.stage === payload.stage) Object.assign(row, {received: payload.received, total: payload.total});
}).catch(message);
listen('cloud-flashing-blocked', event => message(event.payload)).catch(message);
listen('cloud-flashing-discarded', () => { flashingIntent = null; flashingLogin = false; selection(); }).catch(message);
function syncConfig(config) {
  if (!platform) return;
  const next = { ...platform };
  let changed = false;
  if (typeof config.cloud_query_days === 'number' && config.cloud_query_days !== platform.days) {
    next.days = config.cloud_query_days;
    changed = true;
  }
  if (typeof config.cloud_list_type === 'string' && config.cloud_list_type !== platform.type) {
    next.type = config.cloud_list_type;
    changed = true;
  }
  if (changed) platform = next;
  syncDirectory(config);
}
listen('core-event', ({ payload }) => {
  if (payload.event === 'config') syncConfig(payload.data);
}).catch(message);
function selectClipboardSerial(serial) {
  closeSuggestions(true);
  input.focus();
  const key = queryKey({ ...currentFilters(), serial });
  if (queryResult?.key === key || runningQuery?.key === key) return;
  device(serial, false);
}
async function readClipboard(automatic) {
  const blocked = () => !platform || handingOff || flashingBusy || flashingLogin || flashingIntent
    || (automatic && (picks.size || queuedEnter || pending));
  if (blocked()) return;
  closeSuggestions();
  const revision = ++clipboardRevision;
  const start = sequence;
  try {
    const candidates = await request('clipboard_serials', { automatic });
    // 剪贴板可能由其他程序延迟提供，期间的输入、清空、切换和关闭优先。
    if (revision !== clipboardRevision || start !== sequence || blocked()) return;
    if (candidates.length === 1) return selectClipboardSerial(candidates[0]);
    if (candidates.length > 1) {
      input.focus();
      showSuggestions('', candidates);
    } else if (!automatic) message('剪贴板中未识别到 16 位序列号，请重新复制。');
  } catch (error) {
    if (!automatic && revision === clipboardRevision && start === sequence) message(error);
  }
}
function device(serial, reset = true) {
  ++clipboardRevision;
  if (input.value.trim().toLowerCase() !== serial.toLowerCase()) {
    customer.value = '';
    updatePath();
  }
  input.value = serial;
  if (reset) defaults();
  closeSuggestions();
  queuedEnter = null;
  queryLogs(filters());
}
// 输入时筛选区可能改变小窗高度，历史下拉继续贴着序列号框。
function repositionHistory() {
  if (!recent.hidden) syncHistoryPopup();
}
window.addEventListener('resize', () => { repositionHistory(); resize(); });
new MutationObserver(resize).observe(document.body, { attributes: true, attributeFilter: ['data-palette', 'style'] });
current.listen('tauri://move', repositionHistory).catch(message);
window.addEventListener('theme-artwork', resize);
listen('cloud-opened', event => {
  lastLayout = '';
  closeSuggestions();
  directoryMenu.close();
  // 每次从隐藏态重开都回到最新默认日期与类型；窗口已可见时保留当前筛选。
  if (platform && event?.payload?.reset !== false && !handingOff && !flashingBusy && !flashingLogin && !flashingIntent) {
    defaults();
    readClipboard(true);
  }
  input.focus();
  resize();
}).catch(message);
listen('cloud-closed', () => {
  flashingIntent = null;
  flashingLogin = false;
  ++sequence;
  runningQuery = null;
  pending = null;
  queuedEnter = null;
  queryResult = null;
  rows = [];
  picks.clear();
  renderRows();
  busy = false;
  customer.value = '';
  $('#query-progress').hidden = true;
  updatePath();
  closeSuggestions();
  directoryMenu.close();
  message();
  selection();
}).catch(message);
listen('cloud-auth-closed', () => {
  if (!platform?.username) {
    flashingLogin = false;
    if (flashingIntent && !flashingIntent.pendingSave) { request('flashing_discard').catch(message); flashingIntent = null; }
    selection();
    if (!platform?.auth_error) message('已取消登录，可点击「登录」重试；未生成刷机包链接。');
  }
}).catch(message);
listen('cloud-device', event => device(event.payload)).catch(message);
request('state').then(state => {
  platformState(state);
  defaults();
  if (state.serial) device(state.serial);
  else if (!clipboardRevision && !sequence) readClipboard(true);
  input.focus();
}).catch(message);
