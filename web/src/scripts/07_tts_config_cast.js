// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
  // ---------- TTS Config & Cast Management UI ----------
  const TTS_VOICE_GROUPS_CLIENT = __RS_TTS_VOICE_GROUPS__;
  const TTS_BUILTIN_VOICE_REFS_CLIENT = __RS_TTS_BUILTIN_VOICE_REFERENCES__;
  const TTS_TONE_TAG_PRESETS_CLIENT = __RS_TTS_TONE_TAG_PRESETS__;
  const TTS_SPEECH_MODEL_SPECS_CLIENT = __RS_TTS_SPEECH_MODEL_SPECS__;
  let ttsLiveVoices = { fish: [], openai: [], qwen: [] };
  let activeVpTab = 'fish';

  function normalizeClientVoiceGroup(g, fallback = 'fish') {
    if (g === 'fish' || g === 'openai' || g === 'qwen') return g;
    if (g === 'openai_qwen') return 'openai';
    return fallback;
  }

  function voiceGroupDisplayName(g) {
    if (g === 'fish') return 'Fish';
    if (g === 'openai') return 'OpenAI';
    if (g === 'qwen') return 'Qwen3-TTS';
    return String(g || 'Fish');
  }

  function getSavedVoiceProfiles() {
    const vp = (routerCfg && routerCfg.tts && routerCfg.tts.voiceProfiles) || {};
    return {
      fish: Array.isArray(vp.fish) ? vp.fish : [],
      openai: Array.isArray(vp.openai) ? vp.openai : [],
      qwen: Array.isArray(vp.qwen) ? vp.qwen : [],
    };
  }

  function getActiveTtsGroup() {
    const provEl = document.getElementById('ttsProviderSel');
    const prov = (provEl && provEl.value) || (routerCfg && routerCfg.tts && routerCfg.tts.provider) || 'fish_local';
    if (prov === 'fish_local' || prov === 'fish_cloud') return 'fish';
    return prov === 'openai_compat_cloud' ? 'openai' : 'qwen';
  }

  function inferClientVoiceGroup(voiceId, preferredGroup) {
    if (preferredGroup === 'fish' || preferredGroup === 'openai' || preferredGroup === 'qwen') return preferredGroup;
    const id = String(voiceId || '').trim();
    const saved = getSavedVoiceProfiles();
    if (id) {
      if (saved.fish.some((v) => v.id === id)) return 'fish';
      if (saved.openai.some((v) => v.id === id)) return 'openai';
      if (saved.qwen.some((v) => v.id === id)) return 'qwen';
      if ((ttsLiveVoices.fish || []).some((v) => v.id === id)) return 'fish';
      if ((ttsLiveVoices.openai || []).some((v) => v.id === id)) return 'openai';
      if ((ttsLiveVoices.qwen || []).some((v) => v.id === id)) return 'qwen';
      if ((TTS_BUILTIN_VOICE_REFS_CLIENT.openai || []).some((v) => v.id.toLowerCase() === id.toLowerCase())) return 'openai';
      if ((TTS_BUILTIN_VOICE_REFS_CLIENT.qwen || []).some((v) => v.id.toLowerCase() === id.toLowerCase())) return 'qwen';
    }
    return getActiveTtsGroup();
  }

  function getTtsVoiceOptionsForGroup(group) {
    const grp = normalizeClientVoiceGroup(group, 'fish');
    const out = [];
    const seen = new Set();
    const pushItem = (id, label, badge) => {
      const cleanId = String(id || '').trim();
      if (!cleanId || seen.has(cleanId)) return;
      seen.add(cleanId);
      const rawLabel = String(label || cleanId).trim();
      const base = rawLabel === cleanId ? cleanId : (rawLabel + ' (' + cleanId + ')');
      out.push({ id: cleanId, label: (badge ? badge + ' ' : '') + base });
    };
    const saved = getSavedVoiceProfiles()[grp] || [];
    for (const v of saved) pushItem(v.id, v.label, '★');
    const live = ttsLiveVoices[grp] || [];
    for (const v of live) pushItem(v.id, v.label || v.id, '🌐');
    const builtin = TTS_BUILTIN_VOICE_REFS_CLIENT[grp] || [];
    for (const v of builtin) pushItem(v.id, v.label || v.id, '');
    return out;
  }

  function buildVoiceGroupOptionsHtml(selectedGroup) {
    const grp = normalizeClientVoiceGroup(selectedGroup, 'fish');
    return TTS_VOICE_GROUPS_CLIENT.map((g) =>
      '<option value="' + esc(g.id) + '"' + (g.id === grp ? ' selected' : '') + '>' + esc(g.label) + '</option>'
    ).join('');
  }

  function buildVoiceRefOptionsHtml(group, currentVoiceId, emptyLabel) {
    const cur = String(currentVoiceId || '').trim();
    const items = getTtsVoiceOptionsForGroup(group);
    let matched = false;
    const opts = ['<option value="">' + esc(emptyLabel || '-- 기본 / 선택 안 함 --') + '</option>'];
    for (const item of items) {
      const isSel = Boolean(cur && item.id === cur);
      if (isSel) matched = true;
      opts.push('<option value="' + esc(item.id) + '"' + (isSel ? ' selected' : '') + '>' + esc(item.label) + '</option>');
    }
    const isCustom = Boolean(cur && !matched);
    opts.push('<option value="__custom__"' + (isCustom ? ' selected' : '') + '>✏️ 직접 입력...</option>');
    return opts.join('');
  }

  function buildToneTagOptionsHtml(currentTag, emptyLabel) {
    const cur = String(currentTag || '').trim();
    const emotions = TTS_TONE_TAG_PRESETS_CLIENT.filter((t) => t.category === 'emotion');
    const delivery = TTS_TONE_TAG_PRESETS_CLIENT.filter((t) => t.category !== 'emotion');
    let matched = !cur;
    const renderOpt = (t) => {
      const isSel = Boolean(cur && t.value.toLowerCase() === cur.toLowerCase());
      if (isSel) matched = true;
      return '<option value="' + esc(t.value) + '"' + (isSel ? ' selected' : '') + '>' + esc(t.label) + '</option>';
    };
    return '<option value="">' + esc(emptyLabel || '-- 톤 태그 없음 (기본) --') + '</option>' +
      '<optgroup label="감정 (Emotions)">' + emotions.map(renderOpt).join('') + '</optgroup>' +
      '<optgroup label="발성 · 속마음 (Delivery)">' + delivery.map(renderOpt).join('') + '</optgroup>' +
      '<option value="__custom__"' + (!matched && cur ? ' selected' : '') + '>✏️ 직접 입력...</option>';
  }

  function syncVoiceDatalistOptions() {
    const dl = document.getElementById('ttsVoiceDatalist');
    if (!dl) return;
    const all = [
      ...getTtsVoiceOptionsForGroup('fish'),
      ...getTtsVoiceOptionsForGroup('openai'),
      ...getTtsVoiceOptionsForGroup('qwen'),
    ];
    const seen = new Set();
    const opts = [];
    for (const item of all) {
      if (seen.has(item.id)) continue;
      seen.add(item.id);
      opts.push('<option value="' + esc(item.id) + '" label="' + esc(item.label) + '"></option>');
    }
    dl.innerHTML = opts.join('');
  }

  function syncToneTagControl(selEl, inpEl, val, emptyLabel) {
    if (!selEl || !inpEl) return;
    const v = String(val !== undefined ? val : inpEl.value || '').trim();
    inpEl.value = v;
    selEl.innerHTML = buildToneTagOptionsHtml(v, emptyLabel);
    const isCustom = selEl.value === '__custom__';
    inpEl.style.display = isCustom ? 'block' : 'none';
  }

  function bindToneTagPair(selId, inpId, emptyLabel) {
    const selEl = document.getElementById(selId);
    const inpEl = document.getElementById(inpId);
    if (!selEl || !inpEl) return;
    selEl.onchange = () => {
      if (selEl.value === '__custom__') {
        inpEl.style.display = 'block';
        inpEl.focus();
      } else {
        inpEl.value = selEl.value;
        inpEl.style.display = 'none';
      }
    };
    inpEl.oninput = () => {
      const cur = inpEl.value.trim();
      const preset = TTS_TONE_TAG_PRESETS_CLIENT.find((t) => t.value.toLowerCase() === cur.toLowerCase());
      if (!cur) selEl.value = '';
      else if (preset) selEl.value = preset.value;
      else selEl.value = '__custom__';
    };
    syncToneTagControl(selEl, inpEl, inpEl.value, emptyLabel);
  }

  function syncVoicePickerControl(groupSelEl, refSelEl, inpEl, emptyLabel, preferredGroup) {
    if (!groupSelEl || !refSelEl || !inpEl) return;
    const grp = inferClientVoiceGroup(inpEl.value, preferredGroup);
    groupSelEl.innerHTML = buildVoiceGroupOptionsHtml(grp);
    refSelEl.innerHTML = buildVoiceRefOptionsHtml(grp, inpEl.value, emptyLabel);
  }

  function bindVoicePickerPair(groupSelId, refSelId, inpId, emptyLabel) {
    const groupSelEl = document.getElementById(groupSelId);
    const refSelEl = document.getElementById(refSelId);
    const inpEl = document.getElementById(inpId);
    if (!groupSelEl || !refSelEl || !inpEl) return;
    groupSelEl.onchange = () => {
      refSelEl.innerHTML = buildVoiceRefOptionsHtml(groupSelEl.value, inpEl.value, emptyLabel);
    };
    refSelEl.onchange = () => {
      if (refSelEl.value === '__custom__') {
        inpEl.focus();
      } else {
        inpEl.value = refSelEl.value;
      }
    };
    inpEl.oninput = () => {
      refSelEl.innerHTML = buildVoiceRefOptionsHtml(groupSelEl.value, inpEl.value, emptyLabel);
    };
    syncVoicePickerControl(groupSelEl, refSelEl, inpEl, emptyLabel);
  }

  function refreshAllTtsPickers() {
    syncVoiceDatalistOptions();
    const pairs = [
      ['ttsNarVoiceGroupSel', 'ttsNarVoiceRefSel', 'ttsNarVoiceId', '-- 서버 기본 음성 --'],
      ['ttsFemVoiceGroupSel', 'ttsFemVoiceRefSel', 'ttsFemVoiceId', '-- 미지정 (서버 기본) --'],
      ['ttsMaleVoiceGroupSel', 'ttsMaleVoiceRefSel', 'ttsMaleVoiceId', '-- 미지정 (서버 기본) --'],
      ['ttsNeuVoiceGroupSel', 'ttsNeuVoiceRefSel', 'ttsNeuVoiceId', '-- 미지정 (서버 기본) --'],
      ['ttsTestVoiceGroupSel', 'ttsTestVoiceRefSel', 'ttsTestVoiceInp', '-- 기본 성별/나레이션 사용 --'],
      ['ttscVoiceGroupSel', 'ttscVoiceRefSel', 'ttscVoiceIdInp', '-- 기본 성별 풀 사용 --'],
    ];
    for (const [gId, rId, iId, lbl] of pairs) {
      const gEl = document.getElementById(gId);
      const rEl = document.getElementById(rId);
      const iEl = document.getElementById(iId);
      if (gEl && rEl && iEl) {
        const curGrp = gEl.value || inferClientVoiceGroup(iEl.value);
        syncVoicePickerControl(gEl, rEl, iEl, lbl, iEl.value ? inferClientVoiceGroup(iEl.value) : curGrp);
      }
    }
  }

  function renderVoiceProfilesManager() {
    const box = document.getElementById('ttsVoiceProfilesBox');
    if (!box) return;
    const saved = getSavedVoiceProfiles();
    const list = saved[activeVpTab] || [];
    box.querySelectorAll('[data-vp-tab]').forEach((btn) => {
      btn.classList.toggle('active', btn.getAttribute('data-vp-tab') === activeVpTab);
    });
    const listEl = document.getElementById('ttsVpList');
    if (listEl) {
      if (!list.length) {
        const emptyHint = activeVpTab === 'fish'
          ? '등록된 Fish 레퍼런스 프로필이 없습니다. 직접 ID를 저장하거나 [이 영역 서버에서 불러오기]를 누르세요.'
          : (activeVpTab === 'openai'
            ? '등록된 사용자 OpenAI 프로필이 없습니다. (기본 내장 OpenAI 보이스 11종은 드롭다운에 자동 포함됩니다)'
            : '등록된 사용자 Qwen3-TTS 프로필이 없습니다. (기본 내장 Qwen3 보이스 9종은 드롭다운에 자동 포함됩니다)');
        listEl.innerHTML = '<div class="hint" style="margin:2px 0 4px;">' + emptyHint + '</div>';
      } else {
        listEl.innerHTML = list.map((item) => {
          const gLabel = item.gender === 'female' ? '♀' : (item.gender === 'male' ? '♂' : '·');
          return '<div class="tts-cast-item">' +
            '<div style="min-width:0;">' +
              '<div style="font-size:13px; font-weight:700;">' + esc(gLabel + ' ' + item.label) + '</div>' +
              '<div style="font-size:11px; color:var(--sub); word-break:break-all;">ID: ' + esc(item.id) + '</div>' +
            '</div>' +
            '<button type="button" class="pill" data-vp-del="' + esc(item.id) + '" style="color:var(--danger); flex-shrink:0;">삭제</button>' +
          '</div>';
        }).join('');
      }
    }
    const liveBox = document.getElementById('ttsVpLiveBox');
    const liveChips = document.getElementById('ttsVpLiveChips');
    if (liveBox && liveChips) {
      const liveItems = ttsLiveVoices[activeVpTab] || [];
      const savedSet = new Set(list.map((x) => x.id));
      const unsaved = liveItems.filter((x) => x && x.id && !savedSet.has(x.id));
      if (unsaved.length) {
        liveBox.style.display = 'block';
        liveChips.innerHTML = unsaved.map((v) =>
          '<button type="button" class="pill" data-vp-quick-id="' + esc(v.id) + '" data-vp-quick-label="' + esc(v.label || v.id) + '">+ ' + esc(v.label || v.id) + '</button>'
        ).join('');
      } else {
        liveBox.style.display = 'none';
        liveChips.innerHTML = '';
      }
    }
  }

  function storeLiveVoicesFromResponse(r, fallbackGroup) {
    if (!r || !Array.isArray(r.voices)) return;
    const grp = normalizeClientVoiceGroup(r.voiceGroup, normalizeClientVoiceGroup(fallbackGroup, 'fish'));
    const items = Array.isArray(r.voiceItems) && r.voiceItems.length
      ? r.voiceItems.map((x) => ({ id: x.id, label: x.label || x.id }))
      : r.voices.map((v) => ({ id: String(v), label: String(v) }));
    ttsLiveVoices[grp] = items;
    if (r.voiceProfiles && routerCfg && routerCfg.tts) {
      routerCfg.tts.voiceProfiles = r.voiceProfiles;
    }
    refreshAllTtsPickers();
    renderVoiceProfilesManager();
  }

  const TTS_CLIENT_DEFAULTS = {
    fish_local: { url: 'http://127.0.0.1:8080/v1/tts', model: 's2-pro', isFish: true, hint: 'Windows에서는 <b>Pinokio</b>(Fish Speech 원클릭)나 <code>fish-speech/tools/api_server.py</code>를 띄워 연결하세요.' },
    openai_compat_local: { url: 'http://127.0.0.1:8881/v1/audio/speech', model: 'tts-1', isFish: false, hint: '<b>LocalAI · TTS-WebUI · vLLM-Omni · Qwen3-TTS FastAPI · Speaches</b> 등 <code>/v1/audio/speech</code> 호환 로컬 허브에 연결됩니다.' },
    fish_cloud: { url: 'https://api.fish.audio/v1/tts', model: 's2-pro', isFish: true, hint: 'Fish Audio 상용 클라우드 API입니다. 로컬 Fish와 동일한 Voice ID 및 감정 태그를 사용합니다.' },
    openai_compat_cloud: { url: 'https://api.openai.com/v1/audio/speech', model: 'gpt-4o-mini-tts', isFish: false, hint: 'OpenAI TTS(<code>gpt-4o-mini-tts</code>) 등 상용 <code>/v1/audio/speech</code> API입니다.' },
  };
  let ttsGlobalCastDraft = [];
  let ttsGlobalCastEditIdx = null;
  let selectedTtsCastBotKey = '';

  function getActiveSpeechModelSpecClient() {
    const provEl = document.getElementById('ttsProviderSel');
    const modEl = document.getElementById('ttsModel');
    const tagEl = document.getElementById('ttsFishTagStyle');
    const tCfg = (routerCfg && routerCfg.tts) || {};
    const prov = String((provEl && provEl.value) || tCfg.provider || 'fish_local').toLowerCase().trim();
    const model = String((modEl && modEl.value) || tCfg.model || '').trim();
    const fishTagStyle = String((tagEl && tagEl.value) || tCfg.fishTagStyle || 'brackets').toLowerCase().trim();
    if (prov === 'fish_local' || prov === 'fish_cloud') {
      if (fishTagStyle === 'none') return TTS_SPEECH_MODEL_SPECS_CLIENT.fish_plain;
      if (fishTagStyle === 'parens' || /^s1|speech-1/i.test(model)) return TTS_SPEECH_MODEL_SPECS_CLIENT.fish_s1;
      return TTS_SPEECH_MODEL_SPECS_CLIENT.fish_s2;
    }
    if (prov === 'openai_compat_cloud') return TTS_SPEECH_MODEL_SPECS_CLIENT.openai_tts;
    return TTS_SPEECH_MODEL_SPECS_CLIENT.qwen3_tts;
  }

  function updateTtsModelSpecBadge() {
    const el = document.getElementById('ttsModelTagSpecBadge');
    if (!el) return;
    const spec = getActiveSpeechModelSpecClient();
    const modeDesc = spec.deliveryMode === 'inline_tag'
      ? ('LLM이 ' + (spec.tagSyntax === 'parens' ? '(소괄호)' : '[대괄호]') + ' 감정·발성 태그를 자동 생성')
      : (spec.deliveryMode === 'instruction'
        ? 'LLM이 인물 성격·감정 기반 instructions 연기 지시문을 자동 생성'
        : '태그 삽입 비활성 (인물 성격·보이스 매칭만 사용)');
    el.innerHTML = '🎯 현재 스피치 모델 규격: <b>' + esc(spec.label) + '</b> — ' + esc(modeDesc);
  }

  function getCurrentSnapBotInfo() {
    const snap = (lastState && lastState.snapshot) || {};
    const rawCtx = (snap.charContext && typeof snap.charContext === 'object') ? snap.charContext : {};
    const rawId = rawCtx.charId || rawCtx.chaId || snap.chaId || snap.charId || '';
    const idxNum = Number(snap.charIndex);
    const botName = String(snap.charName || rawCtx.name || '').trim();
    let botKey = String(rawId || '').trim();
    if (!botKey && snap.charIndex !== undefined && snap.charIndex !== null && Number.isFinite(idxNum) && idxNum >= 0) {
      botKey = 'c' + Math.trunc(idxNum);
    } else if (!botKey && botName) {
      botKey = 'name:' + botName;
    }
    return { botKey, botName: botName || botKey };
  }

  function getCastCharactersForTargetKey(targetKey) {
    const t = (routerCfg && routerCfg.tts) || {};
    if (!targetKey || targetKey === '__global__') {
      return Array.isArray(t.characters) ? t.characters : [];
    }
    const map = (t.botCharacters && typeof t.botCharacters === 'object') ? t.botCharacters : {};
    const entry = map[targetKey];
    return (entry && Array.isArray(entry.characters)) ? entry.characters : [];
  }

  function resolveActiveCastTarget() {
    const activeInfo = getCurrentSnapBotInfo();
    const t = (routerCfg && routerCfg.tts) || {};
    const botMap = (t.botCharacters && typeof t.botCharacters === 'object') ? t.botCharacters : {};
    const catChars = (lastState && lastState.catalog) ? (Array.isArray(lastState.catalog.characters) ? lastState.catalog.characters : (Array.isArray(lastState.catalog.chars) ? lastState.catalog.chars : [])) : [];

    let targetKey = selectedTtsCastBotKey || activeInfo.botKey || '__global__';
    let targetName = '';
    if (targetKey === '__global__') {
      targetName = '전역 기본 (모든 봇 공용)';
    } else if (activeInfo.botKey && targetKey === activeInfo.botKey) {
      targetName = activeInfo.botName || targetKey;
    } else if (botMap[targetKey] && botMap[targetKey].botName) {
      targetName = botMap[targetKey].botName;
    } else {
      const catMatch = catChars.find((c) => c && (String(c.chaId || '') === targetKey || ('c' + c.index) === targetKey || ('name:' + c.name) === targetKey));
      targetName = catMatch ? catMatch.name : targetKey;
    }
    return { targetKey, targetName, activeBotKey: activeInfo.botKey, activeBotName: activeInfo.botName };
  }

  function syncDraftFromTargetKey(targetKey) {
    const saved = getCastCharactersForTargetKey(targetKey);
    ttsGlobalCastDraft = JSON.parse(JSON.stringify(saved));
  }

  function populateTtsCastBotSelector() {
    const sel = document.getElementById('ttsCastBotSel');
    if (!sel) return;
    const t = (routerCfg && routerCfg.tts) || {};
    const botMap = (t.botCharacters && typeof t.botCharacters === 'object') ? t.botCharacters : {};
    const catChars = (lastState && lastState.catalog) ? (Array.isArray(lastState.catalog.characters) ? lastState.catalog.characters : (Array.isArray(lastState.catalog.chars) ? lastState.catalog.chars : [])) : [];
    const target = resolveActiveCastTarget();
    const opts = [];
    const added = new Set();

    const pushOpt = (key, label) => {
      if (!key || added.has(key)) return;
      added.add(key);
      const count = getCastCharactersForTargetKey(key).length;
      opts.push('<option value="' + esc(key) + '"' + (key === target.targetKey ? ' selected' : '') + '>' + esc(label + ' (' + count + '명)') + '</option>');
    };

    if (target.activeBotKey) {
      pushOpt(target.activeBotKey, '📍 현재 봇: ' + (target.activeBotName || target.activeBotKey));
    }
    for (const c of catChars) {
      if (!c) continue;
      const bk = String(c.chaId || (c.index !== undefined ? ('c' + c.index) : '') || '').trim();
      if (bk) pushOpt(bk, '🤖 ' + (c.name || bk));
    }
    for (const [bk, entry] of Object.entries(botMap)) {
      pushOpt(bk, '💾 ' + ((entry && entry.botName) || bk));
    }
    if (target.targetKey && target.targetKey !== '__global__' && !added.has(target.targetKey)) {
      pushOpt(target.targetKey, '🤖 ' + (target.targetName || target.targetKey));
    }
    const globalCount = Array.isArray(t.characters) ? t.characters.length : 0;
    opts.push('<option value="__global__"' + (target.targetKey === '__global__' ? ' selected' : '') + '>' + esc('🌐 전역 기본 공용 (' + globalCount + '명)') + '</option>');
    sel.innerHTML = opts.join('');
    sel.value = target.targetKey;
  }

  function refreshTtsCastForBotChange() {
    if (!selectedTtsCastBotKey || selectedTtsCastBotKey !== '__global__') {
      const info = getCurrentSnapBotInfo();
      if (!selectedTtsCastBotKey || (info.botKey && selectedTtsCastBotKey !== info.botKey)) {
        if (!selectedTtsCastBotKey && info.botKey) {
          syncDraftFromTargetKey(info.botKey);
          ttsGlobalCastEditIdx = null;
        }
      }
    }
    renderGlobalTtsCastBox();
  }

  function renderGlobalTtsCastBox() {
    const boxEl = document.getElementById('ttsGlobalCastBox');
    if (!boxEl) return;
    updateTtsModelSpecBadge();
    populateTtsCastBotSelector();
    const target = resolveActiveCastTarget();
    if (ttsGlobalCastEditIdx === null) {
      syncDraftFromTargetKey(target.targetKey);
    }
    const activeSpec = getActiveSpeechModelSpecClient();
    const listEl = document.getElementById('ttsGlobalCastList');
    const editorEl = document.getElementById('ttsGlobalCastEditor');
    if (listEl) {
      listEl.innerHTML = ttsGlobalCastDraft.length
        ? ttsGlobalCastDraft.map((c, idx) => {
            const gLabel = c.gender === 'female' ? '♀ 여성' : (c.gender === 'male' ? '♂ 남성' : '중성');
            const vTxt = c.voiceId ? ('Voice: ' + c.voiceId) : '기본 성별 풀';
            const aliasTxt = (c.aliases && c.aliases.length) ? (' (' + c.aliases.join(', ') + ')') : '';
            const modelEntry = (c.speechTagsByModel && c.speechTagsByModel[activeSpec.id]) || {};
            const dTag = modelEntry.dialogueTag || c.dialogueToneTag || '';
            const tTag = modelEntry.thoughtTag || c.thoughtToneTag || '';
            const dInstr = modelEntry.dialogueInstruction || c.dialogueInstruction || '';
            let stylePreview = '';
            if (activeSpec.deliveryMode === 'instruction') {
              stylePreview = dInstr ? ('연기 지시: ' + dInstr) : '';
            } else {
              stylePreview = [dTag ? ('대화:' + dTag) : '', tTag ? ('속마음:' + tTag) : ''].filter(Boolean).join(' · ');
            }
            const traitTxt = [c.personality ? ('성격: ' + c.personality) : '', c.speechStyle ? ('말투: ' + c.speechStyle) : ''].filter(Boolean).join(' / ');
            const autoBadge = c.autoGenerated ? ' <span class="pill" style="font-size:10px; padding:1px 6px;">🤖 LLM 분석</span>' : '';
            return '<div class="tts-cast-item">' +
              '<div style="min-width:0;">' +
                '<div style="font-size:13.5px; font-weight:700;">' + esc(c.name) + '<span style="font-weight:500; color:var(--sub); font-size:11.5px;">' + esc(aliasTxt) + '</span>' + autoBadge + '</div>' +
                '<div style="font-size:11.5px; color:var(--sub);">' + esc(gLabel + ' · ' + vTxt + (stylePreview ? ' · ' + stylePreview : '')) + '</div>' +
                (traitTxt ? '<div style="font-size:11px; color:var(--sub); margin-top:2px;">' + esc(traitTxt) + '</div>' : '') +
              '</div>' +
              '<div style="display:flex; gap:5px; flex-shrink:0;">' +
                '<button type="button" class="pill" data-ttsc-preview="' + idx + '" title="미리듣기">▶</button>' +
                '<button type="button" class="pill" data-ttsc-edit="' + idx + '">편집</button>' +
                '<button type="button" class="pill" data-ttsc-del="' + idx + '" style="color:var(--danger);">삭제</button>' +
              '</div>' +
            '</div>';
          }).join('')
        : '<div class="hint" style="margin:2px 0;">이 봇에 저장된 등장인물 프로필이 없습니다. <b>🤖 현재 봇 성격·스피치 분석</b>을 누르거나 TTS 재생 시 자동으로 학습·저장됩니다.</div>';
    }
    if (editorEl) {
      if (ttsGlobalCastEditIdx === null) {
        editorEl.innerHTML = '';
        return;
      }
      const c = (ttsGlobalCastEditIdx >= 0 && ttsGlobalCastDraft[ttsGlobalCastEditIdx]) ? ttsGlobalCastDraft[ttsGlobalCastEditIdx] : {
        id: 'tts-char-' + Date.now(), name: '', aliases: [], gender: 'female', voiceGroup: '', voiceId: '',
        personality: '', speechStyle: '', dialogueToneTag: '', thoughtToneTag: 'whispering', dialogueInstruction: '', thoughtInstruction: '', speed: 1.0, thoughtSpeed: 0.94,
      };
      const curModelTags = (c.speechTagsByModel && c.speechTagsByModel[activeSpec.id]) || {};
      const effDlgTag = curModelTags.dialogueTag || c.dialogueToneTag || '';
      const effThTag = curModelTags.thoughtTag || (c.thoughtToneTag !== undefined ? c.thoughtToneTag : 'whispering');
      const effDlgInstr = curModelTags.dialogueInstruction || c.dialogueInstruction || '';
      const effThInstr = curModelTags.thoughtInstruction || c.thoughtInstruction || '';
      const curVoiceGroup = inferClientVoiceGroup(c.voiceId || '', c.voiceGroup || '');
      const dlgPresetMatch = !effDlgTag || TTS_TONE_TAG_PRESETS_CLIENT.some((t) => t.value.toLowerCase() === String(effDlgTag).toLowerCase());
      const thPresetMatch = !effThTag || TTS_TONE_TAG_PRESETS_CLIENT.some((t) => t.value.toLowerCase() === String(effThTag).toLowerCase());
      editorEl.innerHTML =
        '<div class="tts-subbox" id="ttsGlobalEditorCard" style="margin-top:8px;">' +
          '<div class="tts-subbox-title"><span>' + (ttsGlobalCastEditIdx >= 0 ? '✏️ 등장인물 스피치 프로필 편집' : '➕ 새 등장인물 스피치 프로필 추가') + '</span></div>' +
          '<div class="grid-2">' +
            '<div><label class="f-label" style="margin-top:2px;">등장인물 이름</label><input class="f-inp" id="ttscNameInp" value="' + esc(c.name || '') + '" placeholder="예: 주시은" /></div>' +
            '<div><label class="f-label" style="margin-top:2px;">성별</label>' +
              '<select class="f-inp" id="ttscGenderSel">' +
                '<option value="female"' + (c.gender === 'female' ? ' selected' : '') + '>여성 (♀)</option>' +
                '<option value="male"' + (c.gender === 'male' ? ' selected' : '') + '>남성 (♂)</option>' +
                '<option value="neutral"' + (c.gender === 'neutral' ? ' selected' : '') + '>중성/기타</option>' +
              '</select>' +
            '</div>' +
          '</div>' +
          '<label class="f-label" style="margin-top:4px;">별칭 (쉼표 구분)</label>' +
          '<input class="f-inp" id="ttscAliasesInp" value="' + esc(Array.isArray(c.aliases) ? c.aliases.join(', ') : '') + '" placeholder="예: 시은, Sieun, 그녀" />' +
          '<div class="grid-2">' +
            '<div><label class="f-label" style="margin-top:4px;">성격 요약 (LLM 태그 생성 근거)</label><input class="f-inp" id="ttscPersonalityInp" value="' + esc(c.personality || '') + '" placeholder="예: 도도하지만 내면은 다정함" /></div>' +
            '<div><label class="f-label" style="margin-top:4px;">말투 · 발성 특징</label><input class="f-inp" id="ttscSpeechStyleInp" value="' + esc(c.speechStyle || '') + '" placeholder="예: 차분하고 약간 나긋한 말투" /></div>' +
          '</div>' +
          '<label class="f-label" style="margin-top:6px;">전용 Voice / Reference ID (1단계: 영역 → 2단계: 보이스 ID)</label>' +
          '<div class="tts-voice-tier">' +
            '<select class="f-inp" id="ttscVoiceGroupSel" aria-label="캐릭터 보이스 영역">' + buildVoiceGroupOptionsHtml(curVoiceGroup) + '</select>' +
            '<select class="f-inp" id="ttscVoiceRefSel" aria-label="캐릭터 보이스 레퍼런스">' + buildVoiceRefOptionsHtml(curVoiceGroup, c.voiceId || '', '-- 기본 성별 풀 사용 --') + '</select>' +
          '</div>' +
          '<div style="display:flex; gap:6px; align-items:center; margin-top:6px;">' +
            '<input class="f-inp" id="ttscVoiceIdInp" list="ttsVoiceDatalist" value="' + esc(c.voiceId || '') + '" placeholder="Fish reference_id, OpenAI 또는 Qwen3 voice (직접 입력 가능)" style="flex:1; min-width:0;" />' +
            '<button type="button" class="pill" id="ttscSaveVoiceProfileBtn" title="현재 영역 프로필로 저장" style="flex-shrink:0;">+ 프로필 저장</button>' +
          '</div>' +
          '<div class="grid-2">' +
            '<div>' +
              '<label class="f-label" style="margin-top:6px;">대화 톤 태그 (Fish S2/S1용)</label>' +
              '<select class="f-inp" id="ttscDlgTagSel" aria-label="대화 톤 태그">' + buildToneTagOptionsHtml(effDlgTag, '-- 톤 태그 없음 (기본) --') + '</select>' +
              '<input class="f-inp" id="ttscDlgTagInp" value="' + esc(effDlgTag) + '" placeholder="직접 입력 (예: soft)" style="margin-top:4px; display:' + (dlgPresetMatch ? 'none' : 'block') + ';" />' +
            '</div>' +
            '<div>' +
              '<label class="f-label" style="margin-top:6px;">속마음 톤 태그 (Fish S2/S1용)</label>' +
              '<select class="f-inp" id="ttscThTagSel" aria-label="속마음 톤 태그">' + buildToneTagOptionsHtml(effThTag, '-- 톤 태그 없음 (기본) --') + '</select>' +
              '<input class="f-inp" id="ttscThTagInp" value="' + esc(effThTag) + '" placeholder="직접 입력 (예: whispering)" style="margin-top:4px; display:' + (thPresetMatch ? 'none' : 'block') + ';" />' +
            '</div>' +
          '</div>' +
          '<label class="f-label" style="margin-top:4px;">대화 연기 지시문 (OpenAI / Qwen3 instructions용)</label>' +
          '<input class="f-inp" id="ttscDlgInstrInp" value="' + esc(effDlgInstr) + '" placeholder="예: 차분하고 장난기 섞인 부드러운 여성 어조" />' +
          '<label class="f-label" style="margin-top:4px;">속마음 연기 지시문 (OpenAI / Qwen3 instructions용)</label>' +
          '<input class="f-inp" id="ttscThInstrInp" value="' + esc(effThInstr) + '" placeholder="예: 속으로 조용히 되뇌는 낮은 속삭임" />' +
          '<div class="grid-2">' +
            '<div><label class="f-label" style="margin-top:4px;">대화 속도</label><input class="f-inp" id="ttscSpeedInp" type="number" step="0.02" min="0.5" max="2.0" value="' + esc(String(c.speed || 1.0)) + '" /></div>' +
            '<div><label class="f-label" style="margin-top:4px;">속마음 속도</label><input class="f-inp" id="ttscThSpeedInp" type="number" step="0.02" min="0.5" max="2.0" value="' + esc(String(c.thoughtSpeed || 0.94)) + '" /></div>' +
          '</div>' +
          '<div class="btn-row">' +
            '<button type="button" class="btn" id="ttscApplyEditBtn">적용 및 저장</button>' +
            '<button type="button" class="btn sec" id="ttscEditorPreviewBtn">▶ 미리듣기</button>' +
            '<button type="button" class="btn sec" id="ttscCancelEditBtn">취소</button>' +
          '</div>' +
        '</div>';
    }
  }

  function collectTtsFormPayload() {
    const prov = document.getElementById('ttsProviderSel').value;
    const cur = (routerCfg && routerCfg.tts) || {};
    const nar = cur.narration || {};
    const dv = cur.defaultVoices || {};
    const fx = cur.effects || {};
    return {
      enabled: document.getElementById('ttsEnabledChk').checked,
      provider: prov,
      apiUrl: document.getElementById('ttsApiUrl').value.trim(),
      apiKey: document.getElementById('ttsApiKey').value.trim(),
      model: document.getElementById('ttsModel').value.trim(),
      format: document.getElementById('ttsFormat').value,
      parseMode: document.getElementById('ttsParseMode').value,
      llmSource: document.getElementById('ttsLlmSource').value,
      fishTagStyle: document.getElementById('ttsFishTagStyle').value,
      narration: {
        ...nar,
        voiceId: document.getElementById('ttsNarVoiceId').value.trim(),
        toneTag: document.getElementById('ttsNarToneTag').value.trim(),
        speed: Number(document.getElementById('ttsNarSpeed').value) || 0.96,
        instruction: document.getElementById('ttsNarInstr').value.trim(),
      },
      defaultVoices: {
        female: { ...(dv.female || {}), voiceId: document.getElementById('ttsFemVoiceId').value.trim(), thoughtToneTag: document.getElementById('ttsFemThoughtTag').value.trim(), thoughtSpeed: Number(document.getElementById('ttsDefThoughtSpeed').value) || 0.94 },
        male: { ...(dv.male || {}), voiceId: document.getElementById('ttsMaleVoiceId').value.trim(), thoughtToneTag: document.getElementById('ttsMaleThoughtTag').value.trim(), thoughtSpeed: Number(document.getElementById('ttsDefThoughtSpeed').value) || 0.94 },
        neutral: { ...(dv.neutral || {}), voiceId: document.getElementById('ttsNeuVoiceId').value.trim(), thoughtSpeed: Number(document.getElementById('ttsDefThoughtSpeed').value) || 0.94 },
      },
      characterVoicesEnabled: document.getElementById('ttsCharVoicesEnabledChk') ? document.getElementById('ttsCharVoicesEnabledChk').checked : (cur && cur.characterVoicesEnabled !== false),
      autoLearnBotProfiles: document.getElementById('ttsAutoLearnProfilesChk') ? document.getElementById('ttsAutoLearnProfilesChk').checked : (cur && cur.autoLearnBotProfiles !== false),
      effects: {
        ...fx,
        thoughtFxEnabled: document.getElementById('ttsFxEnabledChk').checked,
        thoughtReverbMix: Number(document.getElementById('ttsFxReverbInp').value),
        thoughtFilterHz: Number(document.getElementById('ttsFxFilterInp').value) || 2800,
        thoughtRate: Number(document.getElementById('ttsFxThRateInp').value) || 0.95,
        narrationRate: Number(document.getElementById('ttsFxNarRateInp').value) || 0.96,
      },
    };
  }

  function syncTtsProviderUI(prov, overwriteUrlModel) {
    const meta = TTS_CLIENT_DEFAULTS[prov] || TTS_CLIENT_DEFAULTS.fish_local;
    const hintEl = document.getElementById('ttsProviderHint');
    const urlEl = document.getElementById('ttsApiUrl');
    const modelEl = document.getElementById('ttsModel');
    const tagRow = document.getElementById('ttsFishTagRow');
    if (hintEl) hintEl.innerHTML = meta.hint;
    if (urlEl) {
      urlEl.placeholder = meta.url;
      if (overwriteUrlModel) urlEl.value = '';
    }
    if (modelEl && overwriteUrlModel) modelEl.value = meta.model;
    if (tagRow) tagRow.style.display = meta.isFish ? 'block' : 'none';
    if (typeof updateTtsModelSpecBadge === 'function') updateTtsModelSpecBadge();
  }

  function hydrateTtsConfigUI() {
    if (!document.getElementById('ttsConfigCard')) return;
    const t = (routerCfg && routerCfg.tts && typeof routerCfg.tts === 'object') ? routerCfg.tts : {};
    const prov = t.provider || 'fish_local';
    document.getElementById('ttsEnabledChk').checked = t.enabled !== false;
    document.getElementById('ttsProviderSel').value = prov;
    document.getElementById('ttsApiUrl').value = t.apiUrl || '';
    document.getElementById('ttsApiKey').value = '';
    document.getElementById('ttsApiKey').placeholder = t.hasKey ? ('저장됨: ' + t.keyPreview + ' (비우면 유지)') : 'Fish Audio / OpenAI API Key (로컬은 비워도 됨)';
    document.getElementById('ttsModel').value = t.model || (TTS_CLIENT_DEFAULTS[prov] ? TTS_CLIENT_DEFAULTS[prov].model : 's2-pro');
    document.getElementById('ttsFormat').value = t.format || 'mp3';
    document.getElementById('ttsParseMode').value = t.parseMode || 'hybrid';
    document.getElementById('ttsLlmSource').value = t.llmSource || 'translator';
    document.getElementById('ttsFishTagStyle').value = t.fishTagStyle || 'brackets';
    const presetSel = document.getElementById('ttsEndpointPresetSel');
    if (presetSel) presetSel.value = '';
    const discPick = document.getElementById('ttsDiscoveredPick');
    if (discPick) { discPick.innerHTML = ''; discPick.style.display = 'none'; }
    const discSt = document.getElementById('ttsDiscoverStatus');
    if (discSt) discSt.textContent = '';
    setModelPickList('ttsModelPick', 'ttsModelStatus', [], '');
    syncTtsProviderUI(prov, false);

    const nar = t.narration || {};
    document.getElementById('ttsNarVoiceId').value = nar.voiceId || '';
    document.getElementById('ttsNarToneTag').value = nar.toneTag !== undefined ? nar.toneTag : 'calm';
    document.getElementById('ttsNarSpeed').value = nar.speed || 0.96;
    document.getElementById('ttsNarInstr').value = nar.instruction || '';

    const dv = t.defaultVoices || {};
    const fem = dv.female || {};
    const male = dv.male || {};
    const neu = dv.neutral || {};
    document.getElementById('ttsFemVoiceId').value = fem.voiceId || '';
    document.getElementById('ttsMaleVoiceId').value = male.voiceId || '';
    document.getElementById('ttsNeuVoiceId').value = neu.voiceId || '';
    document.getElementById('ttsFemThoughtTag').value = fem.thoughtToneTag !== undefined ? fem.thoughtToneTag : 'whispering';
    document.getElementById('ttsMaleThoughtTag').value = male.thoughtToneTag !== undefined ? male.thoughtToneTag : 'whispering';
    document.getElementById('ttsDefThoughtSpeed').value = fem.thoughtSpeed || 0.94;

    syncToneTagControl(document.getElementById('ttsNarToneTagSel'), document.getElementById('ttsNarToneTag'), document.getElementById('ttsNarToneTag').value, '-- 톤 태그 없음 (기본) --');
    syncToneTagControl(document.getElementById('ttsFemThoughtTagSel'), document.getElementById('ttsFemThoughtTag'), document.getElementById('ttsFemThoughtTag').value, '-- 톤 태그 없음 (기본) --');
    syncToneTagControl(document.getElementById('ttsMaleThoughtTagSel'), document.getElementById('ttsMaleThoughtTag'), document.getElementById('ttsMaleThoughtTag').value, '-- 톤 태그 없음 (기본) --');
    const charEnChk = document.getElementById('ttsCharVoicesEnabledChk');
    if (charEnChk) charEnChk.checked = t.characterVoicesEnabled !== false;
    const autoLearnChk = document.getElementById('ttsAutoLearnProfilesChk');
    if (autoLearnChk) autoLearnChk.checked = t.autoLearnBotProfiles !== false;
    const activeTarget = resolveActiveCastTarget();
    syncDraftFromTargetKey(activeTarget.targetKey);
    ttsGlobalCastEditIdx = null;
    renderGlobalTtsCastBox();
    refreshAllTtsPickers();
    renderVoiceProfilesManager();

    const fx = t.effects || {};
    document.getElementById('ttsFxEnabledChk').checked = fx.thoughtFxEnabled !== false;
    document.getElementById('ttsFxReverbInp').value = fx.thoughtReverbMix !== undefined ? fx.thoughtReverbMix : 0.32;
    document.getElementById('ttsFxFilterInp').value = fx.thoughtFilterHz || 2800;
    document.getElementById('ttsFxThRateInp').value = fx.thoughtRate || 0.95;
    document.getElementById('ttsFxNarRateInp').value = fx.narrationRate || 0.96;
  }

  (function bindTtsConfigUI() {
    const provSel = document.getElementById('ttsProviderSel');
    if (provSel) provSel.onchange = () => {
      syncTtsProviderUI(provSel.value, true);
      setModelPickList('ttsModelPick', 'ttsModelStatus', [], '');
      renderGlobalTtsCastBox();
    };
    const modInp = document.getElementById('ttsModel');
    if (modInp) modInp.addEventListener('input', () => { updateTtsModelSpecBadge(); });
    const tagStyleSel = document.getElementById('ttsFishTagStyle');
    if (tagStyleSel) tagStyleSel.addEventListener('change', () => { renderGlobalTtsCastBox(); });

    const TTS_PRESET_MAP = {
      fish_local_8081: { provider: 'fish_local', apiUrl: 'http://127.0.0.1:8081/v1/tts', model: 's2-pro', fishTagStyle: 'brackets' },
      fish_local_8080: { provider: 'fish_local', apiUrl: 'http://127.0.0.1:8080/v1/tts', model: 's2-pro', fishTagStyle: 'brackets' },
      localai_8080: { provider: 'openai_compat_local', apiUrl: 'http://127.0.0.1:8080/v1/audio/speech', model: 'fish-speech-s2-pro', fishTagStyle: 'none' },
      qwen3_8881: { provider: 'openai_compat_local', apiUrl: 'http://127.0.0.1:8881/v1/audio/speech', model: 'tts-1', fishTagStyle: 'none' },
      vllm_8000: { provider: 'openai_compat_local', apiUrl: 'http://127.0.0.1:8000/v1/audio/speech', model: 'fishaudio/s2-pro', fishTagStyle: 'none' },
      fish_cloud: { provider: 'fish_cloud', apiUrl: 'https://api.fish.audio/v1/tts', model: 's2-pro', fishTagStyle: 'brackets' },
      openai_cloud: { provider: 'openai_compat_cloud', apiUrl: 'https://api.openai.com/v1/audio/speech', model: 'gpt-4o-mini-tts', fishTagStyle: 'none' },
    };

    function applyTtsPresetValues(preset) {
      if (!preset) return;
      document.getElementById('ttsProviderSel').value = preset.provider;
      syncTtsProviderUI(preset.provider, false);
      document.getElementById('ttsApiUrl').value = preset.apiUrl || '';
      document.getElementById('ttsModel').value = preset.model || '';
      if (preset.fishTagStyle) document.getElementById('ttsFishTagStyle').value = preset.fishTagStyle;
      if (Array.isArray(preset.models) && preset.models.length) {
        setModelPickList('ttsModelPick', 'ttsModelStatus', preset.models, '서버에서 모델 ' + preset.models.length + '개를 불러왔습니다.');
      } else {
        setModelPickList('ttsModelPick', 'ttsModelStatus', [], '프리셋이 적용되었습니다. [🔄 모델 불러오기]로 확인하거나 바로 저장하세요.');
      }
    }

    const presetSel = document.getElementById('ttsEndpointPresetSel');
    if (presetSel) presetSel.onchange = () => {
      const p = TTS_PRESET_MAP[presetSel.value];
      if (!p) return;
      applyTtsPresetValues(p);
      toast('TTS 엔드포인트 프리셋 적용됨');
    };

    let ttsDiscoveredList = [];
    const discoverBtn = document.getElementById('ttsDiscoverBtn');
    const discoveredPick = document.getElementById('ttsDiscoveredPick');
    const discoverSt = document.getElementById('ttsDiscoverStatus');
    if (discoverBtn) discoverBtn.onclick = async () => {
      discoverBtn.disabled = true;
      if (discoverSt) discoverSt.textContent = '로컬 포트(8081 · 8080 · 8881 · 8000) 탐색 중...';
      try {
        const r = await api('/api/tts/discover');
        ttsDiscoveredList = Array.isArray(r.servers) ? r.servers : [];
        if (!ttsDiscoveredList.length) {
          if (discoveredPick) { discoveredPick.innerHTML = ''; discoveredPick.style.display = 'none'; }
          if (discoverSt) discoverSt.textContent = '실행 중인 로컬 TTS 서버를 찾지 못했습니다. 위 프리셋이나 주소를 직접 입력하세요.';
          return;
        }
        if (discoveredPick) {
          discoveredPick.innerHTML = '<option value="">-- 탐색된 로컬 서버 선택 (' + ttsDiscoveredList.length + '개) --</option>' +
            ttsDiscoveredList.map((s, idx) => '<option value="' + idx + '">' + esc(s.label) + '</option>').join('');
          discoveredPick.style.display = 'block';
          discoveredPick.value = '0';
        }
        applyTtsPresetValues(ttsDiscoveredList[0]);
        if (discoverSt) discoverSt.textContent = ttsDiscoveredList.length + '개 로컬 TTS 서버를 찾아 첫 번째 서버를 자동 입력했습니다.';
        toast('로컬 TTS 서버 ' + ttsDiscoveredList.length + '개 발견');
      } catch (e) {
        if (discoverSt) discoverSt.textContent = '탐색 오류: ' + e.message;
      } finally {
        discoverBtn.disabled = false;
      }
    };
    if (discoveredPick) discoveredPick.onchange = () => {
      const idx = Number(discoveredPick.value);
      if (!Number.isNaN(idx) && ttsDiscoveredList[idx]) {
        applyTtsPresetValues(ttsDiscoveredList[idx]);
        toast('선택한 로컬 서버로 적용됨');
      }
    };

    const loadModelsBtn = document.getElementById('ttsLoadModelsBtn');
    const ttsModelPick = document.getElementById('ttsModelPick');
    if (loadModelsBtn) loadModelsBtn.onclick = async () => {
      loadModelsBtn.disabled = true;
      setModelPickList('ttsModelPick', 'ttsModelStatus', [], '모델 목록 조회 중...');
      try {
        const r = await api('/api/tts/models', {
          method: 'POST',
          body: JSON.stringify({
            provider: document.getElementById('ttsProviderSel').value,
            apiUrl: document.getElementById('ttsApiUrl').value.trim(),
            apiKey: document.getElementById('ttsApiKey').value.trim(),
            model: document.getElementById('ttsModel').value.trim(),
          }),
        });
        if (r.resolvedEndpoint && document.getElementById('ttsApiUrl').value.trim()) {
          document.getElementById('ttsApiUrl').value = r.resolvedEndpoint;
        }
        const models = Array.isArray(r.models) ? r.models : [];
        setModelPickList('ttsModelPick', 'ttsModelStatus', models, r.statusMsg || (models.length + '개 모델 조회됨'));
        if (models.length && !document.getElementById('ttsModel').value.trim()) {
          document.getElementById('ttsModel').value = models[0].id;
        }
        storeLiveVoicesFromResponse(r, getActiveTtsGroup());
      } catch (e) {
        setModelPickList('ttsModelPick', 'ttsModelStatus', [], '모델 조회 실패: ' + e.message);
      } finally {
        loadModelsBtn.disabled = false;
      }
    };
    if (ttsModelPick) ttsModelPick.onchange = () => {
      if (ttsModelPick.value) {
        document.getElementById('ttsModel').value = ttsModelPick.value;
      }
    };

    const TTS_TEST_SAMPLES = {
      dialogue: { kind: 'dialogue', text: '안녕하세요. 창밖으로 비가 내리는 밤이네요. 지금 들리는 목소리가 자연스러운가요?' },
      thought: { kind: 'thought', text: '설마 벌써 눈치챈 건 아니겠지… 조용히 숨을 고르고 침착하게 행동해야 해.' },
      narration: { kind: 'narration', text: '가로등 불빛 아래 젖은 돌길이 은은하게 반짝였다. 잠시 멈춰 선 채, 깊은 밤의 공기를 들이마셨다.' },
    };
    let ttsTestBlobUrl = '';

    const testBox = document.getElementById('ttsTestBox');
    if (testBox) testBox.addEventListener('click', (e) => {
      const btn = e.target.closest('[data-tts-sample]');
      if (!btn) return;
      const sample = TTS_TEST_SAMPLES[btn.getAttribute('data-tts-sample')];
      if (!sample) return;
      const txtEl = document.getElementById('ttsTestTextInp');
      const kindEl = document.getElementById('ttsTestKindSel');
      if (txtEl) txtEl.value = sample.text;
      if (kindEl) kindEl.value = sample.kind;
    });

    async function runTtsSampleTest(opts) {
      ensureTtsAudioCtx();
      const statusEl = document.getElementById('ttsTestStatus');
      const audioEl = document.getElementById('ttsTestAudio');
      const tBtn = document.getElementById('testTtsBtn');
      if (tBtn) tBtn.disabled = true;
      if (statusEl) statusEl.textContent = '⏳ 음성 생성 중... (로컬 첫 요청은 몇 초 걸릴 수 있습니다)';
      toast('음성 생성 테스트 중...');
      try {
        const res = await fetch('/api/tts/test', {
          method: 'POST',
          headers: { 'Content-Type': 'application/json', 'X-RisuMote-Token': token },
          body: JSON.stringify({ ...opts, ttsOverride: collectTtsFormPayload() }),
        });
        if (!res.ok) {
          const err = await res.json().catch(() => ({}));
          throw new Error(err.error || ('HTTP ' + res.status));
        }
        const buf = await res.arrayBuffer();
        const mime = res.headers.get('content-type') || 'audio/mpeg';
        const provName = res.headers.get('x-tts-provider') || '';
        const voiceName = res.headers.get('x-tts-voice') || '';
        const elapsedMs = Number(res.headers.get('x-tts-elapsed-ms') || 0);
        const secTxt = elapsedMs > 0 ? (elapsedMs / 1000).toFixed(2) + '초' : '완료';
        const kbTxt = (buf.byteLength / 1024).toFixed(1) + ' KB';
        if (statusEl) {
          statusEl.textContent = '✅ 연결 성공 · ' + secTxt + ' · ' + kbTxt + ' · ' + mime +
            (provName ? ' · ' + provName : '') + (voiceName ? ' · Voice: ' + voiceName : '');
        }
        if (audioEl) {
          if (ttsTestBlobUrl) { try { URL.revokeObjectURL(ttsTestBlobUrl); } catch (_) {} }
          ttsTestBlobUrl = URL.createObjectURL(new Blob([buf], { type: mime }));
          audioEl.src = ttsTestBlobUrl;
          audioEl.style.display = 'block';
        }
        await playTtsArrayBuffer(buf, { kind: opts.kind || 'dialogue' });
        toast('테스트 음성 재생 완료');
      } catch (err) {
        if (statusEl) statusEl.textContent = '❌ 연결 실패: ' + (err && err.message ? err.message : String(err));
        throw err;
      } finally {
        if (tBtn) tBtn.disabled = false;
      }
    }

    const testBtn = document.getElementById('testTtsBtn');
    if (testBtn) testBtn.onclick = async () => {
      try {
        const txtEl = document.getElementById('ttsTestTextInp');
        const kindEl = document.getElementById('ttsTestKindSel');
        const genderEl = document.getElementById('ttsTestGenderSel');
        const voiceEl = document.getElementById('ttsTestVoiceInp');
        const sampleText = (txtEl && txtEl.value.trim()) || '안녕하세요. 지금 들리는 목소리와 톤이 자연스러운가요?';
        await runTtsSampleTest({
          text: sampleText,
          kind: (kindEl && kindEl.value) || 'dialogue',
          gender: (genderEl && genderEl.value) || 'female',
          voiceId: (voiceEl && voiceEl.value.trim()) || '',
        });
      } catch (e) { toast('연결 테스트 실패: ' + e.message); }
    };

    const saveBtn = document.getElementById('saveTtsBtn');
    if (saveBtn) saveBtn.onclick = async () => {
      const payload = collectTtsFormPayload();
      routerCfg = await api('/api/router/config', { method: 'POST', body: JSON.stringify({ tts: payload }) });
      ttsAnalyzeCache.clear();
      ttsAudioBufferCache.clear();
      renderRouterUI();
      if (currentTab === 'chat') renderChat();
      toast('TTS 설정 저장됨');
    };

    bindVoicePickerPair('ttsNarVoiceGroupSel', 'ttsNarVoiceRefSel', 'ttsNarVoiceId', '-- 서버 기본 음성 --');
    bindVoicePickerPair('ttsFemVoiceGroupSel', 'ttsFemVoiceRefSel', 'ttsFemVoiceId', '-- 미지정 (서버 기본) --');
    bindVoicePickerPair('ttsMaleVoiceGroupSel', 'ttsMaleVoiceRefSel', 'ttsMaleVoiceId', '-- 미지정 (서버 기본) --');
    bindVoicePickerPair('ttsNeuVoiceGroupSel', 'ttsNeuVoiceRefSel', 'ttsNeuVoiceId', '-- 미지정 (서버 기본) --');
    bindVoicePickerPair('ttsTestVoiceGroupSel', 'ttsTestVoiceRefSel', 'ttsTestVoiceInp', '-- 기본 성별/나레이션 사용 --');
    bindToneTagPair('ttsNarToneTagSel', 'ttsNarToneTag', '-- 톤 태그 없음 (기본) --');
    bindToneTagPair('ttsFemThoughtTagSel', 'ttsFemThoughtTag', '-- 톤 태그 없음 (기본) --');
    bindToneTagPair('ttsMaleThoughtTagSel', 'ttsMaleThoughtTag', '-- 톤 태그 없음 (기본) --');

    const vpBox = document.getElementById('ttsVoiceProfilesBox');
    if (vpBox) {
      vpBox.addEventListener('click', async (e) => {
        const tabBtn = e.target.closest('[data-vp-tab]');
        if (tabBtn) {
          activeVpTab = normalizeClientVoiceGroup(tabBtn.getAttribute('data-vp-tab'), 'fish');
          renderVoiceProfilesManager();
          return;
        }
        const delBtn = e.target.closest('[data-vp-del]');
        if (delBtn) {
          const delId = delBtn.getAttribute('data-vp-del');
          try {
            routerCfg = await api('/api/tts/voice-profiles', {
              method: 'POST',
              body: JSON.stringify({ action: 'delete', group: activeVpTab, id: delId }),
            });
            refreshAllTtsPickers();
            renderVoiceProfilesManager();
            toast('보이스 프로필 삭제됨');
          } catch (err) { toast('프로필 삭제 실패: ' + err.message); }
          return;
        }
        const quickBtn = e.target.closest('[data-vp-quick-id]');
        if (quickBtn) {
          const qId = quickBtn.getAttribute('data-vp-quick-id');
          const qLbl = quickBtn.getAttribute('data-vp-quick-label') || qId;
          const gVal = (document.getElementById('ttsVpGenderSel') && document.getElementById('ttsVpGenderSel').value) || 'neutral';
          try {
            routerCfg = await api('/api/tts/voice-profiles', {
              method: 'POST',
              body: JSON.stringify({ action: 'upsert', group: activeVpTab, item: { id: qId, label: qLbl, gender: gVal } }),
            });
            refreshAllTtsPickers();
            renderVoiceProfilesManager();
            toast('프로필에 추가됨: ' + qLbl);
          } catch (err) { toast('프로필 추가 실패: ' + err.message); }
        }
      });

      const vpAddBtn = document.getElementById('ttsVpAddBtn');
      if (vpAddBtn) vpAddBtn.onclick = async () => {
        const idInp = document.getElementById('ttsVpIdInp');
        const lblInp = document.getElementById('ttsVpLabelInp');
        const genSel = document.getElementById('ttsVpGenderSel');
        const idVal = (idInp && idInp.value.trim()) || '';
        const lblVal = (lblInp && lblInp.value.trim()) || idVal;
        const gVal = (genSel && genSel.value) || 'female';
        if (!idVal) { toast('Voice / Reference ID를 입력하세요.'); return; }
        try {
          routerCfg = await api('/api/tts/voice-profiles', {
            method: 'POST',
            body: JSON.stringify({ action: 'upsert', group: activeVpTab, item: { id: idVal, label: lblVal, gender: gVal } }),
          });
          if (idInp) idInp.value = '';
          if (lblInp) lblInp.value = '';
          refreshAllTtsPickers();
          renderVoiceProfilesManager();
          toast('보이스 레퍼런스 프로필 저장됨');
        } catch (err) { toast('프로필 저장 실패: ' + err.message); }
      };

      const vpFetchBtn = document.getElementById('ttsVpFetchBtn');
      if (vpFetchBtn) vpFetchBtn.onclick = async () => {
        const stEl = document.getElementById('ttsVpStatus');
        vpFetchBtn.disabled = true;
        if (stEl) stEl.textContent = voiceGroupDisplayName(activeVpTab) + ' 서버에서 보이스 목록 조회 중...';
        try {
          const payload = { group: activeVpTab };
          if (getActiveTtsGroup() === activeVpTab) {
            const urlVal = document.getElementById('ttsApiUrl').value.trim();
            const keyVal = document.getElementById('ttsApiKey').value.trim();
            const modVal = document.getElementById('ttsModel').value.trim();
            if (urlVal) payload.apiUrl = urlVal;
            if (keyVal) payload.apiKey = keyVal;
            if (modVal) payload.model = modVal;
          }
          const r = await api('/api/tts/models', { method: 'POST', body: JSON.stringify(payload) });
          storeLiveVoicesFromResponse(r, activeVpTab);
          const cnt = Array.isArray(r.voices) ? r.voices.length : 0;
          if (stEl) stEl.textContent = r.statusMsg || ('보이스 ' + cnt + '개 불러옴');
          toast(voiceGroupDisplayName(activeVpTab) + ' 보이스 ' + cnt + '개 불러옴');
        } catch (err) {
          if (stEl) stEl.textContent = '조회 실패: ' + err.message;
          toast('보이스 조회 실패: ' + err.message);
        } finally {
          vpFetchBtn.disabled = false;
        }
      };
    }
    async function previewTtsVoiceItem(opts) {
      ensureTtsAudioCtx();
      toast('음성 미리듣기 생성 중...');
      const res = await fetch('/api/tts/test', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json', 'X-RisuMote-Token': token },
        body: JSON.stringify({ ...opts, ttsOverride: collectTtsFormPayload() }),
      });
      if (!res.ok) {
        const err = await res.json().catch(() => ({}));
        throw new Error(err.error || ('HTTP ' + res.status));
      }
      const buf = await res.arrayBuffer();
      await playTtsArrayBuffer(buf, { kind: opts.kind || 'dialogue' });
    }

    async function saveGlobalTtsCast(nextList) {
      const target = resolveActiveCastTarget();
      const payload = {
        characters: Array.isArray(nextList) ? nextList : [],
        ...(target.targetKey && target.targetKey !== '__global__'
          ? { botKey: target.targetKey, botName: target.targetName }
          : {}),
      };
      routerCfg = await api('/api/tts/characters', {
        method: 'POST',
        body: JSON.stringify(payload),
      });
      ttsAnalyzeCache.clear();
      ttsAudioBufferCache.clear();
      syncDraftFromTargetKey(target.targetKey);
      renderGlobalTtsCastBox();
    }

    const castBotSel = document.getElementById('ttsCastBotSel');
    if (castBotSel) castBotSel.onchange = () => {
      selectedTtsCastBotKey = castBotSel.value || '';
      ttsGlobalCastEditIdx = null;
      syncDraftFromTargetKey(selectedTtsCastBotKey || resolveActiveCastTarget().targetKey);
      renderGlobalTtsCastBox();
    };

    const castBox = document.getElementById('ttsGlobalCastBox');
    if (castBox) {
      castBox.addEventListener('change', (e) => {
        if (e.target && e.target.id === 'ttscVoiceGroupSel') {
          const refSel = document.getElementById('ttscVoiceRefSel');
          const idInp = document.getElementById('ttscVoiceIdInp');
          if (refSel && idInp) refSel.innerHTML = buildVoiceRefOptionsHtml(e.target.value, idInp.value, '-- 기본 성별 풀 사용 --');
        } else if (e.target && e.target.id === 'ttscVoiceRefSel') {
          const idInp = document.getElementById('ttscVoiceIdInp');
          if (!idInp) return;
          if (e.target.value === '__custom__') idInp.focus();
          else idInp.value = e.target.value;
        } else if (e.target && (e.target.id === 'ttscDlgTagSel' || e.target.id === 'ttscThTagSel')) {
          const inpId = e.target.id === 'ttscDlgTagSel' ? 'ttscDlgTagInp' : 'ttscThTagInp';
          const inpEl = document.getElementById(inpId);
          if (!inpEl) return;
          if (e.target.value === '__custom__') {
            inpEl.style.display = 'block';
            inpEl.focus();
          } else {
            inpEl.value = e.target.value;
            inpEl.style.display = 'none';
          }
        }
      });
      castBox.addEventListener('input', (e) => {
        if (e.target && e.target.id === 'ttscVoiceIdInp') {
          const gSel = document.getElementById('ttscVoiceGroupSel');
          const rSel = document.getElementById('ttscVoiceRefSel');
          if (gSel && rSel) rSel.innerHTML = buildVoiceRefOptionsHtml(gSel.value, e.target.value, '-- 기본 성별 풀 사용 --');
        }
      });
      castBox.addEventListener('click', async (e) => {
        if (e.target.closest('#ttscAnalyzeBotBtn')) {
          const btn = document.getElementById('ttscAnalyzeBotBtn');
          const stEl = document.getElementById('ttscAnalyzeStatus');
          const target = resolveActiveCastTarget();
          const sendBotKey = target.targetKey !== '__global__' ? target.targetKey : target.activeBotKey;
          const sendBotName = target.targetKey !== '__global__' ? target.targetName : target.activeBotName;
          if (!sendBotKey) {
            toast('먼저 채팅방에서 봇을 연 뒤 실행하세요.');
            return;
          }
          if (btn) btn.disabled = true;
          if (stEl) stEl.textContent = '⏳ LLM이 [' + (sendBotName || sendBotKey) + '] 봇의 성격·말투와 현재 TTS 모델 규격을 분석 중입니다...';
          try {
            const r = await api('/api/tts/analyze-bot-cast', {
              method: 'POST',
              body: JSON.stringify({ botKey: sendBotKey, botName: sendBotName }),
            });
            if (r && r.config) routerCfg = r.config;
            selectedTtsCastBotKey = r.botKey || sendBotKey;
            ttsGlobalCastEditIdx = null;
            syncDraftFromTargetKey(selectedTtsCastBotKey);
            ttsAnalyzeCache.clear();
            ttsAudioBufferCache.clear();
            renderGlobalTtsCastBox();
            const msg = '✅ ' + (r.botName || sendBotKey) + ' 인물 ' + (r.characters ? r.characters.length : 0) + '명 프로파일링 완료 (추가 ' + (r.addedCount || 0) + ', 갱신 ' + (r.updatedCount || 0) + ') · 규격: ' + ((r.modelSpec && r.modelSpec.label) || '');
            if (stEl) stEl.textContent = msg;
            toast('봇 스피치 프로필 생성·저장 완료');
          } catch (err) {
            if (stEl) stEl.textContent = '❌ 분석 실패: ' + err.message;
            toast('봇 성격·스피치 분석 실패: ' + err.message);
          } finally {
            if (btn) btn.disabled = false;
          }
          return;
        }
        if (e.target.closest('#ttscAddBtn')) {
          ttsGlobalCastEditIdx = -1;
          renderGlobalTtsCastBox();
          return;
        }
        if (e.target.closest('#ttscCancelEditBtn')) {
          ttsGlobalCastEditIdx = null;
          renderGlobalTtsCastBox();
          return;
        }
        if (e.target.closest('#ttscFetchFishBtn') || e.target.closest('#ttscFetchOaBtn')) {
          const reqGroup = e.target.closest('#ttscFetchOaBtn') ? (getActiveTtsGroup() === 'openai' ? 'openai' : 'qwen') : 'fish';
          try {
            const r = await api('/api/tts/models', { method: 'POST', body: JSON.stringify({ group: reqGroup }) });
            storeLiveVoicesFromResponse(r, reqGroup);
            const gSel = document.getElementById('ttscVoiceGroupSel');
            const rSel = document.getElementById('ttscVoiceRefSel');
            const idInp = document.getElementById('ttscVoiceIdInp');
            if (gSel && rSel && idInp) {
              gSel.innerHTML = buildVoiceGroupOptionsHtml(reqGroup);
              rSel.innerHTML = buildVoiceRefOptionsHtml(reqGroup, idInp.value, '-- 기본 성별 풀 사용 --');
            }
            const cnt = Array.isArray(r.voices) ? r.voices.length : 0;
            toast(voiceGroupDisplayName(reqGroup) + ' 보이스 ' + cnt + '개를 불러왔습니다.');
          } catch (err) { toast('보이스 조회 실패: ' + err.message); }
          return;
        }
        if (e.target.closest('#ttscSaveVoiceProfileBtn')) {
          const gSel = document.getElementById('ttscVoiceGroupSel');
          const idInp = document.getElementById('ttscVoiceIdInp');
          const nameInp = document.getElementById('ttscNameInp');
          const genSel = document.getElementById('ttscGenderSel');
          const grp = (gSel && gSel.value) || 'fish';
          const voiceIdVal = (idInp && idInp.value.trim()) || '';
          if (!voiceIdVal) { toast('저장할 Voice / Reference ID를 먼저 입력하거나 선택하세요.'); return; }
          const labelVal = (nameInp && nameInp.value.trim()) || voiceIdVal;
          const genderVal = (genSel && genSel.value) || 'female';
          try {
            routerCfg = await api('/api/tts/voice-profiles', {
              method: 'POST',
              body: JSON.stringify({ action: 'upsert', group: grp, item: { id: voiceIdVal, label: labelVal, gender: genderVal } }),
            });
            refreshAllTtsPickers();
            renderVoiceProfilesManager();
            const rSel = document.getElementById('ttscVoiceRefSel');
            if (rSel) rSel.innerHTML = buildVoiceRefOptionsHtml(grp, voiceIdVal, '-- 기본 성별 풀 사용 --');
            toast(voiceGroupDisplayName(grp) + ' 프로필에 저장됨');
          } catch (err) { toast('프로필 저장 실패: ' + err.message); }
          return;
        }
        if (e.target.closest('#ttscApplyEditBtn')) {
          const name = (document.getElementById('ttscNameInp') && document.getElementById('ttscNameInp').value.trim()) || '';
          if (!name) { toast('등장인물 이름을 입력하세요.'); return; }
          const prevChar = (ttsGlobalCastEditIdx >= 0 && ttsGlobalCastDraft[ttsGlobalCastEditIdx]) ? ttsGlobalCastDraft[ttsGlobalCastEditIdx] : {};
          const activeSpec = getActiveSpeechModelSpecClient();
          const dTagVal = (document.getElementById('ttscDlgTagInp') && document.getElementById('ttscDlgTagInp').value.trim()) || '';
          const tTagVal = (document.getElementById('ttscThTagInp') && document.getElementById('ttscThTagInp').value.trim()) || '';
          const dInstrVal = (document.getElementById('ttscDlgInstrInp') && document.getElementById('ttscDlgInstrInp').value.trim()) || '';
          const tInstrVal = (document.getElementById('ttscThInstrInp') && document.getElementById('ttscThInstrInp').value.trim()) || '';
          const nextTagsByModel = { ...(prevChar.speechTagsByModel || {}) };
          if (activeSpec && (activeSpec.id === 'fish_s2' || activeSpec.id === 'fish_s1' || activeSpec.id === 'openai_tts' || activeSpec.id === 'qwen3_tts')) {
            nextTagsByModel[activeSpec.id] = {
              dialogueTag: dTagVal,
              thoughtTag: tTagVal,
              dialogueInstruction: dInstrVal,
              thoughtInstruction: tInstrVal,
            };
          }
          const item = {
            id: prevChar.id || ('tts-char-' + Date.now()),
            name,
            gender: (document.getElementById('ttscGenderSel') && document.getElementById('ttscGenderSel').value) || 'female',
            aliases: ((document.getElementById('ttscAliasesInp') && document.getElementById('ttscAliasesInp').value) || '').split(',').map((s) => s.trim()).filter(Boolean),
            personality: (document.getElementById('ttscPersonalityInp') && document.getElementById('ttscPersonalityInp').value.trim()) || '',
            speechStyle: (document.getElementById('ttscSpeechStyleInp') && document.getElementById('ttscSpeechStyleInp').value.trim()) || '',
            voiceGroup: (document.getElementById('ttscVoiceGroupSel') && document.getElementById('ttscVoiceGroupSel').value) || '',
            voiceId: (document.getElementById('ttscVoiceIdInp') && document.getElementById('ttscVoiceIdInp').value.trim()) || '',
            dialogueToneTag: dTagVal,
            thoughtToneTag: tTagVal,
            dialogueInstruction: dInstrVal,
            thoughtInstruction: tInstrVal,
            speechTagsByModel: nextTagsByModel,
            speed: Number(document.getElementById('ttscSpeedInp') && document.getElementById('ttscSpeedInp').value) || 1.0,
            thoughtSpeed: Number(document.getElementById('ttscThSpeedInp') && document.getElementById('ttscThSpeedInp').value) || 0.94,
            autoGenerated: false,
            updatedAt: Date.now(),
          };
          const nextDraft = ttsGlobalCastDraft.slice();
          if (ttsGlobalCastEditIdx >= 0) nextDraft[ttsGlobalCastEditIdx] = item;
          else nextDraft.push(item);
          try {
            ttsGlobalCastEditIdx = null;
            await saveGlobalTtsCast(nextDraft);
            toast('등장인물 스피치 프로필 저장됨');
          } catch (err) { toast('저장 실패: ' + err.message); }
          return;
        }
        if (e.target.closest('#ttscEditorPreviewBtn')) {
          try {
            const target = resolveActiveCastTarget();
            await previewTtsVoiceItem({
              text: '안녕하세요. 이 목소리와 말투로 대사를 들려드릴게요.',
              kind: 'dialogue',
              speaker: (document.getElementById('ttscNameInp') && document.getElementById('ttscNameInp').value.trim()) || 'Tester',
              gender: (document.getElementById('ttscGenderSel') && document.getElementById('ttscGenderSel').value) || 'female',
              voiceId: (document.getElementById('ttscVoiceIdInp') && document.getElementById('ttscVoiceIdInp').value.trim()) || '',
              toneTag: (document.getElementById('ttscDlgTagInp') && document.getElementById('ttscDlgTagInp').value.trim()) || '',
              instruction: (document.getElementById('ttscDlgInstrInp') && document.getElementById('ttscDlgInstrInp').value.trim()) || '',
              botKey: target.targetKey !== '__global__' ? target.targetKey : '',
            });
          } catch (err) { toast('미리듣기 실패: ' + err.message); }
          return;
        }
        const prevBtn = e.target.closest('[data-ttsc-preview]');
        if (prevBtn) {
          const idx = Number(prevBtn.getAttribute('data-ttsc-preview'));
          const c = ttsGlobalCastDraft[idx];
          if (!c) return;
          try {
            const target = resolveActiveCastTarget();
            const activeSpec = getActiveSpeechModelSpecClient();
            const mEntry = (c.speechTagsByModel && c.speechTagsByModel[activeSpec.id]) || {};
            await previewTtsVoiceItem({
              text: '안녕하세요. 이 목소리와 말투로 대사를 들려드릴게요.',
              kind: 'dialogue',
              speaker: c.name,
              gender: c.gender,
              voiceId: c.voiceId,
              toneTag: mEntry.dialogueTag || c.dialogueToneTag,
              instruction: mEntry.dialogueInstruction || c.dialogueInstruction || '',
              botKey: target.targetKey !== '__global__' ? target.targetKey : '',
            });
          } catch (err) { toast('미리듣기 실패: ' + err.message); }
          return;
        }
        const editBtn = e.target.closest('[data-ttsc-edit]');
        if (editBtn) {
          ttsGlobalCastEditIdx = Number(editBtn.getAttribute('data-ttsc-edit'));
          renderGlobalTtsCastBox();
          return;
        }
        const delBtn = e.target.closest('[data-ttsc-del]');
        if (delBtn) {
          const idx = Number(delBtn.getAttribute('data-ttsc-del'));
          if (idx >= 0 && idx < ttsGlobalCastDraft.length) {
            const nextDraft = ttsGlobalCastDraft.slice();
            nextDraft.splice(idx, 1);
            if (ttsGlobalCastEditIdx === idx) ttsGlobalCastEditIdx = null;
            else if (ttsGlobalCastEditIdx !== null && ttsGlobalCastEditIdx > idx) ttsGlobalCastEditIdx -= 1;
            try {
              await saveGlobalTtsCast(nextDraft);
              toast('등장인물 보이스 삭제됨');
            } catch (err) { toast('삭제 실패: ' + err.message); }
          }
        }
      });
    }

    refreshAllTtsPickers();
    renderVoiceProfilesManager();
    renderGlobalTtsCastBox();
  })();
  document.getElementById('saveTrBtn').onclick = async () => {
    const selEl = document.getElementById('trProfileSel');
    const selVal = selEl ? selEl.value : 'active';
    const isCustom = selVal === 'custom';
    const isActive = selVal === 'active';
    const profileId = isCustom
      ? 'custom'
      : (selVal.startsWith('maru:') ? selVal : (selVal.startsWith('profile:') ? selVal.slice(8) : 'active'));
    routerCfg.translator = {
      ...routerCfg.translator,
      useActiveProfile: isActive,
      profileId,
      autoTranslateOutput: document.getElementById('trAutoOut').checked,
      autoTranslateInput: document.getElementById('trAutoIn').checked,
      provider: document.getElementById('trProvider').value,
      providerType: document.getElementById('trType').value,
      baseUrl: document.getElementById('trUrl').value.trim(),
      apiKey: document.getElementById('trKey').value.trim(),
      model: document.getElementById('trModel').value.trim(),
      prompt: document.getElementById('trPrompt').value,
    };
    routerCfg = await api('/api/router/config', { method: 'POST', body: JSON.stringify(routerCfg) });
    syncToggleBadges();
    renderRouterUI();
    toast('번역 설정 저장됨');
  };

