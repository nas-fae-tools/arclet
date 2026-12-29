// 硬盘标题允许原生选中复制；仅拦截从当前标题拖选产生的点击，避免松手时折叠。
// 记录本次按下位置，防止旧选区阻止后续普通单击；键盘激活仍保留默认行为。
document.querySelectorAll('summary.disk-info').forEach(function(summary){
  var start = null;
  summary.addEventListener('mousedown', function(event){
    start = event.button === 0 ? {x:event.clientX, y:event.clientY} : null;
  });
  summary.addEventListener('click', function(event){
    var down = start;
    start = null;
    if (event.detail === 0 || !down || (event.clientX === down.x && event.clientY === down.y)) return;
    var selection = window.getSelection();
    if (!selection || selection.isCollapsed) return;
    for (var i = 0; i < selection.rangeCount; i++) {
      if (selection.getRangeAt(i).intersectsNode(summary)) {
        event.preventDefault();
        return;
      }
    }
  });
});
// 普通阅读保留单开手风琴；搜索时允许多个匹配项展开，清空后恢复搜索前的状态。
document.querySelectorAll('details.fold-disk[data-t]').forEach(function(d){
  d.addEventListener('toggle', function(){
    if (!d.open || document.getElementById('q').value.trim()) return;
    document.querySelectorAll('details.fold-disk[data-t][open]').forEach(function(o){
      if (o !== d) o.open = false;
    });
  });
});
// v2.2.1：按元素 id 复制文本（工单模板等），按钮文字短暂反馈
// v2.3.48：反馈统一改为页面顶部浮动 toast——v2.3.47 把时间戳 span 当反馈目标，
// 复制后单元格文字被替换成「✅ 已复制」，时间反而看不见了（用户反馈）；
// toast 不占布局、不覆盖任何内容，工单模板按钮同样适用
function copyText(id, btn){
  var source = document.getElementById(id);
  // 编辑框必须读取当前 value；空白输入同样有效，其他复制入口继续读取静态文本。
  var p = source && source.tagName === 'TEXTAREA' ? source.value : (source || {}).textContent || '';
  copyReportText(p);
}
function copyEvidence(button){
  var match = button.closest('.match');
  var raw = match.querySelector('pre.evidence-full') || match.querySelector('pre');
  var advice = match.querySelector('.hint');
  copyReportText(match.querySelector('.loc').textContent.trim() + '\n' + (advice ? advice.textContent.trim() + '\n' : '') + raw.textContent);
}
function copyReportText(p){
  var done = function(){ toast('✅ 已复制'); };
  var fallback = function(){
    if (fallbackCopy(p)) done();
    else toast('复制失败，请选中文字后按 Ctrl+C。', true);
  };
  if (navigator.clipboard && navigator.clipboard.writeText) {
    navigator.clipboard.writeText(p).then(done).catch(fallback);
  } else { fallback(); }
}
function toast(msg, failed){
  var t=document.getElementById('copyToast');
  if(!t){ t=document.createElement('div'); t.id='copyToast';
    t.style.cssText='position:fixed;top:16px;left:50%;transform:translateX(-50%);z-index:9999;background:#16a34a;color:#fff;padding:6px 20px;border-radius:20px;font-size:13px;box-shadow:0 2px 10px rgba(0,0,0,.25);transition:opacity .3s;pointer-events:none;opacity:0';
    t.setAttribute('role','status'); document.body.appendChild(t); }
  t.style.background=failed?'#b91c1c':'#16a34a';
  t.textContent=msg; t.style.opacity='1';
  clearTimeout(t._tm); t._tm=setTimeout(function(){ t.style.opacity='0'; },1500);
}
function fallbackCopy(text){
  var focused=document.activeElement, selection=window.getSelection(), ranges=[];
  if(selection) for(var i=0;i<selection.rangeCount;i++) ranges.push(selection.getRangeAt(i).cloneRange());
  var ta=document.createElement('textarea');
  ta.value=text; ta.style.position='fixed'; ta.style.opacity='0';
  document.body.appendChild(ta); ta.select();
  // 空编辑框没有可选字符，须在 copy 事件中显式写入空文本，避免留下旧剪贴板内容。
  var onCopy=function(event){
    if(event.clipboardData){ event.clipboardData.setData('text/plain', text); event.preventDefault(); }
  };
  document.addEventListener('copy', onCopy);
  var copied=false;
  try{ copied=document.execCommand('copy'); }catch(e){}
  document.removeEventListener('copy', onCopy);
  document.body.removeChild(ta);
  if(focused) focused.focus({preventScroll:true});
  if(selection){selection.removeAllRanges();ranges.forEach(function(range){selection.addRange(range);});}
  return copied;
}
/*
 * 报告交互参考 LeiBox，针对现有文档滚动和模板编辑框裁剪适配：
 * Sailing TOC: https://leibox.pantoria.cn/docs/animations/sailing-toc
 * Design reference: Emir Ayaz, https://x.com/emirayaz/status/2113414926911881647/video/1
 * Glass Tab Menu: https://leibox.pantoria.cn/docs/animations/glass-tab-menu
 * Design reference: solutionb, https://x.com/SolutionB2u/status/2113575003341881728/video/1
 * Source notice: Retain source notices and design-reference attribution;
 * no blanket license is assigned by the catalog.
 */
