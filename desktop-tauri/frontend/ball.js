const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;
const tasks = new Map();
const failedTasks = new Map();
const dismissedActions = new Set();
let ignoredFailures = new Set(), ignoreWrite = Promise.resolve();
let completedReport = null, reportTimer = 0;
let config = {}, monitor = {}, downloads = [], duty = {};
let pointer = null, dragged = false, menu = false, draggingInput = false, acceptedInput = false, inputSequence = 0;
let initialized = false, update = {};
let updateReminder = null, reminderTimer = 0;
let assistantOpen = false;
let completionTimer = 0, progressWidth = 0;
const transferStages = {
  '尝试 Apple TV 解密': 'waiting',
  '下载中': 'down', '下载结果': 'down', '上传中': 'up', '解密中': 'waiting', '解密响应较慢': 'waiting', '获取结果': 'waiting',
  '核验中': 'verify', '解压中': 'extract',
};
let hoverReady = false, hoverTimer = 0, clock = 0;
let statusInteractive = false, statusHovered = false, statusLeaveTimer = 0;
let shortcutTimer = 0, shortcutHover = false, shortcutWrite = Promise.resolve();
let statusWrite = Promise.resolve(), lastStatus = '';
const statusMeasure = document.createElement('canvas').getContext('2d');
const statusFont = '13px ' + getComputedStyle(document.documentElement).getPropertyValue('--status-font').trim();

function sendStatus(status) {
  statusInteractive = Boolean(status?.action || status?.lines.some(line => line.dismiss));
  if (!statusInteractive) {
    statusHovered = false;
    hoverReady &&= hover;
    clearTimeout(statusLeaveTimer);
    statusLeaveTimer = 0;
  }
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
  if (overTarget || !visible || pointer || draggingInput || menu || assistantOpen) {
    clearTimeout(statusLeaveTimer);
    statusLeaveTimer = 0;
    if (!overTarget) statusHovered = false;
  } else if (hoverReady && statusInteractive) {
    // 球体和气泡是两个原生窗口，留出跨过间隙点击按钮的时间。
    waitForStatusPointer();
  }
  hoverReady &&= overTarget || statusHovered || Boolean(statusLeaveTimer);
  if (overTarget && !hoverReady) {
    hoverTimer = setTimeout(() => { hoverReady = true; reportStatus(); }, 300);
  }
  reportStatus();
}

function waitForStatusPointer() {
  clearTimeout(statusLeaveTimer);
  statusLeaveTimer = statusHovered ? 0 : setTimeout(() => {
    statusLeaveTimer = 0;
    if (!hover) hoverReady = false;
    reportStatus();
  }, 420);
}

function statusLine(kind, ...parts) {
  return { kind, parts };
}

