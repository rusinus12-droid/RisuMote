// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! Axum HTTP handlers for Phase 3B: Direct Chat, Reroll, Cancel, Presets, Lorebook, OOC Store, and Chat Journal.

use std::collections::BTreeSet;
use std::fs;
use std::sync::Arc;
use std::time::Duration;

use axum::extract::{Path as AxumPath, Query, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use risumote_core::config::{
    normalize_direct_history_mode, normalize_direct_pipeline_mode, ModelProfile,
};
use risumote_core::journal::hash_chat_msg_digest;
use risumote_modules::TurnPrepOptions;
use risumote_prompt::{
    append_two_pass_polish_directive, audit_draft_secret_knowledge_leaks,
    audit_draft_with_deterministic_guards, build_direct_prompt_messages, build_ooc_auto_title,
    build_standalone_ooc_prompt_messages, build_two_pass_draft_messages,
    build_two_pass_foreign_leak_repair_messages, dedupe_trailing_status_lines_with_inline_tags,
    detect_foreign_language_leaks_in_korean_prose, extract_legacy_ooc_turns,
    extract_ooc_inner_text, extract_terminal_scene_tail, filter_ooc_turns_from_history,
    get_lore_char_key_from_snap, has_active_status_data_contract,
    infer_inline_story_tag_names_from_prompt, is_leave_prose_polish_disabled, is_module_lore_entry,
    is_ooc_mode_active_from_vars, isolate_araya_scene_entities, normalize_post_chat_bot_injections,
    parse_lore_decorators, preset_supports_native_ooc_toggle, prune_stale_araya_pending_hooks,
    reconcile_leave_hayaku_footer_contract, resolve_effective_intimate_asset_mode,
    resolve_effective_toggle_vars, resolve_effective_writing_rp_mode,
    restore_sliding_stripped_assistant_tags, sanitize_assistant_output_with_entities,
    select_cache_friendly_history, select_source_history_for_turn, strip_aux_blocks_from_prose,
    ChatHistoryMessage, DeterministicAuditOptions, DirectPromptInput, LoreDecorators, LoreEntry,
    ManualPresetToggle, OocThreadEntry, PresetData, PromptMessage, PromptSnapshot,
    StandaloneOocInput, TwoPassDraftInput,
};
use risumote_router::llm::{call_llm_non_stream, LlmCallOptions, LlmCallResult};
use risumote_router::messages::{apply_prompt_override, compute_ua_turn_stats};
use serde::Deserialize;
use serde_json::{json, Value};
use tokio::sync::watch;

use crate::module_routes::{module_persona_from_snap, sync_snap_vars_from_chat_obj};
use crate::routes::{apply_cors, json_response, require_auth, PeerIp};
use crate::state::{now_ms, AppState, DirectRunHandle};
use crate::stores::{new_uuid_v4, ChatJournalStore, NewOocEntry};

const EMPTY_INPUT_CONTINUE_TEXT: &str = "직전 상황을 이어서 묘사하세요.";
const DIRECT_CANCEL_MESSAGE: &str = "사용자가 응답 요청을 취소했습니다.";

#[derive(Debug)]
enum DirectTurnError {
    Cancelled,
    Msg(String),
}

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

fn parse_optional_isize(val: Option<&Value>) -> Option<isize> {
    match val {
        Some(Value::Number(n)) => n.as_i64().map(|x| x as isize),
        Some(Value::String(s)) => {
            let t = s.trim();
            if t.is_empty() {
                None
            } else {
                t.parse::<isize>().ok()
            }
        }
        _ => None,
    }
}

fn parse_optional_isize_str(s: Option<&str>) -> Option<isize> {
    s.map(str::trim)
        .filter(|x| !x.is_empty())
        .and_then(|x| x.parse::<isize>().ok())
}

fn snapshot_ends_with_user_message(snap: &Value) -> bool {
    let Some(msgs) = snap.get("messages").and_then(Value::as_array) else {
        return false;
    };
    msgs.last()
        .and_then(|m| m.get("role"))
        .and_then(Value::as_str)
        == Some("user")
}

fn manual_toggles_from_config(raw: &[Value]) -> Vec<ManualPresetToggle> {
    raw.iter()
        .filter_map(|v| serde_json::from_value::<ManualPresetToggle>(v.clone()).ok())
        .collect()
}

fn collect_registered_asset_names(snap: &Value) -> Vec<String> {
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    let mut push = |s: &str| {
        let t = s.trim();
        if !t.is_empty() && seen.insert(t.to_string()) {
            out.push(t.to_string());
        }
    };
    if let Some(ctx) = snap.get("charContext").and_then(Value::as_object) {
        for key in ["charAssetNames", "emotionNames"] {
            if let Some(arr) = ctx.get(key).and_then(Value::as_array) {
                for item in arr {
                    if let Some(s) = item.as_str() {
                        push(s);
                    }
                }
            }
        }
        if let Some(map) = ctx.get("moduleAssetMap").and_then(Value::as_object) {
            for arr_val in map.values() {
                if let Some(arr) = arr_val.as_array() {
                    for item in arr {
                        if let Some(s) = item.as_str() {
                            push(s);
                        }
                    }
                }
            }
        }
    }
    if let Some(amap) = snap.get("assetMap").and_then(Value::as_object) {
        for k in amap.keys() {
            push(k);
        }
    }
    out
}

fn parse_prompt_snapshot(snap_val: &Value) -> PromptSnapshot {
    match serde_json::from_value::<PromptSnapshot>(snap_val.clone()) {
        Ok(s) => s,
        Err(e) => {
            tracing::warn!("[DirectPrompt] PromptSnapshot deserialization failed: {e}");
            PromptSnapshot::default()
        }
    }
}

async fn call_non_stream_cancellable(
    state: &AppState,
    cancel_rx: &mut watch::Receiver<bool>,
    profile: &ModelProfile,
    messages: &[Value],
    opts: &LlmCallOptions,
    lore_entries: &[Value],
) -> Result<LlmCallResult, DirectTurnError> {
    if *cancel_rx.borrow() {
        return Err(DirectTurnError::Cancelled);
    }
    tokio::select! {
        biased;
        _ = cancel_rx.changed() => Err(DirectTurnError::Cancelled),
        res = call_llm_non_stream(&state.llm, profile, messages, opts, &state.request_logs, lore_entries) => {
            if *cancel_rx.borrow() {
                return Err(DirectTurnError::Cancelled);
            }
            res.map_err(|e| DirectTurnError::Msg(e.to_string()))
        }
    }
}

struct DirectModelTurnArgs<'a> {
    profile: &'a ModelProfile,
    preset: Option<&'a PresetData>,
    snap_val: &'a Value,
    prompt_snap: &'a PromptSnapshot,
    history_messages: &'a [ChatHistoryMessage],
    user_text: &'a str,
    final_msgs: &'a [Value],
    char_index: isize,
    chat_index: isize,
    source: &'a str,
}

async fn execute_direct_model_turn(
    state: &AppState,
    cancel_rx: &mut watch::Receiver<bool>,
    args: &DirectModelTurnArgs<'_>,
) -> Result<LlmCallResult, DirectTurnError> {
    let cfg_snapshot = state.config.read().await.clone();
    let lore_entries = state.current_lore_entries().await;

    let char_name = args
        .prompt_snap
        .char_context
        .as_ref()
        .map(|c| c.name.as_str())
        .filter(|s| !s.is_empty())
        .unwrap_or(args.prompt_snap.char_name.as_str());
    let persona_name = args
        .prompt_snap
        .char_context
        .as_ref()
        .map(|c| c.persona_name.as_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("User");
    let narrative_scope_key = format!("{}:{}", args.char_index, args.chat_index);
    let preset_temp = args.preset.and_then(|p| p.temperature);
    let preset_max_tok = args.preset.and_then(|p| p.max_response).map(|n| n as f64);

    let eff_vars = resolve_effective_toggle_vars(
        args.preset,
        Some(args.prompt_snap),
        Some(&cfg_snapshot.remote_toggle_values),
    );
    let guards_enabled = cfg_snapshot.direct_guards_enabled;
    let is_two_pass = guards_enabled
        && normalize_direct_pipeline_mode(&cfg_snapshot.direct_pipeline_mode) == "two_pass"
        && args.preset.is_some()
        && !is_ooc_mode_active_from_vars(&eff_vars);
    let is_korean_output = eff_vars
        .get("toggle_output_lang")
        .map(|s| s.trim())
        .unwrap_or("0")
        == "0";

    let mut outgoing_json: Vec<Value> = args.final_msgs.to_vec();

    if is_two_pass {
        let draft_profile = state
            .aux_profile()
            .await
            .unwrap_or_else(|| args.profile.clone());
        let terminal_tail = extract_terminal_scene_tail(args.history_messages, 2400);
        let is_rp_mode = resolve_effective_writing_rp_mode(
            args.preset,
            Some(args.prompt_snap),
            Some(&cfg_snapshot.remote_toggle_values),
        );
        let intimate_asset_mode = resolve_effective_intimate_asset_mode(
            args.preset,
            Some(args.prompt_snap),
            Some(&cfg_snapshot.remote_toggle_values),
        );
        let final_typed_pre_polish: Vec<PromptMessage> =
            args.final_msgs.iter().map(json_to_prompt_message).collect();
        let expect_status_data = has_active_status_data_contract(&final_typed_pre_polish);
        let draft_msgs = build_two_pass_draft_messages(&TwoPassDraftInput {
            built_messages: &final_typed_pre_polish,
            history_messages: args.history_messages,
            terminal_tail: &terminal_tail,
            user_text: args.user_text,
            char_name,
            persona_name,
            is_rp_mode,
            intimate_asset_mode,
            expect_status_data: Some(expect_status_data),
        });
        let draft_json: Vec<Value> = draft_msgs.iter().map(PromptMessage::to_json).collect();
        let draft_res = call_non_stream_cancellable(
            state,
            cancel_rx,
            &draft_profile,
            &draft_json,
            &LlmCallOptions {
                source: "direct_draft".into(),
                stream_progress: false,
                remote_prompt: false,
                preset_id: args
                    .preset
                    .map(|p| p.id.clone())
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| cfg_snapshot.direct_preset_id.clone()),
                preset_name: args.preset.map(|p| p.name.clone()).unwrap_or_default(),
                narrative_scope_key: narrative_scope_key.clone(),
                char_name: char_name.to_string(),
                preset_temperature: preset_temp,
                preset_max_tokens: Some(preset_max_tok.unwrap_or(4096.0).min(4096.0)),
                local_port: state.port,
                ..Default::default()
            },
            &lore_entries,
        )
        .await?;

        let mut eff_audit_user = args.user_text.trim().to_string();
        if eff_audit_user.is_empty() {
            if let Some(last_hist) = args.history_messages.last() {
                if last_hist.role == "user" {
                    eff_audit_user = last_hist.body_raw().trim().to_string();
                }
            }
        }
        let registered_assets = collect_registered_asset_names(args.snap_val);
        let mut audit = audit_draft_with_deterministic_guards(
            &draft_res.text,
            &DeterministicAuditOptions {
                prev_assistant_text: &terminal_tail,
                user_text: &eff_audit_user,
                persona_name,
                is_rp_mode: is_rp_mode == Some(true),
                is_novel_mode: is_rp_mode == Some(false),
                intimate_asset_mode,
                registered_assets: Some(&registered_assets),
            },
        );
        if is_leave_prose_polish_disabled(&final_typed_pre_polish) {
            audit.issues.retain(|i| {
                i.code != "crutch_adverb_overuse" && i.code != "diagnostic_formula_leak"
            });
            audit.ok = audit.issues.is_empty();
        }
        if !audit
            .issues
            .iter()
            .any(|i| i.code == "secret_knowledge_leak")
        {
            let prompt_secret_sources: Vec<&str> = final_typed_pre_polish
                .iter()
                .map(|m| m.content.as_str())
                .filter(|s| !s.is_empty())
                .collect();
            let visible_draft_for_secret = strip_aux_blocks_from_prose(&draft_res.text);
            if let Some(sec_issue) = audit_draft_secret_knowledge_leaks(
                &visible_draft_for_secret,
                &prompt_secret_sources,
                &eff_audit_user,
                persona_name,
            ) {
                audit.issues.push(sec_issue);
                audit.ok = false;
            }
        }
        let final_typed: Vec<PromptMessage> = outgoing_json
            .iter()
            .filter_map(|v| serde_json::from_value::<PromptMessage>(v.clone()).ok())
            .collect();
        let polished = append_two_pass_polish_directive(
            &final_typed,
            &draft_res.text,
            &terminal_tail,
            Some(&audit),
            Some(expect_status_data),
            is_korean_output,
            is_rp_mode,
        );
        outgoing_json = polished.iter().map(PromptMessage::to_json).collect();
    }

    let intercept_body = build_body_intercepter(state).await;

    let mut final_res = call_non_stream_cancellable(
        state,
        cancel_rx,
        args.profile,
        &outgoing_json,
        &LlmCallOptions {
            source: args.source.to_string(),
            stream_progress: true,
            remote_prompt: args.preset.is_some(),
            preset_id: args
                .preset
                .map(|p| p.id.clone())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| cfg_snapshot.direct_preset_id.clone()),
            preset_name: args.preset.map(|p| p.name.clone()).unwrap_or_default(),
            narrative_scope_key: narrative_scope_key.clone(),
            char_name: char_name.to_string(),
            preset_temperature: preset_temp,
            preset_max_tokens: preset_max_tok,
            local_port: state.port,
            intercept_body,
            ..Default::default()
        },
        &lore_entries,
    )
    .await?;

    let mut audit_user_final = args.user_text.trim().to_string();
    if audit_user_final.is_empty() {
        if let Some(last_hist) = args.history_messages.last() {
            if last_hist.role == "user" {
                audit_user_final = last_hist.body_raw().trim().to_string();
            }
        }
    }
    if guards_enabled && !final_res.text.is_empty() {
        final_res.text = sanitize_assistant_output_with_entities(
            &final_res.text,
            &audit_user_final,
            &[char_name, persona_name],
        );
    }

    if is_two_pass && is_korean_output && !final_res.text.is_empty() {
        let pass2_leaks = detect_foreign_language_leaks_in_korean_prose(
            &final_res.text,
            &audit_user_final,
            char_name,
            persona_name,
            &[],
        );
        if !pass2_leaks.all_leaks.is_empty() {
            let repair_msgs: Vec<Value> = build_two_pass_foreign_leak_repair_messages(
                &final_res.text,
                &pass2_leaks.all_leaks,
            )
            .iter()
            .map(PromptMessage::to_json)
            .collect();
            if let Ok(repair_res) = call_non_stream_cancellable(
                state,
                cancel_rx,
                args.profile,
                &repair_msgs,
                &LlmCallOptions {
                    source: "direct_lang_repair".into(),
                    stream_progress: false,
                    remote_prompt: false,
                    preset_id: args
                        .preset
                        .map(|p| p.id.clone())
                        .unwrap_or_else(|| cfg_snapshot.direct_preset_id.clone()),
                    preset_name: args.preset.map(|p| p.name.clone()).unwrap_or_default(),
                    narrative_scope_key,
                    char_name: char_name.to_string(),
                    force_temperature: Some(0.2),
                    preset_max_tokens: Some(preset_max_tok.unwrap_or(4096.0).max(4096.0)),
                    local_port: state.port,
                    ..Default::default()
                },
                &lore_entries,
            )
            .await
            {
                let orig = final_res.text.trim();
                let repaired = repair_res.text.trim();
                let orig_lower = orig.to_ascii_lowercase();
                let rep_lower = repaired.to_ascii_lowercase();
                let contains_araya = |s: &str| {
                    s.match_indices("<!--")
                        .any(|(idx, _)| s[idx + 4..].trim_start().starts_with("araya_pkt"))
                };
                let contains_img = |s: &str| {
                    s.match_indices("<img").any(|(idx, _)| {
                        s.as_bytes().get(idx + 4).is_none_or(|&b| {
                            b.is_ascii_whitespace() || matches!(b, b'>' | b'/' | b'=')
                        })
                    })
                };
                let preserves_hud =
                    !orig_lower.contains("<statusdata>") || rep_lower.contains("<statusdata>");
                let preserves_araya = !contains_araya(&orig_lower) || contains_araya(&rep_lower);
                let preserves_img = !contains_img(&orig_lower) || contains_img(&rep_lower);
                if repaired.chars().count() >= (orig.chars().count() * 7) / 10
                    && preserves_hud
                    && preserves_araya
                    && preserves_img
                {
                    let post_leaks = detect_foreign_language_leaks_in_korean_prose(
                        &repair_res.text,
                        &audit_user_final,
                        char_name,
                        persona_name,
                        &[],
                    );
                    if post_leaks.all_leaks.len() < pass2_leaks.all_leaks.len() {
                        return Ok(LlmCallResult {
                            text: sanitize_assistant_output_with_entities(
                                &repair_res.text,
                                &audit_user_final,
                                &[char_name, persona_name],
                            ),
                            ..final_res
                        });
                    }
                }
            } else if *cancel_rx.borrow() {
                return Err(DirectTurnError::Cancelled);
            }
        }
    }

    Ok(final_res)
}

