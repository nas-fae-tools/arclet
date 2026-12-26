'use strict';

// 所有形态共用 idle 首帧。淡入两张预乘图像时使用相加合成，避免中间帧变暗。
const ball = document.querySelector('#ball');
const canvas = document.querySelector('canvas');
const ctx = canvas.getContext('2d');
const reduced = matchMedia('(prefers-reduced-motion: reduce), (forced-colors: active)');
const series = { idle: ['idle'], initializing: ['idle'], authorization: ['idle'], complete: ['idle'], overload: ['idle'], update: ['idle', 'update-ready'], work: frames('working', 7), paused: frames('sleeping', 4), warning: frames('warning', 5), drop: frames('receiving', 3), download: frames('receiving', 3), offline: frames('offline', 4), reception: frames('reception', 4), information: frames('information', 4) };
function frames(name, count) {
  return ['idle', ...Array.from({ length: count }, (_, i) => name + '-0' + (i + 1))];
}
let images = {};
const builtinSource = key => 'assets/floating-ball/' + key + '.webp';
let artworkSource = builtinSource;
let requestedArtwork = builtinSource('idle');
function loadFrame(key) {
  if (images[key]) return images[key];
  const source = artworkSource(key);
  if (key !== 'idle' && source === artworkSource('idle')) return images[key] = loadFrame('idle');
  const image = new Image();
  images[key] = image;
  image.onload = () => { if (images[key] === image) schedule(); };
  image.onerror = () => {
    if (images[key] !== image) return;
    image.onerror = null;
    if (currentProfile === 'custom' && key !== 'idle') {
      images[key] = loadFrame('idle');
      schedule();
    } else if (currentProfile === 'custom') {
      // 待机图也不可用时整组回退，避免同一套动画混入两种角色。
      artworkSource = builtinSource;
      currentProfile = 'default';
      customAccent = null;
      images = {};
      prepareFrames(requested);
    } else if (source !== builtinSource(key)) image.src = builtinSource(key);
  };
  image.src = source;
  return image;
}
const HOVER_ACTION_STATES = new Set(['idle', 'reception', 'information', 'update']);
const IDLE_ACTION_STATES = new Set(['idle', 'reception', 'information', 'overload']);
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

// 节日头饰抬高整张素材的轮廓，面罩坐标稍向下调整。
const PROFILES = {
  default: {
    visorY: 32.4,
    eyeStroke: '#9bfff0',
    lightStroke: '#7feaff',
    lightGlow: '#57dbff',
    waveTop: '#91e7ff9e',
    waveBottom: '#35a5ed40',
    waveEdge: '#b1f0ffe6',
    pulse: '#83ddff',
    ringTop: '#f2fcff',
    ringBottom: '#65caff',
    text: '#f1fbff',
  },
  christmas: {
    visorY: 36,
    eyeStroke: '#fff1cb',
    lightStroke: '#a9f3e8',
    lightGlow: '#f6d27a',
    waveTop: '#9cefd9a6',
    waveBottom: '#e5616144',
    waveEdge: '#ffe7a6ee',
    pulse: '#96f0e0',
    ringTop: '#fff7e0',
    ringBottom: '#68dfbe',
    text: '#fffaf0',
  },
  'spring-festival': {
    visorY: 36,
    eyeStroke: '#ffd36c',
    lightStroke: '#ffd36c',
    lightGlow: '#ff9638',
    waveTop: '#ffd978a6',
    waveBottom: '#d9382e44',
    waveEdge: '#fff0b2ee',
    pulse: '#ffc95c',
    ringTop: '#fff8dc',
    ringBottom: '#f29f38',
    text: '#fff8e8',
  },

};
let currentProfile = 'default';
let customAccent = null;
function activeProfile() {
  const base = PROFILES[currentProfile] || PROFILES.default;
  if (currentProfile === 'custom' && customAccent) {
    return {
      ...base,
      lightStroke: customAccent,
      lightGlow: customAccent,
      waveTop: customAccent + 'a0',
      waveBottom: customAccent + '40',
      waveEdge: customAccent,
      pulse: customAccent,
      ringBottom: customAccent,
    };
  }
  return base;
}

