// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt

use risumote_core::config::ModelProfile;
use risumote_core::util::val_f64;
use serde_json::{json, Value};

const FALLBACK_CONTINUE_PROMPT: &str = "Continue.";
const FALLBACK_START_PROMPT: &str = "[Start]";

pub fn apply_prompt_override(messages: &[Value], profile: &ModelProfile) -> Vec<Value> {
    let mut list: Vec<Value> = messages.to_vec();
    let mode = if profile.override_mode.is_empty() {
        "off"
    } else {
        profile.override_mode.as_str()
    };
    let text = profile.system_override.trim();
    if mode == "off" || text.is_empty() {
        return list;
    }

    match mode {
        "replace" => {
            let mut out = vec![json!({ "role": "system", "content": text })];
            out.extend(
                list.into_iter()
                    .filter(|m| m.get("role").and_then(|v| v.as_str()) != Some("system")),
            );
            out
        }
        "prepend" => {
            let mut out = vec![json!({ "role": "system", "content": text })];
            out.extend(list);
            out
        }
        "append" => {
            if let Some(sys) = list
                .iter_mut()
                .find(|m| m.get("role").and_then(|v| v.as_str()) == Some("system"))
            {
                let cur = sys
                    .get("content")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                if let Some(obj) = sys.as_object_mut() {
                    obj.insert("content".to_string(), json!(format!("{cur}\n\n{text}")));
                }
                return list;
            }
            let mut out = vec![json!({ "role": "system", "content": text })];
            out.extend(list);
            out
        }
        _ => list,
    }
}

pub fn parse_optional_number(v: Option<&Value>) -> Option<f64> {
    v.and_then(val_f64)
}

