// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! Router config, provider/model listing and LLM log endpoints.

#[allow(unused_imports)]
use super::*;

pub(crate) fn scalar_or_empty(v: Option<&Value>) -> Value {
    match v {
        None | Some(Value::Null) => Value::String(String::new()),
        Some(Value::String(s)) => Value::String(s.clone()),
        Some(other) => Value::String(other.to_string()),
    }
}

fn parse_opt_f64_field(v: Option<&Value>) -> Option<f64> {
    let val = v?;
    match val {
        Value::Null => None,
        Value::Number(n) => n.as_f64().filter(|x| x.is_finite()),
        Value::String(s) => {
            let trimmed = s.trim();
            if trimmed.is_empty() {
                None
            } else {
                trimmed.parse::<f64>().ok().filter(|x| x.is_finite())
            }
        }
        _ => None,
    }
}

fn parse_opt_u64_field(v: Option<&Value>) -> Option<u64> {
    let val = v?;
    match val {
        Value::Null => None,
        Value::Number(n) => n.as_u64().or_else(|| {
            n.as_f64()
                .filter(|x| x.is_finite() && *x >= 0.0)
                .map(|x| x.round() as u64)
        }),
        Value::String(s) => {
            let trimmed = s.trim();
            if trimmed.is_empty() {
                None
            } else {
                trimmed.parse::<u64>().ok().or_else(|| {
                    trimmed
                        .parse::<f64>()
                        .ok()
                        .filter(|x| x.is_finite() && *x >= 0.0)
                        .map(|x| x.round() as u64)
                })
            }
        }
        _ => None,
    }
}

fn normalize_route_target(raw: &str, cfg: &RelayConfig, allow_other_ax: bool) -> String {
    let s = raw.trim();
    if s.is_empty() || s == "inherit" {
        return "inherit".to_string();
    }
    if allow_other_ax && s == "otherAx" {
        return "otherAx".to_string();
    }
    if s.starts_with("maru:") || cfg.profiles.iter().any(|p| p.id == s) {
        return s.to_string();
    }
    "inherit".to_string()
}

fn parse_separate_param_slot(obj: &Map<String, Value>) -> SeparateParameterSlot {
    SeparateParameterSlot {
        temperature: parse_opt_f64_field(obj.get("temperature")),
        max_tokens: parse_opt_u64_field(obj.get("maxTokens").or_else(|| obj.get("max_tokens"))),
        top_p: parse_opt_f64_field(obj.get("topP").or_else(|| obj.get("top_p"))),
        min_p: parse_opt_f64_field(obj.get("minP").or_else(|| obj.get("min_p"))),
        top_k: parse_opt_u64_field(obj.get("topK").or_else(|| obj.get("top_k"))),
        frequency_penalty: parse_opt_f64_field(
            obj.get("frequencyPenalty")
                .or_else(|| obj.get("frequency_penalty")),
        ),
        presence_penalty: parse_opt_f64_field(
            obj.get("presencePenalty")
                .or_else(|| obj.get("presence_penalty")),
        ),
        repetition_penalty: parse_opt_f64_field(
            obj.get("repetitionPenalty")
                .or_else(|| obj.get("repetition_penalty")),
        ),
    }
}

