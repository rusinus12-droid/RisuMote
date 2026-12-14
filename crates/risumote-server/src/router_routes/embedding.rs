// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! Embedding status, connection testing, embedding generation, and cache management endpoints.

#[allow(unused_imports)]
use super::*;

use risumote_core::config::{
    canonical_embed_provider, normalize_embedding_config, EmbeddingConfig,
};
use risumote_router::embedding::{cosine_similarity, resolve_embed_base_url};

pub(crate) fn effective_embed_url_for_origin(cfg: &EmbeddingConfig) -> String {
    let prov = canonical_embed_provider(&cfg.provider);
    resolve_embed_base_url(&prov, &cfg.base_url)
}

pub(crate) fn same_embed_origin_or_no_key(
    stored_key: &str,
    stored_url: &str,
    draft_url: &str,
) -> Result<(), String> {
    if stored_key.is_empty() {
        return Ok(());
    }
    let trimmed_draft = draft_url.trim();
    if trimmed_draft.is_empty() {
        return Ok(());
    }
    let same_origin = match (
        risumote_core::security::http_origin_tuple(trimmed_draft),
        risumote_core::security::http_origin_tuple(stored_url),
    ) {
        (Some(req_o), Some(st_o)) => req_o == st_o,
        (None, None) => true,
        _ => false,
    };
    if !same_origin {
        return Err(
            "저장된 API 키를 다른 주소로 전송할 수 없습니다. API 키를 직접 입력해 주세요."
                .to_string(),
        );
    }
    Ok(())
}

async fn resolve_effective_embed_config(
    state: &AppState,
    draft: Option<&Map<String, Value>>,
) -> Result<EmbeddingConfig, String> {
    let saved = { state.config.read().await.embedding.clone() };
    let Some(obj) = draft else {
        return Ok(saved);
    };
    let mut eff = saved.clone();
    if let Some(p) = obj.get("provider").and_then(Value::as_str) {
        eff.provider = p.to_string();
    }
    if let Some(u) = obj
        .get("baseUrl")
        .or_else(|| obj.get("url"))
        .and_then(Value::as_str)
    {
        eff.base_url = u.to_string();
    }
    if let Some(m) = obj.get("model").and_then(Value::as_str) {
        eff.model = m.to_string();
    }
    if let Some(t) = obj
        .get("timeoutMs")
        .or_else(|| obj.get("timeout"))
        .and_then(Value::as_u64)
    {
        eff.timeout_ms = t;
    }
    let req_key = obj
        .get("apiKey")
        .or_else(|| obj.get("key"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    if !req_key.is_empty() {
        eff.api_key = req_key;
    } else {
        let saved_origin_url = effective_embed_url_for_origin(&saved);
        let eff_origin_url = effective_embed_url_for_origin(&eff);
        same_embed_origin_or_no_key(&saved.api_key, &saved_origin_url, &eff_origin_url)?;
        eff.api_key = saved.api_key;
    }
    normalize_embedding_config(&mut eff);
    Ok(eff)
}

pub(crate) async fn get_embedding_status(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    peer: PeerIp,
) -> Response {
    if let Err(resp) = require_auth(&state, &headers, peer) {
        return resp;
    }
    let cfg = state.config.read().await.embedding.clone();
    let status = state.embedding.status(&cfg);
    let mut obj = match serde_json::to_value(&status) {
        Ok(Value::Object(m)) => m,
        _ => Map::new(),
    };
    obj.insert("ok".to_string(), Value::Bool(true));
    json_response(StatusCode::OK, Value::Object(obj), &headers)
}

pub(crate) async fn post_embedding_test(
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
                    json!({ "ok": false, "error": e.to_string() }),
                    &headers,
                );
            }
        }
    };
    let draft_obj = body
        .get("embedding")
        .and_then(Value::as_object)
        .or_else(|| body.as_object().filter(|m| !m.is_empty()));
    let eff_cfg = match resolve_effective_embed_config(&state, draft_obj).await {
        Ok(c) => c,
        Err(msg) => {
            return json_response(
                StatusCode::BAD_REQUEST,
                json!({ "ok": false, "error": msg }),
                &headers,
            );
        }
    };

    match state.embedding.test_connection(&eff_cfg).await {
        Ok(res) => json_response(
            StatusCode::OK,
            serde_json::to_value(&res).unwrap_or_else(|_| json!({ "ok": true })),
            &headers,
        ),
        Err(e) => json_response(
            StatusCode::BAD_GATEWAY,
            json!({ "ok": false, "error": e.to_string() }),
            &headers,
        ),
    }
}

