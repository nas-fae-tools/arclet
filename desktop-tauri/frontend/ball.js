const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;
const tasks = new Map();
let config = {}, monitor = {}, downloads = [], duty = {};
let pointer = null, dragged = false, menu = false, draggingInput = false, acceptedInput = false, inputSequence = 0;
let initialized = false, update = {}, desktopAlert = false;
let completionTimer = 0;
const transferStages = {
  '下载中': 'down', '下载结果': 'down', '上传中': 'up', '获取结果': 'waiting',
  '核验中': 'verify', '解压中': 'extract',
};
let hoverReady = false, hoverTimer = 0, clock = 0;
let shortcutTimer = 0, shortcutHover = false, shortcutWrite = Promise.resolve();
let statusWrite = Promise.resolve(), lastStatus = '';
const statusMeasure = document.createElement('canvas').getContext('2d');
statusMeasure.font = '13px ' + getComputedStyle(document.documentElement).getPropertyValue('--status-font').trim();

function sendStatus(status) {
  const next = JSON.stringify(status);
  if (next === lastStatus) return;
  lastStatus = next;
  statusWrite = statusWrite.then(() => invoke('ball_status', { status })).catch(console.error);
}

function setHover(entered) {
  hover = entered;
  idleExpression();
  syncHover();
}

function syncShortcut(overTarget) {
  if (overTarget === shortcutHover && visible && !pointer && !draggingInput && !menu) return;
  shortcutHover = overTarget;
  clearTimeout(shortcutTimer);
  const send = action => {
    shortcutWrite = shortcutWrite.then(() => invoke('ball_cloud_action', { action })).catch(notify);
  };
  if (!visible || pointer || draggingInput || menu) send('hide');
  else if (overTarget) shortcutTimer = setTimeout(() => send('show'), 120);
  else send('leave');
}

function syncHover() {
  clearTimeout(hoverTimer);
  const overTarget = visible && hover && !pointer && !draggingInput && !menu;
  syncShortcut(overTarget);
  hoverReady = overTarget && hoverReady;
  if (overTarget && !hoverReady) {
    hoverTimer = setTimeout(() => { hoverReady = true; reportStatus(); }, 300);
  }
  reportStatus();
}

function dutyLines() {
  if (!duty.available) return [];
  const status = duty.self_online === true ? '在线' : duty.self_online === false ? '离线' : '状态未知';
  return [[duty.shift, status].filter(Boolean).join(' · '), duty.countdown, duty.badge_detail, duty.fact].filter(Boolean);
}
ball.onpointerenter = event => { if (event.pointerType === 'mouse') setHover(true); };
ball.onpointerleave = () => setHover(false);
function restoreHover() {
  setHover(ball.matches(':hover'));
}

function notify(error) {
  invoke('ball_operation_error', { message: String(error) }).catch(console.error);
}
const action = (name, delta = null) => invoke('ball_action', { action: name, delta }).catch(notify);
let operation = Promise.resolve(), moveFrame = 0, nextPosition;
function queue(name, delta = null) {
  operation = operation.then(() => action(name, delta));
}
function flush() {
  if (!nextPosition) return;
  queue('drag-move', nextPosition);
  nextPosition = null;
}
ball.addEventListener('pointerdown', event => {
  if (event.button !== 0) return;
  pointer = { id: event.pointerId, x: event.screenX, y: event.screenY, scale: devicePixelRatio };
  dragged = false;
  pressed = true;
  ball.setPointerCapture(event.pointerId);
  syncHover();
});
ball.addEventListener('pointermove', event => {
  if (pointer?.id !== event.pointerId) return;
  const x = event.screenX - pointer.x, y = event.screenY - pointer.y;
  if (!dragged) {
    if (Math.abs(x) < 4 && Math.abs(y) < 4) return;
    dragged = true;
    frozen = true;
    queue('drag-start');
  }
  nextPosition = [Math.round(x * pointer.scale), Math.round(y * pointer.scale)];
  if (!moveFrame) moveFrame = requestAnimationFrame(() => { moveFrame = 0; flush(); });
});
function finishDrag(event) {
  if (pointer?.id !== event.pointerId) return;
  pointer = null;
  pressed = false;
  frozen = false;
  if (dragged) {
    cancelAnimationFrame(moveFrame); moveFrame = 0;
    if (event.type === 'pointerup') flush(); else nextPosition = null;
    queue(event.type === 'pointerup' ? 'drag-end' : 'drag-cancel');
  }
  operation.finally(restoreHover);
}
ball.addEventListener('pointerup', finishDrag);
ball.addEventListener('pointercancel', finishDrag);
ball.addEventListener('lostpointercapture', finishDrag);
ball.addEventListener('click', event => {
  if (dragged && event.detail !== 0) return;
  action('show');
});
ball.addEventListener('contextmenu', async event => {
  event.preventDefault();
  if (menu) return;
  menu = true;
  syncHover();
  await action('menu');
  menu = false;
  restoreHover();
});
listen('ball-cloud-motion', ({ payload }) => {
  if (payload.kind === 'request') {
    if (shortcutHover && acceptsCloudMotion() && !draggingInput && !menu) {
      invoke('ball_cloud_action', { action: 'animate' }).catch(notify);
    }
  } else {
    receiveCloudMotion(payload);
  }
}).catch(console.error);
cloudStatic.addEventListener('change', () => {
  if (cloudStatic.matches && cloudCue) {
    receiveCloudMotion({ kind: 'clear' });
    invoke('ball_cloud_action', { action: 'clear-motion' }).catch(notify);
  }
});
function stopCompletion() {
  clearTimeout(completionTimer);
  completionTimer = 0;
}

