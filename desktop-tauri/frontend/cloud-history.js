'use strict';
const { emitTo, listen } = window.__TAURI__.event;
const list = document.querySelector('#history-items');
let lastItems, revision;

listen('cloud-history-items', ({ payload }) => {
  const { items, active } = payload;
  revision = payload.revision;
  const key = JSON.stringify(items);
  if (key !== lastItems) {
    lastItems = key;
    list.replaceChildren(...(items.length ? items : ['没有匹配的历史序列号']).map(serial => {
      const row = document.createElement(items.length ? 'button' : 'div');
      row.textContent = serial;
      if (items.length) {
        row.type = 'button';
        row.title = serial;
        row.onclick = () => emitTo('cloud', 'cloud-history-choice', { serial, revision }).catch(console.error);
      }
      return row;
    }));
  }
  for (const [index, row] of [...list.children].entries()) row.classList.toggle('active', index === active);
  if (active >= 0) list.children[active]?.scrollIntoView({ block: 'nearest' });
}).then(() => window.nasdiagThemeReady).then(() => emitTo('cloud', 'cloud-history-ready')).catch(console.error);