async fn try_fetch_pc_turn_objects(
    state: &AppState,
    char_index: isize,
    chat_index: isize,
) -> (Option<Value>, Option<Value>, bool) {
    let (pc_conn, pc_seen) = {
        let rt = state.runtime.read().await;
        (rt.pc_connected, rt.pc_last_seen)
    };
    if !state.rpc.is_connected(pc_conn, pc_seen) {
        return (None, None, false);
    }
    let (char_res, chat_res) = tokio::join!(
        state.rpc.invoke(
            pc_conn,
            pc_seen,
            "db.getCharacter",
            vec![json!(char_index)],
            Duration::from_secs(15),
        ),
        state.rpc.invoke(
            pc_conn,
            pc_seen,
            "db.getChat",
            vec![json!(char_index), json!(chat_index)],
            Duration::from_secs(15),
        )
    );
    (
        char_res.ok().filter(Value::is_object),
        chat_res.ok().filter(Value::is_object),
        true,
    )
}

fn apply_local_toggles_from_snap(chat_obj_opt: &mut Option<Value>, snap_val: &Value) {
    let Some(chat_obj) = chat_obj_opt.as_mut().and_then(Value::as_object_mut) else {
        return;
    };
    if let Some(use_local) = snap_val
        .get("useLocallySetGlobalVariables")
        .and_then(Value::as_bool)
    {
        chat_obj.insert(
            "useLocallySetGlobalVariables".into(),
            Value::Bool(use_local),
        );
    }
    if chat_obj
        .get("useLocallySetGlobalVariables")
        .and_then(Value::as_bool)
        == Some(true)
    {
        if let Some(local_vals) = snap_val.get("localToggleValues").and_then(Value::as_object) {
            if !chat_obj
                .get("GLGlobalVariables")
                .is_some_and(Value::is_object)
            {
                chat_obj.insert("GLGlobalVariables".into(), serde_json::Map::new().into());
            }
            if let Some(gl) = chat_obj
                .get_mut("GLGlobalVariables")
                .and_then(Value::as_object_mut)
            {
                for (k, v) in local_vals {
                    gl.insert(k.clone(), v.clone());
                }
            }
        }
    }
}

fn json_to_prompt_message(v: &Value) -> PromptMessage {
    let role = v
        .get("role")
        .and_then(Value::as_str)
        .unwrap_or("user")
        .to_string();
    let content = v
        .get("content")
        .and_then(Value::as_str)
        .or_else(|| v.get("data").and_then(Value::as_str))
        .unwrap_or("")
        .to_string();
    let memo = v
        .get("memo")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let cache_point = v.get("_cachePoint").and_then(Value::as_bool);
    PromptMessage {
        role,
        content,
        memo,
        cache_point,
    }
}

async fn should_use_plugins(state: &AppState) -> bool {
    let (pc_conn, pc_seen) = {
        let rt = state.runtime.read().await;
        (rt.pc_connected, rt.pc_last_seen)
    };
    state.plugins.has_enabled_plugins().await || state.rpc.is_connected(pc_conn, pc_seen)
}

async fn build_body_intercepter(
    state: &AppState,
) -> Option<risumote_router::llm::BodyIntercepterFn> {
    let attach_body_hook = state.plugins.has_enabled_plugins().await
        && state
            .llm_hook_depth
            .load(std::sync::atomic::Ordering::SeqCst)
            == 0;
    if attach_body_hook {
        let p = state.plugins.clone();
        Some(Arc::new(move |body: Value, body_type: String| {
            let p_c = p.clone();
            Box::pin(async move { p_c.run_body_intercepters(body, &body_type).await })
        }))
    } else {
        None
    }
}

async fn prepare_prompt_messages_pre_plugin(
    state: &AppState,
    msgs: Vec<PromptMessage>,
    staged_user_chat_id: &str,
    user_text: &str,
    use_modules: bool,
    guards_enabled: bool,
) -> Vec<PromptMessage> {
    let mut pre_edit: Vec<PromptMessage> = Vec::new();
    let edited = if use_modules {
        pre_edit = msgs.clone();
        let raw_json: Vec<Value> = msgs.iter().map(PromptMessage::to_json).collect();
        let after_mod = state
            .modules
            .run_edit_phase("editRequest", Value::Array(raw_json), json!({}), false)
            .await;
        let next_msgs: Vec<PromptMessage> = after_mod
            .as_array()
            .map(|arr| arr.iter().map(json_to_prompt_message).collect())
            .unwrap_or_else(|| msgs.clone());
        if guards_enabled {
            restore_sliding_stripped_assistant_tags(&pre_edit, &next_msgs)
        } else {
            next_msgs
        }
    } else {
        msgs
    };
    if guards_enabled {
        normalize_post_chat_bot_injections(&edited, &pre_edit, staged_user_chat_id, user_text)
    } else {
        edited
    }
}

fn finalize_prompt_messages_post_plugin(
    raw_json: &[Value],
    guards_enabled: bool,
) -> Vec<PromptMessage> {
    let typed: Vec<PromptMessage> = raw_json.iter().map(json_to_prompt_message).collect();
    if !guards_enabled {
        return typed;
    }
    let pruned = prune_stale_araya_pending_hooks(&typed);
    let isolated = isolate_araya_scene_entities(&pruned);
    reconcile_leave_hayaku_footer_contract(&isolated)
}

#[allow(clippy::too_many_arguments)]
async fn build_final_direct_messages(
    state: &AppState,
    built_msgs: Vec<PromptMessage>,
    staged_user_chat_id: &str,
    user_text: &str,
    use_modules: bool,
    use_plugins: bool,
    guards_enabled: bool,
    profile: &ModelProfile,
) -> (Vec<PromptMessage>, Vec<Value>) {
    let pre_msgs = prepare_prompt_messages_pre_plugin(
        state,
        built_msgs,
        staged_user_chat_id,
        user_text,
        use_modules,
        guards_enabled,
    )
    .await;
    let mut plugin_json: Vec<Value> = pre_msgs.iter().map(PromptMessage::to_json).collect();
    if use_plugins {
        plugin_json = state.plugins.run_before_request(plugin_json, "model").await;
    }
    let post_msgs = finalize_prompt_messages_post_plugin(&plugin_json, guards_enabled);
    let post_json: Vec<Value> = post_msgs.iter().map(PromptMessage::to_json).collect();
    let final_json = apply_prompt_override(&post_json, profile);
    (post_msgs, final_json)
}

async fn run_direct_remote_chat(
    state: Arc<AppState>,
    run_id: String,
    mut cancel_rx: watch::Receiver<bool>,
    char_index: isize,
    chat_index: isize,
    mut user_text: String,
    mut snap_val: Value,
) {
    let use_plugins = should_use_plugins(&state).await;
    let res: Result<(), DirectTurnError> = async {
        let profile = state.active_profile().await.ok_or_else(|| {
            DirectTurnError::Msg("활성 모델 프로필이 설정되어 있지 않습니다.".into())
        })?;
        let cfg = state.config.read().await.clone();
        let preset = state
            .presets
            .read()
            .await
            .resolve_direct_preset(&cfg.direct_preset_id);
        let mut prompt_snap = parse_prompt_snapshot(&snap_val);
        let lore_key = get_lore_char_key_from_snap(Some(&prompt_snap));

        let (mut char_obj_opt, mut chat_obj_opt, _) =
            try_fetch_pc_turn_objects(&state, char_index, chat_index).await;
        apply_local_toggles_from_snap(&mut chat_obj_opt, &snap_val);

        let (persona_name, persona_prompt) = {
            let rt = state.runtime.read().await;
            module_persona_from_snap(&snap_val, Some(&rt.snapshot))
        };
        state
            .modules
            .prepare_turn(TurnPrepOptions {
                char_index,
                chat_index,
                char_obj: char_obj_opt.clone(),
                chat_obj: chat_obj_opt.clone(),
                modules_override: None,
                global_vars_override: None,
                persona_name,
                persona_prompt,
            })
            .await;
        if use_plugins {
            state.plugins.prepare_turn(char_index, chat_index).await;
            state
                .plugins
                .set_turn_objects(char_obj_opt.clone(), chat_obj_opt.clone())
                .await;
        }

        if !user_text.is_empty() {
            let edited = state
                .modules
                .run_edit_phase(
                    "editInput",
                    Value::String(user_text.clone()),
                    json!({}),
                    false,
                )
                .await;
            if let Some(s) = edited.as_str() {
                user_text = s.to_string();
            }
            if use_plugins && !user_text.is_empty() {
                user_text = state.plugins.run_edit_input(&user_text).await;
            }
        }

        let source_history = filter_ooc_turns_from_history(&select_source_history_for_turn(
            chat_obj_opt.as_ref(),
            Some(&prompt_snap),
            None,
        ));
        let history = select_cache_friendly_history(
            &source_history,
            &normalize_direct_history_mode(&cfg.direct_history_mode),
            30,
            10,
            100,
        );

        let staged_id = if user_text.is_empty() {
            String::new()
        } else {
            new_uuid_v4()
        };
        let mut staged_in_chat_obj = false;
        if !user_text.is_empty() {
            let (_, cur_chat) = state.modules.get_turn_objects();
            if let Some(mut c_obj) = cur_chat {
                if let Some(obj) = c_obj.as_object_mut() {
                    if !obj.get("message").is_some_and(Value::is_array) {
                        obj.insert("message".into(), Value::Array(Vec::new()));
                    }
                    if let Some(arr) = obj.get_mut("message").and_then(Value::as_array_mut) {
                        arr.push(json!({
                            "role": "user",
                            "data": user_text,
                            "chatId": staged_id,
                            "time": now_ms(),
                        }));
                        staged_in_chat_obj = true;
                    }
                }
                state.modules.sync_turn_objects(None, Some(c_obj));
            }
        }
        if use_plugins && !user_text.is_empty() {
            state.plugins.stage_user_turn_message(&user_text).await;
        }

        if !user_text.is_empty() {
            let _ = state.modules.run_trigger_mode("input", "", None).await;
        }
        let start_res = state.modules.run_trigger_mode("start", "", None).await;
        if start_res.stop_sending {
            if use_plugins {
                state.plugins.unstage_user_turn_message().await;
            }
            let (latest_char, mut latest_chat) = state.modules.get_turn_objects();
            if let Some(ref mut c_obj) = latest_chat {
                if staged_in_chat_obj {
                    if let Some(arr) = c_obj.get_mut("message").and_then(Value::as_array_mut) {
                        if arr
                            .last()
                            .and_then(|m| m.get("chatId"))
                            .and_then(Value::as_str)
                            == Some(staged_id.as_str())
                        {
                            arr.pop();
                        }
                    }
                }
                let (pc_conn, pc_seen) = {
                    let rt = state.runtime.read().await;
                    (rt.pc_connected, rt.pc_last_seen)
                };
                if state.rpc.is_connected(pc_conn, pc_seen) {
                    if let Ok(rpc_res) = state
                        .rpc
                        .invoke(
                            pc_conn,
                            pc_seen,
                            "db.setChat",
                            vec![json!(char_index), json!(chat_index), c_obj.clone()],
                            Duration::from_secs(20),
                        )
                        .await
                    {
                        let catalog_snap = state.runtime.read().await.catalog.clone();
                        state.chat_journal.write().await.record_commit(
                            char_index,
                            chat_index,
                            &catalog_snap,
                            Some(&snap_val),
                            latest_char.as_ref().or(char_obj_opt.as_ref()),
                            c_obj,
                            "direct_stop",
                            Some(&rpc_res),
                        );
                    }
                }
            }
            return Ok(());
        }

        let (m_char, m_chat) = state.modules.get_turn_objects();
        if let Some(ch) = m_char {
            char_obj_opt = Some(ch);
        }
        if let Some(chat) = m_chat {
            sync_snap_vars_from_chat_obj(&mut snap_val, &chat);
            prompt_snap = parse_prompt_snapshot(&snap_val);
            chat_obj_opt = Some(chat);
        }

        let room_meta = {
            let rt = state.runtime.read().await;
            state.ooc_store.read().await.resolve_room_meta(
                char_index,
                chat_index,
                &rt.catalog,
                Some(&snap_val),
                char_obj_opt.as_ref(),
                chat_obj_opt.as_ref(),
            )
        };
        let selected_ooc = state
            .ooc_store
            .read()
            .await
            .get_selected_entries(&room_meta.key);
        let manual_toggles = manual_toggles_from_config(&cfg.preset_toggles);
        let disabled_lore = cfg
            .disabled_lore_entries
            .get(&lore_key)
            .cloned()
            .unwrap_or_default();
        let enabled_mod = cfg
            .enabled_module_lore_entries
            .get(&lore_key)
            .cloned()
            .unwrap_or_default();
        let pinned_lore = cfg
            .pinned_lore_entries
            .get(&lore_key)
            .cloned()
            .unwrap_or_default();

        let built_msgs = build_direct_prompt_messages(&DirectPromptInput {
            preset: preset.as_ref(),
            snap: Some(&prompt_snap),
            history_messages: &history,
            user_text: &user_text,
            staged_user_chat_id: &staged_id,
            remote_toggle_values: Some(&cfg.remote_toggle_values),
            config_direct_preset_id: &cfg.direct_preset_id,
            config_preset_toggles: &manual_toggles,
            disabled_lore_uids: &disabled_lore,
            enabled_module_lore_uids: &enabled_mod,
            pinned_lore_uids: &pinned_lore,
            model_name: &profile.model,
            selected_ooc_entries: &selected_ooc,
            ooc_thread_entries: &[],
            disable_guards: !cfg.direct_guards_enabled,
        });

        let (post_msgs, final_json) = build_final_direct_messages(
            &state,
            built_msgs,
            &staged_id,
            &user_text,
            true,
            use_plugins,
            cfg.direct_guards_enabled,
            &profile,
        )
        .await;
        let inline_tags = infer_inline_story_tag_names_from_prompt(&post_msgs);

        let result = execute_direct_model_turn(
            &state,
            &mut cancel_rx,
            &DirectModelTurnArgs {
                profile: &profile,
                preset: preset.as_ref(),
                snap_val: &snap_val,
                prompt_snap: &prompt_snap,
                history_messages: &history,
                user_text: &user_text,
                final_msgs: &final_json,
                char_index,
                chat_index,
                source: "direct_chat",
            },
        )
        .await?;

        let raw_reply_text = if use_plugins {
            state.plugins.run_after_request(&result.text, "model").await
        } else {
            result.text
        };
        let edited_reply = state
            .modules
            .run_edit_phase(
                "editOutput",
                Value::String(raw_reply_text.clone()),
                json!({}),
                false,
            )
            .await
            .as_str()
            .map(str::to_string)
            .unwrap_or(raw_reply_text);
        let turn_char_name = prompt_snap
            .char_context
            .as_ref()
            .map(|c| c.name.as_str())
            .filter(|s| !s.is_empty())
            .unwrap_or(prompt_snap.char_name.as_str());
        let turn_persona_name = prompt_snap
            .char_context
            .as_ref()
            .map(|c| c.persona_name.as_str())
            .filter(|s| !s.is_empty())
            .unwrap_or("User");
        let mut final_reply = if cfg.direct_guards_enabled {
            let sanitized_reply = sanitize_assistant_output_with_entities(
                &edited_reply,
                &user_text,
                &[turn_char_name, turn_persona_name],
            );
            dedupe_trailing_status_lines_with_inline_tags(&sanitized_reply, &inline_tags)
        } else {
            edited_reply
        };
        if *cancel_rx.borrow() {
            return Err(DirectTurnError::Cancelled);
        }

        let (latest_char, latest_chat) = state.modules.get_turn_objects();
        if let Some(ch) = latest_char {
            char_obj_opt = Some(ch);
        }
        if let Some(chat) = latest_chat {
            chat_obj_opt = Some(chat);
        }

        let (pc_conn, pc_seen) = {
            let rt = state.runtime.read().await;
            (rt.pc_connected, rt.pc_last_seen)
        };
        let mut committed_via_rpc = false;
        let mut queued_commit_chat: Option<Value> = None;
        if let Some(mut c_obj) = chat_obj_opt {
            let mut msg_idx: Option<usize> = None;
            if let Some(obj) = c_obj.as_object_mut() {
                if !obj.get("message").is_some_and(Value::is_array) {
                    obj.insert("message".into(), Value::Array(Vec::new()));
                }
                if let Some(arr) = obj.get_mut("message").and_then(Value::as_array_mut) {
                    let ts = now_ms();
                    if !user_text.is_empty() && !staged_in_chat_obj {
                        arr.push(json!({
                            "role": "user",
                            "data": user_text,
                            "chatId": staged_id,
                            "time": ts,
                        }));
                    }
                    arr.push(json!({
                        "role": "char",
                        "data": final_reply,
                        "chatId": new_uuid_v4(),
                        "time": ts + 1,
                    }));
                    msg_idx = Some(arr.len() - 1);
                }
            }
            state
                .modules
                .sync_turn_objects(char_obj_opt.clone(), Some(c_obj));
            let _ = state.modules.run_trigger_mode("output", "", None).await;
            let (post_char, post_chat) = state.modules.get_turn_objects();
            if let Some(ch) = post_char {
                char_obj_opt = Some(ch);
            }
            if let Some(commit_chat) = post_chat {
                if let Some(idx) = msg_idx {
                    if let Some(mod_data) = commit_chat
                        .get("message")
                        .and_then(Value::as_array)
                        .and_then(|arr| arr.get(idx))
                        .and_then(|m| m.get("data"))
                        .and_then(Value::as_str)
                    {
                        final_reply = mod_data.to_string();
                    }
                }
                queued_commit_chat = Some(commit_chat.clone());
                if state.rpc.is_connected(pc_conn, pc_seen) {
                    if let Ok(rpc_res) = state
                        .rpc
                        .invoke(
                            pc_conn,
                            pc_seen,
                            "db.setChat",
                            vec![json!(char_index), json!(chat_index), commit_chat.clone()],
                            Duration::from_secs(20),
                        )
                        .await
                    {
                        committed_via_rpc = true;
                        state.plugins.invalidate_read_cache().await;
                        let catalog_snap = {
                            let rt = state.runtime.read().await;
                            rt.catalog.clone()
                        };
                        state.chat_journal.write().await.record_commit(
                            char_index,
                            chat_index,
                            &catalog_snap,
                            Some(&snap_val),
                            char_obj_opt.as_ref(),
                            &commit_chat,
                            "direct_chat",
                            Some(&rpc_res),
                        );
                    }
                }
                if use_plugins {
                    state
                        .plugins
                        .set_turn_objects(char_obj_opt.clone(), Some(commit_chat.clone()))
                        .await;
                    if let Some(idx) = msg_idx {
                        state
                            .plugins
                            .dispatch_chat_output(char_index, chat_index, idx as isize)
                            .await;
                    }
                }
            }
        }

        if !committed_via_rpc {
            if let Some(ref commit_chat) = queued_commit_chat {
                let catalog_snap = state.runtime.read().await.catalog.clone();
                let synthetic_res = json!({ "persistedToDisk": false });
                state.chat_journal.write().await.record_commit(
                    char_index,
                    chat_index,
                    &catalog_snap,
                    Some(&snap_val),
                    char_obj_opt.as_ref(),
                    commit_chat,
                    "direct_chat_queued",
                    Some(&synthetic_res),
                );
            }
            let mut appended = Vec::new();
            if !user_text.is_empty() {
                appended.push(json!({ "role": "user", "data": user_text, "chatId": staged_id }));
            }
            appended.push(json!({ "role": "char", "data": final_reply }));
            let mut rt = state.runtime.write().await;
            rt.queue_command(
                "append_messages",
                json!({
                    "charIndex": char_index,
                    "chatIndex": chat_index,
                    "messages": appended,
                }),
                false,
            );
        }

        Ok(())
    }
    .await;

    if use_plugins {
        state.plugins.end_turn(false).await;
    }
    state.modules.end_turn().await;
    if res.is_ok() {
        crate::module_routes::refresh_display_snapshot(&state).await;
    }
    finish_direct_run(&state, &run_id, "chat", res, None).await;
}

