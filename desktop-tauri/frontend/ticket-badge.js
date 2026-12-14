'use strict';
const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;
const badge = document.querySelector('#badge');
const caption = badge.querySelector('span');
const measure = document.createRange();
measure.selectNodeContents(caption);
let lastMeasure = '';

function request(action, args = {}) {
  return invoke('ticket_request', { action, args });
}
function refresh({ view }) {
  caption.textContent = view.badge;
  badge.dataset.reminder = view.reason || '';
  badge.title = [view.badge, view.badge_detail.join(' · '), view.fact].filter(Boolean).join('\n');
  badge.setAttribute('aria-label', badge.title);
  measure.selectNodeContents(caption);
  const style = getComputedStyle(badge);
  const arrow = badge.querySelector('i');
  const insets = ['paddingLeft', 'paddingRight', 'borderLeftWidth', 'borderRightWidth', 'columnGap']
    .reduce((total, property) => total + parseFloat(style[property]), 0);
  const width = Math.ceil(measure.getBoundingClientRect().width + insets
    + arrow.offsetWidth + parseFloat(getComputedStyle(arrow).marginRight)) + 2;
  const upcoming = view.upcoming?.length || 0;
  const people = view.people.length + (upcoming ? upcoming + 1 : 0);
  const key = JSON.stringify([width, people]);
  if (key === lastMeasure) return;
  lastMeasure = key;
  request('roster_measure', { width, people }).catch(console.error);
}
badge.addEventListener('pointerenter', event => {
  if (event.pointerType === 'mouse') request('roster_hover').catch(console.error);
});
badge.addEventListener('pointerleave', event => {
  if (event.pointerType === 'mouse') request('roster_leave').catch(console.error);
});
badge.onclick = () => request('roster').catch(error => { badge.title = String(error); });
listen('ticket-badge-layout', ({ payload }) => {
  badge.setAttribute('aria-expanded', String(payload.expanded));
  badge.classList.toggle('above', payload.above);
}).catch(console.error);
listen('ticket-state', ({ payload }) => refresh(payload)).catch(console.error);
request('state').then(refresh).catch(console.error);
