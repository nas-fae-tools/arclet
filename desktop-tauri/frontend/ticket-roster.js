'use strict';
const { invoke } = window.__TAURI__.core;
const { emitTo, listen } = window.__TAURI__.event;
const list = document.querySelector('#roster');
const content = document.querySelector('.roster-content');
const status = document.querySelector('#status');
let peopleKey = '';
for (const type of ['pointerenter', 'pointerleave']) {
  content.addEventListener(type, () => emitTo('ball', 'ball-duty-hover', {
    surface: 'ticket-roster', entered: type === 'pointerenter'
  }).catch(console.error));
}

function render(state) {
  const people = state.view.people;
  const key = JSON.stringify(people);
  if (key !== peopleKey) {
    peopleKey = key;
    const offset = content.scrollTop;
    list.replaceChildren(...people.map(person => {
      const row = document.createElement('div');
      row.className = 'duty-person';
      row.setAttribute('role', 'listitem');
      const left = document.createElement('span');
      left.className = 'duty-identity';
      const name = document.createElement(person.own ? 'strong' : 'span');
      name.textContent = person.name;
      const detail = document.createElement('span');
      detail.className = 'duty-shift';
      detail.textContent = ' · ' + person.shift + (person.online === false ? ' · 离线' : '');
      left.title = person.name + detail.textContent;
      left.append(name, detail);
      const count = document.createElement('span');
      count.textContent = person.count ?? '—';
      row.append(left, count);
      return row;
    }));
    content.scrollTop = offset;
  }
  status.hidden = Boolean(people.length);
  status.textContent = people.length ? '' : state.error || '当前无值班人员';
}
listen('ticket-roster-reset', () => { content.scrollTop = 0; }).catch(console.error);
listen('ticket-state', ({ payload }) => render(payload)).catch(console.error);
invoke('ticket_request', { action: 'state', args: {} }).then(render).catch(error => {
  status.hidden = false;
  status.textContent = String(error);
});
