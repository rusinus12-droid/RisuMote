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

type HmacSha256 = Hmac<Sha256>;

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

#[derive(Debug, Clone)]
pub struct ServerOptions {
    pub root_dir: PathBuf,
    pub port: u16,
    pub token: String,
    pub persist_disabled: bool,
    pub config_override: Option<RelayConfig>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QueuedCommand {
    pub id: String,
    #[serde(rename = "type")]
    pub cmd_type: String,
    pub payload: Value,
    pub created_at: u64,
}

#[derive(Debug, Clone)]
pub struct CachedAsset {
    pub buf: Vec<u8>,
    pub mime: String,
}

#[derive(Debug, Clone)]
pub enum PcAssetRef {
    PcPath(String),
    PcInlay(String),
}

#[derive(Debug, Clone)]
pub struct CachedCharAssetList {
    pub at_ms: u64,
    pub cha_id: String,
    pub list: Vec<CharAssetItem>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CharAssetItem {
    pub name: String,
    pub path: String,
    pub kind: String,
}

pub struct RuntimeState {
    pub pc_connected: bool,
    pub pc_last_seen: u64,
    pub bridge_version: String,
    pub plugin_version: Option<String>,
    pub generating: bool,
    pub native_request_pending_since: u64,
    pub native_request_dispatched: bool,
    pub direct_generating: bool,
    pub active_reroll: Option<Value>,
    pub last_completed_reroll: Option<Value>,
    pub last_direct_error: Option<Value>,
    pub last_direct_run: Option<Value>,
    pub last_ooc_event: Option<Value>,
    pub last_trigger_event: Option<Value>,
    pub catalog_version: u64,
    pub snapshot_version: u64,
    pub base_snapshot_seq: u64,
    pub catalog: Value,
    pub base_snapshot: Option<Value>,
    pub snapshot: Value,
    pub command_queue: VecDeque<QueuedCommand>,
}

impl Default for RuntimeState {
    fn default() -> Self {
        Self {
            pc_connected: false,
            pc_last_seen: 0,
            bridge_version: String::new(),
            plugin_version: None,
            generating: false,
            native_request_pending_since: 0,
            native_request_dispatched: false,
            direct_generating: false,
            active_reroll: None,
            last_completed_reroll: None,
            last_direct_error: None,
            last_direct_run: None,
            last_ooc_event: None,
            last_trigger_event: None,
            catalog_version: 0,
            snapshot_version: 0,
            base_snapshot_seq: 0,
            catalog: json!({
                "pcActiveCharIndex": -1,
                "pcActiveChatIndex": -1,
                "selectedPersona": 0,
                "params": { "temperature": 80, "maxContext": 8000, "maxResponse": 1000 },
                "characters": [],
                "modules": [],
                "personas": [],
            }),
            base_snapshot: None,
            snapshot: json!({
                "charName": "PC RisuAI 연결 대기 중...",
                "charIndex": -1,
                "chatIndex": -1,
                "chatName": "",
                "isPcActive": false,
                "totalMessages": 0,
                "chatModules": [],
                "backgroundHtml": "",
                "assetMap": {},
                "messages": [],
                "charContext": null,
            }),
            command_queue: VecDeque::new(),
        }
    }
}

impl RuntimeState {
    pub fn prune_command_queue(&mut self, now: u64) {
        self.command_queue
            .retain(|c| now.saturating_sub(c.created_at) <= CMD_TTL_MS);
        while self.command_queue.len() > CMD_MAX_LEN {
            self.command_queue.pop_front();
        }
    }

