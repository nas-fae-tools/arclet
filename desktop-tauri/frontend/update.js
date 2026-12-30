const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;
const windowHandle = window.__TAURI__.window.getCurrentWindow();
const $ = selector => document.querySelector(selector);
const progress = $('#update-progress');
const status = $('#update-message');
$('#minimize').onclick = () => windowHandle.minimize();
$('#maximize').onclick = () => windowHandle.toggleMaximize();
$('#close').onclick = () => windowHandle.close();
let working = false, candidate = null, downloadMessage = '', currentVersion = '';
const later = $('#update-later');
const options = $('#reminder-options');
const menu = $('#reminder-menu');
function toggleMenu(open) {
  menu.hidden = !open;
  options.setAttribute('aria-expanded', String(open));
  if (open) menu.firstElementChild.focus();
}
options.onclick = () => toggleMenu(menu.hidden);
document.addEventListener('pointerdown', event => {
  if (!event.target.closest('.reminder-control')) toggleMenu(false);
});
document.addEventListener('focusin', event => {
  if (!event.target.closest('.reminder-control')) toggleMenu(false);
});
document.addEventListener('keydown', event => {
  if (menu.hidden) return;
  if (event.key === 'Escape') {
    toggleMenu(false);
    options.focus();
  } else if (event.key === 'ArrowDown' || event.key === 'ArrowUp') {
    event.preventDefault();
    const current = document.activeElement;
    const next = event.key === 'ArrowDown' ? current.nextElementSibling || menu.firstElementChild
      : current.previousElementSibling || menu.lastElementChild;
    next.focus();
  }
});
async function defer(days) {
  toggleMenu(false);
  if (!candidate) return windowHandle.close();
  try {
    await invoke('defer_update', { version: candidate.version, days });
  } catch (error) {
    status.textContent = String(error);
  }
}
menu.onclick = event => {
  const choice = event.target.closest('[data-remind]');
  if (choice) void defer(Number(choice.dataset.remind));
};
function showProgress(bytes) {
  progress.value = bytes;
  if (!downloadMessage || !candidate?.size) return;
  const label = downloadMessage + ' ' + Math.floor(progress.position * 100) + '%';
  if (status.textContent !== label) status.textContent = label;
}
function render(state) {
  if (candidate?.version !== state.candidate?.version) toggleMenu(false);
  candidate = state.candidate;
  working = ['downloading', 'verifying', 'waiting'].includes(state.state);
  const channel = candidate?.channel === 'beta' ? 'Beta' : '正式版';
  $('#update-version').textContent = candidate ? '发现' + channel + ' ' + candidate.version : 'NAS诊断助手更新';
  $('#update-size').textContent = candidate ? currentVersion + (candidate.size / 1048576).toFixed(1) + ' MiB · 工具商店（' + (state.external ? '外网' : '局域网') + '）' : '';
  $('#update-notes').textContent = candidate?.notes || '暂无更新说明';
  status.textContent = state.state === 'available' && !state.return_to_stable ? '' : state.message;
  progress.hidden = !working;
  progress.max = candidate?.size || 1;
  downloadMessage = state.state === 'downloading' ? state.message : '';
  showProgress(state.bytes || 0);
  $('#update-install').disabled = working || !candidate || state.state === 'checking';
  $('#update-install').textContent = state.state === 'error' && !state.network_failed ? '重试' : '立即更新';
  later.textContent = working ? '取消' : '稍后提醒';
  later.title = working ? '' : '24 小时后提醒';
  options.hidden = working || !candidate;
  if (options.hidden) toggleMenu(false);
}
later.onclick = () => (working ? invoke('cancel_update') : defer(1))
  .catch(error => { status.textContent = String(error); });
$('#update-install').onclick = async () => {
  $('#update-install').disabled = true;
  try { await invoke('install_update', { version: candidate.version, sha256: candidate.sha256 }); }
  catch (error) {
    render(await invoke('update_status'));
    status.textContent = String(error);
  }
};
(async () => {
  const build = await invoke('desktop_build_info');
  currentVersion = '当前版本 v' + build.version + ' · ';
  await listen('tauri-update', ({ payload }) => render(payload));
  await listen('tauri-update-progress', ({ payload }) => { if (downloadMessage) showProgress(payload); });
  render(await invoke('update_status'));
})().catch(error => { status.textContent = String(error); });
