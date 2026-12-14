//@name risumote
//@display-name RisuMote
//@api 3.0
//@version 2.1.0
//@update-url https://raw.githubusercontent.com/rusinus12-droid/RisuMote/refs/heads/main/risumote.js

// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt

(async function risumotePluginMain() {
    // Kept in sync with //@version by tools/release_version.cjs
    const RISUMOTE_VERSION = '2.1.0';
    // RisuAI menu icon (source: docs/brand/risumote-icon-remote.svg).
    // RisuAI shows plugin icons in a 20px box and runs them through DOMPurify, which drops
    // style/class attributes, so this is a plain presentation-attribute SVG tinted via currentColor.
    const RM_MENU_ICON_ATTRS = 'xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" width="100%" height="100%" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"';
    const RM_REMOTE_ICON_SVG = `<svg ${RM_MENU_ICON_ATTRS}><rect x="3.5" y="8" width="9" height="13" rx="2.2"/><path d="M7 17.8H9"/><path d="M13.5 6.47A5.5 5.5 0 0 1 17.03 10"/><path d="M14.74 2.67A9.5 9.5 0 0 1 20.83 8.76" opacity="0.6"/></svg>`;

    let rootDoc = null;

    async function ensureRootDocument() {
        if (rootDoc) return rootDoc;
        try {
            rootDoc = await risuai.getRootDocument();
        } catch (_) {
            rootDoc = null;
        }
        return rootDoc;
    }

    async function unwrapArray(safeArr) {
        if (!safeArr) return [];
        if (Array.isArray(safeArr)) return safeArr;
        if (typeof risuai.unwarpSafeArray === 'function') {
            return await risuai.unwarpSafeArray(safeArr);
        }
        const len = await safeArr.length();
        const out = [];
        for (let i = 0; i < len; i++) {
            out.push(await safeArr.at(i));
        }
        return out;
    }

    // Canonical U+A turn counting (aligned with HAYAKU & Flashback Memory)
    function computeUATurnStats(messages) {
        const list = Array.isArray(messages) ? messages : [];
        let completed = 0;
        let hasPendingUser = false;
        let hasAssistantInPair = false;
        let activeTurnNum = 0;
        const turnByIndex = new Array(list.length).fill(0);
        for (let i = 0; i < list.length; i += 1) {
            const m = list[i];
            if (!m || typeof m !== 'object') continue;
            if (m.disabled === true || m.isComment === true || m.isFirstMessage === true) continue;
            const rawBody = m.data ?? m.raw ?? m.content ?? m.text ?? '';
            let hasBody = String(rawBody).trim().length > 0;
            if (!hasBody && m.html) {
                hasBody = String(m.html).replace(/<[^>]+>/g, ' ').trim().length > 0 || /<img\b/i.test(String(m.html));
            }
            if (!hasBody) continue;
            const roleRaw = String(m.role || '').toLowerCase();
            if (roleRaw === 'user') {
                if (!hasPendingUser) {
                    activeTurnNum = completed + 1;
                    hasPendingUser = true;
                    hasAssistantInPair = false;
                } else if (hasAssistantInPair) {
                    completed += 1;
                    activeTurnNum = completed + 1;
                    hasPendingUser = true;
                    hasAssistantInPair = false;
                }
                turnByIndex[i] = activeTurnNum;
            } else if (roleRaw === 'char' || roleRaw === 'assistant' || roleRaw === 'bot' || roleRaw === 'model') {
                if (!hasPendingUser) {
                    turnByIndex[i] = 0;
                } else {
                    hasAssistantInPair = true;
                    turnByIndex[i] = activeTurnNum;
                }
            }
        }
        if (hasPendingUser && hasAssistantInPair) completed += 1;
        return {
            completedTurns: completed,
            pendingTurn: (hasPendingUser && !hasAssistantInPair) ? activeTurnNum : 0,
            turnByIndex,
        };
    }

    function escapeHtml(str) {
        return String(str)
            .replace(/&/g, '&amp;')
            .replace(/</g, '&lt;')
            .replace(/>/g, '&gt;')
            .replace(/"/g, '&quot;');
    }

    // Shared chrome for the Remote Bridge settings panel.
    function buildPanelChromeCSS() {
        const acc = '#818cf8';
        return `
            :root {
                --acc: ${acc}; --on-acc: #ffffff;
                --acc-soft: color-mix(in srgb, ${acc} 16%, transparent);
                --acc-line: color-mix(in srgb, ${acc} 55%, transparent);
                --bg0: #0c0e14; --bg1: #12151d; --bg2: #181c26; --bg3: #20252f;
                --line: rgba(255, 255, 255, 0.08); --line2: rgba(255, 255, 255, 0.14);
                --tx: #eceff6; --tx2: #a3abbe; --tx3: #737c90;
                --ok: #4ade80; --warn: #fbbf24;
                color-scheme: dark;
            }
            * { box-sizing: border-box; font-family: -apple-system, BlinkMacSystemFont, "Pretendard", "Apple SD Gothic Neo", "Malgun Gothic", "Noto Sans KR", sans-serif; -webkit-tap-highlight-color: transparent; }
            html { margin: 0; padding: 0; width: 100%; height: 100%; background: transparent !important; }
            body {
                margin: 0; padding: 0; width: 100%; height: 100%; color: var(--tx);
                background: rgba(6, 8, 12, 0.72);
                -webkit-backdrop-filter: blur(10px); backdrop-filter: blur(10px);
                -webkit-font-smoothing: antialiased;
            }
            button { font-family: inherit; }
            :focus-visible { outline: 2px solid var(--acc); outline-offset: 2px; }
            * { scrollbar-width: thin; scrollbar-color: var(--bg3) transparent; }
            ::-webkit-scrollbar { width: 8px; height: 8px; }
            ::-webkit-scrollbar-thumb { background: var(--bg3); border-radius: 8px; }
            input[type="checkbox"] {
                -webkit-appearance: none; appearance: none; flex-shrink: 0; cursor: pointer; margin: 0;
                width: 42px; height: 24px; border-radius: 999px; position: relative;
                background: var(--bg3); border: 1px solid var(--line2);
                transition: background 160ms ease, border-color 160ms ease;
            }
            input[type="checkbox"]::after {
                content: ''; position: absolute; top: 2px; left: 2px; width: 18px; height: 18px; border-radius: 50%;
                background: #cfd5e3; box-shadow: 0 1px 3px rgba(0,0,0,0.4); transition: transform 160ms ease, background 160ms ease;
            }
            input[type="checkbox"]:checked { background: var(--acc); border-color: var(--acc); }
            input[type="checkbox"]:checked::after { transform: translateX(18px); background: var(--on-acc); }
            input[type="range"] { accent-color: var(--acc); height: 22px; cursor: pointer; }
            select, textarea, input[type="text"], input[type="password"], input[type="number"] {
                width: 100%; background: var(--bg0); color: var(--tx); border: 1px solid var(--line2); border-radius: 10px;
                padding: 9px 11px; font-size: 13.5px; outline: none; transition: border-color 140ms ease, box-shadow 140ms ease;
            }
            select:focus, textarea:focus, input[type="text"]:focus, input[type="password"]:focus, input[type="number"]:focus {
                border-color: var(--acc); box-shadow: 0 0 0 3px var(--acc-soft);
            }
            @media (pointer: coarse) {
                select, textarea, input[type="text"], input[type="password"], input[type="number"] { font-size: 16px; }
            }
            .btn { display: inline-flex; align-items: center; justify-content: center; gap: 6px; padding: 0 16px; min-height: 38px; border-radius: 10px; border: 1px solid transparent; font-size: 13px; font-weight: 700; cursor: pointer; white-space: nowrap; transition: filter 140ms ease, background 140ms ease, transform 100ms ease; }
            .btn:active { transform: scale(0.97); }
            .btn-primary { background: var(--acc); color: var(--on-acc); }
            .btn-primary:hover { filter: brightness(1.08); }
            .btn-ghost { background: var(--bg2); color: var(--tx); border-color: var(--line2); }
            .btn-ghost:hover { background: var(--bg3); }
        `;
    }

    function cacheSetBounded(map, key, value, maxEntries, onEvict) {
        if (map.has(key)) map.delete(key);
        while (map.size >= maxEntries) {
            const oldestKey = map.keys().next().value;
            const oldestVal = map.get(oldestKey);
            map.delete(oldestKey);
            if (onEvict) onEvict(oldestVal, oldestKey);
        }
        map.set(key, value);
    }

    function detectImageMime(bytes, assetPath) {
        if (bytes && bytes.length >= 12) {
            if (bytes[0] === 0x89 && bytes[1] === 0x50 && bytes[2] === 0x4E && bytes[3] === 0x47) return 'image/png';
            if (bytes[0] === 0xFF && bytes[1] === 0xD8 && bytes[2] === 0xFF) return 'image/jpeg';
            if (bytes[0] === 0x47 && bytes[1] === 0x49 && bytes[2] === 0x46 && bytes[3] === 0x38) return 'image/gif';
            if (
                bytes[0] === 0x52 && bytes[1] === 0x49 && bytes[2] === 0x46 && bytes[3] === 0x46 &&
                bytes[8] === 0x57 && bytes[9] === 0x45 && bytes[10] === 0x42 && bytes[11] === 0x50
            ) return 'image/webp';
            if (bytes[4] === 0x66 && bytes[5] === 0x74 && bytes[6] === 0x79 && bytes[7] === 0x70) return 'image/avif';
        }
        const lower = String(assetPath || '').toLowerCase();
        if (lower.endsWith('.png')) return 'image/png';
        if (lower.endsWith('.jpg') || lower.endsWith('.jpeg')) return 'image/jpeg';
        if (lower.endsWith('.gif')) return 'image/gif';
        if (lower.endsWith('.avif')) return 'image/avif';
        return 'image/webp';
    }

    function uint8ToBase64(bytes) {
        let binary = '';
        const chunk = 0x8000;
        for (let i = 0; i < bytes.length; i += chunk) {
            binary += String.fromCharCode.apply(null, bytes.subarray(i, i + chunk));
        }
        return btoa(binary);
    }

    // ---- Asset name matching, as RisuAI does it (src/ts/parser/parser.svelte.ts) ----
    const RISU_ASSET_TRIM_EXTS = ['webp', 'png', 'jpg', 'jpeg', 'gif', 'mp4', 'webm', 'avi', 'm4p', 'm4v', 'mp3', 'wav', 'ogg'];
    const RISU_ASSET_MAX_DIFFERENCE_DEFAULT = 4;

    function risuAssetTrim(str) {
        let s = String(str || '');
        for (const e of RISU_ASSET_TRIM_EXTS) {
            if (s.endsWith('.' + e)) s = s.substring(0, s.length - e.length - 1);
        }
        return s.trim().replace(/[_ -.]/g, '');
    }

    function risuAssetDistance(a, b, cap = Infinity) {
        if (a === b) return 0;
        if (Math.abs(a.length - b.length) > cap) return cap + 1;
        let prev = new Array(b.length + 1);
        let cur = new Array(b.length + 1);
        for (let j = 0; j <= b.length; j += 1) prev[j] = j;
        for (let i = 1; i <= a.length; i += 1) {
            cur[0] = i;
            let rowMin = cur[0];
            for (let j = 1; j <= b.length; j += 1) {
                cur[j] = Math.min(prev[j - 1] + (a.charAt(i - 1) === b.charAt(j - 1) ? 0 : 1), prev[j] + 1, cur[j - 1] + 1);
                if (cur[j] < rowMin) rowMin = cur[j];
            }
            if (rowMin > cap) return cap + 1;
            const t = prev; prev = cur; cur = t;
        }
        return prev[b.length];
    }

    function normalizeAssetMatchOptions(opts = {}) {
        const raw = Number(opts && opts.maxDifference);
        return {
            maxDifference: Number.isFinite(raw) && raw >= 0 ? raw : RISU_ASSET_MAX_DIFFERENCE_DEFAULT,
            legacy: Boolean(opts && opts.legacy),
        };
    }

    function stripMediaExtension(name) {
        const s = String(name || '');
        for (const e of RISU_ASSET_TRIM_EXTS) {
            if (s.endsWith('.' + e)) return s.substring(0, s.length - e.length - 1);
        }
        return s;
    }

    function createRisuAssetMatcher(exactEntries, fuzzyEntries, opts = {}) {
        const { maxDifference, legacy } = normalizeAssetMatchOptions(opts);
        const exact = new Map();
        const noExt = new Map();
        for (const it of exactEntries || []) {
            if (!it || !it.n || !it.p) continue;
            if (!exact.has(it.n)) exact.set(it.n, it.p);
            const bare = stripMediaExtension(it.n);
            if (bare && !noExt.has(bare)) noExt.set(bare, it.p);
        }
        const fuzzy = (fuzzyEntries || [])
            .filter((it) => it && it.n && it.p)
            .map((it) => ({ t: risuAssetTrim(it.n), p: it.p }));
        const cache = new Map();
        return (rawName, { maxDifference: maxOverride } = {}) => {
            const key = String(rawName || '').trim().toLowerCase();
            if (!key) return null;
            if (exact.has(key)) return exact.get(key);
            const bareKey = stripMediaExtension(key);
            if (noExt.has(bareKey)) return noExt.get(bareKey);
            if (legacy || !fuzzy.length) return null;
            const limit = Number.isFinite(maxOverride) ? Math.min(maxOverride, maxDifference) : maxDifference;
            const cacheKey = `${limit}\u0000${key}`;
            if (cache.has(cacheKey)) return cache.get(cacheKey);
            const t = risuAssetTrim(key);
            let best = null;
            let bestDist = Infinity;
            for (const it of fuzzy) {
                const d = risuAssetDistance(t, it.t, Math.min(bestDist, limit + 1));
                if (d < bestDist) {
                    bestDist = d;
                    best = it.p;
                    if (d === 0) break;
                }
            }
            const out = bestDist <= limit ? best : null;
            if (cache.size > 512) cache.clear();
            cache.set(cacheKey, out);
            return out;
        };
    }

    let assetMatchSettingsCache = null;
    async function getAssetMatchSettings(db = null) {
        if (db && (db.assetMaxDifference !== undefined || db.legacyMediaFindings !== undefined)) {
            assetMatchSettingsCache = { at: Date.now(), value: { maxDifference: db.assetMaxDifference, legacy: db.legacyMediaFindings } };
            return assetMatchSettingsCache.value;
        }
        if (assetMatchSettingsCache && Date.now() - assetMatchSettingsCache.at < 30000) return assetMatchSettingsCache.value;
        let value = {};
        try {
            const res = await risuai.getDatabase(['assetMaxDifference', 'legacyMediaFindings']);
            if (res) value = { maxDifference: res.assetMaxDifference, legacy: res.legacyMediaFindings };
        } catch (_) {}
        assetMatchSettingsCache = { at: Date.now(), value };
        return value;
    }

    const PERMS_PROMPTED_KEY = 'risumote_perms_prompted_v3';
    const PERMS_PROMPT_TTL_MS = Math.floor(2.9 * 24 * 60 * 60 * 1000);

    function computePluginBuildSig() {
        try {
            const src = String(risumotePluginMain);
            let h = 2166136261;
            for (let i = 0; i < src.length; i++) {
                h ^= src.charCodeAt(i);
                h = Math.imul(h, 16777619);
            }
            return (h >>> 0).toString(16);
        } catch (_) {
            return '0';
        }
    }
    const PLUGIN_BUILD_SIG = computePluginBuildSig();

    async function requestAllPermissionsOnce(force = false) {
        try {
            if (!force) {
                const already = await risuai.pluginStorage.getItem(PERMS_PROMPTED_KEY);
                const raw = String(already || '');
                const parts = raw.split(':');
                const ver = parts[0] || '';
                const sig = parts.length >= 3 ? parts[1] : '';
                const ts = parts.length >= 3 ? Number(parts[2]) : NaN;
                if (
                    ver === RISUMOTE_VERSION &&
                    sig === PLUGIN_BUILD_SIG &&
                    Number.isFinite(ts) &&
                    (Date.now() - ts) < PERMS_PROMPT_TTL_MS
                ) {
                    return;
                }
            }
        } catch (_) {}

        try { await ensureRootDocument(); } catch (_) {}
        try { await risuai.getDatabase(['enabledModules']); } catch (_) {}
        try { await risuai.setDatabaseLite({}); } catch (_) {}
        if (typeof risuai.readInlay === 'function') {
            try { await risuai.readInlay('__risumote_perm_probe__'); } catch (_) {}
        }

        if (typeof risuai.requestPluginPermission === 'function') {
            for (const perm of ['mainDom', 'db', 'dbWrite', 'sendChat', 'inlay']) {
                try {
                    await risuai.requestPluginPermission(perm);
                } catch (_) {}
            }
        }

        try {
            await risuai.pluginStorage.setItem(PERMS_PROMPTED_KEY, `${RISUMOTE_VERSION}:${PLUGIN_BUILD_SIG}:${Date.now()}`);
        } catch (_) {}
    }

    await requestAllPermissionsOnce(false);
    await ensureRootDocument();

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

        function isCbsTruthy(v) {
            const s = String(v ?? '').trim().toLowerCase();
            return s !== '' && s !== '0' && s !== 'false' && s !== 'null' && s !== 'undefined';
        }

        function evalSimpleExpr(expr) {
            const src = String(expr || '').trim();
            if (!src) return '0';
            let pos = 0;
            const skipWs = () => { while (pos < src.length && /\s/.test(src[pos])) pos++; };
            const peek = () => { skipWs(); return src.slice(pos); };

            function parsePrimary() {
                skipWs();
                if (src[pos] === '(') {
                    pos++;
                    const v = parseOr();
                    skipWs();
                    if (src[pos] === ')') pos++;
                    return v;
                }
                if (src[pos] === '"' || src[pos] === "'") {
                    const q = src[pos++];
                    let out = '';
                    while (pos < src.length && src[pos] !== q) {
                        if (src[pos] === '\\' && pos + 1 < src.length) pos++;
                        out += src[pos++];
                    }
                    if (src[pos] === q) pos++;
                    return out;
                }
                const mNum = src.slice(pos).match(/^-?\d+(?:\.\d+)?/);
                if (mNum) {
                    pos += mNum[0].length;
                    return Number(mNum[0]);
                }
                const mId = src.slice(pos).match(/^[a-zA-Z_][a-zA-Z0-9_]*/);
                if (mId) {
                    pos += mId[0].length;
                    if (mId[0] === 'true') return 1;
                    if (mId[0] === 'false' || mId[0] === 'null' || mId[0] === 'undefined') return 0;
                    return mId[0];
                }
                return 0;
            }
            function parseUnary() {
                const rest = peek();
                if (rest.startsWith('!')) { pos++; return isCbsTruthy(parseUnary()) ? 0 : 1; }
                if (rest.startsWith('-') && !/^-\d/.test(rest)) { pos++; return -Number(parseUnary() || 0); }
                return parsePrimary();
            }
            function parseMul() {
                let left = parseUnary();
                while (true) {
                    const rest = peek();
                    const op = rest[0];
                    if (op !== '*' && op !== '/' && op !== '%') break;
                    pos++;
                    const right = Number(parseUnary() || 0);
                    const l = Number(left || 0);
                    left = op === '*' ? l * right : op === '/' ? (right === 0 ? 0 : l / right) : (right === 0 ? 0 : l % right);
                }
                return left;
            }
            function parseAdd() {
                let left = parseMul();
                while (true) {
                    const rest = peek();
                    const op = rest[0];
                    if (op !== '+' && op !== '-') break;
                    pos++;
                    const right = parseMul();
                    if (op === '+' && (typeof left === 'string' || typeof right === 'string')) left = String(left) + String(right);
                    else left = op === '+' ? Number(left || 0) + Number(right || 0) : Number(left || 0) - Number(right || 0);
                }
                return left;
            }
            function parseCmp() {
                let left = parseAdd();
                while (true) {
                    const rest = peek();
                    const m = rest.match(/^(===|!==|==|!=|>=|<=|=|>|<)/);
                    if (!m) break;
                    pos += m[1].length;
                    const right = parseAdd();
                    const op = m[1];
                    const bothNum = (typeof left === 'number' || (typeof left === 'string' && left.trim() !== '' && Number.isFinite(Number(left))))
                        && (typeof right === 'number' || (typeof right === 'string' && right.trim() !== '' && Number.isFinite(Number(right))));
                    if (op === '=' || op === '==' || op === '===') left = (String(left) === String(right) || (bothNum && Number(left) === Number(right))) ? 1 : 0;
                    else if (op === '!=' || op === '!==') left = (String(left) !== String(right) && !(bothNum && Number(left) === Number(right))) ? 1 : 0;
                    else if (op === '>') left = Number(left) > Number(right) ? 1 : 0;
                    else if (op === '<') left = Number(left) < Number(right) ? 1 : 0;
                    else if (op === '>=') left = Number(left) >= Number(right) ? 1 : 0;
                    else if (op === '<=') left = Number(left) <= Number(right) ? 1 : 0;
                }
                return left;
            }
            function parseAnd() {
                let left = parseCmp();
                while (peek().startsWith('&&')) {
                    pos += 2;
                    const right = parseCmp();
                    left = isCbsTruthy(left) && isCbsTruthy(right) ? 1 : 0;
                }
                return left;
            }
            function parseOr() {
                let left = parseAnd();
                while (peek().startsWith('||')) {
                    pos += 2;
                    const right = parseAnd();
                    left = isCbsTruthy(left) || isCbsTruthy(right) ? 1 : 0;
                }
                return left;
            }
            try {
                const res = parseOr();
                return typeof res === 'number' && !Number.isFinite(res) ? '0' : String(res);
            } catch (_) {
                return '0';
            }
        }

        function evalWhenCondition(rawCond, ctx, depth) {
            const tokens = splitTopLevel(String(rawCond || ''), '::').map((t) => t.trim());
            while (tokens.length && (tokens[0] === 'keep' || tokens[0] === 'legacy')) {
                tokens.shift();
            }
            if (!tokens.length) return false;

            const evalWhenCmp = (leftRaw, op, rightRaw) => {
                const lStr = String(leftRaw ?? '');
                const rStr = String(rightRaw ?? '');
                if (op === 'is' || op === '==' || op === '=') return lStr === rStr;
                if (op === 'isnot' || op === '!=') return lStr !== rStr;
                if (op === '>' || op === 'greater') return Number(lStr) > Number(rStr);
                if (op === '<' || op === 'less') return Number(lStr) < Number(rStr);
                if (op === '>=' || op === 'greater_equal' || op === 'greaterequal') return Number(lStr) >= Number(rStr);
                if (op === '<=' || op === 'less_equal' || op === 'lessequal') return Number(lStr) <= Number(rStr);
                if (op === 'includes' || op === 'contains') {
                    if (lStr.trim().startsWith('[')) {
                        try {
                            const arr = JSON.parse(lStr);
                            if (Array.isArray(arr)) return arr.some((x) => String(x) === rStr);
                        } catch (_) {}
                    }
                    return lStr.includes(rStr);
                }
                if (op === 'in' || op === 'notin') {
                    let found = false;
                    if (rStr.trim().startsWith('[')) {
                        try {
                            const arr = JSON.parse(rStr);
                            if (Array.isArray(arr)) found = arr.some((x) => String(x) === lStr);
                        } catch (_) {}
                    } else {
                        found = rStr.split(',').map((s) => s.trim()).includes(lStr);
                    }
                    return op === 'in' ? found : !found;
                }
                return false;
            };

            const CMP_OPS = new Set([
                'is', 'isnot', 'vis', 'visnot', 'tis', 'tisnot',
                '==', '=', '!=', '>', 'greater', '<', 'less',
                '>=', 'greater_equal', 'greaterequal', '<=', 'less_equal', 'lessequal',
                'in', 'notin', 'includes', 'contains',
            ]);

            const evalAtom = (arr) => {
                if (!arr.length) return false;
                let neg = false;
                let idx = 0;
                while (idx < arr.length && arr[idx] === 'not') {
                    neg = !neg;
                    idx += 1;
                }
                const rem = arr.slice(idx);
                let result = false;
                if (rem.length === 1 && (rem[0] === 'is_first_msg' || rem[0] === 'isfirstmsg')) {
                    result = ctx.chatIndex === -1 || ctx.chatIndex === 0;
                } else if (rem.length === 1 && (rem[0] === 'is_last_msg' || rem[0] === 'islastmsg')) {
                    result = ctx.chatIndex === ctx.lastMessageId;
                } else if (rem.length >= 3 && CMP_OPS.has(rem[1])) {
                    const op = rem[1];
                    const right = evalCBS(rem.slice(2).join('::'), ctx, depth + 1).trim();
                    if (op === 'vis' || op === 'visnot') {
                        const varKey = evalCBS(rem[0], ctx, depth + 1).trim();
                        const val = Object.prototype.hasOwnProperty.call(ctx.vars, varKey) ? String(ctx.vars[varKey] ?? '') : '';
                        result = op === 'vis' ? (val === right) : (val !== right);
                    } else if (op === 'tis' || op === 'tisnot') {
                        const togKey = evalCBS(rem[0], ctx, depth + 1).trim();
                        const val = Object.prototype.hasOwnProperty.call(ctx.globalVars, 'toggle_' + togKey)
                            ? String(ctx.globalVars['toggle_' + togKey] ?? '')
                            : (Object.prototype.hasOwnProperty.call(ctx.globalVars, togKey) ? String(ctx.globalVars[togKey] ?? '') : '');
                        result = op === 'tis' ? (val === right) : (val !== right);
                    } else {
                        const left = evalCBS(rem[0], ctx, depth + 1).trim();
                        result = evalWhenCmp(left, op, right);
                    }
                } else if (rem.length >= 2 && (rem[0] === 'var' || rem[0] === 'toggle')) {
                    const k = evalCBS(rem[1], ctx, depth + 1).trim();
                    const rawVal = rem[0] === 'var'
                        ? (Object.prototype.hasOwnProperty.call(ctx.vars, k) ? ctx.vars[k] : 'null')
                        : (Object.prototype.hasOwnProperty.call(ctx.globalVars, k)
                            ? ctx.globalVars[k]
                            : ctx.globalVars['toggle_' + k]);
                    if (rem.length >= 4 && CMP_OPS.has(rem[2])) {
                        const r = evalCBS(rem.slice(3).join('::'), ctx, depth + 1).trim();
                        result = evalWhenCmp(String(rawVal ?? ''), rem[2], r);
                    } else {
                        result = isCbsTruthy(rawVal);
                    }
                } else {
                    const val = evalCBS(rem.join('::'), ctx, depth + 1).trim();
                    result = isCbsTruthy(val);
                }
                return neg ? !result : result;
            };

            // Split by ::or:: (lowest precedence) then ::and::
            const orGroups = [];
            let curOr = [];
            for (const tok of tokens) {
                if (tok === 'or') {
                    orGroups.push(curOr);
                    curOr = [];
                } else {
                    curOr.push(tok);
                }
            }
            orGroups.push(curOr);

            for (const og of orGroups) {
                const andAtoms = [];
                let curAnd = [];
                for (const tok of og) {
                    if (tok === 'and') {
                        andAtoms.push(curAnd);
                        curAnd = [];
                    } else {
                        curAnd.push(tok);
                    }
                }
                andAtoms.push(curAnd);
                if (andAtoms.length && andAtoms.every((a) => evalAtom(a))) {
                    return true;
                }
            }
            return false;
        }

        function findBlockBranches(str, startAfterOpen, ignoreElse = false) {
            const branches = [];
            let blockDepth = 1;
            let segStart = startAfterOpen;
            let curCond = null; // first segment condition is handled by caller
            let pos = startAfterOpen;
            while (pos < str.length) {
                const openAt = str.indexOf('{{', pos);
                if (openAt < 0) break;
                const closeAt = findMatchingClose(str, openAt);
                if (closeAt < 0) break;
                const inner = str.slice(openAt + 2, closeAt);
                const trimmed = inner.trim();

                if (/^#(?:when|if|if_pure|each|func|escape)(?:[\s:]|$)/i.test(trimmed)) {
                    blockDepth += 1;
                } else if (trimmed.startsWith('/') && !trimmed.startsWith('//')) {
                    blockDepth -= 1;
                    if (blockDepth === 0) {
                        branches.push({ cond: curCond, body: str.slice(segStart, openAt) });
                        return { branches, endPos: closeAt + 2 };
                    }
                } else if (!ignoreElse && blockDepth === 1 && /^:(?:else|elif|elseif|else\s+if)(?:[\s:]|$)/i.test(trimmed)) {
                    branches.push({ cond: curCond, body: str.slice(segStart, openAt) });
                    if (/^:else\s*$/i.test(trimmed)) {
                        curCond = '__ELSE__';
                    } else {
                        curCond = trimmed.replace(/^:(?:elif|elseif|else\s+if)(?:::|\s+)/i, '');
                    }
                    segStart = closeAt + 2;
                }
                pos = closeAt + 2;
            }
            return null;
        }

        function parseEachHeader(argStr) {
            const topParts = splitTopLevel(argStr, '::');
            if (topParts.length >= 2) {
                return {
                    iterExpr: topParts.slice(0, -1).join('::').trim(),
                    slotName: topParts[topParts.length - 1].trim(),
                };
            }
            let depth = 0;
            let lastWsStart = -1;
            let lastWsEnd = -1;
            let i = 0;
            while (i < argStr.length) {
                if (argStr[i] === '{' && argStr[i + 1] === '{') {
                    depth += 1;
                    i += 2;
                    continue;
                }
                if (argStr[i] === '}' && argStr[i + 1] === '}') {
                    depth = Math.max(0, depth - 1);
                    i += 2;
                    continue;
                }
                if (depth === 0 && /\s/.test(argStr[i])) {
                    const start = i;
                    while (i < argStr.length && /\s/.test(argStr[i])) i += 1;
                    if (i < argStr.length) {
                        lastWsStart = start;
                        lastWsEnd = i;
                    }
                    continue;
                }
                i += 1;
            }
            if (lastWsStart >= 0) {
                return {
                    iterExpr: argStr.slice(0, lastWsStart).trim(),
                    slotName: argStr.slice(lastWsEnd).trim(),
                };
            }
            return { iterExpr: argStr.trim(), slotName: '' };
        }

        function getModuleAssetListJson(ns, ctx) {
            const nsLower = String(ns || '').trim().toLowerCase();
            const mods = Array.isArray(ctx && ctx.enabledModules) ? ctx.enabledModules : [];
            let matched = mods.filter((m) => {
                if (!m) return false;
                if (!nsLower) return true;
                return String(m.namespace || '').trim().toLowerCase() === nsLower;
            });
            if (!matched.length && nsLower) {
                matched = mods.filter((m) => m && (
                    String(m.id || '').trim().toLowerCase() === nsLower ||
                    String(m.name || '').trim().toLowerCase() === nsLower
                ));
            }
            const out = [];
            const seen = new Set();
            for (const m of matched) {
                if (!Array.isArray(m.assets)) continue;
                for (const a of m.assets) {
                    if (!Array.isArray(a) || !a[0]) continue;
                    const name = String(a[0]);
                    if (!seen.has(name)) {
                        seen.add(name);
                        out.push(name);
                    }
                    if (a[2] && !name.includes('.')) {
                        const withExt = `${name}.${String(a[2])}`;
                        if (!seen.has(withExt)) {
                            seen.add(withExt);
                            out.push(withExt);
                        }
                    }
                }
            }
            return JSON.stringify(out);
        }

        function evalCBS(input, ctx, depth = 0) {
            const str = String(input ?? '');
            if (!str || depth > 200 || !str.includes('{{')) return str;

            let out = '';
            let pos = 0;
            while (pos < str.length) {
                const openAt = str.indexOf('{{', pos);
                if (openAt < 0) {
                    out += str.slice(pos);
                    break;
                }
                out += str.slice(pos, openAt);
                const closeAt = findMatchingClose(str, openAt);
                if (closeAt < 0) {
                    out += str.slice(openAt);
                    break;
                }
                const rawInner = str.slice(openAt + 2, closeAt);
                const trimmed = rawInner.trim();

                // Raw escape block: {{#escape}}...{{/escape}}
                if (/^#escape(?:[\s:]|$)/i.test(trimmed)) {
                    const parsed = findBlockBranches(str, closeAt + 2, true);
                    if (parsed) {
                        out += parsed.branches.length ? parsed.branches[0].body : '';
                        pos = parsed.endPos;
                        continue;
                    }
                }

                // Pure display block: {{#pure_display}}...{{/pure_display}} / {{#pure}}...{{/pure}}
                if (/^#pure(?:_?display)?(?:[\s:]|$)/i.test(trimmed)) {
                    const parsed = findBlockBranches(str, closeAt + 2, true);
                    if (parsed) {
                        out += evalCBS(parsed.branches.length ? parsed.branches[0].body : '', ctx, depth + 1);
                        pos = parsed.endPos;
                        continue;
                    }
                }

                // Block conditionals: {{#when...}}, {{#if...}}, {{#if_pure...}}
                const blockMatch = trimmed.match(/^#(when|if_pure|if)(?:::|\s+)([\s\S]*)$/i);
                if (blockMatch) {
                    const parsed = findBlockBranches(str, closeAt + 2);
                    if (parsed) {
                        const firstCond = blockMatch[2];
                        let chosenBody = '';
                        for (let bi = 0; bi < parsed.branches.length; bi++) {
                            const br = parsed.branches[bi];
                            const condStr = bi === 0 ? firstCond : br.cond;
                            if (condStr === '__ELSE__' || evalWhenCondition(condStr, ctx, depth)) {
                                chosenBody = br.body;
                                break;
                            }
                        }
                        if (chosenBody) {
                            let bodyToRender = chosenBody;
                            if (bodyToRender.startsWith('\r\n')) bodyToRender = bodyToRender.slice(2);
                            else if (bodyToRender.startsWith('\n')) bodyToRender = bodyToRender.slice(1);
                            out += evalCBS(bodyToRender, ctx, depth + 1);
                        }
                        pos = parsed.endPos;
                        continue;
                    }
                }

                // Loop block: {{#each arrayExpr slotName}}...{{/each}}
                const eachMatch = trimmed.match(/^#each(?:::|\s+)([\s\S]*)$/i);
                if (eachMatch) {
                    const parsed = findBlockBranches(str, closeAt + 2);
                    if (parsed) {
                        const { iterExpr, slotName } = parseEachHeader(eachMatch[1]);
                        const rawList = evalCBS(iterExpr, ctx, depth + 1).trim();
                        let arr = [];
                        if (rawList.startsWith('[')) {
                            try {
                                const parsedArr = JSON.parse(rawList);
                                if (Array.isArray(parsedArr)) arr = parsedArr;
                            } catch (_) {}
                        }
                        if (!arr.length && rawList && !rawList.startsWith('[')) {
                            arr = rawList.split('::').filter(Boolean);
                        }
                        let bodyToRender = parsed.branches.length ? parsed.branches[0].body : '';
                        if (bodyToRender.startsWith('\r\n')) bodyToRender = bodyToRender.slice(2);
                        else if (bodyToRender.startsWith('\n')) bodyToRender = bodyToRender.slice(1);

                        const slots = ctx.slots || (ctx.slots = Object.create(null));
                        const hadPrev = slotName && Object.prototype.hasOwnProperty.call(slots, slotName);
                        const prevVal = hadPrev ? slots[slotName] : undefined;
                        const limit = Math.min(arr.length, 20000);
                        for (let i = 0; i < limit; i++) {
                            if (slotName) slots[slotName] = String(arr[i] ?? '');
                            const iterOut = evalCBS(bodyToRender, ctx, depth + 1);
                            if (/\S/.test(iterOut)) out += iterOut;
                        }
                        if (slotName) {
                            if (hadPrev) slots[slotName] = prevVal;
                            else delete slots[slotName];
                        }
                        pos = parsed.endPos;
                        continue;
                    }
                }

                // Define inline CBS function {{#func name [args...]}}...{{/func}}
                const funcMatch = trimmed.match(/^#func(?:(?:::|\s+)([\s\S]*))?$/i);
                if (funcMatch) {
                    const parsed = findBlockBranches(str, closeAt + 2, true);
                    if (parsed) {
                        const headerTokens = String(funcMatch[1] || '').split(/(?:\s+|::)/).map((t) => t.trim()).filter(Boolean);
                        const funcName = headerTokens[0] || '';
                        if (funcName) {
                            if (!ctx.functions) ctx.functions = new Map();
                            ctx.functions.set(funcName, {
                                data: (parsed.branches[0] ? parsed.branches[0].body : '').trim(),
                                params: headerTokens.slice(1),
                            });
                        }
                        pos = parsed.endPos;
                        continue;
                    }
                }

                // Preserve asset/inlay macros for inline resolution (resolve nested CBS inside arguments)
                const assetMacro = rawInner.match(/^\s*(img|raw|path|asset|image|emotion|inlay|inlayed)::([\s\S]+)$/i);
                if (assetMacro) {
                    const resolvedArg = evalCBS(assetMacro[2], ctx, depth + 1).trim();
                    out += `{{${assetMacro[1].toLowerCase()}::${resolvedArg}}}`;
                    pos = closeAt + 2;
                    continue;
                }

                // Expression {{? ...}}
                if (trimmed.startsWith('?')) {
                    const exprStr = evalCBS(trimmed.slice(1), ctx, depth + 1);
                    out += evalSimpleExpr(exprStr);
                    pos = closeAt + 2;
                    continue;
                }

                let parts = splitTopLevel(rawInner, '::');
                let cmd = (parts[0] || '').trim().toLowerCase();
                if (parts.length === 1 && cmd.includes(':')) {
                    const colonIdx = rawInner.indexOf(':');
                    cmd = rawInner.slice(0, colonIdx).trim().toLowerCase();
                    parts = [cmd, rawInner.slice(colonIdx + 1)];
                }
                const effectiveParts = parts;

                if (cmd === 'user') {
                    out += ctx.userName || 'User';
                } else if (cmd === 'char') {
                    out += ctx.charName || 'Character';
                } else if (cmd === 'persona') {
                    out += ctx.personaPrompt || '';
                } else if (cmd === 'description' || cmd === 'char_desc') {
                    out += ctx.charDesc || '';
                } else if (cmd === 'personality') {
                    out += ctx.personality || '';
                } else if (cmd === 'scenario') {
                    out += ctx.scenario || '';
                } else if (cmd === 'authorsnote' || cmd === 'authornote') {
                    out += ctx.note || '';
                } else if (cmd === 'globalnote') {
                    out += ctx.globalNote || '';
                } else if (cmd === 'mainprompt') {
                    out += ctx.mainPrompt || '';
                } else if (cmd === 'jailbreak') {
                    out += ctx.jailbreak || '';
                } else if (cmd === 'source') {
                    const target = evalCBS(effectiveParts[1] || '', ctx, depth + 1).trim().toLowerCase();
                    const rawSrc = target === 'user' ? String(ctx.userIcon || '') : (target === 'char' ? String(ctx.charImage || '') : '');
                    if (rawSrc) {
                        out += /^(?:https?:\/\/|data:image\/|\/)/i.test(rawSrc) ? rawSrc : `{{raw::${rawSrc}}}`;
                    }
                } else if (cmd === 'lastmessage') {
                    const list = Array.isArray(ctx.chatList) ? ctx.chatList : [];
                    if (list.length) out += String((list[list.length - 1] && list[list.length - 1].content) ?? '');
                } else if (cmd === 'lastcharmessage') {
                    const list = Array.isArray(ctx.chatList) ? ctx.chatList : [];
                    for (let li = list.length - 1; li >= 0; li -= 1) {
                        if (list[li] && list[li].role !== 'user') { out += String(list[li].content ?? ''); break; }
                    }
                } else if (cmd === 'lastusermessage') {
                    const list = Array.isArray(ctx.chatList) ? ctx.chatList : [];
                    for (let li = list.length - 1; li >= 0; li -= 1) {
                        if (list[li] && list[li].role === 'user') { out += String(list[li].content ?? ''); break; }
                    }
                } else if (cmd === 'firstmessage') {
                    out += String(ctx.firstMessage || '');
                } else if (cmd === 'idle_duration' || cmd === 'idleduration') {
                    out += String(ctx.idleDuration || '0s');
                } else if (cmd === 'role') {
                    out += ctx.msgRole || 'char';
                } else if (cmd === 'br' || cmd === 'newline') {
                    out += '\n';
                } else if (cmd === 'blank' || cmd === 'comment' || cmd === 'hidden_key' || cmd === 'hiddenkey' || cmd.startsWith('//')) {
                    // hidden / non-prose
                } else if (cmd === 'chat_index' || cmd === 'chatindex' || cmd === 'chat_id') {
                    out += String(ctx.chatIndex ?? 0);
                } else if (cmd === 'lastmessageid' || cmd === 'last_message_id') {
                    out += String(ctx.lastMessageId ?? 0);
                } else if (cmd === 'message_count' || cmd === 'msgcount') {
                    out += String(Array.isArray(ctx.chatList) ? ctx.chatList.length : Math.max(0, (ctx.lastMessageId ?? -1) + 1));
                } else if (cmd === 'is_first_msg' || cmd === 'isfirstmsg') {
                    out += (ctx.chatIndex === -1 || ctx.chatIndex === 0) ? '1' : '0';
                } else if (cmd === 'is_last_msg' || cmd === 'islastmsg') {
                    out += (ctx.chatIndex === ctx.lastMessageId) ? '1' : '0';
                } else if (cmd === 'previous_chat_log' || cmd === 'previouschatlog') {
                    const idx = Number(evalCBS(effectiveParts[1] || '', ctx, depth + 1).trim());
                    if (Array.isArray(ctx.chatList) && Number.isInteger(idx) && idx >= 0 && idx < ctx.chatList.length) {
                        out += String((ctx.chatList[idx] && ctx.chatList[idx].content) ?? '');
                    }
                } else if (cmd === 'history' || cmd === 'raw_history') {
                    const sub = evalCBS(effectiveParts[1] || '', ctx, depth + 1).trim().toLowerCase();
                    const list = Array.isArray(ctx.chatList) ? ctx.chatList : [];
                    if (sub === 'role') {
                        out += JSON.stringify(list.map((m) => `${m && m.role === 'user' ? 'user' : 'char'}: ${String((m && m.content) ?? '')}`));
                    } else {
                        out += JSON.stringify(list.map((m) => String((m && m.content) ?? '')));
                    }
                } else if (cmd === 'array' || cmd === 'makearray' || cmd === 'a') {
                    out += JSON.stringify(effectiveParts.slice(1).map((p) => evalCBS(p, ctx, depth + 1)));
                } else if (cmd === 'length') {
                    const valStr = evalCBS(effectiveParts[1] || '', ctx, depth + 1);
                    const tr = valStr.trim();
                    let lenOut = null;
                    if (tr.startsWith('[')) {
                        try {
                            const parsed = JSON.parse(tr);
                            if (Array.isArray(parsed)) lenOut = String(parsed.length);
                        } catch (_) {}
                    }
                    out += lenOut !== null ? lenOut : String(valStr.length);
                } else if (cmd === 'contains') {
                    const hay = evalCBS(effectiveParts[1] || '', ctx, depth + 1);
                    const needle = evalCBS(effectiveParts[2] || '', ctx, depth + 1);
                    out += hay.includes(needle) ? '1' : '0';
                } else if (cmd === 'replace') {
                    const srcText = evalCBS(effectiveParts[1] || '', ctx, depth + 1);
                    const fromStr = evalCBS(effectiveParts[2] || '', ctx, depth + 1);
                    const toStr = evalCBS(effectiveParts[3] || '', ctx, depth + 1);
                    out += srcText.split(fromStr).join(toStr);
                } else if (cmd === 'ruby') {
                    const baseTxt = evalCBS(effectiveParts[1] || '', ctx, depth + 1);
                    const rtTxt = evalCBS(effectiveParts[2] || '', ctx, depth + 1);
                    out += `<ruby>${baseTxt}<rt>${rtTxt}</rt></ruby>`;
                } else if (cmd === 'random') {
                    let choices = effectiveParts.slice(1).map((p) => evalCBS(p, ctx, depth + 1));
                    if (choices.length === 1) {
                        if (choices[0].includes(':')) choices = choices[0].split(':');
                        else if (choices[0].includes(',')) choices = choices[0].split(',');
                    }
                    if (choices.length) out += String(choices[Math.floor(Math.random() * choices.length)] ?? '');
                } else if (cmd === 'roll') {
                    const spec = evalCBS(effectiveParts[1] || '20', ctx, depth + 1).trim();
                    const dm = spec.match(/^(\d+)d(\d+)$/i);
                    if (dm) {
                        const cnt = Math.min(100, Math.max(1, Number(dm[1]) || 1));
                        const sides = Math.max(1, Number(dm[2]) || 20);
                        let total = 0;
                        for (let ri = 0; ri < cnt; ri += 1) total += 1 + Math.floor(Math.random() * sides);
                        out += String(total);
                    } else {
                        const sides = Math.max(1, Number(spec) || 20);
                        out += String(1 + Math.floor(Math.random() * sides));
                    }
                } else if (cmd === 'u' || cmd === 'unicode') {
                    const cp = parseInt(evalCBS(effectiveParts[1] || '', ctx, depth + 1).trim(), 16);
                    if (Number.isFinite(cp) && cp >= 0 && cp <= 0x10FFFF) out += String.fromCodePoint(cp);
                } else if (cmd === 'time' || cmd === 'date' || cmd === 'isodate' || cmd === 'isotime' || cmd === 'unixtime') {
                    const d = new Date();
                    if (cmd === 'unixtime') {
                        out += String(Math.floor(d.getTime() / 1000));
                    } else if (cmd === 'isodate') {
                        out += d.toISOString().slice(0, 10);
                    } else if (cmd === 'isotime') {
                        out += d.toISOString().slice(11, 19);
                    } else {
                        const pad = (n) => String(n).padStart(2, '0');
                        const defFmt = cmd === 'date' ? 'YYYY-MM-DD' : 'HH:mm:ss';
                        const fmt = evalCBS(effectiveParts[1] || defFmt, ctx, depth + 1).trim() || defFmt;
                        const tMap = { YYYY: String(d.getFullYear()), YY: String(d.getFullYear()).slice(-2), MM: pad(d.getMonth() + 1), DD: pad(d.getDate()), HH: pad(d.getHours()), mm: pad(d.getMinutes()), ss: pad(d.getSeconds()) };
                        out += fmt.replace(/YYYY|YY|MM|DD|HH|mm|ss/g, (tk) => tMap[tk] ?? tk);
                    }
                } else if (cmd === 'slot') {
                    const k = evalCBS(parts[1] || '', ctx, depth + 1).trim();
                    const slots = ctx.slots || {};
                    if (k && Object.prototype.hasOwnProperty.call(slots, k)) {
                        out += String(slots[k]);
                    } else if (!k) {
                        const first = Object.values(slots)[0];
                        out += first !== undefined ? String(first) : '';
                    }
                } else if (cmd === 'module_assetlist' || cmd === 'moduleassetlist') {
                    const ns = evalCBS(parts.slice(1).join('::'), ctx, depth + 1);
                    out += getModuleAssetListJson(ns, ctx);
                } else if (cmd === 'assetlist' || cmd === 'char_assetlist') {
                    const list = Array.isArray(ctx && ctx.charAssetNames) ? ctx.charAssetNames : [];
                    out += JSON.stringify(list);
                } else if (cmd === 'emotionlist') {
                    const list = Array.isArray(ctx && ctx.emotionNames) ? ctx.emotionNames : [];
                    out += JSON.stringify(list);
                } else if (cmd === 'button') {
                    const lbl = evalCBS(parts[1] || '', ctx, depth + 1).trim();
                    const trig = evalCBS(parts[2] || '', ctx, depth + 1).trim();
                    if (trig) {
                        out += `<button type="button" class="risu-cbs-btn" risu-trigger="${escapeHtml(trig)}">${escapeHtml(lbl || trig)}</button>`;
                    }
                } else if (cmd === 'getvar' || cmd === 'getchatvar' || cmd === 'var') {
                    const k = evalCBS(parts[1] || '', ctx, depth + 1).trim();
                    out += Object.prototype.hasOwnProperty.call(ctx.vars, k) ? String(ctx.vars[k]) : 'null';
                } else if (cmd === 'setvar') {
                    const k = evalCBS(parts[1] || '', ctx, depth + 1).trim();
                    const v = evalCBS(parts.slice(2).join('::'), ctx, depth + 1);
                    if (k) ctx.vars[k] = v;
                } else if (cmd === 'setdefaultvar') {
                    const k = evalCBS(parts[1] || '', ctx, depth + 1).trim();
                    const v = evalCBS(parts.slice(2).join('::'), ctx, depth + 1);
                    if (k && (!Object.prototype.hasOwnProperty.call(ctx.vars, k) || ctx.vars[k] === 'null' || ctx.vars[k] === '')) {
                        ctx.vars[k] = v;
                    }
                } else if (cmd === 'addvar' || cmd === 'subvar' || cmd === 'mulvar' || cmd === 'divvar') {
                    const k = evalCBS(parts[1] || '', ctx, depth + 1).trim();
                    const operand = Number(evalCBS(parts[2] || '0', ctx, depth + 1)) || 0;
                    const curNum = Number(ctx.vars[k]) || 0;
                    if (k) {
                        if (cmd === 'addvar') ctx.vars[k] = String(curNum + operand);
                        else if (cmd === 'subvar') ctx.vars[k] = String(curNum - operand);
                        else if (cmd === 'mulvar') ctx.vars[k] = String(curNum * operand);
                        else ctx.vars[k] = operand === 0 ? '0' : String(curNum / operand);
                    }
                } else if (cmd === 'gettempvar' || cmd === 'tempvar') {
                    const k = evalCBS(parts[1] || '', ctx, depth + 1).trim();
                    out += Object.prototype.hasOwnProperty.call(ctx.tempVars, k) ? String(ctx.tempVars[k]) : '';
                } else if (cmd === 'settempvar') {
                    const k = evalCBS(parts[1] || '', ctx, depth + 1).trim();
                    const v = evalCBS(parts.slice(2).join('::'), ctx, depth + 1);
                    if (k) ctx.tempVars[k] = v;
                } else if (cmd === 'getglobalvar' || cmd === 'globalvar' || cmd === 'toggle') {
                    const k = evalCBS(parts[1] || '', ctx, depth + 1).trim();
                    if (Object.prototype.hasOwnProperty.call(ctx.globalVars, k)) out += String(ctx.globalVars[k]);
                    else if (Object.prototype.hasOwnProperty.call(ctx.globalVars, 'toggle_' + k)) out += String(ctx.globalVars['toggle_' + k]);
                    else out += 'null';
                } else if (cmd === 'equal' || cmd === 'eq' || cmd === '==') {
                    const a = evalCBS(parts[1] || '', ctx, depth + 1).trim();
                    const b = evalCBS(parts[2] || '', ctx, depth + 1).trim();
                    const na = Number(a);
                    const nb = Number(b);
                    out += (a === b || (cmd !== 'equal' && a !== '' && b !== '' && Number.isFinite(na) && Number.isFinite(nb) && na === nb)) ? '1' : '0';
                } else if (cmd === 'not_equal' || cmd === 'notequal' || cmd === 'neq' || cmd === '!=') {
                    const a = evalCBS(parts[1] || '', ctx, depth + 1).trim();
                    const b = evalCBS(parts[2] || '', ctx, depth + 1).trim();
                    const na = Number(a);
                    const nb = Number(b);
                    out += (a !== b && !(cmd !== 'not_equal' && cmd !== 'notequal' && a !== '' && b !== '' && Number.isFinite(na) && Number.isFinite(nb) && na === nb)) ? '1' : '0';
                } else if (cmd === 'greater' || cmd === 'gt' || cmd === 'greaterthan' || cmd === 'greater_than' || cmd === '>') {
                    const a = Number(evalCBS(parts[1] || '', ctx, depth + 1).trim());
                    const b = Number(evalCBS(parts[2] || '', ctx, depth + 1).trim());
                    out += a > b ? '1' : '0';
                } else if (cmd === 'less' || cmd === 'lt' || cmd === 'lessthan' || cmd === 'less_than' || cmd === '<') {
                    const a = Number(evalCBS(parts[1] || '', ctx, depth + 1).trim());
                    const b = Number(evalCBS(parts[2] || '', ctx, depth + 1).trim());
                    out += a < b ? '1' : '0';
                } else if (cmd === 'greater_equal' || cmd === 'greaterequal' || cmd === 'gte' || cmd === 'greaterthanequal' || cmd === 'greater_than_equal' || cmd === '>=') {
                    const a = Number(evalCBS(parts[1] || '', ctx, depth + 1).trim());
                    const b = Number(evalCBS(parts[2] || '', ctx, depth + 1).trim());
                    out += a >= b ? '1' : '0';
                } else if (cmd === 'less_equal' || cmd === 'lessequal' || cmd === 'lte' || cmd === 'lessthanequal' || cmd === 'less_than_equal' || cmd === '<=') {
                    const a = Number(evalCBS(parts[1] || '', ctx, depth + 1).trim());
                    const b = Number(evalCBS(parts[2] || '', ctx, depth + 1).trim());
                    out += a <= b ? '1' : '0';
                } else if (cmd === 'tonumber') {
                    const n = Number(evalCBS(parts[1] || '', ctx, depth + 1).trim());
                    out += Number.isFinite(n) ? String(n) : '0';
                } else if (cmd === 'return') {
                    out += evalCBS(parts[1] || '', ctx, depth + 1);
                } else if (cmd === 'and' || cmd === 'all') {
                    const vals = parts.slice(1).map((p) => evalCBS(p, ctx, depth + 1));
                    out += vals.length && vals.every((v) => isCbsTruthy(v)) ? '1' : '0';
                } else if (cmd === 'or' || cmd === 'any') {
                    const vals = parts.slice(1).map((p) => evalCBS(p, ctx, depth + 1));
                    out += vals.some((v) => isCbsTruthy(v)) ? '1' : '0';
                } else if (cmd === 'not') {
                    out += isCbsTruthy(evalCBS(parts[1] || '', ctx, depth + 1)) ? '0' : '1';
                } else if (cmd === 'abs') {
                    const v = Number(evalCBS(parts.slice(1).join('::'), ctx, depth + 1).trim()) || 0;
                    out += String(Math.abs(v));
                } else if (cmd === 'sum') {
                    let s = 0;
                    for (const p of parts.slice(1)) {
                        s += Number(evalCBS(p, ctx, depth + 1).trim()) || 0;
                    }
                    out += String(s);
                } else if (cmd === 'calc') {
                    out += evalSimpleExpr(evalCBS(parts.slice(1).join('::'), ctx, depth + 1));
                } else if (cmd === 'trim') {
                    out += evalCBS(parts.slice(1).join('::'), ctx, depth + 1).trim();
                } else if (cmd === 'lower' || cmd === 'lowercase') {
                    out += evalCBS(parts.slice(1).join('::'), ctx, depth + 1).toLowerCase();
                } else if (cmd === 'upper' || cmd === 'uppercase') {
                    out += evalCBS(parts.slice(1).join('::'), ctx, depth + 1).toUpperCase();
                } else if (cmd === 'includes') {
                    const hay = evalCBS(parts[1] ?? '', ctx, depth + 1);
                    const needle = evalCBS(parts.slice(2).join('::'), ctx, depth + 1);
                    let found = hay.includes(needle);
                    if (!found && hay.trim().startsWith('[')) {
                        try {
                            const arr = JSON.parse(hay);
                            if (Array.isArray(arr)) found = arr.some((item) => String(item) === needle);
                        } catch {}
                    }
                    out += found ? '1' : '0';
                } else if (cmd === 'startswith') {
                    const hay = evalCBS(parts[1] ?? '', ctx, depth + 1);
                    const prefix = evalCBS(parts.slice(2).join('::'), ctx, depth + 1);
                    out += hay.startsWith(prefix) ? '1' : '0';
                } else if (cmd === 'endswith') {
                    const hay = evalCBS(parts[1] ?? '', ctx, depth + 1);
                    const suffix = evalCBS(parts.slice(2).join('::'), ctx, depth + 1);
                    out += hay.endsWith(suffix) ? '1' : '0';
                } else if (cmd === 'index_of' || cmd === 'indexof') {
                    const hay = evalCBS(parts[1] ?? '', ctx, depth + 1);
                    const needle = evalCBS(parts.slice(2).join('::'), ctx, depth + 1);
                    let idx = -1;
                    if (hay.trim().startsWith('[')) {
                        try {
                            const arr = JSON.parse(hay);
                            if (Array.isArray(arr)) idx = arr.findIndex((item) => String(item) === needle);
                        } catch {}
                    }
                    if (idx < 0 && !hay.trim().startsWith('[')) idx = hay.indexOf(needle);
                    out += String(idx);
                } else if (cmd === 'split') {
                    const src = evalCBS(parts[1] ?? '', ctx, depth + 1);
                    const sep = parts.length > 2 ? evalCBS(parts.slice(2).join('::'), ctx, depth + 1) : ',';
                    out += JSON.stringify(src.split(sep));
                } else if (cmd === 'join') {
                    const rawArr = evalCBS(parts[1] ?? '', ctx, depth + 1).trim();
                    const sep = parts.length > 2 ? evalCBS(parts.slice(2).join('::'), ctx, depth + 1) : ',';
                    let items = [];
                    if (rawArr.startsWith('[')) {
                        try {
                            const parsed = JSON.parse(rawArr);
                            if (Array.isArray(parsed)) items = parsed.map((v) => String(v ?? ''));
                        } catch {}
                    } else if (rawArr) {
                        items = rawArr.split('§');
                    }
                    out += items.join(sep);
                } else if (cmd === 'array_element' || cmd === 'arrayelement') {
                    const rawArr = evalCBS(parts[1] ?? '', ctx, depth + 1).trim();
                    const idx = Math.trunc(Number(evalCBS(parts[2] ?? '0', ctx, depth + 1)));
                    let items = null;
                    if (rawArr.startsWith('[')) {
                        try {
                            const parsed = JSON.parse(rawArr);
                            if (Array.isArray(parsed)) items = parsed;
                        } catch {}
                    }
                    if (items && Number.isInteger(idx)) {
                        const resolvedIdx = idx < 0 ? items.length + idx : idx;
                        if (resolvedIdx >= 0 && resolvedIdx < items.length) {
                            const v = items[resolvedIdx];
                            out += typeof v === 'object' && v !== null ? JSON.stringify(v) : String(v ?? '');
                        }
                    }
                } else if (cmd === 'array_length' || cmd === 'arraylength') {
                    const rawArr = evalCBS(parts[1] ?? '', ctx, depth + 1).trim();
                    let len = 0;
                    if (rawArr.startsWith('[')) {
                        try {
                            const parsed = JSON.parse(rawArr);
                            if (Array.isArray(parsed)) len = parsed.length;
                        } catch {}
                    }
                    out += String(len);
                } else if (cmd === 'round' || cmd === 'floor' || cmd === 'ceil') {
                    const n = Number(evalCBS(parts[1] ?? '0', ctx, depth + 1).trim()) || 0;
                    out += String(cmd === 'round' ? Math.round(n) : (cmd === 'floor' ? Math.floor(n) : Math.ceil(n)));
                } else if (cmd === 'min' || cmd === 'max') {
                    const nums = parts.slice(1).map((p) => Number(evalCBS(p, ctx, depth + 1).trim())).filter((n) => Number.isFinite(n));
                    out += nums.length ? String(cmd === 'min' ? Math.min(...nums) : Math.max(...nums)) : '0';
                } else if (cmd === 'rem' || cmd === 'mod') {
                    const a = Number(evalCBS(parts[1] ?? '0', ctx, depth + 1).trim()) || 0;
                    const b = Number(evalCBS(parts[2] ?? '1', ctx, depth + 1).trim()) || 0;
                    out += b === 0 ? '0' : String(a % b);
                } else if (cmd === 'fixnum' || cmd === 'tofixed') {
                    const n = Number(evalCBS(parts[1] ?? '0', ctx, depth + 1).trim()) || 0;
                    const dec = Math.max(0, Math.min(20, Math.trunc(Number(evalCBS(parts[2] ?? '0', ctx, depth + 1).trim()) || 0)));
                    out += n.toFixed(dec);
                } else if (cmd === 'substr' || cmd === 'substring' || cmd === 'slice') {
                    const s = evalCBS(parts[1] ?? '', ctx, depth + 1);
                    const start = Math.trunc(Number(evalCBS(parts[2] ?? '0', ctx, depth + 1).trim()) || 0);
                    if (parts.length > 3) {
                        const end = Math.trunc(Number(evalCBS(parts[3] ?? '0', ctx, depth + 1).trim()) || 0);
                        out += cmd === 'slice' ? s.slice(start, end) : s.substring(start, end);
                    } else {
                        out += cmd === 'slice' ? s.slice(start) : s.substring(start);
                    }
                } else if (cmd === 'capitalize') {
                    const s = evalCBS(parts.slice(1).join('::'), ctx, depth + 1);
                    out += s ? (s.charAt(0).toUpperCase() + s.slice(1)) : '';
                } else if (cmd === 'ltrim') {
                    out += evalCBS(parts.slice(1).join('::'), ctx, depth + 1).trimStart();
                } else if (cmd === 'rtrim') {
                    out += evalCBS(parts.slice(1).join('::'), ctx, depth + 1).trimEnd();
                } else if (cmd === 'padstart' || cmd === 'padend') {
                    const s = evalCBS(parts[1] ?? '', ctx, depth + 1);
                    const len = Math.max(0, Math.trunc(Number(evalCBS(parts[2] ?? '0', ctx, depth + 1).trim()) || 0));
                    const fill = parts.length > 3 ? evalCBS(parts[3] ?? ' ', ctx, depth + 1) : ' ';
                    out += cmd === 'padstart' ? s.padStart(len, fill) : s.padEnd(len, fill);
                } else if (cmd === 'repeat') {
                    const s = evalCBS(parts[1] ?? '', ctx, depth + 1);
                    const cnt = Math.max(0, Math.min(1000, Math.trunc(Number(evalCBS(parts[2] ?? '0', ctx, depth + 1).trim()) || 0)));
                    out += s.repeat(cnt);
                } else if (cmd === 'reverse') {
                    const s = evalCBS(parts.slice(1).join('::'), ctx, depth + 1);
                    if (s.trim().startsWith('[')) {
                        try {
                            const arr = JSON.parse(s);
                            if (Array.isArray(arr)) { out += JSON.stringify([...arr].reverse()); pos = closeAt + 2; continue; }
                        } catch {}
                    }
                    out += Array.from(s).reverse().join('');
                } else if (cmd === 'escape') {
                    out += escapeHtml(evalCBS(parts.slice(1).join('::'), ctx, depth + 1));
                } else if (cmd === 'unescape') {
                    out += evalCBS(parts.slice(1).join('::'), ctx, depth + 1)
                        .replace(/&lt;/g, '<').replace(/&gt;/g, '>').replace(/&quot;/g, '"').replace(/&#39;/g, "'").replace(/&amp;/g, '&');
                } else if (cmd === 'dictelement' || cmd === 'dict_element' || cmd === 'object_element') {
                    const rawObj = evalCBS(parts[1] ?? '', ctx, depth + 1).trim();
                    const key = evalCBS(parts[2] ?? '', ctx, depth + 1);
                    try {
                        const obj = JSON.parse(rawObj);
                        if (obj && typeof obj === 'object' && Object.prototype.hasOwnProperty.call(obj, key)) {
                            const v = obj[key];
                            out += typeof v === 'object' && v !== null ? JSON.stringify(v) : String(v ?? '');
                        }
                    } catch {}
                } else if (cmd === 'object_keys' || cmd === 'object_values') {
                    const rawObj = evalCBS(parts[1] ?? '', ctx, depth + 1).trim();
                    try {
                        const obj = JSON.parse(rawObj);
                        if (obj && typeof obj === 'object') {
                            out += JSON.stringify(cmd === 'object_keys' ? Object.keys(obj) : Object.values(obj));
                        } else out += '[]';
                    } catch { out += '[]'; }
                } else if (cmd === 'makedict' || cmd === 'dict') {
                    const dict = {};
                    for (const pair of parts.slice(1)) {
                        const ev = evalCBS(pair, ctx, depth + 1);
                        const eqIdx = ev.indexOf('=');
                        if (eqIdx > 0) dict[ev.slice(0, eqIdx).trim()] = ev.slice(eqIdx + 1);
                    }
                    out += JSON.stringify(dict);
                } else if (cmd === 'array_push') {
                    const rawArr = evalCBS(parts[1] ?? '', ctx, depth + 1).trim();
                    let arr = [];
                    try { const p = JSON.parse(rawArr); if (Array.isArray(p)) arr = p; } catch {}
                    for (const extra of parts.slice(2)) arr.push(evalCBS(extra, ctx, depth + 1));
                    out += JSON.stringify(arr);
                } else if (cmd === 'array_slice') {
                    const rawArr = evalCBS(parts[1] ?? '', ctx, depth + 1).trim();
                    const start = Math.trunc(Number(evalCBS(parts[2] ?? '0', ctx, depth + 1).trim()) || 0);
                    let arr = [];
                    try { const p = JSON.parse(rawArr); if (Array.isArray(p)) arr = p; } catch {}
                    if (parts.length > 3) {
                        const end = Math.trunc(Number(evalCBS(parts[3] ?? '0', ctx, depth + 1).trim()) || 0);
                        out += JSON.stringify(arr.slice(start, end));
                    } else {
                        out += JSON.stringify(arr.slice(start));
                    }
                } else if (cmd === 'array_includes') {
                    const rawArr = evalCBS(parts[1] ?? '', ctx, depth + 1).trim();
                    const needle = evalCBS(parts[2] ?? '', ctx, depth + 1);
                    let ok = false;
                    try { const p = JSON.parse(rawArr); if (Array.isArray(p)) ok = p.some((x) => String(x) === needle); } catch {}
                    out += ok ? '1' : '0';
                } else if (cmd === 'range') {
                    const a = Math.trunc(Number(evalCBS(parts[1] ?? '0', ctx, depth + 1).trim()) || 0);
                    const b = parts.length > 2 ? Math.trunc(Number(evalCBS(parts[2] ?? '0', ctx, depth + 1).trim()) || 0) : a;
                    const s = parts.length > 2 ? a : 0;
                    const e = parts.length > 2 ? b : a;
                    const step = parts.length > 3 ? (Math.trunc(Number(evalCBS(parts[3] ?? '1', ctx, depth + 1).trim()) || 1) || 1) : (s <= e ? 1 : -1);
                    const res = [];
                    for (let v = s; step > 0 ? v < e : v > e; v += step) {
                        if (res.length >= 2000) break;
                        res.push(v);
                    }
                    out += JSON.stringify(res);
                } else if (cmd === 'spread') {
                    const rawArr = evalCBS(parts[1] ?? '', ctx, depth + 1).trim();
                    try {
                        const p = JSON.parse(rawArr);
                        if (Array.isArray(p)) out += p.join('::');
                    } catch {}
                } else if (cmd === 'call') {
                    if ((ctx.callStack || 0) <= 20) {
                        const argData = parts.slice(1).map((p) => evalCBS(p, ctx, depth + 1));
                        const funcName = String(argData[0] || '').trim();
                        const fn = ctx.functions && ctx.functions.get(funcName);
                        if (fn) {
                            let fnBody = fn.data;
                            for (let ai = 0; ai < argData.length; ai += 1) {
                                fnBody = fnBody.split(`{{arg::${ai}}}`).join(String(argData[ai] ?? ''));
                            }
                            out += evalCBS(fnBody, { ...ctx, callArgs: argData, callStack: (ctx.callStack || 0) + 1 }, depth + 1);
                        }
                    }
                } else if (cmd === 'arg') {
                    const idx = Number(evalCBS(parts[1] || '', ctx, depth + 1).trim());
                    if (Array.isArray(ctx.callArgs) && Number.isInteger(idx) && idx >= 0 && idx < ctx.callArgs.length) {
                        out += String(ctx.callArgs[idx] ?? '');
                    }
                } else {
                    out += str.slice(openAt, closeAt + 2);
                }

                pos = closeAt + 2;
            }
            return out;
        }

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

        // ================= Embedded RisuAI Lua Trigger Subset VM =================
        class LuaReturnSignal {
            constructor(vals) { this.vals = vals; }
        }
        class LuaBreakSignal {}
        class LuaMultiRet {
            constructor(vals) { this.vals = vals; }
        }
        class LuaPromptPause {
            constructor(info) { this.info = info; }
        }
        class LuaTable {
            constructor() { this.map = new Map(); }
            get(k) { return this.map.has(k) ? this.map.get(k) : null; }
            set(k, v) {
                if (v === null || v === undefined) this.map.delete(k);
                else this.map.set(k, v);
            }
            length() {
                let n = 0;
                while (this.map.has(n + 1)) n++;
                return n;
            }
        }

        function luaIsTruthy(v) {
            return v !== null && v !== undefined && v !== false;
        }
        function luaFirstVal(v) {
            return v instanceof LuaMultiRet ? (v.vals.length ? v.vals[0] : null) : (v === undefined ? null : v);
        }
        function luaExpandVals(rawVals) {
            const out = [];
            for (let i = 0; i < rawVals.length; i++) {
                const v = rawVals[i];
                if (v instanceof LuaMultiRet) {
                    if (i === rawVals.length - 1) out.push(...v.vals);
                    else out.push(v.vals.length ? v.vals[0] : null);
                } else {
                    out.push(v === undefined ? null : v);
                }
            }
            return out;
        }
        function luaToNum(v) {
            if (typeof v === 'number') return v;
            if (typeof v === 'string') {
                const t = v.trim();
                if (!t) return NaN;
                const n = Number(t);
                return Number.isFinite(n) ? n : NaN;
            }
            return NaN;
        }
        function luaToStr(v) {
            if (v === null || v === undefined) return 'nil';
            if (typeof v === 'boolean') return v ? 'true' : 'false';
            if (typeof v === 'number') return String(v);
            if (typeof v === 'string') return v;
            if (v instanceof LuaTable) return 'table';
            if (typeof v === 'function') return 'function';
            return String(v);
        }
        function toLuaValue(jsVal) {
            if (jsVal === null || jsVal === undefined) return null;
            if (Array.isArray(jsVal)) {
                const t = new LuaTable();
                for (let i = 0; i < jsVal.length; i++) t.set(i + 1, toLuaValue(jsVal[i]));
                return t;
            }
            if (typeof jsVal === 'object' && !(jsVal instanceof LuaTable)) {
                const t = new LuaTable();
                for (const [k, v] of Object.entries(jsVal)) t.set(k, toLuaValue(v));
                return t;
            }
            return jsVal;
        }
        function luaTableToArray(tbl) {
            if (Array.isArray(tbl)) return tbl.map((x) => luaToStr(x));
            if (!(tbl instanceof LuaTable)) return [];
            const out = [];
            const len = tbl.length();
            for (let i = 1; i <= len; i++) out.push(luaToStr(tbl.get(i)));
            return out;
        }

        function luaPatternClassChar(ch) {
            switch (ch) {
                case 'a': return 'A-Za-z';
                case 'A': return '^A-Za-z';
                case 'd': return '0-9';
                case 'D': return '^0-9';
                case 'l': return 'a-z';
                case 'L': return '^a-z';
                case 'u': return 'A-Z';
                case 'U': return '^A-Z';
                case 'w': return 'A-Za-z0-9';
                case 'W': return '^A-Za-z0-9';
                case 's': return '\\s';
                case 'S': return '\\S';
                case 'x': return '0-9A-Fa-f';
                case 'X': return '^0-9A-Fa-f';
                case 'c': return '\\x00-\\x1f\\x7f';
                case 'C': return '^\\x00-\\x1f\\x7f';
                case 'p': return '\\x21-\\x2f\\x3a-\\x40\\x5b-\\x60\\x7b-\\x7e';
                case 'P': return '^\\x21-\\x2f\\x3a-\\x40\\x5b-\\x60\\x7b-\\x7e';
                case 'z': return '\\x00';
                default: return null;
            }
        }
        function luaEscapeRegex(ch) {
            return ch.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
        }
        function luaPatternToRegExp(pat, global = false) {
            const s = String(pat || '');
            let rs = '';
            let i = 0;
            while (i < s.length) {
                const c = s[i];
                if (c === '^' && i === 0) {
                    rs += '^';
                    i++;
                    continue;
                }
                if (c === '$' && i === s.length - 1) {
                    rs += '$';
                    i++;
                    continue;
                }
                let atom = '';
                if (c === '%' && i + 1 < s.length) {
                    const nxt = s[i + 1];
                    const cls = luaPatternClassChar(nxt);
                    atom = cls ? `[${cls}]` : luaEscapeRegex(nxt);
                    i += 2;
                } else if (c === '[') {
                    let j = i + 1;
                    let cls = '[';
                    if (s[j] === '^') { cls += '^'; j++; }
                    if (s[j] === ']') { cls += '\\]'; j++; }
                    while (j < s.length && s[j] !== ']') {
                        if (s[j] === '%' && j + 1 < s.length) {
                            const pCls = luaPatternClassChar(s[j + 1]);
                            cls += pCls ? pCls : luaEscapeRegex(s[j + 1]);
                            j += 2;
                        } else if (s[j] === '\\' || s[j] === '[') {
                            cls += '\\' + s[j++];
                        } else {
                            cls += s[j++];
                        }
                    }
                    cls += ']';
                    atom = cls;
                    i = j < s.length ? j + 1 : s.length;
                } else if (c === '.') {
                    atom = '[\\s\\S]';
                    i++;
                } else if (c === '(' || c === ')') {
                    rs += c;
                    i++;
                    continue;
                } else {
                    atom = luaEscapeRegex(c);
                    i++;
                }

                const q = s[i];
                if (q === '-') {
                    rs += atom + '*?';
                    i++;
                } else if (q === '*' || q === '+' || q === '?') {
                    rs += atom + q;
                    i++;
                } else {
                    rs += atom;
                }
            }
            return new RegExp(rs, global ? 'g' : '');
        }
        function luaStringFormat(fmt, args) {
            let idx = 0;
            return String(fmt || '').replace(/%(%|[-+0 #]*\d*(?:\.\d+)?[diuoxXeEfFgGsScq])/g, (m, spec) => {
                if (spec === '%') return '%';
                const val = args[idx++];
                const type = spec[spec.length - 1];
                const flagsMatch = spec.slice(0, -1).match(/^([-+0 #]*)(\d*)(?:\.(\d+))?$/);
                const flags = (flagsMatch && flagsMatch[1]) || '';
                const width = (flagsMatch && flagsMatch[2]) ? parseInt(flagsMatch[2], 10) : 0;
                const prec = (flagsMatch && flagsMatch[3] !== undefined) ? parseInt(flagsMatch[3], 10) : null;
                let out = '';
                if (type === 'd' || type === 'i' || type === 'u') {
                    const n = Math.trunc(Number(val) || 0);
                    const neg = n < 0;
                    let digits = String(Math.abs(n));
                    const padLen = prec !== null ? prec : (flags.includes('0') ? Math.max(0, width - (neg ? 1 : 0)) : 0);
                    if (digits.length < padLen) digits = digits.padStart(padLen, '0');
                    out = (neg ? '-' : '') + digits;
                } else if (type === 'x' || type === 'X') {
                    const n = Math.trunc(Number(val) || 0) >>> 0;
                    out = n.toString(16);
                    if (type === 'X') out = out.toUpperCase();
                } else if (type === 'o') {
                    out = (Math.trunc(Number(val) || 0) >>> 0).toString(8);
                } else if (type === 'f' || type === 'F' || type === 'g' || type === 'G') {
                    const n = Number(val) || 0;
                    out = prec !== null ? n.toFixed(prec) : String(n);
                } else if (type === 'c') {
                    out = String.fromCharCode(Number(val) || 0);
                } else if (type === 'q') {
                    out = JSON.stringify(luaToStr(val));
                } else {
                    out = luaToStr(val);
                    if (prec !== null) out = out.slice(0, prec);
                }
                if (width && out.length < width) {
                    const padChar = (flags.includes('0') && 'diuoxXfFgG'.includes(type) && !flags.includes('-')) ? '0' : ' ';
                    out = flags.includes('-') ? out.padEnd(width, ' ') : out.padStart(width, padChar);
                }
                return out;
            });
        }

        function tokenizeLua(src) {
            const keywords = new Set([
                'and', 'break', 'do', 'else', 'elseif', 'end', 'false', 'for', 'function',
                'goto', 'if', 'in', 'local', 'nil', 'not', 'or', 'repeat', 'return',
                'then', 'true', 'until', 'while',
            ]);
            const tokens = [];
            let i = 0;
            const len = src.length;

            const readLongBracket = (startIdx) => {
                if (src[startIdx] !== '[') return null;
                let j = startIdx + 1;
                while (j < len && src[j] === '=') j++;
                if (src[j] !== '[') return null;
                const eqCount = j - startIdx - 1;
                const closeSeq = ']' + '='.repeat(eqCount) + ']';
                let bodyStart = j + 1;
                if (src[bodyStart] === '\r' && src[bodyStart + 1] === '\n') bodyStart += 2;
                else if (src[bodyStart] === '\n') bodyStart += 1;
                const closeIdx = src.indexOf(closeSeq, bodyStart);
                if (closeIdx < 0) throw new Error('Unclosed long bracket in Lua');
                return { text: src.slice(bodyStart, closeIdx), end: closeIdx + closeSeq.length };
            };

            while (i < len) {
                const c = src[i];
                if (c === ' ' || c === '\t' || c === '\r' || c === '\n' || c === '\u00A0') {
                    i++;
                    continue;
                }
                if (c === '-' && src[i + 1] === '-') {
                    if (src[i + 2] === '[') {
                        const lb = readLongBracket(i + 2);
                        if (lb) { i = lb.end; continue; }
                    }
                    while (i < len && src[i] !== '\n') i++;
                    continue;
                }
                if (c === '[') {
                    const lb = readLongBracket(i);
                    if (lb) {
                        tokens.push({ t: 'str', v: lb.text });
                        i = lb.end;
                        continue;
                    }
                }
                if (c === '"' || c === "'") {
                    const q = c;
                    i++;
                    let out = '';
                    while (i < len && src[i] !== q) {
                        if (src[i] === '\\' && i + 1 < len) {
                            const n = src[++i];
                            if (n === 'n') out += '\n';
                            else if (n === 'r') out += '\r';
                            else if (n === 't') out += '\t';
                            else if (n === 'a') out += '\x07';
                            else if (n === 'b') out += '\b';
                            else if (n === 'f') out += '\f';
                            else if (n === 'v') out += '\v';
                            else if (n === '\r') { if (src[i + 1] === '\n') i++; out += '\n'; }
                            else if (n === '\n') out += '\n';
                            else if (n === 'z') { while (i + 1 < len && /\s/.test(src[i + 1])) i++; }
                            else if (n === 'x' && /^[0-9a-fA-F]{2}/.test(src.slice(i + 1, i + 3))) {
                                out += String.fromCharCode(parseInt(src.slice(i + 1, i + 3), 16));
                                i += 2;
                            } else if (n === 'u' && src[i + 1] === '{') {
                                const endU = src.indexOf('}', i + 2);
                                if (endU > i + 2) {
                                    out += String.fromCodePoint(parseInt(src.slice(i + 2, endU), 16));
                                    i = endU;
                                }
                            } else if (/[0-9]/.test(n)) {
                                let digits = n;
                                if (/[0-9]/.test(src[i + 1] || '')) digits += src[++i];
                                if (/[0-9]/.test(src[i + 1] || '')) digits += src[++i];
                                out += String.fromCharCode(parseInt(digits, 10));
                            } else {
                                out += n;
                            }
                            i++;
                        } else {
                            out += src[i++];
                        }
                    }
                    if (src[i] === q) i++;
                    tokens.push({ t: 'str', v: out });
                    continue;
                }
                if (/[0-9]/.test(c) || (c === '.' && /[0-9]/.test(src[i + 1] || ''))) {
                    const hex = src.slice(i).match(/^0[xX][0-9a-fA-F]+/);
                    if (hex) {
                        tokens.push({ t: 'num', v: parseInt(hex[0], 16) });
                        i += hex[0].length;
                        continue;
                    }
                    const num = src.slice(i).match(/^(?:\d+\.?\d*|\.\d+)(?:[eE][+-]?\d+)?/);
                    if (num) {
                        tokens.push({ t: 'num', v: Number(num[0]) });
                        i += num[0].length;
                        continue;
                    }
                }
                if (/[a-zA-Z_]/.test(c)) {
                    let j = i + 1;
                    while (j < len && /[a-zA-Z0-9_]/.test(src[j])) j++;
                    const w = src.slice(i, j);
                    tokens.push({ t: keywords.has(w) ? 'kw' : 'id', v: w });
                    i = j;
                    continue;
                }
                const three = src.slice(i, i + 3);
                if (three === '...') {
                    tokens.push({ t: 'op', v: '...' });
                    i += 3;
                    continue;
                }
                const two = src.slice(i, i + 2);
                if (two === '..' || two === '==' || two === '~=' || two === '<=' || two === '>=' || two === '//' || two === '<<' || two === '>>') {
                    tokens.push({ t: 'op', v: two });
                    i += 2;
                    continue;
                }
                tokens.push({ t: 'op', v: c });
                i++;
            }
            tokens.push({ t: 'eof', v: '' });
            return tokens;
        }

        function parseLua(src) {
            const toks = tokenizeLua(src);
            let pos = 0;
            const peek = (offset = 0) => toks[Math.min(pos + offset, toks.length - 1)];
            const at = (t, v) => {
                const tk = peek();
                return tk.t === t && (v === undefined || tk.v === v);
            };
            const consume = (t, v) => {
                const tk = peek();
                if (t && tk.t !== t) throw new Error(`Lua parse error: expected ${t} ${v || ''}, got ${tk.t} '${tk.v}'`);
                if (v !== undefined && tk.v !== v) throw new Error(`Lua parse error: expected '${v}', got '${tk.v}'`);
                pos++;
                return tk;
            };
            const tryOp = (v) => {
                if (at('op', v)) { pos++; return true; }
                return false;
            };
            const tryKw = (v) => {
                if (at('kw', v)) { pos++; return true; }
                return false;
            };

            function parseBlock(stopKws) {
                const stmts = [];
                while (!at('eof') && !(peek().t === 'kw' && stopKws.has(peek().v))) {
                    while (tryOp(';')) {}
                    if (at('eof') || (peek().t === 'kw' && stopKws.has(peek().v))) break;
                    const st = parseStmt();
                    if (st) stmts.push(st);
                    if (st && st.type === 'return') {
                        while (tryOp(';')) {}
                        break;
                    }
                }
                return stmts;
            }

            function parseNameList() {
                const names = [consume('id').v];
                while (at('op', ',') && peek(1).t === 'id') {
                    pos++;
                    names.push(consume('id').v);
                }
                return names;
            }

            function parseExprList() {
                const exprs = [parseExpr()];
                while (tryOp(',')) exprs.push(parseExpr());
                return exprs;
            }

            function parseParams() {
                consume('op', '(');
                const params = [];
                let vararg = false;
                if (!at('op', ')')) {
                    while (true) {
                        if (tryOp('...')) {
                            vararg = true;
                            break;
                        }
                        params.push(consume('id').v);
                        if (!tryOp(',')) break;
                    }
                }
                consume('op', ')');
                return { params, vararg };
            }

            function parseFuncBody(addSelf = false) {
                const { params, vararg } = parseParams();
                const finalParams = addSelf ? ['self', ...params] : params;
                const body = parseBlock(new Set(['end']));
                consume('kw', 'end');
                return { type: 'funcExpr', params: finalParams, vararg, body };
            }

            function parseTable() {
                consume('op', '{');
                const fields = [];
                while (!at('op', '}')) {
                    if (tryOp('[')) {
                        const key = parseExpr();
                        consume('op', ']');
                        consume('op', '=');
                        fields.push({ key, val: parseExpr() });
                    } else if (peek().t === 'id' && peek(1).t === 'op' && peek(1).v === '=') {
                        const keyName = consume('id').v;
                        consume('op', '=');
                        fields.push({ key: { type: 'lit', val: keyName }, val: parseExpr() });
                    } else {
                        fields.push({ key: null, val: parseExpr() });
                    }
                    if (!tryOp(',') && !tryOp(';')) break;
                }
                consume('op', '}');
                return { type: 'table', fields };
            }

            function parsePrimary() {
                const tk = peek();
                if (tryOp('(')) {
                    const expr = parseExpr();
                    consume('op', ')');
                    return { type: 'paren', expr };
                }
                if (tk.t === 'id') {
                    pos++;
                    return { type: 'var', name: tk.v };
                }
                throw new Error(`Lua parse error: unexpected token '${tk.v}'`);
            }

            function parseCallArgs() {
                if (at('op', '(')) {
                    pos++;
                    const args = at('op', ')') ? [] : parseExprList();
                    consume('op', ')');
                    return args;
                }
                if (at('op', '{')) return [parseTable()];
                if (at('str')) return [{ type: 'lit', val: consume('str').v }];
                throw new Error(`Lua parse error: expected call args, got '${peek().v}'`);
            }

            function parseSuffixed() {
                let node = parsePrimary();
                while (true) {
                    if (tryOp('.')) {
                        const prop = consume('id').v;
                        node = { type: 'index', obj: node, key: { type: 'lit', val: prop } };
                    } else if (tryOp('[')) {
                        const key = parseExpr();
                        consume('op', ']');
                        node = { type: 'index', obj: node, key };
                    } else if (tryOp(':')) {
                        const method = consume('id').v;
                        const args = parseCallArgs();
                        node = { type: 'methodCall', obj: node, method, args };
                    } else if (at('op', '(') || at('op', '{') || at('str')) {
                        const args = parseCallArgs();
                        node = { type: 'call', fn: node, args };
                    } else {
                        break;
                    }
                }
                return node;
            }

            function parseSimpleExpr() {
                const tk = peek();
                if (tk.t === 'num' || tk.t === 'str') { pos++; return { type: 'lit', val: tk.v }; }
                if (tryKw('nil')) return { type: 'lit', val: null };
                if (tryKw('true')) return { type: 'lit', val: true };
                if (tryKw('false')) return { type: 'lit', val: false };
                if (tryOp('...')) return { type: 'vararg' };
                if (tryKw('function')) return parseFuncBody(false);
                if (at('op', '{')) return parseTable();
                return parseSuffixed();
            }

            const BIN_PREC = {
                or: [1, 1],
                and: [2, 2],
                '<': [3, 3], '>': [3, 3], '<=': [3, 3], '>=': [3, 3], '~=': [3, 3], '==': [3, 3],
                '|': [4, 4],
                '~': [5, 5],
                '&': [6, 6],
                '<<': [7, 7], '>>': [7, 7],
                '..': [8, 7],
                '+': [10, 10], '-': [10, 10],
                '*': [11, 11], '/': [11, 11], '//': [11, 11], '%': [11, 11],
                '^': [14, 13],
            };

            function parseSubExpr(minPrec) {
                let left;
                const tk = peek();
                if (tk.t === 'kw' && tk.v === 'not') {
                    pos++;
                    left = { type: 'unary', op: 'not', arg: parseSubExpr(12) };
                } else if (tk.t === 'op' && (tk.v === '-' || tk.v === '#' || tk.v === '~')) {
                    pos++;
                    left = { type: 'unary', op: tk.v, arg: parseSubExpr(12) };
                } else {
                    left = parseSimpleExpr();
                }

                while (true) {
                    const opTk = peek();
                    const opName = (opTk.t === 'op' || opTk.t === 'kw') ? opTk.v : '';
                    const prec = BIN_PREC[opName];
                    if (!prec || prec[0] < minPrec) break;
                    pos++;
                    const right = parseSubExpr(prec[1]);
                    left = { type: 'binary', op: opName, left, right };
                }
                return left;
            }

            function parseExpr() {
                return parseSubExpr(1);
            }

            function parseStmt() {
                if (tryKw('do')) {
                    const body = parseBlock(new Set(['end']));
                    consume('kw', 'end');
                    return { type: 'do', body };
                }
                if (tryKw('while')) {
                    const cond = parseExpr();
                    consume('kw', 'do');
                    const body = parseBlock(new Set(['end']));
                    consume('kw', 'end');
                    return { type: 'while', cond, body };
                }
                if (tryKw('repeat')) {
                    const body = parseBlock(new Set(['until']));
                    consume('kw', 'until');
                    const cond = parseExpr();
                    return { type: 'repeat', body, cond };
                }
                if (tryKw('if')) {
                    const branches = [];
                    const cond0 = parseExpr();
                    consume('kw', 'then');
                    const body0 = parseBlock(new Set(['elseif', 'else', 'end']));
                    branches.push({ cond: cond0, body: body0 });
                    while (tryKw('elseif')) {
                        const c = parseExpr();
                        consume('kw', 'then');
                        const b = parseBlock(new Set(['elseif', 'else', 'end']));
                        branches.push({ cond: c, body: b });
                    }
                    let elseBody = null;
                    if (tryKw('else')) {
                        elseBody = parseBlock(new Set(['end']));
                    }
                    consume('kw', 'end');
                    return { type: 'if', branches, elseBody };
                }
                if (tryKw('for')) {
                    const firstVar = consume('id').v;
                    if (tryOp('=')) {
                        const start = parseExpr();
                        consume('op', ',');
                        const limit = parseExpr();
                        const step = tryOp(',') ? parseExpr() : { type: 'lit', val: 1 };
                        consume('kw', 'do');
                        const body = parseBlock(new Set(['end']));
                        consume('kw', 'end');
                        return { type: 'forNum', varName: firstVar, start, limit, step, body };
                    }
                    const names = [firstVar];
                    while (tryOp(',')) names.push(consume('id').v);
                    consume('kw', 'in');
                    const iters = parseExprList();
                    consume('kw', 'do');
                    const body = parseBlock(new Set(['end']));
                    consume('kw', 'end');
                    return { type: 'forIn', names, iters, body };
                }
                if (tryKw('function')) {
                    let target = { type: 'var', name: consume('id').v };
                    let isMethod = false;
                    while (tryOp('.')) {
                        const prop = consume('id').v;
                        target = { type: 'index', obj: target, key: { type: 'lit', val: prop } };
                    }
                    if (tryOp(':')) {
                        const prop = consume('id').v;
                        target = { type: 'index', obj: target, key: { type: 'lit', val: prop } };
                        isMethod = true;
                    }
                    const fnExpr = parseFuncBody(isMethod);
                    return { type: 'assign', targets: [target], values: [fnExpr] };
                }
                if (tryKw('local')) {
                    if (tryKw('function')) {
                        const name = consume('id').v;
                        const fnExpr = parseFuncBody(false);
                        return { type: 'local', names: [name], values: [fnExpr], isFuncDecl: true };
                    }
                    const names = parseNameList();
                    const values = tryOp('=') ? parseExprList() : [];
                    return { type: 'local', names, values };
                }
                if (tryKw('return')) {
                    const stop = at('eof') || at('op', ';') || (peek().t === 'kw' && (peek().v === 'end' || peek().v === 'else' || peek().v === 'elseif' || peek().v === 'until'));
                    const values = stop ? [] : parseExprList();
                    return { type: 'return', values };
                }
                if (tryKw('break')) {
                    return { type: 'break' };
                }
                const first = parseSuffixed();
                if (first.type === 'call' || first.type === 'methodCall') {
                    return { type: 'exprStmt', expr: first };
                }
                const targets = [first];
                while (tryOp(',')) {
                    const nxt = parseSuffixed();
                    if (nxt.type === 'call' || nxt.type === 'methodCall') {
                        throw new Error('Lua parse error: syntax error in assignment');
                    }
                    targets.push(nxt);
                }
                consume('op', '=');
                const values = parseExprList();
                return { type: 'assign', targets, values };
            }

            return parseBlock(new Set());
        }

        async function executeRisuLuaTrigger(luaCodes, triggerName, hostApi) {
            const MAX_STEPS = 500000;
            let steps = 0;

            const makeScope = (parent, isVararg = false, varargList = []) => ({
                vars: Object.create(null),
                parent,
                varargList: isVararg ? varargList : (parent ? parent.varargList : []),
            });
            const resolveVar = (scope, name) => {
                let cur = scope;
                while (cur) {
                    if (Object.prototype.hasOwnProperty.call(cur.vars, name)) return cur.vars[name];
                    cur = cur.parent;
                }
                return null;
            };
            const assignVar = (scope, name, val) => {
                let cur = scope;
                while (cur) {
                    if (Object.prototype.hasOwnProperty.call(cur.vars, name)) {
                        cur.vars[name] = val;
                        return;
                    }
                    if (!cur.parent) {
                        cur.vars[name] = val;
                        return;
                    }
                    cur = cur.parent;
                }
            };

            const rootEnv = makeScope(null);
            const strLib = new LuaTable();
            strLib.set('len', (s) => luaToStr(s).length);
            strLib.set('lower', (s) => luaToStr(s).toLowerCase());
            strLib.set('upper', (s) => luaToStr(s).toUpperCase());
            strLib.set('rep', (s, n) => luaToStr(s).repeat(Math.max(0, Math.trunc(Number(n) || 0))));
            strLib.set('sub', (s, i, j) => {
                const str = luaToStr(s);
                const len = str.length;
                let a = Math.trunc(Number(i) || 1);
                let b = j === null || j === undefined ? len : Math.trunc(Number(j));
                if (a < 0) a = len + a + 1;
                if (b < 0) b = len + b + 1;
                a = Math.max(1, a);
                b = Math.min(len, b);
                if (a > b) return '';
                return str.slice(a - 1, b);
            });
            strLib.set('byte', (s, i = 1) => {
                const str = luaToStr(s);
                let idx = Math.trunc(Number(i) || 1);
                if (idx < 0) idx = str.length + idx + 1;
                if (idx < 1 || idx > str.length) return null;
                return str.charCodeAt(idx - 1);
            });
            strLib.set('char', (...codes) => String.fromCharCode(...codes.map((c) => Number(c) || 0)));
            strLib.set('format', (fmt, ...args) => luaStringFormat(fmt, args));
            strLib.set('find', (s, pat, init = 1, plain = false) => {
                const str = luaToStr(s);
                let start = Math.trunc(Number(init) || 1);
                if (start < 0) start = Math.max(1, str.length + start + 1);
                if (plain) {
                    const p = luaToStr(pat);
                    const idx = str.indexOf(p, start - 1);
                    if (idx < 0) return null;
                    return new LuaMultiRet([idx + 1, idx + p.length]);
                }
                const rx = luaPatternToRegExp(pat, false);
                const slice = str.slice(Math.max(0, start - 1));
                const m = rx.exec(slice);
                if (!m) return null;
                const sIdx = (start - 1) + m.index + 1;
                const eIdx = sIdx + m[0].length - 1;
                const caps = m.slice(1).map((x) => (x === undefined ? null : x));
                return new LuaMultiRet([sIdx, eIdx, ...caps]);
            });
            strLib.set('match', (s, pat, init = 1) => {
                const str = luaToStr(s);
                let start = Math.trunc(Number(init) || 1);
                if (start < 0) start = Math.max(1, str.length + start + 1);
                const rx = luaPatternToRegExp(pat, false);
                const m = rx.exec(str.slice(Math.max(0, start - 1)));
                if (!m) return null;
                if (m.length > 1) return new LuaMultiRet(m.slice(1).map((x) => (x === undefined ? null : x)));
                return m[0];
            });
            strLib.set('gmatch', (s, pat) => {
                const str = luaToStr(s);
                const rx = luaPatternToRegExp(pat, true);
                const all = [];
                let m;
                while ((m = rx.exec(str)) !== null) {
                    if (m[0].length === 0) rx.lastIndex++;
                    all.push(m.length > 1 ? new LuaMultiRet(m.slice(1).map((x) => (x === undefined ? null : x))) : m[0]);
                }
                let idx = 0;
                return () => (idx < all.length ? all[idx++] : null);
            });
            strLib.set('gsub', async (s, pat, repl, maxSub) => {
                const str = luaToStr(s);
                const rx = luaPatternToRegExp(pat, true);
                const limit = maxSub === null || maxSub === undefined ? Infinity : Math.max(0, Math.trunc(Number(maxSub) || 0));
                let count = 0;
                let out = '';
                let last = 0;
                let m;
                while (count < limit && (m = rx.exec(str)) !== null) {
                    out += str.slice(last, m.index);
                    const full = m[0];
                    const caps = m.slice(1);
                    let repVal = null;
                    if (typeof repl === 'function') {
                        repVal = luaFirstVal(await repl(...(caps.length ? caps : [full])));
                    } else if (repl instanceof LuaTable) {
                        repVal = repl.get(caps.length ? caps[0] : full);
                    } else {
                        repVal = luaToStr(repl).replace(/%([0-9%])/g, (_, d) => {
                            if (d === '%') return '%';
                            const n = parseInt(d, 10);
                            return n === 0 ? full : (caps[n - 1] ?? '');
                        });
                    }
                    out += (repVal === null || repVal === undefined || repVal === false) ? full : luaToStr(repVal);
                    count++;
                    last = m.index + full.length;
                    if (full.length === 0) rx.lastIndex++;
                }
                out += str.slice(last);
                return new LuaMultiRet([out, count]);
            });

            const tblLib = new LuaTable();
            tblLib.set('insert', (tbl, posOrVal, maybeVal) => {
                if (!(tbl instanceof LuaTable)) return;
                const len = tbl.length();
                if (maybeVal === undefined) {
                    tbl.set(len + 1, posOrVal);
                } else {
                    const p = Math.max(1, Math.min(len + 1, Math.trunc(Number(posOrVal) || (len + 1))));
                    for (let i = len; i >= p; i--) tbl.set(i + 1, tbl.get(i));
                    tbl.set(p, maybeVal);
                }
            });
            tblLib.set('remove', (tbl, posArg) => {
                if (!(tbl instanceof LuaTable)) return null;
                const len = tbl.length();
                if (len === 0) return null;
                const p = posArg === null || posArg === undefined ? len : Math.trunc(Number(posArg) || len);
                const removed = tbl.get(p);
                for (let i = p; i < len; i++) tbl.set(i, tbl.get(i + 1));
                tbl.set(len, null);
                return removed;
            });
            tblLib.set('concat', (tbl, sep = '', i = 1, j) => {
                if (!(tbl instanceof LuaTable)) return '';
                const s = sep === null || sep === undefined ? '' : luaToStr(sep);
                const start = Math.trunc(Number(i) || 1);
                const end = j === null || j === undefined ? tbl.length() : Math.trunc(Number(j));
                const arr = [];
                for (let k = start; k <= end; k++) arr.push(luaToStr(tbl.get(k)));
                return arr.join(s);
            });
            tblLib.set('sort', async (tbl, comp) => {
                if (!(tbl instanceof LuaTable)) return;
                const len = tbl.length();
                const arr = [];
                for (let i = 1; i <= len; i++) arr.push(tbl.get(i));
                if (typeof comp === 'function') {
                    for (let i = 1; i < arr.length; i++) {
                        const cur = arr[i];
                        let j = i - 1;
                        while (j >= 0 && luaIsTruthy(luaFirstVal(await comp(cur, arr[j])))) {
                            arr[j + 1] = arr[j];
                            j--;
                        }
                        arr[j + 1] = cur;
                    }
                } else {
                    arr.sort((a, b) => (typeof a === 'number' && typeof b === 'number' ? a - b : luaToStr(a).localeCompare(luaToStr(b))));
                }
                for (let i = 1; i <= len; i++) tbl.set(i, arr[i - 1]);
            });
            tblLib.set('unpack', (tbl, i = 1, j) => {
                if (!(tbl instanceof LuaTable)) return new LuaMultiRet([]);
                const start = Math.trunc(Number(i) || 1);
                const end = j === null || j === undefined ? tbl.length() : Math.trunc(Number(j));
                const vals = [];
                for (let k = start; k <= end; k++) vals.push(tbl.get(k));
                return new LuaMultiRet(vals);
            });
            tblLib.set('shuffle', (tbl) => {
                if (!(tbl instanceof LuaTable)) return tbl;
                const len = tbl.length();
                for (let i = len; i >= 2; i--) {
                    const j = Math.floor(Math.random() * i) + 1;
                    const tmp = tbl.get(i);
                    tbl.set(i, tbl.get(j));
                    tbl.set(j, tmp);
                }
                return tbl;
            });
            tblLib.set('copy', (tbl) => {
                if (!(tbl instanceof LuaTable)) return tbl;
                const c = new LuaTable();
                for (const [k, v] of tbl.map.entries()) c.set(k, v);
                return c;
            });
            tblLib.set('contains', (tbl, val) => {
                if (!(tbl instanceof LuaTable)) return false;
                for (const v of tbl.map.values()) {
                    if (v === val) return true;
                }
                return false;
            });

            const mathLib = new LuaTable();
            mathLib.set('floor', (n) => Math.floor(Number(n) || 0));
            mathLib.set('ceil', (n) => Math.ceil(Number(n) || 0));
            mathLib.set('abs', (n) => Math.abs(Number(n) || 0));
            mathLib.set('sqrt', (n) => Math.sqrt(Number(n) || 0));
            mathLib.set('pow', (a, b) => Math.pow(Number(a) || 0, Number(b) || 0));
            mathLib.set('max', (...xs) => Math.max(...xs.map(Number)));
            mathLib.set('min', (...xs) => Math.min(...xs.map(Number)));
            mathLib.set('random', (m, n) => {
                if (m === null || m === undefined) return Math.random();
                if (n === null || n === undefined) return Math.floor(Math.random() * Math.trunc(Number(m))) + 1;
                const a = Math.trunc(Number(m));
                const b = Math.trunc(Number(n));
                return Math.floor(Math.random() * (b - a + 1)) + a;
            });
            mathLib.set('pi', Math.PI);
            mathLib.set('huge', Infinity);

            const pairsFn = (tbl) => {
                const entries = tbl instanceof LuaTable ? Array.from(tbl.map.entries()) : [];
                let idx = 0;
                const iter = () => {
                    if (idx >= entries.length) return null;
                    const [k, v] = entries[idx++];
                    return new LuaMultiRet([k, v]);
                };
                return new LuaMultiRet([iter, tbl, null]);
            };
            const ipairsFn = (tbl) => {
                const iter = (_t, cur) => {
                    const nxt = (Number(cur) || 0) + 1;
                    if (!(tbl instanceof LuaTable)) return null;
                    const v = tbl.get(nxt);
                    if (v === null || v === undefined) return null;
                    return new LuaMultiRet([nxt, v]);
                };
                return new LuaMultiRet([iter, tbl, 0]);
            };

            const luaValToJsForJson = (val, depth = 0) => {
                if (val === null || val === undefined || depth > 12) return null;
                if (val instanceof LuaTable) {
                    const arrLen = val.length();
                    if (arrLen > 0 && arrLen === val.map.size) {
                        const arr = [];
                        for (let i = 1; i <= arrLen; i++) arr.push(luaValToJsForJson(val.get(i), depth + 1));
                        return arr;
                    }
                    const obj = {};
                    for (const [k, v] of val.map.entries()) {
                        obj[String(k)] = luaValToJsForJson(v, depth + 1);
                    }
                    return obj;
                }
                return val;
            };
            const jsonLib = new LuaTable();
            jsonLib.set('encode', (v) => JSON.stringify(luaValToJsForJson(v)));
            jsonLib.set('decode', (s) => {
                try {
                    return toLuaValue(JSON.parse(String(s ?? '')));
                } catch (_) {
                    return null;
                }
            });

            const utf8Lib = new LuaTable();
            utf8Lib.set('len', (s) => Array.from(luaToStr(s)).length);
            utf8Lib.set('sub', (s, i, j) => {
                const chars = Array.from(luaToStr(s));
                const start = Math.max(1, Number(i) || 1);
                const end = j === undefined || j === null ? chars.length : (Number(j) < 0 ? chars.length + Number(j) + 1 : Number(j));
                return chars.slice(start - 1, Math.max(0, end)).join('');
            });
            utf8Lib.set('codes', (s) => {
                const chars = Array.from(luaToStr(s));
                let idx = 0;
                const iter = () => {
                    if (idx >= chars.length) return null;
                    const ch = chars[idx];
                    const bytePos = idx + 1;
                    idx += 1;
                    return new LuaMultiRet([bytePos, ch.codePointAt(0) || 0]);
                };
                return new LuaMultiRet([iter, null, null]);
            });
            const osLib = new LuaTable();
            osLib.set('time', () => Math.floor(Date.now() / 1000));
            osLib.set('clock', () => Number((Date.now() / 1000).toFixed(3)));
            osLib.set('date', (fmt) => {
                const d = new Date();
                if (!fmt || fmt === '*t') {
                    return toLuaValue({ year: d.getFullYear(), month: d.getMonth() + 1, day: d.getDate(), hour: d.getHours(), min: d.getMinutes(), sec: d.getSeconds() });
                }
                return d.toISOString();
            });

            rootEnv.vars.string = strLib;
            rootEnv.vars.table = tblLib;
            rootEnv.vars.math = mathLib;
            rootEnv.vars.json = jsonLib;
            rootEnv.vars.utf8 = utf8Lib;
            rootEnv.vars.os = osLib;
            rootEnv.vars.require = (modName) => {
                const name = String(modName || '').trim().toLowerCase();
                if (name === 'json' || name === 'dkjson' || name === 'cjson' || name === 'rxi.json') return jsonLib;
                if (name === 'math') return mathLib;
                if (name === 'string') return strLib;
                if (name === 'table') return tblLib;
                if (name === 'utf8') return utf8Lib;
                if (name === 'os') return osLib;
                return new LuaTable();
            };
            rootEnv.vars.tostring = (v) => luaToStr(v);
            rootEnv.vars.tonumber = (v, base) => {
                if (typeof v === 'number') return v;
                const s = String(v ?? '').trim();
                if (!s) return null;
                const n = base ? parseInt(s, Number(base)) : Number(s);
                return Number.isFinite(n) ? n : null;
            };
            rootEnv.vars.type = (v) => {
                if (v === null || v === undefined) return 'nil';
                if (typeof v === 'boolean') return 'boolean';
                if (typeof v === 'number') return 'number';
                if (typeof v === 'string') return 'string';
                if (typeof v === 'function') return 'function';
                if (v instanceof LuaTable) return 'table';
                return 'userdata';
            };
            rootEnv.vars.pairs = pairsFn;
            rootEnv.vars.ipairs = ipairsFn;
            rootEnv.vars.next = (tbl, key) => {
                if (!(tbl instanceof LuaTable)) return null;
                const entries = Array.from(tbl.map.entries());
                if (key === null || key === undefined) {
                    return entries.length ? new LuaMultiRet(entries[0]) : null;
                }
                const i = entries.findIndex(([k]) => k === key);
                if (i >= 0 && i + 1 < entries.length) return new LuaMultiRet(entries[i + 1]);
                return null;
            };
            rootEnv.vars.unpack = tblLib.get('unpack');
            rootEnv.vars.select = (idx, ...args) => {
                if (idx === '#') return args.length;
                const n = Math.trunc(Number(idx) || 1);
                if (n < 1) return null;
                return new LuaMultiRet(args.slice(n - 1));
            };
            rootEnv.vars.pcall = async (fn, ...args) => {
                try {
                    const res = await fn(...args);
                    if (res instanceof LuaMultiRet) return new LuaMultiRet([true, ...res.vals]);
                    return new LuaMultiRet([true, res === undefined ? null : res]);
                } catch (err) {
                    if (err instanceof LuaPromptPause) throw err;
                    return new LuaMultiRet([false, err && err.message ? err.message : String(err)]);
                }
            };
            rootEnv.vars.error = (msg) => { throw new Error(luaToStr(msg)); };
            rootEnv.vars.assert = (cond, msg) => {
                if (!luaIsTruthy(cond)) throw new Error(msg ? luaToStr(msg) : 'assertion failed');
                return cond;
            };
            rootEnv.vars.async = (fn) => async (...args) => fn(...args);
            rootEnv.vars.print = () => {};
            rootEnv.vars.log = () => {};

            for (const [k, fn] of Object.entries(hostApi || {})) {
                rootEnv.vars[k] = fn;
            }

            async function evalExprRaw(node, scope) {
                if (++steps > MAX_STEPS) throw new Error('Lua step budget exceeded');
                switch (node.type) {
                    case 'lit': return node.val;
                    case 'var': return resolveVar(scope, node.name);
                    case 'vararg': return new LuaMultiRet(scope.varargList || []);
                    case 'paren': return luaFirstVal(await evalExprRaw(node.expr, scope));
                    case 'table': {
                        const tbl = new LuaTable();
                        let arrIdx = 1;
                        for (let i = 0; i < node.fields.length; i++) {
                            const f = node.fields[i];
                            if (f.key === null) {
                                const v = await evalExprRaw(f.val, scope);
                                if (v instanceof LuaMultiRet && i === node.fields.length - 1) {
                                    for (const item of v.vals) tbl.set(arrIdx++, item);
                                } else {
                                    tbl.set(arrIdx++, luaFirstVal(v));
                                }
                            } else {
                                const k = luaFirstVal(await evalExprRaw(f.key, scope));
                                const v = luaFirstVal(await evalExprRaw(f.val, scope));
                                tbl.set(k, v);
                            }
                        }
                        return tbl;
                    }
                    case 'funcExpr': {
                        return async (...callArgs) => {
                            const fnScope = makeScope(scope, node.vararg, callArgs.slice(node.params.length));
                            for (let i = 0; i < node.params.length; i++) {
                                fnScope.vars[node.params[i]] = callArgs[i] === undefined ? null : callArgs[i];
                            }
                            try {
                                await execStmts(node.body, fnScope);
                                return null;
                            } catch (sig) {
                                if (sig instanceof LuaReturnSignal) {
                                    if (sig.vals.length === 0) return null;
                                    if (sig.vals.length === 1) return sig.vals[0];
                                    return new LuaMultiRet(sig.vals);
                                }
                                throw sig;
                            }
                        };
                    }
                    case 'index': {
                        const obj = luaFirstVal(await evalExprRaw(node.obj, scope));
                        const key = luaFirstVal(await evalExprRaw(node.key, scope));
                        if (obj instanceof LuaTable) return obj.get(key);
                        if (typeof obj === 'string') return strLib.get(key);
                        if (obj && typeof obj === 'object') return obj[key] ?? null;
                        return null;
                    }
                    case 'call': {
                        const fn = luaFirstVal(await evalExprRaw(node.fn, scope));
                        if (typeof fn !== 'function') {
                            const fnLabel = node.fn && node.fn.type === 'var' ? node.fn.name : (node.fn && node.fn.key && node.fn.key.val ? String(node.fn.key.val) : (node.fn && node.fn.type));
                            const typeDesc = fn === null || fn === undefined ? 'nil' : (fn instanceof LuaTable ? 'table' : typeof fn);
                            throw new Error(`Attempt to call '${fnLabel}' (${typeDesc})`);
                        }
                        const rawArgs = [];
                        for (const a of node.args) rawArgs.push(await evalExprRaw(a, scope));
                        const args = luaExpandVals(rawArgs);
                        return await fn(...args);
                    }
                    case 'methodCall': {
                        const obj = luaFirstVal(await evalExprRaw(node.obj, scope));
                        if (node.method === 'await') {
                            return await obj;
                        }
                        let methodFn = null;
                        if (typeof obj === 'string') methodFn = strLib.get(node.method);
                        else if (obj instanceof LuaTable) methodFn = obj.get(node.method);
                        else if (obj && typeof obj === 'object') methodFn = obj[node.method];
                        if (typeof methodFn !== 'function') {
                            throw new Error(`Attempt to call method '${node.method}' (nil)`);
                        }
                        const rawArgs = [];
                        for (const a of node.args) rawArgs.push(await evalExprRaw(a, scope));
                        const args = luaExpandVals(rawArgs);
                        return await methodFn(obj, ...args);
                    }
                    case 'unary': {
                        const v = luaFirstVal(await evalExprRaw(node.arg, scope));
                        if (node.op === 'not') return !luaIsTruthy(v);
                        if (node.op === '#') {
                            if (typeof v === 'string') return v.length;
                            if (v instanceof LuaTable) return v.length();
                            return 0;
                        }
                        if (node.op === '-') return -luaToNum(v);
                        if (node.op === '~') return ~Math.trunc(luaToNum(v));
                        return null;
                    }
                    case 'binary': {
                        if (node.op === 'and') {
                            const l = luaFirstVal(await evalExprRaw(node.left, scope));
                            return luaIsTruthy(l) ? luaFirstVal(await evalExprRaw(node.right, scope)) : l;
                        }
                        if (node.op === 'or') {
                            const l = luaFirstVal(await evalExprRaw(node.left, scope));
                            return luaIsTruthy(l) ? l : luaFirstVal(await evalExprRaw(node.right, scope));
                        }
                        const l = luaFirstVal(await evalExprRaw(node.left, scope));
                        const r = luaFirstVal(await evalExprRaw(node.right, scope));
                        switch (node.op) {
                            case '..': return luaToStr(l) + luaToStr(r);
                            case '==': return l === r;
                            case '~=': return l !== r;
                            case '<': return (typeof l === 'string' && typeof r === 'string') ? (l < r) : (luaToNum(l) < luaToNum(r));
                            case '>': return (typeof l === 'string' && typeof r === 'string') ? (l > r) : (luaToNum(l) > luaToNum(r));
                            case '<=': return (typeof l === 'string' && typeof r === 'string') ? (l <= r) : (luaToNum(l) <= luaToNum(r));
                            case '>=': return (typeof l === 'string' && typeof r === 'string') ? (l >= r) : (luaToNum(l) >= luaToNum(r));
                            case '+': return luaToNum(l) + luaToNum(r);
                            case '-': return luaToNum(l) - luaToNum(r);
                            case '*': return luaToNum(l) * luaToNum(r);
                            case '/': return luaToNum(l) / luaToNum(r);
                            case '//': return Math.floor(luaToNum(l) / luaToNum(r));
                            case '%': {
                                const a = luaToNum(l), b = luaToNum(r);
                                return a - Math.floor(a / b) * b;
                            }
                            case '^': return Math.pow(luaToNum(l), luaToNum(r));
                            case '&': return Math.trunc(luaToNum(l)) & Math.trunc(luaToNum(r));
                            case '|': return Math.trunc(luaToNum(l)) | Math.trunc(luaToNum(r));
                            case '~': return Math.trunc(luaToNum(l)) ^ Math.trunc(luaToNum(r));
                            case '<<': return Math.trunc(luaToNum(l)) << Math.trunc(luaToNum(r));
                            case '>>': return Math.trunc(luaToNum(l)) >> Math.trunc(luaToNum(r));
                            default: return null;
                        }
                    }
                    default:
                        return null;
                }
            }

            async function evalList(exprs, scope) {
                const raw = [];
                for (const e of exprs) raw.push(await evalExprRaw(e, scope));
                return luaExpandVals(raw);
            }

            async function execStmts(stmts, scope) {
                for (const st of stmts) {
                    if (++steps > MAX_STEPS) throw new Error('Lua step budget exceeded');
                    switch (st.type) {
                        case 'do':
                            await execStmts(st.body, makeScope(scope));
                            break;
                        case 'local': {
                            if (st.isFuncDecl) {
                                scope.vars[st.names[0]] = null;
                                scope.vars[st.names[0]] = luaFirstVal(await evalExprRaw(st.values[0], scope));
                            } else {
                                const vals = st.values.length ? await evalList(st.values, scope) : [];
                                for (let i = 0; i < st.names.length; i++) {
                                    scope.vars[st.names[i]] = vals[i] === undefined ? null : vals[i];
                                }
                            }
                            break;
                        }
                        case 'assign': {
                            const vals = await evalList(st.values, scope);
                            const pairsToSet = [];
                            for (let i = 0; i < st.targets.length; i++) {
                                const tgt = st.targets[i];
                                const val = vals[i] === undefined ? null : vals[i];
                                if (tgt.type === 'var') {
                                    pairsToSet.push({ kind: 'var', name: tgt.name, val });
                                } else if (tgt.type === 'index') {
                                    const obj = luaFirstVal(await evalExprRaw(tgt.obj, scope));
                                    const key = luaFirstVal(await evalExprRaw(tgt.key, scope));
                                    pairsToSet.push({ kind: 'index', obj, key, val });
                                }
                            }
                            for (const pSet of pairsToSet) {
                                if (pSet.kind === 'var') assignVar(scope, pSet.name, pSet.val);
                                else if (pSet.obj instanceof LuaTable) pSet.obj.set(pSet.key, pSet.val);
                            }
                            break;
                        }
                        case 'exprStmt':
                            await evalExprRaw(st.expr, scope);
                            break;
                        case 'if': {
                            let ran = false;
                            for (const br of st.branches) {
                                if (luaIsTruthy(luaFirstVal(await evalExprRaw(br.cond, scope)))) {
                                    await execStmts(br.body, makeScope(scope));
                                    ran = true;
                                    break;
                                }
                            }
                            if (!ran && st.elseBody) await execStmts(st.elseBody, makeScope(scope));
                            break;
                        }
                        case 'while': {
                            while (luaIsTruthy(luaFirstVal(await evalExprRaw(st.cond, scope)))) {
                                try {
                                    await execStmts(st.body, makeScope(scope));
                                } catch (sig) {
                                    if (sig instanceof LuaBreakSignal) break;
                                    throw sig;
                                }
                            }
                            break;
                        }
                        case 'repeat': {
                            while (true) {
                                const rScope = makeScope(scope);
                                try {
                                    await execStmts(st.body, rScope);
                                } catch (sig) {
                                    if (sig instanceof LuaBreakSignal) break;
                                    throw sig;
                                }
                                if (luaIsTruthy(luaFirstVal(await evalExprRaw(st.cond, rScope)))) break;
                            }
                            break;
                        }
                        case 'forNum': {
                            const start = luaToNum(luaFirstVal(await evalExprRaw(st.start, scope)));
                            const limit = luaToNum(luaFirstVal(await evalExprRaw(st.limit, scope)));
                            const step = luaToNum(luaFirstVal(await evalExprRaw(st.step, scope)));
                            if (step === 0 || !Number.isFinite(step)) throw new Error('for step is zero');
                            for (let v = start; step >= 0 ? v <= limit : v >= limit; v += step) {
                                const loopScope = makeScope(scope);
                                loopScope.vars[st.varName] = v;
                                try {
                                    await execStmts(st.body, loopScope);
                                } catch (sig) {
                                    if (sig instanceof LuaBreakSignal) break;
                                    throw sig;
                                }
                            }
                            break;
                        }
                        case 'forIn': {
                            const initVals = await evalList(st.iters, scope);
                            const iterFn = initVals[0];
                            const stateVal = initVals[1] === undefined ? null : initVals[1];
                            let varVal = initVals[2] === undefined ? null : initVals[2];
                            if (typeof iterFn !== 'function') break;
                            while (true) {
                                const rawNext = await iterFn(stateVal, varVal);
                                const nextVals = rawNext instanceof LuaMultiRet ? rawNext.vals : [rawNext === undefined ? null : rawNext];
                                if (nextVals[0] === null || nextVals[0] === undefined) break;
                                varVal = nextVals[0];
                                const loopScope = makeScope(scope);
                                for (let i = 0; i < st.names.length; i++) {
                                    loopScope.vars[st.names[i]] = nextVals[i] === undefined ? null : nextVals[i];
                                }
                                try {
                                    await execStmts(st.body, loopScope);
                                } catch (sig) {
                                    if (sig instanceof LuaBreakSignal) break;
                                    throw sig;
                                }
                            }
                            break;
                        }
                        case 'return': {
                            const vals = st.values.length ? await evalList(st.values, scope) : [];
                            throw new LuaReturnSignal(vals);
                        }
                        case 'break':
                            throw new LuaBreakSignal();
                    }
                }
            }

            const combined = Array.isArray(luaCodes) ? luaCodes.join('\n') : String(luaCodes || '');
            if (!combined.trim()) return { ran: false, pause: null };

            const ast = parseLua(combined);
            try {
                await execStmts(ast, rootEnv);
                const targetFn = rootEnv.vars[triggerName];
                if (typeof targetFn !== 'function') {
                    return { ran: false, pause: null };
                }
                await targetFn('risumote_trigger');
                return { ran: true, pause: null };
            } catch (sig) {
                if (sig instanceof LuaPromptPause) {
                    return { ran: true, pause: sig.info };
                }
                if (sig instanceof LuaReturnSignal) {
                    return { ran: true, pause: null };
                }
                throw sig;
            }
        }

        async function readSafeElementText(el) {
            if (!el) return '';
            for (const fn of ['getTextContent', 'getInnerText']) {
                if (typeof el[fn] === 'function') {
                    try {
                        const v = await el[fn]();
                        if (typeof v === 'string') return v;
                    } catch (_) {}
                }
            }
            if (typeof el.getInnerHTML === 'function') {
                try {
                    const html = await el.getInnerHTML();
                    if (typeof html === 'string') {
                        return html
                            .replace(/<br\s*\/?>/gi, '\n')
                            .replace(/<[^>]+>/g, '')
                            .replace(/&nbsp;/gi, ' ')
                            .replace(/&amp;/gi, '&')
                            .replace(/&lt;/gi, '<')
                            .replace(/&gt;/gi, '>')
                            .replace(/&quot;/gi, '"')
                            .replace(/&#39;/gi, "'");
                    }
                } catch (_) {}
            }
            return '';
        }

        async function findSafePcAlertModal() {
            if (!rootDoc || typeof rootDoc.querySelector !== 'function') return null;
            try {
                const card = await rootDoc.querySelector('.bg-darkbg.break-any.rounded-md');
                if (!card) return null;

                const h2 = await card.querySelector('h2');
                const heading = h2 ? (await readSafeElementText(h2)).trim() : '';
                if (heading !== '' && heading !== 'Error') return null;

                if (typeof card.querySelector === 'function') {
                    const interactive = await card.querySelector('input, iframe, select');
                    if (interactive) return null;
                }

                const mainSpan = (await card.querySelector('span.whitespace-pre-wrap')) || (await card.querySelector('.chattext.prose'));
                const msg = mainSpan ? (await readSafeElementText(mainSpan)).trim() : '';
                const subSpan = await card.querySelector('span.text-sm');
                const submsg = subSpan ? (await readSafeElementText(subSpan)).trim() : '';
                const combinedMsg = submsg ? `${msg}\n\n${submsg}` : msg;
                if (!combinedMsg.trim()) return null;

                let okBtn = null;
                if (typeof card.querySelectorAll === 'function') {
                    const btns = await unwrapArray(await card.querySelectorAll('button'));
                    for (const btn of btns) {
                        const txt = (await readSafeElementText(btn)).trim().toUpperCase();
                        if (txt === 'OK') {
                            okBtn = btn;
                            break;
                        }
                    }
                }
                if (!okBtn) return null;

                return {
                    heading,
                    message: combinedMsg,
                    okBtn,
                    sig: `${heading}|${combinedMsg}`,
                };
            } catch (_) {
                return null;
            }
        }

        async function pollPcNativeAlert() {
            const modal = await findSafePcAlertModal();
            if (!modal) {
                lastPcAlertSig = '';
                return null;
            }
            if (modal.sig === lastPcAlertSig) return null;
            lastPcAlertSig = modal.sig;
            return {
                id: makeUuid(),
                at: Date.now(),
                kind: modal.heading === 'Error' ? 'alert_error' : 'notice',
                title: modal.heading === 'Error' ? 'Error' : '',
                message: modal.message,
                source: 'pc_alert',
            };
        }

        async function runBotTrigger(cIdx, chIdx, triggerName, promptAnswers = [], opts = {}) {
            const charObj = await risuai.getCharacterFromIndex(cIdx);
            const chatObj = await risuai.getChatFromIndex(cIdx, chIdx);
            if (!charObj || !chatObj) {
                return { kind: 'error', message: '캐릭터 또는 채팅방을 찾을 수 없습니다.' };
            }
            if (!chatObj.scriptstate || typeof chatObj.scriptstate !== 'object') {
                chatObj.scriptstate = {};
            }

            let db = null;
            let enabledModules = [];
            try {
                db = await risuai.getDatabase(['modules', 'enabledModules', 'personas', 'selectedPersona', 'globalChatVariables']);
                if (db && Array.isArray(db.modules)) {
                    const enSet = new Set([
                        ...(Array.isArray(db.enabledModules) ? db.enabledModules.map(String) : []),
                        ...(Array.isArray(chatObj.modules) ? chatObj.modules.map(String) : []),
                    ]);
                    enabledModules = db.modules.filter((m) => m && enSet.has(String(m.id)));
                }
            } catch (_) {}

            let pcCharIdx = -1;
            try { pcCharIdx = await risuai.getCurrentCharacterIndex(); } catch (_) {}

            // Layer 1: Try native RisuAI API or live DOM click if available on active PC chat
            if (!opts.skipNativeLayer1 && typeof risuai.runTrigger === 'function' && cIdx === pcCharIdx) {
                try {
                    await risuai.runTrigger(triggerName);
                    lastSnapSig = '';
                    return { kind: 'ok' };
                } catch (_) {}
            }

            // Collect non-Lua manual triggers and isolated Lua trigger code groups
            const luaGroups = [];
            const allTriggers = [];
            const extractLuaCodes = (trList) => {
                const codes = [];
                for (const tr of trList || []) {
                    if (!tr || !Array.isArray(tr.effect)) continue;
                    for (const ef of tr.effect) {
                        if (ef && ef.type === 'triggerlua' && ef.code) {
                            codes.push(String(ef.code));
                        }
                    }
                }
                return codes;
            };
            if (Array.isArray(charObj.triggerscript)) {
                allTriggers.push(...charObj.triggerscript);
                const charLua = extractLuaCodes(charObj.triggerscript);
                if (charLua.length) luaGroups.push({ source: charObj.name || 'character', codes: charLua });
            }
            for (const m of enabledModules) {
                if (m && Array.isArray(m.trigger)) {
                    allTriggers.push(...m.trigger);
                    const modLua = extractLuaCodes(m.trigger);
                    if (modLua.length) luaGroups.push({ source: m.name || m.id || 'module', codes: modLua });
                }
            }

            // Layer 2: Non-Lua manual trigger matching comment/name
            for (const tr of allTriggers) {
                if (!tr || tr.type !== 'manual') continue;
                if (tr.comment === triggerName || tr.id === triggerName) {
                    let applied = false;
                    for (const ef of tr.effect || []) {
                        if (!ef) continue;
                        if ((ef.type === 'setvar' || ef.type === 'v2SetVar') && ef.var) {
                            const key = String(ef.var).startsWith('$') ? String(ef.var).slice(1) : String(ef.var);
                            if (ef.operator === '+=') {
                                chatObj.scriptstate['$' + key] = String((Number(chatObj.scriptstate['$' + key]) || 0) + (Number(ef.value) || 0));
                            } else if (ef.operator === '-=') {
                                chatObj.scriptstate['$' + key] = String((Number(chatObj.scriptstate['$' + key]) || 0) - (Number(ef.value) || 0));
                            } else {
                                chatObj.scriptstate['$' + key] = String(ef.value ?? '');
                            }
                            applied = true;
                        }
                    }
                    if (applied) {
                        await writeChatVerified(cIdx, chIdx, chatObj, charObj);
                        return { kind: 'ok' };
                    }
                }
            }

            // Layer 3: Execute Lua trigger script groups independently
            if (!luaGroups.length) {
                if (cIdx === pcCharIdx && rootDoc) {
                    try {
                        const el = await rootDoc.querySelector(`[risu-trigger="${String(triggerName).replace(/"/g, '\\"')}"]`);
                        if (el && typeof el.click === 'function') {
                            await el.click();
                            lastSnapSig = '';
                            return { kind: 'ok' };
                        }
                    } catch (_) {}
                }
                return { kind: 'error', message: `트리거 '${triggerName}' 를 실행할 스크립트를 찾지 못했습니다.` };
            }

            let dirty = false;
            const notices = [];
            let promptCursor = 0;
            const answers = Array.isArray(promptAnswers) ? promptAnswers : [];
            const globalVars = {
                ...(db && db.globalChatVariables ? db.globalChatVariables : {}),
                ...(chatObj.useLocallySetGlobalVariables && chatObj.GLGlobalVariables ? chatObj.GLGlobalVariables : {}),
            };
            let personaName = 'User';
            if (db && Array.isArray(db.personas)) {
                const per = db.personas[db.selectedPersona || 0];
                if (per && per.name) personaName = per.name;
            }

            const luaValueToJs = (val, depth = 0) => {
                if (val === null || val === undefined || depth > 12) return null;
                if (val instanceof LuaTable) {
                    const arrLen = val.length();
                    if (arrLen > 0 && arrLen === val.map.size) {
                        const arr = [];
                        for (let i = 1; i <= arrLen; i++) arr.push(luaValueToJs(val.get(i), depth + 1));
                        return arr;
                    }
                    const obj = {};
                    for (const [k, v] of val.map.entries()) {
                        obj[String(k)] = luaValueToJs(v, depth + 1);
                    }
                    return obj;
                }
                return val;
            };

            const hostApi = {
                getChatVar: (_tid, k) => {
                    const clean = String(k || '').replace(/^\$/, '');
                    const key = '$' + clean;
                    if (!Object.prototype.hasOwnProperty.call(chatObj.scriptstate, key)) return null;
                    const v = chatObj.scriptstate[key];
                    return typeof v === 'object' && v !== null ? toLuaValue(v) : v;
                },
                getState: (_tid, k) => {
                    const clean = String(k || '').replace(/^\$/, '');
                    const key = '$' + clean;
                    if (!Object.prototype.hasOwnProperty.call(chatObj.scriptstate, key)) return null;
                    const v = chatObj.scriptstate[key];
                    if (typeof v === 'object' && v !== null) return toLuaValue(v);
                    if (typeof v === 'string' && ((v.startsWith('{') && v.endsWith('}')) || (v.startsWith('[') && v.endsWith(']')))) {
                        try { return toLuaValue(JSON.parse(v)); } catch (_) {}
                    }
                    return v;
                },
                setChatVar: (_tid, k, v) => {
                    const clean = String(k || '').replace(/^\$/, '');
                    if (v === null || v === undefined) chatObj.scriptstate['$' + clean] = '';
                    else if (v instanceof LuaTable) chatObj.scriptstate['$' + clean] = JSON.stringify(luaValueToJs(v));
                    else chatObj.scriptstate['$' + clean] = String(v);
                    dirty = true;
                },
                setState: (_tid, k, v) => {
                    const clean = String(k || '').replace(/^\$/, '');
                    const key = '$' + clean;
                    if (v === null || v === undefined) delete chatObj.scriptstate[key];
                    else chatObj.scriptstate[key] = luaValueToJs(v);
                    dirty = true;
                },
                getGlobalVar: (_tid, k) => {
                    const key = String(k || '');
                    if (Object.prototype.hasOwnProperty.call(globalVars, key)) return globalVars[key];
                    if (Object.prototype.hasOwnProperty.call(globalVars, 'toggle_' + key)) return globalVars['toggle_' + key];
                    return null;
                },
                listenEdit: () => {},
                getName: () => charObj.name || 'Character',
                getPersonaName: () => personaName,
                getFullChat: () => {
                    const list = Array.isArray(chatObj.message) ? chatObj.message : [];
                    return toLuaValue(list.map((m) => ({ role: m.role || 'char', data: String(m.data || '') })));
                },
                getChat: (_tid, idx) => {
                    const list = Array.isArray(chatObj.message) ? chatObj.message : [];
                    const m = list[Number(idx)];
                    return m ? toLuaValue({ role: m.role || 'char', data: String(m.data || '') }) : null;
                },
                getChatLength: () => (Array.isArray(chatObj.message) ? chatObj.message.length : 0),
                setChat: (_tid, idx, data) => {
                    if (!Array.isArray(chatObj.message)) chatObj.message = [];
                    const i = Number(idx);
                    if (i >= 0 && chatObj.message[i]) {
                        chatObj.message[i].data = String(data ?? '');
                        dirty = true;
                    }
                },
                addChat: (_tid, role, data) => {
                    if (!Array.isArray(chatObj.message)) chatObj.message = [];
                    chatObj.message.push({ role: role === 'user' ? 'user' : 'char', data: String(data ?? ''), time: Date.now() });
                    dirty = true;
                },
                removeChat: (_tid, idx) => {
                    if (!Array.isArray(chatObj.message)) return;
                    const i = Number(idx);
                    if (i >= 0 && i < chatObj.message.length) {
                        chatObj.message.splice(i, 1);
                        dirty = true;
                    }
                },
                getAuthorsNote: () => String(chatObj.note || ''),
                setAuthorsNote: (_tid, note) => { chatObj.note = String(note ?? ''); dirty = true; },
                getLoreBooks: () => toLuaValue([]),
                upsertLocalLoreBook: () => {},
                reloadDisplay: () => { dirty = true; },
                reloadChat: () => { dirty = true; },
                stopChat: () => {},
                alertNormal: (_tid, msg) => { notices.push({ kind: 'notice', message: String(msg ?? '') }); },
                alertError: (_tid, msg) => { notices.push({ kind: 'error', message: String(msg ?? '') }); },
                alertConfirm: (_tid, msg) => {
                    if (promptCursor < answers.length) return answers[promptCursor++] === '0';
                    throw new LuaPromptPause({
                        kind: 'prompt_select',
                        message: String(msg ?? '계속할까요?'),
                        options: ['확인', '취소'],
                        trigger: triggerName,
                        charIndex: cIdx,
                        chatIndex: chIdx,
                        answersSoFar: answers.slice(),
                    });
                },
                alertInput: (_tid, msg) => {
                    if (promptCursor < answers.length) return String(answers[promptCursor++] ?? '');
                    throw new LuaPromptPause({
                        kind: 'prompt_input',
                        message: String(msg ?? '값을 입력하세요'),
                        options: [],
                        trigger: triggerName,
                        charIndex: cIdx,
                        chatIndex: chIdx,
                        answersSoFar: answers.slice(),
                    });
                },
                alertSelect: (_tid, options, msg) => {
                    if (promptCursor < answers.length) return String(answers[promptCursor++] ?? '0');
                    throw new LuaPromptPause({
                        kind: 'prompt_select',
                        message: String(msg ?? '항목을 선택하세요'),
                        options: luaTableToArray(options),
                        trigger: triggerName,
                        charIndex: cIdx,
                        chatIndex: chIdx,
                        answersSoFar: answers.slice(),
                    });
                },
            };

            let ran = false;
            let lastLuaErr = null;
            for (const grp of luaGroups) {
                try {
                    const res = await executeRisuLuaTrigger(grp.codes, triggerName, hostApi);
                    if (res.pause) {
                        return res.pause;
                    }
                    if (res.ran) {
                        ran = true;
                        if (!opts.runAllGroups) break;
                    }
                } catch (err) {
                    lastLuaErr = err;
                }
            }
            if (!ran) {
                if (opts.quietMissing) {
                    return { kind: 'ok' };
                }
                if (lastLuaErr) {
                    return { kind: 'error', message: `트리거 오류: ${lastLuaErr && lastLuaErr.message ? lastLuaErr.message : String(lastLuaErr)}` };
                }
                return { kind: 'error', message: `트리거 함수 '${triggerName}' 를 찾지 못했습니다.` };
            }
            if (dirty) {
                await writeChatVerified(cIdx, chIdx, chatObj, charObj);
            }
            if (notices.length) {
                const lastNotice = notices[notices.length - 1];
                return {
                    kind: notices.some((n) => n.kind === 'error') ? 'alert_error' : 'notice',
                    message: lastNotice.message,
                    notices: notices.map((n) => ({ message: n.message, isError: n.kind === 'error' })),
                };
            }
            return { kind: 'ok' };
        }
    
        function applyTargetSelection(nextChar, nextChat) {
            if (!Number.isInteger(nextChar) || nextChar < 0) return false;
            viewCharIndex = nextChar;
            viewChatIndex = Number.isInteger(nextChat) && nextChat >= 0 ? nextChat : 0;
            lastSnapSig = '';
            lastCatalogSig = '';
            pendingForcePoll = true;
            setTimeout(() => pollOnce(true), 40);
            void (async () => {
                try {
                    const pcCharIdx = await risuai.getCurrentCharacterIndex();
                    if (viewCharIndex === pcCharIdx) {
                        const charObj = await risuai.getCharacterFromIndex(viewCharIndex);
                        if (charObj && Array.isArray(charObj.chats) && viewChatIndex < charObj.chats.length && charObj.chatPage !== viewChatIndex) {
                            charObj.chatPage = viewChatIndex;
                            await risuai.setCharacterToIndex(viewCharIndex, charObj);
                        }
                    }
                } catch (_) {}
            })();
            return true;
        }

        async function handleCommand(cmd) {
            const type = cmd.type;
            const p = cmd.payload || {};
    
            if (type === 'sync_chat' || type === 'sync_all') {
                lastSnapSig = '';
                lastCatalogSig = '';
                pendingForcePoll = true;
                setTimeout(() => pollOnce(true), 80);
                return;
            }
    
            if (type === 'select_target') {
                applyTargetSelection(Number(p.charIndex), Number(p.chatIndex));
                return;
            }
    
            if (type === 'create_chat') {
                const cIdx = Number(p.charIndex);
                if (Number.isNaN(cIdx) || cIdx < 0) return;
                const charObj = await risuai.getCharacterFromIndex(cIdx);
                if (!charObj) return;
                if (!Array.isArray(charObj.chats)) charObj.chats = [];
                const newName = String(p.name || '').trim() || `New Chat ${charObj.chats.length + 1}`;
                charObj.chats.unshift({
                    message: [],
                    note: '',
                    name: newName,
                    localLore: [],
                    fmIndex: -1,
                    scriptstate: {},
                    id: makeUuid(),
                });
                charObj.chatPage = 0;
                const persistInfo = await writeCharacterVerified(cIdx, charObj);
                queuePendingJournalCommit({
                    charIndex: cIdx,
                    chatIndex: 0,
                    chaId: persistInfo.chaId,
                    charName: persistInfo.charName,
                    persistedToDisk: persistInfo.persistedToDisk,
                    source: 'create_chat',
                    chatObj: charObj.chats[0],
                });
                viewCharIndex = cIdx;
                viewChatIndex = 0;
                lastSnapSig = '';
                lastCatalogSig = '';
                setTimeout(() => pollOnce(true), 150);
                return;
            }

            if (type === 'delete_chat' || type === 'branch_chat') {
                const reportChatOpError = (message) => {
                    lastStatus = `⚠️ ${message}`;
                    pendingTriggerEvent = { id: makeUuid(), at: Date.now(), kind: 'error', message };
                    lastSnapSig = '';
                    lastCatalogSig = '';
                    setTimeout(() => pollOnce(true), 120);
                };
                const opLabel = type === 'delete_chat' ? '채팅방 삭제' : '채팅 분기';
                try {
                    const cIdx = Number(p.charIndex);
                    if (!Number.isInteger(cIdx) || cIdx < 0) return;
                    const charObj = await risuai.getCharacterFromIndex(cIdx);
                    if (!charObj || !Array.isArray(charObj.chats) || !charObj.chats.length) {
                        reportChatOpError(`${opLabel} 실패: 캐릭터를 찾을 수 없습니다.`);
                        return;
                    }
                    // Resolve by chat id first so a stale index (list changed meanwhile) never hits the wrong room.
                    const wantId = String(p.chatId || '').trim();
                    let chIdx = -1;
                    if (wantId) {
                        chIdx = charObj.chats.findIndex((c) => c && String(c.id || '') === wantId);
                    } else {
                        const hinted = Number(p.chatIndex);
                        if (Number.isInteger(hinted) && hinted >= 0 && hinted < charObj.chats.length) chIdx = hinted;
                    }
                    if (chIdx < 0) {
                        reportChatOpError(`${opLabel} 실패: 대상 채팅방을 찾을 수 없습니다. 목록을 새로고침해 주세요.`);
                        return;
                    }
                    const cid = String(charObj.chaId || cIdx);
                    const srcChat = charObj.chats[chIdx];
                    const srcChatKey = String((srcChat && srcChat.id) || chIdx);

                    if (type === 'delete_chat') {
                        if (charObj.chats.length <= 1) {
                            reportChatOpError('채팅방 삭제 실패: 마지막 남은 채팅방은 삭제할 수 없습니다.');
                            return;
                        }
                        const prevPage = typeof charObj.chatPage === 'number' ? charObj.chatPage : 0;
                        charObj.chats.splice(chIdx, 1);
                        let nextPage = prevPage;
                        if (prevPage > chIdx) nextPage = prevPage - 1;
                        else if (prevPage === chIdx) nextPage = Math.min(chIdx, charObj.chats.length - 1);
                        charObj.chatPage = Math.max(0, Math.min(nextPage, charObj.chats.length - 1));
                        await writeCharacterVerified(cIdx, charObj);
                        if (srcChat && srcChat.id) {
                            try { await clearChatWalForChar(cid, [String(srcChat.id)]); } catch (_) {}
                            unpersistedChars.delete(makeChatWalKey(cid, String(srcChat.id)));
                        }
                        unpersistedChars.delete(cid);
                        const swPrefix = `${cid}:${srcChatKey}:`;
                        let swDirty = false;
                        for (const k of Object.keys(swipeHistory)) {
                            if (k.startsWith(swPrefix)) { delete swipeHistory[k]; swDirty = true; }
                        }
                        if (swDirty) await saveSwipeHistory();
                        if (viewCharIndex === cIdx) {
                            if (viewChatIndex === chIdx) viewChatIndex = charObj.chatPage;
                            else if (viewChatIndex > chIdx) viewChatIndex -= 1;
                        }
                    } else {
                        const msgs = Array.isArray(srcChat && srcChat.message) ? srcChat.message : [];
                        const mIdx = Number(p.msgIndex);
                        if (!Number.isInteger(mIdx) || mIdx < 0 || mIdx >= msgs.length) {
                            reportChatOpError('채팅 분기 실패: 분기 지점 메시지를 찾을 수 없습니다.');
                            return;
                        }
                        const branch = JSON.parse(JSON.stringify(srcChat));
                        branch.message = branch.message.slice(0, mIdx + 1);
                        branch.id = makeUuid();
                        const baseName = String((srcChat && srcChat.name) || `Chat ${chIdx + 1}`);
                        branch.name = String(p.name || '').trim() || `${baseName} · 분기 #${mIdx + 1}`;
                        charObj.chats.unshift(branch);
                        charObj.chatPage = 0;
                        const persistInfo = await writeCharacterVerified(cIdx, charObj);
                        queuePendingJournalCommit({
                            charIndex: cIdx,
                            chatIndex: 0,
                            chaId: persistInfo.chaId,
                            charName: persistInfo.charName,
                            persistedToDisk: persistInfo.persistedToDisk,
                            source: 'branch_chat',
                            chatObj: branch,
                        });
                        // Carry reroll/swipe history over for the copied messages.
                        const fromPrefix = `${cid}:${srcChatKey}:`;
                        const toPrefix = `${cid}:${branch.id}:`;
                        let swDirty = false;
                        for (let k = 0; k <= mIdx; k++) {
                            const entry = swipeHistory[`${fromPrefix}${k}`];
                            if (entry) {
                                swipeHistory[`${toPrefix}${k}`] = JSON.parse(JSON.stringify(entry));
                                swDirty = true;
                            }
                        }
                        if (swDirty) await saveSwipeHistory();
                        viewCharIndex = cIdx;
                        viewChatIndex = 0;
                    }
                    lastSnapSig = '';
                    lastCatalogSig = '';
                    setTimeout(() => pollOnce(true), 150);
                } catch (err) {
                    reportChatOpError(`${opLabel} 오류: ${err && err.message ? err.message : '실패'}`);
                }
                return;
            }

            if (type === 'send_chat') {
                const msgText = String(p.text ?? '');
                const targetChar = typeof p.charIndex === 'number' ? p.charIndex : viewCharIndex;
                const targetChat = typeof p.chatIndex === 'number' ? p.chatIndex : viewChatIndex;
                const pcCharIdx = await risuai.getCurrentCharacterIndex();

                if (targetChar === pcCharIdx && pcCharIdx >= 0) {
                    if (isGenerating) return;
                    isGenerating = true;
                    void (async () => {
                        try {
                            const charObj = await risuai.getCharacterFromIndex(pcCharIdx);
                            const effChatIdx = (typeof targetChat === 'number' && targetChat >= 0)
                                ? targetChat
                                : ((charObj && typeof charObj.chatPage === 'number' && charObj.chatPage >= 0) ? charObj.chatPage : 0);
                            if (charObj && typeof targetChat === 'number' && targetChat >= 0 && charObj.chatPage !== targetChat) {
                                charObj.chatPage = targetChat;
                                await risuai.setCharacterToIndex(pcCharIdx, charObj);
                            }
                            await risuai.sendChat(msgText);
                            try {
                                const afterChar = await risuai.getCharacterFromIndex(pcCharIdx);
                                const afterChat = await risuai.getChatFromIndex(pcCharIdx, effChatIdx);
                                if (afterChat && Array.isArray(afterChat.message)) {
                                    const persistInfo = await trackCharPersistence(pcCharIdx, effChatIdx, afterChat, afterChar);
                                    queuePendingJournalCommit({
                                        charIndex: pcCharIdx,
                                        chatIndex: effChatIdx,
                                        chaId: persistInfo.chaId,
                                        charName: persistInfo.charName,
                                        persistedToDisk: persistInfo.persistedToDisk,
                                        source: 'pc_native_send',
                                        chatObj: afterChat,
                                    });
                                }
                            } catch (_) {}
                        } catch (err) {
                            const errMsg = `전송 오류: ${err && err.message ? err.message : '실패'}`;
                            lastStatus = `⚠️ ${errMsg}`;
                            pendingTriggerEvent = {
                                id: makeUuid(),
                                at: Date.now(),
                                kind: 'error',
                                message: errMsg,
                            };
                        } finally {
                            isGenerating = false;
                            lastSnapSig = '';
                            lastCatalogSig = '';
                            setTimeout(() => pollOnce(true), 250);
                        }
                    })();
                }
                return;
            }
    
            if (type === 'append_messages') {
                const cIdx = Number(p.charIndex);
                const chIdx = Number(p.chatIndex);
                const list = Array.isArray(p.messages) ? p.messages : [];
                if (Number.isNaN(cIdx) || Number.isNaN(chIdx) || !list.length) return;
                const chatObj = await risuai.getChatFromIndex(cIdx, chIdx);
                if (!chatObj) return;
                if (!Array.isArray(chatObj.message)) chatObj.message = [];
                if (!chatObj.id) chatObj.id = makeUuid();
                for (const m of list) {
                    chatObj.message.push({
                        role: m.role === 'user' ? 'user' : 'char',
                        data: String(m.data || ''),
                        chatId: String(m.chatId || makeUuid()),
                        time: Date.now(),
                    });
                }
                const persistInfo = await writeChatVerified(cIdx, chIdx, chatObj);
                queuePendingJournalCommit({
                    charIndex: cIdx,
                    chatIndex: chIdx,
                    chaId: persistInfo.chaId,
                    charName: persistInfo.charName,
                    persistedToDisk: persistInfo.persistedToDisk,
                    source: 'append_messages',
                    chatObj,
                });
                if (list.some((m) => m.role !== 'user')) {
                    try {
                        const ev = await runBotTrigger(cIdx, chIdx, 'onOutput', [], {
                            skipNativeLayer1: true,
                            runAllGroups: true,
                            quietMissing: true,
                        });
                        if (ev && (ev.kind === 'notice' || ev.kind === 'alert_error') && ev.message) {
                            pendingTriggerEvent = { id: makeUuid(), at: Date.now(), ...ev, source: 'lua_output' };
                        }
                    } catch (_) {}
                }
                lastSnapSig = '';
                lastCatalogSig = '';
                setTimeout(() => pollOnce(true), 150);
                return;
            }

            if (type === 'run_output_trigger') {
                const cIdx = Number(p.charIndex);
                const chIdx = Number(p.chatIndex);
                if (!Number.isNaN(cIdx) && !Number.isNaN(chIdx)) {
                    try {
                        const ev = await runBotTrigger(cIdx, chIdx, 'onOutput', [], {
                            skipNativeLayer1: true,
                            runAllGroups: true,
                            quietMissing: true,
                        });
                        if (ev && (ev.kind === 'notice' || ev.kind === 'alert_error') && ev.message) {
                            pendingTriggerEvent = { id: makeUuid(), at: Date.now(), ...ev, source: 'lua_output' };
                        }
                    } catch (_) {}
                    lastSnapSig = '';
                    setTimeout(() => pollOnce(true), 120);
                }
                return;
            }

            if (type === 'dismiss_pc_alert') {
                try {
                    const modal = await findSafePcAlertModal();
                    if (modal && modal.okBtn && typeof modal.okBtn.click === 'function') {
                        await modal.okBtn.click();
                        lastPcAlertSig = '';
                    }
                } catch (_) {}
                return;
            }
    
            if (type === 'edit_message') {
                const cIdx = Number(p.charIndex);
                const chIdx = Number(p.chatIndex);
                const mIdx = Number(p.msgIndex);
                if (Number.isNaN(cIdx) || Number.isNaN(chIdx) || Number.isNaN(mIdx) || mIdx < 0) return;
                const chatObj = await risuai.getChatFromIndex(cIdx, chIdx);
                if (!chatObj || !Array.isArray(chatObj.message) || !chatObj.message[mIdx]) return;
                chatObj.message[mIdx].data = String(p.text || '');
                const persistInfo = await writeChatVerified(cIdx, chIdx, chatObj);
                queuePendingJournalCommit({
                    charIndex: cIdx,
                    chatIndex: chIdx,
                    chaId: persistInfo.chaId,
                    charName: persistInfo.charName,
                    persistedToDisk: persistInfo.persistedToDisk,
                    source: 'edit_message',
                    chatObj,
                });
                return;
            }

            if (type === 'set_author_note') {
                const cIdx = Number(p.charIndex);
                const chIdx = Number(p.chatIndex);
                if (Number.isNaN(cIdx) || Number.isNaN(chIdx)) return;
                const chatObj = await risuai.getChatFromIndex(cIdx, chIdx);
                if (!chatObj) return;
                chatObj.note = String(p.note ?? '');
                const persistInfo = await writeChatVerified(cIdx, chIdx, chatObj);
                queuePendingJournalCommit({
                    charIndex: cIdx,
                    chatIndex: chIdx,
                    chaId: persistInfo.chaId,
                    charName: persistInfo.charName,
                    persistedToDisk: persistInfo.persistedToDisk,
                    source: 'set_author_note',
                    chatObj,
                });
                return;
            }

            if (type === 'set_char_global_note') {
                const cIdx = Number(p.charIndex);
                if (Number.isNaN(cIdx) || cIdx < 0) return;
                const charObj = await risuai.getCharacterFromIndex(cIdx);
                if (!charObj) return;
                charObj.replaceGlobalNote = String(p.replaceGlobalNote ?? '');
                await writeCharacterVerified(cIdx, charObj);
                return;
            }
    
            if (type === 'delete_message') {
                const cIdx = Number(p.charIndex);
                const chIdx = Number(p.chatIndex);
                const mIdx = Number(p.msgIndex);
                if (Number.isNaN(cIdx) || Number.isNaN(chIdx) || Number.isNaN(mIdx) || mIdx < 0) return;
                const charObj = await risuai.getCharacterFromIndex(cIdx);
                const chatObj = await risuai.getChatFromIndex(cIdx, chIdx);
                if (!chatObj || !Array.isArray(chatObj.message) || !chatObj.message[mIdx]) return;
                const prevLen = chatObj.message.length;
                chatObj.message.splice(mIdx, 1);
                const persistInfo = await writeChatVerified(cIdx, chIdx, chatObj, charObj);
                queuePendingJournalCommit({
                    charIndex: cIdx,
                    chatIndex: chIdx,
                    chaId: persistInfo.chaId,
                    charName: persistInfo.charName,
                    persistedToDisk: persistInfo.persistedToDisk,
                    source: 'delete_message',
                    chatObj,
                });
                const prefix = `${(charObj && charObj.chaId) || cIdx}:${(chatObj && chatObj.id) || chIdx}:`;
                delete swipeHistory[`${prefix}${mIdx}`];
                for (let k = mIdx + 1; k < prevLen; k++) {
                    if (swipeHistory[`${prefix}${k}`]) {
                        swipeHistory[`${prefix}${k - 1}`] = swipeHistory[`${prefix}${k}`];
                        delete swipeHistory[`${prefix}${k}`];
                    }
                }
                await saveSwipeHistory();
                return;
            }

            if (type === 'truncate_chat') {
                // Rollback: keep messages [0..msgIndex] and drop everything after it.
                const reportRollbackError = (message) => {
                    lastStatus = `⚠️ ${message}`;
                    pendingTriggerEvent = { id: makeUuid(), at: Date.now(), kind: 'error', message };
                    lastSnapSig = '';
                    setTimeout(() => pollOnce(true), 120);
                };
                try {
                    const cIdx = Number(p.charIndex);
                    const chIdx = Number(p.chatIndex);
                    if (!Number.isInteger(cIdx) || cIdx < 0 || !Number.isInteger(chIdx) || chIdx < 0) return;
                    const charObj = await risuai.getCharacterFromIndex(cIdx);
                    const chatObj = await risuai.getChatFromIndex(cIdx, chIdx);
                    if (!chatObj || !Array.isArray(chatObj.message)) {
                        reportRollbackError('롤백 실패: 채팅방을 찾을 수 없습니다.');
                        return;
                    }
                    const wantChatId = String(p.chatId || '').trim();
                    if (wantChatId && String(chatObj.id || '') !== wantChatId) {
                        reportRollbackError('롤백 실패: 채팅방 목록이 바뀌었습니다. 새로고침 후 다시 시도해 주세요.');
                        return;
                    }
                    // Resolve the anchor by message chatId so a stale index never cuts at the wrong place.
                    const wantMsgId = String(p.msgChatId || '').trim();
                    let mIdx = -1;
                    if (wantMsgId) {
                        mIdx = chatObj.message.findIndex((m) => m && String(m.chatId || '') === wantMsgId);
                    } else {
                        const hinted = Number(p.msgIndex);
                        if (Number.isInteger(hinted) && hinted >= 0 && hinted < chatObj.message.length) mIdx = hinted;
                    }
                    if (mIdx < 0) {
                        reportRollbackError('롤백 실패: 기준 메시지를 찾을 수 없습니다. 새로고침 후 다시 시도해 주세요.');
                        return;
                    }
                    const prevLen = chatObj.message.length;
                    if (mIdx >= prevLen - 1) return;
                    chatObj.message.splice(mIdx + 1);
                    const persistInfo = await writeChatVerified(cIdx, chIdx, chatObj, charObj);
                    queuePendingJournalCommit({
                        charIndex: cIdx,
                        chatIndex: chIdx,
                        chaId: persistInfo.chaId,
                        charName: persistInfo.charName,
                        persistedToDisk: persistInfo.persistedToDisk,
                        source: 'truncate_chat',
                        chatObj,
                    });
                    const prefix = `${(charObj && charObj.chaId) || cIdx}:${(chatObj && chatObj.id) || chIdx}:`;
                    let swDirty = false;
                    for (let k = mIdx + 1; k < prevLen; k++) {
                        if (swipeHistory[`${prefix}${k}`]) {
                            delete swipeHistory[`${prefix}${k}`];
                            swDirty = true;
                        }
                    }
                    if (swDirty) await saveSwipeHistory();
                } catch (err) {
                    reportRollbackError(`롤백 오류: ${err && err.message ? err.message : '실패'}`);
                }
                return;
            }

            if (type === 'swipe_message') {
                const cIdx = Number(p.charIndex);
                const chIdx = Number(p.chatIndex);
                const mIdx = Number(p.msgIndex);
                const delta = Number(p.delta) || 0;
                if (Number.isNaN(cIdx) || Number.isNaN(chIdx) || Number.isNaN(mIdx) || mIdx < 0 || !delta) return;
                const charObj = await risuai.getCharacterFromIndex(cIdx);
                const chatObj = await risuai.getChatFromIndex(cIdx, chIdx);
                if (!chatObj || !Array.isArray(chatObj.message) || !chatObj.message[mIdx]) return;
                const key = makeSwipeKey(charObj, cIdx, chatObj, chIdx, mIdx);
                const entry = swipeHistory[key];
                if (!entry || !Array.isArray(entry.swipes) || entry.swipes.length <= 1) return;
                const nextIdx = (entry.index + delta + entry.swipes.length) % entry.swipes.length;
                entry.index = nextIdx;
                chatObj.message[mIdx].data = String(entry.swipes[nextIdx] || '');
                const persistInfo = await writeChatVerified(cIdx, chIdx, chatObj, charObj);
                queuePendingJournalCommit({
                    charIndex: cIdx,
                    chatIndex: chIdx,
                    chaId: persistInfo.chaId,
                    charName: persistInfo.charName,
                    persistedToDisk: persistInfo.persistedToDisk,
                    source: 'swipe_message',
                    chatObj,
                });
                await saveSwipeHistory();
                return;
            }

            if (type === 'replace_message_with_swipe') {
                const cIdx = Number(p.charIndex);
                const chIdx = Number(p.chatIndex);
                const mIdx = Number(p.msgIndex);
                if (Number.isNaN(cIdx) || Number.isNaN(chIdx) || Number.isNaN(mIdx) || mIdx < 0) return;
                const charObj = await risuai.getCharacterFromIndex(cIdx);
                const chatObj = await risuai.getChatFromIndex(cIdx, chIdx);
                if (!chatObj || !Array.isArray(chatObj.message) || !chatObj.message[mIdx]) return;
                const prevData = String(chatObj.message[mIdx].data || '');
                const newData = String(p.newData || '');
                if (!newData) return;
                const key = makeSwipeKey(charObj, cIdx, chatObj, chIdx, mIdx);
                recordSwipeVersion(key, prevData, newData);
                chatObj.message[mIdx].data = newData;
                const persistInfo = await writeChatVerified(cIdx, chIdx, chatObj, charObj);
                queuePendingJournalCommit({
                    charIndex: cIdx,
                    chatIndex: chIdx,
                    chaId: persistInfo.chaId,
                    charName: persistInfo.charName,
                    persistedToDisk: persistInfo.persistedToDisk,
                    source: 'replace_message_with_swipe',
                    chatObj,
                });
                await saveSwipeHistory();
                return;
            }

            if (type === 'reroll_message') {
                const cIdx = Number(p.charIndex);
                const chIdx = Number(p.chatIndex);
                const mIdx = Number(p.msgIndex);
                const pcCharIdx = await risuai.getCurrentCharacterIndex();
                if (Number.isNaN(cIdx) || Number.isNaN(chIdx) || Number.isNaN(mIdx) || mIdx < 0) return;
                if (cIdx !== pcCharIdx || pcCharIdx < 0) return;
                if (isGenerating) return;

                const charObj = await risuai.getCharacterFromIndex(cIdx);
                const chatObj = await risuai.getChatFromIndex(cIdx, chIdx);
                if (!charObj || !chatObj || !Array.isArray(chatObj.message) || !chatObj.message[mIdx]) return;
                if (chatObj.message[mIdx].role === 'user' || mIdx !== chatObj.message.length - 1) return;

                const prevMsg = { ...chatObj.message[mIdx] };
                const key = makeSwipeKey(charObj, cIdx, chatObj, chIdx, mIdx);
                recordSwipeVersion(key, prevMsg.data);
                isGenerating = true;
                void (async () => {
                    try {
                        if (charObj.chatPage !== chIdx) {
                            charObj.chatPage = chIdx;
                            await risuai.setCharacterToIndex(cIdx, charObj);
                        }
                        chatObj.message.splice(mIdx, 1);
                        await risuai.setChatToIndex(cIdx, chIdx, chatObj);
                        await risuai.sendChat('');
                        const afterChat = await risuai.getChatFromIndex(cIdx, chIdx);
                        if (afterChat && Array.isArray(afterChat.message) && afterChat.message[mIdx] && afterChat.message[mIdx].role !== 'user' && String(afterChat.message[mIdx].data || '').trim()) {
                            recordSwipeVersion(key, prevMsg.data, afterChat.message[mIdx].data);
                        } else if (afterChat && Array.isArray(afterChat.message) && afterChat.message.length <= mIdx) {
                            afterChat.message.push(prevMsg);
                            await risuai.setChatToIndex(cIdx, chIdx, afterChat);
                        }
                        await saveSwipeHistory();
                        try {
                            const finalChat = await risuai.getChatFromIndex(cIdx, chIdx);
                            if (finalChat && Array.isArray(finalChat.message)) {
                                const persistInfo = await trackCharPersistence(cIdx, chIdx, finalChat, charObj);
                                queuePendingJournalCommit({
                                    charIndex: cIdx,
                                    chatIndex: chIdx,
                                    chaId: persistInfo.chaId,
                                    charName: persistInfo.charName,
                                    persistedToDisk: persistInfo.persistedToDisk,
                                    source: 'pc_native_reroll',
                                    chatObj: finalChat,
                                });
                            }
                        } catch (_) {}
                    } catch (err) {
                        try {
                            const fallbackChat = await risuai.getChatFromIndex(cIdx, chIdx);
                            if (fallbackChat && Array.isArray(fallbackChat.message) && fallbackChat.message.length <= mIdx) {
                                fallbackChat.message.push(prevMsg);
                                await risuai.setChatToIndex(cIdx, chIdx, fallbackChat);
                            }
                        } catch (_) {}
                        pendingTriggerEvent = {
                            id: makeUuid(),
                            at: Date.now(),
                            kind: 'error',
                            message: `리롤 오류: ${err && err.message ? err.message : '실패'}`,
                        };
                    } finally {
                        isGenerating = false;
                        lastSnapSig = '';
                        lastCatalogSig = '';
                        setTimeout(() => pollOnce(true), 250);
                    }
                })();
                return;
            }
    
            if (type === 'toggle_module' && p.moduleId) {
                const modId = String(p.moduleId);
                if (p.scope === 'chat') {
                    const cIdx = Number.isNaN(Number(p.charIndex)) ? viewCharIndex : Number(p.charIndex);
                    const chIdx = Number.isNaN(Number(p.chatIndex)) ? viewChatIndex : Number(p.chatIndex);
                    if (cIdx < 0 || chIdx < 0) return;
                    const chatObj = await risuai.getChatFromIndex(cIdx, chIdx);
                    if (!chatObj) return;
                    const set = new Set(Array.isArray(chatObj.modules) ? chatObj.modules.map(String) : []);
                    if (p.enabled) set.add(modId);
                    else set.delete(modId);
                    chatObj.modules = Array.from(set);
                    const persistInfo = await writeChatVerified(cIdx, chIdx, chatObj);
                queuePendingJournalCommit({
                    charIndex: cIdx,
                    chatIndex: chIdx,
                    chaId: persistInfo.chaId,
                    charName: persistInfo.charName,
                    persistedToDisk: persistInfo.persistedToDisk,
                    source: 'toggle_module',
                    chatObj,
                });
                } else {
                    const db = await risuai.getDatabase(['enabledModules']);
                    if (!db) return;
                    const set = new Set(Array.isArray(db.enabledModules) ? db.enabledModules.map(String) : []);
                    if (p.enabled) set.add(modId);
                    else set.delete(modId);
                    await risuai.setDatabaseLite({ enabledModules: Array.from(set) });
                }
                lastCatalogSig = '';
                lastSnapSig = '';
                setTimeout(() => pollOnce(true), 150);
                return;
            }
    
            if (type === 'select_persona') {
                const idx = Number(p.personaIndex);
                if (Number.isNaN(idx) || idx < 0) return;
                await risuai.setDatabaseLite({ selectedPersona: idx });
                lastCatalogSig = '';
                lastSnapSig = '';
                setTimeout(() => pollOnce(true), 150);
                return;
            }
    
            if (type === 'set_custom_toggle' && p.key) {
                const cIdx = Number(p.charIndex);
                const chIdx = Number(p.chatIndex);
                if (Number.isNaN(cIdx) || Number.isNaN(chIdx)) return;
                const charObj = await risuai.getCharacterFromIndex(cIdx);
                const chatObj = await risuai.getChatFromIndex(cIdx, chIdx);
                if (!chatObj) return;
                const fullKey = String(p.key).startsWith('toggle_') ? String(p.key) : ('toggle_' + String(p.key));
                const useGlobal = p.scope === 'global' || (p.scope !== 'local' && !chatObj.useLocallySetGlobalVariables);
                if (useGlobal) {
                    const db = await risuai.getDatabase(['globalChatVariables']);
                    const nextGlobal = (db && db.globalChatVariables && typeof db.globalChatVariables === 'object') ? { ...db.globalChatVariables } : {};
                    if (p.value === null || p.value === undefined || p.value === '') {
                        delete nextGlobal[fullKey];
                    } else {
                        nextGlobal[fullKey] = String(p.value);
                    }
                    await risuai.setDatabaseLite({ globalChatVariables: nextGlobal });
                } else {
                    chatObj.useLocallySetGlobalVariables = true;
                    if (!chatObj.GLGlobalVariables || typeof chatObj.GLGlobalVariables !== 'object') {
                        chatObj.GLGlobalVariables = {};
                    }
                    if (p.value === null || p.value === undefined || p.value === '') {
                        delete chatObj.GLGlobalVariables[fullKey];
                    } else {
                        chatObj.GLGlobalVariables[fullKey] = String(p.value);
                    }
                    await writeChatVerified(cIdx, chIdx, chatObj, charObj);
                }
                lastSnapSig = '';
                setTimeout(() => pollOnce(true), 120);
                return;
            }

            if (type === 'set_local_toggle_mode') {
                const cIdx = Number(p.charIndex);
                const chIdx = Number(p.chatIndex);
                if (Number.isNaN(cIdx) || Number.isNaN(chIdx)) return;
                const chatObj = await risuai.getChatFromIndex(cIdx, chIdx);
                if (!chatObj) return;
                const nextEnabled = Boolean(p.enabled);
                chatObj.useLocallySetGlobalVariables = nextEnabled;
                if (nextEnabled && (!chatObj.GLGlobalVariables || Object.keys(chatObj.GLGlobalVariables).length === 0)) {
                    try {
                        const db = await risuai.getDatabase(['globalChatVariables']);
                        if (db && db.globalChatVariables && typeof db.globalChatVariables === 'object') {
                            chatObj.GLGlobalVariables = {};
                            for (const [gk, gv] of Object.entries(db.globalChatVariables)) {
                                if (String(gk).startsWith('toggle_') && gv !== undefined && gv !== null) {
                                    chatObj.GLGlobalVariables[gk] = String(gv);
                                }
                            }
                        }
                    } catch (_) {}
                }
                const persistInfo = await writeChatVerified(cIdx, chIdx, chatObj);
                queuePendingJournalCommit({
                    charIndex: cIdx,
                    chatIndex: chIdx,
                    chaId: persistInfo.chaId,
                    charName: persistInfo.charName,
                    persistedToDisk: persistInfo.persistedToDisk,
                    source: 'set_local_toggle_mode',
                    chatObj,
                });
                return;
            }

            if (type === 'set_first_message') {
                const cIdx = Number(p.charIndex);
                const chIdx = Number(p.chatIndex);
                if (Number.isNaN(cIdx) || Number.isNaN(chIdx)) return;
                const charObj = await risuai.getCharacterFromIndex(cIdx);
                const chatObj = await risuai.getChatFromIndex(cIdx, chIdx);
                if (!charObj || !chatObj) return;
                const altCount = Array.isArray(charObj.alternateGreetings) ? charObj.alternateGreetings.length : 0;
                const nextFm = Math.max(-1, Math.min(altCount - 1, Number(p.fmIndex)));
                if (Number.isNaN(nextFm)) return;
                chatObj.fmIndex = nextFm;
                await writeChatVerified(cIdx, chIdx, chatObj, charObj);
                return;
            }

            if (type === 'set_chat_var' && p.key) {
                const cIdx = Number(p.charIndex);
                const chIdx = Number(p.chatIndex);
                if (Number.isNaN(cIdx) || Number.isNaN(chIdx)) return;
                const chatObj = await risuai.getChatFromIndex(cIdx, chIdx);
                if (!chatObj) return;
                if (!chatObj.scriptstate || typeof chatObj.scriptstate !== 'object') {
                    chatObj.scriptstate = {};
                }
                const cleanKey = String(p.key).startsWith('$') ? String(p.key).slice(1) : String(p.key);
                if (p.value === null || p.value === undefined) {
                    delete chatObj.scriptstate['$' + cleanKey];
                } else {
                    chatObj.scriptstate['$' + cleanKey] = String(p.value);
                }
                const persistInfo = await writeChatVerified(cIdx, chIdx, chatObj);
                queuePendingJournalCommit({
                    charIndex: cIdx,
                    chatIndex: chIdx,
                    chaId: persistInfo.chaId,
                    charName: persistInfo.charName,
                    persistedToDisk: persistInfo.persistedToDisk,
                    source: 'set_chat_var',
                    chatObj,
                });
                return;
            }

            if (type === 'run_trigger' && p.trigger) {
                const cIdx = Number.isNaN(Number(p.charIndex)) ? viewCharIndex : Number(p.charIndex);
                const chIdx = Number.isNaN(Number(p.chatIndex)) ? viewChatIndex : Number(p.chatIndex);
                try {
                    const ev = await runBotTrigger(cIdx, chIdx, String(p.trigger), p.promptAnswers || []);
                    if (ev && ev.kind !== 'ok') {
                        pendingTriggerEvent = { id: makeUuid(), at: Date.now(), ...ev };
                    }
                } catch (err) {
                    pendingTriggerEvent = {
                        id: makeUuid(),
                        at: Date.now(),
                        kind: 'error',
                        message: `트리거 오류: ${err && err.message ? err.message : String(err)}`,
                    };
                }
                setTimeout(() => pollOnce(true), 80);
                return;
            }

            if (type === 'update_params') {
                const patch = {};
                if (typeof p.temperature === 'number' && !Number.isNaN(p.temperature)) patch.temperature = p.temperature;
                if (typeof p.maxContext === 'number' && !Number.isNaN(p.maxContext)) patch.maxContext = p.maxContext;
                if (typeof p.maxResponse === 'number' && !Number.isNaN(p.maxResponse)) patch.maxResponse = p.maxResponse;
                if (Object.keys(patch).length) {
                    await risuai.setDatabaseLite(patch);
                    lastCatalogSig = '';
                    setTimeout(() => pollOnce(true), 150);
                }
                return;
            }
        }
    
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

        function base64ToUint8(b64) {
            const clean = String(b64 || '').replace(/\s+/g, '');
            if (!clean) return new Uint8Array(0);
            if (typeof atob === 'function') {
                const bin = atob(clean);
                const out = new Uint8Array(bin.length);
                for (let i = 0; i < bin.length; i++) out[i] = bin.charCodeAt(i);
                return out;
            }
            return new Uint8Array(Buffer.from(clean, 'base64'));
        }

        function isMutatingHostRpcOp(op) {
            const s = String(op || '');
            return /(?:^|\.)(?:set|remove|clear|save|create|reload|post|delete|update|write)/i.test(s);
        }

        async function runHostRpcBatch(calls) {
            if (!Array.isArray(calls) || !calls.length || !cfg.enabled || !cfg.relayUrl || !cfg.token) return;
            const results = new Array(calls.length);
            const hasMutation = calls.some((c) => isMutatingHostRpcOp(c && c.op));
            const runOne = async (idx) => {
                const c = calls[idx];
                try {
                    const value = await executeHostRpcCall(c.op, c.args);
                    results[idx] = { id: c.id, ok: true, value };
                } catch (err) {
                    results[idx] = { id: c.id, ok: false, error: err && err.message ? err.message : String(err) };
                }
            };
            if (hasMutation || calls.length <= 1) {
                for (let i = 0; i < calls.length; i++) {
                    await runOne(i);
                }
            } else {
                const workerCount = Math.min(12, calls.length);
                let nextIdx = 0;
                await Promise.all(Array.from({ length: workerCount }, async () => {
                    while (true) {
                        const i = nextIdx++;
                        if (i >= calls.length) break;
                        await runOne(i);
                    }
                }));
            }
            const resEndpoint = cfg.relayUrl.replace(/\/+$/, '') + '/api/pc/rpc-result';
            try {
                const postResp = await risuai.nativeFetch(resEndpoint, {
                    method: 'POST',
                    headers: {
                        'Content-Type': 'application/json',
                        'X-RisuMote-Token': cfg.token,
                    },
                    body: JSON.stringify({ results }),
                    logFetch: false,
                });
                if (!postResp || !postResp.ok) {
                    throw new Error(`HTTP ${postResp ? postResp.status : 'unknown'}`);
                }
            } catch (postErr) {
                try {
                    const errMsg = `PC 브릿지 RPC 응답 전송 실패: ${postErr && postErr.message ? postErr.message : String(postErr)}`;
                    await risuai.nativeFetch(resEndpoint, {
                        method: 'POST',
                        headers: {
                            'Content-Type': 'application/json',
                            'X-RisuMote-Token': cfg.token,
                        },
                        body: JSON.stringify({
                            results: calls.map((c) => ({ id: c.id, ok: false, error: errMsg })),
                        }),
                        logFetch: false,
                    });
                } catch (_) {}
            }
        }

        function startHostRpcLoop() {
            if (rpcLoopRunning || !cfg.enabled || !cfg.relayUrl || !cfg.token || !hostRpcSupported) return;
            rpcLoopRunning = true;
            const myNonce = ++rpcLoopNonce;
            const activeRpcBatches = new Set();
            void (async () => {
                try {
                    while (rpcLoopNonce === myNonce && cfg.enabled && cfg.relayUrl && cfg.token && hostRpcSupported) {
                        if (activeRpcBatches.size >= 4) {
                            await Promise.race(activeRpcBatches).catch(() => {});
                            continue;
                        }
                        try {
                            const waitEndpoint = cfg.relayUrl.replace(/\/+$/, '') + '/api/pc/rpc-wait';
                            const resp = await risuai.nativeFetch(waitEndpoint, {
                                method: 'POST',
                                headers: {
                                    'Content-Type': 'application/json',
                                    'X-RisuMote-Token': cfg.token,
                                },
                                body: JSON.stringify({ timeoutMs: 12000 }),
                                logFetch: false,
                            });
                            if (!resp || !resp.ok) {
                                await new Promise((r) => setTimeout(r, 1500));
                                continue;
                            }
                            const payload = await resp.json();
                            if (Array.isArray(payload && payload.calls) && payload.calls.length) {
                                const hasMutation = payload.calls.some((c) => isMutatingHostRpcOp(c && c.op));
                                const batchPromise = runHostRpcBatch(payload.calls).finally(() => {
                                    activeRpcBatches.delete(batchPromise);
                                });
                                activeRpcBatches.add(batchPromise);
                                if (hasMutation) await batchPromise;
                            }
                        } catch (_) {
                            if (rpcLoopNonce !== myNonce || !cfg.enabled) break;
                            await new Promise((r) => setTimeout(r, 1500));
                        }
                    }
                } finally {
                    await Promise.allSettled([...activeRpcBatches]);
                    if (rpcLoopNonce === myNonce) rpcLoopRunning = false;
                }
            })();
        }

        async function pollOnce(forceFull = false) {
            if (!cfg.enabled || !cfg.relayUrl || !cfg.token) return;
            if (isPolling) {
                if (forceFull) pendingForcePoll = true;
                return;
            }
            isPolling = true;
            try {
                const endpoint = cfg.relayUrl.replace(/\/+$/, '') + '/api/pc/poll';
                const catRes = await buildCatalog(forceFull);
                const snapRes = await buildSnapshot(forceFull);
                const pcPersistNow = await reconcilePcActivePersistence();
                if (!pendingTriggerEvent) {
                    const pcAlert = await pollPcNativeAlert();
                    if (pcAlert) pendingTriggerEvent = pcAlert;
                }
                const triggerEvent = pendingTriggerEvent;
    
                const commitBatch = Array.from(pendingJournalCommits.values());
                const res = await risuai.nativeFetch(endpoint, {
                    method: 'POST',
                    headers: {
                        'Content-Type': 'application/json',
                        'X-RisuMote-Token': cfg.token,
                    },
                    body: JSON.stringify({
                        bridgeVersion: RISUMOTE_VERSION,
                        pluginVersion: RISUMOTE_VERSION,
                        generating: isGenerating,
                        supportsBatchCommands: true,
                        pcCharIndex: pcPersistNow.pcCharIdx,
                        pcCharId: pcPersistNow.pcCharId,
                        unpersistedChars: Array.from(unpersistedChars.values()),
                        journalCommits: commitBatch,
                        catalog: catRes ? catRes.catalog : null,
                        snapshot: snapRes ? snapRes.snapshot : null,
                        triggerEvent,
                    }),
                    logFetch: false,
                });
    
                if (!res || !res.ok) {
                    lastStatus = `연결 오류 (HTTP ${res ? res.status : '?'})`;
                    return;
                }
                for (const jc of commitBatch) {
                    const cur = pendingJournalCommits.get(jc.key);
                    if (cur && cur.updatedAt === jc.updatedAt) {
                        pendingJournalCommits.delete(jc.key);
                    }
                }
                if (catRes && catRes.catalog) lastCatalogSig = catRes.sig;
                if (snapRes && snapRes.snapshot) lastSnapSig = snapRes.sig;
                if (triggerEvent && pendingTriggerEvent && pendingTriggerEvent.id === triggerEvent.id) {
                    pendingTriggerEvent = null;
                }
    
                const data = await res.json();
                lastStatus = data && data.relayVersion ? `🟢 중계 서버 v${data.relayVersion} 연결됨` : '🟢 중계 서버 연결됨';
                lastSyncTime = new Date().toLocaleTimeString();

                if (!forceFull && data && data.needFullSync) {
                    lastCatalogSig = '';
                    lastSnapSig = '';
                    setTimeout(() => pollOnce(true), 120);
                }
                if (Array.isArray(data && data.rpcCalls) && data.rpcCalls.length) {
                    void runHostRpcBatch(data.rpcCalls);
                }
                if (data && data.supportsHostRpc) {
                    hostRpcSupported = true;
                    startHostRpcLoop();
                }
    
                const cmds = Array.isArray(data && data.commands)
                    ? data.commands
                    : (data && data.command ? [data.command] : []);
                for (const cmd of cmds) {
                    try {
                        await handleCommand(cmd);
                    } catch (cmdErr) {
                        const msg = cmdErr && cmdErr.message ? cmdErr.message : String(cmdErr || '명령 처리 실패');
                        lastStatus = `⚠️ ${msg}`;
                        if (!pendingTriggerEvent) {
                            pendingTriggerEvent = {
                                id: makeUuid(),
                                at: Date.now(),
                                kind: 'error',
                                message: msg,
                            };
                        }
                    }
                }
            } catch (err) {
                lastStatus = `🔴 연결 실패 (${err && err.message ? err.message : '네트워크 오류'})`;
            } finally {
                isPolling = false;
                if (pendingForcePoll) {
                    pendingForcePoll = false;
                    setTimeout(() => pollOnce(true), 60);
                }
            }
        }
    
        function restartPolling() {
            if (pollTimer) {
                clearInterval(pollTimer);
                pollTimer = null;
            }
            if (!cfg.enabled) {
                hostRpcSupported = false;
                rpcLoopNonce += 1;
                lastStatus = '꺼짐';
                startWalSettleWatcherIfNeeded();
                return;
            }
            stopWalSettleWatcher();
            const ms = Math.max(1200, Math.min(10000, Number(cfg.pollIntervalMs) || 1800));
            pollOnce(true);
            pollTimer = setInterval(() => pollOnce(false), ms);
        }
    
        function renderSettingsUI() {
            document.onkeydown = null;
            const unpersistedList = Array.from(unpersistedChars.values());
            const failedWalList = unpersistedList.filter((u) => u && u.walFailed);
            const protectedWalList = unpersistedList.filter((u) => u && !u.walFailed);
            const formatUnpersistedLabel = (u) => escapeHtml(
                (u.charName || u.chaId) + (u.chatName ? ` (${u.chatName})` : '')
            );
            const persistenceBoxHtml = failedWalList.length
                ? `<div style="margin:8px 0 6px; padding:10px 12px; border-radius:10px; border:1px solid rgba(245,158,11,0.45); background:rgba(245,158,11,0.12); color:#fbbf24; font-size:12px; line-height:1.5;">
                        <b>⚠️ PC 디스크(database.bin) 미반영 봇/채팅 ${failedWalList.length}건:</b> ${failedWalList.map(formatUnpersistedLabel).join(', ')}<br>
                        <span style="color:var(--tx2);">RisuAI 저장소(WAL) 쓰기에 실패했습니다. 새로고침 전 PC 화면에서 해당 봇을 1회 열어주세요.</span>
                    </div>`
                : (protectedWalList.length
                    ? `<div style="margin:8px 0 6px; padding:10px 12px; border-radius:10px; border:1px solid rgba(20,184,166,0.42); background:rgba(20,184,166,0.10); color:#5eead4; font-size:12px; line-height:1.5;">
                        <b>🛡️ 자동 영구 동기화 보호 중 (${protectedWalList.length}건):</b> ${protectedWalList.map(formatUnpersistedLabel).join(', ')}<br>
                        <span style="color:var(--tx2);">RisuAI 저장소에 안전하게 보관되어 재시작 시 자동 복구됩니다. PC에서 봇을 열면 database.bin에 자동 병합됩니다.</span>
                    </div>`
                    : '');
            document.body.innerHTML = `
                <style>
                    ${buildPanelChromeCSS()}
                    .wrap { max-width:560px; margin:28px auto; background:var(--bg1); border:1px solid var(--line); border-radius:20px; padding:22px; box-shadow:0 30px 80px -20px rgba(0,0,0,0.7); }
                    .ttl { display:flex; align-items:center; gap:12px; margin-bottom:16px; }
                    .ttl .logo { width:38px; height:38px; border-radius:11px; display:flex; align-items:center; justify-content:center; color:var(--acc); background:var(--acc-soft); border:1px solid var(--acc-line); flex-shrink:0; }
                    .ttl .logo svg { width:24px; height:24px; display:block; }
                    h2 { margin:0; font-size:17px; font-weight:800; letter-spacing:-0.01em; }
                    .sub { font-size:12px; color:var(--tx2); margin-top:2px; line-height:1.5; }
                    .status { padding:11px 13px; border-radius:12px; background:var(--bg0); border:1px solid var(--line); font-size:13px; margin-bottom:6px; display:flex; justify-content:space-between; align-items:center; gap:10px; }
                    .status .st-dot { width:8px; height:8px; border-radius:50%; background:${cfg.enabled ? 'var(--ok)' : 'var(--tx3)'}; box-shadow:0 0 0 3px ${cfg.enabled ? 'rgba(74,222,128,0.18)' : 'transparent'}; flex-shrink:0; }
                    .status .st-l { display:flex; align-items:center; gap:9px; min-width:0; }
                    .status .st-l span:last-child { overflow:hidden; text-overflow:ellipsis; white-space:nowrap; }
                    label { display:block; font-size:12px; font-weight:600; color:var(--tx2); margin:14px 0 6px; }
                    .chk { display:flex; align-items:center; justify-content:space-between; gap:12px; margin:0; padding:12px 0; font-size:13.5px; font-weight:500; color:var(--tx); cursor:pointer; border-bottom:1px solid var(--line); }
                    .btns { display:flex; gap:8px; margin-top:20px; }
                    .btns button { flex:1; }
                    .tip { margin-top:16px; font-size:12px; color:var(--tx2); line-height:1.6; background:var(--bg0); padding:12px 14px; border-radius:12px; border:1px solid var(--line); }
                    .tip b { color:var(--tx); }
                    code { background:var(--bg3); padding:1px 6px; border-radius:5px; color:var(--acc); font-family:ui-monospace, SFMono-Regular, Menlo, Consolas, monospace; font-size:11.5px; word-break:break-all; }
                    @media (max-width: 600px) {
                        .wrap { margin:0; border-radius:0; border:none; min-height:100%; padding:calc(18px + env(safe-area-inset-top)) 16px calc(18px + env(safe-area-inset-bottom)); }
                        .btns { flex-wrap:wrap; }
                        .btns .btn-primary { flex-basis:100%; }
                    }
                </style>
                <div class="wrap">
                    <div class="ttl">
                        <span class="logo">${RM_REMOTE_ICON_SVG}</span>
                        <div>
                            <h2>RisuMote Remote Bridge</h2>
                            <div class="sub">봇/방 전환 · 모듈 · 페르소나 · 파라미터 · 릴레이 모델 라우터 연동</div>
                        </div>
                    </div>
                    <div class="status">
                        <span class="st-l"><span class="st-dot"></span><span id="stText">${escapeHtml(lastStatus)}</span></span>
                        <span style="color:var(--tx3); font-size:12px; flex-shrink:0;">${escapeHtml(lastSyncTime || '-')}</span>
                    </div>
                    ${persistenceBoxHtml}
                    <label class="chk">
                        <span>원격 브릿지 활성화</span>
                        <input type="checkbox" id="enabled" ${cfg.enabled ? 'checked' : ''} />
                    </label>
                    <label>중계 서버 주소 (PC 로컬)</label>
                    <input type="text" id="relayUrl" value="${escapeHtml(cfg.relayUrl)}" placeholder="http://127.0.0.1:8787" />
                    <label>보안 접속 토큰 (PC 터미널에 출력된 값)</label>
                    <input type="password" id="token" value="${escapeHtml(cfg.token)}" placeholder="토큰 붙여넣기" />
                    <label class="chk" style="margin-top:6px;">
                        <span>최근 메시지의 캐릭터 에셋 이미지 함께 전송</span>
                        <input type="checkbox" id="includeImages" ${cfg.includeImages ? 'checked' : ''} />
                    </label>
                    <label>폴링 주기 (ms, 기본 1800)</label>
                    <input type="number" id="pollIntervalMs" value="${escapeHtml(cfg.pollIntervalMs)}" min="1200" max="10000" />
                    <div class="btns">
                        <button class="btn btn-primary" id="saveBtn">저장 및 연결</button>
                        <button class="btn btn-ghost" id="syncBtn">전체 동기화</button>
                        <button class="btn btn-ghost" id="permBtn">🔐 권한 요청</button>
                        <button class="btn btn-ghost" id="closeBtn">닫기</button>
                    </div>
                    <div class="tip">
                        <b>릴레이 모델 라우터 &amp; 원격 라우팅 안내</b><br>
                        • PC RisuAI 모델 설정(Reverse Proxy / OpenAI 호환)의 URL을 <code>http://127.0.0.1:8787/v1/chat/completions</code>, API 키에 위 <b>보안 접속 토큰</b>, 모델 이름에 <code>risumote-router</code>를 지정하면 휴대폰에서 모델·프롬프트·번역을 실시간 제어할 수 있습니다. (PC 로컬 접속은 기존 키도 동작하지만 원격 프록시 호출에는 토큰이 필요합니다.)<br>
                        • <b>PC 활성 vs 원격 라우팅</b>: PC RisuAI에 현재 열려 있는 봇(<code>PC 활성</code>)은 <code>risuai.sendChat()</code>을 통해 동작합니다. PC가 홈 화면이거나 다른 봇을 열어 둔 상태(<code>원격 라우팅</code>)에서는 모바일 <b>[모듈/설정]</b>의 <b>백엔드 플러그인 어댑터</b>에서 켠 RisuAI v3 플러그인들이 RisuAI <code>pluginStorage</code>·<code>DB</code>에 직접 연결되어 동일하게 작동합니다.
                    </div>
                </div>
            `;
    
            document.getElementById('saveBtn').onclick = async () => {
                cfg.enabled = document.getElementById('enabled').checked;
                cfg.relayUrl = document.getElementById('relayUrl').value.trim() || 'http://127.0.0.1:8787';
                cfg.token = document.getElementById('token').value.trim();
                cfg.includeImages = document.getElementById('includeImages').checked;
                cfg.pollIntervalMs = Number(document.getElementById('pollIntervalMs').value) || 1800;
                await saveCfg();
                if (cfg.enabled) {
                    await requestAllPermissionsOnce(false);
                }
                lastSnapSig = '';
                lastCatalogSig = '';
                restartPolling();
                setTimeout(renderSettingsUI, 700);
            };
    
            document.getElementById('syncBtn').onclick = async () => {
                lastSnapSig = '';
                lastCatalogSig = '';
                await pollOnce(true);
                renderSettingsUI();
            };

            document.getElementById('permBtn').onclick = async () => {
                await requestAllPermissionsOnce(true);
                lastStatus = '🔐 권한 요청 완료';
                renderSettingsUI();
            };
    
            document.getElementById('closeBtn').onclick = () => {
                risuai.hideContainer();
            };
        }
    
        await loadCfg();
        try {
            await reconcileChatWalOnBoot();
        } catch (walBootErr) {
            console.warn('[RisuMote] WAL boot reconcile error:', walBootErr && walBootErr.message ? walBootErr.message : walBootErr);
        }
    
        await risuai.registerButton(
            {
                name: 'RisuMote 원격 접속',
                icon: RM_REMOTE_ICON_SVG,
                iconType: 'html',
                location: 'hamburger',
                id: 'risumote-remote-btn',
            },
            async () => {
                renderSettingsUI();
                await risuai.showContainer('fullscreen');
            }
        );
    
        await risuai.registerSetting('RisuMote 원격 접속 (Remote)', async () => {
            renderSettingsUI();
            await risuai.showContainer('fullscreen');
        }, RM_REMOTE_ICON_SVG, 'html', 'risumote-remote-setting');
    
        const remoteChatOutputListener = async () => {
            try {
                const pcCharIdx = await risuai.getCurrentCharacterIndex();
                const pcChatIdx = pcCharIdx >= 0 ? await risuai.getCurrentChatIndex() : -1;
                if (pcCharIdx >= 0 && pcChatIdx >= 0) {
                    const charObj = await risuai.getCharacterFromIndex(pcCharIdx).catch(() => null);
                    const chatObj = await risuai.getChatFromIndex(pcCharIdx, pcChatIdx).catch(() => null);
                    if (chatObj && Array.isArray(chatObj.message)) {
                        const persistInfo = await trackCharPersistence(pcCharIdx, pcChatIdx, chatObj, charObj);
                        queuePendingJournalCommit({
                            charIndex: pcCharIdx,
                            chatIndex: pcChatIdx,
                            chaId: persistInfo.chaId,
                            charName: persistInfo.charName,
                            persistedToDisk: persistInfo.persistedToDisk,
                            source: 'pc_chat_output',
                            chatObj,
                        });
                    }
                }
            } catch (_) {}
            lastSnapSig = '';
            lastCatalogSig = '';
            setTimeout(() => pollOnce(true), 250);
        };
        try {
            await risuai.addRisuChatListener('output', remoteChatOutputListener);
        } catch (_) {}
    
        if (cfg.enabled && cfg.token) {
            restartPolling();
        }
    
        return async () => {
            hostRpcSupported = false;
            rpcLoopNonce += 1;
            stopWalSettleWatcher();
            if (pollTimer) {
                clearInterval(pollTimer);
                pollTimer = null;
            }
            try { await risuai.removeRisuChatListener('output', remoteChatOutputListener); } catch (_) {}
        };
    }

    let stopRemoteBridge = null;
    try {
        stopRemoteBridge = await initIntegratedRemoteBridge();
    } catch (e) {
        console.warn('[RisuMote] Remote bridge init error:', e);
    }

    await risuai.onUnload(async () => {
        if (typeof stopRemoteBridge === 'function') await stopRemoteBridge();
    });

    console.log(`[RisuMote] v${RISUMOTE_VERSION} initialized`);
})();
