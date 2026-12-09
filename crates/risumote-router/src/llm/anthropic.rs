// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt

use std::collections::HashSet;

use reqwest::header::CONTENT_TYPE;
use risumote_core::constants::{
    ANTHROPIC_API_VERSION, DEFAULT_ANTHROPIC_MESSAGES_URL, HEADER_ANTHROPIC_VERSION,
};
use serde_json::{json, Map, Value};

use super::sse::{apply_body_intercepter, read_sse_events, to_reqwest_headers};
use super::{LlmCallResult, ProviderCallContext};
use crate::messages::{merge_stream_usage, normalize_turn_messages};
use crate::providers::RouterError;

const MAX_CACHE_BREAKPOINTS: usize = 4;
const DEFAULT_ANTHROPIC_MAX_TOKENS: u64 = 4096;

pub(super) async fn call_anthropic(
    ctx: &mut ProviderCallContext<'_>,
) -> Result<LlmCallResult, RouterError> {
    let llm = ctx.llm;
    let profile = ctx.profile;
    let messages = ctx.messages;
    let opts = ctx.opts;
    let temp_val = ctx.temp_val;
    let max_tok_val = ctx.max_tok_val;
    let timeout = ctx.timeout;
    let tracker_ref = ctx.tracker_ref;
    let mut log_endpoint = String::new();
    let mut log_headers = std::collections::BTreeMap::new();
    let mut log_body_obj = None;
    let mut log_status = 0u16;
    let mut log_resp_data = None;
    let mut log_model = ctx.log_model.clone();
    let mut did_stream = *ctx.did_stream;

    let res = (async {
        let norm = normalize_turn_messages(messages, "assistant", true);
        let has_cache_points = norm.sys_blocks.iter().any(|b| b.cache_point)
            || norm.turn_cache_points.iter().any(|&cp| cp);

        let mut anthropic_messages: Vec<Value> = norm
            .turns
            .iter()
            .map(|t| json!({ "role": t.role, "content": t.text }))
            .collect();
        let mut anthropic_system: Option<Value> = if norm.sys_parts.is_empty() {
            None
        } else {
            Some(Value::String(norm.sys_parts.join("\n\n")))
        };

        if has_cache_points {
            let mut all_marked = Vec::new();
            for (i, b) in norm.sys_blocks.iter().enumerate() {
                if b.cache_point {
                    all_marked.push(format!("s:{i}"));
                }
            }
            for (i, &cp) in norm.turn_cache_points.iter().enumerate() {
                if cp {
                    all_marked.push(format!("t:{i}"));
                }
            }
            let start = all_marked.len().saturating_sub(MAX_CACHE_BREAKPOINTS);
            let active_set: HashSet<String> = all_marked[start..].iter().cloned().collect();

            if !norm.sys_blocks.is_empty() {
                let mut collapsed: Vec<Value> = Vec::new();
                for (i, sb) in norm.sys_blocks.iter().enumerate() {
                    let is_bp = active_set.contains(&format!("s:{i}"));
                    let can_merge = !is_bp
                        && collapsed
                            .last()
                            .is_some_and(|p| p.get("cache_control").is_none());
                    if can_merge {
                        if let Some(prev_obj) = collapsed.last_mut().and_then(|v| v.as_object_mut())
                        {
                            let prev_txt = prev_obj
                                .get("text")
                                .and_then(|v| v.as_str())
                                .unwrap_or("")
                                .to_string();
                            prev_obj.insert(
                                "text".to_string(),
                                Value::String(format!("{prev_txt}\n\n{}", sb.text)),
                            );
                        }
                    } else {
                        let mut block = json!({ "type": "text", "text": sb.text });
                        if is_bp {
                            if let Some(bo) = block.as_object_mut() {
                                bo.insert(
                                    "cache_control".to_string(),
                                    json!({ "type": "ephemeral" }),
                                );
                            }
                        }
                        collapsed.push(block);
                    }
                }
                anthropic_system = Some(Value::Array(collapsed));
            }

            anthropic_messages = norm
                .turns
                .iter()
                .enumerate()
                .map(|(i, t)| {
                    if active_set.contains(&format!("t:{i}")) {
                        json!({
                            "role": t.role,
                            "content": [{
                                "type": "text",
                                "text": t.text,
                                "cache_control": { "type": "ephemeral" }
                            }]
                        })
                    } else {
                        json!({ "role": t.role, "content": t.text })
                    }
                })
                .collect();
        }

        let mut body = Map::new();
        body.insert("model".into(), json!(profile.model));
        body.insert(
            "max_tokens".into(),
            json!(max_tok_val
                .map(|v| v.round().max(1.0) as u64)
                .unwrap_or(DEFAULT_ANTHROPIC_MAX_TOKENS)),
        );
        body.insert("messages".into(), Value::Array(anthropic_messages));
        if opts.stream_progress {
            body.insert("stream".into(), json!(true));
        }
        if let Some(sys) = anthropic_system {
            body.insert("system".into(), sys);
        }
        if let Some(t) = temp_val {
            body.insert("temperature".into(), json!(t));
        }
        let body_val = apply_body_intercepter(opts, Value::Object(body), "anthropic").await;

        log_endpoint = if profile.base_url.is_empty() {
            DEFAULT_ANTHROPIC_MESSAGES_URL.to_string()
        } else {
            profile.base_url.clone()
        };
        log_headers.insert("Content-Type".into(), "application/json".into());
        log_headers.insert("x-api-key".into(), profile.api_key.clone());
        log_headers.insert(
            HEADER_ANTHROPIC_VERSION.into(),
            ANTHROPIC_API_VERSION.into(),
        );
        log_body_obj = Some(body_val.clone());

        let resp = llm
            .http
            .post(&log_endpoint)
            .headers(to_reqwest_headers(&log_headers))
            .json(&body_val)
            .timeout(timeout)
            .send()
            .await
            .map_err(|e| RouterError::Message(e.to_string()))?;

        log_status = resp.status().as_u16();
        let ok = resp.status().is_success();
        let ctype = resp
            .headers()
            .get(CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_ascii_lowercase();

        let mut out = String::new();
        let mut usage_obj: Option<Value> = None;

        if ok && ctype.contains("text/event-stream") {
            did_stream = true;
            let mut stream_err: Option<String> = None;
            read_sse_events(resp, |ev| {
                let ev_type = ev.get("type").and_then(|v| v.as_str()).unwrap_or("");
                if ev_type == "error" || ev.get("error").is_some() {
                    let msg = ev
                        .get("error")
                        .and_then(|e| e.get("message").or(Some(e)))
                        .and_then(|v| v.as_str())
                        .unwrap_or("Anthropic stream error");
                    stream_err = Some(msg.to_string());
                } else if ev_type == "message_start" {
                    if let Some(m) = ev.get("message") {
                        if let Some(mod_s) = m.get("model").and_then(|v| v.as_str()) {
                            log_model = mod_s.to_string();
                        }
                        if let Some(u) = m.get("usage") {
                            usage_obj = merge_stream_usage(usage_obj.as_ref(), Some(u));
                        }
                    }
                } else if ev_type == "content_block_delta" {
                    if let Some(txt) = ev
                        .get("delta")
                        .and_then(|d| d.get("text"))
                        .and_then(|v| v.as_str())
                    {
                        out.push_str(txt);
                        if let Some(g) = tracker_ref {
                            g.progress(&out, Some(&log_model), usage_obj.as_ref());
                        }
                    }
                } else if ev_type == "message_delta" {
                    if let Some(u) = ev.get("usage") {
                        usage_obj = merge_stream_usage(usage_obj.as_ref(), Some(u));
                        if let Some(g) = tracker_ref {
                            g.progress(&out, Some(&log_model), usage_obj.as_ref());
                        }
                    }
                }
            })
            .await
            .map_err(RouterError::Message)?;
            if let Some(err_msg) = stream_err {
                if out.trim().is_empty() {
                    return Err(RouterError::Message(err_msg));
                }
            }
            log_resp_data = Some(json!({
                "model": log_model,
                "usage": usage_obj,
                "content": [{ "type": "text", "text": out }],
            }));
        } else {
            let data: Value = resp.json().await.unwrap_or_else(|_| json!({}));
            log_resp_data = Some(data.clone());
            if !ok {
                let msg = data
                    .get("error")
                    .and_then(|e| e.get("message"))
                    .and_then(|v| v.as_str())
                    .map(str::to_string)
                    .unwrap_or_else(|| format!("Anthropic HTTP {log_status}"));
                return Err(RouterError::Message(msg));
            }
            if let Some(arr) = data.get("content").and_then(|v| v.as_array()) {
                for b in arr {
                    if let Some(t) = b.get("text").and_then(|v| v.as_str()) {
                        out.push_str(t);
                    }
                }
            }
            if let Some(m) = data.get("model").and_then(|v| v.as_str()) {
                log_model = m.to_string();
            }
            usage_obj = data.get("usage").cloned();
        }

        Ok(LlmCallResult {
            text: out,
            model: log_model.clone(),
            usage: usage_obj,
        })
    })
    .await;

    *ctx.did_stream = did_stream;
    *ctx.log_endpoint = log_endpoint;
    *ctx.log_headers = log_headers;
    *ctx.log_body_obj = log_body_obj;
    *ctx.log_status = log_status;
    *ctx.log_resp_data = log_resp_data;
    *ctx.log_model = log_model;
    res
}
