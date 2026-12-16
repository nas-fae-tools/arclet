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
// Win32 无激活显隐不会可靠地触发页面 visibilitychange。
listen('ball-cloud-visibility', ({ payload }) => {
  document.body.classList.toggle('active', payload);
  if (!payload) stopResponse();
}).catch(reportError);
listen('ball-cloud-motion', ({ payload }) => {
  if (payload.kind === 'clear') stopResponse();
  if (payload.kind !== 'start' || staticFeedback.matches) return;
  stopResponse();
  const { absorbStart, absorbDuration, durationScale, cycleDuration } = cloudMotion;
  const offset = time => time * durationScale / cycleDuration;
  // 合成器按完整周期重复，只在光片抵达时播放吸收形变。
  response = shape.animate([
    { transform: 'scale(1)', offset: 0 },
    { transform: 'scale(1)', offset: offset(absorbStart), easing: 'ease-in' },
    { transform: 'scale(1.085)', offset: offset(absorbStart + absorbDuration / 2), easing: 'ease-out' },
    { transform: 'scale(1)', offset: offset(absorbStart + absorbDuration) },
    { transform: 'scale(1)', offset: 1 },
  ], { duration: cycleDuration, iterations: Infinity });
  response.startTime = payload.start - performance.timeOrigin;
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
staticFeedback.addEventListener('change', () => {
  if (staticFeedback.matches) {
    stopResponse();
    pointerAction('clear-motion');
  }
});
button.onclick = () => invoke('ball_cloud_action', { action: 'open' }).catch(reportError);
