'use strict';
const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;
const $ = selector => document.querySelector(selector);
$('#close').onclick = () => window.__TAURI__.window.getCurrentWindow().close();
function render(state) {
  const view = state.view;
  $('#shift').textContent = [view.shift, view.countdown].filter(Boolean).join(' · ');
  $('#roster').replaceChildren(...view.people.map(person => {
    const row = document.createElement('div');
    row.className = 'duty-person';
    row.setAttribute('role', 'listitem');
    const name = document.createElement('span');
    name.textContent = person.name + (person.own ? '（本人）' : '');
    name.title = person.name;
    const shift = document.createElement('span');
    shift.textContent = person.shift;
    const status = document.createElement('span');
    status.textContent = (person.online === true ? '在线' : person.online === false ? '离线' : '未知') + ' · ' + (person.count ?? '—');
    row.append(name, shift, status);
    return row;
  }));
  $('#status').textContent = state.error || (view.people.length ? '' : '当前没有可用的值班记录。');
}
listen('ticket-state', ({ payload }) => render(payload)).catch(console.error);
invoke('ticket_request', { action: 'state', args: {} }).then(render).catch(error => { $('#status').textContent = String(error); });
