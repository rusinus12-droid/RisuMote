// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! Direct chat/reroll/OOC turn runners and run lifecycle.

#[allow(unused_imports)]
use super::*;

pub(crate) async fn run_direct_remote_chat(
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
            DirectTurnError::Msg(
                "마루 프로바이더 허브에 활성화된 모델이 없습니다. [모델/번역] 탭에서 마루 모델을 설정·선택해 주세요.".into(),
            )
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

pub(crate) async fn run_direct_remote_reroll(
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
            DirectTurnError::Msg(
                "마루 프로바이더 허브에 활성화된 모델이 없습니다. [모델/번역] 탭에서 마루 모델을 설정·선택해 주세요.".into(),
            )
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

pub(crate) struct DirectOocTurnArgs {
    pub(crate) run_id: String,
    pub(crate) cancel_rx: watch::Receiver<bool>,
    pub(crate) char_index: isize,
    pub(crate) chat_index: isize,
    pub(crate) question: String,
    pub(crate) persona_mode: String,
    pub(crate) source: String,
    pub(crate) snap_val: Value,
}

pub(crate) async fn run_direct_ooc_turn(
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
                "OOC 질문을 실행하려면 [모델/번역] 탭의 마루 프로바이더 허브에서 활성 모델을 먼저 설정해야 합니다."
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

pub(crate) struct DirectRunCleanupGuard {
    pub(crate) state: Arc<AppState>,
    pub(crate) run_id: String,
    pub(crate) kind: String,
    pub(crate) reroll_indices: Option<(isize, isize)>,
    pub(crate) disarmed: bool,
}

impl DirectRunCleanupGuard {
    pub(crate) fn disarm(mut self) {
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

pub(crate) async fn try_start_direct_run(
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

pub(crate) async fn finish_direct_run(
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
