// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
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

