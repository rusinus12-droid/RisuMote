// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! Plugin persistence stores, read caches, GUI instance overlays, VM object URLs, downloads, and IPC outbox.

use std::collections::{HashMap, HashSet, VecDeque};
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use futures_util::future::{FutureExt, Shared};
use rand::RngCore;
use risumote_core::atomic_fs::{resolve_read_file, write_atomic_private};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use crate::header::{parse_plugin_header, sanitize_download_filename};
use crate::types::{BoxFuture, CustomPluginEntry, VmBlobEntry, VmDownloadEntry};

mod persistence;
pub use persistence::*;
mod blobs_ipc;
mod cache_overlay;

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
    risumote_core::util::now_ms()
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
