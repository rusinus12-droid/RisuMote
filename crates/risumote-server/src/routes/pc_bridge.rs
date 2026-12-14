// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! PC poll/RPC bridge and journal replay.

#[allow(unused_imports)]
use super::*;

pub(crate) async fn post_pc_poll(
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

    let externalized_snap = if let Some(snap) = body.get("snapshot").filter(|v| v.is_object()) {
        let mut assets = state.assets.write().await;
        Some(assets.externalize_snapshot(&state.asset_hmac_key, snap))
    } else {
        None
    };

    let mut rt = state.runtime.write().await;
    let now = now_ms();
    rt.pc_connected = true;
    rt.pc_last_seen = now;
    if let Some(bv) = body.get("bridgeVersion").and_then(|v| v.as_str()) {
        rt.bridge_version = bv.to_string();
    } else if rt.bridge_version.is_empty() {
        rt.bridge_version = "1.0.0".to_string();
    }
    rt.plugin_version = body
        .get("pluginVersion")
        .and_then(|v| v.as_str())
        .map(|s| s.chars().take(32).collect());
    rt.generating = body
        .get("generating")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);

    if rt.native_request_dispatched && !rt.generating {
        rt.native_request_pending_since = 0;
        rt.native_request_dispatched = false;
        let is_native_reroll = rt
            .active_reroll
            .as_ref()
            .and_then(|v| v.get("mode"))
            .and_then(|v| v.as_str())
            == Some("native");
        if is_native_reroll {
            if let Some(ar) = rt.active_reroll.take() {
                let ci = ar.get("charIndex").and_then(|v| v.as_i64()).unwrap_or(-1);
                let chi = ar.get("chatIndex").and_then(|v| v.as_i64()).unwrap_or(-1);
                rt.last_completed_reroll = Some(json!({
                    "charIndex": ci,
                    "chatIndex": chi,
                    "at": now,
                }));
            }
        }
    }

    if let Some(cat) = body.get("catalog").filter(|v| !v.is_null()) {
        rt.catalog = cat.clone();
        rt.catalog_version += 1;
    }

    let mut bumped_snapshot = false;
    let mut rebuild_seq: Option<u64> = None;
    if let Some(ext_snap) = externalized_snap {
        rt.base_snapshot_seq += 1;
        rebuild_seq = Some(rt.base_snapshot_seq);
        rt.base_snapshot = Some(ext_snap.clone());
        rt.snapshot = ext_snap;
        rt.snapshot_version += 1;
        bumped_snapshot = true;
    }

    let journal_commits: Vec<Value> = body
        .get("journalCommits")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();

    let reconcile_cat = if body.get("catalog").is_some_and(|v| !v.is_null())
        || bumped_snapshot
        || body.get("unpersistedChars").is_some_and(Value::is_array)
        || body.get("pcCharIndex").is_some_and(Value::is_number)
        || !journal_commits.is_empty()
    {
        Some((
            rt.catalog.clone(),
            rt.base_snapshot
                .clone()
                .unwrap_or_else(|| rt.snapshot.clone()),
            rt.active_reroll.clone(),
        ))
    } else {
        None
    };

    if let Some(tev) = body.get("triggerEvent").filter(|v| !v.is_null()) {
        rt.last_trigger_event = Some(tev.clone());
    }

    let chars_empty = rt
        .catalog
        .get("characters")
        .and_then(|v| v.as_array())
        .map(|a| a.is_empty())
        .unwrap_or(true);
    let snap_idx_invalid = rt
        .snapshot
        .get("charIndex")
        .and_then(|v| v.as_i64())
        .map(|n| n < 0)
        .unwrap_or(true);
    let need_full_sync = chars_empty || snap_idx_invalid;

    rt.prune_command_queue(now);
    let inline_rpc_calls = state.rpc.take_inline_calls(64);
    let supports_batch = body
        .get("supportsBatchCommands")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);

    let resp_json = if supports_batch {
        let mut commands = Vec::new();
        while commands.len() < 10 {
            let Some(cmd) = rt.command_queue.pop_front() else {
                break;
            };
            let is_native_gen = cmd.cmd_type == "send_chat" || cmd.cmd_type == "reroll_message";
            commands.push(serde_json::to_value(&cmd).unwrap_or(Value::Null));
            if is_native_gen {
                rt.native_request_dispatched = true;
                if rt.native_request_pending_since == 0 {
                    rt.native_request_pending_since = now;
                }
                break;
            }
        }
        let first_cmd = commands.first().cloned().unwrap_or(Value::Null);
        json!({
            "ok": true,
            "command": first_cmd,
            "commands": commands,
            "rpcCalls": inline_rpc_calls,
            "supportsHostRpc": true,
            "needFullSync": need_full_sync,
            "relayVersion": state.relay_version,
        })
    } else {
        let next_cmd = rt.command_queue.pop_front();
        if let Some(ref cmd) = next_cmd {
            if cmd.cmd_type == "send_chat" || cmd.cmd_type == "reroll_message" {
                rt.native_request_dispatched = true;
                if rt.native_request_pending_since == 0 {
                    rt.native_request_pending_since = now;
                }
            }
        }
        json!({
            "ok": true,
            "command": next_cmd,
            "rpcCalls": inline_rpc_calls,
            "supportsHostRpc": true,
            "needFullSync": need_full_sync,
            "relayVersion": state.relay_version,
        })
    };

    drop(rt);
    if let Some(seq) = rebuild_seq {
        state.plugins.invalidate_read_cache().await;
        let st_bg = state.clone();
        let mut jh = tokio::spawn(async move {
            let _running = st_bg.surface_refresh.running.lock().await;
            rebuild_displayed_snapshot(&st_bg, seq).await
        });
        let timed_out_res = tokio::select! {
            res = &mut jh => Some(res),
            _ = tokio::time::sleep(Duration::from_millis(4500)) => None,
        };
        match timed_out_res {
            Some(Ok(true)) => {
                state.runtime.write().await.snapshot_version += 1;
                state.snapshot_notify.notify_waiters();
            }
            Some(_) => {}
            None => {
                let st_notify = state.clone();
                tokio::spawn(async move {
                    if let Ok(true) = jh.await {
                        st_notify.runtime.write().await.snapshot_version += 1;
                        st_notify.snapshot_notify.notify_waiters();
                    }
                });
            }
        }
    }
    if let Some((rec_cat, rec_snap, rec_reroll)) = reconcile_cat {
        let pc_ci = body
            .get("pcCharIndex")
            .and_then(Value::as_i64)
            .map(|n| n as isize);
        let pc_cid = body.get("pcCharId").and_then(Value::as_str);
        let unpersisted = body.get("unpersistedChars");
        {
            let mut journal = state.chat_journal.write().await;
            for jc in &journal_commits {
                let Some(chat_obj) = jc
                    .get("chatObj")
                    .filter(|v| v.is_object() && v.get("message").is_some_and(Value::is_array))
                else {
                    continue;
                };
                let ci = json_val_to_i64(jc.get("charIndex")).unwrap_or(-1) as isize;
                let chi = json_val_to_i64(jc.get("chatIndex")).unwrap_or(-1) as isize;
                let cha_id = jc.get("chaId").and_then(Value::as_str).unwrap_or("").trim();
                let char_name = jc
                    .get("charName")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim();
                let source = jc
                    .get("source")
                    .and_then(Value::as_str)
                    .unwrap_or("pc_journal_commit");
                let persisted = jc
                    .get("persistedToDisk")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let char_hint = json!({
                    "chaId": cha_id,
                    "name": char_name,
                });
                let rpc_hint = json!({
                    "chaId": cha_id,
                    "charName": char_name,
                    "persistedToDisk": persisted,
                });
                journal.record_commit(
                    ci,
                    chi,
                    &rec_cat,
                    Some(&rec_snap),
                    Some(&char_hint),
                    chat_obj,
                    source,
                    Some(&rpc_hint),
                );
            }
            journal.reconcile_with_pc(
                &rec_cat,
                Some(&rec_snap),
                pc_ci,
                pc_cid,
                unpersisted,
                rec_reroll.as_ref(),
            );
        }
        flush_pending_auto_replays(state.clone());
    }
    if bumped_snapshot {
        state.snapshot_notify.notify_waiters();
    }

    json_response(StatusCode::OK, resp_json, &headers)
}

