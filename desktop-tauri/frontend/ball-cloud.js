const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;
const button = document.querySelector('button');
const reportError = error => invoke('ball_operation_error', { message: String(error) }).catch(console.error);
let movement = Promise.resolve();
// Win32 无激活显隐不会可靠地触发页面 visibilitychange。
listen('ball-cloud-visibility', ({ payload }) => {
  document.body.classList.toggle('active', payload);
}).catch(reportError);
function pointerAction(action) {
  movement = movement
    .then(() => invoke('ball_cloud_action', { action }))
    .catch(reportError);
}
button.onpointerenter = event => {
  if (event.pointerType === 'mouse') pointerAction('enter');
};
button.onpointerleave = () => pointerAction('leave');
button.onclick = () => invoke('ball_cloud_action', { action: 'open' }).catch(reportError);
