// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! History mode normalization and trimming.

#[allow(unused_imports)]
use super::*;

/// Selects history turns respecting KV-cache boundary alignment (`chunked`, `full`, `sliding_30`).
pub fn select_cache_friendly_history(
    messages: &[ChatHistoryMessage],
    mode: &str,
    max_msgs: usize,
    chunk_step: usize,
    full_limit: usize,
) -> Vec<ChatHistoryMessage> {
    let norm_mode = normalize_direct_history_mode(mode);
    if norm_mode == "sliding_30" {
        let start = messages.len().saturating_sub(max_msgs);
        return messages[start..].to_vec();
    }
    if norm_mode == "full" {
        let start = messages.len().saturating_sub(full_limit);
        return messages[start..].to_vec();
    }
    if messages.len() <= max_msgs {
        return messages.to_vec();
    }
    let min_cut_pos = messages.len() - max_msgs;
    let step = chunk_step.max(1);
    let max_cut_pos = messages.len() - max_msgs.saturating_sub(step).max(2);
    let end_pos = max_cut_pos.min(messages.len().saturating_sub(1));
    for (pos, m) in messages
        .iter()
        .enumerate()
        .take(end_pos + 1)
        .skip(min_cut_pos)
    {
        let ref_idx = m.index.and_then(|i| usize::try_from(i).ok()).unwrap_or(pos);
        if ref_idx.is_multiple_of(step) {
            return messages[pos..].to_vec();
        }
    }
    messages[min_cut_pos..].to_vec()
}

/// Normalizes raw RisuAI `chatObj.message` JSON items into [`ChatHistoryMessage`] turns.
pub fn normalize_chat_obj_messages_for_history(
    raw_messages: &[Value],
    before_index: Option<usize>,
) -> Vec<ChatHistoryMessage> {
    let limit = before_index.unwrap_or(usize::MAX);
    let mut out = Vec::new();
    for (idx, item) in raw_messages.iter().enumerate() {
        if idx >= limit {
            break;
        }
        let Some(obj) = item.as_object() else {
            continue;
        };
        if obj.get("disabled").and_then(Value::as_bool) == Some(true)
            || obj.get("isComment").and_then(Value::as_bool) == Some(true)
            || obj.get("isFirstMessage").and_then(Value::as_bool) == Some(true)
        {
            continue;
        }
        let data = obj
            .get("data")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let role_raw = obj
            .get("role")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_ascii_lowercase();
        let is_user = role_raw == "user";
        if data.trim().is_empty() && !is_user {
            continue;
        }
        let chat_id = obj
            .get("chatId")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        out.push(ChatHistoryMessage {
            index: Some(idx as isize),
            role: if is_user {
                "user".to_string()
            } else {
                "char".to_string()
            },
            raw: Some(data.clone()),
            text: Some(data),
            chat_id,
            ..Default::default()
        });
    }
    out
}

/// Extracts the trailing visible prose (`max_chars`) from the most recent assistant message.
pub fn extract_terminal_scene_tail(
    history_messages: &[ChatHistoryMessage],
    max_chars: usize,
) -> String {
    let limit = if max_chars == 0 { 2400 } else { max_chars };
    for m in history_messages.iter().rev() {
        let r = m.role.to_ascii_lowercase();
        if r == "user" || r == "system" {
            continue;
        }
        let cleaned = strip_aux_blocks_from_prose(m.body_raw());
        if cleaned.is_empty() {
            continue;
        }
        return tail_chars(&cleaned, limit).trim().to_string();
    }
    String::new()
}
