//! Core `PluginAdapter` orchestrating QuickJS-NG plugin VMs, storage/DB RPC,
//! prompt/output hooks, Live Backend GUI, Browser GUI RPC, surface actions, and runtime recall ledger.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex as StdMutex, RwLock as StdRwLock, Weak};
use std::time::Duration;

use base64::Engine as _;
use reqwest::header::{HeaderMap as ReqwestHeaderMap, HeaderName, HeaderValue, CONTENT_TYPE};
use risustand_core::lenient_serde::{json_to_i64, json_to_u64, value_to_lenient_bool};
use serde_json::{json, Map, Value};
use sha1::Sha1;
use sha2::{Digest, Sha256};
use tokio::sync::{Mutex as AsyncMutex, RwLock};

use crate::gui_templates::{build_live_gui_viewer_srcdoc, build_plugin_gui_srcdoc};
use crate::header::{
    check_url_allowed, compute_plugin_script_sig, detect_image_mime_from_buf,
    diff_plugin_prompt_injection, extract_clean_panel_status_text,
    extract_messages_from_request_body, infer_fetch_hook_task, is_gui_instance_lock_key,
    msg_values_from_simple, parse_plugin_header, pick_preferred_plugin_gui_entry,
    resolve_last_user_preview,
};
use crate::storage::{
    new_uuid_v4, now_ms, schedule_debounced_save, value_to_plain_str, DirtyStoreOp,
    PluginStorageState, RuntimeLedgerRecord,
};
use crate::types::{
    BoxFuture, CustomPluginEntry, LiveGuiClientView, LiveGuiEventOptions, LiveGuiFileInput,
    PcPluginEntry, PluginAdapterOptions, PluginHooksSummary, PluginHost, PluginListItem,
    PluginScript, PluginTurnContext, PluginUiItem, ResolvedPluginEntry, RootWidgetClickOptions,
    RootWidgetDragOptions, SurfaceActionOptions, VmBlobEntry, VmDownloadEntry,
};
use crate::vm::{PluginVmHandle, VmHostDispatcher};

const PLUGIN_SCRIPT_CHUNK_CHARS: usize = 1_500_000;
const LIVE_GUI_HOST_REQUEST_TTL_MS: u64 = 30 * 1000;
const LIVE_GUI_HOST_REQUEST_MAX: usize = 8;
const LIVE_GUI_CLIPBOARD_MAX_CHARS: usize = 2 * 1024 * 1024;
const LIVE_GUI_FILES_MAX_BYTES: usize = 16 * 1024 * 1024;
const LIVE_GUI_FILES_MAX_COUNT: usize = 16;
/// Upper bound for one plugin hook or provider call. These legitimately wait on LLM and image
/// requests for minutes (the Node adapter never cut them off), so this only catches hooks whose
/// promise will never settle.
const HOOK_TIMEOUT_MS: u64 = 15 * 60 * 1000;

#[derive(Debug, Clone, Default)]
struct LiveGuiMeta {
    open: bool,
    open_seq: u64,
    attached: bool,
    had_content: bool,
    active_entry_id: String,
    capturing_logs: bool,
    captured_logs: Vec<String>,
    host_requests: Vec<(u64, Value)>,
}

#[derive(Debug, Clone, Default)]
struct FloatingWidgetCache {
    blocks: Vec<String>,
    styles: Vec<Value>,
    modals: Vec<Value>,
    from_idle_include: bool,
    container_visible: bool,
}

#[derive(Debug, Clone, Default)]
struct ActivePluginMeta {
    ui_items: Vec<PluginUiItem>,
    hooks: PluginHooksSummary,
    has_body_intercepter: bool,
    providers: Vec<String>,
    live_gui: LiveGuiMeta,
    last_floating_snapshot: Option<FloatingWidgetCache>,
}

#[derive(Clone)]
struct ActiveHostEntry {
    vm: Arc<PluginVmHandle>,
    entry: ResolvedPluginEntry,
    meta: Arc<StdRwLock<ActivePluginMeta>>,
}

#[derive(Debug, Clone)]
struct SurfaceSyncCache {
    char_index: isize,
    chat_index: isize,
    messages: Vec<Value>,
}

struct HookFrame {
    stage: String,
    plugin_name: String,
    explicit: bool,
    activity_id: Option<String>,
    logs: Vec<String>,
    fetch_count: usize,
    llm_count: usize,
}

#[derive(Debug, Clone, Default)]
struct ActionTracker {
    db_mutated: bool,
    surface_mutated: bool,
    opened_container_plugin: String,
}

/// Hooks and UI actions from several requests overlap freely, so each one registers under its
/// own id instead of sharing a single "current" slot.
#[derive(Default)]
struct AdapterRuntimeTracker {
    next_id: u64,
    hook_frames: Vec<(u64, HookFrame)>,
    actions: Vec<(u64, ActionTracker)>,
}

impl AdapterRuntimeTracker {
    fn hook_frame_mut(&mut self, plugin_name: &str) -> Option<&mut HookFrame> {
        self.hook_frames
            .iter_mut()
            .rev()
            .map(|(_, f)| f)
            .find(|f| f.plugin_name == plugin_name)
    }

    fn mark_actions(&mut self, mark: impl Fn(&mut ActionTracker)) {
        for (_, action) in &mut self.actions {
            mark(action);
        }
    }
}

/// Registers a UI action for as long as it lives.
struct ActionScope {
    tracker: Arc<StdMutex<AdapterRuntimeTracker>>,
    id: u64,
}

impl ActionScope {
    fn begin(tracker: &Arc<StdMutex<AdapterRuntimeTracker>>) -> Self {
        let mut tr = tracker.lock().unwrap();
        tr.next_id += 1;
        let id = tr.next_id;
        tr.actions.push((id, ActionTracker::default()));
        drop(tr);
        Self {
            tracker: tracker.clone(),
            id,
        }
    }

    fn snapshot(&self) -> ActionTracker {
        let tr = self.tracker.lock().unwrap();
        tr.actions
            .iter()
            .find(|(id, _)| *id == self.id)
            .map(|(_, a)| a.clone())
            .unwrap_or_default()
    }
}

impl Drop for ActionScope {
    fn drop(&mut self) {
        if let Ok(mut tr) = self.tracker.lock() {
            tr.actions.retain(|(id, _)| *id != self.id);
        }
    }
}

struct PluginRegistry {
    custom_plugins: Vec<CustomPluginEntry>,
    pc_plugins: HashMap<String, PcPluginEntry>,
    pc_order: Vec<String>,
    active_hosts: HashMap<String, ActiveHostEntry>,
    active_order: Vec<String>,
    last_errors: HashMap<String, String>,
    last_active_location: (isize, isize),
    last_surface_sync: Option<SurfaceSyncCache>,
    turn_cache: PluginTurnContext,
    pending_chat_outputs: usize,
}

impl Default for PluginRegistry {
    fn default() -> Self {
        Self {
            custom_plugins: Vec::new(),
            pc_plugins: HashMap::new(),
            pc_order: Vec::new(),
            active_hosts: HashMap::new(),
            active_order: Vec::new(),
            last_errors: HashMap::new(),
            last_active_location: (-1, -1),
            last_surface_sync: None,
            turn_cache: PluginTurnContext {
                char_index: -1,
                chat_index: -1,
                staged_user_idx: -1,
                ..Default::default()
            },
            pending_chat_outputs: 0,
        }
    }
}

pub struct PluginAdapter {
    host: Arc<dyn PluginHost>,
    tokio_handle: tokio::runtime::Handle,
    http: reqwest::Client,
    storage: Arc<StdMutex<PluginStorageState>>,
    storage_save_pending: Arc<AtomicBool>,
    ledger_save_pending: Arc<AtomicBool>,
    registry: RwLock<PluginRegistry>,
    tracker: Arc<StdMutex<AdapterRuntimeTracker>>,
    metas: StdRwLock<HashMap<String, Arc<StdRwLock<ActivePluginMeta>>>>,
    init_waiters: StdMutex<HashMap<String, tokio::sync::oneshot::Sender<()>>>,
    sync_pc_lock: AsyncMutex<()>,
    flush_dirty_lock: AsyncMutex<()>,
    /// Serializes loading and unloading, so overlapping sync / reload / toggle requests cannot
    /// leave two copies of one plugin running.
    lifecycle_lock: AsyncMutex<()>,
    display_seq: AtomicUsize,
    self_weak: StdRwLock<Weak<PluginAdapter>>,
}

struct AdapterVmDispatcher {
    adapter: Weak<PluginAdapter>,
}

impl VmHostDispatcher for AdapterVmDispatcher {
    fn dispatch_host_call(
        &self,
        plugin_name: String,
        op: String,
        args: Value,
    ) -> BoxFuture<'static, Result<Value, String>> {
        let Some(adapter) = self.adapter.upgrade() else {
            return Box::pin(async { Err("PluginAdapter disposed".to_string()) });
        };
        Box::pin(async move { adapter.handle_vm_host_call(&plugin_name, &op, args).await })
    }

    fn create_object_url(&self, plugin_name: String, bytes: Vec<u8>, mime: String) -> String {
        let Some(adapter) = self.adapter.upgrade() else {
            return String::new();
        };
        let Ok(mut st) = adapter.storage.lock() else {
            return String::new();
        };
        st.create_vm_object_url(&plugin_name, bytes, mime)
    }

    fn revoke_object_url(&self, url: String) {
        if let Some(adapter) = self.adapter.upgrade() {
            if let Ok(mut st) = adapter.storage.lock() {
                st.revoke_vm_object_url(&url);
            }
        }
    }

    fn web_storage_op(
        &self,
        plugin_name: String,
        scope: &str,
        op: &str,
        key: &str,
        val: &str,
    ) -> Value {
        let Some(adapter) = self.adapter.upgrade() else {
            return json!({});
        };
        let is_local = scope != "session";
        let store_kind = if is_local {
            "webLocalStorage"
        } else {
            "webSessionStorage"
        };
        let mut need_save = false;
        let result = {
            let Ok(mut st) = adapter.storage.lock() else {
                return json!({});
            };
            match op {
                "getItem" => {
                    st.record_storage_event(&plugin_name, "read", store_kind, key, true, "");
                    let map = if is_local {
                        &st.web_local_store
                    } else {
                        &st.web_session_store
                    };
                    if let Some(v) = map.get(key) {
                        json!({ "has": true, "value": v })
                    } else {
                        json!({ "has": false, "value": Value::Null })
                    }
                }
                "setItem" => {
                    {
                        let map = if is_local {
                            &mut st.web_local_store
                        } else {
                            &mut st.web_session_store
                        };
                        map.insert(key.to_string(), val.to_string());
                    }
                    st.record_storage_event(&plugin_name, "write", store_kind, key, true, "");
                    if is_local {
                        st.storage_dirty = true;
                        need_save = true;
                    }
                    json!({ "ok": true })
                }
                "removeItem" => {
                    {
                        let map = if is_local {
                            &mut st.web_local_store
                        } else {
                            &mut st.web_session_store
                        };
                        map.remove(key);
                    }
                    st.record_storage_event(&plugin_name, "write", store_kind, key, true, "");
                    if is_local {
                        st.storage_dirty = true;
                        need_save = true;
                    }
                    json!({ "ok": true })
                }
                "clear" => {
                    {
                        let map = if is_local {
                            &mut st.web_local_store
                        } else {
                            &mut st.web_session_store
                        };
                        map.clear();
                    }
                    st.record_storage_event(&plugin_name, "write", store_kind, "*", true, "");
                    if is_local {
                        st.storage_dirty = true;
                        need_save = true;
                    }
                    json!({ "ok": true })
                }
                "keys" => {
                    let map = if is_local {
                        &st.web_local_store
                    } else {
                        &st.web_session_store
                    };
                    let keys: Vec<String> = map.keys().cloned().collect();
                    json!({ "keys": keys })
                }
                "length" => {
                    let map = if is_local {
                        &st.web_local_store
                    } else {
                        &st.web_session_store
                    };
                    json!({ "length": map.len() })
                }
                _ => json!({}),
            }
        };
        if need_save {
            adapter.schedule_storage_save();
        }
        adapter.schedule_ledger_save();
        result
    }

    fn handle_host_event(&self, plugin_name: String, kind: String, payload: Value) {
        let Some(adapter) = self.adapter.upgrade() else {
            return;
        };
        adapter.on_vm_host_event(&plugin_name, &kind, payload);
    }
}

impl PluginAdapter {
    pub fn new(host: Arc<dyn PluginHost>, opts: PluginAdapterOptions) -> Arc<Self> {
        let storage_state = PluginStorageState::new(
            opts.plugins_path,
            opts.storage_path,
            opts.ledger_path,
            opts.persist_disabled,
        );
        let custom = storage_state.load_custom_plugins();
        let http = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(20))
            // Idle limit, not a total one: auxiliary LLM and image requests take minutes.
            .read_timeout(Duration::from_secs(300))
            .build()
            .expect("build reqwest client");
        let tokio_handle = tokio::runtime::Handle::try_current().unwrap_or_else(|_| {
            // Fallback only if constructed outside Tokio
            tokio::runtime::Runtime::new().unwrap().handle().clone()
        });

