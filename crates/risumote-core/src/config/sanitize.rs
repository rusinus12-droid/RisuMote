// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! Key masking and client-safe config serialization.

use serde_json::{Map, Value};

use super::{
    detect_provider_preset_id, is_embedding_configured, normalize_direct_history_mode,
    normalize_direct_pipeline_mode, RelayConfig, DEFAULT_AUX_PROFILE_ID,
};
use crate::constants::BUNDLED_LEAVE_PRESET_ID;
use crate::util::json_scalar_to_string;

const MASK_MIN_LEN_FOR_PREVIEW: usize = 8;
const MASK_PREVIEW_EDGE: usize = 4;

pub fn mask_key(k: &str) -> String {
    if k.is_empty() {
        return String::new();
    }
    let chars: Vec<char> = k.chars().collect();
    if chars.len() <= MASK_MIN_LEN_FOR_PREVIEW {
        return "****".to_string();
    }
    let head: String = chars.iter().take(MASK_PREVIEW_EDGE).collect();
    let tail: String = chars.iter().skip(chars.len() - MASK_PREVIEW_EDGE).collect();
    format!("{head}...{tail}")
}

fn strip_api_key_field(val: &mut Value) {
    if let Some(obj) = val.as_object_mut() {
        let key = obj
            .remove("apiKey")
            .and_then(|v| v.as_str().map(str::to_string))
            .unwrap_or_default();
        obj.insert("hasKey".to_string(), Value::Bool(!key.is_empty()));
        obj.insert("keyPreview".to_string(), Value::String(mask_key(&key)));
    }
}

/// Produce the sanitized JSON returned by `/api/router/config` (never exposes raw API keys).
pub fn sanitize_config_for_client(cfg: &RelayConfig) -> Value {
    let mut img_val = serde_json::to_value(&cfg.image_gen).unwrap_or(Value::Object(Map::new()));
    strip_api_key_field(&mut img_val);

    let mut tts_val = serde_json::to_value(&cfg.tts).unwrap_or(Value::Object(Map::new()));
    strip_api_key_field(&mut tts_val);

    let mut tr_val = serde_json::to_value(&cfg.translator).unwrap_or(Value::Object(Map::new()));
    strip_api_key_field(&mut tr_val);

    let mut emb_val = serde_json::to_value(&cfg.embedding).unwrap_or(Value::Object(Map::new()));
    strip_api_key_field(&mut emb_val);
    if let Some(obj) = emb_val.as_object_mut() {
        obj.insert(
            "configured".to_string(),
            Value::Bool(is_embedding_configured(&cfg.embedding)),
        );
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
        "auxProfileId": if cfg.aux_profile_id.is_empty() { DEFAULT_AUX_PROFILE_ID } else { &cfg.aux_profile_id },
        "separateModels": cfg.separate_models,
        "separateParametersEnabled": cfg.separate_parameters_enabled,
        "separateParameters": cfg.separate_parameters,
        "directPresetId": if cfg.direct_preset_id.is_empty() { BUNDLED_LEAVE_PRESET_ID } else { &cfg.direct_preset_id },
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
        "embedding": emb_val,
        "profiles": profiles,
        "translator": tr_val,
    })
}
