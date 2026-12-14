// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! LLM provider clients (OpenAI-compat, Anthropic, Gemini) and SSE passthrough.

mod anthropic;
mod gemini;
mod openai;
mod passthrough;
mod sse;
mod tracking;

use std::collections::BTreeMap;
use std::pin::Pin;
use std::sync::Arc;
use std::time::{Duration, Instant};

use reqwest::Client;
use risumote_core::config::ModelProfile;
use serde_json::Value;

use crate::logs::{
    safe_json_for_log, sanitize_log_headers, sanitize_log_messages, truncate_log_text,
    RequestLogInput, RequestLogStore, REQUEST_LOG_BODY_CHAR_LIMIT, REQUEST_LOG_RESP_CHAR_LIMIT,
};
use crate::messages::{map_usage_to_openai, parse_optional_number};
use crate::providers::RouterError;

pub use passthrough::{start_openai_passthrough, PassthroughStreamState};
use tracking::GenerationGuard;
pub use tracking::{
    estimate_output_tokens, extract_completion_tokens, format_provider_label,
    should_track_live_generation, GenerationStartInfo, GenerationTracker,
};

const CONNECT_TIMEOUT_SECS: u64 = 20;
const DEFAULT_CALL_TIMEOUT_MS: u64 = 180_000;
const MIN_CALL_TIMEOUT_MS: u64 = 1_000;

#[derive(Debug, Clone)]
pub struct ExternalProviderResult {
    pub text: String,
    pub model: String,
    pub endpoint: String,
    pub usage: Option<Value>,
}

pub type ExternalProviderFuture<'a> = Pin<
    Box<dyn std::future::Future<Output = Result<ExternalProviderResult, RouterError>> + Send + 'a>,
>;

pub trait ExternalProviderExecutor: Send + Sync {
    fn execute<'a>(
        &'a self,
        profile: &'a ModelProfile,
        messages: &'a [Value],
        opts: &'a LlmCallOptions,
        temperature: Option<f64>,
        max_tokens: Option<f64>,
    ) -> ExternalProviderFuture<'a>;
}

#[derive(Clone)]
pub struct LlmClient {
    http: Client,
    generation_tracker: Option<Arc<dyn GenerationTracker>>,
    external_executor: Option<Arc<dyn ExternalProviderExecutor>>,
}

impl Default for LlmClient {
    fn default() -> Self {
        Self::new()
    }
}

impl LlmClient {
    pub fn new() -> Self {
        let http = Client::builder()
            .connect_timeout(Duration::from_secs(CONNECT_TIMEOUT_SECS))
            .build()
            .expect("build reqwest client");
        Self {
            http,
            generation_tracker: None,
            external_executor: None,
        }
    }

    pub fn with_generation_tracker(tracker: Arc<dyn GenerationTracker>) -> Self {
        let mut client = Self::new();
        client.generation_tracker = Some(tracker);
        client
    }

    pub fn with_external_executor(mut self, exec: Arc<dyn ExternalProviderExecutor>) -> Self {
        self.external_executor = Some(exec);
        self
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
    pub call_mode: String,
    pub top_p: Option<f64>,
    pub min_p: Option<f64>,
    pub top_k: Option<u64>,
    pub frequency_penalty: Option<f64>,
    pub presence_penalty: Option<f64>,
    pub repetition_penalty: Option<f64>,
    pub force_call_params: bool,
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
            .field("call_mode", &self.call_mode)
            .field("top_p", &self.top_p)
            .field("min_p", &self.min_p)
            .field("top_k", &self.top_k)
            .field("frequency_penalty", &self.frequency_penalty)
            .field("presence_penalty", &self.presence_penalty)
            .field("repetition_penalty", &self.repetition_penalty)
            .field("force_call_params", &self.force_call_params)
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

#[derive(Debug, Clone)]
pub struct LlmCallResult {
    pub text: String,
    pub model: String,
    pub usage: Option<Value>,
}

struct ProviderCallContext<'a> {
    pub llm: &'a LlmClient,
    pub profile: &'a ModelProfile,
    pub messages: &'a [Value],
    pub opts: &'a LlmCallOptions,
    pub temp_val: Option<f64>,
    pub max_tok_val: Option<f64>,
    pub timeout: Duration,
    pub tracker_ref: Option<&'a GenerationGuard>,
    pub did_stream: &'a mut bool,
    pub log_endpoint: &'a mut String,
    pub log_headers: &'a mut BTreeMap<String, String>,
    pub log_body_obj: &'a mut Option<Value>,
    pub log_status: &'a mut u16,
    pub log_resp_data: &'a mut Option<Value>,
    pub log_model: &'a mut String,
}

struct RecordLogArgs<'a> {
    pub source: String,
    pub remote_prompt: bool,
    pub preset_id: &'a str,
    pub preset_name: &'a str,
    pub narrative_scope_key: &'a str,
    pub char_name: &'a str,
    pub profile: &'a ModelProfile,
    pub model: String,
    pub endpoint: String,
    pub stream: bool,
    pub status: u16,
    pub ok: bool,
    pub duration_ms: u64,
    pub messages: &'a [Value],
    pub usage_obj: Option<Value>,
    pub headers: &'a BTreeMap<String, String>,
    pub raw_body_obj: Option<Value>,
    pub request_json: String,
    pub response_text: String,
    pub response_json: String,
    pub error: String,
}