// 长证据只折叠展示；原始 pre 节点保留，搜索和复制始终读取完整原文。
(function(){
  function prepareEvidence(match){
    var raw = match.querySelector(':scope > pre:not(.evidence-preview)');
    if (!raw || raw.classList.contains('evidence-full')) return;
    raw.classList.add('evidence-full');
    var lines = raw.textContent.split('\n');
    if (lines.length <= 12) return;
    var preview = document.createElement('pre');
    preview.className = 'evidence-preview';
    preview.setAttribute('data-search-ignore', '');
    var hit = document.createElement('span');
    hit.className = 'hl';
    hit.textContent = lines[0];
    preview.append(hit, document.createTextNode('\n' + lines.slice(1,12).join('\n') + '\n…'));
    var extra = document.createElement('details');
    extra.className = 'evidence-extra';
    var summary = document.createElement('summary');
    summary.setAttribute('data-search-ignore', '');
    function update(){
      preview.hidden = extra.open;
      summary.textContent = (extra.open ? '收起完整原文' : '展开完整原文') + '（' + lines.length + ' 行）';
    }
    raw.before(preview, extra);
    extra.append(summary, raw);
    if (saved) saved.push({node:extra, open:false});
    extra.addEventListener('toggle', update);
    update();
  }

  // 搜索始终索引完整原文，仅在接近阅读位置时构建长证据预览和高亮节点。
  var input = document.getElementById('q');
  var clear = document.getElementById('search-clear');
  var status = document.getElementById('report-search-status');
  function textNodes(root){
    var nodes = [], walker = document.createTreeWalker(root, NodeFilter.SHOW_TEXT);
    while (walker.nextNode()) {
      var node = walker.currentNode;
      if (!node.parentElement.closest('[data-search-ignore], [hidden], button:not(.boot-time-copy):not(.disk-copy):not(.disk-slot button), .evidence-preview')) nodes.push(node);
    }
    return nodes;
  }
  var evidence = new Map(), nearby = new Set();
  const histories = document.querySelectorAll('.storage-history');
  function searchItem(root){
    var nodes = textNodes(root);
    var text = nodes.map(function(node){return node.nodeValue;}).join(' ') + ' ' + (root.getAttribute('data-t') || '');
    const history = root.closest('.storage-history');
    if (history) text += ' ' + Array.from(history.querySelector('.history-message').children, function(node){return node.textContent;}).join(' ');
    var ordinary = nodes.filter(function(node){
      var block = node.parentElement.closest('.match');
      if (!block) return true;
      if (!evidence.has(block)) evidence.set(block, {root:root, nodes:[], marks:[]});
      evidence.get(block).nodes.push(node);
      return false;
    });
    return {root:root, nodes:ordinary, text:text.toLowerCase()};
  }
  const allItems = Array.from(document.querySelectorAll('[data-report-search]'), searchItem);
  let items = allItems;
  var sections = Array.from(document.querySelectorAll('.report-section'));
  var saved = null;
  var timer, frame, composing = false, highlighted = [];
  var current = '', pending = [], previousFrame = 0;
  function highlight(node, root, query, marks){
      if (!node.isConnected) return;
      var text = node.nodeValue, lower = text.toLowerCase(), start = 0, index = lower.indexOf(query);
      if (index < 0) return;
      var fragment = document.createDocumentFragment();
      while (index >= 0) {
        fragment.append(document.createTextNode(text.slice(start, index)));
        var mark = document.createElement('mark');
        mark.className = 'search-hit';
        mark.textContent = text.slice(index, index + query.length);
        fragment.append(mark);
        start = index + query.length;
        index = lower.indexOf(query, start);
      }
      fragment.append(document.createTextNode(text.slice(start)));
      // 保存原文本节点，清空时直接放回，避免反复 normalize 整份报告。
      var wrapper = document.createElement('span');
      wrapper.append(fragment);
      node.replaceWith(wrapper);
      marks.push([wrapper, node]);
      for (var parent = wrapper.parentElement; parent && parent !== root.parentElement; parent = parent.parentElement) {
        if (parent.tagName === 'DETAILS') parent.open = true;
      }
  }
  function restore(marks){
    marks.forEach(function(pair){ pair[0].replaceWith(pair[1]); });
    marks.length = 0;
  }
  function paint(now){
    frame = 0;
    // 上一帧超预算时缩短本帧工作，先处理视口附近新进入的证据。
    var until = performance.now() + (now - previousFrame > 20 ? 2 : 5);
    previousFrame = now;
    while (pending.length) {
      var job = pending[pending.length - 1];
      var item = job.item;
      if (job.block && !nearby.has(job.block)) { pending.pop(); continue; }
      while (job.index < item.nodes.length) {
        highlight(item.nodes[job.index++], item.root, current, item.marks || highlighted);
        if (performance.now() >= until) { frame = requestAnimationFrame(paint); return; }
      }
      pending.pop();
    }
  }
  function queueEvidence(block){
    var item = evidence.get(block);
    if (current && !item.root.hidden) pending.push({item:item, block:block, index:0});
  }
  if ('IntersectionObserver' in window) {
    var viewport = new IntersectionObserver(function(entries){
      entries.forEach(function(entry){
        var block = entry.target;
        if (!entry.isIntersecting) {
          nearby.delete(block);
          restore(evidence.get(block).marks);
        } else if (!nearby.has(block)) {
          nearby.add(block);
          prepareEvidence(block);
          queueEvidence(block);
        }
      });
      if (pending.length && !frame) frame = requestAnimationFrame(paint);
    }, {rootMargin:'400px 0px'});
    evidence.forEach(function(_, block){ viewport.observe(block); });
  } else {
    evidence.forEach(function(_, block){ prepareEvidence(block); nearby.add(block); });
  }
  function cancelSearch(){
    clearTimeout(timer);
    cancelAnimationFrame(frame);
    frame = 0;
    current = '';
    pending.length = 0;
  }
  function restoreFolds(){
    if (!saved) return;
    saved.forEach(function(state){state.node.open = state.open;});
    saved = null;
  }
  window.filterAll = function(value){
    cancelSearch();
    var query = value.trim().toLowerCase(), count = 0;
    if (query && !saved) {
      saved = Array.from(document.querySelectorAll('[data-report-search] details, details[data-report-search], .storage-history')).map(function(node){return {node:node, open:node.open};});
    }
    nearby.forEach(function(block){ restore(evidence.get(block).marks); });
    current = query;
    // 先恢复章节，后查找原文；上一轮过滤产生的 hidden 不参与本轮索引。
    sections.forEach(function(section){section.hidden = false;});
    items.forEach(function(item){
      var match = !query || item.text.indexOf(query) >= 0;
      item.root.hidden = !match;
      if (!match) return;
      count++;
      if (query) {
        if (item.root.tagName === 'DETAILS') item.root.open = true;
        pending.push({item:item, index:0});
      }
    });
    // 聚合入口内仍按卡片筛选；整组未命中时连同提示栏一起隐藏。
    histories.forEach(function(history){
      history.hidden = !history.querySelector(':scope > .storage-group:not([hidden])');
      if (query && !history.hidden) history.open = true;
    });
    sections.forEach(function(section){
      section.hidden = !!query && !section.querySelector('[data-search-persistent]') && !Array.from(section.querySelectorAll('[data-report-search]')).some(function(item){return !item.hidden;});
    });
    if (!query) restoreFolds();
    clear.hidden = !query;
    input.closest('.report-search').classList.toggle('has-query', !!query);
    status.textContent = query ? (count ? '找到 ' + count + ' 项匹配内容（表格 / 诊断条目）' : '未找到匹配内容，请更换关键词或清空搜索。') : '搜索范围：磁盘、诊断条目与日志原文';
    document.dispatchEvent(new Event('report-search-change'));
    // 清空大表格高亮也要分帧。新搜索可以接管尚未恢复的部分，延续同一批原节点。
    nearby.forEach(queueEvidence);
    function resume(){
      var until = performance.now() + 4;
      while (highlighted.length) {
        var pair = highlighted.pop();
        pair[0].replaceWith(pair[1]);
        if (performance.now() >= until) { frame = requestAnimationFrame(resume); return; }
      }
      if (pending.length) paint(performance.now());
      else frame = 0;
    }
    resume();
  };
  function schedule(){
    cancelSearch();
    if (!input.value.trim()) return filterAll('');
    timer = setTimeout(function(){filterAll(input.value);}, 45);
  }
  input.addEventListener('compositionstart', function(){composing = true; cancelSearch();});
  input.addEventListener('compositionend', function(){composing = false; schedule();});
  input.addEventListener('input', function(event){if (!composing && !event.isComposing) schedule();});
  clear.addEventListener('click', function(){input.value = ''; filterAll(''); input.focus({preventScroll:true});});
  input.addEventListener('keydown', function(event){if (!composing && !event.isComposing && event.key === 'Escape') {input.value = ''; filterAll('');}});
  const observer = alignDiskTables();
  const storage = document.querySelector('.storage-overview');
  if (storage?.querySelector('[data-disk-kind]')) {
    const view = createDiskView(storage, observer);
    const diskItems = allItems.filter(item => !view.sources.has(item.root));
    diskItems.push(...Array.from(view.list.querySelectorAll('[data-report-search]'), searchItem));
    const controls = storage.querySelector('.storage-switch');
    const preference = 'nasdiag.storageView';
    function select(mode, initial = false){
      const disks = mode === 'disks';
      // 搜索中切换时，先还原上一视图自动展开的记录，再按当前视图重新匹配。
      restoreFolds();
      view.show(disks);
      items = disks ? diskItems : allItems;
      controls.querySelectorAll('button').forEach(button => button.setAttribute('aria-pressed', String(button.dataset.view === mode)));
      if (!initial) filterAll(input.value);
    }
    controls.hidden = false;
    controls.addEventListener('click', function(event){
      const button = event.target.closest('button');
      if (!button) return;
      if (button.getAttribute('aria-pressed') !== 'true') select(button.dataset.view);
      try { localStorage.setItem(preference, button.dataset.view); } catch { /* 离线文件可能禁用存储。 */ }
    });
    // RAID 和卷的链接只在存储视图中有目标，临时切回时保留用户偏好。
    function needsStorage(target){
      return view.sources.has(target?.closest('.storage-group'));
    }
    let preferred;
    try { preferred = localStorage.getItem(preference); } catch { /* 默认显示存储视图。 */ }
    const target = document.getElementById(location.hash.slice(1));
    select(preferred === 'disks' && !needsStorage(target) ? 'disks' : 'storage', true);
    document.addEventListener('click', function(event){
      const link = event.target.closest('a[href^="#"]');
      if (items === diskItems && link && needsStorage(document.getElementById(link.hash.slice(1)))) select('storage');
    });
    window.addEventListener('hashchange', function(){
      const target = document.querySelector(':target');
      if (items === diskItems && needsStorage(target)) {
        select('storage');
        target.scrollIntoView();
      }
    });
  }
})();

