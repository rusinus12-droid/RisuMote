// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! Plugin persistence stores, read caches, GUI instance overlays, VM object URLs, downloads, and IPC outbox.

use std::collections::{HashMap, HashSet, VecDeque};
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use futures_util::future::{FutureExt, Shared};
use rand::RngCore;
use risumote_core::atomic_fs::{resolve_read_file, write_atomic_private};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use crate::header::{parse_plugin_header, sanitize_download_filename};
use crate::types::{BoxFuture, CustomPluginEntry, VmBlobEntry, VmDownloadEntry};

pub const READ_CACHE_TTL_MS: u64 = 800;
pub const READ_CACHE_MAX_ENTRIES: usize = 512;
pub const GUI_OVERLAY_MAX_INSTANCES: usize = 32;
pub const VM_OBJECT_URL_MAX: usize = 2048;
pub const VM_OBJECT_URL_MAX_BYTES: usize = 256 * 1024 * 1024;
pub const VM_OBJECT_URL_REVOKED_GRACE_MS: u64 = 120_000;
const TRANSPARENT_GIF_DATA_URI: &str =
    "data:image/gif;base64,R0lGODlhAQABAIAAAAAAAP///yH5BAEAAAAALAAAAAABAAEAAAIBRAA7";
pub const VM_DOWNLOAD_MAX: usize = 16;
pub const VM_DOWNLOAD_TTL_MS: u64 = 5 * 60 * 1000;
pub const VM_DOWNLOAD_MAX_BYTES: usize = 64 * 1024 * 1024;
pub const VM_MOCK_ORIGIN: &str = "https://risuai.local";

fn replace_unresolved_vm_blob_tokens(input: &str) -> String {
    const PREFIXES: &[&str] = &["blob:risumote:", "blob:risustand:", "blob:nodedata:"];
    let mut result = String::with_capacity(input.len());
    let mut rest = input;
    loop {
        let mut earliest: Option<(usize, usize)> = None;
        for &pfx in PREFIXES {
            if let Some(pos) = rest.find(pfx) {
                if earliest.is_none_or(|(best_pos, _)| pos < best_pos) {
                    earliest = Some((pos, pfx.len()));
                }
            }
        }
        let Some((pos, prefix_len)) = earliest else {
            break;
        };
        result.push_str(&rest[..pos]);
        let after_pos = &rest[pos..];
        let tail = &after_pos[prefix_len..];
        let id_len = tail
            .find(|c: char| !(c.is_ascii_hexdigit() || c == '-'))
            .unwrap_or(tail.len());
        if id_len > 0 {
            result.push_str(TRANSPARENT_GIF_DATA_URI);
            rest = &tail[id_len..];
        } else {
            result.push_str(&after_pos[..prefix_len]);
            rest = tail;
        }
    }
    result.push_str(rest);
    result
}

pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

pub fn random_hex_16() -> String {
    let mut b = [0u8; 16];
    rand::thread_rng().fill_bytes(&mut b);
    hex::encode(b)
}

