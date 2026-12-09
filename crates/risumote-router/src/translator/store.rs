// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt

use std::collections::{HashMap, VecDeque};
use std::fs;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

use regress::Regex;
use risumote_core::atomic_fs::{resolve_read_file, write_atomic_private};
use risumote_core::util::now_ms;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

pub const TRANSLATIONS_FILE: &str = ".risumote-translations.json";
pub const TRANSLATION_MAX_SEGMENTS: usize = 800;
pub const TRANSLATION_MAX_TOTAL_CHARS: usize = 80_000;
pub const TRANSLATION_CHUNK_SIZE: usize = 60;
const MIN_STORE_ENTRIES: usize = 50;
const LOOKUP_KEY_CAP: usize = 400;
const STORE_SCHEMA_VERSION: u32 = 1;

pub fn is_valid_translation_key(key: &str) -> bool {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| {
        Regex::new(r"^[A-Za-z0-9_:-]{6,120}$").expect("valid translation key regex")
    });
    re.find(key).is_some()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct StoredTranslationEntry {
    segments: Vec<String>,
    at: u64,
}

#[derive(Debug, Default)]
struct StoreInner {
    loaded: bool,
    order: VecDeque<String>,
    entries: HashMap<String, StoredTranslationEntry>,
}

pub struct TranslationStore {
    file_path: Option<PathBuf>,
    max_entries: usize,
    persist_disabled: bool,
    inner: Mutex<StoreInner>,
}

impl TranslationStore {
    pub fn new(file_path: Option<PathBuf>, max_entries: usize, persist_disabled: bool) -> Self {
        Self {
            file_path,
            max_entries: max_entries.max(MIN_STORE_ENTRIES),
            persist_disabled,
            inner: Mutex::new(StoreInner::default()),
        }
    }

    fn ensure_loaded(&self, guard: &mut StoreInner) {
        if guard.loaded {
            return;
        }
        guard.loaded = true;
        if self.persist_disabled {
            return;
        }
        let Some(ref path) = self.file_path else {
            return;
        };
        let read_path = resolve_read_file(path);
        let Ok(raw_str) = fs::read_to_string(&read_path) else {
            return;
        };
        let Ok(raw) = serde_json::from_str::<Value>(&raw_str) else {
            return;
        };
        let Some(src) = raw.get("entries").and_then(|v| v.as_object()) else {
            return;
        };
        for (k, v) in src {
            if !is_valid_translation_key(k) {
                continue;
            }
            let Some(segs_arr) = v.get("segments").and_then(|s| s.as_array()) else {
                continue;
            };
            let segs: Vec<String> = segs_arr
                .iter()
                .map(|s| match s {
                    Value::String(st) => st.clone(),
                    Value::Null => String::new(),
                    other => other.to_string(),
                })
                .collect();
            let at = v.get("at").and_then(|a| a.as_u64()).unwrap_or(0);
            guard.order.push_back(k.clone());
            guard
                .entries
                .insert(k.clone(), StoredTranslationEntry { segments: segs, at });
        }
    }

    fn persist_locked(&self, guard: &StoreInner) {
        if self.persist_disabled {
            return;
        }
        let Some(ref path) = self.file_path else {
            return;
        };
        let payload = json!({
            "version": STORE_SCHEMA_VERSION,
            "entries": guard.entries,
        });
        if let Ok(bytes) = serde_json::to_vec(&payload) {
            let _ = write_atomic_private(path, &bytes);
        }
    }

    pub fn get(&self, key: &str) -> Option<Vec<String>> {
        if !is_valid_translation_key(key) {
            return None;
        }
        let mut guard = self.inner.lock().expect("translation store lock");
        self.ensure_loaded(&mut guard);
        guard.entries.get(key).map(|e| e.segments.clone())
    }

    pub fn set(&self, key: &str, segments: Vec<String>) -> bool {
        if !is_valid_translation_key(key) {
            return false;
        }
        let mut guard = self.inner.lock().expect("translation store lock");
        self.ensure_loaded(&mut guard);
        guard.order.retain(|k| k != key);
        guard.order.push_back(key.to_string());
        let now = now_ms();
        guard.entries.insert(
            key.to_string(),
            StoredTranslationEntry { segments, at: now },
        );
        while guard.entries.len() > self.max_entries {
            let Some(oldest) = guard.order.pop_front() else {
                break;
            };
            guard.entries.remove(&oldest);
        }
        self.persist_locked(&guard);
        true
    }

    pub fn lookup(&self, keys: &[String]) -> HashMap<String, Vec<String>> {
        let mut guard = self.inner.lock().expect("translation store lock");
        self.ensure_loaded(&mut guard);
        let mut found = HashMap::new();
        for k in keys.iter().take(LOOKUP_KEY_CAP) {
            if is_valid_translation_key(k) {
                if let Some(hit) = guard.entries.get(k) {
                    found.insert(k.clone(), hit.segments.clone());
                }
            }
        }
        found
    }

    pub fn len(&self) -> usize {
        let mut guard = self.inner.lock().expect("translation store lock");
        self.ensure_loaded(&mut guard);
        guard.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}
