const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;
const tasks = new Map();
const recentFailures = new Set();
const failedTasks = new Map();
const dismissedActions = new Set();
let completedReport = null, reportTimer = 0;
let config = {}, monitor = {}, downloads = [], duty = {};
let pointer = null, dragged = false, menu = false, draggingInput = false, acceptedInput = false, inputSequence = 0;
let initialized = false, update = {}, desktopAlert = false;
let assistantOpen = false;
let completionTimer = 0, progressWidth = 0;
const transferStages = {
  '下载中': 'down', '下载结果': 'down', '上传中': 'up', '解密中': 'waiting', '获取结果': 'waiting',
  '核验中': 'verify', '解压中': 'extract',
};
let hoverReady = false, hoverTimer = 0, clock = 0;
let shortcutTimer = 0, shortcutHover = false, shortcutWrite = Promise.resolve();
let statusWrite = Promise.resolve(), lastStatus = '';
const statusMeasure = document.createElement('canvas').getContext('2d');
const statusFont = '13px ' + getComputedStyle(document.documentElement).getPropertyValue('--status-font').trim();

function sendStatus(status) {
  const next = JSON.stringify(status);
  if (next === lastStatus) return;
  lastStatus = next;
  statusWrite = statusWrite.then(() => invoke('ball_status', { status })).catch(console.error);
}

function setHover(entered) {
  setHoverArtwork(entered);
  syncHover();
}

