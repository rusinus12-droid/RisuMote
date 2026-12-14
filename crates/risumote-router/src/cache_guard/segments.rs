// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt

use std::sync::OnceLock;

use regress::Regex;
use serde_json::{json, Value};

use super::hashing::{cg_estimate_tokens, cg_fnv1a_hex, cg_sample_hash};
use super::pricing::round1;

const SEGMENT_PREVIEW_CHARS: usize = 100;

#[derive(Debug, Clone)]
pub struct RequestSegment {
    pub idx: usize,
    pub role: String,
    pub kind: String,
    pub text: String,
    pub len: usize,
    pub tokens: usize,
    pub hash: String,
    pub exact_hash: String,
    pub preview: String,
    pub has_cache_control: bool,
    pub cache_control_type: String,
}

#[derive(Debug, Clone)]
pub struct ExtractedSegments {
    pub segments: Vec<RequestSegment>,
    pub last_cache_breakpoint_seg_idx: isize,
    pub provider_type: String,
}

fn cg_flatten_content(content: Option<&Value>) -> (String, bool, String) {
    let Some(val) = content else {
        return (String::new(), false, String::new());
    };
    if let Some(s) = val.as_str() {
        return (s.to_string(), false, String::new());
    }
    if let Some(arr) = val.as_array() {
        let mut has_cc = false;
        let mut cc_type = String::new();
        let mut parts = Vec::new();
        for item in arr {
            if let Some(s) = item.as_str() {
                parts.push(s.to_string());
                continue;
            }
            let Some(obj) = item.as_object() else {
                continue;
            };
            if let Some(cc) = obj.get("cache_control").and_then(|v| v.as_object()) {
                has_cc = true;
                cc_type = cc
                    .get("type")
                    .and_then(|v| v.as_str())
                    .unwrap_or("ephemeral")
                    .to_string();
            }
            if let Some(t) = obj.get("text").and_then(|v| v.as_str()) {
                parts.push(t.to_string());
            } else if obj.get("type").and_then(|v| v.as_str()) == Some("text") {
                if let Some(tv) = obj
                    .get("text")
                    .and_then(|v| v.get("value"))
                    .and_then(|v| v.as_str())
                {
                    parts.push(tv.to_string());
                }
            } else if obj.get("type").and_then(|v| v.as_str()) == Some("image_url") {
                parts.push("[image_url]".to_string());
            } else if obj.get("type").and_then(|v| v.as_str()) == Some("input_image")
                || obj.contains_key("inlineData")
            {
                parts.push("[image]".to_string());
            }
        }
        return (parts.join("\n"), has_cc, cc_type);
    }
    if let Some(obj) = val.as_object() {
        let mut has_cc = false;
        let mut cc_type = String::new();
        if let Some(cc) = obj.get("cache_control").and_then(|v| v.as_object()) {
            has_cc = true;
            cc_type = cc
                .get("type")
                .and_then(|v| v.as_str())
                .unwrap_or("ephemeral")
                .to_string();
        }
        if let Some(parts @ Value::Array(_)) = obj.get("parts") {
            let (t, h, ct) = cg_flatten_content(Some(parts));
            return (
                t,
                has_cc || h,
                if cc_type.is_empty() { ct } else { cc_type },
            );
        }
        if let Some(t) = obj.get("text").and_then(|v| v.as_str()) {
            return (t.to_string(), has_cc, cc_type);
        }
        return (val.to_string(), has_cc, cc_type);
    }
    if val.is_null() {
        (String::new(), false, String::new())
    } else {
        (val.to_string(), false, String::new())
    }
}

pub(super) fn cg_is_non_chat_media_request(endpoint: &str, raw_body: Option<&Value>) -> bool {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| {
        Regex::with_flags(
            r"/(?:images/(?:generations|edits|variations)|audio/|embeddings\b|moderations\b|tts\b)",
            "i",
        )
        .expect("valid media endpoint regex")
    });
    if re.find(endpoint).is_some() {
        return true;
    }
    if let Some(obj) = raw_body.and_then(|v| v.as_object()) {
        let has_msgs = obj.get("messages").is_some_and(|v| v.is_array())
            || obj.get("contents").is_some_and(|v| v.is_array());
        if !has_msgs
            && (obj.contains_key("input")
                || obj.contains_key("prompt")
                || obj.contains_key("voice"))
        {
            return true;
        }
    }
    false
}

fn cg_classify_segment_kind(role: &str, saw_chat_turn: bool) -> &'static str {
    let r = role.to_ascii_lowercase();
    if r == "system" || r == "developer" {
        if saw_chat_turn {
            "sys_tail"
        } else {
            "system"
        }
    } else {
        "chat"
    }
}

