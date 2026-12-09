// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! TTS analysis and script storage endpoints.

#[allow(unused_imports)]
use super::*;

pub(crate) async fn post_tts_analyze(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    peer: PeerIp,
    body_bytes: bytes::Bytes,
) -> Response {
    if let Err(resp) = require_auth(&state, &headers, peer) {
        return resp;
    }
    let body = match parse_json_body(&headers, &body_bytes) {
        Ok(v) => v,
        Err(r) => return r,
    };

    let active_snap = active_snap_clone(&state).await;
    let base_tts = {
        let cfg = state.config.read().await;
        tts_val_from_config(&cfg)
    };
    let mut patch = Map::new();
    if let Some(pm) = body.get("parseMode").and_then(Value::as_str) {
        if !pm.is_empty() {
            patch.insert("parseMode".into(), Value::String(pm.to_string()));
        }
    }
    let effective_tts_cfg = merge_tts_patch(&base_tts, &patch);
    let model_spec = resolve_tts_speech_model_spec(&effective_tts_cfg);
    let model_spec_summary = model_spec.to_summary_json();

    let (char_name, persona_name, effective_bot_key, effective_chat_key) =
        resolve_script_scope(&body, &active_snap);
    let role = body
        .get("role")
        .and_then(Value::as_str)
        .unwrap_or("char")
        .to_string();
    let text = body.get("text").and_then(Value::as_str).unwrap_or("");
    let html = body.get("html").and_then(Value::as_str).unwrap_or("");
    let script_key = {
        let sk = body
            .get("scriptKey")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string();
        if !sk.is_empty() {
            sk
        } else {
            build_tts_script_key(&effective_bot_key, &role, text, html)
        }
    };

    let force_reanalyze = body
        .get("forceReanalyze")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let skip_saved = body
        .get("skipSaved")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    if !script_key.is_empty() && !force_reanalyze && !skip_saved {
        if let Some(saved) = state.tts_scripts.read().await.get(&script_key) {
            if saved
                .get("segments")
                .and_then(Value::as_array)
                .is_some_and(|a| !a.is_empty())
            {
                let scope = if effective_bot_key.is_empty() {
                    effective_chat_key.as_str()
                } else {
                    effective_bot_key.as_str()
                };
                let segments =
                    hydrate_saved_script_segments(&saved, &effective_tts_cfg, &char_name, scope);
                return json_response(
                    StatusCode::OK,
                    json!({
                        "ok": true,
                        "segments": segments,
                        "modeUsed": saved.get("modeUsed").and_then(Value::as_str).unwrap_or("saved"),
                        "warning": "",
                        "learnedProfiles": [],
                        "modelSpec": model_spec_summary,
                        "botKey": effective_bot_key,
                        "scriptKey": script_key,
                        "scriptSaved": true,
                        "scriptHit": true,
                        "manuallyEdited": saved.get("manuallyEdited").and_then(Value::as_bool).unwrap_or(false),
                        "updatedAt": saved.get("updatedAt").cloned().unwrap_or(json!(0)),
                        "botProfilesUpdated": false,
                    }),
                    &headers,
                );
            }
        }
    }

    let bot_ctx = extract_tts_bot_context(&active_snap, &effective_bot_key, &char_name);
    let state_clone = state.clone();
    let lore_entries = state.current_lore_entries().await;

    let result = match analyze_tts_segments(
        AnalyzeSegmentsInput {
            text,
            html,
            role: &role,
            char_name: &char_name,
            persona_name: &persona_name,
            chat_key: &effective_chat_key,
            bot_key: &effective_bot_key,
            bot_context: Some(&bot_ctx),
            tts_config: &effective_tts_cfg,
        },
        Some(move |messages: Vec<Value>| async move {
            let Some(profile) = resolve_tts_llm_profile(&state_clone).await else {
                return Err("대본 분석용 모델 프로필이 설정되지 않았습니다.".to_string());
            };
            let opts = LlmCallOptions {
                force_temperature: Some(0.15),
                timeout_ms: Some(45_000),
                source: "tts_analyze".into(),
                local_port: state_clone.port,
                ..Default::default()
            };
            let res = call_llm_non_stream(
                &state_clone.llm,
                &profile,
                &messages,
                &opts,
                &state_clone.request_logs,
                &lore_entries,
            )
            .await
            .map_err(|e| e.to_string())?;
            Ok(res.text)
        }),
    )
    .await
    {
        Ok(r) => r,
        Err(e) => {
            return json_response(
                StatusCode::INTERNAL_SERVER_ERROR,
                json!({ "error": e }),
                &headers,
            );
        }
    };

    let mut bot_profiles_updated = false;
    let mut bot_characters: Option<Value> = None;
    let auto_learn = effective_tts_cfg
        .get("characterVoicesEnabled")
        .and_then(Value::as_bool)
        .unwrap_or(true)
        && effective_tts_cfg
            .get("autoLearnBotProfiles")
            .and_then(Value::as_bool)
            .unwrap_or(true);

    if auto_learn && !effective_bot_key.is_empty() && !result.learned_profiles.is_empty() {
        let mut updated_cfg = false;
        {
            let mut cfg = state.config.write().await;
            let mut cur_tts = normalize_tts_config(&tts_val_from_config(&cfg));
            let existing_entry = cur_tts
                .get("botCharacters")
                .and_then(|bc| bc.get(&effective_bot_key))
                .cloned();
            let existing_list = existing_entry
                .as_ref()
                .and_then(|e| e.get("characters"))
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            let spec_id = result
                .model_spec
                .get("id")
                .and_then(Value::as_str)
                .unwrap_or(model_spec.id);
            let merged = merge_character_speech_profiles(
                &existing_list,
                &result.learned_profiles,
                spec_id,
                false,
                false,
            );
            if merged.changed {
                let bot_name_str = body
                    .get("botName")
                    .and_then(Value::as_str)
                    .filter(|s| !s.trim().is_empty())
                    .or_else(|| bot_ctx.get("botName").and_then(Value::as_str))
                    .or_else(|| {
                        existing_entry
                            .as_ref()
                            .and_then(|e| e.get("botName").and_then(Value::as_str))
                    })
                    .unwrap_or(&effective_bot_key)
                    .trim()
                    .to_string();
                if let Some(bc_map) = cur_tts
                    .get_mut("botCharacters")
                    .and_then(Value::as_object_mut)
                {
                    bc_map.insert(
                        effective_bot_key.clone(),
                        json!({
                            "botKey": effective_bot_key,
                            "botName": bot_name_str,
                            "updatedAt": now_ms(),
                            "characters": merged.characters,
                        }),
                    );
                }
                let next_norm = normalize_tts_config(&cur_tts);
                bot_characters = next_norm
                    .get("botCharacters")
                    .and_then(|bc| bc.get(&effective_bot_key))
                    .and_then(|e| e.get("characters"))
                    .cloned();
                if let Ok(typed) = serde_json::from_value::<TtsConfig>(next_norm) {
                    cfg.tts = typed;
                    updated_cfg = true;
                }
            }
        }
        if updated_cfg {
            state.tts_provider.clear_cache();
            state.persist_config().await;
            bot_profiles_updated = true;
        }
    }

    let mut script_saved = false;
    let mut updated_at = 0u64;
    let save_flag = body.get("saveScript").and_then(Value::as_bool) != Some(false);
    let force_save = body
        .get("forceSave")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let eff_pm = effective_tts_cfg
        .get("parseMode")
        .and_then(Value::as_str)
        .unwrap_or("hybrid");
    let should_save = !script_key.is_empty()
        && !result.segments.is_empty()
        && save_flag
        && (result.mode_used == "llm"
            || (eff_pm == "rule" && result.mode_used == "rule")
            || force_save);
    if should_save {
        let preview: String = clean_text_for_tts(text, html).chars().take(140).collect();
        let rec_input = json!({
            "scriptKey": script_key,
            "botKey": effective_bot_key,
            "botName": body.get("botName").and_then(Value::as_str).filter(|s| !s.is_empty()).or_else(|| bot_ctx.get("botName").and_then(Value::as_str)).unwrap_or("").trim(),
            "chatKey": effective_chat_key,
            "msgIndex": body.get("msgIndex").cloned().unwrap_or(Value::Null),
            "role": role,
            "charName": char_name,
            "sourceTextPreview": preview,
            "modelSpecId": result.model_spec.get("id").and_then(Value::as_str).unwrap_or(model_spec.id),
            "modeUsed": result.mode_used,
            "manuallyEdited": false,
            "segments": result.segments,
        });
        if let Some(saved_rec) = state.tts_scripts.write().await.set(&script_key, rec_input) {
            script_saved = true;
            updated_at = saved_rec
                .get("updatedAt")
                .and_then(Value::as_u64)
                .unwrap_or(0);
        }
    }

    let mut resp = json!({
        "ok": true,
        "segments": result.segments,
        "modeUsed": result.mode_used,
        "warning": result.warning,
        "learnedProfiles": result.learned_profiles,
        "modelSpec": result.model_spec,
        "botKey": effective_bot_key,
        "scriptKey": script_key,
        "scriptSaved": script_saved,
        "scriptHit": false,
        "manuallyEdited": false,
        "updatedAt": updated_at,
        "botProfilesUpdated": bot_profiles_updated,
    });
    if let Some(bc) = bot_characters {
        if let Some(obj) = resp.as_object_mut() {
            obj.insert("botCharacters".into(), bc);
        }
    }
    json_response(StatusCode::OK, resp, &headers)
}

