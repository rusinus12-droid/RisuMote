// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
  // ===== Plugin container view =====
  // RisuAI shows a plugin's own iframe when the plugin calls showContainer(): for example
  // Asset Maid's full-screen image viewer after a chat illustration is clicked. Here the
  // backend VM keeps running that plugin (single instance, same state as the chat surface);
  // this view mirrors its container DOM full screen and forwards clicks, inputs and keys.
  const pluginContainerState = {
    open: false,
    pluginName: '',
    loading: false,
    pollTimer: null,
    pollBusy: false,
    eventChain: Promise.resolve(),
    eventsInFlight: 0,
    lastSeenSeq: Object.create(null),
    seqInit: false,
    view: newLiveGuiView(),
  };
  const pluginContainerViewerCache = new Map(); // 'plugin|theme' -> { srcdoc }

  function postToPluginContainerFrame(res, emptyMessage) {
    const frame = document.getElementById('pluginContainerFrame');
    if (!frame || !frame.contentWindow || !res) return;
    frame.contentWindow.postMessage({
      __rsLiveGuiRender: 1,
      styles: res.styles || [],
      stylesUnchanged: Boolean(res.stylesUnchanged),
      html: res.html || '',
      rootAttrs: res.rootAttrs || null,
      emptyMessage: emptyMessage || '',
    }, '*');
    const loadingEl = document.getElementById('pluginContainerLoading');
    if (loadingEl && (res.html || emptyMessage)) loadingEl.style.display = 'none';
  }

  function applyPluginContainerResponse(pluginName, res) {
    if (res && Array.isArray(res.hostRequests) && res.hostRequests.length) processLiveGuiHostRequests(res.hostRequests);
    if (!pluginContainerState.open || pluginContainerState.pluginName !== pluginName || !res) return;
    if (!takeLiveGuiResponse(pluginContainerState.view, res)) return;
    if (res.closed) {
      // The plugin hid its own container (e.g. its close button called hideContainer()).
      closePluginContainerView();
      return;
    }
    if (res.unchanged) return;
    postToPluginContainerFrame(res, '');
    noteLiveGuiRendered(pluginContainerState.view, res);
  }

  function stopPluginContainerPoll() {
    if (pluginContainerState.pollTimer) clearInterval(pluginContainerState.pollTimer);
    pluginContainerState.pollTimer = null;
  }

  function startPluginContainerPoll() {
    stopPluginContainerPoll();
    pluginContainerState.pollTimer = setInterval(async () => {
      if (!pluginContainerState.open || pluginContainerState.pollBusy || pluginContainerState.eventsInFlight > 0) return;
      if (document.visibilityState === 'hidden') return;
      const pluginName = pluginContainerState.pluginName;
      const view = pluginContainerState.view;
      pluginContainerState.pollBusy = true;
      try {
        const res = await api('/api/plugins/live-gui-poll', {
          method: 'POST',
          body: JSON.stringify({ pluginName, rev: view.rev, stylesRev: view.stylesRev }),
        });
        if (pluginContainerState.eventsInFlight === 0) applyPluginContainerResponse(pluginName, res);
      } catch (_) {
      } finally {
        pluginContainerState.pollBusy = false;
      }
    }, 700);
  }

  async function openPluginContainerView(pluginName) {
    if (!pluginName) return;
    if (pluginGuiState.open && pluginGuiState.pluginName === pluginName) closePluginGuiModal();
    const modal = document.getElementById('pluginContainerModal');
    if (!modal) return;
    const reuseFrame = pluginContainerState.open && pluginContainerState.pluginName === pluginName && document.getElementById('pluginContainerFrame');
    pluginContainerState.open = true;
    pluginContainerState.pluginName = pluginName;
    pluginContainerState.lastSeenSeq[pluginName] = Math.max(pluginContainerState.lastSeenSeq[pluginName] || 0, 0);
    if (!reuseFrame) {
      pluginContainerState.view = newLiveGuiView();
      const plg = backendPluginsCache.find((p) => p && p.name === pluginName);
      const label = (plg && plg.displayName) || pluginName;
      modal.innerHTML =
        '<div class="plg-ctr-shell">' +
          '<iframe id="pluginContainerFrame" title="' + esc(label) + '" allowtransparency="true" sandbox="allow-scripts allow-forms allow-modals allow-popups"></iframe>' +
          '<div id="pluginContainerLoading" class="plg-ctr-loading"><span>' + esc(label) + ' 화면을 여는 중...</span></div>' +
          '<button type="button" class="plg-ctr-close" data-plg-ctr-close="1" aria-label="플러그인 화면 닫기" title="닫기">✕</button>' +
        '</div>';
      modal.style.display = 'block';
      document.body.classList.add('plg-ctr-open');
      const frame = document.getElementById('pluginContainerFrame');
      try {
        const parentScheme = String(getComputedStyle(document.documentElement).colorScheme || '').includes('dark') ? 'dark' : 'light';
        const viewerKey = pluginName + '|' + parentScheme + '|transparent';
        let viewerRes = pluginContainerViewerCache.get(viewerKey);
        if (!viewerRes) {
          viewerRes = await api('/api/plugins/live-gui-srcdoc?name=' + encodeURIComponent(pluginName) + '&theme=' + parentScheme + '&transparent=1');
          if (viewerRes && viewerRes.srcdoc) pluginContainerViewerCache.set(viewerKey, viewerRes);
        }
        if (!pluginContainerState.open || pluginContainerState.pluginName !== pluginName) return;
        if (frame && viewerRes && viewerRes.srcdoc) {
          await new Promise((resolve) => {
            let done = false;
            const finish = () => { if (!done) { done = true; resolve(); } };
            frame.addEventListener('load', () => setTimeout(finish, 40), { once: true });
            setTimeout(finish, 1500);
            frame.srcdoc = viewerRes.srcdoc;
          });
        }
      } catch (e) {
        toast('플러그인 화면 열기 실패: ' + (e && e.message ? e.message : '오류'));
        closePluginContainerView();
        return;
      }
    }
    if (!pluginContainerState.open || pluginContainerState.pluginName !== pluginName) return;
    try {
      const openRes = await api('/api/plugins/live-gui-open', {
        method: 'POST',
        body: JSON.stringify({ pluginName, attach: true }),
      });
      if (!pluginContainerState.open || pluginContainerState.pluginName !== pluginName) return;
      if (openRes && typeof openRes.openSeq === 'number') {
        pluginContainerState.lastSeenSeq[pluginName] = Math.max(pluginContainerState.lastSeenSeq[pluginName] || 0, openRes.openSeq);
      }
      if (openRes && openRes.closed) {
        closePluginContainerView();
        return;
      }
      if (openRes && Array.isArray(openRes.diagnostics) && openRes.diagnostics.length) {
        console.warn('[PluginContainer:' + pluginName + ']', openRes.diagnostics);
      }
      processLiveGuiHostRequests(openRes && openRes.hostRequests);
      if (openRes && takeLiveGuiResponse(pluginContainerState.view, openRes)) {
        postToPluginContainerFrame(openRes, openRes.hasContent ? '' : '플러그인 화면을 준비하는 중입니다...');
        noteLiveGuiRendered(pluginContainerState.view, openRes);
      }
      startPluginContainerPoll();
    } catch (e) {
      toast('플러그인 화면 열기 실패: ' + (e && e.message ? e.message : '오류'));
      closePluginContainerView();
    }
  }

  function closePluginContainerView() {
    const pluginName = pluginContainerState.pluginName;
    const wasOpen = pluginContainerState.open;
    pluginContainerState.open = false;
    pluginContainerState.pluginName = '';
    stopPluginContainerPoll();
    const modal = document.getElementById('pluginContainerModal');
    if (modal) {
      modal.style.display = 'none';
      modal.innerHTML = '';
    }
    document.body.classList.remove('plg-ctr-open');
    if (!wasOpen || !pluginName) return;
    void api('/api/plugins/live-gui-close', {
      method: 'POST',
      // Lets the backend ask the plugin to close itself (Escape, then its own close control)
      // if it is still open; a no-op when the plugin already called hideContainer().
      body: JSON.stringify({ pluginName }),
    }).then((res) => {
      if (res && res.pluginFloatingUi) {
        latestPluginFloatingUi = mergeNextPluginFloatingUi(res.pluginFloatingUi);
        if (typeof renderRsMiniBar === 'function') renderRsMiniBar(false);
        if (typeof renderChatFloatingControls === 'function') renderChatFloatingControls(true);
      }
    }).catch(() => {}).finally(() => {
      setTimeout(pollState, 150);
    });
  }

  function syncPluginContainers(list) {
    const arr = Array.isArray(list) ? list : [];
    if (!pluginContainerState.seqInit) {
      pluginContainerState.seqInit = true;
      for (const c of arr) {
        if (c && c.pluginName) pluginContainerState.lastSeenSeq[c.pluginName] = Number(c.openSeq) || 0;
      }
      return;
    }
    for (const c of arr) {
      if (!c || !c.pluginName) continue;
      const seq = Number(c.openSeq) || 0;
      const prev = pluginContainerState.lastSeenSeq[c.pluginName] || 0;
      pluginContainerState.lastSeenSeq[c.pluginName] = Math.max(prev, seq);
      if (seq <= prev) continue;
      if (!c.attached && c.entryId) continue;
      if (pluginContainerState.open) continue;
      if (pluginGuiState.open && pluginGuiState.pluginName === c.pluginName) continue;
      void openPluginContainerView(c.pluginName);
    }
  }

  window.addEventListener('message', (ev) => {
    const frame = document.getElementById('pluginContainerFrame');
    if (!frame || !frame.contentWindow || ev.source !== frame.contentWindow) return;
    const ld = ev.data;
    if (ld && typeof ld === 'object' && ld.__rsLiveGuiAsset === 1) {
      void serveLiveGuiAsset(frame, ld);
      return;
    }
    if (!ld || typeof ld !== 'object' || ld.__rsLiveGuiEvent !== 1) return;
    if (!(ld.nodeId || ld.eventType === 'keydown')) return;
    const pluginName = pluginContainerState.pluginName;
    if (!pluginName) return;
    pluginContainerState.eventsInFlight += 1;
    pluginContainerState.eventChain = pluginContainerState.eventChain.then(async () => {
      const ctrl = typeof AbortController === 'function' ? new AbortController() : null;
      const reqTimer = ctrl ? setTimeout(() => { try { ctrl.abort(); } catch (_) {} }, 12000) : null;
      try {
        const res = await api('/api/plugins/live-gui-event', {
          method: 'POST',
          ...(ctrl ? { signal: ctrl.signal } : {}),
          body: JSON.stringify(buildLiveGuiEventBody(pluginName, ld)),
        });
        if (res && Array.isArray(res.diagnostics) && res.diagnostics.length) {
          console.warn('[PluginContainer:' + pluginName + ']', res.diagnostics);
        }
        applyPluginContainerResponse(pluginName, res);
      } catch (err) {
        const msg = (err && err.name === 'AbortError') ? '요청 시간 초과(12s)' : (err && err.message ? err.message : '오류');
        toast('플러그인 화면 이벤트 오류: ' + msg);
      } finally {
        if (reqTimer) clearTimeout(reqTimer);
        pluginContainerState.eventsInFlight = Math.max(0, pluginContainerState.eventsInFlight - 1);
      }
    });
  });

  {
    const ctrModalEl = document.getElementById('pluginContainerModal');
    if (ctrModalEl) {
      ctrModalEl.addEventListener('click', (e) => {
        if (e.target && e.target.closest && e.target.closest('[data-plg-ctr-close]')) {
          closePluginContainerView();
        }
      });
    }
    document.addEventListener('keydown', (e) => {
      if (e.key === 'Escape' && pluginContainerState.open) {
        e.preventDefault();
        closePluginContainerView();
      }
    });
  }

  let liveGuiReadyResolver = null;
  let liveGuiEventChain = Promise.resolve();

  function closePluginGuiModal() {
    stopPluginGuiLivePoll();
    const closingPlugin = pluginGuiState.pluginName;
    if (pluginGuiState.liveOpened && closingPlugin) {
      void api('/api/plugins/live-gui-close', {
        method: 'POST',
        body: JSON.stringify({ pluginName: closingPlugin }),
      }).then((res) => {
        if (res && res.pluginFloatingUi) {
          latestPluginFloatingUi = mergeNextPluginFloatingUi(res.pluginFloatingUi);
          if (typeof renderRsMiniBar === 'function') renderRsMiniBar(false);
          if (typeof renderChatFloatingControls === 'function') renderChatFloatingControls(true);
        }
      }).catch(() => {});
    }
    if (closingPlugin && latestPluginFloatingUi && Array.isArray(latestPluginFloatingUi.rootWidgets)) {
      const nextRw = latestPluginFloatingUi.rootWidgets.filter((w) => !(w && w.pluginName === closingPlugin && !w.fromIdleInclude));
      if (nextRw.length !== latestPluginFloatingUi.rootWidgets.length) {
        latestPluginFloatingUi = { ...latestPluginFloatingUi, rootWidgets: nextRw };
        if (typeof renderChatFloatingControls === 'function') renderChatFloatingControls(true);
      }
    }
    pluginGuiState.open = false;
    pluginGuiState.pluginName = '';
    pluginGuiState.uiItems = [];
    pluginGuiState.viewMode = 'gui';
    pluginGuiState.liveOpened = false;
    pluginGuiState.liveViewerPlugin = '';
    pluginGuiState.liveShown = false;
    pluginGuiState.recallData = null;
    pluginGuiState.selectedRecallIdx = 0;
    pluginGuiState.selectedRecallId = 0;
    pluginGuiState.bannerDismissed = false;
    pluginGuiState.lastOpenError = '';
    liveGuiReadyResolver = null;
    const modal = document.getElementById('pluginGuiModal');
    if (modal) {
      modal.style.display = 'none';
      modal.innerHTML = '';
    }
    if (closingPlugin === 'maru-provider-hub' && typeof loadRouterConfig === 'function') {
      const refreshMaru = () => void loadRouterConfig().then(() => {
        if (typeof renderHome === 'function') renderHome(true);
      }).catch(() => {});
      refreshMaru();
      setTimeout(refreshMaru, 450);
    }
  }

  function renderPluginGuiEntriesBar() {
    const barEl = document.getElementById('pluginGuiEntriesBar');
    if (!barEl) return;
    const rawItems = Array.isArray(pluginGuiState.uiItems) ? pluginGuiState.uiItems : [];
    const activeTarget = String(pluginGuiState.entryId || '');
    const byLabel = new Map();
    const dedupItems = [];
    for (const u of rawItems) {
      if (!u) continue;
      const rawLabel = String(u.name || u.id || 'GUI').trim();
      const key = rawLabel.toLowerCase();
      const isCurActive = Boolean(activeTarget && (u.id === activeTarget || u.name === activeTarget));
      const rank = (u.kind === 'setting' ? 2 : 0) + (isCurActive ? 4 : 0);
      const prev = byLabel.get(key);
      if (!prev) {
        const rec = { item: u, rank, idx: dedupItems.length };
        byLabel.set(key, rec);
        dedupItems.push(u);
      } else if (rank > prev.rank) {
        prev.item = u;
        prev.rank = rank;
        dedupItems[prev.idx] = u;
      }
    }
    if (dedupItems.length <= 1) {
      barEl.style.display = 'none';
      barEl.innerHTML = '';
      return;
    }
    barEl.innerHTML = dedupItems.map((u) => {
      const val = String((u && (u.id || u.name)) || '');
      const label = String((u && (u.name || u.id)) || 'GUI');
      const iconPrefix = (u && u.kind === 'setting') ? '⚙️ ' : '✨ ';
      const isActive = Boolean(activeTarget && u && (u.id === activeTarget || u.name === activeTarget));
      return '<button type="button" class="pill' + (isActive ? ' active' : '') + '" data-plg-gui-entry="' + esc(val) + '">' + esc(iconPrefix + label) + '</button>';
    }).join('');
    barEl.style.display = 'flex';
  }

  function extractLiveGuiErrorDiag(res) {
    if (!res || typeof res !== 'object') return '';
    if (res.error && String(res.error).trim()) return String(res.error).trim();
    const diags = Array.isArray(res.diagnostics) ? res.diagnostics : [];
    for (const d of diags) {
      const s = String(d || '').trim();
      if (s.startsWith('[error]')) return s;
    }
    return '';
  }

  function applyPluginGuiLiveResponse(pluginName, res) {
    if (!res) return;
    if (Array.isArray(res.hostRequests) && res.hostRequests.length) processLiveGuiHostRequests(res.hostRequests);
    if (res.hasContent) {
      pluginGuiState.lastOpenError = '';
    } else {
      const errDiag = extractLiveGuiErrorDiag(res);
      if (errDiag) pluginGuiState.lastOpenError = '라이브 GUI 오류: ' + errDiag;
    }
    if (!pluginGuiState.open || pluginGuiState.pluginName !== pluginName || pluginGuiState.viewMode !== 'live') return;
    if (!takeLiveGuiResponse(pluginGuiState.liveView, res)) return;
    if (res.hiddenByPlugin === false) pluginGuiState.liveShown = true;
    if (res.hiddenByPlugin && pluginGuiState.liveShown) {
      // The plugin's own close button called hideContainer(): RisuAI's screen would be gone too.
      closePluginGuiModal();
      return;
    }
    if (res.unchanged) return;
    const liveFrame = document.getElementById('pluginGuiLiveFrame');
    if (!liveFrame || !liveFrame.contentWindow) return;
    noteLiveGuiRendered(pluginGuiState.liveView, res);
    liveFrame.contentWindow.postMessage({
      __rsLiveGuiRender: 1,
      styles: res.styles || [],
      stylesUnchanged: Boolean(res.stylesUnchanged),
      html: res.html || '',
      rootAttrs: res.rootAttrs || null,
      emptyMessage: (res.closed && !res.html) ? (pluginGuiState.lastOpenError || '플러그인 GUI가 닫혔습니다.') : '',
    }, '*');
  }

  function stopPluginGuiLivePoll() {
    if (pluginGuiState.livePollTimer) clearInterval(pluginGuiState.livePollTimer);
    pluginGuiState.livePollTimer = null;
  }

  // The backend VM copy keeps working while its GUI is shown (hooks, IPC replies, timers),
  // so the live view follows its DOM instead of changing only after the user's own clicks.
  function startPluginGuiLivePoll() {
    stopPluginGuiLivePoll();
    pluginGuiState.livePollTimer = setInterval(async () => {
      if (!pluginGuiState.open || pluginGuiState.viewMode !== 'live' || !pluginGuiState.liveOpened) return;
      if (pluginGuiState.livePollBusy || pluginGuiState.liveEventsInFlight > 0) return;
      if (document.visibilityState === 'hidden') return;
      const pluginName = pluginGuiState.pluginName;
      const view = pluginGuiState.liveView;
      pluginGuiState.livePollBusy = true;
      try {
        const res = await api('/api/plugins/live-gui-poll', {
          method: 'POST',
          body: JSON.stringify({ pluginName, rev: view.rev, stylesRev: view.stylesRev }),
        });
        if (pluginGuiState.liveEventsInFlight === 0) applyPluginGuiLiveResponse(pluginName, res);
      } catch (_) {
      } finally {
        pluginGuiState.livePollBusy = false;
      }
    }, 800);
  }

  // Returns false when the backend could not open the plugin's live GUI (e.g. the plugin is
  // not running in the backend VM), so the caller can fall back to the browser GUI.
  async function openLivePluginGuiView(pluginName, entryId = '') {
    if (!pluginName) return false;
    pluginGuiState.viewMode = 'live';
    pluginGuiState.liveOpened = true;
    renderPluginGuiRecallUi();
    const liveFrame = document.getElementById('pluginGuiLiveFrame');
    if (!liveFrame) return false;
    try {
      if (pluginGuiState.liveViewerPlugin !== pluginName || !liveFrame.srcdoc) {
        const isNight = /night|midnight|dark|claude/i.test(uiPref.theme || '');
        const viewerRes = await api('/api/plugins/live-gui-srcdoc?name=' + encodeURIComponent(pluginName) + '&theme=' + (isNight ? 'dark' : 'light'));
        if (!pluginGuiState.open || pluginGuiState.pluginName !== pluginName) return;
        if (viewerRes && viewerRes.srcdoc) {
          const readyProm = new Promise((resolve) => {
            liveGuiReadyResolver = resolve;
            const onLoad = () => {
              liveFrame.removeEventListener('load', onLoad);
              setTimeout(resolve, 60);
            };
            liveFrame.addEventListener('load', onLoad);
            setTimeout(resolve, 1200);
          });
          liveFrame.srcdoc = viewerRes.srcdoc;
          pluginGuiState.liveView = newLiveGuiView();
          pluginGuiState.liveViewerPlugin = pluginName;
          await readyProm;
          liveGuiReadyResolver = null;
        }
      }
      if (!pluginGuiState.open || pluginGuiState.pluginName !== pluginName) return;
      pluginGuiState.lastOpenError = '';
      const openRes = await api('/api/plugins/live-gui-open', {
        method: 'POST',
        body: JSON.stringify({ pluginName, entryId: entryId || '' }),
      });
      if (!pluginGuiState.open || pluginGuiState.pluginName !== pluginName) return;
      if (Array.isArray(openRes && openRes.uiItems) && openRes.uiItems.length) {
        pluginGuiState.uiItems = openRes.uiItems;
      }
      if (openRes && openRes.entryId) {
        pluginGuiState.entryId = openRes.entryId;
      }
      renderPluginGuiEntriesBar();
      if (openRes && Array.isArray(openRes.diagnostics) && openRes.diagnostics.length) {
        console.warn('[LiveGUI:' + pluginName + ']', openRes.diagnostics.join('\n'), openRes.diagnostics);
      }
      const openErr = !(openRes && openRes.html) ? extractLiveGuiErrorDiag(openRes) : '';
      if (openErr) {
        pluginGuiState.lastOpenError = '라이브 GUI 오류: ' + openErr;
      }
      processLiveGuiHostRequests(openRes && openRes.hostRequests);
      pluginGuiState.liveShown = Boolean(openRes && openRes.hiddenByPlugin === false);
      startPluginGuiLivePoll();
      if (liveFrame.contentWindow && openRes && takeLiveGuiResponse(pluginGuiState.liveView, openRes)) {
        noteLiveGuiRendered(pluginGuiState.liveView, openRes);
        const defaultEmptyMsg = (openRes && openRes.closed)
          ? '이 메뉴에서는 백엔드 VM DOM 화면이 열리지 않았습니다. (상단 버튼으로 다른 메뉴를 선택하거나 브라우저 GUI로 전환해 주세요)'
          : '백엔드 VM 라이브 GUI를 불러오는 중...';
        liveFrame.contentWindow.postMessage({
          __rsLiveGuiRender: 1,
          styles: (openRes && openRes.styles) || [],
          stylesUnchanged: false,
          html: (openRes && openRes.html) || '',
          rootAttrs: (openRes && openRes.rootAttrs) || null,
          emptyMessage: openErr
            ? ('라이브 GUI 오류: ' + openErr)
            : defaultEmptyMsg,
        }, '*');
      }
      return true;
    } catch (e) {
      stopPluginGuiLivePoll();
      toast('라이브 GUI 열기 실패: ' + (e && e.message ? e.message : '오류'));
      return false;
    }
  }

  function enterPluginGuiRecallView() {
    if (pluginGuiState.viewMode !== 'recall') pluginGuiState.viewBeforeRecall = pluginGuiState.viewMode;
    stopPluginGuiLivePoll();
    pluginGuiState.viewMode = 'recall';
    renderPluginGuiRecallUi();
    void loadPluginGuiRecall(pluginGuiState.pluginName);
  }

  function leavePluginGuiRecallView() {
    if (pluginGuiState.viewBeforeRecall === 'gui' || !pluginGuiState.liveOpened) {
      void showBrowserPluginGui(pluginGuiState.pluginName, pluginGuiState.entryId);
      return;
    }
    pluginGuiState.viewMode = 'live';
    renderPluginGuiRecallUi();
    startPluginGuiLivePoll();
  }

  // Browser GUI: a second copy of the plugin booted in this page's sandboxed iframe. Only
  // loaded on demand; it does not see the backend copy's in-memory results.
  async function showBrowserPluginGui(pluginName, entryId = '') {
    stopPluginGuiLivePoll();
    pluginGuiState.viewMode = 'gui';
    renderPluginGuiRecallUi();
    const frame = document.getElementById('pluginGuiFrame');
    if (!frame || !pluginName) return;
    const wantKey = pluginName + '|' + (entryId || '');
    if (frame.srcdoc && pluginGuiState.browserLoadedKey === wantKey) return;
    try {
      const isNight = /night|midnight|dark|claude/i.test(uiPref.theme || '');
      const res = await api('/api/plugins/gui-srcdoc?name=' + encodeURIComponent(pluginName) + '&entryId=' + encodeURIComponent(entryId || '') + '&theme=' + (isNight ? 'dark' : 'light'));
      if (!pluginGuiState.open || pluginGuiState.pluginName !== pluginName) return;
      if (res && res.srcdoc) {
        frame.srcdoc = res.srcdoc;
        pluginGuiState.browserLoadedKey = wantKey;
      }
    } catch (e) {
      toast('플러그인 GUI 열기 실패: ' + (e && e.message ? e.message : '오류'));
    }
  }

  const PLG_GUI_SIZE_STORAGE_KEY = 'rs_plg_gui_size_v1';

  function loadPluginGuiSizePref() {
    try {
      const raw = localStorage.getItem(PLG_GUI_SIZE_STORAGE_KEY);
      if (raw) {
        const p = JSON.parse(raw);
        if (p && typeof p === 'object') {
          return {
            width: Number(p.width) || 0,
            height: Number(p.height) || 0,
            maximized: Boolean(p.maximized),
          };
        }
      }
    } catch (_) {}
    return { width: 0, height: 0, maximized: false };
  }

  function savePluginGuiSizePref(pref) {
    try {
      localStorage.setItem(PLG_GUI_SIZE_STORAGE_KEY, JSON.stringify({
        width: Number(pref && pref.width) || 0,
        height: Number(pref && pref.height) || 0,
        maximized: Boolean(pref && pref.maximized),
      }));
    } catch (_) {}
  }

  function applyPluginGuiDialogSize(dialogEl) {
    if (!dialogEl) return;
    const pref = loadPluginGuiSizePref();
    dialogEl.classList.toggle('is-maximized', Boolean(pref.maximized));
    const maxBtn = document.getElementById('pluginGuiMaximizeBtn');
    if (maxBtn) {
      maxBtn.textContent = pref.maximized ? '⤡ 복원' : '⤢ 최대화';
      maxBtn.title = pref.maximized ? '원래 창 크기로 복원' : '창 최대화';
    }
    if (pref.maximized) {
      dialogEl.style.width = '';
      dialogEl.style.height = '';
      return;
    }
    if (pref.width > 0) {
      const minW = Math.min(420, Math.round(window.innerWidth * 0.96));
      const maxW = Math.round(window.innerWidth * 0.98);
      dialogEl.style.width = Math.max(minW, Math.min(maxW, Math.round(pref.width))) + 'px';
    } else {
      dialogEl.style.width = '';
    }
    if (pref.height > 0) {
      const minH = Math.min(360, Math.round(window.innerHeight * 0.88));
      const maxH = Math.round(window.innerHeight * 0.98);
      dialogEl.style.height = Math.max(minH, Math.min(maxH, Math.round(pref.height))) + 'px';
    } else {
      dialogEl.style.height = '';
    }
  }

  function wirePluginGuiResize(dialogEl) {
    if (!dialogEl) return;
    const handles = dialogEl.querySelectorAll('[data-plg-gui-resize]');
    for (const handle of handles) {
      const dir = handle.getAttribute('data-plg-gui-resize') || '';
      if (!dir) continue;
      handle.addEventListener('pointerdown', (ev) => {
        if (ev.pointerType === 'mouse' && ev.button !== 0) return;
        if (dialogEl.classList.contains('is-maximized')) return;
        ev.preventDefault();
        ev.stopPropagation();
        const rect = dialogEl.getBoundingClientRect();
        const startX = ev.clientX;
        const startY = ev.clientY;
        const startW = rect.width;
        const startH = rect.height;
        const resizeW = dir === 'e' || dir === 'se';
        const resizeH = dir === 's' || dir === 'se';
        dialogEl.classList.add('is-resizing');
        try { handle.setPointerCapture(ev.pointerId); } catch (_) {}

        const onMove = (mv) => {
          const minW = Math.min(420, Math.round(window.innerWidth * 0.96));
          const maxW = Math.round(window.innerWidth * 0.98);
          const minH = Math.min(360, Math.round(window.innerHeight * 0.88));
          const maxH = Math.round(window.innerHeight * 0.98);
          if (resizeW) {
            const nextW = Math.max(minW, Math.min(maxW, Math.round(startW + (mv.clientX - startX) * 2)));
            dialogEl.style.width = nextW + 'px';
          }
          if (resizeH) {
            const nextH = Math.max(minH, Math.min(maxH, Math.round(startH + (mv.clientY - startY) * 2)));
            dialogEl.style.height = nextH + 'px';
          }
        };
        const onEnd = () => {
          dialogEl.classList.remove('is-resizing');
          handle.removeEventListener('pointermove', onMove);
          handle.removeEventListener('pointerup', onEnd);
          handle.removeEventListener('pointercancel', onEnd);
          const finalRect = dialogEl.getBoundingClientRect();
          const curPref = loadPluginGuiSizePref();
          savePluginGuiSizePref({
            width: resizeW ? Math.round(finalRect.width) : curPref.width,
            height: resizeH ? Math.round(finalRect.height) : curPref.height,
            maximized: false,
          });
        };
        handle.addEventListener('pointermove', onMove);
        handle.addEventListener('pointerup', onEnd);
        handle.addEventListener('pointercancel', onEnd);
      });
      if (dir === 'se') {
        handle.addEventListener('dblclick', (ev) => {
          ev.preventDefault();
          ev.stopPropagation();
          savePluginGuiSizePref({ width: 0, height: 0, maximized: false });
          applyPluginGuiDialogSize(dialogEl);
        });
      }
    }
  }

  // Opens a plugin's GUI. By default this is the live GUI: the screen of the plugin copy that
  // actually runs in the backend VM (real-time results, one source of truth for its data).
  // opts.view === 'gui' opens the browser GUI (a separate copy booted in this page) instead.
  async function openPluginGuiModal(pluginName, entryId = '', opts = {}) {
    const modal = document.getElementById('pluginGuiModal');
    if (!modal || !pluginName) return;
    stopPluginGuiLivePoll();
    if (pluginGuiState.open && pluginGuiState.liveOpened && pluginGuiState.pluginName && pluginGuiState.pluginName !== pluginName) {
      void api('/api/plugins/live-gui-close', { method: 'POST', body: JSON.stringify({ pluginName: pluginGuiState.pluginName }) }).catch(() => {});
    }
    const plg = backendPluginsCache.find((p) => p && p.name === pluginName);
    pluginGuiState.open = true;
    pluginGuiState.pluginName = pluginName;
    pluginGuiState.displayName = (plg && plg.displayName) || (opts && opts.displayName) || pluginName;
    pluginGuiState.entryId = entryId || '';
    pluginGuiState.uiItems = (plg && Array.isArray(plg.uiItems)) ? plg.uiItems : [];
    pluginGuiState.viewMode = 'live';
    pluginGuiState.liveOpened = false;
    pluginGuiState.liveEventsInFlight = 0;
    pluginGuiState.browserLoadedKey = '';
    pluginGuiState.liveViewerPlugin = '';
    pluginGuiState.recallData = null;
    pluginGuiState.selectedRecallIdx = 0;
    pluginGuiState.selectedRecallId = 0;
    pluginGuiState.bannerDismissed = false;
    pluginGuiState.lastOpenError = '';
    pluginGuiState.lastNotifyKey = String((lastState && lastState.snapshotVersion) || 0) + ':' + ((lastState && (lastState.generating || lastState.directGenerating)) ? '1' : '0');

    modal.innerHTML =
      '<div class="plg-gui-dialog">' +
        '<div class="plg-gui-head">' +
          '<div style="font-size:14.5px; font-weight:800; min-width:0; overflow:hidden; text-overflow:ellipsis; white-space:nowrap;">🖥️ ' + esc(pluginGuiState.displayName) + '</div>' +
          '<div style="display:flex; gap:6px; align-items:center; flex-wrap:wrap;">' +
            '<button type="button" class="pill" id="pluginGuiLiveToggleBtn" data-plg-gui-live-toggle="1">⚡ 라이브 GUI</button>' +
            '<button type="button" class="pill" id="pluginGuiRecallToggleBtn" data-plg-gui-recall-toggle="1">🧠 백엔드 회상 기록</button>' +
            '<button type="button" class="pill" data-plg-gui-reload="1">↻ 새로고침</button>' +
            '<button type="button" class="pill" id="pluginGuiMaximizeBtn" data-plg-gui-maximize="1" title="창 최대화/원래 크기">⤢ 최대화</button>' +
            '<button type="button" class="pill" data-plg-gui-close="1">✕ 닫기</button>' +
          '</div>' +
        '</div>' +
        '<div id="pluginGuiEntriesBar" class="plg-gui-entries" style="display:none;"></div>' +
        '<div id="pluginGuiRecallBar" class="plg-gui-recall-bar" style="display:none;"></div>' +
        '<iframe id="pluginGuiFrame" sandbox="allow-scripts allow-forms allow-modals allow-popups allow-downloads"></iframe>' +
        '<iframe id="pluginGuiLiveFrame" sandbox="allow-scripts allow-forms allow-modals allow-popups" style="display:none;"></iframe>' +
        '<div id="pluginGuiRecallPane" class="plg-gui-recall-pane" style="display:none;"></div>' +
        '<div class="plg-gui-resize-e" data-plg-gui-resize="e" title="가로 크기 조절"></div>' +
        '<div class="plg-gui-resize-s" data-plg-gui-resize="s" title="세로 크기 조절"></div>' +
        '<div class="plg-gui-resize-se" data-plg-gui-resize="se" title="드래그: 크기 조절 · 더블클릭: 기본 크기"></div>' +
      '</div>';
    modal.style.display = 'flex';
    const dialogEl = modal.querySelector('.plg-gui-dialog');
    applyPluginGuiDialogSize(dialogEl);
    wirePluginGuiResize(dialogEl);

    renderPluginGuiEntriesBar();
    void loadPluginGuiRecall(pluginName);

    const preferBrowser = Boolean(opts && opts.view === 'gui');
    const runsInBackend = !plg || plg.loaded !== false;
    if (!preferBrowser && runsInBackend) {
      const ok = await openLivePluginGuiView(pluginName, entryId);
      if (ok || !pluginGuiState.open || pluginGuiState.pluginName !== pluginName) return;
    }
    await showBrowserPluginGui(pluginName, entryId);
  }

  window.addEventListener('message', async (ev) => {
    const liveFrame = document.getElementById('pluginGuiLiveFrame');
    if (liveFrame && liveFrame.contentWindow && ev.source === liveFrame.contentWindow) {
      const ld = ev.data;
      if (!ld || typeof ld !== 'object') return;
      if (ld.__rsLiveGuiAsset === 1) {
        void serveLiveGuiAsset(liveFrame, ld);
        return;
      }
      if (ld.__rsLiveGuiReady === 1) {
        if (typeof liveGuiReadyResolver === 'function') {
          const resolveFn = liveGuiReadyResolver;
          liveGuiReadyResolver = null;
          resolveFn();
        }
        return;
      }
      if (ld.__rsLiveGuiEvent === 1 && (ld.nodeId || ld.eventType === 'keydown')) {
        const targetPlugin = ld.pluginName || pluginGuiState.pluginName;
        if (!targetPlugin) return;
        pluginGuiState.liveEventsInFlight = (pluginGuiState.liveEventsInFlight || 0) + 1;
        liveGuiEventChain = liveGuiEventChain.then(async () => {
          const ctrl = typeof AbortController === 'function' ? new AbortController() : null;
          const reqTimer = ctrl ? setTimeout(() => { try { ctrl.abort(); } catch (_) {} }, 12000) : null;
          try {
            const res = await api('/api/plugins/live-gui-event', {
              method: 'POST',
              ...(ctrl ? { signal: ctrl.signal } : {}),
              body: JSON.stringify(buildLiveGuiEventBody(targetPlugin, ld)),
            });
            if (res && Array.isArray(res.diagnostics) && res.diagnostics.length) {
              console.warn('[LiveGUI:' + targetPlugin + ']', res.diagnostics.join('\n'), res.diagnostics);
            }
            if (document.getElementById('pluginGuiLiveFrame') === liveFrame) {
              applyPluginGuiLiveResponse(targetPlugin, res);
            } else {
              processLiveGuiHostRequests(res && res.hostRequests);
            }
          } catch (err) {
            const msg = (err && err.name === 'AbortError')
              ? '요청 시간 초과(12s)'
              : (err && err.message ? err.message : '오류');
            toast('라이브 GUI 이벤트 오류: ' + msg);
          } finally {
            if (reqTimer) clearTimeout(reqTimer);
            pluginGuiState.liveEventsInFlight = Math.max(0, (pluginGuiState.liveEventsInFlight || 0) - 1);
          }
        });
      }
      return;
    }
    const frame = document.getElementById('pluginGuiFrame');
    if (!frame || !frame.contentWindow || ev.source !== frame.contentWindow) return;
    const d = ev.data;
    if (!d || typeof d !== 'object') return;
    if (d.__rsGuiClose === 1) {
      closePluginGuiModal();
      return;
    }
    if (d.__rsGuiItems === 1 && Array.isArray(d.items)) {
      pluginGuiState.uiItems = d.items;
      if (d.activeEntryId) pluginGuiState.entryId = d.activeEntryId;
      renderPluginGuiEntriesBar();
      return;
    }
    if (d.__rsGuiActiveEntry === 1) {
      if (d.entryId) pluginGuiState.entryId = d.entryId;
      renderPluginGuiEntriesBar();
      return;
    }
    if (d.__rsGuiReloadPlugin === 1) {
      toast('플러그인 리로드 완료');
      if (typeof loadBackendPlugins === 'function') loadBackendPlugins(true);
      if (typeof pollState === 'function') pollState();
      if (pluginGuiState.open && pluginGuiState.pluginName) {
        setTimeout(() => {
          if (pluginGuiState.open) openPluginGuiModal(pluginGuiState.pluginName, pluginGuiState.entryId, { view: 'gui' });
        }, 120);
      }
      return;
    }
    if (d.__rsGuiRpcBatch === 1 && Array.isArray(d.calls)) {
      const targetPlugin = pluginGuiState.pluginName;
      if (!targetPlugin) return;
      try {
        const res = await api('/api/plugins/gui-rpc-batch', {
          method: 'POST',
          body: JSON.stringify({
            pluginName: targetPlugin,
            guiInstanceId: d.guiInstanceId || '',
            calls: d.calls,
          }),
        });
        if (document.getElementById('pluginGuiFrame') === frame && frame.contentWindow) {
          frame.contentWindow.postMessage({
            __rsGuiRpcBatchRes: 1,
            results: Array.isArray(res && res.results) ? res.results : [],
          }, '*');
        }
      } catch (err) {
        if (document.getElementById('pluginGuiFrame') === frame && frame.contentWindow) {
          const msg = (err && err.message) ? err.message : 'RPC batch error';
          frame.contentWindow.postMessage({
            __rsGuiRpcBatchRes: 1,
            results: d.calls.map((c) => ({ reqId: c && c.reqId, ok: false, error: msg })),
          }, '*');
        }
      }
      return;
    }
    if (d.__rsGuiRpc === 1 && d.reqId) {
      const targetPlugin = pluginGuiState.pluginName;
      if (!targetPlugin) return;
      try {
        const res = await api('/api/plugins/gui-rpc', {
          method: 'POST',
          body: JSON.stringify({ pluginName: targetPlugin, guiInstanceId: d.guiInstanceId || '', method: d.method, args: d.args || [] }),
        });
        if (document.getElementById('pluginGuiFrame') === frame && frame.contentWindow) {
          frame.contentWindow.postMessage({ __rsGuiRpcRes: 1, reqId: d.reqId, ok: true, value: res ? res.value : undefined }, '*');
        }
      } catch (err) {
        if (document.getElementById('pluginGuiFrame') === frame && frame.contentWindow) {
          frame.contentWindow.postMessage({ __rsGuiRpcRes: 1, reqId: d.reqId, ok: false, error: (err && err.message) ? err.message : 'RPC error' }, '*');
        }
      }
    }
  });

  const pluginGuiModalEl = document.getElementById('pluginGuiModal');
  if (pluginGuiModalEl) {
    pluginGuiModalEl.addEventListener('click', (e) => {
      if (e.target === pluginGuiModalEl || e.target.closest('[data-plg-gui-close]')) {
        closePluginGuiModal();
        return;
      }
      if (e.target.closest('[data-plg-gui-maximize]')) {
        const pref = loadPluginGuiSizePref();
        pref.maximized = !pref.maximized;
        savePluginGuiSizePref(pref);
        applyPluginGuiDialogSize(pluginGuiModalEl.querySelector('.plg-gui-dialog'));
        return;
      }
      if (e.target.closest('[data-plg-gui-reload]')) {
        if (pluginGuiState.viewMode === 'live') {
          void openLivePluginGuiView(pluginGuiState.pluginName, pluginGuiState.entryId);
        } else {
          openPluginGuiModal(pluginGuiState.pluginName, pluginGuiState.entryId, { view: 'gui' });
        }
        return;
      }
      const entryBtn = e.target.closest('[data-plg-gui-entry]');
      if (entryBtn) {
        const targetId = entryBtn.getAttribute('data-plg-gui-entry') || '';
        if (pluginGuiState.viewMode === 'live') {
          void openLivePluginGuiView(pluginGuiState.pluginName, targetId);
        } else {
          openPluginGuiModal(pluginGuiState.pluginName, targetId, { view: 'gui' });
        }
        return;
      }
      if (e.target.closest('[data-plg-gui-live-toggle]')) {
        if (pluginGuiState.viewMode === 'live') {
          void showBrowserPluginGui(pluginGuiState.pluginName, pluginGuiState.entryId);
        } else {
          void openLivePluginGuiView(pluginGuiState.pluginName, pluginGuiState.entryId);
        }
        return;
      }
      if (e.target.closest('[data-plg-gui-open-live]')) {
        void openLivePluginGuiView(pluginGuiState.pluginName, pluginGuiState.entryId);
        return;
      }
      if (e.target.closest('[data-plg-gui-recall-toggle]')) {
        if (pluginGuiState.viewMode === 'recall') {
          leavePluginGuiRecallView();
        } else {
          enterPluginGuiRecallView();
        }
        return;
      }
      if (e.target.closest('[data-plg-gui-open-recall]')) {
        enterPluginGuiRecallView();
        return;
      }
      if (e.target.closest('[data-plg-gui-dismiss-bar]')) {
        pluginGuiState.bannerDismissed = true;
        renderPluginGuiRecallUi();
        return;
      }
      if (e.target.closest('[data-plg-gui-recall-refresh]')) {
        void loadPluginGuiRecall(pluginGuiState.pluginName);
        return;
      }
      const turnBtn = e.target.closest('[data-plg-recall-turn]');
      if (turnBtn) {
        const nextIdx = Number(turnBtn.getAttribute('data-plg-recall-turn')) || 0;
        const hist = (pluginGuiState.recallData && Array.isArray(pluginGuiState.recallData.history)) ? pluginGuiState.recallData.history : [];
        pluginGuiState.selectedRecallIdx = nextIdx;
        pluginGuiState.selectedRecallId = (hist[nextIdx] && hist[nextIdx].id) || 0;
        renderPluginGuiRecallUi();
        return;
      }
      const foldBtn = e.target.closest('[data-plg-recall-toggle-block]');
      if (foldBtn) {
        const blkCard = foldBtn.closest('.plg-recall-block');
        if (blkCard) {
          const collapsed = blkCard.classList.toggle('is-collapsed');
          foldBtn.textContent = collapsed ? '▸ 펼치기' : '▾ 접기';
        }
        return;
      }
      const copyOneBtn = e.target.closest('[data-plg-recall-copy-idx]');
      if (copyOneBtn) {
        const bIdx = Number(copyOneBtn.getAttribute('data-plg-recall-copy-idx')) || 0;
        const hist = (pluginGuiState.recallData && Array.isArray(pluginGuiState.recallData.history)) ? pluginGuiState.recallData.history : [];
        const item = hist[pluginGuiState.selectedRecallIdx] || null;
        const blk = item && Array.isArray(item.injectedBlocks) ? item.injectedBlocks[bIdx] : null;
        if (blk && blk.text) void copyPluginRecallText(blk.text);
        return;
      }
      if (e.target.closest('[data-plg-recall-copy-all]')) {
        const hist = (pluginGuiState.recallData && Array.isArray(pluginGuiState.recallData.history)) ? pluginGuiState.recallData.history : [];
        const item = hist[pluginGuiState.selectedRecallIdx] || null;
        const blks = item && Array.isArray(item.injectedBlocks) ? item.injectedBlocks : [];
        if (blks.length) {
          void copyPluginRecallText(blks.map((b) => b.text || '').filter(Boolean).join('\n\n---\n\n'));
        }
        return;
      }
    });
  }

  const remoteDirectOnlyChk = document.getElementById('remoteDirectOnlyChk');
  if (remoteDirectOnlyChk) {
    remoteDirectOnlyChk.onchange = async () => {
      const want = Boolean(remoteDirectOnlyChk.checked);
      try {
        const res = await api('/api/plugins/settings', {
          method: 'POST',
          body: JSON.stringify({ remoteDirectOnly: want }),
        });
        remoteDirectOnlyChk.checked = res.remoteDirectOnly !== false;
        toast(remoteDirectOnlyChk.checked ? '백엔드 단독 실행 켜짐 (PC 내부 플러그인 중지)' : 'PC 활성 봇 네이티브 실행 허용됨');
      } catch (e) {
        remoteDirectOnlyChk.checked = !want;
        toast('설정 저장 실패: ' + (e && e.message ? e.message : '오류'));
      }
    };
  }
  const syncPcPluginsBtn = document.getElementById('syncPcPluginsBtn');
  if (syncPcPluginsBtn) {
    syncPcPluginsBtn.onclick = async () => {
      try {
        const res = await api('/api/plugins/sync-pc', { method: 'POST', body: '{}' });
        backendPluginsCache = Array.isArray(res && res.plugins) ? res.plugins : [];
        backendPluginsLoadedAt = Date.now();
        renderBackendPluginsList();
        if (typeof pollState === 'function') pollState();
        toast('PC 플러그인 동기화 완료 (' + backendPluginsCache.length + '개)');
      } catch (e) {
        toast('동기화 오류: ' + (e && e.message ? e.message : '실패'));
      }
    };
  }
  const reloadPcPluginsBtn = document.getElementById('reloadPcPluginsBtn');
  if (reloadPcPluginsBtn) {
    reloadPcPluginsBtn.onclick = async () => {
      try {
        const res = await api('/api/plugins/reload-pc', { method: 'POST', body: '{}' });
        if (res && Array.isArray(res.plugins)) {
          backendPluginsCache = res.plugins;
          backendPluginsLoadedAt = Date.now();
          renderBackendPluginsList();
        }
        if (typeof pollState === 'function') pollState();
        toast('플러그인 리로드 완료');
      } catch (e) {
        toast('리로드 오류: ' + (e && e.message ? e.message : '실패'));
      }
    };
  }
  const uploadPluginBtn = document.getElementById('uploadPluginBtn');
  const pluginFileInp = document.getElementById('pluginFileInp');
  if (uploadPluginBtn && pluginFileInp) {
    uploadPluginBtn.onclick = () => pluginFileInp.click();
    pluginFileInp.onchange = async () => {
      const f = pluginFileInp.files && pluginFileInp.files[0];
      pluginFileInp.value = '';
      if (!f) return;
      try {
        const script = await f.text();
        const res = await api('/api/plugins/upload', {
          method: 'POST',
          body: JSON.stringify({ filename: f.name, script, enabled: true }),
        });
        backendPluginsCache = Array.isArray(res && res.plugins) ? res.plugins : [];
        backendPluginsLoadedAt = Date.now();
        renderBackendPluginsList();
        if (typeof pollState === 'function') pollState();
        toast('플러그인 추가 및 활성화됨: ' + f.name);
      } catch (e) {
        toast('업로드 실패: ' + (e && e.message ? e.message : '오류'));
      }
    };
  }
  const backendPluginListEl = document.getElementById('backendPluginList');
  if (backendPluginListEl) {
    backendPluginListEl.addEventListener('change', async (e) => {
      const chk = e.target.closest('[data-plg-toggle]');
      if (!chk) return;
      const name = chk.getAttribute('data-plg-toggle');
      const enabled = Boolean(chk.checked);
      try {
        const res = await api('/api/plugins/toggle', {
          method: 'POST',
          body: JSON.stringify({ name, enabled }),
        });
        backendPluginsCache = Array.isArray(res && res.plugins) ? res.plugins : [];
        backendPluginsLoadedAt = Date.now();
        renderBackendPluginsList();
        if (typeof pollState === 'function') pollState();
        toast(name + (enabled ? ' 켜짐' : ' 꺼짐'));
      } catch (err) {
        chk.checked = !enabled;
        toast('전환 실패: ' + (err && err.message ? err.message : '오류'));
      }
    });
    backendPluginListEl.addEventListener('click', async (e) => {
      const guiBtn = e.target.closest('[data-plg-gui]');
      if (guiBtn) {
        openPluginGuiModal(guiBtn.getAttribute('data-plg-gui'));
        return;
      }
      const argsBtn = e.target.closest('[data-plg-args-btn]');
      if (argsBtn) {
        const n = argsBtn.getAttribute('data-plg-args-btn');
        if (openPluginArgsSet.has(n)) openPluginArgsSet.delete(n);
        else openPluginArgsSet.add(n);
        renderBackendPluginsList();
        return;
      }
      const saveArgsBtn = e.target.closest('[data-plg-args-save]');
      if (saveArgsBtn) {
        const n = saveArgsBtn.getAttribute('data-plg-args-save');
        const nextArgs = {};
        backendPluginListEl.querySelectorAll('[data-plg-arg-name]').forEach((inp) => {
          if (inp.getAttribute('data-plg-arg-name') === n) {
            nextArgs[inp.getAttribute('data-plg-arg-key')] = inp.value;
          }
        });
        const res = await api('/api/plugins/args', {
          method: 'POST',
          body: JSON.stringify({ name: n, args: nextArgs }),
        });
        backendPluginsCache = Array.isArray(res && res.plugins) ? res.plugins : [];
        renderBackendPluginsList();
        toast('플러그인 인자 저장됨');
        return;
      }
      const delBtn = e.target.closest('[data-plg-del]');
      if (delBtn) {
        const n = delBtn.getAttribute('data-plg-del');
        if (!confirm('백엔드에서 "' + n + '" 플러그인을 삭제할까요?')) return;
        const res = await api('/api/plugins/' + encodeURIComponent(n), { method: 'DELETE' });
        backendPluginsCache = Array.isArray(res && res.plugins) ? res.plugins : [];
        renderBackendPluginsList();
        toast('플러그인 삭제됨');
      }
    });
  }

