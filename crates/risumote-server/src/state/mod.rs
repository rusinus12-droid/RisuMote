// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! Server runtime state, PC Host RPC broker, asset store, and activity tracker.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use base64::Engine as _;
use hmac::{Hmac, Mac};
use rand::RngCore;
use risumote_core::config::{
    load_config, sanitize_config_for_client, save_config, ModelProfile, RelayConfig,
};
use risumote_core::security::AuthRateLimiter;
use risumote_core::RELAY_VERSION;
use risumote_media::{
    sanitize_image_gen_for_client, sanitize_tts_for_client, TtsProvider, TtsScriptStore,
};
use risumote_modules::ModuleAdapter;
use risumote_router::embedding::EmbeddingService;
use risumote_router::llm::{
    estimate_output_tokens, extract_completion_tokens, GenerationStartInfo, GenerationTracker,
    LlmClient,
};
use risumote_router::logs::RequestLogStore;
use risumote_router::translator::{TranslationStore, TRANSLATIONS_FILE};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use sha2::Sha256;
use tokio::sync::{broadcast, oneshot, watch, Notify, RwLock};

use crate::stores::{ChatJournalStore, OocStore, PresetStore};

mod runtime;
pub use runtime::*;
mod rpc_broker;
pub use rpc_broker::*;
mod assets;
pub use assets::*;
mod activity;
pub use activity::*;
mod maru_bridge;
pub use maru_bridge::*;

pub(crate) type HmacSha256 = Hmac<Sha256>;

pub const CMD_TTL_MS: u64 = 5 * 60 * 1000;
pub const CMD_MAX_LEN: usize = 50;
pub const ASSET_STORE_MAX_ITEMS: usize = 400;
pub const ASSET_STORE_MAX_BYTES: usize = 128 * 1024 * 1024;
pub const PC_ASSET_MAX_SINGLE_BYTES: usize = 16 * 1024 * 1024;
pub const PC_ASSET_REF_MAX_ITEMS: usize = 1024;
pub const THUMB_CACHE_MAX_ITEMS: usize = 96;
pub const THUMB_CACHE_MAX_BYTES: usize = 64 * 1024 * 1024;

pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

pub fn random_hex(bytes_len: usize) -> String {
    let mut buf = vec![0u8; bytes_len];
    rand::thread_rng().fill_bytes(&mut buf);
    hex::encode(buf)
}

fn hmac_hex_32(key: &[u8; 32], parts: &[&[u8]]) -> String {
    let mut mac = HmacSha256::new_from_slice(key).expect("HMAC accepts any key size");
    for part in parts {
        mac.update(part);
    }
    let out = mac.finalize().into_bytes();
    hex::encode(&out[..16])
}

#[derive(Clone)]
pub struct DirectRunHandle {
    pub id: String,
    pub kind: String,
    pub started_at: u64,
    pub cancel_tx: watch::Sender<bool>,
    pub cancel_rx: watch::Receiver<bool>,
}

/// Coalesces chat display rebuilds (see `module_routes::schedule_surface_refresh`).
#[derive(Default)]
pub struct SurfaceRefreshState {
    /// A rebuild is already waiting to start and will cover changes made until then.
    pub pending: std::sync::atomic::AtomicBool,
    /// Something outside the rebuild changed the snapshot, so clients must be told regardless.
    pub force_bump: std::sync::atomic::AtomicBool,
    /// Held while a rebuild runs, so an older result never overwrites a newer one.
    pub running: tokio::sync::Mutex<()>,
}

