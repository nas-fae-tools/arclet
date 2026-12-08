// 此文件只驱动主窗口交互演示；不调用核心、网络、文件系统或持久化接口。
const $ = (selector) => document.querySelector(selector);
let timers = [];
let scene = 'empty';
let selecting = false;
let paused = false;
let activeStage = 0;
let logWindow = null;
let settingsWindow = null;
let logText = '';
const logTargetOrigin = location.origin === 'null' ? '*' : location.origin;
const selected = new Set();
const stages = ['等待分析', '正在解压日志包', '正在分析日志', '正在生成报告'];

function icon(name) { return `<svg aria-hidden="true"><use href="#icon-${name}"/></svg>`; }
function message(title, text) {
  $('#message-title').textContent = title;
  $('#message-text').textContent = text;
  $('#message-dialog').showModal();
}
function feedback(text, logAction = false) {
  $('#feedback-text').textContent = text;
  $('#feedback-log').hidden = !logAction;
  $('#feedback').hidden = false;
}
function clearTimers() { timers.forEach(clearTimeout); timers = []; }

function syncLog() {
  if (logWindow && !logWindow.closed) logWindow.postMessage({ type: 'prototype-log', text: logText }, logTargetOrigin);
}
function setLog(text) { logText = text; syncLog(); }
function appendLog(text) { logText += `\n${text}`; syncLog(); }
function openLog() {
  // 浏览器用真实的非模态弹窗演示独立日志；正式 Tauri 迁移后使用原生多窗口。
  if (!logWindow || logWindow.closed) logWindow = window.open('logs.html', 'nasdiag-prototype-log', 'popup,width=600,height=400');
  if (!logWindow) { feedback('日志窗口被浏览器拦截，请允许本站弹出窗口后重试。', scene === 'error'); return false; }
  logWindow.focus();
  syncLog();
  return true;
}
function openSettings() {
  if (!settingsWindow || settingsWindow.closed) settingsWindow = window.open('settings.html', 'nasdiag-prototype-settings', 'popup,width=620,height=420');
  if (!settingsWindow) { feedback('设置窗口被浏览器拦截，请允许本站弹出窗口后重试。'); return; }
  settingsWindow.focus();
}
window.addEventListener('message', event => {
  if (!logWindow || event.source !== logWindow || event.origin !== location.origin) return;
  if (event.data?.type === 'prototype-log-ready') syncLog();
});
// 两个辅助窗口都由主页面持有；刷新或退出时关闭，避免留下失去数据来源的原型窗口。
window.addEventListener('pagehide', () => {
  if (logWindow && !logWindow.closed) logWindow.close();
  if (settingsWindow && !settingsWindow.closed) settingsWindow.close();
});

