// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
  const AI_PROVIDERS = __RS_AI_PROVIDER_PRESETS__;
  const EMBEDDING_PROVIDERS = __RS_EMBEDDING_PROVIDER_PRESETS__;
  let token = localStorage.getItem('rs_token') || '';
  let currentTab = 'home';
  let lastState = null;
  let routerCfg = null;
  let expandedBotIdx = -1;
  let lastChatRenderSig = '';
  let lastHomeRenderSig = '';
  let lastHdrAvatarSig = '';
  let lastBotsRenderSig = '';
  let lastBotsSyncAt = 0;
  let lastModulesRenderSig = '';
  let lastChatVarsRenderSig = '';
  let lastBgHtmlSig = '';
  let lastHandledTriggerEventId = (() => {
    try { return localStorage.getItem('rs_last_trigger_ev_id') || ''; } catch (_) { return ''; }
  })();
  function markTriggerEventHandled(evId) {
    lastHandledTriggerEventId = String(evId || '');
    try { localStorage.setItem('rs_last_trigger_ev_id', lastHandledTriggerEventId); } catch (_) {}
  }
  let botMenuExpanded = false;
  let lastDirectErrAt = 0;
  let localRequestPending = false;
  let localRequestTimer = null;
  // Empty input = continue the scene (kept in sync with the relay's fallback text).
  const EMPTY_CONTINUE_TEXT = __RS_EMPTY_INPUT_CONTINUE_TEXT__;
  const COMPOSER_IDLE_PLACEHOLDER = '메시지를 입력하세요 (비워 두고 전송하면 이어서 묘사)';
  const COMPOSER_REUSE_USER_PLACEHOLDER = '메시지를 입력하세요 (비워 두고 전송하면 마지막 유저 입력으로 응답 요청)';
  function isSnapshotEndingWithUser(snap) {
    const msgs = snap && Array.isArray(snap.messages) ? snap.messages : [];
    if (!msgs.length) return false;
    const last = msgs[msgs.length - 1];
    return Boolean(last && last.role === 'user');
  }
  let composerBusy = false;
  let inflightReplyRequest = null; // Promise of the send/reroll API call still in flight
  let lastSentInput = null; // { text } typed by the user, restored into the input box when the request is cancelled
  let awaitingCancelRunId = '';
  let pollTimer = null;
  let isStatePolling = false;
  let knownCatalogVer = -1;
  let knownSnapshotVer = -1;
  let pendingTargetSwitch = null;
  let targetSwitchTimers = [];
  function clearPendingTargetSwitch() {
    pendingTargetSwitch = null;
    while (targetSwitchTimers.length) {
      clearTimeout(targetSwitchTimers.pop());
    }
  }
  let bookSpreadIdx = -1; // -1 means auto-jump to latest spread
  let bookDesiredSpreadIdx = -1;
  let bookAnchorMode = 'last-user'; // 'last-user' | 'manual'
  let pendingReplyTarget = null;
  let pendingScrollToLastUser = false;
  let bookSpreadStride = 1;
  let bookColStep = 1;
  let bookColOffsets = [];
  let bookScrollGuardLock = false;
  let bookScrollGuardTimer = null;
  let bookTotalSpreads = 1;
  let bookTotalPages = 1;
  let bookSinglePage = false;
  let bookFlipEndTimer = null;
  let bookWheelLock = false;
  let bookWheelTimer = null;
  let bookResizeTimer = null;
  let bookFrameResizeObserver = null;
  let bookScrollSnapTimer = null;
  let bookRelayoutTimer = null;
  let bookRelayoutRaf = 0;
  let lastBookFlipAt = 0;
  let lastBookLayoutSig = '';
  let cachedBookFrameRect = null;
  function cancelBookFlipAnim(flipLeaf) {
    if (bookFlipEndTimer) { clearTimeout(bookFlipEndTimer); bookFlipEndTimer = null; }
    if (!flipLeaf) return;
    flipLeaf.classList.remove('flip-next', 'flip-prev', 'css-anim');
    if (typeof flipLeaf.getAnimations === 'function') {
      try {
        for (const a of flipLeaf.getAnimations()) a.cancel();
      } catch (_) {}
    }
  }
  function scheduleBookRelayout() {
    if (bookRelayoutTimer) { clearTimeout(bookRelayoutTimer); bookRelayoutTimer = null; }
    if (bookRelayoutRaf) { cancelAnimationFrame(bookRelayoutRaf); bookRelayoutRaf = 0; }
    bookRelayoutTimer = setTimeout(() => {
      bookRelayoutTimer = null;
      bookRelayoutRaf = requestAnimationFrame(() => {
        bookRelayoutRaf = 0;
        if (isBookMode() && typeof layoutBookSpreads === 'function') layoutBookSpreads(false);
      });
    }, 90);
  }
  const localTranslations = new Map();
  const shownTranslations = new Set();

  // RisuMote Reading Preferences
  let uiPref = {
    theme: localStorage.getItem('rs_theme') || 'ai-gemini',
    font: localStorage.getItem('rs_font') || 'serif',
    fsize: Number(localStorage.getItem('rs_fsize')) || 15.5,
    lh: Number(localStorage.getItem('rs_lh')) || 1.75,
    assetMode: localStorage.getItem('rs_asset_mode') || (localStorage.getItem('rs_stealth') === '1' ? 'hide' : 'show'),
    assetFit: localStorage.getItem('rs_asset_fit') === 'original' ? 'original' : 'compact',
    assetFitScale: (() => {
      const v = Number(localStorage.getItem('rs_asset_fit_scale'));
      return Number.isFinite(v) && v >= 0.5 && v <= 2 ? Math.round(v * 10) / 10 : 1;
    })(),
    richHtml: localStorage.getItem('rs_rich_html') !== '0',
    alwaysTranslated: localStorage.getItem('rs_always_tr') === '1',
    zenMode: localStorage.getItem('rs_zen_mode') === '1',
    floatingOnChat: localStorage.getItem('rs_floating_on_chat') !== '0',
    floatingPlace: localStorage.getItem('rs_floating_place') || 'chat-end',
    floatingAlign: localStorage.getItem('rs_floating_align') || 'right',
    floatingOffsetX: Number(localStorage.getItem('rs_floating_ox')) || 0,
    floatingOffsetY: Number(localStorage.getItem('rs_floating_oy')) || 0,
    pluginModalRules: (() => {
      try {
        const raw = JSON.parse(localStorage.getItem('rs_plugin_modal_rules') || '{}');
        return raw && typeof raw === 'object' && !Array.isArray(raw) ? raw : {};
      } catch (_) {
        return {};
      }
    })(),
  };
  function getPluginModalRule(pluginName, key) {
    const map = (uiPref && uiPref.pluginModalRules && typeof uiPref.pluginModalRules === 'object') ? uiPref.pluginModalRules : {};
    const v = map[String(pluginName || '') + '::' + String(key || '')];
    return v === 'popup' || v === 'inline' ? v : 'auto';
  }
  function setPluginModalRule(pluginName, key, mode) {
    if (!uiPref.pluginModalRules || typeof uiPref.pluginModalRules !== 'object') uiPref.pluginModalRules = {};
    const composite = String(pluginName || '') + '::' + String(key || '');
    if (mode === 'popup' || mode === 'inline') uiPref.pluginModalRules[composite] = mode;
    else delete uiPref.pluginModalRules[composite];
    applyUiPrefs();
  }
  function extractClientTriggerKey(target) {
    if (!target || target.nodeType !== 1 || typeof target.getAttribute !== 'function') return '';
    const attrs = [
      'data-am-runtime-generation-count-action',
      'data-am-viewer-action',
      'data-am-image-action',
      'data-am-illustration-action',
      'data-am-gallery-action',
      'data-am-action',
      'data-am-runtime-toast-action',
    ];
    for (const aName of attrs) {
      const val = target.getAttribute(aName);
      if (val !== null && String(val).trim() !== '') {
        return 'trigger:' + aName + '=' + String(val).trim();
      }
    }
    if (target.id) return 'trigger:#' + String(target.id).trim();
    const txt = String(target.getAttribute('aria-label') || target.getAttribute('title') || target.textContent || '').replace(/\s+/g, ' ').trim();
    if (!txt || txt === '-' || txt === '+' || txt === '−') return '';
    return 'trigger:label:' + txt.toLowerCase().slice(0, 40);
  }
  function shouldOpenPluginOverlay(overlay, triggerKey = '') {
    if (!overlay || !overlay.html) return false;
    const pName = String(overlay.pluginName || '');
    const mKey = String(overlay.modalKey || '');
    const specific = mKey ? getPluginModalRule(pName, mKey) : 'auto';
    if (specific === 'inline') return false;
    if (specific === 'popup') return true;
    const trigRule = triggerKey ? getPluginModalRule(pName, triggerKey) : 'auto';
    if (trigRule === 'inline') return false;
    if (trigRule === 'popup') return true;
    const defRule = getPluginModalRule(pName, '__default__');
    if (defRule === 'inline') return false;
    if (defRule === 'popup') return true;
    return overlay.autoPopup !== false;
  }
  const openToggleGroups = new Set();
  let latestPluginFloatingUi = { rev: '', buttons: [], rootWidgets: [] };
  let lastFloatingModalSig = '';
  let lastChatFloatingSig = '';
  let lastViewportFloatingSig = '';
  let chatFloatingPrimeKey = '';
  let chatFloatingPriming = false;
  let chatFloatingPrimeAttempts = 0;
  let chatFloatingPrimeRetryAt = 0;
  let chatFloatingPrimeTimer = null;
