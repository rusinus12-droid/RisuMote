//@name risumote
//@display-name RisuMote
//@api 3.0
//@version 2.0.0
//@update-url https://raw.githubusercontent.com/rusinus12-droid/RisuMote/refs/heads/main/risumote.js

// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt

(async function risumotePluginMain() {
    // Kept in sync with //@version by tools/release_version.cjs
    const RISUMOTE_VERSION = '2.0.0';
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