function lineWidth({ kind, parts, dismiss }) {
  // 跟随气泡的列间距和在线圆点测宽，给加粗的数值预留空间。
  statusMeasure.font = ['primary', 'metrics', 'reminder'].includes(kind) ? '600 ' + statusFont : statusFont;
  const spacing = (parts.length - 1) * 12 + (kind.startsWith('shift') ? 11 : 0);
  return parts.reduce((width, text) => width + statusMeasure.measureText(text).width, spacing)
    + (dismiss ? statusMeasure.measureText(dismiss.label).width + 16 : 0);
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
let operation = Promise.resolve(), moveFrame = 0;
function queue(name) {
  operation = operation.then(() => action(name));
}
// 每次拖动独立保存相对起点的最新位移。IPC 忙时覆盖旧坐标，松手后先送达末帧再保存位置。
function flush(drag) {
  if (!drag.next || drag.sending) return;
  drag.sending = true;
  operation = operation.then(async () => {
    while (drag.next) {
      const delta = drag.next;
      drag.next = null;
      await action('drag-move', delta);
    }
    drag.sending = false;
  });
}
ball.addEventListener('pointerdown', event => {
  if (event.button !== 0 || pointer) return;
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
  pointer.next = [Math.round(x * pointer.scale), Math.round(y * pointer.scale)];
  if (!moveFrame && !pointer.sending) moveFrame = requestAnimationFrame(() => { moveFrame = 0; flush(pointer); });
});
function finishDrag(event) {
  if (pointer?.id !== event.pointerId) return;
  const drag = pointer;
  pointer = null;
  pressed = false;
  ball.removeAttribute('data-pressed');
  frozen = false;
  if (dragged) {
    cancelAnimationFrame(moveFrame); moveFrame = 0;
    if (event.type === 'pointerup') flush(drag); else drag.next = null;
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
  nodArtwork();
  completionTimer = setTimeout(() => {
    completionTimer = 0;
    reportStatus();
  }, 700);
}

// 只记录当前传输的采样点，切换文件、阶段或重新下载时从头计速。
let rateSample;
function transferDetail(item) {
  const now = performance.now();
  const bytes = item.received || 0;
  const key = JSON.stringify([item.log.id, item.stage]);
  if (rateSample?.key !== key || bytes < rateSample.bytes) {
    rateSample = {key, bytes, time: now};
  } else if (now - rateSample.time >= 600) {
    const speed = (bytes - rateSample.bytes) * 1000 / (now - rateSample.time);
    rateSample = {key, bytes, time: now, speed};
  }
  function size(value) {
    if (value < 1024) return Math.round(value) + ' B';
    if (value < 1048576) return (value / 1024).toFixed(1) + ' KiB';
    return (value / 1048576).toFixed(1) + ' MiB';
  }
  const amount = size(bytes) + (item.total ? ' / ' + size(item.total) : '');
  return statusLine('detail', amount, rateSample.speed == null ? '' : size(rateSample.speed) + '/s');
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

const noticeKey = (kind, id, revision) => JSON.stringify([kind, id, revision ?? '']);
const filename = task => task.name || task.source?.split(/[\\/]/).pop() || '日志';
const noticeName = task => task.serial || filename(task);
const ignore = keys => ({ keys, label: keys.length === 1 ? '忽略' : `忽略当前 ${keys.length} 条` });
const operationCard = (kind, id, title, detail, label, revision) => ({
  kind, id, title, detail, label, key: noticeKey(kind, id, revision),
});

const failureClock = new Intl.DateTimeFormat('zh-CN', {hour: '2-digit', minute: '2-digit'});
function failureTitle(task) {
  const type = task.label || task.log_type || '';
  const time = task.created?.match(/\d{2}:\d{2}/)?.[0] || (task.time
    ? failureClock.format(task.time) : '');
  return type + '处理失败' + (time ? ' · ' + time : '');
}
function failureNotices() {
  const cloud = downloads.filter(row => !row.hidden && !row.core && !row.covered && row.stage === '失败').map(row => {
    const title = row.decode_service_error ? '解密服务异常' : failureTitle(row.log);
    const detail = row.decode_service_error ? row.error : noticeName(row.log);
    const card = operationCard('cloud-retry', row.log.id, title, detail, '重试', row.failure_revision);
    return { key: card.key, file: !row.decode_service_error && row.log.name, card: { ...card, dismiss: ignore([card.key]) } };
  });
  const local = [...failedTasks.values()].reverse().map(task => {
    const card = operationCard('retry', task.id, failureTitle(task), noticeName(task),
      /\.zip$/i.test(task.source) ? '重试解压' : '重试分析', `${task.time}:${task.runs}`);
    return { key: card.key, file: filename(task), card: task.directory || task.source_incomplete ? null : { ...card, dismiss: ignore([card.key]) } };
  });
  const notices = [...cloud, ...local];
  // 同一设备一分钟内可能有多份同类日志。忽略第一份后，下一份仍需保留文件名。
  const seen = new Map();
  for (const item of notices) {
    if (!item.card || !item.file) continue;
    const name = item.card.title + '\n' + item.card.detail;
    const previous = seen.get(name);
    if (previous) {
      previous.card.detail = previous.file;
      item.card.detail = item.file;
    } else seen.set(name, item);
  }
  return notices;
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
  const authorizations = downloads.filter(item => !item.hidden && ['未登录', '授权已过期'].includes(item.stage)).map(row =>
    operationCard('login', row.log.id, row.stage === '未登录' ? '解密未登录' : '解密授权已过期',
      noticeName(row.log), '登录并继续', row.stage));
  const authorization = authorizations.find(card => !dismissedActions.has(card.key));
  const deferred = active.filter(task => task.state === 'deferred').length;
  const retrying = active.find(task => task.waiting_retry);
  const installer = ['downloading', 'verifying'].includes(update.state);
  const preparingUpdate = update.state === 'waiting';
  const availableUpdate = !update.skipped && update.automatic !== false && update.candidate?.version;
  const queued = active.filter(task => task.state === 'waiting' && !task.waiting_retry).length;
  const unavailable = (monitor.folders || []).filter(folder => ['partial', 'unavailable'].includes(folder.state))
    .map(folder => noticeKey('monitor', folder.path, folder.state));
  const visibleMonitor = unavailable.filter(key => !dismissedActions.has(key));
  // 气泡、计数和橙点使用同一份失败列表，关闭 Windows 通知不会更改任务提醒。
  const failures = initialized ? failureNotices().filter(item => !ignoredFailures.has(item.key)) : [];
  const failureCount = failures.length;
  const paused = config.monitor_enabled === false;
  const hasWarning = Boolean(unavailable.length || failureCount);
  const total = downloading ? downloading.total : update.candidate?.size;
  const bytes = downloading ? downloading.received : update.bytes;
  const stage = downloading ? transferStages[downloading.stage] : update.state === 'verifying' ? 'verify' : 'down';
  const fraction = ['up', 'down'].includes(stage) && total > 0
    ? Math.min(1, Math.max(0, (bytes || 0) / total)) : null;
  const percent = fraction === null ? null : Math.min(100, Math.floor((bytes || 0) * 100 / total));
  const transfer = downloading || installer ? { stage, fraction, percent, installer: !downloading } : null;
  const byteTransfer = downloading && ['down', 'up'].includes(stage);
  if (!byteTransfer) rateSample = null;
  const detail = byteTransfer && transferDetail(downloading);
  const busy = active.length || pendingDownloads || pendingDecryptions;
  if (!initialized || preparingUpdate || draggingInput || hasWarning || transfer || busy || authorizations.length) stopCompletion();

  let state = 'idle';
  if (!initialized) state = 'initializing';
  else if (preparingUpdate) state = 'paused';
  else if (acceptedInput) state = 'drop';
  else if (transfer) state = 'download';
  else if (busy) state = 'work';
  else if (hasWarning) state = 'warning';
  else if (authorizations.length) state = 'authorization';
  else if (completionTimer) state = 'complete';
  // 持平仍可触发上线通知，机器人按正常在线或离线状态显示。
  else if (duty.available && (duty.reason === 'smart_gap' || (duty.reason === 'resume' && !duty.resume_tied))) state = 'information';
  else if (paused) state = 'paused';
  else if (availableUpdate) state = 'update';
  else if (duty.available && duty.self_online === false) state = 'offline';
  else if (duty.available && duty.self_online === true) {
    state = ['gap', 'smart_gap', 'alone'].includes(duty.reason) ? 'information' : 'reception';
  }
  // 只在本人在线并达到接待差值提醒时显示超负荷。离线领先、仅本人在线和建议上线仍是普通提示。
  const overloaded = state === 'information' && duty.self_online && ['gap', 'smart_gap'].includes(duty.reason);
  setArtwork(overloaded ? 'overload' : state, Boolean(working), hasWarning || Boolean(authorizations.length), transfer);
  const lines = [];
  // 先放需要处理的异常，再给每个活动任务保留一行。空间紧张时先收起文件名。
  if (authorization) lines.push({
    ...statusLine('warning', authorization.title),
    dismiss: ignore([authorization.key]),
  });
  if (failureCount) lines.push({
    ...statusLine('warning', `处理失败 ${failureCount} 份`),
    dismiss: ignore(failures.map(item => item.key)),
  });
  if (visibleMonitor.length) lines.push({
    ...statusLine('warning', '监控文件夹不可用'),
    dismiss: { keys: visibleMonitor, label: '忽略' },
  });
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
    const step = downloading ? ({ down: '正在下载', up: '正在上传', waiting: downloading.stage === '解密响应较慢' ? downloading.stage : '正在' + downloading.stage.replace(/中$/, ''), verify: '正在核验', extract: '正在解压' })[stage]
      : stage === 'verify' ? '正在核验安装包' : '正在下载安装包';
    const compact = parallel || lines.length >= 2;
    const label = byteTransfer && downloading.log.label ? step + downloading.log.label + '日志' : step;
    const summary = statusLine('primary', label, compact ? [progress, queuedTransfers].filter(Boolean).join(' · ') : progress);
    if (['up', 'down'].includes(stage)) summary.progress = percent ?? -1;
    lines.push(summary);
    // 四行内优先保留并行分析和排队信息，悬停时再用剩余空间显示文件名与速率。
    const showQueue = !compact && queuedTransfers;
    const limit = 4 - Number(Boolean(parallel)) - Number(Boolean(showQueue));
    if (downloading?.log.name && (!byteTransfer || hoverReady) && runningTasks.length < 2 && lines.length < limit) {
      lines.push(statusLine('filename', downloading.log.name));
    }
    if (detail && hoverReady && lines.length < limit) lines.push(detail);
    if (showQueue) lines.push(statusLine('detail', queuedTransfers));
  } else if (queuedTransfers.length && (!active.length || lines.length < 3)) {
    lines.push(statusLine('detail', queuedTransfers));
  }
  const waiting = [
    deferred && `等待文件写入完成 · ${deferred} 份`,
    retrying && (retrying.stage || '等待自动重试'),
    queued && `排队 ${queued} 份`,
  ].filter(Boolean).join(' · ');
  const seconds = task => Math.floor(((task.elapsed_ms || 0) + performance.now() - task.measured) / 1000);
  const stageName = task => task.stage === '正在解析设备、磁盘与硬件诊断' ? '正在诊断硬件' : task.stage || '正在分析';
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
  if (!lines.length && state === 'update') lines.push(statusLine('primary', '发现新版本 v' + availableUpdate), statusLine('detail', '右键悬浮球查看更新'));
  let reminder = '';
  if (!lines.length && duty.available && !preparingUpdate
      && ['idle', 'offline', 'information', 'reception', 'warning', 'authorization'].includes(state)) {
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
  const allowed = visible && !assistantOpen
    && Boolean(busy || transfer || hoverReady && (hover || lines.some(line => line.dismiss)))
    && !pointer && !draggingInput && !menu;
  if (!busy && !transfer) progressWidth = 0;
  let textWidth = allowed ? Math.max(...lines.map(lineWidth)) : 0;
  if (allowed && (busy || transfer)) {
    progressWidth = transfer ? 224 : Math.max(progressWidth, Math.ceil(textWidth / 16) * 16);
    textWidth = progressWidth;
  }
  const failureCards = failures.flatMap(item => item.card ? [item.card] : []);
  const pendingCards = downloads.filter(row => !row.hidden && row.stage === '已解密 · 待登记').map(row =>
    operationCard('cloud-retry', row.log.id, row.stage, noticeName(row.log), '重试', row.error));
  const reportCard = completedReport && operationCard('report', completedReport.id, '分析完成',
    noticeName(completedReport), '打开报告', completedReport.time);
  const updateCard = availableUpdate && updateReminder?.id === availableUpdate && !hasWarning && !authorizations.length && updateReminder;
  const activeKeys = new Set([...authorizations, ...failureCards, ...pendingCards, reportCard, updateCard]
    .filter(Boolean).map(card => card.key).concat(unavailable));
  for (const key of dismissedActions) if (!activeKeys.has(key)) dismissedActions.delete(key);
  // 多份失败时悬停显示汇总；平时保留一张可逐项重试、忽略的操作卡。
  const showSummary = hoverReady && (failureCount > 1 || failureCount && !failureCards.length || visibleMonitor.length);
  const candidate = !showSummary && (authorization ? { ...authorization, dismiss: ignore([authorization.key]) }
    : [...failureCards, ...pendingCards, reportCard, updateCard].find(card => card && !dismissedActions.has(card.key)));
  const operation = visible && !assistantOpen && !pointer && !draggingInput && !menu && !preparingUpdate
    && !(busy || transfer) ? candidate : null;
  sendStatus(operation ? { action: operation, lines: [], textWidth: 218, reminder: '' }
    : allowed ? { lines: lines.slice(0, 4), textWidth, reminder } : null);
  const tick = allowed && (working || byteTransfer && hoverReady);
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
  await listen('ball-notices-ignored', ({ payload }) => {
    ignoreWrite = ignoreWrite.then(async () => {
      const current = new Set(failureNotices().map(item => item.key));
      const ignored = payload.filter(key => current.has(key));
      if (ignored.some(key => !ignoredFailures.has(key))) {
        const keys = [...new Set([...ignoredFailures, ...ignored])].filter(key => current.has(key));
        ignoredFailures = new Set(await invoke('ball_ignored_failures', { keys }));
      }
      // 监控和授权只收起本轮提示，恢复后再次发生仍会显示。
      for (const key of payload) if (!current.has(key)) dismissedActions.add(key);
      reportStatus();
    }).catch(notify);
  });
  await listen('ball-status-hover', ({ payload }) => {
    statusHovered = payload && statusInteractive;
    if (hoverReady && !hover) waitForStatusPointer();
  });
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
  await listen('tauri-update', ({ payload }) => {
    update = payload;
    if (update.skipped || update.automatic === false || updateReminder?.id !== update.candidate?.version) {
      clearTimeout(reminderTimer);
      updateReminder = null;
    }
    reportStatus();
  });
  await listen('update-reminder', ({ payload: version }) => {
    clearTimeout(reminderTimer);
    updateReminder = operationCard('update', version, '发现新版本 v' + version,
      update.candidate?.channel === 'beta' ? 'Beta 通道' : '正式通道', '查看更新', Date.now());
    reportStatus();
    reminderTimer = setTimeout(() => { updateReminder = null; reportStatus(); }, 8000);
  });
  await listen('tauri-update-progress', ({ payload }) => {
    if (update.state === 'downloading') {
      update.bytes = payload;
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
      const removedFailure = failedTasks.delete(event.data);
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
  const [tickets, cloud, snapshot, savedIgnores] = await Promise.all([
    invoke('ticket_request', { action: 'state', args: {} }),
    invoke('cloud_request', { action: 'state', args: {} }),
    invoke('core_request', { method: 'ball_snapshot', args: {} }),
    invoke('ball_ignored_failures', { keys: null }).catch(error => {
      console.error(error);
      return [];
    }),
  ]);
  ignoredFailures = new Set(savedIgnores);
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
