// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! Preset endpoints.

#[allow(unused_imports)]
use super::*;

// ======================= Preset Endpoints =======================

pub async fn get_presets_leave(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    peer: PeerIp,
) -> Response {
    if let Err(resp) = require_auth(&state, &headers, peer) {
        return resp;
    }
    let leave = state.presets.read().await.load_bundled_leave_preset();
    let Some(p) = leave else {
        return json_response(
            StatusCode::NOT_FOUND,
            json!({ "error": "내장 Leave 프리셋 파일이 없습니다." }),
            &headers,
        );
    };
    json_response(
        StatusCode::OK,
        json!({
            "ok": true,
            "id": p.preset.id,
            "name": p.preset.name,
            "filename": p.filename,
            "toggleSyntax": p.preset.toggle_syntax,
            "defaultVariables": p.preset.default_variables,
            "hasGuide": p.has_guide,
        }),
        &headers,
    )
}

pub async fn get_presets_leave_download(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    peer: PeerIp,
) -> Response {
    if let Err(resp) = require_auth(&state, &headers, peer) {
        return resp;
    }
    let leave = state.presets.read().await.load_bundled_leave_preset();
    let Some(p) = leave else {
        return json_response(
            StatusCode::NOT_FOUND,
            json!({ "error": "내장 Leave 프리셋 파일이 없습니다." }),
            &headers,
        );
    };
    let mut out_headers = HeaderMap::new();
    apply_cors(&headers, &mut out_headers);
    out_headers.insert(
        header::CONTENT_TYPE,
        "application/octet-stream".parse().unwrap(),
    );
    out_headers.insert(
        header::CONTENT_DISPOSITION,
        "attachment; filename=\"Leave_RisuAI_Preset.risup\""
            .parse()
            .unwrap(),
    );
    (StatusCode::OK, out_headers, p.raw_risup).into_response()
}

pub async fn get_presets_leave_guide(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    peer: PeerIp,
) -> Response {
    if let Err(resp) = require_auth(&state, &headers, peer) {
        return resp;
    }
    let leave = state.presets.read().await.load_bundled_leave_preset();
    let Some(p) = leave.filter(|x| x.has_guide) else {
        return json_response(
            StatusCode::NOT_FOUND,
            json!({ "error": "내장 Leave 가이드 HTML이 없습니다." }),
            &headers,
        );
    };
    let Ok(bytes) = fs::read(&p.html_path) else {
        return json_response(
            StatusCode::NOT_FOUND,
            json!({ "error": "내장 Leave 가이드 HTML이 없습니다." }),
            &headers,
        );
    };
    let mut out_headers = HeaderMap::new();
    apply_cors(&headers, &mut out_headers);
    out_headers.insert(
        header::CONTENT_TYPE,
        "text/html; charset=utf-8".parse().unwrap(),
    );
    (StatusCode::OK, out_headers, bytes).into_response()
}

pub async fn get_presets_direct(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    peer: PeerIp,
) -> Response {
    if let Err(resp) = require_auth(&state, &headers, peer) {
        return resp;
    }
    let direct_preset_id = {
        let cfg = state.config.read().await;
        if cfg.direct_preset_id.is_empty() {
            "bundled:leave".to_string()
        } else {
            cfg.direct_preset_id.clone()
        }
    };
    let presets = state.presets.read().await.list_direct_presets();
    json_response(
        StatusCode::OK,
        json!({
            "ok": true,
            "directPresetId": direct_preset_id,
            "presets": presets,
        }),
        &headers,
    )
}

pub async fn post_presets_direct(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    peer: PeerIp,
    body_bytes: bytes::Bytes,
) -> Response {
    if let Err(resp) = require_auth(&state, &headers, peer) {
        return resp;
    }
    let body = match parse_json_body(&headers, &body_bytes) {
        Ok(v) => v,
        Err(resp) => return resp,
    };
    let next_id = body
        .get("directPresetId")
        .and_then(Value::as_str)
        .unwrap_or("off")
        .trim()
        .to_string();
    let presets = state.presets.read().await;
    let available = presets.list_direct_presets();
    if !available
        .iter()
        .any(|p| p.get("id").and_then(Value::as_str) == Some(next_id.as_str()))
    {
        return json_response(
            StatusCode::NOT_FOUND,
            json!({ "error": "선택한 프리셋을 찾을 수 없습니다." }),
            &headers,
        );
    }
    let client_cfg = {
        let mut cfg = state.config.write().await;
        cfg.direct_preset_id = next_id;
        presets.sync_direct_preset_toggles(&mut cfg);
        state.sanitize_full_config_with_presets(&cfg, &presets)
    };
    drop(presets);
    state.persist_config().await;
    json_response(StatusCode::OK, client_cfg, &headers)
}

pub async fn post_presets_custom(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    peer: PeerIp,
    body_bytes: bytes::Bytes,
) -> Response {
    if let Err(resp) = require_auth(&state, &headers, peer) {
        return resp;
    }
    let body = match parse_json_body(&headers, &body_bytes) {
        Ok(v) => v,
        Err(resp) => return resp,
    };
    let filename = body.get("filename").and_then(Value::as_str).unwrap_or("");
    let data_base64 = body.get("dataBase64").and_then(Value::as_str).unwrap_or("");
    let json_obj = body.get("jsonObject");
    let reg_toggle = body.get("registerToggle").and_then(Value::as_bool) != Some(false);

    let (full_id, summary) = {
        let mut presets = state.presets.write().await;
        match presets.add_custom_preset_from_payload(filename, data_base64, json_obj, reg_toggle) {
            Ok(v) => v,
            Err(msg) => {
                return json_response(StatusCode::BAD_REQUEST, json!({ "error": msg }), &headers);
            }
        }
    };
    let client_cfg = {
        let presets = state.presets.read().await;
        let mut cfg = state.config.write().await;
        cfg.direct_preset_id = full_id;
        presets.sync_direct_preset_toggles(&mut cfg);
        state.sanitize_full_config_with_presets(&cfg, &presets)
    };
    state.persist_config().await;
    json_response(
        StatusCode::OK,
        json!({
            "ok": true,
            "preset": summary,
            "config": client_cfg,
        }),
        &headers,
    )
}

pub async fn delete_presets_custom(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    peer: PeerIp,
    AxumPath(raw_id): AxumPath<String>,
) -> Response {
    if let Err(resp) = require_auth(&state, &headers, peer) {
        return resp;
    }
    let deleted_cid = {
        let mut presets = state.presets.write().await;
        presets.delete_custom_preset(&raw_id)
    };
    let Some(cid) = deleted_cid else {
        return json_response(
            StatusCode::NOT_FOUND,
            json!({ "error": "커스텀 프리셋을 찾을 수 없습니다." }),
            &headers,
        );
    };
    let pt_id = format!("pt-{cid}");
    let custom_full_id = format!("custom:{cid}");
    let client_cfg = {
        let presets = state.presets.read().await;
        let mut cfg = state.config.write().await;
        cfg.preset_toggles
            .retain(|pt| pt.get("id").and_then(Value::as_str) != Some(pt_id.as_str()));
        if cfg.direct_preset_id == custom_full_id {
            cfg.direct_preset_id = if presets.load_bundled_leave_preset().is_some() {
                "bundled:leave".to_string()
            } else {
                "off".to_string()
            };
        }
        presets.sync_direct_preset_toggles(&mut cfg);
        state.sanitize_full_config_with_presets(&cfg, &presets)
    };
    state.persist_config().await;
    json_response(
        StatusCode::OK,
        json!({ "ok": true, "config": client_cfg }),
        &headers,
    )
}
