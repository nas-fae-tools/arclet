'use strict';

// 所有形态共用 idle 首帧。淡入两张预乘图像时使用相加合成，避免中间帧变暗。
const ball = document.querySelector('#ball');
const canvas = document.querySelector('canvas');
const ctx = canvas.getContext('2d');
const reduced = matchMedia('(prefers-reduced-motion: reduce), (forced-colors: active)');
const series = { idle: ['idle'], initializing: ['idle'], authorization: ['idle'], complete: ['idle'], update: ['idle', 'update-ready'], work: frames('working', 7), paused: frames('sleeping', 4), warning: frames('warning', 5), drop: frames('receiving', 3), download: frames('receiving', 3), offline: frames('offline', 4), reception: frames('reception', 4), information: frames('information', 4) };
function frames(name, count) {
  return ['idle', ...Array.from({ length: count }, (_, i) => name + '-0' + (i + 1))];
}
let images = {};
const builtinSource = key => 'assets/floating-ball/' + key + '.webp';
let artworkSource = builtinSource;
let requestedArtwork = builtinSource('idle');
function loadFrame(key) {
  if (images[key]) return images[key];
  const image = new Image();
  images[key] = image;
  image.onload = () => { if (images[key] === image) schedule(); };
  image.onerror = () => {
    image.onerror = null;
    image.src = builtinSource(key);
  };
  image.src = artworkSource(key);
  return image;
}
const HOVER_ACTION_STATES = new Set(['idle', 'reception', 'information', 'update']);
const IDLE_ACTION_STATES = new Set(['idle', 'reception', 'information']);
const VISOR_PROFILES = new Set(['default', 'christmas', 'spring-festival']);
function prepareFrames(state) {
  for (const key of series[state]) loadFrame(key);
  if (HOVER_ACTION_STATES.has(state)) {
    loadFrame('idle');
    loadFrame('blink');
    loadFrame('wink');
    for (const key of series.reception) loadFrame(key);
  }
}
prepareFrames('idle');

