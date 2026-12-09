// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt

    function parseInlineStyleDecls(raw) {
        const out = {};
        if (!raw) return out;
        for (const decl of String(raw).split(';')) {
            const idx = decl.indexOf(':');
            if (idx <= 0) continue;
            const k = decl.slice(0, idx).trim().toLowerCase();
            const v = decl.slice(idx + 1).trim();
            if (k) out[k] = v;
        }
        return out;
    }

    function evalCssExpr(expr, pctBase) {
        if (!expr) return null;
        let s = String(expr).trim();
        if (!s || s === 'auto' || s === 'none' || s === 'normal') return null;
        s = s.replace(/env\([^)]*\)/gi, '0px');
        if (/^calc\(/i.test(s) && s.endsWith(')')) {
            s = s.slice(5, -1);
        }
        let pos = 0;
        const skipWs = () => {
            while (pos < s.length && /\s/.test(s[pos])) pos += 1;
        };
        const parsePrimary = () => {
            skipWs();
            if (pos >= s.length) return NaN;
            if (s[pos] === '(') {
                pos += 1;
                const val = parseAddSub();
                skipWs();
                if (s[pos] === ')') pos += 1;
                return val;
            }
            if (s[pos] === '+' || s[pos] === '-') {
                const sign = s[pos] === '-' ? -1 : 1;
                pos += 1;
                return sign * parsePrimary();
            }
            const m = s.slice(pos).match(/^(\d+(?:\.\d+)?|\.\d+)(px|%)?/i);
            if (!m) return NaN;
            pos += m[0].length;
            const num = Number(m[1]);
            const unit = (m[2] || '').toLowerCase();
            if (unit === '%') return (pctBase * num) / 100;
            return num;
        };
        const parseMulDiv = () => {
            let left = parsePrimary();
            while (pos < s.length) {
                skipWs();
                const ch = s[pos];
                if (ch !== '*' && ch !== '/') break;
                pos += 1;
                const right = parsePrimary();
                left = ch === '*' ? left * right : (right === 0 ? NaN : left / right);
            }
            return left;
        };
        const parseAddSub = () => {
            let left = parseMulDiv();
            while (pos < s.length) {
                skipWs();
                const ch = s[pos];
                if (ch !== '+' && ch !== '-') break;
                pos += 1;
                const right = parseMulDiv();
                left = ch === '+' ? left + right : left - right;
            }
            return left;
        };
        const res = parseAddSub();
        skipWs();
        if (pos !== s.length || !Number.isFinite(res)) return null;
        return res;
    }

    function parsePxFour(raw) {
        const out = [0, 0, 0, 0];
        if (!raw) return out;
        const parts = String(raw).trim().split(/\s+/).map((p) => evalCssExpr(p, 0));
        if (parts.some((v) => v === null)) return out;
        if (parts.length === 1) return [parts[0], parts[0], parts[0], parts[0]];
        if (parts.length === 2) return [parts[0], parts[1], parts[0], parts[1]];
        if (parts.length === 3) return [parts[0], parts[1], parts[2], parts[1]];
        return [parts[0], parts[1], parts[2], parts[3]];
    }

    function parseBorderWidthPx(val) {
        if (!val) return 0;
        const s = String(val).trim().toLowerCase();
        if (s === '0' || s === 'none' || s.startsWith('0 ')) return 0;
        const m = s.match(/(\d+(?:\.\d+)?)px/);
        return m ? Number(m[1]) : 0;
    }

    function parseBoxEdges(st) {
        const pad = parsePxFour(st.padding);
        const pt = evalCssExpr(st['padding-top'], 0);
        const pr = evalCssExpr(st['padding-right'], 0);
        const pb = evalCssExpr(st['padding-bottom'], 0);
        const pl = evalCssExpr(st['padding-left'], 0);
        const bAll = parseBorderWidthPx(st.border ?? st['border-width']);
        const bt = st['border-top'] !== undefined ? parseBorderWidthPx(st['border-top']) : bAll;
        const br = st['border-right'] !== undefined ? parseBorderWidthPx(st['border-right']) : bAll;
        const bb = st['border-bottom'] !== undefined ? parseBorderWidthPx(st['border-bottom']) : bAll;
        const bl = st['border-left'] !== undefined ? parseBorderWidthPx(st['border-left']) : bAll;
        return {
            top: (pt ?? pad[0]) + bt,
            right: (pr ?? pad[1]) + br,
            bottom: (pb ?? pad[2]) + bb,
            left: (pl ?? pad[3]) + bl,
        };
    }

    function readElStyleDecls(el) {
        const raw = (el.attributes && el.attributes.get('style')) || el._styleRaw || '';
        const out = parseInlineStyleDecls(raw);
        if (el._styleMap) {
            for (const [k, v] of Object.entries(el._styleMap)) {
                if (v !== undefined && v !== null && v !== '') {
                    out[String(k).toLowerCase()] = String(v);
                }
            }
        }
        return out;
    }

    function estimateChildBoxSize(el, depth = 0) {
        if (!el || el.nodeType !== 1) return { w: 0, h: 0 };
        const st = readElStyleDecls(el);
        const wExp = evalCssExpr(st.width, 0);
        const hExp = evalCssExpr(st.height, 0);
        if (wExp !== null && hExp !== null) {
            return { w: Math.max(0, wExp), h: Math.max(0, hExp) };
        }
        const edges = parseBoxEdges(st);
        const kids = el.children || [];
        if (depth < 2 && kids.length > 0 && String(st.display || '').includes('flex')) {
            const isCol = String(st['flex-direction'] || '').toLowerCase() === 'column';
            const gap = evalCssExpr(st.gap, 0) ?? 0;
            let sumW = 0;
            let sumH = 0;
            let maxW = 0;
            let maxH = 0;
            for (const ch of kids) {
                const sz = estimateChildBoxSize(ch, depth + 1);
                sumW += sz.w;
                sumH += sz.h;
                if (sz.w > maxW) maxW = sz.w;
                if (sz.h > maxH) maxH = sz.h;
            }
            const gTotal = Math.max(0, kids.length - 1) * gap;
            return {
                w: wExp ?? ((isCol ? maxW : sumW + gTotal) + edges.left + edges.right),
                h: hExp ?? ((isCol ? sumH + gTotal : maxH) + edges.top + edges.bottom),
            };
        }
        const txt = String(el.textContent || '').trim();
        const fontPx = evalCssExpr(st['font-size'], 0) ?? 12;
        const estTextW = txt ? Math.min(180, Math.max(14, txt.length * (fontPx * 0.75))) : 16;
        const estTextH = Math.max(14, Math.round(fontPx * 1.2));
        return {
            w: wExp ?? (estTextW + edges.left + edges.right),
            h: hExp ?? (estTextH + edges.top + edges.bottom),
        };
    }

    function parseTranslateOffset(transformStr, elW, elH) {
        let tx = 0;
        let ty = 0;
        if (!transformStr) return { tx, ty };
        const m = String(transformStr).match(/translate(?:3d)?\(([^)]+)\)/i);
        if (!m) return { tx, ty };
        const parts = m[1].split(',').map((p) => p.trim());
        if (parts[0]) {
            const vx = evalCssExpr(parts[0], elW);
            if (vx !== null) tx = vx;
        }
        if (parts[1]) {
            const vy = evalCssExpr(parts[1], elH);
            if (vy !== null) ty = vy;
        }
        return { tx, ty };
    }

    function estimateElementRect(el, vpRect) {
        const st = readElStyleDecls(el);
        if (!Object.keys(st).length) return null;
        const pos = String(st.position || '').toLowerCase();
        const vpW = (vpRect && Number(vpRect.width)) || 1024;
        const vpH = (vpRect && Number(vpRect.height)) || 900;
        const wExp = evalCssExpr(st.width, vpW);
        const hExp = evalCssExpr(st.height, vpH);
        const isFixed = pos === 'fixed';
        if (!isFixed && wExp === null && hExp === null) return null;
        let w = wExp;
        let h = hExp;
        if (w === null || h === null) {
            const sz = estimateChildBoxSize(el, 0);
            if (w === null) w = sz.w || el._rect.width;
            if (h === null) h = sz.h || el._rect.height;
        }
        const { tx, ty } = parseTranslateOffset(st.transform, w, h);
        let left = evalCssExpr(st.left, vpW);
        if (left === null) {
            const right = evalCssExpr(st.right, vpW);
            left = right !== null ? vpW - right - w : el._rect.left;
        }
        let top = evalCssExpr(st.top, vpH);
        if (top === null) {
            const bottom = evalCssExpr(st.bottom, vpH);
            top = bottom !== null ? vpH - bottom - h : el._rect.top;
        }
        left = Math.round((left + tx) * 100) / 100;
        top = Math.round((top + ty) * 100) / 100;
        w = Math.round(Math.max(0, w) * 100) / 100;
        h = Math.round(Math.max(0, h) * 100) / 100;
        return { top, left, right: left + w, bottom: top + h, width: w, height: h };
    }

    const documentElement = new MockElement('html');
    documentElement._rect = { top: 0, left: 0, right: 1024, bottom: 900, width: 1024, height: 900 };
    documentElement._hasExplicitRect = true;
    indexElementSelf(documentElement);

    const head = new MockElement('head');
    const body = new MockElement('body');
    body._rect = { top: 0, left: 0, right: 1024, bottom: 900, width: 1024, height: 900 };
    body._hasExplicitRect = true;
    const chatScreen = new MockElement('div');
    chatScreen.className = 'default-chat-screen rs-chat-surface';
    chatScreen._rect = { top: 0, left: 0, right: 1024, bottom: 900, width: 1024, height: 900 };
    chatScreen._hasExplicitRect = true;
    // A plugin's own iframe document (RisuAI API v3 `document`) has no chat screen;
    // only the RisuAI root document (getRootDocument) hosts `.default-chat-screen`.
    if (withChatScreen) body.appendChild(chatScreen);

    documentElement.appendChild(head);
    documentElement.appendChild(body);

    async function dispatchDocListeners(type, eventObj, syncEventObj, { phase = 'bubble' } = {}) {
        const list = [...listeners.values()].filter((v) => {
            if (v.ev !== type) return false;
            if (phase === 'capture') return Boolean(v.capture);
            if (phase === 'bubble') return !v.capture;
            return true;
        });
        for (const rec of list) {
            if (rec.once) listeners.delete(rec.id);
            const evArg = rec.sync && syncEventObj ? syncEventObj : eventObj;
            if (rec.sync) {
                const ts0 = Date.now();
                try {
                    const ret = rec.fn(evArg);
                    if (ret && typeof ret.then === 'function') {
                        ret.catch((err) => {
                            console.error('[PluginDom] doc async listener error:', err && err.message ? err.message : String(err));
                        });
                    }
                } catch (err) {
                    console.error('[PluginDom] doc listener error:', err && err.message ? err.message : String(err));
                }
                perfCounters.syncListenerMs += (Date.now() - ts0);
            } else {
                const ta0 = Date.now();
                try {
                    await Promise.race([
                        Promise.resolve(rec.fn(evArg)),
                        new Promise((r) => setTimeout(r, 2500)),
                    ]);
                } catch (err) {
                    console.error('[PluginDom] doc listener error:', err && err.message ? err.message : String(err));
                }
                perfCounters.asyncListenerMs += (Date.now() - ta0);
            }
            if (evArg && evArg.immediatePropagationStopped) break;
        }
    }

    function createSyntheticEventPair(type, rawTarget, extraFields = {}, { bubbles = true } = {}) {
        const wrappedTarget = wrapSafeElement(rawTarget) || rawTarget;
        const evState = {
            defaultPrevented: false,
            propagationStopped: false,
            immediatePropagationStopped: false,
            currentAsync: wrappedTarget,
            currentSync: rawTarget,
        };
        const buildComposedPath = (forAsync) => {
            const p = [];
            let cur = rawTarget;
            while (cur && cur.nodeType === 1) {
                p.push(forAsync ? (wrapSafeElement(cur) || cur) : cur);
                cur = cur.parentElement;
            }
            p.push(forAsync ? doc : syncDoc);
            return p;
        };
        const makeView = (target, forAsync) => ({
            type,
            bubbles,
            cancelable: true,
            composed: true,
            ...extraFields,
            target,
            get currentTarget() { return forAsync ? evState.currentAsync : evState.currentSync; },
            set currentTarget(v) {
                const raw = unwrapEl(v);
                if (forAsync) evState.currentAsync = v;
                else evState.currentSync = raw || v;
            },
            composedPath() { return buildComposedPath(forAsync); },
            get defaultPrevented() { return evState.defaultPrevented; },
            get propagationStopped() { return evState.propagationStopped; },
            get immediatePropagationStopped() { return evState.immediatePropagationStopped; },
            preventDefault() { evState.defaultPrevented = true; },
            stopPropagation() { evState.propagationStopped = true; },
            stopImmediatePropagation() { evState.propagationStopped = true; evState.immediatePropagationStopped = true; },
        });
        return {
            asyncEv: makeView(wrappedTarget, true),
            syncEv: makeView(rawTarget, false),
            state: evState,
            setCurrentTarget(node, isDoc = false) {
                if (isDoc) {
                    evState.currentAsync = doc;
                    evState.currentSync = syncDoc;
                } else {
                    const raw = unwrapEl(node);
                    evState.currentSync = raw;
                    evState.currentAsync = wrapSafeElement(raw) || raw;
                }
            },
        };
    }

    async function dispatchPathEvent(rawTarget, type, extraFields = {}, { bubbles = true } = {}) {
        const pair = createSyntheticEventPair(type, rawTarget, extraFields, { bubbles });
        const ancestors = [];
        let p = rawTarget ? rawTarget.parentElement : null;
        while (p && p.nodeType === 1) {
            ancestors.push(p);
            p = p.parentElement;
        }
        // 1) Capture phase: document -> html -> ... -> parent
        pair.setCurrentTarget(null, true);
        await dispatchDocListeners(type, pair.asyncEv, pair.syncEv, { phase: 'capture' });
        for (let i = ancestors.length - 1; i >= 0 && !pair.state.propagationStopped; i -= 1) {
            const anc = ancestors[i];
            pair.setCurrentTarget(anc, false);
            if (typeof anc.dispatchEvent === 'function') {
                await anc.dispatchEvent(pair.asyncEv, pair.syncEv, { phase: 'capture' });
            }
        }
        // 2) Target phase
        if (rawTarget && !pair.state.propagationStopped && typeof rawTarget.dispatchEvent === 'function') {
            pair.setCurrentTarget(rawTarget, false);
            await rawTarget.dispatchEvent(pair.asyncEv, pair.syncEv, { phase: 'target' });
        }
        // 3) Bubble phase: parent -> ... -> html -> document
        if (bubbles && !pair.state.propagationStopped) {
            for (let i = 0; i < ancestors.length && !pair.state.propagationStopped; i += 1) {
                const anc = ancestors[i];
                pair.setCurrentTarget(anc, false);
                if (typeof anc.dispatchEvent === 'function') {
                    await anc.dispatchEvent(pair.asyncEv, pair.syncEv, { phase: 'bubble' });
                }
            }
            if (!pair.state.propagationStopped) {
                pair.setCurrentTarget(null, true);
                await dispatchDocListeners(type, pair.asyncEv, pair.syncEv, { phase: 'bubble' });
            }
        }
        return pair;
    }

    function updateRadioGroupState(radioEl) {
        if (!radioEl || radioEl.tagName !== 'INPUT') return;
        const name = String(radioEl.getAttribute('name') || '');
        if (!name) return;
        const scope = (typeof radioEl.closest === 'function' && radioEl.closest('form')) || documentElement;
        const allInputs = collectMatchingElements(scope, 'input');
        for (const peer of allInputs) {
            if (peer === radioEl) continue;
            if (String(peer.getAttribute('type') || '').toLowerCase() === 'radio' && String(peer.getAttribute('name') || '') === name) {
                peer.checked = false;
                peer.removeAttribute('checked');
            }
        }
    }

    function resolveLabelControl(labelEl) {
        if (!labelEl || labelEl.tagName !== 'LABEL') return null;
        const forId = labelEl.getAttribute('for');
        if (forId) {
            return findElementById(documentElement, forId);
        }
        return collectMatchingElements(labelEl, 'input, select, textarea, button', true)[0] || null;
    }

    async function dispatchSurfaceClick(targetEl, x = 24, y = 24) {
        const rawTarget = unwrapEl(targetEl);
        const isolateRect = Boolean(
            rawTarget
            && rawTarget.nodeType === 1
            && rawTarget !== chatScreen
            && rawTarget !== body
            && rawTarget !== documentElement
        );
        const savedRect = isolateRect && rawTarget._rect ? { ...rawTarget._rect } : null;
        const savedExplicitRect = isolateRect ? Boolean(rawTarget._hasExplicitRect) : false;
        if (isolateRect) {
            rawTarget._rect = { top: 14000, left: 400, right: 448, bottom: 14048, width: 48, height: 48 };
            rawTarget._hasExplicitRect = true;
        }
        let clickX = isolateRect ? 424 : Number(x);
        let clickY = isolateRect ? 14024 : Number(y);
        if (!isolateRect && rawTarget && typeof rawTarget.getBoundingClientRect === 'function') {
            const rect = await rawTarget.getBoundingClientRect();
            if (rect && rect.width > 0 && rect.height > 0) {
                const inside = Number.isFinite(clickX) && Number.isFinite(clickY)
                    && clickX >= rect.left && clickX <= rect.right
                    && clickY >= rect.top && clickY <= rect.bottom;
                if (!inside) {
                    clickX = rect.left + Math.max(2, Math.floor(rect.width / 2));
                    clickY = rect.top + Math.max(2, Math.floor(rect.height / 2));
                }
            }
        }
        if (!Number.isFinite(clickX)) clickX = 24;
        if (!Number.isFinite(clickY)) clickY = 24;

        activePressEl = rawTarget || null;
        hoverEl = rawTarget || null;
        focusedEl = rawTarget || null;
        try {
            let clickDefaultPrevented = false;
            const mouseExtra = (type) => ({
                clientX: clickX,
                clientY: clickY,
                pageX: clickX,
                pageY: clickY,
                button: 0,
                buttons: type === 'mousedown' ? 1 : 0,
            });
            for (const type of ['mouseover', 'mouseenter', 'pointerdown', 'mousedown', 'pointerup', 'mouseup', 'click']) {
                const pair = await dispatchPathEvent(rawTarget, type, mouseExtra(type), { bubbles: type !== 'mouseenter' });
                if (type === 'click' && pair.state.defaultPrevented) {
                    clickDefaultPrevented = true;
                }
            }
            if (!clickDefaultPrevented && rawTarget) {
                const summaryEl = typeof rawTarget.closest === 'function' ? rawTarget.closest('summary') : null;
                if (summaryEl && summaryEl.parentElement && summaryEl.parentElement.tagName === 'DETAILS') {
                    const det = summaryEl.parentElement;
                    if (det.hasAttribute('open')) det.removeAttribute('open');
                    else det.setAttribute('open', '');
                } else if (rawTarget.tagName === 'INPUT' && !rawTarget.disabled && !rawTarget.hasAttribute('disabled')) {
                    const typ = String(rawTarget.getAttribute('type') || 'text').toLowerCase();
                    if (typ === 'checkbox') {
                        const nextChecked = !rawTarget.checked;
                        rawTarget.checked = nextChecked;
                        if (nextChecked) rawTarget.setAttribute('checked', '');
                        else rawTarget.removeAttribute('checked');
                        await dispatchPathEvent(rawTarget, 'input', {}, { bubbles: true });
                        await dispatchPathEvent(rawTarget, 'change', {}, { bubbles: true });
                    } else if (typ === 'radio') {
                        updateRadioGroupState(rawTarget);
                        rawTarget.checked = true;
                        rawTarget.setAttribute('checked', '');
                        await dispatchPathEvent(rawTarget, 'input', {}, { bubbles: true });
                        await dispatchPathEvent(rawTarget, 'change', {}, { bubbles: true });
                    } else if (typ === 'file') {
                        requestFilePick(rawTarget);
                    }
                } else if (typeof rawTarget.closest === 'function') {
                    const labelEl = rawTarget.closest('label');
                    const ownControl = rawTarget.closest('input, select, textarea, button, a, summary');
                    if (labelEl && (!ownControl || !labelEl.contains(ownControl))) {
                        const ctl = resolveLabelControl(labelEl);
                        const ctlTag = ctl && ctl.tagName;
                        if (ctl && ctl !== rawTarget && (ctlTag === 'INPUT' || ctlTag === 'SELECT' || ctlTag === 'TEXTAREA' || ctlTag === 'BUTTON') && !ctl.disabled && !ctl.hasAttribute('disabled')) {
                            await dispatchSurfaceClick(ctl, clickX, clickY);
                        }
                    }
                }
                // <a download href="blob:…"> (e.g. "save backup as JSON"): the browser would save it.
                const downloadAnchor = typeof rawTarget.closest === 'function' ? rawTarget.closest('a') : null;
                if (downloadAnchor && downloadAnchor.hasAttribute('download')) {
                    const href = String(downloadAnchor.getAttribute('href') || '').trim();
                    if (href) {
                        emitDefaultAction({ kind: 'download', href, filename: String(downloadAnchor.getAttribute('download') || '') });
                    }
                }
            }
            await new Promise((r) => setTimeout(r, 0));
            return true;
        } finally {
            activePressEl = null;
            if (isolateRect && savedRect) {
                rawTarget._rect = savedRect;
                rawTarget._hasExplicitRect = savedExplicitRect;
            }
        }
    }

    /**
     * Replays a finished pointer drag on `targetEl`: pointerdown/mousedown at the start,
     * a few pointermove/mousemove steps, then pointerup/mouseup at the end (no click).
     * Moves are dispatched on the target and bubble to the document, which is where drag
     * implementations usually listen while a drag is in progress.
     */
    async function dispatchPointerDrag(targetEl, { startX = 0, startY = 0, endX = 0, endY = 0, steps = 4 } = {}) {
        const rawTarget = unwrapEl(targetEl);
        if (!rawTarget || rawTarget.nodeType !== 1) return false;
        const sx = Number(startX) || 0;
        const sy = Number(startY) || 0;
        const ex = Number(endX) || 0;
        const ey = Number(endY) || 0;
        const fields = (x, y, buttons) => ({
            clientX: x, clientY: y, pageX: x, pageY: y, screenX: x, screenY: y,
            button: 0, buttons, pointerId: 1, pointerType: 'mouse', isPrimary: true,
        });
        activePressEl = rawTarget;
        hoverEl = rawTarget;
        try {
            await dispatchPathEvent(rawTarget, 'pointerdown', fields(sx, sy, 1), { bubbles: true });
            await dispatchPathEvent(rawTarget, 'mousedown', fields(sx, sy, 1), { bubbles: true });
            const n = Math.max(1, Math.min(12, Math.floor(Number(steps) || 4)));
            for (let i = 1; i <= n; i += 1) {
                const x = Math.round(sx + ((ex - sx) * i) / n);
                const y = Math.round(sy + ((ey - sy) * i) / n);
                await dispatchPathEvent(rawTarget, 'pointermove', fields(x, y, 1), { bubbles: true });
                await dispatchPathEvent(rawTarget, 'mousemove', fields(x, y, 1), { bubbles: true });
            }
            await dispatchPathEvent(rawTarget, 'pointerup', fields(ex, ey, 0), { bubbles: true });
            await dispatchPathEvent(rawTarget, 'mouseup', fields(ex, ey, 0), { bubbles: true });
            await new Promise((r) => setTimeout(r, 0));
            return true;
        } finally {
            activePressEl = null;
        }
    }

    // The remote client's viewport, so plugins that clamp floating widgets to the visible
    // area (body.getBoundingClientRect()) do so against the phone/browser actually used.
    function setViewportSize(width, height) {
        const w = Math.round(Number(width));
        const h = Math.round(Number(height));
        if (!(w >= 200 && w <= 8192 && h >= 200 && h <= 8192)) return;
        const rect = { top: 0, left: 0, right: w, bottom: h, width: w, height: h };
        documentElement._rect = { ...rect };
        documentElement._hasExplicitRect = true;
        body._rect = { ...rect };
        body._hasExplicitRect = true;
    }

    async function dispatchKeyboard(targetEl, type = 'keydown', init = {}) {
        const rawTarget = unwrapEl(targetEl) || focusedEl || body;
        const evType = type === 'keyup' ? 'keyup' : 'keydown';
        const fields = {
            key: String((init && init.key) || ''),
            code: String((init && init.code) || ''),
            altKey: Boolean(init && init.altKey),
            ctrlKey: Boolean(init && init.ctrlKey),
            metaKey: Boolean(init && init.metaKey),
            shiftKey: Boolean(init && init.shiftKey),
            repeat: Boolean(init && init.repeat),
            isComposing: false,
        };
        const pair = await dispatchPathEvent(rawTarget, evType, fields, { bubbles: true });
        await new Promise((r) => setTimeout(r, 0));
        return { defaultPrevented: Boolean(pair && pair.state && pair.state.defaultPrevented) };
    }

    async function dispatchElementInput(targetEl, { value, checked, eventType = 'input', fireClick = false } = {}) {
        const rawTarget = unwrapEl(targetEl);
        if (!rawTarget || rawTarget.nodeType !== 1) return false;
        focusedEl = rawTarget;
        if (fireClick) {
            await dispatchPathEvent(rawTarget, 'click', { clientX: 24, clientY: 24, pageX: 24, pageY: 24, button: 0, buttons: 0 }, { bubbles: true });
        }
        if (value !== undefined) {
            rawTarget.value = String(value);
            if (rawTarget.tagName === 'INPUT') {
                setDirectAttr(rawTarget, 'value', String(value));
            }
        }
        if (typeof checked === 'boolean') {
            if (checked && rawTarget.tagName === 'INPUT' && String(rawTarget.getAttribute('type') || '').toLowerCase() === 'radio') {
                updateRadioGroupState(rawTarget);
            }
            rawTarget.checked = checked;
            setDirectAttr(rawTarget, 'checked', checked ? '' : null);
        }
        const evName = eventType === 'change' ? 'change' : 'input';
        if (evName === 'change') {
            await dispatchPathEvent(rawTarget, 'input', {}, { bubbles: true });
            await dispatchPathEvent(rawTarget, 'change', {}, { bubbles: true });
        } else {
            await dispatchPathEvent(rawTarget, 'input', {}, { bubbles: true });
        }
        await new Promise((r) => setTimeout(r, 0));
        return true;
    }

    // The user picked files for <input type="file"> in the remote viewer: set them on the
    // input and fire input + change like a browser does after the file dialog closes.
    async function dispatchFileSelection(targetEl, files = []) {
        const rawTarget = unwrapEl(targetEl);
        if (!rawTarget || rawTarget.nodeType !== 1 || rawTarget.tagName !== 'INPUT') return false;
        const list = Array.isArray(files) ? files : [];
        rawTarget.files = list;
        rawTarget._value = list.length ? `C:\\fakepath\\${String((list[0] && list[0].name) || '')}` : '';
        rawTarget._hasExplicitValue = true;
        focusedEl = rawTarget;
        await dispatchPathEvent(rawTarget, 'input', {}, { bubbles: true });
        await dispatchPathEvent(rawTarget, 'change', {}, { bubbles: true });
        await new Promise((r) => setTimeout(r, 0));
        return true;
    }
