// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! Bundled MARU Provider Hub (`maru-provider-hub`) metadata, storage parsing, and secret masking.

use std::collections::HashSet;

use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const MARU_PLUGIN_NAME: &str = "maru-provider-hub";
pub const MARU_STORAGE_KEY: &str = "maru_provider_state_v2";
pub const MARU_LEGACY_STORAGE_KEY: &str = "maru_provider_state_v1";
pub const MARU_VAULT_PREFIX: &str = "maru_enc_v1:";
pub const BUNDLED_MARU_SCRIPT: &str = include_str!("../bundled/maru-provider-hub.js");

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MaruEntryInfo {
    pub id: String,
    pub entry_id: String,
    pub provider_label: String,
    pub display_name: String,
    pub model_id: String,
    pub format: String,
    pub platform: String,
    pub enabled: bool,
    pub has_key: bool,
    pub key_preview: String,
    pub vault_encrypted: bool,
    pub keyless_allowed: bool,
    pub is_special_model: bool,
    pub is_libra_dedicated: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct MaruHubStatus {
    pub plugin_name: String,
    pub loaded: bool,
    pub version: String,
    pub source: String,
    pub vault_locked: bool,
    pub has_saved_state: bool,
    pub last_error: String,
    pub entries: Vec<MaruEntryInfo>,
}

/// Mask any secret value before returning it to clients (never expose raw API keys or private keys).
pub fn mask_maru_secret(raw: &str) -> String {
    let s = raw.trim();
    if s.is_empty() {
        return String::new();
    }
    if s.starts_with(MARU_VAULT_PREFIX) {
        return "🔒 [금고 암호화됨]".to_string();
    }
    if s.contains("PRIVATE KEY") || s.starts_with('{') {
        return "🔒 [인증 JSON 저장됨]".to_string();
    }
    let first = s
        .split(['\n', ',', ';'])
        .map(str::trim)
        .find(|p| !p.is_empty())
        .unwrap_or(s);
    let chars: Vec<char> = first.chars().collect();
    if chars.len() <= 8 {
        return "••••".to_string();
    }
    let head: String = chars.iter().take(4).collect();
    let tail: String = chars.iter().skip(chars.len() - 4).collect();
    format!("{head}••••{tail}")
}

fn str_field(obj: &serde_json::Map<String, Value>, key: &str) -> String {
    obj.get(key)
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string()
}

fn bool_field(obj: &serde_json::Map<String, Value>, key: &str, default_val: bool) -> bool {
    obj.get(key).and_then(Value::as_bool).unwrap_or(default_val)
}

fn entry_has_vault_secret(api_key: &str, pc: Option<&serde_json::Map<String, Value>>) -> bool {
    if api_key.starts_with(MARU_VAULT_PREFIX) {
        return true;
    }
    let Some(pc_map) = pc else {
        return false;
    };
    const VAULT_KEYS: &[&str] = &[
        "vertexServiceAccountJson",
        "vertexExtraServiceAccountsJson",
        "bedrockSecretAccessKey",
        "copilotGithubToken",
        "extraApiKeys",
        "customHeadersJson",
    ];
    VAULT_KEYS
        .iter()
        .any(|k| str_field(pc_map, k).starts_with(MARU_VAULT_PREFIX))
}

fn resolve_entry_credentials(
    platform: &str,
    api_key: &str,
    pc: Option<&serde_json::Map<String, Value>>,
) -> (bool, String, bool, bool) {
    let keyless_allowed = platform == "ollama";
    let vault_encrypted = entry_has_vault_secret(api_key, pc);
    if vault_encrypted {
        return (
            true,
            "🔒 [금고 암호화됨]".to_string(),
            true,
            keyless_allowed,
        );
    }

    if platform == "vertex" {
        let sa = pc
            .map(|m| str_field(m, "vertexServiceAccountJson"))
            .unwrap_or_default();
        if !sa.is_empty() {
            return (true, mask_maru_secret(&sa), false, keyless_allowed);
        }
    } else if platform == "bedrock" {
        let ak = pc
            .map(|m| str_field(m, "bedrockAccessKeyId"))
            .unwrap_or_default();
        let sk = pc
            .map(|m| str_field(m, "bedrockSecretAccessKey"))
            .unwrap_or_default();
        if !ak.is_empty() && !sk.is_empty() {
            return (true, mask_maru_secret(&ak), false, keyless_allowed);
        }
    } else if platform == "copilot" {
        let gt = pc
            .map(|m| str_field(m, "copilotGithubToken"))
            .unwrap_or_default();
        if !gt.is_empty() {
            return (true, mask_maru_secret(&gt), false, keyless_allowed);
        }
    }

    if !api_key.is_empty() {
        return (true, mask_maru_secret(api_key), false, keyless_allowed);
    }
    let extra_keys = pc.map(|m| str_field(m, "extraApiKeys")).unwrap_or_default();
    if !extra_keys.is_empty() {
        return (true, mask_maru_secret(&extra_keys), false, keyless_allowed);
    }
    (false, String::new(), false, keyless_allowed)
}

fn match_registered_label(
    base_label: &str,
    enabled_pos: usize,
    registered_providers: &[(String, Value)],
    used: &mut HashSet<String>,
) -> String {
    if registered_providers.iter().any(|(n, _)| n == base_label) && !used.contains(base_label) {
        used.insert(base_label.to_string());
        return base_label.to_string();
    }
    for (name, _) in registered_providers {
        if !used.contains(name)
            && (name == base_label || name.starts_with(&format!("{base_label} (")))
        {
            used.insert(name.clone());
            return name.clone();
        }
    }
    if let Some((name, _)) = registered_providers.get(enabled_pos) {
        if !used.contains(name) {
            used.insert(name.clone());
            return name.clone();
        }
    }
    base_label.to_string()
}

/// Parse MARU saved state (`maru_provider_state_v2`) into sanitized entry metadata,
/// falling back to currently registered VM providers when storage has not yet been written.
/// Returns `(has_saved_state, vault_locked, entries)`.
pub fn parse_maru_entries_from_storage(
    raw: Option<&Value>,
    registered_providers: &[(String, Value)],
) -> (bool, bool, Vec<MaruEntryInfo>) {
    let parsed_state: Option<Value> = match raw {
        Some(Value::String(s)) => {
            let trimmed = s.trim();
            if trimmed.is_empty() || trimmed == "null" {
                None
            } else {
                serde_json::from_str::<Value>(trimmed).ok()
            }
        }
        Some(v) if v.is_object() => Some(v.clone()),
        _ => None,
    };

    let Some(state_obj) = parsed_state.as_ref().and_then(Value::as_object) else {
        let entries = registered_providers
            .iter()
            .enumerate()
            .map(|(idx, (prov_name, opts))| {
                let model_id = opts
                    .get("model")
                    .and_then(|m| m.get("id"))
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim()
                    .to_string();
                let display_name = prov_name
                    .strip_prefix("[마루] ")
                    .unwrap_or(prov_name)
                    .trim()
                    .to_string();
                let entry_id = if idx == 0 && model_id == "claude-sonnet-5-5" {
                    "default-rp".to_string()
                } else {
                    format!("vm-{idx}")
                };
                MaruEntryInfo {
                    id: format!("maru:{entry_id}"),
                    entry_id,
                    provider_label: prov_name.clone(),
                    display_name,
                    model_id,
                    format: String::new(),
                    platform: "direct".to_string(),
                    enabled: true,
                    has_key: false,
                    key_preview: String::new(),
                    vault_encrypted: false,
                    keyless_allowed: false,
                    is_special_model: false,
                    is_libra_dedicated: false,
                }
            })
            .collect();
        return (false, false, entries);
    };

    let raw_entries = state_obj
        .get("entries")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[]);

    let mut out = Vec::with_capacity(raw_entries.len());
    let mut used_labels = HashSet::new();
    let mut enabled_pos = 0usize;
    let mut any_vault_locked = false;

    for (idx, item) in raw_entries.iter().enumerate() {
        let Some(obj) = item.as_object() else {
            continue;
        };
        let entry_id = {
            let s = str_field(obj, "id");
            if s.is_empty() {
                format!("entry-{idx}")
            } else {
                s
            }
        };
        let model_id = str_field(obj, "modelId");
        let display_name = {
            let s = str_field(obj, "displayName");
            if !s.is_empty() {
                s
            } else if !model_id.is_empty() {
                model_id.clone()
            } else {
                entry_id.clone()
            }
        };
        let format = {
            let s = str_field(obj, "format");
            if s.is_empty() {
                "openai".to_string()
            } else {
                s
            }
        };
        let pc = obj.get("platformConfig").and_then(Value::as_object);
        let raw_platform = pc
            .map(|m| str_field(m, "platform"))
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "direct".to_string());
        let platform = if format == "ollama" {
            "ollama".to_string()
        } else {
            raw_platform
        };
        let enabled = bool_field(obj, "enabled", true);
        let api_key = str_field(obj, "apiKey");
        let (has_key, key_preview, vault_encrypted, keyless_allowed) =
            resolve_entry_credentials(&platform, &api_key, pc);
        if vault_encrypted {
            any_vault_locked = true;
        }
        let is_special_model = pc.is_some_and(|m| bool_field(m, "specialModel", false));
        let is_libra_dedicated = pc.is_some_and(|m| bool_field(m, "libraDedicated", false));

        let base_label = format!("[마루] {display_name}");
        let provider_label = if enabled {
            let lbl = match_registered_label(
                &base_label,
                enabled_pos,
                registered_providers,
                &mut used_labels,
            );
            enabled_pos += 1;
            lbl
        } else {
            base_label
        };

        out.push(MaruEntryInfo {
            id: format!("maru:{entry_id}"),
            entry_id,
            provider_label,
            display_name,
            model_id,
            format,
            platform,
            enabled,
            has_key,
            key_preview,
            vault_encrypted,
            keyless_allowed,
            is_special_model,
            is_libra_dedicated,
        });
    }

    (true, any_vault_locked, out)
}
