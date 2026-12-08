const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;
const canvas = document.querySelector('canvas');
const ctx = canvas.getContext('2d');
const label = document.querySelector('.cloud-label');
const staticFeedback = matchMedia('(prefers-reduced-motion: reduce), (forced-colors: active)');
let frame = 0, firstFade = null, geometry = null;

function clear() {
  cancelAnimationFrame(frame);
  frame = 0;
  firstFade = null;
  geometry = null;
  ctx.resetTransform();
  ctx.clearRect(0, 0, canvas.width, canvas.height);
}

function draw(now) {
  const state = cloudMotion.sample(geometry.start, firstFade, performance.timeOrigin + now);
  if (!state) return clear();
  const width = innerWidth, height = innerHeight, scale = devicePixelRatio;
  if (canvas.width !== Math.round(width * scale) || canvas.height !== Math.round(height * scale)) {
    canvas.width = Math.round(width * scale);
    canvas.height = Math.round(height * scale);
  }
  ctx.setTransform(scale, 0, 0, scale, 0, 0);
  ctx.clearRect(0, 0, width, height);

  // 从云朵朝向球体的一边出发，屏幕边缘翻转时保持传输方向正确。
  const [dirX, dirY] = geometry.direction;
  const fromX = geometry.from[0] * width + dirX * 16;
  const fromY = geometry.from[1] * height + dirY * 11;
  const ballX = geometry.to[0] * width;
  const ballY = geometry.to[1] * height;
  if (state.cloudLight > 0) {
    const glow = ctx.createRadialGradient(fromX, fromY, 0, fromX, fromY, 12);
    glow.addColorStop(0, '#ffffffd9');
    glow.addColorStop(.47, '#82c9ff95');
    glow.addColorStop(1, '#82c9ff00');
    ctx.globalAlpha = state.cloudLight * state.opacity;
    ctx.fillStyle = glow;
    ctx.fillRect(fromX - 12, fromY - 12, 24, 24);
  }
  if (state.absorbProgress > 0 && state.absorbProgress < 1) {
    // 末段光片缩成一束，从靠近球体的云边钻入云心。
    const progress = state.absorbProgress;
    ctx.save();
    ctx.translate(fromX - dirX * progress * 15, fromY - dirY * progress * 11);
    ctx.rotate(Math.atan2(dirY, dirX) + Math.PI / 2);
    ctx.globalAlpha = (1 - progress) * state.opacity;
    ctx.shadowColor = '#53aaff';
    ctx.shadowBlur = 7;
    ctx.fillStyle = '#fff';
    const half = 10 * (1 - progress) + 1;
    ctx.fillRect(-half, -1.7, half * 2, 3.4);
    ctx.restore();
  }
  if (state.time < cloudMotion.downlinkEnd) {
    const longAxis = Math.atan2(dirY, dirX) + Math.PI / 2;
    for (let index = 0; index < 7; index++) {
      const rank = state.descending ? index : 6 - index;
      const distanceFromLead = state.step - rank;
      // 保留整列轮廓，让高亮逐级通过。在浅色桌面上也看得见每一级。
      const active = distanceFromLead >= 0 && distanceFromLead < 1;
      const lit = state.descending ? distanceFromLead < 0 : distanceFromLead >= 0;
      const position = (index + 1) / 8;
      const length = 28 - 14 * position;
      ctx.save();
      ctx.translate(fromX + (ballX - fromX) * position, fromY + (ballY - fromY) * position);
      ctx.rotate(longAxis);
      ctx.globalAlpha = (active ? 1 : lit ? .94 : .45) * state.opacity;
      ctx.fillStyle = '#fff';
      ctx.shadowColor = '#20314c80';
      ctx.shadowBlur = active ? 4 : 2.5;
      ctx.shadowOffsetY = .65;
      ctx.fillRect(-length / 2, -2.05, length, 4.1);
      ctx.restore();
    }
  }
  frame = requestAnimationFrame(draw);
}

staticFeedback.addEventListener('change', clear);
listen('ball-cloud-motion', ({ payload }) => {
  if (payload.kind === 'label') {
    label.hidden = !payload.position;
    if (payload.position) {
      label.style.left = payload.position[0] * 100 + '%';
      label.style.top = payload.position[1] * 100 + '%';
    }
  } else if (payload.kind === 'clear') {
    if (payload.dismiss) label.hidden = true;
    clear();
  } else if (payload.kind === 'fade') {
    label.hidden = true;
    if (geometry) firstFade ??= payload.time;
  } else if (payload.kind === 'start' && !staticFeedback.matches) {
    clear();
    geometry = payload;
    frame = requestAnimationFrame(draw);
  }
}).then(() => invoke('appearance_ready', { color: null })).catch(console.error);
