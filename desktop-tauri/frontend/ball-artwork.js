'use strict';

// 所有形态共用 idle 首帧。淡入两张预乘图像时使用相加合成，避免中间帧变暗。
const ball = document.querySelector('#ball');
const canvas = document.querySelector('canvas');
const ctx = canvas.getContext('2d');
const reduced = matchMedia('(prefers-reduced-motion: reduce)');
const series = { idle: ['idle'], update: ['idle', 'update-ready'], work: frames('working', 7), paused: frames('sleeping', 4), warning: frames('warning', 5), drop: frames('receiving', 3), download: frames('receiving', 3), offline: frames('offline', 4), reception: frames('reception', 4), information: frames('information', 4) };
function frames(name, count) {
  return ['idle', ...Array.from({ length: count }, (_, i) => name + '-0' + (i + 1))];
}
let images = {};
let themeGeneration = 0;
let requestedArtwork = "";
for (const key of new Set([...Object.values(series).flat(), 'blink', 'wink'])) {
  const image = new Image();
  images[key] = image;
  image.src = 'assets/floating-ball/' + key + '.png';
  image.onload = schedule;
}

window.addEventListener('theme-artwork', ({detail}) => {
  const keys = Object.keys(images);
  const identity = detail.sources('idle');
  if (requestedArtwork === identity) return;
  requestedArtwork = identity;
  const generation = ++themeGeneration;
  function load(resolvePath) {
    return Promise.all(keys.map(key => new Promise((resolve, reject) => {
      const image = new Image();
      image.onload = () => resolve([key, image]);
      image.onerror = reject;
      image.src = ['offline', 'reception', 'information', 'update-ready'].some(state => key.startsWith(state))
        ? 'assets/floating-ball/' + key + '.png' : resolvePath(key);
    })));
  }
  load(detail.sources).catch(() => load(key => 'assets/floating-ball/' + key + '.png')).then(entries => {
    if (generation !== themeGeneration) return;
    images = Object.fromEntries(entries);
    transition = null;
    frameProgress = 1;
    schedule();
  }).catch(() => {});
});
let visible = false, hover = false, pressed = false, frozen = false, warning = false;
let requested = 'idle', running = false, transition = null, animation = 0, lastFrame = 0;
let previous = 'idle', frameProgress = 1, light = 0, warningAge = Infinity, downloadProgress = null;
let idleTimer = 0, expressionTimer = 0, expression = '';
const snapshot = document.createElement('canvas');
snapshot.width = snapshot.height = canvas.width;

