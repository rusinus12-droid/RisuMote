// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! Role mapping, toggle/mode resolution and history selection helpers.

#[allow(unused_imports)]
use super::*;

/// Same coercion as CBS toggles (arrays/objects serialize to JSON).
pub(crate) fn value_to_string(v: &Value) -> String {
    crate::cbs::json_scalar_to_string(v)
}

pub(crate) fn map_prompt_role(r: Option<&str>, fallback: &str) -> String {
    let v = r.unwrap_or(fallback).trim().to_ascii_lowercase();
    match v.as_str() {
        "user" => "user".to_string(),
        "bot" | "char" | "assistant" | "model" => "assistant".to_string(),
        _ => "system".to_string(),
    }
}

pub(crate) fn resolve_item_role(item: &PresetTemplateItem) -> String {
    let raw = item
        .role
        .as_deref()
        .filter(|s| !s.is_empty())
        .or_else(|| item.role2.as_deref().filter(|s| !s.is_empty()));
    map_prompt_role(raw, "system")
}

/// Resolves effective preset toggle map across defaults, snapshot global/local values, and remote overrides.
pub fn resolve_effective_toggle_vars(
    preset: Option<&PresetData>,
    snap: Option<&PromptSnapshot>,
    remote_toggle_values: Option<&BTreeMap<String, String>>,
) -> BTreeMap<String, String> {
    let mut vars = parse_preset_default_toggles(
        preset
            .map(PresetData::effective_toggle_syntax)
            .unwrap_or(""),
        preset
            .map(PresetData::effective_default_variables)
            .unwrap_or(""),
    );
    if let Some(s) = snap {
        normalize_toggle_map_json_helper(&mut vars, &s.global_toggle_values);
    }
    if let Some(remote) = remote_toggle_values {
        normalize_toggle_map_into(&mut vars, remote);
    }
    if let Some(s) = snap {
        if s.use_locally_set_global_variables {
            normalize_toggle_map_json_helper(&mut vars, &s.local_toggle_values);
        }
    }
    vars
}

pub(crate) fn normalize_toggle_map_json_helper(
    target: &mut BTreeMap<String, String>,
    src: &BTreeMap<String, Value>,
) {
    let mut map = serde_json::Map::new();
    for (k, v) in src {
        map.insert(k.clone(), v.clone());
    }
    normalize_toggle_json_into(target, &map);
}

/// Returns `Some(true)` for RP mode, `Some(false)` for Novel mode, or `None` if preset doesn't define `toggle_writing_mode`.
pub fn resolve_effective_writing_rp_mode(
    preset: Option<&PresetData>,
    snap: Option<&PromptSnapshot>,
    remote_toggle_values: Option<&BTreeMap<String, String>>,
) -> Option<bool> {
    if let Some(p) = preset {
        if !preset_defines_toggle(p, "toggle_writing_mode") {
            return None;
        }
    }
    let vars = resolve_effective_toggle_vars(preset, snap, remote_toggle_values);
    Some(
        vars.get("toggle_writing_mode")
            .map(|s| s.trim())
            .unwrap_or("0")
            != "1",
    )
}

/// Returns `true` when `sub_intimacy`, `sub_intimacy_asset`, and `nsfw_mode` (1..3) are active.
pub fn resolve_effective_intimate_asset_mode(
    preset: Option<&PresetData>,
    snap: Option<&PromptSnapshot>,
    remote_toggle_values: Option<&BTreeMap<String, String>>,
) -> bool {
    if let Some(p) = preset {
        if !preset_defines_toggle(p, "toggle_sub_intimacy_asset") {
            return false;
        }
    }
    let vars = resolve_effective_toggle_vars(preset, snap, remote_toggle_values);
    // Default-ON checkbox: only an explicit "0" disables it (matches the preset's `notequal::…::0` gate).
    let sub_intimacy = vars
        .get("toggle_sub_intimacy")
        .map(|s| s.trim())
        .unwrap_or("1")
        != "0";
    let sub_asset = vars
        .get("toggle_sub_intimacy_asset")
        .map(|s| s.trim())
        .unwrap_or("0")
        == "1";
    let nsfw = vars
        .get("toggle_nsfw_mode")
        .map(|s| s.trim())
        .unwrap_or("0");
    sub_intimacy && sub_asset && matches!(nsfw, "1" | "2" | "3")
}

pub fn get_lore_char_key_from_snap(snap: Option<&PromptSnapshot>) -> String {
    if let Some(s) = snap {
        if let Some(ctx) = s.char_context.as_ref() {
            if !ctx.char_id.is_empty() {
                return ctx.char_id.clone();
            }
        }
        if let Some(ci) = s.char_index.filter(|&i| i >= 0) {
            return format!("idx:{ci}");
        }
        if !s.char_name.is_empty() {
            return s.char_name.clone();
        }
    }
    "default".to_string()
}

pub fn sync_snap_vars_from_chat_obj(snap: &PromptSnapshot, chat_obj: &Value) -> PromptSnapshot {
    let Some(scriptstate) = chat_obj.get("scriptstate").and_then(Value::as_object) else {
        return snap.clone();
    };
    let mut copy = snap.clone();
    for (k, v) in scriptstate {
        let clean = k.strip_prefix('$').unwrap_or(k.as_str());
        if !clean.is_empty() {
            copy.chat_variables
                .insert(clean.to_string(), Value::String(value_to_string(v)));
        }
    }
    copy
}

pub fn select_source_history_for_turn(
    chat_obj: Option<&Value>,
    snap: Option<&PromptSnapshot>,
    before_index: Option<usize>,
) -> Vec<ChatHistoryMessage> {
    let snap_msgs: Vec<ChatHistoryMessage> = snap
        .map(|s| {
            s.messages
                .iter()
                .filter(|m| {
                    if let (Some(lim), Some(idx)) = (before_index, m.index) {
                        idx < (lim as isize)
                    } else {
                        true
                    }
                })
                .cloned()
                .collect()
        })
        .unwrap_or_default();

    if let Some(raw_arr) = chat_obj
        .and_then(|c| c.get("message"))
        .and_then(Value::as_array)
    {
        let full_msgs = normalize_chat_obj_messages_for_history(raw_arr, before_index);
        if full_msgs.len() >= snap_msgs.len() {
            return full_msgs;
        }
    }
    snap_msgs
}
