'use strict';

const mobileTypes = new Set(['安卓', '鸿蒙', '安卓／鸿蒙', 'iOS']);
const mobileTask = task => Boolean(task.client_archive) || /\.xlog$/i.test(task.source)
  || mobileTypes.has(task.log_type) && Boolean(task.cloudId || task.client_output_id);
const firmware = task => task.log_type === '固件' || /\.(?:tgz(?:\.temp)?|tar\.gz)$/i.test(task.source);

// 仅从已知命名格式的首段补录 SN。多条登记信息冲突时保留独立行，避免把不同设备归到一起。
function withSerial(task, records = []) {
  // 采集内容本身含多个 SN 时，文件名和下载登记都不能覆盖分析结果。
  if (task.serial_conflict) return task;
  const serials = new Map();
  for (const value of [task.serial, ...records.map(row => row.serial)]) {
    if (value?.trim()) serials.set(value.trim().toLowerCase(), value.trim());
  }
  const name = task.source.split(/[\\/]/).pop();
  const match = name.match(/^(?:diag_)?([a-z\d]{16})_.+\.(?:tgz(?:\.temp)?|tar\.gz|zip|xlog)$/i);
  const inferred = match && /[a-z]/i.test(match[1]) && /\d/.test(match[1]) ? match[1].toUpperCase() : '';
  const conflict = serials.size > 1 || Boolean(inferred && serials.size && !serials.has(inferred.toLowerCase()));
  const serial = conflict ? '' : serials.values().next().value || inferred || task.serial;
  if (!conflict && serial === task.serial) return task;
  const projected = { ...task, serial, serial_conflict: conflict };
  if (taskTiming.has(task)) taskTiming.set(projected, taskTiming.get(task));
  return projected;
}
const platformOrder = ['固件', 'Windows', 'macOS', '安卓', '鸿蒙', 'iOS'];
function historyPlatform(task) {
  return firmware(task) ? '固件' : task.log_type || '其他';
}
function historyKey(task, group) {
  if (!group.startsWith('device:')) return group;
  const platform = historyPlatform(task);
  // 只采用标准手机导出名中的 UUID 区分来源，型号、用户名和下载任务 ID 都不能标识手机。
  const device = mobileTypes.has(platform) && task.source.split(/[\\/]/).pop().match(
    /^[a-z\d]{16}_.+_([\da-f]{8}(?:-[\da-f]{4}){3}-[\da-f]{12})_\d{4}-\d\d-\d\d_\d\d_\d\d_\d\d(?:_logs)?(?: \(\d+\))?(?:-decoded)?(?: \(\d+\))?\.zip$/i);
  return JSON.stringify([group, platform, device ? device[1].toLowerCase() : '']);
}
function platformRank(task) {
  const index = platformOrder.indexOf(historyPlatform(task));
  return index < 0 ? platformOrder.length : index;
}
function historyPriority(task) {
  if (firmware(task)) return task.state === 'succeeded' && task.report ? 0 : 1;
  if (task.state !== 'succeeded') return 4;
  return mobileTask(task) && task.output ? 2 : 3;
}
// 逻辑分页和 DOM 窗口分开。位置表使用实测行高，未出现过的行按普通任务高度估算。
// 用行间外边距保留滚动空间，焦点、菜单和拖动中的行可以单独留在窗口之外。
function mountTaskViewport(list, refresh) {
  const normal = 42, buffer = 9;
  const heights = new Map(), indices = new Map();
  let ids = [], offsets = [0], frame = 0;
  function measure() {
    offsets = [0];
    for (const id of ids) offsets.push(offsets.at(-1) + (heights.get(id) || normal));
  }
  function indexAt(y) {
    let lo = 0, hi = ids.length;
    while (lo < hi) {
      const mid = (lo + hi) >>> 1;
      if (offsets[mid + 1] <= y) lo = mid + 1;
      else hi = mid;
    }
    return lo;
  }
  function anchor(top) {
    const index = indexAt(top);
    return {id: ids[index], inset: top - offsets[index]};
  }
  function restore(position, fallback) {
    const index = indices.get(position.id);
    return index === undefined ? fallback : offsets[index] + position.inset;
  }
  function reset(entries, top, preserve) {
    const position = anchor(top);
    indices.clear();
    ids = entries.map(({task}, index) => {
      indices.set(task.id, index);
      return task.id;
    });
    // 切入搜索或相册关联时保留原列表的实测高度，以便清空条件后准确恢复位置。
    for (const id of heights.keys()) if (!indices.has(id) && !tasks.has(id)) heights.delete(id);
    measure();
    return preserve ? restore(position, top) : top;
  }
  function schedule() {
    if (!frame) frame = requestAnimationFrame(() => { frame = 0; refresh(); });
  }
  const observer = new ResizeObserver(entries => {
    let resized = false;
    for (const {target, borderBoxSize} of entries) {
      if (target === list) { schedule(); continue; }
      const height = borderBoxSize[0]?.blockSize;
      const id = target.dataset.id;
      if (!target.isConnected || !height || height === (heights.get(id) || normal)) continue;
      if (height === normal) heights.delete(id);
      else heights.set(id, height);
      resized = true;
    }
    if (resized) {
      const top = list.scrollTop;
      const position = anchor(top);
      measure();
      refresh(restore(position, top));
    }
  });
  observer.observe(list);
  function range(top, height, pinned) {
    const start = Math.max(0, indexAt(top) - buffer);
    const end = Math.min(ids.length, indexAt(top + height) + buffer + 1);
    const mounted = new Set();
    for (let i = start; i < end; i++) mounted.add(i);
    for (const id of pinned) if (indices.has(id)) mounted.add(indices.get(id));
    const sorted = [...mounted].sort((a, b) => a - b);
    return sorted.map((index, i) => ({
      index, id: ids[index],
      before: offsets[index] - offsets[i ? sorted[i - 1] + 1 : 0],
      after: i === sorted.length - 1 ? offsets.at(-1) - offsets[index + 1] : 0,
    }));
  }
  function reveal(id) {
    const i = indices.get(id);
    if (i === undefined) return;
    const top = list.scrollTop;
    if (offsets[i] < top) list.scrollTop = offsets[i];
    else if (offsets[i + 1] > top + list.clientHeight) list.scrollTop = offsets[i + 1] - list.clientHeight;
    refresh(list.scrollTop);
  }
  return {
    reset, range, reveal, schedule,
    has: id => indices.has(id),
    bottom: id => offsets[indices.get(id) + 1],
    height: () => offsets.at(-1),
    observe: row => observer.observe(row, {box:'border-box'}),
    remove: row => observer.unobserve(row),
  };
}
function revealTask(id) {
  const family = !taskViewport.has(id) && groupedRows.find(unit => unit.children?.some(task => task.id === id));
  if (family) {
    const index = family.children.findIndex(task => task.id === id);
    const folds = historyScope().folds;
    folds.set(family.key, {open: true, limit: Math.max(index + 1, folds.get(family.key)?.limit || batchSize)});
    render();
  }
  taskViewport.reveal(id);
  const row = renderedRows.get(id)?.row;
  row?.scrollIntoView({block: 'nearest'});
  row?.focus({preventScroll: true});
}
function historyControl(meta, label, action, click) {
  const button = document.createElement('button');
  button.type = 'button';
  button.className = 'action-link ' + action;
  button.dataset.action = action;
  button.textContent = label;
  button.onclick = click;
  meta.append(button);
  return button;
}
function historyControls(task, children, key, fold, meta) {
  const types = new Map();
  const failures = children.filter(finalFailure);
  for (const entry of children) {
    const label = historyPlatform(entry);
    const counts = types.get(label) || {total: 0, failed: 0};
    counts.total++;
    if (finalFailure(entry)) counts.failed++;
    types.set(label, counts);
  }
  const toggle = historyControl(meta, '历史 ' + children.length + ' 份 ' + (fold?.open ? '▾' : '▸'), 'history-toggle', () => {
    historyScope().folds.set(key, {open: !fold?.open, limit: fold?.limit ?? batchSize});
    render();
  });
  toggle.dataset.action = 'history';
  toggle.ariaExpanded = String(Boolean(fold?.open));
  toggle.dataset.hint = [task.serial || task.customer, ...[...types].map(([label, n]) =>
    label + ' ' + n.total + ' 份' + (n.failed ? '（失败 ' + n.failed + ' 份）' : ''))].filter(Boolean).join('\n');
  if (failures.length) historyControl(meta, '失败 ' + failures.length, 'history-failures', () => {
    if (!fold?.open) toggle.click();
    revealTask(failures[0].id);
  });
}
function groupSelection(meta, members) {
  const group = historyControl(meta, '选择整组', 'history-select', () => {
    if (!selecting || batchBusy) return;
    const available = members.map(id => previousTasks.get(id)).filter(selectable);
    const clear = available.every(t => selected.has(t.id));
    for (const t of available) {
      if (clear) selected.delete(t.id); else selected.add(t.id);
    }
    syncSelection();
  });
  group.hidden = !selecting;
  group.dataset.hint = '包含组内所有平台和历史日志';
}

