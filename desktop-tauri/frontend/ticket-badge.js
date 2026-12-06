'use strict';
const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;
const badge = document.querySelector('#badge');
const caption = badge.querySelector('span');
const measure = document.createElement('canvas').getContext('2d');
let lastMeasure = '';

function request(action, args = {}) {
  return invoke('ticket_request', { action, args });
}
function refresh({ view }) {
  caption.textContent = view.badge;
  badge.title = view.badge;
  measure.font = getComputedStyle(caption).font;
  const width = measure.measureText(view.badge).width;
  const people = view.people.length;
  const key = JSON.stringify([width, people]);
  if (key === lastMeasure) return;
  lastMeasure = key;
  request('roster_measure', { width, people }).catch(console.error);
}
badge.onclick = () => request('roster').catch(error => { badge.title = String(error); });
listen('ticket-badge-layout', ({ payload }) => {
  badge.setAttribute('aria-expanded', String(payload.expanded));
  badge.classList.toggle('above', payload.above);
}).catch(console.error);
listen('ticket-state', ({ payload }) => refresh(payload)).catch(console.error);
request('state').then(refresh).catch(console.error);
