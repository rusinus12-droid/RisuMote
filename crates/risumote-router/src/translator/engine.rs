// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use regress::Regex;
use risumote_core::config::{ModelProfile, RelayConfig};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use super::store::TRANSLATION_CHUNK_SIZE;
use crate::llm::{call_llm_non_stream, LlmCallOptions, LlmClient};
use crate::logs::RequestLogStore;
use crate::providers::RouterError;

const DEFAULT_TRANSLATE_TEMP: f64 = 0.2;
const DEFAULT_TRANSLATE_MAX_TOKENS: u32 = 2048;
const TRANSLATE_TEXT_TIMEOUT_MS: u64 = 60_000;
const TRANSLATE_SEGMENTS_TIMEOUT_MS: u64 = 90_000;
const MEM_CACHE_MAX_ENTRIES: usize = 400;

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
        temperature: json!(DEFAULT_TRANSLATE_TEMP),
        max_tokens: json!(DEFAULT_TRANSLATE_MAX_TOKENS),
        override_mode: "off".to_string(),
        system_override: String::new(),
        extra: Default::default(),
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
    let profile = resolve_translator_profile(cfg);
    translate_text_with_profile(
        llm,
        cfg,
        &profile,
        cache,
        text,
        direction,
        log_store,
        lore_entries,
    )
    .await
}

#[allow(clippy::too_many_arguments)]
pub async fn translate_text_with_profile(
    llm: &LlmClient,
    cfg: &RelayConfig,
    profile: &ModelProfile,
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
        profile,
        &[
            json!({ "role": "system", "content": sys_prompt }),
            json!({ "role": "user", "content": clean }),
        ],
        &LlmCallOptions {
            source: "translate".to_string(),
            call_mode: "translate".to_string(),
            force_temperature: Some(DEFAULT_TRANSLATE_TEMP),
            timeout_ms: Some(TRANSLATE_TEXT_TIMEOUT_MS),
            ..Default::default()
        },
        log_store,
        lore_entries,
    )
    .await?;

    let out = res.text.trim().to_string();
    if !out.is_empty() {
        let mut guard = cache.lock().expect("tr cache lock");
        if guard.len() > MEM_CACHE_MAX_ENTRIES {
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
    let profile = resolve_translator_profile(cfg);
    translate_segments_with_profile(
        llm,
        cfg,
        &profile,
        cache,
        segments,
        direction,
        log_store,
        lore_entries,
    )
    .await
}

#[allow(clippy::too_many_arguments)]
pub async fn translate_segments_with_profile(
    llm: &LlmClient,
    cfg: &RelayConfig,
    profile: &ModelProfile,
    cache: &Mutex<HashMap<String, String>>,
    segments: &[String],
    direction: &str,
    log_store: &RequestLogStore,
    lore_entries: &[Value],
) -> Result<Vec<String>, RouterError> {
    let mut result = vec![String::new(); segments.len()];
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
            profile,
            &[
                json!({ "role": "system", "content": sys_prompt }),
                json!({ "role": "user", "content": body }),
            ],
            &LlmCallOptions {
                source: "translate".to_string(),
                call_mode: "translate".to_string(),
                force_temperature: Some(DEFAULT_TRANSLATE_TEMP),
                timeout_ms: Some(TRANSLATE_SEGMENTS_TIMEOUT_MS),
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
                value = translate_text_with_profile(
                    llm,
                    cfg,
                    profile,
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
