function alignDiskTables(){
  var observer = new ResizeObserver(function(entries){
    entries.forEach(function(entry){
      if (entry.contentRect.width) entry.target.style.setProperty('--disk-pin-offset', entry.target.rows[0].cells[0].getBoundingClientRect().width + 'px');
    });
  });
  // 首次过滤前按每列实际内容取最大宽度。切换搜索结果或改变可用宽度时，各组共用同一组列宽。
  // 缺少数据库时仅有历史盘位表，也固定前两列，但不参与 12 列硬盘表的宽度计算。
  document.querySelectorAll('.past-slots').forEach(table => observer.observe(table));
  // 关闭的 details 无法测量列宽。首次绘制前同步展开测量，随后还原，保留深链接目标。
  const collapsed = document.querySelectorAll('.storage-history:not([open])');
  collapsed.forEach(history => history.open = true);
  const tables = Array.from(document.querySelectorAll('.disk-table'));
  const widths = [];
  for (const table of tables) table.classList.add('measuring');
  for (const table of tables) {
    for (const cell of table.querySelectorAll('td')) {
      if (cell.textContent === '—' || cell.querySelector('button b')?.textContent === '—') cell.classList.add('empty-value');
    }
  }
  for (const table of tables) {
    Array.from(table.rows[0].cells).forEach((cell, index) => {
      const width = cell.getBoundingClientRect().width - 2 * parseFloat(getComputedStyle(cell).paddingLeft);
      widths[index] = Math.max(widths[index] || 0, width / parseFloat(getComputedStyle(cell).fontSize));
    });
  }
  for (const table of tables) {
    const columns = document.createElement('colgroup');
    for (const width of widths) {
      const col = document.createElement('col');
      col.style.width = 'calc(' + width + 'em + 2 * var(--disk-padding) + 1px)';
      columns.append(col);
    }
    table.prepend(columns);
    table.classList.remove('measuring');
    observer.observe(table);
  }
  collapsed.forEach(history => history.open = !!history.querySelector(':target'));
  return observer;
}

// 共用原始行和证据节点，保留唯一的 SMART 锚点、复制原文和搜索高亮。用占位符恢复各池原顺序。
function createDiskView(storage, observer, members){
  const sources = new Set(storage.querySelectorAll(':scope > .storage-group:not(:has(.system-disk))'));
  const list = document.createElement('div');
  list.className = 'disk-list';
  const moves = [];
  const owners = [];
  function move(node, parent){
    const origin = document.createComment('');
    const destination = document.createComment('');
    node.before(origin);
    parent.append(destination, node);
    moves.push({node, origin, destination});
  }
  const clues = new Map(Array.from(storage.querySelectorAll('[data-disk-row]'), node => [node.dataset.diskRow, node]));
  const order = new Intl.Collator('zh-CN', {numeric:true, sensitivity:'base'});
  for (const kind of ['hdd', 'nvme']) {
    const tables = members.filter(table => table.dataset.diskKind === kind);
    if (!tables.length) continue;
    const card = document.createElement('div');
    card.className = 'storage-group';
    const scroll = document.createElement('div');
    scroll.className = 'table-scroll';
    const table = document.createElement('table');
    table.className = 'disktbl disk-table';
    table.setAttribute('aria-label', kind === 'nvme' ? 'NVMe 硬盘' : '非 NVMe 硬盘');
    const columns = tables[0].querySelector('colgroup').cloneNode(true);
    const column = document.createElement('col');
    column.style.width = 'calc(7em + 2 * var(--disk-padding))';
    columns.children[5].before(column);
    table.append(columns);
    const header = tables[0].rows[0].cloneNode(true);
    const owner = document.createElement('th');
    owner.textContent = '所属';
    header.cells[5].before(owner);
    table.createTHead().append(header);
    const rows = [];
    for (const source of tables) {
      source.classList.add('member-table');
      const title = source.closest('.storage-group').querySelector('.storage-title strong').textContent;
      for (const row of Array.from(source.rows).slice(1)) {
        const label = row.querySelector('.disk-slot b')?.textContent;
        const slot = label?.match(/[0-9]+$/)?.[0] || label;
        const body = document.createElement('tbody');
        body.setAttribute('data-report-search', '');
        body.dataset.t = header.textContent;
        const cell = document.createElement('td');
        cell.textContent = title;
        move(row, body);
        const state = row.cells[5];
        owners.push({state, cell});
        state.before(cell);
        const clue = clues.get(row.id);
        if (clue) {
          const detail = body.insertRow().insertCell();
          detail.colSpan = header.cells.length;
          move(clue, detail);
        }
        rows.push({body, slot:slot && slot !== '—' ? slot : ''});
      }
    }
    // 缺失盘只有历史位置，排在本次已知盘位之后，不将其当成当前盘位排序。
    rows.sort((a, b) => Number(!a.slot) - Number(!b.slot) || order.compare(a.slot, b.slot));
    for (const entry of rows) table.append(entry.body);
    scroll.append(table);
    card.append(scroll);
    list.append(card);
    observer.observe(table);
  }
  // 池级依据和历史登记单独折叠，避免把同池的记录归给某一块盘。
  for (const group of sources) {
    const extra = group.querySelectorAll(':scope > :is(.disk-history, .missing-evidence, .disk-clues, .table-scroll:has(.past-table))');
    if (!extra.length) continue;
    const summary = document.createElement('summary');
    summary.textContent = group.querySelector('.storage-title strong').textContent + ' · 历史与排查记录';
    const details = document.createElement('details');
    details.className = 'disk-history';
    details.setAttribute('data-report-search', '');
    details.append(summary);
    for (const node of extra) {
      if (node.classList.contains('table-scroll')) {
        const card = document.createElement('div');
        card.className = 'storage-group';
        details.append(card);
        move(node, card);
      } else {
        move(node, details);
      }
    }
    list.append(details);
  }
  function show(disks){
    storage.classList.toggle('disks-only', disks);
    storage.querySelectorAll('.storage-switch button').forEach(button => {
      button.setAttribute('aria-pressed', String((button.dataset.view === 'disks') === disks));
    });
    for (const source of sources) source.hidden = disks;
    for (const {node, origin, destination} of moves) {
      (disks ? destination : origin).after(node);
    }
    for (const {state, cell} of owners) {
      if (disks) state.before(cell);
      else cell.remove();
    }
    if (disks) storage.querySelector('.metric-heading').after(list);
    else list.remove();
  }
  return {sources, list, show};
}

// 存储章节解析完就完成测量和视图恢复，后续可能还有数十 MB 的日志原文。
const storage = document.querySelector('.storage-overview');
const preference = 'nasdiag.storageView';
const observer = alignDiskTables();
// 只移动当前成员行，系统盘详情和历史卡片在两种视图中都留在原位。
const members = storage ? [...storage.querySelectorAll(':scope > .storage-group > .table-scroll > [data-disk-kind]')] : [];
const initialTarget = document.getElementById(location.hash.slice(1));
const view = members.length ? createDiskView(storage, observer, members) : null;
function diskTargetView(target){
  if (target?.matches('tr[id]') && target.closest('.member-table, .disk-list')) return 'disks';
  if (view.sources.has(target?.closest('.storage-group'))) return 'storage';
}
if (view) {
  const controls = storage.querySelector('.storage-switch');
  controls.hidden = false;
  let preferred;
  try { preferred = localStorage.getItem(preference); } catch { /* 离线文件可能禁用存储。 */ }
  view.show((diskTargetView(initialTarget) || preferred) !== 'storage');
}
