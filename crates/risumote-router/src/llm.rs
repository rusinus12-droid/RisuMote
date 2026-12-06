// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! LLM provider clients (OpenAI-compat, Anthropic, Gemini) and SSE passthrough.

use std::collections::{BTreeMap, HashSet};
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::{Duration, Instant};

use bytes::Bytes;
use futures_util::stream::Stream;
use futures_util::StreamExt;
use percent_encoding::{utf8_percent_encode, AsciiSet, NON_ALPHANUMERIC};
use reqwest::header::{HeaderMap, HeaderName, HeaderValue, CONTENT_TYPE};
use reqwest::Client;
use risumote_core::config::ModelProfile;
use serde_json::{json, Map, Value};

use crate::logs::{
    safe_json_for_log, sanitize_log_headers, sanitize_log_messages, truncate_log_text,
    RequestLogInput, RequestLogStore, REQUEST_LOG_BODY_CHAR_LIMIT, REQUEST_LOG_RESP_CHAR_LIMIT,
};
use crate::messages::{
    map_usage_to_openai, merge_stream_usage, normalize_turn_messages, parse_optional_number,
};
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

#[derive(Debug, Clone)]
pub struct GenerationStartInfo {
    pub source: String,
    pub provider: String,
    pub profile_name: String,
    pub provider_type: String,
    pub model: String,
}

pub trait GenerationTracker: Send + Sync {
    fn begin_generation(&self, info: GenerationStartInfo) -> u64;
    fn progress_generation(&self, id: u64, text: &str, model: Option<&str>, usage: Option<&Value>);
    fn end_generation(
        &self,
        id: u64,
        ok: bool,
        text: &str,
        model: Option<&str>,
        usage: Option<&Value>,
        error: &str,
    );
}

pub fn estimate_output_tokens(text: &str) -> u64 {
    if text.is_empty() {
        return 0;
    }
    let mut total_utf16 = 0usize;
    let mut cjk_count = 0usize;
    for cu in text.encode_utf16() {
        total_utf16 += 1;
        if (0x3000..=0x9FFF).contains(&cu)
            || (0xAC00..=0xD7AF).contains(&cu)
            || (0xF900..=0xFAFF).contains(&cu)
        {
            cjk_count += 1;
        }
    }
    let other_count = total_utf16.saturating_sub(cjk_count);
    (((cjk_count as f64) * 1.15) + ((other_count as f64) / 3.8))
        .round()
        .max(1.0) as u64
}

pub fn extract_completion_tokens(usage: Option<&Value>) -> Option<u64> {
    let u = usage?.as_object()?;
    for key in ["completion_tokens", "output_tokens", "candidatesTokenCount"] {
        if let Some(v) = u.get(key) {
            let n = v
                .as_u64()
                .or_else(|| v.as_f64().map(|f| f.max(0.0).round() as u64))
                .unwrap_or(0);
            return Some(n);
        }
    }
    None
}

pub fn should_track_live_generation(source: &str) -> bool {
    source != "translate" && source != "tts" && source != "tts_parse"
}