pub(crate) async fn post_router_config(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    peer: PeerIp,
    body_bytes: bytes::Bytes,
) -> Response {
    if let Err(resp) = require_auth(&state, &headers, peer) {
        return resp;
    }
    let body: Value = if body_bytes.is_empty() {
        json!({})
    } else {
        match serde_json::from_slice(&body_bytes) {
            Ok(v) => v,
            Err(e) => {
                return json_response(
                    StatusCode::BAD_REQUEST,
                    json!({ "error": e.to_string() }),
                    &headers,
                );
            }
        }
    };

    let mut clear_tr_cache = false;
    let mut clear_tts_cache = false;
    let mut clear_embed_cache = false;
    let mut remote_toggles_changed = false;
    {
        let mut cfg = state.config.write().await;
        if let Some(arr) = body.get("profiles").and_then(|v| v.as_array()) {
            let old_map: HashMap<String, ModelProfile> = cfg
                .profiles
                .iter()
                .map(|p| (p.id.clone(), p.clone()))
                .collect();
            let now = now_ms();
            cfg.profiles = arr
                .iter()
                .map(|p| {
                    let id = p
                        .get("id")
                        .and_then(|v| v.as_str())
                        .filter(|s| !s.is_empty())
                        .map(str::to_string)
                        .unwrap_or_else(|| format!("prof-{now}"));
                    let prev = old_map.get(&id);
                    let provider_type = p
                        .get("providerType")
                        .and_then(|v| v.as_str())
                        .filter(|s| !s.is_empty())
                        .unwrap_or("openai_compat")
                        .to_string();
                    let base_url = p
                        .get("baseUrl")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string();
                    let raw_prov = p.get("provider").and_then(|v| v.as_str()).unwrap_or("");
                    let provider = detect_provider_preset_id(raw_prov, &provider_type, &base_url);
                    let req_key = p.get("apiKey").and_then(|v| v.as_str()).unwrap_or("");
                    let api_key = if !req_key.is_empty() {
                        req_key.to_string()
                    } else {
                        prev.map(|pr| pr.api_key.clone()).unwrap_or_default()
                    };
                    ModelProfile {
                        id,
                        name: p
                            .get("name")
                            .and_then(|v| v.as_str())
                            .unwrap_or("Model")
                            .to_string(),
                        provider: Some(provider),
                        provider_type,
                        base_url,
                        api_key,
                        model: p
                            .get("model")
                            .and_then(|v| v.as_str())
                            .unwrap_or("")
                            .to_string(),
                        temperature: scalar_or_empty(p.get("temperature")),
                        max_tokens: scalar_or_empty(p.get("maxTokens")),
                        override_mode: p
                            .get("overrideMode")
                            .and_then(|v| v.as_str())
                            .filter(|s| !s.is_empty())
                            .unwrap_or("off")
                            .to_string(),
                        system_override: p
                            .get("systemOverride")
                            .and_then(|v| v.as_str())
                            .unwrap_or("")
                            .to_string(),
                        extra: Default::default(),
                    }
                })
                .collect();
        }

        if let Some(ap) = body.get("activeProfileId").and_then(|v| v.as_str()) {
            cfg.active_profile_id = ap.to_string();
        }
        let has_sep_models = body
            .get("separateModels")
            .and_then(|v| v.as_object())
            .is_some();
        if let Some(sm) = body.get("separateModels").and_then(|v| v.as_object()) {
            let prev_tr = cfg.separate_models.translate.clone();
            if let Some(v) = sm.get("memory").and_then(Value::as_str) {
                cfg.separate_models.memory = normalize_route_target(v, &cfg, true);
            }
            if let Some(v) = sm.get("emotion").and_then(Value::as_str) {
                cfg.separate_models.emotion = normalize_route_target(v, &cfg, true);
            }
            if let Some(v) = sm.get("translate").and_then(Value::as_str) {
                cfg.separate_models.translate = normalize_route_target(v, &cfg, true);
            }
            if let Some(v) = sm
                .get("otherAx")
                .or_else(|| sm.get("other_ax"))
                .and_then(Value::as_str)
            {
                cfg.separate_models.other_ax = normalize_route_target(v, &cfg, false);
            }
            cfg.aux_profile_id = cfg.separate_models.other_ax.clone();
            if cfg.separate_models.translate != prev_tr {
                clear_tr_cache = true;
                if cfg.translator.profile_id != "custom" {
                    if cfg.separate_models.translate == "inherit" {
                        cfg.translator.profile_id = "active".to_string();
                        cfg.translator.use_active_profile = true;
                    } else if cfg.separate_models.translate != "otherAx" {
                        cfg.translator.profile_id = cfg.separate_models.translate.clone();
                        cfg.translator.use_active_profile = false;
                    }
                }
            }
        }
        if let Some(aux) = body.get("auxProfileId").and_then(|v| v.as_str()) {
            if !has_sep_models {
                cfg.aux_profile_id = normalize_route_target(aux, &cfg, false);
                cfg.separate_models.other_ax = cfg.aux_profile_id.clone();
            }
        }
        normalize_separate_models(&mut cfg);

        if let Some(enabled) = body
            .get("separateParametersEnabled")
            .and_then(Value::as_bool)
        {
            cfg.separate_parameters_enabled = enabled;
        }
        if let Some(sp) = body.get("separateParameters").and_then(Value::as_object) {
            if let Some(slot) = sp.get("memory").and_then(Value::as_object) {
                cfg.separate_parameters.memory = parse_separate_param_slot(slot);
            }
            if let Some(slot) = sp.get("emotion").and_then(Value::as_object) {
                cfg.separate_parameters.emotion = parse_separate_param_slot(slot);
            }
            if let Some(slot) = sp.get("translate").and_then(Value::as_object) {
                cfg.separate_parameters.translate = parse_separate_param_slot(slot);
            }
            if let Some(slot) = sp
                .get("otherAx")
                .or_else(|| sp.get("other_ax"))
                .and_then(Value::as_object)
            {
                cfg.separate_parameters.other_ax = parse_separate_param_slot(slot);
            }
        }

        if let Some(img_obj) = body.get("imageGen").and_then(|v| v.as_object()) {
            let prev_key = cfg.image_gen.api_key.clone();
            if let Ok(mut merged) = serde_json::to_value(&cfg.image_gen) {
                if let Some(m_obj) = merged.as_object_mut() {
                    for (k, v) in img_obj {
                        m_obj.insert(k.clone(), v.clone());
                    }
                    let req_k = img_obj.get("apiKey").and_then(|v| v.as_str()).unwrap_or("");
                    m_obj.insert(
                        "apiKey".to_string(),
                        Value::String(if req_k.is_empty() {
                            prev_key
                        } else {
                            req_k.to_string()
                        }),
                    );
                }
                let normalized = normalize_image_gen_config(&merged);
                if let Ok(next_img) = serde_json::from_value::<ImageGenConfig>(normalized) {
                    cfg.image_gen = next_img;
                }
            }
        }

        if let Some(tts_obj) = body.get("tts").and_then(|v| v.as_object()) {
            let prev_val =
                normalize_tts_config(&serde_json::to_value(&cfg.tts).unwrap_or(Value::Null));
            let prev_key = cfg.tts.api_key.clone();
            if let Some(mut m_obj) = prev_val.as_object().cloned() {
                let prev_chars = m_obj.get("characters").cloned();
                let prev_bot_chars = m_obj.get("botCharacters").cloned();
                let prev_voice_profiles = m_obj.get("voiceProfiles").cloned();
                for (k, v) in tts_obj {
                    m_obj.insert(k.clone(), v.clone());
                }
                if !tts_obj.get("characters").is_some_and(Value::is_array) {
                    if let Some(pc) = prev_chars {
                        m_obj.insert("characters".to_string(), pc);
                    }
                }
                if !tts_obj.get("botCharacters").is_some_and(Value::is_object) {
                    if let Some(pbc) = prev_bot_chars {
                        m_obj.insert("botCharacters".to_string(), pbc);
                    }
                }
                if !tts_obj.get("voiceProfiles").is_some_and(Value::is_object) {
                    if let Some(pvp) = prev_voice_profiles {
                        m_obj.insert("voiceProfiles".to_string(), pvp);
                    }
                }
                let req_k = tts_obj.get("apiKey").and_then(|v| v.as_str()).unwrap_or("");
                m_obj.insert(
                    "apiKey".to_string(),
                    Value::String(if req_k.is_empty() {
                        prev_key
                    } else {
                        req_k.to_string()
                    }),
                );
                m_obj.insert("chatCharacters".to_string(), json!({}));
                let normalized = normalize_tts_config(&Value::Object(m_obj));
                if let Ok(next_tts) = serde_json::from_value::<TtsConfig>(normalized) {
                    cfg.tts = next_tts;
                    clear_tts_cache = true;
                }
            }
        }

        if let Some(dp) = body.get("directPresetId").and_then(|v| v.as_str()) {
            cfg.direct_preset_id = dp.to_string();
        }
        if let Some(hm) = body.get("directHistoryMode").and_then(|v| v.as_str()) {
            cfg.direct_history_mode = normalize_direct_history_mode(hm);
        }
        if let Some(pm) = body.get("directPipelineMode").and_then(|v| v.as_str()) {
            cfg.direct_pipeline_mode = normalize_direct_pipeline_mode(pm);
        }
        if let Some(ge) = body.get("directGuardsEnabled").and_then(|v| v.as_bool()) {
            cfg.direct_guards_enabled = ge;
        }
        if let Some(rtv) = body.get("remoteToggleValues").and_then(|v| v.as_object()) {
            cfg.remote_toggle_values.clear();
            for (k, v) in rtv {
                if !k.is_empty() {
                    let s = match v {
                        Value::Null => String::new(),
                        Value::String(st) => st.clone(),
                        other => other.to_string(),
                    };
                    cfg.remote_toggle_values.insert(k.clone(), s);
                }
            }
            remote_toggles_changed = true;
        }
        if let Some(pts) = body.get("presetToggles").and_then(|v| v.as_array()) {
            let now = now_ms();
            cfg.preset_toggles = pts
                .iter()
                .map(|pt| {
                    let mut m = Map::new();
                    m.insert(
                        "id".into(),
                        json!(pt
                            .get("id")
                            .and_then(|v| v.as_str())
                            .filter(|s| !s.is_empty())
                            .map(str::to_string)
                            .unwrap_or_else(|| format!("pt-{now}"))),
                    );
                    m.insert(
                        "name".into(),
                        json!(pt
                            .get("name")
                            .and_then(|v| v.as_str())
                            .filter(|s| !s.is_empty())
                            .unwrap_or("프롬프트 프리셋")),
                    );
                    m.insert(
                        "enabled".into(),
                        json!(pt.get("enabled").and_then(|v| v.as_bool()) != Some(false)),
                    );
                    m.insert(
                        "syntax".into(),
                        json!(pt.get("syntax").and_then(|v| v.as_str()).unwrap_or("")),
                    );
                    if let Some(pp) = pt
                        .get("parentPresetId")
                        .and_then(|v| v.as_str())
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                    {
                        m.insert("parentPresetId".into(), json!(pp));
                    }
                    Value::Object(m)
                })
                .collect();
        }

        if let Some(tr_obj) = body.get("translator").and_then(|v| v.as_object()) {
            let prev_key = cfg.translator.api_key.clone();
            if let Ok(mut merged) = serde_json::to_value(&cfg.translator) {
                if let Some(m_obj) = merged.as_object_mut() {
                    for (k, v) in tr_obj {
                        m_obj.insert(k.clone(), v.clone());
                    }
                    let req_k = tr_obj.get("apiKey").and_then(|v| v.as_str()).unwrap_or("");
                    m_obj.insert(
                        "apiKey".to_string(),
                        Value::String(if req_k.is_empty() {
                            prev_key
                        } else {
                            req_k.to_string()
                        }),
                    );
                    m_obj.remove("profileModelOverride");
                }
                match serde_json::from_value(merged) {
                    Ok(next_tr) => {
                        cfg.translator = next_tr;
                        if !has_sep_models {
                            let tr_pid = cfg.translator.profile_id.trim().to_string();
                            if tr_pid.starts_with("maru:") {
                                cfg.separate_models.translate = tr_pid;
                            } else if tr_pid == "active" {
                                cfg.separate_models.translate = "inherit".to_string();
                            }
                        }
                        clear_tr_cache = true;
                    }
                    Err(e) => {
                        tracing::warn!("[Router] translator 설정 역직렬화 실패: {e}");
                    }
                }
            }
        }

        if let Some(emb_obj) = body.get("embedding").and_then(|v| v.as_object()) {
            let prev_key = cfg.embedding.api_key.clone();
            if let Ok(mut merged) = serde_json::to_value(&cfg.embedding) {
                if let Some(m_obj) = merged.as_object_mut() {
                    for (k, v) in emb_obj {
                        if k == "url" {
                            m_obj.insert("baseUrl".to_string(), v.clone());
                        } else if k == "key" {
                            m_obj.insert("apiKey".to_string(), v.clone());
                        } else if k == "timeout" {
                            m_obj.insert("timeoutMs".to_string(), v.clone());
                        } else {
                            m_obj.insert(k.clone(), v.clone());
                        }
                    }
                    let clear_key = emb_obj
                        .get("clearKey")
                        .and_then(Value::as_bool)
                        .unwrap_or(false);
                    let req_k = emb_obj
                        .get("apiKey")
                        .or_else(|| emb_obj.get("key"))
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .trim();
                    m_obj.insert(
                        "apiKey".to_string(),
                        Value::String(if clear_key {
                            String::new()
                        } else if req_k.is_empty() {
                            prev_key
                        } else {
                            req_k.to_string()
                        }),
                    );
                    m_obj.remove("clearKey");
                    m_obj.remove("hasKey");
                    m_obj.remove("keyPreview");
                    m_obj.remove("configured");
                }
                match serde_json::from_value::<EmbeddingConfig>(merged) {
                    Ok(mut next_emb) => {
                        normalize_embedding_config(&mut next_emb);
                        cfg.embedding = next_emb;
                        clear_embed_cache = true;
                    }
                    Err(e) => {
                        tracing::warn!("[Router] embedding 설정 역직렬화 실패: {e}");
                    }
                }
            }
        }
    }

    if clear_tr_cache {
        state
            .translation_cache
            .lock()
            .expect("tr cache lock")
            .clear();
    }
    if clear_tts_cache {
        state.tts_provider.clear_cache();
    }
    if clear_embed_cache {
        state.embedding.clear_cache();
    }
    let (mut sanitized, cfg_snapshot) = {
        let presets = state.presets.read().await;
        let mut cfg = state.config.write().await;
        presets.sync_direct_preset_toggles(&mut cfg);
        (
            state.sanitize_full_config_with_presets(&cfg, &presets),
            cfg.clone(),
        )
    };
    state.persist_config().await;
    if remote_toggles_changed {
        crate::module_routes::schedule_surface_refresh(&state, 50, false);
    }
    let maru_payload = state.maru_ui_payload(&cfg_snapshot).await;
    if let Some(obj) = sanitized.as_object_mut() {
        obj.insert("maru".to_string(), maru_payload);
    }
    json_response(StatusCode::OK, sanitized, &headers)
}

