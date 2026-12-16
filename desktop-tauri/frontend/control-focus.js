'use strict';

// 操作返回后保留 DOM 焦点供键盘续接，焦点标记只在键盘导航时出现。
const keyboardNavigation = 'data-keyboard-navigation';
const navigationKeys = new Set(['Tab', 'ArrowUp', 'ArrowDown', 'ArrowLeft', 'ArrowRight', 'Home', 'End', 'Enter', ' ', 'Escape', 'ContextMenu', 'F10']);
document.addEventListener('keydown', event => {
  if (!event.isComposing && navigationKeys.has(event.key)) document.documentElement.setAttribute(keyboardNavigation, '');
}, true);
// 键盘激活按钮也会派发 click，只有真实指针操作才收起焦点标记。
document.addEventListener('pointerdown', () => document.documentElement.removeAttribute(keyboardNavigation), true);
