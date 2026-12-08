// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! Axum HTTP/SSE routes for Phase 1 (Web UI, Auth/CORS, PC Bridge Poll & RPC, State, Command, Assets).

use std::convert::Infallible;
use std::fs;
use std::net::SocketAddr;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use axum::body::Body;
use axum::extract::{
    ConnectInfo, DefaultBodyLimit, FromRequestParts, Path as AxumPath, Query, Request, State,
};
use axum::http::request::Parts;
use axum::http::{header, HeaderMap, HeaderName, HeaderValue, Method, StatusCode};
use axum::middleware::{self, Next};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::{delete, get, post};
use axum::Router;
use base64::Engine as _;
use futures_util::stream::Stream;
use risumote_core::journal::is_strict_prefix_messages;
use risumote_core::security::{
    cors_headers, extract_cookie_values, extract_request_token, safe_token_equal,
};
use serde::Deserialize;
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};

use crate::direct_routes::{
    delete_presets_custom, get_chat_journal_status, get_lorebook, get_ooc_entries,
    get_presets_direct, get_presets_leave, get_presets_leave_download, get_presets_leave_guide,
    post_chat_cancel, post_chat_journal_dismiss, post_chat_journal_recover_araya,
    post_chat_journal_restore, post_chat_reroll, post_chat_send, post_lorebook_selection,
    post_ooc_ask, post_ooc_entry_delete, post_ooc_entry_save, post_ooc_entry_toggle,
    post_ooc_migrate, post_presets_custom, post_presets_direct,
};
use crate::media_routes::{
    get_tts_discover, get_tts_scripts, post_tts_analyze, post_tts_analyze_bot_cast,
    post_tts_characters, post_tts_models, post_tts_script_delete, post_tts_script_get,
    post_tts_script_save, post_tts_synthesize, post_tts_test, post_tts_voice_profiles,
};
use crate::module_routes::{
    post_modules_interaction, post_triggers_run, rebuild_displayed_snapshot,
};
use crate::router_routes::{
    delete_logs, get_log_detail, get_logs, get_router_providers, get_v1_models, post_router_config,
    post_router_models, post_translate, post_translations_lookup, post_translations_segments,
    post_v1_chat_completions,
};
use crate::state::{
    now_ms, parse_data_image_uri, AppState, CachedAsset, CachedCharAssetList, CharAssetItem,
    PC_ASSET_MAX_SINGLE_BYTES,
};
use crate::stores::{is_explicit_chat_uuid, ChatJournalStore, JournalEntry};
use crate::web_ui::render_web_app;

async fn pre_auth_middleware(
    State(state): State<Arc<AppState>>,
    peer: PeerIp,
    req: Request,
    next: Next,
) -> Response {
    if req.method() == Method::OPTIONS {
        return next.run(req).await;
    }
    if let Err(resp) = require_auth(&state, req.headers(), peer) {
        return resp;
    }
    next.run(req).await
}

async fn pre_proxy_auth_middleware(
    State(state): State<Arc<AppState>>,
    peer: PeerIp,
    req: Request,
    next: Next,
) -> Response {
    if req.method() == Method::OPTIONS {
        return next.run(req).await;
    }
    if let Err(resp) = crate::router_routes::require_proxy_auth(&state, req.headers(), &peer) {
        return resp;
    }
    next.run(req).await
}

pub fn build_router(state: Arc<AppState>) -> Router {
    let authed_api = Router::new()
        .route(
            "/api/pc/poll",
            post(post_pc_poll).layer(DefaultBodyLimit::max(25 * 1024 * 1024)),
        )
        .route("/api/pc/rpc-wait", post(post_pc_rpc_wait))
        .route(
            "/api/pc/rpc-result",
            post(post_pc_rpc_result).layer(DefaultBodyLimit::max(256 * 1024 * 1024)),
        )
        .route(
            "/api/update/status",
            get(crate::update_routes::get_update_status),
        )
        .route(
            "/api/update/check",
            post(crate::update_routes::post_update_check),
        )
        .route(
            "/api/update/apply",
            post(crate::update_routes::post_update_apply),
        )
        .route("/api/activity/stream", get(get_activity_stream))
        .route("/api/state", get(get_state))
        .route("/api/bot-thumb/assets", get(get_bot_thumb_assets))
        .route(
            "/api/bot-thumb",
            post(post_bot_thumb).layer(DefaultBodyLimit::max(10 * 1024 * 1024)),
        )
        .route(
            "/api/command",
            post(post_command).layer(DefaultBodyLimit::max(25 * 1024 * 1024)),
        )
        .route(
            "/api/router/config",
            get(get_router_config).post(post_router_config),
        )
        .route("/api/router/providers", get(get_router_providers))
        .route("/api/router/models", post(post_router_models))
        .route("/api/logs", get(get_logs).delete(delete_logs))
        .route("/api/logs/{req_id}", get(get_log_detail))
        .route("/api/translations/lookup", post(post_translations_lookup))
        .route(
            "/api/translations/segments",
            post(post_translations_segments).layer(DefaultBodyLimit::max(25 * 1024 * 1024)),
        )
        .route("/api/translate", post(post_translate))
        .route("/api/chat/send", post(post_chat_send))
        .route("/api/chat/cancel", post(post_chat_cancel))
        .route("/api/chat/reroll", post(post_chat_reroll))
        .route("/api/presets/leave", get(get_presets_leave))
        .route(
            "/api/presets/leave/download",
            get(get_presets_leave_download),
        )
        .route("/api/presets/leave/guide", get(get_presets_leave_guide))
        .route(
            "/api/presets/direct",
            get(get_presets_direct).post(post_presets_direct),
        )
        .route(
            "/api/presets/custom",
            post(post_presets_custom).layer(DefaultBodyLimit::max(25 * 1024 * 1024)),
        )
        .route("/api/presets/custom/{id}", delete(delete_presets_custom))
        .route("/api/lorebook", get(get_lorebook))
        .route("/api/lorebook/selection", post(post_lorebook_selection))
        .route("/api/ooc/entries", get(get_ooc_entries))
        .route("/api/ooc/ask", post(post_ooc_ask))
        .route("/api/ooc/entry/save", post(post_ooc_entry_save))
        .route("/api/ooc/entry/toggle", post(post_ooc_entry_toggle))
        .route("/api/ooc/entry/delete", post(post_ooc_entry_delete))
        .route("/api/ooc/migrate", post(post_ooc_migrate))
        .route("/api/chat-journal/status", get(get_chat_journal_status))
        .route("/api/chat-journal/restore", post(post_chat_journal_restore))
        .route("/api/chat-journal/dismiss", post(post_chat_journal_dismiss))
        .route(
            "/api/chat-journal/recover-araya",
            post(post_chat_journal_recover_araya),
        )
        .route("/api/triggers/run", post(post_triggers_run))
        .route("/api/modules/interaction", post(post_modules_interaction))
        .route("/api/tts/analyze", post(post_tts_analyze))
        .route("/api/tts/script/get", post(post_tts_script_get))
        .route("/api/tts/script/save", post(post_tts_script_save))
        .route("/api/tts/script/delete", post(post_tts_script_delete))
        .route("/api/tts/scripts", get(get_tts_scripts))
        .route("/api/tts/synthesize", post(post_tts_synthesize))
        .route("/api/tts/test", post(post_tts_test))
        .route("/api/tts/models", post(post_tts_models))
        .route("/api/tts/voice-profiles", post(post_tts_voice_profiles))
        .route("/api/tts/discover", get(get_tts_discover))
        .route("/api/tts/analyze-bot-cast", post(post_tts_analyze_bot_cast))
        .route("/api/tts/chat-cast", post(post_tts_characters))
        .route("/api/tts/characters", post(post_tts_characters))
        .route("/api/plugins", get(crate::plugin_routes::get_plugins))
        .route(
            "/api/plugins/settings",
            post(crate::plugin_routes::post_plugins_settings),
        )
        .route(
            "/api/plugins/sync-pc",
            post(crate::plugin_routes::post_plugins_sync_pc),
        )
        .route(
            "/api/plugins/reload-pc",
            post(crate::plugin_routes::post_plugins_reload_pc),
        )
        .route(
            "/api/plugins/upload",
            post(crate::plugin_routes::post_plugins_upload)
                .layer(DefaultBodyLimit::max(64 * 1024 * 1024)),
        )
        .route(
            "/api/plugins/toggle",
            post(crate::plugin_routes::post_plugins_toggle),
        )
        .route(
            "/api/plugins/args",
            post(crate::plugin_routes::post_plugins_args),
        )
        .route(
            "/api/plugins/gui-srcdoc",
            get(crate::plugin_routes::get_plugins_gui_srcdoc),
        )
        .route(
            "/api/plugins/live-gui-srcdoc",
            get(crate::plugin_routes::get_plugins_live_gui_srcdoc),
        )
        .route(
            "/api/plugins/live-gui-open",
            post(crate::plugin_routes::post_plugins_live_gui_open),
        )
        .route(
            "/api/plugins/live-gui-event",
            post(crate::plugin_routes::post_plugins_live_gui_event),
        )
        .route(
            "/api/plugins/live-gui-close",
            post(crate::plugin_routes::post_plugins_live_gui_close),
        )
        .route(
            "/api/plugins/live-gui-poll",
            post(crate::plugin_routes::post_plugins_live_gui_poll),
        )
        .route(
            "/api/plugins/live-gui-files",
            post(crate::plugin_routes::post_plugins_live_gui_files)
                .layer(DefaultBodyLimit::max(32 * 1024 * 1024)),
        )
        .route(
            "/api/plugins/runtime-recall",
            get(crate::plugin_routes::get_plugins_runtime_recall),
        )
        .route(
            "/api/plugins/gui-rpc",
            post(crate::plugin_routes::post_plugins_gui_rpc),
        )
        .route(
            "/api/plugins/gui-rpc-batch",
            post(crate::plugin_routes::post_plugins_gui_rpc_batch),
        )
        .route(
            "/api/plugins/surface-action",
            post(crate::plugin_routes::post_plugins_surface_action),
        )
        .route(
            "/api/plugins/floating-open",
            post(crate::plugin_routes::post_plugins_floating_open),
        )
        .route(
            "/api/plugins/root-drag",
            post(crate::plugin_routes::post_plugins_root_drag),
        )
        .route(
            "/api/plugins/root-click",
            post(crate::plugin_routes::post_plugins_root_click),
        )
        .route(
            "/api/plugins/{name}",
            axum::routing::delete(crate::plugin_routes::delete_plugin),
        )
        .route_layer(middleware::from_fn_with_state(
            state.clone(),
            pre_auth_middleware,
        ));

    let authed_proxy = Router::new()
        .route("/v1/models", get(get_v1_models))
        .route(
            "/v1/chat/completions",
            post(post_v1_chat_completions).layer(DefaultBodyLimit::max(25 * 1024 * 1024)),
        )
        .route_layer(middleware::from_fn_with_state(
            state.clone(),
            pre_proxy_auth_middleware,
        ));

    Router::new()
        .route("/", get(get_index))
        .route("/index.html", get(get_index))
        .route("/favicon.ico", get(get_favicon))
        .route("/api/asset/bot-thumb/{cha_id}", get(get_bot_thumb))
        .route("/api/asset/char-asset/{c_idx}/{a_idx}", get(get_char_asset))
        .route("/api/asset/{asset_id}", get(get_cached_asset))
        .route(
            "/api/plugins/vm-blob/{id}",
            get(crate::plugin_routes::get_plugins_vm_blob),
        )
        .route(
            "/api/plugins/vm-download/{id}",
            get(crate::plugin_routes::get_plugins_vm_download),
        )
        .merge(authed_api)
        .merge(authed_proxy)
        .fallback(handle_fallback)
        .layer(middleware::from_fn(options_cors_middleware))
        .with_state(state)
}

