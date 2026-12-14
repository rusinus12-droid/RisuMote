// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! Persistent configuration schema, normalization, atomic save, and client sanitization.

mod provider_detect;
mod sanitize;
mod schema;
#[cfg(test)]
mod tests;

use std::fs;
use std::io;
use std::path::Path;

use serde_json::{Map, Value};

use crate::atomic_fs::{resolve_read_path, write_atomic_private};
use crate::constants::{
    BUNDLED_LEAVE_PRESET_ID, DEFAULT_EMBED_TIMEOUT_MS, DEFAULT_OLLAMA_EMBED_URL,
};

pub use provider_detect::detect_provider_preset_id;
pub use sanitize::{mask_key, sanitize_config_for_client};
pub use schema::{
    AuxModelRoutes, EmbeddingConfig, ImageGenConfig, ModelProfile, RelayConfig,
    SeparateParameterSlot, SeparateParametersConfig, TranslatorConfig, TtsConfig,
};

pub const CONFIG_FILE: &str = ".risumote-config.json";
pub const LEGACY_CONFIG_FILE: &str = ".risustand-config.json";
pub const DEFAULT_NEGATIVE_BASE: &str = "nsfw, lowres, artistic error, film grain, scan artifacts, worst quality, bad quality, jpeg artifacts, very displeasing, chromatic aberration, dithering, halftone, screentone";
pub(crate) const DEFAULT_AUX_PROFILE_ID: &str = "inherit";

pub fn normalize_direct_history_mode(raw: &str) -> String {
    match raw {
        "chunked" | "full" | "sliding_30" => raw.to_string(),
        _ => "chunked".to_string(),
    }
}

pub fn normalize_direct_pipeline_mode(raw: &str) -> String {
    match raw {
        "single" | "two_pass" => raw.to_string(),
        _ => "single".to_string(),
    }
}

pub fn canonical_aux_mode(mode: &str) -> &'static str {
    match mode.trim().to_ascii_lowercase().as_str() {
        "" | "model" | "main" => "model",
        "memory" | "supa" | "hypa" | "hypamemory" => "memory",
        "emotion" => "emotion",
        "translate" | "translator" => "translate",
        _ => "otherAx",
    }
}

pub fn normalize_separate_models(cfg: &mut RelayConfig) {
    let legacy_aux = cfg.aux_profile_id.trim().to_string();
    let mut other_ax = cfg.separate_models.other_ax.trim().to_string();
    if (other_ax.is_empty() || other_ax == DEFAULT_AUX_PROFILE_ID)
        && !legacy_aux.is_empty()
        && legacy_aux != DEFAULT_AUX_PROFILE_ID
    {
        other_ax = legacy_aux;
    }
    if other_ax.is_empty() {
        other_ax = DEFAULT_AUX_PROFILE_ID.to_string();
    }
    cfg.separate_models.other_ax = other_ax.clone();
    cfg.aux_profile_id = other_ax;

    for slot in [
        &mut cfg.separate_models.memory,
        &mut cfg.separate_models.emotion,
        &mut cfg.separate_models.translate,
    ] {
        let trimmed = slot.trim().to_string();
        *slot = if trimmed.is_empty() {
            DEFAULT_AUX_PROFILE_ID.to_string()
        } else {
            trimmed
        };
    }
}

impl RelayConfig {
    pub fn separate_model_id_for_mode(&self, mode: &str) -> &str {
        match canonical_aux_mode(mode) {
            "memory" => &self.separate_models.memory,
            "emotion" => &self.separate_models.emotion,
            "translate" => &self.separate_models.translate,
            "otherAx" => &self.separate_models.other_ax,
            _ => &self.active_profile_id,
        }
    }

    pub fn separate_params_for_mode(&self, mode: &str) -> Option<&SeparateParameterSlot> {
        if !self.separate_parameters_enabled {
            return None;
        }
        let slot = match canonical_aux_mode(mode) {
            "memory" => &self.separate_parameters.memory,
            "emotion" => &self.separate_parameters.emotion,
            "translate" => &self.separate_parameters.translate,
            "otherAx" => &self.separate_parameters.other_ax,
            _ => return None,
        };
        if slot.is_empty() {
            None
        } else {
            Some(slot)
        }
    }
}

