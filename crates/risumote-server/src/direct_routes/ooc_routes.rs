// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! OOC endpoints.

#[allow(unused_imports)]
use super::*;

// ======================= OOC Store & Drawer Endpoints =======================

#[derive(Debug, Deserialize)]
pub struct OocQuery {
    #[serde(rename = "charIndex")]
    pub char_index: Option<String>,
    #[serde(rename = "chatIndex")]
    pub chat_index: Option<String>,
}

pub(crate) async fn resolve_ooc_route_target(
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

pub(crate) fn legacy_turns_from_journal_or_snap(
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
            json!({ "error": "OOC 질문을 실행하려면 [모델/번역] 탭의 마루 프로바이더 허브에서 활성 모델을 먼저 설정해야 합니다." }),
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
