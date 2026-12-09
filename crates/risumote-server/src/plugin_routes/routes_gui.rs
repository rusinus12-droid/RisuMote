// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! Plugin GUI / live GUI / VM blob endpoints.

#[allow(unused_imports)]
use super::*;

#[derive(Deserialize)]
pub struct GuiSrcdocQuery {
    pub(crate) name: Option<String>,
    #[serde(rename = "entryId")]
    pub(crate) entry_id: Option<String>,
    pub(crate) theme: Option<String>,
    pub(crate) transparent: Option<String>,
}

pub async fn get_plugins_gui_srcdoc(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    peer: PeerIp,
    Query(q): Query<GuiSrcdocQuery>,
) -> Response {
    if let Err(resp) = require_auth(&state, &headers, peer) {
        return resp;
    }
    state.plugins.invalidate_read_cache().await;
    let p_name = q.name.as_deref().unwrap_or("");
    let entry_id = q.entry_id.as_deref().unwrap_or("");
    let theme = q.theme.as_deref().unwrap_or("dark");
    let Some(mut out) = state.plugins.get_gui_srcdoc(p_name, entry_id, theme).await else {
        return json_response(
            StatusCode::NOT_FOUND,
            json!({ "error": "플러그인을 찾을 수 없습니다." }),
            &headers,
        );
    };
    if let Some(obj) = out.as_object_mut() {
        obj.insert("ok".into(), Value::Bool(true));
    }
    json_response(StatusCode::OK, out, &headers)
}

pub async fn get_plugins_live_gui_srcdoc(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    peer: PeerIp,
    Query(q): Query<GuiSrcdocQuery>,
) -> Response {
    if let Err(resp) = require_auth(&state, &headers, peer) {
        return resp;
    }
    let p_name = q.name.as_deref().unwrap_or("");
    let theme = q.theme.as_deref().unwrap_or("dark");
    let transparent = matches!(q.transparent.as_deref(), Some("1" | "true" | "yes"));
    let Some(mut out) = state
        .plugins
        .get_live_gui_viewer_srcdoc(p_name, theme, transparent)
        .await
    else {
        return json_response(
            StatusCode::NOT_FOUND,
            json!({ "error": "플러그인을 찾을 수 없습니다." }),
            &headers,
        );
    };
    if let Some(obj) = out.as_object_mut() {
        obj.insert("ok".into(), Value::Bool(true));
    }
    json_response(StatusCode::OK, out, &headers)
}

pub async fn post_plugins_live_gui_open(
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
    let plugin_name = body.get("pluginName").and_then(Value::as_str).unwrap_or("");
    let entry_id = body.get("entryId").and_then(Value::as_str).unwrap_or("");
    let attach = body.get("attach").and_then(Value::as_bool) == Some(true);
    match state
        .plugins
        .open_live_backend_gui(plugin_name, entry_id, attach)
        .await
    {
        Ok(out) => {
            let base_snap = state.runtime.read().await.base_snapshot.clone();
            let resolved = resolve_plugin_ui_assets(&state, out, base_snap.as_ref()).await;
            json_response(StatusCode::OK, resolved, &headers)
        }
        Err(e) => json_response(StatusCode::BAD_REQUEST, json!({ "error": e }), &headers),
    }
}

pub(crate) fn live_gui_client_view(body: &Value) -> LiveGuiClientView {
    let field = |name: &str| -> String {
        body.get(name)
            .and_then(Value::as_str)
            .unwrap_or("")
            .chars()
            .take(64)
            .collect()
    };
    LiveGuiClientView {
        rev: field("rev"),
        styles_rev: field("stylesRev"),
    }
}

pub async fn post_plugins_live_gui_event(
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
    let slice32 = |field: &str| -> String {
        body.get(field)
            .and_then(Value::as_str)
            .unwrap_or("")
            .chars()
            .take(32)
            .collect()
    };
    let opts = LiveGuiEventOptions {
        plugin_name: body
            .get("pluginName")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        node_id: risumote_core::lenient_serde::json_to_u64(body.get("nodeId")).unwrap_or(0),
        event_type: body
            .get("eventType")
            .and_then(Value::as_str)
            .unwrap_or("click")
            .to_string(),
        value: body.get("value").cloned(),
        checked: body.get("checked").and_then(Value::as_bool),
        fire_click: body.get("fireClick").and_then(Value::as_bool) == Some(true),
        x: body.get("x").and_then(Value::as_f64).unwrap_or(24.0),
        y: body.get("y").and_then(Value::as_f64).unwrap_or(24.0),
        key: slice32("key"),
        code: slice32("code"),
        alt_key: body.get("altKey").and_then(Value::as_bool) == Some(true),
        ctrl_key: body.get("ctrlKey").and_then(Value::as_bool) == Some(true),
        meta_key: body.get("metaKey").and_then(Value::as_bool) == Some(true),
        shift_key: body.get("shiftKey").and_then(Value::as_bool) == Some(true),
    };
    let view = live_gui_client_view(&body);
    match state
        .plugins
        .dispatch_live_backend_gui_event(opts, &view)
        .await
    {
        Ok(out) => {
            let base_snap = state.runtime.read().await.base_snapshot.clone();
            let resolved = resolve_plugin_ui_assets(&state, out, base_snap.as_ref()).await;
            json_response(StatusCode::OK, resolved, &headers)
        }
        Err(e) => json_response(StatusCode::BAD_REQUEST, json!({ "error": e }), &headers),
    }
}

