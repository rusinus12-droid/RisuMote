// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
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
      if (f === 'pkcs8') {
        const algName = String(algObj.name || '').toUpperCase();
        if (algName.includes('RSASSA-PKCS1')) {
          return new CryptoKey('private', algObj, extractable, usages, toU8(keyData));
        }
        throw new Error(`Unsupported PKCS#8 algorithm: ${algObj.name}`);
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
      const upper = String(algName).toUpperCase();
      if (upper.includes('HMAC')) {
        const hashName = resolveHashName((key && key.algorithm && key.algorithm.hash) || alg || 'SHA-256');
        const sig = __native_crypto_hmac(true, hashName, key._raw, new Uint8Array(0), toU8(data));
        return u8ToArrayBuffer(sig);
      }
      if (upper.includes('RSASSA-PKCS1')) {
        const hashName = resolveHashName((key && key.algorithm && key.algorithm.hash) || alg || 'SHA-256');
        const sig = __native_crypto_rsa_sign(hashName, key._raw, toU8(data));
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

