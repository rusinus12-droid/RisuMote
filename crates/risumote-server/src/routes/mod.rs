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
    delete_logs, get_embedding_status, get_log_detail, get_logs, get_maru_status,
    get_router_providers, get_v1_models, post_embedding_cache_clear, post_embedding_embed,
    post_embedding_test, post_maru_sync, post_router_config, post_router_models, post_translate,
    post_translations_lookup, post_translations_segments, post_v1_chat_completions,
    post_v1_embeddings,
};
use crate::state::{
    now_ms, parse_data_image_uri, AppState, CachedAsset, CachedCharAssetList, CharAssetItem,
    PC_ASSET_MAX_SINGLE_BYTES,
};
use crate::stores::{is_explicit_chat_uuid, ChatJournalStore, JournalEntry};
use crate::web_ui::render_web_app;

mod auth_http;
pub(crate) use auth_http::*;
mod state_api;
pub(crate) use state_api::*;
mod pc_bridge;
pub use pc_bridge::*;
mod activity_sse;
pub(crate) use activity_sse::*;
mod commands;
pub(crate) use commands::*;
mod assets;
pub(crate) use assets::*;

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
        .route("/api/maru/status", get(get_maru_status))
        .route("/api/maru/sync", post(post_maru_sync))
        .route("/api/router/providers", get(get_router_providers))
        .route("/api/router/models", post(post_router_models))
        .route("/api/embedding/status", get(get_embedding_status))
        .route("/api/embedding/test", post(post_embedding_test))
        .route(
            "/api/embedding/embed",
            post(post_embedding_embed).layer(DefaultBodyLimit::max(10 * 1024 * 1024)),
        )
        .route(
            "/api/embedding/cache/clear",
            post(post_embedding_cache_clear),
        )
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
        .route(
            "/v1/embeddings",
            post(post_v1_embeddings).layer(DefaultBodyLimit::max(10 * 1024 * 1024)),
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