(function(){
  const compact = matchMedia('(max-width:600px)');
  const origin = document.querySelector('.report-origin');
  function fitHeading(){origin.open = !compact.matches;}
  fitHeading();
  compact.addEventListener('change', fitHeading);
  var nav = document.querySelector('nav.toc');
  if (!nav) return;
  var tools = nav.closest('.report-tools');
  var more = tools.querySelector('.chapter-more'), menu = document.getElementById('chapter-menu');
  var entries = Array.from(nav.querySelectorAll('a')).map(function(link){
    var alternate = link.cloneNode(true);
    menu.append(alternate);
    return {link:link, alternate:alternate, target:document.getElementById(link.hash.slice(1))};
  });
  var active = null, frame = 0, revealCurrent = true, anchored = location.hash;
  // 多个末尾章节会落在同一个最大滚动位置，记录用户明确选择的目录项。
  tools.addEventListener('click', function(event){
    var link = event.target.closest('a[href^="#"]');
    if (link) { anchored = link.hash; layout(); }
  });
  function closeMenu(){menu.hidden = true; more.setAttribute('aria-expanded','false');}
  more.addEventListener('click', function(){
    menu.hidden = !menu.hidden;
    more.setAttribute('aria-expanded', String(!menu.hidden));
    if (!menu.hidden) {
      const overflow = menu.getBoundingClientRect().bottom + 8 - innerHeight;
      if (overflow > 0) window.scrollBy({top:overflow, behavior:'instant'});
      menu.querySelector('a:not([hidden])').focus();
    }
  });
  menu.addEventListener('click', function(event){if (event.target.closest('a')) closeMenu();});
  tools.addEventListener('focusout', function(event){
    const next = event.relatedTarget;
    if (next && !menu.contains(next) && !more.contains(next)) closeMenu();
  });
  document.addEventListener('click', function(event){if (!menu.contains(event.target) && !more.contains(event.target)) closeMenu();});
  tools.addEventListener('keydown', function(event){if (event.key === 'Escape' && !menu.hidden) {closeMenu(); more.focus();}});
  function update(){
    frame = 0;
    var visible = entries.filter(function(entry){
      entry.link.hidden = !entry.target || !entry.target.getClientRects().length;
      entry.alternate.hidden = entry.link.hidden;
      return !entry.link.hidden;
    });
    more.hidden = nav.scrollWidth <= nav.parentElement.clientWidth + 1;
    if (more.hidden) closeMenu();
    var offset = tools.offsetHeight + 12;
    document.documentElement.style.setProperty('--report-nav-offset', offset + 'px');
    if (!visible.length) return;
    var current = visible[0];
    visible.forEach(function(entry){
      if (entry.target.getBoundingClientRect().top <= offset + 1) current = entry;
    });
    if (Math.ceil(window.scrollY + window.innerHeight) >= document.documentElement.scrollHeight - 2) {
      var chosen = visible.find(function(entry){
        return entry.link.hash === anchored && entry.target.getBoundingClientRect().top >= offset - 2;
      });
      if (chosen) current = chosen;
      else if (window.scrollY > 0) current = visible[visible.length - 1];
    }
    var changed = active !== current;
    if (changed) {
      entries.forEach(function(entry){ entry.link.removeAttribute('aria-current'); entry.alternate.removeAttribute('aria-current'); });
      current.link.setAttribute('aria-current', 'location');
      current.alternate.setAttribute('aria-current', 'location');
      active = current;
    }
    if (changed || revealCurrent) {
      // 只滚动目录本身；scrollIntoView 会同时推动正文，打断原生锚点或用户的阅读位置。
      var bounds = nav.getBoundingClientRect(), item = current.link.getBoundingClientRect();
      if (item.left < bounds.left) nav.scrollLeft -= bounds.left - item.left;
      else if (item.right > bounds.right) nav.scrollLeft += item.right - bounds.right;
    }
    revealCurrent = false;
  }
  function schedule(){ if (!frame) frame = requestAnimationFrame(update); }
  function layout(){ revealCurrent = true; schedule(); }
  window.addEventListener('scroll', function(){
    if (window.scrollY + window.innerHeight < document.documentElement.scrollHeight - 3) anchored = '';
    schedule();
  }, {passive:true});
  window.addEventListener('resize', layout);
  window.addEventListener('hashchange', function(){ anchored = location.hash; layout(); });
  window.addEventListener('pageshow', layout);
  document.addEventListener('toggle', layout, true);
  document.addEventListener('report-search-change', layout);
  var observer = new ResizeObserver(layout);
  observer.observe(tools);
  observer.observe(document.querySelector('.wrap'));
  window.addEventListener('pagehide', function(){ cancelAnimationFrame(frame); frame = 0; });
  layout();
})();

