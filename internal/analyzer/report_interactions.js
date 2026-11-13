/*
 * 报告交互参考 LeiBox，针对现有文档滚动和模板编辑框裁剪适配：
 * Sailing TOC: https://leibox.pantoria.cn/docs/animations/sailing-toc
 * Design reference: Emir Ayaz, https://x.com/emirayaz/status/2113414926911881647/video/1
 * Glass Tab Menu: https://leibox.pantoria.cn/docs/animations/glass-tab-menu
 * Design reference: solutionb, https://x.com/SolutionB2u/status/2113575003341881728/video/1
 * Source notice: Retain source notices and design-reference attribution;
 * no blanket license is assigned by the catalog.
 */
(function(){
  var nav = document.querySelector('nav.toc');
  if (!nav) return;
  var entries = Array.from(nav.querySelectorAll('a')).map(function(link){
    return {link:link, target:document.getElementById(link.hash.slice(1))};
  });
  var active = null, frame = 0, revealCurrent = true;
  function update(){
    frame = 0;
    var visible = entries.filter(function(entry){
      entry.link.hidden = !entry.target || !entry.target.getClientRects().length;
      return !entry.link.hidden;
    });
    var offset = nav.offsetHeight + 12;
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
      entries.forEach(function(entry){ entry.link.removeAttribute('aria-current'); });
      current.link.setAttribute('aria-current', 'location');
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
  // 在输入事件冒泡阶段读取结果，确保原有 filterAll 已完成隐藏，不改变搜索范围和折叠行为。
  document.addEventListener('input', function(event){ if (event.target.id === 'q') layout(); });
  var observer = new ResizeObserver(layout);
  observer.observe(nav);
  observer.observe(document.querySelector('.wrap'));
  window.addEventListener('pagehide', function(){ cancelAnimationFrame(frame); frame = 0; });
  layout();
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
