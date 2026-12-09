// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! Chat journal endpoints (status/restore/dismiss/ARAYA recovery).

#[allow(unused_imports)]
use super::*;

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