window.addEventListener('theme-artwork', ({detail}) => {
  const identity = detail.sources('idle');
  const nextProfile = detail.profile || 'default';
  const nextAccent = detail.accent || null;
  if (requestedArtwork === identity && currentProfile === nextProfile && customAccent === nextAccent) return;
  const sourceChanged = requestedArtwork !== identity || currentProfile !== nextProfile;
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
    else {
      stopIdleArtwork();
      idleExpression(true);
    }
  }
  schedule();
});
let visible = false, hover = false, pressed = false, frozen = false, warning = false;
let requested = 'idle', running = false, transition = null, animation = 0, lastFrame = 0;
let previous = 'idle', frameProgress = 1, light = 0, warningAge = Infinity, transfer = null;
let informationAge = Infinity;
let nodAge = Infinity, lastGreeting = -Infinity, lastIdleKind = '';
let dragPose = null, traceAge = 0;
let idleTimer = 0, idleMotion = null;
const REST_POSE = { x: 0, y: 0, scaleX: 1, scaleY: 1, tilt: 0, gaze: 0, yawn: 0 };
const IDLE_MOTIONS = {
  steam: [
    { ms: 0 }, { ms: 215, y: 2.3, scaleX: 1.04, scaleY: .87, tilt: -1.2 },
    { ms: 325, y: -1.6, scaleY: 1.04, tilt: 1.3 }, { ms: 540, y: 1, scaleY: .95 },
    { ms: 780 }, { ms: 1650 },
  ],
  hop: [
    { ms: 0 }, { ms: 165, y: .8, scaleX: 1.06, scaleY: .89 },
    { ms: 340, y: -3.4, scaleX: .963, scaleY: 1.035 },
    { ms: 530, y: .8, scaleX: 1.055, scaleY: .93 },
    { ms: 665, y: -.9, scaleX: .99, scaleY: 1.015 }, { ms: 850 },
  ],
  lookAround: [
    { ms: 0 }, { ms: 280, x: -1.1, tilt: -7, gaze: -1.6 },
    { ms: 480, x: -1.1, tilt: -7, gaze: -1.6 },
    { ms: 820, x: 1.1, tilt: 7, gaze: 1.6 },
    { ms: 1020, x: 1.1, tilt: 7, gaze: 1.6 }, { ms: 1350 },
  ],
  yawn: [
    { ms: 0 }, { ms: 430, y: 1.5, scaleX: 1.035, scaleY: .94, yawn: 1 },
    { ms: 850, y: 1.5, scaleX: 1.035, scaleY: .94, yawn: 1 },
    { ms: 1190, y: -1.6, scaleX: .972, scaleY: 1.047 }, { ms: 1540 },
  ],
};
let hoverAmount = 0, hoverTiltAge = Infinity, hoverAction = null, hoverActionTimer = 0, lastHoverKind = '';
const HOVER_ACTIONS = {
  blink: { in: 65, hold: 115, out: 85, keys: base => [base, 'blink'] },
  doubleBlink: { in: 420, hold: 0, out: 1, keys: base => [base, 'blink', base, 'blink', base] },
  wink: { in: 110, hold: 290, out: 140, keys: base => [base, 'wink'] },
  reception: { in: 200, hold: 600, out: 220, keys: base => [base, ...series.reception.slice(1)] },
  lookup: { in: 200, hold: 560, out: 220, keys: base => base === 'reception-04' ? [...series.reception].reverse() : [base, 'idle'] },
  look: { in: 230, hold: 125, out: 285, keys: base => [base, ...(base === 'reception-04' ? series.information : series.reception).slice(1)] },
};
const snapshot = document.createElement('canvas');
snapshot.width = snapshot.height = canvas.width;
const transferFrame = document.createElement('canvas');
transferFrame.width = transferFrame.height = canvas.width;
const transferContext = transferFrame.getContext('2d');

