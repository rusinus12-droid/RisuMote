// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! Phase 2 HTTP routes: OpenAI proxy (`/v1/*`), router config/models, logs, and translation.

use std::collections::HashMap;
use std::convert::Infallible;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use axum::body::Body;
use axum::extract::{Path as AxumPath, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use bytes::Bytes;
use futures_util::stream::StreamExt;
use risumote_core::config::{
    canonical_embed_provider, is_embedding_configured, normalize_direct_history_mode,
    normalize_direct_pipeline_mode, normalize_embedding_config, normalize_separate_models,
    EmbeddingConfig, ImageGenConfig, ModelProfile, RelayConfig, SeparateParameterSlot, TtsConfig,
};
use risumote_core::security::{
    extract_request_token, is_loopback_address, is_loopback_host_header, is_trusted_origin,
    safe_token_equal,
};
use risumote_media::{normalize_image_gen_config, normalize_tts_config};
use risumote_prompt::sanitize_araya_openai_messages;
use risumote_router::llm::{call_llm_non_stream, start_openai_passthrough, LlmCallOptions};
use risumote_router::logs::REQUEST_LOG_MAX;
use risumote_router::messages::{
    apply_prompt_override, map_usage_to_openai, parse_optional_number,
};
use risumote_router::providers::{
    detect_provider_preset_id, fetch_embedding_models, fetch_provider_models,
    list_embedding_provider_presets, list_provider_presets,
};
use risumote_router::translator::{
    is_valid_translation_key, translate_segments_with_profile, translate_text_with_profile,
    TRANSLATION_MAX_SEGMENTS, TRANSLATION_MAX_TOTAL_CHARS,
};
use serde_json::{json, Map, Value};

use crate::routes::{
    apply_cors, header_str, json_response, json_response_with_headers, require_auth, PeerIp,
};
use crate::state::{now_ms, random_hex, AppState};

mod proxy;
pub(crate) use proxy::*;
mod config_logs;
pub(crate) use config_logs::*;
mod translate;
pub(crate) use translate::*;
mod embedding;
pub(crate) use embedding::*;
