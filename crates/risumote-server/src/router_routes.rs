// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! Phase 2 HTTP routes: OpenAI proxy (`/v1/*`), router config/models, logs, and translation.

use std::collections::HashMap;
use std::convert::Infallible;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use axum::body::Body;
use axum::extract::{Path as AxumPath, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use bytes::Bytes;
use futures_util::stream::StreamExt;
use risumote_core::config::{
    normalize_direct_history_mode, normalize_direct_pipeline_mode, ImageGenConfig, ModelProfile,
    TtsConfig,
};
use risumote_core::security::{
    extract_request_token, is_loopback_address, is_loopback_host_header, is_trusted_origin,
    safe_token_equal,
};
use risumote_media::{normalize_image_gen_config, normalize_tts_config};
use risumote_prompt::sanitize_araya_openai_messages;
use risumote_router::llm::{call_llm_non_stream, start_openai_passthrough, LlmCallOptions};
use risumote_router::logs::REQUEST_LOG_MAX;
use risumote_router::messages::{
    apply_prompt_override, map_usage_to_openai, parse_optional_number,
};
use risumote_router::providers::{
    detect_provider_preset_id, fetch_provider_models, list_provider_presets,
};
use risumote_router::translator::{
    is_valid_translation_key, translate_segments, translate_text, TRANSLATION_MAX_SEGMENTS,
    TRANSLATION_MAX_TOTAL_CHARS,
};
use serde_json::{json, Map, Value};

use crate::routes::{
    apply_cors, header_str, json_response, json_response_with_headers, require_auth, PeerIp,
};
use crate::state::{now_ms, random_hex, AppState};

fn has_forwarded_headers(headers: &HeaderMap) -> bool {
    const FORWARD_HEADERS: &[&str] = &[
        "forwarded",
        "x-forwarded-for",
        "x-forwarded-host",
        "x-real-ip",
        "cf-connecting-ip",
    ];
    FORWARD_HEADERS.iter().any(|h| headers.contains_key(*h))
}

pub(crate) fn require_proxy_auth(
    state: &AppState,
    req_headers: &HeaderMap,
    peer: &PeerIp,
) -> Result<(), Response> {
    let ip = peer.0.as_str();
    if state.auth_limiter.is_blocked(ip) {
        return Err(json_response_with_headers(
            StatusCode::TOO_MANY_REQUESTS,
            json!({ "error": { "message": "Too many failed authentication attempts", "type": "rate_limit_error" } }),
            req_headers,
            &[("Retry-After", "60")],
        ));
    }

    let provided = extract_request_token(
        header_str(req_headers, "x-risumote-token")
            .or_else(|| header_str(req_headers, "x-risustand-token")),
        header_str(req_headers, "authorization"),
    );
    let origin = header_str(req_headers, "origin");
    let host = header_str(req_headers, "host");
    let local_direct_exempt = is_loopback_address(ip)
        && is_loopback_host_header(host)
        && !has_forwarded_headers(req_headers);

    if !provided.is_empty() {
        if safe_token_equal(&provided, &state.token) {
            state.auth_limiter.reset(ip);
            return Ok(());
        }
        if local_direct_exempt {
            if let Some(orig) = origin {
                if !is_trusted_origin(Some(orig), host) {
                    return Err(json_response(
                        StatusCode::FORBIDDEN,
                        json!({ "error": { "message": "Forbidden cross-origin request", "type": "auth_error" } }),
                        req_headers,
                    ));
                }
            }
            return Ok(());
        }
        state.auth_limiter.record_failure(ip);
        return Err(json_response(
            StatusCode::UNAUTHORIZED,
            json!({ "error": { "message": "Unauthorized: Invalid token for remote proxy access", "type": "auth_error" } }),
            req_headers,
        ));
    }

    if local_direct_exempt {
        if let Some(orig) = origin {
            if !is_trusted_origin(Some(orig), host) {
                return Err(json_response(
                    StatusCode::FORBIDDEN,
                    json!({ "error": { "message": "Forbidden cross-origin request", "type": "auth_error" } }),
                    req_headers,
                ));
            }
        }
        return Ok(());
    }

    state.auth_limiter.record_failure(ip);
    Err(json_response(
        StatusCode::UNAUTHORIZED,
        json!({ "error": { "message": "Unauthorized: Bearer token required for remote proxy access", "type": "auth_error" } }),
        req_headers,
    ))
}

pub(crate) async fn get_v1_models(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    peer: PeerIp,
) -> Response {
    if let Err(resp) = require_proxy_auth(&state, &headers, &peer) {
        return resp;
    }
    let mut data = vec![json!({
        "id": "risumote-router",
        "object": "model",
        "owned_by": "risumote",
    })];
    if let Some(active) = state.active_profile().await {
        data.push(json!({
            "id": active.model,
            "object": "model",
            "owned_by": active.provider_type,
        }));
    }
    json_response(
        StatusCode::OK,
        json!({ "object": "list", "data": data }),
        &headers,
    )
}

pub(crate) async fn post_v1_chat_completions(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    peer: PeerIp,
    body_bytes: bytes::Bytes,
) -> Response {
    if let Err(resp) = require_proxy_auth(&state, &headers, &peer) {
        return resp;
    }
    let req_body: Value = if body_bytes.is_empty() {
        json!({})
    } else {
        match serde_json::from_slice(&body_bytes) {
            Ok(v) => v,
            Err(e) => {
                return json_response(
                    StatusCode::BAD_GATEWAY,
                    json!({ "error": { "message": e.to_string(), "type": "proxy_error" } }),
                    &headers,
                );
            }
        }
    };

    let Some(profile) = state.active_profile().await else {
        return json_response(
            StatusCode::BAD_REQUEST,
            json!({
                "error": {
                    "message": "RisuMote 릴레이 라우터에 활성화된 모델 프로필이 없습니다. 모바일 [모델/번역] 탭에서 프로필을 선택해 주세요.",
                    "type": "configuration_error",
                }
            }),
            &headers,
        );
    };

    let guards_enabled = state.config.read().await.direct_guards_enabled;
    let raw_msgs = req_body
        .get("messages")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    let sanitized_msgs = if guards_enabled {
        sanitize_araya_openai_messages(&raw_msgs)
    } else {
        raw_msgs
    };
    let messages = apply_prompt_override(&sanitized_msgs, &profile);
    let want_stream = req_body
        .get("stream")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let lore_entries = state.current_lore_entries().await;

    if want_stream && profile.provider_type == "openai_compat" {
        match start_openai_passthrough(
            &state.llm,
            &profile,
            &req_body,
            &messages,
            state.port,
            state.request_logs.clone(),
            lore_entries,
        )
        .await
        {
            Ok(stream_state) => {
                let mut out_headers = HeaderMap::new();
                out_headers.insert(
                    header::CONTENT_TYPE,
                    HeaderValue::from_static("text/event-stream; charset=utf-8"),
                );
                out_headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
                out_headers.insert(header::CONNECTION, HeaderValue::from_static("keep-alive"));
                apply_cors(&headers, &mut out_headers);
                return (StatusCode::OK, out_headers, Body::from_stream(stream_state))
                    .into_response();
            }
            Err((status_u16, msg)) => {
                let st = StatusCode::from_u16(status_u16).unwrap_or(StatusCode::BAD_GATEWAY);
                return json_response(
                    st,
                    json!({ "error": { "message": msg, "type": "upstream_error" } }),
                    &headers,
                );
            }
        }
    }

    let opts = LlmCallOptions {
        source: "proxy".to_string(),
        stream: want_stream,
        temperature: parse_optional_number(req_body.get("temperature")),
        max_tokens: parse_optional_number(req_body.get("max_tokens")),
        local_port: state.port,
        ..Default::default()
    };

    let result = match call_llm_non_stream(
        &state.llm,
        &profile,
        &messages,
        &opts,
        &state.request_logs,
        &lore_entries,
    )
    .await
    {
        Ok(r) => r,
        Err(e) => {
            return json_response(
                StatusCode::BAD_GATEWAY,
                json!({ "error": { "message": e.to_string(), "type": "proxy_error" } }),
                &headers,
            );
        }
    };

    let id = format!("chatcmpl-{}", random_hex(8));
    let created = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();

    if want_stream {
        let chunk = json!({
            "id": id,
            "object": "chat.completion.chunk",
            "created": created,
            "model": result.model,
            "choices": [{
                "index": 0,
                "delta": { "role": "assistant", "content": result.text },
                "finish_reason": null,
            }],
        });
        let end_chunk = json!({
            "id": id,
            "object": "chat.completion.chunk",
            "created": created,
            "model": result.model,
            "choices": [{
                "index": 0,
                "delta": {},
                "finish_reason": "stop",
            }],
        });
        let sse_body = format!("data: {chunk}\n\ndata: {end_chunk}\n\ndata: [DONE]\n\n");
        let stream =
            futures_util::stream::once(
                async move { Ok::<Bytes, Infallible>(Bytes::from(sse_body)) },
            )
            .map(|r| r);

        let mut out_headers = HeaderMap::new();
        out_headers.insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static("text/event-stream; charset=utf-8"),
        );
        out_headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
        out_headers.insert(header::CONNECTION, HeaderValue::from_static("keep-alive"));
        apply_cors(&headers, &mut out_headers);
        return (StatusCode::OK, out_headers, Body::from_stream(stream)).into_response();
    }

    json_response(
        StatusCode::OK,
        json!({
            "id": id,
            "object": "chat.completion",
            "created": created,
            "model": result.model,
            "choices": [{
                "index": 0,
                "message": { "role": "assistant", "content": result.text },
                "finish_reason": "stop",
            }],
            "usage": map_usage_to_openai(result.usage.as_ref()),
        }),
        &headers,
    )
}

