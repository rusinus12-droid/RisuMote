// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! Chat send/cancel/reroll endpoints.

#[allow(unused_imports)]
use super::*;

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
        text = risumote_core::bootstrap::empty_input_continue_text().to_string();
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
