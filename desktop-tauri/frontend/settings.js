'use strict';
const { invoke } = window.__TAURI__.core;
const $ = selector => document.querySelector(selector);
const request = (method, args = {}) => invoke('core_request', { method, args });
let config = { watch_dirs: [] }, monitor = { folders: [] }, scanRoot = '', scanSequence = 0, saving = false;
const selected = new Set();
$('#close').onclick = () => window.__TAURI__.window.getCurrentWindow().close();
$('#view-logs').onclick = () => invoke('open_auxiliary', { label: 'logs' }).catch(error => { $('#notice').textContent = error; });
function showTab(name) {
  if (!['general', 'folders', 'about'].includes(name)) return;
  document.querySelectorAll('main section').forEach(section => { section.hidden = section.id !== name; });
  document.querySelectorAll('[data-tab]').forEach(tab => { if (tab.dataset.tab === name) tab.setAttribute('aria-current', 'page'); else tab.removeAttribute('aria-current'); });
}
document.querySelectorAll('[data-tab]').forEach(button => { button.onclick = () => showTab(button.dataset.tab); });
showTab(new URL(location.href).searchParams.get('tab') || 'about');
async function save(patch) {
  if (saving) return;
  saving = true; render();
  try { config = await request('config', { config: patch }); $('#notice').textContent = '设置已保存。'; }
  catch (error) { $('#notice').textContent = error; }
  finally { saving = false; render(); }
}
$('#open-mode').onchange = () => save({ open_mode: $('#open-mode').value });
$('#monitor-enabled').onchange = () => save({ monitor_enabled: $('#monitor-enabled').checked });
$('#add-folder').onclick = async () => {
  try {
    const paths = await invoke('select_inputs', { kind: 'folder' });
    if (paths.length) await save({ watch_dirs: [...config.watch_dirs, ...paths] });
  } catch (error) { $('#notice').textContent = error; }
};
function render() {
  $('#open-mode').value = config.open_mode;
  $('#monitor-enabled').checked = config.monitor_enabled;
  $('#open-mode').disabled = $('#monitor-enabled').disabled = $('#add-folder').disabled = saving;
  const list = $('#watch-folders'); list.replaceChildren();
  if (!config.watch_dirs.length) { const empty = document.createElement('p'); empty.className = 'settings-description'; empty.textContent = '尚未设置监控文件夹。'; list.append(empty); }
  for (const path of config.watch_dirs) {
    const row = document.createElement('div'); row.className = 'watch-folder'; row.setAttribute('role', 'listitem');
    const text = document.createElement('div'); text.className = 'watch-folder-text';
    const name = document.createElement('div'); name.className = 'watch-folder-name'; name.textContent = path; name.title = path;
    const status = monitor.folders.find(folder => folder.path.toLowerCase() === path.toLowerCase());
    const state = document.createElement('div'); state.className = 'watch-folder-state';
    state.textContent = status?.error || (!monitor.enabled ? '自动监控已暂停' : status?.state === 'ready' ? status.mode === 'polling' ? '已就绪 · 兼容轮询' : '已就绪 · 原生监听' : '正在初始化');
    state.title = state.textContent; text.append(name, state); row.append(text);
    const scan = document.createElement('button'); scan.className = 'icon-button'; scan.title = '扫描已有日志包…'; scan.setAttribute('aria-label', `扫描 ${path} 中的已有日志包`); scan.innerHTML = '<svg><use href="assets/symbols.svg#icon-analyze"/></svg>'; scan.disabled = saving; scan.onclick = () => scanCandidates(path); row.append(scan);
    const remove = document.createElement('button'); remove.className = 'icon-button'; remove.title = '移除监控目录（保留文件）'; remove.setAttribute('aria-label', `移除监控目录 ${path}，保留文件`); remove.innerHTML = '<svg><use href="assets/symbols.svg#icon-close"/></svg>'; remove.disabled = saving; remove.onclick = () => save({ watch_dirs: config.watch_dirs.filter(p => p !== path) }); row.append(remove); list.append(row);
  }
  if (scanRoot && !config.watch_dirs.includes(scanRoot)) { cancelScan(); $('#notice').textContent = '该监控目录已移除，候选清单已关闭。'; }
}
function updateSelection() { $('#scan-submit').textContent = `分析所选（${selected.size}）`; $('#scan-submit').disabled = !selected.size; }
function cancelScan() { ++scanSequence; scanRoot = ''; selected.clear(); $('#scan-dialog').close(); }
$('#cancel-scan').onclick = $('#scan-cancel').onclick = cancelScan;
$('#scan-dialog').addEventListener('cancel', () => { ++scanSequence; scanRoot = ''; selected.clear(); });
async function scanCandidates(root) {
  const sequence = ++scanSequence; scanRoot = root; selected.clear();
  $('#candidate-list').replaceChildren(); $('#scan-description').textContent = '正在扫描…';
  $('#scan-all').disabled = $('#scan-none').disabled = true; updateSelection(); $('#scan-dialog').showModal();
  try {
    const result = await request('scan_candidates', { root });
    if (sequence !== scanSequence || !config.watch_dirs.includes(root)) return;
    $('#scan-description').textContent = `${result.candidates.length} 个可选 · 已跳过 ${result.skipped} 个`;
    const fragment = document.createDocumentFragment();
    for (const file of result.candidates) {
      const label = document.createElement('label'); label.className = 'candidate'; label.title = file.path; label.setAttribute('role', 'listitem');
      const check = document.createElement('input'); check.type = 'checkbox'; check.dataset.path = file.path; check.setAttribute('aria-label', `选择 ${file.path}`);
      check.onchange = () => { check.checked ? selected.add(file.path) : selected.delete(file.path); updateSelection(); };
      const text = document.createElement('div'); const name = document.createElement('div'); name.className = 'candidate-name'; name.textContent = file.path.split(/[\\/]/).pop();
      const meta = document.createElement('small'); meta.textContent = `${new Date(file.mtime_ns / 1e6).toLocaleString('zh-CN')} · ${(file.size / 1024).toFixed(1)} KB`;
      text.append(name, meta); label.append(check, text); fragment.append(label);
    }
    $('#candidate-list').replaceChildren(fragment); $('#scan-all').disabled = $('#scan-none').disabled = !result.candidates.length;
  } catch (error) { if (sequence === scanSequence) $('#scan-description').textContent = error; }
}
$('#scan-all').onclick = () => { $('#candidate-list').querySelectorAll('input').forEach(check => { check.checked = true; selected.add(check.dataset.path); }); updateSelection(); };
$('#scan-none').onclick = () => { $('#candidate-list').querySelectorAll('input').forEach(check => { check.checked = false; }); selected.clear(); updateSelection(); };
$('#scan-submit').onclick = async () => {
  if (!selected.size) return;
  $('#scan-submit').disabled = true;
  try { const result = await request('scan_folder', { root: scanRoot, mode: 'selected', paths: [...selected] }); cancelScan(); $('#notice').textContent = `已入队 ${result.queued} 个 · 已跳过 ${result.skipped} 个`; }
  catch (error) { $('#scan-description').textContent = error; updateSelection(); }
};
async function refresh() { const snapshot = await request('snapshot'); config = snapshot.config; monitor = snapshot.monitor; render(); }
(async () => {
  await window.__TAURI__.event.listen('settings-section', ({ payload }) => showTab(payload));
  await window.__TAURI__.event.listen('core-event', ({ payload }) => {
    if (payload.event === 'config') { config = payload.data; render(); }
    if (payload.event === 'monitor_status') { monitor = payload.data; render(); }
  });
  await refresh();
})().catch(error => { $('#notice').textContent = error; });