pub(crate) async fn post_tts_script_get(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    peer: PeerIp,
    body_bytes: bytes::Bytes,
) -> Response {
    if let Err(resp) = require_auth(&state, &headers, peer) {
        return resp;
    }
    let body = match parse_json_body(&headers, &body_bytes) {
        Ok(v) => v,
        Err(r) => return r,
    };
    let active_snap = active_snap_clone(&state).await;
    let cur_tts = normalize_tts_config(&tts_val_from_config(&*state.config.read().await));
    let model_spec = resolve_tts_speech_model_spec(&cur_tts);
    let (char_name, _, effective_bot_key, effective_chat_key) =
        resolve_script_scope(&body, &active_snap);
    let role = body.get("role").and_then(Value::as_str).unwrap_or("char");
    let text = body.get("text").and_then(Value::as_str).unwrap_or("");
    let html = body.get("html").and_then(Value::as_str).unwrap_or("");
    let script_key = {
        let sk = body
            .get("scriptKey")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string();
        if !sk.is_empty() {
            sk
        } else {
            build_tts_script_key(&effective_bot_key, role, text, html)
        }
    };
    let saved = if script_key.is_empty() {
        None
    } else {
        state.tts_scripts.read().await.get(&script_key)
    };
    let scope = if effective_bot_key.is_empty() {
        effective_chat_key.as_str()
    } else {
        effective_bot_key.as_str()
    };
    let script_out = saved.map(|mut rec| {
        let hydrated = hydrate_saved_script_segments(&rec, &cur_tts, &char_name, scope);
        if let Some(obj) = rec.as_object_mut() {
            obj.insert("segments".into(), Value::Array(hydrated));
        }
        rec
    });

    json_response(
        StatusCode::OK,
        json!({
            "ok": true,
            "exists": script_out.is_some(),
            "scriptKey": script_key,
            "modelSpec": model_spec.to_summary_json(),
            "script": script_out,
        }),
        &headers,
    )
}

