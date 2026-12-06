'use strict';
const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;
const { getCurrentWindow, LogicalSize } = window.__TAURI__.window;
const current = getCurrentWindow();
const $ = selector => document.querySelector(selector);
function request(action, args = {}) {
  return invoke('cloud_request', { action, args });
}
const input = $('#serial'), customer = $('#customer'), type = $('#type'), from = $('#from'), to = $('#to');
const picks = new Set();
let platform, rows = [], pending, sequence = 0, suggestions = [], busy = false;
let lastDevice = '', heightWrite = Promise.resolve(), handingOff = false;
let activeSuggestion = -1, queryResult, runningQuery, queuedEnter;
const recent = $('#recent'), recentToggle = $('#recent-toggle');
function existingLink(id, path) {
  const link = document.createElement('button');
  link.type = 'button';
  link.className = 'cloud-existing';
  link.title = path;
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
  const height = Math.min(548, 120
    + ($('#filters').hidden ? 0 : 38)
    + ($('#cloud-login-row').hidden ? 0 : 36)
    + ($('#cloud-message').hidden ? 0 : Math.min(100, $('#cloud-message').scrollHeight) + 8)
    + (rows.length ? 48 + Math.min(rows.length, 6) * 44 : 0)
    + (recent.hidden ? 0 : recent.offsetHeight + 8));
  heightWrite = heightWrite.then(async () => {
    const size = await current.innerSize();
    const scale = await current.scaleFactor();
    if (Math.abs(size.height / scale - height) > 1) {
      await current.setSize(new LogicalSize(size.width / scale, height));
    }
  }).catch(() => {});
}
function defaults() {
  const date = new Date(platform.today + 'T00:00:00Z');
  date.setUTCDate(date.getUTCDate() - platform.days + 1);
  from.value = date.toISOString().slice(0, 10);
  to.value = platform.today;
  type.value = platform.type;
}
function updatePath() {
  const root = platform?.directory;
  const available = root && platform.watch_dirs.some(path => path.toLowerCase() === root.toLowerCase());
  const name = customer.value.trim();
  const path = available && name ? root.replace(/[\\/]+$/, '') + '\\' + name : root;
  const label = $('#download-path');
  if (available) {
    const split = path.lastIndexOf('\\');
    const prefix = document.createElement('span');
    const leaf = document.createElement('span');
    prefix.textContent = path.slice(0, split + 1);
    leaf.textContent = path.slice(split + 1);
    leaf.className = 'path-leaf';
    label.replaceChildren(prefix, leaf);
  } else {
    label.textContent = root ? '下载目录不可用' : '设置下载位置';
  }
  $('#folder').title = path || '设置下载位置';
  $('#folder').setAttribute('aria-label', available ? '打开下载目录 ' + path : '设置下载位置');
  return available;
}
function renderCloudAccount() {
  if (!platform) return;
  $('#cloud-login-row').hidden = Boolean(platform.username);
  $('#cloud-account-status').textContent = platform.expired ? '授权已过期' : '未登录';
}

function platformState(state) {
  const signedIn = Boolean(platform?.username);
  platform = state;
  updatePath();
  recentToggle.hidden = !state.recent?.length;
  if (recentToggle.hidden) closeSuggestions();
  renderCloudAccount();
  resize();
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
}
function selection() {
  const count = picks.size;
  $('#all').checked = rows.length > 0 && count === rows.length;
  $('#all').indeterminate = count > 0 && count < rows.length;
  $('#selection-summary').textContent = rows.length + ' 份 · 已选 ' + count;
  $('#download').disabled = busy || !queryResult || !count;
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
    name.textContent = name.title = log.name;
    const meta = document.createElement('span');
    meta.className = 'cloud-log-meta';
    meta.textContent = [log.label, log.created].filter(Boolean).join(' · ');
    text.append(name, meta);
    row.append(check, text);
    if (downloaded) {
      const link = existingLink(log.id, downloaded);
      link.textContent = '已下载';
      link.setAttribute('aria-label', '打开原保存目录 ' + downloaded);
      row.append(link);
    }
    return row;
  }));
  list.hidden = $('#cloud-selection').hidden = !rows.length;
  selection();
  resize();
}
function filters() {
  const serial = input.value.trim();
  if (lastDevice !== serial.toLowerCase()) {
    picks.clear();
    rows = [];
    lastDevice = serial.toLowerCase();
    renderRows();
  }
  $('#filters').hidden = !serial;
  renderCloudAccount();
  return { serial, from: from.value, to: to.value, type: type.value };
}
function queryKey(args) {
  return JSON.stringify([args.serial.toLowerCase(), args.from, args.to, args.type]);
}

function queryLogs(args) {
  queryResult = null;
  const key = queryKey(args);
  const promise = run('query', args);
  runningQuery = { key, promise };
  promise.finally(() => { if (runningQuery?.promise === promise) runningQuery = null; });
  return promise;
}

async function downloadLatest(args = filters()) {
  if (!args.serial || handingOff || queuedEnter) return;
  const key = queryKey(args);
  const intent = { key };
  queuedEnter = intent;
  try {
    let result = queryResult?.key === key ? queryResult : null;
    if (!result) {
      const promise = runningQuery?.key === key ? runningQuery.promise : queryLogs(args);
      result = await promise;
    }
    if (!result || queuedEnter !== intent || queryKey(filters()) !== key) return;
    if (!result.rows.length) return message('下载失败：当前条件下没有日志。');
    if (!result.rows.some(row => row.firmware)) return message('当前条件下没有可下载的固件日志。');
    await run('latest', { ...args, epoch: result.epoch });
  } finally {
    if (queuedEnter === intent) queuedEnter = null;
  }
}

