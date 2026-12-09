// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
  function captureCheckedBotIds() {
    const ids = [];
    document.querySelectorAll('#tab-chat .rs-bot-html input[type="checkbox"]:checked').forEach((el) => {
      if (el.id) ids.push(el.id);
    });
    if (botMenuExpanded) {
      document.querySelectorAll('#bookBotOverlay .rs-bot-html input[type="checkbox"]:checked, #bookBotOverlay .rs-bot-html input[type="radio"]:checked').forEach((el) => {
        if (el.id) ids.push(el.id);
      });
    }
    return ids;
  }

  function restoreCheckedBotIds(ids) {
    if (!ids || !ids.length) return;
    for (const id of ids) {
      const el = document.getElementById(id);
      if (el && (el.type === 'checkbox' || el.type === 'radio')) el.checked = true;
    }
  }

  let lastBotOverlaySig = '';
  let cachedBotFabWidth = 0;

  function collapseBotOverlayPanels(overlay) {
    if (!overlay) return;
    overlay.querySelectorAll('input[type="checkbox"]:checked').forEach((chk) => {
      chk.checked = false;
    });
    overlay.querySelectorAll('input[type="radio"]').forEach((rad) => {
      const def = Boolean(rad.defaultChecked);
      if (rad.checked !== def) rad.checked = def;
    });
  }

  function syncBotMenuVisibility() {
    const overlay = document.getElementById('bookBotOverlay');
    const fab = document.getElementById('botMenuFab');
    if (!overlay || !fab) return;
    const fabCol = overlay.querySelector('[data-rs-bot-fab="1"]:not([data-rs-bot-custom-pos="1"])') || overlay.querySelector('[data-rs-bot-fab="1"]');
    if (!fabCol || currentTab !== 'chat') {
      fab.style.display = 'none';
      overlay.classList.add('bot-menu-collapsed');
      if (!botMenuExpanded) collapseBotOverlayPanels(overlay);
      return;
    }

    fab.style.display = 'inline-flex';
    overlay.classList.toggle('bot-menu-collapsed', !botMenuExpanded);
    if (!botMenuExpanded) collapseBotOverlayPanels(overlay);
    if (botMenuExpanded && !cachedBotFabWidth) {
      const w = fabCol.offsetWidth;
      if (w >= 42 && w <= 72) cachedBotFabWidth = w;
    }
    if (cachedBotFabWidth) fab.style.setProperty('--bot-fab-w', cachedBotFabWidth + 'px');
    else fab.style.removeProperty('--bot-fab-w');

    fab.classList.toggle('expanded', botMenuExpanded);
    const icEl = fab.querySelector('.bmf-ic');
    const lbEl = fab.querySelector('.bmf-lb');
    if (icEl && lbEl) {
      icEl.textContent = botMenuExpanded ? '▸' : '☰';
      lbEl.textContent = botMenuExpanded ? '접기' : '메뉴';
    }
  }

  document.getElementById('botMenuFab').onclick = (e) => {
    if (e) e.stopPropagation();
    botMenuExpanded = !botMenuExpanded;
    syncBotMenuVisibility();
  };

  function hoistBotFixedWidgets(rootEl) {
    const overlay = document.getElementById('bookBotOverlay');
    if (!overlay || !rootEl) return;

    const bgHostEl = document.getElementById('botBgHost');
    const snap = (lastState && lastState.snapshot) || null;
    const matchedContainers = Array.from(rootEl.querySelectorAll('.rs-bot-html')).filter((c) => containerHasBotFixedMenu(c, bgHostEl));
    const hasInlineFixed = matchedContainers.length > 0;
    const nextOverlaySig = JSON.stringify([
      snap ? snap.charIndex : -1,
      snap ? snap.chatIndex : -1,
      Boolean(uiPref.richHtml),
      snap && snap.botWidgetHtml ? hashStr(snap.botWidgetHtml) : '',
      snap && snap.backgroundHtml ? hashStr(snap.backgroundHtml) : '',
      snap && snap.assetMap ? hashStr(JSON.stringify(snap.assetMap)) : '',
      hasInlineFixed ? lastChatRenderSig : '',
    ]);

    if (nextOverlaySig !== lastBotOverlaySig || (hasInlineFixed && !overlay.children.length)) {
      lastBotOverlaySig = nextOverlaySig;
      cachedBotFabWidth = 0;
      overlay.innerHTML = '';

      const extractFixedFromContainer = (container) => {
        if (!container || !containerHasBotFixedMenu(container, bgHostEl)) return;
        const styleFixedSet = extractFixedMenuSelectorsFromStyles(container, bgHostEl === container ? null : bgHostEl);
        const hostWrap = document.createElement('div');
        hostWrap.className = 'rs-bot-html';
        let moved = false;
        let hasFabAttr = false;
        const seenStText = new Set();
        for (const stRoot of [bgHostEl, container]) {
          if (!stRoot || !stRoot.querySelectorAll) continue;
          stRoot.querySelectorAll('style').forEach((stEl) => {
            const t = stEl.textContent || '';
            if (t && !seenStText.has(t)) {
              seenStText.add(t);
              hostWrap.appendChild(stEl.cloneNode(true));
            }
          });
        }
        const containsFixedTarget = (node) => {
          if (!node || !node.querySelector) return false;
          if (node.querySelector(BOT_FIXED_CLASS_SEL)) return true;
          for (const fx of styleFixedSet) {
            if (node.contains && node.contains(fx)) return true;
          }
          let inlineFixed = false;
          node.querySelectorAll('[style*="fixed" i]').forEach((sEl) => {
            if (!isPassiveFullViewportBg(sEl)) inlineFixed = true;
          });
          return inlineFixed;
        };
        const PANEL_OR_OVERLAY_RE = /(?:side-panel|drawer|panel|modal|sheet|popup|dialog|overlay|backdrop)/i;
        const tagWrapperFixedKids = (wrapper) => {
          for (const sub of Array.from(wrapper.querySelectorAll('*') || [])) {
            if (sub.closest && sub.closest('[data-rs-bot-panel="1"]')) continue;
            const subCls = typeof sub.className === 'string' ? sub.className : '';
            const subTag = (sub.tagName || '').toLowerCase();
            if (/backdrop|overlay/i.test(subCls)) {
              sub.setAttribute('data-rs-bot-fixed', '1');
              sub.setAttribute('data-rs-bot-panel', '1');
              continue;
            }
            if (subTag === 'button' || subTag === 'label' || sub.getAttribute('risu-btn') || sub.getAttribute('risu-trigger')) {
              sub.setAttribute('data-rs-bot-fixed', '1');
            }
            const isPanelOrDrawer = /(?:side-panel|drawer|panel|modal|sheet|popup|dialog)/i.test(subCls);
            if (isPanelOrDrawer) {
              sub.setAttribute('data-rs-bot-fixed', '1');
              sub.setAttribute('data-rs-bot-panel', '1');
              if (/(?:^|\s)(?:hy-open|open|is-open)(?:\s|$)/i.test(subCls)) {
                sub.setAttribute('data-rs-bot-custom-pos', '1');
                botMenuExpanded = true;
              }
              continue;
            }
            if (styleFixedSet.has(sub) || /(?:buttons-container|floating)/i.test(subCls) || /position\s*:\s*fixed/i.test(sub.getAttribute('style') || '')) {
              sub.setAttribute('data-rs-bot-fab', '1');
              sub.setAttribute('data-rs-bot-fixed', '1');
              if (!/(?:buttons-container|floating)/i.test(subCls)) sub.setAttribute('data-rs-bot-custom-pos', '1');
              hasFabAttr = true;
            }
          }
        };
        const collectFromParent = (parent) => {
          for (const ch of Array.from(parent.children || [])) {
            const tag = (ch.tagName || '').toLowerCase();
            const cls = typeof ch.className === 'string' ? ch.className : '';
            if (tag === 'style') continue;
            if (tag === 'input' && (ch.type === 'checkbox' || ch.type === 'radio')) {
              hostWrap.appendChild(ch);
              moved = true;
            } else if (isSelfContainedFixedUiWrapper(ch, styleFixedSet)) {
              ch.setAttribute('data-rs-bot-fixed', '1');
              hostWrap.appendChild(ch);
              tagWrapperFixedKids(ch);
              moved = true;
            } else if (isBotFixedMenuElement(ch, styleFixedSet)) {
              const isNamedFab = /(?:buttons-container|floating)/i.test(cls);
              const isOverlayOrPanel = PANEL_OR_OVERLAY_RE.test(cls);
              ch.setAttribute('data-rs-bot-fixed', '1');
              if (isOverlayOrPanel) {
                ch.setAttribute('data-rs-bot-panel', '1');
              }
              if (isNamedFab) {
                ch.setAttribute('data-rs-bot-fab', '1');
                hasFabAttr = true;
              } else if (!isOverlayOrPanel && (styleFixedSet.has(ch) || /position\s*:\s*fixed/i.test(ch.getAttribute('style') || ''))) {
                ch.setAttribute('data-rs-bot-fab', '1');
                ch.setAttribute('data-rs-bot-custom-pos', '1');
                hasFabAttr = true;
              }
              hostWrap.appendChild(ch);
              moved = true;
            } else if (containsFixedTarget(ch)) {
              collectFromParent(ch);
            } else if (PANEL_OR_OVERLAY_RE.test(cls)) {
              ch.setAttribute('data-rs-bot-fixed', '1');
              ch.setAttribute('data-rs-bot-panel', '1');
              hostWrap.appendChild(ch);
              moved = true;
            }
          }
        };
        collectFromParent(container);
        if (moved && !hasFabAttr) {
          const fallbackBar = hostWrap.querySelector('div, nav, aside, section, label, button');
          if (fallbackBar && !/(?:side-panel|drawer|modal)/i.test(fallbackBar.className || '') && !/overlay/i.test(fallbackBar.className || '')) {
            fallbackBar.setAttribute('data-rs-bot-fab', '1');
          }
        }
        if (moved) overlay.appendChild(hostWrap);
      };

      if (matchedContainers.length > 0) {
        const winner = matchedContainers[matchedContainers.length - 1];
        extractFixedFromContainer(winner);
      }

      if (uiPref.richHtml && snap && !overlay.querySelector('[data-rs-bot-fab="1"]')) {
        if (snap.botWidgetHtml) {
          const tmp = document.createElement('div');
          tmp.className = 'rs-bot-html';
          tmp.innerHTML = renderBotRichHtml(snap.botWidgetHtml, snap.assetMap);
          extractFixedFromContainer(tmp);
        }
        if (!overlay.querySelector('[data-rs-bot-fab="1"]') && snap.backgroundHtml && /(?:fixed|<style|<input|<label|<button|risu-trigger|risu-btn|<details|buttons-container|side-panel|floating)/i.test(snap.backgroundHtml)) {
          const tmpBg = document.createElement('div');
          tmpBg.className = 'rs-bot-html';
          tmpBg.innerHTML = renderBotRichHtml(snap.backgroundHtml, snap.assetMap);
          extractFixedFromContainer(tmpBg);
        }
      }
    }

    // Never allow duplicate un-collapsed bot menu copies to remain inside chat bubbles or background host
    for (const c of matchedContainers) {
      stripBotFixedMenuNodes(c);
    }
    stripBotFixedMenuNodes(document.getElementById('botBgHost'));
    const hoistedInputIds = new Set();
    overlay.querySelectorAll('input[type="checkbox"][id], input[type="radio"][id]').forEach((inp) => {
      if (inp.id) hoistedInputIds.add(inp.id);
    });
    if (hoistedInputIds.size > 0) {
      for (const dupRoot of [bgHostEl, rootEl]) {
        if (!dupRoot || !dupRoot.querySelectorAll) continue;
        dupRoot.querySelectorAll('input[type="checkbox"][id], input[type="radio"][id]').forEach((inp) => {
          if (inp.id && hoistedInputIds.has(inp.id)) inp.remove();
        });
      }
    }

    const fixedStyleEls = rootEl.querySelectorAll('.rs-bot-html [style*="fixed" i]');
    if (fixedStyleEls.length && typeof window.getComputedStyle === 'function') {
      const vw = window.innerWidth || 0;
      const vh = window.innerHeight || 0;
      fixedStyleEls.forEach((el) => {
        if (el.querySelector && el.querySelector('button, a, input, select, textarea, label, [risu-trigger], [risu-btn]')) return;
        if ((el.textContent || '').trim().length > 20) return;
        const cs = window.getComputedStyle(el);
        if (cs && cs.position === 'fixed') {
          const rect = el.getBoundingClientRect();
          if (vw > 0 && vh > 0 && rect.width >= vw * 0.65 && rect.height >= vh * 0.65) {
            el.style.setProperty('position', 'absolute', 'important');
            el.style.setProperty('pointer-events', 'none', 'important');
            el.style.setProperty('z-index', '-1', 'important');
          }
        }
      });
    }

    syncBotMenuVisibility();
  }

  function isInteractiveBookTarget(target, rootEl) {
    if (!target || target.nodeType !== 1) return false;
    const sel = 'button, a, summary, input, select, textarea, label, audio, video, [role="button"], [role="link"], [onclick], [tabindex]:not([tabindex="-1"]), .msg-actions, .rs-am-footer-host, .rs-plugin-bubble-bar, .x-risu-am-illustration-footer, .x-risu-am-illustration-revision-controls, .x-risu-am-chat-history-edge-controls, .x-risu-am-image, .am-image, .x-risu-am-generated-image, .am-generated-image, .x-risu-am-illustration-projection, .am-illustration-projection, .x-risu-am-illustration-slot, .rs-chat-end-float, .rs-pfm-stage, .rs-chat-float-cfg-btn, .turn-tts-btn, .turn-tts-script-btn, .turn-tts-grp, .msg-img-wrap, .image-container, [data-rs-bg-img="1"], #bookImgPreview, [risu-btn], [risu-trigger], [x-risu-btn], [data-am-proxy], [data-am-illustration-action], [data-am-illustration-revision-action], [data-am-revision-action], [data-am-chat-history-action], [data-am-image-action], [data-am-viewer-action], [data-tts-msg], [data-tts-script-msg], [data-reroll-msg], [data-tr-key], [data-edit-msg], [data-branch-msg], [data-rollback-msg], [data-del-msg], [data-swipe-msg], [data-img-reveal], [data-fm-swipe], [data-chat-var-key]';
    if (target.closest(sel)) return true;
    const botRoot = target.closest('.rs-bot-html');
    if (!botRoot || typeof window.getComputedStyle !== 'function') return false;
    const hadZoneCls = rootEl && rootEl.classList && rootEl.classList.contains('book-zone-cursor');
    const prevInlineCursor = (rootEl && rootEl.style) ? rootEl.style.cursor : '';
    if (hadZoneCls) rootEl.classList.remove('book-zone-cursor');
    if (rootEl && rootEl.style && prevInlineCursor) rootEl.style.cursor = '';
    try {
      let cur = target;
      let hops = 0;
      while (cur && cur !== botRoot && cur !== rootEl && hops < 12) {
        if (cur.nodeType === 1) {
          try {
            if (window.getComputedStyle(cur).cursor === 'pointer') return true;
          } catch (_) {}
        }
        cur = cur.parentElement;
        hops += 1;
      }
      return false;
    } finally {
      if (hadZoneCls) rootEl.classList.add('book-zone-cursor');
      if (rootEl && rootEl.style && prevInlineCursor) rootEl.style.cursor = prevInlineCursor;
    }
  }

  function renderChat() {
    const box = document.getElementById('tab-chat');
    const snap = (lastState && lastState.snapshot) || {};
    const msgs = snap.messages || [];
    const checkedBotIds = captureCheckedBotIds();

    if (typeof snap.charIndex !== 'number' || snap.charIndex < 0) {
      syncChatBotStyles(null);
      box.innerHTML = '<div class="empty-hint"><span class="big">🏠</span>열려 있는 채팅방이 없습니다.<br>홈에서 봇과 채팅방을 골라 주세요.<div style="margin-top:14px;"><button type="button" class="btn" onclick="switchTab(&#39;home&#39;)">🏠 홈으로 가기</button></div></div>';
      return;
    }

    const collectedBotStyles = new Map();
    if (isBookMode()) {
      const singleInit = window.innerWidth < 700;
      lastBookLayoutSig = '';
      cachedBookFrameRect = null;
      const bookInnerHtml = renderBookContent(msgs, snap, collectedBotStyles);
      syncChatBotStyles(collectedBotStyles);
      box.innerHTML =
        '<div class="book-shell">' +
          '<div class="book-frame' + (singleInit ? ' single-page' : '') + '" id="bookFrame">' +
            '<div class="book-tap-zone book-tap-left" id="bookTapPrev" aria-label="이전 페이지"></div>' +
            '<div class="book-tap-zone book-tap-right" id="bookTapNext" aria-label="다음 페이지"></div>' +
            '<div class="book-viewport" id="bookViewport">' +
              '<div class="book-columns" id="bookColumns">' + bookInnerHtml + '</div>' +
            '</div>' +
            '<div class="book-img-preview" id="bookImgPreview"></div>' +
            '<div class="epub-flip-leaf" id="flipLeaf"></div>' +
          '</div>' +
          '<div class="book-jump-bar" id="bookJumpBar" style="display:none;">' +
            '<div class="book-jump-head">' +
              '<span>쪽수 이동</span>' +
              '<span id="bookJumpPreview">1 / 1 펼침</span>' +
            '</div>' +
            '<input type="range" class="book-jump-range" id="bookJumpRange" min="1" max="1" value="1" />' +
            '<div class="book-jump-row">' +
              '<button type="button" class="pill" id="bookJumpFirstBtn">처음</button>' +
              '<input type="number" class="f-inp" id="bookJumpInp" min="1" max="1" placeholder="쪽수" />' +
              '<button type="button" class="btn" id="bookJumpGoBtn">이동</button>' +
              '<button type="button" class="pill" id="bookJumpLastBtn">끝</button>' +
            '</div>' +
          '</div>' +
          '<div class="book-nav">' +
            '<button class="pill" id="bookPrevBtn">◀ 이전</button>' +
            '<button type="button" class="pill book-page-btn" id="bookPageJumpBtn" title="쪽수 이동">' +
              '<span id="bookPageLabel">1 / 1쪽</span>' +
              '<span style="font-size:10px; opacity:0.75;">▾</span>' +
            '</button>' +
            '<button class="pill" id="bookNextBtn">다음 ▶</button>' +
          '</div>' +
          '<div class="turn-ruler" id="bookTurnRuler"></div>' +
        '</div>';

      hoistBotFixedWidgets(document.getElementById('bookColumns'));
      applyCompactBotAssetFit(document.getElementById('bookColumns'));
      restoreCheckedBotIds(checkedBotIds);
      if (typeof renderChatFloatingControls === 'function') renderChatFloatingControls(true);

      document.getElementById('bookPrevBtn').onclick = () => flipBook(-1);
      document.getElementById('bookNextBtn').onclick = () => flipBook(1);
      document.getElementById('bookTurnRuler').onclick = (e) => {
        const tick = e.target.closest('[data-book-spread]');
        if (tick) goToBookSpread(Number(tick.getAttribute('data-book-spread')), true);
      };

      const jumpBar = document.getElementById('bookJumpBar');
      const jumpBtn = document.getElementById('bookPageJumpBtn');
      const jumpRange = document.getElementById('bookJumpRange');
      const jumpInp = document.getElementById('bookJumpInp');
      const jumpGoBtn = document.getElementById('bookJumpGoBtn');
      const jumpFirstBtn = document.getElementById('bookJumpFirstBtn');
      const jumpLastBtn = document.getElementById('bookJumpLastBtn');
      const setBookJumpOpen = (open) => {
        if (!jumpBar) return;
        jumpBar.style.display = open ? 'flex' : 'none';
        if (open) {
          updateBookNavUI();
          if (jumpInp) {
            const curPage = bookSinglePage ? (bookSpreadIdx + 1) : (bookSpreadIdx * 2 + 1);
            jumpInp.value = String(curPage);
            setTimeout(() => { try { jumpInp.focus(); jumpInp.select(); } catch (_) {} }, 20);
          }
        }
      };
      const submitBookPageJump = () => {
        const raw = Number(jumpInp && jumpInp.value);
        if (!Number.isFinite(raw)) return;
        const p = Math.max(1, Math.min(Math.max(1, bookTotalPages), Math.trunc(raw)));
        const sp = bookSinglePage ? (p - 1) : Math.floor((p - 1) / 2);
        goToBookSpread(sp, false);
        setBookJumpOpen(false);
      };
      if (jumpBar) jumpBar.onclick = (e) => e.stopPropagation();
      if (jumpBtn) jumpBtn.onclick = (e) => {
        e.stopPropagation();
        setBookJumpOpen(jumpBar && jumpBar.style.display === 'none');
      };
      if (jumpRange) jumpRange.oninput = () => {
        const sp = Math.max(0, Math.min(bookTotalSpreads - 1, Number(jumpRange.value) - 1));
        goToBookSpread(sp, false);
      };
      if (jumpGoBtn) jumpGoBtn.onclick = submitBookPageJump;
      if (jumpInp) jumpInp.onkeydown = (e) => {
        if (e.key === 'Enter') { e.preventDefault(); submitBookPageJump(); }
      };
      if (jumpFirstBtn) jumpFirstBtn.onclick = () => { goToBookSpread(0, false); setBookJumpOpen(false); };
      if (jumpLastBtn) jumpLastBtn.onclick = () => { goToBookSpread(bookTotalSpreads - 1, false); setBookJumpOpen(false); };

      const frame = document.getElementById('bookFrame');
      const vp = document.getElementById('bookViewport');
      const preview = document.getElementById('bookImgPreview');
      closeBookImgPreview(true);
      const BOOK_FAST_INTERACTIVE_SEL = 'button, a, summary, input, select, textarea, label, audio, video, [role="button"], [role="link"], [onclick], .msg-actions, .rs-am-footer-host, .rs-plugin-bubble-bar, .x-risu-am-image, .am-image, .msg-img-wrap, .image-container, [data-rs-bg-img="1"], #bookImgPreview, [risu-btn], [risu-trigger], [x-risu-btn]';
      if (window.matchMedia && window.matchMedia('(hover: hover) and (pointer: fine)').matches) {
        let lastFrameCursor = false;
        frame.addEventListener('mouseenter', () => {
          const fr = frame.getBoundingClientRect();
          cachedBookFrameRect = { left: fr.left, width: fr.width || frame.clientWidth };
        });
        frame.addEventListener('mouseover', (e) => {
          const t = e.target;
          if (!t || t.nodeType !== 1) return;
          if (t.tagName !== 'IMG' && !(t.closest && t.closest('.rs-bot-html, .msg-img-wrap, .image-container, [data-rs-bg-img="1"]'))) return;
          const info = findExpandableBotAsset(t, frame);
          if (info && info.isCropped) openBookImgPreview(info, false);
        });
        frame.addEventListener('mousemove', (e) => {
          const rect = cachedBookFrameRect || { left: 0, width: frame.clientWidth };
          if (!(rect.width > 0)) return;
          const zoneW = Math.max(44, Math.min(100, rect.width * 0.12));
          const relX = e.clientX - rect.left;
          const inPrev = relX <= zoneW && bookSpreadIdx > 0;
          const inNext = relX >= rect.width - zoneW && bookSpreadIdx < bookTotalSpreads - 1;
          const t = e.target;
          const nextCursor = Boolean((inPrev || inNext) && !(t && t.closest && t.closest(BOOK_FAST_INTERACTIVE_SEL)));
          if (nextCursor !== lastFrameCursor) {
            lastFrameCursor = nextCursor;
            frame.classList.toggle('book-zone-cursor', nextCursor);
          }
        });
        frame.onmouseleave = () => {
          if (lastFrameCursor) {
            lastFrameCursor = false;
            frame.classList.remove('book-zone-cursor');
          }
          if (!bookImgPreviewState.pinned) closeBookImgPreview(false);
        };
      } else {
        frame.onmouseleave = () => {
          frame.classList.remove('book-zone-cursor');
          if (!bookImgPreviewState.pinned) closeBookImgPreview(false);
        };
      }
      frame.addEventListener('mousedown', (e) => {
        if (e.button !== 0 || (e.detail || 0) < 2) return;
        const rect = cachedBookFrameRect || frame.getBoundingClientRect();
        if (!(rect.width > 0)) return;
        const zoneW = Math.max(44, Math.min(100, rect.width * 0.12));
        const relX = e.clientX - rect.left;
        if ((relX <= zoneW || relX >= rect.width - zoneW) && !isInteractiveBookTarget(e.target, frame)) {
          e.preventDefault();
        }
      });
      if (preview) {
        preview.onmouseleave = (e) => {
          if (e.relatedTarget && bookImgPreviewState.el && (e.relatedTarget === bookImgPreviewState.el || bookImgPreviewState.el.contains(e.relatedTarget))) return;
          if (!bookImgPreviewState.pinned) closeBookImgPreview(false);
        };
        preview.onclick = (e) => {
          e.stopPropagation();
          closeBookImgPreview(false);
        };
      }
      frame.addEventListener('click', (e) => {
        const info = findExpandableBotAsset(e.target, frame);
        if (info) {
          if (document.body.classList.contains('asset-blur') && !info.el.classList.contains('revealed') && !(info.imgEl && info.imgEl.classList.contains('revealed'))) return;
          e.stopPropagation();
          if (bookImgPreviewState.el === info.el && bookImgPreviewState.pinned) closeBookImgPreview(false);
          else openBookImgPreview(info, true);
          return;
        }
        if (bookImgPreviewState.pinned && !e.target.closest('#bookImgPreview')) {
          closeBookImgPreview(false);
          return;
        }
        if (e.defaultPrevented || (e.button && e.button !== 0)) return;
        const selTxt = window.getSelection ? String(window.getSelection()).trim() : '';
        if (selTxt) return;
        if (isInteractiveBookTarget(e.target, frame)) return;
        const rect = frame.getBoundingClientRect();
        const zoneW = Math.max(44, Math.min(100, rect.width * 0.12));
        const relX = e.clientX - rect.left;
        if (relX <= zoneW) flipBook(-1);
        else if (relX >= rect.width - zoneW) flipBook(1);
      });
      let sx = 0, sy = 0;
      frame.addEventListener('touchstart', (e) => {
        if (e.touches && e.touches[0]) { sx = e.touches[0].clientX; sy = e.touches[0].clientY; }
      }, { passive: true });
      frame.addEventListener('touchend', (e) => {
        if (!e.changedTouches || !e.changedTouches[0]) return;
        const dx = e.changedTouches[0].clientX - sx;
        const dy = e.changedTouches[0].clientY - sy;
        if (Math.abs(dx) > 55 && Math.abs(dx) > Math.abs(dy) * 1.3) {
          if (dx < 0) flipBook(1);
          else flipBook(-1);
        }
      }, { passive: true });
      vp.onwheel = (e) => {
        const ax = Math.abs(e.deltaX || 0);
        const ay = Math.abs(e.deltaY || 0);
        if (ay > 1 || ax > 1) e.preventDefault();
        if (bookWheelLock) return;
        let dir = 0;
        if (ay >= ax && ay >= 8) dir = e.deltaY > 0 ? 1 : -1;
        else if (ax > ay && ax >= 18) dir = e.deltaX > 0 ? 1 : -1;
        if (!dir) return;
        bookWheelLock = true;
        flipBook(dir);
        if (bookWheelTimer) clearTimeout(bookWheelTimer);
        bookWheelTimer = setTimeout(() => { bookWheelTimer = null; bookWheelLock = false; }, 180);
      };
      vp.addEventListener('scroll', () => {
        if (bookScrollGuardLock || bookSpreadIdx < 0) return;
        const maxScroll = Math.max(0, (vp.scrollWidth || 0) - (vp.clientWidth || 0));
        const expected = Math.min(maxScroll, getBookSpreadScrollLeft(bookSpreadIdx));
        if (Math.abs(vp.scrollLeft - expected) <= 2) return;
        if (bookScrollSnapTimer) clearTimeout(bookScrollSnapTimer);
        bookScrollSnapTimer = setTimeout(() => {
          bookScrollSnapTimer = null;
          if (bookScrollGuardLock || bookSpreadIdx < 0) return;
          const max2 = Math.max(0, (vp.scrollWidth || 0) - (vp.clientWidth || 0));
          const exp2 = Math.min(max2, getBookSpreadScrollLeft(bookSpreadIdx));
          if (Math.abs(vp.scrollLeft - exp2) > 2) setBookViewportScrollLeft(vp, exp2);
        }, 40);
      }, { passive: true });
      frame.querySelectorAll('img').forEach((img) => {
        if (!img.complete) {
          img.addEventListener('load', scheduleBookRelayout, { once: true });
          img.addEventListener('error', scheduleBookRelayout, { once: true });
        }
      });
      if (bookFrameResizeObserver) {
        try { bookFrameResizeObserver.disconnect(); } catch (_) {}
        bookFrameResizeObserver = null;
      }
      if (typeof ResizeObserver === 'function') {
        let lastFrameW = frame.clientWidth;
        let lastFrameH = frame.clientHeight;
        bookFrameResizeObserver = new ResizeObserver(() => {
          const cw = frame.clientWidth;
          const ch = frame.clientHeight;
          if (cw === lastFrameW && ch === lastFrameH) return;
          lastFrameW = cw;
          lastFrameH = ch;
          scheduleBookRelayout();
        });
        bookFrameResizeObserver.observe(frame);
      }
      if (document.fonts && document.fonts.ready) {
        document.fonts.ready.then(() => {
          if (isBookMode()) scheduleBookRelayout();
        });
      }

      requestAnimationFrame(() => layoutBookSpreads(true));
      setTimeout(() => layoutBookSpreads(false), 180);
      return;
    }

    if (bookFrameResizeObserver) {
      try { bookFrameResizeObserver.disconnect(); } catch (_) {}
      bookFrameResizeObserver = null;
    }

    // Standard Scroll Mode (Gemini / Claude / ChatGPT / EPUB 1p / Glass / Sakura / Moss)
    const prevScrollTop = box.scrollTop;
    const nearBottom = box.scrollHeight - prevScrollTop - box.clientHeight < 140;
    const autoTr = Boolean(routerCfg && routerCfg.translator && routerCfg.translator.autoTranslateOutput);

    let html = '';
    if (!msgs.length) {
      html += '<div class="empty-hint"><span class="big">💬</span>대화가 비어 있습니다.<br>아래에서 메시지를 보내 시작해 보세요.</div>';
    } else {
      const lastIdx = Number(snap.totalMessages || 0) - 1;
      const fallbackTurns = computeUATurnStats(msgs);
      for (let mi = 0; mi < msgs.length; mi++) {
        const m = msgs[mi];
        const key = snap.charIndex + ':' + snap.chatIndex + ':' + m.index;
        const isUser = m.role === 'user';
        const turnNum = (typeof m.turnIndex === 'number') ? m.turnIndex : (fallbackTurns.turnByIndex[mi] || 0);
        const useRich = uiPref.richHtml && m.html;
        const origBodyHtml = useRich
          ? '<div class="rs-bot-html">' + renderBotRichHtml(m.html, snap.assetMap, collectedBotStyles) + '</div>'
          : renderInlineBody(m.text, m.images);
        const trView = resolveTrView(origBodyHtml);
        const bodyHtml = trView.html;
        const isLatestChar = m.index >= 0 && !isUser && (m.index === lastIdx || (lastIdx < 0 && mi === msgs.length - 1));
        const roleLabel = isUser
          ? ('나' + (turnNum > 0 ? ' · T' + turnNum : ''))
          : (displayBotName(snap.charName) + (turnNum > 0 ? ' · T' + turnNum : ' · 프롤로그'));
        html += '<div class="msg-wrap ' + (isUser ? 'user' : 'char') + '" data-msg-idx="' + m.index + '" data-turn-num="' + turnNum + '" data-chat-id="' + esc(m.chatId || '') + '">';
        html += '<div class="msg-role"><span>' + esc(roleLabel) + '</span>' + renderTurnTtsBtnHtml(m, key) + '</div>';
        const pluginFooterHtml = renderPluginFooterHostHtml(m, snap.assetMap);
        html += '<div class="msg-bubble' + (trView.state === 'shown' ? ' is-translated' : '') + '">' + bodyHtml + (pluginFooterHtml ? '<div class="rs-bubble-footer-row">' + pluginFooterHtml + '</div>' : '') + '</div>';
        html += renderMsgActionBarHtml(m, snap, trView.key, trView.state, isLatestChar, false);
        html += '</div>';
        maybeAutoTranslate(trView, autoTr && !isUser && isLatestChar);
      }
    }
    syncChatBotStyles(collectedBotStyles);
    box.innerHTML = html;
    hoistBotFixedWidgets(box);
    markComputedBotBgImages(box);
    scheduleCompactBotAssetFit(box);
    restoreCheckedBotIds(checkedBotIds);
    if (typeof renderChatFloatingControls === 'function') renderChatFloatingControls(true);
    if (pendingScrollToLastUser) {
      pendingScrollToLastUser = false;
      const userEls = box.querySelectorAll('.msg-wrap.user');
      const lastUserEl = userEls.length ? userEls[userEls.length - 1] : null;
      box.scrollTop = lastUserEl ? Math.max(0, lastUserEl.offsetTop - 12) : box.scrollHeight;
    } else {
      box.scrollTop = nearBottom ? box.scrollHeight : prevScrollTop;
    }
  }

  function collectAmElementMeta(el) {
    if (!el || el.nodeType !== 1) return { actionHtml: '', dataset: {}, textContent: '', ariaLabel: '', title: '', className: '', siblingIndex: -1 };
    const ds = {};
    for (const a of Array.from(el.attributes || [])) {
      if (a.name.startsWith('data-') || a.name.startsWith('x-')) ds[a.name] = a.value;
    }
    let siblingIndex = -1;
    if (el.parentElement) {
      const sameTag = Array.from(el.parentElement.children || []).filter((s) => s.tagName === el.tagName);
      siblingIndex = sameTag.indexOf(el);
    }
    return {
      actionHtml: el.outerHTML || '',
      dataset: ds,
      textContent: (el.textContent || '').replace(/\s+/g, ' ').trim(),
      ariaLabel: el.getAttribute('aria-label') || '',
      title: el.getAttribute('title') || '',
      className: typeof el.className === 'string' ? el.className : '',
      siblingIndex,
    };
  }

  async function dispatchPluginSurfaceAction(msgIndex, actionHtml, dataset, chatId = '', extra = {}) {
    const snap = lastState && lastState.snapshot;
    if (!snap || snap.charIndex < 0) return null;
    toast('플러그인 액션 실행 중...');
    try {
      const res = await api('/api/plugins/surface-action', {
        method: 'POST',
        body: JSON.stringify({
          charIndex: snap.charIndex,
          chatIndex: snap.chatIndex,
          msgIndex: Number(msgIndex ?? -1),
          chatId: String(chatId || ''),
          actionHtml: String(actionHtml || ''),
          dataset: dataset || {},
          selector: extra && extra.selector ? String(extra.selector) : '',
          textContent: extra && extra.textContent ? String(extra.textContent) : '',
          ariaLabel: extra && extra.ariaLabel ? String(extra.ariaLabel) : '',
          title: extra && extra.title ? String(extra.title) : '',
          className: extra && extra.className ? String(extra.className) : '',
          siblingIndex: extra && Number.isInteger(extra.siblingIndex) ? extra.siblingIndex : -1,
        }),
      });
      if (res && res.pluginFloatingUi) {
        latestPluginFloatingUi = mergeNextPluginFloatingUi(res.pluginFloatingUi);
        renderRsMiniBar(false);
        renderChatFloatingControls(true);
      }
      processLiveGuiHostRequests(res && res.hostRequests);
      if (res && res.snapshot && lastState) {
        if (typeof res.snapshotVersion === 'number') knownSnapshotVer = res.snapshotVersion;
        applyState({
          ...lastState,
          snapshot: res.snapshot,
          snapshotVersion: res.snapshotVersion ?? lastState.snapshotVersion,
        });
      }
      if (res && res.openPluginGui && res.openPluginGui.pluginName) {
        // The plugin opened its own container (showContainer) in response to this chat
        // action: show that live container, not the plugin's settings entry.
        await openPluginContainerView(res.openPluginGui.pluginName);
      } else if (res && res.openedOverlay && res.openedOverlay.html && shouldOpenPluginOverlay(res.openedOverlay, '')) {
        openPluginActionOverlayModal(res.openedOverlay);
      }
      setTimeout(pollState, 250);
      setTimeout(pollState, 1000);
      setTimeout(pollState, 2500);
      setTimeout(pollState, 5000);
      return res;
    } catch (err) {
      toast('액션 오류: ' + (err && err.message ? err.message : '실패'));
      return null;
    }
  }

  async function handleRisuFormSubmit(e) {
    const form = e.target && e.target.closest ? e.target.closest('form[risu-form]') : null;
    if (!form) return;
    e.preventDefault();
    e.stopPropagation();
    const snap = lastState && lastState.snapshot;
    if (!snap || snap.charIndex < 0) return;
    const key = form.getAttribute('risu-form') || '';
    const fd = new FormData(form);
    const formValues = {};
    fd.forEach((v, k) => { formValues[k] = typeof v === 'string' ? v : String(v || ''); });
    toast('모듈 폼 전송 중...');
    try {
      const modRes = await api('/api/modules/interaction', {
        method: 'POST',
        body: JSON.stringify({
          charIndex: snap.charIndex,
          chatIndex: snap.chatIndex,
          kind: 'form',
          key,
          formValues,
        }),
      });
      if (modRes && modRes.triggerEvent && modRes.triggerEvent.id && modRes.triggerEvent.id !== lastHandledTriggerEventId) {
        lastHandledTriggerEventId = modRes.triggerEvent.id;
        if (modRes.triggerEvent.kind === 'notice' || modRes.triggerEvent.kind === 'alert_error') showTriggerModal(modRes.triggerEvent);
      }
      if (modRes && modRes.snapshot && lastState) {
        if (typeof modRes.snapshotVersion === 'number') knownSnapshotVer = modRes.snapshotVersion;
        applyState({ ...lastState, snapshot: modRes.snapshot, snapshotVersion: modRes.snapshotVersion ?? lastState.snapshotVersion });
      } else {
        setTimeout(pollState, 350);
      }
      setTimeout(pollState, 1200);
    } catch (err) {
      toast('모듈 폼 오류: ' + (err && err.message ? err.message : '실패'));
    }
  }

  async function handleBotWidgetClick(e) {
    const proxyBtn = e.target.closest('[data-am-proxy]');
    if (proxyBtn) {
      e.preventDefault();
      e.stopPropagation();
      try {
        const info = JSON.parse(proxyBtn.getAttribute('data-am-proxy') || '{}');
        await dispatchPluginSurfaceAction(info.msgIndex, info.actionHtml, info.dataset, info.chatId || '', info);
      } catch (_) {}
      return true;
    }
    const amEl = e.target.closest('[data-am-illustration-action], [data-am-illustration-revision-action], [data-am-revision-action], [data-am-chat-history-action], [data-am-history-action], [data-am-chat-regenerate-action], [data-am-manual-generate-action], .x-risu-am-illustration-footer button, .am-illustration-footer button, .x-risu-am-illustration-revision-controls button, .am-illustration-revision-controls button, .x-risu-am-chat-history-edge-controls button, .am-chat-history-edge-controls button, .x-risu-am-image button, .am-image button, .x-risu-am-generated-image button, .am-generated-image button, .x-risu-am-illustration-projection button, .am-illustration-projection button, .x-risu-am-illustration-slot button');
    if (amEl) {
      e.preventDefault();
      e.stopPropagation();
      const msgWrap = amEl.closest ? amEl.closest('[data-msg-idx]') : null;
      const msgIdx = msgWrap ? Number(msgWrap.getAttribute('data-msg-idx')) : -1;
      const chatId = (msgWrap && msgWrap.getAttribute('data-chat-id')) || '';
      const meta = collectAmElementMeta(amEl);
      if (amEl.getAttribute('data-am-illustration-action') === 'generate') {
        amEl.setAttribute('x-am-busy', 'true');
        const footerEl = amEl.closest ? amEl.closest('.x-risu-am-illustration-footer') : null;
        if (footerEl) footerEl.classList.add('is-generating');
      }
      await dispatchPluginSurfaceAction(msgIdx, meta.actionHtml, meta.dataset, chatId, meta);
      return true;
    }
    const amImgTrigger = e.target.closest('[data-am-image-action], [data-am-viewer-action], [data-am-lightbox-action], .x-risu-am-image, .am-image, .x-risu-am-generated-image, .am-generated-image, .x-risu-am-illustration-projection, .am-illustration-projection, .x-risu-am-illustration-slot');
    if (amImgTrigger) {
      if (document.body.classList.contains('asset-blur')) {
        const blurTarget = amImgTrigger.matches('img') ? amImgTrigger : (amImgTrigger.querySelector('img') || amImgTrigger);
        if (blurTarget && !blurTarget.classList.contains('revealed')) {
          e.preventDefault();
          e.stopPropagation();
          blurTarget.classList.add('revealed');
          return true;
        }
      }
      e.preventDefault();
      e.stopPropagation();
      const msgWrap = amImgTrigger.closest ? amImgTrigger.closest('[data-msg-idx]') : null;
      const msgIdx = msgWrap ? Number(msgWrap.getAttribute('data-msg-idx')) : -1;
      const chatId = (msgWrap && msgWrap.getAttribute('data-chat-id')) || '';
      const exactTarget = (e.target && e.target.closest('button, [data-am-image-action], [data-am-viewer-action], .x-risu-am-image, .am-image, img')) || amImgTrigger;
      const meta = collectAmElementMeta(exactTarget);
      await dispatchPluginSurfaceAction(msgIdx, meta.actionHtml, meta.dataset, chatId, meta);
      return true;
    }
    const trigEl = e.target.closest('[risu-trigger]');
    if (trigEl) {
      e.preventDefault();
      e.stopPropagation();
      const snap = lastState && lastState.snapshot;
      if (!snap || snap.charIndex < 0) return true;
      const trig = trigEl.getAttribute('risu-trigger');
      if (!trig) return true;
      if (/^setFirst\d+$/i.test(trig)) { bookAnchorMode = 'manual'; bookSpreadIdx = 0; bookDesiredSpreadIdx = 0; }
      try {
        const res = await api('/api/triggers/run', {
          method: 'POST',
          body: JSON.stringify({ charIndex: snap.charIndex, chatIndex: snap.chatIndex, trigger: trig, promptAnswers: [] }),
        });
        toast('메뉴 실행됨');
        if (res && res.pause) {
          showTriggerModal(res.pause);
          return true;
        }
        if (res && res.triggerEvent && res.triggerEvent.id && res.triggerEvent.id !== lastHandledTriggerEventId) {
          lastHandledTriggerEventId = res.triggerEvent.id;
          if (res.triggerEvent.kind === 'notice' || res.triggerEvent.kind === 'alert_error') showTriggerModal(res.triggerEvent);
        }
        if (res && res.snapshot && lastState) {
          if (typeof res.snapshotVersion === 'number') knownSnapshotVer = res.snapshotVersion;
          applyState({ ...lastState, snapshot: res.snapshot, snapshotVersion: res.snapshotVersion ?? lastState.snapshotVersion });
        } else {
          setTimeout(pollState, 220);
          setTimeout(pollState, 900);
        }
      } catch (err) {
        toast('메뉴 실행 오류: ' + (err && err.message ? err.message : '실패'));
      }
      return true;
    }
    const btnEl = e.target.closest('[risu-btn]');
    if (btnEl) {
      e.preventDefault();
      e.stopPropagation();
      const snap = lastState && lastState.snapshot;
      const txt = (btnEl.getAttribute('risu-btn') || btnEl.textContent || '').trim();
      if (!snap || snap.charIndex < 0 || !txt) return true;
      try {
        const modRes = await api('/api/modules/interaction', {
          method: 'POST',
          body: JSON.stringify({ charIndex: snap.charIndex, chatIndex: snap.chatIndex, kind: 'button', code: txt }),
        });
        if (modRes && modRes.handled) {
          toast('모듈 버튼 실행됨');
          if (modRes.triggerEvent && modRes.triggerEvent.id && modRes.triggerEvent.id !== lastHandledTriggerEventId) {
            lastHandledTriggerEventId = modRes.triggerEvent.id;
            if (modRes.triggerEvent.kind === 'notice' || modRes.triggerEvent.kind === 'alert_error') showTriggerModal(modRes.triggerEvent);
          }
          if (modRes.snapshot && lastState) {
            if (typeof modRes.snapshotVersion === 'number') knownSnapshotVer = modRes.snapshotVersion;
            applyState({ ...lastState, snapshot: modRes.snapshot, snapshotVersion: modRes.snapshotVersion ?? lastState.snapshotVersion });
          } else {
            setTimeout(pollState, 200);
          }
          setTimeout(pollState, 700);
          return true;
        }
      } catch (_) {}
      markLocalRequestPending(true);
      armPendingReplyFollow(snap);
      try {
        await api('/api/chat/send', {
          method: 'POST',
          body: JSON.stringify({ charIndex: snap.charIndex, chatIndex: snap.chatIndex, text: txt }),
        });
        toast('선택 전송됨');
        setTimeout(pollState, 350);
        setTimeout(pollState, 1200);
      } catch (err) {
        pendingReplyTarget = null;
        markLocalRequestPending(false);
        toast('전송 오류: ' + err.message);
      }
      return true;
    }
    if (document.body.classList.contains('asset-blur')) {
      const blurSel = 'img, picture, video, canvas, svg, .image-container, [data-rs-bg-img="1"], [data-rs-asset-fit-bg="1"], [data-rs-asset-orig-bg="1"]';
      const richImg = e.target.closest('.rs-bot-html, .rs-am-footer-host') ? e.target.closest(blurSel) : null;
      if (richImg && !(richImg.closest && richImg.closest(BOT_BG_TAG_IGNORE_SEL))) {
        e.preventDefault();
        e.stopPropagation();
        let groupRoot = richImg;
        const hostBoundary = richImg.closest('.rs-bot-html, .rs-am-footer-host');
        let anc = richImg.parentElement;
        for (let hops = 0; hops < 4 && anc && anc !== hostBoundary; hops += 1) {
          if ((anc.textContent || '').trim().length > 80) break;
          if (anc.querySelector && anc.querySelector(BOT_BG_TAG_IGNORE_SEL)) break;
          groupRoot = anc;
          anc = anc.parentElement;
        }
        const nextRevealed = !richImg.classList.contains('revealed');
        const targets = [groupRoot, ...(groupRoot.querySelectorAll ? Array.from(groupRoot.querySelectorAll(blurSel)) : [])];
        for (const t of targets) {
          if (t && t.classList) t.classList.toggle('revealed', nextRevealed);
        }
        return true;
      }
    }
    return false;
  }

  document.getElementById('bookBotOverlay').addEventListener('click', handleBotWidgetClick);
  document.getElementById('botBgHost').addEventListener('click', handleBotWidgetClick);
  document.getElementById('tab-chat').addEventListener('submit', handleRisuFormSubmit);
  document.getElementById('bookBotOverlay').addEventListener('submit', handleRisuFormSubmit);
  document.getElementById('botBgHost').addEventListener('submit', handleRisuFormSubmit);

  document.getElementById('tab-chat').addEventListener('click', async (e) => {
    if (e.target.closest('[data-chat-float-cfg]')) {
      e.preventDefault();
      e.stopPropagation();
      openPluginFloatingModal();
      return;
    }
    const endFloatStage = e.target.closest('#chatEndPluginCtrl [data-rs-rw-plugin]');
    if (endFloatStage) {
      if (e.target.closest('input, textarea, select, option') && !e.target.closest('button, [role="button"], [type="submit"], [type="button"], [type="checkbox"], [type="radio"]')) {
        return;
      }
      const pTarget = e.target.closest('button, [data-am-runtime-generation-count-action], [data-am-runtime-toast-action], a, [role="button"], [data-am-slot], [data-am-count-node]') || e.target;
      if (pTarget && pTarget !== endFloatStage) {
        e.preventDefault();
        e.stopPropagation();
        try {
          await sendPluginRootInteraction(pTarget, endFloatStage, 'click');
        } catch (err) {
          toast('컨트롤 실행 오류: ' + (err && err.message ? err.message : '실패'));
        }
        return;
      }
    }
    if (await handleBotWidgetClick(e)) return;
    const fmBtn = e.target.closest('[data-fm-step]');
    if (fmBtn) {
      const snap = lastState && lastState.snapshot;
      if (!snap || snap.charIndex < 0) return;
      const total = Number(snap.firstMessageCount || 1);
      if (total <= 1) return;
      const step = Number(fmBtn.getAttribute('data-fm-step')) || 0;
      const curPos = (typeof snap.fmIndex === 'number' && snap.fmIndex >= 0) ? snap.fmIndex + 1 : 0;
      const nextPos = (curPos + step + total) % total;
      const nextFmIndex = nextPos - 1;
      bookAnchorMode = 'manual';
      bookSpreadIdx = 0;
      bookDesiredSpreadIdx = 0;
      await api('/api/command', { method: 'POST', body: JSON.stringify({ type: 'set_first_message', payload: { charIndex: snap.charIndex, chatIndex: snap.chatIndex, fmIndex: nextFmIndex } }) });
      toast('퍼스트 메시지 전환 중...');
      setTimeout(pollState, 350);
      return;
    }
    const gVarBtn = e.target.closest('[data-greet-var-step]');
    if (gVarBtn) {
      const snap = lastState && lastState.snapshot;
      if (!snap || snap.charIndex < 0) return;
      const gKey = gVarBtn.getAttribute('data-greet-var-key');
      const step = Number(gVarBtn.getAttribute('data-greet-var-step')) || 0;
      const ctrl = (Array.isArray(snap.greetingControls) ? snap.greetingControls : []).find((c) => c.key === gKey);
      if (!ctrl || !Array.isArray(ctrl.options) || ctrl.options.length <= 1) return;
      const curIdx = Math.max(0, ctrl.options.findIndex((o) => String(o) === String(ctrl.value)));
      const nextVal = ctrl.options[(curIdx + step + ctrl.options.length) % ctrl.options.length];
      bookAnchorMode = 'manual';
      bookSpreadIdx = 0;
      bookDesiredSpreadIdx = 0;
      await api('/api/command', { method: 'POST', body: JSON.stringify({ type: 'set_chat_var', payload: { charIndex: snap.charIndex, chatIndex: snap.chatIndex, key: gKey, value: nextVal } }) });
      toast('퍼스트 전환: ' + (curIdx + 1) + ' → ' + (ctrl.options.indexOf(nextVal) + 1));
      setTimeout(pollState, 350);
      return;
    }
    const swBtn = e.target.closest('[data-swipe-msg]');
    if (swBtn) {
      const snap = lastState && lastState.snapshot;
      if (!snap || snap.charIndex < 0) return;
      const msgIndex = Number(swBtn.getAttribute('data-swipe-msg'));
      const delta = Number(swBtn.getAttribute('data-swipe-delta')) || 0;
      await api('/api/command', { method: 'POST', body: JSON.stringify({ type: 'swipe_message', payload: { charIndex: snap.charIndex, chatIndex: snap.chatIndex, msgIndex, delta } }) });
      toast('응답 전환 중...');
      setTimeout(pollState, 300);
      return;
    }
    const rerollBtn = e.target.closest('[data-reroll-msg]');
    if (rerollBtn) {
      const snap = lastState && lastState.snapshot;
      if (!snap || snap.charIndex < 0) return;
      const msgIndex = Number(rerollBtn.getAttribute('data-reroll-msg'));
      if (composerBusy) { toast('응답을 생성하는 중입니다. 끝난 뒤에 다시 시도하거나 취소해 주세요.'); return; }
      lastSentInput = null;
      markLocalRequestPending(true);
      const run = api('/api/chat/reroll', { method: 'POST', body: JSON.stringify({ charIndex: snap.charIndex, chatIndex: snap.chatIndex, msgIndex }) });
      inflightReplyRequest = run;
      try {
        await run;
        toast('응답 다시 생성 중... (취소 가능)');
        setTimeout(pollState, 350);
        setTimeout(pollState, 1200);
      } catch (err) {
        markLocalRequestPending(false);
        toast('리롤 오류: ' + err.message);
      } finally {
        if (inflightReplyRequest === run) inflightReplyRequest = null;
      }
      return;
    }
    const imgWrap = e.target.closest('[data-img-reveal]');
    if (imgWrap && document.body.classList.contains('asset-blur')) { toggleImgReveal(imgWrap); return; }
    const ttsBtn = e.target.closest('[data-tts-msg]');
    if (ttsBtn) {
      e.stopPropagation();
      e.preventDefault();
      toggleTurnTts(ttsBtn.getAttribute('data-tts-key'), Number(ttsBtn.getAttribute('data-tts-msg')));
      return;
    }
    const ttsScriptBtn = e.target.closest('[data-tts-script-msg]');
    if (ttsScriptBtn) {
      e.stopPropagation();
      e.preventDefault();
      openTtsScriptEditorModal(ttsScriptBtn.getAttribute('data-tts-script-key'), Number(ttsScriptBtn.getAttribute('data-tts-script-msg')));
      return;
    }
    const trBtn = e.target.closest('[data-tr-key]');
    if (trBtn) { toggleTranslate(trBtn.getAttribute('data-tr-key'), Number(trBtn.getAttribute('data-tr-idx'))); return; }
    const edBtn = e.target.closest('[data-edit-msg]');
    if (edBtn) { editMsg(Number(edBtn.getAttribute('data-edit-msg'))); return; }
    const branchBtn = e.target.closest('[data-branch-msg]');
    if (branchBtn) { branchChatAt(Number(branchBtn.getAttribute('data-branch-msg'))); return; }
    const rollbackBtn = e.target.closest('[data-rollback-msg]');
    if (rollbackBtn) { rollbackChatTo(Number(rollbackBtn.getAttribute('data-rollback-msg')), rollbackBtn.getAttribute('data-rollback-id') || ''); return; }
    const delBtn = e.target.closest('[data-del-msg]');
    if (delBtn) { delMsg(Number(delBtn.getAttribute('data-del-msg'))); return; }
    if (!isBookMode()) {
      const tabChatEl = document.getElementById('tab-chat');
      const info = findExpandableBotAsset(e.target, tabChatEl);
      if (info && info.imgSrc) {
        if (document.body.classList.contains('asset-blur') && !info.el.classList.contains('revealed') && !(info.imgEl && info.imgEl.classList.contains('revealed'))) return;
        openChatImgLightbox(info.imgSrc);
        return;
      }
      const inlineImg = e.target.closest('.msg-img-wrap img');
      if (inlineImg && inlineImg.getAttribute('src')) {
        const wrap = inlineImg.closest('.msg-img-wrap');
        if (document.body.classList.contains('asset-blur') && wrap && !wrap.classList.contains('revealed')) return;
        openChatImgLightbox(inlineImg.currentSrc || inlineImg.getAttribute('src'));
        return;
      }
    }
  });
  (function initChatImgPreviewAndLightbox() {
    const tabChatEl = document.getElementById('tab-chat');
    const scrollPrevEl = document.getElementById('scrollImgPreview');
    const lightboxEl = document.getElementById('chatImgLightbox');
    if (scrollPrevEl) {
      scrollPrevEl.onmouseleave = (e) => {
        if (e.relatedTarget && scrollImgPreviewState.el && (e.relatedTarget === scrollImgPreviewState.el || scrollImgPreviewState.el.contains(e.relatedTarget))) return;
        closeScrollImgPreview(false);
      };
      scrollPrevEl.onclick = (e) => {
        e.stopPropagation();
        const src = scrollImgPreviewState.info && scrollImgPreviewState.info.imgSrc;
        if (src) openChatImgLightbox(src);
        else closeScrollImgPreview(false);
      };
    }
    if (lightboxEl) {
      lightboxEl.onclick = (e) => {
        if (e.target.closest('[data-lb-close]') || e.target === lightboxEl) {
          closeChatImgLightbox();
          return;
        }
        const navBtn = e.target.closest('[data-lb-nav]');
        if (navBtn) {
          e.stopPropagation();
          stepChatImgLightbox(Number(navBtn.getAttribute('data-lb-nav')) || 0);
        }
      };
    }
    document.addEventListener('keydown', (e) => {
      const lb = document.getElementById('chatImgLightbox');
      if (!lb || lb.style.display === 'none') return;
      if (e.key === 'Escape') {
        e.preventDefault();
        closeChatImgLightbox();
      } else if (e.key === 'ArrowLeft') {
        e.preventDefault();
        stepChatImgLightbox(-1);
      } else if (e.key === 'ArrowRight') {
        e.preventDefault();
        stepChatImgLightbox(1);
      }
    });
    if (tabChatEl) {
      tabChatEl.addEventListener('touchstart', () => {
        chatTouchActive = true;
        chatScrollQuietUntil = Date.now() + 300;
      }, { passive: true });
      const endChatTouch = () => {
        chatTouchActive = false;
        chatScrollQuietUntil = Date.now() + 220;
      };
      tabChatEl.addEventListener('touchend', endChatTouch, { passive: true });
      tabChatEl.addEventListener('touchcancel', endChatTouch, { passive: true });
      tabChatEl.addEventListener('scroll', () => {
        chatScrollQuietUntil = Date.now() + 180;
        if (scrollImgPreviewState.el || scrollImgPreviewState.hoverTimer || scrollImgPreviewState.closeTimer) {
          closeScrollImgPreview(true);
        }
      }, { passive: true });
      if (window.matchMedia && window.matchMedia('(hover: hover) and (pointer: fine)').matches) {
        tabChatEl.addEventListener('mouseover', (e) => {
          if (isBookMode()) return;
          const info = findExpandableBotAsset(e.target, tabChatEl);
          if (info && info.isCropped) scheduleScrollImgPreview(info);
        });
        tabChatEl.addEventListener('mouseout', (e) => {
          if (isBookMode()) return;
          if (scrollImgPreviewState.el && (!e.relatedTarget || (!scrollImgPreviewState.el.contains(e.relatedTarget) && e.relatedTarget.id !== 'scrollImgPreview'))) {
            closeScrollImgPreview(false);
          }
        });
      }
    }
  })();
  let chatEndFloatInputTimer = null;
  document.getElementById('tab-chat').addEventListener('input', (e) => {
    const endFloatStage = e.target && e.target.closest ? e.target.closest('#chatEndPluginCtrl [data-rs-rw-plugin]') : null;
    if (!endFloatStage) return;
    const pTarget = e.target.closest('input, textarea, select');
    if (!pTarget) return;
    if (chatEndFloatInputTimer) clearTimeout(chatEndFloatInputTimer);
    chatEndFloatInputTimer = setTimeout(() => {
      void sendPluginRootInteraction(pTarget, endFloatStage, 'input').catch(() => {});
    }, 120);
  });
  document.getElementById('tab-chat').addEventListener('change', async (e) => {
    const endFloatStage = e.target && e.target.closest ? e.target.closest('#chatEndPluginCtrl [data-rs-rw-plugin]') : null;
    if (endFloatStage) {
      const pTarget = e.target.closest('input, textarea, select');
      if (pTarget) {
        void sendPluginRootInteraction(pTarget, endFloatStage, 'change').catch(() => {});
        return;
      }
    }
    const sel = e.target.closest('[data-chat-var-key]');
    if (!sel) return;
    const snap = lastState && lastState.snapshot;
    if (!snap || snap.charIndex < 0) return;
    const key = sel.getAttribute('data-chat-var-key');
    bookAnchorMode = 'manual';
    bookSpreadIdx = 0;
    bookDesiredSpreadIdx = 0;
    await api('/api/command', { method: 'POST', body: JSON.stringify({ type: 'set_chat_var', payload: { charIndex: snap.charIndex, chatIndex: snap.chatIndex, key, value: sel.value } }) });
    toast(key + ' = ' + sel.value + ' 반영 중...');
    setTimeout(pollState, 350);
  });

  window.toggleTranslate = (key) => {
    if (!key) return;
    const segs = localTranslations.get(key);
    if (segs === 'pending') return;
    if (Array.isArray(segs)) {
      if (shownTranslations.has(key)) shownTranslations.delete(key);
      else shownTranslations.add(key);
      trStateVer += 1;
      renderChat();
      return;
    }
    trFailed.delete(key);
    toast('번역 중...');
    requestTranslation(key, { reveal: true });
  };

