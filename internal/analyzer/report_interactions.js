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
  document.querySelectorAll('.match > pre').forEach(function(raw){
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
    extra.addEventListener('toggle', update);
    update();
  });
})();

// 搜索单位与章节边界由生成器标注，避免只隐藏标题却留下表格。索引不含模板、说明和控件。
(function(){
  var input = document.getElementById('q');
  var clear = document.getElementById('search-clear');
  var status = document.getElementById('report-search-status');
  function textNodes(root){
    var nodes = [], walker = document.createTreeWalker(root, NodeFilter.SHOW_TEXT);
    while (walker.nextNode()) {
      var node = walker.currentNode;
      if (!node.parentElement.closest('[data-search-ignore], [hidden], button, .evidence-preview')) nodes.push(node);
    }
    return nodes;
  }
  var items = Array.from(document.querySelectorAll('[data-report-search]')).map(function(root){
    return {root:root, text:(textNodes(root).map(function(node){return node.nodeValue;}).join(' ') + ' ' + (root.getAttribute('data-t') || '')).toLowerCase()};
  });
  var sections = Array.from(document.querySelectorAll('.report-section'));
  var saved = null;
  function highlight(root, query){
    textNodes(root).forEach(function(node){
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
      node.replaceWith(fragment);
    });
    root.querySelectorAll('mark.search-hit').forEach(function(mark){
      for (var parent = mark.parentElement; parent && parent !== root.parentElement; parent = parent.parentElement) {
        if (parent.tagName === 'DETAILS') parent.open = true;
      }
    });
  }
  window.filterAll = function(value){
    var query = value.trim().toLowerCase(), count = 0;
    if (query && !saved) {
      saved = Array.from(document.querySelectorAll('[data-report-search] details, details[data-report-search]')).map(function(node){return {node:node, open:node.open};});
    }
    document.querySelectorAll('mark.search-hit').forEach(function(mark){mark.replaceWith(document.createTextNode(mark.textContent));});
    // 先恢复章节，后查找原文；上一轮过滤产生的 hidden 不参与本轮索引。
    sections.forEach(function(section){section.hidden = false;});
    items.forEach(function(item){
      item.root.hidden = false;
      item.root.normalize();
      var match = !query || item.text.indexOf(query) >= 0;
      item.root.hidden = !match;
      if (!match) return;
      count++;
      if (query) {
        if (item.root.tagName === 'DETAILS') item.root.open = true;
        highlight(item.root, query);
      }
    });
    sections.forEach(function(section){
      section.hidden = !!query && !section.querySelector('[data-search-persistent]') && !Array.from(section.querySelectorAll('[data-report-search]')).some(function(item){return !item.hidden;});
    });
    if (!query && saved) {
      saved.forEach(function(state){state.node.open = state.open;});
      saved = null;
    }
    clear.hidden = !query;
    input.closest('.report-search').classList.toggle('has-query', !!query);
    status.textContent = query ? (count ? '找到 ' + count + ' 项匹配内容（表格 / 诊断条目）' : '未找到匹配内容，请更换关键词或清空搜索。') : '搜索范围：磁盘、诊断条目与日志原文';
    document.dispatchEvent(new Event('report-search-change'));
  };
  clear.addEventListener('click', function(){input.value = ''; filterAll(''); input.focus({preventScroll:true});});
  input.addEventListener('keydown', function(event){if (event.key === 'Escape') {input.value = ''; filterAll('');}});
})();

(function(){
  var nav = document.querySelector('nav.toc');
  if (!nav) return;
  var tools = nav.closest('.report-tools');
  var more = tools.querySelector('.chapter-more'), menu = document.getElementById('chapter-menu');
  var entries = Array.from(nav.querySelectorAll('a')).map(function(link){
    var alternate = link.cloneNode(true);
    menu.append(alternate);
    return {link:link, alternate:alternate, target:document.getElementById(link.hash.slice(1))};
  });
  var active = null, frame = 0, revealCurrent = true;
  function closeMenu(){menu.hidden = true; more.setAttribute('aria-expanded','false');}
  more.addEventListener('click', function(){
    menu.hidden = !menu.hidden;
    more.setAttribute('aria-expanded', String(!menu.hidden));
    if (!menu.hidden) menu.querySelector('a:not([hidden])').focus();
  });
  menu.addEventListener('click', function(event){if (event.target.closest('a')) closeMenu();});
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
    // 最后一章可能不足一屏；到达文末时仍能准确标记，不受其标题能否顶到导航下方的限制。
    if (window.scrollY > 0 && Math.ceil(window.scrollY + window.innerHeight) >= document.documentElement.scrollHeight - 2) {
      current = visible[visible.length - 1];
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
  window.addEventListener('scroll', schedule, {passive:true});
  window.addEventListener('resize', layout);
  window.addEventListener('hashchange', layout);
  window.addEventListener('pageshow', layout);
  document.addEventListener('toggle', layout, true);
  document.addEventListener('report-search-change', layout);
  var observer = new ResizeObserver(layout);
  observer.observe(tools);
  observer.observe(document.querySelector('.wrap'));
  window.addEventListener('pagehide', function(){ cancelAnimationFrame(frame); frame = 0; });
  layout();
})();

// 关注入口和章节菜单仍使用原生锚点；先展开目标，确保折叠证据与当前搜索不会挡住跳转。
(function(){
  var previous = null, timer = 0;
  document.addEventListener('click', function(event){
    var link = event.target.closest('a[href^="#"]');
    if (!link || !link.closest('.report-attention, .report-tools')) return;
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
    if (target.tagName === 'TR') {
      // 横向滚动只调整所属表格，正文滚动交给浏览器原生锚点与历史记录。
      target.closest('.table-scroll').scrollLeft = 0;
    }
  });
  var observer = new ResizeObserver(function(entries){
    entries.forEach(function(entry){
      entry.target.style.setProperty('--disk-pin-offset', entry.target.rows[0].cells[0].getBoundingClientRect().width + 'px');
    });
  });
  document.querySelectorAll('.disk-table').forEach(function(table){observer.observe(table);});
})();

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