function hoverPool(greet = false) {
  if (requested === 'update') return ['wink', 'blink'];
  if (requested === 'reception' || requested === 'information') {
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
  schedule();
}
function startHoverAction(greet = false) {
  clearTimeout(hoverActionTimer);
  hoverActionTimer = 0;
  if (!visible || !hover || !HOVER_ACTION_STATES.has(requested) || reduced.matches || pressed || frozen) return;
  if (greet && requested !== 'update' && currentProfile !== 'custom') {
    if (performance.now() - lastGreeting < 2500) {
      scheduleNextHoverAction(false);
      return;
    }
    lastGreeting = performance.now();
    lastHoverKind = 'look';
    startMicroAction('look');
    return;
  }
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
    if (requested === 'overload') idleExpression(true);
    else stopIdleArtwork();
    if (HOVER_ACTION_STATES.has(requested) && !reduced.matches && !pressed && !frozen) {
      startHoverAction(true);
    }
  } else {
    hoverTiltAge = Infinity;
    if (hoverAction?.source === 'hover') stopHoverAction(reduced.matches);
    else clearTimeout(hoverActionTimer);
    idleExpression(true);
  }
  schedule();
}
function stopIdleArtwork() {
  clearTimeout(idleTimer);
  idleTimer = 0;
  idleMotion = null;
}

function idleExpression(first = false) {
  const overload = requested === 'overload';
  if (idleTimer || idleMotion || !visible || !IDLE_ACTION_STATES.has(requested) || reduced.matches || pressed) return;
  if (hover && !overload) return;
  // 喷气间隔复用待机计时器，两次动作之间停止逐帧绘制。
  const delay = overload ? (first ? 160 : 1100)
    : first && currentProfile !== 'custom' ? 2000 : 4000 + Math.random() * 3000;
  // 可见性通知和工单统计可能重复到达，已安排的动作继续按原定时间播放。
  idleTimer = setTimeout(() => {
    idleTimer = 0;
    if (reduced.matches) return;
    if (transition || dragPose || hoverAction) {
      idleExpression(first);
      return;
    }
    if (overload) {
      idleMotion = { kind: 'steam', age: 0 };
      schedule();
      return;
    }
    const custom = currentProfile === 'custom';
    const pool = (custom ? ['blink', 'blink', 'wink', 'lookup'] :
      ['hop', 'hop', 'lookAround', 'lookAround', 'yawn']).filter(kind => kind !== lastIdleKind);
    const kind = first && !custom ? 'hop' : pool[Math.floor(Math.random() * pool.length)];
    lastIdleKind = kind;
    if (custom) startMicroAction(kind, 'idle');
    else {
      idleMotion = { kind, age: 0 };
      schedule();
    }
  }, delay);
}

function sampleIdlePose(dt) {
  if (!idleMotion) return REST_POSE;
  idleMotion.age += dt;
  const frames = IDLE_MOTIONS[idleMotion.kind];
  const next = frames.findIndex(frame => frame.ms > idleMotion.age);
  if (next < 0) {
    idleMotion = null;
    idleExpression();
    return REST_POSE;
  }
  const before = frames[next - 1], after = frames[next];
  const progress = (idleMotion.age - before.ms) / (after.ms - before.ms);
  const eased = progress * progress * (3 - 2 * progress);
  const pose = {};
  for (const key of Object.keys(REST_POSE)) {
    const start = before[key] ?? REST_POSE[key], end = after[key] ?? REST_POSE[key];
    pose[key] = start + (end - start) * eased;
  }
  return pose;
}
function nodArtwork() {
  if (!visible || reduced.matches || currentProfile === 'custom') return;
  nodAge = 0;
  schedule();
}
function schedule() {
  if (visible && !animation) animation = requestAnimationFrame(draw);
}

