// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt

use std::collections::{BTreeMap, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::RwLock;

use rand::RngCore;
use serde::Serialize;
use serde_json::{json, Value};

use super::{iso_utc_now, redact_url_secrets, SanitizedLogMessage};
use crate::cache_guard::{
    build_cache_guard_session_summary, recompute_request_logs_cache_guard,
    summarize_cache_guard_for_list,
};
use crate::messages::OpenAiUsage;

pub const REQUEST_LOG_MAX: usize = 40;
pub const REQUEST_LOG_MSG_CHAR_LIMIT: usize = 40_000;
pub const REQUEST_LOG_BODY_CHAR_LIMIT: usize = 140_000;
pub const REQUEST_LOG_RESP_CHAR_LIMIT: usize = 80_000;
const RANDOM_REQ_ID_BYTES: usize = 3;
const RESPONSE_PREVIEW_CHARS: usize = 160;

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
        let mut rnd = [0u8; RANDOM_REQ_ID_BYTES];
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
        .take(RESPONSE_PREVIEW_CHARS)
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
