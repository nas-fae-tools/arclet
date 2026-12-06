'use strict';
const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;
const { getCurrentWindow, LogicalSize } = window.__TAURI__.window;
const current = getCurrentWindow();
const $ = selector => document.querySelector(selector);
const request = (action, args = {}) => invoke('cloud_request', { action, args });
const input = $('#serial'), customer = $('#customer'), type = $('#type'), from = $('#from'), to = $('#to');
const picks = new Set();
let platform, rows = [], pending, sequence = 0, suggestions = [], busy = false;
let lastDevice = '', heightWrite = Promise.resolve(), handingOff = false;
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
    + (suggestions.length ? Math.min(180, suggestions.length * 30) : 0));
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
function platformState(state) {
  const signedIn = Boolean(platform?.username);
  platform = state;
  updatePath();
  $('#cloud-login-row').hidden = Boolean(state.username) || !input.value.trim();
  resize();
  if (state.auth_error && !state.username && pending) message(state.auth_error);
  if (!signedIn && state.username && pending) {
    const next = pending;
    pending = null;
    run(next.action, next.args);
  }
}
function selection() {
  const count = picks.size;
  $('#all').checked = rows.length > 0 && count === rows.length;
  $('#all').indeterminate = count > 0 && count < rows.length;
  $('#selection-summary').textContent = rows.length + ' 份 · 已选 ' + count;
  $('#download').disabled = busy || !count;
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
  $('#cloud-login-row').hidden = Boolean(platform?.username) || !serial;
  return { serial, from: from.value, to: to.value, type: type.value };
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
      rows = result;
      const present = new Set(rows.map(row => row.log.id));
      for (const key of picks) if (!present.has(key)) picks.delete(key);
      renderRows();
      if (!rows.length) message('该日期范围内没有日志。');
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
        defaults();
      }
    }
  } catch (error) {
    if (id !== sequence) return;
    if (String(error).startsWith('尚未登录日志平台')) {
      pending = { action, args };
      $('#cloud-login-row').hidden = false;
    }
    message(String(error));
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
function closeSuggestions() { $('#recent').hidden = true; suggestions = []; resize(); }
function showSuggestions() {
  const menu = $('#recent');
  suggestions = (platform?.recent || []).filter(serial => serial.toLowerCase().includes(input.value.toLowerCase())).map(serial => {
    const button = document.createElement('button');
    button.type = 'button';
    button.textContent = serial;
    button.onclick = () => { input.value = serial; closeSuggestions(); run('query', filters()); input.focus(); };
    return button;
  });
  menu.replaceChildren(...suggestions);
  menu.hidden = !suggestions.length;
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
input.addEventListener('paste', () => setTimeout(() => { closeSuggestions(); run('query', filters()); }, 0));
input.oninput = () => {
  ++sequence;
  pending = null;
  busy = false;
  $('#query-progress').hidden = true;
  filters();
  message();
  closeSuggestions();
};
input.onclick = showSuggestions;
input.onkeydown = event => {
  if (composing(event)) return;
  if (event.key === 'Enter') {
    event.preventDefault();
    if (!event.repeat) {
      closeSuggestions();
      run('latest', filters());
    }
  }
  if (event.key === 'ArrowDown') { event.preventDefault(); showSuggestions(); suggestions[0]?.focus(); }
  if (event.key === 'Escape') closeSuggestions();
};
$('#recent').onkeydown = event => {
  const index = suggestions.indexOf(document.activeElement);
  if (event.key === 'Escape') { closeSuggestions(); input.focus(); }
  if (event.key === 'ArrowDown' || event.key === 'ArrowUp') {
    event.preventDefault();
    suggestions[(index + (event.key === 'ArrowDown' ? 1 : -1) + suggestions.length) % suggestions.length]?.focus();
  }
};
document.addEventListener('pointerdown', event => { if (event.target !== input && !$('#recent').contains(event.target)) closeSuggestions(); });
for (const control of [from, to, type]) control.onchange = () => run('query', filters());
$('#all').onchange = () => {
  picks.clear();
  if ($('#all').checked) for (const row of rows) picks.add(row.log.id);
  renderRows();
};
$('#download').onclick = () => run('start', { ids: [...picks] });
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
  run('query', filters());
}
listen('cloud-opened', () => input.focus()).catch(message);
listen('cloud-closed', () => {
  ++sequence;
  pending = null;
  busy = false;
  customer.value = '';
  $('#query-progress').hidden = true;
  updatePath();
  closeSuggestions();
  message();
  selection();
}).catch(message);
listen('cloud-auth-closed', () => { if (!platform?.username) pending = null; }).catch(message);
listen('cloud-device', event => device(event.payload)).catch(message);
request('state').then(state => {
  platformState(state);
  defaults();
  if (state.serial) device(state.serial);
  input.focus();
}).catch(message);
