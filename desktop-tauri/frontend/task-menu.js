'use strict';
const taskMenu = document.querySelector('#task-menu');
const iconTemplates = new Map();
function icon(name) {
  const template = iconTemplates.get(name);
  if (template) return template.cloneNode(true);
  const svg = document.createElementNS('http://www.w3.org/2000/svg', 'svg');
  svg.dataset.themeIcon = name;
  svg.setAttribute('aria-hidden', 'true');
  if (taskMenuPaths[name]) {
    const path = document.createElementNS(svg.namespaceURI, 'path');
    path.setAttribute('d', taskMenuPaths[name]);
    svg.setAttribute('viewBox', '0 0 24 24');
    svg.append(path);
  } else {
    const use = document.createElementNS(svg.namespaceURI, 'use');
    use.setAttribute('href', `assets/symbols.svg#icon-${name}`);
    svg.append(use);
  }
  iconTemplates.set(name, svg);
  return svg.cloneNode(true);
}
const taskMenuPaths = {
  warning: 'M10.3 4L2.6 18a2 2 0 0 0 1.7 3h15.4a2 2 0 0 0 1.7-3L13.7 4a2 2 0 0 0-3.4 0ZM12 9v5m0 3v.3',
  picture: 'M5 3h14q2 0 2 2v14q0 2-2 2H5q-2 0-2-2V5q0-2 2-2ZM3 16l5-5 4 4 3-3 6 6M17 8a1.5 1.5 0 1 1-3 0 1.5 1.5 0 1 1 3 0',
  video: 'M5 4h14q2 0 2 2v12q0 2-2 2H5q-2 0-2-2V6q0-2 2-2ZM10 8.5v7l5.5-3.5Z',
  live: 'M21 12a9 9 0 1 1-18 0 9 9 0 1 1 18 0M17 12a5 5 0 1 1-10 0 5 5 0 1 1 10 0M13 12a1 1 0 1 1-2 0 1 1 0 1 1 2 0',
  back: 'M20 12H4m7-7-7 7 7 7', filter: 'M3 5h18l-7 8v5l-4 2v-7Z',
  link: 'M10 14a4 4 0 0 0 6 0l4-4a4.24 4.24 0 0 0-6-6l-2 2M14 10a4 4 0 0 0-6 0l-4 4a4.24 4.24 0 0 0 6 6l2-2',
  download: 'M12 3v12m-5-5 5 5 5-5M4 15v5h16v-5',
  locate: 'M10 19H3V5h7l2 3h9v3M3 10h10M20 16a4 4 0 1 1-8 0 4 4 0 1 1 8 0M19 19l3 3',
  report: 'M5 3h9l5 5v13H5zM14 3v5h5M9 17v-3m3 3v-6m3 6v-4',
  priority: 'M5 4h14M6 13l6-6 6 6M12 7v14',
  related: 'M17 10a7 7 0 1 1-14 0 7 7 0 1 1 14 0M15 15l6 6',
  copy: 'M8 8h12v13H8zM4 16V3h12v2', archive: 'M3 4h18v5H3zM5 9v11h14V9M10 13h4',
  remove: 'M4 6h16M4 11h11M4 16h5M13 18h8', delete: 'M4 7h16M9 7V4h6v3m3 0-1 13H7L6 7m4 4v5m4-5v5',
};
function menuButton(label, action, disabled = false, parent = taskMenu.firstElementChild, graphic = '') {
  const button = document.createElement('button');
  button.type = 'button';
  button.setAttribute('role', 'menuitem');
  button.tabIndex = -1;
  const text = document.createElement('span');
  text.className = 'task-menu-label';
  text.textContent = label;
  if (graphic) {
    const glyph = icon(graphic);
    glyph.classList.add('task-menu-icon');
    if (graphic === 'delete') button.classList.add('destructive');
    button.append(glyph);
  }
  button.append(text);
  button.disabled = disabled;
  if (action != null) button.onclick = () => runMenuAction(action);
  parent.append(button);
  return button;
}
function dismissSubmenu() {
  const panel = taskMenu.querySelector('.task-submenu:not([hidden])');
  if (!panel) return;
  panel.hidden = true;
  panel.style.maxWidth = '';
  panel.style.right = '';
  panel.trigger.setAttribute('aria-expanded', 'false');
  return panel.trigger;
}
function taskMenuItems(panel) {
  return [...panel.querySelectorAll(':scope > button:not(:disabled, [hidden])')];
}
const taskMenuInset = 4;
function positionTaskPanel(panel, x, y, upFrom) {
  const { offsetWidth: width, offsetHeight: height } = panel;
  if (upFrom !== undefined && y + height > innerHeight - taskMenuInset) y = upFrom - height;
  panel.style.left = Math.max(taskMenuInset, Math.min(x, innerWidth - width - taskMenuInset)) + 'px';
  panel.style.top = Math.max(taskMenuInset, Math.min(y, innerHeight - height - taskMenuInset)) + 'px';
}
function placePointerTaskMenu(panel, x, y) {
  const { offsetWidth: width, offsetHeight: height } = panel;
  const left = x + width > innerWidth - taskMenuInset ? x - width : x;
  const top = y + height > innerHeight - taskMenuInset ? y - height : y;
  positionTaskPanel(panel, left, top);
}