pub struct AppState {
    pub root_dir: PathBuf,
    pub thumbs_dir: PathBuf,
    pub port: u16,
    pub token: String,
    pub asset_hmac_key: [u8; 32],
    pub asset_cookie_val: String,
    pub persist_disabled: bool,
    pub relay_version: String,
    pub auth_limiter: AuthRateLimiter,
    pub config: RwLock<RelayConfig>,
    pub runtime: RwLock<RuntimeState>,
    pub rpc: Arc<RpcBroker>,
    pub assets: RwLock<AssetManager>,
    pub snapshot_notify: Notify,
    pub surface_refresh: SurfaceRefreshState,
    pub direct_run_done: Notify,
    pub direct_run: RwLock<Option<DirectRunHandle>>,
    pub presets: RwLock<PresetStore>,
    pub ooc_store: RwLock<OocStore>,
    pub chat_journal: RwLock<ChatJournalStore>,
    pub auto_replay_lock: tokio::sync::Mutex<()>,
    pub modules: Arc<ModuleAdapter>,
    pub plugins: Arc<risumote_plugins::PluginAdapter>,
    pub llm_hook_depth: std::sync::atomic::AtomicUsize,
    pub tts_provider: Arc<TtsProvider>,
    pub tts_scripts: RwLock<TtsScriptStore>,
    pub fallback_inlays: RwLock<HashMap<String, Value>>,
    pub activity: Arc<ActivityTracker>,
    pub llm: Arc<LlmClient>,
    pub embedding: Arc<EmbeddingService>,
    pub request_logs: Arc<RequestLogStore>,
    pub translation_store: Arc<TranslationStore>,
    pub translation_cache: Mutex<HashMap<String, String>>,
    pub update_state: RwLock<crate::update_routes::UpdateRuntimeState>,
    pub restart_tx: Mutex<Option<tokio::sync::oneshot::Sender<bool>>>,
    pub shutdown_tx: watch::Sender<bool>,
}

