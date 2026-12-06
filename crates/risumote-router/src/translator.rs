// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! Built-in translator core and persistent `.risumote-translations.json` store.

use std::collections::{HashMap, VecDeque};
use std::fs;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

use regress::Regex;
use risumote_core::atomic_fs::{resolve_read_file, write_atomic_private};
use risumote_core::config::{ModelProfile, RelayConfig};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::llm::{call_llm_non_stream, LlmCallOptions, LlmClient};
use crate::logs::RequestLogStore;
use crate::providers::RouterError;

pub const TRANSLATIONS_FILE: &str = ".risumote-translations.json";
pub const TRANSLATION_MAX_SEGMENTS: usize = 800;
pub const TRANSLATION_MAX_TOTAL_CHARS: usize = 80_000;
pub const TRANSLATION_CHUNK_SIZE: usize = 60;

pub fn is_valid_translation_key(key: &str) -> bool {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| {
        Regex::new(r"^[A-Za-z0-9_:-]{6,120}$").expect("valid translation key regex")
    });
    re.find(key).is_some()
}

pub fn resolve_translator_profile(cfg: &RelayConfig) -> ModelProfile {
    let tr = &cfg.translator;
    let pid = tr.profile_id.trim();

    if !pid.is_empty() && pid != "active" && pid != "custom" {
        if let Some(found) = cfg.profiles.iter().find(|p| p.id == pid) {
            let mut copy = found.clone();
            copy.name = format!(
                "{} (Translator)",
                if found.name.is_empty() {
                    "Profile"
                } else {
                    found.name.as_str()
                }
            );
            return copy;
        }
    }
    if pid == "active" || (pid.is_empty() && tr.use_active_profile) {
        if let Some(active) = cfg.profiles.iter().find(|p| p.id == cfg.active_profile_id) {
            return active.clone();
        }
    }

    ModelProfile {
        id: "translator".to_string(),
        name: "Translator".to_string(),
        provider: tr
            .extra
            .get("provider")
            .and_then(|v| v.as_str())
            .map(str::to_string),
        provider_type: if tr.provider_type.is_empty() {
            "gemini".to_string()
        } else {
            tr.provider_type.clone()
        },
        base_url: tr.base_url.clone(),
        api_key: tr.api_key.clone(),
        model: if tr.model.is_empty() {
            "gemini-2.5-flash".to_string()
        } else {
            tr.model.clone()
        },
        temperature: json!(0.2),
        max_tokens: json!(2048),
        override_mode: "off".to_string(),
        system_override: String::new(),
        extra: Default::default(),
    }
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
            max_entries: max_entries.max(50),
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
            "version": 1,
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
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as u64;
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
        for k in keys.iter().take(400) {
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

pub fn parse_marked_translation_segments(text: &str, count: usize) -> Vec<Option<String>> {
    let mut out = vec![None; count];
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| Regex::new(r"⟦(\d+)⟧").expect("valid marker regex"));

    let mut matches: Vec<(usize, usize, usize)> = Vec::new();
    for m in re.find_iter(text) {
        if let Some(cap) = m.group(1) {
            if let Ok(num) = text[cap].parse::<usize>() {
                matches.push((m.start(), m.end(), num));
            }
        }
    }

    for i in 0..matches.len() {
        let (_, body_start, one_based) = matches[i];
        let body_end = if i + 1 < matches.len() {
            matches[i + 1].0
        } else {
            text.len()
        };
        if one_based >= 1 {
            let idx = one_based - 1;
            if idx < count && out[idx].is_none() {
                out[idx] = Some(text[body_start..body_end].trim().to_string());
            }
        }
    }

    out
}

pub async fn translate_text(
    llm: &LlmClient,
    cfg: &RelayConfig,
    cache: &Mutex<HashMap<String, String>>,
    text: &str,
    direction: &str,
    log_store: &RequestLogStore,
    lore_entries: &[Value],
) -> Result<String, RouterError> {
    let clean = text.trim();
    if clean.is_empty() {
        return Ok(String::new());
    }
    let profile = resolve_translator_profile(cfg);
    let digest = hex::encode(Sha256::digest(clean.as_bytes()));
    let cache_key = format!(
        "{direction}:{}:{}:{digest}",
        profile.provider_type, profile.model
    );
    if let Some(hit) = cache
        .lock()
        .expect("tr cache lock")
        .get(&cache_key)
        .cloned()
    {
        return Ok(hit);
    }

    let tr = &cfg.translator;
    let sys_prompt = if direction == "to_en" {
        if tr.input_prompt.is_empty() {
            "Translate the following Korean text naturally into English. Output ONLY the translation.".to_string()
        } else {
            tr.input_prompt.clone()
        }
    } else if tr.prompt.is_empty() {
        let lang = if tr.target_lang.is_empty() {
            "Korean"
        } else {
            tr.target_lang.as_str()
        };
        format!("Translate the following text naturally into {lang}. Output ONLY the translation.")
    } else {
        tr.prompt.clone()
    };

    let res = call_llm_non_stream(
        llm,
        &profile,
        &[
            json!({ "role": "system", "content": sys_prompt }),
            json!({ "role": "user", "content": clean }),
        ],
        &LlmCallOptions {
            source: "translate".to_string(),
            force_temperature: Some(0.2),
            timeout_ms: Some(60_000),
            ..Default::default()
        },
        log_store,
        lore_entries,
    )
    .await?;

    let out = res.text.trim().to_string();
    if !out.is_empty() {
        let mut guard = cache.lock().expect("tr cache lock");
        if guard.len() > 400 {
            guard.clear();
        }
        guard.insert(cache_key, out.clone());
    }
    Ok(out)
}

pub async fn translate_segments(
    llm: &LlmClient,
    cfg: &RelayConfig,
    cache: &Mutex<HashMap<String, String>>,
    segments: &[String],
    direction: &str,
    log_store: &RequestLogStore,
    lore_entries: &[Value],
) -> Result<Vec<String>, RouterError> {
    let mut result = vec![String::new(); segments.len()];
    let profile = resolve_translator_profile(cfg);
    let tr = &cfg.translator;
    let target_lang = if direction == "to_en" {
        "English"
    } else if tr.target_lang.is_empty() {
        "Korean"
    } else {
        tr.target_lang.as_str()
    };

    let mut sys_lines = vec![
        format!("Translate each segment naturally into {target_lang}."),
        "Each segment starts with a marker like ⟦1⟧. Output every marker exactly once, in the same order, each followed by its translation.".to_string(),
        "Segments are consecutive fragments of one rendered message (some split mid-sentence by formatting); translate them with that shared context but never merge, split, reorder, or drop markers.".to_string(),
        "Keep names, numbers, symbols, and emoji as they are. Output ONLY the markers and translations — no notes.".to_string(),
    ];
    if !tr.prompt.is_empty() {
        sys_lines.push(format!("Additional translation guidance: {}", tr.prompt));
    }
    let sys_prompt = sys_lines.join("\n");

    let mut pending = Vec::new();
    for (i, seg) in segments.iter().enumerate() {
        if seg.chars().any(|c| c.is_alphabetic()) {
            pending.push(i);
        } else {
            result[i] = seg.trim().to_string();
        }
    }

    for (chunk_idx, chunk) in pending.chunks(TRANSLATION_CHUNK_SIZE).enumerate() {
        let body = chunk
            .iter()
            .enumerate()
            .map(|(j, &src_idx)| format!("⟦{}⟧ {}", j + 1, segments[src_idx].trim()))
            .collect::<Vec<_>>()
            .join("\n");

        let mut parsed = vec![None; chunk.len()];
        match call_llm_non_stream(
            llm,
            &profile,
            &[
                json!({ "role": "system", "content": sys_prompt }),
                json!({ "role": "user", "content": body }),
            ],
            &LlmCallOptions {
                source: "translate".to_string(),
                force_temperature: Some(0.2),
                timeout_ms: Some(90_000),
                ..Default::default()
            },
            log_store,
            lore_entries,
        )
        .await
        {
            Ok(res) => {
                parsed = parse_marked_translation_segments(&res.text, chunk.len());
            }
            Err(e) => {
                if chunk_idx == 0 && chunk.len() == pending.len() {
                    return Err(e);
                }
            }
        }

        for (j, &src_idx) in chunk.iter().enumerate() {
            let mut value = parsed[j].clone().unwrap_or_default();
            if value.is_empty() {
                value = translate_text(
                    llm,
                    cfg,
                    cache,
                    &segments[src_idx],
                    direction,
                    log_store,
                    lore_entries,
                )
                .await
                .unwrap_or_default();
            }
            result[src_idx] = if value.is_empty() {
                segments[src_idx].trim().to_string()
            } else {
                value
            };
        }
    }

    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn marked_segments_parse_and_missing_slot() {
        let parsed = parse_marked_translation_segments("⟦1⟧ 안녕\n⟦3⟧ 세상", 3);
        assert_eq!(parsed, vec![Some("안녕".into()), None, Some("세상".into())]);
    }

    #[test]
    fn translation_store_persists_and_reloads() {
        let dir = std::env::temp_dir().join(format!(
            "rs-tr-test-{}",
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        fs::create_dir_all(&dir).unwrap();
        let file = dir.join(TRANSLATIONS_FILE);

        let s1 = TranslationStore::new(Some(file.clone()), 100, false);
        assert!(s1.set("key_abcdef12", vec!["첫 번째".into(), "두 번째".into()]));
        assert!(!s1.set("bad", vec!["x".into()]));

        let s2 = TranslationStore::new(Some(file.clone()), 100, false);
        assert_eq!(
            s2.get("key_abcdef12"),
            Some(vec!["첫 번째".to_string(), "두 번째".to_string()])
        );
        let found = s2.lookup(&["key_abcdef12".into(), "missing_key123".into()]);
        assert_eq!(found.len(), 1);

        let _ = fs::remove_dir_all(&dir);
    }
}
