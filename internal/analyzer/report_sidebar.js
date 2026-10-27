(function(){
  var main=document.getElementById('report-main');
  if(!main) return;
  var panels=Array.from(main.querySelectorAll('.report-panel'));
  var parents=Array.from(document.querySelectorAll('.nav-parent'));
  var leaves=Array.from(document.querySelectorAll('.nav-overview, .nav-child, .nav-file'));
  var sidebar=document.querySelector('.report-sidebar');
  function panelID(leaf){return leaf.dataset.panel||leaf.getAttribute('aria-controls');}
  function expand(parent, open){
    parent.setAttribute('aria-expanded',String(open));
    document.getElementById(parent.getAttribute('aria-controls')).hidden=!open;
  }
  function select(leaf, anchor){
    var panel=document.getElementById(panelID(leaf));
    if(!panel) return;
    main.querySelectorAll('.report-target').forEach(function(item){item.classList.remove('report-target');});
    panels.forEach(function(item){item.hidden=item!==panel;});
    leaves.forEach(function(item){
      if(item===leaf) item.setAttribute('aria-current','page');
      else item.removeAttribute('aria-current');
    });
    // 各组默认展开；选择内容只展开所属组，不自动收起用户正在查看的其它目录。
    var child=leaf.classList.contains('nav-file')?leaf.parentElement.previousElementSibling:leaf;
    if(child.classList.contains('nav-child')) expand(child.parentElement.previousElementSibling,true);
    if(leaf.classList.contains('nav-file')){
      child.setAttribute('aria-expanded','true');
      document.getElementById(child.dataset.files).hidden=false;
    }
    var navRect=leaf.getBoundingClientRect(), sidebarRect=sidebar.getBoundingClientRect();
    if(navRect.top<sidebarRect.top) sidebar.scrollTop+=navRect.top-sidebarRect.top;
    else if(navRect.bottom>sidebarRect.bottom) sidebar.scrollTop+=navRect.bottom-sidebarRect.bottom;
    main.querySelector('#report-crumb').textContent=panel.dataset.group||panel.dataset.source;
    main.querySelector('#report-panel-title').textContent=leaf.dataset.scrollTarget ? leaf.querySelector('span').textContent : panel.dataset.title;
    main.scrollTop=0;
    var targetID=anchor||leaf.dataset.scrollTarget;
    if(targetID){
      var target=document.getElementById(targetID);
      if(target&&panel.contains(target)){
        for(var node=target;node&&node!==panel;node=node.parentElement){if(node.tagName==='DETAILS')node.open=true;}
        if(target.tagName==='TR') target.classList.add('report-target');
        main.scrollTop+=target.getBoundingClientRect().top-main.getBoundingClientRect().top-12;
      }
    }
    if(leaf.dataset.reportFile){
      var file=Array.from(panel.querySelectorAll('[data-report-file]')).find(function(item){return item.dataset.reportFile===leaf.dataset.reportFile;});
      if(file){
        for(var node=file;node&&node!==panel;node=node.parentElement){if(node.tagName==='DETAILS')node.open=true;}
        file.scrollIntoView({block:'start',inline:'nearest'});
      }
    }
  }
  leaves.forEach(function(leaf){leaf.addEventListener('click',function(){
    if(leaf.dataset.files){
      var open=leaf.getAttribute('aria-expanded')!=='true';
      leaf.setAttribute('aria-expanded',String(open));
      document.getElementById(leaf.dataset.files).hidden=!open;
    }
    select(leaf);
  });});
  main.querySelectorAll('.overview-entry').forEach(function(item){item.addEventListener('click',function(){
    var anchor=item.dataset.targetAnchor||'';
    var leaf=leaves.find(function(candidate){return panelID(candidate)===item.dataset.targetPanel && (candidate.dataset.scrollTarget||'')===anchor;});
    if(!leaf) leaf=leaves.find(function(candidate){return candidate.classList.contains('nav-child')&&panelID(candidate)===item.dataset.targetPanel&&!candidate.dataset.scrollTarget;});
    if(leaf) select(leaf,anchor);
  });});
  main.querySelectorAll('.overview-toggle').forEach(function(toggle){toggle.addEventListener('click',function(){
    var open=toggle.getAttribute('aria-expanded')!=='true';
    document.getElementById(toggle.getAttribute('aria-controls')).querySelectorAll('[data-overview-extra]').forEach(function(item){item.hidden=!open;});
    toggle.setAttribute('aria-expanded',String(open));
    toggle.textContent=open?'收起':toggle.dataset.label;
  });});
  parents.forEach(function(parent){parent.addEventListener('click',function(){
    if(parent.getAttribute('aria-expanded')==='true') expand(parent,false);
    else select(parent.nextElementSibling.querySelector('.nav-child'));
  });});
  // 只隐藏已有节点；切换目录不重建表单，也不重置硬盘、批次或证据折叠状态。
  panels.forEach(function(panel){
    panel.querySelectorAll(':scope > details.fold-disk').forEach(function(item){item.open=true;});
  });
  document.body.classList.add('sidebar-ready');
  if(leaves.length) select(leaves[0]);
  window.addEventListener('pageshow',function(){
    main.querySelectorAll('textarea.template-editor').forEach(function(editor){editor.value=editor.defaultValue;});
  });
})();
