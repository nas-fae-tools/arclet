'use strict';
function mountDirectoryMenu(button, menu, options) {
  const isOpen = () => menu.matches(':popover-open');
  function close(restoreFocus = false) {
    if (!isOpen()) return;
    menu.hidePopover();
    if (restoreFocus) button.focus({ preventScroll: true });
  }
  function item(label, action, checked = null) {
    const entry = document.createElement('button');
    entry.type = 'button';
    entry.tabIndex = -1;
    entry.setAttribute('role', checked === null ? 'menuitem' : 'menuitemradio');
    if (checked !== null) entry.setAttribute('aria-checked', String(checked));
    const mark = document.createElement('span');
    mark.className = 'cloud-directory-mark';
    mark.setAttribute('aria-hidden', 'true');
    mark.textContent = checked === null ? '+' : checked ? '✓' : '';
    const path = document.createElement('span');
    path.className = 'cloud-directory-path';
    path.textContent = entry.dataset.hint = entry.title = label;
    entry.append(mark, path);
    entry.onclick = () => { close(true); action(); };
    return entry;
  }
  function open(last = false) {
    const { roots, active } = options.directories();
    const items = roots.map(path => {
      const checked = path.toLowerCase() === active?.toLowerCase();
      return item(path, () => { if (!checked) options.select(path); }, checked);
    });
    menu.replaceChildren(...items);
    if (options.add) {
      if (items.length) {
        const divider = document.createElement('hr');
        divider.setAttribute('role', 'separator');
        menu.append(divider);
      }
      const add = item('添加下载与监控目录…', options.add);
      items.push(add);
      menu.append(add);
    } else if (!items.length) {
      const empty = document.createElement('div');
      empty.className = 'cloud-directory-empty';
      empty.textContent = '请在设置的「目录管理」中添加监控目录。';
      menu.append(empty);
    }
    menu.showPopover({ source: button });
    const anchor = button.getBoundingClientRect();
    const { width } = menu.getBoundingClientRect();
    const below = innerHeight - anchor.bottom - 8;
    const above = anchor.top - 8;
    const openAbove = menu.scrollHeight > below && above > below;
    const left = options.alignStart ? anchor.left : anchor.right - width;
    // 顶层弹层避开滚动区裁剪，菜单高度不参与窗口布局。
    menu.style.left = Math.max(8, Math.min(left, innerWidth - width - 8)) + 'px';
    menu.style.top = openAbove ? 'auto' : anchor.bottom + 4 + 'px';
    menu.style.bottom = openAbove ? innerHeight - anchor.top + 4 + 'px' : 'auto';
    menu.style.maxHeight = Math.max(0, openAbove ? above : below) + 'px';
    const focused = last ? items.at(-1) : items.find(item => item.getAttribute('aria-checked') === 'true') || items[0];
    (focused || menu).focus();
  }
  button.onclick = event => {
    event.preventDefault();
    if (isOpen()) close(true);
    else open();
  };
  button.onkeydown = event => {
    if (!['ArrowDown', 'ArrowUp'].includes(event.key)) return;
    event.preventDefault();
    if (!isOpen()) open(event.key === 'ArrowUp');
  };
  menu.addEventListener('toggle', () => button.setAttribute('aria-expanded', String(isOpen())));
  menu.onkeydown = event => {
    if (event.key === 'Enter' || event.key === ' ') {
      event.preventDefault();
      if (!event.repeat && event.target instanceof HTMLButtonElement) event.target.click();
      return;
    }
    if (event.key === 'Escape' || event.key === 'Tab') {
      if (event.key === 'Escape') event.preventDefault();
      close(true);
      return;
    }
    if (!['ArrowDown', 'ArrowUp', 'Home', 'End'].includes(event.key)) return;
    event.preventDefault();
    const items = [...menu.querySelectorAll('button')];
    if (event.key === 'Home') items[0]?.focus();
    else if (event.key === 'End') items.at(-1)?.focus();
    else {
      const index = items.indexOf(document.activeElement);
      const direction = event.key === 'ArrowDown' ? 1 : -1;
      items[(index + items.length + direction) % items.length]?.focus();
    }
  };
  window.addEventListener('resize', () => close(true));
  return { close };
}
