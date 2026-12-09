// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt

use std::collections::BTreeMap;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::{Duration, Instant};

use bytes::Bytes;
use futures_util::stream::Stream;
use risumote_core::config::ModelProfile;
use serde_json::{json, Value};

use super::openai::{clean_openai_messages, resolve_openai_endpoint_and_headers};
use super::sse::{drain_utf8_lines, to_reqwest_headers};
use super::tracking::GenerationGuard;
use super::{record_llm_log, LlmClient, RecordLogArgs};
use crate::logs::{
    safe_json_for_log, truncate_log_text, RequestLogStore, REQUEST_LOG_BODY_CHAR_LIMIT,
    REQUEST_LOG_RESP_CHAR_LIMIT,
};
use crate::messages::{merge_stream_usage, parse_optional_number};

const PASSTHROUGH_TIMEOUT_SECS: u64 = 180;
const HTTP_STATUS_BAD_GATEWAY: u16 = 502;

pub struct PassthroughStreamState {
    inner: Pin<Box<dyn Stream<Item = Result<Bytes, reqwest::Error>> + Send>>,
    sse_buf: Vec<u8>,
    stream_text: String,
    stream_accum_text: String,
    stream_truncated: bool,
    stream_usage: Option<Value>,
    stream_model: String,
    finished: bool,
    stream_err: String,
    started: Instant,
    up_status: u16,
    profile_name: String,
    provider_type: String,
    endpoint: String,
    headers: BTreeMap<String, String>,
    messages: Vec<Value>,
    up_body: Value,
    log_store: Arc<RequestLogStore>,
    lore_entries: Vec<Value>,
    gen_guard: Option<GenerationGuard>,
}

impl PassthroughStreamState {
    fn process_line(&mut self, line: &str) {
        let trimmed = line.trim();
        let Some(rest) = trimmed.strip_prefix("data:") else {
            return;
        };
        let payload = rest.trim();
        if payload.is_empty() || payload == "[DONE]" {
            return;
        }
        let Ok(parsed) = serde_json::from_str::<Value>(payload) else {
            return;
        };
        if let Some(m) = parsed.get("model").and_then(|v| v.as_str()) {
            self.stream_model = m.to_string();
        }
        let u_obj = parsed
            .get("usage")
            .or_else(|| parsed.get("usageMetadata"))
            .or_else(|| parsed.get("message").and_then(|m| m.get("usage")));
        if let Some(u) = u_obj {
            self.stream_usage = merge_stream_usage(self.stream_usage.as_ref(), Some(u));
        }
        let mut piece_str = String::new();
        if let Some(delta) = parsed
            .get("choices")
            .and_then(|c| c.get(0))
            .and_then(|c| c.get("delta"))
        {
            let piece = delta
                .get("content")
                .and_then(|v| v.as_str())
                .or_else(|| delta.get("reasoning_content").and_then(|v| v.as_str()))
                .unwrap_or("");
            if !piece.is_empty() {
                piece_str = piece.to_string();
                self.stream_accum_text.push_str(piece);
                if self.stream_text.len() < REQUEST_LOG_RESP_CHAR_LIMIT {
                    let remain = REQUEST_LOG_RESP_CHAR_LIMIT - self.stream_text.len();
                    if piece.len() > remain {
                        let clipped: String = piece
                            .char_indices()
                            .take_while(|(i, _)| *i < remain)
                            .map(|(_, c)| c)
                            .collect();
                        self.stream_text.push_str(&clipped);
                        self.stream_truncated = true;
                    } else {
                        self.stream_text.push_str(piece);
                    }
                } else {
                    self.stream_truncated = true;
                }
            }
        }
        if (!piece_str.is_empty() || u_obj.is_some()) && self.gen_guard.is_some() {
            if let Some(g) = self.gen_guard.as_ref() {
                g.progress(
                    &self.stream_accum_text,
                    Some(&self.stream_model),
                    self.stream_usage.as_ref(),
                );
            }
        }
    }

    fn flush_log(&mut self, aborted: bool) {
        let resp_full = if self.stream_truncated {
            format!("{}\n... [stream preview truncated]", self.stream_text)
        } else {
            self.stream_text.clone()
        };
        let err_msg = if !self.stream_err.is_empty() {
            self.stream_err.clone()
        } else if aborted {
            "Client disconnected".to_string()
        } else {
            String::new()
        };
        let ok = err_msg.is_empty() && (200..300).contains(&self.up_status);

        if let Some(g) = self.gen_guard.as_mut() {
            g.end(
                ok,
                &self.stream_accum_text,
                Some(&self.stream_model),
                self.stream_usage.as_ref(),
                &err_msg,
            );
        }

        record_llm_log(
            &self.log_store,
            RecordLogArgs {
                source: "proxy".to_string(),
                remote_prompt: false,
                preset_id: "",
                preset_name: "",
                narrative_scope_key: "",
                char_name: "",
                profile: &ModelProfile {
                    name: self.profile_name.clone(),
                    provider_type: self.provider_type.clone(),
                    ..Default::default()
                },
                model: self.stream_model.clone(),
                endpoint: self.endpoint.clone(),
                stream: true,
                status: self.up_status,
                ok,
                duration_ms: self.started.elapsed().as_millis() as u64,
                messages: &self.messages,
                usage_obj: self.stream_usage.clone(),
                headers: &self.headers,
                raw_body_obj: Some(self.up_body.clone()),
                request_json: safe_json_for_log(&self.up_body, REQUEST_LOG_BODY_CHAR_LIMIT),
                response_text: resp_full,
                response_json: String::new(),
                error: err_msg,
            },
            &self.lore_entries,
        );
    }
}

impl Drop for PassthroughStreamState {
    fn drop(&mut self) {
        if !self.finished {
            self.finished = true;
            self.flush_log(true);
        }
    }
}