fn record_llm_log(log_store: &RequestLogStore, args: RecordLogArgs<'_>, lore_entries: &[Value]) {
    log_store.record(
        RequestLogInput {
            source: args.source,
            remote_prompt: args.remote_prompt,
            preset_id: args.preset_id.to_string(),
            preset_name: args.preset_name.to_string(),
            narrative_scope_key: args.narrative_scope_key.to_string(),
            char_name: args.char_name.to_string(),
            profile_name: args.profile.name.clone(),
            provider_type: args.profile.provider_type.clone(),
            model: args.model,
            endpoint: args.endpoint,
            stream: args.stream,
            status: args.status,
            ok: args.ok,
            duration_ms: args.duration_ms,
            msg_count: args.messages.len(),
            usage: map_usage_to_openai(args.usage_obj.as_ref()),
            headers: sanitize_log_headers(args.headers),
            messages: sanitize_log_messages(args.messages),
            raw_body_obj: args.raw_body_obj,
            raw_usage_obj: args.usage_obj,
            request_json: args.request_json,
            response_text: args.response_text,
            response_json: args.response_json,
            error: args.error,
        },
        lore_entries,
    );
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
    let timeout = Duration::from_millis(
        opts.timeout_ms
            .unwrap_or(DEFAULT_CALL_TIMEOUT_MS)
            .max(MIN_CALL_TIMEOUT_MS),
    );

    let mut log_endpoint = profile.base_url.clone();
    let mut log_headers: BTreeMap<String, String> = BTreeMap::new();
    let mut log_body_obj: Option<Value> = None;
    let mut log_status: u16 = 0;
    let mut log_resp_data: Option<Value> = None;
    let mut log_model = profile.model.clone();
    let mut gen_guard = llm.begin_generation(&source, profile);
    let tracker_ref = gen_guard.as_ref();

    let res: Result<LlmCallResult, RouterError> = if profile.provider_type == "maru" {
        if let Some(exec) = llm.external_executor.as_ref() {
            log_body_obj = Some(serde_json::json!({
                "model": profile.model,
                "messages": messages,
            }));
            match exec
                .execute(profile, messages, opts, temp_val, max_tok_val)
                .await
            {
                Ok(ext) => {
                    log_status = 200;
                    if !ext.endpoint.is_empty() {
                        log_endpoint = ext.endpoint;
                    }
                    if !ext.model.is_empty() {
                        log_model = ext.model.clone();
                    }
                    Ok(LlmCallResult {
                        text: ext.text,
                        model: if ext.model.is_empty() {
                            profile.model.clone()
                        } else {
                            ext.model
                        },
                        usage: ext.usage,
                    })
                }
                Err(e) => {
                    log_status = 502;
                    Err(e)
                }
            }
        } else {
            Err(RouterError::Message(
                "마루 프로바이더 실행기가 초기화되지 않았습니다.".to_string(),
            ))
        }
    } else {
        async {
            if profile.api_key.is_empty() && profile.provider_type != "openai_compat" {
                return Err(RouterError::Message(format!(
                    "프로필 \"{}\"의 API 키가 비어 있습니다.",
                    profile.name
                )));
            }

            let mut ctx = ProviderCallContext {
                llm,
                profile,
                messages,
                opts,
                temp_val,
                max_tok_val,
                timeout,
                tracker_ref,
                did_stream: &mut did_stream,
                log_endpoint: &mut log_endpoint,
                log_headers: &mut log_headers,
                log_body_obj: &mut log_body_obj,
                log_status: &mut log_status,
                log_resp_data: &mut log_resp_data,
                log_model: &mut log_model,
            };

            match profile.provider_type.as_str() {
                "anthropic" => anthropic::call_anthropic(&mut ctx).await,
                "gemini" => gemini::call_gemini(&mut ctx).await,
                _ => openai::call_openai_compat(&mut ctx).await,
            }
        }
        .await
    };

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
            record_llm_log(
                log_store,
                RecordLogArgs {
                    source,
                    remote_prompt: opts.remote_prompt,
                    preset_id: &opts.preset_id,
                    preset_name: &opts.preset_name,
                    narrative_scope_key: &opts.narrative_scope_key,
                    char_name: &opts.char_name,
                    profile,
                    model: ok_res.model.clone(),
                    endpoint: log_endpoint,
                    stream: did_stream,
                    status: log_status,
                    ok: true,
                    duration_ms,
                    messages,
                    usage_obj: ok_res.usage.clone(),
                    headers: &log_headers,
                    raw_body_obj: log_body_obj,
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
            record_llm_log(
                log_store,
                RecordLogArgs {
                    source,
                    remote_prompt: opts.remote_prompt,
                    preset_id: &opts.preset_id,
                    preset_name: &opts.preset_name,
                    narrative_scope_key: &opts.narrative_scope_key,
                    char_name: &opts.char_name,
                    profile,
                    model: log_model,
                    endpoint: log_endpoint,
                    stream: did_stream,
                    status: log_status,
                    ok: false,
                    duration_ms,
                    messages,
                    usage_obj: None,
                    headers: &log_headers,
                    raw_body_obj: log_body_obj,
                    request_json: req_json,
                    response_text: String::new(),
                    response_json: resp_json,
                    error: err_s,
                },
                lore_entries,
            );
        }
    }

    res
}