function renderTasks() {
  const rows = scene === 'empty' ? [] : [
    { name: 'diag_示例设备_20261204_143205.tgz', state: scene === 'running' ? 'running' : scene === 'error' ? 'failed' : 'done', label: scene === 'running' ? stages[activeStage] : scene === 'error' ? '已中断' : '分析完成', hint: '示例核心异常：分析服务连接中断，请查看运行日志。', time: '今天 14:32', type: '固件', image: 'firmware' },
    { name: 'diag_示例客户端_20261204_141800.tgz', state: 'failed', label: '分析失败', time: '今天 14:18', type: 'Windows', image: 'windows' },
    { name: 'diag_示例设备_20261203_102416.tgz', state: 'done', label: '分析完成', time: '昨天 10:24', type: '固件', image: 'firmware' },
  ];
  $('#empty').hidden = rows.length > 0;
  $('#task-list').hidden = rows.length === 0;
  $('#task-list').innerHTML = rows.map((row, index) => `
    <article class="task ${selected.has(index) ? 'selected' : ''}" role="listitem" data-index="${index}">
      ${selecting ? `<input class="task-check" type="checkbox" aria-label="选择 ${row.name}" data-select="${index}" ${selected.has(index) ? 'checked' : ''}>` : ''}
      <img src="assets/${row.image}.svg" alt="${row.type}日志">
      <div class="task-text"><span class="task-name" title="${row.name}">${row.name}</span>
        <div class="task-meta"><span>${row.type}</span><span>·</span>${row.state !== 'done' ? `<span class="state ${row.state}" ${row.state === 'failed' ? `tabindex="0" title="${row.hint || '示例失败原因：日志包不完整，请重新获取完整日志包。'}"` : ''}>${row.state === 'running' ? '<i class="spinner"></i>' : '<i class="status-dot"></i>'}${row.label}</span><span>·</span>` : ''}<span>${row.time}</span><span class="sample-label">示例</span></div>
      </div>
      <div class="task-actions">${row.state === 'done' ? `<button class="icon-button" data-action="report" aria-label="打开报告" title="打开报告">${icon('report')}</button><button class="icon-button" data-action="folder" aria-label="打开结果文件夹" title="打开结果文件夹">${icon('folder')}</button>` : row.state === 'failed' ? `<button class="icon-button" data-action="retry" aria-label="重试" title="重试">${icon('refresh')}</button>` : ''}<button class="icon-button" data-action="more" aria-label="任务操作" title="任务操作">${icon('more')}</button></div>
      ${row.state === 'running' ? `<div class="task-progress"><i style="width:${[8, 32, 66, 90][activeStage]}%"></i></div>` : ''}
    </article>`).join('');
  $('#batch').hidden = !selecting || !rows.length;
  $('#selection-count').textContent = `已选择 ${selected.size} 项`;
  $('#selection').setAttribute('aria-pressed', String(selecting));
  $('#archive').disabled = selected.size === 0;
  $('#delete').disabled = selected.size === 0;
}

function setScene(next) {
  clearTimers();
  scene = next; activeStage = 0; selected.clear(); selecting = false;
  $('#monitor-menu').hidden = true;
  $('#monitor').setAttribute('aria-expanded', 'false');
  $('#feedback').hidden = true;
  $('#feedback-log').hidden = true;
  document.querySelectorAll('[data-scene]').forEach(b => b.setAttribute('aria-pressed', String(b.dataset.scene === scene)));
  setLog(next === 'empty' ? '[界面演示] 尚未开始示例流程。没有启动诊断核心。' : next === 'running' ? '[界面演示] 示例任务已入队。\n[界面演示] 以下阶段仅用于确认界面，不代表实际诊断。' : next === 'error' ? '[界面演示] 模拟核心连接中断。\n[界面演示] 活动任务标记为已中断，请查看服务连接状态后重试。\n[界面演示] 以上为异常提示演示，未启动真实核心。' : '[界面演示] 示例任务状态：分析完成。\n[界面演示] 示例失败项：日志包不完整。\n[界面演示] 没有生成任何诊断结论或报告。');
  if (next === 'error') feedback('示例：分析服务连接中断。', true);
  renderTasks();
}

function startDemo() {
  $('#input-dialog').close();
  setScene('running');
  // 用固定定时器演示阶段变化，切换场景时统一取消，避免旧演示覆盖新场景。
  [1, 2, 3].forEach((stage, index) => timers.push(setTimeout(() => {
    activeStage = stage;
    appendLog(`[界面演示] ${stages[stage]}`);
    renderTasks();
  }, (index + 1) * 1300)));
  timers.push(setTimeout(() => { setScene('results'); feedback('示例流程已完成；未执行真实诊断，未生成报告。'); }, 5500));
}