async fn run_direct_remote_reroll(
    state: Arc<AppState>,
    run_id: String,
    mut cancel_rx: watch::Receiver<bool>,
    char_index: isize,
    chat_index: isize,
    msg_index: isize,
    mut snap_val: Value,
) {
    let reroll_entry = json!({
        "charIndex": char_index,
        "chatIndex": chat_index,
        "msgIndex": msg_index,
        "mode": "direct",
        "startedAt": now_ms(),
    });
    {
        let mut rt = state.runtime.write().await;
        rt.active_reroll = Some(reroll_entry);
    }

    let use_plugins = {
        let (pc_conn, pc_seen) = {
            let rt = state.runtime.read().await;
            (rt.pc_connected, rt.pc_last_seen)
        };
        state.plugins.has_enabled_plugins().await || state.rpc.is_connected(pc_conn, pc_seen)
    };
    let res: Result<(), DirectTurnError> = async {
        let profile = state.active_profile().await.ok_or_else(|| {
            DirectTurnError::Msg("활성 모델 프로필이 설정되어 있지 않습니다.".into())
        })?;
        let cfg = state.config.read().await.clone();
        let preset = state
            .presets
            .read()
            .await
            .resolve_direct_preset(&cfg.direct_preset_id);
        let mut prompt_snap = parse_prompt_snapshot(&snap_val);
        let lore_key = get_lore_char_key_from_snap(Some(&prompt_snap));

        let (mut char_obj_opt, mut chat_obj_opt, _) =
            try_fetch_pc_turn_objects(&state, char_index, chat_index).await;
        apply_local_toggles_from_snap(&mut chat_obj_opt, &snap_val);

        let mut saved_reroll_tail: Option<Vec<Value>> = None;
        if msg_index >= 0 {
            if let Some(arr) = chat_obj_opt
                .as_mut()
                .and_then(|c| c.get_mut("message"))
                .and_then(Value::as_array_mut)
            {
                let m_u = msg_index as usize;
                if m_u < arr.len() {
                    saved_reroll_tail = Some(arr[m_u..].to_vec());
                    arr.truncate(m_u);
                }
            }
        }

        let (persona_name, persona_prompt) = {
            let rt = state.runtime.read().await;
            module_persona_from_snap(&snap_val, Some(&rt.snapshot))
        };
        state
            .modules
            .prepare_turn(TurnPrepOptions {
                char_index,
                chat_index,
                char_obj: char_obj_opt.clone(),
                chat_obj: chat_obj_opt.clone(),
                modules_override: None,
                global_vars_override: None,
                persona_name,
                persona_prompt,
            })
            .await;
        if use_plugins {
            state.plugins.prepare_turn(char_index, chat_index).await;
            state
                .plugins
                .set_turn_objects(char_obj_opt.clone(), chat_obj_opt.clone())
                .await;
        }

        let (m_char, m_chat) = state.modules.get_turn_objects();
        if let Some(ch) = m_char {
            char_obj_opt = Some(ch);
        }
        if let Some(chat) = m_chat {
            sync_snap_vars_from_chat_obj(&mut snap_val, &chat);
            prompt_snap = parse_prompt_snapshot(&snap_val);
            chat_obj_opt = Some(chat);
        }

        let before_idx = if msg_index >= 0 {
            Some(msg_index as usize)
        } else {
            None
        };
        let source_prior = filter_ooc_turns_from_history(&select_source_history_for_turn(
            chat_obj_opt.as_ref(),
            Some(&prompt_snap),
            before_idx,
        ));
        let prior = select_cache_friendly_history(
            &source_prior,
            &normalize_direct_history_mode(&cfg.direct_history_mode),
            30,
            10,
            100,
        );

        let room_meta = {
            let rt = state.runtime.read().await;
            state.ooc_store.read().await.resolve_room_meta(
                char_index,
                chat_index,
                &rt.catalog,
                Some(&snap_val),
                char_obj_opt.as_ref(),
                chat_obj_opt.as_ref(),
            )
        };
        let selected_ooc = state
            .ooc_store
            .read()
            .await
            .get_selected_entries(&room_meta.key);
        let manual_toggles = manual_toggles_from_config(&cfg.preset_toggles);
        let disabled_lore = cfg
            .disabled_lore_entries
            .get(&lore_key)
            .cloned()
            .unwrap_or_default();
        let enabled_mod = cfg
            .enabled_module_lore_entries
            .get(&lore_key)
            .cloned()
            .unwrap_or_default();
        let pinned_lore = cfg
            .pinned_lore_entries
            .get(&lore_key)
            .cloned()
            .unwrap_or_default();

        let built_msgs = build_direct_prompt_messages(&DirectPromptInput {
            preset: preset.as_ref(),
            snap: Some(&prompt_snap),
            history_messages: &prior,
            user_text: "",
            staged_user_chat_id: "",
            remote_toggle_values: Some(&cfg.remote_toggle_values),
            config_direct_preset_id: &cfg.direct_preset_id,
            config_preset_toggles: &manual_toggles,
            disabled_lore_uids: &disabled_lore,
            enabled_module_lore_uids: &enabled_mod,
            pinned_lore_uids: &pinned_lore,
            model_name: &profile.model,
            selected_ooc_entries: &selected_ooc,
            ooc_thread_entries: &[],
            disable_guards: !cfg.direct_guards_enabled,
        });

        let (post_msgs, final_json) = build_final_direct_messages(
            &state,
            built_msgs,
            "",
            "",
            true,
            use_plugins,
            cfg.direct_guards_enabled,
            &profile,
        )
        .await;
        let inline_tags = infer_inline_story_tag_names_from_prompt(&post_msgs);

        let result = execute_direct_model_turn(
            &state,
            &mut cancel_rx,
            &DirectModelTurnArgs {
                profile: &profile,
                preset: preset.as_ref(),
                snap_val: &snap_val,
                prompt_snap: &prompt_snap,
                history_messages: &prior,
                user_text: "",
                final_msgs: &final_json,
                char_index,
                chat_index,
                source: "direct_reroll",
            },
        )
        .await?;

        let raw_reply_text = if use_plugins {
            state.plugins.run_after_request(&result.text, "model").await
        } else {
            result.text
        };
        let edited_reply = state
            .modules
            .run_edit_phase(
                "editOutput",
                Value::String(raw_reply_text.clone()),
                json!({}),
                false,
            )
            .await
            .as_str()
            .map(str::to_string)
            .unwrap_or(raw_reply_text);
        let reroll_user_text = prior
            .last()
            .filter(|m| m.role == "user")
            .map(|m| m.body_raw())
            .unwrap_or("");
        let reroll_char_name = prompt_snap
            .char_context
            .as_ref()
            .map(|c| c.name.as_str())
            .filter(|s| !s.is_empty())
            .unwrap_or(prompt_snap.char_name.as_str());
        let reroll_persona_name = prompt_snap
            .char_context
            .as_ref()
            .map(|c| c.persona_name.as_str())
            .filter(|s| !s.is_empty())
            .unwrap_or("User");
        let mut final_reply = if cfg.direct_guards_enabled {
            let sanitized_reply = sanitize_assistant_output_with_entities(
                &edited_reply,
                reroll_user_text,
                &[reroll_char_name, reroll_persona_name],
            );
            dedupe_trailing_status_lines_with_inline_tags(&sanitized_reply, &inline_tags)
        } else {
            edited_reply
        };
        if *cancel_rx.borrow() {
            return Err(DirectTurnError::Cancelled);
        }

        let (latest_char, latest_chat) = state.modules.get_turn_objects();
        if let Some(ch) = latest_char {
            char_obj_opt = Some(ch);
        }
        if let Some(chat) = latest_chat {
            chat_obj_opt = Some(chat);
        }

        let (pc_conn, pc_seen) = {
            let rt = state.runtime.read().await;
            (rt.pc_connected, rt.pc_last_seen)
        };
        let mut committed_via_rpc = false;
        let mut queued_commit_chat: Option<Value> = None;
        if let Some(mut c_obj) = chat_obj_opt {
            let mut updated = false;
            if let Some(mut tail) = saved_reroll_tail.take() {
                if let Some(first_obj) = tail.first_mut().and_then(Value::as_object_mut) {
                    first_obj.insert("data".into(), Value::String(final_reply.clone()));
                    if !first_obj
                        .get("chatId")
                        .and_then(Value::as_str)
                        .is_some_and(|s| !s.is_empty())
                    {
                        first_obj.insert("chatId".into(), Value::String(new_uuid_v4()));
                    }
                }
                if let Some(arr) = c_obj.get_mut("message").and_then(Value::as_array_mut) {
                    if msg_index >= 0 && (msg_index as usize) <= arr.len() {
                        arr.truncate(msg_index as usize);
                        arr.extend(tail);
                        updated = true;
                    }
                }
            } else if let Some(arr) = c_obj.get_mut("message").and_then(Value::as_array_mut) {
                if msg_index >= 0 && (msg_index as usize) < arr.len() {
                    if let Some(msg_obj) = arr[msg_index as usize].as_object_mut() {
                        msg_obj.insert("data".into(), Value::String(final_reply.clone()));
                        if !msg_obj
                            .get("chatId")
                            .and_then(Value::as_str)
                            .is_some_and(|s| !s.is_empty())
                        {
                            msg_obj.insert("chatId".into(), Value::String(new_uuid_v4()));
                        }
                        updated = true;
                    }
                }
            }
            if updated {
                state
                    .modules
                    .sync_turn_objects(char_obj_opt.clone(), Some(c_obj));
                let _ = state.modules.run_trigger_mode("output", "", None).await;
                let (post_char, post_chat) = state.modules.get_turn_objects();
                if let Some(ch) = post_char {
                    char_obj_opt = Some(ch);
                }
                if let Some(commit_chat) = post_chat {
                    if msg_index >= 0 {
                        if let Some(mod_data) = commit_chat
                            .get("message")
                            .and_then(Value::as_array)
                            .and_then(|arr| arr.get(msg_index as usize))
                            .and_then(|m| m.get("data"))
                            .and_then(Value::as_str)
                        {
                            final_reply = mod_data.to_string();
                        }
                    }
                    queued_commit_chat = Some(commit_chat.clone());
                    if state.rpc.is_connected(pc_conn, pc_seen) {
                        if let Ok(rpc_res) = state
                            .rpc
                            .invoke(
                                pc_conn,
                                pc_seen,
                                "db.setChat",
                                vec![json!(char_index), json!(chat_index), commit_chat.clone()],
                                Duration::from_secs(20),
                            )
                            .await
                        {
                            committed_via_rpc = true;
                            state.plugins.invalidate_read_cache().await;
                            let catalog_snap = {
                                let rt = state.runtime.read().await;
                                rt.catalog.clone()
                            };
                            state.chat_journal.write().await.record_commit(
                                char_index,
                                chat_index,
                                &catalog_snap,
                                Some(&snap_val),
                                char_obj_opt.as_ref(),
                                &commit_chat,
                                "direct_reroll",
                                Some(&rpc_res),
                            );
                        }
                    }
                    if use_plugins {
                        state
                            .plugins
                            .set_turn_objects(char_obj_opt.clone(), Some(commit_chat.clone()))
                            .await;
                        state
                            .plugins
                            .dispatch_chat_output(char_index, chat_index, msg_index)
                            .await;
                    }
                }
            }
        }

        if !committed_via_rpc {
            if let Some(ref commit_chat) = queued_commit_chat {
                let catalog_snap = state.runtime.read().await.catalog.clone();
                let synthetic_res = json!({ "persistedToDisk": false });
                state.chat_journal.write().await.record_commit(
                    char_index,
                    chat_index,
                    &catalog_snap,
                    Some(&snap_val),
                    char_obj_opt.as_ref(),
                    commit_chat,
                    "direct_reroll_queued",
                    Some(&synthetic_res),
                );
            }
            let mut rt = state.runtime.write().await;
            rt.queue_command(
                "replace_message_with_swipe",
                json!({
                    "charIndex": char_index,
                    "chatIndex": chat_index,
                    "msgIndex": msg_index,
                    "newData": final_reply,
                }),
                false,
            );
        }

        Ok(())
    }
    .await;

    if use_plugins {
        state.plugins.end_turn(false).await;
    }
    state.modules.end_turn().await;
    if res.is_ok() {
        crate::module_routes::refresh_display_snapshot(&state).await;
    }
    finish_direct_run(
        &state,
        &run_id,
        "reroll",
        res,
        Some((char_index, chat_index)),
    )
    .await;
}

