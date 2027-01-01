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
// 仅互斥已有的单开条目，独立的设备信息和诊断组仍可同时查看。
document.querySelectorAll('details.fold-disk[data-t]').forEach(function(d){
  d.addEventListener('toggle', function(){
    if (!d.open) return;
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
// 长证据只折叠展示；原始 pre 节点保留，复制始终读取完整原文。
(function(){
  function prepareEvidence(match){
    var raw = match.querySelector('pre');
    raw.classList.add('evidence-full');
    var lines = raw.textContent.split('\n');
    const lineCount = lines.length;
    if (lineCount <= 12) return;
    var preview = document.createElement('pre');
    preview.className = 'evidence-preview';
    var hit = document.createElement('span');
    hit.className = 'hl';
    hit.textContent = lines[0];
    preview.append(hit, document.createTextNode('\n' + lines.slice(1,12).join('\n') + '\n…'));
    var extra = document.createElement('details');
    extra.className = 'evidence-extra';
    var summary = document.createElement('summary');
    function update(){
      preview.hidden = extra.open;
      summary.textContent = (extra.open ? '收起完整原文' : '展开完整原文') + '（' + lineCount + ' 行）';
    }
    raw.before(preview, extra);
    extra.append(summary, raw);
    extra.addEventListener('toggle', update);
    update();
  }

  // 属性表和检测摘要同页保存。分隔注释只由 Rust 写入，原文中的尖括号已转义。
  // 先分离表格文本，避免仅展开硬盘就构建 50 份完整属性表。
  function renderRecords(content, source){
    const parts = source.split('<!--smart-attrs-->');
    content.innerHTML = parts.filter((_, i) => i % 2 === 0).join('');
    content.querySelectorAll('details.rec').forEach((record, i) => {
      const attributes = parts[2 * i + 1];
      record.addEventListener('toggle', function(){
        if (!record.open) record.querySelector('.table-scroll')?.remove();
        else if (!record.querySelector('.table-scroll')) record.insertAdjacentHTML('beforeend', attributes);
      });
    });
  }

  const smartPages = new Map();
  document.querySelectorAll('.evidence-pages, .record-pages').forEach(function(group){
    const rule = group.closest('details');
    const parent = rule.parentElement.closest('details');
    const records = group.dataset.records;
    const pages = group.querySelectorAll(':scope > noscript');
    const content = document.createElement('div');
    let page = 1;

    function pager(){
      const bar = document.createElement('div');
      bar.className = 'evidence-pager';
      const total = records ? records + ' 条记录' : group.dataset.groups + ' 组证据';
      bar.innerHTML = '<span>共 ' + total + '</span>' +
        '<div><button type="button">上一页</button>' +
        '<input type="number" min="1" inputmode="numeric" aria-label="跳转页码"> / ' + pages.length +
        '<button type="button">下一页</button></div>';
      const [prev, next] = bar.querySelectorAll('button');
      const input = bar.querySelector('input');
      input.max = pages.length;
      prev.onclick = () => turn(page - 1);
      next.onclick = () => turn(page + 1);
      input.addEventListener('change', function(){
        if (input.validity.valid && input.value) turn(input.valueAsNumber);
        input.value = page;
      });
      input.addEventListener('keydown', function(event){
        if (event.key === 'Enter') input.blur();
        if (event.key === 'Escape') input.value = page;
      });
      return bar;
    }
    const bars = pages.length > 1 ? [pager(), pager()] : [];
    if (bars.length) group.append(bars[0], content, bars[1]);
    else group.append(content);

    function render(){
      // 只解析 Rust 已转义的当前页，不保存旧页节点或引用。原始日志不能直接拼接到这里。
      const source = pages[page - 1].textContent;
      if (records) renderRecords(content, source);
      else {
        content.innerHTML = source;
        content.querySelectorAll('.match').forEach(prepareEvidence);
      }
      for (const bar of bars) {
        bar.querySelector('input').value = page;
        bar.querySelector('button:first-of-type').disabled = page === 1;
        bar.querySelector('button:last-of-type').disabled = page === pages.length;
      }
    }
    function turn(number){
      if (number === page || number < 1 || number > pages.length) return;
      page = number;
      render();
      bars[0].scrollIntoView({block:'start', behavior:'instant'});
    }
    function update(){
      if (!rule.open || (parent && !parent.open)) content.replaceChildren();
      else if (!content.firstChild) render();
    }
    rule.addEventListener('toggle', update);
    parent?.addEventListener('toggle', update);
    if (rule.open) update();

    // 历史链接使用原始样本序号，列表按新到旧排列。仅挂载目标硬盘所在页。
    if (group.hasAttribute('data-smart-disk')) {
      smartPages.set(group.dataset.smartDisk, function(sample){
        if (sample >= Number(records)) return;
        const targetPage = 1 + Math.floor((Number(records) - 1 - sample) / Number(group.dataset.pageSize));
        parent.open = true;
        rule.open = true;
        if (page !== targetPage || !content.firstChild) {
          page = targetPage;
          render();
        }
      });
    }
  });

  function prepareSmartTarget(hash){
    const match = /^#smart-record-([0-9]+)-([0-9]+)$/.exec(hash);
    if (!match) return;
    smartPages.get(match[1])?.(Number(match[2]));
    return document.getElementById(hash.slice(1));
  }
  // 点击时先补齐原生锚点。直接打开、历史前进后退时目标可能尚未挂载。
  document.addEventListener('click', function(event){
    const link = event.target.closest('a[href^="#smart-record-"]');
    if (link) prepareSmartTarget(link.hash);
  });
  function followSmartHash(){
    prepareSmartTarget(location.hash)?.scrollIntoView({block:'center', behavior:'instant'});
  }
  window.addEventListener('hashchange', followSmartHash);
  followSmartHash();

  if (view) {
    const controls = storage.querySelector('.storage-switch');
    controls.addEventListener('click', function(event){
      const button = event.target.closest('button');
      if (!button) return;
      if (button.getAttribute('aria-pressed') !== 'true') view.show(button.dataset.view === 'disks');
      try { localStorage.setItem(preference, button.dataset.view); } catch { /* 离线文件可能禁用存储。 */ }
    });
    // RAID 和卷定位到存储组，SMART 定位到完整指标。临时跳转不覆盖手动选择。
    function followTarget(target){
      const mode = diskTargetView(target);
      if (!mode || (mode === 'disks') === storage.classList.contains('disks-only')) return false;
      view.show(mode === 'disks');
      return true;
    }
    document.addEventListener('click', function(event){
      const link = event.target.closest('a[href^="#"]');
      if (link) followTarget(document.getElementById(link.hash.slice(1)));
    });
    window.addEventListener('hashchange', function(){
      const target = document.querySelector(':target');
      if (followTarget(target)) target.scrollIntoView();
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
});

// 关注入口、章节菜单和应用分类共用原生锚点，先展开目标所在的折叠内容。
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
    for (var node = target; node; node = node.parentElement) if (node.tagName === 'DETAILS') node.open = true;
    if (previous) previous.classList.remove('report-target');
    previous = target;
    target.classList.add('report-target');
    clearTimeout(timer);
    timer = setTimeout(function(){target.classList.remove('report-target'); previous = null;}, 1800);
    if (target.tagName === 'TR') requestAnimationFrame(function(){revealMetric(target);});
  });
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