document.querySelectorAll('[data-scene]').forEach(b => b.addEventListener('click', () => setScene(b.dataset.scene)));
document.querySelectorAll('[data-close]').forEach(b => b.addEventListener('click', () => b.closest('dialog').close()));
$('#analyze').onclick = $('#empty-analyze').onclick = () => $('#input-dialog').showModal();
$('#start-demo').onclick = startDemo;
$('#feedback-log').onclick = openLog;
$('#monitor').onclick = () => { const menu = $('#monitor-menu'); menu.hidden = !menu.hidden; $('#monitor').setAttribute('aria-expanded', String(!menu.hidden)); };
$('#toggle-monitor').onclick = () => {
  paused = !paused;
  $('#monitor-label').textContent = paused ? '监控已暂停' : '监控中 · 2 个文件夹';
  $('.dot').classList.toggle('paused', paused);
  $('#toggle-monitor').textContent = paused ? '启用监控' : '暂停监控';
  $('#monitor').click();
  feedback('仅切换监控展示状态，不影响真实监控或任务。');
};
$('#scan').onclick = () => { $('#monitor').click(); feedback('扫描入口预览：未扫描本机文件。'); };
$('#completion').onchange = () => feedback('完成后选项仅在本次预览中生效，不修改旧版配置。');
$('#settings').onclick = openSettings;
$('#manage').onclick = $('#folders').onclick = () => message('目录管理入口', '正式版本沿用现有监控文件夹与归档目录管理。本原型不访问本机目录。');
$('#cloud').onclick = () => message('云端日志入口', '保留现版按序列号查询、选择并下载日志的入口。本轮不连接日志平台，不读取账号或凭据。');
$('#selection').onclick = () => { selecting = !selecting; selected.clear(); renderTasks(); };
$('#select-all').onclick = () => { if (selected.size === 3) selected.clear(); else [0, 1, 2].forEach(i => selected.add(i)); renderTasks(); };
$('#archive').onclick = () => message('归档操作预览', '保留归档所选原包的操作入口；正式执行资格由现有核心重新核对。本原型不移动文件。');
$('#delete').onclick = () => message('删除操作预览', '正式版本保留源日志包、解压文件夹、两者三种范围及删除确认。本原型不删除文件。');
$('#dismiss-feedback').onclick = () => { $('#feedback').hidden = true; };
$('#task-list').onchange = event => {
  if (!event.target.matches('[data-select]')) return;
  const index = Number(event.target.dataset.select);
  if (event.target.checked) selected.add(index); else selected.delete(index);
  event.target.closest('.task').classList.toggle('selected', event.target.checked);
  $('#selection-count').textContent = `已选择 ${selected.size} 项`;
  $('#archive').disabled = $('#delete').disabled = selected.size === 0;
};
function reportEntry() { message('打开报告 · 沿用现版', '正式版本继续打开现有核心生成的 HTML 报告，报告模板、排版及主题保持原样。本原型没有生成报告，也不提供重新设计的报告预览。'); }
$('#task-list').onclick = event => {
  const button = event.target.closest('[data-action]');
  if (!button) return;
  const action = button.dataset.action;
  if (action === 'report') reportEntry();
  if (action === 'folder') message('结果文件夹入口', '正式版本打开该任务的实际解压目录。本原型没有文件产物。');
  if (action === 'retry') $('#input-dialog').showModal();
  if (action === 'more') message('任务操作入口', '保留现版按任务状态提供的右键操作，包括重新分析、查看结果与文件操作。本轮只展示入口，不执行操作。');
};
$('#task-list').ondblclick = event => {
  if (event.target.closest('button,input')) return;
  const row = event.target.closest('.task');
  if (row && (row.dataset.index === '2' || (row.dataset.index === '0' && scene === 'results'))) reportEntry();
};
document.addEventListener('click', event => {
  if (!event.target.closest('.monitor-wrap')) { $('#monitor-menu').hidden = true; $('#monitor').setAttribute('aria-expanded', 'false'); }
});
document.addEventListener('keydown', event => {
  if (event.key === 'Escape') { $('#monitor-menu').hidden = true; $('#monitor').setAttribute('aria-expanded', 'false'); }
});
// 浏览器拖放仅展示命中反馈，禁止默认打开文件，不读取文件名称或内容。
document.addEventListener('dragover', event => { event.preventDefault(); });
document.addEventListener('drop', event => { event.preventDefault(); $('.drop-overlay').hidden = true; feedback('已演示拖放入口，未读取或分析拖入的文件。'); });
$('#drop-area').ondragenter = () => { $('.drop-overlay').hidden = false; };
$('.drop-overlay').ondragleave = () => { $('.drop-overlay').hidden = true; };
setScene(new URLSearchParams(location.search).get('scene') === 'results' ? 'results' : 'empty');