pub(crate) fn header_str<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    headers.get(name).and_then(|v| v.to_str().ok())
}

pub(crate) fn apply_cors(headers: &HeaderMap, out: &mut HeaderMap) {
    let origin = header_str(headers, "origin");
    let host = header_str(headers, "host");
    for (k, v) in cors_headers(origin, host) {
        if let (Ok(hn), Ok(hv)) = (
            HeaderName::from_bytes(k.as_bytes()),
            HeaderValue::from_str(&v),
        ) {
            out.insert(hn, hv);
        }
    }
}

pub(crate) fn json_response(status: StatusCode, data: Value, req_headers: &HeaderMap) -> Response {
    json_response_with_headers(status, data, req_headers, &[])
}

pub(crate) fn json_response_with_headers(
    status: StatusCode,
    data: Value,
    req_headers: &HeaderMap,
    extra: &[(&str, &str)],
) -> Response {
    let body = serde_json::to_string(&data).unwrap_or_else(|_| "{}".to_string());
    let mut out = HeaderMap::new();
    out.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/json; charset=utf-8"),
    );
    apply_cors(req_headers, &mut out);
    for (k, v) in extra {
        if let (Ok(hn), Ok(hv)) = (
            HeaderName::from_bytes(k.as_bytes()),
            HeaderValue::from_str(v),
        ) {
            if hn == header::SET_COOKIE {
                out.append(hn, hv);
            } else {
                out.insert(hn, hv);
            }
        }
    }
    (status, out, body).into_response()
}

pub(crate) struct PeerIp(pub(crate) String);

impl<S> FromRequestParts<S> for PeerIp
where
    S: Send + Sync,
{
    type Rejection = Infallible;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        let ip = parts
            .extensions
            .get::<ConnectInfo<SocketAddr>>()
            .map(|ConnectInfo(addr)| addr.ip().to_string())
            .unwrap_or_else(|| "unknown".to_string());
        Ok(Self(ip))
    }
}

pub(crate) fn require_auth(
    state: &AppState,
    req_headers: &HeaderMap,
    peer: PeerIp,
) -> Result<(), Response> {
    let ip = peer.0;
    if state.auth_limiter.is_blocked(&ip) {
        return Err(json_response_with_headers(
            StatusCode::TOO_MANY_REQUESTS,
            json!({ "error": "Too many failed authentication attempts. Try again later." }),
            req_headers,
            &[("Retry-After", "60")],
        ));
    }
    let provided = extract_request_token(
        header_str(req_headers, "x-risumote-token")
            .or_else(|| header_str(req_headers, "x-risustand-token")),
        header_str(req_headers, "authorization"),
    );
    if !safe_token_equal(&provided, &state.token) {
        let blocked = state.auth_limiter.record_failure(&ip);
        if blocked {
            return Err(json_response_with_headers(
                StatusCode::TOO_MANY_REQUESTS,
                json!({ "error": "Too many failed authentication attempts. Try again later." }),
                req_headers,
                &[("Retry-After", "60")],
            ));
        }
        return Err(json_response(
            StatusCode::UNAUTHORIZED,
            json!({ "error": "Unauthorized: Invalid token" }),
            req_headers,
        ));
    }
    state.auth_limiter.reset(&ip);
    Ok(())
}

pub(crate) fn require_asset_auth(
    state: &AppState,
    req_headers: &HeaderMap,
) -> Result<(), Response> {
    let provided = extract_request_token(
        header_str(req_headers, "x-risumote-token")
            .or_else(|| header_str(req_headers, "x-risustand-token")),
        header_str(req_headers, "authorization"),
    );
    let header_ok = safe_token_equal(&provided, &state.token);
    let cookie_ok = req_headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|raw| extract_cookie_values(Some(raw), "rs_asset_sid"))
        .any(|val| safe_token_equal(&val, &state.asset_cookie_val));
    if !header_ok && !cookie_ok {
        return Err(json_response(
            StatusCode::UNAUTHORIZED,
            json!({ "error": "Unauthorized: Invalid token" }),
            req_headers,
        ));
    }
    Ok(())
}

async fn options_cors_middleware(req: Request, next: Next) -> Response {
    if req.method() == Method::OPTIONS {
        let mut out = HeaderMap::new();
        apply_cors(req.headers(), &mut out);
        return (StatusCode::NO_CONTENT, out).into_response();
    }
    next.run(req).await
}

async fn handle_fallback(headers: HeaderMap) -> Response {
    json_response(
        StatusCode::NOT_FOUND,
        json!({ "error": "Not found" }),
        &headers,
    )
}

async fn get_index(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    Html(render_web_app(state.port, &state.relay_version))
}

async fn get_favicon() -> impl IntoResponse {
    (
        StatusCode::NO_CONTENT,
        [(header::CACHE_CONTROL, "public, max-age=86400")],
    )
}

#[derive(Deserialize)]
struct StateQuery {
    cv: Option<String>,
    sv: Option<String>,
}

fn parse_rev(raw: Option<&str>) -> Option<u64> {
    let s = raw?.trim();
    if s.is_empty() {
        return None;
    }
    s.parse::<u64>().ok()
}

pub(crate) fn to_light_client_snapshot(snap: &Value) -> Value {
    let Some(obj) = snap.as_object() else {
        return snap.clone();
    };
    let Some(ctx) = obj.get("charContext").and_then(|v| v.as_object()) else {
        return snap.clone();
    };
    if !ctx.contains_key("loreEntries") {
        return snap.clone();
    }
    let mut light_ctx = ctx.clone();
    light_ctx.remove("loreEntries");
    let mut out = obj.clone();
    out.insert("charContext".to_string(), Value::Object(light_ctx));
    Value::Object(out)
}