struct DirectOocTurnArgs {
    run_id: String,
    cancel_rx: watch::Receiver<bool>,
    char_index: isize,
    chat_index: isize,
    question: String,
    persona_mode: String,
    source: String,
    snap_val: Value,
}

async fn run_direct_ooc_turn(
    state: Arc<AppState>,
    args: DirectOocTurnArgs,
) -> Result<Value, DirectTurnError> {
    let DirectOocTurnArgs {
        run_id,
        mut cancel_rx,
        char_index,
        chat_index,
        question,
        persona_mode,
        source,
        snap_val,
    } = args;
    let (use_plugins, res): (bool, Result<Value, DirectTurnError>) = {
        let up = should_use_plugins(&state).await;
        let out =
            async {
                let profile = state.active_profile().await.ok_or_else(|| {
                    DirectTurnError::Msg(
                "OOC 질문을 실행하려면 [모델/번역] 탭에서 활성 모델 프로필을 먼저 설정해야 합니다."
                    .into(),
            )
                })?;
                let clean_q = question.trim();
                if clean_q.is_empty() {
                    return Err(DirectTurnError::Msg(
                        "OOC 질문 내용을 입력해 주세요.".into(),
                    ));
                }

                let cfg = state.config.read().await.clone();
                let active_preset = state
                    .presets
                    .read()
                    .await
                    .resolve_direct_preset(&cfg.direct_preset_id);
                let use_native_ooc = active_preset
                    .as_ref()
                    .is_some_and(preset_supports_native_ooc_toggle);
                let persona_code = if persona_mode == "2" { "2" } else { "1" };

                let mut ooc_snap_val = snap_val.clone();
                if let Some(obj) = ooc_snap_val.as_object_mut() {
                    for k in ["globalToggleValues", "localToggleValues"] {
                        let mut map = obj
                            .get(k)
                            .and_then(Value::as_object)
                            .cloned()
                            .unwrap_or_default();
                        map.insert(
                            "toggle_ooc_mode".into(),
                            Value::String(persona_code.to_string()),
                        );
                        obj.insert(k.into(), Value::Object(map));
                    }
                }
                let ooc_snap = parse_prompt_snapshot(&ooc_snap_val);
                let lore_key = get_lore_char_key_from_snap(Some(&ooc_snap));

                let (char_obj_opt, chat_obj_opt, _) =
                    try_fetch_pc_turn_objects(&state, char_index, chat_index).await;

                let use_plugins = up;
                if use_plugins {
                    let mut ooc_chat_obj = chat_obj_opt
                        .clone()
                        .unwrap_or_else(|| json!({ "message": [], "scriptstate": {} }));
                    if let Some(chat_map) = ooc_chat_obj.as_object_mut() {
                        if !chat_map.get("scriptstate").is_some_and(Value::is_object) {
                            chat_map.insert("scriptstate".into(), json!({}));
                        }
                        if let Some(ss) = chat_map
                            .get_mut("scriptstate")
                            .and_then(Value::as_object_mut)
                        {
                            ss.insert(
                                "$toggle_ooc_mode".into(),
                                Value::String(persona_code.to_string()),
                            );
                        }
                    }
                    state.plugins.prepare_turn(char_index, chat_index).await;
                    state
                        .plugins
                        .set_turn_objects(char_obj_opt.clone(), Some(ooc_chat_obj))
                        .await;
                }

                let source_history = filter_ooc_turns_from_history(
                    &select_source_history_for_turn(chat_obj_opt.as_ref(), Some(&ooc_snap), None),
                );
                let history = select_cache_friendly_history(
                    &source_history,
                    &normalize_direct_history_mode(&cfg.direct_history_mode),
                    30,
                    10,
                    100,
                );

                let room_meta = {
                    let rt = state.runtime.read().await;
                    state.ooc_store.read().await.resolve_room_meta(
                        char_index,
                        chat_index,
                        &rt.catalog,
                        Some(&snap_val),
                        char_obj_opt.as_ref(),
                        chat_obj_opt.as_ref(),
                    )
                };
                let ooc_thread_entries: Vec<OocThreadEntry> = state
                    .ooc_store
                    .read()
                    .await
                    .get_room_entries(&room_meta.key)
                    .into_iter()
                    .map(|e| e.to_prompt_entry())
                    .collect();

                let mut eff_remote_toggles = cfg.remote_toggle_values.clone();
                eff_remote_toggles.insert("toggle_ooc_mode".into(), persona_code.to_string());
                let output_lang = eff_remote_toggles
                    .get("toggle_output_lang")
                    .cloned()
                    .unwrap_or_else(|| "0".to_string());
                let manual_toggles = manual_toggles_from_config(&cfg.preset_toggles);
                let disabled_lore = cfg
                    .disabled_lore_entries
                    .get(&lore_key)
                    .cloned()
                    .unwrap_or_default();
                let enabled_mod = cfg
                    .enabled_module_lore_entries
                    .get(&lore_key)
                    .cloned()
                    .unwrap_or_default();
                let pinned_lore = cfg
                    .pinned_lore_entries
                    .get(&lore_key)
                    .cloned()
                    .unwrap_or_default();

                let built_msgs = if use_native_ooc {
                    build_direct_prompt_messages(&DirectPromptInput {
                        preset: active_preset.as_ref(),
                        snap: Some(&ooc_snap),
                        history_messages: &history,
                        user_text: clean_q,
                        staged_user_chat_id: "",
                        remote_toggle_values: Some(&eff_remote_toggles),
                        config_direct_preset_id: &cfg.direct_preset_id,
                        config_preset_toggles: &manual_toggles,
                        disabled_lore_uids: &disabled_lore,
                        enabled_module_lore_uids: &enabled_mod,
                        pinned_lore_uids: &pinned_lore,
                        model_name: &profile.model,
                        selected_ooc_entries: &[],
                        ooc_thread_entries: &ooc_thread_entries,
                        disable_guards: !cfg.direct_guards_enabled,
                    })
                } else {
                    build_standalone_ooc_prompt_messages(&StandaloneOocInput {
                        snap: Some(&ooc_snap),
                        history_messages: &history,
                        user_text: clean_q,
                        persona_mode: persona_code,
                        output_lang: &output_lang,
                        config_direct_preset_id: &cfg.direct_preset_id,
                        config_preset_toggles: &manual_toggles,
                        disabled_lore_uids: &disabled_lore,
                        enabled_module_lore_uids: &enabled_mod,
                        pinned_lore_uids: &pinned_lore,
                        ooc_thread_entries: &ooc_thread_entries,
                    })
                };

                let (_msgs, final_json) = build_final_direct_messages(
                    &state,
                    built_msgs,
                    "",
                    clean_q,
                    false,
                    use_plugins,
                    cfg.direct_guards_enabled,
                    &profile,
                )
                .await;
                let intercept_body = build_body_intercepter(&state).await;
                let lore_entries = state.current_lore_entries().await;
                let char_name = if !ooc_snap.char_name.is_empty() {
                    ooc_snap.char_name.clone()
                } else {
                    ooc_snap
                        .char_context
                        .as_ref()
                        .map(|c| c.name.clone())
                        .unwrap_or_default()
                };
                let result = call_non_stream_cancellable(
                    &state,
                    &mut cancel_rx,
                    &profile,
                    &final_json,
                    &LlmCallOptions {
                        source: "direct_ooc".into(),
                        stream_progress: true,
                        remote_prompt: false,
                        preset_id: if use_native_ooc {
                            active_preset
                                .as_ref()
                                .map(|p| p.id.clone())
                                .unwrap_or_else(|| cfg.direct_preset_id.clone())
                        } else {
                            "standalone:ooc".into()
                        },
                        preset_name: if use_native_ooc {
                            active_preset
                                .as_ref()
                                .map(|p| p.name.clone())
                                .unwrap_or_default()
                        } else {
                            "RisuMote Standalone OOC".into()
                        },
                        narrative_scope_key: format!("{char_index}:{chat_index}:ooc"),
                        char_name,
                        preset_temperature: active_preset.as_ref().and_then(|p| p.temperature),
                        preset_max_tokens: active_preset
                            .as_ref()
                            .and_then(|p| p.max_response)
                            .map(|n| n as f64),
                        local_port: state.port,
                        intercept_body,
                        ..Default::default()
                    },
                    &lore_entries,
                )
                .await?;

                let answer_text = extract_ooc_inner_text(&result.text);
                if answer_text.is_empty() {
                    return Err(DirectTurnError::Msg(
                        "OOC 응답 본문이 비어 있습니다.".into(),
                    ));
                }

                let (entry, entries, active_count) = {
                    let mut store = state.ooc_store.write().await;
                    let auto_title = build_ooc_auto_title(clean_q, &answer_text);
                    let entry = store.add_entry(
                        &room_meta,
                        NewOocEntry {
                            title: &auto_title,
                            question: clean_q,
                            answer: &answer_text,
                            persona_mode: persona_code,
                            include_in_context: false,
                            source: &source,
                        },
                    );
                    let entries = store.get_room_entries(&room_meta.key);
                    let active_count = entries.iter().filter(|e| e.include_in_context).count();
                    (entry, entries, active_count)
                };
                {
                    let mut rt = state.runtime.write().await;
                    rt.last_ooc_event = Some(json!({
                        "id": new_uuid_v4(),
                        "roomKey": room_meta.key,
                        "entryId": entry.id,
                        "source": source,
                        "at": now_ms(),
                    }));
                }

                Ok(json!({
                    "ok": true,
                    "roomKey": room_meta.key,
                    "entry": entry,
                    "entries": entries,
                    "activeCount": active_count,
                }))
            }
            .await;
        (up, out)
    };

    if use_plugins {
        state.plugins.end_turn(false).await;
    }

    finish_direct_run(
        &state,
        &run_id,
        "ooc",
        res.as_ref().map(|_| ()).map_err(|e| match e {
            DirectTurnError::Cancelled => DirectTurnError::Cancelled,
            DirectTurnError::Msg(s) => DirectTurnError::Msg(s.clone()),
        }),
        None,
    )
    .await;

    res
}

struct DirectRunCleanupGuard {
    state: Arc<AppState>,
    run_id: String,
    kind: String,
    reroll_indices: Option<(isize, isize)>,
    disarmed: bool,
}

impl DirectRunCleanupGuard {
    fn disarm(mut self) {
        self.disarmed = true;
    }
}

impl Drop for DirectRunCleanupGuard {
    fn drop(&mut self) {
        if self.disarmed {
            return;
        }
        let state = Arc::clone(&self.state);
        let run_id = self.run_id.clone();
        let kind = self.kind.clone();
        let reroll_indices = self.reroll_indices;
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            handle.spawn(async move {
                finish_direct_run(
                    &state,
                    &run_id,
                    &kind,
                    Err(DirectTurnError::Msg(
                        "요청이 중단되었거나 예기치 않게 종료되었습니다.".into(),
                    )),
                    reroll_indices,
                )
                .await;
            });
        }
    }
}

async fn try_start_direct_run(
    state: &Arc<AppState>,
    kind: &str,
    reroll_indices: Option<(isize, isize)>,
) -> Option<(String, watch::Receiver<bool>, DirectRunCleanupGuard)> {
    let run_id = new_uuid_v4();
    let (cancel_tx, cancel_rx) = watch::channel(false);
    let handle = DirectRunHandle {
        id: run_id.clone(),
        kind: kind.to_string(),
        started_at: now_ms(),
        cancel_tx,
        cancel_rx: cancel_rx.clone(),
    };
    {
        let mut dr = state.direct_run.write().await;
        let mut rt = state.runtime.write().await;
        if rt.direct_generating || dr.is_some() {
            return None;
        }
        *dr = Some(handle);
        rt.direct_generating = true;
    }
    let guard = DirectRunCleanupGuard {
        state: Arc::clone(state),
        run_id: run_id.clone(),
        kind: kind.to_string(),
        reroll_indices,
        disarmed: false,
    };
    Some((run_id, cancel_rx, guard))
}

async fn finish_direct_run(
    state: &AppState,
    run_id: &str,
    kind: &str,
    outcome_res: Result<(), DirectTurnError>,
    reroll_indices: Option<(isize, isize)>,
) {
    let outcome = match &outcome_res {
        Ok(()) => "done",
        Err(DirectTurnError::Cancelled) => "cancelled",
        Err(DirectTurnError::Msg(_)) => "error",
    };
    {
        let mut dr = state.direct_run.write().await;
        if dr.as_ref().is_some_and(|h| h.id == run_id) {
            *dr = None;
        }
    }
    {
        let mut rt = state.runtime.write().await;
        rt.direct_generating = false;
        let now = now_ms();
        rt.last_direct_run = Some(json!({
            "id": run_id,
            "kind": kind,
            "outcome": outcome,
            "at": now,
        }));
        if let Err(DirectTurnError::Msg(ref msg)) = outcome_res {
            rt.last_direct_error = Some(json!({ "message": msg, "at": now }));
        }
        if let Some((ci, chi)) = reroll_indices {
            if rt
                .active_reroll
                .as_ref()
                .and_then(|v| v.get("mode"))
                .and_then(Value::as_str)
                == Some("direct")
            {
                rt.active_reroll = None;
            }
            rt.last_completed_reroll = Some(json!({
                "charIndex": ci,
                "chatIndex": chi,
                "at": now,
            }));
        }
    }
    state.direct_run_done.notify_waiters();
}

// ======================= Preset Endpoints =======================

pub async fn get_presets_leave(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    peer: PeerIp,
) -> Response {
    if let Err(resp) = require_auth(&state, &headers, peer) {
        return resp;
    }
    let leave = state.presets.read().await.load_bundled_leave_preset();
    let Some(p) = leave else {
        return json_response(
            StatusCode::NOT_FOUND,
            json!({ "error": "내장 Leave 프리셋 파일이 없습니다." }),
            &headers,
        );
    };
    json_response(
        StatusCode::OK,
        json!({
            "ok": true,
            "id": p.preset.id,
            "name": p.preset.name,
            "filename": p.filename,
            "toggleSyntax": p.preset.toggle_syntax,
            "defaultVariables": p.preset.default_variables,
            "hasGuide": p.has_guide,
        }),
        &headers,
    )
}

pub async fn get_presets_leave_download(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    peer: PeerIp,
) -> Response {
    if let Err(resp) = require_auth(&state, &headers, peer) {
        return resp;
    }
    let leave = state.presets.read().await.load_bundled_leave_preset();
    let Some(p) = leave else {
        return json_response(
            StatusCode::NOT_FOUND,
            json!({ "error": "내장 Leave 프리셋 파일이 없습니다." }),
            &headers,
        );
    };
    let mut out_headers = HeaderMap::new();
    apply_cors(&headers, &mut out_headers);
    out_headers.insert(
        header::CONTENT_TYPE,
        "application/octet-stream".parse().unwrap(),
    );
    out_headers.insert(
        header::CONTENT_DISPOSITION,
        "attachment; filename=\"Leave_RisuAI_Preset.risup\""
            .parse()
            .unwrap(),
    );
    (StatusCode::OK, out_headers, p.raw_risup).into_response()
}