const PROFILES = {
  default: {
    chassis: 'arclet',
    ring: 'rgb(33 211 195 / 63%)',
    lightStroke: '#7feaff',
    lightGlow: '#57dbff',
    waveTop: '#91e7ff9e',
    waveBottom: '#35a5ed40',
    waveEdge: '#b1f0ffe6',
    pulse: '#83ddff',
    ringTop: '#f2fcff',
    ringBottom: '#65caff',
    text: '#f1fbff',
    shellTop: '#f2f8ff', shellMid: '#aac3dd', shellBottom: '#4d6987',
    earLight: '#7bd9ff',
    eye: '#acebff', eyeGlow: '#37baff',
    core: '#dcfaff', dotA: '#e5faff', dotB: '#87d5ff', aura: '#a4e1ff',
  },
  christmas: {
    chassis: 'spirit',
    ring: 'rgb(245 208 118 / 82%)',
    lightStroke: '#a9f3e8',
    lightGlow: '#f6d27a',
    waveTop: '#9cefd9a6',
    waveBottom: '#e5616144',
    waveEdge: '#ffe7a6ee',
    pulse: '#96f0e0',
    ringTop: '#fff7e0',
    ringBottom: '#68dfbe',
    text: '#fffaf0',
    shellTop: '#fffaf5', shellMid: '#df9494', shellBottom: '#7e1f27',
    earLight: '#ffd978',
    eye: '#b2fff0', eyeGlow: '#59dfc5',
    core: '#fff5cf', dotA: '#fff3ce', dotB: '#7ee6cb', aura: '#f8d886',
  },
  'spring-festival': {
    chassis: 'spirit',
    ring: 'rgb(248 188 86 / 86%)',
    lightStroke: '#ffd36c',
    lightGlow: '#ff9638',
    waveTop: '#ffd978a6',
    waveBottom: '#d9382e44',
    waveEdge: '#fff0b2ee',
    pulse: '#ffc95c',
    ringTop: '#fff8dc',
    ringBottom: '#f29f38',
    text: '#fff8e8',
    shellTop: '#ffece0', shellMid: '#dc5b4d', shellBottom: '#8c1919',
    earLight: '#ffd670',
    eye: '#ffe29c', eyeGlow: '#f2a134',
    core: '#fff4c8', dotA: '#fff4cb', dotB: '#f2b14a', aura: '#ffc761',
  },
  'bamboo-shade': {
    chassis: 'spirit',
    ring: 'rgb(11 97 112 / 68%)',
    lightStroke: '#38c7b6',
    lightGlow: '#17a398',
    waveTop: '#4fd1c59e',
    waveBottom: '#0b617040',
    waveEdge: '#b8f5ec',
    pulse: '#45d4c2',
    ringTop: '#edfffa',
    ringBottom: '#26a69a',
    text: '#edfffa',
    core: '#a4f3e5', dotA: '#e2fff8', dotB: '#53cbb7', aura: '#2fb8a6',
  },
  'iris-mist': {
    chassis: 'spirit',
    ring: 'rgb(91 67 178 / 68%)',
    lightStroke: '#b794ff',
    lightGlow: '#7e5bef',
    waveTop: '#b794ff9e',
    waveBottom: '#5b43b240',
    waveEdge: '#e6dbff',
    pulse: '#a987ff',
    ringTop: '#f6f2ff',
    ringBottom: '#8c6df0',
    text: '#f8f5ff',
    core: '#dfd2ff', dotA: '#f4eeff', dotB: '#a484fa', aura: '#9070f2',
  },
  'pine-ink': {
    chassis: 'spirit',
    ring: 'rgb(122 224 232 / 66%)',
    lightStroke: '#7ae0e8',
    lightGlow: '#61e6b1',
    waveTop: '#7ae0e8a0',
    waveBottom: '#1c5a4f44',
    waveEdge: '#c8fbff',
    pulse: '#7ae0e8',
    ringTop: '#ebffff',
    ringBottom: '#5ad1be',
    text: '#eafffc',
    core: '#bffbf4', dotA: '#e9fffc', dotB: '#70e0c7', aura: '#6ad9cf',
  },
  'obsidian-gold': {
    chassis: 'spirit',
    ring: 'rgb(240 179 106 / 74%)',
    lightStroke: '#f5cb86',
    lightGlow: '#e59a38',
    waveTop: '#f0b36aa2',
    waveBottom: '#6b471444',
    waveEdge: '#ffe7be',
    pulse: '#f0b36a',
    ringTop: '#fff4df',
    ringBottom: '#e59c45',
    text: '#fff6e8',
    core: '#fde0aa', dotA: '#fff1d1', dotB: '#e8a852', aura: '#f0b36a',
  },
  custom: {
    chassis: 'spirit',
    ring: 'rgb(33 211 195 / 63%)',
    lightStroke: '#7feaff',
    lightGlow: '#57dbff',
    waveTop: '#91e7ff9e',
    waveBottom: '#35a5ed40',
    waveEdge: '#b1f0ffe6',
    pulse: '#83ddff',
    ringTop: '#f2fcff',
    ringBottom: '#65caff',
    text: '#f1fbff',
    core: '#dcfaff', dotA: '#e5faff', dotB: '#87d5ff', aura: '#a4e1ff',
  },
};
let currentProfile = 'default';
let customAccent = null;
function activeProfile() {
  const base = PROFILES[currentProfile] || PROFILES.default;
  if (currentProfile === 'custom' && customAccent) {
    return {
      ...base,
      ring: customAccent,
      lightStroke: customAccent,
      lightGlow: customAccent,
      waveTop: customAccent + 'a0',
      waveBottom: customAccent + '40',
      waveEdge: customAccent,
      pulse: customAccent,
      ringBottom: customAccent,
      core: customAccent,
      dotB: customAccent,
      aura: customAccent,
    };
  }
  return base;
}

