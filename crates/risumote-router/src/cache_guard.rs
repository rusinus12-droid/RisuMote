// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! Prompt Cache Guard engine (An-chan logic adapted for RisuMote Remote Proxy).

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::OnceLock;

use regress::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::logs::RequestLogEntry;

#[derive(Debug, Clone, Copy)]
pub struct ModelPricing {
    pub input_per_m: f64,
    pub read_per_m: f64,
    pub write_per_m: f64,
    pub out_per_m: f64,
}

fn pricing_rules() -> &'static [(Regex, ModelPricing)] {
    static RULES: OnceLock<Vec<(Regex, ModelPricing)>> = OnceLock::new();
    RULES.get_or_init(|| {
        let defs = [
            (
                r"claude[-_]?opus[-_.]?4(?:[._-]?[56])",
                5.0,
                0.5,
                6.25,
                25.0,
            ),
            (r"claude[-_]?opus[-_.]?4", 15.0, 1.5, 18.75, 75.0),
            (
                r"claude[-_.]?(?:3[._-]?[57][._-]?)?sonnet|claude[-_]?sonnet[-_.]?4",
                3.0,
                0.3,
                3.75,
                15.0,
            ),
            (r"claude[-_.]?haiku[-_.]?4(?:[._-]?5)?", 1.0, 0.1, 1.25, 5.0),
            (r"claude[-_.]?3[._-]?5[._-]?haiku", 0.8, 0.08, 1.0, 4.0),
            (r"gpt-4\.1-mini", 0.4, 0.1, 0.4, 1.6),
            (r"gpt-4\.1-nano", 0.1, 0.025, 0.1, 0.4),
            (r"gpt-4\.1", 2.0, 0.5, 2.0, 8.0),
            (r"gpt-4o-mini", 0.15, 0.075, 0.15, 0.6),
            (r"gpt-4o", 2.5, 1.25, 2.5, 10.0),
            (r"gpt-5", 1.25, 0.125, 1.25, 10.0),
            (r"\bo[134](?:-mini|-pro)?\b", 2.0, 0.5, 2.0, 8.0),
            (r"gemini[-_.]?2\.0[-_.]?flash", 0.1, 0.025, 0.1, 0.4),
            (r"gemini[-_.]?(?:2\.5|3)[-_.]?flash", 0.3, 0.075, 0.3, 2.5),
            (r"gemini[-_.]?(?:2\.5|3)[-_.]?pro", 1.25, 0.31, 1.25, 10.0),
            (r"deepseek", 0.27, 0.07, 0.27, 1.1),
        ];
        defs.into_iter()
            .map(|(pat, i, r, w, o)| {
                let re = Regex::with_flags(pat, "i").expect("valid pricing regex");
                (
                    re,
                    ModelPricing {
                        input_per_m: i,
                        read_per_m: r,
                        write_per_m: w,
                        out_per_m: o,
                    },
                )
            })
            .collect()
    })
}

pub fn cg_get_pricing_for_model(model: &str) -> Option<ModelPricing> {
    if model.is_empty() {
        return None;
    }
    pricing_rules()
        .iter()
        .find(|(re, _)| re.find(model).is_some())
        .map(|(_, p)| *p)
}

pub fn cg_fnv1a_hex(input: &str) -> String {
    let mut h: u32 = 0x811c_9dc5;
    for unit in input.encode_utf16() {
        h ^= u32::from(unit);
        h = h.wrapping_mul(0x0100_0193);
    }
    format!("{h:08x}")
}

pub fn cg_sample_hash(input: &str) -> String {
    if input.is_empty() {
        return "00000000".to_string();
    }
    let units: Vec<u16> = input.encode_utf16().collect();
    if units.len() <= 2048 {
        return cg_fnv1a_hex(input);
    }
    let mid = units.len() / 2;
    let head = String::from_utf16_lossy(&units[..512]);
    let middle = String::from_utf16_lossy(&units[mid - 256..mid + 256]);
    let tail = String::from_utf16_lossy(&units[units.len() - 512..]);
    let sample = format!("{head}|{middle}|{tail}|{}", units.len());
    cg_fnv1a_hex(&sample)
}

pub fn cg_estimate_tokens(text: &str) -> usize {
    if text.is_empty() {
        return 0;
    }
    let mut total = 0usize;
    let mut non_ascii = 0usize;
    for unit in text.encode_utf16() {
        total += 1;
        if unit > 127 {
            non_ascii += 1;
        }
    }
    let ascii = total - non_ascii;
    ((ascii as f64 / 3.8 + non_ascii as f64 / 1.4).ceil() as usize).max(1)
}

