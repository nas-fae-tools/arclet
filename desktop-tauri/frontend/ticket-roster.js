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
