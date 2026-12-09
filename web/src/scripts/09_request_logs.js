// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
  // ---------- Request Log Viewer ----------
  let reqLogsCache = [];
  let reqLogSummaryCache = null;
  let reqLogFilter = 'all';
  let reqLogGroupByLane = false;
  let reqLogModalOpen = false;
  let reqLogActiveDetail = null;
  let reqLogDetailLoading = false;
  let reqLogDetailTab = 'messages';
  let reqLogMsgQuery = '';

  function formatLogSource(src) {
    if (src === 'proxy') return '프록시';
    if (src === 'direct_chat') return '원격채팅';
    if (src === 'direct_reroll') return '원격리롤';
    if (src === 'translate') return '번역';
    return src || 'LLM';
  }

  function formatLogTime(iso) {
    if (!iso) return '-';
    const d = new Date(iso);
    if (Number.isNaN(d.getTime())) return String(iso);
    return d.toLocaleTimeString('ko-KR', { hour12: false, hour: '2-digit', minute: '2-digit', second: '2-digit' });
  }

  function formatLogDuration(ms) {
    const n = Number(ms || 0);
    if (n >= 1000) return (n / 1000).toFixed(2) + 's';
    return Math.round(n) + 'ms';
  }

  function formatUsd(val) {
    if (val === null || val === undefined || Number.isNaN(Number(val))) return '-';
    return '$' + Number(val).toFixed(4);
  }

  function buildCacheGuardSummaryHtml(summary) {
    if (!summary || !summary.totalRequests) return '';
    const avgHit = summary.avgServerHitPct !== null && summary.avgServerHitPct !== undefined ? (summary.avgServerHitPct + '%') : '미보고';
    return (
      '<span class="cg-stat">🛡️ 서사 ' + Number(summary.narrativeCount || 0) + '건</span>' +
      '<span class="cg-stat">📂 그룹 ' + Number(summary.laneCount || 0) + '개</span>' +
      '<span class="cg-stat ' + (summary.brokenCount > 0 ? 'brk' : 'ok') + '">⚠️ 깨짐 ' + Number(summary.brokenCount || 0) + '건</span>' +
      '<span class="cg-stat">🚫 보조/제외 ' + Number(summary.excludedCount || 0) + '건</span>' +
      '<span class="cg-stat">⚡ 평균 KV 적중 ' + esc(avgHit) + '</span>' +
      (summary.totalSavingsUsd > 0 ? '<span class="cg-stat ok">💰 절감 ' + esc(formatUsd(summary.totalSavingsUsd)) + '</span>' : '')
    );
  }

  function renderCacheGuardBadgeHtml(item) {
    const cg = item && item.cacheGuard;
    if (!cg) return '';
    if (!cg.eligible) {
      return '<span class="req-log-badge cg-excl" title="하야쿠/플래시백 등 비서사 요청은 캐시 비교에서 제외됩니다">' + esc('제외 · ' + (cg.excludedLabel || cg.excludedReason || '보조')) + '</span>';
    }
    const remoteBadge = cg.isRemotePrompt
      ? '<span class="req-log-badge src" title="원격 프롬프트 메인 서사로 인식되어 캐싱 감시 중">🍃 원격 서사</span>'
      : '';
    const laneBadge = '<span class="req-log-badge cg-lane">' + esc((cg.laneLabel || '그룹') + ' · T' + (cg.turnIndex || 1)) + '</span>';
    let statusBadge = '';
    if (cg.verdict === 'baseline') {
      statusBadge = '<span class="req-log-badge cg-lane">기준선</span>';
    } else if (cg.cacheBroken) {
      const pctText = cg.prefixMatchPct !== null && cg.prefixMatchPct !== undefined ? (' ' + cg.prefixMatchPct + '%') : '';
      statusBadge = '<span class="req-log-badge cg-brk">⚠️ 캐시 깨짐' + esc(pctText) + '</span>';
    } else {
      const hitText = cg.serverHitPct !== null && cg.serverHitPct !== undefined ? ('KV ' + cg.serverHitPct + '%') : '🛡️ 캐시 유지';
      statusBadge = '<span class="req-log-badge cg-ok">' + esc(hitText) + '</span>';
    }
    const minBadge = cg.belowMinCacheTokens ? '<span class="req-log-badge cg-excl" title="모델 최소 캐시 토큰 기준 미만">소용량</span>' : '';
    return remoteBadge + laneBadge + statusBadge + minBadge;
  }

  function filterRequestLogs(list) {
    const arr = Array.isArray(list) ? list : [];
    if (reqLogFilter === 'proxy') return arr.filter((x) => x.source === 'proxy');
    if (reqLogFilter === 'direct') return arr.filter((x) => x.source === 'direct_chat' || x.source === 'direct_reroll');
    if (reqLogFilter === 'translate') return arr.filter((x) => x.source === 'translate');
    if (reqLogFilter === 'narrative') return arr.filter((x) => x.cacheGuard && x.cacheGuard.eligible);
    if (reqLogFilter === 'broken') return arr.filter((x) => x.cacheGuard && x.cacheGuard.eligible && x.cacheGuard.cacheBroken);
    return arr;
  }

  function renderLogRowHtml(item) {
    const u = item.usage || {};
    const tokText = u.total_tokens ? ('토큰 ' + u.total_tokens + ' (' + (u.prompt_tokens || 0) + '→' + (u.completion_tokens || 0) + (u.cached_tokens ? ' · 캐시 ' + u.cached_tokens : '') + ')') : '';
    const statusText = item.status ? ('HTTP ' + item.status) : (item.ok ? 'OK' : 'ERR');
    return '<button type="button" class="req-log-row" data-log-id="' + esc(item.id) + '">' +
      '<div class="req-log-row-top">' +
        '<span class="req-log-badge ' + (item.ok ? 'ok' : 'err') + '">' + (item.ok ? '✓ ' : '⚠ ') + esc(statusText) + '</span>' +
        '<span class="req-log-badge src">' + esc(formatLogSource(item.source)) + (item.stream ? ' · stream' : '') + '</span>' +
        renderCacheGuardBadgeHtml(item) +
        '<span style="min-width:0; overflow:hidden; text-overflow:ellipsis; white-space:nowrap;">' + esc(item.model || item.profileName || 'Unknown') + '</span>' +
        '<span style="margin-left:auto; font-size:11.5px; font-weight:500; color:var(--sub);">' + esc(formatLogTime(item.at)) + '</span>' +
      '</div>' +
      '<div class="req-log-row-meta">' +
        '<span>' + esc(formatLogDuration(item.durationMs)) + '</span>' +
        '<span>메시지 ' + Number(item.msgCount || 0) + '개</span>' +
        (tokText ? '<span>' + esc(tokText) + '</span>' : '') +
        (item.cacheGuard && item.cacheGuard.eligible && item.cacheGuard.causeLabel ? '<span>' + esc(item.cacheGuard.causeLabel) + '</span>' : '') +
        (item.profileName ? '<span>프로필: ' + esc(item.profileName) + '</span>' : '') +
      '</div>' +
      (item.responsePreview ? '<div class="req-log-row-prev">' + esc(item.responsePreview) + '</div>' : '') +
    '</button>';
  }

  function buildRequestLogRowsHtml(list) {
    const filtered = filterRequestLogs(list);
    if (!filtered.length) {
      return '<div style="font-size:12.5px; color:var(--sub); padding:8px 2px;">' +
        (reqLogsCache.length ? '선택한 필터에 해당하는 로그가 없습니다.' : '아직 기록된 요청이 없습니다.') +
        '</div>';
    }
    if (!reqLogGroupByLane) {
      return filtered.map(renderLogRowHtml).join('');
    }
    const groups = new Map();
    for (const item of filtered) {
      const cg = item.cacheGuard;
      const key = (cg && cg.eligible && cg.laneId) ? cg.laneId : '__excluded__';
      if (!groups.has(key)) {
        groups.set(key, {
          key,
          label: key === '__excluded__'
            ? '🚫 집계 제외 (하야쿠 / 플래시백 / 번역 / 오류)'
            : ('📂 ' + (cg.laneLabel || key) + ' (' + (cg.isRemotePrompt ? '원격 프롬 서사' : (cg.namespace === 'proxy' ? '프록시' : '원격 직접')) + ')'),
          items: [],
          broken: 0,
        });
      }
      const g = groups.get(key);
      g.items.push(item);
      if (cg && cg.eligible && cg.cacheBroken) g.broken++;
    }
    let out = '';
    for (const g of groups.values()) {
      out += '<div class="cg-lane-hdr"><span>' + esc(g.label) + '</span><span>' + g.items.length + '건' + (g.broken > 0 ? ' · 깨짐 ' + g.broken + '건' : '') + '</span></div>';
      out += g.items.map(renderLogRowHtml).join('');
    }
    return out;
  }

  function renderRequestLogsList() {
    const sumEl = document.getElementById('reqLogCgSummary');
    if (sumEl) {
      const sumHtml = buildCacheGuardSummaryHtml(reqLogSummaryCache);
      sumEl.innerHTML = sumHtml;
      sumEl.style.display = sumHtml ? 'flex' : 'none';
    }
    const el = document.getElementById('reqLogList');
    if (el) el.innerHTML = buildRequestLogRowsHtml(reqLogsCache);
    document.querySelectorAll('#reqLogFilters [data-log-filter]').forEach((btn) => {
      btn.classList.toggle('active', btn.getAttribute('data-log-filter') === reqLogFilter);
    });
    const grpBtn = document.getElementById('reqLogGroupToggle');
    if (grpBtn) grpBtn.classList.toggle('active', reqLogGroupByLane);
  }

  async function loadRequestLogs() {
    try {
      const res = await api('/api/logs');
      reqLogsCache = Array.isArray(res && res.logs) ? res.logs : [];
      reqLogSummaryCache = (res && res.summary) ? res.summary : null;
      renderRequestLogsList();
      if (reqLogModalOpen && !reqLogActiveDetail && !reqLogDetailLoading) renderReqLogModal();
    } catch (e) {
      if (reqLogModalOpen && !reqLogActiveDetail) {
        const modal = document.getElementById('reqLogModal');
        if (modal) {
          const body = modal.querySelector('.req-log-body');
          if (body) body.innerHTML = '<div class="req-log-errbox">로그를 불러오지 못했습니다: ' + esc(e && e.message ? e.message : '오류') + '</div>';
        }
      }
    }
  }

  function getReqLogCopyPayload() {
    const d = reqLogActiveDetail;
    if (!d) return '';
    if (reqLogDetailTab === 'cache') return JSON.stringify(d.cacheGuard || {}, null, 2);
    if (reqLogDetailTab === 'request') return d.requestJson || '';
    if (reqLogDetailTab === 'response') {
      if (d.responseText && d.responseJson) return d.responseText + '\n\n--- RAW JSON ---\n' + d.responseJson;
      return d.responseText || d.responseJson || d.error || '';
    }
    if (reqLogDetailTab === 'meta') {
      return JSON.stringify({
        id: d.id,
        at: d.at,
        source: d.source,
        profileName: d.profileName,
        providerType: d.providerType,
        model: d.model,
        endpoint: d.endpoint,
        stream: d.stream,
        status: d.status,
        ok: d.ok,
        durationMs: d.durationMs,
        usage: d.usage,
        headers: d.headers,
        error: d.error,
      }, null, 2);
    }
    return (d.messages || []).map((m, i) => '[' + (i + 1) + ' ' + String(m.role || 'user').toUpperCase() + ']\n' + (m.content || '')).join('\n\n---\n\n');
  }

  async function copyPlainText(txt, okMsg = '복사됨') {
    if (!txt) { toast('복사할 내용이 없습니다'); return; }
    try {
      if (navigator.clipboard && navigator.clipboard.writeText) {
        await navigator.clipboard.writeText(txt);
        toast(okMsg);
        return;
      }
    } catch (_) {}
    const ta = document.createElement('textarea');
    ta.value = txt;
    ta.style.position = 'fixed';
    ta.style.opacity = '0';
    document.body.appendChild(ta);
    ta.select();
    try { document.execCommand('copy'); toast(okMsg); } catch (_) { toast('복사 실패'); }
    document.body.removeChild(ta);
  }

  async function copyReqLogActiveText() {
    await copyPlainText(getReqLogCopyPayload(), '복사됨');
  }

  function renderReqLogMessagesHtml(msgs, query) {
    const arr = Array.isArray(msgs) ? msgs : [];
    if (!arr.length) return '<div style="font-size:13px; color:var(--sub);">저장된 메시지가 없습니다.</div>';
    const q = String(query || '').trim().toLowerCase();
    const out = [];
    for (let i = 0; i < arr.length; i++) {
      const m = arr[i] || {};
      const role = String(m.role || 'user');
      const content = String(m.content || '');
      if (q && !role.toLowerCase().includes(q) && !content.toLowerCase().includes(q)) continue;
      const roleCls = role === 'system' ? 'system' : (role === 'user' ? 'user' : (role === 'model' ? 'model' : 'assistant'));
      out.push(
        '<details class="req-log-msg role-' + roleCls + '" open>' +
          '<summary class="req-log-msg-head">' +
            '<span style="display:flex; align-items:center; gap:6px; min-width:0;">' +
              '<span class="req-log-msg-chev">▾</span>' +
              '<span class="req-log-msg-role">#' + (i + 1) + ' ' + esc(role) + '</span>' +
            '</span>' +
            '<span style="display:flex; align-items:center; gap:8px; flex-shrink:0;">' +
              '<span>' + content.length + '자</span>' +
              '<button type="button" class="req-log-mini-btn" data-copy-msg-idx="' + i + '">📋 복사</button>' +
            '</span>' +
          '</summary>' +
          '<pre class="req-log-msg-body">' + esc(content || '(빈 메시지)') + '</pre>' +
        '</details>'
      );
    }
    if (!out.length) return '<div style="font-size:13px; color:var(--sub);">검색어와 일치하는 메시지가 없습니다.</div>';
    return out.join('');
  }

  function renderHighlightDiffPair(prevText, currText) {
    const a = String(prevText || '');
    const b = String(currText || '');
    const minLen = Math.min(a.length, b.length);
    let prefixLen = 0;
    while (prefixLen < minLen && a.charCodeAt(prefixLen) === b.charCodeAt(prefixLen)) prefixLen++;
    let suffixLen = 0;
    while (
      suffixLen < (minLen - prefixLen) &&
      a.charCodeAt(a.length - 1 - suffixLen) === b.charCodeAt(b.length - 1 - suffixLen)
    ) {
      suffixLen++;
    }
    const aMid = a.slice(prefixLen, a.length - suffixLen);
    const bMid = b.slice(prefixLen, b.length - suffixLen);
    return {
      prevHtml: esc(a.slice(0, prefixLen)) + (aMid ? '<span class="cg-diff-hi-del">' + esc(aMid) + '</span>' : '') + esc(suffixLen > 0 ? a.slice(a.length - suffixLen) : ''),
      currHtml: esc(b.slice(0, prefixLen)) + (bMid ? '<span class="cg-diff-hi-add">' + esc(bMid) + '</span>' : '') + esc(suffixLen > 0 ? b.slice(b.length - suffixLen) : ''),
    };
  }

  function renderReqLogCacheTabHtml(d) {
    const cg = d && d.cacheGuard;
    if (!cg) {
      return '<div class="cg-banner">캐시 분석 정보가 아직 생성되지 않았습니다.</div>';
    }
    if (!cg.eligible) {
      return (
        '<div class="cg-banner">' +
          '<div style="font-weight:800; font-size:14px;">🚫 캐시 감시 집계 제외 요청</div>' +
          '<div style="font-size:12.5px; color:var(--sub);">분류: <b>' + esc(cg.excludedLabel || cg.excludedReason || '보조 요청') + '</b></div>' +
          '<div style="font-size:12px; color:var(--sub);">하야쿠·플래시백·번역·플러그인 호출 및 오류 응답은 실제 서사 턴과 프롬프트 구조가 다르므로 캐싱 비교 그룹에 섞이지 않도록 자동 제외됩니다.</div>' +
        '</div>'
      );
    }
    const cls = cg.verdict === 'broken' ? 'broken' : (cg.verdict === 'baseline' ? 'baseline' : 'ok');
    const titleIcon = cg.verdict === 'broken' ? '⚠️ ' : (cg.verdict === 'baseline' ? '📌 ' : '🛡️ ');
    const hitStr = (cg.serverHitPct !== null && cg.serverHitPct !== undefined) ? (cg.serverHitPct + '%') : '서버 미보고';
    const matchStr = (cg.prefixMatchPct !== null && cg.prefixMatchPct !== undefined) ? (cg.prefixMatchPct + '%') : '기준선';
    let html =
      '<div class="cg-banner ' + cls + '">' +
        '<div style="display:flex; align-items:center; justify-content:space-between; gap:8px; flex-wrap:wrap;">' +
          '<div style="font-weight:800; font-size:14.5px;">' + titleIcon + esc(cg.verdictLabel || '분석 완료') + '</div>' +
          (cg.prevLogId ? '<button type="button" class="pill" data-log-id="' + esc(cg.prevLogId) + '">← 비교 기준 이전 턴 보기</button>' : '') +
        '</div>' +
        '<div style="font-size:12.5px;">' + esc(cg.causeLabel || '') + '</div>' +
        (cg.belowMinCacheTokens ? '<div style="font-size:11.5px; color:var(--sub);">참고: 현재 입력 토큰(' + Number(cg.promptTokens || 0) + ')이 모델 최소 캐시 기준(' + Number(cg.minCacheTokens || 1024) + ')보다 작습니다.</div>' : '') +
      '</div>' +
      '<div class="req-log-meta-grid">' +
        '<div class="req-log-meta-item"><b>그룹 / 턴 / 분류</b><span>' + esc((cg.laneLabel || '-') + ' · T' + (cg.turnIndex || 1) + ' (' + (cg.isRemotePrompt ? ('원격 프롬 서사 · ' + (cg.presetName || '메인 서사')) : (cg.namespace === 'proxy' ? '프록시' : '원격 직접')) + ')') + '</span></div>' +
        '<div class="req-log-meta-item"><b>프리픽스 일치율</b><span>' + esc(matchStr) + '</span></div>' +
        '<div class="req-log-meta-item"><b>서버 KV 적중률</b><span>' + esc(hitStr) + '</span></div>' +
        '<div class="req-log-meta-item"><b>캐시 읽기 / 쓰기 / 입력</b><span>' + esc(Number(cg.cachedTokens || 0) + ' / ' + Number(cg.cacheCreationTokens || 0) + ' / ' + Number(cg.promptTokens || 0)) + '</span></div>' +
        '<div class="req-log-meta-item"><b>예상 턴 비용 / 절감</b><span>' + esc(cg.cost ? (formatUsd(cg.cost.totalUsd) + ' / 절감 ' + formatUsd(cg.cost.cacheSavingsUsd)) : '모델 요율 미등록') + '</span></div>' +
        '<div class="req-log-meta-item"><b>로어북 / 브레이크포인트</b><span>' + esc((cg.culpritLorebook ? cg.culpritLorebook.name + ' (' + cg.culpritLorebook.action + ')' : '-') + (cg.afterBreakpoint ? ' · BP 이후' : '')) + '</span></div>' +
      '</div>';

    const segs = Array.isArray(cg.segmentMap) ? cg.segmentMap : [];
    if (segs.length) {
      html += '<div><div class="f-label" style="margin-top:0;">세그먼트별 캐시 맵 (' + segs.length + '개 블록)</div><div class="cg-segmap-bar">';
      for (const s of segs) {
        const w = Math.max(1, Number(s.pct || 0));
        const stCls = s.status === 'changed' ? 'changed' : (s.status === 'after' ? 'after' : 'cached');
        html += '<div class="cg-seg ' + stCls + '" style="width:' + w + '%;" title="' + esc('#' + (s.idx + 1) + ' ' + s.role + ' (' + s.tokens + ' tok · ' + s.pct + '%)') + '"></div>';
      }
      html += '</div><div class="cg-seg-list" style="margin-top:8px;">';
      for (const s of segs.slice(0, 12)) {
        const dotColor = s.status === 'changed' ? 'var(--danger)' : (s.status === 'after' ? 'var(--sub)' : '#34d399');
        html += '<div class="cg-seg-item">' +
          '<span style="width:9px; height:9px; border-radius:50%; flex-shrink:0; background:' + dotColor + ';"></span>' +
          '<b style="min-width:68px;">#' + (s.idx + 1) + ' ' + esc(s.role) + (s.hasCacheControl ? ' 📌' : '') + '</b>' +
          '<span style="color:var(--sub); min-width:85px;">~' + Number(s.tokens || 0) + ' tok (' + s.pct + '%)</span>' +
          '<span style="color:var(--sub); overflow:hidden; text-overflow:ellipsis; white-space:nowrap;">' + esc(s.preview || '') + '</span>' +
        '</div>';
      }
      if (segs.length > 12) {
        html += '<div style="font-size:11.5px; color:var(--sub); padding-left:4px;">외 ' + (segs.length - 12) + '개 세그먼트...</div>';
      }
      html += '</div></div>';
    }

    if (cg.firstDiff) {
      const pair = renderHighlightDiffPair(cg.firstDiff.prevSnippet, cg.firstDiff.currSnippet);
      html += '<div><div class="f-label" style="margin-top:0;">최초 불일치 위치 (세그먼트 #' + (Number(cg.firstDiff.segIdx || 0) + 1) + ' · ' + esc(cg.firstDiff.role || '') + ' · offset ' + Number(cg.firstDiff.offset || 0) + ')</div>' +
        '<div class="cg-diff-box">' +
          '<div class="cg-diff-col"><div class="cg-diff-head">이전 턴 (비교 기준)</div><pre class="cg-diff-pre">' + pair.prevHtml + '</pre></div>' +
          '<div class="cg-diff-col"><div class="cg-diff-head">현재 턴 (변경 발생)</div><pre class="cg-diff-pre">' + pair.currHtml + '</pre></div>' +
        '</div>' +
      '</div>';
    }
    return html;
  }

  function renderReqLogModal() {
    const modal = document.getElementById('reqLogModal');
    if (!modal) return;
    if (!reqLogModalOpen) {
      modal.style.display = 'none';
      modal.innerHTML = '';
      return;
    }

    if (reqLogDetailLoading) {
      modal.innerHTML =
        '<div class="req-log-dialog">' +
          '<div class="req-log-head">' +
            '<div class="req-log-title">📜 리퀘스트 로그 불러오는 중...</div>' +
            '<button type="button" class="pill" data-log-close="1">✕ 닫기</button>' +
          '</div>' +
          '<div class="req-log-body"><div style="color:var(--sub); font-size:13px;">로그 상세 정보를 가져오는 중입니다...</div></div>' +
        '</div>';
      modal.style.display = 'flex';
      return;
    }

    if (!reqLogActiveDetail) {
      const sumHtml = buildCacheGuardSummaryHtml(reqLogSummaryCache);
      modal.innerHTML =
        '<div class="req-log-dialog">' +
          '<div class="req-log-head">' +
            '<div class="req-log-title">📜 리퀘스트 로그 <span class="badge">' + reqLogsCache.length + '건</span></div>' +
            '<div style="display:flex; gap:6px; align-items:center;">' +
              '<button type="button" class="pill" data-log-refresh="1">🔄 새로고침</button>' +
              '<button type="button" class="pill" data-log-clear="1" style="color:var(--danger);">🗑️ 비우기</button>' +
              '<button type="button" class="pill" data-log-close="1">✕ 닫기</button>' +
            '</div>' +
          '</div>' +
          '<div class="req-log-tabs">' +
            '<button type="button" class="pill' + (reqLogFilter === 'all' ? ' active' : '') + '" data-modal-filter="all">전체</button>' +
            '<button type="button" class="pill' + (reqLogFilter === 'proxy' ? ' active' : '') + '" data-modal-filter="proxy">프록시</button>' +
            '<button type="button" class="pill' + (reqLogFilter === 'direct' ? ' active' : '') + '" data-modal-filter="direct">원격 채팅/리롤</button>' +
            '<button type="button" class="pill' + (reqLogFilter === 'translate' ? ' active' : '') + '" data-modal-filter="translate">번역</button>' +
            '<button type="button" class="pill' + (reqLogFilter === 'narrative' ? ' active' : '') + '" data-modal-filter="narrative">🛡️ 서사 감시</button>' +
            '<button type="button" class="pill' + (reqLogFilter === 'broken' ? ' active' : '') + '" data-modal-filter="broken">⚠️ 캐시 깨짐</button>' +
            '<button type="button" class="pill' + (reqLogGroupByLane ? ' active' : '') + '" data-modal-group-toggle="1">📂 그룹별 보기</button>' +
          '</div>' +
          '<div class="req-log-body">' +
            (sumHtml ? '<div class="cg-summary-bar" style="margin-bottom:4px;">' + sumHtml + '</div>' : '') +
            '<div class="req-log-list" style="max-height:none;">' + buildRequestLogRowsHtml(reqLogsCache) + '</div>' +
          '</div>' +
        '</div>';
      modal.style.display = 'flex';
      return;
    }

    const d = reqLogActiveDetail;
    const msgs = Array.isArray(d.messages) ? d.messages : [];
    const u = d.usage || {};
    const cg = d.cacheGuard || null;
    const statusText = d.status ? ('HTTP ' + d.status) : (d.ok ? 'OK' : 'ERR');
    let tabBody = '';
    if (reqLogDetailTab === 'cache') {
      tabBody = renderReqLogCacheTabHtml(d);
    } else if (reqLogDetailTab === 'messages') {
      tabBody =
        '<div class="req-log-toolbar">' +
          '<input class="f-inp" id="reqLogMsgSearch" placeholder="메시지 역할/내용 검색..." value="' + esc(reqLogMsgQuery) + '" />' +
          '<button type="button" class="pill" data-log-expand-all="1">모두 펼치기</button>' +
          '<button type="button" class="pill" data-log-collapse-all="1">모두 접기</button>' +
        '</div>' +
        '<div id="reqLogMsgList" class="req-log-msg-list">' + renderReqLogMessagesHtml(msgs, reqLogMsgQuery) + '</div>';
    } else if (reqLogDetailTab === 'request') {
      tabBody = '<pre class="req-log-pre">' + esc(d.requestJson || '(요청 본문 없음)') + '</pre>';
    } else if (reqLogDetailTab === 'response') {
      tabBody =
        (d.error ? '<div class="req-log-errbox">' + esc(d.error) + '</div>' : '') +
        '<div><div class="f-label" style="margin-top:0;">응답 텍스트</div><pre class="req-log-pre">' + esc(d.responseText || '(응답 본문 없음)') + '</pre></div>' +
        (d.responseJson ? '<details><summary style="cursor:pointer; font-size:12.5px; font-weight:700; color:var(--sub);">원본 응답 JSON 보기</summary><pre class="req-log-pre" style="margin-top:6px;">' + esc(d.responseJson) + '</pre></details>' : '');
    } else {
      tabBody =
        '<div class="req-log-meta-grid">' +
          '<div class="req-log-meta-item"><b>시각</b><span>' + esc(d.at || '-') + '</span></div>' +
          '<div class="req-log-meta-item"><b>출처 / 방식</b><span>' + esc(formatLogSource(d.source) + (d.stream ? ' (stream)' : ' (non-stream)')) + '</span></div>' +
          '<div class="req-log-meta-item"><b>프로필 / 포맷</b><span>' + esc((d.profileName || '-') + ' / ' + (d.providerType || '-')) + '</span></div>' +
          '<div class="req-log-meta-item"><b>모델</b><span>' + esc(d.model || '-') + '</span></div>' +
          '<div class="req-log-meta-item"><b>소요 시간</b><span>' + esc(formatLogDuration(d.durationMs)) + '</span></div>' +
          '<div class="req-log-meta-item"><b>토큰 사용량</b><span>' + esc('총 ' + (u.total_tokens || 0) + ' (입력 ' + (u.prompt_tokens || 0) + ' / 출력 ' + (u.completion_tokens || 0) + (u.cached_tokens ? ' / 캐시 ' + u.cached_tokens : '') + ')') + '</span></div>' +
          '<div class="req-log-meta-item" style="grid-column:1 / -1;"><b>엔드포인트</b><span>' + esc(d.endpoint || '-') + '</span></div>' +
        '</div>' +
        '<div><div class="f-label">요청 헤더 (인증 정보 마스킹됨)</div><pre class="req-log-pre">' + esc(JSON.stringify(d.headers || {}, null, 2)) + '</pre></div>';
    }

    modal.innerHTML =
      '<div class="req-log-dialog">' +
        '<div class="req-log-head">' +
          '<div class="req-log-title">' +
            '<button type="button" class="pill" data-log-back="1">← 목록</button>' +
            '<span class="req-log-badge ' + (d.ok ? 'ok' : 'err') + '">' + esc(statusText) + '</span>' +
            '<span class="req-log-badge src">' + esc(formatLogSource(d.source)) + '</span>' +
            renderCacheGuardBadgeHtml(d) +
            '<span style="min-width:0; overflow:hidden; text-overflow:ellipsis; white-space:nowrap;">' + esc(d.model || d.profileName || 'Request') + '</span>' +
            '<span style="font-size:11.5px; font-weight:500; color:var(--sub);">' + esc(formatLogDuration(d.durationMs)) + '</span>' +
          '</div>' +
          '<div style="display:flex; gap:6px; align-items:center;">' +
            '<button type="button" class="pill" data-log-copy="1">📋 복사</button>' +
            '<button type="button" class="pill" data-log-close="1">✕ 닫기</button>' +
          '</div>' +
        '</div>' +
        '<div class="req-log-tabs">' +
          '<button type="button" class="pill' + (reqLogDetailTab === 'messages' ? ' active' : '') + '" data-log-tab="messages">메시지 (' + msgs.length + ')</button>' +
          '<button type="button" class="pill' + (reqLogDetailTab === 'cache' ? ' active' : '') + '" data-log-tab="cache">🛡️ 캐시 분석' + (cg && cg.eligible && cg.cacheBroken ? ' ⚠️' : '') + '</button>' +
          '<button type="button" class="pill' + (reqLogDetailTab === 'request' ? ' active' : '') + '" data-log-tab="request">요청 JSON</button>' +
          '<button type="button" class="pill' + (reqLogDetailTab === 'response' ? ' active' : '') + '" data-log-tab="response">응답</button>' +
          '<button type="button" class="pill' + (reqLogDetailTab === 'meta' ? ' active' : '') + '" data-log-tab="meta">헤더 · 정보</button>' +
        '</div>' +
        '<div class="req-log-body">' + tabBody + '</div>' +
      '</div>';
    modal.style.display = 'flex';
    const sInp = document.getElementById('reqLogMsgSearch');
    if (sInp) {
      sInp.oninput = () => {
        reqLogMsgQuery = sInp.value;
        const listEl = document.getElementById('reqLogMsgList');
        if (listEl) listEl.innerHTML = renderReqLogMessagesHtml(msgs, reqLogMsgQuery);
      };
    }
  }

  function closeReqLogModal() {
    reqLogModalOpen = false;
    reqLogActiveDetail = null;
    reqLogDetailLoading = false;
    renderReqLogModal();
  }

  async function openRequestLogModal() {
    reqLogModalOpen = true;
    reqLogActiveDetail = null;
    reqLogDetailLoading = false;
    renderReqLogModal();
    await loadRequestLogs();
  }

  async function openRequestLogDetail(id) {
    if (!id) return;
    reqLogModalOpen = true;
    reqLogDetailLoading = true;
    reqLogActiveDetail = null;
    reqLogDetailTab = 'messages';
    reqLogMsgQuery = '';
    renderReqLogModal();
    try {
      const res = await api('/api/logs/' + encodeURIComponent(id));
      reqLogDetailLoading = false;
      reqLogActiveDetail = res && res.log ? res.log : null;
      renderReqLogModal();
    } catch (e) {
      reqLogDetailLoading = false;
      toast('로그 상세 조회 실패: ' + (e && e.message ? e.message : '오류'));
      renderReqLogModal();
    }
  }

  async function clearRequestLogs() {
    await api('/api/logs', { method: 'DELETE' });
    reqLogsCache = [];
    reqLogSummaryCache = null;
    reqLogActiveDetail = null;
    renderRequestLogsList();
    if (reqLogModalOpen) renderReqLogModal();
    toast('리퀘스트 로그를 비웠습니다');
  }

  document.getElementById('reqLogQuickBtn').onclick = openRequestLogModal;
  document.getElementById('reqLogRefreshBtn').onclick = loadRequestLogs;
  document.getElementById('reqLogClearBtn').onclick = clearRequestLogs;
  document.getElementById('reqLogFilters').addEventListener('click', (e) => {
    if (e.target.closest('#reqLogGroupToggle')) {
      reqLogGroupByLane = !reqLogGroupByLane;
      renderRequestLogsList();
      if (reqLogModalOpen && !reqLogActiveDetail) renderReqLogModal();
      return;
    }
    const btn = e.target.closest('[data-log-filter]');
    if (!btn) return;
    reqLogFilter = btn.getAttribute('data-log-filter') || 'all';
    renderRequestLogsList();
  });
  document.getElementById('reqLogList').addEventListener('click', (e) => {
    const row = e.target.closest('[data-log-id]');
    if (row) openRequestLogDetail(row.getAttribute('data-log-id'));
  });
  document.getElementById('reqLogModal').addEventListener('click', (e) => {
    const modal = document.getElementById('reqLogModal');
    const copyMsgBtn = e.target.closest('[data-copy-msg-idx]');
    if (copyMsgBtn) {
      e.preventDefault();
      e.stopPropagation();
      const idx = Number(copyMsgBtn.getAttribute('data-copy-msg-idx'));
      const msgs = (reqLogActiveDetail && reqLogActiveDetail.messages) || [];
      if (Number.isInteger(idx) && msgs[idx]) {
        copyPlainText(String(msgs[idx].content || ''), '#' + (idx + 1) + ' 메시지 복사됨');
      }
      return;
    }
    if (e.target.closest('[data-log-expand-all]')) {
      modal.querySelectorAll('details.req-log-msg').forEach((el) => { el.open = true; });
      return;
    }
    if (e.target.closest('[data-log-collapse-all]')) {
      modal.querySelectorAll('details.req-log-msg').forEach((el) => { el.open = false; });
      return;
    }
    if (e.target === modal || e.target.closest('[data-log-close]')) {
      closeReqLogModal();
      return;
    }
    if (e.target.closest('[data-log-back]')) {
      reqLogActiveDetail = null;
      renderReqLogModal();
      loadRequestLogs();
      return;
    }
    if (e.target.closest('[data-log-refresh]')) {
      loadRequestLogs();
      return;
    }
    if (e.target.closest('[data-log-clear]')) {
      clearRequestLogs();
      return;
    }
    if (e.target.closest('[data-log-copy]')) {
      copyReqLogActiveText();
      return;
    }
    const tabBtn = e.target.closest('[data-log-tab]');
    if (tabBtn) {
      reqLogDetailTab = tabBtn.getAttribute('data-log-tab') || 'messages';
      renderReqLogModal();
      return;
    }
    if (e.target.closest('[data-modal-group-toggle]')) {
      reqLogGroupByLane = !reqLogGroupByLane;
      renderRequestLogsList();
      renderReqLogModal();
      return;
    }
    const mfBtn = e.target.closest('[data-modal-filter]');
    if (mfBtn) {
      reqLogFilter = mfBtn.getAttribute('data-modal-filter') || 'all';
      renderRequestLogsList();
      renderReqLogModal();
      return;
    }
    const row = e.target.closest('[data-log-id]');
    if (row) openRequestLogDetail(row.getAttribute('data-log-id'));
  });