        let adapter = Arc::new(Self {
            host,
            tokio_handle,
            http,
            storage: Arc::new(StdMutex::new(storage_state)),
            storage_save_pending: Arc::new(AtomicBool::new(false)),
            ledger_save_pending: Arc::new(AtomicBool::new(false)),
            registry: RwLock::new(PluginRegistry {
                custom_plugins: custom,
                ..Default::default()
            }),
            tracker: Arc::new(StdMutex::new(AdapterRuntimeTracker::default())),
            metas: StdRwLock::new(HashMap::new()),
            init_waiters: StdMutex::new(HashMap::new()),
            sync_pc_lock: AsyncMutex::new(()),
            flush_dirty_lock: AsyncMutex::new(()),
            lifecycle_lock: AsyncMutex::new(()),
            display_seq: AtomicUsize::new(0),
            self_weak: StdRwLock::new(Weak::new()),
        });
        if let Ok(mut w) = adapter.self_weak.write() {
            *w = Arc::downgrade(&adapter);
        }
        adapter
    }

    fn schedule_storage_save(&self) {
        schedule_debounced_save(
            self.storage.clone(),
            self.storage_save_pending.clone(),
            false,
            120,
            &self.tokio_handle,
        );
    }

    fn schedule_ledger_save(&self) {
        schedule_debounced_save(
            self.storage.clone(),
            self.ledger_save_pending.clone(),
            true,
            300,
            &self.tokio_handle,
        );
    }

    fn append_hook_step_log(&self, plugin_name: &str, text: &str) {
        let clean: String = text
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .chars()
            .take(300)
            .collect();
        if clean.is_empty() {
            return;
        }
        if let Ok(mut tr) = self.tracker.lock() {
            if let Some(frame) = tr.hook_frame_mut(plugin_name) {
                if frame.logs.last() != Some(&clean) && frame.logs.len() < 20 {
                    frame.logs.push(clean);
                }
            }
        }
    }

    fn update_hook_task_detail(&self, plugin_name: &str, detail: &str, explicit: bool) {
        let clean: String = detail
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .chars()
            .take(100)
            .collect();
        if clean.is_empty() {
            return;
        }
        self.append_hook_step_log(plugin_name, &clean);
        let activity_update: Option<(String, String)> = {
            let Ok(mut tr) = self.tracker.lock() else {
                return;
            };
            let Some(frame) = tr.hook_frame_mut(plugin_name) else {
                return;
            };
            if !explicit && frame.explicit {
                return;
            }
            if explicit {
                frame.explicit = true;
            }
            frame.activity_id.clone().map(|id| (id, clean))
        };
        if let Some((id, phase)) = activity_update {
            let host = self.host.clone();
            self.tokio_handle.spawn(async move {
                host.update_activity(&id, &phase).await;
            });
        }
    }

    fn get_plugin_meta(&self, plugin_name: &str) -> Option<Arc<StdRwLock<ActivePluginMeta>>> {
        self.metas
            .read()
            .ok()
            .and_then(|m| m.get(plugin_name).cloned())
    }

    fn on_vm_host_event(&self, plugin_name: &str, kind: &str, payload: Value) {
        match kind {
            "initSettled" => {
                if let Ok(mut w) = self.init_waiters.lock() {
                    if let Some(tx) = w.remove(plugin_name) {
                        let _ = tx.send(());
                    }
                }
            }
            "initError" => {
                let msg = payload
                    .get("error")
                    .and_then(Value::as_str)
                    .unwrap_or("Async init error")
                    .to_string();
                if let Ok(mut reg) = self.registry.try_write() {
                    reg.last_errors.insert(plugin_name.to_string(), msg);
                } else if let Some(this) = self.self_weak.read().ok().and_then(|w| w.upgrade()) {
                    let pn = plugin_name.to_string();
                    self.tokio_handle.spawn(async move {
                        this.registry.write().await.last_errors.insert(pn, msg);
                    });
                }
            }
            "console" => {
                let level = payload.get("level").and_then(Value::as_str).unwrap_or("");
                let text = payload.get("text").and_then(Value::as_str).unwrap_or("");
                self.append_hook_step_log(plugin_name, text);
                if level == "warn" || level == "error" {
                    let clean: String = format!("[{level}] {text}")
                        .split_whitespace()
                        .collect::<Vec<_>>()
                        .join(" ")
                        .chars()
                        .take(640)
                        .collect();
                    if !clean.is_empty() {
                        if let Some(meta_arc) = self.get_plugin_meta(plugin_name) {
                            if let Ok(mut meta) = meta_arc.write() {
                                if meta.live_gui.capturing_logs
                                    && meta.live_gui.captured_logs.len() < 12
                                {
                                    meta.live_gui.captured_logs.push(clean);
                                }
                            }
                        }
                    }
                }
            }
            "toast" => {
                if let Some(txt) = payload.get("text").and_then(Value::as_str) {
                    self.update_hook_task_detail(plugin_name, txt, true);
                }
            }
            "chatPanel" => {
                let html = payload.get("html").and_then(Value::as_str).unwrap_or("");
                let status = extract_clean_panel_status_text(html);
                if !status.is_empty() {
                    self.update_hook_task_detail(plugin_name, &status, true);
                }
            }
            "surfaceMutated" => {
                if let Ok(mut tr) = self.tracker.lock() {
                    tr.mark_actions(|act| act.surface_mutated = true);
                }
                let host = self.host.clone();
                let pn = plugin_name.to_string();
                self.tokio_handle.spawn(async move {
                    host.on_surface_mutated(&pn).await;
                });
            }
            "showContainer" => {
                if let Some(meta_arc) = self.get_plugin_meta(plugin_name) {
                    if let Ok(mut meta) = meta_arc.write() {
                        meta.live_gui.open = true;
                        meta.live_gui.open_seq = payload
                            .get("openSeq")
                            .and_then(Value::as_u64)
                            .unwrap_or(meta.live_gui.open_seq + 1);
                    }
                }
                if let Ok(mut tr) = self.tracker.lock() {
                    tr.mark_actions(|act| {
                        if act.opened_container_plugin.is_empty() {
                            act.opened_container_plugin = plugin_name.to_string();
                        }
                    });
                }
            }
            "hideContainer" => {
                if let Some(meta_arc) = self.get_plugin_meta(plugin_name) {
                    if let Ok(mut meta) = meta_arc.write() {
                        meta.live_gui.open = false;
                    }
                }
            }
            "hooksChanged" => {
                if let Some(meta_arc) = self.get_plugin_meta(plugin_name) {
                    if let Ok(mut meta) = meta_arc.write() {
                        if let Some(items) = payload.get("uiItems").and_then(Value::as_array) {
                            meta.ui_items = items
                                .iter()
                                .filter_map(|v| serde_json::from_value(v.clone()).ok())
                                .collect();
                        }
                        if let Some(hk) = payload.get("hooks") {
                            if let Some(arr) = hk.get("replacers").and_then(Value::as_array) {
                                meta.hooks.replacers = arr
                                    .iter()
                                    .filter_map(|v| v.as_str().map(str::to_string))
                                    .collect();
                            }
                            if let Some(arr) = hk.get("scriptHandlers").and_then(Value::as_array) {
                                meta.hooks.script_handlers = arr
                                    .iter()
                                    .filter_map(|v| v.as_str().map(str::to_string))
                                    .collect();
                            }
                            if let Some(arr) = hk.get("chatListeners").and_then(Value::as_array) {
                                meta.hooks.chat_listeners = arr
                                    .iter()
                                    .filter_map(|v| v.as_str().map(str::to_string))
                                    .collect();
                            }
                            if let Some(bi) = hk.get("hasBodyIntercepter").and_then(Value::as_bool)
                            {
                                meta.has_body_intercepter = bi;
                            }
                        }
                        if let Some(provs) = payload.get("providers").and_then(Value::as_array) {
                            meta.providers = provs
                                .iter()
                                .filter_map(|v| v.as_str().map(str::to_string))
                                .collect();
                        }
                    }
                }
            }
            "defaultAction" => {
                self.queue_host_request(plugin_name, &payload);
            }
            _ => {}
        }
    }

    fn queue_host_request(&self, plugin_name: &str, req: &Value) {
        let req_kind = req.get("kind").and_then(Value::as_str).unwrap_or("");
        let out_obj: Option<Value> = match req_kind {
            "download" => {
                let href = req.get("href").and_then(Value::as_str).unwrap_or("");
                let filename = req
                    .get("filename")
                    .and_then(Value::as_str)
                    .unwrap_or("download");
                let reg_dl = self
                    .storage
                    .lock()
                    .ok()
                    .and_then(|mut st| st.register_vm_download(plugin_name, href, filename));
                reg_dl.map(|(id, safe_name, mime)| {
                    json!({
                        "kind": "download",
                        "url": format!("/api/plugins/vm-download/{id}"),
                        "filename": safe_name,
                        "mime": mime,
                        "pluginName": plugin_name,
                    })
                })
            }
            "filePick" => {
                let node_id = req.get("nodeId").and_then(Value::as_u64).unwrap_or(0);
                if node_id == 0 {
                    None
                } else {
                    let accept: String = req
                        .get("accept")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .chars()
                        .take(300)
                        .collect();
                    let multiple = req
                        .get("multiple")
                        .and_then(Value::as_bool)
                        .unwrap_or(false);
                    Some(json!({
                        "kind": "filePick",
                        "nodeId": node_id,
                        "accept": accept,
                        "multiple": multiple,
                        "pluginName": plugin_name,
                    }))
                }
            }
            "clipboard" => {
                let text = req.get("text").and_then(Value::as_str).unwrap_or("");
                if text.len() > LIVE_GUI_CLIPBOARD_MAX_CHARS {
                    None
                } else {
                    Some(json!({
                        "kind": "clipboard",
                        "text": text,
                        "pluginName": plugin_name,
                    }))
                }
            }
            _ => None,
        };
        let Some(item) = out_obj else {
            return;
        };
        if let Some(meta_arc) = self.get_plugin_meta(plugin_name) {
            if let Ok(mut meta) = meta_arc.write() {
                let at = now_ms();
                meta.live_gui.host_requests.push((at, item));
                let len = meta.live_gui.host_requests.len();
                if len > LIVE_GUI_HOST_REQUEST_MAX {
                    meta.live_gui
                        .host_requests
                        .drain(..len - LIVE_GUI_HOST_REQUEST_MAX);
                }
            }
        }
    }

    fn drain_meta_host_requests(&self, plugin_name: &str) -> Vec<Value> {
        let Some(meta_arc) = self.get_plugin_meta(plugin_name) else {
            return Vec::new();
        };
        let Ok(mut meta) = meta_arc.write() else {
            return Vec::new();
        };
        if meta.live_gui.host_requests.is_empty() {
            return Vec::new();
        }
        let now = now_ms();
        let out: Vec<Value> = meta
            .live_gui
            .host_requests
            .drain(..)
            .filter(|(at, _)| now.saturating_sub(*at) <= LIVE_GUI_HOST_REQUEST_TTL_MS)
            .map(|(_, v)| v)
            .collect();
        out
    }

    // ---- Helper methods for entry lookup & plugin args ----
    fn get_plugin_entry_from_reg(reg: &PluginRegistry, name: &str) -> Option<ResolvedPluginEntry> {
        if let Some(c) = reg.custom_plugins.iter().find(|p| p.name == name) {
            let header = c
                .header
                .clone()
                .unwrap_or_else(|| parse_plugin_header(&c.script, &c.name));
            return Some(ResolvedPluginEntry {
                name: c.name.clone(),
                display_name: if c.display_name.is_empty() {
                    header.display_name.clone()
                } else {
                    c.display_name.clone()
                },
                version: if c.version.is_empty() {
                    header.version.clone()
                } else {
                    c.version.clone()
                },
                filename: c.filename.clone(),
                script: c.script.clone(),
                header,
                source: "custom".to_string(),
                default_enabled: c.default_enabled,
                pc_real_arg: Map::new(),
                pc_enabled: true,
                updated_at: c.updated_at,
            });
        }
        if let Some(p) = reg.pc_plugins.get(name) {
            return Some(ResolvedPluginEntry {
                name: p.name.clone(),
                display_name: p.display_name.clone(),
                version: p.version.clone(),
                filename: format!("{}.js", p.name),
                script: p.script.clone(),
                header: p.header.clone(),
                source: "pc".to_string(),
                default_enabled: false,
                pc_real_arg: p.pc_real_arg.clone(),
                pc_enabled: p.pc_enabled,
                updated_at: p.updated_at,
            });
        }
        None
    }

    fn all_known_entries_from_reg(reg: &PluginRegistry) -> Vec<ResolvedPluginEntry> {
        let mut out = Vec::new();
        let mut seen = HashSet::new();
        for c in &reg.custom_plugins {
            if c.name.is_empty() || !seen.insert(c.name.clone()) {
                continue;
            }
            if let Some(e) = Self::get_plugin_entry_from_reg(reg, &c.name) {
                out.push(e);
            }
        }
        for p_name in &reg.pc_order {
            if !seen.insert(p_name.clone()) {
                continue;
            }
            if let Some(e) = Self::get_plugin_entry_from_reg(reg, p_name) {
                out.push(e);
            }
        }
        for p_name in reg.pc_plugins.keys() {
            if !seen.insert(p_name.clone()) {
                continue;
            }
            if let Some(e) = Self::get_plugin_entry_from_reg(reg, p_name) {
                out.push(e);
            }
        }
        out
    }

    fn is_entry_enabled(entry: &ResolvedPluginEntry, cfg_map: &Map<String, Value>) -> bool {
        if let Some(en) = cfg_map
            .get(&entry.name)
            .and_then(|v| v.get("enabled"))
            .and_then(Value::as_bool)
        {
            return en;
        }
        entry.source == "custom" && entry.default_enabled
    }

    fn merge_plugin_args(
        entry: &ResolvedPluginEntry,
        cfg_map: &Map<String, Value>,
    ) -> Map<String, Value> {
        let mut out = Map::new();
        for def in &entry.header.args {
            out.insert(def.key.clone(), def.default_value.clone());
        }
        for (k, v) in &entry.pc_real_arg {
            if !v.is_null() || out.contains_key(k) {
                out.insert(k.clone(), v.clone());
            }
        }
        if let Some(overrides) = cfg_map
            .get(&entry.name)
            .and_then(|v| v.get("argOverrides"))
            .and_then(Value::as_object)
        {
            for (k, v) in overrides {
                if !v.is_null() {
                    out.insert(k.clone(), v.clone());
                }
            }
        }
        out
    }

    async fn get_plugin_display_name(&self, plugin_name: &str) -> String {
        let reg = self.registry.read().await;
        Self::get_plugin_entry_from_reg(&reg, plugin_name)
            .map(|e| e.display_name)
            .unwrap_or_else(|| plugin_name.to_string())
    }

    // ---- Lifecycle: load / unload / reconcile / registry mutations ----
    async fn unload_plugin(&self, name: &str) {
        let _guard = self.lifecycle_lock.lock().await;
        self.unload_plugin_locked(name).await;
    }

    async fn unload_plugin_locked(&self, name: &str) {
        let removed: Option<ActiveHostEntry> = {
            let mut reg = self.registry.write().await;
            reg.active_order.retain(|x| x != name);
            reg.active_hosts.remove(name)
        };
        if let Ok(mut m) = self.metas.write() {
            m.remove(name);
        }
        if let Some(inst) = removed {
            let _ = inst.vm.call_js("runUnloads", json!({}), 5000).await;
            inst.vm.shutdown().await;
        }
        if let Ok(mut st) = self.storage.lock() {
            st.revoke_plugin_object_urls(name);
        }
    }

    async fn load_plugin(&self, name: &str) -> bool {
        let _guard = self.lifecycle_lock.lock().await;
        let entry_opt = {
            let reg = self.registry.read().await;
            Self::get_plugin_entry_from_reg(&reg, name)
        };
        let Some(entry) = entry_opt else {
            return false;
        };
        self.unload_plugin_locked(name).await;
        {
            let mut reg = self.registry.write().await;
            reg.last_errors.remove(name);
        }

        let meta_arc = Arc::new(StdRwLock::new(ActivePluginMeta::default()));
        if let Ok(mut m) = self.metas.write() {
            m.insert(name.to_string(), meta_arc.clone());
        }

        let weak_self = self
            .self_weak
            .read()
            .ok()
            .map(|w| w.clone())
            .unwrap_or_default();
        let dispatcher: Arc<dyn VmHostDispatcher> =
            Arc::new(AdapterVmDispatcher { adapter: weak_self });

        let (init_tx, init_rx) = tokio::sync::oneshot::channel();
        if let Ok(mut w) = self.init_waiters.lock() {
            w.insert(name.to_string(), init_tx);
        }

        let spawned = PluginVmHandle::spawn(
            entry.name.clone(),
            entry.display_name.clone(),
            entry.header.api_version.clone(),
            entry.script.clone(),
            dispatcher,
            self.tokio_handle.clone(),
        )
        .await;

        match spawned {
            Ok(vm) => {
                // Race async init completion up to 800ms, then give tick-0 microtasks/timers a brief flush.
                let _ = tokio::time::timeout(Duration::from_millis(800), init_rx).await;
                if let Ok(mut w) = self.init_waiters.lock() {
                    w.remove(name);
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
                let mut reg = self.registry.write().await;
                reg.active_order.retain(|x| x != name);
                reg.active_order.push(name.to_string());
                reg.active_hosts.insert(
                    name.to_string(),
                    ActiveHostEntry {
                        vm: Arc::new(vm),
                        entry,
                        meta: meta_arc,
                    },
                );
                true
            }
            Err(err_msg) => {
                if let Ok(mut w) = self.init_waiters.lock() {
                    w.remove(name);
                }
                if let Ok(mut m) = self.metas.write() {
                    m.remove(name);
                }
                let mut reg = self.registry.write().await;
                reg.last_errors.insert(name.to_string(), err_msg);
                false
            }
        }
    }

    pub async fn reconcile_enabled_plugins(&self) {
        let cfg_map = self.host.get_backend_plugins_config().await;
        let plan: Vec<(String, bool, bool)> = {
            let reg = self.registry.read().await;
            Self::all_known_entries_from_reg(&reg)
                .into_iter()
                .map(|e| {
                    let want = Self::is_entry_enabled(&e, &cfg_map);
                    let active = reg.active_hosts.contains_key(&e.name);
                    (e.name, want, active)
                })
                .collect()
        };
        for (name, want, active) in plan {
            if want && !active {
                self.load_plugin(&name).await;
            } else if !want && active {
                self.unload_plugin(&name).await;
            }
        }
    }

    pub async fn list_plugins(&self) -> Vec<PluginListItem> {
        let cfg_map = self.host.get_backend_plugins_config().await;
        let reg = self.registry.read().await;
        Self::all_known_entries_from_reg(&reg)
            .into_iter()
            .map(|entry| {
                let inst = reg.active_hosts.get(&entry.name);
                let enabled = Self::is_entry_enabled(&entry, &cfg_map);
                let (ui_items, hooks, has_body_intercepter) = match inst {
                    Some(i) => match i.meta.read() {
                        Ok(m) => (m.ui_items.clone(), m.hooks.clone(), m.has_body_intercepter),
                        Err(_) => (Vec::new(), PluginHooksSummary::default(), false),
                    },
                    None => (Vec::new(), PluginHooksSummary::default(), false),
                };
                PluginListItem {
                    name: entry.name.clone(),
                    display_name: entry.display_name.clone(),
                    version: entry.version.clone(),
                    source: entry.source.clone(),
                    enabled,
                    loaded: inst.is_some(),
                    ui_items,
                    hooks,
                    has_body_intercepter,
                    args_schema: entry.header.args.clone(),
                    arg_values: Self::merge_plugin_args(&entry, &cfg_map),
                    last_error: reg
                        .last_errors
                        .get(&entry.name)
                        .cloned()
                        .unwrap_or_default(),
                    has_script: !entry.script.is_empty(),
                }
            })
            .collect()
    }

    pub async fn has_enabled_plugins(&self) -> bool {
        !self.registry.read().await.active_hosts.is_empty()
    }

    pub async fn has_active_surface_plugins(&self) -> bool {
        self.has_enabled_plugins().await
    }

    pub async fn has_edit_display_handlers(&self) -> bool {
        let reg = self.registry.read().await;
        reg.active_hosts.values().any(|i| {
            i.meta
                .read()
                .map(|m| m.hooks.script_handlers.iter().any(|h| h == "display"))
                .unwrap_or(false)
        })
    }

    pub async fn get_registered_provider_names(&self) -> Vec<(String, String)> {
        let reg = self.registry.read().await;
        let mut out = Vec::new();
        for p_name in &reg.active_order {
            if let Some(inst) = reg.active_hosts.get(p_name) {
                if let Ok(meta) = inst.meta.read() {
                    for prov in &meta.providers {
                        out.push((prov.clone(), p_name.clone()));
                    }
                }
            }
        }
        out
    }

    pub async fn has_providers(&self) -> bool {
        let reg = self.registry.read().await;
        reg.active_hosts.values().any(|i| {
            i.meta
                .read()
                .map(|m| !m.providers.is_empty())
                .unwrap_or(false)
        })
    }

    pub async fn invoke_provider(&self, provider_name: &str, req: Value) -> Result<Value, String> {
        let vm_opt: Option<Arc<PluginVmHandle>> = {
            let reg = self.registry.read().await;
            reg.active_order.iter().find_map(|pn| {
                let inst = reg.active_hosts.get(pn)?;
                let has = inst
                    .meta
                    .read()
                    .map(|m| m.providers.iter().any(|p| p == provider_name))
                    .unwrap_or(false);
                if has {
                    Some(inst.vm.clone())
                } else {
                    None
                }
            })
        };
        let Some(vm) = vm_opt else {
            return Err(format!("Plugin provider '{provider_name}' not found"));
        };
        vm.call_js(
            "invokeProvider",
            json!({ "providerName": provider_name, "req": req }),
            HOOK_TIMEOUT_MS,
        )
        .await
    }

    async fn fetch_pc_plugin_list_for_sync(&self) -> Result<Vec<Value>, String> {
        let meta_res = self
            .host
            .rpc_invoke("db.listPluginsMeta", vec![json!(true)], 30_000)
            .await;
        let meta_list = match meta_res {
            Ok(v) => v,
            Err(err) => {
                if !err.to_ascii_lowercase().contains("unsupported host rpc op") {
                    return Err(err);
                }
                let legacy = self
                    .host
                    .rpc_invoke("db.getPlugins", vec![], 90_000)
                    .await?;
                return Ok(legacy.as_array().cloned().unwrap_or_default());
            }
        };
        let Some(arr) = meta_list.as_array() else {
            return Ok(Vec::new());
        };
        let prev_scripts: HashMap<String, PluginScript> = {
            let reg = self.registry.read().await;
            reg.pc_plugins
                .iter()
                .map(|(k, v)| (k.clone(), v.script.clone()))
                .collect()
        };

        let mut out = Vec::new();
        for meta in arr {
            let p_name = meta.get("name").and_then(Value::as_str).unwrap_or("");
            if p_name.is_empty() || p_name == "risustand" {
                continue;
            }
            let expected_len = meta
                .get("scriptLen")
                .and_then(Value::as_u64)
                .map(|n| n as usize);
            let expected_sig = meta.get("scriptSig").and_then(Value::as_str).unwrap_or("");

            let reused = prev_scripts.get(p_name).and_then(|prev| {
                let matches_len = expected_len.is_some_and(|el| prev.encode_utf16().count() == el);
                if matches_len
                    && !expected_sig.is_empty()
                    && compute_plugin_script_sig(prev) == expected_sig
                {
                    Some(prev.to_string())
                } else {
                    None
                }
            });

            let script = if let Some(s) = reused {
                s
            } else if expected_len == Some(0) {
                continue;
            } else {
                let mut parts = String::new();
                let mut offset = 0usize;
                let limit_len = expected_len.filter(|&l| l > 0).unwrap_or(usize::MAX);
                while offset < limit_len {
                    let part = self
                        .host
                        .rpc_invoke(
                            "db.getPluginScriptChunk",
                            vec![
                                json!(p_name),
                                json!(offset),
                                json!(PLUGIN_SCRIPT_CHUNK_CHARS),
                            ],
                            30_000,
                        )
                        .await?;
                    let Some(chunk) = part.get("chunk").and_then(Value::as_str) else {
                        break;
                    };
                    if chunk.is_empty() {
                        break;
                    }
                    parts.push_str(chunk);
                    offset += chunk.encode_utf16().count();
                    let eof = part.get("eof").and_then(Value::as_bool).unwrap_or(false);
                    let total_len = part
                        .get("totalLen")
                        .and_then(Value::as_u64)
                        .map(|n| n as usize);
                    if eof || total_len.is_some_and(|tl| offset >= tl) {
                        break;
                    }
                }
                parts
            };

            if script.is_empty() {
                continue;
            }
            let mut full = meta.as_object().cloned().unwrap_or_default();
            full.insert("script".into(), Value::String(script));
            out.push(Value::Object(full));
        }
        Ok(out)
    }

    pub async fn sync_pc_plugins(&self) -> Result<Vec<PluginListItem>, String> {
        if !self.host.is_rpc_connected().await {
            return Ok(self.list_plugins().await);
        }
        let _guard = self.sync_pc_lock.lock().await;
        let raw_list = match self.fetch_pc_plugin_list_for_sync().await {
            Ok(l) => l,
            Err(err) => {
                if err.to_ascii_lowercase().contains("host rpc timeout") {
                    return Err(format!("{err} — 대용량 플러그인 전송이 지연되었거나 PC RisuAI에 DB 권한 허용 팝업이 대기 중일 수 있습니다."));
                }
                return Err(err);
            }
        };

        let mut to_reload: Vec<String> = Vec::new();
        {
            let mut reg = self.registry.write().await;
            let prev_scripts: HashMap<String, PluginScript> = reg
                .pc_plugins
                .iter()
                .map(|(k, v)| (k.clone(), v.script.clone()))
                .collect();
            reg.pc_plugins.clear();
            reg.pc_order.clear();
            for raw in raw_list {
                let raw_name = raw.get("name").and_then(Value::as_str).unwrap_or("");
                let script = raw.get("script").and_then(Value::as_str).unwrap_or("");
                if script.is_empty() || raw_name == "risustand" {
                    continue;
                }
                let header = parse_plugin_header(script, raw_name);
                let p_name = if raw_name.is_empty() {
                    header.name.clone()
                } else {
                    raw_name.to_string()
                };
                let display_name = raw
                    .get("displayName")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                    .unwrap_or(&header.display_name)
                    .to_string();
                let version = raw
                    .get("versionOfPlugin")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                    .unwrap_or(&header.version)
                    .to_string();
                let pc_real_arg = raw
                    .get("realArg")
                    .and_then(Value::as_object)
                    .cloned()
                    .unwrap_or_default();
                let pc_enabled = raw.get("enabled").and_then(Value::as_bool) != Some(false);
                if reg.active_hosts.contains_key(&p_name)
                    && prev_scripts.get(&p_name).map(|s| &**s) != Some(script)
                {
                    to_reload.push(p_name.clone());
                }
                reg.pc_order.push(p_name.clone());
                reg.pc_plugins.insert(
                    p_name.clone(),
                    PcPluginEntry {
                        name: p_name,
                        display_name,
                        version,
                        script: script.into(),
                        header,
                        pc_real_arg,
                        pc_enabled,
                        updated_at: now_ms(),
                    },
                );
            }
        }
        for name in to_reload {
            self.load_plugin(&name).await;
        }
        self.reconcile_enabled_plugins().await;
        Ok(self.list_plugins().await)
    }

    pub async fn reload_plugins(&self, target_name: &str) -> Result<Vec<PluginListItem>, String> {
        if self.host.is_rpc_connected().await {
            let _ = self.sync_pc_plugins().await;
        }
        let cfg_map = self.host.get_backend_plugins_config().await;
        let t = target_name.trim();
        if !t.is_empty() {
            let (entry_opt, active) = {
                let reg = self.registry.read().await;
                (
                    Self::get_plugin_entry_from_reg(&reg, t),
                    reg.active_hosts.contains_key(t),
                )
            };
            if let Some(entry) = entry_opt {
                if Self::is_entry_enabled(&entry, &cfg_map) {
                    self.load_plugin(t).await;
                } else if active {
                    self.unload_plugin(t).await;
                }
            }
            return Ok(self.list_plugins().await);
        }
        let entries: Vec<(ResolvedPluginEntry, bool)> = {
            let reg = self.registry.read().await;
            Self::all_known_entries_from_reg(&reg)
                .into_iter()
                .map(|e| {
                    let act = reg.active_hosts.contains_key(&e.name);
                    (e, act)
                })
                .collect()
        };
        for (entry, active) in entries {
            if Self::is_entry_enabled(&entry, &cfg_map) {
                self.load_plugin(&entry.name).await;
            } else if active {
                self.unload_plugin(&entry.name).await;
            }
        }
        Ok(self.list_plugins().await)
    }

    pub async fn add_custom_plugin(
        &self,
        filename: &str,
        script: &str,
        enabled: bool,
    ) -> Result<Vec<PluginListItem>, String> {
        if script.trim().is_empty() {
            return Err("플러그인 스크립트가 비어 있습니다.".to_string());
        }
        let header = parse_plugin_header(script, filename);
        let item_name = header.name.clone();
        let item = CustomPluginEntry {
            name: item_name.clone(),
            display_name: header.display_name.clone(),
            version: header.version.clone(),
            filename: if filename.is_empty() {
                format!("{item_name}.js")
            } else {
                filename.to_string()
            },
            script: script.into(),
            header: Some(header),
            default_enabled: enabled,
            updated_at: now_ms(),
        };
        let snapshot_custom: Vec<CustomPluginEntry> = {
            let mut reg = self.registry.write().await;
            if let Some(existing) = reg.custom_plugins.iter_mut().find(|p| p.name == item_name) {
                *existing = item;
            } else {
                reg.custom_plugins.push(item);
            }
            reg.custom_plugins.clone()
        };
        if let Ok(st) = self.storage.lock() {
            st.save_custom_plugins(&snapshot_custom);
        }
        let pn = item_name.clone();
        self.host
            .update_backend_plugins_config(Box::new(move |cfg_map| {
                let prev_overrides = cfg_map
                    .get(&pn)
                    .and_then(|v| v.get("argOverrides"))
                    .and_then(Value::as_object)
                    .cloned()
                    .unwrap_or_default();
                cfg_map.insert(
                    pn,
                    json!({
                        "enabled": enabled,
                        "argOverrides": prev_overrides,
                    }),
                );
            }))
            .await;

        // If already loaded, reload with updated script; otherwise reconcile
        let was_active = self
            .registry
            .read()
            .await
            .active_hosts
            .contains_key(&item_name);
        if enabled && was_active {
            self.load_plugin(&item_name).await;
        } else {
            self.reconcile_enabled_plugins().await;
        }
        Ok(self.list_plugins().await)
    }

    pub async fn remove_plugin(&self, name: &str) -> Result<Vec<PluginListItem>, String> {
        let n = name.trim();
        let updated_custom: Option<Vec<CustomPluginEntry>> = {
            let mut reg = self.registry.write().await;
            let prev_len = reg.custom_plugins.len();
            reg.custom_plugins.retain(|p| p.name != n);
            reg.last_errors.remove(n);
            if reg.custom_plugins.len() != prev_len {
                Some(reg.custom_plugins.clone())
            } else {
                None
            }
        };
        if let Some(list) = updated_custom {
            if let Ok(st) = self.storage.lock() {
                st.save_custom_plugins(&list);
            }
        }
        self.unload_plugin(n).await;
        let key = n.to_string();
        self.host
            .update_backend_plugins_config(Box::new(move |cfg_map| {
                cfg_map.remove(&key);
            }))
            .await;
        Ok(self.list_plugins().await)
    }

    pub async fn toggle_plugin(
        &self,
        name: &str,
        enabled: bool,
    ) -> Result<Vec<PluginListItem>, String> {
        let n = name.trim();
        let exists = {
            let reg = self.registry.read().await;
            Self::get_plugin_entry_from_reg(&reg, n).is_some()
        };
        if !exists {
            return Err(format!("플러그인 '{n}'을 찾을 수 없습니다."));
        }
        let key = n.to_string();
        self.host
            .update_backend_plugins_config(Box::new(move |cfg_map| {
                let prev_overrides = cfg_map
                    .get(&key)
                    .and_then(|v| v.get("argOverrides"))
                    .and_then(Value::as_object)
                    .cloned()
                    .unwrap_or_default();
                cfg_map.insert(
                    key,
                    json!({
                        "enabled": enabled,
                        "argOverrides": prev_overrides,
                    }),
                );
            }))
            .await;
        if enabled {
            self.load_plugin(n).await;
        } else {
            self.unload_plugin(n).await;
        }
        Ok(self.list_plugins().await)
    }

    pub async fn update_plugin_args(
        &self,
        name: &str,
        next_args: &Map<String, Value>,
    ) -> Result<Vec<PluginListItem>, String> {
        let n = name.trim();
        let entry = {
            let reg = self.registry.read().await;
            Self::get_plugin_entry_from_reg(&reg, n)
        }
        .ok_or_else(|| format!("플러그인 '{n}'을 찾을 수 없습니다."))?;

        let mut coerced = Map::new();
        for (k, v) in next_args {
            if k.is_empty() {
                continue;
            }
            let is_int = entry
                .header
                .args
                .iter()
                .any(|a| a.key == *k && a.arg_type == "int");
            if is_int && !v.is_null() && v.as_str() != Some("") {
                let num = v
                    .as_f64()
                    .or_else(|| v.as_str().and_then(|s| s.parse::<f64>().ok()))
                    .unwrap_or(0.0);
                if num.fract() == 0.0 {
                    coerced.insert(k.clone(), json!(num as i64));
                } else {
                    coerced.insert(k.clone(), json!(num));
                }
            } else {
                coerced.insert(k.clone(), v.clone());
            }
        }
        let key = n.to_string();
        let default_enabled = entry.source == "custom" && entry.default_enabled;
        self.host
            .update_backend_plugins_config(Box::new(move |cfg_map| {
                let prev_enabled = cfg_map
                    .get(&key)
                    .and_then(|v| v.get("enabled"))
                    .and_then(Value::as_bool)
                    .unwrap_or(default_enabled);
                let mut overrides = cfg_map
                    .get(&key)
                    .and_then(|v| v.get("argOverrides"))
                    .and_then(Value::as_object)
                    .cloned()
                    .unwrap_or_default();
                for (k, v) in coerced {
                    overrides.insert(k, v);
                }
                cfg_map.insert(
                    key,
                    json!({
                        "enabled": prev_enabled,
                        "argOverrides": overrides,
                    }),
                );
            }))
            .await;
        Ok(self.list_plugins().await)
    }

    // ---- Cache & Dirty Store Replay ----
    pub async fn invalidate_read_cache(&self) {
        if let Ok(mut st) = self.storage.lock() {
            st.invalidate_read_cache("");
        }
    }

    async fn cached_rpc_read(
        &self,
        cache_key: &str,
        method: &str,
        args: Vec<Value>,
        timeout_ms: u64,
    ) -> Result<Value, String> {
        let (token, read) = {
            let mut st = self.storage.lock().map_err(|e| e.to_string())?;
            if let Some(hit) = st.get_fresh_read_cache(cache_key) {
                return Ok(hit);
            }
            st.join_or_start_read(cache_key, || {
                let host = self.host.clone();
                let method = method.to_string();
                Box::pin(async move { host.rpc_invoke(&method, args, timeout_ms).await })
            })
        };
        let res = read.await;
        if let Ok(mut st) = self.storage.lock() {
            let still_current = st.finish_read(cache_key, token);
            if let Ok(ref val) = res {
                if still_current && (method != "db.getDatabase" || val.is_object()) {
                    st.put_read_cache(cache_key.to_string(), val.clone());
                }
            }
        }
        res
    }

    pub async fn flush_dirty_store_ops(&self) -> (usize, usize) {
        if !self.host.is_rpc_connected().await {
            let rem = self
                .storage
                .lock()
                .map(|s| s.dirty_store_ops.len())
                .unwrap_or(0);
            return (0, rem);
        }
        let _guard = self.flush_dirty_lock.lock().await;
        let ops: Vec<(String, DirtyStoreOp)> = self
            .storage
            .lock()
            .map(|st| {
                st.dirty_store_order
                    .iter()
                    .filter_map(|dk| {
                        st.dirty_store_ops
                            .get(dk)
                            .map(|op| (dk.clone(), op.clone()))
                    })
                    .collect()
            })
            .unwrap_or_default();
        if ops.is_empty() {
            return (0, 0);
        }
        let mut flushed = 0usize;
        for (dk, entry) in ops {
            if !self.host.is_rpc_connected().await {
                break;
            }
            let res = match entry.op.as_str() {
                "clear" => {
                    self.host
                        .rpc_invoke(&format!("{}.clear", entry.store_kind), vec![], 15_000)
                        .await
                }
                "remove" => {
                    self.host
                        .rpc_invoke(
                            &format!("{}.removeItem", entry.store_kind),
                            vec![json!(entry.key)],
                            15_000,
                        )
                        .await
                }
                _ => {
                    self.host
                        .rpc_invoke(
                            &format!("{}.setItem", entry.store_kind),
                            vec![json!(entry.key), entry.value.unwrap_or(Value::Null)],
                            15_000,
                        )
                        .await
                }
            };
            if res.is_ok() {
                if let Ok(mut st) = self.storage.lock() {
                    st.remove_dirty_op(&dk);
                    st.delete_read_cache_key(&format!("store:{}:{}", entry.store_kind, entry.key));
                    st.delete_read_cache_key(&format!("storeKeys:{}", entry.store_kind));
                    st.storage_dirty = true;
                }
                flushed += 1;
            } else {
                break;
            }
        }
        if flushed > 0 {
            self.schedule_storage_save();
        }
        let rem = self
            .storage
            .lock()
            .map(|s| s.dirty_store_ops.len())
            .unwrap_or(0);
        (flushed, rem)
    }

    // ---- Shared Storage Primitives ----
    async fn store_get(&self, store_kind: &str, key: &str, plugin_name: &str) -> Value {
        let dirty_val: Option<Value> = {
            let Ok(mut st) = self.storage.lock() else {
                return Value::Null;
            };
            st.record_storage_event(plugin_name, "read", store_kind, key, true, "");
            if let Some(dirty) = st.dirty_store_ops.get(&format!("{store_kind}\0{key}")) {
                let v = if dirty.op == "remove" {
                    Value::Null
                } else {
                    dirty.value.clone().unwrap_or(Value::Null)
                };
                Some(v)
            } else if st
                .dirty_store_ops
                .get(&format!("{store_kind}\0*"))
                .is_some_and(|d| d.op == "clear")
            {
                Some(Value::Null)
            } else {
                None
            }
        };
        if let Some(v) = dirty_val {
            return v;
        }

        if store_kind == "pluginStorage" {
            let turn_hit = {
                let reg = self.registry.read().await;
                if reg.turn_cache.active {
                    reg.turn_cache.plugin_store_cache.get(key).cloned()
                } else {
                    None
                }
            };
            if let Some(v) = turn_hit {
                return v;
            }
        }

        let val = if self.host.is_rpc_connected().await {
            match self
                .cached_rpc_read(
                    &format!("store:{store_kind}:{key}"),
                    &format!("{store_kind}.getItem"),
                    vec![json!(key)],
                    15_000,
                )
                .await
            {
                Ok(v) => v,
                Err(_) => self
                    .storage
                    .lock()
                    .map(|st| st.read_fallback_store(store_kind, key))
                    .unwrap_or(Value::Null),
            }
        } else {
            self.storage
                .lock()
                .map(|st| st.read_fallback_store(store_kind, key))
                .unwrap_or(Value::Null)
        };

        if store_kind == "pluginStorage" {
            let mut reg = self.registry.write().await;
            if reg.turn_cache.active {
                reg.turn_cache
                    .plugin_store_cache
                    .insert(key.to_string(), val.clone());
            }
        }
        val
    }

    async fn store_set(
        &self,
        store_kind: &str,
        key: &str,
        value: Value,
        plugin_name: &str,
    ) -> bool {
        let normalized = {
            let Ok(mut st) = self.storage.lock() else {
                return false;
            };
            st.delete_read_cache_key(&format!("store:{store_kind}:{key}"));
            st.delete_read_cache_key(&format!("storeKeys:{store_kind}"));
            st.write_fallback_store(store_kind, key, &value)
        };
        if store_kind == "pluginStorage" {
            let mut reg = self.registry.write().await;
            if reg.turn_cache.active {
                reg.turn_cache
                    .plugin_store_cache
                    .insert(key.to_string(), normalized.clone());
            }
        }
        let dk = format!("{store_kind}\0{key}");
        if self.host.is_rpc_connected().await {
            let has_dirty = self
                .storage
                .lock()
                .map(|s| !s.dirty_store_ops.is_empty())
                .unwrap_or(false);
            if has_dirty {
                let _ = self.flush_dirty_store_ops().await;
            }
            match self
                .host
                .rpc_invoke(
                    &format!("{store_kind}.setItem"),
                    vec![json!(key), normalized.clone()],
                    15_000,
                )
                .await
            {
                Ok(_) => {
                    if let Ok(mut st) = self.storage.lock() {
                        st.remove_dirty_op(&dk);
                        st.record_storage_event(plugin_name, "write", store_kind, key, true, "");
                        st.storage_dirty = true;
                    }
                }
                Err(e) => {
                    if let Ok(mut st) = self.storage.lock() {
                        st.insert_dirty_op(
                            dk,
                            DirtyStoreOp {
                                store_kind: store_kind.to_string(),
                                key: key.to_string(),
                                op: "set".to_string(),
                                value: Some(normalized),
                            },
                        );
                        st.record_storage_event(plugin_name, "write", store_kind, key, false, &e);
                        st.storage_dirty = true;
                    }
                }
            }
        } else if let Ok(mut st) = self.storage.lock() {
            st.insert_dirty_op(
                dk,
                DirtyStoreOp {
                    store_kind: store_kind.to_string(),
                    key: key.to_string(),
                    op: "set".to_string(),
                    value: Some(normalized),
                },
            );
            st.record_storage_event(plugin_name, "write", store_kind, key, true, "");
            st.storage_dirty = true;
        }
        self.schedule_storage_save();
        self.schedule_ledger_save();
        true
    }

    async fn store_remove(&self, store_kind: &str, key: &str, plugin_name: &str) -> bool {
        if let Ok(mut st) = self.storage.lock() {
            st.delete_read_cache_key(&format!("store:{store_kind}:{key}"));
            st.delete_read_cache_key(&format!("storeKeys:{store_kind}"));
            match store_kind {
                "pluginStorage" => {
                    st.fallback_plugin_store.remove(key);
                }
                "safeLocalStorage" => {
                    st.fallback_safe_local.remove(key);
                }
                _ => {
                    st.fallback_local_plugin.remove(key);
                }
            }
        }
        if store_kind == "pluginStorage" {
            let mut reg = self.registry.write().await;
            if reg.turn_cache.active {
                reg.turn_cache
                    .plugin_store_cache
                    .insert(key.to_string(), Value::Null);
            }
        }
        let dk = format!("{store_kind}\0{key}");
        if self.host.is_rpc_connected().await {
            match self
                .host
                .rpc_invoke(
                    &format!("{store_kind}.removeItem"),
                    vec![json!(key)],
                    15_000,
                )
                .await
            {
                Ok(_) => {
                    if let Ok(mut st) = self.storage.lock() {
                        st.remove_dirty_op(&dk);
                        st.record_storage_event(plugin_name, "write", store_kind, key, true, "");
                        st.storage_dirty = true;
                    }
                }
                Err(e) => {
                    if let Ok(mut st) = self.storage.lock() {
                        st.insert_dirty_op(
                            dk,
                            DirtyStoreOp {
                                store_kind: store_kind.to_string(),
                                key: key.to_string(),
                                op: "remove".to_string(),
                                value: None,
                            },
                        );
                        st.record_storage_event(plugin_name, "write", store_kind, key, false, &e);
                        st.storage_dirty = true;
                    }
                }
            }
        } else if let Ok(mut st) = self.storage.lock() {
            st.insert_dirty_op(
                dk,
                DirtyStoreOp {
                    store_kind: store_kind.to_string(),
                    key: key.to_string(),
                    op: "remove".to_string(),
                    value: None,
                },
            );
            st.record_storage_event(plugin_name, "write", store_kind, key, true, "");
            st.storage_dirty = true;
        }
        self.schedule_storage_save();
        self.schedule_ledger_save();
        true
    }

    async fn store_clear(&self, store_kind: &str, plugin_name: &str) -> bool {
        if let Ok(mut st) = self.storage.lock() {
            st.invalidate_read_cache(&format!("store:{store_kind}:"));
            st.delete_read_cache_key(&format!("storeKeys:{store_kind}"));
            match store_kind {
                "pluginStorage" => st.fallback_plugin_store.clear(),
                "safeLocalStorage" => st.fallback_safe_local.clear(),
                _ => st.fallback_local_plugin.clear(),
            }
            st.clear_dirty_ops_for_store(store_kind);
        }
        if store_kind == "pluginStorage" {
            let mut reg = self.registry.write().await;
            if reg.turn_cache.active {
                reg.turn_cache.plugin_store_cache.clear();
            }
        }
        if self.host.is_rpc_connected().await {
            match self
                .host
                .rpc_invoke(&format!("{store_kind}.clear"), vec![], 15_000)
                .await
            {
                Ok(_) => {
                    if let Ok(mut st) = self.storage.lock() {
                        st.record_storage_event(plugin_name, "write", store_kind, "*", true, "");
                        st.storage_dirty = true;
                    }
                }
                Err(e) => {
                    if let Ok(mut st) = self.storage.lock() {
                        st.insert_dirty_op(
                            format!("{store_kind}\0*"),
                            DirtyStoreOp {
                                store_kind: store_kind.to_string(),
                                key: "*".to_string(),
                                op: "clear".to_string(),
                                value: None,
                            },
                        );
                        st.record_storage_event(plugin_name, "write", store_kind, "*", false, &e);
                        st.storage_dirty = true;
                    }
                }
            }
        } else if let Ok(mut st) = self.storage.lock() {
            st.insert_dirty_op(
                format!("{store_kind}\0*"),
                DirtyStoreOp {
                    store_kind: store_kind.to_string(),
                    key: "*".to_string(),
                    op: "clear".to_string(),
                    value: None,
                },
            );
            st.record_storage_event(plugin_name, "write", store_kind, "*", true, "");
            st.storage_dirty = true;
        }
        self.schedule_storage_save();
        self.schedule_ledger_save();
        true
    }

    async fn store_keys(&self, store_kind: &str, plugin_name: &str) -> Vec<String> {
        let has_pending_clear = if let Ok(mut st) = self.storage.lock() {
            st.record_storage_event(plugin_name, "read", store_kind, "*", true, "");
            st.dirty_store_ops.contains_key(&format!("{store_kind}\0*"))
        } else {
            false
        };

        let base_keys: Vec<String> = if has_pending_clear {
            Vec::new()
        } else if self.host.is_rpc_connected().await {
            match self
                .cached_rpc_read(
                    &format!("storeKeys:{store_kind}"),
                    &format!("{store_kind}.keys"),
                    vec![],
                    15_000,
                )
                .await
            {
                Ok(v) => v
                    .as_array()
                    .map(|arr| arr.iter().map(value_to_plain_str).collect())
                    .unwrap_or_default(),
                Err(_) => self.fallback_keys(store_kind),
            }
        } else {
            self.fallback_keys(store_kind)
        };

        let mut key_set: HashSet<String> = base_keys.into_iter().collect();
        if let Ok(st) = self.storage.lock() {
            let prefix = format!("{store_kind}\0");
            for (dk, entry) in &st.dirty_store_ops {
                if !dk.starts_with(&prefix) {
                    continue;
                }
                if entry.op == "set" && !entry.key.is_empty() {
                    key_set.insert(entry.key.clone());
                } else if entry.op == "remove" && !entry.key.is_empty() {
                    key_set.remove(&entry.key);
                }
            }
        }
        key_set.into_iter().collect()
    }

    fn fallback_keys(&self, store_kind: &str) -> Vec<String> {
        let Ok(st) = self.storage.lock() else {
            return Vec::new();
        };
        match store_kind {
            "pluginStorage" => st.fallback_plugin_store.keys().cloned().collect(),
            "safeLocalStorage" => st.fallback_safe_local.keys().cloned().collect(),
            _ => st.fallback_local_plugin.keys().cloned().collect(),
        }
    }

    // ---- Shared DB Primitives ----
    fn ensure_stable_ids(
        char_obj: Option<&Value>,
        char_idx: isize,
        chat_obj: &mut Value,
        chat_idx: isize,
    ) {
        let Some(co) = chat_obj.as_object_mut() else {
            return;
        };
        let raw_owner = char_obj
            .and_then(|c| c.get("chaId"))
            .and_then(Value::as_str)
            .map(str::to_string)
            .unwrap_or_else(|| char_idx.max(0).to_string());
        let owner_clean: String = raw_owner
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                    c
                } else {
                    '_'
                }
            })
            .collect();
        if co
            .get("id")
            .and_then(Value::as_str)
            .is_none_or(|s| s.trim().is_empty())
        {
            co.insert(
                "id".into(),
                Value::String(format!("rs-chat-{owner_clean}-{}", chat_idx.max(0))),
            );
        }
        let base_id = co
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or("chat")
            .to_string();
        if let Some(msgs) = co.get_mut("message").and_then(Value::as_array_mut) {
            for (i, m) in msgs.iter_mut().enumerate() {
                if let Some(mo) = m.as_object_mut() {
                    if mo
                        .get("chatId")
                        .and_then(Value::as_str)
                        .is_none_or(|s| s.trim().is_empty())
                    {
                        mo.insert(
                            "chatId".into(),
                            Value::String(format!("rs-msg-{base_id}-{i}")),
                        );
                    }
                }
            }
        }
    }

    fn build_snapshot_char_fallback(snap: &Value) -> Option<Value> {
        let obj = snap.as_object()?;
        let ctx = obj.get("charContext").and_then(Value::as_object);
        let c_idx = obj
            .get("charIndex")
            .and_then(Value::as_i64)
            .unwrap_or(0)
            .max(0) as isize;
        let ch_idx = obj
            .get("chatIndex")
            .and_then(Value::as_i64)
            .unwrap_or(0)
            .max(0) as isize;
        let char_id = ctx
            .and_then(|c| c.get("charId"))
            .and_then(Value::as_str)
            .or_else(|| obj.get("charName").and_then(Value::as_str))
            .map(str::to_string)
            .unwrap_or_else(|| format!("char_{c_idx}"));
        let msgs: Vec<Value> = obj
            .get("messages")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter(|m| {
                        m.get("isFirstMessage").and_then(Value::as_bool) != Some(true)
                            && m.get("index")
                                .and_then(Value::as_i64)
                                .is_some_and(|i| i >= 0)
                    })
                    .map(|m| {
                        let role = if m.get("role").and_then(Value::as_str) == Some("user") {
                            "user"
                        } else {
                            "char"
                        };
                        let data = m
                            .get("raw")
                            .and_then(Value::as_str)
                            .or_else(|| m.get("text").and_then(Value::as_str))
                            .unwrap_or("");
                        let mut mo = Map::new();
                        mo.insert("role".into(), Value::String(role.to_string()));
                        mo.insert("data".into(), Value::String(data.to_string()));
                        if let Some(cid) = m.get("chatId").and_then(Value::as_str) {
                            if !cid.is_empty() {
                                mo.insert("chatId".into(), Value::String(cid.to_string()));
                            }
                        }
                        Value::Object(mo)
                    })
                    .collect()
            })
            .unwrap_or_default();

        let owner_clean: String = char_id
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                    c
                } else {
                    '_'
                }
            })
            .collect();
        let chat_uuid = obj
            .get("chatUuid")
            .and_then(Value::as_str)
            .or_else(|| obj.get("chatId").and_then(Value::as_str))
            .map(str::to_string)
            .unwrap_or_else(|| format!("rs-chat-{owner_clean}-{ch_idx}"));
        let mut scriptstate = Map::new();
        if let Some(vars) = obj.get("chatVariables").and_then(Value::as_object) {
            for (k, v) in vars {
                scriptstate.insert(format!("${k}"), Value::String(value_to_plain_str(v)));
            }
        }
        let mut chat_obj = json!({
            "id": chat_uuid,
            "name": obj.get("chatName").and_then(Value::as_str).map(str::to_string).unwrap_or_else(|| format!("Chat {}", ch_idx + 1)),
            "note": ctx.and_then(|c| c.get("note")).and_then(Value::as_str).unwrap_or(""),
            "message": msgs,
            "scriptstate": scriptstate,
            "fmIndex": obj.get("fmIndex").and_then(Value::as_i64).unwrap_or(-1),
        });

        let mut chats_vec = vec![Value::Null; (ch_idx as usize) + 1];
        chats_vec[ch_idx as usize] = chat_obj.clone();
        let mut char_obj = json!({
            "chaId": char_id,
            "name": ctx.and_then(|c| c.get("name")).and_then(Value::as_str).or_else(|| obj.get("charName").and_then(Value::as_str)).unwrap_or("Character"),
            "lowLevelAccess": ctx.and_then(|c| c.get("lowLevelAccess")).and_then(Value::as_bool).unwrap_or(false),
            "desc": ctx.and_then(|c| c.get("desc")).and_then(Value::as_str).unwrap_or(""),
            "personality": ctx.and_then(|c| c.get("personality")).and_then(Value::as_str).unwrap_or(""),
            "scenario": ctx.and_then(|c| c.get("scenario")).and_then(Value::as_str).unwrap_or(""),
            "systemPrompt": ctx.and_then(|c| c.get("systemPrompt")).and_then(Value::as_str).unwrap_or(""),
            "replaceGlobalNote": ctx.and_then(|c| c.get("replaceGlobalNote")).and_then(Value::as_str).unwrap_or(""),
            "chatPage": ch_idx,
            "chats": chats_vec,
        });
        Self::ensure_stable_ids(Some(&char_obj), c_idx, &mut chat_obj, ch_idx);
        if let Some(arr) = char_obj.get_mut("chats").and_then(Value::as_array_mut) {
            arr[ch_idx as usize] = chat_obj;
        }
        Some(char_obj)
    }

    async fn get_or_seed_fallback_char(&self, c_idx: isize) -> Option<Value> {
        let snap = self.host.get_fallback_snapshot().await;
        let Ok(mut st) = self.storage.lock() else {
            return None;
        };
        let mut cached = st.fallback_char_cache.get(&c_idx).cloned();
        if let Some(ref snap_val) = snap {
            if snap_val.get("charIndex").and_then(Value::as_i64) == Some(c_idx as i64) {
                if let Some(fresh) = Self::build_snapshot_char_fallback(snap_val) {
                    if let Some(ref mut cur) = cached {
                        let ch_idx = snap_val
                            .get("chatIndex")
                            .and_then(Value::as_i64)
                            .unwrap_or(0)
                            .max(0) as usize;
                        let fresh_chat = fresh
                            .get("chats")
                            .and_then(Value::as_array)
                            .and_then(|a| a.get(ch_idx))
                            .cloned();
                        if let Some(mut fchat) = fresh_chat {
                            let cur_snap_id = cur
                                .get("chats")
                                .and_then(Value::as_array)
                                .and_then(|a| a.get(ch_idx))
                                .and_then(|c| c.get("id"))
                                .and_then(Value::as_str)
                                .unwrap_or("");
                            let cur_len = cur
                                .get("chats")
                                .and_then(Value::as_array)
                                .and_then(|a| a.get(ch_idx))
                                .and_then(|c| c.get("message"))
                                .and_then(Value::as_array)
                                .map(|a| a.len())
                                .unwrap_or(0);
                            let fresh_id = fchat.get("id").and_then(Value::as_str).unwrap_or("");
                            let fresh_len = fchat
                                .get("message")
                                .and_then(Value::as_array)
                                .map(|a| a.len())
                                .unwrap_or(0);
                            if cur_len == 0 || cur_snap_id != fresh_id || fresh_len > cur_len {
                                if !cur.get("chats").is_some_and(Value::is_array) {
                                    if let Some(co) = cur.as_object_mut() {
                                        co.insert("chats".into(), Value::Array(Vec::new()));
                                    }
                                }
                                if let Some(chats) =
                                    cur.get_mut("chats").and_then(Value::as_array_mut)
                                {
                                    while chats.len() <= ch_idx {
                                        chats.push(Value::Null);
                                    }
                                    Self::ensure_stable_ids(
                                        None,
                                        c_idx,
                                        &mut fchat,
                                        ch_idx as isize,
                                    );
                                    chats[ch_idx] = fchat;
                                }
                            }
                        }
                    } else {
                        st.fallback_char_cache.insert(c_idx, fresh.clone());
                        cached = Some(fresh);
                    }
                }
            }
        }
        cached
    }

    async fn db_get_current_indices(&self) -> (isize, isize) {
        {
            let reg = self.registry.read().await;
            if reg.turn_cache.active && reg.turn_cache.char_index >= 0 {
                return (reg.turn_cache.char_index, reg.turn_cache.chat_index.max(0));
            }
        }
        if let Some(loc) = self.host.get_fallback_location().await {
            return loc;
        }
        {
            let reg = self.registry.read().await;
            if reg.last_active_location.0 >= 0 {
                return (
                    reg.last_active_location.0,
                    reg.last_active_location.1.max(0),
                );
            }
        }
        if self.host.is_rpc_connected().await {
            if let Ok(idx) = self
                .host
                .rpc_invoke("db.getCurrentIndices", vec![], 10_000)
                .await
            {
                if let Some(obj) = idx.as_object() {
                    let ci = obj
                        .get("viewCharIndex")
                        .and_then(Value::as_i64)
                        .filter(|&v| v >= 0)
                        .or_else(|| obj.get("charIndex").and_then(Value::as_i64))
                        .unwrap_or(0);
                    let chi = obj
                        .get("viewChatIndex")
                        .and_then(Value::as_i64)
                        .filter(|&v| v >= 0)
                        .or_else(|| obj.get("chatIndex").and_then(Value::as_i64))
                        .unwrap_or(0)
                        .max(0);
                    return (ci as isize, chi as isize);
                }
            }
        }
        (0, 0)
    }

    async fn db_get_character_from_index(&self, c_idx: isize) -> Option<Value> {
        if c_idx < 0 {
            return None;
        }
        {
            let reg = self.registry.read().await;
            if reg.turn_cache.active && reg.turn_cache.char_index == c_idx {
                if let Some(mut copy) = reg.turn_cache.char_obj.clone() {
                    if let Some(ref chat_obj) = reg.turn_cache.chat_obj {
                        let chi = reg.turn_cache.chat_index.max(0) as usize;
                        if let Some(chats) = copy.get_mut("chats").and_then(Value::as_array_mut) {
                            while chats.len() <= chi {
                                chats.push(Value::Null);
                            }
                            chats[chi] = chat_obj.clone();
                        }
                    }
                    let cha_id = copy
                        .get("chaId")
                        .and_then(Value::as_str)
                        .map(str::to_string);
                    let ref_char = cha_id.map(|id| json!({ "chaId": id }));
                    if let Some(chats) = copy.get_mut("chats").and_then(Value::as_array_mut) {
                        for (ci, ch) in chats.iter_mut().enumerate() {
                            Self::ensure_stable_ids(ref_char.as_ref(), c_idx, ch, ci as isize);
                        }
                    }
                    return Some(copy);
                }
            }
        }
        if self.host.is_rpc_connected().await {
            if let Ok(mut ch) = self
                .cached_rpc_read(
                    &format!("dbChar:{c_idx}"),
                    "db.getCharacter",
                    vec![json!(c_idx)],
                    15_000,
                )
                .await
            {
                if ch.is_object() {
                    let cha_id = ch.get("chaId").and_then(Value::as_str).map(str::to_string);
                    let ref_char = cha_id.map(|id| json!({ "chaId": id }));
                    if let Some(chats) = ch.get_mut("chats").and_then(Value::as_array_mut) {
                        for (ci, c) in chats.iter_mut().enumerate() {
                            Self::ensure_stable_ids(ref_char.as_ref(), c_idx, c, ci as isize);
                        }
                    }
                    if let Ok(mut st) = self.storage.lock() {
                        st.fallback_char_cache.insert(c_idx, ch.clone());
                    }
                    return Some(ch);
                }
            }
        }
        self.get_or_seed_fallback_char(c_idx).await
    }

    async fn db_set_character_to_index(&self, c_idx: isize, mut char_obj: Value) -> bool {
        if c_idx < 0 || !char_obj.is_object() {
            return false;
        }
        if let Ok(mut st) = self.storage.lock() {
            st.invalidate_read_cache("db:");
            st.invalidate_read_cache(&format!("dbChar:{c_idx}"));
            st.invalidate_read_cache(&format!("dbChat:{c_idx}:"));
        }
        let cha_id = char_obj
            .get("chaId")
            .and_then(Value::as_str)
            .map(str::to_string);
        let ref_char = cha_id.map(|id| json!({ "chaId": id }));
        if let Some(chats) = char_obj.get_mut("chats").and_then(Value::as_array_mut) {
            for (ci, c) in chats.iter_mut().enumerate() {
                Self::ensure_stable_ids(ref_char.as_ref(), c_idx, c, ci as isize);
            }
        }
        {
            let mut reg = self.registry.write().await;
            if reg.turn_cache.active && reg.turn_cache.char_index == c_idx {
                let chi = reg.turn_cache.chat_index.max(0) as usize;
                reg.turn_cache.char_obj = Some(char_obj.clone());
                if let Some(ch) = char_obj
                    .get("chats")
                    .and_then(Value::as_array)
                    .and_then(|a| a.get(chi))
                {
                    reg.turn_cache.chat_obj = Some(ch.clone());
                }
            }
        }
        if let Ok(mut st) = self.storage.lock() {
            st.fallback_char_cache.insert(c_idx, char_obj.clone());
        }
        if let Ok(mut tr) = self.tracker.lock() {
            tr.mark_actions(|act| act.db_mutated = true);
        }
        if self.host.is_rpc_connected().await {
            let _ = self
                .host
                .rpc_invoke(
                    "db.setCharacter",
                    vec![json!(c_idx), char_obj.clone()],
                    15_000,
                )
                .await;
        }
        self.host
            .on_db_mutated(c_idx, None, Some(char_obj), None)
            .await;
        true
    }

    async fn db_get_chat_from_index(&self, c_idx: isize, ch_idx: isize) -> Option<Value> {
        if c_idx < 0 || ch_idx < 0 {
            return None;
        }
        {
            let reg = self.registry.read().await;
            if reg.turn_cache.active
                && reg.turn_cache.char_index == c_idx
                && reg.turn_cache.chat_index == ch_idx
            {
                if let Some(mut chat) = reg.turn_cache.chat_obj.clone() {
                    Self::ensure_stable_ids(
                        reg.turn_cache.char_obj.as_ref(),
                        c_idx,
                        &mut chat,
                        ch_idx,
                    );
                    return Some(chat);
                }
            }
        }
        if self.host.is_rpc_connected().await {
            if let Ok(mut chat) = self
                .cached_rpc_read(
                    &format!("dbChat:{c_idx}:{ch_idx}"),
                    "db.getChat",
                    vec![json!(c_idx), json!(ch_idx)],
                    15_000,
                )
                .await
            {
                if chat.is_object() {
                    Self::ensure_stable_ids(None, c_idx, &mut chat, ch_idx);
                    return Some(chat);
                }
            }
        }
        let fb = self.get_or_seed_fallback_char(c_idx).await?;
        let mut chat = fb
            .get("chats")
            .and_then(Value::as_array)
            .and_then(|a| a.get(ch_idx as usize))
            .cloned()?;
        Self::ensure_stable_ids(Some(&fb), c_idx, &mut chat, ch_idx);
        Some(chat)
    }

    async fn db_set_chat_to_index(&self, c_idx: isize, ch_idx: isize, mut chat_obj: Value) -> bool {
        if c_idx < 0 || ch_idx < 0 || !chat_obj.is_object() {
            return false;
        }
        if let Ok(mut st) = self.storage.lock() {
            st.invalidate_read_cache("db:");
            st.delete_read_cache_key(&format!("dbChar:{c_idx}"));
            st.delete_read_cache_key(&format!("dbChat:{c_idx}:{ch_idx}"));
        }
        let cached_char = {
            let st_char = self
                .storage
                .lock()
                .ok()
                .and_then(|st| st.fallback_char_cache.get(&c_idx).cloned());
            let reg = self.registry.read().await;
            st_char.or_else(|| reg.turn_cache.char_obj.clone())
        };
        Self::ensure_stable_ids(cached_char.as_ref(), c_idx, &mut chat_obj, ch_idx);
        {
            let mut reg = self.registry.write().await;
            if reg.turn_cache.active
                && reg.turn_cache.char_index == c_idx
                && reg.turn_cache.chat_index == ch_idx
            {
                reg.turn_cache.chat_obj = Some(chat_obj.clone());
                if let Some(ref mut ch) = reg.turn_cache.char_obj {
                    if let Some(chats) = ch.get_mut("chats").and_then(Value::as_array_mut) {
                        while chats.len() <= ch_idx as usize {
                            chats.push(Value::Null);
                        }
                        chats[ch_idx as usize] = chat_obj.clone();
                    }
                }
            }
        }
        let mut fb = self.get_or_seed_fallback_char(c_idx).await.unwrap_or_else(
            || json!({ "chaId": format!("char_{c_idx}"), "name": "Character", "chats": [] }),
        );
        if !fb.get("chats").is_some_and(Value::is_array) {
            if let Some(fo) = fb.as_object_mut() {
                fo.insert("chats".into(), Value::Array(Vec::new()));
            }
        }
        if let Some(chats) = fb.get_mut("chats").and_then(Value::as_array_mut) {
            while chats.len() <= ch_idx as usize {
                chats.push(Value::Null);
            }
            chats[ch_idx as usize] = chat_obj.clone();
        }
        if let Ok(mut st) = self.storage.lock() {
            st.fallback_char_cache.insert(c_idx, fb);
        }
        if let Ok(mut tr) = self.tracker.lock() {
            tr.mark_actions(|act| act.db_mutated = true);
        }
        if self.host.is_rpc_connected().await {
            let _ = self
                .host
                .rpc_invoke(
                    "db.setChat",
                    vec![json!(c_idx), json!(ch_idx), chat_obj.clone()],
                    15_000,
                )
                .await;
        }
        self.host
            .on_db_mutated(c_idx, Some(ch_idx), None, Some(chat_obj))
            .await;
        true
    }

    async fn db_get_database(&self, keys: Value) -> Value {
        let want = if keys.is_null() {
            Value::String("all".to_string())
        } else {
            keys
        };
        let includes_plugins = want.as_str() == Some("all")
            || want
                .as_array()
                .is_some_and(|a| a.iter().any(|x| x.as_str() == Some("plugins")));
        let includes_heavy = want.as_str() == Some("all")
            || want.as_array().is_some_and(|a| {
                a.iter()
                    .any(|x| matches!(x.as_str(), Some("plugins" | "characters" | "modules")))
            });

        let mut out = if self.host.is_rpc_connected().await {
            let db_key = match want.as_array() {
                Some(arr) => {
                    let mut parts: Vec<String> = arr.iter().map(value_to_plain_str).collect();
                    parts.sort();
                    format!("db:{}", parts.join(","))
                }
                None => format!("db:{}", value_to_plain_str(&want)),
            };
            match self
                .cached_rpc_read(
                    &db_key,
                    "db.getDatabase",
                    vec![want],
                    if includes_heavy { 60_000 } else { 15_000 },
                )
                .await
            {
                Ok(val) if val.is_object() => val,
                Ok(other) => {
                    tracing::warn!(
                        db_key = %db_key,
                        value_type = %if other.is_null() { "null" } else { "non-object" },
                        "db.getDatabase RPC returned non-object"
                    );
                    json!({})
                }
                Err(err) => {
                    tracing::warn!(db_key = %db_key, error = %err, "db.getDatabase RPC failed");
                    json!({})
                }
            }
        } else {
            let snap = self.host.get_fallback_snapshot().await;
            let c_idx = snap
                .as_ref()
                .and_then(|s| s.get("charIndex"))
                .and_then(Value::as_i64)
                .unwrap_or(0) as isize;
            let fb_char = self.get_or_seed_fallback_char(c_idx).await;
            let persona_name = snap
                .as_ref()
                .and_then(|s| s.get("charContext"))
                .and_then(|c| c.get("personaName"))
                .and_then(Value::as_str)
                .unwrap_or("User");
            let persona_prompt = snap
                .as_ref()
                .and_then(|s| s.get("charContext"))
                .and_then(|c| c.get("personaPrompt"))
                .and_then(Value::as_str)
                .unwrap_or("");
            json!({
                "characters": fb_char.into_iter().collect::<Vec<_>>(),
                "personas": [{ "name": persona_name, "personaPrompt": persona_prompt }],
                "selectedPersona": 0,
                "enabledModules": [],
                "modules": [],
                "plugins": [],
            })
        };

        if !out.is_object() {
            out = json!({});
        }
        {
            let reg = self.registry.read().await;
            if reg.turn_cache.active && reg.turn_cache.char_index >= 0 {
                if let Some(ref c_obj) = reg.turn_cache.char_obj {
                    let ci = reg.turn_cache.char_index as usize;
                    if let Some(chars) = out.get_mut("characters").and_then(Value::as_array_mut) {
                        if ci < chars.len() {
                            let mut clone_c = c_obj.clone();
                            if let Some(ref ch_obj) = reg.turn_cache.chat_obj {
                                let chi = reg.turn_cache.chat_index.max(0) as usize;
                                if let Some(chats) =
                                    clone_c.get_mut("chats").and_then(Value::as_array_mut)
                                {
                                    while chats.len() <= chi {
                                        chats.push(Value::Null);
                                    }
                                    chats[chi] = ch_obj.clone();
                                }
                            }
                            chars[ci] = clone_c;
                        }
                    }
                }
            }
            if includes_plugins {
                let cfg_map = self.host.get_backend_plugins_config().await;
                let mut merged = out
                    .get("plugins")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                for entry in Self::all_known_entries_from_reg(&reg) {
                    if !merged
                        .iter()
                        .any(|p| p.get("name").and_then(Value::as_str) == Some(&entry.name))
                    {
                        merged.push(json!({
                            "name": entry.name,
                            "displayName": entry.display_name,
                            "version": "3.0",
                            "versionOfPlugin": entry.version,
                            "script": &*entry.script,
                            "enabled": Self::is_entry_enabled(&entry, &cfg_map),
                            "allowedIPC": entry.header.allowed_ipc,
                            "realArg": Self::merge_plugin_args(&entry, &cfg_map),
                        }));
                    }
                }
                if let Some(obj) = out.as_object_mut() {
                    obj.insert("plugins".into(), Value::Array(merged));
                }
            }
        }
        out
    }

    async fn db_set_database(&self, method: &str, patch: Value) -> bool {
        if let Ok(mut st) = self.storage.lock() {
            st.invalidate_read_cache("db");
        }
        {
            let mut reg = self.registry.write().await;
            if reg.turn_cache.active {
                let ci = reg.turn_cache.char_index.max(0) as usize;
                let chi = reg.turn_cache.chat_index.max(0) as usize;
                if let Some(c) = patch
                    .get("characters")
                    .and_then(Value::as_array)
                    .and_then(|a| a.get(ci))
                {
                    if c.is_object() {
                        reg.turn_cache.char_obj = Some(c.clone());
                        if let Some(ch) = c
                            .get("chats")
                            .and_then(Value::as_array)
                            .and_then(|a| a.get(chi))
                        {
                            reg.turn_cache.chat_obj = Some(ch.clone());
                        }
                    }
                }
            }
            if let Some(plgs) = patch.get("plugins").and_then(Value::as_array) {
                let mut touched_custom = false;
                for raw_plg in plgs {
                    let Some(p_name) = raw_plg.get("name").and_then(Value::as_str) else {
                        continue;
                    };
                    if p_name == "risustand" {
                        continue;
                    }
                    let Some(next_script) = raw_plg.get("script").and_then(Value::as_str) else {
                        continue;
                    };
                    let next_header = parse_plugin_header(next_script, p_name);
                    if let Some(custom) = reg.custom_plugins.iter_mut().find(|p| p.name == p_name) {
                        custom.display_name = raw_plg
                            .get("displayName")
                            .and_then(Value::as_str)
                            .filter(|s| !s.is_empty())
                            .unwrap_or(&next_header.display_name)
                            .to_string();
                        custom.version = raw_plg
                            .get("versionOfPlugin")
                            .and_then(Value::as_str)
                            .filter(|s| !s.is_empty())
                            .unwrap_or(&next_header.version)
                            .to_string();
                        custom.script = next_script.into();
                        custom.header = Some(next_header.clone());
                        custom.updated_at = now_ms();
                        touched_custom = true;
                    }
                    let is_custom = reg.custom_plugins.iter().any(|p| p.name == p_name);
                    let had_pc = reg.pc_plugins.contains_key(p_name);
                    if had_pc || !is_custom {
                        let prev = reg.pc_plugins.get(p_name).cloned();
                        let header_display = (!next_header.display_name.is_empty())
                            .then_some(next_header.display_name.as_str());
                        let display_name = raw_plg
                            .get("displayName")
                            .and_then(Value::as_str)
                            .filter(|s| !s.is_empty())
                            .or(header_display)
                            .or_else(|| prev.as_ref().map(|x| x.display_name.as_str()))
                            .unwrap_or(p_name)
                            .to_string();
                        let version = raw_plg
                            .get("versionOfPlugin")
                            .and_then(Value::as_str)
                            .filter(|s| !s.is_empty())
                            .or_else(|| prev.as_ref().map(|x| x.version.as_str()))
                            .unwrap_or(&next_header.version)
                            .to_string();
                        let real_arg = raw_plg
                            .get("realArg")
                            .and_then(Value::as_object)
                            .cloned()
                            .or_else(|| prev.as_ref().map(|x| x.pc_real_arg.clone()))
                            .unwrap_or_default();
                        if !had_pc {
                            reg.pc_order.push(p_name.to_string());
                        }
                        reg.pc_plugins.insert(
                            p_name.to_string(),
                            PcPluginEntry {
                                name: p_name.to_string(),
                                display_name,
                                version,
                                script: next_script.into(),
                                header: next_header,
                                pc_real_arg: real_arg,
                                pc_enabled: raw_plg.get("enabled").and_then(Value::as_bool)
                                    != Some(false),
                                updated_at: now_ms(),
                            },
                        );
                    }
                }
                if touched_custom {
                    let list = reg.custom_plugins.clone();
                    if let Ok(st) = self.storage.lock() {
                        st.save_custom_plugins(&list);
                    }
                }
            }
        }
        if self.host.is_rpc_connected().await {
            let timeout = if patch.get("plugins").is_some_and(Value::is_array) {
                60_000
            } else {
                15_000
            };
            let _ = self.host.rpc_invoke(method, vec![patch], timeout).await;
        }
        true
    }

    async fn parse_risu_chat_for_plugin(&self, src: &str, opts: Value) -> String {
        let (ci, chi) = self.db_get_current_indices().await;
        let (char_obj, chat_obj_opt) = tokio::join!(
            self.db_get_character_from_index(ci),
            self.db_get_chat_from_index(ci, chi),
        );
        let mut chat_vars = Map::new();
        if let Some(ss) = chat_obj_opt
            .as_ref()
            .and_then(|c| c.get("scriptstate"))
            .and_then(Value::as_object)
        {
            for (k, v) in ss {
                if !k.is_empty() {
                    let clean = k.strip_prefix('$').unwrap_or(k);
                    chat_vars.insert(clean.to_string(), Value::String(value_to_plain_str(v)));
                }
            }
        }
        let msg_arr_len = chat_obj_opt
            .as_ref()
            .and_then(|c| c.get("message"))
            .and_then(Value::as_array)
            .map(|a| a.len())
            .unwrap_or(0);
        let fallback_idx = msg_arr_len.saturating_sub(1);
        let chat_index = opts
            .get("messageIndex")
            .and_then(Value::as_i64)
            .filter(|&n| n >= 0)
            .map(|n| n as usize)
            .unwrap_or(fallback_idx);
        let snap = self.host.get_fallback_snapshot().await;
        let persona_name = snap
            .as_ref()
            .and_then(|s| s.get("charContext"))
            .and_then(|c| c.get("personaName"))
            .and_then(Value::as_str)
            .unwrap_or("User")
            .to_string();
        let char_name = char_obj
            .as_ref()
            .and_then(|c| c.get("name"))
            .and_then(Value::as_str)
            .unwrap_or("Character")
            .to_string();

        let before_vars = chat_vars.clone();
        let ctx = json!({
            "charName": char_name,
            "personaName": persona_name,
            "chatVars": chat_vars,
            "chatIndex": chat_index,
            "lastMessageId": fallback_idx,
        });
        let (rendered, after_vars) = self.host.eval_cbs_with_vars(src, ctx);
        let run_var = opts
            .get("runVar")
            .and_then(value_to_lenient_bool)
            .unwrap_or(false);
        if run_var && !after_vars.is_empty() && after_vars != before_vars {
            if let Some(mut chat_obj) = chat_obj_opt {
                let mut mutated = false;
                if let Some(chat_map) = chat_obj.as_object_mut() {
                    if !chat_map.get("scriptstate").is_some_and(Value::is_object) {
                        chat_map.insert("scriptstate".into(), Value::Object(Map::new()));
                    }
                    if let Some(ss) = chat_map
                        .get_mut("scriptstate")
                        .and_then(Value::as_object_mut)
                    {
                        for (k, v) in &after_vars {
                            let clean_k = k.strip_prefix('$').unwrap_or(k);
                            if before_vars.get(clean_k) != Some(v) {
                                ss.insert(
                                    format!("${clean_k}"),
                                    Value::String(value_to_plain_str(v)),
                                );
                                mutated = true;
                            }
                        }
                        for old_k in before_vars.keys() {
                            if !after_vars.contains_key(old_k) {
                                ss.remove(&format!("${old_k}"));
                                mutated = true;
                            }
                        }
                    }
                }
                if mutated {
                    {
                        let mut reg = self.registry.write().await;
                        if reg.turn_cache.active
                            && reg.turn_cache.char_index == ci
                            && reg.turn_cache.chat_index == chi
                        {
                            reg.turn_cache.chat_obj = Some(chat_obj.clone());
                        }
                    }
                    let _ = self.db_set_chat_to_index(ci, chi, chat_obj).await;
                }
            }
        }
        rendered
    }

    // ---- Assets ----
    pub async fn read_image(&self, asset_path: &str) -> Option<Vec<u8>> {
        let key = asset_path.trim();
        if key.is_empty() || key.starts_with("[[RS") || key.starts_with("[[rs") {
            return None;
        }
        if self.host.is_rpc_connected().await {
            if let Ok(res) = self
                .host
                .rpc_invoke("asset.readImage", vec![json!(key)], 15_000)
                .await
            {
                if let Some(b64) = res.get("__b64").and_then(Value::as_str) {
                    if let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(b64) {
                        return Some(bytes);
                    }
                }
            }
            return None;
        }
        self.storage
            .lock()
            .ok()
            .and_then(|st| st.fallback_asset_store.get(key).cloned())
    }

    pub async fn save_asset(&self, data: &Value) -> Result<String, String> {
        let buf = decode_binary_arg(data);
        if buf.is_empty() {
            return Ok(String::new());
        }
        if self.host.is_rpc_connected().await {
            let b64 = base64::engine::general_purpose::STANDARD.encode(&buf);
            let res = self
                .host
                .rpc_invoke("asset.saveAsset", vec![json!({ "__b64": b64 })], 20_000)
                .await?;
            return Ok(value_to_plain_str(&res));
        }
        let mime = detect_image_mime_from_buf(&buf);
        let ext: String = mime
            .split('/')
            .nth(1)
            .unwrap_or("png")
            .chars()
            .filter(|c| c.is_ascii_alphanumeric())
            .collect();
        let hash = hex::encode(Sha256::digest(&buf));
        let p = format!("assets/{}.{}", &hash[..16], ext);
        if let Ok(mut st) = self.storage.lock() {
            st.fallback_asset_store.insert(p.clone(), buf);
        }
        Ok(p)
    }

    pub async fn read_inlay(&self, id: &str) -> Option<Value> {
        let key = id.trim();
        if key.is_empty() {
            return None;
        }
        if self.host.is_rpc_connected().await {
            if let Ok(v) = self
                .host
                .rpc_invoke("asset.readInlay", vec![json!(key)], 15_000)
                .await
            {
                if !v.is_null() {
                    return Some(v);
                }
            }
            return None;
        }
        self.storage
            .lock()
            .ok()
            .and_then(|st| st.fallback_inlay_store.get(key).cloned())
    }

    pub async fn create_inlay(
        &self,
        data: &Value,
        name: Option<&str>,
    ) -> Result<Option<String>, String> {
        if let Some(s) = data.as_str() {
            let lower = s.to_ascii_lowercase();
            if lower.starts_with("data:image/") {
                if self.host.is_rpc_connected().await {
                    let payload = match name {
                        Some(n) => json!({ "kind": "dataUri", "dataUri": s, "name": n }),
                        None => json!({ "kind": "dataUri", "dataUri": s }),
                    };
                    let res = self
                        .host
                        .rpc_invoke("asset.createInlay", vec![payload], 20_000)
                        .await?;
                    return Ok(res.as_str().map(str::to_string));
                }
                let id = new_uuid_v4();
                let ext = s
                    .strip_prefix("data:image/")
                    .and_then(|r| r.split(';').next())
                    .unwrap_or("png")
                    .to_ascii_lowercase();
                if let Ok(mut st) = self.storage.lock() {
                    st.fallback_inlay_store.insert(
                        id.clone(),
                        json!({
                            "data": s,
                            "ext": ext,
                            "type": "image",
                            "name": name.unwrap_or(&id),
                            "created": now_ms(),
                        }),
                    );
                }
                return Ok(Some(id));
            }
        }
        let buf = decode_binary_arg(data);
        if buf.is_empty() {
            return Ok(None);
        }
        let b64 = base64::engine::general_purpose::STANDARD.encode(&buf);
        if self.host.is_rpc_connected().await {
            let payload = match name {
                Some(n) => json!({ "kind": "bytes", "__b64": b64, "name": n }),
                None => json!({ "kind": "bytes", "__b64": b64 }),
            };
            let res = self
                .host
                .rpc_invoke("asset.createInlay", vec![payload], 20_000)
                .await?;
            return Ok(res.as_str().map(str::to_string));
        }
        let id = new_uuid_v4();
        let mime = detect_image_mime_from_buf(&buf);
        let ext = mime.split('/').nth(1).unwrap_or("png");
        if let Ok(mut st) = self.storage.lock() {
            st.fallback_inlay_store.insert(
                id.clone(),
                json!({
                    "data": format!("data:{mime};base64,{b64}"),
                    "ext": ext,
                    "type": "image",
                    "name": name.unwrap_or(&id),
                    "created": now_ms(),
                }),
            );
        }
        Ok(Some(id))
    }

    // ---- Proxy Fetch & IPC ----
    async fn proxy_fetch_for_plugin(
        &self,
        plugin_name: &str,
        raw_url: &str,
        opts: &Value,
        is_risu_fetch: bool,
    ) -> Result<Value, String> {
        let parsed = check_url_allowed(raw_url)?;
        let method_str = opts
            .get("method")
            .and_then(Value::as_str)
            .unwrap_or("GET")
            .to_ascii_uppercase();
        let method = reqwest::Method::from_bytes(method_str.as_bytes())
            .map_err(|e| format!("Invalid HTTP method: {e}"))?;

        let mut req_headers = ReqwestHeaderMap::new();
        // Only offer encodings `decode_http_body` understands, whatever the plugin asked for.
        let allowed_encoding = |v: &str| {
            v.split(',')
                .map(str::trim)
                .filter(|e| {
                    let name = e.split(';').next().unwrap_or("").trim();
                    matches!(
                        name.to_ascii_lowercase().as_str(),
                        "gzip" | "deflate" | "identity"
                    )
                })
                .collect::<Vec<_>>()
                .join(", ")
        };
        if let Some(hmap) = opts.get("headers").and_then(Value::as_object) {
            for (k, v) in hmap {
                if v.is_null() {
                    continue;
                }
                let mut val_str = value_to_plain_str(v);
                if k.eq_ignore_ascii_case("accept-encoding") {
                    val_str = allowed_encoding(&val_str);
                    if val_str.is_empty() {
                        continue;
                    }
                }
                if let (Ok(hn), Ok(hv)) = (
                    HeaderName::from_bytes(k.as_bytes()),
                    HeaderValue::from_str(&val_str),
                ) {
                    req_headers.insert(hn, hv);
                }
            }
        }

        let body_is_b64 = opts
            .get("bodyIsB64")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let body_val = opts.get("body");
        let body_bytes: Option<Vec<u8>> = match body_val {
            Some(Value::Null) | None => None,
            Some(Value::String(s)) => {
                if body_is_b64 {
                    base64::engine::general_purpose::STANDARD
                        .decode(s.as_bytes())
                        .ok()
                } else {
                    Some(s.as_bytes().to_vec())
                }
            }
            Some(other) => {
                if !req_headers.contains_key(CONTENT_TYPE) {
                    req_headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
                }
                Some(serde_json::to_vec(other).unwrap_or_default())
            }
        };

        let task_hint = if !plugin_name.is_empty() {
            let mut stage_out = None;
            if let Ok(mut tr) = self.tracker.lock() {
                if let Some(frame) = tr.hook_frame_mut(plugin_name) {
                    frame.fetch_count += 1;
                    stage_out = Some(frame.stage.clone());
                }
            }
            stage_out.map(|st| infer_fetch_hook_task(&parsed, &st))
        } else {
            None
        };
        if let Some(hint) = task_hint {
            self.update_hook_task_detail(plugin_name, &hint, false);
        }

        let mut builder = self
            .http
            .request(method.clone(), parsed.as_str())
            .headers(req_headers);
        if method != reqwest::Method::GET && method != reqwest::Method::HEAD {
            if let Some(bytes) = body_bytes {
                builder = builder.body(bytes);
            }
        }

        let resp = builder.send().await.map_err(|e| e.to_string())?;
        let status = resp.status().as_u16();
        let status_text = resp.status().canonical_reason().unwrap_or("").to_string();
        let ok = resp.status().is_success();
        let mut resp_headers = Map::new();
        for (k, v) in resp.headers() {
            if let Ok(vs) = v.to_str() {
                resp_headers.insert(k.as_str().to_string(), Value::String(vs.to_string()));
            }
        }
        let raw_bytes = resp.bytes().await.map_err(|e| e.to_string())?.to_vec();
        let raw_bytes = decode_http_body(&mut resp_headers, raw_bytes);

        if !is_risu_fetch {
            let b64 = base64::engine::general_purpose::STANDARD.encode(&raw_bytes);
            return Ok(json!({
                "ok": ok,
                "status": status,
                "statusText": status_text,
                "headers": resp_headers,
                "bodyB64": b64,
                "url": parsed.as_str(),
            }));
        }

        let raw_text = String::from_utf8_lossy(&raw_bytes).into_owned();
        let ct = resp_headers
            .get("content-type")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_ascii_lowercase();
        let trimmed = raw_text.trim_start();
        let data = if ct.contains("json") || trimmed.starts_with('{') || trimmed.starts_with('[') {
            serde_json::from_str::<Value>(&raw_text)
                .unwrap_or_else(|_| Value::String(raw_text.clone()))
        } else {
            Value::String(raw_text.clone())
        };
        Ok(json!({
            "ok": ok,
            "status": status,
            "headers": resp_headers,
            "data": data,
            "rawText": raw_text,
        }))
    }

    async fn post_ipc_message(
        &self,
        sender_name: &str,
        target_name: &str,
        channel: &str,
        message: Value,
    ) -> bool {
        let (sender_entry, target_entry, target_vm) = {
            let reg = self.registry.read().await;
            let s = Self::get_plugin_entry_from_reg(&reg, sender_name);
            let t = Self::get_plugin_entry_from_reg(&reg, target_name);
            let vm = reg.active_hosts.get(target_name).map(|i| i.vm.clone());
            (s, t, vm)
        };
        let (Some(sender), Some(target)) = (sender_entry, target_entry) else {
            return false;
        };
        let target_allowed = &target.header.allowed_ipc;
        if !target_allowed.is_empty()
            && !target_allowed.iter().any(|x| x == "*")
            && !target_allowed.iter().any(|x| x == &sender.name)
        {
            return false;
        }
        let sender_allowed = &sender.header.allowed_ipc;
        if !sender_allowed.is_empty()
            && !sender_allowed.iter().any(|x| x == "*")
            && !sender_allowed.iter().any(|x| x == &target.name)
        {
            return false;
        }
        if let Some(vm) = target_vm {
            let msg_clone = message.clone();
            let ch = channel.to_string();
            let s_name = sender.name.clone();
            self.tokio_handle.spawn(async move {
                let _ = vm
                    .call_js(
                        "deliverIpc",
                        json!({
                            "channel": ch,
                            "message": msg_clone,
                            "sender": s_name,
                        }),
                        5000,
                    )
                    .await;
            });
        }
        if let Ok(mut st) = self.storage.lock() {
            st.push_gui_ipc_event(&target.name, channel, message, &sender.name);
        }
        true
    }

    // ---- Dispatcher for VM host calls ----
    async fn handle_vm_host_call(
        &self,
        plugin_name: &str,
        op: &str,
        args: Value,
    ) -> Result<Value, String> {
        let a = args.as_array().map(Vec::as_slice).unwrap_or(&[]);
        let arg0_str = a.first().map(value_to_plain_str).unwrap_or_default();

        match op {
            "getArgument" => {
                let cfg_map = self.host.get_backend_plugins_config().await;
                let reg = self.registry.read().await;
                let Some(entry) = Self::get_plugin_entry_from_reg(&reg, plugin_name) else {
                    return Ok(json!({ "__rsUndefined": true }));
                };
                let merged = Self::merge_plugin_args(&entry, &cfg_map);
                Ok(merged
                    .get(&arg0_str)
                    .cloned()
                    .unwrap_or_else(|| json!({ "__rsUndefined": true })))
            }
            "setArgument" => {
                if !arg0_str.is_empty() {
                    let mut m = Map::new();
                    m.insert(arg0_str, a.get(1).cloned().unwrap_or(Value::Null));
                    let _ = self.update_plugin_args(plugin_name, &m).await?;
                }
                Ok(Value::Bool(true))
            }
            "storeGet" => {
                let key = a.get(1).map(value_to_plain_str).unwrap_or_default();
                Ok(self.store_get(&arg0_str, &key, plugin_name).await)
            }
            "storeSet" => {
                let key = a.get(1).map(value_to_plain_str).unwrap_or_default();
                let val = a.get(2).cloned().unwrap_or(Value::Null);
                Ok(Value::Bool(
                    self.store_set(&arg0_str, &key, val, plugin_name).await,
                ))
            }
            "storeRemove" => {
                let key = a.get(1).map(value_to_plain_str).unwrap_or_default();
                Ok(Value::Bool(
                    self.store_remove(&arg0_str, &key, plugin_name).await,
                ))
            }
            "storeClear" => Ok(Value::Bool(self.store_clear(&arg0_str, plugin_name).await)),
            "storeKeys" => Ok(Value::Array(
                self.store_keys(&arg0_str, plugin_name)
                    .await
                    .into_iter()
                    .map(Value::String)
                    .collect(),
            )),
            "fetch" => {
                let req = a.first().cloned().unwrap_or_else(|| json!({}));
                let url = req.get("url").and_then(Value::as_str).unwrap_or("");
                let is_risu = req
                    .get("isRisuFetch")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                self.proxy_fetch_for_plugin(plugin_name, url, &req, is_risu)
                    .await
            }
            "runLLMModel" => {
                let req = a.first().cloned().unwrap_or_else(|| json!({}));
                let req_mode = req.get("mode").and_then(Value::as_str).unwrap_or("model");
                let phase = self.tracker.lock().ok().and_then(|mut tr| {
                    let frame = tr.hook_frame_mut(plugin_name)?;
                    frame.llm_count += 1;
                    Some(match (req_mode, frame.stage.as_str()) {
                        ("otherAx", "beforeRequest") => "보조 모델(OtherAx) 분석 중",
                        ("otherAx", _) => "보조 모델(OtherAx) 후처리 중",
                        _ => "모델 파이프라인 호출 중",
                    })
                });
                if let Some(msg) = phase {
                    self.update_hook_task_detail(plugin_name, msg, false);
                }
                Ok(self.host.run_llm(req, plugin_name).await)
            }
            "ipcPost" => {
                let target = arg0_str;
                let channel = a.get(1).map(value_to_plain_str).unwrap_or_default();
                let msg = a.get(2).cloned().unwrap_or(Value::Null);
                Ok(Value::Bool(
                    self.post_ipc_message(plugin_name, &target, &channel, msg)
                        .await,
                ))
            }
            "dbGetCurrentCharacterIndex" => Ok(json!(self.db_get_current_indices().await.0)),
            "dbGetCurrentChatIndex" => Ok(json!(self.db_get_current_indices().await.1)),
            "dbGetCharacterActive" => {
                let (ci, _) = self.db_get_current_indices().await;
                Ok(self
                    .db_get_character_from_index(ci)
                    .await
                    .unwrap_or(Value::Null))
            }
            "dbSetCharacterActive" => {
                let (ci, _) = self.db_get_current_indices().await;
                let c = a.first().cloned().unwrap_or(Value::Null);
                Ok(Value::Bool(self.db_set_character_to_index(ci, c).await))
            }
            "dbGetCharacter" => {
                let ci = json_to_i64(a.first()).unwrap_or(-1) as isize;
                Ok(self
                    .db_get_character_from_index(ci)
                    .await
                    .unwrap_or(Value::Null))
            }
            "dbSetCharacter" => {
                let ci = json_to_i64(a.first()).unwrap_or(-1) as isize;
                let c = a.get(1).cloned().unwrap_or(Value::Null);
                Ok(Value::Bool(self.db_set_character_to_index(ci, c).await))
            }
            "dbGetChatActive" => {
                let (ci, chi) = self.db_get_current_indices().await;
                Ok(self
                    .db_get_chat_from_index(ci, chi)
                    .await
                    .unwrap_or(Value::Null))
            }
            "dbSetChatActive" => {
                let (ci, chi) = self.db_get_current_indices().await;
                let chat = a.first().cloned().unwrap_or(Value::Null);
                Ok(Value::Bool(self.db_set_chat_to_index(ci, chi, chat).await))
            }
            "dbGetChat" => {
                let ci = json_to_i64(a.first()).unwrap_or(-1) as isize;
                let chi = json_to_i64(a.get(1)).unwrap_or(-1) as isize;
                Ok(self
                    .db_get_chat_from_index(ci, chi)
                    .await
                    .unwrap_or(Value::Null))
            }
            "dbSetChat" => {
                let ci = json_to_i64(a.first()).unwrap_or(-1) as isize;
                let chi = json_to_i64(a.get(1)).unwrap_or(-1) as isize;
                let chat = a.get(2).cloned().unwrap_or(Value::Null);
                Ok(Value::Bool(self.db_set_chat_to_index(ci, chi, chat).await))
            }
            "dbGetDatabase" => {
                let keys = a.first().cloned().unwrap_or(Value::Null);
                Ok(self.db_get_database(keys).await)
            }
            "dbSetDatabase" => {
                let method = arg0_str;
                let patch = a.get(1).cloned().unwrap_or_else(|| json!({}));
                Ok(Value::Bool(self.db_set_database(&method, patch).await))
            }
            "parseRisuChat" => {
                let opts = a.get(1).cloned().unwrap_or_else(|| json!({}));
                Ok(Value::String(
                    self.parse_risu_chat_for_plugin(&arg0_str, opts).await,
                ))
            }
            "evalCbs" => {
                let ctx = a.get(1).cloned().unwrap_or_else(|| json!({}));
                Ok(Value::String(self.host.eval_cbs(&arg0_str, ctx)))
            }
            "reloadPlugins" => {
                let target = if arg0_str.is_empty() {
                    plugin_name.to_string()
                } else {
                    arg0_str
                };
                if self.host.is_rpc_connected().await {
                    let _ = self
                        .host
                        .rpc_invoke("db.reloadPcPlugins", vec![], 8000)
                        .await;
                }
                if let Some(self_arc) = self.self_weak.read().ok().and_then(|w| w.upgrade()) {
                    self.tokio_handle.spawn(async move {
                        tokio::time::sleep(Duration::from_millis(25)).await;
                        let _ = self_arc.reload_plugins(&target).await;
                    });
                }
                Ok(Value::Bool(true))
            }
            "assetReadImage" => match self.read_image(&arg0_str).await {
                Some(bytes) => Ok(json!({
                    "__b64": base64::engine::general_purpose::STANDARD.encode(bytes)
                })),
                None => Ok(Value::Null),
            },
            "assetSaveAsset" => {
                let data = a.first().cloned().unwrap_or(Value::Null);
                Ok(Value::String(self.save_asset(&data).await?))
            }
            "assetReadInlay" => Ok(self.read_inlay(&arg0_str).await.unwrap_or(Value::Null)),
            "assetCreateInlay" => {
                let data = a.first().cloned().unwrap_or(Value::Null);
                let name = a.get(1).and_then(|v| v.get("name")).and_then(Value::as_str);
                Ok(self
                    .create_inlay(&data, name)
                    .await?
                    .map(Value::String)
                    .unwrap_or(Value::Null))
            }
            _ => Err(format!("Unsupported VM host op: {op}")),
        }
    }

    // ---- Turn Context & Direct Hook Pipeline ----
    pub async fn prepare_turn(&self, char_index: isize, chat_index: isize) {
        self.invalidate_read_cache().await;
        let run_seq = self
            .storage
            .lock()
            .map(|mut st| {
                st.runtime_turn_run_seq += 1;
                st.runtime_turn_run_seq
            })
            .unwrap_or(1);

        let (mut char_obj, mut chat_obj) = if self.host.is_rpc_connected().await {
            let (co_res, cho_res) = tokio::join!(
                self.host
                    .rpc_invoke("db.getCharacter", vec![json!(char_index)], 15_000),
                self.host.rpc_invoke(
                    "db.getChat",
                    vec![json!(char_index), json!(chat_index)],
                    15_000
                ),
            );
            let fallback = self.get_or_seed_fallback_char(char_index).await;
            let co = co_res.ok().filter(Value::is_object).or(fallback);
            let cho = cho_res.ok().filter(Value::is_object).or_else(|| {
                co.as_ref()
                    .and_then(|c| c.get("chats"))
                    .and_then(Value::as_array)
                    .and_then(|a| a.get(chat_index.max(0) as usize))
                    .cloned()
            });
            (co, cho)
        } else {
            let co = self.get_or_seed_fallback_char(char_index).await;
            let cho = co
                .as_ref()
                .and_then(|c| c.get("chats"))
                .and_then(Value::as_array)
                .and_then(|a| a.get(chat_index.max(0) as usize))
                .cloned();
            (co, cho)
        };

        if let Some(ref mut ch) = chat_obj {
            Self::ensure_stable_ids(char_obj.as_ref(), char_index, ch, chat_index);
        }
        if let (Some(ref mut c), Some(ref ch)) = (&mut char_obj, &chat_obj) {
            if !c.get("chats").is_some_and(Value::is_array) {
                if let Some(co) = c.as_object_mut() {
                    co.insert("chats".into(), Value::Array(Vec::new()));
                }
            }
            if let Some(chats) = c.get_mut("chats").and_then(Value::as_array_mut) {
                let idx = chat_index.max(0) as usize;
                while chats.len() <= idx {
                    chats.push(Value::Null);
                }
                chats[idx] = ch.clone();
            }
        }

        let mut reg = self.registry.write().await;
        reg.turn_cache = PluginTurnContext {
            active: true,
            deferred_end: false,
            turn_run_id: run_seq,
            char_index,
            chat_index,
            char_obj,
            chat_obj,
            staged_user_idx: -1,
            staged_user_chat_id: String::new(),
            plugin_store_cache: HashMap::new(),
        };
    }

    pub async fn end_turn(&self, force: bool) {
        let mut reg = self.registry.write().await;
        if !force && reg.pending_chat_outputs > 0 && reg.turn_cache.active {
            reg.turn_cache.deferred_end = true;
            return;
        }
        reg.turn_cache.active = false;
        reg.turn_cache.deferred_end = false;
        reg.turn_cache.staged_user_idx = -1;
        reg.turn_cache.staged_user_chat_id.clear();
        reg.turn_cache.plugin_store_cache.clear();
    }

    pub async fn get_turn_context(&self) -> PluginTurnContext {
        self.registry.read().await.turn_cache.clone()
    }

    pub async fn set_turn_objects(&self, char_obj: Option<Value>, chat_obj: Option<Value>) {
        let mut reg = self.registry.write().await;
        if !reg.turn_cache.active {
            return;
        }
        if let Some(co) = char_obj {
            reg.turn_cache.char_obj = Some(co);
        }
        if let Some(cho) = chat_obj {
            reg.turn_cache.chat_obj = Some(cho);
        }
        let chi = reg.turn_cache.chat_index.max(0) as usize;
        if let (Some(ch), Some(ref mut c)) = (
            reg.turn_cache.chat_obj.clone(),
            &mut reg.turn_cache.char_obj,
        ) {
            if let Some(chats) = c.get_mut("chats").and_then(Value::as_array_mut) {
                while chats.len() <= chi {
                    chats.push(Value::Null);
                }
                chats[chi] = ch;
            }
        }
    }

    pub async fn stage_user_turn_message(&self, user_text: &str) -> isize {
        if user_text.is_empty() {
            return -1;
        }
        let mut reg = self.registry.write().await;
        if !reg.turn_cache.active {
            return -1;
        }
        let Some(ref mut chat_obj) = reg.turn_cache.chat_obj else {
            return -1;
        };
        let Some(co) = chat_obj.as_object_mut() else {
            return -1;
        };
        if !co.get("message").is_some_and(Value::is_array) {
            co.insert("message".into(), Value::Array(Vec::new()));
        }
        let chat_id = new_uuid_v4();
        let idx = if let Some(msgs) = co.get_mut("message").and_then(Value::as_array_mut) {
            msgs.push(json!({
                "role": "user",
                "data": user_text,
                "chatId": chat_id,
                "time": now_ms(),
            }));
            (msgs.len() as isize) - 1
        } else {
            -1
        };
        reg.turn_cache.staged_user_idx = idx;
        reg.turn_cache.staged_user_chat_id = chat_id;
        let chi = reg.turn_cache.chat_index.max(0) as usize;
        let updated_chat = reg.turn_cache.chat_obj.clone();
        if let (Some(uc), Some(ref mut c)) = (updated_chat, &mut reg.turn_cache.char_obj) {
            if let Some(chats) = c.get_mut("chats").and_then(Value::as_array_mut) {
                while chats.len() <= chi {
                    chats.push(Value::Null);
                }
                chats[chi] = uc;
            }
        }
        idx
    }

    pub async fn unstage_user_turn_message(&self) {
        let mut reg = self.registry.write().await;
        let staged = reg.turn_cache.staged_user_idx;
        if !reg.turn_cache.active || staged < 0 {
            return;
        }
        if let Some(msgs) = reg
            .turn_cache
            .chat_obj
            .as_mut()
            .and_then(|c| c.get_mut("message"))
            .and_then(Value::as_array_mut)
        {
            if (staged as usize) < msgs.len() {
                msgs.remove(staged as usize);
            }
        }
        reg.turn_cache.staged_user_idx = -1;
        reg.turn_cache.staged_user_chat_id.clear();
    }

    async fn collect_vms_with_hook<F>(&self, pred: F) -> Vec<(String, String, Arc<PluginVmHandle>)>
    where
        F: Fn(&ActivePluginMeta) -> bool,
    {
        let reg = self.registry.read().await;
        reg.active_order
            .iter()
            .filter_map(|name| {
                let inst = reg.active_hosts.get(name)?;
                let ok = inst.meta.read().map(|m| pred(&m)).unwrap_or(false);
                if ok {
                    Some((
                        name.clone(),
                        inst.entry.display_name.clone(),
                        inst.vm.clone(),
                    ))
                } else {
                    None
                }
            })
            .collect()
    }

    pub async fn run_edit_input(&self, user_text: &str) -> String {
        let targets = self
            .collect_vms_with_hook(|m| m.hooks.script_handlers.iter().any(|h| h == "input"))
            .await;
        let mut out = user_text.to_string();
        for (name, _disp, vm) in targets {
            match vm
                .call_js("runEditInput", json!({ "text": out }), HOOK_TIMEOUT_MS)
                .await
            {
                Ok(v) => {
                    if let Some(s) = v.as_str() {
                        out = s.to_string();
                    }
                }
                Err(e) => {
                    tracing::warn!(plugin = %name, error = %e, "editinput error");
                }
            }
        }
        out
    }

    #[allow(clippy::too_many_arguments)]
    async fn run_hook_step_with_activity<F, Fut>(
        &self,
        stage: &str,
        step: usize,
        total: usize,
        plugin_name: &str,
        display_name: &str,
        initial_task: &str,
        f: F,
    ) -> (Value, usize, usize, Vec<String>)
    where
        F: FnOnce() -> Fut,
        Fut: std::future::Future<Output = Value>,
    {
        let activity_id = self
            .host
            .begin_activity(json!({
                "kind": "plugin_hook",
                "stage": stage,
                "step": step,
                "total": total,
                "pluginName": plugin_name,
                "name": display_name,
                "phase": initial_task,
            }))
            .await;

        let frame_id = {
            let mut tr = self.tracker.lock().unwrap();
            tr.next_id += 1;
            let id = tr.next_id;
            tr.hook_frames.push((
                id,
                HookFrame {
                    stage: stage.to_string(),
                    plugin_name: plugin_name.to_string(),
                    explicit: false,
                    activity_id: activity_id.clone(),
                    logs: Vec::new(),
                    fetch_count: 0,
                    llm_count: 0,
                },
            ));
            id
        };

        let res = f().await;

        let (fetch_count, llm_count, logs) = {
            let mut tr = self.tracker.lock().unwrap();
            match tr.hook_frames.iter().position(|(id, _)| *id == frame_id) {
                Some(pos) => {
                    let (_, f) = tr.hook_frames.remove(pos);
                    (f.fetch_count, f.llm_count, f.logs)
                }
                None => (0, 0, Vec::new()),
            }
        };
        self.host.end_activity(activity_id).await;
        (res, fetch_count, llm_count, logs)
    }

    pub async fn run_before_request(&self, messages: Vec<Value>, mode: &str) -> Vec<Value> {
        let ep_targets = self
            .collect_vms_with_hook(|m| m.hooks.script_handlers.iter().any(|h| h == "process"))
            .await;
        let br_targets = self
            .collect_vms_with_hook(|m| m.hooks.replacers.iter().any(|r| r == "beforeRequest"))
            .await;
        let total = ep_targets.len() + br_targets.len();
        if total == 0 {
            return messages;
        }

        let mut msgs = messages;
        let (eff_run_id, turn_ci, turn_chi, chat_uuid, char_name, chat_name, turn_chat_obj) = {
            let reg = self.registry.read().await;
            let run_id = if reg.turn_cache.active && reg.turn_cache.turn_run_id > 0 {
                reg.turn_cache.turn_run_id
            } else {
                self.storage
                    .lock()
                    .map(|mut st| {
                        st.runtime_turn_run_seq += 1;
                        st.runtime_turn_run_seq
                    })
                    .unwrap_or(1)
            };
            (
                run_id,
                if reg.turn_cache.active {
                    reg.turn_cache.char_index
                } else {
                    reg.last_active_location.0
                },
                if reg.turn_cache.active {
                    reg.turn_cache.chat_index
                } else {
                    reg.last_active_location.1
                },
                reg.turn_cache
                    .chat_obj
                    .as_ref()
                    .and_then(|c| c.get("id"))
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
                reg.turn_cache
                    .char_obj
                    .as_ref()
                    .and_then(|c| c.get("name"))
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
                reg.turn_cache
                    .chat_obj
                    .as_ref()
                    .and_then(|c| c.get("name"))
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
                reg.turn_cache.chat_obj.clone(),
            )
        };

        struct BatchAcc {
            at: u64,
            duration_ms: u64,
            kind: String,
            mode: String,
            turn_run_id: u64,
            char_index: isize,
            chat_index: isize,
            chat_uuid: String,
            char_name: String,
            chat_name: String,
            user_preview: String,
            before_count: usize,
            after_count: usize,
            injected_blocks: Vec<Value>,
            total_injected_chars: usize,
            stripped_count: usize,
            total_removed_chars: usize,
            fetch_count: usize,
            llm_count: usize,
            step_logs: Vec<String>,
            error: String,
            had_before_request: bool,
            has_changed: bool,
        }

        let mut per_plugin_batch: HashMap<String, BatchAcc> = HashMap::new();
        let mut step_idx = 0usize;

        let all_steps: Vec<(String, String, String, Arc<PluginVmHandle>)> = ep_targets
            .into_iter()
            .map(|(n, d, v)| ("editprocess".to_string(), n, d, v))
            .chain(
                br_targets
                    .into_iter()
                    .map(|(n, d, v)| ("beforeRequest".to_string(), n, d, v)),
            )
            .collect();

        for (kind, p_name, disp_name, vm) in all_steps {
            step_idx += 1;
            let initial_task = if kind == "editprocess" {
                "요청 텍스트 전처리 중"
            } else {
                "프롬프트·컨텍스트 구성 중"
            };
            let before_snap = msgs.clone();
            let started_at = now_ms();
            let mut step_err = String::new();

            let (step_val, fetch_count, llm_count, step_logs) = self
                .run_hook_step_with_activity(
                    "beforeRequest",
                    step_idx,
                    total,
                    &p_name,
                    &disp_name,
                    initial_task,
                    || async {
                        if kind == "editprocess" {
                            let (ci, chi) = self.db_get_current_indices().await;
                            let (co, cho) = tokio::join!(
                                self.db_get_character_from_index(ci),
                                self.db_get_chat_from_index(ci, chi),
                            );
                            let snap = self.host.get_fallback_snapshot().await;
                            let persona_name = snap
                                .as_ref()
                                .and_then(|s| s.get("charContext"))
                                .and_then(|c| c.get("personaName"))
                                .and_then(Value::as_str)
                                .unwrap_or("User");
                            let c_name = co
                                .as_ref()
                                .and_then(|c| c.get("name"))
                                .and_then(Value::as_str)
                                .unwrap_or("Character");
                            let mut chat_vars = Map::new();
                            if let Some(ss) = cho
                                .as_ref()
                                .and_then(|c| c.get("scriptstate"))
                                .and_then(Value::as_object)
                            {
                                for (k, v) in ss {
                                    let clean = k.strip_prefix('$').unwrap_or(k);
                                    chat_vars.insert(
                                        clean.to_string(),
                                        Value::String(value_to_plain_str(v)),
                                    );
                                }
                            }
                            let chat_msgs = cho
                                .as_ref()
                                .and_then(|c| c.get("message"))
                                .and_then(Value::as_array)
                                .cloned()
                                .unwrap_or_default();
                            match vm
                                .call_js(
                                    "runEditProcess",
                                    json!({
                                        "messages": msgs,
                                        "chatMessages": chat_msgs,
                                        "chatVars": chat_vars,
                                        "charName": c_name,
                                        "personaName": persona_name,
                                    }),
                                    HOOK_TIMEOUT_MS,
                                )
                                .await
                            {
                                Ok(v) => json!({ "ok": true, "value": v }),
                                Err(e) => json!({ "ok": false, "error": e }),
                            }
                        } else {
                            match vm
                                .call_js(
                                    "runBeforeRequest",
                                    json!({ "messages": msgs, "mode": mode }),
                                    HOOK_TIMEOUT_MS,
                                )
                                .await
                            {
                                Ok(v) => json!({ "ok": true, "value": v }),
                                Err(e) => json!({ "ok": false, "error": e }),
                            }
                        }
                    },
                )
                .await;

            if step_val.get("ok").and_then(Value::as_bool) == Some(true) {
                let inner = step_val.get("value").cloned().unwrap_or(Value::Null);
                if kind == "editprocess" {
                    if let Some(arr) = inner.get("messages").and_then(Value::as_array) {
                        msgs = arr.clone();
                    }
                } else if let Some(arr) = inner.as_array() {
                    msgs = arr.clone();
                } else if let Some(arr) = inner.get("content").and_then(Value::as_array) {
                    msgs = arr.clone();
                }
            } else {
                step_err = step_val
                    .get("error")
                    .and_then(Value::as_str)
                    .unwrap_or("Hook failed")
                    .to_string();
                tracing::warn!(plugin = %p_name, kind = %kind, error = %step_err, "beforeRequest step error");
            }

            let diff = diff_plugin_prompt_injection(&before_snap, &msgs);
            let now = now_ms();
            let duration_ms = now.saturating_sub(started_at);

            let entry = per_plugin_batch.entry(p_name).or_insert_with(|| BatchAcc {
                at: now,
                duration_ms: 0,
                kind: kind.clone(),
                mode: mode.to_string(),
                turn_run_id: eff_run_id,
                char_index: turn_ci,
                chat_index: turn_chi,
                chat_uuid: chat_uuid.clone(),
                char_name: char_name.clone(),
                chat_name: chat_name.clone(),
                user_preview: resolve_last_user_preview(&before_snap, turn_chat_obj.as_ref()),
                before_count: diff.before_count,
                after_count: diff.after_count,
                injected_blocks: Vec::new(),
                total_injected_chars: 0,
                stripped_count: 0,
                total_removed_chars: 0,
                fetch_count: 0,
                llm_count: 0,
                step_logs: Vec::new(),
                error: String::new(),
                had_before_request: false,
                has_changed: false,
            });
            entry.at = now;
            entry.duration_ms += duration_ms;
            entry.after_count = diff.after_count;
            if kind == "beforeRequest" {
                entry.had_before_request = true;
                entry.kind = "beforeRequest".to_string();
            }
            if diff.changed {
                entry.has_changed = true;
            }
            for blk in diff.injected_blocks {
                if entry.injected_blocks.len() >= 32 {
                    break;
                }
                if let Ok(bv) = serde_json::to_value(blk) {
                    entry.injected_blocks.push(bv);
                }
            }
            entry.total_injected_chars = entry
                .injected_blocks
                .iter()
                .map(|b| b.get("addedChars").and_then(Value::as_u64).unwrap_or(0) as usize)
                .sum();
            entry.stripped_count += diff.stripped_count;
            entry.total_removed_chars += diff.total_removed_chars;
            entry.fetch_count += fetch_count;
            entry.llm_count += llm_count;
            for lg in step_logs {
                if entry.step_logs.len() >= 20 {
                    break;
                }
                if entry.step_logs.last().map(String::as_str) != Some(lg.as_str()) {
                    entry.step_logs.push(lg);
                }
            }
            if !step_err.is_empty() {
                if !entry.error.is_empty() {
                    entry.error.push_str("; ");
                }
                entry.error.push_str(&step_err);
            }
        }

        let mut recorded_any = false;
        if let Ok(mut st) = self.storage.lock() {
            for (plugin_name, batch) in per_plugin_batch {
                if !batch.had_before_request && !batch.has_changed && batch.error.is_empty() {
                    continue;
                }
                let seq_id = if mode == "model" || batch.has_changed || !batch.error.is_empty() {
                    st.runtime_recall_seq += 1;
                    Some(st.runtime_recall_seq)
                } else {
                    None
                };
                let rec = st.ensure_ledger_mut(&plugin_name);
                rec.before_request_runs += 1;
                rec.last_before_request_at = batch.at;
                if let Some(id) = seq_id {
                    rec.history.push(json!({
                        "id": id,
                        "at": batch.at,
                        "durationMs": batch.duration_ms,
                        "kind": batch.kind,
                        "mode": batch.mode,
                        "turnRunId": batch.turn_run_id,
                        "charIndex": batch.char_index,
                        "chatIndex": batch.chat_index,
                        "chatUuid": batch.chat_uuid,
                        "charName": batch.char_name,
                        "chatName": batch.chat_name,
                        "userPreview": batch.user_preview,
                        "beforeCount": batch.before_count,
                        "afterCount": batch.after_count,
                        "injectedCount": batch.injected_blocks.len(),
                        "totalInjectedChars": batch.total_injected_chars,
                        "strippedCount": batch.stripped_count,
                        "totalRemovedChars": batch.total_removed_chars,
                        "injectedBlocks": batch.injected_blocks,
                        "fetchCount": batch.fetch_count,
                        "llmCount": batch.llm_count,
                        "stepLogs": batch.step_logs,
                        "error": batch.error,
                    }));
                    if rec.history.len() > 12 {
                        let start = rec.history.len() - 12;
                        rec.history.drain(..start);
                    }
                }
                st.ledger_dirty = true;
                recorded_any = true;
            }
        }
        if recorded_any {
            self.schedule_ledger_save();
        }
        msgs
    }

    pub async fn run_body_intercepters(&self, body_obj: Value, body_type: &str) -> Value {
        let targets = self.collect_vms_with_hook(|m| m.has_body_intercepter).await;
        if targets.is_empty() {
            return body_obj;
        }
        let total = targets.len();
        let (eff_run_id, turn_ci, turn_chi, chat_uuid, char_name, chat_name, turn_chat_obj) = {
            let reg = self.registry.read().await;
            (
                if reg.turn_cache.active {
                    reg.turn_cache.turn_run_id
                } else {
                    0
                },
                if reg.turn_cache.active {
                    reg.turn_cache.char_index
                } else {
                    reg.last_active_location.0
                },
                if reg.turn_cache.active {
                    reg.turn_cache.chat_index
                } else {
                    reg.last_active_location.1
                },
                reg.turn_cache
                    .chat_obj
                    .as_ref()
                    .and_then(|c| c.get("id"))
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
                reg.turn_cache
                    .char_obj
                    .as_ref()
                    .and_then(|c| c.get("name"))
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
                reg.turn_cache
                    .chat_obj
                    .as_ref()
                    .and_then(|c| c.get("name"))
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
                reg.turn_cache.chat_obj.clone(),
            )
        };

        let mut current = body_obj;
        for (idx, (p_name, disp_name, vm)) in targets.into_iter().enumerate() {
            let before_body_msgs =
                msg_values_from_simple(&extract_messages_from_request_body(&current, body_type));
            let started_at = now_ms();
            let (step_val, fetch_count, llm_count, step_logs) = self
                .run_hook_step_with_activity(
                    "bodyIntercepter",
                    idx + 1,
                    total,
                    &p_name,
                    &disp_name,
                    "요청 바디 인터셉트 중",
                    || async {
                        match vm
                            .call_js(
                                "runBodyIntercepter",
                                json!({ "body": current, "type": body_type }),
                                HOOK_TIMEOUT_MS,
                            )
                            .await
                        {
                            Ok(v) => json!({ "ok": true, "value": v }),
                            Err(e) => json!({ "ok": false, "error": e }),
                        }
                    },
                )
                .await;

            let mut step_err = String::new();
            if step_val.get("ok").and_then(Value::as_bool) == Some(true) {
                if let Some(next_b) = step_val.get("value").filter(|v| v.is_object()) {
                    current = next_b.clone();
                }
            } else {
                step_err = step_val
                    .get("error")
                    .and_then(Value::as_str)
                    .unwrap_or("bodyIntercepter failed")
                    .to_string();
                tracing::warn!(plugin = %p_name, error = %step_err, "bodyIntercepter error");
            }

            let after_body_msgs =
                msg_values_from_simple(&extract_messages_from_request_body(&current, body_type));
            let diff = diff_plugin_prompt_injection(&before_body_msgs, &after_body_msgs);
            let now = now_ms();
            let duration_ms = now.saturating_sub(started_at);

            if let Ok(mut st) = self.storage.lock() {
                let mut need_push_id = None;
                let has_activity = diff.changed
                    || !step_err.is_empty()
                    || fetch_count > 0
                    || llm_count > 0
                    || !step_logs.is_empty();
                let mut merged_into_prev = false;

                if has_activity {
                    if let Some(rec) = st.runtime_ledger.get_mut(&p_name) {
                        if let Some(prev) = rec.history.last_mut().and_then(Value::as_object_mut) {
                            let same_turn = eff_run_id > 0
                                && prev.get("turnRunId").and_then(Value::as_u64)
                                    == Some(eff_run_id)
                                && prev.get("chatUuid").and_then(Value::as_str).unwrap_or("")
                                    == chat_uuid;
                            if same_turn {
                                merged_into_prev = true;
                                prev.insert("at".into(), json!(now));
                                let prev_dur =
                                    prev.get("durationMs").and_then(Value::as_u64).unwrap_or(0);
                                prev.insert("durationMs".into(), json!(prev_dur + duration_ms));
                                if prev.get("kind").and_then(Value::as_str) == Some("beforeRequest")
                                {
                                    prev.insert(
                                        "kind".into(),
                                        Value::String("beforeRequest+bodyIntercepter".to_string()),
                                    );
                                }
                                let mut blks = prev
                                    .get("injectedBlocks")
                                    .and_then(Value::as_array)
                                    .cloned()
                                    .unwrap_or_default();
                                for b in &diff.injected_blocks {
                                    if blks.len() >= 32 {
                                        break;
                                    }
                                    if let Ok(bv) = serde_json::to_value(b) {
                                        blks.push(bv);
                                    }
                                }
                                let inj_chars: usize = blks
                                    .iter()
                                    .map(|b| {
                                        b.get("addedChars").and_then(Value::as_u64).unwrap_or(0)
                                            as usize
                                    })
                                    .sum();
                                prev.insert("injectedCount".into(), json!(blks.len()));
                                prev.insert("totalInjectedChars".into(), json!(inj_chars));
                                prev.insert("injectedBlocks".into(), Value::Array(blks));
                                let prev_str =
                                    prev.get("strippedCount")
                                        .and_then(Value::as_u64)
                                        .unwrap_or(0) as usize;
                                prev.insert(
                                    "strippedCount".into(),
                                    json!(prev_str + diff.stripped_count),
                                );
                                let prev_rem =
                                    prev.get("totalRemovedChars")
                                        .and_then(Value::as_u64)
                                        .unwrap_or(0) as usize;
                                prev.insert(
                                    "totalRemovedChars".into(),
                                    json!(prev_rem + diff.total_removed_chars),
                                );
                                let prev_fc =
                                    prev.get("fetchCount").and_then(Value::as_u64).unwrap_or(0)
                                        as usize;
                                prev.insert("fetchCount".into(), json!(prev_fc + fetch_count));
                                let prev_lc =
                                    prev.get("llmCount").and_then(Value::as_u64).unwrap_or(0)
                                        as usize;
                                prev.insert("llmCount".into(), json!(prev_lc + llm_count));
                                if !step_err.is_empty() {
                                    let pe =
                                        prev.get("error").and_then(Value::as_str).unwrap_or("");
                                    let next_e = if pe.is_empty() {
                                        step_err.clone()
                                    } else {
                                        format!("{pe}; {step_err}")
                                    };
                                    prev.insert("error".into(), Value::String(next_e));
                                }
                            }
                        }
                    }
                    if !merged_into_prev {
                        st.runtime_recall_seq += 1;
                        need_push_id = Some(st.runtime_recall_seq);
                    }
                }

                let rec = st.ensure_ledger_mut(&p_name);
                rec.body_intercepter_runs += 1;
                rec.last_body_intercepter_at = now;
                if let Some(id) = need_push_id {
                    rec.history.push(json!({
                        "id": id,
                        "at": now,
                        "durationMs": duration_ms,
                        "kind": "bodyIntercepter",
                        "mode": body_type,
                        "turnRunId": eff_run_id,
                        "charIndex": turn_ci,
                        "chatIndex": turn_chi,
                        "chatUuid": chat_uuid,
                        "charName": char_name,
                        "chatName": chat_name,
                        "userPreview": resolve_last_user_preview(&before_body_msgs, turn_chat_obj.as_ref()),
                        "beforeCount": diff.before_count,
                        "afterCount": diff.after_count,
                        "injectedCount": diff.injected_count,
                        "totalInjectedChars": diff.total_injected_chars,
                        "strippedCount": diff.stripped_count,
                        "totalRemovedChars": diff.total_removed_chars,
                        "injectedBlocks": diff.injected_blocks,
                        "fetchCount": fetch_count,
                        "llmCount": llm_count,
                        "stepLogs": step_logs,
                        "error": step_err,
                    }));
                    if rec.history.len() > 12 {
                        let start = rec.history.len() - 12;
                        rec.history.drain(..start);
                    }
                }
                st.ledger_dirty = true;
            }
            self.schedule_ledger_save();
        }
        current
    }

    pub async fn run_after_request(&self, text: &str, mode: &str) -> String {
        let ar_targets = self
            .collect_vms_with_hook(|m| m.hooks.replacers.iter().any(|r| r == "afterRequest"))
            .await;
        let eo_targets = self
            .collect_vms_with_hook(|m| m.hooks.script_handlers.iter().any(|h| h == "output"))
            .await;
        let total = ar_targets.len() + eo_targets.len();
        if total == 0 {
            return text.to_string();
        }

        let steps: Vec<(&str, String, String, Arc<PluginVmHandle>)> = ar_targets
            .into_iter()
            .map(|(n, d, v)| ("afterRequest", n, d, v))
            .chain(
                eo_targets
                    .into_iter()
                    .map(|(n, d, v)| ("editoutput", n, d, v)),
            )
            .collect();

        let mut out = text.to_string();
        for (idx, (kind, p_name, disp_name, vm)) in steps.into_iter().enumerate() {
            let initial_task = if kind == "editoutput" {
                "응답 출력 정규화 중"
            } else {
                "응답 후처리·기억/상태 갱신 중"
            };
            let before_out = out.clone();
            let started_at = now_ms();
            let (step_val, fetch_count, llm_count, step_logs) = self
                .run_hook_step_with_activity(
                    "afterRequest",
                    idx + 1,
                    total,
                    &p_name,
                    &disp_name,
                    initial_task,
                    || async {
                        let res = if kind == "afterRequest" {
                            vm.call_js(
                                "runAfterRequest",
                                json!({ "text": out, "mode": mode }),
                                HOOK_TIMEOUT_MS,
                            )
                            .await
                        } else {
                            vm.call_js("runEditOutput", json!({ "text": out }), HOOK_TIMEOUT_MS)
                                .await
                        };
                        match res {
                            Ok(v) => json!({ "ok": true, "value": v }),
                            Err(e) => json!({ "ok": false, "error": e }),
                        }
                    },
                )
                .await;

            let mut step_err = String::new();
            if step_val.get("ok").and_then(Value::as_bool) == Some(true) {
                if let Some(s) = step_val.get("value").and_then(Value::as_str) {
                    out = s.to_string();
                }
            } else {
                step_err = step_val
                    .get("error")
                    .and_then(Value::as_str)
                    .unwrap_or("Hook failed")
                    .to_string();
                tracing::warn!(plugin = %p_name, kind = %kind, error = %step_err, "afterRequest step error");
            }

            if kind == "afterRequest" || out != before_out || !step_err.is_empty() {
                if let Ok(mut st) = self.storage.lock() {
                    let now = now_ms();
                    let delta = out.chars().count() as isize - before_out.chars().count() as isize;
                    let rec = st.ensure_ledger_mut(&p_name);
                    rec.after_request_runs += 1;
                    rec.last_after_request_at = now;
                    rec.last_after_request = Some(json!({
                        "at": now,
                        "durationMs": now.saturating_sub(started_at),
                        "kind": kind,
                        "mode": mode,
                        "outputChanged": out != before_out,
                        "deltaChars": delta,
                        "fetchCount": fetch_count,
                        "llmCount": llm_count,
                        "stepLogs": step_logs,
                        "error": step_err,
                    }));
                    st.ledger_dirty = true;
                }
                self.schedule_ledger_save();
            }
        }
        out
    }

    pub async fn run_edit_display(&self, text: &str) -> String {
        let targets = self
            .collect_vms_with_hook(|m| m.hooks.script_handlers.iter().any(|h| h == "display"))
            .await;
        let mut out = text.to_string();
        for (name, _disp, vm) in targets {
            match vm
                .call_js("runEditDisplay", json!({ "text": out }), 10_000)
                .await
            {
                Ok(v) => {
                    if let Some(s) = v.as_str() {
                        out = s.to_string();
                    }
                }
                Err(e) => {
                    tracing::warn!(plugin = %name, error = %e, "editdisplay error");
                }
            }
        }
        out
    }

    /// Notifies chat-output listeners of a new reply. The turn waits for them at most 5s; slower
    /// ones (memory extraction, summaries) finish in the background with the turn's cached
    /// character and chat still in place.
    pub async fn dispatch_chat_output(
        &self,
        char_index: isize,
        chat_index: isize,
        message_index: isize,
    ) {
        let targets = self
            .collect_vms_with_hook(|m| m.hooks.chat_listeners.iter().any(|l| l == "output"))
            .await;
        let Some(this) = self.self_weak.read().ok().and_then(|w| w.upgrade()) else {
            return;
        };
        if targets.is_empty() {
            return;
        }
        let captured_run_id = {
            let mut reg = self.registry.write().await;
            reg.pending_chat_outputs += 1;
            if reg.turn_cache.active {
                reg.turn_cache.turn_run_id
            } else {
                0
            }
        };
        let work = self.tokio_handle.spawn(async move {
            this.run_chat_output_listeners(targets, char_index, chat_index, message_index)
                .await;
            let should_end_turn = {
                let mut reg = this.registry.write().await;
                reg.pending_chat_outputs = reg.pending_chat_outputs.saturating_sub(1);
                reg.pending_chat_outputs == 0
                    && reg.turn_cache.active
                    && reg.turn_cache.deferred_end
                    && reg.turn_cache.turn_run_id == captured_run_id
            };
            if should_end_turn {
                this.end_turn(true).await;
                this.invalidate_read_cache().await;
            }
        });
        let _ = tokio::time::timeout(Duration::from_millis(5000), work).await;
    }

    async fn run_chat_output_listeners(
        &self,
        targets: Vec<(String, String, Arc<PluginVmHandle>)>,
        char_index: isize,
        chat_index: isize,
        message_index: isize,
    ) {
        let char_snap = self
            .db_get_character_from_index(char_index)
            .await
            .unwrap_or(Value::Null);
        let chat_snap = self
            .db_get_chat_from_index(char_index, chat_index)
            .await
            .unwrap_or(Value::Null);
        let args = json!({
            "char": char_snap,
            "chat": chat_snap,
            "characterIndex": char_index,
            "chatIndex": chat_index,
            "messageIndex": message_index,
        });
        futures_util::future::join_all(targets.into_iter().map(|(p_name, _disp, vm)| {
            let args = args.clone();
            async move {
                let started_at = now_ms();
                let err_msg = vm
                    .call_js("runChatOutput", args, HOOK_TIMEOUT_MS)
                    .await
                    .err()
                    .unwrap_or_default();
                if !err_msg.is_empty() {
                    tracing::warn!(plugin = %p_name, error = %err_msg, "chatOutput listener error");
                }
                if let Ok(mut st) = self.storage.lock() {
                    let now = now_ms();
                    let rec = st.ensure_ledger_mut(&p_name);
                    rec.output_runs += 1;
                    rec.last_output_at = now;
                    rec.last_output = Some(json!({
                        "at": now,
                        "durationMs": now.saturating_sub(started_at),
                        "charIndex": char_index,
                        "chatIndex": chat_index,
                        "messageIndex": message_index,
                        "error": err_msg,
                    }));
                    st.ledger_dirty = true;
                }
                self.schedule_ledger_save();
            }
        }))
        .await;
    }

    // ---- Surface, Floating Widgets & Overlays ----
    fn resolve_surface_asset_placeholders(
        m: Value,
        asset_map: Option<&Map<String, Value>>,
    ) -> Value {
        let Some(amap) = asset_map else {
            return m;
        };
        let Some(mut obj) = m.as_object().cloned() else {
            return m;
        };
        let resolve_str = |src: &str| -> String {
            if !src.contains("[[RSASSET:") {
                return src.to_string();
            }
            let mut out = src.to_string();
            for (k, v) in amap {
                if let Some(url) = v.as_str() {
                    let low = url.to_ascii_lowercase();
                    if low.starts_with("/api/asset/")
                        || low.starts_with("http://")
                        || low.starts_with("https://")
                    {
                        out = out.replace(&format!("[[RSASSET:{k}]]"), url);
                    }
                }
            }
            out
        };
        if let Some(h) = obj.get("html").and_then(Value::as_str).map(str::to_string) {
            if h.contains("[[RSASSET:") {
                obj.insert("html".into(), Value::String(resolve_str(&h)));
            }
        } else if let Some(r) = obj.get("raw").and_then(Value::as_str).map(str::to_string) {
            if r.contains("[[RSASSET:") {
                obj.insert("raw".into(), Value::String(resolve_str(&r)));
            }
        }
        Value::Object(obj)
    }

    pub async fn sync_and_project_chat_surface(&self, base_snap: &Value) -> Value {
        let active_vms = self.collect_vms_with_hook(|_| true).await;
        let messages = base_snap.get("messages").and_then(Value::as_array);
        if active_vms.is_empty() || messages.is_none() {
            return json!({
                "footersByChatId": {},
                "footersByIndex": {},
                "bodyHtmlByChatId": {},
                "assetPathsByName": {},
                "styles": [],
            });
        }
        let messages = messages.unwrap();
        let c_idx = base_snap
            .get("charIndex")
            .and_then(Value::as_i64)
            .unwrap_or(0) as isize;
        let ch_idx = base_snap
            .get("chatIndex")
            .and_then(Value::as_i64)
            .unwrap_or(0) as isize;
        let char_id_raw = base_snap
            .get("charContext")
            .and_then(|c| c.get("charId"))
            .and_then(Value::as_str)
            .or_else(|| base_snap.get("charName").and_then(Value::as_str))
            .map(str::to_string)
            .unwrap_or_else(|| c_idx.to_string());
        let char_id_part: String = char_id_raw
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                    c
                } else {
                    '_'
                }
            })
            .collect();
        let base_chat_uuid = base_snap
            .get("chatUuid")
            .and_then(Value::as_str)
            .or_else(|| base_snap.get("chatId").and_then(Value::as_str))
            .map(str::to_string)
            .unwrap_or_else(|| format!("rs-chat-{char_id_part}-{}", ch_idx.max(0)));
        let asset_map = base_snap.get("assetMap").and_then(Value::as_object);

        let msgs_with_ids: Vec<Value> = messages
            .iter()
            .map(|m| {
                let is_fm = m.get("isFirstMessage").and_then(Value::as_bool) == Some(true);
                let m_idx = m.get("index").and_then(Value::as_i64).unwrap_or(-1);
                if is_fm || m_idx < 0 {
                    return m.clone();
                }
                let mut m_val = m.clone();
                if m_val
                    .get("chatId")
                    .and_then(Value::as_str)
                    .is_none_or(|s| s.is_empty())
                {
                    if let Some(mo) = m_val.as_object_mut() {
                        mo.insert(
                            "chatId".into(),
                            Value::String(format!("rs-msg-{base_chat_uuid}-{m_idx}")),
                        );
                    }
                }
                Self::resolve_surface_asset_placeholders(m_val, asset_map)
            })
            .collect();

        {
            let mut reg = self.registry.write().await;
            if c_idx >= 0 && ch_idx >= 0 {
                reg.last_active_location = (c_idx, ch_idx);
            }
            reg.last_surface_sync = Some(SurfaceSyncCache {
                char_index: c_idx,
                chat_index: ch_idx,
                messages: msgs_with_ids.clone(),
            });
        }

        let expected_char_ids: Vec<String> = msgs_with_ids
            .iter()
            .filter_map(|m| {
                let is_fm = m.get("isFirstMessage").and_then(Value::as_bool) == Some(true);
                let idx = m.get("index").and_then(Value::as_i64).unwrap_or(-1);
                let role = m.get("role").and_then(Value::as_str).unwrap_or("");
                let cid = m.get("chatId").and_then(Value::as_str).unwrap_or("");
                let txt = m
                    .get("raw")
                    .and_then(Value::as_str)
                    .or_else(|| m.get("text").and_then(Value::as_str))
                    .or_else(|| m.get("html").and_then(Value::as_str))
                    .unwrap_or("");
                if !is_fm && idx >= 0 && role != "user" && !cid.is_empty() && !txt.trim().is_empty()
                {
                    Some(cid.to_string())
                } else {
                    None
                }
            })
            .collect();

        let mut footers_by_chat_id = Map::new();
        let mut footers_by_index = Map::new();
        let mut body_html_by_chat_id = Map::new();
        let mut styles: Vec<String> = Vec::new();
        let mut seen_styles = HashSet::new();
        let mut has_observers = false;

        for (_name, _disp, vm) in &active_vms {
            if let Ok(res) = vm
                .call_js(
                    "syncChatAndExtractSurface",
                    json!({ "messages": msgs_with_ids }),
                    5000,
                )
                .await
            {
                if res.get("obsCount").and_then(Value::as_u64).unwrap_or(0) > 0 {
                    has_observers = true;
                }
                if let Some(m) = res.get("footersByChatId").and_then(Value::as_object) {
                    for (k, v) in m {
                        footers_by_chat_id.insert(k.clone(), v.clone());
                    }
                }
                if let Some(m) = res.get("footersByIndex").and_then(Value::as_object) {
                    for (k, v) in m {
                        footers_by_index.insert(k.clone(), v.clone());
                    }
                }
                if let Some(m) = res.get("bodyHtmlByChatId").and_then(Value::as_object) {
                    for (k, v) in m {
                        body_html_by_chat_id.insert(k.clone(), v.clone());
                    }
                }
                if let Some(arr) = res.get("styles").and_then(Value::as_array) {
                    for st_val in arr {
                        if let Some(s) = st_val.as_str() {
                            if !s.is_empty() && seen_styles.insert(s.to_string()) {
                                styles.push(s.to_string());
                            }
                        }
                    }
                }
            }
        }

        if has_observers && !expected_char_ids.is_empty() {
            for _ in 0..6 {
                if expected_char_ids
                    .iter()
                    .all(|cid| footers_by_chat_id.contains_key(cid))
                {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(25)).await;
                footers_by_chat_id.clear();
                footers_by_index.clear();
                body_html_by_chat_id.clear();
                styles.clear();
                seen_styles.clear();
                for (_name, _disp, vm) in &active_vms {
                    if let Ok(res) = vm.call_js("extractChatSurface", json!({}), 5000).await {
                        if let Some(m) = res.get("footersByChatId").and_then(Value::as_object) {
                            for (k, v) in m {
                                footers_by_chat_id.insert(k.clone(), v.clone());
                            }
                        }
                        if let Some(m) = res.get("footersByIndex").and_then(Value::as_object) {
                            for (k, v) in m {
                                footers_by_index.insert(k.clone(), v.clone());
                            }
                        }
                        if let Some(m) = res.get("bodyHtmlByChatId").and_then(Value::as_object) {
                            for (k, v) in m {
                                body_html_by_chat_id.insert(k.clone(), v.clone());
                            }
                        }
                        if let Some(arr) = res.get("styles").and_then(Value::as_array) {
                            for st_val in arr {
                                if let Some(s) = st_val.as_str() {
                                    if !s.is_empty() && seen_styles.insert(s.to_string()) {
                                        styles.push(s.to_string());
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }

        let mut asset_paths_by_name = Map::new();
        let cached_char = {
            let st_char = self
                .storage
                .lock()
                .ok()
                .and_then(|st| st.fallback_char_cache.get(&c_idx).cloned());
            let reg = self.registry.read().await;
            st_char.or_else(|| {
                if reg.turn_cache.active && reg.turn_cache.char_index == c_idx {
                    reg.turn_cache.char_obj.clone()
                } else {
                    None
                }
            })
        };
        if let Some(assets) = cached_char
            .as_ref()
            .and_then(|c| c.get("additionalAssets"))
            .and_then(Value::as_array)
        {
            for entry in assets {
                if let Some(arr) = entry.as_array() {
                    if let (Some(k), Some(v)) = (
                        arr.first().and_then(Value::as_str),
                        arr.get(1).and_then(Value::as_str),
                    ) {
                        asset_paths_by_name.insert(k.to_string(), Value::String(v.to_string()));
                    }
                } else if let Some(obj) = entry.as_object() {
                    if let (Some(k), Some(v)) = (
                        obj.get("name").and_then(Value::as_str),
                        obj.get("key")
                            .or_else(|| obj.get("path"))
                            .and_then(Value::as_str),
                    ) {
                        asset_paths_by_name.insert(k.to_string(), Value::String(v.to_string()));
                    }
                }
            }
        }

        let st = self.storage.lock().unwrap();
        let ext_footers_cid = st.externalize_vm_text_map(&Value::Object(footers_by_chat_id));
        let ext_footers_idx = st.externalize_vm_text_map(&Value::Object(footers_by_index));
        let ext_bodies = st.externalize_vm_text_map(&Value::Object(body_html_by_chat_id));
        let ext_styles: Vec<Value> = styles
            .into_iter()
            .map(|s| Value::String(st.externalize_vm_text(&s)))
            .collect();

        json!({
            "footersByChatId": ext_footers_cid,
            "footersByIndex": ext_footers_idx,
            "bodyHtmlByChatId": ext_bodies,
            "assetPathsByName": asset_paths_by_name,
            "styles": ext_styles,
        })
    }

    async fn until_container_opened<F>(&self, action: &ActionScope, fut: F)
    where
        F: std::future::Future<Output = ()> + Send + 'static,
    {
        let mut task = self.tokio_handle.spawn(fut);
        let mut tick = tokio::time::interval(Duration::from_millis(20));
        loop {
            tokio::select! {
                _ = &mut task => break,
                _ = tick.tick() => {
                    if !action.snapshot().opened_container_plugin.is_empty() {
                        break;
                    }
                }
            }
        }
    }

    pub async fn dispatch_surface_action(
        &self,
        opts: SurfaceActionOptions,
    ) -> Result<Value, String> {
        let c_idx = opts.char_index;
        let ch_idx = opts.chat_index;
        let synced_msgs = {
            let mut reg = self.registry.write().await;
            if c_idx >= 0 && ch_idx >= 0 {
                reg.last_active_location = (c_idx, ch_idx);
            }
            if let Some(ref cache) = reg.last_surface_sync {
                if cache.char_index == c_idx && cache.chat_index == ch_idx {
                    cache.messages.clone()
                } else {
                    Vec::new()
                }
            } else {
                Vec::new()
            }
        };
        let synced_msgs = if !synced_msgs.is_empty() {
            synced_msgs
        } else if let Some(snap) = self.host.get_fallback_snapshot().await {
            let base_uuid = snap
                .get("chatUuid")
                .and_then(Value::as_str)
                .or_else(|| snap.get("chatId").and_then(Value::as_str))
                .map(str::to_string)
                .unwrap_or_else(|| format!("rs-chat-{}-{}", c_idx.max(0), ch_idx.max(0)));
            let amap = snap.get("assetMap").and_then(Value::as_object);
            snap.get("messages")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .map(|m| {
                            let mut mv = m.clone();
                            let is_fm =
                                mv.get("isFirstMessage").and_then(Value::as_bool) == Some(true);
                            let idx = mv.get("index").and_then(Value::as_i64).unwrap_or(-1);
                            if !is_fm
                                && idx >= 0
                                && mv
                                    .get("chatId")
                                    .and_then(Value::as_str)
                                    .is_none_or(|s| s.is_empty())
                            {
                                if let Some(mo) = mv.as_object_mut() {
                                    mo.insert(
                                        "chatId".into(),
                                        Value::String(format!("rs-msg-{base_uuid}-{idx}")),
                                    );
                                }
                            }
                            Self::resolve_surface_asset_placeholders(mv, amap)
                        })
                        .collect()
                })
                .unwrap_or_default()
        } else {
            Vec::new()
        };

        let resolved_cid = if !opts.chat_id.trim().is_empty() {
            opts.chat_id.trim().to_string()
        } else {
            synced_msgs
                .iter()
                .find(|m| m.get("index").and_then(Value::as_i64) == Some(opts.msg_index as i64))
                .and_then(|m| m.get("chatId"))
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string()
        };

        let vms = self.collect_vms_with_hook(|_| true).await;
        let mut before_overlay_by_plugin = HashMap::new();
        for (p_name, _disp, vm) in &vms {
            if let Ok(blks) = vm.call_js("extractOverlayBlocks", json!({}), 5000).await {
                let joined = blks
                    .as_array()
                    .map(|a| {
                        a.iter()
                            .filter_map(Value::as_str)
                            .collect::<Vec<_>>()
                            .join("\n")
                    })
                    .unwrap_or_default();
                before_overlay_by_plugin.insert(p_name.clone(), joined);
            }
        }

        let action = ActionScope::begin(&self.tracker);

        let match_opts = json!({
            "msgIndex": opts.msg_index,
            "chatId": resolved_cid,
            "selector": opts.selector,
            "actionHtml": opts.action_html,
            "dataset": opts.dataset,
            "textContent": opts.text_content,
            "ariaLabel": opts.aria_label,
            "title": opts.title,
            "className": opts.class_name,
            "siblingIndex": opts.sibling_index,
        });

        let mut dispatched_count = 0usize;
        let mut matched_live = false;
        let mut plugin_errors = Vec::new();

        for (p_name, _disp, vm) in &vms {
            let vm_c = vm.clone();
            let args = json!({
                "syncedMsgs": synced_msgs,
                "matchOpts": match_opts,
                "actionHtml": opts.action_html,
                "dataset": opts.dataset,
                "msgIndex": opts.msg_index,
                "chatId": resolved_cid,
            });
            let res_holder = Arc::new(StdMutex::new(None));
            let rh = res_holder.clone();
            self.until_container_opened(&action, async move {
                let r = vm_c.call_js("dispatchSurfaceAction", args, 15_000).await;
                if let Ok(mut g) = rh.lock() {
                    *g = Some(r);
                }
            })
            .await;

            let outcome = res_holder.lock().ok().and_then(|mut g| g.take());
            match outcome {
                Some(Ok(val)) => {
                    dispatched_count += 1;
                    if val.get("matchedLive").and_then(Value::as_bool) == Some(true) {
                        matched_live = true;
                    }
                }
                Some(Err(err)) => {
                    self.registry
                        .write()
                        .await
                        .last_errors
                        .insert(p_name.clone(), err.clone());
                    plugin_errors.push(format!("{p_name}: {err}"));
                }
                None => {
                    // Container opened early while dispatch finishes asynchronously
                    dispatched_count += 1;
                }
            }
        }

        if dispatched_count == 0 && !plugin_errors.is_empty() {
            return Err(plugin_errors[0].clone());
        }

        let check_overlays = || async {
            for (p_name, disp_name, vm) in &vms {
                if let Ok(snap) = vm.call_js("getOverlaySnapshot", json!({}), 5000).await {
                    if let Some(html) = snap.get("html").and_then(Value::as_str) {
                        let prev_h = before_overlay_by_plugin
                            .get(p_name)
                            .map(String::as_str)
                            .unwrap_or("");
                        if !html.is_empty() && html != prev_h {
                            let st = self.storage.lock().unwrap();
                            let styles: Vec<Value> = snap
                                .get("styles")
                                .and_then(Value::as_array)
                                .map(|a| {
                                    a.iter()
                                        .filter_map(Value::as_str)
                                        .map(|s| Value::String(st.externalize_vm_text(s)))
                                        .collect()
                                })
                                .unwrap_or_default();
                            return Some(json!({
                                "pluginName": p_name,
                                "displayName": disp_name,
                                "styles": styles,
                                "html": st.externalize_vm_text(html),
                            }));
                        }
                    }
                }
            }
            None
        };

        let mut opened_overlay: Option<Value> = None;
        if dispatched_count > 0 {
            tokio::time::sleep(Duration::from_millis(40)).await;
            opened_overlay = check_overlays().await;
            for _ in 0..10 {
                let t = action.snapshot();
                if opened_overlay.is_some()
                    || !t.opened_container_plugin.is_empty()
                    || t.db_mutated
                    || t.surface_mutated
                {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(35)).await;
                opened_overlay = check_overlays().await;
            }
            let t = action.snapshot();
            if t.db_mutated || t.surface_mutated || opened_overlay.is_some() {
                tokio::time::sleep(Duration::from_millis(25)).await;
                if let Some(settled) = check_overlays().await {
                    opened_overlay = Some(settled);
                }
            }
        }

        let tracker = action.snapshot();

        let open_plugin_gui = if !tracker.opened_container_plugin.is_empty() {
            let disp = self
                .get_plugin_display_name(&tracker.opened_container_plugin)
                .await;
            Some(json!({
                "pluginName": tracker.opened_container_plugin,
                "displayName": disp,
            }))
        } else {
            None
        };

        let floating_ui = self.get_floating_ui_state(false).await;
        Ok(json!({
            "ok": true,
            "dispatchedCount": dispatched_count,
            "matchedLive": matched_live,
            "dbMutated": tracker.db_mutated,
            "surfaceMutated": tracker.surface_mutated,
            "openedOverlay": opened_overlay,
            "openPluginGui": open_plugin_gui,
            "pluginFloatingUi": floating_ui,
        }))
    }

    pub async fn dispatch_root_widget_click(
        &self,
        opts: RootWidgetClickOptions,
    ) -> Result<Value, String> {
        let p_name = opts.plugin_name.trim().to_string();
        let vm_opt: Option<Arc<PluginVmHandle>> = {
            let mut reg = self.registry.write().await;
            if opts.char_index >= 0 && opts.chat_index >= 0 {
                reg.last_active_location = (opts.char_index, opts.chat_index);
            }
            reg.active_hosts.get(&p_name).map(|i| i.vm.clone())
        };
        let Some(vm) = vm_opt else {
            return Ok(json!({
                "ok": false,
                "dispatchedCount": 0,
                "activeOverlay": Value::Null,
            }));
        };

        let action = ActionScope::begin(&self.tracker);

        let match_opts = json!({
            "selector": opts.selector,
            "countNode": opts.count_node,
            "actionHtml": opts.action_html,
            "dataset": opts.dataset,
            "textContent": opts.text_content,
            "ariaLabel": opts.aria_label,
            "title": opts.title,
            "className": opts.class_name,
            "siblingIndex": opts.sibling_index,
        });
        let args = json!({
            "matchOpts": match_opts,
            "actionHtml": opts.action_html,
            "dataset": opts.dataset,
            "eventType": opts.event_type,
            "value": opts.value,
            "checked": opts.checked,
            "x": opts.x,
            "y": opts.y,
        });

        let res_holder = Arc::new(StdMutex::new(None));
        let rh = res_holder.clone();
        let vm_c = vm.clone();
        self.until_container_opened(&action, async move {
            let r = vm_c.call_js("dispatchRootWidgetClick", args, 15_000).await;
            if let Ok(mut g) = rh.lock() {
                *g = Some(r);
            }
        })
        .await;

        let click_val = res_holder
            .lock()
            .ok()
            .and_then(|mut g| g.take())
            .and_then(Result::ok)
            .unwrap_or_else(|| json!({ "matchedLive": true, "beforeOverlayHtml": "" }));
        let matched_live = click_val
            .get("matchedLive")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let before_overlay = click_val
            .get("beforeOverlayHtml")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();

        tokio::time::sleep(Duration::from_millis(if matched_live { 35 } else { 25 })).await;

        let active_overlay = self.get_plugin_overlay_snapshot(&p_name, &vm).await;
        let overlay_changed = active_overlay
            .as_ref()
            .and_then(|o| o.get("html"))
            .and_then(Value::as_str)
            .is_some_and(|h| h != before_overlay);

        let tracker = action.snapshot();

        let open_plugin_gui = if !tracker.opened_container_plugin.is_empty() {
            let disp = self
                .get_plugin_display_name(&tracker.opened_container_plugin)
                .await;
            Some(json!({
                "pluginName": tracker.opened_container_plugin,
                "displayName": disp,
            }))
        } else {
            None
        };

        Ok(json!({
            "ok": true,
            "dispatchedCount": 1,
            "matchedLive": matched_live,
            "dbMutated": tracker.db_mutated,
            "surfaceMutated": tracker.surface_mutated,
            "overlayChanged": overlay_changed,
            "activeOverlay": active_overlay,
            "openPluginGui": open_plugin_gui,
        }))
    }

    pub async fn dispatch_root_widget_drag(
        &self,
        opts: RootWidgetDragOptions,
    ) -> Result<Value, String> {
        let p_name = opts.plugin_name.trim().to_string();
        let vm_opt = {
            let reg = self.registry.read().await;
            reg.active_hosts.get(&p_name).map(|i| i.vm.clone())
        };
        let Some(vm) = vm_opt else {
            return Ok(json!({ "ok": false, "matchedLive": false }));
        };

        let action = ActionScope::begin(&self.tracker);
        let match_opts = json!({
            "selector": opts.selector,
            "countNode": opts.count_node,
            "actionHtml": opts.action_html,
            "dataset": opts.dataset,
            "textContent": opts.text_content,
            "ariaLabel": opts.aria_label,
            "title": opts.title,
            "className": opts.class_name,
            "siblingIndex": opts.sibling_index,
        });
        let res = vm
            .call_js(
                "dispatchRootWidgetDrag",
                json!({
                    "matchOpts": match_opts,
                    "startX": opts.start_x,
                    "startY": opts.start_y,
                    "endX": opts.end_x,
                    "endY": opts.end_y,
                    "viewportWidth": opts.viewport_width,
                    "viewportHeight": opts.viewport_height,
                }),
                10_000,
            )
            .await?;
        let matched = res
            .get("matchedLive")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        if matched {
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        let tracker = action.snapshot();
        Ok(json!({
            "ok": true,
            "matchedLive": matched,
            "dbMutated": tracker.db_mutated,
        }))
    }

    async fn get_plugin_overlay_snapshot(
        &self,
        plugin_name: &str,
        vm: &Arc<PluginVmHandle>,
    ) -> Option<Value> {
        let snap = vm
            .call_js("getOverlaySnapshot", json!({}), 5000)
            .await
            .ok()?;
        if snap.is_null() {
            return None;
        }
        let html = snap.get("html").and_then(Value::as_str)?;
        let st = self.storage.lock().unwrap();
        let styles: Vec<Value> = snap
            .get("styles")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(Value::as_str)
                    .map(|s| Value::String(st.externalize_vm_text(s)))
                    .collect()
            })
            .unwrap_or_default();
        let disp = snap
            .get("displayName")
            .and_then(Value::as_str)
            .unwrap_or(plugin_name);
        Some(json!({
            "pluginName": plugin_name,
            "displayName": disp,
            "styles": styles,
            "html": st.externalize_vm_text(html),
            "modalKey": snap.get("modalKey").and_then(Value::as_str).unwrap_or(""),
            "modalLabel": snap.get("modalLabel").and_then(Value::as_str).unwrap_or(""),
            "autoPopup": snap.get("autoPopup").and_then(Value::as_bool).unwrap_or(true),
        }))
    }

    pub async fn prepare_floating_popup_widgets(
        &self,
        char_index: isize,
        chat_index: isize,
        auto_expand: bool,
    ) -> Value {
        if char_index >= 0 && chat_index >= 0 {
            let mut reg = self.registry.write().await;
            reg.last_active_location = (char_index, chat_index);
        }
        if auto_expand {
            let vms = self.collect_vms_with_hook(|_| true).await;
            for (_name, _disp, vm) in vms {
                let _ = vm
                    .call_js(
                        "prepareFloatingPopupWidgets",
                        json!({ "autoExpand": true }),
                        5000,
                    )
                    .await;
            }
        }
        self.get_floating_ui_state(true).await
    }

    pub async fn get_floating_ui_state(&self, include_idle_widgets: bool) -> Value {
        let entries: Vec<(ResolvedPluginEntry, ActiveHostEntry)> = {
            let reg = self.registry.read().await;
            Self::all_known_entries_from_reg(&reg)
                .into_iter()
                .filter_map(|e| reg.active_hosts.get(&e.name).map(|i| (e, i.clone())))
                .collect()
        };

        let mut buttons = Vec::new();
        let mut root_widgets = Vec::new();
        let mut modals_by_plugin = Map::new();
        let mut containers = Vec::new();

        for (entry, inst) in entries {
            let ui_items = inst
                .meta
                .read()
                .map(|m| m.ui_items.clone())
                .unwrap_or_default();
            let btn_items: Vec<&PluginUiItem> =
                ui_items.iter().filter(|u| u.kind == "button").collect();
            let pick_items: Vec<&PluginUiItem> = if !btn_items.is_empty() {
                btn_items
            } else if let Some(first) = ui_items.first() {
                vec![first]
            } else {
                Vec::new()
            };
            let multi = pick_items.len() > 1;
            let mut seen_names = HashSet::new();
            for u in pick_items {
                let icon_t = if u.icon_type.is_empty() {
                    "none"
                } else {
                    &u.icon_type
                };
                let dedup = format!("{icon_t}:{}:{}", u.name, u.icon);
                if multi && !seen_names.insert(dedup) {
                    continue;
                }
                buttons.push(json!({
                    "uid": format!("{}::{}", entry.name, u.id),
                    "pluginName": entry.name,
                    "displayName": entry.display_name,
                    "entryId": u.id,
                    "kind": if u.kind.is_empty() { "button" } else { &u.kind },
                    "location": if u.location.is_empty() { "action" } else { &u.location },
                    "label": if u.name.is_empty() { &entry.display_name } else { &u.name },
                    "icon": u.icon,
                    "iconType": icon_t,
                }));
            }

            let snap_opt: Option<FloatingWidgetCache> = match inst
                .vm
                .call_js(
                    "getRootFloatingWidgets",
                    json!({ "includeIdleWidgets": include_idle_widgets }),
                    3000,
                )
                .await
            {
                Ok(w) => {
                    let modals = w
                        .get("modals")
                        .and_then(Value::as_array)
                        .cloned()
                        .unwrap_or_default();
                    let container_visible =
                        w.get("containerVisible").and_then(Value::as_bool) == Some(true);
                    let from_idle_include = w
                        .get("fromIdleInclude")
                        .and_then(Value::as_bool)
                        .unwrap_or(false);
                    let blocks: Vec<String> = w
                        .get("blocks")
                        .and_then(Value::as_array)
                        .map(|arr| {
                            arr.iter()
                                .filter_map(Value::as_str)
                                .map(str::to_string)
                                .collect()
                        })
                        .unwrap_or_default();
                    let styles: Vec<Value> = {
                        let st = self.storage.lock().unwrap();
                        w.get("styles")
                            .and_then(Value::as_array)
                            .map(|a| {
                                a.iter()
                                    .filter_map(Value::as_str)
                                    .map(|s| Value::String(st.externalize_vm_text(s)))
                                    .collect()
                            })
                            .unwrap_or_default()
                    };
                    let snap = FloatingWidgetCache {
                        blocks,
                        styles,
                        modals,
                        from_idle_include,
                        container_visible,
                    };
                    if let Ok(mut meta) = inst.meta.write() {
                        meta.last_floating_snapshot = Some(snap.clone());
                    }
                    Some(snap)
                }
                Err(_) => inst
                    .meta
                    .read()
                    .ok()
                    .and_then(|m| m.last_floating_snapshot.clone()),
            };

            if let Some(snap) = snap_opt {
                if !snap.modals.is_empty() {
                    modals_by_plugin.insert(entry.name.clone(), Value::Array(snap.modals.clone()));
                }
                if snap.container_visible {
                    let (open_seq, attached, active_entry_id) = inst
                        .meta
                        .read()
                        .map(|m| {
                            (
                                m.live_gui.open_seq,
                                m.live_gui.attached,
                                m.live_gui.active_entry_id.clone(),
                            )
                        })
                        .unwrap_or((0, false, String::new()));
                    containers.push(json!({
                        "pluginName": entry.name,
                        "displayName": entry.display_name,
                        "openSeq": open_seq,
                        "attached": attached,
                        "entryId": active_entry_id,
                    }));
                }
                if !snap.blocks.is_empty() {
                    let st = self.storage.lock().unwrap();
                    let joined = snap.blocks.join("\n");
                    root_widgets.push(json!({
                        "pluginName": entry.name,
                        "displayName": entry.display_name,
                        "styles": snap.styles,
                        "html": st.externalize_vm_text(&joined),
                        "modals": snap.modals,
                        "fromIdleInclude": snap.from_idle_include,
                    }));
                }
            }
        }

        let sig_payload = json!({
            "buttons": buttons,
            "rootWidgets": root_widgets,
            "modalsByPlugin": modals_by_plugin,
            "containers": containers,
        });
        let sig = hex::encode(Sha1::digest(sig_payload.to_string().as_bytes()));
        let rev = &sig[..12.min(sig.len())];

        json!({
            "rev": rev,
            "buttons": buttons,
            "rootWidgets": root_widgets,
            "modalsByPlugin": modals_by_plugin,
            "containers": containers,
        })
    }

    pub async fn get_open_plugin_containers(&self) -> Vec<Value> {
        let ui = self.get_floating_ui_state(false).await;
        ui.get("containers")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
    }

    // ---- Live Backend GUI ----
    fn compute_styles_rev(styles: &[Value]) -> String {
        let joined: Vec<&str> = styles.iter().filter_map(Value::as_str).collect();
        let hex_s = hex::encode(Sha1::digest(joined.join("\n\n").as_bytes()));
        hex_s[..12.min(hex_s.len())].to_string()
    }

    fn compute_live_gui_rev(styles: &[Value], html: &str, root_attrs: &Value) -> String {
        let payload = json!({
            "styles": styles,
            "html": html,
            "rootAttrs": root_attrs,
        })
        .to_string();
        let hex_s = hex::encode(Sha1::digest(payload.as_bytes()));
        hex_s[..12.min(hex_s.len())].to_string()
    }

    fn build_live_gui_payload(
        &self,
        snap: &Value,
    ) -> (Vec<Value>, String, Value, String, String, bool) {
        let st = self.storage.lock().unwrap();
        let styles: Vec<Value> = snap
            .get("styles")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(Value::as_str)
                    .map(|s| Value::String(st.externalize_vm_text(s)))
                    .collect()
            })
            .unwrap_or_default();
        let raw_html = snap.get("html").and_then(Value::as_str).unwrap_or("");
        let html = st.externalize_vm_text(raw_html);
        let root_attrs = snap
            .get("rootAttrs")
            .map(|v| st.externalize_vm_value(v))
            .unwrap_or(Value::Null);
        let styles_rev = Self::compute_styles_rev(&styles);
        let rev = Self::compute_live_gui_rev(&styles, &html, &root_attrs);
        let has_content = !html.trim().is_empty();
        (styles, html, root_attrs, styles_rev, rev, has_content)
    }

    /// Waits until the plugin's container stopped changing and the work it started for this
    /// screen is done, then takes one snapshot. `baseline_pending` is how many host calls were
    /// already running before the interaction (background work that should not hold it up).
    async fn settle_live_gui_dom(
        &self,
        vm: &Arc<PluginVmHandle>,
        wait_for_non_empty: bool,
        max_wait_ms: u64,
        baseline_pending: u64,
        quiet_ms: u64,
    ) -> Result<Value, String> {
        let deadline = now_ms() + max_wait_ms;
        let mut last_seq = None;
        let mut last_change_at = now_ms();
        while let Ok(probe) = vm.call_js("liveProbe", json!({}), 5000).await {
            let now = now_ms();
            let seq = probe.get("seq").and_then(Value::as_u64);
            if seq != last_seq {
                last_seq = seq;
                last_change_at = now;
            }
            let pending = probe.get("pending").and_then(Value::as_u64).unwrap_or(0);
            let has_content = !wait_for_non_empty
                || probe.get("hasContent").and_then(Value::as_bool) == Some(true);
            let settled = pending <= baseline_pending
                && has_content
                && now.saturating_sub(last_change_at) >= quiet_ms;
            if settled || now >= deadline {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10.min(deadline - now))).await;
        }
        vm.call_js("liveSerialize", json!({}), 8000).await
    }

    pub async fn get_live_gui_viewer_srcdoc(
        &self,
        plugin_name: &str,
        theme: &str,
    ) -> Option<Value> {
        let reg = self.registry.read().await;
        let entry = Self::get_plugin_entry_from_reg(&reg, plugin_name)?;
        let srcdoc = build_live_gui_viewer_srcdoc(&entry.name, &entry.display_name, theme);
        Some(json!({
            "plugin": {
                "name": entry.name,
                "displayName": entry.display_name,
                "version": entry.version,
            },
            "srcdoc": srcdoc,
        }))
    }

    pub async fn get_gui_srcdoc(
        &self,
        plugin_name: &str,
        entry_id: &str,
        theme: &str,
    ) -> Option<Value> {
        let (entry, ui_items) = {
            let reg = self.registry.read().await;
            let entry = Self::get_plugin_entry_from_reg(&reg, plugin_name)?;
            let ui_items = reg
                .active_hosts
                .get(plugin_name)
                .and_then(|i| i.meta.read().ok().map(|m| m.ui_items.clone()))
                .unwrap_or_default();
            (entry, ui_items)
        };
        let (web_local, web_session) = {
            let st = self.storage.lock().unwrap();
            let wl: Map<String, Value> = st
                .web_local_store
                .iter()
                .map(|(k, v)| (k.clone(), Value::String(v.clone())))
                .collect();
            let ws: Map<String, Value> = st
                .web_session_store
                .iter()
                .map(|(k, v)| (k.clone(), Value::String(v.clone())))
                .collect();
            (wl, ws)
        };
        let srcdoc = build_plugin_gui_srcdoc(
            &entry.name,
            &entry.display_name,
            &entry.script,
            &ui_items,
            entry_id,
            theme,
            &web_local,
            &web_session,
        );
        Some(json!({
            "plugin": {
                "name": entry.name,
                "displayName": entry.display_name,
                "version": entry.version,
            },
            "srcdoc": srcdoc,
        }))
    }

    pub async fn open_live_backend_gui(
        &self,
        plugin_name: &str,
        entry_id: &str,
        attach: bool,
    ) -> Result<Value, String> {
        let p_name = plugin_name.trim().to_string();
        let inst = {
            let reg = self.registry.read().await;
            reg.active_hosts.get(&p_name).cloned()
        }
        .ok_or_else(|| {
            format!("플러그인 '{p_name}'이(가) 백엔드 어댑터에 활성화되어 있지 않습니다.")
        })?;

        let display_name = inst.entry.display_name.clone();
        let ui_items = inst
            .meta
            .read()
            .map(|m| m.ui_items.clone())
            .unwrap_or_default();

        if attach {
            if let Ok(mut meta) = inst.meta.write() {
                meta.live_gui.attached = true;
                meta.live_gui.had_content = false;
                meta.live_gui.active_entry_id.clear();
                meta.live_gui.captured_logs.clear();
                meta.live_gui.capturing_logs = true;
            }
            let _ = inst.vm.call_js("liveAttachState", json!({}), 3000).await;
            // Show whatever the plugin itself opened, as soon as it is visible. Work it still
            // has running reaches the viewer through polling.
            let snap = self
                .settle_live_gui_dom(&inst.vm, true, 1500, u64::MAX, 30)
                .await;
            return Ok(self.finish_live_gui_open(
                &inst,
                snap,
                json!({ "attached": true, "entryId": "", "entryName": "" }),
                String::new(),
            ));
        }

        self.invalidate_read_cache().await;
        let was_open = inst
            .meta
            .read()
            .map(|m| m.live_gui.open || m.live_gui.attached)
            .unwrap_or(false);
        if was_open {
            let _ = self.close_live_backend_gui(&p_name).await;
        }
        let Some(pick) = pick_preferred_plugin_gui_entry(&ui_items, entry_id).cloned() else {
            return Ok(json!({
                "ok": true,
                "pluginName": p_name,
                "displayName": display_name,
                "entryId": "",
                "entryName": "",
                "uiItems": ui_items,
                "styles": [],
                "html": "",
                "rootAttrs": Value::Null,
                "diagnostics": [],
                "rev": Self::compute_live_gui_rev(&[], "", &Value::Null),
                "stylesRev": Self::compute_styles_rev(&[]),
                "hasContent": false,
                "closed": true,
            }));
        };

        if let Ok(mut meta) = inst.meta.write() {
            meta.live_gui.open = true;
            meta.live_gui.attached = false;
            meta.live_gui.had_content = false;
            meta.live_gui.active_entry_id = pick.id.clone();
            meta.live_gui.captured_logs.clear();
            meta.live_gui.capturing_logs = true;
        }

        let run_res = inst
            .vm
            .call_js(
                "liveSnapshotPreOpenAndRunEntry",
                json!({ "entryId": pick.id }),
                12_000,
            )
            .await;
        let baseline = Self::pending_before(&run_res);
        let run_error = match run_res {
            Ok(v) => v
                .get("runError")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
            Err(e) => e,
        };
        let snap = self
            .settle_live_gui_dom(&inst.vm, true, 3500, baseline, 25)
            .await;
        Ok(self.finish_live_gui_open(
            &inst,
            snap,
            json!({ "attached": false, "entryId": pick.id, "entryName": pick.name }),
            run_error,
        ))
    }

    fn pending_before(res: &Result<Value, String>) -> u64 {
        res.as_ref()
            .ok()
            .and_then(|v| v.get("pendingBefore"))
            .and_then(Value::as_u64)
            .unwrap_or(0)
    }

    fn stop_live_gui_log_capture(inst: &ActiveHostEntry) -> Vec<String> {
        match inst.meta.write() {
            Ok(mut meta) => {
                meta.live_gui.capturing_logs = false;
                meta.live_gui.captured_logs.clone()
            }
            Err(_) => Vec::new(),
        }
    }

    fn finish_live_gui_open(
        &self,
        inst: &ActiveHostEntry,
        snap: Result<Value, String>,
        target: Value,
        run_error: String,
    ) -> Value {
        let diagnostics = Self::stop_live_gui_log_capture(inst);
        let (snap, error) = match snap {
            Ok(s) => (s, run_error),
            // The VM is busy: the viewer opens empty and catches up by polling.
            Err(e) if run_error.is_empty() => (json!({ "open": true }), e),
            Err(_) => (json!({ "open": true }), run_error),
        };
        let (styles, html, root_attrs, styles_rev, rev, has_content) =
            self.build_live_gui_payload(&snap);
        let live_open = snap.get("open").and_then(Value::as_bool).unwrap_or(true);
        let open_seq = snap.get("openSeq").and_then(Value::as_u64).unwrap_or(0);
        let ui_items = match inst.meta.write() {
            Ok(mut meta) => {
                meta.live_gui.open = live_open;
                meta.live_gui.open_seq = meta.live_gui.open_seq.max(open_seq);
                meta.live_gui.had_content = has_content;
                meta.ui_items.clone()
            }
            Err(_) => Vec::new(),
        };
        let mut out = json!({
            "ok": true,
            "pluginName": inst.entry.name,
            "displayName": inst.entry.display_name,
            "uiItems": ui_items,
            "styles": styles,
            "html": html,
            "rootAttrs": root_attrs,
            "diagnostics": diagnostics,
            "rev": rev,
            "stylesRev": styles_rev,
            "snapSeq": snap.get("snapSeq"),
            "openSeq": open_seq,
            "hasContent": has_content,
            "closed": !live_open && !has_content,
            "hiddenByPlugin": !live_open,
            "error": error,
            "hostRequests": self.drain_meta_host_requests(&inst.entry.name),
        });
        if let (Some(obj), Value::Object(target)) = (out.as_object_mut(), target) {
            obj.extend(target);
        }
        out
    }

    /// Response to an event or poll, relative to what the viewer says it is showing. Viewers
    /// that do not say get the full screen.
    fn build_live_gui_delta(
        &self,
        inst: &ActiveHostEntry,
        snap: &Value,
        view: &LiveGuiClientView,
        mut extra: Map<String, Value>,
    ) -> Value {
        let (styles, html, root_attrs, styles_rev, rev, has_content) =
            self.build_live_gui_payload(snap);
        let pending = snap.get("pending").and_then(Value::as_u64).unwrap_or(0);
        let (live_open, had_content) = match inst.meta.write() {
            Ok(mut meta) => {
                let live = &mut meta.live_gui;
                live.open = snap
                    .get("open")
                    .and_then(Value::as_bool)
                    .unwrap_or(live.open);
                live.had_content |= has_content;
                (live.open, live.had_content)
            }
            Err(_) => (true, has_content),
        };
        let closed = !live_open || (had_content && !has_content && pending == 0);
        let unchanged = view.rev == rev;
        let styles_unchanged = unchanged || view.styles_rev == styles_rev;
        extra.insert("ok".into(), json!(true));
        extra.insert("unchanged".into(), json!(unchanged));
        extra.insert("stylesUnchanged".into(), json!(styles_unchanged));
        if !styles_unchanged {
            extra.insert("styles".into(), Value::Array(styles));
        }
        if !unchanged {
            extra.insert("html".into(), Value::String(html));
            extra.insert("rootAttrs".into(), root_attrs);
        }
        extra.insert("rev".into(), Value::String(rev));
        extra.insert("stylesRev".into(), Value::String(styles_rev));
        extra.insert(
            "snapSeq".into(),
            snap.get("snapSeq").cloned().unwrap_or(Value::Null),
        );
        extra.insert("hasContent".into(), json!(has_content));
        extra.insert("closed".into(), json!(closed));
        // The plugin called hideContainer() itself, as opposed to merely being empty.
        extra.insert("hiddenByPlugin".into(), json!(!live_open));
        extra.insert(
            "hostRequests".into(),
            Value::Array(self.drain_meta_host_requests(&inst.entry.name)),
        );
        Value::Object(extra)
    }

    /// The VM did not answer in time: keep the viewer as it is and let it poll again.
    fn live_gui_busy_response(
        &self,
        inst: &ActiveHostEntry,
        view: &LiveGuiClientView,
        mut extra: Map<String, Value>,
    ) -> Value {
        let (live_open, had_content, open_seq) = inst
            .meta
            .read()
            .map(|m| (m.live_gui.open, m.live_gui.had_content, m.live_gui.open_seq))
            .unwrap_or((false, false, 0));
        extra.insert("ok".into(), json!(true));
        extra.insert("unchanged".into(), json!(true));
        extra.insert("stylesUnchanged".into(), json!(true));
        extra.insert("busy".into(), json!(true));
        extra.insert("rev".into(), json!(view.rev));
        extra.insert("stylesRev".into(), json!(view.styles_rev));
        extra.insert("hasContent".into(), json!(had_content));
        extra.insert("closed".into(), json!(!live_open));
        extra.insert("hiddenByPlugin".into(), json!(!live_open));
        extra.insert("openSeq".into(), json!(open_seq));
        extra.insert(
            "hostRequests".into(),
            Value::Array(self.drain_meta_host_requests(&inst.entry.name)),
        );
        Value::Object(extra)
    }

    async fn find_active_host(&self, plugin_name: &str) -> Result<ActiveHostEntry, String> {
        let p_name = plugin_name.trim();
        let reg = self.registry.read().await;
        reg.active_hosts.get(p_name).cloned().ok_or_else(|| {
            format!("플러그인 '{p_name}'이(가) 백엔드 어댑터에 활성화되어 있지 않습니다.")
        })
    }

    /// Shared tail of event and file dispatch: settle, snapshot, answer.
    async fn respond_after_live_gui_dispatch(
        &self,
        inst: &ActiveHostEntry,
        dispatched: Result<Value, String>,
        max_wait_ms: u64,
        view: &LiveGuiClientView,
    ) -> Value {
        let baseline = Self::pending_before(&dispatched);
        let snap = self
            .settle_live_gui_dom(&inst.vm, false, max_wait_ms, baseline, 18)
            .await;
        let mut extra = Map::new();
        let error = match &dispatched {
            Ok(v) => {
                extra.insert(
                    "matched".into(),
                    json!(v.get("matched").and_then(Value::as_bool) == Some(true)),
                );
                v.get("error").and_then(Value::as_str).unwrap_or("")
            }
            Err(e) => {
                extra.insert("matched".into(), json!(false));
                e.as_str()
            }
        };
        if !error.is_empty() {
            tracing::warn!(plugin = %inst.entry.name, %error, "live GUI event failed");
            extra.insert("error".into(), json!(error));
        }
        extra.insert(
            "diagnostics".into(),
            json!(Self::stop_live_gui_log_capture(inst)),
        );
        match snap {
            Ok(s) => self.build_live_gui_delta(inst, &s, view, extra),
            Err(_) => self.live_gui_busy_response(inst, view, extra),
        }
    }

    pub async fn dispatch_live_backend_gui_event(
        &self,
        opts: LiveGuiEventOptions,
        view: &LiveGuiClientView,
    ) -> Result<Value, String> {
        let inst = self.find_active_host(&opts.plugin_name).await?;
        if let Ok(mut meta) = inst.meta.write() {
            meta.live_gui.captured_logs.clear();
            meta.live_gui.capturing_logs = true;
        }
        let args = serde_json::to_value(&opts).map_err(|e| e.to_string())?;
        let res = inst.vm.call_js("liveDispatchEvent", args, 8000).await;
        Ok(self
            .respond_after_live_gui_dispatch(&inst, res, 900, view)
            .await)
    }

    pub async fn set_live_gui_files(
        &self,
        plugin_name: &str,
        node_id: u64,
        files: Vec<LiveGuiFileInput>,
        view: &LiveGuiClientView,
    ) -> Result<Value, String> {
        let inst = self.find_active_host(plugin_name).await?;

        let mut total_bytes = 0usize;
        for f in files.iter().take(LIVE_GUI_FILES_MAX_COUNT) {
            total_bytes += f.data_b64.len() / 4 * 3;
            if total_bytes > LIVE_GUI_FILES_MAX_BYTES {
                return Err(format!(
                    "선택한 파일이 너무 큽니다 (최대 {}MB).",
                    LIVE_GUI_FILES_MAX_BYTES / 1024 / 1024
                ));
            }
        }

        let sliced: Vec<Value> = files
            .into_iter()
            .take(LIVE_GUI_FILES_MAX_COUNT)
            .map(|f| {
                json!({
                    "name": f.name.chars().take(255).collect::<String>(),
                    "type": f.r#type.chars().take(120).collect::<String>(),
                    "lastModified": if f.last_modified > 0 { f.last_modified } else { now_ms() },
                    "dataB64": f.data_b64,
                })
            })
            .collect();

        if let Ok(mut meta) = inst.meta.write() {
            meta.live_gui.captured_logs.clear();
            meta.live_gui.capturing_logs = true;
        }
        let res = inst
            .vm
            .call_js(
                "liveDispatchFiles",
                json!({ "nodeId": node_id, "files": sliced }),
                15_000,
            )
            .await;
        Ok(self
            .respond_after_live_gui_dispatch(&inst, res, 1500, view)
            .await)
    }

    pub async fn poll_live_backend_gui(
        &self,
        plugin_name: &str,
        view: &LiveGuiClientView,
    ) -> Value {
        let Ok(inst) = self.find_active_host(plugin_name).await else {
            return json!({ "ok": false, "closed": true });
        };
        match inst.vm.call_js("liveSerialize", json!({}), 5000).await {
            Ok(snap) => {
                let mut extra = Map::new();
                extra.insert(
                    "openSeq".into(),
                    json!(snap.get("openSeq").and_then(Value::as_u64).unwrap_or(0)),
                );
                self.build_live_gui_delta(&inst, &snap, view, extra)
            }
            Err(_) => self.live_gui_busy_response(&inst, view, Map::new()),
        }
    }

    pub async fn close_live_backend_gui(&self, plugin_name: &str) -> Value {
        let p_name = plugin_name.trim().to_string();
        let inst_opt = {
            let reg = self.registry.read().await;
            reg.active_hosts.get(&p_name).cloned()
        };
        let Some(inst) = inst_opt else {
            return json!({ "ok": false });
        };
        let (attached, open) = inst
            .meta
            .read()
            .map(|m| (m.live_gui.attached, m.live_gui.open))
            .unwrap_or((false, false));

        if attached {
            if open {
                // Ask the plugin to close itself: Escape first, then its own close button.
                for (step, max_wait_ms) in [
                    ("liveCloseAttachedEscape", 300),
                    ("liveCloseAttachedClick", 400),
                ] {
                    let _ = inst.vm.call_js(step, json!({}), 3000).await;
                    let _ = self
                        .settle_live_gui_dom(&inst.vm, false, max_wait_ms, 0, 20)
                        .await;
                    if !inst.meta.read().map(|m| m.live_gui.open).unwrap_or(false) {
                        break;
                    }
                }
            }
            let _ = inst
                .vm
                .call_js("liveCloseFinish", json!({ "attached": true }), 3000)
                .await;
            if let Ok(mut meta) = inst.meta.write() {
                meta.live_gui.open = false;
                meta.live_gui.attached = false;
                meta.live_gui.had_content = false;
                meta.live_gui.active_entry_id.clear();
            }
            return json!({ "ok": true, "attached": true });
        }

        let _ = inst
            .vm
            .call_js("liveCloseFinish", json!({ "attached": false }), 3000)
            .await;
        if let Ok(mut meta) = inst.meta.write() {
            meta.live_gui.open = false;
            meta.live_gui.attached = false;
            meta.live_gui.had_content = false;
            meta.live_gui.active_entry_id.clear();
        }
        json!({ "ok": true })
    }

    pub fn read_vm_object_url(&self, id: &str) -> Option<VmBlobEntry> {
        let mut entry = self
            .storage
            .lock()
            .ok()
            .and_then(|st| st.vm_object_url_ids.get(id).cloned())?;
        let low = entry.mime.trim().to_ascii_lowercase();
        if low.is_empty() || low == "application/octet-stream" {
            entry.mime = detect_image_mime_from_buf(&entry.bytes).to_string();
        } else {
            entry.mime = low;
        }
        Some(entry)
    }

    pub fn read_vm_download(&self, id: &str) -> Option<VmDownloadEntry> {
        self.storage
            .lock()
            .ok()
            .and_then(|mut st| st.read_vm_download(id))
    }

    pub async fn drain_plugin_host_requests(&self, plugin_name: &str) -> Vec<Value> {
        self.drain_meta_host_requests(plugin_name.trim())
    }

    pub async fn drain_all_host_requests(&self) -> Vec<Value> {
        let names: Vec<String> = self.registry.read().await.active_order.clone();
        let mut out = Vec::new();
        for name in names {
            out.extend(self.drain_meta_host_requests(&name));
        }
        out
    }

    // ---- Browser GUI RPC ----
    pub async fn handle_gui_rpc(
        &self,
        plugin_name: &str,
        method: &str,
        args: Vec<Value>,
        gui_instance_id: &str,
    ) -> Result<Value, String> {
        let entry = {
            let reg = self.registry.read().await;
            Self::get_plugin_entry_from_reg(&reg, plugin_name)
        }
        .ok_or_else(|| format!("Plugin '{plugin_name}' not found"))?;

        let arg0 = args.first().map(value_to_plain_str).unwrap_or_default();

        if method == "getArgument" || method == "getArg" {
            let k = if method == "getArg" {
                arg0.split_once("::").map(|x| x.1).unwrap_or(&arg0)
            } else {
                &arg0
            };
            let cfg_map = self.host.get_backend_plugins_config().await;
            let merged = Self::merge_plugin_args(&entry, &cfg_map);
            return Ok(merged.get(k).cloned().unwrap_or(Value::Null));
        }
        if method == "setArgument" || method == "setArg" {
            let k = if method == "setArg" {
                arg0.split_once("::").map(|x| x.1).unwrap_or(&arg0)
            } else {
                &arg0
            };
            if !k.is_empty() {
                let mut m = Map::new();
                m.insert(k.to_string(), args.get(1).cloned().unwrap_or(Value::Null));
                self.update_plugin_args(plugin_name, &m).await?;
            }
            return Ok(Value::Bool(true));
        }

        if let Some(op) = method.strip_prefix("webStorage.") {
            let scope = if arg0 == "session" {
                "session"
            } else {
                "local"
            };
            let store_kind = if scope == "session" {
                "webSessionStorage"
            } else {
                "webLocalStorage"
            };
            let key = args.get(1).map(value_to_plain_str).unwrap_or_default();
            if op == "getAll" {
                let mut st = self.storage.lock().unwrap();
                let mut all: Map<String, Value> = if scope == "session" {
                    st.web_session_store
                        .iter()
                        .map(|(k, v)| (k.clone(), Value::String(v.clone())))
                        .collect()
                } else {
                    st.web_local_store
                        .iter()
                        .map(|(k, v)| (k.clone(), Value::String(v.clone())))
                        .collect()
                };
                if let Some(overlay) = st.get_gui_overlay(plugin_name, gui_instance_id, false) {
                    let prefix = format!("{store_kind}\0");
                    for (ok, hit) in overlay.iter() {
                        if let Some(k) = ok.strip_prefix(&prefix) {
                            if hit.op == "remove" {
                                all.remove(k);
                            } else {
                                all.insert(k.to_string(), hit.value.clone());
                            }
                        }
                    }
                }
                return Ok(Value::Object(all));
            }
            if (op == "setItem" || op == "removeItem") && is_gui_instance_lock_key(&key) {
                let mut st = self.storage.lock().unwrap();
                st.write_gui_overlay(
                    plugin_name,
                    gui_instance_id,
                    store_kind,
                    &key,
                    if op == "setItem" { "set" } else { "remove" },
                    args.get(2).unwrap_or(&Value::Null),
                );
                return Ok(Value::Bool(true));
            }
            let val = args.get(2).map(value_to_plain_str).unwrap_or_default();
            {
                let mut st = self.storage.lock().unwrap();
                match op {
                    "setItem" => {
                        if scope == "session" {
                            st.web_session_store.insert(key.clone(), val);
                        } else {
                            st.web_local_store.insert(key.clone(), val);
                            st.storage_dirty = true;
                        }
                        st.record_storage_event(plugin_name, "write", store_kind, &key, true, "");
                    }
                    "removeItem" => {
                        if scope == "session" {
                            st.web_session_store.remove(&key);
                        } else {
                            st.web_local_store.remove(&key);
                            st.storage_dirty = true;
                        }
                        st.record_storage_event(plugin_name, "write", store_kind, &key, true, "");
                    }
                    "clear" => {
                        st.drop_gui_overlay_kind(plugin_name, gui_instance_id, store_kind);
                        if scope == "session" {
                            st.web_session_store.clear();
                        } else {
                            st.web_local_store.clear();
                            st.storage_dirty = true;
                        }
                        st.record_storage_event(plugin_name, "write", store_kind, "*", true, "");
                    }
                    _ => return Ok(Value::Null),
                }
            }
            if scope != "session" {
                self.schedule_storage_save();
            }
            self.schedule_ledger_save();
            return Ok(Value::Bool(true));
        }

        if let Some((kind, op)) = method.split_once('.') {
            if matches!(
                kind,
                "pluginStorage" | "safeLocalStorage" | "localPluginStorage"
            ) {
                let is_item_op = matches!(op, "getItem" | "setItem" | "removeItem");
                if is_item_op && is_gui_instance_lock_key(&arg0) {
                    if op == "getItem" {
                        let own = self.storage.lock().ok().and_then(|mut st| {
                            st.read_gui_overlay(plugin_name, gui_instance_id, kind, &arg0)
                        });
                        if let Some(v) = own {
                            return Ok(v);
                        }
                        return Ok(self.store_get(kind, &arg0, plugin_name).await);
                    }
                    let mut st = self.storage.lock().unwrap();
                    st.write_gui_overlay(
                        plugin_name,
                        gui_instance_id,
                        kind,
                        &arg0,
                        if op == "setItem" { "set" } else { "remove" },
                        args.get(1).unwrap_or(&Value::Null),
                    );
                    return Ok(Value::Bool(true));
                }
                match op {
                    "getItem" => return Ok(self.store_get(kind, &arg0, plugin_name).await),
                    "setItem" => {
                        return Ok(Value::Bool(
                            self.store_set(
                                kind,
                                &arg0,
                                args.get(1).cloned().unwrap_or(Value::Null),
                                plugin_name,
                            )
                            .await,
                        ))
                    }
                    "removeItem" => {
                        return Ok(Value::Bool(
                            self.store_remove(kind, &arg0, plugin_name).await,
                        ))
                    }
                    "clear" => {
                        if let Ok(mut st) = self.storage.lock() {
                            st.drop_gui_overlay_kind(plugin_name, gui_instance_id, kind);
                        }
                        return Ok(Value::Bool(self.store_clear(kind, plugin_name).await));
                    }
                    "keys" | "key" | "length" => {
                        let raw_keys = self.store_keys(kind, plugin_name).await;
                        let keys = self
                            .storage
                            .lock()
                            .map(|mut st| {
                                st.apply_gui_overlay_to_keys(
                                    plugin_name,
                                    gui_instance_id,
                                    kind,
                                    raw_keys.clone(),
                                )
                            })
                            .unwrap_or(raw_keys);
                        if op == "keys" {
                            return Ok(Value::Array(keys.into_iter().map(Value::String).collect()));
                        } else if op == "key" {
                            let Some(idx) =
                                json_to_i64(args.first()).and_then(|n| usize::try_from(n).ok())
                            else {
                                return Ok(Value::Null);
                            };
                            return Ok(keys
                                .get(idx)
                                .cloned()
                                .map(Value::String)
                                .unwrap_or(Value::Null));
                        } else {
                            return Ok(json!(keys.len()));
                        }
                    }
                    _ => {}
                }
            }
        }

        match method {
            "db.getCurrentCharacterIndex" => Ok(json!(self.db_get_current_indices().await.0)),
            "db.getCurrentChatIndex" => Ok(json!(self.db_get_current_indices().await.1)),
            "db.getCharacterActive" => {
                let (ci, _) = self.db_get_current_indices().await;
                Ok(self
                    .db_get_character_from_index(ci)
                    .await
                    .unwrap_or(Value::Null))
            }
            "db.setCharacterActive" => {
                let (ci, _) = self.db_get_current_indices().await;
                Ok(Value::Bool(
                    self.db_set_character_to_index(
                        ci,
                        args.first().cloned().unwrap_or(Value::Null),
                    )
                    .await,
                ))
            }
            "db.getCharacter" => {
                let ci = json_to_i64(args.first()).unwrap_or(-1) as isize;
                Ok(self
                    .db_get_character_from_index(ci)
                    .await
                    .unwrap_or(Value::Null))
            }
            "db.setCharacter" => {
                let ci = json_to_i64(args.first()).unwrap_or(-1) as isize;
                Ok(Value::Bool(
                    self.db_set_character_to_index(ci, args.get(1).cloned().unwrap_or(Value::Null))
                        .await,
                ))
            }
            "db.getChatActive" => {
                let (ci, chi) = self.db_get_current_indices().await;
                Ok(self
                    .db_get_chat_from_index(ci, chi)
                    .await
                    .unwrap_or(Value::Null))
            }
            "db.setChatActive" => {
                let (ci, chi) = self.db_get_current_indices().await;
                Ok(Value::Bool(
                    self.db_set_chat_to_index(
                        ci,
                        chi,
                        args.first().cloned().unwrap_or(Value::Null),
                    )
                    .await,
                ))
            }
            "db.getChat" => {
                let ci = json_to_i64(args.first()).unwrap_or(-1) as isize;
                let chi = json_to_i64(args.get(1)).unwrap_or(-1) as isize;
                Ok(self
                    .db_get_chat_from_index(ci, chi)
                    .await
                    .unwrap_or(Value::Null))
            }
            "db.setChat" => {
                let ci = json_to_i64(args.first()).unwrap_or(-1) as isize;
                let chi = json_to_i64(args.get(1)).unwrap_or(-1) as isize;
                Ok(Value::Bool(
                    self.db_set_chat_to_index(ci, chi, args.get(2).cloned().unwrap_or(Value::Null))
                        .await,
                ))
            }
            "db.getDatabase" => Ok(self
                .db_get_database(args.first().cloned().unwrap_or(Value::Null))
                .await),
            "db.setDatabaseLite" | "db.setDatabase" => Ok(Value::Bool(
                self.db_set_database(method, args.first().cloned().unwrap_or_else(|| json!({})))
                    .await,
            )),
            "db.reloadPcPlugins" => {
                let target = if !arg0.is_empty() {
                    arg0
                } else {
                    plugin_name.to_string()
                };
                if self.host.is_rpc_connected().await {
                    let _ = self
                        .host
                        .rpc_invoke("db.reloadPcPlugins", vec![], 8000)
                        .await;
                }
                if let Some(self_arc) = self.self_weak.read().ok().and_then(|w| w.upgrade()) {
                    self.tokio_handle.spawn(async move {
                        tokio::time::sleep(Duration::from_millis(25)).await;
                        let _ = self_arc.reload_plugins(&target).await;
                    });
                }
                Ok(Value::Bool(true))
            }
            "asset.readImage" => Ok(match self.read_image(&arg0).await {
                Some(bytes) => json!({
                    "__b64": base64::engine::general_purpose::STANDARD.encode(bytes)
                }),
                None => Value::Null,
            }),
            "asset.saveAsset" => Ok(Value::String(
                self.save_asset(args.first().unwrap_or(&Value::Null))
                    .await?,
            )),
            "asset.readInlay" => Ok(self.read_inlay(&arg0).await.unwrap_or(Value::Null)),
            "asset.createInlay" => Ok(self
                .create_inlay(
                    args.first().unwrap_or(&Value::Null),
                    args.get(1)
                        .and_then(|v| v.get("name"))
                        .and_then(Value::as_str),
                )
                .await?
                .map(Value::String)
                .unwrap_or(Value::Null)),
            "nativeFetch" => {
                let opts = args.get(1).cloned().unwrap_or_else(|| json!({}));
                let res = self.proxy_fetch_for_plugin("", &arg0, &opts, false).await?;
                Ok(json!({
                    "status": res.get("status").and_then(Value::as_u64).unwrap_or(200),
                    "statusText": res.get("statusText").and_then(Value::as_str).unwrap_or(""),
                    "headers": res.get("headers").cloned().unwrap_or_else(|| json!({})),
                    "bodyBase64": res.get("bodyB64").and_then(Value::as_str).unwrap_or(""),
                }))
            }
            "risuFetch" => {
                let opts = args.get(1).cloned().unwrap_or_else(|| json!({}));
                let res = self.proxy_fetch_for_plugin("", &arg0, &opts, true).await?;
                Ok(json!({
                    "ok": res.get("ok").and_then(Value::as_bool).unwrap_or(false),
                    "status": res.get("status").and_then(Value::as_u64).unwrap_or(0),
                    "headers": res.get("headers").cloned().unwrap_or_else(|| json!({})),
                    "data": res.get("data").cloned().unwrap_or(Value::Null),
                }))
            }
            "runLLMModel" => {
                let req = args.first().cloned().unwrap_or_else(|| json!({}));
                Ok(self.host.run_llm(req, plugin_name).await)
            }
            "parseRisuChat" => {
                let opts = args.get(1).cloned().unwrap_or_else(|| json!({}));
                Ok(Value::String(
                    self.parse_risu_chat_for_plugin(&arg0, opts).await,
                ))
            }
            "ipc.post" => Ok(Value::Bool(
                self.post_ipc_message(
                    plugin_name,
                    &arg0,
                    &args.get(1).map(value_to_plain_str).unwrap_or_default(),
                    args.get(2).cloned().unwrap_or(Value::Null),
                )
                .await,
            )),
            "ipc.poll" => {
                let after_seq = json_to_u64(args.first()).unwrap_or(0);
                let init_cursor = args.get(1).and_then(value_to_lenient_bool).unwrap_or(false);
                let st = self.storage.lock().unwrap();
                Ok(st.poll_gui_ipc(plugin_name, after_seq, init_cursor))
            }
            _ => Err(format!("Unsupported GUI RPC method: {method}")),
        }
    }

    fn is_mutating_gui_rpc_method(method: &str, args: &[Value]) -> bool {
        if method == "parseRisuChat" {
            return args
                .get(1)
                .and_then(|v| v.get("runVar"))
                .and_then(Value::as_bool)
                .unwrap_or(false);
        }
        let low = method.to_ascii_lowercase();
        low.contains("set")
            || low.contains("remove")
            || low.contains("clear")
            || low.contains("save")
            || low.contains("create")
            || low.contains("reload")
            || low.contains("post")
            || low.contains("update")
            || low.contains("write")
    }

    pub async fn handle_gui_rpc_batch(
        &self,
        plugin_name: &str,
        calls: Vec<Value>,
        gui_instance_id: &str,
    ) -> Vec<Value> {
        if calls.is_empty() {
            return Vec::new();
        }
        let slice: Vec<Value> = calls.into_iter().take(64).collect();
        let has_mutation = slice.iter().any(|c| {
            let m = c.get("method").and_then(Value::as_str).unwrap_or("");
            let a = c
                .get("args")
                .and_then(Value::as_array)
                .map(Vec::as_slice)
                .unwrap_or(&[]);
            Self::is_mutating_gui_rpc_method(m, a)
        });

        // Coalesce >= 2 uncached *.getItem calls per store kind into *.getMany
        if !has_mutation && self.host.is_rpc_connected().await {
            let mut uncached: HashMap<&str, HashSet<String>> = HashMap::from([
                ("pluginStorage", HashSet::new()),
                ("localPluginStorage", HashSet::new()),
                ("safeLocalStorage", HashSet::new()),
            ]);
            {
                let reg = self.registry.read().await;
                let mut st = self.storage.lock().unwrap();
                for c in &slice {
                    let m = c.get("method").and_then(Value::as_str).unwrap_or("");
                    let Some(kind) = m.strip_suffix(".getItem") else {
                        continue;
                    };
                    if !uncached.contains_key(kind) {
                        continue;
                    }
                    let k = c
                        .get("args")
                        .and_then(Value::as_array)
                        .and_then(|a| a.first())
                        .map(value_to_plain_str)
                        .unwrap_or_default();
                    if kind == "pluginStorage"
                        && reg.turn_cache.active
                        && reg.turn_cache.plugin_store_cache.contains_key(&k)
                    {
                        continue;
                    }
                    if st
                        .get_fresh_read_cache(&format!("store:{kind}:{k}"))
                        .is_some()
                    {
                        continue;
                    }
                    if let Some(set) = uncached.get_mut(kind) {
                        set.insert(k);
                    }
                }
            }

            for (kind, key_set) in uncached {
                if key_set.len() < 2 {
                    continue;
                }
                let keys_arr: Vec<Value> = key_set.into_iter().map(Value::String).collect();
                if let Ok(map_val) = self
                    .host
                    .rpc_invoke(
                        &format!("{kind}.getMany"),
                        vec![Value::Array(keys_arr)],
                        15_000,
                    )
                    .await
                {
                    if let Some(obj) = map_val.as_object() {
                        let mut st = self.storage.lock().unwrap();
                        let mut reg = self.registry.try_write().ok();
                        for (k, v) in obj {
                            st.put_read_cache(format!("store:{kind}:{k}"), v.clone());
                            if kind == "pluginStorage" {
                                if let Some(ref mut r) = reg {
                                    if r.turn_cache.active {
                                        r.turn_cache
                                            .plugin_store_cache
                                            .insert(k.clone(), v.clone());
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }

        let mut results = Vec::with_capacity(slice.len());
        if has_mutation || slice.len() <= 1 {
            for c in slice {
                results.push(
                    self.run_one_batch_rpc(plugin_name, gui_instance_id, c)
                        .await,
                );
            }
        } else {
            let futs: Vec<_> = slice
                .into_iter()
                .map(|c| self.run_one_batch_rpc(plugin_name, gui_instance_id, c))
                .collect();
            results = futures_util::future::join_all(futs).await;
        }
        results
    }

    async fn run_one_batch_rpc(
        &self,
        default_plugin: &str,
        gui_instance_id: &str,
        c: Value,
    ) -> Value {
        let req_id = c
            .get("reqId")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let p_name = c
            .get("pluginName")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .unwrap_or(default_plugin);
        let method = c.get("method").and_then(Value::as_str).unwrap_or("");
        let args = c
            .get("args")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        match self
            .handle_gui_rpc(p_name, method, args, gui_instance_id)
            .await
        {
            Ok(value) => json!({ "reqId": req_id, "ok": true, "value": value }),
            Err(error) => json!({ "reqId": req_id, "ok": false, "error": error }),
        }
    }

    // ---- Runtime Recall ----
    fn pick_primary_recall_index(reversed_history: &[Value]) -> isize {
        if reversed_history.is_empty() {
            return -1;
        }
        if let Some(idx) = reversed_history.iter().position(|h| {
            h.get("matchesCurrentChat").and_then(Value::as_bool) == Some(true)
                && h.get("totalInjectedChars")
                    .and_then(Value::as_u64)
                    .unwrap_or(0)
                    > 0
        }) {
            return idx as isize;
        }
        if let Some(idx) = reversed_history
            .iter()
            .position(|h| h.get("matchesCurrentChat").and_then(Value::as_bool) == Some(true))
        {
            return idx as isize;
        }
        if let Some(idx) = reversed_history.iter().position(|h| {
            h.get("totalInjectedChars")
                .and_then(Value::as_u64)
                .unwrap_or(0)
                > 0
        }) {
            return idx as isize;
        }
        0
    }

    pub async fn get_plugin_runtime_recall(&self, plugin_name: &str, chat_uuid: &str) -> Value {
        let target = plugin_name.trim();
        let target_chat_uuid = chat_uuid.trim();
        if !target.is_empty() {
            let disp = self.get_plugin_display_name(target).await;
            let st = self.storage.lock().unwrap();
            let rec = st
                .runtime_ledger
                .get(target)
                .cloned()
                .unwrap_or_else(|| RuntimeLedgerRecord::new(target));
            let dirty_count = st.dirty_store_ops.len();
            drop(st);

            let history: Vec<Value> = rec
                .history
                .iter()
                .rev()
                .map(|item| {
                    let mut copy = item.clone();
                    if let Some(obj) = copy.as_object_mut() {
                        let block_stats = obj
                            .get("injectedBlocks")
                            .and_then(Value::as_array)
                            .filter(|blocks| !blocks.is_empty())
                            .map(|blocks| {
                                let total_c: usize = blocks
                                    .iter()
                                    .map(|b| {
                                        b.get("addedChars")
                                            .and_then(Value::as_u64)
                                            .map(|n| n as usize)
                                            .unwrap_or_else(|| {
                                                b.get("text")
                                                    .and_then(Value::as_str)
                                                    .map(|s| s.chars().count())
                                                    .unwrap_or(0)
                                            })
                                    })
                                    .sum();
                                (blocks.len(), total_c)
                            });
                        if let Some((cnt, total_c)) = block_stats {
                            obj.insert("injectedCount".into(), json!(cnt));
                            obj.insert("totalInjectedChars".into(), json!(total_c));
                        }
                        let matches = !target_chat_uuid.is_empty()
                            && obj.get("chatUuid").and_then(Value::as_str)
                                == Some(target_chat_uuid);
                        obj.insert("matchesCurrentChat".into(), Value::Bool(matches));
                    }
                    copy
                })
                .collect();
            let rec_idx = Self::pick_primary_recall_index(&history);
            return json!({
                "pluginName": rec.plugin_name,
                "displayName": disp,
                "beforeRequestRuns": rec.before_request_runs,
                "bodyIntercepterRuns": rec.body_intercepter_runs,
                "afterRequestRuns": rec.after_request_runs,
                "outputRuns": rec.output_runs,
                "storageReads": rec.storage_reads,
                "storageWrites": rec.storage_writes,
                "storageErrors": rec.storage_errors,
                "lastBeforeRequestAt": rec.last_before_request_at,
                "lastBodyIntercepterAt": rec.last_body_intercepter_at,
                "lastAfterRequestAt": rec.last_after_request_at,
                "lastOutputAt": rec.last_output_at,
                "lastStorageWriteAt": rec.last_storage_write_at,
                "lastStorageError": rec.last_storage_error,
                "recentStorageKeys": rec.recent_storage_keys,
                "pendingDirtyCount": dirty_count,
                "lastAfterRequest": rec.last_after_request,
                "lastOutput": rec.last_output,
                "recommendedIndex": rec_idx,
                "history": history,
            });
        }

        let cfg_map = self.host.get_backend_plugins_config().await;
        let known_names: Vec<(String, String)> = {
            let reg = self.registry.read().await;
            Self::all_known_entries_from_reg(&reg)
                .into_iter()
                .filter(|e| Self::is_entry_enabled(e, &cfg_map))
                .map(|e| (e.name, e.display_name))
                .collect()
        };

        let mut names_map: HashMap<String, String> = known_names.into_iter().collect();
        let st = self.storage.lock().unwrap();
        for k in st.runtime_ledger.keys() {
            names_map.entry(k.clone()).or_insert_with(|| k.clone());
        }
        let mut names: Vec<String> = names_map.keys().cloned().collect();
        names.sort();

        let mut list = Vec::new();
        for name in names {
            let disp = names_map
                .get(&name)
                .cloned()
                .unwrap_or_else(|| name.clone());
            let rec = st.runtime_ledger.get(&name);
            let rev_hist: Vec<Value> = rec
                .map(|r| {
                    r.history
                        .iter()
                        .rev()
                        .map(|item| {
                            let mut c = item.clone();
                            if let Some(o) = c.as_object_mut() {
                                let matches = !target_chat_uuid.is_empty()
                                    && o.get("chatUuid").and_then(Value::as_str)
                                        == Some(target_chat_uuid);
                                o.insert("matchesCurrentChat".into(), Value::Bool(matches));
                            }
                            c
                        })
                        .collect()
                })
                .unwrap_or_default();
            let pick_idx = Self::pick_primary_recall_index(&rev_hist);
            let primary = if pick_idx >= 0 {
                rev_hist.get(pick_idx as usize)
            } else {
                None
            };
            let primary_blocks = primary
                .and_then(|p| p.get("injectedBlocks"))
                .and_then(Value::as_array);
            let primary_count = match primary_blocks {
                Some(arr) if !arr.is_empty() => arr.len(),
                _ => primary
                    .and_then(|p| p.get("injectedCount"))
                    .and_then(Value::as_u64)
                    .unwrap_or(0) as usize,
            };
            let primary_chars = match primary_blocks {
                Some(arr) if !arr.is_empty() => arr
                    .iter()
                    .map(|b| {
                        b.get("addedChars")
                            .and_then(Value::as_u64)
                            .map(|n| n as usize)
                            .unwrap_or_else(|| {
                                b.get("text")
                                    .and_then(Value::as_str)
                                    .map(|s| s.chars().count())
                                    .unwrap_or(0)
                            })
                    })
                    .sum(),
                _ => primary
                    .and_then(|p| p.get("totalInjectedChars"))
                    .and_then(Value::as_u64)
                    .unwrap_or(0) as usize,
            };
            list.push(json!({
                "pluginName": name,
                "displayName": disp,
                "beforeRequestRuns": rec.map(|r| r.before_request_runs).unwrap_or(0),
                "bodyIntercepterRuns": rec.map(|r| r.body_intercepter_runs).unwrap_or(0),
                "afterRequestRuns": rec.map(|r| r.after_request_runs).unwrap_or(0),
                "outputRuns": rec.map(|r| r.output_runs).unwrap_or(0),
                "storageReads": rec.map(|r| r.storage_reads).unwrap_or(0),
                "storageWrites": rec.map(|r| r.storage_writes).unwrap_or(0),
                "storageErrors": rec.map(|r| r.storage_errors).unwrap_or(0),
                "lastBeforeRequestAt": rec.map(|r| r.last_before_request_at).unwrap_or(0),
                "lastBodyIntercepterAt": rec.map(|r| r.last_body_intercepter_at).unwrap_or(0),
                "lastAfterRequestAt": rec.map(|r| r.last_after_request_at).unwrap_or(0),
                "lastOutputAt": rec.map(|r| r.last_output_at).unwrap_or(0),
                "lastStorageWriteAt": rec.map(|r| r.last_storage_write_at).unwrap_or(0),
                "lastStorageError": rec.map(|r| r.last_storage_error.as_str()).unwrap_or(""),
                "recentStorageKeys": rec.map(|r| r.recent_storage_keys.clone()).unwrap_or_default(),
                "latestInjectedCount": primary_count,
                "latestInjectedChars": primary_chars,
                "latestChatUuid": primary.and_then(|p| p.get("chatUuid")).and_then(Value::as_str).unwrap_or(""),
                "matchesCurrentChat": primary.and_then(|p| p.get("matchesCurrentChat")).and_then(Value::as_bool).unwrap_or(false),
            }));
        }
        Value::Array(list)
    }

    pub async fn dispose(&self) {
        // Saved before unloading in case a plugin hangs, and again for what unload handlers wrote.
        let save = || {
            if let Ok(mut st) = self.storage.lock() {
                st.save_storage_now();
                st.save_ledger_now();
            }
        };
        save();
        let names: Vec<String> = self.registry.read().await.active_order.clone();
        for name in names {
            self.unload_plugin(&name).await;
        }
        save();
        let _ = self.display_seq.load(Ordering::Relaxed);
    }
}

/// Undoes `Content-Encoding` the way `fetch` does in a browser or Node.
fn decode_http_body(headers: &mut Map<String, Value>, body: Vec<u8>) -> Vec<u8> {
    use std::io::Read;
    let encoding = headers
        .get("content-encoding")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    let mut out = Vec::new();
    let decoded = match encoding.as_str() {
        "gzip" | "x-gzip" => flate2::read::MultiGzDecoder::new(&body[..])
            .read_to_end(&mut out)
            .is_ok(),
        "deflate" => {
            flate2::read::ZlibDecoder::new(&body[..])
                .read_to_end(&mut out)
                .is_ok()
                || {
                    out.clear();
                    flate2::read::DeflateDecoder::new(&body[..])
                        .read_to_end(&mut out)
                        .is_ok()
                }
        }
        _ => false,
    };
    if !decoded {
        return body;
    }
    headers.remove("content-encoding");
    headers.remove("content-length");
    out
}

fn decode_binary_arg(v: &Value) -> Vec<u8> {
    if let Some(b64) = v.get("__b64").and_then(Value::as_str) {
        let clean: String = b64.chars().filter(|c| !c.is_whitespace()).collect();
        return base64::engine::general_purpose::STANDARD
            .decode(clean.as_bytes())
            .unwrap_or_default();
    }
    if let Some(s) = v.as_str() {
        if let Some(comma) = s.find(',') {
            let head = &s[..comma];
            if head.to_ascii_lowercase().starts_with("data:")
                && head.to_ascii_lowercase().contains(";base64")
            {
                let clean: String = s[comma + 1..]
                    .chars()
                    .filter(|c| !c.is_whitespace())
                    .collect();
                return base64::engine::general_purpose::STANDARD
                    .decode(clean.as_bytes())
                    .unwrap_or_default();
            }
        }
        return s.as_bytes().to_vec();
    }
    Vec::new()
}
