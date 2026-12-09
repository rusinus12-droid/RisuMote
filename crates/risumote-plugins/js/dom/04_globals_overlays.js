// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt

    function buildSandboxDomGlobals(sharedMockDom) {
        const MockEl = sharedMockDom && sharedMockDom.MockElement ? sharedMockDom.MockElement : null;
        const SVG_TAGS = new Set(['SVG', 'PATH', 'CIRCLE', 'RECT', 'LINE', 'POLYGON', 'POLYLINE', 'ELLIPSE', 'G', 'DEFS', 'USE', 'SYMBOL', 'TEXT', 'TSPAN', 'LINEARGRADIENT', 'RADIALGRADIENT', 'STOP', 'CLIPPATH', 'MASK']);

        class EventTarget {
            addEventListener() {}
            removeEventListener() {}
            dispatchEvent() { return true; }
            static [Symbol.hasInstance](x) {
                return Boolean(x && typeof x === 'object' && (typeof x.nodeType === 'number' || typeof x.addEventListener === 'function' || Object.prototype.isPrototypeOf.call(EventTarget.prototype, x)));
            }
        }
        class Node extends EventTarget {
            static [Symbol.hasInstance](x) {
                return Boolean(x && typeof x === 'object' && (typeof x.nodeType === 'number' || Object.prototype.isPrototypeOf.call(Node.prototype, x)));
            }
        }
        Node.ELEMENT_NODE = 1;
        Node.ATTRIBUTE_NODE = 2;
        Node.TEXT_NODE = 3;
        Node.COMMENT_NODE = 8;
        Node.DOCUMENT_NODE = 9;
        Node.DOCUMENT_FRAGMENT_NODE = 11;
        Node.DOCUMENT_POSITION_DISCONNECTED = 1;
        Node.DOCUMENT_POSITION_PRECEDING = 2;
        Node.DOCUMENT_POSITION_FOLLOWING = 4;
        Node.DOCUMENT_POSITION_CONTAINS = 8;
        Node.DOCUMENT_POSITION_CONTAINED_BY = 16;
        Node.DOCUMENT_POSITION_IMPLEMENTATION_SPECIFIC = 32;

        class Element extends Node {
            static [Symbol.hasInstance](x) {
                return Boolean(x && typeof x === 'object' && (x.nodeType === 1 || Object.prototype.isPrototypeOf.call(Element.prototype, x)));
            }
        }
        class HTMLElement extends Element {
            static [Symbol.hasInstance](x) {
                return Boolean(x && typeof x === 'object' && (x.nodeType === 1 || Object.prototype.isPrototypeOf.call(HTMLElement.prototype, x)));
            }
        }
        class SVGElement extends Element {
            static [Symbol.hasInstance](x) {
                if (!x || typeof x !== 'object') return false;
                if (Object.prototype.isPrototypeOf.call(SVGElement.prototype, x)) return true;
                return x.nodeType === 1 && SVG_TAGS.has(String(x.tagName || '').toUpperCase());
            }
        }
        class Text extends Node {
            // `new Text('x')` must yield a real (mock) text node, like in browsers.
            constructor(data = '') {
                super();
                if (sharedMockDom && sharedMockDom.syncDoc) return sharedMockDom.syncDoc.createTextNode(String(data ?? ''));
            }
            static [Symbol.hasInstance](x) {
                return Boolean(x && typeof x === 'object' && (x.nodeType === 3 || Object.prototype.isPrototypeOf.call(Text.prototype, x)));
            }
        }
        class Document extends Node {
            static [Symbol.hasInstance](x) {
                return Boolean(x && typeof x === 'object' && (x.nodeType === 9 || Object.prototype.isPrototypeOf.call(Document.prototype, x)));
            }
        }
        class DocumentFragment extends Node {
            // Radix UI (Select/Popover) builds portals into `new DocumentFragment()`;
            // React's createPortal rejects anything without nodeType 11.
            constructor() {
                super();
                if (MockEl) return new MockEl('#document-fragment');
            }
            static [Symbol.hasInstance](x) {
                return Boolean(x && typeof x === 'object' && (x.nodeType === 11 || Object.prototype.isPrototypeOf.call(DocumentFragment.prototype, x)));
            }
        }

        const makeHtmlTagClass = (tags) => {
            const tagSet = new Set(Array.isArray(tags) ? tags : [tags]);
            return class HtmlTagElement extends HTMLElement {
                static [Symbol.hasInstance](x) {
                    if (!x || typeof x !== 'object') return false;
                    if (Object.prototype.isPrototypeOf.call(HtmlTagElement.prototype, x)) return true;
                    return x.nodeType === 1 && tagSet.has(String(x.tagName || '').toUpperCase());
                }
            };
        };

        class Event {
            constructor(type, init = {}) {
                this.type = String(type || '');
                this.bubbles = Boolean(init && init.bubbles);
                this.cancelable = Boolean(init && init.cancelable);
                this.composed = Boolean(init && init.composed);
                this.defaultPrevented = false;
                this.target = null;
                this.currentTarget = null;
                this.timeStamp = Date.now();
            }
            preventDefault() { if (this.cancelable) this.defaultPrevented = true; }
            stopPropagation() { this.propagationStopped = true; }
            stopImmediatePropagation() { this.propagationStopped = true; this.immediatePropagationStopped = true; }
            static [Symbol.hasInstance](x) {
                return Boolean(x && typeof x === 'object' && (Object.prototype.isPrototypeOf.call(Event.prototype, x) || (typeof x.type === 'string' && typeof x.preventDefault === 'function')));
            }
        }
        class CustomEvent extends Event {
            constructor(type, init = {}) {
                super(type, init);
                this.detail = init && Object.prototype.hasOwnProperty.call(init, 'detail') ? init.detail : null;
            }
            static [Symbol.hasInstance](x) {
                return Boolean(x && typeof x === 'object' && Object.prototype.isPrototypeOf.call(CustomEvent.prototype, x));
            }
        }
        class UIEvent extends Event {
            constructor(type, init = {}) {
                super(type, init);
                this.view = (init && init.view) || null;
                this.detail = Number((init && init.detail) || 0);
            }
            static [Symbol.hasInstance](x) {
                return Boolean(x && typeof x === 'object' && (Object.prototype.isPrototypeOf.call(UIEvent.prototype, x) || (typeof x.type === 'string' && typeof x.clientX === 'number' && typeof x.preventDefault === 'function')));
            }
        }
        class MouseEvent extends UIEvent {
            constructor(type, init = {}) {
                super(type, init);
                this.clientX = Number((init && init.clientX) || 0);
                this.clientY = Number((init && init.clientY) || 0);
                this.pageX = Number((init && init.pageX) || this.clientX);
                this.pageY = Number((init && init.pageY) || this.clientY);
                this.button = Number((init && init.button) || 0);
                this.buttons = Number((init && init.buttons) || 0);
            }
            static [Symbol.hasInstance](x) {
                return Boolean(x && typeof x === 'object' && (Object.prototype.isPrototypeOf.call(MouseEvent.prototype, x) || (typeof x.type === 'string' && typeof x.clientX === 'number' && typeof x.preventDefault === 'function')));
            }
        }
        class PointerEvent extends MouseEvent {
            constructor(type, init = {}) {
                super(type, init);
                this.pointerId = Number((init && init.pointerId) || 1);
                this.pointerType = String((init && init.pointerType) || 'mouse');
            }
            static [Symbol.hasInstance](x) {
                return Boolean(x && typeof x === 'object' && (Object.prototype.isPrototypeOf.call(PointerEvent.prototype, x) || (typeof x.type === 'string' && typeof x.clientX === 'number' && typeof x.preventDefault === 'function')));
            }
        }
        class KeyboardEvent extends UIEvent {
            constructor(type, init = {}) {
                super(type, init);
                this.key = String((init && init.key) || '');
                this.code = String((init && init.code) || '');
                this.ctrlKey = Boolean(init && init.ctrlKey);
                this.shiftKey = Boolean(init && init.shiftKey);
                this.altKey = Boolean(init && init.altKey);
                this.metaKey = Boolean(init && init.metaKey);
            }
            static [Symbol.hasInstance](x) {
                return Boolean(x && typeof x === 'object' && Object.prototype.isPrototypeOf.call(KeyboardEvent.prototype, x));
            }
        }
        class InputEvent extends UIEvent {
            constructor(type, init = {}) {
                super(type, init);
                this.data = (init && init.data !== undefined) ? init.data : null;
                this.inputType = String((init && init.inputType) || '');
            }
            static [Symbol.hasInstance](x) {
                return Boolean(x && typeof x === 'object' && (Object.prototype.isPrototypeOf.call(InputEvent.prototype, x) || ((x.type === 'input' || x.type === 'change') && typeof x.preventDefault === 'function')));
            }
        }
        class FocusEvent extends UIEvent {
            constructor(type, init = {}) {
                super(type, init);
                this.relatedTarget = (init && init.relatedTarget) || null;
            }
        }
        class WheelEvent extends MouseEvent {
            constructor(type, init = {}) {
                super(type, init);
                this.deltaX = Number((init && init.deltaX) || 0);
                this.deltaY = Number((init && init.deltaY) || 0);
                this.deltaZ = Number((init && init.deltaZ) || 0);
                this.deltaMode = Number((init && init.deltaMode) || 0);
            }
        }
        class DragEvent extends MouseEvent {
            constructor(type, init = {}) {
                super(type, init);
                this.dataTransfer = (init && init.dataTransfer) || null;
            }
        }
        class ClipboardEvent extends Event {
            constructor(type, init = {}) {
                super(type, init);
                this.clipboardData = (init && init.clipboardData) || null;
            }
        }
        class TouchEvent extends UIEvent {
            constructor(type, init = {}) {
                super(type, init);
                this.touches = (init && init.touches) || [];
                this.targetTouches = (init && init.targetTouches) || [];
                this.changedTouches = (init && init.changedTouches) || [];
            }
        }
        class AnimationEvent extends Event {
            constructor(type, init = {}) {
                super(type, init);
                this.animationName = String((init && init.animationName) || '');
                this.elapsedTime = Number((init && init.elapsedTime) || 0);
                this.pseudoElement = String((init && init.pseudoElement) || '');
            }
        }
        class TransitionEvent extends Event {
            constructor(type, init = {}) {
                super(type, init);
                this.propertyName = String((init && init.propertyName) || '');
                this.elapsedTime = Number((init && init.elapsedTime) || 0);
                this.pseudoElement = String((init && init.pseudoElement) || '');
            }
        }
        class SubmitEvent extends Event {
            constructor(type, init = {}) {
                super(type, init);
                this.submitter = (init && init.submitter) || null;
            }
        }
        class HashChangeEvent extends Event {
            constructor(type, init = {}) {
                super(type, init);
                this.oldURL = String((init && init.oldURL) || '');
                this.newURL = String((init && init.newURL) || '');
            }
        }
        class PopStateEvent extends Event {
            constructor(type, init = {}) {
                super(type, init);
                this.state = (init && init.state) !== undefined ? init.state : null;
            }
        }
        class ErrorEvent extends Event {
            constructor(type, init = {}) {
                super(type, init);
                this.message = String((init && init.message) || '');
                this.filename = String((init && init.filename) || '');
                this.lineno = Number((init && init.lineno) || 0);
                this.colno = Number((init && init.colno) || 0);
                this.error = init ? init.error : undefined;
            }
        }
        class PromiseRejectionEvent extends Event {
            constructor(type, init = {}) {
                super(type, init);
                this.promise = init ? init.promise : undefined;
                this.reason = init ? init.reason : undefined;
            }
        }
        class DOMRectReadOnly {
            constructor(x = 0, y = 0, width = 0, height = 0) {
                this.x = Number(x) || 0;
                this.y = Number(y) || 0;
                this.width = Number(width) || 0;
                this.height = Number(height) || 0;
                this.top = this.y;
                this.left = this.x;
                this.right = this.x + this.width;
                this.bottom = this.y + this.height;
            }
            toJSON() {
                return { x: this.x, y: this.y, width: this.width, height: this.height, top: this.top, left: this.left, right: this.right, bottom: this.bottom };
            }
        }
        class DOMRect extends DOMRectReadOnly {}
        class CSSStyleSheet {
            constructor() { this.cssRules = []; this.disabled = false; }
            get rules() { return this.cssRules; }
            insertRule(rule, index = this.cssRules.length) {
                const idx = Math.max(0, Math.min(Number(index) || 0, this.cssRules.length));
                this.cssRules.splice(idx, 0, { cssText: String(rule || ''), style: {} });
                return idx;
            }
            deleteRule(index) {
                const idx = Number(index);
                if (Number.isInteger(idx) && idx >= 0 && idx < this.cssRules.length) this.cssRules.splice(idx, 1);
            }
            replaceSync(text) {
                this.cssRules = text ? [{ cssText: String(text), style: {} }] : [];
            }
            replace(text) {
                this.replaceSync(text);
                return Promise.resolve(this);
            }
        }
        class DOMParser {
            parseFromString(html) {
                if (!MockEl) return { nodeType: 9, documentElement: null, head: null, body: null, querySelector: () => null, querySelectorAll: () => [], getElementById: () => null };
                const htmlEl = new MockEl('html');
                const headEl = new MockEl('head');
                const bodyEl = new MockEl('body');
                htmlEl.appendChild(headEl);
                htmlEl.appendChild(bodyEl);
                bodyEl.innerHTML = String(html ?? '');
                return {
                    nodeType: 9,
                    nodeName: '#document',
                    documentElement: htmlEl,
                    head: headEl,
                    body: bodyEl,
                    querySelector: (sel) => htmlEl.querySelector(sel),
                    querySelectorAll: (sel) => htmlEl.querySelectorAll(sel),
                    getElementById: (id) => htmlEl.querySelector(`#${String(id || '').replace(/[^a-zA-Z0-9_-]/g, '')}`),
                };
            }
        }
        const NodeFilter = {
            SHOW_ALL: 0xFFFFFFFF,
            SHOW_ELEMENT: 1,
            SHOW_TEXT: 4,
            SHOW_COMMENT: 128,
            FILTER_ACCEPT: 1,
            FILTER_REJECT: 2,
            FILTER_SKIP: 3,
        };
        const CSS = {
            escape: (s) => String(s ?? '').replace(/([^\w-])/g, '\\$1'),
            supports: () => true,
        };
        const noopObserver = class { observe() {} unobserve() {} disconnect() {} takeRecords() { return []; } };
        // The headless VM has no real viewport. Lazy UIs (thumbnails, infinite lists, image
        // galleries) wait for IntersectionObserver before rendering content, so report every
        // observed element as fully visible once, asynchronously, like an on-screen element.
        class IntersectionObserver {
            constructor(cb, opts = {}) {
                this._cb = typeof cb === 'function' ? cb : () => {};
                this._targets = new Set();
                this._disconnected = false;
                this.root = (opts && opts.root) || null;
                this.rootMargin = String((opts && opts.rootMargin) || '0px');
                this.thresholds = [].concat((opts && opts.threshold !== undefined) ? opts.threshold : 0);
            }
            observe(target) {
                if (!target || this._targets.has(target)) return;
                this._targets.add(target);
                const timer = setTimeout(() => {
                    if (this._disconnected || !this._targets.has(target)) return;
                    let rect = { top: 0, left: 0, right: 0, bottom: 0, width: 0, height: 0, x: 0, y: 0 };
                    try { if (typeof target.getBoundingClientRect === 'function') rect = target.getBoundingClientRect(); } catch (_) {}
                    const entry = {
                        target,
                        isIntersecting: true,
                        intersectionRatio: 1,
                        boundingClientRect: rect,
                        intersectionRect: rect,
                        rootBounds: { top: 0, left: 0, right: 1280, bottom: 800, width: 1280, height: 800, x: 0, y: 0 },
                        time: Date.now(),
                    };
                    try { this._cb([entry], this); } catch (err) {
                        console.error('[PluginDom] IntersectionObserver callback error:', err && err.message ? err.message : String(err));
                    }
                }, 0);
                if (timer && typeof timer.unref === 'function') timer.unref();
            }
            unobserve(target) { this._targets.delete(target); }
            disconnect() { this._disconnected = true; this._targets.clear(); }
            takeRecords() { return []; }
        }
        class Storage {
            static [Symbol.hasInstance](x) {
                return Boolean(x && typeof x === 'object' && typeof x.getItem === 'function' && typeof x.setItem === 'function');
            }
        }
        class NodeList {
            static [Symbol.hasInstance](x) { return Array.isArray(x) || Boolean(x && typeof x === 'object' && typeof x.item === 'function'); }
        }
        class HTMLCollection {
            static [Symbol.hasInstance](x) { return Array.isArray(x) || Boolean(x && typeof x === 'object' && typeof x.item === 'function'); }
        }
        class NamedNodeMap {
            static [Symbol.hasInstance](x) { return Boolean(x && typeof x === 'object' && typeof x.getNamedItem === 'function'); }
        }
        class DOMTokenList {
            static [Symbol.hasInstance](x) { return Boolean(x && typeof x === 'object' && typeof x.contains === 'function' && typeof x.toggle === 'function'); }
        }
        class CSSStyleDeclaration {
            static [Symbol.hasInstance](x) { return Boolean(x && typeof x === 'object' && typeof x.setProperty === 'function'); }
        }
        const Option = function Option(text = '', value = undefined, defaultSelected = false, selected = false) {
            const el = MockEl ? new MockEl('option') : null;
            if (!el) return null;
            if (text !== undefined && text !== null) el.textContent = String(text);
            if (value !== undefined) el.setAttribute('value', String(value));
            if (defaultSelected) el.defaultSelected = true;
            if (selected) el.selected = true;
            return el;
        };
        const Image = function Image(w, h) {
            const el = MockEl ? new MockEl('img') : null;
            if (!el) return null;
            if (w !== undefined) el.setAttribute('width', String(w));
            if (h !== undefined) el.setAttribute('height', String(h));
            return el;
        };
        const Audio = function Audio(src) {
            const el = MockEl ? new MockEl('audio') : null;
            if (!el) return null;
            if (src !== undefined) el.setAttribute('src', String(src));
            return el;
        };
        const htmlTagClasses = {
            HTMLInputElement: makeHtmlTagClass('INPUT'),
            HTMLTextAreaElement: makeHtmlTagClass('TEXTAREA'),
            HTMLButtonElement: makeHtmlTagClass('BUTTON'),
            HTMLImageElement: makeHtmlTagClass('IMG'),
            HTMLSelectElement: makeHtmlTagClass('SELECT'),
            HTMLOptionElement: makeHtmlTagClass('OPTION'),
            HTMLOptGroupElement: makeHtmlTagClass('OPTGROUP'),
            HTMLLabelElement: makeHtmlTagClass('LABEL'),
            HTMLFieldSetElement: makeHtmlTagClass('FIELDSET'),
            HTMLTableElement: makeHtmlTagClass('TABLE'),
            HTMLTableRowElement: makeHtmlTagClass('TR'),
            HTMLTableCellElement: makeHtmlTagClass(['TD', 'TH']),
            HTMLDetailsElement: makeHtmlTagClass('DETAILS'),
            HTMLDialogElement: makeHtmlTagClass('DIALOG'),
            HTMLFormElement: makeHtmlTagClass('FORM'),
            HTMLDivElement: makeHtmlTagClass('DIV'),
            HTMLSpanElement: makeHtmlTagClass('SPAN'),
            HTMLAnchorElement: makeHtmlTagClass('A'),
            HTMLCanvasElement: makeHtmlTagClass('CANVAS'),
            HTMLIFrameElement: makeHtmlTagClass('IFRAME'),
            HTMLStyleElement: makeHtmlTagClass('STYLE'),
            HTMLScriptElement: makeHtmlTagClass('SCRIPT'),
            HTMLTemplateElement: makeHtmlTagClass('TEMPLATE'),
        };
        // Browser DOM libraries reach for native prototype members directly, e.g. Radix UI's
        // `Object.getOwnPropertyDescriptor(window.HTMLSelectElement.prototype, 'value').set`
        // or `HTMLInputElement.prototype 'checked'`, and call them on real nodes. Expose the
        // mock element's accessors/methods on every DOM interface prototype so those calls
        // forward to the actual MockElement implementation instead of throwing.
        if (MockEl) {
            const forwardDescs = new Map();
            for (let proto = MockEl.prototype; proto && proto !== Object.prototype; proto = Object.getPrototypeOf(proto)) {
                for (const key of Object.getOwnPropertyNames(proto)) {
                    if (key === 'constructor' || forwardDescs.has(key)) continue;
                    const d = Object.getOwnPropertyDescriptor(proto, key);
                    if (!d) continue;
                    if (typeof d.get === 'function' || typeof d.set === 'function') {
                        forwardDescs.set(key, {
                            configurable: true,
                            enumerable: true,
                            get: typeof d.get === 'function' ? function forwardedGet() { return d.get.call(this); } : undefined,
                            set: typeof d.set === 'function' ? function forwardedSet(v) { d.set.call(this, v); } : undefined,
                        });
                    } else if (typeof d.value === 'function') {
                        const impl = d.value;
                        forwardDescs.set(key, {
                            configurable: true,
                            enumerable: false,
                            writable: true,
                            value: function forwardedMethod(...args) { return impl.apply(this, args); },
                        });
                    }
                }
            }
            const targets = [Element.prototype, HTMLElement.prototype, SVGElement.prototype, ...Object.values(htmlTagClasses).map((C) => C.prototype)];
            for (const target of targets) {
                for (const [key, desc] of forwardDescs) {
                    try { Object.defineProperty(target, key, desc); } catch (_) {}
                }
            }
            const nodeForwardKeys = [
                'contains', 'compareDocumentPosition', 'getRootNode',
                'appendChild', 'removeChild', 'replaceChild', 'insertBefore', 'cloneNode',
                'textContent', 'childNodes', 'firstChild', 'lastChild',
                'parentNode', 'parentElement', 'nextSibling', 'previousSibling',
                'ownerDocument', 'isConnected',
            ];
            for (const key of nodeForwardKeys) {
                const desc = forwardDescs.get(key);
                if (desc) {
                    try { Object.defineProperty(Node.prototype, key, desc); } catch (_) {}
                }
            }
            for (const evMethod of ['addEventListener', 'removeEventListener', 'dispatchEvent']) {
                const noop = EventTarget.prototype[evMethod];
                EventTarget.prototype[evMethod] = function forwardedEventTargetMethod(...args) {
                    const own = this && this[evMethod];
                    if (typeof own === 'function' && own !== EventTarget.prototype[evMethod]) return own.apply(this, args);
                    return noop.apply(this, args);
                };
            }
        }
        const emptyComputedStyle = new Proxy(Object.create(null), {
            get: (_t, prop) => {
                if (prop === 'getPropertyValue') return () => '';
                if (prop === 'setProperty' || prop === 'removeProperty') return () => '';
                if (prop === 'item') return () => '';
                if (prop === 'length') return 0;
                if (prop === 'cssText') return '';
                return typeof prop === 'string' ? '' : undefined;
            },
            set: () => true,
        });
        return {
            EventTarget,
            Node,
            Element,
            HTMLElement,
            SVGElement,
            Text,
            Document,
            DocumentFragment,
            Storage,
            NodeList,
            HTMLCollection,
            NamedNodeMap,
            DOMTokenList,
            CSSStyleDeclaration,
            CSSStyleSheet,
            DOMRectReadOnly,
            DOMRect,
            Option,
            Image,
            Audio,
            ...htmlTagClasses,
            Event,
            CustomEvent,
            UIEvent,
            MouseEvent,
            PointerEvent,
            KeyboardEvent,
            InputEvent,
            FocusEvent,
            WheelEvent,
            DragEvent,
            ClipboardEvent,
            TouchEvent,
            AnimationEvent,
            TransitionEvent,
            SubmitEvent,
            HashChangeEvent,
            PopStateEvent,
            ErrorEvent,
            PromiseRejectionEvent,
            NodeFilter,
            DOMParser,
            CSS,
            getSelection: () => (sharedMockDom && sharedMockDom.syncDoc ? sharedMockDom.syncDoc.getSelection() : { rangeCount: 0, isCollapsed: true, toString: () => '', removeAllRanges() {}, addRange() {}, getRangeAt: () => null }),
            getComputedStyle: (el) => (el && el.style ? el.style : emptyComputedStyle),
            ResizeObserver: noopObserver,
            IntersectionObserver,
            scrollTo() {},
            scrollBy() {},
            scroll() {},
            focus() {},
            blur() {},
            print() {},
            open() { return null; },
            close() {},
            scrollX: 0,
            scrollY: 0,
            pageXOffset: 0,
            pageYOffset: 0,
            outerWidth: 1280,
            outerHeight: 800,
            screenX: 0,
            screenY: 0,
            screen: { width: 1280, height: 800, availWidth: 1280, availHeight: 800, colorDepth: 24, pixelDepth: 24 },
            visualViewport: {
                width: 1280,
                height: 800,
                offsetLeft: 0,
                offsetTop: 0,
                pageLeft: 0,
                pageTop: 0,
                scale: 1,
                addEventListener() {},
                removeEventListener() {},
            },
            requestIdleCallback: (fn) => setTimeout(() => {
                if (typeof fn === 'function') fn({ didTimeout: false, timeRemaining: () => 50 });
            }, 0),
            cancelIdleCallback: (id) => clearTimeout(id),
            navigator: {
                userAgent: 'Mozilla/5.0 RisuMote/1.0',
                language: 'ko-KR',
                languages: ['ko-KR', 'ko', 'en-US'],
                clipboard: {
                    writeText: async () => {},
                    readText: async () => '',
                },
            },
            innerWidth: 1280,
            innerHeight: 800,
            devicePixelRatio: 1,
        };
    }

    const SURFACE_HOST_SHELL_SEG_RE = /^(?:html|body|:root|\.(?:default-chat-screen|chat-message-container|risu-chat|chattext|chat-width|prose|prose-invert))(?::(?!:)[a-zA-Z-]+(?:\([^)]*\))?)*(?=$|[\s>+~]|::)/i;
    const SURFACE_PC_CHROME_SEG_RE = /^(?:\.z-1100|\.bg-darkbg|\.text-input-area|\.button-icon-tray|button\.text-textcolor2)(?:$|[\s.:#[>+~])/i;

    function stripCssNegationPseudoForSurface(sel) {
        const text = String(sel || '');
        let out = '';
        let i = 0;
        let quote = '';
        while (i < text.length) {
            const c = text[i];
            if (quote) {
                out += c;
                if (c === '\\' && i + 1 < text.length) { i++; out += text[i]; }
                else if (c === quote) quote = '';
                i++;
                continue;
            }
            if (c === '"' || c === "'") { quote = c; out += c; i++; continue; }
            if (text.slice(i, i + 5).toLowerCase() === ':not(') {
                let depth = 1;
                let q2 = '';
                let j = i + 5;
                for (; j < text.length && depth > 0; j++) {
                    const ch = text[j];
                    if (q2) {
                        if (ch === '\\') { j++; continue; }
                        if (ch === q2) q2 = '';
                        continue;
                    }
                    if (ch === '"' || ch === "'") { q2 = ch; continue; }
                    if (ch === '(') depth++;
                    else if (ch === ')') depth--;
                }
                i = j;
                continue;
            }
            out += c;
            i++;
        }
        return out;
    }

    function hasPositivePluginSelectorForSurface(sel) {
        return /[.#\[]/.test(stripCssNegationPseudoForSurface(sel));
    }

    function splitCssSelectorsForSurface(selText) {
        const out = [];
        let start = 0;
        let pDepth = 0;
        let bDepth = 0;
        let quote = '';
        const text = String(selText || '');
        for (let i = 0; i < text.length; i++) {
            const c = text[i];
            if (quote) {
                if (c === '\\') { i++; continue; }
                if (c === quote) quote = '';
                continue;
            }
            if (c === '"' || c === "'") { quote = c; continue; }
            if (c === '(') pDepth++;
            else if (c === ')' && pDepth > 0) pDepth--;
            else if (c === '[') bDepth++;
            else if (c === ']' && bDepth > 0) bDepth--;
            else if (c === ',' && pDepth === 0 && bDepth === 0) {
                out.push(text.slice(start, i));
                start = i + 1;
            }
        }
        out.push(text.slice(start));
        return out;
    }

    function isPcShellOnlySelector(rawSel) {
        let cur = String(rawSel || '').trim();
        if (!cur) return true;
        let strippedHostShell = false;
        let lastComb = '';
        while (cur) {
            const m = cur.match(SURFACE_HOST_SHELL_SEG_RE);
            if (!m) break;
            strippedHostShell = true;
            const rest = cur.slice(m[0].length);
            if (!rest) { cur = ''; break; }
            if (rest.startsWith('::')) { cur = rest; break; }
            const combMatch = rest.match(/^\s*([>+~])\s*|\s+/);
            if (!combMatch) break;
            lastComb = combMatch[1] || ' ';
            cur = rest.slice(combMatch[0].length).trim();
        }
        if (!cur || cur.startsWith('::')) return true;
        if (strippedHostShell && lastComb === '>') {
            const firstCompound = cur.split(/[\s>+~]/)[0] || '';
            if (!hasPositivePluginSelectorForSurface(firstCompound)) return true;
        }
        if (!hasPositivePluginSelectorForSurface(cur)) return true;
        if (SURFACE_PC_CHROME_SEG_RE.test(cur)) return true;
        return false;
    }

    function inspectChatSurfaceStylesheet(css) {
        const clean = String(css || '').replace(/\/\*[\s\S]*?\*\//g, '');
        let totalRuleSels = 0;
        let nonShellRuleSels = 0;
        let hasImport = false;
        let start = 0;
        let pDepth = 0;
        let quote = '';
        for (let i = 0; i < clean.length; i++) {
            const c = clean[i];
            if (quote) {
                if (c === '\\') { i++; continue; }
                if (c === quote) quote = '';
                continue;
            }
            if (c === '"' || c === "'") { quote = c; continue; }
            if (c === '(') { pDepth++; continue; }
            if (c === ')' && pDepth > 0) { pDepth--; continue; }
            if (c === ';' && pDepth === 0) {
                const stmt = clean.slice(start, i + 1).trim();
                if (/^@import\b/i.test(stmt)) hasImport = true;
                start = i + 1;
                continue;
            }
            if (c === '{') {
                const header = clean.slice(start, i).trim();
                let depth = 1;
                let q2 = '';
                let j = i + 1;
                for (; j < clean.length && depth > 0; j++) {
                    const ch = clean[j];
                    if (q2) {
                        if (ch === '\\') { j++; continue; }
                        if (ch === q2) q2 = '';
                        continue;
                    }
                    if (ch === '"' || ch === "'") { q2 = ch; continue; }
                    if (ch === '{') depth++;
                    else if (ch === '}') depth--;
                }
                const body = clean.slice(i + 1, Math.max(i + 1, j - 1));
                i = j - 1;
                start = j;
                pDepth = 0;
                if (!header) continue;
                if (/^@(?:keyframes|-webkit-keyframes|font-face|property|counter-style|page)\b/i.test(header)) {
                    continue;
                }
                if (/^@(?:media|supports|layer|container|document)\b/i.test(header)) {
                    const sub = inspectChatSurfaceStylesheet(body);
                    totalRuleSels += sub.totalRuleSels;
                    nonShellRuleSels += sub.nonShellRuleSels;
                    if (sub.hasImport) hasImport = true;
                } else if (!header.startsWith('@')) {
                    for (const rawSel of splitCssSelectorsForSurface(header)) {
                        if (!rawSel || !rawSel.trim()) continue;
                        totalRuleSels += 1;
                        if (!isPcShellOnlySelector(rawSel)) nonShellRuleSels += 1;
                    }
                }
            }
        }
        return { totalRuleSels, nonShellRuleSels, hasImport };
    }

    function collectChatSurfaceStyles(mockDom) {
        const rawStyles = collectMockDomStyles(mockDom);
        if (!rawStyles.length) return [];
        const infos = rawStyles.map((css) => ({ css, info: inspectChatSurfaceStylesheet(css) }));
        let droppedPcShellCount = 0;
        let keptRuleBearingCount = 0;
        for (const item of infos) {
            if (item.info.totalRuleSels > 0 && item.info.nonShellRuleSels === 0) {
                droppedPcShellCount += 1;
            } else if (item.info.nonShellRuleSels > 0) {
                keptRuleBearingCount += 1;
            }
        }
        const dropOrphanImports = droppedPcShellCount > 0 && keptRuleBearingCount === 0;
        const out = [];
        for (const item of infos) {
            if (item.info.totalRuleSels > 0 && item.info.nonShellRuleSels === 0) continue;
            if (dropOrphanImports && item.info.totalRuleSels === 0 && item.info.hasImport) continue;
            out.push(item.css);
        }
        return out;
    }

    function collectMockDomStyles(mockDom) {
        const styles = [];
        const seen = new Set();
        if (!mockDom) return styles;
        const pushStyleEl = (st) => {
            if (!st || st.tagName !== 'STYLE') return;
            const txt = st.textContent || st.innerHTML || '';
            if (txt && !seen.has(txt)) {
                seen.add(txt);
                styles.push(txt);
            }
        };
        const docEl = mockDom.documentElement;
        const head = mockDom.head;
        const body = mockDom.body;
        if (docEl && typeof docEl.querySelectorAll === 'function') {
            for (const st of docEl.querySelectorAll('style')) pushStyleEl(st);
        }
        for (const container of [docEl, head, body]) {
            if (!container) continue;
            if (typeof container.querySelectorAll === 'function') {
                for (const st of container.querySelectorAll('style')) pushStyleEl(st);
            }
            for (const st of container.children || []) pushStyleEl(st);
        }
        return styles;
    }

    function isNodeVisiblyHidden(el) {
        if (!el || el.nodeType !== 1) return true;
        if (el.hasAttribute('hidden')) return true;
        const stAttr = (el.attributes && el.attributes.get('style')) || '';
        if (/display\s*:\s*none|visibility\s*:\s*hidden/i.test(stAttr)) return true;
        return false;
    }

    function hasVisibleContent(el) {
        if (!el || el.nodeType !== 1) return false;
        const inner = el.innerHTML || el.textContent || '';
        return Boolean(inner.trim() || (el.children && el.children.length));
    }
    function isPersistentToastOrBadge(el) {
        if (!el || el.nodeType !== 1) return false;
        if (el.hasAttribute('data-am-toast-region') || el.hasAttribute('data-am-count-region')) return true;
        if (el.classList && (el.classList.contains('x-risu-am-generation-count') || el.classList.contains('x-risu-am-runtime-toast-stack'))) {
            return true;
        }
        return false;
    }
    function isInlineFloatingWidgetElement(el) {
        if (!el || el.nodeType !== 1) return false;
        if (el.hasAttribute('x-libra-book-dock') || el.id === 'libra-book-dock-root' || el.id === 'libra-book-dock-menu') {
            return true;
        }
        if (isExplicitModalElement(el)) return false;
        const stAttr = (el.attributes && el.attributes.get('style')) || '';
        if (!/position\s*:\s*fixed/i.test(stAttr)) return false;
        const hasInsetZero = /inset\s*:\s*0(?:px|%|rem|em)?(?:\s|;|$)/i.test(stAttr);
        const hasFullBounds = /(?:^|;)\s*top\s*:\s*0/i.test(stAttr)
            && /(?:^|;)\s*bottom\s*:\s*0/i.test(stAttr)
            && /(?:^|;)\s*left\s*:\s*0/i.test(stAttr)
            && /(?:^|;)\s*right\s*:\s*0/i.test(stAttr);
        const hasFullSize = /width\s*:\s*100(?:%|vw)/i.test(stAttr) && /height\s*:\s*100(?:%|vh|dvh)/i.test(stAttr);
        return !(hasInsetZero || hasFullBounds || hasFullSize);
    }

    function isExplicitModalElement(el) {
        if (!el || el.nodeType !== 1) return false;
        if (isNodeVisiblyHidden(el) || isPersistentToastOrBadge(el)) return false;
        const tag = String(el.tagName || '').toUpperCase();
        if (tag === 'DIALOG' && el.hasAttribute('open')) return true;
        const role = String((el.attributes && el.attributes.get('role')) || '').toLowerCase();
        if (role === 'dialog' || role === 'alertdialog') return true;
        if (String((el.attributes && el.attributes.get('aria-modal')) || '').toLowerCase() === 'true') return true;
        if (el.attributes) {
            for (const aName of el.attributes.keys()) {
                if (/^(?:data-am-(?:viewer|lightbox|modal|inspector|gallery|dialog|sheet|drawer|overlay)|data-plugin-modal|data-modal)/i.test(aName)) {
                    return true;
                }
            }
        }
        const cls = String(el.className || '');
        if (!/(?:^|[-_\s])(?:toast|count|toolbar|badge|fab|generation-count)(?:$|[-_\s])/i.test(cls)
            && /(?:^|[-_\s])(?:modal|dialog|viewer|lightbox|inspector|gallery|sheet|drawer|popup)(?:$|[-_\s])/i.test(cls)) {
            return true;
        }
        return false;
    }

    function describeOverlayElement(el) {
        let key = '';
        if (el && el.id) {
            key = String(el.id).trim();
        }
        if (!key && el && el.attributes) {
            for (const aName of el.attributes.keys()) {
                if (/^(?:data-am-(?:viewer|lightbox|modal|inspector|gallery|dialog|sheet|drawer)|data-plugin-modal|data-modal)/i.test(aName)) {
                    const aVal = String(el.attributes.get(aName) || '').trim();
                    key = aVal && aVal !== 'true' && aVal !== '1' ? `${aName}:${aVal}` : aName;
                    break;
                }
            }
        }
        if (!key && el && el.className) {
            const clsTokens = String(el.className).split(/\s+/).filter(Boolean).map((c) => c.replace(/^x-risu-/, ''));
            const modalCls = clsTokens.find((c) => /(?:modal|dialog|viewer|lightbox|inspector|gallery|sheet|drawer|popup)/i.test(c));
            key = modalCls || clsTokens[0] || '';
        }
        if (!key) key = `overlay-${String((el && el.tagName) || 'div').toLowerCase()}`;

        let label = '';
        if (el && typeof el.querySelector === 'function') {
            const heading = el.querySelector('h1, h2, h3, [role="heading"], [data-am-modal-title]');
            if (heading) label = String(heading.textContent || '').replace(/\s+/g, ' ').trim();
        }
        if (!label && el && el.attributes) {
            label = String(el.attributes.get('aria-label') || el.attributes.get('title') || '').replace(/\s+/g, ' ').trim();
        }
        if (!label) {
            if (/inspector|viewer|gallery|lightbox/i.test(key)) label = '삽화 뷰어 · 관리 모달';
            else if (/range|scene|setting/i.test(key)) label = '장면 · 설정 모달';
            else if (/modal|dialog|popup|drawer|sheet/i.test(key)) label = `팝업 모달 (${key})`;
            else label = `플러그인 오버레이 (${key})`;
        }
        return { key, label: label.slice(0, 64), autoPopup: true };
    }

    function extractTriggerKeyFromElement(el) {
        if (!el || el.nodeType !== 1 || !el.attributes) return '';
        const actionAttrs = [
            'data-am-runtime-generation-count-action',
            'data-am-viewer-action',
            'data-am-image-action',
            'data-am-illustration-action',
            'data-am-gallery-action',
            'data-am-action',
            'data-am-runtime-toast-action',
        ];
        for (const aName of actionAttrs) {
            const v = el.attributes.get(aName);
            if (v !== undefined && v !== null && String(v).trim() !== '') {
                return `trigger:${aName}=${String(v).trim()}`;
            }
        }
        if (el.id) return `trigger:#${String(el.id).trim()}`;
        const txt = String(el.attributes.get('aria-label') || el.attributes.get('title') || el.textContent || '').replace(/\s+/g, ' ').trim();
        if (!txt || txt === '-' || txt === '+' || txt === '−') return '';
        return `trigger:label:${txt.toLowerCase().slice(0, 40)}`;
    }
    function extractOverlayEntries(mockDom) {
        const out = [];
        if (!mockDom || !mockDom.body) return out;
        const collectModalDescendants = (node) => {
            if (!node || node.nodeType !== 1 || isNodeVisiblyHidden(node)) return;
            if (isExplicitModalElement(node)) {
                if (hasVisibleContent(node)) {
                    out.push({ ...describeOverlayElement(node), html: node.outerHTML });
                }
                return;
            }
            for (const sub of node.children || []) {
                collectModalDescendants(sub);
            }
        };
        const collectFromNode = (el) => {
            if (!el || el === mockDom.chatScreen || el.tagName === 'STYLE' || el.tagName === 'SCRIPT') return;
            if (isNodeVisiblyHidden(el)) return;
            if (typeof el.hasAttribute === 'function' && el.hasAttribute('data-plugin-chat-panel')) return;
            if (isPersistentToastOrBadge(el) || isInlineFloatingWidgetElement(el)) {
                // Persistent floating bars/toasts and compact fixed widgets stay inline; only explicit modal children inside them open overlays
                for (const sub of el.children || []) {
                    collectModalDescendants(sub);
                }
                return;
            }
            if (typeof el.hasAttribute === 'function' && (el.hasAttribute('data-am-floating-viewport') || el.hasAttribute('x-am-root-host'))) {
                for (const sub of el.children || []) {
                    collectFromNode(sub);
                }
                return;
            }
            const countReg = typeof el.querySelector === 'function' ? el.querySelector('[data-am-count-region]') : null;
            const toastReg = typeof el.querySelector === 'function' ? el.querySelector('[data-am-toast-region]') : null;
            if (countReg || toastReg) {
                for (const sub of el.children || []) {
                    collectFromNode(sub);
                }
                return;
            }
            if (!hasVisibleContent(el)) return;
            out.push({ ...describeOverlayElement(el), html: el.outerHTML });
        };
        for (const ch of mockDom.body.children || []) {
            collectFromNode(ch);
        }
        if (mockDom.documentElement) {
            for (const ch of mockDom.documentElement.children || []) {
                if (ch === mockDom.head || ch === mockDom.body) continue;
                collectFromNode(ch);
            }
        }
        return out;
    }

    function extractOverlayBlocks(mockDom) {
        return extractOverlayEntries(mockDom).map((e) => e.html);
    }

    function snapshotPreOpenState(record, mockDom) {
        if (!record || !record.liveGui || !mockDom) return;
        record.liveGui.preOpenNodes.clear();
        record.liveGui.preOpenStates.clear();
        const capture = (ch) => {
            if (!ch || ch === mockDom.chatScreen || ch === mockDom.head || ch === mockDom.body) return;
            record.liveGui.preOpenNodes.add(ch);
            record.liveGui.preOpenStates.set(ch, {
                hadHidden: typeof ch.hasAttribute === 'function' ? ch.hasAttribute('hidden') : false,
                styleRaw: (ch.attributes && ch.attributes.has('style')) ? ch.attributes.get('style') : null,
            });
        };
        if (mockDom.body) {
            for (const ch of mockDom.body.children || []) capture(ch);
        }
        if (mockDom.documentElement) {
            for (const ch of mockDom.documentElement.children || []) capture(ch);
        }
    }
    /** Returns the nodes it took out of the document, with the parent each one had. */
    function removeLiveGuiEntryNodes(live, mockDom) {
        const removed = [];
        const nodes = [
            ...((mockDom.body && mockDom.body.children) || []),
            ...((mockDom.documentElement && mockDom.documentElement.children) || []),
        ];
        const visited = new Set();
        for (const ch of nodes) {
            if (!ch || visited.has(ch)) continue;
            visited.add(ch);
            if (ch === mockDom.chatScreen || ch === mockDom.head || ch === mockDom.body) continue;
            if (ch.tagName === 'STYLE' || ch.tagName === 'SCRIPT') continue;
            if (typeof ch.hasAttribute === 'function') {
                if (ch.hasAttribute('data-plugin-chat-panel')) continue;
                if (ch.hasAttribute('data-am-floating-viewport') || ch.hasAttribute('data-am-count-region') || ch.hasAttribute('data-am-toast-region')) continue;
            }
            if (live && !live.preOpenNodes.has(ch)) {
                const parent = ch.parentNode;
                try { ch.remove(); } catch (_) {}
                if (parent && !ch.parentNode) removed.push({ node: ch, parent });
            } else if (live && live.preOpenStates.has(ch)) {
                const prev = live.preOpenStates.get(ch);
                try {
                    if (prev.hadHidden) ch.setAttribute('hidden', '');
                    else ch.removeAttribute('hidden');
                    if (prev.styleRaw !== null) {
                        if (typeof ch.setStyleAttribute === 'function') void ch.setStyleAttribute(prev.styleRaw);
                        else ch.setAttribute('style', prev.styleRaw);
                    } else {
                        ch.removeAttribute('style');
                    }
                } catch (_) {}
            }
        }
        return removed;
    }

globalThis.__rsDomLib = {
  attrNameToDatasetKey,
  parseAttributesFromHtml,
  createHeadlessMockDom,
  buildSandboxDomGlobals,
  collectMockDomStyles,
  collectChatSurfaceStyles,
  isNodeVisiblyHidden,
  hasVisibleContent,
  isPersistentToastOrBadge,
  isInlineFloatingWidgetElement,
  isExplicitModalElement,
  describeOverlayElement,
  extractTriggerKeyFromElement,
  extractOverlayEntries,
  extractOverlayBlocks,
  snapshotPreOpenState,
  removeLiveGuiEntryNodes,
};
