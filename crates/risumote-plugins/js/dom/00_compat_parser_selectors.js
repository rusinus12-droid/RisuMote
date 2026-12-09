// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
// Pure-JS Headless Mock DOM & Overlay Inspector for RisuMote backend plugin VM
// Zero Node.js dependencies; executes directly inside QuickJS-NG.

function attrNameToDatasetKey(attrName) {
    return String(attrName || '')
        .replace(/^data-/i, '')
        .replace(/-([a-z])/g, (_, ch) => ch.toUpperCase());
}

function parseAttributesFromHtml(html) {
    const attrs = new Map();
    const s = String(html || '').trim();
    const openMatch = s.match(/^<([a-zA-Z0-9_-]+)([\s\S]*?)(?:\/?>|$)/);
    if (!openMatch) return { tagName: 'button', attrs };
    const tagName = openMatch[1].toLowerCase();
    const rawAttrStr = openMatch[2] || '';
    const rx = /([a-zA-Z0-9_:-]+)(?:\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s"'=<>`]+)))?/g;
    let m;
    while ((m = rx.exec(rawAttrStr)) !== null) {
        const k = m[1];
        const v = m[2] !== undefined ? m[2] : (m[3] !== undefined ? m[3] : (m[4] !== undefined ? m[4] : ''));
        attrs.set(k, v);
    }
    return { tagName, attrs };
}

// onDefaultAction({ kind: 'download', href, filename } | { kind: 'filePick', element, accept, multiple }):
// browser default actions a headless DOM cannot perform itself (saving a download link,
// opening the file picker). The adapter forwards them to the remote viewer.
function createHeadlessMockDom({ onToastText = null, onChatSurfaceMutated = null, withChatScreen = true, onDefaultAction = null } = {}) {
    const VOID_HTML_TAGS = new Set([
        'area', 'base', 'br', 'col', 'embed', 'hr', 'img', 'input',
        'link', 'meta', 'param', 'source', 'track', 'wbr',
    ]);
    const RAW_TEXT_TAGS = new Set(['style', 'script', 'textarea']);
    const SAFE_HTML_TAG_RE = /^[a-z][a-z0-9-]*$/;
    const SAFE_HTML_ATTR_RE = /^[a-zA-Z_:][a-zA-Z0-9_.:-]*$/;
    const UNSAFE_HTML_URL_RE = /^(?:javascript|vbscript):|^data:text\/html/i;
    const RAW_MOCK_EL = Symbol('rawMockEl');
    const safeWrapperCache = new WeakMap();
    const unwrapEl = (v) => (v && typeof v === 'object' && v[RAW_MOCK_EL] ? v[RAW_MOCK_EL] : v);
    const mutationObservers = new Set();
    let activePressEl = null;
    let hoverEl = null;
    let focusedEl = null;
    let suppressSurfaceMutationNotify = false;
    let pendingChildMutationTargets = new Set();
    let childMutationFlushScheduled = false;
    let surfaceMutationFlushScheduled = false;
    let domMutationSeq = 0;
    let parsingHtmlDepth = 0;
    const bumpDomMutation = () => { domMutationSeq += 1; };
    const emitDefaultAction = (req) => {
        if (typeof onDefaultAction !== 'function') return;
        try { onDefaultAction(req); } catch (err) {
            console.warn('[PluginDom] default action handler failed:', err && err.message ? err.message : String(err));
        }
    };
    const requestFilePick = (el) => {
        if (!el || el.disabled || el.hasAttribute('disabled')) return;
        emitDefaultAction({
            kind: 'filePick',
            element: el,
            accept: String(el.getAttribute('accept') || ''),
            multiple: el.hasAttribute('multiple'),
        });
    };
    const perfCounters = { qs: 0, qsa: 0, getById: 0, parse: 0, syncListenerMs: 0, asyncListenerMs: 0 };
    const idIndex = new Map();
    const classIndex = new Map();
    const attrNameIndex = new Map();
    const attrValIndex = new Map();
    const tagIndex = new Map();
    const EMPTY_BUCKET = new Set();
    let connectedElementCount = 0;
    let treeStructureSeq = 0;
    let docOrderSeq = -1;

    function addIndexBucket(map, key, el) {
        let bucket = map.get(key);
        if (!bucket) {
            bucket = new Set();
            map.set(key, bucket);
        }
        bucket.add(el);
    }

    function delIndexBucket(map, key, el) {
        const bucket = map.get(key);
        if (bucket) {
            bucket.delete(el);
            if (bucket.size === 0) map.delete(key);
        }
    }

    function updateIdIndex(el, prevId, nextId) {
        if (!el || !el._isConnectedFast) return;
        if (prevId && prevId !== nextId) {
            delIndexBucket(idIndex, prevId, el);
        }
        if (nextId && nextId !== prevId) {
            addIndexBucket(idIndex, nextId, el);
        }
    }

    function indexClassTokens(el, classStr, add) {
        if (!classStr) return;
        const tokens = String(classStr).split(/\s+/);
        for (let i = 0; i < tokens.length; i += 1) {
            const t = tokens[i];
            if (!t) continue;
            if (add) addIndexBucket(classIndex, t, el);
            else delIndexBucket(classIndex, t, el);
        }
    }

    function updateClassIndex(el, prevCls, nextCls) {
        if (!el || !el._isConnectedFast || prevCls === nextCls) return;
        if (prevCls) indexClassTokens(el, prevCls, false);
        if (nextCls) indexClassTokens(el, nextCls, true);
    }

    function syncAttrBucket(el, key, prevVal, nextVal) {
        if (!el || !el._isConnectedFast) return;
        const low = String(key || '').toLowerCase();
        if (!low) return;
        if (prevVal !== null && prevVal !== undefined) {
            if (nextVal === null || nextVal === undefined) {
                delIndexBucket(attrNameIndex, low, el);
                delIndexBucket(attrValIndex, `${low}\0${prevVal}`, el);
            } else if (prevVal !== nextVal) {
                delIndexBucket(attrValIndex, `${low}\0${prevVal}`, el);
                addIndexBucket(attrValIndex, `${low}\0${nextVal}`, el);
            }
        } else if (nextVal !== null && nextVal !== undefined) {
            addIndexBucket(attrNameIndex, low, el);
            addIndexBucket(attrValIndex, `${low}\0${nextVal}`, el);
        }
    }

    function setDirectAttr(el, key, val) {
        const had = el.attributes.has(key);
        const prev = had ? el.attributes.get(key) : null;
        if (val === null || val === undefined) {
            if (had) {
                el.attributes.delete(key);
                syncAttrBucket(el, key, prev, null);
            }
        } else {
            const s = String(val);
            el.attributes.set(key, s);
            if (!had || prev !== s) {
                syncAttrBucket(el, key, had ? prev : null, s);
            }
        }
    }

    function indexElementSelf(el) {
        if (!el || el.nodeType !== 1 || el._isConnectedFast) return;
        el._isConnectedFast = true;
        connectedElementCount += 1;
        addIndexBucket(tagIndex, el.tagName, el);
        if (el._id) addIndexBucket(idIndex, el._id, el);
        if (el._className) indexClassTokens(el, el._className, true);
        for (const [k, v] of el.attributes.entries()) {
            const low = String(k).toLowerCase();
            addIndexBucket(attrNameIndex, low, el);
            addIndexBucket(attrValIndex, `${low}\0${v}`, el);
        }
    }

    function unindexElementSelf(el) {
        if (!el || el.nodeType !== 1 || !el._isConnectedFast) return;
        el._isConnectedFast = false;
        el._docOrder = 0;
        connectedElementCount = Math.max(0, connectedElementCount - 1);
        delIndexBucket(tagIndex, el.tagName, el);
        if (el._id) delIndexBucket(idIndex, el._id, el);
        if (el._className) indexClassTokens(el, el._className, false);
        for (const [k, v] of el.attributes.entries()) {
            const low = String(k).toLowerCase();
            delIndexBucket(attrNameIndex, low, el);
            delIndexBucket(attrValIndex, `${low}\0${v}`, el);
        }
    }

    function indexSubtree(node) {
        if (!node || typeof node !== 'object') return;
        if (node.nodeType === 1) {
            indexElementSelf(node);
            if (node.tagName === 'TEMPLATE') return;
        } else if (node.nodeType === 3 || node.nodeType === 8) {
            node._isConnectedFast = true;
            return;
        }
        const list = node.childNodes;
        if (list && list.length) {
            for (let i = 0; i < list.length; i += 1) {
                indexSubtree(list[i]);
            }
        }
    }

    function unindexSubtree(node) {
        if (!node || typeof node !== 'object') return;
        if (node.nodeType === 1) {
            unindexElementSelf(node);
            if (node.tagName === 'TEMPLATE') return;
        } else if (node.nodeType === 3 || node.nodeType === 8) {
            node._isConnectedFast = false;
            return;
        }
        const list = node.childNodes;
        if (list && list.length) {
            for (let i = 0; i < list.length; i += 1) {
                unindexSubtree(list[i]);
            }
        }
    }

    function ensureDocOrder() {
        if (docOrderSeq === treeStructureSeq) return;
        let ord = 0;
        const stack = [documentElement];
        while (stack.length > 0) {
            const n = stack.pop();
            if (!n || n.nodeType !== 1) continue;
            n._docOrder = ++ord;
            if (n.tagName === 'TEMPLATE') continue;
            const list = n.childNodes;
            for (let i = list.length - 1; i >= 0; i -= 1) {
                const c = list[i];
                if (c && c.nodeType === 1) stack.push(c);
            }
        }
        docOrderSeq = treeStructureSeq;
    }

    function markChatRowBodyMutated(targetNode) {
        if (suppressSurfaceMutationNotify) return;
        let cur = unwrapEl(targetNode);
        while (cur && cur !== chatScreen && cur !== body && cur !== documentElement) {
            if (cur.classList && cur.classList.contains('x-risu-am-illustration-footer')) return;
            if (cur.classList && cur.classList.contains('risu-chat')) {
                cur._rsBodyMutated = true;
                return;
            }
            cur = cur.parentNode;
        }
    }

    function scheduleSurfaceMutationNotify(targetNode) {
        if (parsingHtmlDepth > 0 || suppressSurfaceMutationNotify || typeof onChatSurfaceMutated !== 'function') return;
        const raw = unwrapEl(targetNode);
        if (!raw || !chatScreen) return;
        if (raw !== chatScreen && (!raw.parentNode || !chatScreen.contains(raw))) return;
        markChatRowBodyMutated(raw);
        if (surfaceMutationFlushScheduled) return;
        surfaceMutationFlushScheduled = true;
        queueMicrotask(() => {
            surfaceMutationFlushScheduled = false;
            try { onChatSurfaceMutated(); } catch (_) {}
        });
    }

    function notifyChildListMutation(targetNode) {
        bumpDomMutation();
        const raw = unwrapEl(targetNode);
        if (raw && raw._isConnectedFast && raw.tagName !== 'TEMPLATE') {
            treeStructureSeq += 1;
        }
        if (parsingHtmlDepth > 0) return;
        if (!raw) return;
        markChatRowBodyMutated(raw);
        if (mutationObservers.size > 0) {
            pendingChildMutationTargets.add(raw);
            if (!childMutationFlushScheduled) {
                childMutationFlushScheduled = true;
                queueMicrotask(() => {
                    childMutationFlushScheduled = false;
                    const changed = Array.from(pendingChildMutationTargets);
                    pendingChildMutationTargets.clear();
                    if (!changed.length || !mutationObservers.size) return;
                    for (const obs of [...mutationObservers]) {
                        const recs = [];
                        for (const [obsNode, opts] of obs.targets.entries()) {
                            for (const t of changed) {
                                if (obsNode === t || (opts && opts.subtree && typeof obsNode.contains === 'function' && obsNode.contains(t))) {
                                    recs.push({ type: 'childList', target: wrapSafeElement(t) || t });
                                    break;
                                }
                            }
                        }
                        if (recs.length && typeof obs.cb === 'function') {
                            try { obs.cb(recs, obs.api); } catch (_) {}
                        }
                    }
                });
            }
        }
        scheduleSurfaceMutationNotify(raw);
    }

    const NAMED_HTML_ENTITIES = Object.freeze({
        amp: '&',
        lt: '<',
        gt: '>',
        quot: '"',
        apos: "'",
        nbsp: '\u00a0',
        rarr: '→',
        larr: '←',
        uarr: '↑',
        darr: '↓',
        harr: '↔',
        middot: '·',
        bull: '•',
        times: '×',
        check: '✓',
        mdash: '—',
        ndash: '–',
        hellip: '…',
        laquo: '«',
        raquo: '»',
        lsaquo: '‹',
        rsaquo: '›',
        lsquo: '‘',
        rsquo: '’',
        ldquo: '“',
        rdquo: '”',
        copy: '©',
        reg: '®',
        trade: '™',
        deg: '°',
        plusmn: '±',
        sect: '§',
        para: '¶',
        shy: '\u00ad',
        thinsp: '\u2009',
        ensp: '\u2002',
        emsp: '\u2003',
    });

    function decodeHtmlEntities(str) {
        return String(str ?? '').replace(/&(#x?[0-9a-fA-F]+|[a-zA-Z][a-zA-Z0-9]*);/g, (m, code) => {
            if (code === '#39') return "'";
            if (code.startsWith('#x') || code.startsWith('#X')) {
                const cp = parseInt(code.slice(2), 16);
                return Number.isFinite(cp) ? String.fromCodePoint(cp) : m;
            }
            if (code.startsWith('#')) {
                const cp = parseInt(code.slice(1), 10);
                return Number.isFinite(cp) ? String.fromCodePoint(cp) : m;
            }
            if (Object.prototype.hasOwnProperty.call(NAMED_HTML_ENTITIES, code)) {
                return NAMED_HTML_ENTITIES[code];
            }
            const low = code.toLowerCase();
            if (Object.prototype.hasOwnProperty.call(NAMED_HTML_ENTITIES, low)) {
                return NAMED_HTML_ENTITIES[low];
            }
            return m;
        });
    }

    function escapeHtmlAttr(v) {
        return String(v ?? '').replace(/&/g, '&amp;').replace(/"/g, '&quot;');
    }

    function escapeHtmlText(v) {
        return String(v ?? '').replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;');
    }

    function splitSelectorTopLevel(str, delimiter = ',') {
        const out = [];
        let start = 0;
        let pDepth = 0;
        let bDepth = 0;
        let quote = '';
        const text = String(str || '');
        for (let i = 0; i < text.length; i += 1) {
            const c = text[i];
            if (quote) {
                if (c === '\\') { i += 1; continue; }
                if (c === quote) quote = '';
                continue;
            }
            if (c === '"' || c === "'") { quote = c; continue; }
            if (c === '(') pDepth += 1;
            else if (c === ')' && pDepth > 0) pDepth -= 1;
            else if (c === '[') bDepth += 1;
            else if (c === ']' && bDepth > 0) bDepth -= 1;
            else if (c === delimiter && pDepth === 0 && bDepth === 0) {
                out.push(text.slice(start, i));
                start = i + 1;
            }
        }
        out.push(text.slice(start));
        return out;
    }

    function findBalancedClose(str, openIdx, openCh = '(', closeCh = ')') {
        let depth = 0;
        let quote = '';
        for (let i = openIdx; i < str.length; i += 1) {
            const c = str[i];
            if (quote) {
                if (c === '\\') { i += 1; continue; }
                if (c === quote) quote = '';
                continue;
            }
            if (c === '"' || c === "'") { quote = c; continue; }
            if (c === openCh) depth += 1;
            else if (c === closeCh) {
                depth -= 1;
                if (depth === 0) return i;
            }
        }
        return -1;
    }

    function tokenizeSelectorChain(chainStr) {
        const steps = [];
        let s = String(chainStr || '').trim();
        let nextComb = ' ';
        let i = 0;
        while (i < s.length) {
            while (i < s.length && /\s/.test(s[i])) i += 1;
            if (i >= s.length) break;
            if (s[i] === '>' || s[i] === '+' || s[i] === '~') {
                nextComb = s[i];
                i += 1;
                while (i < s.length && /\s/.test(s[i])) i += 1;
                if (i >= s.length) break;
            }
            const start = i;
            let pDepth = 0;
            let bDepth = 0;
            let quote = '';
            while (i < s.length) {
                const c = s[i];
                if (quote) {
                    if (c === '\\') { i += 2; continue; }
                    if (c === quote) quote = '';
                    i += 1;
                    continue;
                }
                if (c === '\\') { i += 2; continue; }
                if (c === '"' || c === "'") { quote = c; i += 1; continue; }
                if (c === '(') { pDepth += 1; i += 1; continue; }
                if (c === ')' && pDepth > 0) { pDepth -= 1; i += 1; continue; }
                if (c === '[') { bDepth += 1; i += 1; continue; }
                if (c === ']' && bDepth > 0) { bDepth -= 1; i += 1; continue; }
                if (pDepth === 0 && bDepth === 0 && (c === '>' || c === '+' || c === '~' || /\s/.test(c))) break;
                i += 1;
            }
            const part = s.slice(start, i).trim();
            if (part) {
                steps.push({ comb: nextComb, sel: part });
                nextComb = ' ';
            }
        }
        return steps;
    }

    function matchesNthExpression(idx1Based, exprRaw) {
        const expr = String(exprRaw || '').trim().toLowerCase().replace(/\s+/g, '');
        if (!expr || idx1Based < 1) return false;
        if (expr === 'odd') return idx1Based % 2 === 1;
        if (expr === 'even') return idx1Based % 2 === 0;
        if (/^[+-]?\d+$/.test(expr)) return idx1Based === parseInt(expr, 10);
        const m = expr.match(/^([+-]?\d*)n([+-]\d+)?$/);
        if (!m) return false;
        const aStr = m[1];
        const a = (aStr === '' || aStr === '+') ? 1 : (aStr === '-' ? -1 : parseInt(aStr, 10));
        const b = m[2] ? parseInt(m[2], 10) : 0;
        if (a === 0) return idx1Based === b;
        const diff = idx1Based - b;
        if (a > 0) return diff >= 0 && diff % a === 0;
        return diff <= 0 && diff % a === 0;
    }

    function getAttrCaseInsensitive(el, aName) {
        if (!el || !el.attributes) return null;
        if (el.attributes.has(aName)) return el.attributes.get(aName);
        if (el.namespaceURI !== 'http://www.w3.org/2000/svg') {
            const low = String(aName).toLowerCase();
            if (el.attributes.has(low)) return el.attributes.get(low);
            for (const [k, v] of el.attributes.entries()) {
                if (String(k).toLowerCase() === low) return v;
            }
        }
        return null;
    }

    function matchRelativeHas(anchorEl, hasSelectorList) {
        const chains = splitSelectorTopLevel(hasSelectorList, ',').map((s) => s.trim()).filter(Boolean);
        for (const rawChain of chains) {
            const trimmed = rawChain.trim();
            const steps = tokenizeSelectorChain(trimmed);
            if (!steps.length) continue;
            const candidates = [];
            const walkDesc = (node) => {
                for (const c of node.children || []) {
                    candidates.push(c);
                    walkDesc(c);
                }
            };
            walkDesc(anchorEl);
            for (const cand of candidates) {
                if (!matchSimpleSelector(cand, steps[steps.length - 1].sel, anchorEl)) continue;
                let cur = cand;
                let ok = true;
                for (let idx = steps.length - 1; idx >= 1; idx -= 1) {
                    const step = steps[idx];
                    const prevSel = steps[idx - 1].sel;
                    if (step.comb === '+') {
                        cur = cur.previousElementSibling;
                        if (!cur || cur === anchorEl || !anchorEl.contains(cur) || !matchSimpleSelector(cur, prevSel, anchorEl)) { ok = false; break; }
                    } else if (step.comb === '~') {
                        cur = cur.previousElementSibling;
                        while (cur && cur !== anchorEl && anchorEl.contains(cur) && !matchSimpleSelector(cur, prevSel, anchorEl)) {
                            cur = cur.previousElementSibling;
                        }
                        if (!cur || cur === anchorEl || !anchorEl.contains(cur)) { ok = false; break; }
                    } else if (step.comb === '>') {
                        cur = cur.parentElement;
                        if (!cur || !anchorEl.contains(cur) || !matchSimpleSelector(cur, prevSel, anchorEl)) { ok = false; break; }
                    } else {
                        cur = cur.parentElement;
                        while (cur && anchorEl.contains(cur) && !matchSimpleSelector(cur, prevSel, anchorEl)) {
                            cur = cur.parentElement;
                        }
                        if (!cur || !anchorEl.contains(cur)) { ok = false; break; }
                    }
                }
                if (!ok) continue;
                if (steps[0].comb === '>') {
                    if (cur.parentElement === anchorEl) return true;
                } else if (cur !== anchorEl && anchorEl.contains(cur)) {
                    return true;
                }
            }
        }
        return false;
    }

    function compileSimpleSelector(token) {
        const out = { tag: null, id: null, classes: null, attrs: null, pseudos: null, invalid: false };
        if (!token) { out.invalid = true; return out; }
        let rest = String(token).trim();
        if (!rest) { out.invalid = true; return out; }
        if (rest === '*') return out;

        if (rest.startsWith('*')) {
            rest = rest.slice(1);
        } else {
            const tagMatch = rest.match(/^([a-zA-Z0-9_-]+)/);
            if (tagMatch) {
                out.tag = tagMatch[1].toUpperCase();
                rest = rest.slice(tagMatch[1].length);
            }
        }

        while (rest.length > 0) {
            if (rest.startsWith('#')) {
                const m = rest.match(/^#((?:[a-zA-Z0-9_-]|\\.)+)/);
                if (!m) { out.invalid = true; return out; }
                const targetId = m[1].indexOf('\\') >= 0 ? m[1].replace(/\\(.)/g, '$1') : m[1];
                if (out.id !== null && out.id !== targetId) { out.invalid = true; return out; }
                out.id = targetId;
                rest = rest.slice(m[0].length);
            } else if (rest.startsWith('.')) {
                const m = rest.match(/^\.((?:[a-zA-Z0-9_-]|\\.)+)/);
                if (!m) { out.invalid = true; return out; }
                const targetCls = m[1].indexOf('\\') >= 0 ? m[1].replace(/\\(.)/g, '$1') : m[1];
                if (!out.classes) out.classes = [targetCls];
                else out.classes.push(targetCls);
                rest = rest.slice(m[0].length);
            } else if (rest.startsWith('[')) {
                const closeIdx = findBalancedClose(rest, 0, '[', ']');
                if (closeIdx < 0) { out.invalid = true; return out; }
                const expr = rest.slice(1, closeIdx);
                const m = expr.match(/^\s*([a-zA-Z0-9_:-]+)(?:\s*([*^$|~]?=)\s*(?:"([^"]*)"|'([^']*)'|([^\]\s]+))(?:\s+([iIsS]))?)?\s*$/);
                if (!m) { out.invalid = true; return out; }
                const aName = m[1];
                const op = m[2] || '';
                const rawExpected = m[3] !== undefined ? m[3] : (m[4] !== undefined ? m[4] : (m[5] !== undefined ? m[5].trim() : ''));
                const caseInsensitive = (m[6] || '').toLowerCase() === 'i';
                const attrSpec = {
                    name: aName,
                    op,
                    expected: caseInsensitive ? String(rawExpected).toLowerCase() : String(rawExpected),
                    caseInsensitive,
                };
                if (!out.attrs) out.attrs = [attrSpec];
                else out.attrs.push(attrSpec);
                rest = rest.slice(closeIdx + 1);
            } else if (rest.startsWith(':')) {
                const pm = rest.match(/^::?([a-zA-Z0-9_-]+)/);
                if (!pm) { out.invalid = true; return out; }
                const pName = pm[1].toLowerCase();
                let consumed = pm[0].length;
                let inner = null;
                if (rest[consumed] === '(') {
                    const closeIdx = findBalancedClose(rest, consumed, '(', ')');
                    if (closeIdx < 0) { out.invalid = true; return out; }
                    inner = rest.slice(consumed + 1, closeIdx);
                    consumed = closeIdx + 1;
                }
                rest = rest.slice(consumed);
                const pseudoSpec = { name: pName, inner };
                if (!out.pseudos) out.pseudos = [pseudoSpec];
                else out.pseudos.push(pseudoSpec);
            } else {
                out.invalid = true;
                return out;
            }
        }
        return out;
    }

    function matchCompiledSimple(el, tok, scopeRoot = null) {
        if (!el || el.nodeType !== 1 || !tok || tok.invalid) return false;
        if (tok.tag && el.tagName !== tok.tag) return false;
        if (tok.id !== null && el._id !== tok.id) return false;
        if (tok.classes) {
            for (let i = 0; i < tok.classes.length; i += 1) {
                if (!el._hasClassFast(tok.classes[i])) return false;
            }
        }
        if (tok.attrs) {
            for (let i = 0; i < tok.attrs.length; i += 1) {
                const spec = tok.attrs[i];
                const rawActual = getAttrCaseInsensitive(el, spec.name);
                if (rawActual === null) return false;
                const op = spec.op;
                if (!op) continue;
                const actual = spec.caseInsensitive ? String(rawActual).toLowerCase() : String(rawActual);
                const expected = spec.expected;
                if (op === '=' && actual !== expected) return false;
                if (op === '*=' && !actual.includes(expected)) return false;
                if (op === '^=' && !actual.startsWith(expected)) return false;
                if (op === '$=' && !actual.endsWith(expected)) return false;
                if (op === '~=' && !String(actual).split(/\s+/).includes(expected)) return false;
                if (op === '|=' && actual !== expected && !actual.startsWith(`${expected}-`)) return false;
            }
        }
        if (tok.pseudos) {
            for (let i = 0; i < tok.pseudos.length; i += 1) {
                const pName = tok.pseudos[i].name;
                const inner = tok.pseudos[i].inner;
                if (pName === 'scope') {
                    if (scopeRoot ? el !== scopeRoot : el !== documentElement) return false;
                } else if (pName === 'is' || pName === 'where') {
                    if (!inner || !matchesSelector(el, inner, scopeRoot)) return false;
                } else if (pName === 'not') {
                    if (!inner || matchesSelector(el, inner, scopeRoot)) return false;
                } else if (pName === 'has') {
                    if (!inner || !matchRelativeHas(el, inner)) return false;
                } else if (pName === 'active') {
                    if (!activePressEl || (el !== activePressEl && !el.contains(activePressEl))) return false;
                } else if (pName === 'hover') {
                    if (!hoverEl || (el !== hoverEl && !el.contains(hoverEl))) return false;
                } else if (pName === 'focus' || pName === 'focus-visible') {
                    if (el !== focusedEl) return false;
                } else if (pName === 'disabled') {
                    if (!el._disabled && !el.hasAttribute('disabled')) return false;
                } else if (pName === 'enabled') {
                    if (el._disabled || el.hasAttribute('disabled')) return false;
                } else if (pName === 'checked') {
                    if (!(el._checked || (el.tagName === 'OPTION' && el.selected))) return false;
                } else if (pName === 'empty') {
                    if ((el.childNodes || []).some((c) => c.nodeType === 1 || (c.nodeType === 3 && c.textContent))) return false;
                } else if (pName === 'first-child') {
                    const siblings = el.parentNode ? (el.parentNode.children || []) : [];
                    if (siblings[0] !== el) return false;
                } else if (pName === 'last-child') {
                    const siblings = el.parentNode ? (el.parentNode.children || []) : [];
                    if (siblings[siblings.length - 1] !== el) return false;
                } else if (pName === 'only-child') {
                    const siblings = el.parentNode ? (el.parentNode.children || []) : [];
                    if (siblings.length !== 1 || siblings[0] !== el) return false;
                } else if (pName === 'first-of-type') {
                    const siblings = el.parentNode ? (el.parentNode.children || []).filter((s) => s.tagName === el.tagName) : [];
                    if (siblings[0] !== el) return false;
                } else if (pName === 'last-of-type') {
                    const siblings = el.parentNode ? (el.parentNode.children || []).filter((s) => s.tagName === el.tagName) : [];
                    if (siblings[siblings.length - 1] !== el) return false;
                } else if (pName === 'nth-child') {
                    const siblings = el.parentNode ? (el.parentNode.children || []) : [];
                    const idx = siblings.indexOf(el);
                    if (idx < 0 || !matchesNthExpression(idx + 1, inner)) return false;
                } else if (pName === 'nth-of-type') {
                    const siblings = el.parentNode ? (el.parentNode.children || []).filter((s) => s.tagName === el.tagName) : [];
                    const idx = siblings.indexOf(el);
                    if (idx < 0 || !matchesNthExpression(idx + 1, inner)) return false;
                } else {
                    return false;
                }
            }
        }
        return true;
    }

    function matchSimpleSelector(el, token, scopeRoot = null) {
        return matchCompiledSimple(el, compileSimpleSelector(token), scopeRoot);
    }

    const parsedSelectorCache = new Map();

    function getParsedSelectorChains(selectorList) {
        const key = String(selectorList || '');
        if (!key) return [];
        let parsed = parsedSelectorCache.get(key);
        if (parsed) return parsed;
        parsed = splitSelectorTopLevel(key, ',')
            .map((s) => tokenizeSelectorChain(s.trim()).map((st) => ({
                comb: st.comb,
                sel: st.sel,
                compiled: compileSimpleSelector(st.sel),
            })))
            .filter((steps) => steps.length > 0);
        if (parsedSelectorCache.size >= 512) {
            const oldestKey = parsedSelectorCache.keys().next().value;
            if (oldestKey !== undefined) parsedSelectorCache.delete(oldestKey);
        }
        parsedSelectorCache.set(key, parsed);
        return parsed;
    }

    function matchParsedChain(el, steps, scopeRoot = null) {
        if (!steps || !steps.length) return false;
        if (!matchCompiledSimple(el, steps[steps.length - 1].compiled, scopeRoot)) return false;
        let cur = el;
        for (let i = steps.length - 1; i >= 1; i -= 1) {
            const step = steps[i];
            const parentCompiled = steps[i - 1].compiled;
            if (step.comb === '+') {
                cur = cur.previousElementSibling;
                if (!cur || !matchCompiledSimple(cur, parentCompiled, scopeRoot)) return false;
            } else if (step.comb === '~') {
                cur = cur.previousElementSibling;
                while (cur && !matchCompiledSimple(cur, parentCompiled, scopeRoot)) {
                    cur = cur.previousElementSibling;
                }
                if (!cur) return false;
            } else if (step.comb === '>') {
                cur = cur.parentElement;
                if (!cur || !matchCompiledSimple(cur, parentCompiled, scopeRoot)) return false;
            } else {
                cur = cur.parentElement;
                while (cur && !matchCompiledSimple(cur, parentCompiled, scopeRoot)) {
                    cur = cur.parentElement;
                }
                if (!cur) return false;
            }
        }
        return true;
    }

    function matchesSelector(el, selectorList, scopeRoot = null) {
        if (!selectorList) return false;
        const chains = getParsedSelectorChains(selectorList);
        for (let i = 0; i < chains.length; i += 1) {
            if (matchParsedChain(el, chains[i], scopeRoot)) return true;
        }
        return false;
    }

    function pickSmallestIndexBucket(tok) {
        if (!tok || tok.invalid) return EMPTY_BUCKET;
        let best = null;
        if (tok.id !== null) {
            if (!tok.id) return null;
            const b = idIndex.get(tok.id);
            if (!b || b.size === 0) return EMPTY_BUCKET;
            best = b;
            if (best.size <= 1) return best;
        }
        if (tok.attrs) {
            for (let i = 0; i < tok.attrs.length; i += 1) {
                const spec = tok.attrs[i];
                const low = String(spec.name || '').toLowerCase();
                if (!low) continue;
                let b;
                if (spec.op === '=' && !spec.caseInsensitive) {
                    b = attrValIndex.get(`${low}\0${spec.expected}`);
                } else {
                    b = attrNameIndex.get(low);
                }
                if (!b || b.size === 0) return EMPTY_BUCKET;
                if (!best || b.size < best.size) {
                    best = b;
                    if (best.size <= 1) return best;
                }
            }
        }
        if (tok.classes) {
            for (let i = 0; i < tok.classes.length; i += 1) {
                const cls = tok.classes[i];
                if (!cls || cls.startsWith('x-risu-')) continue;
                const b = classIndex.get(cls);
                if (!b || b.size === 0) return EMPTY_BUCKET;
                if (!best || b.size < best.size) {
                    best = b;
                    if (best.size <= 1) return best;
                }
            }
        }
        if (tok.tag) {
            const b = tagIndex.get(tok.tag);
            if (!b || b.size === 0) return EMPTY_BUCKET;
            if (!best || b.size < best.size) best = b;
        }
        return best;
    }

    function collectMatchingElements(rootNode, selectorList, firstOnly = false) {
        if (firstOnly) perfCounters.qs += 1;
        else perfCounters.qsa += 1;
        const out = [];
        if (!rootNode || !selectorList) return out;
        const chains = getParsedSelectorChains(selectorList);
        if (!chains.length) return out;
        const useDirectWalk = !rootNode._isConnectedFast || rootNode.tagName === 'TEMPLATE' || (
            rootNode.childNodes.length <= 32
            && (rootNode.tagName === 'SELECT' || rootNode.tagName === 'OPTGROUP' || rootNode.tagName === 'DATALIST' || rootNode.tagName === 'TR' || rootNode.tagName === 'LABEL')
        );
        if (!useDirectWalk) {
            const isDocRoot = rootNode === documentElement;
            if (chains.length === 1) {
                const steps = chains[0];
                const bucket = pickSmallestIndexBucket(steps[steps.length - 1].compiled);
                if (bucket === EMPTY_BUCKET) return out;
                if (bucket && bucket.size <= Math.max(64, connectedElementCount >> 1)) {
                    for (const cand of bucket) {
                        if (!cand || !cand._isConnectedFast || cand === rootNode) continue;
                        if (!isDocRoot && !rootNode.contains(cand)) continue;
                        if (matchParsedChain(cand, steps, rootNode)) out.push(cand);
                    }
                    if (out.length > 1) {
                        ensureDocOrder();
                        out.sort((a, b) => a._docOrder - b._docOrder);
                        if (firstOnly) out.length = 1;
                    }
                    return out;
                }
            } else {
                const buckets = new Array(chains.length);
                let totalCand = 0;
                let allIndexed = true;
                for (let i = 0; i < chains.length; i += 1) {
                    const steps = chains[i];
                    const bucket = pickSmallestIndexBucket(steps[steps.length - 1].compiled);
                    if (!bucket) {
                        allIndexed = false;
                        break;
                    }
                    buckets[i] = bucket;
                    if (bucket !== EMPTY_BUCKET) totalCand += bucket.size;
                }
                if (allIndexed && totalCand <= Math.max(64, connectedElementCount >> 1)) {
                    if (totalCand === 0) return out;
                    const seen = new Set();
                    for (let i = 0; i < chains.length; i += 1) {
                        const bucket = buckets[i];
                        if (!bucket || bucket === EMPTY_BUCKET) continue;
                        const steps = chains[i];
                        for (const cand of bucket) {
                            if (seen.has(cand) || !cand || !cand._isConnectedFast || cand === rootNode) continue;
                            if (!isDocRoot && !rootNode.contains(cand)) continue;
                            if (matchParsedChain(cand, steps, rootNode)) {
                                seen.add(cand);
                                out.push(cand);
                            }
                        }
                    }
                    if (out.length > 1) {
                        ensureDocOrder();
                        out.sort((a, b) => a._docOrder - b._docOrder);
                        if (firstOnly) out.length = 1;
                    }
                    return out;
                }
            }
        }
        const walk = (node) => {
            const list = node.childNodes;
            for (let k = 0; k < list.length; k += 1) {
                const c = list[k];
                if (c && c.nodeType === 1) {
                    for (let i = 0; i < chains.length; i += 1) {
                        if (matchParsedChain(c, chains[i], rootNode)) {
                            out.push(c);
                            if (firstOnly) return;
                            break;
                        }
                    }
                    walk(c);
                    if (firstOnly && out.length > 0) return;
                }
            }
        };
        walk(rootNode);
        return out;
    }

    function findElementById(rootNode, id) {
        perfCounters.getById += 1;
        const target = String(id ?? '');
        if (!rootNode || !target) return null;
        if (rootNode._isConnectedFast && rootNode.tagName !== 'TEMPLATE') {
            const bucket = idIndex.get(target);
            if (!bucket || bucket.size === 0) return null;
            const isDocRoot = rootNode === documentElement;
            if (bucket.size === 1) {
                const only = bucket.values().next().value;
                return only && only !== rootNode && only._isConnectedFast && (isDocRoot || rootNode.contains(only)) ? only : null;
            }
            const matches = [];
            for (const cand of bucket) {
                if (cand && cand !== rootNode && cand._isConnectedFast && (isDocRoot || rootNode.contains(cand))) {
                    matches.push(cand);
                }
            }
            if (matches.length === 0) return null;
            if (matches.length === 1) return matches[0];
            ensureDocOrder();
            let best = matches[0];
            for (let i = 1; i < matches.length; i += 1) {
                if (matches[i]._docOrder < best._docOrder) best = matches[i];
            }
            return best;
        }
        const walk = (node) => {
            const list = node.childNodes;
            for (let k = 0; k < list.length; k += 1) {
                const c = list[k];
                if (!c || c.nodeType !== 1) continue;
                if (c._id === target) return c;
                const hit = walk(c);
                if (hit) return hit;
            }
            return null;
        };
        return walk(rootNode);
    }