pub(crate) async fn post_tts_script_save(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    peer: PeerIp,
    body_bytes: bytes::Bytes,
) -> Response {
    if let Err(resp) = require_auth(&state, &headers, peer) {
        return resp;
    }
    let body = match parse_json_body(&headers, &body_bytes) {
        Ok(v) => v,
        Err(r) => return r,
    };
    let active_snap = active_snap_clone(&state).await;
    let cur_tts = normalize_tts_config(&tts_val_from_config(&*state.config.read().await));
    let model_spec = resolve_tts_speech_model_spec(&cur_tts);
    let (char_name, _, effective_bot_key, effective_chat_key) =
        resolve_script_scope(&body, &active_snap);
    let role = body.get("role").and_then(Value::as_str).unwrap_or("char");
    let text = body.get("text").and_then(Value::as_str).unwrap_or("");
    let html = body.get("html").and_then(Value::as_str).unwrap_or("");
    let script_key = {
        let sk = body
            .get("scriptKey")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string();
        if !sk.is_empty() {
            sk
        } else {
            build_tts_script_key(&effective_bot_key, role, text, html)
        }
    };
    if script_key.is_empty() {
        return json_response(
            StatusCode::BAD_REQUEST,
            json!({ "error": "유효한 대본 식별자(scriptKey 또는 원문 텍스트)가 필요합니다." }),
            &headers,
        );
    }
    let Some(raw_segs) = body.get("segments").and_then(Value::as_array) else {
        return json_response(
            StatusCode::BAD_REQUEST,
            json!({ "error": "저장할 대본 구간(segments)이 비어 있습니다." }),
            &headers,
        );
    };
    if raw_segs.is_empty() {
        return json_response(
            StatusCode::BAD_REQUEST,
            json!({ "error": "저장할 대본 구간(segments)이 비어 있습니다." }),
            &headers,
        );
    }
    let normalized_segs: Vec<Value> = raw_segs
        .iter()
        .filter_map(|s| normalize_tts_script_segment(s, Some(&model_spec), true))
        .collect();
    if normalized_segs.is_empty() {
        return json_response(
            StatusCode::BAD_REQUEST,
            json!({ "error": "발화 가능한 텍스트가 포함된 구간이 최소 1개 이상 필요합니다." }),
            &headers,
        );
    }

    let prev = state.tts_scripts.read().await.get(&script_key);
    let bot_name = body
        .get("botName")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .or_else(|| active_snap.get("charName").and_then(Value::as_str))
        .or_else(|| {
            prev.as_ref()
                .and_then(|p| p.get("botName").and_then(Value::as_str))
        })
        .unwrap_or("")
        .trim()
        .to_string();
    let preview: String = body
        .get("sourceTextPreview")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| {
            let cleaned = clean_text_for_tts(text, html);
            if !cleaned.is_empty() {
                cleaned
            } else {
                prev.as_ref()
                    .and_then(|p| p.get("sourceTextPreview").and_then(Value::as_str))
                    .unwrap_or("")
                    .to_string()
            }
        })
        .chars()
        .take(140)
        .collect();
    let rec_in = json!({
        "scriptKey": script_key,
        "botKey": if !effective_bot_key.is_empty() {
            effective_bot_key.as_str()
        } else {
            prev.as_ref().and_then(|p| p.get("botKey").and_then(Value::as_str)).unwrap_or("")
        },
        "botName": bot_name,
        "chatKey": if !effective_chat_key.is_empty() {
            effective_chat_key.as_str()
        } else {
            prev.as_ref().and_then(|p| p.get("chatKey").and_then(Value::as_str)).unwrap_or("")
        },
        "msgIndex": body.get("msgIndex").cloned().unwrap_or_else(|| {
            prev.as_ref().and_then(|p| p.get("msgIndex").cloned()).unwrap_or(Value::Null)
        }),
        "role": body.get("role").and_then(Value::as_str).unwrap_or_else(|| {
            prev.as_ref().and_then(|p| p.get("role").and_then(Value::as_str)).unwrap_or("char")
        }),
        "charName": char_name,
        "sourceTextPreview": preview,
        "modelSpecId": model_spec.id,
        "modeUsed": "manual",
        "manuallyEdited": true,
        "segments": normalized_segs,
    });
    let saved = state
        .tts_scripts
        .write()
        .await
        .set(&script_key, rec_in)
        .and_then(|r| normalize_saved_tts_script_record(&r, Some(&model_spec)));
    state.tts_provider.clear_cache();

    let scope = if effective_bot_key.is_empty() {
        effective_chat_key.as_str()
    } else {
        effective_bot_key.as_str()
    };
    let script_out = saved.map(|mut rec| {
        let hydrated = hydrate_saved_script_segments(&rec, &cur_tts, &char_name, scope);
        if let Some(obj) = rec.as_object_mut() {
            obj.insert("segments".into(), Value::Array(hydrated));
        }
        rec
    });
    json_response(
        StatusCode::OK,
        json!({ "ok": true, "scriptKey": script_key, "script": script_out }),
        &headers,
    )
}