pub async fn get_presets_leave_guide(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    peer: PeerIp,
) -> Response {
    if let Err(resp) = require_auth(&state, &headers, peer) {
        return resp;
    }
    let leave = state.presets.read().await.load_bundled_leave_preset();
    let Some(p) = leave.filter(|x| x.has_guide) else {
        return json_response(
            StatusCode::NOT_FOUND,
            json!({ "error": "내장 Leave 가이드 HTML이 없습니다." }),
            &headers,
        );
    };
    let Ok(bytes) = fs::read(&p.html_path) else {
        return json_response(
            StatusCode::NOT_FOUND,
            json!({ "error": "내장 Leave 가이드 HTML이 없습니다." }),
            &headers,
        );
    };
    let mut out_headers = HeaderMap::new();
    apply_cors(&headers, &mut out_headers);
    out_headers.insert(
        header::CONTENT_TYPE,
        "text/html; charset=utf-8".parse().unwrap(),
    );
    (StatusCode::OK, out_headers, bytes).into_response()
}

pub async fn get_presets_direct(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    peer: PeerIp,
) -> Response {
    if let Err(resp) = require_auth(&state, &headers, peer) {
        return resp;
    }
    let direct_preset_id = {
        let cfg = state.config.read().await;
        if cfg.direct_preset_id.is_empty() {
            "bundled:leave".to_string()
        } else {
            cfg.direct_preset_id.clone()
        }
    };
    let presets = state.presets.read().await.list_direct_presets();
    json_response(
        StatusCode::OK,
        json!({
            "ok": true,
            "directPresetId": direct_preset_id,
            "presets": presets,
        }),
        &headers,
    )
}

pub async fn post_presets_direct(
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
        Err(resp) => return resp,
    };
    let next_id = body
        .get("directPresetId")
        .and_then(Value::as_str)
        .unwrap_or("off")
        .trim()
        .to_string();
    let presets = state.presets.read().await;
    let available = presets.list_direct_presets();
    if !available
        .iter()
        .any(|p| p.get("id").and_then(Value::as_str) == Some(next_id.as_str()))
    {
        return json_response(
            StatusCode::NOT_FOUND,
            json!({ "error": "선택한 프리셋을 찾을 수 없습니다." }),
            &headers,
        );
    }
    let client_cfg = {
        let mut cfg = state.config.write().await;
        cfg.direct_preset_id = next_id;
        presets.sync_direct_preset_toggles(&mut cfg);
        state.sanitize_full_config_with_presets(&cfg, &presets)
    };
    drop(presets);
    state.persist_config().await;
    json_response(StatusCode::OK, client_cfg, &headers)
}

pub async fn post_presets_custom(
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
        Err(resp) => return resp,
    };
    let filename = body.get("filename").and_then(Value::as_str).unwrap_or("");
    let data_base64 = body.get("dataBase64").and_then(Value::as_str).unwrap_or("");
    let json_obj = body.get("jsonObject");
    let reg_toggle = body.get("registerToggle").and_then(Value::as_bool) != Some(false);

    let (full_id, summary) = {
        let mut presets = state.presets.write().await;
        match presets.add_custom_preset_from_payload(filename, data_base64, json_obj, reg_toggle) {
            Ok(v) => v,
            Err(msg) => {
                return json_response(StatusCode::BAD_REQUEST, json!({ "error": msg }), &headers);
            }
        }
    };
    let client_cfg = {
        let presets = state.presets.read().await;
        let mut cfg = state.config.write().await;
        cfg.direct_preset_id = full_id;
        presets.sync_direct_preset_toggles(&mut cfg);
        state.sanitize_full_config_with_presets(&cfg, &presets)
    };
    state.persist_config().await;
    json_response(
        StatusCode::OK,
        json!({
            "ok": true,
            "preset": summary,
            "config": client_cfg,
        }),
        &headers,
    )
}

pub async fn delete_presets_custom(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    peer: PeerIp,
    AxumPath(raw_id): AxumPath<String>,
) -> Response {
    if let Err(resp) = require_auth(&state, &headers, peer) {
        return resp;
    }
    let deleted_cid = {
        let mut presets = state.presets.write().await;
        presets.delete_custom_preset(&raw_id)
    };
    let Some(cid) = deleted_cid else {
        return json_response(
            StatusCode::NOT_FOUND,
            json!({ "error": "커스텀 프리셋을 찾을 수 없습니다." }),
            &headers,
        );
    };
    let pt_id = format!("pt-{cid}");
    let custom_full_id = format!("custom:{cid}");
    let client_cfg = {
        let presets = state.presets.read().await;
        let mut cfg = state.config.write().await;
        cfg.preset_toggles
            .retain(|pt| pt.get("id").and_then(Value::as_str) != Some(pt_id.as_str()));
        if cfg.direct_preset_id == custom_full_id {
            cfg.direct_preset_id = if presets.load_bundled_leave_preset().is_some() {
                "bundled:leave".to_string()
            } else {
                "off".to_string()
            };
        }
        presets.sync_direct_preset_toggles(&mut cfg);
        state.sanitize_full_config_with_presets(&cfg, &presets)
    };
    state.persist_config().await;
    json_response(
        StatusCode::OK,
        json!({ "ok": true, "config": client_cfg }),
        &headers,
    )
}

// ======================= Lorebook Endpoints =======================

pub async fn get_lorebook(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    peer: PeerIp,
) -> Response {
    if let Err(resp) = require_auth(&state, &headers, peer) {
        return resp;
    }
    let snap_val = { state.runtime.read().await.snapshot.clone() };
    let snap_typed = parse_prompt_snapshot(&snap_val);
    let char_key = get_lore_char_key_from_snap(Some(&snap_typed));
    let raw_entries = snap_val
        .get("charContext")
        .and_then(|c| c.get("loreEntries"))
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();

    let mut entries = Vec::with_capacity(raw_entries.len());
    for (idx, e) in raw_entries.iter().enumerate() {
        let typed: LoreEntry = serde_json::from_value(e.clone()).unwrap_or_default();
        let dec: LoreDecorators = parse_lore_decorators(&typed.content);
        let mut dec_tags = Vec::new();
        if dec.pos == "depth" {
            dec_tags.push(format!("@@depth {}", dec.depth));
        } else if dec.pos == "reverse_depth" {
            dec_tags.push(format!("@@reverse_depth {}", dec.depth));
        } else if !dec.pos.is_empty() {
            dec_tags.push(format!("@@position {}", dec.pos));
        }
        if !dec.role.is_empty() && dec.role != "system" {
            dec_tags.push(format!("@@role {}", dec.role));
        }
        let uid = if typed.uid.is_empty() {
            format!("idx:{idx}")
        } else {
            typed.uid.clone()
        };
        let is_module = is_module_lore_entry(&typed);
        let source_name = e
            .get("sourceName")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let char_len = dec.content.encode_utf16().count();
        let content_disp = if dec.content.is_empty() {
            typed.content
        } else {
            dec.content
        };
        entries.push(json!({
            "uid": uid,
            "source": if typed.source.is_empty() { "char" } else { typed.source.as_str() },
            "isModule": is_module,
            "sourceName": source_name,
            "comment": typed.comment,
            "key": typed.key,
            "secondkey": typed.secondkey,
            "alwaysActive": typed.always_active,
            "insertorder": typed.insertorder,
            "decorator": dec_tags.join(" "),
            "charLen": char_len,
            "content": content_disp,
        }));
    }

    let char_entries: Vec<Value> = entries
        .iter()
        .filter(|e| e.get("isModule").and_then(Value::as_bool) != Some(true))
        .cloned()
        .collect();
    let module_entries: Vec<Value> = entries
        .iter()
        .filter(|e| e.get("isModule").and_then(Value::as_bool) == Some(true))
        .cloned()
        .collect();

    let cfg = state.config.read().await;
    let disabled_uids = cfg
        .disabled_lore_entries
        .get(&char_key)
        .cloned()
        .unwrap_or_default();
    let enabled_module_uids = cfg
        .enabled_module_lore_entries
        .get(&char_key)
        .cloned()
        .unwrap_or_default();
    let pinned_uids = cfg
        .pinned_lore_entries
        .get(&char_key)
        .cloned()
        .unwrap_or_default();

    json_response(
        StatusCode::OK,
        json!({
            "ok": true,
            "charKey": char_key,
            "charName": snap_typed.char_name,
            "charIndex": snap_typed.char_index.unwrap_or(-1),
            "chatIndex": snap_val.get("chatIndex").and_then(Value::as_i64).unwrap_or(-1),
            "disabledUids": disabled_uids,
            "enabledModuleUids": enabled_module_uids,
            "pinnedUids": pinned_uids,
            "entries": entries,
            "charEntries": char_entries,
            "moduleEntries": module_entries,
        }),
        &headers,
    )
}

pub async fn post_lorebook_selection(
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
        Err(resp) => return resp,
    };
    let snap_val = { state.runtime.read().await.snapshot.clone() };
    let snap_typed = parse_prompt_snapshot(&snap_val);
    let char_key = body
        .get("charKey")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
        .unwrap_or_else(|| get_lore_char_key_from_snap(Some(&snap_typed)));
    if char_key.is_empty() {
        return json_response(
            StatusCode::BAD_REQUEST,
            json!({ "error": "Missing charKey" }),
            &headers,
        );
    }

    let parse_str_array = |key: &str| -> Option<Vec<String>> {
        body.get(key).and_then(Value::as_array).map(|arr| {
            let mut set = BTreeSet::new();
            let mut out = Vec::new();
            for x in arr {
                let s = x.as_str().unwrap_or("");
                if !s.is_empty() && set.insert(s.to_string()) {
                    out.push(s.to_string());
                }
            }
            out
        })
    };

    let (disabled, enabled_mod, pinned) = {
        let mut cfg = state.config.write().await;
        if let Some(next) = parse_str_array("disabledUids") {
            if next.is_empty() {
                cfg.disabled_lore_entries.remove(&char_key);
            } else {
                cfg.disabled_lore_entries.insert(char_key.clone(), next);
            }
        }
        if let Some(next_m) = parse_str_array("enabledModuleUids") {
            let enabled_set: BTreeSet<String> = next_m.iter().cloned().collect();
            if next_m.is_empty() {
                cfg.enabled_module_lore_entries.remove(&char_key);
            } else {
                cfg.enabled_module_lore_entries
                    .insert(char_key.clone(), next_m);
            }
            if let Some(pins) = cfg.pinned_lore_entries.get_mut(&char_key) {
                pins.retain(|u| !u.starts_with("module:") || enabled_set.contains(u));
                if pins.is_empty() {
                    cfg.pinned_lore_entries.remove(&char_key);
                }
            }
        }
        if let Some(next_p) = parse_str_array("pinnedUids") {
            if next_p.is_empty() {
                cfg.pinned_lore_entries.remove(&char_key);
            } else {
                cfg.pinned_lore_entries.insert(char_key.clone(), next_p);
            }
        }

        if let Some(uid) = body
            .get("uid")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        {
            let raw_entries = snap_val
                .get("charContext")
                .and_then(|c| c.get("loreEntries"))
                .and_then(Value::as_array)
                .map(Vec::as_slice)
                .unwrap_or(&[]);
            let matched_raw = raw_entries
                .iter()
                .find(|item| item.get("uid").and_then(Value::as_str) == Some(uid))
                .and_then(|v| serde_json::from_value::<LoreEntry>(v.clone()).ok());
            let target_is_module = body.get("isModule").and_then(Value::as_bool) == Some(true)
                || uid.starts_with("module:")
                || matched_raw.as_ref().is_some_and(is_module_lore_entry);

            let mut dis_set: BTreeSet<String> = cfg
                .disabled_lore_entries
                .get(&char_key)
                .cloned()
                .unwrap_or_default()
                .into_iter()
                .collect();
            let mut mod_en_set: BTreeSet<String> = cfg
                .enabled_module_lore_entries
                .get(&char_key)
                .cloned()
                .unwrap_or_default()
                .into_iter()
                .collect();
            let mut pin_set: BTreeSet<String> = cfg
                .pinned_lore_entries
                .get(&char_key)
                .cloned()
                .unwrap_or_default()
                .into_iter()
                .collect();

            if let Some(en) = body.get("enabled").and_then(Value::as_bool) {
                if target_is_module {
                    if en {
                        mod_en_set.insert(uid.to_string());
                    } else {
                        mod_en_set.remove(uid);
                        pin_set.remove(uid);
                    }
                    dis_set.remove(uid);
                    if mod_en_set.is_empty() {
                        cfg.enabled_module_lore_entries.remove(&char_key);
                    } else {
                        cfg.enabled_module_lore_entries
                            .insert(char_key.clone(), mod_en_set.iter().cloned().collect());
                    }
                    if dis_set.is_empty() {
                        cfg.disabled_lore_entries.remove(&char_key);
                    } else {
                        cfg.disabled_lore_entries
                            .insert(char_key.clone(), dis_set.iter().cloned().collect());
                    }
                    if pin_set.is_empty() {
                        cfg.pinned_lore_entries.remove(&char_key);
                    } else {
                        cfg.pinned_lore_entries
                            .insert(char_key.clone(), pin_set.iter().cloned().collect());
                    }
                } else {
                    if en {
                        dis_set.remove(uid);
                    } else {
                        dis_set.insert(uid.to_string());
                    }
                    if dis_set.is_empty() {
                        cfg.disabled_lore_entries.remove(&char_key);
                    } else {
                        cfg.disabled_lore_entries
                            .insert(char_key.clone(), dis_set.iter().cloned().collect());
                    }
                }
            }

            if let Some(pin) = body.get("pinned").and_then(Value::as_bool) {
                if pin {
                    if !target_is_module || mod_en_set.contains(uid) {
                        pin_set.insert(uid.to_string());
                    }
                } else {
                    pin_set.remove(uid);
                }
                if pin_set.is_empty() {
                    cfg.pinned_lore_entries.remove(&char_key);
                } else {
                    cfg.pinned_lore_entries
                        .insert(char_key.clone(), pin_set.into_iter().collect());
                }
            }
        }

        (
            cfg.disabled_lore_entries
                .get(&char_key)
                .cloned()
                .unwrap_or_default(),
            cfg.enabled_module_lore_entries
                .get(&char_key)
                .cloned()
                .unwrap_or_default(),
            cfg.pinned_lore_entries
                .get(&char_key)
                .cloned()
                .unwrap_or_default(),
        )
    };
    state.persist_config().await;
    json_response(
        StatusCode::OK,
        json!({
            "ok": true,
            "charKey": char_key,
            "disabledUids": disabled,
            "enabledModuleUids": enabled_mod,
            "pinnedUids": pinned,
        }),
        &headers,
    )
}

// ======================= OOC Store & Drawer Endpoints =======================

#[derive(Debug, Deserialize)]
pub struct OocQuery {
    #[serde(rename = "charIndex")]
    pub char_index: Option<String>,
    #[serde(rename = "chatIndex")]
    pub chat_index: Option<String>,
}

async fn resolve_ooc_route_target(
    state: &AppState,
    raw_ci: Option<isize>,
    raw_chi: Option<isize>,
) -> Result<(isize, isize, crate::stores::OocRoomMeta, Value), String> {
    let (catalog, snap) = {
        let rt = state.runtime.read().await;
        (
            rt.catalog.clone(),
            rt.base_snapshot
                .clone()
                .unwrap_or_else(|| rt.snapshot.clone()),
        )
    };
    let c_idx = raw_ci
        .filter(|&n| n >= 0)
        .or_else(|| {
            snap.get("charIndex")
                .and_then(Value::as_i64)
                .map(|n| n as isize)
        })
        .unwrap_or(-1);
    let ch_idx = raw_chi
        .filter(|&n| n >= 0)
        .or_else(|| {
            snap.get("chatIndex")
                .and_then(Value::as_i64)
                .map(|n| n as isize)
        })
        .unwrap_or(0);
    if c_idx < 0 {
        return Err("먼저 채팅방을 선택해 주세요.".into());
    }
    let meta = state.ooc_store.read().await.resolve_room_meta(
        c_idx,
        ch_idx,
        &catalog,
        Some(&snap),
        None,
        None,
    );
    Ok((c_idx, ch_idx, meta, snap))
}

