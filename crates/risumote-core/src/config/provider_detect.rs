// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! Provider preset endpoint detection derived from embedded bootstrap constants.

use std::sync::OnceLock;

use serde::Deserialize;
use url::Url;

use crate::bootstrap::BOOTSTRAP_CONSTANTS_JSON;
use crate::constants::{LMSTUDIO_DEFAULT_PORT, OLLAMA_DEFAULT_PORT};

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
        if u.contains(OLLAMA_DEFAULT_PORT) {
            return "ollama".to_string();
        }
        if u.contains(LMSTUDIO_DEFAULT_PORT) {
            return "lmstudio".to_string();
        }
    }
    match provider_type {
        "anthropic" => "claude".to_string(),
        "gemini" => "gemini".to_string(),
        _ => "custom".to_string(),
    }
}
