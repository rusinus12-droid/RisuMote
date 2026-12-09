// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! RisuAI Curly-Brace Syntax (`{{...}}`) evaluator, toggle parser, and prompt text utilities.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use chrono::{Datelike, Local, Timelike, Utc};
use rand::Rng;
use regress::Regex;
use serde::{Deserialize, Serialize};
use serde_json::Value;

mod toggles;
pub use toggles::*;
mod parser;
use parser::*;
mod expr;
pub use expr::*;
mod when;
pub use when::*;
mod blocks;
use blocks::*;
mod commands;
pub use commands::*;
mod text;
pub use text::*;

/// Truncate a string to at most `max_chars` Unicode scalar values.
pub fn truncate_chars(s: &str, max_chars: usize) -> &str {
    match s.char_indices().nth(max_chars) {
        Some((idx, _)) => &s[..idx],
        None => s,
    }
}

/// Take at most the trailing `max_chars` Unicode scalar values of `s`.
pub fn tail_chars(s: &str, max_chars: usize) -> &str {
    let total = s.chars().count();
    if total <= max_chars {
        return s;
    }
    let skip = total - max_chars;
    match s.char_indices().nth(skip) {
        Some((idx, _)) => &s[idx..],
        None => s,
    }
}

/// Minimal chat message view exposed to CBS macros (`{{lastmessage}}`, `{{history}}`, etc.).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct CbsChatItem {
    pub role: String,
    pub content: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub memo: Option<String>,
}

/// User-defined `#func` body stored during CBS evaluation.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CbsFunction {
    pub data: String,
    pub params: Vec<String>,
}

/// Mutable evaluation context for [`eval_preset_cbs`].
#[derive(Debug, Clone)]
pub struct CbsContext {
    pub global_vars: BTreeMap<String, String>,
    pub chat_vars: BTreeMap<String, String>,
    pub temp_vars: BTreeMap<String, String>,
    pub slots: BTreeMap<String, String>,
    pub functions: HashMap<String, CbsFunction>,
    pub call_args: Option<Vec<String>>,
    pub call_stack: usize,
    pub chat_list: Vec<CbsChatItem>,
    pub last_message_id: Option<isize>,
    pub chat_index: Option<isize>,
    pub last_user_message_time: Option<i64>,
    pub msg_role: String,
    pub user_icon_url: String,
    pub char_image_url: String,
    pub first_message: String,
    pub char_name: String,
    pub char_asset_names: Vec<String>,
    pub emotion_names: Vec<String>,
    pub module_asset_map: BTreeMap<String, Vec<String>>,
    pub persona_name: String,
    pub persona_prompt: String,
    pub desc: String,
    pub personality: String,
    pub scenario: String,
    pub note: String,
    pub global_note: String,
    pub main_prompt: String,
    pub jailbreak: String,
    pub pt_positions: BTreeMap<String, Vec<String>>,
}

impl Default for CbsContext {
    fn default() -> Self {
        Self {
            global_vars: BTreeMap::new(),
            chat_vars: BTreeMap::new(),
            temp_vars: BTreeMap::new(),
            slots: BTreeMap::new(),
            functions: HashMap::new(),
            call_args: None,
            call_stack: 0,
            chat_list: Vec::new(),
            last_message_id: None,
            chat_index: None,
            last_user_message_time: None,
            msg_role: "char".to_string(),
            user_icon_url: String::new(),
            char_image_url: String::new(),
            first_message: String::new(),
            char_name: "Character".to_string(),
            char_asset_names: Vec::new(),
            emotion_names: Vec::new(),
            module_asset_map: BTreeMap::new(),
            persona_name: "User".to_string(),
            persona_prompt: String::new(),
            desc: String::new(),
            personality: String::new(),
            scenario: String::new(),
            note: String::new(),
            global_note: String::new(),
            main_prompt: String::new(),
            jailbreak: String::new(),
            pt_positions: BTreeMap::new(),
        }
    }
}

impl CbsContext {
    fn set_slot(&mut self, name: &str, val: String) {
        self.slots.insert(name.to_string(), val);
    }

    fn remove_slot(&mut self, name: &str) {
        self.slots.remove(name);
    }

    fn first_slot_value(&self) -> Option<&str> {
        self.slots.values().next().map(String::as_str)
    }
}

#[cfg(test)]
mod tests;