pub struct JournalReplayOutcome {
    pub rpc_res: Value,
    pub char_index: isize,
    pub chat_index: isize,
    pub restored_count: usize,
}

pub enum JournalReplayError {
    Skipped(&'static str),
    Conflict { cur_len: usize, j_len: usize },
    Rpc(String),
}

pub async fn replay_or_restore_journal_entry(
    state: &Arc<AppState>,
    entry: &JournalEntry,
    catalog: &Value,
    is_auto_replay: bool,
    force: bool,
) -> Result<JournalReplayOutcome, JournalReplayError> {
    let (char_index, chat_index) = ChatJournalStore::resolve_target_indices(entry, catalog);
    if char_index < 0 {
        return Err(JournalReplayError::Skipped("invalid_indices"));
    }
    let j_msgs = entry
        .chat_obj
        .get("message")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let has_explicit_uuid = is_explicit_chat_uuid(&entry.chat_id);

    let try_existing_slot = |target_chat_idx: isize| {
        let state = state.clone();
        let entry = entry.clone();
        async move {
            let (pc_conn, pc_seen) = {
                let rt = state.runtime.read().await;
                (rt.pc_connected, rt.pc_last_seen)
            };
            let current_chat = state
                .rpc
                .invoke(
                    pc_conn,
                    pc_seen,
                    "db.getChat",
                    vec![json!(char_index), json!(target_chat_idx)],
                    Duration::from_secs(15),
                )
                .await
                .map_err(JournalReplayError::Rpc)?;

            let cur_id = current_chat
                .get("id")
                .and_then(Value::as_str)
                .map(str::trim)
                .unwrap_or("");
            if has_explicit_uuid && cur_id != entry.chat_id.trim() {
                return Ok(None);
            }
            if !has_explicit_uuid && is_explicit_chat_uuid(cur_id) {
                return Ok(None);
            }

            let pc_msgs = current_chat
                .get("message")
                .and_then(Value::as_array)
                .map(Vec::as_slice)
                .unwrap_or(&[]);
            let j_len = entry
                .chat_obj
                .get("message")
                .and_then(Value::as_array)
                .map_or(0, Vec::len);
            if is_auto_replay {
                let j_slice = entry
                    .chat_obj
                    .get("message")
                    .and_then(Value::as_array)
                    .map(Vec::as_slice)
                    .unwrap_or(&[]);
                if !is_strict_prefix_messages(pc_msgs, j_slice) {
                    return Err(JournalReplayError::Skipped("diverged"));
                }
            } else if !force && pc_msgs.len() >= j_len && j_len > 0 {
                return Err(JournalReplayError::Conflict {
                    cur_len: pc_msgs.len(),
                    j_len,
                });
            }

            let restored_count = j_len.saturating_sub(pc_msgs.len());
            let (pc_conn2, pc_seen2) = {
                let rt = state.runtime.read().await;
                (rt.pc_connected, rt.pc_last_seen)
            };
            let rpc_res = state
                .rpc
                .invoke(
                    pc_conn2,
                    pc_seen2,
                    "db.setChat",
                    vec![
                        json!(char_index),
                        json!(target_chat_idx),
                        entry.chat_obj.clone(),
                    ],
                    Duration::from_secs(20),
                )
                .await
                .map_err(JournalReplayError::Rpc)?;
            Ok(Some(JournalReplayOutcome {
                rpc_res,
                char_index,
                chat_index: target_chat_idx,
                restored_count,
            }))
        }
    };

    if chat_index >= 0 {
        if let Some(outcome) = try_existing_slot(chat_index).await? {
            return Ok(outcome);
        }
    }

    // Chat/branch is absent on PC (or slot held a different UUID): re-insert via db.setCharacter
    // so we never overwrite another chat room at chats[0].
    let (pc_conn_char, pc_seen_char) = {
        let rt = state.runtime.read().await;
        (rt.pc_connected, rt.pc_last_seen)
    };
    let mut char_obj = state
        .rpc
        .invoke(
            pc_conn_char,
            pc_seen_char,
            "db.getCharacter",
            vec![json!(char_index)],
            Duration::from_secs(15),
        )
        .await
        .map_err(JournalReplayError::Rpc)?;
    let Some(char_map) = char_obj.as_object_mut() else {
        return Err(JournalReplayError::Rpc(
            "PC 캐릭터 데이터를 불러오지 못했습니다.".to_string(),
        ));
    };
    if !char_map.get("chats").is_some_and(Value::is_array) {
        char_map.insert("chats".into(), Value::Array(Vec::new()));
    }
    let existing_idx = if has_explicit_uuid {
        char_map
            .get("chats")
            .and_then(Value::as_array)
            .and_then(|chats| {
                chats.iter().position(|c| {
                    c.get("id")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .is_some_and(|id| id == entry.chat_id.trim())
                })
            })
    } else {
        None
    };
    if let Some(found_idx) = existing_idx {
        if let Some(outcome) = try_existing_slot(found_idx as isize).await? {
            return Ok(outcome);
        }
    }

    let mut branch_obj = entry.chat_obj.clone();
    if let Some(bm) = branch_obj.as_object_mut() {
        if has_explicit_uuid
            && bm
                .get("id")
                .and_then(Value::as_str)
                .map(str::trim)
                .unwrap_or("")
                .is_empty()
        {
            bm.insert("id".into(), Value::String(entry.chat_id.clone()));
        }
        if bm
            .get("name")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("")
            .is_empty()
            && !entry.chat_name.trim().is_empty()
        {
            bm.insert("name".into(), Value::String(entry.chat_name.clone()));
        }
    }
    let new_chat_idx = {
        let chats = char_map
            .get_mut("chats")
            .and_then(Value::as_array_mut)
            .expect("chats array ensured");
        chats.push(branch_obj);
        (chats.len() - 1) as isize
    };
    if char_map
        .get("chatPage")
        .and_then(Value::as_i64)
        .is_none_or(|p| p < 0)
    {
        char_map.insert("chatPage".into(), json!(new_chat_idx));
    }

    let (pc_conn_set, pc_seen_set) = {
        let rt = state.runtime.read().await;
        (rt.pc_connected, rt.pc_last_seen)
    };
    let rpc_res = state
        .rpc
        .invoke(
            pc_conn_set,
            pc_seen_set,
            "db.setCharacter",
            vec![json!(char_index), char_obj],
            Duration::from_secs(20),
        )
        .await
        .map_err(JournalReplayError::Rpc)?;
    Ok(JournalReplayOutcome {
        rpc_res,
        char_index,
        chat_index: new_chat_idx,
        restored_count: j_msgs.len(),
    })
}

pub fn flush_pending_auto_replays(state: Arc<AppState>) {
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(15)).await;
        let _guard = state.auto_replay_lock.lock().await;
        let (pc_conn, pc_seen, is_gen) = {
            let rt = state.runtime.read().await;
            (
                rt.pc_connected,
                rt.pc_last_seen,
                rt.generating || rt.direct_generating,
            )
        };
        if !state.rpc.is_connected(pc_conn, pc_seen) || is_gen {
            return;
        }
        let candidates = state
            .chat_journal
            .write()
            .await
            .collect_auto_replay_candidates(is_gen);
        for (key, entry, _) in candidates {
            let (cur_is_gen, cat) = {
                let rt = state.runtime.read().await;
                (rt.generating || rt.direct_generating, rt.catalog.clone())
            };
            let active_on_pc = {
                let j = state.chat_journal.read().await;
                !j.pc_char_id.is_empty() && j.pc_char_id == entry.cha_id
            };
            if cur_is_gen || active_on_pc {
                state
                    .chat_journal
                    .write()
                    .await
                    .finish_auto_replay_failure(&key, None, false);
                continue;
            }
            match replay_or_restore_journal_entry(&state, &entry, &cat, true, false).await {
                Ok(outcome) => {
                    state.plugins.invalidate_read_cache().await;
                    let persisted_to_disk = outcome
                        .rpc_res
                        .get("persistedToDisk")
                        .and_then(Value::as_bool)
                        .unwrap_or(false);
                    let mut journal = state.chat_journal.write().await;
                    journal.set_entry_chat_index(&key, outcome.char_index, outcome.chat_index);
                    journal.finish_auto_replay_success(
                        &key,
                        persisted_to_disk,
                        outcome.restored_count,
                    );
                    drop(journal);
                    state.runtime.write().await.snapshot_version += 1;
                    state.snapshot_notify.notify_waiters();
                }
                Err(JournalReplayError::Skipped(reason)) => {
                    state.chat_journal.write().await.finish_auto_replay_failure(
                        &key,
                        Some(reason),
                        false,
                    );
                }
                Err(JournalReplayError::Conflict { .. }) => {
                    state
                        .chat_journal
                        .write()
                        .await
                        .finish_auto_replay_failure(&key, None, false);
                }
                Err(JournalReplayError::Rpc(_)) => {
                    state
                        .chat_journal
                        .write()
                        .await
                        .finish_auto_replay_failure(&key, None, true);
                }
            }
        }
    });
}

