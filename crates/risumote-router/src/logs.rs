// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! Request logging, secret redaction, and Prompt Cache Guard integration.

use std::collections::{BTreeMap, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{OnceLock, RwLock};

use rand::RngCore;
use regress::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use crate::cache_guard::{
    build_cache_guard_session_summary, recompute_request_logs_cache_guard,
    summarize_cache_guard_for_list,
};
use crate::messages::OpenAiUsage;

pub const REQUEST_LOG_MAX: usize = 40;
pub const REQUEST_LOG_MSG_CHAR_LIMIT: usize = 40_000;
pub const REQUEST_LOG_BODY_CHAR_LIMIT: usize = 140_000;
pub const REQUEST_LOG_RESP_CHAR_LIMIT: usize = 80_000;

pub use risumote_core::iso_utc_now;

pub fn truncate_log_text(val: &str, max_len: usize) -> String {
    if max_len == 0 {
        return val.to_string();
    }
    let char_count = val.chars().count();
    if char_count <= max_len {
        return val.to_string();
    }
    let head: String = val.chars().take(max_len).collect();
    let overflow = char_count - max_len;
    format!("{head}\n... [truncated {overflow} chars]")
}

pub fn strip_data_uri_base64(val: &str) -> String {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| {
        Regex::with_flags(r"data:[a-z0-9.+/-]+;base64,[A-Za-z0-9+/=]{128,}", "i")
            .expect("valid data uri regex")
    });
    let mut out = String::with_capacity(val.len());
    let mut last = 0usize;
    for m in re.find_iter(val) {
        out.push_str(&val[last..m.start()]);
        out.push_str("[base64 media omitted]");
        last = m.end();
    }
    out.push_str(&val[last..]);
    out
}

pub fn redact_url_secrets(raw: &str) -> String {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| {
        Regex::with_flags(
            r"([?&](?:api_?)?(?:key|token|access_token|refresh_token)=)([^&\s\x22\x27]+)",
            "i",
        )
        .expect("valid url secret regex")
    });
    let mut out = String::with_capacity(raw.len());
    let mut last = 0usize;
    for m in re.find_iter(raw) {
        out.push_str(&raw[last..m.start()]);
        if let Some(prefix_range) = m.group(1) {
            if let Some(prefix) = raw.get(prefix_range) {
                out.push_str(prefix);
                out.push_str("[REDACTED]");
                last = m.end();
                continue;
            }
        }
        out.push_str("[REDACTED]");
        last = m.end();
    }
    out.push_str(&raw[last..]);
    out
}

pub fn sanitize_log_headers(headers: &BTreeMap<String, String>) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for (k, v) in headers {
        let lower = k.to_ascii_lowercase();
        let is_secret = matches!(
            lower.as_str(),
            "authorization"
                | "proxy-authorization"
                | "x-api-key"
                | "api-key"
                | "x-goog-api-key"
                | "x-risumote-token"
                | "x-risustand-token"
                | "cookie"
                | "set-cookie"
        );
        if is_secret {
            let trimmed = v.trim_start();
            let redacted = if trimmed
                .get(..7)
                .is_some_and(|prefix| prefix.eq_ignore_ascii_case("bearer "))
            {
                "Bearer [REDACTED]"
            } else {
                "[REDACTED]"
            };
            out.insert(k.clone(), redacted.to_string());
        } else {
            out.insert(k.clone(), v.clone());
        }
    }
    out
}

fn flatten_message_content_for_log(content: Option<&Value>) -> String {
    match content {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(s)) => s.clone(),
        Some(Value::Array(arr)) => arr
            .iter()
            .map(|part| {
                if let Some(s) = part.as_str() {
                    return s.to_string();
                }
                let Some(obj) = part.as_object() else {
                    return part.to_string();
                };
                if let Some(t) = obj.get("text").and_then(|v| v.as_str()) {
                    return t.to_string();
                }
                if obj.get("type").and_then(|v| v.as_str()) == Some("image_url") {
                    if let Some(iu) = obj.get("image_url") {
                        let url = iu
                            .as_str()
                            .or_else(|| iu.get("url").and_then(|v| v.as_str()))
                            .unwrap_or("");
                        let stripped = strip_data_uri_base64(url);
                        let snip: String = stripped.chars().take(120).collect();
                        return format!("[image: {snip}]");
                    }
                }
                safe_json_for_log(part, 2000)
            })
            .collect::<Vec<_>>()
            .join("\n"),
        Some(obj @ Value::Object(_)) => safe_json_for_log(obj, REQUEST_LOG_MSG_CHAR_LIMIT),
        Some(other) => other.to_string(),
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SanitizedLogMessage {
    pub role: String,
    pub content: String,
}

pub fn sanitize_log_messages(messages: &[Value]) -> Vec<SanitizedLogMessage> {
    messages
        .iter()
        .take(200)
        .map(|m| {
            let role = m
                .get("role")
                .and_then(|v| v.as_str())
                .unwrap_or("user")
                .to_string();
            let flat = flatten_message_content_for_log(m.get("content"));
            SanitizedLogMessage {
                role,
                content: truncate_log_text(
                    &strip_data_uri_base64(&flat),
                    REQUEST_LOG_MSG_CHAR_LIMIT,
                ),
            }
        })
        .collect()
}

fn is_secret_json_key(key: &str) -> bool {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| {
        Regex::with_flags(
            r"^(?:api[_-]?key|.*secret.*|.*password.*|authorization|x-api-key|x-goog-api-key|auth_?token|access_?token|refresh_?token|risumote_?token|risustand_?token)$",
            "i",
        )
        .expect("valid secret key regex")
    });
    re.find(key).is_some()
}

