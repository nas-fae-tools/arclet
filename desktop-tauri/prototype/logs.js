// 日志小窗只接收创建它的同源原型窗口，不接受其他页面发送的文本。
const content = document.querySelector('#log-content');
const autoScroll = document.querySelector('#auto-scroll');
const targetOrigin = location.origin === 'null' ? '*' : location.origin;
let logText = content.textContent;

function hasSelection() {
  const selection = window.getSelection();
  return selection && !selection.isCollapsed && content.contains(selection.anchorNode);
}
function followLatest() {
  if (autoScroll.checked && !hasSelection()) content.scrollTop = content.scrollHeight;
}
window.addEventListener('message', event => {
  if (!window.opener || event.source !== window.opener || event.origin !== location.origin) return;
  if (event.data?.type !== 'prototype-log' || typeof event.data.text !== 'string') return;
  const next = event.data.text;
  // 追加节点保留既有文本的选择范围，阅读或复制时不因新日志而丢失选区。
  if (next.startsWith(logText)) content.append(document.createTextNode(next.slice(logText.length)));
  else content.textContent = next;
  logText = next;
  document.querySelector('#line-count').textContent = `${logText.split('\n').length} 行`;
  followLatest();
});
document.addEventListener('selectionchange', followLatest);
autoScroll.addEventListener('change', followLatest);
document.querySelector('#close-log').onclick = () => window.close();
document.querySelector('#copy-log').onclick = async () => {
  const notice = document.querySelector('#log-notice');
  try {
    await navigator.clipboard.writeText(logText);
    notice.textContent = '已复制全部示例日志';
  } catch {
    const range = document.createRange();
    range.selectNodeContents(content);
    const selection = window.getSelection();
    selection.removeAllRanges(); selection.addRange(range);
    content.focus();
    notice.textContent = '自动复制不可用，已选中日志，请按 Ctrl+C 复制。';
  }
};
window.opener?.postMessage({ type: 'prototype-log-ready' }, targetOrigin);
