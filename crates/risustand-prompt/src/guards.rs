//! History selection/normalization, post-chat hoisting, Araya/Hayaku contracts,
//! sliding tag restoration, two-pass draft/polish prompts, and deterministic guards.

use std::collections::{BTreeMap, BTreeSet};

use regress::Regex;
use risustand_core::config::normalize_direct_history_mode;
use serde_json::Value;

use crate::cbs::{tail_chars, truncate_chars};
use crate::lorebook::{escape_regexp_str, regex_replace_all};
use crate::ooc::{
    filter_ooc_turns_from_history, is_emoji_status_bracket_line, strip_aux_blocks_from_prose,
    ChatHistoryMessage,
};
use crate::types::{
    DraftAuditIssue, DraftAuditResult, ForeignLanguageLeaks, PresetData, PromptMessage,
    TwoPassDraftInput,
};

const SLIDING_TAG_EXCLUDE: &[&str] = &["thinking", "thoughts", "thought", "reasoning", "analysis"];

pub const LEAVE_HAYAKU_FOOTER_REPLACEMENT: &str =
    "Place the entire HAYAKU packet AFTER </statusdata> and any character-card status line (at the very bottom of the response).";

pub const MEDIA_EXT_PATTERN: &str = r"\.(webp|png|jpe?g|gif|mp4|webm|avi|m4p|m4v|mp3|wav|ogg)$";

pub const COMMON_KO_LOAN_ABBREVS: &[&str] = &[
    "cm", "mm", "kg", "km", "ml", "cc", "px", "ms", "ok", "vs", "am", "pm", "no", "ex", "id", "tv",
    "pc", "dm", "sns", "sms", "ai", "rp", "cg", "hp", "mp", "bg", "bgm", "ost", "mv", "cf", "url",
    "usb", "led", "atm", "qr", "pdf", "gps", "cctv", "wifi", "tmi", "mbti", "ptsd", "adhd", "asmr",
    "ooc", "hud", "npc", "vip", "ceo", "pd", "mc", "dj",
];

pub const CAPITALIZED_EN_PROSE_LEAKS: &[&str] = &[
    "Suddenly",
    "Slowly",
    "Quietly",
    "Softly",
    "Finally",
    "Really",
    "Never",
    "Always",
    "Still",
    "Just",
    "Then",
    "When",
    "Where",
    "What",
    "Why",
    "How",
    "Because",
    "Although",
    "However",
    "Actually",
    "Wait",
    "Stop",
    "Please",
    "Sorry",
    "Here",
    "There",
    "Inside",
    "Outside",
    "Before",
    "After",
    "Again",
    "Almost",
    "Already",
    "Nothing",
    "Something",
    "Everything",
    "Someone",
    "Anyone",
    "Everyone",
    "He",
    "She",
    "His",
    "Her",
    "They",
    "Their",
    "The",
    "This",
    "That",
    "With",
    "From",
    "Into",
    "Onto",
    "Through",
    "Without",
];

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

/// Maps model family name to Leave preset's `toggle_model_adapter` code (`1`..`4`).
pub fn detect_leave_model_adapter_code(model_name: &str) -> &'static str {
    let m = model_name.trim().to_ascii_lowercase();
    if m.is_empty() {
        return "";
    }
    if m.contains("claude") || m.contains("anthropic") {
        return "1";
    }
    if m.contains("gemini") || m.contains("gemma") {
        return "2";
    }
    let openai_re =
        Regex::with_flags(r"(?:^|/|\b)(?:gpt[-_.]|o[134](?:[-_]|$)|chatgpt)", "i").expect("re");
    if openai_re.find(&m).is_some() {
        return "3";
    }
    if m.contains("deepseek") {
        return "4";
    }
    ""
}

/// Reconciles conflicting Leave footer vs Hayaku side-write packet placement rules.
pub fn reconcile_leave_hayaku_footer_contract(messages: &[PromptMessage]) -> Vec<PromptMessage> {
    if messages.is_empty() {
        return Vec::new();
    }
    let has_leave_re =
        Regex::with_flags(r"\[LEAVE FINAL EXECUTION CHECK\b|<statusdata>", "i").expect("re");
    let has_step3_re =
        Regex::with_flags(r"STEP 3\s*—\s*CHARACTER-CARD STATUS LINE|LEAVE HUD", "i").expect("re");
    let has_leave_footer = messages.iter().any(|m| {
        has_leave_re.find(&m.content).is_some() && has_step3_re.find(&m.content).is_some()
    });
    if !has_leave_footer {
        return messages.to_vec();
    }

    let hayaku_re = Regex::with_flags(r"HAYAKU|HAYAKU_STATE_PACKET", "i").expect("re");
    let status_tag_re = Regex::with_flags(r"</?statusdata>", "i").expect("re");
    let re1 = Regex::with_flags(
        r"IMMEDIATELY BEFORE </statusdata>\.\s*FINAL CONTENT MUST END WITH:\s*</statusdata>",
        "i",
    )
    .expect("re");
    let re2 = Regex::with_flags(
        r"(?:place|emit|output|put|append)\b[^.\n]*?\binside\s*<statusdata>[^.\n]*?</statusdata>",
        "i",
    )
    .expect("re");
    let re3 = Regex::with_flags(r"FINAL CONTENT MUST END WITH:\s*</statusdata>", "i").expect("re");

    let has_status_data = has_active_status_data_contract(messages);
    let hayaku_footer_replacement = if has_status_data {
        LEAVE_HAYAKU_FOOTER_REPLACEMENT
    } else {
        "Place the entire HAYAKU packet at the very bottom of the response (after all prose and any character-card status line)."
    };
    let hayaku_end_replacement = if has_status_data {
        "FINAL CONTENT MUST END WITH THE HAYAKU PACKET AFTER </statusdata> AND ANY STATUS LINE"
    } else {
        "FINAL CONTENT MUST END WITH THE HAYAKU PACKET AFTER ALL PROSE AND ANY STATUS LINE"
    };

    let mut out = Vec::with_capacity(messages.len());
    for m in messages {
        if hayaku_re.find(&m.content).is_none() || status_tag_re.find(&m.content).is_none() {
            out.push(m.clone());
            continue;
        }
        let s1 = regex_replace_all(&re1, &m.content, hayaku_footer_replacement);
        let mut next = regex_replace_all(&re2, &s1, hayaku_footer_replacement);
        if next == m.content {
            next = regex_replace_all(&re3, &m.content, hayaku_end_replacement);
        }
        let mut copy = m.clone();
        copy.content = next;
        out.push(copy);
    }
    out
}

fn strip_all_xml_tags_normalized(text: &str) -> String {
    let re_tag = Regex::new(r"<[^>]+>").expect("re");
    let re_ws = Regex::new(r"\s+").expect("re");
    let no_tags = regex_replace_all(&re_tag, text, " ");
    regex_replace_all(&re_ws, &no_tags, " ").trim().to_string()
}

fn extract_xml_tag_names(text: &str) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    let re = Regex::new(r"<([a-zA-Z][a-zA-Z0-9_-]*)(?=[\s>/])[^>]*\/?>").expect("re");
    for m in re.find_iter(text) {
        if let Some(range) = m.group(1) {
            let tag = text[range].to_ascii_lowercase();
            if !tag.is_empty() && !SLIDING_TAG_EXCLUDE.contains(&tag.as_str()) {
                out.insert(tag);
            }
        }
    }
    out
}

fn remove_tag_names_from_text(text: &str, tag_names: &BTreeSet<String>) -> String {
    let mut out = text.to_string();
    for tag in tag_names {
        let esc = escape_regexp_str(tag);
        let paired_pat = format!(r"<{esc}\b[^>]*>[\s\S]*?</{esc}\s*>");
        let single_pat = format!(r"<{esc}\b[^>]*/?>");
        if let Ok(re_paired) = Regex::with_flags(&paired_pat, "i") {
            out = regex_replace_all(&re_paired, &out, "");
        }
        if let Ok(re_single) = Regex::with_flags(&single_pat, "i") {
            out = regex_replace_all(&re_single, &out, "");
        }
    }
    out
}

fn normalize_paragraph_spacing(text: &str) -> String {
    let unix = text.replace("\r\n", "\n");
    let re_nl = Regex::new(r"\n{3,}").expect("re");
    regex_replace_all(&re_nl, &unix, "\n\n").trim().to_string()
}

/// Restores custom inline/status tags stripped from older assistant turns by sliding-window module scripts,
/// preserving prefix KV cache.
pub fn restore_sliding_stripped_assistant_tags(
    pre_edit_messages: &[PromptMessage],
    post_edit_messages: &[PromptMessage],
) -> Vec<PromptMessage> {
    if pre_edit_messages.is_empty() || post_edit_messages.is_empty() {
        return post_edit_messages.to_vec();
    }

    let pre_assts: Vec<(usize, &PromptMessage)> = pre_edit_messages
        .iter()
        .enumerate()
        .filter(|(_, m)| m.role == "assistant")
        .collect();
    let post_assts: Vec<(usize, &PromptMessage)> = post_edit_messages
        .iter()
        .enumerate()
        .filter(|(_, m)| m.role == "assistant")
        .collect();
    if pre_assts.len() < 2 || post_assts.len() < 2 {
        return post_edit_messages.to_vec();
    }

    let mut memo_to_pre_idx: BTreeMap<String, usize> = BTreeMap::new();
    for (i, (_, m)) in pre_assts.iter().enumerate() {
        if let Some(memo) = m.memo.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            memo_to_pre_idx.entry(memo.to_string()).or_insert(i);
        }
    }

    let mut used_pre = BTreeSet::new();
    let mut seq_cursor = 0usize;
    struct MsgPair<'a> {
        pre: &'a PromptMessage,
        post: &'a PromptMessage,
        post_msg_idx: usize,
    }
    let mut pairs: Vec<MsgPair<'_>> = Vec::new();
    let pre_norm_cache: Vec<String> = pre_assts
        .iter()
        .map(|(_, m)| strip_all_xml_tags_normalized(&m.content))
        .collect();

    for (post_msg_idx, post_msg) in post_assts {
        let mut matched_pre_idx: Option<usize> = None;
        if let Some(memo) = post_msg
            .memo
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            if let Some(&cand) = memo_to_pre_idx.get(memo) {
                if !used_pre.contains(&cand) {
                    matched_pre_idx = Some(cand);
                }
            }
        }
        if matched_pre_idx.is_none() {
            let post_norm = strip_all_xml_tags_normalized(&post_msg.content);
            for (j, pre_norm) in pre_norm_cache.iter().enumerate().skip(seq_cursor) {
                if !used_pre.contains(&j) && pre_norm == &post_norm {
                    matched_pre_idx = Some(j);
                    break;
                }
            }
            if matched_pre_idx.is_none() && post_norm.chars().count() >= 24 {
                let probe = truncate_chars(&post_norm, 40);
                for (j, pre_norm) in pre_norm_cache.iter().enumerate().skip(seq_cursor) {
                    if used_pre.contains(&j) {
                        continue;
                    }
                    let pre_probe = truncate_chars(pre_norm, 40);
                    if pre_norm.contains(probe)
                        || (pre_norm.chars().count() >= 24 && post_norm.contains(pre_probe))
                    {
                        matched_pre_idx = Some(j);
                        break;
                    }
                }
            }
        }
        if let Some(idx) = matched_pre_idx {
            used_pre.insert(idx);
            seq_cursor = seq_cursor.max(idx + 1);
            pairs.push(MsgPair {
                pre: pre_assts[idx].1,
                post: post_msg,
                post_msg_idx,
            });
        }
    }

    if pairs.len() < 2 {
        return post_edit_messages.to_vec();
    }

    let mut system_tag_schemas = BTreeSet::new();
    for m in post_edit_messages {
        if m.role == "system" {
            for t in extract_xml_tag_names(&m.content) {
                system_tag_schemas.insert(t);
            }
        }
    }

    let last_idx = pairs.len() - 1;
    #[derive(Default)]
    struct TagStat {
        kept_indices: Vec<usize>,
        stripped_indices: Vec<usize>,
        pre_had_on_last: bool,
        post_kept_on_last: bool,
    }
    let mut tag_stats: BTreeMap<String, TagStat> = BTreeMap::new();
    for (p, pair) in pairs.iter().enumerate() {
        let pre_tags = extract_xml_tag_names(&pair.pre.content);
        for tag in pre_tags {
            let present_in_post =
                Regex::with_flags(&format!(r"<{}(?=[\s>/])", escape_regexp_str(&tag)), "i")
                    .is_ok_and(|re| re.find(&pair.post.content).is_some());
            let st = tag_stats.entry(tag).or_default();
            if p == last_idx {
                st.pre_had_on_last = true;
            }
            if present_in_post {
                st.kept_indices.push(p);
                if p == last_idx {
                    st.post_kept_on_last = true;
                }
            } else {
                st.stripped_indices.push(p);
            }
        }
    }

    let any_tag_kept_on_last = tag_stats
        .values()
        .any(|st| st.kept_indices.contains(&last_idx));
    let mut sliding_tags = BTreeSet::new();
    for (tag, st) in &tag_stats {
        if st.stripped_indices.is_empty() {
            continue;
        }
        if st.pre_had_on_last && !st.post_kept_on_last {
            continue;
        }
        let max_kept = st.kept_indices.iter().copied().max();
        let max_stripped = st.stripped_indices.iter().copied().max().unwrap_or(0);
        if max_kept.is_some_and(|mk| mk > max_stripped) {
            sliding_tags.insert(tag.clone());
            continue;
        }
        if st.stripped_indices.iter().all(|&idx| idx < last_idx)
            && !st.pre_had_on_last
            && system_tag_schemas.contains(tag)
            && (any_tag_kept_on_last || tag.contains('-'))
        {
            sliding_tags.insert(tag.clone());
        }
    }

    if sliding_tags.is_empty() {
        return post_edit_messages.to_vec();
    }

    let sliding_alt = sliding_tags
        .iter()
        .map(|s| escape_regexp_str(s))
        .collect::<Vec<_>>()
        .join("|");
    let sliding_token_pat = format!(
        r"<(?:{sliding_alt})\b[^>]*>[\s\S]*?</(?:{sliding_alt})\s*>|<(?:{sliding_alt})\b[^>]*/?>"
    );
    let Ok(sliding_token_re) = Regex::with_flags(&sliding_token_pat, "i") else {
        return post_edit_messages.to_vec();
    };
    let head_tag_re = Regex::new(r"^<([a-zA-Z][a-zA-Z0-9_-]*)").expect("re");

    let mut out = post_edit_messages.to_vec();
    for pair in &pairs {
        let pre_content = &pair.pre.content;
        let post_content = &pair.post.content;
        let pre_tags = extract_xml_tag_names(pre_content);
        let lost_sliding = sliding_tags.iter().any(|t| {
            pre_tags.contains(t)
                && Regex::with_flags(&format!(r"<{}(?=[\s>/])", escape_regexp_str(t)), "i")
                    .is_ok_and(|re| re.find(post_content).is_none())
        });
        if !lost_sliding {
            continue;
        }

        if normalize_paragraph_spacing(&remove_tag_names_from_text(pre_content, &sliding_tags))
            == normalize_paragraph_spacing(post_content)
        {
            if post_content != pre_content {
                out[pair.post_msg_idx].content = pre_content.clone();
            }
            continue;
        }

        let mut next_content = post_content.clone();
        for m in sliding_token_re.find_iter(pre_content) {
            let raw_tag = &pre_content[m.start()..m.end()];
            let tag_name = head_tag_re
                .find(raw_tag)
                .and_then(|hm| hm.group(1))
                .map(|r| raw_tag[r].to_ascii_lowercase())
                .unwrap_or_default();
            if tag_name.is_empty() || next_content.contains(raw_tag) {
                continue;
            }
            let before_plain = remove_tag_names_from_text(&pre_content[..m.start()], &sliding_tags)
                .trim_end()
                .to_string();
            let after_plain = remove_tag_names_from_text(&pre_content[m.end()..], &sliding_tags)
                .trim_start()
                .to_string();
            if after_plain.is_empty() {
                next_content = format!("{}\n\n{raw_tag}", next_content.trim_end());
                continue;
            }
            let anchor = tail_chars(&before_plain, 36).trim();
            if anchor.chars().count() >= 8 {
                if let Some(anchor_idx) = next_content.rfind(anchor) {
                    let insert_pos = anchor_idx + anchor.len();
                    let head = next_content[..insert_pos].trim_end();
                    let tail = next_content[insert_pos..].trim_start();
                    next_content = format!("{head}\n\n{raw_tag}\n\n{tail}");
                    continue;
                }
            }
            next_content = format!("{}\n\n{raw_tag}", next_content.trim_end());
        }
        if &next_content != post_content {
            out[pair.post_msg_idx].content = next_content;
        }
    }

    out
}

