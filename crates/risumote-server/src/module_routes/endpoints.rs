// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! Trigger and module interaction endpoints.

#[allow(unused_imports)]
use super::*;

pub(crate) async fn fetch_pc_char_and_chat(
    state: &AppState,
    char_index: isize,
    chat_index: isize,
) -> (Option<Value>, Option<Value>) {
    let (pc_conn, pc_seen) = {
        let rt = state.runtime.read().await;
        (rt.pc_connected, rt.pc_last_seen)
    };
    if !state.rpc.is_connected(pc_conn, pc_seen) {
        return (None, None);
    }
    let (char_res, chat_res) = tokio::join!(
        state.rpc.invoke(
            pc_conn,
            pc_seen,
            "db.getCharacter",
            vec![json!(char_index)],
            Duration::from_secs(15)
        ),
        state.rpc.invoke(
            pc_conn,
            pc_seen,
            "db.getChat",
            vec![json!(char_index), json!(chat_index)],
            Duration::from_secs(15)
        )
    );
    (
        char_res.ok().filter(Value::is_object),
        chat_res.ok().filter(Value::is_object),
    )
}

pub async fn post_triggers_run(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    peer: PeerIp,
    body_bytes: bytes::Bytes,
) -> Response {
    if let Err(resp) = require_auth(&state, &headers, peer) {
        return resp;
    }
    let body: Value = if body_bytes.is_empty() {
        json!({})
    } else {
        match serde_json::from_slice(&body_bytes) {
            Ok(v) => v,
            Err(e) => {
                return json_response(
                    StatusCode::BAD_REQUEST,
                    json!({ "error": e.to_string() }),
                    &headers,
                );
            }
        }
    };

    let (snap_now, base_snap_now, catalog_now, pc_conn, pc_seen, prev_snap_ver) = {
        let rt = state.runtime.read().await;
        (
            rt.snapshot.clone(),
            rt.base_snapshot.clone(),
            rt.catalog.clone(),
            rt.pc_connected,
            rt.pc_last_seen,
            rt.snapshot_version,
        )
    };

    let char_index = parse_optional_isize(body.get("charIndex"))
        .or_else(|| parse_optional_isize(snap_now.get("charIndex")))
        .unwrap_or(-1);
    let chat_index = parse_optional_isize(body.get("chatIndex"))
        .or_else(|| parse_optional_isize(snap_now.get("chatIndex")))
        .unwrap_or(-1);
    let trigger = body
        .get("trigger")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    if trigger.is_empty() {
        return json_response(
            StatusCode::BAD_REQUEST,
            json!({ "error": "Missing trigger" }),
            &headers,
        );
    }
    let prompt_answers: Vec<String> = body
        .get("promptAnswers")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .map(|v| match v {
                    Value::String(s) => s.clone(),
                    Value::Null => String::new(),
                    other => other.to_string(),
                })
                .collect()
        })
        .unwrap_or_default();

    if state.rpc.is_connected(pc_conn, pc_seen) && char_index >= 0 && chat_index >= 0 {
        let (char_obj_opt, chat_obj_opt) =
            fetch_pc_char_and_chat(&state, char_index, chat_index).await;
        let use_plugins = state.plugins.has_enabled_plugins().await;
        if use_plugins {
            state.plugins.prepare_turn(char_index, chat_index).await;
            state
                .plugins
                .set_turn_objects(char_obj_opt.clone(), chat_obj_opt.clone())
                .await;
        }
        let persona_name = resolve_active_persona_name(base_snap_now.as_ref(), &catalog_now);
        let (_, persona_prompt) = module_persona_from_snap(&snap_now, None);

        let trig_res = state
            .modules
            .run_manual_trigger(ManualTriggerOptions {
                char_index,
                chat_index,
                char_obj: char_obj_opt.clone(),
                chat_obj: chat_obj_opt,
                modules_override: None,
                trigger_name: trigger.clone(),
                prompt_answers: prompt_answers.clone(),
                persona_name,
                persona_prompt,
            })
            .await;

        if trig_res.handled {
            if let Some(pause) = trig_res.pause {
                if use_plugins {
                    state.plugins.end_turn(false).await;
                }
                let trig_ev = state.runtime.read().await.last_trigger_event.clone();
                return json_response(
                    StatusCode::OK,
                    json!({
                        "ok": true,
                        "mode": "backend_instant",
                        "handled": true,
                        "pause": pause,
                        "triggerEvent": trig_ev,
                    }),
                    &headers,
                );
            }

            if let Some(ref updated_chat) = trig_res.chat_obj {
                let (conn_now, seen_now) = {
                    let rt = state.runtime.read().await;
                    (rt.pc_connected, rt.pc_last_seen)
                };
                if let Ok(rpc_res) = state
                    .rpc
                    .invoke(
                        conn_now,
                        seen_now,
                        "db.setChat",
                        vec![json!(char_index), json!(chat_index), updated_chat.clone()],
                        Duration::from_secs(20),
                    )
                    .await
                {
                    let (cat_now, snap_for_journal) = {
                        let rt = state.runtime.read().await;
                        (
                            rt.catalog.clone(),
                            rt.base_snapshot
                                .clone()
                                .unwrap_or_else(|| rt.snapshot.clone()),
                        )
                    };
                    state.chat_journal.write().await.record_commit(
                        char_index,
                        chat_index,
                        &cat_now,
                        Some(&snap_for_journal),
                        trig_res.char_obj.as_ref().or(char_obj_opt.as_ref()),
                        updated_chat,
                        "manual_trigger",
                        Some(&rpc_res),
                    );
                }

                let mut rt = state.runtime.write().await;
                let s_ci = rt.snapshot.get("charIndex").and_then(Value::as_i64);
                let s_chi = rt.snapshot.get("chatIndex").and_then(Value::as_i64);
                if s_ci == Some(char_index as i64) && s_chi == Some(chat_index as i64) {
                    sync_snap_vars_from_chat_obj(&mut rt.snapshot, updated_chat);
                }
                if let Some(ref mut base) = rt.base_snapshot {
                    let b_ci = base.get("charIndex").and_then(Value::as_i64);
                    let b_chi = base.get("chatIndex").and_then(Value::as_i64);
                    if b_ci == Some(char_index as i64) && b_chi == Some(chat_index as i64) {
                        sync_snap_vars_from_chat_obj(base, updated_chat);
                        rt.base_snapshot_seq += 1;
                    }
                }
            }

            if use_plugins {
                state.plugins.end_turn(false).await;
            }
            state.modules.invalidate_display_cache().await;
            state.wait_for_snapshot_bump(prev_snap_ver, 260).await;
            refresh_display_snapshot(&state).await;
            let rt = state.runtime.read().await;
            let light_snap = if rt.snapshot.is_object() {
                Some(to_light_client_snapshot(&rt.snapshot))
            } else {
                None
            };
            return json_response(
                StatusCode::OK,
                json!({
                    "ok": true,
                    "mode": "backend_instant",
                    "handled": true,
                    "pause": Value::Null,
                    "triggerEvent": rt.last_trigger_event,
                    "snapshotVersion": rt.snapshot_version,
                    "snapshot": light_snap,
                }),
                &headers,
            );
        }
        if use_plugins {
            state.plugins.end_turn(false).await;
        }
    }

    let mut rt = state.runtime.write().await;
    rt.queue_command(
        "run_trigger",
        json!({
            "charIndex": char_index,
            "chatIndex": chat_index,
            "trigger": trigger,
            "promptAnswers": prompt_answers,
        }),
        false,
    );
    json_response(
        StatusCode::OK,
        json!({ "ok": true, "mode": "queued", "handled": false }),
        &headers,
    )
}

