// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! Axum HTTP handlers for Phase 5: Multi-Speaker TTS Analysis, Script Store,
//! Audio Synthesis, Voice Profiles, and Model/Server Discovery.

use std::sync::Arc;
use std::time::Instant;

use axum::body::Body;
use axum::extract::{Query, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use risumote_core::config::{ModelProfile, RelayConfig, TtsConfig};
use risumote_media::{
    analyze_tts_segments, build_bot_cast_analysis_messages, build_tts_bot_key,
    build_tts_bot_key_str, build_tts_chat_key, build_tts_script_key, builtin_voices_for_group,
    clean_text_for_tts, hydrate_saved_script_segments, list_tts_models,
    merge_character_speech_profiles, normalize_saved_tts_script_record, normalize_tts_config,
    normalize_tts_script_segment, normalize_voice_group, normalize_voice_profiles,
    parse_bot_cast_analysis_response, resolve_tts_speech_model_spec, scan_local_tts_servers,
    tts_endpoint_presets, tts_provider_meta, AnalyzeSegmentsInput, SynthesizeOptions,
    TestTtsOptions,
};
use risumote_prompt::{is_module_lore_entry, parse_lore_decorators, LoreEntry};
use risumote_router::llm::{call_llm_non_stream, LlmCallOptions};
use risumote_router::translator::resolve_translator_profile;
use serde::Deserialize;
use serde_json::{json, Map, Value};

use crate::routes::{apply_cors, json_response, require_auth, PeerIp};
use crate::state::{now_ms, AppState};

fn parse_json_body(headers: &HeaderMap, body_bytes: &[u8]) -> Result<Value, Response> {
    if body_bytes.is_empty() {
        return Ok(json!({}));
    }
    serde_json::from_slice(body_bytes).map_err(|e| {
        json_response(
            StatusCode::BAD_REQUEST,
            json!({ "error": e.to_string() }),
            headers,
        )
    })
}

fn tts_val_from_config(cfg: &RelayConfig) -> Value {
    serde_json::to_value(&cfg.tts).unwrap_or(Value::Null)
}

fn merge_tts_patch(base_tts: &Value, patch: &Map<String, Value>) -> Value {
    let mut base_obj = normalize_tts_config(base_tts)
        .as_object()
        .cloned()
        .unwrap_or_default();
    let prev_key = base_obj
        .get("apiKey")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let prev_url = base_obj
        .get("apiUrl")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let explicit_key = patch
        .get("apiKey")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let next_url = patch
        .get("apiUrl")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let origin_changed = match (
        next_url.and_then(risumote_core::security::http_origin_tuple),
        risumote_core::security::http_origin_tuple(&prev_url),
    ) {
        (Some(n), Some(p)) => n != p,
        (Some(_), None) => !prev_url.trim().is_empty(),
        _ => false,
    };
    for (k, v) in patch {
        if k == "apiKey" {
            let s = v.as_str().unwrap_or("");
            base_obj.insert(
                "apiKey".into(),
                Value::String(if s.is_empty() {
                    if origin_changed {
                        String::new()
                    } else {
                        prev_key.clone()
                    }
                } else {
                    s.to_string()
                }),
            );
        } else {
            base_obj.insert(k.clone(), v.clone());
        }
    }
    if explicit_key.is_none() && origin_changed {
        base_obj.insert("apiKey".into(), Value::String(String::new()));
    }
    normalize_tts_config(&Value::Object(base_obj))
}

async fn resolve_tts_llm_profile(state: &AppState) -> Option<ModelProfile> {
    let cfg = state.config.read().await.clone();
    let tts_val = normalize_tts_config(&tts_val_from_config(&cfg));
    let llm_source = tts_val
        .get("llmSource")
        .and_then(Value::as_str)
        .unwrap_or("translator");
    if llm_source == "active" {
        return state.active_profile().await;
    }
    if llm_source == "aux" {
        return match state.aux_profile().await {
            Some(p) => Some(p),
            None => state.active_profile().await,
        };
    }
    let resolved_tr = resolve_translator_profile(&cfg);
    let tr = &cfg.translator;
    let is_custom_tr =
        tr.profile_id == "custom" || (tr.profile_id.is_empty() && !tr.use_active_profile);
    if is_custom_tr
        && resolved_tr.api_key.is_empty()
        && resolved_tr.provider_type != "openai_compat"
    {
        return state.active_profile().await;
    }
    if !resolved_tr.base_url.is_empty() || !resolved_tr.model.is_empty() {
        let mut prof = resolved_tr;
        prof.name = "TTS Script Director (Translator)".to_string();
        prof.temperature = json!(0.15);
        prof.max_tokens = json!(2048);
        return Some(prof);
    }
    state.active_profile().await
}

fn extract_tts_bot_context(snap: &Value, fallback_bot_key: &str, fallback_bot_name: &str) -> Value {
    let raw_ctx = snap.get("charContext").and_then(Value::as_object);
    let bot_key = if !fallback_bot_key.is_empty() {
        build_tts_bot_key(&json!(fallback_bot_key))
    } else {
        build_tts_bot_key(snap)
    };
    let bot_name = if !fallback_bot_name.trim().is_empty() {
        fallback_bot_name.trim().to_string()
    } else {
        snap.get("charName")
            .and_then(Value::as_str)
            .or_else(|| raw_ctx.and_then(|c| c.get("name").and_then(Value::as_str)))
            .unwrap_or("")
            .trim()
            .to_string()
    };

    let lore_list = raw_ctx
        .and_then(|c| c.get("loreEntries"))
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let mut lore_snips = Vec::new();
    let mut lore_chars = 0usize;
    for raw in lore_list {
        let Ok(entry) = serde_json::from_value::<LoreEntry>(raw.clone()) else {
            continue;
        };
        if !entry.enabled || entry.mode == "folder" || is_module_lore_entry(&entry) {
            continue;
        }
        let parsed = parse_lore_decorators(&entry.content);
        let clean_body = parsed.content.trim();
        if clean_body.is_empty() {
            continue;
        }
        let title = if !entry.comment.trim().is_empty() {
            entry.comment.trim()
        } else {
            entry.key.trim()
        };
        let line = if title.is_empty() {
            clean_body.to_string()
        } else {
            format!("[{title}] {clean_body}")
        };
        let line_chars = line.chars().count();
        if lore_chars + line_chars > 3400 && !lore_snips.is_empty() {
            break;
        }
        lore_snips.push(line);
        lore_chars += line_chars;
    }

    let msgs = snap
        .get("messages")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let start = msgs.len().saturating_sub(10);
    let recent_dialogue: String = msgs[start..]
        .iter()
        .filter_map(|m| {
            let role = m.get("role").and_then(Value::as_str).unwrap_or("char");
            let who = if role == "user" {
                snap.get("personaName")
                    .and_then(Value::as_str)
                    .or_else(|| raw_ctx.and_then(|c| c.get("personaName").and_then(Value::as_str)))
                    .unwrap_or("User")
            } else if bot_name.is_empty() {
                "Character"
            } else {
                bot_name.as_str()
            };
            let collapsed: String = m
                .get("text")
                .and_then(Value::as_str)
                .unwrap_or("")
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
                .chars()
                .take(320)
                .collect();
            (!collapsed.is_empty()).then(|| format!("{who}: {collapsed}"))
        })
        .collect::<Vec<_>>()
        .join("\n")
        .chars()
        .take(2400)
        .collect();

    let clamp_ctx = |key: &str, max_c: usize| -> String {
        raw_ctx
            .and_then(|c| c.get(key))
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .chars()
            .take(max_c)
            .collect()
    };

    json!({
        "botKey": bot_key,
        "botName": bot_name,
        "desc": clamp_ctx("desc", 2500),
        "firstMessage": clamp_ctx("firstMessage", 1200),
        "note": clamp_ctx("note", 800),
        "loreSummary": lore_snips.join("\n").chars().take(3500).collect::<String>(),
        "recentDialogue": recent_dialogue,
    })
}

async fn active_snap_clone(state: &AppState) -> Value {
    let rt = state.runtime.read().await;
    rt.base_snapshot
        .clone()
        .unwrap_or_else(|| rt.snapshot.clone())
}

fn resolve_script_scope(body: &Value, active_snap: &Value) -> (String, String, String, String) {
    let char_name = body
        .get("charName")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .or_else(|| active_snap.get("charName").and_then(Value::as_str))
        .unwrap_or("Character")
        .to_string();
    let persona_name = body
        .get("personaName")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .or_else(|| active_snap.get("personaName").and_then(Value::as_str))
        .or_else(|| {
            active_snap
                .get("charContext")
                .and_then(|c| c.get("personaName"))
                .and_then(Value::as_str)
        })
        .unwrap_or("나")
        .to_string();
    let bot_src = body
        .get("botKey")
        .or_else(|| body.get("chatKey"))
        .unwrap_or(active_snap);
    let effective_bot_key = build_tts_bot_key(bot_src);
    let effective_chat_key = body
        .get("chatKey")
        .and_then(Value::as_str)
        .map(str::to_string)
        .unwrap_or_else(|| build_tts_chat_key(active_snap));
    (
        char_name,
        persona_name,
        effective_bot_key,
        effective_chat_key,
    )
}

fn audio_binary_response(
    bytes: Vec<u8>,
    mime: &str,
    req_headers: &HeaderMap,
    extra: &[(&str, &str)],
) -> Response {
    let mut out = HeaderMap::new();
    let ct = HeaderValue::from_str(mime).unwrap_or_else(|_| HeaderValue::from_static("audio/mpeg"));
    out.insert(header::CONTENT_TYPE, ct);
    out.insert(
        header::CONTENT_LENGTH,
        HeaderValue::from_str(&bytes.len().to_string()).unwrap(),
    );
    out.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    out.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    apply_cors(req_headers, &mut out);
    for (k, v) in extra {
        if let (Ok(hn), Ok(hv)) = (
            header::HeaderName::from_bytes(k.as_bytes()),
            HeaderValue::from_str(v),
        ) {
            out.insert(hn, hv);
        }
    }
    (StatusCode::OK, out, Body::from(bytes)).into_response()
}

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
    bot_key: Option<String>,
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
                target_api_url = Some("http://127.0.0.1:8081/v1/tts".into());
            }
            if target_model.is_empty() && !cur_is_fish {
                target_model = "s2-pro".into();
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
