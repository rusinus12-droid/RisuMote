// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
    // =========================================================================
    // 1. Integrated RisuMote Remote Bridge Engine (v2.0)
    // =========================================================================
    async function initIntegratedRemoteBridge() {
    
        const STORAGE_KEY = 'risumote_remote_bridge_v2';
        const LEGACY_STORAGE_KEY = 'risustand_remote_bridge_v2';
        const LEGACY_KEY = 'risustand_remote_bridge_v1';
        const SWIPE_STORE_KEY = 'risumote_swipe_history_v1';
        const LEGACY_SWIPE_STORE_KEY = 'risustand_swipe_history_v1';
        const DEFAULT_CFG = {
            enabled: false,
            relayUrl: 'http://127.0.0.1:8787',
            token: '',
            includeImages: true,
            pollIntervalMs: 1800,
        };
    
        let cfg = { ...DEFAULT_CFG };
        let pollTimer = null;
        let isPolling = false;
        let pendingForcePoll = false;
        let isGenerating = false;
        let lastStatus = '대기 중';
        let lastSyncTime = '';
        let lastSnapSig = '';
        let lastCatalogSig = '';
        const CATALOG_POLL_INTERVAL_MS = 18000;
        const SNAP_DB_TTL_MS = 10000;
        let lastCatalogBuildAt = 0;
        let lastCatalogPcChar = -2;
        let lastCatalogPcChat = -2;
        let cachedSnapDb = null;
        let cachedSnapDbAt = 0;
        let pendingTriggerEvent = null;
        let lastPcAlertSig = '';
        let viewCharIndex = -1;
        let viewChatIndex = -1;
        const assetDataCache = new Map();
        const charIdByIndex = new Map(); // charIndex -> chaId
        const unpersistedChars = new Map(); // chaId::chatId -> { charIndex, chaId, charName, chatIndex, chatId, chatName, messageCount, turnCount, walProtected, walFailed, autoReplayedAt, updatedAt }
        let pcActivePersistTrack = { chaId: '', since: 0 };
        const PC_PERSIST_SETTLE_MS = 12000;
        const CHAT_WAL_INDEX_KEY = 'risumote_chat_wal_index_v1';
        const LEGACY_CHAT_WAL_INDEX_KEY = 'risustand_chat_wal_index_v1';
        const CHAT_WAL_ITEM_PREFIX = 'risumote_chat_wal_v1:';
        const LEGACY_CHAT_WAL_ITEM_PREFIX = 'risustand_chat_wal_v1:';
        const CHAT_WAL_RELOAD_MARKER_KEY = 'risumote_chat_wal_reload_at_v1';
        const LEGACY_CHAT_WAL_RELOAD_MARKER_KEY = 'risustand_chat_wal_reload_at_v1';
        const pendingJournalCommits = new Map();
        let chatWalIndex = Object.create(null);
        let chatWalLoaded = false;
        let chatWalWriteChain = Promise.resolve();
        let walSettleWatcherTimer = null;
        let swipeHistory = Object.create(null);

        function queuePendingJournalCommit({ charIndex, chatIndex, chaId, charName, persistedToDisk = false, source = 'pc_command', chatObj }) {
            if (!chatObj || typeof chatObj !== 'object' || !Array.isArray(chatObj.message)) return;
            const ci = Number(charIndex);
            const chi = Number(chatIndex);
            const cid = String(chaId || (ci >= 0 ? (charIdByIndex.get(ci) || ci) : '')).trim();
            const chid = String(chatObj.id || (chi >= 0 ? chi : '')).trim();
            if (!cid || !chid) return;
            const key = makeChatWalKey(cid, chid);
            const now = Date.now();
            pendingJournalCommits.set(key, {
                key,
                charIndex: ci,
                chatIndex: chi,
                chaId: cid,
                charName: String(charName || ''),
                persistedToDisk: Boolean(persistedToDisk),
                source: String(source || 'pc_command'),
                updatedAt: now,
                chatObj: JSON.parse(JSON.stringify(chatObj)),
            });
            while (pendingJournalCommits.size > 8) {
                const oldestKey = pendingJournalCommits.keys().next().value;
                if (oldestKey === undefined) break;
                pendingJournalCommits.delete(oldestKey);
            }
        }

        function makeChatWalKey(chaId, chatId) {
            return `${String(chaId || '').trim()}::${String(chatId || '').trim()}`;
        }

        function hashWalText(str) {
            const s = String(str ?? '');
            let h = 0x811c9dc5;
            for (let i = 0; i < s.length; i += 1) {
                h ^= s.charCodeAt(i);
                h = Math.imul(h, 0x01000193) >>> 0;
            }
            return h.toString(16).padStart(8, '0');
        }

        function computeChatWalFingerprint(chatObj) {
            if (!chatObj || typeof chatObj !== 'object' || !Array.isArray(chatObj.message)) return null;
            const msgs = chatObj.message;
            let allHash = 0x811c9dc5;
            for (let i = 0; i < msgs.length; i += 1) {
                const m = msgs[i] || {};
                const part = `${String(m.role || '')}\0${String(m.data ?? '')}\n`;
                for (let j = 0; j < part.length; j += 1) {
                    allHash ^= part.charCodeAt(j);
                    allHash = Math.imul(allHash, 0x01000193) >>> 0;
                }
            }
            const first = msgs[0] || null;
            const last = msgs.length ? (msgs[msgs.length - 1] || null) : null;
            return {
                len: msgs.length,
                id: String(chatObj.id || ''),
                firstSig: first ? `${String(first.role || '')}:${hashWalText(first.data ?? '')}` : '',
                lastSig: last ? `${String(last.role || '')}:${hashWalText(last.data ?? '')}` : '',
                allHash: allHash.toString(16).padStart(8, '0'),
            };
        }

        function walFingerprintsEqual(a, b) {
            if (!a || !b) return false;
            return (
                Number(a.len) === Number(b.len) &&
                String(a.allHash || '') === String(b.allHash || '') &&
                String(a.firstSig || '') === String(b.firstSig || '') &&
                String(a.lastSig || '') === String(b.lastSig || '')
            );
        }

        function isStrictPrefixChat(prefixChat, fullChat) {
            if (!prefixChat || !fullChat || !Array.isArray(prefixChat.message) || !Array.isArray(fullChat.message)) {
                return false;
            }
            const pMsgs = prefixChat.message;
            const fMsgs = fullChat.message;
            if (pMsgs.length >= fMsgs.length) return false;
            for (let i = 0; i < pMsgs.length; i += 1) {
                const pm = pMsgs[i] || {};
                const fm = fMsgs[i] || {};
                if (String(pm.role || '') !== String(fm.role || '')) return false;
                if (String(pm.data ?? '') !== String(fm.data ?? '')) return false;
            }
            return true;
        }

        function isChatAtOrAheadOfWal(pcChat, walChat, walFp) {
            if (!pcChat || !Array.isArray(pcChat.message) || !walChat || !Array.isArray(walChat.message)) return false;
            const pcFp = computeChatWalFingerprint(pcChat);
            const targetFp = walFp || computeChatWalFingerprint(walChat);
            if (walFingerprintsEqual(pcFp, targetFp)) return true;
            return pcChat.message.length > walChat.message.length && isStrictPrefixChat(walChat, pcChat);
        }

        function hasWalStorageBackend() {
            return Boolean(
                risuai.pluginStorage &&
                typeof risuai.pluginStorage.getItem === 'function' &&
                typeof risuai.pluginStorage.setItem === 'function'
            );
        }

        async function removePluginStorageKey(key) {
            if (!risuai.pluginStorage) return;
            if (typeof risuai.pluginStorage.removeItem === 'function') {
                await risuai.pluginStorage.removeItem(key);
            } else if (typeof risuai.pluginStorage.setItem === 'function') {
                await risuai.pluginStorage.setItem(key, null);
            }
        }

        async function loadChatWalIndex() {
            if (chatWalLoaded) return chatWalIndex;
            if (!hasWalStorageBackend()) {
                chatWalIndex = Object.create(null);
                chatWalLoaded = true;
                return chatWalIndex;
            }
            try {
                let raw = await risuai.pluginStorage.getItem(CHAT_WAL_INDEX_KEY);
                if (!raw) raw = await risuai.pluginStorage.getItem(LEGACY_CHAT_WAL_INDEX_KEY);
                if (raw) {
                    const parsed = typeof raw === 'string' ? JSON.parse(raw) : raw;
                    if (parsed && typeof parsed === 'object' && !Array.isArray(parsed)) {
                        const clean = Object.create(null);
                        for (const [k, v] of Object.entries(parsed)) {
                            if (v && typeof v === 'object' && v.chaId && v.chatId) {
                                clean[k] = { ...v, walKey: String(v.walKey || k) };
                            }
                        }
                        chatWalIndex = clean;
                    }
                }
            } catch (_) {
                chatWalIndex = Object.create(null);
            }
            chatWalLoaded = true;
            return chatWalIndex;
        }

        async function saveChatWalIndexLocked() {
            if (!hasWalStorageBackend()) return;
            if (!Object.keys(chatWalIndex).length) {
                await removePluginStorageKey(CHAT_WAL_INDEX_KEY);
                await removePluginStorageKey(LEGACY_CHAT_WAL_INDEX_KEY);
                return;
            }
            await risuai.pluginStorage.setItem(CHAT_WAL_INDEX_KEY, JSON.stringify(chatWalIndex));
        }

        function stopWalSettleWatcher() {
            if (walSettleWatcherTimer) {
                clearInterval(walSettleWatcherTimer);
                walSettleWatcherTimer = null;
            }
        }

        function startWalSettleWatcherIfNeeded() {
            if (walSettleWatcherTimer || pollTimer || !Object.keys(chatWalIndex).length) return;
            walSettleWatcherTimer = setInterval(async () => {
                if (pollTimer || !Object.keys(chatWalIndex).length) {
                    stopWalSettleWatcher();
                    return;
                }
                try {
                    await reconcilePcActivePersistence();
                } catch (_) {}
                if (!Object.keys(chatWalIndex).length) {
                    stopWalSettleWatcher();
                }
            }, PC_PERSIST_SETTLE_MS);
        }

        async function persistChatToWal({ cIdx, chIdx, chaId, charName, chatObj, prevChatBeforeWrite = null, isNewChat = false }) {
            if (!hasWalStorageBackend() || !chatObj || typeof chatObj !== 'object') {
                return { walProtected: false, walFailed: true };
            }
            const cid = String(chaId || '').trim();
            const chid = String((chatObj && chatObj.id) || chIdx).trim();
            if (!cid || !chid) {
                return { walProtected: false, walFailed: true };
            }
            const walKey = makeChatWalKey(cid, chid);
            const run = async () => {
                await loadChatWalIndex();
                const existing = chatWalIndex[walKey];
                const baseFingerprint = (existing && existing.baseFingerprint)
                    ? existing.baseFingerprint
                    : (prevChatBeforeWrite ? computeChatWalFingerprint(prevChatBeforeWrite) : null);
                const tailFingerprint = computeChatWalFingerprint(chatObj);
                const effectiveIsNew = Boolean(isNewChat || (existing && existing.isNewChat));
                const now = Date.now();
                const payload = {
                    version: 1,
                    walKey,
                    chaId: cid,
                    charIndex: Number(cIdx),
                    charName: String(charName || ''),
                    chatId: chid,
                    chatIndex: Number(chIdx),
                    chatName: String((chatObj && chatObj.name) || ''),
                    baseFingerprint,
                    tailFingerprint,
                    isNewChat: effectiveIsNew,
                    updatedAt: now,
                    chatObj: JSON.parse(JSON.stringify(chatObj)),
                };
                await risuai.pluginStorage.setItem(CHAT_WAL_ITEM_PREFIX + walKey, JSON.stringify(payload));
                chatWalIndex[walKey] = {
                    walKey,
                    chaId: cid,
                    charIndex: Number(cIdx),
                    charName: String(charName || ''),
                    chatId: chid,
                    chatIndex: Number(chIdx),
                    chatName: String((chatObj && chatObj.name) || ''),
                    messageCount: Array.isArray(chatObj.message) ? chatObj.message.length : 0,
                    baseFingerprint,
                    tailFingerprint,
                    isNewChat: effectiveIsNew,
                    conflict: false,
                    updatedAt: now,
                };
                await saveChatWalIndexLocked();
                startWalSettleWatcherIfNeeded();
            };
            const nextTask = chatWalWriteChain.then(run, run);
            chatWalWriteChain = nextTask.catch(() => {});
            try {
                await nextTask;
                return { walProtected: true, walFailed: false };
            } catch (err) {
                console.warn('[RisuMote] WAL 저장 실패:', err && err.message ? err.message : err);
                return { walProtected: false, walFailed: true };
            }
        }

        async function clearChatWalForChar(chaId, onlyChatIds = null) {
            const cid = String(chaId || '').trim();
            if (!cid) return;
            const filterSet = (onlyChatIds instanceof Set)
                ? onlyChatIds
                : (Array.isArray(onlyChatIds) ? new Set(onlyChatIds.map((x) => String(x || '').trim()).filter(Boolean)) : null);
            const run = async () => {
                await loadChatWalIndex();
                const toRemove = [];
                for (const [k, entry] of Object.entries(chatWalIndex)) {
                    if (!entry || String(entry.chaId || '') !== cid) continue;
                    if (filterSet && !filterSet.has(String(entry.chatId || ''))) continue;
                    toRemove.push(k);
                }
                if (!toRemove.length) return;
                for (const k of toRemove) {
                    delete chatWalIndex[k];
                    try { await removePluginStorageKey(CHAT_WAL_ITEM_PREFIX + k); } catch (_) {}
                    try { await removePluginStorageKey(LEGACY_CHAT_WAL_ITEM_PREFIX + k); } catch (_) {}
                }
                await saveChatWalIndexLocked();
                if (!Object.keys(chatWalIndex).length) stopWalSettleWatcher();
            };
            const nextTask = chatWalWriteChain.then(run, run);
            chatWalWriteChain = nextTask.catch(() => {});
            try { await nextTask; } catch (_) {}
        }

        async function resolveCharMetaForPersist(cIdx, charObjHint = null, { needName = true } = {}) {
            const ci = Number(cIdx);
            let chaId = (charObjHint && charObjHint.chaId) ? String(charObjHint.chaId) : (charIdByIndex.get(ci) || '');
            let charName = (charObjHint && charObjHint.name) ? String(charObjHint.name) : '';
            if ((!chaId || (needName && !charName)) && ci >= 0) {
                try {
                    const ch = await risuai.getCharacterFromIndex(ci);
                    if (ch && typeof ch === 'object') {
                        if (!chaId && ch.chaId) chaId = String(ch.chaId);
                        if (!charName && ch.name) charName = String(ch.name);
                    }
                } catch (_) {}
            }
            if (!chaId) chaId = String(ci);
            if (!charName) charName = `Character ${ci + 1}`;
            if (ci >= 0 && chaId) charIdByIndex.set(ci, chaId);
            return { chaId, charName };
        }

        async function trackCharPersistence(cIdx, chIdx, chatObj, charObjHint = null, { prevChatBeforeWrite = null, isNewChat = false } = {}) {
            const ci = Number(cIdx);
            const chi = Number(chIdx);
            let pcCharIdx = -1;
            try { pcCharIdx = await risuai.getCurrentCharacterIndex(); } catch (_) {}
            const { chaId, charName } = await resolveCharMetaForPersist(ci, charObjHint);
            const msgs = Array.isArray(chatObj && chatObj.message) ? chatObj.message : [];
            const turnCount = computeUATurnStats(msgs).completedTurns;
            const pcActive = pcCharIdx >= 0 && pcCharIdx === ci;
            const chatIdStr = String((chatObj && chatObj.id) || chi);
            const activeWalKey = makeChatWalKey(chaId, chatIdStr);
            const walRes = chatObj
                ? await persistChatToWal({ cIdx: ci, chIdx: chi, chaId, charName, chatObj, prevChatBeforeWrite, isNewChat })
                : { walProtected: false, walFailed: false };
            unpersistedChars.set(activeWalKey, {
                charIndex: ci,
                chaId,
                charName,
                chatIndex: chi,
                chatId: String((chatObj && chatObj.id) || ''),
                chatName: String((chatObj && chatObj.name) || ''),
                messageCount: msgs.length,
                turnCount,
                walProtected: Boolean(walRes.walProtected),
                walFailed: Boolean(walRes.walFailed),
                autoReplayedAt: 0,
                updatedAt: Date.now(),
            });
            if (pcActive) {
                pcActivePersistTrack = { chaId, since: Date.now() };
            }
            return {
                pcActive,
                persistedToDisk: false,
                walProtected: Boolean(walRes.walProtected),
                walFailed: Boolean(walRes.walFailed),
                chaId,
                charName,
                messageCount: msgs.length,
                turnCount,
            };
        }

        async function reconcilePcActivePersistence() {
            let pcCharIdx = -1;
            try { pcCharIdx = await risuai.getCurrentCharacterIndex(); } catch (_) {}
            if (pcCharIdx < 0) {
                pcActivePersistTrack = { chaId: '', since: 0 };
                return { pcCharIdx: -1, pcCharId: '' };
            }
            const { chaId } = await resolveCharMetaForPersist(pcCharIdx, null, { needName: false });
            if (pcActivePersistTrack.chaId !== chaId) {
                pcActivePersistTrack = { chaId, since: Date.now() };
            } else if (!isGenerating && (Date.now() - pcActivePersistTrack.since) >= PC_PERSIST_SETTLE_MS) {
                const hasWalForChar = Object.values(chatWalIndex).some((e) => e && String(e.chaId || '') === chaId);
                let hasUnpersistedForChar = false;
                for (const [uk, uv] of unpersistedChars.entries()) {
                    if ((uv && String(uv.chaId || '') === chaId) || uk.startsWith(`${chaId}::`)) {
                        unpersistedChars.delete(uk);
                        hasUnpersistedForChar = true;
                    }
                }
                if (hasUnpersistedForChar || hasWalForChar) {
                    await clearChatWalForChar(chaId);
                }
            }
            return { pcCharIdx, pcCharId: chaId };
        }

        async function writeChatVerified(cIdx, chIdx, chatObj, charObjHint = null) {
            const ci = Number(cIdx);
            const chi = Number(chIdx);
            if (!Number.isInteger(ci) || ci < 0 || !Number.isInteger(chi) || chi < 0 || !chatObj || typeof chatObj !== 'object') {
                throw new Error('유효하지 않은 채팅 저장 대상입니다.');
            }
            let prevChatBeforeWrite = null;
            await loadChatWalIndex();
            const hintChaId = (charObjHint && charObjHint.chaId) ? String(charObjHint.chaId) : (charIdByIndex.get(ci) || '');
            const hintWalKey = hintChaId ? makeChatWalKey(hintChaId, (chatObj && chatObj.id) || chi) : '';
            if (!hintWalKey || !chatWalIndex[hintWalKey]) {
                try {
                    const rawPrev = await risuai.getChatFromIndex(ci, chi);
                    if (rawPrev && typeof rawPrev === 'object') {
                        prevChatBeforeWrite = JSON.parse(JSON.stringify(rawPrev));
                    }
                } catch (_) {}
            }
            await risuai.setChatToIndex(ci, chi, chatObj);
            const verified = await risuai.getChatFromIndex(ci, chi);
            const expectedMsgs = Array.isArray(chatObj && chatObj.message) ? chatObj.message : [];
            const actualMsgs = Array.isArray(verified && verified.message) ? verified.message : null;
            if (!verified || typeof verified !== 'object' || !actualMsgs || actualMsgs.length !== expectedMsgs.length) {
                throw new Error('PC RisuAI 채팅 저장 검증 실패: dbWrite 권한 팝업이 거부/대기 중이거나 인덱스가 일치하지 않습니다.');
            }
            if (expectedMsgs.length > 0) {
                const expLast = expectedMsgs[expectedMsgs.length - 1] || {};
                const actLast = actualMsgs[actualMsgs.length - 1] || {};
                if (String(expLast.role || '') !== String(actLast.role || '') || String(expLast.data ?? '') !== String(actLast.data ?? '')) {
                    throw new Error('PC RisuAI 채팅 저장 검증 실패: 마지막 메시지 내용이 반영되지 않았습니다.');
                }
            }
            const persistInfo = await trackCharPersistence(ci, chi, verified, charObjHint, { prevChatBeforeWrite });
            cachedSnapDb = null;
            lastSnapSig = '';
            lastCatalogSig = '';
            setTimeout(() => pollOnce(true), 80);
            return { ok: true, ...persistInfo };
        }