    pub fn queue_command(&mut self, cmd_type: &str, payload: Value, front: bool) {
        let now = now_ms();
        self.prune_command_queue(now);
        let cmd = QueuedCommand {
            id: random_hex(6),
            cmd_type: cmd_type.to_string(),
            payload: if payload.is_null() {
                Value::Object(Map::new())
            } else {
                payload
            },
            created_at: now,
        };
        if front {
            self.command_queue.push_front(cmd);
            while self.command_queue.len() > CMD_MAX_LEN {
                self.command_queue.pop_back();
            }
        } else {
            self.command_queue.push_back(cmd);
            while self.command_queue.len() > CMD_MAX_LEN {
                self.command_queue.pop_front();
            }
        }
    }
}

#[derive(Default)]
struct RpcInner {
    rpc_client_active: bool,
    pc_synced_once: bool,
    queue: VecDeque<Value>,
    waiters: VecDeque<oneshot::Sender<Vec<Value>>>,
    pending: HashMap<String, oneshot::Sender<Result<Value, String>>>,
}

pub struct RpcBroker {
    seq: AtomicU64,
    inner: Mutex<RpcInner>,
}

impl Default for RpcBroker {
    fn default() -> Self {
        Self::new()
    }
}

impl RpcBroker {
    pub fn new() -> Self {
        Self {
            seq: AtomicU64::new(0),
            inner: Mutex::new(RpcInner::default()),
        }
    }

    pub fn mark_client_active(&self) -> bool {
        let mut guard = self.inner.lock().expect("rpc lock poisoned");
        guard.rpc_client_active = true;
        let first = !guard.pc_synced_once;
        guard.pc_synced_once = true;
        first
    }

    pub fn is_connected(&self, pc_connected: bool, pc_last_seen: u64) -> bool {
        let active = self
            .inner
            .lock()
            .expect("rpc lock poisoned")
            .rpc_client_active;
        active && pc_connected && now_ms().saturating_sub(pc_last_seen) < 15_000
    }

    pub fn take_inline_calls(&self, max: usize) -> Vec<Value> {
        let mut guard = self.inner.lock().expect("rpc lock poisoned");
        if !guard.waiters.is_empty() || guard.queue.is_empty() {
            return Vec::new();
        }
        let n = max.min(guard.queue.len());
        guard.queue.drain(..n).collect()
    }

    pub async fn wait_for_calls(&self, timeout_ms: u64) -> Vec<Value> {
        let rx = {
            let mut guard = self.inner.lock().expect("rpc lock poisoned");
            if !guard.queue.is_empty() {
                let n = 64.min(guard.queue.len());
                return guard.queue.drain(..n).collect();
            }
            let (tx, rx) = oneshot::channel();
            guard.waiters.push_back(tx);
            rx
        };

        let mut rx = rx;
        match tokio::time::timeout(Duration::from_millis(timeout_ms), &mut rx).await {
            Ok(calls) => calls.unwrap_or_default(),
            Err(_) => {
                // Calls handed over in the instant the wait ran out must still reach the PC, or
                // they would sit unanswered until their own timeout.
                rx.close();
                rx.try_recv().unwrap_or_default()
            }
        }
    }

    fn flush_waiters_locked(guard: &mut RpcInner) {
        while !guard.queue.is_empty() {
            let Some(waiter) = guard.waiters.pop_front() else {
                break;
            };
            if waiter.is_closed() {
                continue;
            }
            let n = 64.min(guard.queue.len());
            let batch: Vec<Value> = guard.queue.drain(..n).collect();
            if let Err(unsent) = waiter.send(batch) {
                // Receiver dropped right as we sent: push back to front so nothing is lost.
                for item in unsent.into_iter().rev() {
                    guard.queue.push_front(item);
                }
            }
        }
    }

    pub async fn invoke(
        &self,
        pc_connected: bool,
        pc_last_seen: u64,
        op: &str,
        args: Vec<Value>,
        timeout: Duration,
    ) -> Result<Value, String> {
        if !self.is_connected(pc_connected, pc_last_seen) {
            return Err("PC RisuAI 브릿지 RPC가 연결되어 있지 않습니다.".to_string());
        }

        let seq = self.seq.fetch_add(1, Ordering::Relaxed) + 1;
        let id = format!("rpc_{seq}_{}", now_ms());
        let (tx, rx) = oneshot::channel();

        {
            let mut guard = self.inner.lock().expect("rpc lock poisoned");
            guard.pending.insert(id.clone(), tx);
            guard
                .queue
                .push_back(json!({ "id": id, "op": op, "args": args }));
            Self::flush_waiters_locked(&mut guard);
        }

        match tokio::time::timeout(timeout, rx).await {
            Ok(Ok(res)) => res,
            Ok(Err(_)) => Err(format!("Host RPC cancelled: {op}")),
            Err(_) => {
                let mut guard = self.inner.lock().expect("rpc lock poisoned");
                guard.pending.remove(&id);
                guard
                    .queue
                    .retain(|v| v.get("id").and_then(|x| x.as_str()) != Some(&id));
                Err(format!("Host RPC timeout: {op}"))
            }
        }
    }

