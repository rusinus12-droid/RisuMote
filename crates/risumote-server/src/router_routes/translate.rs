// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! Translation endpoints.

#[allow(unused_imports)]
use super::*;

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
    let profile = state.resolve_translator_profile_async(&cfg).await;

    match translate_segments_with_profile(
        &state.llm,
        &cfg,
        &profile,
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
    let profile = state.resolve_translator_profile_async(&cfg).await;

    match translate_text_with_profile(
        &state.llm,
        &cfg,
        &profile,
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