function moveDragArtwork(deltaX) {
  dragPose ??= { active: true, age: 0, tilt: 0 };
  dragPose.direction = Math.max(-8, Math.min(8, deltaX * 1.1));
  dragPose.lastMove = performance.now();
  schedule();
}

function finishDragArtwork(dropped) {
  if (dropped && dragPose && !reduced.matches) {
    dragPose = { active: false, age: 0, tilt: dragPose.tilt, lift: Math.min(1, dragPose.age / 100) };
  } else dragPose = null;
  schedule();
}

function setArtwork(state, isRunning, hasWarning, currentTransfer) {
  transfer = currentTransfer;
  if (state === 'work' && isRunning && (requested !== state || !running)) traceAge = 0;
  running = isRunning;
  warning = hasWarning;
  if (state !== requested) {
    const entersIdle = !IDLE_ACTION_STATES.has(requested) && IDLE_ACTION_STATES.has(state);
    const changesLoad = state === 'overload' || requested === 'overload';
    if (changesLoad || !IDLE_ACTION_STATES.has(state)) stopIdleArtwork();
    prepareFrames(state);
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
    if (state === 'complete') nodArtwork();
    if (HOVER_ACTION_STATES.has(state) && hover) scheduleNextHoverAction(false);
    else idleExpression(entersIdle || changesLoad);
  }
  ball.dataset.state = state;
  schedule();
}
function setArtworkVisible(show) {
  if (visible === show) return;
  visible = show;
  if (!show) {
    cancelAnimationFrame(animation);
    animation = 0;
    transition = null;
    frameProgress = 1;
    lastFrame = 0;
    hoverAmount = 0;
    hoverTiltAge = Infinity;
    nodAge = Infinity;
    dragPose = null;
    stopIdleArtwork();
    stopHoverAction(true);
  }
  idleExpression(true);
  schedule();
}
function drawImage(image, opacity = 1) {
  const frame = image === snapshot || image?.naturalWidth ? image : images.idle;
  if (frame?.naturalWidth || frame === snapshot) {
    ctx.globalAlpha = opacity;
    if (frame === snapshot) ctx.drawImage(frame, 0, 0, 64, 64);
    else ctx.drawImage(frame, 3, 3, 58, 58);
  }
}
function draw(now) {
  animation = 0;
  if (!visible || !images.idle?.naturalWidth) return;
  // 首次切换姿态时等新图就绪再清屏，并保留悬停/动作定时器避免断流。
  const shape = transition?.shape || requested;
  if (series[shape].some(key => !images[key]?.complete)) {
    if (hover || hoverAction) schedule();
    return;
  }
  const overload = requested === 'overload';
  const looping = idleMotion?.kind === 'steam' || requested === 'work' && running || requested === 'download'
    && transfer?.fraction === null && ['down', 'up'].includes(transfer.stage);
  if ((looping || dragPose) && !reduced.matches && lastFrame && now - lastFrame < 32) {
    schedule();
    return;
  }
  const dt = lastFrame ? Math.min(now - lastFrame, 50) : 0;
  lastFrame = now;
  if (requested === 'work' && running && !reduced.matches) traceAge += dt;
  if (dragPose && !reduced.matches) {
    dragPose.age += dt;
    if (dragPose.active) {
      const target = now - dragPose.lastMove < 90 ? dragPose.direction : 0;
      dragPose.tilt += (target - dragPose.tilt) * Math.min(1, dt / 85);
    } else if (dragPose.age >= 260) dragPose = null;
  }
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
    if (nodAge < 440) nodAge += dt;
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
  const arclet = currentProfile !== 'custom';
  const hoverEased = hoverAmount * hoverAmount * (3 - 2 * hoverAmount);
  const nod = !reduced.matches && !pressed && !frozen && nodAge < 440
    ? Math.sin(Math.PI * nodAge / 440) : 0;
  const glance = hoverAction?.kind === 'look' && !pressed && !frozen ? hoverAction.progress : 0;
  const breathe = requested === 'warning' && warningAge < 900 && !reduced.matches ? .035 * Math.sin(warningAge / 900 * 4 * Math.PI) : 0;
  const tilt = !reduced.matches && !pressed && !frozen && hoverTiltAge < 260
    ? (2.5 * Math.PI / 180) * Math.sin(hoverTiltAge / 260 * Math.PI * 2) * (1 - hoverTiltAge / 260)
    : 0;
  const pose = reduced.matches ? null : dragPose;
  // WebView 隐藏或恢复期间媒体查询的 change 通知可能晚于下一帧。
  if (reduced.matches && idleMotion) stopIdleArtwork();
  const idlePose = sampleIdlePose(dt);
  if (overload && idleMotion) {
    drawSteam(24, -1, idleMotion.age - 240);
    drawSteam(35, 1, idleMotion.age - 285);
  }
  const pickup = pose?.active ? Math.min(1, pose.age / 100) : 0;
  const release = pose && !pose.active ? pose.age / 260 : 0;
  const settle = pose && !pose.active ? 1 - release : 0;
  const bounce = settle * Math.sin(release * Math.PI);
  const dragLift = pickup + settle * (pose?.lift ?? 0);
  const scale = pose ? 1 - .05 * dragLift + .065 * bounce : 1 + breathe + .07 * hoverEased;
  const liftY = pose ? -2 * dragLift + 4 * bounce : -2 * hoverEased;
  const dragTilt = pose ? pose.tilt * (pose.active ? 1 : settle) : 0;
  ctx.translate(32 + idlePose.x, 32 + liftY + idlePose.y + (pose ? 0 : 1.4 * nod));
  const rotation = pose ? dragTilt * Math.PI / 180 : tilt + (3.6 * glance - 2.2 * nod + idlePose.tilt) * Math.PI / 180;
  if (rotation) ctx.rotate(rotation);
  if (overload && !pose) {
    ctx.translate(0, 4);
    ctx.scale(1.02, .94);
  }
  ctx.scale(scale * idlePose.scaleX, scale * idlePose.scaleY * (1 - (pose ? .08 * bounce : .04 * nod)));
  ctx.translate(-32, -32);
  ctx.globalCompositeOperation = overload && !transition ? 'source-over' : 'lighter';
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
    const bridge = transition?.bridge ? Math.min(1, Math.max(0, (frameProgress - .46) / .22)) : 1;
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
    drawImage(images[series[requested].at(-1)]);
  }
  if (requested === 'work' && arclet) {
    drawArcletEars();
    drawArcletVisor(true);
  } else if (dragPose?.active && arclet && !['download', 'authorization', 'complete', 'initializing'].includes(requested)) {
    drawArcletVisor(false);
  } else if (overload && arclet && !transition) {
    drawOverloadFace();
  } else if (arclet && !transition && !hoverAction && IDLE_ACTION_STATES.has(requested)) {
    drawIdleFace(idlePose);
  }
  ctx.restore();
  if (requested === 'information' || overload) {
    ctx.save();
    if (!overload && informationAge < 420 && !reduced.matches) {
      ctx.shadowBlur = 5 * Math.sin(Math.PI * informationAge / 420);
      ctx.shadowColor = '#fcd34d';
    }
    ctx.fillStyle = overload ? '#ec302d' : '#f59e0b';
    ctx.beginPath(); ctx.arc(52, 13, 3.5, 0, 2 * Math.PI); ctx.fill();
    ctx.strokeStyle = '#fff';
    ctx.lineWidth = 1.25;
    ctx.stroke();
    ctx.restore();
  }
  if (!transition && (requested === 'drop' || requested === 'work' && !arclet)) drawLight();
  if (requested === 'authorization' || requested === 'complete') {
    drawVisorSymbol(requested === 'authorization' ? 'key' : 'done', activeProfile().visorY || 32);
  }
  if (arclet && requested === 'warning' || warning && ['drop', 'work', 'download'].includes(requested)) {
    ctx.fillStyle = '#ec791e';
    ctx.beginPath(); ctx.arc(52, 13, 4, 0, 2 * Math.PI); ctx.fill();
    ctx.strokeStyle = '#fff';
    ctx.lineWidth = 1.25;
    ctx.stroke();
  }
  const hoverMoving = Boolean(hoverAction) || hoverTiltAge < 260 || (hoverAmount > 0 && hoverAmount < 1);
  const moving = hoverMoving || idleMotion || nodAge < 440 || transition || looping
    || requested === 'warning' && warningAge < 900 || requested === 'information' && informationAge < 420;
  if (!reduced.matches && (dragPose || requested === 'work' && running || !frozen && !pressed && moving)) schedule();
  else lastFrame = 0;
}

