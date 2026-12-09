// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! Plugin management endpoints (list/settings/sync/upload/toggle/args).

#[allow(unused_imports)]
use super::*;

pub async fn get_plugins(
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
    let pc_alive =
        pc_conn && now_ms().saturating_sub(pc_seen) < crate::constants::PC_UI_ONLINE_THRESHOLD_MS;
    let rpc_alive = state.rpc.is_connected(pc_conn, pc_seen);
    let remote_direct_only = state.config.read().await.remote_direct_only;
    let plugins = state.plugins.list_plugins().await;
    json_response(
        StatusCode::OK,
        json!({
            "ok": true,
            "pcConnected": pc_alive,
            "rpcConnected": rpc_alive,
            "remoteDirectOnly": remote_direct_only,
            "plugins": plugins,
        }),
        &headers,
    )
}

pub async fn post_plugins_settings(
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
    let mut changed = false;
    {
        let mut cfg = state.config.write().await;
        if let Some(rdo) = body.get("remoteDirectOnly").and_then(Value::as_bool) {
            cfg.remote_direct_only = rdo;
            changed = true;
        }
        if let Some(bp) = body.get("backendPlugins").and_then(Value::as_object) {
            if !cfg.backend_plugins.is_object() {
                cfg.backend_plugins = Value::Object(Map::new());
            }
            if let Some(dst) = cfg.backend_plugins.as_object_mut() {
                for (k, v) in bp {
                    dst.insert(k.clone(), v.clone());
                }
            }
            changed = true;
        }
    }
    if changed {
        state.persist_config().await;
        state.plugins.reconcile_enabled_plugins().await;
    }
    let remote_direct_only = state.config.read().await.remote_direct_only;
    let plugins = state.plugins.list_plugins().await;
    json_response(
        StatusCode::OK,
        json!({
            "ok": true,
            "remoteDirectOnly": remote_direct_only,
            "plugins": plugins,
        }),
        &headers,
    )
}

pub async fn post_plugins_sync_pc(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    peer: PeerIp,
) -> Response {
    if let Err(resp) = require_auth(&state, &headers, peer) {
        return resp;
    }
    match state.plugins.sync_pc_plugins().await {
        Ok(plugins) => {
            refresh_display_snapshot(&state).await;
            json_response(
                StatusCode::OK,
                json!({ "ok": true, "plugins": plugins }),
                &headers,
            )
        }
        Err(e) => json_response(StatusCode::BAD_GATEWAY, json!({ "error": e }), &headers),
    }
}

pub async fn post_plugins_reload_pc(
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
    let target_name = body
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let (pc_conn, pc_seen) = {
        let rt = state.runtime.read().await;
        (rt.pc_connected, rt.pc_last_seen)
    };
    if state.rpc.is_connected(pc_conn, pc_seen) {
        let _ = state
            .rpc
            .invoke(
                pc_conn,
                pc_seen,
                "db.reloadPcPlugins",
                Vec::new(),
                Duration::from_secs(8),
            )
            .await;
        tokio::time::sleep(Duration::from_millis(150)).await;
    }
    match state.plugins.reload_plugins(&target_name).await {
        Ok(plugins) => {
            refresh_display_snapshot(&state).await;
            json_response(
                StatusCode::OK,
                json!({ "ok": true, "plugins": plugins }),
                &headers,
            )
        }
        Err(e) => json_response(StatusCode::BAD_GATEWAY, json!({ "error": e }), &headers),
    }
}

pub async fn post_plugins_upload(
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
    let script = body.get("script").and_then(Value::as_str).unwrap_or("");
    let enabled = body.get("enabled").and_then(Value::as_bool) != Some(false);
    match state
        .plugins
        .add_custom_plugin(filename, script, enabled)
        .await
    {
        Ok(plugins) => {
            refresh_display_snapshot(&state).await;
            json_response(
                StatusCode::OK,
                json!({ "ok": true, "plugins": plugins }),
                &headers,
            )
        }
        Err(e) => json_response(StatusCode::BAD_REQUEST, json!({ "error": e }), &headers),
    }
}

pub async fn post_plugins_toggle(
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
    let name = body.get("name").and_then(Value::as_str).unwrap_or("");
    let enabled = body.get("enabled").and_then(Value::as_bool) == Some(true);
    match state.plugins.toggle_plugin(name, enabled).await {
        Ok(plugins) => {
            refresh_display_snapshot(&state).await;
            json_response(
                StatusCode::OK,
                json!({ "ok": true, "plugins": plugins }),
                &headers,
            )
        }
        Err(e) => json_response(StatusCode::BAD_REQUEST, json!({ "error": e }), &headers),
    }
}

pub async fn post_plugins_args(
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
    let name = body.get("name").and_then(Value::as_str).unwrap_or("");
    let args = body
        .get("args")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    match state.plugins.update_plugin_args(name, &args).await {
        Ok(plugins) => {
            refresh_display_snapshot(&state).await;
            json_response(
                StatusCode::OK,
                json!({ "ok": true, "plugins": plugins }),
                &headers,
            )
        }
        Err(e) => json_response(StatusCode::BAD_REQUEST, json!({ "error": e }), &headers),
    }
}
