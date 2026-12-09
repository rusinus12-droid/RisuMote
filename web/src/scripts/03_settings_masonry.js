// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
  // ===== Settings-tab masonry (desktop >= 900px) =====
  const SETTINGS_MASONRY_ROW = 4;
  const SETTINGS_MASONRY_GAP = 16;
  const settingsMasonryMq = window.matchMedia ? window.matchMedia('(min-width: 900px)') : null;
  function layoutSettingsMasonry(panel) {
    if (!panel) return;
    const on = !!(settingsMasonryMq && settingsMasonryMq.matches) && typeof ResizeObserver !== 'undefined';
    if (!on) {
      if (panel.classList.contains('rs-masonry')) {
        panel.classList.remove('rs-masonry');
        Array.from(panel.children).forEach((el) => { el.style.gridRowEnd = ''; });
      }
      return;
    }
    if (!panel.classList.contains('active')) return;
    Array.from(panel.children).forEach((el) => {
      const h = el.offsetHeight;
      if (!h) return;
      const span = Math.max(1, Math.ceil((h + SETTINGS_MASONRY_GAP) / SETTINGS_MASONRY_ROW));
      const next = 'span ' + span;
      if (el.style.gridRowEnd !== next) el.style.gridRowEnd = next;
    });
    panel.classList.add('rs-masonry');
  }
  function initSettingsMasonry() {
    if (typeof ResizeObserver === 'undefined') return;
    ['tab-modules', 'tab-router'].forEach((id) => {
      const panel = document.getElementById(id);
      if (!panel) return;
      let raf = 0;
      const schedule = () => {
        if (raf) return;
        raf = requestAnimationFrame(() => { raf = 0; layoutSettingsMasonry(panel); });
      };
      const ro = new ResizeObserver(schedule);
      const watch = () => Array.from(panel.children).forEach((el) => ro.observe(el));
      watch();
      new MutationObserver(() => { watch(); schedule(); }).observe(panel, { childList: true });
      if (settingsMasonryMq) {
        const onMq = () => schedule();
        if (settingsMasonryMq.addEventListener) settingsMasonryMq.addEventListener('change', onMq);
        else if (settingsMasonryMq.addListener) settingsMasonryMq.addListener(onMq);
      }
      schedule();
    });
  }
  initSettingsMasonry();

  function switchTab(tab, opts = {}) {
    if (tab === 'bots') tab = 'home';
    const prevTab = currentTab;
    currentTab = tab;
    document.body.classList.toggle('tab-chat-active', tab === 'chat');
    document.body.classList.toggle('tab-home-active', tab === 'home');
    document.querySelectorAll('#app > .panel').forEach((p) => p.classList.remove('active'));
    document.querySelectorAll('.tab-btn').forEach((b) => b.classList.remove('active'));
    const panelEl = document.getElementById('tab-' + tab);
    if (panelEl) panelEl.classList.add('active');
    const btnEl = document.querySelector('.tab-btn[data-tab="' + tab + '"]');
    if (btnEl) btnEl.classList.add('active');
    document.getElementById('composerBar').style.display = tab === 'chat' ? 'flex' : 'none';
    if (!opts.fromPopstate && typeof history !== 'undefined' && history.pushState) {
      try {
        if (prevTab === 'home' && tab === 'chat') history.pushState(null, '', '#chat');
        else history.replaceState(null, '', '#' + tab);
      } catch (_) {}
    }
    if (tab === 'chat') {
      if (lastState) syncChatRender(lastState);
      if (isBookMode()) setTimeout(() => layoutBookSpreads(false), 30);
    }
    syncBotMenuVisibility();
    if (typeof renderRsMiniBar === 'function') renderRsMiniBar(false);
    if (typeof renderChatFloatingControls === 'function') renderChatFloatingControls(false);
    if (tab === 'router') { loadRouterConfig(); if (typeof loadRequestLogs === 'function') loadRequestLogs(); }
    if (tab === 'home') {
      if (typeof renderHome === 'function') renderHome();
      renderBots();
      if (Date.now() - lastBotsSyncAt > 4000) {
        lastBotsSyncAt = Date.now();
        api('/api/command', { method: 'POST', body: JSON.stringify({ type: 'sync_all' }) }).catch(() => {});
      }
    }
    if (tab === 'modules') {
      renderModules();
      refreshUpdateStatus();
      void loadRouterConfig().catch(() => {});
    }
  }
  window.addEventListener('popstate', () => {
    if (currentTab === 'chat' && location.hash !== '#chat') {
      switchTab('home', { fromPopstate: true });
    }
  });

  let activityAbortCtrl = null;
  let activityRetryTimer = null;
  let lastActivitySig = '';
  let lastActivitySeq = -1;
  let lastActivityPayload = { active: [], recent: [], generation: null };
  let liveGenTicker = null;
  let nativeGenStartedAt = 0;

  function fmtStageShort(stage) {
    if (stage === 'beforeRequest') return '전처리';
    if (stage === 'afterRequest') return '후처리';
    return String(stage || '');
  }
  function fmtElapsedSec(startedAt, endedAt) {
    if (!startedAt) return '';
    const ms = Math.max(0, (endedAt || Date.now()) - startedAt);
    return (ms / 1000).toFixed(1) + 's';
  }
  function fmtLiveGenStats(g) {
    if (!g) return { tokText: '', rateText: '', elapsedText: '' };
    const elapsedMs = g.active ? Math.max(0, Date.now() - (g.startedAt || Date.now())) : Math.max(0, Number(g.elapsedMs || 0));
    const tok = Number(g.outputTokens || 0);
    const tokText = tok > 0 ? ((g.tokenEstimated ? '~' : '') + tok + ' tok') : (g.active ? '대기 중' : '');
    let rate = Number(g.tokPerSec || 0);
    if (g.active && tok > 0) {
      const rateWin = g.firstTokenAt ? Math.max(200, Date.now() - g.firstTokenAt) : Math.max(250, elapsedMs);
      rate = Math.round((tok / (rateWin / 1000)) * 10) / 10;
    }
    const rateText = rate > 0 ? (rate.toFixed(1) + ' tok/s') : '';
    const elapsedText = (elapsedMs / 1000).toFixed(1) + 's';
    return { tokText, rateText, elapsedText };
  }
  let lastLiveGenBarHtml = '';
  let lastLiveGenBarCls = '';
  function renderLiveGenBar() {
    const el = document.getElementById('liveGenBar');
    if (!el) return;
    const active = Array.isArray(lastActivityPayload.active) ? lastActivityPayload.active : [];
    const gen = lastActivityPayload.generation;
    const nativeBusy = Boolean(lastState && lastState.generating && !gen);
    if (!active.length && !gen && !nativeBusy) {
      if (lastLiveGenBarHtml !== '' || lastLiveGenBarCls !== '') {
        lastLiveGenBarHtml = '';
        lastLiveGenBarCls = '';
        el.innerHTML = '';
        el.classList.remove('is-done', 'is-err');
      }
      return;
    }
    const rows = [];
    let barStateCls = '';
    if (active.length) {
      const first = active[0];
      const stg = fmtStageShort(first.stage) + (first.total > 0 ? ' ' + first.step + '/' + first.total : '');
      const elp = fmtElapsedSec(first.startedAt, 0);
      rows.push(
        '<div class="lgb-row">'
        + '<span class="lgb-badge"><span class="hdr-act-dot"></span><span>' + esc(stg || '실행 중') + '</span></span>'
        + '<span class="lgb-name">' + esc(first.name) + '</span>'
        + (first.phase ? '<span class="lgb-phase">' + esc(first.phase) + '</span>' : '')
        + (elp ? '<span class="lgb-stat muted">' + esc(elp) + '</span>' : '')
        + (active.length > 1 ? '<span class="lgb-stat muted">+' + (active.length - 1) + '</span>' : '')
        + '</div>'
      );
    }
    if (gen) {
      const st = fmtLiveGenStats(gen);
      const isDone = !gen.active && gen.status === 'done';
      const isErr = !gen.active && gen.status === 'error';
      if (!active.length) barStateCls = isDone ? 'is-done' : (isErr ? 'is-err' : '');
      const badgeCls = isDone ? ' done' : (isErr ? ' err' : '');
      const badgeTxt = gen.active ? '생성 중' : (isErr ? '오류' : '완료');
      rows.push(
        '<div class="lgb-row">'
        + '<span class="lgb-badge' + badgeCls + '">' + (gen.active ? '<span class="hdr-act-dot"></span>' : (isErr ? '<span>⚠</span>' : '<span>✓</span>')) + '<span>' + badgeTxt + '</span></span>'
        + (gen.provider ? '<span class="lgb-prov">' + esc(gen.provider) + '</span>' : '')
        + (gen.model ? '<span class="lgb-model">' + esc(gen.model) + '</span>' : '')
        + (st.tokText ? '<span class="lgb-stat">' + esc(st.tokText) + '</span>' : '')
        + (st.rateText ? '<span class="lgb-stat">' + esc(st.rateText) + '</span>' : '')
        + (st.elapsedText ? '<span class="lgb-stat muted">' + esc(st.elapsedText) + '</span>' : '')
        + '</div>'
      );
    } else if (nativeBusy) {
      if (!nativeGenStartedAt) nativeGenStartedAt = Date.now();
      const elp = fmtElapsedSec(nativeGenStartedAt, 0);
      rows.push(
        '<div class="lgb-row">'
        + '<span class="lgb-badge"><span class="hdr-act-dot"></span><span>생성 중</span></span>'
        + '<span class="lgb-prov">PC RisuAI</span>'
        + (elp ? '<span class="lgb-stat muted">' + esc(elp) + '</span>' : '')
        + '</div>'
      );
    } else {
      nativeGenStartedAt = 0;
    }
    const nextHtml = rows.join('');
    if (barStateCls !== lastLiveGenBarCls) {
      lastLiveGenBarCls = barStateCls;
      el.classList.toggle('is-done', barStateCls === 'is-done');
      el.classList.toggle('is-err', barStateCls === 'is-err');
    }
    if (nextHtml !== lastLiveGenBarHtml) {
      lastLiveGenBarHtml = nextHtml;
      el.innerHTML = nextHtml;
    }
  }
  function syncLiveGenTicker() {
    const hasRunning = Boolean(
      (lastActivityPayload.active && lastActivityPayload.active.length) ||
      (lastActivityPayload.generation && lastActivityPayload.generation.active) ||
      (lastState && (lastState.generating || lastState.directGenerating))
    );
    if (hasRunning && !liveGenTicker) {
      liveGenTicker = setInterval(() => {
        renderLiveGenBar();
      }, 250);
    } else if (!hasRunning && liveGenTicker) {
      clearInterval(liveGenTicker);
      liveGenTicker = null;
    }
  }
  function renderHdrActivity(actData) {
    if (actData && typeof actData.seq === 'number') {
      if (actData.seq < lastActivitySeq) return;
      lastActivitySeq = actData.seq;
    }
    const active = Array.isArray(actData && actData.active) ? actData.active : [];
    const recent = Array.isArray(actData && actData.recent) ? actData.recent : [];
    const gen = (actData && actData.generation && typeof actData.generation === 'object') ? actData.generation : null;
    lastActivityPayload = { active, recent, generation: gen };
    renderLiveGenBar();
    syncLiveGenTicker();
  }
  function disconnectActivityStream() {
    if (activityRetryTimer) { clearTimeout(activityRetryTimer); activityRetryTimer = null; }
    if (activityAbortCtrl) { try { activityAbortCtrl.abort(); } catch (_) {} activityAbortCtrl = null; }
    if (liveGenTicker) { clearInterval(liveGenTicker); liveGenTicker = null; }
    lastActivitySig = '';
    lastActivitySeq = -1;
    lastActivityPayload = { active: [], recent: [], generation: null };
    const lgb = document.getElementById('liveGenBar');
    if (lgb) { lgb.innerHTML = ''; lgb.classList.remove('is-done', 'is-err'); }
  }
  async function connectActivityStream() {
    disconnectActivityStream();
    if (!token) return;
    const ctrl = new AbortController();
    activityAbortCtrl = ctrl;
    try {
      const resp = await fetch('/api/activity/stream', {
        headers: { 'X-RisuMote-Token': token },
        signal: ctrl.signal,
      });
      if (!resp.ok || !resp.body) throw new Error('SSE HTTP ' + resp.status);
      const reader = resp.body.getReader();
      const decoder = new TextDecoder();
      let buf = '';
      while (activityAbortCtrl === ctrl) {
        const { done, value } = await reader.read();
        if (done) break;
        buf += decoder.decode(value, { stream: true });
        let nlIdx;
        while ((nlIdx = buf.indexOf('\n')) >= 0) {
          const line = buf.slice(0, nlIdx).trim();
          buf = buf.slice(nlIdx + 1);
          if (line.startsWith('data:')) {
            try { renderHdrActivity(JSON.parse(line.slice(5).trim())); } catch (_) {}
          }
        }
      }
    } catch (_) {}
    if (activityAbortCtrl === ctrl && token) {
      activityRetryTimer = setTimeout(() => {
        if (activityAbortCtrl === ctrl) connectActivityStream();
      }, 2500);
    }
  }

  async function tryLogin(t) {
    token = t.trim();
    knownCatalogVer = -1;
    knownSnapshotVer = -1;
    try {
      const st = await api('/api/state');
      if (typeof st.catalogVersion === 'number') knownCatalogVer = st.catalogVersion;
      if (typeof st.snapshotVersion === 'number') knownSnapshotVer = st.snapshotVersion;
      localStorage.setItem('rs_token', token);
      document.getElementById('login').style.display = 'none';
      document.getElementById('app').style.display = 'grid';
      await loadRouterConfig();
      applyState(st);
      switchTab('home', { fromPopstate: true });
      try { if (typeof history !== 'undefined' && history.replaceState) history.replaceState(null, '', '#home'); } catch (_) {}
      connectActivityStream();
      if (pollTimer) clearInterval(pollTimer);
      pollTimer = setInterval(pollState, 2000);
    } catch (e) {
      document.getElementById('loginErr').textContent = e && e.status === 429
        ? '로그인 시도가 너무 많습니다. 1분 후 다시 시도하세요.'
        : '토큰이 올바르지 않습니다.';
    }
  }

  document.getElementById('loginBtn').onclick = () => tryLogin(document.getElementById('tokInput').value);
  document.getElementById('tokInput').onkeydown = (e) => { if (e.key === 'Enter') document.getElementById('loginBtn').click(); };

  async function pollState() {
    if (isStatePolling) return;
    isStatePolling = true;
    try {
      const st = await api('/api/state?cv=' + knownCatalogVer + '&sv=' + knownSnapshotVer);
      if (typeof st.snapshotVersion === 'number' && st.snapshotVersion < knownSnapshotVer) {
        return;
      }
      if (typeof st.catalogVersion === 'number' && st.catalogVersion >= knownCatalogVer) knownCatalogVer = st.catalogVersion;
      if (typeof st.snapshotVersion === 'number') knownSnapshotVer = st.snapshotVersion;
      if (!('catalog' in st) && lastState && lastState.catalog) st.catalog = lastState.catalog;
      if (!('snapshot' in st) && lastState && lastState.snapshot) st.snapshot = lastState.snapshot;
      applyState(st);
    } catch (e) {
      if (e && e.status === 401) {
        logoutToLogin('세션 토큰이 만료되었거나 변경되었습니다. 다시 입력해 주세요.');
      }
    } finally {
      isStatePolling = false;
    }
  }

  function syncComposerBusy(isBusy) {
    const busy = Boolean(isBusy);
    composerBusy = busy;
    const btn = document.getElementById('sendBtn');
    const inp = document.getElementById('msgInput');
    const bar = document.getElementById('composerBar');
    const reuseLastUser = isSnapshotEndingWithUser(lastState && lastState.snapshot);
    if (btn) {
      // While a reply is being generated the send button becomes the cancel button.
      btn.disabled = false;
      btn.classList.toggle('is-cancel', busy);
      btn.textContent = busy ? '취소' : '전송';
      btn.title = busy
        ? '응답 요청 취소'
        : (reuseLastUser ? '전송 (비워 두면 마지막 유저 입력으로 응답 요청)' : '전송 (비워 두면 직전 상황을 이어서 묘사)');
    }
    if (inp) inp.placeholder = busy ? 'RisuAI에 응답을 요청 중... (취소 가능)' : (reuseLastUser ? COMPOSER_REUSE_USER_PLACEHOLDER : COMPOSER_IDLE_PLACEHOLDER);
    if (bar) bar.classList.toggle('is-busy', busy);
  }

  function markLocalRequestPending(active) {
    if (localRequestTimer) { clearTimeout(localRequestTimer); localRequestTimer = null; }
    localRequestPending = Boolean(active);
    if (localRequestPending) {
      localRequestTimer = setTimeout(() => {
        localRequestTimer = null;
        localRequestPending = false;
        syncComposerBusy(Boolean(lastState && (lastState.generating || lastState.directGenerating)));
      }, 8000);
    }
    syncComposerBusy(Boolean(localRequestPending || (lastState && (lastState.generating || lastState.directGenerating))));
  }

  function getLatestCharMsgInfo(msgs) {
    const list = Array.isArray(msgs) ? msgs : [];
    for (let i = list.length - 1; i >= 0; i--) {
      const m = list[i];
      if (m && m.role !== 'user' && Number(m.index) >= 0) {
        return {
          index: Number(m.index),
          digest: hashStr((m.text || '') + ':' + (m.html || '')),
        };
      }
    }
    return { index: -1, digest: '' };
  }

  function armPendingReplyFollow(snap) {
    if (!snap || snap.charIndex < 0) return;
    if (bookSpreadIdx >= 0) {
      bookAnchorMode = 'manual';
      bookDesiredSpreadIdx = bookSpreadIdx;
    }
    const latest = getLatestCharMsgInfo(snap.messages || []);
    pendingReplyTarget = {
      chatKey: snap.charIndex + ':' + snap.chatIndex,
      prevLastCharIndex: latest.index,
      prevLastCharDigest: latest.digest,
      at: Date.now(),
    };
  }

  function syncLeaveHudVisibility(snapObj) {
    const s = snapObj || (lastState && lastState.snapshot) || {};
    const remoteGlobals = (routerCfg && routerCfg.remoteToggleValues && typeof routerCfg.remoteToggleValues === 'object') ? routerCfg.remoteToggleValues : {};
    const useLocal = Boolean(s.useLocallySetGlobalVariables);
    const localVals = s.localToggleValues || {};
    const pcGlobals = s.globalToggleValues || {};
    const effective = useLocal
      ? (localVals.toggle_state_tracker ?? localVals.state_tracker ?? remoteGlobals.toggle_state_tracker ?? remoteGlobals.state_tracker ?? pcGlobals.toggle_state_tracker ?? pcGlobals.state_tracker ?? '0')
      : (remoteGlobals.toggle_state_tracker ?? remoteGlobals.state_tracker ?? pcGlobals.toggle_state_tracker ?? pcGlobals.state_tracker ?? '0');
    document.body.classList.toggle('hide-leave-hud', String(effective) === '2');
  }

  let lastChatFastKey = '';
  let chatTouchActive = false;
  let chatScrollQuietUntil = 0;
  let deferredChatRenderState = null;
  let deferredChatRenderTimer = null;

  function isUserActivelyScrollingChat() {
    return Boolean(chatTouchActive || Date.now() < chatScrollQuietUntil);
  }

  function scheduleDeferredChatRender(st) {
    deferredChatRenderState = st;
    if (deferredChatRenderTimer) return;
    const waitMs = Math.max(60, Math.min(400, chatScrollQuietUntil - Date.now() + 20));
    deferredChatRenderTimer = setTimeout(() => {
      deferredChatRenderTimer = null;
      const nextSt = deferredChatRenderState;
      if (!nextSt || currentTab !== 'chat') {
        deferredChatRenderState = null;
        return;
      }
      if (!isBookMode() && isUserActivelyScrollingChat() && !pendingScrollToLastUser) {
        scheduleDeferredChatRender(nextSt);
        return;
      }
      deferredChatRenderState = null;
      syncChatRender(nextSt);
    }, waitMs);
  }

  function syncChatRender(st) {
    const snap = (st && st.snapshot) || {};
    const msgs = snap.messages || [];
    const snapVer = (st && typeof st.snapshotVersion === 'number') ? st.snapshotVersion : null;
    const fastKey = snapVer !== null
      ? [snapVer, snap.charIndex, snap.chatIndex, snap.fmIndex, snap.firstMessageCount, msgs.length, uiPref.theme, uiPref.assetMode, uiPref.richHtml, localTranslations.size, shownTranslations.size, trStateVer, uiPref.alwaysTranslated ? 1 : 0].join('|')
      : '';
    if (lastChatRenderSig && fastKey && fastKey === lastChatFastKey) {
      return;
    }
    const msgDigest = hashStr(msgs.map((m) => m.index + ':' + (m.text || '') + ':' + (m.html || '') + ':' + (m.pluginFooterHtml || '') + ':' + (m.swipeCount || 1) + ':' + (m.swipeIndex || 0) + ':' + (m.images ? m.images.length : 0)).join('\x01'));
    const sig = JSON.stringify([snap.charIndex, snap.chatIndex, snap.fmIndex, snap.firstMessageCount, snap.greetingControls || [], snap.backgroundHtml || '', hashStr(snap.botWidgetHtml || ''), hashStr(JSON.stringify(snap.assetMap || {})), msgs.length, msgDigest, uiPref.theme, uiPref.assetMode, uiPref.richHtml]);
    if (sig !== lastChatRenderSig) {
      if (!isBookMode() && isUserActivelyScrollingChat() && !pendingScrollToLastUser) {
        scheduleDeferredChatRender(st);
        return;
      }
      if (deferredChatRenderTimer) {
        clearTimeout(deferredChatRenderTimer);
        deferredChatRenderTimer = null;
      }
      deferredChatRenderState = null;
      lastChatRenderSig = sig;
      if (fastKey) lastChatFastKey = fastKey;
      try { renderChat(); }
      catch (err) { console.error('[RisuMote UI] chat render failed:', err); }
    } else if (fastKey) {
      lastChatFastKey = fastKey;
    }
  }

  let lastPluginSurfaceStyleSig = '';
  function syncPluginSurfaceStyles(styles) {
    const host = document.getElementById('pluginSurfaceStyleHost');
    if (!host) return;
    const list = Array.isArray(styles) ? styles.filter((s) => typeof s === 'string' && s.trim()) : [];
    const sig = list.length ? hashStr(list.join('\n/*sep*/\n')) : '';
    if (sig === lastPluginSurfaceStyleSig) return;
    lastPluginSurfaceStyleSig = sig;
    if (!list.length) { host.innerHTML = ''; return; }
    const scopeSel = ':is(#tab-chat, #bookBotOverlay) .rs-bot-html';
    host.innerHTML = list
      .map((s) => scopeBotCss(sanitizeBotCss(s), scopeSel, { pluginSurface: true }).trim())
      .filter(Boolean)
      .map((scoped) => '<style>' + scoped + '</style>')
      .join('');
  }

  let lastChatBotStyleSig = '';
  let lastChatBotImportSig = '';
  function syncChatBotStyles(collectedStyles) {
    const host = document.getElementById('chatBotStyleHost');
    if (!host) return;
    if (!collectedStyles || collectedStyles.size === 0) {
      if (lastChatBotStyleSig || lastChatBotImportSig || host.children.length) {
        lastChatBotStyleSig = '';
        lastChatBotImportSig = '';
        host.innerHTML = '';
      }
      return;
    }
    const sig = Array.from(collectedStyles.entries(), ([h, c]) => h + ':' + String(c || '').length).join('|');
    if (sig === lastChatBotStyleSig) return;
    lastChatBotStyleSig = sig;

    const importRe = /@import\s+(?:url\([^)]*\)|"[^"]*"|'[^']*')[^;]*;/gi;
    const importsSet = new Set();
    const nextMap = new Map();
    for (const [h, rawCss] of collectedStyles.entries()) {
      const hKey = String(h);
      const body = String(rawCss || '').replace(importRe, (m) => {
        const cleanImp = m.trim();
        if (cleanImp) importsSet.add(cleanImp);
        return '';
      }).trim();
      if (body) nextMap.set(hKey, body);
    }

    const importText = importsSet.size > 0 ? Array.from(importsSet).join('\n') : '';
    const importSig = importText ? (hashStr(importText) + ':' + importText.length) : '';
    let importEl = host.querySelector('[data-rs-bot-imports="1"]');
    if (importSig !== lastChatBotImportSig) {
      lastChatBotImportSig = importSig;
      if (!importText) {
        if (importEl) importEl.remove();
      } else {
        if (!importEl) {
          importEl = document.createElement('style');
          importEl.setAttribute('data-rs-bot-imports', '1');
          host.insertBefore(importEl, host.firstChild || null);
        }
        importEl.textContent = importText;
      }
    }

    const existing = new Map();
    Array.from(host.querySelectorAll('style[data-rs-style-hash]') || []).forEach((stEl) => {
      const h = stEl.getAttribute('data-rs-style-hash');
      if (!h || !nextMap.has(h) || existing.has(h)) {
        stEl.remove();
      } else {
        existing.set(h, stEl);
      }
    });
    for (const [h, body] of nextMap.entries()) {
      const prevEl = existing.get(h);
      if (prevEl) {
        if (prevEl.textContent !== body) prevEl.textContent = body;
      } else {
        const stEl = document.createElement('style');
        stEl.setAttribute('data-rs-style-hash', h);
        stEl.textContent = body;
        host.appendChild(stEl);
      }
    }
  }

  let lastChatPersistenceSig = '';
  let unpersistedBannerSnoozeSig = '';
  let journalEntriesExpanded = false;

  async function loadJournalEntriesList() {
    const box = document.getElementById('journalEntriesBox');
    if (!box) return;
    box.innerHTML = '<div style="color:var(--sub); font-size:12px;">백업 저널 목록을 불러오는 중...</div>';
    try {
      const data = await api('/api/chat-journal/status');
      const list = Array.isArray(data && data.journalEntries) ? data.journalEntries : [];
      if (!list.length) {
        box.innerHTML = '<div style="color:var(--sub); font-size:12px;">저장된 백업 저널이 없습니다.</div>';
        return;
      }
      box.innerHTML = list.map((e) => {
        const statusTxt = e.pcPersisted ? 'PC 반영됨' : '보호 중';
        const dt = e.updatedAt ? new Date(Number(e.updatedAt)).toLocaleString() : '';
        return (
          '<div class="rs-sync-item">' +
            '<div style="min-width:0; flex:1 1 200px;">' +
              '<b>' + esc(e.charName || e.chaId) + '</b> · ' + esc(e.chatName || e.chatId) +
              '<br><span style="color:var(--sub); font-size:11.5px;">메시지 ' + Number(e.messageCount || 0) + '개 (' + Number(e.turnCount || 0) + '턴) · ' + esc(statusTxt) + ' · ' + esc(e.source || '') + (dt ? ' · ' + esc(dt) : '') + '</span>' +
            '</div>' +
            '<div style="display:flex; gap:6px;">' +
              '<button type="button" class="btn sec sm" data-cp-restore="' + esc(e.key) + '">복원</button>' +
            '</div>' +
          '</div>'
        );
      }).join('');
      wireChatPersistenceButtons(box);
    } catch (e) {
      box.innerHTML = '<div style="color:var(--danger); font-size:12px;">목록 불러오기 실패: ' + esc(e && e.message ? e.message : '오류') + '</div>';
    }
  }

  (function wireJournalEntriesToggle() {
    const btn = document.getElementById('toggleJournalEntriesBtn');
    const box = document.getElementById('journalEntriesBox');
    if (!btn || !box) return;
    btn.onclick = () => {
      journalEntriesExpanded = !journalEntriesExpanded;
      box.style.display = journalEntriesExpanded ? 'flex' : 'none';
      btn.textContent = journalEntriesExpanded ? '📋 백업 저널 닫기' : '📋 백업 저널 목록';
      if (journalEntriesExpanded) {
        void loadJournalEntriesList();
      }
    };
  })();

  async function restoreChatFromJournal(key, force = false) {
    try {
      const res = await api('/api/chat-journal/restore', {
        method: 'POST',
        body: JSON.stringify({ key: String(key || ''), force: Boolean(force) }),
      });
      toast('백업 저널 복구 완료 (' + res.messageCount + '개 메시지)' + (res.needsPcOpen ? ' — PC에서 해당 봇을 1회 열어 저장해 주세요' : ''));
      lastChatPersistenceSig = '';
      await pollState();
      if (journalEntriesExpanded) await loadJournalEntriesList();
    } catch (e) {
      const msg = (e && e.message) ? String(e.message) : '오류';
      if (!force && (msg.includes('이상입니다') || msg.includes('CONFLICT'))) {
        if (confirm(msg + '\n\n그래도 백업 저널 내용으로 강제 덮어쓰시겠습니까?')) {
          return restoreChatFromJournal(key, true);
        }
        return;
      }
      toast('복구 실패: ' + msg);
    }
  }

  async function dismissChatRollback(key) {
    try {
      await api('/api/chat-journal/dismiss', {
        method: 'POST',
        body: JSON.stringify({ key: String(key || '') }),
      });
      lastChatPersistenceSig = '';
      await pollState();
    } catch (e) {
      toast('처리 실패: ' + (e && e.message ? e.message : '오류'));
    }
  }

  async function recoverArayaTurnsFromUI(arayaChatKey, charIndex, chatIndex) {
    try {
      const payload = { arayaChatKey: String(arayaChatKey || '') };
      if (Number(charIndex) >= 0) payload.charIndex = Number(charIndex);
      if (Number(chatIndex) >= 0) payload.chatIndex = Number(chatIndex);
      const preview = await api('/api/chat-journal/recover-araya', {
        method: 'POST',
        body: JSON.stringify({ ...payload, dryRun: true }),
      });
      if (!preview || !Number(preview.appendTurnsCount)) {
        try {
          await api('/api/chat-journal/dismiss', {
            method: 'POST',
            body: JSON.stringify({ arayaChatKey: String(arayaChatKey || '') }),
          });
        } catch (_) {}
        toast('추가로 복구할 누락 턴이 없습니다.');
        lastChatPersistenceSig = '';
        await pollState();
        return;
      }
      const items = Array.isArray(preview.preview) ? preview.preview : [];
      const first = items[0];
      const last = items[items.length - 1];
      const previewLines = [];
      if (first) {
        previewLines.push('• 첫 턴 #' + (Number(first.turnIdx || 0) + 1) + ': ' + String(first.userPreview || first.charPreview || '').slice(0, 50));
      }
      if (last && items.length > 1) {
        previewLines.push('• 마지막 턴 #' + (Number(last.turnIdx || 0) + 1) + ': ' + String(last.userPreview || last.charPreview || '').slice(0, 50));
      }
      const ok = confirm(
        (preview.charName || '봇') + ' · ' + (preview.chatName || '채팅방') + '\n' +
        'ARAYA에서 누락된 ' + preview.appendTurnsCount + '턴을 현재 채팅 끝에 복구할까요?\n\n' +
        previewLines.join('\n')
      );
      if (!ok) return;
      const res = await api('/api/chat-journal/recover-araya', {
        method: 'POST',
        body: JSON.stringify({ ...payload, dryRun: false }),
      });
      toast('ARAYA 유실 ' + res.appendedTurns + '턴 복구 완료' + (res.needsPcOpen ? ' — PC에서 해당 봇을 1회 열어 저장해 주세요' : ''));
      lastChatPersistenceSig = '';
      await pollState();
      if (journalEntriesExpanded) await loadJournalEntriesList();
    } catch (e) {
      toast('ARAYA 복구 실패: ' + (e && e.message ? e.message : '오류'));
    }
  }

  async function dismissArayaRecoverable(arayaChatKey) {
    try {
      await api('/api/chat-journal/dismiss', {
        method: 'POST',
        body: JSON.stringify({ arayaChatKey: String(arayaChatKey || '') }),
      });
      lastChatPersistenceSig = '';
      await pollState();
    } catch (e) {
      toast('처리 실패: ' + (e && e.message ? e.message : '오류'));
    }
  }

  function wireChatPersistenceButtons(rootEl) {
    if (!rootEl) return;
    rootEl.querySelectorAll('[data-cp-restore]').forEach((btn) => {
      btn.onclick = () => { void restoreChatFromJournal(btn.getAttribute('data-cp-restore')); };
    });
    rootEl.querySelectorAll('[data-cp-dismiss]').forEach((btn) => {
      btn.onclick = () => { void dismissChatRollback(btn.getAttribute('data-cp-dismiss')); };
    });
    rootEl.querySelectorAll('[data-cp-araya]').forEach((btn) => {
      btn.onclick = () => {
        void recoverArayaTurnsFromUI(
          btn.getAttribute('data-cp-araya'),
          Number(btn.getAttribute('data-cp-char')),
          Number(btn.getAttribute('data-cp-chat'))
        );
      };
    });
    rootEl.querySelectorAll('[data-cp-araya-dismiss]').forEach((btn) => {
      btn.onclick = () => { void dismissArayaRecoverable(btn.getAttribute('data-cp-araya-dismiss')); };
    });
    rootEl.querySelectorAll('[data-cp-snooze]').forEach((btn) => {
      btn.onclick = () => {
        unpersistedBannerSnoozeSig = btn.getAttribute('data-cp-snooze') || '';
        lastChatPersistenceSig = '';
        renderChatPersistenceUI(lastState);
      };
    });
  }

  function renderChatPersistenceUI(st) {
    const cp = (st && st.chatPersistence) || null;
    const rollbacks = (cp && Array.isArray(cp.rollbacks)) ? cp.rollbacks : [];
    const visibleRollbacks = rollbacks.filter((rb) => rb && !rb.autoReplaying);
    const unpersisted = (cp && Array.isArray(cp.unpersisted)) ? cp.unpersisted : [];
    const walFailedUnpersisted = unpersisted.filter((u) => u && u.walFailed === true);
    const arayaRec = (cp && Array.isArray(cp.arayaRecoverable)) ? cp.arayaRecoverable : [];
    const lastAutoSynced = (cp && cp.lastAutoSynced && typeof cp.lastAutoSynced === 'object') ? cp.lastAutoSynced : null;
    const showLastAutoSynced = Boolean(lastAutoSynced && lastAutoSynced.at && (Date.now() - Number(lastAutoSynced.at)) < 3600000);
    const snap = (st && st.snapshot) || {};
    const curChaId = String((snap.charContext && snap.charContext.charId) || '');
    const unpersistedSig = walFailedUnpersisted.map((u) => u.chaId + ':' + (u.chatId || '') + ':' + u.messageCount).join(',');
    const sig = JSON.stringify([visibleRollbacks, unpersisted, arayaRec, showLastAutoSynced ? lastAutoSynced.at : 0, curChaId, unpersistedBannerSnoozeSig, snap.charIndex]);
    if (sig === lastChatPersistenceSig) return;
    lastChatPersistenceSig = sig;

    const bannerEl = document.getElementById('chatSyncBanner');
    if (bannerEl) {
      const hasRollback = visibleRollbacks.length > 0;
      const showUnpersisted = walFailedUnpersisted.length > 0 && unpersistedSig !== unpersistedBannerSnoozeSig;
      if (!hasRollback && !showUnpersisted) {
        bannerEl.style.display = 'none';
        bannerEl.innerHTML = '';
        bannerEl.classList.remove('is-rollback');
      } else {
        const rows = [];
        for (const rb of visibleRollbacks) {
          const bannerLabel = rb.missingChat
            ? '<b>🚨 분기/채팅방 유실 감지:</b> ' + esc(rb.charName || '봇') + ' (' + esc(rb.chatName || '') + ') — PC 목록에 없음 / 백업 ' + rb.journalMsgCount + '개'
            : '<b>🚨 채팅 롤백 감지:</b> ' + esc(rb.charName || '봇') + ' (' + esc(rb.chatName || '') + ') — PC ' + rb.pcMsgCount + '개 vs 백업 ' + rb.journalMsgCount + '개 (누락 ' + rb.missingMessages + '개)';
          rows.push(
            '<div class="rs-sync-banner-row">' +
              '<div class="rs-sync-banner-msg">' + bannerLabel + '</div>' +
              '<div class="rs-sync-banner-actions">' +
                '<button type="button" class="btn sm" data-cp-restore="' + esc(rb.key) + '">백업 복구</button>' +
                '<button type="button" class="pill" style="min-height:28px; padding:0 9px; font-size:11.5px;" data-cp-dismiss="' + esc(rb.key) + '">무시</button>' +
              '</div>' +
            '</div>'
          );
        }
        if (showUnpersisted) {
          const names = walFailedUnpersisted.map((u) => esc(u.charName || u.chaId)).join(', ');
          rows.push(
            '<div class="rs-sync-banner-row">' +
              '<div class="rs-sync-banner-msg"><b>💾 PC 디스크 미반영 (WAL 오류):</b> ' + names + ' — RisuAI 저장소 쓰기에 실패했습니다. 새로고침/종료 전 PC RisuAI에서 해당 봇을 1회 열어주세요.</div>' +
              '<div class="rs-sync-banner-actions">' +
                '<button type="button" class="pill" style="min-height:28px; padding:0 9px; font-size:11.5px;" data-cp-snooze="' + esc(unpersistedSig) + '">닫기</button>' +
              '</div>' +
            '</div>'
          );
        }
        bannerEl.classList.toggle('is-rollback', hasRollback);
        bannerEl.innerHTML = rows.join('');
        bannerEl.style.display = 'flex';
        wireChatPersistenceButtons(bannerEl);
      }
    }

    const badgeEl = document.getElementById('chatPersistBadge');
    const bodyEl = document.getElementById('chatPersistBody');
    if (badgeEl && bodyEl) {
      if (visibleRollbacks.length || arayaRec.length) {
        badgeEl.textContent = '복구 필요 ' + (visibleRollbacks.length + arayaRec.length) + '건';
        badgeEl.style.color = 'var(--danger)';
      } else if (walFailedUnpersisted.length) {
        badgeEl.textContent = '저장 오류 ' + walFailedUnpersisted.length + '봇';
        badgeEl.style.color = '#d97706';
      } else if (unpersisted.length) {
        badgeEl.textContent = '자동 보호 중 ' + unpersisted.length + '봇';
        badgeEl.style.color = '#0f766e';
      } else {
        badgeEl.textContent = '정상';
        badgeEl.style.color = '';
      }

      const items = [];
      if (showLastAutoSynced) {
        items.push(
          '<div class="rs-sync-item">' +
            '<div style="min-width:0; flex:1 1 200px;"><b>✅ 최근 자동 복구: ' + esc(lastAutoSynced.charName || '봇') + '</b> · ' + esc(lastAutoSynced.chatName || '') + '<br><span style="color:var(--sub); font-size:11.5px;">메시지 ' + Number(lastAutoSynced.restoredMessages || 0) + '개가 PC 재연결 시 자동으로 복원되었습니다.</span></div>' +
          '</div>'
        );
      }
      for (const rb of visibleRollbacks) {
        const itemTitle = rb.missingChat
          ? '<b>🚨 분기/채팅방 유실: ' + esc(rb.charName || '봇') + '</b> · ' + esc(rb.chatName || '')
          : '<b>🚨 롤백: ' + esc(rb.charName || '봇') + '</b> · ' + esc(rb.chatName || '');
        const itemSub = rb.missingChat
          ? 'PC 채팅 목록에 없음 / 백업 저널 ' + rb.journalMsgCount + '개 (복구 시 새 채팅방으로 재등록)'
          : 'PC ' + rb.pcMsgCount + '개 / 백업 저널 ' + rb.journalMsgCount + '개 (누락 ' + rb.missingMessages + '개)';
        items.push(
          '<div class="rs-sync-item is-danger">' +
            '<div style="min-width:0; flex:1 1 200px;">' + itemTitle + '<br><span style="color:var(--sub); font-size:11.5px;">' + itemSub + '</span></div>' +
            '<div style="display:flex; gap:6px;">' +
              '<button type="button" class="btn sm" data-cp-restore="' + esc(rb.key) + '">🔄 백업 복구</button>' +
              '<button type="button" class="btn sec sm" data-cp-dismiss="' + esc(rb.key) + '">무시</button>' +
            '</div>' +
          '</div>'
        );
      }
      for (const ar of arayaRec) {
        items.push(
          '<div class="rs-sync-item is-danger">' +
            '<div style="min-width:0; flex:1 1 200px;"><b>🩹 ARAYA 복구 가능: ' + esc(ar.label) + '</b><br><span style="color:var(--sub); font-size:11.5px;">턴 ' + (ar.firstRecoverableTurnIdx + 1) + '~' + (ar.lastRecoverableTurnIdx + 1) + ' (' + ar.recoverableTurnCount + '턴)</span></div>' +
            '<div style="display:flex; gap:6px;">' +
              '<button type="button" class="btn sm" data-cp-araya="' + esc(ar.arayaChatKey) + '" data-cp-char="' + ar.matchedCharIndex + '" data-cp-chat="' + ar.matchedChatIndex + '">🩹 ARAYA 유실 턴 복구</button>' +
              '<button type="button" class="btn sec sm" data-cp-araya-dismiss="' + esc(ar.arayaChatKey) + '">무시</button>' +
            '</div>' +
          '</div>'
        );
      }
      for (const u of unpersisted) {
        if (u && u.walFailed) {
          items.push(
            '<div class="rs-sync-item is-warn">' +
              '<div style="min-width:0; flex:1 1 200px;"><b>💾 PC 디스크 미반영 (WAL 오류): ' + esc(u.charName || u.chaId) + '</b><br><span style="color:var(--sub); font-size:11.5px;">' + esc(u.chatName || '') + ' · 메시지 ' + u.messageCount + '개 (' + u.turnCount + '턴) — PC에서 이 봇을 1회 열면 디스크 저장됨</span></div>' +
            '</div>'
          );
        } else {
          items.push(
            '<div class="rs-sync-item">' +
              '<div style="min-width:0; flex:1 1 200px;"><b>🛡️ 자동 영구 동기화 보호 중: ' + esc(u.charName || u.chaId) + '</b><br><span style="color:var(--sub); font-size:11.5px;">' + esc(u.chatName || '') + ' · 메시지 ' + u.messageCount + '개 (' + u.turnCount + '턴) · RisuAI 저장소 + 중계 저널 이중 보호 중 · PC 재시작 시 자동 복구되며, PC에서 봇을 열면 database.bin에 자동 병합됩니다.</span></div>' +
            '</div>'
          );
        }
      }
      bodyEl.innerHTML = items.length ? items.join('') : '<div style="color:var(--sub); font-size:12.5px;">PC 디스크 미반영 내역이나 롤백 감지가 없습니다.</div>';
      wireChatPersistenceButtons(bodyEl);
    }
  }

  function mergeNextPluginFloatingUi(nextFloating) {
    if (!nextFloating || typeof nextFloating !== 'object') {
      return latestPluginFloatingUi;
    }
    const modalOpenNow = typeof isPluginFloatingModalOpen === 'function' && isPluginFloatingModalOpen();
    const prevWidgets = (latestPluginFloatingUi && Array.isArray(latestPluginFloatingUi.rootWidgets))
      ? latestPluginFloatingUi.rootWidgets
      : [];
    const nextWidgets = Array.isArray(nextFloating.rootWidgets) ? nextFloating.rootWidgets : [];
    const nextBtns = Array.isArray(nextFloating.buttons) ? nextFloating.buttons : [];
    const preservedIdleWidgets = (!nextWidgets.length && prevWidgets.length && nextBtns.length && (modalOpenNow || uiPref.floatingOnChat))
      ? prevWidgets.filter((w) => w && w.fromIdleInclude)
      : [];
    if (preservedIdleWidgets.length) {
      return {
        ...nextFloating,
        rootWidgets: preservedIdleWidgets,
        rev: (latestPluginFloatingUi && latestPluginFloatingUi.rev) || nextFloating.rev,
      };
    }
    return nextFloating;
  }

  function applyState(st) {
    lastState = st;
    if (st.runtimeActivity) renderHdrActivity(st.runtimeActivity);
    if (st.pluginFloatingUi) {
      const modalOpenNow = typeof isPluginFloatingModalOpen === 'function' && isPluginFloatingModalOpen();
      latestPluginFloatingUi = mergeNextPluginFloatingUi(st.pluginFloatingUi);
      if (typeof renderRsMiniBar === 'function') renderRsMiniBar(false);
      if (modalOpenNow) {
        renderPluginFloatingModal(false);
      }
      if (typeof renderChatFloatingControls === 'function') renderChatFloatingControls(false);
      if (typeof syncPluginContainers === 'function') syncPluginContainers(st.pluginFloatingUi.containers);
    }
    const snap = st.snapshot || {};
    if (pendingTargetSwitch) {
      const matchedTarget = snap && Number(snap.charIndex) === pendingTargetSwitch.charIndex && Number(snap.chatIndex) === pendingTargetSwitch.chatIndex;
      if (matchedTarget || (Date.now() - pendingTargetSwitch.at > 10000)) {
        clearPendingTargetSwitch();
      }
    }
    syncPluginSurfaceStyles(snap.pluginSurfaceStyles || []);
    syncLeaveHudVisibility(snap);
    const pcDotEl = document.getElementById('pcDot');
    const nextDotCls = 'dot' + (st.pcConnected ? ' on' : '');
    if (pcDotEl && pcDotEl.className !== nextDotCls) pcDotEl.className = nextDotCls;
    const hdrAvEl = document.getElementById('hdrAvatar');
    if (hdrAvEl) {
      const chars = (st.catalog && Array.isArray(st.catalog.characters)) ? st.catalog.characters : [];
      const curCharObj = (typeof snap.charIndex === 'number' && snap.charIndex >= 0)
        ? (chars.find((c) => c && c.index === snap.charIndex) || chars[snap.charIndex] || null)
        : null;
      if (curCharObj && uiPref.assetMode !== 'hide') {
        const chaId = String(curCharObj.chaId || curCharObj.index);
        const ov = st.botThumbs && st.botThumbs[chaId];
        const avSig = chaId + ':' + (ov ? ov.v : (curCharObj.image || '0')) + ':' + uiPref.assetMode + ':' + displayBotName(curCharObj.name);
        if (avSig !== lastHdrAvatarSig) {
          lastHdrAvatarSig = avSig;
          hdrAvEl.innerHTML = botThumbHtml(curCharObj, 'xs');
        }
        hdrAvEl.style.display = 'block';
      } else {
        lastHdrAvatarSig = '';
        hdrAvEl.innerHTML = '';
        hdrAvEl.style.display = 'none';
      }
    }
    const hdrCharEl = document.getElementById('hdrChar');
    const nextHdrChar = displayBotName(snap.charName || 'PC 연결 대기');
    if (hdrCharEl && hdrCharEl.textContent !== nextHdrChar) hdrCharEl.textContent = nextHdrChar;
    const modeTag = snap.isPcActive ? 'PC 활성' : '원격 라우팅';
    const isBusy = Boolean(st.generating || st.directGenerating);
    if (isBusy) {
      localRequestPending = false;
      if (localRequestTimer) { clearTimeout(localRequestTimer); localRequestTimer = null; }
    }
    if ('liveGeneration' in st && !activityAbortCtrl) {
      lastActivityPayload.generation = st.liveGeneration || null;
    }
    if (st.runtimeActivity && (!activityAbortCtrl || !lastActivityPayload.active.length)) {
      renderHdrActivity(st.runtimeActivity);
    } else {
      renderLiveGenBar();
      syncLiveGenTicker();
    }
    const hasRichLiveIndicator = Boolean(
      (lastActivityPayload.active && lastActivityPayload.active.length) ||
      lastActivityPayload.generation
    );
    const genTag = (isBusy && !hasRichLiveIndicator) ? ' · ✨ 생성 중...' : '';
    const hdrSubEl = document.getElementById('hdrSub');
    const nextHdrSub = (uiPref.assetMode === 'hide' ? '대화' : (snap.chatName || '채팅방')) + ' · ' + modeTag + genTag;
    if (hdrSubEl && hdrSubEl.textContent !== nextHdrSub) hdrSubEl.textContent = nextHdrSub;
    document.querySelector('.tab-btn[data-tab="modules"]').classList.toggle('has-update', Boolean(st.updateAvailable));
    const updPluginEl = document.getElementById('updPlugin');
    if (st.pluginVersion && updPluginEl) {
      const nextUpdVer = 'v' + st.pluginVersion;
      if (updPluginEl.textContent !== nextUpdVer) updPluginEl.textContent = nextUpdVer;
    }
    if (st.lastDirectError && st.lastDirectError.at && st.lastDirectError.at > lastDirectErrAt) {
      lastDirectErrAt = st.lastDirectError.at;
      localRequestPending = false;
      pendingReplyTarget = null;
      if (localRequestTimer) { clearTimeout(localRequestTimer); localRequestTimer = null; }
      toast('응답 오류: ' + (st.lastDirectError.message || '실패'));
    }
    if (awaitingCancelRunId && st.lastDirectRun && st.lastDirectRun.id === awaitingCancelRunId) {
      if (st.lastDirectRun.outcome === 'cancelled') {
        onReplyRequestCancelled(st.lastDirectRun.kind);
      } else {
        awaitingCancelRunId = '';
        lastSentInput = null;
        if (st.lastDirectRun.outcome === 'done') toast('취소가 늦어 응답이 이미 저장되었습니다. 필요하면 삭제나 ⏪ 롤백을 사용하세요.');
      }
    }
    if (st.lastTriggerEvent && st.lastTriggerEvent.id && st.lastTriggerEvent.id !== lastHandledTriggerEventId) {
      markTriggerEventHandled(st.lastTriggerEvent.id);
      const tev = st.lastTriggerEvent;
      const isStaleEvent = Boolean(tev.at && (Date.now() - Number(tev.at) > 120000));
      if (!isStaleEvent) {
        if (tev.kind === 'error') {
          localRequestPending = false;
          pendingReplyTarget = null;
          if (localRequestTimer) { clearTimeout(localRequestTimer); localRequestTimer = null; }
        }
        if (tev.kind === 'prompt_select' || tev.kind === 'prompt_input' || tev.kind === 'notice' || tev.kind === 'alert_error') showTriggerModal(tev);
        else if (tev.kind === 'error') toast('⚠️ ' + (tev.message || '트리거 오류'));
      }
    }
    syncComposerBusy(Boolean(isBusy || localRequestPending));

    try { if (typeof updateOocHeaderBadge === 'function') updateOocHeaderBadge(st.oocSummary || null); } catch (_) {}
    if (st.lastOocEvent && st.lastOocEvent.id && st.lastOocEvent.id !== lastHandledOocEventId) {
      lastHandledOocEventId = st.lastOocEvent.id;
      const isFreshOoc = Boolean(st.lastOocEvent.at && (Date.now() - Number(st.lastOocEvent.at) < 120000));
      if (isFreshOoc) {
        if (typeof oocDrawerState !== 'undefined' && oocDrawerState.open && typeof refreshOocDrawerData === 'function') {
          refreshOocDrawerData();
        } else if (st.lastOocEvent.source === 'main_ooc') {
          toast('🍃 OOC 응답이 채팅방 OOC 보관함에 저장되었습니다.');
        }
      }
    }

    try { renderChatPersistenceUI(st); }
    catch (err) { console.error('[RisuMote UI] chat persistence render failed:', err); }

    try { syncBotBackground(snap.backgroundHtml || '', snap.assetMap || {}, st.snapshotVersion); }
    catch (err) { console.error('[RisuMote UI] background render failed:', err); }

    const msgs = snap.messages || [];
    if (pendingReplyTarget) {
      const chatKey = snap.charIndex + ':' + snap.chatIndex;
      if (Date.now() - pendingReplyTarget.at > 300000 || chatKey !== pendingReplyTarget.chatKey) {
        pendingReplyTarget = null;
      } else {
        const latestChar = getLatestCharMsgInfo(msgs);
        if (
          latestChar.index > pendingReplyTarget.prevLastCharIndex ||
          (latestChar.index >= 0 && latestChar.index === pendingReplyTarget.prevLastCharIndex && latestChar.digest !== pendingReplyTarget.prevLastCharDigest)
        ) {
          pendingReplyTarget = null;
          bookAnchorMode = 'last-user';
          bookSpreadIdx = -1;
          bookDesiredSpreadIdx = -1;
          pendingScrollToLastUser = true;
        }
      }
    }
    if (currentTab === 'chat') {
      syncChatRender(st);
    }
    if (currentTab === 'home') {
      if (typeof renderHome === 'function') renderHome();
      renderBots();
    }
    if (currentTab === 'modules') renderModules();
    if (pluginGuiState && pluginGuiState.open) {
      const guiNotifyKey = String(st.snapshotVersion ?? 0) + ':' + (isBusy ? '1' : '0');
      if (guiNotifyKey !== pluginGuiState.lastNotifyKey) {
        pluginGuiState.lastNotifyKey = guiNotifyKey;
        const guiFrame = document.getElementById('pluginGuiFrame');
        if (guiFrame && guiFrame.contentWindow) {
          guiFrame.contentWindow.postMessage({
            __rsGuiChatChanged: 1,
            payload: {
              charIndex: snap.charIndex,
              chatIndex: snap.chatIndex,
              snapshotVersion: st.snapshotVersion ?? 0,
              generating: isBusy,
            },
          }, '*');
        }
        if (pluginGuiState.pluginName && typeof loadPluginGuiRecall === 'function') {
          void loadPluginGuiRecall(pluginGuiState.pluginName);
        }
      }
    }
  }

