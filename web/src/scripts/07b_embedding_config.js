// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
  // ===== Embedding Connection UI =====
  const OLLAMA_DEFAULT_EMBED_URL = 'http://localhost:11434/api/embed';
  let embLastProvider = '';

  function getEmbedProviderMeta(pid) {
    const list = Array.isArray(EMBEDDING_PROVIDERS) ? EMBEDDING_PROVIDERS : [];
    const target = String(pid || 'openai').trim().toLowerCase();
    return list.find((p) => p.id === target) || list.find((p) => p.id === 'openai') || list[0] || {
      id: 'openai',
      label: 'OpenAI',
      endpoint: '',
      placeholder: 'https://api.openai.com/v1',
      defaultModel: 'text-embedding-3-small',
      allowEmptyKey: false,
      keyType: 'api_key',
      builtinModels: [],
    };
  }

  function populateEmbedProviderSelect() {
    const sel = document.getElementById('embProvider');
    if (!sel || sel.options.length) return;
    const list = Array.isArray(EMBEDDING_PROVIDERS) ? EMBEDDING_PROVIDERS : [];
    sel.innerHTML = list.map((p) => '<option value="' + esc(p.id) + '">' + esc(p.label) + '</option>').join('');
  }
  populateEmbedProviderSelect();

  function syncEmbedProviderFields(pid, opts = {}) {
    const meta = getEmbedProviderMeta(pid);
    const urlEl = document.getElementById('embUrl');
    const keyWrap = document.getElementById('embKeyWrap');
    const keyLabel = document.getElementById('embKeyLabel');
    const keyEl = document.getElementById('embKey');
    const vertexEl = document.getElementById('embVertexKey');
    const modelEl = document.getElementById('embModel');
    const hintEl = document.getElementById('embProviderHint');
    const saved = (routerCfg && routerCfg.embedding && typeof routerCfg.embedding === 'object') ? routerCfg.embedding : {};

    if (opts.onChange && urlEl) {
      if (embLastProvider !== 'ollama' && meta.id === 'ollama') {
        if (!urlEl.value.trim()) urlEl.value = OLLAMA_DEFAULT_EMBED_URL;
      } else if (embLastProvider === 'ollama' && meta.id !== 'ollama') {
        if (urlEl.value.trim() === OLLAMA_DEFAULT_EMBED_URL) urlEl.value = '';
      }
      if (modelEl && meta.defaultModel) {
        const prevMeta = getEmbedProviderMeta(embLastProvider);
        const curModel = modelEl.value.trim();
        if (!curModel || (prevMeta && curModel === prevMeta.defaultModel)) {
          modelEl.value = meta.defaultModel;
        }
      }
    }
    embLastProvider = meta.id;

    if (urlEl) {
      urlEl.placeholder = meta.placeholder || '비워두면 기본 주소';
    }
    if (modelEl) {
      modelEl.placeholder = meta.defaultModel || '모델 ID 입력';
    }
    const isKeyless = Boolean(meta.allowEmptyKey) && meta.id !== 'custom';
    const isVertex = meta.id === 'vertex' || meta.keyType === 'service_account_json';
    if (keyWrap) {
      keyWrap.style.display = isKeyless ? 'none' : '';
    }
    if (keyLabel) {
      if (isVertex) {
        keyLabel.textContent = 'Vertex 서비스 계정 JSON 키 (PC 로컬 파일에만 저장, 비우면 기존 유지)';
      } else if (meta.id === 'custom') {
        keyLabel.textContent = 'API 키 (선택 · 로컬/무인증 서버는 비워도 됨, 비우면 기존 유지)';
      } else {
        keyLabel.textContent = 'API 키 (PC 로컬 파일에만 저장, 비우면 기존 유지)';
      }
    }
    if (keyEl && vertexEl) {
      keyEl.style.display = isVertex ? 'none' : '';
      vertexEl.style.display = isVertex ? '' : 'none';
      const savedHint = saved.hasKey ? ('저장됨: ' + saved.keyPreview + ' (비우면 유지)') : '';
      keyEl.placeholder = savedHint || (meta.id === 'custom' ? '필요 시 입력' : 'sk-...');
      vertexEl.placeholder = savedHint || '{"client_email":"...","private_key":"-----BEGIN PRIVATE KEY-----..."}';
    }
    if (hintEl) {
      if (meta.id === 'ollama') {
        hintEl.textContent = '로컬 Ollama는 /api/embed(실패 시 /api/embeddings)를 사용하며 API 키가 필요 없습니다.';
      } else if (meta.id === 'lmstudio') {
        hintEl.textContent = '로컬 LM Studio는 http://localhost:1234/v1/embeddings를 사용하며 API 키가 필요 없습니다.';
      } else if (meta.id === 'vertex') {
        hintEl.textContent = 'Google Cloud 서비스 계정 JSON과 전체 predict 엔드포인트 URL을 입력하세요.';
      } else if (meta.id === 'cohere') {
        hintEl.textContent = 'Cohere v2 임베딩(/v2/embed · float) 엔드포인트를 사용합니다.';
      } else if (meta.id === 'gemini') {
        hintEl.textContent = 'Google Gemini embedContent API를 사용합니다.';
      } else {
        hintEl.textContent = '';
      }
    }

    if (Array.isArray(meta.builtinModels) && meta.builtinModels.length) {
      setModelPickList('embModelPick', 'embModelStatus', meta.builtinModels, meta.label + ' 권장 임베딩 모델 ' + meta.builtinModels.length + '개');
    } else {
      setModelPickList('embModelPick', 'embModelStatus', [], meta.modelsUrl || meta.modelsPath ? '🔄 모델 불러오기 버튼으로 사용 가능한 모델을 조회할 수 있습니다.' : '');
    }
  }

  function updateEmbeddingStatusBadge(st) {
    const badge = document.getElementById('embStatusBadge');
    const statsEl = document.getElementById('embStatsHint');
    if (badge) {
      const ready = Boolean(st && st.configured);
      badge.textContent = ready ? '연결됨' : '미사용';
      badge.style.color = ready ? 'var(--ok, #16a34a)' : '';
      badge.style.borderColor = ready ? 'var(--ok, #16a34a)' : '';
    }
    if (statsEl && st && typeof st.totalCalls === 'number') {
      statsEl.textContent =
        '호출 ' + st.totalCalls + '회 · 캐시 히트 ' + (st.cacheHits || 0) + '회 · 캐시 벡터 ' + (st.cacheSize || 0) + '개' +
        (st.lastDims ? (' · 마지막 ' + st.lastDims + '차원 (' + (st.lastStatus || 'idle') + ')') : '');
    }
  }

  async function refreshEmbeddingStatus() {
    try {
      const st = await api('/api/embedding/status');
      updateEmbeddingStatusBadge(st);
    } catch (_) {}
  }

  function hydrateEmbeddingConfigUI() {
    if (!routerCfg) return;
    populateEmbedProviderSelect();
    const emb = (routerCfg.embedding && typeof routerCfg.embedding === 'object') ? routerCfg.embedding : {};
    const prov = String(emb.provider || 'openai').trim().toLowerCase() || 'openai';
    const provEl = document.getElementById('embProvider');
    const urlEl = document.getElementById('embUrl');
    const keyEl = document.getElementById('embKey');
    const vertexEl = document.getElementById('embVertexKey');
    const modelEl = document.getElementById('embModel');
    const timeoutEl = document.getElementById('embTimeout');

    if (provEl) provEl.value = getEmbedProviderMeta(prov).id;
    if (urlEl) urlEl.value = emb.baseUrl || '';
    if (keyEl) keyEl.value = '';
    if (vertexEl) vertexEl.value = '';
    if (modelEl) modelEl.value = emb.model || '';
    if (timeoutEl) timeoutEl.value = emb.timeoutMs || 30000;

    embLastProvider = getEmbedProviderMeta(prov).id;
    syncEmbedProviderFields(embLastProvider, { onChange: false });
    updateEmbeddingStatusBadge(emb);
    void refreshEmbeddingStatus();
  }

  function collectEmbeddingFormPayload() {
    const prov = document.getElementById('embProvider')?.value || 'openai';
    const meta = getEmbedProviderMeta(prov);
    const isVertex = meta.id === 'vertex' || meta.keyType === 'service_account_json';
    const rawKey = isVertex
      ? (document.getElementById('embVertexKey')?.value || '').trim()
      : (document.getElementById('embKey')?.value || '').trim();
    return {
      provider: meta.id,
      baseUrl: (document.getElementById('embUrl')?.value || '').trim(),
      apiKey: rawKey,
      model: (document.getElementById('embModel')?.value || '').trim(),
      timeoutMs: Math.max(1000, Math.min(600000, Number(document.getElementById('embTimeout')?.value) || 30000)),
    };
  }

  (function bindEmbeddingUiEvents() {
    const provSel = document.getElementById('embProvider');
    if (provSel) {
      provSel.onchange = (e) => {
        syncEmbedProviderFields(e.target.value, { onChange: true });
      };
    }
    const modelPick = document.getElementById('embModelPick');
    if (modelPick) {
      modelPick.onchange = (e) => {
        const val = e.target.value;
        if (!val) return;
        const modelEl = document.getElementById('embModel');
        if (modelEl) modelEl.value = val;
        toast('임베딩 모델 선택됨: ' + val);
      };
    }
    const loadBtn = document.getElementById('embLoadModelsBtn');
    if (loadBtn) {
      loadBtn.onclick = async () => {
        const st = document.getElementById('embModelStatus');
        const draft = collectEmbeddingFormPayload();
        loadBtn.disabled = true;
        if (st) st.textContent = '임베딩 모델 목록을 불러오는 중...';
        try {
          const r = await api('/api/router/models', {
            method: 'POST',
            body: JSON.stringify({
              provider: draft.provider,
              providerType: draft.provider === 'gemini' ? 'gemini' : 'openai_compat',
              baseUrl: draft.baseUrl,
              apiKey: draft.apiKey,
              target: 'embedding',
            }),
          });
          const models = r.models || [];
          setModelPickList('embModelPick', 'embModelStatus', models, models.length + '개 모델을 불러왔습니다.');
          toast(models.length + '개 모델 불러옴');
        } catch (e) {
          if (st) st.textContent = '⚠️ ' + (e && e.message ? e.message : '불러오기 실패');
          toast('모델 불러오기 실패: ' + (e && e.message ? e.message : '오류'));
        } finally {
          loadBtn.disabled = false;
        }
      };
    }
    const saveBtn = document.getElementById('saveEmbBtn');
    if (saveBtn) {
      saveBtn.onclick = async () => {
        saveBtn.disabled = true;
        try {
          const payload = collectEmbeddingFormPayload();
          routerCfg = await api('/api/router/config', {
            method: 'POST',
            body: JSON.stringify({ embedding: payload }),
          });
          renderRouterUI();
          const stEl = document.getElementById('embTestStatus');
          if (stEl) stEl.textContent = '설정이 저장되었습니다.';
          toast('임베딩 설정 저장됨');
        } catch (e) {
          toast('저장 실패: ' + (e && e.message ? e.message : '오류'));
        } finally {
          saveBtn.disabled = false;
        }
      };
    }
    const testBtn = document.getElementById('testEmbBtn');
    if (testBtn) {
      testBtn.onclick = async () => {
        const stEl = document.getElementById('embTestStatus');
        const draft = collectEmbeddingFormPayload();
        testBtn.disabled = true;
        if (stEl) {
          stEl.style.color = '';
          stEl.textContent = '임베딩 연결 테스트 중...';
        }
        try {
          const r = await api('/api/embedding/test', {
            method: 'POST',
            body: JSON.stringify({ embedding: draft }),
          });
          if (r && r.ok) {
            if (stEl) {
              stEl.style.color = 'var(--ok, #16a34a)';
              stEl.textContent = '✅ 연결 성공 · ' + (r.dims || 0) + '차원 · ' + (r.latencyMs || 0) + 'ms';
            }
            toast('임베딩 연결 성공 (' + (r.dims || 0) + '차원)');
          } else {
            if (stEl) {
              stEl.style.color = 'var(--danger, #dc2626)';
              stEl.textContent = '⚠️ 벡터를 받지 못했습니다.';
            }
          }
        } catch (e) {
          const msg = e && e.message ? e.message : '연결 실패';
          if (stEl) {
            stEl.style.color = 'var(--danger, #dc2626)';
            stEl.textContent = '⚠️ 연결 실패 · ' + msg;
          }
          toast('임베딩 연결 실패: ' + msg);
        } finally {
          testBtn.disabled = false;
          void refreshEmbeddingStatus();
        }
      };
    }
    const clearBtn = document.getElementById('clearEmbCacheBtn');
    if (clearBtn) {
      clearBtn.onclick = async () => {
        clearBtn.disabled = true;
        try {
          const r = await api('/api/embedding/cache/clear', { method: 'POST', body: '{}' });
          toast('임베딩 캐시 ' + (r && r.cleared ? r.cleared : 0) + '건 비움');
          await refreshEmbeddingStatus();
        } catch (e) {
          toast('캐시 비우기 실패: ' + (e && e.message ? e.message : '오류'));
        } finally {
          clearBtn.disabled = false;
        }
      };
    }
  })();