function idleExpression() {
  clearTimeout(idleTimer);
  if (!visible || requested !== 'idle' || reduced.matches || hover || pressed) return;
  idleTimer = setTimeout(() => {
    expression = Math.random() < .65 ? 'blink' : 'wink';
    schedule();
    expressionTimer = setTimeout(() => { expression = ''; schedule(); idleExpression(); }, 180);
  }, 5000 + Math.random() * 7000);
}
function schedule() {
  if (visible && !animation) animation = requestAnimationFrame(draw);
}
function setArtwork(state, isRunning, hasWarning, progress = null) {
  downloadProgress = progress;
  running = isRunning;
  warning = hasWarning;
  if (state !== requested) {
    expression = '';
    clearTimeout(expressionTimer);
    if (state === 'warning') warningAge = 0;
    const reversed = transition && transition.shape === state && transition.to === 0;
    if (!visible || reduced.matches) {
      transition = null;
      frameProgress = 1;
    } else if (reversed) {
      transition.to = 1;
    } else if (state === 'idle') {
      if (transition) transition.to = 0;
      else transition = { shape: requested, to: 0 };
    } else {
      const normal = previous === 'idle' && !transition;
      const copy = snapshot.getContext('2d');
      copy.clearRect(0, 0, snapshot.width, snapshot.height);
      copy.drawImage(canvas, 0, 0);
      frameProgress = normal ? 0 : .46;
      transition = { shape: state, to: 1, bridge: !normal };
    }
    requested = state;
    idleExpression();
  }
  ball.dataset.state = state;
  schedule();
}
function setArtworkVisible(show) {
  visible = show;
  if (!show) {
    cancelAnimationFrame(animation);
    animation = 0;
    transition = null;
    frameProgress = 1;
    lastFrame = 0;
    expression = '';
    clearTimeout(expressionTimer);
  }
  idleExpression();
  schedule();
}
function drawImage(image, opacity = 1) {
  if (image?.complete && image.naturalWidth || image === snapshot) {
    ctx.globalAlpha = opacity;
    if (image === snapshot) ctx.drawImage(image, 0, 0, 64, 64);
    else ctx.drawImage(image, 3, 3, 58, 58);
  }
}
function draw(now) {
  animation = 0;
  if (!visible) return;
  const dt = lastFrame ? Math.min(now - lastFrame, 50) : 0;
  lastFrame = now;
  if (transition && !frozen && !pressed) {
    const duration = (series[transition.shape].length - 1) * 80;
    const sign = transition.to === 1 ? 1 : -1;
    frameProgress = Math.min(1, Math.max(0, frameProgress + sign * (reduced.matches ? 1 : dt / duration)));
    if (frameProgress === transition.to) {
      previous = requested;
      transition = null;
    }
  }
  if (!frozen && !pressed && !reduced.matches) {
    if (requested === 'warning') warningAge += dt;
    if (requested === 'work' || requested === 'drop' || requested === 'download') light += dt / (requested === 'work' ? running ? 2200 : 4400 : 1200);
  }
  ctx.setTransform(canvas.width / 64, 0, 0, canvas.height / 64, 0, 0);
  ctx.clearRect(0, 0, 64, 64);
  ctx.save();
  const breathe = requested === 'warning' && warningAge < 900 && !reduced.matches ? .035 * Math.sin(warningAge / 900 * 4 * Math.PI) : 0;
  const scale = pressed && !reduced.matches ? .96 : 1 + breathe;
  if (pressed || hover || requested === 'drop') {
    ctx.strokeStyle = requested === 'warning' ? 'rgb(246 158 48 / 63%)' : 'rgb(33 211 195 / 63%)';
    ctx.lineWidth = 1.4;
    ctx.beginPath();
    ctx.ellipse(32, 32, 28, 27, 0, 0, 2 * Math.PI);
    ctx.stroke();
  }
  ctx.translate(32, 32);
  ctx.scale(scale, scale);
  ctx.translate(-32, -32);
  ctx.globalCompositeOperation = 'lighter';
  if (transition) {
    const keys = series[transition.shape];
    const frame = frameProgress * (keys.length - 1);
    const floor = Math.floor(frame);
    const fraction = frame - floor;
    const bridge = transition.bridge ? Math.min(1, Math.max(0, (frameProgress - .46) / .22)) : 1;
    if (bridge < 1) drawImage(snapshot, 1 - bridge);
    drawImage(images[keys[floor]], (1 - fraction) * bridge);
    if (fraction) drawImage(images[keys[floor + 1]], fraction * bridge);
  } else {
    previous = requested;
    const key = requested === 'idle' && (expression || (hover && !reduced.matches ? 'wink' : ''));
    drawImage(images[key || series[requested].at(-1)]);
  }
  ctx.restore();
  if (requested === 'information') {
    ctx.save();
    ctx.strokeStyle = 'rgb(78 46 6)';
    ctx.lineWidth = 2.4;
    ctx.lineCap = 'round';
    ctx.beginPath();
    ctx.moveTo(32, 28); ctx.lineTo(32, 28.2);
    ctx.moveTo(32, 34); ctx.lineTo(32, 41);
    ctx.stroke();
    ctx.restore();
  }
  if (!transition && (requested === 'work' || requested === 'drop')) drawLight();
  if (requested === 'download') drawDownload();
  if (warning && requested === 'drop') {
    ctx.fillStyle = '#ec791e';
    ctx.beginPath(); ctx.arc(52, 13, 4, 0, 2 * Math.PI); ctx.fill();
  }
  if (!frozen && !pressed && !reduced.matches && (transition || requested === 'work' || requested === 'drop' || requested === 'download' || requested === 'warning' && warningAge < 900)) schedule();
  else lastFrame = 0;
}
function drawLight() {
  const phase = light % 1;
  ctx.save();
  ctx.strokeStyle = '#7feaff';
  ctx.lineWidth = 1.3;
  ctx.lineCap = ctx.lineJoin = 'round';
  ctx.shadowColor = '#57dbff';
  ctx.shadowBlur = 3;
  ctx.beginPath();
  if (requested === 'work') {
    ctx.ellipse(32, 33, 12, 9, -.24, phase * Math.PI * 2, phase * Math.PI * 2 + .75);
  } else {
    const y = 25 + phase * 5;
    ctx.globalAlpha = 1 - phase * .75;
    ctx.moveTo(32, y); ctx.lineTo(32, y + 9);
    ctx.moveTo(28, y + 5); ctx.lineTo(32, y + 9); ctx.lineTo(36, y + 5);
  }
  ctx.stroke();
  ctx.restore();
}
// 下载形态沿用 WinUI 的接收舱帧和独立进度环，未知长度时绘制循环弧。
function drawDownload() {
  const phase = reduced.matches ? 0 : light % 1;
  const start = -Math.PI / 2;
  const circle = 2 * Math.PI;
  ctx.save();
  ctx.lineWidth = 2.2;
  ctx.lineCap = ctx.lineJoin = 'round';
  ctx.strokeStyle = '#57dbff46';
  ctx.beginPath();
  ctx.arc(32, 32, 26, start, start + circle);
  ctx.stroke();
  const sweep = downloadProgress === null ? circle * 2 / 9 : downloadProgress * circle;
  const offset = downloadProgress === null ? phase * circle : 0;
  if (sweep > 0) {
    ctx.strokeStyle = '#57dbff';
    ctx.beginPath();
    ctx.arc(32, 32, 26, start + offset, start + offset + sweep);
    ctx.stroke();
  }
  ctx.strokeStyle = '#fff';
  ctx.lineWidth = 1.9;
  ctx.beginPath();
  ctx.moveTo(27, 33);
  ctx.bezierCurveTo(20, 33, 20, 25, 27, 25);
  ctx.bezierCurveTo(27, 19, 37, 18, 39, 25);
  ctx.bezierCurveTo(45, 25, 45, 33, 38, 33);
  ctx.lineTo(36, 33);
  const y = Math.sin(phase * circle) * 1.5;
  ctx.moveTo(32, 31 + y);
  ctx.lineTo(32, 43 + y);
  ctx.moveTo(27, 38 + y);
  ctx.lineTo(32, 43 + y);
  ctx.lineTo(37, 38 + y);
  ctx.stroke();
  ctx.restore();
}
reduced.addEventListener('change', () => {
  transition = null;
  frameProgress = 1;
  idleExpression();
  schedule();
});