// 仅说明按钮控制浮层。鼠标悬停可预览，点击固定后允许在小屏内滚动对照表。
document.querySelectorAll('.life-guide-toggle').forEach(function(button){
  const guide = document.getElementById(button.getAttribute('aria-controls'));
  let pinned = false, timer;
  function close(){
    clearTimeout(timer);
    pinned = false;
    guide.hidden = true;
    button.setAttribute('aria-expanded', 'false');
  }
  function show(){
    clearTimeout(timer);
    guide.hidden = false;
    button.setAttribute('aria-expanded', 'true');
    const anchor = button.getBoundingClientRect();
    const width = document.documentElement.clientWidth;
    const height = document.documentElement.clientHeight;
    const above = anchor.top - 14, below = height - anchor.bottom - 14;
    guide.style.maxHeight = '';
    let left = Math.max(8, Math.min(width - guide.offsetWidth - 8, anchor.left));
    let top = anchor.bottom + 6;
    if (guide.offsetHeight > Math.max(above, below) && width - anchor.right >= guide.offsetWidth + 14) {
      left = anchor.right + 6;
      top = Math.max(8, Math.min(height - guide.offsetHeight - 8, anchor.top - guide.offsetHeight / 2));
    } else {
      guide.style.maxHeight = Math.max(above, below) + 'px';
      if (guide.offsetHeight > below) top = anchor.top - guide.offsetHeight - 6;
    }
    guide.style.top = top + 'px';
    guide.style.left = left + 'px';
  }
  function leave(){ if (!pinned) timer = setTimeout(close, 160); }
  button.addEventListener('pointerenter', function(event){ if (event.pointerType === 'mouse') show(); });
  button.addEventListener('pointerleave', leave);
  guide.addEventListener('pointerenter', function(){ clearTimeout(timer); });
  guide.addEventListener('pointerleave', leave);
  button.addEventListener('click', function(){
    if (pinned) return close();
    pinned = true;
    show();
  });
  document.addEventListener('click', function(event){
    if (!button.contains(event.target) && !guide.contains(event.target)) close();
  });
  document.addEventListener('keydown', function(event){
    if (!guide.hidden && (event.key === 'Escape' || event.key === 'Tab')) close();
  });
  window.addEventListener('scroll', close, {passive:true});
  window.addEventListener('resize', close);
  document.addEventListener('report-search-change', close);
});