pub fn format_provider_label(profile: &ModelProfile) -> String {
    let pt = profile.provider_type.to_ascii_lowercase();
    if pt == "anthropic" {
        return "Anthropic".to_string();
    }
    if pt == "gemini" {
        return "Gemini".to_string();
    }
    let raw_url = profile.base_url.trim();
    if !raw_url.is_empty() {
        let with_scheme = if raw_url.contains("://") {
            raw_url.to_string()
        } else {
            format!("http://{raw_url}")
        };
        if let Ok(u) = url::Url::parse(&with_scheme) {
            if let Some(h_raw) = u.host_str() {
                let h = h_raw.to_ascii_lowercase();
                if h.contains("openrouter.ai") {
                    return "OpenRouter".to_string();
                }
                if h == "api.openai.com" {
                    return "OpenAI".to_string();
                }
                if h.contains("deepseek.com") {
                    return "DeepSeek".to_string();
                }
                if h.contains("anthropic.com") {
                    return "Anthropic".to_string();
                }
                if h.contains("generativelanguage.googleapis.com") {
                    return "Gemini".to_string();
                }
                if h.contains("ollama.com") || u.port() == Some(11434) {
                    return "Ollama".to_string();
                }
                if h == "api.x.ai" {
                    return "xAI".to_string();
                }
                if h == "api.groq.com" {
                    return "Groq".to_string();
                }
                if h.contains("together.xyz") {
                    return "Together".to_string();
                }
                if h.contains("mistral.ai") {
                    return "Mistral".to_string();
                }
                if h == "127.0.0.1" || h == "localhost" || h == "::1" {
                    if !profile.name.is_empty() {
                        return profile.name.clone();
                    }
                    return h_raw.to_string();
                }
                return h_raw.to_string();
            }
        }
    }
    if !profile.name.is_empty() {
        profile.name.clone()
    } else {
        "OpenAI-Compat".to_string()
    }
}

struct GenerationGuard {
    tracker: Arc<dyn GenerationTracker>,
    id: u64,
    finished: bool,
}

impl GenerationGuard {
    fn progress(&self, text: &str, model: Option<&str>, usage: Option<&Value>) {
        if !self.finished {
            self.tracker
                .progress_generation(self.id, text, model, usage);
        }
    }

    fn end(
        &mut self,
        ok: bool,
        text: &str,
        model: Option<&str>,
        usage: Option<&Value>,
        error: &str,
    ) {
        if self.finished {
            return;
        }
        self.finished = true;
        self.tracker
            .end_generation(self.id, ok, text, model, usage, error);
    }
}

impl Drop for GenerationGuard {
    fn drop(&mut self) {
        if !self.finished {
            self.finished = true;
            self.tracker
                .end_generation(self.id, false, "", None, None, "요청이 취소되었습니다.");
        }
    }
}

#[derive(Clone)]
pub struct LlmClient {
    http: Client,
    generation_tracker: Option<Arc<dyn GenerationTracker>>,
}

impl Default for LlmClient {
    fn default() -> Self {
        Self::new()
    }
}

impl LlmClient {
    pub fn new() -> Self {
        let http = Client::builder()
            .connect_timeout(Duration::from_secs(20))
            .build()
            .expect("build reqwest client");
        Self {
            http,
            generation_tracker: None,
        }
    }

    pub fn with_generation_tracker(tracker: Arc<dyn GenerationTracker>) -> Self {
        let mut client = Self::new();
        client.generation_tracker = Some(tracker);
        client
    }

    fn begin_generation(&self, source: &str, profile: &ModelProfile) -> Option<GenerationGuard> {
        let tracker = self.generation_tracker.as_ref()?.clone();
        if !should_track_live_generation(source) {
            return None;
        }
        let id = tracker.begin_generation(GenerationStartInfo {
            source: source.to_string(),
            provider: format_provider_label(profile),
            profile_name: profile.name.clone(),
            provider_type: profile.provider_type.clone(),
            model: profile.model.clone(),
        });
        Some(GenerationGuard {
            tracker,
            id,
            finished: false,
        })
    }

    pub fn http(&self) -> &Client {
        &self.http
    }
}

pub type BodyIntercepterFn = std::sync::Arc<
    dyn Fn(Value, String) -> Pin<Box<dyn std::future::Future<Output = Value> + Send>> + Send + Sync,
>;

#[derive(Clone, Default)]
pub struct LlmCallOptions {
    pub source: String,
    pub stream: bool,
    pub stream_progress: bool,
    pub force_temperature: Option<f64>,
    pub force_max_tokens: Option<f64>,
    pub temperature: Option<f64>,
    pub max_tokens: Option<f64>,
    pub preset_temperature: Option<f64>,
    pub preset_max_tokens: Option<f64>,
    pub timeout_ms: Option<u64>,
    pub remote_prompt: bool,
    pub preset_id: String,
    pub preset_name: String,
    pub narrative_scope_key: String,
    pub char_name: String,
    pub local_port: u16,
    pub intercept_body: Option<BodyIntercepterFn>,
}