function shadeArcletFace(y) {
  ctx.save();
  ctx.globalCompositeOperation = 'source-over';
  ctx.globalAlpha = 1;
  // 只覆盖眼睛和嘴的位置，保留面罩边缘的高光以及节日头饰。
  ctx.translate(32, y);
  ctx.scale(1, .61);
  const shade = ctx.createRadialGradient(0, 0, 0, 0, 0, 20);
  shade.addColorStop(0, '#101722');
  shade.addColorStop(.79, '#101722');
  shade.addColorStop(1, '#10172200');
  ctx.fillStyle = shade;
  ctx.fillRect(-20, -20, 40, 40);
  ctx.restore();
}

// 蒸汽先于球体绘制，喷口由头壳遮住，右侧避开提醒圆点。
function drawSteam(x, side, age) {
  if (age <= 0 || age >= 1330) return;
  ctx.save();
  ctx.translate(x, 17);
  ctx.scale(side, 1);
  const rise = 1 - (1 - age / 1330) ** 2.4;
  if (age < 630) {
    const stream = ctx.createLinearGradient(0, 2, 6, -6);
    stream.addColorStop(0, '#ff622a');
    stream.addColorStop(.45, '#ffd691');
    stream.addColorStop(1, '#fff');
    ctx.globalAlpha = Math.min(1, age / 85, (630 - age) / 380);
    ctx.strokeStyle = stream;
    ctx.lineWidth = 3;
    ctx.beginPath();
    ctx.moveTo(-1, 6);
    ctx.quadraticCurveTo(1, 0, 2 + 9 * rise, -12 * rise);
    ctx.stroke();
  }
  for (const [lag, offset, scale] of [[0, 0, 1.12], [120, 2, .75], [240, 3, .56]]) {
    if (age <= lag) continue;
    const progress = (age - lag) / (1330 - lag);
    const spread = 1 - (1 - progress) ** 2.4;
    const radius = (1.15 + 3.38 * Math.min(1, progress * 2)) * scale;
    ctx.save();
    ctx.translate(1.7 + 9.2 * spread, (offset - 12) * spread);
    ctx.rotate(-.37 + progress * .68);
    ctx.scale(radius, radius);
    ctx.globalAlpha = Math.min(1, progress * 15, (1 - progress) / .6);
    const cloud = ctx.createLinearGradient(0, 0, 0, 1);
    cloud.addColorStop(0, '#fff');
    cloud.addColorStop(1, age < 410 ? '#ffdab4' : '#c1d3e4');
    ctx.fillStyle = cloud;
    ctx.shadowBlur = 4;
    ctx.shadowColor = '#395c8d88';
    ctx.beginPath();
    ctx.moveTo(-1.21, .28);
    ctx.bezierCurveTo(-1.58, -.17, -1.28, -.8, -.68, -.7);
    ctx.bezierCurveTo(-.58, -1.44, .64, -1.36, .72, -.67);
    ctx.bezierCurveTo(1.54, -.65, 1.56, .48, .83, .56);
    ctx.bezierCurveTo(.84, 1.09, -.08, 1.26, -.4, .81);
    ctx.bezierCurveTo(-.98, 1.14, -1.44, .69, -1.21, .28);
    ctx.fill();
    ctx.restore();
  }
  ctx.restore();
}

