// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! Bridge between RisuMote's LLM router (`LlmClient`) and the embedded MARU provider hub.

use std::sync::Weak;

use risumote_core::config::{canonical_aux_mode, ModelProfile, RelayConfig};
use risumote_plugins::{MaruEntryInfo, MaruHubStatus};
use risumote_router::llm::{
    ExternalProviderExecutor, ExternalProviderFuture, ExternalProviderResult, LlmCallOptions,
};
use risumote_router::providers::RouterError;
use risumote_router::translator::resolve_translator_profile;
use serde_json::{json, Map, Value};

use super::{random_hex, AppState};

pub(crate) struct MaruPluginLlmExecutor {
    state_weak: Weak<AppState>,
}

impl MaruPluginLlmExecutor {
    pub(crate) fn new(state_weak: Weak<AppState>) -> Self {
        Self { state_weak }
    }
}

fn map_maru_usage_to_openai(raw: Option<&Value>) -> Option<Value> {
    let obj = raw?.as_object()?;
    let input_tokens = obj.get("inputTokens").and_then(Value::as_u64).unwrap_or(0);
    let output_tokens = obj.get("outputTokens").and_then(Value::as_u64).unwrap_or(0);
    let cached_read = obj
        .get("cachedReadTokens")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let cache_write = obj
        .get("cacheWriteTokens")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    // MARU's inputTokens already represents total prompt tokens (uncached + cachedRead + cacheWrite).
    let total_tokens = input_tokens.saturating_add(output_tokens);
    let usage_measured = obj.get("usageMeasured").and_then(Value::as_bool) != Some(false)
        || cached_read > 0
        || cache_write > 0;

    let mut out = json!({
        "prompt_tokens": input_tokens,
        "completion_tokens": output_tokens,
        "total_tokens": total_tokens,
    });
    if usage_measured {
        if let Some(m) = out.as_object_mut() {
            m.insert(
                "prompt_tokens_details".to_string(),
                json!({
                    "cached_tokens": cached_read,
                    "cache_write_tokens": cache_write,
                }),
            );
            m.insert("cache_read_input_tokens".to_string(), json!(cached_read));
            m.insert(
                "cache_creation_input_tokens".to_string(),
                json!(cache_write),
            );
        }
    }
    Some(out)
}

fn infer_maru_call_mode(opts: &LlmCallOptions) -> String {
    let explicit = opts.call_mode.trim();
    if !explicit.is_empty() {
        return canonical_aux_mode(explicit).to_string();
    }
    let src = opts.source.as_str();
    if src.starts_with("translate") {
        return "translate".to_string();
    }
    if src.contains("emotion") {
        return "emotion".to_string();
    }
    if src.contains("memory") {
        return "memory".to_string();
    }
    if src.starts_with("tts") || src == "direct_draft" {
        return "otherAx".to_string();
    }
    "model".to_string()
}