fn legacy_turns_from_journal_or_snap(
    journal: &ChatJournalStore,
    room_key: &str,
    char_index: isize,
    chat_index: isize,
    snap: &Value,
) -> Vec<OocThreadEntry> {
    let snap_matches = snap.get("charIndex").and_then(Value::as_i64) == Some(char_index as i64)
        && snap.get("chatIndex").and_then(Value::as_i64) == Some(chat_index as i64);
    let snap_msgs = if snap_matches {
        snap.get("messages")
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or(&[])
    } else {
        &[]
    };
    let j_msgs = journal
        .get_entry(room_key)
        .and_then(|e| e.chat_obj.get("message"))
        .and_then(Value::as_array);
    let raw_msgs = match j_msgs {
        Some(jm) if jm.len() >= snap_msgs.len() => jm.as_slice(),
        _ => snap_msgs,
    };
    let typed: Vec<ChatHistoryMessage> = raw_msgs
        .iter()
        .filter_map(|v| serde_json::from_value::<ChatHistoryMessage>(v.clone()).ok())
        .collect();
    extract_legacy_ooc_turns(&typed)
}

pub async fn get_ooc_entries(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    peer: PeerIp,
    Query(query): Query<OocQuery>,
) -> Response {
    if let Err(resp) = require_auth(&state, &headers, peer) {
        return resp;
    }
    let raw_ci = parse_optional_isize_str(query.char_index.as_deref());
    let raw_chi = parse_optional_isize_str(query.chat_index.as_deref());
    let (char_index, chat_index, meta, snap) =
        match resolve_ooc_route_target(&state, raw_ci, raw_chi).await {
            Ok(v) => v,
            Err(msg) => {
                return json_response(StatusCode::BAD_REQUEST, json!({ "error": msg }), &headers);
            }
        };
    let entries = state.ooc_store.read().await.get_room_entries(&meta.key);
    let active_count = entries.iter().filter(|e| e.include_in_context).count();
    let legacy_turns = {
        let j = state.chat_journal.read().await;
        legacy_turns_from_journal_or_snap(&j, &meta.key, char_index, chat_index, &snap)
    };
    json_response(
        StatusCode::OK,
        json!({
            "ok": true,
            "roomKey": meta.key,
            "charIndex": char_index,
            "chatIndex": chat_index,
            "charName": meta.char_name,
            "chatName": meta.chat_name,
            "entries": entries,
            "activeCount": active_count,
            "legacyTurns": legacy_turns,
        }),
        &headers,
    )
}

pub async fn post_ooc_ask(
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
        Err(resp) => return resp,
    };
    let (char_index, chat_index, _meta, snap) = match resolve_ooc_route_target(
        &state,
        parse_optional_isize(body.get("charIndex")),
        parse_optional_isize(body.get("chatIndex")),
    )
    .await
    {
        Ok(v) => v,
        Err(msg) => {
            return json_response(StatusCode::BAD_REQUEST, json!({ "error": msg }), &headers);
        }
    };
    let question = body
        .get("question")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    if question.is_empty() {
        return json_response(
            StatusCode::BAD_REQUEST,
            json!({ "error": "OOC 질문 내용을 입력해 주세요." }),
            &headers,
        );
    }
    if state.runtime.read().await.direct_generating {
        return json_response(
            StatusCode::CONFLICT,
            json!({ "error": "이미 응답을 생성 중입니다." }),
            &headers,
        );
    }
    if state.active_profile().await.is_none() {
        return json_response(
            StatusCode::BAD_REQUEST,
            json!({ "error": "OOC 질문을 실행하려면 [모델/번역] 탭에서 활성 모델 프로필을 먼저 설정해야 합니다." }),
            &headers,
        );
    }
    let persona_mode = if body.get("personaMode").and_then(Value::as_str) == Some("2")
        || body.get("personaMode").and_then(Value::as_i64) == Some(2)
    {
        "2".to_string()
    } else {
        "1".to_string()
    };

    let Some((run_id, cancel_rx, guard)) = try_start_direct_run(&state, "ooc", None).await else {
        return json_response(
            StatusCode::CONFLICT,
            json!({ "error": "이미 응답을 생성 중입니다." }),
            &headers,
        );
    };
    let turn_res = run_direct_ooc_turn(
        Arc::clone(&state),
        DirectOocTurnArgs {
            run_id,
            cancel_rx,
            char_index,
            chat_index,
            question,
            persona_mode,
            source: "drawer".to_string(),
            snap_val: snap,
        },
    )
    .await;
    guard.disarm();
    match turn_res {
        Ok(payload) => json_response(StatusCode::OK, payload, &headers),
        Err(DirectTurnError::Cancelled) => json_response(
            StatusCode::OK,
            json!({ "ok": false, "cancelled": true, "error": DIRECT_CANCEL_MESSAGE }),
            &headers,
        ),
        Err(DirectTurnError::Msg(e)) => json_response(
            StatusCode::INTERNAL_SERVER_ERROR,
            json!({ "error": e }),
            &headers,
        ),
    }
}

pub async fn post_ooc_entry_save(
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
        Err(resp) => return resp,
    };
    let (_ci, _chi, meta, _snap) = match resolve_ooc_route_target(
        &state,
        parse_optional_isize(body.get("charIndex")),
        parse_optional_isize(body.get("chatIndex")),
    )
    .await
    {
        Ok(v) => v,
        Err(msg) => {
            return json_response(StatusCode::BAD_REQUEST, json!({ "error": msg }), &headers);
        }
    };
    let room_key = body
        .get("roomKey")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(&meta.key)
        .to_string();
    let id = body
        .get("id")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();

    let mut store = state.ooc_store.write().await;
    if !id.is_empty() {
        let title = body.get("title").and_then(Value::as_str);
        let question = body.get("question").and_then(Value::as_str);
        let answer = body.get("answer").and_then(Value::as_str);
        let inc = body.get("includeInContext").and_then(Value::as_bool);
        return match store.update_entry(&room_key, &id, title, question, answer, inc) {
            Ok((entry, entries, active_count)) => json_response(
                StatusCode::OK,
                json!({
                    "ok": true,
                    "roomKey": room_key,
                    "entry": entry,
                    "entries": entries,
                    "activeCount": active_count,
                }),
                &headers,
            ),
            Err(e) => json_response(StatusCode::BAD_REQUEST, json!({ "error": e }), &headers),
        };
    }

    let answer = body
        .get("answer")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    let question = body
        .get("question")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    if answer.is_empty() && question.is_empty() {
        return json_response(
            StatusCode::BAD_REQUEST,
            json!({ "error": "메모 내용을 입력해 주세요." }),
            &headers,
        );
    }
    let title = body.get("title").and_then(Value::as_str).unwrap_or("");
    let persona_mode = body
        .get("personaMode")
        .and_then(Value::as_str)
        .unwrap_or("1");
    let include = body
        .get("includeInContext")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let final_ans = if answer.is_empty() {
        question.as_str()
    } else {
        answer.as_str()
    };
    let entry = store.add_entry(
        &meta,
        NewOocEntry {
            title,
            question: &question,
            answer: final_ans,
            persona_mode,
            include_in_context: include,
            source: "manual",
        },
    );
    let entries = store.get_room_entries(&meta.key);
    let active_count = entries.iter().filter(|e| e.include_in_context).count();
    json_response(
        StatusCode::OK,
        json!({
            "ok": true,
            "roomKey": meta.key,
            "entry": entry,
            "entries": entries,
            "activeCount": active_count,
        }),
        &headers,
    )
}

pub async fn post_ooc_entry_toggle(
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
        Err(resp) => return resp,
    };
    let (_ci, _chi, meta, _snap) = match resolve_ooc_route_target(
        &state,
        parse_optional_isize(body.get("charIndex")),
        parse_optional_isize(body.get("chatIndex")),
    )
    .await
    {
        Ok(v) => v,
        Err(msg) => {
            return json_response(StatusCode::BAD_REQUEST, json!({ "error": msg }), &headers);
        }
    };
    let room_key = body
        .get("roomKey")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(&meta.key)
        .to_string();

    let mut store = state.ooc_store.write().await;
    if body.get("all").and_then(Value::as_bool) == Some(true) {
        let next = body.get("includeInContext").and_then(Value::as_bool) == Some(true);
        let (entries, active_count) = store.toggle_all(&room_key, next);
        return json_response(
            StatusCode::OK,
            json!({
                "ok": true,
                "roomKey": room_key,
                "entries": entries,
                "activeCount": active_count,
            }),
            &headers,
        );
    }

    let id = body.get("id").and_then(Value::as_str).unwrap_or("").trim();
    if id.is_empty() {
        return json_response(
            StatusCode::BAD_REQUEST,
            json!({ "error": "Missing OOC entry id" }),
            &headers,
        );
    }
    let inc = body.get("includeInContext").and_then(Value::as_bool);
    match store.toggle_entry(&room_key, id, inc) {
        Ok((entries, active_count)) => json_response(
            StatusCode::OK,
            json!({
                "ok": true,
                "roomKey": room_key,
                "entries": entries,
                "activeCount": active_count,
            }),
            &headers,
        ),
        Err(e) => json_response(StatusCode::BAD_REQUEST, json!({ "error": e }), &headers),
    }
}

pub async fn post_ooc_entry_delete(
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
        Err(resp) => return resp,
    };
    let (_ci, _chi, meta, _snap) = match resolve_ooc_route_target(
        &state,
        parse_optional_isize(body.get("charIndex")),
        parse_optional_isize(body.get("chatIndex")),
    )
    .await
    {
        Ok(v) => v,
        Err(msg) => {
            return json_response(StatusCode::BAD_REQUEST, json!({ "error": msg }), &headers);
        }
    };
    let room_key = body
        .get("roomKey")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(&meta.key)
        .to_string();
    let id = body.get("id").and_then(Value::as_str).unwrap_or("").trim();
    if id.is_empty() {
        return json_response(
            StatusCode::BAD_REQUEST,
            json!({ "error": "Missing OOC entry id" }),
            &headers,
        );
    }
    let mut store = state.ooc_store.write().await;
    match store.delete_entry(&room_key, id) {
        Ok((entries, active_count)) => json_response(
            StatusCode::OK,
            json!({
                "ok": true,
                "roomKey": room_key,
                "entries": entries,
                "activeCount": active_count,
            }),
            &headers,
        ),
        Err(e) => json_response(StatusCode::BAD_REQUEST, json!({ "error": e }), &headers),
    }
}

pub async fn post_ooc_migrate(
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
        Err(resp) => return resp,
    };
    let (char_index, chat_index, mut effective_meta, snap) = match resolve_ooc_route_target(
        &state,
        parse_optional_isize(body.get("charIndex")),
        parse_optional_isize(body.get("chatIndex")),
    )
    .await
    {
        Ok(v) => v,
        Err(msg) => {
            return json_response(StatusCode::BAD_REQUEST, json!({ "error": msg }), &headers);
        }
    };
    let mode = if body
        .get("mode")
        .and_then(Value::as_str)
        .is_some_and(|s| s.eq_ignore_ascii_case("move"))
    {
        "move"
    } else {
        "copy"
    };
    if mode == "move" {
        let rt = state.runtime.read().await;
        if rt.direct_generating || rt.generating {
            return json_response(
                StatusCode::CONFLICT,
                json!({ "error": "응답 생성 중에는 채팅에서 OOC 메시지를 삭제할 수 없습니다." }),
                &headers,
            );
        }
    }

    let (char_obj_opt, mut chat_obj_opt, _) =
        try_fetch_pc_turn_objects(&state, char_index, chat_index).await;

    if char_obj_opt.is_some() || chat_obj_opt.is_some() {
        let catalog = { state.runtime.read().await.catalog.clone() };
        effective_meta = state.ooc_store.read().await.resolve_room_meta(
            char_index,
            chat_index,
            &catalog,
            Some(&snap),
            char_obj_opt.as_ref(),
            chat_obj_opt.as_ref(),
        );
    }

    let legacy_turns = if let Some(arr) = chat_obj_opt
        .as_ref()
        .and_then(|c| c.get("message"))
        .and_then(Value::as_array)
    {
        let typed: Vec<ChatHistoryMessage> = arr
            .iter()
            .filter_map(|v| serde_json::from_value::<ChatHistoryMessage>(v.clone()).ok())
            .collect();
        extract_legacy_ooc_turns(&typed)
    } else {
        let j = state.chat_journal.read().await;
        legacy_turns_from_journal_or_snap(&j, &effective_meta.key, char_index, chat_index, &snap)
    };

    let include_in_ctx = body.get("includeInContext").and_then(Value::as_bool) == Some(true);
    let (migrated_count, entries, active_count) = state
        .ooc_store
        .write()
        .await
        .migrate_legacy_turns(&effective_meta, &legacy_turns, include_in_ctx);

    let mut removed_count = 0usize;
    if mode == "move" && !legacy_turns.is_empty() {
        let mut idx_set = BTreeSet::new();
        for lt in &legacy_turns {
            if lt.assistant_msg_index >= 0 {
                idx_set.insert(lt.assistant_msg_index as usize);
            }
            if lt.user_msg_index >= 0 {
                idx_set.insert(lt.user_msg_index as usize);
            }
        }
        let mut desc_indices: Vec<usize> = idx_set.iter().copied().collect();
        desc_indices.sort_by(|a, b| b.cmp(a));

        if !desc_indices.is_empty() {
            let (pc_conn, pc_seen) = {
                let rt = state.runtime.read().await;
                (rt.pc_connected, rt.pc_last_seen)
            };
            if state.rpc.is_connected(pc_conn, pc_seen) {
                if let Some(ref mut c_obj) = chat_obj_opt {
                    if let Some(arr) = c_obj.get_mut("message").and_then(Value::as_array_mut) {
                        for &idx in &desc_indices {
                            if idx < arr.len() {
                                arr.remove(idx);
                                removed_count += 1;
                            }
                        }
                    }
                    if let Ok(rpc_res) = state
                        .rpc
                        .invoke(
                            pc_conn,
                            pc_seen,
                            "db.setChat",
                            vec![json!(char_index), json!(chat_index), c_obj.clone()],
                            Duration::from_secs(20),
                        )
                        .await
                    {
                        let catalog = { state.runtime.read().await.catalog.clone() };
                        state.chat_journal.write().await.record_commit(
                            char_index,
                            chat_index,
                            &catalog,
                            Some(&snap),
                            char_obj_opt.as_ref(),
                            c_obj,
                            "ooc_migrate",
                            Some(&rpc_res),
                        );
                    }
                }
            } else {
                let (catalog, snap_copy) = {
                    let mut rt = state.runtime.write().await;
                    for &idx in &desc_indices {
                        rt.queue_command(
                            "delete_message",
                            json!({
                                "charIndex": char_index,
                                "chatIndex": chat_index,
                                "msgIndex": idx,
                            }),
                            false,
                        );
                        removed_count += 1;
                    }
                    (rt.catalog.clone(), rt.snapshot.clone())
                };
                let mut journal = state.chat_journal.write().await;
                for &idx in &desc_indices {
                    journal.apply_local_command(
                        "delete_message",
                        &json!({
                            "charIndex": char_index,
                            "chatIndex": chat_index,
                            "msgIndex": idx,
                        }),
                        &catalog,
                        Some(&snap_copy),
                    );
                }
            }

            {
                let mut rt = state.runtime.write().await;
                let prune_snap = |target: &mut Value| -> bool {
                    let Some(obj) = target.as_object_mut() else {
                        return false;
                    };
                    if obj.get("charIndex").and_then(Value::as_i64) != Some(char_index as i64)
                        || obj.get("chatIndex").and_then(Value::as_i64) != Some(chat_index as i64)
                    {
                        return false;
                    }
                    if let Some(arr) = obj.get_mut("messages").and_then(Value::as_array_mut) {
                        let next: Vec<Value> = arr
                            .iter()
                            .filter(|m| {
                                let idx = m.get("index").and_then(Value::as_i64).unwrap_or(-1);
                                idx < 0 || !idx_set.contains(&(idx as usize))
                            })
                            .map(|m| {
                                let mut copy = m.clone();
                                if let Some(m_obj) = copy.as_object_mut() {
                                    if let Some(m_idx) = m_obj.get("index").and_then(Value::as_i64)
                                    {
                                        if m_idx >= 0 {
                                            let shift = desc_indices
                                                .iter()
                                                .filter(|&&ri| (ri as i64) < m_idx)
                                                .count()
                                                as i64;
                                            if shift > 0 {
                                                m_obj.insert("index".into(), json!(m_idx - shift));
                                            }
                                        }
                                    }
                                }
                                copy
                            })
                            .collect();
                        *arr = next;
                    }
                    if let Some(total) = obj.get("totalMessages").and_then(Value::as_u64) {
                        obj.insert(
                            "totalMessages".into(),
                            json!(total.saturating_sub(desc_indices.len() as u64)),
                        );
                    }
                    true
                };
                let changed = prune_snap(&mut rt.snapshot);
                if let Some(ref mut base) = rt.base_snapshot {
                    prune_snap(base);
                }
                if changed {
                    rt.snapshot_version += 1;
                }
            }
        }
    }

    let remaining_legacy = if mode == "move" {
        let j = state.chat_journal.read().await;
        let cur_snap = state.runtime.read().await.snapshot.clone();
        legacy_turns_from_journal_or_snap(
            &j,
            &effective_meta.key,
            char_index,
            chat_index,
            &cur_snap,
        )
    } else {
        legacy_turns
    };

    json_response(
        StatusCode::OK,
        json!({
            "ok": true,
            "roomKey": effective_meta.key,
            "migratedCount": migrated_count,
            "removedCount": removed_count,
            "entries": entries,
            "activeCount": active_count,
            "legacyTurns": remaining_legacy,
        }),
        &headers,
    )
}

