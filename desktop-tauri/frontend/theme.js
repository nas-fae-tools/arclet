(() => {
  const { invoke } = window.__TAURI__.core;
  const { listen } = window.__TAURI__.event;
  const root = document.documentElement;
  const forced = matchMedia('(forced-colors: active)');
  const builtin = {
    // 沿用已保存的 system 标识，让旧默认主题直接切换到软件白底。
    system: {name: '默认主题', mode: 'light'},
    'warm-paper': {name: '暖纸', mode: 'light'},
    'mist-blue': {name: '雾蓝', mode: 'dark'},
    midnight: {name: '暗夜模式', mode: 'dark'},
  };
  let state, access = 0, assetRevision = 0;
  const solid = document.body.classList.contains('desktop-ui');
  const pixel = solid ? document.createElement('canvas').getContext('2d') : null;
  let painted = Promise.resolve();

  function syncBackground() {
    let color = null;
    if (pixel) {
      const background = getComputedStyle(document.body).backgroundColor;
      root.style.backgroundColor = background;
      pixel.fillStyle = background;
      pixel.fillRect(0, 0, 1, 1);
      color = [...pixel.getImageData(0, 0, 1, 1).data].slice(0, 3);
    }
    painted = painted.catch(console.error).then(() => invoke('appearance_ready', { color }));
    return painted;
  }
  const localAsset = key => `http://nasdiag-theme.localhost/${key}?r=${assetRevision}`;

  function artworkSources() {
    const assets = new Set(state?.assets);
    if (!forced.matches && assets.has('ball-idle')) return name => assets.has('ball-' + name)
      ? localAsset('ball-' + name) : 'assets/floating-ball/' + name + '.png';
    return name => 'assets/floating-ball/' + name + '.png';
  }

  // 仅映射固定色槽，不执行主题包中的样式、脚本或任意 URL。
  const colorSlots = {
    background: 'theme-base', accent: 'theme-accent', text: 'ink', muted: 'muted', surface: 'surface',
    hover: 'wash', selection: 'selection', group: 'theme-group', control: 'control-fill',
    border: 'control-border', focus: 'focus', on_accent: 'on-accent',
  };
  function paintColors(element, colors) {
    const slots = {...colorSlots};
    if (element.classList.contains('badge-page')) Object.assign(slots, {badge: 'theme-base', badge_text: 'ink'});
    if (element.classList.contains('ball-status')) Object.assign(slots, {bubble: 'surface', bubble_text: 'ink'});
    for (const variable of Object.values(slots)) element.style.removeProperty('--' + variable);
    for (const [key, variable] of Object.entries(slots)) {
      if (colors[key]) element.style.setProperty('--' + variable, colors[key]);
    }
  }

  function apply() {
    if (!state) return;
    const { preferences, manifest, assets } = state;
    const theme = manifest ? { mode: manifest.mode, ...manifest.colors } : builtin[preferences.theme];
    const appearance = forced.matches ? {} : theme || {};
    const body = document.body;
    if (appearance.mode) root.dataset.themeMode = appearance.mode;
    else delete root.dataset.themeMode;
    body.dataset.palette = forced.matches ? '' : preferences.theme;
    root.dataset.palette = body.dataset.palette;
    paintColors(body, appearance);
    const settings = body.classList.contains('settings-page') && assets.includes('settings-background');
    const background = forced.matches || preferences.theme === 'midnight' ? null : preferences.custom ? localAsset('custom')
      : settings ? localAsset('settings-background') : assets.includes('background') ? localAsset('background') : null;
    if (background) body.style.setProperty('--theme-image', `url("${background}")`);
    else body.style.removeProperty('--theme-image');
    body.style.setProperty('--theme-image-opacity', String(preferences.opacity / 100));
    syncBackground();
    root.toggleAttribute('data-theme-image', Boolean(background));
    const frameSettings = { sources: artworkSources(), themed: !forced.matches && assets.includes('ball-idle') };
    window.dispatchEvent(new CustomEvent('theme-artwork', { detail: frameSettings }));
    const emptyMonitor = document.querySelector('#watch-art');
    if (emptyMonitor) {
      emptyMonitor.hidden = forced.matches || !assets.includes('empty-monitor');
      if (!emptyMonitor.hidden) emptyMonitor.src = localAsset('empty-monitor');
      else emptyMonitor.removeAttribute('src');
    }
    refreshImages(document);
    const grid = document.querySelector('#theme-options');
    if (grid) renderSettings(grid, state);
  }

  const iconKeys = {
    'logo': 'window-logo', 'report': 'open-report', 'refresh': 'retry'
  };
  function refreshImages(container) {
    const keys = new Set(forced.matches ? [] : state?.assets || []);
    const selector = 'img[data-theme-original], #empty img, .titlebar > img, svg:has(use), [data-theme-icon], #add-folder svg, #change-archive svg';
    const graphics = container.querySelectorAll(selector);
    for (const graphic of container.matches?.(selector) ? [container, ...graphics] : graphics) {
      if (graphic instanceof HTMLImageElement) {
        graphic.dataset.themeOriginal ||= graphic.getAttribute('src');
        const slot = graphic.closest('.titlebar') ? 'icon-window-logo' : 'empty-analysis';
        const url = keys.has(slot) ? localAsset(slot) : graphic.dataset.themeOriginal;
        if (graphic.getAttribute('src') !== url) graphic.src = url;
        continue;
      }
      if (graphic.closest('.caption-buttons')) continue;
      const overrides = {'add-folder':'add-folder','change-archive':'change-folder','open-archive':'open-folder'};
      const icon = graphic.dataset.themeIcon || overrides[graphic.parentElement?.id] || graphic.querySelector('use')?.getAttribute('href')?.split('#icon-')[1];
      if (!icon) continue;
      const key = 'icon-' + (iconKeys[icon] || icon);
      const image = graphic.nextElementSibling;
      if (!keys.has(key)) {
        if (image?.classList.contains('theme-icon')) image.remove();
        graphic.style.removeProperty('display');
      } else if (!image?.classList.contains('theme-icon') || image.getAttribute('src') !== localAsset(key)) {
        if (image?.classList.contains('theme-icon')) image.remove();
        const replacement = new Image();
        replacement.className = 'theme-icon';
        replacement.alt = '';
        replacement.onload = () => { if (graphic.nextElementSibling === replacement) graphic.style.display = 'none'; };
        replacement.onerror = () => { replacement.remove(); graphic.style.removeProperty('display'); };
        replacement.src = localAsset(key);
        graphic.after(replacement);
      }
    }
  }

  function setState(status) {
    if (!status?.preferences) return;
    const previous = state;
    state = status;
    if (!previous || previous.preferences.theme !== state.preferences.theme || previous.preferences.custom !== state.preferences.custom
      || JSON.stringify(previous.catalog) !== JSON.stringify(state.catalog)) assetRevision++;
    apply();
  }

  let change = Promise.resolve();
  const notify = (message, kind = 'error') => {
    const node = document.querySelector('#theme-error');
    node.dataset.kind = kind;
    node.textContent = message ? String(message) : '';
  };
  const execute = (action, input = {}) => invoke('appearance_change', {action, ...input});
  function queue(operation) {
    change = change.then(async () => {
      notify('');
      try { await operation(); }
      catch (error) { notify(error); }
    });
  }

  function confirmRemoval(id, name, button) {
    const dialog = document.querySelector('#theme-confirm');
    const current = id === state.preferences.theme;
    document.querySelector('#theme-confirm-text').textContent = `从助手中移除「${name}」？原始主题包会保留。` +
      (current ? '移除后将切回默认主题。' : '');
    dialog.onclose = () => {
      if (dialog.returnValue !== 'confirm') {
        button.focus({ preventScroll: true });
        return;
      }
      queue(async () => {
        const grid = document.querySelector('#theme-options');
        const index = [...grid.children].indexOf(button.parentElement);
        setState(await execute('delete', {value:id}));
        const next = current ? grid.querySelector('[data-theme="system"]') :
          (grid.children[index] || grid.lastElementChild)?.querySelector('[data-theme]');
        next?.focus({ preventScroll: true });
        next?.scrollIntoView({block:'nearest'});
        notify('已移除主题，原始主题包已保留。', 'success');
      });
    };
    dialog.returnValue = 'cancel';
    dialog.showModal();
  }

  function renderSettings(grid, status) {
    const focus = document.activeElement;
    const focused = focus.closest('.theme-card')?.querySelector('[data-theme]')?.dataset.theme;
    const list = [...Object.entries(builtin), ...Object.entries(status.catalog)];
    grid.replaceChildren();
    for (const [id, theme] of list) {
      const card = document.createElement('div');
      card.className = 'theme-card';
      const choose = document.createElement('button');
      choose.type = 'button';
      choose.dataset.theme = id;
      choose.setAttribute('aria-pressed', String(id === status.preferences.theme));
      const swatch = document.createElement('span');
      swatch.className = 'theme-swatch theme-preview';
      if (builtin[id]) swatch.dataset.palette = id;
      else if (!forced.matches) {
        swatch.style.colorScheme = theme.mode;
        paintColors(swatch, theme.colors);
      }
      swatch.setAttribute('aria-hidden', 'true');
      swatch.innerHTML = `
        <span class="preview-window">
          <span class="preview-title"><img src="assets/normal.png" alt="">日志列表</span>
          <span class="preview-task"><span class="preview-file" aria-hidden="true"></span>diag_1207.tgz</span>
          <span class="preview-task preview-selected"><span class="preview-file" aria-hidden="true"></span>diag_1206.tgz</span>
          <span class="preview-menu"><span>打开报告</span><span>打开目录</span></span>
        </span>`;
      const name = document.createElement('span');
      name.className = 'theme-name';
      name.textContent = choose.dataset.hint = theme.name;
      choose.append(swatch, name);
      choose.onclick = () => queue(async () => { setState(await execute('select', {value:id})); });
      card.append(choose);
      if (!builtin[id]) {
        const remove = document.createElement('button');
        remove.type = 'button';
        remove.className = 'icon-button theme-remove';
        remove.innerHTML = '<svg aria-hidden="true" viewBox="0 0 24 24"><path d="M4 7h16M9 7V4h6v3m3 0-1 13H7L6 7m4 4v5m4-5v5"/></svg>';
        remove.dataset.hint = '移除主题（保留原始主题包）';
        remove.setAttribute('aria-label', '移除主题 ' + theme.name);
        remove.onclick = () => confirmRemoval(id, theme.name, remove);
        card.append(remove);
      }
      grid.append(card);
      if (id === focused) (focus.matches('.theme-remove') ? card.lastElementChild : choose).focus({ preventScroll: true });
    }
    const opacity = document.querySelector('#theme-opacity');
    if (document.activeElement !== opacity) opacity.value = status.preferences.opacity;
    document.querySelector('#theme-opacity-value').value = opacity.value + '%';
    document.querySelector('#theme-restore').disabled = !status.preferences.custom;
    document.querySelector('#theme-default').disabled = status.preferences.theme === 'system';
  }

  function contrast(a, b) {
    const luminance = hex => hex.slice(1).match(/../g).reduce((sum, value, i) => {
      const c = parseInt(value, 16) / 255;
      return sum + [0.2126, 0.7152, 0.0722][i] * (c <= .04045 ? c / 12.92 : ((c + .055) / 1.055) ** 2.4);
    }, 0);
    const x = luminance(a), y = luminance(b);
    return (Math.max(x,y) + .05) / (Math.min(x,y) + .05);
  }

  function previewSamples({manifest, images, warnings}) {
    const target = document.querySelector('#review-samples');
    const dark = manifest.mode === 'dark';
    const c = manifest.colors;
    const text = c.text || (dark ? '#F1F3F7' : '#202833');
    const muted = c.muted || (dark ? '#B9C3D1' : '#515D6D');
    const surface = c.surface || (dark ? '#272C35' : '#FFFFFF');
    const checks = [['主文字',text,c.background], ['次要文字',muted,c.background], ['强调色',c.accent,c.background],
      ['悬停行',text,c.hover], ['分组文字',text,c.group], ['控件文字',text,c.control],
      ['按钮文字',c.on_accent || (dark ? '#122039' : '#FFFFFF'),c.accent], ['菜单文字',text,surface],
      ['选中行',text,c.selection], ['气泡文字',c.bubble_text || text,c.bubble || surface], ['值班标记',c.badge_text || text,c.badge || c.background]];
    for (const [label, fg, bg] of checks) {
      if (bg && contrast(fg, bg) < 4.5) warnings.push(`${label}对比度不足：${fg} / ${bg}，建议至少 4.5:1。`);
    }
    for (const [label, background, line] of [['主窗口', images.background, 'diag_示例.tgz'], ['设置', images['settings-background'] || images.background, '外观 · 主题预览']]) {
      const panel = document.createElement('div');
      panel.className = 'review-swatch';
      panel.textContent = label;
      panel.style.color = c.accent;
      panel.style.backgroundColor = c.background;
      if (background) panel.style.backgroundImage = `linear-gradient(${c.background}c7, ${c.background}c7), url("${background}")`;
      const item = document.createElement('span');
      item.style.color = text;
      item.style.backgroundColor = label === '设置' ? surface : c.selection || 'transparent';
      item.textContent = line;
      panel.append(item);
      target.append(panel);
    }
    for (const prefix of ['icon-', 'artwork']) {
      const row = document.createElement('div');
      row.className = 'review-art';
      row.style.backgroundColor = c.background;
      for (const [name, url] of Object.entries(images)) {
        if (prefix === 'artwork' ? !/^(ball|empty)-/.test(name) : !name.startsWith(prefix)) continue;
        const image = new Image();
        image.alt = image.title = name;
        if (prefix !== 'icon-') image.className = 'review-large';
        image.src = url;
        row.append(image);
      }
      if (row.childElementCount) target.append(row);
    }
    return `${dark ? '深色' : '浅色'} · 底色 ${c.background} · 强调色 ${c.accent}` +
      (warnings.length ? '\n' + warnings.join('\n') : '\n检查通过。') +
      (state.preferences.custom && (images.background || images['settings-background']) ? '\n当前自定义背景会覆盖包内背景，可在外观页恢复。' : '');
  }

  function bindThemeTools() {
    const $ = selector => document.querySelector(selector);
    const kit = $('#theme-kit'), review = $('#theme-review');
    const accept = $('#review-import'), cancel = $('#review-cancel');
    $('#theme-ai').onclick = () => {
      $('#kit-message').textContent = '';
      $('#kit-guide').open = false;
      kit.showModal();
    };
    $('#kit-close').onclick = () => kit.close();
    for (const [id, action] of [['kit-save','kit'],['kit-example','example'],['theme-template','template']]) {
      const button = $('#' + id);
      button.onclick = async () => {
        button.disabled = true;
        try { $('#kit-message').textContent = await execute(action) ? '已保存。' : ''; }
        catch (error) { $('#kit-message').textContent = String(error); }
        finally { button.disabled = false; }
      };
    }
    async function copy(value, message) {
      try {
        await navigator.clipboard.write([new ClipboardItem({'text/plain': Promise.resolve(value).then(text => new Blob([text], {type:'text/plain'}))})]);
        message.textContent = '已复制。';
      } catch { message.textContent = '复制失败，请重试或手动复制。'; }
    }
    $('#kit-copy').onclick = () => copy(execute('prompt'), $('#kit-message'));
    $('#theme-default').onclick = () => queue(async () => setState(await execute('select', {value:'system'})));
    let pending;
    const result = $('#review-result');
    $('#review-copy').onclick = () => copy('请根据以下检查结果修复 NAS 诊断助手主题包，并重新提供可导入的文件。\n' + result.textContent, $('#review-message'));
    cancel.onclick = () => review.close();
    review.onclose = () => {
      if (pending) execute('discard', {value:pending.token}).catch(console.error);
      pending = null;
      $('#review-samples').replaceChildren();
    };
    $('#theme-import').onclick = () => queue(async () => {
      const value = await execute('pick-theme');
      if (!value) return;
      accept.hidden = $('#review-copy').hidden = true;
      $('#review-title').textContent = '检查主题';
      $('#review-message').textContent = '';
      result.textContent = '正在检查配置和图片…';
      review.showModal();
      try {
        const checked = await execute('preview', {value});
        if (!review.open) return execute('discard', {value:checked.token});
        pending = checked;
        $('#review-title').textContent = checked.manifest.name;
        result.textContent = previewSamples(checked) + (checked.duplicate ? `\n确认后将替换同 ID 主题“${checked.duplicate}”。` : '\n导入后点击主题卡片应用。');
        accept.textContent = checked.duplicate ? '确认替换' : '确认导入';
        accept.hidden = false;
      } catch (error) {
        $('#review-title').textContent = '主题检查未通过';
        result.textContent = String(error);
      }
      $('#review-copy').hidden = false;
    });
    accept.onclick = () => {
      if (!pending) return;
      const {token, duplicate} = pending;
      pending = null;
      review.close();
      queue(async () => {
        setState(await execute('import', {value:token, replace:Boolean(duplicate)}));
        notify(duplicate ? '已替换主题。' : '已导入，点击主题卡片应用。', 'success');
      });
    };
  }

  const grid = document.querySelector('#theme-options');
  if (grid) {
    bindThemeTools();
    document.querySelector('#theme-pick').onclick = () => queue(async () => {
      const value = await execute('pick-background');
      if (value) setState(await execute('background', {value}));
    });
    document.querySelector('#theme-restore').onclick = () => queue(async () => { setState(await execute('restore-background')); });
    const opacity = document.querySelector('#theme-opacity');
    opacity.oninput = () => {
      document.querySelector('#theme-opacity-value').value = opacity.value + '%';
      document.body.style.setProperty('--theme-image-opacity', String(Number(opacity.value) / 100));
    };
    opacity.onchange = () => {
      const value = Number(opacity.value);
      queue(async () => {
        try { setState(await execute('opacity', {opacity:value})); }
        catch (error) {
          opacity.value = state.preferences.opacity;
          apply();
          throw error;
        }
      });
    };
  }
  let frame;
  const additions = new Set();
  const observer = new MutationObserver(records => {
    for (const record of records) for (const node of record.addedNodes) {
      if (node.nodeType === 1 && !node.classList.contains('theme-icon')) additions.add(node.closest('svg') || node);
    }
    if (additions.size && !frame) frame = requestAnimationFrame(() => {
      frame = 0;
      for (const node of additions) if (node.isConnected) refreshImages(node);
      additions.clear();
    });
  });
  if (document.body.classList.contains('desktop-ui')) observer.observe(document.body, {childList: true, subtree: true});
  forced.addEventListener('change', apply);
  window.nasdiagThemeReady = listen('appearance-changed', ({payload}) => { access++; assetRevision++; setState(payload); }).then(async () => {
    const started = access;
    const current = await invoke('appearance_state');
    if (started === access) setState(current);
    await painted;
  }).catch(async error => {
    if (grid) notify(error);
    console.error(error);
    await syncBackground();
  });
})();
