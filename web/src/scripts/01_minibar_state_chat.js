// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
  // ===== RisuMote Floating Mini-Bar state (initialized before initial applyUiPrefs()) =====
  let rsMiniBarMinimized = localStorage.getItem('rs_minibar_min') !== '0';
  let rsMiniBarAutoTimer = null;
  let rsMiniBarDrag = null;
  let lastRsMiniBarSig = '';

  function isBookMode() {
    return uiPref.theme === 'epub-2p-day' || uiPref.theme === 'epub-2p-night';
  }

  function applyUiPrefs() {
    document.documentElement.setAttribute('data-theme', uiPref.theme);
    document.documentElement.setAttribute('data-font', uiPref.font);
    document.documentElement.style.setProperty('--fsize', uiPref.fsize + 'px');
    document.documentElement.style.setProperty('--lh', String(uiPref.lh));
    document.body.classList.toggle('asset-blur', uiPref.assetMode === 'blur');
    document.body.classList.toggle('asset-hide', uiPref.assetMode === 'hide');
    document.body.classList.toggle('asset-fit-compact', uiPref.assetFit !== 'original');
    document.body.classList.toggle('asset-fit-original', uiPref.assetFit === 'original');
    document.body.classList.toggle('rs-zen-mode', Boolean(uiPref.zenMode));
    document.querySelectorAll('.theme-chip').forEach((c) => c.classList.toggle('active', c.getAttribute('data-theme-key') === uiPref.theme));
    document.body.classList.toggle('book-mode', isBookMode());
    const bgCol = getComputedStyle(document.documentElement).getPropertyValue('--bg').trim();
    if (bgCol) document.getElementById('themeColorMeta').setAttribute('content', bgCol);
    document.getElementById('fontSel').value = uiPref.font;
    document.getElementById('fsVal').textContent = uiPref.fsize.toFixed(1);
    document.getElementById('lhBtn').textContent = '줄간격 ' + uiPref.lh.toFixed(2);
    const amIcons = { show: '🖼️', blur: '🌫️', hide: '🙈' };
    const acb = document.getElementById('assetCycleBtn');
    acb.textContent = amIcons[uiPref.assetMode] || '🖼️';
    acb.className = 'pill icon-pill' + (uiPref.assetMode !== 'show' ? ' active' : '');
    document.getElementById('amShow').className = 'pill' + (uiPref.assetMode === 'show' ? ' active' : '');
    document.getElementById('amBlur').className = 'pill' + (uiPref.assetMode === 'blur' ? ' active' : '');
    document.getElementById('amHide').className = 'pill' + (uiPref.assetMode === 'hide' ? ' active' : '');
    const afCompEl = document.getElementById('afCompact');
    const afOrigEl = document.getElementById('afOriginal');
    if (afCompEl) afCompEl.className = 'pill' + (uiPref.assetFit !== 'original' ? ' active' : '');
    if (afOrigEl) afOrigEl.className = 'pill' + (uiPref.assetFit === 'original' ? ' active' : '');
    document.documentElement.style.setProperty('--rs-fit-scale', String(uiPref.assetFitScale));
    const afScaleRow = document.getElementById('afScaleRow');
    if (afScaleRow) afScaleRow.style.display = uiPref.assetFit === 'original' ? 'none' : 'flex';
    const afScaleVal = document.getElementById('afScaleVal');
    if (afScaleVal) afScaleVal.textContent = Math.round(uiPref.assetFitScale * 100) + '%';
    const rhb = document.getElementById('richHtmlBtn');
    if (rhb) {
      rhb.textContent = '✨ 봇 정규식 UI: ' + (uiPref.richHtml ? '켜짐' : '꺼짐');
      rhb.className = 'pill' + (uiPref.richHtml ? ' active' : '');
    }
    const atb = document.getElementById('alwaysTrBtn');
    if (atb) {
      atb.textContent = '🌐 항상 번역 보기: ' + (uiPref.alwaysTranslated ? '켜짐' : '꺼짐');
      atb.className = 'pill' + (uiPref.alwaysTranslated ? ' active' : '');
    }
    const zmb = document.getElementById('zenModeBtn');
    if (zmb) {
      zmb.className = 'pill icon-pill' + (uiPref.zenMode ? ' active' : '');
      zmb.setAttribute('aria-pressed', uiPref.zenMode ? 'true' : 'false');
    }
    localStorage.setItem('rs_theme', uiPref.theme);
    localStorage.setItem('rs_font', uiPref.font);
    localStorage.setItem('rs_fsize', String(uiPref.fsize));
    localStorage.setItem('rs_lh', String(uiPref.lh));
    localStorage.setItem('rs_asset_mode', uiPref.assetMode);
    localStorage.setItem('rs_asset_fit', uiPref.assetFit);
    localStorage.setItem('rs_asset_fit_scale', String(uiPref.assetFitScale));
    localStorage.setItem('rs_rich_html', uiPref.richHtml ? '1' : '0');
    localStorage.setItem('rs_always_tr', uiPref.alwaysTranslated ? '1' : '0');
    localStorage.setItem('rs_zen_mode', uiPref.zenMode ? '1' : '0');
    localStorage.setItem('rs_floating_on_chat', uiPref.floatingOnChat ? '1' : '0');
    localStorage.setItem('rs_floating_place', String(uiPref.floatingPlace || 'chat-end'));
    localStorage.setItem('rs_floating_align', String(uiPref.floatingAlign || 'right'));
    localStorage.setItem('rs_floating_ox', String(Number(uiPref.floatingOffsetX) || 0));
    localStorage.setItem('rs_floating_oy', String(Number(uiPref.floatingOffsetY) || 0));
    try { localStorage.setItem('rs_plugin_modal_rules', JSON.stringify(uiPref.pluginModalRules || {})); } catch (_) {}
    if (typeof renderRsMiniBar === 'function') renderRsMiniBar();
    if (typeof renderChatFloatingControls === 'function') renderChatFloatingControls(true);
  }
  function setZenMode(nextZen) {
    uiPref.zenMode = Boolean(nextZen);
    if (typeof setReadBar === 'function') setReadBar(false);
    if (uiPref.zenMode) {
      rsMiniBarMinimized = false;
      try { localStorage.setItem('rs_minibar_min', '0'); } catch (_) {}
      applyUiPrefs();
      if (typeof scheduleRsMiniBarAutoMin === 'function') scheduleRsMiniBarAutoMin();
      toast('집중 모드 켜짐 (플로팅 미니바로 제어·해제)');
    } else {
      if (typeof clearRsMiniBarTimer === 'function') clearRsMiniBarTimer();
      applyUiPrefs();
      toast('집중 모드 꺼짐');
    }
    if (isBookMode() && typeof layoutBookSpreads === 'function') {
      requestAnimationFrame(() => layoutBookSpreads(false));
    }
  }
  const zenModeBtn = document.getElementById('zenModeBtn');
  if (zenModeBtn) {
    zenModeBtn.onclick = () => setZenMode(!uiPref.zenMode);
  }
  document.getElementById('richHtmlBtn').onclick = () => {
    uiPref.richHtml = !uiPref.richHtml;
    lastChatRenderSig = '';
    lastBotOverlaySig = '';
    applyUiPrefs();
    if (lastState) applyState(lastState);
    else renderChat();
    toast('봇 정규식 UI: ' + (uiPref.richHtml ? '켜짐' : '꺼짐'));
  };
  document.getElementById('alwaysTrBtn').onclick = () => {
    uiPref.alwaysTranslated = !uiPref.alwaysTranslated;
    // Per-message flips are relative to the global mode, so reset them when the mode changes.
    shownTranslations.clear();
    trStateVer += 1;
    applyUiPrefs();
    renderChat();
    toast('항상 번역 보기: ' + (uiPref.alwaysTranslated ? '켜짐 (번역문이 있으면 바로 표시)' : '꺼짐'));
  };
  window.toggleImgReveal = (el) => { if (el) el.classList.toggle('revealed'); };
  window.setAssetMode = (mode) => {
    uiPref.assetMode = mode;
    applyUiPrefs();
    if (lastState) applyState(lastState);
    const chatBox = document.getElementById('tab-chat');
    if (chatBox) {
      if (mode === 'blur') {
        chatBox.querySelectorAll('.revealed').forEach((el) => el.classList.remove('revealed'));
      }
      if (typeof markComputedBotBgImages === 'function') markComputedBotBgImages(chatBox);
    }
    if (typeof isPluginFloatingModalOpen === 'function' && isPluginFloatingModalOpen()) renderPluginFloatingModal(true);
    const scm = document.getElementById('sceneCtrlModal');
    if (scm && scm.style.display === 'flex' && typeof openSceneCtrlModal === 'function') {
      openSceneCtrlModal();
    }
    const labels = { show: '에셋 표시', blur: '에셋 가리기 (터치 시 확인)', hide: '에셋 완전 감추기 (스텔스)' };
    toast(labels[mode] || mode);
  };
  window.setAssetFit = (fit) => {
    uiPref.assetFit = fit === 'original' ? 'original' : 'compact';
    applyUiPrefs();
    const chatBox = document.getElementById('tab-chat');
    if (chatBox && typeof applyCompactBotAssetFit === 'function') applyCompactBotAssetFit(chatBox);
    if (isBookMode() && typeof layoutBookSpreads === 'function') {
      requestAnimationFrame(() => layoutBookSpreads(false));
    }
    toast(uiPref.assetFit === 'compact' ? '에셋 표시: 전체 축소 (크롭 해제)' : '에셋 표시: 봇 원본 비율');
  };
  window.setAssetFitScale = (scale) => {
    const n = Number(scale);
    const next = Math.round(Math.min(2, Math.max(0.5, Number.isFinite(n) ? n : 1)) * 10) / 10;
    if (next === uiPref.assetFitScale) return;
    uiPref.assetFitScale = next;
    applyUiPrefs();
    if (isBookMode() && typeof layoutBookSpreads === 'function') {
      requestAnimationFrame(() => layoutBookSpreads(false));
    }
  };
  document.getElementById('afScaleDec').onclick = () => window.setAssetFitScale(uiPref.assetFitScale - 0.1);
  document.getElementById('afScaleInc').onclick = () => window.setAssetFitScale(uiPref.assetFitScale + 0.1);
  document.getElementById('afScaleReset').onclick = () => window.setAssetFitScale(1);
  document.getElementById('assetCycleBtn').onclick = () => {
    const order = ['show', 'blur', 'hide'];
    const next = order[(order.indexOf(uiPref.assetMode) + 1) % order.length];
    window.setAssetMode(next);
  };

  function setReadBar(open) {
    const bar = document.getElementById('readBar');
    bar.classList.toggle('open', open);
    const btn = document.getElementById('readBarToggle');
    btn.setAttribute('aria-expanded', open ? 'true' : 'false');
    btn.classList.toggle('active', open);
  }
  document.getElementById('readBarToggle').onclick = (e) => {
    e.stopPropagation();
    setReadBar(!document.getElementById('readBar').classList.contains('open'));
  };
  document.addEventListener('click', (e) => {
    const bar = document.getElementById('readBar');
    if (bar.classList.contains('open') && !bar.contains(e.target)) setReadBar(false);
    const jBar = document.getElementById('bookJumpBar');
    const jBtn = document.getElementById('bookPageJumpBtn');
    if (jBar && jBar.style.display !== 'none' && !jBar.contains(e.target) && (!jBtn || !jBtn.contains(e.target))) {
      jBar.style.display = 'none';
    }
    const tgBody = document.getElementById('customToggleBody');
    if (openToggleGroups.size > 0 && tgBody && !tgBody.contains(e.target)) {
      openToggleGroups.clear();
      tgBody.querySelectorAll('.tg-acc.open').forEach((acc) => {
        acc.classList.remove('open');
        const arrow = acc.querySelector('.tg-acc-head span:last-child');
        if (arrow) arrow.textContent = '▸';
      });
      lastToggleRenderSig = '';
    }
    if (botMenuExpanded) {
      const fab = document.getElementById('botMenuFab');
      const ov = document.getElementById('bookBotOverlay');
      const insideFab = fab && fab.contains(e.target);
      const insideOv = ov && ov.contains(e.target);
      const hasOpenPanel = ov && (
        ov.querySelector('input[type="checkbox"]:checked') ||
        Array.from(ov.querySelectorAll('input[type="radio"]:checked')).some((r) => !r.defaultChecked)
      );
      if (!insideFab && !insideOv && !hasOpenPanel) {
        botMenuExpanded = false;
        syncBotMenuVisibility();
      }
    }
  });
  document.addEventListener('keydown', (e) => {
    if (e.key === 'Escape') {
      setReadBar(false);
      closeBookImgPreview(true);
      if (typeof closeReqLogModal === 'function') closeReqLogModal();
      if (typeof closeThumbPickerModal === 'function') closeThumbPickerModal();
      const jBar = document.getElementById('bookJumpBar');
      if (jBar) jBar.style.display = 'none';
    }
  });
  document.querySelectorAll('.theme-chip').forEach((chip) => {
    chip.onclick = () => setTheme(chip.getAttribute('data-theme-key'));
  });
  function setTheme(key) {
    uiPref.theme = key;
    if (uiPref.theme.startsWith('epub')) uiPref.font = 'serif';
    else if (uiPref.theme.startsWith('ai-')) uiPref.font = 'system';
    bookAnchorMode = 'last-user';
    bookSpreadIdx = -1;
    bookDesiredSpreadIdx = -1;
    pendingReplyTarget = null;
    lastChatRenderSig = '';
    applyUiPrefs();
    if (lastState) applyState(lastState);
    else renderChat();
  }
  document.getElementById('fontSel').onchange = (e) => { uiPref.font = e.target.value; applyUiPrefs(); if (isBookMode()) requestAnimationFrame(() => layoutBookSpreads(false)); };
  document.getElementById('fsDec').onclick = () => { uiPref.fsize = Math.max(12, uiPref.fsize - 0.5); applyUiPrefs(); if (isBookMode()) requestAnimationFrame(() => layoutBookSpreads(false)); };
  document.getElementById('fsInc').onclick = () => { uiPref.fsize = Math.min(24, uiPref.fsize + 0.5); applyUiPrefs(); if (isBookMode()) requestAnimationFrame(() => layoutBookSpreads(false)); };
  document.getElementById('lhBtn').onclick = () => {
    const steps = [1.55, 1.75, 1.95, 2.1];
    const idx = steps.findIndex((v) => Math.abs(v - uiPref.lh) < 0.05);
    uiPref.lh = steps[(idx + 1) % steps.length];
    applyUiPrefs();
    if (isBookMode()) requestAnimationFrame(() => layoutBookSpreads(false));
  };

  window.addEventListener('resize', () => {
    if (!isBookMode()) return;
    if (bookResizeTimer) clearTimeout(bookResizeTimer);
    bookResizeTimer = setTimeout(() => layoutBookSpreads(false), 100);
  });
  document.addEventListener('keydown', (e) => {
    if (currentTab !== 'chat' || !isBookMode()) return;
    const tag = document.activeElement && document.activeElement.tagName;
    if (tag === 'INPUT' || tag === 'TEXTAREA' || tag === 'SELECT') return;
    if (e.key === 'ArrowRight') flipBook(1);
    else if (e.key === 'ArrowLeft') flipBook(-1);
  });
  applyUiPrefs();

  function toast(msg) {
    const el = document.getElementById('toast');
    el.textContent = msg;
    el.classList.add('show');
    clearTimeout(window._tt);
    window._tt = setTimeout(() => { el.classList.remove('show'); }, 2400);
  }

  function hashStr(s) {
    let h = 2166136261;
    for (let i = 0; i < s.length; i++) {
      h ^= s.charCodeAt(i);
      h = Math.imul(h, 16777619);
    }
    return (h >>> 0).toString(36);
  }

