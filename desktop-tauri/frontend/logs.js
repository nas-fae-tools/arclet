'use strict';
const { invoke } = window.__TAURI__.core;
const $ = selector => document.querySelector(selector);
const lines = [];
const toast = bindToast($('#notice'));
let frame = 0, painted = 0, dropped = 0;
function schedule() {
  if (!frame) frame = requestAnimationFrame(render);
}
function render() {
  frame = 0;
  const text = $('#text');
  const selection = window.getSelection();
  if (selection && !selection.isCollapsed && selection.containsNode(text, true)) return;
  const position = text.scrollTop;
  if (dropped) {
    text.textContent = lines.join('\n');
    dropped = 0;
  } else if (painted < lines.length) {
    text.append(document.createTextNode((painted ? '\n' : '') + lines.slice(painted).join('\n')));
  }
  painted = lines.length;
  text.scrollTop = $('#follow').checked ? text.scrollHeight : position;
}
$('#close').onclick = () => window.__TAURI__.window.getCurrentWindow().close();
$('#follow').onchange = schedule;
document.addEventListener('selectionchange', schedule);
$('#copy').onclick = async () => {
  try { await navigator.clipboard.writeText(lines.join('\n')); toast.show('已复制全部运行日志。', 'success'); }
  catch { toast.show('复制失败，请选中文字后按 Ctrl+C。', 'error'); }
};
(async () => {
  // 日志快照与事件之间按单线程前端合并；初始化时暂存新事件，避免遗漏。
  await window.__TAURI__.event.listen('runtime-logs-latest', () => {
    const text = $('#text');
    text.scrollTop = text.scrollHeight;
  });
  // 快照与事件以同一锁下分配的序号合并，允许相同文本重复出现和跨线程乱序到达。
  const pending = new Map(); let sequence;
  function drain() {
    while (pending.has(sequence + 1)) {
      lines.push(pending.get(++sequence));
      pending.delete(sequence);
    }
    if (lines.length > 2000) dropped += lines.splice(0, lines.length - 2000).length;
    schedule();
  }
  await window.__TAURI__.event.listen('core-event', ({ payload }) => {
    if (payload.event !== 'log') return;
    if (!Number.isSafeInteger(payload.data.sequence)) {
      lines.push(payload.data.text);
      drain();
      return;
    }
    if (payload.data.sequence <= sequence) return;
    pending.set(payload.data.sequence, payload.data.text);
    if (sequence !== undefined) drain();
  });
  const snapshot = await invoke('log_snapshot');
  lines.push(...snapshot.lines);
  sequence = snapshot.sequence;
  for (const id of pending.keys()) if (id <= sequence) pending.delete(id);
  drain();
})().catch(error => toast.show(String(error), 'error'));
