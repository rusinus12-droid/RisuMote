//! Public data models, options, and host abstraction trait for `risustand-plugins`.

use std::collections::HashMap;
use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PluginArgDef {
    pub key: String,
    #[serde(rename = "type")]
    pub arg_type: String,
    pub description: String,
    pub default_value: Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub placeholder: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PluginHeader {
    pub name: String,
    pub display_name: String,
    pub api_version: String,
    pub version: String,
    pub link: String,
    #[serde(rename = "allowedIPC")]
    pub allowed_ipc: Vec<String>,
    pub args: Vec<PluginArgDef>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CustomPluginEntry {
    pub name: String,
    #[serde(default)]
    pub display_name: String,
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub filename: String,
    pub script: String,
    #[serde(default)]
    pub header: Option<PluginHeader>,
    #[serde(default)]
    pub default_enabled: bool,
    #[serde(default)]
    pub updated_at: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PcPluginEntry {
    pub name: String,
    pub display_name: String,
    pub version: String,
    pub script: String,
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
    pub script: String,
    pub header: PluginHeader,
    pub source: String, // "custom" | "pc"
    pub default_enabled: bool,
    pub pc_real_arg: Map<String, Value>,
    pub pc_enabled: bool,
    pub updated_at: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct PluginUiItem {
    pub id: String,
    pub kind: String,
    pub name: String,
    #[serde(default)]
    pub icon: String,
    #[serde(default = "default_icon_type")]
    pub icon_type: String,
    #[serde(default)]
    pub location: String,
}

fn default_icon_type() -> String {
    "none".to_string()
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

    fn run_llm(&self, req: Value, plugin_name: &str) -> BoxFuture<'_, Value>;

    fn eval_cbs(&self, src: &str, ctx: Value) -> String;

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
