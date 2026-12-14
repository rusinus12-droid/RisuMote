// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! Core `PluginAdapter` orchestrating QuickJS-NG plugin VMs, storage/DB RPC,
//! prompt/output hooks, Live Backend GUI, Browser GUI RPC, surface actions, and runtime recall ledger.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex as StdMutex, RwLock as StdRwLock, Weak};
use std::time::Duration;

use base64::Engine as _;
use reqwest::header::{HeaderMap as ReqwestHeaderMap, HeaderName, HeaderValue, CONTENT_TYPE};
use risumote_core::lenient_serde::{json_to_i64, json_to_u64, value_to_lenient_bool};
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

mod vm_bridge;
use vm_bridge::*;
mod assets_net;
mod db_rpc;
mod gui_rpc;
mod hooks;
mod lifecycle;
mod live_gui;
mod recall;
mod store_rpc;
mod surface;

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
pub(crate) struct LiveGuiMeta {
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
pub(crate) struct FloatingWidgetCache {
    blocks: Vec<String>,
    styles: Vec<Value>,
    modals: Vec<Value>,
    from_idle_include: bool,
    container_visible: bool,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct ActivePluginMeta {
    ui_items: Vec<PluginUiItem>,
    hooks: PluginHooksSummary,
    has_body_intercepter: bool,
    providers: Vec<String>,
    provider_details: Vec<(String, Value)>,
    live_gui: LiveGuiMeta,
    last_floating_snapshot: Option<FloatingWidgetCache>,
}

#[derive(Clone)]
pub(crate) struct ActiveHostEntry {
    vm: Arc<PluginVmHandle>,
    entry: ResolvedPluginEntry,
    meta: Arc<StdRwLock<ActivePluginMeta>>,
}

#[derive(Debug, Clone)]
pub(crate) struct SurfaceSyncCache {
    char_index: isize,
    chat_index: isize,
    messages: Vec<Value>,
}

pub(crate) struct HookFrame {
    stage: String,
    plugin_name: String,
    explicit: bool,
    activity_id: Option<String>,
    logs: Vec<String>,
    fetch_count: usize,
    llm_count: usize,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct ActionTracker {
    db_mutated: bool,
    surface_mutated: bool,
    opened_container_plugin: String,
}

/// Hooks and UI actions from several requests overlap freely, so each one registers under its
/// own id instead of sharing a single "current" slot.
#[derive(Default)]
pub(crate) struct AdapterRuntimeTracker {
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
pub(crate) struct ActionScope {
    tracker: Arc<StdMutex<AdapterRuntimeTracker>>,
    id: u64,
}

impl ActionScope {
    fn begin(tracker: &Arc<StdMutex<AdapterRuntimeTracker>>) -> Self {
        let mut tr = tracker.lock().unwrap_or_else(|e| e.into_inner());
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
        let tr = self.tracker.lock().unwrap_or_else(|e| e.into_inner());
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

pub(crate) struct PluginRegistry {
    custom_plugins: Vec<CustomPluginEntry>,
    pc_plugins: HashMap<String, PcPluginEntry>,
    pc_order: Vec<String>,
    bundled_maru: Option<ResolvedPluginEntry>,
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
            bundled_maru: None,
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
    bundle_maru_provider: bool,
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
    self_weak: StdRwLock<Weak<PluginAdapter>>,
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
        let bundled_maru = if opts.bundle_maru_provider {
            let script: PluginScript = crate::maru::BUNDLED_MARU_SCRIPT.into();
            let header = parse_plugin_header(&script, crate::maru::MARU_PLUGIN_NAME);
            Some(ResolvedPluginEntry {
                name: crate::maru::MARU_PLUGIN_NAME.to_string(),
                display_name: if header.display_name.is_empty() {
                    "마루 프로바이더 허브".to_string()
                } else {
                    header.display_name.clone()
                },
                version: header.version.clone(),
                filename: format!("{}.js", crate::maru::MARU_PLUGIN_NAME),
                script,
                header,
                source: "builtin".to_string(),
                default_enabled: true,
                pc_real_arg: Map::new(),
                pc_enabled: true,
                updated_at: 0,
            })
        } else {
            None
        };

        let adapter = Arc::new(Self {
            host,
            tokio_handle,
            http,
            bundle_maru_provider: opts.bundle_maru_provider,
            storage: Arc::new(StdMutex::new(storage_state)),
            storage_save_pending: Arc::new(AtomicBool::new(false)),
            ledger_save_pending: Arc::new(AtomicBool::new(false)),
            registry: RwLock::new(PluginRegistry {
                custom_plugins: custom,
                bundled_maru,
                ..Default::default()
            }),
            tracker: Arc::new(StdMutex::new(AdapterRuntimeTracker::default())),
            metas: StdRwLock::new(HashMap::new()),
            init_waiters: StdMutex::new(HashMap::new()),
            sync_pc_lock: AsyncMutex::new(()),
            flush_dirty_lock: AsyncMutex::new(()),
            lifecycle_lock: AsyncMutex::new(()),
            self_weak: StdRwLock::new(Weak::new()),
        });
        if let Ok(mut w) = adapter.self_weak.write() {
            *w = Arc::downgrade(&adapter);
        }
        adapter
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
    }
}
