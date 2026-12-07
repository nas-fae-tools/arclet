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
    if (!popup.matches(':popover-open')) popup.showPopover();
    const duration = toastDurations[kind];
    if (duration) timer = setTimeout(hide, duration);
  }
  popup.querySelector('.toast-dismiss')?.addEventListener('click', hide);
  return { show, hide };
}