pub async fn post_plugins_live_gui_close(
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
    let plugin_name = body.get("pluginName").and_then(Value::as_str).unwrap_or("");
    let mut out = state.plugins.close_live_backend_gui(plugin_name).await;
    let raw_ui = state.plugins.get_floating_ui_state(false).await;
    let base_snap = state.runtime.read().await.base_snapshot.clone();
    let plugin_floating_ui = resolve_plugin_ui_assets(&state, raw_ui, base_snap.as_ref()).await;
    if let Some(obj) = out.as_object_mut() {
        obj.insert("pluginFloatingUi".into(), plugin_floating_ui);
    }
    json_response(StatusCode::OK, out, &headers)
}

pub async fn post_plugins_live_gui_poll(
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
    let plugin_name = body.get("pluginName").and_then(Value::as_str).unwrap_or("");
    let out = state
        .plugins
        .poll_live_backend_gui(plugin_name, &live_gui_client_view(&body))
        .await;
    let base_snap = state.runtime.read().await.base_snapshot.clone();
    let resolved = resolve_plugin_ui_assets(&state, out, base_snap.as_ref()).await;
    json_response(StatusCode::OK, resolved, &headers)
}

pub async fn get_plugins_vm_blob(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    if !is_valid_hex32(&id) {
        return json_response(
            StatusCode::NOT_FOUND,
            json!({ "error": "Not found" }),
            &headers,
        );
    }
    if let Err(resp) = require_asset_auth(&state, &headers) {
        return resp;
    }
    let Some(blob) = state.plugins.read_vm_object_url(&id) else {
        return (
            StatusCode::NOT_FOUND,
            [
                (header::CONTENT_TYPE, "application/json; charset=utf-8"),
                (header::CACHE_CONTROL, "no-store"),
            ],
            json!({ "error": "Not found" }).to_string(),
        )
            .into_response();
    };
    if blob.bytes.is_empty() {
        return (
            StatusCode::NOT_FOUND,
            [
                (header::CONTENT_TYPE, "application/json; charset=utf-8"),
                (header::CACHE_CONTROL, "no-store"),
            ],
            json!({ "error": "Not found" }).to_string(),
        )
            .into_response();
    }
    let safe_mime = if is_safe_blob_mime(&blob.mime) {
        blob.mime
    } else {
        "application/octet-stream".to_string()
    };
    let mut out_headers = HeaderMap::new();
    apply_cors(&headers, &mut out_headers);
    if let Ok(hv) = safe_mime.parse() {
        out_headers.insert(header::CONTENT_TYPE, hv);
    }
    if let Ok(hv) = blob.bytes.len().to_string().parse() {
        out_headers.insert(header::CONTENT_LENGTH, hv);
    }
    out_headers.insert(
        header::CACHE_CONTROL,
        "private, max-age=3600".parse().expect("valid header"),
    );
    out_headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        "nosniff".parse().expect("valid header"),
    );
    out_headers.insert(
        header::CONTENT_SECURITY_POLICY,
        "default-src 'none'; sandbox".parse().expect("valid header"),
    );
    (StatusCode::OK, out_headers, Body::from(blob.bytes)).into_response()
}