pub(crate) async fn get_router_providers(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    peer: PeerIp,
) -> Response {
    if let Err(resp) = require_auth(&state, &headers, peer) {
        return resp;
    }
    json_response(
        StatusCode::OK,
        json!({
            "ok": true,
            "providers": list_provider_presets(),
            "embeddingProviders": list_embedding_provider_presets(),
        }),
        &headers,
    )
}

pub(crate) async fn post_router_models(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    peer: PeerIp,
    body_bytes: bytes::Bytes,
) -> Response {
    if let Err(resp) = require_auth(&state, &headers, peer) {
        return resp;
    }
    let body: Value = if body_bytes.is_empty() {
        json!({})
    } else {
        match serde_json::from_slice(&body_bytes) {
            Ok(v) => v,
            Err(e) => {
                return json_response(
                    StatusCode::BAD_REQUEST,
                    json!({ "error": e.to_string() }),
                    &headers,
                );
            }
        }
    };

    let provider = body.get("provider").and_then(|v| v.as_str()).unwrap_or("");
    let provider_type = body
        .get("providerType")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let base_url = body.get("baseUrl").and_then(|v| v.as_str()).unwrap_or("");

    let target = body.get("target").and_then(|v| v.as_str()).unwrap_or("");
    let mut api_key = body
        .get("apiKey")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    if api_key.is_empty() {
        let cfg = state.config.read().await;
        if target == "embedding" {
            let stored_url = effective_embed_url_for_origin(&cfg.embedding);
            let draft_url = if base_url.trim().is_empty() {
                risumote_router::embedding::resolve_embed_base_url(
                    &canonical_embed_provider(provider),
                    "",
                )
            } else {
                base_url.trim().to_string()
            };
            if let Err(msg) =
                same_embed_origin_or_no_key(&cfg.embedding.api_key, &stored_url, &draft_url)
            {
                return json_response(StatusCode::BAD_REQUEST, json!({ "error": msg }), &headers);
            }
            api_key = cfg.embedding.api_key.clone();
        } else {
            let stored_quad = if target == "translator" {
                Some((
                    cfg.translator.api_key.clone(),
                    cfg.translator.base_url.clone(),
                    String::new(),
                    cfg.translator.provider_type.clone(),
                ))
            } else if let Some(pid) = body.get("profileId").and_then(|v| v.as_str()) {
                cfg.profiles.iter().find(|p| p.id == pid).map(|p| {
                    (
                        p.api_key.clone(),
                        p.base_url.clone(),
                        p.provider.clone().unwrap_or_default(),
                        p.provider_type.clone(),
                    )
                })
            } else {
                None
            };
            if let Some((stored_key, stored_url, stored_prov, stored_ptype)) = stored_quad {
                let trimmed_req_url = base_url.trim();
                let effective_stored_url = if !stored_url.trim().is_empty() {
                    stored_url.clone()
                } else {
                    let stored_pid =
                        detect_provider_preset_id(&stored_prov, &stored_ptype, &stored_url);
                    list_provider_presets()
                        .into_iter()
                        .find(|pr| {
                            pr.get("id").and_then(Value::as_str) == Some(stored_pid.as_str())
                        })
                        .and_then(|pr| {
                            pr.get("endpoint")
                                .and_then(Value::as_str)
                                .map(str::to_string)
                        })
                        .unwrap_or_default()
                };
                let same_origin = trimmed_req_url.is_empty()
                    || match (
                        risumote_core::security::http_origin_tuple(trimmed_req_url),
                        risumote_core::security::http_origin_tuple(&effective_stored_url),
                    ) {
                        (Some(req_o), Some(st_o)) => req_o == st_o,
                        (None, None) => true,
                        _ => false,
                    };
                if !same_origin && !stored_key.is_empty() {
                    return json_response(
                        StatusCode::BAD_REQUEST,
                        json!({ "error": "저장된 API 키를 다른 주소로 전송할 수 없습니다. API 키를 직접 입력해 주세요." }),
                        &headers,
                    );
                }
                api_key = stored_key;
            }
        }
    }

    let models_res = if target == "embedding" {
        fetch_embedding_models(state.llm.http(), provider, base_url, &api_key).await
    } else {
        fetch_provider_models(
            state.llm.http(),
            provider,
            provider_type,
            base_url,
            &api_key,
        )
        .await
    };
    match models_res {
        Ok(res) => json_response(
            StatusCode::OK,
            json!({
                "ok": true,
                "models": res.models,
                "source": res.source,
                "provider": res.provider,
            }),
            &headers,
        ),
        Err(e) => json_response(
            StatusCode::BAD_REQUEST,
            json!({ "error": e.to_string() }),
            &headers,
        ),
    }
}