function drawOverloadFace() {
  const y = activeProfile().visorY;
  shadeArcletFace(y);
  ctx.save();
  ctx.globalCompositeOperation = 'source-over';
  ctx.globalAlpha = 1;
  ctx.translate(32, y);
  ctx.lineCap = ctx.lineJoin = 'round';
  for (const side of [-1, 1]) {
    ctx.save();
    ctx.scale(side, 1);
    ctx.shadowBlur = 12;
    ctx.shadowColor = '#ff2807';
    ctx.strokeStyle = '#ff3416';
    ctx.lineWidth = 1.5;
    ctx.beginPath();
    ctx.moveTo(22, -2);
    ctx.lineTo(22, 2);
    ctx.stroke();
    ctx.beginPath();
    ctx.moveTo(3.4, 1.1);
    ctx.lineTo(14.3, -5);
    ctx.quadraticCurveTo(14.8, 3.1, 4, 2.6);
    ctx.closePath();
    ctx.stroke();
    const lens = ctx.createLinearGradient(0, -3, 0, 2.7);
    lens.addColorStop(0, '#ff4019');
    lens.addColorStop(1, '#ffd264');
    ctx.fillStyle = lens;
    ctx.fill();
    ctx.shadowBlur = 0;
    ctx.fillStyle = '#fff4bd';
    ctx.beginPath();
    ctx.moveTo(5, 1.8);
    ctx.lineTo(13, -2.6);
    ctx.quadraticCurveTo(12, 2.2, 5, 1.8);
    ctx.fill();
    ctx.restore();
  }
  ctx.fillStyle = '#fff2d6';
  ctx.beginPath();
  ctx.roundRect(-5.3, 5, 10.6, 3.2, [2.8, 2.8, .7, .7]);
  ctx.fill();
  ctx.fillStyle = '#74372d';
  for (const x of [-2.6, 0, 2.6]) ctx.fillRect(x, 5, .45, 3.2);
  ctx.translate(-15.4, -13.5);
  ctx.rotate(-.23);
  ctx.beginPath();
  for (let i = 0; i < 4; i++) {
    ctx.moveTo(-1, -3.6);
    ctx.quadraticCurveTo(-.76, -.88, -3.66, -.94);
    ctx.rotate(Math.PI / 2);
  }
  ctx.lineWidth = 2.6;
  ctx.strokeStyle = '#fff9ee';
  ctx.stroke();
  ctx.lineWidth = 1.5;
  ctx.strokeStyle = '#ed3520';
  ctx.stroke();
  ctx.restore();
}

