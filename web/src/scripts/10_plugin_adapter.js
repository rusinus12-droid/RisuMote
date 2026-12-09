// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
  // ===== Backend Plugin Adapter UI & Native Sandboxed Iframe GUI Modal =====
  let backendPluginsCache = [];
  let backendPluginsLoadedAt = 0;
  let backendPluginsLoading = false;
  const openPluginArgsSet = new Set();
  const pluginGuiState = {
    open: false,
    pluginName: '',
    displayName: '',
    entryId: '',
    uiItems: [],
    viewMode: 'gui',
    recallData: null,
    selectedRecallIdx: 0,
    selectedRecallId: 0,
    bannerDismissed: false,
    lastOpenError: '',
    liveView: { rev: '', stylesRev: '', snapSeq: 0 },
    liveShown: false, // the plugin's container has been visible since this view was opened
  };

  function renderBackendPluginsList() {
    const listEl = document.getElementById('backendPluginList');
    const cntEl = document.getElementById('backendPluginCount');
    if (!listEl) return;
    const list = Array.isArray(backendPluginsCache) ? backendPluginsCache : [];
    const activeCnt = list.filter((p) => p && p.enabled).length;
    if (cntEl) cntEl.textContent = activeCnt + ' / ' + list.length + ' 활성';
    if (!list.length) {
      listEl.innerHTML = '<div style="color:var(--sub); font-size:12.5px;">등록된 플러그인이 없습니다. PC 연결 시 [PC 플러그인 동기화] 또는 [.js 추가]를 눌러 주세요.</div>';
      return;
    }
    listEl.innerHTML = list.map((p) => {
      const hookTags = [];
      if (p.hooks && Array.isArray(p.hooks.replacers)) p.hooks.replacers.forEach((r) => hookTags.push(r));
      if (p.hooks && Array.isArray(p.hooks.chatListeners)) p.hooks.chatListeners.forEach((c) => hookTags.push('chat:' + c));
      if (p.hooks && Array.isArray(p.hooks.scriptHandlers)) p.hooks.scriptHandlers.forEach((s) => hookTags.push('script:' + s));
      if (p.hasBodyIntercepter) hookTags.push('body');
      const argsOpen = openPluginArgsSet.has(p.name);
      const argsSchema = Array.isArray(p.argsSchema) ? p.argsSchema : [];
      const argVals = (p.argValues && typeof p.argValues === 'object') ? p.argValues : {};
      let argsHtml = '';
      if (argsOpen && argsSchema.length) {
        argsHtml = '<div class="plg-args">' +
          argsSchema.map((a) => {
            const val = argVals[a.key] !== undefined ? String(argVals[a.key]) : '';
            return '<div>' +
              '<div class="f-label" style="margin:2px 0 3px;">' + esc(a.key) + ' <span style="opacity:0.7;">(' + esc(a.type) + (a.description ? ' · ' + esc(a.description) : '') + ')</span></div>' +
              '<input class="f-inp" type="' + (a.type === 'int' ? 'number' : 'text') + '" data-plg-arg-name="' + esc(p.name) + '" data-plg-arg-key="' + esc(a.key) + '" value="' + esc(val) + '" placeholder="' + esc(a.placeholder || '') + '" style="min-height:34px; padding:6px 10px; font-size:13px;" />' +
            '</div>';
          }).join('') +
          '<div class="btn-row" style="margin-top:4px;"><button type="button" class="btn" data-plg-args-save="' + esc(p.name) + '">💾 인자 저장</button></div>' +
        '</div>';
      }
      return '<div class="plg-item' + (p.enabled ? ' on' : '') + '">' +
        '<div class="plg-head">' +
          '<div class="plg-title">' +
            '<span>' + esc(p.displayName || p.name) + '</span>' +
            '<span class="badge">' + esc(p.source === 'custom' ? '업로드' : 'PC 연동') + '</span>' +
            (p.version ? '<span class="badge">v' + esc(p.version) + '</span>' : '') +
            (p.loaded ? '<span class="badge pc">실행 중</span>' : '') +
          '</div>' +
          '<input type="checkbox" data-plg-toggle="' + esc(p.name) + '" ' + (p.enabled ? 'checked' : '') + ' title="백엔드 어댑터 활성화" />' +
        '</div>' +
        '<div class="plg-meta">' +
          'ID: <code>' + esc(p.name) + '</code>' +
          (hookTags.length ? ' · 훅: ' + esc(hookTags.join(', ')) : '') +
          (p.uiItems && p.uiItems.length ? ' · GUI 메뉴 ' + p.uiItems.length + '개' : '') +
        '</div>' +
        (p.lastError ? '<div class="plg-err">⚠️ ' + esc(p.lastError) + '</div>' : '') +
        '<div class="plg-acts">' +
          '<button type="button" class="pill" data-plg-gui="' + esc(p.name) + '">🖥️ GUI 보기</button>' +
          (argsSchema.length ? '<button type="button" class="pill" data-plg-args-btn="' + esc(p.name) + '">⚙️ 설정 (' + argsSchema.length + ')</button>' : '') +
          (p.source === 'custom' ? '<button type="button" class="pill" data-plg-del="' + esc(p.name) + '" style="color:var(--danger);">🗑️ 삭제</button>' : '') +
        '</div>' +
        argsHtml +
      '</div>';
    }).join('');
  }

  async function loadBackendPlugins(force = false) {
    if (backendPluginsLoading) return;
    if (!force && backendPluginsLoadedAt && (Date.now() - backendPluginsLoadedAt < 5000)) return;
    backendPluginsLoading = true;
    try {
      const res = await api('/api/plugins');
      backendPluginsCache = Array.isArray(res && res.plugins) ? res.plugins : [];
      backendPluginsLoadedAt = Date.now();
      const chk = document.getElementById('remoteDirectOnlyChk');
      if (chk && res) chk.checked = res.remoteDirectOnly !== false;
      renderBackendPluginsList();
    } catch (_) {
    } finally {
      backendPluginsLoading = false;
    }
  }

  function formatRecallTime(ts) {
    const n = Number(ts) || 0;
    if (!n) return '-';
    try {
      return new Date(n).toLocaleTimeString('ko-KR', { hour12: false });
    } catch (_) {
      return String(n);
    }
  }

  async function copyPluginRecallText(txt) {
    const val = String(txt ?? '');
    if (!val) return;
    try {
      if (navigator.clipboard && typeof navigator.clipboard.writeText === 'function') {
        await navigator.clipboard.writeText(val);
        toast('주입된 기억 텍스트를 복사했습니다.');
        return;
      }
    } catch (_) {}
    try {
      const ta = document.createElement('textarea');
      ta.value = val;
      ta.style.cssText = 'position:fixed;left:-9999px;top:-9999px;';
      document.body.appendChild(ta);
      ta.select();
      document.execCommand('copy');
      ta.remove();
      toast('주입된 기억 텍스트를 복사했습니다.');
    } catch (_) {
      toast('복사에 실패했습니다.');
    }
  }

  function getRecallItemChars(item) {
    if (!item || typeof item !== 'object') return 0;
    const direct = Number(item.totalInjectedChars) || 0;
    if (direct > 0) return direct;
    const blocks = Array.isArray(item.injectedBlocks) ? item.injectedBlocks : [];
    return blocks.reduce((acc, b) => acc + (Number(b && b.addedChars) || String((b && b.text) || '').length), 0);
  }

  function getRecallItemCount(item) {
    if (!item || typeof item !== 'object') return 0;
    const direct = Number(item.injectedCount) || 0;
    if (direct > 0) return direct;
    const blocks = Array.isArray(item.injectedBlocks) ? item.injectedBlocks : [];
    return blocks.length;
  }

  function pickPreferredRecallIdx(history, rec) {
    const list = Array.isArray(history) ? history : [];
    if (!list.length) return 0;
    const recIdx = rec && Number.isInteger(rec.recommendedIndex) ? rec.recommendedIndex : -1;
    if (recIdx >= 0 && recIdx < list.length) return recIdx;
    let idx = list.findIndex((h) => h && h.matchesCurrentChat && getRecallItemChars(h) > 0);
    if (idx >= 0) return idx;
    idx = list.findIndex((h) => h && h.matchesCurrentChat);
    if (idx >= 0) return idx;
    idx = list.findIndex((h) => getRecallItemChars(h) > 0);
    if (idx >= 0) return idx;
    return 0;
  }

  function renderPluginGuiRecallUi() {
    const toggleBtn = document.getElementById('pluginGuiRecallToggleBtn');
    const liveBtn = document.getElementById('pluginGuiLiveToggleBtn');
    const barEl = document.getElementById('pluginGuiRecallBar');
    const frameEl = document.getElementById('pluginGuiFrame');
    const liveFrameEl = document.getElementById('pluginGuiLiveFrame');
    const paneEl = document.getElementById('pluginGuiRecallPane');
    const rec = pluginGuiState.recallData;
    const history = rec && Array.isArray(rec.history) ? rec.history : [];
    const idx = history.length ? Math.max(0, Math.min(history.length - 1, Number(pluginGuiState.selectedRecallIdx) || 0)) : 0;
    pluginGuiState.selectedRecallIdx = idx;
    const activeItem = history.length ? history[idx] : null;
    const activeCount = getRecallItemCount(activeItem);
    const activeChars = getRecallItemChars(activeItem);
    const totalHookRuns = ((rec && rec.beforeRequestRuns) || 0)
      + ((rec && rec.bodyIntercepterRuns) || 0)
      + ((rec && rec.afterRequestRuns) || 0)
      + ((rec && rec.outputRuns) || 0);
    const storageReads = (rec && rec.storageReads) || 0;
    const storageWrites = (rec && rec.storageWrites) || 0;
    const storageErrors = (rec && rec.storageErrors) || 0;
    const lastStorageError = (rec && rec.lastStorageError) || '';
    const recentStorageKeys = (rec && Array.isArray(rec.recentStorageKeys)) ? rec.recentStorageKeys : [];
    const pendingDirtyCount = (rec && rec.pendingDirtyCount) || 0;
    const isRecallView = pluginGuiState.viewMode === 'recall';
    const isLiveView = pluginGuiState.viewMode === 'live';

    if (liveBtn) {
      liveBtn.textContent = isLiveView ? '🖥️ 브라우저 GUI' : '⚡ 라이브 GUI';
      liveBtn.className = isLiveView ? 'pill active' : 'pill';
    }

    if (toggleBtn) {
      if (isRecallView) {
        toggleBtn.textContent = '🖥️ 플러그인 GUI로 돌아가기';
        toggleBtn.className = 'pill active';
      } else if (activeItem && activeChars > 0) {
        toggleBtn.textContent = '🧠 이번 회상·주입 (' + activeCount + '블록 · ' + activeChars.toLocaleString() + '자)';
        toggleBtn.className = 'pill active';
      } else if (totalHookRuns > 0 || history.length > 0) {
        toggleBtn.textContent = '🧠 백엔드 실행 기록 (' + Math.max(totalHookRuns, history.length) + '회)';
        toggleBtn.className = 'pill';
      } else if (storageWrites > 0) {
        toggleBtn.textContent = '🧠 스토리지 기록 (' + storageWrites + '회)';
        toggleBtn.className = 'pill';
      } else {
        toggleBtn.textContent = '🧠 백엔드 회상 기록 (0)';
        toggleBtn.className = 'pill';
      }
    }

    if (barEl) {
      if (!isRecallView && !isLiveView) {
        // The browser GUI is a second copy of the plugin booted in this page. It never sees the
        // backend copy's in-memory results, and data both copies keep in memory diverges:
        // whichever copy saves last overwrites the other's changes.
        barEl.innerHTML =
          '<div style="min-width:0; flex:1 1 260px;">' +
            '<b>⚠️ 브라우저 GUI는 플러그인을 이 기기에서 따로 한 번 더 실행한 화면입니다.</b>' +
            ' <span style="color:var(--sub);">백엔드의 실시간 실행 결과가 보이지 않고, 여기서 바꾼 채팅별 기록은 백엔드가 다음 저장 때 되돌릴 수 있습니다. 확인과 편집은 <b>⚡ 라이브 GUI</b>에서 해 주세요.</span>' +
          '</div>' +
          '<div style="display:flex; gap:6px; align-items:center;">' +
            '<button type="button" class="pill active" data-plg-gui-open-live="1">⚡ 라이브 GUI로 돌아가기</button>' +
            '<button type="button" class="pill" data-plg-gui-open-recall="1">실행·저장 내역</button>' +
          '</div>';
        barEl.style.display = 'flex';
      } else {
        barEl.style.display = 'none';
      }
    }

    if (frameEl) frameEl.style.display = (!isRecallView && !isLiveView) ? 'block' : 'none';
    if (liveFrameEl) liveFrameEl.style.display = isLiveView ? 'block' : 'none';
    if (!paneEl) return;
    paneEl.style.display = isRecallView ? 'flex' : 'none';
    if (!isRecallView) return;

    const item = activeItem;
    const blocks = item && Array.isArray(item.injectedBlocks) ? item.injectedBlocks : [];

    const noticeHtml =
      '<div class="plg-recall-notice">' +
        '<div>💡 RisuMote에서는 플러그인 본체(<code>beforeRequest</code> / <code>afterRequest</code> / <code>chatOutput</code>)가 <b>PC 백엔드 VM</b>에서 실행됩니다. <b>⚡ 라이브 GUI</b>는 그 플러그인의 화면을 그대로 보여 주므로 실시간 실행 결과와 저장 기록이 항상 일치합니다. 브라우저 GUI는 이 기기에서 플러그인을 따로 한 번 더 실행한 사본이라 실행 결과가 보이지 않습니다.</div>' +
        '<div style="display:flex; gap:6px; align-items:center; flex-wrap:wrap;">' +
          '<button type="button" class="pill active" data-plg-gui-open-live="1">⚡ 라이브 GUI 보기</button>' +
          '<button type="button" class="pill" data-plg-gui-recall-refresh="1">↻ 기록 새로고침</button>' +
          (blocks.length ? '<button type="button" class="pill" data-plg-recall-copy-all="1">📋 전체 주입 텍스트 복사</button>' : '') +
        '</div>' +
      '</div>';

    const storageSub = '최근: ' + formatRecallTime(rec && rec.lastStorageWriteAt)
      + (storageErrors > 0 ? ' · 오류 ' + storageErrors + '회' : '')
      + (pendingDirtyCount > 0 ? ' · 대기 ' + pendingDirtyCount + '건' : '');

    const statsHtml =
      '<div class="plg-recall-stats">' +
        '<div class="plg-recall-stat">' +
          '<div class="plg-recall-stat-label">beforeRequest (회상·주입)</div>' +
          '<div class="plg-recall-stat-val">' + Math.max((rec && rec.beforeRequestRuns) || 0, (rec && rec.bodyIntercepterRuns) || 0) + '회</div>' +
          '<div class="plg-recall-stat-sub">최근: ' + formatRecallTime(Math.max((rec && rec.lastBeforeRequestAt) || 0, (rec && rec.lastBodyIntercepterAt) || 0)) + '</div>' +
        '</div>' +
        '<div class="plg-recall-stat">' +
          '<div class="plg-recall-stat-label">afterRequest (후처리)</div>' +
          '<div class="plg-recall-stat-val">' + ((rec && rec.afterRequestRuns) || 0) + '회</div>' +
          '<div class="plg-recall-stat-sub">최근: ' + formatRecallTime(rec && rec.lastAfterRequestAt) + '</div>' +
        '</div>' +
        '<div class="plg-recall-stat">' +
          '<div class="plg-recall-stat-label">chatOutput (턴 확정 캡처)</div>' +
          '<div class="plg-recall-stat-val">' + ((rec && rec.outputRuns) || 0) + '회</div>' +
          '<div class="plg-recall-stat-sub">최근: ' + formatRecallTime(rec && rec.lastOutputAt) + '</div>' +
        '</div>' +
        '<div class="plg-recall-stat">' +
          '<div class="plg-recall-stat-label">선택 턴 주입 요약</div>' +
          '<div class="plg-recall-stat-val">' + (item ? (activeCount + '블록 · ' + activeChars.toLocaleString() + '자') : '-') + '</div>' +
          '<div class="plg-recall-stat-sub">' + (item ? ('소요 ' + item.durationMs + 'ms · API ' + (item.fetchCount || 0) + '회 · LLM ' + (item.llmCount || 0) + '회') : '실행 기록 없음') + '</div>' +
        '</div>' +
        '<div class="plg-recall-stat">' +
          '<div class="plg-recall-stat-label">스토리지 기록 상태</div>' +
          '<div class="plg-recall-stat-val">쓰기 ' + storageWrites + ' · 읽기 ' + storageReads + '</div>' +
          '<div class="plg-recall-stat-sub">' + esc(storageSub) + '</div>' +
        '</div>' +
      '</div>';

    const storageDetailHtml = (lastStorageError || recentStorageKeys.length)
      ? '<div style="border:1px solid var(--border); border-radius:10px; padding:8px 12px; background:var(--surface); font-size:12px; color:var(--sub); display:flex; flex-direction:column; gap:6px;">' +
          (lastStorageError ? '<div style="color:#fca5a5;"><b>최근 스토리지 오류:</b> ' + esc(lastStorageError) + '</div>' : '') +
          (recentStorageKeys.length ? '<div><b>최근 기록 키 (' + recentStorageKeys.length + '개):</b> ' + recentStorageKeys.slice(0, 12).map((k) => '<code>' + esc(k) + '</code>').join(' ') + '</div>' : '') +
        '</div>'
      : '';

    let bodyHtml = '';
    if (!item) {
      bodyHtml =
        '<div style="padding:20px; border:1px dashed var(--border); border-radius:12px; color:var(--sub); font-size:13px; text-align:center;">' +
          (storageWrites > 0
            ? '현재 턴 주입 이력은 비어 있으나, 플러그인 스토리지 쓰기가 <b>' + storageWrites + '회</b> 기록되었습니다.'
            : '현재 릴레이 서버 세션에서 아직 백엔드 요청(채팅 전송/생성)이 실행되지 않았습니다.<br/>메시지를 한 번 전송한 뒤 다시 확인하면 실제로 프롬프트에 주입된 기억 텍스트를 그대로 볼 수 있습니다.') +
        '</div>';
    } else {
      const turnsHtml =
        '<div class="plg-recall-turns">' +
          '<span style="font-size:12px; font-weight:700; color:var(--sub); margin-right:2px;">최근 실행 이력 (' + history.length + '건):</span>' +
          history.map((h, i) => {
            const activeCls = i === idx ? 'pill active' : 'pill';
            const chatBadge = h.matchesCurrentChat ? '현재 채팅 · ' : '';
            const hCount = getRecallItemCount(h);
            const hChars = getRecallItemChars(h);
            const label = chatBadge + formatRecallTime(h.at) + ' (' + hCount + '블록/' + hChars.toLocaleString() + '자)';
            return '<button type="button" class="' + activeCls + '" data-plg-recall-turn="' + i + '">' + esc(label) + '</button>';
          }).join('') +
        '</div>';

      const metaLine =
        '<div style="font-size:12px; color:var(--sub); display:flex; flex-wrap:wrap; gap:8px; align-items:center;">' +
          '<span>대상: <b>' + esc(item.charName || '현재 캐릭터') + '</b>' + (item.chatName ? ' · ' + esc(item.chatName) : '') + '</span>' +
          (item.userPreview ? '<span>· 입력: <code>' + esc(item.userPreview) + '</code></span>' : '') +
          '<span>· 메시지 ' + item.beforeCount + ' → ' + item.afterCount + '개</span>' +
          (item.strippedCount > 0 ? '<span>· 기존 메시지 정리 ' + item.strippedCount + '건 (-' + (item.totalRemovedChars || 0).toLocaleString() + '자)</span>' : '') +
        '</div>';

      const errHtml = item.error
        ? '<div style="padding:10px 12px; border-radius:10px; border:1px solid #ef4444; background:rgba(239,68,68,0.12); color:#fca5a5; font-size:12.5px;"><b>훅 실행 오류:</b> ' + esc(item.error) + '</div>'
        : '';

      const blocksHtml = blocks.length
        ? blocks.map((b, bi) => {
            const kindLabel = b.kind === 'added' ? '신규 메시지 추가' : '기존 메시지 삽입';
            const roleBadge = b.role ? ' [' + esc(b.role) + ']' : '';
            const truncNote = b.truncated ? ' (앞 48,000자 표시)' : '';
            const rawBlockText = String(b.text || '');
            const lineCount = rawBlockText ? rawBlockText.split('\n').length : 0;
            return (
              '<div class="plg-recall-block">' +
                '<div class="plg-recall-block-head">' +
                  '<div><b>#' + (bi + 1) + ' ' + kindLabel + roleBadge + '</b> <span style="color:var(--sub);">· 위치 #' + ((b.index || 0) + 1) + ' · +' + (b.addedChars || 0).toLocaleString() + '자' + (lineCount ? ' · ' + lineCount + '줄' : '') + (b.removedChars ? ' / -' + b.removedChars.toLocaleString() + '자' : '') + truncNote + '</span></div>' +
                  '<div style="display:flex; gap:6px; align-items:center;">' +
                    '<button type="button" class="pill" data-plg-recall-toggle-block="' + bi + '">▾ 접기</button>' +
                    '<button type="button" class="pill" data-plg-recall-copy-idx="' + bi + '">📋 복사</button>' +
                  '</div>' +
                '</div>' +
                '<pre class="plg-recall-pre">' + esc(rawBlockText) + '</pre>' +
              '</div>'
            );
          }).join('')
        : '<div style="padding:16px; border:1px dashed var(--border); border-radius:12px; color:var(--sub); font-size:12.5px;">이 실행에서는 프롬프트에 새로 추가되거나 삽입된 기억 텍스트가 없었습니다 (0자 주입).</div>';

      const afterReq = rec && rec.lastAfterRequest;
      const hasDetails = Boolean((item.stepLogs && item.stepLogs.length) || afterReq);
      const detailsHtml = hasDetails
        ? '<details style="border:1px solid var(--border); border-radius:10px; padding:8px 12px; background:var(--surface);">' +
            '<summary style="cursor:pointer; font-size:12px; font-weight:700;">단계별 로그 및 afterRequest 상태</summary>' +
            '<div style="margin-top:8px; font-size:12px; color:var(--sub); display:flex; flex-direction:column; gap:6px;">' +
              (afterReq ? '<div><b>최근 afterRequest:</b> ' + formatRecallTime(afterReq.at) + ' · 소요 ' + afterReq.durationMs + 'ms · API ' + (afterReq.fetchCount || 0) + '회 · LLM ' + (afterReq.llmCount || 0) + '회' + (afterReq.error ? ' · 오류: ' + esc(afterReq.error) : '') + '</div>' : '') +
              ((item.stepLogs && item.stepLogs.length) ? '<div><b>단계 로그:</b><ul style="margin:4px 0 0 18px; padding:0;">' + item.stepLogs.map((l) => '<li>' + esc(l) + '</li>').join('') + '</ul></div>' : '') +
            '</div>' +
          '</details>'
        : '';

      bodyHtml = turnsHtml + metaLine + errHtml + blocksHtml + detailsHtml;
    }

    paneEl.innerHTML = noticeHtml + statsHtml + storageDetailHtml + bodyHtml;
  }

  async function loadPluginGuiRecall(pluginName) {
    if (!pluginName) return;
    try {
      const snap = (lastState && lastState.snapshot) || {};
      const chatUuid = String(snap.chatUuid || '');
      const res = await api('/api/plugins/runtime-recall?name=' + encodeURIComponent(pluginName) + '&chatUuid=' + encodeURIComponent(chatUuid));
      if (!pluginGuiState.open || pluginGuiState.pluginName !== pluginName) return;
      pluginGuiState.recallData = (res && res.recall) || null;
      const hist = (pluginGuiState.recallData && Array.isArray(pluginGuiState.recallData.history)) ? pluginGuiState.recallData.history : [];
      const manualIdx = pluginGuiState.selectedRecallId
        ? hist.findIndex((h) => h && h.id === pluginGuiState.selectedRecallId)
        : -1;
      if (manualIdx >= 0) {
        pluginGuiState.selectedRecallIdx = manualIdx;
      } else {
        pluginGuiState.selectedRecallId = 0;
        pluginGuiState.selectedRecallIdx = pickPreferredRecallIdx(hist, pluginGuiState.recallData);
      }
      renderPluginGuiRecallUi();
    } catch (_) {}
  }

  // The live GUI viewer frames are opaque and credential-less; they ask this page to fetch
  // relay-hosted images (only same-origin asset/vm-blob paths, only media types).
  async function serveLiveGuiAsset(frame, ld) {
    const reply = { __rsLiveGuiAssetRes: 1, reqId: ld.reqId, url: String(ld.url || ''), ok: false };
    try {
      const u = new URL(reply.url, location.origin);
      const allowed = u.origin === location.origin
        && reply.url.indexOf('..') < 0
        && (u.pathname.indexOf('/api/asset/') === 0 || u.pathname.indexOf('/api/plugins/vm-blob/') === 0);
      if (allowed) {
        const res = await fetch(u.pathname + u.search, { headers: { 'X-RisuMote-Token': token } });
        const type = String(res.headers.get('Content-Type') || '').toLowerCase();
        if (res.ok && /^(?:image|audio|video)[/]/.test(type)) {
          reply.buffer = await res.arrayBuffer();
          reply.type = type;
          reply.ok = true;
        }
      }
    } catch (_) {}
    if (frame && frame.contentWindow) {
      frame.contentWindow.postMessage(reply, '*', reply.buffer ? [reply.buffer] : []);
    }
  }

  // What a live GUI viewer currently has on screen. Sent with every poll and event so the server
  // answers relative to it: a response that got lost, aborted or overtaken on the way is then
  // repaired by the next one instead of leaving a stale screen behind.
  function newLiveGuiView() {
    return { rev: '', stylesRev: '', snapSeq: 0 };
  }

  // False for a response that is older than one already handled.
  function takeLiveGuiResponse(view, res) {
    const seq = Number(res && res.snapSeq) || 0;
    if (seq && seq < view.snapSeq) return false;
    if (seq) view.snapSeq = seq;
    return true;
  }

  function noteLiveGuiRendered(view, res) {
    const stylesMatch = !res.stylesUnchanged || res.stylesRev === view.stylesRev;
    if (!res.stylesUnchanged) view.stylesRev = res.stylesRev || '';
    view.rev = stylesMatch ? (res.rev || '') : '';
  }

  function liveGuiViewFor(pluginName) {
    if (pluginContainerState.open && pluginContainerState.pluginName === pluginName) return pluginContainerState.view;
    return pluginGuiState.liveView;
  }

  function buildLiveGuiEventBody(pluginName, ld) {
    const view = liveGuiViewFor(pluginName);
    return {
      pluginName,
      rev: view.rev,
      stylesRev: view.stylesRev,
      nodeId: ld.nodeId || 0,
      eventType: ld.eventType || 'click',
      value: ld.value,
      checked: ld.checked,
      fireClick: Boolean(ld.fireClick),
      x: ld.x,
      y: ld.y,
      key: ld.key || '',
      code: ld.code || '',
      altKey: Boolean(ld.altKey),
      ctrlKey: Boolean(ld.ctrlKey),
      metaKey: Boolean(ld.metaKey),
      shiftKey: Boolean(ld.shiftKey),
    };
  }