fn scalar_or_empty(v: Option<&Value>) -> Value {
    match v {
        None | Some(Value::Null) => Value::String(String::new()),
        Some(Value::String(s)) => Value::String(s.clone()),
        Some(other) => Value::String(other.to_string()),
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
        if let Some(aux) = body.get("auxProfileId").and_then(|v| v.as_str()) {
            cfg.aux_profile_id = if aux.is_empty() {
                "inherit".to_string()
            } else {
                aux.to_string()
            };
        }
        if !cfg.aux_profile_id.is_empty()
            && cfg.aux_profile_id != "inherit"
            && !cfg.profiles.iter().any(|p| p.id == cfg.aux_profile_id)
        {
            cfg.aux_profile_id = "inherit".to_string();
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
                        clear_tr_cache = true;
                    }
                    Err(e) => {
                        tracing::warn!("[Router] translator 설정 역직렬화 실패: {e}");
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
    let sanitized = {
        let presets = state.presets.read().await;
        let mut cfg = state.config.write().await;
        presets.sync_direct_preset_toggles(&mut cfg);
        state.sanitize_full_config_with_presets(&cfg, &presets)
    };
    state.persist_config().await;
    if remote_toggles_changed {
        crate::module_routes::schedule_surface_refresh(&state, 50, false);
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
        json!({ "ok": true, "providers": list_provider_presets() }),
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

    let mut api_key = body
        .get("apiKey")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    if api_key.is_empty() {
        let cfg = state.config.read().await;
        let stored_quad = if body.get("target").and_then(|v| v.as_str()) == Some("translator") {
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
                    .find(|pr| pr.get("id").and_then(Value::as_str) == Some(stored_pid.as_str()))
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

    match fetch_provider_models(
        state.llm.http(),
        provider,
        provider_type,
        base_url,
        &api_key,
    )
    .await
    {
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

pub(crate) async fn post_translations_lookup(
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
    let keys: Vec<String> = body
        .get("keys")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str())
                .filter(|s| is_valid_translation_key(s))
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    let found = state.translation_store.lookup(&keys);
    json_response(
        StatusCode::OK,
        json!({ "ok": true, "found": found }),
        &headers,
    )
}

pub(crate) async fn post_translations_segments(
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
    let key = body.get("key").and_then(|v| v.as_str()).unwrap_or("");
    let segments: Option<Vec<String>> =
        body.get("segments").and_then(|v| v.as_array()).map(|arr| {
            arr.iter()
                .map(|s| match s {
                    Value::String(st) => st.clone(),
                    Value::Null => String::new(),
                    other => other.to_string(),
                })
                .collect()
        });
    let Some(segments) = segments.filter(|s| !s.is_empty() && is_valid_translation_key(key)) else {
        return json_response(
            StatusCode::BAD_REQUEST,
            json!({ "error": "번역 요청 형식이 올바르지 않습니다." }),
            &headers,
        );
    };
    let total_chars: usize = segments.iter().map(|s| s.chars().count()).sum();
    if segments.len() > TRANSLATION_MAX_SEGMENTS || total_chars > TRANSLATION_MAX_TOTAL_CHARS {
        return json_response(
            StatusCode::PAYLOAD_TOO_LARGE,
            json!({ "error": "번역할 메시지가 너무 깁니다." }),
            &headers,
        );
    }

    let force = body.get("force").and_then(|v| v.as_bool()).unwrap_or(false);
    if !force {
        if let Some(cached) = state.translation_store.get(key) {
            if cached.len() == segments.len() {
                return json_response(
                    StatusCode::OK,
                    json!({ "ok": true, "key": key, "segments": cached, "cached": true }),
                    &headers,
                );
            }
        }
    }

    let direction = if body.get("direction").and_then(|v| v.as_str()) == Some("to_en") {
        "to_en"
    } else {
        "to_target"
    };
    let cfg = state.config.read().await.clone();
    let lore = state.current_lore_entries().await;

    match translate_segments(
        &state.llm,
        &cfg,
        &state.translation_cache,
        &segments,
        direction,
        &state.request_logs,
        &lore,
    )
    .await
    {
        Ok(translated) => {
            state.translation_store.set(key, translated.clone());
            json_response(
                StatusCode::OK,
                json!({ "ok": true, "key": key, "segments": translated, "cached": false }),
                &headers,
            )
        }
        Err(e) => json_response(
            StatusCode::INTERNAL_SERVER_ERROR,
            json!({ "error": e.to_string() }),
            &headers,
        ),
    }
}

pub(crate) async fn post_translate(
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
    let text = body.get("text").and_then(|v| v.as_str()).unwrap_or("");
    let direction = body
        .get("direction")
        .and_then(|v| v.as_str())
        .unwrap_or("to_target");
    let cfg = state.config.read().await.clone();
    let lore = state.current_lore_entries().await;

    match translate_text(
        &state.llm,
        &cfg,
        &state.translation_cache,
        text,
        direction,
        &state.request_logs,
        &lore,
    )
    .await
    {
        Ok(translated) => json_response(
            StatusCode::OK,
            json!({ "ok": true, "translated": translated }),
            &headers,
        ),
        Err(e) => json_response(
            StatusCode::INTERNAL_SERVER_ERROR,
            json!({ "error": e.to_string() }),
            &headers,
        ),
    }
}
