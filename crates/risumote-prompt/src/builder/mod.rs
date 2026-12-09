// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! RisuAI Direct Chat prompt builder, Standalone OOC prompt builder, and toggle helpers.

use std::collections::{BTreeMap, BTreeSet};

use regress::Regex;
use serde_json::Value;

use crate::cbs::{
    clean_preset_prompt_text, eval_preset_cbs, normalize_toggle_json_into,
    normalize_toggle_map_into, parse_preset_default_toggles, slice_chat_range, CbsChatItem,
    CbsContext,
};
use crate::guards::build_pattern_guard_from_history;
use crate::guards::{
    detect_leave_model_adapter_code, neutralize_rp_agency_clauses_for_novel_mode,
    normalize_chat_obj_messages_for_history, preset_defines_toggle,
};
use crate::lorebook::{
    evaluate_lorebook_entries, expand_identity_cbs, parse_lore_decorators, regex_replace_all,
    EvaluateLorebookParams, EvaluatedLoreItem, LoreBuckets,
};
use crate::ooc::{
    filter_ooc_turns_from_history, format_recent_ooc_thread_block,
    format_selected_ooc_context_block, is_ooc_mode_active_from_vars,
    strip_reasoning_tags_from_history, ChatHistoryMessage,
};
use crate::types::{
    CharContext, DirectPromptInput, PresetData, PresetTemplateItem, PromptMessage, PromptSnapshot,
    StandaloneOocInput,
};

mod toggles;
pub use toggles::*;
mod direct;
pub use direct::*;
mod standalone_ooc;
pub use standalone_ooc::*;

pub const LEAVE_PRESET_ID: &str = "preset-leave-r2";
pub const LEGACY_LEAVE_PRESET_IDS: &[&str] = &["preset-leave-r1.2", "preset-leave-r1.1"];

pub fn is_leave_preset_id(id: &str) -> bool {
    id == LEAVE_PRESET_ID || LEGACY_LEAVE_PRESET_IDS.contains(&id)
}

#[cfg(test)]
mod tests;
