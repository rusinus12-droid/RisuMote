// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! Plugin surface action / widget endpoints.

#[allow(unused_imports)]
use super::*;

pub async fn post_plugins_surface_action(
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
    let (snap_ci, snap_chi, prev_ver, pc_conn, pc_seen) = {
        let rt = state.runtime.read().await;
        (
            rt.snapshot
                .get("charIndex")
                .and_then(Value::as_i64)
                .unwrap_or(-1) as isize,
            rt.snapshot
                .get("chatIndex")
                .and_then(Value::as_i64)
                .unwrap_or(-1) as isize,
            rt.snapshot_version,
            rt.pc_connected,
            rt.pc_last_seen,
        )
    };
    let char_index = parse_optional_isize(body.get("charIndex")).unwrap_or(snap_ci);
    let chat_index = parse_optional_isize(body.get("chatIndex")).unwrap_or(snap_chi);

    let opts = SurfaceActionOptions {
        char_index,
        chat_index,
        msg_index: parse_optional_isize(body.get("msgIndex")).unwrap_or(-1),
        chat_id: body
            .get("chatId")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        action_html: body
            .get("actionHtml")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        dataset: body
            .get("dataset")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default(),
        selector: body
            .get("selector")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        text_content: body
            .get("textContent")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        aria_label: body
            .get("ariaLabel")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        title: body
            .get("title")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        class_name: body
            .get("className")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        sibling_index: parse_optional_isize(body.get("siblingIndex")).unwrap_or(-1),
    };

    let out = match state.plugins.dispatch_surface_action(opts).await {
        Ok(v) => v,
        Err(e) => return json_response(StatusCode::BAD_REQUEST, json!({ "error": e }), &headers),
    };

    if out.get("dbMutated").and_then(Value::as_bool) == Some(true)
        && state.rpc.is_connected(pc_conn, pc_seen)
    {
        state.wait_for_snapshot_bump(prev_ver, 280).await;
    }
    refresh_display_snapshot(&state).await;

    let (base_snap, light_snap, snap_ver) = {
        let rt = state.runtime.read().await;
        (
            rt.base_snapshot.clone(),
            to_light_client_snapshot(&rt.snapshot),
            rt.snapshot_version,
        )
    };
    let opened_overlay = match out.get("openedOverlay").filter(|v| !v.is_null()).cloned() {
        Some(ov) => resolve_plugin_ui_assets(&state, ov, base_snap.as_ref()).await,
        None => Value::Null,
    };
    let raw_floating = out
        .get("pluginFloatingUi")
        .filter(|v| !v.is_null())
        .cloned();
    let floating_src = match raw_floating {
        Some(v) => v,
        None => state.plugins.get_floating_ui_state(false).await,
    };
    let plugin_floating_ui =
        resolve_plugin_ui_assets(&state, floating_src, base_snap.as_ref()).await;
    let host_requests = state.plugins.drain_all_host_requests().await;

    let mut resp_obj = out.as_object().cloned().unwrap_or_default();
    resp_obj.insert("ok".into(), Value::Bool(true));
    resp_obj.insert("openedOverlay".into(), opened_overlay);
    resp_obj.insert("pluginFloatingUi".into(), plugin_floating_ui);
    resp_obj.insert("hostRequests".into(), Value::Array(host_requests));
    resp_obj.insert("snapshot".into(), light_snap);
    resp_obj.insert("snapshotVersion".into(), json!(snap_ver));
    json_response(StatusCode::OK, Value::Object(resp_obj), &headers)
}

pub async fn post_plugins_floating_open(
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
    let (snap_ci, snap_chi, base_snap) = {
        let rt = state.runtime.read().await;
        (
            rt.snapshot
                .get("charIndex")
                .and_then(Value::as_i64)
                .unwrap_or(-1) as isize,
            rt.snapshot
                .get("chatIndex")
                .and_then(Value::as_i64)
                .unwrap_or(-1) as isize,
            rt.base_snapshot.clone(),
        )
    };
    let char_index = parse_optional_isize(body.get("charIndex")).unwrap_or(snap_ci);
    let chat_index = parse_optional_isize(body.get("chatIndex")).unwrap_or(snap_chi);
    let auto_expand = body.get("autoExpand").and_then(Value::as_bool) != Some(false);

    let raw_ui = state
        .plugins
        .prepare_floating_popup_widgets(char_index, chat_index, auto_expand)
        .await;
    let ui = resolve_plugin_ui_assets(&state, raw_ui, base_snap.as_ref()).await;
    json_response(
        StatusCode::OK,
        json!({ "ok": true, "pluginFloatingUi": ui }),
        &headers,
    )
}

