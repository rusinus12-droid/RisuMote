// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! Types and host abstraction for `risumote-modules`.

use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;

use serde::{Deserialize, Serialize};
use serde_json::Value;

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

#[derive(Debug, Clone)]
pub struct TriggerLuaEntry {
    pub key: String,
    pub source_name: String,
    pub source_id: String,
    pub source_kind: String,
    pub code: String,
    pub low_level_access: bool,
}

#[derive(Debug, Clone, Default)]
pub struct ToggleContext {
    pub preset_toggle_syntax: String,
    pub preset_default_variables: String,
    pub global_toggle_values: HashMap<String, String>,
    pub local_toggle_values: HashMap<String, String>,
    pub use_local: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TriggerNotice {
    pub kind: String,
    pub title: String,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PromptPause {
    pub kind: String,
    pub message: String,
    pub options: Vec<String>,
    pub trigger: String,
    pub char_index: isize,
    pub chat_index: isize,
    pub answers_so_far: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct ModuleLlmRequest {
    pub mode: String,
    pub messages: Vec<Value>,
    pub options: Value,
}

#[derive(Debug, Clone)]
pub struct ModuleLlmResponse {
    pub ok: bool,
    pub result: String,
}

#[derive(Debug, Clone)]
pub struct ModuleImageRequest {
    pub positive: String,
    pub negative: String,
    pub options: Value,
    pub char_obj: Option<Value>,
}

#[derive(Debug, Clone, Default)]
pub struct TurnPrepOptions {
    pub char_index: isize,
    pub chat_index: isize,
    pub char_obj: Option<Value>,
    pub chat_obj: Option<Value>,
    pub modules_override: Option<Vec<Value>>,
    pub global_vars_override: Option<HashMap<String, String>>,
    pub persona_name: String,
    pub persona_prompt: String,
}

#[derive(Debug, Clone, Default)]
pub struct TriggerRunResult {
    pub stop_sending: bool,
    pub needs_display_refresh: bool,
    pub handled: bool,
}

#[derive(Debug, Clone, Default)]
pub struct ManualTriggerOptions {
    pub char_index: isize,
    pub chat_index: isize,
    pub char_obj: Option<Value>,
    pub chat_obj: Option<Value>,
    pub modules_override: Option<Vec<Value>>,
    pub trigger_name: String,
    pub prompt_answers: Vec<String>,
    pub persona_name: String,
    pub persona_prompt: String,
}

#[derive(Debug, Clone)]
pub struct ManualTriggerResult {
    pub handled: bool,
    pub pause: Option<PromptPause>,
    pub chat_obj: Option<Value>,
    pub char_obj: Option<Value>,
}

#[derive(Debug, Clone, Default)]
pub struct InteractionOptions {
    pub char_index: isize,
    pub chat_index: isize,
    pub char_obj: Option<Value>,
    pub chat_obj: Option<Value>,
    pub modules_override: Option<Vec<Value>>,
    pub persona_name: String,
    pub persona_prompt: String,
    pub kind: String,
    pub code: String,
    pub key: String,
    pub form_values: Value,
}

#[derive(Debug, Clone)]
pub struct InteractionResult {
    pub handled: bool,
    pub stop_sending: bool,
    pub needs_display_refresh: bool,
    pub chat_obj: Option<Value>,
    pub char_obj: Option<Value>,
}

#[derive(Debug, Clone, Default)]
pub struct DisplayLuaResult {
    pub html_by_index: HashMap<i64, String>,
    pub asset_paths_by_name: HashMap<String, String>,
}

/// Host bridge implemented by `risumote-server` (or test mocks).
pub trait ModuleHost: Send + Sync {
    fn is_rpc_connected(&self) -> BoxFuture<'_, bool>;
    fn rpc_invoke(
        &self,
        method: &str,
        args: Vec<Value>,
        timeout_ms: u64,
    ) -> BoxFuture<'_, Result<Value, String>>;
    fn get_toggle_context(&self) -> BoxFuture<'_, ToggleContext>;
    fn get_remote_toggle_values(&self) -> BoxFuture<'_, HashMap<String, String>>;
    fn run_llm(
        &self,
        req: ModuleLlmRequest,
        source_label: &str,
    ) -> BoxFuture<'_, ModuleLlmResponse>;
    fn generate_image(&self, req: ModuleImageRequest) -> BoxFuture<'_, Result<String, String>>;
    fn on_trigger_notice(&self, notice: TriggerNotice) -> BoxFuture<'_, ()>;
    fn begin_activity(&self, kind: &str, name: &str, phase: &str) -> BoxFuture<'_, Option<String>>;
    fn end_activity(&self, id: Option<String>) -> BoxFuture<'_, ()>;
}
