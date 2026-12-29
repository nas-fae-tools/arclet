'use strict';

// 每个窗口只保留一个提示浮层。事件委托兼容增量刷新的任务行和目录行。
function bindHints(hint) {
  let owner, timer;
  function close() {
    clearTimeout(timer);
    if (owner?.getAttribute('aria-describedby') === hint.id) owner.removeAttribute('aria-describedby');
    owner = null;
    hint.hidePopover();
  }
  function show(target, delay) {
    close();
    if (!target) return;
    const label = target.labels?.[0];
    if (!target.dataset.hint && !label?.dataset.hint) return;
    owner = target;
    timer = setTimeout(() => {
      const menu = document.querySelector('[role=menu]:popover-open, #task-menu:not([hidden])');
      if (!target.getClientRects().length || target.matches('[aria-expanded=true],input[type=search]:focus') || (menu && !menu.contains(target)) ||
          document.querySelector('dialog[open], #monitor-menu:not([hidden])')) return;
      const text = target.matches('.task-name,.task-customer') ? target : (label || target).querySelector('.theme-name,.cloud-directory-path,.cloud-log-name');
      const measured = text?.matches('.task-name') && text.firstElementChild || text;
      if (measured && measured.scrollWidth <= measured.clientWidth) return;
      hint.textContent = target.dataset.hint || label?.dataset.hint || '';
      if (!hint.textContent) return;
      if (!target.hasAttribute('aria-describedby')) target.setAttribute('aria-describedby', hint.id);
      hint.showPopover();
      // 优先避开整张目录菜单，小窗放不下时至少避开当前项。
      const panel = target.closest('[role=menu]')?.getBoundingClientRect();
      const bounds = panel && Math.max(panel.top, innerHeight - panel.bottom) >= hint.offsetHeight + 9
        ? panel : target.getBoundingClientRect();
      hint.style.left = Math.max(8, Math.min(bounds.left, innerWidth - hint.offsetWidth - 8)) + 'px';
      const below = bounds.bottom + hint.offsetHeight + 4 <= innerHeight - 5;
      hint.style.top = Math.max(5, below ? bounds.bottom + 4 : bounds.top - hint.offsetHeight - 4) + 'px';
    }, delay);
  }
  document.addEventListener('pointerover', event => {
    const target = event.target.closest('[data-hint]');
    if (!event.buttons && target && !target.contains(event.relatedTarget)) show(target, 250);
  });
  document.addEventListener('pointerout', event => {
    if (owner?.contains(event.target) && !owner.contains(event.relatedTarget)) close();
  });
  document.addEventListener('focusin', ({target}) => {
    // 鼠标按下也会触发 focusin，此时不重新弹出刚收起的提示。
    if (target instanceof HTMLElement && target.matches(':focus-visible')) show(target, 0);
  });
  document.addEventListener('focusout', close);
  document.addEventListener('beforetoggle', event => {
    if (event.target.matches('dialog,[role=menu]')) close();
  }, true);
  document.addEventListener('pointerdown', close, true);
  document.addEventListener('scroll', close, true);
  window.addEventListener('resize', close);
  window.addEventListener('blur', close);
  document.addEventListener('keydown', event => {
    if (event.key === 'Escape' && !event.isComposing && !event.defaultPrevented && hint.matches(':popover-open') &&
        !document.querySelector('dialog[open], [role=menu]:popover-open')) {
      event.preventDefault();
      close();
    }
  });
  return {close, get owner() { return owner; }};
}