async fn get_state(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    peer: PeerIp,
    Query(query): Query<StateQuery>,
) -> Response {
    if let Err(resp) = require_auth(&state, &headers, peer) {
        return resp;
    }

    let req_cv = parse_rev(query.cv.as_deref());
    let req_sv = parse_rev(query.sv.as_deref());
    let now = now_ms();

    let (
        connected,
        bridge_version,
        plugin_version,
        generating,
        direct_generating,
        last_direct_error,
        last_direct_run,
        last_trigger_event,
        catalog_version,
        snapshot_version,
        last_ooc_event,
        catalog_opt,
        snapshot_opt,
        full_catalog,
        full_snap,
        active_reroll,
    ) = {
        let mut rt = state.runtime.write().await;
        let connected = now.saturating_sub(rt.pc_last_seen) < 12_000;
        rt.pc_connected = connected;
        let native_pending = rt.native_request_pending_since > 0
            && connected
            && now.saturating_sub(rt.native_request_pending_since) < 180_000;

        if let Some(ev_at) = rt
            .last_trigger_event
            .as_ref()
            .and_then(|v| v.get("at"))
            .and_then(|v| v.as_u64())
        {
            if ev_at > 0 && now.saturating_sub(ev_at) > 120_000 {
                rt.last_trigger_event = None;
            }
        }

        let catalog_opt = if req_cv != Some(rt.catalog_version) {
            Some(rt.catalog.clone())
        } else {
            None
        };
        let snapshot_opt = if req_sv != Some(rt.snapshot_version) {
            Some(to_light_client_snapshot(&rt.snapshot))
        } else {
            None
        };

        (
            connected,
            rt.bridge_version.clone(),
            rt.plugin_version.clone(),
            rt.generating || native_pending,
            rt.direct_generating,
            rt.last_direct_error.clone(),
            rt.last_direct_run.clone(),
            rt.last_trigger_event.clone(),
            rt.catalog_version,
            rt.snapshot_version,
            rt.last_ooc_event.clone(),
            catalog_opt,
            snapshot_opt,
            rt.catalog.clone(),
            rt.base_snapshot
                .clone()
                .unwrap_or_else(|| rt.snapshot.clone()),
            rt.active_reroll.clone(),
        )
    };

    let bot_thumbs = state.public_bot_thumbs().await;
    let (chat_persistence, ooc_summary) = {
        let mut journal = state.chat_journal.write().await;
        let cp = journal.build_public_persistence_state(
            &full_catalog,
            Some(&full_snap),
            active_reroll.as_ref(),
            generating || direct_generating,
        );
        let ooc_sum = state.ooc_store.read().await.get_summary_for_snapshot(
            &full_snap,
            &full_catalog,
            &journal,
        );
        (cp, ooc_sum)
    };
    let update_available = state
        .update_state
        .read()
        .await
        .info
        .as_ref()
        .is_some_and(|i| i.available);
    let mut payload = json!({
        "pcConnected": connected,
        "bridgeVersion": bridge_version,
        "relayVersion": state.relay_version,
        "pluginVersion": plugin_version,
        "updateAvailable": update_available,
        "generating": generating,
        "directGenerating": direct_generating,
        "liveGeneration": state.live_generation_snapshot(),
        "lastDirectError": last_direct_error,
        "lastDirectRun": last_direct_run,
        "lastTriggerEvent": last_trigger_event,
        "catalogVersion": catalog_version,
        "snapshotVersion": snapshot_version,
        "runtimeActivity": state.activity_snapshot(),
        "pluginFloatingUi": crate::plugin_routes::resolve_plugin_ui_assets(
            &state,
            state.plugins.get_floating_ui_state(false).await,
            Some(&full_snap),
        )
        .await,
        "botThumbs": Value::Object(bot_thumbs),
        "chatPersistence": chat_persistence,
        "oocSummary": ooc_summary,
        "lastOocEvent": last_ooc_event,
    });

    if let Some(obj) = payload.as_object_mut() {
        if let Some(cat) = catalog_opt {
            obj.insert("catalog".to_string(), cat);
        }
        if let Some(snap) = snapshot_opt {
            obj.insert("snapshot".to_string(), snap);
        }
    }

    let cookie = format!(
        "rs_asset_sid={}; Path=/api; HttpOnly; SameSite=Strict",
        state.asset_cookie_val
    );
    let expire_legacy_cookie =
        "rs_asset_sid=; Path=/api/asset; Max-Age=0; HttpOnly; SameSite=Strict";
    json_response_with_headers(
        StatusCode::OK,
        payload,
        &headers,
        &[
            ("Set-Cookie", &cookie),
            ("Set-Cookie", expire_legacy_cookie),
        ],
    )
}

async fn post_pc_poll(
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

    let externalized_snap = if let Some(snap) = body.get("snapshot").filter(|v| v.is_object()) {
        let mut assets = state.assets.write().await;
        Some(assets.externalize_snapshot(&state.asset_hmac_key, snap))
    } else {
        None
    };

    let mut rt = state.runtime.write().await;
    let now = now_ms();
    rt.pc_connected = true;
    rt.pc_last_seen = now;
    if let Some(bv) = body.get("bridgeVersion").and_then(|v| v.as_str()) {
        rt.bridge_version = bv.to_string();
    } else if rt.bridge_version.is_empty() {
        rt.bridge_version = "1.0.0".to_string();
    }
    rt.plugin_version = body
        .get("pluginVersion")
        .and_then(|v| v.as_str())
        .map(|s| s.chars().take(32).collect());
    rt.generating = body
        .get("generating")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);

    if rt.native_request_dispatched && !rt.generating {
        rt.native_request_pending_since = 0;
        rt.native_request_dispatched = false;
        let is_native_reroll = rt
            .active_reroll
            .as_ref()
            .and_then(|v| v.get("mode"))
            .and_then(|v| v.as_str())
            == Some("native");
        if is_native_reroll {
            if let Some(ar) = rt.active_reroll.take() {
                let ci = ar.get("charIndex").and_then(|v| v.as_i64()).unwrap_or(-1);
                let chi = ar.get("chatIndex").and_then(|v| v.as_i64()).unwrap_or(-1);
                rt.last_completed_reroll = Some(json!({
                    "charIndex": ci,
                    "chatIndex": chi,
                    "at": now,
                }));
            }
        }
    }

    if let Some(cat) = body.get("catalog").filter(|v| !v.is_null()) {
        rt.catalog = cat.clone();
        rt.catalog_version += 1;
    }

    let mut bumped_snapshot = false;
    let mut rebuild_seq: Option<u64> = None;
    if let Some(ext_snap) = externalized_snap {
        rt.base_snapshot_seq += 1;
        rebuild_seq = Some(rt.base_snapshot_seq);
        rt.base_snapshot = Some(ext_snap.clone());
        rt.snapshot = ext_snap;
        rt.snapshot_version += 1;
        bumped_snapshot = true;
    }

    let journal_commits: Vec<Value> = body
        .get("journalCommits")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();

    let reconcile_cat = if body.get("catalog").is_some_and(|v| !v.is_null())
        || bumped_snapshot
        || body.get("unpersistedChars").is_some_and(Value::is_array)
        || body.get("pcCharIndex").is_some_and(Value::is_number)
        || !journal_commits.is_empty()
    {
        Some((
            rt.catalog.clone(),
            rt.base_snapshot
                .clone()
                .unwrap_or_else(|| rt.snapshot.clone()),
            rt.active_reroll.clone(),
        ))
    } else {
        None
    };

    if let Some(tev) = body.get("triggerEvent").filter(|v| !v.is_null()) {
        rt.last_trigger_event = Some(tev.clone());
    }

    let chars_empty = rt
        .catalog
        .get("characters")
        .and_then(|v| v.as_array())
        .map(|a| a.is_empty())
        .unwrap_or(true);
    let snap_idx_invalid = rt
        .snapshot
        .get("charIndex")
        .and_then(|v| v.as_i64())
        .map(|n| n < 0)
        .unwrap_or(true);
    let need_full_sync = chars_empty || snap_idx_invalid;

    rt.prune_command_queue(now);
    let inline_rpc_calls = state.rpc.take_inline_calls(64);
    let supports_batch = body
        .get("supportsBatchCommands")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);

    let resp_json = if supports_batch {
        let mut commands = Vec::new();
        while commands.len() < 10 {
            let Some(cmd) = rt.command_queue.pop_front() else {
                break;
            };
            let is_native_gen = cmd.cmd_type == "send_chat" || cmd.cmd_type == "reroll_message";
            commands.push(serde_json::to_value(&cmd).unwrap_or(Value::Null));
            if is_native_gen {
                rt.native_request_dispatched = true;
                if rt.native_request_pending_since == 0 {
                    rt.native_request_pending_since = now;
                }
                break;
            }
        }
        let first_cmd = commands.first().cloned().unwrap_or(Value::Null);
        json!({
            "ok": true,
            "command": first_cmd,
            "commands": commands,
            "rpcCalls": inline_rpc_calls,
            "supportsHostRpc": true,
            "needFullSync": need_full_sync,
            "relayVersion": state.relay_version,
        })
    } else {
        let next_cmd = rt.command_queue.pop_front();
        if let Some(ref cmd) = next_cmd {
            if cmd.cmd_type == "send_chat" || cmd.cmd_type == "reroll_message" {
                rt.native_request_dispatched = true;
                if rt.native_request_pending_since == 0 {
                    rt.native_request_pending_since = now;
                }
            }
        }
        json!({
            "ok": true,
            "command": next_cmd,
            "rpcCalls": inline_rpc_calls,
            "supportsHostRpc": true,
            "needFullSync": need_full_sync,
            "relayVersion": state.relay_version,
        })
    };

    drop(rt);
    if let Some(seq) = rebuild_seq {
        state.plugins.invalidate_read_cache().await;
        let st_bg = state.clone();
        let mut jh = tokio::spawn(async move {
            let _running = st_bg.surface_refresh.running.lock().await;
            rebuild_displayed_snapshot(&st_bg, seq).await
        });
        let timed_out_res = tokio::select! {
            res = &mut jh => Some(res),
            _ = tokio::time::sleep(Duration::from_millis(4500)) => None,
        };
        match timed_out_res {
            Some(Ok(true)) => {
                state.runtime.write().await.snapshot_version += 1;
                state.snapshot_notify.notify_waiters();
            }
            Some(_) => {}
            None => {
                let st_notify = state.clone();
                tokio::spawn(async move {
                    if let Ok(true) = jh.await {
                        st_notify.runtime.write().await.snapshot_version += 1;
                        st_notify.snapshot_notify.notify_waiters();
                    }
                });
            }
        }
    }
    if let Some((rec_cat, rec_snap, rec_reroll)) = reconcile_cat {
        let pc_ci = body
            .get("pcCharIndex")
            .and_then(Value::as_i64)
            .map(|n| n as isize);
        let pc_cid = body.get("pcCharId").and_then(Value::as_str);
        let unpersisted = body.get("unpersistedChars");
        {
            let mut journal = state.chat_journal.write().await;
            for jc in &journal_commits {
                let Some(chat_obj) = jc
                    .get("chatObj")
                    .filter(|v| v.is_object() && v.get("message").is_some_and(Value::is_array))
                else {
                    continue;
                };
                let ci = json_val_to_i64(jc.get("charIndex")).unwrap_or(-1) as isize;
                let chi = json_val_to_i64(jc.get("chatIndex")).unwrap_or(-1) as isize;
                let cha_id = jc.get("chaId").and_then(Value::as_str).unwrap_or("").trim();
                let char_name = jc
                    .get("charName")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim();
                let source = jc
                    .get("source")
                    .and_then(Value::as_str)
                    .unwrap_or("pc_journal_commit");
                let persisted = jc
                    .get("persistedToDisk")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let char_hint = json!({
                    "chaId": cha_id,
                    "name": char_name,
                });
                let rpc_hint = json!({
                    "chaId": cha_id,
                    "charName": char_name,
                    "persistedToDisk": persisted,
                });
                journal.record_commit(
                    ci,
                    chi,
                    &rec_cat,
                    Some(&rec_snap),
                    Some(&char_hint),
                    chat_obj,
                    source,
                    Some(&rpc_hint),
                );
            }
            journal.reconcile_with_pc(
                &rec_cat,
                Some(&rec_snap),
                pc_ci,
                pc_cid,
                unpersisted,
                rec_reroll.as_ref(),
            );
        }
        flush_pending_auto_replays(state.clone());
    }
    if bumped_snapshot {
        state.snapshot_notify.notify_waiters();
    }

    json_response(StatusCode::OK, resp_json, &headers)
}

