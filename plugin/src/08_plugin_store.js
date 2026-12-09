// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
        let cachedLocalPluginStore = null;
        let cachedPcPluginsList = null;
        let cachedPcPluginsAt = 0;
        const PC_PLUGINS_CACHE_TTL_MS = 60000;
        let hostRpcSupported = false;
        let rpcLoopRunning = false;
        let rpcLoopNonce = 0;

        function computePluginScriptSig(script) {
            const s = String(script || '');
            const len = s.length;
            let h1 = 0x811c9dc5;
            const step = Math.max(1, Math.floor(len / 4096));
            for (let i = 0; i < len; i += step) {
                h1 ^= s.charCodeAt(i);
                h1 = Math.imul(h1, 0x01000193) >>> 0;
            }
            return `${len}:${h1.toString(16)}`;
        }

        async function loadPcPluginsSnapshot(forceRefresh = false) {
            if (!forceRefresh && cachedPcPluginsList && (Date.now() - cachedPcPluginsAt < PC_PLUGINS_CACHE_TTL_MS)) {
                return cachedPcPluginsList;
            }
            const db = await risuai.getDatabase(['plugins']);
            if (db === null || db === undefined) {
                throw new Error('PC RisuAI에서 데이터베이스 접근 권한(db)이 거부되었거나 대기 중입니다. PC RisuAI 창에 권한 허용 팝업이 떠 있는지 확인해 주세요.');
            }
            const raw = Array.isArray(db.plugins) ? db.plugins : [];
            const list = raw
                .filter((p) => p && p.name && p.name !== 'risumote' && p.name !== 'risustand' && typeof p.script === 'string')
                .map((p) => {
                    const script = String(p.script);
                    return {
                        name: String(p.name),
                        displayName: String(p.displayName || p.name),
                        version: String(p.version || '3.0'),
                        versionOfPlugin: String(p.versionOfPlugin || ''),
                        script,
                        scriptLen: script.length,
                        scriptSig: computePluginScriptSig(script),
                        realArg: (p.realArg && typeof p.realArg === 'object') ? p.realArg : {},
                        enabled: p.enabled !== false,
                        allowedIPC: Array.isArray(p.allowedIPC) ? p.allowedIPC : [],
                    };
                });
            cachedPcPluginsList = list;
            cachedPcPluginsAt = Date.now();
            return list;
        }

        const SL_FALLBACK_PREFIX = '__rs_sl_fb__:';
        const LPS_FALLBACK_PREFIX = '__rs_lps_fb__:';

        async function readStoreLength(store) {
            if (!store) return 0;
            if (typeof store.length === 'function') {
                return Number(await store.length()) || 0;
            }
            if (typeof store.length === 'number') {
                return Number(store.length) || 0;
            }
            if (typeof store.keys === 'function') {
                const ks = await store.keys();
                return Array.isArray(ks) ? ks.length : 0;
            }
            return 0;
        }

        async function readStoreKeys(store) {
            if (!store) return [];
            if (typeof store.keys === 'function') {
                const ks = await store.keys();
                return Array.isArray(ks) ? ks.map((k) => String(k)) : [];
            }
            if (typeof store.key === 'function') {
                const len = await readStoreLength(store);
                const out = [];
                for (let i = 0; i < len; i += 1) {
                    const k = await Promise.resolve(store.key(i)).catch(() => null);
                    if (k !== null && k !== undefined) out.push(String(k));
                }
                return out;
            }
            return [];
        }

        async function prefixedStoreKeys(prefix) {
            const ps = risuai.pluginStorage;
            if (!ps) return [];
            const allKeys = await readStoreKeys(ps);
            const out = [];
            for (const k of allKeys) {
                if (typeof k === 'string' && k.startsWith(prefix)) {
                    out.push(k.slice(prefix.length));
                }
            }
            return out;
        }

        async function prefixedStoreCall(prefix, op, args) {
            const a = Array.isArray(args) ? args : [];
            const ps = risuai.pluginStorage;
            if (op === 'getMany') {
                const out = {};
                const ks = Array.isArray(a[0]) ? [...new Set(a[0].map((k) => String(k ?? '')))] : [];
                if (ps && typeof ps.getItem === 'function') {
                    const CHUNK = 16;
                    for (let i = 0; i < ks.length; i += CHUNK) {
                        const slice = ks.slice(i, i + CHUNK);
                        const vals = await Promise.all(slice.map((k) => Promise.resolve(ps.getItem(prefix + k)).catch(() => null)));
                        for (let j = 0; j < slice.length; j += 1) out[slice[j]] = vals[j] === undefined ? null : vals[j];
                    }
                }
                return out;
            }
            if (op === 'getItem') {
                if (!ps || typeof ps.getItem !== 'function') return null;
                const v = await ps.getItem(prefix + String(a[0] ?? ''));
                return v === undefined ? null : v;
            }
            if (op === 'setItem') {
                if (!ps || typeof ps.setItem !== 'function') {
                    throw new Error('risuai.pluginStorage unavailable');
                }
                await ps.setItem(prefix + String(a[0] ?? ''), a[1]);
                return true;
            }
            if (op === 'removeItem') {
                if (!ps || typeof ps.removeItem !== 'function') {
                    throw new Error('risuai.pluginStorage unavailable');
                }
                await ps.removeItem(prefix + String(a[0] ?? ''));
                return true;
            }
            if (op === 'clear') {
                if (!ps || typeof ps.removeItem !== 'function') {
                    throw new Error('risuai.pluginStorage unavailable');
                }
                const ks = await prefixedStoreKeys(prefix);
                for (const k of ks) {
                    await ps.removeItem(prefix + k);
                }
                return true;
            }
            if (op === 'keys') return await prefixedStoreKeys(prefix);
            if (op === 'key') {
                const ks = await prefixedStoreKeys(prefix);
                return ks[Number(a[0] || 0)] ?? null;
            }
            if (op === 'length') return (await prefixedStoreKeys(prefix)).length;
            return null;
        }

        async function getSharedLocalPluginStore() {
            if (!cachedLocalPluginStore && typeof risuai.getLocalPluginStorage === 'function') {
                try {
                    cachedLocalPluginStore = await risuai.getLocalPluginStorage();
                } catch (_) {
                    cachedLocalPluginStore = null;
                }
            }
            return cachedLocalPluginStore;
        }

        const isProtectedBridgeStorageKey = (rawKey) => {
            const k = String(rawKey ?? '');
            return k === STORAGE_KEY || k.startsWith('risumote_') || k.startsWith('risustand_') || k.startsWith('__rm_bridge_') || k.startsWith('__rs_bridge_');
        };

        async function executeHostRpcCall(op, args) {
            const a = Array.isArray(args) ? args : [];
            const kindOp = String(op || '');

            // 1) Shared RisuAI pluginStorage singleton (protect RisuMote bridge config, token, and WAL keys)
            if (kindOp === 'pluginStorage.getItem') {
                const key = String(a[0] ?? '');
                if (isProtectedBridgeStorageKey(key)) return null;
                const val = risuai.pluginStorage && risuai.pluginStorage.getItem ? await risuai.pluginStorage.getItem(key) : null;
                return val === undefined ? null : val;
            }
            if (kindOp === 'pluginStorage.getMany') {
                const out = {};
                const ks = Array.isArray(a[0]) ? [...new Set(a[0].map((k) => String(k ?? '')).filter((k) => !isProtectedBridgeStorageKey(k)))] : [];
                if (risuai.pluginStorage && risuai.pluginStorage.getItem) {
                    const CHUNK = 16;
                    for (let i = 0; i < ks.length; i += CHUNK) {
                        const slice = ks.slice(i, i + CHUNK);
                        const vals = await Promise.all(slice.map((k) => risuai.pluginStorage.getItem(k).catch(() => null)));
                        for (let j = 0; j < slice.length; j++) out[slice[j]] = vals[j] === undefined ? null : vals[j];
                    }
                }
                return out;
            }
            if (kindOp === 'pluginStorage.setItem') {
                if (!risuai.pluginStorage || typeof risuai.pluginStorage.setItem !== 'function') {
                    throw new Error('risuai.pluginStorage unavailable');
                }
                const key = String(a[0] ?? '');
                if (isProtectedBridgeStorageKey(key)) throw new Error('Protected pluginStorage key');
                await risuai.pluginStorage.setItem(key, a[1]);
                return true;
            }
            if (kindOp === 'pluginStorage.setMany') {
                if (!risuai.pluginStorage || typeof risuai.pluginStorage.setItem !== 'function') {
                    throw new Error('risuai.pluginStorage unavailable');
                }
                const pairs = Array.isArray(a[0]) ? a[0] : [];
                for (const pair of pairs) {
                    if (Array.isArray(pair)) {
                        const key = String(pair[0] ?? '');
                        if (isProtectedBridgeStorageKey(key)) continue;
                        await risuai.pluginStorage.setItem(key, pair[1]);
                    }
                }
                return true;
            }
            if (kindOp === 'pluginStorage.removeItem') {
                if (!risuai.pluginStorage || typeof risuai.pluginStorage.removeItem !== 'function') {
                    throw new Error('risuai.pluginStorage unavailable');
                }
                const key = String(a[0] ?? '');
                if (isProtectedBridgeStorageKey(key)) return true;
                await risuai.pluginStorage.removeItem(key);
                return true;
            }
            if (kindOp === 'pluginStorage.clear') {
                if (!risuai.pluginStorage || typeof risuai.pluginStorage.removeItem !== 'function') {
                    throw new Error('risuai.pluginStorage unavailable');
                }
                const ks = (await readStoreKeys(risuai.pluginStorage)).filter((k) => !isProtectedBridgeStorageKey(k));
                for (const k of ks) {
                    await risuai.pluginStorage.removeItem(k);
                }
                return true;
            }
            if (kindOp === 'pluginStorage.keys') {
                return (await readStoreKeys(risuai.pluginStorage)).filter((k) => !isProtectedBridgeStorageKey(k));
            }
            if (kindOp === 'pluginStorage.key') {
                const ks = (await readStoreKeys(risuai.pluginStorage)).filter((k) => !isProtectedBridgeStorageKey(k));
                return ks[Number(a[0] || 0)] ?? null;
            }
            if (kindOp === 'pluginStorage.length') {
                return (await readStoreKeys(risuai.pluginStorage)).filter((k) => !isProtectedBridgeStorageKey(k)).length;
            }

            // 2) Shared safeLocalStorage (falls back to prefixed pluginStorage if unavailable)
            if (kindOp === 'safeLocalStorage.getMany') {
                const sl = risuai.safeLocalStorage;
                if (!sl || typeof sl.getItem !== 'function') {
                    return await prefixedStoreCall(SL_FALLBACK_PREFIX, 'getMany', a);
                }
                const out = {};
                const ks = Array.isArray(a[0]) ? [...new Set(a[0].map((k) => String(k ?? '')))] : [];
                const CHUNK = 16;
                for (let i = 0; i < ks.length; i += CHUNK) {
                    const slice = ks.slice(i, i + CHUNK);
                    const vals = await Promise.all(slice.map((k) => Promise.resolve(sl.getItem(k)).catch(() => null)));
                    for (let j = 0; j < slice.length; j++) out[slice[j]] = vals[j] === undefined ? null : vals[j];
                }
                return out;
            }
            if (kindOp.startsWith('safeLocalStorage.')) {
                const m = kindOp.slice(17);
                const sl = risuai.safeLocalStorage;
                if (!sl || typeof sl.getItem !== 'function' || typeof sl.setItem !== 'function') {
                    return await prefixedStoreCall(SL_FALLBACK_PREFIX, m, a);
                }
                if (m === 'keys') return await readStoreKeys(sl);
                if (m === 'length') return await readStoreLength(sl);
                if (m === 'key') {
                    if (typeof sl.key === 'function') return await sl.key(Number(a[0] || 0));
                    const ks = await readStoreKeys(sl);
                    return ks[Number(a[0] || 0)] ?? null;
                }
                if (typeof sl[m] === 'function') {
                    if (m === 'setItem') { await sl.setItem(String(a[0] ?? ''), String(a[1] ?? '')); return true; }
                    if (m === 'removeItem' || m === 'clear') { await sl[m](...a); return true; }
                    return await sl[m](...a);
                }
                return null;
            }

            // 3) Shared getLocalPluginStorage() (falls back to prefixed pluginStorage if unavailable)
            if (kindOp === 'localPluginStorage.getMany') {
                const lps = await getSharedLocalPluginStore();
                if (!lps || typeof lps.getItem !== 'function') {
                    return await prefixedStoreCall(LPS_FALLBACK_PREFIX, 'getMany', a);
                }
                const out = {};
                const ks = Array.isArray(a[0]) ? [...new Set(a[0].map((k) => String(k ?? '')))] : [];
                const CHUNK = 16;
                for (let i = 0; i < ks.length; i += CHUNK) {
                    const slice = ks.slice(i, i + CHUNK);
                    const vals = await Promise.all(slice.map((k) => Promise.resolve(lps.getItem(k)).catch(() => null)));
                    for (let j = 0; j < slice.length; j++) out[slice[j]] = vals[j] === undefined ? null : vals[j];
                }
                return out;
            }
            if (kindOp.startsWith('localPluginStorage.')) {
                const m = kindOp.slice(19);
                const lps = await getSharedLocalPluginStore();
                if (!lps || typeof lps.getItem !== 'function' || typeof lps.setItem !== 'function') {
                    return await prefixedStoreCall(LPS_FALLBACK_PREFIX, m, a);
                }
                if (m === 'keys') return await readStoreKeys(lps);
                if (m === 'length') return await readStoreLength(lps);
                if (m === 'key') {
                    if (typeof lps.key === 'function') return await lps.key(Number(a[0] || 0));
                    const ks = await readStoreKeys(lps);
                    return ks[Number(a[0] || 0)] ?? null;
                }
                if (typeof lps[m] === 'function') {
                    if (m === 'setItem') { await lps.setItem(String(a[0] ?? ''), a[1]); return true; }
                    if (m === 'removeItem' || m === 'clear') { await lps[m](...a); return true; }
                    return await lps[m](...a);
                }
                return null;
            }

            // 4) Direct RisuAI DB Read / Write (dbWrite permission)
            if (kindOp === 'bridge.selectTarget') {
                const nextChar = Number(a[0]);
                const nextChat = Number(a[1]);
                if (!applyTargetSelection(nextChar, nextChat)) {
                    throw new Error('Invalid target character/chat index');
                }
                return { ok: true, charIndex: viewCharIndex, chatIndex: viewChatIndex };
            }
            const buildSlimCharacterMeta = (ch, cIdx) => {
                if (!ch || typeof ch !== 'object') return null;
                return {
                    name: ch.name || '',
                    chaId: ch.chaId ? String(ch.chaId) : String(cIdx),
                    lowLevelAccess: Boolean(ch.lowLevelAccess),
                    desc: String(ch.desc || ''),
                    firstMessage: String(ch.firstMessage || ''),
                    backgroundHTML: String(ch.backgroundHTML || ''),
                    globalLore: Array.isArray(ch.globalLore) ? ch.globalLore : [],
                    triggerscript: Array.isArray(ch.triggerscript) ? ch.triggerscript : [],
                    customscript: Array.isArray(ch.customscript) ? ch.customscript : [],
                    customScripts: Array.isArray(ch.customScripts) ? ch.customScripts : [],
                    additionalAssets: Array.isArray(ch.additionalAssets) ? ch.additionalAssets : [],
                    emotionImages: Array.isArray(ch.emotionImages) ? ch.emotionImages : [],
                    customModuleToggle: String(ch.customModuleToggle || ''),
                };
            };
            const collectActiveModulesFromDb = (db, chatObj, { includeHeavy = true } = {}) => {
                const enSet = new Set([
                    ...(db && Array.isArray(db.enabledModules) ? db.enabledModules.map(String) : []),
                    ...(chatObj && Array.isArray(chatObj.modules) ? chatObj.modules.map(String) : []),
                ]);
                const rawMods = (db && Array.isArray(db.modules)) ? db.modules : [];
                const modules = [];
                const seenIds = new Set();
                for (const m of rawMods) {
                    if (!m || !enSet.has(String(m.id))) continue;
                    const mid = String(m.id);
                    if (seenIds.has(mid)) continue;
                    seenIds.add(mid);
                    const modOut = {
                        id: mid,
                        name: String(m.name || mid),
                        namespace: String(m.namespace || ''),
                        lowLevelAccess: Boolean(m.lowLevelAccess),
                        trigger: Array.isArray(m.trigger) ? m.trigger : [],
                        regex: Array.isArray(m.regex) ? m.regex : (Array.isArray(m.customScripts) ? m.customScripts : []),
                        customScripts: Array.isArray(m.customScripts) ? m.customScripts : [],
                        defaultVariables: (m.defaultVariables && typeof m.defaultVariables === 'object') ? m.defaultVariables : {},
                        assets: Array.isArray(m.assets) ? m.assets : [],
                        customModuleToggle: String(m.customModuleToggle || ''),
                    };
                    if (includeHeavy) {
                        modOut.lorebook = Array.isArray(m.lorebook) ? m.lorebook : [];
                        modOut.backgroundEmbedding = String(m.backgroundEmbedding || '');
                    }
                    modules.push(modOut);
                }
                return modules;
            };
            if (kindOp === 'db.getCharacterDisplayMeta') {
                const cIdx = Number(a[0]);
                const ch = await risuai.getCharacterFromIndex(cIdx);
                if (!ch || typeof ch !== 'object') return null;
                if (ch.chaId) charIdByIndex.set(cIdx, String(ch.chaId));
                return buildSlimCharacterMeta(ch, cIdx);
            }
            if (kindOp === 'db.getDisplayLuaBundle') {
                const cIdx = Number(a[0]);
                const chIdx = Number(a[1]);
                const ch = cIdx >= 0 ? await risuai.getCharacterFromIndex(cIdx) : null;
                if (ch && ch.chaId) charIdByIndex.set(cIdx, String(ch.chaId));
                let rawChat = (ch && Array.isArray(ch.chats) && chIdx >= 0 && chIdx < ch.chats.length)
                    ? ch.chats[chIdx]
                    : null;
                if (!rawChat && cIdx >= 0 && chIdx >= 0) {
                    rawChat = await risuai.getChatFromIndex(cIdx, chIdx).catch(() => null);
                }
                const chatObj = ensureStableChatAndMessageIds(ch, cIdx, rawChat, chIdx);
                const db = await risuai.getDatabase([
                    'modules',
                    'enabledModules',
                    'globalChatVariables',
                    'templateDefaultVariables',
                    'customscript',
                ]);
                return {
                    charObj: buildSlimCharacterMeta(ch, cIdx),
                    chatObj,
                    modules: collectActiveModulesFromDb(db, chatObj, { includeHeavy: false }),
                    // Global display regex, so the relay can re-apply it after Lua editDisplay.
                    globalDisplayScripts: (db && Array.isArray(db.customscript))
                        ? db.customscript.filter((sc) => sc && sc.type === 'editdisplay')
                        : [],
                    globalChatVariables: (db && db.globalChatVariables && typeof db.globalChatVariables === 'object') ? db.globalChatVariables : {},
                    templateDefaultVariables: String((db && db.templateDefaultVariables) || ''),
                    charLowLevelAccess: Boolean(ch && ch.lowLevelAccess),
                };
            }
            if (kindOp === 'db.getCurrentIndices') {
                const charIndex = await risuai.getCurrentCharacterIndex();
                const chatIndex = charIndex >= 0 ? await risuai.getCurrentChatIndex() : -1;
                return { charIndex, chatIndex, viewCharIndex, viewChatIndex };
            }
            if (kindOp === 'db.getCharacter') {
                const cIdx = Number(a[0]);
                const ch = await risuai.getCharacterFromIndex(cIdx);
                if (ch && ch.chaId) charIdByIndex.set(cIdx, String(ch.chaId));
                if (ch && Array.isArray(ch.chats)) {
                    for (let ci = 0; ci < ch.chats.length; ci++) {
                        ensureStableChatAndMessageIds(ch, cIdx, ch.chats[ci], ci);
                    }
                }
                return ch;
            }
            if (kindOp === 'db.setCharacter') {
                return await writeCharacterVerified(Number(a[0]), a[1]);
            }
            if (kindOp === 'db.getChat') {
                const cIdx = Number(a[0]);
                const chIdx = Number(a[1]);
                const chat = await risuai.getChatFromIndex(cIdx, chIdx);
                let chaId = charIdByIndex.get(cIdx) || '';
                if (!chaId && (!chat || !chat.id)) {
                    const ch = await risuai.getCharacterFromIndex(cIdx).catch(() => null);
                    if (ch && ch.chaId) {
                        chaId = String(ch.chaId);
                        charIdByIndex.set(cIdx, chaId);
                    }
                }
                return ensureStableChatAndMessageIds(chaId ? { chaId } : null, cIdx, chat, chIdx);
            }
            if (kindOp === 'db.setChat') {
                return await writeChatVerified(Number(a[0]), Number(a[1]), a[2]);
            }
            if (kindOp === 'db.getDatabase') {
                return await risuai.getDatabase(a[0] === undefined ? 'all' : a[0]);
            }
            if (kindOp === 'db.setDatabaseLite') {
                await risuai.setDatabaseLite(a[0] || {});
                cachedSnapDb = null;
                lastSnapSig = '';
                lastCatalogSig = '';
                setTimeout(() => pollOnce(true), 80);
                return true;
            }
            if (kindOp === 'db.setDatabase') {
                if (typeof risuai.setDatabase === 'function') await risuai.setDatabase(a[0] || {});
                else await risuai.setDatabaseLite(a[0] || {});
                cachedSnapDb = null;
                lastSnapSig = '';
                lastCatalogSig = '';
                setTimeout(() => pollOnce(true), 80);
                return true;
            }
            if (kindOp === 'db.listPluginsMeta') {
                const list = await loadPcPluginsSnapshot(a[0] !== false);
                return list.map(({ script, ...meta }) => meta);
            }
            if (kindOp === 'db.getPluginScriptChunk') {
                const targetName = String(a[0] || '');
                const offset = Math.max(0, Number(a[1]) || 0);
                const maxChars = Math.max(65536, Math.min(2000000, Number(a[2]) || 1500000));
                let list = await loadPcPluginsSnapshot(false);
                let found = list.find((p) => p.name === targetName);
                if (!found && offset === 0) {
                    list = await loadPcPluginsSnapshot(true);
                    found = list.find((p) => p.name === targetName);
                }
                if (!found) return null;
                const chunk = found.script.slice(offset, offset + maxChars);
                return {
                    name: found.name,
                    chunk,
                    offset,
                    totalLen: found.script.length,
                    scriptSig: found.scriptSig,
                    eof: (offset + chunk.length) >= found.script.length,
                };
            }
            if (kindOp === 'db.getPlugins') {
                const list = await loadPcPluginsSnapshot(true);
                return list.map((p) => ({
                    name: p.name,
                    displayName: p.displayName,
                    version: p.version,
                    versionOfPlugin: p.versionOfPlugin,
                    script: p.script,
                    realArg: p.realArg,
                    enabled: p.enabled,
                    allowedIPC: p.allowedIPC,
                }));
            }
            if (kindOp === 'db.reloadPcPlugins') {
                cachedPcPluginsList = null;
                cachedPcPluginsAt = 0;
                try {
                    if (hasWalStorageBackend()) {
                        await risuai.pluginStorage.setItem(CHAT_WAL_RELOAD_MARKER_KEY, String(Date.now()));
                    }
                } catch (_) {}
                setTimeout(() => {
                    try {
                        if (typeof risuai.loadPlugins === 'function') {
                            Promise.resolve(risuai.loadPlugins()).catch(() => {});
                        }
                    } catch (_) {}
                }, 120);
                return true;
            }
            if (kindOp === 'db.getActiveModules') {
                const cIdx = Number(a[0]);
                const chIdx = Number(a[1]);
                const charObj = cIdx >= 0 ? await risuai.getCharacterFromIndex(cIdx) : null;
                const chatObj = (cIdx >= 0 && chIdx >= 0) ? await risuai.getChatFromIndex(cIdx, chIdx) : null;
                const db = await risuai.getDatabase([
                    'modules',
                    'enabledModules',
                    'globalChatVariables',
                    'templateDefaultVariables',
                ]);
                const modules = collectActiveModulesFromDb(db, chatObj, { includeHeavy: true });
                return {
                    modules,
                    globalChatVariables: (db && db.globalChatVariables && typeof db.globalChatVariables === 'object') ? db.globalChatVariables : {},
                    templateDefaultVariables: String((db && db.templateDefaultVariables) || ''),
                    charLowLevelAccess: Boolean(charObj && charObj.lowLevelAccess),
                };
            }
            if (kindOp === 'db.getImageGenConfig') {
                const db = await risuai.getDatabase([
                    'sdProvider',
                    'NAIImgUrl',
                    'NAIApiKey',
                    'NAIImgModel',
                    'NAIImgConfig',
                    'NAII2I',
                    'comfyUiUrl',
                    'comfyConfig',
                    'webUiUrl',
                    'sdSteps',
                    'sdCFG',
                    'sdConfig',
                    'openAIKey',
                    'dallEQuality',
                ]);
                return {
                    sdProvider: String((db && db.sdProvider) || ''),
                    NAIImgUrl: String((db && db.NAIImgUrl) || ''),
                    NAIApiKey: String((db && db.NAIApiKey) || ''),
                    NAIImgModel: String((db && db.NAIImgModel) || ''),
                    NAIImgConfig: (db && db.NAIImgConfig && typeof db.NAIImgConfig === 'object') ? db.NAIImgConfig : {},
                    NAII2I: Boolean(db && db.NAII2I),
                    comfyUiUrl: String((db && db.comfyUiUrl) || ''),
                    comfyConfig: (db && db.comfyConfig && typeof db.comfyConfig === 'object') ? db.comfyConfig : {},
                    webUiUrl: String((db && db.webUiUrl) || ''),
                    sdSteps: Number((db && db.sdSteps) || 25),
                    sdCFG: Number((db && db.sdCFG) || 7),
                    sdConfig: (db && db.sdConfig && typeof db.sdConfig === 'object') ? db.sdConfig : {},
                    openAIKey: String((db && db.openAIKey) || ''),
                    dallEQuality: String((db && db.dallEQuality) || 'standard'),
                };
            }
            if (kindOp === 'db.getCharacterImageAssets') {
                const cIdx = Number(a[0]);
                const ch = await risuai.getCharacterFromIndex(cIdx);
                if (!ch || typeof ch !== 'object') return null;
                const assets = [];
                const seenPaths = new Set();
                const mediaRx = /(?:^|\.)(?:mp3|wav|ogg|mp4|webm|m4a|flac)$/i;
                const pushAsset = (rawName, rawPath, kind, rawExt = '') => {
                    if (assets.length >= 300) return;
                    const p = String(rawPath || '').trim();
                    if (!p || seenPaths.has(p)) return;
                    const nm = String(rawName || '').trim();
                    const ex = String(rawExt || '').trim();
                    if (kind === 'additional' && (mediaRx.test(ex) || mediaRx.test(nm) || mediaRx.test(p))) return;
                    seenPaths.add(p);
                    assets.push({ name: nm || p, path: p, kind });
                };
                if (typeof ch.image === 'string' && ch.image.trim()) {
                    pushAsset('기본 아이콘', ch.image, 'main');
                }
                if (Array.isArray(ch.emotionImages)) {
                    for (const e of ch.emotionImages) {
                        if (Array.isArray(e)) pushAsset(e[0], e[1], 'emotion', e[2]);
                    }
                }
                if (Array.isArray(ch.additionalAssets)) {
                    for (const item of ch.additionalAssets) {
                        if (Array.isArray(item)) pushAsset(item[0], item[1], 'additional', item[2]);
                    }
                }
                return {
                    chaId: String(ch.chaId || cIdx),
                    name: String(ch.name || ''),
                    image: typeof ch.image === 'string' ? ch.image : '',
                    assets,
                };
            }
            if (kindOp === 'asset.readImage') {
                const targetPath = String(a[0] || '').trim();
                if (!targetPath || /^\[\[RS/i.test(targetPath) || typeof risuai.readImage !== 'function') return null;
                let raw = null;
                try {
                    raw = await risuai.readImage(targetPath);
                } catch (_) {
                    return null;
                }
                if (!raw) return null;
                const bytes = raw instanceof Uint8Array
                    ? raw
                    : ArrayBuffer.isView(raw)
                    ? new Uint8Array(raw.buffer, raw.byteOffset, raw.byteLength)
                    : raw instanceof ArrayBuffer
                    ? new Uint8Array(raw)
                    : new Uint8Array(Object.values(raw));
                if (!bytes.length) return null;
                return { __b64: uint8ToBase64(bytes), mime: detectImageMime(bytes, targetPath) };
            }
            if (kindOp === 'asset.saveAsset') {
                const payload = (a[0] && typeof a[0] === 'object') ? a[0] : {};
                if (!payload.__b64 || typeof risuai.saveAsset !== 'function') return '';
                const bytes = base64ToUint8(payload.__b64);
                const savedPath = await risuai.saveAsset(bytes);
                lastSnapSig = '';
                return String(savedPath || '');
            }
            if (kindOp === 'asset.readInlay') {
                const inlayId = String(a[0] || '').trim();
                if (!inlayId || typeof risuai.readInlay !== 'function') return null;
                try {
                    return (await risuai.readInlay(inlayId)) || null;
                } catch (_) {
                    return null;
                }
            }
            if (kindOp === 'asset.createInlay') {
                const payload = (a[0] && typeof a[0] === 'object') ? a[0] : {};
                if (typeof risuai.createInlay !== 'function') return null;
                const dataArg = payload.kind === 'dataUri' ? String(payload.dataUri || '') : base64ToUint8(payload.__b64 || '');
                const opts = payload.name ? { name: String(payload.name) } : undefined;
                const inlayId = await risuai.createInlay(dataArg, opts);
                if (inlayId) {
                    assetDataCache.delete('inlay:' + inlayId);
                    lastSnapSig = '';
                }
                return inlayId ? String(inlayId) : null;
            }

            throw new Error(`Unsupported host RPC op: ${kindOp}`);
        }

