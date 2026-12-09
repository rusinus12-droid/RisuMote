// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
        async function writeCharacterVerified(cIdx, charObj) {
            const ci = Number(cIdx);
            if (!Number.isInteger(ci) || ci < 0 || !charObj || typeof charObj !== 'object') {
                throw new Error('유효하지 않은 캐릭터 저장 대상입니다.');
            }
            const nextChats = Array.isArray(charObj.chats) ? charObj.chats : [];
            let prevChats = [];
            try {
                const prevChar = await risuai.getCharacterFromIndex(ci);
                if (prevChar && typeof prevChar === 'object') {
                    const cid = String(prevChar.chaId || charObj.chaId || ci);
                    prevChats = Array.isArray(prevChar.chats) ? prevChar.chats : [];
                    const nextIdSet = new Set(nextChats.map((c) => String((c && c.id) || '')).filter(Boolean));
                    const deletedIds = [];
                    for (const pc of prevChats) {
                        const pid = pc && pc.id ? String(pc.id) : '';
                        if (pid && !nextIdSet.has(pid)) deletedIds.push(pid);
                    }
                    if (deletedIds.length) {
                        await clearChatWalForChar(cid, deletedIds);
                        for (const did of deletedIds) {
                            unpersistedChars.delete(makeChatWalKey(cid, did));
                        }
                    }
                    await loadChatWalIndex();
                    let walReindexed = false;
                    for (const we of Object.values(chatWalIndex)) {
                        if (!we || String(we.chaId || '') !== cid) continue;
                        const newIdx = nextChats.findIndex((nc) => nc && String(nc.id || '') === String(we.chatId || ''));
                        if (newIdx >= 0 && we.chatIndex !== newIdx) {
                            we.chatIndex = newIdx;
                            walReindexed = true;
                        }
                    }
                    if (walReindexed) await saveChatWalIndexLocked();
                }
            } catch (_) {}
            await risuai.setCharacterToIndex(ci, charObj);
            const verified = await risuai.getCharacterFromIndex(ci);
            if (!verified || typeof verified !== 'object') {
                throw new Error('PC RisuAI 캐릭터 저장 검증 실패: dbWrite 권한을 확인해 주세요.');
            }
            const chats = Array.isArray(verified.chats) ? verified.chats : [];
            const chIdx = typeof verified.chatPage === 'number' && verified.chatPage >= 0 && verified.chatPage < chats.length
                ? verified.chatPage
                : 0;
            const changedTargets = [];
            for (let vIdx = 0; vIdx < chats.length; vIdx += 1) {
                const vc = chats[vIdx];
                if (!vc || typeof vc !== 'object') continue;
                const vcId = String(vc.id || '').trim();
                const prevMatch = vcId
                    ? prevChats.find((pc) => pc && String(pc.id || '').trim() === vcId)
                    : (prevChats[vIdx] && !String(prevChats[vIdx].id || '').trim() ? prevChats[vIdx] : null);
                const isNew = !prevMatch;
                const changed = isNew || !walFingerprintsEqual(computeChatWalFingerprint(vc), computeChatWalFingerprint(prevMatch));
                if (changed) {
                    changedTargets.push({
                        idx: vIdx,
                        chat: vc,
                        prevChatBeforeWrite: prevMatch ? JSON.parse(JSON.stringify(prevMatch)) : null,
                        isNewChat: isNew,
                    });
                }
            }
            if (!changedTargets.length && chats[chIdx]) {
                changedTargets.push({
                    idx: chIdx,
                    chat: chats[chIdx],
                    prevChatBeforeWrite: null,
                    isNewChat: false,
                });
            }
            let persistInfo = null;
            for (const target of changedTargets) {
                const info = await trackCharPersistence(ci, target.idx, target.chat, verified, {
                    prevChatBeforeWrite: target.prevChatBeforeWrite,
                    isNewChat: target.isNewChat,
                });
                if (persistInfo === null || target.idx === chIdx) {
                    persistInfo = info;
                }
            }
            if (!persistInfo) {
                persistInfo = await trackCharPersistence(ci, chIdx, chats[chIdx] || null, verified, {
                    prevChatBeforeWrite: null,
                    isNewChat: false,
                });
            }
            cachedSnapDb = null;
            lastSnapSig = '';
            lastCatalogSig = '';
            setTimeout(() => pollOnce(true), 80);
            return { ok: true, ...persistInfo };
        }

        async function reconcileChatWalOnBoot() {
            if (!hasWalStorageBackend()) return;
            let isHotReload = false;
            try {
                let rawReload = await risuai.pluginStorage.getItem(CHAT_WAL_RELOAD_MARKER_KEY);
                if (!rawReload) rawReload = await risuai.pluginStorage.getItem(LEGACY_CHAT_WAL_RELOAD_MARKER_KEY);
                if (rawReload) {
                    await removePluginStorageKey(CHAT_WAL_RELOAD_MARKER_KEY);
                    await removePluginStorageKey(LEGACY_CHAT_WAL_RELOAD_MARKER_KEY);
                    const reloadAt = Number(rawReload);
                    if (Number.isFinite(reloadAt) && reloadAt > 0 && (Date.now() - reloadAt) < 30000) {
                        isHotReload = true;
                    }
                }
            } catch (_) {}
            await loadChatWalIndex();
            const entries = Object.values(chatWalIndex);
            if (!entries.length) return;

            const findCharAndIndex = async (walEntry) => {
                const hintedIdx = Number(walEntry.charIndex);
                const targetChaId = String(walEntry.chaId || '');
                if (Number.isInteger(hintedIdx) && hintedIdx >= 0) {
                    const ch = await risuai.getCharacterFromIndex(hintedIdx).catch(() => null);
                    if (ch && String(ch.chaId || hintedIdx) === targetChaId) {
                        return { cIdx: hintedIdx, charObj: ch };
                    }
                }
                for (let i = 0; i < 2000; i += 1) {
                    const ch = await risuai.getCharacterFromIndex(i).catch(() => null);
                    if (!ch) break;
                    if (String(ch.chaId || i) === targetChaId) {
                        return { cIdx: i, charObj: ch };
                    }
                }
                return { cIdx: -1, charObj: null };
            };

            let indexDirty = false;
            const removeEntryLocked = async (walKey) => {
                delete chatWalIndex[walKey];
                indexDirty = true;
                try { await removePluginStorageKey(CHAT_WAL_ITEM_PREFIX + walKey); } catch (_) {}
                try { await removePluginStorageKey(LEGACY_CHAT_WAL_ITEM_PREFIX + walKey); } catch (_) {}
            };

            for (const walEntry of entries) {
                if (!walEntry || !walEntry.walKey) continue;
                const walKey = String(walEntry.walKey);
                let payload = null;
                try {
                    let rawItem = await risuai.pluginStorage.getItem(CHAT_WAL_ITEM_PREFIX + walKey);
                    if (!rawItem) rawItem = await risuai.pluginStorage.getItem(LEGACY_CHAT_WAL_ITEM_PREFIX + walKey);
                    payload = rawItem ? (typeof rawItem === 'string' ? JSON.parse(rawItem) : rawItem) : null;
                } catch (_) {
                    payload = null;
                }
                if (!payload || typeof payload !== 'object' || !payload.chatObj || !Array.isArray(payload.chatObj.message)) {
                    await removeEntryLocked(walKey);
                    continue;
                }
                const { cIdx, charObj } = await findCharAndIndex(walEntry);
                if (cIdx < 0 || !charObj) {
                    await removeEntryLocked(walKey);
                    continue;
                }
                const cid = String(charObj.chaId || walEntry.chaId || cIdx);
                charIdByIndex.set(cIdx, cid);
                const chats = Array.isArray(charObj.chats) ? charObj.chats : [];
                let chIdx = chats.findIndex((c) => c && String(c.id || '') === String(walEntry.chatId || ''));
                if (chIdx < 0 && Number.isInteger(walEntry.chatIndex) && walEntry.chatIndex >= 0 && walEntry.chatIndex < chats.length) {
                    const atHint = chats[walEntry.chatIndex];
                    if (atHint && (!atHint.id || String(atHint.id) === String(walEntry.chatId || ''))) {
                        chIdx = walEntry.chatIndex;
                    }
                }

                // Recover missing branch/chat from WAL whenever its chat UUID is absent on PC (intentional deletes clear WAL).
                if (chIdx < 0) {
                    try {
                        const updatedChar = JSON.parse(JSON.stringify(charObj));
                        if (!Array.isArray(updatedChar.chats)) updatedChar.chats = [];
                        updatedChar.chats.push(payload.chatObj);
                        if (typeof updatedChar.chatPage !== 'number' || updatedChar.chatPage < 0) {
                            updatedChar.chatPage = updatedChar.chats.length - 1;
                        }
                        await risuai.setCharacterToIndex(cIdx, updatedChar);
                        const insertedIdx = updatedChar.chats.length - 1;
                        const msgs = payload.chatObj.message;
                        unpersistedChars.set(walKey, {
                            charIndex: cIdx,
                            chaId: cid,
                            charName: String(charObj.name || walEntry.charName || ''),
                            chatIndex: insertedIdx,
                            chatId: String(payload.chatObj.id || walEntry.chatId || ''),
                            chatName: String(payload.chatObj.name || walEntry.chatName || ''),
                            messageCount: msgs.length,
                            turnCount: computeUATurnStats(msgs).completedTurns,
                            walProtected: true,
                            walFailed: false,
                            autoReplayedAt: Date.now(),
                            updatedAt: Date.now(),
                        });
                        if (chatWalIndex[walKey]) {
                            chatWalIndex[walKey].chatIndex = insertedIdx;
                            chatWalIndex[walKey].conflict = false;
                            indexDirty = true;
                        }
                        console.log('[RisuMote] Auto-replayed missing WAL chat/branch into PC RAM:', walEntry.charName, walEntry.chatName);
                    } catch (err) {
                        console.warn('[RisuMote] WAL missing chat replay failed:', err && err.message ? err.message : err);
                    }
                    continue;
                }

                const pcChat = await risuai.getChatFromIndex(cIdx, chIdx).catch(() => null);
                if (!pcChat || !Array.isArray(pcChat.message)) continue;

                if (isChatAtOrAheadOfWal(pcChat, payload.chatObj, payload.tailFingerprint)) {
                    if (
                        isHotReload &&
                        pcChat.message.length === payload.chatObj.message.length &&
                        walFingerprintsEqual(computeChatWalFingerprint(pcChat), payload.tailFingerprint)
                    ) {
                        const msgs = pcChat.message;
                        unpersistedChars.set(walKey, {
                            charIndex: cIdx,
                            chaId: cid,
                            charName: String(charObj.name || walEntry.charName || ''),
                            chatIndex: chIdx,
                            chatId: String(pcChat.id || walEntry.chatId || ''),
                            chatName: String(pcChat.name || walEntry.chatName || ''),
                            messageCount: msgs.length,
                            turnCount: computeUATurnStats(msgs).completedTurns,
                            walProtected: true,
                            walFailed: false,
                            autoReplayedAt: 0,
                            updatedAt: Date.now(),
                        });
                        continue;
                    }
                    await removeEntryLocked(walKey);
                    continue;
                }

                const baseMatches = Boolean(payload.baseFingerprint && walFingerprintsEqual(computeChatWalFingerprint(pcChat), payload.baseFingerprint));
                const strictPrefix = isStrictPrefixChat(pcChat, payload.chatObj);
                if (strictPrefix || baseMatches) {
                    try {
                        await risuai.setChatToIndex(cIdx, chIdx, payload.chatObj);
                        const verified = await risuai.getChatFromIndex(cIdx, chIdx).catch(() => null);
                        const verifiedOk = Boolean(
                            verified &&
                            Array.isArray(verified.message) &&
                            verified.message.length === payload.chatObj.message.length
                        );
                        if (!verifiedOk) {
                            throw new Error('read-back verification mismatch');
                        }
                        const msgs = verified.message;
                        unpersistedChars.set(walKey, {
                            charIndex: cIdx,
                            chaId: cid,
                            charName: String(charObj.name || walEntry.charName || ''),
                            chatIndex: chIdx,
                            chatId: String(verified.id || walEntry.chatId || ''),
                            chatName: String(verified.name || walEntry.chatName || ''),
                            messageCount: msgs.length,
                            turnCount: computeUATurnStats(msgs).completedTurns,
                            walProtected: true,
                            walFailed: false,
                            autoReplayedAt: Date.now(),
                            updatedAt: Date.now(),
                        });
                        if (chatWalIndex[walKey]) {
                            chatWalIndex[walKey].conflict = false;
                            indexDirty = true;
                        }
                        console.log('[RisuMote] Auto-replayed pending WAL chat into PC RAM:', walEntry.charName, walEntry.chatName, msgs.length);
                    } catch (err) {
                        console.warn('[RisuMote] WAL replay failed:', err && err.message ? err.message : err);
                        const msgs = payload.chatObj.message;
                        unpersistedChars.set(walKey, {
                            charIndex: cIdx,
                            chaId: cid,
                            charName: String(charObj.name || walEntry.charName || ''),
                            chatIndex: chIdx,
                            chatId: String(payload.chatObj.id || walEntry.chatId || ''),
                            chatName: String(payload.chatObj.name || walEntry.chatName || ''),
                            messageCount: msgs.length,
                            turnCount: computeUATurnStats(msgs).completedTurns,
                            walProtected: false,
                            walFailed: true,
                            autoReplayedAt: 0,
                            updatedAt: Date.now(),
                        });
                    }
                } else {
                    if (chatWalIndex[walKey]) {
                        chatWalIndex[walKey].conflict = true;
                        indexDirty = true;
                    }
                }
            }

            if (indexDirty) {
                try { await saveChatWalIndexLocked(); } catch (_) {}
            }
            startWalSettleWatcherIfNeeded();
        }

        function makeSwipeKey(charObj, cIdx, chatObj, chIdx, msgIdx) {
            return `${(charObj && charObj.chaId) || cIdx}:${(chatObj && chatObj.id) || chIdx}:${msgIdx}`;
        }

        function recordSwipeVersion(key, prevText, nextText) {
            let entry = swipeHistory[key];
            if (!entry || !Array.isArray(entry.swipes)) {
                entry = { swipes: [], index: 0 };
            }
            const prev = String(prevText ?? '');
            if (prev && !entry.swipes.includes(prev)) {
                entry.swipes.push(prev);
            }
            if (nextText !== undefined && nextText !== null) {
                const nxt = String(nextText);
                const existingIdx = entry.swipes.indexOf(nxt);
                if (existingIdx >= 0) {
                    entry.index = existingIdx;
                } else {
                    entry.swipes.push(nxt);
                    entry.index = entry.swipes.length - 1;
                }
            } else {
                entry.index = Math.max(0, entry.swipes.length - 1);
            }
            delete swipeHistory[key];
            swipeHistory[key] = entry;
            const keys = Object.keys(swipeHistory);
            while (keys.length > 60) {
                delete swipeHistory[keys.shift()];
            }
            return entry;
        }

        async function saveSwipeHistory() {
            try {
                await risuai.pluginStorage.setItem(SWIPE_STORE_KEY, JSON.stringify(swipeHistory));
            } catch (_) {}
        }
    
        async function loadCfg() {
            try {
                let raw = await risuai.pluginStorage.getItem(STORAGE_KEY);
                if (!raw) raw = await risuai.pluginStorage.getItem(LEGACY_STORAGE_KEY);
                if (!raw) raw = await risuai.pluginStorage.getItem(LEGACY_KEY);
                if (raw) {
                    const parsed = typeof raw === 'string' ? JSON.parse(raw) : raw;
                    cfg = { ...DEFAULT_CFG, ...parsed };
                }
            } catch (_) {}
            try {
                let swRaw = await risuai.pluginStorage.getItem(SWIPE_STORE_KEY);
                if (!swRaw) swRaw = await risuai.pluginStorage.getItem(LEGACY_SWIPE_STORE_KEY);
                if (swRaw) {
                    const parsedSw = typeof swRaw === 'string' ? JSON.parse(swRaw) : swRaw;
                    if (parsedSw && typeof parsedSw === 'object') {
                        swipeHistory = Object.assign(Object.create(null), parsedSw);
                    }
                }
            } catch (_) {}
        }
    
        async function saveCfg() {
            try {
                await risuai.pluginStorage.setItem(STORAGE_KEY, JSON.stringify(cfg));
            } catch (_) {}
        }
    
        function parseDefaultVariables(text, target) {
            if (!text || typeof text !== 'string') return;
            for (const rawLine of text.split(/\r?\n/)) {
                const line = rawLine.trim();
                if (!line || line.startsWith('#')) continue;
                const eq = line.indexOf('=');
                if (eq <= 0) continue;
                const k = line.slice(0, eq).trim();
                const v = line.slice(eq + 1).trim();
                if (k) target[k] = v;
            }
        }

        function applyDefaultToggleSyntax(syntax, target) {
            if (!syntax || typeof syntax !== 'string' || !target) return;
            for (const rawLine of syntax.split(/\r?\n/)) {
                const line = rawLine.trim();
                if (!line || line.startsWith('//') || line.startsWith('#') || line.startsWith('=group') || line.startsWith('=divider')) continue;
                const parts = line.split('=');
                if (parts.length < 2) continue;
                const key = (parts[0] || '').trim();
                if (!key || key.startsWith('=')) continue;
                const kind = (parts[2] || '').trim().toLowerCase();
                if (kind === 'caption' || kind === 'group' || kind === 'groupend' || kind === 'divider') continue;
                const defVal = (kind === 'text' || kind === 'textarea') ? '' : '0';
                const fullKey = key.startsWith('toggle_') ? key : ('toggle_' + key);
                if (!Object.prototype.hasOwnProperty.call(target, fullKey)) {
                    target[fullKey] = defVal;
                }
            }
        }

        function findMatchingClose(str, openIdx) {
            let depth = 0;
            let i = openIdx;
            while (i < str.length - 1) {
                if (str[i] === '{' && str[i + 1] === '{') {
                    depth += 1;
                    i += 2;
                    continue;
                }
                if (str[i] === '}' && str[i + 1] === '}') {
                    depth -= 1;
                    if (depth === 0) return i;
                    i += 2;
                    continue;
                }
                i += 1;
            }
            return -1;
        }

        function splitTopLevel(str, delim = '::') {
            const parts = [];
            let depth = 0;
            let start = 0;
            let i = 0;
            while (i < str.length) {
                if (str[i] === '{' && str[i + 1] === '{') {
                    depth += 1;
                    i += 2;
                    continue;
                }
                if (str[i] === '}' && str[i + 1] === '}') {
                    depth = Math.max(0, depth - 1);
                    i += 2;
                    continue;
                }
                if (depth === 0 && str.startsWith(delim, i)) {
                    parts.push(str.slice(start, i));
                    i += delim.length;
                    start = i;
                    continue;
                }
                i += 1;
            }
            parts.push(str.slice(start));
            return parts;
        }