    pub fn deliver_results(&self, results: Vec<Value>) {
        let mut guard = self.inner.lock().expect("rpc lock poisoned");
        for item in results {
            let Some(id) = item.get("id").and_then(|v| v.as_str()) else {
                continue;
            };
            let Some(tx) = guard.pending.remove(id) else {
                continue;
            };
            let ok = item.get("ok").and_then(|v| v.as_bool()).unwrap_or(false);
            if ok {
                let val = item.get("value").cloned().unwrap_or(Value::Null);
                let _ = tx.send(Ok(val));
            } else {
                let msg = item
                    .get("error")
                    .and_then(|v| v.as_str())
                    .unwrap_or("PC Host RPC error")
                    .to_string();
                let _ = tx.send(Err(msg));
            }
        }
    }

    pub fn shutdown(&self) {
        let mut guard = self.inner.lock().expect("rpc lock poisoned");
        while let Some(waiter) = guard.waiters.pop_front() {
            let _ = waiter.send(Vec::new());
        }
        for (_, tx) in guard.pending.drain() {
            let _ = tx.send(Err("Server shutting down".to_string()));
        }
        guard.queue.clear();
    }
}

#[derive(Default)]
pub struct AssetManager {
    pub asset_store_order: VecDeque<String>,
    pub asset_store: HashMap<String, CachedAsset>,
    pub asset_store_bytes: usize,
    pub pc_ref_order: VecDeque<String>,
    pub pc_ref_map: HashMap<String, PcAssetRef>,
    pub thumb_order: VecDeque<String>,
    pub thumb_cache: HashMap<String, CachedAsset>,
    pub thumb_bytes: usize,
    pub custom_thumb_mem: HashMap<String, CachedAsset>,
    pub char_asset_list_cache: HashMap<usize, CachedCharAssetList>,
    pub char_main_image_cache: HashMap<String, String>,
}

impl AssetManager {
    pub fn put_asset(&mut self, id: &str, buf: Vec<u8>, mime: String) {
        if id.is_empty() || buf.is_empty() || mime.is_empty() {
            return;
        }
        if self.asset_store.contains_key(id) {
            self.asset_store_order.retain(|k| k != id);
            self.asset_store_order.push_back(id.to_string());
            return;
        }
        if buf.len() > ASSET_STORE_MAX_BYTES {
            return;
        }
        while self.asset_store.len() >= ASSET_STORE_MAX_ITEMS
            || self.asset_store_bytes + buf.len() > ASSET_STORE_MAX_BYTES
        {
            let Some(oldest) = self.asset_store_order.pop_front() else {
                break;
            };
            if let Some(removed) = self.asset_store.remove(&oldest) {
                self.asset_store_bytes = self.asset_store_bytes.saturating_sub(removed.buf.len());
            }
        }
        self.asset_store_bytes += buf.len();
        self.asset_store_order.push_back(id.to_string());
        self.asset_store
            .insert(id.to_string(), CachedAsset { buf, mime });
    }

    pub fn put_thumb(&mut self, key: &str, buf: Vec<u8>, mime: String) {
        if key.is_empty() || buf.is_empty() || buf.len() > THUMB_CACHE_MAX_BYTES {
            return;
        }
        if self.thumb_cache.contains_key(key) {
            self.thumb_order.retain(|k| k != key);
            self.thumb_order.push_back(key.to_string());
            return;
        }
        while self.thumb_cache.len() >= THUMB_CACHE_MAX_ITEMS
            || self.thumb_bytes + buf.len() > THUMB_CACHE_MAX_BYTES
        {
            let Some(oldest) = self.thumb_order.pop_front() else {
                break;
            };
            if let Some(removed) = self.thumb_cache.remove(&oldest) {
                self.thumb_bytes = self.thumb_bytes.saturating_sub(removed.buf.len());
            }
        }
        self.thumb_bytes += buf.len();
        self.thumb_order.push_back(key.to_string());
        self.thumb_cache
            .insert(key.to_string(), CachedAsset { buf, mime });
    }

