'use strict';
const bubble = document.querySelector('main');
const segmenter = new Intl.Segmenter('zh', { granularity: 'grapheme' });
function fit(line, complete, prefix) {
  if (line.scrollWidth <= line.clientWidth) return;
  const suffix = complete.match(/(?:\.tar\.gz|\.tgz[^/]*\.temp|\.[a-z0-9]+)$/i)?.[0] || '';
  const body = complete.slice(0, complete.length - suffix.length);
  const parts = [...segmenter.segment(body)].map(part => part.segment);
  let low = 0, high = parts.length;
  while (low < high) {
    const count = Math.ceil((low + high) / 2);
    const left = Math.ceil(count / 2), right = count - left;
    line.textContent = prefix + parts.slice(0, left).join('') + '…' + parts.slice(parts.length - right).join('') + suffix;
    if (line.scrollWidth <= line.clientWidth) low = count; else high = count - 1;
  }
  const right = Math.floor(low / 2);
  line.textContent = prefix + parts.slice(0, low - right).join('') + '…' + parts.slice(parts.length - right).join('') + suffix;
}
window.__TAURI__.event.listen('ball-status', ({ payload }) => {
  const { status, tailOnRight, tailY } = payload;
  bubble.classList.toggle('tail-left', !tailOnRight);
  bubble.style.setProperty('--tail-y', tailY + 'px');
  bubble.classList.toggle('warning', status.warning);
  bubble.dataset.reminder = status.reminder || '';
  const lines = status.lines.map(text => {
    const line = document.createElement('div');
    line.textContent = text;
    line.setAttribute('aria-label', text);
    return line;
  });
  bubble.replaceChildren(...lines);
  for (const line of lines) {
    const prefix = ['分析：', '云端：'].find(value => line.textContent.startsWith(value));
    if (prefix) {
      const name = line.textContent.slice(prefix.length);
      requestAnimationFrame(() => fit(line, name, prefix));
    }
  }
});
