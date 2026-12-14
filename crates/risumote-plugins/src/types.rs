// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! Public data models, options, and host abstraction trait for `risumote-plugins`.

use std::collections::HashMap;
use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::Arc;

use risumote_core::lenient_serde;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::{Map, Value};

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// Plugin source text. Bundles run to several MB and entries are copied on nearly every adapter
/// call, so the text itself is shared.
pub type PluginScript = Arc<str>;

mod plugin_script_serde {
    use super::*;

    pub fn serialize<S: Serializer>(v: &PluginScript, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(v)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<PluginScript, D::Error> {
        lenient_serde::string_or_default(d).map(Into::into)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct PluginArgDef {
    #[serde(deserialize_with = "lenient_serde::string_or_default")]
    pub key: String,
    #[serde(rename = "type", deserialize_with = "lenient_serde::string_or_default")]
    pub arg_type: String,
    #[serde(deserialize_with = "lenient_serde::string_or_default")]
    pub description: String,
    #[serde(default)]
    pub default_value: Value,
    #[serde(
        skip_serializing_if = "Option::is_none",
        deserialize_with = "lenient_serde::opt_string"
    )]
    pub placeholder: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct PluginHeader {
    #[serde(deserialize_with = "lenient_serde::string_or_default")]
    pub name: String,
    #[serde(deserialize_with = "lenient_serde::string_or_default")]
    pub display_name: String,
    #[serde(deserialize_with = "lenient_serde::string_or_default")]
    pub api_version: String,
    #[serde(deserialize_with = "lenient_serde::string_or_default")]
    pub version: String,
    #[serde(deserialize_with = "lenient_serde::string_or_default")]
    pub link: String,
    #[serde(
        rename = "allowedIPC",
        deserialize_with = "lenient_serde::vec_string_or_default"
    )]
    pub allowed_ipc: Vec<String>,
    #[serde(deserialize_with = "lenient_serde::vec_skip_invalid")]
    pub args: Vec<PluginArgDef>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct CustomPluginEntry {
    #[serde(deserialize_with = "lenient_serde::string_or_default")]
    pub name: String,
    #[serde(deserialize_with = "lenient_serde::string_or_default")]
    pub display_name: String,
    #[serde(deserialize_with = "lenient_serde::string_or_default")]
    pub version: String,
    #[serde(deserialize_with = "lenient_serde::string_or_default")]
    pub filename: String,
    #[serde(with = "plugin_script_serde")]
    pub script: PluginScript,
    pub header: Option<PluginHeader>,
    #[serde(deserialize_with = "lenient_serde::bool_or_default")]
    pub default_enabled: bool,
    #[serde(deserialize_with = "lenient_serde::u64_or_default")]
    pub updated_at: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PcPluginEntry {
    pub name: String,
    pub display_name: String,
    pub version: String,
    #[serde(with = "plugin_script_serde")]
    pub script: PluginScript,
    pub header: PluginHeader,
    #[serde(default)]
    pub pc_real_arg: Map<String, Value>,
    #[serde(default = "default_true")]
    pub pc_enabled: bool,
    #[serde(default)]
    pub updated_at: u64,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone)]
pub struct ResolvedPluginEntry {
    pub name: String,
    pub display_name: String,
    pub version: String,
    pub filename: String,
    pub script: PluginScript,
    pub header: PluginHeader,
    pub source: String, // "custom" | "pc"
    pub default_enabled: bool,
    pub pc_real_arg: Map<String, Value>,
    pub pc_enabled: bool,
    pub updated_at: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct PluginUiItem {
    #[serde(deserialize_with = "lenient_serde::string_or_default")]
    pub id: String,
    #[serde(deserialize_with = "lenient_serde::string_or_default")]
    pub kind: String,
    #[serde(deserialize_with = "lenient_serde::string_or_default")]
    pub name: String,
    #[serde(deserialize_with = "lenient_serde::string_or_default")]
    pub icon: String,
    #[serde(deserialize_with = "lenient_serde::string_or_default")]
    pub icon_type: String,
    #[serde(deserialize_with = "lenient_serde::string_or_default")]
    pub location: String,
}

impl Default for PluginUiItem {
    fn default() -> Self {
        Self {
            id: String::new(),
            kind: String::new(),
            name: String::new(),
            icon: String::new(),
            icon_type: "none".to_string(),
            location: String::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct PluginHooksSummary {
    pub replacers: Vec<String>,
    pub script_handlers: Vec<String>,
    pub chat_listeners: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginListItem {
    pub name: String,
    pub display_name: String,
    pub version: String,
    pub source: String,
    pub enabled: bool,
    pub loaded: bool,
    pub ui_items: Vec<PluginUiItem>,
    pub hooks: PluginHooksSummary,
    pub has_body_intercepter: bool,
    pub args_schema: Vec<PluginArgDef>,
    pub arg_values: Map<String, Value>,
    pub last_error: String,
    pub has_script: bool,
}

#[derive(Debug, Clone, Default)]
pub struct PluginTurnContext {
    pub active: bool,
    pub deferred_end: bool,
    pub turn_run_id: u64,
    pub char_index: isize,
    pub chat_index: isize,
    pub char_obj: Option<Value>,
    pub chat_obj: Option<Value>,
    pub staged_user_idx: isize,
    pub staged_user_chat_id: String,
    pub plugin_store_cache: HashMap<String, Value>,
}

#[derive(Debug, Clone, Default)]
pub struct PluginAdapterOptions {
    pub plugins_path: Option<PathBuf>,
    pub storage_path: Option<PathBuf>,
    pub ledger_path: Option<PathBuf>,
    pub persist_disabled: bool,
    pub bundle_maru_provider: bool,
}

/// What a viewer currently has on screen (`rev` / `stylesRev` of the last live GUI response it
/// actually rendered). Deltas are computed against this rather than against what was last sent:
/// a response can be dropped, aborted or overtaken on the way, and other devices may be watching
/// the same plugin.
#[derive(Debug, Clone, Default)]
pub struct LiveGuiClientView {
    pub rev: String,
    pub styles_rev: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LiveGuiEventOptions {
    pub plugin_name: String,
    pub node_id: u64,
    #[serde(default = "default_click")]
    pub event_type: String,
    #[serde(default)]
    pub value: Option<Value>,
    #[serde(default)]
    pub checked: Option<bool>,
    #[serde(default)]
    pub fire_click: bool,
    #[serde(default = "default_24")]
    pub x: f64,
    #[serde(default = "default_24")]
    pub y: f64,
    #[serde(default)]
    pub key: String,
    #[serde(default)]
    pub code: String,
    #[serde(default)]
    pub alt_key: bool,
    #[serde(default)]
    pub ctrl_key: bool,
    #[serde(default)]
    pub meta_key: bool,
    #[serde(default)]
    pub shift_key: bool,
}

fn default_click() -> String {
    "click".to_string()
}

fn default_24() -> f64 {
    24.0
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SurfaceActionOptions {
    pub char_index: isize,
    pub chat_index: isize,
    #[serde(default = "default_neg_one")]
    pub msg_index: isize,
    #[serde(default)]
    pub chat_id: String,
    #[serde(default)]
    pub action_html: String,
    #[serde(default)]
    pub dataset: Map<String, Value>,
    #[serde(default)]
    pub selector: String,
    #[serde(default)]
    pub text_content: String,
    #[serde(default)]
    pub aria_label: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub class_name: String,
    #[serde(default = "default_neg_one")]
    pub sibling_index: isize,
}

fn default_neg_one() -> isize {
    -1
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RootWidgetClickOptions {
    pub plugin_name: String,
    #[serde(default = "default_neg_one")]
    pub char_index: isize,
    #[serde(default = "default_neg_one")]
    pub chat_index: isize,
    #[serde(default)]
    pub selector: String,
    #[serde(default)]
    pub count_node: String,
    #[serde(default)]
    pub action_html: String,
    #[serde(default)]
    pub dataset: Map<String, Value>,
    #[serde(default)]
    pub text_content: String,
    #[serde(default)]
    pub aria_label: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub class_name: String,
    #[serde(default = "default_neg_one")]
    pub sibling_index: isize,
    #[serde(default = "default_click")]
    pub event_type: String,
    #[serde(default)]
    pub value: Option<Value>,
    #[serde(default)]
    pub checked: Option<bool>,
    #[serde(default = "default_24")]
    pub x: f64,
    #[serde(default = "default_24")]
    pub y: f64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RootWidgetDragOptions {
    pub plugin_name: String,
    #[serde(default)]
    pub selector: String,
    #[serde(default)]
    pub count_node: String,
    #[serde(default)]
    pub action_html: String,
    #[serde(default)]
    pub dataset: Map<String, Value>,
    #[serde(default)]
    pub text_content: String,
    #[serde(default)]
    pub aria_label: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub class_name: String,
    #[serde(default = "default_neg_one")]
    pub sibling_index: isize,
    #[serde(default)]
    pub start_x: f64,
    #[serde(default)]
    pub start_y: f64,
    #[serde(default)]
    pub end_x: f64,
    #[serde(default)]
    pub end_y: f64,
    #[serde(default)]
    pub viewport_width: f64,
    #[serde(default)]
    pub viewport_height: f64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LiveGuiFileInput {
    pub name: String,
    #[serde(default)]
    pub r#type: String,
    #[serde(default)]
    pub last_modified: u64,
    #[serde(default)]
    pub data_b64: String,
}

#[derive(Debug, Clone)]
pub struct VmBlobEntry {
    pub id: String,
    pub plugin_name: String,
    pub mime: String,
    pub bytes: Vec<u8>,
}

#[derive(Debug, Clone)]
pub struct VmDownloadEntry {
    pub id: String,
    pub plugin_name: String,
    pub filename: String,
    pub mime: String,
    pub bytes: Vec<u8>,
    pub at_ms: u64,
}

pub fn snapshot_location(snap: &Value) -> Option<(isize, isize)> {
    let index = |key: &str| lenient_serde::json_to_i64(snap.get(key));
    let char_index = index("charIndex").filter(|&c| c >= 0)?;
    Some((
        char_index as isize,
        index("chatIndex").unwrap_or(0).max(0) as isize,
    ))
}

pub type ConfigUpdaterFn = Box<dyn FnOnce(&mut Map<String, Value>) + Send>;

pub trait PluginHost: Send + Sync {
    fn is_rpc_connected(&self) -> BoxFuture<'_, bool>;

    fn rpc_invoke(
        &self,
        method: &str,
        args: Vec<Value>,
        timeout_ms: u64,
    ) -> BoxFuture<'_, Result<Value, String>>;

    fn get_backend_plugins_config(&self) -> BoxFuture<'_, Map<String, Value>>;

    fn update_backend_plugins_config(&self, updater: ConfigUpdaterFn) -> BoxFuture<'_, ()>;

    fn get_fallback_snapshot(&self) -> BoxFuture<'_, Option<Value>>;

    /// `(charIndex, chatIndex)` of the fallback snapshot. Plugins ask for this constantly, so
    /// hosts should answer it without copying the whole snapshot.
    fn get_fallback_location(&self) -> BoxFuture<'_, Option<(isize, isize)>> {
        Box::pin(async {
            self.get_fallback_snapshot()
                .await
                .as_ref()
                .and_then(snapshot_location)
        })
    }

    fn run_llm(&self, req: Value, plugin_name: &str) -> BoxFuture<'_, Value>;

    fn run_embedding(&self, _req: Value, _plugin_name: &str) -> BoxFuture<'_, Value> {
        Box::pin(async {
            serde_json::json!({ "ok": false, "error": "Embedding host unavailable" })
        })
    }

    fn eval_cbs(&self, src: &str, ctx: Value) -> String;

    fn eval_cbs_with_vars(&self, src: &str, ctx: Value) -> (String, Map<String, Value>) {
        (self.eval_cbs(src, ctx), Map::new())
    }

    fn begin_activity(&self, payload: Value) -> BoxFuture<'_, Option<String>>;

    fn update_activity(&self, id: &str, phase: &str) -> BoxFuture<'_, ()>;

    fn end_activity(&self, id: Option<String>) -> BoxFuture<'_, ()>;

    fn on_surface_mutated(&self, plugin_name: &str) -> BoxFuture<'_, ()>;

    fn on_db_mutated(
        &self,
        char_index: isize,
        chat_index: Option<isize>,
        char_obj: Option<Value>,
        chat_obj: Option<Value>,
    ) -> BoxFuture<'_, ()>;
}
