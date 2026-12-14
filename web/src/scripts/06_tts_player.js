// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
  // ---------- Multi-Speaker Web Audio TTS Player ----------
  const ttsAnalyzeCache = new Map();
  const ttsAudioBufferCache = new Map();
  const ttsPlayerState = {
    runId: 0,
    activeKey: '',
    loading: false,
    playing: false,
    paused: false,
    segments: [],
    segIdx: 0,
    charName: '',
    rateMult: 1.0,
    abortCtrl: null,
    audioCtx: null,
    convolver: null,
    activeSource: null,
    activeHtmlAudio: null,
    segResolve: null,
  };

  function ensureTtsAudioCtx() {
    const Ctx = window.AudioContext || window.webkitAudioContext;
    if (!Ctx) return null;
    if (!ttsPlayerState.audioCtx || ttsPlayerState.audioCtx.state === 'closed') {
      ttsPlayerState.audioCtx = new Ctx();
      ttsPlayerState.convolver = null;
    }
    if (ttsPlayerState.audioCtx.state === 'suspended') {
      ttsPlayerState.audioCtx.resume().catch(() => {});
    }
    return ttsPlayerState.audioCtx;
  }

  function getTtsThoughtConvolver(ctx) {
    if (!ctx) return null;
    const rate = ctx.sampleRate || 44100;
    if (!ttsPlayerState.convolverIr || ttsPlayerState.convolverIr.sampleRate !== rate) {
      const len = Math.floor(rate * 0.85);
      const ir = ctx.createBuffer(2, len, rate);
      for (let ch = 0; ch < 2; ch += 1) {
        const data = ir.getChannelData(ch);
        for (let i = 0; i < len; i += 1) {
          const decay = Math.pow(1 - i / len, 2.8);
          data[i] = (Math.random() * 2 - 1) * decay * 0.42;
        }
      }
      ttsPlayerState.convolverIr = ir;
    }
    const conv = ctx.createConvolver();
    conv.buffer = ttsPlayerState.convolverIr;
    return conv;
  }

  function updateTtsButtonsDom() {
    document.querySelectorAll('.turn-tts-btn[data-tts-msg]').forEach((btn) => {
      const k = btn.getAttribute('data-tts-key') || '';
      const isThis = Boolean(ttsPlayerState.activeKey && k === ttsPlayerState.activeKey);
      btn.classList.toggle('is-loading', isThis && ttsPlayerState.loading);
      btn.classList.toggle('is-playing', isThis && !ttsPlayerState.loading && ttsPlayerState.playing);
    });
  }

  function renderTtsPlayerBar() {
    const bar = document.getElementById('ttsPlayerBar');
    if (!bar) return;
    if (!ttsPlayerState.activeKey && !ttsPlayerState.loading && !ttsPlayerState.playing) {
      bar.classList.remove('show');
      return;
    }
    bar.classList.add('show');
    const seg = ttsPlayerState.segments[ttsPlayerState.segIdx] || null;
    const kindEl = document.getElementById('ttsBarKind');
    const spkEl = document.getElementById('ttsBarSpeaker');
    const toneEl = document.getElementById('ttsBarTone');
    const prevEl = document.getElementById('ttsBarPreview');
    const pauseEl = document.getElementById('ttsPauseBtn');
    const rateEl = document.getElementById('ttsRateBtn');
    if (kindEl) {
      const kind = seg ? seg.kind : 'narration';
      kindEl.className = 'tts-kind-badge' + (kind === 'thought' ? ' thought' : (kind === 'narration' ? ' narration' : ''));
      kindEl.textContent = ttsPlayerState.loading && !seg
        ? '⏳ 분석 중'
        : (kind === 'thought' ? '💭 속마음' : (kind === 'dialogue' ? '💬 대화' : '📖 나레이션'));
    }
    if (spkEl) {
      if (seg) {
        const gMark = seg.gender === 'female' ? ' ♀' : (seg.gender === 'male' ? ' ♂' : '');
        const idxTxt = ' (' + (ttsPlayerState.segIdx + 1) + '/' + ttsPlayerState.segments.length + ')';
        spkEl.textContent = (seg.speaker || 'Narrator') + gMark + idxTxt;
      } else {
        spkEl.textContent = '대본 분석 중...';
      }
    }
    if (toneEl) {
      const tags = seg && Array.isArray(seg.toneTags) && seg.toneTags.length ? ('[' + seg.toneTags.join(', ') + ']') : '';
      toneEl.textContent = tags;
    }
    if (prevEl) {
      prevEl.textContent = seg ? seg.text : '문장별 화자 · 성별 · 톤을 분리하고 있습니다...';
    }
    if (pauseEl) pauseEl.textContent = ttsPlayerState.paused ? '▶' : '⏸';
    if (rateEl) rateEl.textContent = ttsPlayerState.rateMult.toFixed(2).replace(/\.00$/, '.0').replace(/0$/, '') + 'x';
  }

  function stopCurrentTtsNode() {
    if (ttsPlayerState.activeSource) {
      try { ttsPlayerState.activeSource.onended = null; ttsPlayerState.activeSource.stop(); } catch (_) {}
      try { ttsPlayerState.activeSource.disconnect(); } catch (_) {}
      ttsPlayerState.activeSource = null;
    }
    if (ttsPlayerState.activeHtmlAudio) {
      try { ttsPlayerState.activeHtmlAudio.pause(); ttsPlayerState.activeHtmlAudio.src = ''; } catch (_) {}
      ttsPlayerState.activeHtmlAudio = null;
    }
    if (ttsPlayerState.segResolve) {
      const fn = ttsPlayerState.segResolve;
      ttsPlayerState.segResolve = null;
      fn('stopped');
    }
  }

  function stopTtsPlayback() {
    ttsPlayerState.runId += 1;
    if (ttsPlayerState.abortCtrl) {
      try { ttsPlayerState.abortCtrl.abort(); } catch (_) {}
      ttsPlayerState.abortCtrl = null;
    }
    stopCurrentTtsNode();
    ttsPlayerState.activeKey = '';
    ttsPlayerState.loading = false;
    ttsPlayerState.playing = false;
    ttsPlayerState.paused = false;
    ttsPlayerState.segments = [];
    ttsPlayerState.segIdx = 0;
    updateTtsButtonsDom();
    renderTtsPlayerBar();
  }

  async function fetchTtsSegmentAudio(seg, charName, signal, botKey) {
    const ttsCfg = (routerCfg && routerCfg.tts) || {};
    const sig = hashStr(JSON.stringify({
      p: ttsCfg.provider, u: ttsCfg.apiUrl, m: ttsCfg.model, f: ttsCfg.format, ts: ttsCfg.fishTagStyle,
      bk: botKey || '', k: seg.kind, s: seg.speaker, g: seg.gender, v: seg.voiceId, t: seg.toneTags, ins: seg.instruction || '', txt: seg.text,
    }));
    if (ttsAudioBufferCache.has(sig)) return ttsAudioBufferCache.get(sig);
    const res = await fetch('/api/tts/synthesize', {
      method: 'POST',
      signal,
      headers: { 'Content-Type': 'application/json', 'X-RisuMote-Token': token },
      body: JSON.stringify({ segment: seg, charName, botKey: botKey || '' }),
    });
    if (!res.ok) {
      const errData = await res.json().catch(() => ({}));
      throw new Error(errData.error || ('TTS HTTP ' + res.status));
    }
    const buf = await res.arrayBuffer();
    if (ttsAudioBufferCache.size > 60) ttsAudioBufferCache.clear();
    ttsAudioBufferCache.set(sig, buf);
    return buf;
  }

  async function playTtsArrayBuffer(arrayBuf, seg) {
    const ctx = ensureTtsAudioCtx();
    const fx = (routerCfg && routerCfg.tts && routerCfg.tts.effects) || {};
    const kind = (seg && seg.kind) || 'dialogue';
    const masterRate = Number(fx.masterRate || 1.0) * Number(ttsPlayerState.rateMult || 1.0);
    const rate = kind === 'thought'
      ? Number(fx.thoughtRate || 0.95) * masterRate
      : (kind === 'narration' ? Number(fx.narrationRate || 0.96) * masterRate : masterRate);

    if (ctx && typeof ctx.decodeAudioData === 'function') {
      try {
        if (ctx.state === 'suspended' && !ttsPlayerState.paused) {
          await ctx.resume().catch(() => {});
        }
        const decoded = await ctx.decodeAudioData(arrayBuf.slice(0));
        return await new Promise((resolve) => {
          const src = ctx.createBufferSource();
          src.buffer = decoded;
          src.playbackRate.value = Math.max(0.5, Math.min(2.0, rate));
          const outGain = ctx.createGain();

          if (kind === 'thought' && fx.thoughtFxEnabled !== false) {
            const hp = ctx.createBiquadFilter();
            hp.type = 'highpass';
            hp.frequency.value = 180;
            const lp = ctx.createBiquadFilter();
            lp.type = 'lowpass';
            lp.frequency.value = Number(fx.thoughtFilterHz || 2800);
            const mix = Math.max(0, Math.min(1, Number(fx.thoughtReverbMix !== undefined ? fx.thoughtReverbMix : 0.32)));
            const dry = ctx.createGain();
            dry.gain.value = 1 - mix * 0.55;
            const wet = ctx.createGain();
            wet.gain.value = mix;
            const conv = getTtsThoughtConvolver(ctx);
            outGain.gain.value = Number(fx.thoughtGain || 0.85);
            src.connect(hp);
            hp.connect(lp);
            lp.connect(dry);
            dry.connect(outGain);
            if (conv) {
              lp.connect(conv);
              conv.connect(wet);
              wet.connect(outGain);
            }
          } else if (kind === 'narration') {
            outGain.gain.value = Number(fx.narrationGain || 0.92);
            src.connect(outGain);
          } else {
            outGain.gain.value = Number(fx.dialogueGain || 1.0);
            src.connect(outGain);
          }
          outGain.connect(ctx.destination);

          ttsPlayerState.activeSource = src;
          ttsPlayerState.segResolve = resolve;
          src.onended = () => {
            try { src.disconnect(); } catch (_) {}
            try { outGain.disconnect(); } catch (_) {}
            if (ttsPlayerState.activeSource === src) ttsPlayerState.activeSource = null;
            if (ttsPlayerState.segResolve === resolve) ttsPlayerState.segResolve = null;
            resolve('ended');
          };
          src.start(0);
        });
      } catch (_) {}
    }

    // Fallback: HTMLAudioElement
    return await new Promise((resolve) => {
      const blob = new Blob([arrayBuf], { type: 'audio/mpeg' });
      const url = URL.createObjectURL(blob);
      const audio = new Audio(url);
      audio.playbackRate = Math.max(0.5, Math.min(2.0, rate));
      audio.volume = kind === 'thought' ? 0.82 : (kind === 'narration' ? 0.92 : 1.0);
      ttsPlayerState.activeHtmlAudio = audio;
      ttsPlayerState.segResolve = (reason) => {
        URL.revokeObjectURL(url);
        resolve(reason);
      };
      audio.onended = () => {
        if (ttsPlayerState.activeHtmlAudio === audio) ttsPlayerState.activeHtmlAudio = null;
        const fn = ttsPlayerState.segResolve;
        ttsPlayerState.segResolve = null;
        if (fn) fn('ended');
      };
      audio.onerror = () => {
        if (ttsPlayerState.activeHtmlAudio === audio) ttsPlayerState.activeHtmlAudio = null;
        const fn = ttsPlayerState.segResolve;
        ttsPlayerState.segResolve = null;
        if (fn) fn('error');
      };
      audio.play().catch(() => {
        const fn = ttsPlayerState.segResolve;
        ttsPlayerState.segResolve = null;
        if (fn) fn('error');
      });
    });
  }

  async function runTtsPlaybackLoop(runId) {
    while (ttsPlayerState.runId === runId && ttsPlayerState.segIdx < ttsPlayerState.segments.length) {
      const idx = ttsPlayerState.segIdx;
      const seg = ttsPlayerState.segments[idx];
      ttsPlayerState.loading = true;
      renderTtsPlayerBar();
      updateTtsButtonsDom();

      // Prefetch next 2 segments while fetching/playing current
      const signal = ttsPlayerState.abortCtrl ? ttsPlayerState.abortCtrl.signal : undefined;
      const curProm = fetchTtsSegmentAudio(seg, ttsPlayerState.charName, signal, ttsPlayerState.botKey);
      for (let look = 1; look <= 2; look += 1) {
        if (idx + look < ttsPlayerState.segments.length) {
          fetchTtsSegmentAudio(ttsPlayerState.segments[idx + look], ttsPlayerState.charName, signal, ttsPlayerState.botKey).catch(() => {});
        }
      }

      const audioBuf = await curProm;
      if (ttsPlayerState.runId !== runId) return;

      ttsPlayerState.loading = false;
      ttsPlayerState.playing = true;
      renderTtsPlayerBar();
      updateTtsButtonsDom();

      const reason = await playTtsArrayBuffer(audioBuf, seg);
      if (ttsPlayerState.runId !== runId) return;
      if (reason === 'jump') continue;
      if (reason === 'stopped') return;
      ttsPlayerState.segIdx += 1;
    }
    if (ttsPlayerState.runId === runId) {
      stopTtsPlayback();
    }
  }

  window.toggleTurnTts = async (key, msgIndex, forceRestart) => {
    ensureTtsAudioCtx();
    if (!forceRestart && ttsPlayerState.activeKey === key && (ttsPlayerState.loading || ttsPlayerState.playing)) {
      stopTtsPlayback();
      return;
    }
    const snap = (lastState && lastState.snapshot) || {};
    const msgs = snap.messages || [];
    const found = msgs.find((x) => x.index === msgIndex);
    if (!found) return;

    stopTtsPlayback();
    const runId = ++ttsPlayerState.runId;
    const abortCtrl = new AbortController();
    ttsPlayerState.abortCtrl = abortCtrl;
    ttsPlayerState.activeKey = key;
    ttsPlayerState.msgIndex = msgIndex;
    ttsPlayerState.loading = true;
    ttsPlayerState.playing = false;
    ttsPlayerState.paused = false;
    ttsPlayerState.charName = snap.charName || 'Character';
    const curBotInfo = (typeof getCurrentSnapBotInfo === 'function') ? getCurrentSnapBotInfo() : { botKey: '', botName: snap.charName || '' };
    ttsPlayerState.botKey = curBotInfo.botKey || '';
    ttsPlayerState.segments = [];
    ttsPlayerState.segIdx = 0;
    updateTtsButtonsDom();
    renderTtsPlayerBar();

    try {
      const ttsCfg = (routerCfg && routerCfg.tts) || {};
      const cacheKey = key + ':' + hashStr((found.text || '') + '|' + (found.html || '') + '|' + (ttsCfg.parseMode || 'hybrid') + '|' + (curBotInfo.botKey || '') + '|' + (ttsCfg.provider || '') + '|' + (ttsCfg.model || '') + '|' + (ttsCfg.fishTagStyle || '') + '|' + String(ttsCfg.characterVoicesEnabled !== false));
      let segments = forceRestart ? null : ttsAnalyzeCache.get(cacheKey);
      if (!segments) {
        const res = await fetch('/api/tts/analyze', {
          method: 'POST',
          signal: abortCtrl.signal,
          headers: { 'Content-Type': 'application/json', 'X-RisuMote-Token': token },
          body: JSON.stringify({
            text: found.text || '',
            html: found.html || '',
            role: found.role || 'char',
            msgIndex,
            charName: snap.charName || 'Character',
            personaName: snap.personaName || '나',
            botKey: curBotInfo.botKey || '',
            botName: curBotInfo.botName || snap.charName || '',
          }),
        });
        const data = await res.json().catch(() => ({}));
        if (!res.ok) throw new Error(data.error || ('대본 분석 실패 (' + res.status + ')'));
        segments = Array.isArray(data.segments) ? data.segments : [];
        if (data.botProfilesUpdated && data.botKey && Array.isArray(data.botCharacters) && routerCfg && routerCfg.tts) {
          if (!routerCfg.tts.botCharacters || typeof routerCfg.tts.botCharacters !== 'object') routerCfg.tts.botCharacters = {};
          routerCfg.tts.botCharacters[data.botKey] = {
            botKey: data.botKey,
            botName: curBotInfo.botName || data.botKey,
            updatedAt: Date.now(),
            characters: data.botCharacters,
          };
          if (typeof renderGlobalTtsCastBox === 'function') renderGlobalTtsCastBox();
        }
        if (ttsAnalyzeCache.size > 40) ttsAnalyzeCache.clear();
        ttsAnalyzeCache.set(cacheKey, segments);
      }
      if (ttsPlayerState.runId !== runId) return;
      if (!segments.length) {
        stopTtsPlayback();
        toast('읽을 수 있는 텍스트가 없습니다.');
        return;
      }
      ttsPlayerState.segments = segments;
      await runTtsPlaybackLoop(runId);
    } catch (err) {
      if (err && err.name === 'AbortError') return;
      if (ttsPlayerState.runId === runId) {
        stopTtsPlayback();
        toast('TTS 오류: ' + (err && err.message ? err.message : String(err)));
      }
    }
  };

  (function bindTtsBarControls() {
    const prevBtn = document.getElementById('ttsPrevSegBtn');
    const nextBtn = document.getElementById('ttsNextSegBtn');
    const pauseBtn = document.getElementById('ttsPauseBtn');
    const stopBtn = document.getElementById('ttsStopBtn');
    const rateBtn = document.getElementById('ttsRateBtn');
    const editScriptBtn = document.getElementById('ttsEditScriptBtn');
    const cfgBtn = document.getElementById('ttsCfgJumpBtn');
    if (prevBtn) prevBtn.onclick = () => {
      if (!ttsPlayerState.segments.length) return;
      ttsPlayerState.segIdx = Math.max(0, ttsPlayerState.segIdx - 1);
      if (ttsPlayerState.segResolve) { const fn = ttsPlayerState.segResolve; ttsPlayerState.segResolve = null; stopCurrentTtsNode(); fn('jump'); }
      renderTtsPlayerBar();
    };
    if (nextBtn) nextBtn.onclick = () => {
      if (!ttsPlayerState.segments.length) return;
      if (ttsPlayerState.segIdx + 1 >= ttsPlayerState.segments.length) { stopTtsPlayback(); return; }
      ttsPlayerState.segIdx += 1;
      if (ttsPlayerState.segResolve) { const fn = ttsPlayerState.segResolve; ttsPlayerState.segResolve = null; stopCurrentTtsNode(); fn('jump'); }
      renderTtsPlayerBar();
    };
    if (pauseBtn) pauseBtn.onclick = () => {
      const ctx = ttsPlayerState.audioCtx;
      ttsPlayerState.paused = !ttsPlayerState.paused;
      if (ctx) {
        if (ttsPlayerState.paused) ctx.suspend().catch(() => {});
        else ctx.resume().catch(() => {});
      }
      if (ttsPlayerState.activeHtmlAudio) {
        if (ttsPlayerState.paused) ttsPlayerState.activeHtmlAudio.pause();
        else ttsPlayerState.activeHtmlAudio.play().catch(() => {});
      }
      renderTtsPlayerBar();
    };
    if (stopBtn) stopBtn.onclick = () => stopTtsPlayback();
    if (rateBtn) rateBtn.onclick = () => {
      const steps = [1.0, 1.15, 1.3, 0.85];
      const curIdx = steps.findIndex((x) => Math.abs(x - ttsPlayerState.rateMult) < 0.03);
      ttsPlayerState.rateMult = steps[(curIdx + 1) % steps.length];
      if (ttsPlayerState.activeHtmlAudio) ttsPlayerState.activeHtmlAudio.playbackRate = ttsPlayerState.rateMult;
      renderTtsPlayerBar();
      toast('TTS 배속: ' + ttsPlayerState.rateMult + 'x');
    };
    if (editScriptBtn) editScriptBtn.onclick = () => {
      if (!ttsPlayerState.activeKey || ttsPlayerState.msgIndex === undefined || ttsPlayerState.msgIndex === null) {
        toast('먼저 메시지 옆 TTS 재생 버튼이나 대본 버튼을 눌러 주세요.');
        return;
      }
      openTtsScriptEditorModal(ttsPlayerState.activeKey, ttsPlayerState.msgIndex);
    };
    if (cfgBtn) cfgBtn.onclick = () => {
      switchTab('router');
      setTimeout(() => {
        const c = document.getElementById('ttsConfigCard');
        if (c && typeof c.scrollIntoView === 'function') c.scrollIntoView({ behavior: 'smooth', block: 'start' });
      }, 60);
    };
  })();

  let ttsScriptModalState = null;
  let ttsScriptModalKeyHandler = null;

  function closeTtsScriptEditorModal(force) {
    if (!force && ttsScriptModalState && ttsScriptModalState.dirty) {
      if (!confirm('저장하지 않은 대본 수정 내용이 있습니다. 닫을까요?')) return false;
    }
    const modal = document.getElementById('ttsScriptModal');
    if (modal) {
      modal.style.display = 'none';
      modal.innerHTML = '';
    }
    ttsScriptModalState = null;
    if (ttsScriptModalKeyHandler) {
      document.removeEventListener('keydown', ttsScriptModalKeyHandler);
      ttsScriptModalKeyHandler = null;
    }
    return true;
  }

  function readSegmentsFromScriptModalDom() {
    const listEl = document.getElementById('ttsScriptSegList');
    if (!listEl || !ttsScriptModalState) return [];
    const cards = Array.from(listEl.querySelectorAll('.tts-seg-card[data-seg-idx]'));
    const next = [];
    for (const card of cards) {
      const kind = (card.querySelector('[data-seg-field="kind"]') && card.querySelector('[data-seg-field="kind"]').value) || 'dialogue';
      const speaker = (card.querySelector('[data-seg-field="speaker"]') && card.querySelector('[data-seg-field="speaker"]').value.trim()) || (kind === 'narration' ? 'Narrator' : 'Character');
      const gender = kind === 'narration'
        ? 'neutral'
        : ((card.querySelector('[data-seg-field="gender"]') && card.querySelector('[data-seg-field="gender"]').value) || 'neutral');
      const voiceId = (card.querySelector('[data-seg-field="voiceId"]') && card.querySelector('[data-seg-field="voiceId"]').value.trim()) || '';
      const rawTagsStr = (card.querySelector('[data-seg-field="toneTags"]') && card.querySelector('[data-seg-field="toneTags"]').value) || '';
      const toneTags = rawTagsStr.split(',').map((s) => s.trim().replace(/^[\[(]+|[\])]+$/g, '')).filter(Boolean).slice(0, 3);
      const instruction = (card.querySelector('[data-seg-field="instruction"]') && card.querySelector('[data-seg-field="instruction"]').value.trim()) || '';
      const speedVal = Number(card.querySelector('[data-seg-field="speed"]') && card.querySelector('[data-seg-field="speed"]').value);
      const speed = (Number.isFinite(speedVal) && speedVal >= 0.5 && speedVal <= 2.0) ? speedVal : 1.0;
      const text = (card.querySelector('[data-seg-field="text"]') && card.querySelector('[data-seg-field="text"]').value.trim()) || '';
      next.push({
        kind,
        speaker,
        gender,
        voiceId,
        tone: toneTags[0] || '',
        toneTags,
        instruction,
        speed,
        text,
        manualOverride: true,
      });
    }
    ttsScriptModalState.segments = next;
    return next;
  }

  function updateTtsScriptModalHeaderBadges() {
    const statusBadge = document.getElementById('ttsScriptStatusBadge');
    const countBadge = document.getElementById('ttsScriptCountBadge');
    if (countBadge && ttsScriptModalState) {
      countBadge.textContent = (ttsScriptModalState.segments || []).length + '개 구간' + (ttsScriptModalState.dirty ? ' · 수정됨' : '');
    }
    if (statusBadge && ttsScriptModalState) {
      if (ttsScriptModalState.manuallyEdited) {
        statusBadge.textContent = '✏️ 수동 편집됨 (저장됨)';
      } else if (ttsScriptModalState.scriptSaved) {
        statusBadge.textContent = '💾 저장된 대본 (재분석 생략)';
      } else {
        statusBadge.textContent = '🤖 미저장 초안';
      }
    }
  }

  function renderTtsScriptModalRows() {
    const listEl = document.getElementById('ttsScriptSegList');
    if (!listEl || !ttsScriptModalState) return;
    updateTtsScriptModalHeaderBadges();
    const segs = Array.isArray(ttsScriptModalState.segments) ? ttsScriptModalState.segments : [];
    if (!segs.length) {
      listEl.innerHTML = '<div class="hint" style="padding:18px; text-align:center;">구간이 없습니다. 아래 또는 상단의 <b>+ 구간 추가</b>를 누르거나 <b>🔄 LLM 재분석</b>을 실행하세요.</div>';
      return;
    }
    const tonePresetOpts = buildToneTagOptionsHtml('', '+ 태그 추가');
    listEl.innerHTML = segs.map((seg, idx) => {
      const kind = seg.kind === 'thought' ? 'thought' : (seg.kind === 'narration' ? 'narration' : 'dialogue');
      const tagsStr = Array.isArray(seg.toneTags) && seg.toneTags.length
        ? seg.toneTags.join(', ')
        : (seg.tone || '');
      const spd = (seg.speed !== undefined && Number.isFinite(Number(seg.speed))) ? Number(seg.speed) : (kind === 'thought' ? 0.94 : (kind === 'narration' ? 0.96 : 1.0));
      return '<div class="tts-seg-card kind-' + kind + '" data-seg-idx="' + idx + '">' +
        '<div class="tts-seg-head">' +
          '<div style="display:flex; align-items:center; gap:6px;">' +
            '<span class="badge">#' + (idx + 1) + '</span>' +
            '<span style="font-size:12px; font-weight:700;">' + (kind === 'dialogue' ? '💬 대화' : (kind === 'thought' ? '💭 속마음' : '📖 나레이션')) + '</span>' +
            (seg.matchedCharacter ? '<span class="pill" style="font-size:10.5px; padding:1px 7px;">🎭 ' + esc(seg.matchedCharacter) + '</span>' : '') +
          '</div>' +
          '<div style="display:flex; gap:4px; align-items:center; flex-wrap:wrap;">' +
            '<button type="button" class="pill" data-seg-act="up" title="위로" style="padding:3px 7px; font-size:11px;">▲</button>' +
            '<button type="button" class="pill" data-seg-act="down" title="아래로" style="padding:3px 7px; font-size:11px;">▼</button>' +
            '<button type="button" class="pill" data-seg-act="insert" title="아래에 구간 추가" style="padding:3px 7px; font-size:11px;">+ 삽입</button>' +
            '<button type="button" class="pill" data-seg-act="preview" title="이 구간 미리듣기" style="padding:3px 8px; font-size:11px;">▶ 미리듣기</button>' +
            '<button type="button" class="pill" data-seg-act="delete" title="삭제" style="padding:3px 7px; font-size:11px; color:var(--danger);">✕</button>' +
          '</div>' +
        '</div>' +
        '<div class="tts-seg-grid">' +
          '<div><label class="f-label" style="margin-top:0;">유형</label><select class="f-inp" data-seg-field="kind" style="padding:6px 8px; font-size:12.5px;">' +
            '<option value="dialogue"' + (kind === 'dialogue' ? ' selected' : '') + '>💬 대화</option>' +
            '<option value="thought"' + (kind === 'thought' ? ' selected' : '') + '>💭 속마음</option>' +
            '<option value="narration"' + (kind === 'narration' ? ' selected' : '') + '>📖 나레이션</option>' +
          '</select></div>' +
          '<div><label class="f-label" style="margin-top:0;">화자 이름</label><input class="f-inp" data-seg-field="speaker" list="ttsScriptSpeakerList" value="' + esc(seg.speaker || '') + '" placeholder="Narrator / 캐릭터명" style="padding:6px 8px; font-size:12.5px;" /></div>' +
          '<div><label class="f-label" style="margin-top:0;">성별</label><select class="f-inp" data-seg-field="gender" style="padding:6px 8px; font-size:12.5px;">' +
            '<option value="female"' + (seg.gender === 'female' ? ' selected' : '') + '>여성</option>' +
            '<option value="male"' + (seg.gender === 'male' ? ' selected' : '') + '>남성</option>' +
            '<option value="neutral"' + (seg.gender !== 'female' && seg.gender !== 'male' ? ' selected' : '') + '>중성</option>' +
          '</select></div>' +
          '<div><label class="f-label" style="margin-top:0;">보이스 ID (선택)</label><input class="f-inp" data-seg-field="voiceId" list="ttsVoiceDatalist" value="' + esc(seg.voiceId || '') + '" placeholder="비우면 캐릭터/기본 풀" style="padding:6px 8px; font-size:12.5px;" /></div>' +
        '</div>' +
        '<div class="tts-seg-row2">' +
          '<div><label class="f-label" style="margin-top:0;">감정·발성 태그 (Fish)</label><input class="f-inp" data-seg-field="toneTags" value="' + esc(tagsStr) + '" placeholder="예: playful, whispering" style="padding:6px 8px; font-size:12px;" /></div>' +
          '<div><label class="f-label" style="margin-top:0;">태그 추가</label><select class="f-inp" data-seg-field="tonePick" style="padding:6px 6px; font-size:11.5px;">' + tonePresetOpts + '</select></div>' +
          '<div><label class="f-label" style="margin-top:0;">연기 지시문 (OpenAI · Qwen3)</label><input class="f-inp" data-seg-field="instruction" value="' + esc(seg.instruction || '') + '" placeholder="예: 밝고 장난스럽게 속삭이듯" style="padding:6px 8px; font-size:12px;" /></div>' +
          '<div><label class="f-label" style="margin-top:0;">속도</label><input class="f-inp" data-seg-field="speed" type="number" step="0.05" min="0.5" max="2.0" value="' + esc(String(spd)) + '" style="padding:6px 6px; font-size:12px;" /></div>' +
        '</div>' +
        '<textarea class="tts-seg-text" data-seg-field="text" rows="2" placeholder="실제 낭독될 대사 또는 지문...">' + esc(seg.text || '') + '</textarea>' +
      '</div>';
    }).join('');
  }

  async function saveTtsScriptEditorModal() {
    if (!ttsScriptModalState) return false;
    const segments = readSegmentsFromScriptModalDom().filter((s) => s && s.text);
    if (!segments.length) {
      toast('최소 1개 이상의 유효한 대본 구간이 필요합니다.');
      return false;
    }
    const saveBtn = document.getElementById('ttsScriptSaveBtn');
    const savePlayBtn = document.getElementById('ttsScriptSavePlayBtn');
    if (saveBtn) saveBtn.disabled = true;
    if (savePlayBtn) savePlayBtn.disabled = true;
    try {
      const snap = (lastState && lastState.snapshot) || {};
      const r = await api('/api/tts/script/save', {
        method: 'POST',
        body: JSON.stringify({
          scriptKey: ttsScriptModalState.scriptKey,
          botKey: ttsScriptModalState.botKey,
          botName: ttsScriptModalState.botName,
          msgIndex: ttsScriptModalState.msgIndex,
          role: (ttsScriptModalState.found && ttsScriptModalState.found.role) || 'char',
          charName: snap.charName || 'Character',
          text: (ttsScriptModalState.found && ttsScriptModalState.found.text) || '',
          html: (ttsScriptModalState.found && ttsScriptModalState.found.html) || '',
          segments,
        }),
      });
      ttsAnalyzeCache.clear();
      ttsAudioBufferCache.clear();
      ttsScriptModalState.scriptKey = r.scriptKey || ttsScriptModalState.scriptKey;
      ttsScriptModalState.segments = (r.script && Array.isArray(r.script.segments)) ? r.script.segments : segments;
      ttsScriptModalState.manuallyEdited = true;
      ttsScriptModalState.scriptSaved = true;
      ttsScriptModalState.dirty = false;
      if (ttsPlayerState.activeKey === ttsScriptModalState.key) {
        ttsPlayerState.segments = ttsScriptModalState.segments.slice();
        if (ttsPlayerState.segIdx >= ttsPlayerState.segments.length) ttsPlayerState.segIdx = 0;
        renderTtsPlayerBar();
      }
      renderTtsScriptModalRows();
      toast('대본 저장됨 (다음 재생 시 LLM 재분석 없이 바로 사용)');
      return true;
    } catch (err) {
      toast('대본 저장 실패: ' + err.message);
      return false;
    } finally {
      if (saveBtn) saveBtn.disabled = false;
      if (savePlayBtn) savePlayBtn.disabled = false;
    }
  }

  async function openTtsScriptEditorModal(key, msgIndex) {
    const snap = (lastState && lastState.snapshot) || {};
    const found = (snap.messages || []).find((x) => x.index === msgIndex);
    if (!found) {
      toast('대본을 편집할 메시지를 찾지 못했습니다.');
      return;
    }
    const modal = document.getElementById('ttsScriptModal');
    if (!modal) return;
    if (!closeTtsScriptEditorModal(false)) return;

    const botInfo = (typeof getCurrentSnapBotInfo === 'function') ? getCurrentSnapBotInfo() : { botKey: '', botName: snap.charName || '' };
    const botChars = (typeof getCastCharactersForTargetKey === 'function') ? getCastCharactersForTargetKey(botInfo.botKey) : [];
    const speakerSet = new Set(['Narrator', snap.charName || 'Character', snap.personaName || '나']);
    for (const bc of botChars) { if (bc && bc.name) speakerSet.add(bc.name); }
    const activeSpec = (typeof getActiveSpeechModelSpecClient === 'function') ? getActiveSpeechModelSpecClient() : { label: 'TTS' };

    ttsScriptModalState = {
      key,
      msgIndex,
      found,
      botKey: botInfo.botKey || '',
      botName: botInfo.botName || snap.charName || '',
      scriptKey: '',
      modeUsed: '',
      scriptSaved: false,
      manuallyEdited: false,
      dirty: false,
      segments: [],
    };

    const speakerOptionsHtml = Array.from(speakerSet).map((n) => '<option value="' + esc(n) + '"></option>').join('');
    modal.innerHTML =
      '<div class="tts-script-card">' +
        '<div class="tts-script-head">' +
          '<div class="tts-script-title">' +
            '<span>🎬 TTS 대본 검토 · 수동 편집기</span>' +
            '<span class="badge">' + esc(found.role === 'user' ? '사용자' : (snap.charName || '캐릭터')) + ' · #' + Number(msgIndex) + '</span>' +
            '<span class="badge" id="ttsScriptCountBadge">불러오는 중...</span>' +
            '<span class="badge" id="ttsScriptStatusBadge">확인 중</span>' +
          '</div>' +
          '<button type="button" class="pill" id="ttsScriptCloseBtn">✕ 닫기</button>' +
        '</div>' +
        '<div class="tts-script-toolbar">' +
          '<div style="font-size:11.5px; color:var(--sub);">활성 모델 규격: <b>' + esc(activeSpec.label || '') + '</b></div>' +
          '<div style="display:flex; gap:6px; flex-wrap:wrap;">' +
            '<button type="button" class="pill" id="ttsScriptReanalyzeBtn">🔄 LLM 재분석</button>' +
            '<button type="button" class="pill active" id="ttsScriptAddSegBtn">+ 구간 추가</button>' +
            '<button type="button" class="pill" id="ttsScriptDeleteBtn" style="color:var(--danger);">🗑️ 저장 대본 삭제</button>' +
          '</div>' +
        '</div>' +
        '<datalist id="ttsScriptSpeakerList">' + speakerOptionsHtml + '</datalist>' +
        '<div class="tts-script-body" id="ttsScriptSegList"><div class="hint" style="padding:18px; text-align:center;">⏳ 저장된 대본을 확인하고 있습니다...</div></div>' +
        '<div class="tts-script-foot">' +
          '<span style="font-size:11.5px; color:var(--sub);">저장된 대본은 다음 재생 시 LLM 호출 없이 즉시 사용됩니다 · Ctrl+Enter 저장</span>' +
          '<div style="display:flex; gap:6px; align-items:center; margin-left:auto; flex-wrap:wrap;">' +
            '<button type="button" class="btn sec" id="ttsScriptCancelBtn">닫기</button>' +
            '<button type="button" class="btn sec" id="ttsScriptSaveBtn">💾 대본 저장</button>' +
            '<button type="button" class="btn" id="ttsScriptSavePlayBtn">💾 저장 후 재생 ▶</button>' +
          '</div>' +
        '</div>' +
      '</div>';
    modal.style.display = 'flex';

    document.getElementById('ttsScriptCloseBtn').onclick = () => closeTtsScriptEditorModal(false);
    document.getElementById('ttsScriptCancelBtn').onclick = () => closeTtsScriptEditorModal(false);
    document.getElementById('ttsScriptSaveBtn').onclick = () => saveTtsScriptEditorModal();
    document.getElementById('ttsScriptSavePlayBtn').onclick = async () => {
      const ok = await saveTtsScriptEditorModal();
      if (!ok) return;
      closeTtsScriptEditorModal(true);
      toggleTurnTts(key, msgIndex, true);
    };
    modal.onclick = (e) => {
      if (e.target === modal) closeTtsScriptEditorModal(false);
    };
    ttsScriptModalKeyHandler = (ev) => {
      if (ev.key === 'Escape') {
        ev.preventDefault();
        closeTtsScriptEditorModal(false);
      } else if ((ev.ctrlKey || ev.metaKey) && ev.key === 'Enter') {
        ev.preventDefault();
        saveTtsScriptEditorModal();
      }
    };
    document.addEventListener('keydown', ttsScriptModalKeyHandler);

    const listEl = document.getElementById('ttsScriptSegList');
    if (listEl) {
      listEl.addEventListener('input', () => {
        if (ttsScriptModalState) {
          ttsScriptModalState.dirty = true;
          updateTtsScriptModalHeaderBadges();
        }
      });
      listEl.addEventListener('change', (e) => {
        if (!ttsScriptModalState) return;
        const card = e.target.closest('.tts-seg-card[data-seg-idx]');
        if (!card) return;
        const field = e.target.getAttribute('data-seg-field');
        if (field === 'tonePick') {
          const picked = e.target.value;
          if (picked && picked !== '__custom__') {
            const tagsInp = card.querySelector('[data-seg-field="toneTags"]');
            if (tagsInp) {
              const curArr = tagsInp.value.split(',').map((s) => s.trim()).filter(Boolean);
              if (!curArr.some((t) => t.toLowerCase() === picked.toLowerCase())) {
                curArr.push(picked);
                tagsInp.value = curArr.slice(0, 3).join(', ');
              }
            }
          }
          e.target.value = '';
          ttsScriptModalState.dirty = true;
          updateTtsScriptModalHeaderBadges();
          return;
        }
        if (field === 'kind') {
          readSegmentsFromScriptModalDom();
          ttsScriptModalState.dirty = true;
          renderTtsScriptModalRows();
          return;
        }
        ttsScriptModalState.dirty = true;
        updateTtsScriptModalHeaderBadges();
      });
      listEl.addEventListener('click', async (e) => {
        const actBtn = e.target.closest('[data-seg-act]');
        if (!actBtn || !ttsScriptModalState) return;
        const card = actBtn.closest('.tts-seg-card[data-seg-idx]');
        if (!card) return;
        const idx = Number(card.getAttribute('data-seg-idx'));
        const act = actBtn.getAttribute('data-seg-act');
        readSegmentsFromScriptModalDom();
        const segs = ttsScriptModalState.segments;
        if (act === 'up' && idx > 0) {
          const tmp = segs[idx - 1]; segs[idx - 1] = segs[idx]; segs[idx] = tmp;
          ttsScriptModalState.dirty = true;
          renderTtsScriptModalRows();
        } else if (act === 'down' && idx + 1 < segs.length) {
          const tmp = segs[idx + 1]; segs[idx + 1] = segs[idx]; segs[idx] = tmp;
          ttsScriptModalState.dirty = true;
          renderTtsScriptModalRows();
        } else if (act === 'insert') {
          const base = segs[idx] || {};
          segs.splice(idx + 1, 0, {
            kind: 'dialogue',
            speaker: base.speaker || snap.charName || 'Character',
            gender: base.gender || 'female',
            voiceId: base.voiceId || '',
            toneTags: [],
            instruction: '',
            speed: 1.0,
            text: '',
            manualOverride: true,
          });
          ttsScriptModalState.dirty = true;
          renderTtsScriptModalRows();
        } else if (act === 'delete') {
          if (segs.length <= 1) { toast('최소 1개 구간은 유지해야 합니다.'); return; }
          segs.splice(idx, 1);
          ttsScriptModalState.dirty = true;
          renderTtsScriptModalRows();
        } else if (act === 'preview') {
          const seg = segs[idx];
          if (!seg || !seg.text) { toast('미리들을 텍스트를 먼저 입력하세요.'); return; }
          actBtn.disabled = true;
          try {
            ensureTtsAudioCtx();
            toast('구간 #' + (idx + 1) + ' 미리듣기 생성 중...');
            const res = await fetch('/api/tts/test', {
              method: 'POST',
              headers: { 'Content-Type': 'application/json', 'X-RisuMote-Token': token },
              body: JSON.stringify({
                text: seg.text,
                kind: seg.kind,
                speaker: seg.speaker,
                gender: seg.gender,
                voiceId: seg.voiceId,
                toneTags: seg.toneTags,
                instruction: seg.instruction,
                speed: seg.speed,
                manualOverride: true,
                botKey: ttsScriptModalState.botKey,
                ttsOverride: (typeof collectTtsFormPayload === 'function') ? collectTtsFormPayload() : undefined,
              }),
            });
            if (!res.ok) {
              const err = await res.json().catch(() => ({}));
              throw new Error(err.error || ('HTTP ' + res.status));
            }
            const buf = await res.arrayBuffer();
            await playTtsArrayBuffer(buf, { kind: seg.kind });
          } catch (err) {
            toast('미리듣기 실패: ' + err.message);
          } finally {
            actBtn.disabled = false;
          }
        }
      });
    }

    const addSegBtn = document.getElementById('ttsScriptAddSegBtn');
    if (addSegBtn) addSegBtn.onclick = () => {
      if (!ttsScriptModalState) return;
      readSegmentsFromScriptModalDom();
      ttsScriptModalState.segments.push({
        kind: 'dialogue',
        speaker: snap.charName || 'Character',
        gender: 'female',
        voiceId: '',
        toneTags: [],
        instruction: '',
        speed: 1.0,
        text: '',
        manualOverride: true,
      });
      ttsScriptModalState.dirty = true;
      renderTtsScriptModalRows();
      if (listEl) listEl.scrollTop = listEl.scrollHeight;
    };

    const runScriptLoad = async (forceReanalyze) => {
      if (!ttsScriptModalState) return;
      if (forceReanalyze && ttsScriptModalState.manuallyEdited && !confirm('수동 편집한 대본을 덮어쓰고 LLM으로 다시 분석할까요?')) return;
      if (listEl) listEl.innerHTML = '<div class="hint" style="padding:18px; text-align:center;">⏳ ' + (forceReanalyze ? 'LLM이 대본을 다시 분석 중입니다...' : '저장된 대본을 불러오는 중입니다...') + '</div>';
      try {
        if (!forceReanalyze) {
          const got = await api('/api/tts/script/get', {
            method: 'POST',
            body: JSON.stringify({
              botKey: ttsScriptModalState.botKey,
              role: found.role || 'char',
              charName: snap.charName || 'Character',
              text: found.text || '',
              html: found.html || '',
            }),
          });
          if (!ttsScriptModalState) return;
          if (got && got.exists && got.script && Array.isArray(got.script.segments)) {
            ttsScriptModalState.scriptKey = got.scriptKey || '';
            ttsScriptModalState.segments = got.script.segments;
            ttsScriptModalState.scriptSaved = true;
            ttsScriptModalState.manuallyEdited = Boolean(got.script.manuallyEdited);
            ttsScriptModalState.dirty = false;
            renderTtsScriptModalRows();
            return;
          }
        }
        const analyzed = await api('/api/tts/analyze', {
          method: 'POST',
          body: JSON.stringify({
            text: found.text || '',
            html: found.html || '',
            role: found.role || 'char',
            msgIndex,
            charName: snap.charName || 'Character',
            personaName: snap.personaName || '나',
            botKey: ttsScriptModalState.botKey,
            botName: ttsScriptModalState.botName,
            forceReanalyze: Boolean(forceReanalyze),
          }),
        });
        if (!ttsScriptModalState) return;
        ttsScriptModalState.scriptKey = analyzed.scriptKey || '';
        ttsScriptModalState.segments = Array.isArray(analyzed.segments) ? analyzed.segments : [];
        ttsScriptModalState.scriptSaved = Boolean(analyzed.scriptSaved);
        ttsScriptModalState.manuallyEdited = Boolean(analyzed.manuallyEdited);
        ttsScriptModalState.dirty = false;
        ttsAnalyzeCache.clear();
        if (analyzed.botProfilesUpdated && analyzed.botKey && Array.isArray(analyzed.botCharacters) && routerCfg && routerCfg.tts) {
          if (!routerCfg.tts.botCharacters || typeof routerCfg.tts.botCharacters !== 'object') routerCfg.tts.botCharacters = {};
          routerCfg.tts.botCharacters[analyzed.botKey] = {
            botKey: analyzed.botKey,
            botName: ttsScriptModalState.botName || analyzed.botKey,
            updatedAt: Date.now(),
            characters: analyzed.botCharacters,
          };
          if (typeof renderGlobalTtsCastBox === 'function') renderGlobalTtsCastBox();
        }
        renderTtsScriptModalRows();
        if (forceReanalyze) toast('LLM 대본 재분석 및 저장 완료');
      } catch (err) {
        if (listEl) listEl.innerHTML = '<div class="hint" style="padding:18px; color:var(--danger);">대본 불러오기 실패: ' + esc(err.message) + '</div>';
      }
    };

    const reanalyzeBtn = document.getElementById('ttsScriptReanalyzeBtn');
    if (reanalyzeBtn) reanalyzeBtn.onclick = () => runScriptLoad(true);

    const deleteBtn = document.getElementById('ttsScriptDeleteBtn');
    if (deleteBtn) deleteBtn.onclick = async () => {
      if (!ttsScriptModalState) return;
      if (!confirm('이 메시지에 저장된 대본을 삭제할까요? (다음 재생 시 LLM이 다시 분석합니다)')) return;
      try {
        await api('/api/tts/script/delete', {
          method: 'POST',
          body: JSON.stringify({
            scriptKey: ttsScriptModalState.scriptKey,
            botKey: ttsScriptModalState.botKey,
            role: found.role || 'char',
            text: found.text || '',
            html: found.html || '',
          }),
        });
        ttsAnalyzeCache.clear();
        ttsAudioBufferCache.clear();
        if (!ttsScriptModalState) return;
        ttsScriptModalState.scriptSaved = false;
        ttsScriptModalState.manuallyEdited = false;
        ttsScriptModalState.dirty = true;
        updateTtsScriptModalHeaderBadges();
        toast('저장된 대본 삭제됨');
      } catch (err) { toast('삭제 실패: ' + err.message); }
    };

    await runScriptLoad(false);
  }
  window.openTtsScriptEditorModal = openTtsScriptEditorModal;

  let msgEditState = null;
  let msgEditKeyHandler = null;

  function formatMsgEditStats(val) {
    const text = String(val || '');
    const lines = text ? text.split('\n').length : 0;
    return text.length + '자 · ' + lines + '줄';
  }

  function closeMsgEditModal(force = false) {
    const modal = document.getElementById('msgEditModal');
    const ta = document.getElementById('msgEditTextarea');
    if (!force && msgEditState && ta && ta.value !== msgEditState.originalText) {
      if (!confirm('수정한 내용을 저장하지 않고 닫을까요?')) return false;
    }
    if (msgEditKeyHandler) {
      document.removeEventListener('keydown', msgEditKeyHandler);
      msgEditKeyHandler = null;
    }
    msgEditState = null;
    if (modal) {
      modal.style.display = 'none';
      modal.innerHTML = '';
    }
    return true;
  }

  async function saveMsgEditModal() {
    if (!msgEditState) return;
    const ta = document.getElementById('msgEditTextarea');
    const saveBtn = document.getElementById('msgEditSaveBtn');
    const next = ta ? ta.value : '';
    const { charIndex, chatIndex, msgIndex } = msgEditState;
    if (saveBtn) saveBtn.disabled = true;
    try {
      await api('/api/command', {
        method: 'POST',
        body: JSON.stringify({ type: 'edit_message', payload: { charIndex, chatIndex, msgIndex, text: next } }),
      });
      const curSnap = lastState && lastState.snapshot;
      if (curSnap && curSnap.charIndex === charIndex && curSnap.chatIndex === chatIndex && Array.isArray(curSnap.messages)) {
        const hit = curSnap.messages.find((x) => x.index === msgIndex);
        if (hit) hit.raw = next;
      }
      closeMsgEditModal(true);
      toast('메시지가 수정되었습니다');
      setTimeout(pollState, 300);
    } catch (e) {
      toast('수정 실패: ' + (e && e.message ? e.message : '오류'));
      if (saveBtn) saveBtn.disabled = false;
    }
  }

  function openMsgEditModal(msgIndex) {
    const snap = lastState && lastState.snapshot;
    if (!snap) return;
    const found = (snap.messages || []).find((x) => x.index === msgIndex);
    if (!found) return;
    const modal = document.getElementById('msgEditModal');
    if (!modal) return;
    closeMsgEditModal(true);

    const originalText = String(found.raw ?? found.text ?? '');
    msgEditState = {
      charIndex: snap.charIndex,
      chatIndex: snap.chatIndex,
      msgIndex,
      role: found.role,
      originalText,
    };
    const roleLabel = found.role === 'user' ? '사용자' : (snap.charName || '캐릭터');
    modal.innerHTML =
      '<div class="msg-edit-card">' +
        '<div class="msg-edit-head">' +
          '<div class="msg-edit-title">' +
            '<span>✏️ 메시지 수정</span>' +
            '<span class="badge">' + esc(roleLabel) + ' · #' + Number(msgIndex) + '</span>' +
            '<span class="badge" id="msgEditStats">' + esc(formatMsgEditStats(originalText)) + '</span>' +
          '</div>' +
          '<button type="button" class="pill" id="msgEditCloseBtn">✕ 닫기</button>' +
        '</div>' +
        '<div class="msg-edit-body">' +
          '<textarea id="msgEditTextarea" class="msg-edit-textarea" spellcheck="false" placeholder="메시지 내용을 입력하세요..."></textarea>' +
        '</div>' +
        '<div class="msg-edit-foot">' +
          '<div style="display:flex; gap:6px; align-items:center; flex-wrap:wrap;">' +
            '<button type="button" class="btn sec" id="msgEditCopyBtn">📋 복사</button>' +
            '<button type="button" class="btn sec" id="msgEditRevertBtn">↺ 원본 복원</button>' +
            '<span style="font-size:11.5px; color:var(--sub);">Ctrl+Enter 저장</span>' +
          '</div>' +
          '<div style="display:flex; gap:6px; align-items:center; margin-left:auto;">' +
            '<button type="button" class="btn sec" id="msgEditCancelBtn">취소</button>' +
            '<button type="button" class="btn" id="msgEditSaveBtn">💾 저장</button>' +
          '</div>' +
        '</div>' +
      '</div>';
    modal.style.display = 'flex';

    const ta = document.getElementById('msgEditTextarea');
    const stats = document.getElementById('msgEditStats');
    if (ta) {
      ta.value = originalText;
      ta.oninput = () => {
        if (!stats || !msgEditState) return;
        const dirty = ta.value !== msgEditState.originalText ? ' · 수정됨' : '';
        stats.textContent = formatMsgEditStats(ta.value) + dirty;
      };
      setTimeout(() => {
        ta.focus();
        try { ta.setSelectionRange(ta.value.length, ta.value.length); } catch (_) {}
      }, 20);
    }
    document.getElementById('msgEditCloseBtn').onclick = () => closeMsgEditModal(false);
    document.getElementById('msgEditCancelBtn').onclick = () => closeMsgEditModal(false);
    document.getElementById('msgEditSaveBtn').onclick = () => saveMsgEditModal();
    document.getElementById('msgEditCopyBtn').onclick = () => copyPlainText(ta ? ta.value : '', '메시지 내용 복사됨');
    document.getElementById('msgEditRevertBtn').onclick = () => {
      if (!ta || !msgEditState) return;
      ta.value = msgEditState.originalText;
      if (stats) stats.textContent = formatMsgEditStats(ta.value);
      toast('원본 내용으로 복원됨');
    };
    modal.onclick = (e) => {
      if (e.target === modal) closeMsgEditModal(false);
    };
    msgEditKeyHandler = (ev) => {
      if (ev.key === 'Escape') {
        ev.preventDefault();
        closeMsgEditModal(false);
      } else if ((ev.ctrlKey || ev.metaKey) && ev.key === 'Enter') {
        ev.preventDefault();
        saveMsgEditModal();
      }
    };
    document.addEventListener('keydown', msgEditKeyHandler);
  }

  window.editMsg = (msgIndex) => {
    openMsgEditModal(msgIndex);
  };

  window.delMsg = async (msgIndex) => {
    if (!confirm('이 메시지를 삭제할까요?')) return;
    const snap = lastState.snapshot;
    await api('/api/command', { method: 'POST', body: JSON.stringify({ type: 'delete_message', payload: { charIndex: snap.charIndex, chatIndex: snap.chatIndex, msgIndex } }) });
    toast('삭제 요청됨');
  };

  window.rollbackChatTo = async (msgIndex, msgChatId) => {
    const snap = lastState && lastState.snapshot;
    if (!snap || !(snap.charIndex >= 0) || !(snap.chatIndex >= 0)) return toast('먼저 채팅방을 열어 주세요.');
    if (localRequestPending || (lastState && (lastState.generating || lastState.directGenerating))) {
      return toast('응답 생성 중에는 롤백할 수 없습니다.');
    }
    const lastIdx = lastChatMsgIndex(snap);
    const dropCount = lastIdx - msgIndex;
    if (!(dropCount > 0)) return toast('이후에 삭제할 메시지가 없습니다.');
    if (!confirm('#' + (msgIndex + 1) + '번 메시지까지만 남기고, 이후 메시지 ' + dropCount + '개를 모두 삭제할까요?\n\nPC RisuAI에서도 삭제되며 되돌릴 수 없습니다.\n(내용을 보존하려면 🌿 분기를 사용하세요.)')) return;
    const chars = (lastState.catalog && lastState.catalog.characters) || [];
    const c = chars.find((x) => x && x.index === snap.charIndex);
    const catChat = c && (c.chats || []).find((x) => x && x.index === snap.chatIndex);
    const chatId = catChat ? String(catChat.id || '') : String(snap.chatUuid || '');
    try {
      await api('/api/command', { method: 'POST', body: JSON.stringify({ type: 'truncate_chat', payload: { charIndex: snap.charIndex, chatIndex: snap.chatIndex, chatId, msgIndex, msgChatId: String(msgChatId || '') } }) });
    } catch (err) {
      return toast('롤백 실패: ' + (err && err.message ? err.message : String(err)));
    }
    bookAnchorMode = 'last-user';
    bookSpreadIdx = -1;
    bookDesiredSpreadIdx = -1;
    pendingReplyTarget = null;
    lastChatRenderSig = '';
    toast('⏪ #' + (msgIndex + 1) + '번 메시지까지 롤백 중...');
    setTimeout(pollState, 300);
    setTimeout(pollState, 1200);
  };

  window.branchChatAt = async (msgIndex) => {
    const snap = lastState && lastState.snapshot;
    if (!snap || !(snap.charIndex >= 0) || !(snap.chatIndex >= 0)) return toast('먼저 채팅방을 열어 주세요.');
    const msgs = Array.isArray(snap.messages) ? snap.messages : [];
    if (!msgs.some((m) => m && m.index === msgIndex)) return toast('분기할 메시지를 찾을 수 없습니다.');
    const chars = (lastState.catalog && lastState.catalog.characters) || [];
    const c = chars.find((x) => x && x.index === snap.charIndex);
    const catChat = c && (c.chats || []).find((x) => x && x.index === snap.chatIndex);
    // Catalog ids come straight from PC; fall back to the index (empty id) rather than a relay-generated uuid.
    const chatId = catChat ? String(catChat.id || '') : String(snap.chatUuid || '');
    const baseName = (catChat && catChat.name) || snap.chatName || ('Chat ' + (snap.chatIndex + 1));
    const name = prompt('#' + (msgIndex + 1) + '번 메시지까지 복사해 새 채팅방으로 분기합니다.\n이후 메시지는 원본 방에 그대로 남습니다.\n\n새 채팅방 이름:', baseName + ' · 분기 #' + (msgIndex + 1));
    if (name === null) return;
    try {
      await api('/api/command', { method: 'POST', body: JSON.stringify({ type: 'branch_chat', payload: { charIndex: snap.charIndex, chatIndex: snap.chatIndex, chatId, msgIndex, name: String(name).trim() } }) });
    } catch (err) {
      return toast('분기 실패: ' + (err && err.message ? err.message : String(err)));
    }
    bookAnchorMode = 'last-user';
    bookSpreadIdx = -1;
    bookDesiredSpreadIdx = -1;
    pendingReplyTarget = null;
    lastChatRenderSig = '';
    lastBotsRenderSig = '';
    lastHomeRenderSig = '';
    toast('🌿 분기 채팅방 생성 중...');
    setTimeout(pollState, 800);
    setTimeout(pollState, 2000);
  };

  async function sendMessage() {
    const inp = document.getElementById('msgInput');
    let text = inp.value.trim();
    const snap = lastState && lastState.snapshot;
    if (!snap || snap.charIndex < 0) return toast('먼저 봇을 선택해 주세요.');
    const hasMsgs = Array.isArray(snap.messages) && snap.messages.length > 0;
    if (!text && !hasMsgs) return toast('먼저 메시지를 입력해 주세요.');
    if (composerBusy) return toast('응답을 생성하는 중입니다. 끝난 뒤에 보내거나 취소해 주세요.');
    const typedText = text;
    const reuseLastUser = !text && isSnapshotEndingWithUser(snap);
    const isContinue = !text && !reuseLastUser;
    if (isContinue) text = EMPTY_CONTINUE_TEXT;
    lastSentInput = { text: typedText };
    inp.value = '';
    autoGrowInput();
    markLocalRequestPending(true);
    armPendingReplyFollow(snap);
    const run = (async () => {
      if (text && routerCfg && routerCfg.translator && routerCfg.translator.autoTranslateInput) {
        toast('영어로 번역 후 전송 중...');
        const tr = await api('/api/translate', { method: 'POST', body: JSON.stringify({ text, direction: 'to_en' }) });
        if (tr.translated) text = tr.translated;
      }
      return await api('/api/chat/send', { method: 'POST', body: JSON.stringify({ charIndex: snap.charIndex, chatIndex: snap.chatIndex, text }) });
    })();
    inflightReplyRequest = run;
    try {
      const sendRes = await run;
      if (sendRes && sendRes.redirectedToOoc) {
        pendingReplyTarget = null;
        toast('🍃 OOC 모드 활성 중: OOC 보관함에 질문 전송됨');
      } else {
        toast(reuseLastUser ? '마지막 유저 입력으로 응답 요청됨' : (isContinue ? '직전 상황 이어서 묘사 요청됨' : '전송됨'));
      }
      setTimeout(pollState, 350);
      setTimeout(pollState, 1200);
    } catch (e) {
      pendingReplyTarget = null;
      lastSentInput = null;
      markLocalRequestPending(false);
      if (typedText && !inp.value) { inp.value = typedText; autoGrowInput(); }
      toast('전송 오류: ' + e.message);
    } finally {
      if (inflightReplyRequest === run) inflightReplyRequest = null;
    }
  }

  async function cancelReplyRequest() {
    const btn = document.getElementById('sendBtn');
    if (btn) btn.disabled = true;
    toast('응답 요청 취소 중...');
    try {
      // A cancel pressed right after send must not overtake the send request itself.
      if (inflightReplyRequest) { try { await inflightReplyRequest; } catch (_) {} }
      const res = await api('/api/chat/cancel', { method: 'POST', body: '{}' });
      if (res && res.cancelled) {
        onReplyRequestCancelled(res.kind);
      } else if (res && res.pending) {
        awaitingCancelRunId = String(res.runId || '');
        toast('취소를 요청했습니다. 진행 중인 단계가 끝나는 대로 중단됩니다.');
      } else {
        lastSentInput = null;
        toast('응답이 이미 저장되어 취소할 수 없습니다. 필요하면 삭제나 ⏪ 롤백을 사용하세요.');
        setTimeout(pollState, 200);
      }
    } catch (err) {
      toast('취소 실패: ' + (err && err.message ? err.message : String(err)));
    } finally {
      if (btn) btn.disabled = false;
    }
  }

  function onReplyRequestCancelled(kind) {
    awaitingCancelRunId = '';
    pendingReplyTarget = null;
    markLocalRequestPending(false);
    const inp = document.getElementById('msgInput');
    if (kind !== 'reroll' && lastSentInput && lastSentInput.text && inp && !inp.value) {
      inp.value = lastSentInput.text;
      autoGrowInput();
    }
    lastSentInput = null;
    toast(kind === 'reroll' ? '리롤을 취소했습니다.' : '응답 요청을 취소했습니다.');
    setTimeout(pollState, 200);
  }

  document.getElementById('sendBtn').onclick = () => {
    if (composerBusy) cancelReplyRequest();
    else sendMessage();
  };
  function autoGrowInput() {
    const inp = document.getElementById('msgInput');
    inp.style.height = 'auto';
    inp.style.height = Math.min(inp.scrollHeight, 140) + 'px';
  }
  document.getElementById('msgInput').addEventListener('input', autoGrowInput);
  document.getElementById('msgInput').onkeydown = (e) => { if (e.key === 'Enter' && !e.shiftKey && !e.isComposing) { e.preventDefault(); sendMessage(); } };

  document.getElementById('autoTrBtn').onclick = async () => {
    if (!routerCfg) return;
    routerCfg.translator.autoTranslateOutput = !routerCfg.translator.autoTranslateOutput;
    await api('/api/router/config', { method: 'POST', body: JSON.stringify(routerCfg) });
    syncToggleBadges();
    renderChat();
    toast('응답 자동 번역: ' + (routerCfg.translator.autoTranslateOutput ? 'ON' : 'OFF'));
  };
  document.getElementById('inTrBtn').onclick = async () => {
    if (!routerCfg) return;
    routerCfg.translator.autoTranslateInput = !routerCfg.translator.autoTranslateInput;
    await api('/api/router/config', { method: 'POST', body: JSON.stringify(routerCfg) });
    syncToggleBadges();
    toast('입력 한→영 자동 번역: ' + (routerCfg.translator.autoTranslateInput ? 'ON' : 'OFF'));
  };
  function syncToggleBadges() {
    if (!routerCfg || !routerCfg.translator) return;
    document.getElementById('autoTrBtn').classList.toggle('active', Boolean(routerCfg.translator.autoTranslateOutput));
    document.getElementById('inTrBtn').classList.toggle('active', Boolean(routerCfg.translator.autoTranslateInput));
  }

  function chatDelBtnHtml(c, ch) {
    if (!c || !ch || !ch.id) return '';
    if (!Array.isArray(c.chats) || c.chats.length <= 1) return '';
    return '<button type="button" class="chat-del-btn" data-del-chat-char="' + c.index + '" data-del-chat-id="' + esc(ch.id) + '" title="채팅방 삭제" aria-label="' + esc((ch.name || '채팅방') + ' 삭제') + '">🗑️</button>';
  }
  async function deleteChatRoom(btn) {
    const charIndex = Number(btn.getAttribute('data-del-chat-char'));
    const chatId = String(btn.getAttribute('data-del-chat-id') || '');
    const chars = (lastState && lastState.catalog && lastState.catalog.characters) || [];
    const c = chars.find((x) => x && x.index === charIndex);
    const ch = c && (c.chats || []).find((x) => x && String(x.id || '') === chatId);
    if (!c || !ch) { toast('채팅방 정보를 찾을 수 없습니다. 새로고침 후 다시 시도해 주세요.'); return; }
    if ((c.chats || []).length <= 1) { toast('마지막 남은 채팅방은 삭제할 수 없습니다.'); return; }
    const turnCnt = (typeof ch.turnCount === 'number') ? ch.turnCount : Math.floor(Number(ch.msgCount || 0) / 2);
    const label = (ch.name || ('Chat ' + (ch.index + 1)));
    if (!confirm('"' + c.name + '"의 채팅방 "' + label + '" (' + turnCnt + '턴)을 삭제할까요?\n\nPC RisuAI에서도 삭제되며 되돌릴 수 없습니다.')) return;
    try {
      await api('/api/command', { method: 'POST', body: JSON.stringify({ type: 'delete_chat', payload: { charIndex, chatIndex: ch.index, chatId } }) });
      const recent = loadRecentOpens();
      const rKey = String(c.chaId || c.index) + '|' + chatId;
      if (recent[rKey]) { delete recent[rKey]; saveRecentOpens(recent); }
      lastChatRenderSig = '';
      lastBotsRenderSig = '';
      lastHomeRenderSig = '';
      toast('채팅방 삭제 요청됨');
      setTimeout(pollState, 700);
      setTimeout(pollState, 1800);
    } catch (err) {
      toast('채팅방 삭제 실패: ' + (err && err.message ? err.message : String(err)));
    }
  }

  function renderHome(force = false) {
    const topEl = document.getElementById('homeTopArea');
    if (!topEl) return;
    const st = lastState || {};
    const snap = st.snapshot || {};
    const chars = (st.catalog && Array.isArray(st.catalog.characters)) ? st.catalog.characters : [];
    const pcActiveChar = chars.find((c) => c && c.isPcActive) || null;
    const activeProf = getActiveRemoteModelInfo();
    const recentOpens = loadRecentOpens();
    const recentItems = [];
    for (const c of chars) {
      if (!c) continue;
      for (const ch of (c.chats || [])) {
        const eff = getEffectiveChatDate(c, ch, recentOpens);
        if (eff > 0) recentItems.push({ charObj: c, chatObj: ch, date: eff });
      }
    }
    recentItems.sort((a, b) => b.date - a.date);
    const topRecent = recentItems.slice(0, 6);
    const thumbs = st.botThumbs || {};
    const sig = JSON.stringify([
      Boolean(st.pcConnected),
      Boolean(st.updateAvailable),
      pcActiveChar ? pcActiveChar.name : '',
      activeProf ? (activeProf.name + ':' + activeProf.model) : '',
      snap.charIndex, snap.chatIndex, snap.chatName,
      uiPref.assetMode,
      thumbs,
      chars.map((c) => [c.index, c.chaId || '', c.name, c.image || '', c.lastDate ?? null, (c.chats || []).map((ch) => [ch.index, ch.id || '', ch.name, ch.turnCount ?? ch.msgCount, ch.lastDate ?? null])]),
      topRecent.map((x) => [x.charObj.index, x.chatObj.index, x.date]),
    ]);
    if (!force && sig === lastHomeRenderSig) return;
    lastHomeRenderSig = sig;

    let html = '';

    // 1) Status card
    html += '<div class="card"><div class="home-status-grid">';
    html += '<div class="home-stat-pill"><div class="k">PC 연결</div><div class="v">' + (st.pcConnected ? '🟢 연결됨' : '⚪ 대기 중') + '</div></div>';
    html += '<div class="home-stat-pill"><div class="k">PC 활성 봇</div><div class="v">' + esc(pcActiveChar ? pcActiveChar.name : '없음 (홈)') + '</div></div>';
    html += '<div class="home-stat-pill"><div class="k">원격 모델</div><div class="v">' + esc(activeProf ? (activeProf.name || activeProf.model) : '마루 미설정') + '</div></div>';
    if (st.updateAvailable) {
      html += '<div class="home-stat-pill" style="cursor:pointer; border-color:var(--accent);" data-home-tab="modules"><div class="k">업데이트</div><div class="v" style="color:var(--accent);">✨ 새 버전 있음</div></div>';
    }
    html += '</div></div>';

    // 2) Continue reading card
    let resumeChar = null;
    let resumeChat = null;
    if (typeof snap.charIndex === 'number' && snap.charIndex >= 0 && typeof snap.chatIndex === 'number' && snap.chatIndex >= 0) {
      resumeChar = chars.find((c) => c && c.index === snap.charIndex) || null;
      if (resumeChar) {
        resumeChat = (resumeChar.chats || []).find((ch) => ch && ch.index === snap.chatIndex) || { index: snap.chatIndex, name: snap.chatName || ('Chat ' + (snap.chatIndex + 1)), msgCount: (snap.messages || []).length };
      }
    }
    if (!resumeChar && topRecent.length) {
      resumeChar = topRecent[0].charObj;
      resumeChat = topRecent[0].chatObj;
    }
    if (resumeChar && resumeChat) {
      const rTurns = (typeof resumeChat.turnCount === 'number') ? resumeChat.turnCount : Math.floor(Number(resumeChat.msgCount || 0) / 2);
      const rSub = (resumeChat.name || '채팅방') + ' · ' + rTurns + '턴';
      html += '<div class="card home-resume-card" data-home-open-char="' + resumeChar.index + '" data-home-open-chat="' + resumeChat.index + '">' +
        botThumbHtml(resumeChar, 'lg') +
        '<div style="min-width:0; flex:1;">' +
          '<div style="font-size:11px; font-weight:800; color:var(--accent); letter-spacing:0.04em; margin-bottom:2px;">이어서 읽기</div>' +
          '<div style="font-size:15.5px; font-weight:800; overflow:hidden; text-overflow:ellipsis; white-space:nowrap;">' + esc(resumeChar.name) + '</div>' +
          '<div style="font-size:12.5px; color:var(--sub); overflow:hidden; text-overflow:ellipsis; white-space:nowrap; margin-top:2px;">' + esc(rSub) + '</div>' +
        '</div>' +
        '<button type="button" class="btn" style="flex-shrink:0;">열기</button>' +
      '</div>';
    }

    // 3) Recent conversations
    html += '<div class="card"><h3><span>🕒 최근 대화</span><span class="badge">' + topRecent.length + '</span></h3>';
    if (topRecent.length) {
      html += '<div class="home-recent-list">';
      for (const item of topRecent) {
        const c = item.charObj;
        const ch = item.chatObj;
        const tCnt = (typeof ch.turnCount === 'number') ? ch.turnCount : Math.floor(Number(ch.msgCount || 0) / 2);
        const rel = formatRelTime(item.date);
        const roomTxt = ch.name || ('Chat ' + (ch.index + 1));
        html += '<div class="home-recent-row" data-home-open-char="' + c.index + '" data-home-open-chat="' + ch.index + '">' +
          botThumbHtml(c, 'sm') +
          '<div style="min-width:0; flex:1;">' +
            '<div style="font-weight:700; font-size:13.5px; overflow:hidden; text-overflow:ellipsis; white-space:nowrap;">' + esc(c.name) + '</div>' +
            '<div style="font-size:12px; color:var(--sub); overflow:hidden; text-overflow:ellipsis; white-space:nowrap;">' + esc(roomTxt) + ' · ' + tCnt + '턴</div>' +
          '</div>' +
          '<span class="badge" style="flex-shrink:0;">' + esc(rel) + '</span>' +
          chatDelBtnHtml(c, ch) +
        '</div>';
      }
      html += '</div>';
    } else {
      html += '<div style="font-size:12.5px; color:var(--sub);">최근 대화 기록이 아직 없습니다. 아래 서재에서 방을 열어 보세요.</div>';
    }
    html += '</div>';

    // 4) Shortcuts
    html += '<div class="card"><h3><span>⚡ 바로가기</span></h3><div class="home-shortcuts">' +
      '<button type="button" class="pill" data-home-action="logs">📜 리퀘스트 로그</button>' +
      '<button type="button" class="pill" data-home-action="scene">🎨 장면 제어</button>' +
      '<button type="button" class="pill" data-home-action="display">Aa 화면 설정</button>' +
    '</div></div>';

    // 5) Old plugin hint
    if (chars.length > 0 && chars.every((c) => typeof c.lastDate !== 'number')) {
      html += '<div class="hint" style="margin:0; padding:10px 12px; border-radius:12px; border:1px dashed var(--border); background:var(--surface);">💡 PC의 <code>risumote.js</code>를 최신으로 다시 설치하면 썸네일·최근 대화가 표시됩니다.</div>';
    }

    topEl.innerHTML = html;
  }
  const homeTopAreaEl = document.getElementById('homeTopArea');
  if (homeTopAreaEl) {
    homeTopAreaEl.addEventListener('click', (e) => {
      const delChatBtn = e.target.closest('[data-del-chat-char]');
      if (delChatBtn) { e.stopPropagation(); deleteChatRoom(delChatBtn); return; }
      const openRow = e.target.closest('[data-home-open-char][data-home-open-chat]');
      if (openRow) {
        selectTarget(Number(openRow.getAttribute('data-home-open-char')), Number(openRow.getAttribute('data-home-open-chat')));
        return;
      }
      const tabTarget = e.target.closest('[data-home-tab]');
      if (tabTarget) {
        switchTab(tabTarget.getAttribute('data-home-tab'));
        return;
      }
      const actEl = e.target.closest('[data-home-action]');
      if (actEl) {
        const act = actEl.getAttribute('data-home-action');
        if (act === 'logs' && typeof openRequestLogModal === 'function') openRequestLogModal();
        else if (act === 'ooc' && typeof openOocDrawerModal === 'function') openOocDrawerModal();
        else if (act === 'scene' && typeof openSceneCtrlModal === 'function') openSceneCtrlModal();
        else if (act === 'display') { e.stopPropagation(); setReadBar(true); }
      }
    });
  }

  let thumbPickerState = { charIndex: -1, chaId: '', charName: '' };
  function closeThumbPickerModal() {
    const m = document.getElementById('thumbPickerModal');
    if (m) { m.style.display = 'none'; m.innerHTML = ''; }
  }
  function downscaleImageFileToDataUri(file) {
    return new Promise((resolve, reject) => {
      const reader = new FileReader();
      reader.onerror = () => reject(new Error('파일을 읽을 수 없습니다.'));
      reader.onload = () => {
        const img = new Image();
        img.onerror = () => reject(new Error('올바른 이미지 파일이 아닙니다.'));
        img.onload = () => {
          try {
            const maxDim = 512;
            const w0 = img.naturalWidth || img.width || 1;
            const h0 = img.naturalHeight || img.height || 1;
            const scale = Math.min(1, maxDim / Math.max(w0, h0));
            const w = Math.max(1, Math.round(w0 * scale));
            const h = Math.max(1, Math.round(h0 * scale));
            const canvas = document.createElement('canvas');
            canvas.width = w;
            canvas.height = h;
            const ctx = canvas.getContext('2d');
            if (!ctx) { resolve(String(reader.result || '')); return; }
            ctx.drawImage(img, 0, 0, w, h);
            let out = '';
            try { out = canvas.toDataURL('image/webp', 0.88); } catch (_) {}
            if (!out || !out.startsWith('data:image/webp')) {
              out = canvas.toDataURL('image/jpeg', 0.88);
            }
            resolve(out);
          } catch (err) {
            reject(err);
          }
        };
        img.src = String(reader.result || '');
      };
      reader.readAsDataURL(file);
    });
  }
  async function saveBotThumbChoice(payload) {
    try {
      const res = await api('/api/bot-thumb', { method: 'POST', body: JSON.stringify(payload) });
      if (lastState) lastState.botThumbs = res.botThumbs || {};
      lastHdrAvatarSig = '';
      lastBotsRenderSig = '';
      lastHomeRenderSig = '';
      if (lastState) applyState(lastState);
      renderBots(true);
      renderHome(true);
      closeThumbPickerModal();
      toast('봇 썸네일이 변경되었습니다.');
    } catch (e) {
      toast('썸네일 변경 실패: ' + (e && e.message ? e.message : String(e)));
    }
  }
  async function openThumbPickerModal(charIndex) {
    const chars = (lastState && lastState.catalog && lastState.catalog.characters) || [];
    const c = chars.find((x) => x && x.index === charIndex) || chars[charIndex];
    if (!c) { toast('캐릭터 정보를 찾을 수 없습니다.'); return; }
    const chaId = String(c.chaId || c.index);
    thumbPickerState = { charIndex: c.index, chaId, charName: String(c.name || '') };
    const modal = document.getElementById('thumbPickerModal');
    if (!modal) return;
    modal.innerHTML =
      '<div class="thumb-picker-dialog">' +
        '<div class="scene-ctrl-head">' +
          '<div style="font-size:15px; font-weight:800; min-width:0; overflow:hidden; text-overflow:ellipsis; white-space:nowrap;">🖼️ ' + esc(c.name) + ' · 썸네일 변경</div>' +
          '<button type="button" class="pill" data-thumb-close="1">✕ 닫기</button>' +
        '</div>' +
        '<div class="scene-ctrl-body">' +
          '<div style="display:flex; gap:8px; flex-wrap:wrap;">' +
            '<button type="button" class="btn" id="thumbUploadBtn">📁 내 이미지 업로드</button>' +
            '<button type="button" class="btn sec" id="thumbResetBtn">↺ 기본 아이콘</button>' +
            '<input type="file" id="thumbUploadInp" accept="image/*" style="display:none;" />' +
          '</div>' +
          '<div id="thumbPickerBody" style="font-size:13px; color:var(--sub); padding:10px 0;">에셋 목록을 불러오는 중...</div>' +
        '</div>' +
      '</div>';
    modal.style.display = 'flex';

    try {
      const data = await api('/api/bot-thumb/assets?charIndex=' + encodeURIComponent(c.index));
      if (modal.style.display !== 'flex' || thumbPickerState.charIndex !== c.index) return;
      thumbPickerState.chaId = String(data.chaId || chaId);
      const bodyEl = document.getElementById('thumbPickerBody');
      const assets = Array.isArray(data.assets) ? data.assets : [];
      if (!bodyEl) return;
      if (!assets.length) {
        bodyEl.innerHTML = '<div style="padding:12px 0;">이 봇에 등록된 이미지 에셋이 없습니다. 위 버튼으로 직접 이미지를 업로드할 수 있습니다.</div>';
        return;
      }
      const kindLbl = { main: '기본', emotion: '감정', additional: '에셋' };
      bodyEl.innerHTML = '<div class="thumb-picker-grid">' +
        assets.map((a, idx) =>
          '<button type="button" class="thumb-asset-tile" data-thumb-asset-idx="' + idx + '">' +
            '<img loading="lazy" decoding="async" src="' + esc(a.url) + '" alt="" />' +
            '<div class="thumb-asset-name">' + esc(a.name || ('에셋 ' + (idx + 1))) + '</div>' +
            '<div class="thumb-asset-kind">' + esc(kindLbl[a.kind] || a.kind || '에셋') + '</div>' +
          '</button>'
        ).join('') +
      '</div>';
    } catch (e) {
      const bodyEl = document.getElementById('thumbPickerBody');
      if (bodyEl) {
        bodyEl.innerHTML = '<div style="color:var(--danger); padding:8px 0;">에셋을 불러오지 못했습니다: ' + esc(e && e.message ? e.message : String(e)) + '<br><span style="color:var(--sub); font-size:12px;">내 이미지 업로드나 기본 아이콘 복원은 PC 연결 없이도 사용할 수 있습니다.</span></div>';
      }
    }
  }
  const thumbModalEl = document.getElementById('thumbPickerModal');
  if (thumbModalEl) {
    thumbModalEl.addEventListener('click', async (e) => {
      if (e.target === thumbModalEl || e.target.closest('[data-thumb-close]')) {
        closeThumbPickerModal();
        return;
      }
      if (e.target.closest('#thumbUploadBtn')) {
        const inp = document.getElementById('thumbUploadInp');
        if (inp) inp.click();
        return;
      }
      if (e.target.closest('#thumbResetBtn')) {
        await saveBotThumbChoice({ chaId: thumbPickerState.chaId, charIndex: thumbPickerState.charIndex, source: 'default' });
        return;
      }
      const tile = e.target.closest('[data-thumb-asset-idx]');
      if (tile) {
        await saveBotThumbChoice({
          chaId: thumbPickerState.chaId,
          charIndex: thumbPickerState.charIndex,
          source: 'asset',
          assetIndex: Number(tile.getAttribute('data-thumb-asset-idx')),
        });
      }
    });
    thumbModalEl.addEventListener('change', async (e) => {
      const inp = e.target;
      if (!inp || inp.id !== 'thumbUploadInp' || !inp.files || !inp.files[0]) return;
      try {
        toast('이미지 처리 중...');
        const dataUri = await downscaleImageFileToDataUri(inp.files[0]);
        await saveBotThumbChoice({ chaId: thumbPickerState.chaId, charIndex: thumbPickerState.charIndex, source: 'custom', dataUri });
      } catch (err) {
        toast('이미지 업로드 실패: ' + (err && err.message ? err.message : String(err)));
      }
    });
  }

  function renderBots(force = false) {
    const listEl = document.getElementById('botList');
    const q = (document.getElementById('botSearch').value || '').trim().toLowerCase();
    const chars = (lastState && lastState.catalog && lastState.catalog.characters) || [];
    const curChar = lastState && lastState.snapshot ? lastState.snapshot.charIndex : -1;
    const curChat = lastState && lastState.snapshot ? lastState.snapshot.chatIndex : -1;
    const recentOpens = loadRecentOpens();
    const filtered = chars
      .filter((c) => !q || String(c.name).toLowerCase().includes(q))
      .slice()
      .sort((a, b) => (getEffectiveCharDate(b, recentOpens) - getEffectiveCharDate(a, recentOpens)) || (chars.indexOf(a) - chars.indexOf(b)));
    const thumbs = (lastState && lastState.botThumbs) || {};
    const sig = JSON.stringify([q, curChar, curChat, expandedBotIdx, uiPref.assetMode, thumbs, filtered.map((c) => [c.index, c.chaId || '', c.name, c.image || '', c.lastDate ?? null, c.isPcActive, (c.chats || []).map((ch) => [ch.index, ch.id || '', ch.name, ch.msgCount, ch.turnCount ?? null, ch.lastDate ?? null])])]);
    if (!force && sig === lastBotsRenderSig) return;
    lastBotsRenderSig = sig;
    if (!filtered.length) {
      listEl.innerHTML = '<div class="empty-hint"><span class="big">📚</span>표시할 봇이 없습니다.<br>PC RisuMote의 원격 브릿지가 켜져 있는지 확인하세요.</div>';
      return;
    }
    let html = '';
    for (const c of filtered) {
      const open = expandedBotIdx === c.index || (expandedBotIdx === -1 && c.index === curChar);
      const effBotDate = getEffectiveCharDate(c, recentOpens);
      const relTxt = effBotDate > 0 ? formatRelTime(effBotDate) : '';
      html += '<div class="bot-item"><div class="bot-head" data-toggle-bot="' + c.index + '">';
      html += '<div class="bot-head-main">' + botThumbHtml(c) + '<div class="bot-head-meta"><div class="bot-head-title">' + esc(c.name) + '</div>' +
        (relTxt ? '<div class="bot-head-sub">최근 · ' + esc(relTxt) + '</div>' : '') + '</div></div>';
      html += '<div style="display:flex; gap:5px; align-items:center;">';
      if (c.isPcActive) html += '<span class="badge pc">PC 활성</span>';
      html += '<span class="badge">방 ' + (c.chats ? c.chats.length : 0) + '</span></div></div>';
      if (open) {
        html += '<div class="chat-list"><div style="display:flex; gap:6px; margin-bottom:4px;">' +
          '<button class="btn sec" style="flex:1;" data-create-chat="' + c.index + '">＋ 새 채팅방 파기</button>' +
          '<button class="btn sec" style="flex-shrink:0;" data-thumb-edit="' + c.index + '">🖼️ 썸네일 변경</button>' +
          '</div>';
        for (const ch of (c.chats || [])) {
          const isCur = c.index === curChar && ch.index === curChat;
          const turnCnt = (typeof ch.turnCount === 'number') ? ch.turnCount : Math.floor(Number(ch.msgCount || 0) / 2);
          html += '<div class="chat-row' + (isCur ? ' cur' : '') + '" data-sel-char="' + c.index + '" data-sel-chat="' + ch.index + '"><span>' + esc(ch.name) + '</span><span class="chat-row-side"><span class="badge" title="U+A 완료 턴 (메시지 ' + Number(ch.msgCount || 0) + '개)">' + turnCnt + '턴</span>' + chatDelBtnHtml(c, ch) + '</span></div>';
        }
        html += '</div>';
      }
      html += '</div>';
    }
    listEl.innerHTML = html;
  }
  document.getElementById('botList').addEventListener('click', (e) => {
    const delChatBtn = e.target.closest('[data-del-chat-char]');
    if (delChatBtn) { e.stopPropagation(); deleteChatRoom(delChatBtn); return; }
    const thumbBtn = e.target.closest('[data-thumb-edit]');
    if (thumbBtn) { openThumbPickerModal(Number(thumbBtn.getAttribute('data-thumb-edit'))); return; }
    const createBtn = e.target.closest('[data-create-chat]');
    if (createBtn) { createChat(Number(createBtn.getAttribute('data-create-chat'))); return; }
    const chatRow = e.target.closest('[data-sel-char]');
    if (chatRow) { selectTarget(Number(chatRow.getAttribute('data-sel-char')), Number(chatRow.getAttribute('data-sel-chat'))); return; }
    const botHead = e.target.closest('[data-toggle-bot]');
    if (botHead) { toggleBot(Number(botHead.getAttribute('data-toggle-bot'))); }
  });
  document.getElementById('botSearch').oninput = () => renderBots(true);
  document.getElementById('refreshAllBtn').onclick = async () => {
    await api('/api/command', { method: 'POST', body: JSON.stringify({ type: 'sync_all' }) });
    toast('PC 전체 목록 동기화 중...');
    setTimeout(pollState, 900);
    setTimeout(pollState, 2300);
  };
  window.toggleBot = (idx) => { expandedBotIdx = expandedBotIdx === idx ? -2 : idx; renderBots(true); };
  window.selectTarget = async (charIndex, chatIndex) => {
    const targetChar = Number(charIndex);
    const targetChat = Number(chatIndex);
    recordRecentOpen(targetChar, targetChat);
    bookAnchorMode = 'last-user';
    bookSpreadIdx = -1;
    bookDesiredSpreadIdx = -1;
    pendingReplyTarget = null;
    clearPendingTargetSwitch();
    pendingTargetSwitch = { charIndex: targetChar, chatIndex: targetChat, at: Date.now() };
    lastChatRenderSig = '';
    lastBotOverlaySig = '';
    lastBgHtmlSig = '';
    botMenuExpanded = false;
    syncBotMenuVisibility();
    try {
      const res = await api('/api/command', { method: 'POST', body: JSON.stringify({ type: 'select_target', payload: { charIndex: targetChar, chatIndex: targetChat } }) });
      if (res && res.snapshot && Number(res.snapshot.charIndex) === targetChar && Number(res.snapshot.chatIndex) === targetChat) {
        clearPendingTargetSwitch();
        if (typeof res.snapshotVersion === 'number') knownSnapshotVer = res.snapshotVersion;
        applyState({ ...(lastState || {}), snapshot: res.snapshot, snapshotVersion: res.snapshotVersion ?? (lastState && lastState.snapshotVersion) });
        switchTab('chat');
        return;
      }
      toast('채팅방 전환 중...');
      switchTab('chat');
      [250, 650, 1300, 2200].forEach((ms) => {
        targetSwitchTimers.push(setTimeout(() => {
          if (pendingTargetSwitch) pollState();
        }, ms));
      });
    } catch (err) {
      clearPendingTargetSwitch();
      toast('채팅방 전환 실패: ' + (err && err.message ? err.message : String(err)));
    }
  };
  window.createChat = async (charIndex) => {
    const name = prompt('새 채팅방 이름 (비우면 자동 생성):', '');
    if (name === null) return;
    recordRecentOpen(charIndex, 0);
    bookAnchorMode = 'last-user';
    bookSpreadIdx = -1;
    bookDesiredSpreadIdx = -1;
    pendingReplyTarget = null;
    await api('/api/command', { method: 'POST', body: JSON.stringify({ type: 'create_chat', payload: { charIndex, name } }) });
    toast('새 방 생성 중...');
    switchTab('chat');
    setTimeout(pollState, 800);
  };


  function parseToggleSyntax(template) {
    if (!template) return [];
    const items = [];
    const lines = String(template).split('\n');
    for (const rawLine of lines) {
      const line = rawLine.replace(/\r$/, '').trim();
      if (!line || line.startsWith('//') || line.startsWith('#')) continue;
      const parts = line.split('=');
      const key = (parts[0] || '').trim();
      const value = parts[1] || '';
      const rawType = (parts[2] || '').trim();
      const typeLower = rawType.toLowerCase();
      const option = parts.slice(3).join('=');
      if (typeLower === 'group' || typeLower === 'groupend' || typeLower === 'divider') {
        const normType = typeLower === 'groupend' ? 'groupEnd' : typeLower;
        items.push({ key, value, type: normType, children: [] });
      } else if (typeLower === 'caption' && value) {
        items.push({ key, value, type: 'caption' });
      } else if (key && !key.startsWith('=') && value) {
        items.push({
          key,
          value,
          type: (typeLower === 'select' || typeLower === 'text' || typeLower === 'textarea') ? typeLower : 'check',
          options: option ? option.split(',') : [],
        });
      }
    }
    const grouped = [];
    let curGroup = null;
    for (const item of items) {
      if (item.type === 'group') {
        curGroup = { ...item, children: [] };
        grouped.push(curGroup);
      } else if (item.type === 'groupEnd') {
        curGroup = null;
      } else if (curGroup) {
        curGroup.children.push(item);
      } else {
        grouped.push(item);
      }
    }
    return grouped;
  }

  function renderToggleItemsHtml(items, vals, blockIdx) {
    let html = '';
    items.forEach((t, idx) => {
      const fullKey = 'toggle_' + t.key;
      const curVal = vals[fullKey] !== undefined ? String(vals[fullKey]) : '';
      if (t.type === 'group') {
        const gid = 'g-' + blockIdx + '-' + idx + '-' + t.value;
        const isOpen = openToggleGroups.has(gid);
        html += '<div class="tg-acc' + (isOpen ? ' open' : '') + '">';
        html += '<div class="tg-acc-head" data-acc-gid="' + esc(gid) + '"><span>' + esc(t.value) + '</span><span>' + (isOpen ? '▾' : '▸') + '</span></div>';
        html += '<div class="tg-acc-body">' + renderToggleItemsHtml(t.children || [], vals, blockIdx + '_' + idx) + '</div>';
        html += '</div>';
      } else if (t.type === 'divider') {
        html += '<div class="tg-div"></div>';
      } else if (t.type === 'caption') {
        html += '<div class="tg-cap">' + esc(t.value) + '</div>';
      } else if (t.type === 'select') {
        html += '<div class="tg-row"><span>' + esc(t.value) + '</span>';
        html += '<select class="f-inp" style="width:48%;" data-toggle-key="' + esc(t.key) + '">';
        html += '<option value=""' + (curVal === '' ? ' selected' : '') + '>(기본)</option>';
        (t.options || []).forEach((opt, oi) => {
          html += '<option value="' + oi + '"' + (curVal === String(oi) ? ' selected' : '') + '>' + esc(opt) + '</option>';
        });
        html += '</select></div>';
      } else if (t.type === 'text') {
        html += '<div class="tg-row"><span>' + esc(t.value) + '</span>';
        html += '<input class="f-inp" style="width:48%;" value="' + esc(curVal) + '" data-toggle-key="' + esc(t.key) + '" /></div>';
      } else if (t.type === 'textarea') {
        html += '<div style="display:flex; flex-direction:column; gap:4px;"><span style="font-size:12.5px;">' + esc(t.value) + '</span>';
        html += '<textarea class="f-inp" rows="2" data-toggle-key="' + esc(t.key) + '">' + esc(curVal) + '</textarea></div>';
      } else {
        const checked = curVal === '1';
        html += '<label class="tg-row" style="cursor:pointer;"><span>' + esc(t.value) + '</span>';
        html += '<input type="checkbox" style="width:19px; height:19px;" ' + (checked ? 'checked' : '') + ' data-toggle-key="' + esc(t.key) + '" /></label>';
      }
    });
    return html;
  }

  let lastToggleRenderSig = '';
  let lastToggleChatKey = '';
  let optimisticUntil = 0;
  let optimisticUseLocal = null;
  const optimisticVars = {};

  function populatePtParentSelect(defaultVal) {
    const sel = document.getElementById('ptParentPreset');
    if (!sel) return;
    const list = (routerCfg && Array.isArray(routerCfg.directPresets)) ? routerCfg.directPresets.filter((p) => p && p.id && p.id !== 'off') : [];
    const activeDp = (routerCfg && typeof routerCfg.directPresetId === 'string') ? routerCfg.directPresetId : 'bundled:leave';
    const targetVal = defaultVal !== undefined ? defaultVal : (activeDp !== 'off' ? activeDp : '');
    let opts = '<option value="">원격 프롬 연결 안 함 (PC 네이티브 · 항상 노출)</option>';
    list.forEach((p) => {
      opts += '<option value="' + esc(p.id) + '">' + esc('부모 원격 프롬: ' + p.name) + '</option>';
    });
    sel.innerHTML = opts;
    sel.value = (targetVal && list.some((p) => p.id === targetVal)) ? targetVal : '';
  }

  window.togglePresetAdder = (forceState) => {
    const el = document.getElementById('presetToggleAdder');
    const show = forceState !== undefined ? forceState : (el.style.display === 'none');
    el.style.display = show ? 'block' : 'none';
    if (show) populatePtParentSelect();
  };

  window.savePresetToggle = async () => {
    const name = document.getElementById('ptName').value.trim() || '프롬프트 프리셋';
    const syntax = document.getElementById('ptSyntax').value.trim();
    if (!syntax) return toast('커스텀 토글 텍스트를 붙여넣어 주세요.');
    if (!routerCfg) routerCfg = await api('/api/router/config');
    if (!Array.isArray(routerCfg.presetToggles)) routerCfg.presetToggles = [];
    const parentEl = document.getElementById('ptParentPreset');
    const parentPresetId = parentEl ? String(parentEl.value || '').trim() : '';
    const activeDp = (routerCfg && typeof routerCfg.directPresetId === 'string') ? routerCfg.directPresetId : 'bundled:leave';
    routerCfg.presetToggles.push({
      id: 'pt-' + Date.now(),
      name,
      enabled: !parentPresetId || parentPresetId === activeDp,
      syntax,
      ...(parentPresetId ? { parentPresetId } : {}),
    });
    routerCfg = await api('/api/router/config', { method: 'POST', body: JSON.stringify(routerCfg) });
    document.getElementById('ptName').value = '';
    document.getElementById('ptSyntax').value = '';
    togglePresetAdder(false);
    renderCustomToggles(true);
    toast(parentPresetId ? '프리셋 토글 등록됨 (선택한 원격 프롬 활성 시에만 노출)' : '프리셋 토글 등록됨');
  };

  window.deletePresetToggle = async (id) => {
    if (!confirm('등록된 프리셋 토글을 삭제할까요?')) return;
    if (!routerCfg) routerCfg = await api('/api/router/config');
    routerCfg.presetToggles = (routerCfg.presetToggles || []).filter((x) => x.id !== id);
    routerCfg = await api('/api/router/config', { method: 'POST', body: JSON.stringify(routerCfg) });
    renderCustomToggles(true);
    toast('프리셋 토글 삭제됨');
  };

  function stripBundledLeaveDecoration(rawName) {
    return String(rawName || '')
      .replace(/^🍃\s*/, '')
      .replace(/\s*\(내장 \.risup\)\s*$/, '')
      .trim();
  }

  function resolveBundledLeaveName(overrideName) {
    const direct = stripBundledLeaveDecoration(overrideName);
    if (direct) return direct;
    const dpList = (routerCfg && Array.isArray(routerCfg.directPresets)) ? routerCfg.directPresets : [];
    const dpEntry = dpList.find((p) => p && p.id === 'bundled:leave');
    const fromDirect = dpEntry ? stripBundledLeaveDecoration(dpEntry.rawName || dpEntry.name) : '';
    if (fromDirect) return fromDirect;
    const ptList = (routerCfg && Array.isArray(routerCfg.presetToggles)) ? routerCfg.presetToggles : [];
    const ptEntry = ptList.find((p) => p && (
      p.parentPresetId === 'bundled:leave'
      || p.id === 'preset-leave-r2'
      || p.id === 'preset-leave-r1.2'
      || p.id === 'preset-leave-r1.1'
    ));
    const fromToggle = ptEntry ? stripBundledLeaveDecoration(ptEntry.name) : '';
    if (fromToggle) return fromToggle;
    return 'Leave — Bianca Author Engine r5';
  }

  function syncLeavePresetBarMeta(overrideName) {
    const resolvedName = resolveBundledLeaveName(overrideName);
    const titleEl = document.getElementById('leavePresetBarTitle');
    if (titleEl) titleEl.textContent = '🍃 ' + resolvedName;
    const ptNameEl = document.getElementById('ptName');
    if (ptNameEl) ptNameEl.placeholder = '프리셋 이름 (예: ' + resolvedName + ')';
  }

  window.installBundledLeaveToggle = async () => {
    try {
      const data = await api('/api/presets/leave');
      if (!data || !data.toggleSyntax) return toast('내장 Leave 프리셋을 찾을 수 없습니다.');
      if (!routerCfg) routerCfg = await api('/api/router/config');
      if (!Array.isArray(routerCfg.presetToggles)) routerCfg.presetToggles = [];
      const activeDp = (routerCfg && typeof routerCfg.directPresetId === 'string') ? routerCfg.directPresetId : 'bundled:leave';
      const resolvedName = resolveBundledLeaveName(data.name);
      const entry = {
        id: data.id || 'preset-leave-r2',
        parentPresetId: 'bundled:leave',
        name: '🍃 ' + resolvedName,
        enabled: activeDp === 'bundled:leave',
        syntax: data.toggleSyntax,
      };
      const idx = routerCfg.presetToggles.findIndex((x) => x && (x.id === entry.id || x.id === 'preset-leave-r1.2' || x.id === 'preset-leave-r1.1' || x.parentPresetId === 'bundled:leave'));
      if (idx >= 0) routerCfg.presetToggles[idx] = entry;
      else routerCfg.presetToggles.unshift(entry);
      routerCfg = await api('/api/router/config', { method: 'POST', body: JSON.stringify(routerCfg) });
      syncLeavePresetBarMeta(resolvedName);
      renderCustomToggles(true);
      toast('🍃 ' + resolvedName + ' 프리셋 토글이 동기화되었습니다');
    } catch (e) {
      toast('Leave 토글 등록 오류: ' + (e && e.message ? e.message : '실패'));
    }
  };

  window.downloadLeavePreset = async () => {
    try {
      const res = await fetch('/api/presets/leave/download', { headers: { 'X-RisuMote-Token': token } });
      if (!res.ok) throw new Error('HTTP ' + res.status);
      const blob = await res.blob();
      const url = URL.createObjectURL(blob);
      const a = document.createElement('a');
      a.href = url;
      a.download = 'Leave_RisuAI_Preset.risup';
      document.body.appendChild(a);
      a.click();
      a.remove();
      setTimeout(() => URL.revokeObjectURL(url), 4000);
      toast('Leave_RisuAI_Preset.risup 다운로드 시작');
    } catch (e) {
      toast('다운로드 오류: ' + (e && e.message ? e.message : '실패'));
    }
  };

  window.openLeavePresetGuide = async () => {
    try {
      const res = await fetch('/api/presets/leave/guide', { headers: { 'X-RisuMote-Token': token } });
      if (!res.ok) throw new Error('HTTP ' + res.status);
      const html = await res.text();
      const blob = new Blob([html], { type: 'text/html;charset=utf-8' });
      const url = URL.createObjectURL(blob);
      window.open(url, '_blank', 'noopener');
      setTimeout(() => URL.revokeObjectURL(url), 15000);
    } catch (e) {
      toast('가이드 열기 오류: ' + (e && e.message ? e.message : '실패'));
    }
  };

  function extractToggleKeys(items) {
    const keys = [];
    for (const it of items || []) {
      if (!it) continue;
      if (it.type === 'group' && Array.isArray(it.children)) {
        keys.push(...extractToggleKeys(it.children));
      } else if (it.key && it.type !== 'divider' && it.type !== 'caption' && it.type !== 'groupEnd') {
        keys.push(String(it.key).trim());
      }
    }
    return keys;
  }

  function mergeNonEmptyToggles(...maps) {
    const out = {};
    for (const m of maps) {
      if (!m || typeof m !== 'object' || Array.isArray(m)) continue;
      for (const [rawKey, rawVal] of Object.entries(m)) {
        const k = String(rawKey || '').trim();
        if (!k || rawVal === undefined || rawVal === null) continue;
        const v = String(rawVal);
        if (v === '') continue;
        out[k] = v;
        if (!k.startsWith('toggle_')) out['toggle_' + k] = v;
      }
    }
    return out;
  }

  function renderCustomToggles(force = false) {
    const snap = (lastState && lastState.snapshot) || {};
    const modBlocks = (snap.customToggleBlocks || []).map((b) => ({ source: b.source, syntax: b.syntax, isPreset: false }));
    const modKeySet = new Set();
    for (const mb of modBlocks) {
      for (const k of extractToggleKeys(parseToggleSyntax(mb.syntax))) modKeySet.add(k);
    }
    const curDirectId = (routerCfg && routerCfg.directPresetId) || 'bundled:leave';
    const leaveBarEl = document.getElementById('leavePresetBar');
    if (leaveBarEl) leaveBarEl.style.display = curDirectId === 'bundled:leave' ? '' : 'none';
    syncLeavePresetBarMeta();
    const knownCustomToggleIds = new Set(
      ((routerCfg && routerCfg.directPresets) || [])
        .filter((dp) => dp && dp.customId)
        .map((dp) => 'pt-' + dp.customId)
    );
    const presetBlocks = ((routerCfg && routerCfg.presetToggles) || [])
      .filter((p) => {
        if (!p || p.enabled === false) return false;
        const isBundledLeaveEntry = p.id === 'preset-leave-r2' || p.id === 'preset-leave-r1.2' || p.id === 'preset-leave-r1.1';
        const parentId = p.parentPresetId || (isBundledLeaveEntry ? 'bundled:leave' : (knownCustomToggleIds.has(p.id) ? ('custom:' + p.id.slice(3)) : ''));
        if (parentId && parentId !== curDirectId) return false;
        if (parentId && modKeySet.size > 0) {
          const pKeys = extractToggleKeys(parseToggleSyntax(p.syntax));
          if (pKeys.length > 0) {
            const overlap = pKeys.filter((k) => modKeySet.has(k)).length;
            if (overlap * 2 >= pKeys.length) return false;
          }
        }
        return true;
      })
      .map((p) => ({
        id: p.id,
        source: p.name,
        syntax: p.syntax,
        isPreset: true,
        isAutoManaged: Boolean(p.id === 'preset-leave-r2' || p.id === 'preset-leave-r1.2' || p.id === 'preset-leave-r1.1' || knownCustomToggleIds.has(p.id)),
        parentPresetId: p.parentPresetId || '',
      }));
    const blocks = [...presetBlocks, ...modBlocks];

    const chatKey = (snap.charIndex ?? -1) + ':' + (snap.chatIndex ?? -1);
    if (chatKey !== lastToggleChatKey) {
      lastToggleChatKey = chatKey;
      for (const k of Object.keys(optimisticVars)) delete optimisticVars[k];
      optimisticUseLocal = null;
      optimisticUntil = 0;
      if (typeof refreshTtsCastForBotChange === 'function') refreshTtsCastForBotChange();
    }

    const now = Date.now();
    const useLocal = (now < optimisticUntil && optimisticUseLocal !== null) ? optimisticUseLocal : Boolean(snap.useLocallySetGlobalVariables);
    const presetDefaults = (routerCfg && routerCfg.presetDefaultToggleValues && typeof routerCfg.presetDefaultToggleValues === 'object') ? routerCfg.presetDefaultToggleValues : {};
    const remoteGlobals = (routerCfg && routerCfg.remoteToggleValues && typeof routerCfg.remoteToggleValues === 'object') ? routerCfg.remoteToggleValues : {};
    const baseVals = useLocal
      ? mergeNonEmptyToggles(presetDefaults, snap.globalToggleValues, remoteGlobals, snap.localToggleValues)
      : mergeNonEmptyToggles(presetDefaults, snap.globalToggleValues, remoteGlobals);
    const vals = { ...baseVals };
    if (now < optimisticUntil) {
      for (const [okKey, okVal] of Object.entries(optimisticVars)) {
        const ov = (okVal === null || okVal === undefined) ? '' : String(okVal);
        if (ov === '') {
          if (presetDefaults[okKey] !== undefined && presetDefaults[okKey] !== '') {
            vals[okKey] = String(presetDefaults[okKey]);
          } else {
            delete vals[okKey];
          }
        } else {
          vals[okKey] = ov;
        }
      }
    }
    syncLeaveHudVisibility({ ...snap, useLocallySetGlobalVariables: useLocal, localToggleValues: { ...(snap.localToggleValues || {}), ...(now < optimisticUntil ? optimisticVars : {}) } });
    const sig = JSON.stringify([snap.charIndex, snap.chatIndex, curDirectId, useLocal, vals, blocks.map((b) => (b.id || '') + ':' + b.source + ':' + b.syntax.length), Array.from(openToggleGroups)]);
    if (!force && sig === lastToggleRenderSig) return;

    const body = document.getElementById('customToggleBody');
    const activeEl = document.activeElement;
    if (!force && activeEl && body && body.contains(activeEl) && /^(SELECT|INPUT|TEXTAREA)$/i.test(activeEl.tagName)) return;
    lastToggleRenderSig = sig;

    const badge = document.getElementById('localToggleBadge');
    badge.textContent = useLocal ? '이 방 로컬' : '전역 유지';
    badge.className = 'badge' + (useLocal ? ' pc' : '');
    const chk = document.getElementById('localToggleChk');
    chk.checked = useLocal;
    chk.onchange = async () => {
      optimisticUseLocal = chk.checked;
      optimisticUntil = Date.now() + 4500;
      lastToggleRenderSig = '';
      badge.textContent = chk.checked ? '이 방 로컬' : '전역 유지';
      badge.className = 'badge' + (chk.checked ? ' pc' : '');
      await api('/api/command', { method: 'POST', body: JSON.stringify({ type: 'set_local_toggle_mode', payload: { charIndex: snap.charIndex, chatIndex: snap.chatIndex, enabled: chk.checked } }) });
      toast(chk.checked ? '이 방 로컬 토글 켜짐' : '전역 토글 모드로 전환됨');
      setTimeout(pollState, 350);
      setTimeout(pollState, 1100);
    };

    if (!blocks.length) {
      body.innerHTML = '<div style="color:var(--sub); font-size:12.5px;">표시할 토글이 없습니다. 자체 토글이 내장된 원격 프롬은 선택 시 자동 등록되며, 별도 토글은 우측 상단 <b>+ 프리셋 토글</b>로 추가할 수 있습니다.</div>';
      return;
    }
    let html = '';
    blocks.forEach((b) => {
      const parsed = parseToggleSyntax(b.syntax);
      if (!parsed.length) return;
      const blockKey = b.isPreset ? ('p:' + (b.id || b.source)) : ('m:' + b.source);
      html += '<div style="margin-bottom:10px;">';
      html += '<div style="display:flex; align-items:center; justify-content:space-between; font-size:12px; font-weight:700; color:var(--accent); margin-bottom:4px;">';
      html += '<span>' + (b.isPreset ? '📘 ' : '🌿 ') + esc(b.source) + '</span>';
      if (b.isPreset) {
        html += b.isAutoManaged
          ? '<span class="badge">원격 프롬 자동 연동</span>'
          : '<button class="act-btn" data-del-preset="' + esc(b.id) + '">삭제</button>';
      }
      html += '</div>';
      html += renderToggleItemsHtml(parsed, vals, blockKey);
      html += '</div>';
    });
    body.innerHTML = html || '<div style="color:var(--sub); font-size:12.5px;">표시할 토글 항목이 없습니다.</div>';
  }

  document.getElementById('customToggleBody').addEventListener('click', (e) => {
    const delBtn = e.target.closest('[data-del-preset]');
    if (delBtn) { deletePresetToggle(delBtn.getAttribute('data-del-preset')); return; }
    const accHead = e.target.closest('[data-acc-gid]');
    if (accHead) { toggleAccGroup(accHead.getAttribute('data-acc-gid'), accHead); }
  });
  document.getElementById('customToggleBody').addEventListener('change', (e) => {
    const el = e.target.closest('[data-toggle-key]');
    if (!el) return;
    const key = el.getAttribute('data-toggle-key');
    const val = el.type === 'checkbox' ? (el.checked ? '1' : '0') : el.value;
    setCustomToggle(key, val);
  });

  window.toggleAccGroup = (gid, headEl) => {
    const opening = !openToggleGroups.has(gid);
    if (opening) openToggleGroups.add(gid);
    else openToggleGroups.delete(gid);
    lastToggleRenderSig = '';
    const acc = headEl && headEl.closest ? headEl.closest('.tg-acc') : null;
    if (acc) {
      acc.classList.toggle('open', opening);
      const arrow = headEl.querySelector('span:last-child');
      if (arrow) arrow.textContent = opening ? '▾' : '▸';
      return;
    }
    renderCustomToggles(true);
  };

  window.setCustomToggle = async (key, value) => {
    const snap = lastState && lastState.snapshot;
    if (!snap || snap.charIndex < 0) return;
    const fullKey = String(key).startsWith('toggle_') ? String(key) : ('toggle_' + String(key));
    const curUseLocal = (Date.now() < optimisticUntil && optimisticUseLocal !== null) ? optimisticUseLocal : Boolean(snap.useLocallySetGlobalVariables);
    optimisticVars[fullKey] = String(value);
    optimisticUntil = Date.now() + 4500;
    lastToggleRenderSig = '';
    if (!curUseLocal && routerCfg) {
      if (!routerCfg.remoteToggleValues || typeof routerCfg.remoteToggleValues !== 'object') routerCfg.remoteToggleValues = {};
      if (String(value ?? '') === '') delete routerCfg.remoteToggleValues[fullKey];
      else routerCfg.remoteToggleValues[fullKey] = String(value);
    }
    await api('/api/command', {
      method: 'POST',
      body: JSON.stringify({
        type: 'set_custom_toggle',
        payload: { charIndex: snap.charIndex, chatIndex: snap.chatIndex, key, value, scope: curUseLocal ? 'local' : 'global' },
      }),
    });
    toast(curUseLocal ? '토글 반영됨 (이 방 로컬)' : '토글 반영됨 (전역 유지)');
    setTimeout(pollState, 350);
    setTimeout(pollState, 1100);
  };

  function renderChatVariables(force = false) {
    const snap = (lastState && lastState.snapshot) || {};
    const vars = (snap.chatVariables && typeof snap.chatVariables === 'object') ? snap.chatVariables : {};
    const keys = Object.keys(vars);
    const card = document.getElementById('chatVarsCard');
    const body = document.getElementById('chatVarsBody');
    if (!keys.length) {
      card.style.display = 'none';
      lastChatVarsRenderSig = '';
      return;
    }
    card.style.display = '';
    const activeEl = document.activeElement;
    if (activeEl && body.contains(activeEl)) return;
    const ctrls = new Map((Array.isArray(snap.greetingControls) ? snap.greetingControls : []).map((c) => [c.key, c.options || []]));
    const sig = JSON.stringify([snap.charIndex, snap.chatIndex, vars, snap.greetingControls || []]);
    if (!force && sig === lastChatVarsRenderSig) return;
    lastChatVarsRenderSig = sig;
    body.innerHTML = keys.map((k) => {
      const val = String(vars[k] ?? '');
      const opts = ctrls.get(k);
      if (opts && opts.length > 1) {
        const optHtml = opts.map((o) => '<option value="' + esc(o) + '"' + (String(o) === val ? ' selected' : '') + '>' + esc(o) + '</option>').join('');
        return '<div class="tg-row"><span>' + esc(k) + '</span><select class="f-inp" style="width:48%;" data-chat-var-key="' + esc(k) + '">' + optHtml + '</select></div>';
      }
      return '<div class="tg-row"><span>' + esc(k) + '</span><input class="f-inp" style="width:48%;" value="' + esc(val) + '" data-chat-var-key="' + esc(k) + '" /></div>';
    }).join('');
  }
  document.getElementById('chatVarsBody').addEventListener('change', async (e) => {
    const el = e.target.closest('[data-chat-var-key]');
    if (!el) return;
    const snap = lastState && lastState.snapshot;
    if (!snap || snap.charIndex < 0) return;
    const key = el.getAttribute('data-chat-var-key');
    await api('/api/command', { method: 'POST', body: JSON.stringify({ type: 'set_chat_var', payload: { charIndex: snap.charIndex, chatIndex: snap.chatIndex, key, value: el.value } }) });
    toast('변수 ' + key + ' 반영됨');
    setTimeout(pollState, 350);
  });

  let lastAuthorNoteChatKey = '';
  let authorNoteDirty = false;
  let charGlobalNoteDirty = false;
  let loreCache = { charKey: '', charIndex: -1, chatIndex: -1, disabledUids: [], enabledModuleUids: [], pinnedUids: [], entries: [] };
  let loreSrcFilter = 'all';
  let lastLoreFetchKey = '';
  let loreFetchInFlight = false;

  function renderAuthorNoteAndCharContext(force = false) {
    const snap = (lastState && lastState.snapshot) || {};
    const ctx = (snap.charContext && typeof snap.charContext === 'object') ? snap.charContext : {};
    const chatKey = (snap.charIndex ?? -1) + ':' + (snap.chatIndex ?? -1);
    if (chatKey !== lastAuthorNoteChatKey) {
      lastAuthorNoteChatKey = chatKey;
      authorNoteDirty = false;
      charGlobalNoteDirty = false;
    }
    const serverNote = String(ctx.note || '');
    const serverGlobalNote = String(ctx.replaceGlobalNote || '');
    const noteEl = document.getElementById('authorNoteInput');
    const noteBadge = document.getElementById('authorNoteBadge');
    if (noteEl && (force || (!authorNoteDirty && document.activeElement !== noteEl))) {
      noteEl.value = serverNote;
    }
    if (noteBadge) {
      const len = (noteEl ? noteEl.value : serverNote).length;
      noteBadge.textContent = len ? (len + '자') : '비어 있음';
    }
    const gnEl = document.getElementById('charGlobalNoteInput');
    const gnBadge = document.getElementById('charGlobalNoteBadge');
    if (gnEl && (force || (!charGlobalNoteDirty && document.activeElement !== gnEl))) {
      gnEl.value = serverGlobalNote;
    }
    if (gnBadge) {
      const len = (gnEl ? gnEl.value : serverGlobalNote).length;
      gnBadge.textContent = len ? (len + '자') : '없음';
    }
    const descBody = document.getElementById('charDescPreviewBody');
    const descBadge = document.getElementById('charDescBadge');
    if (descBody) {
      const fields = [
        { label: 'System Prompt', text: String(ctx.systemPrompt || '') },
        { label: '캐릭터 설명 (Description)', text: String(ctx.desc || '') },
        { label: '성격 (Personality)', text: String(ctx.personality || '') },
        { label: '시나리오 (Scenario)', text: String(ctx.scenario || '') },
        { label: 'Depth Prompt (depth ' + Number((ctx.depthPrompt && ctx.depthPrompt.depth) || 0) + ')', text: String((ctx.depthPrompt && ctx.depthPrompt.prompt) || '') },
        { label: '장기 기억 (Memory)', text: String(ctx.memory || '') },
      ].filter((f) => f.text.trim());
      const totalChars = fields.reduce((acc, f) => acc + f.text.length, 0);
      if (descBadge) descBadge.textContent = totalChars + '자';
      descBody.innerHTML = fields.length
        ? fields.map((f) =>
            '<div style="padding:8px 10px; border-radius:10px; border:1px solid var(--border); background:var(--bg);">' +
              '<div style="display:flex; justify-content:space-between; font-weight:700; margin-bottom:4px;"><span>' + esc(f.label) + '</span><span style="color:var(--sub);">' + f.text.length + '자</span></div>' +
              '<div style="white-space:pre-wrap; word-break:break-word; max-height:140px; overflow-y:auto; color:var(--sub); line-height:1.5;">' + esc(f.text) + '</div>' +
            '</div>'
          ).join('')
        : '<div style="color:var(--sub);">현재 봇에 기입된 캐릭터 설명 항목이 없습니다.</div>';
    }
  }

  function isClientModuleLoreEntry(e) {
    return Boolean(e && (e.isModule || e.source === 'module' || String(e.uid || '').startsWith('module:')));
  }

  async function saveLoreSelection(charKey, disabledUids, pinnedUids, enabledModuleUids) {
    const payload = { charKey, disabledUids, pinnedUids };
    if (Array.isArray(enabledModuleUids)) payload.enabledModuleUids = enabledModuleUids;
    const res = await api('/api/lorebook/selection', {
      method: 'POST',
      body: JSON.stringify(payload),
    });
    if (res) {
      loreCache.disabledUids = Array.isArray(res.disabledUids) ? res.disabledUids : [];
      if (Array.isArray(res.enabledModuleUids)) loreCache.enabledModuleUids = res.enabledModuleUids;
      loreCache.pinnedUids = Array.isArray(res.pinnedUids) ? res.pinnedUids : [];
    }
    renderLorebookList();
    renderModuleLorebookList();
  }

  function renderLoreEntryCardHtml(e, idx, opts) {
    const checked = Boolean(opts && opts.checked);
    const pinned = Boolean(opts && opts.pinned);
    const showPin = Boolean(opts && opts.showPin);
    const chkAttr = (opts && opts.chkAttr) || 'data-lore-chk';
    const pinAttr = (opts && opts.pinAttr) || 'data-lore-pin';
    const srcLabel = e.source === 'char' ? '캐릭터' : (e.source === 'local' ? '이 방' : '모듈');
    const title = e.comment || e.key || ('로어북 #' + (idx + 1));
    const trigText = e.alwaysActive ? '상시' : ('키워드: ' + (e.key || '(없음)'));
    return '<div style="padding:10px 12px; border-radius:12px; border:1px solid ' + (checked ? 'var(--border)' : 'color-mix(in srgb, var(--border) 60%, transparent)') + '; background:var(--bg); opacity:' + (checked ? '1' : '0.62') + ';">' +
      '<div style="display:flex; align-items:flex-start; justify-content:space-between; gap:8px;">' +
        '<div style="min-width:0; flex:1;">' +
          '<div style="font-size:13px; font-weight:700; word-break:break-word;">' + esc(title) + '</div>' +
          '<div style="display:flex; gap:4px; flex-wrap:wrap; margin-top:4px; align-items:center;">' +
            '<span class="badge">' + esc(srcLabel) + (e.sourceName && isClientModuleLoreEntry(e) ? ' · ' + esc(e.sourceName) : '') + '</span>' +
            '<span class="badge' + (e.alwaysActive ? ' pc' : '') + '">' + esc(trigText) + '</span>' +
            (e.decorator ? '<span class="badge">' + esc(e.decorator) + '</span>' : '') +
            '<span style="font-size:11px; color:var(--sub);">' + Number(e.charLen || 0) + '자</span>' +
          '</div>' +
        '</div>' +
        '<div style="display:flex; align-items:center; gap:6px; flex-shrink:0;">' +
          (showPin ? '<button type="button" class="pill' + (pinned ? ' active' : '') + '" style="min-height:28px; padding:0 8px; font-size:11.5px;" ' + pinAttr + '="' + esc(e.uid) + '" title="키워드가 없어도 항상 포함">' + (pinned ? '📌 고정' : '고정') + '</button>' : '') +
          '<input type="checkbox" ' + (checked ? 'checked' : '') + ' ' + chkAttr + '="' + esc(e.uid) + '" title="이 로어북 반영 여부" />' +
        '</div>' +
      '</div>' +
      '<details style="margin-top:6px;">' +
        '<summary style="cursor:pointer; font-size:11.5px; color:var(--sub);">내용 확인</summary>' +
        '<div style="margin-top:6px; padding:8px; border-radius:8px; background:var(--surface); font-size:12px; white-space:pre-wrap; word-break:break-word; max-height:180px; overflow-y:auto; line-height:1.5;">' + esc(e.content || '') + '</div>' +
      '</details>' +
    '</div>';
  }

  function renderLorebookList() {
    const listEl = document.getElementById('loreList');
    const badgeEl = document.getElementById('loreCountBadge');
    if (!listEl) return;
    if (loreSrcFilter === 'module') loreSrcFilter = 'all';
    document.querySelectorAll('#loreFilters [data-lore-src]').forEach((btn) => {
      btn.classList.toggle('active', btn.getAttribute('data-lore-src') === loreSrcFilter);
    });
    const entries = (Array.isArray(loreCache.entries) ? loreCache.entries : []).filter((e) => !isClientModuleLoreEntry(e));
    const disSet = new Set(Array.isArray(loreCache.disabledUids) ? loreCache.disabledUids : []);
    const pinSet = new Set(Array.isArray(loreCache.pinnedUids) ? loreCache.pinnedUids : []);
    const activeCount = entries.filter((e) => !disSet.has(e.uid)).length;
    if (badgeEl) badgeEl.textContent = activeCount + ' / ' + entries.length + ' 반영';

    const q = (document.getElementById('loreSearch') ? document.getElementById('loreSearch').value : '').trim().toLowerCase();
    const visible = entries.filter((e) => {
      if (loreSrcFilter !== 'all' && e.source !== loreSrcFilter) return false;
      if (!q) return true;
      return String(e.comment || '').toLowerCase().includes(q) ||
        String(e.key || '').toLowerCase().includes(q) ||
        String(e.content || '').toLowerCase().includes(q) ||
        String(e.sourceName || '').toLowerCase().includes(q);
    });
    if (!visible.length) {
      listEl.innerHTML = '<div style="font-size:12.5px; color:var(--sub); padding:6px 2px;">' +
        (entries.length ? '검색·필터 조건에 맞는 캐릭터 · 채팅 로어북이 없습니다.' : '표시할 캐릭터 · 채팅 로어북이 없습니다.') +
        '</div>';
      return;
    }
    listEl.innerHTML = visible.map((e, idx) => renderLoreEntryCardHtml(e, idx, {
      checked: !disSet.has(e.uid),
      pinned: pinSet.has(e.uid),
      showPin: !e.alwaysActive,
      chkAttr: 'data-lore-chk',
      pinAttr: 'data-lore-pin',
    })).join('');
  }

  function renderModuleLorebookList() {
    const listEl = document.getElementById('modLoreList');
    const badgeEl = document.getElementById('modLoreCountBadge');
    if (!listEl) return;
    const entries = (Array.isArray(loreCache.entries) ? loreCache.entries : []).filter((e) => isClientModuleLoreEntry(e));
    const enabledSet = new Set(Array.isArray(loreCache.enabledModuleUids) ? loreCache.enabledModuleUids : []);
    const pinSet = new Set(Array.isArray(loreCache.pinnedUids) ? loreCache.pinnedUids : []);
    const activeCount = entries.filter((e) => enabledSet.has(e.uid)).length;
    if (badgeEl) badgeEl.textContent = activeCount + ' / ' + entries.length + ' 반영';

    const q = (document.getElementById('modLoreSearch') ? document.getElementById('modLoreSearch').value : '').trim().toLowerCase();
    const visible = entries.filter((e) => {
      if (!q) return true;
      return String(e.comment || '').toLowerCase().includes(q) ||
        String(e.key || '').toLowerCase().includes(q) ||
        String(e.content || '').toLowerCase().includes(q) ||
        String(e.sourceName || '').toLowerCase().includes(q);
    });
    if (!visible.length) {
      listEl.innerHTML = '<div style="font-size:12.5px; color:var(--sub); padding:6px 2px;">' +
        (entries.length ? '검색 조건에 맞는 모듈 로어북이 없습니다.' : '표시할 모듈 로어북이 없습니다.') +
        '</div>';
      return;
    }
    listEl.innerHTML = visible.map((e, idx) => {
      const checked = enabledSet.has(e.uid);
      return renderLoreEntryCardHtml(e, idx, {
        checked,
        pinned: checked && pinSet.has(e.uid),
        showPin: checked && !e.alwaysActive,
        chkAttr: 'data-mod-lore-chk',
        pinAttr: 'data-mod-lore-pin',
      });
    }).join('');
  }

  async function loadLorebookList(force = false) {
    const snap = (lastState && lastState.snapshot) || {};
    const key = (snap.charIndex ?? -1) + ':' + (snap.chatIndex ?? -1) + ':' + ((lastState && lastState.snapshotVersion) || 0);
    if (!force && key === lastLoreFetchKey) return;
    if (loreFetchInFlight) return;
    loreFetchInFlight = true;
    try {
      const res = await api('/api/lorebook');
      lastLoreFetchKey = key;
      loreCache = {
        charKey: res.charKey || '',
        charIndex: res.charIndex,
        chatIndex: res.chatIndex,
        disabledUids: Array.isArray(res.disabledUids) ? res.disabledUids : [],
        enabledModuleUids: Array.isArray(res.enabledModuleUids) ? res.enabledModuleUids : [],
        pinnedUids: Array.isArray(res.pinnedUids) ? res.pinnedUids : [],
        entries: Array.isArray(res.entries) ? res.entries : [],
      };
      renderLorebookList();
      renderModuleLorebookList();
    } catch (_) {
    } finally {
      loreFetchInFlight = false;
    }
  }

  const authorNoteEl = document.getElementById('authorNoteInput');
  if (authorNoteEl) {
    authorNoteEl.oninput = () => {
      authorNoteDirty = true;
      const b = document.getElementById('authorNoteBadge');
      if (b) b.textContent = authorNoteEl.value.length ? (authorNoteEl.value.length + '자 (수정 중)') : '비어 있음 (수정 중)';
    };
  }
  const charGlobalNoteEl = document.getElementById('charGlobalNoteInput');
  if (charGlobalNoteEl) {
    charGlobalNoteEl.oninput = () => {
      charGlobalNoteDirty = true;
      const b = document.getElementById('charGlobalNoteBadge');
      if (b) b.textContent = charGlobalNoteEl.value.length ? (charGlobalNoteEl.value.length + '자') : '없음';
    };
  }
  const saveAuthorNoteBtn = document.getElementById('saveAuthorNoteBtn');
  if (saveAuthorNoteBtn) {
    saveAuthorNoteBtn.onclick = async () => {
      const snap = lastState && lastState.snapshot;
      if (!snap || snap.charIndex < 0) return toast('동기화된 봇이 없습니다.');
      const note = authorNoteEl ? authorNoteEl.value : '';
      await api('/api/command', {
        method: 'POST',
        body: JSON.stringify({ type: 'set_author_note', payload: { charIndex: snap.charIndex, chatIndex: snap.chatIndex, note } }),
      });
      authorNoteDirty = false;
      if (snap.charContext) snap.charContext.note = note;
      renderAuthorNoteAndCharContext(true);
      toast('작가의 노트 저장됨');
      setTimeout(pollState, 350);
    };
  }
  const resetAuthorNoteBtn = document.getElementById('resetAuthorNoteBtn');
  if (resetAuthorNoteBtn) {
    resetAuthorNoteBtn.onclick = () => {
      authorNoteDirty = false;
      renderAuthorNoteAndCharContext(true);
      toast('서버에 저장된 작가의 노트로 되돌렸습니다');
    };
  }
  const saveCharGlobalNoteBtn = document.getElementById('saveCharGlobalNoteBtn');
  if (saveCharGlobalNoteBtn) {
    saveCharGlobalNoteBtn.onclick = async () => {
      const snap = lastState && lastState.snapshot;
      if (!snap || snap.charIndex < 0) return toast('동기화된 봇이 없습니다.');
      const replaceGlobalNote = charGlobalNoteEl ? charGlobalNoteEl.value : '';
      await api('/api/command', {
        method: 'POST',
        body: JSON.stringify({ type: 'set_char_global_note', payload: { charIndex: snap.charIndex, replaceGlobalNote } }),
      });
      charGlobalNoteDirty = false;
      if (snap.charContext) snap.charContext.replaceGlobalNote = replaceGlobalNote;
      renderAuthorNoteAndCharContext(true);
      toast('봇 카드 글로벌 노트 저장됨');
      setTimeout(pollState, 350);
    };
  }
  document.getElementById('loreSearch').oninput = () => renderLorebookList();
  document.getElementById('loreRefreshBtn').onclick = () => loadLorebookList(true);
  document.getElementById('loreFilters').addEventListener('click', async (e) => {
    const srcBtn = e.target.closest('[data-lore-src]');
    if (srcBtn) {
      loreSrcFilter = srcBtn.getAttribute('data-lore-src') || 'all';
      renderLorebookList();
      return;
    }
    if (e.target.id === 'loreEnableAllBtn') {
      if (!loreCache.charKey) return;
      await saveLoreSelection(loreCache.charKey, [], loreCache.pinnedUids);
      toast('캐릭터 · 채팅 로어북 전체 반영됨 (모듈 로어북은 별도 관리)');
      return;
    }
    if (e.target.id === 'loreExcludeShownBtn') {
      if (!loreCache.charKey) return;
      const q = (document.getElementById('loreSearch').value || '').trim().toLowerCase();
      const dis = new Set(loreCache.disabledUids || []);
      for (const item of loreCache.entries || []) {
        if (isClientModuleLoreEntry(item)) continue;
        if (loreSrcFilter !== 'all' && item.source !== loreSrcFilter) continue;
        if (q && !String(item.comment || '').toLowerCase().includes(q) && !String(item.key || '').toLowerCase().includes(q) && !String(item.content || '').toLowerCase().includes(q)) continue;
        dis.add(item.uid);
      }
      await saveLoreSelection(loreCache.charKey, Array.from(dis), loreCache.pinnedUids);
      toast('표시 중인 캐릭터 · 채팅 로어북 제외됨');
    }
  });
  document.getElementById('loreList').addEventListener('change', async (e) => {
    const chk = e.target.closest('[data-lore-chk]');
    if (!chk || !loreCache.charKey) return;
    const uid = chk.getAttribute('data-lore-chk');
    const dis = new Set(loreCache.disabledUids || []);
    if (chk.checked) dis.delete(uid);
    else dis.add(uid);
    await saveLoreSelection(loreCache.charKey, Array.from(dis), loreCache.pinnedUids);
    toast(chk.checked ? '로어북 반영됨' : '로어북 제외됨');
  });
  document.getElementById('loreList').addEventListener('click', async (e) => {
    const pinBtn = e.target.closest('[data-lore-pin]');
    if (!pinBtn || !loreCache.charKey) return;
    const uid = pinBtn.getAttribute('data-lore-pin');
    const pins = new Set(loreCache.pinnedUids || []);
    const nextPinned = !pins.has(uid);
    if (nextPinned) pins.add(uid);
    else pins.delete(uid);
    await saveLoreSelection(loreCache.charKey, loreCache.disabledUids, Array.from(pins));
    toast(nextPinned ? '로어북 항상 고정됨' : '고정 해제됨');
  });
  const modLoreSearchEl = document.getElementById('modLoreSearch');
  if (modLoreSearchEl) modLoreSearchEl.oninput = () => renderModuleLorebookList();
  const modLoreRefreshBtn = document.getElementById('modLoreRefreshBtn');
  if (modLoreRefreshBtn) modLoreRefreshBtn.onclick = () => loadLorebookList(true);
  const modLoreDisableAllBtn = document.getElementById('modLoreDisableAllBtn');
  if (modLoreDisableAllBtn) {
    modLoreDisableAllBtn.onclick = async () => {
      if (!loreCache.charKey) return;
      const modUidSet = new Set((loreCache.entries || []).filter((it) => isClientModuleLoreEntry(it)).map((it) => it.uid));
      const nextPins = (loreCache.pinnedUids || []).filter((u) => !modUidSet.has(u) && !String(u).startsWith('module:'));
      await saveLoreSelection(loreCache.charKey, loreCache.disabledUids, nextPins, []);
      toast('모듈 로어북 전체 비활성화됨');
    };
  }
  const modLoreListEl = document.getElementById('modLoreList');
  if (modLoreListEl) {
    modLoreListEl.addEventListener('change', async (e) => {
      const chk = e.target.closest('[data-mod-lore-chk]');
      if (!chk || !loreCache.charKey) return;
      const uid = chk.getAttribute('data-mod-lore-chk');
      const en = new Set(loreCache.enabledModuleUids || []);
      const pins = new Set(loreCache.pinnedUids || []);
      if (chk.checked) {
        en.add(uid);
      } else {
        en.delete(uid);
        pins.delete(uid);
      }
      await saveLoreSelection(loreCache.charKey, loreCache.disabledUids, Array.from(pins), Array.from(en));
      toast(chk.checked ? '모듈 로어북 개별 반영됨' : '모듈 로어북 비활성화됨');
    });
    modLoreListEl.addEventListener('click', async (e) => {
      const pinBtn = e.target.closest('[data-mod-lore-pin]');
      if (!pinBtn || !loreCache.charKey) return;
      const uid = pinBtn.getAttribute('data-mod-lore-pin');
      const en = new Set(loreCache.enabledModuleUids || []);
      if (!en.has(uid)) return;
      const pins = new Set(loreCache.pinnedUids || []);
      const nextPinned = !pins.has(uid);
      if (nextPinned) pins.add(uid);
      else pins.delete(uid);
      await saveLoreSelection(loreCache.charKey, loreCache.disabledUids, Array.from(pins), Array.from(en));
      toast(nextPinned ? '모듈 로어북 항상 고정됨' : '고정 해제됨');
    });
  }

  function renderModules(force = false) {
    renderCustomToggles(false);
    renderChatVariables(force);
    renderAuthorNoteAndCharContext(force);
    renderChatPersistenceUI(lastState);
    loadLorebookList(false);
    loadBackendPlugins(false);
    const cat = (lastState && lastState.catalog) || {};
    const snap = (lastState && lastState.snapshot) || {};
    const chatModSet = new Set(Array.isArray(snap.chatModules) ? snap.chatModules.map(String) : []);
    const pSel = document.getElementById('personaSel');
    const personas = cat.personas || [];
    const q = (document.getElementById('modSearch').value || '').trim().toLowerCase();
    const mods = (cat.modules || []).filter((m) => !q || String(m.name).toLowerCase().includes(q) || String(m.namespace || '').toLowerCase().includes(q));
    if (cat.params && document.activeElement.tagName !== 'INPUT') {
      document.getElementById('pTemp').value = cat.params.temperature;
      document.getElementById('pCtx').value = cat.params.maxContext;
      document.getElementById('pResp').value = cat.params.maxResponse;
    }
    const modSig = JSON.stringify([q, cat.selectedPersona, snap.charIndex, snap.chatIndex, Array.from(chatModSet).sort(), personas.map((p) => [p.index, p.name]), mods.map((m) => [m.id, m.name, m.enabled, m.description, m.namespace, m.assetCount])]);
    if (!force && modSig === lastModulesRenderSig) return;
    lastModulesRenderSig = modSig;
    if (document.activeElement !== pSel) {
      pSel.innerHTML = personas.map((p) => '<option value="' + p.index + '"' + (p.index === cat.selectedPersona ? ' selected' : '') + '>' + esc(p.name) + '</option>').join('');
    }
    pSel.onchange = async () => {
      await api('/api/command', { method: 'POST', body: JSON.stringify({ type: 'select_persona', payload: { personaIndex: Number(pSel.value) } }) });
      toast('페르소나 변경됨');
    };
    const activeTotal = (cat.modules || []).filter((m) => m.enabled || chatModSet.has(String(m.id))).length;
    document.getElementById('modCount').textContent = activeTotal + ' / ' + (cat.modules || []).length;
    document.getElementById('modList').innerHTML = mods.map((m) => {
      const inChat = chatModSet.has(String(m.id));
      const metaBadges =
        (m.namespace ? '<span class="badge">' + esc(m.namespace) + '</span>' : '') +
        (m.assetCount > 0 ? '<span class="badge">🖼️ ' + m.assetCount + '</span>' : '');
      return '<div class="row">' +
        '<div style="min-width:0;">' +
          '<div style="font-size:13.5px; font-weight:600; display:flex; align-items:center; gap:5px; flex-wrap:wrap;"><span>' + esc(m.name) + '</span>' + metaBadges + '</div>' +
          (m.description ? '<div style="font-size:11.5px; color:var(--sub);">' + esc(m.description) + '</div>' : '') +
        '</div>' +
        '<div style="display:flex; align-items:center; gap:6px; flex-shrink:0;">' +
          '<button class="pill' + (inChat ? ' active' : '') + '" style="min-height:28px; padding:0 9px; font-size:11.5px;" data-chat-mod-id="' + esc(m.id) + '" data-chat-mod-on="' + (inChat ? '1' : '0') + '" title="이 채팅방 전용 활성화">이 방</button>' +
          '<input type="checkbox" style="width:20px; height:20px; flex-shrink:0;" ' + (m.enabled ? 'checked' : '') + ' data-mod-id="' + esc(m.id) + '" title="전역 모듈 활성화" />' +
        '</div>' +
      '</div>';
    }).join('') || '<div style="color:var(--sub); font-size:12.5px;">모듈 없음</div>';
  }
  document.getElementById('modList').addEventListener('click', async (e) => {
    const btn = e.target.closest('[data-chat-mod-id]');
    if (!btn) return;
    const snap = lastState && lastState.snapshot;
    if (!snap || snap.charIndex < 0) return;
    const moduleId = btn.getAttribute('data-chat-mod-id');
    const enabled = btn.getAttribute('data-chat-mod-on') !== '1';
    await api('/api/command', {
      method: 'POST',
      body: JSON.stringify({ type: 'toggle_module', payload: { scope: 'chat', charIndex: snap.charIndex, chatIndex: snap.chatIndex, moduleId, enabled } }),
    });
    toast('이 방 모듈 ' + (enabled ? '켜짐' : '꺼짐'));
    setTimeout(pollState, 350);
  });
  document.getElementById('modList').addEventListener('change', (e) => {
    const chk = e.target.closest('[data-mod-id]');
    if (chk) toggleMod(chk.getAttribute('data-mod-id'), chk.checked);
  });
  document.getElementById('modSearch').oninput = () => renderModules(true);
  window.toggleMod = async (moduleId, enabled) => {
    await api('/api/command', { method: 'POST', body: JSON.stringify({ type: 'toggle_module', payload: { scope: 'global', moduleId, enabled } }) });
    toast('전역 모듈 ' + (enabled ? '켜짐' : '꺼짐'));
    setTimeout(pollState, 350);
  };
  document.getElementById('saveParamsBtn').onclick = async () => {
    await api('/api/command', {
      method: 'POST',
      body: JSON.stringify({
        type: 'update_params',
        payload: {
          temperature: Number(document.getElementById('pTemp').value),
          maxContext: Number(document.getElementById('pCtx').value),
          maxResponse: Number(document.getElementById('pResp').value),
        },
      }),
    });
    toast('파라미터 RisuAI에 반영됨');
  };

  async function loadRouterConfig() {
    routerCfg = await api('/api/router/config');
    syncToggleBadges();
    renderRouterUI();
    if (typeof renderCustomToggles === 'function') renderCustomToggles(true);
  }
  function getProviderMeta(pid) {
    return AI_PROVIDERS.find((x) => x.id === pid) || AI_PROVIDERS.find((x) => x.id === 'custom') || AI_PROVIDERS[0];
  }
  function inferClientProviderId(explicitId, pType, url) {
    if (explicitId && AI_PROVIDERS.some((x) => x.id === explicitId)) return explicitId;
    const u = String(url || '').toLowerCase();
    if (u) {
      for (const p of AI_PROVIDERS) {
        if (!p.endpoint || p.id === 'custom') continue;
        try {
          const pu = new URL(p.endpoint);
          const bu = new URL(u);
          if (pu.host === bu.host) {
            if (p.id === 'novita-coding') continue;
            if (p.id === 'z-ai' && u.includes('/coding/')) return 'z-ai-coding';
            return p.id;
          }
        } catch (_) {}
      }
      if (u.includes('11434')) return 'ollama';
      if (u.includes('1234')) return 'lmstudio';
    }
    if (pType === 'anthropic') return 'claude';
    if (pType === 'gemini') return 'gemini';
    return 'custom';
  }
  function populateProviderSelect(selId) {
    const sel = document.getElementById(selId);
    if (!sel || sel.options.length) return;
    const main = AI_PROVIDERS.filter((p) => p.group === 'main');
    const direct = AI_PROVIDERS.filter((p) => p.group !== 'main');
    sel.innerHTML =
      '<optgroup label="주요 제공사">' +
        main.map((p) => '<option value="' + esc(p.id) + '">' + esc(p.label) + '</option>').join('') +
      '</optgroup>' +
      '<optgroup label="Direct 프로바이더 (LIB 호환)">' +
        direct.map((p) => '<option value="' + esc(p.id) + '">' + esc(p.label) + '</option>').join('') +
      '</optgroup>';
  }
  function setModelPickList(pickId, statusId, models, statusMsg) {
    const pick = document.getElementById(pickId);
    const st = document.getElementById(statusId);
    if (pick) {
      if (Array.isArray(models) && models.length) {
        pick.innerHTML = '<option value="">-- 불러온 모델 선택 (' + models.length + '개) --</option>' +
          models.map((m) => {
            const id = typeof m === 'string' ? m : m.id;
            const lbl = typeof m === 'string' ? m : (m.label && m.label !== m.id ? m.label + ' (' + m.id + ')' : m.id);
            return '<option value="' + esc(id) + '">' + esc(lbl) + '</option>';
          }).join('');
        pick.style.display = 'block';
      } else {
        pick.innerHTML = '';
        pick.style.display = 'none';
      }
    }
    if (st) st.textContent = statusMsg || '';
  }
  function getMaruEntries() {
    const maru = routerCfg && routerCfg.maru && typeof routerCfg.maru === 'object' ? routerCfg.maru : null;
    return maru && Array.isArray(maru.entries) ? maru.entries : [];
  }
  function getActiveRemoteModelInfo() {
    if (!routerCfg) return null;
    const maru = routerCfg.maru && typeof routerCfg.maru === 'object' ? routerCfg.maru : null;
    const maruEntries = getMaruEntries().filter((e) => e && e.enabled !== false);
    const activeMaruId = (routerCfg.activeProfileId && String(routerCfg.activeProfileId).startsWith('maru:'))
      ? String(routerCfg.activeProfileId)
      : (maru && maru.activeEntryId ? String(maru.activeEntryId) : '');
    if (activeMaruId) {
      const m = maruEntries.find((e) => e.id === activeMaruId);
      if (m) return { name: m.displayName || m.modelId || m.id, model: m.modelId || m.displayName || '' };
    }
    const profs = Array.isArray(routerCfg.profiles) ? routerCfg.profiles : [];
    if (routerCfg.activeProfileId) {
      const lp = profs.find((p) => p && p.id === routerCfg.activeProfileId);
      if (lp) return { name: lp.name || lp.model || lp.id, model: lp.model || lp.name || '' };
    }
    const firstCfgMaru = maruEntries.find((e) => e.hasKey || e.keylessAllowed);
    if (firstCfgMaru) return { name: firstCfgMaru.displayName || firstCfgMaru.modelId, model: firstCfgMaru.modelId || '' };
    return null;
  }
  populateProviderSelect('trProvider');

  function formatMaruPlatformLabel(entry) {
    const plat = String((entry && entry.platform) || 'direct');
    const fmt = String((entry && entry.format) || '');
    const platMap = {
      direct: 'Direct',
      responses: 'Responses',
      vertex: 'Vertex AI',
      bedrock: 'Bedrock',
      copilot: 'Copilot',
      'gemini-express': 'Vertex Express',
      novelai: 'NovelAI',
      ollama: 'Ollama',
    };
    const pTxt = platMap[plat] || plat;
    return fmt ? (pTxt + ' · ' + fmt) : pTxt;
  }

  function renderRouterUI() {
    if (!routerCfg) return;
    const profs = routerCfg.profiles || [];
    const maru = (routerCfg.maru && typeof routerCfg.maru === 'object') ? routerCfg.maru : null;
    const maruEntries = getMaruEntries();
    const enabledMaru = maruEntries.filter((e) => e && e.enabled !== false);
    const activeMaruId = (maru && maru.activeEntryId) ? String(maru.activeEntryId)
      : (routerCfg.activeProfileId && String(routerCfg.activeProfileId).startsWith('maru:') ? String(routerCfg.activeProfileId) : '');

    const badgeEl = document.getElementById('maruStatusBadge');
    if (badgeEl) {
      if (!maru) {
        badgeEl.textContent = '초기화 중';
        badgeEl.className = 'badge';
      } else if (maru.lastError) {
        badgeEl.textContent = '오류';
        badgeEl.className = 'badge err';
      } else if (maru.vaultLocked) {
        badgeEl.textContent = '🔒 금고 잠김';
        badgeEl.className = 'badge err';
      } else if (maru.loaded) {
        badgeEl.textContent = '🟢 실행 중' + (maru.version ? ' v' + maru.version : '') + ' · ' + enabledMaru.length + '개';
        badgeEl.className = 'badge ok';
      } else {
        badgeEl.textContent = '⚪ 대기';
        badgeEl.className = 'badge';
      }
    }
    const vaultBannerEl = document.getElementById('maruVaultBanner');
    if (vaultBannerEl) {
      vaultBannerEl.style.display = (maru && maru.vaultLocked) ? 'block' : 'none';
    }

    const SEP_SLOTS = [
      { key: 'memory', label: '장기기억', icon: '🧠', selId: 'auxRouteMemory', allowOtherAx: true },
      { key: 'emotion', label: '감정 이미지', icon: '🎭', selId: 'auxRouteEmotion', allowOtherAx: true },
      { key: 'translate', label: '번역기', icon: '🌐', selId: 'auxRouteTranslate', allowOtherAx: true },
      { key: 'otherAx', label: '기타', icon: '🧩', selId: 'auxRouteOtherAx', allowOtherAx: false },
    ];
    const SEP_FIELDS = [
      { key: 'temperature', label: 'Temperature', step: '0.01', placeholder: '마루 기본값 (예: 0.7)' },
      { key: 'maxTokens', label: 'Max Tokens', step: '1', placeholder: '마루 기본값 (예: 2048)' },
      { key: 'topP', label: 'Top P', step: '0.01', placeholder: '마루 기본값 (예: 1.0)' },
      { key: 'minP', label: 'Min P', step: '0.01', placeholder: '마루 기본값 (예: 0)' },
      { key: 'topK', label: 'Top K', step: '1', placeholder: '마루 기본값 (예: 40)' },
      { key: 'frequencyPenalty', label: 'Frequency Penalty', step: '0.01', placeholder: '마루 기본값 (예: 0)' },
      { key: 'presencePenalty', label: 'Presence Penalty', step: '0.01', placeholder: '마루 기본값 (예: 0)' },
      { key: 'repetitionPenalty', label: 'Repetition Penalty', step: '0.01', placeholder: '마루 기본값 (예: 1)' },
    ];
    const savedSepModels = (routerCfg.separateModels && typeof routerCfg.separateModels === 'object') ? routerCfg.separateModels : {};
    const fallbackAux = typeof routerCfg.auxProfileId === 'string' && routerCfg.auxProfileId ? routerCfg.auxProfileId : 'inherit';

    SEP_SLOTS.forEach((slot) => {
      const selEl = document.getElementById(slot.selId);
      if (!selEl) return;
      let html = '<option value="inherit">메인 모델과 동일 (기본 · inherit)</option>';
      if (slot.allowOtherAx) {
        html += '<option value="otherAx">기타 보조 모델(otherAx) 따르기</option>';
      }
      html += enabledMaru.map((m) =>
        '<option value="' + esc(m.id) + '">' + esc('[마루] ' + (m.displayName || m.entryId) + (m.modelId ? ' (' + m.modelId + ')' : '')) + '</option>'
      ).join('');
      html += profs.map((p) =>
        '<option value="' + esc(p.id) + '">' + esc('[레거시] ' + p.name + ' (' + (p.model || p.providerType) + ')') + '</option>'
      ).join('');
      selEl.innerHTML = html;
      const rawVal = typeof savedSepModels[slot.key] === 'string' && savedSepModels[slot.key]
        ? savedSepModels[slot.key]
        : (slot.key === 'otherAx' ? fallbackAux : 'inherit');
      const valid = rawVal === 'inherit'
        || (slot.allowOtherAx && rawVal === 'otherAx')
        || enabledMaru.some((m) => m.id === rawVal)
        || profs.some((p) => p && p.id === rawVal);
      selEl.value = valid ? rawVal : 'inherit';
    });

    const sepEnabledChk = document.getElementById('sepParamsEnabledChk');
    const sepBodyEl = document.getElementById('sepParamsBody');
    const sepListEl = document.getElementById('sepParamsAccordionList');
    const sepEnabled = Boolean(routerCfg.separateParametersEnabled);
    if (sepEnabledChk) sepEnabledChk.checked = sepEnabled;
    if (sepBodyEl) sepBodyEl.style.display = sepEnabled ? 'block' : 'none';
    if (sepListEl) {
      const openSlots = new Set(
        Array.from(sepListEl.querySelectorAll('details[data-sep-details][open]'))
          .map((d) => d.getAttribute('data-sep-details'))
      );
      const sepParams = (routerCfg.separateParameters && typeof routerCfg.separateParameters === 'object')
        ? routerCfg.separateParameters
        : {};
      sepListEl.innerHTML = SEP_SLOTS.map((slot) => {
        const slotVals = (sepParams[slot.key] && typeof sepParams[slot.key] === 'object') ? sepParams[slot.key] : {};
        const count = SEP_FIELDS.reduce((acc, f) => (
          slotVals[f.key] !== undefined && slotVals[f.key] !== null && slotVals[f.key] !== '' ? acc + 1 : acc
        ), 0);
        const badgeHtml = count > 0
          ? '<span class="badge ok" style="margin-left:auto; font-size:11px;">' + count + '개 지정</span>'
          : '<span class="badge" style="margin-left:auto; font-size:11px;">기본값</span>';
        const inputsHtml = SEP_FIELDS.map((f) => {
          const curVal = (slotVals[f.key] !== undefined && slotVals[f.key] !== null) ? String(slotVals[f.key]) : '';
          return '<div>' +
            '<label class="f-label" style="margin-top:0; font-size:11.5px;">' + esc(f.label) + '</label>' +
            '<input type="number" step="' + esc(f.step) + '" class="f-inp" data-sep-slot="' + esc(slot.key) + '" data-sep-field="' + esc(f.key) + '" value="' + esc(curVal) + '" placeholder="' + esc(f.placeholder) + '" style="min-height:32px; font-size:12.5px;" />' +
          '</div>';
        }).join('');
        return '<details data-sep-details="' + esc(slot.key) + '"' + (openSlots.has(slot.key) ? ' open' : '') + ' style="border:1px solid var(--border); border-radius:10px; background:var(--bg); padding:8px 10px;">' +
          '<summary style="cursor:pointer; display:flex; align-items:center; gap:6px; font-size:13px; font-weight:700; list-style:none;">' +
            '<span>' + slot.icon + ' ' + esc(slot.label) + ' <span style="font-weight:400; color:var(--sub); font-size:11.5px;">(' + esc(slot.key) + ')</span></span>' +
            badgeHtml +
          '</summary>' +
          '<div class="grid-2" style="margin-top:8px; gap:8px;">' + inputsHtml + '</div>' +
        '</details>';
      }).join('');
    }

    const maruListEl = document.getElementById('maruModelList');
    if (maruListEl) {
      if (maru && maru.lastError) {
        maruListEl.innerHTML = '<div style="padding:10px; border:1px solid var(--danger); border-radius:10px; font-size:12.5px; color:var(--danger);">⚠️ 마루 초기화 오류: ' + esc(maru.lastError) + '</div>';
      } else if (!enabledMaru.length) {
        maruListEl.innerHTML = '<div style="padding:10px; border:1px dashed var(--border); border-radius:10px; font-size:12.5px; color:var(--sub);">활성화된 마루 모델이 없습니다. 위 <b>⚙️ 마루 허브 열기</b>를 눌러 모델을 추가하거나 활성화하세요.</div>';
      } else {
        maruListEl.innerHTML = enabledMaru.map((m) => {
          const isActive = m.id === activeMaruId;
          const keyBadge = m.vaultEncrypted
            ? '🔒 금고 암호화'
            : (m.hasKey ? esc(m.keyPreview || '저장됨') : (m.keylessAllowed ? '로컬/무키' : '⚠️ 키 미설정'));
          const tags = [];
          if (m.isSpecialModel) tags.push('특수');
          if (m.isLibraDedicated) tags.push('LIBRA');
          const tagSuffix = tags.length ? (' · ' + tags.join('/')) : '';
          return '<div class="row" style="padding:9px 11px; border:1px solid ' + (isActive ? 'var(--accent)' : 'var(--border)') + '; border-radius:10px; background:var(--bg);">' +
            '<div style="min-width:0;">' +
              '<div style="font-size:13.5px; font-weight:700; overflow:hidden; text-overflow:ellipsis; white-space:nowrap;">' + (isActive ? '🟢 ' : '') + esc(m.displayName || m.modelId || m.entryId) + '</div>' +
              '<div style="font-size:11.5px; color:var(--sub); word-break:break-word;">' + esc(formatMaruPlatformLabel(m)) + (m.modelId ? ' · ' + esc(m.modelId) : '') + ' · 키: ' + keyBadge + esc(tagSuffix) + '</div>' +
            '</div>' +
            '<div style="display:flex; gap:5px; flex-shrink:0;">' +
              '<button type="button" class="btn ' + (isActive ? '' : 'sec') + '" data-act-maru="' + esc(m.id) + '">' + (isActive ? '활성' : '선택') + '</button>' +
            '</div></div>';
        }).join('');
      }
    }
    const imgCfg = (routerCfg.imageGen && typeof routerCfg.imageGen === 'object') ? routerCfg.imageGen : {};
    if (document.getElementById('imgGenSource')) {
      const srcVal = imgCfg.source === 'custom' ? 'custom' : 'pc_risu';
      const provVal = imgCfg.provider || 'novelai';
      document.getElementById('imgGenSource').value = srcVal;
      document.getElementById('imgGenProvider').value = provVal;
      document.getElementById('imgGenUrl').value = imgCfg.apiUrl || '';
      document.getElementById('imgGenKey').value = '';
      document.getElementById('imgGenKey').placeholder = imgCfg.hasKey ? ('저장됨: ' + imgCfg.keyPreview + ' (비우면 유지)') : 'NovelAI Token 또는 OpenAI API Key';
      document.getElementById('imgGenModel').value = imgCfg.model || 'nai-diffusion-4-5-full';
      document.getElementById('imgGenWidth').value = imgCfg.width || 1024;
      document.getElementById('imgGenHeight').value = imgCfg.height || 1024;
      document.getElementById('imgGenSteps').value = imgCfg.steps || 28;
      document.getElementById('imgGenScale').value = imgCfg.scale !== undefined ? imgCfg.scale : 5;
      document.getElementById('imgGenSampler').value = imgCfg.sampler || 'k_euler_ancestral';
      document.getElementById('imgGenNegBase').value = imgCfg.negativeBase || '';
      document.getElementById('imgGenComfyWorkflow').value = imgCfg.comfyWorkflowJson || '';
      document.getElementById('imgGenComfyPosId').value = imgCfg.comfyPosNodeId || '';
      document.getElementById('imgGenComfyNegId').value = imgCfg.comfyNegNodeId || '';
      document.getElementById('imgGenCustomBox').style.display = srcVal === 'custom' ? 'block' : 'none';
      document.getElementById('imgGenComfyBox').style.display = provVal === 'comfyui' ? 'block' : 'none';
    }
    if (typeof hydrateTtsConfigUI === 'function') hydrateTtsConfigUI();
    if (typeof hydrateEmbeddingConfigUI === 'function') hydrateEmbeddingConfigUI();
    const tr = routerCfg.translator || {};
    const trPid = inferClientProviderId(tr.provider, tr.providerType, tr.baseUrl);
    const trSel = document.getElementById('trProfileSel');
    if (trSel) {
      const opts = ['<option value="active">활성 마루 모델 공용 사용 (기본)</option>'];
      enabledMaru.forEach((m) => {
        if (!m || !m.id) return;
        opts.push('<option value="' + esc(m.id) + '">' + esc('[마루] ' + (m.displayName || m.entryId) + (m.modelId ? ' (' + m.modelId + ')' : '')) + '</option>');
      });
      profs.forEach((p) => {
        if (!p || !p.id) return;
        opts.push('<option value="' + esc('profile:' + p.id) + '">' + esc('저장된 프로필: ' + (p.name || p.id) + ' (' + (p.model || p.providerType || '') + ')') + '</option>');
      });
      opts.push('<option value="custom">전용 번역 모델 직접 설정 (별도 프로바이더 · API 키 · 모델 ID)</option>');
      trSel.innerHTML = opts.join('');
      const savedPid = typeof tr.profileId === 'string' ? tr.profileId.trim() : '';
      if (savedPid === 'custom' || (!savedPid && !tr.useActiveProfile)) {
        trSel.value = 'custom';
      } else if (savedPid.startsWith('maru:') && enabledMaru.some((m) => m.id === savedPid)) {
        trSel.value = savedPid;
      } else if (savedPid && savedPid !== 'active' && profs.some((p) => p && p.id === savedPid)) {
        trSel.value = 'profile:' + savedPid;
      } else {
        trSel.value = 'active';
      }
    }
    document.getElementById('trAutoOut').checked = Boolean(tr.autoTranslateOutput);
    document.getElementById('trAutoIn').checked = Boolean(tr.autoTranslateInput);
    document.getElementById('trProvider').value = trPid;
    document.getElementById('trType').value = tr.providerType || 'gemini';
    document.getElementById('trUrl').value = tr.baseUrl || '';
    document.getElementById('trKey').value = '';
    document.getElementById('trKey').placeholder = tr.hasKey ? ('저장됨: ' + tr.keyPreview) : 'API 키 입력';
    document.getElementById('trModel').value = tr.model || 'gemini-2.5-flash';
    document.getElementById('trPrompt').value = tr.prompt || '';
    const trMeta = getProviderMeta(trPid);
    if (trMeta && Array.isArray(trMeta.builtinModels) && trMeta.builtinModels.length) {
      setModelPickList('trModelPick', 'trModelStatus', trMeta.builtinModels, trMeta.label + ' 내장 모델 ' + trMeta.builtinModels.length + '개');
    } else {
      setModelPickList('trModelPick', 'trModelStatus', [], '');
    }
    if (typeof syncTranslatorModeUI === 'function') syncTranslatorModeUI();
    const dpSel = document.getElementById('directPresetSel');
    const dpDel = document.getElementById('directPresetDelBtn');
    const dpHint = document.getElementById('directPresetHint');
    if (dpSel) {
      const list = Array.isArray(routerCfg.directPresets) ? routerCfg.directPresets : [
        { id: 'off', name: '사용 안 함 (기본 간이 프롬프트)', templateCount: 0 }
      ];
      const activeDp = typeof routerCfg.directPresetId === 'string' ? routerCfg.directPresetId : 'bundled:leave';
      dpSel.innerHTML = list.map((p) => {
        const suffix = p.templateCount ? (' · ' + p.templateCount + '블록') : '';
        return '<option value="' + esc(p.id) + '">' + esc(p.name + suffix) + '</option>';
      }).join('');
      dpSel.value = list.some((p) => p.id === activeDp) ? activeDp : (list[1] ? list[1].id : 'off');
      if (dpDel) dpDel.style.display = dpSel.value.startsWith('custom:') ? '' : 'none';
      if (dpHint) {
        dpHint.innerHTML = dpSel.value === 'off'
          ? '<code>원격 라우팅</code>에서는 <b>다른 RisuAI 플러그인은 동작하지 않습니다</b>. 현재 원격 직접 요청(원격채팅·원격리롤)에 최소 시스템 프롬프트만 전송합니다. RisuAI 프리셋을 입히려면 목록에서 프리셋을 선택하거나 업로드하세요.'
          : '자체 토글이 내장된 프리셋(Leave 등)을 원격 프롬으로 선택하면 <b>[🧩 모듈/설정]</b>의 프리셋 토글이 자동으로 등록·활성화되며, 다른 원격 프롬으로 바꾸면 이전 프롬 토글은 자동으로 숨김·비활성화됩니다. <b>원격 직접 요청(원격채팅 · 원격리롤)</b>에 이 프리셋과 토글이 실시간 CBS로 반영됩니다.';
      }
    }
    syncLeavePresetBarMeta();
    const adderEl = document.getElementById('presetToggleAdder');
    if (adderEl && adderEl.style.display !== 'none') populatePtParentSelect();
    const histModeEl = document.getElementById('directHistoryModeSel');
    if (histModeEl) {
      histModeEl.value = routerCfg.directHistoryMode || 'chunked';
    }
    const pipeModeEl = document.getElementById('directPipelineModeSel');
    const guardsOn = routerCfg.directGuardsEnabled !== false;
    if (pipeModeEl) {
      pipeModeEl.value = routerCfg.directPipelineMode || 'single';
      pipeModeEl.disabled = !guardsOn;
      pipeModeEl.style.opacity = guardsOn ? '' : '0.55';
      pipeModeEl.title = guardsOn ? '' : '자체 보정 가드가 꺼져 있어 단일 패스로 동작합니다';
    }
    const guardsChk = document.getElementById('directGuardsEnabledChk');
    if (guardsChk) {
      guardsChk.checked = guardsOn;
    }
  }
  const directHistoryModeSelEl = document.getElementById('directHistoryModeSel');
  if (directHistoryModeSelEl) {
    directHistoryModeSelEl.onchange = async () => {
      try {
        routerCfg = await api('/api/router/config', {
          method: 'POST',
          body: JSON.stringify({ directHistoryMode: directHistoryModeSelEl.value }),
        });
        renderRouterUI();
        toast('원격 히스토리 창 모드 변경됨');
      } catch (e) {
        toast('설정 저장 실패: ' + (e && e.message ? e.message : '오류'));
      }
    };
  }
  const directPipelineModeSelEl = document.getElementById('directPipelineModeSel');
  if (directPipelineModeSelEl) {
    directPipelineModeSelEl.onchange = async () => {
      try {
        routerCfg = await api('/api/router/config', {
          method: 'POST',
          body: JSON.stringify({ directPipelineMode: directPipelineModeSelEl.value }),
        });
        renderRouterUI();
        toast('원격 생성 파이프라인 모드 변경됨');
      } catch (e) {
        toast('설정 저장 실패: ' + (e && e.message ? e.message : '오류'));
      }
    };
  }
  const directGuardsEnabledChk = document.getElementById('directGuardsEnabledChk');
  if (directGuardsEnabledChk) {
    directGuardsEnabledChk.onchange = async () => {
      const want = Boolean(directGuardsEnabledChk.checked);
      try {
        routerCfg = await api('/api/router/config', {
          method: 'POST',
          body: JSON.stringify({ directGuardsEnabled: want }),
        });
        renderRouterUI();
        toast(routerCfg.directGuardsEnabled !== false
          ? '🛡️ RisuMote 자체 보정 가드 켜짐'
          : '🧪 자체 보정 가드 꺼짐 (RisuAI 순정 테스트 모드)');
      } catch (e) {
        directGuardsEnabledChk.checked = !want;
        toast('설정 저장 실패: ' + (e && e.message ? e.message : '오류'));
      }
    };
  }
  const directPresetSelEl = document.getElementById('directPresetSel');
  if (directPresetSelEl) {
    directPresetSelEl.onchange = async () => {
      try {
        routerCfg = await api('/api/presets/direct', {
          method: 'POST',
          body: JSON.stringify({ directPresetId: directPresetSelEl.value }),
        });
        renderRouterUI();
        renderCustomToggles(true);
        toast('원격 직접 요청 프리셋 변경됨');
      } catch (e) {
        toast('프리셋 변경 실패: ' + (e && e.message ? e.message : '오류'));
      }
    };
  }
  const directPresetUploadBtnEl = document.getElementById('directPresetUploadBtn');
  const directPresetFileEl = document.getElementById('directPresetFile');
  if (directPresetUploadBtnEl && directPresetFileEl) {
    directPresetUploadBtnEl.onclick = () => directPresetFileEl.click();
    directPresetFileEl.onchange = async () => {
      const f = directPresetFileEl.files && directPresetFileEl.files[0];
      if (!f) return;
      try {
        const buf = new Uint8Array(await f.arrayBuffer());
        let bin = '';
        const chunk = 0x8000;
        for (let i = 0; i < buf.length; i += chunk) {
          bin += String.fromCharCode.apply(null, buf.subarray(i, i + chunk));
        }
        const res = await api('/api/presets/custom', {
          method: 'POST',
          body: JSON.stringify({ filename: f.name, dataBase64: btoa(bin), registerToggle: true }),
        });
        if (res && res.config) routerCfg = res.config;
        renderRouterUI();
        renderCustomToggles(true);
        toast('프리셋 업로드 및 적용 완료: ' + ((res && res.preset && res.preset.name) || f.name));
      } catch (e) {
        toast('프리셋 업로드 실패: ' + (e && e.message ? e.message : '오류'));
      } finally {
        directPresetFileEl.value = '';
      }
    };
  }
  const directPresetDelBtnEl = document.getElementById('directPresetDelBtn');
  if (directPresetDelBtnEl) {
    directPresetDelBtnEl.onclick = async () => {
      const curId = directPresetSelEl ? directPresetSelEl.value : '';
      if (!curId.startsWith('custom:')) return;
      if (!confirm('선택한 커스텀 프리셋을 삭제할까요?')) return;
      try {
        const res = await api('/api/presets/custom/' + encodeURIComponent(curId.slice(7)), { method: 'DELETE' });
        if (res && res.config) routerCfg = res.config;
        renderRouterUI();
        renderCustomToggles(true);
        toast('커스텀 프리셋 삭제됨');
      } catch (e) {
        toast('삭제 실패: ' + (e && e.message ? e.message : '오류'));
      }
    };
  }
  const maruModelListEl = document.getElementById('maruModelList');
  if (maruModelListEl) {
    maruModelListEl.addEventListener('click', (e) => {
      const actBtn = e.target.closest('[data-act-maru]');
      if (actBtn) {
        void activateMaruModel(actBtn.getAttribute('data-act-maru'));
      }
    });
  }
  const maruOpenHubBtnEl = document.getElementById('maruOpenHubBtn');
  if (maruOpenHubBtnEl) {
    maruOpenHubBtnEl.onclick = () => {
      if (typeof openPluginGuiModal === 'function') {
        void openPluginGuiModal('maru-provider-hub', 'maru-provider-hub-setting', {
          view: 'gui',
          displayName: '마루 프로바이더 허브',
        });
      }
    };
  }
  const openMaruLive = () => {
    if (typeof openPluginGuiModal === 'function') {
      void openPluginGuiModal('maru-provider-hub', 'maru-provider-hub-setting', {
        view: 'live',
        displayName: '마루 프로바이더 허브',
      });
    }
  };
  const maruOpenLiveBtnEl = document.getElementById('maruOpenLiveBtn');
  if (maruOpenLiveBtnEl) maruOpenLiveBtnEl.onclick = openMaruLive;
  const maruVaultUnlockBtnEl = document.getElementById('maruVaultUnlockBtn');
  if (maruVaultUnlockBtnEl) maruVaultUnlockBtnEl.onclick = openMaruLive;
  const maruSyncBtnEl = document.getElementById('maruSyncBtn');
  if (maruSyncBtnEl) {
    maruSyncBtnEl.onclick = async () => {
      maruSyncBtnEl.disabled = true;
      try {
        const res = await api('/api/maru/sync', { method: 'POST' });
        if (res && res.config) routerCfg = res.config;
        else if (res && res.maru && routerCfg) routerCfg.maru = res.maru;
        renderRouterUI();
        renderHome(true);
        toast('마루 프로바이더 허브 동기화 완료');
      } catch (e) {
        toast('마루 동기화 실패: ' + (e && e.message ? e.message : '오류'));
      } finally {
        maruSyncBtnEl.disabled = false;
      }
    };
  }

  function getSelectedTranslatorTargetProfile() {
    const selEl = document.getElementById('trProfileSel');
    const val = selEl ? selEl.value : 'active';
    const maruEntries = getMaruEntries().filter((e) => e && e.enabled !== false);
    const profs = (routerCfg && Array.isArray(routerCfg.profiles)) ? routerCfg.profiles : [];
    if (val === 'custom') return null;
    if (val.startsWith('maru:')) {
      const m = maruEntries.find((e) => e.id === val);
      return m ? { name: m.displayName || m.entryId, model: m.modelId || '' } : null;
    }
    if (val.startsWith('profile:')) {
      const pid = val.slice(8);
      return profs.find((p) => p && p.id === pid) || null;
    }
    return getActiveRemoteModelInfo();
  }

  function syncTranslatorModeUI() {
    const selEl = document.getElementById('trProfileSel');
    const customBox = document.getElementById('trCustomBox');
    const hintEl = document.getElementById('trActiveModelHint');
    const customModelInp = document.getElementById('trModel');
    const customProvSel = document.getElementById('trProvider');
    const val = selEl ? selEl.value : 'active';
    const isCustom = val === 'custom';
    if (customBox) customBox.style.display = isCustom ? 'block' : 'none';

    if (isCustom) {
      const cm = (customModelInp && customModelInp.value.trim()) || 'gemini-2.5-flash';
      const cp = (customProvSel && customProvSel.value) || '';
      if (hintEl) hintEl.textContent = '현재 적용: 전용 번역 설정 · ' + (cp ? cp + ' · ' : '') + cm;
      return;
    }

    const targetProf = getSelectedTranslatorTargetProfile();
    if (hintEl) {
      if (!targetProf) {
        hintEl.textContent = '현재 적용: 활성 마루 모델 없음 (마루 허브에서 모델을 설정하거나 전용 설정을 선택하세요)';
      } else {
        const effModel = targetProf.model || targetProf.providerType || '-';
        hintEl.textContent = '현재 적용: ' + (targetProf.name || targetProf.id) + ' · ' + effModel;
      }
    }
  }

  const trProfileSelEl = document.getElementById('trProfileSel');
  if (trProfileSelEl) trProfileSelEl.onchange = () => syncTranslatorModeUI();
  const trModelInpEl = document.getElementById('trModel');
  if (trModelInpEl) trModelInpEl.oninput = () => syncTranslatorModeUI();
  window.activateMaruModel = async (id) => {
    routerCfg = await api('/api/router/config', { method: 'POST', body: JSON.stringify({ activeProfileId: id }) });
    renderRouterUI();
    renderHome(true);
    toast('활성 마루 모델 전환됨');
  };
  document.getElementById('trProvider').onchange = (e) => {
    const meta = getProviderMeta(e.target.value);
    if (!meta) return;
    document.getElementById('trType').value = meta.providerType || 'openai_compat';
    if (meta.id !== 'custom') document.getElementById('trUrl').value = meta.endpoint || '';
    if (meta.defaultModel && !document.getElementById('trModel').value.trim()) document.getElementById('trModel').value = meta.defaultModel;
    if (Array.isArray(meta.builtinModels) && meta.builtinModels.length) {
      setModelPickList('trModelPick', 'trModelStatus', meta.builtinModels, meta.label + ' 기본 제공 모델 ' + meta.builtinModels.length + '개');
    } else {
      setModelPickList('trModelPick', 'trModelStatus', [], '');
    }
  };
  document.getElementById('trModelPick').onchange = (e) => {
    const val = e.target.value;
    if (!val) return;
    document.getElementById('trModel').value = val;
    toast('번역 모델 선택됨: ' + val);
  };
  document.getElementById('trLoadModelsBtn').onclick = async () => {
    const btn = document.getElementById('trLoadModelsBtn');
    const st = document.getElementById('trModelStatus');
    btn.disabled = true;
    if (st) st.textContent = '모델 목록을 불러오는 중...';
    try {
      const r = await api('/api/router/models', {
        method: 'POST',
        body: JSON.stringify({
          provider: document.getElementById('trProvider').value,
          providerType: document.getElementById('trType').value,
          baseUrl: document.getElementById('trUrl').value.trim(),
          apiKey: document.getElementById('trKey').value.trim(),
          target: 'translator',
        }),
      });
      const models = r.models || [];
      setModelPickList('trModelPick', 'trModelStatus', models, models.length + '개 모델을 불러왔습니다.');
      toast(models.length + '개 모델 불러옴');
    } catch (e) {
      if (st) st.textContent = '⚠️ ' + (e && e.message ? e.message : '불러오기 실패');
      toast('모델 불러오기 실패: ' + (e && e.message ? e.message : '오류'));
    } finally {
      btn.disabled = false;
    }
  };
  const collectSeparateModelsPayload = () => ({
    memory: document.getElementById('auxRouteMemory')?.value || 'inherit',
    emotion: document.getElementById('auxRouteEmotion')?.value || 'inherit',
    translate: document.getElementById('auxRouteTranslate')?.value || 'inherit',
    otherAx: document.getElementById('auxRouteOtherAx')?.value || 'inherit',
  });
  ['auxRouteMemory', 'auxRouteEmotion', 'auxRouteTranslate', 'auxRouteOtherAx'].forEach((id) => {
    const el = document.getElementById(id);
    if (!el) return;
    el.onchange = async () => {
      try {
        const separateModels = collectSeparateModelsPayload();
        routerCfg = await api('/api/router/config', {
          method: 'POST',
          body: JSON.stringify({ separateModels, auxProfileId: separateModels.otherAx }),
        });
        renderRouterUI();
        toast('보조 모델 루트 변경됨');
      } catch (e) {
        toast('보조 모델 저장 실패: ' + (e && e.message ? e.message : '오류'));
      }
    };
  });
  const sepParamsEnabledChkEl = document.getElementById('sepParamsEnabledChk');
  if (sepParamsEnabledChkEl) {
    sepParamsEnabledChkEl.onchange = async () => {
      const enabled = Boolean(sepParamsEnabledChkEl.checked);
      try {
        routerCfg = await api('/api/router/config', {
          method: 'POST',
          body: JSON.stringify({ separateParametersEnabled: enabled }),
        });
        renderRouterUI();
        toast(enabled ? '🎛️ 파라미터 분리 활성화됨' : '파라미터 분리 비활성화됨');
      } catch (e) {
        sepParamsEnabledChkEl.checked = !enabled;
        toast('설정 저장 실패: ' + (e && e.message ? e.message : '오류'));
      }
    };
  }
  const saveSepParamsBtnEl = document.getElementById('saveSepParamsBtn');
  if (saveSepParamsBtnEl) {
    saveSepParamsBtnEl.onclick = async () => {
      const payload = { memory: {}, emotion: {}, translate: {}, otherAx: {} };
      document.querySelectorAll('[data-sep-slot][data-sep-field]').forEach((inp) => {
        const slot = inp.getAttribute('data-sep-slot');
        const field = inp.getAttribute('data-sep-field');
        if (!slot || !field || !payload[slot]) return;
        const raw = String(inp.value || '').trim();
        if (!raw) {
          payload[slot][field] = null;
          return;
        }
        const num = Number(raw);
        payload[slot][field] = Number.isFinite(num) ? num : null;
      });
      try {
        routerCfg = await api('/api/router/config', {
          method: 'POST',
          body: JSON.stringify({
            separateParametersEnabled: Boolean(document.getElementById('sepParamsEnabledChk')?.checked),
            separateParameters: payload,
          }),
        });
        renderRouterUI();
        toast('💾 파라미터 분리 설정 저장됨');
      } catch (e) {
        toast('파라미터 저장 실패: ' + (e && e.message ? e.message : '오류'));
      }
    };
  }
  const imgGenSourceEl = document.getElementById('imgGenSource');
  const imgGenProvEl = document.getElementById('imgGenProvider');
  if (imgGenSourceEl) {
    imgGenSourceEl.onchange = () => {
      document.getElementById('imgGenCustomBox').style.display = imgGenSourceEl.value === 'custom' ? 'block' : 'none';
    };
  }
  if (imgGenProvEl) {
    imgGenProvEl.onchange = () => {
      document.getElementById('imgGenComfyBox').style.display = imgGenProvEl.value === 'comfyui' ? 'block' : 'none';
    };
  }
  const saveImgGenBtnEl = document.getElementById('saveImgGenBtn');
  if (saveImgGenBtnEl) {
    saveImgGenBtnEl.onclick = async () => {
      const payload = {
        source: document.getElementById('imgGenSource').value,
        provider: document.getElementById('imgGenProvider').value,
        apiUrl: document.getElementById('imgGenUrl').value.trim(),
        apiKey: document.getElementById('imgGenKey').value.trim(),
        model: document.getElementById('imgGenModel').value.trim(),
        width: Number(document.getElementById('imgGenWidth').value) || 1024,
        height: Number(document.getElementById('imgGenHeight').value) || 1024,
        steps: Number(document.getElementById('imgGenSteps').value) || 28,
        scale: Number(document.getElementById('imgGenScale').value) || 5,
        sampler: document.getElementById('imgGenSampler').value.trim(),
        negativeBase: document.getElementById('imgGenNegBase').value,
        comfyWorkflowJson: document.getElementById('imgGenComfyWorkflow').value,
        comfyPosNodeId: document.getElementById('imgGenComfyPosId').value.trim(),
        comfyNegNodeId: document.getElementById('imgGenComfyNegId').value.trim(),
      };
      routerCfg = await api('/api/router/config', { method: 'POST', body: JSON.stringify({ imageGen: payload }) });
      renderRouterUI();
      toast('삽화 프로바이더 설정 저장됨');
    };
  }

