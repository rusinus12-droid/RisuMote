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