    pub fn register_pc_ref(&mut self, hmac_key: &[u8; 32], ref_str: &str) -> String {
        let (id_input, entry) = if let Some(rest) = ref_str.strip_prefix("pcpath:") {
            let p = rest.trim();
            if p.is_empty() {
                return String::new();
            }
            (format!("pcpath:{p}"), PcAssetRef::PcPath(p.to_string()))
        } else if let Some(rest) = ref_str.strip_prefix("pcinlay:") {
            let id = rest.trim();
            if id.is_empty() {
                return String::new();
            }
            (format!("pcinlay:{id}"), PcAssetRef::PcInlay(id.to_string()))
        } else {
            return ref_str.to_string();
        };

        let id = hmac_hex_32(hmac_key, &[id_input.as_bytes()]);
        if self.pc_ref_map.contains_key(&id) {
            self.pc_ref_order.retain(|k| k != &id);
        } else if self.pc_ref_map.len() >= PC_ASSET_REF_MAX_ITEMS {
            if let Some(oldest) = self.pc_ref_order.pop_front() {
                self.pc_ref_map.remove(&oldest);
            }
        }
        self.pc_ref_order.push_back(id.clone());
        self.pc_ref_map.insert(id.clone(), entry);
        format!("/api/asset/{id}")
    }

    pub fn store_data_uri(&mut self, hmac_key: &[u8; 32], data_uri: &str) -> String {
        let Some((mime, buf)) = parse_data_image_uri(data_uri) else {
            return data_uri.to_string();
        };
        let prefix = format!("{mime}:");
        let id = hmac_hex_32(hmac_key, &[prefix.as_bytes(), &buf]);
        self.put_asset(&id, buf, mime);
        format!("/api/asset/{id}")
    }