pub struct JournalReplayOutcome {
    pub rpc_res: Value,
    pub char_index: isize,
    pub chat_index: isize,
    pub restored_count: usize,
}

pub enum JournalReplayError {
    Skipped(&'static str),
    Conflict { cur_len: usize, j_len: usize },
    Rpc(String),
}

pub async fn replay_or_restore_journal_entry(
    state: &Arc<AppState>,
    entry: &JournalEntry,
    catalog: &Value,
    is_auto_replay: bool,
    force: bool,
) -> Result<JournalReplayOutcome, JournalReplayError> {
    let (char_index, chat_index) = ChatJournalStore::resolve_target_indices(entry, catalog);
    if char_index < 0 {
        return Err(JournalReplayError::Skipped("invalid_indices"));
    }
    let j_msgs = entry
        .chat_obj
        .get("message")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let has_explicit_uuid = is_explicit_chat_uuid(&entry.chat_id);

    let try_existing_slot = |target_chat_idx: isize| {
        let state = state.clone();
        let entry = entry.clone();
        async move {
            let (pc_conn, pc_seen) = {
                let rt = state.runtime.read().await;
                (rt.pc_connected, rt.pc_last_seen)
            };
            let current_chat = state
                .rpc
                .invoke(
                    pc_conn,
                    pc_seen,
                    "db.getChat",
                    vec![json!(char_index), json!(target_chat_idx)],
                    Duration::from_secs(15),
                )
                .await
                .map_err(JournalReplayError::Rpc)?;

            let cur_id = current_chat
                .get("id")
                .and_then(Value::as_str)
                .map(str::trim)
                .unwrap_or("");
            if has_explicit_uuid && cur_id != entry.chat_id.trim() {
                return Ok(None);
            }
            if !has_explicit_uuid && is_explicit_chat_uuid(cur_id) {
                return Ok(None);
            }

            let pc_msgs = current_chat
                .get("message")
                .and_then(Value::as_array)
                .map(Vec::as_slice)
                .unwrap_or(&[]);
            let j_len = entry
                .chat_obj
                .get("message")
                .and_then(Value::as_array)
                .map_or(0, Vec::len);
            if is_auto_replay {
                let j_slice = entry
                    .chat_obj
                    .get("message")
                    .and_then(Value::as_array)
                    .map(Vec::as_slice)
                    .unwrap_or(&[]);
                if !is_strict_prefix_messages(pc_msgs, j_slice) {
                    return Err(JournalReplayError::Skipped("diverged"));
                }
            } else if !force && pc_msgs.len() >= j_len && j_len > 0 {
                return Err(JournalReplayError::Conflict {
                    cur_len: pc_msgs.len(),
                    j_len,
                });
            }

            let restored_count = j_len.saturating_sub(pc_msgs.len());
            let (pc_conn2, pc_seen2) = {
                let rt = state.runtime.read().await;
                (rt.pc_connected, rt.pc_last_seen)
            };
            let rpc_res = state
                .rpc
                .invoke(
                    pc_conn2,
                    pc_seen2,
                    "db.setChat",
                    vec![
                        json!(char_index),
                        json!(target_chat_idx),
                        entry.chat_obj.clone(),
                    ],
                    Duration::from_secs(20),
                )
                .await
                .map_err(JournalReplayError::Rpc)?;
            Ok(Some(JournalReplayOutcome {
                rpc_res,
                char_index,
                chat_index: target_chat_idx,
                restored_count,
            }))
        }
    };

    if chat_index >= 0 {
        if let Some(outcome) = try_existing_slot(chat_index).await? {
            return Ok(outcome);
        }
    }

    // Chat/branch is absent on PC (or slot held a different UUID): re-insert via db.setCharacter
    // so we never overwrite another chat room at chats[0].
    let (pc_conn_char, pc_seen_char) = {
        let rt = state.runtime.read().await;
        (rt.pc_connected, rt.pc_last_seen)
    };
    let mut char_obj = state
        .rpc
        .invoke(
            pc_conn_char,
            pc_seen_char,
            "db.getCharacter",
            vec![json!(char_index)],
            Duration::from_secs(15),
        )
        .await
        .map_err(JournalReplayError::Rpc)?;
    let Some(char_map) = char_obj.as_object_mut() else {
        return Err(JournalReplayError::Rpc(
            "PC 캐릭터 데이터를 불러오지 못했습니다.".to_string(),
        ));
    };
    if !char_map.get("chats").is_some_and(Value::is_array) {
        char_map.insert("chats".into(), Value::Array(Vec::new()));
    }
    let existing_idx = if has_explicit_uuid {
        char_map
            .get("chats")
            .and_then(Value::as_array)
            .and_then(|chats| {
                chats.iter().position(|c| {
                    c.get("id")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .is_some_and(|id| id == entry.chat_id.trim())
                })
            })
    } else {
        None
    };
    if let Some(found_idx) = existing_idx {
        if let Some(outcome) = try_existing_slot(found_idx as isize).await? {
            return Ok(outcome);
        }
    }

    let mut branch_obj = entry.chat_obj.clone();
    if let Some(bm) = branch_obj.as_object_mut() {
        if has_explicit_uuid
            && bm
                .get("id")
                .and_then(Value::as_str)
                .map(str::trim)
                .unwrap_or("")
                .is_empty()
        {
            bm.insert("id".into(), Value::String(entry.chat_id.clone()));
        }
        if bm
            .get("name")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("")
            .is_empty()
            && !entry.chat_name.trim().is_empty()
        {
            bm.insert("name".into(), Value::String(entry.chat_name.clone()));
        }
    }
    let new_chat_idx = {
        let chats = char_map
            .get_mut("chats")
            .and_then(Value::as_array_mut)
            .expect("chats array ensured");
        chats.push(branch_obj);
        (chats.len() - 1) as isize
    };
    if char_map
        .get("chatPage")
        .and_then(Value::as_i64)
        .is_none_or(|p| p < 0)
    {
        char_map.insert("chatPage".into(), json!(new_chat_idx));
    }

    let (pc_conn_set, pc_seen_set) = {
        let rt = state.runtime.read().await;
        (rt.pc_connected, rt.pc_last_seen)
    };
    let rpc_res = state
        .rpc
        .invoke(
            pc_conn_set,
            pc_seen_set,
            "db.setCharacter",
            vec![json!(char_index), char_obj],
            Duration::from_secs(20),
        )
        .await
        .map_err(JournalReplayError::Rpc)?;
    Ok(JournalReplayOutcome {
        rpc_res,
        char_index,
        chat_index: new_chat_idx,
        restored_count: j_msgs.len(),
    })
}

pub fn flush_pending_auto_replays(state: Arc<AppState>) {
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(15)).await;
        let _guard = state.auto_replay_lock.lock().await;
        let (pc_conn, pc_seen, is_gen) = {
            let rt = state.runtime.read().await;
            (
                rt.pc_connected,
                rt.pc_last_seen,
                rt.generating || rt.direct_generating,
            )
        };
        if !state.rpc.is_connected(pc_conn, pc_seen) || is_gen {
            return;
        }
        let candidates = state
            .chat_journal
            .write()
            .await
            .collect_auto_replay_candidates(is_gen);
        for (key, entry, _) in candidates {
            let (cur_is_gen, cat) = {
                let rt = state.runtime.read().await;
                (rt.generating || rt.direct_generating, rt.catalog.clone())
            };
            let active_on_pc = {
                let j = state.chat_journal.read().await;
                !j.pc_char_id.is_empty() && j.pc_char_id == entry.cha_id
            };
            if cur_is_gen || active_on_pc {
                state
                    .chat_journal
                    .write()
                    .await
                    .finish_auto_replay_failure(&key, None, false);
                continue;
            }
            match replay_or_restore_journal_entry(&state, &entry, &cat, true, false).await {
                Ok(outcome) => {
                    state.plugins.invalidate_read_cache().await;
                    let persisted_to_disk = outcome
                        .rpc_res
                        .get("persistedToDisk")
                        .and_then(Value::as_bool)
                        .unwrap_or(false);
                    let mut journal = state.chat_journal.write().await;
                    journal.set_entry_chat_index(&key, outcome.char_index, outcome.chat_index);
                    journal.finish_auto_replay_success(
                        &key,
                        persisted_to_disk,
                        outcome.restored_count,
                    );
                    drop(journal);
                    state.runtime.write().await.snapshot_version += 1;
                    state.snapshot_notify.notify_waiters();
                }
                Err(JournalReplayError::Skipped(reason)) => {
                    state.chat_journal.write().await.finish_auto_replay_failure(
                        &key,
                        Some(reason),
                        false,
                    );
                }
                Err(JournalReplayError::Conflict { .. }) => {
                    state
                        .chat_journal
                        .write()
                        .await
                        .finish_auto_replay_failure(&key, None, false);
                }
                Err(JournalReplayError::Rpc(_)) => {
                    state
                        .chat_journal
                        .write()
                        .await
                        .finish_auto_replay_failure(&key, None, true);
                }
            }
        }
    });
}

