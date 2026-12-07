const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;
const tasks = new Map();
let config = {}, monitor = {}, downloads = [], duty = {};
let pointer = null, dragged = false, menu = false, draggingInput = false, acceptedInput = false, inputSequence = 0;
let initialized = false, preparingUpdate = false, availableUpdate = '', desktopAlert = false;
let background = false, hoverReady = false, hoverTimer = 0, clock = 0;
const dutyHover = new Set();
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

function syncHover() {
  clearTimeout(hoverTimer);
  const overTarget = hover || dutyHover.size > 0;
  const showing = lastStatus !== '' && lastStatus !== 'null';
  hoverReady = overTarget && (hoverReady || showing);
  if (overTarget && !hoverReady) {
    hoverTimer = setTimeout(() => { hoverReady = true; reportStatus(); }, 300);
  }
  reportStatus();
}

function dutyLines() {
  if (!duty.available) return [];
  const status = duty.self_online === true ? '在线' : duty.self_online === false ? '离线' : '状态未知';
  return [[duty.shift, status].filter(Boolean).join(' · '), duty.countdown, duty.fact].filter(Boolean);
}
ball.onpointerenter = () => setHover(true);
ball.onpointerleave = () => setHover(false);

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
  reportStatus();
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
  operation.finally(reportStatus);
}
ball.addEventListener('pointerup', finishDrag);
ball.addEventListener('pointercancel', finishDrag);
ball.addEventListener('lostpointercapture', finishDrag);
ball.addEventListener('click', event => {
  if (dragged && event.detail !== 0) return;
  sendStatus(null);
  if (requested === 'update' && !preparingUpdate) {
    invoke('open_update').then(() => invoke('install_update')).catch(notify);
  } else action('show');
});
ball.addEventListener('contextmenu', async event => {
  event.preventDefault();
  if (menu) return;
  menu = true;
  sendStatus(null);
  await action('menu');
  menu = false;
  reportStatus();
});
function updateTask(task) {
  const previousTask = tasks.get(task.id);
  const elapsedChanged = previousTask?.elapsed_ms !== task.elapsed_ms || previousTask?.state !== task.state;
  tasks.set(task.id, { ...task, measured: elapsedChanged ? performance.now() : previousTask.measured });
}
function reportStatus() {
  const active = [...tasks.values()].filter(task => ['waiting', 'running', 'deferred'].includes(task.state) || task.waiting_retry);
  const working = active.find(task => task.state === 'running' && !task.waiting_retry);
  const downloading = downloads.find(item => ['下载中', '上传中', '获取结果', '解压中'].includes(item.stage));
  const pendingDownloads = downloads.filter(item => ['等待下载', '等待解密'].includes(item.stage)).length;
  const hasWork = active.length > 0 || Boolean(downloading) || pendingDownloads > 0;
  const queued = active.length - Number(Boolean(working));
  const unavailable = (monitor.folders || []).some(folder => ['partial', 'unavailable'].includes(folder.state));
  const failed = desktopAlert;
  const paused = config.monitor_enabled === false;
  const hasWarning = unavailable || failed;
  const downloadProgress = downloading?.total ? Math.min(1, downloading.received / downloading.total) : null;
  const state = acceptedInput ? 'drop' : !initialized ? 'idle' : hasWarning ? 'warning' : downloading ? 'download' : active.length || pendingDownloads ? 'work' : availableUpdate && !preparingUpdate ? 'update' : duty.available && duty.self_online === false ? 'offline' : duty.available && duty.self_online === true && ['gap', 'alone'].includes(duty.reason) ? 'information' : duty.available && duty.self_online === true ? 'reception' : paused ? 'paused' : 'idle';
  setArtwork(state, Boolean(working), hasWarning, downloadProgress);
  const lines = [];
  let filename = null;
  if (!initialized) lines.push('服务初始化中');
  else if (unavailable) lines.push('监控文件夹不可用');
  else if (failed) lines.push('日志包处理异常');
  if (downloading) {
    filename = downloading.log.name;
    const progress = downloadProgress === null ? '' : Math.floor(downloadProgress * 100) + '%';
    lines.push('云端：' + filename, [downloading.stage, progress, pendingDownloads ? '待下载 ' + pendingDownloads : ''].filter(Boolean).join(' · '));
  } else if (pendingDownloads) {
    lines.push('待下载 ' + pendingDownloads + ' 份');
  }
  if (working) {
    const workingName = working.source.split(/[\\/]/).pop();
    const seconds = Math.floor(((working.elapsed_ms || 0) + performance.now() - working.measured) / 1000);
    filename ||= workingName;
    const progress = [working.stage || '正在分析', '已用 ' + seconds + ' 秒', queued ? '排队 ' + queued : ''].filter(Boolean).join(' · ');
    if (lines.length > 2) lines.push('分析：' + progress + ' · ' + workingName);
    else lines.push('分析：' + workingName, progress);
  } else if (queued) {
    lines.push('等待分析 · ' + queued + ' 个任务');
  }
  if (!lines.length && state === 'update') lines.push('发现新版本 ' + availableUpdate, '点击立即更新');
  if (!lines.length && preparingUpdate) lines.push('准备更新 · 暂停接收');
  if (!lines.length && duty.available && !preparingUpdate && ['idle', 'offline', 'information', 'reception'].includes(state)) {
    lines.push(...dutyLines());
  }
  if (paused && (active.length || !lines.length)) lines.push(active.length ? '监控已暂停' : '监控已暂停 · 可手动分析');
  if (!lines.length) lines.push(config.watch_dirs?.length ? '就绪 · 监控中' : '就绪 · 未配置监控');
  ball.setAttribute('aria-description', lines.join('，'));
  const automatic = background && hasWork;
  const allowed = visible && !pointer && !draggingInput && !menu && (hoverReady || automatic);
  const ticket = hoverReady && dutyHover.size > 0 && duty.available;
  const displayed = ticket ? dutyLines() : lines.slice(0, 4);
  const textWidth = allowed ? Math.max(...displayed.map(line => statusMeasure.measureText(line).width)) : 0;
  sendStatus(allowed ? { lines: displayed, textWidth, warning: !ticket && hasWarning, filename: ticket ? null : filename } : null);
  const tick = allowed && working && !ticket;
  if (tick && !clock) clock = setInterval(reportStatus, 1000);
  if (!tick && clock) { clearInterval(clock); clock = 0; }
}
listen('ball-file-drop', async ({ payload }) => {
  if (payload.type === 'enter') {
    const sequence = ++inputSequence;
    draggingInput = true;
    acceptedInput = false;
    reportStatus();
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
    reportStatus();
  }
});
(async () => {
  await listen('ball-visibility', ({ payload }) => {
    background = payload.background;
    setArtworkVisible(payload.visible);
    if (!payload.visible) {
      dutyHover.clear();
      setHover(false);
    } else {
      reportStatus();
    }
  });
  const setDutyHover = (surface, entered) => {
    if (entered) dutyHover.add(surface);
    else dutyHover.delete(surface);
    syncHover();
  };
  await listen('ball-duty-hover', ({ payload }) => setDutyHover(payload.surface, payload.entered));
  await listen('ball-duty-hidden', ({ payload }) => setDutyHover(payload, false));
  const updateState = state => {
    preparingUpdate = state.state === 'waiting';
    availableUpdate = state.state === 'available' ? state.candidate?.version || '' : '';
    reportStatus();
  };
  await listen('tauri-update', ({ payload }) => updateState(payload));
  updateState(await invoke('update_status'));
  await listen('core-event', ({ payload: event }) => {
    if (event.event === 'task') updateTask(event.data);
    if (event.event === 'removed') tasks.delete(event.data);
    if (event.event === 'config') config = event.data;
    if (event.event === 'monitor_status') monitor = event.data;
    reportStatus();
  });
  await listen('cloud-state', ({ payload }) => { downloads = payload.transfers; reportStatus(); });
  await listen('ticket-state', ({ payload }) => { duty = payload.view; reportStatus(); });
  await listen('desktop-alert', ({ payload }) => { desktopAlert = payload; reportStatus(); });
  duty = (await invoke('ticket_request', { action: 'state', args: {} })).view;
  downloads = (await invoke('cloud_request', { action: 'state', args: {} })).transfers;
  const snapshot = await invoke('core_request', { method: 'snapshot', args: {} });
  for (const task of snapshot.tasks) if (!tasks.has(task.id)) updateTask(task);
  config = snapshot.config; monitor = snapshot.monitor;
  initialized = true;
  await action('sync-status');
})().catch(console.error);
