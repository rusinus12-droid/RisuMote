// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! AI provider presets, endpoint joining, and remote model discovery.

use std::collections::HashSet;
use std::sync::OnceLock;
use std::time::Duration;

use reqwest::header::{HeaderMap, HeaderValue, ACCEPT};
use reqwest::Client;
use risumote_core::bootstrap::BOOTSTRAP_CONSTANTS_JSON;
use risumote_core::config::{
    canonical_embed_provider, detect_provider_preset_id as core_detect_provider_preset_id,
    embed_provider_allows_empty_key,
};
use risumote_core::constants::{ANTHROPIC_API_VERSION, HEADER_ANTHROPIC_VERSION};
use risumote_core::util::strip_bearer_prefix;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use thiserror::Error;

const MODEL_DISCOVERY_TIMEOUT_SECS: u64 = 15;
const OLLAMA_TAGS_TIMEOUT_SECS: u64 = 8;
const OLLAMA_DEFAULT_BASE_URL: &str = "http://localhost:11434";
const ERR_SNIPPET_CHARS: usize = 160;
const TRAILING_ENDPOINT_SUFFIXES: &[&str] = &[
    "/chat/completions",
    "/responses",
    "/messages",
    "/api/embeddings",
    "/api/embed",
    "/v2/embed",
    "/embeddings",
    "/embed",
    "/models",
    "/api/tags",
];

#[derive(Debug, Error)]
pub enum RouterError {
    #[error("{0}")]
    Message(String),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderPreset {
    pub id: String,
    pub label: String,
    pub group: String,
    pub provider_type: String,
    pub endpoint: String,
    pub models_url: String,
    pub models_path: String,
    pub default_model: String,
    pub allow_empty_key: bool,
    #[serde(default)]
    pub builtin_models: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EmbeddingProviderPreset {
    pub id: String,
    pub label: String,
    #[serde(default)]
    pub endpoint: String,
    #[serde(default)]
    pub placeholder: String,
    #[serde(default)]
    pub models_url: String,
    #[serde(default)]
    pub models_path: String,
    #[serde(default)]
    pub default_model: String,
    #[serde(default)]
    pub allow_empty_key: bool,
    #[serde(default)]
    pub key_type: String,
    #[serde(default)]
    pub builtin_models: Vec<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct BootstrapPresetsOnly {
    ai_provider_presets: Vec<ProviderPreset>,
    #[serde(default)]
    embedding_provider_presets: Vec<EmbeddingProviderPreset>,
}

fn presets_cache() -> &'static [ProviderPreset] {
    static CACHE: OnceLock<Vec<ProviderPreset>> = OnceLock::new();
    CACHE.get_or_init(|| {
        let parsed: BootstrapPresetsOnly = serde_json::from_str(BOOTSTRAP_CONSTANTS_JSON)
            .expect("valid aiProviderPresets in bootstrap-constants.json");
        parsed.ai_provider_presets
    })
}

fn embedding_presets_cache() -> &'static [EmbeddingProviderPreset] {
    static CACHE: OnceLock<Vec<EmbeddingProviderPreset>> = OnceLock::new();
    CACHE.get_or_init(|| {
        let parsed: BootstrapPresetsOnly = serde_json::from_str(BOOTSTRAP_CONSTANTS_JSON)
            .expect("valid embeddingProviderPresets in bootstrap-constants.json");
        parsed.embedding_provider_presets
    })
}

pub fn list_provider_presets() -> Vec<Value> {
    presets_cache()
        .iter()
        .map(|p| {
            let mut val = serde_json::to_value(p).unwrap_or(Value::Null);
            if p.builtin_models.is_empty() {
                if let Some(obj) = val.as_object_mut() {
                    obj.remove("builtinModels");
                }
            }
            val
        })
        .collect()
}

pub fn list_embedding_provider_presets() -> Vec<Value> {
    embedding_presets_cache()
        .iter()
        .map(|p| serde_json::to_value(p).unwrap_or(Value::Null))
        .collect()
}

pub fn find_preset(id: &str) -> Option<&'static ProviderPreset> {
    presets_cache().iter().find(|p| p.id == id)
}

pub fn find_embedding_preset(id: &str) -> Option<&'static EmbeddingProviderPreset> {
    let canon = canonical_embed_provider(id);
    embedding_presets_cache().iter().find(|p| p.id == canon)
}

fn strip_trailing_slashes(s: &str) -> &str {
    s.trim().trim_end_matches('/')
}

