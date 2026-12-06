'use strict';
const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;
const badge = document.querySelector('#badge');

function refresh(state) {
  badge.textContent = state.view.badge;
  badge.title = '查看当前值班名单';
}
badge.onclick = () => {
  invoke('ticket_request', { action: 'roster', args: {} }).catch(error => { badge.title = String(error); });
};
listen('ticket-state', ({ payload }) => refresh(payload)).catch(console.error);
invoke('ticket_request', { action: 'state', args: {} }).then(refresh).catch(console.error);