async function run(action, args) {
  if (handingOff || !args.serial && action !== 'start') return;
  const download = action !== 'query';
  if (download) {
    args = { ...args, customer: args.customer ?? customer.value.trim() };
    handingOff = true;
    input.readOnly = customer.readOnly = true;
  }
  const id = ++sequence;
  pending = null;
  busy = true;
  $('#query-progress').hidden = action === 'start';
  selection();
  message();
  try {
    const result = await request(action, args);
    if (id !== sequence) return;
    if (action === 'query') {
      rows = result.rows;
      queryResult = { key: queryKey(args), epoch: result.epoch, rows };
      const present = new Set(rows.map(row => row.log.id));
      for (const key of picks) if (!present.has(key)) picks.delete(key);
      renderRows();
      if (!rows.length) message('当前条件下没有日志。');
      return queryResult;
    } else {
      if (result.queued) {
        customer.value = '';
        updatePath();
        picks.clear();
      }
      if (result.existing.length) {
        const paths = new Map(result.existing.map(row => [row.id, row.path]));
        rows = rows.map(row => ({ ...row, downloaded: paths.get(row.log.id) || row.downloaded }));
        renderRows();
        message((result.queued ? '已提交 ' + result.queued + ' 份 · ' : '') +
          result.existing.length + ' 份已下载', result.existing);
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
    }
    if (id === sequence) {
      busy = false;
      $('#query-progress').hidden = true;
      selection();
    }
  }
}
function closeSuggestions() {
  if (recent.hidden) return;
  recent.hidden = true;
  recentToggle.setAttribute('aria-expanded', 'false');
  input.setAttribute('aria-expanded', 'false');
  input.removeAttribute('aria-activedescendant');
  activeSuggestion = -1;
  suggestions = [];
  resize();
}

function highlightSuggestion(index) {
  activeSuggestion = index;
  for (const [position, option] of suggestions.entries()) {
    option.setAttribute('aria-selected', String(position === index));
  }
  const active = suggestions[index];
  if (active) {
    input.setAttribute('aria-activedescendant', active.id);
    active.scrollIntoView({ block: 'nearest' });
  } else {
    input.removeAttribute('aria-activedescendant');
  }
}

function showSuggestions() {
  if (recentToggle.hidden || handingOff) return;
  const needle = input.value.trim().toLowerCase();
  suggestions = platform.recent.filter(serial => serial.toLowerCase().includes(needle)).map((serial, index) => {
    const option = document.createElement('div');
    option.id = 'recent-option-' + index;
    option.setAttribute('role', 'option');
    option.textContent = option.title = serial;
    option.onpointerdown = event => event.preventDefault();
    option.onclick = () => {
      input.value = serial;
      queuedEnter = null;
      closeSuggestions();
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
  resize();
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
input.addEventListener('paste', () => setTimeout(() => { closeSuggestions(); queryLogs(filters()); }, 0));
input.oninput = event => {
  ++sequence;
  pending = null;
  busy = false;
  $('#query-progress').hidden = true;
  queryResult = null;
  queuedEnter = null;
  filters();
  message();
  if (!recent.hidden && !composing(event)) showSuggestions();
};
input.addEventListener('compositionend', () => { if (!recent.hidden) showSuggestions(); });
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
window.addEventListener('blur', closeSuggestions);
for (const control of [from, to, type]) control.onchange = () => {
  queuedEnter = null;
  queryLogs(filters());
};
$('#all').onchange = () => {
  picks.clear();
  if ($('#all').checked) for (const row of rows) picks.add(row.log.id);
  renderRows();
};
$('#download').onclick = () => {
  if (queryResult) run('start', { ids: [...picks], epoch: queryResult.epoch });
};
$('#login').onclick = () => request('login').catch(message);
const settings = () => invoke('open_auxiliary', { label: 'settings', section: 'cloud' }).catch(message);
$('#settings').onclick = settings;
$('#folder').onclick = () => updatePath() ? request('open_directory', { customer: customer.value.trim() }).catch(message) : settings();
$('#close').onclick = () => current.close();
listen('cloud-state', event => platformState(event.payload)).catch(message);
function device(serial) {
  if (input.value.trim().toLowerCase() !== serial.toLowerCase()) {
    customer.value = '';
    updatePath();
  }
  input.value = serial;
  defaults();
  closeSuggestions();
  queuedEnter = null;
  queryLogs(filters());
}
listen('cloud-opened', () => { closeSuggestions(); input.focus(); }).catch(message);
listen('cloud-closed', () => {
  ++sequence;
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
  message();
  selection();
}).catch(message);
listen('cloud-auth-closed', () => { if (!platform?.username && !platform?.auth_error) message('已取消登录，可点击「登录」重试。'); }).catch(message);
listen('cloud-device', event => device(event.payload)).catch(message);
request('state').then(state => {
  platformState(state);
  defaults();
  if (state.serial) device(state.serial);
  input.focus();
}).catch(message);
