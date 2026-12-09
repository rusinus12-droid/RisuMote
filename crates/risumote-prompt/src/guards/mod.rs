// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! History selection/normalization, post-chat hoisting, Araya/Hayaku contracts,
//! sliding tag restoration, two-pass draft/polish prompts, and deterministic guards.

use std::collections::{BTreeMap, BTreeSet};

use regress::Regex;
use risumote_core::config::normalize_direct_history_mode;
use serde_json::Value;

use crate::cbs::{tail_chars, truncate_chars};
use crate::lorebook::{escape_regexp_str, regex_replace_all};
use crate::ooc::{
    filter_ooc_turns_from_history, is_emoji_status_bracket_line, is_ooc_assistant_message,
    strip_aux_blocks_from_prose, strip_thoughts_and_reasoning_blocks, ChatHistoryMessage,
};
use crate::types::{
    DraftAuditIssue, DraftAuditResult, ForeignLanguageLeaks, PatternGuardResult, PresetData,
    PromptMessage, ShadowSanitizeResult, TwoPassDraftInput,
};

mod constants;
pub use constants::*;
mod history;
pub use history::*;
mod preset_compat;
pub use preset_compat::*;
mod sliding_tags;
pub use sliding_tags::*;
mod post_chat_hoist;
pub use post_chat_hoist::*;
mod araya;
pub use araya::*;
mod language_purity;
pub use language_purity::*;
mod novel_agency;
pub use novel_agency::*;
mod draft_audit;
pub use draft_audit::*;
mod output_sanitize;
pub use output_sanitize::*;
mod pattern_guard;
pub use pattern_guard::*;
mod two_pass;
pub use two_pass::*;

#[cfg(test)]
mod tests;