impl AppState {
    pub fn new(opts: ServerOptions) -> Arc<Self> {
        let mut asset_hmac_key = [0u8; 32];
        rand::thread_rng().fill_bytes(&mut asset_hmac_key);
        let asset_cookie_val = hmac_hex_32(&asset_hmac_key, &[opts.token.as_bytes()]);
        let mut cfg = match opts.config_override {
            Some(c) => c,
            None => load_config(&opts.root_dir),
        };
        let preset_store = PresetStore::load(&opts.root_dir, opts.persist_disabled);
        if preset_store.sync_direct_preset_toggles(&mut cfg) && !opts.persist_disabled {
            let _ = save_config(&opts.root_dir, &cfg);
        }
        let ooc_store = OocStore::load(&opts.root_dir, opts.persist_disabled);
        let chat_journal = ChatJournalStore::load(&opts.root_dir, opts.persist_disabled);
        let tts_scripts = TtsScriptStore::load(&opts.root_dir, opts.persist_disabled);
        let thumbs_dir = std::env::var_os("RISUMOTE_THUMBS_DIR")
            .or_else(|| std::env::var_os("RISUSTAND_THUMBS_DIR"))
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                risumote_core::atomic_fs::resolve_read_path(
                    &opts.root_dir,
                    ".risumote-thumbs",
                    ".risustand-thumbs",
                )
            });
        let activity = ActivityTracker::new();
        let translations_path = opts.root_dir.join(TRANSLATIONS_FILE);

        let state = Arc::new_cyclic(|weak: &Weak<Self>| {
            let llm = Arc::new(
                LlmClient::with_generation_tracker(Arc::new(ActivityGenerationTracker(
                    activity.clone(),
                )))
                .with_external_executor(Arc::new(MaruPluginLlmExecutor::new(weak.clone()))),
            );
            let module_host = Arc::new(crate::module_routes::ServerModuleHost::new(weak.clone()));
            let modules = Arc::new(ModuleAdapter::new(module_host));
            let plugin_host = Arc::new(crate::plugin_routes::ServerPluginHost::new(weak.clone()));
            let plugins = risumote_plugins::PluginAdapter::new(
                plugin_host,
                risumote_plugins::PluginAdapterOptions {
                    plugins_path: Some(opts.root_dir.join(".risumote-plugins.json")),
                    storage_path: Some(opts.root_dir.join(".risumote-plugin-storage.json")),
                    ledger_path: Some(opts.root_dir.join(".risumote-plugin-ledger.json")),
                    persist_disabled: opts.persist_disabled,
                    bundle_maru_provider: true,
                },
            );
            Self {
                root_dir: opts.root_dir,
                thumbs_dir,
                port: opts.port,
                token: opts.token,
                asset_hmac_key,
                asset_cookie_val,
                persist_disabled: opts.persist_disabled,
                relay_version: RELAY_VERSION.to_string(),
                auth_limiter: AuthRateLimiter::new(),
                config: RwLock::new(cfg),
                runtime: RwLock::new(RuntimeState::default()),
                rpc: Arc::new(RpcBroker::new()),
                assets: RwLock::new(AssetManager::default()),
                snapshot_notify: Notify::new(),
                surface_refresh: SurfaceRefreshState::default(),
                direct_run_done: Notify::new(),
                direct_run: RwLock::new(None),
                presets: RwLock::new(preset_store),
                ooc_store: RwLock::new(ooc_store),
                chat_journal: RwLock::new(chat_journal),
                auto_replay_lock: tokio::sync::Mutex::new(()),
                modules,
                plugins,
                llm_hook_depth: std::sync::atomic::AtomicUsize::new(0),
                tts_provider: Arc::new(TtsProvider::new()),
                tts_scripts: RwLock::new(tts_scripts),
                fallback_inlays: RwLock::new(HashMap::new()),
                activity,
                llm,
                embedding: Arc::new(EmbeddingService::new()),
                request_logs: Arc::new(RequestLogStore::new()),
                translation_store: Arc::new(TranslationStore::new(
                    Some(translations_path),
                    4000,
                    opts.persist_disabled,
                )),
                translation_cache: Mutex::new(HashMap::new()),
                update_state: RwLock::new(crate::update_routes::UpdateRuntimeState::default()),
                restart_tx: Mutex::new(None),
                shutdown_tx: watch::channel(false).0,
            }
        });
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            let p = state.plugins.clone();
            handle.spawn(async move {
                p.reconcile_enabled_plugins().await;
            });
        }
        state
    }

    pub async fn aux_profile_for_mode(&self, mode: &str) -> Option<ModelProfile> {
        let canonical = risumote_core::config::canonical_aux_mode(mode);
        if canonical == "model" {
            return self.active_profile().await;
        }
        let cfg = self.config.read().await.clone();
        let mut target = cfg.separate_model_id_for_mode(canonical).trim();
        if target == "otherAx" && canonical != "otherAx" {
            target = cfg.separate_models.other_ax.trim();
        }
        if target.is_empty() || target == "inherit" {
            return None;
        }
        if target.starts_with("maru:") {
            return self.maru_profile_for_id(target).await;
        }
        cfg.profiles.iter().find(|p| p.id == target).cloned()
    }

    pub async fn aux_profile(&self) -> Option<ModelProfile> {
        self.aux_profile_for_mode("otherAx").await
    }

    pub async fn wait_for_snapshot_bump(&self, prev_ver: u64, timeout_ms: u64) {
        let cur = self.runtime.read().await.snapshot_version;
        if cur > prev_ver {
            return;
        }
        let deadline = tokio::time::Instant::now() + Duration::from_millis(timeout_ms);
        loop {
            let notified = self.snapshot_notify.notified();
            if self.runtime.read().await.snapshot_version > prev_ver {
                return;
            }
            if tokio::time::timeout_at(deadline, notified).await.is_err() {
                return;
            }
            if self.runtime.read().await.snapshot_version > prev_ver {
                return;
            }
        }
    }

    pub async fn active_profile(&self) -> Option<ModelProfile> {
        self.active_maru_or_legacy_profile().await
    }

    pub async fn current_lore_entries(&self) -> Vec<Value> {
        let rt = self.runtime.read().await;
        rt.base_snapshot
            .as_ref()
            .and_then(|s| s.get("charContext"))
            .and_then(|c| c.get("loreEntries"))
            .and_then(|l| l.as_array())
            .cloned()
            .unwrap_or_default()
    }

    pub async fn persist_config(&self) {
        if self.persist_disabled {
            return;
        }
        let cfg = self.config.read().await;
        if let Err(e) = save_config(&self.root_dir, &cfg) {
            tracing::warn!("[Config] 설정 저장 실패: {e}");
        }
    }

    pub fn activity_snapshot(&self) -> Value {
        self.activity.snapshot()
    }

    pub fn live_generation_snapshot(&self) -> Value {
        self.activity.live_generation_snapshot()
    }

    pub fn subscribe_shutdown(&self) -> watch::Receiver<bool> {
        self.shutdown_tx.subscribe()
    }

    pub fn trigger_shutdown(&self) {
        let _ = self.shutdown_tx.send(true);
        self.rpc.shutdown();
    }

    pub fn sanitize_full_config_with_presets(
        &self,
        cfg: &RelayConfig,
        presets: &PresetStore,
    ) -> Value {
        let mut out = sanitize_config_for_client(cfg);
        if let Some(obj) = out.as_object_mut() {
            let img_val = serde_json::to_value(&cfg.image_gen).unwrap_or(Value::Null);
            let tts_val = serde_json::to_value(&cfg.tts).unwrap_or(Value::Null);
            obj.insert("imageGen".into(), sanitize_image_gen_for_client(&img_val));
            obj.insert("tts".into(), sanitize_tts_for_client(&tts_val));
            obj.insert(
                "directPresets".into(),
                Value::Array(presets.list_direct_presets()),
            );
            let active_direct_id = if cfg.direct_preset_id.trim().is_empty() {
                "bundled:leave"
            } else {
                cfg.direct_preset_id.trim()
            };
            let mut default_toggles = Map::new();
            if let Some(preset) = presets.resolve_direct_preset(active_direct_id) {
                let parsed_defs = risumote_prompt::parse_preset_default_toggles(
                    preset.effective_toggle_syntax(),
                    preset.effective_default_variables(),
                );
                for (k, v) in parsed_defs {
                    if k.starts_with("toggle_") {
                        default_toggles.insert(k, Value::String(v));
                    }
                }
            }
            obj.insert(
                "presetDefaultToggleValues".into(),
                Value::Object(default_toggles),
            );
        }
        out
    }

    pub async fn sanitize_full_config(&self, cfg: &RelayConfig) -> Value {
        let presets = self.presets.read().await;
        self.sanitize_full_config_with_presets(cfg, &presets)
    }

    pub async fn public_bot_thumbs(&self) -> Map<String, Value> {
        let cfg = self.config.read().await;
        let mut out = Map::new();
        for (k, v) in &cfg.bot_thumbs {
            let Some(obj) = v.as_object() else {
                continue;
            };
            let source = obj.get("source").and_then(|s| s.as_str()).unwrap_or("");
            if source == "asset" || source == "custom" {
                let updated_at = obj.get("updatedAt").and_then(|n| n.as_u64()).unwrap_or(0);
                out.insert(k.clone(), json!({ "source": source, "v": updated_at }));
            }
        }
        out
    }

    pub fn install_restart_channel(&self) -> tokio::sync::oneshot::Receiver<bool> {
        let (tx, rx) = tokio::sync::oneshot::channel();
        if let Ok(mut slot) = self.restart_tx.lock() {
            *slot = Some(tx);
        }
        rx
    }

    pub fn request_restart(&self, guard_update: bool) -> bool {
        if let Ok(mut slot) = self.restart_tx.lock() {
            if let Some(tx) = slot.take() {
                return tx.send(guard_update).is_ok();
            }
        }
        false
    }
}