pub(crate) async fn post_pc_rpc_wait(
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

    {
        let mut rt = state.runtime.write().await;
        rt.pc_connected = true;
        rt.pc_last_seen = now_ms();
    }
    let first_sync = state.rpc.mark_client_active();
    let has_pending_rollbacks = !state.chat_journal.read().await.rollbacks_by_key.is_empty();
    if first_sync || has_pending_rollbacks {
        flush_pending_auto_replays(state.clone());
    }
    {
        let st = state.clone();
        tokio::spawn(async move {
            if first_sync {
                if st.plugins.sync_pc_plugins().await.is_ok() {
                    crate::module_routes::refresh_display_snapshot(&st).await;
                }
                let _ = st.plugins.flush_dirty_store_ops().await;
                let _ = st.plugins.reload_maru().await;
            } else {
                let _ = st.plugins.flush_dirty_store_ops().await;
            }
        });
    }

    let raw_timeout = body
        .get("timeoutMs")
        .and_then(|v| v.as_u64())
        .unwrap_or(crate::constants::PC_RPC_WAIT_DEFAULT_MS);
    let timeout_ms = raw_timeout.clamp(
        crate::constants::PC_RPC_WAIT_MIN_MS,
        crate::constants::PC_RPC_WAIT_MAX_MS,
    );
    let calls = state.rpc.wait_for_calls(timeout_ms).await;

    json_response(
        StatusCode::OK,
        json!({ "ok": true, "calls": calls }),
        &headers,
    )
}

pub(crate) async fn post_pc_rpc_result(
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

    {
        let mut rt = state.runtime.write().await;
        rt.pc_connected = true;
        rt.pc_last_seen = now_ms();
    }
    let _ = state.rpc.mark_client_active();

    let results = body
        .get("results")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    state.rpc.deliver_results(results);

    json_response(StatusCode::OK, json!({ "ok": true }), &headers)
}
