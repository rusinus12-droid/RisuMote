// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
  // ===== Draggable plugin floating widgets =====
  // Plugins such as 캐시 감시관 안쨩 drag their own floating widget: pointerdown on the widget,
  // pointermove / pointerup on the root document, then they store the new position. The
  // mirrored widget follows the pointer locally; on release the finished gesture is replayed
  // in the backend VM so the plugin moves and saves its widget exactly as in RisuAI.
  const PLUGIN_WIDGET_STAGE_SEL = '#chatEndPluginCtrl [data-rs-rw-plugin], #chatPinnedPluginCtrl [data-rs-rw-plugin], #pluginViewportLayer [data-rs-rw-plugin]';
  const pluginWidgetDrag = { active: null, suppressClickUntil: 0 };

  function findFixedPluginWidget(target, stage) {
    let el = target;
    while (el && el !== stage && el.nodeType === 1) {
      if (getComputedStyle(el).position === 'fixed') return el;
      el = el.parentElement;
    }
    return null;
  }

  document.addEventListener('pointerdown', (e) => {
    if (e.pointerType === 'mouse' && e.button !== 0) return;
    const t = e.target;
    const stage = t && t.closest ? t.closest(PLUGIN_WIDGET_STAGE_SEL) : null;
    if (!stage || t.closest('input, textarea, select, button, a, [role="button"]')) return;
    const widget = findFixedPluginWidget(t, stage);
    if (!widget) return;
    pluginWidgetDrag.active = {
      stage, widget, target: t, pointerId: e.pointerId,
      startX: e.clientX, startY: e.clientY, endX: e.clientX, endY: e.clientY, moved: false,
    };
  }, true);

  document.addEventListener('pointermove', (e) => {
    const d = pluginWidgetDrag.active;
    if (!d || e.pointerId !== d.pointerId) return;
    d.endX = e.clientX;
    d.endY = e.clientY;
    const dx = d.endX - d.startX;
    const dy = d.endY - d.startY;
    if (!d.moved && Math.abs(dx) <= 5 && Math.abs(dy) <= 5) return;
    if (!d.moved) {
      d.moved = true;
      try { d.target.setPointerCapture(e.pointerId); } catch (_) {}
    }
    d.widget.style.translate = dx + 'px ' + dy + 'px';
    e.preventDefault();
  }, { capture: true, passive: false });

  async function finishPluginWidgetDrag(e, cancelled) {
    const d = pluginWidgetDrag.active;
    if (!d || (e && e.pointerId !== d.pointerId)) return;
    pluginWidgetDrag.active = null;
    if (!d.moved) return;
    pluginWidgetDrag.suppressClickUntil = Date.now() + 600;
    if (cancelled) {
      d.widget.style.translate = '';
      return;
    }
    const pName = d.stage.getAttribute('data-rs-plugin-raw') || d.stage.getAttribute('data-rs-rw-plugin');
    const meta = collectAmElementMeta(d.target);
    try {
      const res = await api('/api/plugins/root-drag', {
        method: 'POST',
        body: JSON.stringify({
          pluginName: pName,
          selector: d.target.id ? '#' + d.target.id.replace(/[^a-zA-Z0-9_-]/g, '') : '',
          countNode: d.target.getAttribute('data-am-count-node') || '',
          actionHtml: meta.actionHtml,
          dataset: meta.dataset,
          textContent: meta.textContent,
          ariaLabel: meta.ariaLabel,
          title: meta.title,
          className: meta.className,
          siblingIndex: meta.siblingIndex,
          startX: d.startX,
          startY: d.startY,
          endX: d.endX,
          endY: d.endY,
          viewportWidth: window.innerWidth,
          viewportHeight: window.innerHeight,
        }),
      });
      if (res && res.pluginFloatingUi) {
        latestPluginFloatingUi = mergeNextPluginFloatingUi(res.pluginFloatingUi);
        renderChatFloatingControls(true);
      }
      d.widget.style.translate = '';
    } catch (err) {
      d.widget.style.translate = '';
      toast('위젯 이동 실패: ' + (err && err.message ? err.message : '오류'));
    }
  }

  document.addEventListener('pointerup', (e) => { void finishPluginWidgetDrag(e, false); }, true);
  document.addEventListener('pointercancel', (e) => { void finishPluginWidgetDrag(e, true); }, true);
  document.addEventListener('click', (e) => {
    if (Date.now() > pluginWidgetDrag.suppressClickUntil) return;
    if (e.target && e.target.closest && e.target.closest(PLUGIN_WIDGET_STAGE_SEL)) {
      e.preventDefault();
      e.stopPropagation();
    }
  }, true);

  async function sendPluginRootInteraction(target, stage, eventType = 'click') {
    const pName = stage.getAttribute('data-rs-plugin-raw') || stage.getAttribute('data-rs-rw-plugin');
    if (!pName || !target || target === stage) return;
    const snap = (lastState && lastState.snapshot) || {};
    const cIdx = Number.isFinite(Number(snap.charIndex)) ? Number(snap.charIndex) : -1;
    const chIdx = Number.isFinite(Number(snap.chatIndex)) ? Number(snap.chatIndex) : -1;
    const meta = collectAmElementMeta(target);
    const countNode = target.getAttribute('data-am-count-node') || '';
    const actionAttrNames = [
      'data-am-runtime-generation-count-action',
      'data-am-runtime-toast-action',
      'data-am-viewer-action',
      'data-am-image-action',
      'data-am-illustration-action',
      'data-am-illustration-revision-action',
      'data-am-revision-action',
      'data-am-history-action',
      'data-am-chat-history-action',
      'data-am-gallery-action',
      'data-am-action',
      'data-am-slot',
    ];
    let selector = '';
    if (target.id) selector = '#' + target.id.replace(/[^a-zA-Z0-9_-]/g, '');
    else {
      for (const aName of actionAttrNames) {
        const val = target.getAttribute(aName);
        if (val !== null && val !== '') {
          selector = '[' + aName + '="' + String(val).replace(/"/g, '\\"') + '"]';
          break;
        }
      }
    }

    const payload = {
      pluginName: pName,
      charIndex: cIdx,
      chatIndex: chIdx,
      countNode,
      selector,
      actionHtml: meta.actionHtml,
      dataset: meta.dataset,
      textContent: meta.textContent,
      ariaLabel: meta.ariaLabel,
      title: meta.title,
      className: meta.className,
      siblingIndex: meta.siblingIndex,
      eventType,
      x: 24,
      y: 24,
    };
    if (eventType !== 'click') {
      payload.value = target.value !== undefined ? target.value : '';
      if (target.type === 'checkbox' || target.type === 'radio') payload.checked = Boolean(target.checked);
    }

    const triggerKey = extractClientTriggerKey(target);
    const res = await api('/api/plugins/root-click', {
      method: 'POST',
      body: JSON.stringify(payload),
    });
    if (res && res.pluginFloatingUi) {
      latestPluginFloatingUi = mergeNextPluginFloatingUi(res.pluginFloatingUi);
      renderRsMiniBar(false);
      renderChatFloatingControls(true);
    }
    processLiveGuiHostRequests(res && res.hostRequests);
    if (res && res.snapshot && lastState) {
      if (typeof res.snapshotVersion === 'number') knownSnapshotVer = res.snapshotVersion;
      applyState({ ...lastState, snapshot: res.snapshot, snapshotVersion: res.snapshotVersion ?? lastState.snapshotVersion });
    }
    if (res && res.openPluginGui && res.openPluginGui.pluginName && eventType === 'click') {
      await openPluginContainerView(res.openPluginGui.pluginName);
      return;
    }
    if (activeActionOverlayPlugin) {
      if (res && res.activeOverlay && res.activeOverlay.html) {
        if (eventType === 'click') openPluginActionOverlayModal(res.activeOverlay);
      } else if (res && res.activeOverlay === null && eventType === 'click') {
        closePluginFloatingModal();
      }
    } else if (isPluginFloatingModalOpen() && eventType === 'click') {
      renderPluginFloatingModal(true);
      if (res && res.activeOverlay && res.activeOverlay.html && res.overlayChanged !== false && shouldOpenPluginOverlay(res.activeOverlay, triggerKey)) {
        openPluginActionOverlayModal(res.activeOverlay);
      }
    } else if (res && res.activeOverlay && res.activeOverlay.html && eventType === 'click' && shouldOpenPluginOverlay(res.activeOverlay, triggerKey)) {
      openPluginActionOverlayModal(res.activeOverlay);
    }
  }

  function bindPluginRootStageEvents(rootEl) {
    if (!rootEl) return;
    rootEl.addEventListener('submit', (e) => {
      e.preventDefault();
      e.stopPropagation();
    });
    let inputTimer = null;
    rootEl.addEventListener('input', (e) => {
      const target = e.target && e.target.closest ? e.target.closest('input, textarea, select') : null;
      const stage = target && target.closest ? target.closest('[data-rs-rw-plugin]') : null;
      if (!target || !stage) return;
      if (inputTimer) clearTimeout(inputTimer);
      inputTimer = setTimeout(() => {
        void sendPluginRootInteraction(target, stage, 'input').catch(() => {});
      }, 120);
    });
    rootEl.addEventListener('change', (e) => {
      const target = e.target && e.target.closest ? e.target.closest('input, textarea, select') : null;
      const stage = target && target.closest ? target.closest('[data-rs-rw-plugin]') : null;
      if (!target || !stage) return;
      void sendPluginRootInteraction(target, stage, 'change').catch(() => {});
    });
    rootEl.addEventListener('click', async (e) => {
      if (e.target.closest('[data-chat-float-cfg]')) {
        e.preventDefault();
        e.stopPropagation();
        openPluginFloatingModal();
        return;
      }
      const stage = e.target.closest('[data-rs-rw-plugin]');
      if (!stage) return;
      if (e.target.closest('input, textarea, select, option') && !e.target.closest('button, [role="button"], [type="submit"], [type="button"], [type="checkbox"], [type="radio"]')) {
        return;
      }
      const target = e.target.closest('button, [data-am-runtime-generation-count-action], [data-am-runtime-toast-action], [data-am-viewer-action], [data-am-image-action], [data-am-illustration-action], [data-am-illustration-revision-action], [data-am-revision-action], [data-am-history-action], [data-am-chat-history-action], [data-am-gallery-action], [data-am-action], [data-risu-action], [risu-btn], [x-risu-btn], a, [role="button"], [data-am-slot], [data-am-count-node]') || e.target;
      if (!target || target === stage) return;
      e.preventDefault();
      e.stopPropagation();
      try {
        await sendPluginRootInteraction(target, stage, 'click');
      } catch (err) {
        toast('컨트롤 실행 오류: ' + (err && err.message ? err.message : '실패'));
      }
    });
  }

  (function bindPluginFloatingModalEvents() {
    const readBarBtn = document.getElementById('openPlgFloatingBtn');
    if (readBarBtn) {
      readBarBtn.onclick = () => {
        setReadBar(false);
        openPluginFloatingModal();
      };
    }
    bindPluginRootStageEvents(document.getElementById('chatPinnedPluginCtrl'));
    bindPluginRootStageEvents(document.getElementById('pluginViewportLayer'));
    window.addEventListener('resize', () => {
      const vpLayer = document.getElementById('pluginViewportLayer');
      if (vpLayer && vpLayer.style.display !== 'none') alignAnchoredPluginPopovers(vpLayer);
    });
    document.addEventListener('keydown', (e) => {
      if (e.key !== 'Escape') return;
      if (pluginContainerState.open || pluginGuiState.open || isPluginFloatingModalOpen()) return;
      const vpLayer = document.getElementById('pluginViewportLayer');
      if (!vpLayer || vpLayer.style.display === 'none') return;
      const menuCloseBtn = vpLayer.querySelector('[x-libra-book-dock="menu"] [x-lbd-part="menu-close"]');
      const stage = menuCloseBtn && menuCloseBtn.closest ? menuCloseBtn.closest('[data-rs-rw-plugin]') : null;
      if (menuCloseBtn && stage) {
        e.preventDefault();
        void sendPluginRootInteraction(menuCloseBtn, stage, 'click').catch(() => {});
      }
    });
    const modal = document.getElementById('pluginFloatingModal');
    if (!modal) return;
    modal.addEventListener('click', (e) => {
      if (e.target === modal || e.target.closest('[data-pfm-close]')) {
        closePluginFloatingModal();
        return;
      }
      const optShow = e.target.closest('[data-pfm-opt-show]');
      if (optShow) {
        uiPref.floatingOnChat = !uiPref.floatingOnChat;
        applyUiPrefs();
        renderPluginFloatingModal(true);
        return;
      }
      const optPlace = e.target.closest('[data-pfm-opt-place]');
      if (optPlace) {
        uiPref.floatingPlace = optPlace.getAttribute('data-pfm-opt-place') || 'chat-end';
        applyUiPrefs();
        renderPluginFloatingModal(true);
        return;
      }
      const optAlign = e.target.closest('[data-pfm-opt-align]');
      if (optAlign) {
        uiPref.floatingAlign = optAlign.getAttribute('data-pfm-opt-align') || 'right';
        applyUiPrefs();
        renderPluginFloatingModal(true);
        return;
      }
      const optNudge = e.target.closest('[data-pfm-opt-nudge]');
      if (optNudge) {
        const parts = String(optNudge.getAttribute('data-pfm-opt-nudge') || '').split(':');
        const axis = parts[0];
        const delta = Number(parts[1]) || 0;
        if (axis === 'x') uiPref.floatingOffsetX = Math.max(-240, Math.min(240, (Number(uiPref.floatingOffsetX) || 0) + delta));
        if (axis === 'y') uiPref.floatingOffsetY = Math.max(-240, Math.min(240, (Number(uiPref.floatingOffsetY) || 0) + delta));
        applyUiPrefs();
        renderPluginFloatingModal(true);
        return;
      }
      const suppressBtn = e.target.closest('[data-pfm-suppress-modal]');
      if (suppressBtn) {
        const pName = suppressBtn.getAttribute('data-plugin') || '';
        const mKey = suppressBtn.getAttribute('data-modal-key') || '__default__';
        if (pName) {
          setPluginModalRule(pName, mKey, 'inline');
          closePluginFloatingModal();
          toast('이 모달의 자동 팝업을 껐습니다.');
        }
        return;
      }
      const ruleBtn = e.target.closest('[data-pfm-modal-rule]');
      if (ruleBtn) {
        const pName = ruleBtn.getAttribute('data-plugin') || '';
        const mKey = ruleBtn.getAttribute('data-modal-key') || '';
        const mode = ruleBtn.getAttribute('data-rule-mode') || 'auto';
        if (pName && mKey) {
          setPluginModalRule(pName, mKey, mode);
          renderPluginFloatingModal(true);
        }
        return;
      }
      const optReset = e.target.closest('[data-pfm-opt-reset]');
      if (optReset) {
        uiPref.floatingPlace = 'chat-end';
        uiPref.floatingAlign = 'right';
        uiPref.floatingOffsetX = 0;
        uiPref.floatingOffsetY = 0;
        applyUiPrefs();
        renderPluginFloatingModal(true);
      }
    });
    bindPluginRootStageEvents(modal);
  })();

  function closeSceneCtrlModal() {
    const modal = document.getElementById('sceneCtrlModal');
    if (modal) {
      modal.style.display = 'none';
      modal.innerHTML = '';
    }
  }

  async function openSceneCtrlModal() {
    const modal = document.getElementById('sceneCtrlModal');
    if (!modal) return;
    if (!backendPluginsCache.length) {
      await loadBackendPlugins(true).catch(() => {});
    }
    const isHide = uiPref.assetMode === 'hide';
    const isBlur = uiPref.assetMode === 'blur';
    const snap = (lastState && lastState.snapshot) || {};
    const msgs = Array.isArray(snap.messages) ? snap.messages : [];
    const cards = [];
    for (const m of msgs) {
      if (!m || m.role === 'user') continue;
      const ctrls = extractPluginBubbleControls(m.html || '');
      const imgs = Array.isArray(m.images) ? m.images : [];
      const hasLb = Boolean(m.html && /risu-form|lb-interaction/i.test(m.html));
      if (!ctrls.length && !imgs.length && !hasLb) continue;
      let thumbsHtml = '';
      if (isHide && imgs.length) {
        thumbsHtml = '<div class="scene-stealth-note">🙈 스텔스 모드 적용 중 · 이미지 ' + imgs.length + '장 숨김</div>';
      } else if (!isHide && imgs.length) {
        const itemsHtml = imgs.map((im) => {
          const src = String(im).startsWith('[[RSASSET:') ? resolveAssetTokens(im, snap.assetMap) : safeImgSrc(im);
          if (!src) return '';
          return '<span class="scene-thumb-wrap" data-scene-thumb-reveal="1" title="클릭하여 크게 보기"><img class="scene-slot-thumb" src="' + esc(src) + '" /><span class="scene-thumb-veil">' + (isBlur ? '🌫️ 보기' : '') + '</span></span>';
        }).join('');
        if (itemsHtml) thumbsHtml = '<div class="scene-slot-thumbs">' + itemsHtml + '</div>';
      }
      const amBtnsHtml = ctrls.map((c) => {
        const payload = esc(JSON.stringify({ msgIndex: m.index, chatId: m.chatId || '', actionHtml: c.outerHTML, dataset: c.dataset }));
        return '<button type="button" class="rs-pbb-btn" data-scene-am="' + payload + '">' + esc(c.label) + '</button>';
      }).join('');
      const lbBtnHtml = hasLb
        ? '<button type="button" class="rs-pbb-btn" data-scene-lb-reroll="' + m.index + '">🔦 라이트보드 재생성</button>'
        : '';
      cards.push(
        '<div class="scene-slot-card">' +
          '<div style="display:flex; align-items:center; justify-content:space-between; gap:8px;">' +
            '<b style="font-size:13px;">#' + (m.index >= 0 ? m.index + 1 : '인사말') + ' · ' + esc(displayBotName(snap.charName)) + '</b>' +
            '<span class="badge">' + (isHide ? '항목 ' : '삽화 ') + imgs.length + ' · 컨트롤 ' + (ctrls.length + (hasLb ? 1 : 0)) + '</span>' +
          '</div>' +
          thumbsHtml +
          '<div class="plg-acts">' + amBtnsHtml + lbBtnHtml + '</div>' +
        '</div>'
      );
    }
    const activeGuiPlugins = (backendPluginsCache || []).filter((p) => p && p.enabled);
    const rwCount = (latestPluginFloatingUi && Array.isArray(latestPluginFloatingUi.rootWidgets)) ? latestPluginFloatingUi.rootWidgets.length : 0;
    const floatingPopupBtn = '<button type="button" class="pill active" data-scene-open-floating="1">🎛️ 플러그인 플로팅 컨트롤 열기' + (rwCount > 0 ? ' (' + rwCount + ')' : '') + '</button>';
    const guiLinksHtml =
      '<div class="plg-acts" style="margin-bottom:4px;">' +
        floatingPopupBtn +
        activeGuiPlugins.map((p) => '<button type="button" class="pill" data-scene-open-gui="' + esc(p.name) + '">🖥️ ' + esc(p.displayName || p.name) + ' GUI</button>').join('') +
      '</div>';
    const modalTitle = isHide ? '⚙️ 문서 · 확장 도구 제어함' : '🖼️ 장면 · 삽화 · 플러그인 제어함';
    modal.innerHTML =
      '<div class="scene-ctrl-dialog">' +
        '<div class="scene-ctrl-head">' +
          '<div style="font-size:15px; font-weight:800;">' + modalTitle + '</div>' +
          '<button type="button" class="pill" data-scene-close="1">✕ 닫기</button>' +
        '</div>' +
        '<div class="scene-ctrl-body">' +
          guiLinksHtml +
          (cards.length ? cards.join('') : '<div style="font-size:13px; color:var(--sub); padding:16px 4px;">이 채팅방에 삽화나 플러그인/모듈 제어 슬롯이 아직 없습니다.</div>') +
        '</div>' +
      '</div>';
    modal.style.display = 'flex';
  }

  const sceneQuickBtnEl = document.getElementById('sceneCtrlQuickBtn');
  if (sceneQuickBtnEl) sceneQuickBtnEl.onclick = openSceneCtrlModal;
  const sceneModalEl = document.getElementById('sceneCtrlModal');
  if (sceneModalEl) {
    sceneModalEl.addEventListener('click', async (e) => {
      if (e.target === sceneModalEl || e.target.closest('[data-scene-close]')) {
        closeSceneCtrlModal();
        return;
      }
      const revealWrap = e.target.closest('[data-scene-thumb-reveal]');
      if (revealWrap) {
        if (document.body.classList.contains('asset-blur') && !revealWrap.classList.contains('revealed')) {
          revealWrap.classList.add('revealed');
          return;
        }
        const clickedImg = revealWrap.querySelector('img.scene-slot-thumb');
        const src = clickedImg && (clickedImg.getAttribute('src') || clickedImg.currentSrc);
        if (src) {
          const thumbsWrap = revealWrap.closest('.scene-slot-thumbs');
          const allImgs = thumbsWrap ? Array.from(thumbsWrap.querySelectorAll('img.scene-slot-thumb')) : [clickedImg];
          const items = allImgs.map((im) => im && (im.getAttribute('src') || im.currentSrc)).filter(Boolean);
          const idx = allImgs.indexOf(clickedImg);
          openChatImgLightbox(src, { items, index: idx >= 0 ? idx : 0 });
        }
        return;
      }
      if (e.target.closest('[data-scene-open-floating]')) {
        closeSceneCtrlModal();
        openPluginFloatingModal();
        return;
      }
      const guiBtn = e.target.closest('[data-scene-open-gui]');
      if (guiBtn) {
        closeSceneCtrlModal();
        openPluginGuiModal(guiBtn.getAttribute('data-scene-open-gui'));
        return;
      }
      const amBtn = e.target.closest('[data-scene-am]');
      if (amBtn) {
        try {
          const info = JSON.parse(amBtn.getAttribute('data-scene-am') || '{}');
          await dispatchPluginSurfaceAction(info.msgIndex, info.actionHtml, info.dataset);
        } catch (_) {}
        return;
      }
      const lbBtn = e.target.closest('[data-scene-lb-reroll]');
      if (lbBtn) {
        const snap = lastState && lastState.snapshot;
        if (!snap || snap.charIndex < 0) return;
        toast('라이트보드 인터랙션 요청 중...');
        await api('/api/modules/interaction', {
          method: 'POST',
          body: JSON.stringify({ charIndex: snap.charIndex, chatIndex: snap.chatIndex, kind: 'form', key: 'lb-interaction__xnai', formValues: {} }),
        }).catch(() => {});
        setTimeout(pollState, 350);
      }
    });
  }

  let lastHandledOocEventId = '';
  const oocDrawerState = {
    open: false,
    loading: false,
    asking: false,
    roomKey: '',
    charIndex: -1,
    chatIndex: 0,
    charName: '',
    chatName: '',
    entries: [],
    activeCount: 0,
    legacyTurns: [],
    editId: null,
    showAddForm: false,
    personaMode: '1',
    draftQuestion: '',
  };

  function updateOocHeaderBadge(summary) {
    const btn = document.getElementById('oocDrawerQuickBtn');
    const badge = document.getElementById('oocHdrBadge');
    if (!btn || !badge) return;
    const s = summary || {};
    const active = Number(s.activeCount || 0);
    const total = Number(s.totalCount || 0);
    const legacy = Number(s.legacyCount || 0);
    btn.classList.toggle('active', active > 0);
    if (active > 0) {
      badge.textContent = String(active);
      badge.className = 'ooc-hdr-badge';
      badge.style.display = 'inline-block';
      btn.title = '채팅방 OOC 보관함 (' + active + '개 컨텍스트 반영 중 / 총 ' + total + '개)';
    } else if (legacy > 0) {
      badge.textContent = String(legacy);
      badge.className = 'ooc-hdr-badge is-legacy';
      badge.style.display = 'inline-block';
      btn.title = '채팅방 OOC 보관함 (기존 채팅 OOC ' + legacy + '건 이관 가능)';
    } else if (total > 0) {
      badge.textContent = String(total);
      badge.className = 'ooc-hdr-badge is-muted';
      badge.style.display = 'inline-block';
      btn.title = '채팅방 OOC 보관함 (총 ' + total + '개 저장됨 · 반영 OFF)';
    } else {
      badge.textContent = '';
      badge.style.display = 'none';
      btn.title = '채팅방 OOC 보관함 · 선택 컨텍스트 반영';
    }
  }

  function formatOocBodyHtml(text) {
    return esc(String(text || '')).replace(/\*\*([^*\r\n]+)\*\*/g, '<strong>$1</strong>');
  }

  function closeOocDrawerModal() {
    oocDrawerState.open = false;
    oocDrawerState.editId = null;
    oocDrawerState.showAddForm = false;
    const modal = document.getElementById('oocDrawerModal');
    if (modal) {
      modal.style.display = 'none';
      modal.innerHTML = '';
    }
  }

  async function refreshOocDrawerData({ scrollBottom = false } = {}) {
    const snap = lastState && lastState.snapshot;
    const ci = (snap && Number(snap.charIndex) >= 0) ? Number(snap.charIndex) : oocDrawerState.charIndex;
    const chi = (snap && Number(snap.charIndex) >= 0) ? Number(snap.chatIndex || 0) : oocDrawerState.chatIndex;
    if (ci < 0) {
      oocDrawerState.loading = false;
      renderOocDrawerModal();
      return;
    }
    oocDrawerState.loading = true;
    renderOocDrawerModal();
    try {
      const res = await api('/api/ooc/entries?charIndex=' + encodeURIComponent(ci) + '&chatIndex=' + encodeURIComponent(chi));
      oocDrawerState.roomKey = res.roomKey || '';
      oocDrawerState.charIndex = Number(res.charIndex ?? ci);
      oocDrawerState.chatIndex = Number(res.chatIndex ?? chi);
      oocDrawerState.charName = res.charName || (snap && snap.charName) || '';
      oocDrawerState.chatName = res.chatName || (snap && snap.chatName) || '';
      oocDrawerState.entries = Array.isArray(res.entries) ? res.entries : [];
      oocDrawerState.activeCount = Number(res.activeCount || 0);
      oocDrawerState.legacyTurns = Array.isArray(res.legacyTurns) ? res.legacyTurns : [];
      updateOocHeaderBadge({
        roomKey: oocDrawerState.roomKey,
        totalCount: oocDrawerState.entries.length,
        activeCount: oocDrawerState.activeCount,
        legacyCount: oocDrawerState.legacyTurns.length,
      });
    } catch (err) {
      toast('OOC 보관함 조회 실패: ' + (err && err.message ? err.message : String(err)));
    } finally {
      oocDrawerState.loading = false;
      renderOocDrawerModal();
      if (scrollBottom) {
        const bodyEl = document.querySelector('#oocDrawerModal .ooc-drawer-body');
        if (bodyEl) bodyEl.scrollTop = bodyEl.scrollHeight;
      }
    }
  }

  async function openOocDrawerModal() {
    const snap = lastState && lastState.snapshot;
    if (!snap || Number(snap.charIndex) < 0) {
      toast('먼저 채팅방을 열어 주세요.');
      return;
    }
    oocDrawerState.open = true;
    oocDrawerState.editId = null;
    oocDrawerState.showAddForm = false;
    await refreshOocDrawerData();
  }

  function renderOocDrawerModal() {
    if (!oocDrawerState.open) return;
    const modal = document.getElementById('oocDrawerModal');
    if (!modal) return;
    const entries = Array.isArray(oocDrawerState.entries) ? oocDrawerState.entries : [];
    const legacy = Array.isArray(oocDrawerState.legacyTurns) ? oocDrawerState.legacyTurns : [];
    const editTarget = oocDrawerState.editId ? entries.find((e) => e && e.id === oocDrawerState.editId) : null;
    const showEditor = Boolean(oocDrawerState.showAddForm || editTarget);

    const legacyHtml = legacy.length
      ? '<div class="ooc-legacy-banner">' +
          '<div><b>🧹 기존 채팅 OOC ' + legacy.length + '건 발견</b> — 서사 요청에서는 이미 자동 제외되지만, 보관함으로 복사하거나 채팅방에서 정리해 분리할 수 있습니다.</div>' +
          '<div class="ooc-legacy-btns">' +
            '<button type="button" class="pill" data-ooc-migrate="copy">📥 보관함으로 복사</button>' +
            '<button type="button" class="pill" data-ooc-migrate="move">🧹 보관함으로 이동 (채팅에서 삭제)</button>' +
          '</div>' +
        '</div>'
      : '';

    let editorHtml = '';
    if (showEditor) {
      const edTitle = editTarget ? String(editTarget.title || '') : '';
      const edQ = editTarget ? String(editTarget.question || '') : '';
      const edA = editTarget ? String(editTarget.answer || '') : '';
      const edInc = editTarget ? Boolean(editTarget.includeInContext) : true;
      editorHtml =
        '<div class="ooc-editor-box">' +
          '<div style="font-size:13px; font-weight:800;">' + (editTarget ? '✏️ OOC 항목 편집' : '📝 새 OOC 디렉팅 메모 추가') + '</div>' +
          '<input class="f-inp" id="oocEditTitle" placeholder="제목 (비워 두면 자동 생성)" value="' + esc(edTitle) + '" />' +
          '<input class="f-inp" id="oocEditQuestion" placeholder="질문 / 요약 메모 (선택)" value="' + esc(edQ) + '" />' +
          '<textarea class="f-inp" id="oocEditAnswer" rows="4" placeholder="컨텍스트에 반영할 설정·디렉팅 내용을 입력하세요...">' + esc(edA) + '</textarea>' +
          '<label style="display:flex; align-items:center; gap:6px; font-size:12.5px; cursor:pointer;">' +
            '<input type="checkbox" id="oocEditInclude"' + (edInc ? ' checked' : '') + ' />' +
            '<span>컨텍스트 반영 ON</span>' +
          '</label>' +
          '<div class="btn-row" style="margin-top:2px;">' +
            '<button type="button" class="btn" data-ooc-save-edit="1">💾 저장</button>' +
            '<button type="button" class="btn sec" data-ooc-cancel-edit="1">취소</button>' +
          '</div>' +
        '</div>';
    }

    const sourceLabel = (src) => {
      if (src === 'migrated') return '이관';
      if (src === 'manual') return '메모';
      if (src === 'main_ooc') return '메인 OOC';
      return 'OOC';
    };

    const cardsHtml = entries.length
      ? entries.map((e, idx) => {
          const activeCls = e.includeInContext ? ' is-active' : '';
          const ts = e.updatedAt ? new Date(e.updatedAt).toLocaleString('ko-KR', { month: '2-digit', day: '2-digit', hour: '2-digit', minute: '2-digit' }) : '';
          const qHtml = e.question
            ? '<div class="ooc-entry-q"><b>Q.</b> ' + esc(e.question) + '</div>'
            : '';
          return '<div class="ooc-entry-card' + activeCls + '">' +
            '<div class="ooc-entry-top">' +
              '<label class="ooc-entry-toggle">' +
                '<input type="checkbox" data-ooc-toggle="' + esc(e.id) + '"' + (e.includeInContext ? ' checked' : '') + ' />' +
                '<span>' + (e.includeInContext ? '반영 ON' : '반영 OFF') + '</span>' +
              '</label>' +
              '<div class="ooc-entry-title">#' + (idx + 1) + ' ' + esc(e.title || 'OOC 메모') + '</div>' +
              '<div class="ooc-entry-meta">' +
                '<span class="badge">' + esc(sourceLabel(e.source)) + '</span>' +
                (ts ? '<span style="font-size:11px; color:var(--sub);">' + esc(ts) + '</span>' : '') +
                '<button type="button" class="pill" data-ooc-edit="' + esc(e.id) + '" title="편집">✏️</button>' +
                '<button type="button" class="pill" data-ooc-del="' + esc(e.id) + '" title="삭제">🗑️</button>' +
              '</div>' +
            '</div>' +
            qHtml +
            '<div class="ooc-entry-a">' + formatOocBodyHtml(e.answer || '') + '</div>' +
          '</div>';
        }).join('')
      : '<div class="ooc-empty">' +
          (oocDrawerState.loading
            ? 'OOC 보관함을 불러오는 중...'
            : '이 채팅방에 저장된 OOC 기록이 아직 없습니다.<br/>아래 입력창으로 <b>본 채팅이나 ARAYA 기억을 오염시키지 않고</b> 설정·전개를 물어보거나, <b>+ 직접 메모</b>로 디렉팅을 고정해 두세요.') +
        '</div>';

    const roomLabel = (oocDrawerState.charName ? displayBotName(oocDrawerState.charName) : '현재 채팅방') +
      (oocDrawerState.chatName ? ' · ' + oocDrawerState.chatName : '');

    modal.innerHTML =
      '<div class="ooc-drawer-dialog">' +
        '<div class="ooc-drawer-head">' +
          '<div class="ooc-drawer-title-wrap">' +
            '<div class="ooc-drawer-title">' +
              '<span>🍃 OOC 보관함</span>' +
              '<span class="badge">' + oocDrawerState.activeCount + ' 반영 / ' + entries.length + ' 저장</span>' +
            '</div>' +
            '<div class="ooc-drawer-sub">' + esc(roomLabel) + '</div>' +
          '</div>' +
          '<div class="ooc-drawer-actions">' +
            (entries.length
              ? '<button type="button" class="pill" data-ooc-toggle-all="1">전체 ON</button>' +
                '<button type="button" class="pill" data-ooc-toggle-all="0">전체 OFF</button>'
              : '') +
            '<button type="button" class="pill" data-ooc-add-note="1">+ 직접 메모</button>' +
            '<button type="button" class="pill" data-ooc-close="1">✕ 닫기</button>' +
          '</div>' +
        '</div>' +
        '<div class="ooc-drawer-body">' +
          legacyHtml +
          editorHtml +
          cardsHtml +
        '</div>' +
        '<div class="ooc-drawer-foot">' +
          '<div class="ooc-ask-bar">' +
            '<div style="display:flex; align-items:center; gap:6px; flex-wrap:wrap;">' +
              '<select class="f-inp" id="oocPersonaSel" style="width:auto; min-height:30px; padding:3px 8px; font-size:12px;">' +
                '<option value="1"' + (oocDrawerState.personaMode === '1' ? ' selected' : '') + '>' + ((!routerCfg || !routerCfg.directPresetId || routerCfg.directPresetId === 'bundled:leave') ? '🍃 방랑 사서 리브' : '✨ 친근한 어시스턴트') + '</option>' +
                '<option value="2"' + (oocDrawerState.personaMode === '2' ? ' selected' : '') + '>💬 담백한 어시스턴트</option>' +
              '</select>' +
              '<button type="button" class="pill" data-ooc-prefix="@기억 ">@기억 조회</button>' +
            '</div>' +
            '<span style="font-size:11px; color:var(--sub);">서사 기록·장기기억과 분리되어 저장됩니다</span>' +
          '</div>' +
          '<div class="ooc-ask-row">' +
            '<textarea id="oocAskInput" rows="2" placeholder="OOC로 질문하거나 설정을 상의하세요 (Enter 전송 · Shift+Enter 줄바꿈)">' + esc(oocDrawerState.draftQuestion || '') + '</textarea>' +
            '<button type="button" class="btn" id="oocAskSendBtn" style="min-height:42px; flex-shrink:0;">' + (oocDrawerState.asking ? '⏹️ 중단' : '🍃 질문') + '</button>' +
          '</div>' +
        '</div>' +
      '</div>';
    modal.style.display = 'flex';
  }

  async function submitOocAsk() {
    if (oocDrawerState.asking) {
      await cancelReplyRequest();
      return;
    }
    const inp = document.getElementById('oocAskInput');
    const q = inp ? inp.value.trim() : '';
    if (!q) {
      toast('질문 내용을 입력해 주세요.');
      return;
    }
    const sel = document.getElementById('oocPersonaSel');
    if (sel) oocDrawerState.personaMode = sel.value === '2' ? '2' : '1';
    oocDrawerState.draftQuestion = q;
    oocDrawerState.asking = true;
    const btn = document.getElementById('oocAskSendBtn');
    if (btn) btn.textContent = '⏹️ 중단';
    try {
      const res = await api('/api/ooc/ask', {
        method: 'POST',
        body: JSON.stringify({
          charIndex: oocDrawerState.charIndex,
          chatIndex: oocDrawerState.chatIndex,
          question: q,
          personaMode: oocDrawerState.personaMode,
        }),
      });
      if (res && res.cancelled) {
        toast('OOC 질문이 취소되었습니다.');
        return;
      }
      oocDrawerState.draftQuestion = '';
      oocDrawerState.entries = Array.isArray(res.entries) ? res.entries : oocDrawerState.entries;
      oocDrawerState.activeCount = Number(res.activeCount || 0);
      toast('🍃 OOC 응답이 보관함에 저장되었습니다.');
    } catch (err) {
      toast('OOC 질문 실패: ' + (err && err.message ? err.message : String(err)));
    } finally {
      oocDrawerState.asking = false;
      renderOocDrawerModal();
      const bodyEl = document.querySelector('#oocDrawerModal .ooc-drawer-body');
      if (bodyEl && !oocDrawerState.draftQuestion) bodyEl.scrollTop = bodyEl.scrollHeight;
      updateOocHeaderBadge({
        roomKey: oocDrawerState.roomKey,
        totalCount: oocDrawerState.entries.length,
        activeCount: oocDrawerState.activeCount,
        legacyCount: oocDrawerState.legacyTurns.length,
      });
    }
  }

  const oocQuickBtnEl = document.getElementById('oocDrawerQuickBtn');
  if (oocQuickBtnEl) oocQuickBtnEl.onclick = openOocDrawerModal;
  const oocModalEl = document.getElementById('oocDrawerModal');
  if (oocModalEl) {
    oocModalEl.addEventListener('change', async (e) => {
      if (e.target && e.target.id === 'oocPersonaSel') {
        oocDrawerState.personaMode = e.target.value === '2' ? '2' : '1';
        return;
      }
      const tog = e.target && e.target.closest && e.target.closest('[data-ooc-toggle]');
      if (tog) {
        const id = tog.getAttribute('data-ooc-toggle');
        const nextVal = Boolean(tog.checked);
        try {
          const res = await api('/api/ooc/entry/toggle', {
            method: 'POST',
            body: JSON.stringify({
              charIndex: oocDrawerState.charIndex,
              chatIndex: oocDrawerState.chatIndex,
              roomKey: oocDrawerState.roomKey,
              id,
              includeInContext: nextVal,
            }),
          });
          oocDrawerState.entries = Array.isArray(res.entries) ? res.entries : oocDrawerState.entries;
          oocDrawerState.activeCount = Number(res.activeCount || 0);
          renderOocDrawerModal();
          updateOocHeaderBadge({
            roomKey: oocDrawerState.roomKey,
            totalCount: oocDrawerState.entries.length,
            activeCount: oocDrawerState.activeCount,
            legacyCount: oocDrawerState.legacyTurns.length,
          });
        } catch (err) {
          toast('반영 토글 실패: ' + err.message);
          renderOocDrawerModal();
        }
      }
    });

    oocModalEl.addEventListener('input', (e) => {
      if (e.target && e.target.id === 'oocAskInput') {
        oocDrawerState.draftQuestion = e.target.value;
      }
    });

    oocModalEl.addEventListener('keydown', (e) => {
      if (e.target && e.target.id === 'oocAskInput' && e.key === 'Enter' && !e.shiftKey && !e.isComposing) {
        e.preventDefault();
        submitOocAsk();
      }
    });

    oocModalEl.addEventListener('click', async (e) => {
      if (e.target === oocModalEl || e.target.closest('[data-ooc-close]')) {
        closeOocDrawerModal();
        return;
      }
      if (e.target.closest('#oocAskSendBtn')) {
        await submitOocAsk();
        return;
      }
      const prefixBtn = e.target.closest('[data-ooc-prefix]');
      if (prefixBtn) {
        const prefix = prefixBtn.getAttribute('data-ooc-prefix') || '@기억 ';
        const inp = document.getElementById('oocAskInput');
        if (inp) {
          const cur = inp.value || '';
          inp.value = cur.startsWith(prefix) ? cur.slice(prefix.length) : (prefix + cur);
          oocDrawerState.draftQuestion = inp.value;
          inp.focus();
        }
        return;
      }
      if (e.target.closest('[data-ooc-add-note]')) {
        oocDrawerState.editId = null;
        oocDrawerState.showAddForm = !oocDrawerState.showAddForm;
        renderOocDrawerModal();
        return;
      }
      if (e.target.closest('[data-ooc-cancel-edit]')) {
        oocDrawerState.editId = null;
        oocDrawerState.showAddForm = false;
        renderOocDrawerModal();
        return;
      }
      if (e.target.closest('[data-ooc-save-edit]')) {
        const titleEl = document.getElementById('oocEditTitle');
        const qEl = document.getElementById('oocEditQuestion');
        const aEl = document.getElementById('oocEditAnswer');
        const incEl = document.getElementById('oocEditInclude');
        const answerVal = aEl ? aEl.value.trim() : '';
        const questionVal = qEl ? qEl.value.trim() : '';
        if (!answerVal && !questionVal) {
          toast('내용을 입력해 주세요.');
          return;
        }
        try {
          const res = await api('/api/ooc/entry/save', {
            method: 'POST',
            body: JSON.stringify({
              charIndex: oocDrawerState.charIndex,
              chatIndex: oocDrawerState.chatIndex,
              roomKey: oocDrawerState.roomKey,
              id: oocDrawerState.editId || '',
              title: titleEl ? titleEl.value.trim() : '',
              question: questionVal,
              answer: answerVal,
              includeInContext: incEl ? Boolean(incEl.checked) : true,
            }),
          });
          oocDrawerState.editId = null;
          oocDrawerState.showAddForm = false;
          oocDrawerState.entries = Array.isArray(res.entries) ? res.entries : oocDrawerState.entries;
          oocDrawerState.activeCount = Number(res.activeCount || 0);
          renderOocDrawerModal();
          updateOocHeaderBadge({
            roomKey: oocDrawerState.roomKey,
            totalCount: oocDrawerState.entries.length,
            activeCount: oocDrawerState.activeCount,
            legacyCount: oocDrawerState.legacyTurns.length,
          });
          toast('💾 OOC 항목을 저장했습니다.');
        } catch (err) {
          toast('저장 실패: ' + err.message);
        }
        return;
      }
      const editBtn = e.target.closest('[data-ooc-edit]');
      if (editBtn) {
        const id = editBtn.getAttribute('data-ooc-edit');
        oocDrawerState.showAddForm = false;
        oocDrawerState.editId = (oocDrawerState.editId === id) ? null : id;
        renderOocDrawerModal();
        return;
      }
      const delBtn = e.target.closest('[data-ooc-del]');
      if (delBtn) {
        const id = delBtn.getAttribute('data-ooc-del');
        if (!confirm('이 OOC 항목을 보관함에서 삭제할까요?')) return;
        try {
          const res = await api('/api/ooc/entry/delete', {
            method: 'POST',
            body: JSON.stringify({
              charIndex: oocDrawerState.charIndex,
              chatIndex: oocDrawerState.chatIndex,
              roomKey: oocDrawerState.roomKey,
              id,
            }),
          });
          oocDrawerState.entries = Array.isArray(res.entries) ? res.entries : [];
          oocDrawerState.activeCount = Number(res.activeCount || 0);
          if (oocDrawerState.editId === id) oocDrawerState.editId = null;
          renderOocDrawerModal();
          updateOocHeaderBadge({
            roomKey: oocDrawerState.roomKey,
            totalCount: oocDrawerState.entries.length,
            activeCount: oocDrawerState.activeCount,
            legacyCount: oocDrawerState.legacyTurns.length,
          });
        } catch (err) {
          toast('삭제 실패: ' + err.message);
        }
        return;
      }
      const togAllBtn = e.target.closest('[data-ooc-toggle-all]');
      if (togAllBtn) {
        const nextAll = togAllBtn.getAttribute('data-ooc-toggle-all') === '1';
        try {
          const res = await api('/api/ooc/entry/toggle', {
            method: 'POST',
            body: JSON.stringify({
              charIndex: oocDrawerState.charIndex,
              chatIndex: oocDrawerState.chatIndex,
              roomKey: oocDrawerState.roomKey,
              all: true,
              includeInContext: nextAll,
            }),
          });
          oocDrawerState.entries = Array.isArray(res.entries) ? res.entries : [];
          oocDrawerState.activeCount = Number(res.activeCount || 0);
          renderOocDrawerModal();
          updateOocHeaderBadge({
            roomKey: oocDrawerState.roomKey,
            totalCount: oocDrawerState.entries.length,
            activeCount: oocDrawerState.activeCount,
            legacyCount: oocDrawerState.legacyTurns.length,
          });
        } catch (err) {
          toast('전체 토글 실패: ' + err.message);
        }
        return;
      }
      const migBtn = e.target.closest('[data-ooc-migrate]');
      if (migBtn) {
        const mode = migBtn.getAttribute('data-ooc-migrate') === 'move' ? 'move' : 'copy';
        if (mode === 'move' && !confirm('기존 채팅의 OOC 질문/답변을 보관함으로 옮기고 채팅방에서는 삭제할까요?')) return;
        try {
          const res = await api('/api/ooc/migrate', {
            method: 'POST',
            body: JSON.stringify({
              charIndex: oocDrawerState.charIndex,
              chatIndex: oocDrawerState.chatIndex,
              mode,
              includeInContext: false,
            }),
          });
          oocDrawerState.entries = Array.isArray(res.entries) ? res.entries : oocDrawerState.entries;
          oocDrawerState.activeCount = Number(res.activeCount || 0);
          oocDrawerState.legacyTurns = Array.isArray(res.legacyTurns) ? res.legacyTurns : [];
          renderOocDrawerModal();
          updateOocHeaderBadge({
            roomKey: oocDrawerState.roomKey,
            totalCount: oocDrawerState.entries.length,
            activeCount: oocDrawerState.activeCount,
            legacyCount: oocDrawerState.legacyTurns.length,
          });
          if (mode === 'move') {
            toast('🧹 OOC ' + res.migratedCount + '건 이관 · 메시지 ' + res.removedCount + '개 정리 완료');
            setTimeout(pollState, 250);
          } else {
            toast('📥 OOC ' + res.migratedCount + '건을 보관함으로 복사했습니다.');
          }
        } catch (err) {
          toast('이관 실패: ' + err.message);
        }
      }
    });
  }

  if (token) tryLogin(token);