fn redact_json_value(val: &Value) -> Value {
    match val {
        Value::Object(map) => {
            let mut out = Map::with_capacity(map.len());
            for (k, v) in map {
                if is_secret_json_key(k) {
                    out.insert(k.clone(), Value::String("[REDACTED]".to_string()));
                } else {
                    out.insert(k.clone(), redact_json_value(v));
                }
            }
            Value::Object(out)
        }
        Value::Array(arr) => Value::Array(arr.iter().map(redact_json_value).collect()),
        Value::String(s) => {
            let trimmed = s.trim_start();
            if trimmed
                .get(..7)
                .is_some_and(|p| p.eq_ignore_ascii_case("bearer "))
                && !trimmed[7..].trim().is_empty()
            {
                Value::String("Bearer [REDACTED]".to_string())
            } else {
                Value::String(strip_data_uri_base64(s))
            }
        }
        other => other.clone(),
    }
}

pub fn safe_json_for_log(obj: &Value, max_len: usize) -> String {
    if obj.is_null() {
        return String::new();
    }
    let redacted = redact_json_value(obj);
    let Ok(pretty) = serde_json::to_string_pretty(&redacted) else {
        return String::new();
    };
    truncate_log_text(&pretty, max_len)
}

#[derive(Debug, Clone)]
pub struct RequestLogInput {
    pub source: String,
    pub remote_prompt: bool,
    pub preset_id: String,
    pub preset_name: String,
    pub narrative_scope_key: String,
    pub char_name: String,
    pub profile_name: String,
    pub provider_type: String,
    pub model: String,
    pub endpoint: String,
    pub stream: bool,
    pub status: u16,
    pub ok: bool,
    pub duration_ms: u64,
    pub msg_count: usize,
    pub usage: OpenAiUsage,
    pub headers: BTreeMap<String, String>,
    pub messages: Vec<SanitizedLogMessage>,
    pub raw_body_obj: Option<Value>,
    pub raw_usage_obj: Option<Value>,
    pub request_json: String,
    pub response_text: String,
    pub response_json: String,
    pub error: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RequestLogEntry {
    pub id: String,
    pub at: String,
    pub source: String,
    pub remote_prompt: bool,
    pub preset_id: String,
    pub preset_name: String,
    pub narrative_scope_key: String,
    pub char_name: String,
    pub profile_name: String,
    pub provider_type: String,
    pub model: String,
    pub endpoint: String,
    pub stream: bool,
    pub status: u16,
    pub ok: bool,
    pub duration_ms: u64,
    pub msg_count: usize,
    pub usage: OpenAiUsage,
    pub headers: BTreeMap<String, String>,
    pub messages: Vec<SanitizedLogMessage>,
    #[serde(skip)]
    pub raw_body_obj: Option<Value>,
    #[serde(skip)]
    pub raw_usage_obj: Option<Value>,
    pub request_json: String,
    pub response_text: String,
    pub response_json: String,
    pub error: String,
    pub cache_guard: Option<Value>,
}

pub struct RequestLogStore {
    seq: AtomicU64,
    logs: RwLock<VecDeque<RequestLogEntry>>,
}

impl Default for RequestLogStore {
    fn default() -> Self {
        Self::new()
    }
}

impl RequestLogStore {
    pub fn new() -> Self {
        Self {
            seq: AtomicU64::new(0),
            logs: RwLock::new(VecDeque::new()),
        }
    }

