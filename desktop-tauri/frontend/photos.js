'use strict';

function mountPhotos() {
  const root = $('#photos'), workspace = $('.workspace'), results = $('#photos-list');
  const side = $('#photos-side'), picker = $('#photos-picker');
  const search = $('#photos-search'), pages = $('#photos-page'), devices = $('#photos-device');
  const options = $('#photos-options'), form = $('#photos-form');
  const wide = matchMedia('(min-width: 760px)');
  const visible = () => !root.hidden;
  // 云端标签可能补充或隐藏日志类型。与核心一样只接受本地已登记的手机解密结果。
  const phone = task => Boolean(task.client_output_id) && mobileTypes.has((tasks.get(task.id) || task).log_type);
  const eligible = task => task && !task.cloudId && task.state === 'succeeded' && !active(task) && task.output && (phone(task) || !task.client_output_id && task.report);
  const pair = entries => entries.length === 2 && entries.every(eligible) && phone(entries[0]) !== phone(entries[1]);
  const count = n => n.toLocaleString('zh-CN');
  const labels = ['全部', '已上传', '仅跳过', '未确认', '需核查'];
  const copy = text => attempt(async () => { await navigator.clipboard.writeText(text); feedback('已复制。', 'success'); });
  let summary, anchorId, tab = 0, savedScroll = 0, returnFocus;
  let pageVersion = 0, detailVersion = 0, more = false, offset = 0, detailTimer;
  let pageJob = 0, composing = false;
  function element(tag, cls, text) {
    const node = document.createElement(tag);
    node.className = cls;
    if (text != null) node.textContent = text;
    return node;
  }
  function button(label, click, cls = 'action-link') {
    const node = element('button', cls, label);
    node.type = 'button';
    node.onclick = click;
    return node;
  }

  $('#photos-back').prepend(icon('back'));
  $('#photos-filter').append(icon('filter'));
  search.parentElement.prepend(icon('related'));
  $('#photos-export').prepend(icon('download'));

  const cases = new Map();
  let windowExpanded = false;
  // 宽屏只跟随「查看明细」和返回操作，关联日志、刷新列表时沿用当前窗口。
  function setWide(expanded) {
    if (windowExpanded === expanded) return;
    windowExpanded = expanded;
    attempt(() => invoke('photo_layout', { expanded }));
  }
  const bar = $('#photos-progress');
  let choice, job, sequence = 0, currentKey, restoreTop = 0;
  const running = id => job?.inline && job.key === id ? job : null;
  const result = id => cases.get(id);
  function syncProgress() {
    bar.hidden = !job || Boolean(!visible() && running(job.key) && renderedRows.has(job.key));
    if (!bar.hidden) {
      bar.querySelector('span').textContent = job.stage;
      bar.querySelector('button').disabled = job.stopping;
    }
  }
  function progress(data) {
    if (!job || job.id !== data.job) return;
    if (job.stopping) {
      // 极快点击停止时，首个请求可能早于后台登记。收到该任务的首个阶段后再确认取消。
      if (!job.started) attempt(() => request('photos_cancel', { job: job.id }));
      job.started = true;
      return;
    }
    job.started = true;
    job.stage = data.stage;
    const record = renderedRows.get(job.key);
    if (record?.progress === job) record.state.textContent = job.stage;
    syncProgress();
  }
  function stop() {
    if (!job || job.stopping) return;
    job.stopping = true;
    job.stage = '正在停止…';
    const record = renderedRows.get(job.key);
    if (record?.progress === job) record.state.textContent = job.stage;
    const cancel = record?.row.querySelector('.photo-stop');
    if (cancel) cancel.disabled = true;
    syncProgress();
    attempt(() => request('photos_cancel', { job: job.id }));
  }
  bar.querySelector('button').onclick = stop;
  async function operation(method, key, args, stage) {
    if (job) { feedback('请等待当前相册操作完成。'); return null; }
    cancelChoice(false);
    const inline = method === 'load' || method === 'resume';
    job = { key, id: ++sequence, inline, stage, state: 'running', runs: 1, ids: args.ids || [] };
    taskTiming.set(job, performance.now());
    render(false);
    try {
      const data = await request('photos_' + method, { ...args, case: key, job: job.id });
      if (job.invalid) {
        if (data && inline) release(key);
        return null;
      }
      if (inline && data) currentKey = key;
      return data;
    } catch (error) {
      if (job.stopping) feedback('已停止相册核对。');
      else if (String(error).startsWith('未找到')) feedback(error);
      else feedbackError(error);
      return null;
    } finally {
      job = null;
      render(false);
    }
  }
  async function resume(key) {
    if (job) { feedback('请等待当前相册操作完成。'); return false; }
    if (currentKey === key) return true;
    return Boolean(await operation('resume', key, {}, '读取相册日志'));
  }
  async function exportBook(key) {
    if (!await resume(key)) return;
    if (await operation('export', key, {}, '正在导出 Excel…')) feedback('已导出核对报表。', 'success');
  }
  function back() {
    cancelChoice(false);
    cancelPage();
    detailVersion++;
    root.hidden = true;
    workspace.hidden = false;
    results.replaceChildren();
    side.replaceChildren();
    paintTasks(savedScroll);
    if (!anchorId) release(anchorId);
    (returnFocus?.isConnected && returnFocus.getClientRects().length ? returnFocus : renderedRows.get(anchorId)?.row || $('#analyze')).focus({ preventScroll: true });
    summary = null;
    setWide(false);
  }
  function release(key) {
    if (currentKey === key) currentKey = null;
    cases.delete(key);
    attempt(() => request('photos_close', { case: key }));
  }
  async function view(key, reviewOnly = false) {
    if (job) return feedback('请等待当前相册操作完成。');
    if (!await resume(key) || !cases.has(key)) return;
    anchorId = key;
    summary = cases.get(key).data;
    if (!reviewOnly) setWide(true);
    enter(reviewOnly ? 4 : 0);
  }
  function attach(task, text, meta) {
    const key = task.id;
    if (running(key)) {
      const cancel = button('停止', stop, 'action-link photo-stop');
      cancel.ariaLabel = '停止核对';
      cancel.disabled = job.stopping;
      meta.append(cancel);
      return;
    }
    const item = cases.get(key);
    if (!item) return;
    const toggle = button(item.expanded ? '相册备份 ▾' : '相册备份 ▸', () => {
      cases.set(key, { ...item, expanded: !item.expanded });
      render(false);
      renderedRows.get(key)?.row.querySelector('.photo-toggle')?.focus({ preventScroll: true });
    }, 'action-link photo-toggle');
    toggle.ariaExpanded = String(item.expanded);
    meta.append(toggle);
    if (!item.expanded) return;
    const data = item.data;
    const panel = element('div', 'photo-summary');
    panel.dataset.action = 'photos';
    const [total, up, skip, pending, review] = data.counts;
    const title = element('div', 'photo-line');
    title.append(element('strong', 'photo-truncate', data.label), button('查看明细 ›', () => view(key)));
    const links = element('div', 'photo-line');
    links.append(button(count(review) + ' 项需核查', () => view(key, true)), button(linkLabel(data), e => linkMenu(key, e.currentTarget)), button('导出 Excel', () => exportBook(key)));
    const empty = data.tables.includes('文件检查') ? '仅发现文件检查记录' : '当前范围没有匹配的记录';
    panel.append(title, element('div', 'photo-muted', total ? '已上传 ' + count(up) + '　仅跳过 ' + count(skip) + '　未确认 ' + count(pending) : empty), links);
    text.append(panel);
  }
  function linkLabel(data) {
    if (data.inputs.length === 2) return data.linked ? '已关联手机日志 ▾' : '两端独立核对 ▾';
    return data.inputs[0].phone ? '关联 NAS 日志 ▾' : '关联手机日志 ▾';
  }
  function menu(anchor, label, items, filename) {
    closeTaskMenu(false);
    const panel = element('div', 'popover task-menu-panel');
    panel.setAttribute('role', 'menu');
    panel.ariaLabel = label;
    if (filename) {
      const name = element('div', 'photo-filename photo-truncate photo-muted', filename);
      name.title = filename;
      panel.append(name);
    }
    for (const [text, run, graphic] of items) menuButton(text, run, false, panel, graphic);
    restoreMenuFocus = anchor;
    taskMenu.replaceChildren(panel);
    taskMenu.hidden = false;
    const bounds = anchor.getBoundingClientRect();
    positionTaskPanel(panel, bounds.left, bounds.bottom + 4, bounds.top - 4);
    taskMenuItems(panel)[0].focus({ preventScroll: true });
  }
  function linkMenu(key, anchor) {
    if (job) return feedback('请等待当前相册操作完成。');
    const item = cases.get(key);
    const mobile = item.data.inputs.find(i => i.phone);
    if (choice?.anchor === anchor) return cancelChoice();
    if (item.data.inputs.length === 1) return chooseLog(key, anchor);
    menu(anchor, '管理关联', [
      [item.basePhone ? '更换 NAS 日志' : '更换手机日志', () => chooseLog(key, anchor), 'refresh'],
      ['打开手机日志目录', () => request('photos_open_phone', { case: key }), 'folder'],
      ['移除关联', () => load([], { keep_phone: item.basePhone }, key), 'remove'],
    ], mobile.id ? tasks.get(mobile.id)?.source.split(/[\\/]/).pop() : mobile.name);
  }
  function pick() {
    if (job) return feedback('请等待当前相册操作完成。');
    const choices = $('#photos-choices');
    choices.replaceChildren();
    for (const mobile of [false, true]) {
      const label = mobile ? '手机解密日志' : 'NAS 日志';
      for (const [type, name] of [['file', '文件'], ['dir', '目录']]) {
        choices.append(button('选择' + label + name + '…', () => {
          picker.close();
          load([], { phone: mobile, pick: type });
        }, 'quiet-button'));
      }
    }
    picker.showModal();
  }
  picker.querySelector('.scan-footer button').onclick = () => picker.close();

  const dropdown = $('#photos-confirm'), logSearch = $('#photos-log-search');
  const logs = $('#photos-logs'), associate = $('#photos-associate');
  function chooseLog(key, anchor) {
    cancelChoice(false);
    choice = { key, anchor, mobile: !cases.get(key).basePhone };
    anchor.ariaExpanded = 'true';
    logSearch.value = '';
    dropdown.hidden = false;
    refreshChoice();
    logs.scrollTop = 0;
    logSearch.focus({ preventScroll: true });
  }
  function originSerial() {
    const origin = previousTasks.get(choice.key);
    return origin?.serial_conflict ? '' : customerKey(origin?.serial);
  }
  function candidate(task, serial) {
    if (!serial || !task || task.serial_conflict || customerKey(task.serial) !== serial) return false;
    if (cases.get(choice.key).data.inputs.some(i => i.id === task.id)) return false;
    if (!choice.mobile) return eligible(task) && !phone(task);
    // 解密完成前只有传输记录。dragReady 表示原包已完整落地，关联仍须通过 eligible 校验。
    if (task.cloudId) return task.dragReady && mobileTypes.has(task.log_type);
    return phone(task) || mobileTask(task) && mobileTypes.has(task.log_type);
  }
  function selectable(task) {
    return eligible(task) && phone(task) === choice.mobile;
  }
  function placeChoice() {
    if (!choice) return;
    const bounds = choice.anchor.getBoundingClientRect();
    if (!bounds.width) return cancelChoice(false);
    if (list.contains(choice.anchor)) {
      const viewport = list.getBoundingClientRect();
      if (bounds.bottom <= viewport.top || bounds.top >= viewport.bottom) return cancelChoice(false);
    }
    const below = innerHeight - bounds.bottom - 8, above = bounds.top - 8;
    dropdown.style.maxHeight = Math.floor(Math.min(420, Math.max(above, below))) + 'px';
    positionTaskPanel(dropdown, bounds.right - dropdown.offsetWidth, bounds.bottom + 4, bounds.top - 4);
  }
  function refreshChoice() {
    if (!choice) return;
    // 候选来自完整任务投影，独立搜索，不受主列表的设备筛选或分组折叠影响。
    const terms = normalizeSearch(logSearch.value).split(/\s+/).filter(Boolean);
    const serial = originSerial();
    const entries = [...previousTasks.values()].filter(task => candidate(task, serial) && matchesTerms(task, terms));
    entries.sort((a, b) => selectable(b) - selectable(a) || newest(a, b));
    const checked = logs.querySelector(':checked')?.value;
    const focused = logs.contains(document.activeElement);
    logs.replaceChildren(...entries.map(task => {
      const row = element('label', 'photo-log');
      const radio = element('input', 'task-check');
      radio.type = 'radio';
      radio.name = 'photo-input';
      radio.value = task.id;
      radio.disabled = !selectable(task);
      radio.checked = !radio.disabled && task.id === checked;
      const text = element('span', 'photo-text');
      const detail = element('span', 'photo-muted photo-truncate');
      const failed = finalFailure(task);
      const status = choice.mobile && failed ? '解密失败' : taskStateText(task);
      const color = failed ? 'failed' : active(task) ? 'running' : radio.disabled ? '' : 'succeeded';
      if (task.log_type) detail.append(task.log_type + ' · ');
      detail.append(element('span', 'state ' + color, status), ' · ' + taskDate.format(resultTime(task)));
      if (task.customer) detail.append(' · ' + task.customer);
      text.append(element('strong', 'photo-truncate', task.source.split(/[\\/]/).pop()), detail);
      row.title = [task.source, detail.textContent, failed && taskReason(task)].filter(Boolean).join('\n');
      row.append(radio, text);
      if (!radio.disabled) row.ondblclick = () => confirmChoice(task.id);
      return row;
    }));
    const empty = $('#photos-empty');
    empty.hidden = entries.length > 0;
    empty.textContent = !serial ? '未识别到唯一设备序列号，请手动选择日志' : terms.length ? '没有匹配的日志'
      : choice.mobile ? '暂无该设备的手机日志' : '暂无该设备可关联的 NAS 日志';
    const selectedLog = logs.querySelector(':checked');
    associate.disabled = !selectedLog;
    if (focused) (selectedLog || logSearch).focus({ preventScroll: true });
    placeChoice();
  }
  function cancelChoice(restore = true) {
    if (!choice) return;
    closeTaskMenu(false);
    const { anchor } = choice;
    choice = null;
    dropdown.hidden = true;
    logs.replaceChildren();
    anchor.ariaExpanded = 'false';
    if (restore) anchor.focus({ preventScroll: true });
  }
  function confirmChoice(id, pick) {
    if (!choice) return;
    const task = previousTasks.get(id);
    if (!pick && (!candidate(task, originSerial()) || !selectable(task))) return refreshChoice();
    const { key, mobile } = choice;
    cancelChoice();
    const extra = { keep_phone: !mobile };
    if (pick) Object.assign(extra, { pick, phone: mobile });
    load(task ? [task] : [], extra, key);
  }
  logs.onchange = () => { associate.disabled = false; };
  logs.onkeydown = event => {
    if (event.key === 'Enter' && !event.repeat) confirmChoice(event.target.value);
  };
  logSearch.oninput = () => { refreshChoice(); logs.scrollTop = 0; };
  associate.onclick = () => confirmChoice(logs.querySelector(':checked')?.value);
  $('#photos-manual').onclick = e => menu(e.currentTarget, '手动选择', [
    ['选择文件…', () => confirmChoice(null, 'file'), 'report'],
    [choice.mobile ? '选择已解密目录…' : '选择已解压目录…', () => confirmChoice(null, 'dir'), 'folder'],
  ]);
  document.addEventListener('pointerdown', event => {
    if (choice && !dropdown.contains(event.target) && !taskMenu.contains(event.target)
        && !choice.anchor.contains(event.target)) cancelChoice(false);
  }, true);
  document.addEventListener('keydown', event => {
    if (!choice || event.isComposing) return;
    if (event.key === 'Escape' && taskMenu.hidden) {
      event.preventDefault();
      event.stopPropagation();
      cancelChoice();
    } else if (event.ctrlKey && event.key.toLowerCase() === 'f') {
      event.preventDefault();
      event.stopPropagation();
      closeTaskMenu(false);
      logSearch.select();
    }
  }, true);
  window.addEventListener('blur', () => cancelChoice(false));
  window.addEventListener('resize', placeChoice);
  list.addEventListener('scroll', placeChoice);

  async function load(entries, extra = {}, key = (entries.find(t => !phone(t)) || entries[0])?.id || '') {
    if (job) return feedback('请等待当前相册操作完成。');
    const detail = visible();
    const position = detail && { tab, page: pages.value, query: search.value, top: results.scrollTop,
      file: results.querySelector('.photo-row[aria-expanded=true]')?.dataset.file };
    if (detail) {
      cancelPage();
      root.inert = true;
    }
    const data = await operation('load', key, { ids: entries.map(t => t.id), ...extra }, '正在核对相册备份');
    if (detail) {
      root.inert = false;
      if (!visible() || !cases.has(key)) return;
      if (!data) { refreshPage(position.top, position.file); $('#photos-link').focus(); }
    }
    if (!data) return;
    const basePhone = extra.keep_phone ?? (entries.length === 1 ? phone(entries[0]) : Boolean(extra.phone));
    // 新核对只显示入口。已在查看的摘要更换或移除关联后继续展开。
    const expanded = extra.keep_phone !== undefined && Boolean(cases.get(key)?.expanded);
    cases.set(key, { data, basePhone, expanded });
    if (entries.length === 2 && selecting) {
      selecting = false;
      selected.clear();
    }
    render(false);
    if (detail || !key) {
      summary = data;
      anchorId = key;
      enter(position?.tab || 0, position);
    } else {
      revealTask(key);
    }
  }
  function enter(index, position) {
    if (!visible()) {
      savedScroll = list.scrollTop;
      returnFocus = document.activeElement;
      workspace.hidden = true;
      root.hidden = false;
    }
    composing = false;
    tab = index;
    search.value = position?.query || '';
    devices.replaceChildren(...summary.devices.map(d => new Option(d.label, d.id)));
    devices.value = summary.filter.device;
    devices.title = summary.filter.device;
    const link = $('#photos-link');
    link.replaceChildren(icon('link'), linkLabel(summary));
    link.title = summary.inputs.map(i => i.name).join(' / ');
    const titles = ['文件明细', ...summary.tables, '判定依据'];
    pages.replaceChildren(...titles.map(name => new Option(name, name)));
    if (!summary.counts[0] && titles.includes('文件检查')) pages.value = '文件检查';
    if (position && titles.includes(position.page)) pages.value = position.page;
    $('#photos-filter').ariaPressed = String(Object.entries(summary.filter).some(([key,v]) => key !== 'device' && v !== '' && v != null));
    $('#photos-time').textContent = summary.coverage.replace(/(\d{4})-(\d{2}-\d{2} \d{2}:\d{2}):\d{2}(?:\.\d+)?/g, '$2');
    $('#photos-time').title = summary.coverage;
    $('#photos-stats').replaceChildren(...labels.map((name, i) => {
      const node = button(name, () => { tab = i; pages.value = '文件明细'; refreshPage(); }, 'quiet-button');
      node.append(element('b', '', count(summary.counts[i])));
      return node;
    }));
    refreshPage(position?.top, position?.file);
    $('#photos-back').focus({preventScroll:true});
  }
  async function apply(filter) {
    const key = anchorId;
    const data = await operation('filter', key, { filter }, '正在统计当前范围…');
    const item = cases.get(key);
    if (data && item) {
      cases.set(key, { ...item, data });
      render(false);
    }
    if (!visible() || key !== anchorId) return;
    if (data) { summary = data; enter(0); }
    else devices.value = summary.filter.device;
  }
  devices.onchange = () => apply({ device: devices.value });
  $('#photos-filter').onclick = () => {
    for (const [name, value] of Object.entries(summary.filter)) {
      const field = form.elements.namedItem(name);
      if (field) field.value = value ?? '';
    }
    options.showModal();
  };
  $('#photos-dismiss').onclick = () => options.close();
  form.onsubmit = e => {
    e.preventDefault();
    const filter = Object.fromEntries(new FormData(form));
    filter.device = devices.value;
    filter.expected = filter.expected ? Number(filter.expected) : null;
    options.close();
    apply(filter);
  };

  function clearDetail() {
    detailVersion++;
    side.hidden = true;
    side.replaceChildren();
    results.querySelector('.photo-detail')?.remove();
    results.querySelector('.photo-row[aria-expanded=true]')?.setAttribute('aria-expanded', 'false');
  }
  function field(panel, label, value) {
    if (!value) return;
    const line = element('div', 'photo-path');
    const copyValue = button('', () => copy(value), 'icon-button');
    copyValue.append(icon('copy'));
    copyValue.ariaLabel = '复制' + label;
    copyValue.dataset.hint = copyValue.ariaLabel;
    line.append(element('span', 'photo-muted', label), element('span', '', value), copyValue);
    panel.append(line);
  }
  async function detail(node, index) {
    const close = node.ariaExpanded === 'true' && !wide.matches;
    clearDetail();
    if (close) return;
    node.ariaExpanded = 'true';
    const version = detailVersion;
    const data = await attempt(() => request('photos_detail', { case: anchorId, index }));
    if (!data || version !== detailVersion || !node.isConnected) return;
    const {row, timeline} = data;
    const panel = element('div', 'photo-detail');
    if (wide.matches) {
      const heading = element('div', 'photo-line');
      heading.append(element('strong', '', row.name), element('span', 'photo-muted', row.status));
      panel.append(heading);
    }
    const size = row.size ? (row.size / 1048576).toFixed(2) + ' MB' : '';
    panel.append(element('div', 'photo-muted', [row.kind, size, row.time, row.id && 'ID ' + row.id].filter(Boolean).join(' · ')));
    field(panel, '手机来源', row.src);
    field(panel, '目标目录', row.root);
    field(panel, 'NAS 实际路径', row.dst);
    field(panel, '配套视频', row.video || row.pair);
    for (const path of row.history) if (path !== row.dst) field(panel, '历史命中', path);
    if (row.flags.length) panel.append(element('div', 'photo-reasons', row.flags.join('；')));
    const title = element('div', 'photo-line');
    title.append(element('strong', '', '处理记录'), button('复制详情', () => copy([row.name, row.status, panel.innerText].join('\n'))));
    panel.append(title);
    for (const {at, source, status, phone} of timeline) {
      const line = element('div', 'photo-event');
      const raw = element('pre', 'photo-raw');
      raw.hidden = true;
      const ref = button(source + ':' + at.line, async () => {
        if (!raw.textContent) raw.textContent = await operation('line', anchorId, at, '正在读取证据…') || '';
        if (raw.textContent) raw.hidden = !raw.hidden;
      });
      ref.dataset.hint = '查看原文及上下文';
      line.append(element('time', 'photo-muted', at.time.slice(11, 19)), element('span', '', (phone ? '手机 · ' : '') + status), ref);
      panel.append(line, raw);
    }
    if (wide.matches) {
      side.hidden = false;
      side.replaceChildren(panel);
      side.scrollTop = 0;
    } else {
      node.after(panel);
      results.scrollTop += node.getBoundingClientRect().top - results.getBoundingClientRect().top;
    }
  }
  function fileNode(row) {
    const node = button('', () => detail(node, row.index), 'photo-row');
    node.ariaExpanded = 'false';
    node.dataset.file = JSON.stringify([row.name, row.path]);
    const media = icon(row.kind === '视频' ? 'video' : row.kind === '动态照片' ? 'live' : 'picture');
    const text = element('span', 'photo-text');
    const path = row.path ? row.path.slice(0, row.path.lastIndexOf('/') + 1) : row.reason;
    text.append(element('span', 'task-name', row.name || '未记录文件名'), element('span', 'task-meta', path || row.time));
    text.title = [row.name, row.path, row.reason].filter(Boolean).join('\n');
    const tone = row.group === 3 ? 'failed' : row.review ? 'review' : row.group === 1 ? 'succeeded' : '';
    node.append(media, text, element('span', 'state ' + tone, row.status), icon('chevron'));
    return node;
  }
  // 请求只传筛选项与页位置。快速切换设备时，较早返回的明细不能写进新列表。
  function cancelPage() {
    clearTimeout(detailTimer);
    detailTimer = null;
    pageVersion++;
    more = false;
    if (pageJob) request('photos_cancel', {job: pageJob}).catch(console.error);
    pageJob = 0;
    results.inert = false;
    results.removeAttribute('aria-busy');
  }
  async function fetchPage(version, file) {
    more = false;
    const id = ++sequence;
    pageJob = id;
    let data;
    try {
      data = await request('photos_page', { case: anchorId, tab, query: search.value, page: pages.value, offset, job: id });
    } catch (error) {
      if (version !== pageVersion) return;
      if (!offset) {
        clearDetail();
        results.replaceChildren(element('div', 'photo-empty', '读取失败，请重新搜索或切换范围重试'));
        $('#photos-total').textContent = '';
      }
      feedbackError(error);
      return;
    } finally {
      if (pageJob === id) {
        pageJob = 0;
        results.inert = false;
        results.removeAttribute('aria-busy');
      }
    }
    if (version !== pageVersion || !data) return;
    // 首批数据到达后再换页，等待期间保留上一屏，避免闪白和误点过期明细。
    if (!offset) {
      results.replaceChildren();
      results.scrollTop = 0;
    }
    $('#photos-total').textContent = count(data.total) + ' 项';
    if (!data.total) { results.append(element('div', 'photo-empty', '当前范围没有匹配的记录')); return; }
    if (data.headers) {
      if (!offset) {
        const table = document.createElement('table');
        const tr = table.createTHead().insertRow();
        tr.append(...data.headers.map(h => element('th', '', h)));
        table.createTBody();
        results.append(table);
      }
      const body = results.querySelector('tbody');
      for (const cells of data.rows) body.insertRow().append(...cells.map(c => element('td', '', c)));
    } else {
      results.append(...data.rows.map(fileNode));
      if (!offset && !file && wide.matches) results.firstElementChild.click();
    }
    offset += data.rows.length;
    more = offset < data.total;
    if (more && results.scrollHeight <= results.clientHeight + restoreTop) return fetchPage(version, file);
    if (file) {
      // 关联后行号可能重排，仅在已恢复的范围内按文件名和路径找回原选择。
      const match = [...results.querySelectorAll('.photo-row')].find(node => node.dataset.file === file);
      if (match) match.click();
      else if (wide.matches) results.firstElementChild.click();
    }
    if (restoreTop) { results.scrollTop = restoreTop; restoreTop = 0; }
  }
  function refreshPage(top = 0, file) {
    restoreTop = top;
    cancelPage();
    offset = 0;
    const notes = pages.value === '判定依据';
    const filtered = !notes && (search.value.trim() || (pages.value === '文件明细' && tab !== 0));
    $('#photos-export').lastChild.textContent = filtered ? '导出核对范围' : '导出 Excel';
    search.disabled = notes;
    for (const [i, node] of [...$('#photos-stats').children].entries()) node.ariaPressed = String(pages.value === '文件明细' && i === tab);
    if (notes) {
      clearDetail();
      results.replaceChildren();
      results.scrollTop = 0;
      $('#photos-total').textContent = '';
      results.append(...summary.notes.map(s => element('p', 'photo-note', s)));
      results.scrollTop = top;
      return;
    }
    holdPage();
    fetchPage(pageVersion, file);
  }
  results.onscroll = () => {
    if (more && results.scrollTop + results.clientHeight >= results.scrollHeight - 120) fetchPage(pageVersion);
  };
  function holdPage() {
    clearDetail();
    results.inert = true;
    results.setAttribute('aria-busy', 'true');
  }
  function searchPage() {
    if (!search.value.trim()) return refreshPage();
    cancelPage();
    holdPage();
    detailTimer = setTimeout(refreshPage, 45);
  }
  search.addEventListener('compositionstart', () => { composing = true; cancelPage(); });
  search.addEventListener('compositionend', () => { composing = false; searchPage(); });
  search.oninput = event => { if (!composing && !event?.isComposing) searchPage(); };
  pages.onchange = () => { search.value = ''; refreshPage(); };
  $('#photos-back').onclick = back;
  $('#photos-link').onclick = e => linkMenu(anchorId, e.currentTarget);
  $('#photos-export').onclick = () => exportBook(anchorId);
  $('#photos-export').dataset.hint = '导出当前设备及核对范围，列表搜索和状态筛选仅用于预览';
  $('#photos-copy').onclick = () => copy([summary.label, summary.coverage, ...summary.notes].join('\n'));
  $('#photos-notes').onclick = () => { pages.value = pages.value === '判定依据' ? '文件明细' : '判定依据'; pages.onchange(); };
  wide.onchange = () => {
    if (!visible() || results.inert) return;
    const current = results.querySelector('.photo-row[aria-expanded=true]') || results.querySelector('.photo-row');
    clearDetail();
    if (wide.matches) current?.click();
  };
  document.addEventListener('keydown', event => {
    if (!visible() || root.inert || event.defaultPrevented || event.isComposing || $('dialog[open]')) return;
    if (event.key === 'Escape') {
      // 可定制下拉列表的键盘事件会冒泡到页面，先让 WebView 关闭列表。
      if (CSS.supports('selector(:open)') && $('#photos select:open')) return;
      event.preventDefault();
      if (!taskMenu.hidden) closeTaskMenu();
      else if (search.value) { search.value = ''; refreshPage(); }
      else if (results.querySelector('.photo-detail')) clearDetail();
      else back();
    } else if (event.ctrlKey && event.key.toLowerCase() === 'f') {
      event.preventDefault();
      search.focus();
      search.select();
    }
  });
  function invalidate(taskId) {
    if (job?.ids.includes(taskId)) {
      job.invalid = true;
      stop();
    }
    for (const [key, item] of cases) {
      if (!item.data.inputs.some(input => input.id === taskId)) continue;
      if (!taskMenu.hidden && (restoreMenuFocus === $('#photos-link') && key === anchorId || restoreMenuFocus?.closest('.task')?.dataset.id === key)) closeTaskMenu(false);
      if (choice?.key === key) cancelChoice();
      if (job?.key === key) { job.invalid = true; stop(); }
      if (visible() && anchorId === key) back();
      if (cases.has(key)) release(key);
    }
  }
  return {
    visible, eligible, pair, load, attach, pick, invalidate, result, running, stop, progress, syncProgress,
    refreshChoice, cancelChoice,
    get busy() { return Boolean(job); },
  };
}
