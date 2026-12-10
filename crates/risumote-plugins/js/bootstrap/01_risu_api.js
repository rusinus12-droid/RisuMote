// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt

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
      runEmbedding: (req) => __rsHostCall('runEmbedding', [req || {}]),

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
