// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! Axum HTTP handlers for Phase 3B: Direct Chat, Reroll, Cancel, Presets, Lorebook, OOC Store, and Chat Journal.

use std::collections::BTreeSet;
use std::fs;
use std::sync::Arc;
use std::time::Duration;

use axum::extract::{Path as AxumPath, Query, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use risumote_core::config::{
    normalize_direct_history_mode, normalize_direct_pipeline_mode, ModelProfile,
};
use risumote_core::journal::hash_chat_msg_digest;
use risumote_modules::TurnPrepOptions;
use risumote_prompt::{
    append_two_pass_polish_directive, audit_draft_secret_knowledge_leaks,
    audit_draft_with_deterministic_guards, build_direct_prompt_messages, build_ooc_auto_title,
    build_standalone_ooc_prompt_messages, build_two_pass_draft_messages,
    build_two_pass_foreign_leak_repair_messages, dedupe_trailing_status_lines_with_inline_tags,
    detect_foreign_language_leaks_in_korean_prose, extract_legacy_ooc_turns,
    extract_ooc_inner_text, extract_terminal_scene_tail, filter_ooc_turns_from_history,
    get_lore_char_key_from_snap, has_active_status_data_contract,
    infer_inline_story_tag_names_from_prompt, is_leave_prose_polish_disabled, is_module_lore_entry,
    is_ooc_mode_active_from_vars, isolate_araya_scene_entities, normalize_post_chat_bot_injections,
    parse_lore_decorators, preset_supports_native_ooc_toggle, prune_stale_araya_pending_hooks,
    reconcile_leave_hayaku_footer_contract, resolve_effective_intimate_asset_mode,
    resolve_effective_toggle_vars, resolve_effective_writing_rp_mode,
    restore_sliding_stripped_assistant_tags, sanitize_assistant_output_with_entities,
    select_cache_friendly_history, select_source_history_for_turn, strip_aux_blocks_from_prose,
    ChatHistoryMessage, DeterministicAuditOptions, DirectPromptInput, LoreDecorators, LoreEntry,
    ManualPresetToggle, OocThreadEntry, PresetData, PromptMessage, PromptSnapshot,
    StandaloneOocInput, TwoPassDraftInput,
};
use risumote_router::llm::{call_llm_non_stream, LlmCallOptions, LlmCallResult};
use risumote_router::messages::{apply_prompt_override, compute_ua_turn_stats};
use serde::Deserialize;
use serde_json::{json, Value};
use tokio::sync::watch;

use crate::http_util::{parse_json_body, parse_optional_isize};
use crate::module_routes::{module_persona_from_snap, sync_snap_vars_from_chat_obj};
use crate::routes::{apply_cors, json_response, require_auth, PeerIp};
use crate::state::{now_ms, AppState, DirectRunHandle};
use crate::stores::{new_uuid_v4, ChatJournalStore, NewOocEntry};

mod helpers;
pub(crate) use helpers::*;
mod engine;
pub(crate) use engine::*;
mod prompt_pipeline;
pub(crate) use prompt_pipeline::*;
mod turns;
pub(crate) use turns::*;
mod presets;
pub use presets::*;
mod lorebook;
pub use lorebook::*;
mod ooc_routes;
pub use ooc_routes::*;
mod chat_routes;
pub use chat_routes::*;
mod journal_routes;
pub use journal_routes::*;

const DIRECT_CANCEL_MESSAGE: &str = "사용자가 응답 요청을 취소했습니다.";

#[derive(Debug)]
pub(crate) enum DirectTurnError {
    Cancelled,
    Msg(String),
}
