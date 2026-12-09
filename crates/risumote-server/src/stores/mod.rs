// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! Persistent Phase 3B stores: PresetStore, OocStore, and ChatJournalStore.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use base64::Engine as _;
use rand::RngCore;
use risumote_core::atomic_fs::{resolve_read_file, resolve_read_path, write_atomic_private};
use risumote_core::config::RelayConfig;
use risumote_core::journal::{hash_chat_msg_digest, make_chat_journal_key};
use risumote_core::risup::decode_risup_preset;
use risumote_prompt::{
    build_ooc_auto_title, extract_legacy_ooc_turns, is_leave_preset_id, ChatHistoryMessage,
    OocThreadEntry, PresetData, LEAVE_PRESET_ID,
};
use risumote_router::messages::{compute_ua_turn_stats, parse_optional_number};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use crate::state::now_ms;

mod presets;
pub use presets::*;
mod ooc;
pub use ooc::*;
mod araya_recovery;
pub use araya_recovery::*;
mod journal;
pub use journal::*;
mod journal_state;

pub const PRESETS_FILE: &str = ".risumote-presets.json";
pub const LEGACY_PRESETS_FILE: &str = ".risustand-presets.json";
pub const OOC_STORE_FILE: &str = ".risumote-ooc-store.json";
pub const LEGACY_OOC_STORE_FILE: &str = ".risustand-ooc-store.json";
pub const CHAT_JOURNAL_FILE: &str = ".risumote-chat-journal.json";
pub const LEGACY_CHAT_JOURNAL_FILE: &str = ".risustand-chat-journal.json";
pub const PLUGIN_STORAGE_FILE: &str = ".risumote-plugin-storage.json";
const JOURNAL_MAX_ENTRIES: usize = 120;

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

fn new_hex_id(bytes: usize) -> String {
    let mut b = vec![0u8; bytes];
    rand::thread_rng().fill_bytes(&mut b);
    hex::encode(b)
}

impl ChatJournalStore {}
