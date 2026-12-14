// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
  // ---------- Segment translation ----------
  // The original message is never modified. Each visible text node of the rendered body (including bot
  // regex-UI markup and the HUD) is translated 1:1 and swapped in place, so layout and assets survive.
  // Translations live in the relay's persistent store under a content key (target language + source
  // segments): stable across refresh/devices, immune to index shifts, and stale-proof on edit/reroll.
  const TR_SKIP_TAGS = new Set(['STYLE', 'SCRIPT', 'NOSCRIPT', 'TEMPLATE', 'SVG', 'TEXTAREA']);
  const TR_LETTER_RE = /\p{L}/u;
  const trInfoCache = new Map();
  const trSourceByKey = new Map();
  const trMissing = new Set();
  const trFailed = new Set();
  const trLookupQueue = new Set();
  const trLookupInflight = new Set();
  let trLookupTimer = null;
  let trStateVer = 0;
  function trTargetLang() {
    return String((routerCfg && routerCfg.translator && routerCfg.translator.targetLang) || 'Korean');
  }
  function trHashAlt(s) {
    let h = 5381;
    for (let i = 0; i < s.length; i++) h = Math.imul(h, 33) ^ s.charCodeAt(i);
    return (h >>> 0).toString(36);
  }
  function trContentKey(lang, segments) {
    const s = lang + '\u0002' + segments.join('\u0001');
    return 't1_' + hashStr(s) + trHashAlt(s) + s.length.toString(36);
  }
  function parseTrHtml(html) {
    const tpl = document.createElement('template');
    tpl.innerHTML = String(html || '');
    return tpl;
  }
  function collectTrTextNodes(root) {
    const out = [];
    const walker = document.createTreeWalker(root, NodeFilter.SHOW_TEXT);
    let n;
    while ((n = walker.nextNode())) {
      const v = n.nodeValue;
      if (!v || !TR_LETTER_RE.test(v)) continue;
      let p = n.parentNode;
      let skip = false;
      while (p && p !== root) {
        if (p.nodeType === 1 && TR_SKIP_TAGS.has(String(p.nodeName).toUpperCase())) { skip = true; break; }
        p = p.parentNode;
      }
      if (!skip) out.push(n);
    }
    return out;
  }
  function getTrInfo(bodyHtml) {
    const lang = trTargetLang();
    const html = String(bodyHtml || '');
    const ck = lang + '|' + html.length + '|' + hashStr(html) + trHashAlt(html);
    let info = trInfoCache.get(ck);
    if (!info) {
      info = { key: '', segments: [] };
      try {
        const segments = collectTrTextNodes(parseTrHtml(html).content).map((node) => node.nodeValue);
        if (segments.length) info = { key: trContentKey(lang, segments), segments };
      } catch (_) {}
      if (trInfoCache.size > 300) trInfoCache.clear();
      trInfoCache.set(ck, info);
    }
    if (info.key) {
      if (trSourceByKey.size > 600) trSourceByKey.clear();
      trSourceByKey.set(info.key, info.segments);
    }
    return info;
  }
  function applyTrSegments(bodyHtml, translated) {
    try {
      const tpl = parseTrHtml(bodyHtml);
      const nodes = collectTrTextNodes(tpl.content);
      if (!Array.isArray(translated) || nodes.length !== translated.length) return null;
      nodes.forEach((node, i) => {
        const v = node.nodeValue || '';
        const lead = (v.match(/^\s*/) || [''])[0];
        const trail = (v.match(/\s*$/) || [''])[0];
        const t = String(translated[i] ?? '').trim();
        node.nodeValue = t ? lead + t + trail : v;
      });
      return tpl.innerHTML;
    } catch (_) {
      return null;
    }
  }
  // state: none (no translation yet) | pending | available (stored, original shown) | shown (translation shown)
  function resolveTrView(bodyHtml) {
    const info = getTrInfo(bodyHtml);
    if (!info.key) return { key: '', state: 'none', html: bodyHtml };
    const segs = localTranslations.get(info.key);
    if (segs === undefined && !trMissing.has(info.key) && !trLookupInflight.has(info.key)) queueTrLookup(info.key);
    if (segs === 'pending') return { key: info.key, state: 'pending', html: bodyHtml };
    if (!Array.isArray(segs)) return { key: info.key, state: 'none', html: bodyHtml };
    const flipped = shownTranslations.has(info.key);
    const wantTr = uiPref.alwaysTranslated ? !flipped : flipped;
    if (!wantTr) return { key: info.key, state: 'available', html: bodyHtml };
    const translatedHtml = applyTrSegments(bodyHtml, segs);
    return translatedHtml
      ? { key: info.key, state: 'shown', html: translatedHtml }
      : { key: info.key, state: 'available', html: bodyHtml };
  }
  function queueTrLookup(key) {
    if (!key || trLookupQueue.has(key)) return;
    trLookupQueue.add(key);
    if (!trLookupTimer) trLookupTimer = setTimeout(flushTrLookup, 120);
  }
  async function flushTrLookup() {
    trLookupTimer = null;
    const keys = Array.from(trLookupQueue).slice(0, 200);
    if (!keys.length) return;
    keys.forEach((k) => { trLookupQueue.delete(k); trLookupInflight.add(k); });
    let foundAny = false;
    let missingAdded = false;
    try {
      const r = await api('/api/translations/lookup', { method: 'POST', body: JSON.stringify({ keys }) });
      const found = (r && r.found) || {};
      for (const k of keys) {
        if (Array.isArray(found[k])) {
          if (!Array.isArray(localTranslations.get(k))) { localTranslations.set(k, found[k]); foundAny = true; }
        } else if (localTranslations.get(k) === undefined) {
          trMissing.add(k);
          missingAdded = true;
        }
      }
    } catch (_) {
      // Lookup failed (offline/auth); keys stay unknown and are retried on a later render.
    } finally {
      keys.forEach((k) => trLookupInflight.delete(k));
    }
    const autoTrOn = Boolean(routerCfg && routerCfg.translator && routerCfg.translator.autoTranslateOutput);
    if (foundAny || (missingAdded && autoTrOn)) {
      trStateVer += 1;
      renderChat();
    }
    if (trLookupQueue.size && !trLookupTimer) trLookupTimer = setTimeout(flushTrLookup, 120);
  }
  async function requestTranslation(key, { reveal = false, silent = false } = {}) {
    const segments = trSourceByKey.get(key);
    if (!key || !segments || localTranslations.get(key) === 'pending') return;
    localTranslations.set(key, 'pending');
    trStateVer += 1;
    renderChat();
    try {
      const r = await api('/api/translations/segments', { method: 'POST', body: JSON.stringify({ key, segments }) });
      if (r && Array.isArray(r.segments) && r.segments.length === segments.length) {
        localTranslations.set(key, r.segments);
        trMissing.delete(key);
        trFailed.delete(key);
        if (reveal) {
          if (uiPref.alwaysTranslated) shownTranslations.delete(key);
          else shownTranslations.add(key);
        }
      } else {
        localTranslations.delete(key);
        trFailed.add(key);
        if (!silent) toast('번역 실패: 응답 형식 오류');
      }
    } catch (e) {
      localTranslations.delete(key);
      trFailed.add(key);
      if (!silent) toast('번역 실패: ' + (e && e.message ? e.message : String(e)));
    }
    trStateVer += 1;
    renderChat();
  }
  // Auto-translate only the newest bot reply (never the whole history), once its store lookup came back empty.
  function maybeAutoTranslate(trView, eligible) {
    if (!eligible || !trView || !trView.key || trView.state !== 'none') return;
    if (!trMissing.has(trView.key) || trFailed.has(trView.key)) return;
    const key = trView.key;
    setTimeout(() => { requestTranslation(key, { reveal: true, silent: true }); }, 0);
  }

  function esc(s) {
    return String(s || '')
      .replace(/&/g,'&amp;')
      .replace(/</g,'&lt;')
      .replace(/>/g,'&gt;')
      .replace(/"/g,'&quot;')
      .replace(/'/g,'&#39;');
  }

  function safeImgSrc(u) {
    const raw = String(u || '').trim();
    if (/^(?:data:image\/[a-z0-9.+-]+;base64,|https?:\/\/|\/api\/asset\/[a-f0-9]{16,64}$)/i.test(raw)) return raw;
    return '';
  }

  function stripImgTokens(t) {
    return String(t || '').replace(/\[\[RSIMG:\d+\]\]/g, '').replace(/\n{3,}/g, '\n\n').trim();
  }

  function resolveAssetTokens(str, assetMap) {
    const map = assetMap || {};
    return String(str || '').replace(/\[\[RSASSET:([a-zA-Z0-9_-]+)\]\]/g, (_, id) => {
      return map[id] ? safeImgSrc(map[id]) : '';
    });
  }

  function sanitizeBotCss(css) {
    return String(css || '')
      .replace(/expression\s*\(/gi, 'blocked(')
      .replace(/javascript\s*:/gi, 'blocked:')
      .replace(/vbscript\s*:/gi, 'blocked:')
      .replace(/-moz-binding\s*:/gi, 'blocked:')
      .replace(/@import\s+(?!(?:url\(\s*)?["']?https:\/\/)[^;]*;?/gi, '/* @import */ ')
      .replace(/<\s*\/\s*style[^>]*>?/gi, '/* blocked */')
      .replace(/<\/style/gi, '/* blocked */');
  }

  function splitCssSelectors(selText) {
    const out = [];
    let start = 0;
    let pDepth = 0;
    let bDepth = 0;
    let quote = '';
    for (let i = 0; i < selText.length; i++) {
      const c = selText[i];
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
        out.push(selText.slice(start, i));
        start = i + 1;
      }
    }
    out.push(selText.slice(start));
    return out;
  }

  const UNSAFE_ROOT_CSS_PROPS = new Set([
    'position', 'inset', 'top', 'right', 'bottom', 'left', 'z-index',
    'display', 'width', 'height', 'min-width', 'min-height', 'max-width', 'max-height',
    'overflow', 'overflow-x', 'overflow-y', 'visibility', 'pointer-events',
    'contain', 'isolation', 'transform'
  ]);

  function stripUnsafeRootDecls(declBody) {
    const parts = [];
    let start = 0;
    let pDepth = 0;
    let quote = '';
    const text = String(declBody || '');
    for (let i = 0; i <= text.length; i++) {
      const c = i < text.length ? text[i] : ';';
      if (i < text.length) {
        if (quote) {
          if (c === '\\') { i++; continue; }
          if (c === quote) quote = '';
          continue;
        }
        if (c === '"' || c === "'") { quote = c; continue; }
        if (c === '(') { pDepth++; continue; }
        if (c === ')' && pDepth > 0) { pDepth--; continue; }
        if (c !== ';' || pDepth > 0) continue;
      }
      const decl = text.slice(start, i).trim();
      start = i + 1;
      if (!decl) continue;
      const colon = decl.indexOf(':');
      if (colon <= 0) { parts.push(decl); continue; }
      const prop = decl.slice(0, colon).trim().toLowerCase();
      if (prop.startsWith('--') || !UNSAFE_ROOT_CSS_PROPS.has(prop)) {
        parts.push(decl);
      }
    }
    return parts.join('; ');
  }

  function extractCustomPropDecls(declBody) {
    const parts = [];
    let start = 0;
    let pDepth = 0;
    let quote = '';
    const text = String(declBody || '');
    for (let i = 0; i <= text.length; i++) {
      const c = i < text.length ? text[i] : ';';
      if (i < text.length) {
        if (quote) {
          if (c === '\\') { i++; continue; }
          if (c === quote) quote = '';
          continue;
        }
        if (c === '"' || c === "'") { quote = c; continue; }
        if (c === '(') { pDepth++; continue; }
        if (c === ')' && pDepth > 0) { pDepth--; continue; }
        if (c !== ';' || pDepth > 0) continue;
      }
      const decl = text.slice(start, i).trim();
      start = i + 1;
      if (!decl) continue;
      const colon = decl.indexOf(':');
      if (colon <= 0) continue;
      const prop = decl.slice(0, colon).trim().toLowerCase();
      if (prop.startsWith('--')) {
        parts.push(decl);
      }
    }
    return parts.join('; ');
  }

  function expandRisuPrefixSelectors(sels) {
    const out = [];
    const seen = new Set();
    const pushUnique = (sel) => {
      if (sel && !seen.has(sel)) {
        seen.add(sel);
        out.push(sel);
      }
    };
    for (const sel of sels) {
      pushUnique(sel);
      if (sel.includes('x-risu-')) {
        const unprefixed = sel
          .replace(/\.x-risu-(?=[a-zA-Z0-9_-])/g, '.')
          .replace(/(\[class[^\]]*["']?)x-risu-/g, '$1');
        pushUnique(unprefixed);
      }
    }
    return out;
  }

  function stripCssNegationPseudo(sel) {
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

  function hasPositivePluginSelector(sel) {
    return /[.#\[]/.test(stripCssNegationPseudo(sel));
  }

  const PLUGIN_SURFACE_HOST_SEG_RE = /^(?:html|body|:root|\.(?:default-chat-screen|chat-message-container|risu-chat|chattext|chat-width|prose|prose-invert))(?::(?!:)[a-zA-Z-]+(?:\([^)]*\))?)*(?=$|[\s>+~]|::)/i;

  function rewritePluginSurfaceSelector(rawSel, scopeSel) {
    const s = String(rawSel || '').trim();
    if (!s) return null;
    if (s.indexOf(scopeSel) === 0 || s.indexOf('#bookBotOverlay') === 0) return s;
    let cur = s;
    let strippedHostShell = false;
    let lastComb = '';
    while (cur) {
      const m = cur.match(PLUGIN_SURFACE_HOST_SEG_RE);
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
    if (!cur || cur.startsWith('::')) return null;
    if (strippedHostShell && lastComb === '>') {
      const firstCompound = cur.split(/[\s>+~]/)[0] || '';
      if (!hasPositivePluginSelector(firstCompound)) return null;
    }
    if (!hasPositivePluginSelector(cur)) return null;
    return scopeSel + ' ' + cur;
  }

  function scopeBotCss(css, scopeSel = '.rs-bot-html', opts = null) {
    const clean = String(css || '').replace(/\/\*[\s\S]*?\*\//g, '');
    const isPluginSurface = Boolean(opts && opts.pluginSurface);
    const isPluginWidget = Boolean(opts && opts.pluginWidget);
    let out = '';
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
        if (stmt) out += stmt + '\n';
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
          out += header + '{' + body + '}\n';
        } else if (/^@(?:media|supports|layer|container|document)\b/i.test(header)) {
          const inner = scopeBotCss(body, scopeSel, opts);
          if (inner.trim()) out += header + '{\n' + inner + '}\n';
        } else if (header.startsWith('@')) {
          out += header + '{' + body + '}\n';
        } else {
          const bareRootSels = [];
          const bareDocSels = [];
          const normalSels = [];
          for (const rawSel of splitCssSelectors(header)) {
            const s = rawSel.trim();
            if (!s) continue;
            if (isPluginSurface) {
              const rewritten = rewritePluginSurfaceSelector(s, scopeSel);
              if (rewritten) normalSels.push(rewritten);
              continue;
            }
            if (s.indexOf(scopeSel) === 0 || s.indexOf('#botBgHost') === 0 || s.indexOf('#bookBotOverlay') === 0) {
              normalSels.push(s);
            } else if (/^:root(?=[.#:\[]|$)/i.test(s)) {
              bareRootSels.push(s.replace(/^:root/i, scopeSel));
            } else if (/^(?:html(?:\s*>?\s*body)?|body)(?=[.#:\[]|$)/i.test(s)) {
              if (!isPluginWidget) {
                bareDocSels.push(s.replace(/^(?:html(?:\s*>?\s*body)?|body)/i, '#botBgHost'));
              }
            } else if (/^(?:html|body|:root)(?=[\s.:#[>+~]|$)/i.test(s)) {
              normalSels.push(s.replace(/^(?:html|body|:root)/i, scopeSel));
            } else if (/^\.(?:chattext|risu-chat|default-chat-screen|chat-width|prose|prose-invert)(?=[\s.:#[>+~]|$)/i.test(s)) {
              normalSels.push(s.replace(/^\.(?:chattext|risu-chat|default-chat-screen|chat-width|prose|prose-invert)/i, scopeSel));
              normalSels.push(scopeSel + ' ' + s);
            } else {
              normalSels.push(scopeSel + ' ' + s);
            }
          }
          if (bareRootSels.length) {
            const safeBody = stripUnsafeRootDecls(body);
            if (safeBody) out += bareRootSels.join(', ') + '{' + safeBody + '}\n';
          }
          if (bareDocSels.length) {
            const safeBody = stripUnsafeRootDecls(body);
            if (safeBody) {
              out += bareDocSels.join(', ') + '{' + safeBody + '}\n';
              const customProps = extractCustomPropDecls(safeBody);
              if (customProps) out += scopeSel + '{' + customProps + '}\n';
            }
          }
          if (normalSels.length) {
            out += expandRisuPrefixSelectors(normalSels).join(', ') + '{' + body + '}\n';
          }
        }
      }
    }
    return out;
  }

  const botScopedCssCache = new Map();
  function getCachedScopedBotCss(rawCss, scopeSel = '.rs-bot-html') {
    const raw = String(rawCss || '');
    if (!raw.trim()) return '';
    const key = scopeSel + ':' + raw.length + ':' + hashStr(raw);
    const hit = botScopedCssCache.get(key);
    if (hit !== undefined) return hit;
    const scoped = scopeBotCss(sanitizeBotCss(raw), scopeSel);
    if (botScopedCssCache.size >= 128) {
      const firstKey = botScopedCssCache.keys().next().value;
      if (firstKey !== undefined) botScopedCssCache.delete(firstKey);
    }
    botScopedCssCache.set(key, scoped);
    return scoped;
  }

  function sanitizeBotNode(node, scopeSel = '.rs-bot-html', allowForms = false, collectedStyles = null) {
    const kids = Array.from(node.childNodes || []);
    for (const ch of kids) {
      if (ch.nodeType === 8) {
        node.removeChild(ch);
        continue;
      }
      if (ch.nodeType !== 1) continue;
      const tag = (ch.tagName || '').toLowerCase();
      if (tag === 'script' || tag === 'iframe' || tag === 'object' || tag === 'embed' || tag === 'applet' || tag === 'base' || tag === 'meta' || tag === 'link' || (tag === 'form' && !allowForms && !ch.hasAttribute('risu-form')) || (scopeSel === '.rs-bot-html' && (tag === 'thinking' || tag === 'thoughts' || tag === 'thought' || tag === 'think' || tag === 'reasoning'))) {
        node.removeChild(ch);
        continue;
      }
      if (tag === 'form') {
        ch.removeAttribute('action');
        ch.removeAttribute('method');
        ch.removeAttribute('target');
        ch.removeAttribute('enctype');
      }
      if (tag === 'style') {
        const scoped = getCachedScopedBotCss(ch.textContent || '', scopeSel);
        if (collectedStyles && typeof collectedStyles.set === 'function') {
          if (scoped.trim()) {
            collectedStyles.set(hashStr(scoped), scoped);
          }
          node.removeChild(ch);
        } else {
          ch.textContent = scoped;
        }
        continue;
      }
      const attrs = Array.from(ch.attributes || []);
      for (const a of attrs) {
        const name = a.name.toLowerCase();
        const val = String(a.value || '').trim();
        if (name.startsWith('on')) {
          ch.removeAttribute(a.name);
          continue;
        }
        if ((name === 'src' || name === 'href' || name === 'xlink:href' || name === 'poster' || name === 'background' || name === 'formaction') && /^(?:javascript|vbscript):/i.test(val)) {
          ch.removeAttribute(a.name);
          continue;
        }
        if (name === 'src' && tag === 'img' && val && !safeImgSrc(val)) {
          ch.removeAttribute('src');
          continue;
        }
        if (name === 'style') {
          ch.setAttribute('style', sanitizeBotCss(val));
          if ((scopeSel === '.rs-bot-html' || scopeSel === '.rs-am-footer-host') && /url\(\s*["']?(?:\/api\/asset\/|data:image\/|https?:\/\/|blob:)/i.test(val)) {
            ch.setAttribute('data-rs-bg-img', '1');
          }
        }
      }
      if (tag === 'img') {
        if (!ch.getAttribute('loading')) ch.setAttribute('loading', 'lazy');
        if (!ch.getAttribute('decoding')) ch.setAttribute('decoding', 'async');
      }
      if (scopeSel === '.rs-bot-html' && ch.classList && ch.classList.length > 0 && typeof ch.classList.add === 'function') {
        const origClasses = Array.from(ch.classList);
        for (const cls of origClasses) {
          if (cls && !/^(?:x-risu-|rs-|leave-|msg-|risu-)/.test(cls)) {
            const prefixed = 'x-risu-' + cls;
            if (!ch.classList.contains(prefixed)) ch.classList.add(prefixed);
          }
        }
      }
      sanitizeBotNode(ch, scopeSel, allowForms, collectedStyles);
    }
  }

  function sanitizePluginWidgetHtml(rawHtml, scopeSel, assetMap) {
    const withAssets = resolveAssetTokens(rawHtml || '', assetMap);
    if (!withAssets) return '';
    try {
      const parser = new DOMParser();
      const doc = parser.parseFromString('<div id="__rs_root">' + withAssets + '</div>', 'text/html');
      const root = doc.getElementById('__rs_root');
      if (!root) return esc(withAssets);
      sanitizeBotNode(root, scopeSel, true);
      return root.innerHTML;
    } catch (_) {
      return esc(withAssets);
    }
  }

  function appendFormattedInlineMd(doc, parent, lineStr) {
    const tokenRe = /\x60([^\x60\n]+)\x60|\*\*([^\n]+?)\*\*|~~([^\n]+?)~~|\*([^\s*][^\n]*?[^\s*]|[^\s*])\*/g;
    let cursor = 0;
    let m;
    while ((m = tokenRe.exec(lineStr)) !== null) {
      if (m.index > cursor) {
        parent.appendChild(doc.createTextNode(lineStr.slice(cursor, m.index)));
      }
      if (m[1] !== undefined) {
        const el = doc.createElement('code');
        el.textContent = m[1];
        parent.appendChild(el);
      } else if (m[2] !== undefined) {
        const el = doc.createElement('strong');
        el.textContent = m[2];
        parent.appendChild(el);
      } else if (m[3] !== undefined) {
        const el = doc.createElement('del');
        el.textContent = m[3];
        parent.appendChild(el);
      } else if (m[4] !== undefined) {
        const el = doc.createElement('em');
        el.textContent = m[4];
        parent.appendChild(el);
      }
      cursor = m.index + m[0].length;
    }
    if (cursor < lineStr.length) {
      parent.appendChild(doc.createTextNode(lineStr.slice(cursor)));
    }
  }

  function appendMdProseSegment(doc, parent, collapsed) {
    const lines = collapsed.split('\n');
    let textBuf = [];
    const flushBuf = () => {
      if (!textBuf.length) return;
      const chunk = textBuf.join('\n');
      textBuf = [];
      if (!/\S/.test(chunk) && chunk === '\n') {
        parent.appendChild(doc.createTextNode(chunk));
        return;
      }
      const sp = doc.createElement('span');
      sp.className = 'rs-prose-seg';
      if (/[*\x60~]/.test(chunk)) {
        appendFormattedInlineMd(doc, sp, chunk);
      } else {
        sp.textContent = chunk;
      }
      parent.appendChild(sp);
    };
    for (let li = 0; li < lines.length; li += 1) {
      const ln = lines[li];
      if (/^[ \t]*(?:---+|\*\*\*+|___+)[ \t]*$/.test(ln)) {
        flushBuf();
        const hr = doc.createElement('hr');
        hr.className = 'rs-md-hr';
        parent.appendChild(hr);
      } else {
        textBuf.push(ln);
      }
    }
    flushBuf();
  }

  function stripThoughtBlocksFromDisplay(str) {
    const input = String(str || '');
    if (!input.includes('<')) return input;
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
      const tokRe = new RegExp('<(\\/)?' + tag + '\\b([^>]*)>', 'gi');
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
      let closeEnd = input.length;
      for (let ti = 0; ti < tokens.length; ti++) {
        const tok = tokens[ti];
        if (tok.isClose) {
          depth -= 1;
          if (depth === 0) {
            closeEnd = tok.end;
            while (ti + 1 < tokens.length && tokens[ti + 1].isClose) {
              ti += 1;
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
      spans.push([openStart, outerEnd]);
      cursor = Math.max(outerEnd, openEnd);
    }
    let pass1 = '';
    let last = 0;
    for (const [s, e] of spans) {
      if (s < last) continue;
      pass1 += input.slice(last, s);
      last = e;
    }
    pass1 += input.slice(last);
    const closeRe = /<\/(thinking|thoughts?|think|reasoning)\s*>/gi;
    let lastCloseEnd = -1;
    let cm;
    while ((cm = closeRe.exec(pass1)) !== null) {
      lastCloseEnd = closeRe.lastIndex;
    }
    if (lastCloseEnd >= 0) {
      while (lastCloseEnd < pass1.length && /\s/.test(pass1[lastCloseEnd])) lastCloseEnd++;
      return pass1.slice(lastCloseEnd);
    }
    return pass1;
  }

  function renderBotRichHtml(rawHtml, assetMap, collectedStyles = null) {
    const noThoughtHtml = stripThoughtBlocksFromDisplay(rawHtml || '');
    const cleanedHtml = noThoughtHtml.replace(/(?:\x60{3}[a-z0-9_-]*\s*)?<!--\s*ARAYA_PKT\b[\s\S]*?(?:-->|$)(?:\s*\x60{3})?/gi, '').trimEnd();
    const withAssets = resolveAssetTokens(cleanedHtml, assetMap);
    if (!withAssets) return '';
    try {
      const parser = new DOMParser();
      const doc = parser.parseFromString('<div id="__rs_root">' + withAssets + '</div>', 'text/html');
      const root = doc.getElementById('__rs_root');
      if (!root) return esc(withAssets);
      sanitizeBotNode(root, '.rs-bot-html', false, collectedStyles);
      for (const ch of Array.from(root.childNodes)) {
        if (ch.nodeType === 3) {
          const collapsed = (ch.textContent || '')
            .replace(/(?:[ \t]*\r?\n){3,}/g, '\n\n')
            .replace(/^(?:[ \t]*\r?\n){2,}/, '\n')
            .replace(/(?:\r?\n[ \t]*){2,}$/, '\n');
          if (/\S/.test(collapsed)) {
            const frag = doc.createDocumentFragment();
            appendMdProseSegment(doc, frag, collapsed);
            root.replaceChild(frag, ch);
          } else {
            root.removeChild(ch);
          }
        }
      }
      return root.innerHTML;
    } catch (_) {
      return esc(withAssets);
    }
  }

  const BOT_FIXED_CLASS_SEL = '[class*="buttons-container" i], [class*="side-panel" i], [class*="floating-menu" i], [class*="floating-btn" i], [class*="floating-bar" i], [class*="menu-btn" i], [class*="menu-toggle" i], [class*="hud-btn" i], [class*="hud-toggle" i], [class*="fixed-menu" i], [class*="bot-menu" i], .floating';

  function hasInteractiveDescendantOrSelf(node) {
    if (!node || node.nodeType !== 1) return false;
    const tag = (node.tagName || '').toLowerCase();
    if (tag === 'button' || tag === 'a' || tag === 'input' || tag === 'select' || tag === 'textarea' || tag === 'label' || tag === 'details' || tag === 'summary') return true;
    if (typeof node.getAttribute === 'function') {
      if (node.getAttribute('risu-trigger') || node.getAttribute('risu-btn') || node.getAttribute('onclick') || node.getAttribute('role') === 'button') return true;
    }
    for (const ch of Array.from(node.children || [])) {
      if (hasInteractiveDescendantOrSelf(ch)) return true;
    }
    return false;
  }

  function isPassiveFullViewportBg(el) {
    if (!el || el.nodeType !== 1) return true;
    if (hasInteractiveDescendantOrSelf(el)) return false;
    return (el.textContent || '').trim().length === 0;
  }

  function extractFixedMenuSelectorsFromStyles(container, extraStyleContainer = null) {
    const matched = new Set();
    if (!container || typeof container.querySelectorAll !== 'function') return matched;
    const styleNodes = [];
    const seenSt = new Set();
    const chatStyleHost = (typeof document !== 'undefined' && typeof document.getElementById === 'function')
      ? document.getElementById('chatBotStyleHost')
      : null;
    for (const root of [container, extraStyleContainer, chatStyleHost]) {
      if (!root || typeof root.querySelectorAll !== 'function') continue;
      for (const st of Array.from(root.querySelectorAll('style') || [])) {
        if (st && !seenSt.has(st)) {
          seenSt.add(st);
          styleNodes.push(st);
        }
      }
    }
    if (!styleNodes.length) return matched;
    const ruleRe = /([^{}]+)\{([^{}]*)\}/g;
    for (const st of styleNodes) {
      const css = String((st && st.textContent) || '').replace(/\/\*[\s\S]*?\*\//g, '');
      let m;
      ruleRe.lastIndex = 0;
      while ((m = ruleRe.exec(css)) !== null) {
        const rawHdr = String(m[1] || '').trim();
        const decls = String(m[2] || '');
        if (!rawHdr || rawHdr.startsWith('@')) continue;
        if (!/position\s*:\s*fixed/i.test(decls)) continue;
        const zMatch = decls.match(/z-index\s*:\s*(-?\d+)/i);
        const zVal = zMatch ? Number(zMatch[1]) : 0;
        if (zVal < 0 && /pointer-events\s*:\s*none/i.test(decls)) continue;
        for (const rawPart of rawHdr.split(',')) {
          let sel = rawPart.trim()
            .replace(/^(?:\.rs-bot-html|#botBgHost|#bookBotOverlay)\s+/i, '')
            .replace(/:+(?:checked|hover|focus|focus-within|focus-visible|active|visited|before|after)\b/gi, '')
            .trim();
          if (!sel || sel === '*' || /^(?:html|body|:root)(?:[\s.:#[>+~]|$)/i.test(sel)) continue;
          try {
            const hits = container.querySelectorAll(sel);
            for (const el of Array.from(hits || [])) {
              if (!isPassiveFullViewportBg(el)) matched.add(el);
            }
          } catch (_) {}
        }
      }
    }
    return matched;
  }

  function isSelfContainedFixedUiWrapper(el, styleFixedSet = null) {
    if (!el || el.nodeType !== 1) return false;
    const tag = (el.tagName || '').toLowerCase();
    if (!['div', 'section', 'aside', 'nav'].includes(tag)) return false;
    for (const ch of Array.from(el.childNodes || [])) {
      if (ch.nodeType === 3 && /\S/.test(ch.textContent || '')) return false;
    }
    const kids = Array.from(el.children || []);
    if (!kids.length) return false;
    let hasFixedCtrl = false;
    for (const ch of kids) {
      const chTag = (ch.tagName || '').toLowerCase();
      const chCls = typeof ch.className === 'string' ? ch.className : '';
      if (chTag === 'style') continue;
      if (chTag === 'input' && (ch.type === 'checkbox' || ch.type === 'radio')) continue;
      if (isBotFixedMenuElement(ch, styleFixedSet)) { hasFixedCtrl = true; continue; }
      if (/backdrop|overlay|panel|drawer|modal|sheet/i.test(chCls) || (styleFixedSet && styleFixedSet.has(ch))) continue;
      return false;
    }
    return hasFixedCtrl;
  }

  function isFixedBackdropOverlay(el) {
    if (!el || el.nodeType !== 1) return false;
    const cls = typeof el.className === 'string' ? el.className : '';
    if (!/overlay/i.test(cls)) return false;
    const stAttr = el.getAttribute('style') || '';
    if (/position\s*:\s*fixed/i.test(stAttr)) return true;
    const parent = el.parentElement;
    return Boolean(parent && parent.querySelector && parent.querySelector('[class*="buttons-container" i], [class*="side-panel" i]'));
  }

  function isBotFixedMenuElement(el, styleFixedSet = null) {
    if (!el || el.nodeType !== 1) return false;
    const tag = (el.tagName || '').toLowerCase();
    if (!['div', 'nav', 'aside', 'section', 'label', 'button', 'a', 'details', 'header', 'footer', 'span'].includes(tag)) return false;
    const cls = typeof el.className === 'string' ? el.className : '';
    if (/(?:buttons-container|side-panel|floating-menu|floating-btn|floating-bar|menu-btn|menu-toggle|hud-btn|hud-toggle|fixed-menu|bot-menu)/i.test(cls) || /(?:^|\s)floating(?:\s|$)/i.test(cls)) return true;
    if (isFixedBackdropOverlay(el)) return true;
    const stAttr = el.getAttribute('style') || '';
    if (/position\s*:\s*fixed/i.test(stAttr) && !isPassiveFullViewportBg(el)) return true;
    if (styleFixedSet && styleFixedSet.has(el)) return true;
    return false;
  }

  function stripBotFixedMenuNodes(container, extraStyleRoot = null) {
    if (!container) return;
    const bgRoot = extraStyleRoot || (typeof document !== 'undefined' ? document.getElementById('botBgHost') : null);
    const styleFixedSet = extractFixedMenuSelectorsFromStyles(container, bgRoot === container ? null : bgRoot);
    const affectedParents = new Set();
    const recordAndRemove = (n) => {
      if (!n) return;
      if (n.parentElement) affectedParents.add(n.parentElement);
      n.remove();
    };
    for (const ch of Array.from(container.children || [])) {
      if (isSelfContainedFixedUiWrapper(ch, styleFixedSet)) recordAndRemove(ch);
    }
    container.querySelectorAll(BOT_FIXED_CLASS_SEL).forEach(recordAndRemove);
    container.querySelectorAll('div[style], nav[style], aside[style], section[style], label[style], button[style], a[style]').forEach((n) => {
      if (/position\s*:\s*fixed/i.test(n.getAttribute('style') || '') && !isPassiveFullViewportBg(n)) recordAndRemove(n);
    });
    for (const el of styleFixedSet) {
      if (el && el.parentElement) recordAndRemove(el);
    }
    for (const parent of affectedParents) {
      if (!parent || !parent.children) continue;
      for (const ch of Array.from(parent.children)) {
        const tag = (ch.tagName || '').toLowerCase();
        const cls = typeof ch.className === 'string' ? ch.className : '';
        if (tag === 'input' && (ch.type === 'checkbox' || ch.type === 'radio')) {
          ch.remove();
        } else if (/(?:overlay|backdrop|drawer|panel|modal|sheet|popup|dialog)/i.test(cls)) {
          ch.remove();
        }
      }
    }
  }

  function containerHasBotFixedMenu(container, extraStyleRoot = null) {
    if (!container) return false;
    if (container.querySelector(BOT_FIXED_CLASS_SEL)) return true;
    let hasFixed = false;
    container.querySelectorAll('div[style], nav[style], aside[style], section[style], label[style], button[style], a[style]').forEach((n) => {
      if (/position\s*:\s*fixed/i.test(n.getAttribute('style') || '') && !isPassiveFullViewportBg(n)) hasFixed = true;
    });
    if (hasFixed) return true;
    const bgRoot = extraStyleRoot || (typeof document !== 'undefined' ? document.getElementById('botBgHost') : null);
    const styleFixedSet = extractFixedMenuSelectorsFromStyles(container, bgRoot === container ? null : bgRoot);
    if (styleFixedSet.size > 0) return true;
    for (const ch of Array.from(container.children || [])) {
      if (isBotFixedMenuElement(ch, styleFixedSet)) return true;
    }
    return false;
  }

  let lastBgFastKey = '';
  function syncBotBackground(bgHtml, assetMap, snapVer) {
    const host = document.getElementById('botBgHost');
    if (!host) return;
    const fastKey = (typeof snapVer === 'number') ? (snapVer + ':' + (uiPref.richHtml ? 1 : 0)) : '';
    if (lastBgHtmlSig && fastKey && fastKey === lastBgFastKey) return;
    const raw = uiPref.richHtml ? String(bgHtml || '') : '';
    const sig = raw ? (hashStr(raw) + ':' + hashStr(JSON.stringify(assetMap || {}))) : '';
    if (sig !== lastBgHtmlSig) {
      lastBgHtmlSig = sig;
      host.innerHTML = raw ? renderBotRichHtml(raw, assetMap) : '';
      stripBotFixedMenuNodes(host);
    }
    if (fastKey) lastBgFastKey = fastKey;
  }

  let activeModalKeyHandler = null;
  function closeTriggerModal() {
    if (activeModalKeyHandler) {
      document.removeEventListener('keydown', activeModalKeyHandler);
      activeModalKeyHandler = null;
    }
    const m = document.getElementById('triggerModal');
    if (m) {
      m.style.display = 'none';
      m.innerHTML = '';
    }
  }

  function showTriggerModal(ev) {
    const modal = document.getElementById('triggerModal');
    if (!modal || !ev) return;

    if (ev.kind === 'notice' || ev.kind === 'alert_error') {
      const queue = Array.isArray(ev.notices) && ev.notices.length
        ? ev.notices
        : [{ title: ev.title || '', message: ev.message || '', isError: ev.kind === 'alert_error' }];
      let idx = 0;

      const advance = () => {
        idx += 1;
        if (idx < queue.length) {
          renderNotice();
          return;
        }
        closeTriggerModal();
        if (ev.source === 'pc_alert') {
          api('/api/command', { method: 'POST', body: JSON.stringify({ type: 'dismiss_pc_alert', payload: { eventId: ev.id || '' } }) }).catch(() => {});
        } else {
          api('/api/command', { method: 'POST', body: JSON.stringify({ type: 'ack_trigger_event', payload: { eventId: ev.id || '' } }) }).catch(() => {});
        }
      };

      const renderNotice = () => {
        const item = queue[idx] || {};
        const title = item.title || (item.isError ? 'Error' : '');
        modal.innerHTML =
          '<div class="trig-card trig-alert-card">' +
            (title ? '<h2 class="trig-title' + (item.isError ? ' err' : '') + '">' + esc(title) + '</h2>' : '') +
            '<div class="trig-msg">' + esc(item.message || '') + '</div>' +
            '<button class="btn sec trig-ok-btn" id="trigAlertOkBtn">OK</button>' +
          '</div>';
        modal.style.display = 'flex';
        const okBtn = document.getElementById('trigAlertOkBtn');
        if (okBtn) {
          okBtn.onclick = advance;
          setTimeout(() => { try { okBtn.focus(); } catch (_) {} }, 20);
        }
        modal.onclick = (e) => { if (e.target === modal) advance(); };
      };

      if (activeModalKeyHandler) document.removeEventListener('keydown', activeModalKeyHandler);
      activeModalKeyHandler = (e) => {
        if (e.key === 'Enter' || e.key === 'Escape') {
          e.preventDefault();
          advance();
        }
      };
      document.addEventListener('keydown', activeModalKeyHandler);
      renderNotice();
      return;
    }

    const baseAnswers = Array.isArray(ev.answersSoFar) ? ev.answersSoFar.slice() : [];
    const sendAnswer = async (ans) => {
      closeTriggerModal();
      try {
        const res = await api('/api/triggers/run', {
          method: 'POST',
          body: JSON.stringify({
            charIndex: ev.charIndex,
            chatIndex: ev.chatIndex,
            trigger: ev.trigger,
            promptAnswers: baseAnswers.concat([String(ans)]),
          }),
        });
        toast('적용 중...');
        if (res && res.pause) { showTriggerModal(res.pause); return; }
        if (res && res.triggerEvent && res.triggerEvent.id && res.triggerEvent.id !== lastHandledTriggerEventId) {
          lastHandledTriggerEventId = res.triggerEvent.id;
          if (res.triggerEvent.kind === 'notice' || res.triggerEvent.kind === 'alert_error') showTriggerModal(res.triggerEvent);
        }
        if (res && res.snapshot && lastState) {
          if (typeof res.snapshotVersion === 'number') knownSnapshotVer = res.snapshotVersion;
          applyState({ ...lastState, snapshot: res.snapshot, snapshotVersion: res.snapshotVersion ?? lastState.snapshotVersion });
        } else {
          setTimeout(pollState, 220);
        }
      } catch (err) {
        toast('적용 오류: ' + (err && err.message ? err.message : '실패'));
      }
    };

    if (ev.kind === 'prompt_select') {
      const opts = Array.isArray(ev.options) ? ev.options : [];
      modal.innerHTML =
        '<div class="trig-card">' +
          '<div class="trig-msg">' + esc(ev.message || '선택하세요') + '</div>' +
          '<div class="trig-opts">' +
            opts.map((opt, idx) => '<button class="btn sec trig-opt-btn" data-trig-opt="' + idx + '">' + esc(opt) + '</button>').join('') +
          '</div>' +
          '<div class="btn-row" style="margin-top:4px;"><button class="btn danger" id="trigCancelBtn" style="margin-left:auto;">취소</button></div>' +
        '</div>';
      modal.style.display = 'flex';
      modal.querySelectorAll('[data-trig-opt]').forEach((b) => {
        b.onclick = () => sendAnswer(b.getAttribute('data-trig-opt'));
      });
      document.getElementById('trigCancelBtn').onclick = closeTriggerModal;
      modal.onclick = (e) => { if (e.target === modal) closeTriggerModal(); };
      return;
    }

    if (ev.kind === 'prompt_input') {
      modal.innerHTML =
        '<div class="trig-card">' +
          '<div class="trig-msg">' + esc(ev.message || '값을 입력하세요') + '</div>' +
          '<input class="f-inp" id="trigPromptInp" placeholder="입력..." />' +
          '<div class="btn-row">' +
            '<button class="btn" id="trigOkBtn">확인</button>' +
            '<button class="btn sec" id="trigCancelBtn">취소</button>' +
          '</div>' +
        '</div>';
      modal.style.display = 'flex';
      const inp = document.getElementById('trigPromptInp');
      setTimeout(() => { try { inp.focus(); } catch (_) {} }, 30);
      document.getElementById('trigOkBtn').onclick = () => sendAnswer(inp.value);
      inp.onkeydown = (e) => { if (e.key === 'Enter') sendAnswer(inp.value); };
      document.getElementById('trigCancelBtn').onclick = closeTriggerModal;
      modal.onclick = (e) => { if (e.target === modal) closeTriggerModal(); };
    }
  }

  function renderInlineBody(text, images) {
    const imgs = Array.isArray(images) ? images : [];
    const resolveImg = (item) => {
      const s = String(item || '');
      if (s.startsWith('[[RSASSET:')) {
        return resolveAssetTokens(s, lastState && lastState.snapshot && lastState.snapshot.assetMap);
      }
      return safeImgSrc(s);
    };
    const used = new Set();
    const noThoughtText = stripThoughtBlocksFromDisplay(text || '');
    const cleanedText = noThoughtText.replace(/(?:\x60{3}[a-z0-9_-]*\s*)?<!--\s*ARAYA_PKT\b[\s\S]*?(?:-->|$)(?:\s*\x60{3})?/gi, '').trimEnd();
    let html = esc(cleanedText).replace(/\[\[RSIMG:(\d+)\]\]/g, (_, nStr) => {
      const idx = Number(nStr);
      const src = imgs[idx] ? resolveImg(imgs[idx]) : '';
      if (src) {
        used.add(idx);
        return '<span class="msg-img-wrap" data-img-reveal="1"><img class="msg-img" loading="lazy" decoding="async" src="' + esc(src) + '" /><span class="img-veil">🌫️ 터치해 보기</span></span>';
      }
      return '';
    });
    for (let i = 0; i < imgs.length; i++) {
      const src = !used.has(i) && imgs[i] ? resolveImg(imgs[i]) : '';
      if (src) {
        html += '<span class="msg-img-wrap" data-img-reveal="1"><img class="msg-img" loading="lazy" decoding="async" src="' + esc(src) + '" /><span class="img-veil">🌫️ 터치해 보기</span></span>';
      }
    }
    return html;
  }


  function displayBotName(rawName) {
    if (uiPref.assetMode !== 'hide') return rawName || 'Character';
    if (uiPref.theme === 'ai-claude') return 'Claude';
    if (uiPref.theme === 'ai-chatgpt') return 'ChatGPT';
    if (uiPref.theme === 'ai-gemini') return 'Gemini';
    return '문서 뷰어';
  }

  async function api(path, opts = {}) {
    const res = await fetch(path, {
      ...opts,
      headers: { 'Content-Type': 'application/json', 'X-RisuMote-Token': token, ...(opts.headers || {}) },
    });
    const data = await res.json().catch(() => ({}));
    if (!res.ok) {
      const err = new Error(data.error || ('HTTP ' + res.status));
      err.status = res.status;
      throw err;
    }
    return data;
  }

  function logoutToLogin(reason) {
    if (typeof stopTtsPlayback === 'function') stopTtsPlayback();
    if (pollTimer) { clearInterval(pollTimer); pollTimer = null; }
    if (updPolling) { clearInterval(updPolling); updPolling = null; }
    if (typeof disconnectActivityStream === 'function') disconnectActivityStream();
    isStatePolling = false;
    knownCatalogVer = -1;
    knownSnapshotVer = -1;
    token = '';
    localStorage.removeItem('rs_token');
    setReadBar(false);
    document.getElementById('app').style.display = 'none';
    document.getElementById('login').style.display = 'flex';
    document.getElementById('tokInput').value = '';
    document.getElementById('loginErr').textContent = reason || '';
  }

  document.getElementById('logoutBtn').onclick = () => logoutToLogin('로그아웃되었습니다.');

  function loadRecentOpens() {
    try { return JSON.parse(localStorage.getItem('rs_recent_opens') || '{}') || {}; } catch (_) { return {}; }
  }
  function saveRecentOpens(map) {
    try {
      const entries = Object.entries(map || {}).sort((a, b) => Number(b[1] || 0) - Number(a[1] || 0)).slice(0, 100);
      localStorage.setItem('rs_recent_opens', JSON.stringify(Object.fromEntries(entries)));
    } catch (_) {}
  }
  function recordRecentOpen(charIndex, chatIndex) {
    const chars = (lastState && lastState.catalog && lastState.catalog.characters) || [];
    const c = chars.find((x) => x && x.index === charIndex) || chars[charIndex];
    if (!c) return;
    const ch = (c.chats || []).find((x) => x && x.index === chatIndex);
    const key = String(c.chaId || c.index) + '|' + String((ch && ch.id) || chatIndex);
    const map = loadRecentOpens();
    map[key] = Date.now();
    saveRecentOpens(map);
  }
  function getEffectiveChatDate(c, ch, recentMap) {
    const pcDate = Number((ch && ch.lastDate) || 0);
    const key = String((c && (c.chaId || c.index)) ?? '') + '|' + String((ch && (ch.id || ch.index)) ?? '');
    const localDate = Number((recentMap && recentMap[key]) || 0);
    return Math.max(Number.isFinite(pcDate) ? pcDate : 0, Number.isFinite(localDate) ? localDate : 0);
  }
  function getEffectiveCharDate(c, recentMap) {
    let best = Number((c && c.lastDate) || 0);
    if (!Number.isFinite(best)) best = 0;
    for (const ch of (c && c.chats) || []) {
      const d = getEffectiveChatDate(c, ch, recentMap);
      if (d > best) best = d;
    }
    return best;
  }
  function formatRelTime(ts) {
    const n = Number(ts || 0);
    if (!n || !Number.isFinite(n)) return '';
    const diff = Date.now() - n;
    if (diff < 60000) return '방금 전';
    if (diff < 3600000) return Math.floor(diff / 60000) + '분 전';
    if (diff < 86400000) return Math.floor(diff / 3600000) + '시간 전';
    const d = new Date(n);
    const now = new Date();
    const yest = new Date(now.getFullYear(), now.getMonth(), now.getDate() - 1);
    if (d.getFullYear() === yest.getFullYear() && d.getMonth() === yest.getMonth() && d.getDate() === yest.getDate()) return '어제';
    const days = Math.floor(diff / 86400000);
    if (days < 7) return days + '일 전';
    return (d.getMonth() + 1) + '월 ' + d.getDate() + '일';
  }
  function botThumbHtml(charObj, sizeClass = '') {
    const rawName = String((charObj && charObj.name) || '?');
    const initial = esc((rawName.trim().slice(0, 1) || '?').toUpperCase());
    let hue = 0;
    for (let i = 0; i < rawName.length; i++) hue = (hue * 31 + rawName.charCodeAt(i)) % 360;
    const chaId = charObj ? String(charObj.chaId || (charObj.index !== undefined ? charObj.index : '')) : '';
    const thumbs = (lastState && lastState.botThumbs) || {};
    const ov = chaId ? thumbs[chaId] : null;
    const ver = (ov && ov.v) ? String(ov.v) : ((charObj && charObj.image) ? String(charObj.image) : '0');
    const src = chaId
      ? ('/api/asset/bot-thumb/' + encodeURIComponent(chaId) + '?v=' + encodeURIComponent(ver))
      : '';
    const cls = 'bot-thumb' + (sizeClass ? (' ' + sizeClass) : '');
    return '<div class="' + cls + '">' +
      '<div class="bot-thumb-ph" style="background:hsl(' + hue + ',46%,38%);">' + initial + '</div>' +
      (src ? '<img class="bot-thumb-img" loading="lazy" decoding="async" src="' + esc(src) + '" alt="" />' : '') +
    '</div>';
  }
  document.addEventListener('error', (e) => {
    const t = e && e.target;
    if (t && t.tagName === 'IMG' && t.classList && t.classList.contains('bot-thumb-img')) {
      t.style.display = 'none';
    }
  }, true);

