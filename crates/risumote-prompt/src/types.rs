// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! Shared types for prompt messages, character snapshots, and RisuAI presets.

use std::collections::BTreeMap;

use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value};

use crate::lorebook::LoreEntry;
use crate::ooc::{ChatHistoryMessage, OocThreadEntry};

pub(crate) mod lenient_serde {
    use super::*;
    pub use risumote_core::lenient_serde::{
        bool_or_default as bool_default_false, btree_map_value_or_default,
        btree_map_vec_string_or_default, isize_or_default as isize_default, opt_f64, opt_isize,
        opt_string, opt_u64, opt_usize, string_or_default, usize_or_default as usize_default,
        vec_skip_invalid, vec_string_or_default,
    };

    pub fn opt_i64<'de, D>(de: D) -> Result<Option<i64>, D::Error>
    where
        D: Deserializer<'de>,
    {
        let Some(v) = Option::<Value>::deserialize(de)? else {
            return Ok(None);
        };
        Ok(risumote_core::lenient_serde::json_to_i64(Some(&v)))
    }

    pub fn i64_default_100<'de, D>(de: D) -> Result<i64, D::Error>
    where
        D: Deserializer<'de>,
    {
        Ok(opt_i64(de)?.unwrap_or(crate::lorebook::DEFAULT_INSERT_ORDER))
    }

    pub fn bool_default_true<'de, D>(de: D) -> Result<bool, D::Error>
    where
        D: Deserializer<'de>,
    {
        let Some(v) = Option::<Value>::deserialize(de)? else {
            return Ok(true);
        };
        Ok(risumote_core::lenient_serde::value_to_lenient_bool(&v).unwrap_or(true))
    }

    pub fn opt_depth_prompt<'de, D>(de: D) -> Result<Option<DepthPrompt>, D::Error>
    where
        D: Deserializer<'de>,
    {
        let Some(v) = Option::<Value>::deserialize(de)? else {
            return Ok(None);
        };
        if !v.is_object() {
            return Ok(None);
        }
        Ok(serde_json::from_value(v).ok())
    }

    pub fn opt_char_context<'de, D>(de: D) -> Result<Option<CharContext>, D::Error>
    where
        D: Deserializer<'de>,
    {
        let Some(v) = Option::<Value>::deserialize(de)? else {
            return Ok(None);
        };
        if !v.is_object() {
            return Ok(None);
        }
        Ok(serde_json::from_value(v).ok())
    }

    pub fn opt_lore_entries<'de, D>(de: D) -> Result<Option<Vec<LoreEntry>>, D::Error>
    where
        D: Deserializer<'de>,
    {
        let Some(v) = Option::<Value>::deserialize(de)? else {
            return Ok(None);
        };
        let Value::Array(arr) = v else {
            return Ok(None);
        };
        Ok(Some(
            arr.into_iter()
                .filter_map(|item| serde_json::from_value::<LoreEntry>(item).ok())
                .collect(),
        ))
    }
}

/// Serialized OpenAI-style message with optional RisuAI metadata fields.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct PromptMessage {
    pub role: String,
    pub content: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub memo: Option<String>,
    #[serde(rename = "_cachePoint", skip_serializing_if = "Option::is_none")]
    pub cache_point: Option<bool>,
}

impl PromptMessage {
    pub fn new(role: impl Into<String>, content: impl Into<String>) -> Self {
        Self {
            role: role.into(),
            content: content.into(),
            memo: None,
            cache_point: None,
        }
    }

    pub fn with_memo(mut self, memo: Option<String>) -> Self {
        self.memo = memo.filter(|m| !m.is_empty());
        self
    }

    pub fn to_json(&self) -> Value {
        serde_json::to_value(self).unwrap_or_else(|_| {
            serde_json::json!({
                "role": self.role,
                "content": self.content,
            })
        })
    }
}