// ======================= Direct Chat / Cancel / Reroll Endpoints =======================

pub async fn post_chat_send(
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
        Err(resp) => return resp,
    };
    let mut text = body
        .get("text")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    let char_index = parse_optional_isize(body.get("charIndex")).unwrap_or(-1);
    let chat_index = parse_optional_isize(body.get("chatIndex")).unwrap_or(-1);

    let (snap_val, snap_msgs_len, ends_with_user, is_pc_active, snap_ci, snap_chi, direct_gen) = {
        let rt = state.runtime.read().await;
        let s = rt.snapshot.clone();
        let len = s
            .get("messages")
            .and_then(Value::as_array)
            .map_or(0, Vec::len);
        let ewu = snapshot_ends_with_user_message(&s);
        let pc_act = s.get("isPcActive").and_then(Value::as_bool) == Some(true);
        let sci = s.get("charIndex").and_then(Value::as_i64).unwrap_or(-1) as isize;
        let schi = s.get("chatIndex").and_then(Value::as_i64).unwrap_or(-1) as isize;
        (s, len, ewu, pc_act, sci, schi, rt.direct_generating)
    };
    let reused_last_user = text.is_empty() && ends_with_user;
    if text.is_empty() && snap_msgs_len > 0 && !ends_with_user {
        text = EMPTY_INPUT_CONTINUE_TEXT.to_string();
    }

    let has_relay_profile = state.active_profile().await.is_some();
    let has_backend_plugins = state.plugins.has_enabled_plugins().await;
    let cfg = state.config.read().await.clone();
    let force_direct_router = (cfg.remote_direct_only && has_relay_profile) || has_backend_plugins;

    if !force_direct_router && is_pc_active && char_index == snap_ci {
        let mut rt = state.runtime.write().await;
        rt.native_request_pending_since = now_ms();
        rt.native_request_dispatched = false;
        rt.queue_command(
            "send_chat",
            json!({ "charIndex": char_index, "chatIndex": chat_index, "text": text }),
            false,
        );
        return json_response(
            StatusCode::OK,
            json!({
                "ok": true,
                "mode": "native_risu",
                "sentText": text,
                "reusedLastUser": reused_last_user,
            }),
            &headers,
        );
    }

    if text.is_empty() && snap_msgs_len == 0 {
        return json_response(
            StatusCode::BAD_REQUEST,
            json!({ "error": "보낼 메시지를 입력해 주세요." }),
            &headers,
        );
    }
    if direct_gen {
        return json_response(
            StatusCode::CONFLICT,
            json!({ "error": "이미 응답을 생성 중입니다." }),
            &headers,
        );
    }
    if !has_relay_profile {
        return json_response(
            StatusCode::BAD_REQUEST,
            json!({ "error": "원격 직접 라우팅(백엔드 플러그인 모드)을 사용하려면 [모델/번역] 탭에서 활성 모델 프로필을 먼저 설정해야 합니다." }),
            &headers,
        );
    }
    if char_index != snap_ci || chat_index != snap_chi {
        return json_response(
            StatusCode::CONFLICT,
            json!({ "error": "채팅방 동기화가 완료되지 않았습니다. 잠시 후 다시 시도해 주세요." }),
            &headers,
        );
    }

    {
        state.runtime.write().await.last_direct_error = None;
    }

    let preset = state
        .presets
        .read()
        .await
        .resolve_direct_preset(&cfg.direct_preset_id);
    let prompt_snap = parse_prompt_snapshot(&snap_val);
    let eff_send_vars = resolve_effective_toggle_vars(
        preset.as_ref(),
        Some(&prompt_snap),
        Some(&cfg.remote_toggle_values),
    );

    if is_ooc_mode_active_from_vars(&eff_send_vars) {
        if text.is_empty() {
            return json_response(
                StatusCode::BAD_REQUEST,
                json!({ "error": "OOC 질문 내용을 입력해 주세요." }),
                &headers,
            );
        }
        let ooc_persona = if eff_send_vars.get("toggle_ooc_mode").map(String::as_str) == Some("2") {
            "2".to_string()
        } else {
            "1".to_string()
        };
        let Some((run_id, cancel_rx, guard)) = try_start_direct_run(&state, "ooc", None).await
        else {
            return json_response(
                StatusCode::CONFLICT,
                json!({ "error": "이미 응답을 생성 중입니다." }),
                &headers,
            );
        };
        let state_bg = Arc::clone(&state);
        let q_clone = text.clone();
        tokio::spawn(async move {
            let _ = run_direct_ooc_turn(
                state_bg,
                DirectOocTurnArgs {
                    run_id,
                    cancel_rx,
                    char_index,
                    chat_index,
                    question: q_clone,
                    persona_mode: ooc_persona,
                    source: "main_ooc".to_string(),
                    snap_val,
                },
            )
            .await;
            guard.disarm();
        });
        return json_response(
            StatusCode::OK,
            json!({
                "ok": true,
                "mode": "ooc_drawer",
                "redirectedToOoc": true,
                "sentText": text,
            }),
            &headers,
        );
    }

    let Some((run_id, cancel_rx, guard)) = try_start_direct_run(&state, "chat", None).await else {
        return json_response(
            StatusCode::CONFLICT,
            json!({ "error": "이미 응답을 생성 중입니다." }),
            &headers,
        );
    };
    let state_bg = Arc::clone(&state);
    let text_bg = text.clone();
    tokio::spawn(async move {
        run_direct_remote_chat(
            state_bg, run_id, cancel_rx, char_index, chat_index, text_bg, snap_val,
        )
        .await;
        guard.disarm();
    });

    json_response(
        StatusCode::OK,
        json!({
            "ok": true,
            "mode": "direct_router",
            "sentText": text,
            "reusedLastUser": reused_last_user,
        }),
        &headers,
    )
}

pub async fn post_chat_cancel(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    peer: PeerIp,
) -> Response {
    if let Err(resp) = require_auth(&state, &headers, peer) {
        return resp;
    }

    let active_run = state.direct_run.read().await.clone();
    if let Some(run) = active_run {
        let _ = run.cancel_tx.send(true);
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        loop {
            let still_running = state
                .direct_run
                .read()
                .await
                .as_ref()
                .is_some_and(|cur| cur.id == run.id);
            if !still_running {
                break;
            }
            if tokio::time::timeout_at(deadline, state.direct_run_done.notified())
                .await
                .is_err()
            {
                break;
            }
        }
        let last = {
            let rt = state.runtime.read().await;
            rt.last_direct_run
                .as_ref()
                .filter(|v| v.get("id").and_then(Value::as_str) == Some(run.id.as_str()))
                .cloned()
        };
        let Some(last_run) = last else {
            return json_response(
                StatusCode::ACCEPTED,
                json!({
                    "ok": true,
                    "mode": "direct_router",
                    "kind": run.kind,
                    "runId": run.id,
                    "cancelled": false,
                    "pending": true,
                }),
                &headers,
            );
        };
        let outcome = last_run
            .get("outcome")
            .and_then(Value::as_str)
            .unwrap_or("");
        return json_response(
            StatusCode::OK,
            json!({
                "ok": true,
                "mode": "direct_router",
                "kind": run.kind,
                "runId": run.id,
                "cancelled": outcome == "cancelled",
                "outcome": outcome,
            }),
            &headers,
        );
    }

    let mut rt = state.runtime.write().await;
    if let Some(q_idx) = rt
        .command_queue
        .iter()
        .position(|c| c.cmd_type == "send_chat" || c.cmd_type == "reroll_message")
    {
        let dropped = rt.command_queue.remove(q_idx).expect("valid idx");
        rt.native_request_pending_since = 0;
        rt.native_request_dispatched = false;
        if rt
            .active_reroll
            .as_ref()
            .and_then(|v| v.get("mode"))
            .and_then(Value::as_str)
            == Some("native")
        {
            rt.active_reroll = None;
        }
        return json_response(
            StatusCode::OK,
            json!({
                "ok": true,
                "mode": "native_risu",
                "kind": if dropped.cmd_type == "send_chat" { "chat" } else { "reroll" },
                "cancelled": true,
            }),
            &headers,
        );
    }
    if rt.native_request_dispatched || rt.generating {
        return json_response(
            StatusCode::CONFLICT,
            json!({ "error": "PC RisuAI가 이미 응답을 생성 중이라 원격으로 취소할 수 없습니다. PC RisuAI에서 중지해 주세요." }),
            &headers,
        );
    }
    json_response(
        StatusCode::CONFLICT,
        json!({ "error": "취소할 응답 요청이 없습니다." }),
        &headers,
    )
}

pub async fn post_chat_reroll(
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
        Err(resp) => return resp,
    };
    let Some(char_index) = parse_optional_isize(body.get("charIndex")) else {
        return json_response(
            StatusCode::BAD_REQUEST,
            json!({ "error": "Invalid reroll parameters" }),
            &headers,
        );
    };
    let Some(chat_index) = parse_optional_isize(body.get("chatIndex")) else {
        return json_response(
            StatusCode::BAD_REQUEST,
            json!({ "error": "Invalid reroll parameters" }),
            &headers,
        );
    };
    let Some(msg_index) = parse_optional_isize(body.get("msgIndex")).filter(|&m| m >= 0) else {
        return json_response(
            StatusCode::BAD_REQUEST,
            json!({ "error": "Invalid reroll parameters" }),
            &headers,
        );
    };

    let has_relay_profile = state.active_profile().await.is_some();
    let has_backend_plugins = state.plugins.has_enabled_plugins().await;
    let cfg = state.config.read().await.clone();
    let force_direct_router = (cfg.remote_direct_only && has_relay_profile) || has_backend_plugins;

    let (snap_val, is_pc_active, snap_ci, snap_chi, direct_gen) = {
        let rt = state.runtime.read().await;
        let s = rt.snapshot.clone();
        let pc_act = s.get("isPcActive").and_then(Value::as_bool) == Some(true);
        let sci = s.get("charIndex").and_then(Value::as_i64).unwrap_or(-1) as isize;
        let schi = s.get("chatIndex").and_then(Value::as_i64).unwrap_or(-1) as isize;
        (s, pc_act, sci, schi, rt.direct_generating)
    };

    if !force_direct_router && is_pc_active && char_index == snap_ci {
        let mut rt = state.runtime.write().await;
        let now = now_ms();
        rt.native_request_pending_since = now;
        rt.native_request_dispatched = false;
        rt.active_reroll = Some(json!({
            "charIndex": char_index,
            "chatIndex": chat_index,
            "msgIndex": msg_index,
            "mode": "native",
            "startedAt": now,
        }));
        rt.queue_command(
            "reroll_message",
            json!({
                "charIndex": char_index,
                "chatIndex": chat_index,
                "msgIndex": msg_index,
            }),
            false,
        );
        return json_response(
            StatusCode::OK,
            json!({ "ok": true, "mode": "native_risu" }),
            &headers,
        );
    }

    if direct_gen {
        return json_response(
            StatusCode::CONFLICT,
            json!({ "error": "이미 응답을 생성 중입니다." }),
            &headers,
        );
    }
    if !has_relay_profile {
        return json_response(
            StatusCode::BAD_REQUEST,
            json!({ "error": "원격 직접 라우팅(백엔드 플러그인 모드)을 사용하려면 [모델/번역] 탭에서 활성 모델 프로필을 먼저 설정해야 합니다." }),
            &headers,
        );
    }
    if char_index != snap_ci || chat_index != snap_chi {
        return json_response(
            StatusCode::CONFLICT,
            json!({ "error": "채팅방 동기화가 완료되지 않았습니다. 잠시 후 다시 시도해 주세요." }),
            &headers,
        );
    }

    {
        state.runtime.write().await.last_direct_error = None;
    }

    let Some((run_id, cancel_rx, guard)) =
        try_start_direct_run(&state, "reroll", Some((char_index, chat_index))).await
    else {
        return json_response(
            StatusCode::CONFLICT,
            json!({ "error": "이미 응답을 생성 중입니다." }),
            &headers,
        );
    };
    let state_bg = Arc::clone(&state);
    tokio::spawn(async move {
        run_direct_remote_reroll(
            state_bg, run_id, cancel_rx, char_index, chat_index, msg_index, snap_val,
        )
        .await;
        guard.disarm();
    });
    json_response(
        StatusCode::OK,
        json!({ "ok": true, "mode": "direct_router" }),
        &headers,
    )
}

// ======================= Chat Journal & ARAYA Recovery Endpoints =======================

pub async fn get_chat_journal_status(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    peer: PeerIp,
) -> Response {
    if let Err(resp) = require_auth(&state, &headers, peer) {
        return resp;
    }
    let (catalog, snap, active_reroll, suppress_araya) = {
        let rt = state.runtime.read().await;
        let native_pending = rt.native_request_pending_since > 0
            && (crate::state::now_ms().saturating_sub(rt.native_request_pending_since) < 120_000);
        (
            rt.catalog.clone(),
            rt.base_snapshot
                .clone()
                .unwrap_or_else(|| rt.snapshot.clone()),
            rt.active_reroll.clone(),
            rt.generating || rt.direct_generating || native_pending,
        )
    };
    let mut journal = state.chat_journal.write().await;
    let mut payload = journal.build_public_persistence_state(
        &catalog,
        Some(&snap),
        active_reroll.as_ref(),
        suppress_araya,
    );
    let summaries = journal.list_journal_summaries();
    if let Some(obj) = payload.as_object_mut() {
        obj.insert("ok".into(), Value::Bool(true));
        obj.insert("journalEntries".into(), Value::Array(summaries));
    }
    json_response(StatusCode::OK, payload, &headers)
}

