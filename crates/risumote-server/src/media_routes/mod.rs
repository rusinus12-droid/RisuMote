// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! Axum HTTP handlers for Phase 5: Multi-Speaker TTS Analysis, Script Store,
//! Audio Synthesis, Voice Profiles, and Model/Server Discovery.

use std::sync::Arc;
use std::time::Instant;

use axum::body::Body;
use axum::extract::{Query, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use risumote_core::config::{ModelProfile, RelayConfig, TtsConfig};
use risumote_media::{
    analyze_tts_segments, build_bot_cast_analysis_messages, build_tts_bot_key,
    build_tts_bot_key_str, build_tts_chat_key, build_tts_script_key, builtin_voices_for_group,
    clean_text_for_tts, hydrate_saved_script_segments, list_tts_models,
    merge_character_speech_profiles, normalize_saved_tts_script_record, normalize_tts_config,
    normalize_tts_script_segment, normalize_voice_group, normalize_voice_profiles,
    parse_bot_cast_analysis_response, resolve_tts_speech_model_spec, scan_local_tts_servers,
    tts_endpoint_presets, tts_provider_meta, AnalyzeSegmentsInput, SynthesizeOptions,
    TestTtsOptions,
};
use risumote_prompt::{is_module_lore_entry, parse_lore_decorators, LoreEntry};
use risumote_router::llm::{call_llm_non_stream, LlmCallOptions};
use risumote_router::translator::resolve_translator_profile;
use serde::Deserialize;
use serde_json::{json, Map, Value};

use crate::http_util::parse_json_body;
use crate::routes::{apply_cors, json_response, require_auth, PeerIp};
use crate::state::{now_ms, AppState};

mod helpers;
pub(crate) use helpers::*;
mod scripts;
pub(crate) use scripts::*;
mod synthesis_cast;
pub(crate) use synthesis_cast::*;