async fn post_pc_rpc_wait(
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

    {
        let mut rt = state.runtime.write().await;
        rt.pc_connected = true;
        rt.pc_last_seen = now_ms();
    }
    let first_sync = state.rpc.mark_client_active();
    let has_pending_rollbacks = !state.chat_journal.read().await.rollbacks_by_key.is_empty();
    if first_sync || has_pending_rollbacks {
        flush_pending_auto_replays(state.clone());
    }
    {
        let st = state.clone();
        tokio::spawn(async move {
            if first_sync {
                if st.plugins.sync_pc_plugins().await.is_ok() {
                    crate::module_routes::refresh_display_snapshot(&st).await;
                }
            } else {
                let _ = st.plugins.flush_dirty_store_ops().await;
            }
        });
    }

    let raw_timeout = body
        .get("timeoutMs")
        .and_then(|v| v.as_u64())
        .unwrap_or(12_000);
    let timeout_ms = raw_timeout.clamp(500, 15_000);
    let calls = state.rpc.wait_for_calls(timeout_ms).await;

    json_response(
        StatusCode::OK,
        json!({ "ok": true, "calls": calls }),
        &headers,
    )
}

async fn post_pc_rpc_result(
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

    {
        let mut rt = state.runtime.write().await;
        rt.pc_connected = true;
        rt.pc_last_seen = now_ms();
    }
    let _ = state.rpc.mark_client_active();

    let results = body
        .get("results")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    state.rpc.deliver_results(results);

    json_response(StatusCode::OK, json!({ "ok": true }), &headers)
}

async fn get_activity_stream(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    peer: PeerIp,
) -> Response {
    if let Err(resp) = require_auth(&state, &headers, peer) {
        return resp;
    }

    let initial = state.activity_snapshot();
    let rx = state.activity.subscribe();
    let shutdown_rx = state.subscribe_shutdown();

    let combined: std::pin::Pin<Box<dyn Stream<Item = Result<Event, Infallible>> + Send>> =
        Box::pin(futures_util::stream::unfold(
            (Some(initial), rx, shutdown_rx),
            |(mut initial_opt, mut rx, mut shutdown_rx)| async move {
                if let Some(init) = initial_opt.take() {
                    if *shutdown_rx.borrow() {
                        return None;
                    }
                    let ev =
                        Event::default().data(serde_json::to_string(&init).unwrap_or_default());
                    return Some((Ok(ev), (None, rx, shutdown_rx)));
                }
                loop {
                    if *shutdown_rx.borrow() {
                        return None;
                    }
                    tokio::select! {
                        biased;
                        _ = shutdown_rx.changed() => return None,
                        msg = rx.recv() => match msg {
                            Ok(val) => {
                                if let Ok(s) = serde_json::to_string(&val) {
                                    return Some((Ok(Event::default().data(s)), (None, rx, shutdown_rx)));
                                }
                            }
                            Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                            Err(tokio::sync::broadcast::error::RecvError::Closed) => return None,
                        }
                    }
                }
            },
        ));

    let sse = Sse::new(combined).keep_alive(
        KeepAlive::new()
            .interval(Duration::from_secs(20))
            .text("keepalive"),
    );

    let mut resp = sse.into_response();
    let mut extra = HeaderMap::new();
    apply_cors(&headers, &mut extra);
    resp.headers_mut().extend(extra);
    resp
}

async fn get_router_config(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    peer: PeerIp,
) -> Response {
    if let Err(resp) = require_auth(&state, &headers, peer) {
        return resp;
    }
    let (changed, sanitized) = {
        let presets = state.presets.read().await;
        let mut cfg = state.config.write().await;
        let changed = presets.sync_direct_preset_toggles(&mut cfg);
        let sanitized = state.sanitize_full_config_with_presets(&cfg, &presets);
        (changed, sanitized)
    };
    if changed {
        state.persist_config().await;
    }
    json_response(StatusCode::OK, sanitized, &headers)
}

fn json_val_to_i64(v: Option<&Value>) -> Option<i64> {
    match v? {
        Value::Number(n) => n.as_i64().or_else(|| n.as_f64().map(|f| f as i64)),
        Value::String(s) => s.trim().parse::<i64>().ok(),
        _ => None,
    }
}

async fn wait_for_snapshot_bump(state: &AppState, prev_ver: u64, timeout: Duration) -> bool {
    let deadline = tokio::time::Instant::now() + timeout;
    loop {
        if state.runtime.read().await.snapshot_version > prev_ver {
            return true;
        }
        let now = tokio::time::Instant::now();
        if now >= deadline {
            return false;
        }
        let rem = deadline - now;
        let _ = tokio::time::timeout(rem, state.snapshot_notify.notified()).await;
    }
}

