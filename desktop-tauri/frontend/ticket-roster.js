'use strict';
const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;
const list = document.querySelector('#roster');
const content = document.querySelector('.roster-content');
const status = document.querySelector('#status');
const nextDuty = document.querySelector('#next-duty');
const nextList = document.querySelector('#next-roster');
let peopleKey = '';

function render(state) {
  const people = state.view.people;
  const upcoming = state.view.upcoming || [];
  const key = JSON.stringify([people, upcoming]);
  if (key !== peopleKey) {
    peopleKey = key;
    const offset = content.scrollTop;
    function dutyRow(person, upcoming = false) {
      const row = document.createElement('div');
      row.className = 'duty-person';
      row.setAttribute('role', 'listitem');
      const left = document.createElement('span');
      left.className = 'duty-identity';
      const name = document.createElement(person.own ? 'strong' : 'span');
      name.textContent = person.name;
      const detail = document.createElement('span');
      detail.className = 'duty-shift';
      detail.textContent = ' · ' + person.shift + (upcoming || person.online ? '' : person.online === false ? ' · 离线' : ' · 状态未知');
      left.title = person.name + detail.textContent;
      left.append(name, detail);
      const count = document.createElement('span');
      count.textContent = upcoming ? person.starts : person.count == null ? '—' : `${person.count} 单`;
      if (upcoming) row.classList.add('upcoming-person');
      row.append(left, count);
      return row;
    }
    list.replaceChildren(...people.map(person => dutyRow(person)));
    nextList.replaceChildren(...upcoming.map(person => dutyRow(person, true)));
    nextDuty.hidden = !upcoming.length;
    content.scrollTop = offset;
  }
  status.hidden = Boolean(people.length || upcoming.length);
  status.textContent = status.hidden ? '' : state.error || '当前无值班人员';
}
content.addEventListener('pointerleave', event => {
  if (event.pointerType === 'mouse') invoke('ticket_request', { action: 'roster_leave', args: {} }).catch(console.error);
});
listen('ticket-state', ({ payload }) => render(payload)).catch(console.error);
invoke('ticket_request', { action: 'state', args: {} }).then(render).catch(error => {
  status.hidden = false;
  status.textContent = String(error);
});
