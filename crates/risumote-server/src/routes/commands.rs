// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! Remote command endpoint.

#[allow(unused_imports)]
use super::*;

pub(crate) async fn post_command(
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

    let cmd_type = body
        .get("type")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    if cmd_type.is_empty() {
        return json_response(
            StatusCode::BAD_REQUEST,
            json!({ "error": "Missing command type" }),
            &headers,
        );
    }

    if matches!(
        cmd_type.as_str(),
        "toggle_module"
            | "set_chat_modules"
            | "set_char_modules"
            | "select_chat"
            | "select_char"
            | "select_target"
    ) {
        state.modules.invalidate_display_cache().await;
    }

    let payload = body
        .get("payload")
        .cloned()
        .unwrap_or_else(|| Value::Object(Map::new()));

    match cmd_type.as_str() {
        "dismiss_pc_alert" => {
            let ev_id = payload
                .get("eventId")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            let mut rt = state.runtime.write().await;
            let should_clear = rt.last_trigger_event.as_ref().is_some_and(|ev| {
                ev_id.is_empty()
                    || ev.get("id").and_then(|v| v.as_str()) == Some(ev_id)
                    || ev.get("source").and_then(|v| v.as_str()) == Some("pc_alert")
            });
            if should_clear {
                rt.last_trigger_event = None;
            }
        }
        "ack_trigger_event" => {
            let ev_id = payload
                .get("eventId")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            let mut rt = state.runtime.write().await;
            let should_clear = rt.last_trigger_event.as_ref().is_some_and(|ev| {
                ev_id.is_empty() || ev.get("id").and_then(|v| v.as_str()) == Some(ev_id)
            });
            if should_clear {
                rt.last_trigger_event = None;
            }
            return json_response(StatusCode::OK, json!({ "ok": true }), &headers);
        }
        "set_custom_toggle" => {
            if let Some(p) = payload.as_object() {
                let key = p
                    .get("key")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .trim()
                    .to_string();
                let scope = p.get("scope").and_then(|v| v.as_str()).unwrap_or("global");
                if !key.is_empty() {
                    let full_key = if key.starts_with("toggle_") {
                        key
                    } else {
                        format!("toggle_{key}")
                    };
                    let str_val = match p.get("value") {
                        None | Some(Value::Null) => String::new(),
                        Some(Value::String(s)) => s.clone(),
                        Some(other) => other.to_string(),
                    };
                    if scope != "local" {
                        {
                            let mut cfg = state.config.write().await;
                            if str_val.is_empty() {
                                cfg.remote_toggle_values.remove(&full_key);
                            } else {
                                cfg.remote_toggle_values
                                    .insert(full_key.clone(), str_val.clone());
                            }
                        }
                        state.persist_config().await;
                        let mut rt = state.runtime.write().await;
                        let set_in_snap = |snap: &mut Value| {
                            if let Some(obj) = snap.as_object_mut() {
                                if !obj.get("globalToggleValues").is_some_and(|v| v.is_object()) {
                                    obj.insert(
                                        "globalToggleValues".to_string(),
                                        Value::Object(Map::new()),
                                    );
                                }
                                if let Some(gt) = obj
                                    .get_mut("globalToggleValues")
                                    .and_then(|v| v.as_object_mut())
                                {
                                    if str_val.is_empty() {
                                        gt.remove(&full_key);
                                    } else {
                                        gt.insert(full_key.clone(), Value::String(str_val.clone()));
                                    }
                                }
                            }
                        };
                        set_in_snap(&mut rt.snapshot);
                        if let Some(ref mut base) = rt.base_snapshot {
                            set_in_snap(base);
                        }
                        rt.snapshot_version += 1;
                    } else {
                        let p_ci = json_val_to_i64(p.get("charIndex"));
                        let p_chi = json_val_to_i64(p.get("chatIndex"));
                        let mut rt = state.runtime.write().await;
                        let set_local = |snap: &mut Value| {
                            let Some(obj) = snap.as_object_mut() else {
                                return;
                            };
                            let s_ci = json_val_to_i64(obj.get("charIndex"));
                            let s_chi = json_val_to_i64(obj.get("chatIndex"));
                            if p_ci.is_some() && p_ci == s_ci && p_chi.is_some() && p_chi == s_chi {
                                obj.insert(
                                    "useLocallySetGlobalVariables".to_string(),
                                    Value::Bool(true),
                                );
                                if !obj.get("localToggleValues").is_some_and(|v| v.is_object()) {
                                    obj.insert(
                                        "localToggleValues".to_string(),
                                        Value::Object(Map::new()),
                                    );
                                }
                                if let Some(lt) = obj
                                    .get_mut("localToggleValues")
                                    .and_then(|v| v.as_object_mut())
                                {
                                    if str_val.is_empty() {
                                        lt.remove(&full_key);
                                    } else {
                                        lt.insert(full_key.clone(), Value::String(str_val.clone()));
                                    }
                                }
                            }
                        };
                        set_local(&mut rt.snapshot);
                        if let Some(ref mut base) = rt.base_snapshot {
                            set_local(base);
                        }
                        rt.snapshot_version += 1;
                    }
                    crate::module_routes::schedule_surface_refresh(&state, 50, false);
                }
            }
        }
        "truncate_chat" => {
            let mut rt = state.runtime.write().await;
            if rt.direct_generating || rt.generating {
                return json_response(
                    StatusCode::CONFLICT,
                    json!({ "error": "응답 생성 중에는 롤백할 수 없습니다. 생성이 끝난 뒤 다시 시도해 주세요." }),
                    &headers,
                );
            }
            let msg_index = payload.get("msgIndex").and_then(|v| v.as_i64());
            let Some(keep_up_to) = msg_index.filter(|&n| n >= 0) else {
                return json_response(
                    StatusCode::BAD_REQUEST,
                    json!({ "error": "롤백 기준 메시지가 올바르지 않습니다." }),
                    &headers,
                );
            };
            let p_ci = json_val_to_i64(payload.get("charIndex"));
            let p_chi = json_val_to_i64(payload.get("chatIndex"));
            let mut bumped = false;
            let truncate_snap = |snap: &mut Value| -> bool {
                let Some(obj) = snap.as_object_mut() else {
                    return false;
                };
                if p_ci != json_val_to_i64(obj.get("charIndex"))
                    || p_chi != json_val_to_i64(obj.get("chatIndex"))
                {
                    return false;
                }
                if let Some(msgs) = obj.get_mut("messages").and_then(|v| v.as_array_mut()) {
                    msgs.retain(|m| {
                        let idx = m.get("index").and_then(|v| v.as_i64()).unwrap_or(-1);
                        idx <= keep_up_to
                    });
                }
                if let Some(total) = obj.get("totalMessages").and_then(|v| v.as_i64()) {
                    obj.insert(
                        "totalMessages".to_string(),
                        json!(total.min(keep_up_to + 1)),
                    );
                }
                true
            };
            if truncate_snap(&mut rt.snapshot) {
                bumped = true;
            }
            if let Some(ref mut base) = rt.base_snapshot {
                truncate_snap(base);
            }
            if bumped {
                rt.snapshot_version += 1;
            }
            let cat_copy = rt.catalog.clone();
            let snap_copy = rt
                .base_snapshot
                .clone()
                .unwrap_or_else(|| rt.snapshot.clone());
            drop(rt);
            state.chat_journal.write().await.apply_local_command(
                "truncate_chat",
                &payload,
                &cat_copy,
                Some(&snap_copy),
            );
            if let (Some(ci), Some(chi)) = (p_ci.filter(|&n| n >= 0), p_chi.filter(|&n| n >= 0)) {
                let meta = state.ooc_store.read().await.resolve_room_meta(
                    ci as isize,
                    chi as isize,
                    &cat_copy,
                    Some(&snap_copy),
                    None,
                    None,
                );
                state.chat_journal.write().await.dismiss_araya_for_char(
                    &meta.cha_id,
                    &meta.char_name,
                    &cat_copy,
                );
            }
        }
        "delete_message" | "edit_message" => {
            let (cat_copy, snap_copy) = {
                let rt = state.runtime.read().await;
                (
                    rt.catalog.clone(),
                    rt.base_snapshot
                        .clone()
                        .unwrap_or_else(|| rt.snapshot.clone()),
                )
            };
            state.chat_journal.write().await.apply_local_command(
                &cmd_type,
                &payload,
                &cat_copy,
                Some(&snap_copy),
            );
            if cmd_type == "delete_message" {
                if let (Some(ci), Some(chi)) = (
                    json_val_to_i64(payload.get("charIndex")).filter(|&n| n >= 0),
                    json_val_to_i64(payload.get("chatIndex")).filter(|&n| n >= 0),
                ) {
                    let meta = state.ooc_store.read().await.resolve_room_meta(
                        ci as isize,
                        chi as isize,
                        &cat_copy,
                        Some(&snap_copy),
                        None,
                        None,
                    );
                    state.chat_journal.write().await.dismiss_araya_for_char(
                        &meta.cha_id,
                        &meta.char_name,
                        &cat_copy,
                    );
                }
            }
        }
        "delete_chat" => {
            if let (Some(c_idx), Some(ch_idx)) = (
                json_val_to_i64(payload.get("charIndex")).filter(|&n| n >= 0),
                json_val_to_i64(payload.get("chatIndex")).filter(|&n| n >= 0),
            ) {
                let (cat_copy, snap_copy) = {
                    let rt = state.runtime.read().await;
                    (
                        rt.catalog.clone(),
                        rt.base_snapshot
                            .clone()
                            .unwrap_or_else(|| rt.snapshot.clone()),
                    )
                };
                let meta = state.ooc_store.read().await.resolve_room_meta(
                    c_idx as isize,
                    ch_idx as isize,
                    &cat_copy,
                    Some(&snap_copy),
                    None,
                    None,
                );
                let req_chat_id = payload
                    .get("chatId")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty());
                let drop_chat_id = req_chat_id.unwrap_or(&meta.chat_id);
                state
                    .chat_journal
                    .write()
                    .await
                    .drop_chat(&meta.cha_id, drop_chat_id);
                state
                    .ooc_store
                    .write()
                    .await
                    .drop_chat(&meta.cha_id, drop_chat_id);
            }
        }
        "select_target" => {
            if let Some(p) = payload.as_object() {
                if let Some(c_idx) = json_val_to_i64(p.get("charIndex")).filter(|&n| n >= 0) {
                    let ch_idx = json_val_to_i64(p.get("chatIndex"))
                        .map(|n| n.max(0))
                        .unwrap_or(0);
                    let (pc_conn, pc_seen, prev_ver) = {
                        let mut rt = state.runtime.write().await;
                        rt.command_queue
                            .retain(|c| c.cmd_type != "select_target" && c.cmd_type != "sync_all");
                        (rt.pc_connected, rt.pc_last_seen, rt.snapshot_version)
                    };
                    if state.rpc.is_connected(pc_conn, pc_seen)
                        && state
                            .rpc
                            .invoke(
                                pc_conn,
                                pc_seen,
                                "bridge.selectTarget",
                                vec![json!(c_idx), json!(ch_idx)],
                                Duration::from_secs(2),
                            )
                            .await
                            .is_ok()
                    {
                        let deadline = tokio::time::Instant::now() + Duration::from_millis(1200);
                        loop {
                            let matched = {
                                let rt = state.runtime.read().await;
                                json_val_to_i64(rt.snapshot.get("charIndex")) == Some(c_idx)
                                    && json_val_to_i64(rt.snapshot.get("chatIndex")) == Some(ch_idx)
                            };
                            if matched {
                                break;
                            }
                            let now = tokio::time::Instant::now();
                            if now >= deadline {
                                break;
                            }
                            let cur_ver = state.runtime.read().await.snapshot_version;
                            let step = (deadline - now).min(Duration::from_millis(400));
                            if !wait_for_snapshot_bump(&state, prev_ver.max(cur_ver), step).await {
                                break;
                            }
                        }
                        let rt = state.runtime.read().await;
                        let matched = json_val_to_i64(rt.snapshot.get("charIndex")) == Some(c_idx)
                            && json_val_to_i64(rt.snapshot.get("chatIndex")) == Some(ch_idx);
                        if matched {
                            return json_response(
                                StatusCode::OK,
                                json!({
                                    "ok": true,
                                    "fastSwitch": true,
                                    "snapshot": to_light_client_snapshot(&rt.snapshot),
                                    "snapshotVersion": rt.snapshot_version,
                                }),
                                &headers,
                            );
                        }
                        return json_response(
                            StatusCode::OK,
                            json!({ "ok": true, "fastSwitch": true }),
                            &headers,
                        );
                    }
                    let mut rt = state.runtime.write().await;
                    rt.queue_command(
                        "select_target",
                        json!({ "charIndex": c_idx, "chatIndex": ch_idx }),
                        true,
                    );
                    return json_response(StatusCode::OK, json!({ "ok": true }), &headers);
                }
            }
        }
        _ => {}
    }

    let mut rt = state.runtime.write().await;
    rt.queue_command(&cmd_type, payload, false);
    json_response(StatusCode::OK, json!({ "ok": true }), &headers)
}
