// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
        function discoverGreetingVariables(rawText) {
            const defaults = {};
            const options = {};
            const str = String(rawText || '');
            let pos = 0;
            while ((pos = str.indexOf('{{#', pos)) !== -1) {
                const closeAt = findMatchingClose(str, pos);
                if (closeAt < 0) break;
                const inner = str.slice(pos + 2, closeAt);
                if (/^#(?:when|if|if_pure)(?:[\s:]|$)/i.test(inner)) {
                    const eqRe = /\{\{equal::\{\{(?:getvar|getchatvar)::([^}]+)\}\}::([^}]*)\}\}/gi;
                    let m;
                    while ((m = eqRe.exec(inner)) !== null) {
                        const k = m[1].trim();
                        const v = m[2].trim();
                        if (!k) continue;
                        if (!Object.prototype.hasOwnProperty.call(defaults, k)) defaults[k] = v;
                        if (!options[k]) options[k] = [];
                        if (!options[k].includes(v)) options[k].push(v);
                    }
                    const varRe = /::var::([^:]+)::is::([^:}]+)/gi;
                    while ((m = varRe.exec(inner)) !== null) {
                        const k = m[1].trim();
                        const v = m[2].trim();
                        if (!k) continue;
                        if (!Object.prototype.hasOwnProperty.call(defaults, k)) defaults[k] = v;
                        if (!options[k]) options[k] = [];
                        if (!options[k].includes(v)) options[k].push(v);
                    }
                }
                pos = closeAt + 2;
            }
            return { defaults, options };
        }

        function buildRenderContext(charObj, chatObj, db, personaName, enabledModules, msgIndex, totalMsgs, allMsgs = [], personaPrompt = '', extra = {}) {
            const vars = Object.create(null);
            for (const m of enabledModules || []) {
                if (m && m.defaultVariables) parseDefaultVariables(m.defaultVariables, vars);
            }
            if (charObj && charObj.defaultVariables) parseDefaultVariables(charObj.defaultVariables, vars);
            if (chatObj && chatObj.scriptstate && typeof chatObj.scriptstate === 'object') {
                for (const [k, v] of Object.entries(chatObj.scriptstate)) {
                    const cleanKey = k.startsWith('$') ? k.slice(1) : k;
                    if (cleanKey && v !== undefined && v !== null && typeof v !== 'object') {
                        vars[cleanKey] = String(v);
                    }
                }
            }

            const globalVars = Object.create(null);
            for (const m of enabledModules || []) {
                if (m && m.customModuleToggle) applyDefaultToggleSyntax(m.customModuleToggle, globalVars);
            }
            if (charObj && charObj.customModuleToggle) applyDefaultToggleSyntax(charObj.customModuleToggle, globalVars);
            if (db && db.globalChatVariables && typeof db.globalChatVariables === 'object') {
                Object.assign(globalVars, db.globalChatVariables);
            }
            if (chatObj && chatObj.useLocallySetGlobalVariables && chatObj.GLGlobalVariables && typeof chatObj.GLGlobalVariables === 'object') {
                Object.assign(globalVars, chatObj.GLGlobalVariables);
            }

            const sortDisplayScripts = (scripts) => {
                if (!Array.isArray(scripts) || scripts.length <= 1) return scripts;
                const getMeta = (sc) => {
                    const flag = (sc && sc.flag) ? String(sc.flag) : '';
                    let bucket = 1;
                    if (flag.includes('<move_top>')) bucket = 0;
                    else if (flag.includes('<move_bottom>')) bucket = 2;
                    const ordMatch = flag.match(/<order\s+(-?\d+)>/i);
                    const order = ordMatch ? Number(ordMatch[1]) : 0;
                    return { bucket, order };
                };
                return scripts
                    .map((sc, idx) => ({ sc, idx, meta: getMeta(sc) }))
                    .sort((a, b) => {
                        if (a.meta.bucket !== b.meta.bucket) return a.meta.bucket - b.meta.bucket;
                        if (a.meta.order !== b.meta.order) return b.meta.order - a.meta.order;
                        return a.idx - b.idx;
                    })
                    .map((x) => x.sc);
            };

            const displayScripts = [];
            if (db && Array.isArray(db.customscript)) {
                for (const sc of db.customscript) if (sc && sc.type === 'editdisplay') displayScripts.push(sc);
            }
            for (const m of enabledModules || []) {
                const modRegex = m && (Array.isArray(m.regex) ? m.regex : (Array.isArray(m.customScripts) ? m.customScripts : null));
                if (modRegex) {
                    for (const sc of modRegex) if (sc && sc.type === 'editdisplay') displayScripts.push(sc);
                }
            }
            const charScripts = charObj && (Array.isArray(charObj.customscript) ? charObj.customscript : (Array.isArray(charObj.customScripts) ? charObj.customScripts : null));
            if (charScripts) {
                for (const sc of charScripts) if (sc && sc.type === 'editdisplay') displayScripts.push(sc);
            }

            const collectCharAssetNames = (arr) => {
                const out = [];
                const seen = new Set();
                for (const item of arr || []) {
                    if (!Array.isArray(item) || !item[0]) continue;
                    const name = String(item[0]);
                    if (!seen.has(name)) {
                        seen.add(name);
                        out.push(name);
                    }
                }
                return out;
            };
            const emotionNames = collectCharAssetNames(charObj && charObj.emotionImages);
            const additionalAssetNames = collectCharAssetNames(charObj && charObj.additionalAssets);
            const charAssetNames = additionalAssetNames.length ? additionalAssetNames : emotionNames;

            return {
                vars,
                globalVars,
                tempVars: Object.create(null),
                slots: Object.create(null),
                functions: new Map(),
                callArgs: null,
                callStack: 0,
                enabledModules: Array.isArray(enabledModules) ? enabledModules : [],
                charAssetNames,
                emotionNames,
                displayScripts: sortDisplayScripts(displayScripts),
                charName: (charObj && charObj.name) || 'Character',
                charDesc: String((charObj && charObj.desc) || ''),
                personality: String((charObj && charObj.personality) || ''),
                scenario: String((charObj && charObj.scenario) || ''),
                note: String((chatObj && chatObj.note) || ''),
                globalNote: String((charObj && charObj.replaceGlobalNote) || ''),
                mainPrompt: String((charObj && charObj.systemPrompt) || ''),
                jailbreak: '',
                firstMessage: String((charObj && charObj.firstMessage) || ''),
                userName: personaName || 'User',
                personaPrompt: String(personaPrompt || ''),
                userIcon: String((extra && extra.personaIcon) || ''),
                charImage: String((extra && extra.charImage) || ''),
                msgRole: 'char',
                chatList: Array.isArray(allMsgs)
                    ? allMsgs.map((m) => ({ role: m && m.role === 'user' ? 'user' : 'assistant', content: String((m && m.data) || '') }))
                    : [],
                chatIndex: msgIndex,
                lastMessageId: Number(totalMsgs || 0) - 1,
            };
        }

        function applyDisplayRegexScripts(text, ctx) {
            let out = String(text || '').replace(/\r\n/g, '\n');
            for (const sc of ctx.displayScripts || []) {
                if (!sc || !sc.in) continue;
                const rawFlag = sc.ableFlag && sc.flag ? String(sc.flag) : '';
                const hasCbsFlag = rawFlag.includes('<cbs>');
                const noEndNl = rawFlag.includes('<no_end_nl>');
                let rawOut = String(sc.out || '');
                if (rawOut.includes('\\n')) rawOut = rawOut.replace(/\\n/g, '\n');
                if (noEndNl && rawOut.endsWith('\n')) rawOut = rawOut.slice(0, -1);
                let jsFlags = 'g';
                if (sc.ableFlag) {
                    const metaAdded = (rawFlag.includes('<ignore_case>') ? 'i' : '')
                        + (rawFlag.includes('<multiline>') ? 'm' : '')
                        + (rawFlag.includes('<dotall>') ? 's' : '')
                        + (rawFlag.includes('<global>') ? 'g' : '');
                    const rawJs = rawFlag.replace(/<[^>]+>/g, '').replace(/[^dgimsuvy]/g, '');
                    jsFlags = Array.from(new Set((rawJs + metaAdded).split(''))).join('');
                    if (!jsFlags && !rawFlag.includes('<no_g>')) jsFlags = 'g';
                    else if (!jsFlags.includes('g') && !rawFlag.includes('<no_g>')) jsFlags += 'g';
                }
                const rawIn = String(sc.in);
                const patternStr = hasCbsFlag ? evalCBS(rawIn, ctx) : rawIn;
                if (!patternStr) continue;

                try {
                    const rx = new RegExp(patternStr, jsFlags);
                    out = out.replace(rx, (...args) => {
                        const fullMatch = args[0];
                        const hasGroups = args.length >= 4 && typeof args[args.length - 1] === 'object' && args[args.length - 1] !== null && typeof args[args.length - 2] === 'string';
                        const groups = hasGroups ? args[args.length - 1] : null;
                        const inputStr = hasGroups ? args[args.length - 2] : args[args.length - 1];
                        const offset = hasGroups ? args[args.length - 3] : args[args.length - 2];
                        const caps = hasGroups ? args.slice(1, -3) : args.slice(1, -2);
                        const substituted = rawOut.replace(/\$(?:\$|&|`|'|<([^>]+)>|(\d{1,2}))/g, (tok, groupName, numStr) => {
                            if (tok === '$$') return '$';
                            if (tok === '$&') return fullMatch;
                            if (tok === '$`') return typeof inputStr === 'string' && typeof offset === 'number' ? inputStr.slice(0, offset) : '';
                            if (tok === "$'") return typeof inputStr === 'string' && typeof offset === 'number' ? inputStr.slice(offset + fullMatch.length) : '';
                            if (groupName !== undefined) return groups && groups[groupName] !== undefined ? String(groups[groupName]) : '';
                            const n = parseInt(numStr, 10);
                            if (n === 0) return fullMatch;
                            if (n >= 1 && n <= caps.length) return caps[n - 1] ?? '';
                            return '';
                        });
                        if (!substituted.includes('{{')) return substituted;
                        return evalCBS(substituted, ctx).replace(/(?:[ \t]*\r?\n){3,}/g, '\n\n');
                    });
                } catch (_) {}
            }
            return out;
        }

        function findOpenThoughtSpans(input) {
            const openRe = /<(thinking|thoughts?|think|reasoning)\b([^>]*)>/gi;
            const spans = [];
            let cursor = 0;
            while (cursor < input.length) {
                openRe.lastIndex = cursor;
                const m = openRe.exec(input);
                if (!m) break;
                const openStart = m.index;
                const openEnd = openRe.lastIndex;
                if ((m[2] || '').trimEnd().endsWith('/')) {
                    cursor = openEnd;
                    continue;
                }
                const tag = m[1].toLowerCase();
                const tokRe = new RegExp(`<(\\/)?${tag}\\b([^>]*)>`, 'gi');
                tokRe.lastIndex = openEnd;
                const tokens = [];
                let tm;
                while ((tm = tokRe.exec(input)) !== null) {
                    const isClose = Boolean(tm[1]);
                    const rest = tm[2] || '';
                    if (isClose) {
                        if (rest.trim()) continue;
                    } else if (rest.trimEnd().endsWith('/')) {
                        continue;
                    }
                    tokens.push({ start: tm.index, end: tokRe.lastIndex, isClose });
                }
                const canClose = (fromIdx, initDepth) => {
                    let d = initDepth;
                    for (let i = fromIdx; i < tokens.length; i++) {
                        d += tokens[i].isClose ? -1 : 1;
                        if (d === 0) return true;
                    }
                    return false;
                };
                let depth = 1;
                let innerEnd = input.length;
                let closeEnd = input.length;
                for (let ti = 0; ti < tokens.length; ti++) {
                    const tok = tokens[ti];
                    if (tok.isClose) {
                        depth -= 1;
                        if (depth === 0) {
                            innerEnd = tok.start;
                            closeEnd = tok.end;
                            while (ti + 1 < tokens.length && tokens[ti + 1].isClose) {
                                ti += 1;
                                innerEnd = tokens[ti].start;
                                closeEnd = tokens[ti].end;
                            }
                            break;
                        }
                    } else if (canClose(ti + 1, depth + 1)) {
                        depth += 1;
                    }
                }
                let outerEnd = closeEnd;
                while (outerEnd < input.length && /\s/.test(input[outerEnd])) outerEnd++;
                spans.push({ outerStart: openStart, innerStart: openEnd, innerEnd, outerEnd });
                cursor = Math.max(outerEnd, openEnd);
            }
            return spans;
        }

        function findLastOrphanThoughtClose(input, floorIdx = 0) {
            const closeRe = /<\/(thinking|thoughts?|think|reasoning)\s*>/gi;
            closeRe.lastIndex = floorIdx;
            let lastMatch = null;
            let m;
            while ((m = closeRe.exec(input)) !== null) {
                lastMatch = { start: m.index, end: closeRe.lastIndex };
            }
            return lastMatch;
        }

        function uniqueThoughtShieldPrefix(input) {
            let prefix = '__RS_THOUGHT_SHIELD_';
            while (input.includes(prefix)) prefix += '_';
            return prefix;
        }

        function shieldThoughtBlocks(str) {
            const input = String(str || '');
            if (!input.includes('<')) return { text: input, pairs: [] };
            const spans = findOpenThoughtSpans(input);
            const prefix = uniqueThoughtShieldPrefix(input);
            const pairs = [];
            let pass1 = '';
            let last = 0;
            let lastTokenEnd = 0;
            for (const sp of spans) {
                if (sp.outerStart < last) continue;
                pass1 += input.slice(last, sp.outerStart);
                const token = `${prefix}${pairs.length}__`;
                pairs.push([token, input.slice(sp.outerStart, sp.outerEnd)]);
                pass1 += token;
                lastTokenEnd = pass1.length;
                last = sp.outerEnd;
            }
            pass1 += input.slice(last);
            const orphan = findLastOrphanThoughtClose(pass1, lastTokenEnd);
            if (orphan) {
                let outerEnd = orphan.end;
                while (outerEnd < pass1.length && /\s/.test(pass1[outerEnd])) outerEnd++;
                const token = `${prefix}${pairs.length}__`;
                pairs.push([token, pass1.slice(lastTokenEnd, outerEnd)]);
                return {
                    text: pass1.slice(0, lastTokenEnd) + token + pass1.slice(outerEnd),
                    pairs,
                };
            }
            return { text: pass1, pairs };
        }

        function stripThoughtBlocks(str) {
            const input = String(str || '');
            if (!input.includes('<')) return input;
            const spans = findOpenThoughtSpans(input);
            let pass1 = '';
            let last = 0;
            for (const sp of spans) {
                if (sp.outerStart < last) continue;
                pass1 += input.slice(last, sp.outerStart);
                last = sp.outerEnd;
            }
            pass1 += input.slice(last);
            const orphan = findLastOrphanThoughtClose(pass1, 0);
            if (orphan) {
                let outerEnd = orphan.end;
                while (outerEnd < pass1.length && /\s/.test(pass1[outerEnd])) outerEnd++;
                return pass1.slice(outerEnd);
            }
            return pass1;
        }

        function applyThoughtBlocks(str, showThought) {
            const input = String(str || '');
            if (!input.includes('<')) return { text: input, shielded: [] };
            if (!showThought) {
                return { text: stripThoughtBlocks(input), shielded: [] };
            }
            const prefix = uniqueThoughtShieldPrefix(input);
            const spans = findOpenThoughtSpans(input);
            const shielded = [];
            let pass1 = '';
            let last = 0;
            let lastTokenEnd = 0;
            const makeBox = (inner) => `<details class="leave-thought-box"><summary>💭 생각의 사슬</summary><div class="leave-thought-body">${escapeHtml(inner)}</div></details>`;
            for (const sp of spans) {
                if (sp.outerStart < last) continue;
                pass1 += input.slice(last, sp.outerStart);
                const token = `${prefix}${shielded.length}__`;
                shielded.push([token, makeBox(input.slice(sp.innerStart, sp.innerEnd))]);
                pass1 += token;
                lastTokenEnd = pass1.length;
                last = sp.outerEnd;
            }
            pass1 += input.slice(last);
            const orphan = findLastOrphanThoughtClose(pass1, lastTokenEnd);
            if (orphan) {
                let outerEnd = orphan.end;
                while (outerEnd < pass1.length && /\s/.test(pass1[outerEnd])) outerEnd++;
                const token = `${prefix}${shielded.length}__`;
                shielded.push([token, makeBox(pass1.slice(lastTokenEnd, orphan.start))]);
                return {
                    text: pass1.slice(0, lastTokenEnd) + token + pass1.slice(outerEnd),
                    shielded,
                };
            }
            return { text: pass1, shielded };
        }

        function applyLeavePresetDisplayCompat(str, ctx) {
            let out = String(str || '');
            const showThought = Boolean(
                ctx && ctx.globalVars && String(ctx.globalVars.toggle_thought_display || ctx.globalVars.thought_display || '').trim() === '1'
            );
            const thoughtRes = applyThoughtBlocks(out, showThought);
            out = thoughtRes.text;
            const normalizeHudBody = (s) => String(s || '').replace(
                /(^|\r?\n)([ \t]*[•\-\*][ \t]*)(?:얽결|얼결)([ \t]*[:：])/g,
                '$1$2억결$3'
            );
            // Leave regex #2: convert text-only <statusdata> blocks into collapsible Leave HUD cards (unless state_tracker === '2')
            const rawTracker = ctx && ctx.globalVars
                ? (ctx.globalVars.toggle_state_tracker !== undefined ? ctx.globalVars.toggle_state_tracker : ctx.globalVars.state_tracker)
                : '';
            if (String(rawTracker ?? '') === '2') {
                out = out.replace(/<statusdata>(?:(?!<details\b|<\/statusdata>)[\s\S])*?<\/statusdata>\s*/gi, '');
            } else {
                out = out.replace(
                    /<statusdata>\s*(?:📖\s*)?([^\r\n<]+)\r?\n((?:(?!<details\b|<\/statusdata>)[\s\S])+?)\s*<\/statusdata>\s*/gi,
                    (_, title, body) => `<details class="leave-hud-card"><summary>📖 ${escapeHtml(String(title || '').trim())}</summary><div class="leave-hud-body">${escapeHtml(normalizeHudBody(body).trim())}</div></details>`
                );
                out = out.replace(
                    /<statusdata>((?:(?!<details\b|<\/statusdata>)[\s\S])*?)<\/statusdata>\s*/gi,
                    (_, body) => {
                        const trimmed = normalizeHudBody(body).trim();
                        return trimmed
                            ? `<details class="leave-hud-card"><summary>📖 Leave HUD</summary><div class="leave-hud-body">${escapeHtml(trimmed)}</div></details>`
                            : '';
                    }
                );
            }
            // Leave regex #3: render <ooc> blocks as styled cards
            out = out.replace(/<ooc>([\s\S]*?)<\/ooc>\s*/gi, (_, inner) => `<div class="leave-ooc-card"><div class="leave-ooc-badge">🍃 OOC</div><div style="white-space:pre-line;">${escapeHtml(inner)}</div></div>`);
            // Leave bianca_aside toggle: render <bianca-aside> desk monologue as a margin-note card
            // (toggle_bianca_aside_display: 0/unset = card, 1 = collapsed card, 2 = hidden)
            const asideDisplay = ctx && ctx.globalVars
                ? String(ctx.globalVars.toggle_bianca_aside_display ?? ctx.globalVars.bianca_aside_display ?? '').trim()
                : '';
            out = out.replace(/((?:\r?\n)*)[ \t]*<bianca-aside\b[^>]*>\s*([\s\S]*?)\s*<\/bianca-aside>/gi, (_, lead, inner) => asideDisplay === '2'
                ? ''
                : asideDisplay === '1'
                ? `${lead}<details class="leave-aside-card" style="margin:12px 0;padding:10px 16px 10px 18px;border-left:3px solid rgba(196,167,231,.6);border-radius:4px 12px 12px 4px;background:rgba(32,26,46,.9);color:#e4daf0;line-height:1.75;"><summary style="cursor:pointer;color:#c9b0ec;font-size:11.5px;font-weight:800;letter-spacing:.04em;">🪶 비앙카 · 막간 독백 (눌러서 펼치기)</summary><div style="margin-top:8px;font-style:italic;white-space:pre-line;">${escapeHtml(inner)}</div></details>`
                : `${lead}<div class="leave-aside-card" style="margin:12px 0;padding:12px 16px 12px 18px;border-left:3px solid rgba(196,167,231,.6);border-radius:4px 12px 12px 4px;background:rgba(32,26,46,.9);color:#e4daf0;font-style:italic;line-height:1.75;"><div style="display:inline-flex;align-items:center;gap:6px;margin-bottom:6px;padding:1px 9px;border-radius:999px;background:rgba(110,86,150,.3);border:1px solid rgba(196,167,231,.32);color:#c9b0ec;font-size:11.5px;font-weight:800;font-style:normal;letter-spacing:.04em;">🪶 비앙카 · 막간 독백</div><div style="white-space:pre-line;">${escapeHtml(inner)}</div></div>`);
            for (const [token, rendered] of thoughtRes.shielded) {
                out = out.replace(token, () => rendered);
            }
            return out;
        }

        function renderRemoteMessage(raw, ctx) {
            const shielded = shieldThoughtBlocks(String(raw || ''));
            let s = evalCBS(shielded.text, ctx);
            s = applyDisplayRegexScripts(s, ctx);
            s = evalCBS(s, ctx);
            for (const [token, rawBlock] of shielded.pairs) {
                s = s.replace(token, () => rawBlock);
            }
            s = applyLeavePresetDisplayCompat(s, ctx);
            return s;
        }

        function cleanProse(raw) {
            if (!raw) return '';
            let s = String(raw)
                .replace(/<!--\s*HAYAKU[\s\S]*?-->/gi, '')
                .replace(/<!--[\s\S]*?-->/gi, '')
                .replace(/<details\b[^>]*class="[^"]*\b(?:leave-thought-box|leave-hud-card)\b[^"]*"[^>]*>[\s\S]*?<\/details>/gi, '');
            s = stripThoughtBlocks(s);
            return s
                .replace(/<statusdata\b[^>]*>[\s\S]*?<\/statusdata>/gi, '')
                .replace(/<style\b[^>]*>[\s\S]*?<\/style>/gi, '')
                .replace(/<script\b[^>]*>[\s\S]*?<\/script>/gi, '')
                .replace(/<button\b[^>]*risu-(?:btn|trigger)[^>]*>[\s\S]*?<\/button>/gi, '')
                .replace(/<img\b[^>]*>/gi, '')
                .replace(/\{\{(?:img|raw|asset|image|emotion|inlay|inlayed)::[^}]+\}\}/gi, '')
                .replace(/<[^>]+>/g, '')
                .trim();
        }
    
        async function readAssetDataUrl(assetPath) {
            if (!assetPath) return null;
            if (assetDataCache.has(assetPath)) return assetDataCache.get(assetPath);
            try {
                const raw = await risuai.readImage(assetPath);
                if (!raw) return null;
                const bytes = raw instanceof Uint8Array
                    ? raw
                    : ArrayBuffer.isView(raw)
                    ? new Uint8Array(raw.buffer, raw.byteOffset, raw.byteLength)
                    : raw instanceof ArrayBuffer
                    ? new Uint8Array(raw)
                    : new Uint8Array(Object.values(raw));
                if (!bytes.length) return null;
                if (bytes.length > 2.5 * 1024 * 1024) return '__RS_TOO_LARGE__';
                const url = `data:${detectImageMime(bytes, assetPath)};base64,${uint8ToBase64(bytes)}`;
                if (url.length <= 2_000_000) {
                    cacheSetBounded(assetDataCache, assetPath, url, 48);
                }
                return url;
            } catch (_) {
                return null;
            }
        }

        async function readInlayDataUrl(inlayId) {
            if (!inlayId || typeof risuai.readInlay !== 'function') return null;
            const cacheKey = `inlay:${inlayId}`;
            if (assetDataCache.has(cacheKey)) return assetDataCache.get(cacheKey);
            try {
                const res = await risuai.readInlay(inlayId);
                if (res && res.data && String(res.data).startsWith('data:')) {
                    if (String(res.data).length > 3.5 * 1024 * 1024) return '__RS_TOO_LARGE__';
                    if (String(res.data).length <= 2_000_000) {
                        cacheSetBounded(assetDataCache, cacheKey, res.data, 24);
                    }
                    return res.data;
                }
            } catch (_) {}
            return null;
        }
    
        function buildLookup(charObj, enabledModules = [], matchOpts = {}) {
            const exactEntries = [];
            const charAssets = [];
            const pushEntry = (target, rawName, rawPath, ext) => {
                if (!rawName || !rawPath) return;
                const name = String(rawName).trim();
                const pathStr = String(rawPath).trim();
                const entry = { n: name.toLowerCase(), p: pathStr };
                exactEntries.push(entry);
                if (target) target.push(entry);
                if (ext && !name.includes('.')) {
                    exactEntries.push({ n: `${name}.${String(ext).trim()}`.toLowerCase(), p: pathStr });
                }
            };
            const pushRawItem = (target, entry) => {
                if (Array.isArray(entry)) {
                    pushEntry(target, entry[0], entry[1], entry[2]);
                } else if (entry && typeof entry === 'object') {
                    pushEntry(target, entry.name || entry.key || '', entry.path || entry.key || '', entry.ext || '');
                }
            };
            if (charObj && Array.isArray(charObj.additionalAssets)) {
                for (const a of charObj.additionalAssets) pushRawItem(charAssets, a);
            }
            if (charObj && Array.isArray(charObj.emotionImages)) {
                for (const e of charObj.emotionImages) pushRawItem(null, e);
            }
            for (const m of enabledModules || []) {
                if (m && Array.isArray(m.assets)) {
                    for (const a of m.assets) pushRawItem(null, a);
                }
            }
            const match = createRisuAssetMatcher(exactEntries, charAssets, matchOpts);
            const decodeName = (rawName) => {
                let decoded = String(rawName || '').trim();
                if (decoded.includes('%')) {
                    try { decoded = decodeURIComponent(decoded); } catch (_) {}
                }
                return decoded;
            };
            return (rawName, seasonSuffix = '') => {
                const name = decodeName(rawName);
                if (!name) return null;
                if (seasonSuffix) {
                    // Only a variant that really exists for the season; never a near miss.
                    const withSuffix = match(name + String(seasonSuffix), { maxDifference: 0 });
                    if (withSuffix) return withSuffix;
                }
                return match(name);
            };
        }

        function createAssetCollector(findPath, allowImages, seasonSuffix = '') {
            const assetMap = Object.create(null);
            const urlToId = new Map();
            const pathToId = new Map();
            let seq = 0;
            let totalBytes = 0;
            const MAX_ASSETS = 512;
            const MAX_TOTAL_BYTES = 12 * 1024 * 1024;

            const addRef = (url) => {
                if (!url) return null;
                if (urlToId.has(url)) return urlToId.get(url);
                if (seq >= MAX_ASSETS) return null;
                const isInline = url.startsWith('data:');
                const size = isInline ? String(url).length : 0;
                if (isInline && totalBytes + size > MAX_TOTAL_BYTES) return null;
                const id = `a${seq++}`;
                totalBytes += size;
                urlToId.set(url, id);
                assetMap[id] = url;
                return id;
            };

            const register = async (name, kind = 'asset', { inlineOnly = false, lazyOnly = false } = {}) => {
                if (!allowImages || !cfg.includeImages || !name) return null;
                if (kind === 'inlay') {
                    const inlayId = String(name).trim();
                    if (!inlayId) return null;
                    const cacheKey = `inlay:${inlayId}`;
                    if (pathToId.has(cacheKey)) {
                        const id = pathToId.get(cacheKey);
                        return { id, url: assetMap[id], token: `[[RSASSET:${id}]]` };
                    }
                    let id = null;
                    if (!lazyOnly && totalBytes < MAX_TOTAL_BYTES) {
                        const dataUrl = await readInlayDataUrl(inlayId);
                        if (dataUrl === '__RS_TOO_LARGE__') {
                            if (!inlineOnly) id = addRef(`pcinlay:${inlayId}`);
                        } else if (dataUrl) {
                            id = addRef(dataUrl);
                            if (!id && !inlineOnly) id = addRef(`pcinlay:${inlayId}`);
                        } else {
                            return null;
                        }
                    } else if (!inlineOnly) {
                        id = addRef(`pcinlay:${inlayId}`);
                    }
                    if (!id) return null;
                    pathToId.set(cacheKey, id);
                    return { id, url: assetMap[id], token: `[[RSASSET:${id}]]` };
                }
                const cleanName = String(name).trim();
                if (!cleanName) return null;
                if (/^(?:data:image\/|https?:\/\/|\/api\/asset\/)/i.test(cleanName)) {
                    const id = addRef(cleanName);
                    if (!id) return null;
                    return { id, url: assetMap[id], token: `[[RSASSET:${id}]]` };
                }
                const assetPath = (/^assets\/[^\s"'<>]+$/i.test(cleanName) && !cleanName.includes('..'))
                    ? cleanName
                    : findPath(cleanName, seasonSuffix);
                if (!assetPath) return null;
                if (pathToId.has(assetPath)) {
                    const id = pathToId.get(assetPath);
                    return { id, url: assetMap[id], token: `[[RSASSET:${id}]]` };
                }
                let id = null;
                if (!lazyOnly && totalBytes < MAX_TOTAL_BYTES) {
                    const dataUrl = await readAssetDataUrl(assetPath);
                    if (dataUrl === '__RS_TOO_LARGE__') {
                        if (!inlineOnly) id = addRef(`pcpath:${assetPath}`);
                    } else if (dataUrl) {
                        id = addRef(dataUrl);
                        if (!id && !inlineOnly) id = addRef(`pcpath:${assetPath}`);
                    } else {
                        return null;
                    }
                } else if (!inlineOnly) {
                    id = addRef(`pcpath:${assetPath}`);
                }
                if (!id) return null;
                pathToId.set(assetPath, id);
                return { id, url: assetMap[id], token: `[[RSASSET:${id}]]` };
            };

            return {
                assetMap,
                register,
                lazyView: {
                    assetMap,
                    register: (name, kind = 'asset') => register(name, kind, { lazyOnly: true }),
                },
            };
        }

        function stripDangerousNonHtml(raw) {
            const noComments = String(raw || '').replace(/<!--[\s\S]*?-->/gi, '');
            return stripThoughtBlocks(noComments)
                .replace(/<script\b[^>]*>[\s\S]*?<\/script>/gi, '');
        }

        async function resolveHtmlAssetRefs(rawStr, collector) {
            const src = stripDangerousNonHtml(rawStr);
            const msgImgs = [];
            const pushMsgImg = (url) => {
                if (url && !msgImgs.includes(url)) msgImgs.push(url);
            };
            const isInsideAttrOrCssUrl = (index) => {
                const before = src.slice(Math.max(0, index - 400), index);
                if (/(?:src|href|background|poster)\s*=\s*["']?[^"'>]*$/i.test(before)) return true;
                if (/url\(\s*["']?[^"')]*$/i.test(before)) return true;
                return false;
            };

            // Pass 1: Resolve {{raw/path/img/asset/image/emotion/inlay/inlayed::...}} and <img=...>
            // Unquoted <img=...> runs to the closing '>' so multi-word names (<img=Yebin.happy tears>) stay whole.
            const macroRe = /<img\s*=\s*(?:"([^"]+)"|'([^']+)'|([^"'>]+?))\s*\/?>|\{\{(?:(inlay|inlayed)|(img|raw|path|asset|image|emotion))::([^}]+)\}\}/gi;
            const macroMatches = [];
            let m;
            while ((m = macroRe.exec(src)) !== null) {
                const imgEqName = m[1] || m[2] || m[3] || '';
                const isAttrTag = !imgEqName && isInsideAttrOrCssUrl(m.index);
                if (imgEqName) {
                    macroMatches.push({ start: m.index, end: macroRe.lastIndex, kind: 'asset', name: imgEqName.trim(), asImgTag: true });
                } else if (m[4]) {
                    macroMatches.push({ start: m.index, end: macroRe.lastIndex, kind: 'inlay', name: m[6].trim(), asImgTag: !isAttrTag });
                } else {
                    const macroName = (m[5] || '').toLowerCase();
                    const isRawUrlMacro = macroName === 'raw' || macroName === 'path';
                    macroMatches.push({ start: m.index, end: macroRe.lastIndex, kind: 'asset', name: m[6].trim(), asImgTag: isRawUrlMacro ? false : !isAttrTag });
                }
            }
            let html = '';
            let cursor = 0;
            for (const mt of macroMatches) {
                html += src.slice(cursor, mt.start);
                cursor = mt.end;
                const entry = await collector.register(mt.name, mt.kind);
                if (entry) {
                    pushMsgImg(entry.token);
                    html += mt.asImgTag ? `<img class="msg-img" src="${entry.token}" />` : entry.token;
                }
            }
            html += src.slice(cursor);

            // Pass 2: Resolve bare <img src=foo> where src is not http(s), data:, /api/asset/, or already [[RSASSET:...]]
            const imgTagRe = /<img\b([^>]*?)\bsrc\s*=\s*(?:"([^"]+)"|'([^']+)'|([^\s>]+))([^>]*)>/gi;
            const imgMatches = [];
            while ((m = imgTagRe.exec(html)) !== null) {
                const srcVal = (m[2] || m[3] || m[4] || '').trim();
                if (!srcVal) continue;
                if (srcVal.startsWith('[[RSASSET:')) {
                    const assetId = srcVal.slice(10, -2);
                    if (collector.assetMap[assetId]) pushMsgImg(srcVal);
                    continue;
                }
                if (/^(?:https?:\/\/|data:image\/|\/api\/asset\/)/i.test(srcVal)) {
                    pushMsgImg(srcVal);
                    continue;
                }
                imgMatches.push({
                    start: m.index,
                    end: imgTagRe.lastIndex,
                    beforeAttrs: m[1] || '',
                    afterAttrs: m[5] || '',
                    name: srcVal,
                });
            }
            if (imgMatches.length) {
                let nextHtml = '';
                let c2 = 0;
                for (const im of imgMatches) {
                    nextHtml += html.slice(c2, im.start);
                    c2 = im.end;
                    const entry = await collector.register(im.name, 'asset');
                    if (entry) {
                        pushMsgImg(entry.token);
                        nextHtml += `<img${im.beforeAttrs} src="${entry.token}"${im.afterAttrs}>`;
                    }
                }
                nextHtml += html.slice(c2);
                html = nextHtml;
            }
            if (html.includes('url(')) {
                const resolveCssUrlBlock = async (cssText, innerQuote) => {
                    const urlRe = /url\(\s*(?:"([^"]+)"|'([^']+)'|([^)'"\s][^)'"]*?))\s*\)/gi;
                    let c3 = 0;
                    let built = '';
                    let um;
                    while ((um = urlRe.exec(cssText)) !== null) {
                        built += cssText.slice(c3, um.index);
                        c3 = um.index + um[0].length;
                        const rawRef = String(um[1] ?? um[2] ?? um[3] ?? '').trim();
                        if (!rawRef || /^(?:data:|https?:|blob:|pcpath:|pcinlay:|\/|#|a\d+$|__rs_)/i.test(rawRef)) {
                            built += um[0];
                            continue;
                        }
                        let cleanRef = rawRef;
                        try { cleanRef = decodeURIComponent(rawRef); } catch {}
                        const entry = await collector.register(cleanRef, 'asset') || (cleanRef !== rawRef ? await collector.register(rawRef, 'asset') : null);
                        if (entry) {
                            pushMsgImg(entry.token);
                            built += `url(${innerQuote}${entry.token}${innerQuote})`;
                        } else {
                            built += um[0];
                        }
                    }
                    built += cssText.slice(c3);
                    return built;
                };
                const styleAttrRe = /(\bstyle\s*=\s*)(?:"([^"]*)"|'([^']*)')/gi;
                let sCursor = 0;
                let sNext = '';
                let sm;
                while ((sm = styleAttrRe.exec(html)) !== null) {
                    sNext += html.slice(sCursor, sm.index);
                    sCursor = sm.index + sm[0].length;
                    const quote = sm[2] !== undefined ? '"' : "'";
                    const val = sm[2] !== undefined ? sm[2] : sm[3];
                    if (val && val.toLowerCase().includes('url(')) {
                        const resolvedVal = await resolveCssUrlBlock(val, quote === '"' ? "'" : '"');
                        sNext += `${sm[1]}${quote}${resolvedVal}${quote}`;
                    } else {
                        sNext += sm[0];
                    }
                }
                sNext += html.slice(sCursor);
                html = sNext;
                if (/<style\b/i.test(html)) {
                    const styleTagRe = /(<style\b[^>]*>)([\s\S]*?)(<\/style>)/gi;
                    let tCursor = 0;
                    let tNext = '';
                    let tm;
                    while ((tm = styleTagRe.exec(html)) !== null) {
                        tNext += html.slice(tCursor, tm.index);
                        tCursor = tm.index + tm[0].length;
                        if (tm[2] && tm[2].toLowerCase().includes('url(')) {
                            const resolvedCss = await resolveCssUrlBlock(tm[2], "'");
                            tNext += `${tm[1]}${resolvedCss}${tm[3]}`;
                        } else {
                            tNext += tm[0];
                        }
                    }
                    tNext += html.slice(tCursor);
                    html = tNext;
                }
            }
            return { html: html.replace(/(?:[ \t]*\r?\n){3,}/g, '\n\n').trim(), images: msgImgs };
        }

