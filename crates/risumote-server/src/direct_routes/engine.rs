// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! Direct model turn execution (LLM call + cancellation).

#[allow(unused_imports)]
use super::*;

pub(crate) async fn call_non_stream_cancellable(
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

pub(crate) struct DirectModelTurnArgs<'a> {
    pub(crate) profile: &'a ModelProfile,
    pub(crate) preset: Option<&'a PresetData>,
    pub(crate) snap_val: &'a Value,
    pub(crate) prompt_snap: &'a PromptSnapshot,
    pub(crate) history_messages: &'a [ChatHistoryMessage],
    pub(crate) user_text: &'a str,
    pub(crate) final_msgs: &'a [Value],
    pub(crate) char_index: isize,
    pub(crate) chat_index: isize,
    pub(crate) source: &'a str,
}

pub(crate) async fn execute_direct_model_turn(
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
                call_mode: "otherAx".to_string(),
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
            call_mode: "model".to_string(),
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
                let preserves_aside =
                    !orig_lower.contains("<bianca-aside") || rep_lower.contains("<bianca-aside");
                if repaired.chars().count() >= (orig.chars().count() * 7) / 10
                    && preserves_hud
                    && preserves_araya
                    && preserves_img
                    && preserves_aside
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