    pub fn externalize_snapshot(&mut self, hmac_key: &[u8; 32], snap: &Value) -> Value {
        let Some(obj) = snap.as_object() else {
            return snap.clone();
        };
        let mut next_snap = obj.clone();
        let mut next_map = Map::new();

        if let Some(amap) = obj.get("assetMap").and_then(|v| v.as_object()) {
            for (k, v) in amap {
                let next_v = match v.as_str() {
                    Some(s) if s.starts_with("data:image/") => {
                        Value::String(self.store_data_uri(hmac_key, s))
                    }
                    Some(s) if s.starts_with("pcpath:") || s.starts_with("pcinlay:") => {
                        Value::String(self.register_pc_ref(hmac_key, s))
                    }
                    _ => v.clone(),
                };
                next_map.insert(k.clone(), next_v);
            }
        }

        if let Some(msgs) = obj.get("messages").and_then(|v| v.as_array()) {
            let next_msgs: Vec<Value> = msgs
                .iter()
                .map(|msg| {
                    let Some(m_obj) = msg.as_object() else {
                        return msg.clone();
                    };
                    let Some(imgs) = m_obj.get("images").and_then(|v| v.as_array()) else {
                        return msg.clone();
                    };
                    if imgs.is_empty() {
                        return msg.clone();
                    }
                    let next_imgs: Vec<Value> = imgs
                        .iter()
                        .map(|im| {
                            let s = im.as_str().unwrap_or("");
                            if let Some(inner) = s
                                .strip_prefix("[[RSASSET:")
                                .and_then(|x| x.strip_suffix("]]"))
                            {
                                if let Some(hit) = next_map.get(inner) {
                                    return hit.clone();
                                }
                                return Value::String(s.to_string());
                            }
                            if s.starts_with("data:image/") {
                                return Value::String(self.store_data_uri(hmac_key, s));
                            }
                            if s.starts_with("pcpath:") || s.starts_with("pcinlay:") {
                                return Value::String(self.register_pc_ref(hmac_key, s));
                            }
                            Value::String(s.to_string())
                        })
                        .collect();
                    let mut m_clone = m_obj.clone();
                    m_clone.insert("images".to_string(), Value::Array(next_imgs));
                    Value::Object(m_clone)
                })
                .collect();
            next_snap.insert("messages".to_string(), Value::Array(next_msgs));
        } else {
            next_snap.insert("messages".to_string(), Value::Array(Vec::new()));
        }

        next_snap.insert("assetMap".to_string(), Value::Object(next_map));
        Value::Object(next_snap)
    }
}

pub fn parse_data_image_uri(data_uri: &str) -> Option<(String, Vec<u8>)> {
    let rest = data_uri.strip_prefix("data:")?;
    let (meta, b64) = rest.split_once(',')?;
    let mime = meta.strip_suffix(";base64")?.trim().to_ascii_lowercase();
    if !mime.starts_with("image/") {
        return None;
    }
    let cleaned: String = b64.chars().filter(|c| !c.is_whitespace()).collect();
    let buf = base64::engine::general_purpose::STANDARD
        .decode(cleaned)
        .ok()?;
    if buf.is_empty() {
        return None;
    }
    Some((mime, buf))
}

#[derive(Clone)]
pub struct DirectRunHandle {
    pub id: String,
    pub kind: String,
    pub started_at: u64,
    pub cancel_tx: watch::Sender<bool>,
    pub cancel_rx: watch::Receiver<bool>,
}

#[derive(Clone, Debug)]
struct ActivityEntry {
    id: u64,
    kind: String,
    stage: String,
    step: u64,
    total: u64,
    name: String,
    phase: String,
    started_at: u64,
}

#[derive(Clone, Debug)]
struct RecentActivityEntry {
    id: u64,
    kind: String,
    stage: String,
    step: u64,
    total: u64,
    name: String,
    phase: String,
    ended_at: u64,
}

#[derive(Clone, Debug)]
struct LiveGeneration {
    id: u64,
    active: bool,
    status: String,
    source: String,
    provider: String,
    profile_name: String,
    provider_type: String,
    model: String,
    output_tokens: u64,
    token_estimated: bool,
    started_at: u64,
    first_token_at: u64,
    ended_at: u64,
    error: String,
    last_broadcast_ms: u64,
}

#[derive(Default)]
struct ActivityInner {
    seq: u64,
    next_id: u64,
    active_map: BTreeMap<u64, ActivityEntry>,
    recent_list: Vec<RecentActivityEntry>,
    generation: Option<LiveGeneration>,
    cleanup_handle: Option<tokio::task::AbortHandle>,
    gen_cleanup_handle: Option<tokio::task::AbortHandle>,
}

pub struct ActivityTracker {
    inner: Mutex<ActivityInner>,
    tx: broadcast::Sender<Value>,
}

impl ActivityTracker {
    pub fn new() -> Arc<Self> {
        let (tx, _) = broadcast::channel(64);
        Arc::new(Self {
            inner: Mutex::new(ActivityInner::default()),
            tx,
        })
    }

    pub fn subscribe(&self) -> broadcast::Receiver<Value> {
        self.tx.subscribe()
    }

    fn build_generation_locked(inner: &ActivityInner, now: u64) -> Value {
        let Some(ref g) = inner.generation else {
            return Value::Null;
        };
        if !g.active && g.ended_at > 0 && now.saturating_sub(g.ended_at) > 5000 {
            return Value::Null;
        }
        let end_ref = if g.active {
            now
        } else if g.ended_at > 0 {
            g.ended_at
        } else {
            now
        };
        let elapsed_ms = end_ref.saturating_sub(g.started_at);
        let rate_win = if g.first_token_at > 0 {
            end_ref.saturating_sub(g.first_token_at).max(200)
        } else {
            elapsed_ms.max(250)
        };
        let tok_per_sec = if g.output_tokens > 0 {
            (((g.output_tokens as f64) / ((rate_win as f64) / 1000.0)) * 10.0).round() / 10.0
        } else {
            0.0
        };
        json!({
            "id": g.id,
            "active": g.active,
            "status": g.status,
            "source": g.source,
            "provider": g.provider,
            "profileName": g.profile_name,
            "providerType": g.provider_type,
            "model": g.model,
            "outputTokens": g.output_tokens,
            "tokenEstimated": g.token_estimated,
            "tokPerSec": tok_per_sec,
            "startedAt": g.started_at,
            "firstTokenAt": g.first_token_at,
            "endedAt": g.ended_at,
            "elapsedMs": elapsed_ms,
            "error": g.error,
        })
    }