pub async fn get_plugins_vm_download(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    if !is_valid_hex32(&id) {
        return json_response(
            StatusCode::NOT_FOUND,
            json!({ "error": "Not found" }),
            &headers,
        );
    }
    if let Err(resp) = require_asset_auth(&state, &headers) {
        return resp;
    }
    let Some(dl) = state.plugins.read_vm_download(&id) else {
        return (
            StatusCode::NOT_FOUND,
            [
                (header::CONTENT_TYPE, "application/json; charset=utf-8"),
                (header::CACHE_CONTROL, "no-store"),
            ],
            json!({ "error": "Not found" }).to_string(),
        )
            .into_response();
    };
    let raw_name = if dl.filename.trim().is_empty() {
        "download"
    } else {
        dl.filename.trim()
    };
    const URI_COMPONENT_ENCODE_SET: &percent_encoding::AsciiSet = &NON_ALPHANUMERIC
        .remove(b'-')
        .remove(b'_')
        .remove(b'.')
        .remove(b'!')
        .remove(b'~')
        .remove(b'*')
        .remove(b'\'')
        .remove(b'(')
        .remove(b')');
    let encoded_name = utf8_percent_encode(raw_name, URI_COMPONENT_ENCODE_SET).to_string();
    let disposition = format!("attachment; filename=\"download\"; filename*=UTF-8''{encoded_name}");

    let mut out_headers = HeaderMap::new();
    apply_cors(&headers, &mut out_headers);
    out_headers.insert(
        header::CONTENT_TYPE,
        "application/octet-stream".parse().expect("valid header"),
    );
    if let Ok(hv) = dl.bytes.len().to_string().parse() {
        out_headers.insert(header::CONTENT_LENGTH, hv);
    }
    if let Ok(hv) = disposition.parse() {
        out_headers.insert(header::CONTENT_DISPOSITION, hv);
    }
    out_headers.insert(header::CACHE_CONTROL, "no-store".parse().expect("valid"));
    out_headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        "nosniff".parse().expect("valid header"),
    );
    out_headers.insert(
        header::CONTENT_SECURITY_POLICY,
        "default-src 'none'; sandbox".parse().expect("valid header"),
    );
    (StatusCode::OK, out_headers, Body::from(dl.bytes)).into_response()
}

pub async fn post_plugins_live_gui_files(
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
    let plugin_name = body.get("pluginName").and_then(Value::as_str).unwrap_or("");
    let node_id = risumote_core::lenient_serde::json_to_u64(body.get("nodeId")).unwrap_or(0);
    let files: Vec<LiveGuiFileInput> = body
        .get("files")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .map(|f| LiveGuiFileInput {
                    name: f
                        .get("name")
                        .and_then(Value::as_str)
                        .unwrap_or("file")
                        .to_string(),
                    r#type: f
                        .get("type")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string(),
                    last_modified: risumote_core::lenient_serde::json_to_u64(f.get("lastModified"))
                        .unwrap_or(0),
                    data_b64: f
                        .get("dataB64")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string(),
                })
                .collect()
        })
        .unwrap_or_default();
    match state
        .plugins
        .set_live_gui_files(plugin_name, node_id, files, &live_gui_client_view(&body))
        .await
    {
        Ok(out) => {
            let base_snap = state.runtime.read().await.base_snapshot.clone();
            let resolved = resolve_plugin_ui_assets(&state, out, base_snap.as_ref()).await;
            json_response(StatusCode::OK, resolved, &headers)
        }
        Err(e) => json_response(StatusCode::BAD_REQUEST, json!({ "error": e }), &headers),
    }
}

#[derive(Deserialize)]
pub struct RuntimeRecallQuery {
    pub(crate) name: Option<String>,
    #[serde(rename = "chatUuid")]
    pub(crate) chat_uuid: Option<String>,
}

pub async fn get_plugins_runtime_recall(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    peer: PeerIp,
    Query(q): Query<RuntimeRecallQuery>,
) -> Response {
    if let Err(resp) = require_auth(&state, &headers, peer) {
        return resp;
    }
    let p_name = q.name.as_deref().unwrap_or("");
    let chat_uuid = q.chat_uuid.as_deref().unwrap_or("");
    let data = state
        .plugins
        .get_plugin_runtime_recall(p_name, chat_uuid)
        .await;
    if p_name.is_empty() {
        json_response(
            StatusCode::OK,
            json!({ "ok": true, "plugins": data }),
            &headers,
        )
    } else {
        json_response(
            StatusCode::OK,
            json!({ "ok": true, "recall": data }),
            &headers,
        )
    }
}

pub async fn post_plugins_gui_rpc(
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
    let plugin_name = body.get("pluginName").and_then(Value::as_str).unwrap_or("");
    let method = body.get("method").and_then(Value::as_str).unwrap_or("");
    let args = body
        .get("args")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let gui_instance_id = body
        .get("guiInstanceId")
        .and_then(Value::as_str)
        .unwrap_or("");
    match state
        .plugins
        .handle_gui_rpc(plugin_name, method, args, gui_instance_id)
        .await
    {
        Ok(value) => json_response(
            StatusCode::OK,
            json!({ "ok": true, "value": value }),
            &headers,
        ),
        Err(e) => json_response(StatusCode::BAD_REQUEST, json!({ "error": e }), &headers),
    }
}

pub async fn post_plugins_gui_rpc_batch(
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
    let plugin_name = body.get("pluginName").and_then(Value::as_str).unwrap_or("");
    let calls = body
        .get("calls")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let gui_instance_id = body
        .get("guiInstanceId")
        .and_then(Value::as_str)
        .unwrap_or("");
    let results = state
        .plugins
        .handle_gui_rpc_batch(plugin_name, calls, gui_instance_id)
        .await;
    json_response(
        StatusCode::OK,
        json!({ "ok": true, "results": results }),
        &headers,
    )
}