const smartLabels = {5: '重映射扇区', 197: '待映射扇区', 198: '无法校正扇区', 199: '接口 CRC 错误'};
function smartKeywords(task) {
  return task.smart?.disks.flatMap(disk => ['硬盘异常', disk.serial, ...Object.keys(disk.values).map(id => 'SMART ' + id),
    disk.values[199] ? 'CRC异常' : '']).join('\n') || '';
}
function smartReminder(task, children, row, meta) {
  const reports = [task, ...children].filter(t => t.report && t.state === 'succeeded').sort(newest);
  const latest = reports[0];
  const source = reports.find(t => t.smart?.disks.length);
  if (!source) return;
  const history = source !== latest;
  const disks = source.smart.disks;
  const media = disks.some(d => Object.keys(d.values).some(id => id !== '199'));
  const button = document.createElement('button');
  button.className = 'action-link smart-reminder ' + (history ? 'historical' : media ? 'media' : 'crc');
  button.dataset.action = 'smart';
  if (!history) button.append(icon('warning'));
  button.append(history ? '历史异常' : (media ? '硬盘 ' : 'CRC ') + disks.length);
  button.onclick = () => attempt(() => invoke('open_result', {id: source.id, report: true, smart: true}));
  meta.append(button);
  const tip = document.createElement('div');
  tip.className = 'task-reason smart-tip';
  tip.hidden = true;
  tip.id = 'smart-' + task.id;
  button.setAttribute('aria-describedby', tip.id);
  function line(text, cls = '') {
    const node = document.createElement('div');
    node.className = cls;
    node.textContent = text;
    tip.append(node);
  }
  line('SMART 指标提醒 · ' + disks.length + ' 块硬盘', 'smart-heading');
  if (history) {
    line('历史日志 · ' + new Date(resultTime(source)).toLocaleString('zh-CN'));
    if (!latest.smart?.complete) line('最新日志缺少完整的 SMART 数据');
  }
  for (const disk of disks) {
    line([disk.slot, disk.label, disk.device].filter(v => v && v !== '-').join(' · ') || '盘位未知', 'smart-disk');
    line([disk.model, disk.serial].filter(Boolean).join(' · '));
    for (const [id, value] of Object.entries(disk.values)) line('SMART ' + id + '　' + smartLabels[id] + '　' + value, id === '199' ? 'crc' : 'media');
  }
  line('点击提醒定位报告中的 SMART 信息', 'smart-foot');
  row.append(tip);
  let timer;
  function show() {
    if (!taskMenu.hidden) return;
    clearTimeout(timer);
    positionTaskTip(tip, button);
  }
  function hide() { timer = setTimeout(() => { tip.hidden = true; }, 160); }
  button.onpointerenter = button.onfocus = show;
  button.onpointerleave = button.onblur = hide;
  tip.onpointerenter = () => clearTimeout(timer);
  tip.onpointerleave = hide;
}

async function restoreSmartHistory() {
  // 先补当前可见的主行，随后按时间补齐折叠和未加载的历史，搜索也能命中旧盘号。
  const shown = new Set(visibleTasks.map(t => t.id));
  const ids = [...tasks.values()].filter(t => t.report && !t.smart && t.state === 'succeeded')
    .sort((a, b) => Number(shown.has(b.id)) - Number(shown.has(a.id)) || newest(a, b)).map(t => t.id);
  for (let i = 0; i < ids.length && !closing; i += batchSize) {
    await request('smart_history', {ids: ids.slice(i, i + batchSize)});
  }
}