    fn build_snapshot_locked(inner: &mut ActivityInner, now: u64) -> Value {
        inner
            .recent_list
            .retain(|x| now.saturating_sub(x.ended_at) < 1400);
        let active: Vec<Value> = inner
            .active_map
            .values()
            .map(|e| {
                json!({
                    "id": e.id,
                    "kind": e.kind,
                    "stage": e.stage,
                    "step": e.step,
                    "total": e.total,
                    "name": e.name,
                    "phase": e.phase,
                    "startedAt": e.started_at,
                })
            })
            .collect();
        let start = inner.recent_list.len().saturating_sub(4);
        let recent: Vec<Value> = inner.recent_list[start..]
            .iter()
            .map(|e| {
                json!({
                    "id": e.id,
                    "kind": e.kind,
                    "stage": e.stage,
                    "step": e.step,
                    "total": e.total,
                    "name": e.name,
                    "phase": e.phase,
                    "endedAt": e.ended_at,
                })
            })
            .collect();
        let generation = Self::build_generation_locked(inner, now);
        json!({
            "seq": inner.seq,
            "active": active,
            "recent": recent,
            "generation": generation,
        })
    }

    pub fn snapshot(&self) -> Value {
        let now = now_ms();
        let mut inner = self.inner.lock().unwrap();
        Self::build_snapshot_locked(&mut inner, now)
    }

    pub fn live_generation_snapshot(&self) -> Value {
        let now = now_ms();
        let inner = self.inner.lock().unwrap();
        Self::build_generation_locked(&inner, now)
    }

    fn schedule_recent_cleanup(self: &Arc<Self>) {
        let Ok(rt) = tokio::runtime::Handle::try_current() else {
            return;
        };
        let weak = Arc::downgrade(self);
        let handle = rt
            .spawn(async move {
                loop {
                    tokio::time::sleep(Duration::from_millis(1450)).await;
                    let Some(tracker) = weak.upgrade() else {
                        break;
                    };
                    let (snap_opt, again) = {
                        let now = now_ms();
                        let mut inner = tracker.inner.lock().unwrap();
                        inner.cleanup_handle = None;
                        inner.seq += 1;
                        let snap = Self::build_snapshot_locked(&mut inner, now);
                        let has_recent = !inner.recent_list.is_empty();
                        (Some(snap), has_recent)
                    };
                    if let Some(snap) = snap_opt {
                        let _ = tracker.tx.send(snap);
                    }
                    if !again {
                        break;
                    }
                }
            })
            .abort_handle();
        let mut inner = self.inner.lock().unwrap();
        if let Some(prev) = inner.cleanup_handle.replace(handle) {
            prev.abort();
        }
    }

    pub fn begin_activity(
        &self,
        kind: &str,
        stage: &str,
        step: u64,
        total: u64,
        name: &str,
        phase: &str,
    ) -> String {
        let now = now_ms();
        let (id, snap) = {
            let mut inner = self.inner.lock().unwrap();
            inner.next_id += 1;
            let id = inner.next_id;
            inner.active_map.insert(
                id,
                ActivityEntry {
                    id,
                    kind: if kind.is_empty() {
                        "plugin_hook".to_string()
                    } else {
                        kind.to_string()
                    },
                    stage: stage.to_string(),
                    step,
                    total,
                    name: if name.is_empty() {
                        "플러그인".to_string()
                    } else {
                        name.to_string()
                    },
                    phase: phase.to_string(),
                    started_at: now,
                },
            );
            inner.seq += 1;
            (id, Self::build_snapshot_locked(&mut inner, now))
        };
        let _ = self.tx.send(snap);
        id.to_string()
    }