async fn post_command(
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

    let cmd_type = body
        .get("type")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    if cmd_type.is_empty() {
        return json_response(
            StatusCode::BAD_REQUEST,
            json!({ "error": "Missing command type" }),
            &headers,
        );
    }

    if matches!(
        cmd_type.as_str(),
        "toggle_module"
            | "set_chat_modules"
            | "set_char_modules"
            | "select_chat"
            | "select_char"
            | "select_target"
    ) {
        state.modules.invalidate_display_cache().await;
    }

    let payload = body
        .get("payload")
        .cloned()
        .unwrap_or_else(|| Value::Object(Map::new()));

    match cmd_type.as_str() {
        "dismiss_pc_alert" => {
            let ev_id = payload
                .get("eventId")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            let mut rt = state.runtime.write().await;
            let should_clear = rt.last_trigger_event.as_ref().is_some_and(|ev| {
                ev_id.is_empty()
                    || ev.get("id").and_then(|v| v.as_str()) == Some(ev_id)
                    || ev.get("source").and_then(|v| v.as_str()) == Some("pc_alert")
            });
            if should_clear {
                rt.last_trigger_event = None;
            }
        }
        "ack_trigger_event" => {
            let ev_id = payload
                .get("eventId")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            let mut rt = state.runtime.write().await;
            let should_clear = rt.last_trigger_event.as_ref().is_some_and(|ev| {
                ev_id.is_empty() || ev.get("id").and_then(|v| v.as_str()) == Some(ev_id)
            });
            if should_clear {
                rt.last_trigger_event = None;
            }
            return json_response(StatusCode::OK, json!({ "ok": true }), &headers);
        }
        "set_custom_toggle" => {
            if let Some(p) = payload.as_object() {
                let key = p
                    .get("key")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .trim()
                    .to_string();
                let scope = p.get("scope").and_then(|v| v.as_str()).unwrap_or("global");
                if !key.is_empty() {
                    let full_key = if key.starts_with("toggle_") {
                        key
                    } else {
                        format!("toggle_{key}")
                    };
                    let str_val = match p.get("value") {
                        None | Some(Value::Null) => String::new(),
                        Some(Value::String(s)) => s.clone(),
                        Some(other) => other.to_string(),
                    };
                    if scope != "local" {
                        {
                            let mut cfg = state.config.write().await;
                            if str_val.is_empty() {
                                cfg.remote_toggle_values.remove(&full_key);
                            } else {
                                cfg.remote_toggle_values
                                    .insert(full_key.clone(), str_val.clone());
                            }
                        }
                        state.persist_config().await;
                        let mut rt = state.runtime.write().await;
                        let set_in_snap = |snap: &mut Value| {
                            if let Some(obj) = snap.as_object_mut() {
                                if !obj.get("globalToggleValues").is_some_and(|v| v.is_object()) {
                                    obj.insert(
                                        "globalToggleValues".to_string(),
                                        Value::Object(Map::new()),
                                    );
                                }
                                if let Some(gt) = obj
                                    .get_mut("globalToggleValues")
                                    .and_then(|v| v.as_object_mut())
                                {
                                    if str_val.is_empty() {
                                        gt.remove(&full_key);
                                    } else {
                                        gt.insert(full_key.clone(), Value::String(str_val.clone()));
                                    }
                                }
                            }
                        };
                        set_in_snap(&mut rt.snapshot);
                        if let Some(ref mut base) = rt.base_snapshot {
                            set_in_snap(base);
                        }
                        rt.snapshot_version += 1;
                    } else {
                        let p_ci = json_val_to_i64(p.get("charIndex"));
                        let p_chi = json_val_to_i64(p.get("chatIndex"));
                        let mut rt = state.runtime.write().await;
                        let set_local = |snap: &mut Value| {
                            let Some(obj) = snap.as_object_mut() else {
                                return;
                            };
                            let s_ci = json_val_to_i64(obj.get("charIndex"));
                            let s_chi = json_val_to_i64(obj.get("chatIndex"));
                            if p_ci.is_some() && p_ci == s_ci && p_chi.is_some() && p_chi == s_chi {
                                obj.insert(
                                    "useLocallySetGlobalVariables".to_string(),
                                    Value::Bool(true),
                                );
                                if !obj.get("localToggleValues").is_some_and(|v| v.is_object()) {
                                    obj.insert(
                                        "localToggleValues".to_string(),
                                        Value::Object(Map::new()),
                                    );
                                }
                                if let Some(lt) = obj
                                    .get_mut("localToggleValues")
                                    .and_then(|v| v.as_object_mut())
                                {
                                    if str_val.is_empty() {
                                        lt.remove(&full_key);
                                    } else {
                                        lt.insert(full_key.clone(), Value::String(str_val.clone()));
                                    }
                                }
                            }
                        };
                        set_local(&mut rt.snapshot);
                        if let Some(ref mut base) = rt.base_snapshot {
                            set_local(base);
                        }
                        rt.snapshot_version += 1;
                    }
                    crate::module_routes::schedule_surface_refresh(&state, 50, false);
                }
            }
        }
        "truncate_chat" => {
            let mut rt = state.runtime.write().await;
            if rt.direct_generating || rt.generating {
                return json_response(
                    StatusCode::CONFLICT,
                    json!({ "error": "응답 생성 중에는 롤백할 수 없습니다. 생성이 끝난 뒤 다시 시도해 주세요." }),
                    &headers,
                );
            }
            let msg_index = payload.get("msgIndex").and_then(|v| v.as_i64());
            let Some(keep_up_to) = msg_index.filter(|&n| n >= 0) else {
                return json_response(
                    StatusCode::BAD_REQUEST,
                    json!({ "error": "롤백 기준 메시지가 올바르지 않습니다." }),
                    &headers,
                );
            };
            let p_ci = json_val_to_i64(payload.get("charIndex"));
            let p_chi = json_val_to_i64(payload.get("chatIndex"));
            let mut bumped = false;
            let truncate_snap = |snap: &mut Value| -> bool {
                let Some(obj) = snap.as_object_mut() else {
                    return false;
                };
                if p_ci != json_val_to_i64(obj.get("charIndex"))
                    || p_chi != json_val_to_i64(obj.get("chatIndex"))
                {
                    return false;
                }
                if let Some(msgs) = obj.get_mut("messages").and_then(|v| v.as_array_mut()) {
                    msgs.retain(|m| {
                        let idx = m.get("index").and_then(|v| v.as_i64()).unwrap_or(-1);
                        idx <= keep_up_to
                    });
                }
                if let Some(total) = obj.get("totalMessages").and_then(|v| v.as_i64()) {
                    obj.insert(
                        "totalMessages".to_string(),
                        json!(total.min(keep_up_to + 1)),
                    );
                }
                true
            };
            if truncate_snap(&mut rt.snapshot) {
                bumped = true;
            }
            if let Some(ref mut base) = rt.base_snapshot {
                truncate_snap(base);
            }
            if bumped {
                rt.snapshot_version += 1;
            }
            let cat_copy = rt.catalog.clone();
            let snap_copy = rt
                .base_snapshot
                .clone()
                .unwrap_or_else(|| rt.snapshot.clone());
            drop(rt);
            state.chat_journal.write().await.apply_local_command(
                "truncate_chat",
                &payload,
                &cat_copy,
                Some(&snap_copy),
            );
            if let (Some(ci), Some(chi)) = (p_ci.filter(|&n| n >= 0), p_chi.filter(|&n| n >= 0)) {
                let meta = state.ooc_store.read().await.resolve_room_meta(
                    ci as isize,
                    chi as isize,
                    &cat_copy,
                    Some(&snap_copy),
                    None,
                    None,
                );
                state.chat_journal.write().await.dismiss_araya_for_char(
                    &meta.cha_id,
                    &meta.char_name,
                    &cat_copy,
                );
            }
        }
        "delete_message" | "edit_message" => {
            let (cat_copy, snap_copy) = {
                let rt = state.runtime.read().await;
                (
                    rt.catalog.clone(),
                    rt.base_snapshot
                        .clone()
                        .unwrap_or_else(|| rt.snapshot.clone()),
                )
            };
            state.chat_journal.write().await.apply_local_command(
                &cmd_type,
                &payload,
                &cat_copy,
                Some(&snap_copy),
            );
            if cmd_type == "delete_message" {
                if let (Some(ci), Some(chi)) = (
                    json_val_to_i64(payload.get("charIndex")).filter(|&n| n >= 0),
                    json_val_to_i64(payload.get("chatIndex")).filter(|&n| n >= 0),
                ) {
                    let meta = state.ooc_store.read().await.resolve_room_meta(
                        ci as isize,
                        chi as isize,
                        &cat_copy,
                        Some(&snap_copy),
                        None,
                        None,
                    );
                    state.chat_journal.write().await.dismiss_araya_for_char(
                        &meta.cha_id,
                        &meta.char_name,
                        &cat_copy,
                    );
                }
            }
        }
        "delete_chat" => {
            if let (Some(c_idx), Some(ch_idx)) = (
                json_val_to_i64(payload.get("charIndex")).filter(|&n| n >= 0),
                json_val_to_i64(payload.get("chatIndex")).filter(|&n| n >= 0),
            ) {
                let (cat_copy, snap_copy) = {
                    let rt = state.runtime.read().await;
                    (
                        rt.catalog.clone(),
                        rt.base_snapshot
                            .clone()
                            .unwrap_or_else(|| rt.snapshot.clone()),
                    )
                };
                let meta = state.ooc_store.read().await.resolve_room_meta(
                    c_idx as isize,
                    ch_idx as isize,
                    &cat_copy,
                    Some(&snap_copy),
                    None,
                    None,
                );
                let req_chat_id = payload
                    .get("chatId")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty());
                let drop_chat_id = req_chat_id.unwrap_or(&meta.chat_id);
                state
                    .chat_journal
                    .write()
                    .await
                    .drop_chat(&meta.cha_id, drop_chat_id);
                state
                    .ooc_store
                    .write()
                    .await
                    .drop_chat(&meta.cha_id, drop_chat_id);
            }
        }
        "select_target" => {
            if let Some(p) = payload.as_object() {
                if let Some(c_idx) = json_val_to_i64(p.get("charIndex")).filter(|&n| n >= 0) {
                    let ch_idx = json_val_to_i64(p.get("chatIndex"))
                        .map(|n| n.max(0))
                        .unwrap_or(0);
                    let (pc_conn, pc_seen, prev_ver) = {
                        let mut rt = state.runtime.write().await;
                        rt.command_queue
                            .retain(|c| c.cmd_type != "select_target" && c.cmd_type != "sync_all");
                        (rt.pc_connected, rt.pc_last_seen, rt.snapshot_version)
                    };
                    if state.rpc.is_connected(pc_conn, pc_seen)
                        && state
                            .rpc
                            .invoke(
                                pc_conn,
                                pc_seen,
                                "bridge.selectTarget",
                                vec![json!(c_idx), json!(ch_idx)],
                                Duration::from_secs(2),
                            )
                            .await
                            .is_ok()
                    {
                        let deadline = tokio::time::Instant::now() + Duration::from_millis(1200);
                        loop {
                            let matched = {
                                let rt = state.runtime.read().await;
                                json_val_to_i64(rt.snapshot.get("charIndex")) == Some(c_idx)
                                    && json_val_to_i64(rt.snapshot.get("chatIndex")) == Some(ch_idx)
                            };
                            if matched {
                                break;
                            }
                            let now = tokio::time::Instant::now();
                            if now >= deadline {
                                break;
                            }
                            let cur_ver = state.runtime.read().await.snapshot_version;
                            let step = (deadline - now).min(Duration::from_millis(400));
                            if !wait_for_snapshot_bump(&state, prev_ver.max(cur_ver), step).await {
                                break;
                            }
                        }
                        let rt = state.runtime.read().await;
                        let matched = json_val_to_i64(rt.snapshot.get("charIndex")) == Some(c_idx)
                            && json_val_to_i64(rt.snapshot.get("chatIndex")) == Some(ch_idx);
                        if matched {
                            return json_response(
                                StatusCode::OK,
                                json!({
                                    "ok": true,
                                    "fastSwitch": true,
                                    "snapshot": to_light_client_snapshot(&rt.snapshot),
                                    "snapshotVersion": rt.snapshot_version,
                                }),
                                &headers,
                            );
                        }
                        return json_response(
                            StatusCode::OK,
                            json!({ "ok": true, "fastSwitch": true }),
                            &headers,
                        );
                    }
                    let mut rt = state.runtime.write().await;
                    rt.queue_command(
                        "select_target",
                        json!({ "charIndex": c_idx, "chatIndex": ch_idx }),
                        true,
                    );
                    return json_response(StatusCode::OK, json!({ "ok": true }), &headers);
                }
            }
        }
        _ => {}
    }

    let mut rt = state.runtime.write().await;
    rt.queue_command(&cmd_type, payload, false);
    json_response(StatusCode::OK, json!({ "ok": true }), &headers)
}

