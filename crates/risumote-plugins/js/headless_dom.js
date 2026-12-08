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
