'use strict';
const { invoke } = window.__TAURI__.core;
const $ = selector => document.querySelector(selector);
const lines = [];
function render() {
  const text = $('#text');
  const selection = window.getSelection();
  if (selection && !selection.isCollapsed && selection.containsNode(text, true)) return;
  const position = text.scrollTop;
  const content = lines.join('\n');
  if (text.textContent !== content) text.textContent = content;
  text.scrollTop = $('#follow').checked ? text.scrollHeight : position;
}
$('#close').onclick = () => window.__TAURI__.window.getCurrentWindow().close();
$('#follow').onchange = render;
document.addEventListener('selectionchange', render);
$('#copy').onclick = async () => {
  try { await navigator.clipboard.writeText(lines.join('\n')); $('#notice').textContent = '已复制全部运行日志。'; }
  catch { $('#notice').textContent = '复制失败，请选中文字后按 Ctrl+C。'; }
};
(async () => {
  // 日志快照与事件之间按单线程前端合并；初始化时暂存新事件，避免遗漏。
  await window.__TAURI__.event.listen('runtime-logs-latest', () => {
    const text = $('#text');
    text.scrollTop = text.scrollHeight;
  });
  const pending = []; let loading = true;
  await window.__TAURI__.event.listen('core-event', ({ payload }) => {
    if (payload.event !== 'log') return;
    if (loading) pending.push(payload.data.text);
    else { lines.push(payload.data.text); while (lines.length > 2000) lines.shift(); render(); }
  });
  lines.push(...await invoke('runtime_logs'));
  // 快照已包含读取前的事件；这里只补足尚未出现在尾部的记录。
  for (const text of pending) if (lines.at(-1) !== text) lines.push(text);
  lines.splice(0, Math.max(0, lines.length - 2000));
  loading = false; render();
})().catch(error => { $('#notice').textContent = error; });