pub(crate) async fn get_logs(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    peer: PeerIp,
) -> Response {
    if let Err(resp) = require_auth(&state, &headers, peer) {
        return resp;
    }
    let lore = state.current_lore_entries().await;
    let (summary, logs) = state.request_logs.list_with_summary(&lore);
    json_response(
        StatusCode::OK,
        json!({
            "ok": true,
            "max": REQUEST_LOG_MAX,
            "summary": summary,
            "logs": logs,
        }),
        &headers,
    )
}

pub(crate) async fn delete_logs(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    peer: PeerIp,
) -> Response {
    if let Err(resp) = require_auth(&state, &headers, peer) {
        return resp;
    }
    let summary = state.request_logs.clear();
    json_response(
        StatusCode::OK,
        json!({ "ok": true, "summary": summary }),
        &headers,
    )
}

pub(crate) async fn get_log_detail(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    peer: PeerIp,
    AxumPath(req_id): AxumPath<String>,
) -> Response {
    if let Err(resp) = require_auth(&state, &headers, peer) {
        return resp;
    }
    let lore = state.current_lore_entries().await;
    match state.request_logs.get_detail(&req_id, &lore) {
        Some(log) => json_response(StatusCode::OK, json!({ "ok": true, "log": log }), &headers),
        None => json_response(
            StatusCode::NOT_FOUND,
            json!({ "error": "요청 로그를 찾을 수 없습니다." }),
            &headers,
        ),
    }
}