function acknowledgeCompletion() {
  if (!visible || pointer || draggingInput || menu) return;
  stopCompletion();
  completionTimer = setTimeout(() => {
    completionTimer = 0;
    reportStatus();
  }, 700);
}

const transferIndex = new Map();
function updateTransfers(transfers) {
  transferIndex.clear();
  for (const item of transfers) transferIndex.set(item.log.id, item);
  const completed = downloads.some(previous =>
    transferIndex.get(previous.log.id)?.stage === '已解密'
    && (transferStages[previous.stage] || previous.stage === '等待解密'));
  downloads = transfers;
  if (completed) acknowledgeCompletion();
  reportStatus();
}

function updateTask(task) {
  const previousTask = tasks.get(task.id);
  const elapsedChanged = previousTask?.elapsed_ms !== task.elapsed_ms || previousTask?.state !== task.state;
  if (['waiting', 'running', 'deferred'].includes(task.state) || task.waiting_retry) {
    tasks.set(task.id, { ...task, measured: elapsedChanged ? performance.now() : previousTask.measured });
  } else tasks.delete(task.id);
  if (task.completion_feedback && task.state === 'succeeded' && !task.error && previousTask?.state === 'running') {
    acknowledgeCompletion();
  }
}
function reportStatus() {
  const active = [...tasks.values()].filter(task => ['waiting', 'running', 'deferred'].includes(task.state) || task.waiting_retry);
  const working = active.find(task => task.state === 'running' && !task.waiting_retry);
  const downloading = downloads.find(item => Object.hasOwn(transferStages, item.stage));
  const pendingDownloads = downloads.filter(item => item.stage === '等待下载').length;
  const pendingDecryptions = downloads.filter(item => item.stage === '等待解密').length;
  const authorization = downloads.find(item => ['未登录', '授权已过期'].includes(item.stage));
  const deferred = active.filter(task => task.state === 'deferred').length;
  const retrying = active.find(task => task.waiting_retry);
  const installer = ['downloading', 'verifying'].includes(update.state);
  const preparingUpdate = update.state === 'waiting';
  const availableUpdate = update.state === 'available' && update.candidate?.version;
  const queued = active.length - Number(Boolean(working));
  const unavailable = (monitor.folders || []).some(folder => ['partial', 'unavailable'].includes(folder.state));
  const failed = desktopAlert;
  const paused = config.monitor_enabled === false;
  const hasWarning = unavailable || failed;
  const total = downloading ? downloading.total : update.candidate?.size;
  const bytes = downloading ? downloading.received : update.bytes;
  const stage = downloading ? transferStages[downloading.stage] : update.state === 'verifying' ? 'verify' : 'down';
  const fraction = ['up', 'down'].includes(stage) && total > 0
    ? Math.min(1, Math.max(0, (bytes || 0) / total)) : null;
  const percent = fraction === null ? null : Math.min(100, Math.floor((bytes || 0) * 100 / total));
  const transfer = downloading || installer ? { stage, fraction, percent, installer: !downloading } : null;
  const busy = active.length || pendingDownloads || pendingDecryptions;
  if (!initialized || preparingUpdate || draggingInput || hasWarning || transfer || busy || authorization) stopCompletion();

  let state = 'idle';
  if (!initialized) state = 'initializing';
  else if (preparingUpdate) state = 'paused';
  else if (acceptedInput) state = 'drop';
  else if (hasWarning) state = 'warning';
  else if (transfer) state = 'download';
  else if (busy) state = 'work';
  else if (authorization) state = 'authorization';
  else if (completionTimer) state = 'complete';
  else if (duty.available && ['smart_gap', 'resume'].includes(duty.reason)) state = 'information';
  else if (paused) state = 'paused';
  else if (availableUpdate) state = 'update';
  else if (duty.available && duty.self_online === false) state = 'offline';
  else if (duty.available && duty.self_online === true) {
    state = ['gap', 'smart_gap', 'alone'].includes(duty.reason) ? 'information' : 'reception';
  }
  setArtwork(state, Boolean(working), hasWarning, transfer);
  if (cloudCue && !acceptsCloudMotion()) {
    receiveCloudMotion({ kind: 'clear' });
    invoke('ball_cloud_action', { action: 'clear-motion' }).catch(notify);
  }
  const lines = [];
  let filename = null;
  if (!initialized) lines.push('正在初始化服务');
  else if (preparingUpdate) lines.push('准备更新 · 暂停接收');
  const warnings = [unavailable && '监控文件夹不可用', failed && '日志包处理异常'].filter(Boolean);
  if (warnings.length) lines.push(warnings.join(' · '));
  const queuedTransfers = [
    pendingDownloads && '待下载 ' + pendingDownloads + ' 份',
    pendingDecryptions && '待解密 ' + pendingDecryptions + ' 份',
  ].filter(Boolean);
  if (transfer) {
    filename = downloading?.log.name;
    const progress = percent === null ? '' : percent + '%';
    const step = downloading ? ({ down: '正在下载', up: '正在上传', waiting: '正在获取结果', verify: '正在核验', extract: '正在解压' })[stage]
      : stage === 'verify' ? '正在核验安装包' : '正在下载安装包';
    if (filename) lines.push('云端：' + filename);
    lines.push([step, progress, ...queuedTransfers].filter(Boolean).join(' · '));
  } else if (queuedTransfers.length) {
    lines.push(queuedTransfers.join(' · '));
  }
  if (working) {
    const workingName = working.source.split(/[\\/]/).pop();
    const seconds = Math.floor(((working.elapsed_ms || 0) + performance.now() - working.measured) / 1000);
    filename ||= workingName;
    const step = working.stage === '正在解析设备、磁盘与硬件诊断' ? '正在诊断硬件' : working.stage || '正在分析';
    const progress = [step, '已用 ' + seconds + ' 秒', queued ? '排队 ' + queued + ' 份' : ''].filter(Boolean).join(' · ');
    if (lines.length > 2) lines.push(progress);
    else lines.push('分析：' + workingName, progress);
  } else if (queued) {
    const waiting = [
      deferred && '等待文件写入完成 · ' + deferred + ' 份',
      retrying && (retrying.stage || '等待自动重试'),
      queued > deferred && (!retrying || queued > 1) && '排队 ' + (queued - deferred) + ' 份',
    ].filter(Boolean);
    lines.push(waiting.join(' · ') || '排队中');
  }
  if (authorization) lines.push(authorization.stage === '未登录' ? '解密未登录 · 请在任务列表登录' : '解密登录已过期 · 请重新登录');
  if (!lines.length && state === 'complete') lines.push('任务已完成');
  if (!lines.length && state === 'update') lines.push('发现新版本 ' + availableUpdate, '右键查看更新');
  if (!lines.length && duty.available && !preparingUpdate && ['idle', 'offline', 'information', 'reception'].includes(state)) {
    lines.push(...dutyLines());
  }
  if (paused && !preparingUpdate && lines.length < 4) {
    lines.push(lines.length ? '自动监控已暂停' : '自动监控已暂停 · 可手动分析');
  }
  if (!lines.length) lines.push(config.watch_dirs?.length ? '就绪 · 监控中' : '就绪 · 未配置监控');
  ball.setAttribute('aria-description', lines.join('，'));
  // 有任务时持续显示进度；空闲提示才等待鼠标悬停。
  const allowed = visible && Boolean(busy || transfer || hoverReady) && !pointer && !draggingInput && !menu;
  const displayed = lines.slice(0, 4);
  const textWidth = allowed ? Math.max(...displayed.map(line => statusMeasure.measureText(line).width)) : 0;
  const reminder = duty.available && duty.fact && displayed.includes(duty.fact) ? duty.reason : '';
  sendStatus(allowed ? { lines: displayed, textWidth, warning: hasWarning, filename, reminder } : null);
  const tick = allowed && working;
  if (tick && !clock) clock = setInterval(reportStatus, 1000);
  if (!tick && clock) { clearInterval(clock); clock = 0; }
}
listen('ball-file-drop', async ({ payload }) => {
  if (payload.type === 'enter') {
    const sequence = ++inputSequence;
    draggingInput = true;
    acceptedInput = false;
    syncHover();
    try {
      await invoke('ball_drop', { inputs: payload.paths, commit: false });
      if (sequence === inputSequence) acceptedInput = true;
    } catch { /* 松开后显示校验原因，拖出或取消时正常恢复。 */ }
    reportStatus();
  } else if (payload.type === 'drop' || payload.type === 'leave') {
    inputSequence++;
    draggingInput = acceptedInput = false;
    if (payload.type === 'drop') {
      try { await invoke('ball_drop', { inputs: payload.paths, commit: true }); }
      catch (error) { notify(error); }
    }
    restoreHover();
  }
});
(async () => {
  await listen('ball-status-ready', () => {
    // 静默启动时，排队气泡可能先于气泡窗口准备好，首帧就绪后补发当前状态。
    lastStatus = '';
    reportStatus();
  });
  await listen('ball-visibility', ({ payload }) => {
    const wasVisible = visible;
    setArtworkVisible(payload.visible);
    if (!payload.visible) {
      stopCompletion();
      setHover(false);
    }
    else if (!wasVisible) restoreHover();
  });
  await listen('tauri-update', ({ payload }) => { update = payload; reportStatus(); });
  await listen('tauri-update-progress', ({ payload }) => {
    if (update.state === 'downloading') {
      update.bytes = Math.max(update.bytes || 0, payload);
      reportStatus();
    }
  });
  update = await invoke('update_status');
  const touched = new Set();
  let receivedCloud = false, receivedDuty = false;
  await listen('core-event', ({ payload: event }) => {
    if (event.event === 'task') {
      if (!initialized) touched.add(event.data.id);
      updateTask(event.data);
    } else if (event.event === 'removed') {
      if (!initialized) touched.add(event.data);
      if (!tasks.delete(event.data)) return;
    } else if (event.event === 'config') config = event.data;
    else if (event.event === 'monitor_status') monitor = event.data;
    else return;
    reportStatus();
  });
  await listen('cloud-state', ({ payload }) => { receivedCloud = true; updateTransfers(payload.transfers); });
  await listen('cloud-progress', ({payload}) => {
    const item = transferIndex.get(payload.id);
    if (!item || item.stage !== payload.stage) return;
    item.received = payload.received;
    item.total = payload.total;
    reportStatus();
  });
  await listen('ticket-state', ({ payload }) => { receivedDuty = true; duty = payload.view; reportStatus(); });
  await listen('desktop-alert', ({ payload }) => { desktopAlert = payload; reportStatus(); });
  const [tickets, cloud, snapshot] = await Promise.all([
    invoke('ticket_request', { action: 'state', args: {} }),
    invoke('cloud_request', { action: 'state', args: {} }),
    invoke('core_request', { method: 'ball_snapshot', args: {} }),
  ]);
  if (!receivedDuty) duty = tickets.view;
  if (!receivedCloud) updateTransfers(cloud.transfers);
  for (const task of snapshot.tasks) if (!touched.has(task.id)) updateTask(task);
  touched.clear();
  if (!Object.keys(config).length) config = snapshot.config;
  if (!Object.keys(monitor).length) monitor = snapshot.monitor;
  initialized = true;
  reportStatus();
  await action('sync-status');
})().catch(console.error);
