// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! TTS synthesis, model/voice discovery and bot cast endpoints.

#[allow(unused_imports)]
use super::*;

/// Endpoint preset used when switching a non-Fish provider to the Fish voice group.
const FISH_GROUP_DEFAULT_PRESET_ID: &str = "fish_local_8081";

/// Reads a string field from a `tts_endpoint_presets()` entry by id.
fn endpoint_preset_field(id: &str, field: &str) -> Option<String> {
    tts_endpoint_presets()
        .as_array()?
        .iter()
        .find(|p| p.get("id").and_then(Value::as_str) == Some(id))?
        .get(field)?
        .as_str()
        .map(str::to_string)
}

pub(crate) async fn post_tts_synthesize(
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
    let raw_tts = tts_val_from_config(&*state.config.read().await);
    let char_name = body
        .get("charName")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .or_else(|| active_snap.get("charName").and_then(Value::as_str))
        .unwrap_or("Character")
        .to_string();
    let chat_key = body
        .get("botKey")
        .or_else(|| body.get("chatKey"))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| build_tts_bot_key(&active_snap));
    let override_voice_id = body
        .get("overrideVoiceId")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let segment = body.get("segment").cloned().unwrap_or(Value::Null);

    match state
        .tts_provider
        .synthesize_segment(
            &segment,
            &raw_tts,
            &SynthesizeOptions {
                char_name,
                override_voice_id,
                chat_key,
                timeout_ms: None,
            },
        )
        .await
    {
        Ok(res) => audio_binary_response(
            res.bytes,
            &res.mime,
            &headers,
            &[
                ("X-TTS-Cache", if res.cache_hit { "HIT" } else { "MISS" }),
                ("X-TTS-Voice", &res.voice_id),
                ("X-TTS-Provider", &res.provider),
            ],
        ),
        Err(e) => json_response(StatusCode::BAD_GATEWAY, json!({ "error": e }), &headers),
    }
}