pub fn normalize_message_text(content: Option<&Value>) -> String {
    match content {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(s)) => s.clone(),
        Some(Value::Array(arr)) => arr
            .iter()
            .filter_map(|part| {
                if let Some(s) = part.as_str() {
                    if s.is_empty() {
                        None
                    } else {
                        Some(s.to_string())
                    }
                } else {
                    part.get("text")
                        .and_then(|v| v.as_str())
                        .filter(|s| !s.is_empty())
                        .map(str::to_string)
                }
            })
            .collect::<Vec<_>>()
            .join("\n"),
        Some(other) => other.to_string(),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SysBlock {
    pub text: String,
    pub cache_point: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NormalizedTurn {
    pub role: String,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NormalizedTurnMessages {
    pub sys_parts: Vec<String>,
    pub sys_blocks: Vec<SysBlock>,
    pub turns: Vec<NormalizedTurn>,
    pub turn_cache_points: Vec<bool>,
}

pub fn normalize_turn_messages(
    messages: &[Value],
    assistant_role: &str,
    ensure_user_first: bool,
) -> NormalizedTurnMessages {
    let mut sys_parts: Vec<String> = Vec::new();
    let mut sys_blocks: Vec<SysBlock> = Vec::new();
    let mut turns: Vec<NormalizedTurn> = Vec::new();
    let mut turn_cache_points: Vec<bool> = Vec::new();

    let last_non_sys_idx = messages
        .iter()
        .rposition(|m| m.get("role").and_then(|v| v.as_str()) != Some("system"));

    let trailing_sys_after_anchor = if let Some(anchor_idx) = last_non_sys_idx {
        let has_user_before = messages[..anchor_idx]
            .iter()
            .any(|m| m.get("role").and_then(|v| v.as_str()) == Some("user"));
        let is_assistant_anchor =
            messages[anchor_idx].get("role").and_then(|v| v.as_str()) == Some("assistant");
        let has_non_empty_trailing_sys = messages[anchor_idx + 1..].iter().any(|m| {
            m.get("role").and_then(|v| v.as_str()) == Some("system")
                && !normalize_message_text(m.get("content")).trim().is_empty()
        });
        is_assistant_anchor && has_user_before && has_non_empty_trailing_sys
    } else {
        false
    };

    for (mi, m) in messages.iter().enumerate() {
        let role_raw = m.get("role").and_then(|v| v.as_str()).unwrap_or("");
        let txt = normalize_message_text(m.get("content"));
        let cp = m
            .get("_cachePoint")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let hoist_system =
            role_raw == "system" && !(trailing_sys_after_anchor && Some(mi) > last_non_sys_idx);
        if hoist_system {
            if !txt.is_empty() {
                sys_parts.push(txt.clone());
                sys_blocks.push(SysBlock {
                    text: txt,
                    cache_point: cp,
                });
            } else if cp {
                if let Some(last) = sys_blocks.last_mut() {
                    last.cache_point = true;
                }
            }
            continue;
        }
        if role_raw == "system" && txt.trim().is_empty() {
            continue;
        }
        let role = if role_raw == "assistant" {
            assistant_role
        } else {
            "user"
        };
        if let Some(last) = turns.last_mut() {
            if last.role == role {
                if !txt.is_empty() {
                    if last.text.is_empty() {
                        last.text = txt;
                    } else {
                        last.text.push_str("\n\n");
                        last.text.push_str(&txt);
                    }
                }
                if cp {
                    if let Some(last_cp) = turn_cache_points.last_mut() {
                        *last_cp = true;
                    }
                }
                continue;
            }
        }
        turns.push(NormalizedTurn {
            role: role.to_string(),
            text: txt,
        });
        turn_cache_points.push(cp);
    }

    if ensure_user_first {
        if turns.is_empty() {
            turns.push(NormalizedTurn {
                role: "user".to_string(),
                text: FALLBACK_CONTINUE_PROMPT.to_string(),
            });
            turn_cache_points.push(false);
        } else if turns[0].role != "user" {
            turns.insert(
                0,
                NormalizedTurn {
                    role: "user".to_string(),
                    text: FALLBACK_START_PROMPT.to_string(),
                },
            );
            turn_cache_points.insert(0, false);
        }
    } else if turns.is_empty() {
        turns.push(NormalizedTurn {
            role: "user".to_string(),
            text: FALLBACK_CONTINUE_PROMPT.to_string(),
        });
        turn_cache_points.push(false);
    }

    NormalizedTurnMessages {
        sys_parts,
        sys_blocks,
        turns,
        turn_cache_points,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TurnStats {
    pub completed_turns: usize,
    pub pending_turn: usize,
    pub turn_by_index: Vec<usize>,
}

fn strip_html_tags_has_content(html: &str) -> bool {
    let mut in_tag = false;
    let mut buf = String::new();
    let lower = html.to_ascii_lowercase();
    if lower.contains("<img") {
        return true;
    }
    for ch in html.chars() {
        match ch {
            '<' => {
                in_tag = true;
                buf.push(' ');
            }
            '>' => in_tag = false,
            _ if !in_tag => buf.push(ch),
            _ => {}
        }
    }
    !buf.trim().is_empty()
}

pub fn compute_ua_turn_stats(messages: &[Value]) -> TurnStats {
    let mut completed = 0usize;
    let mut has_pending_user = false;
    let mut has_assistant_in_pair = false;
    let mut active_turn_num = 0usize;
    let mut turn_by_index = vec![0usize; messages.len()];

    for (i, m) in messages.iter().enumerate() {
        let Some(obj) = m.as_object() else {
            continue;
        };
        if obj.get("disabled").and_then(|v| v.as_bool()) == Some(true)
            || obj.get("isComment").and_then(|v| v.as_bool()) == Some(true)
            || obj.get("isFirstMessage").and_then(|v| v.as_bool()) == Some(true)
        {
            continue;
        }
        let raw_body = obj
            .get("data")
            .or_else(|| obj.get("raw"))
            .or_else(|| obj.get("content"))
            .or_else(|| obj.get("text"))
            .and_then(|v| v.as_str())
            .unwrap_or("");
        let mut has_body = !raw_body.trim().is_empty();
        if !has_body {
            if let Some(html) = obj.get("html").and_then(|v| v.as_str()) {
                has_body = strip_html_tags_has_content(html);
            }
        }
        if !has_body {
            continue;
        }
        let role_raw = obj
            .get("role")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        if role_raw == "user" {
            if !has_pending_user {
                active_turn_num = completed + 1;
                has_pending_user = true;
                has_assistant_in_pair = false;
            } else if has_assistant_in_pair {
                completed += 1;
                active_turn_num = completed + 1;
                has_pending_user = true;
                has_assistant_in_pair = false;
            }
            turn_by_index[i] = active_turn_num;
        } else if matches!(role_raw.as_str(), "char" | "assistant" | "bot" | "model") {
            if !has_pending_user {
                turn_by_index[i] = 0;
            } else {
                has_assistant_in_pair = true;
                turn_by_index[i] = active_turn_num;
            }
        }
    }

    if has_pending_user && has_assistant_in_pair {
        completed += 1;
    }

    TurnStats {
        completed_turns: completed,
        pending_turn: if has_pending_user && !has_assistant_in_pair {
            active_turn_num
        } else {
            0
        },
        turn_by_index,
    }
}
