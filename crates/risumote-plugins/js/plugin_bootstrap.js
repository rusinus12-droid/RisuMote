// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
// Plugin sandbox runtime bootstrap inside QuickJS-NG
// Initializes headless root & frame DOMs, window globals, RisuAI v3.0 API, hooks, and host-RPC entrypoints.
(function() {
  'use strict';

  const domLib = globalThis.__rsDomLib;
  if (!domLib) throw new Error('headless_dom.js must be loaded before plugin_bootstrap.js');

  let state = {
    pluginName: '',
    displayName: '',
    apiVersion: '3.0',
    seq: 0,
    uiItems: [],
    uiCallbacks: new Map(),
    providers: new Map(), // providerName -> { fn, options }
    hooks: {
      beforeRequest: [],
      afterRequest: [],
      editinput: [],
      editprocess: [],
      editoutput: [],
      editdisplay: [],
      chatOutput: [],
      bodyIntercepter: [],
    },
    channels: new Map(), // channelName -> Set<fn>
    trackedUnloads: [],
    chatPanels: new Map(), // panelId -> { id, className, html }
    liveGui: {
      open: false,
      openSeq: 0,
      attached: false,
      activeEntryId: '',
      preOpenNodes: new Set(),
      preOpenStates: new Map(),
      detachedNodes: [], // [{ node, parent }] taken out of the frame when the viewer was closed
      filePickTargets: new Map(), // nodeId -> { element, dom: 'root'|'frame' }
      // Orders snapshots on the client. Seeded from the clock so it keeps rising when the
      // plugin is reloaded into a new VM.
      snapSeq: Date.now() * 1000,
    },
    knownModals: new Map(), // key -> { key, label, kind, autoPopup }
    sharedMockDom: null,
    frameMockDom: null,
    mockLocation: null,
  };

  function encodeB64(u8) {
    return __native_b64_encode(globalThis.__rsToU8(u8));
  }
  function decodeB64(b64) {
    return __native_b64_decode(String(b64 || ''));
  }
  function packBinaryOrPass(data) {
    if (typeof data === 'string') return data;
    if (data && typeof data === 'object' && typeof data.__b64 === 'string') return data;
    if (data instanceof Uint8Array || ArrayBuffer.isView(data) || data instanceof ArrayBuffer) {
      return { __b64: encodeB64(data) };
    }
    return data;
  }

  function recordModalEntry(item) {
    if (!item || !item.key) return;
    const prev = state.knownModals.get(item.key);
    state.knownModals.set(item.key, {
      key: item.key,
      label: item.label || (prev && prev.label) || item.key,
      kind: item.kind || (prev && prev.kind) || 'modal',
      autoPopup: item.autoPopup !== undefined ? item.autoPopup : (prev ? prev.autoPopup : true),
    });
  }

  function recordModalCatalog(mockDom) {
    if (!mockDom) return;
    const rootNode = mockDom.documentElement || mockDom.body;
    if (!rootNode || typeof rootNode.querySelector !== 'function') return;
    const countRoot = rootNode.querySelector('[data-am-count-region], .x-risu-am-generation-count');
    if (countRoot) {
      recordModalEntry({
        key: 'floating-bar',
        label: '플로팅 컨트롤 바 (펼침/접힘)',
        kind: 'inline',
        autoPopup: false,
      });
    }
    const btns = typeof rootNode.querySelectorAll === 'function'
      ? rootNode.querySelectorAll('button, [role="button"], [data-am-runtime-generation-count-action]')
      : [];
    let addedTriggers = 0;
    for (const btn of btns) {
      if (addedTriggers >= 12) break;
      if (mockDom.chatScreen && mockDom.chatScreen.contains && mockDom.chatScreen.contains(btn)) continue;
      const tKey = domLib.extractTriggerKeyFromElement(btn);
      if (!tKey) continue;
      const rawLbl = String((btn.attributes && (btn.attributes.get('title') || btn.attributes.get('aria-label'))) || btn.textContent || '').replace(/\s+/g, ' ').trim();
      const cleanLbl = rawLbl && rawLbl.length <= 28 ? rawLbl : tKey.replace(/^trigger:(?:[^=]+=|label:)?/, '');
      if (!cleanLbl || cleanLbl === '-' || cleanLbl === '+' || cleanLbl === '−') continue;
      recordModalEntry({
        key: tKey,
        label: `컨트롤: ${cleanLbl}`,
        kind: 'trigger',
        autoPopup: null,
      });
      addedTriggers += 1;
    }
  }

  function getKnownModalsList() {
    return Array.from(state.knownModals.values());
  }

  function getOverlaySnapshot() {
    const mockDom = state.sharedMockDom;
    if (!mockDom) return null;
    recordModalCatalog(mockDom);
    const entries = domLib.extractOverlayEntries(mockDom);
    if (!entries.length) return null;
    for (const e of entries) {
      recordModalEntry({ key: e.key, label: e.label, kind: 'modal', autoPopup: true });
    }
    const primary = entries[entries.length - 1];
    return {
      pluginName: state.pluginName,
      displayName: state.displayName,
      styles: domLib.collectMockDomStyles(mockDom),
      html: entries.map((e) => e.html).join('\n'),
      modalKey: primary.key,
      modalLabel: primary.label,
      autoPopup: primary.autoPopup !== false,
    };
  }

  function buildHooksSummary() {
    const uniq = (arr) => Array.from(new Set(arr));
    return {
      replacers: uniq([
        ...(state.hooks.beforeRequest.length ? ['beforeRequest'] : []),
        ...(state.hooks.afterRequest.length ? ['afterRequest'] : []),
      ]),
      scriptHandlers: uniq([
        ...(state.hooks.editinput.length ? ['input'] : []),
        ...(state.hooks.editprocess.length ? ['process'] : []),
        ...(state.hooks.editoutput.length ? ['output'] : []),
        ...(state.hooks.editdisplay.length ? ['display'] : []),
      ]),
      chatListeners: state.hooks.chatOutput.length ? ['output'] : [],
      hasBodyIntercepter: state.hooks.bodyIntercepter.length > 0,
    };
  }

  function notifyHostHooksChanged() {
    __native_host_event('hooksChanged', JSON.stringify({
      uiItems: state.uiItems,
      hooks: buildHooksSummary(),
      providers: Array.from(state.providers.keys()),
    }));
  }

  function makeHostFetch(url, opts = {}, isRisuFetch = false) {
    const init = opts && typeof opts === 'object' ? opts : {};
    let bodyOut = init.body;
    let bodyIsB64 = false;
    let bodyIsUrlEncoded = false;
    if (bodyOut instanceof Uint8Array || ArrayBuffer.isView(bodyOut) || bodyOut instanceof ArrayBuffer) {
      bodyOut = encodeB64(bodyOut);
      bodyIsB64 = true;
    } else if (typeof URLSearchParams !== 'undefined' && bodyOut instanceof URLSearchParams) {
      bodyOut = bodyOut.toString();
      bodyIsUrlEncoded = true;
    } else if (bodyOut !== undefined && bodyOut !== null && typeof bodyOut !== 'string') {
      bodyOut = JSON.stringify(bodyOut);
    }
    const headersObj = {};
    if (init.headers instanceof Headers) {
      init.headers.forEach((v, k) => { headersObj[k] = v; });
    } else if (init.headers && typeof init.headers === 'object') {
      for (const [k, v] of Object.entries(init.headers)) {
        if (v !== undefined && v !== null) headersObj[String(k)] = String(v);
      }
    }
    if (bodyIsUrlEncoded && !Object.keys(headersObj).some((k) => k.toLowerCase() === 'content-type')) {
      headersObj['content-type'] = 'application/x-www-form-urlencoded;charset=UTF-8';
    }
    return __rsHostCall('fetch', [{
      url: String(url || ''),
      method: init.method ? String(init.method) : (bodyOut !== undefined && bodyOut !== null ? 'POST' : 'GET'),
      headers: headersObj,
      body: bodyOut ?? null,
      bodyIsB64,
      isRisuFetch,
    }]).then((res) => {
      if (!isRisuFetch) {
        const bytes = res && res.bodyB64 ? decodeB64(res.bodyB64) : new Uint8Array(0);
        const status = Number((res && res.status) || 200);
        return new Response(status === 204 || status === 304 ? null : bytes, {
          status,
          statusText: (res && res.statusText) || '',
          headers: (res && res.headers) || {},
          url: (res && res.url) || String(url || ''),
        });
      }
      const rawText = String((res && res.rawText) || '');
      const parsedData = (res && res.data !== undefined) ? res.data : rawText;
      return {
        ok: Boolean(res && res.ok),
        status: Number((res && res.status) || 0),
        headers: (res && res.headers) || {},
        data: parsedData,
        json: async () => (typeof parsedData === 'string' ? JSON.parse(parsedData) : parsedData),
        text: async () => rawText,
      };
    });
  }

  function handleDefaultAction(req) {
    if (!req || !req.kind) return;
    if (req.kind === 'filePick') {
      const nodeId = Number(req.element && req.element._rsNodeId) || 0;
      if (!nodeId) return;
      state.liveGui.filePickTargets.set(nodeId, {
        element: req.element,
        dom: req.dom === 'root' ? 'root' : 'frame',
      });
      while (state.liveGui.filePickTargets.size > 8) {
        state.liveGui.filePickTargets.delete(state.liveGui.filePickTargets.keys().next().value);
      }
      __native_host_event('defaultAction', JSON.stringify({
        kind: 'filePick',
        nodeId,
        accept: String(req.accept || '').slice(0, 300),
        multiple: Boolean(req.multiple),
        dom: req.dom === 'root' ? 'root' : 'frame',
      }));
      return;
    }
    if (req.kind === 'download') {
      __native_host_event('defaultAction', JSON.stringify({
        kind: 'download',
        href: String(req.href || ''),
        filename: String(req.filename || 'download'),
        dom: req.dom === 'root' ? 'root' : 'frame',
      }));
    }
  }

  const pendingWork = () => globalThis.__rsPendingWorkOps();
  const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

  /**
   * Waits for a UI handler, but not for the slow work behind it (an LLM call, a full scan): the
   * viewer gets the current screen and follows the rest by polling. Returns the handler's error
   * if it failed within that time; later failures are logged.
   */
  async function runUiHandler(start, maxMs, isPainted) {
    let done = false;
    let error = null;
    let detached = false;
    const p = Promise.resolve().then(start).catch((e) => {
      error = e || new Error('Unknown error');
      if (detached) console.error(`GUI handler failed: ${globalThis.__rsFormatError(error)}`);
    }).then(() => { done = true; });
    const deadline = Date.now() + maxMs;
    let paintedAt = 0;
    await Promise.race([p, sleep(0)]);
    while (!done && Date.now() < deadline) {
      await Promise.race([p, sleep(25)]);
      if (done || !isPainted) continue;
      if (!isPainted()) paintedAt = 0;
      else if (!paintedAt) paintedAt = Date.now();
      else if (Date.now() - paintedAt >= 700) break;
    }
    detached = !done;
    return error ? globalThis.__rsFormatError(error) : '';
  }

  function liveStateFields() {
    return {
      seq: state.frameMockDom.getDomMutationSeq(),
      pending: pendingWork(),
      hasContent: state.frameMockDom.hasVisibleLiveGuiContent(),
      open: state.liveGui.open,
      attached: state.liveGui.attached,
      openSeq: state.liveGui.openSeq,
      activeEntryId: state.liveGui.activeEntryId,
    };
  }

  globalThis.__rsInitPluginRealm = function(initJson) {
    const cfg = JSON.parse(initJson);
    state.pluginName = String(cfg.pluginName || '');
    state.displayName = String(cfg.displayName || state.pluginName);
    state.apiVersion = String(cfg.apiVersion || '3.0');

    const sharedMockDom = domLib.createHeadlessMockDom({
      withChatScreen: true,
      onToastText: (txt) => {
        __native_host_event('toast', JSON.stringify({ text: String(txt || '') }));
      },
      onChatSurfaceMutated: () => {
        __native_host_event('surfaceMutated', JSON.stringify({ pluginName: state.pluginName }));
      },
      onDefaultAction: (req) => handleDefaultAction({ ...req, dom: 'root' }),
    });
    const apiNum = Number.parseFloat(state.apiVersion);
    const runsInMainWindow = Number.isFinite(apiNum) && apiNum < 3;
    const frameMockDom = runsInMainWindow
      ? sharedMockDom
      : domLib.createHeadlessMockDom({
          withChatScreen: false,
          onDefaultAction: (req) => handleDefaultAction({ ...req, dom: 'frame' }),
        });

    state.sharedMockDom = sharedMockDom;
    state.frameMockDom = frameMockDom;

    const triggerSandboxReload = () => {
      void __rsHostCall('reloadPlugins', [state.pluginName]).catch(() => {});
      return true;
    };

    const mockLocation = {
      href: 'https://risuai.local/',
      origin: 'https://risuai.local',
      protocol: 'https:',
      host: 'risuai.local',
      hostname: 'risuai.local',
      pathname: '/',
      search: '',
      hash: '',
      reload: triggerSandboxReload,
      assign: () => {},
      replace: () => {},
    };
    state.mockLocation = mockLocation;

    const { syncDoc: rootSyncDoc, asyncDoc } = sharedMockDom;
    const { syncDoc } = frameMockDom;
    syncDoc.location = mockLocation;
    rootSyncDoc.location = mockLocation;
    asyncDoc.location = mockLocation;
    asyncDoc.defaultView = { location: mockLocation, reload: triggerSandboxReload };

    const domGlobals = domLib.buildSandboxDomGlobals(frameMockDom);
    for (const [k, v] of Object.entries(domGlobals)) {
      if (k === 'navigator') continue;
      try { globalThis[k] = v; } catch (_) {}
    }

    globalThis.navigator = {
      ...domGlobals.navigator,
      clipboard: globalThis.__rsMakeClipboard(),
    };
    globalThis.document = syncDoc;
    globalThis.location = mockLocation;
    globalThis.localStorage = globalThis.__rsCreateSyncWebStorage('local', state.pluginName);
    globalThis.sessionStorage = globalThis.__rsCreateSyncWebStorage('session', state.pluginName);
    globalThis.MutationObserver = class {
      observe() {}
      disconnect() {}
      takeRecords() { return []; }
    };
    globalThis.matchMedia = (query) => ({
      matches: false,
      media: String(query ?? ''),
      onchange: null,
      addEventListener() {},
      removeEventListener() {},
      addListener() {},
      removeListener() {},
      dispatchEvent() { return false; },
    });
    globalThis.fetch = (u, o) => makeHostFetch(u, o, false);

    const windowListeners = new Map();
    globalThis.addEventListener = (ev, fn) => {
      if (typeof fn !== 'function') return;
      const k = String(ev);
      let set = windowListeners.get(k);
      if (!set) { set = new Set(); windowListeners.set(k, set); }
      set.add(fn);
    };
    globalThis.removeEventListener = (ev, fn) => {
      const set = windowListeners.get(String(ev));
      if (set) set.delete(fn);
    };
    globalThis.dispatchEvent = (evObj) => {
      const k = String((evObj && evObj.type) || '');
      const set = windowListeners.get(k);
      if (set) {
        for (const fn of [...set]) {
          try { fn(evObj); } catch (_) {}
        }
      }
      return true;
    };

    syncDoc.defaultView = globalThis;
    globalThis.window = globalThis;
    globalThis.self = globalThis;
    globalThis.top = globalThis;
    globalThis.parent = globalThis;

    const addUnload = (fn) => {
      if (typeof fn === 'function') state.trackedUnloads.push(fn);
    };

    const stripNs = (k) => {
      const s = String(k || '');
      return s.includes('::') ? s.split('::').slice(1).join('::') : s;
    };

    const makeStore = (kind) => ({
      getItem: (k) => __rsHostCall('storeGet', [kind, String(k ?? '')]),
      setItem: (k, v) => __rsHostCall('storeSet', [kind, String(k ?? ''), v]),
      removeItem: (k) => __rsHostCall('storeRemove', [kind, String(k ?? '')]),
      clear: () => __rsHostCall('storeClear', [kind]),
      keys: () => __rsHostCall('storeKeys', [kind]),
      key: async (i) => {
        const ks = await __rsHostCall('storeKeys', [kind]);
        return Array.isArray(ks) && ks[Number(i)] !== undefined ? ks[Number(i)] : null;
      },
      length: async () => {
        const ks = await __rsHostCall('storeKeys', [kind]);
        return Array.isArray(ks) ? ks.length : 0;
      },
    });

    const unwrapMissingArg = (v) => (v && typeof v === 'object' && v.__rsUndefined === true ? undefined : v);

    const rawApi = {
      apiVersion: '3.0',
      apiVersionCompatibleWith: ['3.0'],
      getArgument: (k) => __rsHostCall('getArgument', [String(k || '')]).then(unwrapMissingArg),
      setArgument: (k, v) => __rsHostCall('setArgument', [String(k || ''), v]),
      getArg: (k) => __rsHostCall('getArgument', [stripNs(k)]).then(unwrapMissingArg),
      setArg: (k, v) => __rsHostCall('setArgument', [stripNs(k), v]),

      pluginStorage: makeStore('pluginStorage'),
      safeLocalStorage: makeStore('safeLocalStorage'),
      getLocalPluginStorage: async () => ({
        __classType: 'REMOTE_REQUIRED',
        ...makeStore('localPluginStorage'),
      }),

      addRisuReplacer: async (mode, fn) => {
        if (typeof fn !== 'function') return;
        if (mode !== 'beforeRequest' && mode !== 'afterRequest') {
          throw new Error(`replacer handler named ${mode} not found`);
        }
        const list = state.hooks[mode];
        list.push(fn);
        addUnload(() => {
          const idx = list.indexOf(fn);
          if (idx >= 0) list.splice(idx, 1);
        });
        notifyHostHooksChanged();
      },
      removeRisuReplacer: async (mode, fn) => {
        const list = state.hooks[mode];
        if (!Array.isArray(list)) return;
        for (let i = list.length - 1; i >= 0; i -= 1) {
          if (!fn || list[i] === fn) list.splice(i, 1);
        }
        notifyHostHooksChanged();
      },

      addRisuScriptHandler: async (mode, fn) => {
        if (typeof fn !== 'function') return;
        const key = `edit${mode}`;
        const list = state.hooks[key];
        if (!Array.isArray(list)) throw new Error(`script handler named ${mode} not found`);
        list.push(fn);
        addUnload(() => {
          const idx = list.indexOf(fn);
          if (idx >= 0) list.splice(idx, 1);
        });
        notifyHostHooksChanged();
      },
      removeRisuScriptHandler: async (mode, fn) => {
        const list = state.hooks[`edit${mode}`];
        if (!Array.isArray(list)) return;
        for (let i = list.length - 1; i >= 0; i -= 1) {
          if (!fn || list[i] === fn) list.splice(i, 1);
        }
        notifyHostHooksChanged();
      },

      addRisuChatListener: async (modeOrFn, fn) => {
        let mode = modeOrFn;
        let listener = fn;
        if (typeof modeOrFn === 'function' && fn === undefined) {
          mode = 'output';
          listener = modeOrFn;
        }
        if (mode !== 'output') throw new Error(`chat listener mode ${mode} not found`);
        if (typeof listener !== 'function') return;
        state.hooks.chatOutput.push(listener);
        addUnload(() => {
          const idx = state.hooks.chatOutput.indexOf(listener);
          if (idx >= 0) state.hooks.chatOutput.splice(idx, 1);
        });
        notifyHostHooksChanged();
      },
      removeRisuChatListener: async (modeOrFn, fn) => {
        let mode = modeOrFn;
        let listener = fn;
        if (typeof modeOrFn === 'function' && fn === undefined) {
          mode = 'output';
          listener = modeOrFn;
        }
        if (mode !== 'output') return;
        for (let i = state.hooks.chatOutput.length - 1; i >= 0; i -= 1) {
          if (!listener || state.hooks.chatOutput[i] === listener) {
            state.hooks.chatOutput.splice(i, 1);
          }
        }
        notifyHostHooksChanged();
      },

      registerBodyIntercepter: async (cb) => {
        if (typeof cb !== 'function') return { id: '' };
        const id = `bi_${state.pluginName}_${++state.seq}`;
        const item = { id, fn: cb };
        state.hooks.bodyIntercepter.push(item);
        addUnload(() => {
          const idx = state.hooks.bodyIntercepter.indexOf(item);
          if (idx >= 0) state.hooks.bodyIntercepter.splice(idx, 1);
        });
        notifyHostHooksChanged();
        return { id };
      },
      unregisterBodyIntercepter: async (id) => {
        for (let i = state.hooks.bodyIntercepter.length - 1; i >= 0; i -= 1) {
          if (state.hooks.bodyIntercepter[i].id === String(id)) {
            state.hooks.bodyIntercepter.splice(i, 1);
          }
        }
        notifyHostHooksChanged();
      },

      registerSetting: async (name, cb, icon = '', iconType = 'none', providedId) => {
        const id = providedId || `set_${++state.seq}`;
        const ui = { id, kind: 'setting', name: String(name || '설정'), icon: String(icon || ''), iconType: iconType || 'none', location: 'setting' };
        const idx = state.uiItems.findIndex((u) => u.id === id);
        if (idx >= 0) state.uiItems[idx] = ui;
        else state.uiItems.push(ui);
        if (typeof cb === 'function') state.uiCallbacks.set(id, cb);
        notifyHostHooksChanged();
        return { id };
      },
      registerButton: async (opts, cb) => {
        const arg = opts && typeof opts === 'object' ? opts : {};
        const id = arg.id || `btn_${++state.seq}`;
        const ui = { id, kind: 'button', name: String(arg.name || 'GUI'), icon: String(arg.icon || ''), iconType: arg.iconType || 'none', location: arg.location || 'action' };
        const idx = state.uiItems.findIndex((u) => u.id === id);
        if (idx >= 0) state.uiItems[idx] = ui;
        else state.uiItems.push(ui);
        if (typeof cb === 'function') state.uiCallbacks.set(id, cb);
        notifyHostHooksChanged();
        return { id };
      },
      unregisterUIPart: async (id) => {
        const targetId = String(id);
        const idx = state.uiItems.findIndex((u) => u.id === targetId);
        if (idx >= 0) state.uiItems.splice(idx, 1);
        state.uiCallbacks.delete(targetId);
        state.chatPanels.delete(targetId);
        try {
          const sec = sharedMockDom.body.querySelector(`section[data-plugin-chat-panel="${targetId}"]`);
          if (sec) sec.remove();
        } catch (_) {}
        notifyHostHooksChanged();
      },

      setChatPanel: async (content, options = {}) => {
        const opts = options && typeof options === 'object' ? options : {};
        const panelId = String(opts.id || `${state.pluginName}:default`);
        const cleanSelector = `section[data-plugin-chat-panel="${panelId.replace(/"/g, '\\"')}"]`;
        if (content === null || content === '') {
          state.chatPanels.delete(panelId);
          try {
            const existing = sharedMockDom.body.querySelector(cleanSelector);
            if (existing) existing.remove();
          } catch (_) {}
          return { id: panelId };
        }
        if (typeof content !== 'string') throw new Error('content must be a string or null');
        const cls = typeof opts.className === 'string' ? opts.className : '';
        state.chatPanels.set(panelId, { id: panelId, className: cls, html: content });
        try {
          let sec = sharedMockDom.body.querySelector(cleanSelector);
          if (!sec) {
            sec = sharedMockDom.syncDoc.createElement('section');
            sec.setAttribute('data-plugin-chat-panel', panelId);
            if (cls) sec.setAttribute('class', cls);
            sharedMockDom.body.appendChild(sec);
          }
          sec.innerHTML = content;
        } catch (_) {}
        __native_host_event('chatPanel', JSON.stringify({ panelId, html: content }));
        return { id: panelId };
      },

      addPluginChannelListener: async (channelName, cb) => {
        if (typeof cb !== 'function') return false;
        const ch = String(channelName);
        let set = state.channels.get(ch);
        if (!set) { set = new Set(); state.channels.set(ch, set); }
        set.add(cb);
        addUnload(() => {
          const s = state.channels.get(ch);
          if (s) {
            s.delete(cb);
            if (!s.size) state.channels.delete(ch);
          }
        });
        return true;
      },
      removePluginChannelListener: async (channelName, cb) => {
        const ch = String(channelName);
        if (typeof cb === 'function') {
          const s = state.channels.get(ch);
          if (s) { s.delete(cb); if (!s.size) state.channels.delete(ch); }
        } else {
          state.channels.delete(ch);
        }
        return true;
      },
      unregisterPluginChannelListener: async (channelName, cb) => {
        const ch = String(channelName);
        if (typeof cb === 'function') {
          const s = state.channels.get(ch);
          if (s) { s.delete(cb); if (!s.size) state.channels.delete(ch); }
        } else {
          state.channels.delete(ch);
        }
        return true;
      },
      postPluginChannelMessage: (target, channel, msg) => __rsHostCall('ipcPost', [String(target || ''), String(channel || ''), msg]),

      nativeFetch: (url, opts) => makeHostFetch(url, opts, false),
      risuFetch: (url, opts) => makeHostFetch(url, opts, true),
      runLLMModel: (req) => __rsHostCall('runLLMModel', [req || {}]),

      getCurrentCharacterIndex: () => __rsHostCall('dbGetCurrentCharacterIndex', []),
      getCurrentChatIndex: () => __rsHostCall('dbGetCurrentChatIndex', []),
      getCharacter: () => __rsHostCall('dbGetCharacterActive', []),
      getChar: () => __rsHostCall('dbGetCharacterActive', []),
      setCharacter: (c) => __rsHostCall('dbSetCharacterActive', [c]),
      setChar: (c) => __rsHostCall('dbSetCharacterActive', [c]),
      getCharacterFromIndex: (idx) => __rsHostCall('dbGetCharacter', [Number(idx)]),
      setCharacterToIndex: (idx, c) => __rsHostCall('dbSetCharacter', [Number(idx), c]),
      getChat: () => __rsHostCall('dbGetChatActive', []),
      getCurrentChat: () => __rsHostCall('dbGetChatActive', []),
      setChat: (chat) => __rsHostCall('dbSetChatActive', [chat]),
      setCurrentChat: (chat) => __rsHostCall('dbSetChatActive', [chat]),
      getChatFromIndex: (cIdx, chIdx) => __rsHostCall('dbGetChat', [Number(cIdx), Number(chIdx)]),
      setChatToIndex: (cIdx, chIdx, chat) => __rsHostCall('dbSetChat', [Number(cIdx), Number(chIdx), chat]),
      getDatabase: (keys) => __rsHostCall('dbGetDatabase', [keys === undefined ? 'all' : keys]),
      parseRisuChat: (src, opts) => __rsHostCall('parseRisuChat', [String(src ?? ''), opts || {}]),
      setDatabaseLite: (patch) => __rsHostCall('dbSetDatabase', ['db.setDatabaseLite', patch || {}]),
      setDatabase: (patch) => __rsHostCall('dbSetDatabase', ['db.setDatabase', patch || {}]),
      loadPlugins: () => __rsHostCall('reloadPlugins', [state.pluginName]),
      reloadPlugins: () => __rsHostCall('reloadPlugins', [state.pluginName]),
      reload: () => __rsHostCall('reloadPlugins', [state.pluginName]),

      onUnload: async (cb) => { addUnload(cb); },
      getRootDocument: async () => asyncDoc,
      getRootContainer: async () => asyncDoc.body,
      getPluginRoot: async () => asyncDoc.body,
      createMutationObserver: async (cb) => sharedMockDom.createMutationObserver(cb),
      showContainer: async () => {
        state.liveGui.open = true;
        state.liveGui.openSeq += 1;
        __native_host_event('showContainer', JSON.stringify({ openSeq: state.liveGui.openSeq }));
        return true;
      },
      hideContainer: async () => {
        state.liveGui.open = false;
        __native_host_event('hideContainer', '{}');
        return true;
      },
      getRuntimeInfo: async () => ({ apiVersion: '3.0', platform: 'risumote-backend', saveMethod: 'local' }),
      requestPluginPermission: async () => true,
      unwarpSafeArray: async (a) => (Array.isArray(a) ? a : []),
      getColorScheme: async () => ({
        name: 'dark',
        type: 'dark',
        bgcolor: '#0f172a',
        darkbg: '#0b1220',
        borderc: '#334155',
        selected: '#3b82f6',
        draculared: '#ef4444',
        textcolor: '#e2e8f0',
        textcolor2: '#94a3b8',
        darkBorderc: '#1e293b',
        darkbuttonbg: '#1e293b',
        scheme: { type: 'dark', bgcolor: '#0f172a', textcolor: '#e2e8f0' },
      }),
      getTextTheme: async () => ({ name: 'standard', customTheme: {} }),
      changeColorScheme: async () => {},
      setColorScheme: async () => {},
      changeTextTheme: async () => {},
      setCustomTextTheme: async () => {},
      searchTranslationCache: async () => [],
      getTranslationCache: async () => null,
      getFetchLogs: async () => [],
      checkCharOrder: async () => {},
      readImage: async (p) => {
        const res = await __rsHostCall('assetReadImage', [String(p || '')]);
        return (res && res.__b64) ? decodeB64(res.__b64) : null;
      },
      readInlay: (id) => __rsHostCall('assetReadInlay', [String(id || '')]),
      saveAsset: (d) => __rsHostCall('assetSaveAsset', [packBinaryOrPass(d)]),
      createInlay: (d, opts) => __rsHostCall('assetCreateInlay', [packBinaryOrPass(d), opts || {}]),
      addProvider: async (name, fn, options) => {
        const pKey = String(name || '').trim();
        if (!pKey || typeof fn !== 'function') return;
        const rec = { fn, options: (options && typeof options === 'object') ? JSON.parse(JSON.stringify(options)) : {} };
        state.providers.set(pKey, rec);
        addUnload(() => {
          if (state.providers.get(pKey) === rec) {
            state.providers.delete(pKey);
            notifyHostHooksChanged();
          }
        });
        notifyHostHooksChanged();
      },
      registerMCP: async () => {},
      unregisterMCP: async () => {},
      addTTSPreprocessor: async () => {},
      addTTSPostprocessor: async () => {},
      alertError: async (msg) => {
        __native_console('warn', `[alertError] ${msg}`);
      },
      log: (...args) => {
        __native_console('log', formatArgs(args));
      },
    };

    function formatArgs(args) {
      return args.map((v) => {
        if (typeof v === 'string') return v;
        if (v instanceof Error) return globalThis.__rsFormatError ? globalThis.__rsFormatError(v) : (v.stack || v.message);
        try { return JSON.stringify(v); } catch (_) { return String(v); }
      }).join(' ');
    }

    const proxy = new Proxy(rawApi, {
      get(target, prop) {
        if (Reflect.has(target, prop)) return Reflect.get(target, prop);
        if (typeof prop === 'symbol' || prop === 'then' || prop === 'catch' || prop === 'finally' || prop === 'toJSON') {
          return undefined;
        }
        return async () => undefined;
      },
    });

    globalThis.risuai = globalThis.Risuai = globalThis.RisuAI = globalThis.risuApi = globalThis.risuAPI = proxy;
  };

  async function dispatchHostCommand(method, args) {
    const sharedMockDom = state.sharedMockDom;
    const frameMockDom = state.frameMockDom;
    switch (method) {
      case 'runEditInput': {
        let out = String(args.text ?? '');
        for (const fn of [...state.hooks.editinput]) {
          const res = await fn(out);
          if (typeof res === 'string') out = res;
        }
        return out;
      }
      case 'runEditProcess': {
        let msgs = Array.isArray(args.messages) ? args.messages.map((m) => ({ ...m })) : [];
        if (!state.hooks.editprocess.length) return { messages: msgs, changed: false };
        const chatMsgArr = Array.isArray(args.chatMessages) ? args.chatMessages : [];
        const chatIdToIndex = new Map();
        for (let ci = 0; ci < chatMsgArr.length; ci += 1) {
          const cid = chatMsgArr[ci] && chatMsgArr[ci].chatId ? String(chatMsgArr[ci].chatId).trim() : '';
          if (cid) chatIdToIndex.set(cid, ci);
        }
        let changed = false;
        for (const fn of [...state.hooks.editprocess]) {
          const nextMsgs = [];
          let seqChatIdx = 0;
          for (let i = 0; i < msgs.length; i += 1) {
            const msg = msgs[i];
            if (!msg || String(msg.role || '').toLowerCase() === 'system') {
              nextMsgs.push(msg);
              continue;
            }
            const memoKey = typeof msg.memo === 'string' ? msg.memo.trim() : '';
            const msgIdx = (memoKey && chatIdToIndex.has(memoKey)) ? chatIdToIndex.get(memoKey) : seqChatIdx;
            seqChatIdx += 1;
            const orig = String(msg.content ?? '');
            const res = await fn(orig);
            if (typeof res === 'string') {
              changed = true;
              if (res !== orig && /\{\{(?:#if|#when|getvar::|getchatvar::|chat_index|greater_equal::|equal::)/i.test(res)) {
                const evaluated = await __rsHostCall('evalCbs', [res, {
                  chatVars: args.chatVars || {},
                  charName: String(args.charName || 'Character'),
                  personaName: String(args.personaName || 'User'),
                  chatIndex: msgIdx,
                  lastMessageId: Math.max(0, chatMsgArr.length - 1),
                }]);
                if (!String(evaluated || '').trim()) {
                  continue;
                }
                msg.content = String(evaluated).replace(/^\r?\n/, '').replace(/\r?\n$/, '');
              } else {
                msg.content = res;
              }
            }
            nextMsgs.push(msg);
          }
          msgs = nextMsgs;
        }
        return { messages: msgs, changed };
      }
      case 'runBeforeRequest': {
        let msgs = Array.isArray(args.messages) ? args.messages.map((m) => ({ ...m })) : [];
        const mode = String(args.mode || 'model');
        for (const fn of [...state.hooks.beforeRequest]) {
          const inputCopy = msgs.map((m) => ({ ...m }));
          const res = await fn(inputCopy, mode);
          if (Array.isArray(res)) msgs = res;
          else if (res && typeof res === 'object' && Array.isArray(res.content)) msgs = res.content;
          else if (res === undefined) msgs = inputCopy;
        }
        return msgs;
      }
      case 'runBodyIntercepter': {
        let cur = args.body;
        const t = String(args.type || 'openai');
        for (const item of [...state.hooks.bodyIntercepter]) {
          const draft = JSON.parse(JSON.stringify(cur));
          const res = await item.fn(draft, t);
          if (res && typeof res === 'object' && !Array.isArray(res)) cur = res;
          else if (res === undefined && draft && typeof draft === 'object' && !Array.isArray(draft)) cur = draft;
        }
        return cur;
      }
      case 'runAfterRequest': {
        let out = String(args.text ?? '');
        const mode = String(args.mode || 'model');
        for (const fn of [...state.hooks.afterRequest]) {
          const res = await fn(out, mode);
          if (typeof res === 'string') out = res;
        }
        return out;
      }
      case 'runEditOutput': {
        let out = String(args.text ?? '');
        for (const fn of [...state.hooks.editoutput]) {
          const res = await fn(out);
          if (typeof res === 'string') out = res;
        }
        return out;
      }
      case 'runEditDisplay': {
        let out = String(args.text ?? '');
        for (const fn of [...state.hooks.editdisplay]) {
          const res = await fn(out);
          if (typeof res === 'string') out = res;
        }
        return out;
      }
      case 'runChatOutput': {
        for (const fn of [...state.hooks.chatOutput]) {
          await fn({
            char: args.char,
            chat: args.chat,
            characterIndex: Number(args.characterIndex),
            chatIndex: Number(args.chatIndex),
            messageIndex: Number(args.messageIndex),
          });
        }
        return true;
      }
      case 'invokeProvider': {
        const rec = state.providers.get(String(args.providerName || ''));
        if (!rec || typeof rec.fn !== 'function') {
          return { type: 'fail', result: 'Provider not found' };
        }
        return await rec.fn(args.req || {});
      }
      case 'deliverIpc': {
        const ch = String(args.channel || '');
        const set = state.channels.get(ch);
        if (set && set.size) {
          const meta = { sender: String(args.sender || ''), channel: ch };
          for (const cb of [...set]) {
            if (typeof cb === 'function') {
              await cb(args.message, meta);
            }
          }
        }
        return true;
      }
      case 'runUnloads': {
        for (const fn of [...state.trackedUnloads].reverse()) {
          try { await fn(); } catch (_) {}
        }
        return true;
      }
      case 'syncChatAndExtractSurface': {
        const obsCount = sharedMockDom.getObserverCount();
        if (obsCount > 0 && Array.isArray(args.messages)) {
          sharedMockDom.syncChatMessages(args.messages);
        }
        const hasRows = Boolean(sharedMockDom.chatScreen && sharedMockDom.chatScreen.childNodes && sharedMockDom.chatScreen.childNodes.length > 0);
        const proj = (obsCount > 0 || hasRows)
          ? sharedMockDom.extractChatSurfaceProjections()
          : { footersByChatId: {}, footersByIndex: {}, bodyHtmlByChatId: {} };
        return {
          obsCount,
          footersByChatId: proj.footersByChatId,
          footersByIndex: proj.footersByIndex,
          bodyHtmlByChatId: proj.bodyHtmlByChatId,
          styles: domLib.collectChatSurfaceStyles(sharedMockDom),
        };
      }
      case 'extractChatSurface': {
        const obsCount = sharedMockDom.getObserverCount();
        const hasRows = Boolean(sharedMockDom.chatScreen && sharedMockDom.chatScreen.childNodes && sharedMockDom.chatScreen.childNodes.length > 0);
        const proj = (obsCount > 0 || hasRows)
          ? sharedMockDom.extractChatSurfaceProjections()
          : { footersByChatId: {}, footersByIndex: {}, bodyHtmlByChatId: {} };
        return {
          obsCount,
          footersByChatId: proj.footersByChatId,
          footersByIndex: proj.footersByIndex,
          bodyHtmlByChatId: proj.bodyHtmlByChatId,
          styles: domLib.collectChatSurfaceStyles(sharedMockDom),
        };
      }
      case 'extractOverlayBlocks': {
        return domLib.extractOverlayBlocks(sharedMockDom);
      }
      case 'getOverlaySnapshot': {
        return getOverlaySnapshot();
      }
      case 'dispatchSurfaceAction': {
        const beforeHtml = domLib.extractOverlayBlocks(sharedMockDom).join('\n');
        if (Array.isArray(args.syncedMsgs) && args.syncedMsgs.length) {
          sharedMockDom.syncChatMessages(args.syncedMsgs);
        }
        const liveEl = sharedMockDom.findChatSurfaceInteractiveElement(args.matchOpts || {});
        let matchedLive = false;
        if (liveEl) {
          matchedLive = true;
          await sharedMockDom.dispatchSurfaceClick(liveEl, 24, 24);
        } else {
          const el = sharedMockDom.mountSurfaceActionElement(args.actionHtml || '', args.dataset || {}, {
            msgIndex: Number(args.msgIndex ?? -1),
            chatId: String(args.chatId || ''),
          });
          try {
            await sharedMockDom.dispatchSurfaceClick(el, 24, 24);
          } finally {
            if (el && el._rsTempWrapper) el._rsTempWrapper.remove();
            else if (el) el.remove();
          }
        }
        return { matchedLive, beforeHtml };
      }
      case 'dispatchRootWidgetClick': {
        const beforeOverlayHtml = domLib.extractOverlayBlocks(sharedMockDom).join('\n');
        const liveEl = sharedMockDom.findRootInteractiveElement(args.matchOpts || {});
        if (liveEl) {
          const et = String(args.eventType || 'click');
          if (et === 'input' || et === 'change') {
            await sharedMockDom.dispatchElementInput(liveEl, {
              value: args.value,
              checked: args.checked,
              eventType: et,
            });
          } else {
            await sharedMockDom.dispatchSurfaceClick(liveEl, Number(args.x) || 24, Number(args.y) || 24);
          }
          return { matchedLive: true, beforeOverlayHtml };
        }
        const el = sharedMockDom.mountSurfaceActionElement(args.actionHtml || '', args.dataset || {});
        try {
          await sharedMockDom.dispatchSurfaceClick(el, Number(args.x) || 24, Number(args.y) || 24);
        } finally {
          el.remove();
        }
        return { matchedLive: false, beforeOverlayHtml };
      }
      case 'dispatchRootWidgetDrag': {
        if (args.viewportWidth && args.viewportHeight) {
          sharedMockDom.setViewportSize(Number(args.viewportWidth), Number(args.viewportHeight));
        }
        const liveEl = sharedMockDom.findRootInteractiveElement(args.matchOpts || {});
        if (!liveEl) return { matchedLive: false };
        await sharedMockDom.dispatchPointerDrag(liveEl, {
          startX: Number(args.startX) || 0,
          startY: Number(args.startY) || 0,
          endX: Number(args.endX) || 0,
          endY: Number(args.endY) || 0,
          steps: 4,
        });
        return { matchedLive: true };
      }
      case 'prepareFloatingPopupWidgets': {
        if (args.autoExpand !== false) {
          const rootNode = sharedMockDom.documentElement || sharedMockDom.body;
          const sec = rootNode && typeof rootNode.querySelector === 'function'
            ? rootNode.querySelector('.x-risu-am-generation-count')
            : null;
          if (sec) {
            const xExp = sec.getAttribute('x-am-expanded');
            const dExp = sec.getAttribute('data-am-expanded');
            if (xExp !== 'true' && dExp !== 'true') {
              const toggleBtn = sec.querySelector('[data-am-runtime-generation-count-action="toggle"]');
              if (toggleBtn) {
                await sharedMockDom.dispatchSurfaceClick(toggleBtn, 24, 24);
              }
            }
          }
        }
        return true;
      }
      case 'getRootFloatingWidgets': {
        if (!sharedMockDom || (!sharedMockDom.body && !sharedMockDom.documentElement)) return null;
        const sharedLiveGui = frameMockDom === sharedMockDom ? state.liveGui : null;
        const styles = domLib.collectMockDomStyles(sharedMockDom);
        const blocks = [];
        let nonIdleBlockCount = 0;
        let idleOnlyBlockCount = 0;
        const topNodes = [];
        const seenNodes = new Set();
        for (const ch of (sharedMockDom.body ? sharedMockDom.body.children : [])) {
          if (ch && !seenNodes.has(ch)) { seenNodes.add(ch); topNodes.push(ch); }
        }
        for (const ch of (sharedMockDom.documentElement ? sharedMockDom.documentElement.children : [])) {
          if (!ch || ch === sharedMockDom.head || ch === sharedMockDom.body || seenNodes.has(ch)) continue;
          seenNodes.add(ch);
          topNodes.push(ch);
        }
        for (const ch of topNodes) {
          if (!ch || ch === sharedMockDom.chatScreen || ch.tagName === 'STYLE' || ch.tagName === 'SCRIPT') continue;
          if (domLib.isNodeVisiblyHidden(ch)) continue;
          if (typeof ch.hasAttribute === 'function' && ch.hasAttribute('data-plugin-chat-panel')) continue;
          if (sharedLiveGui && sharedLiveGui.open) {
            const isAmWidget = typeof ch.hasAttribute === 'function' && (
              ch.hasAttribute('data-am-floating-viewport') ||
              ch.hasAttribute('data-am-count-region') ||
              ch.hasAttribute('data-am-toast-region')
            );
            if (!isAmWidget && (!sharedLiveGui.preOpenNodes.has(ch) || sharedLiveGui.preOpenStates.has(ch))) {
              continue;
            }
          }
          if (typeof ch.hasAttribute === 'function' && ch.hasAttribute('data-am-floating-viewport')) {
            const subBlocks = [];
            for (const sub of ch.children || []) {
              if (!sub || sub.tagName === 'STYLE' || sub.tagName === 'SCRIPT' || domLib.isNodeVisiblyHidden(sub)) continue;
              if (!domLib.hasVisibleContent(sub)) continue;
              subBlocks.push(sub.outerHTML);
            }
            if (subBlocks.length) {
              blocks.push(...subBlocks);
              nonIdleBlockCount += subBlocks.length;
            }
            continue;
          }
          const countReg = typeof ch.querySelector === 'function' ? ch.querySelector('[data-am-count-region]') : null;
          const toastReg = typeof ch.querySelector === 'function' ? ch.querySelector('[data-am-toast-region]') : null;
          const isIdleAmCount = Boolean(
            countReg &&
            countReg.getAttribute('x-am-count-visible') === 'false' &&
            (!toastReg || !(toastReg.innerHTML || '').trim())
          );
          if (!args.includeIdleWidgets && isIdleAmCount) continue;
          if (!domLib.hasVisibleContent(ch)) continue;
          blocks.push(ch.outerHTML);
          if (isIdleAmCount) idleOnlyBlockCount += 1;
          else nonIdleBlockCount += 1;
        }
        recordModalCatalog(sharedMockDom);
        const modals = getKnownModalsList();
        const containerVisible = Boolean(state.liveGui.open && frameMockDom && frameMockDom.hasVisibleLiveGuiContent());
        return {
          blocks,
          styles,
          modals,
          fromIdleInclude: Boolean(args.includeIdleWidgets && idleOnlyBlockCount > 0 && nonIdleBlockCount === 0),
          containerVisible,
          liveOpen: state.liveGui.open,
          liveOpenSeq: state.liveGui.openSeq,
          liveAttached: state.liveGui.attached,
          liveEntryId: state.liveGui.activeEntryId,
        };
      }
      // ---- Live GUI operations on frameMockDom ----
      case 'liveSnapshotPreOpenAndRunEntry': {
        const live = state.liveGui;
        domLib.snapshotPreOpenState({ liveGui: live }, frameMockDom);
        live.open = true;
        live.attached = false;
        live.activeEntryId = String(args.entryId || '');
        const pendingBefore = pendingWork();
        const isPainted = () => frameMockDom.hasVisibleLiveGuiContent();
        const cb = state.uiCallbacks.get(live.activeEntryId);
        let runError = '';
        if (typeof cb === 'function') {
          runError = await runUiHandler(() => cb(), 8000, isPainted);
          // Plugins that build their screen once (React roots, cached panels) only un-hide it
          // on later opens. The viewer took that screen out of the document when it was closed,
          // so put it back if the plugin did not draw a new one.
          const detached = live.detachedNodes;
          for (let waited = 0; detached.length && !isPainted() && waited < 160; waited += 20) await sleep(20);
          if (detached.length && !isPainted()) {
            for (const { node, parent } of detached) {
              if (!node.parentNode) parent.appendChild(node);
            }
          }
        }
        live.detachedNodes = [];
        return { runError, pendingBefore, openSeq: live.openSeq };
      }
      case 'liveAttachState': {
        state.liveGui.attached = true;
        state.liveGui.activeEntryId = '';
        return { openSeq: state.liveGui.openSeq };
      }
      case 'liveSerialize': {
        const snap = frameMockDom.serializeLiveGuiDom();
        state.liveGui.snapSeq += 1;
        return {
          styles: snap.styles || [],
          html: snap.html || '',
          rootAttrs: snap.rootAttrs || null,
          snapSeq: state.liveGui.snapSeq,
          ...liveStateFields(),
        };
      }
      case 'liveProbe': {
        return liveStateFields();
      }
      case 'liveDispatchEvent': {
        const pendingBefore = pendingWork();
        const el = args.nodeId ? frameMockDom.findElementByNodeId(Number(args.nodeId)) : null;
        let matched = Boolean(el);
        let handler = null;
        if (args.eventType === 'keydown' || args.eventType === 'keyup') {
          const keyInit = {
            key: String(args.key || ''),
            code: String(args.code || ''),
            altKey: Boolean(args.altKey),
            ctrlKey: Boolean(args.ctrlKey),
            metaKey: Boolean(args.metaKey),
            shiftKey: Boolean(args.shiftKey),
          };
          handler = async () => {
            const res = await frameMockDom.dispatchKeyboard(el, args.eventType, keyInit);
            if (!(res && res.defaultPrevented) && sharedMockDom !== frameMockDom) {
              await sharedMockDom.dispatchKeyboard(sharedMockDom.body, args.eventType, keyInit);
            }
          };
          matched = true;
        } else if (el && (args.eventType === 'input' || args.eventType === 'change')) {
          handler = () => frameMockDom.dispatchElementInput(el, {
            value: args.value,
            checked: args.checked,
            eventType: args.eventType,
            fireClick: Boolean(args.fireClick),
          });
        } else if (el) {
          handler = () => frameMockDom.dispatchSurfaceClick(el, Number(args.x) || 24, Number(args.y) || 24);
        }
        const error = handler ? await runUiHandler(handler, 2500) : '';
        return { matched, pendingBefore, error };
      }
      case 'liveDispatchFiles': {
        const nid = Number(args.nodeId) || 0;
        const remembered = state.liveGui.filePickTargets.get(nid);
        let targetDom = frameMockDom;
        let el = null;
        if (remembered && remembered.element) {
          el = remembered.element;
          targetDom = remembered.dom === 'root' ? sharedMockDom : frameMockDom;
        } else {
          el = frameMockDom.findElementByNodeId(nid);
          if (!el && sharedMockDom !== frameMockDom) {
            el = sharedMockDom.findElementByNodeId(nid);
            targetDom = sharedMockDom;
          }
        }
        const fileObjs = (Array.isArray(args.files) ? args.files : []).map((f) => new File(
          [decodeB64(f.dataB64)],
          String(f.name || 'file'),
          { type: String(f.type || ''), lastModified: Number(f.lastModified) || Date.now() }
        ));
        const pendingBefore = pendingWork();
        if (!el) return { matched: false, pendingBefore };
        const error = await runUiHandler(() => targetDom.dispatchFileSelection(el, fileObjs), 5000);
        state.liveGui.filePickTargets.delete(nid);
        return { matched: true, pendingBefore, error };
      }
      case 'liveCloseAttachedEscape': {
        if (state.liveGui.open) {
          const res = await frameMockDom.dispatchKeyboard(null, 'keydown', { key: 'Escape', code: 'Escape' });
          if (state.liveGui.open && !(res && res.defaultPrevented) && sharedMockDom !== frameMockDom) {
            await sharedMockDom.dispatchKeyboard(sharedMockDom.body, 'keydown', { key: 'Escape', code: 'Escape' });
          }
        }
        return { open: state.liveGui.open };
      }
      case 'liveCloseAttachedClick': {
        if (state.liveGui.open && frameMockDom.documentElement) {
          const closeBtn = frameMockDom.documentElement.querySelector([
            'button[aria-label="닫기"]', 'button[title="닫기"]',
            'button[aria-label="Close"]', 'button[aria-label="close"]', 'button[title="Close"]',
            '[data-dialog-close]', '[data-close]', '[data-dismiss]',
          ].join(', '));
          if (closeBtn && !closeBtn.disabled) {
            await frameMockDom.dispatchSurfaceClick(closeBtn, 24, 24);
          }
        }
        return { open: state.liveGui.open };
      }
      case 'liveCloseFinish': {
        // A plugin that hid its own container left its document the way it wants to find it
        // next time (RisuAI never touches a plugin iframe's DOM), so only tidy up after a
        // viewer that was closed from outside.
        if (!args.attached && state.liveGui.open) {
          state.liveGui.detachedNodes = domLib.removeLiveGuiEntryNodes(state.liveGui, frameMockDom);
        }
        state.liveGui.open = false;
        state.liveGui.attached = false;
        state.liveGui.activeEntryId = '';
        state.liveGui.preOpenNodes.clear();
        state.liveGui.preOpenStates.clear();
        return { ok: true, attached: Boolean(args.attached) };
      }
      default:
        throw new Error(`Unknown host->VM method: ${method}`);
    }
  }

  globalThis.__rsInvokeFromHost = function(reqId, method, argsJson) {
    let args = {};
    try { args = argsJson ? JSON.parse(argsJson) : {}; } catch (_) {}
    Promise.resolve()
      .then(() => dispatchHostCommand(method, args))
      .then((res) => {
        __native_reply(reqId, true, JSON.stringify(res === undefined ? null : res));
      })
      .catch((err) => {
        const msg = globalThis.__rsFormatError
          ? globalThis.__rsFormatError(err)
          : (err && err.stack ? String(err.stack) : (err && err.message ? String(err.message) : String(err)));
        __native_reply(reqId, false, JSON.stringify({ error: msg }));
      });
  };
})();