impl Stream for PassthroughStreamState {
    type Item = Result<Bytes, std::io::Error>;

    fn poll_next(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        let this = self.get_mut();
        match this.inner.as_mut().poll_next(cx) {
            Poll::Ready(Some(Ok(bytes))) => {
                this.sse_buf.extend_from_slice(&bytes);
                let mut lines: Vec<String> = Vec::new();
                drain_utf8_lines(&mut this.sse_buf, |line| lines.push(line.to_string()));
                for line in lines {
                    this.process_line(&line);
                }
                Poll::Ready(Some(Ok(bytes)))
            }
            Poll::Ready(Some(Err(e))) => {
                this.stream_err = e.to_string();
                this.finished = true;
                this.flush_log(false);
                Poll::Ready(Some(Err(std::io::Error::other(e))))
            }
            Poll::Ready(None) => {
                if !this.sse_buf.is_empty() {
                    let rem_bytes = std::mem::take(&mut this.sse_buf);
                    let rem = String::from_utf8_lossy(&rem_bytes);
                    this.process_line(&rem);
                }
                if !this.finished {
                    this.finished = true;
                    this.flush_log(false);
                }
                Poll::Ready(None)
            }
            Poll::Pending => Poll::Pending,
        }
    }
}

pub async fn start_openai_passthrough(
    llm: &LlmClient,
    profile: &ModelProfile,
    req_body: &Value,
    messages: &[Value],
    local_port: u16,
    log_store: Arc<RequestLogStore>,
    lore_entries: Vec<Value>,
) -> Result<PassthroughStreamState, (u16, String)> {
    let (endpoint, headers) = resolve_openai_endpoint_and_headers(profile, local_port);
    let clean_msgs = clean_openai_messages(messages);

    let mut up_map = req_body.as_object().cloned().unwrap_or_default();
    up_map.insert("model".into(), json!(profile.model));
    up_map.insert("messages".into(), Value::Array(clean_msgs));
    up_map.insert("stream".into(), json!(true));
    if let Some(t) = parse_optional_number(Some(&profile.temperature)) {
        up_map.insert("temperature".into(), json!(t));
    }
    if let Some(mt) = parse_optional_number(Some(&profile.max_tokens)) {
        up_map.insert("max_tokens".into(), json!(mt.round().max(1.0) as u64));
    }
    let up_body = Value::Object(up_map);

    let started = Instant::now();
    let mut gen_guard = llm.begin_generation("proxy", profile);
    let resp = match llm
        .http
        .post(&endpoint)
        .headers(to_reqwest_headers(&headers))
        .json(&up_body)
        .timeout(Duration::from_secs(PASSTHROUGH_TIMEOUT_SECS))
        .send()
        .await
    {
        Ok(r) => r,
        Err(e) => {
            let msg = e.to_string();
            if let Some(g) = gen_guard.as_mut() {
                g.end(false, "", Some(&profile.model), None, &msg);
            }
            record_llm_log(
                &log_store,
                RecordLogArgs {
                    source: "proxy".into(),
                    remote_prompt: false,
                    preset_id: "",
                    preset_name: "",
                    narrative_scope_key: "",
                    char_name: "",
                    profile,
                    model: profile.model.clone(),
                    endpoint,
                    stream: true,
                    status: 0,
                    ok: false,
                    duration_ms: started.elapsed().as_millis() as u64,
                    messages,
                    usage_obj: None,
                    headers: &headers,
                    raw_body_obj: Some(up_body.clone()),
                    request_json: safe_json_for_log(&up_body, REQUEST_LOG_BODY_CHAR_LIMIT),
                    response_text: String::new(),
                    response_json: String::new(),
                    error: msg.clone(),
                },
                &lore_entries,
            );
            return Err((HTTP_STATUS_BAD_GATEWAY, msg));
        }
    };

    let status = resp.status().as_u16();
    if !resp.status().is_success() {
        let err_text = resp.text().await.unwrap_or_default();
        let err_msg = if err_text.is_empty() {
            format!("Upstream HTTP {status}")
        } else {
            err_text.clone()
        };
        if let Some(g) = gen_guard.as_mut() {
            g.end(false, "", Some(&profile.model), None, &err_msg);
        }
        record_llm_log(
            &log_store,
            RecordLogArgs {
                source: "proxy".into(),
                remote_prompt: false,
                preset_id: "",
                preset_name: "",
                narrative_scope_key: "",
                char_name: "",
                profile,
                model: profile.model.clone(),
                endpoint,
                stream: true,
                status,
                ok: false,
                duration_ms: started.elapsed().as_millis() as u64,
                messages,
                usage_obj: None,
                headers: &headers,
                raw_body_obj: Some(up_body.clone()),
                request_json: safe_json_for_log(&up_body, REQUEST_LOG_BODY_CHAR_LIMIT),
                response_text: truncate_log_text(&err_text, REQUEST_LOG_RESP_CHAR_LIMIT),
                response_json: String::new(),
                error: err_msg.clone(),
            },
            &lore_entries,
        );
        return Err((status, err_msg));
    }

    Ok(PassthroughStreamState {
        inner: Box::pin(resp.bytes_stream()),
        sse_buf: Vec::new(),
        stream_text: String::new(),
        stream_accum_text: String::new(),
        stream_truncated: false,
        stream_usage: None,
        stream_model: profile.model.clone(),
        finished: false,
        stream_err: String::new(),
        started,
        up_status: status,
        profile_name: profile.name.clone(),
        provider_type: profile.provider_type.clone(),
        endpoint,
        headers,
        messages: messages.to_vec(),
        up_body,
        log_store,
        lore_entries,
        gen_guard,
    })
}
