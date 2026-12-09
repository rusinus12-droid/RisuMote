// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
        async function renderMessageHtmlAndText(rawMsg, collector) {
            if (!rawMsg) return { text: '', html: '', images: [] };
            const { html, images } = await resolveHtmlAssetRefs(rawMsg, collector);
            let prose = cleanProse(html);
            if (!prose && images.length) {
                prose = images.map((_, i) => `[[RSIMG:${i}]]`).join('\n');
            }
            return { text: prose, html, images };
        }

        function hashLoreUid(str) {
            let h = 2166136261;
            const s = String(str || '');
            for (let i = 0; i < s.length; i++) {
                h ^= s.charCodeAt(i);
                h = Math.imul(h, 16777619);
            }
            return (h >>> 0).toString(16).padStart(8, '0');
        }

        function collectStructuredLoreEntries(charObj, chatObj, enabledModules) {
            const out = [];
            const seenUids = new Map();
            const pushEntries = (entries, source, sourceName) => {
                if (!Array.isArray(entries)) return;
                for (const e of entries) {
                    if (!e || e.enabled === false || e.mode === 'folder') continue;
                    const keyRaw = String(e.key || '');
                    if (keyRaw.includes('folder:')) continue;
                    const content = String(e.content || '');
                    if (!content.trim()) continue;
                    const baseUid = `${source}:${hashLoreUid(`${source}|${sourceName}|${e.comment || ''}|${keyRaw}|${content.slice(0, 160)}`)}`;
                    const cnt = (seenUids.get(baseUid) || 0) + 1;
                    seenUids.set(baseUid, cnt);
                    const uid = cnt === 1 ? baseUid : `${baseUid}#${cnt}`;
                    out.push({
                        uid,
                        source,
                        sourceName: String(sourceName || ''),
                        key: keyRaw,
                        secondkey: String(e.secondkey || ''),
                        comment: String(e.comment || ''),
                        content,
                        insertorder: Number.isFinite(Number(e.insertorder)) ? Number(e.insertorder) : 100,
                        alwaysActive: Boolean(e.alwaysActive),
                        selective: Boolean(e.selective),
                        useRegex: Boolean(e.useRegex),
                        mode: String(e.mode || 'normal'),
                    });
                }
            };
            for (const m of enabledModules || []) {
                if (m && Array.isArray(m.lorebook)) pushEntries(m.lorebook, 'module', m.name || m.id || '모듈');
            }
            if (charObj && Array.isArray(charObj.globalLore)) {
                pushEntries(charObj.globalLore, 'char', charObj.name || '캐릭터');
            }
            if (chatObj && Array.isArray(chatObj.localLore)) {
                pushEntries(chatObj.localLore, 'local', '이 채팅방');
            }
            return out;
        }

        function collectLorebookSummary(charObj, enabledModules, recentMessages, chatObj = null) {
            const entries = collectStructuredLoreEntries(charObj, chatObj, enabledModules);
            const depth = Number((charObj && charObj.loreSettings && charObj.loreSettings.scanDepth) || 10);
            const recentText = (Array.isArray(recentMessages) ? recentMessages : [])
                .slice(-Math.max(1, depth))
                .map((m) => String(m && m.data ? m.data : '').replace(/<statusdata\b[^>]*>[\s\S]*?<\/statusdata>/gi, ''))
                .join('\n')
                .toLowerCase();
            const candidates = [];
            for (const e of entries) {
                const body = e.content.replace(/^(?:\s*@@[^\r\n]*\r?\n)+/, '').trim();
                if (!body) continue;
                const keys = e.key.split(',').map((k) => k.trim().toLowerCase()).filter(Boolean);
                const hit = Boolean(e.alwaysActive) || (recentText && keys.some((k) => recentText.includes(k)));
                if (!hit) continue;
                candidates.push({
                    insertorder: e.insertorder,
                    chunk: e.comment ? `[${e.comment}]\n${body}` : body,
                });
            }
            candidates.sort((a, b) => b.insertorder - a.insertorder);
            const out = [];
            let total = 0;
            const MAX_LORE_CHARS = 30000;
            for (const c of candidates) {
                if (total + c.chunk.length > MAX_LORE_CHARS) continue;
                out.push(c.chunk);
                total += c.chunk.length;
            }
            return out.join('\n\n');
        }
    
        function makeUuid() {
            if (typeof crypto !== 'undefined' && crypto.randomUUID) return crypto.randomUUID();
            return 'rs-' + Date.now().toString(36) + '-' + Math.random().toString(36).slice(2, 10);
        }
    
        function isTrashedEntry(item) {
            return !item || typeof item !== 'object' || Boolean(item.trashTime) || Boolean(item.removed) || Boolean(item.deleted) || Boolean(item.isTrash);
        }

        async function findFirstActiveCharIndex() {
            try {
                const db = await risuai.getDatabase(['characters']);
                const list = db && Array.isArray(db.characters) ? db.characters : [];
                for (let i = 0; i < list.length; i++) {
                    if (!isTrashedEntry(list[i])) return i;
                }
            } catch (_) {}
            return -1;
        }

        async function buildCatalog(force = false) {
            const pcActiveCharIndex = await risuai.getCurrentCharacterIndex();
            const pcActiveChatIndex = pcActiveCharIndex >= 0 ? await risuai.getCurrentChatIndex() : -1;
            const now = Date.now();
            if (
                !force &&
                lastCatalogSig &&
                (now - lastCatalogBuildAt) < CATALOG_POLL_INTERVAL_MS &&
                pcActiveCharIndex === lastCatalogPcChar &&
                pcActiveChatIndex === lastCatalogPcChat
            ) {
                return { catalog: null, sig: lastCatalogSig };
            }

            let db = null;
            try {
                db = await risuai.getDatabase([
                    'characters',
                    'modules',
                    'enabledModules',
                    'personas',
                    'selectedPersona',
                    'temperature',
                    'maxContext',
                    'maxResponse',
                ]);
            } catch (_) {
                return null;
            }
            if (!db) return null;

            lastCatalogBuildAt = Date.now();
            lastCatalogPcChar = pcActiveCharIndex;
            lastCatalogPcChat = pcActiveChatIndex;
    
            const charsRaw = Array.isArray(db.characters) ? db.characters : [];
            const characters = [];
            for (let idx = 0; idx < charsRaw.length; idx++) {
                const c = charsRaw[idx];
                if (isTrashedEntry(c)) continue;
                const rawChats = Array.isArray(c && c.chats) ? c.chats : [];
                const chats = [];
                let charLastDate = 0;
                for (let cIdx = 0; cIdx < rawChats.length; cIdx++) {
                    const ch = rawChats[cIdx];
                    if (isTrashedEntry(ch)) continue;
                    const msgsArr = Array.isArray(ch && ch.message) ? ch.message : [];
                    const lastMsg = msgsArr.length ? msgsArr[msgsArr.length - 1] : null;
                    const rawLastDate = (ch && typeof ch.lastDate === 'number' && Number.isFinite(ch.lastDate)) ? ch.lastDate : 0;
                    const msgTime = (lastMsg && typeof lastMsg.time === 'number' && Number.isFinite(lastMsg.time)) ? lastMsg.time : 0;
                    const chatLastDate = Math.max(rawLastDate, msgTime);
                    if (chatLastDate > charLastDate) charLastDate = chatLastDate;
                    chats.push({
                        index: cIdx,
                        id: (ch && ch.id) || String(cIdx),
                        name: (ch && ch.name) || `Chat ${cIdx + 1}`,
                        msgCount: msgsArr.length,
                        turnCount: computeUATurnStats(ch && ch.message).completedTurns,
                        lastDate: chatLastDate,
                    });
                }
                characters.push({
                    index: idx,
                    chaId: (c && c.chaId) || String(idx),
                    name: (c && c.name) || `Character ${idx + 1}`,
                    type: (c && c.type) || 'character',
                    image: (c && typeof c.image === 'string') ? c.image : '',
                    lastDate: charLastDate,
                    chatPage: typeof (c && c.chatPage) === 'number' ? c.chatPage : 0,
                    isPcActive: idx === pcActiveCharIndex,
                    chats,
                });
            }
    
            const enabledSet = new Set(Array.isArray(db.enabledModules) ? db.enabledModules : []);
            const modulesRaw = Array.isArray(db.modules) ? db.modules : [];
            const modules = modulesRaw
                .filter((m) => m && typeof m === 'object')
                .map((m) => ({
                    id: m.id,
                    name: m.name || m.id,
                    namespace: String(m.namespace || ''),
                    assetCount: Array.isArray(m.assets) ? m.assets.length : 0,
                    description: String(m.description || '').slice(0, 140),
                    enabled: enabledSet.has(m.id),
                    hasToggles: Boolean(m.customModuleToggle && String(m.customModuleToggle).trim()),
                }));
    
            const personasRaw = Array.isArray(db.personas) ? db.personas : [];
            const personas = personasRaw.map((p, idx) => ({
                index: idx,
                name: (p && p.name) || `Persona ${idx + 1}`,
                prompt: String((p && p.personaPrompt) || '').slice(0, 400),
            }));
    
            const params = {
                temperature: typeof db.temperature === 'number' ? db.temperature : 80,
                maxContext: typeof db.maxContext === 'number' ? db.maxContext : 8000,
                maxResponse: typeof db.maxResponse === 'number' ? db.maxResponse : 1000,
            };
    
            const catalog = {
                pcActiveCharIndex,
                pcActiveChatIndex,
                selectedPersona: typeof db.selectedPersona === 'number' ? db.selectedPersona : 0,
                params,
                characters,
                modules,
                personas,
            };
    
            const sig = JSON.stringify({
                a: pcActiveCharIndex,
                b: pcActiveChatIndex,
                p: catalog.selectedPersona,
                pr: params,
                c: characters.map((x) => [
                    x.index,
                    x.chaId,
                    x.name,
                    x.image,
                    x.chatPage,
                    x.chats.map((ch) => [ch.index, ch.id, ch.name, ch.msgCount]),
                    x.chats.map((ch) => ch.turnCount),
                    x.chats.map((ch) => ch.lastDate),
                ]),
                m: modules.map((x) => [x.id, x.enabled, x.assetCount]),
                pe: personas.map((x) => x.name),
            });
    
            if (!force && sig === lastCatalogSig) {
                return { catalog: null, sig };
            }
            return { catalog, sig };
        }
    
        function ensureStableChatAndMessageIds(charObj, charIdx, chatObj, chatIdx) {
            if (!chatObj || typeof chatObj !== 'object') return chatObj;
            const cidOwner = String((charObj && charObj.chaId) || charIdx || 0).replace(/[^a-zA-Z0-9_-]/g, '_');
            if (!chatObj.id || !String(chatObj.id).trim()) {
                chatObj.id = `rs-chat-${cidOwner}-${Math.max(0, Number(chatIdx) || 0)}`;
            }
            if (Array.isArray(chatObj.message)) {
                const baseId = String(chatObj.id);
                for (let i = 0; i < chatObj.message.length; i++) {
                    const m = chatObj.message[i];
                    if (m && typeof m === 'object' && (!m.chatId || !String(m.chatId).trim())) {
                        m.chatId = `rs-msg-${baseId}-${i}`;
                    }
                }
            }
            return chatObj;
        }

        async function buildSnapshot(forceFull = false) {
            const pcCharIdx = await risuai.getCurrentCharacterIndex();
            const pcChatIdx = pcCharIdx >= 0 ? await risuai.getCurrentChatIndex() : -1;
    
            if (viewCharIndex < 0) {
                if (pcCharIdx >= 0) {
                    viewCharIndex = pcCharIdx;
                    viewChatIndex = pcChatIdx >= 0 ? pcChatIdx : 0;
                } else {
                    const firstActive = await findFirstActiveCharIndex();
                    viewCharIndex = firstActive >= 0 ? firstActive : 0;
                    viewChatIndex = 0;
                }
            }
    
            let charObj = await risuai.getCharacterFromIndex(viewCharIndex);
            if (!charObj || isTrashedEntry(charObj)) {
                let resolved = false;
                if (pcCharIdx >= 0 && pcCharIdx !== viewCharIndex) {
                    const pcObj = await risuai.getCharacterFromIndex(pcCharIdx);
                    if (pcObj && !isTrashedEntry(pcObj)) {
                        viewCharIndex = pcCharIdx;
                        viewChatIndex = pcChatIdx >= 0 ? pcChatIdx : 0;
                        charObj = pcObj;
                        resolved = true;
                    }
                }
                if (!resolved) {
                    const firstActive = await findFirstActiveCharIndex();
                    if (firstActive >= 0) {
                        viewCharIndex = firstActive;
                        viewChatIndex = 0;
                        charObj = await risuai.getCharacterFromIndex(viewCharIndex);
                    }
                }
            }
            if (!charObj || isTrashedEntry(charObj)) return null;
            if (charObj.chaId) charIdByIndex.set(viewCharIndex, String(charObj.chaId));
    
            const chats = Array.isArray(charObj.chats) ? charObj.chats : [];
            if (viewChatIndex < 0 || viewChatIndex >= chats.length || isTrashedEntry(chats[viewChatIndex])) {
                if (typeof charObj.chatPage === 'number' && charObj.chatPage >= 0 && charObj.chatPage < chats.length && !isTrashedEntry(chats[charObj.chatPage])) {
                    viewChatIndex = charObj.chatPage;
                } else {
                    const firstActiveChat = chats.findIndex((ch) => !isTrashedEntry(ch));
                    viewChatIndex = firstActiveChat >= 0 ? firstActiveChat : 0;
                }
            }
    
            const chatObj = chats[viewChatIndex] || { name: 'Chat 1', message: [] };
            ensureStableChatAndMessageIds(charObj, viewCharIndex, chatObj, viewChatIndex);
            const allMsgs = Array.isArray(chatObj.message) ? chatObj.message : [];
            const startOffset = Math.max(0, allMsgs.length - 36);
            const recent = allMsgs.slice(startOffset);
            let msgHash = 2166136261;
            for (const msg of recent) {
                const s = `${msg.role || ''}:${String(msg.data || '')}`;
                for (let hi = 0; hi < s.length; hi++) {
                    msgHash ^= s.charCodeAt(hi);
                    msgHash = Math.imul(msgHash, 16777619);
                }
            }
            const recentDigest = (msgHash >>> 0).toString(36);
            const isPcActive = viewCharIndex === pcCharIdx;
    
            const localVars = (chatObj && chatObj.GLGlobalVariables && typeof chatObj.GLGlobalVariables === 'object') ? chatObj.GLGlobalVariables : {};
            const useLocalToggles = Boolean(chatObj && chatObj.useLocallySetGlobalVariables);
            const scriptState = (chatObj && chatObj.scriptstate && typeof chatObj.scriptstate === 'object') ? chatObj.scriptstate : {};
            const fmIdx = typeof chatObj.fmIndex === 'number' ? chatObj.fmIndex : -1;
            const altGreetings = Array.isArray(charObj.alternateGreetings) ? charObj.alternateGreetings : [];
            const firstMessageCount = (charObj.firstMessage ? 1 : 0) + altGreetings.length;
            const chatModules = Array.isArray(chatObj && chatObj.modules) ? chatObj.modules.map(String) : [];

            let db = null;
            let toggleBlocks = [];
            let enabledModules = [];
            const enSet = new Set(chatModules);
            try {
                if (!forceFull && cachedSnapDb && (Date.now() - cachedSnapDbAt) < SNAP_DB_TTL_MS) {
                    db = cachedSnapDb;
                } else {
                    db = await risuai.getDatabase([
                        'modules',
                        'enabledModules',
                        'personas',
                        'selectedPersona',
                        'userIcon',
                        'customscript',
                        'globalChatVariables',
                        'assetMaxDifference',
                        'legacyMediaFindings',
                    ]);
                    if (db) {
                        cachedSnapDb = db;
                        cachedSnapDbAt = Date.now();
                    }
                }
                if (db && Array.isArray(db.enabledModules)) {
                    for (const mid of db.enabledModules) enSet.add(String(mid));
                }
                if (db && Array.isArray(db.modules)) {
                    for (const m of db.modules) {
                        if (m && enSet.has(String(m.id))) {
                            enabledModules.push(m);
                            if (m.customModuleToggle && String(m.customModuleToggle).trim()) {
                                toggleBlocks.push({ source: m.name || m.id, syntax: String(m.customModuleToggle) });
                            }
                        }
                    }
                }
            } catch (_) {}
            if (charObj && charObj.customModuleToggle && String(charObj.customModuleToggle).trim()) {
                toggleBlocks.push({ source: charObj.name || 'Character', syntax: String(charObj.customModuleToggle) });
            }

            const enabledModIds = Array.from(enSet).sort().join(',');
            const globalToggleValues = {};
            if (db && db.globalChatVariables && typeof db.globalChatVariables === 'object') {
                for (const [gk, gv] of Object.entries(db.globalChatVariables)) {
                    if (String(gk).startsWith('toggle_') && gv !== undefined && gv !== null) {
                        globalToggleValues[gk] = String(gv);
                    }
                }
            }
            const swipeDigest = recent.map((_, i) => {
                const sw = swipeHistory[makeSwipeKey(charObj, viewCharIndex, chatObj, viewChatIndex, startOffset + i)];
                return sw && Array.isArray(sw.swipes) ? `${sw.index}/${sw.swipes.length}` : '0/1';
            }).join(',');
            const toggleSig = `${useLocalToggles}:${Object.keys(localVars).length}:${JSON.stringify(localVars)}:${JSON.stringify(globalToggleValues)}:${toggleBlocks.length}:${enabledModIds}`;
            const loreSig = `${Array.isArray(charObj.globalLore) ? charObj.globalLore.length : 0}:${Array.isArray(chatObj.localLore) ? chatObj.localLore.length : 0}:${hashLoreUid(charObj.replaceGlobalNote || '')}:${hashLoreUid(chatObj.note || '')}:${hashLoreUid(charObj.desc || '')}:${hashLoreUid(charObj.backgroundHTML || '')}`;
            const activePersonaObj = db && Array.isArray(db.personas) ? db.personas[db.selectedPersona || 0] : null;
            const personaIconVal = String((activePersonaObj && activePersonaObj.icon) || (db && db.userIcon) || '').trim();
            const personaSig = db && Array.isArray(db.personas)
                ? `${db.selectedPersona || 0}:${(activePersonaObj && activePersonaObj.name) || ''}:${personaIconVal}`
                : `0::${personaIconVal}`;
            const stateSig = `${fmIdx}:${firstMessageCount}:${JSON.stringify(scriptState)}:${swipeDigest}:${loreSig}:${personaSig}`;
            const sig = `${viewCharIndex}:${viewChatIndex}:${isPcActive}:${allMsgs.length}:${recentDigest}:${chatObj.name || ''}:${toggleSig}:${stateSig}:${Boolean(cfg.includeImages)}`;
            if (!forceFull && sig === lastSnapSig) {
                return { snapshot: null, sig };
            }

            let personaName = 'User';
            let personaPrompt = '';
            const personaIcon = personaIconVal;
            const charImage = String((charObj && charObj.image) || '').trim();
            if (activePersonaObj) {
                personaName = activePersonaObj.name || 'User';
                personaPrompt = activePersonaObj.personaPrompt || '';
            }

            const findPath = buildLookup(charObj, enabledModules, await getAssetMatchSettings(db));
            const renderCtx = buildRenderContext(charObj, chatObj, db, personaName, enabledModules, -1, allMsgs.length, allMsgs, personaPrompt, { personaIcon, charImage });
            const collector = createAssetCollector(findPath, Boolean(cfg.includeImages), renderCtx.vars.current_season_suffix || '');
            const outMsgs = [];

            const uaStats = computeUATurnStats(allMsgs);
            let greetingControls = [];
            let inferredDefaults = {};
            let botWidgetHtml = '';
            const firstMessageStyles = [];
            let pendingFirstMsg = null;
            let pendingWidgetHtml = '';
            if (charObj.firstMessage && startOffset === 0) {
                const firstRaw = fmIdx >= 0 && altGreetings[fmIdx] ? altGreetings[fmIdx] : charObj.firstMessage;
                if (firstRaw) {
                    const firstStr = String(firstRaw);
                    const greetingMeta = discoverGreetingVariables(firstStr);
                    inferredDefaults = greetingMeta.defaults;
                    const firstCtx = {
                        ...renderCtx,
                        vars: { ...renderCtx.vars },
                        tempVars: Object.create(null),
                        slots: Object.create(null),
                        chatIndex: -1,
                        msgRole: 'char',
                    };
                    let renderedFirst = renderRemoteMessage(firstStr, firstCtx);
                    const hasFirstContent = (s) => Boolean(
                        cleanProse(stripDangerousNonHtml(s)) ||
                        /<img\b|\{\{(?:img|raw|path|asset|image|emotion|inlay|inlayed)::/i.test(String(s || ''))
                    );
                    if (!hasFirstContent(renderedFirst) && /\{\{#(?:when|if|if_pure)/i.test(firstStr)) {
                        let filled = false;
                        for (const [k, v] of Object.entries(greetingMeta.defaults)) {
                            if (!Object.prototype.hasOwnProperty.call(firstCtx.vars, k)) {
                                firstCtx.vars[k] = v;
                                renderCtx.vars[k] = v;
                                filled = true;
                            }
                        }
                        if (filled) {
                            renderedFirst = renderRemoteMessage(firstStr, firstCtx);
                        }
                    }
                    greetingControls = Object.entries(greetingMeta.options)
                        .filter(([, opts]) => opts.length > 1)
                        .map(([key, opts]) => ({
                            key,
                            value: Object.prototype.hasOwnProperty.call(firstCtx.vars, key)
                                ? String(firstCtx.vars[key])
                                : String(greetingMeta.defaults[key] ?? opts[0] ?? ''),
                            options: opts,
                        }));
                    pendingFirstMsg = { renderedFirst, firstStr };
                }
            } else if (charObj.firstMessage) {
                const firstRaw = fmIdx >= 0 && altGreetings[fmIdx] ? altGreetings[fmIdx] : charObj.firstMessage;
                if (firstRaw) {
                    const firstStr = String(firstRaw);
                    const greetingMeta = discoverGreetingVariables(firstStr);
                    inferredDefaults = greetingMeta.defaults;
                    greetingControls = Object.entries(greetingMeta.options)
                        .filter(([, opts]) => opts.length > 1)
                        .map(([key, opts]) => ({
                            key,
                            value: Object.prototype.hasOwnProperty.call(renderCtx.vars, key)
                                ? String(renderCtx.vars[key])
                                : String(greetingMeta.defaults[key] ?? opts[0] ?? ''),
                            options: opts,
                        }));
                    const firstCtx = {
                        ...renderCtx,
                        vars: { ...renderCtx.vars },
                        tempVars: Object.create(null),
                        slots: Object.create(null),
                        chatIndex: -1,
                        msgRole: 'char',
                    };
                    let renderedFirst = renderRemoteMessage(firstStr, firstCtx);
                    const looksInteractiveWidget = (h) => /position\s*:\s*fixed/i.test(h) || /(?:buttons-container|side-panel|floating|risu-trigger|risu-btn)/i.test(h) || /<input\b[^>]*\btype\s*=\s*["']?(?:checkbox|radio)/i.test(h);
                    if (!looksInteractiveWidget(renderedFirst) && /\{\{#(?:when|if|if_pure)/i.test(firstStr)) {
                        let filled = false;
                        for (const [k, v] of Object.entries(greetingMeta.defaults)) {
                            if (!Object.prototype.hasOwnProperty.call(firstCtx.vars, k)) {
                                firstCtx.vars[k] = v;
                                filled = true;
                            }
                        }
                        if (filled) renderedFirst = renderRemoteMessage(firstStr, firstCtx);
                    }
                    if (renderedFirst && /<style\b/i.test(renderedFirst)) {
                        const styleMatches = renderedFirst.match(/<style\b[^>]*>[\s\S]*?<\/style>/gi);
                        if (styleMatches) {
                            for (const sm of styleMatches) firstMessageStyles.push(sm);
                        }
                    }
                    if (renderedFirst && looksInteractiveWidget(renderedFirst)) {
                        pendingWidgetHtml = renderedFirst;
                    }
                }
            }

            // Evaluate CBS chronologically so var side effects stay exact
            const renderedRecent = [];
            for (let i = 0; i < recent.length; i++) {
                const msg = recent[i];
                const msgCtx = { ...renderCtx, tempVars: Object.create(null), slots: Object.create(null), chatIndex: startOffset + i, msgRole: msg.role || 'char' };
                const renderedMsg = renderRemoteMessage(msg.data, msgCtx);
                const swEntry = swipeHistory[makeSwipeKey(charObj, viewCharIndex, chatObj, viewChatIndex, startOffset + i)];
                renderedRecent.push({
                    idx: startOffset + i,
                    msg,
                    renderedMsg,
                    swEntry,
                    turnIndex: uaStats.turnByIndex[startOffset + i] || 0,
                });
            }

            const bgParts = [];
            if (charObj.backgroundHTML) bgParts.push(String(charObj.backgroundHTML));
            for (const m of enabledModules) {
                if (m && m.backgroundEmbedding) bgParts.push(String(m.backgroundEmbedding));
            }
            for (const fms of firstMessageStyles) bgParts.push(fms);
            const evaluatedBg = bgParts.length
                ? evalCBS(bgParts.join('\n'), { ...renderCtx, tempVars: Object.create(null), slots: Object.create(null) })
                : '';

            // Resolve assets newest-first so latest status card, side drawer, and backgroundHtml get inline priority
            const recentAssetStart = Math.max(0, renderedRecent.length - 8);
            const parsedRecent = new Array(renderedRecent.length);
            if (renderedRecent.length > 0) {
                const lastIdx = renderedRecent.length - 1;
                parsedRecent[lastIdx] = await renderMessageHtmlAndText(renderedRecent[lastIdx].renderedMsg, collector);
            }
            const backgroundHtml = evaluatedBg
                ? (await resolveHtmlAssetRefs(evaluatedBg, collector)).html
                : '';
            if (pendingWidgetHtml) {
                const parsedWidget = await renderMessageHtmlAndText(pendingWidgetHtml, collector);
                botWidgetHtml = parsedWidget.html || '';
            }
            for (let i = renderedRecent.length - 2; i >= recentAssetStart; i--) {
                parsedRecent[i] = await renderMessageHtmlAndText(renderedRecent[i].renderedMsg, collector);
            }
            let parsedFirst = null;
            if (pendingFirstMsg) {
                parsedFirst = await renderMessageHtmlAndText(pendingFirstMsg.renderedFirst, collector);
            }
            for (let i = recentAssetStart - 1; i >= 0; i--) {
                parsedRecent[i] = await renderMessageHtmlAndText(renderedRecent[i].renderedMsg, collector.lazyView);
            }

            if (pendingFirstMsg && parsedFirst) {
                outMsgs.push({
                    index: -1,
                    role: 'char',
                    text: parsedFirst.text,
                    html: parsedFirst.html,
                    raw: pendingFirstMsg.firstStr,
                    images: parsedFirst.images,
                    isFirstMessage: true,
                    turnIndex: 0,
                });
            }
            for (let i = 0; i < renderedRecent.length; i++) {
                const item = renderedRecent[i];
                const parsed = parsedRecent[i] || { text: '', html: '', images: [] };
                outMsgs.push({
                    index: item.idx,
                    role: item.msg.role,
                    chatId: String(item.msg.chatId || ''),
                    text: parsed.text,
                    html: parsed.html,
                    raw: String(item.msg.data || ''),
                    images: parsed.images,
                    turnIndex: item.turnIndex,
                    swipeCount: item.swEntry && Array.isArray(item.swEntry.swipes) ? item.swEntry.swipes.length : 1,
                    swipeIndex: item.swEntry && typeof item.swEntry.index === 'number' ? item.swEntry.index : 0,
                });
            }

            const chatVariables = {};
            for (const [k, v] of Object.entries(inferredDefaults)) {
                chatVariables[k] = String(v);
            }
            for (const [k, v] of Object.entries(renderCtx.vars)) {
                if (Object.keys(chatVariables).length >= 400) break;
                const val = String(v ?? '');
                if (k === 'timetable_html_output' || k.endsWith('_html_output') || val.length > 600) continue;
                chatVariables[k] = val;
            }

            const loreEntries = collectStructuredLoreEntries(charObj, chatObj, enabledModules);
            const moduleLore = collectLorebookSummary(charObj, enabledModules, recent, chatObj);
            const moduleAssetMap = {};
            for (const m of enabledModules || []) {
                if (!m || !Array.isArray(m.assets) || !m.assets.length) continue;
                const names = m.assets
                    .map((a) => (Array.isArray(a) ? String(a[0] || '').trim() : ''))
                    .filter(Boolean);
                if (!names.length) continue;
                for (const rawKey of [m.namespace, m.name, m.id]) {
                    const k = String(rawKey || '').trim();
                    if (!k) continue;
                    moduleAssetMap[k] = names;
                    moduleAssetMap[k.toLowerCase()] = names;
                }
            }
            const loreSettings = (charObj && charObj.loreSettings && typeof charObj.loreSettings === 'object') ? charObj.loreSettings : {};
            const depthPromptObj = (charObj && charObj.depth_prompt && String(charObj.depth_prompt.prompt || '').trim())
                ? { depth: Number(charObj.depth_prompt.depth || 0), prompt: String(charObj.depth_prompt.prompt) }
                : null;

            return {
                sig,
                snapshot: {
                    charName: charObj.name || 'Character',
                    charIndex: viewCharIndex,
                    chatIndex: viewChatIndex,
                    chatUuid: String(chatObj.id || ''),
                    chatName: chatObj.name || `Chat ${viewChatIndex + 1}`,
                    isPcActive,
                    totalMessages: allMsgs.length,
                    totalTurns: uaStats.completedTurns,
                    pendingTurn: uaStats.pendingTurn,
                    fmIndex: fmIdx,
                    firstMessageCount,
                    greetingControls,
                    chatModules,
                    chatVariables,
                    useLocallySetGlobalVariables: useLocalToggles,
                    globalToggleValues,
                    localToggleValues: localVars,
                    customToggleBlocks: toggleBlocks,
                    backgroundHtml,
                    botWidgetHtml,
                    assetMap: collector.assetMap,
                    messages: outMsgs,
                    charContext: {
                        charId: String((charObj && charObj.chaId) || charObj.name || viewCharIndex),
                        name: charObj.name || 'Character',
                        lowLevelAccess: Boolean(charObj && charObj.lowLevelAccess),
                        desc: String(charObj.desc || '').slice(0, 20000),
                        personality: String(charObj.personality || '').slice(0, 4000),
                        scenario: String(charObj.scenario || '').slice(0, 4000),
                        systemPrompt: String(charObj.systemPrompt || '').slice(0, 6000),
                        moduleLore,
                        loreEntries,
                        replaceGlobalNote: String(charObj.replaceGlobalNote || ''),
                        depthPrompt: depthPromptObj,
                        memory: String((chatObj && chatObj.supaMemoryData) || ''),
                        loreDepth: Number(loreSettings.scanDepth || 10),
                        loreTokenBudget: Number(loreSettings.tokenBudget || 16000),
                        loreRecursive: loreSettings.recursiveScanning !== undefined ? Boolean(loreSettings.recursiveScanning) : true,
                        loreFullWord: Boolean(loreSettings.fullWordMatching),
                        fmIndex: fmIdx,
                        totalChatMessages: allMsgs.length,
                        note: String(chatObj.note || '').slice(0, 4000),
                        personaName,
                        personaPrompt: String(personaPrompt || '').slice(0, 16000),
                        personaIcon,
                        charImage,
                        charAssetNames: renderCtx.charAssetNames,
                        emotionNames: renderCtx.emotionNames,
                        moduleAssetMap,
                        firstMessage: String(charObj.firstMessage || ''),
                    },
                },
            };
        }