/// One entry in a RisuAI preset `promptTemplate`.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct PresetTemplateItem {
    #[serde(rename = "type", deserialize_with = "lenient_serde::string_or_default")]
    pub kind: String,
    #[serde(
        skip_serializing_if = "Option::is_none",
        deserialize_with = "lenient_serde::opt_string"
    )]
    pub type2: Option<String>,
    #[serde(
        skip_serializing_if = "Option::is_none",
        deserialize_with = "lenient_serde::opt_string"
    )]
    pub role: Option<String>,
    #[serde(
        skip_serializing_if = "Option::is_none",
        deserialize_with = "lenient_serde::opt_string"
    )]
    pub role2: Option<String>,
    #[serde(
        skip_serializing_if = "Option::is_none",
        deserialize_with = "lenient_serde::opt_string"
    )]
    pub name: Option<String>,
    #[serde(
        skip_serializing_if = "Option::is_none",
        deserialize_with = "lenient_serde::opt_string"
    )]
    pub text: Option<String>,
    #[serde(default)]
    pub range_start: Value,
    #[serde(default)]
    pub range_end: Value,
    #[serde(
        skip_serializing_if = "Option::is_none",
        deserialize_with = "lenient_serde::opt_string"
    )]
    pub inner_format: Option<String>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// RisuAI preset structure consumed by the Direct Prompt Builder.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct PresetData {
    #[serde(deserialize_with = "lenient_serde::string_or_default")]
    pub id: String,
    #[serde(deserialize_with = "lenient_serde::string_or_default")]
    pub name: String,
    #[serde(deserialize_with = "lenient_serde::vec_skip_invalid")]
    pub prompt_template: Vec<PresetTemplateItem>,
    #[serde(deserialize_with = "lenient_serde::string_or_default")]
    pub toggle_syntax: String,
    #[serde(deserialize_with = "lenient_serde::string_or_default")]
    pub custom_prompt_template_toggle: String,
    #[serde(deserialize_with = "lenient_serde::string_or_default")]
    pub default_variables: String,
    #[serde(deserialize_with = "lenient_serde::string_or_default")]
    pub template_default_variables: String,
    #[serde(deserialize_with = "lenient_serde::string_or_default")]
    pub global_note: String,
    #[serde(deserialize_with = "lenient_serde::string_or_default")]
    pub main_prompt: String,
    #[serde(deserialize_with = "lenient_serde::string_or_default")]
    pub jailbreak: String,
    #[serde(
        skip_serializing_if = "Option::is_none",
        deserialize_with = "lenient_serde::opt_f64"
    )]
    pub temperature: Option<f64>,
    #[serde(
        skip_serializing_if = "Option::is_none",
        deserialize_with = "lenient_serde::opt_u64"
    )]
    pub max_response: Option<u64>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl PresetData {
    pub fn effective_toggle_syntax(&self) -> &str {
        if !self.toggle_syntax.is_empty() {
            &self.toggle_syntax
        } else {
            &self.custom_prompt_template_toggle
        }
    }

    pub fn effective_default_variables(&self) -> &str {
        if !self.default_variables.is_empty() {
            &self.default_variables
        } else {
            &self.template_default_variables
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct DepthPrompt {
    #[serde(deserialize_with = "lenient_serde::string_or_default")]
    pub prompt: String,
    #[serde(deserialize_with = "lenient_serde::isize_default")]
    pub depth: isize,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct CustomToggleBlock {
    #[serde(deserialize_with = "lenient_serde::string_or_default")]
    pub syntax: String,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// Character/persona metadata inside a PC browser snapshot (`snap.charContext`).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct CharContext {
    #[serde(deserialize_with = "lenient_serde::string_or_default")]
    pub char_id: String,
    #[serde(deserialize_with = "lenient_serde::string_or_default")]
    pub name: String,
    #[serde(deserialize_with = "lenient_serde::string_or_default")]
    pub system_prompt: String,
    #[serde(deserialize_with = "lenient_serde::string_or_default")]
    pub desc: String,
    #[serde(deserialize_with = "lenient_serde::string_or_default")]
    pub personality: String,
    #[serde(deserialize_with = "lenient_serde::string_or_default")]
    pub scenario: String,
    #[serde(deserialize_with = "lenient_serde::string_or_default")]
    pub persona_name: String,
    #[serde(deserialize_with = "lenient_serde::string_or_default")]
    pub persona_prompt: String,
    #[serde(deserialize_with = "lenient_serde::string_or_default")]
    pub note: String,
    #[serde(deserialize_with = "lenient_serde::string_or_default")]
    pub memory: String,
    #[serde(deserialize_with = "lenient_serde::string_or_default")]
    pub replace_global_note: String,
    #[serde(deserialize_with = "lenient_serde::string_or_default")]
    pub module_lore: String,
    #[serde(deserialize_with = "lenient_serde::opt_lore_entries")]
    pub lore_entries: Option<Vec<LoreEntry>>,
    #[serde(deserialize_with = "lenient_serde::usize_default")]
    pub lore_depth: usize,
    #[serde(deserialize_with = "lenient_serde::usize_default")]
    pub lore_token_budget: usize,
    #[serde(deserialize_with = "lenient_serde::bool_default_true")]
    pub lore_recursive: bool,
    #[serde(deserialize_with = "lenient_serde::bool_default_false")]
    pub lore_full_word: bool,
    #[serde(deserialize_with = "lenient_serde::opt_isize")]
    pub fm_index: Option<isize>,
    #[serde(deserialize_with = "lenient_serde::opt_usize")]
    pub total_chat_messages: Option<usize>,
    #[serde(deserialize_with = "lenient_serde::opt_depth_prompt")]
    pub depth_prompt: Option<DepthPrompt>,
    #[serde(deserialize_with = "lenient_serde::vec_string_or_default")]
    pub char_asset_names: Vec<String>,
    #[serde(deserialize_with = "lenient_serde::vec_string_or_default")]
    pub emotion_names: Vec<String>,
    #[serde(deserialize_with = "lenient_serde::btree_map_vec_string_or_default")]
    pub module_asset_map: BTreeMap<String, Vec<String>>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl Default for CharContext {
    fn default() -> Self {
        Self {
            char_id: String::new(),
            name: String::new(),
            system_prompt: String::new(),
            desc: String::new(),
            personality: String::new(),
            scenario: String::new(),
            persona_name: String::new(),
            persona_prompt: String::new(),
            note: String::new(),
            memory: String::new(),
            replace_global_note: String::new(),
            module_lore: String::new(),
            lore_entries: None,
            lore_depth: 0,
            lore_token_budget: 0,
            lore_recursive: true,
            lore_full_word: false,
            fm_index: None,
            total_chat_messages: None,
            depth_prompt: None,
            char_asset_names: Vec::new(),
            emotion_names: Vec::new(),
            module_asset_map: BTreeMap::new(),
            extra: Map::new(),
        }
    }
}

/// Active browser snapshot passed to direct prompt assembly.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct PromptSnapshot {
    #[serde(deserialize_with = "lenient_serde::opt_isize")]
    pub char_index: Option<isize>,
    #[serde(deserialize_with = "lenient_serde::string_or_default")]
    pub char_name: String,
    #[serde(deserialize_with = "lenient_serde::opt_isize")]
    pub fm_index: Option<isize>,
    #[serde(deserialize_with = "lenient_serde::opt_usize")]
    pub total_messages: Option<usize>,
    #[serde(deserialize_with = "lenient_serde::opt_char_context")]
    pub char_context: Option<CharContext>,
    #[serde(deserialize_with = "lenient_serde::vec_skip_invalid")]
    pub messages: Vec<ChatHistoryMessage>,
    #[serde(deserialize_with = "lenient_serde::vec_skip_invalid")]
    pub custom_toggle_blocks: Vec<CustomToggleBlock>,
    #[serde(deserialize_with = "lenient_serde::btree_map_value_or_default")]
    pub global_toggle_values: BTreeMap<String, Value>,
    #[serde(deserialize_with = "lenient_serde::btree_map_value_or_default")]
    pub local_toggle_values: BTreeMap<String, Value>,
    #[serde(deserialize_with = "lenient_serde::bool_default_false")]
    pub use_locally_set_global_variables: bool,
    #[serde(deserialize_with = "lenient_serde::btree_map_value_or_default")]
    pub chat_variables: BTreeMap<String, Value>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// Manual preset toggle block saved in config.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ManualPresetToggle {
    #[serde(deserialize_with = "lenient_serde::string_or_default")]
    pub id: String,
    #[serde(deserialize_with = "lenient_serde::string_or_default")]
    pub parent_preset_id: String,
    #[serde(deserialize_with = "lenient_serde::bool_default_true")]
    pub enabled: bool,
    #[serde(deserialize_with = "lenient_serde::string_or_default")]
    pub syntax: String,
}

impl Default for ManualPresetToggle {
    fn default() -> Self {
        Self {
            id: String::new(),
            parent_preset_id: String::new(),
            enabled: true,
            syntax: String::new(),
        }
    }
}

/// Input parameters for [`crate::builder::build_direct_prompt_messages`].
#[derive(Debug, Clone, Default)]
pub struct DirectPromptInput<'a> {
    pub preset: Option<&'a PresetData>,
    pub snap: Option<&'a PromptSnapshot>,
    pub history_messages: &'a [ChatHistoryMessage],
    pub user_text: &'a str,
    pub staged_user_chat_id: &'a str,
    pub remote_toggle_values: Option<&'a BTreeMap<String, String>>,
    pub config_direct_preset_id: &'a str,
    pub config_preset_toggles: &'a [ManualPresetToggle],
    pub disabled_lore_uids: &'a [String],
    pub enabled_module_lore_uids: &'a [String],
    pub pinned_lore_uids: &'a [String],
    pub model_name: &'a str,
    pub selected_ooc_entries: &'a [OocThreadEntry],
    pub ooc_thread_entries: &'a [OocThreadEntry],
    pub disable_guards: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DraftAuditIssue {
    pub code: String,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct DraftAuditResult {
    pub ok: bool,
    pub issues: Vec<DraftAuditIssue>,
}

#[derive(Debug, Clone, Default)]
pub struct ForeignLanguageLeaks {
    pub cjk_leaks: Vec<String>,
    pub english_leaks: Vec<String>,
    pub all_leaks: Vec<String>,
}

/// Result of stripping a leading user-input shadow echo from an assistant reply.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ShadowSanitizeResult {
    pub text: String,
    pub removed_chars: usize,
    pub removed_lines: usize,
}

/// Result of evaluating recent assistant turns for repetitive openings, sentences, and reaction loops.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PatternGuardResult {
    pub prompt: String,
    pub score: usize,
    pub flagged_cliches: Vec<String>,
    pub banned_phrases: Vec<String>,
    pub variation_hint: String,
}

/// Standalone OOC prompt builder input.
#[derive(Debug, Clone, Default)]
pub struct StandaloneOocInput<'a> {
    pub snap: Option<&'a PromptSnapshot>,
    pub history_messages: &'a [ChatHistoryMessage],
    pub user_text: &'a str,
    pub persona_mode: &'a str,
    pub output_lang: &'a str,
    pub config_direct_preset_id: &'a str,
    pub config_preset_toggles: &'a [ManualPresetToggle],
    pub disabled_lore_uids: &'a [String],
    pub enabled_module_lore_uids: &'a [String],
    pub pinned_lore_uids: &'a [String],
    pub ooc_thread_entries: &'a [OocThreadEntry],
}

/// Pass 1 two-pass draft builder input.
#[derive(Debug, Clone, Default)]
pub struct TwoPassDraftInput<'a> {
    pub built_messages: &'a [PromptMessage],
    pub history_messages: &'a [ChatHistoryMessage],
    pub terminal_tail: &'a str,
    pub user_text: &'a str,
    pub char_name: &'a str,
    pub persona_name: &'a str,
    pub is_rp_mode: Option<bool>,
    pub intimate_asset_mode: bool,
    pub expect_status_data: Option<bool>,
}