// 关注入口、章节菜单和应用分类共用原生锚点，先恢复被搜索隐藏的跳转目标。
(function(){
  var previous = null, timer = 0;
  // 报告内跳转和桌面直接打开带锚点的报告都要露出异常列，保留左侧两列及正文位置。
  function revealMetric(row){
    const metric = row?.querySelector('td > span.bad')?.closest('td');
    if (!metric) return;
    const scroller = row.closest('.table-scroll');
    const left = row.cells[1].getBoundingClientRect().right;
    const right = scroller.getBoundingClientRect().right;
    const cell = metric.getBoundingClientRect();
    if (cell.right > right) scroller.scrollLeft += cell.right - right;
    else if (cell.left < left) scroller.scrollLeft -= left - cell.left;
  }
  function revealDisk(){revealMetric(document.querySelector('.disk-table tr:target'));}
  window.addEventListener('hashchange', revealDisk);
  window.addEventListener('pageshow', revealDisk);
  document.addEventListener('click', function(event){
    var link = event.target.closest('a[href^="#"]');
    if (!link || !link.closest('.report-attention, .report-tools, .app-category-link, .system-alerts, .ups-event, .cache-label, .past-table, .disk-clues')) return;
    var target = document.getElementById(link.hash.slice(1));
    if (!target) return;
    var input = document.getElementById('q');
    if (target.closest('[hidden]')) {input.value = ''; filterAll('');}
    for (var node = target; node; node = node.parentElement) if (node.tagName === 'DETAILS') node.open = true;
    if (previous) previous.classList.remove('report-target');
    previous = target;
    target.classList.add('report-target');
    clearTimeout(timer);
    timer = setTimeout(function(){target.classList.remove('report-target');}, 1800);
    if (target.tagName === 'TR') requestAnimationFrame(function(){revealMetric(target);});
  });
})();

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
    table.classList.add('aligned');
    observer.observe(table);
  }
  collapsed.forEach(history => history.open = !!history.querySelector(':target'));
  return observer;
}