window.addEventListener('theme-artwork', ({detail}) => {
  const identity = detail.sources('idle');
  const nextProfile = detail.profile || 'default';
  const nextAccent = detail.accent || null;
  if (requestedArtwork === identity && currentProfile === nextProfile && customAccent === nextAccent) return;
  const sourceChanged = requestedArtwork !== identity;
  requestedArtwork = identity;
  currentProfile = nextProfile;
  customAccent = nextAccent;
  if (sourceChanged) {
    artworkSource = detail.sources;
    images = {};
    prepareFrames(requested);
    transition = null;
    frameProgress = 1;
    if (hover && HOVER_ACTION_STATES.has(requested)) scheduleNextHoverAction(true);
    else idleExpression();
  }
  schedule();
});
let visible = false, hover = false, pressed = false, frozen = false, warning = false;
let requested = 'idle', running = false, transition = null, animation = 0, lastFrame = 0;
let previous = 'idle', frameProgress = 1, light = 0, warningAge = Infinity, transfer = null;
let informationAge = Infinity;
let idleTimer = 0, expressionTimer = 0, expression = '';
let hoverAmount = 0, hoverTiltAge = Infinity, hoverAction = null, hoverActionTimer = 0, lastHoverKind = '';
const HOVER_ACTIONS = {
  blink: { in: 65, hold: 115, out: 85, keys: base => [base, 'blink'] },
  wink: { in: 110, hold: 290, out: 140, keys: base => [base, 'wink'] },
  reception: { in: 200, hold: 600, out: 220, keys: () => series.reception },
  lookup: { in: 200, hold: 560, out: 220, keys: () => [...series.reception].reverse() },
};
const snapshot = document.createElement('canvas');
snapshot.width = snapshot.height = canvas.width;
const transferFrame = document.createElement('canvas');
transferFrame.width = transferFrame.height = canvas.width;
const transferContext = transferFrame.getContext('2d');

