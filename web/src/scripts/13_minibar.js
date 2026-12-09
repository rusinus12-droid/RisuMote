// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
  // ===== RisuMote Floating Mini-Bar (matches risumote.js PC top mini-bar) =====

  function clearRsMiniBarTimer() {
    if (rsMiniBarAutoTimer) { clearTimeout(rsMiniBarAutoTimer); rsMiniBarAutoTimer = null; }
  }
  function scheduleRsMiniBarAutoMin() {
    clearRsMiniBarTimer();
    if (!uiPref.zenMode || rsMiniBarMinimized) return;
    rsMiniBarAutoTimer = setTimeout(() => {
      if (!rsMiniBarDrag && !rsMiniBarMinimized) {
        rsMiniBarMinimized = true;
        try { localStorage.setItem('rs_minibar_min', '1'); } catch (_) {}
        renderRsMiniBar(true);
      }
    }, 5000);
  }
  function applyRsMiniBarPos(el) {
    if (!el) return;
    try {
      const saved = JSON.parse(localStorage.getItem('rs_minibar_pos') || 'null');
      if (saved && typeof saved.x === 'number' && typeof saved.y === 'number') {
        const vw = window.innerWidth || 390;
        const vh = window.innerHeight || 844;
        const barW = Math.min(vw - 16, Math.max(48, el.offsetWidth || 48));
        const barH = Math.min(vh - 16, Math.max(32, el.offsetHeight || 36));
        el.style.left = Math.max(8, Math.min(vw - barW - 8, saved.x)) + 'px';
        el.style.top = Math.max(8, Math.min(vh - barH - 8, saved.y)) + 'px';
        el.style.transform = 'none';
        return;
      }
    } catch (_) {}
    el.style.left = '50%';
    el.style.top = 'calc(14px + env(safe-area-inset-top))';
    el.style.transform = 'translateX(-50%)';
  }
  function renderRsMiniBar(force = false) {
    const el = document.getElementById('rsMiniBar');
    if (!el) return;
    if (!uiPref.zenMode) {
      if (!force && lastRsMiniBarSig === 'off') return;
      clearRsMiniBarTimer();
      el.style.display = 'none';
      lastRsMiniBarSig = 'off';
      return;
    }
    const themeBrands = {
      'ai-gemini': '✦ Gemini',
      'ai-claude': '✻ Claude',
      'ai-chatgpt': '◉ ChatGPT',
      'midnight-glass': '✧ Glass',
      'epub-1p-day': '📖 1쪽',
      'epub-1p-night': '🌙 1쪽',
      'epub-2p-day': '📖 2쪽',
      'epub-2p-night': '🌙 2쪽',
      'sakura-pastel': '🌸 사쿠라',
      'forest-moss': '🌿 모스',
    };
    const brand = themeBrands[uiPref.theme] || '✦ RisuMote';
    const shortIc = brand.split(' ')[0] || '✦';
    const rwCount = (latestPluginFloatingUi && Array.isArray(latestPluginFloatingUi.rootWidgets)) ? latestPluginFloatingUi.rootWidgets.length : 0;
    const sig = JSON.stringify([rsMiniBarMinimized, uiPref.theme, uiPref.assetMode, uiPref.zenMode, rwCount]);
    if (!force && sig === lastRsMiniBarSig) {
      return;
    }
    el.style.display = 'inline-flex';
    lastRsMiniBarSig = sig;
    if (rsMiniBarMinimized) {
      el.className = 'minimized';
      const stealthDot = uiPref.assetMode !== 'show' ? ' 🙈' : '';
      el.innerHTML = '<span style="pointer-events:none;">' + esc(shortIc + stealthDot) + '</span>';
      el.title = '리수모트 미니바 펼치기 (드래그 이동 가능)';
    } else {
      el.className = 'expanded';
      el.removeAttribute('title');
      const eyeLabel = uiPref.assetMode === 'hide' ? '🙈 스텔스' : (uiPref.assetMode === 'blur' ? '🌫️ 블러' : '👁️ 표시');
      const zenLabel = uiPref.zenMode ? '🧘 집중 ON' : '🧘 집중';
      const fltLabel = rwCount > 0 ? ('🎛️ 플로팅 (' + rwCount + ')') : '🎛️ 플로팅';
      el.innerHTML =
        '<span class="rs-mb-handle" data-rsmb-drag="1">⠿ ' + esc(brand) + '</span>' +
        '<button type="button" class="rs-mb-pill" data-rsmb-act="bottom" title="맨 아래로 이동">⬇</button>' +
        '<button type="button" class="rs-mb-pill' + (uiPref.assetMode !== 'show' ? ' active' : '') + '" data-rsmb-act="eye">' + eyeLabel + '</button>' +
        '<button type="button" class="rs-mb-pill' + (uiPref.zenMode ? ' active' : '') + '" data-rsmb-act="zen">' + zenLabel + '</button>' +
        '<button type="button" class="rs-mb-pill" data-rsmb-act="floating">' + fltLabel + '</button>' +
        '<button type="button" class="rs-mb-pill" data-rsmb-act="theme">🎨 테마</button>' +
        '<button type="button" class="rs-mb-pill" data-rsmb-act="min" title="미니바 접기">—</button>';
    }
    applyRsMiniBarPos(el);
  }
  (function bindRsMiniBarEvents() {
    const el = document.getElementById('rsMiniBar');
    if (!el) return;
    let suppressTapUntil = 0;
    el.addEventListener('scroll', () => {
      if (!rsMiniBarMinimized && !rsMiniBarDrag) scheduleRsMiniBarAutoMin();
    }, { passive: true });
    el.addEventListener('touchmove', () => {
      if (!rsMiniBarMinimized && !rsMiniBarDrag) scheduleRsMiniBarAutoMin();
    }, { passive: true });
    el.addEventListener('pointerdown', (e) => {
      if (!rsMiniBarMinimized && !e.target.closest('[data-rsmb-drag]')) return;
      const r = el.getBoundingClientRect();
      rsMiniBarDrag = { pid: e.pointerId, startX: e.clientX, startY: e.clientY, origLeft: r.left, origTop: r.top, moved: false };
    });
    window.addEventListener('pointermove', (e) => {
      if (!rsMiniBarDrag || e.pointerId !== rsMiniBarDrag.pid) return;
      const dx = e.clientX - rsMiniBarDrag.startX;
      const dy = e.clientY - rsMiniBarDrag.startY;
      if (!rsMiniBarDrag.moved && Math.hypot(dx, dy) < 6) return;
      rsMiniBarDrag.moved = true;
      clearRsMiniBarTimer();
      const vw = window.innerWidth || 390;
      const vh = window.innerHeight || 844;
      el.style.left = Math.max(8, Math.min(vw - el.offsetWidth - 8, rsMiniBarDrag.origLeft + dx)) + 'px';
      el.style.top = Math.max(8, Math.min(vh - el.offsetHeight - 8, rsMiniBarDrag.origTop + dy)) + 'px';
      el.style.transform = 'none';
    }, { passive: true });
    const endDrag = (e) => {
      if (!rsMiniBarDrag || e.pointerId !== rsMiniBarDrag.pid) return;
      if (rsMiniBarDrag.moved) {
        suppressTapUntil = Date.now() + 180;
        const r = el.getBoundingClientRect();
        try { localStorage.setItem('rs_minibar_pos', JSON.stringify({ x: Math.round(r.left), y: Math.round(r.top) })); } catch (_) {}
        if (!rsMiniBarMinimized) scheduleRsMiniBarAutoMin();
      }
      rsMiniBarDrag = null;
    };
    window.addEventListener('pointerup', endDrag, { passive: true });
    window.addEventListener('pointercancel', endDrag, { passive: true });
    el.addEventListener('click', (e) => {
      if (Date.now() < suppressTapUntil) { e.preventDefault(); e.stopPropagation(); return; }
      if (rsMiniBarMinimized) {
        e.stopPropagation();
        rsMiniBarMinimized = false;
        try { localStorage.setItem('rs_minibar_min', '0'); } catch (_) {}
        renderRsMiniBar(true);
        scheduleRsMiniBarAutoMin();
        return;
      }
      const btn = e.target.closest('[data-rsmb-act]');
      if (!btn) return;
      e.stopPropagation();
      const act = btn.getAttribute('data-rsmb-act');
      if (act === 'min') {
        clearRsMiniBarTimer();
        rsMiniBarMinimized = true;
        try { localStorage.setItem('rs_minibar_min', '1'); } catch (_) {}
        renderRsMiniBar(true);
        return;
      }
      scheduleRsMiniBarAutoMin();
      if (act === 'bottom') {
        const activePanel = document.getElementById('tab-' + currentTab) || document.getElementById('tab-chat');
        if (currentTab === 'chat' && isBookMode() && typeof goToBookSpread === 'function') {
          goToBookSpread(Math.max(0, bookTotalSpreads - 1), false);
        } else if (activePanel) {
          activePanel.scrollTo({ top: activePanel.scrollHeight, behavior: 'smooth' });
        }
      } else if (act === 'eye') {
        const order = ['show', 'blur', 'hide'];
        const next = order[(order.indexOf(uiPref.assetMode) + 1) % order.length];
        window.setAssetMode(next);
      } else if (act === 'zen') {
        setZenMode(!uiPref.zenMode);
      } else if (act === 'floating') {
        openPluginFloatingModal();
      } else if (act === 'theme') {
        const rb = document.getElementById('readBar');
        setReadBar(!(rb && rb.classList.contains('open')));
      }
    });
  })();

  let activeActionOverlayPlugin = '';

  function isPluginFloatingModalOpen() {
    const modal = document.getElementById('pluginFloatingModal');
    return Boolean(modal && modal.style.display === 'flex');
  }

  function closePluginFloatingModal() {
    activeActionOverlayPlugin = '';
    const modal = document.getElementById('pluginFloatingModal');
    if (modal) {
      modal.classList.remove('is-action-overlay');
      modal.style.display = 'none';
      modal.innerHTML = '';
      lastFloatingModalSig = '';
    }
  }

  function openPluginActionOverlayModal(overlay) {
    const modal = document.getElementById('pluginFloatingModal');
    if (!modal || !overlay || !overlay.html) return;
    activeActionOverlayPlugin = String(overlay.pluginName || '');
    const snap = (lastState && lastState.snapshot) || {};
    const safeAttrName = activeActionOverlayPlugin.replace(/[^a-zA-Z0-9_-]/g, '');
    const scopeSel = '.rs-pfm-stage[data-rs-rw-plugin="' + safeAttrName + '"]';
    const styleHtml = (Array.isArray(overlay.styles) ? overlay.styles : [])
      .map((s) => scopeBotCss(sanitizeBotCss(s), scopeSel, { pluginWidget: true }).trim())
      .filter(Boolean)
      .map((scoped) => '<style>' + scoped + '</style>')
      .join('');
    const bodyHtml = sanitizePluginWidgetHtml(overlay.html || '', scopeSel, snap.assetMap || {});
    modal.classList.add('is-action-overlay');
    const modalKeyAttr = String(overlay.modalKey || '__default__');
    modal.innerHTML =
      '<div class="plg-float-dialog">' +
        '<div class="plg-float-head">' +
          '<div style="font-size:15px; font-weight:800;">🖼️ ' + esc(overlay.modalLabel || overlay.displayName || activeActionOverlayPlugin || '플러그인 GUI') + '</div>' +
          '<div style="display:flex; align-items:center; gap:6px;">' +
            '<button type="button" class="pill" data-pfm-suppress-modal="1" data-plugin="' + esc(activeActionOverlayPlugin) + '" data-modal-key="' + esc(modalKeyAttr) + '" title="이 모달이 전체 화면 팝업으로 열리지 않게 끕니다">🚫 이 모달 팝업 끄기</button>' +
            '<button type="button" class="pill" data-pfm-close="1">✕ 닫기</button>' +
          '</div>' +
        '</div>' +
        '<div class="plg-float-body">' +
          '<div class="rs-pfm-stage" data-rs-rw-plugin="' + esc(safeAttrName) + '" data-rs-plugin-raw="' + esc(activeActionOverlayPlugin) + '">' +
            styleHtml + bodyHtml +
          '</div>' +
        '</div>' +
      '</div>';
    modal.style.display = 'flex';
  }

  function buildPluginRootStageHtml(w, snap) {
    const safeAttrName = w.pluginName.replace(/[^a-zA-Z0-9_-]/g, '');
    const scopeSel = '.rs-pfm-stage[data-rs-rw-plugin="' + safeAttrName + '"]';
    const styleHtml = (w.styles || [])
      .map((s) => scopeBotCss(sanitizeBotCss(s), scopeSel, { pluginWidget: true }).trim())
      .filter(Boolean)
      .map((scoped) => '<style>' + scoped + '</style>')
      .join('');
    const bodyHtml = sanitizePluginWidgetHtml(w.html || '', scopeSel, snap.assetMap || {});
    return '<div class="rs-pfm-stage" data-rs-rw-plugin="' + esc(safeAttrName) + '" data-rs-plugin-raw="' + esc(w.pluginName) + '">' +
      styleHtml + bodyHtml +
    '</div>';
  }

  function renderFloatingControlOptionsHtml() {
    const place = uiPref.floatingPlace || 'chat-end';
    const align = uiPref.floatingAlign || 'right';
    const ox = Math.max(-240, Math.min(240, Number(uiPref.floatingOffsetX) || 0));
    const oy = Math.max(-240, Math.min(240, Number(uiPref.floatingOffsetY) || 0));
    const placeBtn = (key, label) => '<button type="button" class="pill' + (place === key ? ' active' : '') + '" data-pfm-opt-place="' + key + '">' + label + '</button>';
    const alignBtn = (key, label) => '<button type="button" class="pill' + (align === key ? ' active' : '') + '" data-pfm-opt-align="' + key + '">' + label + '</button>';
    return '<div class="rs-pfm-opt-box">' +
      '<div class="rs-pfm-opt-row">' +
        '<span class="rs-pfm-opt-label">채팅 화면 노출</span>' +
        '<div class="rs-pfm-opt-grp">' +
          '<button type="button" class="pill' + (uiPref.floatingOnChat ? ' active' : '') + '" data-pfm-opt-show="1">화면에 노출: ' + (uiPref.floatingOnChat ? '켜짐' : '꺼짐') + '</button>' +
          '<button type="button" class="pill" data-pfm-opt-reset="1">위치 초기화</button>' +
        '</div>' +
      '</div>' +
      '<div class="rs-pfm-opt-row">' +
        '<span class="rs-pfm-opt-label">표시 위치</span>' +
        '<div class="rs-pfm-opt-grp">' +
          placeBtn('chat-end', '채팅 마지막') +
          placeBtn('bottom-left', '좌하단') +
          placeBtn('bottom-right', '우하단') +
          placeBtn('top-left', '좌상단') +
          placeBtn('top-right', '우상단') +
        '</div>' +
      '</div>' +
      (place === 'chat-end'
        ? '<div class="rs-pfm-opt-row">' +
            '<span class="rs-pfm-opt-label">가로 정렬</span>' +
            '<div class="rs-pfm-opt-grp">' +
              alignBtn('left', '왼쪽') +
              alignBtn('center', '가운데') +
              alignBtn('right', '오른쪽') +
            '</div>' +
          '</div>'
        : '') +
      '<div class="rs-pfm-opt-row">' +
        '<span class="rs-pfm-opt-label">위치 미세 조정 (충돌 회피)</span>' +
        '<div class="rs-pfm-opt-grp">' +
          '<button type="button" class="pill" data-pfm-opt-nudge="x:-12" title="왼쪽으로 12px">◀</button>' +
          '<span class="rs-pfm-opt-val">X: ' + ox + 'px</span>' +
          '<button type="button" class="pill" data-pfm-opt-nudge="x:12" title="오른쪽으로 12px">▶</button>' +
          '<button type="button" class="pill" data-pfm-opt-nudge="y:-12" title="위로 12px">▲</button>' +
          '<span class="rs-pfm-opt-val">Y: ' + oy + 'px</span>' +
          '<button type="button" class="pill" data-pfm-opt-nudge="y:12" title="아래로 12px">▼</button>' +
        '</div>' +
      '</div>' +
    '</div>';
  }

  function primeChatFloatingWidgetsIfNeeded() {
    const widgets = (latestPluginFloatingUi && Array.isArray(latestPluginFloatingUi.rootWidgets)) ? latestPluginFloatingUi.rootWidgets : [];
    if (widgets.length > 0) {
      chatFloatingPrimeAttempts = 0;
      chatFloatingPrimeRetryAt = 0;
      chatFloatingPrimeKey = '';
      if (chatFloatingPrimeTimer) {
        clearTimeout(chatFloatingPrimeTimer);
        chatFloatingPrimeTimer = null;
      }
      return;
    }
    const snap = (lastState && lastState.snapshot) || {};
    if (!uiPref.floatingOnChat || currentTab !== 'chat' || typeof snap.charIndex !== 'number' || snap.charIndex < 0) return;
    const btns = (latestPluginFloatingUi && Array.isArray(latestPluginFloatingUi.buttons)) ? latestPluginFloatingUi.buttons : [];
    if (!btns.length || chatFloatingPriming) return;
    const key = snap.charIndex + ':' + snap.chatIndex + ':' + btns.length;
    if (chatFloatingPrimeKey !== key) {
      chatFloatingPrimeKey = key;
      chatFloatingPrimeAttempts = 0;
      chatFloatingPrimeRetryAt = 0;
      if (chatFloatingPrimeTimer) {
        clearTimeout(chatFloatingPrimeTimer);
        chatFloatingPrimeTimer = null;
      }
    }
    if (chatFloatingPrimeAttempts >= 4) return;
    const now = Date.now();
    if (now < chatFloatingPrimeRetryAt) {
      if (!chatFloatingPrimeTimer) {
        chatFloatingPrimeTimer = setTimeout(() => {
          chatFloatingPrimeTimer = null;
          renderChatFloatingControls(false);
        }, Math.max(100, chatFloatingPrimeRetryAt - now));
      }
      return;
    }
    chatFloatingPrimeAttempts += 1;
    chatFloatingPriming = true;
    const scheduleRetry = () => {
      if (chatFloatingPrimeAttempts >= 4) return;
      const delays = [1500, 3000, 6000, 6000];
      const delay = delays[Math.min(chatFloatingPrimeAttempts - 1, delays.length - 1)];
      chatFloatingPrimeRetryAt = Date.now() + delay;
      if (chatFloatingPrimeTimer) clearTimeout(chatFloatingPrimeTimer);
      chatFloatingPrimeTimer = setTimeout(() => {
        chatFloatingPrimeTimer = null;
        renderChatFloatingControls(false);
      }, delay);
    };
    void api('/api/plugins/floating-open', {
      method: 'POST',
      body: JSON.stringify({
        charIndex: snap.charIndex,
        chatIndex: Number.isFinite(Number(snap.chatIndex)) ? Number(snap.chatIndex) : 0,
        autoExpand: false,
      }),
    }).then((res) => {
      const gotWidgets = res && res.pluginFloatingUi && Array.isArray(res.pluginFloatingUi.rootWidgets)
        ? res.pluginFloatingUi.rootWidgets.length
        : 0;
      if (res && res.pluginFloatingUi) {
        latestPluginFloatingUi = mergeNextPluginFloatingUi(res.pluginFloatingUi);
        renderRsMiniBar(false);
        renderChatFloatingControls(true);
      }
      if (gotWidgets > 0) {
        chatFloatingPrimeAttempts = 0;
        chatFloatingPrimeRetryAt = 0;
      } else {
        scheduleRetry();
      }
    }).catch(() => {
      scheduleRetry();
    }).finally(() => {
      chatFloatingPriming = false;
    });
  }

  function resolveChatEndFloatHost() {
    if (isBookMode()) {
      return { hostEl: document.getElementById('bookColumns'), inBubble: false, inFooterRow: false };
    }
    const tabChat = document.getElementById('tab-chat');
    if (!tabChat) return { hostEl: null, inBubble: false, inFooterRow: false };
    const charBubbles = tabChat.querySelectorAll('.msg-wrap.char > .msg-bubble');
    const allBubbles = charBubbles.length ? charBubbles : tabChat.querySelectorAll('.msg-wrap > .msg-bubble');
    const targetBubble = allBubbles.length ? allBubbles[allBubbles.length - 1] : null;
    if (!targetBubble) {
      return { hostEl: tabChat, inBubble: false, inFooterRow: false };
    }
    let footerRow = null;
    const kids = targetBubble.children || [];
    for (let i = 0; i < kids.length; i += 1) {
      const child = kids[i];
      if (child && child.classList && child.classList.contains('rs-bubble-footer-row')) {
        footerRow = child;
        break;
      }
    }
    if (footerRow) {
      return { hostEl: footerRow, inBubble: true, inFooterRow: true };
    }
    return { hostEl: targetBubble, inBubble: true, inFooterRow: false };
  }

  function isViewportFixedRootWidget(w) {
    const html = String((w && w.html) || '');
    if (!html) return false;
    if (/x-libra-book-dock|id\s*=\s*["']libra-book-dock-(?:root|menu)["']/i.test(html)) {
      return true;
    }
    if (/x-am-root-host|data-am-count-region|data-am-toast-region|x-risu-am-generation-count|x-risu-am-runtime-toast-stack/i.test(html)) {
      return false;
    }
    return /position\s*:\s*fixed/i.test(html);
  }

  function alignAnchoredPluginPopovers(layer) {
    if (!layer || layer.style.display === 'none') return;
    const bar = layer.querySelector('[x-libra-book-dock="root"], #libra-book-dock-root');
    const menu = layer.querySelector('[x-libra-book-dock="menu"], #libra-book-dock-menu');
    if (!bar || !menu) return;
    const barRect = bar.getBoundingClientRect();
    if (!barRect || (barRect.width <= 0 && barRect.height <= 0)) return;
    const vw = window.innerWidth || document.documentElement.clientWidth || 1280;
    const vh = window.innerHeight || document.documentElement.clientHeight || 800;
    const gap = 6;
    const pad = 8;
    const edge = menu.getAttribute('x-lbd-edge') || bar.getAttribute('x-lbd-edge') || 'right';

    let left = pad;
    let top = pad;
    let menuW = Math.min(340, Math.max(200, vw - pad * 2));
    let maxHeight = Math.max(180, vh - pad * 2);

    if (edge === 'top') {
      top = Math.min(vh - pad - 120, Math.round(barRect.bottom + gap));
      maxHeight = Math.max(160, Math.round(vh - top - pad));
      menuW = Math.min(340, Math.max(200, vw - pad * 2));
      left = Math.max(pad, Math.min(vw - pad - menuW, Math.round(barRect.left + (barRect.width - menuW) / 2)));
    } else if (edge === 'left') {
      left = Math.round(barRect.right + gap);
      const maxW = Math.max(200, vw - left - pad);
      menuW = Math.min(340, maxW);
      if (left + menuW > vw - pad) left = Math.max(pad, vw - pad - menuW);
      menu.style.width = menuW + 'px';
      menu.style.maxHeight = maxHeight + 'px';
      const mRect = menu.getBoundingClientRect();
      const menuH = Math.min(mRect.height > 0 ? mRect.height : maxHeight, maxHeight);
      top = Math.max(pad, Math.min(vh - pad - menuH, Math.round(barRect.top + (barRect.height - menuH) / 2)));
    } else {
      const rightLimit = Math.round(barRect.left - gap);
      const maxW = Math.max(200, rightLimit - pad);
      menuW = Math.min(340, maxW);
      left = Math.max(pad, rightLimit - menuW);
      menu.style.width = menuW + 'px';
      menu.style.maxHeight = maxHeight + 'px';
      const mRect = menu.getBoundingClientRect();
      const menuH = Math.min(mRect.height > 0 ? mRect.height : maxHeight, maxHeight);
      top = Math.max(pad, Math.min(vh - pad - menuH, Math.round(barRect.top + (barRect.height - menuH) / 2)));
    }

    menu.style.left = left + 'px';
    menu.style.top = top + 'px';
    menu.style.right = 'auto';
    menu.style.bottom = 'auto';
    menu.style.transform = 'none';
    menu.style.width = menuW + 'px';
    menu.style.maxHeight = maxHeight + 'px';
  }

  function renderChatFloatingControls(force = false) {
    const snap = (lastState && lastState.snapshot) || {};
    const canShow = Boolean(uiPref.floatingOnChat && currentTab === 'chat' && typeof snap.charIndex === 'number' && snap.charIndex >= 0);
    const widgets = (latestPluginFloatingUi && Array.isArray(latestPluginFloatingUi.rootWidgets)) ? latestPluginFloatingUi.rootWidgets : [];
    if (canShow && !widgets.length) primeChatFloatingWidgetsIfNeeded();

    const viewportWidgets = [];
    const dockWidgets = [];
    for (const w of widgets) {
      if (isViewportFixedRootWidget(w)) viewportWidgets.push(w);
      else dockWidgets.push(w);
    }

    const vpLayer = document.getElementById('pluginViewportLayer');
    if (vpLayer) {
      if (!canShow || !viewportWidgets.length) {
        if (vpLayer.style.display !== 'none' || vpLayer.innerHTML !== '') {
          vpLayer.style.display = 'none';
          vpLayer.innerHTML = '';
        }
        lastViewportFloatingSig = '';
      } else {
        const vpSig = JSON.stringify([latestPluginFloatingUi.rev || '', viewportWidgets.length, uiPref.assetMode]);
        if (force || vpSig !== lastViewportFloatingSig || vpLayer.style.display !== 'block') {
          lastViewportFloatingSig = vpSig;
          vpLayer.innerHTML = viewportWidgets.map((w) => buildPluginRootStageHtml(w, snap)).join('');
          vpLayer.style.display = 'block';
          alignAnchoredPluginPopovers(vpLayer);
          requestAnimationFrame(() => alignAnchoredPluginPopovers(vpLayer));
        }
      }
    }

    const pinnedEl = document.getElementById('chatPinnedPluginCtrl');
    const oldInline = document.getElementById('chatEndPluginCtrl');
    if (!canShow || !dockWidgets.length) {
      if (pinnedEl && (pinnedEl.style.display !== 'none' || pinnedEl.innerHTML !== '')) {
        pinnedEl.style.display = 'none';
        pinnedEl.innerHTML = '';
      }
      if (oldInline) oldInline.remove();
      lastChatFloatingSig = '';
      return;
    }

    const place = uiPref.floatingPlace || 'chat-end';
    const align = uiPref.floatingAlign || 'right';
    const ox = Math.max(-240, Math.min(240, Number(uiPref.floatingOffsetX) || 0));
    const oy = Math.max(-240, Math.min(240, Number(uiPref.floatingOffsetY) || 0));
    const tf = (ox || oy) ? ('translate(' + ox + 'px, ' + oy + 'px)') : '';

    if (place === 'chat-end') {
      if (pinnedEl && (pinnedEl.style.display !== 'none' || pinnedEl.innerHTML !== '')) {
        pinnedEl.style.display = 'none';
        pinnedEl.innerHTML = '';
      }
      const { hostEl, inBubble, inFooterRow } = resolveChatEndFloatHost();
      if (!hostEl) return;
      const sig = JSON.stringify([latestPluginFloatingUi.rev || '', dockWidgets.length, uiPref.assetMode, place, align, ox, oy, isBookMode() ? 1 : 0, inBubble ? 1 : 0, inFooterRow ? 1 : 0]);
      if (!force && sig === lastChatFloatingSig && oldInline && oldInline.parentElement === hostEl && !oldInline.nextElementSibling) {
        return;
      }
      lastChatFloatingSig = sig;
      const innerHtml = dockWidgets.map((w) => (
        '<div class="rs-chat-float-row">' + buildPluginRootStageHtml(w, snap) + '</div>'
      )).join('');
      const el = oldInline || document.createElement('div');
      el.id = 'chatEndPluginCtrl';
      el.className = 'rs-chat-end-float' + (inBubble ? ' is-in-bubble' : '') + (inFooterRow ? ' is-in-footer-row' : '') + ' align-' + align;
      el.style.transform = tf;
      el.innerHTML = innerHtml;
      if (el.parentElement !== hostEl || el.nextElementSibling) {
        hostEl.appendChild(el);
      }
      if (isBookMode() && typeof layoutBookSpreads === 'function') {
        requestAnimationFrame(() => layoutBookSpreads(false));
      }
      return;
    }

    if (oldInline) oldInline.remove();
    if (!pinnedEl) return;
    const sig = JSON.stringify([latestPluginFloatingUi.rev || '', dockWidgets.length, uiPref.assetMode, place, align, ox, oy]);
    if (!force && sig === lastChatFloatingSig && pinnedEl.style.display === 'flex') return;
    lastChatFloatingSig = sig;
    const innerHtml = dockWidgets.map((w) => (
      '<div class="rs-chat-float-row">' + buildPluginRootStageHtml(w, snap) + '</div>'
    )).join('');
    pinnedEl.className = 'rs-chat-pinned-float place-' + place;
    pinnedEl.style.transform = tf;
    pinnedEl.innerHTML = innerHtml;
    pinnedEl.style.display = 'flex';
  }

  function renderPluginFloatingModal(force = false) {
    const modal = document.getElementById('pluginFloatingModal');
    if (!modal) return;
    if (!force && !isPluginFloatingModalOpen()) return;
    if (!force && activeActionOverlayPlugin) return;
    activeActionOverlayPlugin = '';
    modal.classList.remove('is-action-overlay');
    const isHide = uiPref.assetMode === 'hide';
    const snap = (lastState && lastState.snapshot) || {};
    const uiData = latestPluginFloatingUi || { rev: '', buttons: [], rootWidgets: [] };
    const widgets = Array.isArray(uiData.rootWidgets) ? uiData.rootWidgets : [];
    const sig = JSON.stringify([
      uiData.rev || '',
      widgets.length,
      uiPref.assetMode,
      Boolean(uiPref.floatingOnChat),
      uiPref.floatingPlace || 'chat-end',
      uiPref.floatingAlign || 'right',
      Number(uiPref.floatingOffsetX) || 0,
      Number(uiPref.floatingOffsetY) || 0,
      uiPref.pluginModalRules || {},
    ]);
    if (!force && sig === lastFloatingModalSig) return;
    lastFloatingModalSig = sig;

    const renderModalRulesHtml = (pluginName, modalsArr) => {
      const fromMap = (uiData.modalsByPlugin && Array.isArray(uiData.modalsByPlugin[pluginName])) ? uiData.modalsByPlugin[pluginName] : [];
      const baseList = (Array.isArray(modalsArr) && modalsArr.length) ? modalsArr : fromMap;
      const items = [...baseList, { key: '__default__', label: '기타 팝업 기본 동작', kind: 'default', autoPopup: true }];
      const rows = items.map((it) => {
        const curRule = getPluginModalRule(pluginName, it.key);
        const autoTxt = it.autoPopup === false ? '자동: 인라인' : (it.autoPopup === null ? '자동: 모달 감지' : '자동: 팝업');
        const mkBtn = (mode, txt) => '<button type="button" class="pill' + (curRule === mode ? ' active' : '') + '" data-pfm-modal-rule="1" data-plugin="' + esc(pluginName) + '" data-modal-key="' + esc(it.key) + '" data-rule-mode="' + mode + '">' + txt + '</button>';
        return '<div class="rs-pfm-modal-rule-row">' +
          '<div class="rs-pfm-modal-rule-info">' +
            '<span class="rs-pfm-modal-rule-name">' + esc(it.label || it.key) + '</span>' +
            '<span class="rs-pfm-modal-rule-auto">' + autoTxt + '</span>' +
          '</div>' +
          '<div class="rs-pfm-modal-rule-acts">' +
            mkBtn('auto', '자동') +
            mkBtn('popup', '팝업') +
            mkBtn('inline', '팝업 끔') +
          '</div>' +
        '</div>';
      }).join('');
      return '<details class="rs-pfm-modal-rules">' +
        '<summary>모달 · 팝업 동작 규칙 (' + items.length + ')</summary>' +
        '<div class="rs-pfm-modal-rule-list">' + rows + '</div>' +
      '</details>';
    };

    const cardsHtml = widgets.map((w) => (
      '<div class="rs-pfm-card">' +
        '<div class="rs-pfm-card-head">' +
          '<b style="font-size:13.5px;">🧩 ' + esc(w.displayName || w.pluginName) + '</b>' +
        '</div>' +
        buildPluginRootStageHtml(w, snap) +
        renderModalRulesHtml(w.pluginName, w.modals) +
      '</div>'
    )).join('');

    const emptyHtml = !widgets.length
      ? '<div style="font-size:13px; color:var(--sub); padding:10px 2px; line-height:1.6;">' +
          '현재 플로팅 컨트롤 위젯을 마운트한 활성 플러그인이 없습니다.<br>' +
          '<b>[모듈/설정 → 백엔드 플러그인 어댑터]</b>에서 해당 플러그인이 활성화되어 있는지 확인해 주세요.' +
        '</div>'
      : '';

    const titleTxt = isHide ? '🎛️ 확장 플로팅 도구' : '🎛️ 플러그인 플로팅 컨트롤';
    modal.innerHTML =
      '<div class="plg-float-dialog">' +
        '<div class="plg-float-head">' +
          '<div style="font-size:15px; font-weight:800;">' + titleTxt + '</div>' +
          '<button type="button" class="pill" data-pfm-close="1">✕ 닫기</button>' +
        '</div>' +
        '<div class="plg-float-body">' +
          renderFloatingControlOptionsHtml() +
          cardsHtml +
          emptyHtml +
        '</div>' +
      '</div>';
    modal.style.display = 'flex';
  }

  async function openPluginFloatingModal() {
    const snap = (lastState && lastState.snapshot) || {};
    try {
      const res = await api('/api/plugins/floating-open', {
        method: 'POST',
        body: JSON.stringify({
          charIndex: Number.isFinite(Number(snap.charIndex)) ? Number(snap.charIndex) : -1,
          chatIndex: Number.isFinite(Number(snap.chatIndex)) ? Number(snap.chatIndex) : -1,
          autoExpand: false,
        }),
      });
      if (res && res.pluginFloatingUi) {
        latestPluginFloatingUi = mergeNextPluginFloatingUi(res.pluginFloatingUi);
        renderRsMiniBar(false);
        renderChatFloatingControls(true);
      }
    } catch (_) {}
    lastFloatingModalSig = '';
    renderPluginFloatingModal(true);
  }

