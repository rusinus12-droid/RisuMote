// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt

use std::collections::BTreeMap;

use reqwest::header::CONTENT_TYPE;
use risumote_core::admin::DEFAULT_PORT;
use risumote_core::config::ModelProfile;
use risumote_core::constants::DEFAULT_OPENAI_CHAT_URL;
use serde_json::{json, Map, Value};

use super::sse::{apply_body_intercepter, read_sse_events, to_reqwest_headers};
use super::{LlmCallResult, ProviderCallContext};
use crate::messages::merge_stream_usage;
use crate::providers::RouterError;

const OPENROUTER_CLIENT_TITLE: &str = "RisuMote Remote";

pub(super) fn resolve_openai_endpoint_and_headers(
    profile: &ModelProfile,
    local_port: u16,
) -> (String, BTreeMap<String, String>) {
    let endpoint = if profile.base_url.trim().is_empty() {
        DEFAULT_OPENAI_CHAT_URL.to_string()
    } else {
        profile.base_url.clone()
    };
    let mut headers = BTreeMap::new();
    headers.insert("Content-Type".into(), "application/json".into());
    if !profile.api_key.is_empty() {
        headers.insert(
            "Authorization".into(),
            format!("Bearer {}", profile.api_key),
        );
    }
    if endpoint.contains("openrouter.ai") {
        let p = if local_port > 0 {
            local_port
        } else {
            DEFAULT_PORT
        };
        headers.insert("HTTP-Referer".into(), format!("http://localhost:{p}"));
        headers.insert("X-Title".into(), OPENROUTER_CLIENT_TITLE.into());
    }
    (endpoint, headers)
}

pub(super) fn clean_openai_messages(messages: &[Value]) -> Vec<Value> {
    messages
        .iter()
        .map(|m| {
            let Some(obj) = m.as_object() else {
                return m.clone();
            };
            let mut c = obj.clone();
            c.remove("memo");
            c.remove("data");
            c.remove("_cachePoint");
            Value::Object(c)
        })
        .collect()
}

pub(super) async fn call_openai_compat(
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
    let (endpoint, log_headers) = resolve_openai_endpoint_and_headers(profile, opts.local_port);
    let log_endpoint = endpoint.clone();
    let mut log_body_obj = None;
    let mut log_status = 0u16;
    let mut log_resp_data = None;
    let mut log_model = ctx.log_model.clone();
    let mut did_stream = *ctx.did_stream;

    let res = (async {
        let clean_msgs = clean_openai_messages(messages);
        let mut body = Map::new();
        body.insert("model".into(), json!(profile.model));
        body.insert("messages".into(), Value::Array(clean_msgs));
        body.insert("stream".into(), json!(opts.stream_progress));
        if let Some(t) = temp_val {
            body.insert("temperature".into(), json!(t));
        }
        if let Some(mt) = max_tok_val {
            body.insert("max_tokens".into(), json!(mt.round().max(1.0) as u64));
        }
        let body_val = apply_body_intercepter(opts, Value::Object(body), "openai").await;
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
                        .unwrap_or("OpenAI stream error");
                    stream_err = Some(msg.to_string());
                }
                if let Some(m) = ev.get("model").and_then(|v| v.as_str()) {
                    log_model = m.to_string();
                }
                let u_obj = ev
                    .get("usage")
                    .or_else(|| ev.get("usageMetadata"))
                    .or_else(|| ev.get("message").and_then(|m| m.get("usage")));
                if let Some(u) = u_obj {
                    usage_obj = merge_stream_usage(usage_obj.as_ref(), Some(u));
                }
                if let Some(delta) = ev
                    .get("choices")
                    .and_then(|c| c.get(0))
                    .and_then(|c| c.get("delta"))
                {
                    let c_piece = delta.get("content").and_then(|v| v.as_str()).unwrap_or("");
                    let r_piece = delta
                        .get("reasoning_content")
                        .and_then(|v| v.as_str())
                        .unwrap_or("");
                    if !c_piece.is_empty() {
                        out.push_str(c_piece);
                    }
                    if !r_piece.is_empty() {
                        reasoning_out.push_str(r_piece);
                    }
                    if (!c_piece.is_empty() || !r_piece.is_empty() || u_obj.is_some())
                        && tracker_ref.is_some()
                    {
                        if let Some(g) = tracker_ref {
                            let preview = if reasoning_out.trim().is_empty() {
                                out.clone()
                            } else if out.is_empty() {
                                format!("<thinking>\n{}\n</thinking>\n", reasoning_out.trim())
                            } else {
                                format!("<thinking>\n{}\n</thinking>\n{out}", reasoning_out.trim())
                            };
                            g.progress(&preview, Some(&log_model), usage_obj.as_ref());
                        }
                    }
                } else if u_obj.is_some() {
                    if let Some(g) = tracker_ref {
                        let preview = if reasoning_out.trim().is_empty() {
                            out.clone()
                        } else {
                            format!("<thinking>\n{}\n</thinking>\n{out}", reasoning_out.trim())
                        };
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
            if !reasoning_out.trim().is_empty() {
                out = if out.is_empty() {
                    format!("<thinking>\n{}\n</thinking>", reasoning_out.trim())
                } else {
                    format!("<thinking>\n{}\n</thinking>\n{out}", reasoning_out.trim())
                };
            }
            log_resp_data = Some(json!({
                "model": log_model,
                "usage": usage_obj,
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
                    .unwrap_or_else(|| format!("Upstream HTTP {log_status}"));
                return Err(RouterError::Message(msg));
            }
            out = data
                .get("choices")
                .and_then(|c| c.get(0))
                .and_then(|c| c.get("message"))
                .and_then(|m| m.get("content"))
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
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