fn find_trailing_endpoint(base: &str) -> Option<(usize, &str)> {
    let lower = base.to_ascii_lowercase();
    let without_q = match lower.find('?') {
        Some(idx) => &lower[..idx],
        None => &lower,
    };
    for &suffix in TRAILING_ENDPOINT_SUFFIXES {
        if without_q.ends_with(suffix) {
            let idx = without_q.len() - suffix.len();
            return Some((idx, &suffix[1..]));
        }
    }
    None
}

pub fn join_provider_endpoint(base: &str, endpoint_path: &str) -> String {
    let raw_base = strip_trailing_slashes(base);
    let raw_path = endpoint_path.trim();
    if raw_base.is_empty() || raw_path.is_empty() {
        return raw_base.to_string();
    }
    let (path_part, query_part) = match raw_path.split_once('?') {
        Some((p, q)) => (p, q),
        None => (raw_path, ""),
    };
    let normalized_path = format!("/{}", path_part.trim_start_matches('/'));
    let target_ep = find_trailing_endpoint(&normalized_path).map(|(_, ep)| ep.to_string());

    if let Some((idx, cur_ep)) = find_trailing_endpoint(raw_base) {
        if target_ep
            .as_deref()
            .is_some_and(|t| t.eq_ignore_ascii_case(cur_ep))
        {
            return raw_base.to_string();
        }
        return join_provider_endpoint(&raw_base[..idx], raw_path);
    }

    let base_lower = raw_base.to_ascii_lowercase();
    let segments: Vec<&str> = normalized_path
        .split('/')
        .filter(|s| !s.is_empty())
        .collect();
    let clean_path = if segments.is_empty() {
        String::new()
    } else {
        format!("/{}", segments.join("/"))
    };
    let mut overlap_len = 0usize;
    for count in (1..=segments.len()).rev() {
        let candidate = format!("/{}", segments[..count].join("/"));
        if base_lower.ends_with(&candidate.to_ascii_lowercase()) {
            overlap_len = candidate.len();
            break;
        }
    }
    let suffix = clean_path.get(overlap_len..).unwrap_or("");
    let joined = format!("{raw_base}{suffix}");
    if query_part.is_empty() {
        joined
    } else {
        format!("{joined}?{query_part}")
    }
}