function drawIdleFace({ gaze, yawn }) {
  const profile = activeProfile();
  const y = profile.visorY + 2;
  shadeArcletFace(y);
  ctx.save();
  ctx.globalCompositeOperation = 'source-over';
  ctx.globalAlpha = 1;
  ctx.strokeStyle = profile.eyeStroke;
  ctx.shadowColor = profile.lightGlow;
  ctx.shadowBlur = 1.6;
  ctx.lineWidth = 1.65;
  ctx.lineCap = 'round';
  ctx.beginPath();
  const eyeY = y - 2.4;
  for (const center of [23 + gaze, 41 + gaze]) {
    ctx.moveTo(center - 4.5, eyeY);
    ctx.quadraticCurveTo(center, eyeY - (8 - 6.5 * yawn), center + 4.5, eyeY);
  }
  ctx.stroke();
  ctx.shadowBlur = 0;
  ctx.strokeStyle = '#ffedce';
  ctx.lineWidth = 1.1;
  ctx.beginPath();
  if (yawn > .18) {
    ctx.ellipse(32, y + 5.1, 1.55 + yawn * .6, yawn * 2.5, 0, 0, Math.PI * 2);
  } else {
    ctx.moveTo(29.9, y + 4.7);
    ctx.quadraticCurveTo(32, y + 6.4, 34.1, y + 4.7);
  }
  ctx.stroke();
  ctx.restore();
}