function menuGroup(label, graphic, trigger) {
  const parent = taskMenu.firstElementChild;
  trigger ??= menuButton(label, null, false, parent, graphic);
  const panel = document.createElement('div');
  panel.className = 'popover task-menu-panel task-submenu';
  panel.setAttribute('role', 'menu');
  panel.setAttribute('aria-label', label);
  panel.hidden = true;
  panel.trigger = trigger;
  trigger.submenu = panel;
  taskMenu.append(panel);
  trigger.setAttribute('aria-haspopup', 'menu');
  trigger.setAttribute('aria-expanded', 'false');
  function expand(focus) {
    if (panel.hidden) {
      dismissSubmenu();
      const rowBounds = trigger.getBoundingClientRect();
      const bounds = parent.getBoundingClientRect();
      panel.hidden = false;
      trigger.setAttribute('aria-expanded', 'true');
      const leftSpace = bounds.left - taskMenuInset;
      const rightSpace = innerWidth - taskMenuInset - bounds.right;
      // 右侧放不下时用左侧；两边都不够宽时在较宽的一侧折行，保留主菜单。
      const openLeft = panel.offsetWidth > rightSpace && leftSpace > rightSpace;
      panel.style.maxWidth = Math.min(248, openLeft ? leftSpace : rightSpace) + 'px';
      positionTaskPanel(panel, openLeft ? bounds.left - panel.offsetWidth : bounds.right, rowBounds.top);
      if (openLeft) {
        // 异步更新菜单文案时仍紧贴主菜单，鼠标可以直接移入。
        panel.style.left = '';
        panel.style.right = innerWidth - bounds.left + 'px';
      }
    }
    if (focus) (taskMenuItems(panel)[0] || panel).focus({ preventScroll: true });
  }
  trigger.onpointerenter = () => expand(false);
  trigger.onclick = () => expand(true);
  trigger.onkeydown = event => {
    if (event.key !== 'ArrowRight') return;
    event.preventDefault();
    expand(true);
  };
  return panel;
}
function taskMenuSeparator() {
  const separator = document.createElement('hr');
  separator.setAttribute('role', 'separator');
  taskMenu.firstElementChild.append(separator);
}
taskMenu.addEventListener('pointerover', event => {
  const item = event.target.closest('button');
  if (item?.parentElement === taskMenu.firstElementChild && !item.hasAttribute('aria-haspopup')) dismissSubmenu();
});
taskMenu.addEventListener('keydown', event => {
  const panel = event.target.closest('.task-menu-panel');
  if (event.key === 'Escape' || event.key === 'ArrowLeft' && panel?.classList.contains('task-submenu')) {
    event.preventDefault();
    event.stopPropagation();
    const trigger = dismissSubmenu();
    if (trigger) trigger.focus(); else closeTaskMenu();
    return;
  }
  if (event.key === 'Tab') { closeTaskMenu(); return; }
  if (!panel || !['ArrowDown', 'ArrowUp', 'Home', 'End'].includes(event.key)) return;
  const items = taskMenuItems(panel);
  const index = items.indexOf(document.activeElement);
  const next = event.key === 'Home' ? 0 : event.key === 'End' ? items.length - 1 :
    (index + (event.key === 'ArrowDown' ? 1 : -1) + items.length) % items.length;
  event.preventDefault();
  if (panel === taskMenu.firstElementChild) dismissSubmenu();
  items[next]?.focus();
});