// 共用原始行和证据节点，保留唯一的 SMART 锚点、复制原文和搜索高亮。用占位符恢复各池原顺序。
function createDiskView(storage, observer){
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
    const tables = storage.querySelectorAll('[data-disk-kind="' + kind + '"]');
    if (!tables.length) continue;
    const card = document.createElement('div');
    card.className = 'storage-group';
    const scroll = document.createElement('div');
    scroll.className = 'table-scroll';
    const table = document.createElement('table');
    table.className = 'disktbl disk-table aligned';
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

// 模板切换只隐藏现有面板；选中背景独立移动，不重建编辑框或持久化用户填写的信息。
(function(){
  var tablist = document.getElementById('infoTemplateTabs');
  if (!tablist) return;
  var tabs = Array.from(tablist.querySelectorAll('[role="tab"]'));
  var indicator = tablist.querySelector('.template-indicator');
  var copy = document.getElementById('templateCopyButton');
  var frame = 0;
  function position(){
    frame = 0;
    var tab = tabs.find(function(item){ return item.getAttribute('aria-selected') === 'true'; });
    // 折叠时测不到尺寸，保留普通选中样式，待展开后再校准背景，避免出现零宽指示器。
    if (!tab.getClientRects().length) {
      tablist.removeAttribute('data-ready');
      return;
    }
    indicator.style.width = tab.offsetWidth + 'px';
    indicator.style.height = tab.offsetHeight + 'px';
    indicator.style.transform = 'translate(' + tab.offsetLeft + 'px,' + tab.offsetTop + 'px)';
    tablist.setAttribute('data-ready', 'true');
  }
  function schedule(){ if (!frame) frame = requestAnimationFrame(position); }
  function select(tab){
    tabs.forEach(function(item){
      var selected = item === tab;
      item.setAttribute('aria-selected', String(selected));
      item.tabIndex = selected ? 0 : -1;
      document.getElementById(item.getAttribute('aria-controls')).hidden = !selected;
    });
    copy.setAttribute('data-text-id', tab.getAttribute('data-text-id'));
    copy.textContent = '📋 复制' + tab.textContent;
    position();
  }
  tabs.forEach(function(tab, index){
    tab.addEventListener('click', function(){ select(tab); });
    tab.addEventListener('keydown', function(event){
      var next;
      if (event.key === 'ArrowRight') next = (index + 1) % tabs.length;
      else if (event.key === 'ArrowLeft') next = (index + tabs.length - 1) % tabs.length;
      else if (event.key === 'Home') next = 0;
      else if (event.key === 'End') next = tabs.length - 1;
      else return;
      event.preventDefault();
      select(tabs[next]);
      tabs[next].focus();
    });
  });
  var observer = new ResizeObserver(schedule);
  observer.observe(tablist);
  tablist.closest('details').addEventListener('toggle', schedule);
  window.addEventListener('resize', schedule);
  // 沿用页面原有的恢复边界：刷新、重新打开或往返缓存时恢复报告生成时的模板。
  window.addEventListener('pageshow', function(){
    tabs.forEach(function(tab){
      var editor = document.getElementById(tab.getAttribute('data-text-id'));
      editor.value = editor.defaultValue;
    });
    select(tabs[0]);
  });
  window.addEventListener('pagehide', function(){ cancelAnimationFrame(frame); frame = 0; });
  schedule();
})();
