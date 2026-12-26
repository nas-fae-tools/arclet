'use strict';
const { listen, emitTo } = window.__TAURI__.event;
const hint = document.querySelector('#menu-hint');
const hints = bindHints(hint);
let current, lastRegion;
function respond(payload) {
  return emitTo('main', 'task-popup-response', payload);
}
function closeTaskMenu(restore = true) {
  if (!current) return;
  respond({ id: current.id, restore });
  current = null;
  hints.close();
}
function runMenuAction(action) {
  if (!current) return;
  respond({ id: current.id, action });
  current = null;
  hints.close();
}
function updateRegion() {
  if (!current) return;
  const rects = [...document.querySelectorAll('.task-menu-panel:not([hidden]), :popover-open')].map(panel => {
    const { left, top, right, bottom } = panel.getBoundingClientRect();
    return [left - 4, top - 4, right + 4, bottom + 4].map(value => Math.round(value * devicePixelRatio));
  });
  const region = JSON.stringify(rects);
  if (region === lastRegion) return;
  lastRegion = region;
  respond({ id: current.id, rects });
}
function positionMenu() {
  if (!current) return;
  const panel = taskMenu.firstElementChild;
  const { left, top, height, pointer, more } = current.anchor;
  if (pointer) placePointerTaskMenu(panel, left, top);
  else positionTaskPanel(panel, more ? left - panel.offsetWidth : left, top + 4, top - height - 4);
  updateRegion();
}
function renderMenu({ payload }) {
  const same = current?.id === payload.id;
  const focused = same && document.activeElement.dataset.action;
  const expanded = same && taskMenu.querySelector('[aria-expanded=true]')?.dataset.action;
  if (!same) {
    lastRegion = null;
    document.documentElement.toggleAttribute('data-keyboard-navigation', payload.keyboard);
  }
  hints.close();
  current = payload;
  const panel = document.createElement('div');
  panel.className = 'popover task-menu-panel';
  panel.setAttribute('role', 'menu');
  panel.setAttribute('aria-label', '任务操作');
  taskMenu.replaceChildren(panel);
  const buttons = [];
  function populate(parent, items) {
    for (const item of items) {
      if (item.separator) { taskMenuSeparator(); continue; }
      const button = menuButton(item.label, item.action, item.disabled, parent, item.graphic);
      buttons[item.action] = button;
      button.dataset.action = item.action;
      button.hidden = item.hidden;
      if (item.destructive) button.classList.add('destructive');
      if (item.hint) {
        button.dataset.hint = item.hint;
        button.setAttribute('aria-description', item.hint);
      }
      if (item.children) populate(menuGroup(item.label, item.graphic, button), item.children);
    }
  }
  populate(panel, payload.items);
  positionMenu();
  buttons[expanded]?.click();
  (buttons[focused] || taskMenuItems(panel)[0])?.focus({ preventScroll: true });
}
new MutationObserver(updateRegion).observe(taskMenu, { subtree: true, attributes: true, attributeFilter: ['hidden'] });
hint.addEventListener('toggle', updateRegion);
window.addEventListener('resize', positionMenu);
window.addEventListener('blur', () => closeTaskMenu(false));
window.__TAURI__.window.getCurrentWindow().onCloseRequested(event => {
  event.preventDefault();
  closeTaskMenu();
});
document.addEventListener('contextmenu', event => event.preventDefault());
document.addEventListener('pointerdown', event => {
  if (!event.target.closest('.task-menu-panel')) closeTaskMenu();
});
Promise.all([listen('task-popup-content', renderMenu), window.nasdiagThemeReady]).then(() => respond({ ready: true }));
