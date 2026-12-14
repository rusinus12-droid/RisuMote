// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt

  async function dispatchHostCommand(method, args) {
    const sharedMockDom = state.sharedMockDom;
    const frameMockDom = state.frameMockDom;
    switch (method) {
      case 'runEditInput': {
        let out = String(args.text ?? '');
        for (const fn of [...state.hooks.editinput]) {
          const res = await fn(out);
          if (typeof res === 'string') out = res;
        }
        return out;
      }
      case 'runEditProcess': {
        let msgs = Array.isArray(args.messages) ? args.messages.map((m) => ({ ...m })) : [];
        if (!state.hooks.editprocess.length) return { messages: msgs, changed: false };
        const chatMsgArr = Array.isArray(args.chatMessages) ? args.chatMessages : [];
        const chatIdToIndex = new Map();
        for (let ci = 0; ci < chatMsgArr.length; ci += 1) {
          const cid = chatMsgArr[ci] && chatMsgArr[ci].chatId ? String(chatMsgArr[ci].chatId).trim() : '';
          if (cid) chatIdToIndex.set(cid, ci);
        }
        let changed = false;
        for (const fn of [...state.hooks.editprocess]) {
          const nextMsgs = [];
          let seqChatIdx = 0;
          for (let i = 0; i < msgs.length; i += 1) {
            const msg = msgs[i];
            if (!msg || String(msg.role || '').toLowerCase() === 'system') {
              nextMsgs.push(msg);
              continue;
            }
            const memoKey = typeof msg.memo === 'string' ? msg.memo.trim() : '';
            const msgIdx = (memoKey && chatIdToIndex.has(memoKey)) ? chatIdToIndex.get(memoKey) : seqChatIdx;
            seqChatIdx += 1;
            const orig = String(msg.content ?? '');
            const res = await fn(orig);
            if (typeof res === 'string') {
              changed = true;
              if (res !== orig && /\{\{(?:#if|#when|getvar::|getchatvar::|chat_index|greater_equal::|equal::)/i.test(res)) {
                const evaluated = await __rsHostCall('evalCbs', [res, {
                  chatVars: args.chatVars || {},
                  charName: String(args.charName || 'Character'),
                  personaName: String(args.personaName || 'User'),
                  chatIndex: msgIdx,
                  lastMessageId: Math.max(0, chatMsgArr.length - 1),
                }]);
                if (!String(evaluated || '').trim()) {
                  continue;
                }
                msg.content = String(evaluated).replace(/^\r?\n/, '').replace(/\r?\n$/, '');
              } else {
                msg.content = res;
              }
            }
            nextMsgs.push(msg);
          }
          msgs = nextMsgs;
        }
        return { messages: msgs, changed };
      }
      case 'runBeforeRequest': {
        let msgs = Array.isArray(args.messages) ? args.messages.map((m) => ({ ...m })) : [];
        const mode = String(args.mode || 'model');
        for (const fn of [...state.hooks.beforeRequest]) {
          const inputCopy = msgs.map((m) => ({ ...m }));
          const res = await fn(inputCopy, mode);
          if (Array.isArray(res)) msgs = res;
          else if (res && typeof res === 'object' && Array.isArray(res.content)) msgs = res.content;
          else if (res === undefined) msgs = inputCopy;
        }
        return msgs;
      }
      case 'runBodyIntercepter': {
        let cur = args.body;
        const t = String(args.type || 'openai');
        for (const item of [...state.hooks.bodyIntercepter]) {
          const draft = JSON.parse(JSON.stringify(cur));
          const res = await item.fn(draft, t);
          if (res && typeof res === 'object' && !Array.isArray(res)) cur = res;
          else if (res === undefined && draft && typeof draft === 'object' && !Array.isArray(draft)) cur = draft;
        }
        return cur;
      }
      case 'runAfterRequest': {
        let out = String(args.text ?? '');
        const mode = String(args.mode || 'model');
        for (const fn of [...state.hooks.afterRequest]) {
          const res = await fn(out, mode);
          if (typeof res === 'string') out = res;
        }
        return out;
      }
      case 'runEditOutput': {
        let out = String(args.text ?? '');
        for (const fn of [...state.hooks.editoutput]) {
          const res = await fn(out);
          if (typeof res === 'string') out = res;
        }
        return out;
      }
      case 'runEditDisplay': {
        let out = String(args.text ?? '');
        for (const fn of [...state.hooks.editdisplay]) {
          const res = await fn(out);
          if (typeof res === 'string') out = res;
        }
        return out;
      }
      case 'runChatOutput': {
        for (const fn of [...state.hooks.chatOutput]) {
          await fn({
            char: args.char,
            chat: args.chat,
            characterIndex: Number(args.characterIndex),
            chatIndex: Number(args.chatIndex),
            messageIndex: Number(args.messageIndex),
          });
        }
        return true;
      }
      case 'invokeProvider': {
        const rec = state.providers.get(String(args.providerName || ''));
        if (!rec || typeof rec.fn !== 'function') {
          return { type: 'fail', result: 'Provider not found' };
        }
        const req = { ...((args && args.req) || {}) };
        if (!Array.isArray(req.prompt_chat) && Array.isArray(req.messages)) {
          req.prompt_chat = req.messages;
        }
        let capturedUsage = null;
        req.__maruUsageSink = (u) => {
          capturedUsage = u;
        };
        const callId = args && args.callId ? String(args.callId) : '';
        const ac = typeof AbortController === 'function' ? new AbortController() : null;
        if (callId && ac) {
          state.activeProviderCalls.set(callId, ac);
        }
        try {
          let res = await rec.fn(req, ac ? ac.signal : undefined);
          if (res && res.content && typeof res.content.getReader === 'function') {
            const reader = res.content.getReader();
            const decoder = typeof TextDecoder === 'function' ? new TextDecoder() : null;
            let fullText = '';
            while (true) {
              const { done, value } = await reader.read();
              if (done) break;
              if (typeof value === 'string') {
                fullText += value;
              } else if (value != null) {
                if (decoder) {
                  fullText += decoder.decode(value, { stream: true });
                } else {
                  fullText += String(value);
                }
              }
            }
            if (decoder) {
              fullText += decoder.decode();
            }
            res = { ...res, content: fullText };
          }
          if (res && typeof res === 'object') {
            return { ...res, usage: capturedUsage || res.usage || null };
          }
          return res;
        } finally {
          if (callId) {
            state.activeProviderCalls.delete(callId);
          }
        }
      }
      case 'abortProviderCall': {
        const callId = args && args.callId ? String(args.callId) : '';
        const ac = callId ? state.activeProviderCalls.get(callId) : null;
        if (ac) {
          state.activeProviderCalls.delete(callId);
          try { ac.abort(); } catch (_) {}
          return true;
        }
        return false;
      }
      case 'deliverIpc': {
        const ch = String(args.channel || '');
        const set = state.channels.get(ch);
        if (set && set.size) {
          const meta = { sender: String(args.sender || ''), channel: ch };
          for (const cb of [...set]) {
            if (typeof cb === 'function') {
              await cb(args.message, meta);
            }
          }
        }
        return true;
      }
      case 'runUnloads': {
        for (const fn of [...state.trackedUnloads].reverse()) {
          try { await fn(); } catch (_) {}
        }
        return true;
      }
      case 'syncChatAndExtractSurface': {
        const obsCount = sharedMockDom.getObserverCount();
        if (obsCount > 0 && Array.isArray(args.messages)) {
          sharedMockDom.syncChatMessages(args.messages);
        }
        const hasRows = Boolean(sharedMockDom.chatScreen && sharedMockDom.chatScreen.childNodes && sharedMockDom.chatScreen.childNodes.length > 0);
        const proj = (obsCount > 0 || hasRows)
          ? sharedMockDom.extractChatSurfaceProjections()
          : { footersByChatId: {}, footersByIndex: {}, bodyHtmlByChatId: {} };
        return {
          obsCount,
          footersByChatId: proj.footersByChatId,
          footersByIndex: proj.footersByIndex,
          bodyHtmlByChatId: proj.bodyHtmlByChatId,
          styles: domLib.collectChatSurfaceStyles(sharedMockDom),
        };
      }
      case 'extractChatSurface': {
        const obsCount = sharedMockDom.getObserverCount();
        const hasRows = Boolean(sharedMockDom.chatScreen && sharedMockDom.chatScreen.childNodes && sharedMockDom.chatScreen.childNodes.length > 0);
        const proj = (obsCount > 0 || hasRows)
          ? sharedMockDom.extractChatSurfaceProjections()
          : { footersByChatId: {}, footersByIndex: {}, bodyHtmlByChatId: {} };
        return {
          obsCount,
          footersByChatId: proj.footersByChatId,
          footersByIndex: proj.footersByIndex,
          bodyHtmlByChatId: proj.bodyHtmlByChatId,
          styles: domLib.collectChatSurfaceStyles(sharedMockDom),
        };
      }
      case 'extractOverlayBlocks': {
        return domLib.extractOverlayBlocks(sharedMockDom);
      }
      case 'getOverlaySnapshot': {
        return getOverlaySnapshot();
      }
      case 'dispatchSurfaceAction': {
        const beforeHtml = domLib.extractOverlayBlocks(sharedMockDom).join('\n');
        if (Array.isArray(args.syncedMsgs) && args.syncedMsgs.length) {
          sharedMockDom.syncChatMessages(args.syncedMsgs);
        }
        const liveEl = sharedMockDom.findChatSurfaceInteractiveElement(args.matchOpts || {});
        let matchedLive = false;
        if (liveEl) {
          matchedLive = true;
          await sharedMockDom.dispatchSurfaceClick(liveEl, 24, 24);
        } else {
          const el = sharedMockDom.mountSurfaceActionElement(args.actionHtml || '', args.dataset || {}, {
            msgIndex: Number(args.msgIndex ?? -1),
            chatId: String(args.chatId || ''),
          });
          try {
            await sharedMockDom.dispatchSurfaceClick(el, 24, 24);
          } finally {
            if (el && el._rsTempWrapper) el._rsTempWrapper.remove();
            else if (el) el.remove();
          }
        }
        return { matchedLive, beforeHtml };
      }
      case 'dispatchRootWidgetClick': {
        const beforeOverlayHtml = domLib.extractOverlayBlocks(sharedMockDom).join('\n');
        const liveEl = sharedMockDom.findRootInteractiveElement(args.matchOpts || {});
        if (liveEl) {
          const et = String(args.eventType || 'click');
          if (et === 'input' || et === 'change') {
            await sharedMockDom.dispatchElementInput(liveEl, {
              value: args.value,
              checked: args.checked,
              eventType: et,
            });
          } else {
            await sharedMockDom.dispatchSurfaceClick(liveEl, Number(args.x) || 24, Number(args.y) || 24);
          }
          return { matchedLive: true, beforeOverlayHtml };
        }
        const el = sharedMockDom.mountSurfaceActionElement(args.actionHtml || '', args.dataset || {});
        try {
          await sharedMockDom.dispatchSurfaceClick(el, Number(args.x) || 24, Number(args.y) || 24);
        } finally {
          el.remove();
        }
        return { matchedLive: false, beforeOverlayHtml };
      }
      case 'dispatchRootWidgetDrag': {
        if (args.viewportWidth && args.viewportHeight) {
          sharedMockDom.setViewportSize(Number(args.viewportWidth), Number(args.viewportHeight));
        }
        const liveEl = sharedMockDom.findRootInteractiveElement(args.matchOpts || {});
        if (!liveEl) return { matchedLive: false };
        await sharedMockDom.dispatchPointerDrag(liveEl, {
          startX: Number(args.startX) || 0,
          startY: Number(args.startY) || 0,
          endX: Number(args.endX) || 0,
          endY: Number(args.endY) || 0,
          steps: 4,
        });
        return { matchedLive: true };
      }
      case 'prepareFloatingPopupWidgets': {
        if (args.autoExpand !== false) {
          const rootNode = sharedMockDom.documentElement || sharedMockDom.body;
          const sec = rootNode && typeof rootNode.querySelector === 'function'
            ? rootNode.querySelector('.x-risu-am-generation-count')
            : null;
          if (sec) {
            const xExp = sec.getAttribute('x-am-expanded');
            const dExp = sec.getAttribute('data-am-expanded');
            if (xExp !== 'true' && dExp !== 'true') {
              const toggleBtn = sec.querySelector('[data-am-runtime-generation-count-action="toggle"]');
              if (toggleBtn) {
                await sharedMockDom.dispatchSurfaceClick(toggleBtn, 24, 24);
              }
            }
          }
        }
        return true;
      }
      case 'getRootFloatingWidgets': {
        if (!sharedMockDom || (!sharedMockDom.body && !sharedMockDom.documentElement)) return null;
        const sharedLiveGui = frameMockDom === sharedMockDom ? state.liveGui : null;
        const styles = domLib.collectMockDomStyles(sharedMockDom);
        const blocks = [];
        let nonIdleBlockCount = 0;
        let idleOnlyBlockCount = 0;
        const topNodes = [];
        const seenNodes = new Set();
        for (const ch of (sharedMockDom.body ? sharedMockDom.body.children : [])) {
          if (ch && !seenNodes.has(ch)) { seenNodes.add(ch); topNodes.push(ch); }
        }
        for (const ch of (sharedMockDom.documentElement ? sharedMockDom.documentElement.children : [])) {
          if (!ch || ch === sharedMockDom.head || ch === sharedMockDom.body || seenNodes.has(ch)) continue;
          seenNodes.add(ch);
          topNodes.push(ch);
        }
        for (const ch of topNodes) {
          if (!ch || ch === sharedMockDom.chatScreen || ch.tagName === 'STYLE' || ch.tagName === 'SCRIPT') continue;
          if (domLib.isNodeVisiblyHidden(ch)) continue;
          if (typeof ch.hasAttribute === 'function' && ch.hasAttribute('data-plugin-chat-panel')) continue;
          if (sharedLiveGui && sharedLiveGui.open) {
            const isAmWidget = typeof ch.hasAttribute === 'function' && (
              ch.hasAttribute('data-am-floating-viewport') ||
              ch.hasAttribute('data-am-count-region') ||
              ch.hasAttribute('data-am-toast-region')
            );
            if (!isAmWidget && (!sharedLiveGui.preOpenNodes.has(ch) || sharedLiveGui.preOpenStates.has(ch))) {
              continue;
            }
          }
          if (typeof ch.hasAttribute === 'function' && ch.hasAttribute('data-am-floating-viewport')) {
            const subBlocks = [];
            for (const sub of ch.children || []) {
              if (!sub || sub.tagName === 'STYLE' || sub.tagName === 'SCRIPT' || domLib.isNodeVisiblyHidden(sub)) continue;
              if (!domLib.hasVisibleContent(sub)) continue;
              subBlocks.push(sub.outerHTML);
            }
            if (subBlocks.length) {
              blocks.push(...subBlocks);
              nonIdleBlockCount += subBlocks.length;
            }
            continue;
          }
          const countReg = typeof ch.querySelector === 'function' ? ch.querySelector('[data-am-count-region]') : null;
          const toastReg = typeof ch.querySelector === 'function' ? ch.querySelector('[data-am-toast-region]') : null;
          const isIdleAmCount = Boolean(
            countReg &&
            countReg.getAttribute('x-am-count-visible') === 'false' &&
            (!toastReg || !(toastReg.innerHTML || '').trim())
          );
          if (!args.includeIdleWidgets && isIdleAmCount) continue;
          if (!domLib.hasVisibleContent(ch)) continue;
          blocks.push(ch.outerHTML);
          if (isIdleAmCount) idleOnlyBlockCount += 1;
          else nonIdleBlockCount += 1;
        }
        recordModalCatalog(sharedMockDom);
        const modals = getKnownModalsList();
        const containerVisible = Boolean(state.liveGui.open && frameMockDom && frameMockDom.hasVisibleLiveGuiContent());
        return {
          blocks,
          styles,
          modals,
          fromIdleInclude: Boolean(args.includeIdleWidgets && idleOnlyBlockCount > 0 && nonIdleBlockCount === 0),
          containerVisible,
          liveOpen: state.liveGui.open,
          liveOpenSeq: state.liveGui.openSeq,
          liveAttached: state.liveGui.attached,
          liveEntryId: state.liveGui.activeEntryId,
        };
      }
      // ---- Live GUI operations on frameMockDom ----
      case 'liveSnapshotPreOpenAndRunEntry': {
        const live = state.liveGui;
        domLib.snapshotPreOpenState({ liveGui: live }, frameMockDom);
        live.open = true;
        live.attached = false;
        live.activeEntryId = String(args.entryId || '');
        const pendingBefore = pendingWork();
        const isPainted = () => frameMockDom.hasVisibleLiveGuiContent();
        const cb = state.uiCallbacks.get(live.activeEntryId);
        let runError = '';
        if (typeof cb === 'function') {
          runError = await runUiHandler(() => cb(), 8000, isPainted);
          // Plugins that build their screen once (React roots, cached panels) only un-hide it
          // on later opens. The viewer took that screen out of the document when it was closed,
          // so put it back if the plugin did not draw a new one.
          const detached = live.detachedNodes;
          for (let waited = 0; detached.length && !isPainted() && waited < 160; waited += 20) await sleep(20);
          if (detached.length && !isPainted()) {
            for (const { node, parent } of detached) {
              if (!node.parentNode) parent.appendChild(node);
            }
          }
        }
        live.detachedNodes = [];
        return { runError, pendingBefore, openSeq: live.openSeq };
      }
      case 'liveAttachState': {
        state.liveGui.attached = true;
        state.liveGui.activeEntryId = '';
        return { openSeq: state.liveGui.openSeq };
      }
      case 'liveSerialize': {
        const snap = frameMockDom.serializeLiveGuiDom();
        state.liveGui.snapSeq += 1;
        return {
          styles: snap.styles || [],
          html: snap.html || '',
          rootAttrs: snap.rootAttrs || null,
          snapSeq: state.liveGui.snapSeq,
          ...liveStateFields(),
        };
      }
      case 'liveProbe': {
        return liveStateFields();
      }
      case 'liveDispatchEvent': {
        const pendingBefore = pendingWork();
        const el = args.nodeId ? frameMockDom.findElementByNodeId(Number(args.nodeId)) : null;
        let matched = Boolean(el);
        let handler = null;
        if (args.eventType === 'keydown' || args.eventType === 'keyup') {
          const keyInit = {
            key: String(args.key || ''),
            code: String(args.code || ''),
            altKey: Boolean(args.altKey),
            ctrlKey: Boolean(args.ctrlKey),
            metaKey: Boolean(args.metaKey),
            shiftKey: Boolean(args.shiftKey),
          };
          handler = async () => {
            const res = await frameMockDom.dispatchKeyboard(el, args.eventType, keyInit);
            if (!(res && res.defaultPrevented) && sharedMockDom !== frameMockDom) {
              await sharedMockDom.dispatchKeyboard(sharedMockDom.body, args.eventType, keyInit);
            }
          };
          matched = true;
        } else if (el && (args.eventType === 'input' || args.eventType === 'change')) {
          handler = () => frameMockDom.dispatchElementInput(el, {
            value: args.value,
            checked: args.checked,
            eventType: args.eventType,
            fireClick: Boolean(args.fireClick),
          });
        } else if (el) {
          handler = () => frameMockDom.dispatchSurfaceClick(el, Number(args.x) || 24, Number(args.y) || 24);
        }
        const error = handler ? await runUiHandler(handler, 2500) : '';
        return { matched, pendingBefore, error };
      }
      case 'liveDispatchFiles': {
        const nid = Number(args.nodeId) || 0;
        const remembered = state.liveGui.filePickTargets.get(nid);
        let targetDom = frameMockDom;
        let el = null;
        if (remembered && remembered.element) {
          el = remembered.element;
          targetDom = remembered.dom === 'root' ? sharedMockDom : frameMockDom;
        } else {
          el = frameMockDom.findElementByNodeId(nid);
          if (!el && sharedMockDom !== frameMockDom) {
            el = sharedMockDom.findElementByNodeId(nid);
            targetDom = sharedMockDom;
          }
        }
        const fileObjs = (Array.isArray(args.files) ? args.files : []).map((f) => new File(
          [decodeB64(f.dataB64)],
          String(f.name || 'file'),
          { type: String(f.type || ''), lastModified: Number(f.lastModified) || Date.now() }
        ));
        const pendingBefore = pendingWork();
        if (!el) return { matched: false, pendingBefore };
        const error = await runUiHandler(() => targetDom.dispatchFileSelection(el, fileObjs), 5000);
        state.liveGui.filePickTargets.delete(nid);
        return { matched: true, pendingBefore, error };
      }
      case 'liveCloseAttachedEscape': {
        if (state.liveGui.open) {
          const res = await frameMockDom.dispatchKeyboard(null, 'keydown', { key: 'Escape', code: 'Escape' });
          if (state.liveGui.open && !(res && res.defaultPrevented) && sharedMockDom !== frameMockDom) {
            await sharedMockDom.dispatchKeyboard(sharedMockDom.body, 'keydown', { key: 'Escape', code: 'Escape' });
          }
        }
        return { open: state.liveGui.open };
      }
      case 'liveCloseAttachedClick': {
        if (state.liveGui.open && frameMockDom.documentElement) {
          const closeBtn = frameMockDom.documentElement.querySelector([
            'button[aria-label="닫기"]', 'button[title="닫기"]',
            'button[aria-label="Close"]', 'button[aria-label="close"]', 'button[title="Close"]',
            '[data-dialog-close]', '[data-close]', '[data-dismiss]',
          ].join(', '));
          if (closeBtn && !closeBtn.disabled) {
            await frameMockDom.dispatchSurfaceClick(closeBtn, 24, 24);
          }
        }
        return { open: state.liveGui.open };
      }
      case 'liveCloseFinish': {
        // A plugin that hid its own container left its document the way it wants to find it
        // next time (RisuAI never touches a plugin iframe's DOM), so only tidy up after a
        // viewer that was closed from outside.
        if (!args.attached && state.liveGui.open) {
          state.liveGui.detachedNodes = domLib.removeLiveGuiEntryNodes(state.liveGui, frameMockDom);
        }
        state.liveGui.open = false;
        state.liveGui.attached = false;
        state.liveGui.activeEntryId = '';
        state.liveGui.preOpenNodes.clear();
        state.liveGui.preOpenStates.clear();
        return { ok: true, attached: Boolean(args.attached) };
      }
      default:
        throw new Error(`Unknown host->VM method: ${method}`);
    }
  }

  globalThis.__rsInvokeFromHost = function(reqId, method, argsJson) {
    let args = {};
    try { args = argsJson ? JSON.parse(argsJson) : {}; } catch (_) {}
    Promise.resolve()
      .then(() => dispatchHostCommand(method, args))
      .then((res) => {
        __native_reply(reqId, true, JSON.stringify(res === undefined ? null : res));
      })
      .catch((err) => {
        const msg = globalThis.__rsFormatError
          ? globalThis.__rsFormatError(err)
          : (err && err.stack ? String(err.stack) : (err && err.message ? String(err.message) : String(err)));
        __native_reply(reqId, false, JSON.stringify({ error: msg }));
      });
  };
})();