function syncShortcut(overTarget) {
  overTarget &&= !assistantOpen;
  if (overTarget === shortcutHover && visible && !pointer && !draggingInput && !menu) return;
  shortcutHover = overTarget;
  clearTimeout(shortcutTimer);
  const send = action => {
    shortcutWrite = shortcutWrite.then(() => invoke('ball_cloud_action', { action })).catch(notify);
  };
  if (!visible || pointer || draggingInput || menu || assistantOpen) send('hide');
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

function statusLine(kind, ...parts) {
  return { kind, parts };
}

function lineWidth({ kind, parts }) {
  // 跟随气泡的列间距和在线圆点测宽，给加粗的数值预留空间。
  statusMeasure.font = ['primary', 'metrics', 'reminder'].includes(kind) ? '600 ' + statusFont : statusFont;
  const spacing = (parts.length - 1) * 12 + (kind.startsWith('shift') ? 11 : 0);
  return parts.reduce((width, text) => width + statusMeasure.measureText(text).width, spacing);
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
  pointer = { id: event.pointerId, x: event.screenX, y: event.screenY, lastX: event.screenX, scale: devicePixelRatio };
  dragPose = null;
  dragged = false;
  pressed = true;
  ball.setAttribute('data-pressed', '');
  stopIdleArtwork();
  stopHoverAction(true);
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
  moveDragArtwork(event.screenX - pointer.lastX);
  pointer.lastX = event.screenX;
  nextPosition = [Math.round(x * pointer.scale), Math.round(y * pointer.scale)];
  if (!moveFrame) moveFrame = requestAnimationFrame(() => { moveFrame = 0; flush(); });
});
function finishDrag(event) {
  if (pointer?.id !== event.pointerId) return;
  pointer = null;
  pressed = false;
  ball.removeAttribute('data-pressed');
  frozen = false;
  if (dragged) {
    cancelAnimationFrame(moveFrame); moveFrame = 0;
    if (event.type === 'pointerup') flush(); else nextPosition = null;
    queue(event.type === 'pointerup' ? 'drag-end' : 'drag-cancel');
    finishDragArtwork(event.type === 'pointerup');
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
  if (!task.historical && task.state === 'failed' && !task.waiting_retry) failedTasks.set(task.id, task);
  else failedTasks.delete(task.id);
  if (!task.historical && task.state === 'failed' && !task.waiting_retry) recentFailures.add(task.id);
  else recentFailures.delete(task.id);
  const previousTask = tasks.get(task.id);
  const elapsedChanged = previousTask?.elapsed_ms !== task.elapsed_ms || previousTask?.state !== task.state;
  if (['waiting', 'running', 'deferred'].includes(task.state) || task.waiting_retry) {
    tasks.set(task.id, { ...task, measured: elapsedChanged ? performance.now() : previousTask.measured });
  } else tasks.delete(task.id);
  if (task.completion_feedback && task.state === 'succeeded' && !task.error && previousTask?.state === 'running') {
    acknowledgeCompletion();
    if (task.report) {
      completedReport = task;
      clearTimeout(reportTimer);
      reportTimer = setTimeout(() => { completedReport = null; reportStatus(); }, 12000);
    }
  }
}

function nextOperation(authorizations) {
  const name = task => task.serial || task.name || task.source?.split(/[\\/]/).pop() || '日志';
  const operation = (kind, id, title, detail, label, revision = '') => ({
    kind, id, title, detail, label, key: `${kind}:${id}:${revision}`,
  });
  const options = [];
  for (const row of authorizations) {
    if (row.log?.id) options.push(operation('login', row.log.id,
      row.stage === '未登录' ? '解密未登录' : '解密授权已过期', name(row.log), '登录并继续', row.stage));
  }
  for (const row of downloads) {
    if (!row.hidden && ((!row.core && !row.covered && row.stage === '失败') || row.stage === '已解密 · 待登记')) {
      options.push(operation('cloud-retry', row.log.id, row.stage === '失败' ? '处理失败' : '已解密 · 待登记', name(row.log), '重试', row.error));
    }
  }
  for (const task of [...failedTasks.values()].reverse()) {
    if (!task.directory && !task.source_incomplete) options.push(operation('retry', task.id,
      '处理失败', name(task), /\.zip$/i.test(task.source) ? '重试解压' : '重试分析', task.time));
  }
  if (completedReport) options.push(operation('report', completedReport.id, '分析完成', name(completedReport), '打开报告', completedReport.time));
  for (const key of dismissedActions) if (!options.some(item => item.key === key)) dismissedActions.delete(key);
  return options.find(item => !dismissedActions.has(item.key));
}
function reportStatus() {
  const active = [...tasks.values()].filter(task => ['waiting', 'running', 'deferred'].includes(task.state) || task.waiting_retry);
  const runningTasks = active.filter(task => task.state === 'running' && !task.waiting_retry);
  const working = runningTasks[0];
  // 下载和解密可以同时进行，优先显示仍在传输的字节进度。
  const downloading = downloads.find(item => ['下载中', '上传中', '下载结果'].includes(item.stage))
    || downloads.find(item => Object.hasOwn(transferStages, item.stage));
  const pendingDownloads = downloads.filter(item => item.stage === '等待下载').length;
  const pendingDecryptions = downloads.filter(item => item.stage === '等待解密').length;
  const authorizations = downloads.filter(item => !item.hidden && ['未登录', '授权已过期'].includes(item.stage));
  const authorization = authorizations[0];
  const deferred = active.filter(task => task.state === 'deferred').length;
  const retrying = active.find(task => task.waiting_retry);
  const installer = ['downloading', 'verifying'].includes(update.state);
  const preparingUpdate = update.state === 'waiting';
  const availableUpdate = update.state === 'available' && update.candidate?.version;
  const queued = active.filter(task => task.state === 'waiting' && !task.waiting_retry).length;
  const unavailable = (monitor.folders || []).some(folder => ['partial', 'unavailable'].includes(folder.state));
  // 桌面通知只覆盖部分坏包，普通分析和传输失败也需要在小弧上提示。
  const failureCount = recentFailures.size + downloads.filter(row => !row.core && !row.covered && row.stage === '失败').length;
  const failed = desktopAlert || failureCount > 0;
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
  else if (transfer) state = 'download';
  else if (busy) state = 'work';
  else if (hasWarning) state = 'warning';
  else if (authorization) state = 'authorization';
  else if (completionTimer) state = 'complete';
  // 持平仍可触发上线通知，机器人按正常在线或离线状态显示。
  else if (duty.available && (duty.reason === 'smart_gap' || (duty.reason === 'resume' && !duty.resume_tied))) state = 'information';
  else if (paused) state = 'paused';
  else if (availableUpdate) state = 'update';
  else if (duty.available && duty.self_online === false) state = 'offline';
  else if (duty.available && duty.self_online === true) {
    state = ['gap', 'smart_gap', 'alone'].includes(duty.reason) ? 'information' : 'reception';
  }
  setArtwork(state, Boolean(working), hasWarning || Boolean(authorization), transfer);
  const lines = [];
  // 先放需要处理的异常，再给每个活动任务保留一行。空间紧张时先收起文件名。
  if (authorization) lines.push(statusLine('warning', authorization.stage === '未登录'
    ? '解密未登录，请在任务列表登录' : '解密授权已过期，请重新登录'));
  const warnings = [unavailable && '监控文件夹不可用', failed && (failureCount ? `处理失败 ${failureCount} 份` : '日志包处理异常')].filter(Boolean);
  if (warnings.length) lines.push(statusLine('warning', warnings.join(' · ')));
  const queuedTransfers = [
    pendingDownloads && '待下载 ' + pendingDownloads + ' 份',
    pendingDecryptions && '待解密 ' + pendingDecryptions + ' 份',
  ].filter(Boolean).join(' · ');
  const parallel = (transfer || queuedTransfers) && active.length;
  if (!parallel || lines.length < 2) {
    if (!initialized) lines.push(statusLine('primary', '正在初始化'));
    else if (preparingUpdate) lines.push(statusLine('primary', '准备更新 · 暂停接收'));
  }
  if (transfer) {
    const progress = percent === null ? '' : percent + '%';
    const step = downloading ? ({ down: '正在下载', up: '正在上传', waiting: downloading.stage === '解密中' ? '正在解密' : '正在获取结果', verify: '正在核验', extract: '正在解压' })[stage]
      : stage === 'verify' ? '正在核验安装包' : '正在下载安装包';
    if (parallel || lines.length >= 2) {
      lines.push(statusLine('primary', step, [progress, queuedTransfers].filter(Boolean).join(' · ')));
      if (downloading?.log.name && runningTasks.length < 2 && lines.length < (parallel ? 3 : 4)) lines.push(statusLine('filename', downloading.log.name));
    } else {
      lines.push(statusLine('primary', step, progress));
      if (downloading?.log.name) lines.push(statusLine('filename', downloading.log.name));
      if (queuedTransfers) lines.push(statusLine('detail', queuedTransfers));
    }
  } else if (queuedTransfers.length) {
    lines.push(statusLine('detail', queuedTransfers));
  }
  const waiting = [
    deferred && `等待文件写入完成 · ${deferred} 份`,
    retrying && (retrying.stage || '等待自动重试'),
    queued && `排队 ${queued} 份`,
  ].filter(Boolean).join(' · ');
  const seconds = task => Math.floor(((task.elapsed_ms || 0) + performance.now() - task.measured) / 1000);
  const stageName = task => task.stage === '正在解析设备、磁盘与硬件诊断' ? '正在诊断硬件' : task.stage || '正在分析';
  const filename = task => task.source.split(/[\\/]/).pop();
  // 四行以内展示各自的阶段和计时。异常、传输占用空间时合并数量，不把并行任务计作排队。
  if (runningTasks.length > 1) {
    const summary = `正在分析 ${runningTasks.length} 份`;
    const room = 4 - lines.length;
    if (runningTasks.length + Number(Boolean(waiting)) <= room) {
      if (runningTasks.length < room) lines.push(statusLine('primary', summary, waiting));
      for (const task of runningTasks) {
        lines.push(statusLine('job', task.serial || filename(task), stageName(task).replace(/^正在/, ''), `${seconds(task)} 秒`));
      }
    } else {
      lines.push(statusLine('primary', summary, waiting));
    }
  } else if (working) {
    const step = stageName(working);
    const elapsed = `已用 ${seconds(working)} 秒`;
    if (parallel || lines.length >= 2) {
      lines.push(statusLine('primary', step, [elapsed, waiting].filter(Boolean).join(' · ')));
      if (lines.length < 4) lines.push(statusLine('filename', filename(working)));
    } else {
      lines.push(statusLine('primary', step), statusLine('filename', filename(working)), statusLine('detail', elapsed, waiting));
    }
  } else if (waiting) lines.push(statusLine('detail', waiting));
  if (!lines.length && state === 'complete') lines.push(statusLine('primary', '任务已完成'));
  if (!lines.length && state === 'update') lines.push(statusLine('primary', '发现新版本 ' + availableUpdate), statusLine('detail', '右键悬浮球查看更新'));
  let reminder = '';
  if (!lines.length && duty.available && !preparingUpdate && ['idle', 'offline', 'information', 'reception'].includes(state)) {
    const status = duty.self_online === true ? '在线' : duty.self_online === false ? '离线' : '状态未知';
    lines.push(statusLine(duty.self_online ? 'shift-online' : 'shift', duty.shift, status));
    if (duty.countdown) lines.push(statusLine('primary', duty.countdown));
    if (duty.badge_detail.length) lines.push(statusLine('metrics', ...duty.badge_detail));
    if (duty.fact) lines.push(statusLine('reminder', duty.fact));
    reminder = duty.reason;
  }
  if (paused && !preparingUpdate && lines.length < 4) {
    if (lines.length) lines.push(statusLine('detail', '监控已暂停'));
    else lines.push(statusLine('primary', '监控已暂停'), statusLine('detail', '仍可手动分析'));
  }
  if (!lines.length) lines.push(statusLine('detail', config.watch_dirs?.length ? '就绪 · 监控中' : '就绪 · 未配置监控'));
  ball.setAttribute('aria-description', lines.flatMap(line => line.parts).join('，'));
  // 有任务时持续显示进度；空闲提示才等待鼠标悬停。
  const allowed = visible && !assistantOpen && Boolean(busy || transfer || hoverReady) && !pointer && !draggingInput && !menu;
  if (!busy && !transfer) progressWidth = 0;
  let textWidth = allowed ? Math.max(...lines.map(lineWidth)) : 0;
  if (allowed && (busy || transfer)) {
    progressWidth = Math.max(progressWidth, Math.ceil(textWidth / 16) * 16);
    textWidth = progressWidth;
  }
  const candidate = nextOperation(authorizations);
  const operation = visible && !assistantOpen && !pointer && !draggingInput && !menu && !preparingUpdate
    && !(busy || transfer) ? candidate : null;
  sendStatus(operation ? { action: operation, lines: [], textWidth: 218, reminder: '' }
    : allowed ? { lines, textWidth, reminder } : null);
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
      try {
        const ids = await invoke('ball_drop', { inputs: payload.paths, commit: true });
        if (ids.length) nodArtwork();
      }
      catch (error) { notify(error); }
    }
    restoreHover();
  }
});
(async () => {
  await listen('ball-operation-dismissed', ({ payload }) => { dismissedActions.add(payload); reportStatus(); });
  await listen('assistant-visibility', ({ payload }) => {
    assistantOpen = payload;
    syncHover();
  });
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
      const removedFailure = recentFailures.delete(event.data);
      failedTasks.delete(event.data);
      if (completedReport?.id === event.data) completedReport = null;
      if (!tasks.delete(event.data) && !removedFailure) return;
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
  await listen('desktop-alert', ({ payload }) => {
    desktopAlert = payload;
    if (!payload) recentFailures.clear();
    reportStatus();
  });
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
