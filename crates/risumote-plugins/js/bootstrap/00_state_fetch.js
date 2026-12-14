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
    activeProviderCalls: new Map(), // callId -> AbortController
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
      providerDetails: Array.from(state.providers.entries()).map(([name, rec]) => ({
        name,
        options: (rec && rec.options) || {},
      })),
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
