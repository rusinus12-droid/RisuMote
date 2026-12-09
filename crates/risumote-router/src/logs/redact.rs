// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt

use std::collections::BTreeMap;
use std::sync::OnceLock;

use regress::Regex;
use risumote_core::constants::{HEADER_LEGACY_TOKEN, HEADER_TOKEN};
use risumote_core::util::strip_bearer_prefix;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use super::REQUEST_LOG_MSG_CHAR_LIMIT;

const IMAGE_URL_SNIP_CHARS: usize = 120;
const NESTED_PART_JSON_MAX_CHARS: usize = 2000;
const MAX_SANITIZED_MESSAGES: usize = 200;
const SENSITIVE_HEADER_NAMES: &[&str] = &[
    "authorization",
    "proxy-authorization",
    "x-api-key",
    "api-key",
    "x-goog-api-key",
    HEADER_TOKEN,
    HEADER_LEGACY_TOKEN,
    "cookie",
    "set-cookie",
];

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
        let is_secret = SENSITIVE_HEADER_NAMES.contains(&lower.as_str());
        if is_secret {
            let trimmed = v.trim_start();
            let redacted = if strip_bearer_prefix(trimmed).is_some() {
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
                        let snip: String = stripped.chars().take(IMAGE_URL_SNIP_CHARS).collect();
                        return format!("[image: {snip}]");
                    }
                }
                safe_json_for_log(part, NESTED_PART_JSON_MAX_CHARS)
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
        .take(MAX_SANITIZED_MESSAGES)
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
            if strip_bearer_prefix(trimmed).is_some_and(|t| !t.is_empty()) {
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
