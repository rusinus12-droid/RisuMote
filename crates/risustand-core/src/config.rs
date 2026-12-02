//! Persistent configuration schema, normalization, atomic save, and client sanitization.

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::atomic_fs::write_atomic_private;

pub const CONFIG_FILE: &str = ".risustand-config.json";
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
    pub id: String,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    pub provider_type: String,
    pub base_url: String,
    pub api_key: String,
    pub model: String,
    pub temperature: Value,
    pub max_tokens: Value,
    pub override_mode: String,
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
    pub enabled: bool,
    pub use_active_profile: bool,
    pub profile_id: String,
    pub auto_translate_output: bool,
    pub auto_translate_input: bool,
    pub target_lang: String,
    pub provider_type: String,
    pub base_url: String,
    pub api_key: String,
    pub model: String,
    pub prompt: String,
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
    pub source: String,
    pub provider: String,
    pub api_url: String,
    pub api_key: String,
    pub model: String,
    pub width: u32,
    pub height: u32,
    pub steps: u32,
    pub scale: f64,
    pub sampler: String,
    pub noise_schedule: String,
    pub negative_base: String,
    pub variety_plus: bool,
    pub sm: bool,
    pub sm_dyn: bool,
    pub cfg_rescale: f64,
    pub comfy_workflow_json: String,
    pub comfy_pos_node_id: String,
    pub comfy_pos_input_name: String,
    pub comfy_neg_node_id: String,
    pub comfy_neg_input_name: String,
    pub comfy_timeout_ms: u64,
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
    pub enabled: bool,
    pub provider: String,
    pub api_url: String,
    pub api_key: String,
    pub model: String,
    pub fish_tag_style: String,
    pub format: String,
    pub parse_mode: String,
    pub llm_source: String,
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
    pub active_profile_id: String,
    pub aux_profile_id: String,
    pub direct_preset_id: String,
    pub direct_history_mode: String,
    pub direct_pipeline_mode: String,
    pub remote_toggle_values: BTreeMap<String, String>,
    pub disabled_lore_entries: BTreeMap<String, Vec<String>>,
    pub enabled_module_lore_entries: BTreeMap<String, Vec<String>>,
    pub pinned_lore_entries: BTreeMap<String, Vec<String>>,
    pub preset_toggles: Vec<Value>,
    pub backend_plugins: Value,
    pub remote_direct_only: bool,
    pub bot_thumbs: BTreeMap<String, Value>,
    pub image_gen: ImageGenConfig,
    pub tts: TtsConfig,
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

pub fn load_config(root: &Path) -> RelayConfig {
    let path = root.join(CONFIG_FILE);
    let Ok(raw_str) = fs::read_to_string(path) else {
        return RelayConfig::default();
    };
    let Ok(mut cfg) = serde_json::from_str::<RelayConfig>(&raw_str) else {
        return RelayConfig::default();
    };
    if cfg.aux_profile_id.is_empty() {
        cfg.aux_profile_id = "inherit".to_string();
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

pub fn detect_provider_preset_id(
    provider: Option<&str>,
    provider_type: &str,
    base_url: &str,
) -> String {
    if let Some(p) = provider.map(str::trim).filter(|s| !s.is_empty()) {
        return p.to_ascii_lowercase();
    }
    let u = base_url.trim().to_ascii_lowercase();
    if u.contains("openrouter.ai") {
        return "openrouter".to_string();
    }
    if u.contains("ollama.com") {
        return "ollama_cloud".to_string();
    }
    if u.contains("api.openai.com") {
        return "openai".to_string();
    }
    if u.contains("api.anthropic.com") {
        return "claude".to_string();
    }
    if u.contains("generativelanguage.googleapis.com") {
        return "gemini".to_string();
    }
    if u.contains("api.deepseek.com") {
        return "deepseek".to_string();
    }
    if u.contains("11434") {
        return "ollama".to_string();
    }
    if u.contains("1234") {
        return "lmstudio".to_string();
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
}
