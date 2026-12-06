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

pub const LEAVE_PRESET_ID: &str = "preset-leave-r2";
pub const LEGACY_LEAVE_PRESET_IDS: &[&str] = &["preset-leave-r1.2", "preset-leave-r1.1"];

pub fn is_leave_preset_id(id: &str) -> bool {
    id == LEAVE_PRESET_ID || LEGACY_LEAVE_PRESET_IDS.contains(&id)
}

fn value_to_string(v: &Value) -> String {
    match v {
        Value::Null => String::new(),
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => n.to_string(),
        Value::String(s) => s.clone(),
        Value::Array(_) | Value::Object(_) => v.to_string(),
    }
}

fn map_prompt_role(r: Option<&str>, fallback: &str) -> String {
    let v = r.unwrap_or(fallback).trim().to_ascii_lowercase();
    match v.as_str() {
        "user" => "user".to_string(),
        "bot" | "char" | "assistant" | "model" => "assistant".to_string(),
        _ => "system".to_string(),
    }
}

fn resolve_item_role(item: &PresetTemplateItem) -> String {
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

fn normalize_toggle_map_json_helper(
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

/// Assembles RisuAI Direct Chat prompt messages (`promptTemplate`, CBS, Lorebook, OOC, cache points).
pub fn build_direct_prompt_messages(input: &DirectPromptInput<'_>) -> Vec<PromptMessage> {
    let default_snap = PromptSnapshot::default();
    let s = input.snap.unwrap_or(&default_snap);
    let fallback_ctx = CharContext {
        name: if s.char_name.is_empty() {
            "Character".to_string()
        } else {
            s.char_name.clone()
        },
        ..Default::default()
    };
    let raw_ctx = s.char_context.as_ref().unwrap_or(&fallback_ctx);

    let eff_direct_id = match input.preset {
        None => "off".to_string(),
        Some(p) if is_leave_preset_id(&p.id) => "bundled:leave".to_string(),
        Some(p) if !p.id.is_empty() => format!("custom:{}", p.id),
        Some(_) if !input.config_direct_preset_id.is_empty() => {
            input.config_direct_preset_id.to_string()
        }
        Some(_) => "off".to_string(),
    };

    let manual_preset_toggle_syntax = input
        .config_preset_toggles
        .iter()
        .filter(|pt| {
            pt.enabled
                && !pt.syntax.is_empty()
                && (pt.parent_preset_id.is_empty() || pt.parent_preset_id == eff_direct_id)
        })
        .map(|pt| pt.syntax.as_str())
        .collect::<Vec<_>>()
        .join("\n");

    let mod_toggle_syntax = s
        .custom_toggle_blocks
        .iter()
        .filter(|b| !b.syntax.is_empty())
        .map(|b| b.syntax.as_str())
        .collect::<Vec<_>>()
        .join("\n");

    let preset_toggle_syntax = input
        .preset
        .map(PresetData::effective_toggle_syntax)
        .unwrap_or("");

    let combined_toggle_syntax = [
        manual_preset_toggle_syntax.as_str(),
        mod_toggle_syntax.as_str(),
        preset_toggle_syntax,
    ]
    .into_iter()
    .filter(|p| !p.is_empty())
    .collect::<Vec<_>>()
    .join("\n");

    let mut global_vars = parse_preset_default_toggles(
        &combined_toggle_syntax,
        input
            .preset
            .map(PresetData::effective_default_variables)
            .unwrap_or(""),
    );
    normalize_toggle_map_json_helper(&mut global_vars, &s.global_toggle_values);
    if let Some(remote) = input.remote_toggle_values {
        normalize_toggle_map_into(&mut global_vars, remote);
    }
    if s.use_locally_set_global_variables {
        normalize_toggle_map_json_helper(&mut global_vars, &s.local_toggle_values);
    }
    if !input.model_name.is_empty()
        && (global_vars.contains_key("toggle_model_adapter")
            || combined_toggle_syntax.contains("model_adapter="))
    {
        let cur_adapter = global_vars
            .get("toggle_model_adapter")
            .map(|x| x.trim())
            .unwrap_or("");
        if cur_adapter.is_empty() || cur_adapter == "0" || cur_adapter == "null" {
            let detected = detect_leave_model_adapter_code(input.model_name);
            if !detected.is_empty() {
                global_vars.insert("toggle_model_adapter".to_string(), detected.to_string());
            }
        }
    }

    let is_ooc_request = is_ooc_mode_active_from_vars(&global_vars);
    let is_novel_mode = !is_ooc_request
        && resolve_effective_writing_rp_mode(input.preset, input.snap, input.remote_toggle_values)
            == Some(false);

    let mut chat_vars = BTreeMap::new();
    for (k, v) in &s.chat_variables {
        if !k.is_empty() {
            chat_vars.insert(k.clone(), value_to_string(v));
        }
    }

    let filtered_history = filter_ooc_turns_from_history(input.history_messages);
    let mut chat_list: Vec<CbsChatItem> = filtered_history
        .iter()
        .map(|m| {
            let is_user = m.role == "user";
            let raw_content = m.raw.as_deref().or(m.text.as_deref()).unwrap_or("");
            let clean_content = if is_user {
                raw_content.to_string()
            } else {
                strip_reasoning_tags_from_history(raw_content)
            };
            CbsChatItem {
                role: if is_user {
                    "user".to_string()
                } else {
                    "assistant".to_string()
                },
                content: clean_content,
                memo: m.chat_id.as_ref().filter(|id| !id.is_empty()).cloned(),
            }
        })
        .collect();
    if !input.user_text.is_empty() {
        chat_list.push(CbsChatItem {
            role: "user".to_string(),
            content: input.user_text.to_string(),
            memo: if input.staged_user_chat_id.is_empty() {
                None
            } else {
                Some(input.staged_user_chat_id.to_string())
            },
        });
    }

    let last_msg_id = if chat_list.is_empty() {
        0isize
    } else {
        (chat_list.len() - 1) as isize
    };
    let char_name = if !raw_ctx.name.is_empty() {
        raw_ctx.name.clone()
    } else if !s.char_name.is_empty() {
        s.char_name.clone()
    } else {
        "Character".to_string()
    };
    let persona_name = if !raw_ctx.persona_name.is_empty() {
        raw_ctx.persona_name.clone()
    } else {
        "User".to_string()
    };

    let mut base_ctx = CbsContext {
        global_vars: global_vars.clone(),
        chat_vars,
        chat_list: chat_list.clone(),
        last_message_id: Some(last_msg_id),
        chat_index: Some(last_msg_id),
        char_name,
        char_asset_names: raw_ctx.char_asset_names.clone(),
        emotion_names: raw_ctx.emotion_names.clone(),
        module_asset_map: raw_ctx.module_asset_map.clone(),
        persona_name,
        global_note: input
            .preset
            .map(|p| p.global_note.clone())
            .unwrap_or_default(),
        main_prompt: input
            .preset
            .map(|p| p.main_prompt.clone())
            .unwrap_or_default(),
        jailbreak: input
            .preset
            .map(|p| p.jailbreak.clone())
            .unwrap_or_default(),
        ..Default::default()
    };

    let eval_field = |val: &str, ctx: &mut CbsContext| -> String {
        let step1 = eval_preset_cbs(val, ctx);
        let step2 = expand_identity_cbs(&step1, &ctx.persona_name, &ctx.char_name);
        clean_preset_prompt_text(&step2)
    };

    let mut sys_prompt_text = eval_field(&raw_ctx.system_prompt, &mut base_ctx);
    base_ctx.desc = eval_field(&raw_ctx.desc, &mut base_ctx);
    base_ctx.personality = eval_field(&raw_ctx.personality, &mut base_ctx);
    base_ctx.scenario = eval_field(&raw_ctx.scenario, &mut base_ctx);
    base_ctx.persona_prompt = eval_field(&raw_ctx.persona_prompt, &mut base_ctx);
    if is_novel_mode && !input.disable_guards {
        let p_name = base_ctx.persona_name.clone();
        sys_prompt_text = neutralize_rp_agency_clauses_for_novel_mode(&sys_prompt_text, &p_name);
        base_ctx.desc = neutralize_rp_agency_clauses_for_novel_mode(&base_ctx.desc, &p_name);
        base_ctx.personality =
            neutralize_rp_agency_clauses_for_novel_mode(&base_ctx.personality, &p_name);
        base_ctx.scenario =
            neutralize_rp_agency_clauses_for_novel_mode(&base_ctx.scenario, &p_name);
        base_ctx.persona_prompt =
            neutralize_rp_agency_clauses_for_novel_mode(&base_ctx.persona_prompt, &p_name);
    }
    base_ctx.note = eval_field(&raw_ctx.note, &mut base_ctx);
    let memory_text = eval_field(&raw_ctx.memory, &mut base_ctx);

    let original_macro_re = Regex::with_flags(r"\{\{original\}\}", "i").expect("re");
    let resolve_global_note = |fallback_text: &str, ctx: &mut CbsContext| -> String {
        let orig = if !fallback_text.is_empty() {
            fallback_text
        } else {
            ctx.global_note.as_str()
        };
        let chosen = if !raw_ctx.replace_global_note.is_empty() {
            regex_replace_all(&original_macro_re, &raw_ctx.replace_global_note, orig)
        } else {
            orig.to_string()
        };
        let step1 = eval_preset_cbs(&chosen, ctx);
        let step2 = expand_identity_cbs(&step1, &ctx.persona_name, &ctx.char_name);
        clean_preset_prompt_text(&step2)
    };

    let mut lore_buckets = if let Some(entries) = raw_ctx.lore_entries.as_deref() {
        evaluate_lorebook_entries(
            &EvaluateLorebookParams {
                lore_entries: entries,
                chat_list: &chat_list,
                lore_depth: raw_ctx.lore_depth,
                lore_token_budget: raw_ctx.lore_token_budget,
                lore_recursive: raw_ctx.lore_recursive,
                lore_full_word: raw_ctx.lore_full_word,
                fm_index: raw_ctx.fm_index.or(s.fm_index).unwrap_or(-1),
                total_chat_messages: raw_ctx
                    .total_chat_messages
                    .or(s.total_messages)
                    .unwrap_or(chat_list.len()),
                disabled_lore_uids: input.disabled_lore_uids,
                enabled_module_lore_uids: input.enabled_module_lore_uids,
                pinned_lore_uids: input.pinned_lore_uids,
            },
            &mut base_ctx,
        )
    } else {
        let mut buckets = LoreBuckets::default();
        if !raw_ctx.module_lore.is_empty() {
            let evaluated = eval_field(&raw_ctx.module_lore, &mut base_ctx);
            let dec = parse_lore_decorators(&evaluated);
            let content = if dec.content.is_empty() {
                evaluated
            } else {
                dec.content
            };
            if !content.is_empty() {
                buckets.normal.push(EvaluatedLoreItem {
                    role: "system".to_string(),
                    content,
                    ..Default::default()
                });
            }
        }
        buckets
    };
    base_ctx.pt_positions = lore_buckets.pt_positions.clone();

    if let Some(dp) = raw_ctx
        .depth_prompt
        .as_ref()
        .filter(|d| !d.prompt.is_empty())
    {
        let dp_text = eval_field(&dp.prompt, &mut base_ctx);
        if !dp_text.is_empty() {
            if dp.depth == 0 {
                lore_buckets.post_everything.push(EvaluatedLoreItem {
                    role: "system".to_string(),
                    content: dp_text,
                    ..Default::default()
                });
            } else {
                lore_buckets.depth_entries.push(EvaluatedLoreItem {
                    role: "system".to_string(),
                    content: dp_text,
                    pos: "depth".to_string(),
                    depth: dp.depth,
                    ..Default::default()
                });
            }
        }
    }

    if is_novel_mode && !input.disable_guards {
        let p_name = base_ctx.persona_name.as_str();
        let sanitize_bucket = |items: &mut Vec<EvaluatedLoreItem>| {
            for item in items.iter_mut() {
                item.content = neutralize_rp_agency_clauses_for_novel_mode(&item.content, p_name);
            }
            items.retain(|item| !item.content.trim().is_empty());
        };
        sanitize_bucket(&mut lore_buckets.normal);
        sanitize_bucket(&mut lore_buckets.before_desc);
        sanitize_bucket(&mut lore_buckets.after_desc);
        sanitize_bucket(&mut lore_buckets.personality);
        sanitize_bucket(&mut lore_buckets.scenario);
        sanitize_bucket(&mut lore_buckets.depth_entries);
        sanitize_bucket(&mut lore_buckets.post_everything);
    }

    let normal_lore_text = lore_buckets
        .normal
        .iter()
        .map(|x| x.content.as_str())
        .filter(|c| !c.is_empty())
        .collect::<Vec<_>>()
        .join("\n\n");

    let build_desc_text = |ctx: &CbsContext| -> String {
        let mut parts: Vec<String> = Vec::new();
        for x in &lore_buckets.before_desc {
            parts.push(x.content.clone());
        }
        if !sys_prompt_text.is_empty() {
            parts.push(sys_prompt_text.clone());
        }
        if !ctx.desc.is_empty() {
            parts.push(format!("[Character Description]\n{}", ctx.desc));
        }
        for x in &lore_buckets.after_desc {
            parts.push(x.content.clone());
        }
        let pers_combined = std::iter::once(ctx.personality.as_str())
            .chain(lore_buckets.personality.iter().map(|x| x.content.as_str()))
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join("\n\n");
        if !pers_combined.is_empty() {
            parts.push(format!("[Personality]\n{pers_combined}"));
        }
        let scen_combined = std::iter::once(ctx.scenario.as_str())
            .chain(lore_buckets.scenario.iter().map(|x| x.content.as_str()))
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join("\n\n");
        if !scen_combined.is_empty() {
            parts.push(format!("[Scenario]\n{scen_combined}"));
        }
        clean_preset_prompt_text(&parts.join("\n\n"))
    };

    let mut chat_stream: Vec<PromptMessage> = chat_list
        .iter()
        .map(|cm| {
            PromptMessage::new(cm.role.clone(), cm.content.clone()).with_memo(cm.memo.clone())
        })
        .collect();
    if !lore_buckets.depth_entries.is_empty() {
        for d in &lore_buckets.depth_entries {
            let role = if d.role.is_empty() {
                "system".to_string()
            } else {
                d.role.clone()
            };
            let msg_obj = PromptMessage::new(role, d.content.clone());
            if chat_stream.is_empty() {
                chat_stream.push(msg_obj);
                continue;
            }
            let len = chat_stream.len();
            let target_idx = if d.pos == "reverse_depth" {
                let dep = d.depth.max(0) as usize;
                dep.min(len - 1)
            } else {
                let dep = if d.depth <= 0 {
                    1usize
                } else {
                    d.depth as usize
                };
                len.saturating_sub(dep).min(len - 1)
            };
            chat_stream.insert(target_idx, msg_obj);
        }
    }

    let ooc_director_block = if !is_ooc_request {
        format_selected_ooc_context_block(input.selected_ooc_entries)
    } else {
        String::new()
    };
    let ooc_thread_block = if is_ooc_request {
        format_recent_ooc_thread_block(input.ooc_thread_entries, 6)
    } else {
        String::new()
    };
    let pattern_guard_block = if !is_ooc_request && !input.disable_guards {
        build_pattern_guard_from_history(input.history_messages).prompt
    } else {
        String::new()
    };
    let post_author_ooc_block = {
        let base_ooc = if !ooc_director_block.is_empty() {
            ooc_director_block
        } else {
            ooc_thread_block
        };
        match (base_ooc.is_empty(), pattern_guard_block.is_empty()) {
            (true, true) => String::new(),
            (false, true) => base_ooc,
            (true, false) => pattern_guard_block,
            (false, false) => format!("{base_ooc}\n\n{pattern_guard_block}"),
        }
    };

    let Some(preset) = input.preset.filter(|p| !p.prompt_template.is_empty()) else {
        let mut sys_parts = vec![format!(
            "You are roleplaying as {}. Stay in character and respond naturally.",
            base_ctx.char_name
        )];
        let desc_block = build_desc_text(&base_ctx);
        if !desc_block.is_empty() {
            sys_parts.push(desc_block);
        }
        if !normal_lore_text.is_empty() {
            sys_parts.push(format!("[World / Module Lorebook]\n{normal_lore_text}"));
        }
        if !raw_ctx.persona_name.is_empty() || !base_ctx.persona_prompt.is_empty() {
            sys_parts.push(format!(
                "[User Persona: {}]\n{}",
                base_ctx.persona_name, base_ctx.persona_prompt
            ));
        }
        if !memory_text.is_empty() {
            sys_parts.push(format!("[Memory]\n{memory_text}"));
        }
        if !base_ctx.note.is_empty() {
            sys_parts.push(format!("[Author's Note]\n{}", base_ctx.note));
        }
        if !post_author_ooc_block.is_empty() {
            sys_parts.push(post_author_ooc_block);
        }
        let gn = resolve_global_note("", &mut base_ctx);
        if !gn.is_empty() {
            sys_parts.push(gn);
        }
        let mut out = vec![PromptMessage::new("system", sys_parts.join("\n\n"))];
        out.extend(chat_stream);
        for pe in &lore_buckets.post_everything {
            let role = if pe.role.is_empty() {
                "system"
            } else {
                pe.role.as_str()
            };
            out.push(PromptMessage::new(role, pe.content.clone()));
        }
        return out;
    };

    let slot_macro_re = Regex::with_flags(r"\{\{slot\}\}", "i").expect("re");
    let apply_inner_format =
        |item: &PresetTemplateItem, content: String, ctx: &mut CbsContext| -> String {
            if content.is_empty() {
                return String::new();
            }
            if let Some(fmt) = item
                .inner_format
                .as_deref()
                .filter(|f| slot_macro_re.find(f).is_some())
            {
                let replaced = regex_replace_all(&slot_macro_re, fmt, &content);
                clean_preset_prompt_text(&eval_preset_cbs(&replaced, ctx))
            } else {
                content
            }
        };

    let first_chat_idx = preset
        .prompt_template
        .iter()
        .position(|it| it.kind == "chat");
    let first_lore_idx = preset
        .prompt_template
        .iter()
        .position(|it| it.kind == "lorebook");
    let has_cache_block = preset.prompt_template.iter().any(|it| it.kind == "cache");
    let split_static_lore_for_cache = has_cache_block
        && first_chat_idx.is_some()
        && first_lore_idx.is_some_and(|li| li > first_chat_idx.unwrap_or(0));

    let static_normal_items: Vec<&EvaluatedLoreItem> = if split_static_lore_for_cache {
        lore_buckets
            .normal
            .iter()
            .filter(|x| x.is_static_always_active)
            .collect()
    } else {
        Vec::new()
    };
    let dynamic_normal_items: Vec<&EvaluatedLoreItem> = if split_static_lore_for_cache {
        lore_buckets
            .normal
            .iter()
            .filter(|x| !x.is_static_always_active)
            .collect()
    } else {
        lore_buckets.normal.iter().collect()
    };
    let static_normal_lore_text = static_normal_items
        .iter()
        .map(|x| x.content.as_str())
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("\n\n");
    let dynamic_normal_lore_text = dynamic_normal_items
        .iter()
        .map(|x| x.content.as_str())
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("\n\n");
    let lore_template_item = first_lore_idx.and_then(|i| preset.prompt_template.get(i));
    let mut emitted_static_lore = false;

    let mut msgs: Vec<PromptMessage> = Vec::new();
    let mut saw_chat_block = false;
    let mut emitted_post_everything = false;
    let mut emitted_ooc_block = false;

    for item in &preset.prompt_template {
        let kind = if item.kind.is_empty() {
            "plain"
        } else {
            item.kind.as_str()
        };
        match kind {
            "plain" => {
                if item.type2.as_deref() == Some("globalNote") {
                    let gn = resolve_global_note(item.text.as_deref().unwrap_or(""), &mut base_ctx);
                    if !gn.is_empty() {
                        msgs.push(PromptMessage::new(resolve_item_role(item), gn));
                    }
                    continue;
                }
                let raw_text = match item.text.as_deref() {
                    Some(t) if !t.is_empty() => t.to_string(),
                    Some(_) if item.type2.as_deref() == Some("main") => {
                        base_ctx.main_prompt.clone()
                    }
                    None if item.type2.as_deref() == Some("main") => base_ctx.main_prompt.clone(),
                    Some(t) => t.to_string(),
                    None => String::new(),
                };
                let evaluated =
                    clean_preset_prompt_text(&eval_preset_cbs(&raw_text, &mut base_ctx));
                if !evaluated.is_empty() {
                    msgs.push(PromptMessage::new(resolve_item_role(item), evaluated));
                }
            }
            "jailbreak" => {
                let raw_text = item
                    .text
                    .as_deref()
                    .unwrap_or(base_ctx.jailbreak.as_str())
                    .to_string();
                let evaluated =
                    clean_preset_prompt_text(&eval_preset_cbs(&raw_text, &mut base_ctx));
                if !evaluated.is_empty() {
                    msgs.push(PromptMessage::new(resolve_item_role(item), evaluated));
                }
            }
            "persona" => {
                if let Some(fmt) = item
                    .inner_format
                    .as_deref()
                    .filter(|f| slot_macro_re.find(f).is_some())
                {
                    let fallback_slot = if !raw_ctx.persona_name.is_empty() {
                        format!("[User: {}]", base_ctx.persona_name)
                    } else {
                        String::new()
                    };
                    let slot_val =
                        clean_preset_prompt_text(if !base_ctx.persona_prompt.is_empty() {
                            &base_ctx.persona_prompt
                        } else {
                            &fallback_slot
                        });
                    let replaced = regex_replace_all(&slot_macro_re, fmt, &slot_val);
                    let body = clean_preset_prompt_text(&eval_preset_cbs(&replaced, &mut base_ctx));
                    if !body.is_empty() {
                        msgs.push(PromptMessage::new(resolve_item_role(item), body));
                    }
                } else if !raw_ctx.persona_name.is_empty() || !base_ctx.persona_prompt.is_empty() {
                    let raw_persona = format!(
                        "[User Persona: {}]\n{}",
                        base_ctx.persona_name, base_ctx.persona_prompt
                    );
                    let body = apply_inner_format(
                        item,
                        clean_preset_prompt_text(&raw_persona),
                        &mut base_ctx,
                    );
                    if !body.is_empty() {
                        msgs.push(PromptMessage::new(resolve_item_role(item), body));
                    }
                }
            }
            "description" => {
                let body = apply_inner_format(item, build_desc_text(&base_ctx), &mut base_ctx);
                if !body.is_empty() {
                    msgs.push(PromptMessage::new(resolve_item_role(item), body));
                }
                if split_static_lore_for_cache
                    && !static_normal_lore_text.is_empty()
                    && !emitted_static_lore
                {
                    let raw_static = clean_preset_prompt_text(&format!(
                        "[Static World Lorebook]\n{static_normal_lore_text}"
                    ));
                    let static_body = if let Some(lt) = lore_template_item {
                        apply_inner_format(lt, raw_static, &mut base_ctx)
                    } else {
                        raw_static
                    };
                    if !static_body.is_empty() {
                        let role = resolve_item_role(lore_template_item.unwrap_or(item));
                        msgs.push(PromptMessage::new(role, static_body));
                    }
                    emitted_static_lore = true;
                }
            }
            "lorebook" => {
                let lore_content = if split_static_lore_for_cache {
                    if emitted_static_lore {
                        dynamic_normal_lore_text.as_str()
                    } else {
                        normal_lore_text.as_str()
                    }
                } else {
                    normal_lore_text.as_str()
                };
                if !lore_content.is_empty() {
                    let items_in_block: Vec<&EvaluatedLoreItem> =
                        if split_static_lore_for_cache && emitted_static_lore {
                            dynamic_normal_items.clone()
                        } else {
                            lore_buckets.normal.iter().collect()
                        };
                    let mut seen_titles = BTreeSet::new();
                    let mut scene_titles = Vec::new();
                    for x in items_in_block {
                        let t = x.title.trim();
                        if x.scene_triggered && !t.is_empty() && seen_titles.insert(t.to_string()) {
                            scene_titles.push(t.to_string());
                            if scene_titles.len() >= 12 {
                                break;
                            }
                        }
                    }
                    let scene_note = if scene_titles.is_empty() {
                        String::new()
                    } else {
                        format!(
                            "\n\n[Scene-triggered this turn: {}] — called up by the current scene; surface these first as in-hand texture.",
                            scene_titles.join(" · ")
                        )
                    };
                    let raw_lore = clean_preset_prompt_text(&format!(
                        "[World / Module Lorebook]\n{lore_content}{scene_note}"
                    ));
                    let body = apply_inner_format(item, raw_lore, &mut base_ctx);
                    if !body.is_empty() {
                        msgs.push(PromptMessage::new(resolve_item_role(item), body));
                    }
                }
            }
            "memory" => {
                let mut body_parts = Vec::new();
                if let Some(t) = item.text.as_deref().filter(|s| !s.is_empty()) {
                    let ev = eval_field(t, &mut base_ctx);
                    if !ev.is_empty() {
                        body_parts.push(ev);
                    }
                }
                if !memory_text.is_empty() {
                    body_parts.push(memory_text.clone());
                }
                let body = apply_inner_format(
                    item,
                    clean_preset_prompt_text(&body_parts.join("\n\n")),
                    &mut base_ctx,
                );
                if !body.is_empty() {
                    msgs.push(PromptMessage::new(resolve_item_role(item), body));
                }
            }
            "authornote" => {
                if !base_ctx.note.is_empty() {
                    let raw_note = if item
                        .inner_format
                        .as_deref()
                        .is_some_and(|f| slot_macro_re.find(f).is_some())
                    {
                        base_ctx.note.clone()
                    } else {
                        format!("[Author's Note]\n{}", base_ctx.note)
                    };
                    let body = apply_inner_format(
                        item,
                        clean_preset_prompt_text(&raw_note),
                        &mut base_ctx,
                    );
                    if !body.is_empty() {
                        msgs.push(PromptMessage::new(resolve_item_role(item), body));
                    }
                }
                if !post_author_ooc_block.is_empty() && !emitted_ooc_block {
                    msgs.push(PromptMessage::new("system", post_author_ooc_block.clone()));
                    emitted_ooc_block = true;
                }
            }
            "chat" => {
                saw_chat_block = true;
                for cm in slice_chat_range(&chat_stream, &item.range_start, &item.range_end) {
                    if !cm.content.is_empty() || cm.role == "user" {
                        msgs.push(cm.clone());
                    }
                }
            }
            "postEverything" => {
                if !post_author_ooc_block.is_empty() && !emitted_ooc_block {
                    msgs.push(PromptMessage::new("system", post_author_ooc_block.clone()));
                    emitted_ooc_block = true;
                }
                emitted_post_everything = true;
                if let Some(text) = item.text.as_deref().filter(|t| !t.is_empty()) {
                    let evaluated = clean_preset_prompt_text(&eval_preset_cbs(text, &mut base_ctx));
                    if !evaluated.is_empty() {
                        msgs.push(PromptMessage::new(
                            map_prompt_role(item.role.as_deref(), "system"),
                            evaluated,
                        ));
                    }
                }
                for pe in &lore_buckets.post_everything {
                    let role = if pe.role.is_empty() {
                        "system"
                    } else {
                        pe.role.as_str()
                    };
                    msgs.push(PromptMessage::new(role, pe.content.clone()));
                }
            }
            "cache" => {
                if let Some(text) = item.text.as_deref().filter(|t| !t.is_empty()) {
                    let evaluated = clean_preset_prompt_text(&eval_preset_cbs(text, &mut base_ctx));
                    if !evaluated.is_empty() {
                        msgs.push(PromptMessage::new(
                            map_prompt_role(item.role.as_deref(), "system"),
                            evaluated,
                        ));
                    }
                }
                if let Some(last) = msgs.last_mut() {
                    last.cache_point = Some(true);
                }
            }
            _ => {
                if let Some(text) = item.text.as_deref().filter(|t| !t.is_empty()) {
                    let evaluated = clean_preset_prompt_text(&eval_preset_cbs(text, &mut base_ctx));
                    if !evaluated.is_empty() {
                        msgs.push(PromptMessage::new(
                            map_prompt_role(item.role.as_deref(), "system"),
                            evaluated,
                        ));
                    }
                }
            }
        }
    }

    if !saw_chat_block && !chat_stream.is_empty() {
        msgs.extend(chat_stream);
    }
    if !post_author_ooc_block.is_empty() && !emitted_ooc_block {
        msgs.push(PromptMessage::new("system", post_author_ooc_block));
    }
    if !emitted_post_everything && !lore_buckets.post_everything.is_empty() {
        for pe in &lore_buckets.post_everything {
            let role = if pe.role.is_empty() {
                "system"
            } else {
                pe.role.as_str()
            };
            msgs.push(PromptMessage::new(role, pe.content.clone()));
        }
    }
    msgs
}

/// Assembles prompt messages for Standalone OOC mode (`<ooc>...</ooc>` assistant mode).
pub fn build_standalone_ooc_prompt_messages(input: &StandaloneOocInput<'_>) -> Vec<PromptMessage> {
    let p_code = if input.persona_mode == "2" { "2" } else { "1" };
    let lang_code = if input.output_lang.trim().is_empty() {
        "0"
    } else {
        input.output_lang.trim()
    };
    let mut remote_toggles = BTreeMap::new();
    remote_toggles.insert("toggle_ooc_mode".to_string(), p_code.to_string());
    remote_toggles.insert("toggle_output_lang".to_string(), lang_code.to_string());

    let mut msgs = build_direct_prompt_messages(&DirectPromptInput {
        preset: None,
        snap: input.snap,
        history_messages: input.history_messages,
        user_text: input.user_text,
        staged_user_chat_id: "",
        remote_toggle_values: Some(&remote_toggles),
        config_direct_preset_id: input.config_direct_preset_id,
        config_preset_toggles: input.config_preset_toggles,
        disabled_lore_uids: input.disabled_lore_uids,
        enabled_module_lore_uids: input.enabled_module_lore_uids,
        pinned_lore_uids: input.pinned_lore_uids,
        model_name: "",
        selected_ooc_entries: &[],
        ooc_thread_entries: input.ooc_thread_entries,
        disable_guards: false,
    });

    let persona_line = if p_code == "1" {
        "- ACTIVE OOC PERSONA: Warm, attentive, articulate creative co-writer assistant. Help the user brainstorm plot arcs, check character consistency, review pacing, or verify past story facts clearly and warmly."
    } else {
        "- ACTIVE OOC PERSONA: Objective OOC Assistant. Speak as a concise, neutral, clear OOC assistant. Answer questions, analyze plot/character continuity, and discuss writing direction directly without extra theatrical filler."
    };
    let lang_line = match lang_code {
        "1" => "- OUTPUT LANGUAGE: Respond in natural English.",
        "2" => "- OUTPUT LANGUAGE: Respond in natural Japanese.",
        _ => "- OUTPUT LANGUAGE: Respond in natural Korean.",
    };
    let ooc_header = [
        "[LIBRARIAN_OOC_MODE:ACTIVE]",
        "[RISUMOTE OOC MODE — OUT-OF-CHARACTER ASSISTANT]",
        "Stop all in-world narrative prose, scene continuation, character roleplay, and HUD/status emission. You are now speaking directly with the user Out-Of-Character (OOC).",
        persona_line,
        lang_line,
        "- OOC OUTPUT ENVELOPE & FORMAT RULES:",
        "  - Wrap your ENTIRE visible response inside <ooc>...</ooc> tags (start directly with <ooc> and end with </ooc>).",
        "  - Do NOT write in-world story prose, do NOT emit status/HUD blocks or character-card status lines, and do NOT emit any external memory write packets.",
        "  - Ground factual answers strictly in injected read-only memory blocks (`<ARAYA_MEMORY>`, LIBRA, HAYAKU, Flashback) and visible recent chat (citing exact dates, turn numbers, locations, or scenes when available). Never fabricate or guess unverified past dates or events.",
    ]
    .join("\n");

    let roleplay_lead_re =
        Regex::with_flags(r"^You are roleplaying as [^\n]*\n?", "i").expect("re");
    if msgs.first().is_some_and(|m| m.role == "system") {
        let cur = msgs[0].content.clone();
        msgs[0].content = if roleplay_lead_re.find(&cur).is_some() {
            regex_replace_all(&roleplay_lead_re, &cur, &format!("{ooc_header}\n\n"))
        } else {
            cur
        };
    } else {
        msgs.insert(0, PromptMessage::new("system", ooc_header));
    }

    msgs.push(PromptMessage::new(
        "system",
        [
            "[OOC COMMITMENT LOCK — DIRECT REPLY]",
            "- Respond directly to the user's latest OOC message inside <ooc>...</ooc>.",
            "- Omit all narrative prose, <thinking>/<Thoughts> tags, status/HUD blocks, character-card status lines, and trailing memory write packets.",
            "- Ground factual answers strictly in injected read-only memory blocks and visible recent chat; if a detail is absent, state honestly that it was not found rather than guessing.",
        ]
        .join("\n"),
    ));
    msgs
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use risumote_core::risup::decode_risup_preset;

    #[test]
    fn builds_direct_prompt_from_bundled_leave_risup_preset() {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../prompt/Leave_RisuAI_Preset.risup");
        let raw_bytes = std::fs::read(&path).expect("Leave_RisuAI_Preset.risup present");
        let decoded = decode_risup_preset(&raw_bytes).expect("decode leave preset");
        let mut preset: PresetData =
            serde_json::from_value(decoded).expect("deserialize leave preset");
        preset.id = LEAVE_PRESET_ID.to_string();

        let snap = PromptSnapshot {
            char_index: Some(0),
            char_name: "서연".to_string(),
            char_context: Some(CharContext {
                name: "서연".into(),
                desc: "{{char}} lives in Seoul with {{user}}.".into(),
                persona_name: "민수".into(),
                persona_prompt: "Calm software engineer.".into(),
                ..Default::default()
            }),
            ..Default::default()
        };
        let history = vec![ChatHistoryMessage {
            index: Some(0),
            role: "char".into(),
            raw: Some("창밖으로 비가 내리고 있었다.".into()),
            chat_id: Some("c0".into()),
            ..Default::default()
        }];
        let mut remote = BTreeMap::new();
        remote.insert("toggle_output_lang".to_string(), "0".to_string());

        let msgs = build_direct_prompt_messages(&DirectPromptInput {
            preset: Some(&preset),
            snap: Some(&snap),
            history_messages: &history,
            user_text: "우산 챙겼어?",
            staged_user_chat_id: "u1",
            remote_toggle_values: Some(&remote),
            model_name: "claude-3-7-sonnet",
            ..Default::default()
        });

        assert!(msgs.len() >= 4, "expected structured preset messages");
        let all_text = msgs
            .iter()
            .map(|m| m.content.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        assert!(all_text.contains("서연 lives in Seoul with 민수."));
        assert!(all_text.contains("우산 챙겼어?"));
        assert!(all_text.contains("Entity-Bound Memory & New-Character Isolation"));
        assert!(all_text.contains("NEW-CHARACTER & OFF-SCENE ISOLATION LOCK"));
        assert!(!all_text.contains("{{char}}"));
        assert!(!all_text.contains("{{user}}"));
        assert!(msgs.iter().any(|m| m.cache_point == Some(true)));

        // Verify English (1) and Japanese (2) modes emit zero Hangul characters from Leave preset
        for lang in ["1", "2"] {
            let en_snap = PromptSnapshot {
                char_index: Some(0),
                char_name: "Alice".to_string(),
                char_context: Some(CharContext {
                    name: "Alice".into(),
                    desc: "{{char}} works at a cafe.".into(),
                    persona_name: "Leo".into(),
                    persona_prompt: "Regular visitor.".into(),
                    ..Default::default()
                }),
                ..Default::default()
            };
            let mut lang_remote = BTreeMap::new();
            lang_remote.insert("toggle_output_lang".to_string(), lang.to_string());
            lang_remote.insert("toggle_writing_mode".to_string(), "1".to_string());
            lang_remote.insert("toggle_pipeline_mode".to_string(), "2".to_string());
            lang_remote.insert("toggle_nsfw_mode".to_string(), "3".to_string());
            lang_remote.insert("toggle_sub_intimacy".to_string(), "1".to_string());
            lang_remote.insert("toggle_sub_intimacy_asset".to_string(), "1".to_string());
            let lang_msgs = build_direct_prompt_messages(&DirectPromptInput {
                preset: Some(&preset),
                snap: Some(&en_snap),
                history_messages: &[],
                user_text: "Hello.",
                staged_user_chat_id: "u1",
                remote_toggle_values: Some(&lang_remote),
                model_name: "claude-3-7-sonnet",
                ..Default::default()
            });
            let joined = lang_msgs
                .iter()
                .map(|m| m.content.as_str())
                .collect::<Vec<_>>()
                .join("\n");
            assert!(
                !joined
                    .chars()
                    .any(|c| ('\u{AC00}'..='\u{D7A3}').contains(&c)),
                "unexpected Hangul leak in output_lang={lang}"
            );
        }
    }

    #[test]
    fn builds_standalone_ooc_prompt_wrapping_header_and_lock() {
        let snap = PromptSnapshot {
            char_name: "서연".into(),
            ..Default::default()
        };
        let msgs = build_standalone_ooc_prompt_messages(&StandaloneOocInput {
            snap: Some(&snap),
            user_text: "방금 장면 턴 정리해줘",
            persona_mode: "2",
            output_lang: "1",
            ..Default::default()
        });
        assert!(msgs[0].content.contains("[LIBRARIAN_OOC_MODE:ACTIVE]"));
        assert!(msgs[0].content.contains("Objective OOC Assistant"));
        assert!(msgs[0].content.contains("Respond in natural English."));
        assert!(msgs
            .last()
            .expect("lock")
            .content
            .contains("[OOC COMMITMENT LOCK — DIRECT REPLY]"));
    }

    #[test]
    fn deserializes_real_pc_snapshot_with_negative_first_message_index_and_nulls() {
        let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../prompt/Leave_RisuAI_Preset.risup");
        let raw_bytes = std::fs::read(&path).expect("Leave_RisuAI_Preset.risup present");
        let decoded = decode_risup_preset(&raw_bytes).expect("decode leave preset");
        let mut preset: PresetData =
            serde_json::from_value(decoded).expect("deserialize leave preset");
        preset.id = LEAVE_PRESET_ID.to_string();

        let snap_json: serde_json::Value = serde_json::from_str(
            r#"{
            "charName": "Kaguya",
            "charIndex": 15,
            "chatIndex": 0,
            "fmIndex": -1,
            "totalMessages": 2,
            "globalToggleValues": null,
            "localToggleValues": {},
            "customToggleBlocks": [{ "syntax": null }],
            "useLocallySetGlobalVariables": false,
            "chatVariables": {},
            "messages": [
                {
                    "index": -1,
                    "role": "char",
                    "text": "Opening greeting",
                    "raw": "Opening greeting",
                    "isFirstMessage": true,
                    "disabled": null
                },
                {
                    "index": 0,
                    "role": "user",
                    "text": "Visit with cake",
                    "raw": "Visit with cake",
                    "chatId": "u0"
                }
            ],
            "charContext": {
                "charId": "1411b676",
                "name": "Kaguya",
                "desc": "{{char}} lives on the moon and plays games.",
                "personality": null,
                "scenario": null,
                "systemPrompt": null,
                "note": null,
                "memory": null,
                "depthPrompt": null,
                "loreDepth": 10.0,
                "loreTokenBudget": 16000.0,
                "loreRecursive": true,
                "loreFullWord": false,
                "fmIndex": -1,
                "totalChatMessages": 2.0,
                "personaName": "Iroha",
                "personaPrompt": "Music producer living in Tokyo.",
                "charAssetNames": ["kaguya_smile.png", "kaguya_cake.png"],
                "emotionNames": null,
                "moduleAssetMap": { "lightboard": ["lb_bg.png"] },
                "loreEntries": [
                    {
                        "uid": "char:asset-guide",
                        "source": "char",
                        "key": "",
                        "secondkey": null,
                        "comment": "Asset Guide",
                        "content": "Available images: kaguya_smile.png, kaguya_cake.png. Assets JSON={{assetlist}}",
                        "insertorder": 100.0,
                        "alwaysActive": true,
                        "selective": false,
                        "useRegex": false,
                        "enabled": true
                    }
                ]
            }
        }"#,
        )
        .expect("valid JSON fixture");

        let snap: PromptSnapshot =
            serde_json::from_value(snap_json).expect("real PC snapshot must deserialize cleanly");
        assert_eq!(snap.messages[0].index, Some(-1));
        assert!(snap.char_context.is_some());

        let history = select_source_history_for_turn(None, Some(&snap), None);
        let msgs = build_direct_prompt_messages(&DirectPromptInput {
            preset: Some(&preset),
            snap: Some(&snap),
            history_messages: &history,
            user_text: "",
            model_name: "deepseek-v4.1-flash:1017-cloud",
            ..Default::default()
        });

        let joined = msgs
            .iter()
            .map(|m| m.content.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        assert!(
            joined.contains("[Character Description]")
                && joined.contains("Kaguya lives on the moon"),
            "missing character description in assembled prompt"
        );
        assert!(
            joined.contains("Available images: kaguya_smile.png, kaguya_cake.png"),
            "missing asset lorebook entry in assembled prompt"
        );
        assert!(
            joined.contains("kaguya_smile.png") && joined.contains("kaguya_cake.png"),
            "missing charAssetNames evaluation"
        );
        assert!(
            joined.contains("Iroha") && joined.contains("Music producer living in Tokyo."),
            "missing persona prompt"
        );
    }

    #[test]
    fn select_source_history_excludes_rerolled_turn_when_chat_obj_truncated() {
        let truncated_chat = serde_json::json!({
            "message": [
                { "role": "user", "data": "첫 인사", "chatId": "u0" },
                { "role": "char", "data": "응답 1", "chatId": "c1" },
                { "role": "user", "data": "과자 골라주세요", "chatId": "u2" }
            ]
        });
        // Real snapshot still contains the old assistant message being rerolled at index 2 (or 3)
        // plus an opening greeting at index -1.
        let snap_json = serde_json::json!({
            "charName": "세령",
            "fmIndex": -1,
            "messages": [
                { "index": -1, "role": "char", "text": "오프닝", "raw": "오프닝", "isFirstMessage": true },
                { "index": 0, "role": "user", "text": "첫 인사", "raw": "첫 인사", "chatId": "u0" },
                { "index": 1, "role": "char", "text": "응답 1", "raw": "응답 1", "chatId": "c1" },
                { "index": 2, "role": "user", "text": "과자 골라주세요", "raw": "과자 골라주세요", "chatId": "u2" },
                { "index": 3, "role": "char", "text": "리롤될 이전 응답", "raw": "리롤될 이전 응답", "chatId": "c3" }
            ]
        });
        let snap: PromptSnapshot = serde_json::from_value(snap_json).expect("snap deserializes");

        // Reroll at msg_index = 3: truncated chat_obj has 3 messages (0,1,2) while snap has 5 (-1,0,1,2,3)
        let selected = select_source_history_for_turn(Some(&truncated_chat), Some(&snap), Some(3));
        let texts: Vec<&str> = selected.iter().map(|m| m.body_raw()).collect();
        assert_eq!(
            texts,
            vec!["오프닝", "첫 인사", "응답 1", "과자 골라주세요"]
        );
        assert!(!texts.contains(&"리롤될 이전 응답"));
    }

    #[test]
    fn leave_preset_situational_appraisal_aide_toggles_and_i18n_hud() {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../prompt/Leave_RisuAI_Preset.risup");
        let raw_bytes = std::fs::read(&path).expect("Leave_RisuAI_Preset.risup present");
        let decoded = decode_risup_preset(&raw_bytes).expect("decode leave preset");
        let mut preset: PresetData =
            serde_json::from_value(decoded).expect("deserialize leave preset");
        preset.id = LEAVE_PRESET_ID.to_string();

        let default_vars = parse_preset_default_toggles(
            preset.effective_toggle_syntax(),
            preset.effective_default_variables(),
        );
        assert_eq!(
            default_vars
                .get("toggle_sub_situation_appraisal")
                .map(String::as_str),
            Some("1"),
            "default toggle_sub_situation_appraisal must be 1"
        );

        let snap = PromptSnapshot {
            char_index: Some(0),
            char_name: "Seoyeon".to_string(),
            char_context: Some(CharContext {
                name: "Seoyeon".into(),
                desc: "Quiet archivist.".into(),
                persona_name: "Minho".into(),
                persona_prompt: "Investigative reporter.".into(),
                ..Default::default()
            }),
            ..Default::default()
        };
        let history = vec![ChatHistoryMessage {
            index: Some(0),
            role: "char".into(),
            raw: Some("The vault door clicked shut.".into()),
            chat_id: Some("c0".into()),
            ..Default::default()
        }];

        let run_case = |pairs: &[(&str, &str)]| -> Vec<PromptMessage> {
            let mut remote = BTreeMap::new();
            for (k, v) in pairs {
                remote.insert((*k).to_string(), (*v).to_string());
            }
            build_direct_prompt_messages(&DirectPromptInput {
                preset: Some(&preset),
                snap: Some(&snap),
                history_messages: &history,
                user_text: "Check the lock.",
                staged_user_chat_id: "u1",
                remote_toggle_values: Some(&remote),
                model_name: "claude-3-7-sonnet",
                ..Default::default()
            })
        };

        let join_sys = |msgs: &[PromptMessage]| -> String {
            msgs.iter()
                .filter(|m| m.role == "system")
                .map(|m| m.content.as_str())
                .collect::<Vec<_>>()
                .join("\n")
        };

        // 1) Default KO (pipeline_mode=1)
        let ko_msgs = run_case(&[("toggle_output_lang", "0"), ("toggle_pipeline_mode", "1")]);
        let ko_sys = join_sys(&ko_msgs);
        assert!(ko_sys.contains("[SUB-AIDE: Situational Appraisal & Outlook Response]"));
        assert!(ko_sys.contains("per-cast outlook"));
        assert!(ko_sys.contains("outlook & inertia"));
        assert!(ko_sys.contains("• 국면:"));
        assert!(!ko_sys.contains("{{#if"));
        assert!(!ko_sys.contains("{{/if}}"));
        assert!(!ko_sys.contains("{{getglobalvar::"));

        // 2) Pipeline Mode 2
        let m2_msgs = run_case(&[("toggle_output_lang", "0"), ("toggle_pipeline_mode", "2")]);
        let m2_sys = join_sys(&m2_msgs);
        assert!(m2_sys.contains("per-cast outlook"));
        assert!(m2_sys.contains("· Outlook & inertia"));

        // 3) EN (output_lang=1) — zero Hangul in Leave system blocks
        let en_msgs = run_case(&[("toggle_output_lang", "1"), ("toggle_pipeline_mode", "1")]);
        let en_sys = join_sys(&en_msgs);
        assert!(en_sys.contains("[SUB-AIDE: Situational Appraisal & Outlook Response]"));
        assert!(en_sys.contains("• Outlook:"));
        assert!(!en_sys.contains("• 국면:"));
        assert!(
            !en_sys
                .chars()
                .any(|c| ('\u{AC00}'..='\u{D7A3}').contains(&c)),
            "EN Leave system messages leaked Hangul"
        );

        // 4) JP (output_lang=2) — zero Hangul in Leave system blocks
        let jp_msgs = run_case(&[("toggle_output_lang", "2"), ("toggle_pipeline_mode", "1")]);
        let jp_sys = join_sys(&jp_msgs);
        assert!(jp_sys.contains("[SUB-AIDE: Situational Appraisal & Outlook Response]"));
        assert!(jp_sys.contains("• 局面:"));
        assert!(!jp_sys.contains("• 국면:"));
        assert!(
            !jp_sys
                .chars()
                .any(|c| ('\u{AC00}'..='\u{D7A3}').contains(&c)),
            "JP Leave system messages leaked Hangul"
        );

        // 5) Disabled (toggle_sub_situation_appraisal=0)
        let off_msgs = run_case(&[("toggle_sub_situation_appraisal", "0")]);
        let off_sys = join_sys(&off_msgs);
        assert!(!off_sys.contains("[SUB-AIDE: Situational Appraisal & Outlook Response]"));
        assert!(!off_sys.contains("• 국면:"));
        assert!(!off_sys.contains("• Outlook:"));
        assert!(!off_sys.contains("• 局面:"));

        // 6) OOC mode omits the Sub-AIDE
        let ooc_msgs = run_case(&[("toggle_ooc_mode", "1")]);
        assert!(
            !join_sys(&ooc_msgs).contains("[SUB-AIDE: Situational Appraisal & Outlook Response]")
        );
    }

    #[test]
    fn leave_preset_oral_speech_physics_i18n_and_recency_lock() {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../prompt/Leave_RisuAI_Preset.risup");
        let raw_bytes = std::fs::read(&path).expect("Leave_RisuAI_Preset.risup present");
        let decoded = decode_risup_preset(&raw_bytes).expect("decode leave preset");
        let mut preset: PresetData =
            serde_json::from_value(decoded).expect("deserialize leave preset");
        preset.id = LEAVE_PRESET_ID.to_string();

        let snap = PromptSnapshot {
            char_index: Some(0),
            char_name: "Seoyeon".to_string(),
            char_context: Some(CharContext {
                name: "Seoyeon".into(),
                desc: "Quiet archivist.".into(),
                persona_name: "Minho".into(),
                persona_prompt: "Investigative reporter.".into(),
                ..Default::default()
            }),
            ..Default::default()
        };
        let history = vec![ChatHistoryMessage {
            index: Some(0),
            role: "char".into(),
            raw: Some("She leaned closer.".into()),
            chat_id: Some("c0".into()),
            ..Default::default()
        }];

        let run_case = |pairs: &[(&str, &str)]| -> String {
            let mut remote = BTreeMap::new();
            for (k, v) in pairs {
                remote.insert((*k).to_string(), (*v).to_string());
            }
            let msgs = build_direct_prompt_messages(&DirectPromptInput {
                preset: Some(&preset),
                snap: Some(&snap),
                history_messages: &history,
                user_text: "Hold her close.",
                staged_user_chat_id: "u1",
                remote_toggle_values: Some(&remote),
                model_name: "claude-3-7-sonnet",
                ..Default::default()
            });
            msgs.iter()
                .filter(|m| m.role == "system")
                .map(|m| m.content.as_str())
                .collect::<Vec<_>>()
                .join("\n")
        };

        // NSFW off (default): speech physics stays, but only with non-sexual examples.
        let ko_sys = run_case(&[("toggle_output_lang", "0"), ("toggle_pipeline_mode", "1")]);
        assert!(ko_sys.contains("Full Obstruction (gag"));
        assert!(ko_sys.contains("Lip-Locked Kiss"));
        assert!(ko_sys.contains("ORAL & SPEECH PHYSICS LOCK:"));
        assert!(ko_sys.contains("재갈이 물린 채"));
        for banned in [
            "irrumatio",
            "deepthroat",
            "목구멍 깊숙이",
            "climax vocals",
            "Involuntary Climax Vocalization",
        ] {
            assert!(!ko_sys.contains(banned), "NSFW-off build leaked `{banned}`");
        }
        assert!(!ko_sys.contains("{{#if"));
        assert!(!ko_sys.contains("{{/if}}"));

        // NSFW on: the deep-oral examples and climax vocalization come back.
        let ko_nsfw = run_case(&[
            ("toggle_output_lang", "0"),
            ("toggle_pipeline_mode", "1"),
            ("toggle_nsfw_mode", "3"),
        ]);
        assert!(ko_nsfw.contains("deep oral/throat insertion"));
        assert!(ko_nsfw.contains("목구멍 깊숙이 밀어 넣자"));
        assert!(ko_nsfw.contains("Involuntary Climax Vocalization"));

        let en_sys = run_case(&[("toggle_output_lang", "1"), ("toggle_pipeline_mode", "1")]);
        assert!(en_sys.contains("ORAL & SPEECH PHYSICS LOCK:"));
        assert!(en_sys.contains("Gagged, she shouted clearly"));
        assert!(!en_sys.contains("While thrusting deep down her throat"));
        assert!(
            !en_sys
                .chars()
                .any(|c| ('\u{AC00}'..='\u{D7A3}').contains(&c)),
            "EN Leave system messages leaked Hangul"
        );
        let en_nsfw = run_case(&[
            ("toggle_output_lang", "1"),
            ("toggle_pipeline_mode", "1"),
            ("toggle_nsfw_mode", "3"),
        ]);
        assert!(en_nsfw.contains("While thrusting deep down her throat"));
        assert!(
            !en_nsfw
                .chars()
                .any(|c| ('\u{AC00}'..='\u{D7A3}').contains(&c)),
            "EN NSFW Leave system messages leaked Hangul"
        );

        let jp_sys = run_case(&[("toggle_output_lang", "2"), ("toggle_pipeline_mode", "1")]);
        assert!(jp_sys.contains("ORAL & SPEECH PHYSICS LOCK:"));
        assert!(jp_sys.contains("猿ぐつわ"));
        assert!(!jp_sys.contains("喉奥まで押し込まれたまま"));
        assert!(
            !jp_sys
                .chars()
                .any(|c| ('\u{AC00}'..='\u{D7A3}').contains(&c)),
            "JP Leave system messages leaked Hangul"
        );
        let jp_nsfw = run_case(&[
            ("toggle_output_lang", "2"),
            ("toggle_pipeline_mode", "1"),
            ("toggle_nsfw_mode", "3"),
        ]);
        assert!(jp_nsfw.contains("喉奥まで押し込まれたまま"));

        let off_sys = run_case(&[("toggle_sub_dialogue", "0")]);
        assert!(!off_sys.contains("ORAL & SPEECH PHYSICS LOCK:"));
        assert!(!off_sys.contains("[SUB-AIDE: Dialogue & Speechcraft]"));
    }

    #[test]
    fn leave_preset_group_intimate_asset_alignment_and_i18n() {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../prompt/Leave_RisuAI_Preset.risup");
        let raw_bytes = std::fs::read(&path).expect("Leave_RisuAI_Preset.risup present");
        let decoded = decode_risup_preset(&raw_bytes).expect("decode leave preset");
        let mut preset: PresetData =
            serde_json::from_value(decoded).expect("deserialize leave preset");
        preset.id = LEAVE_PRESET_ID.to_string();

        let snap = PromptSnapshot {
            char_index: Some(0),
            char_name: "Alice".to_string(),
            char_context: Some(CharContext {
                name: "Alice".into(),
                desc: "Companion.".into(),
                persona_name: "Minho".into(),
                persona_prompt: "Traveler.".into(),
                ..Default::default()
            }),
            ..Default::default()
        };
        let history = vec![ChatHistoryMessage {
            index: Some(0),
            role: "char".into(),
            raw: Some("The room grew quiet.".into()),
            chat_id: Some("c0".into()),
            ..Default::default()
        }];

        let run_case = |pairs: &[(&str, &str)]| -> String {
            let mut remote = BTreeMap::new();
            for (k, v) in pairs {
                remote.insert((*k).to_string(), (*v).to_string());
            }
            let msgs = build_direct_prompt_messages(&DirectPromptInput {
                preset: Some(&preset),
                snap: Some(&snap),
                history_messages: &history,
                user_text: "Continue.",
                staged_user_chat_id: "u1",
                remote_toggle_values: Some(&remote),
                model_name: "claude-3-7-sonnet",
                ..Default::default()
            });
            msgs.iter()
                .filter(|m| m.role == "system")
                .map(|m| m.content.as_str())
                .collect::<Vec<_>>()
                .join("\n")
        };

        for lang in ["0", "1", "2"] {
            let sys = run_case(&[
                ("toggle_output_lang", lang),
                ("toggle_nsfw_mode", "3"),
                ("toggle_sub_intimacy", "1"),
                ("toggle_sub_intimacy_asset", "1"),
            ]);
            assert!(
                sys.contains("Group & Multi-Participant Asset Alignment"),
                "missing group alignment rule for lang={lang}"
            );
            assert!(
                sys.contains("Individual Male Arousal Buildup & Natural Ejaculation"),
                "missing male climax rule for lang={lang}"
            );
            assert!(
                sys.contains("Individual Female Arousal, Erogenous Sensitivity, Lubrication & Natural Climax"),
                "missing female climax rule for lang={lang}"
            );
            assert!(
                sys.contains("Adversarial, Grudge & Power-Reversal Intimacy"),
                "missing adversarial intimacy rule for lang={lang}"
            );
            assert!(
                sys.contains("Hostile / Repulsed Target"),
                "missing hostile target clause for lang={lang}"
            );
            assert!(
                sys.contains("Vengeful / Dominant / Status-Reversal Aggressor"),
                "missing vengeful aggressor clause for lang={lang}"
            );
            assert!(
                sys.contains("diverges from mental resistance"),
                "missing physiological reflex clause for lang={lang}"
            );
            assert!(
                !sys.contains("Consent & Halt (binds every rule below)"),
                "unexpected Consent & Halt override for lang={lang}"
            );
            assert!(
                sys.contains("multi-partner/group/3P/MFM/FFM/gangbang/DP"),
                "missing group clause in recency lock for lang={lang}"
            );
            assert!(
                sys.contains("Direct Spoken Outcries & Calls (No Narration-Only Summary)"),
                "missing direct spoken outcries rule for lang={lang}"
            );
            assert!(
                sys.contains("Render pivotal shouts, screams, protests, and urgent calls by an unobstructed speaker directly inside quotation marks"),
                "missing recency direct outcry clause for lang={lang}"
            );
            assert!(
                sys.contains("Body-Part Ownership & Target Clarity"),
                "missing body-part ownership rule for lang={lang}"
            );
            assert!(
                sys.contains("Acute Crisis & Visceral Urgency"),
                "missing acute crisis rule for lang={lang}"
            );
            assert!(
                sys.contains("ACUTE CRISIS REALISM LOCK:"),
                "missing recency acute crisis lock for lang={lang}"
            );
            assert!(
                sys.contains("Mid-Act & Involuntary Climax Vocalization"),
                "missing mid-act vocalization rule for lang={lang}"
            );
            assert!(
                sys.contains("FAIL (smooth mid-thrust dialogue):"),
                "missing mid-thrust FAIL example for lang={lang}"
            );
            assert!(
                sys.contains("FIX (intra-sentence breath/moan fracture):"),
                "missing mid-thrust FIX example for lang={lang}"
            );
            assert!(
                sys.contains("INTIMATE VOCAL & SENSATION LOCK:"),
                "missing recency intimate vocal & sensation lock for lang={lang}"
            );
            assert!(
                sys.contains("one separate standalone moan line elsewhere does NOT excuse clean mid-thrust dialogue"),
                "missing intra-sentence recency clause for lang={lang}"
            );
            assert!(
                sys.contains("FAIL (erotic moan during resistance/straining):"),
                "missing resistance moan mismatch FAIL example for lang={lang}"
            );
            assert!(
                sys.contains("FIX (effort/strain register):"),
                "missing resistance effort/strain FIX example for lang={lang}"
            );
            assert!(
                sys.contains("Match vocalization register strictly to physical cause"),
                "missing vocal register separation recency clause for lang={lang}"
            );
            if lang == "0" {
                assert!(
                    sys.contains("지금 여기선… 윽, 안 돼요…!"),
                    "missing KO intra-sentence fracture example"
                );
                assert!(
                    sys.contains("놔요, 이거…… 윽, 손 놓으라고요! 으으, 당장 비켜요!"),
                    "missing KO resistance effort/strain example"
                );
            } else if lang == "1" {
                assert!(
                    sys.contains("Not— ngh, here...!"),
                    "missing EN intra-sentence fracture example"
                );
                assert!(
                    sys.contains("Let go— ghh, get your hands off me! Urgh, back off right now!"),
                    "missing EN resistance effort/strain example"
                );
            } else if lang == "2" {
                assert!(
                    sys.contains("ここじゃ……っ、だ、め……っ！"),
                    "missing JP intra-sentence fracture example"
                );
                assert!(
                    sys.contains(
                        "離して……ぐっ、手を離せって言ってるでしょ！ うぅっ、今すぐどいて！"
                    ),
                    "missing JP resistance effort/strain example"
                );
            }
            if lang == "1" || lang == "2" {
                assert!(
                    !sys.chars().any(|c| ('\u{AC00}'..='\u{D7A3}').contains(&c)),
                    "lang={lang} Leave system messages leaked Hangul"
                );
            }
        }

        let off_sys = run_case(&[
            ("toggle_nsfw_mode", "3"),
            ("toggle_sub_intimacy", "1"),
            ("toggle_sub_intimacy_asset", "0"),
        ]);
        assert!(!off_sys.contains("Group & Multi-Participant Asset Alignment"));

        // Level 1 (soft) keeps staging but drops physiological mechanics and Level 2+ deep-oral/climax speech cues.
        let l1_sys = run_case(&[("toggle_nsfw_mode", "1"), ("toggle_sub_intimacy", "1")]);
        assert!(l1_sys.contains("[SUB-AIDE: Intimacy Staging]"));
        assert!(l1_sys.contains("Level 1 stays with sensation and interiority"));
        assert!(!l1_sys.contains("Individual Male Arousal Buildup & Natural Ejaculation"));
        assert!(!l1_sys.contains("Individual Female Arousal, Erogenous Sensitivity"));
        for l2_only in [
            "deep oral/throat",
            "Involuntary Climax Vocalization",
            "INTIMATE VOCAL & SENSATION LOCK:",
            "목구멍 깊숙이",
            "smooth mid-thrust dialogue",
            "intra-sentence breath/moan fracture",
            "erotic moan during resistance/straining",
            "effort/strain register",
        ] {
            assert!(!l1_sys.contains(l2_only), "Level 1 leaked `{l2_only}`");
        }
    }

    #[test]
    fn leave_preset_temporal_continuity_clock_and_i18n_hud() {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../prompt/Leave_RisuAI_Preset.risup");
        let raw_bytes = std::fs::read(&path).expect("Leave_RisuAI_Preset.risup present");
        let decoded = decode_risup_preset(&raw_bytes).expect("decode leave preset");
        let mut preset: PresetData =
            serde_json::from_value(decoded).expect("deserialize leave preset");
        preset.id = LEAVE_PRESET_ID.to_string();

        let snap = PromptSnapshot {
            char_index: Some(0),
            char_name: "Bomi".to_string(),
            char_context: Some(CharContext {
                name: "Bomi".into(),
                desc: "College student.".into(),
                persona_name: "Puding".into(),
                persona_prompt: "Neighbor.".into(),
                ..Default::default()
            }),
            ..Default::default()
        };
        let history = vec![ChatHistoryMessage {
            index: Some(0),
            role: "char".into(),
            raw: Some("Monday 09:20.".into()),
            chat_id: Some("c0".into()),
            ..Default::default()
        }];

        let run_case = |lang: &str| -> String {
            let mut remote = BTreeMap::new();
            remote.insert("toggle_output_lang".to_string(), lang.to_string());
            remote.insert("toggle_pipeline_mode".to_string(), "1".to_string());
            remote.insert("toggle_sub_forced_bond".to_string(), "1".to_string());
            let msgs = build_direct_prompt_messages(&DirectPromptInput {
                preset: Some(&preset),
                snap: Some(&snap),
                history_messages: &history,
                user_text: "Bring a heated mat.",
                staged_user_chat_id: "u1",
                remote_toggle_values: Some(&remote),
                model_name: "deepseek-v4.1-flash",
                ..Default::default()
            });
            msgs.iter()
                .filter(|m| m.role == "system")
                .map(|m| m.content.as_str())
                .collect::<Vec<_>>()
                .join("\n")
        };

        let ko_sys = run_case("0");
        assert!(ko_sys.contains("Timestamp Drift Override"));
        assert!(ko_sys.contains("Past-Event Actor/Target Fidelity"));
        assert!(ko_sys.contains("Adversarial / Coercive Register Separation"));
        assert!(ko_sys.contains("9. Temporal Continuity & Clock Arithmetic (Anti-Time-Drift)"));
        assert!(ko_sys.contains("Calendar System, Weekday & Story-Day Format (Always Anchored)"));
        assert!(ko_sys.contains("Recalled Past-Event Distance Cap"));
        assert!(ko_sys.contains("Off-Screen Overnight Rest Default"));
        assert!(ko_sys.contains("Prior-Turn HUD & Card-Status Carryover Override"));
        assert!(ko_sys.contains("TIME, CALENDAR & REST LOCK:"));
        assert!(ko_sys.contains("[YYYY.MM.DD (요일 · N일차) 또는 작중 역법 날짜 (요일/주기 · N일차) · 시각 (직전 대비 +경과)]"));
        assert!(ko_sys.contains("라벨 '억결' 고정"));
        assert!(!ko_sys.contains("{{#if"));
        assert!(!ko_sys.contains("{{/if}}"));

        let en_sys = run_case("1");
        assert!(en_sys.contains("Timestamp Drift Override"));
        assert!(en_sys.contains("Past-Event Actor/Target Fidelity"));
        assert!(en_sys.contains("Adversarial / Coercive Register Separation"));
        assert!(en_sys.contains("9. Temporal Continuity & Clock Arithmetic (Anti-Time-Drift)"));
        assert!(en_sys.contains("Calendar System, Weekday & Story-Day Format (Always Anchored)"));
        assert!(en_sys.contains("Recalled Past-Event Distance Cap"));
        assert!(en_sys.contains("Off-Screen Overnight Rest Default"));
        assert!(en_sys.contains("Prior-Turn HUD & Card-Status Carryover Override"));
        assert!(en_sys.contains("TIME, CALENDAR & REST LOCK:"));
        assert!(en_sys.contains(
            "[YYYY.MM.DD (Weekday · Day N) or In-World Date (Cycle · Day N) · Time (+elapsed)]"
        ));
        assert!(
            !en_sys
                .chars()
                .any(|c| ('\u{AC00}'..='\u{D7A3}').contains(&c)),
            "EN Leave system messages leaked Hangul"
        );

        let jp_sys = run_case("2");
        assert!(jp_sys.contains("Timestamp Drift Override"));
        assert!(jp_sys.contains("Past-Event Actor/Target Fidelity"));
        assert!(jp_sys.contains("Adversarial / Coercive Register Separation"));
        assert!(jp_sys.contains("9. Temporal Continuity & Clock Arithmetic (Anti-Time-Drift)"));
        assert!(jp_sys.contains("Calendar System, Weekday & Story-Day Format (Always Anchored)"));
        assert!(jp_sys.contains("Recalled Past-Event Distance Cap"));
        assert!(jp_sys.contains("Off-Screen Overnight Rest Default"));
        assert!(jp_sys.contains("Prior-Turn HUD & Card-Status Carryover Override"));
        assert!(jp_sys.contains("TIME, CALENDAR & REST LOCK:"));
        assert!(jp_sys.contains("[YYYY.MM.DD (曜日 · N日目) または作中暦日付 (曜日/周期 · N日目) · 時刻 (前回比 +経過)]"));
        assert!(
            !jp_sys
                .chars()
                .any(|c| ('\u{AC00}'..='\u{D7A3}').contains(&c)),
            "JP Leave system messages leaked Hangul"
        );
    }

    #[test]
    fn leave_preset_memory_backend_order_and_no_gradia() {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../prompt/Leave_RisuAI_Preset.risup");
        let raw_bytes = std::fs::read(&path).expect("Leave_RisuAI_Preset.risup present");
        let decoded = decode_risup_preset(&raw_bytes).expect("decode leave preset");
        let mut preset: PresetData =
            serde_json::from_value(decoded).expect("deserialize leave preset");
        preset.id = LEAVE_PRESET_ID.to_string();

        assert!(
            !preset
                .effective_toggle_syntax()
                .contains("gradia_compat_mode"),
            "gradia_compat_mode toggle must be removed"
        );
        assert!(
            preset.effective_toggle_syntax().contains(
                "memory_backend=장기기억 연동 (기본: ARAYA)=select=ARAYA (기본 · 단독 장기기억),RisuAI 기본 장기기억 (Hypa · SupaMemory),끔 / 기타 장기기억 (외부 플러그인 · 미사용),LIB 레거시 (LIBRA · HAYAKU · Flashback)"
            ),
            "memory_backend select options must match 1. ARAYA 2. Hypa 3. Off/Generic 4. LIB Legacy"
        );
        assert!(
            !preset
                .effective_default_variables()
                .contains("toggle_gradia_compat_mode"),
            "toggle_gradia_compat_mode default must be removed"
        );
        assert!(
            preset
                .effective_default_variables()
                .contains("toggle_memory_backend=0"),
            "toggle_memory_backend default must be 0 (ARAYA)"
        );

        let snap = PromptSnapshot {
            char_index: Some(0),
            char_name: "Bomi".to_string(),
            char_context: Some(CharContext {
                name: "Bomi".into(),
                desc: "College student.".into(),
                persona_name: "Puding".into(),
                persona_prompt: "Neighbor.".into(),
                ..Default::default()
            }),
            ..Default::default()
        };
        let history = vec![ChatHistoryMessage {
            index: Some(0),
            role: "char".into(),
            raw: Some("Hello.".into()),
            chat_id: Some("c0".into()),
            ..Default::default()
        }];

        let run_case = |mem: Option<&str>, lang: &str| -> String {
            let mut remote = BTreeMap::new();
            remote.insert("toggle_output_lang".to_string(), lang.to_string());
            if let Some(m) = mem {
                remote.insert("toggle_memory_backend".to_string(), m.to_string());
            }
            let built = build_direct_prompt_messages(&DirectPromptInput {
                preset: Some(&preset),
                snap: Some(&snap),
                history_messages: &history,
                user_text: "Next turn.",
                staged_user_chat_id: "u1",
                remote_toggle_values: Some(&remote),
                config_direct_preset_id: LEAVE_PRESET_ID,
                model_name: "deepseek-chat",
                ..Default::default()
            });
            built
                .iter()
                .filter(|m| m.role == "system")
                .map(|m| m.content.as_str())
                .collect::<Vec<_>>()
                .join("\n")
        };

        for m in [None, Some("0")] {
            let sys = run_case(m, "0");
            assert!(sys.contains("[EXTERNAL MEMORY BLOCK — ARAYA STANDALONE MEMORY GUIDE]"));
            assert!(sys.contains("[ARAYA.memory]"));
            assert!(!sys.contains("LIB LEGACY"));
            assert!(!sys.to_ascii_lowercase().contains("gradia"));
        }

        let hypa = run_case(Some("1"), "0");
        assert!(hypa.contains("RISUAI NATIVE MEMORY (HYPAMEMORY / SUPAMEMORY)"));
        assert!(!hypa.contains("[ARAYA.memory]"));
        assert!(!hypa.to_ascii_lowercase().contains("gradia"));

        let generic = run_case(Some("2"), "0");
        assert!(generic.contains("GENERIC / EXTERNAL MEMORY"));
        assert!(!generic.contains("[ARAYA.memory]"));
        assert!(!generic.to_ascii_lowercase().contains("gradia"));

        let lib = run_case(Some("3"), "0");
        assert!(lib.contains("LIB LEGACY (LIBRA · HAYAKU · FLASHBACK)"));
        assert!(!lib.contains("[ARAYA.memory]"));
        assert!(!lib.to_ascii_lowercase().contains("gradia"));

        for m in ["0", "1", "2", "3"] {
            for lang in ["1", "2"] {
                let sys = run_case(Some(m), lang);
                assert!(!sys.to_ascii_lowercase().contains("gradia"));
                assert!(
                    !sys.chars().any(|c| ('\u{AC00}'..='\u{D7A3}').contains(&c)),
                    "mem={m} lang={lang} Leave system messages leaked Hangul"
                );
            }
        }
    }

    #[test]
    fn leave_preset_rp_agency_recency_lock_and_anti_pingpong() {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../prompt/Leave_RisuAI_Preset.risup");
        let raw_bytes = std::fs::read(&path).expect("Leave_RisuAI_Preset.risup present");
        let decoded = decode_risup_preset(&raw_bytes).expect("decode leave preset");
        let mut preset: PresetData =
            serde_json::from_value(decoded).expect("deserialize leave preset");
        preset.id = LEAVE_PRESET_ID.to_string();

        let snap = PromptSnapshot {
            char_index: Some(0),
            char_name: "한봄이".to_string(),
            char_context: Some(CharContext {
                name: "한봄이".into(),
                desc: "Neighbor across the hall.".into(),
                persona_name: "푸딩".into(),
                persona_prompt: "Friendly neighbor.".into(),
                ..Default::default()
            }),
            ..Default::default()
        };
        let history = vec![ChatHistoryMessage {
            index: Some(0),
            role: "char".into(),
            raw: Some("봄이가 천천히 눈을 떴다.".into()),
            chat_id: Some("c0".into()),
            ..Default::default()
        }];

        let run_case = |writing_mode: &str, lang: &str| -> String {
            let mut remote = BTreeMap::new();
            remote.insert("toggle_writing_mode".to_string(), writing_mode.to_string());
            remote.insert("toggle_output_lang".to_string(), lang.to_string());
            remote.insert("toggle_pipeline_mode".to_string(), "2".to_string());
            remote.insert("toggle_target_length".to_string(), "2".to_string());
            remote.insert("toggle_sub_intimacy_asset".to_string(), "1".to_string());
            remote.insert("toggle_nsfw_mode".to_string(), "2".to_string());
            let built = build_direct_prompt_messages(&DirectPromptInput {
                preset: Some(&preset),
                snap: Some(&snap),
                history_messages: &history,
                user_text: "괜찮아?",
                staged_user_chat_id: "u1",
                remote_toggle_values: Some(&remote),
                config_direct_preset_id: LEAVE_PRESET_ID,
                model_name: "deepseek-v4.1-flash:1017-cloud",
                ..Default::default()
            });
            built
                .iter()
                .filter(|m| m.role == "system")
                .map(|m| m.content.as_str())
                .collect::<Vec<_>>()
                .join("\n")
        };

        // 1) RP Mode KO (writing_mode=0, lang=0)
        let rp_ko = run_case("0", "0");
        assert!(rp_ko.contains("Prior-Turn Impersonation Carryover Override"));
        assert!(rp_ko.contains("RP USER AGENCY LOCK:"));
        assert!(rp_ko.contains("In RP Mode, NEVER fabricate"));
        assert!(rp_ko.contains("RP: zero unauthored"));
        assert!(!rp_ko.contains("NOVEL MODE LOCK:"));
        assert!(rp_ko.contains("Speaker Clarity & Anti-Ping-Pong Banter"));
        assert!(rp_ko.contains("SPEAKER CLARITY LOCK:"));
        assert!(!rp_ko.contains("{{#if"));
        assert!(!rp_ko.contains("{{/if}}"));

        // 2) Novel Mode KO (writing_mode=1, lang=0)
        let novel_ko = run_case("1", "0");
        assert!(novel_ko.contains("LEAVE NOVEL MODE"));
        assert!(novel_ko.contains("NOVEL MODE LOCK:"));
        assert!(novel_ko.contains("active full-cast presence (Novel:"));
        assert!(novel_ko.contains("SPEAKER CLARITY LOCK:"));
        assert!(!novel_ko.contains("RP USER AGENCY LOCK:"));
        assert!(!novel_ko.contains("In RP Mode, NEVER fabricate"));
        assert!(!novel_ko.contains("RP: zero unauthored"));
        assert!(!novel_ko.contains("in RP mode, treat this as an upper ceiling"));
        assert!(!novel_ko.contains("{{#if"));
        assert!(!novel_ko.contains("{{/if}}"));

        // 3) EN (lang=1) & JP (lang=2) in both RP and Novel Mode -> contain expected locks & ZERO Hangul in system text
        for lang in ["1", "2"] {
            for writing_mode in ["0", "1"] {
                // Use neutral English char/persona names so [CHARACTER] slot checks only preset Hangul leaks
                let mut remote = BTreeMap::new();
                remote.insert("toggle_writing_mode".to_string(), writing_mode.to_string());
                remote.insert("toggle_output_lang".to_string(), lang.to_string());
                remote.insert("toggle_pipeline_mode".to_string(), "2".to_string());
                remote.insert("toggle_target_length".to_string(), "2".to_string());
                let neutral_snap = PromptSnapshot {
                    char_index: Some(0),
                    char_name: "Bomi".to_string(),
                    char_context: Some(CharContext {
                        name: "Bomi".into(),
                        desc: "Neighbor across the hall.".into(),
                        persona_name: "Puding".into(),
                        persona_prompt: "Friendly neighbor.".into(),
                        ..Default::default()
                    }),
                    ..Default::default()
                };
                let neutral_history = vec![ChatHistoryMessage {
                    index: Some(0),
                    role: "char".into(),
                    raw: Some("Bomi opened her eyes.".into()),
                    chat_id: Some("c0".into()),
                    ..Default::default()
                }];
                let built = build_direct_prompt_messages(&DirectPromptInput {
                    preset: Some(&preset),
                    snap: Some(&neutral_snap),
                    history_messages: &neutral_history,
                    user_text: "Are you okay?",
                    staged_user_chat_id: "u1",
                    remote_toggle_values: Some(&remote),
                    config_direct_preset_id: LEAVE_PRESET_ID,
                    model_name: "deepseek-v4.1-flash:1017-cloud",
                    ..Default::default()
                });
                let sys = built
                    .iter()
                    .filter(|m| m.role == "system")
                    .map(|m| m.content.as_str())
                    .collect::<Vec<_>>()
                    .join("\n");
                if writing_mode == "0" {
                    assert!(sys.contains("RP USER AGENCY LOCK:"));
                    assert!(!sys.contains("NOVEL MODE LOCK:"));
                } else {
                    assert!(sys.contains("NOVEL MODE LOCK:"));
                    assert!(!sys.contains("RP USER AGENCY LOCK:"));
                }
                assert!(sys.contains("SPEAKER CLARITY LOCK:"));
                assert!(
                    !sys.chars().any(|c| ('\u{AC00}'..='\u{D7A3}').contains(&c)),
                    "lang={lang} writing_mode={writing_mode} Leave system messages leaked Hangul"
                );
            }
        }

        // 4) Regression check: generalized Leave preset contains none of the removed card-specific tokens
        let removed_tokens = [
            "◈ HBM",
            "◈CG",
            "[☀️][7°C]",
            "[ MM/DD",
            "masturbation2",
            "breast_caress",
            "조별과제",
            "교복",
            "27주",
            "6인실",
            "302호",
            "11층",
            "26층",
        ];
        for (label, text) in [("rp_ko", &rp_ko), ("novel_ko", &novel_ko)] {
            for tok in removed_tokens {
                assert!(
                    !text.contains(tok),
                    "{label} rendered system text still contains hardcoded token `{tok}`"
                );
            }
        }
        for item in &preset.prompt_template {
            let item_text = item.text.as_deref().unwrap_or("");
            let item_name = item.name.as_deref().unwrap_or("");
            if item_name.starts_with("08-B.")
                || item_name.starts_with("08-C.")
                || item_name.starts_with("09-P.")
            {
                continue;
            }
            for tok in removed_tokens {
                assert!(
                    !item_text.contains(tok),
                    "Leave preset item `{item_name}` still contains hardcoded token `{tok}`",
                );
            }
        }
    }

    #[test]
    fn leave_preset_patched_lite_defaults_ooc_null_safe_and_lib_hud_suppression() {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../prompt/Leave_RisuAI_Preset.risup");
        let raw_bytes = std::fs::read(&path).expect("Leave_RisuAI_Preset.risup present");
        let decoded = decode_risup_preset(&raw_bytes).expect("decode leave preset");
        let regex_arr = decoded
            .get("regex")
            .and_then(|v| v.as_array())
            .expect("regex array present")
            .clone();
        let ooc_rx = regex_arr
            .iter()
            .find(|r| {
                r.get("comment")
                    .and_then(|v| v.as_str())
                    .is_some_and(|s| s.contains("<ooc>"))
            })
            .expect("Leave OOC card regex present");
        assert_eq!(ooc_rx.get("flag").and_then(|v| v.as_str()), Some("gsi"));
        assert!(ooc_rx
            .get("out")
            .and_then(|v| v.as_str())
            .is_some_and(|s| s.contains("white-space:pre-line;")));

        let mut preset: PresetData =
            serde_json::from_value(decoded).expect("deserialize leave preset");
        preset.id = LEAVE_PRESET_ID.to_string();

        assert!(
            preset
                .effective_default_variables()
                .contains("toggle_ooc_mode=0"),
            "default variables must include toggle_ooc_mode=0"
        );
        assert!(
            preset
                .effective_default_variables()
                .contains("toggle_sub_intimacy=1"),
            "default variables must include toggle_sub_intimacy=1"
        );

        let snap = PromptSnapshot {
            char_index: Some(0),
            char_name: "Bomi".to_string(),
            char_context: Some(CharContext {
                name: "Bomi".into(),
                desc: "Neighbor.".into(),
                persona_name: "Puding".into(),
                persona_prompt: "Friend.".into(),
                ..Default::default()
            }),
            ..Default::default()
        };
        let history = vec![ChatHistoryMessage {
            index: Some(0),
            role: "char".into(),
            raw: Some("Hello.".into()),
            chat_id: Some("c0".into()),
            ..Default::default()
        }];

        // 1) Null-safe OOC check: toggle_ooc_mode="null" stays in normal narrative mode
        let mut null_remote = BTreeMap::new();
        null_remote.insert("toggle_ooc_mode".to_string(), "null".to_string());
        let null_msgs = build_direct_prompt_messages(&DirectPromptInput {
            preset: Some(&preset),
            snap: Some(&snap),
            history_messages: &history,
            user_text: "Walk in.",
            staged_user_chat_id: "u1",
            remote_toggle_values: Some(&null_remote),
            config_direct_preset_id: LEAVE_PRESET_ID,
            model_name: "claude-3-7-sonnet",
            ..Default::default()
        });
        let null_sys = null_msgs
            .iter()
            .filter(|m| m.role == "system")
            .map(|m| m.content.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        assert!(null_sys.contains("[LEAVE ENGINE — OUTPUT CONTRACT & BASE QUALITY FLOOR]"));
        assert!(!null_sys.contains("[LIBRARIAN_OOC_MODE:ACTIVE]"));

        // 2) LIB Legacy (toggle_memory_backend=3) suppresses Leave HUD across KO/EN/JP
        for lang in ["0", "1", "2"] {
            let mut lib_remote = BTreeMap::new();
            lib_remote.insert("toggle_memory_backend".to_string(), "3".to_string());
            lib_remote.insert("toggle_output_lang".to_string(), lang.to_string());
            let lib_msgs = build_direct_prompt_messages(&DirectPromptInput {
                preset: Some(&preset),
                snap: Some(&snap),
                history_messages: &history,
                user_text: "Next beat.",
                staged_user_chat_id: "u1",
                remote_toggle_values: Some(&lib_remote),
                config_direct_preset_id: LEAVE_PRESET_ID,
                model_name: "deepseek-chat",
                ..Default::default()
            });
            let lib_sys = lib_msgs
                .iter()
                .filter(|m| m.role == "system")
                .map(|m| m.content.as_str())
                .collect::<Vec<_>>()
                .join("\n");
            assert!(
                lib_sys.contains("STEP 2 — LEAVE HUD: Disabled for this session (skip Leave HUD)."),
                "missing HUD skip notice for lang={lang}"
            );
            assert!(!lib_sys.contains("STATE HUD CARD:"));
            assert!(!lib_sys.contains("📖 Leave HUD"));
            if lang == "1" || lang == "2" {
                assert!(
                    !lib_sys
                        .chars()
                        .any(|c| ('\u{AC00}'..='\u{D7A3}').contains(&c)),
                    "LIB backend lang={lang} leaked Hangul"
                );
            }
        }
    }

    #[test]
    fn leave_preset_dialogue_referent_and_premise_logic_i18n() {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../prompt/Leave_RisuAI_Preset.risup");
        let raw_bytes = std::fs::read(&path).expect("Leave_RisuAI_Preset.risup present");
        let decoded = decode_risup_preset(&raw_bytes).expect("decode leave preset");
        let mut preset: PresetData =
            serde_json::from_value(decoded).expect("deserialize leave preset");
        preset.id = LEAVE_PRESET_ID.to_string();

        let snap = PromptSnapshot {
            char_index: Some(0),
            char_name: "Alice".to_string(),
            char_context: Some(CharContext {
                name: "Alice".into(),
                desc: "Neighbor across the hall.".into(),
                persona_name: "Minho".into(),
                persona_prompt: "Friendly neighbor.".into(),
                ..Default::default()
            }),
            ..Default::default()
        };
        let history = vec![ChatHistoryMessage {
            index: Some(0),
            role: "char".into(),
            raw: Some("Alice paused near the shelf.".into()),
            chat_id: Some("c0".into()),
            ..Default::default()
        }];

        let run_case = |pairs: &[(&str, &str)]| -> String {
            let mut remote = BTreeMap::new();
            for (k, v) in pairs {
                remote.insert((*k).to_string(), (*v).to_string());
            }
            let msgs = build_direct_prompt_messages(&DirectPromptInput {
                preset: Some(&preset),
                snap: Some(&snap),
                history_messages: &history,
                user_text: "Pick one for me.",
                staged_user_chat_id: "u1",
                remote_toggle_values: Some(&remote),
                config_direct_preset_id: LEAVE_PRESET_ID,
                model_name: "deepseek-v4.1-flash:1017-cloud",
                ..Default::default()
            });
            msgs.iter()
                .filter(|m| m.role == "system")
                .map(|m| m.content.as_str())
                .collect::<Vec<_>>()
                .join("\n")
        };

        let ko_light = run_case(&[("toggle_output_lang", "0"), ("toggle_pipeline_mode", "1")]);
        assert!(ko_light.contains("Dialogue Referent, Target & Premise-Logic Clarity"));
        assert!(ko_light.contains("주체·전제 역전"));
        assert!(ko_light.contains("dialogue referent/premise logic"));
        assert!(ko_light.contains("SPEAKER CLARITY LOCK:"));
        assert!(ko_light.contains("actor, addressee/target, and experiencer"));

        let ko_full = run_case(&[("toggle_output_lang", "0"), ("toggle_pipeline_mode", "2")]);
        assert!(ko_full.contains("referent/target & premise logic"));

        let en_sys = run_case(&[("toggle_output_lang", "1"), ("toggle_pipeline_mode", "1")]);
        assert!(en_sys.contains("Dialogue Referent, Target & Premise-Logic Clarity"));
        assert!(en_sys.contains("referent/premise inversion"));
        assert!(
            !en_sys
                .chars()
                .any(|c| ('\u{AC00}'..='\u{D7A3}').contains(&c)),
            "EN Leave system messages leaked Hangul"
        );

        let jp_sys = run_case(&[("toggle_output_lang", "2"), ("toggle_pipeline_mode", "2")]);
        assert!(jp_sys.contains("Dialogue Referent, Target & Premise-Logic Clarity"));
        assert!(jp_sys.contains("主語・前提の逆転"));
        assert!(
            !jp_sys
                .chars()
                .any(|c| ('\u{AC00}'..='\u{D7A3}').contains(&c)),
            "JP Leave system messages leaked Hangul"
        );

        let off_sys = run_case(&[("toggle_sub_dialogue", "0")]);
        assert!(!off_sys.contains("Dialogue Referent, Target & Premise-Logic Clarity"));
    }

    #[test]
    fn leave_preset_prose_tone_bianca_and_polish_isolation_i18n() {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../prompt/Leave_RisuAI_Preset.risup");
        let raw_bytes = std::fs::read(&path).expect("Leave_RisuAI_Preset.risup present");
        let decoded = decode_risup_preset(&raw_bytes).expect("decode leave preset");
        let mut preset: PresetData =
            serde_json::from_value(decoded).expect("deserialize leave preset");
        preset.id = LEAVE_PRESET_ID.to_string();

        let snap = PromptSnapshot {
            char_index: Some(0),
            char_name: "Alice".to_string(),
            char_context: Some(CharContext {
                name: "Alice".into(),
                desc: "Neighbor across the hall.".into(),
                persona_name: "Minho".into(),
                persona_prompt: "Friendly neighbor.".into(),
                ..Default::default()
            }),
            ..Default::default()
        };
        let history = vec![ChatHistoryMessage {
            index: Some(0),
            role: "char".into(),
            raw: Some("Alice paused by the door.".into()),
            chat_id: Some("c0".into()),
            ..Default::default()
        }];

        let run_case = |pairs: &[(&str, &str)]| -> String {
            let mut remote = BTreeMap::new();
            for (k, v) in pairs {
                remote.insert((*k).to_string(), (*v).to_string());
            }
            let msgs = build_direct_prompt_messages(&DirectPromptInput {
                preset: Some(&preset),
                snap: Some(&snap),
                history_messages: &history,
                user_text: "Hello.",
                staged_user_chat_id: "u1",
                remote_toggle_values: Some(&remote),
                config_direct_preset_id: LEAVE_PRESET_ID,
                model_name: "claude-3-7-sonnet",
                ..Default::default()
            });
            msgs.iter()
                .filter(|m| m.role == "system")
                .map(|m| m.content.as_str())
                .collect::<Vec<_>>()
                .join("\n")
        };

        // 1) aide_prose_polish=0 must hide BOTH the prose-polish header, item 4, and Tone Authority (no orphan items)
        let no_polish = run_case(&[("toggle_aide_prose_polish", "0")]);
        assert!(!no_polish.contains("[LEAVE AIDE — PROSE POLISH"));
        assert!(!no_polish.contains("4. Speaker Grounding"));
        assert!(!no_polish.contains("4. Tone Authority Over Polish Cadence"));

        let with_polish = run_case(&[("toggle_aide_prose_polish", "1")]);
        assert!(with_polish.contains("4. Tone Authority Over Polish Cadence"));

        // 1b) Null/empty toggles fall back to the preset defaults instead of half-enabling features
        let null_vars = run_case(&[
            ("toggle_bianca_inject", "null"),
            ("toggle_pipeline_mode", "null"),
            ("toggle_sub_dialogue", "null"),
        ]);
        assert!(!null_vars.contains("[PROSE VOICE PRIORITY"));
        assert!(
            null_vars.contains("[LEAVE PROSE TONE — CHARACTER CARD / ORIGINAL VOICE (DEFAULT)]")
        );
        assert!(null_vars.contains("[PROCEDURAL PIPELINE — LIGHTWEIGHT 4-STEP CHECK]"));
        assert!(null_vars.contains("[SUB-AIDE: Dialogue & Speechcraft]"));

        // 2) prose_tone=0 emits CHARACTER CARD / ORIGINAL VOICE authority + Rhythm & Paragraphing, drops PROSE TONE LOCK & "그녀는"
        let tone0_ko = run_case(&[("toggle_output_lang", "0"), ("toggle_prose_tone", "0")]);
        assert!(tone0_ko.contains("[LEAVE PROSE TONE — CHARACTER CARD / ORIGINAL VOICE (DEFAULT)]"));
        assert!(tone0_ko.contains("Rhythm & Paragraphing:"));
        assert!(!tone0_ko.contains("PROSE TONE LOCK ("));
        assert!(!tone0_ko.contains("그녀는 대답 대신"));

        // 3) prose_tone=1..4 across KO/EN/JP emit exact headers, recency PROSE TONE LOCK, and pipeline check with ZERO Hangul in EN/JP
        let expected_headers = [
            (
                "1",
                "[LEAVE PROSE TONE — BRISK WEB-NOVEL]",
                "PROSE TONE LOCK (Brisk Web-Novel):",
            ),
            (
                "2",
                "[LEAVE PROSE TONE — SENSORY & LYRICAL LITERARY]",
                "PROSE TONE LOCK (Sensory & Lyrical Literary):",
            ),
            (
                "3",
                "[LEAVE PROSE TONE — DRY & HARDBOILED RESTRAINT]",
                "PROSE TONE LOCK (Dry & Hardboiled):",
            ),
            (
                "4",
                "[LEAVE PROSE TONE — LIVELY LIGHT-NOVEL]",
                "PROSE TONE LOCK (Lively Light-Novel):",
            ),
        ];
        for (tone_code, header, lock_prefix) in expected_headers {
            for lang in ["0", "1", "2"] {
                let sys = run_case(&[
                    ("toggle_output_lang", lang),
                    ("toggle_prose_tone", tone_code),
                ]);
                assert!(sys.contains(header), "missing {header} for lang={lang}");
                assert!(
                    sys.contains(lock_prefix),
                    "missing {lock_prefix} for lang={lang}"
                );
                assert!(
                    sys.contains("match active prose tone"),
                    "missing pipeline prose tone check for tone={tone_code} lang={lang}"
                );
                if lang == "1" || lang == "2" {
                    assert!(
                        !sys.chars().any(|c| ('\u{AC00}'..='\u{D7A3}').contains(&c)),
                        "prose_tone={tone_code} lang={lang} leaked Hangul"
                    );
                }
            }
        }

        // 3b) Bianca x Prose Tone separation:
        // - Default prose_tone=0: Bianca narration register leads (while preserving card POV/pronoun structural rules)
        // - Explicit prose_tone=1..4: User's chosen prose tone + PROSE TONE LOCK apply while Bianca §1/§2 narration drops out (keeping §8/§9/§10/§11)
        for bianca in ["1", "2"] {
            let bianca_default =
                run_case(&[("toggle_bianca_inject", bianca), ("toggle_prose_tone", "0")]);
            assert!(bianca_default.contains("[PROSE VOICE PRIORITY — BIANCA NARRATION REGISTER]"));
            assert!(bianca_default.contains("card-defined structural rules (POV, pronoun rules"));
            assert!(!bianca_default.contains("PROSE TONE LOCK ("));
            assert!(!bianca_default.contains("match active prose tone"));
            if bianca == "1" {
                assert!(bianca_default.contains("### Voice & Rhythm (§2 Core)"));
            } else {
                assert!(bianca_default.contains("## 1. IDENTITY (OFF-PAGE WRITER)"));
                assert!(bianca_default.contains("## 2. NARRATION REGISTER"));
            }

            for (tone_code, header, lock_prefix) in [
                (
                    "1",
                    "[LEAVE PROSE TONE — BRISK WEB-NOVEL]",
                    "PROSE TONE LOCK (Brisk Web-Novel):",
                ),
                (
                    "2",
                    "[LEAVE PROSE TONE — SENSORY & LYRICAL LITERARY]",
                    "PROSE TONE LOCK (Sensory & Lyrical Literary):",
                ),
                (
                    "4",
                    "[LEAVE PROSE TONE — LIVELY LIGHT-NOVEL]",
                    "PROSE TONE LOCK (Lively Light-Novel):",
                ),
            ] {
                for lang in ["0", "1", "2"] {
                    let combo = run_case(&[
                        ("toggle_output_lang", lang),
                        ("toggle_bianca_inject", bianca),
                        ("toggle_prose_tone", tone_code),
                    ]);
                    assert!(
                        combo.contains(header),
                        "bianca={bianca} tone={tone_code} missing {header}"
                    );
                    assert!(
                        combo.contains(lock_prefix),
                        "bianca={bianca} tone={tone_code} missing {lock_prefix}"
                    );
                    assert!(
                        combo.contains("match active prose tone"),
                        "bianca={bianca} tone={tone_code} missing pipeline tone check"
                    );
                    assert!(
                        combo.contains("Checks Before Committing a Scene")
                            || combo.contains("CHECKS BEFORE COMMITTING A SCENE"),
                        "bianca={bianca} tone={tone_code} lost §8 checks"
                    );
                    assert!(
                        !combo.contains("[PROSE VOICE PRIORITY"),
                        "bianca={bianca} tone={tone_code} kept Bianca priority"
                    );
                    assert!(
                        !combo.contains("### Voice & Rhythm (§2 Core)"),
                        "bianca={bianca} tone={tone_code} kept Mode 1 §2"
                    );
                    assert!(
                        !combo.contains("## 1. IDENTITY (OFF-PAGE WRITER)"),
                        "bianca={bianca} tone={tone_code} kept Mode 2 §1"
                    );
                    assert!(
                        !combo.contains("## 2. NARRATION REGISTER"),
                        "bianca={bianca} tone={tone_code} kept Mode 2 §2"
                    );
                    if lang == "1" || lang == "2" {
                        assert!(
                            !combo
                                .chars()
                                .any(|c| ('\u{AC00}'..='\u{D7A3}').contains(&c)),
                            "bianca={bianca} tone={tone_code} lang={lang} leaked Hangul"
                        );
                    }
                }
            }
        }

        // 3c) Genre lens (0 off vs 1..9 active) emits recency GENRE LENS LOCK and pipeline check cleanly without EN/JP Hangul leak
        let no_genre = run_case(&[("toggle_genre", "0"), ("toggle_pipeline_mode", "1")]);
        assert!(!no_genre.contains("[GENRE LENS —"));
        assert!(!no_genre.contains("GENRE LENS LOCK ("));
        assert!(!no_genre.contains("active genre lens"));

        for genre_code in ["1", "2", "3", "4", "5", "6", "7", "8", "9"] {
            for pipe in ["1", "2"] {
                for lang in ["0", "1", "2"] {
                    let sys = run_case(&[
                        ("toggle_genre", genre_code),
                        ("toggle_pipeline_mode", pipe),
                        ("toggle_output_lang", lang),
                    ]);
                    assert!(
                        sys.contains("[GENRE LENS —"),
                        "missing genre slot for genre={genre_code}"
                    );
                    assert!(
                        sys.contains("GENRE LENS LOCK ("),
                        "missing recency genre lock for genre={genre_code}"
                    );
                    assert!(
                        sys.contains("active genre lens"),
                        "missing pipeline genre check for genre={genre_code} pipe={pipe}"
                    );
                    if lang == "1" || lang == "2" {
                        assert!(
                            !sys.chars().any(|c| ('\u{AC00}'..='\u{D7A3}').contains(&c)),
                            "genre={genre_code} pipe={pipe} lang={lang} leaked Hangul"
                        );
                    }
                }
            }
        }

        // 4) bianca_inject=1 & 2 with nsfw_mode=0 must NOT emit adult/mature sections or explicit terms
        for bianca in ["1", "2"] {
            let safe_bianca = run_case(&[
                ("toggle_output_lang", "0"),
                ("toggle_bianca_inject", bianca),
                ("toggle_nsfw_mode", "0"),
            ]);
            assert!(safe_bianca.contains("[PROSE VOICE PRIORITY — BIANCA NARRATION REGISTER]"));
            assert!(safe_bianca.contains("Narrator Self-Explanation"));
            assert!(!safe_bianca.contains("### Mature Material"));
            assert!(!safe_bianca.contains("## 9. MATURE MATERIAL"));
            assert!(!safe_bianca.contains("power exchange"));
            assert!(!safe_bianca.contains("보지"));
            assert!(!safe_bianca.contains("가버렷"));
            assert!(!safe_bianca.contains("dark triumph of conquest"));
            for sexual in [
                "Threshold Fade",
                "Boundary Erosion",
                "Is the intimacy sanitized",
                "See §9",
            ] {
                assert!(
                    !safe_bianca.contains(sexual),
                    "bianca={bianca} nsfw=0 leaked `{sexual}`"
                );
            }
            for persona_only in [
                "## 0. THE NOTE",
                "Novelpia",
                "Scrivener",
                "Pitch Calibration",
            ] {
                assert!(
                    !safe_bianca.contains(persona_only),
                    "bianca={bianca} kept persona-only `{persona_only}`"
                );
            }

            // 4b) bianca_inject=1 & 2 with nsfw_mode=1 keeps Level 1 register and hides Level 2/3 & anal/irrumatio specifics
            let l1_bianca = run_case(&[
                ("toggle_output_lang", "0"),
                ("toggle_bianca_inject", bianca),
                ("toggle_nsfw_mode", "1"),
            ]);
            assert!(l1_bianca.contains("Level 1"));
            for l2_plus in [
                "Level 2",
                "Level 3",
                "보지",
                "가버렷",
                "irrumatio",
                "Anal Depiction",
                "~20 min",
            ] {
                assert!(
                    !l1_bianca.contains(l2_plus),
                    "bianca={bianca} nsfw=1 leaked `{l2_plus}`"
                );
            }
            if bianca == "2" {
                let l3_bianca = run_case(&[
                    ("toggle_output_lang", "0"),
                    ("toggle_bianca_inject", "2"),
                    ("toggle_nsfw_mode", "3"),
                ]);
                assert!(l3_bianca.contains("Zero Unsolicited Hedging"));
                assert!(l3_bianca.contains("power exchange"));
            }

            // 5) bianca_inject=1 & 2 with nsfw_mode=3 in EN & JP must emit Mature Material with ZERO Hangul/Chinese
            for lang in ["1", "2"] {
                let nsfw_bianca = run_case(&[
                    ("toggle_output_lang", lang),
                    ("toggle_bianca_inject", bianca),
                    ("toggle_nsfw_mode", "3"),
                ]);
                assert!(
                    nsfw_bianca.contains("Mature Material")
                        || nsfw_bianca.contains("## 9. MATURE MATERIAL"),
                    "missing mature section for bianca={bianca} lang={lang}"
                );
                assert!(
                    !nsfw_bianca
                        .chars()
                        .any(|c| ('\u{AC00}'..='\u{D7A3}').contains(&c)),
                    "bianca={bianca} lang={lang} nsfw=3 leaked Hangul"
                );
                if lang == "1" {
                    assert!(!nsfw_bianca.contains("阴道"), "EN leaked Chinese");
                }
            }
        }
    }

    #[test]
    fn novel_mode_neutralizes_card_rp_agency_bans_while_rp_mode_preserves_them() {
        use crate::lorebook::LoreEntry;
        use risumote_core::risup::decode_risup_preset;
        use std::path::PathBuf;

        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../prompt/Leave_RisuAI_Preset.risup");
        let raw_bytes = std::fs::read(&path).expect("Leave_RisuAI_Preset.risup present");
        let decoded = decode_risup_preset(&raw_bytes).expect("decode leave preset");
        let mut preset: PresetData =
            serde_json::from_value(decoded).expect("deserialize leave preset");
        preset.id = LEAVE_PRESET_ID.to_string();

        let narration_entry = LoreEntry {
            key: "".to_string(),
            secondkey: "".to_string(),
            insertorder: 100,
            comment: "Narration — third-person omniscient".to_string(),
            content: concat!(
                "[Narration — third-person omniscient]\n",
                "- Point of view: third-person omniscient.\n",
                "- The author-written first message is the only exception; after it, NEVER invent {{user}}'s dialogue, thoughts, feelings, decisions or actions. {{user}} appears only as far as the user wrote, through what can be seen and through the impression Seryeong forms.\n",
                "- Style: contemporary Korean literary fiction."
            )
            .to_string(),
            mode: "normal".to_string(),
            always_active: true,
            selective: false,
            use_regex: false,
            ..Default::default()
        };
        let snap = PromptSnapshot {
            char_index: Some(0),
            char_name: "세령, 휴학 중".to_string(),
            char_context: Some(CharContext {
                name: "세령, 휴학 중".into(),
                desc: "서울 오피스텔에 사는 20세.".into(),
                persona_name: "푸딩".into(),
                persona_prompt: concat!(
                    "- Puding is male.\n",
                    "- Do not decide 세령, 휴학 중's feelings, consent, initiative, final choices, or private thoughts.\n",
                    "- Do not decide Puding's final actions or private thoughts in a way that removes player agency."
                )
                .into(),
                lore_entries: Some(vec![narration_entry]),
                ..Default::default()
            }),
            ..Default::default()
        };
        let history = vec![ChatHistoryMessage {
            index: Some(0),
            role: "char".into(),
            raw: Some("세령이 엘리베이터 앞에 섰다.".into()),
            chat_id: Some("c0".into()),
            ..Default::default()
        }];

        let build_sys = |writing_mode: &str| -> String {
            let mut remote = BTreeMap::new();
            remote.insert("toggle_writing_mode".to_string(), writing_mode.to_string());
            remote.insert("toggle_output_lang".to_string(), "0".to_string());
            let built = build_direct_prompt_messages(&DirectPromptInput {
                preset: Some(&preset),
                snap: Some(&snap),
                history_messages: &history,
                user_text: "“남자랑 나갔다 왔다고 말해보는 건 어때요?”",
                staged_user_chat_id: "u1",
                remote_toggle_values: Some(&remote),
                config_direct_preset_id: LEAVE_PRESET_ID,
                ..Default::default()
            });
            built
                .iter()
                .filter(|m| m.role == "system")
                .map(|m| m.content.as_str())
                .collect::<Vec<_>>()
                .join("\n")
        };

        // 1) Novel mode (toggle_writing_mode=1): user RP-agency bans stripped, NPC autonomy & world lore intact
        let novel_sys = build_sys("1");
        assert!(!novel_sys.contains("NEVER invent 푸딩's dialogue"));
        assert!(!novel_sys.contains("only as far as the user wrote"));
        assert!(!novel_sys.contains("removes player agency"));
        assert!(novel_sys.contains("Do not decide 세령, 휴학 중's feelings, consent"));
        assert!(novel_sys.contains("Point of view: third-person omniscient."));
        assert!(novel_sys.contains("direct quoted spoken lines"));

        // 2) RP mode (toggle_writing_mode=0): card/persona RP-agency bans stay intact
        let rp_sys = build_sys("0");
        assert!(rp_sys.contains("NEVER invent 푸딩's dialogue"));
        assert!(rp_sys.contains("removes player agency"));
        assert!(rp_sys.contains("Do not decide 세령, 휴학 중's feelings, consent"));
    }

    #[test]
    fn leave_preset_deepseek_anti_counting_adapter_and_no_pink_elephant() {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../prompt/Leave_RisuAI_Preset.risup");
        let raw_bytes = std::fs::read(&path).expect("Leave_RisuAI_Preset.risup present");
        let decoded = decode_risup_preset(&raw_bytes).expect("decode leave preset");
        let mut preset: PresetData =
            serde_json::from_value(decoded).expect("deserialize leave preset");
        preset.id = LEAVE_PRESET_ID.to_string();

        let snap = PromptSnapshot {
            char_index: Some(0),
            char_name: "Alice".to_string(),
            char_context: Some(CharContext {
                name: "Alice".into(),
                desc: "Quiet librarian.".into(),
                persona_name: "Minho".into(),
                persona_prompt: "Visitor.".into(),
                ..Default::default()
            }),
            ..Default::default()
        };
        let history = vec![ChatHistoryMessage {
            index: Some(0),
            role: "char".into(),
            raw: Some("Alice closed the ledger.".into()),
            chat_id: Some("c0".into()),
            ..Default::default()
        }];

        for lang in ["0", "1", "2"] {
            let mut remote = BTreeMap::new();
            remote.insert("toggle_output_lang".to_string(), lang.to_string());
            let msgs = build_direct_prompt_messages(&DirectPromptInput {
                preset: Some(&preset),
                snap: Some(&snap),
                history_messages: &history,
                user_text: "Look out the window.",
                staged_user_chat_id: "u1",
                remote_toggle_values: Some(&remote),
                config_direct_preset_id: LEAVE_PRESET_ID,
                model_name: "deepseek-v4.1-flash:1017-cloud",
                ..Default::default()
            });
            let sys = msgs
                .iter()
                .filter(|m| m.role == "system")
                .map(|m| m.content.as_str())
                .collect::<Vec<_>>()
                .join("\n");

            assert!(
                sys.contains("[MODEL ADAPTER — DEEPSEEK]"),
                "missing DeepSeek adapter for lang={lang}"
            );
            assert!(
                sys.contains("NO INVENTED COUNTING HABITS:"),
                "missing anti-counting adapter rule for lang={lang}"
            );
            assert!(
                sys.contains("DEEPSEEK ANTI-COUNTING LOCK:"),
                "missing trailing DeepSeek anti-counting lock for lang={lang}"
            );
            assert!(
                !sys.contains("seconds, steps, centimeters, repetitions"),
                "old pink-elephant list persisted for lang={lang}"
            );
            assert!(
                !sys.contains("unless the scene itself is genuinely about counting"),
                "old counting loophole persisted for lang={lang}"
            );
            assert!(
                !sys.contains(
                    "stopwatch or ruler precision such as seconds, centimeters, or step counts"
                ),
                "old Block 6 pink-elephant phrasing persisted for lang={lang}"
            );
            if lang == "1" || lang == "2" {
                assert!(
                    !sys.chars().any(|c| ('\u{AC00}'..='\u{D7A3}').contains(&c)),
                    "EN/JP DeepSeek prompt leaked Hangul for lang={lang}"
                );
            }
        }

        let claude_msgs = build_direct_prompt_messages(&DirectPromptInput {
            preset: Some(&preset),
            snap: Some(&snap),
            history_messages: &history,
            user_text: "Look out the window.",
            staged_user_chat_id: "u1",
            config_direct_preset_id: LEAVE_PRESET_ID,
            model_name: "claude-3-7-sonnet",
            ..Default::default()
        });
        let claude_sys = claude_msgs
            .iter()
            .filter(|m| m.role == "system")
            .map(|m| m.content.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        assert!(!claude_sys.contains("DEEPSEEK ANTI-COUNTING LOCK:"));
        assert!(!claude_sys.contains("NO INVENTED COUNTING HABITS:"));
    }

    #[test]
    fn leave_preset_r2_collocation_and_anti_motif_blending_i18n() {
        assert_eq!(LEAVE_PRESET_ID, "preset-leave-r2");
        assert!(is_leave_preset_id("preset-leave-r2"));
        assert!(is_leave_preset_id("preset-leave-r1.2"));
        assert!(is_leave_preset_id("preset-leave-r1.1"));

        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../prompt/Leave_RisuAI_Preset.risup");
        let raw_bytes = std::fs::read(&path).expect("Leave_RisuAI_Preset.risup present");
        let decoded = decode_risup_preset(&raw_bytes).expect("decode leave preset");
        assert_eq!(
            decoded.get("name").and_then(Value::as_str),
            Some("Leave — Wandering Librarian Engine r2")
        );
        let toggle_syntax = decoded
            .get("customPromptTemplateToggle")
            .and_then(Value::as_str)
            .unwrap_or("");
        assert!(toggle_syntax.contains("r2"));
        assert!(!toggle_syntax.contains("r1.2"));

        let mut preset: PresetData =
            serde_json::from_value(decoded).expect("deserialize leave preset");
        preset.id = LEAVE_PRESET_ID.to_string();

        let snap = PromptSnapshot {
            char_index: Some(0),
            char_name: "Alice".to_string(),
            char_context: Some(CharContext {
                name: "Alice".into(),
                desc: "Neighbor across the hall.".into(),
                persona_name: "Minho".into(),
                persona_prompt: "Friendly neighbor.".into(),
                ..Default::default()
            }),
            ..Default::default()
        };
        let history = vec![ChatHistoryMessage {
            index: Some(0),
            role: "char".into(),
            raw: Some("Alice folded the snack bag.".into()),
            chat_id: Some("c0".into()),
            ..Default::default()
        }];

        let run_case = |pairs: &[(&str, &str)]| -> String {
            let mut remote = BTreeMap::new();
            for (k, v) in pairs {
                remote.insert((*k).to_string(), (*v).to_string());
            }
            let msgs = build_direct_prompt_messages(&DirectPromptInput {
                preset: Some(&preset),
                snap: Some(&snap),
                history_messages: &history,
                user_text: "Let's get coffee.",
                staged_user_chat_id: "u1",
                remote_toggle_values: Some(&remote),
                config_direct_preset_id: LEAVE_PRESET_ID,
                model_name: "deepseek-v4.1-flash:1017-cloud",
                ..Default::default()
            });
            msgs.iter()
                .filter(|m| m.role == "system")
                .map(|m| m.content.as_str())
                .collect::<Vec<_>>()
                .join("\n")
        };

        for mode in ["1", "2"] {
            let ko_sys = run_case(&[("toggle_output_lang", "0"), ("toggle_pipeline_mode", mode)]);
            assert!(ko_sys.contains("Idiomatic Collocation & Anti-Motif-Blending Sanity"));
            assert!(ko_sys.contains("incompatible sensory or abstract noun"));
            assert!(ko_sys.contains("IDIOMATIC KOREAN COLLOCATION & SEMANTIC SANITY"));
            assert!(ko_sys.contains("idiomatic collocation sanity"));
            assert!(ko_sys.contains("A가 아니라 B였다"));
            assert!(ko_sys
                .contains("never fuse unrelated earlier motifs into nonsensical verb pairings"));
            for legacy in [
                "접어서 고르",
                "살이 아니라 고무줄",
                "rubber band",
                "소리가 접혀",
                "10:49",
                "user_doing",
                "negligee",
                "씨발",
            ] {
                assert!(
                    !ko_sys.contains(legacy),
                    "unexpected hardcoded artifact `{legacy}`"
                );
            }
        }

        let en_sys = run_case(&[("toggle_output_lang", "1"), ("toggle_pipeline_mode", "1")]);
        assert!(en_sys.contains("Idiomatic Collocation & Anti-Motif-Blending Sanity"));
        assert!(en_sys.contains("incompatible sensory or abstract noun"));
        assert!(en_sys.contains("IDIOMATIC COLLOCATION & SEMANTIC SANITY"));
        assert!(en_sys.contains("not A, it was B"));
        assert!(
            !en_sys
                .chars()
                .any(|c| ('\u{AC00}'..='\u{D7A3}').contains(&c)),
            "EN Leave system messages leaked Hangul"
        );

        let jp_sys = run_case(&[("toggle_output_lang", "2"), ("toggle_pipeline_mode", "2")]);
        assert!(jp_sys.contains("Idiomatic Collocation & Anti-Motif-Blending Sanity"));
        assert!(jp_sys.contains("incompatible sensory or abstract noun"));
        assert!(jp_sys.contains("IDIOMATIC COLLOCATION & SEMANTIC SANITY"));
        assert!(jp_sys.contains("「AではなくBだった」"));
        assert!(
            !jp_sys
                .chars()
                .any(|c| ('\u{AC00}'..='\u{D7A3}').contains(&c)),
            "JP Leave system messages leaked Hangul"
        );

        let no_dialogue = run_case(&[("toggle_sub_dialogue", "0")]);
        assert!(!no_dialogue.contains("Idiomatic Collocation & Anti-Motif-Blending Sanity"));

        let no_polish = run_case(&[("toggle_aide_prose_polish", "0")]);
        assert!(!no_polish.contains("IDIOMATIC KOREAN COLLOCATION & SEMANTIC SANITY"));
    }

    #[test]
    fn leave_preset_r2_forward_schedule_24h_clock_math_i18n() {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../prompt/Leave_RisuAI_Preset.risup");
        let raw_bytes = std::fs::read(&path).expect("Leave_RisuAI_Preset.risup present");
        let decoded = decode_risup_preset(&raw_bytes).expect("decode leave preset");
        let mut preset: PresetData =
            serde_json::from_value(decoded).expect("deserialize leave preset");
        preset.id = LEAVE_PRESET_ID.to_string();

        let snap = PromptSnapshot {
            char_index: Some(0),
            char_name: "Alice".to_string(),
            char_context: Some(CharContext {
                name: "Alice".into(),
                desc: "Neighbor across the hall.".into(),
                persona_name: "Minho".into(),
                persona_prompt: "Friendly neighbor.".into(),
                ..Default::default()
            }),
            ..Default::default()
        };
        let history = vec![ChatHistoryMessage {
            index: Some(0),
            role: "char".into(),
            raw: Some("Alice checked the cake shop sign.".into()),
            chat_id: Some("c0".into()),
            ..Default::default()
        }];

        let run_case = |pairs: &[(&str, &str)]| -> String {
            let mut remote = BTreeMap::new();
            for (k, v) in pairs {
                remote.insert((*k).to_string(), (*v).to_string());
            }
            let msgs = build_direct_prompt_messages(&DirectPromptInput {
                preset: Some(&preset),
                snap: Some(&snap),
                history_messages: &history,
                user_text: "How about a movie before 8 PM?",
                staged_user_chat_id: "u1",
                remote_toggle_values: Some(&remote),
                config_direct_preset_id: LEAVE_PRESET_ID,
                model_name: "deepseek-v4.1-flash:1017-cloud",
                ..Default::default()
            });
            msgs.iter()
                .filter(|m| m.role == "system")
                .map(|m| m.content.as_str())
                .collect::<Vec<_>>()
                .join("\n")
        };

        for mode in ["1", "2"] {
            let ko_sys = run_case(&[("toggle_output_lang", "0"), ("toggle_pipeline_mode", mode)]);
            assert!(ko_sys.contains("Forward Schedule & 24-Hour Clock Arithmetic"));
            assert!(ko_sys.contains("일정·남은 시간 오산"));
            assert!(ko_sys.contains("target(24h) − now(24h)"));
            assert!(ko_sys.contains("target(24h) − NOW(24h)"));
        }

        let en_sys = run_case(&[("toggle_output_lang", "1"), ("toggle_pipeline_mode", "1")]);
        assert!(en_sys.contains("Forward Schedule & 24-Hour Clock Arithmetic"));
        assert!(en_sys.contains("FAIL (schedule math): Miscounting remaining hours"));
        assert!(!en_sys.contains("10:49"));
        assert!(!en_sys.contains("18:30"));
        assert!(
            !en_sys
                .chars()
                .any(|c| ('\u{AC00}'..='\u{D7A3}').contains(&c)),
            "EN Leave system messages leaked Hangul"
        );

        let jp_sys = run_case(&[("toggle_output_lang", "2"), ("toggle_pipeline_mode", "2")]);
        assert!(jp_sys.contains("Forward Schedule & 24-Hour Clock Arithmetic"));
        assert!(jp_sys.contains("予定・残り時間の誤算"));
        assert!(
            !jp_sys
                .chars()
                .any(|c| ('\u{AC00}'..='\u{D7A3}').contains(&c)),
            "JP Leave system messages leaked Hangul"
        );
    }

    #[test]
    fn leave_preset_r2_mounted_continuity_and_rp_no_forced_exit_i18n() {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../prompt/Leave_RisuAI_Preset.risup");
        let raw_bytes = std::fs::read(&path).expect("Leave_RisuAI_Preset.risup present");
        let decoded = decode_risup_preset(&raw_bytes).expect("decode leave preset");
        let mut preset: PresetData =
            serde_json::from_value(decoded).expect("deserialize leave preset");
        preset.id = LEAVE_PRESET_ID.to_string();

        let snap = PromptSnapshot {
            char_index: Some(0),
            char_name: "Alice".to_string(),
            char_context: Some(CharContext {
                name: "Alice".into(),
                desc: "Neighbor across the hall.".into(),
                persona_name: "Minho".into(),
                persona_prompt: "Friendly neighbor.".into(),
                ..Default::default()
            }),
            ..Default::default()
        };
        let history = vec![ChatHistoryMessage {
            index: Some(0),
            role: "char".into(),
            raw: Some("Alice stayed pinned against the floor.".into()),
            chat_id: Some("c0".into()),
            ..Default::default()
        }];

        for lang in ["0", "1", "2"] {
            let mut remote = BTreeMap::new();
            remote.insert("toggle_output_lang".to_string(), lang.to_string());
            remote.insert("toggle_writing_mode".to_string(), "0".to_string());
            remote.insert("toggle_nsfw_mode".to_string(), "3".to_string());
            remote.insert("toggle_bianca_inject".to_string(), "2".to_string());

            let msgs = build_direct_prompt_messages(&DirectPromptInput {
                preset: Some(&preset),
                snap: Some(&snap),
                history_messages: &history,
                user_text: "Touches her chest.",
                staged_user_chat_id: "u1",
                remote_toggle_values: Some(&remote),
                config_direct_preset_id: LEAVE_PRESET_ID,
                model_name: "deepseek-v4.1-flash:1017-cloud",
                ..Default::default()
            });
            let sys = msgs
                .iter()
                .filter(|m| m.role == "system")
                .map(|m| m.content.as_str())
                .collect::<Vec<_>>()
                .join("\n");

            assert!(sys.contains("Zero Possessive/Body-Part Disengagement & No Forced Scene Exit"));
            assert!(sys.contains("Mounted / Pinned Weight Continuity"));
            assert!(sys.contains("NEVER enforce a refusal by unilaterally lifting"));
            assert!(sys.contains("never use possessive body-part phrasing"));
            if lang == "1" || lang == "2" {
                assert!(
                    !sys.chars().any(|c| ('\u{AC00}'..='\u{D7A3}').contains(&c)),
                    "EN/JP Leave RP system messages leaked Hangul for lang={lang}"
                );
            }
        }
    }

    #[test]
    fn leave_preset_r2_biomech_and_disable_guards_bypass() {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../prompt/Leave_RisuAI_Preset.risup");
        let raw_bytes = std::fs::read(&path).expect("Leave_RisuAI_Preset.risup present");
        let decoded = decode_risup_preset(&raw_bytes).expect("decode leave preset");
        let mut preset: PresetData =
            serde_json::from_value(decoded).expect("deserialize leave preset");
        preset.id = LEAVE_PRESET_ID.to_string();

        let snap = PromptSnapshot {
            char_index: Some(0),
            char_name: "Alice".to_string(),
            char_context: Some(CharContext {
                name: "Alice".into(),
                desc: "NEVER invent Minho's dialogue or actions.".into(),
                persona_name: "Minho".into(),
                persona_prompt: "Friendly neighbor.".into(),
                ..Default::default()
            }),
            ..Default::default()
        };
        let repeated_history = vec![
            ChatHistoryMessage {
                index: Some(0),
                role: "char".into(),
                raw: Some(
                    "Alice lowered her gaze. Her breath hitched. She tapped the edge of the desk."
                        .into(),
                ),
                chat_id: Some("c0".into()),
                ..Default::default()
            },
            ChatHistoryMessage {
                index: Some(1),
                role: "user".into(),
                raw: Some("Take off her clothes.".into()),
                chat_id: Some("u0".into()),
                ..Default::default()
            },
            ChatHistoryMessage {
                index: Some(2),
                role: "char".into(),
                raw: Some(
                    "Alice lowered her gaze. Her breath hitched. She tapped the edge of the desk."
                        .into(),
                ),
                chat_id: Some("c1".into()),
                ..Default::default()
            },
        ];

        for lang in ["0", "1", "2"] {
            let mut remote = BTreeMap::new();
            remote.insert("toggle_output_lang".to_string(), lang.to_string());
            remote.insert("toggle_writing_mode".to_string(), "0".to_string());

            let msgs = build_direct_prompt_messages(&DirectPromptInput {
                preset: Some(&preset),
                snap: Some(&snap),
                history_messages: &repeated_history,
                user_text: "Strip her and spread her legs.",
                staged_user_chat_id: "u1",
                remote_toggle_values: Some(&remote),
                config_direct_preset_id: LEAVE_PRESET_ID,
                model_name: "deepseek-v4.1-flash:1017-cloud",
                ..Default::default()
            });
            let sys = msgs
                .iter()
                .filter(|m| m.role == "system")
                .map(|m| m.content.as_str())
                .collect::<Vec<_>>()
                .join("\n");
            assert!(sys.contains("Necessary Biomechanical Prerequisite vs. Auto-Remount"));
            assert!(sys.contains("Biomechanical Repositioning & No Auto-Remount"));
            assert!(sys.contains("never auto-remount"));
            if lang == "1" || lang == "2" {
                assert!(
                    !sys.chars().any(|c| ('\u{AC00}'..='\u{D7A3}').contains(&c)),
                    "EN/JP Leave biomech system messages leaked Hangul for lang={lang}"
                );
            }
        }

        // Novel mode + repetitive history: guards ON vs guards OFF (disable_guards: true)
        let mut novel_remote = BTreeMap::new();
        novel_remote.insert("toggle_writing_mode".to_string(), "1".to_string());

        let guards_on = build_direct_prompt_messages(&DirectPromptInput {
            preset: Some(&preset),
            snap: Some(&snap),
            history_messages: &repeated_history,
            user_text: "Talk to her.",
            staged_user_chat_id: "u2",
            remote_toggle_values: Some(&novel_remote),
            config_direct_preset_id: LEAVE_PRESET_ID,
            disable_guards: false,
            ..Default::default()
        });
        let on_all = guards_on
            .iter()
            .map(|m| m.content.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        assert!(on_all.contains("[Pattern Guard]"));
        assert!(!on_all.contains("NEVER invent Minho's dialogue or actions."));

        let guards_off = build_direct_prompt_messages(&DirectPromptInput {
            preset: Some(&preset),
            snap: Some(&snap),
            history_messages: &repeated_history,
            user_text: "Talk to her.",
            staged_user_chat_id: "u2",
            remote_toggle_values: Some(&novel_remote),
            config_direct_preset_id: LEAVE_PRESET_ID,
            disable_guards: true,
            ..Default::default()
        });
        let off_all = guards_off
            .iter()
            .map(|m| m.content.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        assert!(!off_all.contains("[Pattern Guard]"));
        assert!(off_all.contains("NEVER invent Minho's dialogue or actions."));
    }

    #[test]
    fn leave_preset_r2_love_frame_interleaved_inline_visuals_i18n() {
        let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../prompt/Leave_RisuAI_Preset.risup");
        let raw_bytes = std::fs::read(&path).expect("Leave_RisuAI_Preset.risup present");
        let decoded = decode_risup_preset(&raw_bytes).expect("decode leave preset");
        let mut preset: PresetData =
            serde_json::from_value(decoded).expect("deserialize leave preset");
        preset.id = LEAVE_PRESET_ID.to_string();

        let snap = PromptSnapshot {
            char_index: Some(0),
            char_name: "Alice".to_string(),
            char_context: Some(CharContext {
                name: "Alice".into(),
                desc: "Quiet pianist.".into(),
                persona_name: "Minho".into(),
                persona_prompt: "Friendly neighbor.".into(),
                ..Default::default()
            }),
            ..Default::default()
        };
        let history = vec![ChatHistoryMessage {
            index: Some(0),
            role: "char".into(),
            raw: Some("Alice set down her cup.".into()),
            chat_id: Some("c0".into()),
            ..Default::default()
        }];

        for love_frame in ["1", "2"] {
            for lang in ["0", "1", "2"] {
                let mut remote = BTreeMap::new();
                remote.insert("toggle_output_lang".to_string(), lang.to_string());
                remote.insert(
                    "toggle_bianca_love_frame".to_string(),
                    love_frame.to_string(),
                );

                let msgs = build_direct_prompt_messages(&DirectPromptInput {
                    preset: Some(&preset),
                    snap: Some(&snap),
                    history_messages: &history,
                    user_text: "Look at her.",
                    staged_user_chat_id: "u1",
                    remote_toggle_values: Some(&remote),
                    config_direct_preset_id: LEAVE_PRESET_ID,
                    disable_guards: true,
                    ..Default::default()
                });

                let sys = msgs
                    .iter()
                    .filter(|m| m.role == "system")
                    .map(|m| m.content.as_str())
                    .collect::<Vec<_>>()
                    .join("\n");
                let asst_tail = msgs
                    .iter()
                    .filter(|m| m.role == "assistant")
                    .map(|m| m.content.as_str())
                    .collect::<Vec<_>>()
                    .join("\n");

                assert!(
                    sys.contains(
                        "never hold back and drop only a single visual directive at the very end"
                    ),
                    "missing 08-C inline visual reminder for love_frame={love_frame} lang={lang}"
                );
                assert!(
                    sys.contains("Weave any card-defined inline visual/asset directives between story paragraphs"),
                    "missing working-posture inline visual reminder for love_frame={love_frame} lang={lang}"
                );
                assert!(
                    sys.contains("beats & inline visual placements (when card-defined)."),
                    "missing SHADOW PLAN inline visual check for love_frame={love_frame} lang={lang}"
                );
                assert!(
                    sys.contains("weave 2–3 varied visual beats"),
                    "missing STEP 1 / INLINE VISUAL multi-beat rule for love_frame={love_frame} lang={lang}"
                );

                if love_frame == "2" {
                    assert!(
                        asst_tail.contains("Prose with interleaved inline visuals ->"),
                        "missing 09-P interleaved visual order for lang={lang}"
                    );
                    assert!(
                        asst_tail.contains("rather than saving a single tag for the very end"),
                        "missing 09-P anti-trailing-tag clause for lang={lang}"
                    );
                }

                if lang == "1" || lang == "2" {
                    let all_preset = format!("{sys}\n{asst_tail}");
                    assert!(
                        !all_preset.chars().any(|c| ('\u{AC00}'..='\u{D7A3}').contains(&c)),
                        "EN/JP Love Frame preset leaked Hangul for love_frame={love_frame} lang={lang}"
                    );
                }
            }
        }
    }
}
