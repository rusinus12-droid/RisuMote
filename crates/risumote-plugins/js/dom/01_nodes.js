// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt

    function makeSafeNodeList(arr) {
        const list = Array.isArray(arr) ? arr : [];
        const target = {
            async length() { return list.length; },
            async at(i) {
                const idx = Number(i);
                return Number.isInteger(idx) && idx >= 0 && idx < list.length ? list[idx] : undefined;
            },
            item(i) {
                const idx = Number(i);
                return Number.isInteger(idx) && idx >= 0 && idx < list.length ? list[idx] : null;
            },
            forEach(fn, thisArg) { list.forEach(fn, thisArg); },
            map(fn, thisArg) { return list.map(fn, thisArg); },
            filter(fn, thisArg) { return list.filter(fn, thisArg); },
            some(fn, thisArg) { return list.some(fn, thisArg); },
            [Symbol.iterator]() { return list[Symbol.iterator](); },
        };
        for (let i = 0; i < list.length; i += 1) target[i] = list[i];
        return target;
    }

    function makeCollectionArray(arr) {
        const list = Array.isArray(arr) ? arr : [];
        Object.defineProperties(list, {
            item: {
                value: (i) => {
                    const idx = Number(i);
                    return Number.isInteger(idx) && idx >= 0 && idx < list.length ? list[idx] : null;
                },
                enumerable: false,
                configurable: true,
            },
            namedItem: {
                value: (name) => {
                    const target = String(name ?? '');
                    return list.find((el) => el && (el.id === target || (typeof el.getAttribute === 'function' && el.getAttribute('name') === target))) || null;
                },
                enumerable: false,
                configurable: true,
            },
        });
        return list;
    }

    class AttrMap extends Map {
        get length() { return this.size; }
        item(i) {
            const idx = Number(i);
            if (!Number.isInteger(idx) || idx < 0 || idx >= this.size) return null;
            let k = 0;
            for (const [name, value] of this.entries()) {
                if (k === idx) return { name, value };
                k += 1;
            }
            return null;
        }
        getNamedItem(name) {
            const k = String(name ?? '');
            return this.has(k) ? { name: k, value: this.get(k) } : null;
        }
        setNamedItem(attr) {
            if (attr && typeof attr.name === 'string') {
                this.set(attr.name, String(attr.value ?? ''));
            }
            return null;
        }
        removeNamedItem(name) {
            const prev = this.getNamedItem(name);
            if (prev) this.delete(prev.name);
            return prev;
        }
        *[Symbol.iterator]() {
            for (const [name, value] of this.entries()) {
                yield { name, value };
            }
        }
    }

    let nodeSeq = 0;

    function computeRootNode(node, opts) {
        let cur = unwrapEl(node);
        if (!cur || typeof cur !== 'object') return cur;
        while (cur.parentNode) cur = cur.parentNode;
        if (cur === documentElement || cur === syncDoc || (opts && opts.composed && cur.nodeType === 1 && cur._isConnectedFast)) {
            return syncDoc;
        }
        return cur;
    }

    function computeCompareDocumentPosition(aRaw, bRaw) {
        const a = unwrapEl(aRaw);
        const b = unwrapEl(bRaw);
        if (!a || !b) return 1; // DISCONNECTED
        if (a === b) return 0;
        const norm = (n) => (n === syncDoc ? documentElement : n);
        const na = norm(a);
        const nb = norm(b);
        if (na === nb) return a === syncDoc ? 20 : 10; // CONTAINS(8)+CONTAINED_BY(16) or reverse? Keep 0? Wait: syncDoc contains documentElement
        const chainA = [];
        for (let c = na; c; c = c.parentNode) chainA.unshift(c);
        const chainB = [];
        for (let c = nb; c; c = c.parentNode) chainB.unshift(c);
        if (chainA[0] !== chainB[0]) return 1 | 32; // DISCONNECTED | IMPLEMENTATION_SPECIFIC
        let i = 0;
        const minLen = Math.min(chainA.length, chainB.length);
        while (i < minLen && chainA[i] === chainB[i]) i += 1;
        if (i === chainA.length) return 4 | 16; // b is descendant of a -> FOLLOWING | CONTAINED_BY
        if (i === chainB.length) return 2 | 8;  // b is ancestor of a -> PRECEDING | CONTAINS
        const parent = chainA[i - 1];
        const siblings = Array.isArray(parent.childNodes) ? parent.childNodes : [];
        const idxA = siblings.indexOf(chainA[i]);
        const idxB = siblings.indexOf(chainB[i]);
        if (idxA >= 0 && idxB >= 0) return idxA < idxB ? 4 : 2;
        return 1;
    }

    function insertNodesRelative(anchor, refNode, items) {
        const parent = anchor && anchor.parentNode;
        if (!parent || typeof parent.insertBefore !== 'function') return;
        for (const item of items) {
            if (item === null || item === undefined) continue;
            const unwrapped = unwrapEl(item);
            parent.insertBefore(typeof unwrapped === 'string' ? new MockTextNode(unwrapped) : unwrapped, refNode);
        }
    }

    class MockCommentNode {
        constructor(text = '') {
            this.nodeType = 8;
            this.nodeName = '#comment';
            this.parentNode = null;
            this.parentElement = null;
            this._isConnectedFast = false;
            this._data = String(text ?? '');
        }
        get ownerDocument() { return syncDoc; }
        get childNodes() { return makeCollectionArray([]); }
        get children() { return makeCollectionArray([]); }
        get firstChild() { return null; }
        get lastChild() { return null; }
        get isConnected() {
            return Boolean(this._isConnectedFast);
        }
        get nextSibling() {
            if (!this.parentNode || !Array.isArray(this.parentNode.childNodes)) return null;
            const idx = this.parentNode.childNodes.indexOf(this);
            return idx >= 0 && idx + 1 < this.parentNode.childNodes.length ? this.parentNode.childNodes[idx + 1] : null;
        }
        get previousSibling() {
            if (!this.parentNode || !Array.isArray(this.parentNode.childNodes)) return null;
            const idx = this.parentNode.childNodes.indexOf(this);
            return idx > 0 ? this.parentNode.childNodes[idx - 1] : null;
        }
        get data() { return this._data; }
        set data(v) { const s = String(v ?? ''); if (this._data !== s) { this._data = s; bumpDomMutation(); } }
        get nodeValue() { return this._data; }
        set nodeValue(v) { const s = String(v ?? ''); if (this._data !== s) { this._data = s; bumpDomMutation(); } }
        get textContent() { return this._data; }
        set textContent(v) { const s = String(v ?? ''); if (this._data !== s) { this._data = s; bumpDomMutation(); } }
        get length() { return this._data.length; }
        getRootNode(opts) { return computeRootNode(this, opts); }
        compareDocumentPosition(other) { return computeCompareDocumentPosition(this, other); }
        contains(target) { return unwrapEl(target) === this; }
        before(...items) { insertNodesRelative(this, this, items); }
        after(...items) { insertNodesRelative(this, this.nextSibling, items); }
        addEventListener() {}
        removeEventListener() {}
        dispatchEvent() { return true; }
        remove() {
            if (this.parentNode && typeof this.parentNode.removeChild === 'function') {
                this.parentNode.removeChild(this);
            }
        }
        replaceWith(...nodes) {
            if (this.parentNode && typeof this.parentNode._replaceChildWithMany === 'function') {
                this.parentNode._replaceChildWithMany(this, nodes);
            }
        }
        cloneNode() { return new MockCommentNode(this._data); }
    }

    class MockTextNode {
        constructor(text = '') {
            this.nodeType = 3;
            this.nodeName = '#text';
            this.parentNode = null;
            this.parentElement = null;
            this._isConnectedFast = false;
            this._data = String(text ?? '');
        }
        get ownerDocument() { return syncDoc; }
        get childNodes() { return makeCollectionArray([]); }
        get children() { return makeCollectionArray([]); }
        get firstChild() { return null; }
        get lastChild() { return null; }
        get isConnected() {
            return Boolean(this._isConnectedFast);
        }
        get nextSibling() {
            if (!this.parentNode || !Array.isArray(this.parentNode.childNodes)) return null;
            const idx = this.parentNode.childNodes.indexOf(this);
            return idx >= 0 && idx + 1 < this.parentNode.childNodes.length ? this.parentNode.childNodes[idx + 1] : null;
        }
        get previousSibling() {
            if (!this.parentNode || !Array.isArray(this.parentNode.childNodes)) return null;
            const idx = this.parentNode.childNodes.indexOf(this);
            return idx > 0 ? this.parentNode.childNodes[idx - 1] : null;
        }
        get data() { return this._data; }
        set data(v) { const s = String(v ?? ''); if (this._data !== s) { this._data = s; bumpDomMutation(); } }
        get nodeValue() { return this._data; }
        set nodeValue(v) { const s = String(v ?? ''); if (this._data !== s) { this._data = s; bumpDomMutation(); } }
        get textContent() { return this._data; }
        set textContent(v) { const s = String(v ?? ''); if (this._data !== s) { this._data = s; bumpDomMutation(); } }
        get length() { return this._data.length; }
        getRootNode(opts) { return computeRootNode(this, opts); }
        compareDocumentPosition(other) { return computeCompareDocumentPosition(this, other); }
        contains(target) { return unwrapEl(target) === this; }
        before(...items) { insertNodesRelative(this, this, items); }
        after(...items) { insertNodesRelative(this, this.nextSibling, items); }
        addEventListener() {}
        removeEventListener() {}
        dispatchEvent() { return true; }
        remove() {
            if (this.parentNode && typeof this.parentNode.removeChild === 'function') {
                this.parentNode.removeChild(this);
            }
        }
        replaceWith(...nodes) {
            if (this.parentNode && typeof this.parentNode._replaceChildWithMany === 'function') {
                this.parentNode._replaceChildWithMany(this, nodes);
            }
        }
        cloneNode() { return new MockTextNode(this._data); }
    }

    function parseHtmlAttributesIntoElement(el, rawAttrStr) {
        if (!rawAttrStr) return;
        const rx = /([a-zA-Z0-9_:@.-]+)(?:\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s"'=<>`]+)))?/g;
        let m;
        while ((m = rx.exec(rawAttrStr)) !== null) {
            const k = m[1];
            const rawVal = m[2] !== undefined ? m[2] : (m[3] !== undefined ? m[3] : (m[4] !== undefined ? m[4] : ''));
            el.setAttribute(k, rawVal.indexOf('&') >= 0 ? decodeHtmlEntities(rawVal) : rawVal);
        }
    }

    function parseHtmlFragmentToNodes(rawHtml) {
        perfCounters.parse += 1;
        const root = new MockElement('#fragment');
        root.nodeType = 11;
        const stack = [root];
        const html = String(rawHtml ?? '');
        let i = 0;
        const appendNodeToCur = (node) => {
            const parent = stack[stack.length - 1];
            if (parent.tagName === 'TEMPLATE' && parent.content) parent.content.appendChild(node);
            else parent.appendChild(node);
        };
        parsingHtmlDepth += 1;
        try {
            while (i < html.length) {
                const lt = html.indexOf('<', i);
                if (lt < 0) {
                    const slice = html.slice(i);
                    const txt = slice.indexOf('&') >= 0 ? decodeHtmlEntities(slice) : slice;
                    if (txt) appendNodeToCur(new MockTextNode(txt));
                    break;
                }
                if (lt > i) {
                    const slice = html.slice(i, lt);
                    const txt = slice.indexOf('&') >= 0 ? decodeHtmlEntities(slice) : slice;
                    if (txt) appendNodeToCur(new MockTextNode(txt));
                }
                if (html.startsWith('<!--', lt)) {
                    const endComment = html.indexOf('-->', lt + 4);
                    i = endComment >= 0 ? endComment + 3 : html.length;
                    continue;
                }
                // Scan tag end accounting for quoted attribute values containing '>'
                let gt = -1;
                let q = '';
                for (let j = lt + 1; j < html.length; j += 1) {
                    const ch = html[j];
                    if (q) {
                        if (ch === q) q = '';
                    } else if (ch === '"' || ch === "'") {
                        q = ch;
                    } else if (ch === '>') {
                        gt = j;
                        break;
                    }
                }
                if (gt < 0) {
                    const slice = html.slice(lt);
                    appendNodeToCur(new MockTextNode(slice.indexOf('&') >= 0 ? decodeHtmlEntities(slice) : slice));
                    break;
                }
                const tagBody = html.slice(lt + 1, gt);
                i = gt + 1;
                const closeMatch = tagBody.match(/^\/\s*([a-zA-Z0-9_-]+)/);
                if (closeMatch) {
                    const closeTag = closeMatch[1].toUpperCase();
                    for (let k = stack.length - 1; k >= 1; k -= 1) {
                        if (stack[k].tagName === closeTag) {
                            stack.length = k;
                            break;
                        }
                    }
                    continue;
                }
                const openMatch = tagBody.match(/^([a-zA-Z0-9_-]+)([\s\S]*)$/);
                if (!openMatch) continue;
                const tagNameLower = openMatch[1].toLowerCase();
                let restAttrs = openMatch[2] || '';
                let explicitSelfClose = false;
                if (/\/\s*$/.test(restAttrs)) {
                    explicitSelfClose = true;
                    restAttrs = restAttrs.replace(/\/\s*$/, '');
                }
                const el = new MockElement(tagNameLower);
                parseHtmlAttributesIntoElement(el, restAttrs);
                appendNodeToCur(el);

                if (RAW_TEXT_TAGS.has(tagNameLower) && !explicitSelfClose) {
                    const endRx = new RegExp(`<\\/\\s*${tagNameLower}\\s*>`, 'i');
                    const slice = html.slice(i);
                    const endM = endRx.exec(slice);
                    if (endM) {
                        const rawContent = slice.slice(0, endM.index);
                        if (rawContent) el.appendChild(new MockTextNode(rawContent));
                        i += endM.index + endM[0].length;
                    }
                    continue;
                }
                if (!explicitSelfClose && !VOID_HTML_TAGS.has(tagNameLower)) {
                    stack.push(el);
                }
            }
            return [...root.childNodes];
        } finally {
            parsingHtmlDepth -= 1;
        }
    }

    const listeners = new Map();
    let seq = 0;
    const elementListeners = new WeakMap();

    class MockElement {
        constructor(tagName = 'div') {
            this._rsNodeId = ++nodeSeq;
            this.tagName = String(tagName || 'div').toUpperCase();
            this.nodeName = this.tagName;
            this.nodeType = this.tagName === '#DOCUMENT-FRAGMENT' || this.tagName === '#FRAGMENT' ? 11 : 1;
            this._id = '';
            this._className = '';
            this._classSet = null;
            this._disabled = false;
            this._checked = false;
            this._styleMap = null;
            this._styleRaw = '';
            this._styleProxy = null;
            this._datasetProxy = null;
            this._classListObj = null;
            this.attributes = new AttrMap();
            this.childNodes = [];
            this._childrenCache = null;
            this.parentNode = null;
            this.parentElement = null;
            this._isConnectedFast = false;
            this._docOrder = 0;
            this._outerHTMLOverride = '';
            this._rect = { top: 16, left: 16, right: 240, bottom: 64, width: 224, height: 48 };
            this._hasExplicitRect = false;
            this._value = '';
            this._hasExplicitValue = false;
            this.scrollTop = 0;
            this.scrollLeft = 0;
            this.scrollHeight = 0;
            this.scrollWidth = 0;
            this.selectionStart = 0;
            this.selectionEnd = 0;
            this.selectionDirection = 'none';
            if (this.tagName === 'TEMPLATE') {
                this.content = new MockElement('#document-fragment');
            }
        }
        _hasClassFast(c) {
            const cls = this._className;
            if (!cls) return false;
            const key = String(c);
            if (cls === key) return true;
            if (!this._classSet) {
                this._classSet = new Set(cls.split(/\s+/).filter(Boolean));
            }
            if (this._classSet.has(key)) return true;
            if (this._rsAllowRisuPrefixMatch && key.startsWith('x-risu-')) {
                return this._classSet.has(key.slice(7));
            }
            return false;
        }
        get style() {
            if (this._styleProxy) return this._styleProxy;
            if (!this._styleMap) {
                this._styleMap = Object.create(null);
                if (this._styleRaw) this._parseRawStyleInto(this._styleRaw, this._styleMap);
            }
            const toCamelStyle = (p) => String(p).replace(/-([a-z])/g, (_, ch) => ch.toUpperCase());
            const toKebabStyle = (p) => String(p).replace(/[A-Z]/g, (m) => `-${m.toLowerCase()}`);
            const readStyleProp = (tgt, p) => {
                const k = String(p || '');
                if (!k) return '';
                if (Object.prototype.hasOwnProperty.call(tgt, k)) return tgt[k];
                if (!k.startsWith('--')) {
                    const c = toCamelStyle(k);
                    if (Object.prototype.hasOwnProperty.call(tgt, c)) return tgt[c];
                    const kb = toKebabStyle(k);
                    if (Object.prototype.hasOwnProperty.call(tgt, kb)) return tgt[kb];
                }
                return '';
            };
            const setStyleProp = (tgt, p, v) => {
                const k = String(p || '').trim();
                if (!k) return;
                const val = (v === null || v === undefined) ? '' : String(v);
                if (k.startsWith('--')) {
                    if (val === '') delete tgt[k];
                    else tgt[k] = val;
                } else {
                    const camel = toCamelStyle(k);
                    const kebab = toKebabStyle(k);
                    if (camel !== k) delete tgt[k];
                    if (kebab !== camel) delete tgt[kebab];
                    if (val === '') delete tgt[camel];
                    else tgt[camel] = val;
                }
                this._syncStyleAttr();
            };
            const removeStyleProp = (tgt, p) => {
                const k = String(p || '').trim();
                if (!k) return '';
                const prev = readStyleProp(tgt, k);
                delete tgt[k];
                if (!k.startsWith('--')) {
                    delete tgt[toCamelStyle(k)];
                    delete tgt[toKebabStyle(k)];
                }
                this._syncStyleAttr();
                return prev;
            };
            this._styleProxy = new Proxy(this._styleMap, {
                set: (tgt, prop, val) => {
                    const k = String(prop);
                    if (k === 'cssText') {
                        void this.setStyleAttribute(val);
                        return true;
                    }
                    setStyleProp(tgt, k, val);
                    return true;
                },
                get: (tgt, prop) => {
                    if (prop === 'cssText') return this._styleRaw;
                    if (prop === 'setProperty') return (p, v) => { setStyleProp(tgt, p, v); };
                    if (prop === 'getPropertyValue') return (p) => readStyleProp(tgt, p);
                    if (prop === 'removeProperty') return (p) => removeStyleProp(tgt, p);
                    if (prop === 'item') return (i) => Object.keys(tgt)[Number(i)] || '';
                    if (prop === 'length') return Object.keys(tgt).length;
                    return typeof prop === 'string' ? readStyleProp(tgt, prop) : '';
                },
            });
            return this._styleProxy;
        }
        get dataset() {
            if (this._datasetProxy) return this._datasetProxy;
            const datasetKeyToAttr = (k) => `data-${String(k).replace(/[A-Z]/g, (m) => `-${m.toLowerCase()}`)}`;
            const collectDatasetEntries = () => {
                const entries = [];
                for (const [ak, av] of this.attributes.entries()) {
                    if (String(ak).toLowerCase().startsWith('data-')) {
                        entries.push([attrNameToDatasetKey(String(ak).toLowerCase()), av]);
                    }
                }
                return entries;
            };
            this._datasetProxy = new Proxy(Object.create(null), {
                get: (_t, prop) => {
                    if (typeof prop !== 'string') return undefined;
                    const ak = datasetKeyToAttr(prop);
                    return this.attributes.has(ak) ? this.attributes.get(ak) : undefined;
                },
                set: (_t, prop, val) => {
                    if (typeof prop !== 'string') return false;
                    this.setAttribute(datasetKeyToAttr(prop), String(val ?? ''));
                    return true;
                },
                deleteProperty: (_t, prop) => {
                    if (typeof prop !== 'string') return false;
                    this.removeAttribute(datasetKeyToAttr(prop));
                    return true;
                },
                has: (_t, prop) => typeof prop === 'string' && this.attributes.has(datasetKeyToAttr(prop)),
                ownKeys: () => collectDatasetEntries().map(([dk]) => dk),
                getOwnPropertyDescriptor: (_t, prop) => {
                    if (typeof prop !== 'string') return undefined;
                    const ak = datasetKeyToAttr(prop);
                    if (!this.attributes.has(ak)) return undefined;
                    return { enumerable: true, configurable: true, writable: true, value: this.attributes.get(ak) };
                },
            });
            return this._datasetProxy;
        }
        get classList() {
            if (this._classListObj) return this._classListObj;
            const self = this;
            this._classListObj = {
                get length() {
                    return String(self._className || '').split(/\s+/).filter(Boolean).length;
                },
                get value() { return self._className || ''; },
                set value(v) { self.className = v; },
                item: (i) => {
                    const list = String(self._className || '').split(/\s+/).filter(Boolean);
                    const idx = Number(i);
                    return Number.isInteger(idx) && idx >= 0 && idx < list.length ? list[idx] : null;
                },
                add: (...cls) => {
                    const set = new Set(String(self._className || '').split(/\s+/).filter(Boolean));
                    let changed = false;
                    for (const c of cls) {
                        if (c && !set.has(String(c))) {
                            set.add(String(c));
                            changed = true;
                        }
                    }
                    if (changed) {
                        self.className = Array.from(set).join(' ');
                    }
                },
                remove: (...cls) => {
                    const set = new Set(String(self._className || '').split(/\s+/).filter(Boolean));
                    let changed = false;
                    for (const c of cls) {
                        if (set.delete(String(c))) changed = true;
                    }
                    if (changed) {
                        self.className = Array.from(set).join(' ');
                    }
                },
                contains: (c) => self._hasClassFast(c),
                toggle: (c, force) => {
                    const has = self._hasClassFast(c);
                    const next = force === undefined ? !has : Boolean(force);
                    if (next) self.classList.add(c);
                    else self.classList.remove(c);
                    return next;
                },
                replace: (oldCls, newCls) => {
                    const oldKey = String(oldCls || '');
                    const newKey = String(newCls || '');
                    const list = String(self._className || '').split(/\s+/).filter(Boolean);
                    const idx = list.indexOf(oldKey);
                    if (idx < 0) return false;
                    if (newKey) list[idx] = newKey;
                    else list.splice(idx, 1);
                    self.className = Array.from(new Set(list)).join(' ');
                    return true;
                },
                forEach: (fn, thisArg) => {
                    const list = String(self._className || '').split(/\s+/).filter(Boolean);
                    list.forEach((v, i) => fn.call(thisArg, v, i, self.classList));
                },
                [Symbol.iterator]: () => String(self._className || '').split(/\s+/).filter(Boolean)[Symbol.iterator](),
            };
            return this._classListObj;
        }
        get id() { return this._id; }
        set id(v) {
            const s = String(v ?? '');
            const prev = this._id;
            this._id = s;
            updateIdIndex(this, prev, s);
            setDirectAttr(this, 'id', s ? s : null);
            if (prev !== s) bumpDomMutation();
        }
        get className() { return this._className; }
        set className(v) {
            const s = String(v ?? '');
            const prev = this._className;
            this._className = s;
            this._classSet = null;
            updateClassIndex(this, prev, s);
            setDirectAttr(this, 'class', s ? s : null);
            if (prev !== s) {
                bumpDomMutation();
                scheduleSurfaceMutationNotify(this);
            }
        }
        get disabled() { return this._disabled; }
        set disabled(v) {
            const next = Boolean(v);
            const prev = this._disabled;
            this._disabled = next;
            setDirectAttr(this, 'disabled', next ? '' : null);
            if (prev !== next) {
                bumpDomMutation();
                scheduleSurfaceMutationNotify(this);
            }
        }
        get checked() { return this._checked; }
        set checked(v) {
            const next = Boolean(v);
            const prev = this._checked;
            this._checked = next;
            if (prev !== next) bumpDomMutation();
        }
        get ownerDocument() { return syncDoc; }
        get localName() { return this.tagName.toLowerCase(); }
        get namespaceURI() {
            const SVG_SET = new Set(['SVG', 'PATH', 'CIRCLE', 'RECT', 'LINE', 'POLYGON', 'POLYLINE', 'ELLIPSE', 'G', 'DEFS', 'USE', 'SYMBOL', 'TEXT', 'TSPAN', 'LINEARGRADIENT', 'RADIALGRADIENT', 'STOP', 'CLIPPATH', 'MASK']);
            return SVG_SET.has(this.tagName) ? 'http://www.w3.org/2000/svg' : 'http://www.w3.org/1999/xhtml';
        }
        get isConnected() {
            return Boolean(this._isConnectedFast);
        }
        get value() {
            if (this.tagName === 'SELECT') {
                if (this._hasExplicitValue) return this._value;
                const opts = collectMatchingElements(this, 'option');
                const sel = opts.find((o) => o.checked || o.hasAttribute('selected')) || opts[0];
                if (!sel) return '';
                return sel.attributes.has('value') ? sel.attributes.get('value') : String(sel.textContent || '');
            }
            if (this.tagName === 'TEXTAREA') {
                return this._hasExplicitValue ? this._value : this.textContent;
            }
            if (this.tagName === 'OPTION') {
                return this._hasExplicitValue
                    ? this._value
                    : (this.attributes.has('value') ? this.attributes.get('value') : this.textContent);
            }
            return this._value;
        }
        set value(v) {
            const s = String(v ?? '');
            const prev = this._value;
            this._value = s;
            this._hasExplicitValue = true;
            if (prev !== s) bumpDomMutation();
            // Browsers only allow clearing a file input's value, which also clears its selection.
            if (s === '' && this.tagName === 'INPUT' && Array.isArray(this._files)) this._files = [];
            if (this.tagName === 'TEXTAREA') {
                this._clearChildNodes();
                if (s !== '') this.appendChild(new MockTextNode(s));
            } else if (this.tagName === 'SELECT') {
                const opts = collectMatchingElements(this, 'option');
                for (const opt of opts) {
                    const ov = opt.attributes.has('value') ? opt.attributes.get('value') : String(opt.textContent || '');
                    const match = ov === s;
                    opt.checked = match;
                    setDirectAttr(opt, 'selected', match ? '' : null);
                }
            }
        }
        get options() {
            if (this.tagName === 'SELECT' || this.tagName === 'OPTGROUP' || this.tagName === 'DATALIST') {
                return makeCollectionArray(collectMatchingElements(this, 'option'));
            }
            return undefined;
        }
        get selectedOptions() {
            if (this.tagName === 'SELECT') {
                return makeCollectionArray(this.options.filter((o) => o.selected));
            }
            return undefined;
        }
        get selectedIndex() {
            if (this.tagName !== 'SELECT') return -1;
            const opts = this.options;
            const i = opts.findIndex((o) => o.selected);
            if (i >= 0) return i;
            return opts.length > 0 ? 0 : -1;
        }
        set selectedIndex(idx) {
            if (this.tagName !== 'SELECT') return;
            const i = Number(idx);
            const opts = this.options;
            if (!Number.isInteger(i) || i < 0 || i >= opts.length) {
                this._hasExplicitValue = true;
                this._value = '';
                for (const o of opts) {
                    o.checked = false;
                    setDirectAttr(o, 'selected', null);
                }
                return;
            }
            this.value = opts[i].value;
        }
        get length() {
            if (this.tagName === 'SELECT') return this.options.length;
            return undefined;
        }
        add(opt, before) {
            if (this.tagName !== 'SELECT' || !opt) return;
            const ref = typeof before === 'number' ? (this.options[before] || null) : (before || null);
            this.insertBefore(opt, ref);
        }
        get selected() {
            if (this.tagName === 'OPTION') {
                const sel = this.parentElement ? this.parentElement.closest('select') : null;
                if (sel && sel._hasExplicitValue) return this.value === sel._value;
                return Boolean(this.checked || this.hasAttribute('selected'));
            }
            return false;
        }
        set selected(v) {
            const next = Boolean(v);
            this.checked = next;
            setDirectAttr(this, 'selected', next ? '' : null);
            if (this.tagName === 'OPTION') {
                const sel = this.parentElement ? this.parentElement.closest('select') : null;
                if (sel && next) {
                    sel._value = this.value;
                    sel._hasExplicitValue = true;
                    for (const o of sel.options) {
                        if (o !== this) {
                            o.checked = false;
                            setDirectAttr(o, 'selected', null);
                        }
                    }
                }
            }
        }
        get defaultSelected() { return this.hasAttribute('selected'); }
        set defaultSelected(v) { if (v) this.setAttribute('selected', ''); else this.removeAttribute('selected'); }
        get text() { return this.textContent; }
        set text(v) { this.textContent = v; }
        get label() { return this.getAttribute('label') ?? this.textContent; }
        set label(v) { this.setAttribute('label', v); }
        get form() { return this.parentElement ? this.parentElement.closest('form') : null; }
        get elements() {
            if (this.tagName === 'FORM' || this.tagName === 'FIELDSET') {
                return makeCollectionArray(collectMatchingElements(this, 'input, select, textarea, button, fieldset, output'));
            }
            return undefined;
        }
        get files() { return this.tagName === 'INPUT' ? makeCollectionArray(Array.isArray(this._files) ? [...this._files] : []) : undefined; }
        set files(v) {
            if (this.tagName !== 'INPUT') return;
            this._files = v ? Array.from(v) : [];
            bumpDomMutation();
        }
        get download() { return this.getAttribute('download') ?? ''; }
        set download(v) { this.setAttribute('download', v); }
        get accept() { return this.getAttribute('accept') ?? ''; }
        set accept(v) { this.setAttribute('accept', v); }
        showPicker() {
            if (this.tagName === 'INPUT' && String(this.getAttribute('type') || '').toLowerCase() === 'file') {
                requestFilePick(this);
            }
        }
        get labels() { return makeCollectionArray([]); }
        get defaultValue() { return this.tagName === 'TEXTAREA' ? this.textContent : (this.getAttribute('value') ?? ''); }
        set defaultValue(v) { if (this.tagName === 'TEXTAREA') this.textContent = v; else this.setAttribute('value', v); }
        get defaultChecked() { return this.hasAttribute('checked'); }
        set defaultChecked(v) { if (v) this.setAttribute('checked', ''); else this.removeAttribute('checked'); }
        setSelectionRange(start, end, dir = 'none') {
            this.selectionStart = Number(start) || 0;
            this.selectionEnd = Number(end) || 0;
            this.selectionDirection = String(dir || 'none');
        }
        checkValidity() { return true; }
        reportValidity() { return true; }
        setCustomValidity() {}
        reset() {}
        submit() {}
        requestSubmit() {}
        get open() { return this.hasAttribute('open'); }
        set open(v) {
            if (v) this.setAttribute('open', '');
            else this.removeAttribute('open');
        }
        get firstChild() { return this.childNodes.length ? this.childNodes[0] : null; }
        get lastChild() { return this.childNodes.length ? this.childNodes[this.childNodes.length - 1] : null; }
        get nextSibling() {
            if (!this.parentNode || !Array.isArray(this.parentNode.childNodes)) return null;
            const idx = this.parentNode.childNodes.indexOf(this);
            return idx >= 0 && idx + 1 < this.parentNode.childNodes.length ? this.parentNode.childNodes[idx + 1] : null;
        }
        get previousSibling() {
            if (!this.parentNode || !Array.isArray(this.parentNode.childNodes)) return null;
            const idx = this.parentNode.childNodes.indexOf(this);
            return idx > 0 ? this.parentNode.childNodes[idx - 1] : null;
        }
        get nextElementSibling() {
            let cur = this.nextSibling;
            while (cur && cur.nodeType !== 1) cur = cur.nextSibling;
            return cur || null;
        }
        get previousElementSibling() {
            let cur = this.previousSibling;
            while (cur && cur.nodeType !== 1) cur = cur.previousSibling;
            return cur || null;
        }
        scrollIntoView() {}
        scrollTo() {}
        scrollBy() {}
        scroll() {}
        setPointerCapture() {}
        releasePointerCapture() {}
        hasPointerCapture() { return false; }
        select() {
            const len = String(this.value || '').length;
            this.selectionStart = 0;
            this.selectionEnd = len;
        }
        show() { this.open = true; }
        showModal() { this.open = true; }
        close(returnValue) {
            this.open = false;
            if (returnValue !== undefined) this.returnValue = String(returnValue);
        }
        animate() {
            return {
                finished: Promise.resolve(),
                ready: Promise.resolve(),
                playState: 'finished',
                onfinish: null,
                oncancel: null,
                cancel() {},
                finish() {},
                play() {},
                pause() {},
                reverse() {},
                addEventListener() {},
                removeEventListener() {},
            };
        }
        getAnimations() { return []; }
        get sheet() {
            if (this.tagName !== 'STYLE') return null;
            if (this._styleSheet) return this._styleSheet;
            const owner = this;
            const cssRules = [];
            this._styleSheet = {
                cssRules,
                get rules() { return cssRules; },
                ownerNode: owner,
                disabled: false,
                insertRule(rule, index = cssRules.length) {
                    const idx = Math.max(0, Math.min(Number(index) || 0, cssRules.length));
                    const cssText = String(rule || '');
                    cssRules.splice(idx, 0, { cssText, style: {} });
                    owner.textContent = cssRules.map((r) => r.cssText).join('\n');
                    return idx;
                },
                deleteRule(index) {
                    const idx = Number(index);
                    if (Number.isInteger(idx) && idx >= 0 && idx < cssRules.length) {
                        cssRules.splice(idx, 1);
                        owner.textContent = cssRules.map((r) => r.cssText).join('\n');
                    }
                },
                replaceSync(text) {
                    cssRules.length = 0;
                    const s = String(text ?? '');
                    if (s) cssRules.push({ cssText: s, style: {} });
                    owner.textContent = s;
                },
                replace(text) {
                    this.replaceSync(text);
                    return Promise.resolve(this);
                },
            };
            return this._styleSheet;
        }
        getContext() {
            if (this.tagName !== 'CANVAS') return null;
            if (this._canvasCtx) return this._canvasCtx;
            const gradStub = { addColorStop() {} };
            this._canvasCtx = {
                canvas: this,
                fillStyle: '#000',
                strokeStyle: '#000',
                lineWidth: 1,
                font: '10px sans-serif',
                textAlign: 'start',
                textBaseline: 'alphabetic',
                globalAlpha: 1,
                globalCompositeOperation: 'source-over',
                save() {},
                restore() {},
                scale() {},
                rotate() {},
                translate() {},
                transform() {},
                setTransform() {},
                resetTransform() {},
                clearRect() {},
                fillRect() {},
                strokeRect() {},
                beginPath() {},
                closePath() {},
                moveTo() {},
                lineTo() {},
                bezierCurveTo() {},
                quadraticCurveTo() {},
                arc() {},
                arcTo() {},
                ellipse() {},
                rect() {},
                roundRect() {},
                fill() {},
                stroke() {},
                clip() {},
                fillText() {},
                strokeText() {},
                drawImage() {},
                measureText: (txt) => ({ width: String(txt ?? '').length * 8 }),
                createImageData: (w = 1, h = 1) => ({
                    data: new Uint8ClampedArray(Math.max(0, (w | 0) * (h | 0) * 4)),
                    width: w | 0,
                    height: h | 0,
                }),
                getImageData: (_x = 0, _y = 0, w = 1, h = 1) => ({
                    data: new Uint8ClampedArray(Math.max(0, (w | 0) * (h | 0) * 4)),
                    width: w | 0,
                    height: h | 0,
                }),
                putImageData() {},
                createLinearGradient: () => gradStub,
                createRadialGradient: () => gradStub,
                createPattern: () => ({}),
                setLineDash() {},
                getLineDash: () => [],
            };
            return this._canvasCtx;
        }
        toDataURL() { return 'data:image/png;base64,'; }
        toBlob(cb) { if (typeof cb === 'function') setTimeout(() => cb(new Blob([], { type: 'image/png' })), 0); }
        hasAttributes() { return this.attributes.size > 0; }
        getAttributeNode(k) {
            if (!this.hasAttribute(k)) return null;
            const owner = this;
            const name = String(k);
            return {
                name,
                get value() { return owner.getAttribute(name) ?? ''; },
                set value(v) { owner.setAttribute(name, v); },
            };
        }
        attachShadow() { return this; }
        play() { return Promise.resolve(); }
        pause() {}
        getRootNode(opts) { return computeRootNode(this, opts); }
        compareDocumentPosition(other) { return computeCompareDocumentPosition(this, other); }
        get children() {
            if (!this._childrenCache) {
                this._childrenCache = this.childNodes.filter((c) => c && c.nodeType === 1);
            }
            return this._childrenCache;
        }
        get childElementCount() { return this.children.length; }
        get firstElementChild() {
            const kids = this.children;
            return kids.length ? kids[0] : null;
        }
        get lastElementChild() {
            const kids = this.children;
            return kids.length ? kids[kids.length - 1] : null;
        }
        get offsetWidth() { return this.getBoundingClientRect().width || 0; }
        get offsetHeight() { return this.getBoundingClientRect().height || 0; }
        get offsetTop() { return this.getBoundingClientRect().top || 0; }
        get offsetLeft() { return this.getBoundingClientRect().left || 0; }
        get offsetParent() { return this.parentElement === documentElement ? null : this.parentElement; }
        getClientRects() { return [this.getBoundingClientRect()]; }
        _parseRawStyleInto(raw, map) {
            for (const k of Object.keys(map)) delete map[k];
            if (!raw) return;
            for (const decl of String(raw).split(';')) {
                const idx = decl.indexOf(':');
                if (idx <= 0) continue;
                const k = decl.slice(0, idx).trim();
                const v = decl.slice(idx + 1).trim();
                if (!k) continue;
                const key = k.startsWith('--') ? k : k.replace(/-([a-z])/g, (_, ch) => ch.toUpperCase());
                map[key] = v;
            }
        }
        _syncStyleAttr() {
            if (!this._styleMap) return;
            const parts = [];
            for (const [k, v] of Object.entries(this._styleMap)) {
                const cssProp = k.startsWith('--') ? k : k.replace(/[A-Z]/g, (m) => `-${m.toLowerCase()}`);
                parts.push(`${cssProp}:${v}`);
            }
            const next = parts.join('; ');
            const prevStyle = this._styleRaw;
            this._styleRaw = next;
            setDirectAttr(this, 'style', next ? next : null);
            if (prevStyle !== next) {
                bumpDomMutation();
                scheduleSurfaceMutationNotify(this);
            }
        }
        _clearChildNodes() {
            const target = (this.tagName === 'TEMPLATE' && this.content) ? this.content : this;
            const hadChildren = target.childNodes.length > 0;
            const shouldUnindex = this._isConnectedFast && this.tagName !== 'TEMPLATE';
            for (const ch of target.childNodes) {
                if (ch && typeof ch === 'object') {
                    if (shouldUnindex) unindexSubtree(ch);
                    ch.parentNode = null;
                    ch.parentElement = null;
                }
            }
            target.childNodes.length = 0;
            target._childrenCache = null;
            if (this.tagName === 'SELECT') {
                this._hasExplicitValue = false;
                this._value = '';
            }
            if (hadChildren) notifyChildListMutation(this);
        }
        _replaceChildWithMany(oldCh, rawNodes) {
            const rawOld = unwrapEl(oldCh);
            const origIdx = this.childNodes.indexOf(rawOld);
            if (origIdx < 0) return;
            const isLiveTarget = this._isConnectedFast && this.tagName !== 'TEMPLATE';
            const placeholder = { __rsPlaceholder: true };
            this.childNodes[origIdx] = placeholder;
            if (isLiveTarget) unindexSubtree(rawOld);
            rawOld.parentNode = null;
            rawOld.parentElement = null;
            const list = [];
            for (const rawItem of rawNodes) {
                if (rawItem === null || rawItem === undefined) continue;
                const unwrapped = unwrapEl(rawItem);
                const node = typeof unwrapped === 'string' ? new MockTextNode(unwrapped) : unwrapped;
                if (node && typeof node === 'object') {
                    if (node.nodeType === 11 && Array.isArray(node.childNodes)) {
                        for (const sub of [...node.childNodes]) {
                            sub.parentNode = this;
                            sub.parentElement = this.nodeType === 1 ? this : null;
                            list.push(sub);
                        }
                        node.childNodes.length = 0;
                        node._childrenCache = null;
                    } else {
                        if (node.parentNode === this) {
                            const curIdx = this.childNodes.indexOf(node);
                            if (curIdx >= 0) this.childNodes.splice(curIdx, 1);
                        } else if (node.parentNode && typeof node.parentNode.removeChild === 'function') {
                            node.parentNode.removeChild(node);
                        }
                        node.parentNode = this;
                        node.parentElement = this.nodeType === 1 ? this : null;
                        list.push(node);
                    }
                }
            }
            const phIdx = this.childNodes.indexOf(placeholder);
            if (phIdx >= 0) this.childNodes.splice(phIdx, 1, ...list);
            if (isLiveTarget) {
                for (let i = 0; i < list.length; i += 1) {
                    const ins = list[i];
                    if (ins && !ins._isConnectedFast) indexSubtree(ins);
                }
            }
            this._childrenCache = null;
            notifyChildListMutation(this);
        }
        get innerHTML() {
            const list = (this.tagName === 'TEMPLATE' && this.content) ? this.content.childNodes : this.childNodes;
            const rawTag = this.tagName.toLowerCase();
            const isRaw = RAW_TEXT_TAGS.has(rawTag);
            return list.map((c) => {
                if (!c) return '';
                if (c.nodeType === 1) return c.outerHTML;
                if (c.nodeType === 3) return isRaw ? String(c.textContent || '') : escapeHtmlText(c.textContent || '');
                return '';
            }).join('');
        }
        set innerHTML(v) {
            this._outerHTMLOverride = '';
            this._clearChildNodes();
            const parsed = parseHtmlFragmentToNodes(v);
            const target = (this.tagName === 'TEMPLATE' && this.content) ? this.content : this;
            for (const n of parsed) target.appendChild(n);
            if (typeof onToastText === 'function' && (this.hasAttribute('data-am-toast-region') || this.hasAttribute('data-plugin-chat-panel'))) {
                const msgEl = this.querySelector('.x-risu-am-runtime-toast__message') || this.querySelector('.mscs-preview');
                const detEl = this.querySelector('.x-risu-am-runtime-toast__detail');
                const msg = msgEl ? String(msgEl.textContent || '').trim() : '';
                const det = detEl ? String(detEl.textContent || '').trim() : '';
                const combined = det ? `${msg} · ${det}` : msg;
                if (combined) {
                    try { onToastText(combined); } catch (_) {}
                }
            }
        }
        get outerHTML() {
            if (this._outerHTMLOverride) return this._outerHTMLOverride;
            const rawTag = String(this.tagName || 'div').toLowerCase();
            const tag = SAFE_HTML_TAG_RE.test(rawTag) ? rawTag : 'div';
            if (tag === 'script' || tag === 'iframe' || tag === 'object' || tag === 'embed') return '';
            const attrPairs = [];
            if (this._id && !this.attributes.has('id')) attrPairs.push(`id="${escapeHtmlAttr(this._id)}"`);
            if (this._className && !this.attributes.has('class')) attrPairs.push(`class="${escapeHtmlAttr(this._className)}"`);
            for (const [k, v] of this.attributes.entries()) {
                const attrName = String(k || '').trim();
                const lower = attrName.toLowerCase();
                if (!attrName || !SAFE_HTML_ATTR_RE.test(attrName) || lower.startsWith('on') || lower === 'srcdoc' || lower === 'formaction') continue;
                if ((lower === 'href' || lower === 'src' || lower === 'xlink:href' || lower === 'action') && UNSAFE_HTML_URL_RE.test(String(v || '').replace(/[\u0000-\u0020]+/g, ''))) continue;
                const escaped = escapeHtmlAttr(v);
                attrPairs.push(v === '' ? `${attrName}=""` : `${attrName}="${escaped}"`);
            }
            const open = attrPairs.length ? `<${tag} ${attrPairs.join(' ')}>` : `<${tag}>`;
            if (VOID_HTML_TAGS.has(tag)) return open;
            const bodyHtml = this.innerHTML;
            return `${open}${bodyHtml}</${tag}>`;
        }
        set outerHTML(v) {
            const raw = String(v ?? '');
            this._outerHTMLOverride = '';
            if (this.parentNode && typeof this.parentNode._replaceChildWithMany === 'function') {
                const nodes = parseHtmlFragmentToNodes(raw);
                this.parentNode._replaceChildWithMany(this, nodes);
            } else {
                this._outerHTMLOverride = raw;
                bumpDomMutation();
            }
        }
        get textContent() {
            const list = (this.tagName === 'TEMPLATE' && this.content) ? this.content.childNodes : this.childNodes;
            return list.map((c) => (c && typeof c.textContent === 'string' ? c.textContent : '')).join('');
        }
        set textContent(v) {
            this._outerHTMLOverride = '';
            this._clearChildNodes();
            const s = String(v ?? '');
            if (s !== '') {
                const target = (this.tagName === 'TEMPLATE' && this.content) ? this.content : this;
                target.appendChild(new MockTextNode(s));
            }
        }
        get innerText() { return this.textContent; }
        set innerText(v) { this.textContent = v; }
        async setInnerText(v) { this.textContent = v; }
        get hidden() { return this.hasAttribute('hidden'); }
        set hidden(v) { if (v) this.setAttribute('hidden', ''); else this.removeAttribute('hidden'); }
        get type() { return this.getAttribute('type') ?? ''; }
        set type(v) { this.setAttribute('type', v); }
        get name() { return this.getAttribute('name') ?? ''; }
        set name(v) { this.setAttribute('name', v); }
        get placeholder() { return this.getAttribute('placeholder') ?? ''; }
        set placeholder(v) { this.setAttribute('placeholder', v); }
        get title() { return this.getAttribute('title') ?? ''; }
        set title(v) { this.setAttribute('title', v); }
        get href() { return this.getAttribute('href') ?? ''; }
        set href(v) { this.setAttribute('href', v); }
        get src() { return this.getAttribute('src') ?? ''; }
        set src(v) { this.setAttribute('src', v); }
        get role() { return this.getAttribute('role') ?? ''; }
        set role(v) { this.setAttribute('role', v); }
        get readOnly() { return this.hasAttribute('readonly'); }
        set readOnly(v) { if (v) this.setAttribute('readonly', ''); else this.removeAttribute('readonly'); }
        get required() { return this.hasAttribute('required'); }
        set required(v) { if (v) this.setAttribute('required', ''); else this.removeAttribute('required'); }
        get multiple() { return this.hasAttribute('multiple'); }
        set multiple(v) { if (v) this.setAttribute('multiple', ''); else this.removeAttribute('multiple'); }
        get rows() {
            if (this.tagName === 'TABLE' || this.tagName === 'THEAD' || this.tagName === 'TBODY' || this.tagName === 'TFOOT') {
                return makeCollectionArray(collectMatchingElements(this, 'tr'));
            }
            const n = Number(this.getAttribute('rows'));
            return Number.isFinite(n) && n > 0 ? n : 2;
        }
        set rows(v) { this.setAttribute('rows', String(v ?? '')); }
        get tBodies() { return this.tagName === 'TABLE' ? makeCollectionArray(collectMatchingElements(this, 'tbody')) : undefined; }
        get cells() { return this.tagName === 'TR' ? makeCollectionArray(collectMatchingElements(this, 'td, th')) : undefined; }
        get cols() { const n = Number(this.getAttribute('cols')); return Number.isFinite(n) && n > 0 ? n : 20; }
        set cols(v) { this.setAttribute('cols', String(v ?? '')); }
        get min() { return this.getAttribute('min') ?? ''; }
        set min(v) { this.setAttribute('min', v); }
        get max() { return this.getAttribute('max') ?? ''; }
        set max(v) { this.setAttribute('max', v); }
        get step() { return this.getAttribute('step') ?? ''; }
        set step(v) { this.setAttribute('step', v); }
        get tabIndex() { const n = Number(this.getAttribute('tabindex')); return Number.isFinite(n) ? n : 0; }
        set tabIndex(v) { this.setAttribute('tabindex', String(v ?? '')); }
        async setInnerHTML(v) { this.innerHTML = v; }
        async getInnerHTML() { return this.innerHTML; }
        async getOuterHTML() { return this.outerHTML; }
        async setOuterHTML(v) { this.outerHTML = v; }
        async setTextContent(v) { this.textContent = v; }
        async getTextContent() { return this.textContent; }
        async setStyle(prop, val) { this.style[String(prop || '')] = String(val ?? ''); }
        async getStyle(prop) { return this.style[String(prop || '')] || ''; }
        async getStyleAttribute() { return this.attributes.has('style') ? this.attributes.get('style') : this._styleRaw; }
        async setStyleAttribute(val) {
            const raw = String(val ?? '');
            const prevRaw = this._styleRaw;
            this._styleRaw = raw;
            if (this._styleMap) {
                this._parseRawStyleInto(raw, this._styleMap);
            }
            setDirectAttr(this, 'style', raw ? raw : null);
            if (prevRaw !== raw) {
                bumpDomMutation();
                scheduleSurfaceMutationNotify(this);
            }
        }
        async setClassName(v) { this.className = v; }
        async getClassName() { return this.className; }
        async addClass(...cls) { this.classList.add(...cls); }
        async removeClass(...cls) { this.classList.remove(...cls); }
        async hasClass(c) { return this.classList.contains(c); }
        async getChildren() { return this.children; }
        async getParent() { return this.parentElement; }
        async clientHeight() { return (await this.getBoundingClientRect()).height || 0; }
        async clientWidth() { return (await this.getBoundingClientRect()).width || 0; }
        async clientTop() { return (await this.getBoundingClientRect()).top || 0; }
        async clientLeft() { return (await this.getBoundingClientRect()).left || 0; }
        _normalizeAttrKey(k) {
            const raw = String(k);
            return this.namespaceURI === 'http://www.w3.org/2000/svg' ? raw : raw.toLowerCase();
        }
        setAttributeNS(_ns, k, v) { this.setAttribute(k, v); }
        getAttributeNS(_ns, k) { return this.getAttribute(k); }
        removeAttributeNS(_ns, k) { this.removeAttribute(k); }
        hasAttribute(k) {
            const raw = String(k);
            if (this.attributes.has(raw)) return true;
            return this.namespaceURI !== 'http://www.w3.org/2000/svg' && this.attributes.has(raw.toLowerCase());
        }
        getAttributeNames() { return Array.from(this.attributes.keys()); }
        toggleAttribute(k, force) {
            const key = this._normalizeAttrKey(k);
            const has = this.hasAttribute(key);
            const next = force === undefined ? !has : Boolean(force);
            if (next) this.setAttribute(key, '');
            else this.removeAttribute(key);
            return next;
        }
        matches(sel) { return matchesSelector(this, sel); }
        setAttribute(k, v) {
            const key = this._normalizeAttrKey(k);
            const low = key.toLowerCase();
            const val = String(v ?? '');
            const had = this.attributes.has(key);
            const prev = had ? this.attributes.get(key) : null;
            this.attributes.set(key, val);
            if (!had || prev !== val) {
                syncAttrBucket(this, key, had ? prev : null, val);
            }
            if (low === 'id') {
                const prevId = this._id;
                this._id = val;
                updateIdIndex(this, prevId, val);
            }
            if (low === 'class') {
                const prevCls = this._className;
                this._className = val;
                this._classSet = null;
                updateClassIndex(this, prevCls, val);
            }
            if (low === 'disabled') this._disabled = val !== 'false';
            if (low === 'checked') this._checked = val !== 'false';
            if (low === 'value') this.value = val;
            if (low === 'style') void this.setStyleAttribute(val);
            if (!had || prev !== val) {
                bumpDomMutation();
                if (low.startsWith('x-') || low.startsWith('data-') || low === 'class' || low === 'src' || low === 'style' || low === 'hidden' || low === 'disabled' || low === 'aria-disabled' || low === 'aria-label') {
                    scheduleSurfaceMutationNotify(this);
                }
            }
        }
        getAttribute(k) {
            const raw = String(k);
            if (this.attributes.has(raw)) return this.attributes.get(raw);
            if (this.namespaceURI !== 'http://www.w3.org/2000/svg') {
                const low = raw.toLowerCase();
                if (this.attributes.has(low)) return this.attributes.get(low);
            }
            return null;
        }
        removeAttribute(k) {
            const key = this._normalizeAttrKey(k);
            const low = key.toLowerCase();
            const prevPrimary = this.attributes.has(key) ? this.attributes.get(key) : null;
            const prevLow = low !== key && this.attributes.has(low) ? this.attributes.get(low) : null;
            const had = prevPrimary !== null || prevLow !== null;
            this.attributes.delete(key);
            if (low !== key) this.attributes.delete(low);
            if (prevPrimary !== null) syncAttrBucket(this, key, prevPrimary, null);
            if (prevLow !== null && prevLow !== prevPrimary) syncAttrBucket(this, low, prevLow, null);
            if (low === 'id') {
                const prevId = this._id;
                this._id = '';
                updateIdIndex(this, prevId, '');
            }
            if (low === 'class') {
                const prevCls = this._className;
                this._className = '';
                this._classSet = null;
                updateClassIndex(this, prevCls, '');
            }
            if (low === 'disabled') this._disabled = false;
            if (low === 'checked') this._checked = false;
            if (low === 'style') void this.setStyleAttribute('');
            if (had) {
                bumpDomMutation();
                if (low.startsWith('x-') || low.startsWith('data-') || low === 'class' || low === 'src' || low === 'style' || low === 'hidden' || low === 'disabled' || low === 'aria-disabled' || low === 'aria-label') {
                    scheduleSurfaceMutationNotify(this);
                }
            }
        }
        appendChild(chRaw) {
            const ch = unwrapEl(chRaw);
            if (ch && typeof ch === 'object') {
                if (ch.nodeType === 11 && Array.isArray(ch.childNodes)) {
                    for (const sub of [...ch.childNodes]) this.appendChild(sub);
                    return chRaw;
                }
                if (ch.parentNode === this) {
                    const curIdx = this.childNodes.indexOf(ch);
                    if (curIdx >= 0) this.childNodes.splice(curIdx, 1);
                } else if (ch.parentNode && typeof ch.parentNode.removeChild === 'function') {
                    ch.parentNode.removeChild(ch);
                }
                ch.parentNode = this;
                ch.parentElement = this.nodeType === 1 ? this : null;
                this.childNodes.push(ch);
                if (this._isConnectedFast && this.tagName !== 'TEMPLATE' && !ch._isConnectedFast) {
                    indexSubtree(ch);
                }
                this._childrenCache = null;
                notifyChildListMutation(this);
            }
            return chRaw;
        }
        append(...items) {
            for (const ch of items) {
                if (ch === null || ch === undefined) continue;
                const unwrapped = unwrapEl(ch);
                this.appendChild(typeof unwrapped === 'string' ? new MockTextNode(unwrapped) : unwrapped);
            }
        }
        prepend(...items) {
            let added = false;
            const isLiveTarget = this._isConnectedFast && this.tagName !== 'TEMPLATE';
            for (let i = items.length - 1; i >= 0; i -= 1) {
                const raw = unwrapEl(items[i]);
                if (raw === null || raw === undefined) continue;
                const ch = typeof raw === 'string' ? new MockTextNode(raw) : raw;
                if (ch && typeof ch === 'object') {
                    if (ch.nodeType === 11 && Array.isArray(ch.childNodes)) {
                        for (let j = ch.childNodes.length - 1; j >= 0; j -= 1) {
                            const sub = ch.childNodes[j];
                            if (sub.parentNode === this) {
                                const curIdx = this.childNodes.indexOf(sub);
                                if (curIdx >= 0) this.childNodes.splice(curIdx, 1);
                            }
                            sub.parentNode = this;
                            sub.parentElement = this.nodeType === 1 ? this : null;
                            this.childNodes.unshift(sub);
                            if (isLiveTarget && !sub._isConnectedFast) indexSubtree(sub);
                            added = true;
                        }
                        ch.childNodes.length = 0;
                        ch._childrenCache = null;
                        continue;
                    }
                    if (ch.parentNode === this) {
                        const curIdx = this.childNodes.indexOf(ch);
                        if (curIdx >= 0) this.childNodes.splice(curIdx, 1);
                    } else if (ch.parentNode && typeof ch.parentNode.removeChild === 'function') {
                        ch.parentNode.removeChild(ch);
                    }
                    ch.parentNode = this;
                    ch.parentElement = this.nodeType === 1 ? this : null;
                    this.childNodes.unshift(ch);
                    if (isLiveTarget && !ch._isConnectedFast) indexSubtree(ch);
                    added = true;
                }
            }
            if (added) {
                this._childrenCache = null;
                notifyChildListMutation(this);
            }
        }
        removeChild(chRaw) {
            const ch = unwrapEl(chRaw);
            const idx = this.childNodes.indexOf(ch);
            if (idx >= 0) {
                if (this._isConnectedFast && this.tagName !== 'TEMPLATE') {
                    unindexSubtree(ch);
                }
                this.childNodes.splice(idx, 1);
                ch.parentNode = null;
                ch.parentElement = null;
                this._childrenCache = null;
                notifyChildListMutation(this);
            }
            return chRaw;
        }
        replaceChild(newCh, oldCh) {
            const rawOld = unwrapEl(oldCh);
            const rawNew = unwrapEl(newCh);
            const idx = this.childNodes.indexOf(rawOld);
            if (idx >= 0 && rawNew && typeof rawNew === 'object') {
                this._replaceChildWithMany(rawOld, [rawNew]);
            }
            return oldCh;
        }
        replaceWith(...nodes) {
            if (this.parentNode && typeof this.parentNode._replaceChildWithMany === 'function') {
                this.parentNode._replaceChildWithMany(this, nodes.map(unwrapEl));
            }
        }
        insertBefore(newChRaw, refChRaw) {
            if (!refChRaw) return this.appendChild(newChRaw);
            const ch = unwrapEl(newChRaw);
            const ref = unwrapEl(refChRaw);
            if (!ch || typeof ch !== 'object') return newChRaw;
            if (ch.nodeType === 11 && Array.isArray(ch.childNodes)) {
                for (const sub of [...ch.childNodes]) {
                    this.insertBefore(sub, ref);
                }
                return newChRaw;
            }
            if (ch.parentNode && ch.parentNode !== this && typeof ch.parentNode.removeChild === 'function') {
                ch.parentNode.removeChild(ch);
            } else if (ch.parentNode === this) {
                const curIdx = this.childNodes.indexOf(ch);
                if (curIdx >= 0) this.childNodes.splice(curIdx, 1);
            }
            const idx = this.childNodes.indexOf(ref);
            ch.parentNode = this;
            ch.parentElement = this.nodeType === 1 ? this : null;
            if (idx < 0) this.childNodes.push(ch);
            else this.childNodes.splice(idx, 0, ch);
            if (this._isConnectedFast && this.tagName !== 'TEMPLATE' && !ch._isConnectedFast) {
                indexSubtree(ch);
            }
            this._childrenCache = null;
            notifyChildListMutation(this);
            return newChRaw;
        }
        insertAdjacentElement(position, newEl) {
            const pos = String(position || '').toLowerCase();
            if (!newEl || typeof newEl !== 'object') return null;
            if (pos === 'beforeend') this.appendChild(newEl);
            else if (pos === 'afterbegin') this.prepend(newEl);
            else if (pos === 'beforebegin' && this.parentNode && typeof this.parentNode.insertBefore === 'function') {
                this.parentNode.insertBefore(newEl, this);
            } else if (pos === 'afterend' && this.parentNode && typeof this.parentNode.insertBefore === 'function') {
                this.parentNode.insertBefore(newEl, this.nextSibling);
            }
            return newEl;
        }
        insertAdjacentText(position, rawText) {
            const pos = String(position || '').toLowerCase();
            const tn = new MockTextNode(rawText);
            if (pos === 'beforeend') this.appendChild(tn);
            else if (pos === 'afterbegin') this.prepend(tn);
            else if (pos === 'beforebegin' && this.parentNode && typeof this.parentNode.insertBefore === 'function') {
                this.parentNode.insertBefore(tn, this);
            } else if (pos === 'afterend' && this.parentNode && typeof this.parentNode.insertBefore === 'function') {
                this.parentNode.insertBefore(tn, this.nextSibling);
            }
        }
        replaceChildren(...items) {
            this._clearChildNodes();
            if (items.length) this.append(...items);
        }
        before(...items) {
            if (!this.parentNode || typeof this.parentNode.insertBefore !== 'function') return;
            for (const item of items) {
                if (item === null || item === undefined) continue;
                const unwrapped = unwrapEl(item);
                this.parentNode.insertBefore(typeof unwrapped === 'string' ? new MockTextNode(unwrapped) : unwrapped, this);
            }
        }
        after(...items) {
            if (!this.parentNode || typeof this.parentNode.insertBefore !== 'function') return;
            const ref = this.nextSibling;
            for (const item of items) {
                if (item === null || item === undefined) continue;
                const unwrapped = unwrapEl(item);
                this.parentNode.insertBefore(typeof unwrapped === 'string' ? new MockTextNode(unwrapped) : unwrapped, ref);
            }
        }
        getElementsByTagName(tag) {
            const t = String(tag || '').trim();
            if (!t) return [];
            const sel = t === '*' ? '*' : t.toLowerCase();
            return this.querySelectorAll(sel);
        }
        getElementsByClassName(clsNames) {
            const tokens = String(clsNames || '').trim().split(/\s+/).filter(Boolean);
            if (!tokens.length) return [];
            const sel = tokens.map((c) => `.${c}`).join('');
            return this.querySelectorAll(sel);
        }
        insertAdjacentHTML(position, rawHtml) {
            const pos = String(position || '').toLowerCase();
            const nodes = parseHtmlFragmentToNodes(rawHtml);
            if (!nodes.length) return;
            if (pos === 'beforeend') {
                for (const n of nodes) this.appendChild(n);
            } else if (pos === 'afterbegin') {
                this.prepend(...nodes);
            } else if (pos === 'beforebegin' && this.parentNode && typeof this.parentNode.insertBefore === 'function') {
                for (const n of nodes) this.parentNode.insertBefore(n, this);
            } else if (pos === 'afterend' && this.parentNode && typeof this.parentNode.insertBefore === 'function') {
                const ref = this.nextSibling;
                for (const n of nodes) this.parentNode.insertBefore(n, ref);
            }
        }
        cloneNode(deep = false) {
            const c = new MockElement(this.tagName);
            c._id = this._id;
            c._className = this._className;
            c._disabled = this._disabled;
            c._checked = this._checked;
            c._value = this._value;
            c._hasExplicitValue = this._hasExplicitValue;
            for (const [k, v] of this.attributes.entries()) c.attributes.set(k, v);
            void c.setStyleAttribute(this._styleRaw);
            if (deep) {
                for (const ch of this.childNodes) {
                    if (ch && typeof ch.cloneNode === 'function') c.appendChild(ch.cloneNode(true));
                }
                if (this.tagName === 'TEMPLATE' && this.content && c.content) {
                    for (const ch of this.content.childNodes) {
                        if (ch && typeof ch.cloneNode === 'function') c.content.appendChild(ch.cloneNode(true));
                    }
                }
            }
            return c;
        }
        remove(idx) {
            if (this.tagName === 'SELECT' && arguments.length >= 1 && typeof idx === 'number') {
                const targetOpt = this.options[idx];
                if (targetOpt && targetOpt.parentNode && typeof targetOpt.parentNode.removeChild === 'function') {
                    targetOpt.parentNode.removeChild(targetOpt);
                }
                return;
            }
            if (this.parentNode && typeof this.parentNode.removeChild === 'function') {
                this.parentNode.removeChild(this);
            }
        }
        contains(target) {
            let cur = unwrapEl(target);
            if (!cur || typeof cur !== 'object') return false;
            if (this === documentElement) return Boolean(cur._isConnectedFast);
            while (cur) {
                if (cur === this) return true;
                cur = cur.parentNode;
            }
            return false;
        }
        closest(sel) {
            let cur = this;
            while (cur && cur.nodeType === 1) {
                if (matchesSelector(cur, sel)) return cur;
                cur = cur.parentElement;
            }
            return null;
        }
        querySelector(sel) {
            return collectMatchingElements(this, sel, true)[0] || null;
        }
        querySelectorAll(sel) {
            return makeCollectionArray(collectMatchingElements(this, sel, false));
        }
        addEventListener(ev, fn, opts, isSync = true) {
            if (typeof fn !== 'function') return '';
            const id = `el-ev-${++seq}`;
            let map = elementListeners.get(this);
            if (!map) {
                map = new Map();
                elementListeners.set(this, map);
            }
            map.set(id, {
                ev: String(ev),
                fn,
                sync: isSync !== false,
                once: Boolean(opts && typeof opts === 'object' && opts.once),
                capture: Boolean(opts === true || (opts && typeof opts === 'object' && opts.capture)),
            });
            return id;
        }
        removeEventListener(ev, idOrFn) {
            const map = elementListeners.get(this);
            if (!map) return;
            map.delete(idOrFn);
            for (const [k, v] of map.entries()) {
                if (v.ev === ev && v.fn === idOrFn) map.delete(k);
            }
        }
        async dispatchEvent(evObj, syncEvObj = null, { phase = 'all' } = {}) {
            const evName = String((evObj && evObj.type) || '');
            if (phase === 'all' && evObj && typeof evObj === 'object') {
                try {
                    if (!evObj.target) evObj.target = this;
                    evObj.currentTarget = this;
                } catch (_) {}
            }
            if (phase !== 'capture') {
                const onProp = this['on' + evName];
                if (typeof onProp === 'function') {
                    const arg = syncEvObj || evObj;
                    const ts0 = Date.now();
                    try {
                        const ret = onProp.call(this, arg);
                        if (ret && typeof ret.then === 'function') {
                            ret.catch((err) => {
                                console.error('[PluginDom] element on* async error:', err && err.message ? err.message : String(err));
                            });
                        }
                    } catch (err) {
                        console.error('[PluginDom] element on* handler error:', err && err.message ? err.message : String(err));
                    }
                    perfCounters.syncListenerMs += (Date.now() - ts0);
                    if (evObj && evObj.immediatePropagationStopped) return true;
                }
            }
            const map = elementListeners.get(this);
            if (map) {
                for (const [id, rec] of [...map.entries()]) {
                    if (rec.ev !== evName) continue;
                    if (phase === 'capture' && !rec.capture) continue;
                    if (phase === 'bubble' && rec.capture) continue;
                    if (rec.once) map.delete(id);
                    const arg = rec.sync && syncEvObj ? syncEvObj : evObj;
                    if (rec.sync) {
                        const ts0 = Date.now();
                        try {
                            const ret = rec.fn.call(this, arg);
                            if (ret && typeof ret.then === 'function') {
                                ret.catch((err) => {
                                    console.error('[PluginDom] element async listener error:', err && err.message ? err.message : String(err));
                                });
                            }
                        } catch (err) {
                            console.error('[PluginDom] element listener error:', err && err.message ? err.message : String(err));
                        }
                        perfCounters.syncListenerMs += (Date.now() - ts0);
                    } else {
                        const ta0 = Date.now();
                        try {
                            await Promise.race([
                                Promise.resolve(rec.fn.call(wrapSafeElement(this), arg)),
                                new Promise((r) => setTimeout(r, 2500)),
                            ]);
                        } catch (err) {
                            console.error('[PluginDom] element listener error:', err && err.message ? err.message : String(err));
                        }
                        perfCounters.asyncListenerMs += (Date.now() - ta0);
                    }
                    if (evObj && evObj.immediatePropagationStopped) break;
                }
            }
            return true;
        }
        focus() { focusedEl = this; }
        blur() { if (focusedEl === this) focusedEl = null; }
        async click() {
            const rect = await this.getBoundingClientRect();
            const x = (rect.left || 0) + Math.min(10, Math.floor((rect.width || 20) / 2));
            const y = (rect.top || 0) + Math.min(10, Math.floor((rect.height || 20) / 2));
            await dispatchSurfaceClick(this, x, y);
        }
        getBoundingClientRect() {
            if (this.hasAttribute('data-am-floating-viewport')) {
                return { top: 0, left: 0, right: 1024, bottom: 900, width: 1024, height: 900 };
            }
            if (this._hasExplicitRect) {
                return { ...this._rect };
            }
            const est = estimateElementRect(this, body?._rect);
            if (est) return est;
            return { ...this._rect };
        }
    }