impl std::fmt::Debug for LlmCallOptions {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LlmCallOptions")
            .field("source", &self.source)
            .field("stream", &self.stream)
            .field("stream_progress", &self.stream_progress)
            .field("force_temperature", &self.force_temperature)
            .field("force_max_tokens", &self.force_max_tokens)
            .field("temperature", &self.temperature)
            .field("max_tokens", &self.max_tokens)
            .field("preset_temperature", &self.preset_temperature)
            .field("preset_max_tokens", &self.preset_max_tokens)
            .field("timeout_ms", &self.timeout_ms)
            .field("remote_prompt", &self.remote_prompt)
            .field("preset_id", &self.preset_id)
            .field("preset_name", &self.preset_name)
            .field("narrative_scope_key", &self.narrative_scope_key)
            .field("char_name", &self.char_name)
            .field("local_port", &self.local_port)
            .field(
                "intercept_body",
                &if self.intercept_body.is_some() {
                    "<some>"
                } else {
                    "<none>"
                },
            )
            .finish()
    }
}

async fn apply_body_intercepter(opts: &LlmCallOptions, body: Value, provider_kind: &str) -> Value {
    let Some(ref cb) = opts.intercept_body else {
        return body;
    };
    let next = cb(body.clone(), provider_kind.to_string()).await;
    if next.is_object() {
        next
    } else {
        body
    }
}

#[derive(Debug, Clone)]
pub struct LlmCallResult {
    pub text: String,
    pub model: String,
    pub usage: Option<Value>,
}

fn to_reqwest_headers(map: &BTreeMap<String, String>) -> HeaderMap {
    let mut out = HeaderMap::new();
    for (k, v) in map {
        if let (Ok(hn), Ok(hv)) = (
            HeaderName::from_bytes(k.as_bytes()),
            HeaderValue::from_str(v),
        ) {
            out.insert(hn, hv);
        }
    }
    out
}

fn drain_utf8_lines(raw_buf: &mut Vec<u8>, mut on_line: impl FnMut(&str)) {
    while let Some(nl_pos) = raw_buf.iter().position(|&b| b == b'\n') {
        let mut line_bytes: Vec<u8> = raw_buf.drain(..=nl_pos).collect();
        while matches!(line_bytes.last(), Some(b'\n' | b'\r')) {
            line_bytes.pop();
        }
        let line = String::from_utf8_lossy(&line_bytes);
        on_line(&line);
    }
}

fn consume_sse_line<F: FnMut(Value)>(raw_line: &str, on_event: &mut F) {
    let line = raw_line.trim();
    let Some(rest) = line.strip_prefix("data:") else {
        return;
    };
    let payload = rest.trim();
    if payload.is_empty() || payload == "[DONE]" {
        return;
    }
    if let Ok(parsed) = serde_json::from_str::<Value>(payload) {
        on_event(parsed);
    }
}

async fn read_sse_events<F>(resp: reqwest::Response, mut on_event: F) -> Result<(), String>
where
    F: FnMut(Value),
{
    let mut stream = resp.bytes_stream();
    let mut raw_buf: Vec<u8> = Vec::new();

    while let Some(chunk) = stream.next().await {
        let bytes = chunk.map_err(|e| e.to_string())?;
        raw_buf.extend_from_slice(&bytes);
        drain_utf8_lines(&mut raw_buf, |line| consume_sse_line(line, &mut on_event));
    }
    if !raw_buf.is_empty() {
        let line = String::from_utf8_lossy(&raw_buf);
        consume_sse_line(&line, &mut on_event);
    }
    Ok(())
}

