// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! Post-chat instruction hoisting.

#[allow(unused_imports)]
use super::*;

pub(crate) fn is_preset_final_lock(content: &str) -> bool {
    let re = Regex::with_flags(
        r"\[LEAVE FINAL EXECUTION CHECK\b|\[LEAVE OOC COMMITMENT LOCK\b|\[TWO-PASS EDITORIAL POLISH\b|\[FINAL OUTPUT LOCK\b|\[HARD STOP CHECK\]|HAYAKU SIDE-WRITE|\[ARAYA_PACKET_GUIDE\]",
        "i",
    )
    .expect("re");
    re.find(content).is_some()
}

pub(crate) fn is_synthetic_bot_user_message(
    content: &str,
    memo: Option<&str>,
    real_user_memos: Option<&BTreeSet<String>>,
) -> bool {
    if let (Some(memos), Some(m)) = (
        real_user_memos,
        memo.map(str::trim).filter(|s| !s.is_empty()),
    ) {
        if !memos.is_empty() && memos.contains(m) {
            return false;
        }
    }
    let strict_re = Regex::new(r#"^\s*\[[^\]\n]{2,80}\]\s*(?:\n\s*[\[{"]|\s*[\[{])"#).expect("re");
    let header_re = Regex::with_flags(
        r"^\s*\[(?:Hyeyeon|Status|System|Memory|Turning-point|Event|Relationship|Inner|Life|Scene)\b[^\]\n]*\]",
        "i",
    )
    .expect("re");
    strict_re.find(content).is_some() || header_re.find(content).is_some()
}

pub(crate) fn split_static_and_dynamic_scene_trailer(content: &str) -> (String, String) {
    if content.chars().count() < 500 {
        return (content.to_string(), String::new());
    }
    let re = Regex::with_flags(
        r"\n([^\n]*(?:\b(?:now|currently|today)\s*:|현재\s*:)[^\n]{1,140})\s*$",
        "i",
    )
    .expect("re");
    let Some(m) = re.find(content) else {
        return (content.to_string(), String::new());
    };
    let static_candidate = content[..m.start()].trim_end().to_string();
    let trailer_line = m
        .group(1)
        .map(|r| content[r].trim().to_string())
        .unwrap_or_default();
    if static_candidate.is_empty() || trailer_line.is_empty() {
        return (content.to_string(), String::new());
    }
    let first_line = static_candidate
        .split(['\n', '\r'])
        .next()
        .unwrap_or("")
        .trim();
    let bracket_re = Regex::new(r"^\[([^\]\n]{2,64})\]$").expect("re");
    let dynamic_header = if let Some(bm) = bracket_re.find(first_line) {
        if let Some(r) = bm.group(1) {
            format!("[{} — current]", &first_line[r])
        } else {
            "[Scene status — current]".to_string()
        }
    } else {
        "[Scene status — current]".to_string()
    };
    (
        static_candidate,
        format!("{dynamic_header}\n{trailer_line}"),
    )
}

pub(crate) fn is_static_hoistable_bot_block(s: &str) -> bool {
    if s.chars().count() < 300 {
        return false;
    }
    let date_re = Regex::new(r"\b(?:19|20)\d{2}[./-]\d{1,2}[./-]\d{1,2}\b").expect("re");
    if date_re.find(s).is_some() {
        return false;
    }
    let dyn_re = Regex::with_flags(
        r"\bCommitted affection:\s*\d+|\bday\s+\d+\s+of\s+\d+|\bWeather now\b|\bCurrent event:\s*|\bHer situation now\b|^\s*Events:\s*\n-\s*20\d{2}",
        "im",
    )
    .expect("re");
    if dyn_re.find(s).is_some() {
        return false;
    }
    let json_re =
        Regex::with_flags(r#"\{"(?:latest|exam|relationship|work|axis)"\s*:"#, "i").expect("re");
    if json_re.find(s).is_some() {
        return false;
    }
    let hoist_re = Regex::with_flags(
        r"opening scenario|Scenario-only entry|pictures in the story|scene status|Profile picture KEYs|PICTURES\s*\(|OUTFITS\s*\(|PLACES\s*\(|At the very end of every reply|<[a-z][a-z0-9]*-[a-z0-9_-]+\s",
        "i",
    )
    .expect("re");
    hoist_re.find(s).is_some()
}

/// Normalizes post-chat bot injections so static schemas hoist before chat history,
/// dynamic state blocks sit before the latest real user input, and final locks stay last.
pub fn normalize_post_chat_bot_injections(
    messages: &[PromptMessage],
    pre_edit_messages: &[PromptMessage],
    staged_user_chat_id: &str,
    user_text: &str,
) -> Vec<PromptMessage> {
    if messages.is_empty() {
        return Vec::new();
    }

    let mut real_user_memos = BTreeSet::new();
    if !staged_user_chat_id.trim().is_empty() {
        real_user_memos.insert(staged_user_chat_id.trim().to_string());
    }
    let mut pre_user_contents = BTreeSet::new();
    let mut last_pre_real_user: Option<&PromptMessage> = None;
    for pm in pre_edit_messages {
        if pm.role != "user" {
            continue;
        }
        if is_synthetic_bot_user_message(&pm.content, pm.memo.as_deref(), None) {
            continue;
        }
        if let Some(m) = pm.memo.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            real_user_memos.insert(m.to_string());
        }
        let trimmed = pm.content.trim();
        if !trimmed.is_empty() {
            pre_user_contents.insert(trimmed.to_string());
        }
        last_pre_real_user = Some(pm);
    }

    let first_chat_idx = messages.iter().position(|m| {
        m.role == "assistant"
            || (m.role == "user"
                && !is_synthetic_bot_user_message(
                    &m.content,
                    m.memo.as_deref(),
                    Some(&real_user_memos),
                ))
    });

    let Some(first_chat_idx) = first_chat_idx else {
        return messages
            .iter()
            .map(|m| {
                if m.role == "user"
                    && is_synthetic_bot_user_message(
                        &m.content,
                        m.memo.as_deref(),
                        Some(&real_user_memos),
                    )
                {
                    let mut copy = m.clone();
                    copy.role = "system".to_string();
                    copy
                } else {
                    m.clone()
                }
            })
            .collect();
    };

    let clean_staged_id = staged_user_chat_id.trim();
    let clean_user_text = user_text.trim();
    let mut last_real_user_idx: Option<usize> = None;

    if !clean_staged_id.is_empty() {
        last_real_user_idx = (first_chat_idx..messages.len()).rev().find(|&i| {
            messages[i].role == "user"
                && messages[i].memo.as_deref().map(str::trim) == Some(clean_staged_id)
        });
    }
    if last_real_user_idx.is_none() && !clean_user_text.is_empty() {
        last_real_user_idx = (first_chat_idx..messages.len())
            .rev()
            .find(|&i| messages[i].role == "user" && messages[i].content.trim() == clean_user_text);
    }
    if last_real_user_idx.is_none() {
        if let Some(pre) = last_pre_real_user {
            let pre_memo = pre.memo.as_deref().map(str::trim).unwrap_or("");
            let pre_text = pre.content.trim();
            last_real_user_idx = (first_chat_idx..messages.len()).rev().find(|&i| {
                let m = &messages[i];
                m.role == "user"
                    && ((!pre_memo.is_empty()
                        && m.memo.as_deref().map(str::trim) == Some(pre_memo))
                        || (!pre_text.is_empty() && m.content.trim() == pre_text))
            });
        }
    }
    if last_real_user_idx.is_none() {
        last_real_user_idx = (first_chat_idx..messages.len()).rev().find(|&i| {
            messages[i].role == "user"
                && !is_synthetic_bot_user_message(
                    &messages[i].content,
                    messages[i].memo.as_deref(),
                    Some(&real_user_memos),
                )
        });
    }

    let last_chat_idx = (first_chat_idx..messages.len()).rev().find(|&i| {
        messages[i].role == "assistant"
            || (messages[i].role == "user"
                && !is_synthetic_bot_user_message(
                    &messages[i].content,
                    messages[i].memo.as_deref(),
                    Some(&real_user_memos),
                ))
    });

    let tail_start_idx = last_real_user_idx
        .map(|i| i + 1)
        .or_else(|| last_chat_idx.map(|i| i + 1))
        .unwrap_or(messages.len());
    if tail_start_idx >= messages.len() {
        return messages.to_vec();
    }

    let mut hoisted_static_blocks = Vec::new();
    let mut pre_user_dynamic_blocks = Vec::new();
    let mut post_user_locks = Vec::new();

    for m in &messages[tail_start_idx..] {
        let content = &m.content;
        if is_preset_final_lock(content) {
            post_user_locks.push(m.clone());
            continue;
        }
        if m.role == "user" {
            let memo_str = m.memo.as_deref().map(str::trim).unwrap_or("");
            let is_known_real_user = (!memo_str.is_empty() && real_user_memos.contains(memo_str))
                || if pre_edit_messages.is_empty() {
                    !is_synthetic_bot_user_message(content, Some(memo_str), Some(&real_user_memos))
                } else {
                    pre_user_contents.contains(content.trim())
                        && !is_synthetic_bot_user_message(
                            content,
                            Some(memo_str),
                            Some(&real_user_memos),
                        )
                };
            if !is_known_real_user
                || is_synthetic_bot_user_message(content, Some(memo_str), Some(&real_user_memos))
            {
                let mut demoted = m.clone();
                demoted.role = "system".to_string();
                pre_user_dynamic_blocks.push(demoted);
            } else {
                post_user_locks.push(m.clone());
            }
            continue;
        }
        if m.role == "system" {
            let (static_candidate, dynamic_note) = split_static_and_dynamic_scene_trailer(content);
            if is_static_hoistable_bot_block(&static_candidate) {
                if !dynamic_note.is_empty() {
                    let mut hoisted = m.clone();
                    hoisted.content = static_candidate;
                    hoisted_static_blocks.push(hoisted);
                    pre_user_dynamic_blocks.push(PromptMessage::new("system", dynamic_note));
                } else {
                    hoisted_static_blocks.push(m.clone());
                }
            } else {
                pre_user_dynamic_blocks.push(m.clone());
            }
            continue;
        }
        post_user_locks.push(m.clone());
    }

    let mut prefix_sys: Vec<PromptMessage> = messages[..first_chat_idx].to_vec();
    if !hoisted_static_blocks.is_empty()
        && prefix_sys
            .last()
            .is_some_and(|last| last.cache_point == Some(true))
    {
        if let Some(last) = prefix_sys.last_mut() {
            last.cache_point = None;
        }
        if let Some(last_hoisted) = hoisted_static_blocks.last_mut() {
            last_hoisted.cache_point = Some(true);
        }
    }

    let chat_body_end = last_real_user_idx.unwrap_or(tail_start_idx);
    let mut result = Vec::with_capacity(messages.len() + 2);
    result.extend(prefix_sys);
    result.extend(hoisted_static_blocks);
    result.extend(messages[first_chat_idx..chat_body_end].iter().cloned());
    result.extend(pre_user_dynamic_blocks);
    if let Some(lru) = last_real_user_idx {
        result.push(messages[lru].clone());
    }
    result.extend(post_user_locks);
    result
}