pub fn new_uuid_v4() -> String {
    let mut b = [0u8; 16];
    rand::thread_rng().fill_bytes(&mut b);
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    format!(
        "{:02x}{:02x}{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7], b[8], b[9], b[10], b[11], b[12], b[13], b[14], b[15]
    )
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DirtyStoreOp {
    pub store_kind: String,
    pub key: String,
    pub op: String, // "set" | "remove" | "clear"
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct RuntimeLedgerRecord {
    #[serde(deserialize_with = "risumote_core::lenient_serde::string_or_default")]
    pub plugin_name: String,
    #[serde(deserialize_with = "risumote_core::lenient_serde::u64_or_default")]
    pub before_request_runs: u64,
    #[serde(deserialize_with = "risumote_core::lenient_serde::u64_or_default")]
    pub body_intercepter_runs: u64,
    #[serde(deserialize_with = "risumote_core::lenient_serde::u64_or_default")]
    pub after_request_runs: u64,
    #[serde(deserialize_with = "risumote_core::lenient_serde::u64_or_default")]
    pub output_runs: u64,
    #[serde(deserialize_with = "risumote_core::lenient_serde::u64_or_default")]
    pub storage_reads: u64,
    #[serde(deserialize_with = "risumote_core::lenient_serde::u64_or_default")]
    pub storage_writes: u64,
    #[serde(deserialize_with = "risumote_core::lenient_serde::u64_or_default")]
    pub storage_errors: u64,
    #[serde(deserialize_with = "risumote_core::lenient_serde::u64_or_default")]
    pub last_before_request_at: u64,
    #[serde(deserialize_with = "risumote_core::lenient_serde::u64_or_default")]
    pub last_body_intercepter_at: u64,
    #[serde(deserialize_with = "risumote_core::lenient_serde::u64_or_default")]
    pub last_after_request_at: u64,
    #[serde(deserialize_with = "risumote_core::lenient_serde::u64_or_default")]
    pub last_output_at: u64,
    #[serde(deserialize_with = "risumote_core::lenient_serde::u64_or_default")]
    pub last_storage_write_at: u64,
    #[serde(deserialize_with = "risumote_core::lenient_serde::string_or_default")]
    pub last_storage_error: String,
    #[serde(deserialize_with = "risumote_core::lenient_serde::vec_string_or_default")]
    pub recent_storage_keys: Vec<String>,
    pub last_after_request: Option<Value>,
    pub last_output: Option<Value>,
    #[serde(deserialize_with = "risumote_core::lenient_serde::vec_value_or_default")]
    pub history: Vec<Value>,
}

impl RuntimeLedgerRecord {
    pub fn new(plugin_name: &str) -> Self {
        Self {
            plugin_name: plugin_name.to_string(),
            before_request_runs: 0,
            body_intercepter_runs: 0,
            after_request_runs: 0,
            output_runs: 0,
            storage_reads: 0,
            storage_writes: 0,
            storage_errors: 0,
            last_before_request_at: 0,
            last_body_intercepter_at: 0,
            last_after_request_at: 0,
            last_output_at: 0,
            last_storage_write_at: 0,
            last_storage_error: String::new(),
            recent_storage_keys: Vec::new(),
            last_after_request: None,
            last_output: None,
            history: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GuiIpcEvent {
    pub seq: u64,
    pub target_plugin: String,
    pub channel: String,
    pub message: Value,
    pub sender: String,
    pub at: u64,
}

#[derive(Debug, Clone)]
pub struct GuiOverlayEntry {
    pub op: String, // "set" | "remove"
    pub value: Value,
}

#[derive(Debug, Clone)]
pub struct ReadCacheEntry {
    pub at_ms: u64,
    pub val: Value,
}

/// A host read several callers may be waiting on.
pub type SharedRead = Shared<BoxFuture<'static, Result<Value, String>>>;

pub struct PluginStorageState {
    pub plugins_path: Option<PathBuf>,
    pub storage_path: Option<PathBuf>,
    pub ledger_path: Option<PathBuf>,
    pub persist_disabled: bool,

    pub fallback_plugin_store: HashMap<String, String>,
    pub fallback_safe_local: HashMap<String, String>,
    pub fallback_local_plugin: HashMap<String, Value>,
    pub web_local_store: HashMap<String, String>,
    pub web_session_store: HashMap<String, String>,

    pub dirty_store_ops: HashMap<String, DirtyStoreOp>,
    pub dirty_store_order: VecDeque<String>,

    pub rpc_read_cache: HashMap<String, ReadCacheEntry>,
    pub rpc_read_order: VecDeque<String>,
    rpc_read_inflight: HashMap<String, (u64, SharedRead)>,
    rpc_read_token: u64,

    pub gui_overlays: HashMap<String, HashMap<String, GuiOverlayEntry>>,
    pub gui_overlay_order: VecDeque<String>,

    pub vm_object_urls: HashMap<String, String>, // blob_url -> id
    pub vm_object_url_ids: HashMap<String, VmBlobEntry>, // id -> entry
    pub vm_object_url_order: VecDeque<String>,   // blob_url order
    pub vm_object_url_revoked: HashMap<String, u64>, // blob_url -> revoked_at_ms

    pub vm_downloads: HashMap<String, VmDownloadEntry>,
    pub vm_download_order: VecDeque<String>,

    pub fallback_asset_store: HashMap<String, Vec<u8>>,
    pub fallback_inlay_store: HashMap<String, Value>,
    pub fallback_char_cache: HashMap<isize, Value>,

    pub runtime_ledger: HashMap<String, RuntimeLedgerRecord>,
    pub runtime_recall_seq: u64,
    pub runtime_turn_run_seq: u64,

    pub gui_ipc_outbox: VecDeque<GuiIpcEvent>,
    pub gui_ipc_seq: u64,

    pub storage_dirty: bool,
    pub ledger_dirty: bool,
}

impl PluginStorageState {
    pub fn new(
        plugins_path: Option<PathBuf>,
        storage_path: Option<PathBuf>,
        ledger_path: Option<PathBuf>,
        persist_disabled: bool,
    ) -> Self {
        let mut st = Self {
            plugins_path,
            storage_path,
            ledger_path,
            persist_disabled,
            fallback_plugin_store: HashMap::new(),
            fallback_safe_local: HashMap::new(),
            fallback_local_plugin: HashMap::new(),
            web_local_store: HashMap::new(),
            web_session_store: HashMap::new(),
            dirty_store_ops: HashMap::new(),
            dirty_store_order: VecDeque::new(),
            rpc_read_cache: HashMap::new(),
            rpc_read_order: VecDeque::new(),
            rpc_read_inflight: HashMap::new(),
            rpc_read_token: 0,
            gui_overlays: HashMap::new(),
            gui_overlay_order: VecDeque::new(),
            vm_object_urls: HashMap::new(),
            vm_object_url_ids: HashMap::new(),
            vm_object_url_order: VecDeque::new(),
            vm_object_url_revoked: HashMap::new(),
            vm_downloads: HashMap::new(),
            vm_download_order: VecDeque::new(),
            fallback_asset_store: HashMap::new(),
            fallback_inlay_store: HashMap::new(),
            fallback_char_cache: HashMap::new(),
            runtime_ledger: HashMap::new(),
            runtime_recall_seq: 0,
            runtime_turn_run_seq: 0,
            gui_ipc_outbox: VecDeque::new(),
            gui_ipc_seq: 0,
            storage_dirty: false,
            ledger_dirty: false,
        };
        st.load_storage_from_disk();
        st.load_ledger_from_disk();
        st
    }

    pub fn load_custom_plugins(&self) -> Vec<CustomPluginEntry> {
        if self.persist_disabled {
            return Vec::new();
        }
        let Some(ref path) = self.plugins_path else {
            return Vec::new();
        };
        let read_path = resolve_read_file(path);
        if !read_path.exists() {
            return Vec::new();
        }
        let Ok(raw) = fs::read_to_string(&read_path) else {
            return Vec::new();
        };
        let parsed_arr = match serde_json::from_str::<Value>(&raw) {
            Ok(Value::Array(arr)) => arr,
            Ok(_) => {
                tracing::warn!(path = %path.display(), "custom plugins JSON is not an array");
                return Vec::new();
            }
            Err(e) => {
                tracing::warn!(error = %e, path = %path.display(), "parse custom plugins failed");
                return Vec::new();
            }
        };
        let mut out = Vec::new();
        for (idx, item) in parsed_arr.into_iter().enumerate() {
            if !item.is_object() {
                continue;
            }
            match serde_json::from_value::<CustomPluginEntry>(item) {
                Ok(mut p) => {
                    if p.name.is_empty() {
                        continue;
                    }
                    if p.header.is_none() {
                        p.header = Some(parse_plugin_header(&p.script, &p.name));
                    }
                    out.push(p);
                }
                Err(e) => {
                    tracing::warn!(index = idx, error = %e, path = %path.display(), "skip malformed custom plugin entry");
                }
            }
        }
        out
    }

    pub fn save_custom_plugins(&self, plugins: &[CustomPluginEntry]) {
        if self.persist_disabled {
            return;
        }
        let Some(ref path) = self.plugins_path else {
            return;
        };
        if let Ok(text) = serde_json::to_string_pretty(plugins) {
            if let Err(e) = write_atomic_private(path, text.as_bytes()) {
                tracing::warn!(error = %e, path = %path.display(), "save custom plugins failed");
            }
        }
    }

    fn load_storage_from_disk(&mut self) {
        if self.persist_disabled {
            return;
        }
        let Some(ref path) = self.storage_path else {
            return;
        };
        let read_path = resolve_read_file(path);
        if !read_path.exists() {
            return;
        }
        let Ok(raw) = fs::read_to_string(&read_path) else {
            return;
        };
        let Ok(parsed) = serde_json::from_str::<Value>(&raw) else {
            return;
        };
        let Some(obj) = parsed.as_object() else {
            return;
        };
        if let Some(m) = obj.get("webLocal").and_then(Value::as_object) {
            for (k, v) in m {
                self.web_local_store
                    .insert(k.clone(), value_to_plain_str(v));
            }
        }
        if let Some(m) = obj.get("fallbackPluginStore").and_then(Value::as_object) {
            for (k, v) in m {
                let s = v.as_str().unwrap_or("null").to_string();
                self.fallback_plugin_store.insert(k.clone(), s);
            }
        }
        if let Some(m) = obj.get("fallbackSafeLocal").and_then(Value::as_object) {
            for (k, v) in m {
                self.fallback_safe_local
                    .insert(k.clone(), value_to_plain_str(v));
            }
        }
        if let Some(m) = obj.get("fallbackLocalPlugin").and_then(Value::as_object) {
            for (k, v) in m {
                self.fallback_local_plugin.insert(k.clone(), v.clone());
            }
        }
        if let Some(arr) = obj.get("dirtyStoreOps").and_then(Value::as_array) {
            for item in arr {
                if let Ok(op) = serde_json::from_value::<DirtyStoreOp>(item.clone()) {
                    let dk = format!("{}\0{}", op.store_kind, op.key);
                    self.insert_dirty_op(dk, op);
                }
            }
        }
    }

    pub fn serialize_storage_json(&mut self) -> Option<String> {
        if self.persist_disabled || !self.storage_dirty || self.storage_path.is_none() {
            return None;
        }
        self.storage_dirty = false;
        let dirty_arr: Vec<&DirtyStoreOp> = self
            .dirty_store_order
            .iter()
            .filter_map(|dk| self.dirty_store_ops.get(dk))
            .collect();
        let val = json!({
            "version": 1,
            "webLocal": self.web_local_store,
            "fallbackPluginStore": self.fallback_plugin_store,
            "fallbackSafeLocal": self.fallback_safe_local,
            "fallbackLocalPlugin": self.fallback_local_plugin,
            "dirtyStoreOps": dirty_arr,
        });
        serde_json::to_string_pretty(&val).ok()
    }

    pub fn save_storage_now(&mut self) {
        let Some(ref path) = self.storage_path.clone() else {
            return;
        };
        if let Some(text) = self.serialize_storage_json() {
            if let Err(e) = write_atomic_private(path, text.as_bytes()) {
                tracing::warn!(error = %e, path = %path.display(), "save plugin storage failed");
            }
        }
    }

    fn load_ledger_from_disk(&mut self) {
        if self.persist_disabled {
            return;
        }
        let Some(ref path) = self.ledger_path else {
            return;
        };
        let read_path = resolve_read_file(path);
        if !read_path.exists() {
            return;
        }
        let Ok(raw) = fs::read_to_string(&read_path) else {
            return;
        };
        let Ok(parsed) = serde_json::from_str::<Value>(&raw) else {
            return;
        };
        let Some(obj) = parsed.as_object() else {
            return;
        };
        let mut max_id = obj
            .get("runtimeRecallSeq")
            .and_then(Value::as_u64)
            .unwrap_or(0);
        if let Some(plugins) = obj.get("plugins").and_then(Value::as_object) {
            for (p_name, raw_rec) in plugins {
                if p_name.is_empty() || !raw_rec.is_object() {
                    continue;
                }
                match serde_json::from_value::<RuntimeLedgerRecord>(raw_rec.clone()) {
                    Ok(mut rec) => {
                        rec.plugin_name = p_name.clone();
                        if rec.history.len() > 12 {
                            let start = rec.history.len() - 12;
                            rec.history.drain(..start);
                        }
                        if rec.recent_storage_keys.len() > 24 {
                            rec.recent_storage_keys.truncate(24);
                        }
                        for h in &rec.history {
                            if let Some(id) = h.get("id").and_then(Value::as_u64) {
                                if id > max_id {
                                    max_id = id;
                                }
                            }
                        }
                        self.runtime_ledger.insert(p_name.clone(), rec);
                    }
                    Err(e) => {
                        tracing::warn!(plugin = %p_name, error = %e, "skip malformed plugin ledger record");
                    }
                }
            }
        }
        if max_id > self.runtime_recall_seq {
            self.runtime_recall_seq = max_id;
        }
    }

    pub fn serialize_ledger_json(&mut self) -> Option<String> {
        if self.persist_disabled || !self.ledger_dirty || self.ledger_path.is_none() {
            return None;
        }
        self.ledger_dirty = false;
        let mut plugins_map = Map::new();
        for (p_name, rec) in &self.runtime_ledger {
            if p_name.is_empty() {
                continue;
            }
            let mut copy = rec.clone();
            if copy.history.len() > 12 {
                let start = copy.history.len() - 12;
                copy.history.drain(..start);
            }
            if copy.recent_storage_keys.len() > 24 {
                copy.recent_storage_keys.truncate(24);
            }
            if let Ok(v) = serde_json::to_value(copy) {
                plugins_map.insert(p_name.clone(), v);
            }
        }
        let val = json!({
            "version": 1,
            "runtimeRecallSeq": self.runtime_recall_seq,
            "plugins": plugins_map,
        });
        serde_json::to_string_pretty(&val).ok()
    }

    pub fn save_ledger_now(&mut self) {
        let Some(ref path) = self.ledger_path.clone() else {
            return;
        };
        if let Some(text) = self.serialize_ledger_json() {
            if let Err(e) = write_atomic_private(path, text.as_bytes()) {
                tracing::warn!(error = %e, path = %path.display(), "save plugin ledger failed");
            }
        }
    }

    pub fn ensure_ledger_mut(&mut self, plugin_name: &str) -> &mut RuntimeLedgerRecord {
        self.runtime_ledger
            .entry(plugin_name.to_string())
            .or_insert_with(|| RuntimeLedgerRecord::new(plugin_name))
    }

    pub fn record_storage_event(
        &mut self,
        plugin_name: &str,
        op: &str,
        store_kind: &str,
        key: &str,
        ok: bool,
        error: &str,
    ) {
        let p_name = plugin_name.trim();
        if p_name.is_empty() {
            return;
        }
        let rec = self.ensure_ledger_mut(p_name);
        if op == "read" {
            rec.storage_reads += 1;
            return;
        }
        if op == "write" {
            if ok {
                rec.storage_writes += 1;
                rec.last_storage_write_at = now_ms();
            } else {
                rec.storage_errors += 1;
                rec.last_storage_error = error.chars().take(240).collect();
            }
            if !key.is_empty() {
                let tag: String = format!("{store_kind}:{key}").chars().take(120).collect();
                rec.recent_storage_keys.retain(|x| x != &tag);
                rec.recent_storage_keys.insert(0, tag);
                rec.recent_storage_keys.truncate(24);
            }
            self.ledger_dirty = true;
        }
    }

    pub fn insert_dirty_op(&mut self, dk: String, op: DirtyStoreOp) {
        self.dirty_store_order.retain(|k| k != &dk);
        self.dirty_store_order.push_back(dk.clone());
        self.dirty_store_ops.insert(dk, op);
    }

    pub fn remove_dirty_op(&mut self, dk: &str) {
        self.dirty_store_ops.remove(dk);
        self.dirty_store_order.retain(|k| k != dk);
    }

    pub fn clear_dirty_ops_for_store(&mut self, store_kind: &str) {
        let prefix = format!("{store_kind}\0");
        self.dirty_store_ops.retain(|k, _| !k.starts_with(&prefix));
        self.dirty_store_order.retain(|k| !k.starts_with(&prefix));
    }

    pub fn read_fallback_store(&self, store_kind: &str, key: &str) -> Value {
        match store_kind {
            "pluginStorage" => self
                .fallback_plugin_store
                .get(key)
                .and_then(|s| serde_json::from_str::<Value>(s).ok())
                .unwrap_or(Value::Null),
            "safeLocalStorage" => self
                .fallback_safe_local
                .get(key)
                .map(|s| Value::String(s.clone()))
                .unwrap_or(Value::Null),
            _ => self
                .fallback_local_plugin
                .get(key)
                .cloned()
                .unwrap_or(Value::Null),
        }
    }

    pub fn write_fallback_store(&mut self, store_kind: &str, key: &str, value: &Value) -> Value {
        match store_kind {
            "pluginStorage" => {
                let json_str = serde_json::to_string(value).unwrap_or_else(|_| "null".to_string());
                let normalized = serde_json::from_str::<Value>(&json_str).unwrap_or(Value::Null);
                self.fallback_plugin_store.insert(key.to_string(), json_str);
                normalized
            }
            "safeLocalStorage" => {
                let s = value_to_plain_str(value);
                self.fallback_safe_local.insert(key.to_string(), s.clone());
                Value::String(s)
            }
            _ => {
                let cloned = value.clone();
                self.fallback_local_plugin
                    .insert(key.to_string(), cloned.clone());
                cloned
            }
        }
    }

    pub fn invalidate_read_cache(&mut self, prefix: &str) {
        if prefix.is_empty() {
            self.rpc_read_cache.clear();
            self.rpc_read_order.clear();
            self.rpc_read_inflight.clear();
            return;
        }
        self.rpc_read_cache.retain(|k, _| !k.starts_with(prefix));
        self.rpc_read_order.retain(|k| !k.starts_with(prefix));
        self.rpc_read_inflight.retain(|k, _| !k.starts_with(prefix));
    }

    /// Joins the read already in flight for `key`, or starts one.
    pub fn join_or_start_read(
        &mut self,
        key: &str,
        start: impl FnOnce() -> BoxFuture<'static, Result<Value, String>>,
    ) -> (u64, SharedRead) {
        if let Some((token, read)) = self.rpc_read_inflight.get(key) {
            return (*token, read.clone());
        }
        self.rpc_read_token += 1;
        let read = start().shared();
        self.rpc_read_inflight
            .insert(key.to_string(), (self.rpc_read_token, read.clone()));
        (self.rpc_read_token, read)
    }

    /// True if the value read under `token` is still current, i.e. nothing was written to (or
    /// invalidated) `key` while the read was on its way. Only then may it be cached: caching it
    /// otherwise would hand plugins the value from before their own write.
    pub fn finish_read(&mut self, key: &str, token: u64) -> bool {
        let current = self
            .rpc_read_inflight
            .get(key)
            .is_some_and(|(t, _)| *t == token);
        if current {
            self.rpc_read_inflight.remove(key);
        }
        current
    }

    pub fn delete_read_cache_key(&mut self, key: &str) {
        self.rpc_read_inflight.remove(key);
        self.rpc_read_cache.remove(key);
        self.rpc_read_order.retain(|k| k != key);
    }

    pub fn get_fresh_read_cache(&mut self, key: &str) -> Option<Value> {
        let now = now_ms();
        let val = match self.rpc_read_cache.get(key) {
            Some(entry) if now.saturating_sub(entry.at_ms) < READ_CACHE_TTL_MS => {
                Some(entry.val.clone())
            }
            Some(_) => None,
            None => return None,
        };
        if val.is_none() {
            self.delete_read_cache_key(key);
        }
        val
    }

    pub fn put_read_cache(&mut self, key: String, val: Value) {
        if !self.rpc_read_cache.contains_key(&key) {
            while self.rpc_read_cache.len() >= READ_CACHE_MAX_ENTRIES {
                if let Some(oldest) = self.rpc_read_order.pop_front() {
                    self.rpc_read_cache.remove(&oldest);
                } else {
                    break;
                }
            }
            self.rpc_read_order.push_back(key.clone());
        }
        self.rpc_read_cache.insert(
            key,
            ReadCacheEntry {
                at_ms: now_ms(),
                val,
            },
        );
    }

    // ---- GUI instance overlay helpers ----
    pub fn get_gui_overlay(
        &mut self,
        plugin_name: &str,
        gui_instance_id: &str,
        create: bool,
    ) -> Option<&mut HashMap<String, GuiOverlayEntry>> {
        let trimmed_id: String = gui_instance_id.chars().take(128).collect();
        let composite = format!("{plugin_name}\0{trimmed_id}");
        if self.gui_overlays.contains_key(&composite) {
            self.gui_overlay_order.retain(|k| k != &composite);
            self.gui_overlay_order.push_back(composite.clone());
            return self.gui_overlays.get_mut(&composite);
        }
        if !create {
            return None;
        }
        while self.gui_overlays.len() >= GUI_OVERLAY_MAX_INSTANCES {
            if let Some(oldest) = self.gui_overlay_order.pop_front() {
                self.gui_overlays.remove(&oldest);
            } else {
                break;
            }
        }
        self.gui_overlay_order.push_back(composite.clone());
        self.gui_overlays.insert(composite.clone(), HashMap::new());
        self.gui_overlays.get_mut(&composite)
    }

    pub fn read_gui_overlay(
        &mut self,
        plugin_name: &str,
        gui_instance_id: &str,
        store_kind: &str,
        key: &str,
    ) -> Option<Value> {
        let overlay = self.get_gui_overlay(plugin_name, gui_instance_id, false)?;
        let hit = overlay.get(&format!("{store_kind}\0{key}"))?;
        if hit.op == "remove" {
            Some(Value::Null)
        } else {
            Some(hit.value.clone())
        }
    }

    pub fn write_gui_overlay(
        &mut self,
        plugin_name: &str,
        gui_instance_id: &str,
        store_kind: &str,
        key: &str,
        op: &str,
        value: &Value,
    ) {
        let overlay = self
            .get_gui_overlay(plugin_name, gui_instance_id, true)
            .expect("created overlay");
        let entry = if op == "remove" {
            GuiOverlayEntry {
                op: "remove".to_string(),
                value: Value::Null,
            }
        } else {
            let norm = match store_kind {
                "pluginStorage" => {
                    let s = serde_json::to_string(value).unwrap_or_else(|_| "null".to_string());
                    serde_json::from_str(&s).unwrap_or(Value::Null)
                }
                "safeLocalStorage" | "webLocalStorage" | "webSessionStorage" => {
                    Value::String(value_to_plain_str(value))
                }
                _ => value.clone(),
            };
            GuiOverlayEntry {
                op: op.to_string(),
                value: norm,
            }
        };
        overlay.insert(format!("{store_kind}\0{key}"), entry);
    }

    pub fn drop_gui_overlay_kind(
        &mut self,
        plugin_name: &str,
        gui_instance_id: &str,
        store_kind: &str,
    ) {
        if let Some(overlay) = self.get_gui_overlay(plugin_name, gui_instance_id, false) {
            let prefix = format!("{store_kind}\0");
            overlay.retain(|k, _| !k.starts_with(&prefix));
        }
    }

    pub fn apply_gui_overlay_to_keys(
        &mut self,
        plugin_name: &str,
        gui_instance_id: &str,
        store_kind: &str,
        keys: Vec<String>,
    ) -> Vec<String> {
        let Some(overlay) = self.get_gui_overlay(plugin_name, gui_instance_id, false) else {
            return keys;
        };
        if overlay.is_empty() {
            return keys;
        }
        let mut set: HashSet<String> = keys.into_iter().collect();
        let prefix = format!("{store_kind}\0");
        for (ok, entry) in overlay.iter() {
            if let Some(k) = ok.strip_prefix(&prefix) {
                if entry.op == "remove" {
                    set.remove(k);
                } else {
                    set.insert(k.to_string());
                }
            }
        }
        set.into_iter().collect()
    }

    fn purge_vm_object_url(&mut self, blob_url: &str) -> usize {
        self.vm_object_url_revoked.remove(blob_url);
        self.vm_object_url_order.retain(|u| u != blob_url);
        if let Some(id) = self.vm_object_urls.remove(blob_url) {
            if let Some(entry) = self.vm_object_url_ids.remove(&id) {
                return entry.bytes.len();
            }
        }
        0
    }

    fn prune_vm_object_urls(&mut self) {
        let now = now_ms();
        let expired: Vec<String> = self
            .vm_object_url_revoked
            .iter()
            .filter(|(_, revoked_at)| {
                now.saturating_sub(**revoked_at) >= VM_OBJECT_URL_REVOKED_GRACE_MS
            })
            .map(|(url, _)| url.clone())
            .collect();
        for url in expired {
            self.purge_vm_object_url(&url);
        }

        let mut total_bytes: usize = self.vm_object_url_ids.values().map(|e| e.bytes.len()).sum();
        while self.vm_object_urls.len() >= VM_OBJECT_URL_MAX
            || total_bytes > VM_OBJECT_URL_MAX_BYTES
        {
            let target_url = self
                .vm_object_url_order
                .iter()
                .find(|u| self.vm_object_url_revoked.contains_key(*u))
                .cloned()
                .or_else(|| self.vm_object_url_order.front().cloned());
            let Some(victim) = target_url else {
                break;
            };
            total_bytes = total_bytes.saturating_sub(self.purge_vm_object_url(&victim));
        }
    }

    // ---- VM Object URLs & Downloads ----
    pub fn create_vm_object_url(
        &mut self,
        plugin_name: &str,
        bytes: Vec<u8>,
        mime: String,
    ) -> String {
        let blob_url = format!("blob:risumote:{}", new_uuid_v4());
        let id = random_hex_16();
        self.prune_vm_object_urls();
        self.vm_object_url_order.push_back(blob_url.clone());
        self.vm_object_urls.insert(blob_url.clone(), id.clone());
        self.vm_object_url_ids.insert(
            id.clone(),
            VmBlobEntry {
                id,
                plugin_name: plugin_name.to_string(),
                mime,
                bytes,
            },
        );
        blob_url
    }

    pub fn revoke_vm_object_url(&mut self, blob_url: &str) {
        if self.vm_object_urls.contains_key(blob_url) {
            self.vm_object_url_revoked
                .insert(blob_url.to_string(), now_ms());
        }
    }

    pub fn revoke_plugin_object_urls(&mut self, plugin_name: &str) {
        let urls_to_remove: Vec<String> = self
            .vm_object_urls
            .iter()
            .filter_map(|(url, id)| {
                self.vm_object_url_ids
                    .get(id)
                    .filter(|rec| rec.plugin_name == plugin_name)
                    .map(|_| url.clone())
            })
            .collect();
        for url in urls_to_remove {
            self.purge_vm_object_url(&url);
        }
        let dl_to_remove: Vec<String> = self
            .vm_downloads
            .iter()
            .filter_map(|(id, rec)| {
                if rec.plugin_name == plugin_name {
                    Some(id.clone())
                } else {
                    None
                }
            })
            .collect();
        for id in dl_to_remove {
            self.vm_downloads.remove(&id);
            self.vm_download_order.retain(|x| x != &id);
        }
    }

    pub fn register_vm_download(
        &mut self,
        plugin_name: &str,
        href: &str,
        filename: &str,
    ) -> Option<(String, String, String)> {
        let h = href.trim();
        let (bytes, mime): (Vec<u8>, String) = if h.starts_with("blob:") {
            let id = self.vm_object_urls.get(h)?;
            let rec = self.vm_object_url_ids.get(id)?;
            if rec.bytes.len() > VM_DOWNLOAD_MAX_BYTES {
                return None;
            }
            (rec.bytes.clone(), rec.mime.clone())
        } else if h.get(..5).is_some_and(|p| p.eq_ignore_ascii_case("data:")) {
            let comma = h.find(',')?;
            let header = &h[5..comma];
            let payload = &h[comma + 1..];
            let mime = header
                .split(';')
                .next()
                .filter(|s| !s.is_empty())
                .unwrap_or("text/plain")
                .to_string();
            let decoded = if header.to_ascii_lowercase().contains(";base64") {
                use base64::Engine as _;
                let clean: String = payload.chars().filter(|c| !c.is_whitespace()).collect();
                base64::engine::general_purpose::STANDARD
                    .decode(clean.as_bytes())
                    .ok()?
            } else {
                percent_encoding_decode_utf8(payload)
            };
            if decoded.len() > VM_DOWNLOAD_MAX_BYTES {
                return None;
            }
            (decoded, mime)
        } else {
            return None;
        };

        let now = now_ms();
        let expired: Vec<String> = self
            .vm_downloads
            .iter()
            .filter_map(|(id, rec)| {
                if now.saturating_sub(rec.at_ms) > VM_DOWNLOAD_TTL_MS {
                    Some(id.clone())
                } else {
                    None
                }
            })
            .collect();
        for id in expired {
            self.vm_downloads.remove(&id);
            self.vm_download_order.retain(|x| x != &id);
        }
        while self.vm_downloads.len() >= VM_DOWNLOAD_MAX {
            if let Some(oldest) = self.vm_download_order.pop_front() {
                self.vm_downloads.remove(&oldest);
            } else {
                break;
            }
        }

        let id = random_hex_16();
        let safe_name = sanitize_download_filename(filename);
        let final_mime = if mime.is_empty() {
            "application/octet-stream".to_string()
        } else {
            mime
        };
        self.vm_download_order.push_back(id.clone());
        self.vm_downloads.insert(
            id.clone(),
            VmDownloadEntry {
                id: id.clone(),
                plugin_name: plugin_name.to_string(),
                filename: safe_name.clone(),
                mime: final_mime.clone(),
                bytes,
                at_ms: now,
            },
        );
        Some((id, safe_name, final_mime))
    }

    pub fn read_vm_download(&mut self, id: &str) -> Option<VmDownloadEntry> {
        let rec = self.vm_downloads.get(id)?.clone();
        if now_ms().saturating_sub(rec.at_ms) > VM_DOWNLOAD_TTL_MS {
            self.vm_downloads.remove(id);
            self.vm_download_order.retain(|x| x != id);
            return None;
        }
        if rec.bytes.len() > VM_DOWNLOAD_MAX_BYTES {
            return None;
        }
        Some(rec)
    }

    pub fn externalize_vm_text(&self, text: &str) -> String {
        if text.is_empty() {
            return String::new();
        }
        let mut out = text.to_string();
        if out.contains("blob:risumote:")
            || out.contains("blob:risustand:")
            || out.contains("blob:nodedata:")
        {
            for (blob_url, id) in &self.vm_object_urls {
                if out.contains(blob_url) {
                    out = out.replace(blob_url, &format!("/api/plugins/vm-blob/{id}"));
                }
            }
            if out.contains("blob:risumote:")
                || out.contains("blob:risustand:")
                || out.contains("blob:nodedata:")
            {
                out = replace_unresolved_vm_blob_tokens(&out);
            }
        }
        if out.contains(VM_MOCK_ORIGIN) {
            out = out.replace(&format!("{VM_MOCK_ORIGIN}/"), "/");
        }
        out
    }

    pub fn externalize_vm_value(&self, val: &Value) -> Value {
        match val {
            Value::String(s) => Value::String(self.externalize_vm_text(s)),
            Value::Array(arr) => {
                Value::Array(arr.iter().map(|v| self.externalize_vm_value(v)).collect())
            }
            Value::Object(map) => {
                let mut out = Map::with_capacity(map.len());
                for (k, v) in map {
                    out.insert(k.clone(), self.externalize_vm_value(v));
                }
                Value::Object(out)
            }
            other => other.clone(),
        }
    }

    pub fn externalize_vm_text_map(&self, obj: &Value) -> Value {
        let Some(map) = obj.as_object() else {
            return obj.clone();
        };
        let mut out = Map::new();
        for (k, v) in map {
            if let Some(s) = v.as_str() {
                out.insert(k.clone(), Value::String(self.externalize_vm_text(s)));
            } else {
                out.insert(k.clone(), v.clone());
            }
        }
        Value::Object(out)
    }

    pub fn push_gui_ipc_event(
        &mut self,
        target: &str,
        channel: &str,
        message: Value,
        sender: &str,
    ) {
        self.gui_ipc_seq += 1;
        self.gui_ipc_outbox.push_back(GuiIpcEvent {
            seq: self.gui_ipc_seq,
            target_plugin: target.to_string(),
            channel: channel.to_string(),
            message,
            sender: sender.to_string(),
            at: now_ms(),
        });
        while self.gui_ipc_outbox.len() > 240 {
            self.gui_ipc_outbox.pop_front();
        }
    }

    pub fn poll_gui_ipc(&self, plugin_name: &str, after_seq: u64, init_cursor: bool) -> Value {
        if init_cursor {
            return json!({
                "latestSeq": self.gui_ipc_seq,
                "events": [],
            });
        }
        let events: Vec<&GuiIpcEvent> = self
            .gui_ipc_outbox
            .iter()
            .filter(|ev| ev.target_plugin == plugin_name && ev.seq > after_seq)
            .collect();
        json!({
            "latestSeq": self.gui_ipc_seq,
            "events": events,
        })
    }
}

pub fn value_to_plain_str(v: &Value) -> String {
    match v {
        Value::Null => String::new(),
        Value::String(s) => s.clone(),
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => n.to_string(),
        other => serde_json::to_string(other).unwrap_or_default(),
    }
}

fn percent_encoding_decode_utf8(input: &str) -> Vec<u8> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(hex_str) = std::str::from_utf8(&bytes[i + 1..i + 3]) {
                if let Ok(b) = u8::from_str_radix(hex_str, 16) {
                    out.push(b);
                    i += 3;
                    continue;
                }
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    out
}

pub fn schedule_debounced_save(
    storage: Arc<std::sync::Mutex<PluginStorageState>>,
    pending_flag: Arc<AtomicBool>,
    is_ledger: bool,
    delay_ms: u64,
    handle: &tokio::runtime::Handle,
) {
    if pending_flag.swap(true, Ordering::SeqCst) {
        return;
    }
    handle.spawn(async move {
        tokio::time::sleep(std::time::Duration::from_millis(delay_ms)).await;
        pending_flag.store(false, Ordering::SeqCst);
        let serialized: Option<(PathBuf, String)> = {
            if let Ok(mut st) = storage.lock() {
                if is_ledger {
                    st.ledger_path
                        .clone()
                        .and_then(|p| st.serialize_ledger_json().map(|t| (p, t)))
                } else {
                    st.storage_path
                        .clone()
                        .and_then(|p| st.serialize_storage_json().map(|t| (p, t)))
                }
            } else {
                None
            }
        };
        if let Some((path, text)) = serialized {
            if let Err(e) = write_atomic_private(&path, text.as_bytes()) {
                tracing::warn!(error = %e, path = %path.display(), "debounced plugin save failed");
            }
        }
    });
}