pub(super) fn neutralize_inner_thinking_tags(s: &str) -> String {
    let Ok(re) =
        regress::Regex::with_flags(r"<(/?)(thinking|thoughts?|think|reasoning)\b([^>]*)>", "i")
    else {
        return s.to_string();
    };
    let mut out = String::with_capacity(s.len());
    let mut last = 0usize;
    for m in re.find_iter(s) {
        if m.start() < last {
            continue;
        }
        out.push_str(&s[last..m.start()]);
        let slash = m.group(1).and_then(|r| s.get(r)).unwrap_or("");
        let tag = m.group(2).and_then(|r| s.get(r)).unwrap_or("");
        let rest = m.group(3).and_then(|r| s.get(r)).unwrap_or("");
        out.push('‹');
        out.push_str(slash);
        out.push_str(tag);
        out.push_str(rest);
        out.push('›');
        last = m.end();
    }
    out.push_str(&s[last..]);
    out
}

pub(super) fn wrap_thinking_output(
    reasoning: &str,
    out: &str,
    trailing_newline_when_empty: bool,
) -> String {
    let trimmed = reasoning.trim();
    if trimmed.is_empty() {
        return out.to_string();
    }
    let safe_reasoning = neutralize_inner_thinking_tags(trimmed);
    if out.is_empty() {
        if trailing_newline_when_empty {
            format!("<thinking>\n{safe_reasoning}\n</thinking>\n")
        } else {
            format!("<thinking>\n{safe_reasoning}\n</thinking>")
        }
    } else {
        format!("<thinking>\n{safe_reasoning}\n</thinking>\n{out}")
    }
}

#[cfg(test)]
mod tests {
    use super::sse::{consume_sse_line, drain_utf8_lines};
    use super::{neutralize_inner_thinking_tags, wrap_thinking_output};

    #[test]
    fn wrap_thinking_output_neutralizes_inner_closing_tags() {
        let wrapped = wrap_thinking_output(
            "plan </thinking> and </Thoughts> done",
            "Story line.",
            false,
        );
        assert!(wrapped.starts_with(
            "<thinking>\nplan ‹/thinking› and ‹/Thoughts› done\n</thinking>\nStory line."
        ));
        assert_eq!(
            neutralize_inner_thinking_tags("a </think> b"),
            "a ‹/think› b"
        );
    }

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
