'use strict';
const bubble = document.querySelector('main');
const segmenter = new Intl.Segmenter('zh', { granularity: 'grapheme' });
function fit(line, complete) {
  if (line.scrollWidth <= line.clientWidth) return;
  const suffix = complete.match(/(?:\.tar\.gz|\.tgz[^/]*\.temp|\.[a-z0-9]+)$/i)?.[0] || '';
  const body = complete.slice(0, complete.length - suffix.length);
  const parts = [...segmenter.segment(body)].map(part => part.segment);
  let low = 0, high = parts.length;
  while (low < high) {
    const count = Math.ceil((low + high) / 2);
    const left = Math.ceil(count / 2), right = count - left;
    line.textContent = parts.slice(0, left).join('') + '…' + parts.slice(parts.length - right).join('') + suffix;
    if (line.scrollWidth <= line.clientWidth) low = count; else high = count - 1;
  }
  const right = Math.floor(low / 2);
  line.textContent = parts.slice(0, low - right).join('') + '…' + parts.slice(parts.length - right).join('') + suffix;
}
window.__TAURI__.event.listen('ball-status', ({ payload }) => {
  const { status, tailOnRight, tailY } = payload;
  bubble.classList.toggle('tail-left', !tailOnRight);
  bubble.style.setProperty('--tail-y', tailY + 'px');
  bubble.dataset.reminder = status.reminder || '';
  const lines = status.lines.map(({ kind, parts }) => {
    const line = document.createElement('div');
    line.className = kind;
    line.setAttribute('aria-label', parts.join('，'));
    for (const text of parts) {
      const column = document.createElement('span');
      column.textContent = text;
      if (kind === 'metrics') {
        const match = text.match(/<?[\d.]+$/);
        if (match) {
          const value = document.createElement('b');
          value.textContent = match[0];
          column.textContent = text.slice(0, match.index);
          column.append(value);
        }
      }
      line.append(column);
    }
    return line;
  });
  bubble.replaceChildren(...lines);
  requestAnimationFrame(() => {
    for (const line of lines) {
      if (!line.isConnected) continue;
      if (line.className === 'filename') {
        fit(line, line.textContent);
      } else if (line.className === 'job') {
        fit(line.firstElementChild, line.firstElementChild.textContent);
      } else if (line.scrollWidth > line.clientWidth) {
        // 多位计数和并行进度可能超过窗口宽度上限，保留末尾的差值与排队数。
        const width = line.scrollWidth;
        line.style.transformOrigin = 'left';
        line.style.transform = `scaleX(${line.clientWidth / width})`;
        line.style.width = width + 'px';
      }
    }
  });
});
