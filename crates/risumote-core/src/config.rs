// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! Persistent configuration schema, normalization, atomic save, and client sanitization.

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::Path;
use std::sync::OnceLock;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use url::Url;

use crate::atomic_fs::{resolve_read_path, write_atomic_private};
use crate::lenient_serde;

const BOOTSTRAP_CONSTANTS_JSON: &str = include_str!("../../../web/bootstrap-constants.json");

pub const CONFIG_FILE: &str = ".risumote-config.json";
pub const LEGACY_CONFIG_FILE: &str = ".risustand-config.json";
pub const DEFAULT_NEGATIVE_BASE: &str = "nsfw, lowres, artistic error, film grain, scan artifacts, worst quality, bad quality, jpeg artifacts, very displeasing, chromatic aberration, dithering, halftone, screentone";

pub fn mask_key(k: &str) -> String {
    if k.is_empty() {
        return String::new();
    }
    let chars: Vec<char> = k.chars().collect();
    if chars.len() <= 8 {
        return "****".to_string();
    }
    let head: String = chars.iter().take(4).collect();
    let tail: String = chars.iter().skip(chars.len() - 4).collect();
    format!("{head}...{tail}")
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ModelProfile {
    #[serde(deserialize_with = "lenient_serde::string_or_default")]
    pub id: String,
    #[serde(deserialize_with = "lenient_serde::string_or_default")]
    pub name: String,
    #[serde(
        skip_serializing_if = "Option::is_none",
        deserialize_with = "lenient_serde::opt_string"
    )]
    pub provider: Option<String>,
    #[serde(deserialize_with = "lenient_serde::string_or_default")]
    pub provider_type: String,
    #[serde(deserialize_with = "lenient_serde::string_or_default")]
    pub base_url: String,
    #[serde(deserialize_with = "lenient_serde::string_or_default")]
    pub api_key: String,
    #[serde(deserialize_with = "lenient_serde::string_or_default")]
    pub model: String,
    pub temperature: Value,
    pub max_tokens: Value,
    #[serde(deserialize_with = "lenient_serde::string_or_default")]
    pub override_mode: String,
    #[serde(deserialize_with = "lenient_serde::string_or_default")]
    pub system_override: String,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl Default for ModelProfile {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: String::new(),
            provider: None,
            provider_type: "openai_compat".to_string(),
            base_url: String::new(),
            api_key: String::new(),
            model: String::new(),
            temperature: Value::String(String::new()),
            max_tokens: Value::String(String::new()),
            override_mode: "off".to_string(),
            system_override: String::new(),
            extra: Map::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TranslatorConfig {
    #[serde(deserialize_with = "lenient_serde::bool_or_default")]
    pub enabled: bool,
    #[serde(deserialize_with = "lenient_serde::bool_or_default")]
    pub use_active_profile: bool,
    #[serde(deserialize_with = "lenient_serde::string_or_default")]
    pub profile_id: String,
    #[serde(deserialize_with = "lenient_serde::bool_or_default")]
    pub auto_translate_output: bool,
    #[serde(deserialize_with = "lenient_serde::bool_or_default")]
    pub auto_translate_input: bool,
    #[serde(deserialize_with = "lenient_serde::string_or_default")]
    pub target_lang: String,
    #[serde(deserialize_with = "lenient_serde::string_or_default")]
    pub provider_type: String,
    #[serde(deserialize_with = "lenient_serde::string_or_default")]
    pub base_url: String,
    #[serde(deserialize_with = "lenient_serde::string_or_default")]
    pub api_key: String,
    #[serde(deserialize_with = "lenient_serde::string_or_default")]
    pub model: String,
    #[serde(deserialize_with = "lenient_serde::string_or_default")]
    pub prompt: String,
    #[serde(deserialize_with = "lenient_serde::string_or_default")]
    pub input_prompt: String,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl Default for TranslatorConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            use_active_profile: true,
            profile_id: String::new(),
            auto_translate_output: false,
            auto_translate_input: false,
            target_lang: "Korean".to_string(),
            provider_type: "gemini".to_string(),
            base_url: "https://generativelanguage.googleapis.com/v1beta".to_string(),
            api_key: String::new(),
            model: "gemini-2.5-flash".to_string(),
            prompt: "Translate the following roleplay/novel text naturally into Korean. Preserve tone, nuance, and formatting. Output ONLY the translated text without explanations.".to_string(),
            input_prompt: "Translate the following Korean user roleplay input naturally into English. Output ONLY the translated English text.".to_string(),
            extra: Map::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ImageGenConfig {
    #[serde(deserialize_with = "lenient_serde::string_or_default")]
    pub source: String,
    #[serde(deserialize_with = "lenient_serde::string_or_default")]
    pub provider: String,
    #[serde(deserialize_with = "lenient_serde::string_or_default")]
    pub api_url: String,
    #[serde(deserialize_with = "lenient_serde::string_or_default")]
    pub api_key: String,
    #[serde(deserialize_with = "lenient_serde::string_or_default")]
    pub model: String,
    #[serde(deserialize_with = "lenient_serde::u32_or_default")]
    pub width: u32,
    #[serde(deserialize_with = "lenient_serde::u32_or_default")]
    pub height: u32,
    #[serde(deserialize_with = "lenient_serde::u32_or_default")]
    pub steps: u32,
    #[serde(deserialize_with = "lenient_serde::f64_or_default")]
    pub scale: f64,
    #[serde(deserialize_with = "lenient_serde::string_or_default")]
    pub sampler: String,
    #[serde(deserialize_with = "lenient_serde::string_or_default")]
    pub noise_schedule: String,
    #[serde(deserialize_with = "lenient_serde::string_or_default")]
    pub negative_base: String,
    #[serde(deserialize_with = "lenient_serde::bool_or_default")]
    pub variety_plus: bool,
    #[serde(deserialize_with = "lenient_serde::bool_or_default")]
    pub sm: bool,
    #[serde(deserialize_with = "lenient_serde::bool_or_default")]
    pub sm_dyn: bool,
    #[serde(deserialize_with = "lenient_serde::f64_or_default")]
    pub cfg_rescale: f64,
    #[serde(deserialize_with = "lenient_serde::string_or_default")]
    pub comfy_workflow_json: String,
    #[serde(deserialize_with = "lenient_serde::string_or_default")]
    pub comfy_pos_node_id: String,
    #[serde(deserialize_with = "lenient_serde::string_or_default")]
    pub comfy_pos_input_name: String,
    #[serde(deserialize_with = "lenient_serde::string_or_default")]
    pub comfy_neg_node_id: String,
    #[serde(deserialize_with = "lenient_serde::string_or_default")]
    pub comfy_neg_input_name: String,
    #[serde(deserialize_with = "lenient_serde::u64_or_default")]
    pub comfy_timeout_ms: u64,
    #[serde(deserialize_with = "lenient_serde::string_or_default")]
    pub openai_quality: String,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl Default for ImageGenConfig {
    fn default() -> Self {
        Self {
            source: "pc_risu".to_string(),
            provider: "novelai".to_string(),
            api_url: String::new(),
            api_key: String::new(),
            model: "nai-diffusion-4-5-full".to_string(),
            width: 1024,
            height: 1024,
            steps: 28,
            scale: 5.0,
            sampler: "k_euler_ancestral".to_string(),
            noise_schedule: "karras".to_string(),
            negative_base: DEFAULT_NEGATIVE_BASE.to_string(),
            variety_plus: false,
            sm: false,
            sm_dyn: false,
            cfg_rescale: 0.0,
            comfy_workflow_json: String::new(),
            comfy_pos_node_id: String::new(),
            comfy_pos_input_name: "text".to_string(),
            comfy_neg_node_id: String::new(),
            comfy_neg_input_name: "text".to_string(),
            comfy_timeout_ms: 120_000,
            openai_quality: "standard".to_string(),
            extra: Map::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TtsConfig {
    #[serde(deserialize_with = "lenient_serde::bool_or_default")]
    pub enabled: bool,
    #[serde(deserialize_with = "lenient_serde::string_or_default")]
    pub provider: String,
    #[serde(deserialize_with = "lenient_serde::string_or_default")]
    pub api_url: String,
    #[serde(deserialize_with = "lenient_serde::string_or_default")]
    pub api_key: String,
    #[serde(deserialize_with = "lenient_serde::string_or_default")]
    pub model: String,
    #[serde(deserialize_with = "lenient_serde::string_or_default")]
    pub fish_tag_style: String,
    #[serde(deserialize_with = "lenient_serde::string_or_default")]
    pub format: String,
    #[serde(deserialize_with = "lenient_serde::string_or_default")]
    pub parse_mode: String,
    #[serde(deserialize_with = "lenient_serde::string_or_default")]
    pub llm_source: String,
    #[serde(deserialize_with = "lenient_serde::u64_or_default")]
    pub timeout_ms: u64,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl Default for TtsConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            provider: "fish_local".to_string(),
            api_url: String::new(),
            api_key: String::new(),
            model: "s2-pro".to_string(),
            fish_tag_style: "brackets".to_string(),
            format: "mp3".to_string(),
            parse_mode: "hybrid".to_string(),
            llm_source: "translator".to_string(),
            timeout_ms: 60_000,
            extra: Map::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct RelayConfig {
    #[serde(deserialize_with = "lenient_serde::string_or_default")]
    pub active_profile_id: String,
    #[serde(deserialize_with = "lenient_serde::string_or_default")]
    pub aux_profile_id: String,
    #[serde(deserialize_with = "lenient_serde::string_or_default")]
    pub direct_preset_id: String,
    #[serde(deserialize_with = "lenient_serde::string_or_default")]
    pub direct_history_mode: String,
    #[serde(deserialize_with = "lenient_serde::string_or_default")]
    pub direct_pipeline_mode: String,
    #[serde(deserialize_with = "lenient_serde::bool_or_default")]
    pub direct_guards_enabled: bool,
    #[serde(deserialize_with = "lenient_serde::btree_map_string_or_default")]
    pub remote_toggle_values: BTreeMap<String, String>,
    #[serde(deserialize_with = "lenient_serde::btree_map_vec_string_or_default")]
    pub disabled_lore_entries: BTreeMap<String, Vec<String>>,
    #[serde(deserialize_with = "lenient_serde::btree_map_vec_string_or_default")]
    pub enabled_module_lore_entries: BTreeMap<String, Vec<String>>,
    #[serde(deserialize_with = "lenient_serde::btree_map_vec_string_or_default")]
    pub pinned_lore_entries: BTreeMap<String, Vec<String>>,
    #[serde(deserialize_with = "lenient_serde::vec_value_or_default")]
    pub preset_toggles: Vec<Value>,
    #[serde(deserialize_with = "lenient_serde::value_or_object")]
    pub backend_plugins: Value,
    #[serde(deserialize_with = "lenient_serde::bool_or_default")]
    pub remote_direct_only: bool,
    #[serde(deserialize_with = "lenient_serde::btree_map_value_or_default")]
    pub bot_thumbs: BTreeMap<String, Value>,
    pub image_gen: ImageGenConfig,
    pub tts: TtsConfig,
    #[serde(deserialize_with = "lenient_serde::vec_skip_invalid")]
    pub profiles: Vec<ModelProfile>,
    pub translator: TranslatorConfig,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl Default for RelayConfig {
    fn default() -> Self {
        Self {
            active_profile_id: String::new(),
            aux_profile_id: "inherit".to_string(),
            direct_preset_id: "bundled:leave".to_string(),
            direct_history_mode: "chunked".to_string(),
            direct_pipeline_mode: "single".to_string(),
            direct_guards_enabled: true,
            remote_toggle_values: BTreeMap::new(),
            disabled_lore_entries: BTreeMap::new(),
            enabled_module_lore_entries: BTreeMap::new(),
            pinned_lore_entries: BTreeMap::new(),
            preset_toggles: Vec::new(),
            backend_plugins: Value::Object(Map::new()),
            remote_direct_only: true,
            bot_thumbs: BTreeMap::new(),
            image_gen: ImageGenConfig::default(),
            tts: TtsConfig::default(),
            profiles: default_profiles(),
            translator: TranslatorConfig::default(),
            extra: Map::new(),
        }
    }
}

fn default_profiles() -> Vec<ModelProfile> {
    vec![
        ModelProfile {
            id: "preset-openrouter".to_string(),
            name: "OpenRouter (예시)".to_string(),
            provider: None,
            provider_type: "openai_compat".to_string(),
            base_url: "https://openrouter.ai/api/v1/chat/completions".to_string(),
            api_key: String::new(),
            model: "anthropic/claude-3.7-sonnet".to_string(),
            temperature: Value::String(String::new()),
            max_tokens: Value::String(String::new()),
            override_mode: "off".to_string(),
            system_override: String::new(),
            extra: Map::new(),
        },
        ModelProfile {
            id: "preset-gemini".to_string(),
            name: "Google Gemini (예시)".to_string(),
            provider: None,
            provider_type: "gemini".to_string(),
            base_url: "https://generativelanguage.googleapis.com/v1beta".to_string(),
            api_key: String::new(),
            model: "gemini-2.5-pro".to_string(),
            temperature: Value::String(String::new()),
            max_tokens: Value::String(String::new()),
            override_mode: "off".to_string(),
            system_override: String::new(),
            extra: Map::new(),
        },
        ModelProfile {
            id: "preset-claude".to_string(),
            name: "Anthropic Claude (예시)".to_string(),
            provider: None,
            provider_type: "anthropic".to_string(),
            base_url: "https://api.anthropic.com/v1/messages".to_string(),
            api_key: String::new(),
            model: "claude-sonnet-4-20250514".to_string(),
            temperature: Value::String(String::new()),
            max_tokens: Value::String("4096".to_string()),
            override_mode: "off".to_string(),
            system_override: String::new(),
            extra: Map::new(),
        },
    ]
}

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
        cfg.aux_profile_id = "inherit".to_string();
    }
    if cfg.direct_preset_id.is_empty() {
        cfg.direct_preset_id = "bundled:leave".to_string();
    }
    cfg.direct_history_mode = normalize_direct_history_mode(&cfg.direct_history_mode);
    cfg.direct_pipeline_mode = normalize_direct_pipeline_mode(&cfg.direct_pipeline_mode);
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

fn json_scalar_to_string(v: &Value) -> String {
    match v {
        Value::Null => String::new(),
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct BootstrapPresetEndpoint {
    id: String,
    #[serde(default)]
    endpoint: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct BootstrapConstantsPresets {
    ai_provider_presets: Vec<BootstrapPresetEndpoint>,
}

struct ProviderEndpointInfo {
    id: String,
    host_port: Option<(String, Option<u16>)>,
}

fn provider_endpoints_cache() -> &'static [ProviderEndpointInfo] {
    static CACHE: OnceLock<Vec<ProviderEndpointInfo>> = OnceLock::new();
    CACHE.get_or_init(|| {
        let Ok(parsed) =
            serde_json::from_str::<BootstrapConstantsPresets>(BOOTSTRAP_CONSTANTS_JSON)
        else {
            return Vec::new();
        };
        parsed
            .ai_provider_presets
            .into_iter()
            .map(|p| {
                let host_port = Url::parse(&p.endpoint.to_ascii_lowercase())
                    .ok()
                    .and_then(|u| {
                        u.host_str()
                            .map(|h| (h.to_string(), u.port_or_known_default()))
                    });
                ProviderEndpointInfo {
                    id: p.id,
                    host_port,
                }
            })
            .collect()
    })
}

pub fn detect_provider_preset_id(
    provider: Option<&str>,
    provider_type: &str,
    base_url: &str,
) -> String {
    if let Some(p) = provider.map(str::trim).filter(|s| !s.is_empty()) {
        let low = p.to_ascii_lowercase();
        if provider_endpoints_cache().iter().any(|item| item.id == low) {
            return low;
        }
    }
    let u = base_url.trim().to_ascii_lowercase();
    if !u.is_empty() {
        if let Ok(bu) = Url::parse(&u) {
            let bu_host = bu.host_str().map(str::to_string);
            let bu_port = bu.port_or_known_default();
            for item in provider_endpoints_cache() {
                if item.id == "custom" || item.id == "novita-coding" {
                    continue;
                }
                if let Some((ep_host, ep_port)) = &item.host_port {
                    if bu_host.as_deref() == Some(ep_host.as_str()) && bu_port == *ep_port {
                        if item.id == "z-ai" && u.contains("/coding/") {
                            return "z-ai-coding".to_string();
                        }
                        return item.id.clone();
                    }
                }
            }
        }
        if u.contains("11434") {
            return "ollama".to_string();
        }
        if u.contains("1234") {
            return "lmstudio".to_string();
        }
    }
    match provider_type {
        "anthropic" => "claude".to_string(),
        "gemini" => "gemini".to_string(),
        _ => "custom".to_string(),
    }
}

/// Produce the sanitized JSON returned by `/api/router/config` (never exposes raw API keys).
pub fn sanitize_config_for_client(cfg: &RelayConfig) -> Value {
    let mut img_val = serde_json::to_value(&cfg.image_gen).unwrap_or(Value::Object(Map::new()));
    if let Some(obj) = img_val.as_object_mut() {
        let key = obj
            .remove("apiKey")
            .and_then(|v| v.as_str().map(str::to_string))
            .unwrap_or_default();
        obj.insert("hasKey".to_string(), Value::Bool(!key.is_empty()));
        obj.insert("keyPreview".to_string(), Value::String(mask_key(&key)));
    }

    let mut tts_val = serde_json::to_value(&cfg.tts).unwrap_or(Value::Object(Map::new()));
    if let Some(obj) = tts_val.as_object_mut() {
        let key = obj
            .remove("apiKey")
            .and_then(|v| v.as_str().map(str::to_string))
            .unwrap_or_default();
        obj.insert("hasKey".to_string(), Value::Bool(!key.is_empty()));
        obj.insert("keyPreview".to_string(), Value::String(mask_key(&key)));
    }

    let mut tr_val = serde_json::to_value(&cfg.translator).unwrap_or(Value::Object(Map::new()));
    if let Some(obj) = tr_val.as_object_mut() {
        let key = obj
            .remove("apiKey")
            .and_then(|v| v.as_str().map(str::to_string))
            .unwrap_or_default();
        obj.insert("hasKey".to_string(), Value::Bool(!key.is_empty()));
        obj.insert("keyPreview".to_string(), Value::String(mask_key(&key)));
    }

    let profiles: Vec<Value> = cfg
        .profiles
        .iter()
        .map(|p| {
            serde_json::json!({
                "id": p.id,
                "name": p.name,
                "provider": detect_provider_preset_id(p.provider.as_deref(), &p.provider_type, &p.base_url),
                "providerType": p.provider_type,
                "baseUrl": p.base_url,
                "hasKey": !p.api_key.is_empty(),
                "keyPreview": mask_key(&p.api_key),
                "model": p.model,
                "temperature": json_scalar_to_string(&p.temperature),
                "maxTokens": json_scalar_to_string(&p.max_tokens),
                "overrideMode": if p.override_mode.is_empty() { "off" } else { &p.override_mode },
                "systemOverride": p.system_override,
            })
        })
        .collect();

    serde_json::json!({
        "activeProfileId": cfg.active_profile_id,
        "auxProfileId": if cfg.aux_profile_id.is_empty() { "inherit" } else { &cfg.aux_profile_id },
        "directPresetId": if cfg.direct_preset_id.is_empty() { "bundled:leave" } else { &cfg.direct_preset_id },
        "directHistoryMode": normalize_direct_history_mode(&cfg.direct_history_mode),
        "directPipelineMode": normalize_direct_pipeline_mode(&cfg.direct_pipeline_mode),
        "directGuardsEnabled": cfg.direct_guards_enabled,
        "directPresets": [],
        "presetDefaultToggleValues": {},
        "remoteToggleValues": cfg.remote_toggle_values,
        "disabledLoreEntries": cfg.disabled_lore_entries,
        "enabledModuleLoreEntries": cfg.enabled_module_lore_entries,
        "pinnedLoreEntries": cfg.pinned_lore_entries,
        "presetToggles": cfg.preset_toggles,
        "backendPlugins": cfg.backend_plugins,
        "remoteDirectOnly": cfg.remote_direct_only,
        "imageGen": img_val,
        "tts": tts_val,
        "profiles": profiles,
        "translator": tr_val,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitize_strips_secrets_and_preserves_unknown_fields() {
        let raw = serde_json::json!({
            "activeProfileId": "p1",
            "customFutureField": { "nested": 42 },
            "profiles": [{
                "id": "p1",
                "name": "Test",
                "providerType": "openai_compat",
                "baseUrl": "https://api.openai.com/v1/chat/completions",
                "apiKey": "sk-secret-1234567890",
                "model": "gpt-4.1"
            }],
            "translator": {
                "apiKey": "gem-secret-abcdef1234"
            }
        });
        let cfg: RelayConfig = serde_json::from_value(raw).unwrap();
        assert_eq!(cfg.extra.get("customFutureField").unwrap()["nested"], 42);

        let sanitized = sanitize_config_for_client(&cfg);
        assert!(sanitized["profiles"][0].get("apiKey").is_none());
        assert_eq!(sanitized["profiles"][0]["hasKey"], true);
        assert_eq!(sanitized["profiles"][0]["keyPreview"], "sk-s...7890");
        assert!(sanitized["translator"].get("apiKey").is_none());
        assert_eq!(sanitized["translator"]["hasKey"], true);
        assert_eq!(sanitized["translator"]["keyPreview"], "gem-...1234");
    }

    #[test]
    fn load_real_workspace_config_if_present() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        if root.join(CONFIG_FILE).exists() {
            let cfg = load_config(&root);
            assert!(!cfg.profiles.is_empty());
            let roundtrip = serde_json::to_value(&cfg).unwrap();
            assert!(roundtrip.is_object());
        }
    }

    #[test]
    fn lenient_config_loading_and_38_provider_detection() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("rs_cfg_lenient_{nanos}"));
        std::fs::create_dir_all(&dir).unwrap();

        let legacy_json = serde_json::json!({
            "activeProfileId": "p-groq",
            "auxProfileId": null,
            "remoteDirectOnly": null,
            "remoteToggleValues": {
                "toggle_a": 1,
                "toggle_null": null
            },
            "imageGen": {
                "width": 1024.0,
                "steps": "28",
                "scale": "5.5",
                "varietyPlus": "true"
            },
            "translator": {
                "enabled": "false",
                "profileId": null
            },
            "profiles": [
                {
                    "id": "p-together",
                    "name": "Together",
                    "provider": null,
                    "providerType": "openai_compat",
                    "baseUrl": "https://api.together.xyz/v1/chat/completions",
                    "apiKey": "tgp-secret-key-9999",
                    "model": "llama-3.3-70b"
                },
                {
                    "id": "p-zai-coding",
                    "name": "ZAI",
                    "providerType": "openai_compat",
                    "baseUrl": "https://api.z.ai/api/coding/paas/v4/chat/completions",
                    "apiKey": "zai-key",
                    "model": "glm-4.7"
                }
            ]
        });
        std::fs::write(
            dir.join(CONFIG_FILE),
            serde_json::to_string_pretty(&legacy_json).unwrap(),
        )
        .unwrap();

        let cfg = load_config(&dir);
        assert_eq!(cfg.active_profile_id, "p-groq");
        assert_eq!(cfg.aux_profile_id, "inherit");
        assert!(cfg.remote_direct_only);
        assert!(cfg.direct_guards_enabled);
        assert!(RelayConfig::default().direct_guards_enabled);

        let guards_off_val = serde_json::json!({ "directGuardsEnabled": false });
        let guards_off_cfg: RelayConfig = serde_json::from_value(guards_off_val).unwrap();
        assert!(!guards_off_cfg.direct_guards_enabled);
        assert_eq!(cfg.image_gen.width, 1024);
        assert_eq!(cfg.image_gen.steps, 28);
        assert!((cfg.image_gen.scale - 5.5).abs() < 1e-6);
        assert!(cfg.image_gen.variety_plus);
        assert_eq!(
            cfg.remote_toggle_values.get("toggle_a").map(String::as_str),
            Some("1")
        );
        assert!(!cfg.remote_toggle_values.contains_key("toggle_null"));
        assert_eq!(cfg.profiles.len(), 2);

        let sanitized = sanitize_config_for_client(&cfg);
        assert_eq!(sanitized["profiles"][0]["provider"], "together");
        assert_eq!(sanitized["profiles"][1]["provider"], "z-ai-coding");
        assert_eq!(
            detect_provider_preset_id(
                None,
                "openai_compat",
                "https://api.cerebras.ai/v1/chat/completions"
            ),
            "cerebras"
        );
        assert_eq!(
            detect_provider_preset_id(
                None,
                "openai_compat",
                "https://api.moonshot.ai/v1/chat/completions"
            ),
            "kimi"
        );

        let ts = crate::iso_utc_now();
        assert!(ts.ends_with('Z') && ts.contains('T') && ts.len() == 24);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