async fn read_pc_image_cached(state: &AppState, asset_path: &str) -> Option<CachedAsset> {
    let key = asset_path.trim();
    if key.is_empty() {
        return None;
    }
    if let Some(hit) = state.assets.read().await.thumb_cache.get(key).cloned() {
        return Some(hit);
    }
    let (pc_conn, pc_seen) = {
        let rt = state.runtime.read().await;
        (rt.pc_connected, rt.pc_last_seen)
    };
    if !state.rpc.is_connected(pc_conn, pc_seen) {
        return None;
    }
    let res = state
        .rpc
        .invoke(
            pc_conn,
            pc_seen,
            "asset.readImage",
            vec![json!(key)],
            Duration::from_secs(10),
        )
        .await
        .ok()?;
    let b64 = res.get("__b64").and_then(|v| v.as_str())?;
    let mime = res
        .get("mime")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if !mime.starts_with("image/") {
        return None;
    }
    let buf = base64::engine::general_purpose::STANDARD.decode(b64).ok()?;
    if buf.is_empty() {
        return None;
    }
    let entry = CachedAsset {
        buf: buf.clone(),
        mime: mime.clone(),
    };
    state.assets.write().await.put_thumb(key, buf, mime);
    Some(entry)
}

fn binary_image_response(buf: Vec<u8>, mime: &str, cache_control: &str) -> Response {
    let mut out = HeaderMap::new();
    if let Ok(hv) = HeaderValue::from_str(mime) {
        out.insert(header::CONTENT_TYPE, hv);
    }
    if let Ok(hv) = HeaderValue::from_str(&buf.len().to_string()) {
        out.insert(header::CONTENT_LENGTH, hv);
    }
    if let Ok(hv) = HeaderValue::from_str(cache_control) {
        out.insert(header::CACHE_CONTROL, hv);
    }
    out.insert(
        HeaderName::from_static("x-content-type-options"),
        HeaderValue::from_static("nosniff"),
    );
    out.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static("default-src 'none'; style-src 'unsafe-inline'; sandbox"),
    );
    (StatusCode::OK, out, Body::from(buf)).into_response()
}

fn is_valid_custom_thumb_file(file: &str) -> bool {
    let Some((stem, ext)) = file.split_once('.') else {
        return false;
    };
    stem.len() == 24
        && stem.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
        && matches!(ext, "png" | "jpg" | "webp" | "gif")
}

async fn get_bot_thumb(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    AxumPath(cha_id): AxumPath<String>,
) -> Response {
    if let Err(resp) = require_asset_auth(&state, &headers) {
        return resp;
    }
    if cha_id.is_empty() || cha_id.len() > 200 {
        return json_response(
            StatusCode::NOT_FOUND,
            json!({ "error": "Thumbnail not found" }),
            &headers,
        );
    }

    let override_val = {
        let cfg = state.config.read().await;
        cfg.bot_thumbs.get(&cha_id).cloned()
    };

    let img = if let Some(ov) = override_val.as_ref().and_then(|v| v.as_object()) {
        let source = ov.get("source").and_then(|v| v.as_str()).unwrap_or("");
        if source == "custom" {
            let file = ov.get("file").and_then(|v| v.as_str()).unwrap_or("");
            if is_valid_custom_thumb_file(file) {
                if state.persist_disabled {
                    state
                        .assets
                        .read()
                        .await
                        .custom_thumb_mem
                        .get(file)
                        .cloned()
                } else {
                    fs::read(state.thumbs_dir.join(file))
                        .ok()
                        .filter(|b| !b.is_empty())
                        .map(|buf| {
                            let ext = file.rsplit('.').next().unwrap_or("png");
                            let mime = if ext == "jpg" {
                                "image/jpeg".to_string()
                            } else {
                                format!("image/{ext}")
                            };
                            CachedAsset { buf, mime }
                        })
                }
            } else {
                None
            }
        } else if source == "asset" {
            if let Some(p) = ov.get("path").and_then(|v| v.as_str()) {
                read_pc_image_cached(&state, p).await
            } else {
                None
            }
        } else {
            None
        }
    } else {
        let img_path = {
            let rt = state.runtime.read().await;
            rt.catalog
                .get("characters")
                .and_then(|v| v.as_array())
                .and_then(|chars| {
                    chars.iter().find(|c| {
                        c.get("chaId")
                            .and_then(|v| v.as_str())
                            .map(|s| s == cha_id)
                            .unwrap_or(false)
                    })
                })
                .and_then(|c| c.get("image").and_then(|v| v.as_str()))
                .unwrap_or("")
                .to_string()
        };
        if !img_path.is_empty() {
            read_pc_image_cached(&state, &img_path).await
        } else {
            None
        }
    };

    match img {
        Some(asset) if !asset.buf.is_empty() => {
            binary_image_response(asset.buf, &asset.mime, "private, max-age=604800")
        }
        _ => json_response(
            StatusCode::NOT_FOUND,
            json!({ "error": "Thumbnail not found" }),
            &headers,
        ),
    }
}

async fn get_char_asset(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    AxumPath((c_idx, a_idx)): AxumPath<(usize, usize)>,
) -> Response {
    if let Err(resp) = require_asset_auth(&state, &headers) {
        return resp;
    }
    let item_path = {
        let assets = state.assets.read().await;
        let Some(cached) = assets.char_asset_list_cache.get(&c_idx) else {
            return json_response(
                StatusCode::NOT_FOUND,
                json!({ "error": "Asset list expired or not loaded" }),
                &headers,
            );
        };
        if now_ms().saturating_sub(cached.at_ms) > 10 * 60 * 1000 {
            return json_response(
                StatusCode::NOT_FOUND,
                json!({ "error": "Asset list expired or not loaded" }),
                &headers,
            );
        }
        cached
            .list
            .get(a_idx)
            .map(|x| x.path.clone())
            .filter(|p| !p.is_empty())
    };

    let Some(path) = item_path else {
        return json_response(
            StatusCode::NOT_FOUND,
            json!({ "error": "Asset not found" }),
            &headers,
        );
    };
    let Some(img) = read_pc_image_cached(&state, &path).await else {
        return json_response(
            StatusCode::NOT_FOUND,
            json!({ "error": "Asset read failed" }),
            &headers,
        );
    };
    binary_image_response(img.buf, &img.mime, "private, max-age=3600")
}