impl ExternalProviderExecutor for MaruPluginLlmExecutor {
    fn execute<'a>(
        &'a self,
        profile: &'a ModelProfile,
        messages: &'a [Value],
        opts: &'a LlmCallOptions,
        temperature: Option<f64>,
        max_tokens: Option<f64>,
    ) -> ExternalProviderFuture<'a> {
        Box::pin(async move {
            let state = self
                .state_weak
                .upgrade()
                .ok_or_else(|| RouterError::Message("AppState disposed".to_string()))?;

            if !state.plugins.ensure_maru_loaded().await {
                return Err(RouterError::Message(
                    "마루 프로바이더 허브가 아직 준비되지 않았습니다.".to_string(),
                ));
            }

            let wanted_label = profile
                .extra
                .get("maruProviderLabel")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_string();
            let wanted_entry_id = profile
                .extra
                .get("maruEntryId")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_string();

            let registered = state.plugins.get_registered_provider_names().await;
            let provider_label = if !wanted_label.is_empty()
                && registered.iter().any(|(name, _)| name == &wanted_label)
            {
                wanted_label
            } else {
                let status = state.plugins.get_maru_status().await;
                if let Some(hit) = status.entries.iter().find(|e| {
                    e.enabled && !wanted_entry_id.is_empty() && e.entry_id == wanted_entry_id
                }) {
                    hit.provider_label.clone()
                } else {
                    registered
                        .into_iter()
                        .find(|(_, plugin)| plugin == risumote_plugins::MARU_PLUGIN_NAME)
                        .map(|(name, _)| name)
                        .ok_or_else(|| {
                            RouterError::Message(
                                "마루 프로바이더 허브에 활성화된 모델이 없습니다. [모델/번역] 탭에서 모델을 추가/활성화해 주세요.".to_string(),
                            )
                        })?
                }
            };

            let call_mode = infer_maru_call_mode(opts);
            let sep_slot = {
                let cfg = state.config.read().await;
                cfg.separate_params_for_mode(&call_mode).cloned()
            };

            let mut req = Map::new();
            req.insert("prompt_chat".to_string(), Value::Array(messages.to_vec()));
            req.insert("useStreaming".to_string(), Value::Bool(false));
            req.insert("stream".to_string(), Value::Bool(false));
            req.insert("mode".to_string(), Value::String(call_mode.clone()));

            let eff_temp = sep_slot
                .as_ref()
                .and_then(|s| s.temperature)
                .or(opts.force_temperature)
                .or(temperature);
            let eff_max_tokens = sep_slot.as_ref().and_then(|s| s.max_tokens).or_else(|| {
                opts.force_max_tokens
                    .or(max_tokens)
                    .map(|m| m.max(1.0).round() as u64)
            });
            let eff_top_p = sep_slot.as_ref().and_then(|s| s.top_p).or(opts.top_p);
            let eff_min_p = sep_slot.as_ref().and_then(|s| s.min_p).or(opts.min_p);
            let eff_top_k = sep_slot.as_ref().and_then(|s| s.top_k).or(opts.top_k);
            let eff_freq_pen = sep_slot
                .as_ref()
                .and_then(|s| s.frequency_penalty)
                .or(opts.frequency_penalty);
            let eff_pres_pen = sep_slot
                .as_ref()
                .and_then(|s| s.presence_penalty)
                .or(opts.presence_penalty);
            let eff_rep_pen = sep_slot
                .as_ref()
                .and_then(|s| s.repetition_penalty)
                .or(opts.repetition_penalty);

            if let Some(t) = eff_temp {
                req.insert("temperature".to_string(), json!(t));
            }
            if let Some(m) = eff_max_tokens {
                req.insert("max_tokens".to_string(), json!(m.max(1)));
            }
            if let Some(v) = eff_top_p {
                req.insert("top_p".to_string(), json!(v));
            }
            if let Some(v) = eff_min_p {
                req.insert("min_p".to_string(), json!(v));
            }
            if let Some(v) = eff_top_k {
                req.insert("top_k".to_string(), json!(v));
            }
            if let Some(v) = eff_freq_pen {
                req.insert("frequency_penalty".to_string(), json!(v));
            }
            if let Some(v) = eff_pres_pen {
                req.insert("presence_penalty".to_string(), json!(v));
            }
            if let Some(v) = eff_rep_pen {
                req.insert("repetition_penalty".to_string(), json!(v));
            }
            if sep_slot.is_some() || opts.force_call_params {
                req.insert("_risuSeparateParams".to_string(), Value::Bool(true));
            }

            let call_id = format!("maru-{}", random_hex(8));
            let res = state
                .plugins
                .invoke_provider_with_abort(&provider_label, Value::Object(req), Some(&call_id))
                .await
                .map_err(RouterError::Message)?;

            let ok = res.get("success").and_then(Value::as_bool) == Some(true)
                || res.get("type").and_then(Value::as_str) == Some("success");
            if !ok {
                let err_msg = res
                    .get("content")
                    .or_else(|| res.get("result"))
                    .or_else(|| res.get("error"))
                    .and_then(Value::as_str)
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or("마루 모델 호출이 실패했습니다.")
                    .to_string();
                return Err(RouterError::Message(err_msg));
            }

            let text = res
                .get("content")
                .or_else(|| res.get("result"))
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let raw_usage = res.get("usage").filter(|v| v.is_object());
            let actual_model = raw_usage
                .and_then(|u| u.get("actualModel").or_else(|| u.get("modelId")))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .unwrap_or_else(|| profile.model.clone());
            let platform = raw_usage
                .and_then(|u| u.get("platform"))
                .and_then(Value::as_str)
                .or_else(|| profile.extra.get("maruPlatform").and_then(Value::as_str))
                .unwrap_or("direct");
            let format = raw_usage
                .and_then(|u| u.get("format"))
                .and_then(Value::as_str)
                .or_else(|| profile.extra.get("maruFormat").and_then(Value::as_str))
                .unwrap_or("");
            let endpoint = if format.is_empty() {
                format!("maru:{platform}")
            } else {
                format!("maru:{platform}/{format}")
            };

            Ok(ExternalProviderResult {
                text,
                model: actual_model,
                endpoint,
                usage: map_maru_usage_to_openai(raw_usage),
            })
        })
    }
}

pub fn maru_entry_to_model_profile(entry: &MaruEntryInfo) -> ModelProfile {
    let mut extra = Map::new();
    extra.insert(
        "maruEntryId".to_string(),
        Value::String(entry.entry_id.clone()),
    );
    extra.insert(
        "maruProviderLabel".to_string(),
        Value::String(entry.provider_label.clone()),
    );
    extra.insert(
        "maruPlatform".to_string(),
        Value::String(entry.platform.clone()),
    );
    extra.insert(
        "maruFormat".to_string(),
        Value::String(entry.format.clone()),
    );

    ModelProfile {
        id: entry.id.clone(),
        name: entry.display_name.clone(),
        provider: Some("maru".to_string()),
        provider_type: "maru".to_string(),
        base_url: format!("maru://{}", entry.platform),
        api_key: String::new(),
        model: entry.model_id.clone(),
        temperature: Value::String(String::new()),
        max_tokens: Value::String(String::new()),
        override_mode: "off".to_string(),
        system_override: String::new(),
        extra,
    }
}

