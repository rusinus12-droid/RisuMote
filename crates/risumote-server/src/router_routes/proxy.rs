// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! OpenAI-compatible proxy endpoints and proxy auth.

#[allow(unused_imports)]
use super::*;

pub(crate) fn has_forwarded_headers(headers: &HeaderMap) -> bool {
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
    let maru_status = state.plugins.get_maru_status().await;
    for entry in maru_status.entries.iter().filter(|e| e.enabled) {
        if !entry.provider_label.is_empty()
            && !data
                .iter()
                .any(|m| m.get("id").and_then(Value::as_str) == Some(entry.provider_label.as_str()))
        {
            data.push(json!({
                "id": entry.provider_label,
                "object": "model",
                "owned_by": "maru",
            }));
        }
        if !entry.model_id.is_empty()
            && !data
                .iter()
                .any(|m| m.get("id").and_then(Value::as_str) == Some(entry.model_id.as_str()))
        {
            data.push(json!({
                "id": entry.model_id,
                "object": "model",
                "owned_by": "maru",
            }));
        }
    }
    let emb_cfg = state.config.read().await.embedding.clone();
    if is_embedding_configured(&emb_cfg) {
        data.push(json!({
            "id": "risumote-embedding",
            "object": "model",
            "owned_by": "risumote",
        }));
        let emb_model = emb_cfg.model.trim();
        if !emb_model.is_empty()
            && !data
                .iter()
                .any(|m| m.get("id").and_then(Value::as_str) == Some(emb_model))
        {
            data.push(json!({
                "id": emb_model,
                "object": "model",
                "owned_by": canonical_embed_provider(&emb_cfg.provider),
            }));
        }
    }
    json_response(
        StatusCode::OK,
        json!({ "object": "list", "data": data }),
        &headers,
    )
}

pub(crate) async fn post_v1_embeddings(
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
                    StatusCode::BAD_REQUEST,
                    json!({ "error": { "message": e.to_string(), "type": "invalid_request_error" } }),
                    &headers,
                );
            }
        }
    };

    let inputs: Vec<String> = match req_body.get("input") {
        Some(Value::String(s)) if !s.trim().is_empty() => vec![s.clone()],
        Some(Value::Array(arr)) => arr
            .iter()
            .filter_map(|v| v.as_str().map(str::to_string))
            .filter(|s| !s.trim().is_empty())
            .collect(),
        _ => Vec::new(),
    };
    if inputs.is_empty() {
        return json_response(
            StatusCode::BAD_REQUEST,
            json!({
                "error": {
                    "message": "input (string or non-empty string array) is required",
                    "type": "invalid_request_error",
                }
            }),
            &headers,
        );
    }

    let embed_cfg = state.config.read().await.embedding.clone();
    if !is_embedding_configured(&embed_cfg) {
        return json_response(
            StatusCode::BAD_REQUEST,
            json!({
                "error": {
                    "message": "RisuMote 임베딩 연결이 설정되지 않았습니다. [모델/번역] 탭의 임베딩 연결 카드에서 설정해 주세요.",
                    "type": "configuration_error",
                }
            }),
            &headers,
        );
    }

    let est_tokens: u64 = inputs
        .iter()
        .map(|s| ((s.chars().count() as f64) / 3.0).ceil().max(1.0) as u64)
        .sum();

    match state.embedding.embed_many(&embed_cfg, &inputs).await {
        Ok(res) => {
            let data: Vec<Value> = res
                .embeddings
                .into_iter()
                .enumerate()
                .map(|(idx, vec)| {
                    json!({
                        "object": "embedding",
                        "index": idx,
                        "embedding": vec,
                    })
                })
                .collect();
            json_response(
                StatusCode::OK,
                json!({
                    "object": "list",
                    "data": data,
                    "model": res.model,
                    "usage": {
                        "prompt_tokens": est_tokens,
                        "total_tokens": est_tokens,
                    }
                }),
                &headers,
            )
        }
        Err(e) => json_response(
            StatusCode::BAD_GATEWAY,
            json!({
                "error": {
                    "message": e.to_string(),
                    "type": "proxy_error",
                }
            }),
            &headers,
        ),
    }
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

    let req_model = req_body
        .get("model")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim();
    let virtual_mode: Option<&'static str> = match req_model {
        "risumote-memory" | "risumote-router:memory" => Some("memory"),
        "risumote-emotion" | "risumote-router:emotion" => Some("emotion"),
        "risumote-translate" | "risumote-router:translate" => Some("translate"),
        "risumote-otherAx" | "risumote-otherax" | "risumote-router:otherAx" => Some("otherAx"),
        _ => None,
    };
    let explicit_maru_profile = if !req_model.is_empty()
        && req_model != "risumote-router"
        && virtual_mode.is_none()
        && (req_model.starts_with("maru:") || req_model.starts_with("[마루] "))
    {
        state.maru_profile_for_id(req_model).await
    } else {
        None
    };

    let Some(profile) = (if let Some(vm) = virtual_mode {
        match state.aux_profile_for_mode(vm).await {
            Some(p) => Some(p),
            None => state.active_profile().await,
        }
    } else {
        match explicit_maru_profile {
            Some(p) => Some(p),
            None => state.active_profile().await,
        }
    }) else {
        return json_response(
            StatusCode::BAD_REQUEST,
            json!({
                "error": {
                    "message": "마루 프로바이더 허브에 활성화된 모델이 없습니다. 모바일 [모델/번역] 탭에서 마루 모델을 설정·선택해 주세요.",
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
        call_mode: virtual_mode.unwrap_or("model").to_string(),
        top_p: parse_optional_number(req_body.get("top_p")),
        min_p: parse_optional_number(req_body.get("min_p")),
        top_k: req_body.get("top_k").and_then(Value::as_u64),
        frequency_penalty: parse_optional_number(req_body.get("frequency_penalty")),
        presence_penalty: parse_optional_number(req_body.get("presence_penalty")),
        repetition_penalty: parse_optional_number(req_body.get("repetition_penalty")),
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