pub async fn call_llm_non_stream(
    llm: &LlmClient,
    profile: &ModelProfile,
    messages: &[Value],
    opts: &LlmCallOptions,
    log_store: &RequestLogStore,
    lore_entries: &[Value],
) -> Result<LlmCallResult, RouterError> {
    let started = Instant::now();
    let source = if opts.source.is_empty() {
        "llm".to_string()
    } else {
        opts.source.clone()
    };
    let mut did_stream = opts.stream;
    let temp_val = opts
        .force_temperature
        .or_else(|| parse_optional_number(Some(&profile.temperature)))
        .or(opts.temperature)
        .or(opts.preset_temperature);
    let max_tok_val = opts
        .force_max_tokens
        .or_else(|| parse_optional_number(Some(&profile.max_tokens)))
        .or(opts.max_tokens)
        .or(opts.preset_max_tokens);
    let timeout = Duration::from_millis(opts.timeout_ms.unwrap_or(180_000).max(1_000));

    let mut log_endpoint = profile.base_url.clone();
    let mut log_headers: BTreeMap<String, String> = BTreeMap::new();
    let mut log_body_obj: Option<Value> = None;
    let mut log_status: u16 = 0;
    let mut log_resp_data: Option<Value> = None;
    let mut log_model = profile.model.clone();
    let mut gen_guard = llm.begin_generation(&source, profile);
    let tracker_ref = gen_guard.as_ref();

    let res: Result<LlmCallResult, RouterError> = async {
        if profile.api_key.is_empty() && profile.provider_type != "openai_compat" {
            return Err(RouterError::Message(format!(
                "프로필 \"{}\"의 API 키가 비어 있습니다.",
                profile.name
            )));
        }

        match profile.provider_type.as_str() {
            "anthropic" => {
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
                    let start = all_marked.len().saturating_sub(4);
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
                                if let Some(prev_obj) =
                                    collapsed.last_mut().and_then(|v| v.as_object_mut())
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
                        .unwrap_or(4096)),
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
                    "https://api.anthropic.com/v1/messages".to_string()
                } else {
                    profile.base_url.clone()
                };
                log_headers.insert("Content-Type".into(), "application/json".into());
                log_headers.insert("x-api-key".into(), profile.api_key.clone());
                log_headers.insert("anthropic-version".into(), "2023-06-01".into());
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
            }
            "gemini" => {
                let base = if profile.base_url.trim().is_empty() {
                    "https://generativelanguage.googleapis.com/v1beta"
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
                                if let Some(t) = p.get("text").and_then(|v| v.as_str()) {
                                    out.push_str(t);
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
                            if !out.is_empty() || usage_obj.is_some() {
                                g.progress(&out, Some(&log_model), usage_obj.as_ref());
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
                            if let Some(t) = p.get("text").and_then(|v| v.as_str()) {
                                out.push_str(t);
                            }
                        }
                    }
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
            }
            _ => {
                let endpoint = if profile.base_url.trim().is_empty() {
                    "https://api.openai.com/v1/chat/completions".to_string()
                } else {
                    profile.base_url.clone()
                };
                log_endpoint = endpoint.clone();
                log_headers.insert("Content-Type".into(), "application/json".into());
                if !profile.api_key.is_empty() {
                    log_headers.insert(
                        "Authorization".into(),
                        format!("Bearer {}", profile.api_key),
                    );
                }
                if endpoint.contains("openrouter.ai") {
                    let p = if opts.local_port > 0 {
                        opts.local_port
                    } else {
                        8787
                    };
                    log_headers.insert("HTTP-Referer".into(), format!("http://localhost:{p}"));
                    log_headers.insert("X-Title".into(), "RisuMote Remote".into());
                }

                let clean_msgs: Vec<Value> = messages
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
                    .collect();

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
                            let c_piece =
                                delta.get("content").and_then(|v| v.as_str()).unwrap_or("");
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
                                        format!(
                                            "<thinking>\n{}\n</thinking>\n",
                                            reasoning_out.trim()
                                        )
                                    } else {
                                        format!(
                                            "<thinking>\n{}\n</thinking>\n{out}",
                                            reasoning_out.trim()
                                        )
                                    };
                                    g.progress(&preview, Some(&log_model), usage_obj.as_ref());
                                }
                            }
                        } else if u_obj.is_some() {
                            if let Some(g) = tracker_ref {
                                let preview = if reasoning_out.trim().is_empty() {
                                    out.clone()
                                } else {
                                    format!(
                                        "<thinking>\n{}\n</thinking>\n{out}",
                                        reasoning_out.trim()
                                    )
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
            }
        }
    }
    .await;

    let duration_ms = started.elapsed().as_millis() as u64;
    let req_json = log_body_obj
        .as_ref()
        .map(|b| safe_json_for_log(b, REQUEST_LOG_BODY_CHAR_LIMIT))
        .unwrap_or_default();
    let resp_json = log_resp_data
        .as_ref()
        .map(|r| safe_json_for_log(r, REQUEST_LOG_RESP_CHAR_LIMIT))
        .unwrap_or_default();

    match &res {
        Ok(ok_res) => {
            if let Some(g) = gen_guard.as_mut() {
                g.end(
                    true,
                    &ok_res.text,
                    Some(&ok_res.model),
                    ok_res.usage.as_ref(),
                    "",
                );
            }
            log_store.record(
                RequestLogInput {
                    source,
                    remote_prompt: opts.remote_prompt,
                    preset_id: opts.preset_id.clone(),
                    preset_name: opts.preset_name.clone(),
                    narrative_scope_key: opts.narrative_scope_key.clone(),
                    char_name: opts.char_name.clone(),
                    profile_name: profile.name.clone(),
                    provider_type: profile.provider_type.clone(),
                    model: ok_res.model.clone(),
                    endpoint: log_endpoint,
                    stream: did_stream,
                    status: log_status,
                    ok: true,
                    duration_ms,
                    msg_count: messages.len(),
                    usage: map_usage_to_openai(ok_res.usage.as_ref()),
                    headers: sanitize_log_headers(&log_headers),
                    messages: sanitize_log_messages(messages),
                    raw_body_obj: log_body_obj,
                    raw_usage_obj: ok_res.usage.clone(),
                    request_json: req_json,
                    response_text: truncate_log_text(&ok_res.text, REQUEST_LOG_RESP_CHAR_LIMIT),
                    response_json: resp_json,
                    error: String::new(),
                },
                lore_entries,
            );
        }
        Err(err) => {
            let err_s = err.to_string();
            if let Some(g) = gen_guard.as_mut() {
                g.end(false, "", Some(&log_model), None, &err_s);
            }
            log_store.record(
                RequestLogInput {
                    source,
                    remote_prompt: opts.remote_prompt,
                    preset_id: opts.preset_id.clone(),
                    preset_name: opts.preset_name.clone(),
                    narrative_scope_key: opts.narrative_scope_key.clone(),
                    char_name: opts.char_name.clone(),
                    profile_name: profile.name.clone(),
                    provider_type: profile.provider_type.clone(),
                    model: log_model,
                    endpoint: log_endpoint,
                    stream: did_stream,
                    status: log_status,
                    ok: false,
                    duration_ms,
                    msg_count: messages.len(),
                    usage: map_usage_to_openai(None),
                    headers: sanitize_log_headers(&log_headers),
                    messages: sanitize_log_messages(messages),
                    raw_body_obj: log_body_obj,
                    raw_usage_obj: None,
                    request_json: req_json,
                    response_text: String::new(),
                    response_json: resp_json,
                    error: err.to_string(),
                },
                lore_entries,
            );
        }
    }

    res
}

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

        self.log_store.record(
            RequestLogInput {
                source: "proxy".to_string(),
                remote_prompt: false,
                preset_id: String::new(),
                preset_name: String::new(),
                narrative_scope_key: String::new(),
                char_name: String::new(),
                profile_name: self.profile_name.clone(),
                provider_type: self.provider_type.clone(),
                model: self.stream_model.clone(),
                endpoint: self.endpoint.clone(),
                stream: true,
                status: self.up_status,
                ok,
                duration_ms: self.started.elapsed().as_millis() as u64,
                msg_count: self.messages.len(),
                usage: map_usage_to_openai(self.stream_usage.as_ref()),
                headers: sanitize_log_headers(&self.headers),
                messages: sanitize_log_messages(&self.messages),
                raw_body_obj: Some(self.up_body.clone()),
                raw_usage_obj: self.stream_usage.clone(),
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
    let endpoint = if profile.base_url.trim().is_empty() {
        "https://api.openai.com/v1/chat/completions".to_string()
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
        let p = if local_port > 0 { local_port } else { 8787 };
        headers.insert("HTTP-Referer".into(), format!("http://localhost:{p}"));
        headers.insert("X-Title".into(), "RisuMote Remote".into());
    }

    let clean_msgs: Vec<Value> = messages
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
        .collect();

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
        .timeout(Duration::from_secs(180))
        .send()
        .await
    {
        Ok(r) => r,
        Err(e) => {
            let msg = e.to_string();
            if let Some(g) = gen_guard.as_mut() {
                g.end(false, "", Some(&profile.model), None, &msg);
            }
            log_store.record(
                RequestLogInput {
                    source: "proxy".into(),
                    remote_prompt: false,
                    preset_id: String::new(),
                    preset_name: String::new(),
                    narrative_scope_key: String::new(),
                    char_name: String::new(),
                    profile_name: profile.name.clone(),
                    provider_type: profile.provider_type.clone(),
                    model: profile.model.clone(),
                    endpoint,
                    stream: true,
                    status: 0,
                    ok: false,
                    duration_ms: started.elapsed().as_millis() as u64,
                    msg_count: messages.len(),
                    usage: map_usage_to_openai(None),
                    headers: sanitize_log_headers(&headers),
                    messages: sanitize_log_messages(messages),
                    raw_body_obj: Some(up_body.clone()),
                    raw_usage_obj: None,
                    request_json: safe_json_for_log(&up_body, REQUEST_LOG_BODY_CHAR_LIMIT),
                    response_text: String::new(),
                    response_json: String::new(),
                    error: msg.clone(),
                },
                &lore_entries,
            );
            return Err((502, msg));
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
        log_store.record(
            RequestLogInput {
                source: "proxy".into(),
                remote_prompt: false,
                preset_id: String::new(),
                preset_name: String::new(),
                narrative_scope_key: String::new(),
                char_name: String::new(),
                profile_name: profile.name.clone(),
                provider_type: profile.provider_type.clone(),
                model: profile.model.clone(),
                endpoint,
                stream: true,
                status,
                ok: false,
                duration_ms: started.elapsed().as_millis() as u64,
                msg_count: messages.len(),
                usage: map_usage_to_openai(None),
                headers: sanitize_log_headers(&headers),
                messages: sanitize_log_messages(messages),
                raw_body_obj: Some(up_body.clone()),
                raw_usage_obj: None,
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drain_utf8_lines_preserves_split_multibyte_korean() {
        let sse = "data: {\"choices\":[{\"delta\":{\"content\":\"가나다라\"}}]}\n\n";
        let bytes = sse.as_bytes();
        // Split right inside the 3-byte UTF-8 sequence of '가'
        let split_at = sse.find("가나다라").unwrap() + 1;
        let mut raw_buf = Vec::new();
        let mut collected = String::new();
        for chunk in [&bytes[..split_at], &bytes[split_at..]] {
            raw_buf.extend_from_slice(chunk);
            drain_utf8_lines(&mut raw_buf, |line| {
                consume_sse_line(line, &mut |ev| {
                    if let Some(s) = ev["choices"][0]["delta"]["content"].as_str() {
                        collected.push_str(s);
                    }
                });
            });
        }
        assert_eq!(collected, "가나다라");
        assert!(!collected.contains('\u{FFFD}'));
    }
}