function drawArcletVisor(diagnostic) {
  const profile = activeProfile();
  const y = profile.visorY + 2;
  shadeArcletFace(y);

  ctx.save();
  ctx.globalCompositeOperation = 'source-over';
  ctx.globalAlpha = 1;
  ctx.strokeStyle = ctx.fillStyle = profile.lightStroke;
  ctx.shadowColor = profile.lightGlow;
  ctx.shadowBlur = 2;
  ctx.beginPath();
  if (diagnostic) {
    const phase = running && !reduced.matches ? traceAge % 1700 / 1700 : .8;
    const points = [[-19, 0], [-13, 0], [-10, -3], [-6, 2], [-2.5, -10.8], [2.7, 10.2], [7.2, -5.4], [11.4, 0], [19, 0]];
    const start = points[0][0], end = points.at(-1)[0];
    const head = start + (end - start) * Math.min(1, phase / .76);
    if (phase > .91) ctx.globalAlpha = (1 - phase) / .09;
    ctx.lineWidth = 1.4;
    ctx.lineJoin = ctx.lineCap = 'round';
    ctx.moveTo(32 + start, y);
    for (let i = 1; i < points.length; i++) {
      const [x, dy] = points[i];
      const [prevX, prevY] = points[i - 1];
      if (head <= x) {
        ctx.lineTo(32 + head, y + prevY + (dy - prevY) * (head - prevX) / (x - prevX));
        break;
      }
      ctx.lineTo(32 + x, y + dy);
    }
    ctx.stroke();
  } else {
    for (const x of [23, 41]) {
      ctx.moveTo(x + 1.6, y - 2);
      ctx.ellipse(x, y - 2, 1.6, 2.1, 0, 0, 2 * Math.PI);
    }
    ctx.fill();
  }
  ctx.restore();
}
function drawArcletEars() {
  const profile = activeProfile();
  const pulse = running && !reduced.matches ? (1 - Math.cos(light * 2 * Math.PI)) / 2 : .35;
  ctx.globalCompositeOperation = 'source-over';
  ctx.globalAlpha = .12 + .68 * pulse;
  ctx.strokeStyle = profile.lightStroke;
  ctx.lineWidth = 1.25;
  ctx.lineCap = 'round';
  ctx.beginPath();
  const inset = currentProfile === 'default' ? 22.4 : 21.1;
  for (const side of [-1, 1]) {
    const x = 32 + side * inset;
    ctx.moveTo(x, profile.visorY - 1.5);
    ctx.lineTo(x + side * .07, profile.visorY + 1.8);
  }
  ctx.stroke();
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
    const asset = images[key]?.naturalWidth ? images[key] : images.idle;
    if (alpha && asset?.naturalWidth) {
      layer.globalAlpha = alpha;
      layer.drawImage(asset, 3, 3, 58, 58);
    }
  }

  if (sending && currentProfile === 'custom') {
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
    const arclet = currentProfile !== 'custom';
    const radius = arclet ? 27 : 11;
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
      ring.addColorStop(0, arclet ? '#63e4df' : profile.ringTop);
      ring.addColorStop(1, arclet ? '#2eb9b2' : profile.ringBottom);
      ctx.strokeStyle = ring;
      ctx.beginPath();
      ctx.arc(center, center, radius, start, start + sweep);
      ctx.stroke();
    }

    if (percent !== null) {
      ctx.font = (arclet ? '600 7px' : '700 8.5px') + ' "Segoe UI", sans-serif';
      ctx.fillStyle = profile.text;
      ctx.textAlign = 'center';
      ctx.textBaseline = 'middle';
      ctx.fillText(percent + '%', center, arclet ? profile.visorY + 7.3 : center + .25, 18.5);
    }
    if (installer) drawVisorSymbol('update', arclet ? profile.visorY - 9 : 15, .55);
  } else {
    drawVisorSymbol(stage, profile.visorY || 32);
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
  nodAge = Infinity;
  stopIdleArtwork();
  idleExpression(true);
  schedule();
});
