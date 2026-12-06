// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
// Pure-JS Web API Shims backed by native QuickJS host bindings (__native_*)
(function() {
  'use strict';

  function toU8(v) {
    if (!v) return new Uint8Array(0);
    if (v instanceof Uint8Array && v.byteOffset === 0 && v.byteLength === v.buffer.byteLength) return v;
    if (v instanceof Uint8Array) return new Uint8Array(v.buffer.slice(v.byteOffset, v.byteOffset + v.byteLength));
    if (ArrayBuffer.isView(v)) return new Uint8Array(v.buffer.slice(v.byteOffset, v.byteOffset + v.byteLength));
    if (v instanceof ArrayBuffer) return new Uint8Array(v.slice(0));
    if (typeof v === 'string') return __native_utf8_encode(v);
    return new Uint8Array(0);
  }

  function u8ToArrayBuffer(u8) {
    const c = toU8(u8);
    return c.buffer.slice(c.byteOffset, c.byteOffset + c.byteLength);
  }

  globalThis.__rsToU8 = toU8;

  // ---- Async Host Call Promise Bridge ----
  let nextCallId = 1;
  const pendingHostCalls = new Map();
  // Calls that mean "the plugin is still working on this screen". Counted inside the VM so the
  // number is always consistent with the code that has (or has not yet) run after a call: the
  // live GUI uses it to tell a finished render from one that is still waiting for data.
  const WORK_OPS = new Set([
    'storeGet', 'storeSet', 'storeRemove', 'storeClear', 'storeKeys', 'fetch', 'runLLMModel',
    'dbGetCurrentCharacterIndex', 'dbGetCurrentChatIndex', 'dbGetCharacterActive', 'dbSetCharacterActive',
    'dbGetCharacter', 'dbSetCharacter', 'dbGetChatActive', 'dbSetChatActive', 'dbGetChat', 'dbSetChat',
    'dbGetDatabase', 'dbSetDatabase', 'parseRisuChat',
  ]);
  let pendingWorkOps = 0;
  globalThis.__rsPendingWorkOps = () => pendingWorkOps;

  globalThis.__rsHostCall = function(op, args) {
    return new Promise((resolve, reject) => {
      const id = nextCallId++;
      const isWork = WORK_OPS.has(op);
      try {
        const payload = JSON.stringify(args === undefined ? [] : args);
        pendingHostCalls.set(id, { resolve, reject, isWork });
        __native_dispatch(id, String(op), payload);
        if (isWork) pendingWorkOps += 1;
      } catch (e) {
        pendingHostCalls.delete(id);
        reject(e);
      }
    });
  };

  globalThis.__rsResolveCall = function(callId, ok, payload, isParsed) {
    const p = pendingHostCalls.get(callId);
    if (!p) return;
    pendingHostCalls.delete(callId);
    if (p.isWork) pendingWorkOps -= 1;
    let data = undefined;
    if (isParsed === true) {
      data = payload;
    } else if (typeof payload === 'string' && payload.length > 0) {
      try {
        data = JSON.parse(payload);
      } catch (e) {
        if (ok) {
          const err = new Error('Host response JSON parse failed: ' + (e && e.message ? e.message : String(e)));
          p.reject(err);
          return;
        }
        data = payload;
      }
    } else if (payload !== undefined) {
      data = payload;
    }
    if (ok) {
      p.resolve(data);
    } else {
      const msg = (data && typeof data === 'object' && data.error) ? String(data.error) : String(data || 'Host call failed');
      const err = new Error(msg);
      if (data && typeof data === 'object' && data.name) err.name = String(data.name);
      p.reject(err);
    }
  };

  // ---- Timers ----
  let nextTimerId = 1;
  const activeTimers = new Map();

  function setTimeoutImpl(fn, ms, ...args) {
    if (typeof fn !== 'function') {
      const code = String(fn ?? '');
      fn = () => (0, eval)(code);
    }
    const id = nextTimerId++;
    const delay = Math.max(0, Number(ms) || 0);
    activeTimers.set(id, { fn, args, interval: false });
    __native_set_timer(id, delay, false);
    return id;
  }

  function clearTimeoutImpl(id) {
    const n = Number(id);
    if (!activeTimers.has(n)) return;
    activeTimers.delete(n);
    __native_clear_timer(n);
  }

  function setIntervalImpl(fn, ms, ...args) {
    if (typeof fn !== 'function') {
      const code = String(fn ?? '');
      fn = () => (0, eval)(code);
    }
    const id = nextTimerId++;
    const delay = Math.max(1, Number(ms) || 1);
    activeTimers.set(id, { fn, args, interval: true });
    __native_set_timer(id, delay, true);
    return id;
  }

  function clearIntervalImpl(id) {
    clearTimeoutImpl(id);
  }

  // ---- Error Formatting & Stack Trace Polyfill ----
  function formatErrorObj(e) {
    if (!e || typeof e !== 'object') return String(e ?? 'Error');
    const name = String(e.name || 'Error');
    const msg = e.message !== undefined && e.message !== null ? String(e.message) : '';
    const header = msg ? `${name}: ${msg}` : name;
    const stack = typeof e.stack === 'string' ? e.stack.trim() : '';
    if (!stack) return header;
    if (stack.startsWith(header) || stack.startsWith(`${name}:`)) return stack;
    return `${header}\n${stack}`;
  }
  globalThis.__rsFormatError = formatErrorObj;

  if (typeof Error.captureStackTrace !== 'function') {
    Error.captureStackTrace = function captureStackTrace(target, ctorOpt) {
      if (!target || typeof target !== 'object') return;
      const err = new Error();
      let st = typeof err.stack === 'string' ? err.stack : '';
      if (ctorOpt && typeof ctorOpt === 'function' && ctorOpt.name && st) {
        const lines = st.split('\n');
        const idx = lines.findIndex((l) => l.includes(`at ${ctorOpt.name} `) || l.includes(`at ${ctorOpt.name}(`));
        if (idx >= 0) st = lines.slice(idx + 1).join('\n');
      }
      try {
        Object.defineProperty(target, 'stack', { value: st, writable: true, configurable: true });
      } catch (_) {
        target.stack = st;
      }
    };
  }

  globalThis.__rsFireTimer = function(timerId, isInterval) {
    const entry = activeTimers.get(timerId);
    if (!entry) return;
    if (!isInterval) activeTimers.delete(timerId);
    try {
      entry.fn(...entry.args);
    } catch (e) {
      __native_console('error', `timer error: ${formatErrorObj(e)}`);
    }
  };

  globalThis.setTimeout = setTimeoutImpl;
  globalThis.clearTimeout = clearTimeoutImpl;
  globalThis.setInterval = setIntervalImpl;
  globalThis.clearInterval = clearIntervalImpl;
  globalThis.requestAnimationFrame = (fn) => setTimeoutImpl(() => fn(performance.now()), 16);
  globalThis.cancelAnimationFrame = (id) => clearTimeoutImpl(id);
  if (typeof globalThis.queueMicrotask !== 'function') {
    globalThis.queueMicrotask = (fn) => Promise.resolve().then(fn);
  }

  // ---- Console & Performance ----
  function formatArgs(args) {
    return args.map((v) => {
      if (typeof v === 'string') return v;
      if (v instanceof Error || (v && typeof v === 'object' && typeof v.message === 'string' && typeof v.stack === 'string')) {
        return formatErrorObj(v);
      }
      try { return JSON.stringify(v); } catch (_) { return String(v); }
    }).join(' ');
  }

  function emitConsole(level, text) {
    __native_console(level, text);
    __native_host_event('console', JSON.stringify({ level, text }));
  }

  const consoleTimers = new Map();
  const consoleCounts = new Map();

  globalThis.console = {
    log: (...a) => emitConsole('log', formatArgs(a)),
    info: (...a) => emitConsole('info', formatArgs(a)),
    warn: (...a) => emitConsole('warn', formatArgs(a)),
    error: (...a) => emitConsole('error', formatArgs(a)),
    debug: () => {},
    trace: (...a) => {
      const label = a.length ? formatArgs(a) : 'Trace';
      const st = new Error().stack || '';
      emitConsole('log', st ? `${label}\n${st}` : label);
    },
    dir: (...a) => emitConsole('log', formatArgs(a)),
    group: (...a) => { if (a.length) emitConsole('log', formatArgs(a)); },
    groupCollapsed: (...a) => { if (a.length) emitConsole('log', formatArgs(a)); },
    groupEnd: () => {},
    assert: (cond, ...a) => {
      if (!cond) {
        emitConsole('error', a.length ? `Assertion failed: ${formatArgs(a)}` : 'Assertion failed');
      }
    },
    time: (label = 'default') => {
      consoleTimers.set(String(label), __native_now_ms());
    },
    timeLog: (label = 'default', ...a) => {
      const k = String(label);
      const t0 = consoleTimers.get(k);
      if (t0 === undefined) return;
      const elapsed = (__native_now_ms() - t0).toFixed(2);
      const extra = a.length ? ` ${formatArgs(a)}` : '';
      emitConsole('log', `${k}: ${elapsed}ms${extra}`);
    },
    timeEnd: (label = 'default') => {
      const k = String(label);
      const t0 = consoleTimers.get(k);
      if (t0 === undefined) return;
      consoleTimers.delete(k);
      const elapsed = (__native_now_ms() - t0).toFixed(2);
      emitConsole('log', `${k}: ${elapsed}ms`);
    },
    table: (data) => emitConsole('log', formatArgs([data])),
    count: (label = 'default') => {
      const k = String(label);
      const next = (consoleCounts.get(k) || 0) + 1;
      consoleCounts.set(k, next);
      emitConsole('log', `${k}: ${next}`);
    },
    countReset: (label = 'default') => {
      consoleCounts.delete(String(label));
    },
    clear: () => {},
  };

  const perfEntries = [];
  globalThis.performance = {
    now: () => __native_now_ms(),
    timeOrigin: Date.now() - __native_now_ms(),
    mark: (name, opts) => {
      const startTime = (opts && typeof opts.startTime === 'number') ? opts.startTime : __native_now_ms();
      const entry = { name: String(name ?? ''), entryType: 'mark', startTime, duration: 0, detail: opts ? opts.detail : undefined };
      if (perfEntries.length >= 256) perfEntries.shift();
      perfEntries.push(entry);
      return entry;
    },
    measure: (name, startOrOpts, _endMark) => {
      const startTime = __native_now_ms();
      const detail = (startOrOpts && typeof startOrOpts === 'object') ? startOrOpts.detail : undefined;
      const entry = { name: String(name ?? ''), entryType: 'measure', startTime, duration: 0, detail };
      if (perfEntries.length >= 256) perfEntries.shift();
      perfEntries.push(entry);
      return entry;
    },
    clearMarks: (name) => {
      const target = name === undefined ? null : String(name);
      for (let i = perfEntries.length - 1; i >= 0; i -= 1) {
        if (perfEntries[i].entryType === 'mark' && (target === null || perfEntries[i].name === target)) {
          perfEntries.splice(i, 1);
        }
      }
    },
    clearMeasures: (name) => {
      const target = name === undefined ? null : String(name);
      for (let i = perfEntries.length - 1; i >= 0; i -= 1) {
        if (perfEntries[i].entryType === 'measure' && (target === null || perfEntries[i].name === target)) {
          perfEntries.splice(i, 1);
        }
      }
    },
    getEntries: () => perfEntries.slice(),
    getEntriesByName: (name, type) => perfEntries.filter((e) => e.name === String(name) && (!type || e.entryType === String(type))),
    getEntriesByType: (type) => perfEntries.filter((e) => e.entryType === String(type)),
  };

  // ---- TextEncoder / TextDecoder / atob / btoa ----
  class TextEncoder {
    constructor() { this.encoding = 'utf-8'; }
    encode(str = '') { return __native_utf8_encode(String(str ?? '')); }
    encodeInto(src, dest) {
      const u8 = this.encode(src);
      const written = Math.min(u8.length, dest.length);
      dest.set(u8.subarray(0, written));
      return { read: String(src ?? '').length, written };
    }
  }

  class TextDecoder {
    constructor(encoding = 'utf-8', options = {}) {
      this.encoding = String(encoding || 'utf-8').toLowerCase();
      this.fatal = Boolean(options && options.fatal);
      this.ignoreBOM = Boolean(options && options.ignoreBOM);
    }
    decode(input = new Uint8Array(0)) {
      if (!input) return '';
      return __native_utf8_decode(toU8(input), this.encoding);
    }
  }

  globalThis.TextEncoder = TextEncoder;
  globalThis.TextDecoder = TextDecoder;
  globalThis.atob = (b64) => {
    const u8 = __native_b64_decode(String(b64 ?? ''));
    let out = '';
    for (let i = 0; i < u8.length; i += 1) out += String.fromCharCode(u8[i]);
    return out;
  };
  globalThis.btoa = (bin) => {
    const s = String(bin ?? '');
    const u8 = new Uint8Array(s.length);
    for (let i = 0; i < s.length; i += 1) {
      const c = s.charCodeAt(i);
      if (c > 0xff) throw new DOMException('InvalidCharacterError: string contains characters outside Latin1 range', 'InvalidCharacterError');
      u8[i] = c;
    }
    return __native_b64_encode(u8);
  };

  // ---- DOMException & AbortController / AbortSignal ----
  class DOMException extends Error {
    constructor(message = '', name = 'Error') {
      super(String(message));
      this.name = String(name || 'Error');
    }
  }
  globalThis.DOMException = DOMException;

  class AbortSignal {
    constructor() {
      this.aborted = false;
      this.reason = undefined;
      this._listeners = new Set();
      this.onabort = null;
    }
    addEventListener(type, fn) {
      if (type === 'abort' && typeof fn === 'function') this._listeners.add(fn);
    }
    removeEventListener(type, fn) {
      if (type === 'abort') this._listeners.delete(fn);
    }
    dispatchEvent(ev) {
      if (!ev || String(ev.type || '') !== 'abort') return true;
      if (typeof this.onabort === 'function') {
        try { this.onabort(ev); } catch (_) {}
      }
      for (const fn of [...this._listeners]) {
        try { fn.call(this, ev); } catch (_) {}
      }
      return true;
    }
    throwIfAborted() {
      if (this.aborted) throw this.reason;
    }
    static abort(reason) {
      const s = new AbortSignal();
      s.aborted = true;
      s.reason = reason !== undefined ? reason : new DOMException('The operation was aborted.', 'AbortError');
      return s;
    }
    static timeout(ms) {
      const c = new AbortController();
      setTimeoutImpl(() => c.abort(new DOMException('The operation timed out.', 'TimeoutError')), ms);
      return c.signal;
    }
    static any(signals) {
      const c = new AbortController();
      for (const sig of Array.from(signals || [])) {
        if (!sig) continue;
        if (sig.aborted) {
          c.abort(sig.reason);
          return c.signal;
        }
        if (typeof sig.addEventListener === 'function') {
          sig.addEventListener('abort', () => c.abort(sig.reason));
        }
      }
      return c.signal;
    }
  }

  class AbortController {
    constructor() {
      this.signal = new AbortSignal();
    }
    abort(reason) {
      if (this.signal.aborted) return;
      this.signal.aborted = true;
      this.signal.reason = reason !== undefined ? reason : new DOMException('The operation was aborted.', 'AbortError');
      const ev = { type: 'abort', target: this.signal };
      if (typeof this.signal.onabort === 'function') {
        try { this.signal.onabort(ev); } catch (_) {}
      }
      for (const fn of [...this.signal._listeners]) {
        try { fn.call(this.signal, ev); } catch (_) {}
      }
    }
  }
  globalThis.AbortSignal = AbortSignal;
  globalThis.AbortController = AbortController;

  // ---- structuredClone ----
  function structuredCloneImpl(value, seen = new WeakMap()) {
    if (value === null || typeof value !== 'object') return value;
    if (seen.has(value)) return seen.get(value);
    if (value instanceof Date) return new Date(value.getTime());
    if (value instanceof RegExp) return new RegExp(value.source, value.flags);
    if (value instanceof DataView) {
      return new DataView(value.buffer.slice(value.byteOffset, value.byteOffset + value.byteLength));
    }
    if (ArrayBuffer.isView(value)) {
      const Ctor = value.constructor;
      if (typeof Ctor === 'function') {
        return new Ctor(value);
      }
      return new Uint8Array(value.buffer.slice(value.byteOffset, value.byteOffset + value.byteLength));
    }
    if (value instanceof ArrayBuffer) return value.slice(0);
    if (typeof File !== 'undefined' && value instanceof File) {
      return new File([value._u8], value.name, { type: value.type, lastModified: value.lastModified });
    }
    if (typeof Blob !== 'undefined' && value instanceof Blob) {
      return new Blob([value._u8], { type: value.type });
    }
    if (value instanceof Error) {
      const Ctor = value.constructor === DOMException
        ? DOMException
        : (typeof globalThis[value.name] === 'function' ? globalThis[value.name] : Error);
      const cloned = Ctor === DOMException
        ? new DOMException(value.message, value.name)
        : new Ctor(value.message);
      if (value.name) cloned.name = value.name;
      if (value.stack) cloned.stack = value.stack;
      return cloned;
    }
    if (value instanceof Map) {
      const m = new Map();
      seen.set(value, m);
      for (const [k, v] of value.entries()) m.set(structuredCloneImpl(k, seen), structuredCloneImpl(v, seen));
      return m;
    }
    if (value instanceof Set) {
      const s = new Set();
      seen.set(value, s);
      for (const v of value.values()) s.add(structuredCloneImpl(v, seen));
      return s;
    }
    if (Array.isArray(value)) {
      const arr = [];
      seen.set(value, arr);
      for (let i = 0; i < value.length; i += 1) arr[i] = structuredCloneImpl(value[i], seen);
      return arr;
    }
    const obj = {};
    seen.set(value, obj);
    for (const k of Object.keys(value)) obj[k] = structuredCloneImpl(value[k], seen);
    return obj;
  }
  globalThis.structuredClone = (v) => structuredCloneImpl(v);

  // ---- URL & URLSearchParams ----
  class URLSearchParams {
    constructor(init = '') {
      this._pairs = [];
      this._onChange = null;
      if (typeof init === 'string') {
        const s = init.startsWith('?') ? init.slice(1) : init;
        if (s) {
          for (const part of s.split('&')) {
            if (!part) continue;
            const eq = part.indexOf('=');
            const k = decodeURIComponent((eq >= 0 ? part.slice(0, eq) : part).replace(/\+/g, ' '));
            const v = eq >= 0 ? decodeURIComponent(part.slice(eq + 1).replace(/\+/g, ' ')) : '';
            this._pairs.push([k, v]);
          }
        }
      } else if (init instanceof URLSearchParams) {
        for (const [k, v] of init._pairs) this._pairs.push([k, v]);
      } else if (Array.isArray(init)) {
        for (const item of init) {
          if (Array.isArray(item) && item.length >= 2) this._pairs.push([String(item[0]), String(item[1])]);
        }
      } else if (init && typeof init === 'object') {
        for (const [k, v] of Object.entries(init)) this._pairs.push([String(k), String(v)]);
      }
    }
    _sync() { if (typeof this._onChange === 'function') this._onChange(this.toString()); }
    append(k, v) { this._pairs.push([String(k), String(v)]); this._sync(); }
    delete(k) { const ks = String(k); this._pairs = this._pairs.filter(([a]) => a !== ks); this._sync(); }
    get(k) { const ks = String(k); const h = this._pairs.find(([a]) => a === ks); return h ? h[1] : null; }
    getAll(k) { const ks = String(k); return this._pairs.filter(([a]) => a === ks).map(([, b]) => b); }
    has(k) { const ks = String(k); return this._pairs.some(([a]) => a === ks); }
    set(k, v) {
      const ks = String(k), vs = String(v);
      let setFirst = false;
      const next = [];
      for (const pair of this._pairs) {
        if (pair[0] === ks) {
          if (!setFirst) { next.push([ks, vs]); setFirst = true; }
        } else {
          next.push(pair);
        }
      }
      if (!setFirst) next.push([ks, vs]);
      this._pairs = next;
      this._sync();
    }
    sort() { this._pairs.sort((a, b) => (a[0] < b[0] ? -1 : (a[0] > b[0] ? 1 : 0))); this._sync(); }
    forEach(cb, thisArg) { for (const [k, v] of [...this._pairs]) cb.call(thisArg, v, k, this); }
    keys() { return this._pairs.map(([k]) => k).values(); }
    values() { return this._pairs.map(([, v]) => v).values(); }
    entries() { return this._pairs.map((p) => [p[0], p[1]]).values(); }
    [Symbol.iterator]() { return this.entries(); }
    get size() { return this._pairs.length; }
    toString() {
      return this._pairs
        .map(([k, v]) => `${encodeURIComponent(k)}=${encodeURIComponent(v)}`)
        .join('&')
        .replace(/%20/g, '+');
    }
  }

  class URL {
    constructor(rawUrl, base) {
      const resJson = __native_parse_url(String(rawUrl ?? ''), base !== undefined ? String(base) : null);
      const parsed = JSON.parse(resJson);
      if (!parsed.ok) throw new TypeError(parsed.error || 'Invalid URL');
      this._href = parsed.href;
      this._origin = parsed.origin;
      this._protocol = parsed.protocol;
      this._username = parsed.username;
      this._password = parsed.password;
      this._hostname = parsed.hostname;
      this._port = parsed.port;
      this._pathname = parsed.pathname;
      this._search = parsed.search;
      this._hash = parsed.hash;
      this.searchParams = new URLSearchParams(parsed.search);
      this.searchParams._onChange = (q) => {
        this._search = q ? `?${q}` : '';
        this._rebuildHref();
      };
    }
    _rebuildHref() {
      const auth = this._username ? (this._password ? `${this._username}:${this._password}@` : `${this._username}@`) : '';
      const h = this.host;
      const hasAuthority = Boolean(h || this._protocol === 'http:' || this._protocol === 'https:' || this._protocol === 'ws:' || this._protocol === 'wss:' || this._protocol === 'file:');
      const authPart = hasAuthority ? `//${auth}${h}` : '';
      this._origin = h ? `${this._protocol}//${h}` : 'null';
      this._href = `${this._protocol}${authPart}${this._pathname}${this._search}${this._hash}`;
    }
    get href() { return this._href; }
    set href(v) {
      const next = new URL(v);
      this._href = next._href;
      this._origin = next._origin;
      this._protocol = next._protocol;
      this._username = next._username;
      this._password = next._password;
      this._hostname = next._hostname;
      this._port = next._port;
      this._pathname = next._pathname;
      this._search = next._search;
      this._hash = next._hash;
      this.searchParams = new URLSearchParams(this._search);
      this.searchParams._onChange = (q) => {
        this._search = q ? `?${q}` : '';
        this._rebuildHref();
      };
    }
    get origin() { return this._origin; }
    get protocol() { return this._protocol; }
    set protocol(v) {
      const raw = String(v ?? '').trim().toLowerCase().replace(/:+$/, '');
      if (raw && /^[a-z][a-z0-9+.-]*$/.test(raw)) {
        this._protocol = `${raw}:`;
        this._rebuildHref();
      }
    }
    get username() { return this._username; }
    set username(v) {
      this._username = String(v ?? '');
      this._rebuildHref();
    }
    get password() { return this._password; }
    set password(v) {
      this._password = String(v ?? '');
      this._rebuildHref();
    }
    get host() { return this._port ? `${this._hostname}:${this._port}` : this._hostname; }
    set host(v) {
      const raw = String(v ?? '');
      if (!raw) return;
      if (raw.startsWith('[')) {
        const end = raw.indexOf(']');
        if (end < 0) return;
        this._hostname = raw.slice(0, end + 1);
        const rest = raw.slice(end + 1);
        this._port = rest.startsWith(':') ? rest.slice(1).replace(/[^0-9]/g, '') : '';
      } else {
        const colon = raw.lastIndexOf(':');
        if (colon >= 0) {
          this._hostname = raw.slice(0, colon);
          this._port = raw.slice(colon + 1).replace(/[^0-9]/g, '');
        } else {
          this._hostname = raw;
          this._port = '';
        }
      }
      this._rebuildHref();
    }
    get hostname() { return this._hostname; }
    set hostname(v) {
      const raw = String(v ?? '');
      if (!raw) return;
      this._hostname = raw;
      this._rebuildHref();
    }
    get port() { return this._port; }
    set port(v) {
      this._port = String(v ?? '').replace(/[^0-9]/g, '');
      this._rebuildHref();
    }
    get pathname() { return this._pathname; }
    set pathname(v) {
      const s = String(v ?? '');
      this._pathname = s ? (s.startsWith('/') ? s : `/${s}`) : '/';
      this._rebuildHref();
    }
    get search() { return this._search; }
    set search(v) {
      const s = String(v ?? '');
      this._search = s && !s.startsWith('?') ? `?${s}` : s;
      this.searchParams = new URLSearchParams(this._search);
      this.searchParams._onChange = (q) => {
        this._search = q ? `?${q}` : '';
        this._rebuildHref();
      };
      this._rebuildHref();
    }
    get hash() { return this._hash; }
    set hash(v) {
      const s = String(v ?? '');
      this._hash = s ? (s.startsWith('#') ? s : `#${s}`) : '';
      this._rebuildHref();
    }
    toString() { return this._href; }
    toJSON() { return this._href; }
    static createObjectURL(blob) {
      if (!blob) throw new TypeError('URL.createObjectURL requires a Blob');
      const u8 = blob._u8 instanceof Uint8Array ? blob._u8 : new Uint8Array(0);
      const mime = String(blob.type || 'application/octet-stream');
      return __native_create_object_url(u8, mime);
    }
    static revokeObjectURL(u) {
      __native_revoke_object_url(String(u ?? ''));
    }
    static canParse(rawUrl, base) {
      try {
        new URL(rawUrl, base);
        return true;
      } catch (_) {
        return false;
      }
    }
  }
  globalThis.URLSearchParams = URLSearchParams;
  globalThis.URL = URL;

  // ---- Blob / File / FileReader / FormData ----
  function flattenBlobParts(parts) {
    const chunks = [];
    let total = 0;
    for (const part of Array.isArray(parts) ? parts : []) {
      let u8;
      if (part instanceof Blob) u8 = part._u8;
      else if (part instanceof Uint8Array || ArrayBuffer.isView(part) || part instanceof ArrayBuffer) u8 = toU8(part);
      else u8 = __native_utf8_encode(String(part ?? ''));
      chunks.push(u8);
      total += u8.length;
    }
    const merged = new Uint8Array(total);
    let offset = 0;
    for (const c of chunks) {
      merged.set(c, offset);
      offset += c.length;
    }
    return merged;
  }

  class Blob {
    constructor(parts = [], options = {}) {
      this._u8 = flattenBlobParts(parts);
      this.type = String((options && options.type) || '').toLowerCase();
      this.size = this._u8.length;
    }
    async arrayBuffer() { return u8ToArrayBuffer(this._u8); }
    async bytes() { return new Uint8Array(this._u8); }
    async text() { return __native_utf8_decode(this._u8, 'utf-8'); }
    slice(start = 0, end = this.size, contentType = '') {
      const len = this.size;
      const s = start < 0 ? Math.max(len + start, 0) : Math.min(start, len);
      const e = end < 0 ? Math.max(len + end, 0) : Math.min(end, len);
      const sub = e > s ? this._u8.slice(s, e) : new Uint8Array(0);
      return new Blob([sub], { type: contentType });
    }
    stream() {
      const data = new Uint8Array(this._u8);
      return new ReadableStream({
        start(controller) {
          if (data.length) controller.enqueue(data);
          controller.close();
        },
      });
    }
  }

  class File extends Blob {
    constructor(parts = [], name = 'file', options = {}) {
      super(parts, options);
      this.name = String(name ?? 'file');
      this.lastModified = Number((options && options.lastModified) || Date.now());
    }
  }

  class SandboxFileReader {
    constructor() {
      this.readyState = 0;
      this.result = null;
      this.error = null;
      this.onloadstart = null;
      this.onprogress = null;
      this.onload = null;
      this.onerror = null;
      this.onabort = null;
      this.onloadend = null;
      this._listeners = new Map();
      this._aborted = false;
    }
    addEventListener(type, fn) {
      if (typeof fn !== 'function') return;
      const k = String(type);
      if (!this._listeners.has(k)) this._listeners.set(k, new Set());
      this._listeners.get(k).add(fn);
    }
    removeEventListener(type, fn) {
      const set = this._listeners.get(String(type));
      if (set) set.delete(fn);
    }
    _emit(type, total = 0) {
      const ev = { type, target: this, currentTarget: this, loaded: total, total, lengthComputable: total > 0 };
      const handler = this[`on${type}`];
      if (typeof handler === 'function') {
        try { handler.call(this, ev); } catch (err) { console.warn('[FileReader] handler error:', err && err.message ? err.message : String(err)); }
      }
      for (const fn of [...(this._listeners.get(type) || [])]) {
        try { fn.call(this, ev); } catch (err) { console.warn('[FileReader] listener error:', err && err.message ? err.message : String(err)); }
      }
    }
    _read(blob, kind, encoding) {
      this._aborted = false;
      this.readyState = 1;
      this.result = null;
      this.error = null;
      Promise.resolve().then(() => {
        this._emit('loadstart');
        if (!blob || typeof blob.arrayBuffer !== 'function') throw new TypeError('FileReader: argument is not a Blob');
        return blob.arrayBuffer();
      }).then((ab) => {
        if (this._aborted) return;
        const u8 = new Uint8Array(ab);
        if (kind === 'text') {
          this.result = __native_utf8_decode(u8, encoding || 'utf-8');
        } else if (kind === 'dataURL') {
          this.result = `data:${blob.type || 'application/octet-stream'};base64,${__native_b64_encode(u8)}`;
        } else if (kind === 'binary') {
          let bin = '';
          for (let i = 0; i < u8.length; i += 1) bin += String.fromCharCode(u8[i]);
          this.result = bin;
        } else {
          this.result = ab;
        }
        this.readyState = 2;
        this._emit('progress', u8.length);
        this._emit('load', u8.length);
        this._emit('loadend', u8.length);
      }, (err) => {
        if (this._aborted) return;
        this.error = err;
        this.readyState = 2;
        this._emit('error');
        this._emit('loadend');
      });
    }
    readAsText(blob, encoding) { this._read(blob, 'text', encoding); }
    readAsDataURL(blob) { this._read(blob, 'dataURL'); }
    readAsArrayBuffer(blob) { this._read(blob, 'arrayBuffer'); }
    readAsBinaryString(blob) { this._read(blob, 'binary'); }
    abort() {
      if (this.readyState !== 1) return;
      this._aborted = true;
      this.readyState = 2;
      this.result = null;
      this._emit('abort');
      this._emit('loadend');
    }
  }
  SandboxFileReader.EMPTY = 0;
  SandboxFileReader.LOADING = 1;
  SandboxFileReader.DONE = 2;

  class FormData {
    constructor() { this._entries = []; }
    append(name, value, filename) {
      const val = (value instanceof Blob && !(value instanceof File) && filename !== undefined)
        ? new File([value], filename, { type: value.type })
        : value;
      this._entries.push([String(name), val instanceof Blob ? val : String(val)]);
    }
    delete(name) { const k = String(name); this._entries = this._entries.filter(([a]) => a !== k); }
    get(name) { const k = String(name); const h = this._entries.find(([a]) => a === k); return h ? h[1] : null; }
    getAll(name) { const k = String(name); return this._entries.filter(([a]) => a === k).map(([, b]) => b); }
    has(name) { const k = String(name); return this._entries.some(([a]) => a === k); }
    set(name, value, filename) { this.delete(name); this.append(name, value, filename); }
    forEach(cb, thisArg) { for (const [k, v] of [...this._entries]) cb.call(thisArg, v, k, this); }
    keys() { return this._entries.map(([k]) => k).values(); }
    values() { return this._entries.map(([, v]) => v).values(); }
    entries() { return this._entries.map((p) => [p[0], p[1]]).values(); }
    [Symbol.iterator]() { return this.entries(); }
  }

  globalThis.Blob = Blob;
  globalThis.File = File;
  globalThis.FileReader = SandboxFileReader;
  globalThis.FormData = FormData;

  // ---- Streams / CompressionStream / DecompressionStream ----
  class ReadableStream {
    constructor(underlyingSource = {}) {
      this._chunks = [];
      this._closed = false;
      this._error = null;
      this._readers = [];
      const controller = {
        enqueue: (chunk) => {
          if (this._closed) return;
          this._chunks.push(chunk);
          this._flush();
        },
        close: () => {
          this._closed = true;
          this._flush();
        },
        error: (err) => {
          this._error = err;
          this._closed = true;
          this._flush();
        },
      };
      if (underlyingSource && typeof underlyingSource.start === 'function') {
        Promise.resolve().then(() => underlyingSource.start(controller)).catch((e) => controller.error(e));
      }
      this._underlyingSource = underlyingSource;
      this._controller = controller;
    }
    _flush() {
      while (this._readers.length) {
        if (this._error) {
          const r = this._readers.shift();
          r.reject(this._error);
        } else if (this._chunks.length) {
          const r = this._readers.shift();
          r.resolve({ value: this._chunks.shift(), done: false });
        } else if (this._closed) {
          const r = this._readers.shift();
          r.resolve({ value: undefined, done: true });
        } else {
          break;
        }
      }
    }
    getReader() {
      return {
        read: () => {
          if (this._error) return Promise.reject(this._error);
          if (this._chunks.length) return Promise.resolve({ value: this._chunks.shift(), done: false });
          if (this._closed) return Promise.resolve({ value: undefined, done: true });
          if (this._underlyingSource && typeof this._underlyingSource.pull === 'function') {
            Promise.resolve().then(() => this._underlyingSource.pull(this._controller)).catch((e) => this._controller.error(e));
          }
          return new Promise((resolve, reject) => this._readers.push({ resolve, reject }));
        },
        releaseLock: () => {},
        cancel: () => { this._closed = true; this._flush(); return Promise.resolve(); },
      };
    }
    pipeThrough(transform) {
      if (transform && transform.writable && transform.readable) {
        const reader = this.getReader();
        const writer = transform.writable.getWriter();
        (async () => {
          try {
            while (true) {
              const { value, done } = await reader.read();
              if (done) { await writer.close(); break; }
              await writer.write(value);
            }
          } catch (e) {
            await writer.abort(e);
          }
        })();
        return transform.readable;
      }
      return this;
    }
    pipeTo(writable) {
      const reader = this.getReader();
      const writer = writable.getWriter();
      return (async () => {
        while (true) {
          const { value, done } = await reader.read();
          if (done) { await writer.close(); break; }
          await writer.write(value);
        }
      })();
    }
    [Symbol.asyncIterator]() {
      const reader = this.getReader();
      return {
        next: () => reader.read(),
      };
    }
  }

  class WritableStream {
    constructor(sink = {}) {
      this._sink = sink;
    }
    getWriter() {
      return {
        write: async (chunk) => { if (this._sink.write) await this._sink.write(chunk); },
        close: async () => { if (this._sink.close) await this._sink.close(); },
        abort: async (r) => { if (this._sink.abort) await this._sink.abort(r); },
        releaseLock: () => {},
      };
    }
  }

  class TransformStream {
    constructor(transformer = {}) {
      let readableController;
      this.readable = new ReadableStream({ start: (c) => { readableController = c; } });
      this.writable = new WritableStream({
        write: async (chunk) => {
          if (transformer.transform) await transformer.transform(chunk, readableController);
          else readableController.enqueue(chunk);
        },
        close: async () => {
          if (transformer.flush) await transformer.flush(readableController);
          readableController.close();
        },
        abort: async (e) => { readableController.error(e); },
      });
    }
  }

  function makeCodecTransform(isCompress, format) {
    const fmt = String(format || 'gzip').toLowerCase();
    const chunks = [];
    return new TransformStream({
      transform(chunk) {
        chunks.push(toU8(chunk));
      },
      flush(controller) {
        let total = 0;
        for (const c of chunks) total += c.length;
        const merged = new Uint8Array(total);
        let off = 0;
        for (const c of chunks) { merged.set(c, off); off += c.length; }
        const out = isCompress ? __native_compress(fmt, merged) : __native_decompress(fmt, merged);
        controller.enqueue(out);
      },
    });
  }

  class CompressionStream {
    constructor(format) { return makeCodecTransform(true, format); }
  }
  class DecompressionStream {
    constructor(format) { return makeCodecTransform(false, format); }
  }

  globalThis.ReadableStream = ReadableStream;
  globalThis.WritableStream = WritableStream;
  globalThis.TransformStream = TransformStream;
  globalThis.CompressionStream = CompressionStream;
  globalThis.DecompressionStream = DecompressionStream;

  // ---- Headers / Request / Response ----
  class Headers {
    constructor(init) {
      this._map = new Map();
      if (init instanceof Headers) {
        for (const [k, v] of init._map.entries()) this._map.set(k, v);
      } else if (Array.isArray(init)) {
        for (const [k, v] of init) this.append(k, v);
      } else if (init && typeof init === 'object') {
        for (const [k, v] of Object.entries(init)) {
          if (v !== undefined && v !== null) this.set(k, String(v));
        }
      }
    }
    append(k, v) {
      const lk = String(k).toLowerCase();
      const cur = this._map.get(lk);
      this._map.set(lk, cur !== undefined ? `${cur}, ${v}` : String(v));
    }
    delete(k) { this._map.delete(String(k).toLowerCase()); }
    get(k) { const v = this._map.get(String(k).toLowerCase()); return v === undefined ? null : v; }
    has(k) { return this._map.has(String(k).toLowerCase()); }
    set(k, v) { this._map.set(String(k).toLowerCase(), String(v)); }
    forEach(cb, thisArg) { for (const [k, v] of this._map.entries()) cb.call(thisArg, v, k, this); }
    entries() { return this._map.entries(); }
    keys() { return this._map.keys(); }
    values() { return this._map.values(); }
    [Symbol.iterator]() { return this._map.entries(); }
  }

  class Request {
    constructor(input, init = {}) {
      if (input instanceof Request) {
        this.url = input.url;
        this.method = String(init.method || input.method || 'GET').toUpperCase();
        this.headers = new Headers(init.headers || input.headers);
        this.body = init.body !== undefined ? init.body : input.body;
      } else {
        this.url = String(input ?? '');
        this.method = String((init && init.method) || 'GET').toUpperCase();
        this.headers = new Headers(init && init.headers);
        this.body = init && init.body !== undefined ? init.body : null;
      }
    }
  }

  class Response {
    constructor(body = null, init = {}) {
      this.status = init && init.status !== undefined ? Number(init.status) : 200;
      this.statusText = String((init && init.statusText) || '');
      this.ok = this.status >= 200 && this.status < 300;
      this.headers = new Headers(init && init.headers);
      this.url = String((init && init.url) || '');
      this.bodyUsed = false;
      if (body === null || body === undefined) {
        this._u8 = new Uint8Array(0);
      } else if (body instanceof Uint8Array || ArrayBuffer.isView(body) || body instanceof ArrayBuffer) {
        this._u8 = toU8(body);
      } else if (body instanceof Blob) {
        this._u8 = body._u8;
      } else {
        this._u8 = __native_utf8_encode(String(body));
      }
    }
    get body() {
      const u8 = new Uint8Array(this._u8);
      return new ReadableStream({
        start(controller) {
          if (u8.length) controller.enqueue(u8);
          controller.close();
        },
      });
    }
    async arrayBuffer() { this.bodyUsed = true; return u8ToArrayBuffer(this._u8); }
    async bytes() { this.bodyUsed = true; return new Uint8Array(this._u8); }
    async text() { this.bodyUsed = true; return __native_utf8_decode(this._u8, 'utf-8'); }
    async json() { return JSON.parse(await this.text()); }
    async blob() { this.bodyUsed = true; return new Blob([this._u8], { type: this.headers.get('content-type') || '' }); }
    clone() { return new Response(new Uint8Array(this._u8), { status: this.status, statusText: this.statusText, headers: this.headers, url: this.url }); }
    static json(data, init = {}) {
      const headers = new Headers(init && init.headers);
      if (!headers.has('content-type')) headers.set('content-type', 'application/json');
      return new Response(JSON.stringify(data), { ...(init || {}), headers });
    }
  }

  globalThis.Headers = Headers;
  globalThis.Request = Request;
  globalThis.Response = Response;

  // ---- WebCrypto ----
  function resolveHashName(alg) {
    const raw = typeof alg === 'string' ? alg : (alg && (alg.name || (alg.hash && (typeof alg.hash === 'string' ? alg.hash : alg.hash.name))));
    return String(raw || '').toUpperCase().replace(/[^A-Z0-9-]/g, '');
  }

  class CryptoKey {
    constructor(type, algorithm, extractable, usages, rawBytes) {
      this.type = type;
      this.algorithm = algorithm;
      this.extractable = Boolean(extractable);
      this.usages = Array.isArray(usages) ? usages.slice() : [];
      this._raw = rawBytes;
    }
  }
  globalThis.CryptoKey = CryptoKey;

  function b64UrlEncode(u8) {
    return __native_b64_encode(toU8(u8)).replace(/\+/g, '-').replace(/\//g, '_').replace(/=+$/, '');
  }

  function b64UrlDecode(str) {
    let b64 = String(str || '').replace(/-/g, '+').replace(/_/g, '/');
    while (b64.length % 4 !== 0) b64 += '=';
    return __native_b64_decode(b64);
  }

  function buildDerivedKeyParams(derivedKeyType) {
    const dAlg = typeof derivedKeyType === 'string' ? { name: derivedKeyType } : { ...(derivedKeyType || {}) };
    const name = String(dAlg.name || '').toUpperCase();
    if (name === 'AES-GCM') {
      const bits = Number(dAlg.length) || 256;
      return { algObj: { ...dAlg, length: bits }, byteLen: Math.floor(bits / 8) };
    }
    if (name === 'HMAC') {
      const h = resolveHashName(dAlg.hash || 'SHA-256');
      const defBits = h === 'SHA512' || h === 'SHA-512' ? 512 : 256;
      const bits = Number(dAlg.length) || defBits;
      return { algObj: dAlg, byteLen: Math.floor(bits / 8) };
    }
    throw new Error(`Unsupported derived key algorithm: ${dAlg.name}`);
  }

  const subtle = {
    async digest(alg, data) {
      const out = __native_crypto_digest(resolveHashName(alg), toU8(data));
      return u8ToArrayBuffer(out);
    },
    async importKey(fmt, keyData, alg, extractable, usages) {
      const f = String(fmt || '').toLowerCase();
      const algObj = typeof alg === 'string' ? { name: alg } : { ...(alg || {}) };
      if (f === 'raw') {
        const raw = toU8(keyData);
        return new CryptoKey('secret', algObj, extractable, usages, raw);
      }
      if (f === 'jwk') {
        if (!keyData || typeof keyData !== 'object' || String(keyData.kty || '') !== 'oct' || typeof keyData.k !== 'string') {
          throw new Error('Unsupported JWK key: only symmetric oct JWK is supported');
        }
        const raw = b64UrlDecode(keyData.k);
        return new CryptoKey('secret', algObj, extractable, usages, raw);
      }
      throw new Error(`Unsupported CryptoKey format: ${fmt}`);
    },
    async exportKey(fmt, key) {
      const f = String(fmt || '').toLowerCase();
      if (!(key instanceof CryptoKey) || !key.extractable) {
        throw new Error('Cannot export CryptoKey');
      }
      if (f === 'raw') {
        return u8ToArrayBuffer(key._raw);
      }
      if (f === 'jwk') {
        const jwk = { kty: 'oct', k: b64UrlEncode(key._raw), ext: Boolean(key.extractable) };
        if (Array.isArray(key.usages)) jwk.key_ops = key.usages.slice();
        return jwk;
      }
      throw new Error('Cannot export CryptoKey');
    },
    async sign(alg, key, data) {
      const algName = (typeof alg === 'string' ? alg : (alg && alg.name)) || (key && key.algorithm && key.algorithm.name) || 'HMAC';
      if (String(algName).toUpperCase().includes('HMAC')) {
        const hashName = resolveHashName((key && key.algorithm && key.algorithm.hash) || alg || 'SHA-256');
        const sig = __native_crypto_hmac(true, hashName, key._raw, new Uint8Array(0), toU8(data));
        return u8ToArrayBuffer(sig);
      }
      throw new Error(`Unsupported sign algorithm: ${algName}`);
    },
    async verify(alg, key, signature, data) {
      const algName = (typeof alg === 'string' ? alg : (alg && alg.name)) || (key && key.algorithm && key.algorithm.name) || 'HMAC';
      if (String(algName).toUpperCase().includes('HMAC')) {
        const hashName = resolveHashName((key && key.algorithm && key.algorithm.hash) || alg || 'SHA-256');
        return Boolean(__native_crypto_hmac(false, hashName, key._raw, toU8(signature), toU8(data)));
      }
      throw new Error(`Unsupported verify algorithm: ${algName}`);
    },
    async encrypt(alg, key, data) {
      const a = typeof alg === 'string' ? { name: alg } : (alg || {});
      if (String(a.name || '').toUpperCase() === 'AES-GCM') {
        const iv = toU8(a.iv);
        const aad = a.additionalData ? toU8(a.additionalData) : new Uint8Array(0);
        const ct = __native_crypto_aes_gcm(true, key._raw, iv, aad, toU8(data));
        return u8ToArrayBuffer(ct);
      }
      throw new Error(`Unsupported encrypt algorithm: ${a.name}`);
    },
    async decrypt(alg, key, data) {
      const a = typeof alg === 'string' ? { name: alg } : (alg || {});
      if (String(a.name || '').toUpperCase() === 'AES-GCM') {
        const iv = toU8(a.iv);
        const aad = a.additionalData ? toU8(a.additionalData) : new Uint8Array(0);
        const pt = __native_crypto_aes_gcm(false, key._raw, iv, aad, toU8(data));
        return u8ToArrayBuffer(pt);
      }
      throw new Error(`Unsupported decrypt algorithm: ${a.name}`);
    },
    async deriveBits(alg, baseKey, length) {
      const a = typeof alg === 'string' ? { name: alg } : (alg || {});
      const name = String(a.name || '').toUpperCase();
      const bitLen = Number(length) || 0;
      const byteLen = Math.floor(bitLen / 8);
      const hashName = resolveHashName(a.hash || 'SHA-256');
      if (name === 'PBKDF2') {
        const iters = Math.max(1, Number(a.iterations) || 1);
        const out = __native_crypto_pbkdf2(hashName, baseKey._raw, toU8(a.salt), iters, byteLen);
        return u8ToArrayBuffer(out);
      }
      if (name === 'HKDF') {
        const out = __native_crypto_hkdf(hashName, baseKey._raw, toU8(a.salt), toU8(a.info), byteLen);
        return u8ToArrayBuffer(out);
      }
      throw new Error(`Unsupported deriveBits algorithm: ${a.name}`);
    },
    async deriveKey(alg, baseKey, derivedKeyType, extractable, usages) {
      const { algObj, byteLen } = buildDerivedKeyParams(derivedKeyType);
      const bits = await subtle.deriveBits(alg, baseKey, byteLen * 8);
      return subtle.importKey('raw', bits, algObj, extractable, usages);
    },
    async wrapKey(fmt, key, wrappingKey, wrapAlg) {
      const f = String(fmt || '').toLowerCase();
      const exported = await subtle.exportKey(f, key);
      const bytes = f === 'jwk' ? __native_utf8_encode(JSON.stringify(exported)) : toU8(exported);
      return subtle.encrypt(wrapAlg, wrappingKey, bytes);
    },
    async unwrapKey(fmt, wrappedKey, unwrappingKey, unwrapAlg, unwrappedKeyAlg, extractable, usages) {
      const f = String(fmt || '').toLowerCase();
      const pt = await subtle.decrypt(unwrapAlg, unwrappingKey, wrappedKey);
      const keyData = f === 'jwk' ? JSON.parse(__native_utf8_decode(toU8(pt), 'utf-8')) : pt;
      return subtle.importKey(f, keyData, unwrappedKeyAlg, extractable, usages);
    },
    async generateKey(alg, extractable, usages) {
      const a = typeof alg === 'string' ? { name: alg } : (alg || {});
      const name = String(a.name || '').toUpperCase();
      if (name === 'AES-GCM') {
        const len = Math.floor((Number(a.length) || 256) / 8);
        return new CryptoKey('secret', a, extractable, usages, __native_random_bytes(len));
      }
      if (name === 'HMAC') {
        return new CryptoKey('secret', a, extractable, usages, __native_random_bytes(32));
      }
      throw new Error(`Unsupported generateKey algorithm: ${a.name}`);
    },
  };

  class SubtleCrypto {}
  globalThis.SubtleCrypto = SubtleCrypto;
  globalThis.crypto = {
    subtle,
    randomUUID: () => __native_random_uuid(),
    getRandomValues(typedArr) {
      if (!typedArr || typeof typedArr.byteLength !== 'number') {
        throw new TypeError('Failed to execute getRandomValues on Crypto: argument is not an ArrayBufferView');
      }
      const len = typedArr.byteLength;
      if (len > 0) {
        const randBytes = __native_random_bytes(len);
        const u8View = new Uint8Array(typedArr.buffer, typedArr.byteOffset || 0, len);
        u8View.set(randBytes);
      }
      return typedArr;
    },
  };

  // ---- Sync Web Storage & Clipboard ----
  globalThis.__rsCreateSyncWebStorage = function(scope, pluginName) {
    const callStore = (op, k = '', v = '') => JSON.parse(__native_web_storage(scope, op, String(k), String(v)));
    const methods = {
      getItem(k) {
        const res = callStore('getItem', String(k), '');
        return res.has ? res.value : null;
      },
      setItem(k, v) {
        callStore('setItem', String(k), String(v));
      },
      removeItem(k) {
        callStore('removeItem', String(k), '');
      },
      clear() {
        callStore('clear', '', '');
      },
      key(i) {
        const ks = callStore('keys', '', '').keys || [];
        const idx = Number(i);
        return (Number.isInteger(idx) && idx >= 0 && idx < ks.length) ? ks[idx] : null;
      },
    };
    return new Proxy(methods, {
      get(target, prop) {
        if (prop === 'length') return Number(callStore('length', '', '').length || 0);
        if (Reflect.has(target, prop)) return Reflect.get(target, prop);
        if (typeof prop === 'string') {
          const res = callStore('getItem', prop, '');
          return res.has ? res.value : undefined;
        }
        return undefined;
      },
      set(target, prop, value) {
        if (typeof prop === 'string' && prop !== 'length' && !Reflect.has(target, prop)) {
          target.setItem(prop, value);
          return true;
        }
        return Reflect.set(target, prop, value);
      },
      deleteProperty(target, prop) {
        if (typeof prop === 'string' && prop !== 'length' && !Reflect.has(target, prop)) {
          target.removeItem(prop);
          return true;
        }
        return false;
      },
      has(target, prop) {
        if (Reflect.has(target, prop) || prop === 'length') return true;
        if (typeof prop === 'string') return Boolean(callStore('getItem', prop, '').has);
        return false;
      },
      ownKeys() {
        return callStore('keys', '', '').keys || [];
      },
      getOwnPropertyDescriptor(target, prop) {
        if (typeof prop === 'string') {
          const res = callStore('getItem', prop, '');
          if (res.has) {
            return { enumerable: true, configurable: true, writable: true, value: res.value };
          }
        }
        return Reflect.getOwnPropertyDescriptor(target, prop);
      },
    });
  };

  globalThis.__rsMakeClipboard = function() {
    const push = (text) => __native_host_event('defaultAction', JSON.stringify({ kind: 'clipboard', text: String(text ?? ''), dom: 'frame' }));
    return {
      writeText: async (text) => { push(text); },
      readText: async () => '',
      write: async (items) => {
        for (const item of Array.isArray(items) ? items : []) {
          const types = item && Array.isArray(item.types) ? item.types : [];
          if (!types.includes('text/plain') || typeof item.getType !== 'function') continue;
          const blob = await item.getType('text/plain');
          push(typeof blob === 'string' ? blob : (blob && typeof blob.text === 'function' ? await blob.text() : ''));
          return;
        }
      },
      read: async () => [],
    };
  };

  class MessagePort {
    constructor() {
      this._peer = null;
      this._closed = false;
      this._listeners = new Set();
      this.onmessage = null;
      this.onmessageerror = null;
    }
    start() {}
    close() {
      this._closed = true;
      this._listeners.clear();
    }
    addEventListener(type, fn) {
      if (type === 'message' && typeof fn === 'function') this._listeners.add(fn);
    }
    removeEventListener(type, fn) {
      if (type === 'message') this._listeners.delete(fn);
    }
    dispatchEvent(ev) {
      if (!ev || String(ev.type || '') !== 'message') return true;
      const report = (e) => console.error(`MessagePort handler error: ${formatErrorObj(e)}`);
      if (typeof this.onmessage === 'function') {
        try { this.onmessage(ev); } catch (e) { report(e); }
      }
      for (const fn of [...this._listeners]) {
        try { fn.call(this, ev); } catch (e) { report(e); }
      }
      return true;
    }
    postMessage(data) {
      const peer = this._peer;
      if (this._closed || !peer || peer._closed) return;
      setTimeoutImpl(() => {
        if (peer._closed) return;
        peer.dispatchEvent({ type: 'message', data, target: peer, currentTarget: peer, ports: [] });
      }, 0);
    }
  }

  class MessageChannel {
    constructor() {
      this.port1 = new MessagePort();
      this.port2 = new MessagePort();
      this.port1._peer = this.port2;
      this.port2._peer = this.port1;
    }
  }

  class BroadcastChannel {
    constructor(name = '') {
      this.name = String(name ?? '');
      this._closed = false;
      this._listeners = new Set();
      this.onmessage = null;
      this.onmessageerror = null;
    }
    postMessage() {}
    close() {
      this._closed = true;
      this._listeners.clear();
    }
    addEventListener(type, fn) {
      if (type === 'message' && typeof fn === 'function') this._listeners.add(fn);
    }
    removeEventListener(type, fn) {
      if (type === 'message') this._listeners.delete(fn);
    }
    dispatchEvent(ev) {
      if (!ev || String(ev.type || '') !== 'message') return true;
      if (typeof this.onmessage === 'function') {
        try { this.onmessage(ev); } catch (_) {}
      }
      for (const fn of [...this._listeners]) {
        try { fn.call(this, ev); } catch (_) {}
      }
      return true;
    }
  }

  globalThis.MessagePort = MessagePort;
  globalThis.MessageChannel = MessageChannel;
  globalThis.BroadcastChannel = BroadcastChannel;

  // ---- Intl (ECMA-402) Pure-JS Shim ----
  if (typeof globalThis.Intl === 'undefined') {
    const DEFAULT_LOCALE = 'en-US';
    const CURRENCY_SYMBOLS = {
      USD: '$',
      KRW: '₩',
      EUR: '€',
      JPY: '¥',
      GBP: '£',
      CNY: 'CN¥',
      CHF: 'CHF',
      CAD: 'CA$',
      AUD: 'A$',
      TWD: 'NT$',
      INR: '₹',
      RUB: '₽',
      BRL: 'R$',
    };
    const SUPPORTED_CALENDARS = ['gregory', 'iso8601', 'buddhist', 'japanese', 'roc'];
    const SUPPORTED_COLLATIONS = ['default', 'emoji', 'eor', 'pinyin', 'stroke', 'unihan', 'zhuyin'];
    const SUPPORTED_CURRENCIES = Object.keys(CURRENCY_SYMBOLS).concat(['HKD', 'MXN', 'NOK', 'NZD', 'PLN', 'SEK', 'SGD', 'THB', 'TRY', 'VND', 'ZAR']);
    const SUPPORTED_NUMBERING_SYSTEMS = ['latn', 'arab', 'deva', 'hanidec'];
    const SUPPORTED_TIMEZONES = [
      'UTC',
      'Asia/Seoul',
      'Asia/Tokyo',
      'Asia/Shanghai',
      'Asia/Kolkata',
      'Europe/London',
      'Europe/Berlin',
      'Europe/Paris',
      'Europe/Helsinki',
      'America/New_York',
      'America/Chicago',
      'America/Denver',
      'America/Los_Angeles',
    ];
    const SUPPORTED_UNITS = [
      'acre', 'bit', 'byte', 'celsius', 'centimeter', 'day', 'degree',
      'fahrenheit', 'fluid-ounce', 'foot', 'gallon', 'gigabit', 'gigabyte',
      'gram', 'hectare', 'hour', 'inch', 'kilobit', 'kilobyte', 'kilogram',
      'kilometer', 'liter', 'megabit', 'megabyte', 'meter', 'microsecond',
      'mile', 'mile-scandinavian', 'milliliter', 'millimeter', 'millisecond',
      'minute', 'month', 'ounce', 'percent', 'petabyte', 'pound', 'second',
      'stone', 'terabit', 'terabyte', 'week', 'yard', 'year',
    ];

    function inferDefaultTimeZone() {
      const off = new Date().getTimezoneOffset();
      switch (off) {
        case 0: return 'UTC';
        case -540: return 'Asia/Seoul';
        case -480: return 'Asia/Shanghai';
        case -330: return 'Asia/Kolkata';
        case -60: return 'Europe/Berlin';
        case -120: return 'Europe/Helsinki';
        case 300:
        case 240: return 'America/New_York';
        case 360: return 'America/Chicago';
        case 420: return 'America/Denver';
        case 480: return 'America/Los_Angeles';
        default: return 'UTC';
      }
    }

    function canonicalizeTag(tag) {
      if (tag && typeof tag === 'object' && typeof tag.toString === 'function') {
        tag = tag.toString();
      }
      if (typeof tag !== 'string') throw new TypeError('Locale must be a string or Intl.Locale');
      const cleaned = tag.trim().replace(/_/g, '-');
      if (!cleaned) throw new RangeError(`Incorrect locale information provided: ${tag}`);
      const [mainPart, extPart] = cleaned.split(/-u-/i);
      const subtags = mainPart.split('-');
      if (!subtags[0] || !/^[a-zA-Z]{2,8}$/.test(subtags[0])) {
        throw new RangeError(`Incorrect locale information provided: ${tag}`);
      }
      const out = [subtags[0].toLowerCase()];
      for (let i = 1; i < subtags.length; i += 1) {
        const s = subtags[i];
        if (!s || !/^[a-zA-Z0-9]{1,8}$/.test(s)) {
          throw new RangeError(`Incorrect locale information provided: ${tag}`);
        }
        if (s.length === 4 && /^[a-zA-Z]{4}$/.test(s)) {
          out.push(s[0].toUpperCase() + s.slice(1).toLowerCase());
        } else if ((s.length === 2 && /^[a-zA-Z]{2}$/.test(s)) || (s.length === 3 && /^[0-9]{3}$/.test(s))) {
          out.push(s.toUpperCase());
        } else {
          out.push(s.toLowerCase());
        }
      }
      let base = out.join('-');
      if (extPart !== undefined) {
        base += `-u-${extPart.toLowerCase()}`;
      }
      return base;
    }

    function getCanonicalLocales(locales) {
      if (locales === undefined) return [];
      const arr = (typeof locales === 'string' || (locales && typeof locales === 'object' && locales instanceof IntlLocale))
        ? [locales]
        : Array.from(locales);
      const seen = [];
      for (const item of arr) {
        const canon = canonicalizeTag(item);
        if (!seen.includes(canon)) seen.push(canon);
      }
      return seen;
    }

    function resolveSingleLocale(locales) {
      try {
        const list = getCanonicalLocales(locales);
        return list.length ? list[0] : DEFAULT_LOCALE;
      } catch (e) {
        if (e instanceof RangeError || e instanceof TypeError) throw e;
        return DEFAULT_LOCALE;
      }
    }

    function supportedLocalesOf(locales) {
      return getCanonicalLocales(locales);
    }

    function supportedValuesOf(key) {
      switch (String(key)) {
        case 'calendar': return SUPPORTED_CALENDARS.slice();
        case 'collation': return SUPPORTED_COLLATIONS.slice();
        case 'currency': return SUPPORTED_CURRENCIES.slice();
        case 'numberingSystem': return SUPPORTED_NUMBERING_SYSTEMS.slice();
        case 'timeZone': return SUPPORTED_TIMEZONES.slice();
        case 'unit': return SUPPORTED_UNITS.slice();
        default: throw new RangeError(`Invalid key : ${key}`);
      }
    }

    // ---- Intl.Locale ----
    function IntlLocale(tag, options) {
      if (!(this instanceof IntlLocale)) {
        throw new TypeError("Constructor Intl.Locale requires 'new'");
      }
      const canon = canonicalizeTag(tag);
      const [mainPart, uExt] = canon.split('-u-');
      const parts = mainPart.split('-');
      let idx = 1;
      const language = parts[0];
      let script = undefined;
      let region = undefined;
      if (parts[idx] && /^[A-Z][a-z]{3}$/.test(parts[idx])) {
        script = parts[idx];
        idx += 1;
      }
      if (parts[idx] && (/^[A-Z]{2}$/.test(parts[idx]) || /^[0-9]{3}$/.test(parts[idx]))) {
        region = parts[idx];
        idx += 1;
      }
      const extMap = {};
      if (uExt) {
        const tokens = uExt.split('-');
        for (let i = 0; i < tokens.length; i += 1) {
          const k = tokens[i];
          if (k.length === 2 && tokens[i + 1] && tokens[i + 1].length > 2) {
            extMap[k] = tokens[i + 1];
            i += 1;
          }
        }
      }
      const opts = options && typeof options === 'object' ? options : {};
      const finalLang = opts.language ? String(opts.language).toLowerCase() : language;
      const optScriptStr = opts.script !== undefined && opts.script !== null ? String(opts.script) : '';
      const finalScript = optScriptStr ? (optScriptStr[0].toUpperCase() + optScriptStr.slice(1).toLowerCase()) : script;
      const finalRegion = opts.region ? String(opts.region).toUpperCase() : region;
      const baseName = [finalLang, finalScript, finalRegion].filter(Boolean).join('-');

      this.baseName = baseName;
      this.language = finalLang;
      this.script = finalScript;
      this.region = finalRegion;
      this.calendar = opts.calendar || extMap.ca || undefined;
      this.collation = opts.collation || extMap.co || undefined;
      this.hourCycle = opts.hourCycle || extMap.hc || undefined;
      this.numberingSystem = opts.numberingSystem || extMap.nu || undefined;
      this.caseFirst = opts.caseFirst || extMap.kf || undefined;
      this.numeric = opts.numeric !== undefined ? Boolean(opts.numeric) : (extMap.kn === 'true' ? true : (extMap.kn === 'false' ? false : false));

      const extPairs = [];
      if (this.calendar) extPairs.push(`ca-${this.calendar}`);
      if (this.collation) extPairs.push(`co-${this.collation}`);
      if (this.hourCycle) extPairs.push(`hc-${this.hourCycle}`);
      if (this.caseFirst) extPairs.push(`kf-${this.caseFirst}`);
      if (this.numeric) extPairs.push('kn-true');
      if (this.numberingSystem) extPairs.push(`nu-${this.numberingSystem}`);
      this._full = extPairs.length ? `${baseName}-u-${extPairs.join('-')}` : baseName;
    }
    IntlLocale.prototype.toString = function() { return this._full; };
    IntlLocale.prototype.maximize = function() {
      const defScript = this.script || (this.language === 'ko' ? 'Kore' : (this.language === 'ja' ? 'Jpan' : (this.language === 'zh' ? 'Hans' : 'Latn')));
      const defRegion = this.region || (this.language === 'ko' ? 'KR' : (this.language === 'ja' ? 'JP' : (this.language === 'zh' ? 'CN' : 'US')));
      return new IntlLocale([this.language, defScript, defRegion].join('-'), {
        calendar: this.calendar,
        collation: this.collation,
        hourCycle: this.hourCycle,
        numberingSystem: this.numberingSystem,
        caseFirst: this.caseFirst,
        numeric: this.numeric,
      });
    };
    IntlLocale.prototype.minimize = function() {
      return new IntlLocale(this.language, {
        calendar: this.calendar,
        collation: this.collation,
        hourCycle: this.hourCycle,
        numberingSystem: this.numberingSystem,
        caseFirst: this.caseFirst,
        numeric: this.numeric,
      });
    };

    // ---- Intl.DateTimeFormat ----
    const EN_MONTHS_LONG = ['January', 'February', 'March', 'April', 'May', 'June', 'July', 'August', 'September', 'October', 'November', 'December'];
    const EN_MONTHS_SHORT = ['Jan', 'Feb', 'Mar', 'Apr', 'May', 'Jun', 'Jul', 'Aug', 'Sep', 'Oct', 'Nov', 'Dec'];
    const EN_DAYS_LONG = ['Sunday', 'Monday', 'Tuesday', 'Wednesday', 'Thursday', 'Friday', 'Saturday'];
    const EN_DAYS_SHORT = ['Sun', 'Mon', 'Tue', 'Wed', 'Thu', 'Fri', 'Sat'];
    const KO_DAYS_SHORT = ['일', '월', '화', '수', '목', '금', '토'];
    const KO_DAYS_LONG = ['일요일', '월요일', '화요일', '수요일', '목요일', '금요일', '토요일'];

    function pad2(n) { return String(Math.trunc(n)).padStart(2, '0'); }

    function isUtcZone(tz) {
      const upper = String(tz || '').toUpperCase();
      return upper === 'UTC' || upper === 'GMT' || upper === 'ETC/UTC' || upper === 'ETC/GMT';
    }

    function DateTimeFormat(locales, options) {
      if (!(this instanceof DateTimeFormat)) {
        return new DateTimeFormat(locales, options);
      }
      const locale = resolveSingleLocale(locales);
      const opts = options && typeof options === 'object' ? { ...options } : {};
      const tz = opts.timeZone ? String(opts.timeZone) : inferDefaultTimeZone();
      const hasDateStyle = Boolean(opts.dateStyle);
      const hasTimeStyle = Boolean(opts.timeStyle);
      const hasAnyField = Boolean(
        opts.weekday || opts.era || opts.year || opts.month || opts.day ||
        opts.hour || opts.minute || opts.second || opts.fractionalSecondDigits ||
        opts.timeZoneName || hasDateStyle || hasTimeStyle
      );

      const resolved = {
        locale,
        calendar: opts.calendar || 'gregory',
        numberingSystem: opts.numberingSystem || 'latn',
        timeZone: tz,
      };
      if (opts.hourCycle) resolved.hourCycle = opts.hourCycle;
      if (opts.hour12 !== undefined) resolved.hour12 = Boolean(opts.hour12);

      if (hasDateStyle) {
        resolved.dateStyle = opts.dateStyle;
        resolved.year = 'numeric';
        resolved.month = opts.dateStyle === 'full' || opts.dateStyle === 'long' ? 'long' : (opts.dateStyle === 'medium' ? 'short' : 'numeric');
        resolved.day = 'numeric';
        if (opts.dateStyle === 'full') resolved.weekday = 'long';
      }
      if (hasTimeStyle) {
        resolved.timeStyle = opts.timeStyle;
        resolved.hour = 'numeric';
        resolved.minute = '2-digit';
        if (opts.timeStyle !== 'short') resolved.second = '2-digit';
        if (opts.timeStyle === 'full' || opts.timeStyle === 'long') resolved.timeZoneName = 'short';
      }
      for (const f of ['weekday', 'era', 'year', 'month', 'day', 'hour', 'minute', 'second', 'timeZoneName']) {
        if (opts[f] !== undefined) resolved[f] = opts[f];
      }
      if (opts.fractionalSecondDigits !== undefined) {
        resolved.fractionalSecondDigits = Number(opts.fractionalSecondDigits);
      }
      if (!hasAnyField) {
        resolved.year = 'numeric';
        resolved.month = 'numeric';
        resolved.day = 'numeric';
      }
      if (resolved.hour !== undefined && resolved.hour12 === undefined) {
        resolved.hour12 = resolved.hourCycle ? (resolved.hourCycle === 'h11' || resolved.hourCycle === 'h12') : !locale.startsWith('en-GB');
      }

      const isKo = locale.toLowerCase().startsWith('ko');
      const useUtc = isUtcZone(tz);

      const buildParts = (input) => {
        const d = input === undefined ? new Date() : (input instanceof Date ? input : new Date(Number(input)));
        if (Number.isNaN(d.getTime())) throw new RangeError('Invalid time value');
        const yr = useUtc ? d.getUTCFullYear() : d.getFullYear();
        const mo = useUtc ? d.getUTCMonth() : d.getMonth();
        const dy = useUtc ? d.getUTCDate() : d.getDate();
        const wd = useUtc ? d.getUTCDay() : d.getDay();
        const hr24 = useUtc ? d.getUTCHours() : d.getHours();
        const mn = useUtc ? d.getUTCMinutes() : d.getMinutes();
        const sc = useUtc ? d.getUTCSeconds() : d.getSeconds();
        const ms = useUtc ? d.getUTCMilliseconds() : d.getMilliseconds();

        const parts = [];
        const addDateParts = () => {
          const hasYear = Boolean(resolved.year);
          const hasMonth = Boolean(resolved.month);
          const hasDay = Boolean(resolved.day);
          if (!hasYear && !hasMonth && !hasDay) return;

          if (resolved.weekday) {
            const wName = isKo
              ? (resolved.weekday === 'long' ? KO_DAYS_LONG[wd] : KO_DAYS_SHORT[wd])
              : (resolved.weekday === 'long' ? EN_DAYS_LONG[wd] : (resolved.weekday === 'narrow' ? EN_DAYS_SHORT[wd][0] : EN_DAYS_SHORT[wd]));
            parts.push({ type: 'weekday', value: wName });
            parts.push({ type: 'literal', value: ', ' });
          }

          const yStr = hasYear ? (resolved.year === '2-digit' ? pad2(Math.abs(yr) % 100) : String(yr)) : '';
          const mStr = hasMonth
            ? (resolved.month === 'long'
              ? (isKo ? `${mo + 1}월` : EN_MONTHS_LONG[mo])
              : (resolved.month === 'short'
                ? (isKo ? `${mo + 1}월` : EN_MONTHS_SHORT[mo])
                : (resolved.month === 'narrow'
                  ? (isKo ? `${mo + 1}` : EN_MONTHS_SHORT[mo][0])
                  : (resolved.month === '2-digit' ? pad2(mo + 1) : String(mo + 1)))))
            : '';
          const dStr = hasDay ? (resolved.day === '2-digit' ? pad2(dy) : String(dy)) : '';

          if (isKo) {
            if (hasYear) { parts.push({ type: 'year', value: yStr }); parts.push({ type: 'literal', value: '. ' }); }
            if (hasMonth) { parts.push({ type: 'month', value: mStr }); parts.push({ type: 'literal', value: '. ' }); }
            if (hasDay) { parts.push({ type: 'day', value: dStr }); parts.push({ type: 'literal', value: '.' }); }
          } else if (resolved.month === 'long' || resolved.month === 'short') {
            if (hasMonth) parts.push({ type: 'month', value: mStr });
            if (hasMonth && hasDay) parts.push({ type: 'literal', value: ' ' });
            if (hasDay) parts.push({ type: 'day', value: dStr });
            if ((hasMonth || hasDay) && hasYear) parts.push({ type: 'literal', value: ', ' });
            if (hasYear) parts.push({ type: 'year', value: yStr });
          } else {
            if (hasMonth) parts.push({ type: 'month', value: mStr });
            if (hasMonth && (hasDay || hasYear)) parts.push({ type: 'literal', value: '/' });
            if (hasDay) parts.push({ type: 'day', value: dStr });
            if (hasDay && hasYear) parts.push({ type: 'literal', value: '/' });
            if (hasYear) parts.push({ type: 'year', value: yStr });
          }
        };

        const addTimeParts = () => {
          const hasH = Boolean(resolved.hour);
          const hasM = Boolean(resolved.minute);
          const hasS = Boolean(resolved.second);
          if (!hasH && !hasM && !hasS) return;
          if (parts.length) parts.push({ type: 'literal', value: ', ' });

          let dispHour = hr24;
          let dayPeriod = null;
          if (resolved.hour12) {
            dayPeriod = hr24 >= 12 ? (isKo ? '오후' : 'PM') : (isKo ? '오전' : 'AM');
            dispHour = hr24 % 12;
            if (dispHour === 0) dispHour = 12;
          }
          if (dayPeriod && isKo) {
            parts.push({ type: 'dayPeriod', value: dayPeriod });
            parts.push({ type: 'literal', value: ' ' });
          }
          if (hasH) parts.push({ type: 'hour', value: resolved.hour === '2-digit' ? pad2(dispHour) : String(dispHour) });
          if (hasH && hasM) parts.push({ type: 'literal', value: ':' });
          if (hasM) parts.push({ type: 'minute', value: resolved.minute === '2-digit' || hasH ? pad2(mn) : String(mn) });
          if (hasM && hasS) parts.push({ type: 'literal', value: ':' });
          if (hasS) parts.push({ type: 'second', value: resolved.second === '2-digit' || hasM ? pad2(sc) : String(sc) });
          if (resolved.fractionalSecondDigits) {
            const fsd = Math.min(3, Math.max(1, resolved.fractionalSecondDigits));
            parts.push({ type: 'literal', value: '.' });
            parts.push({ type: 'fractionalSecond', value: String(ms).padStart(3, '0').slice(0, fsd) });
          }
          if (dayPeriod && !isKo) {
            parts.push({ type: 'literal', value: ' ' });
            parts.push({ type: 'dayPeriod', value: dayPeriod });
          }
          if (resolved.timeZoneName) {
            parts.push({ type: 'literal', value: ' ' });
            parts.push({ type: 'timeZoneName', value: useUtc ? 'UTC' : tz });
          }
        };

        if (!resolved.year && !resolved.month && !resolved.day && resolved.weekday) {
          const wName = isKo
            ? (resolved.weekday === 'long' ? KO_DAYS_LONG[wd] : KO_DAYS_SHORT[wd])
            : (resolved.weekday === 'long' ? EN_DAYS_LONG[wd] : (resolved.weekday === 'narrow' ? EN_DAYS_SHORT[wd][0] : EN_DAYS_SHORT[wd]));
          parts.push({ type: 'weekday', value: wName });
        } else {
          addDateParts();
        }
        addTimeParts();
        if (resolved.era) {
          parts.push({ type: 'literal', value: ' ' });
          parts.push({ type: 'era', value: yr >= 0 ? 'AD' : 'BC' });
        }
        return parts;
      };

      this._resolved = resolved;
      this._buildParts = buildParts;
      this.formatToParts = (date) => this._buildParts(date);
      this.format = (date) => this._buildParts(date).map((p) => p.value).join('');
      this.formatRange = (start, end) => `${this.format(start)} – ${this.format(end)}`;
      this.formatRangeToParts = (start, end) => DateTimeFormat.prototype.formatRangeToParts.call(this, start, end);
      this.resolvedOptions = () => ({ ...this._resolved });
    }
    DateTimeFormat.prototype.formatToParts = function(date) { return this._buildParts(date); };
    DateTimeFormat.prototype.format = function(date) { return this._buildParts(date).map((p) => p.value).join(''); };
    DateTimeFormat.prototype.formatRange = function(start, end) { return `${DateTimeFormat.prototype.format.call(this, start)} – ${DateTimeFormat.prototype.format.call(this, end)}`; };
    DateTimeFormat.prototype.formatRangeToParts = function(start, end) {
      return [
        ...this._buildParts(start).map((p) => ({ ...p, source: 'startRange' })),
        { type: 'literal', value: ' – ', source: 'shared' },
        ...this._buildParts(end).map((p) => ({ ...p, source: 'endRange' })),
      ];
    };
    DateTimeFormat.prototype.resolvedOptions = function() { return { ...this._resolved }; };
    DateTimeFormat.supportedLocalesOf = supportedLocalesOf;

    // ---- Intl.NumberFormat ----
    function NumberFormat(locales, options) {
      if (!(this instanceof NumberFormat)) {
        return new NumberFormat(locales, options);
      }
      const locale = resolveSingleLocale(locales);
      const opts = options && typeof options === 'object' ? { ...options } : {};
      const style = opts.style || 'decimal';
      const notation = opts.notation || 'standard';
      const currency = opts.currency ? String(opts.currency).toUpperCase() : undefined;
      if (style === 'currency' && !currency) {
        throw new TypeError('Currency code is required with currency style.');
      }
      const unit = opts.unit ? String(opts.unit) : undefined;
      if (style === 'unit' && !unit) {
        throw new TypeError('Unit is required with unit style.');
      }
      const zeroFracCurrency = currency === 'KRW' || currency === 'JPY' || currency === 'VND';
      const minInt = opts.minimumIntegerDigits !== undefined ? Number(opts.minimumIntegerDigits) : 1;
      const hasSig = opts.minimumSignificantDigits !== undefined || opts.maximumSignificantDigits !== undefined;
      const minFrac = opts.minimumFractionDigits !== undefined
        ? Number(opts.minimumFractionDigits)
        : (style === 'currency' ? (zeroFracCurrency ? 0 : 2) : 0);
      const maxFrac = opts.maximumFractionDigits !== undefined
        ? Math.max(minFrac, Number(opts.maximumFractionDigits))
        : (style === 'currency'
          ? (zeroFracCurrency ? 0 : Math.max(minFrac, 2))
          : (style === 'percent' ? Math.max(minFrac, 0) : (notation === 'compact' ? Math.max(minFrac, 1) : Math.max(minFrac, 3))));
      const useGrouping = opts.useGrouping !== false && opts.useGrouping !== 'false';
      const signDisplay = opts.signDisplay || 'auto';
      const resolved = {
        locale,
        numberingSystem: opts.numberingSystem || 'latn',
        style,
        useGrouping,
        minimumIntegerDigits: minInt,
        minimumFractionDigits: minFrac,
        maximumFractionDigits: maxFrac,
        notation,
        signDisplay,
      };
      if (currency) {
        resolved.currency = currency;
        resolved.currencyDisplay = opts.currencyDisplay || 'symbol';
        resolved.currencySign = opts.currencySign || 'standard';
      }
      if (unit) {
        resolved.unit = unit;
        resolved.unitDisplay = opts.unitDisplay || 'short';
      }
      if (opts.minimumSignificantDigits !== undefined) resolved.minimumSignificantDigits = Number(opts.minimumSignificantDigits);
      if (opts.maximumSignificantDigits !== undefined) resolved.maximumSignificantDigits = Number(opts.maximumSignificantDigits);
      if (notation === 'compact') resolved.compactDisplay = opts.compactDisplay || 'short';

      const buildParts = (rawVal) => {
        const isBig = typeof rawVal === 'bigint';
        const num = isBig ? Number(rawVal) : Number(rawVal);
        const parts = [];
        if (Number.isNaN(num)) {
          parts.push({ type: 'nan', value: 'NaN' });
          return parts;
        }
        const isNeg = Object.is(num, -0) || num < 0;
        const showPlus = !isNeg && (signDisplay === 'always' || (signDisplay === 'exceptZero' && num !== 0));
        if (isNeg && signDisplay !== 'never') parts.push({ type: 'minusSign', value: '-' });
        else if (showPlus) parts.push({ type: 'plusSign', value: '+' });

        if (!Number.isFinite(num)) {
          parts.push({ type: 'infinity', value: '∞' });
          return parts;
        }

        let mag = Math.abs(num);
        if (style === 'percent') mag *= 100;

        let compactSuffix = '';
        let expSuffix = '';
        if (notation === 'compact' && mag >= 1000) {
          const absDiv = mag >= 1e12 ? [1e12, 'T'] : (mag >= 1e9 ? [1e9, 'B'] : (mag >= 1e6 ? [1e6, 'M'] : [1e3, 'K']));
          mag /= absDiv[0];
          compactSuffix = absDiv[1];
        } else if (notation === 'scientific' || notation === 'engineering') {
          if (mag === 0) {
            expSuffix = 'E0';
          } else {
            let exp = Math.floor(Math.log10(mag));
            if (notation === 'engineering') exp = Math.floor(exp / 3) * 3;
            mag /= Math.pow(10, exp);
            expSuffix = `E${exp}`;
          }
        }

        const currSym = style === 'currency'
          ? (resolved.currencyDisplay === 'code' || resolved.currencyDisplay === 'name' ? `${currency} ` : (CURRENCY_SYMBOLS[currency] || `${currency} `))
          : '';
        if (style === 'currency') parts.push({ type: 'currency', value: currSym.trimEnd() });
        if (style === 'currency' && currSym.endsWith(' ')) parts.push({ type: 'literal', value: ' ' });

        let fixed;
        if (hasSig) {
          const maxSig = resolved.maximumSignificantDigits || 21;
          fixed = String(Number(mag.toPrecision(Math.min(21, Math.max(1, maxSig)))));
        } else {
          const clampedMax = Math.min(20, Math.max(0, maxFrac));
          fixed = mag.toFixed(clampedMax);
          if (clampedMax > minFrac && fixed.includes('.')) {
            const [iPart, fPart] = fixed.split('.');
            let trimmedF = fPart.replace(/0+$/, '');
            if (trimmedF.length < minFrac) trimmedF = fPart.slice(0, minFrac);
            fixed = trimmedF ? `${iPart}.${trimmedF}` : iPart;
          }
        }

        const [intRaw, fracPart] = fixed.split('.');
        const intPadded = intRaw.padStart(minInt, '0');
        if (useGrouping && intPadded.length > 3) {
          const firstLen = intPadded.length % 3 || 3;
          parts.push({ type: 'integer', value: intPadded.slice(0, firstLen) });
          for (let idx = firstLen; idx < intPadded.length; idx += 3) {
            parts.push({ type: 'group', value: ',' });
            parts.push({ type: 'integer', value: intPadded.slice(idx, idx + 3) });
          }
        } else {
          parts.push({ type: 'integer', value: intPadded });
        }

        if (fracPart !== undefined && fracPart.length > 0) {
          parts.push({ type: 'decimal', value: '.' });
          parts.push({ type: 'fraction', value: fracPart });
        }

        if (compactSuffix) parts.push({ type: 'compact', value: compactSuffix });
        if (expSuffix) {
          parts.push({ type: 'exponentSeparator', value: 'E' });
          const eNum = expSuffix.slice(1);
          if (eNum.startsWith('-')) {
            parts.push({ type: 'exponentMinusSign', value: '-' });
            parts.push({ type: 'exponentInteger', value: eNum.slice(1) });
          } else {
            parts.push({ type: 'exponentInteger', value: eNum });
          }
        }
        if (style === 'percent') parts.push({ type: 'percentSign', value: '%' });
        if (style === 'unit') {
          parts.push({ type: 'literal', value: ' ' });
          parts.push({ type: 'unit', value: unit });
        }
        return parts;
      };

      this._resolved = resolved;
      this._buildParts = buildParts;
      this.formatToParts = (v) => this._buildParts(v);
      this.format = (v) => this._buildParts(v).map((p) => p.value).join('');
      this.formatRange = (a, b) => `${this.format(a)}–${this.format(b)}`;
      this.formatRangeToParts = (a, b) => NumberFormat.prototype.formatRangeToParts.call(this, a, b);
      this.resolvedOptions = () => ({ ...this._resolved });
    }
    NumberFormat.prototype.formatToParts = function(v) { return this._buildParts(v); };
    NumberFormat.prototype.format = function(v) { return this._buildParts(v).map((p) => p.value).join(''); };
    NumberFormat.prototype.formatRange = function(a, b) { return `${NumberFormat.prototype.format.call(this, a)}–${NumberFormat.prototype.format.call(this, b)}`; };
    NumberFormat.prototype.formatRangeToParts = function(a, b) {
      return [
        ...this._buildParts(a).map((p) => ({ ...p, source: 'startRange' })),
        { type: 'literal', value: '–', source: 'shared' },
        ...this._buildParts(b).map((p) => ({ ...p, source: 'endRange' })),
      ];
    };
    NumberFormat.prototype.resolvedOptions = function() { return { ...this._resolved }; };
    NumberFormat.supportedLocalesOf = supportedLocalesOf;

    // ---- Intl.Collator ----
    function Collator(locales, options) {
      if (!(this instanceof Collator)) {
        return new Collator(locales, options);
      }
      const locale = resolveSingleLocale(locales);
      const opts = options && typeof options === 'object' ? { ...options } : {};
      const resolved = {
        locale,
        usage: opts.usage || 'sort',
        sensitivity: opts.sensitivity || 'variant',
        ignorePunctuation: Boolean(opts.ignorePunctuation),
        collation: opts.collation || 'default',
        numeric: Boolean(opts.numeric),
        caseFirst: opts.caseFirst || 'false',
      };

      const norm = (s) => {
        let out = String(s);
        if (resolved.ignorePunctuation) {
          out = out.replace(/[!"#$%&'()*+,\-./:;<=>?@[\\\]^_`{|}~]/g, '');
        }
        if (resolved.sensitivity === 'base') {
          out = out.normalize('NFD').replace(/[\u0300-\u036f]/g, '').toLowerCase();
        } else if (resolved.sensitivity === 'accent') {
          out = out.toLowerCase();
        } else if (resolved.sensitivity === 'case') {
          out = out.normalize('NFD').replace(/[\u0300-\u036f]/g, '');
        }
        return out;
      };

      const cmpStrings = (a, b) => {
        const sa = norm(a);
        const sb = norm(b);
        if (resolved.numeric) {
          const ta = sa.match(/\d+|\D+/g) || [];
          const tb = sb.match(/\d+|\D+/g) || [];
          const len = Math.min(ta.length, tb.length);
          for (let i = 0; i < len; i += 1) {
            const xa = ta[i], xb = tb[i];
            const na = /^\d+$/.test(xa), nb = /^\d+$/.test(xb);
            if (na && nb) {
              const diff = Number(xa) - Number(xb);
              if (diff !== 0) return diff < 0 ? -1 : 1;
              if (xa.length !== xb.length) return xa.length < xb.length ? -1 : 1;
            } else if (xa !== xb) {
              return xa < xb ? -1 : 1;
            }
          }
          return ta.length === tb.length ? 0 : (ta.length < tb.length ? -1 : 1);
        }
        return sa === sb ? 0 : (sa < sb ? -1 : 1);
      };

      this._resolved = resolved;
      this._compare = cmpStrings;
      this.compare = (a, b) => this._compare(a, b);
      this.resolvedOptions = () => ({ ...this._resolved });
    }
    Collator.prototype.compare = function(a, b) { return this._compare(a, b); };
    Collator.prototype.resolvedOptions = function() { return { ...this._resolved }; };
    Collator.supportedLocalesOf = supportedLocalesOf;

    // ---- Intl.PluralRules ----
    function PluralRules(locales, options) {
      if (!(this instanceof PluralRules)) {
        return new PluralRules(locales, options);
      }
      const locale = resolveSingleLocale(locales);
      const opts = options && typeof options === 'object' ? { ...options } : {};
      const type = opts.type || 'cardinal';
      const resolved = {
        locale,
        type,
        minimumIntegerDigits: opts.minimumIntegerDigits !== undefined ? Number(opts.minimumIntegerDigits) : 1,
        minimumFractionDigits: opts.minimumFractionDigits !== undefined ? Number(opts.minimumFractionDigits) : 0,
        maximumFractionDigits: opts.maximumFractionDigits !== undefined ? Number(opts.maximumFractionDigits) : 3,
        pluralCategories: type === 'ordinal' ? ['one', 'two', 'few', 'other'] : ['one', 'other'],
      };
      this._resolved = resolved;
      this._select = (value) => {
        const n = Math.abs(Number(value));
        const lang = locale.split('-')[0].toLowerCase();
        if (lang === 'ko' || lang === 'ja' || lang === 'zh') return 'other';
        if (type === 'ordinal') {
          const mod10 = n % 10;
          const mod100 = n % 100;
          if (mod10 === 1 && mod100 !== 11) return 'one';
          if (mod10 === 2 && mod100 !== 12) return 'two';
          if (mod10 === 3 && mod100 !== 13) return 'few';
          return 'other';
        }
        return n === 1 ? 'one' : 'other';
      };
      this.select = (value) => this._select(value);
      this.selectRange = (_start, end) => this._select(end);
      this.resolvedOptions = () => ({ ...this._resolved });
    }
    PluralRules.prototype.select = function(value) { return this._select(value); };
    PluralRules.prototype.selectRange = function(_start, end) { return this._select(end); };
    PluralRules.prototype.resolvedOptions = function() { return { ...this._resolved }; };
    PluralRules.supportedLocalesOf = supportedLocalesOf;

    // ---- Intl.RelativeTimeFormat ----
    const KO_REL_UNITS = {
      second: '초',
      minute: '분',
      hour: '시간',
      day: '일',
      week: '주',
      month: '개월',
      quarter: '분기',
      year: '년',
    };

    function RelativeTimeFormat(locales, options) {
      if (!(this instanceof RelativeTimeFormat)) {
        return new RelativeTimeFormat(locales, options);
      }
      const locale = resolveSingleLocale(locales);
      const opts = options && typeof options === 'object' ? { ...options } : {};
      const numeric = opts.numeric || 'always';
      const style = opts.style || 'long';
      const resolved = { locale, style, numeric, numberingSystem: 'latn' };
      const isKo = locale.toLowerCase().startsWith('ko');

      const buildParts = (value, unit) => {
        const val = Number(value);
        const u = String(unit || '').replace(/s$/, '');
        if (!Number.isFinite(val)) throw new RangeError('Value must be finite');
        if (numeric === 'auto') {
          if (u === 'day') {
            if (val === 0) return [{ type: 'literal', value: isKo ? '오늘' : 'today' }];
            if (val === -1) return [{ type: 'literal', value: isKo ? '어제' : 'yesterday' }];
            if (val === 1) return [{ type: 'literal', value: isKo ? '내일' : 'tomorrow' }];
          } else if (u === 'second' && val === 0) {
            return [{ type: 'literal', value: isKo ? '지금' : 'now' }];
          } else if (val === 0 && (u === 'week' || u === 'month' || u === 'year')) {
            const koThis = u === 'week' ? '이번 주' : (u === 'month' ? '이번 달' : '올해');
            return [{ type: 'literal', value: isKo ? koThis : `this ${u}` }];
          } else if (val === -1 && (u === 'week' || u === 'month' || u === 'year')) {
            const koLast = u === 'week' ? '지난주' : (u === 'month' ? '지난달' : '작년');
            return [{ type: 'literal', value: isKo ? koLast : `last ${u}` }];
          } else if (val === 1 && (u === 'week' || u === 'month' || u === 'year')) {
            const koNext = u === 'week' ? '다음 주' : (u === 'month' ? '다음 달' : '내년');
            return [{ type: 'literal', value: isKo ? koNext : `next ${u}` }];
          }
        }
        const abs = Math.abs(val);
        const numStr = String(abs);
        if (isKo) {
          const ku = KO_REL_UNITS[u] || u;
          return val < 0
            ? [{ type: 'integer', value: numStr, unit: u }, { type: 'literal', value: `${ku} 전` }]
            : [{ type: 'integer', value: numStr, unit: u }, { type: 'literal', value: `${ku} 후` }];
        }
        const enUnit = abs === 1 ? u : `${u}s`;
        return val < 0
          ? [{ type: 'integer', value: numStr, unit: u }, { type: 'literal', value: ` ${enUnit} ago` }]
          : [{ type: 'literal', value: 'in ' }, { type: 'integer', value: numStr, unit: u }, { type: 'literal', value: ` ${enUnit}` }];
      };

      this._resolved = resolved;
      this._buildParts = buildParts;
      this.formatToParts = (v, u) => this._buildParts(v, u);
      this.format = (v, u) => this._buildParts(v, u).map((p) => p.value).join('');
      this.resolvedOptions = () => ({ ...this._resolved });
    }
    RelativeTimeFormat.prototype.formatToParts = function(v, u) { return this._buildParts(v, u); };
    RelativeTimeFormat.prototype.format = function(v, u) { return this._buildParts(v, u).map((p) => p.value).join(''); };
    RelativeTimeFormat.prototype.resolvedOptions = function() { return { ...this._resolved }; };
    RelativeTimeFormat.supportedLocalesOf = supportedLocalesOf;

    // ---- Intl.ListFormat ----
    function ListFormat(locales, options) {
      if (!(this instanceof ListFormat)) {
        return new ListFormat(locales, options);
      }
      const locale = resolveSingleLocale(locales);
      const opts = options && typeof options === 'object' ? { ...options } : {};
      const type = opts.type || 'conjunction';
      const style = opts.style || 'long';
      const resolved = { locale, type, style };
      const isKo = locale.toLowerCase().startsWith('ko');

      const buildParts = (iterable) => {
        const items = Array.from(iterable || []).map((x) => String(x));
        if (items.length === 0) return [];
        if (items.length === 1) return [{ type: 'element', value: items[0] }];
        if (items.length === 2) {
          const joiner = type === 'disjunction' ? (isKo ? ' 또는 ' : ' or ') : (type === 'unit' ? (style === 'narrow' ? ' ' : ', ') : (isKo ? ' 및 ' : ' and '));
          return [
            { type: 'element', value: items[0] },
            { type: 'literal', value: joiner },
            { type: 'element', value: items[1] },
          ];
        }
        const parts = [];
        for (let i = 0; i < items.length; i += 1) {
          if (i > 0) {
            const sep = i === items.length - 1
              ? (type === 'disjunction' ? (isKo ? ' 또는 ' : ', or ') : (type === 'unit' ? ', ' : (isKo ? ' 및 ' : ', and ')))
              : ', ';
            parts.push({ type: 'literal', value: sep });
          }
          parts.push({ type: 'element', value: items[i] });
        }
        return parts;
      };

      this._resolved = resolved;
      this._buildParts = buildParts;
      this.formatToParts = (list) => this._buildParts(list);
      this.format = (list) => this._buildParts(list).map((p) => p.value).join('');
      this.resolvedOptions = () => ({ ...this._resolved });
    }
    ListFormat.prototype.formatToParts = function(list) { return this._buildParts(list); };
    ListFormat.prototype.format = function(list) { return this._buildParts(list).map((p) => p.value).join(''); };
    ListFormat.prototype.resolvedOptions = function() { return { ...this._resolved }; };
    ListFormat.supportedLocalesOf = supportedLocalesOf;

    // ---- Intl.DisplayNames ----
    const LANG_NAMES = {
      en: 'English', ko: 'Korean', ja: 'Japanese', zh: 'Chinese',
      fr: 'French', de: 'German', es: 'Spanish', ru: 'Russian',
      pt: 'Portuguese', it: 'Italian', vi: 'Vietnamese', th: 'Thai',
    };
    const REGION_NAMES = {
      US: 'United States', KR: 'South Korea', JP: 'Japan', CN: 'China',
      GB: 'United Kingdom', DE: 'Germany', FR: 'France', CA: 'Canada',
      AU: 'Australia', TW: 'Taiwan', IN: 'India',
    };

    function DisplayNames(locales, options) {
      if (!(this instanceof DisplayNames)) {
        return new DisplayNames(locales, options);
      }
      const opts = options && typeof options === 'object' ? options : null;
      if (!opts || !opts.type) {
        throw new TypeError('DisplayNames requires options.type');
      }
      const locale = resolveSingleLocale(locales);
      const resolved = {
        locale,
        style: opts.style || 'long',
        type: String(opts.type),
        fallback: opts.fallback || 'code',
      };
      this._resolved = resolved;
      this._of = (code) => {
        const s = String(code);
        if (resolved.type === 'language') {
          return LANG_NAMES[s.toLowerCase()] || (resolved.fallback === 'none' ? undefined : s);
        }
        if (resolved.type === 'region') {
          return REGION_NAMES[s.toUpperCase()] || (resolved.fallback === 'none' ? undefined : s);
        }
        if (resolved.type === 'currency') {
          const cu = s.toUpperCase();
          return CURRENCY_SYMBOLS[cu] ? `${cu}` : (resolved.fallback === 'none' ? undefined : s);
        }
        return resolved.fallback === 'none' ? undefined : s;
      };
      this.of = (code) => this._of(code);
      this.resolvedOptions = () => ({ ...this._resolved });
    }
    DisplayNames.prototype.of = function(code) { return this._of(code); };
    DisplayNames.prototype.resolvedOptions = function() { return { ...this._resolved }; };
    DisplayNames.supportedLocalesOf = supportedLocalesOf;

    // ---- Intl.Segmenter ----
    function isCombiningOrExtendCp(cp) {
      return (cp >= 0x0300 && cp <= 0x036f)
        || (cp >= 0x1ab0 && cp <= 0x1aff)
        || (cp >= 0x1dc0 && cp <= 0x1dff)
        || (cp >= 0x20d0 && cp <= 0x20ff)
        || (cp >= 0xfe00 && cp <= 0xfe0f)
        || (cp >= 0xfe20 && cp <= 0xfe2f)
        || (cp >= 0x1f3fb && cp <= 0x1f3ff);
    }

    function isWordLikeCp(cp) {
      if ((cp >= 0x30 && cp <= 0x39) || (cp >= 0x41 && cp <= 0x5a) || (cp >= 0x61 && cp <= 0x7a)) return true;
      if (cp === 0x5f) return true; // '_'
      if ((cp >= 0xc0 && cp <= 0x024f) || (cp >= 0x0370 && cp <= 0x052f)) return true; // Latin-ext, Greek, Cyrillic
      if ((cp >= 0xac00 && cp <= 0xd7af) || (cp >= 0x1100 && cp <= 0x11ff) || (cp >= 0x3130 && cp <= 0x318f)) return true; // Hangul
      if ((cp >= 0x3040 && cp <= 0x30ff) || (cp >= 0x31f0 && cp <= 0x31ff)) return true; // Hiragana / Katakana
      if ((cp >= 0x4e00 && cp <= 0x9fff) || (cp >= 0x3400 && cp <= 0x4dbf)) return true; // CJK
      return false;
    }

    function isWhitespaceCp(cp) {
      return cp === 0x20 || cp === 0x09 || cp === 0x0a || cp === 0x0d || cp === 0x0b || cp === 0x0c || cp === 0xa0 || cp === 0x3000;
    }

    function segmentGraphemes(str) {
      const out = [];
      let i = 0;
      while (i < str.length) {
        const start = i;
        let cp = str.codePointAt(i);
        i += cp > 0xffff ? 2 : 1;
        while (i < str.length) {
          const nextCp = str.codePointAt(i);
          if (nextCp === 0x200d) {
            i += 1;
            if (i < str.length) {
              const after = str.codePointAt(i);
              i += after > 0xffff ? 2 : 1;
            }
            continue;
          }
          if (isCombiningOrExtendCp(nextCp)) {
            i += nextCp > 0xffff ? 2 : 1;
            continue;
          }
          if (cp === 0x0d && nextCp === 0x0a) {
            i += 1;
            continue;
          }
          break;
        }
        out.push({ segment: str.slice(start, i), index: start, input: str });
      }
      return out;
    }

    function segmentWords(str) {
      const out = [];
      let i = 0;
      while (i < str.length) {
        const start = i;
        const cp = str.codePointAt(i);
        const step = cp > 0xffff ? 2 : 1;
        if (isWordLikeCp(cp)) {
          i += step;
          while (i < str.length) {
            const ncp = str.codePointAt(i);
            if (isWordLikeCp(ncp) || isCombiningOrExtendCp(ncp)) {
              i += ncp > 0xffff ? 2 : 1;
            } else {
              break;
            }
          }
          out.push({ segment: str.slice(start, i), index: start, input: str, isWordLike: true });
        } else if (isWhitespaceCp(cp)) {
          i += step;
          while (i < str.length) {
            const ncp = str.codePointAt(i);
            if (isWhitespaceCp(ncp)) i += ncp > 0xffff ? 2 : 1;
            else break;
          }
          out.push({ segment: str.slice(start, i), index: start, input: str, isWordLike: false });
        } else {
          i += step;
          out.push({ segment: str.slice(start, i), index: start, input: str, isWordLike: false });
        }
      }
      return out;
    }

    function segmentSentences(str) {
      const out = [];
      let start = 0;
      for (let i = 0; i < str.length; i += 1) {
        const ch = str[i];
        if (ch === '.' || ch === '!' || ch === '?' || ch === '。' || ch === '！' || ch === '？' || ch === '\n') {
          let end = i + 1;
          while (end < str.length && (str[end] === ' ' || str[end] === '\t')) end += 1;
          out.push({ segment: str.slice(start, end), index: start, input: str });
          start = end;
          i = end - 1;
        }
      }
      if (start < str.length) {
        out.push({ segment: str.slice(start), index: start, input: str });
      }
      return out;
    }

    function Segmenter(locales, options) {
      if (!(this instanceof Segmenter)) {
        return new Segmenter(locales, options);
      }
      const locale = resolveSingleLocale(locales);
      const opts = options && typeof options === 'object' ? { ...options } : {};
      const granularity = opts.granularity || 'grapheme';
      if (granularity !== 'grapheme' && granularity !== 'word' && granularity !== 'sentence') {
        throw new RangeError(`Invalid granularity: ${granularity}`);
      }
      const resolved = { locale, granularity };
      this._resolved = resolved;
      this._segment = (input) => {
        const str = String(input ?? '');
        const items = granularity === 'word'
          ? segmentWords(str)
          : (granularity === 'sentence' ? segmentSentences(str) : segmentGraphemes(str));
        return {
          [Symbol.iterator]() { return items.values(); },
          containing(codeUnitIndex) {
            const idx = Math.trunc(Number(codeUnitIndex) || 0);
            if (idx < 0 || idx >= str.length) return undefined;
            for (const seg of items) {
              if (idx >= seg.index && idx < seg.index + seg.segment.length) return seg;
            }
            return undefined;
          },
        };
      };
      this.resolvedOptions = () => ({ ...this._resolved });
      this.segment = (input) => this._segment(input);
    }
    Segmenter.prototype.resolvedOptions = function() { return { ...this._resolved }; };
    Segmenter.prototype.segment = function(input) { return this._segment(input); };
    Segmenter.supportedLocalesOf = supportedLocalesOf;

    const IntlObj = {
      Collator,
      DateTimeFormat,
      DisplayNames,
      ListFormat,
      Locale: IntlLocale,
      NumberFormat,
      PluralRules,
      RelativeTimeFormat,
      Segmenter,
      getCanonicalLocales,
      supportedValuesOf,
      [Symbol.toStringTag]: 'Intl',
    };
    globalThis.Intl = IntlObj;

    // Wire locale-aware prototype methods to Intl when locales/options are supplied
    const origNumToLocale = Number.prototype.toLocaleString;
    Number.prototype.toLocaleString = function(locales, options) {
      if (locales === undefined && options === undefined && typeof origNumToLocale === 'function') {
        try { return origNumToLocale.call(this); } catch (_) {}
      }
      try {
        return new IntlObj.NumberFormat(locales, options).format(Number(this));
      } catch (_) {
        return String(Number(this));
      }
    };

    const origDateToLocale = Date.prototype.toLocaleString;
    Date.prototype.toLocaleString = function(locales, options) {
      try {
        return new IntlObj.DateTimeFormat(locales, {
          year: 'numeric',
          month: 'numeric',
          day: 'numeric',
          hour: 'numeric',
          minute: '2-digit',
          second: '2-digit',
          ...(options || {}),
        }).format(this);
      } catch (_) {
        return typeof origDateToLocale === 'function' ? origDateToLocale.call(this) : this.toString();
      }
    };

    const origDateToLocaleDate = Date.prototype.toLocaleDateString;
    Date.prototype.toLocaleDateString = function(locales, options) {
      try {
        return new IntlObj.DateTimeFormat(locales, {
          year: 'numeric',
          month: 'numeric',
          day: 'numeric',
          ...(options || {}),
        }).format(this);
      } catch (_) {
        return typeof origDateToLocaleDate === 'function' ? origDateToLocaleDate.call(this) : this.toDateString();
      }
    };

    const origDateToLocaleTime = Date.prototype.toLocaleTimeString;
    Date.prototype.toLocaleTimeString = function(locales, options) {
      try {
        return new IntlObj.DateTimeFormat(locales, {
          hour: 'numeric',
          minute: '2-digit',
          second: '2-digit',
          ...(options || {}),
        }).format(this);
      } catch (_) {
        return typeof origDateToLocaleTime === 'function' ? origDateToLocaleTime.call(this) : this.toTimeString();
      }
    };

    const origLocaleCompare = String.prototype.localeCompare;
    String.prototype.localeCompare = function(that, locales, options) {
      if (locales === undefined && options === undefined && typeof origLocaleCompare === 'function') {
        try { return origLocaleCompare.call(this, that); } catch (_) {}
      }
      try {
        return new IntlObj.Collator(locales, options).compare(String(this), String(that));
      } catch (_) {
        return String(this) < String(that) ? -1 : (String(this) > String(that) ? 1 : 0);
      }
    };
  }
})();
