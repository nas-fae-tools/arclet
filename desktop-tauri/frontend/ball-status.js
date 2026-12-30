'use strict';
const bubble = document.querySelector('main');
const segmenter = new Intl.Segmenter('zh', { granularity: 'grapheme' });
const { invoke } = window.__TAURI__.core;
const { emitTo, listen } = window.__TAURI__.event;
let operationKey = '', operationDetail = '';

function ignoreNotice({ keys }) {
  emitTo('ball', 'ball-notices-ignored', keys)
    .catch(error => invoke('ball_operation_error', { message: String(error) }).catch(console.error));
}

function renderOperation(action) {
  if (operationKey === action.key) {
    const detail = bubble.querySelector('.operation-detail span');
    if (operationDetail !== action.detail) {
      operationDetail = action.detail;
      detail.title = detail.textContent = action.detail;
      fit(detail, action.detail);
    }
    return;
  }
  operationKey = action.key;
  operationDetail = action.detail;
  bubble.dataset.operation = action.kind;
  const titleRow = document.createElement('div');
  titleRow.className = 'operation-line operation-title';
  const icon = document.createElementNS('http://www.w3.org/2000/svg', 'svg');
  icon.setAttribute('viewBox', '0 0 16 16');
  icon.setAttribute('aria-hidden', 'true');
  const path = document.createElementNS(icon.namespaceURI, 'path');
  path.setAttribute('d', action.kind === 'login' ? 'M5 7V5a3 3 0 0 1 6 0v2M4 7h8v6H4z'
    : action.kind === 'update' ? 'M8 11V2m-4 4 4-4 4 4M3 13h10'
    : action.kind === 'report' ? 'm4 8 2.5 2.5L12 5' : 'M8 4v5m0 2h.01');
  icon.append(path);
  const title = document.createElement('strong');
  title.textContent = action.title;
  const close = document.createElement('button');
  close.type = 'button';
  close.textContent = action.dismiss?.label || '×';
  close.setAttribute('aria-label', action.dismiss ? '忽略本次提醒' : '关闭操作气泡');
  titleRow.append(icon, title, close);
  const detailRow = document.createElement('div');
  detailRow.className = 'operation-line operation-detail';
  const detail = document.createElement('span');
  detail.textContent = detail.title = action.detail;
  const primary = document.createElement('button');
  primary.type = 'button';
  primary.textContent = action.label + ' ›';
  detailRow.append(detail, primary);
  bubble.replaceChildren(titleRow, detailRow);
  if (action.kind === 'retry' || action.kind === 'cloud-retry') fit(detail, action.detail);
  const dismiss = () => emitTo('ball', 'ball-operation-dismissed', action.key);
  close.onclick = () => action.dismiss ? ignoreNotice(action.dismiss) : dismiss().catch(console.error);
  primary.onclick = async () => {
    primary.disabled = close.disabled = true;
    const args = { id: action.id };
    try {
      if (action.kind === 'login' || action.kind === 'cloud-retry') {
        await invoke('cloud_request', { action: action.kind === 'login' ? 'decode-login' : 'retry', args });
      } else if (action.kind === 'retry') {
        await invoke('core_request', { method: 'retry_input', args });
      } else if (action.kind === 'report') {
        await invoke('open_result', { ...args, report: true });
      } else if (action.kind === 'update') {
        await invoke('open_update');
      }
      await dismiss();
    } catch (error) {
      detail.textContent = detail.title = String(error);
    } finally {
      primary.disabled = close.disabled = false;
    }
  };
}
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
listen('ball-status', ({ payload }) => {
  const { status, tailOnRight, tailY } = payload;
  bubble.classList.toggle('tail-left', !tailOnRight);
  bubble.style.setProperty('--tail-y', tailY + 'px');
  bubble.dataset.reminder = status.reminder || '';
  bubble.toggleAttribute('data-clickable', Boolean(status.action || status.lines.some(line => line.dismiss)));
  if (status.action) {
    renderOperation(status.action);
    return;
  }
  operationKey = '';
  delete bubble.dataset.operation;
  const lines = status.lines.map(({ kind, parts, dismiss, progress }) => {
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
    if (progress != null) {
      line.classList.add('transferring');
      if (progress < 0) line.classList.add('indeterminate');
      else line.style.setProperty('--progress', progress + '%');
    }
    if (dismiss) {
      line.classList.add('operation-line');
      const button = document.createElement('button');
      button.type = 'button';
      button.textContent = dismiss.label;
      if (dismiss.keys.length === 1) button.setAttribute('aria-label', '忽略本次提醒');
      button.onclick = () => ignoreNotice(dismiss);
      line.append(button);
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
      } else if (!line.classList.contains('operation-line') && line.scrollWidth > line.clientWidth) {
        // 多位计数和并行进度可能超过窗口宽度上限，保留末尾的差值与排队数。
        const width = line.scrollWidth;
        line.style.transformOrigin = 'left';
        line.style.transform = `scaleX(${line.clientWidth / width})`;
        line.style.width = width + 'px';
      }
    }
  });
});
bubble.addEventListener('pointerenter', () => emitTo('ball', 'ball-status-hover', true).catch(console.error));
bubble.addEventListener('pointerleave', () => emitTo('ball', 'ball-status-hover', false).catch(console.error));