pub(crate) async fn post_tts_test(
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
    let base_tts = tts_val_from_config(&*state.config.read().await);
    let patch = body
        .get("ttsOverride")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let merged_cfg = merge_tts_patch(&base_tts, &patch);
    let chat_key = body
        .get("botKey")
        .or_else(|| body.get("chatKey"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let tone_tags = body.get("toneTags").and_then(Value::as_array).map(|arr| {
        arr.iter()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect()
    });
    let speed = body.get("speed").and_then(Value::as_f64);

    let t0 = Instant::now();
    match state
        .tts_provider
        .test_connection(
            &merged_cfg,
            &TestTtsOptions {
                text: body
                    .get("text")
                    .and_then(Value::as_str)
                    .unwrap_or("안녕하세요. RisuMote 음성 테스트입니다.")
                    .to_string(),
                kind: body
                    .get("kind")
                    .and_then(Value::as_str)
                    .unwrap_or("dialogue")
                    .to_string(),
                speaker: body
                    .get("speaker")
                    .and_then(Value::as_str)
                    .unwrap_or("Tester")
                    .to_string(),
                gender: body
                    .get("gender")
                    .and_then(Value::as_str)
                    .unwrap_or("female")
                    .to_string(),
                voice_id: body
                    .get("voiceId")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
                tone_tag: body
                    .get("toneTag")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
                tone_tags,
                instruction: body
                    .get("instruction")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
                speed,
                manual_override: body
                    .get("manualOverride")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                chat_key,
            },
        )
        .await
    {
        Ok(res) => {
            let elapsed = t0.elapsed().as_millis().to_string();
            audio_binary_response(
                res.bytes,
                &res.mime,
                &headers,
                &[
                    ("X-TTS-Provider", &res.provider),
                    ("X-TTS-Voice", &res.voice_id),
                    ("X-TTS-Elapsed-Ms", &elapsed),
                ],
            )
        }
        Err(e) => json_response(StatusCode::BAD_GATEWAY, json!({ "error": e }), &headers),
    }
}

pub(crate) async fn post_tts_models(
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
    let base_tts = tts_val_from_config(&*state.config.read().await);
    let cur_cfg = normalize_tts_config(&base_tts);
    let cur_prov = cur_cfg
        .get("provider")
        .and_then(Value::as_str)
        .unwrap_or("fish_local");
    let req_group =
        normalize_voice_group(body.get("group").and_then(Value::as_str).unwrap_or(""), "");

    let mut target_provider = body
        .get("provider")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let mut target_api_url = body
        .get("apiUrl")
        .and_then(Value::as_str)
        .map(str::to_string);
    let mut target_model = body
        .get("model")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();

    if target_provider.is_empty() && !req_group.is_empty() {
        let cur_is_fish = tts_provider_meta(cur_prov).kind == "fish";
        if req_group == "fish" {
            target_provider = if cur_is_fish { cur_prov } else { "fish_local" }.to_string();
            if target_api_url.is_none() && !cur_is_fish {
                target_api_url = endpoint_preset_field(FISH_GROUP_DEFAULT_PRESET_ID, "apiUrl");
            }
            if target_model.is_empty() && !cur_is_fish {
                target_model = endpoint_preset_field(FISH_GROUP_DEFAULT_PRESET_ID, "model")
                    .unwrap_or_default();
            }
        } else if req_group == "openai" {
            let cur_is_oa = cur_prov == "openai_compat_cloud";
            target_provider = "openai_compat_cloud".into();
            if target_api_url.is_none() && !cur_is_oa {
                target_api_url = Some(tts_provider_meta("openai_compat_cloud").api_url.into());
            }
            if target_model.is_empty() && !cur_is_oa {
                target_model = tts_provider_meta("openai_compat_cloud").model.into();
            }
        } else {
            let cur_is_qwen = cur_prov == "openai_compat_local";
            target_provider = "openai_compat_local".into();
            if target_api_url.is_none() && !cur_is_qwen {
                target_api_url = Some(tts_provider_meta("openai_compat_local").api_url.into());
            }
            if target_model.is_empty() && !cur_is_qwen {
                target_model = tts_provider_meta("openai_compat_local").model.into();
            }
        }
    }

    let mut patch = Map::new();
    if !target_provider.is_empty() {
        patch.insert("provider".into(), Value::String(target_provider));
    }
    if let Some(u) = target_api_url {
        patch.insert("apiUrl".into(), Value::String(u));
    }
    if !target_model.is_empty() {
        patch.insert("model".into(), Value::String(target_model));
    }
    if let Some(k) = body.get("apiKey").and_then(Value::as_str) {
        if !k.is_empty() {
            patch.insert("apiKey".into(), Value::String(k.to_string()));
        }
    }
    let merged_cfg = merge_tts_patch(&base_tts, &patch);
    let mut result = list_tts_models(state.llm.http(), &merged_cfg, 8000).await;
    if let Some(obj) = result.as_object_mut() {
        obj.insert("ok".into(), Value::Bool(true));
        obj.insert("voiceProfiles".into(), cur_cfg["voiceProfiles"].clone());
    }
    json_response(StatusCode::OK, result, &headers)
}

pub(crate) async fn post_tts_voice_profiles(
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

    let presets = state.presets.read().await;
    let sanitized_out = {
        let mut cfg = state.config.write().await;
        let mut cur_tts = normalize_tts_config(&tts_val_from_config(&cfg));
        let mut next_profiles = cur_tts["voiceProfiles"]
            .as_object()
            .cloned()
            .unwrap_or_default();

        if let Some(vp_all) = body.get("voiceProfiles").filter(|v| v.is_object()) {
            next_profiles = normalize_voice_profiles(vp_all)
                .as_object()
                .cloned()
                .unwrap_or_default();
        } else {
            let grp =
                normalize_voice_group(body.get("group").and_then(Value::as_str).unwrap_or(""), "");
            if grp.is_empty() {
                return json_response(
                    StatusCode::BAD_REQUEST,
                    json!({ "error": "유효한 보이스 영역(fish | openai | qwen)을 지정하세요." }),
                    &headers,
                );
            }
            let action = body
                .get("action")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_ascii_lowercase();
            let mut grp_list = next_profiles
                .get(&grp)
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();

            if action == "delete" {
                let del_id = body.get("id").and_then(Value::as_str).unwrap_or("").trim();
                grp_list.retain(|item| item.get("id").and_then(Value::as_str) != Some(del_id));
                next_profiles.insert(grp, Value::Array(grp_list));
            } else if action == "upsert" {
                let item = body.get("item").filter(|v| v.is_object()).unwrap_or(&body);
                let item_id = item
                    .get("id")
                    .or_else(|| item.get("voiceId"))
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim()
                    .to_string();
                if item_id.is_empty() {
                    return json_response(
                        StatusCode::BAD_REQUEST,
                        json!({ "error": "Voice / Reference ID가 비어 있습니다." }),
                        &headers,
                    );
                }
                let mut combined = grp_list.clone();
                combined.push(item.clone());
                let norm_group = normalize_voice_profiles(&json!({ &grp: combined }))[&grp]
                    .as_array()
                    .cloned()
                    .unwrap_or_default();
                if let Some(updated_entry) = norm_group
                    .iter()
                    .find(|x| x.get("id").and_then(Value::as_str) == Some(item_id.as_str()))
                    .cloned()
                {
                    if let Some(pos) = grp_list
                        .iter()
                        .position(|x| x.get("id").and_then(Value::as_str) == Some(item_id.as_str()))
                    {
                        let custom_label = item
                            .get("label")
                            .or_else(|| item.get("name"))
                            .and_then(Value::as_str)
                            .unwrap_or(&item_id)
                            .trim();
                        let mut merged_entry = updated_entry;
                        if !custom_label.is_empty() {
                            if let Some(m) = merged_entry.as_object_mut() {
                                m.insert("label".into(), Value::String(custom_label.into()));
                            }
                        }
                        grp_list[pos] = merged_entry;
                    } else {
                        grp_list.push(updated_entry);
                    }
                }
                next_profiles.insert(grp, Value::Array(grp_list));
            } else if let Some(profs) = body.get("profiles").and_then(Value::as_array) {
                let norm = normalize_voice_profiles(&json!({ &grp: profs }))[&grp].clone();
                next_profiles.insert(grp, norm);
            } else {
                return json_response(
                    StatusCode::BAD_REQUEST,
                    json!({ "error": "지원하지 않는 voice-profiles 요청 형식입니다." }),
                    &headers,
                );
            }
        }

        if let Some(obj) = cur_tts.as_object_mut() {
            obj.insert(
                "voiceProfiles".into(),
                normalize_voice_profiles(&Value::Object(next_profiles)),
            );
        }
        let next_norm = normalize_tts_config(&cur_tts);
        if let Ok(typed) = serde_json::from_value::<TtsConfig>(next_norm) {
            cfg.tts = typed;
        }
        state.sanitize_full_config_with_presets(&cfg, &presets)
    };

    state.tts_provider.clear_cache();
    state.persist_config().await;
    json_response(StatusCode::OK, sanitized_out, &headers)
}

pub(crate) async fn get_tts_discover(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    peer: PeerIp,
) -> Response {
    if let Err(resp) = require_auth(&state, &headers, peer) {
        return resp;
    }
    let servers = scan_local_tts_servers(state.llm.http(), 1500).await;
    json_response(
        StatusCode::OK,
        json!({ "ok": true, "servers": servers, "presets": tts_endpoint_presets() }),
        &headers,
    )
}

pub(crate) async fn post_tts_analyze_bot_cast(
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
    let mut bot_ctx = extract_tts_bot_context(
        &active_snap,
        body.get("botKey").and_then(Value::as_str).unwrap_or(""),
        body.get("botName").and_then(Value::as_str).unwrap_or(""),
    );
    if let Some(bc_obj) = bot_ctx.as_object_mut() {
        for (field, max_len) in [
            ("desc", 2500usize),
            ("loreSummary", 3500usize),
            ("firstMessage", 1200usize),
            ("note", 800usize),
            ("recentDialogue", 2400usize),
        ] {
            if let Some(s) = body.get(field).and_then(Value::as_str).map(str::trim) {
                if !s.is_empty() {
                    bc_obj.insert(
                        field.into(),
                        Value::String(s.chars().take(max_len).collect()),
                    );
                }
            }
        }
    }
    let bot_key = bot_ctx
        .get("botKey")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    if bot_key.is_empty() {
        return json_response(
            StatusCode::BAD_REQUEST,
            json!({ "error": "분석할 봇 정보를 찾을 수 없습니다. 먼저 채팅방에서 봇을 열어주세요." }),
            &headers,
        );
    }

    let cur_tts = normalize_tts_config(&tts_val_from_config(&*state.config.read().await));
    let model_spec = resolve_tts_speech_model_spec(&cur_tts);
    let mut available_voices = cur_tts
        .get("voiceProfiles")
        .and_then(|vp| vp.get(model_spec.voice_group))
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    available_voices.extend(builtin_voices_for_group(model_spec.voice_group));

    let existing_entry = cur_tts
        .get("botCharacters")
        .and_then(|bc| bc.get(&bot_key))
        .cloned();
    let existing_chars = existing_entry
        .as_ref()
        .and_then(|e| e.get("characters"))
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();

    let Some(profile) = resolve_tts_llm_profile(&state).await else {
        return json_response(
            StatusCode::BAD_REQUEST,
            json!({ "error": "대본 분석용 모델 프로필이 설정되지 않았습니다." }),
            &headers,
        );
    };

    let messages =
        build_bot_cast_analysis_messages(&bot_ctx, &existing_chars, &cur_tts, &available_voices);
    let lore_entries = state.current_lore_entries().await;
    let raw_out = match call_llm_non_stream(
        &state.llm,
        &profile,
        &messages,
        &LlmCallOptions {
            force_temperature: Some(0.2),
            timeout_ms: Some(60_000),
            source: "tts_cast_analyze".into(),
            local_port: state.port,
            ..Default::default()
        },
        &state.request_logs,
        &lore_entries,
    )
    .await
    {
        Ok(r) => r.text,
        Err(e) => {
            return json_response(
                StatusCode::INTERNAL_SERVER_ERROR,
                json!({ "error": e.to_string() }),
                &headers,
            );
        }
    };

    let available_ids: Vec<String> = available_voices
        .iter()
        .filter_map(|v| v.get("id").and_then(Value::as_str).map(str::to_string))
        .collect();
    let parsed_chars =
        match parse_bot_cast_analysis_response(&raw_out, Some(&model_spec), &available_ids) {
            Ok(c) => c,
            Err(e) => {
                return json_response(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    json!({ "error": e }),
                    &headers,
                );
            }
        };

    let overwrite_voices = body
        .get("overwriteVoices")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let merged = merge_character_speech_profiles(
        &existing_chars,
        &parsed_chars,
        model_spec.id,
        true,
        overwrite_voices,
    );

    let bot_name_str = bot_ctx
        .get("botName")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .or_else(|| {
            existing_entry
                .as_ref()
                .and_then(|e| e.get("botName").and_then(Value::as_str))
        })
        .unwrap_or(&bot_key)
        .trim()
        .to_string();

    let presets = state.presets.read().await;
    let (saved_bot_chars, sanitized_cfg, resolved_bot_name) = {
        let mut cfg = state.config.write().await;
        let mut next_tts = normalize_tts_config(&tts_val_from_config(&cfg));
        if let Some(obj) = next_tts.as_object_mut() {
            obj.insert("characterVoicesEnabled".into(), Value::Bool(true));
            if let Some(bc_map) = obj.get_mut("botCharacters").and_then(Value::as_object_mut) {
                bc_map.insert(
                    bot_key.clone(),
                    json!({
                        "botKey": bot_key,
                        "botName": bot_name_str,
                        "updatedAt": now_ms(),
                        "characters": merged.characters,
                    }),
                );
            }
        }
        let normalized = normalize_tts_config(&next_tts);
        let entry = normalized["botCharacters"][&bot_key].clone();
        if let Ok(typed) = serde_json::from_value::<TtsConfig>(normalized) {
            cfg.tts = typed;
        }
        (
            entry["characters"].clone(),
            state.sanitize_full_config_with_presets(&cfg, &presets),
            entry["botName"].clone(),
        )
    };

    state.tts_provider.clear_cache();
    state.persist_config().await;

    json_response(
        StatusCode::OK,
        json!({
            "ok": true,
            "botKey": bot_key,
            "botName": resolved_bot_name,
            "modelSpec": model_spec.to_summary_json(),
            "addedCount": merged.added_count,
            "updatedCount": merged.updated_count,
            "characters": saved_bot_chars,
            "config": sanitized_cfg,
        }),
        &headers,
    )
}

pub(crate) async fn post_tts_characters(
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

    let chars = body
        .get("characters")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let raw_bot_key = body
        .get("botKey")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty() && *s != "__global__")
        .map(build_tts_bot_key_str)
        .unwrap_or_default();

    let presets = state.presets.read().await;
    let sanitized_out = {
        let mut cfg = state.config.write().await;
        let mut cur_tts = normalize_tts_config(&tts_val_from_config(&cfg));
        if !raw_bot_key.is_empty() {
            if body.get("action").and_then(Value::as_str) == Some("deleteBot") {
                if let Some(bc) = cur_tts
                    .get_mut("botCharacters")
                    .and_then(Value::as_object_mut)
                {
                    bc.remove(&raw_bot_key);
                }
            } else {
                let existing_name = cur_tts
                    .get("botCharacters")
                    .and_then(|bc| bc.get(&raw_bot_key))
                    .and_then(|e| e.get("botName"))
                    .and_then(Value::as_str)
                    .unwrap_or(&raw_bot_key)
                    .to_string();
                let bot_name = body
                    .get("botName")
                    .and_then(Value::as_str)
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or(&existing_name)
                    .trim()
                    .to_string();
                if let Some(bc) = cur_tts
                    .get_mut("botCharacters")
                    .and_then(Value::as_object_mut)
                {
                    bc.insert(
                        raw_bot_key.clone(),
                        json!({
                            "botKey": raw_bot_key,
                            "botName": bot_name,
                            "updatedAt": now_ms(),
                            "characters": chars,
                        }),
                    );
                }
            }
        } else if let Some(obj) = cur_tts.as_object_mut() {
            obj.insert("characters".into(), Value::Array(chars));
        }
        if let Some(enabled) = body.get("characterVoicesEnabled").and_then(Value::as_bool) {
            if let Some(obj) = cur_tts.as_object_mut() {
                obj.insert("characterVoicesEnabled".into(), Value::Bool(enabled));
            }
        }
        if let Some(obj) = cur_tts.as_object_mut() {
            obj.insert("chatCharacters".into(), Value::Object(Map::new()));
        }
        let next_norm = normalize_tts_config(&cur_tts);
        if let Ok(typed) = serde_json::from_value::<TtsConfig>(next_norm) {
            cfg.tts = typed;
        }
        state.sanitize_full_config_with_presets(&cfg, &presets)
    };

    state.tts_provider.clear_cache();
    state.persist_config().await;
    json_response(StatusCode::OK, sanitized_out, &headers)
}
