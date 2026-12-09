// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! Backend plugin host bridge, unified LLM runner, HTML asset resolver, and `/api/plugins/*` routes.

use std::collections::{BTreeMap, HashMap};
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Weak};
use std::time::Duration;

use axum::body::Body;
use axum::extract::{Path, Query, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use base64::Engine;
use percent_encoding::{percent_decode_str, utf8_percent_encode, NON_ALPHANUMERIC};
use risumote_plugins::{
    BoxFuture, LiveGuiClientView, LiveGuiEventOptions, LiveGuiFileInput, PluginHost,
    RootWidgetClickOptions, RootWidgetDragOptions, SurfaceActionOptions,
};
use risumote_prompt::cbs::{eval_preset_cbs, CbsChatItem, CbsContext};
use risumote_prompt::guards::lookup_asset_token_with_fallback;
use risumote_router::llm::{call_llm_non_stream, BodyIntercepterFn, LlmCallOptions};
use risumote_router::messages::apply_prompt_override;
use serde::Deserialize;
use serde_json::{json, Map, Value};

use crate::module_routes::{
    refresh_display_snapshot, resolve_active_persona_name, schedule_surface_refresh,
};
use crate::routes::{
    apply_cors, json_response, require_asset_auth, require_auth, to_light_client_snapshot, PeerIp,
};
use crate::state::{now_ms, AppState};

mod cbs_bridge;
pub(crate) use cbs_bridge::*;
mod host;
pub(crate) use host::*;
mod llm_runner;
pub(crate) use llm_runner::*;
mod html_assets;
pub(crate) use html_assets::*;
mod routes_mgmt;
pub use routes_mgmt::*;
mod routes_gui;
pub use routes_gui::*;
mod routes_surface;
pub use routes_surface::*;

pub(crate) struct HookDepthGuard<'a>(&'a AtomicUsize);

impl<'a> HookDepthGuard<'a> {
    fn acquire(counter: &'a AtomicUsize) -> (Self, usize) {
        let prev = counter.fetch_add(1, Ordering::SeqCst);
        (Self(counter), prev)
    }
}

impl Drop for HookDepthGuard<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

fn parse_json_body(headers: &HeaderMap, body_bytes: &[u8]) -> Result<Value, Response> {
    crate::http_util::parse_json_body_with_message(headers, body_bytes, "Invalid JSON body")
}

use crate::http_util::parse_optional_isize;

fn value_as_string(v: Option<&Value>) -> String {
    match v {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(n)) => n.to_string(),
        Some(Value::Bool(b)) => b.to_string(),
        _ => String::new(),
    }
}

fn json_map_to_string_map(v: Option<&Value>) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    if let Some(obj) = v.and_then(Value::as_object) {
        for (k, val) in obj {
            let s = match val {
                Value::String(s) => s.clone(),
                Value::Bool(b) => {
                    if *b {
                        "1".to_string()
                    } else {
                        "0".to_string()
                    }
                }
                Value::Number(n) => n.to_string(),
                _ => String::new(),
            };
            out.insert(k.clone(), s);
        }
    }
    out
}
