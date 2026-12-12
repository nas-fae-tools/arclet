'use strict';

const toastDurations = { success: 2000, info: 3000, error: 5000, progress: 0 };

function bindToast(popup) {
  let timer;
  const caption = popup.querySelector('.toast-message');
  function hide() {
    clearTimeout(timer);
    popup.hidePopover();
  }
  function show(message, kind = 'info') {
    clearTimeout(timer);
    caption.textContent = String(message);
    popup.dataset.kind = kind;
    if (!popup.matches(':popover-open')) popup.showPopover();
    const duration = toastDurations[kind];
    if (duration) timer = setTimeout(hide, duration);
  }
  popup.querySelector('.toast-dismiss')?.addEventListener('click', hide);
  document.addEventListener('keydown', event => {
    if (event.key !== 'Escape' || event.defaultPrevented || event.isComposing || !popup.matches(':popover-open')
        || document.querySelector('dialog[open], [role="menu"]:popover-open, #task-menu:not([hidden]), #monitor-menu:not([hidden])')) return;
    event.preventDefault();
    hide();
  });
  // 确认窗口接管注意力时，不在遮罩后残留前一个操作的提示。
  document.addEventListener('beforetoggle', event => {
    if (event.target instanceof HTMLDialogElement && event.newState === 'open') hide();
  }, true);
  return { show, hide };
}