async fn get_cached_asset(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    AxumPath(asset_id): AxumPath<String>,
) -> Response {
    if asset_id.len() != 32
        || !asset_id
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    {
        return json_response(
            StatusCode::NOT_FOUND,
            json!({ "error": "Not found" }),
            &headers,
        );
    }
    if let Err(resp) = require_asset_auth(&state, &headers) {
        return resp;
    }

    if let Some(entry) = state
        .assets
        .read()
        .await
        .asset_store
        .get(&asset_id)
        .cloned()
    {
        return binary_image_response(entry.buf, &entry.mime, "private, max-age=86400, immutable");
    }

    let pc_ref = state.assets.read().await.pc_ref_map.get(&asset_id).cloned();
    let Some(pc_ref) = pc_ref else {
        return json_response_with_headers(
            StatusCode::NOT_FOUND,
            json!({ "error": "Asset not found" }),
            &headers,
            &[("Cache-Control", "no-store")],
        );
    };

    let (pc_conn, pc_seen) = {
        let rt = state.runtime.read().await;
        (rt.pc_connected, rt.pc_last_seen)
    };
    if !state.rpc.is_connected(pc_conn, pc_seen) {
        return json_response_with_headers(
            StatusCode::SERVICE_UNAVAILABLE,
            json!({ "error": "PC RisuAI bridge disconnected" }),
            &headers,
            &[("Cache-Control", "no-store")],
        );
    }

    let fetched = match pc_ref {
        crate::state::PcAssetRef::PcPath(p) => {
            let r = state
                .rpc
                .invoke(
                    pc_conn,
                    pc_seen,
                    "asset.readImage",
                    vec![json!(p)],
                    Duration::from_secs(15),
                )
                .await;
            match r {
                Ok(v) => {
                    let mime = v
                        .get("mime")
                        .and_then(|x| x.as_str())
                        .unwrap_or("")
                        .to_ascii_lowercase();
                    let b64 = v.get("__b64").and_then(|x| x.as_str()).unwrap_or("");
                    if mime.starts_with("image/") {
                        base64::engine::general_purpose::STANDARD
                            .decode(b64)
                            .ok()
                            .map(|buf| (mime, buf))
                    } else {
                        None
                    }
                }
                Err(msg) if msg.contains("연결되어 있지 않습니다") || msg.contains("timeout") =>
                {
                    return json_response_with_headers(
                        StatusCode::SERVICE_UNAVAILABLE,
                        json!({ "error": "PC RisuAI bridge disconnected" }),
                        &headers,
                        &[("Cache-Control", "no-store")],
                    );
                }
                Err(_) => None,
            }
        }
        crate::state::PcAssetRef::PcInlay(inlay_id) => {
            let r = state
                .rpc
                .invoke(
                    pc_conn,
                    pc_seen,
                    "asset.readInlay",
                    vec![json!(inlay_id)],
                    Duration::from_secs(15),
                )
                .await;
            match r {
                Ok(v) => v
                    .get("data")
                    .and_then(|x| x.as_str())
                    .and_then(parse_data_image_uri),
                Err(msg) if msg.contains("연결되어 있지 않습니다") || msg.contains("timeout") =>
                {
                    return json_response_with_headers(
                        StatusCode::SERVICE_UNAVAILABLE,
                        json!({ "error": "PC RisuAI bridge disconnected" }),
                        &headers,
                        &[("Cache-Control", "no-store")],
                    );
                }
                Err(_) => None,
            }
        }
    };

    let Some((mime, buf)) =
        fetched.filter(|(_, b)| !b.is_empty() && b.len() <= PC_ASSET_MAX_SINGLE_BYTES)
    else {
        return json_response_with_headers(
            StatusCode::NOT_FOUND,
            json!({ "error": "Asset not found" }),
            &headers,
            &[("Cache-Control", "no-store")],
        );
    };

    state
        .assets
        .write()
        .await
        .put_asset(&asset_id, buf.clone(), mime.clone());
    binary_image_response(buf, &mime, "private, max-age=86400, immutable")
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct BotThumbAssetsQuery {
    char_index: Option<i64>,
}

async fn get_bot_thumb_assets(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    peer: PeerIp,
    Query(q): Query<BotThumbAssetsQuery>,
) -> Response {
    if let Err(resp) = require_auth(&state, &headers, peer) {
        return resp;
    }
    let Some(char_index) = q.char_index.filter(|&n| n >= 0) else {
        return json_response(
            StatusCode::BAD_REQUEST,
            json!({ "error": "Invalid charIndex" }),
            &headers,
        );
    };
    let (pc_conn, pc_seen) = {
        let rt = state.runtime.read().await;
        (rt.pc_connected, rt.pc_last_seen)
    };
    if !state.rpc.is_connected(pc_conn, pc_seen) {
        return json_response(
            StatusCode::SERVICE_UNAVAILABLE,
            json!({ "error": "PC RisuAI 브릿지가 연결되어 있지 않습니다." }),
            &headers,
        );
    }
    let res = match state
        .rpc
        .invoke(
            pc_conn,
            pc_seen,
            "db.getCharacterImageAssets",
            vec![json!(char_index)],
            Duration::from_secs(15),
        )
        .await
    {
        Ok(v) => v,
        Err(e) => {
            return json_response(StatusCode::BAD_GATEWAY, json!({ "error": e }), &headers);
        }
    };
    let Some(raw_assets) = res.get("assets").and_then(|v| v.as_array()) else {
        return json_response(
            StatusCode::NOT_FOUND,
            json!({ "error": "캐릭터 정보를 찾을 수 없습니다." }),
            &headers,
        );
    };
    let cha_id = res
        .get("chaId")
        .and_then(|v| v.as_str())
        .map(str::to_string)
        .unwrap_or_else(|| char_index.to_string());
    let list: Vec<CharAssetItem> = raw_assets
        .iter()
        .filter_map(|a| {
            let name = a.get("name").and_then(|v| v.as_str())?.to_string();
            let path = a.get("path").and_then(|v| v.as_str())?.to_string();
            let kind = a
                .get("kind")
                .and_then(|v| v.as_str())
                .unwrap_or("additional")
                .to_string();
            Some(CharAssetItem { name, path, kind })
        })
        .collect();
    let api_assets: Vec<Value> = list
        .iter()
        .enumerate()
        .map(|(i, a)| {
            json!({
                "name": a.name,
                "kind": a.kind,
                "url": format!("/api/asset/char-asset/{char_index}/{i}"),
            })
        })
        .collect();
    state.assets.write().await.char_asset_list_cache.insert(
        char_index as usize,
        CachedCharAssetList {
            at_ms: now_ms(),
            cha_id: cha_id.clone(),
            list,
        },
    );
    json_response(
        StatusCode::OK,
        json!({ "chaId": cha_id, "assets": api_assets }),
        &headers,
    )
}

async fn delete_custom_thumb(state: &AppState, file: &str) {
    if !is_valid_custom_thumb_file(file) {
        return;
    }
    if state.persist_disabled {
        state.assets.write().await.custom_thumb_mem.remove(file);
    } else {
        let _ = fs::remove_file(Path::new(&state.thumbs_dir).join(file));
    }
}

async fn post_bot_thumb(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    peer: PeerIp,
    body_bytes: bytes::Bytes,
) -> Response {
    if let Err(resp) = require_auth(&state, &headers, peer) {
        return resp;
    }
    let body: Value = match serde_json::from_slice(&body_bytes) {
        Ok(v) => v,
        Err(e) => {
            return json_response(
                StatusCode::BAD_REQUEST,
                json!({ "error": e.to_string() }),
                &headers,
            );
        }
    };
    let cha_id = body
        .get("chaId")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    if cha_id.is_empty() || cha_id.len() > 200 {
        return json_response(
            StatusCode::BAD_REQUEST,
            json!({ "error": "유효한 캐릭터 ID(chaId)가 필요합니다." }),
            &headers,
        );
    }
    let source = body.get("source").and_then(|v| v.as_str()).unwrap_or("");
    let prev_file = {
        let cfg = state.config.read().await;
        cfg.bot_thumbs
            .get(&cha_id)
            .and_then(|v| v.as_object())
            .filter(|o| o.get("source").and_then(|s| s.as_str()) == Some("custom"))
            .and_then(|o| o.get("file").and_then(|f| f.as_str()))
            .map(str::to_string)
    };

    match source {
        "asset" => {
            let c_idx = json_val_to_i64(body.get("charIndex")).filter(|&n| n >= 0);
            let a_idx = json_val_to_i64(body.get("assetIndex")).filter(|&n| n >= 0);
            let chosen_path = {
                let assets = state.assets.read().await;
                let cached = c_idx.and_then(|ci| assets.char_asset_list_cache.get(&(ci as usize)));
                let valid = cached.filter(|c| {
                    now_ms().saturating_sub(c.at_ms) <= 10 * 60 * 1000 && c.cha_id == cha_id
                });
                valid.and_then(|c| {
                    a_idx.and_then(|ai| c.list.get(ai as usize).map(|x| x.path.clone()))
                })
            };
            let Some(chosen_path) = chosen_path else {
                return json_response(
                    StatusCode::BAD_REQUEST,
                    json!({ "error": "에셋 목록이 만료되었거나 올바르지 않습니다. 다시 열어 주세요." }),
                    &headers,
                );
            };
            if let Some(pf) = prev_file {
                delete_custom_thumb(&state, &pf).await;
            }
            let truncated: String = chosen_path.chars().take(500).collect();
            state.config.write().await.bot_thumbs.insert(
                cha_id,
                json!({ "source": "asset", "path": truncated, "updatedAt": now_ms() }),
            );
        }
        "custom" => {
            let data_uri = body.get("dataUri").and_then(|v| v.as_str()).unwrap_or("");
            let Some((mime, buf)) = parse_data_image_uri(data_uri) else {
                return json_response(
                    StatusCode::BAD_REQUEST,
                    json!({ "error": "지원하지 않는 이미지 형식입니다. (PNG/JPEG/WebP/GIF)" }),
                    &headers,
                );
            };
            let ext = match mime.as_str() {
                "image/png" => "png",
                "image/jpeg" => "jpg",
                "image/webp" => "webp",
                "image/gif" => "gif",
                _ => {
                    return json_response(
                        StatusCode::BAD_REQUEST,
                        json!({ "error": "지원하지 않는 이미지 형식입니다. (PNG/JPEG/WebP/GIF)" }),
                        &headers,
                    );
                }
            };
            if buf.len() > 6 * 1024 * 1024 {
                return json_response(
                    StatusCode::BAD_REQUEST,
                    json!({ "error": "이미지 크기는 6MB 이하여야 합니다." }),
                    &headers,
                );
            }
            let hash = hex::encode(Sha256::digest(cha_id.as_bytes()));
            let file = format!("{}.{ext}", &hash[..24]);
            if let Some(pf) = prev_file {
                if pf != file {
                    delete_custom_thumb(&state, &pf).await;
                }
            }
            if state.persist_disabled {
                state
                    .assets
                    .write()
                    .await
                    .custom_thumb_mem
                    .insert(file.clone(), CachedAsset { buf, mime });
            } else {
                if let Err(e) = fs::create_dir_all(&state.thumbs_dir) {
                    return json_response(
                        StatusCode::INTERNAL_SERVER_ERROR,
                        json!({ "error": e.to_string() }),
                        &headers,
                    );
                }
                if let Err(e) = fs::write(state.thumbs_dir.join(&file), &buf) {
                    return json_response(
                        StatusCode::INTERNAL_SERVER_ERROR,
                        json!({ "error": e.to_string() }),
                        &headers,
                    );
                }
            }
            state.config.write().await.bot_thumbs.insert(
                cha_id,
                json!({ "source": "custom", "file": file, "updatedAt": now_ms() }),
            );
        }
        "default" => {
            if let Some(pf) = prev_file {
                delete_custom_thumb(&state, &pf).await;
            }
            state.config.write().await.bot_thumbs.remove(&cha_id);
        }
        _ => {
            return json_response(
                StatusCode::BAD_REQUEST,
                json!({ "error": "Invalid source" }),
                &headers,
            );
        }
    }

    state.persist_config().await;
    let bot_thumbs = state.public_bot_thumbs().await;
    json_response(
        StatusCode::OK,
        json!({ "ok": true, "botThumbs": Value::Object(bot_thumbs) }),
        &headers,
    )
}