pub(crate) async fn post_embedding_embed(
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
                    json!({ "ok": false, "error": e.to_string() }),
                    &headers,
                );
            }
        }
    };

    if let (Some(a_arr), Some(b_arr)) = (
        body.get("a").and_then(Value::as_array),
        body.get("b").and_then(Value::as_array),
    ) {
        let a: Vec<f64> = a_arr.iter().filter_map(Value::as_f64).collect();
        let b: Vec<f64> = b_arr.iter().filter_map(Value::as_f64).collect();
        if a.len() != a_arr.len() || b.len() != b_arr.len() || a.is_empty() {
            return json_response(
                StatusCode::BAD_REQUEST,
                json!({ "ok": false, "error": "유효한 숫자 벡터 a, b를 전달해 주세요." }),
                &headers,
            );
        }
        return json_response(
            StatusCode::OK,
            json!({ "ok": true, "similarity": cosine_similarity(&a, &b) }),
            &headers,
        );
    }

    let cfg = state.config.read().await.embedding.clone();
    if let Some(arr) = body.get("texts").and_then(Value::as_array) {
        let texts: Vec<String> = arr
            .iter()
            .filter_map(|v| v.as_str().map(str::to_string))
            .collect();
        if texts.is_empty() {
            return json_response(
                StatusCode::BAD_REQUEST,
                json!({ "ok": false, "error": "임베딩할 texts 배열이 비어 있습니다." }),
                &headers,
            );
        }
        return match state.embedding.embed_many(&cfg, &texts).await {
            Ok(res) => {
                let mut obj = match serde_json::to_value(&res) {
                    Ok(Value::Object(m)) => m,
                    _ => Map::new(),
                };
                obj.insert("ok".to_string(), Value::Bool(true));
                json_response(StatusCode::OK, Value::Object(obj), &headers)
            }
            Err(e) => json_response(
                StatusCode::BAD_GATEWAY,
                json!({ "ok": false, "error": e.to_string() }),
                &headers,
            ),
        };
    }

    let text = body.get("text").and_then(Value::as_str).unwrap_or("");
    if text.trim().is_empty() {
        return json_response(
            StatusCode::BAD_REQUEST,
            json!({ "ok": false, "error": "임베딩할 text 또는 texts가 필요합니다." }),
            &headers,
        );
    }
    match state.embedding.embed(&cfg, text).await {
        Ok(res) => {
            let mut obj = match serde_json::to_value(&res) {
                Ok(Value::Object(m)) => m,
                _ => Map::new(),
            };
            obj.insert("ok".to_string(), Value::Bool(true));
            json_response(StatusCode::OK, Value::Object(obj), &headers)
        }
        Err(e) => json_response(
            StatusCode::BAD_GATEWAY,
            json!({ "ok": false, "error": e.to_string() }),
            &headers,
        ),
    }
}

pub(crate) async fn post_embedding_cache_clear(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    peer: PeerIp,
) -> Response {
    if let Err(resp) = require_auth(&state, &headers, peer) {
        return resp;
    }
    let cleared = state.embedding.clear_cache();
    json_response(
        StatusCode::OK,
        json!({ "ok": true, "cleared": cleared }),
        &headers,
    )
}