pub fn cg_extract_request_segments(
    raw_body: Option<&Value>,
    fallback_messages: &[Value],
    provider_type: &str,
) -> ExtractedSegments {
    struct RawItem {
        role: String,
        text: String,
        has_cc: bool,
        cc_type: String,
    }
    let mut raw_items = Vec::new();
    if let Some(body) = raw_body.and_then(|v| v.as_object()) {
        if let Some(sys) = body
            .get("system")
            .filter(|v| !v.is_null() && v.as_str() != Some(""))
        {
            let (text, has_cc, cc_type) = cg_flatten_content(Some(sys));
            if !text.is_empty() {
                raw_items.push(RawItem {
                    role: "system".to_string(),
                    text,
                    has_cc,
                    cc_type,
                });
            }
        } else if let Some(sys_inst) = body.get("systemInstruction").filter(|v| !v.is_null()) {
            let (text, has_cc, cc_type) = cg_flatten_content(Some(sys_inst));
            if !text.is_empty() {
                raw_items.push(RawItem {
                    role: "system".to_string(),
                    text,
                    has_cc,
                    cc_type,
                });
            }
        }

        if let Some(msgs) = body.get("messages").and_then(|v| v.as_array()) {
            for m in msgs {
                let Some(m_obj) = m.as_object() else {
                    continue;
                };
                let (text, has_cc, cc_type) = cg_flatten_content(m_obj.get("content"));
                let msg_cc = m_obj.get("cache_control").and_then(|v| v.as_object());
                let msg_cache_point = m_obj
                    .get("_cachePoint")
                    .or_else(|| m_obj.get("cachePoint"))
                    .and_then(|v| v.as_bool())
                    == Some(true);
                raw_items.push(RawItem {
                    role: m_obj
                        .get("role")
                        .and_then(|v| v.as_str())
                        .unwrap_or("user")
                        .to_ascii_lowercase(),
                    text,
                    has_cc: has_cc || msg_cc.is_some() || msg_cache_point,
                    cc_type: if !cc_type.is_empty() {
                        cc_type
                    } else if let Some(mc) = msg_cc {
                        mc.get("type")
                            .and_then(|v| v.as_str())
                            .unwrap_or("ephemeral")
                            .to_string()
                    } else if msg_cache_point {
                        "cache_point".to_string()
                    } else {
                        String::new()
                    },
                });
            }
        } else if let Some(contents) = body.get("contents").and_then(|v| v.as_array()) {
            for c in contents {
                let Some(c_obj) = c.as_object() else {
                    continue;
                };
                let (text, has_cc, cc_type) =
                    cg_flatten_content(c_obj.get("parts").or_else(|| c_obj.get("content")));
                raw_items.push(RawItem {
                    role: c_obj
                        .get("role")
                        .and_then(|v| v.as_str())
                        .unwrap_or("user")
                        .to_ascii_lowercase(),
                    text,
                    has_cc,
                    cc_type,
                });
            }
        }
    }

    if raw_items.is_empty() {
        for m in fallback_messages {
            let Some(m_obj) = m.as_object() else {
                continue;
            };
            let (text, has_cc, cc_type) = cg_flatten_content(m_obj.get("content"));
            let msg_cc = m_obj.get("cache_control").and_then(|v| v.as_object());
            let msg_cache_point = m_obj
                .get("_cachePoint")
                .or_else(|| m_obj.get("cachePoint"))
                .and_then(|v| v.as_bool())
                == Some(true);
            raw_items.push(RawItem {
                role: m_obj
                    .get("role")
                    .and_then(|v| v.as_str())
                    .unwrap_or("user")
                    .to_ascii_lowercase(),
                text,
                has_cc: has_cc || msg_cc.is_some() || msg_cache_point,
                cc_type: if !cc_type.is_empty() {
                    cc_type
                } else if let Some(mc) = msg_cc {
                    mc.get("type")
                        .and_then(|v| v.as_str())
                        .unwrap_or("ephemeral")
                        .to_string()
                } else if msg_cache_point {
                    "cache_point".to_string()
                } else {
                    String::new()
                },
            });
        }
    }

    let mut saw_chat_turn = false;
    let mut last_bp = -1isize;
    let segments = raw_items
        .into_iter()
        .enumerate()
        .map(|(idx, item)| {
            let kind = cg_classify_segment_kind(&item.role, saw_chat_turn).to_string();
            if kind == "chat" {
                saw_chat_turn = true;
            }
            if item.has_cc {
                last_bp = idx as isize;
            }
            let len = item.text.encode_utf16().count();
            let tokens = cg_estimate_tokens(&item.text);
            let hash = cg_sample_hash(&item.text);
            let exact_hash = cg_fnv1a_hex(&item.text);
            let preview: String = item
                .text
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
                .chars()
                .take(SEGMENT_PREVIEW_CHARS)
                .collect();
            RequestSegment {
                idx,
                role: item.role,
                kind,
                text: item.text,
                len,
                tokens,
                hash,
                exact_hash,
                preview,
                has_cache_control: item.has_cc,
                cache_control_type: item.cc_type,
            }
        })
        .collect();

    ExtractedSegments {
        segments,
        last_cache_breakpoint_seg_idx: last_bp,
        provider_type: if provider_type.is_empty() {
            "openai_compat".to_string()
        } else {
            provider_type.to_string()
        },
    }
}

pub(super) fn build_segment_map(segs: &[RequestSegment], diff_seg_idx: isize) -> Vec<Value> {
    let total_tokens: usize = segs.iter().map(|s| s.tokens.max(1)).sum::<usize>().max(1);
    segs.iter()
        .map(|s| {
            let status = if diff_seg_idx < 0 || (s.idx as isize) < diff_seg_idx {
                "cached"
            } else if (s.idx as isize) == diff_seg_idx {
                "changed"
            } else {
                "after"
            };
            let pct = round1((s.tokens.max(1) as f64 / total_tokens as f64) * 100.0);
            json!({
                "idx": s.idx,
                "role": s.role,
                "kind": s.kind,
                "tokens": s.tokens,
                "pct": pct,
                "status": status,
                "hasCacheControl": s.has_cache_control,
                "preview": s.preview,
            })
        })
        .collect()
}
