// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! Message normalization, prompt override, turn stats, and usage mapping.

use risumote_core::config::ModelProfile;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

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
    let val = v?;
    match val {
        Value::Null => None,
        Value::Number(n) => n.as_f64().filter(|f| f.is_finite()),
        Value::String(s) => {
            let trimmed = s.trim();
            if trimmed.is_empty() {
                return None;
            }
            trimmed.parse::<f64>().ok().filter(|f| f.is_finite())
        }
        _ => None,
    }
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
                text: "Continue.".to_string(),
            });
            turn_cache_points.push(false);
        } else if turns[0].role != "user" {
            turns.insert(
                0,
                NormalizedTurn {
                    role: "user".to_string(),
                    text: "[Start]".to_string(),
                },
            );
            turn_cache_points.insert(0, false);
        }
    } else if turns.is_empty() {
        turns.push(NormalizedTurn {
            role: "user".to_string(),
            text: "Continue.".to_string(),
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

fn merge_nested_object(
    merged: &mut Map<String, Value>,
    prev: &Map<String, Value>,
    inc: &Map<String, Value>,
    key: &str,
) {
    let prev_sub = prev.get(key).and_then(|v| v.as_object());
    let inc_sub = inc.get(key).and_then(|v| v.as_object());
    if prev_sub.is_some() || inc_sub.is_some() {
        let mut out = Map::new();
        if let Some(p) = prev_sub {
            for (k, v) in p {
                out.insert(k.clone(), v.clone());
            }
        }
        if let Some(i) = inc_sub {
            for (k, v) in i {
                out.insert(k.clone(), v.clone());
            }
        }
        merged.insert(key.to_string(), Value::Object(out));
    }
}

pub fn merge_stream_usage(prev: Option<&Value>, incoming: Option<&Value>) -> Option<Value> {
    let Some(inc_obj) = incoming.and_then(|v| v.as_object()) else {
        return prev.cloned();
    };
    let Some(prev_obj) = prev.and_then(|v| v.as_object()) else {
        return Some(Value::Object(inc_obj.clone()));
    };

    let mut merged = prev_obj.clone();
    for (k, v) in inc_obj {
        merged.insert(k.clone(), v.clone());
    }
    for sub in [
        "prompt_tokens_details",
        "input_tokens_details",
        "completion_tokens_details",
        "output_tokens_details",
    ] {
        merge_nested_object(&mut merged, prev_obj, inc_obj, sub);
    }

    for k in [
        "prompt_tokens",
        "completion_tokens",
        "total_tokens",
        "input_tokens",
        "output_tokens",
        "cache_read_input_tokens",
        "cache_creation_input_tokens",
        "prompt_cache_hit_tokens",
        "prompt_cache_miss_tokens",
        "promptTokenCount",
        "candidatesTokenCount",
        "cachedContentTokenCount",
        "totalTokenCount",
        "thoughtsTokenCount",
    ] {
        let pv = prev_obj.get(k).and_then(|v| v.as_u64()).unwrap_or(0);
        let iv = inc_obj.get(k).and_then(|v| v.as_u64()).unwrap_or(0);
        if pv > 0 && iv == 0 && k != "output_tokens" && k != "completion_tokens" {
            merged.insert(k.to_string(), json!(pv));
        }
    }

    Some(Value::Object(merged))
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct OpenAiUsage {
    pub prompt_tokens: u64,
    pub completion_tokens: u64,
    pub total_tokens: u64,
    pub cached_tokens: u64,
    pub cache_creation_tokens: u64,
    pub reasoning_tokens: u64,
    pub cache_reported: bool,
}

fn num_u64(v: Option<&Value>) -> u64 {
    match v {
        Some(Value::Number(n)) => n
            .as_u64()
            .or_else(|| n.as_f64().map(|f| f.max(0.0) as u64))
            .unwrap_or(0),
        _ => 0,
    }
}

pub fn map_usage_to_openai(usage: Option<&Value>) -> OpenAiUsage {
    let Some(u) = usage.and_then(|v| v.as_object()) else {
        return OpenAiUsage::default();
    };
    if u.get("prompt_tokens").is_some_and(|v| v.is_number())
        || u.get("completion_tokens").is_some_and(|v| v.is_number())
    {
        let ds_hit = num_u64(u.get("prompt_cache_hit_tokens"));
        let ds_miss = num_u64(u.get("prompt_cache_miss_tokens"));
        let p_det = u.get("prompt_tokens_details").and_then(|v| v.as_object());
        let i_det = u.get("input_tokens_details").and_then(|v| v.as_object());
        let c_det = u
            .get("completion_tokens_details")
            .and_then(|v| v.as_object());

        let cached = p_det
            .and_then(|d| d.get("cached_tokens"))
            .or_else(|| i_det.and_then(|d| d.get("cached_tokens")))
            .or_else(|| u.get("cache_read_input_tokens"))
            .map(|v| num_u64(Some(v)))
            .unwrap_or(ds_hit);

        let cache_write = p_det
            .and_then(|d| {
                d.get("cache_write_tokens")
                    .or_else(|| d.get("cached_creation_tokens"))
            })
            .or_else(|| u.get("cache_creation_input_tokens"))
            .map(|v| num_u64(Some(v)))
            .unwrap_or(0);

        let reasoning = num_u64(c_det.and_then(|d| d.get("reasoning_tokens")));
        let prompt = {
            let p = num_u64(u.get("prompt_tokens"));
            if p > 0 {
                p
            } else {
                ds_hit + ds_miss
            }
        };
        let completion = num_u64(u.get("completion_tokens"));
        let total = {
            let t = num_u64(u.get("total_tokens"));
            if t > 0 {
                t
            } else {
                prompt + completion
            }
        };
        let cache_reported = p_det.is_some_and(|d| d.contains_key("cached_tokens"))
            || i_det.is_some_and(|d| d.contains_key("cached_tokens"))
            || u.contains_key("prompt_cache_hit_tokens")
            || u.contains_key("cache_read_input_tokens");
        return OpenAiUsage {
            prompt_tokens: prompt,
            completion_tokens: completion,
            total_tokens: total,
            cached_tokens: cached,
            cache_creation_tokens: cache_write,
            reasoning_tokens: reasoning,
            cache_reported,
        };
    }

    if u.get("input_tokens").is_some_and(|v| v.is_number())
        || u.get("output_tokens").is_some_and(|v| v.is_number())
    {
        let i_det = u.get("input_tokens_details").and_then(|v| v.as_object());
        let o_det = u.get("output_tokens_details").and_then(|v| v.as_object());
        let base_input = num_u64(u.get("input_tokens"));
        let cached = u
            .get("cache_read_input_tokens")
            .or_else(|| i_det.and_then(|d| d.get("cached_tokens")))
            .map(|v| num_u64(Some(v)))
            .unwrap_or(0);
        let cache_write = num_u64(u.get("cache_creation_input_tokens"));
        let is_anthropic = u.contains_key("cache_read_input_tokens")
            || u.contains_key("cache_creation_input_tokens");
        let prompt = if is_anthropic {
            base_input + cached + cache_write
        } else {
            base_input
        };
        let completion = num_u64(u.get("output_tokens"));
        let reasoning = num_u64(o_det.and_then(|d| d.get("reasoning_tokens")));
        let cache_reported = is_anthropic || i_det.is_some_and(|d| d.contains_key("cached_tokens"));
        return OpenAiUsage {
            prompt_tokens: prompt,
            completion_tokens: completion,
            total_tokens: prompt + completion,
            cached_tokens: cached,
            cache_creation_tokens: cache_write,
            reasoning_tokens: reasoning,
            cache_reported,
        };
    }

    if u.get("promptTokenCount").is_some_and(|v| v.is_number())
        || u.get("candidatesTokenCount").is_some_and(|v| v.is_number())
    {
        let prompt = num_u64(u.get("promptTokenCount"));
        let completion = num_u64(u.get("candidatesTokenCount"));
        let cached = num_u64(u.get("cachedContentTokenCount"));
        let reasoning = num_u64(u.get("thoughtsTokenCount"));
        let total = {
            let t = num_u64(u.get("totalTokenCount"));
            if t > 0 {
                t
            } else {
                prompt + completion + reasoning
            }
        };
        return OpenAiUsage {
            prompt_tokens: prompt,
            completion_tokens: completion + reasoning,
            total_tokens: total,
            cached_tokens: cached,
            cache_creation_tokens: 0,
            reasoning_tokens: reasoning,
            cache_reported: u.contains_key("cachedContentTokenCount"),
        };
    }

    OpenAiUsage::default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prompt_override_modes() {
        let msgs = vec![
            json!({ "role": "system", "content": "Base" }),
            json!({ "role": "user", "content": "Hi" }),
        ];
        let mut p = ModelProfile {
            override_mode: "append".to_string(),
            system_override: "Extra".to_string(),
            ..Default::default()
        };
        assert_eq!(
            apply_prompt_override(&msgs, &p)[0]["content"],
            "Base\n\nExtra"
        );

        p.override_mode = "replace".to_string();
        p.system_override = "Only".to_string();
        assert_eq!(
            apply_prompt_override(&msgs, &p),
            vec![
                json!({ "role": "system", "content": "Only" }),
                json!({ "role": "user", "content": "Hi" }),
            ]
        );
    }

    #[test]
    fn normalize_turns_anthropic_gemini_and_trailing_sys() {
        let msgs = vec![
            json!({ "role": "system", "content": "Sys" }),
            json!({ "role": "assistant", "content": "First" }),
            json!({ "role": "assistant", "content": "Second" }),
            json!({ "role": "user", "content": "U1" }),
            json!({ "role": "user", "content": "U2" }),
        ];
        let norm_a = normalize_turn_messages(&msgs, "assistant", true);
        assert_eq!(norm_a.sys_parts, vec!["Sys"]);
        assert_eq!(
            norm_a.turns,
            vec![
                NormalizedTurn {
                    role: "user".into(),
                    text: "[Start]".into()
                },
                NormalizedTurn {
                    role: "assistant".into(),
                    text: "First\n\nSecond".into()
                },
                NormalizedTurn {
                    role: "user".into(),
                    text: "U1\n\nU2".into()
                },
            ]
        );

        let anchor_msgs = vec![
            json!({ "role": "system", "content": "Top", "_cachePoint": true }),
            json!({ "role": "user", "content": "Hello" }),
            json!({ "role": "assistant", "content": "Anchor" }),
            json!({ "role": "system", "content": "Lock" }),
        ];
        let norm_anchor = normalize_turn_messages(&anchor_msgs, "assistant", true);
        assert_eq!(norm_anchor.sys_parts, vec!["Top"]);
        assert!(norm_anchor.sys_blocks[0].cache_point);
        assert_eq!(norm_anchor.turns.last().unwrap().role, "user");
        assert_eq!(norm_anchor.turns.last().unwrap().text, "Lock");
    }

    #[test]
    fn usage_mapping_variants() {
        let anthropic = json!({
            "input_tokens": 100,
            "cache_read_input_tokens": 800,
            "cache_creation_input_tokens": 100,
            "output_tokens": 50
        });
        let mapped = map_usage_to_openai(Some(&anthropic));
        assert_eq!(mapped.prompt_tokens, 1000);
        assert_eq!(mapped.cached_tokens, 800);
        assert_eq!(mapped.cache_creation_tokens, 100);
        assert_eq!(mapped.completion_tokens, 50);
        assert!(mapped.cache_reported);

        let merged = merge_stream_usage(
            Some(&json!({ "input_tokens": 100, "cache_read_input_tokens": 500 })),
            Some(&json!({ "output_tokens": 42 })),
        )
        .unwrap();
        assert_eq!(merged["input_tokens"], 100);
        assert_eq!(merged["output_tokens"], 42);
    }
}