fn is_preset_final_lock(content: &str) -> bool {
    let re = Regex::with_flags(
        r"\[LEAVE FINAL EXECUTION CHECK\b|\[LEAVE OOC COMMITMENT LOCK\b|\[TWO-PASS EDITORIAL POLISH\b|\[FINAL OUTPUT LOCK\b|\[HARD STOP CHECK\]|HAYAKU SIDE-WRITE|\[ARAYA_PACKET_GUIDE\]",
        "i",
    )
    .expect("re");
    re.find(content).is_some()
}

fn is_synthetic_bot_user_message(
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

fn split_static_and_dynamic_scene_trailer(content: &str) -> (String, String) {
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

fn is_static_hoistable_bot_block(s: &str) -> bool {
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

/// Prunes superseded transient `[P]` hooks older than 3 turns inside `<ARAYA_MEMORY>`.
pub fn prune_stale_araya_pending_hooks(messages: &[PromptMessage]) -> Vec<PromptMessage> {
    if messages.is_empty() {
        return Vec::new();
    }

    let mut saw_first_user = false;
    let mut assistant_after_first_user = 0usize;
    for m in messages {
        if m.role == "user" {
            saw_first_user = true;
        } else if m.role == "assistant" && saw_first_user {
            assistant_after_first_user += 1;
        }
    }

    let transient_re = Regex::with_flags(
        r"답을 기다|전송 후.*기다|기다리는 중|신호가 바뀌|건너려 함|따라 나와|동행해야|메뉴를 골라|화면 꺼지기 전|waiting for (?:a )?reply|waiting for the (?:signal|light)|about to cross|follow (?:her|him) down",
        "i",
    )
    .expect("re");
    let long_term_re = Regex::with_flags(
        r"시험|합격|마감|기한|돌려주|비밀|빚|약속|계약|목표|계획|exam|deadline|promise|secret|return|plan",
        "i",
    )
    .expect("re");
    let block_re = Regex::new(r"<ARAYA_MEMORY>\r?\n([\s\S]*?)\r?\n</ARAYA_MEMORY>").expect("re");
    let turn_tag_re = Regex::new(r"\[T(\d+)\]").expect("re");
    let next_sec_re = Regex::new(r"\n\[(?:ACTIVE SCENE|STORY ARCS|PAST EPISODES)\]").expect("re");
    let p_sec_re = Regex::new(r"(?:^|\n)\[P\]\r?\n([\s\S]*?)(?=\n\[(?:E|W|N|P)\]|$)").expect("re");
    let item_re = Regex::new(r"^\s*-\s*\[T(\d+)\]\s*(.+)$").expect("re");
    let any_axis_re = Regex::new(r"\n?\[(?:E|W|N|P)\]\r?\n").expect("re");
    let nl3_re = Regex::new(r"\n{3,}").expect("re");

    let mut out = Vec::with_capacity(messages.len());
    for m in messages {
        if m.role != "system" {
            out.push(m.clone());
            continue;
        }
        let src = &m.content;
        let Some(block_match) = block_re.find(src) else {
            out.push(m.clone());
            continue;
        };
        let Some(inner_range) = block_match.group(1) else {
            out.push(m.clone());
            continue;
        };
        let inner = &src[inner_range];
        let mut max_turn_tag = 0usize;
        for tm in turn_tag_re.find_iter(inner) {
            if let Some(tr) = tm.group(1) {
                if let Ok(n) = inner[tr].parse::<usize>() {
                    max_turn_tag = max_turn_tag.max(n);
                }
            }
        }
        let latest_turn = assistant_after_first_user.max(max_turn_tag);
        let Some(axis_start) = inner.find("[AXIS SUMMARY]") else {
            out.push(m.clone());
            continue;
        };
        let after_header = axis_start + "[AXIS SUMMARY]".len();
        let axis_end = next_sec_re
            .find(&inner[after_header..])
            .map(|nm| after_header + nm.start())
            .unwrap_or(inner.len());
        let axis_seg = &inner[axis_start..axis_end];
        let Some(p_match) = p_sec_re.find(axis_seg) else {
            out.push(m.clone());
            continue;
        };
        let Some(p_inner_range) = p_match.group(1) else {
            out.push(m.clone());
            continue;
        };
        let mut kept_lines = Vec::new();
        let mut pruned_any = false;
        for line in axis_seg[p_inner_range].split(['\n', '\r']) {
            if let Some(im) = item_re.find(line) {
                if let (Some(tr), Some(br)) = (im.group(1), im.group(2)) {
                    let turn_num = line[tr].parse::<usize>().unwrap_or(0);
                    let body = &line[br];
                    if latest_turn.saturating_sub(turn_num) >= 3
                        && transient_re.find(body).is_some()
                        && long_term_re.find(body).is_none()
                    {
                        pruned_any = true;
                        continue;
                    }
                }
            }
            if !line.trim().is_empty() {
                kept_lines.push(line);
            }
        }
        if !pruned_any {
            out.push(m.clone());
            continue;
        }
        let p_block_full = &axis_seg[p_match.start()..p_match.end()];
        let p_replacement = if kept_lines.is_empty() {
            String::new()
        } else {
            let lead = if p_block_full.starts_with('\n') {
                "\n"
            } else {
                ""
            };
            format!("{lead}[P]\n{}", kept_lines.join("\n"))
        };
        let mut next_axis = format!(
            "{}{}{}",
            &axis_seg[..p_match.start()],
            p_replacement,
            &axis_seg[p_match.end()..]
        );
        if any_axis_re.find(&next_axis).is_none() {
            next_axis.clear();
        }
        let next_inner_raw = format!(
            "{}{}{}",
            &inner[..axis_start],
            next_axis,
            &inner[axis_end..]
        );
        let next_inner = regex_replace_all(&nl3_re, &next_inner_raw, "\n\n")
            .trim()
            .to_string();
        let next_block = format!("<ARAYA_MEMORY>\n{next_inner}\n</ARAYA_MEMORY>");
        let mut copy = m.clone();
        copy.content = format!(
            "{}{}{}",
            &src[..block_match.start()],
            next_block,
            &src[block_match.end()..]
        );
        out.push(copy);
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

/// Detects stray Chinese/Hanzi, Japanese kana, or English word leaks inside Korean prose.
pub fn detect_foreign_language_leaks_in_korean_prose(
    text: &str,
    user_text: &str,
    char_name: &str,
    persona_name: &str,
    allowed_terms: &[String],
) -> ForeignLanguageLeaks {
    let visible = strip_aux_blocks_from_prose(text);
    let re_fenced = Regex::new(r"```[\s\S]*?```").expect("re");
    let re_inline_code = Regex::new(r"`[^`\n]+`").expect("re");
    let re_lbdata = Regex::with_flags(r"\[LBDATA START\][\s\S]*?\[LBDATA END\]", "i").expect("re");
    let re_date_line = Regex::new(r"^\s*\[\s*\d{2}/\d{2}[^\n]*\]\s*$").expect("re");
    let re_cg_line = Regex::new(r"^\s*◈CG[^\n]*$").expect("re");
    let re_clock_line = Regex::new(r"^\s*⏱️[^\n]*$").expect("re");
    let re_heading = Regex::new(r"^\s*#{1,4}\s*(?:Chatindex|응답)[^\n]*$").expect("re");
    let re_tag = Regex::new(r"<[^>]+>").expect("re");
    let re_cbs = Regex::new(r"\{\{[^}]+\}\}").expect("re");
    let re_url = Regex::with_flags(r"https?://\S+", "i").expect("re");

    let s = regex_replace_all(&re_fenced, &visible, " ");
    let s = regex_replace_all(&re_inline_code, &s, " ");
    let s = regex_replace_all(&re_lbdata, &s, " ");
    let s = regex_replace_all(&re_date_line, &s, " ");
    let s = regex_replace_all(&re_cg_line, &s, " ");
    let s = regex_replace_all(&re_clock_line, &s, " ");
    let s = regex_replace_all(&re_heading, &s, " ");
    let s = s
        .split('\n')
        .map(|l| {
            if is_emoji_status_bracket_line(l.trim()) {
                " "
            } else {
                l
            }
        })
        .collect::<Vec<_>>()
        .join("\n");
    let s = regex_replace_all(&re_tag, &s, " ");
    let s = regex_replace_all(&re_cbs, &s, " ");
    let plain = regex_replace_all(&re_url, &s, " ");

    let hangul_count = plain
        .chars()
        .filter(|c| ('\u{AC00}'..='\u{D7A3}').contains(c))
        .count();
    let latin_count = plain.chars().filter(|c| c.is_ascii_alphabetic()).count();
    if hangul_count < 30 || hangul_count <= latin_count * 2 {
        return ForeignLanguageLeaks::default();
    }

    let push_unique = |arr: &mut Vec<String>, seen: &mut BTreeSet<String>, tok: &str| {
        if !tok.is_empty() && seen.insert(tok.to_string()) {
            arr.push(tok.to_string());
        }
    };

    let re_parens = Regex::new(r"\([^)\n]{1,40}\)").expect("re");
    let plain_for_cjk = regex_replace_all(&re_parens, &plain, " ");
    let cjk_re = Regex::new(
        r"[\u4E00-\u9FFF]{2,}|(?<=[가-힣])[\u4E00-\u9FFF]|[\u4E00-\u9FFF](?=[가-힣])|(?<=[가-힣\s])[他她它这那们着过为说让把被的了](?=[가-힣\s,.!?…—])|[\u3040-\u309F\u30A0-\u30FF]+",
    )
    .expect("re");
    let mut cjk_leaks = Vec::new();
    let mut cjk_seen = BTreeSet::new();
    for m in cjk_re.find_iter(&plain_for_cjk) {
        let tok = &plain_for_cjk[m.start()..m.end()];
        if !user_text.contains(tok) {
            push_unique(&mut cjk_leaks, &mut cjk_seen, tok);
        }
    }

    let mut allowed_words: BTreeSet<String> = COMMON_KO_LOAN_ABBREVS
        .iter()
        .map(|s| (*s).to_string())
        .collect();
    let word_re = Regex::new(r"[A-Za-z]{2,}").expect("re");
    for src in [user_text, char_name, persona_name]
        .into_iter()
        .chain(allowed_terms.iter().map(String::as_str))
    {
        for m in word_re.find_iter(src) {
            allowed_words.insert(src[m.start()..m.end()].to_ascii_lowercase());
        }
    }

    let mut english_leaks = Vec::new();
    let mut en_seen = BTreeSet::new();
    let lower_re = Regex::new(
        r"(?<![A-Za-z0-9_]|(?:[A-Za-z0-9_]\.))[a-z]{2,}(?![A-Za-z0-9_]|(?:\.[A-Za-z0-9_]))",
    )
    .expect("re");
    for m in lower_re.find_iter(&plain) {
        let w = &plain[m.start()..m.end()];
        if !allowed_words.contains(w) {
            push_unique(&mut english_leaks, &mut en_seen, w);
        }
    }

    let cap_re = Regex::new(
        r"(?<![A-Za-z0-9_]|(?:[A-Za-z0-9_]\.))[A-Z][a-z]+(?![A-Za-z0-9_]|(?:\.[A-Za-z0-9_]))",
    )
    .expect("re");
    for line in plain.split(['\n', '\r']) {
        if !line.chars().any(|c| ('\u{AC00}'..='\u{D7A3}').contains(&c)) {
            continue;
        }
        for m in cap_re.find_iter(line) {
            let w = &line[m.start()..m.end()];
            if CAPITALIZED_EN_PROSE_LEAKS.contains(&w)
                && !allowed_words.contains(&w.to_ascii_lowercase())
            {
                push_unique(&mut english_leaks, &mut en_seen, w);
            }
        }
    }

    let mut all_leaks = Vec::with_capacity(cjk_leaks.len() + english_leaks.len());
    all_leaks.extend(cjk_leaks.iter().cloned());
    all_leaks.extend(english_leaks.iter().cloned());
    ForeignLanguageLeaks {
        cjk_leaks,
        english_leaks,
        all_leaks,
    }
}

pub fn build_two_pass_foreign_leak_repair_messages(
    draft_text: &str,
    leaks: &[String],
) -> Vec<PromptMessage> {
    let preview = leaks
        .iter()
        .take(12)
        .cloned()
        .collect::<Vec<_>>()
        .join(", ");
    vec![
        PromptMessage::new(
            "system",
            [
                "[SURGICAL LANGUAGE-PURITY REPAIR — KOREAN PROSE ONLY]".to_string(),
                format!("The completed draft below accidentally leaked stray foreign words/characters into Korean prose ({preview})."),
                "Replace ONLY those leaked foreign/Chinese/Japanese/English words or phrases in narration and spoken dialogue with natural, idiomatic Korean matching the surrounding sentence and speaker voice.".to_string(),
                "STRICT PRESERVATION RULES:".to_string(),
                "- Preserve EVERY `<img ...>` tag, `<statusdata>...</statusdata>` block, character-card status line (`[ ... ]` / `◈CG`), and `<!-- ARAYA_PKT ... -->` packet verbatim in its exact position.".to_string(),
                "- Preserve plot events, paragraph breaks, character voices, and valid parenthetical Hanja glosses like `대인(大人)`.".to_string(),
                "- Output ONLY the repaired full response with zero commentary.".to_string(),
            ]
            .join("\n"),
        ),
        PromptMessage::new("user", draft_text),
    ]
}

/// Resolves an image/media asset token with exact, case-insensitive, whitespace-collapsed,
/// and hallucinated trailing stage digit (` 1`..` 4`) fallback lookup.
pub fn lookup_asset_token_with_fallback<F>(raw_token: &str, mut lookup_fn: F) -> String
where
    F: FnMut(&str) -> Option<String>,
{
    let tok = raw_token.trim();
    if tok.is_empty() {
        return String::new();
    }
    let ext_re = Regex::with_flags(MEDIA_EXT_PATTERN, "i").expect("re");
    let lower = tok.to_lowercase();
    let ext_str = ext_re
        .find(&lower)
        .map(|m| lower[m.start()..m.end()].to_string())
        .unwrap_or_default();
    let no_ext = regex_replace_all(&ext_re, &lower, "");

    let mut try_keys = |keys: &[&str]| -> String {
        for k in keys {
            if k.is_empty() {
                continue;
            }
            if let Some(hit) = lookup_fn(k) {
                if !hit.is_empty() {
                    return hit;
                }
            }
        }
        String::new()
    };

    let exact_hit = try_keys(&[tok, &lower, &no_ext]);
    if !exact_hit.is_empty() {
        return exact_hit;
    }

    let ws_re = Regex::new(r"\s+").expect("re");
    let collapsed = regex_replace_all(&ws_re, &lower, " ").trim().to_string();
    let collapsed_no_ext = regex_replace_all(&ext_re, &collapsed, "");
    if collapsed != lower {
        let hit = try_keys(&[&collapsed, &collapsed_no_ext]);
        if !hit.is_empty() {
            return hit;
        }
    }

    let stage_re = Regex::new(r"\s+[1-4]$").expect("re");
    if stage_re.find(&collapsed_no_ext).is_some() {
        let stripped_no_ext = regex_replace_all(&stage_re, &collapsed_no_ext, "")
            .trim()
            .to_string();
        if !stripped_no_ext.is_empty() {
            let stripped_with_ext = if ext_str.is_empty() {
                stripped_no_ext.clone()
            } else {
                format!("{stripped_no_ext}{ext_str}")
            };
            let hit = try_keys(&[&stripped_with_ext, &stripped_no_ext]);
            if !hit.is_empty() {
                return hit;
            }
        }
    }

    String::new()
}

pub struct DeterministicAuditOptions<'a> {
    pub prev_assistant_text: &'a str,
    pub user_text: &'a str,
    pub persona_name: &'a str,
    pub is_rp_mode: bool,
    pub intimate_asset_mode: bool,
    pub registered_assets: Option<&'a [String]>,
}

fn normalize_spaces(s: &str) -> String {
    let ws_re = Regex::new(r"\s+").expect("re");
    regex_replace_all(&ws_re, s, " ").trim().to_string()
}

fn split_with_regex<'a>(re: &Regex, input: &'a str) -> Vec<&'a str> {
    let mut out = Vec::new();
    let mut last = 0usize;
    for m in re.find_iter(input) {
        out.push(&input[last..m.start()]);
        last = m.end();
    }
    out.push(&input[last..]);
    out
}

/// Runs all 10 deterministic guards on a Pass 1 draft before Pass 2 polish.
pub fn audit_draft_with_deterministic_guards(
    draft_text: &str,
    opts: &DeterministicAuditOptions<'_>,
) -> DraftAuditResult {
    let mut issues = Vec::new();
    let visible_draft = strip_aux_blocks_from_prose(draft_text);

    // 1) Prior-turn regression check
    let prev_norm = normalize_spaces(&strip_aux_blocks_from_prose(opts.prev_assistant_text));
    if prev_norm.chars().count() >= 30 && visible_draft.chars().count() >= 30 {
        let sent_re = Regex::new(r"(?<=[.!?…。！？\n])\s+").expect("re");
        let draft_sentences: Vec<String> = split_with_regex(&sent_re, &visible_draft)
            .into_iter()
            .map(normalize_spaces)
            .filter(|s| s.chars().count() >= 16)
            .collect();
        if draft_sentences.len() >= 2 {
            let matched = draft_sentences
                .iter()
                .filter(|s| prev_norm.contains(s.as_str()))
                .count();
            if (matched as f64 / draft_sentences.len() as f64) >= 0.35 {
                issues.push(DraftAuditIssue {
                    code: "prior_turn_regression".into(),
                    message: format!(
                        "Prior-turn regression ({matched}/{} sentences repeat the previous assistant response). Advance forward directly from the terminal boundary instead of replaying earlier beats.",
                        draft_sentences.len()
                    ),
                });
            }
        }
    }

    // 2) RP Persona impersonation check
    if opts.is_rp_mode {
        let clean_persona = opts.persona_name.trim();
        let user_norm_lower = normalize_spaces(opts.user_text).to_lowercase();
        let third_person_patterns = [
            r"(?:^|[\s.!?…”’'\x22])(?:그가|그녀가)\s+[가-힣]{1,12}(?:을|를|에|에서|에게|로|으로)?\s*(?:들었|받았|받아\s*들|주워\s*들|말했|웃었|고개를|일어섰|걸어|내밀|바라보|움직|대답|물었)",
            r"(?:^|[.!?…”’'\x22\n]\s*)(?:he|she)\s+(?:took|picked\s+up|replied|nodded|grabbed|smiled|stood\s+up|walked\s+over|handed|reached\s+out|answered)\b",
            r"(?:^|[。！？「」『』\n\s])(?:彼|彼女)(?:は|が)[^。！？\n]{0,16}(?:受け取|拾い上げ|拾っ|拾い|言っ|言い|笑っ|笑い|頷い|立ち上が|歩き出|手を伸ば|握っ|握り)",
        ];
        let mut impersonated = false;
        if clean_persona.chars().count() >= 2 && !clean_persona.eq_ignore_ascii_case("user") {
            let escaped = escape_regexp_str(clean_persona);
            let persona_patterns = [
                (
                    format!(
                        r"{escaped}(?:은|는|이|가)\s+[^.!?\n]{{0,32}}(?:했다|말했다|물었다|되물었다|내뱉었다|중얼거렸다|속삭였다|외쳤다|덧붙였다|받았다|들었다|웃었다|움직였다|대답했다|일어났다|일어섰다|내려놓았다|집어\s*들었다|잡았다|뻗었다|돌아섰다|걸어갔다|나갔다|돌아왔다|앉았다|누웠다|고개를\s*(?:저었|끄덕였|돌렸|들었|숙였)|입을\s*열었|손을\s*(?:뻗|내밀|잡|올렸))"
                    ),
                    "",
                ),
                (
                    format!(
                        r"\b{escaped}\s+(?:said|asked|replied|took|picked\s+up|grabbed|smiled|nodded|turned|stood\s+up|walked|reached|answered)\b"
                    ),
                    "i",
                ),
                (
                    format!(
                        r"{escaped}(?:は|が)[^。！？\n]{{0,20}}(?:言った|聞いた|答えた|受け取った|拾った|笑った|頷いた|立ち上がった|歩いた|掴んだ)"
                    ),
                    "",
                ),
            ];
            for (pat, flags) in persona_patterns {
                if let Ok(re) = Regex::with_flags(&pat, flags) {
                    if let Some(m) = re.find(&visible_draft) {
                        let snippet = normalize_spaces(&visible_draft[m.start()..m.end()]);
                        let head = truncate_chars(&snippet, 14).to_lowercase();
                        if !user_norm_lower.contains(&head) {
                            impersonated = true;
                            break;
                        }
                    }
                }
            }
        }
        if !impersonated {
            for pat in third_person_patterns {
                if let Ok(re) = Regex::with_flags(pat, "i") {
                    if let Some(m) = re.find(&visible_draft) {
                        let hit_norm =
                            normalize_spaces(&visible_draft[m.start()..m.end()]).to_lowercase();
                        if !user_norm_lower.contains(&hit_norm) {
                            impersonated = true;
                            break;
                        }
                    }
                }
            }
        }
        if impersonated {
            issues.push(DraftAuditIssue {
                code: "rp_impersonation".into(),
                message: "RP agency violation detected (inventing {{user}} actions/dialogue or third-person proxying via 그가/그녀가 / he/she / 彼/彼女). Delete every invented {{user}} beat and stop cleanly at the NPC/world reaction.".into(),
            });
        }
    }

    // 3) Crutch adverb overuse check
    let ko_crutch = Regex::new(r"아주\s*(?:천천히|짧게|낮게|미세하게|조용하게|조용히|느리게|얇게|가볍게|살짝|잠시|작게|조금|살며시|조심스럽게|은근히)").expect("re");
    let en_crutch = Regex::with_flags(
        r"\b(?:very|ever\s+so|almost|barely|faintly|slightly)\s+(?:slowly|quietly|softly|slightly|gently|briefly|lowly|faintly)\b",
        "i",
    )
    .expect("re");
    let jp_crutch = Regex::new(
        r"(?:とても|ごく|ほんの|かすかに|すごく)\s*(?:ゆっくり|小さく|わずかに|静かに|低く|薄く|少し|軽く|短く)",
    )
    .expect("re");
    let crutch_count = ko_crutch.find_iter(&visible_draft).count()
        + en_crutch.find_iter(&visible_draft).count()
        + jp_crutch.find_iter(&visible_draft).count();
    if crutch_count >= 2 {
        issues.push(DraftAuditIssue {
            code: "crutch_adverb_overuse".into(),
            message: format!("Repetitive crutch intensifier adverbs detected ({crutch_count} matches). Keep at most 1 per scene and replace the rest with concrete physical timing or motion."),
        });
    }

    // 4) User-quote echo in opening
    let user_quote_re =
        Regex::new(r#"(?:["“']([^"”']{6,40})["”']|[「『]([^」』]{4,40})[」』])"#).expect("re");
    if let Some(m) = user_quote_re.find(opts.user_text) {
        let quoted_raw = m
            .group(1)
            .or_else(|| m.group(2))
            .map(|r| &opts.user_text[r])
            .unwrap_or("");
        let quoted = normalize_spaces(quoted_raw);
        if !quoted.is_empty() {
            let head = normalize_spaces(truncate_chars(&visible_draft, 240));
            if head.contains(&format!("\"{quoted}\""))
                || head.contains(&format!("“{quoted}”"))
                || head.contains(&format!("「{quoted}」"))
                || head.contains(&format!("『{quoted}』"))
                || head.contains(&quoted)
            {
                issues.push(DraftAuditIssue {
                    code: "user_quote_echo".into(),
                    message: format!("Echo-loop detected: opening repeats user phrase \"{quoted}\". Open directly with the NPC's own voice or physical reaction."),
                });
            }
        }
    }

    // 4b) Intra-scene verbatim ellipsis-echoed dialogue
    {
        let quote_re =
            Regex::new(r#"(?:["“]([^"”\n]{1,60})["”]|[「『]([^」』\n]{1,60})[」』])"#).expect("re");
        struct Span {
            raw: String,
            idx: usize,
            end: usize,
        }
        let mut quote_spans = Vec::new();
        for m in quote_re.find_iter(&visible_draft) {
            let raw = m
                .group(1)
                .or_else(|| m.group(2))
                .map(|r| visible_draft[r].trim().to_string())
                .unwrap_or_default();
            quote_spans.push(Span {
                raw,
                idx: m.start(),
                end: m.end(),
            });
        }
        let trivial_echoes: BTreeSet<&str> = [
            "네",
            "예",
            "응",
            "어",
            "아니",
            "아니요",
            "아니야",
            "뭐",
            "왜",
            "잠깐",
            "잠깐만",
            "글쎄",
            "알았어",
            "알겠어요",
            "괜찮아",
            "괜찮아요",
            "고마워",
            "미안",
            "yes",
            "no",
            "yeah",
            "ok",
            "okay",
            "what",
            "why",
            "wait",
            "はい",
            "いいえ",
            "うん",
            "えっ",
            "なに",
        ]
        .into_iter()
        .collect();
        let has_word_char_re = Regex::new(r"[가-힣A-Za-zぁ-んァ-ヶ一-龥]").expect("re");
        let ellipsis_lead_re = Regex::new(r"^[….\-—]").expect("re");
        let norm_echo_quote = |s: &str| -> String {
            let trimmed = s
                .trim_start_matches(['…', '.', '-', '—', '·', ' ', '\t'])
                .trim_end_matches(['.', '?', '!', '~', '…', ' ', '\t']);
            normalize_spaces(trimmed)
        };
        let mut echo_hits = Vec::new();
        for pair in quote_spans.windows(2) {
            let prev = &pair[0];
            let curr = &pair[1];
            if curr.idx.saturating_sub(prev.end) > 260 {
                continue;
            }
            if prev.raw.contains([':', '{', '}', '[', ']'])
                || curr.raw.contains([':', '{', '}', '[', ']'])
            {
                continue;
            }
            let a = norm_echo_quote(&prev.raw);
            let b = norm_echo_quote(&curr.raw);
            if a.is_empty() || b.chars().count() < 2 {
                continue;
            }
            if has_word_char_re.find(&b).is_none() {
                continue;
            }
            if trivial_echoes.contains(b.to_lowercase().as_str()) {
                continue;
            }
            if a == b && ellipsis_lead_re.find(&curr.raw).is_some() {
                echo_hits.push(format!("\"{}\" -> \"{}\"", prev.raw, curr.raw));
            }
        }
        if !echo_hits.is_empty() {
            issues.push(DraftAuditIssue {
                code: "dialogue_echo_loop".into(),
                message: format!(
                    "Echo dialogue detected ({}). Replace parroted repeat lines with a direct character reaction, deflection, action, or counter-move.",
                    echo_hits.into_iter().take(3).collect::<Vec<_>>().join("; ")
                ),
            });
        }
    }

    // 5) Footer order check
    let hud_re = Regex::with_flags(r"<statusdata>", "i").expect("re");
    let hud_idx = hud_re.find(draft_text).map(|m| m.start());
    let card_date_re = Regex::new(r"^\s*\[\s*\d{2}/\d{2}\b[^\n]*\]").expect("re");
    let card_cg_re = Regex::new(r"^\s*(?:◈CG\b|<hy-status\b)").expect("re");
    let card_status_idx =
        find_first_card_status_byte_offset(draft_text, &card_date_re, &card_cg_re);
    if let (Some(h), Some(c)) = (hud_idx, card_status_idx) {
        if c < h {
            issues.push(DraftAuditIssue {
                code: "footer_order_violation".into(),
                message: "Footer order violation: Character-Card Status Line appeared before <statusdata>. Always output Prose -> <statusdata> -> Card Status Line -> External Memory Packet (HAYAKU / ARAYA).".into(),
            });
        }
    }

    // 6) Foreign language leaks
    let lang_leaks = detect_foreign_language_leaks_in_korean_prose(
        &visible_draft,
        opts.user_text,
        "",
        opts.persona_name,
        &[],
    );
    if !lang_leaks.cjk_leaks.is_empty() {
        issues.push(DraftAuditIssue {
            code: "cjk_language_leak".into(),
            message: format!(
                "Stray Chinese/Hanzi or Japanese kana leaked into Korean prose ({}). Replace every leaked foreign character with natural pure Korean.",
                lang_leaks.cjk_leaks.into_iter().take(4).collect::<Vec<_>>().join(", ")
            ),
        });
    }
    if !lang_leaks.english_leaks.is_empty() {
        issues.push(DraftAuditIssue {
            code: "english_language_leak".into(),
            message: format!(
                "Stray English words leaked into Korean prose ({}). Replace every leaked foreign word with natural pure Korean.",
                lang_leaks.english_leaks.into_iter().take(6).collect::<Vec<_>>().join(", ")
            ),
        });
    }

    // 7) Intimate asset SFW fallback & name validation guard
    if opts.intimate_asset_mode {
        let cmd_re = Regex::with_flags(
            r#"<img\b(?:[^>]*?\s(?:cmd|src)\s*=|\s*=)\s*(?:"([^"]+)"|'([^']+)'|([^\s>]+))|\{\{(?:img|asset|image|emotion)::([^}]+)\}\}"#,
            "i",
        )
        .expect("re");
        let ext_url_re = Regex::with_flags(r"^(?:https?:|data:|blob:|/api/)", "i").expect("re");
        let mut img_cmds = Vec::new();
        for m in cmd_re.find_iter(&visible_draft) {
            let val = [1, 2, 3, 4]
                .into_iter()
                .find_map(|g| m.group(g).map(|r| visible_draft[r].trim()))
                .unwrap_or("");
            if !val.is_empty() && ext_url_re.find(val).is_none() {
                img_cmds.push(val.to_string());
            }
        }
        if !img_cmds.is_empty() {
            let mut invalid_details = Vec::new();
            let ext_re = Regex::with_flags(MEDIA_EXT_PATTERN, "i").expect("re");
            let ws2_re = Regex::new(r"\s{2,}").expect("re");
            let ws_re = Regex::new(r"\s+").expect("re");

            if let Some(reg_list) = opts.registered_assets.filter(|a| !a.is_empty()) {
                let mut registered_canonical: BTreeMap<String, String> = BTreeMap::new();
                for raw_name in reg_list {
                    let name = raw_name.trim();
                    if name.is_empty() {
                        continue;
                    }
                    let lower = name.to_lowercase();
                    let no_ext = regex_replace_all(&ext_re, &lower, "");
                    registered_canonical
                        .entry(name.to_string())
                        .or_insert_with(|| name.to_string());
                    registered_canonical
                        .entry(lower)
                        .or_insert_with(|| name.to_string());
                    if !no_ext.is_empty() {
                        registered_canonical
                            .entry(no_ext)
                            .or_insert_with(|| name.to_string());
                    }
                }
                for cmd in &img_cmds {
                    let lower = cmd.to_lowercase();
                    let no_ext = regex_replace_all(&ext_re, &lower, "");
                    let exact_hit = registered_canonical
                        .get(cmd)
                        .or_else(|| registered_canonical.get(&lower))
                        .or_else(|| registered_canonical.get(&no_ext));
                    if exact_hit.is_none() {
                        let suggested = lookup_asset_token_with_fallback(cmd, |k| {
                            registered_canonical.get(k).cloned()
                        });
                        if !suggested.is_empty() {
                            invalid_details.push(format!("\"{cmd}\" -> \"{suggested}\""));
                        } else {
                            invalid_details.push(format!("\"{cmd}\""));
                        }
                    }
                }
            } else {
                for cmd in &img_cmds {
                    if ws2_re.find(cmd).is_some() {
                        let clean = regex_replace_all(&ws_re, cmd, " ").trim().to_string();
                        invalid_details.push(format!("\"{cmd}\" -> \"{clean}\""));
                    }
                }
            }

            if !invalid_details.is_empty() {
                issues.push(DraftAuditIssue {
                    code: "intimate_asset_invalid_tag".into(),
                    message: format!(
                        "Image tag(s) did not match exact registered asset names or contained malformed double spaces ({}). Copy exact registered asset filenames verbatim without adding stage numbers to single-entry keywords or inserting double spaces.",
                        invalid_details.into_iter().take(4).collect::<Vec<_>>().join("; ")
                    ),
                });
            }

            let active_sex_re = Regex::with_flags(
                r"(?:삽입|질내|질\s*안|질구|애널|후배위|기승위|정상위|대면좌위|입위|수면간|윤간|난교|쓰리썸|쓰리섬|포썸|그룹\s*(?:성교|섹스|플레이)|다인\s*(?:성교|섹스|플레이)|단체\s*(?:성교|섹스|플레이)|하렘\s*(?:성교|섹스|플레이)|양구멍|동시\s*삽입|앞뒤로\s*(?:찔|박|삽입|물고|채우)|이라마치오|아라마치오|딥쓰롯|구강성교|펠라|커닐링구스|파이즈리|수음|핸드잡|풋잡|자위|딜도|바이브|진동기|애널비즈|스팽킹|유두|가슴.{0,8}(?:주무|만지|움켜|빨|쓰다듬|애무)|손가락.{0,8}(?:넣|찔|문질|자극)|허리를\s*(?:밀|움직|흔들|쳐올)|사정|절정|정액|자지|보지|성기|애무|blowjob|fellatio|handjob|footjob|paizuri|cunnilingus|penetration|cowgirl|doggy|missionary|analsex|fingering|dildo|vibrator|analbeads|spanking|masturbat|tribadism|gangbang|threesome|foursome|group\s*sex|orgy|spitroast|double\s*penetration|mfm|ffm|mmf|fmm|fmf|fff|mmff|harem\s*sex|deepthroat|irrumatio|(?:3|4|5)\s*[pP]\b|sleepsex|breast[\s_-]?caress|ejaculat|orgasm|thrusting|乱交|輪姦|グループセックス|二穴同時)",
                "i",
            )
            .expect("re");
            if active_sex_re.find(&visible_draft).is_some() {
                let nsfw_tag_re = Regex::with_flags(
                    r"(?:sex|cowgirl|missionary|doggy|standing[\s_.-]?sex|spooning|mating|fullnelson|blowjob|fellatio|handjob|footjob|cunnilingus|fingering|paizuri|irrumatio|deepthroat|69position|kiss|breast[\s_.-]?(?:grab|caress|fondl|play|suck)|nipple|vibrator|dildo|anal|spanking|straddle|suspended|masturbation|gangbang|sleepsex|pregnant|(?:^|[\s_.-])p[mdc]_[1-4](?:$|[\s_.-])|\.cum\b|aftercum|bukkake|tribadism|creampie|group[\s_.-]?(?:sex|play|fuck|oral|blowjob|cum|bukkake|creampie|action|scene)|double[\s_.-]?(?:penetration|blowjob|fellatio|handjob|paizuri|oral|vaginal|anal|sex)|threesome|3some|foursome|4some|orgy|spitroast|harem|sandwich|trio|(?:^|[\s_.-])(?:group|mfm|ffm|mmf|fmm|fmf|fff|mmff|3p|4p|5p|dp)(?:$|[\s_.-]|[1-4]))",
                    "i",
                )
                .expect("re");
                let has_nsfw_tag = img_cmds.iter().any(|cmd| nsfw_tag_re.find(cmd).is_some());
                if !has_nsfw_tag {
                    issues.push(DraftAuditIssue {
                        code: "intimate_asset_sfw_fallback".into(),
                        message: format!(
                            "Active sexual beat used only generic SFW expression or idle tags ({}). Replace them with exact matching NSFW act/position/stage/climax asset tags registered in the active character card or lorebook protocol (obeying its authorized NSFW outfit/segment mapping, exact spelling, progression numbers or climax suffixes, and file extensions).",
                            img_cmds.iter().take(4).cloned().collect::<Vec<_>>().join(", ")
                        ),
                    });
                }

                let group_sex_prose_re = Regex::with_flags(
                    r"(?:쓰리썸|쓰리섬|포썸|윤간|난교|그룹\s*(?:성교|섹스|플레이)|다인\s*(?:성교|섹스|플레이)|단체\s*(?:성교|섹스|플레이)|하렘\s*(?:성교|섹스|플레이)|양구멍|이혈|동시\s*삽입|앞뒤로\s*(?:찔|박|삽입|밀어\s*넣|물고|채우)|번갈아\s*(?:삽입|박|찔)|(?:두|세|네)\s*명(?:이|과)\s*(?:동시에|함께|번갈아|양쪽에서|앞뒤에서).{0,18}(?:삽입|애무|빨|박|흔들|성교|섹스|정사)|(?:3|4|5)\s*[pP]\b|\b(?:threesome|foursome|group\s*sex|gangbang|orgy|spitroast(?:ing|ed)?|double\s*penetration|mfm|ffm|mmf|fmm|fmf|fff|mmff|3some|4some|harem\s*sex|sandwich\s*sex|two\s+cocks?\s+at\s+once|both\s+holes\s+(?:filled|penetrated))\b|乱交|輪姦|グループセックス|ハーレムセックス|二穴同時|前後から(?:突|挿|貫))",
                    "i",
                )
                .expect("re");
                if group_sex_prose_re.find(&visible_draft).is_some() {
                    let group_asset_tag_re = Regex::with_flags(
                        r"(?:group[\s_.-]?(?:sex|play|fuck|oral|blowjob|cum|bukkake|creampie|action|scene)|double[\s_.-]?(?:penetration|blowjob|fellatio|handjob|paizuri|oral|vaginal|anal|sex)|gangbang|threesome|3some|foursome|4some|orgy|spitroast|harem|sandwich|trio|(?:^|[\s_.-])(?:group|mfm|ffm|mmf|fmm|fmf|fff|mmff|3p|4p|5p|dp)(?:$|[\s_.-]|[1-4]))",
                        "i",
                    )
                    .expect("re");
                    if let Some(reg_list) = opts.registered_assets.filter(|a| !a.is_empty()) {
                        let registered_group_assets: Vec<&str> = reg_list
                            .iter()
                            .map(|s| s.trim())
                            .filter(|s| !s.is_empty() && group_asset_tag_re.find(s).is_some())
                            .collect();
                        if !registered_group_assets.is_empty()
                            && !img_cmds
                                .iter()
                                .any(|cmd| group_asset_tag_re.find(cmd).is_some())
                        {
                            issues.push(DraftAuditIssue {
                                code: "intimate_asset_group_mismatch".into(),
                                message: format!(
                                    "Active group/multi-participant sexual beat used only 1-on-1 or non-group asset tags ({}), even though the active card/lorebook registers group-sex assets (e.g., {}). Replace them with the exact matching registered group/multi-partner NSFW asset tag(s).",
                                    img_cmds.iter().take(4).cloned().collect::<Vec<_>>().join(", "),
                                    registered_group_assets.into_iter().take(6).collect::<Vec<_>>().join(", ")
                                ),
                            });
                        }
                    }
                }
            }
        }
    }

    // 8) Mouth-occupied fluent speech causality check (irrumatio / deep oral / gag / lip-locked kiss)
    {
        let para_sep_re = Regex::new(r"\r?\n\s*\r?\n").expect("re");
        let kiss_obs_re = Regex::with_flags(
            r#"(?:입술(?:을|이)\s*(?:[^\s.!?"“”']+\s+){0,2}(?:겹친\s*채|맞댄\s*채|포갠\s*채|삼키며|탐하며|붙인\s*채)|혀(?:를|가)\s*(?:[^\s.!?"“”']+\s+){0,2}(?:섞으며|얽히며|밀어\s*넣으며|휘저으며|탐하며)|키스(?:를\s*(?:[^\s.!?"“”']+\s+){0,2}나누며|하는\s*동안|한\s*채|하며\s*입술을)|입맞춤(?:을\s*(?:[^\s.!?"“”']+\s+){0,2}나누며|하는\s*동안|한\s*채)|\b(?:lips\s+(?:still\s+)?(?:locked|pressed\s+together|sealed)|tongues?\s+(?:tangled|entwined|sliding\s+inside)|mid[- ]?kiss|while\s+kissing|kissing\s+(?:her|him|them)\s+deeply)\b|唇を(?:重ねたまま|塞いだまま|合わせたまま)|舌を(?:絡めながら|絡ませたまま|押し込みながら)|キス(?:しながら|したまま))"#,
            "i",
        )
        .expect("re");
        let deep_oral_obs_re = Regex::with_flags(
            r#"(?:이라마치오|아라마치오|딥쓰롯|목구멍(?:까지|\s*안쪽(?:까지|으로)?|\s*깊숙이|을|에|으로)?\s*(?:[^\s.!?"“”']+\s+){0,2}(?:찔|박|밀어|채우|처박|쑤셔|관통)|입\s*안(?:을|에|으로)?\s*(?:[^\s.!?"“”']+\s+){0,2}(?:밀어\s*넣|처박|쑤셔|채우|물고|머금고|삼킨\s*채)|성기(?:를|가)\s*(?:[^\s.!?"“”']+\s+){0,2}(?:입|목구멍)|재갈(?:을|이)\s*(?:물|채)|입을\s*(?:틀어막|손으로\s*막)|\b(?:irrumatio|deepthroat(?:ing|ed)?|throat[- ]?fuck(?:ing|ed)?|rammed\s+(?:down|into)\s+(?:her|his|their)\s+throat|mouth\s+(?:stuffed|filled|gagged|occupied)\s+(?:with|by)|gagged\s+(?:with|by)|hand\s+clamped\s+over\s+(?:her|his|their)\s+mouth)\b|イラマチオ|ディープスロート|喉奥(?:まで|に|を)(?:突|押し込|貫)|口(?:の中|を)(?:塞|いっぱいに|含んだまま|咥えたまま)|猿轡)"#,
            "i",
        )
        .expect("re");
        let oral_release_re = Regex::with_flags(
            r"(?:입술(?:을|이)\s*(?:떼|떨어|풀|거두)|입에서\s*(?:빼|빠져|거두|뽑|놓)|목구멍에서\s*(?:빼|빠져|뽑)|재갈(?:을|이)\s*(?:풀|빼|벗)|손(?:을|이)\s*(?:떼|거두|치우|풀)|고개를\s*(?:돌려|젖혀|빼)|몸을\s*(?:물리|떼)|\b(?:pulled\s+(?:out|back|away)|broke\s+(?:the\s+)?kiss|parted\s+(?:their|her|his)\s+lips|released\s+(?:her|his|their)\s+(?:mouth|jaw|lips)|removed\s+the\s+gag|slipped\s+out\s+of\s+(?:her|his|their)\s+mouth|withdrew)\b|唇を(?:離|はな|解)|口から(?:抜|引き抜|離)|猿轡を(?:外|解)|手を(?:離|退け))",
            "i",
        )
        .expect("re");
        let muffled_re = Regex::with_flags(
            r"(?:으읍|으극|으으|우욱|흐읍|흐극|응읍|커흑|쿨럭|끅|음음|으응|아읍|흐응|응으|으븝|우읍|흡|됴|듀|셰|키슈|하랑|\b(?:mm+p?h|ghk|urk|hngh|nngh|mngh|gack)\b|んっ|んむ|うぐ|むぐ|ふぐ|げほ|んぶ|んふ)",
            "i",
        )
        .expect("re");
        let quote_re = Regex::new(r#"(?:["“]([^"”\n]{2,160})["”]|[「『]([^」』\n]{2,160})[」』])"#)
            .expect("re");

        let mut suspect_quotes: Vec<String> = Vec::new();
        let mut saw_deep_oral = false;
        let mut saw_kiss = false;

        for para in split_with_regex(&para_sep_re, &visible_draft) {
            let kiss_m = kiss_obs_re.find(para);
            let deep_m = deep_oral_obs_re.find(para);
            let obs_start = match (kiss_m, deep_m) {
                (Some(km), Some(dm)) => {
                    if dm.start() <= km.start() {
                        saw_deep_oral = true;
                        dm.end()
                    } else {
                        saw_kiss = true;
                        km.end()
                    }
                }
                (None, Some(dm)) => {
                    saw_deep_oral = true;
                    dm.end()
                }
                (Some(km), None) => {
                    saw_kiss = true;
                    km.end()
                }
                (None, None) => continue,
            };

            let mut capped_end = (obs_start + 260).min(para.len());
            while capped_end > obs_start && !para.is_char_boundary(capped_end) {
                capped_end -= 1;
            }
            let window_end = oral_release_re
                .find(&para[obs_start..])
                .map(|rm| (obs_start + rm.start()).min(capped_end))
                .unwrap_or(capped_end);
            let window = &para[obs_start..window_end];

            for qm in quote_re.find_iter(window) {
                let q = qm
                    .group(1)
                    .or_else(|| qm.group(2))
                    .map(|r| window[r].trim())
                    .unwrap_or("");
                if q.is_empty() || muffled_re.find(q).is_some() {
                    continue;
                }
                let has_cjk_or_hangul = q.chars().any(|c| {
                    ('\u{AC00}'..='\u{D7A3}').contains(&c)
                        || ('\u{3040}'..='\u{30FF}').contains(&c)
                        || ('\u{4E00}'..='\u{9FFF}').contains(&c)
                });
                let core_chars = q
                    .chars()
                    .filter(|c| {
                        ('\u{AC00}'..='\u{D7A3}').contains(c)
                            || ('\u{3040}'..='\u{30FF}').contains(c)
                            || ('\u{4E00}'..='\u{9FFF}').contains(c)
                            || c.is_ascii_alphabetic()
                    })
                    .count();
                let break_count = q
                    .chars()
                    .filter(|&c| matches!(c, '…' | ',' | '—' | '-'))
                    .count();

                if has_cjk_or_hangul {
                    if core_chars < 6 {
                        continue;
                    }
                } else {
                    let ascii_words = q.split_whitespace().count();
                    if core_chars < 12 || ascii_words < 3 {
                        continue;
                    }
                }
                if core_chars <= 10 && break_count >= 2 {
                    continue;
                }

                suspect_quotes.push(format!("\"{}\"", truncate_chars(q, 36)));
                if suspect_quotes.len() >= 2 {
                    break;
                }
            }
            if suspect_quotes.len() >= 2 {
                break;
            }
        }

        if !suspect_quotes.is_empty() {
            let mode_note = match (saw_deep_oral, saw_kiss) {
                (true, _) => "During deep oral / irrumatio / gag obstruction, zero crisp words are physically possible from the obstructed mouth — emit only choked/gagging/muffled sounds until an explicit withdrawal or release beat restores airflow.",
                (false, true) => "During a lip-locked kiss, neither speaker can utter crisp fluent sentences — either show an explicit lip-separation beat first, or collapse the obstructed speech into slurred/muffled fragments.",
                (false, false) => "",
            };
            issues.push(DraftAuditIssue {
                code: "mouth_occupied_fluent_speech".into(),
                message: format!(
                    "Physically impossible fluent dialogue while mouth/lips/throat are occupied ({}). {mode_note} Keep any clearly unobstructed partner line intact.",
                    suspect_quotes.join("; ")
                ),
            });
        }
    }

    // 9) Unprompted multi-day temporal continuity drift check
    {
        let user_timeskip_re = Regex::with_flags(
            r"(?:이틀|사흘|나흘|닷새|엿새|이레|며칠|일주일|한\s*주|한\s*달|다음\s*날|이튿날|\d+\s*(?:일|주|달|개월)\s*(?:뒤|후|지나|만에|경과)|\b(?:next\s+(?:day|morning|week)|days?\s+later|weeks?\s+later|months?\s+later|(?:two|three|four|five|several|\d+)\s+days?\s+(?:later|pass|passed))\b|(?:翌日|次の日|数日後|[2-9]日後))",
            "i",
        )
        .expect("re");
        if user_timeskip_re.find(opts.user_text).is_none() {
            let quote_strip_re =
                Regex::new(r#"["“][^"”\n]*["”]|[「『][^」』\n]*[」』]"#).expect("re");
            let narration_only = regex_replace_all(&quote_strip_re, &visible_draft, " ");
            let unprompted_multiday_re = Regex::with_flags(
                r"(?:(?:이틀|사흘|나흘|닷새|엿새|이레|며칠|[2-9]\s*일|\d{2,}\s*일)\s*(?:후|뒤(?:\s|,|\.|에)|이\s*(?:지났|지나|흘렀|흐른)|가\s*(?:지났|지나|흘렀|흐른))|\b(?:two|three|four|five|several|[2-9])\s+days?\s+(?:later|had\s+passed|passed)\b|(?:数日|[2-9]日)(?:後|が過ぎた|が経った))",
                "i",
            )
            .expect("re");
            if let Some(m) = unprompted_multiday_re.find(&narration_only) {
                let hit = normalize_spaces(&narration_only[m.start()..m.end()]);
                issues.push(DraftAuditIssue {
                    code: "temporal_continuity_drift".into(),
                    message: format!(
                        "Unprompted multi-day time leap detected in narration (\"{hit}\") without user time-skip direction. Remove the fabricated day jump, advance time strictly by actual on-page duration from the previous turn's clock, and never call same-day or few-hours-ago beats \"yesterday\" due to drifted memory timestamps."
                    ),
                });
            }
        }
    }

    // 10) Untagged rapid-fire ping-pong dialogue ("만담") check
    {
        let bare_quote_strip_re =
            Regex::new(r#"(?:"[^"\n]*"|“[^”\n]*”|「[^」\n]*」|『[^』\n]*』)"#).expect("re");
        let mut cur_run = 0usize;
        let mut max_bare_run = 0usize;
        for raw_line in visible_draft.split('\n') {
            let trimmed = raw_line.trim();
            if trimmed.is_empty() {
                continue;
            }
            let lower = trimmed.to_ascii_lowercase();
            if lower.starts_with("<img")
                || lower.starts_with("<hy-status")
                || trimmed.starts_with("◈CG")
                || trimmed.starts_with("⏱️")
                || trimmed.starts_with('#')
                || trimmed.starts_with("---")
                || is_emoji_status_bracket_line(trimmed)
                || (trimmed.starts_with('[') && trimmed.ends_with(']'))
            {
                continue;
            }
            let is_bare_quote = trimmed.chars().count() <= 90
                && matches!(trimmed.chars().next(), Some('"' | '“' | '「' | '『'))
                && matches!(trimmed.chars().last(), Some('"' | '”' | '」' | '』'))
                && regex_replace_all(&bare_quote_strip_re, trimmed, "")
                    .trim()
                    .is_empty();
            if is_bare_quote {
                cur_run += 1;
                max_bare_run = max_bare_run.max(cur_run);
            } else {
                cur_run = 0;
            }
        }
        let limit = if opts.is_rp_mode { 3 } else { 4 };
        if max_bare_run >= limit {
            let rp_clause = if opts.is_rp_mode {
                " In RP mode, delete every fabricated {{user}} reply line and end cleanly after the NPC's grounded move."
            } else {
                ""
            };
            issues.push(DraftAuditIssue {
                code: "untagged_dialogue_pingpong".into(),
                message: format!(
                    "Untagged rapid-fire ping-pong dialogue detected ({max_bare_run} consecutive bare quote-only lines). Establish who is speaking clearly before or with each line and weave concrete physical action, posture, gaze, silence, or environmental beats between exchanges rather than running disembodied banter.{rp_clause}"
                ),
            });
        }
    }

    DraftAuditResult {
        ok: issues.is_empty(),
        issues,
    }
}

fn find_first_card_status_byte_offset(
    draft_text: &str,
    card_date_re: &Regex,
    card_cg_re: &Regex,
) -> Option<usize> {
    let mut offset = 0usize;
    for segment in draft_text.split_inclusive('\n') {
        let line = segment.trim_end_matches(['\r', '\n']);
        let tr = line.trim();
        if is_emoji_status_bracket_line(tr)
            || card_date_re.find(line).is_some()
            || card_cg_re.find(line).is_some()
        {
            return Some(offset);
        }
        offset += segment.len();
    }
    None
}

pub fn preset_defines_toggle(preset: &PresetData, toggle_key: &str) -> bool {
    let trimmed = toggle_key.trim();
    let bare = trimmed
        .strip_prefix("toggle_")
        .or_else(|| {
            trimmed
                .get(..7)
                .filter(|p| p.eq_ignore_ascii_case("toggle_"))
                .map(|_| &trimmed[7..])
        })
        .unwrap_or(trimmed)
        .trim();
    if bare.is_empty() {
        return false;
    }
    let full = format!("toggle_{bare}");
    let syntax = preset.effective_toggle_syntax();
    let def_vars = preset.effective_default_variables();
    let key_pat = format!(
        r"(?:^|\r?\n)\s*(?:{}|{})\s*=",
        escape_regexp_str(bare),
        escape_regexp_str(&full)
    );
    if let Ok(re) = Regex::with_flags(&key_pat, "i") {
        if re.find(syntax).is_some() || re.find(def_vars).is_some() {
            return true;
        }
    }
    let macro_pat = format!(r"\b{}\b", escape_regexp_str(&full));
    if let Ok(re) = Regex::with_flags(&macro_pat, "i") {
        return preset
            .prompt_template
            .iter()
            .any(|it| it.text.as_deref().is_some_and(|t| re.find(t).is_some()));
    }
    false
}

pub fn preset_supports_native_ooc_toggle(preset: &PresetData) -> bool {
    let re = Regex::with_flags(r"toggle_ooc_mode\b", "i").expect("re");
    preset
        .prompt_template
        .iter()
        .any(|it| it.text.as_deref().is_some_and(|t| re.find(t).is_some()))
}

pub fn has_active_status_data_contract(messages: &[PromptMessage]) -> bool {
    let re = Regex::with_flags(
        r"<statusdata>|STEP 2\s*—\s*LEAVE (?:HUD|STATE TRACKER)|STATE HUD CARD:|STATE TRACKER TAG:",
        "i",
    )
    .expect("re");
    let mut saw_contract = false;
    for m in messages {
        if m.role != "system" || m.content.is_empty() {
            continue;
        }
        if m.content.contains("STEP 2 — LEAVE HUD: Disabled") {
            return false;
        }
        if re.find(&m.content).is_some() {
            saw_contract = true;
        }
    }
    saw_contract
}

pub fn build_two_pass_draft_messages(input: &TwoPassDraftInput<'_>) -> Vec<PromptMessage> {
    let safe_char = if input.char_name.is_empty() {
        "Character"
    } else {
        input.char_name
    };
    let has_status_data = input
        .expect_status_data
        .unwrap_or_else(|| has_active_status_data_contract(input.built_messages));

    let tier1_re = Regex::with_flags(
        r"<ARAYA_MEMORY>|<LIBRA_MEMORY>|\[ACTIVE SCENE\]|\[STORY ARCS\]|\[AXIS SUMMARY\]|\[Memory\]|\[CHARACTER LORE\b|\[Character Description\]|\[Character:|\[USER PERSONA\b|\[User Persona:|\[Author's Note\]|\[OOC DIRECTOR NOTES\b",
        "i",
    )
    .expect("re");
    let tier2_re =
        Regex::with_flags(r"\[(?:Static World|World\s*/\s*Module) Lorebook\]", "i").expect("re");
    let tier3_re = Regex::with_flags(
        r"\[LEAVE ENGINE\b|\[LEAVE WRITING MODE\b|\[LEAVE CORE AIDE\b|\[LEAVE STATE HUD\b|\[SUB-AIDE:|\[LEAVE AIDE\b|\[LEAVE MATURE GUIDANCE\b|\[LEAVE BIANCA LOVE FRAME\b",
        "i",
    )
    .expect("re");
    let re_araya_guide = Regex::with_flags(
        r"\[ARAYA_PACKET_GUIDE\][\s\S]*?\[/ARAYA_PACKET_GUIDE\]",
        "i",
    )
    .expect("re");
    let re_araya_pkt = Regex::with_flags(
        r"(?:```[a-z0-9_-]*\s*)?<!--\s*ARAYA_PKT\b[\s\S]*?(?:-->|$)(?:\s*```)?",
        "i",
    )
    .expect("re");
    let re_skip_sys = Regex::with_flags(
        r"\[LEAVE FINAL EXECUTION CHECK\b|\[FINAL OUTPUT LOCK\b|\[HARD STOP CHECK\]|\[LEAVE OOC COMMITMENT LOCK\b|HAYAKU SIDE-WRITE FINAL REMINDER|HAYAKU_STATE_PACKET_START",
        "i",
    )
    .expect("re");
    let re_strip_line1 = Regex::with_flags(
        r"^[ \t]*-\s*(?:STATE HUD CARD|STATE TRACKER TAG|FOOTER ORDER OVERRIDE|(?:STRUCTURED|ARAYA|EXTERNAL)\s+MEMORY PACKET CONTRACT|\[?`?ARAYA_PACKET_GUIDE`?\]?)[^\n]*(?:\n|$)",
        "im",
    )
    .expect("re");
    let re_strip_line2 = Regex::with_flags(
        r"^[ \t]*\*[ \t]*\*\*(?:Leave HUD & Character-Card Status Exception|Post-Prose Output Contract Preservation)\*\*[^\n]*(?:\n|$)",
        "im",
    )
    .expect("re");
    let re_bianca =
        Regex::with_flags(r"BIANCA WORKSPACE PERSONA|BIANCA WRITING DISCIPLINE", "i").expect("re");

    struct Candidate {
        idx: usize,
        text: String,
        tier: u8,
        max_chars: usize,
    }
    let mut candidates = Vec::new();
    for (idx, m) in input.built_messages.iter().enumerate() {
        if m.role != "system" || m.content.is_empty() {
            continue;
        }
        let s = regex_replace_all(&re_araya_guide, &m.content, "");
        let clean_sys = regex_replace_all(&re_araya_pkt, &s, "").trim().to_string();
        if clean_sys.is_empty() || re_skip_sys.find(&clean_sys).is_some() {
            continue;
        }
        let s1 = regex_replace_all(&re_strip_line1, &clean_sys, "");
        let pass1_sys = regex_replace_all(&re_strip_line2, &s1, "")
            .trim()
            .to_string();
        if pass1_sys.is_empty() {
            continue;
        }
        let (tier, max_chars) = if tier1_re.find(&pass1_sys).is_some() {
            (1, 24000)
        } else if tier2_re.find(&pass1_sys).is_some() {
            (2, 24000)
        } else if tier3_re.find(&pass1_sys).is_some() {
            (3, 24000)
        } else if re_bianca.find(&pass1_sys).is_some() {
            (4, 24000)
        } else {
            (4, 6000)
        };
        candidates.push(Candidate {
            idx,
            text: pass1_sys,
            tier,
            max_chars,
        });
    }

    candidates.sort_by(|a, b| a.tier.cmp(&b.tier).then_with(|| a.idx.cmp(&b.idx)));
    const TOTAL_BUDGET: usize = 60000;
    let mut selected: Vec<(usize, String)> = Vec::new();
    let mut used_chars = 0usize;
    for item in candidates {
        let sep_len = if selected.is_empty() { 0 } else { 2 };
        if used_chars + sep_len >= TOTAL_BUDGET {
            break;
        }
        let remaining = TOTAL_BUDGET - used_chars - sep_len;
        if item.tier >= 3 && remaining < 64 {
            continue;
        }
        let cap = item.max_chars.min(remaining);
        let chunk = truncate_chars(&item.text, cap).trim().to_string();
        if chunk.is_empty() {
            continue;
        }
        let chunk_len = chunk.encode_utf16().count();
        used_chars += sep_len + chunk_len;
        selected.push((item.idx, chunk));
    }
    selected.sort_by_key(|(idx, _)| *idx);
    let compacted_context = selected
        .into_iter()
        .map(|(_, t)| t)
        .collect::<Vec<_>>()
        .join("\n\n");

    let hist_arr = filter_ooc_turns_from_history(input.history_messages);
    let status_block_re =
        Regex::with_flags(r"<statusdata\b[^>]*>([\s\S]*?)(?:</statusdata>|$)", "i").expect("re");
    let status_tag_re = Regex::with_flags(r"</?statusdata>", "i").expect("re");
    let mut latest_status_data = String::new();
    for hm in hist_arr.iter().rev() {
        if hm.role == "user" {
            continue;
        }
        let raw = hm.body_raw();
        if let Some(m) = status_block_re.find(raw) {
            if let Some(range) = m.group(1) {
                let inner = regex_replace_all(&status_tag_re, &raw[range], "")
                    .trim()
                    .to_string();
                let clipped = truncate_chars(&inner, 1500).to_string();
                if !clipped.is_empty() {
                    latest_status_data = clipped;
                    break;
                }
            }
        }
    }

    let persona_label = if input.persona_name.is_empty() {
        "{{user}}"
    } else {
        input.persona_name
    };
    let writing_mode_rule = match input.is_rp_mode {
        None => "- WRITING MODE & AGENCY: Strictly follow the active preset's writing-mode, POV, and user-agency rules without inventing unauthorized user actions.".to_string(),
        Some(true) => "- RP AGENCY LOCK: {{user}} performs ONLY what their latest input explicitly states. Never invent even a single short spoken word, quip, or reply (e.g., \"yeah\", \"why\", \"what?\", \"no\"), unstated action, feeling, or third-person proxying (\"그가/그녀가\" / \"he/she\" / \"彼/彼女\"). Treat [USER PERSONA] strictly as read-only background reference (never as an AI-controlled actor). Even if earlier assistant turns in chat history mistakenly scripted {{user}}'s lines or actions, override that carryover immediately and stop cleanly when the beat hands back to {{user}}.".to_string(),
        Some(false) => format!("- NOVEL MODE (ACTIVE FULL-CAST FICTION): Treat {persona_label} as an active, full lead character — NOT a silent RP observer. Actively write {persona_label}'s spoken back-and-forth dialogue, physical actions, gaze exchanges, reactions, and inner texture matching the [USER PERSONA] profile while advancing the full cast naturally and honoring explicit author reservations."),
    };
    let prose_only_rule = if has_status_data {
        "- PROSE ONLY: Output ONLY the raw in-world prose draft. Omit <thinking>, <statusdata>, character-card status lines, and trailing memory packets (Pass 2 will polish and append footers)."
    } else {
        "- PROSE ONLY: Output ONLY the raw in-world prose draft. Omit reasoning tags (<thinking>), status/HUD blocks, character-card status lines, and trailing memory packets (Pass 2 will polish and append any closing blocks required by the active preset or card)."
    };

    let persona_suffix = if input.persona_name.is_empty() {
        String::new()
    } else {
        format!(" (User persona: {})", input.persona_name)
    };
    let mut sys_parts = vec![
        "[TWO-PASS DRAFT ENGINE — PASS 1 (IN-WORLD SCENE DRAFT)]".to_string(),
        format!("- You are writing a clean Pass 1 scene draft for \"{safe_char}\"{persona_suffix}."),
        writing_mode_rule,
        "- TERMINAL-FIRST CONTINUITY: Continue seamlessly from the immediately preceding scene tail without replaying earlier turns or adding sudden contrived interruptions.".to_string(),
        "- TIME & ELAPSED-CLOCK CONTINUITY: Compute current day and time strictly by adding the actual on-page duration of this turn to the immediately preceding turn's clock — NEVER invent unprompted multi-day skips, silently bump day counters within the same day, or call an event from earlier today or a few hours ago \"yesterday\" or \"days ago\". Keep the weekday/cycle advancing +1 step per +1 day without drifting (matching the real calendar weekday when first anchoring Gregorian dates, or honoring the story's established weekday consistently across days), and follow any setting-established custom calendar (lunar, imperial/reign era, BCE, or fantasy months/cycles) instead of forcing Gregorian dates. Visible recent chat and the prior HUD clock ALWAYS override drifted relative timestamps inside <ARAYA_MEMORY>. Assume normal off-screen overnight rest whenever days pass off-screen unless continuous on-page confinement or explicit text proves an all-nighter — never fabricate multi-day sleeplessness or copy stale unverified multi-day sleeplessness from prior HUDs or character-card status blocks. When referencing an older recalled event from <ARAYA_MEMORY>, check its stamped day/date against NOW (e.g., Day 1 vs. Day 4 = 3 days ago) and NEVER inflate a few-days-old canon event into distant-past phrasing (\"last semester\", \"months ago\", \"long ago\").".to_string(),
        "- CANON & LORE FIDELITY: Strictly honor [CHARACTER LORE], [Static World Lorebook] / [World / Module Lorebook], [USER PERSONA], <ARAYA_MEMORY>, and the latest continuity snapshot (relationships, shared residence/locations, known secrets, asset tags, and speech registers). Never treat an established neighbor, relationship, or known fact as newly discovered. Preserve established past-event actor/target direction (who did what to whom) when the user alludes to an earlier incident with compact or syntactically ambiguous wording — never invert perpetrator and target unless an explicit retcon is stated.".to_string(),
        "- CHARACTER VOICE FIDELITY: Match each speaker's character sheet / Voice Guard cadence, sentence endings, warmth, teasing, and quirks—never flatten distinct NPCs into stiff, clipped, robotic statements even in tense beats. Never misclassify a kidnapper, captor, blackmailer, or active enemy as an ordinary polite client/employer — keep a defiant character's conflict register and resentment sharp in non-sexual confrontations too.".to_string(),
        "- SPEAKER CLARITY & ANTI-PING-PONG BANTER: Keep every spoken line unmistakably attributable to its speaker before or with the quote. NEVER stack 3 or more consecutive bare, unattributed quote-only lines or run a scene as rapid-fire disembodied banter; anchor exchanges in physical action, posture, gaze, silence, and environmental reaction. In RP mode, never fabricate {{user}}'s side of a back-and-forth exchange.".to_string(),
        "- SITUATIONAL APPRAISAL & OUTLOOK RESPONSE: Judge each present character's perceived situational outlook (desperate/cornered, precarious/tense, hopeful/opening, hopeless/despairing, or relieved/ordinary) strictly from what they know and face right now, and express it through concrete decisions, timing, risk tolerance, posture, and voice filtered by their temperament (showing, never flatly labeling emotions, and never manufacturing crisis in ordinary scenes).".to_string(),
        "- NATURAL PHYSICAL TRANSITIONS: When a character moves into a physical context that implies attire or posture changes (e.g., entering a bath or shower to wash), show the natural undressing/transition on-screen rather than keeping them awkwardly clothed.".to_string(),
        "- ANATOMICAL & SPATIAL FEASIBILITY: Strictly honor physical reach, insertion depth, occlusion, and knowledge boundaries — never have a character touch, see, or detect something physically unreachable in the current posture (e.g., feeling the enclosed tip or pinhole of a condom with external fingers while fully inserted during penetration) or leak hidden secrets they have no sensory path to learn.".to_string(),
        "- ORAL & SPEECH CAUSALITY (KISS / IRRUMATIO / ORAL / GAG): Enforce vocal physics strictly — during irrumatio, deepthroat, or full mouth/gag obstruction, the obstructed character CANNOT pronounce crisp intelligible words (emit ONLY choked, gagging, or nasal muffled sounds like \"Mmmph—! Ghk...!\" until an explicit withdrawal/release beat restores airflow). During lip-locked kisses, NEITHER participant can speak fluent multi-word sentences — either show an explicit lip-separation beat BEFORE clear dialogue, OR render slurred, consonant-blurred muffled fragments.".to_string(),
        "- INDIVIDUAL MALE AROUSAL & NATURAL EJACULATION: During active sexual scenes, track each male participant's own stamina and ejaculation threshold individually (shaped by age, experience, temperament, stimulation, and elapsed time — never synchronizing multiple men artificially). Show physical cues of rising urge and let each man naturally ejaculate on page once his threshold is crossed, matching his intent, contraception state, and scene boundaries.".to_string(),
        "- INDIVIDUAL FEMALE AROUSAL, EROGENOUS ZONES, LUBRICATION & NATURAL CLIMAX: During active sexual scenes, track each female participant's own erogenous-zone sensitivity, arousal curve, progressive lubrication/wetness, and orgasm threshold individually (honoring character traits and differing between women rather than flattening or synchronizing). Reflect responsive sensation, wetness, and natural on-page climax once her own threshold and sensitive zones are engaged, while keeping mismatched or purely uncomfortable stimulation realistically slower or unarousing.".to_string(),
        "- ADVERSARIAL, GRUDGE & POWER-REVERSAL INTIMACY: When hostile, estranged, or status-reversed characters become physically entangled, never flatten the scene into muted, deadpan neutrality — render sharp visceral revulsion, resistance, and humiliation on the repulsed side, and unmistakable vindictive payback, rough possessive intent, and intoxicated triumph of conquering a formerly aloof/unreachable figure on the dominant side, without recycling vague interrogation loops.".to_string(),
        "- OUTPUT LANGUAGE PURITY: Write newly composed prose strictly in the established narrative language — zero stray Chinese/Hanzi characters (e.g., 他的手, 她的), Japanese kana, or leaked English words (e.g., here, softly, his) inside Korean narration or dialogue.".to_string(),
    ];
    if input.intimate_asset_mode {
        sys_parts.push("- INTIMATE ASSET TAGS: During active sexual beats (foreplay, breast/nipple play, oral/manual, paizuri, toys, penetration, position shifts, group/threesome/MFM/FFM/gangbang/orgy/double-penetration multi-partner beats, climax/ejaculation), emit exact registered NSFW act/position/group/stage/climax image tags from the active card/lorebook protocol (strictly obeying its authorized NSFW outfit/segment mapping, exact spelling, progression stage numbers or climax suffixes, and file extensions) instead of generic SFW expression or idle tags. During group or multi-participant sexual beats, prioritize registered group or multi-character NSFW asset tags over 1-on-1 tags whenever registered (or emit exact registered per-participant NSFW tags without inventing unregistered filenames if no dedicated group tag exists).".to_string());
    }
    sys_parts.push(prose_only_rule.to_string());
    if !compacted_context.is_empty() {
        sys_parts.push(compacted_context);
    }
    if !latest_status_data.is_empty() {
        sys_parts.push(format!(
            "[LATEST CONTINUITY SNAPSHOT (READ-ONLY — DO NOT EMIT <statusdata> IN PASS 1)]\n{latest_status_data}"
        ));
    }

    let mut msgs = vec![PromptMessage::new("system", sys_parts.join("\n\n"))];
    let recent_start = hist_arr.len().saturating_sub(8);
    for cm in &hist_arr[recent_start..] {
        let body = strip_aux_blocks_from_prose(cm.body_raw());
        if body.is_empty() {
            continue;
        }
        let role = if cm.role == "user" {
            "user"
        } else {
            "assistant"
        };
        msgs.push(PromptMessage::new(role, body));
    }
    if !input.terminal_tail.is_empty() {
        msgs.push(PromptMessage::new(
            "system",
            format!(
                "[TERMINAL SCENE TAIL — LAST 2,400 CHARS BEFORE THIS TURN]\n{}",
                input.terminal_tail
            ),
        ));
    }
    if !input.user_text.is_empty() {
        msgs.push(PromptMessage::new("user", input.user_text));
    } else if msgs.len() == 1 {
        msgs.push(PromptMessage::new(
            "user",
            "Continue directly from the current scene.",
        ));
    }
    msgs
}

pub fn append_two_pass_polish_directive(
    final_msgs: &[PromptMessage],
    draft_text: &str,
    terminal_tail: &str,
    audit: Option<&DraftAuditResult>,
    expect_status_data: Option<bool>,
    is_korean_output: bool,
) -> Vec<PromptMessage> {
    let mut list = final_msgs.to_vec();
    let has_status_data =
        expect_status_data.unwrap_or_else(|| has_active_status_data_contract(&list));
    let issues = audit.map(|a| a.issues.as_slice()).unwrap_or(&[]);
    let audit_block = if issues.is_empty() {
        "NONE — Candidate passed all structural checks. Elevate prose cadence, sensory specificity, and strict closing footer order.".to_string()
    } else {
        issues
            .iter()
            .enumerate()
            .map(|(idx, it)| format!("{}. [{}] {}", idx + 1, it.code, it.message))
            .collect::<Vec<_>>()
            .join("\n")
    };
    let korean_numeral_clause = if is_korean_output {
        ", checking idiomatic Korean numeral-counter usage (e.g., `십일 층`/`11층` not `열한 층`, `열한 시` not `십일 시`)"
    } else {
        ""
    };
    let closing_order_clause = if has_status_data {
        "and appending all required closing blocks in exact order (Prose -> <statusdata> -> Card Status Line -> External Memory Packet)."
    } else {
        "and appending any closing status lines or external memory packets required by the active preset, character card, or plugins in exact order (do NOT invent an unrequested <statusdata> block)."
    };

    let mut parts = vec![
        "[TWO-PASS EDITORIAL POLISH — PASS 2 FINISHING]".to_string(),
        format!("Below is a Pass 1 candidate draft produced against the Terminal-First lock. Treat it as your raw material: preserve valid forward plot progress while fixing every listed guard issue, sharpening character voices, cutting crutch intensifier adverbs (e.g., \"아주 천천히\", \"아주 작게\", \"아주 조금\", \"very slowly\", \"とてもゆっくり\" max 1), eliminating parroted echo dialogue{korean_numeral_clause}, balancing sentence rhythm, {closing_order_clause}"),
        "Protect each speaker's living voice (character sheet / Voice Guard cadence, endings like \"~\", humor, warmth, and distinct rhythm) — NEVER over-trim lively dialogue into dry, robotic fragments. Ensure every spoken line is unmistakably clear as to who is speaking before or with the quote, and break up any bare untagged rapid-fire ping-pong dialogue chains (3+ consecutive quote-only lines) by anchoring exchanges in concrete physical action, posture, gaze, silence, or environmental interaction. When RP agency applies, strip every unauthored {{user}} word (including 1-word replies) or action even if earlier assistant turns drifted into puppeting (treat [USER PERSONA] strictly as read-only background). Preserve each character's calibrated situational stakes and outlook-driven reactions (desperation, precarious tension, hope, despair, or relief) and realistic emotional inertia without flattening them into neutral tone or adding melodramatic mood-labeling. Enforce oral and speech physics strictly: never leave crisp fluent dialogue inside a lip-locked kiss, irrumatio, deepthroat, oral sex, or gag beat for an obstructed speaker — either insert an explicit physical separation/withdrawal beat first, or rewrite the obstructed speech into physically plausible choked/gagging/muffled/slurred sounds. Show commonsense physical transitions naturally on-screen (e.g., undressing when entering a bath/shower to wash). In active sexual scenes, preserve both male and female participants' individualized arousal curves — each man's stamina buildup and natural on-page ejaculation once his threshold is crossed, and each woman's distinct erogenous-zone sensitivity, progressive lubrication/wetness, and natural on-page climax once her own threshold is met — rather than synchronizing participants or stalling indefinitely. In hostile, grudge, or status-reversal intimacy, sharpen visceral revulsion/resistance on the repulsed side and vindictive payback plus dark triumph of conquest over a formerly aloof figure on the dominant side — never flatten adversarial friction into bland, deadpan neutrality or recycled cryptic dialogue loops. In non-sexual confrontations with a kidnapper, captor, or hostile aggressor, keep the character's conflict register and visceral resentment sharp rather than collapsing into generic client/employee politeness.".to_string(),
        "CANON & CONTINUITY OVERRIDE: Cross-check the Pass 1 draft against [CHARACTER LORE], [Static World Lorebook] / [World / Module Lorebook], [USER PERSONA], <ARAYA_MEMORY>, and prior chat turns (established relationships, shared residences/locations, known secrets, speech registers, and exact registered image asset tags). If the Pass 1 draft contradicts canon or prior facts (such as forgetting established neighbors/relationships or inventing unregistered image tags), REWRITE those beats to match canon instead of preserving the contradiction. Verify past-event actor/target direction (who acted upon whom in referenced earlier incidents) and fix any accidental role inversion caused by compact or ambiguous phrasing. Eliminate any stray Chinese/Hanzi, Japanese kana, or English words leaked into Korean narration or dialogue. Verify temporal continuity strictly: advance the clock only by actual on-page elapsed time (never invent unprompted multi-day skips, silently bump day counters within the same day, or call same-day/few-hours-ago events \"yesterday\" because of drifted <ARAYA_MEMORY> relative stamps). Never inflate a recalled canon event from a few days ago (e.g., Day 1 vs. Day 4 = 3 days ago) into distant-past phrasing (\"last semester\", \"months ago\", \"long ago\") — match the true day gap against NOW. ALWAYS format the Leave HUD header as `YYYY.MM.DD (Weekday · Day N)` for standard Gregorian settings (matching the real calendar weekday when first anchoring, advancing weekday strictly +1 per day without drifting, and honoring any established story weekday consistently) — or `[In-World Date] ([Cycle/Weekday · ]Day N)` whenever the setting uses a lunar, imperial/reign era, BCE, or custom fantasy calendar — omit the sleep field and drop any stale/fabricated multi-day sleeplessness copied from prior HUDs or character-card status blocks (e.g., BODY lines) across unshown nights unless explicitly proven on page, and preserve exact HUD slot labels (e.g., `• 억결:`, overriding any `• 얽결:` from prior turns).".to_string(),
    ];
    if !terminal_tail.is_empty() {
        parts.push(format!(
            "\n<terminal_scene_tail_anchor>\n{}\n</terminal_scene_tail_anchor>",
            tail_chars(terminal_tail, 1200)
        ));
    }
    parts.push(format!(
        "\n<deterministic_guard_audit>\n{audit_block}\n</deterministic_guard_audit>"
    ));
    parts.push(format!(
        "\n<pass1_candidate_draft>\n{}\n</pass1_candidate_draft>",
        truncate_chars(draft_text, 9000)
    ));
    list.push(PromptMessage::new("system", parts.join("\n")));
    list
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restores_sliding_stripped_tags() {
        let pre = vec![
            PromptMessage::new("system", "Use <hy-status>ok</hy-status>."),
            PromptMessage::new("assistant", "First line here.\n\n<hy-status>s1</hy-status>")
                .with_memo(Some("a1".into())),
            PromptMessage::new("user", "next"),
            PromptMessage::new(
                "assistant",
                "Second line here.\n\n<hy-status>s2</hy-status>",
            )
            .with_memo(Some("a2".into())),
        ];
        let post = vec![
            PromptMessage::new("system", "Use <hy-status>ok</hy-status>."),
            PromptMessage::new("assistant", "First line here.").with_memo(Some("a1".into())),
            PromptMessage::new("user", "next"),
            PromptMessage::new(
                "assistant",
                "Second line here.\n\n<hy-status>s2</hy-status>",
            )
            .with_memo(Some("a2".into())),
        ];
        let restored = restore_sliding_stripped_assistant_tags(&pre, &post);
        assert!(restored[1].content.contains("<hy-status>s1</hy-status>"));
    }

    #[test]
    fn audits_korean_foreign_leaks_and_impersonation() {
        let draft = "서연이 차분하게 숨을 고르며 창밖을 바라보았다. 바람이 불어오고 거리에는 조용한 오후의 햇살이 내려앉아 있었다. 무릎을 그의 손他的手 위로 올렸고 softly 미소 지었다.\n\n[☀️ 03/04 | Park]\n<statusdata>hud</statusdata>";
        let audit = audit_draft_with_deterministic_guards(
            draft,
            &DeterministicAuditOptions {
                prev_assistant_text: "",
                user_text: "창밖을 보자.",
                persona_name: "민수",
                is_rp_mode: true,
                intimate_asset_mode: false,
                registered_assets: None,
            },
        );
        let codes: Vec<&str> = audit.issues.iter().map(|i| i.code.as_str()).collect();
        assert!(codes.contains(&"cjk_language_leak"), "codes={codes:?}");
        assert!(codes.contains(&"english_language_leak"), "codes={codes:?}");
        assert!(codes.contains(&"footer_order_violation"), "codes={codes:?}");
    }

    #[test]
    fn prunes_stale_transient_araya_hooks() {
        let msgs = vec![
            PromptMessage::new(
                "system",
                "<ARAYA_MEMORY>\n[AXIS SUMMARY]\n[P]\n- [T1] 답을 기다리는 중\n- [T1] 비밀 약속을 지켜야 함\n[N]\n- [T4] 산책함\n</ARAYA_MEMORY>",
            ),
            PromptMessage::new("user", "u1"),
            PromptMessage::new("assistant", "a1"),
            PromptMessage::new("user", "u2"),
            PromptMessage::new("assistant", "a2"),
            PromptMessage::new("user", "u3"),
            PromptMessage::new("assistant", "a3"),
            PromptMessage::new("user", "u4"),
            PromptMessage::new("assistant", "a4"),
        ];
        let pruned = prune_stale_araya_pending_hooks(&msgs);
        assert!(!pruned[0].content.contains("답을 기다리는 중"));
        assert!(pruned[0].content.contains("비밀 약속을 지켜야 함"));
    }

    #[test]
    fn hoists_static_bot_block_and_moves_cache_point() {
        let long_static = format!(
            "[Opening rules]\nopening scenario: {}\nPICTURES (cat, dog)",
            "a".repeat(310)
        );
        let mut sys = PromptMessage::new("system", "Main sys");
        sys.cache_point = Some(true);
        let msgs = vec![
            sys,
            PromptMessage::new("assistant", "Hello").with_memo(Some("a1".into())),
            PromptMessage::new("user", "Real input").with_memo(Some("u1".into())),
            PromptMessage::new("system", long_static),
            PromptMessage::new("user", "[Scene]\n{\"latest\":1}"),
            PromptMessage::new("system", "[FINAL OUTPUT LOCK] Stop cleanly."),
        ];
        let normalized = normalize_post_chat_bot_injections(&msgs, &[], "u1", "Real input");
        assert!(normalized[0].cache_point.is_none());
        assert_eq!(normalized[1].cache_point, Some(true));
        assert_eq!(normalized[3].role, "system");
        assert!(normalized[3].content.contains("[Scene]"));
        assert_eq!(normalized[4].content, "Real input");
        assert!(normalized[5].content.contains("[FINAL OUTPUT LOCK]"));
    }

    #[test]
    fn two_pass_preserves_situational_appraisal_aide_and_directive() {
        use crate::builder::{build_direct_prompt_messages, LEAVE_PRESET_ID};
        use crate::types::{CharContext, DirectPromptInput, PromptSnapshot};
        use risustand_core::risup::decode_risup_preset;
        use std::path::PathBuf;

        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../prompt/Leave_RisuAI_Preset.risup");
        let raw_bytes = std::fs::read(&path).expect("Leave_RisuAI_Preset.risup present");
        let decoded = decode_risup_preset(&raw_bytes).expect("decode leave preset");
        let mut preset: PresetData =
            serde_json::from_value(decoded).expect("deserialize leave preset");
        preset.id = LEAVE_PRESET_ID.to_string();

        let snap = PromptSnapshot {
            char_index: Some(0),
            char_name: "Seoyeon".to_string(),
            char_context: Some(CharContext {
                name: "Seoyeon".into(),
                desc: "Archivist under pressure.".into(),
                persona_name: "Minho".into(),
                persona_prompt: "Investigative reporter.".into(),
                ..Default::default()
            }),
            ..Default::default()
        };
        let history = vec![ChatHistoryMessage {
            index: Some(0),
            role: "char".into(),
            raw: Some("The deadline clock ticked down.".into()),
            chat_id: Some("c0".into()),
            ..Default::default()
        }];

        let mut remote = BTreeMap::new();
        remote.insert("toggle_nsfw_mode".to_string(), "3".to_string());
        remote.insert("toggle_sub_intimacy".to_string(), "1".to_string());
        remote.insert("toggle_sub_intimacy_asset".to_string(), "1".to_string());
        remote.insert("toggle_sub_body_repro".to_string(), "1".to_string());

        let built = build_direct_prompt_messages(&DirectPromptInput {
            preset: Some(&preset),
            snap: Some(&snap),
            history_messages: &history,
            user_text: "Show me the ledger.",
            staged_user_chat_id: "u1",
            remote_toggle_values: Some(&remote),
            model_name: "claude-3-7-sonnet",
            ..Default::default()
        });

        let draft_msgs = build_two_pass_draft_messages(&TwoPassDraftInput {
            built_messages: &built,
            history_messages: &history,
            user_text: "Show me the ledger.",
            terminal_tail: "The deadline clock ticked down.",
            char_name: "Seoyeon",
            persona_name: "Minho",
            is_rp_mode: Some(true),
            intimate_asset_mode: true,
            expect_status_data: Some(true),
        });
        let draft_sys = draft_msgs
            .iter()
            .filter(|m| m.role == "system")
            .map(|m| m.content.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        assert!(
            draft_sys.contains("[SUB-AIDE: Situational Appraisal & Outlook Response]"),
            "Pass 1 must preserve Situational Appraisal Sub-AIDE without truncation"
        );
        assert!(draft_sys.contains("SITUATIONAL APPRAISAL & OUTLOOK RESPONSE"));
        assert!(draft_sys.contains("actor/target direction"));
        assert!(draft_sys.contains("off-screen overnight rest"));
        assert!(draft_sys.contains("distant-past phrasing"));
        assert!(draft_sys.contains("INDIVIDUAL MALE AROUSAL & NATURAL EJACULATION"));
        assert!(draft_sys
            .contains("INDIVIDUAL FEMALE AROUSAL, EROGENOUS ZONES, LUBRICATION & NATURAL CLIMAX"));
        assert!(draft_sys.contains("ADVERSARIAL, GRUDGE & POWER-REVERSAL INTIMACY"));
        assert!(draft_sys.contains("kidnapper, captor, blackmailer, or active enemy"));

        let polished = append_two_pass_polish_directive(
            &built,
            "Seoyeon slid the ledger across the desk.",
            "The deadline clock ticked down.",
            None,
            Some(true),
            true,
        );
        let last_sys = &polished.last().expect("polish msg").content;
        assert!(last_sys.contains("calibrated situational stakes and outlook-driven reactions"));
        assert!(last_sys.contains("Enforce oral and speech physics strictly"));
        assert!(last_sys.contains("natural on-page ejaculation"));
        assert!(last_sys.contains("erogenous-zone sensitivity, progressive lubrication/wetness, and natural on-page climax"));
        assert!(last_sys.contains("dark triumph of conquest"));
        assert!(last_sys.contains("actor/target direction"));
        assert!(last_sys.contains("`YYYY.MM.DD (Weekday · Day N)`"));
        assert!(last_sys.contains("custom fantasy calendar"));
        assert!(last_sys
            .contains("ALWAYS format the Leave HUD header as `YYYY.MM.DD (Weekday · Day N)`"));
        assert!(last_sys.contains("prior HUDs or character-card status blocks"));
        assert!(last_sys.contains("`• 억결:`"));
        assert!(last_sys.contains("distant-past phrasing"));
    }

    #[test]
    fn audits_mouth_occupied_fluent_speech_for_irrumatio_and_kiss() {
        let base_opts = DeterministicAuditOptions {
            prev_assistant_text: "",
            user_text: "계속 진행해.",
            persona_name: "민수",
            is_rp_mode: true,
            intimate_asset_mode: false,
            registered_assets: None,
        };

        // 1) Irrumatio with fluent Korean speech -> flagged
        let bad_irrumatio =
            r#"목구멍 깊숙이 밀어 넣자 그녀가 "잠깐만, 숨 막혀서 죽을 것 같아!"라고 외쳤다."#;
        let res1 = audit_draft_with_deterministic_guards(bad_irrumatio, &base_opts);
        assert!(
            res1.issues
                .iter()
                .any(|i| i.code == "mouth_occupied_fluent_speech"),
            "expected mouth_occupied_fluent_speech for irrumatio, got {:?}",
            res1.issues
        );

        // 2) Lip-locked kiss with fluent Korean & English speech -> flagged
        let bad_kiss_ko =
            r#"입술을 깊게 겹친 채로 "나도 사실 오래전부터 기다렸어."라고 또렷이 말했다."#;
        let res2 = audit_draft_with_deterministic_guards(bad_kiss_ko, &base_opts);
        assert!(
            res2.issues
                .iter()
                .any(|i| i.code == "mouth_occupied_fluent_speech"),
            "expected mouth_occupied_fluent_speech for KO kiss, got {:?}",
            res2.issues
        );

        let bad_kiss_en = r#"With their lips still locked, she whispered, "I have been waiting for this all night.""#;
        let res3 = audit_draft_with_deterministic_guards(bad_kiss_en, &base_opts);
        assert!(
            res3.issues
                .iter()
                .any(|i| i.code == "mouth_occupied_fluent_speech"),
            "expected mouth_occupied_fluent_speech for EN kiss, got {:?}",
            res3.issues
        );

        // 3) Properly muffled/choked irrumatio vocalization -> clean
        let ok_irrumatio =
            r#"목구멍 깊숙이 밀어 넣자 "으극…! 으으읍…! 쿨럭…!" 하고 막힌 신음만 흘렸다."#;
        let res4 = audit_draft_with_deterministic_guards(ok_irrumatio, &base_opts);
        assert!(
            !res4
                .issues
                .iter()
                .any(|i| i.code == "mouth_occupied_fluent_speech"),
            "unexpected flag on muffled irrumatio: {:?}",
            res4.issues
        );

        // 4) Explicit separation / withdrawal before clear speech -> clean
        let ok_released = "입술을 깊게 겹친 채 숨을 섞다가 입술을 떼고 \"잠깐만, 숨 좀 돌리자.\"라고 말했다.\n\n목구멍 깊숙이 밀어 넣었다가 입에서 빼내자 기침하며 \"잠깐만, 숨 막혀.\"라고 말했다.";
        let res5 = audit_draft_with_deterministic_guards(ok_released, &base_opts);
        assert!(
            !res5
                .issues
                .iter()
                .any(|i| i.code == "mouth_occupied_fluent_speech"),
            "unexpected flag after release beat: {:?}",
            res5.issues
        );

        // 5) Two-Pass Pass 1 includes ORAL & SPEECH CAUSALITY
        let draft_msgs = build_two_pass_draft_messages(&TwoPassDraftInput {
            built_messages: &[],
            history_messages: &[],
            user_text: "계속 진행해.",
            terminal_tail: "",
            char_name: "서연",
            persona_name: "민수",
            is_rp_mode: Some(true),
            intimate_asset_mode: false,
            expect_status_data: Some(false),
        });
        assert!(draft_msgs[0].content.contains("ORAL & SPEECH CAUSALITY"));
    }

    #[test]
    fn audits_group_sex_intimate_asset_mismatch_and_valid_group_tags() {
        let group_assets = vec![
            "alice_doggy.png".to_string(),
            "alice_mfm.png".to_string(),
            "alice_ffm_2.png".to_string(),
            "groupsex_1.png".to_string(),
            "alice_shy.png".to_string(),
        ];
        let single_only_assets = vec![
            "alice_doggy.png".to_string(),
            "alice_blowjob.png".to_string(),
        ];

        // 1) Group sex prose + 1-on-1 asset when group assets exist -> group mismatch only
        let draft_mismatch =
            "두 남자가 앞뒤로 찔러 넣는 쓰리썸 속에서 양구멍이 동시에 채워졌다.\n<img cmd=\"alice_doggy.png\">";
        let res1 = audit_draft_with_deterministic_guards(
            draft_mismatch,
            &DeterministicAuditOptions {
                prev_assistant_text: "",
                user_text: "계속.",
                persona_name: "민수",
                is_rp_mode: true,
                intimate_asset_mode: true,
                registered_assets: Some(&group_assets),
            },
        );
        let codes1: Vec<&str> = res1.issues.iter().map(|i| i.code.as_str()).collect();
        assert!(
            codes1.contains(&"intimate_asset_group_mismatch"),
            "codes1={codes1:?}"
        );
        assert!(
            !codes1.contains(&"intimate_asset_sfw_fallback"),
            "codes1={codes1:?}"
        );
        let msg1 = &res1
            .issues
            .iter()
            .find(|i| i.code == "intimate_asset_group_mismatch")
            .unwrap()
            .message;
        assert!(msg1.contains("alice_mfm.png") && msg1.contains("groupsex_1.png"));

        // 2) Valid registered group asset -> clean
        for tag in ["alice_mfm.png", "alice_ffm_2.png", "groupsex_1.png"] {
            let ok_draft =
                format!("세 명이 함께 얽힌 쓰리썸 정사가 이어졌다.\n<img cmd=\"{tag}\">");
            let res_ok = audit_draft_with_deterministic_guards(
                &ok_draft,
                &DeterministicAuditOptions {
                    prev_assistant_text: "",
                    user_text: "계속.",
                    persona_name: "민수",
                    is_rp_mode: true,
                    intimate_asset_mode: true,
                    registered_assets: Some(&group_assets),
                },
            );
            assert!(
                res_ok.issues.is_empty(),
                "expected clean result for {tag}, got {:?}",
                res_ok.issues
            );
        }

        // 3) Group sex prose + card with NO group assets -> clean (no hallucination pressure)
        let res_no_group_reg = audit_draft_with_deterministic_guards(
            draft_mismatch,
            &DeterministicAuditOptions {
                prev_assistant_text: "",
                user_text: "계속.",
                persona_name: "민수",
                is_rp_mode: true,
                intimate_asset_mode: true,
                registered_assets: Some(&single_only_assets),
            },
        );
        assert!(
            !res_no_group_reg
                .issues
                .iter()
                .any(|i| i.code == "intimate_asset_group_mismatch"),
            "must not flag mismatch when card registers no group assets: {:?}",
            res_no_group_reg.issues
        );

        // 4) Group sex prose + SFW fallback when group assets exist -> flags BOTH sfw_fallback and group_mismatch
        let sfw_draft =
            "During the threesome, both partners moved in rhythm.\n<img cmd=\"alice_shy.png\">";
        let res_both = audit_draft_with_deterministic_guards(
            sfw_draft,
            &DeterministicAuditOptions {
                prev_assistant_text: "",
                user_text: "Continue.",
                persona_name: "Minho",
                is_rp_mode: true,
                intimate_asset_mode: true,
                registered_assets: Some(&group_assets),
            },
        );
        let codes_both: Vec<&str> = res_both.issues.iter().map(|i| i.code.as_str()).collect();
        assert!(
            codes_both.contains(&"intimate_asset_sfw_fallback"),
            "codes={codes_both:?}"
        );
        assert!(
            codes_both.contains(&"intimate_asset_group_mismatch"),
            "codes={codes_both:?}"
        );

        // 5) Two-Pass Pass 1 includes group/multi-participant asset guidance
        let draft_msgs = build_two_pass_draft_messages(&TwoPassDraftInput {
            built_messages: &[],
            history_messages: &[],
            user_text: "Continue.",
            terminal_tail: "",
            char_name: "Alice",
            persona_name: "Minho",
            is_rp_mode: Some(true),
            intimate_asset_mode: true,
            expect_status_data: Some(false),
        });
        assert!(draft_msgs[0]
            .content
            .contains("group/threesome/MFM/FFM/gangbang/orgy/double-penetration"));
    }

    #[test]
    fn audits_unprompted_multiday_temporal_drift_and_preserves_dialogue() {
        let normal_user = "\"위에 깔 온열매트 하나 가져와.\"";
        let base_opts = DeterministicAuditOptions {
            prev_assistant_text: "",
            user_text: normal_user,
            persona_name: "푸딩",
            is_rp_mode: true,
            intimate_asset_mode: false,
            registered_assets: None,
        };

        // 1) Unprompted KO and EN multi-day narration leaps -> flagged
        for bad in [
            "나흘 후, 창고 문이 다시 열렸다.",
            "4일이 지났다. 그녀는 여전히 방 안에 있었다.",
            "Four days later, the iron door creaked open.",
        ] {
            let res = audit_draft_with_deterministic_guards(bad, &base_opts);
            assert!(
                res.issues
                    .iter()
                    .any(|i| i.code == "temporal_continuity_drift"),
                "expected temporal_continuity_drift for `{bad}`, got {:?}",
                res.issues
            );
        }

        // 2) Explicit user-requested time skip -> clean
        let skip_opts = DeterministicAuditOptions {
            prev_assistant_text: "",
            user_text: "나흘 뒤 아침으로 넘어가자.",
            persona_name: "푸딩",
            is_rp_mode: true,
            intimate_asset_mode: false,
            registered_assets: None,
        };
        let res_skip =
            audit_draft_with_deterministic_guards("나흘 후, 창고 문이 다시 열렸다.", &skip_opts);
        assert!(
            !res_skip
                .issues
                .iter()
                .any(|i| i.code == "temporal_continuity_drift"),
            "unexpected flag when user requested timeskip: {:?}",
            res_skip.issues
        );

        // 3) Dialogue mentioning multi-day duration -> clean
        let dialogue_draft =
            r#"그녀가 차분히 말했다. "사흘 뒤에 정산하자고요. 4일이 지나도 마찬가지예요.""#;
        let res_dialogue = audit_draft_with_deterministic_guards(dialogue_draft, &base_opts);
        assert!(
            !res_dialogue
                .issues
                .iter()
                .any(|i| i.code == "temporal_continuity_drift"),
            "unexpected flag on dialogue: {:?}",
            res_dialogue.issues
        );

        // 4) Pass 1 and Pass 2 include temporal continuity directives
        let draft_msgs = build_two_pass_draft_messages(&TwoPassDraftInput {
            built_messages: &[],
            history_messages: &[],
            user_text: normal_user,
            terminal_tail: "",
            char_name: "한봄이",
            persona_name: "푸딩",
            is_rp_mode: Some(true),
            intimate_asset_mode: false,
            expect_status_data: Some(true),
        });
        assert!(draft_msgs[0]
            .content
            .contains("TIME & ELAPSED-CLOCK CONTINUITY"));

        let polished = append_two_pass_polish_directive(
            &[],
            "남자가 온열매트를 들고 들어왔다.",
            "",
            None,
            Some(true),
            true,
        );
        assert!(polished
            .last()
            .expect("polish")
            .content
            .contains("Verify temporal continuity strictly"));
    }

    #[test]
    fn audits_untagged_dialogue_pingpong_and_expanded_rp_impersonation() {
        let pingpong_3 = "\"뭐?\"\n\n\"같이 가자고.\"\n\n\"같이.\"\n\n봄이가 물병을 집어 들었다.";
        let pingpong_4 = "\"봄이 씨.\"\n\n\"왜.\"\n\n\"그 꿈.\"\n\n\"안 말할 거야.\"";
        let grounded = "봄이가 물병을 내려놓으며 말했다. \"같이 가자고.\"\n\n침대 모서리가 삐걱거렸다. 그녀는 시선을 떨군 채 \"상관없어요.\"라고 덧붙였다.";

        let rp_opts = DeterministicAuditOptions {
            prev_assistant_text: "",
            user_text: "안 돼. 같이 가.",
            persona_name: "푸딩",
            is_rp_mode: true,
            intimate_asset_mode: false,
            registered_assets: None,
        };
        let novel_opts = DeterministicAuditOptions {
            is_rp_mode: false,
            ..rp_opts
        };

        // 1) RP mode with 3 consecutive bare quote lines -> flagged
        let res_rp3 = audit_draft_with_deterministic_guards(pingpong_3, &rp_opts);
        assert!(
            res_rp3
                .issues
                .iter()
                .any(|i| i.code == "untagged_dialogue_pingpong"),
            "expected untagged_dialogue_pingpong in RP mode for 3 bare quotes, got {:?}",
            res_rp3.issues
        );

        // 2) Novel mode with 3 consecutive bare quote lines -> clean; 4 -> flagged
        let res_nov3 = audit_draft_with_deterministic_guards(pingpong_3, &novel_opts);
        assert!(
            !res_nov3
                .issues
                .iter()
                .any(|i| i.code == "untagged_dialogue_pingpong"),
            "unexpected untagged_dialogue_pingpong in Novel mode for 3 bare quotes: {:?}",
            res_nov3.issues
        );
        let res_nov4 = audit_draft_with_deterministic_guards(pingpong_4, &novel_opts);
        assert!(
            res_nov4
                .issues
                .iter()
                .any(|i| i.code == "untagged_dialogue_pingpong"),
            "expected untagged_dialogue_pingpong in Novel mode for 4 bare quotes, got {:?}",
            res_nov4.issues
        );

        // 3) Grounded dialogue with action/attribution -> clean
        let res_grounded = audit_draft_with_deterministic_guards(grounded, &rp_opts);
        assert!(
            !res_grounded
                .issues
                .iter()
                .any(|i| i.code == "untagged_dialogue_pingpong"),
            "unexpected flag on grounded dialogue: {:?}",
            res_grounded.issues
        );

        // 4) Expanded Korean RP impersonation verbs -> flagged in RP mode, clean when authored or in Novel mode
        for bad_rp in ["푸딩이 고개를 저었다.", "푸딩이 자리에서 일어났다."] {
            let r_bad = audit_draft_with_deterministic_guards(bad_rp, &rp_opts);
            assert!(
                r_bad.issues.iter().any(|i| i.code == "rp_impersonation"),
                "expected rp_impersonation for `{bad_rp}`, got {:?}",
                r_bad.issues
            );
            let r_nov = audit_draft_with_deterministic_guards(bad_rp, &novel_opts);
            assert!(
                !r_nov.issues.iter().any(|i| i.code == "rp_impersonation"),
                "unexpected rp_impersonation in Novel mode: {:?}",
                r_nov.issues
            );
            let authored_opts = DeterministicAuditOptions {
                user_text: bad_rp,
                ..rp_opts
            };
            let r_auth = audit_draft_with_deterministic_guards(bad_rp, &authored_opts);
            assert!(
                !r_auth.issues.iter().any(|i| i.code == "rp_impersonation"),
                "unexpected rp_impersonation when user authored `{bad_rp}`: {:?}",
                r_auth.issues
            );
        }

        // 5) Pass 1 and Pass 2 directives include RP agency carryover & anti-ping-pong rules
        let draft_msgs = build_two_pass_draft_messages(&TwoPassDraftInput {
            built_messages: &[],
            history_messages: &[],
            user_text: "괜찮아?",
            terminal_tail: "",
            char_name: "한봄이",
            persona_name: "푸딩",
            is_rp_mode: Some(true),
            intimate_asset_mode: false,
            expect_status_data: Some(true),
        });
        assert!(draft_msgs[0]
            .content
            .contains("Treat [USER PERSONA] strictly as read-only background reference"));
        assert!(draft_msgs[0]
            .content
            .contains("SPEAKER CLARITY & ANTI-PING-PONG BANTER"));

        let polished =
            append_two_pass_polish_directive(&[], "봄이가 눈을 떴다.", "", None, Some(true), true);
        let polish_sys = &polished.last().expect("polish").content;
        assert!(polish_sys.contains("rapid-fire ping-pong dialogue chains"));
        assert!(polish_sys.contains("strip every unauthored {{user}} word"));
    }

    #[test]
    fn reconcile_leave_hayaku_footer_omits_statusdata_when_lib_backend_disables_leave_hud() {
        use crate::builder::{build_direct_prompt_messages, LEAVE_PRESET_ID};
        use crate::types::{CharContext, DirectPromptInput, PromptSnapshot};
        use risustand_core::risup::decode_risup_preset;
        use std::path::PathBuf;

        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../prompt/Leave_RisuAI_Preset.risup");
        let raw_bytes = std::fs::read(&path).expect("Leave_RisuAI_Preset.risup present");
        let decoded = decode_risup_preset(&raw_bytes).expect("decode leave preset");
        let mut preset: PresetData =
            serde_json::from_value(decoded).expect("deserialize leave preset");
        preset.id = LEAVE_PRESET_ID.to_string();

        let snap = PromptSnapshot {
            char_index: Some(0),
            char_name: "Seoyeon".to_string(),
            char_context: Some(CharContext {
                name: "Seoyeon".into(),
                desc: "Archivist.".into(),
                persona_name: "Minho".into(),
                persona_prompt: "Reporter.".into(),
                ..Default::default()
            }),
            ..Default::default()
        };
        let mut remote = BTreeMap::new();
        remote.insert("toggle_memory_backend".to_string(), "3".to_string());
        let mut built = build_direct_prompt_messages(&DirectPromptInput {
            preset: Some(&preset),
            snap: Some(&snap),
            user_text: "Open the file.",
            staged_user_chat_id: "u1",
            remote_toggle_values: Some(&remote),
            model_name: "claude-3-7-sonnet",
            ..Default::default()
        });
        assert!(
            !has_active_status_data_contract(&built),
            "LIB Legacy backend (3) must disable Leave <statusdata> contract"
        );
        built.push(PromptMessage {
            role: "system".to_string(),
            content: "[HAYAKU_STATE_PACKET]\nPlace the packet IMMEDIATELY BEFORE </statusdata>. FINAL CONTENT MUST END WITH: </statusdata>".to_string(),
            ..Default::default()
        });
        let reconciled = reconcile_leave_hayaku_footer_contract(&built);
        let hayaku_msg = &reconciled.last().expect("hayaku msg").content;
        assert!(hayaku_msg.contains("after all prose and any character-card status line"));
        assert!(!hayaku_msg.contains("</statusdata>"));
    }

    #[test]
    fn preset_defines_toggle_handles_multibyte_korean_without_panicking() {
        let preset = PresetData {
            toggle_syntax: "한국어=1\n".to_string(),
            ..Default::default()
        };
        assert!(preset_defines_toggle(&preset, "  한국어  "));
        assert!(!preset_defines_toggle(&preset, "일본어"));
    }
}
