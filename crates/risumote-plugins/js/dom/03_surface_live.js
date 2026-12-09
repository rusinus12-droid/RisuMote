// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt

    function matchElementByAttrs(roots, {
        selector = '',
        countNode = '',
        actionHtml = '',
        dataset = {},
        textContent = '',
        ariaLabel = '',
        title = '',
        className = '',
        siblingIndex = -1,
    } = {}) {
        if (countNode) {
            const escVal = String(countNode).replace(/"/g, '\\"');
            for (const r of roots) {
                if (matchesSelector(r, `[data-am-count-node="${escVal}"]`)) return r;
                const hit = collectMatchingElements(r, `[data-am-count-node="${escVal}"]`)[0];
                if (hit) return hit;
            }
        }
        if (selector) {
            for (const r of roots) {
                if (matchesSelector(r, selector)) return r;
                const hit = collectMatchingElements(r, selector)[0];
                if (hit) return hit;
            }
        }
        const parsed = parseAttributesFromHtml(actionHtml);
        const matchAttrs = new Map(parsed.attrs.entries());
        if (dataset && typeof dataset === 'object') {
            for (const [k, v] of Object.entries(dataset)) {
                const attrName = (k.startsWith('data-') || k.startsWith('x-'))
                    ? k
                    : `data-${k.replace(/[A-Z]/g, (m) => `-${m.toLowerCase()}`)}`;
                if (!matchAttrs.has(attrName)) matchAttrs.set(attrName, String(v ?? ''));
            }
        }
        const idAttr = matchAttrs.get('id');
        if (idAttr) {
            const escId = idAttr.replace(/[^a-zA-Z0-9_-]/g, '');
            if (escId) {
                for (const r of roots) {
                    const hit = r.id === idAttr ? r : collectMatchingElements(r, `#${escId}`)[0];
                    if (hit) return hit;
                }
            }
        }
        const wantText = String(textContent || '').replace(/\s+/g, ' ').trim();
        const wantAria = String(ariaLabel || matchAttrs.get('aria-label') || '').trim();
        const wantTitle = String(title || matchAttrs.get('title') || '').trim();
        const wantClassTokens = String(className || matchAttrs.get('class') || '').split(/\s+/).filter(Boolean);
        const wantSrc = String(matchAttrs.get('src') || '').trim();
        const wantSibIdx = Number(siblingIndex);

        const significantKeys = [];
        for (const [k, v] of matchAttrs.entries()) {
            if (k === 'class' || k === 'style' || k === 'type' || k === 'src' || k === 'loading' || k === 'decoding' || k === 'aria-labelledby' || k === 'aria-label' || k === 'title' || k === 'x-am-busy') continue;
            significantKeys.push([k, v]);
        }

        const allNodes = [];
        for (const r of roots) {
            allNodes.push(r);
            const walk = (n) => {
                for (const c of n.children || []) {
                    allNodes.push(c);
                    walk(c);
                }
            };
            walk(r);
        }

        const scoreExtras = (el) => {
            let bonus = 0;
            if (parsed.tagName && el.tagName === parsed.tagName.toUpperCase()) bonus += 2;
            const elText = String(el.textContent || '').replace(/\s+/g, ' ').trim();
            if (wantText && elText === wantText) bonus += 4;
            const elAria = String(el.getAttribute('aria-label') || '').trim();
            if (wantAria && elAria === wantAria) bonus += 3;
            const elTitle = String(el.getAttribute('title') || '').trim();
            if (wantTitle && elTitle === wantTitle) bonus += 2;
            if (wantClassTokens.length && el.classList) {
                for (const cls of wantClassTokens) {
                    if (el.classList.contains(cls)) bonus += 1;
                }
            }
            if (wantSrc && String(el.getAttribute('src') || '').trim() === wantSrc) bonus += 2;
            if (Number.isInteger(wantSibIdx) && wantSibIdx >= 0 && el.parentElement) {
                const sameTagSibs = (el.parentElement.children || []).filter((s) => s.tagName === el.tagName);
                if (sameTagSibs[wantSibIdx] === el) bonus += 2;
            }
            return bonus;
        };

        let bestEl = null;
        let bestScore = 0;
        if (significantKeys.length) {
            for (const el of allNodes) {
                let score = 0;
                let mismatch = false;
                for (const [k, v] of significantKeys) {
                    if (!el.hasAttribute(k)) { mismatch = true; break; }
                    if (String(el.getAttribute(k) ?? '') !== String(v ?? '')) { mismatch = true; break; }
                    score += (k.startsWith('data-am-') || k.startsWith('x-am-')) ? 4 : 2;
                }
                if (!mismatch) {
                    score += scoreExtras(el);
                    if (score > bestScore) {
                        bestScore = score;
                        bestEl = el;
                    }
                }
            }
            if (bestEl) return bestEl;
        }

        // Fallback matching when element lacks unique data-* attributes (e.g. bare <img> or <button><</button>)
        for (const el of allNodes) {
            if (parsed.tagName && el.tagName !== parsed.tagName.toUpperCase()) continue;
            const bonus = scoreExtras(el);
            const hasStrongCue = Boolean(
                (wantAria && String(el.getAttribute('aria-label') || '').trim() === wantAria)
                || (wantTitle && String(el.getAttribute('title') || '').trim() === wantTitle)
                || (wantText && String(el.textContent || '').replace(/\s+/g, ' ').trim() === wantText)
                || (wantClassTokens.length && el.classList && wantClassTokens.some((c) => el.classList.contains(c)))
            );
            if (hasStrongCue && bonus > bestScore) {
                bestScore = bonus;
                bestEl = el;
            }
        }
        return bestEl;
    }

    function findRootInteractiveElement(opts = {}) {
        const roots = body.children.filter((ch) => ch !== chatScreen);
        return matchElementByAttrs(roots, opts);
    }

    function findChatSurfaceInteractiveElement(opts = {}) {
        const { msgIndex = -1, chatId = '' } = opts || {};
        const cid = String(chatId || '').trim();
        const mIdx = Number(msgIndex);
        let scopeRoots = [];
        if (cid) {
            scopeRoots = chatScreen.children.filter((ch) => ch.getAttribute('data-chat-id') === cid);
        }
        if (!scopeRoots.length && Number.isInteger(mIdx) && mIdx >= 0) {
            scopeRoots = chatScreen.children.filter((ch) => ch.getAttribute('data-chat-index') === String(mIdx));
        }
        if (scopeRoots.length) {
            const scopedHit = matchElementByAttrs(scopeRoots, opts);
            if (scopedHit) return scopedHit;
        }
        return matchElementByAttrs([chatScreen], opts);
    }

    function mountSurfaceActionElement(actionHtml, dataset = {}, { msgIndex = -1, chatId = '' } = {}) {
        const parsed = parseAttributesFromHtml(actionHtml);
        const el = new MockElement(parsed.tagName || 'button');
        for (const [k, v] of parsed.attrs.entries()) {
            el.setAttribute(k, v);
        }
        if (dataset && typeof dataset === 'object') {
            for (const [k, v] of Object.entries(dataset)) {
                const attrName = (k.startsWith('data-') || k.startsWith('x-'))
                    ? k
                    : `data-${k.replace(/[A-Z]/g, (m) => `-${m.toLowerCase()}`)}`;
                el.setAttribute(attrName, String(v ?? ''));
            }
        }
        el._rect = { top: 14000, left: 400, right: 448, bottom: 14048, width: 48, height: 48 };
        el._hasExplicitRect = true;
        if (
            el.hasAttribute('data-am-illustration-action')
            || el.hasAttribute('data-am-illustration-revision-action')
            || el.hasAttribute('data-am-revision-action')
            || el.hasAttribute('data-am-chat-history-action')
        ) {
            const row = new MockElement('div');
            row.className = 'risu-chat';
            if (chatId) row.setAttribute('data-chat-id', String(chatId));
            if (Number.isInteger(Number(msgIndex)) && Number(msgIndex) >= 0) row.setAttribute('data-chat-index', String(msgIndex));
            const textEl = new MockElement('div');
            textEl.className = 'chattext';
            const footer = new MockElement('div');
            footer.className = 'x-risu-am-illustration-footer';
            const revCtrl = new MockElement('div');
            revCtrl.className = 'x-risu-am-illustration-revision-controls';
            revCtrl.appendChild(el);
            footer.appendChild(revCtrl);
            textEl.appendChild(footer);
            row.appendChild(textEl);
            el._rsTempWrapper = row;
            chatScreen.appendChild(row);
        } else {
            chatScreen.appendChild(el);
        }
        return el;
    }

    function stripExistingAmFooter(htmlStr) {
        return String(htmlStr || '').replace(/<div\b[^>]*class\s*=\s*(?:"[^"]*\bx-risu-am-illustration-footer\b[^"]*"|'[^']*\bx-risu-am-illustration-footer\b[^']*')[^>]*>[\s\S]*?<\/div>/gi, '');
    }

    function syncChatMessages(messages = []) {
        const list = (Array.isArray(messages) ? messages : [])
            .filter((m) => m && !m.isFirstMessage && Number(m.index) >= 0 && String(m.chatId || '').trim());
        suppressSurfaceMutationNotify = true;
        try {
            const existingById = new Map();
            for (const ch of chatScreen.children) {
                if (ch.classList && ch.classList.contains('risu-chat')) {
                    const cid = ch.getAttribute('data-chat-id') || '';
                    if (cid) existingById.set(cid, ch);
                }
            }
            const nextRows = [];
            let structureChanged = false;
            for (let i = 0; i < list.length; i += 1) {
                const m = list[i];
                const cid = String(m.chatId).trim();
                const mIdx = Number(m.index);
                const role = m.role === 'user' ? 'user' : 'char';
                const bodySrc = stripExistingAmFooter(String(m.html || m.raw || m.text || ''));
                const sig = `${role}:${mIdx}:${bodySrc}`;
                let row = existingById.get(cid);
                const rowRect = { top: 100 + i * 120, left: 16, right: 960, bottom: 100 + i * 120 + 96, width: 944, height: 96 };
                if (row && row._rsSourceSig === sig && row.getAttribute('data-chat-index') === String(mIdx)) {
                    row._rect = rowRect;
                    row._hasExplicitRect = true;
                    nextRows.push(row);
                    continue;
                }
                structureChanged = true;
                if (!row) {
                    row = new MockElement('div');
                    row.className = 'risu-chat';
                    row.setAttribute('data-chat-id', cid);
                }
                row.setAttribute('data-chat-index', String(mIdx));
                row.setAttribute('data-role', role);
                row._rsSourceSig = sig;
                row._rsBodyMutated = false;
                row._rect = rowRect;
                row._hasExplicitRect = true;
                let textEl = row.querySelector('.chattext');
                if (!textEl) {
                    row._clearChildNodes();
                    textEl = new MockElement('div');
                    textEl.className = 'chattext';
                    row.appendChild(textEl);
                }
                textEl.innerHTML = bodySrc;
                const markVirtualRisuPrefixes = (rootEl) => {
                    const walk = (node) => {
                        if (!node || node.nodeType !== 1) return;
                        node._rsAllowRisuPrefixMatch = true;
                        for (const ch of node.children || []) walk(ch);
                    };
                    for (const ch of rootEl.children || []) walk(ch);
                };
                markVirtualRisuPrefixes(textEl);
                row._rsBodyMutated = false;
                nextRows.push(row);
            }
            const curRows = chatScreen.children.filter((ch) => ch.classList && ch.classList.contains('risu-chat'));
            if (!structureChanged && curRows.length === nextRows.length && curRows.every((r, idx) => r === nextRows[idx])) {
                return false;
            }
            for (const oldRow of [...curRows]) {
                if (!nextRows.includes(oldRow)) chatScreen.removeChild(oldRow);
            }
            for (let i = 0; i < nextRows.length; i += 1) {
                const r = nextRows[i];
                if (r.parentNode !== chatScreen) {
                    chatScreen.appendChild(r);
                } else {
                    const curAtIdx = chatScreen.children[i];
                    if (curAtIdx !== r) {
                        chatScreen.removeChild(r);
                        chatScreen.appendChild(r);
                    }
                }
            }
            return true;
        } finally {
            suppressSurfaceMutationNotify = false;
        }
    }

    function extractChatSurfaceProjections() {
        const footersByChatId = Object.create(null);
        const footersByIndex = Object.create(null);
        const bodyHtmlByChatId = Object.create(null);
        const footerSel = '.x-risu-am-illustration-footer, .am-illustration-footer, [data-am-illustration-footer]';
        for (const row of chatScreen.children) {
            if (!row || !row.classList || !row.classList.contains('risu-chat')) continue;
            const cid = row.getAttribute('data-chat-id') || '';
            const mIdx = Number(row.getAttribute('data-chat-index') ?? -1);
            const textEl = row.querySelector('.chattext');
            const footer = (textEl && textEl.querySelector(footerSel)) || row.querySelector(footerSel);
            if (footer) {
                const fHtml = footer.outerHTML;
                if (cid) footersByChatId[cid] = fHtml;
                if (Number.isInteger(mIdx) && mIdx >= 0) footersByIndex[mIdx] = fHtml;
            }
            const extraRowNodes = [];
            for (const ch of row.childNodes || []) {
                if (!ch || ch === textEl || ch === footer) continue;
                if (ch.nodeType === 1) {
                    if (ch.classList && (ch.classList.contains('x-risu-am-illustration-footer') || ch.classList.contains('am-illustration-footer'))) continue;
                    if (typeof ch.getAttribute === 'function' && ch.getAttribute('data-am-illustration-footer') !== null) continue;
                    extraRowNodes.push(ch);
                }
            }
            if (textEl && cid) {
                const hasInjected = Boolean(row._rsBodyMutated || extraRowNodes.length > 0);
                if (hasInjected) {
                    const parts = [];
                    for (const ch of textEl.childNodes) {
                        if (!ch) continue;
                        if (ch.nodeType === 1 && ((ch.classList && (ch.classList.contains('x-risu-am-illustration-footer') || ch.classList.contains('am-illustration-footer'))) || (typeof ch.getAttribute === 'function' && ch.getAttribute('data-am-illustration-footer') !== null))) continue;
                        if (ch.nodeType === 1) parts.push(ch.outerHTML);
                        else if (ch.nodeType === 3) parts.push(escapeHtmlText(ch.textContent || ''));
                    }
                    for (const ex of extraRowNodes) {
                        parts.push(ex.outerHTML);
                    }
                    bodyHtmlByChatId[cid] = parts.join('');
                }
            }
        }
        return { footersByChatId, footersByIndex, bodyHtmlByChatId };
    }

    const wrapMixedNode = (n) => (!n ? null : (n.nodeType === 1 ? wrapSafeElement(n) : n));

    function wrapSafeElement(rawEl) {
        if (!rawEl || rawEl.nodeType !== 1) return null;
        const cached = safeWrapperCache.get(rawEl);
        if (cached) return cached;
        const wrapper = {
            [RAW_MOCK_EL]: rawEl,
            get nodeType() { return rawEl.nodeType; },
            get nodeName() { return rawEl.nodeName; },
            get tagName() { return rawEl.tagName; },
            get id() { return rawEl.id; },
            set id(v) { rawEl.id = v; },
            get className() { return rawEl.className; },
            set className(v) { rawEl.className = v; },
            get classList() { return rawEl.classList; },
            get dataset() { return rawEl.dataset; },
            get parentElement() { return wrapSafeElement(rawEl.parentElement); },
            get parentNode() { return wrapSafeElement(rawEl.parentNode); },
            get firstChild() { return wrapMixedNode(rawEl.firstChild); },
            get lastChild() { return wrapMixedNode(rawEl.lastChild); },
            get firstElementChild() { return wrapSafeElement(rawEl.firstElementChild); },
            get lastElementChild() { return wrapSafeElement(rawEl.lastElementChild); },
            get nextSibling() { return wrapMixedNode(rawEl.nextSibling); },
            get previousSibling() { return wrapMixedNode(rawEl.previousSibling); },
            get nextElementSibling() { return wrapSafeElement(rawEl.nextElementSibling); },
            get previousElementSibling() { return wrapSafeElement(rawEl.previousElementSibling); },
            get childNodes() { return makeCollectionArray(rawEl.childNodes.map(wrapMixedNode).filter(Boolean)); },
            get children() { return makeCollectionArray(rawEl.children.map(wrapSafeElement).filter(Boolean)); },
            get style() { return rawEl.style; },
            get textContent() { return rawEl.textContent; },
            set textContent(v) { rawEl.textContent = v; },
            get innerHTML() { return rawEl.innerHTML; },
            set innerHTML(v) { rawEl.innerHTML = v; },
            get outerHTML() { return rawEl.outerHTML; },
            set outerHTML(v) { rawEl.outerHTML = v; },
            get ownerDocument() { return doc; },
            get value() { return rawEl.value; },
            set value(v) { rawEl.value = String(v ?? ''); },
            get checked() { return Boolean(rawEl.checked); },
            set checked(v) { rawEl.checked = Boolean(v); },
            get disabled() { return Boolean(rawEl.disabled); },
            set disabled(v) { rawEl.disabled = Boolean(v); },
            getValue: async () => rawEl.value,
            setValue: async (v) => { rawEl.value = String(v ?? ''); },
            getChecked: async () => Boolean(rawEl.checked),
            setChecked: async (v) => { rawEl.checked = Boolean(v); },
            getAttribute: async (k) => rawEl.getAttribute(k),
            setAttribute: async (k, v) => { rawEl.setAttribute(k, v); },
            removeAttribute: async (k) => { rawEl.removeAttribute(k); },
            hasAttribute: async (k) => rawEl.hasAttribute(k),
            getAttributeNames: async () => rawEl.getAttributeNames(),
            toggleAttribute: async (k, force) => rawEl.toggleAttribute(k, force),
            appendChild: async (ch) => { rawEl.appendChild(unwrapEl(ch)); return wrapSafeElement(unwrapEl(ch)) || ch; },
            insertBefore: async (n, ref) => { rawEl.insertBefore(unwrapEl(n), unwrapEl(ref)); return wrapSafeElement(unwrapEl(n)) || n; },
            insertAdjacentHTML: async (pos, html) => { rawEl.insertAdjacentHTML(pos, html); },
            removeChild: async (ch) => { rawEl.removeChild(unwrapEl(ch)); return ch; },
            replaceChild: async (n, o) => { rawEl.replaceChild(unwrapEl(n), unwrapEl(o)); return o; },
            replaceWith: async (...nodes) => { rawEl.replaceWith(...nodes.map(unwrapEl)); },
            replaceChildren: async (...items) => { rawEl.replaceChildren(...items.map(unwrapEl)); },
            remove: async () => { rawEl.remove(); },
            append: async (...items) => { rawEl.append(...items.map(unwrapEl)); },
            prepend: async (...items) => { rawEl.prepend(...items.map(unwrapEl)); },
            cloneNode: async (deep = false) => wrapSafeElement(rawEl.cloneNode(deep)),
            querySelector: async (sel) => wrapSafeElement(rawEl.querySelector(sel)),
            querySelectorAll: async (sel) => makeSafeNodeList(collectMatchingElements(rawEl, sel).map(wrapSafeElement).filter(Boolean)),
            getChildren: async () => rawEl.children.map(wrapSafeElement).filter(Boolean),
            getParent: async () => wrapSafeElement(rawEl.parentElement),
            closest: async (sel) => wrapSafeElement(rawEl.closest(sel)),
            matches: async (sel) => rawEl.matches(sel),
            contains: async (t) => rawEl.contains(unwrapEl(t)),
            getBoundingClientRect: async () => rawEl.getBoundingClientRect(),
            clientHeight: async () => rawEl.clientHeight(),
            clientWidth: async () => rawEl.clientWidth(),
            clientTop: async () => rawEl.clientTop(),
            clientLeft: async () => rawEl.clientLeft(),
            getOuterHTML: async () => rawEl.outerHTML,
            setOuterHTML: async (v) => rawEl.setOuterHTML(v),
            getInnerHTML: async () => rawEl.innerHTML,
            setInnerHTML: async (v) => { rawEl.innerHTML = v; },
            getTextContent: async () => rawEl.textContent,
            setTextContent: async (v) => { rawEl.textContent = v; },
            innerText: async () => rawEl.textContent,
            setInnerText: async (v) => { rawEl.textContent = v; },
            getClassName: async () => rawEl.className,
            setClassName: async (v) => rawEl.setClassName(v),
            addClass: async (...cls) => rawEl.addClass(...cls),
            removeClass: async (...cls) => rawEl.removeClass(...cls),
            hasClass: async (c) => rawEl.hasClass(c),
            getStyle: async (p) => rawEl.getStyle(p),
            setStyle: async (p, v) => rawEl.setStyle(p, v),
            getStyleAttribute: async () => rawEl.getStyleAttribute(),
            setStyleAttribute: async (v) => rawEl.setStyleAttribute(v),
            addEventListener: async (ev, fn, opts) => rawEl.addEventListener(ev, fn, opts, false),
            removeEventListener: async (ev, idOrFn, opts) => rawEl.removeEventListener(ev, idOrFn, opts),
            dispatchEvent: async (evObj) => rawEl.dispatchEvent(evObj),
            focus: async () => rawEl.focus(),
            blur: async () => rawEl.blur(),
            click: async () => rawEl.click(),
        };
        safeWrapperCache.set(rawEl, wrapper);
        return wrapper;
    }

    function createMutationObserver(cb) {
        const rec = {
            cb: typeof cb === 'function' ? cb : () => {},
            targets: new Map(),
            api: null,
        };
        const api = {
            observe: async (target, opts = {}) => {
                const raw = unwrapEl(target);
                if (!raw || typeof raw !== 'object') return;
                rec.targets.set(raw, {
                    childList: opts && opts.childList !== false,
                    subtree: Boolean(opts && opts.subtree),
                });
                mutationObservers.add(rec);
            },
            disconnect: async () => {
                rec.targets.clear();
                mutationObservers.delete(rec);
            },
            takeRecords: async () => [],
        };
        rec.api = api;
        return api;
    }

    const doc = {
        nodeType: 9,
        documentElement: wrapSafeElement(documentElement),
        head: wrapSafeElement(head),
        body: wrapSafeElement(body),
        createElement: async (tag) => wrapSafeElement(new MockElement(tag)),
        createElementNS: async (_ns, tag) => wrapSafeElement(new MockElement(tag)),
        createDocumentFragment: async () => wrapSafeElement(new MockElement('#document-fragment')),
        createTextNode: async (txt) => new MockTextNode(txt),
        createComment: async (txt) => new MockCommentNode(txt),
        getElementById: async (id) => wrapSafeElement(findElementById(documentElement, id)),
        querySelector: async (sel) => wrapSafeElement(collectMatchingElements(documentElement, sel, true)[0] || null),
        querySelectorAll: async (sel) => makeSafeNodeList(collectMatchingElements(documentElement, sel, false).map(wrapSafeElement).filter(Boolean)),
        addEventListener: async (ev, fn, opts) => {
            const id = `doc-ev-${++seq}`;
            listeners.set(id, {
                id,
                ev: String(ev),
                fn,
                opts: opts || false,
                sync: false,
                once: Boolean(opts && typeof opts === 'object' && opts.once),
                capture: Boolean(opts === true || (opts && typeof opts === 'object' && opts.capture)),
            });
            return id;
        },
        removeEventListener: async (ev, idOrFn) => {
            listeners.delete(idOrFn);
            for (const [k, v] of listeners.entries()) {
                if (v.ev === ev && v.fn === idOrFn) listeners.delete(k);
            }
        },
    };
    const syncDoc = {
        nodeType: 9,
        readyState: 'complete',
        visibilityState: 'visible',
        hidden: false,
        title: '',
        compatMode: 'CSS1Compat',
        characterSet: 'UTF-8',
        contentType: 'text/html',
        cookie: '',
        referrer: '',
        domain: 'risuai.local',
        URL: 'https://risuai.local/',
        documentURI: 'https://risuai.local/',
        documentElement,
        head,
        body,
        get childNodes() { return makeCollectionArray([documentElement]); },
        get children() { return makeCollectionArray([documentElement]); },
        get styleSheets() { return makeCollectionArray([]); },
        get scripts() { return makeCollectionArray([]); },
        get forms() { return makeCollectionArray(collectMatchingElements(documentElement, 'form')); },
        get images() { return makeCollectionArray(collectMatchingElements(documentElement, 'img')); },
        get links() { return makeCollectionArray(collectMatchingElements(documentElement, 'a[href]')); },
        fonts: { ready: Promise.resolve(), status: 'loaded', size: 0, [Symbol.iterator]: function* () {} },
        get activeElement() { return focusedEl || body; },
        hasFocus: () => true,
        createRange: () => ({
            selectNodeContents() {},
            collapse() {},
            setStart() {},
            setEnd() {},
            getBoundingClientRect: () => ({ top: 0, left: 0, right: 0, bottom: 0, width: 0, height: 0 }),
            getClientRects: () => [],
        }),
        getSelection: () => ({
            rangeCount: 0,
            isCollapsed: true,
            toString: () => '',
            removeAllRanges() {},
            addRange() {},
            getRangeAt: () => null,
        }),
        contains: (el) => documentElement.contains(el),
        createElement: (tag) => new MockElement(tag),
        createElementNS: (_ns, tag) => new MockElement(tag),
        createDocumentFragment: () => new MockElement('#document-fragment'),
        createTextNode: (txt) => new MockTextNode(txt),
        createComment: (txt) => new MockCommentNode(txt),
        getElementById: (id) => findElementById(documentElement, id),
        querySelector: (sel) => collectMatchingElements(documentElement, sel, true)[0] || null,
        querySelectorAll: (sel) => documentElement.querySelectorAll(sel),
        getElementsByTagName: (tag) => documentElement.getElementsByTagName(tag),
        getElementsByClassName: (cls) => documentElement.getElementsByClassName(cls),
        getElementsByName: (name) => collectMatchingElements(documentElement, `[name="${String(name ?? '').replace(/"/g, '\\"')}"]`, false),
        elementFromPoint: () => null,
        elementsFromPoint: () => [],
        importNode: (node, deep = false) => (node && typeof node.cloneNode === 'function' ? node.cloneNode(deep) : node),
        adoptNode: (node) => node,
        execCommand: () => false,
        getRootNode: () => syncDoc,
        compareDocumentPosition: (other) => computeCompareDocumentPosition(syncDoc, other),
        getAnimations: () => [],
        createEvent: (type) => {
            const ev = {
                type: String(type || ''),
                bubbles: false,
                cancelable: false,
                defaultPrevented: false,
                initEvent(t, b = false, c = false) {
                    this.type = String(t || '');
                    this.bubbles = Boolean(b);
                    this.cancelable = Boolean(c);
                },
                preventDefault() { if (this.cancelable) this.defaultPrevented = true; },
                stopPropagation() {},
            };
            return ev;
        },
        createTreeWalker: (root, whatToShow = 0xFFFFFFFF, filter = null) => {
            const start = unwrapEl(root) || body;
            const mask = Number(whatToShow) || 0xFFFFFFFF;
            const accepts = (node) => {
                if (!node) return 2;
                const bit = node.nodeType === 1 ? 1 : node.nodeType === 3 ? 4 : node.nodeType === 8 ? 128 : 0;
                if (bit && !(mask & bit)) return 3; // FILTER_SKIP
                if (!filter) return 1;
                if (typeof filter === 'function') return filter(node);
                if (typeof filter.acceptNode === 'function') return filter.acceptNode(node);
                return 1;
            };
            const listNodes = () => {
                const out = [];
                const walk = (n) => {
                    if (!n) return;
                    const res = accepts(n);
                    if (res === 2) return; // FILTER_REJECT skips subtree
                    if (res === 1 && n !== start) out.push(n);
                    for (const ch of n.childNodes || []) walk(ch);
                };
                for (const ch of start.childNodes || []) walk(ch);
                return out;
            };
            const walker = {
                root: start,
                whatToShow: mask,
                filter,
                currentNode: start,
                // Incremental (not list-based): template libraries walk whole documents node by
                // node, and re-listing the tree on every step made that quadratic.
                nextNode() {
                    let node = this.currentNode;
                    let verdict = 1;
                    for (;;) {
                        while (verdict !== 2 && node.childNodes && node.childNodes.length) {
                            node = node.childNodes[0];
                            verdict = accepts(node);
                            if (verdict === 1) {
                                this.currentNode = node;
                                return node;
                            }
                        }
                        let next = null;
                        for (let cur = node; cur && cur !== start; cur = cur.parentNode) {
                            next = cur.nextSibling;
                            if (next) break;
                        }
                        if (!next) return null;
                        node = next;
                        verdict = accepts(node);
                        if (verdict === 1) {
                            this.currentNode = node;
                            return node;
                        }
                    }
                },
                previousNode() {
                    const list = listNodes();
                    const idx = list.indexOf(this.currentNode);
                    if (idx > 0) {
                        this.currentNode = list[idx - 1];
                        return this.currentNode;
                    }
                    return null;
                },
                firstChild() {
                    for (const ch of this.currentNode.childNodes || []) {
                        if (accepts(ch) === 1) { this.currentNode = ch; return ch; }
                    }
                    return null;
                },
                lastChild() {
                    const kids = this.currentNode.childNodes || [];
                    for (let i = kids.length - 1; i >= 0; i -= 1) {
                        if (accepts(kids[i]) === 1) { this.currentNode = kids[i]; return kids[i]; }
                    }
                    return null;
                },
                parentNode() {
                    let cur = this.currentNode && this.currentNode.parentNode;
                    while (cur && cur !== start.parentNode) {
                        if (cur === start || accepts(cur) === 1) { this.currentNode = cur; return cur; }
                        cur = cur.parentNode;
                    }
                    return null;
                },
                nextSibling() {
                    let cur = this.currentNode && this.currentNode.nextSibling;
                    while (cur) {
                        if (accepts(cur) === 1) { this.currentNode = cur; return cur; }
                        cur = cur.nextSibling;
                    }
                    return null;
                },
                previousSibling() {
                    let cur = this.currentNode && this.currentNode.previousSibling;
                    while (cur) {
                        if (accepts(cur) === 1) { this.currentNode = cur; return cur; }
                        cur = cur.previousSibling;
                    }
                    return null;
                },
            };
            return walker;
        },
        createNodeIterator: (root, whatToShow = 0xFFFFFFFF, filter = null) => {
            const walker = syncDoc.createTreeWalker(root, whatToShow, filter);
            return {
                root: walker.root,
                whatToShow: walker.whatToShow,
                filter: walker.filter,
                nextNode: () => walker.nextNode(),
                previousNode: () => walker.previousNode(),
                detach() {},
            };
        },
        addEventListener: (ev, fn, opts) => {
            const id = `doc-ev-${++seq}`;
            listeners.set(id, {
                id,
                ev: String(ev),
                fn,
                opts: opts || false,
                sync: true,
                once: Boolean(opts && typeof opts === 'object' && opts.once),
                capture: Boolean(opts === true || (opts && typeof opts === 'object' && opts.capture)),
            });
            return id;
        },
        removeEventListener: (ev, idOrFn) => {
            listeners.delete(idOrFn);
            for (const [k, v] of listeners.entries()) {
                if (v.ev === ev && v.fn === idOrFn) listeners.delete(k);
            }
        },
        dispatchEvent: async (evObj) => {
            const evName = String((evObj && evObj.type) || '');
            await dispatchDocListeners(evName, evObj, evObj, { phase: 'all' });
            return true;
        },
    };

    function findElementByNodeId(nid) {
        const target = Number(nid);
        if (!Number.isFinite(target) || target <= 0) return null;
        const walk = (node, skipChatScreen = false) => {
            if (!node || node.nodeType !== 1) return null;
            if (skipChatScreen && node === chatScreen) return null;
            if (node._rsNodeId === target) return node;
            for (const ch of node.childNodes || []) {
                const hit = walk(ch, skipChatScreen);
                if (hit) return hit;
            }
            if (node.content) {
                const hit = walk(node.content, skipChatScreen);
                if (hit) return hit;
            }
            return null;
        };
        return walk(documentElement, true) || walk(chatScreen, false);
    }

    function serializeLiveNode(node, isRawTextParent = false) {
        if (!node) return '';
        if (node.nodeType === 3) {
            return isRawTextParent ? String(node.textContent || '') : escapeHtmlText(node.textContent || '');
        }
        if (node.nodeType !== 1) return '';
        const rawTag = String(node.tagName || 'div').toLowerCase();
        const tag = SAFE_HTML_TAG_RE.test(rawTag) ? rawTag : 'div';
        if (tag === 'script' || tag === 'style' || tag === 'iframe' || tag === 'object' || tag === 'embed' || tag === 'applet') return '';
        const attrPairs = [`data-rs-vm-nid="${node._rsNodeId}"`];
        if (node.id && !node.attributes.has('id')) attrPairs.push(`id="${escapeHtmlAttr(node.id)}"`);
        if (node.className && !node.attributes.has('class')) attrPairs.push(`class="${escapeHtmlAttr(node.className)}"`);
        for (const [k, v] of node.attributes.entries()) {
            const attrName = String(k || '').trim();
            const lower = attrName.toLowerCase();
            if (!attrName || !SAFE_HTML_ATTR_RE.test(attrName) || lower.startsWith('on') || lower === 'srcdoc' || lower === 'formaction' || lower === 'data-rs-vm-nid') continue;
            if ((lower === 'href' || lower === 'src' || lower === 'xlink:href' || lower === 'action') && UNSAFE_HTML_URL_RE.test(String(v || '').replace(/[\u0000-\u0020]+/g, ''))) continue;
            if (tag === 'input' && (lower === 'value' || lower === 'checked')) continue;
            if (tag === 'option' && lower === 'selected') continue;
            if (lower === 'disabled') continue;
            const escaped = escapeHtmlAttr(v);
            attrPairs.push(v === '' ? `${attrName}=""` : `${attrName}="${escaped}"`);
        }
        if (node.disabled) {
            attrPairs.push('disabled=""');
        }
        if (tag === 'input') {
            const typ = String(node.attributes.get('type') || 'text').toLowerCase();
            if (typ === 'checkbox' || typ === 'radio') {
                if (node.attributes.has('value')) {
                    attrPairs.push(`value="${escapeHtmlAttr(node.attributes.get('value'))}"`);
                }
                if (node.checked) attrPairs.push('checked=""');
            } else {
                const val = node._hasExplicitValue ? node._value : (node.attributes.has('value') ? node.attributes.get('value') : '');
                attrPairs.push(`value="${escapeHtmlAttr(val)}"`);
            }
        } else if (tag === 'option') {
            let selAncestor = node.parentElement;
            while (selAncestor && selAncestor.tagName !== 'SELECT') selAncestor = selAncestor.parentElement;
            let isSel = Boolean(node.checked || node.hasAttribute('selected'));
            if (selAncestor && selAncestor._hasExplicitValue) {
                const optVal = node.attributes.has('value') ? node.attributes.get('value') : String(node.textContent || '');
                isSel = optVal === selAncestor._value;
            }
            if (isSel) attrPairs.push('selected=""');
        }
        const open = `<${tag} ${attrPairs.join(' ')}>`;
        if (VOID_HTML_TAGS.has(tag)) return open;
        if (tag === 'textarea') {
            const tv = node._hasExplicitValue ? node._value : node.textContent;
            return `${open}${escapeHtmlText(tv)}</textarea>`;
        }
        const list = (tag === 'template' && node.content) ? node.content.childNodes : node.childNodes;
        if (!list.length && node._outerHTMLOverride) {
            const parsedNodes = parseHtmlFragmentToNodes(node._outerHTMLOverride);
            return `${open}${parsedNodes.map((n) => serializeLiveNode(n, RAW_TEXT_TAGS.has(tag))).join('')}</${tag}>`;
        }
        const rawChildren = RAW_TEXT_TAGS.has(tag);
        return `${open}${list.map((c) => serializeLiveNode(c, rawChildren)).join('')}</${tag}>`;
    }

    function isTopLiveNodeVisible(ch, seenNodes = null) {
        if (!ch || ch === chatScreen || ch === head || ch === body) return false;
        if (seenNodes) {
            if (seenNodes.has(ch)) return false;
            seenNodes.add(ch);
        }
        if (ch.tagName === 'STYLE' || ch.tagName === 'SCRIPT') return false;
        if (typeof ch.hasAttribute === 'function' && ch.hasAttribute('data-plugin-chat-panel')) return false;
        if (ch.hasAttribute('hidden')) return false;
        const stAttr = (ch.attributes && ch.attributes.get('style')) || '';
        if (/display\s*:\s*none|visibility\s*:\s*hidden/i.test(stAttr)) return false;
        return Boolean((ch.childNodes && ch.childNodes.length) || ch._outerHTMLOverride);
    }

    function hasVisibleLiveGuiContent() {
        const seen = new Set();
        for (const ch of body.children || []) {
            if (isTopLiveNodeVisible(ch, seen)) return true;
        }
        for (const ch of documentElement.children || []) {
            if (isTopLiveNodeVisible(ch, seen)) return true;
        }
        return false;
    }

    function serializeLiveGuiDom() {
        const styles = [];
        const seenStyles = new Set();
        const pushStyle = (st) => {
            if (!st || st.tagName !== 'STYLE') return;
            const txt = st.textContent || st.innerHTML || '';
            if (txt && !seenStyles.has(txt)) {
                seenStyles.add(txt);
                styles.push(txt);
            }
        };
        const collectStyleNodes = (node) => {
            if (!node || node.nodeType !== 1 || node === chatScreen) return;
            if (node.tagName === 'STYLE') {
                pushStyle(node);
                return;
            }
            for (const c of node.childNodes || []) {
                if (c && c.nodeType === 1) collectStyleNodes(c);
            }
        };
        collectStyleNodes(head);
        for (const ch of body.children || []) collectStyleNodes(ch);
        for (const ch of documentElement.children || []) {
            if (ch !== head && ch !== body) collectStyleNodes(ch);
        }

        const blocks = [];
        const seenNodes = new Set();
        const visitTop = (ch) => {
            if (!isTopLiveNodeVisible(ch, seenNodes)) return;
            if (!(ch.children && ch.children.length) && !String(ch.textContent || '').trim() && !ch._outerHTMLOverride) return;
            blocks.push(serializeLiveNode(ch, false));
        };
        for (const ch of body.children || []) visitTop(ch);
        for (const ch of documentElement.children || []) visitTop(ch);

        const extractDataAttrs = (el) => {
            const data = {};
            if (!el || !el.attributes) return data;
            for (const [ak, av] of el.attributes.entries()) {
                const low = String(ak || '').toLowerCase();
                if (low.startsWith('data-') && low !== 'data-rs-vm-nid') {
                    data[low] = String(av ?? '');
                }
            }
            return data;
        };
        const rootAttrs = {
            htmlStyle: (documentElement.attributes && documentElement.attributes.get('style')) || documentElement._styleRaw || '',
            htmlClass: String(documentElement.className || ''),
            htmlData: extractDataAttrs(documentElement),
            bodyStyle: (body.attributes && body.attributes.get('style')) || body._styleRaw || '',
            bodyClass: String(body.className || ''),
            bodyData: extractDataAttrs(body),
        };
        return { styles, html: blocks.join('\n'), rootAttrs };
    }

    return {
        asyncDoc: doc,
        syncDoc,
        documentElement,
        head,
        body,
        MockElement,
        chatScreen,
        dispatchSurfaceClick,
        dispatchElementInput,
        dispatchFileSelection,
        dispatchKeyboard,
        dispatchPointerDrag,
        setViewportSize,
        findRootInteractiveElement,
        findChatSurfaceInteractiveElement,
        mountSurfaceActionElement,
        syncChatMessages,
        extractChatSurfaceProjections,
        findElementByNodeId,
        getDomMutationSeq: () => domMutationSeq,
        getPerfCounters: () => ({ ...perfCounters }),
        hasVisibleLiveGuiContent,
        serializeLiveGuiDom,
        createMutationObserver,
        getObserverCount: () => mutationObservers.size,
        getListenerCount: () => listeners.size,
    };
}