fn find_default_maru_entry(status: &MaruHubStatus) -> Option<&MaruEntryInfo> {
    let enabled_configured = status
        .entries
        .iter()
        .find(|e| e.enabled && (e.has_key || e.keyless_allowed));
    if enabled_configured.is_some() {
        return enabled_configured;
    }
    if status.has_saved_state {
        return status.entries.iter().find(|e| e.enabled);
    }
    None
}

impl AppState {
    pub async fn maru_profile_for_id(&self, id: &str) -> Option<ModelProfile> {
        let trimmed = id.trim();
        if trimmed.is_empty() {
            return None;
        }
        let status = self.plugins.get_maru_status().await;
        let entry_id_target = trimmed.strip_prefix("maru:").unwrap_or(trimmed);
        status
            .entries
            .iter()
            .find(|e| {
                e.enabled
                    && (e.id == trimmed
                        || e.entry_id == entry_id_target
                        || e.provider_label == trimmed)
            })
            .map(maru_entry_to_model_profile)
    }

    pub async fn active_maru_or_legacy_profile(&self) -> Option<ModelProfile> {
        let cfg = self.config.read().await.clone();
        let active_id = cfg.active_profile_id.trim();

        if active_id.starts_with("maru:") {
            if let Some(p) = self.maru_profile_for_id(active_id).await {
                return Some(p);
            }
            let status = self.plugins.get_maru_status().await;
            return find_default_maru_entry(&status).map(maru_entry_to_model_profile);
        }

        if !active_id.is_empty() {
            if let Some(legacy) = cfg.profiles.iter().find(|p| p.id == active_id) {
                return Some(legacy.clone());
            }
        }

        let status = self.plugins.get_maru_status().await;
        find_default_maru_entry(&status).map(maru_entry_to_model_profile)
    }

    pub async fn resolve_translator_profile_async(&self, cfg: &RelayConfig) -> ModelProfile {
        let tr = &cfg.translator;
        let pid = tr.profile_id.trim();
        let is_custom = pid == "custom" || (pid.is_empty() && !tr.use_active_profile);
        if is_custom {
            return resolve_translator_profile(cfg);
        }

        let sep_tr = cfg.separate_models.translate.trim();
        if !sep_tr.is_empty() && sep_tr != "inherit" {
            if let Some(mut prof) = self.aux_profile_for_mode("translate").await {
                if !prof.name.ends_with("(Translator)") {
                    prof.name = format!("{} (Translator)", prof.name);
                }
                return prof;
            }
        }

        if pid.starts_with("maru:") {
            if let Some(mut prof) = self.maru_profile_for_id(pid).await {
                prof.name = format!("{} (Translator)", prof.name);
                return prof;
            }
        }
        if pid == "active" || (pid.is_empty() && tr.use_active_profile) {
            if let Some(active) = self.active_profile().await {
                return active;
            }
        }
        resolve_translator_profile(cfg)
    }

    pub async fn maru_ui_payload(&self, cfg: &RelayConfig) -> Value {
        let status = self.plugins.get_maru_status().await;
        let active_id = cfg.active_profile_id.trim();
        let resolved_active_entry_id = if active_id.starts_with("maru:") {
            status
                .entries
                .iter()
                .find(|e| e.enabled && e.id == active_id)
                .map(|e| e.id.clone())
                .or_else(|| find_default_maru_entry(&status).map(|e| e.id.clone()))
                .unwrap_or_default()
        } else if !active_id.is_empty() && cfg.profiles.iter().any(|p| p.id == active_id) {
            String::new()
        } else {
            find_default_maru_entry(&status)
                .map(|e| e.id.clone())
                .unwrap_or_default()
        };

        let resolve_slot = |raw: &str| -> String {
            let s = raw.trim();
            if s.is_empty() || s == "inherit" {
                "inherit".to_string()
            } else if s.starts_with("maru:") {
                if status.entries.iter().any(|e| e.enabled && e.id == s) {
                    s.to_string()
                } else {
                    "inherit".to_string()
                }
            } else {
                s.to_string()
            }
        };

        let resolved_aux_entry_id = resolve_slot(&cfg.separate_models.other_ax);
        let separate_models = json!({
            "memory": resolve_slot(&cfg.separate_models.memory),
            "emotion": resolve_slot(&cfg.separate_models.emotion),
            "translate": resolve_slot(&cfg.separate_models.translate),
            "otherAx": resolved_aux_entry_id,
        });

        let mut val = serde_json::to_value(&status).unwrap_or_else(|_| json!({}));
        if let Some(obj) = val.as_object_mut() {
            obj.insert(
                "activeEntryId".to_string(),
                Value::String(resolved_active_entry_id),
            );
            obj.insert(
                "auxEntryId".to_string(),
                Value::String(resolved_aux_entry_id),
            );
            obj.insert("separateModels".to_string(), separate_models);
        }
        val
    }
}
