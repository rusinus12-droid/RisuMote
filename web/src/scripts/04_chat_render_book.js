// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
  function renderFirstMessageSwipeHtml(snap) {
    const total = Number(snap.firstMessageCount || 0);
    const fmIdx = typeof snap.fmIndex === 'number' ? snap.fmIndex : -1;
    if (total > 1) {
      const pos = fmIdx < 0 ? 1 : Math.min(total, fmIdx + 2);
      return '<span class="msg-swipe-grp">' +
        '<button class="act-btn" data-fm-step="-1" title="이전 인사말">◀</button>' +
        '<span class="msg-swipe-cnt">' + pos + ' / ' + total + '</span>' +
        '<button class="act-btn" data-fm-step="1" title="다음 인사말">▶</button>' +
      '</span>';
    }
    const ctrls = Array.isArray(snap.greetingControls) ? snap.greetingControls : [];
    const firstCtrl = ctrls.find((c) => c.key === 'first' && Array.isArray(c.options) && c.options.length > 1)
      || ctrls.find((c) => Array.isArray(c.options) && c.options.length > 1);
    if (firstCtrl) {
      const opts = firstCtrl.options;
      const curIdx = Math.max(0, opts.findIndex((o) => String(o) === String(firstCtrl.value)));
      return '<span class="msg-swipe-grp">' +
        '<button class="act-btn" data-greet-var-key="' + esc(firstCtrl.key) + '" data-greet-var-step="-1" title="이전 퍼스트">◀</button>' +
        '<span class="msg-swipe-cnt">' + (curIdx + 1) + ' / ' + opts.length + '</span>' +
        '<button class="act-btn" data-greet-var-key="' + esc(firstCtrl.key) + '" data-greet-var-step="1" title="다음 퍼스트">▶</button>' +
      '</span>';
    }
    return '';
  }

  function extractPluginBubbleControls(htmlStr) {
    const raw = String(htmlStr || '');
    if (!raw || !/data-am-|risu-form/i.test(raw)) return [];
    const controls = [];
    try {
      const doc = new DOMParser().parseFromString('<div>' + raw + '</div>', 'text/html');
      doc.querySelectorAll('[data-am-chat-history-action], [data-am-chat-regenerate-action], [data-am-manual-generate-action]').forEach((el) => {
        const ds = {};
        for (const a of Array.from(el.attributes || [])) {
          if (a.name.startsWith('data-')) ds[a.name] = a.value;
        }
        let label = (el.textContent || '').replace(/\s+/g, ' ').trim();
        if (!label) {
          if (ds['data-am-chat-regenerate-action']) label = '↻ 삽화 재생성';
          else if (ds['data-am-chat-history-action'] === 'previous') label = '◀ 이전 삽화';
          else if (ds['data-am-chat-history-action'] === 'next') label = '다음 삽화 ▶';
          else if (ds['data-am-manual-generate-action']) label = '🎨 수동 생성';
          else label = '🎨 실행';
        }
        controls.push({
          label: label.slice(0, 28),
          outerHTML: el.outerHTML,
          dataset: ds,
        });
      });
    } catch (_) {}
    return controls;
  }

  function renderPluginFooterHostHtml(m, assetMap) {
    if (!m || !m.pluginFooterHtml) return '';
    return '<div class="rs-am-footer-host">' + sanitizePluginWidgetHtml(m.pluginFooterHtml, '.rs-am-footer-host', assetMap || {}) + '</div>';
  }

  function renderPluginBubbleBarHtml(m) {
    if (!m || !m.html) return '';
    const ctrls = extractPluginBubbleControls(m.html);
    if (!ctrls.length) return '';
    const btns = ctrls.map((c) => {
      const payload = esc(JSON.stringify({ msgIndex: m.index, chatId: m.chatId || '', actionHtml: c.outerHTML, dataset: c.dataset }));
      return '<button type="button" class="rs-pbb-btn" data-am-proxy="' + payload + '">' + esc(c.label) + '</button>';
    }).join('');
    return '<div class="rs-plugin-bubble-bar"><span class="rs-pbb-label">🎨 플러그인</span>' + btns + '</div>';
  }

  function renderTurnTtsBtnHtml(m, key) {
    if (!m) return '';
    const ttsCfg = (routerCfg && routerCfg.tts && typeof routerCfg.tts === 'object') ? routerCfg.tts : null;
    if (ttsCfg && ttsCfg.enabled === false) return '';
    const hasTxt = Boolean((m.text && stripImgTokens(m.text).trim()) || m.html);
    if (!hasTxt) return '';
    const isThis = typeof ttsPlayerState !== 'undefined' && ttsPlayerState.activeKey === key;
    const cls = isThis
      ? (ttsPlayerState.loading ? ' is-loading' : (ttsPlayerState.playing ? ' is-playing' : ''))
      : '';
    const svg = '<svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><polygon points="11 5 6 9 2 9 2 15 6 15 11 19 11 5"></polygon><path d="M15.54 8.46a5 5 0 0 1 0 7.07"></path><path d="M19.07 4.93a10 10 0 0 1 0 14.14"></path></svg>';
    const scriptSvg = '<svg width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M14 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V8z"></path><polyline points="14 2 14 8 20 8"></polyline><line x1="8" y1="13" x2="16" y2="13"></line><line x1="8" y1="17" x2="13" y2="17"></line></svg>';
    return '<span class="turn-tts-grp">' +
      '<button type="button" class="turn-tts-btn' + cls + '" data-tts-msg="' + m.index + '" data-tts-key="' + esc(key) + '" title="이 메시지 음성 재생 (TTS)" aria-label="이 메시지 음성 재생">' + svg + '</button>' +
      '<button type="button" class="turn-tts-btn turn-tts-script-btn" data-tts-script-msg="' + m.index + '" data-tts-script-key="' + esc(key) + '" title="TTS 대본 검토 · 수동 편집" aria-label="TTS 대본 검토 및 수동 편집">' + scriptSvg + '</button>' +
    '</span>';
  }

  function lastChatMsgIndex(snap) {
    const total = Number(snap && snap.totalMessages);
    if (Number.isFinite(total) && total > 0) return total - 1;
    const msgs = (snap && Array.isArray(snap.messages)) ? snap.messages : [];
    return msgs.reduce((mx, x) => (x && Number(x.index) > mx ? Number(x.index) : mx), -1);
  }

  function renderMsgActionBarHtml(m, snap, trKey, trState, isLatestChar, isBook) {
    let acts = '';
    if (m.isFirstMessage) {
      acts += renderFirstMessageSwipeHtml(snap);
    }
    if (m.index >= 0) {
      const swCount = Number(m.swipeCount || 1);
      const swIdx = Number(m.swipeIndex || 0);
      if (m.role !== 'user' && swCount > 1) {
        acts += '<span class="msg-swipe-grp">' +
          '<button class="act-btn" data-swipe-msg="' + m.index + '" data-swipe-delta="-1" title="이전 응답(롤백)">◀</button>' +
          '<span class="msg-swipe-cnt">' + (swIdx + 1) + ' / ' + swCount + '</span>' +
          '<button class="act-btn" data-swipe-msg="' + m.index + '" data-swipe-delta="1" title="다음 응답">▶</button>' +
        '</span>';
      }
      if (isLatestChar) {
        acts += '<button class="act-btn" data-reroll-msg="' + m.index + '" title="다시 생성 (리롤)">🔄 리롤</button>';
      }
    }
    if (trKey) {
      const trLabel = trState === 'shown' ? '원문' : (trState === 'pending' ? '번역 중…' : (trState === 'available' ? '번역문' : '번역'));
      acts += '<button class="act-btn' + (trState === 'shown' ? ' active' : '') + '" data-tr-key="' + esc(trKey) + '" data-tr-idx="' + m.index + '"' + (trState === 'pending' ? ' disabled' : '') + ' title="' + (trState === 'shown' ? '원문 보기' : '번역문 보기') + '">🌐 ' + trLabel + '</button>';
    }
    if (m.index >= 0) {
      acts += '<button class="act-btn" data-edit-msg="' + m.index + '">✏️ 수정</button>';
      acts += '<button class="act-btn" data-branch-msg="' + m.index + '" title="이 메시지까지 복사한 새 채팅방으로 분기">🌿 분기</button>';
      if (m.index < lastChatMsgIndex(snap)) {
        acts += '<button class="act-btn" data-rollback-msg="' + m.index + '" data-rollback-id="' + esc(m.chatId || '') + '" title="이 메시지까지만 남기고 이후 메시지를 모두 삭제">⏪ 롤백</button>';
      }
      acts += '<button class="act-btn" data-del-msg="' + m.index + '">🗑️ 삭제</button>';
    }
    return renderPluginBubbleBarHtml(m) + (acts ? '<div class="msg-actions" style="flex-wrap:wrap; align-items:center;">' + acts + '</div>' : '');
  }

  function computeUATurnStats(messages) {
    const list = Array.isArray(messages) ? messages : [];
    let completed = 0;
    let hasPendingUser = false;
    let hasAssistantInPair = false;
    let activeTurnNum = 0;
    const turnByIndex = new Array(list.length).fill(0);
    for (let i = 0; i < list.length; i++) {
      const m = list[i];
      if (!m || typeof m !== 'object') continue;
      if (m.disabled === true || m.isComment === true || m.isFirstMessage === true) continue;
      const rawBody = m.data !== undefined ? m.data : (m.raw !== undefined ? m.raw : (m.content !== undefined ? m.content : (m.text || '')));
      let hasBody = String(rawBody).trim().length > 0;
      if (!hasBody && m.html) {
        hasBody = String(m.html).replace(/<[^>]+>/g, ' ').trim().length > 0 || /<img/i.test(String(m.html));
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
      turnByIndex: turnByIndex,
    };
  }

  function renderBookContent(msgs, snap, collectedStyles = null) {
    if (!msgs || !msgs.length) return '<div style="color:var(--sub); font-size:13px; text-align:center; margin-top:30px;">대화가 비어 있습니다.</div>';
    const lastIdx = Number(snap.totalMessages || 0) - 1;
    const fallbackTurns = computeUATurnStats(msgs);
    const autoTrBook = Boolean(routerCfg && routerCfg.translator && routerCfg.translator.autoTranslateOutput);
    let out = '';
    for (let mi = 0; mi < msgs.length; mi++) {
      const m = msgs[mi];
      const isUser = m.role === 'user';
      const turnNum = (typeof m.turnIndex === 'number') ? m.turnIndex : (fallbackTurns.turnByIndex[mi] || 0);
      const key = snap.charIndex + ':' + snap.chatIndex + ':' + m.index;
      const useRich = uiPref.richHtml && m.html;
      const origBodyHtml = useRich ? '<div class="rs-bot-html">' + renderBotRichHtml(m.html, snap.assetMap, collectedStyles) + '</div>' : renderInlineBody(m.text, m.images);
      const trView = resolveTrView(origBodyHtml);
      const bodyHtml = trView.html;
      const isLatestChar = m.index >= 0 && !isUser && (m.index === lastIdx || (lastIdx < 0 && mi === msgs.length - 1));
      const turnTagLabel = isUser
        ? ('나' + (turnNum > 0 ? ' · Turn ' + turnNum : ''))
        : (displayBotName(snap.charName) + (turnNum > 0 ? ' · Turn ' + turnNum : ' · 프롤로그'));
      out += '<div class="' + (isUser ? 'book-user-block' : 'book-char-block') + '" data-msg-idx="' + m.index + '" data-turn-num="' + turnNum + '" data-chat-id="' + esc(m.chatId || '') + '">';
      out += '<div class="book-turn-tag"><span>' + esc(turnTagLabel) + '</span>' + renderTurnTtsBtnHtml(m, key) + '</div>';
      out += '<div' + (trView.state === 'shown' ? ' class="is-translated"' : '') + '>' + bodyHtml + '</div>';
      out += renderPluginFooterHostHtml(m, snap.assetMap);
      out += renderMsgActionBarHtml(m, snap, trView.key, trView.state, isLatestChar, true);
      out += '</div>';
      maybeAutoTranslate(trView, autoTrBook && !isUser && isLatestChar);
    }
    return out;
  }

  function updateBookNavUI() {
    const prevBtn = document.getElementById('bookPrevBtn');
    const nextBtn = document.getElementById('bookNextBtn');
    const tapPrev = document.getElementById('bookTapPrev');
    const tapNext = document.getElementById('bookTapNext');
    const labelEl = document.getElementById('bookPageLabel');
    const rulerEl = document.getElementById('bookTurnRuler');
    if (prevBtn) prevBtn.disabled = bookSpreadIdx <= 0;
    if (nextBtn) nextBtn.disabled = bookSpreadIdx >= bookTotalSpreads - 1;
    if (tapPrev) tapPrev.classList.toggle('disabled', bookSpreadIdx <= 0);
    if (tapNext) tapNext.classList.toggle('disabled', bookSpreadIdx >= bookTotalSpreads - 1);
    if (labelEl) {
      if (bookSinglePage) {
        labelEl.textContent = (bookSpreadIdx + 1) + ' / ' + bookTotalSpreads + '쪽';
      } else {
        const leftP = bookSpreadIdx * 2 + 1;
        const rightP = Math.min(bookTotalPages, leftP + 1);
        labelEl.textContent = (leftP === rightP ? leftP : (leftP + '-' + rightP)) + '쪽 (' + (bookSpreadIdx + 1) + ' / ' + bookTotalSpreads + ' 펼침)';
      }
    }
    if (rulerEl) {
      const maxTicks = 48;
      const tickCount = bookTotalSpreads <= maxTicks ? bookTotalSpreads : maxTicks;
      const activeTick = bookTotalSpreads <= maxTicks
        ? Math.max(0, Math.min(bookTotalSpreads - 1, bookSpreadIdx))
        : Math.round((bookSpreadIdx / Math.max(1, bookTotalSpreads - 1)) * (maxTicks - 1));
      if (rulerEl._rsTotalSpreads !== bookTotalSpreads || rulerEl.children.length !== tickCount) {
        let ruler = '';
        if (bookTotalSpreads <= maxTicks) {
          for (let i = 0; i < bookTotalSpreads; i++) {
            ruler += '<div class="ruler-tick' + (i === activeTick ? ' active' : '') + '" data-book-spread="' + i + '"></div>';
          }
        } else {
          for (let t = 0; t < maxTicks; t++) {
            const sp = Math.round((t / (maxTicks - 1)) * (bookTotalSpreads - 1));
            ruler += '<div class="ruler-tick' + (t === activeTick ? ' active' : '') + '" data-book-spread="' + sp + '"></div>';
          }
        }
        rulerEl.innerHTML = ruler;
        rulerEl._rsTotalSpreads = bookTotalSpreads;
        rulerEl._rsActiveTickIdx = activeTick;
      } else if (rulerEl._rsActiveTickIdx !== activeTick) {
        const prevTick = rulerEl.children[rulerEl._rsActiveTickIdx];
        if (prevTick) prevTick.classList.remove('active');
        const nextTick = rulerEl.children[activeTick];
        if (nextTick) nextTick.classList.add('active');
        rulerEl._rsActiveTickIdx = activeTick;
      }
    }
    const jBar = document.getElementById('bookJumpBar');
    if (jBar && jBar.style.display !== 'none') {
      const jRange = document.getElementById('bookJumpRange');
      const jInp = document.getElementById('bookJumpInp');
      const jPrev = document.getElementById('bookJumpPreview');
      const curPage = bookSinglePage ? (bookSpreadIdx + 1) : (bookSpreadIdx * 2 + 1);
      if (jRange) {
        jRange.min = '1';
        jRange.max = String(Math.max(1, bookTotalSpreads));
        jRange.value = String(Math.min(Math.max(1, bookTotalSpreads), bookSpreadIdx + 1));
      }
      if (jInp) {
        jInp.max = String(Math.max(1, bookTotalPages));
        if (document.activeElement !== jInp) jInp.value = String(curPage);
      }
      if (jPrev) {
        jPrev.textContent = (bookSpreadIdx + 1) + ' / ' + bookTotalSpreads + ' 펼침 (총 ' + bookTotalPages + '쪽)';
      }
    }
  }

  const botAssetRatioCache = new Map();
  const botAssetRatioWaiters = new Map();

  function extractCssBgImageUrl(bgVal) {
    const s = String(bgVal || '');
    if (!s || s === 'none') return '';
    const m = s.match(/url\(\s*(?:"([^"]+)"|'([^']+)'|([^)"'\s]+))\s*\)/i);
    if (!m) return '';
    const u = (m[1] || m[2] || m[3] || '').trim();
    if (!u || /^data:image\/svg\+xml/i.test(u)) return '';
    return u;
  }

  function ensureBotAssetRatio(url, onReady = null) {
    if (!url) return;
    if (botAssetRatioCache.has(url)) {
      const cached = botAssetRatioCache.get(url);
      if (cached && typeof onReady === 'function') onReady(cached);
      else if (!cached && typeof onReady === 'function') {
        const list = botAssetRatioWaiters.get(url) || [];
        list.push(onReady);
        botAssetRatioWaiters.set(url, list);
      }
      return;
    }
    botAssetRatioCache.set(url, null);
    if (typeof onReady === 'function') {
      botAssetRatioWaiters.set(url, [onReady]);
    }
    try {
      const probe = new Image();
      probe.onload = () => {
        if (probe.naturalWidth > 0 && probe.naturalHeight > 0) {
          const ratio = { w: probe.naturalWidth, h: probe.naturalHeight };
          botAssetRatioCache.set(url, ratio);
          const waiters = botAssetRatioWaiters.get(url) || [];
          botAssetRatioWaiters.delete(url);
          for (const cb of waiters) {
            try { cb(ratio); } catch (_) {}
          }
        }
      };
      probe.src = url;
    } catch (_) {}
  }

  const BOT_FIT_IGNORE_SEL = 'button, a, summary, input, select, textarea, label, [risu-trigger], [risu-btn], [data-am-proxy], .am-image, .x-risu-am-image, .am-generated-image, .x-risu-am-generated-image, .am-illustration-projection, .x-risu-am-illustration-projection, .rs-am-footer-host, .rs-bubble-footer-row, .rs-chat-end-float, .rs-pfm-stage, .rs-plugin-bubble-bar, .msg-actions, .leave-hud-card, .leave-thought-box, .hy-scene, .hy-ui, .hy-sb';
  const BOT_FIT_INTERACTIVE_SEL = 'button, input, select, textarea, [risu-trigger], [risu-btn]';

  function evaluateCompactImgFit(imgEl) {
    if (!imgEl || !imgEl.isConnected || imgEl.closest(BOT_FIT_IGNORE_SEL)) return null;
    const botRoot = imgEl.closest('.rs-bot-html');
    if (!botRoot) return null;
    const imgRect = imgEl.getBoundingClientRect();
    let clipBox = null;
    let clipRect = imgRect;
    let clipCs = null;
    let anc = imgEl.parentElement;
    for (let hops = 0; hops < 3 && anc && anc !== botRoot; hops += 1) {
      if (anc.matches && anc.matches(BOT_FIT_IGNORE_SEL)) break;
      const ancImgs = anc.querySelectorAll ? anc.querySelectorAll('img') : [];
      if (ancImgs.length !== 1 || (anc.textContent || '').trim().length > 48) break;
      if (anc.querySelector && anc.querySelector(BOT_FIT_INTERACTIVE_SEL)) break;
      let acs = null;
      try { acs = getComputedStyle(anc); } catch (_) {}
      if (acs && (acs.overflow === 'hidden' || acs.overflowY === 'hidden' || acs.overflow === 'clip' || acs.overflowY === 'clip')) {
        const ar = anc.getBoundingClientRect();
        if (ar.height > 0 && (ar.height < imgRect.height - 6 || (ar.width >= 120 && ar.height <= ar.width * 0.72))) {
          clipBox = anc;
          clipRect = ar;
          clipCs = acs;
        }
      }
      anc = anc.parentElement;
    }
    let cs = null;
    try { cs = getComputedStyle(imgEl); } catch (_) {}
    const natW = imgEl.naturalWidth || 0;
    const natH = imgEl.naturalHeight || 0;
    const renW = imgRect.width || 0;
    const renH = imgRect.height || 0;
    let isCropped = Boolean(clipBox);
    if (!isCropped && cs && cs.objectFit === 'cover' && Math.max(renW, renH) >= 88) isCropped = true;
    if (!isCropped && cs && (parseFloat(cs.marginTop) < -8 || parseFloat(cs.top) < -8) && Math.max(renW, renH) >= 88) isCropped = true;
    if (!isCropped && natW > 0 && natH > 0 && renW >= 88 && renH >= 44) {
      const natRatio = natW / natH;
      const renRatio = renW / renH;
      if ((renRatio / natRatio) >= 1.22 || (natRatio / renRatio) >= 1.35) {
        isCropped = true;
      }
    }
    if (!isCropped) return null;
    const checkRect = clipBox ? clipRect : imgRect;
    if (Math.max(checkRect.width, checkRect.height) < 88) return null;
    if (imgEl.complete && Math.min(checkRect.width, checkRect.height) < 40 && !clipBox) return null;
    const isColBox = Boolean(clipBox && clipCs && /^column/i.test(clipCs.flexDirection || ''));
    const needsRealign = Boolean(
      clipBox &&
      imgRect.top < clipRect.top - 4 &&
      (
        (cs && parseFloat(cs.marginTop) < -4) ||
        (cs && cs.position && cs.position !== 'static' && cs.top && cs.top !== 'auto' && parseFloat(cs.top) !== 0) ||
        (cs && cs.transform && cs.transform !== 'none')
      )
    );
    return { imgEl, clipBox, isColBox, needsRealign };
  }

  function applyCompactImgMark(m) {
    if (!m) return;
    if (uiPref.assetFit === 'original') {
      m.imgEl.setAttribute('data-rs-asset-orig-img', '1');
      if (m.needsRealign) m.imgEl.setAttribute('data-rs-asset-orig-realign', '1');
      if (m.clipBox) {
        m.clipBox.setAttribute('data-rs-asset-orig-box', '1');
        if (m.isColBox) m.clipBox.setAttribute('data-rs-asset-orig-colbox', '1');
      }
      return;
    }
    m.imgEl.setAttribute('data-rs-asset-fit-img', '1');
    if (m.clipBox) m.clipBox.setAttribute('data-rs-asset-fit-box', '1');
  }

  const pendingImgFitSet = new Set();
  let pendingImgFitRaf = 0;
  function scheduleCompactImgFit(imgEl) {
    if (!imgEl || !imgEl.isConnected) return;
    pendingImgFitSet.add(imgEl);
    if (pendingImgFitRaf) return;
    const schedule = typeof requestAnimationFrame === 'function' ? requestAnimationFrame : (fn) => setTimeout(fn, 16);
    pendingImgFitRaf = schedule(() => {
      pendingImgFitRaf = 0;
      const queued = Array.from(pendingImgFitSet);
      pendingImgFitSet.clear();
      const marks = [];
      for (const img of queued) {
        const m = evaluateCompactImgFit(img);
        if (m) marks.push(m);
      }
      for (const m of marks) applyCompactImgMark(m);
      if (marks.length && uiPref.assetFit !== 'original' && isBookMode() && typeof scheduleBookRelayout === 'function') scheduleBookRelayout();
    });
  }

  let compactAssetFitRaf = 0;
  function scheduleCompactBotAssetFit(rootEl) {
    if (!rootEl || typeof rootEl.querySelectorAll !== 'function') return;
    if (compactAssetFitRaf && typeof cancelAnimationFrame === 'function') cancelAnimationFrame(compactAssetFitRaf);
    const schedule = typeof requestAnimationFrame === 'function' ? requestAnimationFrame : (fn) => setTimeout(fn, 16);
    compactAssetFitRaf = schedule(() => {
      compactAssetFitRaf = 0;
      if (rootEl && rootEl.isConnected) applyCompactBotAssetFit(rootEl);
    });
  }

  const BOT_BG_TAG_IGNORE_SEL = 'button, a, summary, input, select, textarea, label, [risu-trigger], [risu-btn], [data-am-proxy], .rs-bubble-footer-row > button, .rs-chat-end-float, .rs-pfm-stage, .rs-plugin-bubble-bar, .msg-actions, .leave-hud-card, .leave-ooc-card, .leave-thought-box';

  function markComputedBotBgImages(rootEl) {
    if (!rootEl || typeof rootEl.querySelectorAll !== 'function' || typeof getComputedStyle !== 'function') return;
    rootEl.querySelectorAll('.rs-bot-html div, .rs-bot-html span, .rs-bot-html figure, .rs-bot-html section, .rs-bot-html article, .rs-bot-html aside, .rs-am-footer-host div, .rs-am-footer-host span, .rs-am-footer-host figure').forEach((el) => {
      if (el.getAttribute('data-rs-bg-img') === '1') return;
      if (el.closest && el.closest(BOT_BG_TAG_IGNORE_SEL)) return;
      if (el.querySelector && el.querySelector(BOT_FIT_INTERACTIVE_SEL)) return;
      if ((el.textContent || '').trim().length > 80) return;
      try {
        const cs = getComputedStyle(el);
        const hasBg = Boolean(
          (cs && extractCssBgImageUrl(cs.backgroundImage)) ||
          extractCssBgImageUrl(getComputedStyle(el, '::before').backgroundImage) ||
          extractCssBgImageUrl(getComputedStyle(el, '::after').backgroundImage)
        );
        if (hasBg) el.setAttribute('data-rs-bg-img', '1');
      } catch (_) {}
    });
  }

  function applyCompactBotAssetFit(rootEl) {
    if (!rootEl || typeof rootEl.querySelectorAll !== 'function') return;
    markComputedBotBgImages(rootEl);
    if (uiPref.assetFit === 'original') {
      rootEl.querySelectorAll('[data-rs-asset-fit-box], [data-rs-asset-fit-img], [data-rs-asset-fit-bg], [data-rs-asset-orig-box], [data-rs-asset-orig-colbox], [data-rs-asset-orig-img], [data-rs-asset-orig-realign], [data-rs-asset-orig-bg]').forEach((el) => {
        el.removeAttribute('data-rs-asset-fit-box');
        el.removeAttribute('data-rs-asset-fit-img');
        el.removeAttribute('data-rs-asset-fit-bg');
        el.removeAttribute('data-rs-asset-orig-box');
        el.removeAttribute('data-rs-asset-orig-colbox');
        el.removeAttribute('data-rs-asset-orig-img');
        el.removeAttribute('data-rs-asset-orig-realign');
        el.removeAttribute('data-rs-asset-orig-bg');
        if (el.style && el.style.removeProperty) el.style.removeProperty('--rs-fit-ar');
      });

      const toMarkImg = [];
      const toMarkBg = [];

      rootEl.querySelectorAll('.rs-bot-html img').forEach((img) => {
        if (img.closest(BOT_FIT_IGNORE_SEL)) return;
        const mark = evaluateCompactImgFit(img);
        if (mark) toMarkImg.push(mark);
        if (!img.complete) {
          img.addEventListener('load', () => scheduleCompactImgFit(img), { once: true });
        }
      });

      rootEl.querySelectorAll('.rs-bot-html .image-container, .rs-bot-html [data-rs-bg-img="1"], .rs-bot-html div[style*="background"], .rs-bot-html span[style*="background"]').forEach((el) => {
        if (el.closest(BOT_FIT_IGNORE_SEL)) return;
        if (el.querySelector && (el.querySelector('img') || el.querySelector(BOT_FIT_INTERACTIVE_SEL))) return;
        if ((el.textContent || '').trim().length > 48) return;
        let cs = null;
        try { cs = getComputedStyle(el); } catch (_) {}
        const bgUrl = extractCssBgImageUrl(cs && cs.backgroundImage);
        if (!bgUrl) return;
        const r = el.getBoundingClientRect();
        if (r.width < 88 || r.height < 44) return;
        if ((cs && cs.backgroundSize === 'cover') || el.classList.contains('image-container') || el.getAttribute('data-rs-bg-img') === '1') {
          toMarkBg.push(el);
        }
      });

      for (const m of toMarkImg) applyCompactImgMark(m);
      for (const el of toMarkBg) el.setAttribute('data-rs-asset-orig-bg', '1');
      return;
    }

    rootEl.querySelectorAll('[data-rs-asset-orig-box], [data-rs-asset-orig-colbox], [data-rs-asset-orig-img], [data-rs-asset-orig-realign], [data-rs-asset-orig-bg]').forEach((el) => {
      el.removeAttribute('data-rs-asset-orig-box');
      el.removeAttribute('data-rs-asset-orig-colbox');
      el.removeAttribute('data-rs-asset-orig-img');
      el.removeAttribute('data-rs-asset-orig-realign');
      el.removeAttribute('data-rs-asset-orig-bg');
    });

    const toMarkImg = [];
    const toMarkBox = [];
    const toMarkBg = [];

    rootEl.querySelectorAll('.rs-bot-html img').forEach((img) => {
      if (img.closest(BOT_FIT_IGNORE_SEL)) return;
      const mark = evaluateCompactImgFit(img);
      if (mark) toMarkImg.push(mark);
      if (!img.complete) {
        img.addEventListener('load', () => scheduleCompactImgFit(img), { once: true });
      }
    });

    rootEl.querySelectorAll('.rs-bot-html .image-container, .rs-bot-html [data-rs-bg-img="1"], .rs-bot-html div[style*="background"], .rs-bot-html span[style*="background"]').forEach((el) => {
      if (el.closest(BOT_FIT_IGNORE_SEL)) return;
      if (el.querySelector && (el.querySelector('img') || el.querySelector(BOT_FIT_INTERACTIVE_SEL))) return;
      if ((el.textContent || '').trim().length > 48) return;
      let cs = null;
      try { cs = getComputedStyle(el); } catch (_) {}
      const bgUrl = extractCssBgImageUrl(cs && cs.backgroundImage);
      if (!bgUrl) return;
      const r = el.getBoundingClientRect();
      if (r.width < 88 || r.height < 44) return;
      if ((cs && cs.backgroundSize === 'cover') || el.classList.contains('image-container') || el.getAttribute('data-rs-bg-img') === '1') {
        toMarkBg.push(el);
        ensureBotAssetRatio(bgUrl, (ratio) => {
          if (ratio && ratio.w > 0 && ratio.h > 0 && el.isConnected && uiPref.assetFit !== 'original') {
            el.style.setProperty('--rs-fit-ar', ratio.w + ' / ' + ratio.h);
            if (isBookMode() && typeof scheduleBookRelayout === 'function') scheduleBookRelayout();
          }
        });
      }
    });

    for (const m of toMarkImg) {
      m.imgEl.setAttribute('data-rs-asset-fit-img', '1');
      if (m.clipBox) toMarkBox.push(m.clipBox);
    }
    for (const boxEl of toMarkBox) boxEl.setAttribute('data-rs-asset-fit-box', '1');
    for (const el of toMarkBg) el.setAttribute('data-rs-asset-fit-bg', '1');
  }

  function findExpandableBotAsset(target, rootEl) {
    if (!target || target.nodeType !== 1) return null;
    const botRoot = target.closest('.rs-bot-html');
    if (!botRoot || (rootEl && !rootEl.contains(botRoot))) return null;
    const ignoreSel = 'button, a, summary, input, select, textarea, label, [risu-trigger], [risu-btn], [data-am-proxy], .am-image, .x-risu-am-image, .am-generated-image, .x-risu-am-generated-image, .am-illustration-projection, .x-risu-am-illustration-projection, .rs-am-footer-host, .rs-bubble-footer-row, .rs-chat-end-float, .rs-pfm-stage, .rs-plugin-bubble-bar, .msg-actions, .leave-hud-card, .leave-thought-box';
    if (target.closest(ignoreSel)) return null;

    let img = target.tagName === 'IMG' ? target : null;
    if (!img && target.querySelectorAll) {
      const childImgs = target.querySelectorAll('img');
      if (childImgs.length === 1 && (target.textContent || '').trim().length <= 48) {
        img = childImgs[0];
      }
    }
    if (img && botRoot.contains(img) && !img.closest(ignoreSel)) {
      const imgSrc = img.currentSrc || img.src || '';
      if (imgSrc) {
        const imgRect = img.getBoundingClientRect();
        let boxEl = img;
        let boxRect = imgRect;
        let anc = img.parentElement;
        for (let hops = 0; hops < 2 && anc && anc !== botRoot; hops += 1) {
          if (anc.matches && anc.matches(ignoreSel)) break;
          const acs = getComputedStyle(anc);
          if (acs && (acs.overflow === 'hidden' || acs.overflowY === 'hidden' || acs.overflow === 'clip' || acs.overflowY === 'clip')) {
            const ar = anc.getBoundingClientRect();
            if (ar.height > 0 && ar.height < imgRect.height - 6) {
              boxEl = anc;
              boxRect = ar;
            }
          }
          anc = anc.parentElement;
        }
        if (boxRect.width >= 88 && boxRect.height >= 44) {
          const natW = img.naturalWidth || 0;
          const natH = img.naturalHeight || 0;
          let isCropped = boxEl !== img;
          if (!isCropped && natW > 0 && natH > 0) {
            const natRatio = natW / natH;
            const renRatio = boxRect.width / boxRect.height;
            if ((renRatio / natRatio) >= 1.22 || (natRatio / renRatio) >= 1.35) {
              isCropped = true;
            }
          }
          const fitActive = uiPref.assetFit !== 'original' && (
            img.getAttribute('data-rs-asset-fit-img') === '1' ||
            boxEl.getAttribute('data-rs-asset-fit-box') === '1'
          );
          return {
            el: boxEl,
            imgEl: img,
            imgSrc,
            bgCss: 'url("' + imgSrc.replace(/"/g, '\\"') + '")',
            natW,
            natH,
            isCropped: fitActive ? false : isCropped,
          };
        }
      }
    }

    let cur = target;
    for (let hops = 0; hops < 6 && cur && cur !== botRoot; hops += 1) {
      if (cur.nodeType === 1) {
        if (cur.matches && cur.matches(ignoreSel)) break;
        const cs = getComputedStyle(cur);
        const url = extractCssBgImageUrl(cs && cs.backgroundImage);
        if (url) {
          const rect = cur.getBoundingClientRect();
          if (
            rect.width >= 88 &&
            rect.height >= 44 &&
            (cur.textContent || '').trim().length <= 48 &&
            !(cur.querySelector && cur.querySelector('button, input, select, textarea, [risu-trigger], [risu-btn]'))
          ) {
            ensureBotAssetRatio(url);
            const cached = botAssetRatioCache.get(url);
            const bgFitActive = uiPref.assetFit !== 'original' && cur.getAttribute('data-rs-asset-fit-bg') === '1';
            return {
              el: cur,
              imgEl: null,
              imgSrc: url,
              bgCss: cs.backgroundImage,
              natW: cached ? cached.w : 0,
              natH: cached ? cached.h : 0,
              isCropped: bgFitActive ? false : true,
            };
          }
        }
      }
      cur = cur.parentElement;
    }
    return null;
  }

  const bookImgPreviewState = { el: null, pinned: false, closeTimer: null };

  function closeBookImgPreview(immediate = false) {
    if (bookImgPreviewState.closeTimer) {
      clearTimeout(bookImgPreviewState.closeTimer);
      bookImgPreviewState.closeTimer = null;
    }
    const preview = document.getElementById('bookImgPreview');
    const frame = document.getElementById('bookFrame');
    const srcEl = bookImgPreviewState.el;
    bookImgPreviewState.el = null;
    bookImgPreviewState.pinned = false;
    if (!preview) return;
    preview.style.pointerEvents = 'none';
    if (immediate || !frame || !srcEl || !srcEl.isConnected) {
      preview.style.display = 'none';
      return;
    }
    const fr = frame.getBoundingClientRect();
    const r = srcEl.getBoundingClientRect();
    preview.style.left = (r.left - fr.left) + 'px';
    preview.style.width = r.width + 'px';
    preview.style.top = (r.top - fr.top) + 'px';
    preview.style.height = r.height + 'px';
    preview.style.backgroundPosition = 'center 10%';
    bookImgPreviewState.closeTimer = setTimeout(() => {
      bookImgPreviewState.closeTimer = null;
      preview.style.display = 'none';
    }, 360);
  }

  function openBookImgPreview(elOrInfo, pinned = false) {
    let info = (elOrInfo && elOrInfo.el) ? elOrInfo : null;
    if (!info && elOrInfo && elOrInfo.nodeType === 1) {
      info = findExpandableBotAsset(elOrInfo);
      if (!info) {
        const rawBg = getComputedStyle(elOrInfo).backgroundImage;
        const rawUrl = extractCssBgImageUrl(rawBg);
        if (rawBg && rawBg !== 'none') {
          info = { el: elOrInfo, imgEl: null, imgSrc: rawUrl, bgCss: rawBg, natW: 0, natH: 0, isCropped: true };
        }
      }
    }
    if (!info || !info.el) return;
    const el = info.el;
    if (document.body.classList.contains('asset-blur') && !el.classList.contains('revealed') && !(info.imgEl && info.imgEl.classList.contains('revealed'))) return;
    const frame = document.getElementById('bookFrame');
    const preview = document.getElementById('bookImgPreview');
    if (!frame || !preview) return;
    const bg = info.bgCss || getComputedStyle(el).backgroundImage;
    if (!bg || bg === 'none') return;
    if (bookImgPreviewState.closeTimer) {
      clearTimeout(bookImgPreviewState.closeTimer);
      bookImgPreviewState.closeTimer = null;
    }
    if (bookImgPreviewState.el === el && preview.style.display === 'block') {
      if (pinned) bookImgPreviewState.pinned = true;
      return;
    }
    const fr = frame.getBoundingClientRect();
    const r = el.getBoundingClientRect();
    if (!fr.height || !r.width || !r.height) return;
    const left = r.left - fr.left;
    const width = r.width;
    const startTop = r.top - fr.top;
    const startH = r.height;
    const natW = info.natW || 0;
    const natH = info.natH || 0;
    const targetH = (natW > 0 && natH > 0)
      ? Math.min(fr.height - 24, Math.max(startH * 1.45, width * (natH / natW)))
      : Math.min(fr.height - 24, Math.max(startH * 1.85, width * 1.55));
    const endTop = (startTop + targetH > fr.height - 12) ? Math.max(12, fr.height - 12 - targetH) : startTop;

    bookImgPreviewState.el = el;
    bookImgPreviewState.pinned = Boolean(pinned);

    const savedTrans = preview.style.transition;
    preview.style.transition = 'none';
    preview.style.backgroundImage = bg;
    preview.style.backgroundSize = (natW > 0 && natH > 0 && natW > natH * 1.15) ? 'contain' : 'cover';
    preview.style.backgroundColor = 'var(--book-bg)';
    preview.style.left = left + 'px';
    preview.style.width = width + 'px';
    preview.style.top = startTop + 'px';
    preview.style.height = startH + 'px';
    preview.style.backgroundPosition = 'center 10%';
    preview.style.display = 'block';
    void preview.offsetWidth;
    preview.style.transition = savedTrans || '';
    preview.style.top = endTop + 'px';
    preview.style.height = targetH + 'px';
    preview.style.backgroundPosition = 'center 5%';
    preview.style.pointerEvents = 'auto';
  }

  const scrollImgPreviewState = { el: null, info: null, hoverTimer: null, closeTimer: null };

  function closeScrollImgPreview(immediate = false) {
    if (!scrollImgPreviewState.el && !scrollImgPreviewState.hoverTimer && !scrollImgPreviewState.closeTimer) {
      return;
    }
    if (scrollImgPreviewState.hoverTimer) {
      clearTimeout(scrollImgPreviewState.hoverTimer);
      scrollImgPreviewState.hoverTimer = null;
    }
    if (scrollImgPreviewState.closeTimer) {
      clearTimeout(scrollImgPreviewState.closeTimer);
      scrollImgPreviewState.closeTimer = null;
    }
    const preview = document.getElementById('scrollImgPreview');
    const srcEl = scrollImgPreviewState.el;
    scrollImgPreviewState.el = null;
    scrollImgPreviewState.info = null;
    if (!preview) return;
    preview.style.pointerEvents = 'none';
    if (immediate || !srcEl || !srcEl.isConnected) {
      preview.style.display = 'none';
      return;
    }
    const r = srcEl.getBoundingClientRect();
    preview.style.left = r.left + 'px';
    preview.style.width = r.width + 'px';
    preview.style.top = r.top + 'px';
    preview.style.height = r.height + 'px';
    preview.style.backgroundPosition = 'center 10%';
    scrollImgPreviewState.closeTimer = setTimeout(() => {
      scrollImgPreviewState.closeTimer = null;
      preview.style.display = 'none';
    }, 280);
  }

  function openScrollImgPreview(info) {
    if (!info || !info.el) return;
    const el = info.el;
    if (document.body.classList.contains('asset-blur') && !el.classList.contains('revealed') && !(info.imgEl && info.imgEl.classList.contains('revealed'))) return;
    const preview = document.getElementById('scrollImgPreview');
    if (!preview) return;
    const bg = info.bgCss || getComputedStyle(el).backgroundImage;
    if (!bg || bg === 'none') return;
    if (scrollImgPreviewState.closeTimer) {
      clearTimeout(scrollImgPreviewState.closeTimer);
      scrollImgPreviewState.closeTimer = null;
    }
    const r = el.getBoundingClientRect();
    const vh = window.innerHeight || 0;
    if (!vh || !r.width || !r.height) return;
    const natW = info.natW || 0;
    const natH = info.natH || 0;
    const targetH = (natW > 0 && natH > 0)
      ? Math.min(vh - 28, Math.max(r.height * 1.45, r.width * (natH / natW)))
      : Math.min(vh - 28, Math.max(r.height * 1.85, r.width * 1.55));
    if (targetH <= r.height + 12) return;
    const endTop = Math.max(14, (r.top + targetH > vh - 14) ? (vh - 14 - targetH) : r.top);

    scrollImgPreviewState.el = el;
    scrollImgPreviewState.info = info;
    const savedTrans = preview.style.transition;
    preview.style.transition = 'none';
    preview.style.backgroundImage = bg;
    preview.style.backgroundSize = (natW > 0 && natH > 0 && natW > natH * 1.15) ? 'contain' : 'cover';
    preview.style.backgroundColor = 'var(--surface)';
    preview.style.left = r.left + 'px';
    preview.style.width = r.width + 'px';
    preview.style.top = r.top + 'px';
    preview.style.height = r.height + 'px';
    preview.style.backgroundPosition = 'center 10%';
    preview.style.display = 'block';
    void preview.offsetWidth;
    preview.style.transition = savedTrans || '';
    preview.style.top = endTop + 'px';
    preview.style.height = targetH + 'px';
    preview.style.backgroundPosition = 'center 5%';
    preview.style.pointerEvents = 'auto';
  }

  function scheduleScrollImgPreview(info) {
    if (!info || !info.el || !info.isCropped) return;
    if (scrollImgPreviewState.hoverTimer) {
      clearTimeout(scrollImgPreviewState.hoverTimer);
      scrollImgPreviewState.hoverTimer = null;
    }
    const targetEl = info.el;
    const h0 = targetEl.getBoundingClientRect().height;
    scrollImgPreviewState.hoverTimer = setTimeout(() => {
      scrollImgPreviewState.hoverTimer = null;
      if (!targetEl.isConnected || isBookMode()) return;
      if (!targetEl.matches(':hover')) return;
      if (targetEl.getBoundingClientRect().height > h0 + 4) return;
      openScrollImgPreview(info);
    }, 140);
  }

  let chatImgLightboxState = { items: [], index: 0 };

  function sanitizeLightboxSrc(u) {
    return safeImgSrc(u) || (/^https?:\/\//i.test(String(u || '')) ? String(u) : '');
  }

  function renderChatImgLightbox() {
    const lb = document.getElementById('chatImgLightbox');
    if (!lb) return;
    const items = chatImgLightboxState.items || [];
    if (!items.length) {
      lb.style.display = 'none';
      lb.innerHTML = '';
      return;
    }
    const idx = Math.max(0, Math.min(items.length - 1, Number(chatImgLightboxState.index) || 0));
    chatImgLightboxState.index = idx;
    const currentSrc = items[idx];
    const navHtml = items.length > 1
      ? '<button type="button" class="chat-img-lightbox-nav prev" data-lb-nav="-1" aria-label="이전 삽화" title="이전 (←)">‹</button>' +
        '<button type="button" class="chat-img-lightbox-nav next" data-lb-nav="1" aria-label="다음 삽화" title="다음 (→)">›</button>' +
        '<div class="chat-img-lightbox-counter">' + (idx + 1) + ' / ' + items.length + '</div>'
      : '';
    lb.innerHTML =
      '<button type="button" class="chat-img-lightbox-close" data-lb-close="1" aria-label="닫기" title="닫기 (Esc)">✕</button>' +
      navHtml +
      '<img src="' + esc(currentSrc) + '" alt="" />';
    lb.style.display = 'flex';
  }

  function stepChatImgLightbox(delta) {
    const items = chatImgLightboxState.items || [];
    if (items.length <= 1) return;
    const lb = document.getElementById('chatImgLightbox');
    if (!lb || lb.style.display === 'none') return;
    const len = items.length;
    chatImgLightboxState.index = ((chatImgLightboxState.index + delta) % len + len) % len;
    renderChatImgLightbox();
  }

  function closeChatImgLightbox() {
    chatImgLightboxState = { items: [], index: 0 };
    const lb = document.getElementById('chatImgLightbox');
    if (!lb) return;
    lb.style.display = 'none';
    lb.innerHTML = '';
  }

  function openChatImgLightbox(src, opts) {
    const safe = sanitizeLightboxSrc(src);
    const rawItems = (opts && Array.isArray(opts.items)) ? opts.items : [];
    const items = rawItems.map(sanitizeLightboxSrc).filter(Boolean);
    if (!items.length && !safe) return;
    const nextItems = items.length ? items : [safe];
    let nextIdx = 0;
    if (items.length && opts && typeof opts.index === 'number' && Number.isFinite(opts.index)) {
      nextIdx = Math.max(0, Math.min(items.length - 1, Math.floor(opts.index)));
    } else if (safe && items.length) {
      const foundIdx = items.indexOf(safe);
      nextIdx = foundIdx >= 0 ? foundIdx : 0;
    }
    closeScrollImgPreview(true);
    chatImgLightboxState = { items: nextItems, index: nextIdx };
    renderChatImgLightbox();
  }

  function getBookSpreadScrollLeft(spreadIdx) {
    const idx = Math.max(0, Number(spreadIdx) || 0);
    const firstCol = idx * (bookSinglePage ? 1 : 2);
    if (typeof bookColOffsets[firstCol] === 'number' && Number.isFinite(bookColOffsets[firstCol])) {
      return Math.max(0, bookColOffsets[firstCol]);
    }
    return Math.max(0, Math.round(firstCol * (bookColStep || bookSpreadStride)));
  }

  function setBookViewportScrollLeft(vp, leftPx) {
    if (!vp) return;
    if (bookScrollSnapTimer) { clearTimeout(bookScrollSnapTimer); bookScrollSnapTimer = null; }
    if (bookScrollGuardTimer) { clearTimeout(bookScrollGuardTimer); bookScrollGuardTimer = null; }
    const maxScroll = Math.max(0, (vp.scrollWidth || 0) - (vp.clientWidth || 0));
    const targetLeft = Math.min(maxScroll, Math.max(0, Math.round(leftPx)));
    bookScrollGuardLock = true;
    vp.scrollLeft = targetLeft;
    bookScrollGuardTimer = setTimeout(() => {
      bookScrollGuardTimer = null;
      bookScrollGuardLock = false;
    }, 90);
  }

  function goToBookSpread(nextIdx, animate = false, fromLayout = false) {
    closeBookImgPreview(true);
    const vp = document.getElementById('bookViewport');
    const flipLeaf = document.getElementById('flipLeaf');
    if (!vp) return;
    const prev = bookSpreadIdx < 0 ? 0 : bookSpreadIdx;
    if (!fromLayout) {
      bookAnchorMode = 'manual';
      bookDesiredSpreadIdx = Math.max(0, nextIdx);
    }
    const clamped = Math.max(0, Math.min(bookTotalSpreads - 1, nextIdx));
    bookSpreadIdx = clamped;

    setBookViewportScrollLeft(vp, getBookSpreadScrollLeft(bookSpreadIdx));
    updateBookNavUI();

    const now = typeof performance !== 'undefined' && performance.now ? performance.now() : Date.now();
    const isRapidFlip = (now - lastBookFlipAt) < 110;
    if (animate && flipLeaf && clamped !== prev) {
      lastBookFlipAt = now;
      cancelBookFlipAnim(flipLeaf);
      if (!isRapidFlip) {
        const dirClass = clamped > prev ? 'flip-next' : 'flip-prev';
        flipLeaf.classList.add(dirClass);
        if (typeof flipLeaf.animate === 'function') {
          const shiftX = clamped > prev ? '-16%' : '16%';
          try {
            const anim = flipLeaf.animate(
              [
                { opacity: 0.32, transform: 'translate3d(0,0,0) scaleX(1)' },
                { opacity: 0, transform: 'translate3d(' + shiftX + ',0,0) scaleX(0.35)' },
              ],
              { duration: 180, easing: 'cubic-bezier(0.22, 1, 0.36, 1)', fill: 'none' }
            );
            anim.onfinish = () => {
              if (flipLeaf) flipLeaf.classList.remove('flip-next', 'flip-prev');
            };
            anim.oncancel = () => {
              if (flipLeaf) flipLeaf.classList.remove('flip-next', 'flip-prev');
            };
          } catch (_) {
            flipLeaf.classList.remove('flip-next', 'flip-prev');
          }
        } else {
          requestAnimationFrame(() => {
            if (!flipLeaf) return;
            flipLeaf.classList.add('css-anim');
            bookFlipEndTimer = setTimeout(() => {
              bookFlipEndTimer = null;
              flipLeaf.classList.remove('flip-next', 'flip-prev', 'css-anim');
            }, 190);
          });
        }
      }
    } else if (flipLeaf) {
      cancelBookFlipAnim(flipLeaf);
    }
  }

  function prepareBookPaginationBlocks(cols, colH) {
    if (!cols || !cols.querySelectorAll || !(colH > 0)) return;
    // Phase 1 (Write batch): reset previous pagination attributes
    cols.querySelectorAll('[data-rs-book-atomic], [data-rs-book-inline-block], [data-rs-book-breakable], [data-rs-book-flow], [data-rs-book-flow-block], [data-rs-book-scaled]').forEach((el) => {
      if (el.hasAttribute('data-rs-book-atomic')) el.removeAttribute('data-rs-book-atomic');
      if (el.hasAttribute('data-rs-book-inline-block')) el.removeAttribute('data-rs-book-inline-block');
      if (el.hasAttribute('data-rs-book-breakable')) el.removeAttribute('data-rs-book-breakable');
      if (el.hasAttribute('data-rs-book-flow')) el.removeAttribute('data-rs-book-flow');
      if (el.hasAttribute('data-rs-book-flow-block')) el.removeAttribute('data-rs-book-flow-block');
      if (el.hasAttribute('data-rs-book-scaled')) {
        el.removeAttribute('data-rs-book-scaled');
        el.style.zoom = '';
      }
    });

    // Phase 2 (Read-only pass): measure and classify without writing to DOM
    const mediaSel = 'img, picture, figure, video, canvas, svg, .msg-img-wrap, .image-container, [data-rs-bg-img="1"], [data-rs-asset-fit-box="1"], [data-rs-asset-fit-bg="1"], .am-illustration-projection, .x-risu-am-illustration-projection, .x-risu-am-illustration-slot, .am-image, .x-risu-am-image, .am-generated-image, .x-risu-am-generated-image';
    const mediaAnchors = Array.from(cols.querySelectorAll(mediaSel));
    cols.querySelectorAll('.rs-bot-html div, .rs-bot-html span, .rs-bot-html a, .rs-bot-html section, .rs-bot-html article').forEach((el) => {
      if (el.querySelector && el.querySelector('img, picture, video, canvas, svg')) return;
      if ((el.textContent || '').trim().length > 80) return;
      let cs = null;
      try { cs = typeof getComputedStyle === 'function' ? getComputedStyle(el) : null; } catch (_) {}
      if (cs && extractCssBgImageUrl(cs.backgroundImage)) {
        mediaAnchors.push(el);
      }
    });

    const isBoundary = (el) => !el || el === cols || (el.classList && (
      el.classList.contains('rs-bot-html') ||
      el.classList.contains('book-char-block') ||
      el.classList.contains('book-user-block') ||
      el.classList.contains('book-columns')
    ));
    const majorMediaSel = 'img, picture, video, canvas, .image-container, [data-rs-bg-img="1"], [data-rs-asset-fit-bg="1"]';

    const atomicSet = new Set();
    const inlineBlockSet = new Set();
    for (const anchor of mediaAnchors) {
      if (anchor.closest && anchor.closest('.turn-tts-btn, .msg-actions, .book-turn-tag, button')) continue;
      let cardRoot = anchor;
      let anc = anchor.parentElement;
      for (let hops = 0; hops < 5 && anc && !isBoundary(anc); hops += 1) {
        if (!anc.tagName || !/^(DIV|FIGURE|SECTION|ARTICLE|A|ASIDE|SPAN|P|LI)$/.test(anc.tagName)) break;
        if (anc.querySelector && anc.querySelector('hr, .book-turn-tag, .msg-actions')) break;
        if ((anc.textContent || '').trim().length > 160) break;
        let hasLongProse = false;
        if (anc.querySelectorAll) {
          for (const seg of anc.querySelectorAll('.rs-prose-seg')) {
            if ((seg.textContent || '').trim().length > 40) { hasLongProse = true; break; }
          }
          if (!hasLongProse) {
            for (const pEl of anc.querySelectorAll('p')) {
              if ((pEl.textContent || '').trim().length > 80) { hasLongProse = true; break; }
            }
          }
        }
        if (hasLongProse) break;
        const majorMedia = anc.querySelectorAll
          ? Array.from(anc.querySelectorAll(majorMediaSel)).filter((m) => !(m.closest && m.closest('.turn-tts-btn, .msg-actions, .book-turn-tag, button')))
          : [];
        if (majorMedia.length > 1) {
          let ancCs = null;
          try { ancCs = typeof getComputedStyle === 'function' ? getComputedStyle(anc) : null; } catch (_) {}
          const isRow = ancCs && (ancCs.display === 'flex' || ancCs.display === 'inline-flex' || ancCs.display === 'grid' || ancCs.display === 'inline-grid') && !/^column/i.test(ancCs.flexDirection || '');
          if (!isRow || (anc.offsetHeight || 0) > colH * 0.78) break;
        }
        cardRoot = anc;
        anc = anc.parentElement;
      }
      atomicSet.add(cardRoot);
      if (typeof getComputedStyle === 'function') {
        try {
          if (getComputedStyle(cardRoot).display === 'inline') {
            inlineBlockSet.add(cardRoot);
          }
        } catch (_) {}
      }
    }

    const breakableList = [];
    cols.querySelectorAll('.book-user-block, .leave-hud-card, .leave-ooc-card, .rs-bot-html details').forEach((el) => {
      if (Math.max(el.offsetHeight || 0, el.scrollHeight || 0) > colH * 0.82) {
        breakableList.push(el);
      }
    });

    const hasAtomicAnc = (el) => {
      let cur = el.parentElement;
      while (cur && cur !== cols) {
        if (atomicSet.has(cur)) return true;
        cur = cur.parentElement;
      }
      return false;
    };
    const flowList = [];
    const flowBlockList = [];
    cols.querySelectorAll('.rs-bot-html div, .rs-bot-html section, .rs-bot-html article, .rs-bot-html blockquote, .rs-bot-html main').forEach((el) => {
      if (atomicSet.has(el) || hasAtomicAnc(el)) return;
      if (el.closest && el.closest('[data-rs-asset-fit-box="1"], .leave-hud-card, .leave-ooc-card')) return;
      const txtLen = (el.textContent || '').trim().length;
      const boxH = Math.max(el.offsetHeight || 0, el.scrollHeight || 0);
      if (txtLen <= 140 && boxH <= colH * 0.78) return;
      let cs = null;
      try { cs = typeof getComputedStyle === 'function' ? getComputedStyle(el) : null; } catch (_) {}
      if (!cs) return;
      const ovBlocked = /^(hidden|clip|auto|scroll)$/.test(cs.overflow || '') || /^(hidden|clip|auto|scroll)$/.test(cs.overflowY || '');
      const containBlocked = Boolean(cs.contain && cs.contain !== 'none');
      if (ovBlocked || containBlocked) {
        flowList.push(el);
      }
      if ((cs.display === 'flex' || cs.display === 'inline-flex') && /^column/i.test(cs.flexDirection || '') && boxH > colH * 0.78) {
        flowBlockList.push(el);
      }
    });

    // Phase 3 (Write batch): apply attributes in one pass
    for (const el of atomicSet) el.setAttribute('data-rs-book-atomic', '1');
    for (const el of inlineBlockSet) el.setAttribute('data-rs-book-inline-block', '1');
    for (const el of breakableList) el.setAttribute('data-rs-book-breakable', '1');
    for (const el of flowList) el.setAttribute('data-rs-book-flow', '1');
    for (const el of flowBlockList) {
      el.setAttribute('data-rs-book-flow', '1');
      el.setAttribute('data-rs-book-flow-block', '1');
    }

    // Phase 4 (Read batch then write batch): scale oversized top-level atomic blocks
    const scaleQueue = [];
    for (const el of atomicSet) {
      if (hasAtomicAnc(el)) continue;
      let totalH = Math.max(el.offsetHeight || 0, el.scrollHeight || 0);
      if (el.getClientRects) {
        const rects = el.getClientRects();
        if (rects.length > 1) {
          let rectSum = 0;
          for (let i = 0; i < rects.length; i += 1) rectSum += rects[i].height || 0;
          totalH = Math.max(totalH, rectSum);
        }
      }
      if (totalH > colH - 12) {
        const scale = Math.max(0.45, Math.min(0.98, (colH - 16) / totalH));
        scaleQueue.push([el, scale.toFixed(3)]);
      }
    }
    for (const [el, zoomVal] of scaleQueue) {
      el.style.zoom = zoomVal;
      el.setAttribute('data-rs-book-scaled', '1');
    }
  }

  function layoutBookSpreads(jumpAuto = false) {
    const frame = document.getElementById('bookFrame');
    const vp = document.getElementById('bookViewport');
    const cols = document.getElementById('bookColumns');
    if (!frame || !vp || !cols) return;
    const frameW = frame.clientWidth;
    if (!frameW || frameW < 100) return;

    const frRect = frame.getBoundingClientRect();
    cachedBookFrameRect = { left: frRect.left, width: frRect.width || frameW };

    const singleNext = frameW < 700;
    const colsPerSpread = singleNext ? 1 : 2;
    const colGap = singleNext ? 32 : 84;
    const sideMargin = singleNext ? 36 : 84;
    const colW = Math.floor(Math.max(180, (frameW - sideMargin - colGap * (colsPerSpread - 1)) / colsPerSpread) / 4) * 4;
    const evenW = colW * colsPerSpread + colGap * (colsPerSpread - 1);

    const vpCs = typeof getComputedStyle === 'function' ? getComputedStyle(vp) : null;
    const vpPadY = vpCs ? ((parseFloat(vpCs.paddingTop) || 0) + (parseFloat(vpCs.paddingBottom) || 0)) : 0;
    const colH = Math.max(160, Math.floor(vp.clientHeight - vpPadY));
    const layoutSig = [frameW, colH, singleNext ? 1 : 0, cols.scrollWidth, cols.children.length, uiPref.font, uiPref.fsize, uiPref.lh, uiPref.assetFit, uiPref.assetFitScale].join('|');
    if (!jumpAuto && layoutSig === lastBookLayoutSig) return;

    const oldPad = document.getElementById('bookEndPad');
    if (oldPad) oldPad.remove();

    bookSinglePage = singleNext;
    frame.classList.toggle('single-page', bookSinglePage);
    vp.style.width = evenW + 'px';
    cols.style.width = evenW + 'px';
    cols.style.height = colH + 'px';
    cols.style.setProperty('--book-col-h', colH + 'px');
    cols.style.columnWidth = colW + 'px';
    cols.style.columnCount = String(colsPerSpread);
    cols.style.columnGap = colGap + 'px';
    cols.style.columnFill = 'auto';

    prepareBookPaginationBlocks(cols, colH);

    const theoColStep = colW + colGap;
    const vpRect = vp.getBoundingClientRect();
    const fullWidthSamples = [];
    const stepSamples = [];
    let maxContentCol = 0;
    cols.querySelectorAll('.book-char-block, .book-user-block, .rs-chat-end-float').forEach((el) => {
      const rects = el.getClientRects ? el.getClientRects() : [el.getBoundingClientRect()];
      for (let i = 0; i < rects.length; i++) {
        const r = rects[i];
        if (!r || r.width < 2 || r.height < 2) continue;
        const absLeft = (r.left - vpRect.left) + vp.scrollLeft;
        if (absLeft < -8) continue;
        const cIdx = Math.round(absLeft / theoColStep);
        if (cIdx < 0) continue;
        if (cIdx > maxContentCol) maxContentCol = cIdx;
        if (Math.abs(r.width - colW) > 3) continue;
        if (Math.abs(absLeft - cIdx * theoColStep) > Math.max(3, cIdx * 0.12)) continue;
        fullWidthSamples.push([cIdx, Math.max(0, Math.floor(absLeft))]);
        if (cIdx >= 2) stepSamples.push(absLeft / cIdx);
      }
    });
    let actualColStep = theoColStep;
    if (stepSamples.length > 0) {
      stepSamples.sort((a, b) => a - b);
      const med = stepSamples[Math.floor(stepSamples.length / 2)];
      if (Math.abs(med - theoColStep) <= 0.5) actualColStep = med;
    }
    const measured = [];
    for (let i = 0; i < fullWidthSamples.length; i++) {
      const cIdx = fullWidthSamples[i][0];
      const floored = fullWidthSamples[i][1];
      if (Math.abs(floored - cIdx * actualColStep) <= 3) {
        if (measured[cIdx] === undefined || floored < measured[cIdx]) measured[cIdx] = floored;
      }
    }
    bookColOffsets = measured;
    bookColStep = actualColStep;
    bookSpreadStride = actualColStep * colsPerSpread;
    const estPagesFromWidth = Math.max(1, Math.ceil((cols.scrollWidth - 4) / actualColStep));
    bookTotalPages = Math.max(1, maxContentCol + 1, estPagesFromWidth);
    bookTotalSpreads = Math.max(1, Math.ceil(bookTotalPages / colsPerSpread));

    if (!bookSinglePage && (bookTotalPages % 2 === 1)) {
      const pad = document.createElement('div');
      pad.id = 'bookEndPad';
      pad.style.cssText = 'break-before:column; -webkit-column-break-before:always; height:1px; width:100%; pointer-events:none;';
      cols.appendChild(pad);
    } else if (cols.scrollWidth < (bookTotalSpreads - 1) * bookSpreadStride + evenW - 2) {
      const pad = document.createElement('div');
      pad.id = 'bookEndPad';
      pad.style.cssText = 'width:100%; height:1px; pointer-events:none;';
      cols.appendChild(pad);
    }

    lastBookLayoutSig = [frameW, colH, singleNext ? 1 : 0, cols.scrollWidth, cols.children.length, uiPref.font, uiPref.fsize, uiPref.lh, uiPref.assetFit, uiPref.assetFitScale].join('|');

    if (bookAnchorMode === 'last-user') {
      const msgs = (lastState && lastState.snapshot && lastState.snapshot.messages) || [];
      let targetSpread = 0;
      if (msgs.length > 1) {
        const userBlocks = cols.querySelectorAll('.book-user-block');
        const targetEl = userBlocks.length ? userBlocks[userBlocks.length - 1] : cols.querySelector('.book-char-block:last-of-type');
        if (targetEl) {
          const tRect = (targetEl.getClientRects && targetEl.getClientRects()[0]) || targetEl.getBoundingClientRect();
          const absLeft = (tRect.left - vpRect.left) + vp.scrollLeft;
          const targetCol = Math.max(0, Math.round(absLeft / actualColStep));
          targetSpread = Math.floor(targetCol / colsPerSpread);
        } else {
          targetSpread = bookTotalSpreads - 1;
        }
      }
      bookDesiredSpreadIdx = targetSpread;
      goToBookSpread(targetSpread, false, true);
      return;
    }
    const target = bookDesiredSpreadIdx >= 0 ? bookDesiredSpreadIdx : (bookSpreadIdx < 0 ? 0 : bookSpreadIdx);
    goToBookSpread(target, false, true);
  }

  function flipBook(delta) {
    const base = bookSpreadIdx < 0 ? 0 : bookSpreadIdx;
    const next = Math.max(0, Math.min(bookTotalSpreads - 1, base + delta));
    if (next === base) return;
    goToBookSpread(next, true);
  }