function hoverPool(greet = false) {
  if (requested === 'reception' || (requested === 'information' && !VISOR_PROFILES.has(currentProfile))) {
    return greet ? ['wink', 'lookup'] : ['wink', 'blink', 'lookup'];
  }
  return greet ? ['wink', 'reception'] : ['wink', 'blink', 'reception'];
}
function stopHoverAction(clearImmediately = false) {
  clearTimeout(hoverActionTimer);
  hoverActionTimer = 0;
  if (clearImmediately) {
    hoverAction = null;
  } else if (hoverAction && hoverAction.phase !== 'out') {
    hoverAction.phase = 'out';
    hoverAction.age = 0;
    hoverAction.from = hoverAction.progress;
  }
}
function startMicroAction(kind, source = 'hover') {
  const base = series[requested]?.at(-1) || 'idle';
  const keys = HOVER_ACTIONS[kind].keys(base);
  hoverAction = { kind, source, keys, phase: 'in', age: 0, progress: 0, from: 0 };
  expression = '';
  clearTimeout(expressionTimer);
  schedule();
}
function startHoverAction(greet = false) {
  clearTimeout(hoverActionTimer);
  hoverActionTimer = 0;
  if (!visible || !hover || !HOVER_ACTION_STATES.has(requested) || reduced.matches || pressed || frozen) return;
  const pool = hoverPool(greet).filter(kind => kind !== lastHoverKind);
  const candidates = pool.length ? pool : hoverPool(false);
  const kind = candidates[Math.floor(Math.random() * candidates.length)];
  lastHoverKind = kind;
  startMicroAction(kind, 'hover');
}
function scheduleNextHoverAction(immediate = false) {
  clearTimeout(hoverActionTimer);
  hoverActionTimer = 0;
  if (!visible || !hover || !HOVER_ACTION_STATES.has(requested) || reduced.matches || pressed || frozen) return;
  if (immediate) {
    startHoverAction(true);
    return;
  }
  hoverActionTimer = setTimeout(() => startHoverAction(false), 1800 + Math.random() * 1400);
}
function setHoverArtwork(entered) {
  hover = entered;
  ball.toggleAttribute('data-hover', entered);
  if (entered) {
    hoverTiltAge = reduced.matches ? Infinity : 0;
    clearTimeout(idleTimer);
    clearTimeout(expressionTimer);
    expression = '';
    if (HOVER_ACTION_STATES.has(requested) && !reduced.matches && !pressed && !frozen) {
      startHoverAction(true);
    }
  } else {
    hoverTiltAge = Infinity;
    if (hoverAction?.source === 'hover') stopHoverAction(reduced.matches);
    else clearTimeout(hoverActionTimer);
    idleExpression();
  }
  schedule();
}
function idleExpression() {
  clearTimeout(idleTimer);
  if (!visible || !IDLE_ACTION_STATES.has(requested) || reduced.matches || hover || pressed) return;
  idleTimer = setTimeout(() => {
    if (!visible || !IDLE_ACTION_STATES.has(requested) || reduced.matches || hover || pressed || transition) {
      idleExpression();
      return;
    }
    const r = Math.random();
    const kind = requested === 'reception' || (requested === 'information' && !VISOR_PROFILES.has(currentProfile))
      ? (r < 0.5 ? 'blink' : r < 0.75 ? 'wink' : 'lookup')
      : (r < 0.65 ? 'blink' : 'wink');
    startMicroAction(kind, 'idle');
  }, 3500 + Math.random() * 3000);
}
function schedule() {
  if (visible && !animation) animation = requestAnimationFrame(draw);
}
function setArtwork(state, isRunning, hasWarning, currentTransfer) {
  transfer = currentTransfer;
  running = isRunning;
  warning = hasWarning;
  if (state !== requested) {
    prepareFrames(state);
    expression = '';
    clearTimeout(expressionTimer);
    stopHoverAction(true);
    if (state === 'warning') warningAge = 0;
    if (state === 'information') informationAge = 0;
    const reversed = transition && transition.shape === state && transition.to === 0;
    if (!visible || reduced.matches) {
      transition = null;
      frameProgress = 1;
    } else if (reversed) {
      transition.to = 1;
    } else if (state === 'idle' && !['download', 'complete', 'authorization', 'initializing'].includes(requested)) {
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
    if (HOVER_ACTION_STATES.has(state) && hover) scheduleNextHoverAction(false);
    else idleExpression();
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
    hoverAmount = 0;
    hoverTiltAge = Infinity;
    stopHoverAction(true);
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
  // 首次切换姿态时等新图就绪再清屏，并保留悬停/动作定时器避免断流。
  const shape = transition?.shape || requested;
  if (series[shape].some(key => !images[key]?.complete)) {
    if (hover || hoverAction) schedule();
    return;
  }
  const looping = requested === 'work' && running || requested === 'download'
    && transfer?.fraction === null && ['down', 'up'].includes(transfer.stage);
  if (looping && !transition && !pressed && !frozen && !reduced.matches && lastFrame && now - lastFrame < 32) {
    schedule();
    return;
  }
  const dt = lastFrame ? Math.min(now - lastFrame, 50) : 0;
  lastFrame = now;
  if (transition && !frozen && !pressed) {
    const duration = Math.max(1, series[transition.shape].length - 1) * 80;
    const sign = transition.to === 1 ? 1 : -1;
    frameProgress = Math.min(1, Math.max(0, frameProgress + sign * (reduced.matches ? 1 : dt / duration)));
    if (frameProgress === transition.to) {
      previous = requested;
      transition = null;
    }
  }
  if (!frozen && !pressed && !reduced.matches) {
    if (requested === 'warning') warningAge += dt;
    if (requested === 'information') informationAge += dt;
    if (requested === 'work' && running) light += dt / 2200;
    if (requested === 'download' && transfer?.fraction === null && ['up', 'down'].includes(transfer.stage)) light += dt / 1400;
    // 平滑推进悬停轻抬比例（进入 ~140ms，退出 ~180ms）与进入瞬间弹性微倾（~260ms）。
    const hoverTarget = hover ? 1 : 0;
    const hoverRate = hover ? dt / 140 : dt / 180;
    if (hoverAmount < hoverTarget) hoverAmount = Math.min(1, hoverAmount + hoverRate);
    else if (hoverAmount > hoverTarget) hoverAmount = Math.max(0, hoverAmount - hoverRate);
    if (hoverTiltAge < 260) hoverTiltAge += dt;
    // 推进悬停与待机微动作状态机（in -> hold -> out），避免定格在单一帧。
    if (hoverAction) {
      const spec = HOVER_ACTIONS[hoverAction.kind];
      hoverAction.age += dt;
      if (hoverAction.phase === 'in') {
        const t = Math.min(1, hoverAction.age / spec.in);
        hoverAction.progress = t;
        if (t >= 1) { hoverAction.phase = 'hold'; hoverAction.age = 0; }
      } else if (hoverAction.phase === 'hold') {
        hoverAction.progress = 1;
        if (hoverAction.age >= spec.hold) {
          hoverAction.phase = 'out';
          hoverAction.age = 0;
          hoverAction.from = 1;
        }
      } else if (hoverAction.phase === 'out') {
        const t = Math.min(1, hoverAction.age / spec.out);
        hoverAction.progress = (hoverAction.from ?? 1) * (1 - t);
        if (t >= 1) {
          const source = hoverAction.source;
          hoverAction = null;
          if (source === 'hover' && hover && HOVER_ACTION_STATES.has(requested)) scheduleNextHoverAction(false);
          else if (!hover && IDLE_ACTION_STATES.has(requested)) idleExpression();
        }
      }
    }
  } else {
    hoverAmount = 0;
    hoverTiltAge = Infinity;
  }
  ctx.setTransform(canvas.width / 64, 0, 0, canvas.height / 64, 0, 0);
  ctx.clearRect(0, 0, 64, 64);
  ctx.save();
  const hoverEased = hoverAmount * hoverAmount * (3 - 2 * hoverAmount);
  const breathe = requested === 'warning' && warningAge < 900 && !reduced.matches ? .035 * Math.sin(warningAge / 900 * 4 * Math.PI) : 0;
  const tilt = !reduced.matches && !pressed && !frozen && hoverTiltAge < 260
    ? (2.5 * Math.PI / 180) * Math.sin(hoverTiltAge / 260 * Math.PI * 2) * (1 - hoverTiltAge / 260)
    : 0;
  const scale = pressed && !reduced.matches ? .93 : 1 + breathe + 0.07 * hoverEased;
  const liftY = pressed && !reduced.matches ? 0 : -2.0 * hoverEased;
  ctx.translate(32, 32 + liftY);
  if (tilt) ctx.rotate(tilt);
  ctx.scale(scale, scale);
  ctx.translate(-32, -32);
  ctx.globalCompositeOperation = 'lighter';
  if (requested === 'download' && transfer) {
    const progress = transition ? frameProgress : 1;
    const bridge = transition?.bridge ? Math.min(1, Math.max(0, (progress - .46) / .22)) : 1;
    if (bridge < 1) drawImage(snapshot, 1 - bridge);
    drawTransfer(progress, bridge);
  } else if (transition) {
    const keys = series[transition.shape];
    const frame = frameProgress * (keys.length - 1);
    const floor = Math.floor(frame);
    const fraction = frame - floor;
    const bridge = transition.bridge ? Math.min(1, Math.max(0, (frameProgress - .46) / .22)) : 1;
    if (bridge < 1) drawImage(snapshot, 1 - bridge);
    drawImage(images[keys[floor]], (1 - fraction) * bridge);
    if (fraction) drawImage(images[keys[floor + 1]], fraction * bridge);
  } else if (hoverAction && HOVER_ACTION_STATES.has(requested)) {
    const keys = hoverAction.keys;
    const eased = hoverAction.progress * hoverAction.progress * (3 - 2 * hoverAction.progress);
    const frame = eased * (keys.length - 1);
    const floor = Math.floor(frame);
    const fraction = frame - floor;
    const fallback = images[series[requested]?.at(-1)] || images.idle;
    const aImg = images[keys[floor]]?.complete ? images[keys[floor]] : fallback;
    const bImg = images[keys[Math.min(keys.length - 1, floor + 1)]]?.complete
      ? images[keys[Math.min(keys.length - 1, floor + 1)]] : aImg;
    drawImage(aImg, 1 - fraction);
    if (fraction > 0) drawImage(bImg, fraction);
  } else {
    previous = requested;
    const key = requested === 'idle' && expression;
    drawImage(images[key || series[requested].at(-1)]);
  }
  ctx.restore();
  if (requested === 'information') {
    if (VISOR_PROFILES.has(currentProfile)) {
      if (!hoverAction && !transition) {
        ctx.save();
        if (informationAge < 420 && !reduced.matches) {
          ctx.shadowBlur = 6 * Math.sin(Math.PI * informationAge / 420);
          ctx.shadowColor = '#fff6d3';
        }
        ctx.strokeStyle = 'rgb(78 46 6)';
        ctx.lineWidth = 2.4;
        ctx.lineCap = 'round';
        ctx.beginPath();
        ctx.moveTo(32, 28); ctx.lineTo(32, 28.2);
        ctx.moveTo(32, 34); ctx.lineTo(32, 41);
        ctx.stroke();
        ctx.restore();
      }
    } else {
      // 非面罩形象不往胸口硬画感叹号，改用右上角极小琥珀色圆点提示接待差值。
      ctx.save();
      if (informationAge < 420 && !reduced.matches) {
        ctx.shadowBlur = 5 * Math.sin(Math.PI * informationAge / 420);
        ctx.shadowColor = '#fcd34d';
      }
      ctx.fillStyle = '#f59e0b';
      ctx.beginPath(); ctx.arc(52, 13, 3.5, 0, 2 * Math.PI); ctx.fill();
      ctx.strokeStyle = '#fff';
      ctx.lineWidth = 1.25;
      ctx.stroke();
      ctx.restore();
    }
  }
  if (!transition && (requested === 'work' || requested === 'drop')) drawLight();
  if (requested === 'authorization' || requested === 'complete') {
    drawVisorSymbol(requested === 'authorization' ? 'key' : 'done');
  }
  if (warning && ['drop', 'work', 'download'].includes(requested)) {
    ctx.fillStyle = '#ec791e';
    ctx.beginPath(); ctx.arc(52, 13, 4, 0, 2 * Math.PI); ctx.fill();
    ctx.strokeStyle = '#fff';
    ctx.lineWidth = 1.25;
    ctx.stroke();
  }
  const hoverMoving = Boolean(hoverAction) || hoverTiltAge < 260 || (hoverAmount > 0 && hoverAmount < 1);
  const moving = hoverMoving || transition || looping
    || requested === 'warning' && warningAge < 900 || requested === 'information' && informationAge < 420;
  if (!frozen && !pressed && !reduced.matches && moving) schedule();
  else lastFrame = 0;
}
function drawLight() {
  const phase = reduced.matches || !running || requested === 'drop' ? 0 : light % 1;
  const profile = activeProfile();
  ctx.save();
  ctx.strokeStyle = profile.lightStroke;
  ctx.lineWidth = 1.3;
  ctx.lineCap = ctx.lineJoin = 'round';
  ctx.shadowColor = profile.lightGlow;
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
// 用同一进度驱动接收舱关键帧和整机遮罩。遮罩只覆盖当前姿态的实色像素。
function drawTransfer(intro, opacity) {
  const {stage, fraction, percent, installer} = transfer;
  const profile = activeProfile();
  const sending = stage === 'up' || stage === 'down';
  const pose = sending ? .18 + .82 * (fraction ?? .58) : 1;
  const keys = series.download;
  const frame = pose * intro * (keys.length - 1);
  const index = Math.floor(frame);
  const mix = frame - index;
  const layer = transferContext;
  layer.setTransform(transferFrame.width / 64, 0, 0, transferFrame.height / 64, 0, 0);
  layer.clearRect(0, 0, 64, 64);
  layer.globalCompositeOperation = 'lighter';
  for (const [key, alpha] of [[keys[index], 1 - mix], [keys[index + 1], mix]]) {
    const asset = images[key];
    if (alpha && asset?.naturalWidth) {
      layer.globalAlpha = alpha;
      if (currentProfile === 'default') layer.drawImage(asset, 3, 3, 58, 58);
      else layer.drawImage(asset, 1, 1, 62, 62);
    }
  }

  if (sending) {
    const edge = 61 - (fraction ?? 0) * 58;
    layer.globalAlpha = 1;
    layer.globalCompositeOperation = 'source-atop';
    layer.fillStyle = '#071827a6';
    layer.fillRect(0, 0, 64, edge);
    if (fraction > 0) {
      const glow = layer.createLinearGradient(0, edge, 0, edge + 12);
      glow.addColorStop(0, profile.waveTop);
      glow.addColorStop(1, profile.waveBottom);
      layer.fillStyle = glow;
      layer.fillRect(0, edge, 64, 64 - edge);
      if (fraction < 1) {
        layer.fillStyle = profile.waveEdge;
        layer.fillRect(0, edge, 64, .8);
      }
    } else if (fraction === null) {
      const pulse = reduced.matches ? .45 : .28 + .26 * (1 - Math.cos(light * 2 * Math.PI));
      layer.globalAlpha = pulse;
      layer.fillStyle = profile.pulse;
      layer.fillRect(0, 48, 64, 1.3);
    }
  }

  ctx.globalAlpha = opacity;
  ctx.drawImage(transferFrame, 0, 0, 64, 64);
  ctx.globalCompositeOperation = 'source-over';
  ctx.globalAlpha = opacity * Math.min(1, intro * 2);
  if (sending) {
    const center = 32;
    const radius = 11;
    const circle = 2 * Math.PI;
    const top = -Math.PI / 2;
    ctx.lineWidth = 1.5;
    ctx.lineCap = 'round';
    ctx.strokeStyle = '#9bcde968';
    ctx.beginPath();
    ctx.arc(center, center, radius, 0, circle);
    ctx.stroke();

    const sweep = (fraction ?? .23) * circle;
    const start = top + (fraction === null && !reduced.matches ? (light % 1) * circle : 0);
    if (sweep > 0) {
      const ring = ctx.createLinearGradient(0, center - radius, 0, center + radius);
      ring.addColorStop(0, profile.ringTop);
      ring.addColorStop(1, profile.ringBottom);
      ctx.strokeStyle = ring;
      ctx.beginPath();
      ctx.arc(center, center, radius, start, start + sweep);
      ctx.stroke();
    }

    if (percent !== null) {
      ctx.font = '700 8.5px "Segoe UI", sans-serif';
      ctx.fillStyle = profile.text;
      ctx.textAlign = 'center';
      ctx.textBaseline = 'middle';
      ctx.fillText(percent + '%', center, center + .25, 18.5);
    }
    if (installer) drawVisorSymbol('update', 15, .55);
  } else {
    drawVisorSymbol(stage);
  }
}

function drawVisorSymbol(symbol, y = 32, scale = 1) {
  ctx.save();
  ctx.translate(32, y);
  ctx.scale(scale, scale);
  ctx.fillStyle = '#061521';
  ctx.beginPath();
  ctx.roundRect(-10, -9, 20, 18, 5);
  ctx.fill();
  ctx.strokeStyle = symbol === 'key' ? '#ffd18b' : '#def8ff';
  ctx.lineWidth = 1.55;
  ctx.lineCap = ctx.lineJoin = 'round';
  ctx.beginPath();
  if (symbol === 'key') {
    ctx.arc(-3, -1, 3, 0, 2 * Math.PI);
    ctx.moveTo(-.5, 1); ctx.lineTo(4.5, 6); ctx.moveTo(2.5, 4); ctx.lineTo(5, 1.5);
  } else if (symbol === 'waiting') {
    ctx.arc(0, 0, 5, 0, 2 * Math.PI);
    ctx.moveTo(0, -3); ctx.lineTo(0, 0); ctx.lineTo(2.5, 1.5);
  } else if (symbol === 'extract') {
    ctx.rect(-5, -1, 10, 6);
    ctx.moveTo(-5, -1); ctx.lineTo(-2, -5); ctx.lineTo(3, -5); ctx.lineTo(5, -1);
    ctx.moveTo(-1, 1); ctx.lineTo(1, 1);
  } else if (symbol === 'update') {
    ctx.arc(0, 0, 4.5, -.4, 4.4);
    ctx.moveTo(-2, -6); ctx.lineTo(-1.4, -4.3); ctx.lineTo(-4, -3.8);
  } else {
    if (symbol === 'verify') {
      ctx.moveTo(0, -6); ctx.lineTo(5, -4); ctx.lineTo(4, 2);
      ctx.lineTo(0, 6); ctx.lineTo(-4, 2); ctx.lineTo(-5, -4); ctx.closePath();
    }
    ctx.moveTo(-2.5, 0); ctx.lineTo(-.5, 2); ctx.lineTo(3, -2);
  }
  ctx.stroke();
  ctx.restore();
}
reduced.addEventListener('change', () => {
  transition = null;
  frameProgress = 1;
  stopHoverAction(true);
  hoverAmount = 0;
  hoverTiltAge = Infinity;
  idleExpression();
  schedule();
});
