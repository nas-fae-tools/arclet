const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;
const button = document.querySelector('button');
const staticFeedback = matchMedia('(prefers-reduced-motion: reduce), (forced-colors: active)');
const reportError = error => invoke('ball_operation_error', { message: String(error) }).catch(console.error);
let movement = Promise.resolve(), response;
const shape = button.querySelector('.cloud-shape');
function stopResponse() {
  response?.cancel();
  response = null;
}
listen('ball-cloud-motion', ({ payload }) => {
  if (payload.kind === 'clear' || payload.kind === 'fade') stopResponse();
  if (payload.kind !== 'start' || staticFeedback.matches) return;
  stopResponse();
  const { absorbStart, absorbDuration, durationScale } = cloudMotion;
  // 使用合成器播放吸收形变，透明浮层覆盖云朵时也能按原时间轴完成。
  response = shape.animate([
    { transform: 'scale(1)' },
    { transform: 'scale(1.085)' },
    { transform: 'scale(1)' },
  ], {
    delay: absorbStart * durationScale,
    duration: absorbDuration * durationScale,
    easing: 'ease-in-out',
  });
  response.startTime = payload.start - performance.timeOrigin;
}).catch(reportError);
function pointerAction(action) {
  movement = movement
    .then(() => invoke('ball_cloud_action', { action, motion: !staticFeedback.matches }))
    .catch(reportError);
}
button.onpointerenter = event => {
  if (event.pointerType === 'mouse') pointerAction('enter');
};
button.onpointerleave = () => pointerAction('leave');
staticFeedback.addEventListener('change', () => {
  if (staticFeedback.matches) {
    stopResponse();
    pointerAction('clear-motion');
  }
});
button.onclick = () => invoke('ball_cloud_action', { action: 'open' }).catch(reportError);
