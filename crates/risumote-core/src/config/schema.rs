// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! Persistent configuration schema structs and default values.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use super::{DEFAULT_AUX_PROFILE_ID, DEFAULT_NEGATIVE_BASE};
use crate::constants::{
    BUNDLED_LEAVE_PRESET_ID, DEFAULT_ANTHROPIC_MESSAGES_URL, DEFAULT_CLAUDE_MAX_TOKENS,
    DEFAULT_COMFY_TIMEOUT_MS, DEFAULT_EMBED_MODEL, DEFAULT_EMBED_TIMEOUT_MS,
    DEFAULT_GEMINI_API_BASE, DEFAULT_IMAGE_HEIGHT, DEFAULT_IMAGE_SCALE, DEFAULT_IMAGE_STEPS,
    DEFAULT_IMAGE_WIDTH, DEFAULT_TTS_TIMEOUT_MS,
};
use crate::lenient_serde;

const DEFAULT_OPENROUTER_CHAT_URL: &str = "https://openrouter.ai/api/v1/chat/completions";
const DEFAULT_OPENROUTER_MODEL: &str = "anthropic/claude-3.7-sonnet";
const DEFAULT_GEMINI_PRO_MODEL: &str = "gemini-2.5-pro";
const DEFAULT_GEMINI_FLASH_MODEL: &str = "gemini-2.5-flash";
const DEFAULT_CLAUDE_MODEL: &str = "claude-sonnet-4-20250514";
const DEFAULT_NAI_MODEL: &str = "nai-diffusion-4-5-full";
const DEFAULT_NAI_SAMPLER: &str = "k_euler_ancestral";
const DEFAULT_NAI_NOISE_SCHEDULE: &str = "karras";
const DEFAULT_TTS_MODEL: &str = "s2-pro";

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
            base_url: DEFAULT_GEMINI_API_BASE.to_string(),
            api_key: String::new(),
            model: DEFAULT_GEMINI_FLASH_MODEL.to_string(),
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
            model: DEFAULT_NAI_MODEL.to_string(),
            width: DEFAULT_IMAGE_WIDTH,
            height: DEFAULT_IMAGE_HEIGHT,
            steps: DEFAULT_IMAGE_STEPS,
            scale: DEFAULT_IMAGE_SCALE,
            sampler: DEFAULT_NAI_SAMPLER.to_string(),
            noise_schedule: DEFAULT_NAI_NOISE_SCHEDULE.to_string(),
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
            comfy_timeout_ms: DEFAULT_COMFY_TIMEOUT_MS,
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
            model: DEFAULT_TTS_MODEL.to_string(),
            fish_tag_style: "brackets".to_string(),
            format: "mp3".to_string(),
            parse_mode: "hybrid".to_string(),
            llm_source: "translator".to_string(),
            timeout_ms: DEFAULT_TTS_TIMEOUT_MS,
            extra: Map::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct EmbeddingConfig {
    #[serde(deserialize_with = "lenient_serde::string_or_default")]
    pub provider: String,
    #[serde(alias = "url", deserialize_with = "lenient_serde::string_or_default")]
    pub base_url: String,
    #[serde(alias = "key", deserialize_with = "lenient_serde::string_or_default")]
    pub api_key: String,
    #[serde(deserialize_with = "lenient_serde::string_or_default")]
    pub model: String,
    #[serde(alias = "timeout", deserialize_with = "lenient_serde::u64_or_default")]
    pub timeout_ms: u64,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl Default for EmbeddingConfig {
    fn default() -> Self {
        Self {
            provider: "openai".to_string(),
            base_url: String::new(),
            api_key: String::new(),
            model: DEFAULT_EMBED_MODEL.to_string(),
            timeout_ms: DEFAULT_EMBED_TIMEOUT_MS,
            extra: Map::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", default)]
pub struct AuxModelRoutes {
    #[serde(deserialize_with = "lenient_serde::string_or_default")]
    pub memory: String,
    #[serde(deserialize_with = "lenient_serde::string_or_default")]
    pub emotion: String,
    #[serde(deserialize_with = "lenient_serde::string_or_default")]
    pub translate: String,
    #[serde(deserialize_with = "lenient_serde::string_or_default")]
    pub other_ax: String,
}

impl Default for AuxModelRoutes {
    fn default() -> Self {
        Self {
            memory: DEFAULT_AUX_PROFILE_ID.to_string(),
            emotion: DEFAULT_AUX_PROFILE_ID.to_string(),
            translate: DEFAULT_AUX_PROFILE_ID.to_string(),
            other_ax: DEFAULT_AUX_PROFILE_ID.to_string(),
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct SeparateParameterSlot {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub temperature: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_tokens: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub top_p: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub min_p: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub top_k: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub frequency_penalty: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub presence_penalty: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub repetition_penalty: Option<f64>,
}

impl SeparateParameterSlot {
    pub fn is_empty(&self) -> bool {
        self.temperature.is_none()
            && self.max_tokens.is_none()
            && self.top_p.is_none()
            && self.min_p.is_none()
            && self.top_k.is_none()
            && self.frequency_penalty.is_none()
            && self.presence_penalty.is_none()
            && self.repetition_penalty.is_none()
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct SeparateParametersConfig {
    pub memory: SeparateParameterSlot,
    pub emotion: SeparateParameterSlot,
    pub translate: SeparateParameterSlot,
    pub other_ax: SeparateParameterSlot,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct RelayConfig {
    #[serde(deserialize_with = "lenient_serde::string_or_default")]
    pub active_profile_id: String,
    #[serde(deserialize_with = "lenient_serde::string_or_default")]
    pub aux_profile_id: String,
    pub separate_models: AuxModelRoutes,
    #[serde(deserialize_with = "lenient_serde::bool_or_default")]
    pub separate_parameters_enabled: bool,
    pub separate_parameters: SeparateParametersConfig,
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
    pub embedding: EmbeddingConfig,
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
            aux_profile_id: DEFAULT_AUX_PROFILE_ID.to_string(),
            separate_models: AuxModelRoutes::default(),
            separate_parameters_enabled: false,
            separate_parameters: SeparateParametersConfig::default(),
            direct_preset_id: BUNDLED_LEAVE_PRESET_ID.to_string(),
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
            embedding: EmbeddingConfig::default(),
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
            base_url: DEFAULT_OPENROUTER_CHAT_URL.to_string(),
            api_key: String::new(),
            model: DEFAULT_OPENROUTER_MODEL.to_string(),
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
            base_url: DEFAULT_GEMINI_API_BASE.to_string(),
            api_key: String::new(),
            model: DEFAULT_GEMINI_PRO_MODEL.to_string(),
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
            base_url: DEFAULT_ANTHROPIC_MESSAGES_URL.to_string(),
            api_key: String::new(),
            model: DEFAULT_CLAUDE_MODEL.to_string(),
            temperature: Value::String(String::new()),
            max_tokens: Value::String(DEFAULT_CLAUDE_MAX_TOKENS.to_string()),
            override_mode: "off".to_string(),
            system_override: String::new(),
            extra: Map::new(),
        },
    ]
}