pub fn canonical_embed_provider(raw: &str) -> String {
    let norm: String = raw
        .trim()
        .to_ascii_lowercase()
        .chars()
        .map(|c| if c.is_whitespace() { '_' } else { c })
        .collect();
    match norm.as_str() {
        "" => "openai".to_string(),
        "google" | "google_ai" => "gemini".to_string(),
        "lm_studio" => "lmstudio".to_string(),
        "vertex-gemini" | "vertex-openai" => "vertex".to_string(),
        _ => norm,
    }
}

pub fn embed_provider_allows_empty_key(provider: &str) -> bool {
    matches!(
        canonical_embed_provider(provider).as_str(),
        "ollama" | "lmstudio"
    )
}

pub fn normalize_embedding_config(cfg: &mut EmbeddingConfig) {
    cfg.provider = canonical_embed_provider(&cfg.provider);
    cfg.base_url = cfg.base_url.trim().to_string();
    cfg.api_key = cfg.api_key.trim().to_string();
    cfg.model = cfg.model.trim().to_string();
    if cfg.provider == "ollama" && cfg.base_url.is_empty() {
        cfg.base_url = DEFAULT_OLLAMA_EMBED_URL.to_string();
    }
    if cfg.timeout_ms == 0 {
        cfg.timeout_ms = DEFAULT_EMBED_TIMEOUT_MS;
    } else {
        cfg.timeout_ms = cfg.timeout_ms.clamp(1_000, 600_000);
    }
}

pub fn is_embedding_configured(cfg: &EmbeddingConfig) -> bool {
    let prov = canonical_embed_provider(&cfg.provider);
    if cfg.model.trim().is_empty() && prov != "custom" {
        return false;
    }
    match prov.as_str() {
        "vertex" => !cfg.api_key.trim().is_empty() && !cfg.base_url.trim().is_empty(),
        "custom" => !cfg.base_url.trim().is_empty(),
        _ => embed_provider_allows_empty_key(&prov) || !cfg.api_key.trim().is_empty(),
    }
}

fn strip_nulls_in_object(val: &mut Value) {
    if let Value::Object(map) = val {
        map.retain(|_, v| !v.is_null());
        for (_, v) in map.iter_mut() {
            if v.is_object() {
                strip_nulls_in_object(v);
            } else if let Value::Array(arr) = v {
                for item in arr.iter_mut() {
                    if item.is_object() {
                        strip_nulls_in_object(item);
                    }
                }
            }
        }
    }
}

pub fn load_config(root: &Path) -> RelayConfig {
    let path = resolve_read_path(root, CONFIG_FILE, LEGACY_CONFIG_FILE);
    let Ok(raw_str) = fs::read_to_string(&path) else {
        return RelayConfig::default();
    };
    let mut val = match serde_json::from_str::<Value>(&raw_str) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("[Config] 설정 파일 파싱 실패 ({}): {e}", path.display());
            return RelayConfig::default();
        }
    };
    strip_nulls_in_object(&mut val);
    let mut cfg = match serde_json::from_value::<RelayConfig>(val) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("[Config] 설정 역직렬화 실패 ({}): {e}", path.display());
            return RelayConfig::default();
        }
    };
    if cfg.aux_profile_id.is_empty() {
        cfg.aux_profile_id = DEFAULT_AUX_PROFILE_ID.to_string();
    }
    normalize_separate_models(&mut cfg);
    if cfg.direct_preset_id.is_empty() {
        cfg.direct_preset_id = BUNDLED_LEAVE_PRESET_ID.to_string();
    }
    cfg.direct_history_mode = normalize_direct_history_mode(&cfg.direct_history_mode);
    cfg.direct_pipeline_mode = normalize_direct_pipeline_mode(&cfg.direct_pipeline_mode);
    normalize_embedding_config(&mut cfg.embedding);
    if !cfg.backend_plugins.is_object() {
        cfg.backend_plugins = Value::Object(Map::new());
    }
    cfg
}

pub fn save_config(root: &Path, cfg: &RelayConfig) -> io::Result<()> {
    let json = serde_json::to_vec_pretty(cfg)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    write_atomic_private(&root.join(CONFIG_FILE), &json)
}
