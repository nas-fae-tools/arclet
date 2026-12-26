const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;
const windowHandle = window.__TAURI__.window.getCurrentWindow();
const $ = selector => document.querySelector(selector);
const progress = $('#update-progress');
const status = $('#update-message');
$('#minimize').onclick = () => windowHandle.minimize();
$('#maximize').onclick = () => windowHandle.toggleMaximize();
$('#close').onclick = () => windowHandle.close();
let working = false, candidate = null;
function render(state) {
  candidate = state.candidate;
  working = ['downloading', 'verifying', 'waiting'].includes(state.state);
  const channel = candidate?.channel === 'beta' ? 'Beta' : '正式版';
  $('#update-version').textContent = candidate ? '发现' + channel + ' ' + candidate.version : 'NAS诊断助手更新';
  $('#update-size').textContent = candidate ? (candidate.size / 1048576).toFixed(1) + ' MiB · 工具商店' : '';
  $('#update-notes').textContent = candidate?.notes || '暂无更新说明';
  status.textContent = state.message;
  progress.hidden = !working;
  progress.max = candidate?.size || 1;
  progress.value = state.bytes || 0;
  $('#update-install').disabled = working || !candidate;
  $('#update-install').textContent = state.state === 'error' ? '重试' : '立即更新';
  $('#update-later').textContent = working ? '取消' : '稍后';
}
$('#update-later').onclick = () => (working ? invoke('cancel_update') : windowHandle.close())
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
  await listen('tauri-update', ({ payload }) => render(payload));
  await listen('tauri-update-progress', ({ payload }) => { progress.value = payload; });
  render(await invoke('update_status'));
})().catch(error => { status.textContent = String(error); });
