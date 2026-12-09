// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! Prompt message preparation around plugin hooks.

#[allow(unused_imports)]
use super::*;

pub(crate) async fn try_fetch_pc_turn_objects(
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

pub(crate) fn apply_local_toggles_from_snap(chat_obj_opt: &mut Option<Value>, snap_val: &Value) {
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

pub(crate) fn json_to_prompt_message(v: &Value) -> PromptMessage {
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

pub(crate) async fn should_use_plugins(state: &AppState) -> bool {
    let (pc_conn, pc_seen) = {
        let rt = state.runtime.read().await;
        (rt.pc_connected, rt.pc_last_seen)
    };
    state.plugins.has_enabled_plugins().await || state.rpc.is_connected(pc_conn, pc_seen)
}

pub(crate) async fn build_body_intercepter(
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

pub(crate) async fn prepare_prompt_messages_pre_plugin(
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

pub(crate) fn finalize_prompt_messages_post_plugin(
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
pub(crate) async fn build_final_direct_messages(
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
