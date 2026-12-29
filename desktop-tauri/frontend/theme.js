(() => {
  const { invoke } = window.__TAURI__.core;
  const { listen } = window.__TAURI__.event;
  const root = document.documentElement;
  const forced = matchMedia('(forced-colors: active)');
  const builtin = {
    // 沿用已保存的 system 标识，原生材质不可用时使用浅色底板。
    // 保持 4 浅 + 4 深顺序，使 4 列画廊默认按两行整齐对齐。
    system: { name: '默认主题', mode: 'light' },
    'warm-paper': { name: '暖纸', mode: 'light' },
    'bamboo-shade': { name: '竹影', mode: 'light' },
    'iris-mist': { name: '烟紫', mode: 'light' },
    'mist-blue': { name: '雾蓝', mode: 'dark' },
    midnight: { name: '暗夜模式', mode: 'dark' },
    'pine-ink': { name: '松烟', mode: 'dark' },
    'obsidian-gold': { name: '玄金', mode: 'dark' },
  };
  // 紫金山天文台 GB/T 33661-2017 正月初一公历日期表（2025–2060），规避 2025–2029 无大年三十与 ICU 历法偏差。
  const lunarNewYear = {
    2025: '01-29', 2026: '02-17', 2027: '02-06', 2028: '01-26', 2029: '02-13', 2030: '02-03',
    2031: '01-23', 2032: '02-11', 2033: '01-31', 2034: '02-19', 2035: '02-08', 2036: '01-28',
    2037: '02-15', 2038: '02-04', 2039: '01-24', 2040: '02-12', 2041: '02-01', 2042: '01-22',
    2043: '02-10', 2044: '01-30', 2045: '02-17', 2046: '02-06', 2047: '01-26', 2048: '02-14',
    2049: '02-02', 2050: '01-23', 2051: '02-11', 2052: '02-01', 2053: '02-19', 2054: '02-08',
    2055: '01-28', 2056: '02-15', 2057: '02-04', 2058: '01-24', 2059: '02-12', 2060: '02-02',
  };
  let state, access = 0, assetRevision = 0;
  let activeFilter = 'all';
  let holidayOverride = null, lastHoliday = null, midnightTimer = 0;
  const currentDate = () => holidayOverride ? new Date(holidayOverride.getTime()) : new Date();
  function detectHoliday(date = currentDate()) {
    const y = date.getFullYear(), m = date.getMonth() + 1, d = date.getDate();
    if (m === 12 && d === 25) return 'christmas';
    const dayIndex = Date.UTC(y, m - 1, d) / 86400000;
    const anchor = lunarNewYear[y];
    if (anchor) {
      const [am, ad] = anchor.split('-').map(Number);
      const anchorIndex = Date.UTC(y, am - 1, ad) / 86400000;
      // 除夕（正月初一前 1 天）至正月十五元宵节（正月初一后 14 天），共 16 天完整覆盖整个春节。
      if (dayIndex >= anchorIndex - 1 && dayIndex <= anchorIndex + 14) return 'spring-festival';
      return null;
    }
    try {
      const fmt = new Intl.DateTimeFormat('en-u-ca-chinese', { month: 'numeric', day: 'numeric' });
      const parts = Object.fromEntries(fmt.formatToParts(date).map(p => [p.type, p.value]));
      if (parts.month === '1' && Number(parts.day) >= 1 && Number(parts.day) <= 15) return 'spring-festival';
      const tomorrow = new Date(y, m - 1, d + 1, 12);
      const nextParts = Object.fromEntries(fmt.formatToParts(tomorrow).map(p => [p.type, p.value]));
      if (nextParts.month === '1' && Number(nextParts.day) === 1) return 'spring-festival';
    } catch { /* 无农历区域数据时退回默认悬浮球 */ }
    return null;
  }
  function scheduleMidnightCheck() {
    clearTimeout(midnightTimer);
    if (holidayOverride) return;
    const now = new Date();
    const next = new Date(now.getFullYear(), now.getMonth(), now.getDate() + 1, 0, 0, 1);
    const delay = Math.max(1000, next.getTime() - now.getTime());
    midnightTimer = setTimeout(() => {
      const nextHoliday = detectHoliday();
      if (nextHoliday !== lastHoliday) apply();
      else scheduleMidnightCheck();
    }, delay);
  }
  window.__nasdiagSetHolidayTestDate = value => {
    holidayOverride = value ? new Date(value + 'T12:00:00') : null;
    apply();
  };
  const solid = document.body.classList.contains('desktop-ui');
  const pixel = solid ? document.createElement('canvas').getContext('2d') : null;
  const materialWindow = document.body.matches('.main-page, .settings-page, .log-page, .update-window, .cloud-history-page, .badge-page, .status-bubble');
  let painted = Promise.resolve();
  let revision = 0;

  function previewFrost(level) {
    // DWM 控制模糊半径；拖动时只调整遮罩，跨过零点才切换系统材质。
    document.body.style.setProperty('--frost-tint', (100 - level) + '%');
  }

  function syncBackground(frost = state?.preferences.frost ?? 0) {
    const current = ++revision;
    const enabled = materialWindow && frost > 0 && root.dataset.palette === 'system'
      && !state?.manifest && !forced.matches;
    if (!enabled) root.removeAttribute('data-material');
    // 原生窗口保持隐藏，等合成结果和最终底色一致后再放行首帧。快速切换只展示最后一次选择。
    painted = painted.catch(console.error).then(async () => {
      if (current !== revision) return;
      const material = materialWindow && await invoke('window_material', { enabled }).catch(() => false);
      if (current !== revision) return;
      root.toggleAttribute('data-material', material);
      let color = null;
      if (material) {
        root.style.backgroundColor = 'transparent';
      } else if (pixel) {
        const background = getComputedStyle(document.body).backgroundColor;
        root.style.backgroundColor = background;
        pixel.fillStyle = background;
        pixel.fillRect(0, 0, 1, 1);
        color = [...pixel.getImageData(0, 0, 1, 1).data].slice(0, 3);
      }
      await invoke('appearance_ready', { color });
    });
    return painted;
  }
  const localAsset = key => `http://nasdiag-theme.localhost/${key}?r=${assetRevision}`;
  const defaultBallUrl = name => {
    const holiday = forced.matches ? null : detectHoliday();
    return holiday
      ? `assets/floating-ball/holidays/${holiday}/${name}.webp`
      : `assets/floating-ball/${name}.webp`;
  };
  // 高对比度使用日常小弧。跟随导入主题时使用该主题提供的整套素材，其余情况按日期显示小弧。
  function resolveArtwork() {
    const assets = new Set(state?.assets);
    if (!forced.matches && state?.preferences?.ball !== 'default' && assets.has('ball-idle')) {
      // 旧主题没有新增状态帧，继续用同一角色的待机图，由应用绘制状态反馈。
      return {
        sources: name => localAsset(assets.has('ball-' + name) ? 'ball-' + name : 'ball-idle'),
        profile: 'custom', accent: state?.manifest?.colors?.accent || null,
      };
    }
    return { sources: defaultBallUrl, profile: forced.matches ? 'default' : detectHoliday() || 'default', accent: null };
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
    previewFrost(preferences.frost);
    lastHoliday = detectHoliday();
    scheduleMidnightCheck();
    root.toggleAttribute('data-theme-image', Boolean(background));
    syncBackground();
    const frameSettings = resolveArtwork();
    window.dispatchEvent(new CustomEvent('theme-artwork', { detail: frameSettings }));
    const empty = document.querySelector('#empty img');
    if (empty) {
      // 空态只取当前角色的待机帧。仅提供独立空态插画的旧主题仍可使用自己的图片。
      const standalone = !forced.matches && preferences.ball !== 'default'
        && !assets.includes('ball-idle') && assets.includes('empty-analysis');
      const source = standalone ? localAsset('empty-analysis') : frameSettings.sources('idle');
      if (empty.getAttribute('src') !== source) {
        empty.onerror = () => {
          empty.onerror = null;
          empty.src = 'assets/floating-ball/idle.webp';
        };
        empty.src = source;
      }
    }
    const emptyMonitor = document.querySelector('#watch-art');
    if (emptyMonitor) {
      emptyMonitor.hidden = forced.matches || !assets.includes('empty-monitor');
      if (!emptyMonitor.hidden) emptyMonitor.src = localAsset('empty-monitor');
      else emptyMonitor.removeAttribute('src');
    }
    // 默认主题没有替换图标。离开自定义主题时恢复一次原图，之后无需监听任务列表的增删。
    const restore = imageKeys.size > 0;
    imageKeys = new Set(forced.matches ? [] : assets.filter(key => key.startsWith('icon-')));
    observer.disconnect();
    additions.clear();
    if (restore || imageKeys.size) refreshImages(document);
    if (solid && imageKeys.size) observer.observe(body, {childList: true, subtree: true});
    const grid = document.querySelector('#theme-options');
    if (grid) renderSettings(grid, state);
  }

  const iconKeys = {
    'logo': 'window-logo', 'report': 'open-report', 'refresh': 'retry'
  };
  let imageKeys = new Set();
  function refreshImages(container) {
    const keys = imageKeys;
    const selector = '.titlebar > img, svg:has(use), [data-theme-icon], #add-folder svg, #change-archive svg';
    const graphics = container.querySelectorAll(selector);
    for (const graphic of container.matches?.(selector) ? [container, ...graphics] : graphics) {
      if (graphic instanceof HTMLImageElement) {
        graphic.dataset.themeOriginal ||= graphic.getAttribute('src');
        const url = keys.has('icon-window-logo') ? localAsset('icon-window-logo') : graphic.dataset.themeOriginal;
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
    const importedEntries = Object.entries(status.catalog);
    const filters = document.querySelector('#theme-filters');
    if (filters) {
      const importedButton = filters.querySelector('[data-theme-filter="imported"]');
      if (importedButton) importedButton.hidden = importedEntries.length === 0;
      if (activeFilter === 'imported' && importedEntries.length === 0) activeFilter = 'all';
      for (const btn of filters.querySelectorAll('[data-theme-filter]')) {
        btn.setAttribute('aria-pressed', String(btn.dataset.themeFilter === activeFilter));
      }
    }
    const allThemes = [...Object.entries(builtin), ...importedEntries];
    const list = allThemes.filter(([id, theme]) => {
      if (activeFilter === 'light') return theme.mode === 'light';
      if (activeFilter === 'dark') return theme.mode === 'dark';
      if (activeFilter === 'imported') return !builtin[id];
      return true;
    });
    const fallbackBall = defaultBallUrl('idle');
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
          <span class="preview-title"><span class="preview-dot"></span><span class="preview-bar"></span></span>
          <span class="preview-task"><span class="preview-file"></span><span class="preview-line"></span></span>
          <span class="preview-task preview-selected"><span class="preview-file"></span><span class="preview-line preview-line-short"></span></span>
          <span class="preview-menu"><i></i><i></i></span>
        </span>`;
      const ballIcon = new Image();
      ballIcon.className = 'preview-ball';
      ballIcon.alt = '';
      if (!builtin[id] && theme.floating_ball && !forced.matches) {
        ballIcon.onerror = () => { ballIcon.onerror = null; ballIcon.src = fallbackBall; };
        ballIcon.src = localAsset('preview-ball-' + id);
      } else {
        ballIcon.src = fallbackBall;
      }
      swatch.append(ballIcon);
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
    const isMidnight = status.preferences.theme === 'midnight';
    const pick = document.querySelector('#theme-pick');
    const restore = document.querySelector('#theme-restore');
    const opacity = document.querySelector('#theme-opacity');
    const backdropBar = document.querySelector('#appearance-backdrop-bar');
    const frost = document.querySelector('#theme-frost');
    const system = status.preferences.theme === 'system';
    frost.parentElement.hidden = !system;
    frost.disabled = forced.matches;
    if (document.activeElement !== frost) frost.value = status.preferences.frost;
    document.querySelector('#theme-frost-value').value = frost.value + '%';
    if (document.activeElement !== opacity) opacity.value = status.preferences.opacity;
    document.querySelector('#theme-opacity-value').value = opacity.value + '%';
    if (pick) pick.disabled = isMidnight;
    restore.disabled = isMidnight || !status.preferences.custom;
    opacity.disabled = isMidnight;
    if (backdropBar) {
      if (isMidnight) backdropBar.dataset.hint = '暗夜模式使用纯黑底板，切换其他主题后恢复背景图片';
      else delete backdropBar.dataset.hint;
    }
    const ballBar = document.querySelector('#ball-options');
    if (ballBar) {
      document.querySelector('#ball-upgrade').hidden = !status.ball_upgrade;
      const selectedBall = status.preferences.ball || 'follow';
      for (const btn of ballBar.querySelectorAll('[data-ball]')) {
        btn.setAttribute('aria-pressed', String(btn.dataset.ball === selectedBall));
        btn.disabled = forced.matches;
        if (btn.dataset.ball === 'follow') btn.dataset.hint = ballSummary(status.manifest, status.ball_upgrade);
      }
    }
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

  function ballSummary(manifest, upgrade) {
    if (!manifest?.floating_ball) return '悬浮球使用内置小弧。';
    return upgrade
      ? `悬浮球需要升级到最新版（${upgrade.old_frames} → ${upgrade.new_frames} 帧）。离线、在线接待、值班提醒和更新就绪暂时沿用主题待机图。`
      : '悬浮球提供完整的主题状态动画。';
  }

  function ballUpgradeInstructions(manifest, upgrade) {
    return [
      `请以原主题包「${manifest.name}」为基础升级悬浮球，保留主题 ID ${JSON.stringify(manifest.id)}、配色、背景、其他素材及原 ${upgrade.old_frames} 帧。`,
      `将 theme.json 中的 schema_version 改为 ${upgrade.schema_version}，沿用原 floating_ball 路径，并补齐下列 ${upgrade.files.length} 张 256×256 透明 PNG。`,
      ...upgrade.files,
      '沿用 idle.png 的角色、机位、尺寸和重心。四角透明，中心 alpha 至少 250/255。每帧单独保存，右上角为程序提醒留白。',
      `确认 ${upgrade.new_frames} 帧齐全后，将 theme.json 与素材打包为 .ugtheme 或 .zip，保持 theme.json 位于根目录。重新导入并确认替换同 ID 主题。`,
    ].join('\n');
  }

  function previewSamples({manifest, images, warnings, ball_upgrade}) {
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
      '\n' + ballSummary(manifest, ball_upgrade) +
      (warnings.length ? '\n' + warnings.join('\n') : ball_upgrade ? '' : '\n检查通过。') +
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
      let error = false;
      try {
        await navigator.clipboard.write([new ClipboardItem({'text/plain': Promise.resolve(value).then(text => new Blob([text], {type:'text/plain'}))})]);
      } catch { error = true; }
      const feedback = error ? '复制失败，请重试。' : '已复制。';
      if (message) message.textContent = feedback;
      else notify(feedback, error ? 'error' : 'success');
    }
    $('#kit-copy').onclick = () => copy(execute('prompt'), $('#kit-message'));
    $('#ball-upgrade-copy').onclick = () => {
      if (state?.ball_upgrade) return copy(ballUpgradeInstructions(state.manifest, state.ball_upgrade));
    };
    $('#theme-default').onclick = () => queue(async () => setState(await execute('select', {value:'system'})));
    let pending;
    const result = $('#review-result');
    $('#review-copy').onclick = () => {
      const upgrade = pending?.ball_upgrade;
      const instructions = upgrade ? '\n\n' + ballUpgradeInstructions(pending.manifest, upgrade) : '';
      return copy('请根据以下检查结果修复 NAS 诊断助手主题包，并重新提供可导入的文件。\n' + result.textContent + instructions, $('#review-message'));
    };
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
        const nextState = await execute('import', {value:token, replace:Boolean(duplicate)});
        if (activeFilter !== 'all' && activeFilter !== 'imported' && activeFilter !== nextState.manifest?.mode) activeFilter = 'all';
        setState(nextState);
        notify(duplicate ? '已替换主题。' : '已导入，点击主题卡片应用。', 'success');
      });
    };
  }

  const grid = document.querySelector('#theme-options');
  if (grid) {
    bindThemeTools();
    // 吸顶筛选栏和吸底背景栏可能随宽度换行，按实际遮挡范围露出整张卡片。
    const content = grid.closest('.settings-content');
    const header = document.querySelector('.appearance-header');
    const footer = document.querySelector('.appearance-footer');
    grid.addEventListener('focusin', event => {
      if (!event.target.matches(':focus-visible')) return;
      const card = event.target.closest('.theme-card');
      if (!card) return;
      const top = header.getBoundingClientRect().bottom + 3;
      const controls = document.querySelector('#ball-upgrade').hidden ? footer : footer.closest('.appearance-controls');
      const bottom = controls.getBoundingClientRect().top - 3;
      const bounds = card.getBoundingClientRect();
      if (bounds.top < top) content.scrollTop += bounds.top - top;
      else if (bounds.bottom > bottom) content.scrollTop += bounds.bottom - bottom;
    });
    const filters = document.querySelector('#theme-filters');
    if (filters) {
      const buttons = () => [...filters.querySelectorAll('[data-theme-filter]:not([hidden])')];
      for (const button of filters.querySelectorAll('[data-theme-filter]')) {
        button.onclick = () => {
          activeFilter = button.dataset.themeFilter;
          if (state) renderSettings(grid, state);
        };
        button.onkeydown = event => {
          if (!['ArrowLeft', 'ArrowRight', 'Home', 'End'].includes(event.key)) return;
          event.preventDefault();
          const list = buttons();
          const next = event.key === 'Home' ? 0 : event.key === 'End' ? list.length - 1
            : (list.indexOf(button) + (event.key === 'ArrowRight' ? 1 : -1) + list.length) % list.length;
          const target = list[next];
          activeFilter = target.dataset.themeFilter;
          target.focus();
          if (state) renderSettings(grid, state);
        };
      }
    }
    const ballOptions = document.querySelector('#ball-options');
    if (ballOptions) {
      const ballButtons = () => [...ballOptions.querySelectorAll('[data-ball]:not(:disabled)')];
      for (const button of ballOptions.querySelectorAll('[data-ball]')) {
        button.onclick = () => queue(async () => { setState(await execute('ball', { value: button.dataset.ball })); });
        button.onkeydown = event => {
          if (!['ArrowLeft', 'ArrowRight', 'Home', 'End'].includes(event.key)) return;
          event.preventDefault();
          const list = ballButtons();
          const next = event.key === 'Home' ? 0 : event.key === 'End' ? list.length - 1
            : (list.indexOf(button) + (event.key === 'ArrowRight' ? 1 : -1) + list.length) % list.length;
          const target = list[next];
          target.focus();
          queue(async () => { setState(await execute('ball', { value: target.dataset.ball })); });
        };
      }
    }
    document.querySelector('#theme-pick').onclick = () => queue(async () => {
      const value = await execute('pick-background');
      if (value) setState(await execute('background', {value}));
    });
    document.querySelector('#theme-restore').onclick = () => queue(async () => { setState(await execute('restore-background')); });
    const opacity = document.querySelector('#theme-opacity');
    const frost = document.querySelector('#theme-frost');
    const level = document.querySelector('#theme-frost-value');
    frost.oninput = () => {
      const value = frost.valueAsNumber;
      const wasOff = level.value === '0%';
      level.value = value + '%';
      previewFrost(value);
      if (wasOff !== (value === 0)) syncBackground(value);
    };
    frost.onchange = () => {
      const value = frost.valueAsNumber;
      queue(async () => {
        try { setState(await execute('frost', { frost: value })); }
        catch (error) {
          frost.value = state.preferences.frost;
          apply();
          throw error;
        }
      });
    };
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
  forced.addEventListener('change', apply);
  if (materialWindow) listen('system-material-changed', () => {
    if (state && root.dataset.palette === 'system') syncBackground();
  }).catch(console.error);
  const recheckHoliday = () => {
    if (state && detectHoliday() !== lastHoliday) apply();
  };
  window.addEventListener('focus', recheckHoliday);
  document.addEventListener('visibilitychange', () => {
    if (!document.hidden) recheckHoliday();
  });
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