pub fn detect_provider_preset_id(provider: &str, provider_type: &str, base_url: &str) -> String {
    core_detect_provider_preset_id(
        Some(provider).filter(|s| !s.trim().is_empty()),
        provider_type,
        base_url,
    )
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModelOption {
    pub id: String,
    pub label: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct ModelsListResult {
    pub models: Vec<ModelOption>,
    pub source: String,
    pub provider: String,
}

pub fn normalize_provider_models_list(payload: &Value, provider_id: &str) -> Vec<ModelOption> {
    let source = if let Some(arr) = payload.as_array() {
        arr.as_slice()
    } else if let Some(arr) = payload.get("data").and_then(|v| v.as_array()) {
        arr.as_slice()
    } else if let Some(arr) = payload.get("models").and_then(|v| v.as_array()) {
        arr.as_slice()
    } else if let Some(arr) = payload.get("items").and_then(|v| v.as_array()) {
        arr.as_slice()
    } else {
        &[]
    };

    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for item in source {
        let mut id = if let Some(s) = item.as_str() {
            s.trim().to_string()
        } else {
            item.get("id")
                .or_else(|| item.get("model"))
                .or_else(|| item.get("slug"))
                .or_else(|| item.get("name"))
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim()
                .to_string()
        };
        if provider_id == "gemini" {
            id = id.strip_prefix("models/").unwrap_or(&id).to_string();
        }
        if id.is_empty() || !seen.insert(id.clone()) {
            continue;
        }
        let raw_label = if item.is_string() {
            id.as_str()
        } else {
            item.get("display_name")
                .or_else(|| item.get("displayName"))
                .or_else(|| item.get("label"))
                .or_else(|| item.get("name"))
                .and_then(|v| v.as_str())
                .unwrap_or(&id)
        };
        let clean_label = raw_label
            .trim()
            .strip_prefix("models/")
            .unwrap_or(raw_label.trim());
        let label = if clean_label.is_empty() {
            id.clone()
        } else {
            clean_label.to_string()
        };
        out.push(ModelOption { id, label });
    }
    out
}

pub async fn fetch_provider_models(
    client: &Client,
    provider: &str,
    provider_type: &str,
    base_url: &str,
    api_key: &str,
) -> Result<ModelsListResult, RouterError> {
    let pid = detect_provider_preset_id(provider, provider_type, base_url);
    let preset = find_preset(&pid).unwrap_or_else(|| find_preset("custom").expect("custom preset"));
    let eff_type = if provider_type.trim().is_empty() {
        preset.provider_type.as_str()
    } else {
        provider_type.trim()
    };
    let raw_url = base_url.trim();
    let builtin_list: Vec<ModelOption> = preset
        .builtin_models
        .iter()
        .map(|id| ModelOption {
            id: id.clone(),
            label: id.clone(),
        })
        .collect();

    let models_url = if !raw_url.is_empty() && !preset.models_path.is_empty() {
        join_provider_endpoint(raw_url, &preset.models_path)
    } else if !preset.models_url.is_empty() {
        preset.models_url.clone()
    } else if !raw_url.is_empty()
        && eff_type == "openai_compat"
        && raw_url.to_ascii_lowercase().contains("/chat/completions")
    {
        join_provider_endpoint(raw_url, "/models")
    } else {
        String::new()
    };

    let trimmed_key = api_key.trim();
    let key = strip_bearer_prefix(trimmed_key).unwrap_or(trimmed_key);

    let mut live_models = Vec::new();
    let mut live_err: Option<String> = None;

    if !models_url.is_empty() && (!key.is_empty() || preset.allow_empty_key || pid == "ollama") {
        let mut headers = HeaderMap::new();
        headers.insert(ACCEPT, HeaderValue::from_static("application/json"));
        if !key.is_empty() {
            if eff_type == "gemini" {
                if let Ok(hv) = HeaderValue::from_str(key) {
                    headers.insert("x-goog-api-key", hv);
                }
            } else if eff_type == "anthropic" {
                if let Ok(hv) = HeaderValue::from_str(key) {
                    headers.insert("x-api-key", hv);
                }
                headers.insert(
                    HEADER_ANTHROPIC_VERSION,
                    HeaderValue::from_static(ANTHROPIC_API_VERSION),
                );
            } else if let Ok(hv) = HeaderValue::from_str(&format!("Bearer {key}")) {
                headers.insert("Authorization", hv);
            }
        }

        match client
            .get(&models_url)
            .headers(headers)
            .timeout(Duration::from_secs(MODEL_DISCOVERY_TIMEOUT_SECS))
            .send()
            .await
        {
            Ok(resp) => {
                let status = resp.status();
                if !status.is_success() {
                    let detail = resp.text().await.unwrap_or_default();
                    let snippet: String = detail.chars().take(ERR_SNIPPET_CHARS).collect();
                    live_err = Some(if snippet.is_empty() {
                        format!("HTTP {}", status.as_u16())
                    } else {
                        format!("HTTP {} - {snippet}", status.as_u16())
                    });
                } else {
                    let body: Value = resp.json().await.unwrap_or(json!({}));
                    live_models = normalize_provider_models_list(&body, &pid);
                }
            }
            Err(e) => {
                live_err = Some(e.to_string());
            }
        }

        if (live_models.is_empty() || live_err.is_some()) && pid == "ollama" {
            let base_for_tags = if raw_url.is_empty() {
                OLLAMA_DEFAULT_BASE_URL
            } else {
                raw_url
            };
            let tags_url = join_provider_endpoint(base_for_tags, "/api/tags");
            if let Ok(resp) = client
                .get(&tags_url)
                .header(ACCEPT, "application/json")
                .timeout(Duration::from_secs(OLLAMA_TAGS_TIMEOUT_SECS))
                .send()
                .await
            {
                if resp.status().is_success() {
                    let body: Value = resp.json().await.unwrap_or(json!({}));
                    live_models = normalize_provider_models_list(&body, &pid);
                    live_err = None;
                }
            }
        }
    }

    if !builtin_list.is_empty() && !live_models.is_empty() {
        let mut seen: HashSet<String> = builtin_list.iter().map(|m| m.id.clone()).collect();
        let mut merged = builtin_list;
        for m in live_models {
            if seen.insert(m.id.clone()) {
                merged.push(m);
            }
        }
        return Ok(ModelsListResult {
            models: merged,
            source: "merged".to_string(),
            provider: pid,
        });
    }
    if !builtin_list.is_empty() {
        return Ok(ModelsListResult {
            models: builtin_list,
            source: "builtin".to_string(),
            provider: pid,
        });
    }
    if !live_models.is_empty() {
        return Ok(ModelsListResult {
            models: live_models,
            source: "live".to_string(),
            provider: pid,
        });
    }
    if models_url.is_empty() {
        return Err(RouterError::Message(format!(
            "{}는 자동 모델 목록을 지원하지 않습니다. 모델 ID를 직접 입력해 주세요.",
            preset.label
        )));
    }
    if key.is_empty() && !preset.allow_empty_key {
        return Err(RouterError::Message(
            "모델 목록을 불러오려면 API 키를 먼저 입력(또는 저장)해 주세요.".to_string(),
        ));
    }
    if let Some(err) = live_err {
        return Err(RouterError::Message(format!("모델 목록 조회 실패: {err}")));
    }
    Err(RouterError::Message(
        "프로바이더가 빈 모델 목록을 반환했습니다.".to_string(),
    ))
}

fn strip_embed_trailing_api_action(raw_url: &str) -> String {
    let trimmed = strip_trailing_slashes(raw_url);
    let lower = trimmed.to_ascii_lowercase();
    for suffix in [
        "/api/chat",
        "/api/generate",
        "/api/embed",
        "/api/embeddings",
        "/v2/embed",
        "/v1/embeddings",
        "/v1/chat/completions",
    ] {
        if lower.ends_with(suffix) {
            return trimmed[..trimmed.len() - suffix.len()].to_string();
        }
    }
    trimmed.to_string()
}

fn filter_gemini_embedding_models(payload: &Value, all: Vec<ModelOption>) -> Vec<ModelOption> {
    let Some(arr) = payload.get("models").and_then(Value::as_array) else {
        return all;
    };
    let mut embed_ids = HashSet::new();
    let mut saw_methods = false;
    for item in arr {
        if let Some(methods) = item
            .get("supportedGenerationMethods")
            .and_then(Value::as_array)
        {
            saw_methods = true;
            if methods
                .iter()
                .filter_map(Value::as_str)
                .any(|m| m.eq_ignore_ascii_case("embedContent"))
            {
                if let Some(id) = item
                    .get("name")
                    .or_else(|| item.get("id"))
                    .and_then(Value::as_str)
                {
                    let clean = id.trim().strip_prefix("models/").unwrap_or(id.trim());
                    if !clean.is_empty() {
                        embed_ids.insert(clean.to_string());
                    }
                }
            }
        }
    }
    if !saw_methods || embed_ids.is_empty() {
        return all;
    }
    let filtered: Vec<ModelOption> = all
        .into_iter()
        .filter(|m| embed_ids.contains(&m.id))
        .collect();
    filtered
}

pub async fn fetch_embedding_models(
    client: &Client,
    provider: &str,
    base_url: &str,
    api_key: &str,
) -> Result<ModelsListResult, RouterError> {
    let pid = canonical_embed_provider(provider);
    let preset = find_embedding_preset(&pid)
        .unwrap_or_else(|| find_embedding_preset("custom").expect("custom embedding preset"));
    let raw_url = base_url.trim();
    let builtin_list: Vec<ModelOption> = preset
        .builtin_models
        .iter()
        .map(|id| ModelOption {
            id: id.clone(),
            label: id.clone(),
        })
        .collect();

    let models_url = if !raw_url.is_empty() && !preset.models_path.is_empty() {
        let stripped = strip_embed_trailing_api_action(raw_url);
        join_provider_endpoint(&stripped, &preset.models_path)
    } else if !preset.models_url.is_empty() {
        preset.models_url.clone()
    } else {
        String::new()
    };

    let trimmed_key = api_key.trim();
    let key = strip_bearer_prefix(trimmed_key).unwrap_or(trimmed_key);
    let keyless = preset.allow_empty_key || embed_provider_allows_empty_key(&pid);

    let mut live_models = Vec::new();
    let mut live_err: Option<String> = None;

    if !models_url.is_empty() && (!key.is_empty() || keyless) {
        let mut headers = HeaderMap::new();
        headers.insert(ACCEPT, HeaderValue::from_static("application/json"));
        if !key.is_empty() {
            if pid == "gemini" {
                if let Ok(hv) = HeaderValue::from_str(key) {
                    headers.insert("x-goog-api-key", hv);
                }
            } else if !crate::embedding::is_probably_local_network_url(&models_url) {
                if let Ok(hv) = HeaderValue::from_str(&format!("Bearer {key}")) {
                    headers.insert("Authorization", hv);
                }
            }
        }

        let timeout_secs = if pid == "ollama" {
            OLLAMA_TAGS_TIMEOUT_SECS
        } else {
            MODEL_DISCOVERY_TIMEOUT_SECS
        };

        match client
            .get(&models_url)
            .headers(headers.clone())
            .timeout(Duration::from_secs(timeout_secs))
            .send()
            .await
        {
            Ok(resp) => {
                let status = resp.status();
                if !status.is_success() {
                    let detail = resp.text().await.unwrap_or_default();
                    let snippet: String = detail.chars().take(ERR_SNIPPET_CHARS).collect();
                    live_err = Some(if snippet.is_empty() {
                        format!("HTTP {}", status.as_u16())
                    } else {
                        format!("HTTP {} - {snippet}", status.as_u16())
                    });
                } else {
                    let body: Value = resp.json().await.unwrap_or(json!({}));
                    let parsed = normalize_provider_models_list(&body, &pid);
                    live_models = if pid == "gemini" {
                        filter_gemini_embedding_models(&body, parsed)
                    } else {
                        parsed
                    };
                }
            }
            Err(e) => {
                live_err = Some(e.to_string());
            }
        }

        if (live_models.is_empty() || live_err.is_some()) && pid == "ollama" {
            let base_for_v1 = if raw_url.is_empty() {
                OLLAMA_DEFAULT_BASE_URL.to_string()
            } else {
                strip_embed_trailing_api_action(raw_url)
            };
            let v1_models_url = join_provider_endpoint(&base_for_v1, "/v1/models");
            if let Ok(resp) = client
                .get(&v1_models_url)
                .header(ACCEPT, "application/json")
                .timeout(Duration::from_secs(OLLAMA_TAGS_TIMEOUT_SECS))
                .send()
                .await
            {
                if resp.status().is_success() {
                    let body: Value = resp.json().await.unwrap_or(json!({}));
                    let parsed = normalize_provider_models_list(&body, &pid);
                    if !parsed.is_empty() {
                        live_models = parsed;
                        live_err = None;
                    }
                }
            }
        }
    }

    if !builtin_list.is_empty() && !live_models.is_empty() {
        let mut seen: HashSet<String> = builtin_list.iter().map(|m| m.id.clone()).collect();
        let mut merged = builtin_list;
        for m in live_models {
            if seen.insert(m.id.clone()) {
                merged.push(m);
            }
        }
        return Ok(ModelsListResult {
            models: merged,
            source: "merged".to_string(),
            provider: pid,
        });
    }
    if !builtin_list.is_empty() {
        return Ok(ModelsListResult {
            models: builtin_list,
            source: "builtin".to_string(),
            provider: pid,
        });
    }
    if !live_models.is_empty() {
        return Ok(ModelsListResult {
            models: live_models,
            source: "live".to_string(),
            provider: pid,
        });
    }
    if models_url.is_empty() {
        return Err(RouterError::Message(format!(
            "{}는 자동 모델 목록을 지원하지 않습니다. 모델 ID를 직접 입력해 주세요.",
            preset.label
        )));
    }
    if key.is_empty() && !keyless {
        return Err(RouterError::Message(
            "모델 목록을 불러오려면 API 키를 먼저 입력(또는 저장)해 주세요.".to_string(),
        ));
    }
    if let Some(err) = live_err {
        return Err(RouterError::Message(format!("모델 목록 조회 실패: {err}")));
    }
    Err(RouterError::Message(
        "프로바이더가 빈 모델 목록을 반환했습니다.".to_string(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn endpoint_join_and_detection() {
        assert_eq!(
            join_provider_endpoint(
                "https://openrouter.ai/api/v1/chat/completions",
                "/v1/models"
            ),
            "https://openrouter.ai/api/v1/models"
        );
        assert_eq!(
            join_provider_endpoint("http://localhost:11434", "/v1/models"),
            "http://localhost:11434/v1/models"
        );
        assert_eq!(
            detect_provider_preset_id(
                "",
                "openai_compat",
                "https://api.z.ai/api/coding/paas/v4/chat/completions"
            ),
            "z-ai-coding"
        );
        assert_eq!(detect_provider_preset_id("", "anthropic", ""), "claude");
        assert_eq!(
            join_provider_endpoint("https://example.com", "//한글경로/models"),
            "https://example.com/한글경로/models"
        );
    }

    #[test]
    fn normalize_models_strips_gemini_prefix_and_dedupes() {
        let payload = json!({
            "models": [
                { "name": "models/gemini-2.5-pro", "displayName": "Gemini 2.5 Pro" },
                { "name": "models/gemini-2.5-pro", "displayName": "Duplicate" }
            ]
        });
        let list = normalize_provider_models_list(&payload, "gemini");
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].id, "gemini-2.5-pro");
        assert_eq!(list[0].label, "Gemini 2.5 Pro");
    }
}