pub fn cg_get_min_cache_tokens_for_model(model: &str) -> u64 {
    let m = model.to_ascii_lowercase();
    if m.is_empty() {
        return 1024;
    }
    if m.contains("deepseek") {
        return 64;
    }
    if m.contains("gemini-1.5") {
        return 32768;
    }
    if m.contains("gemini") {
        return 1024;
    }
    if m.contains("haiku") {
        return 2048;
    }
    1024
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TurnCost {
    pub total_usd: f64,
    pub cache_savings_usd: f64,
    pub write_overhead_usd: f64,
}

fn round6(v: f64) -> f64 {
    (v * 1e6).round() / 1e6
}

fn round1(v: f64) -> f64 {
    (v * 10.0).round() / 10.0
}

pub fn cg_estimate_turn_cost(
    model: &str,
    prompt_tokens: u64,
    completion_tokens: u64,
    cached_tokens: u64,
    cache_creation_tokens: u64,
) -> Option<TurnCost> {
    let pricing = cg_get_pricing_for_model(model)?;
    let cached = cached_tokens.min(prompt_tokens);
    let uncached_input = prompt_tokens
        .saturating_sub(cached)
        .saturating_sub(cache_creation_tokens);
    let input_cost = (uncached_input as f64 / 1e6) * pricing.input_per_m
        + (cached as f64 / 1e6) * pricing.read_per_m
        + (cache_creation_tokens as f64 / 1e6) * pricing.write_per_m;
    let output_cost = (completion_tokens as f64 / 1e6) * pricing.out_per_m;
    let cache_savings_usd =
        (cached as f64 / 1e6) * (pricing.input_per_m - pricing.read_per_m).max(0.0);
    let write_overhead_usd =
        (cache_creation_tokens as f64 / 1e6) * (pricing.write_per_m - pricing.input_per_m).max(0.0);
    Some(TurnCost {
        total_usd: round6(input_cost + output_cost),
        cache_savings_usd: round6(cache_savings_usd),
        write_overhead_usd: round6(write_overhead_usd),
    })
}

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

fn cg_is_non_chat_media_request(endpoint: &str, raw_body: Option<&Value>) -> bool {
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
                raw_items.push(RawItem {
                    role: m_obj
                        .get("role")
                        .and_then(|v| v.as_str())
                        .unwrap_or("user")
                        .to_ascii_lowercase(),
                    text,
                    has_cc: has_cc || msg_cc.is_some(),
                    cc_type: if !cc_type.is_empty() {
                        cc_type
                    } else if let Some(mc) = msg_cc {
                        mc.get("type")
                            .and_then(|v| v.as_str())
                            .unwrap_or("ephemeral")
                            .to_string()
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
            raw_items.push(RawItem {
                role: m_obj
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
                .take(100)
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

pub fn detect_remote_prompt_main_narrative(segments: &[RequestSegment]) -> (bool, String) {
    let sys_combined: String = segments
        .iter()
        .filter(|s| s.kind == "system" || s.kind == "sys_tail")
        .map(|s| s.text.as_str())
        .collect::<Vec<_>>()
        .join("\n\n");
    if sys_combined.is_empty() {
        return (false, String::new());
    }
    static LEAVE_RE: OnceLock<Regex> = OnceLock::new();
    let leave_re = LEAVE_RE.get_or_init(|| {
        Regex::with_flags(
            r"\[LEAVE ENGINE\b|\[LEAVE WRITING MODE\b|\[LEAVE FINAL EXECUTION CHECK\b|\[LEAVE CORE AIDE\b|\[LEAVE\s*[×x]\s*GRADIA|\[LEAVE OOC COMMITMENT LOCK",
            "i",
        )
        .expect("valid leave regex")
    });
    if leave_re.find(&sys_combined).is_some() {
        return (true, "Leave — Wandering Librarian Engine".to_string());
    }
    (false, String::new())
}

#[derive(Debug, Clone)]
pub struct RequestClassification {
    pub eligible: bool,
    pub is_remote_prompt: bool,
    pub main_narrative_kind: String,
    pub detected_preset_name: String,
    pub excluded_reason: String,
    pub excluded_label: String,
}

pub struct DetectAuxInput<'a> {
    pub source: &'a str,
    pub endpoint: &'a str,
    pub ok: bool,
    pub status: u16,
    pub raw_body: Option<&'a Value>,
    pub segments: &'a [RequestSegment],
    pub remote_prompt: bool,
    pub preset_name: &'a str,
}

pub fn detect_auxiliary_or_sub_request(input: DetectAuxInput<'_>) -> RequestClassification {
    let DetectAuxInput {
        source,
        endpoint,
        ok,
        status,
        raw_body,
        segments,
        remote_prompt,
        preset_name,
    } = input;
    let excluded = |reason: &str, label: &str| RequestClassification {
        eligible: false,
        is_remote_prompt: false,
        main_narrative_kind: String::new(),
        detected_preset_name: String::new(),
        excluded_reason: reason.to_string(),
        excluded_label: label.to_string(),
    };

    if source != "proxy" && source != "direct_chat" && source != "direct_reroll" {
        return if source == "translate" {
            excluded("translate", "번역 요청")
        } else {
            excluded(
                "non_narrative_source",
                &format!(
                    "비서사 출처 ({})",
                    if source.is_empty() { "llm" } else { source }
                ),
            )
        };
    }
    if !ok || (status > 0 && !(200..300).contains(&status)) {
        return excluded("http_error", "오류 응답 (집계 제외)");
    }
    if cg_is_non_chat_media_request(endpoint, raw_body) {
        return excluded("non_chat_media", "미디어/임베딩 요청");
    }
    if segments.is_empty() {
        return excluded("empty_messages", "빈 프롬프트");
    }

    let (rm_matched, rm_name) = detect_remote_prompt_main_narrative(segments);
    if source == "direct_chat" || source == "direct_reroll" {
        let is_rp = remote_prompt || rm_matched;
        return RequestClassification {
            eligible: true,
            is_remote_prompt: is_rp,
            main_narrative_kind: if is_rp {
                "remote_prompt".to_string()
            } else {
                "direct_chat".to_string()
            },
            detected_preset_name: if !preset_name.is_empty() {
                preset_name.to_string()
            } else {
                rm_name
            },
            excluded_reason: String::new(),
            excluded_label: String::new(),
        };
    }

    if source == "proxy" && rm_matched {
        return RequestClassification {
            eligible: true,
            is_remote_prompt: true,
            main_narrative_kind: "remote_prompt_proxy".to_string(),
            detected_preset_name: rm_name,
            excluded_reason: String::new(),
            excluded_label: String::new(),
        };
    }

    let sys_segs: Vec<&RequestSegment> = segments.iter().filter(|s| s.kind == "system").collect();
    let chat_segs: Vec<&RequestSegment> = segments.iter().filter(|s| s.kind == "chat").collect();
    let sys_probe: String = sys_segs
        .iter()
        .map(|s| s.text.chars().take(3500).collect::<String>())
        .collect::<Vec<_>>()
        .join("\n");
    let short_turn_probe: String = segments
        .iter()
        .map(|s| {
            let cap = if chat_segs.len() <= 2 { 2500 } else { 400 };
            s.text.chars().take(cap).collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n");
    let probe_text = format!("{sys_probe}\n{short_turn_probe}");

    static AUX_DIR_RE: OnceLock<Regex> = OnceLock::new();
    static HAYAKU_RE: OnceLock<Regex> = OnceLock::new();
    static SUMM_SYS_RE: OnceLock<Regex> = OnceLock::new();
    static SUMM_BODY_RE: OnceLock<Regex> = OnceLock::new();
    static FLASH_RE: OnceLock<Regex> = OnceLock::new();
    static FLASH_BODY_RE: OnceLock<Regex> = OnceLock::new();
    static ARAYA_RE: OnceLock<Regex> = OnceLock::new();
    static TRANS_RE: OnceLock<Regex> = OnceLock::new();
    static PLUGIN_AUX_RE: OnceLock<Regex> = OnceLock::new();

    let aux_dir_re = AUX_DIR_RE.get_or_init(|| {
        Regex::with_flags(r"^(?:\s|[\r\n])*(?:\[?\s*hayaku\b|<hayaku\b|##\s*hayaku|FLASHBACK\s*Memory|\[?\s*flashback\b|<flashback\b|You are a (?:precise|macro) narrative memory archivist|\[LBDATA|<lb-|\[StatusPanel\]|AssetMaid)", "i").unwrap()
    });
    let starts_with_aux = aux_dir_re.find(&sys_probe).is_some();
    let looks_multi_turn = chat_segs.len() >= 4 && !starts_with_aux;

    if !looks_multi_turn {
        let hayaku_re = HAYAKU_RE.get_or_init(|| {
            Regex::with_flags(r"\[?\s*hayaku\b|<hayaku\b|##\s*hayaku|hayaku_|하야쿠|서사\s*요약|\[?\s*hypamemory|HypaV[23]|\[?\s*supamemory|장기\s*기억\s*요약", "i").unwrap()
        });
        let summ_sys_re = SUMM_SYS_RE.get_or_init(|| {
            Regex::with_flags(r"^(?:\s|[\r\n])*(?:you are (?:a|an) )?(?:helpful )?(?:ai |assistant )?(?:that |whose job is to )?summariz", "im").unwrap()
        });
        let summ_body_re = SUMM_BODY_RE.get_or_init(|| {
            Regex::with_flags(r"(?:summarize the following (?:conversation|chat|story|roleplay|events|messages)|write a concise summary of (?:the )?(?:story|conversation|roleplay)|다음\s*(?:대화|서사|내용)(?:을|를)\s*요약)", "i").unwrap()
        });
        if hayaku_re.find(&probe_text).is_some()
            || (chat_segs.len() <= 3
                && (summ_sys_re.find(&sys_probe).is_some()
                    || summ_body_re.find(&short_turn_probe).is_some()))
        {
            return excluded("hayaku", "하야쿠 / 요약 보조 요청");
        }

        let flash_re = FLASH_RE.get_or_init(|| {
            Regex::with_flags(r"FLASHBACK\s*Memory|flashback_memory|\[?\s*flashback\b|<flashback\b|##\s*flashback|플래시백|회상\s*메모리", "i").unwrap()
        });
        let flash_body_re = FLASH_BODY_RE.get_or_init(|| {
            Regex::with_flags(r"(?:extract relevant memor|select relevant (?:past )?memor|retrieve relevant memor|memory retrieval|기억\s*검색|회상\s*추출)", "i").unwrap()
        });
        if flash_re.find(&probe_text).is_some()
            || (chat_segs.len() <= 3 && flash_body_re.find(&short_turn_probe).is_some())
        {
            return excluded("flashback", "플래시백 / 기억 검색 요청");
        }

        let araya_re = ARAYA_RE.get_or_init(|| {
            Regex::with_flags(r"(?:You are a (?:precise|macro) narrative memory archivist|consolidating a multi-turn episode into ONE concise episode memory|\[PREVIOUS SCENE ANCHOR\]|\[EPISODE LOG\]|\[TURN SPAN:\s*T\d+~T\d+)", "i").unwrap()
        });
        if araya_re.find(&probe_text).is_some() {
            return excluded("araya", "아라야 기억 분석/재요약 요청");
        }

        let trans_re = TRANS_RE.get_or_init(|| {
            Regex::with_flags(r"(?:<translate_request|\[translation\]|translation_only|translate the following (?:text|dialogue|passage) (?:to|into)|다음\s*(?:문장|텍스트)(?:을|를)\s*(?:한국어|영어|일본어)로\s*번역)", "i").unwrap()
        });
        if chat_segs.len() <= 2 && trans_re.find(&short_turn_probe).is_some() {
            return excluded("translator_prompt", "번역 보조 요청");
        }

        let plugin_aux_re = PLUGIN_AUX_RE.get_or_init(|| {
            Regex::with_flags(r"(?:\[LBDATA|<lb-|StatusPanel|\[StatusPanel\]|AssetMaid|asset\s*maid|hanurai|generate\s+(?:an?\s+)?(?:image\s+generation|danbooru|stable\s*diffusion|novelai)\s+prompt|삽화\s*프롬프트\s*생성|상태창\s*업데이트)", "i").unwrap()
        });
        if plugin_aux_re.find(&probe_text).is_some() {
            return excluded("plugin_aux", "플러그인/모듈 보조 요청");
        }
    }

    RequestClassification {
        eligible: true,
        is_remote_prompt: false,
        main_narrative_kind: "proxy_narrative".to_string(),
        detected_preset_name: String::new(),
        excluded_reason: String::new(),
        excluded_label: String::new(),
    }
}

fn utf16_slice(s: &str, start: usize, len: usize) -> String {
    let units: Vec<u16> = s.encode_utf16().collect();
    if start >= units.len() {
        return String::new();
    }
    let end = (start + len).min(units.len());
    String::from_utf16_lossy(&units[start..end])
}

fn utf16_suffix(s: &str, len: usize) -> String {
    let units: Vec<u16> = s.encode_utf16().collect();
    let start = units.len().saturating_sub(len);
    String::from_utf16_lossy(&units[start..])
}

#[derive(Debug, Clone)]
pub struct LaneSignature {
    pub namespace: String,
    pub chat_scope_key: String,
    pub char_name: String,
    pub is_remote_prompt: bool,
    pub preset_name: String,
    pub main_narrative_kind: String,
    pub system_hash: String,
    pub sys_head_hash: String,
    pub sys_mid_hash: String,
    pub sys_tail_hash: String,
    pub sys_anchor_512: String,
    pub sys_anchor_2048: String,
    pub conv_seg_hashes: Vec<String>,
    pub substantial_conv_hashes: Vec<String>,
    pub sys_preview: String,
}

pub fn build_lane_signature(
    entry: &RequestLogEntry,
    seg_info: &ExtractedSegments,
    cls: &RequestClassification,
) -> LaneSignature {
    let namespace = if entry.source == "proxy" {
        "proxy".to_string()
    } else {
        "direct".to_string()
    };
    let sys_all: String = seg_info
        .segments
        .iter()
        .filter(|s| s.kind == "system")
        .map(|s| s.text.as_str())
        .collect::<Vec<_>>()
        .join("\n\n");
    let sys_units_len = sys_all.encode_utf16().count();
    let system_hash = if sys_all.is_empty() {
        "none".to_string()
    } else {
        cg_fnv1a_hex(&sys_all)
    };
    let sys_head_hash = if sys_all.is_empty() {
        String::new()
    } else {
        cg_sample_hash(&utf16_slice(&sys_all, 0, 512))
    };
    let mid_start = if sys_units_len > 512 {
        (sys_units_len / 2).saturating_sub(256)
    } else {
        0
    };
    let sys_mid_hash = if sys_units_len > 512 {
        cg_sample_hash(&utf16_slice(&sys_all, mid_start, 512))
    } else {
        String::new()
    };
    let sys_tail_hash = if sys_units_len > 256 {
        cg_sample_hash(&utf16_suffix(&sys_all, 512))
    } else {
        String::new()
    };
    let sys_anchor_512 = if sys_units_len >= 48 {
        cg_fnv1a_hex(&utf16_slice(&sys_all, 0, 512))
    } else {
        String::new()
    };
    let sys_anchor_2048 = if sys_units_len >= 256 {
        cg_fnv1a_hex(&utf16_slice(&sys_all, 0, 2048))
    } else {
        String::new()
    };

    let conv_seg_hashes: Vec<String> = seg_info
        .segments
        .iter()
        .filter(|s| s.kind == "chat" && s.len >= 24)
        .map(|s| s.exact_hash.clone())
        .collect();
    let substantial_conv_hashes: Vec<String> = seg_info
        .segments
        .iter()
        .filter(|s| s.kind == "chat" && s.len >= 80)
        .map(|s| s.exact_hash.clone())
        .collect();
    let sys_preview: String = sys_all
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(80)
        .collect();

    LaneSignature {
        namespace: namespace.clone(),
        chat_scope_key: entry.narrative_scope_key.clone(),
        char_name: entry.char_name.clone(),
        is_remote_prompt: entry.remote_prompt || cls.is_remote_prompt,
        preset_name: if !entry.preset_name.is_empty() {
            entry.preset_name.clone()
        } else {
            cls.detected_preset_name.clone()
        },
        main_narrative_kind: if !cls.main_narrative_kind.is_empty() {
            cls.main_narrative_kind.clone()
        } else if namespace == "proxy" {
            "proxy_narrative".to_string()
        } else {
            "direct_chat".to_string()
        },
        system_hash,
        sys_head_hash,
        sys_mid_hash,
        sys_tail_hash,
        sys_anchor_512,
        sys_anchor_2048,
        conv_seg_hashes,
        substantial_conv_hashes,
        sys_preview,
    }
}

struct LaneTurn {
    log_id: String,
    model: String,
    segments: Vec<RequestSegment>,
    last_cache_breakpoint_seg_idx: isize,
    prompt_tokens: u64,
    cached_tokens: u64,
    cache_creation_tokens: u64,
    cost: Option<TurnCost>,
}

struct Lane {
    lane_id: String,
    lane_number: usize,
    lane_label: String,
    namespace: String,
    chat_scope_key: String,
    char_name: String,
    is_remote_prompt: bool,
    preset_name: String,
    system_hash: String,
    sys_head_hash: String,
    sys_mid_hash: String,
    sys_tail_hash: String,
    sys_anchor_512: String,
    sys_anchor_2048: String,
    sys_preview: String,
    recent_conv_hash_set: HashSet<String>,
    last_turn_seq: usize,
    turns: Vec<LaneTurn>,
}

fn find_matching_main_lane_idx(lanes: &[Lane], sig: &LaneSignature) -> Option<usize> {
    let mut best_idx: Option<usize> = None;
    let mut best_score = 0u32;

    for (idx, lane) in lanes.iter().enumerate() {
        if lane.namespace != sig.namespace {
            continue;
        }
        if !sig.chat_scope_key.is_empty()
            && !lane.chat_scope_key.is_empty()
            && sig.chat_scope_key != lane.chat_scope_key
        {
            continue;
        }
        let mut score = 0u32;
        if !sig.chat_scope_key.is_empty()
            && !lane.chat_scope_key.is_empty()
            && sig.chat_scope_key == lane.chat_scope_key
        {
            score = 120;
        } else if sig.system_hash != "none" && lane.system_hash == sig.system_hash {
            score = 100;
        } else {
            if !sig.sys_anchor_2048.is_empty() && lane.sys_anchor_2048 == sig.sys_anchor_2048 {
                score = score.max(90);
            } else if !sig.sys_anchor_512.is_empty() && lane.sys_anchor_512 == sig.sys_anchor_512 {
                score = score.max(80);
            } else {
                let mut partial_hits = 0u32;
                if !sig.sys_head_hash.is_empty() && lane.sys_head_hash == sig.sys_head_hash {
                    partial_hits += 1;
                }
                if !sig.sys_mid_hash.is_empty() && lane.sys_mid_hash == sig.sys_mid_hash {
                    partial_hits += 1;
                }
                if !sig.sys_tail_hash.is_empty() && lane.sys_tail_hash == sig.sys_tail_hash {
                    partial_hits += 1;
                }
                if partial_hits >= 2 {
                    score = score.max(75);
                }
            }
            if !sig.conv_seg_hashes.is_empty() && !lane.recent_conv_hash_set.is_empty() {
                let overlap = sig
                    .conv_seg_hashes
                    .iter()
                    .filter(|h| lane.recent_conv_hash_set.contains(*h))
                    .count();
                let substantial_overlap = sig
                    .substantial_conv_hashes
                    .iter()
                    .filter(|h| lane.recent_conv_hash_set.contains(*h))
                    .count();
                let anchors_conflict = !sig.sys_anchor_512.is_empty()
                    && !lane.sys_anchor_512.is_empty()
                    && sig.sys_anchor_512 != lane.sys_anchor_512;
                if overlap >= 2 || (!anchors_conflict && substantial_overlap >= 1 && overlap >= 1) {
                    score = score.max(60 + (overlap as u32).min(20));
                }
            }
        }

        let tie_win = score > 0
            && score == best_score
            && best_idx.is_some_and(|bi| lane.last_turn_seq > lanes[bi].last_turn_seq);
        if score > best_score || tie_win {
            best_score = score;
            best_idx = Some(idx);
        }
    }

    best_idx
}

fn cg_snippet_around(text: &str, offset_utf16: usize, radius: usize) -> String {
    if text.is_empty() {
        return String::new();
    }
    let units: Vec<u16> = text.encode_utf16().collect();
    let start = offset_utf16.saturating_sub(radius);
    let end = (offset_utf16 + radius).min(units.len());
    let body = String::from_utf16_lossy(&units[start..end]);
    format!(
        "{}{}{}",
        if start > 0 { "..." } else { "" },
        body,
        if end < units.len() { "..." } else { "" }
    )
}

fn cg_find_first_char_diff(a: &str, b: &str) -> isize {
    let ua: Vec<u16> = a.encode_utf16().collect();
    let ub: Vec<u16> = b.encode_utf16().collect();
    let lim = ua.len().min(ub.len());
    for i in 0..lim {
        if ua[i] != ub[i] {
            return i as isize;
        }
    }
    if ua.len() != ub.len() {
        return lim as isize;
    }
    -1
}

fn build_segment_map(segs: &[RequestSegment], diff_seg_idx: isize) -> Vec<Value> {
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

fn identify_lorebook_culprit(
    prev_snippet: &str,
    curr_snippet: &str,
    lore_entries: &[Value],
) -> Option<(String, String)> {
    if lore_entries.is_empty() {
        return None;
    }
    let prev_clean = prev_snippet.trim();
    let curr_clean = curr_snippet.trim();
    for entry in lore_entries {
        let Some(obj) = entry.as_object() else {
            continue;
        };
        let name = obj
            .get("comment")
            .or_else(|| obj.get("key"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim();
        let content = obj
            .get("content")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim();
        if content.chars().count() < 16 {
            continue;
        }
        let needle: String = content.chars().take(64).collect();
        let curr_head: String = curr_clean.chars().take(48).collect();
        let prev_head: String = prev_clean.chars().take(48).collect();
        let in_curr = curr_clean.contains(&needle)
            || (curr_clean.chars().count() >= 24 && content.contains(&curr_head));
        let in_prev = prev_clean.contains(&needle)
            || (prev_clean.chars().count() >= 24 && content.contains(&prev_head));
        let label = if name.is_empty() {
            "이름 없는 로어북".to_string()
        } else {
            name.to_string()
        };
        if in_curr && !in_prev {
            return Some(("injected".to_string(), label));
        }
        if in_prev && !in_curr {
            return Some(("removed".to_string(), label));
        }
        if in_curr && in_prev {
            return Some(("modified".to_string(), label));
        }
    }
    None
}

#[derive(Debug)]
pub struct PrefixDiffResult {
    pub prefix_match_pct: f64,
    pub diff_seg_idx: isize,
    pub after_breakpoint: bool,
    pub tail_shift_only: bool,
    pub cause_code: String,
    pub cause_label: String,
    pub culprit_lorebook: Option<Value>,
    pub first_diff: Option<Value>,
    pub segment_map: Vec<Value>,
}

pub fn compute_prefix_diff(
    prev_model: &str,
    prev_segs: &[RequestSegment],
    prev_last_bp: isize,
    curr_model: &str,
    curr_segs: &[RequestSegment],
    curr_last_bp: isize,
    lore_entries: &[Value],
) -> PrefixDiffResult {
    let prev_total_chars = prev_segs.iter().map(|s| s.len).sum::<usize>().max(1);
    let mut matched_chars = 0usize;
    let mut diff_seg_idx = -1isize;
    let mut diff_offset = 0usize;

    for (i, p) in prev_segs.iter().enumerate() {
        if let Some(c) = curr_segs.get(i) {
            if p.role == c.role && p.exact_hash == c.exact_hash {
                matched_chars += p.len;
                continue;
            }
            diff_seg_idx = i as isize;
            let off = cg_find_first_char_diff(&p.text, &c.text);
            if off > 0 {
                diff_offset = off as usize;
                matched_chars += diff_offset;
            }
            break;
        } else {
            diff_seg_idx = i as isize;
            diff_offset = 0;
            break;
        }
    }

    let prefix_match_pct =
        round1((matched_chars as f64 / prev_total_chars as f64) * 100.0).clamp(0.0, 100.0);
    let segment_map = build_segment_map(curr_segs, diff_seg_idx);

    if !prev_model.is_empty() && !curr_model.is_empty() && prev_model != curr_model {
        let role = if diff_seg_idx >= 0 {
            prev_segs
                .get(diff_seg_idx as usize)
                .map(|s| s.role.as_str())
                .unwrap_or("system")
        } else {
            "system"
        };
        return PrefixDiffResult {
            prefix_match_pct,
            diff_seg_idx,
            after_breakpoint: false,
            tail_shift_only: false,
            cause_code: "model_changed".to_string(),
            cause_label: format!("모델 변경 ({prev_model} → {curr_model})"),
            culprit_lorebook: None,
            first_diff: Some(json!({
                "segIdx": diff_seg_idx,
                "role": role,
                "offset": diff_offset,
                "prevSnippet": prev_model,
                "currSnippet": curr_model,
            })),
            segment_map,
        };
    }

    if diff_seg_idx < 0 {
        return PrefixDiffResult {
            prefix_match_pct: 100.0,
            diff_seg_idx: -1,
            after_breakpoint: false,
            tail_shift_only: false,
            cause_code: "intact".to_string(),
            cause_label: "프리픽스 100% 일치".to_string(),
            culprit_lorebook: None,
            first_diff: None,
            segment_map,
        };
    }

    let d_idx = diff_seg_idx as usize;
    let p_seg = prev_segs.get(d_idx);
    let c_seg = curr_segs.get(d_idx);
    let prev_snippet = cg_snippet_around(
        p_seg.map(|s| s.text.as_str()).unwrap_or(""),
        diff_offset,
        90,
    );
    let curr_snippet = cg_snippet_around(
        c_seg.map(|s| s.text.as_str()).unwrap_or(""),
        diff_offset,
        90,
    );

    let after_breakpoint = (curr_last_bp >= 0 && diff_seg_idx > curr_last_bp)
        || (prev_last_bp >= 0 && diff_seg_idx > prev_last_bp);

    let multi_block_tail_shift = (|| -> bool {
        let Some(ps) = p_seg else { return false };
        if d_idx == 0 || ps.kind == "system" || curr_segs.len() <= prev_segs.len() {
            return false;
        }
        let prev_tail = &prev_segs[d_idx..];
        if prev_tail.is_empty() || prev_tail.len() > 12 {
            return false;
        }
        let prev_assts: Vec<(usize, &RequestSegment)> = prev_tail
            .iter()
            .enumerate()
            .filter(|(_, s)| s.role == "assistant")
            .collect();
        if prev_assts.len() > 2 {
            return false;
        }
        let prev_first_sys = prev_tail.iter().position(|s| s.kind == "sys_tail");
        let curr_tail = &curr_segs[d_idx..];
        for (rel_idx, pa) in &prev_assts {
            if prev_tail.len() - rel_idx > 3 {
                return false;
            }
            if prev_tail.len() > 3 && !prev_first_sys.is_some_and(|fs| *rel_idx > fs) {
                return false;
            }
            let prev_dist_end = (prev_tail.len() - rel_idx) as isize;
            let matched = curr_tail.iter().enumerate().any(|(c_rel, ct)| {
                ct.role == "assistant"
                    && ct.exact_hash == pa.exact_hash
                    && c_rel > *rel_idx
                    && curr_tail.len() - c_rel <= 3
                    && ((curr_tail.len() - c_rel) as isize - prev_dist_end).abs() <= 1
            });
            if !matched {
                return false;
            }
        }
        let prev_sys_tails: Vec<&RequestSegment> =
            prev_tail.iter().filter(|s| s.kind == "sys_tail").collect();
        if prev_sys_tails.is_empty() {
            return false;
        }
        static AN_RE: OnceLock<Regex> = OnceLock::new();
        static HAYAKU_HEAD_RE: OnceLock<Regex> = OnceLock::new();
        let an_re = AN_RE.get_or_init(|| {
            Regex::with_flags(r"^\[(?:Author's Note|LEAVE AUTHOR'S NOTE)\]", "i").unwrap()
        });
        let hayaku_head_re = HAYAKU_HEAD_RE.get_or_init(|| {
            Regex::with_flags(r"^\s*(?:\[HAYAKU\b|<ARAYA_MEMORY>|<LIBRA_MEMORY>)", "i").unwrap()
        });

        for pt in prev_sys_tails {
            if an_re.find(&pt.text).is_some()
                && !curr_tail.iter().any(|ct| {
                    ct.kind == "sys_tail" && ct.role == pt.role && ct.exact_hash == pt.exact_hash
                })
            {
                return false;
            }
        }
        for pu in prev_tail
            .iter()
            .filter(|s| s.role == "user" && hayaku_head_re.find(&s.text).is_none())
        {
            if !curr_tail
                .iter()
                .any(|ct| ct.role == "user" && ct.exact_hash == pu.exact_hash)
            {
                return false;
            }
        }
        curr_tail.iter().any(|ct| ct.kind == "sys_tail")
    })();

    let tail_shift_only = (d_idx + 1 == prev_segs.len()
        && p_seg.is_some_and(|s| s.kind == "sys_tail")
        && curr_segs.len() > prev_segs.len()
        && curr_segs
            .last()
            .zip(p_seg)
            .is_some_and(|(last, ps)| last.exact_hash == ps.exact_hash))
        || multi_block_tail_shift;

    let lore_match = identify_lorebook_culprit(
        &utf16_slice(
            p_seg.map(|s| s.text.as_str()).unwrap_or(""),
            diff_offset.saturating_sub(120),
            520,
        ),
        &utf16_slice(
            c_seg.map(|s| s.text.as_str()).unwrap_or(""),
            diff_offset.saturating_sub(120),
            520,
        ),
        lore_entries,
    );

    static MEM_RE: OnceLock<Regex> = OnceLock::new();
    static MACRO_RE: OnceLock<Regex> = OnceLock::new();
    let mem_re = MEM_RE.get_or_init(|| {
        Regex::with_flags(r"(?:\[LBDATA|<lb-|<ARAYA_MEMORY>|<LIBRA_MEMORY>|\[STORY ARCS\]|\[ACTIVE SCENE\]|StatusPanel|Hayaku|Flashback|currentTime|currentDate|\[?Time:|\[?Turn[:\s]|\[?Day\s+\d+|HP:|MP:|호감도|affection)", "i").unwrap()
    });
    let macro_re = MACRO_RE.get_or_init(|| {
        Regex::with_flags(r"(?:\d{4}[-/.]\d{1,2}[-/.]\d{1,2}|\d{1,2}:\d{2}(?::\d{2})?|\{\{\s*(?:time|date|random|roll|pick|idle_duration)\b)", "i").unwrap()
    });
    let combined_snip = format!("{prev_snippet}\n{curr_snippet}");

    let (cause_code, cause_label) = if after_breakpoint {
        (
            "after_breakpoint".to_string(),
            "캐시 브레이크포인트 이후 변경 (상위 캐시 유지)".to_string(),
        )
    } else if tail_shift_only {
        (
            "tail_post_history_shift".to_string(),
            "후미 시스템/탈옥 블록 위치 이동 (정상 턴 증가)".to_string(),
        )
    } else if let Some((ref act, ref name)) = lore_match {
        let act_ko = match act.as_str() {
            "injected" => "삽입",
            "removed" => "제거",
            _ => "수정",
        };
        (
            format!("lorebook_{act}"),
            format!("로어북 {act_ko}: {name}"),
        )
    } else if mem_re.find(&combined_snip).is_some() {
        (
            "dynamic_memory_or_plugin".to_string(),
            "동적 상태창/플러그인 블록 변동".to_string(),
        )
    } else if macro_re.find(&combined_snip).is_some() {
        (
            "dynamic_macro".to_string(),
            "동적 매크로/시간값 변동".to_string(),
        )
    } else if p_seg.is_some_and(|s| s.kind == "system") {
        (
            "system_modified".to_string(),
            "시스템 프롬프트 변경".to_string(),
        )
    } else {
        (
            "history_modified".to_string(),
            format!("이전 대화 세그먼트 변경 (#{})", d_idx + 1),
        )
    };

    let culprit_lorebook =
        lore_match.map(|(action, name)| json!({ "action": action, "name": name }));
    let diff_role = p_seg
        .map(|s| s.role.as_str())
        .or_else(|| c_seg.map(|s| s.role.as_str()))
        .unwrap_or("unknown");
    let diff_kind = p_seg
        .map(|s| s.kind.as_str())
        .or_else(|| c_seg.map(|s| s.kind.as_str()))
        .unwrap_or("chat");

    PrefixDiffResult {
        prefix_match_pct,
        diff_seg_idx,
        after_breakpoint,
        tail_shift_only,
        cause_code,
        cause_label,
        culprit_lorebook,
        first_diff: Some(json!({
            "segIdx": diff_seg_idx,
            "role": diff_role,
            "kind": diff_kind,
            "offset": diff_offset,
            "prevSnippet": prev_snippet,
            "currSnippet": curr_snippet,
        })),
        segment_map,
    }
}

pub fn build_cache_guard_session_summary(logs: &VecDeque<RequestLogEntry>) -> Value {
    let total_requests = logs.len();
    let mut narrative_count = 0usize;
    let mut excluded_count = 0usize;
    let mut broken_count = 0usize;
    let mut intact_count = 0usize;
    let mut baseline_count = 0usize;
    let mut total_prompt_tokens = 0u64;
    let mut total_cached_tokens = 0u64;
    let mut reported_prompt_tokens = 0u64;
    let mut total_savings_usd = 0.0f64;
    let mut estimated_loss_usd = 0.0f64;
    let mut lane_ids = HashSet::new();
    let mut lane_order = Vec::new();
    let mut lane_stats: HashMap<String, Value> = HashMap::new();

    for item in logs {
        let Some(cg) = item.cache_guard.as_ref().and_then(|v| v.as_object()) else {
            continue;
        };
        if !cg
            .get("eligible")
            .and_then(|v| v.as_bool())
            .unwrap_or(false)
        {
            excluded_count += 1;
            continue;
        }
        narrative_count += 1;
        let lane_id = cg
            .get("laneId")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        if lane_ids.insert(lane_id.clone()) {
            lane_order.push(lane_id.clone());
            lane_stats.insert(
                lane_id.clone(),
                json!({
                    "laneId": lane_id,
                    "laneLabel": cg.get("laneLabel").and_then(|v| v.as_str()).unwrap_or(""),
                    "namespace": cg.get("namespace").and_then(|v| v.as_str()).unwrap_or(""),
                    "turns": 0u64,
                    "broken": 0u64,
                    "sysPreview": cg.get("lanePreview").and_then(|v| v.as_str()).unwrap_or(""),
                }),
            );
        }
        let verdict = cg.get("verdict").and_then(|v| v.as_str()).unwrap_or("");
        let cache_broken = cg
            .get("cacheBroken")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        if let Some(ls) = lane_stats.get_mut(&lane_id).and_then(|v| v.as_object_mut()) {
            let t = ls.get("turns").and_then(|v| v.as_u64()).unwrap_or(0) + 1;
            ls.insert("turns".into(), json!(t));
            if verdict != "baseline" && cache_broken {
                let b = ls.get("broken").and_then(|v| v.as_u64()).unwrap_or(0) + 1;
                ls.insert("broken".into(), json!(b));
            }
        }
        if verdict == "baseline" {
            baseline_count += 1;
        } else if cache_broken {
            broken_count += 1;
        } else {
            intact_count += 1;
        }

        let pt = cg.get("promptTokens").and_then(|v| v.as_u64()).unwrap_or(0);
        let ct = cg.get("cachedTokens").and_then(|v| v.as_u64()).unwrap_or(0);
        total_prompt_tokens += pt;
        if cg.get("serverHitPct").is_some_and(|v| !v.is_null()) {
            reported_prompt_tokens += pt;
            total_cached_tokens += ct;
        }
        if let Some(sav) = cg
            .get("cost")
            .and_then(|c| c.get("cacheSavingsUsd"))
            .and_then(|v| v.as_f64())
        {
            total_savings_usd += sav;
        }
        if cache_broken {
            if let Some(loss) = cg
                .get("prevCost")
                .and_then(|c| c.get("cacheSavingsUsd"))
                .and_then(|v| v.as_f64())
            {
                estimated_loss_usd += loss;
            }
        }
    }

    let avg_server_hit_pct = if reported_prompt_tokens > 0 {
        Some(round1(
            (total_cached_tokens as f64 / reported_prompt_tokens as f64) * 100.0,
        ))
    } else {
        None
    };

    let lanes: Vec<Value> = lane_order
        .into_iter()
        .filter_map(|id| lane_stats.remove(&id))
        .collect();

    json!({
        "totalRequests": total_requests,
        "narrativeCount": narrative_count,
        "excludedCount": excluded_count,
        "laneCount": lane_ids.len(),
        "baselineCount": baseline_count,
        "intactCount": intact_count,
        "brokenCount": broken_count,
        "avgServerHitPct": avg_server_hit_pct,
        "totalPromptTokens": total_prompt_tokens,
        "totalCachedTokens": total_cached_tokens,
        "totalSavingsUsd": round6(total_savings_usd),
        "estimatedLossUsd": round6(estimated_loss_usd),
        "lanes": lanes,
    })
}

pub fn recompute_request_logs_cache_guard(
    logs: &mut VecDeque<RequestLogEntry>,
    lore_entries: &[Value],
) -> Value {
    let mut lanes: Vec<Lane> = Vec::new();
    let mut next_lane_seq = 0usize;

    // logs is newest-first -> iterate oldest-first
    for item in logs.iter_mut().rev() {
        let parsed_body: Option<Value> = if item.raw_body_obj.is_some() {
            item.raw_body_obj.clone()
        } else if !item.request_json.is_empty() {
            serde_json::from_str(&item.request_json).ok()
        } else {
            None
        };
        let fallback_msgs: Vec<Value> = item
            .messages
            .iter()
            .map(|m| json!({ "role": m.role, "content": m.content }))
            .collect();
        let seg_info =
            cg_extract_request_segments(parsed_body.as_ref(), &fallback_msgs, &item.provider_type);
        let cls = detect_auxiliary_or_sub_request(DetectAuxInput {
            source: &item.source,
            endpoint: &item.endpoint,
            ok: item.ok,
            status: item.status,
            raw_body: parsed_body.as_ref(),
            segments: &seg_info.segments,
            remote_prompt: item.remote_prompt,
            preset_name: &item.preset_name,
        });

        if !cls.eligible {
            item.cache_guard = Some(json!({
                "eligible": false,
                "excludedReason": cls.excluded_reason,
                "excludedLabel": cls.excluded_label,
            }));
            continue;
        }

        let est_prompt_tokens: u64 = seg_info.segments.iter().map(|s| s.tokens as u64).sum();
        let prompt_tokens = if item.usage.prompt_tokens > 0 {
            item.usage.prompt_tokens
        } else {
            est_prompt_tokens
        };
        let cached_tokens = item.usage.cached_tokens;
        let cache_creation_tokens = item.usage.cache_creation_tokens;
        let cache_reported =
            item.usage.cache_reported || cached_tokens > 0 || cache_creation_tokens > 0;
        let server_hit_pct = if cache_reported && prompt_tokens > 0 {
            Some(round1(
                (cached_tokens.min(prompt_tokens) as f64 / prompt_tokens as f64) * 100.0,
            ))
        } else {
            None
        };
        let min_cache_tokens = cg_get_min_cache_tokens_for_model(&item.model);
        let below_min_cache_tokens = prompt_tokens > 0 && prompt_tokens < min_cache_tokens;

        let sig = build_lane_signature(item, &seg_info, &cls);
        let lane_idx = if let Some(idx) = find_matching_main_lane_idx(&lanes, &sig) {
            let lane = &mut lanes[idx];
            for h in &sig.conv_seg_hashes {
                lane.recent_conv_hash_set.insert(h.clone());
            }
            if lane.system_hash == "none" && sig.system_hash != "none" {
                lane.system_hash = sig.system_hash.clone();
            }
            if lane.sys_anchor_512.is_empty() && !sig.sys_anchor_512.is_empty() {
                lane.sys_anchor_512 = sig.sys_anchor_512.clone();
            }
            if lane.sys_anchor_2048.is_empty() && !sig.sys_anchor_2048.is_empty() {
                lane.sys_anchor_2048 = sig.sys_anchor_2048.clone();
            }
            if !lane.is_remote_prompt && sig.is_remote_prompt {
                lane.is_remote_prompt = true;
            }
            if lane.preset_name.is_empty() && !sig.preset_name.is_empty() {
                lane.preset_name = sig.preset_name.clone();
            }
            if lane.char_name.is_empty() && !sig.char_name.is_empty() {
                lane.char_name = sig.char_name.clone();
                lane.lane_label = format!("그룹 #{} · {}", lane.lane_number, sig.char_name);
            }
            idx
        } else {
            next_lane_seq += 1;
            let lane_label = if sig.char_name.is_empty() {
                format!("그룹 #{next_lane_seq}")
            } else {
                format!("그룹 #{next_lane_seq} · {}", sig.char_name)
            };
            lanes.push(Lane {
                lane_id: format!("{}-lane-{next_lane_seq}", sig.namespace),
                lane_number: next_lane_seq,
                lane_label,
                namespace: sig.namespace.clone(),
                chat_scope_key: sig.chat_scope_key.clone(),
                char_name: sig.char_name.clone(),
                is_remote_prompt: sig.is_remote_prompt,
                preset_name: sig.preset_name.clone(),
                system_hash: sig.system_hash.clone(),
                sys_head_hash: sig.sys_head_hash.clone(),
                sys_mid_hash: sig.sys_mid_hash.clone(),
                sys_tail_hash: sig.sys_tail_hash.clone(),
                sys_anchor_512: sig.sys_anchor_512.clone(),
                sys_anchor_2048: sig.sys_anchor_2048.clone(),
                sys_preview: sig.sys_preview.clone(),
                recent_conv_hash_set: sig.conv_seg_hashes.iter().cloned().collect(),
                last_turn_seq: 0,
                turns: Vec::new(),
            });
            lanes.len() - 1
        };

        let lane = &mut lanes[lane_idx];
        let turn_index = lane.turns.len() + 1;
        lane.last_turn_seq += 1;
        let cost = cg_estimate_turn_cost(
            &item.model,
            prompt_tokens,
            item.usage.completion_tokens,
            cached_tokens,
            cache_creation_tokens,
        );

        let cg_val = if let Some(prev_turn) = lane.turns.last() {
            let diff = compute_prefix_diff(
                &prev_turn.model,
                &prev_turn.segments,
                prev_turn.last_cache_breakpoint_seg_idx,
                &item.model,
                &seg_info.segments,
                seg_info.last_cache_breakpoint_seg_idx,
                lore_entries,
            );
            let structural_break = diff.cause_code == "model_changed"
                || (diff.prefix_match_pct < 98.0
                    && !diff.after_breakpoint
                    && !diff.tail_shift_only);
            let server_miss_on_intact = !structural_break
                && !below_min_cache_tokens
                && cache_reported
                && cached_tokens == 0
                && (prev_turn.cached_tokens > 0
                    || prev_turn.cache_creation_tokens > 0
                    || (server_hit_pct == Some(0.0)
                        && prev_turn.prompt_tokens >= min_cache_tokens));
            let cache_broken = structural_break || server_miss_on_intact;

            let mut verdict = "ok";
            let mut verdict_label = "캐시 유지".to_string();
            let mut cause_code = diff.cause_code.clone();
            let mut cause_label = diff.cause_label.clone();
            if cache_broken {
                verdict = "broken";
                verdict_label = "캐시 깨짐".to_string();
                if server_miss_on_intact && !structural_break {
                    cause_code = "server_cache_miss".to_string();
                    cause_label = "프리픽스 동일하나 서버 KV 캐시 미스 (TTL 만료 또는 라우팅 변경)"
                        .to_string();
                }
            } else if let Some(hit) = server_hit_pct.filter(|&h| h > 0.0) {
                verdict_label = format!("캐시 적중 {hit}%");
            }

            json!({
                "eligible": true,
                "namespace": sig.namespace,
                "isRemotePrompt": sig.is_remote_prompt || lane.is_remote_prompt,
                "mainNarrativeKind": sig.main_narrative_kind,
                "presetName": if !sig.preset_name.is_empty() { &sig.preset_name } else { &lane.preset_name },
                "charName": if !sig.char_name.is_empty() { &sig.char_name } else { &lane.char_name },
                "laneId": lane.lane_id,
                "laneNumber": lane.lane_number,
                "laneLabel": lane.lane_label,
                "lanePreview": lane.sys_preview,
                "turnIndex": turn_index,
                "prevLogId": prev_turn.log_id,
                "verdict": verdict,
                "verdictLabel": verdict_label,
                "cacheBroken": cache_broken,
                "prefixMatchPct": diff.prefix_match_pct,
                "serverHitPct": server_hit_pct,
                "cachedTokens": cached_tokens,
                "cacheCreationTokens": cache_creation_tokens,
                "promptTokens": prompt_tokens,
                "minCacheTokens": min_cache_tokens,
                "belowMinCacheTokens": below_min_cache_tokens,
                "causeCode": cause_code,
                "causeLabel": cause_label,
                "afterBreakpoint": diff.after_breakpoint,
                "tailShiftOnly": diff.tail_shift_only,
                "culpritLorebook": diff.culprit_lorebook,
                "firstDiff": diff.first_diff,
                "segmentMap": diff.segment_map,
                "cost": cost,
                "prevCost": prev_turn.cost,
            })
        } else {
            json!({
                "eligible": true,
                "namespace": sig.namespace,
                "isRemotePrompt": sig.is_remote_prompt || lane.is_remote_prompt,
                "mainNarrativeKind": sig.main_narrative_kind,
                "presetName": if !sig.preset_name.is_empty() { &sig.preset_name } else { &lane.preset_name },
                "charName": if !sig.char_name.is_empty() { &sig.char_name } else { &lane.char_name },
                "laneId": lane.lane_id,
                "laneNumber": lane.lane_number,
                "laneLabel": lane.lane_label,
                "lanePreview": lane.sys_preview,
                "turnIndex": turn_index,
                "prevLogId": Value::Null,
                "verdict": "baseline",
                "verdictLabel": "기준선 (첫 턴)",
                "cacheBroken": false,
                "prefixMatchPct": Value::Null,
                "serverHitPct": server_hit_pct,
                "cachedTokens": cached_tokens,
                "cacheCreationTokens": cache_creation_tokens,
                "promptTokens": prompt_tokens,
                "minCacheTokens": min_cache_tokens,
                "belowMinCacheTokens": below_min_cache_tokens,
                "causeCode": "baseline",
                "causeLabel": if sig.is_remote_prompt || lane.is_remote_prompt {
                    "원격 프롬프트 메인 서사 그룹의 첫 턴입니다."
                } else {
                    "그룹의 첫 서사 요청입니다."
                },
                "afterBreakpoint": false,
                "tailShiftOnly": false,
                "culpritLorebook": Value::Null,
                "firstDiff": Value::Null,
                "segmentMap": build_segment_map(&seg_info.segments, -1),
                "cost": cost,
                "prevCost": Value::Null,
            })
        };

        item.cache_guard = Some(cg_val);
        lane.turns.push(LaneTurn {
            log_id: item.id.clone(),
            model: item.model.clone(),
            segments: seg_info.segments,
            last_cache_breakpoint_seg_idx: seg_info.last_cache_breakpoint_seg_idx,
            prompt_tokens,
            cached_tokens,
            cache_creation_tokens,
            cost,
        });
    }

    build_cache_guard_session_summary(logs)
}

pub fn summarize_cache_guard_for_list(cg: Option<&Value>) -> Value {
    let Some(obj) = cg.and_then(|v| v.as_object()) else {
        return Value::Null;
    };
    if !obj
        .get("eligible")
        .and_then(|v| v.as_bool())
        .unwrap_or(false)
    {
        return json!({
            "eligible": false,
            "excludedReason": obj.get("excludedReason").and_then(|v| v.as_str()).unwrap_or(""),
            "excludedLabel": obj.get("excludedLabel").and_then(|v| v.as_str()).unwrap_or(""),
        });
    }
    json!({
        "eligible": true,
        "namespace": obj.get("namespace").cloned().unwrap_or(Value::Null),
        "isRemotePrompt": obj.get("isRemotePrompt").and_then(|v| v.as_bool()).unwrap_or(false),
        "mainNarrativeKind": obj.get("mainNarrativeKind").and_then(|v| v.as_str()).unwrap_or(""),
        "presetName": obj.get("presetName").and_then(|v| v.as_str()).unwrap_or(""),
        "charName": obj.get("charName").and_then(|v| v.as_str()).unwrap_or(""),
        "laneId": obj.get("laneId").cloned().unwrap_or(Value::Null),
        "laneNumber": obj.get("laneNumber").cloned().unwrap_or(Value::Null),
        "laneLabel": obj.get("laneLabel").cloned().unwrap_or(Value::Null),
        "turnIndex": obj.get("turnIndex").cloned().unwrap_or(Value::Null),
        "prevLogId": obj.get("prevLogId").cloned().unwrap_or(Value::Null),
        "verdict": obj.get("verdict").cloned().unwrap_or(Value::Null),
        "verdictLabel": obj.get("verdictLabel").cloned().unwrap_or(Value::Null),
        "cacheBroken": obj.get("cacheBroken").and_then(|v| v.as_bool()).unwrap_or(false),
        "prefixMatchPct": obj.get("prefixMatchPct").cloned().unwrap_or(Value::Null),
        "serverHitPct": obj.get("serverHitPct").cloned().unwrap_or(Value::Null),
        "cachedTokens": obj.get("cachedTokens").cloned().unwrap_or(Value::Null),
        "promptTokens": obj.get("promptTokens").cloned().unwrap_or(Value::Null),
        "belowMinCacheTokens": obj.get("belowMinCacheTokens").and_then(|v| v.as_bool()).unwrap_or(false),
        "causeCode": obj.get("causeCode").cloned().unwrap_or(Value::Null),
        "causeLabel": obj.get("causeLabel").cloned().unwrap_or(Value::Null),
        "cost": obj.get("cost").cloned().unwrap_or(Value::Null),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefix_diff_intact_and_system_modified() {
        let s1 = cg_extract_request_segments(
            Some(&json!({
                "messages": [
                    { "role": "system", "content": "You are a storyteller." },
                    { "role": "user", "content": "Hello" }
                ]
            })),
            &[],
            "openai_compat",
        );
        let s2 = cg_extract_request_segments(
            Some(&json!({
                "messages": [
                    { "role": "system", "content": "You are a storyteller." },
                    { "role": "user", "content": "Hello" },
                    { "role": "assistant", "content": "Hi!" },
                    { "role": "user", "content": "Next" }
                ]
            })),
            &[],
            "openai_compat",
        );
        let d_ok = compute_prefix_diff(
            "gpt-4.1",
            &s1.segments,
            -1,
            "gpt-4.1",
            &s2.segments,
            -1,
            &[],
        );
        assert_eq!(d_ok.cause_code, "intact");
        assert_eq!(d_ok.prefix_match_pct, 100.0);

        let s3 = cg_extract_request_segments(
            Some(&json!({
                "messages": [
                    { "role": "system", "content": "You are a different storyteller." },
                    { "role": "user", "content": "Hello" }
                ]
            })),
            &[],
            "openai_compat",
        );
        let d_bad = compute_prefix_diff(
            "gpt-4.1",
            &s1.segments,
            -1,
            "gpt-4.1",
            &s3.segments,
            -1,
            &[],
        );
        assert_eq!(d_bad.cause_code, "system_modified");
        assert!(d_bad.prefix_match_pct < 98.0);
    }

    #[test]
    fn tail_shift_recognizes_leave_araya_and_bianca_assistant_prefill() {
        let bianca_prefill = "I am Bianca — cherished, unhurried, and ready.";
        let hud_sys = "[HUD]\n## HUD\nEnd every response with <statusdata>.";
        let final_sys = "[LEAVE BIANCA WORKING POSTURE — FINAL REMINDER]\nStay focused.";

        let s_prev = cg_extract_request_segments(
            Some(&json!({
                "messages": [
                    { "role": "system", "content": "Static system prompt 0" },
                    { "role": "system", "content": "Static system prompt 1" },
                    { "role": "user", "content": "Turn 1 user" },
                    { "role": "assistant", "content": "Turn 1 assistant" },
                    { "role": "system", "content": "<ARAYA_MEMORY>\n[ACTIVE SCENE]\nNOW: T1\n</ARAYA_MEMORY>" },
                    { "role": "system", "content": hud_sys },
                    { "role": "user", "content": "Turn 2 user" },
                    { "role": "assistant", "content": bianca_prefill },
                    { "role": "system", "content": final_sys }
                ]
            })),
            &[],
            "openai_compat",
        );
        let s_curr = cg_extract_request_segments(
            Some(&json!({
                "messages": [
                    { "role": "system", "content": "Static system prompt 0" },
                    { "role": "system", "content": "Static system prompt 1" },
                    { "role": "user", "content": "Turn 1 user" },
                    { "role": "assistant", "content": "Turn 1 assistant" },
                    { "role": "user", "content": "Turn 2 user" },
                    { "role": "assistant", "content": "Turn 2 assistant response" },
                    { "role": "system", "content": "<ARAYA_MEMORY>\n[ACTIVE SCENE]\nNOW: T2\n</ARAYA_MEMORY>" },
                    { "role": "system", "content": hud_sys },
                    { "role": "user", "content": "Turn 3 user" },
                    { "role": "assistant", "content": bianca_prefill },
                    { "role": "system", "content": final_sys }
                ]
            })),
            &[],
            "openai_compat",
        );

        let diff = compute_prefix_diff(
            "deepseek-v4.1-flash",
            &s_prev.segments,
            -1,
            "deepseek-v4.1-flash",
            &s_curr.segments,
            -1,
            &[],
        );
        assert!(
            diff.tail_shift_only,
            "expected tail_shift_only=true, got {diff:?}"
        );
        assert_eq!(diff.cause_code, "tail_post_history_shift");
        assert!(diff.prefix_match_pct > 0.0);
    }

    #[test]
    fn mid_history_assistant_edit_still_breaks_cache() {
        let bianca_prefill = "I am Bianca — cherished, unhurried, and ready.";
        let s_prev = cg_extract_request_segments(
            Some(&json!({
                "messages": [
                    { "role": "system", "content": "Static system prompt 0" },
                    { "role": "user", "content": "Opening message from user" },
                    { "role": "assistant", "content": "Opening assistant reply original" },
                    { "role": "system", "content": "<ARAYA_MEMORY>\nNOW: T1\n</ARAYA_MEMORY>" },
                    { "role": "user", "content": "Follow-up message from user" },
                    { "role": "assistant", "content": bianca_prefill },
                    { "role": "system", "content": "[FINAL REMINDER]" }
                ]
            })),
            &[],
            "openai_compat",
        );
        let s_curr = cg_extract_request_segments(
            Some(&json!({
                "messages": [
                    { "role": "system", "content": "Static system prompt 0" },
                    { "role": "user", "content": "Opening message from user" },
                    { "role": "assistant", "content": "Opening assistant reply EDITED" },
                    { "role": "user", "content": "Follow-up message from user" },
                    { "role": "assistant", "content": "Follow-up assistant reply" },
                    { "role": "system", "content": "<ARAYA_MEMORY>\nNOW: T2\n</ARAYA_MEMORY>" },
                    { "role": "user", "content": "Third message from user" },
                    { "role": "assistant", "content": bianca_prefill },
                    { "role": "system", "content": "[FINAL REMINDER]" }
                ]
            })),
            &[],
            "openai_compat",
        );

        let diff = compute_prefix_diff(
            "deepseek-v4.1-flash",
            &s_prev.segments,
            -1,
            "deepseek-v4.1-flash",
            &s_curr.segments,
            -1,
            &[],
        );
        assert!(!diff.tail_shift_only, "mid-history edit must break cache");
        assert_eq!(diff.cause_code, "history_modified");
    }

    #[test]
    fn changed_assistant_prefill_still_breaks_cache() {
        let s_prev = cg_extract_request_segments(
            Some(&json!({
                "messages": [
                    { "role": "system", "content": "Static system prompt 0" },
                    { "role": "user", "content": "Turn 1 user" },
                    { "role": "assistant", "content": "Turn 1 assistant" },
                    { "role": "system", "content": "<ARAYA_MEMORY>\nNOW: T1\n</ARAYA_MEMORY>" },
                    { "role": "user", "content": "Turn 2 user" },
                    { "role": "assistant", "content": "Bianca prefill v1" },
                    { "role": "system", "content": "[FINAL REMINDER]" }
                ]
            })),
            &[],
            "openai_compat",
        );
        let s_curr = cg_extract_request_segments(
            Some(&json!({
                "messages": [
                    { "role": "system", "content": "Static system prompt 0" },
                    { "role": "user", "content": "Turn 1 user" },
                    { "role": "assistant", "content": "Turn 1 assistant" },
                    { "role": "user", "content": "Turn 2 user" },
                    { "role": "assistant", "content": "Turn 2 assistant" },
                    { "role": "system", "content": "<ARAYA_MEMORY>\nNOW: T2\n</ARAYA_MEMORY>" },
                    { "role": "user", "content": "Turn 3 user" },
                    { "role": "assistant", "content": "Bianca prefill v2 changed" },
                    { "role": "system", "content": "[FINAL REMINDER]" }
                ]
            })),
            &[],
            "openai_compat",
        );

        let diff = compute_prefix_diff(
            "deepseek-v4.1-flash",
            &s_prev.segments,
            -1,
            "deepseek-v4.1-flash",
            &s_curr.segments,
            -1,
            &[],
        );
        assert!(
            !diff.tail_shift_only,
            "changed prefill must not look like pure tail shift"
        );
    }

    #[test]
    fn araya_reroll_classified_as_dynamic_memory() {
        let s_prev = cg_extract_request_segments(
            Some(&json!({
                "messages": [
                    { "role": "system", "content": "Static system prompt 0" },
                    { "role": "user", "content": "Turn 1 user" },
                    { "role": "assistant", "content": "Turn 1 assistant" },
                    { "role": "system", "content": "<ARAYA_MEMORY>\n[STORY ARCS]\n[EP1 · 15:20]\n</ARAYA_MEMORY>" },
                    { "role": "user", "content": "Turn 2 user" }
                ]
            })),
            &[],
            "openai_compat",
        );
        let s_curr = cg_extract_request_segments(
            Some(&json!({
                "messages": [
                    { "role": "system", "content": "Static system prompt 0" },
                    { "role": "user", "content": "Turn 1 user" },
                    { "role": "assistant", "content": "Turn 1 assistant" },
                    { "role": "system", "content": "<ARAYA_MEMORY>\n[STORY ARCS]\n[EP2 · 18:12]\n</ARAYA_MEMORY>" },
                    { "role": "user", "content": "Turn 2 user" }
                ]
            })),
            &[],
            "openai_compat",
        );

        let diff = compute_prefix_diff(
            "deepseek-v4.1-flash",
            &s_prev.segments,
            -1,
            "deepseek-v4.1-flash",
            &s_curr.segments,
            -1,
            &[],
        );
        assert!(!diff.tail_shift_only);
        assert_eq!(diff.cause_code, "dynamic_memory_or_plugin");
    }
}
