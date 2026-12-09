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
    if (!forced.matches && state?.assets.includes('ball-idle')) return name => localAsset('ball-' + name);
    return name => 'assets/floating-ball/' + name + '.png';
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
    const base = appearance.background;
    if (base) body.style.setProperty('--theme-base', base);
    else body.style.removeProperty('--theme-base');
    if (appearance.accent) body.style.setProperty('--theme-accent', appearance.accent);
    else body.style.removeProperty('--theme-accent');
    const background = forced.matches || preferences.theme === 'midnight' ? null : preferences.custom ? localAsset('custom')
      : assets.includes('background') ? localAsset('background') : null;
    if (background) body.style.setProperty('--theme-image', `url("${background}")`);
    else body.style.removeProperty('--theme-image');
    body.style.setProperty('--theme-image-opacity', String(preferences.opacity / 100));
    syncBackground();
    root.toggleAttribute('data-theme-image', Boolean(background));
    const frameSettings = { sources: artworkSources(), themed: !forced.matches && assets.includes('ball-idle') };
    window.dispatchEvent(new CustomEvent('theme-artwork', { detail: frameSettings }));
    refreshImages(document);
    const grid = document.querySelector('#theme-options');
    if (grid) renderSettings(grid, state);
  }

  const iconKeys = {
    'logo': 'window-logo', 'report': 'open-report', 'refresh': 'retry'
  };
  function refreshImages(container) {
    const keys = new Set(forced.matches ? [] : state?.assets || []);
    for (const graphic of container.querySelectorAll('img[data-theme-original], #empty img, svg:has(use)')) {
      if (graphic instanceof HTMLImageElement) {
        graphic.dataset.themeOriginal ||= graphic.getAttribute('src');
        const url = keys.has('empty-analysis') ? localAsset('empty-analysis') : graphic.dataset.themeOriginal;
        if (graphic.getAttribute('src') !== url) graphic.src = url;
        continue;
      }
      const icon = graphic.querySelector('use')?.getAttribute('href')?.split('#icon-')[1];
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
        replacement.onload = () => { graphic.style.display = 'none'; };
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
  const notify = error => { document.querySelector('#theme-error').textContent = error ? String(error) : ''; };
  const execute = (action, input = {}) => invoke('appearance_change', {action, ...input});
  function queue(operation) {
    change = change.then(async () => {
      notify('');
      try { await operation(); }
      catch (error) { notify(error); }
    });
  }

  function confirmAction(message, callback) {
    const dialog = document.querySelector('#theme-confirm');
    document.querySelector('#theme-confirm-text').textContent = message;
    dialog.onclose = () => { if (dialog.returnValue === 'confirm') queue(callback); };
    dialog.returnValue = 'cancel';
    dialog.showModal();
  }

  function renderSettings(grid, status) {
    const focused = document.activeElement?.dataset.theme;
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
      swatch.className = 'theme-swatch';
      if (builtin[id]) {
        swatch.classList.add('theme-preview');
        swatch.dataset.palette = id;
        swatch.setAttribute('aria-hidden', 'true');
        swatch.innerHTML = `
          <span class="preview-window">
            <span class="preview-title"><img src="assets/normal.png" alt="">日志列表</span>
            <span class="preview-task"><span class="preview-file" aria-hidden="true"></span>diag_1207.tgz</span>
            <span class="preview-task preview-selected"><span class="preview-file" aria-hidden="true"></span>diag_1206.tgz</span>
            <span class="preview-menu"><span>打开报告</span><span>打开目录</span></span>
          </span>`;
      } else {
        swatch.style.backgroundColor = theme.colors?.background;
      }
      const name = document.createElement('span');
      name.className = 'theme-name';
      name.textContent = choose.dataset.hint = theme.name;
      choose.append(swatch, name);
      choose.onclick = () => queue(async () => { setState(await execute('select', {value:id})); });
      card.append(choose);
      if (!builtin[id]) {
        const remove = document.createElement('button');
        remove.type = 'button';
        remove.className = 'theme-remove';
        remove.textContent = '×';
        remove.setAttribute('aria-label', '删除主题 ' + theme.name);
        remove.onclick = () => confirmAction('删除主题“' + theme.name + '”？', async () => { setState(await execute('delete', {value:id})); });
        card.append(remove);
      }
      grid.append(card);
      if (id === focused) choose.focus({ preventScroll: true });
    }
    const opacity = document.querySelector('#theme-opacity');
    if (document.activeElement !== opacity) opacity.value = status.preferences.opacity;
    document.querySelector('#theme-opacity-value').value = opacity.value + '%';
    document.querySelector('#theme-restore').disabled = !status.preferences.custom;
  }

  const grid = document.querySelector('#theme-options');
  if (grid) {
    document.querySelector('#theme-import').onclick = () => queue(async () => {
      const value = await execute('pick-theme');
      if (!value) return;
      const result = await execute('import', {value});
      if (result.duplicate) confirmAction('替换已导入的主题“' + result.duplicate + '”？', async () => {
        assetRevision++;
        setState(await execute('import', {value, replace:true}));
      });
      else setState(result);
    });
    document.querySelector('#theme-pick').onclick = () => queue(async () => {
      const value = await execute('pick-background');
      if (value) setState(await execute('background', {value}));
    });
    document.querySelector('#theme-restore').onclick = () => queue(async () => { setState(await execute('restore-background')); });
    document.querySelector('#theme-template').onclick = () => queue(() => execute('template'));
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
  const observer = new MutationObserver(() => {
    if (!frame) frame = requestAnimationFrame(() => { frame = 0; refreshImages(document); });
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