    pub fn update_activity(&self, id_str: &str, phase: Option<&str>, name: Option<&str>) {
        let Ok(id) = id_str.parse::<u64>() else {
            return;
        };
        let now = now_ms();
        let snap = {
            let mut inner = self.inner.lock().unwrap();
            let Some(cur) = inner.active_map.get_mut(&id) else {
                return;
            };
            if let Some(p) = phase {
                cur.phase = p.to_string();
            }
            if let Some(n) = name.filter(|s| !s.is_empty()) {
                cur.name = n.to_string();
            }
            inner.seq += 1;
            Self::build_snapshot_locked(&mut inner, now)
        };
        let _ = self.tx.send(snap);
    }

    pub fn end_activity(self: &Arc<Self>, id_opt: Option<&str>) {
        let Some(id) = id_opt.and_then(|s| s.parse::<u64>().ok()) else {
            return;
        };
        let now = now_ms();
        let (snap, need_cleanup) = {
            let mut inner = self.inner.lock().unwrap();
            let Some(removed) = inner.active_map.remove(&id) else {
                return;
            };
            inner.recent_list.push(RecentActivityEntry {
                id: removed.id,
                kind: removed.kind,
                stage: removed.stage,
                step: removed.step,
                total: removed.total,
                name: removed.name,
                phase: removed.phase,
                ended_at: now,
            });
            if inner.recent_list.len() > 10 {
                let drop_n = inner.recent_list.len() - 10;
                inner.recent_list.drain(..drop_n);
            }
            inner.seq += 1;
            let snap = Self::build_snapshot_locked(&mut inner, now);
            let need_cleanup = !inner.recent_list.is_empty() && inner.cleanup_handle.is_none();
            (snap, need_cleanup)
        };
        let _ = self.tx.send(snap);
        if need_cleanup {
            self.schedule_recent_cleanup();
        }
    }
}

struct ActivityGenerationTracker(Arc<ActivityTracker>);

impl GenerationTracker for ActivityGenerationTracker {
    fn begin_generation(&self, info: GenerationStartInfo) -> u64 {
        let now = now_ms();
        let (id, snap) = {
            let mut inner = self.0.inner.lock().unwrap();
            if let Some(prev) = inner.gen_cleanup_handle.take() {
                prev.abort();
            }
            inner.next_id += 1;
            let id = inner.next_id;
            inner.generation = Some(LiveGeneration {
                id,
                active: true,
                status: "generating".to_string(),
                source: if info.source.is_empty() {
                    "llm".to_string()
                } else {
                    info.source
                },
                provider: if info.provider.is_empty() {
                    "LLM".to_string()
                } else {
                    info.provider
                },
                profile_name: info.profile_name,
                provider_type: info.provider_type,
                model: info.model,
                output_tokens: 0,
                token_estimated: true,
                started_at: now,
                first_token_at: 0,
                ended_at: 0,
                error: String::new(),
                last_broadcast_ms: now,
            });
            inner.seq += 1;
            (id, ActivityTracker::build_snapshot_locked(&mut inner, now))
        };
        let _ = self.0.tx.send(snap);
        id
    }

    fn progress_generation(&self, id: u64, text: &str, model: Option<&str>, usage: Option<&Value>) {
        let now = now_ms();
        let snap_opt = {
            let mut inner = self.0.inner.lock().unwrap();
            let Some(ref mut g) = inner.generation else {
                return;
            };
            if g.id != id || !g.active {
                return;
            }
            if let Some(m) = model.filter(|s| !s.is_empty()) {
                g.model = m.to_string();
            }
            if let Some(exact) = extract_completion_tokens(usage).filter(|&n| n > 0) {
                g.output_tokens = exact;
                g.token_estimated = false;
            } else if !text.is_empty() {
                let est = estimate_output_tokens(text);
                if est > g.output_tokens {
                    g.output_tokens = est;
                    g.token_estimated = true;
                }
            }
            if g.first_token_at == 0 && (g.output_tokens > 0 || !text.is_empty()) {
                g.first_token_at = now;
            }
            if now.saturating_sub(g.last_broadcast_ms) >= 250 {
                g.last_broadcast_ms = now;
                inner.seq += 1;
                Some(ActivityTracker::build_snapshot_locked(&mut inner, now))
            } else {
                None
            }
        };
        if let Some(snap) = snap_opt {
            let _ = self.0.tx.send(snap);
        }
    }