pub async fn post_plugins_root_drag(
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
    let num = |k: &str| body.get(k).and_then(Value::as_f64).unwrap_or(0.0);
    let opts = RootWidgetDragOptions {
        plugin_name: body
            .get("pluginName")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        selector: body
            .get("selector")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        count_node: body
            .get("countNode")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        action_html: body
            .get("actionHtml")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        dataset: body
            .get("dataset")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default(),
        text_content: body
            .get("textContent")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        aria_label: body
            .get("ariaLabel")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        title: body
            .get("title")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        class_name: body
            .get("className")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        sibling_index: parse_optional_isize(body.get("siblingIndex")).unwrap_or(-1),
        start_x: num("startX"),
        start_y: num("startY"),
        end_x: num("endX"),
        end_y: num("endY"),
        viewport_width: num("viewportWidth"),
        viewport_height: num("viewportHeight"),
    };
    let out = match state.plugins.dispatch_root_widget_drag(opts).await {
        Ok(v) => v,
        Err(e) => return json_response(StatusCode::BAD_REQUEST, json!({ "error": e }), &headers),
    };
    let base_snap = state.runtime.read().await.base_snapshot.clone();
    let raw_ui = state.plugins.get_floating_ui_state(false).await;
    let plugin_floating_ui = resolve_plugin_ui_assets(&state, raw_ui, base_snap.as_ref()).await;
    let mut resp_obj = out.as_object().cloned().unwrap_or_default();
    resp_obj.insert("ok".into(), Value::Bool(true));
    resp_obj.insert("pluginFloatingUi".into(), plugin_floating_ui);
    json_response(StatusCode::OK, Value::Object(resp_obj), &headers)
}

pub async fn post_plugins_root_click(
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
    let (snap_ci, snap_chi, prev_ver, pc_conn, pc_seen) = {
        let rt = state.runtime.read().await;
        (
            rt.snapshot
                .get("charIndex")
                .and_then(Value::as_i64)
                .unwrap_or(-1) as isize,
            rt.snapshot
                .get("chatIndex")
                .and_then(Value::as_i64)
                .unwrap_or(-1) as isize,
            rt.snapshot_version,
            rt.pc_connected,
            rt.pc_last_seen,
        )
    };
    let char_index = parse_optional_isize(body.get("charIndex")).unwrap_or(snap_ci);
    let chat_index = parse_optional_isize(body.get("chatIndex")).unwrap_or(snap_chi);

    let opts = RootWidgetClickOptions {
        plugin_name: body
            .get("pluginName")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        char_index,
        chat_index,
        selector: body
            .get("selector")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        count_node: body
            .get("countNode")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        action_html: body
            .get("actionHtml")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        dataset: body
            .get("dataset")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default(),
        text_content: body
            .get("textContent")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        aria_label: body
            .get("ariaLabel")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        title: body
            .get("title")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        class_name: body
            .get("className")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        sibling_index: parse_optional_isize(body.get("siblingIndex")).unwrap_or(-1),
        event_type: body
            .get("eventType")
            .and_then(Value::as_str)
            .unwrap_or("click")
            .to_string(),
        value: body.get("value").cloned(),
        checked: body.get("checked").and_then(Value::as_bool),
        x: body.get("x").and_then(Value::as_f64).unwrap_or(24.0),
        y: body.get("y").and_then(Value::as_f64).unwrap_or(24.0),
    };

    let out = match state.plugins.dispatch_root_widget_click(opts).await {
        Ok(v) => v,
        Err(e) => return json_response(StatusCode::BAD_REQUEST, json!({ "error": e }), &headers),
    };
    let db_mut = out.get("dbMutated").and_then(Value::as_bool) == Some(true);
    let surf_mut = out.get("surfaceMutated").and_then(Value::as_bool) == Some(true);
    if db_mut && state.rpc.is_connected(pc_conn, pc_seen) {
        state.wait_for_snapshot_bump(prev_ver, 260).await;
    }
    if db_mut || surf_mut {
        refresh_display_snapshot(&state).await;
    } else if state.plugins.has_edit_display_handlers().await {
        schedule_surface_refresh(&state, 60, false);
    }

    let (base_snap, light_snap, snap_ver) = {
        let rt = state.runtime.read().await;
        (
            rt.base_snapshot.clone(),
            to_light_client_snapshot(&rt.snapshot),
            rt.snapshot_version,
        )
    };
    let active_overlay = match out.get("activeOverlay").filter(|v| !v.is_null()).cloned() {
        Some(ov) => resolve_plugin_ui_assets(&state, ov, base_snap.as_ref()).await,
        None => Value::Null,
    };
    let raw_floating = state.plugins.get_floating_ui_state(false).await;
    let plugin_floating_ui =
        resolve_plugin_ui_assets(&state, raw_floating, base_snap.as_ref()).await;
    let host_requests = state.plugins.drain_all_host_requests().await;

    let mut resp_obj = out.as_object().cloned().unwrap_or_default();
    resp_obj.insert("ok".into(), Value::Bool(true));
    resp_obj.insert("activeOverlay".into(), active_overlay);
    resp_obj.insert("pluginFloatingUi".into(), plugin_floating_ui);
    resp_obj.insert("hostRequests".into(), Value::Array(host_requests));
    resp_obj.insert("snapshot".into(), light_snap);
    resp_obj.insert("snapshotVersion".into(), json!(snap_ver));
    json_response(StatusCode::OK, Value::Object(resp_obj), &headers)
}

pub async fn delete_plugin(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    peer: PeerIp,
    Path(raw_name): Path<String>,
) -> Response {
    if let Err(resp) = require_auth(&state, &headers, peer) {
        return resp;
    }
    let decoded = percent_decode_str(&raw_name)
        .decode_utf8()
        .map(|cow| cow.into_owned())
        .unwrap_or(raw_name);
    match state.plugins.remove_plugin(&decoded).await {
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