pub(crate) async fn get_maru_status(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    peer: PeerIp,
) -> Response {
    if let Err(resp) = require_auth(&state, &headers, peer) {
        return resp;
    }
    let cfg = state.config.read().await.clone();
    let maru = state.maru_ui_payload(&cfg).await;
    json_response(
        StatusCode::OK,
        json!({ "ok": true, "maru": maru }),
        &headers,
    )
}

pub(crate) async fn post_maru_sync(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    peer: PeerIp,
) -> Response {
    if let Err(resp) = require_auth(&state, &headers, peer) {
        return resp;
    }
    let (pc_conn, pc_seen) = {
        let rt = state.runtime.read().await;
        (rt.pc_connected, rt.pc_last_seen)
    };
    if state.rpc.is_connected(pc_conn, pc_seen) {
        let _ = state.plugins.sync_pc_plugins().await;
        let _ = state.plugins.flush_dirty_store_ops().await;
    }
    let _ = state.plugins.reload_maru().await;
    let (mut sanitized, cfg_snapshot) = {
        let presets = state.presets.read().await;
        let cfg = state.config.read().await;
        (
            state.sanitize_full_config_with_presets(&cfg, &presets),
            cfg.clone(),
        )
    };
    let maru = state.maru_ui_payload(&cfg_snapshot).await;
    if let Some(obj) = sanitized.as_object_mut() {
        obj.insert("maru".to_string(), maru.clone());
    }
    json_response(
        StatusCode::OK,
        json!({ "ok": true, "maru": maru, "config": sanitized }),
        &headers,
    )
}
