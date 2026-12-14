// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! Unified backend LLM runner for plugins.

#[allow(unused_imports)]
use super::*;

pub(crate) async fn run_unified_backend_llm(
    state: &Arc<AppState>,
    req: Value,
    caller_label: &str,
) -> Value {
    let raw_mode = req.get("mode").and_then(Value::as_str).unwrap_or("model");
    let mode = risumote_core::config::canonical_aux_mode(raw_mode).to_string();
    let allow_plugins = req
        .get("allowPlugins")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let mut msgs: Vec<Value> = req
        .get("messages")
        .or_else(|| req.get("prompt_chat"))
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();

    let resolved_profile = if mode != "model" {
        match state.aux_profile_for_mode(&mode).await {
            Some(p) => Some(p),
            None => state.active_profile().await,
        }
    } else {
        state.active_profile().await
    };

    if allow_plugins {
        let registered = state.plugins.get_registered_provider_names().await;
        if !registered.is_empty() {
            let explicit_prov = req
                .get("provider")
                .or_else(|| req.get("staticModel"))
                .and_then(Value::as_str)
                .map(str::trim)
                .unwrap_or("");
            let chosen = if !explicit_prov.is_empty() {
                registered
                    .iter()
                    .find(|(name, _)| name == explicit_prov)
                    .map(|(name, _)| name.clone())
            } else if resolved_profile.is_none() {
                registered.first().map(|(name, _)| name.clone())
            } else {
                None
            };

            if let Some(provider_name) = chosen {
                let mut prov_req = req.as_object().cloned().unwrap_or_default();
                prov_req.insert("messages".into(), Value::Array(msgs.clone()));
                prov_req.insert("mode".into(), Value::String(mode.clone()));
                match state
                    .plugins
                    .invoke_provider(&provider_name, Value::Object(prov_req))
                    .await
                {
                    Ok(prov_res) => {
                        let ok = prov_res.get("success").and_then(Value::as_bool) == Some(true)
                            || prov_res.get("type").and_then(Value::as_str) == Some("success");
                        if ok {
                            let txt = prov_res
                                .get("content")
                                .or_else(|| prov_res.get("result"))
                                .map(|v| value_as_string(Some(v)))
                                .unwrap_or_default();
                            return json!({
                                "type": "success",
                                "success": true,
                                "result": txt,
                                "content": txt,
                                "model": provider_name,
                                "finishReason": "stop",
                            });
                        }
                        if prov_res.get("type").and_then(Value::as_str) == Some("fail") {
                            return prov_res;
                        }
                    }
                    Err(e) => {
                        return json!({
                            "type": "fail",
                            "success": false,
                            "result": e,
                            "error": e,
                        });
                    }
                }
            }
        }
    }

    let Some(profile) = resolved_profile else {
        return json!({
            "type": "fail",
            "success": false,
            "result": "활성화된 모델 프로필이 없습니다.",
            "error": "활성화된 모델 프로필이 없습니다.",
        });
    };

    let lore_entries = state.current_lore_entries().await;
    let temp = req.get("temperature").and_then(Value::as_f64);
    let max_tokens = req
        .get("max_tokens")
        .or_else(|| req.get("maxTokens"))
        .and_then(Value::as_f64);
    let top_p = req
        .get("top_p")
        .or_else(|| req.get("topP"))
        .and_then(Value::as_f64);
    let min_p = req
        .get("min_p")
        .or_else(|| req.get("minP"))
        .and_then(Value::as_f64);
    let top_k = req
        .get("top_k")
        .or_else(|| req.get("topK"))
        .and_then(Value::as_u64);
    let frequency_penalty = req
        .get("frequency_penalty")
        .or_else(|| req.get("frequencyPenalty"))
        .and_then(Value::as_f64);
    let presence_penalty = req
        .get("presence_penalty")
        .or_else(|| req.get("presencePenalty"))
        .and_then(Value::as_f64);
    let repetition_penalty = req
        .get("repetition_penalty")
        .or_else(|| req.get("repetitionPenalty"))
        .and_then(Value::as_f64);

    let has_enabled = state.plugins.has_enabled_plugins().await;
    let (_guard, prev_depth) = HookDepthGuard::acquire(&state.llm_hook_depth);
    let run_hooks = allow_plugins && prev_depth == 0 && has_enabled;

    if run_hooks {
        msgs = state.plugins.run_before_request(msgs, &mode).await;
    }

    let final_msgs = apply_prompt_override(&msgs, &profile);
    let intercept_body: Option<BodyIntercepterFn> = if run_hooks {
        let plugins = state.plugins.clone();
        Some(Arc::new(move |body: Value, body_type: String| {
            let p = plugins.clone();
            Box::pin(async move { p.run_body_intercepters(body, &body_type).await })
        }))
    } else {
        None
    };

    let req_timeout_ms = req
        .get("timeoutMs")
        .or_else(|| req.get("timeout"))
        .and_then(Value::as_u64)
        .map(|ms| ms.clamp(5_000, 300_000));

    let opts = LlmCallOptions {
        source: format!("{caller_label}:{mode}"),
        stream: false,
        temperature: temp,
        max_tokens,
        timeout_ms: req_timeout_ms,
        local_port: state.port,
        call_mode: mode.clone(),
        top_p,
        min_p,
        top_k,
        frequency_penalty,
        presence_penalty,
        repetition_penalty,
        intercept_body,
        ..Default::default()
    };

    let started = std::time::Instant::now();
    match call_llm_non_stream(
        &state.llm,
        &profile,
        &final_msgs,
        &opts,
        &state.request_logs,
        &lore_entries,
    )
    .await
    {
        Ok(res) => {
            let elapsed_ms = started.elapsed().as_millis() as u64;
            if elapsed_ms >= crate::constants::SLOW_PLUGIN_LLM_WARN_MS {
                tracing::warn!(
                    caller = caller_label,
                    mode = %mode,
                    profile = %profile.name,
                    model = %profile.model,
                    elapsed_ms,
                    "Slow backend auxiliary LLM response (may exceed plugin-side timeout)"
                );
            }
            let final_out = if run_hooks {
                state.plugins.run_after_request(&res.text, &mode).await
            } else {
                res.text
            };
            json!({
                "type": "success",
                "success": true,
                "result": final_out,
                "content": final_out,
                "model": res.model,
                "usage": res.usage,
                "finishReason": "stop",
            })
        }
        Err(e) => {
            let elapsed_ms = started.elapsed().as_millis() as u64;
            let msg = e.to_string();
            tracing::warn!(
                caller = caller_label,
                mode = %mode,
                profile = %profile.name,
                model = %profile.model,
                elapsed_ms,
                error = %msg,
                "Backend auxiliary LLM call failed"
            );
            json!({
                "type": "fail",
                "success": false,
                "result": msg,
                "error": msg,
            })
        }
    }
}