pub async fn post_chat_journal_restore(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    peer: PeerIp,
    body_bytes: bytes::Bytes,
) -> Response {
    if let Err(resp) = require_auth(&state, &headers, peer) {
        return resp;
    }
    let (pc_conn, pc_seen, catalog, snap, active_reroll) = {
        let rt = state.runtime.read().await;
        (
            rt.pc_connected,
            rt.pc_last_seen,
            rt.catalog.clone(),
            rt.base_snapshot
                .clone()
                .unwrap_or_else(|| rt.snapshot.clone()),
            rt.active_reroll.clone(),
        )
    };
    if !state.rpc.is_connected(pc_conn, pc_seen) {
        return json_response(
            StatusCode::SERVICE_UNAVAILABLE,
            json!({ "error": "PC RisuAI 브릿지 RPC가 연결되어 있지 않습니다." }),
            &headers,
        );
    }
    let body = match parse_json_body(&headers, &body_bytes) {
        Ok(v) => v,
        Err(resp) => return resp,
    };
    let mut key = body
        .get("key")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    let mut entry_opt = if !key.is_empty() {
        state.chat_journal.read().await.get_entry(&key).cloned()
    } else {
        None
    };
    if entry_opt.is_none() {
        if let (Some(ci), Some(chi)) = (
            parse_optional_isize(body.get("charIndex")),
            parse_optional_isize(body.get("chatIndex")),
        ) {
            let journal = state.chat_journal.read().await;
            key = journal.resolve_key_for_indices(ci, chi, &catalog, Some(&snap));
            entry_opt = journal.get_entry(&key).cloned();
        }
    }
    let Some(entry) = entry_opt.filter(|e| e.chat_obj.is_object()) else {
        return json_response(
            StatusCode::NOT_FOUND,
            json!({ "error": "복원할 채팅 백업 저널을 찾지 못했습니다." }),
            &headers,
        );
    };
    let force = body.get("force").and_then(Value::as_bool) == Some(true);
    let prev_ver = state.runtime.read().await.snapshot_version;
    let outcome = match crate::routes::replay_or_restore_journal_entry(
        &state, &entry, &catalog, false, force,
    )
    .await
    {
        Ok(o) => o,
        Err(crate::routes::JournalReplayError::Skipped("invalid_indices")) => {
            return json_response(
                StatusCode::BAD_REQUEST,
                json!({ "error": "대상 캐릭터/채팅방 인덱스를 확인할 수 없습니다." }),
                &headers,
            );
        }
        Err(crate::routes::JournalReplayError::Conflict { cur_len, j_len }) => {
            return json_response(
                StatusCode::CONFLICT,
                json!({ "error": format!("PC 채팅({cur_len}개)이 이미 백업({j_len}개) 이상입니다.") }),
                &headers,
            );
        }
        Err(crate::routes::JournalReplayError::Rpc(e)) => {
            return json_response(
                StatusCode::INTERNAL_SERVER_ERROR,
                json!({ "error": e }),
                &headers,
            );
        }
        Err(crate::routes::JournalReplayError::Skipped(reason)) => {
            return json_response(
                StatusCode::CONFLICT,
                json!({ "error": format!("복원 건너뜀: {reason}") }),
                &headers,
            );
        }
    };
    state.plugins.invalidate_read_cache().await;
    let char_index = outcome.char_index;
    let chat_index = outcome.chat_index;
    let persisted_to_disk = outcome
        .rpc_res
        .get("persistedToDisk")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    {
        let mut journal = state.chat_journal.write().await;
        journal.set_entry_chat_index(&key, char_index, chat_index);
        journal.mark_persisted(&key, persisted_to_disk);
    }
    state.wait_for_snapshot_bump(prev_ver, 320).await;

    let (new_cat, new_snap, new_reroll) = {
        let rt = state.runtime.read().await;
        (
            rt.catalog.clone(),
            rt.base_snapshot
                .clone()
                .unwrap_or_else(|| rt.snapshot.clone()),
            rt.active_reroll.clone(),
        )
    };
    let chat_persistence = state
        .chat_journal
        .write()
        .await
        .build_public_persistence_state(
            &new_cat,
            Some(&new_snap),
            new_reroll.as_ref().or(active_reroll.as_ref()),
            false,
        );
    json_response(
        StatusCode::OK,
        json!({
            "ok": true,
            "key": key,
            "charIndex": char_index,
            "chatIndex": chat_index,
            "charName": entry.char_name,
            "chatName": entry.chat_name,
            "messageCount": entry.message_count,
            "turnCount": entry.turn_count,
            "persistedToDisk": persisted_to_disk,
            "needsPcOpen": !persisted_to_disk,
            "chatPersistence": chat_persistence,
        }),
        &headers,
    )
}

pub async fn post_chat_journal_dismiss(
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
        Err(resp) => return resp,
    };
    let key = body.get("key").and_then(Value::as_str).unwrap_or("").trim();
    let araya_chat_key = body
        .get("arayaChatKey")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim();
    let updated_at = body.get("updatedAt").and_then(Value::as_u64);
    let last_idx = parse_optional_isize(body.get("lastRecoverableTurnIdx"));

    let (catalog, snap, active_reroll) = {
        let rt = state.runtime.read().await;
        (
            rt.catalog.clone(),
            rt.base_snapshot
                .clone()
                .unwrap_or_else(|| rt.snapshot.clone()),
            rt.active_reroll.clone(),
        )
    };
    let chat_persistence = {
        let mut journal = state.chat_journal.write().await;
        journal.dismiss(key, araya_chat_key, updated_at, last_idx);
        journal.build_public_persistence_state(&catalog, Some(&snap), active_reroll.as_ref(), false)
    };
    json_response(
        StatusCode::OK,
        json!({ "ok": true, "chatPersistence": chat_persistence }),
        &headers,
    )
}

pub async fn post_chat_journal_recover_araya(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    peer: PeerIp,
    body_bytes: bytes::Bytes,
) -> Response {
    if let Err(resp) = require_auth(&state, &headers, peer) {
        return resp;
    }
    let (pc_conn, pc_seen, catalog, snap) = {
        let rt = state.runtime.read().await;
        (
            rt.pc_connected,
            rt.pc_last_seen,
            rt.catalog.clone(),
            rt.base_snapshot
                .clone()
                .unwrap_or_else(|| rt.snapshot.clone()),
        )
    };
    if !state.rpc.is_connected(pc_conn, pc_seen) {
        return json_response(
            StatusCode::SERVICE_UNAVAILABLE,
            json!({ "error": "PC RisuAI 브릿지 RPC가 연결되어 있지 않습니다." }),
            &headers,
        );
    }
    let body = match parse_json_body(&headers, &body_bytes) {
        Ok(v) => v,
        Err(resp) => return resp,
    };
    let araya_chat_key = body
        .get("arayaChatKey")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    if araya_chat_key.is_empty() {
        return json_response(
            StatusCode::BAD_REQUEST,
            json!({ "error": "Missing arayaChatKey" }),
            &headers,
        );
    }

    let target_opt = state
        .chat_journal
        .write()
        .await
        .get_cached_araya_recoverable()
        .into_iter()
        .find(|x| x.araya_chat_key == araya_chat_key);
    let Some(target) = target_opt else {
        return json_response(
            StatusCode::NOT_FOUND,
            json!({ "error": format!("ARAYA 복구 대상({araya_chat_key})을 찾지 못했습니다.") }),
            &headers,
        );
    };

    let chars = catalog
        .get("characters")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let mut char_index = parse_optional_isize(body.get("charIndex"))
        .filter(|&n| n >= 0)
        .unwrap_or(-1);
    let mut chat_index = parse_optional_isize(body.get("chatIndex"))
        .filter(|&n| n >= 0)
        .unwrap_or(-1);

    if char_index < 0 {
        let base = target.base_char_name.to_lowercase();
        let hit_char = chars
            .iter()
            .find(|c| {
                c.get("name")
                    .and_then(Value::as_str)
                    .is_some_and(|n| n.trim().to_lowercase() == base)
            })
            .or_else(|| {
                chars.iter().find(|c| {
                    !base.is_empty()
                        && c.get("name")
                            .and_then(Value::as_str)
                            .is_some_and(|n| n.trim().to_lowercase().contains(&base))
                })
            });
        if let Some(hc) = hit_char {
            char_index = hc.get("index").and_then(Value::as_i64).unwrap_or(-1) as isize;
            if chat_index < 0 {
                if let Some(chats) = hc.get("chats").and_then(Value::as_array) {
                    if !chats.is_empty() {
                        let page = hc.get("chatPage").and_then(Value::as_u64).unwrap_or(0) as usize;
                        let hit_chat = chats
                            .iter()
                            .find(|ch| {
                                ch.get("turnCount").and_then(Value::as_u64)
                                    == Some(target.active_count as u64)
                            })
                            .or_else(|| chats.get(page))
                            .or_else(|| chats.first());
                        if let Some(hch) = hit_chat {
                            chat_index =
                                hch.get("index").and_then(Value::as_i64).unwrap_or(0) as isize;
                        }
                    }
                }
            }
        }
    }
    if chat_index < 0 {
        chat_index = 0;
    }
    if char_index < 0 {
        return json_response(
            StatusCode::NOT_FOUND,
            json!({ "error": format!("대상 캐릭터 '{}'의 인덱스를 찾지 못했습니다.", target.base_char_name) }),
            &headers,
        );
    }

    let (char_obj_res, chat_obj_res) = tokio::join!(
        state.rpc.invoke(
            pc_conn,
            pc_seen,
            "db.getCharacter",
            vec![json!(char_index)],
            Duration::from_secs(15),
        ),
        state.rpc.invoke(
            pc_conn,
            pc_seen,
            "db.getChat",
            vec![json!(char_index), json!(chat_index)],
            Duration::from_secs(15),
        )
    );
    let char_obj = char_obj_res.ok();
    let mut chat_obj = match chat_obj_res {
        Ok(v) if v.is_object() => v,
        _ => {
            return json_response(
                StatusCode::NOT_FOUND,
                json!({ "error": "대상 채팅방을 불러오지 못했습니다." }),
                &headers,
            );
        }
    };
    if !chat_obj.get("message").is_some_and(Value::is_array) {
        if let Some(obj) = chat_obj.as_object_mut() {
            obj.insert("message".into(), Value::Array(Vec::new()));
        }
    }

    let cur_msgs = chat_obj
        .get("message")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let existing_ids: BTreeSet<String> = cur_msgs
        .iter()
        .filter_map(|m| {
            m.get("chatId")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string)
        })
        .collect();
    let tail_start = cur_msgs.len().saturating_sub(20);
    let existing_digests: BTreeSet<String> = cur_msgs[tail_start..]
        .iter()
        .map(|m| {
            let role = m.get("role").and_then(Value::as_str).unwrap_or("");
            let data = m
                .get("data")
                .and_then(Value::as_str)
                .or_else(|| m.get("content").and_then(Value::as_str))
                .unwrap_or("");
            hash_chat_msg_digest(role, data)
        })
        .collect();

    let missing_turns: Vec<_> = target
        .turns
        .iter()
        .filter(|t| {
            let u_id = t.msg_chat_ids.first().map(String::as_str).unwrap_or("");
            let a_id = t.msg_chat_ids.get(1).map(String::as_str).unwrap_or("");
            let id_dup = (!u_id.is_empty() && existing_ids.contains(u_id))
                || (!a_id.is_empty() && existing_ids.contains(a_id));
            let u_dig = if t.raw_u.is_empty() {
                String::new()
            } else {
                hash_chat_msg_digest("user", &t.raw_u)
            };
            let a_dig = if t.raw_a.is_empty() {
                String::new()
            } else {
                hash_chat_msg_digest("char", &t.raw_a)
            };
            let dig_dup = !u_dig.is_empty()
                && !a_dig.is_empty()
                && existing_digests.contains(&u_dig)
                && existing_digests.contains(&a_dig);
            !id_dup && !dig_dup
        })
        .collect();

    let char_name_disp = char_obj
        .as_ref()
        .and_then(|c| c.get("name"))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .unwrap_or(&target.base_char_name)
        .to_string();
    let chat_name_disp = chat_obj
        .get("name")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
        .unwrap_or_else(|| format!("Chat {}", chat_index + 1));

    if body.get("dryRun").and_then(Value::as_bool) == Some(true) {
        let preview: Vec<Value> = missing_turns
            .iter()
            .map(|t| {
                json!({
                    "turnIdx": t.turn_idx,
                    "createdAt": t.created_at,
                    "userPreview": t.raw_u.chars().take(60).collect::<String>(),
                    "charPreview": t.raw_a.chars().take(60).collect::<String>(),
                })
            })
            .collect();
        return json_response(
            StatusCode::OK,
            json!({
                "ok": true,
                "dryRun": true,
                "arayaChatKey": araya_chat_key,
                "charIndex": char_index,
                "chatIndex": chat_index,
                "charName": char_name_disp,
                "chatName": chat_name_disp,
                "currentMessageCount": cur_msgs.len(),
                "currentTurnCount": compute_ua_turn_stats(cur_msgs).completed_turns,
                "appendTurnsCount": missing_turns.len(),
                "firstTurnIdx": missing_turns.first().map(|t| t.turn_idx),
                "lastTurnIdx": missing_turns.last().map(|t| t.turn_idx),
                "preview": preview,
            }),
            &headers,
        );
    }

    let mut appended_msgs = 0usize;
    let append_turns_count = missing_turns.len();
    if let Some(arr) = chat_obj.get_mut("message").and_then(Value::as_array_mut) {
        for t in missing_turns {
            let ts = if t.created_at > 0 {
                t.created_at
            } else {
                now_ms()
            };
            if !t.raw_u.is_empty() {
                let u_cid = t
                    .msg_chat_ids
                    .first()
                    .filter(|s| !s.is_empty())
                    .cloned()
                    .unwrap_or_else(new_uuid_v4);
                arr.push(json!({
                    "role": "user",
                    "data": t.raw_u,
                    "chatId": u_cid,
                    "time": ts,
                }));
                appended_msgs += 1;
            }
            if !t.raw_a.is_empty() {
                let a_cid = t
                    .msg_chat_ids
                    .get(1)
                    .filter(|s| !s.is_empty())
                    .cloned()
                    .unwrap_or_else(new_uuid_v4);
                arr.push(json!({
                    "role": "char",
                    "data": t.raw_a,
                    "chatId": a_cid,
                    "time": ts + 1,
                }));
                appended_msgs += 1;
            }
        }
    }

    let mut persisted_to_disk = true;
    if appended_msgs > 0 {
        let prev_ver = state.runtime.read().await.snapshot_version;
        let rpc_res = match state
            .rpc
            .invoke(
                pc_conn,
                pc_seen,
                "db.setChat",
                vec![json!(char_index), json!(chat_index), chat_obj.clone()],
                Duration::from_secs(20),
            )
            .await
        {
            Ok(v) => v,
            Err(e) => {
                return json_response(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    json!({ "error": e }),
                    &headers,
                );
            }
        };
        persisted_to_disk = rpc_res
            .get("persistedToDisk")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        state.chat_journal.write().await.record_commit(
            char_index,
            chat_index,
            &catalog,
            Some(&snap),
            char_obj.as_ref(),
            &chat_obj,
            "araya_recover",
            Some(&rpc_res),
        );
        state.wait_for_snapshot_bump(prev_ver, 320).await;
    }

    let final_msgs = chat_obj
        .get("message")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let (new_cat, new_snap, new_reroll) = {
        let rt = state.runtime.read().await;
        (
            rt.catalog.clone(),
            rt.base_snapshot
                .clone()
                .unwrap_or_else(|| rt.snapshot.clone()),
            rt.active_reroll.clone(),
        )
    };
    let chat_persistence = state
        .chat_journal
        .write()
        .await
        .build_public_persistence_state(&new_cat, Some(&new_snap), new_reroll.as_ref(), false);

    json_response(
        StatusCode::OK,
        json!({
            "ok": true,
            "dryRun": false,
            "arayaChatKey": araya_chat_key,
            "charIndex": char_index,
            "chatIndex": chat_index,
            "charName": char_name_disp,
            "chatName": chat_name_disp,
            "appendedTurns": append_turns_count,
            "appendedMessages": appended_msgs,
            "totalMessages": final_msgs.len(),
            "totalTurns": compute_ua_turn_stats(final_msgs).completed_turns,
            "persistedToDisk": persisted_to_disk,
            "needsPcOpen": appended_msgs > 0 && !persisted_to_disk,
            "chatPersistence": chat_persistence,
        }),
        &headers,
    )
}
