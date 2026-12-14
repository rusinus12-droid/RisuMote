// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt

use percent_encoding::{utf8_percent_encode, AsciiSet, NON_ALPHANUMERIC};
use reqwest::header::CONTENT_TYPE;
use risumote_core::constants::DEFAULT_GEMINI_API_BASE;
use serde_json::{json, Map, Value};

use super::sse::{apply_body_intercepter, read_sse_events, to_reqwest_headers};
use super::{wrap_thinking_output, LlmCallResult, ProviderCallContext};
use crate::messages::{merge_stream_usage, normalize_turn_messages};
use crate::providers::RouterError;

const ECMA_URI_COMPONENT_SET: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'_')
    .remove(b'.')
    .remove(b'!')
    .remove(b'~')
    .remove(b'*')
    .remove(b'\'')
    .remove(b'(')
    .remove(b')');

pub(super) async fn call_gemini(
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
        let base = if profile.base_url.trim().is_empty() {
            DEFAULT_GEMINI_API_BASE
        } else {
            profile.base_url.trim().trim_end_matches('/')
        };
        let use_sse = opts.stream_progress
            && base
                .to_ascii_lowercase()
                .contains("generativelanguage.googleapis.com");
        let raw_model = profile
            .model
            .trim()
            .strip_prefix("models/")
            .unwrap_or(profile.model.trim());
        let enc_model = utf8_percent_encode(raw_model, ECMA_URI_COMPONENT_SET).to_string();
        let endpoint = if use_sse {
            format!("{base}/models/{enc_model}:streamGenerateContent?alt=sse")
        } else {
            format!("{base}/models/{enc_model}:generateContent")
        };

        let norm = normalize_turn_messages(messages, "model", false);
        let contents: Vec<Value> = norm
            .turns
            .iter()
            .map(|t| json!({ "role": t.role, "parts": [{ "text": t.text }] }))
            .collect();
        let mut body = Map::new();
        body.insert("contents".into(), Value::Array(contents));
        if !norm.sys_parts.is_empty() {
            body.insert(
                "systemInstruction".into(),
                json!({ "parts": [{ "text": norm.sys_parts.join("\n\n") }] }),
            );
        }
        let mut gen_cfg = Map::new();
        if let Some(t) = temp_val {
            gen_cfg.insert("temperature".into(), json!(t));
        }
        if let Some(mt) = max_tok_val {
            gen_cfg.insert("maxOutputTokens".into(), json!(mt.round().max(1.0) as u64));
        }
        if !gen_cfg.is_empty() {
            body.insert("generationConfig".into(), Value::Object(gen_cfg));
        }
        let body_val = apply_body_intercepter(opts, Value::Object(body), "gemini").await;

        log_endpoint = endpoint.clone();
        log_headers.insert("Content-Type".into(), "application/json".into());
        log_headers.insert("x-goog-api-key".into(), profile.api_key.clone());
        log_body_obj = Some(body_val.clone());

        let resp = llm
            .http
            .post(&endpoint)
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
        let mut reasoning_out = String::new();
        let mut usage_obj: Option<Value> = None;

        if ok && ctype.contains("text/event-stream") {
            did_stream = true;
            let mut stream_err: Option<String> = None;
            read_sse_events(resp, |ev| {
                if let Some(err_val) = ev.get("error") {
                    let msg = err_val
                        .get("message")
                        .or(Some(err_val))
                        .and_then(|v| v.as_str())
                        .unwrap_or("Gemini stream error");
                    stream_err = Some(msg.to_string());
                }
                if let Some(parts) = ev
                    .get("candidates")
                    .and_then(|c| c.get(0))
                    .and_then(|c| c.get("content"))
                    .and_then(|c| c.get("parts"))
                    .and_then(|p| p.as_array())
                {
                    for p in parts {
                        let is_thought = p.get("thought").and_then(Value::as_bool) == Some(true);
                        if let Some(t) = p.get("text").and_then(|v| v.as_str()) {
                            if is_thought {
                                reasoning_out.push_str(t);
                            } else {
                                out.push_str(t);
                            }
                        }
                    }
                }
                if let Some(u) = ev.get("usageMetadata") {
                    usage_obj = merge_stream_usage(usage_obj.as_ref(), Some(u));
                }
                if let Some(mv) = ev.get("modelVersion").and_then(|v| v.as_str()) {
                    log_model = mv.to_string();
                }
                if let Some(g) = tracker_ref {
                    if !out.is_empty() || !reasoning_out.is_empty() || usage_obj.is_some() {
                        let preview = wrap_thinking_output(&reasoning_out, &out, true);
                        g.progress(&preview, Some(&log_model), usage_obj.as_ref());
                    }
                }
            })
            .await
            .map_err(RouterError::Message)?;
            if let Some(err_msg) = stream_err {
                if out.trim().is_empty() && reasoning_out.trim().is_empty() {
                    return Err(RouterError::Message(err_msg));
                }
            }
            out = wrap_thinking_output(&reasoning_out, &out, false);
            log_resp_data = Some(json!({
                "modelVersion": log_model,
                "usageMetadata": usage_obj,
                "text": out,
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
                    .unwrap_or_else(|| format!("Gemini HTTP {log_status}"));
                return Err(RouterError::Message(msg));
            }
            if let Some(parts) = data
                .get("candidates")
                .and_then(|c| c.get(0))
                .and_then(|c| c.get("content"))
                .and_then(|c| c.get("parts"))
                .and_then(|p| p.as_array())
            {
                for p in parts {
                    let is_thought = p.get("thought").and_then(Value::as_bool) == Some(true);
                    if let Some(t) = p.get("text").and_then(|v| v.as_str()) {
                        if is_thought {
                            reasoning_out.push_str(t);
                        } else {
                            out.push_str(t);
                        }
                    }
                }
            }
            out = wrap_thinking_output(&reasoning_out, &out, false);
            usage_obj = data.get("usageMetadata").cloned();
        }

        let final_model = if log_model.is_empty() {
            profile.model.clone()
        } else {
            log_model.clone()
        };
        log_model = final_model.clone();
        Ok(LlmCallResult {
            text: out,
            model: final_model,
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