    fn end_generation(
        &self,
        id: u64,
        ok: bool,
        text: &str,
        model: Option<&str>,
        usage: Option<&Value>,
        error: &str,
    ) {
        let now = now_ms();
        let snap = {
            let mut inner = self.0.inner.lock().unwrap();
            if let Some(prev) = inner.gen_cleanup_handle.take() {
                prev.abort();
            }
            let Some(ref mut g) = inner.generation else {
                return;
            };
            if g.id != id || !g.active {
                return;
            }
            if let Some(m) = model.filter(|s| !s.is_empty()) {
                g.model = m.to_string();
            }
            if let Some(exact) = extract_completion_tokens(usage).filter(|&n| n > 0) {
                g.output_tokens = exact;
                g.token_estimated = false;
            } else if !text.is_empty() {
                let est = estimate_output_tokens(text);
                if est > g.output_tokens {
                    g.output_tokens = est;
                    g.token_estimated = true;
                }
            }
            g.active = false;
            g.ended_at = now;
            g.status = if ok {
                "done".to_string()
            } else {
                "error".to_string()
            };
            g.error = if ok {
                String::new()
            } else if error.is_empty() {
                "요청 오류".to_string()
            } else {
                error.to_string()
            };
            inner.seq += 1;
            ActivityTracker::build_snapshot_locked(&mut inner, now)
        };
        let _ = self.0.tx.send(snap);

        if let Ok(rt) = tokio::runtime::Handle::try_current() {
            let weak = Arc::downgrade(&self.0);
            let handle = rt
                .spawn(async move {
                    tokio::time::sleep(Duration::from_millis(5100)).await;
                    let Some(tracker) = weak.upgrade() else {
                        return;
                    };
                    let snap_opt = {
                        let now = now_ms();
                        let mut inner = tracker.inner.lock().unwrap();
                        inner.gen_cleanup_handle = None;
                        if inner
                            .generation
                            .as_ref()
                            .is_some_and(|g| g.id == id && !g.active)
                        {
                            inner.generation = None;
                            inner.seq += 1;
                            Some(ActivityTracker::build_snapshot_locked(&mut inner, now))
                        } else {
                            None
                        }
                    };
                    if let Some(snap) = snap_opt {
                        let _ = tracker.tx.send(snap);
                    }
                })
                .abort_handle();
            let mut inner = self.0.inner.lock().unwrap();
            if inner
                .generation
                .as_ref()
                .is_some_and(|g| g.id == id && !g.active)
            {
                if let Some(prev) = inner.gen_cleanup_handle.replace(handle) {
                    prev.abort();
                }
            } else {
                handle.abort();
            }
        }
    }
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
        let llm = Arc::new(LlmClient::with_generation_tracker(Arc::new(
            ActivityGenerationTracker(activity.clone()),
        )));
        let translations_path = opts.root_dir.join(TRANSLATIONS_FILE);

        let state = Arc::new_cyclic(|weak: &Weak<Self>| {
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

    pub async fn aux_profile(&self) -> Option<ModelProfile> {
        let cfg = self.config.read().await;
        let aux_id = cfg.aux_profile_id.trim();
        if aux_id.is_empty() || aux_id == "inherit" {
            return None;
        }
        cfg.profiles.iter().find(|p| p.id == aux_id).cloned()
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
        let cfg = self.config.read().await;
        if cfg.profiles.is_empty() {
            return None;
        }
        cfg.profiles
            .iter()
            .find(|p| p.id == cfg.active_profile_id)
            .cloned()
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