    pub fn record(&self, input: RequestLogInput, lore_entries: &[Value]) -> RequestLogEntry {
        let seq = self.seq.fetch_add(1, Ordering::Relaxed) + 1;
        let mut rnd = [0u8; 3];
        rand::thread_rng().fill_bytes(&mut rnd);
        let id = format!("req-{seq}-{}", hex::encode(rnd));

        let entry = RequestLogEntry {
            id,
            at: iso_utc_now(),
            source: if input.source.is_empty() {
                "llm".to_string()
            } else {
                input.source
            },
            remote_prompt: input.remote_prompt,
            preset_id: input.preset_id,
            preset_name: input.preset_name,
            narrative_scope_key: input.narrative_scope_key,
            char_name: input.char_name,
            profile_name: input.profile_name,
            provider_type: if input.provider_type.is_empty() {
                "openai_compat".to_string()
            } else {
                input.provider_type
            },
            model: input.model,
            endpoint: redact_url_secrets(&input.endpoint),
            stream: input.stream,
            status: input.status,
            ok: input.ok,
            duration_ms: input.duration_ms,
            msg_count: input.msg_count,
            usage: input.usage,
            headers: input.headers,
            messages: input.messages,
            raw_body_obj: input.raw_body_obj,
            raw_usage_obj: input.raw_usage_obj,
            request_json: input.request_json,
            response_text: input.response_text,
            response_json: input.response_json,
            error: redact_url_secrets(&input.error),
            cache_guard: None,
        };

        let mut guard = self.logs.write().expect("logs lock poisoned");
        guard.push_front(entry);
        while guard.len() > REQUEST_LOG_MAX {
            guard.pop_back();
        }
        recompute_request_logs_cache_guard(&mut guard, lore_entries);
        guard.front().cloned().expect("just pushed")
    }

    pub fn list_with_summary(&self, lore_entries: &[Value]) -> (Value, Vec<Value>) {
        let mut guard = self.logs.write().expect("logs lock poisoned");
        let summary = recompute_request_logs_cache_guard(&mut guard, lore_entries);
        let list = guard.iter().map(summarize_request_log).collect();
        (summary, list)
    }

    pub fn clear(&self) -> Value {
        let mut guard = self.logs.write().expect("logs lock poisoned");
        guard.clear();
        build_cache_guard_session_summary(&guard)
    }

    pub fn get_detail(&self, id: &str, lore_entries: &[Value]) -> Option<Value> {
        let mut guard = self.logs.write().expect("logs lock poisoned");
        recompute_request_logs_cache_guard(&mut guard, lore_entries);
        guard
            .iter()
            .find(|item| item.id == id)
            .and_then(|e| serde_json::to_value(e).ok())
    }
}

pub fn summarize_request_log(entry: &RequestLogEntry) -> Value {
    let preview_src = if !entry.error.is_empty() {
        format!("오류: {}", entry.error)
    } else {
        entry.response_text.clone()
    };
    let collapsed: String = preview_src
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(160)
        .collect();
    json!({
        "id": entry.id,
        "at": entry.at,
        "source": entry.source,
        "remotePrompt": entry.remote_prompt,
        "presetId": entry.preset_id,
        "presetName": entry.preset_name,
        "narrativeScopeKey": entry.narrative_scope_key,
        "charName": entry.char_name,
        "profileName": entry.profile_name,
        "providerType": entry.provider_type,
        "model": entry.model,
        "endpoint": entry.endpoint,
        "stream": entry.stream,
        "status": entry.status,
        "ok": entry.ok,
        "durationMs": entry.duration_ms,
        "msgCount": entry.msg_count,
        "usage": entry.usage,
        "error": entry.error,
        "responsePreview": collapsed,
        "cacheGuard": summarize_cache_guard_for_list(entry.cache_guard.as_ref()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redacts_headers_and_json_secrets() {
        let mut hdrs = BTreeMap::new();
        hdrs.insert("Authorization".into(), "Bearer sk-123456".into());
        hdrs.insert("x-api-key".into(), "ant-secret".into());
        hdrs.insert("Content-Type".into(), "application/json".into());
        let san = sanitize_log_headers(&hdrs);
        assert_eq!(san["Authorization"], "Bearer [REDACTED]");
        assert_eq!(san["x-api-key"], "[REDACTED]");
        assert_eq!(san["Content-Type"], "application/json");

        let j = safe_json_for_log(&json!({ "apiKey": "sk-secret", "model": "gpt-4.1" }), 5000);
        assert!(!j.contains("sk-secret"));
        assert!(j.contains("[REDACTED]"));
        assert!(j.contains("gpt-4.1"));
    }
}
