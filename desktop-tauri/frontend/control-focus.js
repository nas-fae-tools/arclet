'use strict';

// 操作返回后保留 DOM 焦点供键盘续接，焦点标记只在键盘导航时出现。
const keyboardNavigation = 'data-keyboard-navigation';
const navigationKeys = new Set(['Tab', 'ArrowUp', 'ArrowDown', 'ArrowLeft', 'ArrowRight', 'Home', 'End']);
document.addEventListener('keydown', event => {
  if (navigationKeys.has(event.key)) document.documentElement.setAttribute(keyboardNavigation, '');
  else if (['Enter', ' ', 'Escape'].includes(event.key)) document.documentElement.removeAttribute(keyboardNavigation);
}, true);
for (const type of ['pointerdown', 'click']) {
  document.addEventListener(type, () => document.documentElement.removeAttribute(keyboardNavigation), true);
}