pub(crate) async fn post_tts_script_delete(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    peer: PeerIp,
    body_bytes: bytes::Bytes,
) -> Response {
    if let Err(resp) = require_auth(&state, &headers, peer) {
        return resp;
    }
    let body = match parse_json_body(&headers, &body_bytes) {
        Ok(v) => v,
        Err(r) => return r,
    };
    let active_snap = active_snap_clone(&state).await;
    let (_, _, effective_bot_key, _) = resolve_script_scope(&body, &active_snap);
    let script_key = {
        let sk = body
            .get("scriptKey")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string();
        if !sk.is_empty() {
            sk
        } else {
            build_tts_script_key(
                &effective_bot_key,
                body.get("role").and_then(Value::as_str).unwrap_or("char"),
                body.get("text").and_then(Value::as_str).unwrap_or(""),
                body.get("html").and_then(Value::as_str).unwrap_or(""),
            )
        }
    };
    let deleted = if script_key.is_empty() {
        false
    } else {
        state.tts_scripts.write().await.delete(&script_key)
    };
    state.tts_provider.clear_cache();
    json_response(
        StatusCode::OK,
        json!({ "ok": true, "deleted": deleted, "scriptKey": script_key }),
        &headers,
    )
}

#[derive(Deserialize)]
pub(crate) struct TtsScriptsQuery {
    #[serde(rename = "botKey")]
    pub(crate) bot_key: Option<String>,
}

pub(crate) async fn get_tts_scripts(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    peer: PeerIp,
    Query(query): Query<TtsScriptsQuery>,
) -> Response {
    if let Err(resp) = require_auth(&state, &headers, peer) {
        return resp;
    }
    let bot_key = query.bot_key.as_deref().unwrap_or("");
    let scripts = state.tts_scripts.read().await.list(bot_key);
    json_response(
        StatusCode::OK,
        json!({ "ok": true, "total": scripts.len(), "scripts": scripts }),
        &headers,
    )
}
