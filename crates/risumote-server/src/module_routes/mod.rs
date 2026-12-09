// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! Axum HTTP handlers & host bridge for Phase 4 (`risumote-modules`).

use std::collections::HashMap;
use std::sync::{Arc, Weak};
use std::time::Duration;

use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::response::Response;
use risumote_media::{
    build_fallback_inlay_entry, generate_image_bytes, map_pc_db_config_to_image_gen,
    normalize_image_gen_config,
};
use risumote_modules::{
    apply_leave_preset_display_compat, assign_both_toggle_keys, BoxFuture, InteractionOptions,
    ManualTriggerOptions, ModuleHost, ModuleImageRequest, ModuleLlmRequest, ModuleLlmResponse,
    ToggleContext, TriggerNotice,
};
use serde_json::{json, Map, Value};

use crate::routes::{json_response, require_auth, to_light_client_snapshot, PeerIp};
use crate::state::{now_ms, AppState};
use crate::stores::new_uuid_v4;

mod host;
pub use host::*;
mod display_rebuild;
pub use display_rebuild::*;
mod endpoints;
pub use endpoints::*;
