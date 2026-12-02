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

  globalThis.__rsHostCall = function(op, args) {
    return new Promise((resolve, reject) => {
      const id = nextCallId++;
      pendingHostCalls.set(id, { resolve, reject });
      try {
        __native_dispatch(id, String(op), JSON.stringify(args === undefined ? [] : args));
      } catch (e) {
        pendingHostCalls.delete(id);
        reject(e);
      }
    });
  };

  globalThis.__rsResolveCall = function(callId, ok, payloadJson) {
    const p = pendingHostCalls.get(callId);
    if (!p) return;
    pendingHostCalls.delete(callId);
    let data = undefined;
    if (typeof payloadJson === 'string' && payloadJson.length > 0) {
      try { data = JSON.parse(payloadJson); } catch (_) { data = payloadJson; }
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

  globalThis.__rsFireTimer = function(timerId, isInterval) {
    const entry = activeTimers.get(timerId);
    if (!entry) return;
    if (!isInterval) activeTimers.delete(timerId);
    try {
      entry.fn(...entry.args);
    } catch (e) {
      __native_console('error', `timer error: ${e && e.stack ? e.stack : String(e)}`);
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
        return v.stack || `${v.name || 'Error'}: ${v.message}`;
      }
      try { return JSON.stringify(v); } catch (_) { return String(v); }
    }).join(' ');
  }

  globalThis.console = {
    log: (...a) => {
      const msg = formatArgs(a);
      __native_console('log', msg);
      __native_host_event('console', JSON.stringify({ level: 'log', text: msg }));
    },
    info: (...a) => {
      const msg = formatArgs(a);
      __native_console('info', msg);
      __native_host_event('console', JSON.stringify({ level: 'info', text: msg }));
    },
    warn: (...a) => {
      const msg = formatArgs(a);
      __native_console('warn', msg);
      __native_host_event('console', JSON.stringify({ level: 'warn', text: msg }));
    },
    error: (...a) => {
      const msg = formatArgs(a);
      __native_console('error', msg);
      __native_host_event('console', JSON.stringify({ level: 'error', text: msg }));
    },
    debug: () => {},
  };

  globalThis.performance = {
    now: () => __native_now_ms(),
    timeOrigin: Date.now() - __native_now_ms(),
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
    if (value instanceof Uint8Array) return new Uint8Array(value);
    if (ArrayBuffer.isView(value)) return new Uint8Array(value.buffer.slice(value.byteOffset, value.byteOffset + value.byteLength));
    if (value instanceof ArrayBuffer) return value.slice(0);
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
      this.origin = parsed.origin;
      this.protocol = parsed.protocol;
      this.username = parsed.username;
      this.password = parsed.password;
      this.host = parsed.host;
      this.hostname = parsed.hostname;
      this.port = parsed.port;
      this.pathname = parsed.pathname;
      this._search = parsed.search;
      this.hash = parsed.hash;
      this.searchParams = new URLSearchParams(parsed.search);
      this.searchParams._onChange = (q) => {
        this._search = q ? `?${q}` : '';
        this._rebuildHref();
      };
    }
    _rebuildHref() {
      const auth = this.username ? (this.password ? `${this.username}:${this.password}@` : `${this.username}@`) : '';
      const authPart = this.host ? `//${auth}${this.host}` : '';
      this._href = `${this.protocol}${authPart}${this.pathname}${this._search}${this.hash}`;
    }
    get href() { return this._href; }
    set href(v) {
      const next = new URL(v);
      Object.assign(this, next);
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

  const subtle = {
    async digest(alg, data) {
      const out = __native_crypto_digest(resolveHashName(alg), toU8(data));
      return u8ToArrayBuffer(out);
    },
    async importKey(fmt, keyData, alg, extractable, usages) {
      if (String(fmt).toLowerCase() !== 'raw') {
        throw new Error(`Unsupported CryptoKey format: ${fmt}`);
      }
      const raw = toU8(keyData);
      const algObj = typeof alg === 'string' ? { name: alg } : { ...(alg || {}) };
      return new CryptoKey('secret', algObj, extractable, usages, raw);
    },
    async exportKey(fmt, key) {
      if (String(fmt).toLowerCase() !== 'raw' || !(key instanceof CryptoKey) || !key.extractable) {
        throw new Error('Cannot export CryptoKey');
      }
      return u8ToArrayBuffer(key._raw);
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
})();