pub async fn post_modules_interaction(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    peer: PeerIp,
    body_bytes: bytes::Bytes,
) -> Response {
    if let Err(resp) = require_auth(&state, &headers, peer) {
        return resp;
    }
    let body: Value = if body_bytes.is_empty() {
        json!({})
    } else {
        match serde_json::from_slice(&body_bytes) {
            Ok(v) => v,
            Err(e) => {
                return json_response(
                    StatusCode::BAD_REQUEST,
                    json!({ "error": e.to_string() }),
                    &headers,
                );
            }
        }
    };

    let (snap_now, base_snap_now, catalog_now, prev_notice_id) = {
        let rt = state.runtime.read().await;
        let nid = rt
            .last_trigger_event
            .as_ref()
            .and_then(|e| e.get("id"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        (
            rt.snapshot.clone(),
            rt.base_snapshot.clone(),
            rt.catalog.clone(),
            nid,
        )
    };

    let char_index = parse_optional_isize(body.get("charIndex"))
        .or_else(|| parse_optional_isize(snap_now.get("charIndex")))
        .unwrap_or(-1);
    let chat_index = parse_optional_isize(body.get("chatIndex"))
        .or_else(|| parse_optional_isize(snap_now.get("chatIndex")))
        .unwrap_or(-1);
    let kind = if body.get("kind").and_then(Value::as_str) == Some("form") {
        "form".to_string()
    } else {
        "button".to_string()
    };
    let code = body
        .get("code")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let key = body
        .get("key")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let form_values = body
        .get("formValues")
        .filter(|v| v.is_object())
        .cloned()
        .unwrap_or_else(|| json!({}));

    let (char_obj_opt, chat_obj_opt) = if char_index >= 0 && chat_index >= 0 {
        fetch_pc_char_and_chat(&state, char_index, chat_index).await
    } else {
        (None, None)
    };
    let use_plugins = state.plugins.has_enabled_plugins().await;
    if use_plugins {
        state.plugins.prepare_turn(char_index, chat_index).await;
        state
            .plugins
            .set_turn_objects(char_obj_opt.clone(), chat_obj_opt.clone())
            .await;
    }

    let persona_name = resolve_active_persona_name(base_snap_now.as_ref(), &catalog_now);
    let (_, persona_prompt) = module_persona_from_snap(&snap_now, None);

    let res_int = state
        .modules
        .run_interaction(InteractionOptions {
            char_index,
            chat_index,
            char_obj: char_obj_opt.clone(),
            chat_obj: chat_obj_opt,
            modules_override: None,
            persona_name,
            persona_prompt,
            kind,
            code,
            key,
            form_values,
        })
        .await;
    if use_plugins {
        state.plugins.end_turn(false).await;
    }

    if let Some(ref updated_chat) = res_int.chat_obj {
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
                    vec![json!(char_index), json!(chat_index), updated_chat.clone()],
                    Duration::from_secs(20),
                )
                .await
            {
                let (cat_now, snap_for_journal) = {
                    let rt = state.runtime.read().await;
                    (
                        rt.catalog.clone(),
                        rt.base_snapshot
                            .clone()
                            .unwrap_or_else(|| rt.snapshot.clone()),
                    )
                };
                state.chat_journal.write().await.record_commit(
                    char_index,
                    chat_index,
                    &cat_now,
                    Some(&snap_for_journal),
                    res_int.char_obj.as_ref().or(char_obj_opt.as_ref()),
                    updated_chat,
                    "module_interaction",
                    Some(&rpc_res),
                );
            }
        }

        let mut rt = state.runtime.write().await;
        let matches_base = rt.base_snapshot.as_ref().is_some_and(|b| {
            b.get("charIndex").and_then(Value::as_i64) == Some(char_index as i64)
                && b.get("chatIndex").and_then(Value::as_i64) == Some(chat_index as i64)
        });
        if matches_base {
            let mut next_chat_vars = Map::new();
            if let Some(ss) = updated_chat.get("scriptstate").and_then(Value::as_object) {
                for (vk, vv) in ss {
                    let clean_vk = vk.strip_prefix('$').unwrap_or(vk);
                    if !clean_vk.is_empty() && !vv.is_null() {
                        let str_v = match vv {
                            Value::String(s) => s.clone(),
                            Value::Bool(b) => b.to_string(),
                            Value::Number(n) => n.to_string(),
                            other => serde_json::to_string(other).unwrap_or_default(),
                        };
                        next_chat_vars.insert(clean_vk.to_string(), Value::String(str_v));
                    }
                }
            }

            if let Some(base_obj) = rt.base_snapshot.as_mut().and_then(Value::as_object_mut) {
                base_obj.insert("chatVariables".into(), Value::Object(next_chat_vars));
                if let Some(new_msgs) = updated_chat.get("message").and_then(Value::as_array) {
                    let prev_msgs = base_obj
                        .get("messages")
                        .and_then(Value::as_array)
                        .cloned()
                        .unwrap_or_default();
                    let preserved_head: Vec<Value> = prev_msgs
                        .iter()
                        .filter(|m| {
                            m.get("isFirstMessage").and_then(Value::as_bool) == Some(true)
                                || m.get("index").and_then(Value::as_i64).unwrap_or(0) < 0
                        })
                        .cloned()
                        .collect();
                    let mut by_idx: HashMap<i64, Value> = HashMap::new();
                    for m in &prev_msgs {
                        let is_first = m
                            .get("isFirstMessage")
                            .and_then(Value::as_bool)
                            .unwrap_or(false);
                        if !is_first {
                            if let Some(idx) =
                                m.get("index").and_then(Value::as_i64).filter(|&i| i >= 0)
                            {
                                by_idx.insert(idx, m.clone());
                            }
                        }
                    }
                    let mut next_base_msgs = preserved_head;
                    for (idx, cm) in new_msgs.iter().enumerate() {
                        let idx_i64 = idx as i64;
                        let cm_role = if cm.get("role").and_then(Value::as_str) == Some("user") {
                            "user"
                        } else {
                            "char"
                        };
                        let cm_data = cm.get("data").and_then(Value::as_str).unwrap_or("");
                        let cm_chat_id = cm.get("chatId").and_then(Value::as_str).unwrap_or("");
                        if let Some(mut existing) = by_idx.get(&idx_i64).cloned() {
                            let ex_raw = existing.get("raw").and_then(Value::as_str).unwrap_or("");
                            let ex_role =
                                existing.get("role").and_then(Value::as_str).unwrap_or("");
                            if ex_raw == cm_data && ex_role == cm_role {
                                if !cm_chat_id.is_empty()
                                    && existing
                                        .get("chatId")
                                        .and_then(Value::as_str)
                                        .unwrap_or("")
                                        .is_empty()
                                {
                                    if let Some(obj) = existing.as_object_mut() {
                                        obj.insert(
                                            "chatId".into(),
                                            Value::String(cm_chat_id.into()),
                                        );
                                    }
                                }
                                next_base_msgs.push(existing);
                                continue;
                            }
                        }
                        next_base_msgs.push(json!({
                            "index": idx,
                            "role": cm_role,
                            "raw": cm_data,
                            "html": cm_data,
                            "text": cm_data,
                            "images": [],
                            "chatId": cm_chat_id,
                        }));
                    }
                    base_obj.insert("messages".into(), Value::Array(next_base_msgs));
                    base_obj.insert("totalMessages".into(), json!(new_msgs.len()));
                }
            }
            if let Some(base_clone) = rt.base_snapshot.clone() {
                rt.base_snapshot_seq += 1;
                rt.snapshot = base_clone;
            }
        }
    }

    state.modules.invalidate_display_cache().await;
    refresh_display_snapshot(&state).await;

    let rt = state.runtime.read().await;
    let new_trigger_event = rt
        .last_trigger_event
        .as_ref()
        .filter(|ev| {
            ev.get("id")
                .and_then(Value::as_str)
                .is_some_and(|id| id != prev_notice_id)
        })
        .cloned();
    let light_snap = if rt.snapshot.is_object() {
        to_light_client_snapshot(&rt.snapshot)
    } else {
        rt.snapshot.clone()
    };

    json_response(
        StatusCode::OK,
        json!({
            "ok": true,
            "handled": res_int.handled,
            "triggerEvent": new_trigger_event,
            "snapshot": light_snap,
            "snapshotVersion": rt.snapshot_version,
        }),
        &headers,
    )
}
