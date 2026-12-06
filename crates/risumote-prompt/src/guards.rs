// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! History selection/normalization, post-chat hoisting, Araya/Hayaku contracts,
//! sliding tag restoration, two-pass draft/polish prompts, and deterministic guards.

use std::collections::{BTreeMap, BTreeSet};

use regress::Regex;
use risumote_core::config::normalize_direct_history_mode;
use serde_json::Value;

use crate::cbs::{tail_chars, truncate_chars};
use crate::lorebook::{escape_regexp_str, regex_replace_all};
use crate::ooc::{
    filter_ooc_turns_from_history, is_emoji_status_bracket_line, is_ooc_assistant_message,
    strip_aux_blocks_from_prose, strip_thoughts_and_reasoning_blocks, ChatHistoryMessage,
};
use crate::types::{
    DraftAuditIssue, DraftAuditResult, ForeignLanguageLeaks, PatternGuardResult, PresetData,
    PromptMessage, ShadowSanitizeResult, TwoPassDraftInput,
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

const RESERVED_STRUCTURAL_TAG_NAMES: &[&str] = &[
    "thinking",
    "thoughts",
    "think",
    "statusdata",
    "ooc",
    "details",
    "summary",
    "div",
    "span",
    "p",
    "br",
    "hr",
    "style",
    "script",
    "button",
    "input",
    "label",
    "form",
    "select",
    "option",
    "table",
    "tr",
    "td",
    "th",
    "ul",
    "ol",
    "li",
    "a",
    "b",
    "i",
    "u",
    "em",
    "strong",
    "code",
    "pre",
    "blockquote",
    "section",
    "article",
    "header",
    "footer",
    "nav",
    "aside",
    "main",
    "figure",
    "figcaption",
    "svg",
    "path",
    "img",
    "picture",
    "video",
    "audio",
    "canvas",
    "araya_memory",
    "user_request",
    "system_message",
];

/// Infers custom XML-like directive tag names whose card/lorebook instructions specify
/// in-story / paragraph-level visual placement (as opposed to end-of-reply status placement),
/// purely from placement semantics rather than tag-name conventions.
pub fn infer_inline_story_tag_names_from_prompt(messages: &[PromptMessage]) -> BTreeSet<String> {
    let leave_meta_re = Regex::with_flags(
        r"^\s*(?:\[(?:LEAVE\b|PROCEDURAL PIPELINE\b|FINAL OUTPUT LOCK\b|RECENCY HARD LOCKS\b|REASONING EXIT GATE\b|SUB-AIDE:|GENRE LENS\b|MODEL ADAPTER\b|EXTERNAL MEMORY BLOCK\b|SURGICAL LANGUAGE-PURITY|PATTERN GUARD\b)|<ARAYA_MEMORY\b)",
        "i",
    )
    .expect("re");
    let section_split_re = Regex::with_flags(r"^(?=\[[A-Za-z가-힣0-9]|#{2,3}\s)", "m").expect("re");
    let tag_exemplar_re = Regex::new(r"<([a-zA-Z][a-zA-Z0-9_-]*)(?=[\s>/])[^>\n]*/?>").expect("re");
    let footer_cue_re = Regex::with_flags(
        r"(?:very\s+end|end\s+of\s+(?:every|each|the)\s+(?:reply|response|turn|message)|after\s+all\s+(?:story|prose)|at\s+the\s+bottom|last\s+line|맨\s*끝|마지막\s*줄|응답(?:의)?\s*(?:맨\s*)?끝|본문\s*뒤|최하단|하단에)",
        "i",
    )
    .expect("re");
    let inline_cue_re = Regex::with_flags(
        r"(?:inside\s+the\s+story|in\s+the\s+story|after\s+a\s+paragraph|between\s+paragraphs|throughout\s+the\s+(?:story|prose|scene)|within\s+the\s+(?:story|prose|narrative)|right\s+after\s+a\s+paragraph|as\s+many\s+or\s+as\s+few|문단\s*(?:뒤|사이|직후|마다)|본문\s*(?:중간|내|안|사이)|이야기\s*안|장면\s*(?:중간|사이)|중간중간)",
        "i",
    )
    .expect("re");

    let mut inline_candidates = BTreeSet::new();
    let mut footer_tags = BTreeSet::new();

    for m in messages {
        if m.role != "system" || leave_meta_re.find(&m.content).is_some() {
            continue;
        }
        let mut starts: Vec<usize> = vec![0];
        for sm in section_split_re.find_iter(&m.content) {
            if sm.start() > 0 {
                starts.push(sm.start());
            }
        }
        for idx in 0..starts.len() {
            let s = starts[idx];
            let e = starts.get(idx + 1).copied().unwrap_or(m.content.len());
            let section = &m.content[s..e];
            if leave_meta_re.find(section).is_some() {
                continue;
            }
            let has_footer = footer_cue_re.find(section).is_some();
            let has_inline = inline_cue_re.find(section).is_some();
            if !has_footer && !has_inline {
                continue;
            }
            for tm in tag_exemplar_re.find_iter(section) {
                let Some(r) = tm.group(1) else {
                    continue;
                };
                let name = section[r].to_ascii_lowercase();
                if name.len() < 2 || RESERVED_STRUCTURAL_TAG_NAMES.contains(&name.as_str()) {
                    continue;
                }
                if has_footer && !has_inline {
                    footer_tags.insert(name);
                } else if has_inline && !has_footer {
                    inline_candidates.insert(name);
                }
            }
        }
    }

    for ft in &footer_tags {
        inline_candidates.remove(ft);
    }
    inline_candidates
}

/// Reconciles conflicting Leave footer vs Hayaku side-write packet placement rules
/// and enforces role-based inline visual directive placement across arbitrary card syntaxes.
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

    let inline_tags = infer_inline_story_tag_names_from_prompt(messages);
    let active_tag_hint = if !inline_tags.is_empty() {
        let joined = inline_tags
            .iter()
            .map(|t| format!("`<{t} ...>`"))
            .collect::<Vec<_>>()
            .join(", ");
        format!(" (including active inline directive {joined})")
    } else {
        String::new()
    };
    let universal_inline_lock = format!(
        "- INLINE VISUAL BEAT PLACEMENT LOCK: Judge every card/lorebook directive strictly by its ROLE, never by tag name or syntax: (a) directives that depict in-story visuals, expressions, outfits, scenes, or illustrations{active_tag_hint} MUST be woven on their own lines THROUGHOUT Step 1 prose right after the paragraphs where the character's expression, gaze, posture, or action shifts (honoring the card's exact syntax and count rules — across a multi-beat scene without a stricter cap, weave 2–3 varied visual beats rather than lumping 1 at the end, even if prior turns had zero); (b) directives that record end-of-turn state/summary belong in Step 3 AFTER `</statusdata>`. NEVER defer in-story visual directives to the footer after `<statusdata>`."
    );

    let step1_re = Regex::new(r"- STEP 1 — IN-WORLD PROSE FIRST:[^\n]*").expect("re");
    let step1_replacement = "- STEP 1 — IN-WORLD PROSE FIRST: Start directly with opening scene prose (never `<statusdata>`, any end-of-turn status block, or metadata); whenever the active card or lorebook defines inline visual, illustration, expression, or scene-media directives (in ANY tag, bracket, or macro syntax), weave varied visual beats at their card-defined line positions BETWEEN story paragraphs right after emotional, posture, or action shifts (honoring the card's exact syntax and count rules — NEVER save a single inline visual directive for the end or place inline visual directives after `<statusdata>`).";
    let inline_lock_re = Regex::new(r"- INLINE VISUAL BEAT PLACEMENT LOCK:[^\n]*").expect("re");

    let final_check_re = Regex::with_flags(r"\[LEAVE FINAL EXECUTION CHECK\b", "i").expect("re");

    let mut out = Vec::with_capacity(messages.len());
    for m in messages {
        if m.role == "assistant" && m.content.to_ascii_lowercase().contains("</statusdata>") {
            let mut copy = m.clone();
            copy.content =
                crate::ooc::dedupe_trailing_status_lines_with_inline_tags(&m.content, &inline_tags);
            out.push(copy);
            continue;
        }
        let mut content = if step1_re.find(&m.content).is_some() {
            regex_replace_all(&step1_re, &m.content, step1_replacement)
        } else {
            m.content.clone()
        };
        if final_check_re.find(&content).is_some() {
            if inline_lock_re.find(&content).is_some() {
                content = regex_replace_all(&inline_lock_re, &content, &universal_inline_lock);
            } else {
                content.push('\n');
                content.push_str(&universal_inline_lock);
            }
        }
        if hayaku_re.find(&content).is_none() || status_tag_re.find(&content).is_none() {
            let mut copy = m.clone();
            copy.content = content;
            out.push(copy);
            continue;
        }
        let s1 = regex_replace_all(&re1, &content, hayaku_footer_replacement);
        let mut next = regex_replace_all(&re2, &s1, hayaku_footer_replacement);
        if next == content {
            next = regex_replace_all(&re3, &content, hayaku_end_replacement);
        }
        content = next;
        let mut copy = m.clone();
        copy.content = content;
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
    let block_re =
        Regex::new(r"<ARAYA_MEMORY\b([^>]*)>\r?\n([\s\S]*?)\r?\n</ARAYA_MEMORY>").expect("re");
    let archive_attr_re = Regex::with_flags(r#"role\s*=\s*["']archive["']"#, "i").expect("re");
    let turn_tag_re = Regex::new(r"(?:\[T(\d+)\b[^\]]*\]|\bNOW:\s*T(\d+)\b)").expect("re");
    let next_sec_re =
        Regex::new(r"\n\[(?:ACTIVE SCENE|ACTIVE CAST|OPEN HOOKS|STORY ARCS|PAST EPISODES)\]")
            .expect("re");
    let p_sec_re = Regex::new(r"(?:^|\n)\[P\]\r?\n([\s\S]*?)(?=\n\[(?:E|W|N|P)\]|$)").expect("re");
    let item_re = Regex::new(r"^\s*-\s*\[T(\d+)\b[^\]]*\]\s*(.+)$").expect("re");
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
        let attrs = block_match.group(1).map(|r| &src[r]).unwrap_or("");
        if archive_attr_re.find(attrs).is_some() {
            out.push(m.clone());
            continue;
        }
        let Some(inner_range) = block_match.group(2) else {
            out.push(m.clone());
            continue;
        };
        let inner = &src[inner_range];
        let mut max_turn_tag = 0usize;
        for tm in turn_tag_re.find_iter(inner) {
            for grp in [1, 2] {
                if let Some(tr) = tm.group(grp) {
                    if let Ok(n) = inner[tr].parse::<usize>() {
                        max_turn_tag = max_turn_tag.max(n);
                    }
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
        let next_block = format!("<ARAYA_MEMORY{attrs}>\n{next_inner}\n</ARAYA_MEMORY>");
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

/// Repairs a false ARAYA-native `[CHARACTER ISOLATION]` off-scene lock inside a live
/// `<ARAYA_MEMORY>` body. ARAYA ≤ v0.4.0 compares the full card title (e.g. `세령, 휴학 중`) with
/// the scene CAST, so while `{{char}}` is on scene under its base name (`CAST: 세령, 푸딩`) it
/// declares the main character absent and orders the model to strip `{{char}}`'s own voice from
/// `세령`. When the "absent" main character's base name (subtitle / parenthetical stripped) or a
/// declared card alias matches an `[ACTIVE SCENE]` CAST name, the false lock is dropped; genuinely
/// unlisted on-scene NPCs keep a multi-cast separation line and a persona role alias keeps its
/// alias-continuity line. Returns `None` (leave untouched) for genuine off-scene isolations.
fn repair_false_araya_native_isolation(
    inner: &str,
    char_aliases: &[String],
    char_lore_body: &str,
) -> Option<String> {
    const HDR: &str = "[CHARACTER ISOLATION]";
    let mut sec_start = None;
    let mut from = 0;
    while let Some(rel) = inner[from..].find(HDR) {
        let pos = from + rel;
        if pos == 0 || inner[..pos].ends_with('\n') {
            sec_start = Some(pos);
            break;
        }
        from = pos + HDR.len();
    }
    let sec_start = sec_start?;
    // The section is the header line plus its directly following `- ` bullet lines.
    let hdr_end = sec_start + HDR.len();
    let mut sec_end = inner[hdr_end..]
        .find('\n')
        .map_or(inner.len(), |i| hdr_end + i);
    while sec_end < inner.len() {
        let line_start = sec_end + 1;
        let line_end = inner[line_start..]
            .find('\n')
            .map_or(inner.len(), |i| line_start + i);
        if !inner[line_start..line_end].trim_start().starts_with('-') {
            break;
        }
        sec_end = line_end;
    }
    let section = &inner[sec_start..sec_end];

    let ko_re = Regex::new(
        r"메인 캐릭터\((.+?)\)는 현재 현장에 부재함\. 현장 인물\((.+?)\)은 .+?와 완전히 별개인 독립 인격체임\.(?: 현장의 '([^'\n]+)'은\(는\) (.+?) 동일 인물임\.)?",
    )
    .expect("re");
    let en_re = Regex::new(
        r"Off-scene lock: (.+?) is NOT in the active scene\. (.+?) is an independent character(?:; '([^'\n]+)' is (.+?))?\.(?=[ \t]*(?:\r?\n|$))",
    )
    .expect("re");
    let (ko, caps) = match ko_re.find(section) {
        Some(c) => (true, c),
        None => (false, en_re.find(section)?),
    };
    let grp = |i: usize| caps.group(i).map(|r| section[r].trim().to_string());
    let absent = grp(1)?;
    let on_scene = grp(2).unwrap_or_default();
    let role_map = grp(3).zip(grp(4));

    fn push_name(target: &mut Vec<String>, s: &str) {
        let t = s.trim();
        if t.chars().count() >= 2 && !target.iter().any(|x| x.eq_ignore_ascii_case(t)) {
            target.push(t.to_string());
        }
    }
    let paren_re = Regex::new(r"\s*\(([^()\n]*)\)\s*").expect("re");
    let strip_parens = |s: &str| regex_replace_all(&paren_re, s, "").trim().to_string();

    // Base names of the "absent" main character: full title, parenthetical-stripped, bilingual
    // parenthetical, and the head before a `, subtitle` / `— subtitle` style separator.
    let mut primary_names: Vec<String> = Vec::new();
    push_name(&mut primary_names, &absent);
    let bare = strip_parens(&absent);
    push_name(&mut primary_names, &bare);
    for pm in paren_re.find_iter(&absent) {
        if let Some(r) = pm.group(1) {
            push_name(&mut primary_names, &absent[r]);
        }
    }
    for sep in [",", "—", "–", "/", "|", " - "] {
        if let Some((head, _)) = bare.split_once(sep) {
            push_name(&mut primary_names, head);
        }
    }
    // Same card as RisuMote's resolved `{{char}}` → also accept its declared aliases.
    if primary_names
        .iter()
        .any(|n| char_aliases.iter().any(|a| a.eq_ignore_ascii_case(n)))
    {
        for a in char_aliases {
            push_name(&mut primary_names, a);
        }
    }
    let is_primary = |name: &str| {
        let clean = strip_parens(name);
        let raw = name.trim();
        primary_names
            .iter()
            .any(|a| a.eq_ignore_ascii_case(&clean) || a.eq_ignore_ascii_case(raw))
    };

    let cast_re = Regex::with_flags(r"^\[ACTIVE SCENE\]\r?\n[^\n]*\|\s*CAST:\s*([^|\r\n]+)", "m")
        .expect("re");
    let cast_raw = cast_re
        .find(inner)
        .and_then(|c| c.group(1))
        .map(|r| strip_parens(&inner[r]))?;
    // Genuine isolation (main character really absent from CAST) → leave ARAYA's note untouched.
    let main_on_scene = cast_raw
        .split([',', '·'])
        .map(str::trim)
        .find(|t| !t.is_empty() && is_primary(t))?
        .to_string();

    // Keep separation only for on-scene NPCs that are neither {{char}} nor named in the card lore
    // (ARAYA's own multi-cast semantics) and are not the persona behind a role label.
    let on_scene = if absent.contains(", ") {
        on_scene.replace(absent.as_str(), "")
    } else {
        on_scene
    };
    let mut genuine: Vec<String> = Vec::new();
    for raw in on_scene.split(", ") {
        let clean = strip_parens(raw);
        if clean.is_empty()
            || is_primary(raw)
            || (!char_lore_body.is_empty() && char_lore_body.contains(clean.as_str()))
            || role_map.as_ref().is_some_and(|(_, who)| *who == clean)
            || genuine.iter().any(|g| g.eq_ignore_ascii_case(&clean))
        {
            continue;
        }
        genuine.push(clean);
    }

    let mut lines: Vec<String> = Vec::new();
    if !genuine.is_empty() {
        let g = genuine.join(", ");
        lines.push(if ko {
            format!(
                "- 다중 인물 분리: 현장의 {g}은(는) {main_on_scene} 카드 설정 밖의 독립 인물임. {main_on_scene}의 말투·욕설·신체 반응·기억·전용 에셋을 {g}에게 섞지 말고 각자의 호칭과 어조(존댓말/반말)를 엄격히 분리할 것."
            )
        } else {
            format!(
                "- Multi-cast lock: {g} is distinct from {main_on_scene}. Keep each character's speech register, habits, memories, and assets strictly separate."
            )
        });
    }
    if let Some((label, who)) = &role_map {
        lines.push(if ko {
            format!("- 호칭 연속성: 현장의 '{label}'은(는) {who} 동일 인물임.")
        } else {
            format!("- Alias continuity: '{label}' is {who}.")
        });
    }
    let replacement = if lines.is_empty() {
        String::new()
    } else {
        format!("{HDR}\n{}", lines.join("\n"))
    };
    let joined = format!(
        "{}{}{}",
        &inner[..sec_start],
        replacement,
        &inner[sec_end..]
    );
    let nl3_re = Regex::new(r"\n{3,}").expect("re");
    Some(
        regex_replace_all(&nl3_re, &joined, "\n\n")
            .trim()
            .to_string(),
    )
}

/// Isolates newly introduced / non-card scene entities inside live `<ARAYA_MEMORY>` blocks so
/// an absent `{{char}}`'s recalled episodes, speech register, tells, and assets do not contaminate
/// a new or secondary NPC, while reconciling role-label aliases (`남자 손님(그)` = `{{user}}`).
/// A false ARAYA-native `[CHARACTER ISOLATION]` lock against an on-scene `{{char}}` whose card
/// title carries a subtitle is repaired first (see `repair_false_araya_native_isolation`).
pub fn isolate_araya_scene_entities(messages: &[PromptMessage]) -> Vec<PromptMessage> {
    if messages.is_empty() {
        return Vec::new();
    }
    let has_araya_live = messages
        .iter()
        .any(|m| m.role == "system" && m.content.contains("<ARAYA_MEMORY"));
    if !has_araya_live {
        return messages.to_vec();
    }

    let char_header_re = Regex::with_flags(
        r"\[(?:CHARACTER LORE\s*[—\-:]\s*|Character:\s*)([^\]\n]+)\]",
        "i",
    )
    .expect("re");
    let char_desc_h2_re = Regex::with_flags(
        r"\[Character Description\]\s*(?:#+\s*)?([^\r\n]+?)(?:\s+profile)?\s*(?:\r?\n|$)",
        "i",
    )
    .expect("re");
    let name_field_re = Regex::with_flags(
        r"(?:^|\n)\s*(?:[-*•]\s*)?(?:이름\s*(?:Name)?|성명|Name|名前)\s*:\s*([^\r\n]+)",
        "i",
    )
    .expect("re");
    let persona_header_re = Regex::with_flags(
        r"\[(?:USER PERSONA\s*[—\-:]\s*|User Persona:\s*|User:\s*)([^\]\n]+)\]",
        "i",
    )
    .expect("re");

    let mut primary_char_name = String::new();
    let mut char_lore_body = String::new();
    let mut persona_name = String::new();
    let mut output_lang = "ko";
    let mut latest_user_text = String::new();
    let mut hud_on_scene = String::new();

    for m in messages {
        if m.role == "system" {
            if m.content.contains("strictly in natural, idiomatic English") {
                output_lang = "en";
            } else if m
                .content
                .contains("strictly in natural, idiomatic Japanese")
            {
                output_lang = "ja";
            }
            if primary_char_name.is_empty() {
                if let Some(cm) = char_header_re.find(&m.content) {
                    if let Some(r) = cm.group(1) {
                        let cand = m.content[r].trim();
                        if !cand.is_empty()
                            && !cand.eq_ignore_ascii_case("character")
                            && !cand.contains("{{")
                        {
                            primary_char_name = cand.to_string();
                            char_lore_body = m.content.clone();
                        }
                    }
                } else if let Some(cm) = char_desc_h2_re.find(&m.content) {
                    if let Some(r) = cm.group(1) {
                        let cand = m.content[r].trim();
                        if !cand.is_empty() && !cand.contains("{{") {
                            primary_char_name = cand.to_string();
                            char_lore_body = m.content.clone();
                        }
                    }
                }
            }
            if persona_name.is_empty() {
                if let Some(pm) = persona_header_re.find(&m.content) {
                    if let Some(r) = pm.group(1) {
                        let cand = m.content[r].trim();
                        if !cand.is_empty()
                            && !cand.eq_ignore_ascii_case("user")
                            && !cand.contains("{{")
                        {
                            persona_name = cand.to_string();
                        }
                    }
                }
            }
        } else if m.role == "user" {
            latest_user_text = m.content.clone();
        }
    }

    let status_block_re =
        Regex::with_flags(r"<statusdata\b[^>]*>([\s\S]*?)(?:</statusdata>|$)", "i").expect("re");
    let hud_on_re =
        Regex::with_flags(r"^\s*[•·\-*]\s*(?:현장|On-Scene|現場)\s*:\s*(.+)$", "m").expect("re");
    for m in messages.iter().rev() {
        if m.role != "assistant" {
            continue;
        }
        if let Some(sm) = status_block_re.find(&m.content) {
            if let Some(sr) = sm.group(1) {
                let hud_txt = &m.content[sr];
                if let Some(om) = hud_on_re.find(hud_txt) {
                    if let Some(orng) = om.group(1) {
                        hud_on_scene = hud_txt[orng].trim().to_string();
                    }
                }
                break;
            }
        }
    }

    let mut char_aliases: Vec<String> = Vec::new();
    fn push_alias(target: &mut Vec<String>, s: &str) {
        let t = s.trim();
        if t.chars().count() >= 2
            && !t.eq_ignore_ascii_case("character")
            && !target.iter().any(|x| x.eq_ignore_ascii_case(t))
        {
            target.push(t.to_string());
        }
    }
    if !primary_char_name.is_empty() {
        push_alias(&mut char_aliases, &primary_char_name);
        for sep in [',', '—', '–', '/', '|', '('] {
            if let Some((head, _)) = primary_char_name.split_once(sep) {
                push_alias(&mut char_aliases, head);
            }
        }
        if let Some((head, _)) = primary_char_name.split_once(" - ") {
            push_alias(&mut char_aliases, head);
        }
    }
    if !char_lore_body.is_empty() {
        if let Some(nm) = name_field_re.find(&char_lore_body) {
            if let Some(nr) = nm.group(1) {
                let raw_line = char_lore_body[nr].trim();
                let paren_re = Regex::new(r"\(([^()\n]{2,32})\)").expect("re");
                for pm in paren_re.find_iter(raw_line) {
                    if let Some(pr) = pm.group(1) {
                        push_alias(&mut char_aliases, &raw_line[pr]);
                    }
                }
                let outside = regex_replace_all(&paren_re, raw_line, "")
                    .trim()
                    .to_string();
                if !outside.is_empty() {
                    push_alias(&mut char_aliases, &outside);
                    let parts: Vec<&str> = outside.split_whitespace().collect();
                    if parts.len() == 2 {
                        for pt in parts {
                            if pt.chars().count() >= 3 && char_lore_body.contains(pt) {
                                push_alias(&mut char_aliases, pt);
                            }
                        }
                    }
                }
            }
        }
    }
    // Derive 2-syllable Korean given-name alias (e.g. "한봄이" -> "봄이") when attested in non-lore context.
    let non_lore_corpus: String = messages
        .iter()
        .filter(|m| m.content != char_lore_body)
        .map(|m| m.content.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    let base_aliases = char_aliases.clone();
    for al in &base_aliases {
        let chs: Vec<char> = al.chars().collect();
        if chs.len() == 3 && chs.iter().all(|c| ('\u{AC00}'..='\u{D7A3}').contains(c)) {
            let given: String = chs[1..].iter().collect();
            let scrubbed = non_lore_corpus.replace(al.as_str(), " ");
            if scrubbed.contains(&given) {
                push_alias(&mut char_aliases, &given);
            }
        }
    }

    let block_re =
        Regex::new(r"<ARAYA_MEMORY\b([^>]*)>\r?\n([\s\S]*?)\r?\n</ARAYA_MEMORY>").expect("re");
    let archive_attr_re = Regex::with_flags(r#"role\s*=\s*["']archive["']"#, "i").expect("re");
    let active_scene_cast_re = Regex::with_flags(
        r"^\[ACTIVE SCENE\]\r?\n[^\n]*\|\s*CAST:\s*([^|\r\n]+)(?:\s*\|\s*[^\r\n]*)?$",
        "m",
    )
    .expect("re");
    let paren_strip_re = Regex::new(r"\s*\([^()\n]*\)\s*").expect("re");
    let crowd_re = Regex::with_flags(
        r"^(?:none|없음|—|-|사람들|행인들|손님들|남자들|여자들|학생들|시민들|점원들|직장인들|crowd|people|passersby|customers|students)$",
        "i",
    )
    .expect("re");
    let role_placeholder_re = Regex::with_flags(
        r"^(?:남자\s*손님|남자손님|여자\s*손님|여자손님|손님|남성\s*손님|여성\s*손님|남자|여자|청년|학생|고객|그|그녀|(?:male|female)\s+(?:customer|guest|client)|customer|guest|client|man|woman|男性客|女性客|お客さん|客)$",
        "i",
    )
    .expect("re");
    let pronoun_tag_re =
        Regex::with_flags(r"\((?:그|그녀|남|여|he|she|him|her|彼|彼女)\)", "i").expect("re");
    let completed_marker_re = Regex::new(r"(?:완료됨|→\s*T\d+\s*완료|\bcompleted\b)").expect("re");
    let turn_header_re = Regex::new(r"\[T(\d+)\b[^\]]*\]").expect("re");
    let standing_rel_re = Regex::with_flags(
        r"관계|Relationship|약속|재회|기한|시까지|시\s*이후|만나기로|기다리|promise|appointment|meet|deadline|約束|再会",
        "i",
    )
    .expect("re");
    let sec_header_re = Regex::with_flags(
        r"^\[(?:AXIS SUMMARY|PAST EPISODES|OPEN HOOKS|ACTIVE CAST|ACTIVE SCENE|STORY ARCS|MEMORY RULES)\b[^\]]*\]\s*$",
        "m",
    )
    .expect("re");
    let nl3_re = Regex::new(r"\n{3,}").expect("re");

    // Drop/rewrite a false native off-scene lock first, so the pass below sees the repaired block.
    let repaired: Vec<PromptMessage> = messages
        .iter()
        .map(|m| {
            if m.role != "system" || !m.content.contains("[CHARACTER ISOLATION]") {
                return m.clone();
            }
            let src = &m.content;
            let Some(bm) = block_re.find(src) else {
                return m.clone();
            };
            let attrs = bm.group(1).map(|r| &src[r]).unwrap_or("");
            if archive_attr_re.find(attrs).is_some() {
                return m.clone();
            }
            let Some(ir) = bm.group(2) else {
                return m.clone();
            };
            match repair_false_araya_native_isolation(&src[ir], &char_aliases, &char_lore_body) {
                Some(next_inner) => {
                    let mut copy = m.clone();
                    copy.content = format!(
                        "{}<ARAYA_MEMORY{attrs}>\n{next_inner}\n</ARAYA_MEMORY>{}",
                        &src[..bm.start()],
                        &src[bm.end()..]
                    );
                    copy
                }
                None => m.clone(),
            }
        })
        .collect();

    let mut out = Vec::with_capacity(repaired.len());
    for m in &repaired {
        if m.role != "system" || !m.content.contains("<ARAYA_MEMORY") {
            out.push(m.clone());
            continue;
        }
        let src = &m.content;
        let Some(bm) = block_re.find(src) else {
            out.push(m.clone());
            continue;
        };
        let attrs = bm.group(1).map(|r| &src[r]).unwrap_or("");
        if archive_attr_re.find(attrs).is_some() {
            out.push(m.clone());
            continue;
        }
        let Some(inner_range) = bm.group(2) else {
            out.push(m.clone());
            continue;
        };
        let inner = &src[inner_range];
        if inner.contains("[SCENE CAST & ENTITY ISOLATION]")
            || inner.contains("[CHARACTER ISOLATION]")
        {
            out.push(m.clone());
            continue;
        }
        let Some(cm) = active_scene_cast_re.find(inner) else {
            out.push(m.clone());
            continue;
        };
        let Some(cast_range) = cm.group(1) else {
            out.push(m.clone());
            continue;
        };
        let cast_raw = inner[cast_range].trim();

        let active_cast_has_persona = !persona_name.is_empty()
            && inner.contains(&format!("- {persona_name}:"))
            || (!persona_name.is_empty() && hud_on_scene.contains(persona_name.as_str()));

        let raw_tokens: Vec<&str> = cast_raw
            .split([',', '·'])
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .collect();
        let mut cast_has_primary = false;
        let mut cast_has_persona_by_name = false;
        for &rt in &raw_tokens {
            let clean = regex_replace_all(&paren_strip_re, rt, "")
                .trim()
                .to_string();
            if !persona_name.is_empty() && clean.eq_ignore_ascii_case(&persona_name) {
                cast_has_persona_by_name = true;
            }
        }

        let mut persona_role_alias: Option<String> = None;
        let mut other_on_scene_npcs: Vec<String> = Vec::new();

        for &rt in &raw_tokens {
            let clean = regex_replace_all(&paren_strip_re, rt, "")
                .trim()
                .to_string();
            if clean.is_empty() || crowd_re.find(&clean).is_some() {
                continue;
            }
            if char_aliases
                .iter()
                .any(|a| clean.eq_ignore_ascii_case(a) || clean == *a)
            {
                cast_has_primary = true;
                continue;
            }
            if !persona_name.is_empty() && clean.eq_ignore_ascii_case(&persona_name) {
                continue;
            }
            if !cast_has_persona_by_name
                && persona_role_alias.is_none()
                && !persona_name.is_empty()
                && role_placeholder_re.find(&clean).is_some()
                && (pronoun_tag_re.find(rt).is_some() || active_cast_has_persona)
            {
                persona_role_alias = Some(rt.to_string());
                continue;
            }
            if !other_on_scene_npcs
                .iter()
                .any(|x| x.eq_ignore_ascii_case(&clean))
            {
                other_on_scene_npcs.push(clean);
            }
        }

        let unlisted_in_card_npcs: Vec<String> = other_on_scene_npcs
            .iter()
            .filter(|npc| char_lore_body.is_empty() || !char_lore_body.contains(npc.as_str()))
            .cloned()
            .collect();

        let user_mentions_primary = char_aliases
            .iter()
            .any(|a| latest_user_text.contains(a.as_str()));
        let primary_char_off_scene = !primary_char_name.is_empty()
            && !char_aliases.is_empty()
            && !cast_has_primary
            && !user_mentions_primary
            && !unlisted_in_card_npcs.is_empty();

        if unlisted_in_card_npcs.is_empty() && persona_role_alias.is_none() {
            out.push(m.clone());
            continue;
        }

        // Collect turn numbers marked as completed inside this memory block (e.g. `완료됨`, `→ T61 완료`).
        let mut completed_turns = BTreeSet::new();
        for line in inner.lines() {
            if completed_marker_re.find(line).is_some() {
                for tm in turn_header_re.find_iter(line) {
                    if let Some(tr) = tm.group(1) {
                        if let Ok(n) = line[tr].parse::<usize>() {
                            completed_turns.insert(n);
                        }
                    }
                }
            }
        }

        // Split `inner` into top-level `[SECTION]` blocks for clean surgical editing.
        struct SecSlice {
            header: String,
            body: String,
        }
        let mut sections: Vec<SecSlice> = Vec::new();
        let mut header_spans: Vec<(usize, usize, String)> = Vec::new();
        for hm in sec_header_re.find_iter(inner) {
            header_spans.push((
                hm.start(),
                hm.end(),
                inner[hm.start()..hm.end()].trim().to_string(),
            ));
        }

        let mut rebuilt = if header_spans.is_empty() {
            inner.to_string()
        } else {
            let preamble = inner[..header_spans[0].0].trim().to_string();
            for i in 0..header_spans.len() {
                let (_, h_end, ref h_txt) = header_spans[i];
                let b_end = if i + 1 < header_spans.len() {
                    header_spans[i + 1].0
                } else {
                    inner.len()
                };
                sections.push(SecSlice {
                    header: h_txt.clone(),
                    body: inner[h_end..b_end].trim().to_string(),
                });
            }

            let mut rendered_secs: Vec<String> = Vec::new();
            if !preamble.is_empty() {
                rendered_secs.push(preamble);
            }

            let episode_split_re = Regex::with_flags(r"^\[T\d+\b[^\]]*\]", "m").expect("re");
            let axis_sub_re = Regex::new(r"^\[([EWNP])\]$").expect("re");
            let axis_item_re = Regex::new(r"^\s*-\s*\[T(\d+)\b[^\]]*\]\s*(.+)$").expect("re");

            for sec in sections {
                if primary_char_off_scene && sec.header == "[PAST EPISODES]" {
                    let starts: Vec<usize> = episode_split_re
                        .find_iter(&sec.body)
                        .map(|m| m.start())
                        .collect();
                    if starts.is_empty() {
                        if other_on_scene_npcs
                            .iter()
                            .any(|npc| sec.body.contains(npc.as_str()))
                        {
                            rendered_secs.push(format!("{}\n{}", sec.header, sec.body));
                        }
                    } else {
                        let mut kept_eps = Vec::new();
                        for j in 0..starts.len() {
                            let s_idx = starts[j];
                            let e_idx = if j + 1 < starts.len() {
                                starts[j + 1]
                            } else {
                                sec.body.len()
                            };
                            let chunk = sec.body[s_idx..e_idx].trim();
                            let mentions_active_npc = other_on_scene_npcs
                                .iter()
                                .any(|npc| chunk.contains(npc.as_str()));
                            let mentions_absent_primary =
                                char_aliases.iter().any(|a| chunk.contains(a.as_str()));
                            let is_done = completed_marker_re.find(chunk).is_some();
                            if mentions_active_npc || (!mentions_absent_primary && !is_done) {
                                kept_eps.push(chunk.to_string());
                            }
                        }
                        if !kept_eps.is_empty() {
                            rendered_secs.push(format!(
                                "{}\n{}",
                                sec.header,
                                kept_eps.join("\n\n")
                            ));
                        }
                    }
                    continue;
                }

                if primary_char_off_scene && sec.header == "[AXIS SUMMARY]" {
                    let mut cur_sub = String::new();
                    let mut sub_order: Vec<String> = Vec::new();
                    let mut sub_items: BTreeMap<String, Vec<String>> = BTreeMap::new();
                    for raw_line in sec.body.lines() {
                        let tr = raw_line.trim();
                        if tr.is_empty() {
                            continue;
                        }
                        if let Some(sm) = axis_sub_re.find(tr) {
                            if let Some(sr) = sm.group(1) {
                                cur_sub = tr[sr].to_string();
                                if !sub_order.contains(&cur_sub) {
                                    sub_order.push(cur_sub.clone());
                                }
                                continue;
                            }
                        }
                        if cur_sub.is_empty() {
                            continue;
                        }
                        let mut keep_line = true;
                        if let Some(im) = axis_item_re.find(tr) {
                            let t_num = im
                                .group(1)
                                .and_then(|r| tr[r].parse::<usize>().ok())
                                .unwrap_or(0);
                            let mentions_active_npc = other_on_scene_npcs
                                .iter()
                                .any(|npc| tr.contains(npc.as_str()));
                            let is_persona_standing = !persona_name.is_empty()
                                && tr.contains(persona_name.as_str())
                                && standing_rel_re.find(tr).is_some();
                            let mentions_absent_primary =
                                char_aliases.iter().any(|a| tr.contains(a.as_str()));
                            let is_completed_turn = completed_turns.contains(&t_num)
                                || completed_marker_re.find(tr).is_some();

                            if mentions_active_npc || is_persona_standing {
                                keep_line = true;
                            } else if is_completed_turn
                                || ((cur_sub == "E" || cur_sub == "N") && mentions_absent_primary)
                            {
                                keep_line = false;
                            }
                        }
                        if keep_line {
                            sub_items
                                .entry(cur_sub.clone())
                                .or_default()
                                .push(raw_line.to_string());
                        }
                    }
                    let mut axis_parts = Vec::new();
                    for sub in sub_order {
                        if let Some(lines) = sub_items.get(&sub).filter(|v| !v.is_empty()) {
                            axis_parts.push(format!("[{sub}]\n{}", lines.join("\n")));
                        }
                    }
                    if !axis_parts.is_empty() {
                        rendered_secs.push(format!("[AXIS SUMMARY]\n{}", axis_parts.join("\n")));
                    }
                    continue;
                }

                if primary_char_off_scene && sec.header == "[OPEN HOOKS]" && !sec.body.is_empty() {
                    let hook_lines: Vec<&str> = sec
                        .body
                        .lines()
                        .map(str::trim)
                        .filter(|l| !l.is_empty())
                        .collect();
                    let all_for_absent_primary = !hook_lines.is_empty()
                        && hook_lines.iter().all(|l| {
                            char_aliases.iter().any(|a| l.contains(a.as_str()))
                                && !other_on_scene_npcs
                                    .iter()
                                    .any(|npc| l.contains(npc.as_str()))
                        });
                    if all_for_absent_primary {
                        let npcs_label = unlisted_in_card_npcs.join(", ");
                        let scoped_hdr = match output_lang {
                            "en" => format!(
                                "[OPEN HOOKS — Off-scene ({primary_char_name}) hooks · unrelated to on-scene {npcs_label}]"
                            ),
                            "ja" => format!(
                                "[OPEN HOOKS — 場面外({primary_char_name})の長期フック · 現場の{npcs_label}とは無関係]"
                            ),
                            _ => format!(
                                "[OPEN HOOKS — 오프씬 인물({primary_char_name}) 관련 장기 훅 · 현재 현장({npcs_label})과 무관]"
                            ),
                        };
                        rendered_secs.push(format!("{scoped_hdr}\n{}", sec.body));
                        continue;
                    }
                }

                if sec.body.is_empty() {
                    rendered_secs.push(sec.header);
                } else {
                    rendered_secs.push(format!("{}\n{}", sec.header, sec.body));
                }
            }
            rendered_secs.join("\n\n")
        };

        let npcs_joined = unlisted_in_card_npcs.join(", ");
        let isolation_note = if primary_char_off_scene {
            match output_lang {
                "en" => {
                    let alias_clause = match persona_role_alias.as_deref() {
                        Some(al) => format!(
                            "{persona_name} (recorded as `{al}` in ARAYA because {npcs_joined} does not know {persona_name}'s name yet)"
                        ),
                        None if !persona_name.is_empty() => persona_name.clone(),
                        None => "Protagonist".to_string(),
                    };
                    format!(
                        "[SCENE CAST & ENTITY ISOLATION]\n- On-Scene Now: {alias_clause}, {npcs_joined} | Off-Scene (Absent): {primary_char_name}\n- Anti-Bleed Quarantine: {npcs_joined} is an independent character, NOT {primary_char_name}. NEVER project [CHARACTER LORE — {primary_char_name}]'s speech register, profanity, signature tells, sexual profile, character-specific image tags, or recalled memories onto {npcs_joined}. Maintain {npcs_joined}'s own social distance, knowledge boundary (unaware of {persona_name}'s name unless introduced and unaware of {primary_char_name}'s private life), and established speech register, and keep any {primary_char_name}-dedicated status block strictly anchored to off-scene {primary_char_name}."
                    )
                }
                "ja" => {
                    let alias_clause = match persona_role_alias.as_deref() {
                        Some(al) => format!(
                            "{persona_name}(ARAYA表記 `{al}` — {npcs_joined}はまだ本名を知らず役割呼称で認識している同一人物)"
                        ),
                        None if !persona_name.is_empty() => persona_name.clone(),
                        None => "主人公".to_string(),
                    };
                    format!(
                        "[SCENE CAST & ENTITY ISOLATION]\n- 現場の人物: {alias_clause}, {npcs_joined} | 不在(オフシーン): {primary_char_name}\n- 人物混同禁止: {npcs_joined}は{primary_char_name}とは全く別の独立した人物である。[CHARACTER LORE — {primary_char_name}]の口調(タメ口・罵倒語)・癖・性的傾向・専用画像タグおよび過去の記憶を{npcs_joined}へ絶対に投影しないこと。{npcs_joined}固有の距離感・立場・知識境界・現在の敬語/口調を維持し、{primary_char_name}専用ステータス欄がある場合は現場の{npcs_joined}と混ぜずオフシーンの{primary_char_name}基準のみで記述すること。"
                    )
                }
                _ => {
                    let alias_clause = match persona_role_alias.as_deref() {
                        Some(al) => format!(
                            "{persona_name}(ARAYA 표기 `{al}` — {npcs_joined} 측이 아직 본명을 몰라 역할 호칭으로 부르는 동일 인물)"
                        ),
                        None if !persona_name.is_empty() => persona_name.clone(),
                        None => "주인공".to_string(),
                    };
                    format!(
                        "[SCENE CAST & ENTITY ISOLATION]\n- 현장 인물: {alias_clause}, {npcs_joined} | 부재(오프씬): {primary_char_name}\n- 인물 혼입 금지: {npcs_joined}은(는) {primary_char_name}와(과) 전혀 다른 독립 인물임. [CHARACTER LORE — {primary_char_name}]의 말투(반말·욕설)·신체 버릇·성적 성향·전용 에셋 태그 및 {primary_char_name}의 과거 기억을 {npcs_joined}에게 절대 투사하지 말 것. {npcs_joined} 고유의 사회적 거리감·직업/상황 입장·지식 경계(소개받기 전까지 {persona_name}의 본명과 {primary_char_name}의 사생활을 모름)와 설정된 말투(존댓말 기조 — 명시적 계기 없는 급작스러운 반말·욕설 전환 금지)를 일관되게 유지하고, {primary_char_name} 전용 카드 상태창은 현장의 {npcs_joined} 상황과 섞지 말고 오프씬 {primary_char_name} 기준으로만 기록할 것."
                    )
                }
            }
        } else if !unlisted_in_card_npcs.is_empty() && !primary_char_name.is_empty() {
            match output_lang {
                "en" => format!(
                    "[SCENE CAST & ENTITY ISOLATION]\n- Multi-Character Separation: {npcs_joined} is an independent character distinct from {primary_char_name}. Keep [CHARACTER LORE — {primary_char_name}]'s speech habits, profanity, tells, and recalled memories strictly on {primary_char_name}, and preserve {npcs_joined}'s own register, social distance, and knowledge boundaries."
                ),
                "ja" => format!(
                    "[SCENE CAST & ENTITY ISOLATION]\n- 複数人物の分離: {npcs_joined}は{primary_char_name}とは別の独立した人物である。[CHARACTER LORE — {primary_char_name}]の口調・罵倒語・癖・記憶を{npcs_joined}に混ぜず、それぞれの呼称・敬語/タメ口・距離感・知識境界を厳格に分離すること。"
                ),
                _ => format!(
                    "[SCENE CAST & ENTITY ISOLATION]\n- 다중 인물 분리: {npcs_joined}은(는) {primary_char_name}와(과) 별개인 독립 인물임. [CHARACTER LORE — {primary_char_name}]의 말투·욕설·버릇·기억을 {npcs_joined}에게 섞지 말고, 각 인물의 호칭·말투(존댓말/반말)·관계 거리감·지식 경계를 엄격히 분리할 것."
                ),
            }
        } else if let Some(ref al) = persona_role_alias {
            match output_lang {
                "en" => format!(
                    "[SCENE CAST & ENTITY ISOLATION]\n- Alias Continuity: `{al}` in [ACTIVE SCENE]/[ACTIVE CAST] refers to {persona_name} (whose name the counterpart does not yet know)."
                ),
                "ja" => format!(
                    "[SCENE CAST & ENTITY ISOLATION]\n- 呼称連続性: [ACTIVE SCENE]/[ACTIVE CAST]の `{al}` は{persona_name}本人を指す(相手はまだ本名を知らない状態)。"
                ),
                _ => format!(
                    "[SCENE CAST & ENTITY ISOLATION]\n- 호칭 연속성: [ACTIVE SCENE]/[ACTIVE CAST]의 `{al}` 표기는 {persona_name} 본인을 가리킴(상대 인물이 아직 본명을 모르는 상태)."
                ),
            }
        } else {
            String::new()
        };

        if !isolation_note.is_empty() {
            rebuilt = format!("{}\n\n{isolation_note}", rebuilt.trim());
        }
        let next_inner = regex_replace_all(&nl3_re, &rebuilt, "\n\n")
            .trim()
            .to_string();
        let next_block = format!("<ARAYA_MEMORY{attrs}>\n{next_inner}\n</ARAYA_MEMORY>");
        let mut copy = m.clone();
        copy.content = format!("{}{}{}", &src[..bm.start()], next_block, &src[bm.end()..]);
        out.push(copy);
    }
    out
}

/// Applies non-cached post-plugin ARAYA sanitization (`prune_stale_araya_pending_hooks` +
/// `isolate_araya_scene_entities`) onto raw OpenAI-format JSON messages while preserving
/// `cache_control` and all extra JSON fields on untouched messages.
pub fn sanitize_araya_openai_messages(raw_msgs: &[Value]) -> Vec<Value> {
    if raw_msgs.is_empty() {
        return Vec::new();
    }
    let has_live_araya = raw_msgs.iter().any(|v| {
        v.get("role").and_then(Value::as_str) == Some("system")
            && v.get("cache_control").is_none()
            && v.get("content")
                .and_then(Value::as_str)
                .is_some_and(|s| s.contains("<ARAYA_MEMORY"))
    });
    if !has_live_araya {
        return raw_msgs.to_vec();
    }
    let typed: Vec<PromptMessage> = raw_msgs
        .iter()
        .map(|v| {
            let role = v
                .get("role")
                .and_then(Value::as_str)
                .unwrap_or("system")
                .to_string();
            let content = match v.get("content") {
                Some(Value::String(s)) => s.clone(),
                Some(Value::Array(arr)) => arr
                    .iter()
                    .filter_map(|p| p.get("text").and_then(Value::as_str))
                    .collect::<Vec<_>>()
                    .join("\n"),
                _ => String::new(),
            };
            PromptMessage::new(role, content)
        })
        .collect();
    let step1 = prune_stale_araya_pending_hooks(&typed);
    let step2 = isolate_araya_scene_entities(&step1);
    raw_msgs
        .iter()
        .enumerate()
        .map(|(i, orig)| {
            if orig.get("role").and_then(Value::as_str) == Some("system")
                && orig.get("cache_control").is_none()
                && orig.get("content").and_then(Value::as_str).is_some()
                && step2.get(i).is_some_and(|m| m.content != typed[i].content)
            {
                let mut cloned = orig.clone();
                if let Some(obj) = cloned.as_object_mut() {
                    obj.insert(
                        "content".to_string(),
                        Value::String(step2[i].content.clone()),
                    );
                }
                cloned
            } else {
                orig.clone()
            }
        })
        .collect()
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
                "- Preserve EVERY non-prose markup tag, inline asset/visual directive, `<statusdata>...</statusdata>` block, trailing status block/line, and HTML comment packet verbatim in its exact position.".to_string(),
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

/// Strips RP-only anti-user-impersonation / anti-puppeteering clauses from card lore,
/// system prompts, or user persona blocks when Novel Mode is active, while preserving
/// NPC-autonomy rules (e.g. "Do not decide Seryeong's feelings") and world lore.
pub fn neutralize_rp_agency_clauses_for_novel_mode(text: &str, persona_name: &str) -> String {
    if text.trim().is_empty() {
        return text.to_string();
    }
    let prohibit_re = Regex::with_flags(
        r"(?:\b(?:never|do\s+not|don't|must\s+not|avoid|forbid|prohibit)\b|only\s+as\s+far\s+as\s+the\s+user\s+wrote|removes?\s+player\s+agency|without\s+removing\s+player\s+agency|anti-?puppeteering|\bno\s+(?:godmoding|puppeting)\b|금지|하지\s*마|하지\s*말|작성하지|묘사하지|결정하지|대신\s*(?:쓰|말|행동)하지|임의로\s*(?:작성|생성|결정|묘사)|사칭\s*(?:금지|하지)|조종\s*(?:금지|하지)|禁止|勝手に|書かない|代弁しない)",
        "i",
    )
    .expect("re");

    let clean_persona = persona_name.trim();
    let target_pat = if clean_persona.chars().count() >= 2
        && !clean_persona.eq_ignore_ascii_case("user")
    {
        let escaped = escape_regexp_str(clean_persona);
        format!(
            r"(?:\{{\{{user\}}\}}|\b(?:the\s+)?user(?:'s)?\b|\bplayer(?:'s)?\b|player\s+agency|user\s+agency|유저|사용자|플레이어|ユーザー|プレイヤー|{escaped})"
        )
    } else {
        r"(?:\{\{user\}\}|\b(?:the\s+)?user(?:'s)?\b|\bplayer(?:'s)?\b|player\s+agency|user\s+agency|유저|사용자|플레이어|ユーザー|プレイヤー)".to_string()
    };
    let target_re = Regex::with_flags(&target_pat, "i").expect("re");

    let object_re = Regex::with_flags(
        r"(?:\b(?:dialogue|dialog|speech|words|lines|thoughts|feelings|decisions|actions|control|agency)\b|(?:act|speak|write)\s+for|puppet|godmod|impersonat|as\s+far\s+as\s+the\s+user\s+wrote|대사|발언|행동|생각|감정|내면|결정|사칭|조종|주도권|セリフ|台詞|発言|行動|思考|感情|代弁)",
        "i",
    )
    .expect("re");

    let is_rp_agency_clause = |segment: &str| -> bool {
        prohibit_re.find(segment).is_some()
            && target_re.find(segment).is_some()
            && object_re.find(segment).is_some()
    };

    let sent_split_re = Regex::new(r"(?<=[.!?。！？])\s+").expect("re");
    let mut changed = false;
    let mut out_lines: Vec<String> = Vec::new();

    for raw_line in text.split('\n') {
        let trimmed = raw_line.trim();
        if trimmed.is_empty() {
            out_lines.push(raw_line.to_string());
            continue;
        }
        if trimmed.chars().count() <= 420 {
            if is_rp_agency_clause(trimmed) {
                changed = true;
                continue;
            }
            out_lines.push(raw_line.to_string());
        } else {
            let sentences = split_with_regex(&sent_split_re, raw_line);
            let mut kept = Vec::new();
            let mut line_changed = false;
            for sent in sentences {
                if !sent.trim().is_empty() && is_rp_agency_clause(sent) {
                    line_changed = true;
                    changed = true;
                } else if !sent.trim().is_empty() {
                    kept.push(sent.trim());
                }
            }
            if !line_changed {
                out_lines.push(raw_line.to_string());
            } else if !kept.is_empty() {
                out_lines.push(kept.join(" "));
            }
        }
    }

    if !changed {
        return text.to_string();
    }
    let joined = out_lines.join("\n");
    let multi_nl = Regex::new(r"\n{3,}").expect("re");
    regex_replace_all(&multi_nl, &joined, "\n\n")
        .trim()
        .to_string()
}

pub struct DeterministicAuditOptions<'a> {
    pub prev_assistant_text: &'a str,
    pub user_text: &'a str,
    pub persona_name: &'a str,
    pub is_rp_mode: bool,
    pub is_novel_mode: bool,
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

fn user_prompt_requests_counting(user_text: &str) -> bool {
    let re = Regex::with_flags(
        r"(?:(?:숫자|초|숨|호흡|박자|걸음|계단|횟수|손가락|몇\s*개|몇\s*번)(?:을|를)?\s*)?(?:세어|세고|세는|세라|세봐|세\s*봐|세기|카운트)|\b(?:count|counting|tally)\b|(?:数え|カウント)",
        "i",
    )
    .expect("re");
    re.find(user_text).is_some()
}

fn detect_counting_habit_cliches(text: &str) -> Vec<String> {
    if text.trim().is_empty() {
        return Vec::new();
    }
    let patterns = [
        Regex::new(
            r"(?:숫자|호흡|박자|리듬|걸음|계단|손가락|횟수|순서|촉감|의자|창문|타일|마디|멈춤|(?:^|[^가-힣])(?:초|숨|문|칸))(?:을|를)?\s*(?:세(?:고|었|며|기|려|는|어|다)|셌다|센다)",
        )
        .expect("re"),
        Regex::new(
            r"세는\s*(?:습관|버릇|사람|얼굴|모양)|(?:숫자|손가락)\s*세기(?:\s*(?:습관|버릇|실패|중단|포기|고착))?",
        )
        .expect("re"),
        Regex::new(
            r"(?:속으로|입속으로|습관처럼|습관적으로|무의식적으로)\s*(?:숫자를?\s*)?(?:세(?:고|었|며|기|려|는|어|다)|셌다|센다)|(?:무엇|무언가|뭔가)를?\s*(?:세(?:고|었|며|는)|셌다|센다)",
        )
        .expect("re"),
        Regex::with_flags(
            r"\b(?:silently\s+|habitually\s+|mentally\s+)?(?:counting|counted|tallying)\s+(?:the\s+)?(?:seconds|breaths|beats|steps|tiles|fingers|numbers|repetitions|chairs|doors)\b|\bhabit\s+of\s+counting\b",
            "i",
        )
        .expect("re"),
        Regex::new(r"(?:数字|秒|息|呼吸|歩数|階段|指|回数)を(?:数え|かぞえ)").expect("re"),
    ];
    let mut matches = Vec::new();
    for re in &patterns {
        for m in re.find_iter(text) {
            let snippet = normalize_spaces(text[m.range()].trim());
            if !snippet.is_empty() && !matches.contains(&snippet) {
                matches.push(snippet);
                if matches.len() >= 5 {
                    return matches;
                }
            }
        }
    }
    matches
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
                        r"{escaped}(?:은|는|이|가)\s+[^.!?\n]{{0,32}}(?:했다|말했다|물었다|되물었다|내뱉었다|중얼거렸다|속삭였다|외쳤다|덧붙였다|받았다|들었다|웃었다|움직였다|대답했다|일어났다|일어섰다|내려놓았다|집어\s*들었다|잡았다|뻗었다|돌아섰다|걸어갔다|나갔다|돌아왔다|앉았다|누웠다|물러났다|물러섰다|내려왔다|비켰다|떼었다|떼어냈다|풀었다|멈췄다|고개를\s*(?:저었|끄덕였|돌렸|들었|숙였)|입을\s*열었|손을\s*(?:뻗|내밀|잡|올렸|떼었|풀었))"
                    ),
                    "",
                ),
                (
                    format!(
                        r"{escaped}의\s+(?:손|양손|손바닥|손가락|손목|팔|몸|무릎|체중|어깨|고개|입술)(?:이|가)\s+[^.!?\n]{{0,16}}(?:떨어졌|물러났|물러섰|풀렸|비켰|내려왔|내려갔|떼어졌|움직였|멈췄|거둬졌|빠져나갔|올라갔|돌아갔)"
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
                        r"\b{escaped}'s\s+(?:hand|hands|arm|arms|grip|fingers|body|weight)\s+(?:pulled\s+back|lifted|dropped|loosened|let\s+go|moved\s+away|shifted\s+off|fell\s+away)\b"
                    ),
                    "i",
                ),
                (
                    format!(
                        r"{escaped}(?:は|が)[^。！？\n]{{0,20}}(?:言った|聞いた|答えた|受け取った|拾った|笑った|頷いた|立ち上がった|歩いた|掴んだ)"
                    ),
                    "",
                ),
                (
                    format!(
                        r"{escaped}の(?:手|腕|指|体|膝|体重)が[^。！？\n]{{0,12}}(?:離れた|引いた|緩んだ|どいた|下りた|止まった)"
                    ),
                    "",
                ),
            ];
            let user_enacted_phys_re = Regex::with_flags(
                r"벗기|벌리|앉|눕|일어나|다가가|물러|돌아|안|끌어|옮기|올리|내리|열|닫|꺼내|잡|\b(?:strip|undress|spread|sit|lie|stand|move|approach|step|hug|pull|lift|open|close|take)\b",
                "i",
            )
            .expect("re");
            let user_has_phys_cmd = user_enacted_phys_re.find(opts.user_text).is_some();
            let phys_exec_re = Regex::with_flags(
                r"내려와|내려왔|내려앉|물러나|물러났|옮겨|옮겼|비켜|비켰|무릎|다리\s*사이|발치|벗기|벗겼|벌리|벌렸|풀었|열었|닫았|\b(?:shifted|moved|slid|kneel|unhook|removed|spread|opened|closed)\b",
                "i",
            )
            .expect("re");
            let unprompted_withdraw_re = Regex::with_flags(
                r"떨어졌|거둬졌|멈췄|\b(?:pulled\s+back|fell\s+away|loosened|let\s+go)\b",
                "i",
            )
            .expect("re");
            let dialogue_verb_re = Regex::with_flags(
                r"말했|물었|되물었|내뱉었|중얼거렸|속삭였|외쳤|덧붙였|대답했|\b(?:said|asked|replied|answered)\b|言った|聞いた|答えた",
                "i",
            )
            .expect("re");
            for (pat, flags) in persona_patterns {
                if let Ok(re) = Regex::with_flags(&pat, flags) {
                    if let Some(m) = re.find(&visible_draft) {
                        let snippet = normalize_spaces(&visible_draft[m.start()..m.end()]);
                        let head = truncate_chars(&snippet, 14).to_lowercase();
                        if !user_norm_lower.contains(&head) {
                            if user_has_phys_cmd
                                && phys_exec_re.find(&snippet).is_some()
                                && dialogue_verb_re.find(&snippet).is_none()
                                && unprompted_withdraw_re.find(&snippet).is_none()
                            {
                                continue;
                            }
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
                message: "RP agency violation detected (inventing {{user}} actions/dialogue, possessive body-part disengagement like `{{user}}의 손이 떨어졌다`, or third-person proxying via 그가/그녀가 / he/she / 彼/彼女). Delete every invented {{user}} beat, preserve any mounted/pinned physical posture instead of teleporting a pinned NPC away, and stop cleanly at the NPC/world reaction.".into(),
            });
        }
    }

    // 2b) Novel Mode silent-protagonist & pronoun-only check
    if opts.is_novel_mode && !opts.is_rp_mode && visible_draft.chars().count() >= 120 {
        let user_silence_re = Regex::with_flags(
            r"(?:아무\s*말도\s*(?:하지|안)|말\s*없이|말없이|입을\s*다물|침묵(?:을|만|하며|한\s*채)|대답하지\s*않|묵묵히|혼자\s*있는|단독\s*시점|자고\s*있|잠든|기절|재갈|stay\s+silent|say\s+nothing|without\s+speaking|doesn'?t\s+speak|remains?\s+silent|off-?scene|solo\s+scene|黙ったまま|何も言わ|無言で)",
            "i",
        )
        .expect("re");
        if user_silence_re.find(opts.user_text).is_none() {
            let mut paras: Vec<String> = Vec::new();
            for raw_line in visible_draft.split('\n') {
                let trimmed = raw_line.trim();
                if trimmed.is_empty() {
                    continue;
                }
                let lower = trimmed.to_ascii_lowercase();
                if (lower.starts_with('<') && lower.ends_with('>'))
                    || (trimmed.starts_with("{{") && trimmed.ends_with("}}"))
                    || trimmed.starts_with("◈CG")
                    || trimmed.starts_with("⏱️")
                    || trimmed.starts_with('#')
                    || trimmed.starts_with("---")
                    || is_emoji_status_bracket_line(trimmed)
                    || (trimmed.starts_with('[') && trimmed.ends_with(']'))
                {
                    continue;
                }
                paras.push(trimmed.to_string());
            }

            let quote_span_re =
                Regex::new(r"“[^”\n]+”|\x22[^\x22\n]+\x22|「[^」\n]+」|『[^』\n]+』").expect("re");
            let quote_strip_re =
                Regex::new(r"“[^”\n]*”|\x22[^\x22\n]*\x22|「[^」\n]*」|『[^』\n]*』").expect("re");
            let sent_split_re = Regex::new(r"(?<=[.!?…。！？])\s+").expect("re");

            let clean_persona = opts.persona_name.trim();
            let has_named_persona =
                clean_persona.chars().count() >= 2 && !clean_persona.eq_ignore_ascii_case("user");
            let persona_label = if has_named_persona {
                clean_persona
            } else {
                "{{user}}"
            };

            let persona_speech_re = if has_named_persona {
                let escaped = escape_regexp_str(clean_persona);
                let pat = format!(
                    r"(?:(?:^|[.!?…”’\x22\n]\s*){escaped}(?:은|는|이|가|도)\s+[^.!?\n]{{0,45}}(?:말했|물었|되물었|답했|대답했|받아쳤|덧붙였|내뱉었|웃으며|피식|씩\s*웃|입을\s*열|중얼거렸|속삭였|외쳤|건넸|던졌|찔렀|놀렸|받았|응수했|대꾸했|끼어들었|말을\s*이|입을\s*뗐|꺼냈|물어봤|웃었|농담|장난|대꾸|응수|반박|제안|부탁|청했|투덜|소리쳤|대답|질문)|{escaped}의\s*(?:목소리|말투|대답|웃음소리|음성)|(?:^|\s){escaped}\s*[:：]|\b{escaped}\s+(?:said|asked|replied|answered|retorted|teased|added|murmured|whispered|laughed|chuckled|grinned|smiled|shrugged|leaned|stepped|cut\s+in|shot\s+back|chimed\s+in|offered|countered|spoke|called|rejoined|sighed|quipped|protested|insisted|interjected)\b|(?:^|[。！？「」『』\n]\s*){escaped}(?:は|が|も)(?!\s*(?:言った言葉|の言葉))[^。！？\n]{{0,24}}(?:言っ|聞い|答え|返し|笑っ|呟い|囁い|口を開|尋ね|からかっ))"
                );
                Regex::with_flags(&pat, "i").ok()
            } else {
                None
            };
            let persona_start_re = if has_named_persona {
                let escaped = escape_regexp_str(clean_persona);
                let pat = format!(
                    r"^(?:{escaped}(?:은|는|이|가|도)\b|{escaped}\s+\w|{escaped}(?:は|が|も))"
                );
                Regex::with_flags(&pat, "i").ok()
            } else {
                None
            };
            let any_speech_verb_re = Regex::with_flags(
                r"(?:말했|물었|되물었|답했|대답했|받아쳤|덧붙였|내뱉었|속삭였|중얼거렸|외쳤|대꾸했|응수했|\b(?:said|asked|replied|answered|whispered|murmured|retorted)\b|言った|聞いた|答えた)",
                "i",
            )
            .expect("re");

            let pronoun_speech_re = Regex::with_flags(
                r"(?:(?:^|[.!?…”’\x22\n]\s*)(?:그가|그는|그도|그녀가|그녀는|그녀도)\s+[^.!?\n]{0,40}(?:말했|물었|되물었|답했|대답했|받아쳤|덧붙였|내뱉었|웃으며|피식|씩\s*웃|입을\s*열|중얼거렸|속삭였|외쳤|건넸|던졌|찔렀|놀렸|받았|응수했|대꾸했|끼어들었|말을\s*이|입을\s*뗐|꺼냈|물어봤|웃었|농담|장난|대꾸|응수|반박|제안)|(?:^|[.!?…”’\x22\n]\s*)(?:he|she)\s+(?:said|asked|replied|answered|retorted|teased|added|murmured|whispered|laughed|chuckled|grinned|shot\s+back|cut\s+in|offered|countered|spoke|quipped)\b|(?:^|[。！？「」『』\n]\s*)(?:彼|彼女)(?:は|が|も)[^。！？\n]{0,20}(?:言った|聞いた|答えた|返した|笑った|呟いた|囁いた|口を開いた|尋ねた|からかった)|(?:^|[.!?…”’\x22\n]\s*)(?:내가|나는|나도)\s+[^.!?\n]{0,36}(?:말했|물었|되물었|답했|대답했|받아쳤|덧붙였|웃으며|입을\s*열|중얼거렸|건넸|던졌|응수했|대꾸했|물어봤|웃었)|(?:^|[.!?…”’\x22\n]\s*)I\s+(?:said|asked|replied|answered|retorted|teased|added|murmured|laughed|chuckled|grinned|quipped)\b|(?:^|[。！？「」『』\n]\s*)(?:俺|僕|私)(?:は|が|も)[^。！？\n]{0,20}(?:言った|聞いた|答えた|返した|笑った|呟いた|尋ねた))",
                "i",
            )
            .expect("re");

            let is_protagonist_speech_seg = |seg: &str, allow_action_beat: bool| -> bool {
                let s = seg.trim();
                if s.is_empty() {
                    return false;
                }
                if persona_speech_re
                    .as_ref()
                    .is_some_and(|re| re.find(s).is_some())
                {
                    return true;
                }
                if pronoun_speech_re.find(s).is_some() {
                    return true;
                }
                if allow_action_beat
                    && persona_start_re
                        .as_ref()
                        .is_some_and(|re| re.find(s).is_some())
                    && any_speech_verb_re.find(s).is_none()
                {
                    return true;
                }
                false
            };

            let mut quote_para_count = 0usize;
            let mut protagonist_spoken_beats = 0usize;
            let mut narration_parts: Vec<String> = Vec::with_capacity(paras.len());
            let mut stripped_paras: Vec<String> = Vec::with_capacity(paras.len());
            let mut has_quote: Vec<bool> = Vec::with_capacity(paras.len());

            for p in &paras {
                let q = quote_span_re.find(p).is_some();
                let stripped = regex_replace_all(&quote_strip_re, p, " ")
                    .trim()
                    .to_string();
                has_quote.push(q);
                narration_parts.push(stripped.clone());
                stripped_paras.push(stripped);
            }

            for i in 0..paras.len() {
                if !has_quote[i] {
                    continue;
                }
                quote_para_count += 1;
                let cur_narration = &stripped_paras[i];
                let mut matched = is_protagonist_speech_seg(cur_narration, true);

                if !matched && i > 0 && !stripped_paras[i - 1].is_empty() {
                    let indirect_speech_re =
                        Regex::new(r"(?:다고|라고|냐고|자고)[.!?…]*(?:\s|$)").expect("re");
                    if indirect_speech_re.find(&stripped_paras[i - 1]).is_none() {
                        let prev_sents = split_with_regex(&sent_split_re, &stripped_paras[i - 1]);
                        if let Some(last_sent) =
                            prev_sents.iter().rev().find(|s| !s.trim().is_empty())
                        {
                            if is_protagonist_speech_seg(last_sent, !has_quote[i - 1]) {
                                matched = true;
                            }
                        }
                    }
                }
                if !matched
                    && cur_narration.is_empty()
                    && i + 1 < paras.len()
                    && !stripped_paras[i + 1].is_empty()
                {
                    let indirect_speech_re =
                        Regex::new(r"(?:다고|라고|냐고|자고)[.!?…]*(?:\s|$)").expect("re");
                    if indirect_speech_re.find(&stripped_paras[i + 1]).is_none() {
                        let next_sents = split_with_regex(&sent_split_re, &stripped_paras[i + 1]);
                        if let Some(first_sent) = next_sents.iter().find(|s| !s.trim().is_empty()) {
                            if is_protagonist_speech_seg(first_sent, false) {
                                matched = true;
                            }
                        }
                    }
                }
                if matched {
                    protagonist_spoken_beats += 1;
                }
            }

            let narration_all = narration_parts.join("\n");
            let persona_mentions = if has_named_persona {
                let escaped = escape_regexp_str(clean_persona);
                Regex::with_flags(&escaped, "i")
                    .ok()
                    .map(|re| re.find_iter(&narration_all).count())
                    .unwrap_or(0)
            } else {
                0
            };

            if quote_para_count >= 2 && protagonist_spoken_beats == 0 {
                let name_note = if has_named_persona && persona_mentions == 0 {
                    format!(" and never refers to {persona_label} by name in narration")
                } else {
                    String::new()
                };
                issues.push(DraftAuditIssue {
                    code: "novel_silent_protagonist".into(),
                    message: format!(
                        "Novel Mode silent-protagonist violation: the draft has {quote_para_count} quoted dialogue paragraphs but 0 direct quoted spoken lines attributed to {persona_label}{name_note}. Rewrite the scene so {persona_label} actively speaks in at least 2-3 natural direct quoted lines (\"...\") — NOT indirect speech summaries or mute backdrop — with explicit name grounding ({persona_label}) and physical/verbal reactions matching [USER PERSONA], overriding any RP-agency bans in card lorebook or persona."
                    ),
                });
            } else if has_named_persona
                && visible_draft.chars().count() >= 300
                && persona_mentions == 0
            {
                let bare_pronoun_re = Regex::new(
                    r"(?:그가|그는|그의|그를|그에게|그녀가|그녀는|그녀의|그녀를|그녀에게)",
                )
                .expect("re");
                let pronoun_count = bare_pronoun_re.find_iter(&narration_all).count();
                if pronoun_count >= 2 {
                    issues.push(DraftAuditIssue {
                        code: "novel_protagonist_pronoun_only".into(),
                        message: format!(
                            "Novel Mode protagonist-grounding issue: {persona_label} is referred to only via third-person pronouns ({pronoun_count} times) with 0 explicit name mentions in narration. Anchor {persona_label} explicitly by name in narration while keeping unknown NPC dialogue free of {persona_label}'s name if unintroduced."
                        ),
                    });
                }
            }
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

    // 3b) Invented counting-habit cliche check (prose + <statusdata> HUD)
    if !user_prompt_requests_counting(opts.user_text) {
        let mut counting_hits = detect_counting_habit_cliches(&visible_draft);
        let status_block_re =
            Regex::with_flags(r"<statusdata\b[^>]*>([\s\S]*?)(?:</statusdata>|$)", "i")
                .expect("re");
        let hud_counting_re =
            Regex::new(r"(?:숫자|손가락)\s*세(?:기|는|고|었)|세는\s*(?:습관|버릇)").expect("re");
        for sm in status_block_re.find_iter(draft_text) {
            if let Some(range) = sm.group(1) {
                let inner = &draft_text[range];
                for hit in detect_counting_habit_cliches(inner) {
                    if !counting_hits.contains(&hit) && counting_hits.len() < 5 {
                        counting_hits.push(hit);
                    }
                }
                for hm in hud_counting_re.find_iter(inner) {
                    let snippet = normalize_spaces(inner[hm.range()].trim());
                    if !snippet.is_empty()
                        && !counting_hits.contains(&snippet)
                        && counting_hits.len() < 5
                    {
                        counting_hits.push(snippet);
                    }
                }
            }
        }
        if !counting_hits.is_empty() {
            let preview = counting_hits.join(", ");
            issues.push(DraftAuditIssue {
                code: "counting_habit_cliche".into(),
                message: format!(
                    "Invented character counting-habit cliche detected ({preview}). Remove unprompted counting/tallying habits from prose and HUD/status lines unless explicitly defined in the character card or requested by the user; show tension, focus, or endurance through varied physical action, posture, gaze, silence, or surroundings instead."
                ),
            });
        }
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

    // 4c) Leading dialogue/input shadow check (unquoted or prefixed full-line user echo)
    if !issues.iter().any(|i| i.code == "user_quote_echo") {
        let shadow = strip_leading_dialogue_shadow(&visible_draft, opts.user_text);
        if shadow.removed_lines > 0 {
            issues.push(DraftAuditIssue {
                code: "user_quote_echo".into(),
                message: "Leading dialogue shadow detected: opening line repeats the user's input verbatim. Delete the echoed user line and open directly with the NPC's own reaction or action.".into(),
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

    // 8b) Smooth, calm, uninterrupted spoken dialogue during active thrusting
    {
        let sexual_context_re = Regex::with_flags(
            r"(?:삽입|관통|추삽|허리짓|피스톤|박아|처박|쑤셔|질\s*안|질내|보지|자지|귀두|성기|자궁|애액|정액|사정|전라|나체|알몸|후배위|뒤치기|정상위|기승위|측위|대면좌위|신음|교성|쾌감|절정|질\s*벽|내벽|안쪽\s*벽|\b(?:penetrat(?:ion|ing|ed)|thrust(?:ing|s)?\s+(?:into|inside)|cock|pussy|vagina|cum|ejaculat(?:ion|ed|ing)|orgasm|moan(?:ing|ed)?|doggystyle|missionary|cowgirl|naked|nude)\b|挿入|ピストン|膣|精液|射精|絶頂|喘ぎ|正常位|後背位)",
            "i",
        )
        .expect("re");
        let has_sexual_context = opts.intimate_asset_mode
            || sexual_context_re.find(opts.user_text).is_some()
            || sexual_context_re.find(opts.prev_assistant_text).is_some()
            || sexual_context_re.find(&visible_draft).is_some();

        if has_sexual_context {
            let active_thrust_re = Regex::with_flags(
                r#"(?:허리(?:를|가)\s*(?:[^\s.!?"“”']+\s+){0,3}(?:움직이|흔들|부딪|처박|박아|짓누르|밀어\s*넣|퍼부|격렬)|허리\s*움직임|허리짓|추삽|피스톤|(?:안쪽|질\s*안|보지|자궁|항문|뒤)(?:을|를|에|으로|까지)?\s*(?:[^\s.!?"“”']+\s+){0,2}(?:찌르|찔러|박아|처박|쑤시|쑤셔|관통|파고들|부딪히|밀어\s*넣|쳐올리)|깊숙이\s*(?:찌르|찔러|박아|처박|밀어\s*넣|쳐올리)|\b(?:thrust(?:ing|s)?\s+(?:in(?:to|side)?|deep|hard|faster|again|steadily)|pounding\s+(?:in(?:to)?|her|him)|driving\s+(?:into|deep(?:er)?\s+into)|pumping\s+(?:into|in\s+and\s+out)|slamming\s+(?:into|his\s+hips))\b|腰を(?:動かし|振|打ち付け|叩きつけ|押し付け)|ピストン|奥(?:を|まで|に)(?:突い|突き|貫|押し込))"#,
                "i",
            )
            .expect("re");
            let thrust_stop_re = Regex::with_flags(
                r"(?:움직임(?:이|을)\s*(?:멈췄|멈추|멎었|멎고|거두)|허리(?:를|가)\s*(?:멈췄|멈추|멎었)|(?:안에서|몸에서|질에서)\s*(?:빼냈|빠져나왔|뽑아냈)|물러났|물러섰|몸을\s*떼|\b(?:stopped\s+(?:moving|thrusting)|stilled\s+inside|pulled\s+out|slipped\s+out|withdrew\s+from)\b|動きを止め|腰を止め|引き抜い|抜け落ち)",
                "i",
            )
            .expect("re");
            let para_sep_re = Regex::new(r"\r?\n\s*\r?\n").expect("re");
            let quote_re =
                Regex::new(r#"(?:["“]([^"”\n]{2,200})["”]|[「『]([^」』\n]{2,200})[」』])"#)
                    .expect("re");
            let vocal_cue_re = Regex::with_flags(
                r"(?:으으+음|으으+응|으응|으읍|흐읍|흐읏|하읏|아읏|응읏|으읏|으윽|으극|크윽|커억|으으+(?:$|[^가-힣])|아앙|하앙|흐앙|아악|으악|아흐|하아|흐아|하앗|아앗|아아+|으긋|끄응|흐윽|으흑|허억|흐으|아으|하으|(?:^|[^가-힣])(?:읏|앗|흑|흣|헉|윽|악|큿|으(?=[….\-—!,]))(?:$|[^가-힣])|\b(?:ah+|aah+|hah+|ngh+|mgh+|mm+h?|uh+|oh+|ugh+|nngh+|ghk|hngh|ghh+|urgh+|argh+|kgh+|grh+|hn+gh?)\b|あっ|あぁ|んっ|んぁ|はぁ|はっ|ひっ|くっ|うっ|ふぁ|やっ|いっ|ぁっ|ぐっ|ぎっ|あがっ|うぅ)",
                "i",
            )
            .expect("re");
            let stutter_re = Regex::new(
                r"(?:([가-힣])[,.…\s-]{1,3}\1|\b([A-Za-z]{1,3})[-—]\2|([ぁ-んァ-ヶ])[、。…っ\s-]{1,2}\3|っ[、。…!！])",
            )
            .expect("re");
            let breath_break_re = Regex::new(r"(?:…|\.{2,}|—|--)").expect("re");

            let mut in_active_thrust = active_thrust_re.find(opts.user_text).is_some()
                && thrust_stop_re.find(opts.user_text).is_none();
            let mut active_spans: Vec<&str> = Vec::new();

            for para in split_with_regex(&para_sep_re, &visible_draft) {
                let mut pos = 0usize;
                while pos < para.len() {
                    if in_active_thrust {
                        if let Some(stop_m) = thrust_stop_re.find(&para[pos..]) {
                            if stop_m.start() > 0 {
                                active_spans.push(&para[pos..pos + stop_m.start()]);
                            }
                            pos += stop_m.end();
                            in_active_thrust = false;
                        } else {
                            active_spans.push(&para[pos..]);
                            break;
                        }
                    } else if let Some(start_m) = active_thrust_re.find(&para[pos..]) {
                        pos += start_m.end();
                        in_active_thrust = true;
                    } else {
                        break;
                    }
                }
            }

            let mut substantive_quotes = 0usize;
            let mut fractured_dialogue_quotes = 0usize;
            let mut smooth_quotes: Vec<String> = Vec::new();
            let mut max_smooth_is_long = false;

            for span in active_spans {
                for qm in quote_re.find_iter(span) {
                    let q = qm
                        .group(1)
                        .or_else(|| qm.group(2))
                        .map(|r| span[r].trim())
                        .unwrap_or("");
                    if q.is_empty() || q.contains([':', '{', '}', '[', ']']) {
                        continue;
                    }
                    let has_cjk_or_hangul = q.chars().any(|c| {
                        ('\u{AC00}'..='\u{D7A3}').contains(&c)
                            || ('\u{3040}'..='\u{30FF}').contains(&c)
                            || ('\u{4E00}'..='\u{9FFF}').contains(&c)
                    });
                    let count_core_chars = |s: &str| -> usize {
                        s.chars()
                            .filter(|c| {
                                ('\u{AC00}'..='\u{D7A3}').contains(c)
                                    || ('\u{3040}'..='\u{30FF}').contains(c)
                                    || ('\u{4E00}'..='\u{9FFF}').contains(c)
                                    || c.is_ascii_alphabetic()
                            })
                            .count()
                    };
                    let core_chars = count_core_chars(q);
                    let ascii_words = q.split_whitespace().count();
                    if has_cjk_or_hangul {
                        if core_chars < 6 {
                            continue;
                        }
                    } else if core_chars < 14 || ascii_words < 3 {
                        continue;
                    }

                    // Skip pure moan-only quotes (no substantive words left once vocalizations are stripped)
                    let stripped_vocal = regex_replace_all(&vocal_cue_re, q, " ");
                    let stripped_core = count_core_chars(&stripped_vocal);
                    let stripped_ascii_words = stripped_vocal
                        .split_whitespace()
                        .filter(|w| w.chars().any(|c| c.is_ascii_alphabetic()))
                        .count();
                    if has_cjk_or_hangul {
                        if stripped_core < 4 {
                            continue;
                        }
                    } else if stripped_core < 8 || stripped_ascii_words < 2 {
                        continue;
                    }

                    substantive_quotes += 1;
                    let has_vocal = vocal_cue_re.find(q).is_some();
                    let has_stutter = stutter_re.find(q).is_some();
                    let has_breath_break = breath_break_re.find(q).is_some();

                    if has_vocal || has_stutter {
                        fractured_dialogue_quotes += 1;
                    } else if !has_breath_break {
                        if (has_cjk_or_hangul && core_chars >= 18)
                            || (!has_cjk_or_hangul && ascii_words >= 7)
                        {
                            max_smooth_is_long = true;
                        }
                        if smooth_quotes.len() < 3 {
                            smooth_quotes.push(format!("\"{}\"", truncate_chars(q, 36)));
                        }
                    }
                }
            }

            let trigger = if opts.is_rp_mode {
                smooth_quotes.len() >= 2
                    || max_smooth_is_long
                    || (substantive_quotes >= 2 && fractured_dialogue_quotes == 0)
            } else {
                fractured_dialogue_quotes == 0
                    && (smooth_quotes.len() >= 2 || max_smooth_is_long || substantive_quotes >= 2)
            };

            if trigger {
                let sample = if smooth_quotes.is_empty() {
                    "calm/ellipsis-only mid-thrust lines with zero hitches or vocalizations"
                        .to_string()
                } else {
                    smooth_quotes.join("; ")
                };
                issues.push(DraftAuditIssue {
                    code: "mid_thrust_smooth_dialogue".into(),
                    message: format!(
                        "Smooth, calm, uninterrupted spoken dialogue during active thrusting ({sample}). Break INSIDE the receiving speaker's mid-thrust sentences themselves with thrust-jarred hitches, stuttered syllables, gasps, pain winces, whimpers, or moans (use hard strained/pain cues like \"윽/으윽/크윽\" for resistance/pain, or breathy cues like \"하아/흐읏\" when arousal/stimulation is present — never stamping one stock erotic moan into resistance or non-pleasure beats); emitting a standalone moan line elsewhere does NOT excuse smooth mid-thrust sentences. Keep any clearly un-thrusted/non-receiving speaker's lines intact."
                    ),
                });
            }

            // 8c) Erotic/pleasure-coded moans injected into non-penetration resistance, straining, or post-disengagement beats
            let active_stim_re = Regex::with_flags(
                r#"(?:허리(?:를|가)\s*(?:[^\s.!?"“”']+\s+){0,3}(?:움직이|흔들|부딪|처박|박아|짓누르|밀어\s*넣|퍼부|격렬)|허리\s*움직임|허리짓|추삽|피스톤|(?:안쪽|질\s*안|보지|자궁|항문|클리|유두|젖꼭지|가슴)(?:을|를|에|으로|까지)?\s*(?:[^\s.!?"“”']+\s+){0,2}(?:찌르|찔러|박아|처박|쑤시|쑤셔|관통|파고들|부딪히|밀어\s*넣|쳐올리|애무|주무르|주물|핥|빨|만지|문지|비비|자극)|깊숙이\s*(?:찌르|찔러|박아|처박|밀어\s*넣|쳐올리)|손가락(?:을|이)\s*(?:[^\s.!?"“”']+\s+){0,2}(?:넣|파고들|휘저)|혀(?:를|가)\s*(?:[^\s.!?"“”']+\s+){0,2}(?:파고들|핥|문지|감)|오르가즘|절정|가버|\b(?:thrust(?:ing|s)?\s+(?:in(?:to|side)?|deep|hard|faster|again)|pounding\s+(?:in(?:to)?|her|him)|driving\s+(?:into|deep)|penetrat(?:ing|ed)|finger(?:ing|ed)|lick(?:ing|ed)|suck(?:ing|ed)|fondl(?:ing|ed)|grop(?:ing|ed)|orgasm|climax)\b|腰を(?:動かし|振|打ち付け)|ピストン|挿入|愛撫|舐め|絶頂)"#,
                "i",
            )
            .expect("re");
            let stim_stop_re = Regex::with_flags(
                r"(?:움직임(?:이|을)\s*(?:멈췄|멈추|멎었|거두)|허리(?:를|가)\s*(?:멈췄|멈추|멎었)|(?:안에서|몸에서|질에서)\s*(?:빼냈|빠져나왔|뽑아냈)|몸을\s*(?:빼|떼|물리|일으키)|기어\s*(?:나와|나가|가)|떨어져|벗어났|물러났|물러섰|\b(?:stopped\s+(?:moving|thrusting)|pulled\s+out|pulled\s+away|crawled\s+away|withdrew|broke\s+free)\b|動きを止め|腰を止め|引き抜い|抜け落ち|離れ)",
                "i",
            )
            .expect("re");
            let strict_erotic_moan_re = Regex::with_flags(
                r"(?:하읏|아읏|흐읏|응읏|으읏|아앙|하앙|흐앙|하앗|아앗|흐응|あんっ|はぁっ|ふぁっ)",
                "i",
            )
            .expect("re");
            let soft_erotic_moan_re = Regex::with_flags(
                r"(?:(?:^|[^가-힣])(?:읏|흐으+)(?:$|[^가-힣])|\b(?:aah+|mm+h+|ooh+)\b)",
                "i",
            )
            .expect("re");
            let resistance_cue_re = Regex::with_flags(
                r"(?:놔|놓아|놓으라고|치워|비켜|꺼져|나가|오지\s*마|다가오지|손\s*떼|하지\s*마|그만|안\s*돼|싫어|건드리지\s*마|버티|밀어|밀쳐|힘을\s*주|발버둥|몸부림|저항|뿌리치|비틀|움켜쥐|붙잡|억누르|짓누르|벌리|오므리|막아|걷어차|\b(?:let\s+go|get\s+off|get\s+out|back\s+off|don't\s+touch|stop\s+it|push(?:ed|ing)?\s+(?:him|her|back|away)|shov(?:ed|ing)|struggl(?:ed|ing)|resist(?:ed|ing)|pr(?:y|ied|ying)|brac(?:ed|ing)|wrestl(?:ed|ing)|thrash(?:ed|ing)|pin(?:ned|ning)\s+down|spread(?:ing)?\s+(?:her|his|their)\s+legs)\b|離して|触るな|近づくな|出てい|やめろ|やめて|どいて|抵抗|振り払|押し返|暴れ|踏ん張|押さえつけ|脚を開)",
                "i",
            )
            .expect("re");

            let mut in_active_stim = active_stim_re.find(opts.user_text).is_some()
                && stim_stop_re.find(opts.user_text).is_none();
            let user_has_resistance = resistance_cue_re.find(opts.user_text).is_some();
            let mut non_stim_spans: Vec<(&str, &str)> = Vec::new();

            for para in split_with_regex(&para_sep_re, &visible_draft) {
                let mut pos = 0usize;
                while pos < para.len() {
                    if in_active_stim {
                        if let Some(stop_m) = stim_stop_re.find(&para[pos..]) {
                            pos += stop_m.end();
                            in_active_stim = false;
                        } else {
                            break;
                        }
                    } else if let Some(start_m) = active_stim_re.find(&para[pos..]) {
                        if start_m.start() > 0 {
                            non_stim_spans.push((&para[pos..pos + start_m.start()], para));
                        }
                        pos += start_m.end();
                        in_active_stim = true;
                    } else {
                        non_stim_spans.push((&para[pos..], para));
                        break;
                    }
                }
            }

            let mut mismatched_quotes: Vec<String> = Vec::new();
            for (span, para) in non_stim_spans {
                let ctx_resistance = user_has_resistance || resistance_cue_re.find(para).is_some();
                for qm in quote_re.find_iter(span) {
                    let q = qm
                        .group(1)
                        .or_else(|| qm.group(2))
                        .map(|r| span[r].trim())
                        .unwrap_or("");
                    if q.is_empty() || q.contains([':', '{', '}', '[', ']']) {
                        continue;
                    }
                    let is_strict = strict_erotic_moan_re.find(q).is_some();
                    let is_soft_mismatch = !is_strict
                        && soft_erotic_moan_re.find(q).is_some()
                        && (ctx_resistance || resistance_cue_re.find(q).is_some());
                    if is_strict || is_soft_mismatch {
                        mismatched_quotes.push(format!("\"{}\"", truncate_chars(q, 36)));
                        if mismatched_quotes.len() >= 3 {
                            break;
                        }
                    }
                }
                if mismatched_quotes.len() >= 3 {
                    break;
                }
            }

            if !mismatched_quotes.is_empty() {
                issues.push(DraftAuditIssue {
                    code: "resistance_erotic_moan_mismatch".into(),
                    message: format!(
                        "Erotic/pleasure-coded moan detected during non-penetration physical struggle, resistance, or post-disengagement ({}). In resistance, straining, bracing, or angry refusal beats without active sensual stimulation, NEVER insert pleasure moans (e.g., \"하읏\", \"읏\", \"아앙\") — replace them with hard, strained effort/pain cues (e.g., \"윽\", \"으윽\", \"으…\", \"크윽\", \"악\") or harsh breath-broken refusal matching physical exertion.",
                        mismatched_quotes.join("; ")
                    ),
                });
            }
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
            if (lower.starts_with('<') && lower.ends_with('>'))
                || (trimmed.starts_with("{{") && trimmed.ends_with("}}"))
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

    // 11) Untagged visible meta-planning / Chain-of-Thought leak check
    if is_narrative_meta_planning_response(draft_text)
        || strip_visible_reasoning_leak(draft_text) != draft_text
    {
        issues.push(DraftAuditIssue {
            code: "meta_planning_leak".into(),
            message: "Visible meta-planning preamble or untagged Chain-of-Thought checklist leaked into the draft. Strip all planning notes, checklists, and meta headers so the visible response opens directly with in-world scene prose.".into(),
        });
    }

    // 12) Narrator diagnostic psycho-translation formula check (L1)
    if let Some(formula_issue) = detect_narrator_diagnostic_formula(&visible_draft) {
        issues.push(formula_issue);
    }

    // 13) Sealed [[비밀]] / [[secret]] leak check against inline user/history context (L2)
    if let Some(secret_issue) = audit_draft_secret_knowledge_leaks(
        &visible_draft,
        &[opts.prev_assistant_text, opts.user_text],
        opts.user_text,
        opts.persona_name,
    ) {
        issues.push(secret_issue);
    }

    DraftAuditResult {
        ok: issues.is_empty(),
        issues,
    }
}

fn split_leading_closed_reasoning_prefix(text: &str) -> (&str, &str) {
    let re = Regex::with_flags(
        r"^(?:\s*<(?:thinking|thoughts?|think|reasoning)\b[^>]*>[\s\S]*?</(?:thinking|thoughts?|think|reasoning)>\s*)+",
        "i",
    )
    .expect("re");
    if let Some(m) = re.find(text) {
        if m.start() == 0 {
            return (&text[..m.end()], &text[m.end()..]);
        }
    }
    ("", text)
}

fn normalize_dialogue_shadow_line(value: &str) -> String {
    let trim_chars = [
        '>', '-', '*', ' ', '\t', '\r', '\n', '"', '\'', '`', '“', '”', '‘', '’', '「', '」', '『',
        '』',
    ];
    let s1 = value.trim_matches(|c: char| trim_chars.contains(&c));
    if s1.is_empty() {
        return String::new();
    }
    let role_prefix_re =
        Regex::with_flags(r"^(?:user|you|human|사용자|유저|나)\s*[:：]\s*", "i").expect("re");
    let s2 = if let Some(m) = role_prefix_re.find(s1) {
        if m.start() == 0 {
            &s1[m.end()..]
        } else {
            s1
        }
    } else {
        s1
    };
    let s3 = s2.trim_matches(|c: char| trim_chars.contains(&c));
    normalize_spaces(s3).to_lowercase()
}

/// Deterministically strips leading lines (within the first 3 lines of visible output)
/// that parrot the current user turn verbatim (`User: ...` or quoted/unquoted line echo),
/// while preserving any leading `<thinking>...</thinking>` block and `<ooc>` replies.
pub fn strip_leading_dialogue_shadow(response_text: &str, user_text: &str) -> ShadowSanitizeResult {
    let unmodified = || ShadowSanitizeResult {
        text: response_text.to_string(),
        removed_chars: 0,
        removed_lines: 0,
    };
    let user_trimmed = user_text.trim();
    if response_text.is_empty()
        || user_trimmed.chars().count() < 4
        || is_ooc_assistant_message(response_text)
    {
        return unmodified();
    }
    let user_norm = normalize_dialogue_shadow_line(user_trimmed);
    if user_norm.is_empty() {
        return unmodified();
    }
    let user_line_norms: Vec<String> = user_trimmed
        .lines()
        .map(normalize_dialogue_shadow_line)
        .filter(|s| !s.is_empty())
        .collect();

    let (reasoning_prefix, visible_body) = split_leading_closed_reasoning_prefix(response_text);
    if visible_body.trim().is_empty() {
        return unmodified();
    }

    let lines: Vec<&str> = visible_body.split('\n').collect();
    let mut idx = 0usize;
    let mut inspected = 0usize;
    let mut matched_shadow = false;
    let mut multi_cursor = 0usize;

    while idx < lines.len() && inspected < 3 {
        let candidate = lines[idx].trim_end_matches('\r').trim();
        if candidate.is_empty() {
            idx += 1;
            inspected += 1;
            continue;
        }
        let cand_norm = normalize_dialogue_shadow_line(candidate);
        if cand_norm == user_norm {
            matched_shadow = true;
            idx += 1;
            inspected += 1;
            continue;
        }
        if user_line_norms.len() >= 2
            && user_line_norms.len() <= 3
            && multi_cursor < user_line_norms.len()
            && cand_norm == user_line_norms[multi_cursor]
        {
            multi_cursor += 1;
            idx += 1;
            inspected += 1;
            if multi_cursor == user_line_norms.len() {
                matched_shadow = true;
            }
            continue;
        }
        break;
    }

    if !matched_shadow || idx == 0 {
        return unmodified();
    }

    while idx < lines.len() && lines[idx].trim_end_matches('\r').trim().is_empty() {
        idx += 1;
    }

    let remaining_visible = lines[idx..].join("\n");
    let trimmed_visible = remaining_visible.trim();
    if trimmed_visible.is_empty() || strip_aux_blocks_from_prose(trimmed_visible).is_empty() {
        return unmodified();
    }

    let rebuilt = if reasoning_prefix.is_empty() {
        trimmed_visible.to_string()
    } else {
        format!(
            "{}{trimmed_visible}",
            reasoning_prefix.trim_end_matches([' ', '\t'])
        )
    };
    let removed_chars = response_text
        .chars()
        .count()
        .saturating_sub(rebuilt.chars().count());
    ShadowSanitizeResult {
        text: rebuilt,
        removed_chars,
        removed_lines: idx,
    }
}

fn normalize_counter_spacing_plain_segment(seg: &str) -> String {
    if seg.is_empty() {
        return String::new();
    }
    let counter_re = Regex::new(
        r#"(\d+)[ \t]+(번째|번|회차|차례|회|개|명|시|분)(?=$|[\s.,!?…~;:'"”’)\]}]|(?:이|가|은|는|을|를|의|에|에서|으로|로|과|와|도|만|부터|까지|마다|씩|쯤|정도|가량|간|동안|뒤|후|전|만에|째|차|뿐|이나|나|이라도|라도|이며|며|이고|고)(?=$|[\s.,!?…~;:'"”’)\]}]))"#,
    )
    .expect("re");
    let ordinal_re = Regex::new(
        r#"(^|[^가-힣A-Za-z0-9])(?:제[ \t]+(\d+)[ \t]*(화|장|권|막)|제(\d+)[ \t]+(화|장|권|막))(?=$|[\s.,!?…~;:'"”’)\]}]|(?:이|가|은|는|을|를|의|에|에서|으로|로|과|와|도|만|부터|까지|째|차)(?=$|[\s.,!?…~;:'"”’)\]}]))"#,
    )
    .expect("re");

    let mut pass1 = String::with_capacity(seg.len());
    let mut last = 0usize;
    for m in counter_re.find_iter(seg) {
        pass1.push_str(&seg[last..m.start()]);
        pass1.push_str(m.group(1).map_or("", |r| &seg[r]));
        pass1.push_str(m.group(2).map_or("", |r| &seg[r]));
        last = m.end();
    }
    pass1.push_str(&seg[last..]);

    let mut pass2 = String::with_capacity(pass1.len());
    let mut last2 = 0usize;
    for m in ordinal_re.find_iter(&pass1) {
        pass2.push_str(&pass1[last2..m.start()]);
        pass2.push_str(m.group(1).map_or("", |r| &pass1[r]));
        let num = m.group(2).or_else(|| m.group(4)).map_or("", |r| &pass1[r]);
        let unit = m.group(3).or_else(|| m.group(5)).map_or("", |r| &pass1[r]);
        pass2.push('제');
        pass2.push_str(num);
        pass2.push_str(unit);
        last2 = m.end();
    }
    pass2.push_str(&pass1[last2..]);
    pass2
}

/// Normalizes erroneous spaces in Korean numeral-counter expressions (`1 번째` -> `1번째`,
/// `3 분` -> `3분`, `제 3 장` -> `제3장`) while leaving `<thinking>`, `<ooc>`, HTML/asset tags,
/// CBS macros, and trailing external memory packets untouched.
pub fn normalize_after_request_counter_spacing(text: &str) -> String {
    if text.is_empty() || is_ooc_assistant_message(text) {
        return text.to_string();
    }
    let (reasoning_prefix, after_reasoning) = split_leading_closed_reasoning_prefix(text);
    let re_packet = Regex::with_flags(
        r"\n*\s*(?:(?:<!--\s*)?HAYAKU_STATE_PACKET_START(?:\s*-->)?|(?:<!--\s*)?LOKI_MEMORY_LEDGER_START|(?:```[a-z0-9_-]*\s*)?<!--\s*ARAYA_PKT\b)[\s\S]*$",
        "i",
    )
    .expect("re");
    let (body, packet_tail) = if let Some(m) = re_packet.find(after_reasoning) {
        (&after_reasoning[..m.start()], &after_reasoning[m.start()..])
    } else {
        (after_reasoning, "")
    };

    let protected_re = Regex::new(r"<[^>\n]+>|\{\{[^}\n]+\}\}").expect("re");
    let mut out = String::with_capacity(text.len());
    out.push_str(reasoning_prefix);
    let mut last = 0usize;
    for m in protected_re.find_iter(body) {
        out.push_str(&normalize_counter_spacing_plain_segment(
            &body[last..m.start()],
        ));
        out.push_str(&body[m.start()..m.end()]);
        last = m.end();
    }
    out.push_str(&normalize_counter_spacing_plain_segment(&body[last..]));
    out.push_str(packet_tail);
    out
}

/// Strips untagged Chain-of-Thought headers, orphan closing `</thinking>` prefixes, and
/// anchor-bounded English meta-planning preambles leaked outside `<thinking>` tags,
/// preserving legitimate closed `<thinking>...</thinking>` blocks and `<ooc>` replies.
pub fn strip_visible_reasoning_leak(text: &str) -> String {
    if text.is_empty() || is_ooc_assistant_message(text) {
        return text.to_string();
    }
    let (reasoning_prefix, remainder) = split_leading_closed_reasoning_prefix(text);
    if remainder.is_empty() {
        return text.to_string();
    }
    let mut clean = remainder.to_string();

    // 1) Orphan closing </thinking> / </Thoughts> / </think> without a matching open tag before it
    let orphan_close_re =
        Regex::with_flags(r"</(?:thinking|thoughts?|think)>\s*", "i").expect("re");
    let any_open_re = Regex::with_flags(r"<(?:thinking|thoughts?|think)\b", "i").expect("re");
    if let Some(cm) = orphan_close_re.find(&clean) {
        if cm.start() <= 12_000 && any_open_re.find(&clean[..cm.start()]).is_none() {
            let after_close = clean[cm.end()..].trim_start();
            if !after_close.is_empty() && !strip_aux_blocks_from_prose(after_close).is_empty() {
                clean = after_close.to_string();
            }
        }
    }

    // 2) Bare CoT header line at the top of visible output
    let bare_header_re = Regex::with_flags(
        r"^\s*(?:생각의\s*사슬|chain\s+of\s+thought|thinking\s+process|internal\s+reasoning)\s*:?\s*(?:\r?\n)+",
        "i",
    )
    .expect("re");
    if let Some(hm) = bare_header_re.find(&clean) {
        if hm.start() == 0 {
            let after_hdr = &clean[hm.end()..];
            if !strip_aux_blocks_from_prose(after_hdr).is_empty() {
                clean = after_hdr.to_string();
            }
        }
    }

    // 3) Anchor-bounded English / procedural planning leak
    let anchor_re = Regex::with_flags(
        r"(?:^|\n)(#\s*(?:Final\s+)?Response\b[^\n]*|##\s*Volume\b|\[\s*(?:Name|Customer Name|Client Name|Customer Age|Client Age)\s*:)",
        "i",
    )
    .expect("re");
    let anchor_match = anchor_re.find(&clean);
    let leading_end = if let Some(ref am) = anchor_match {
        am.start()
    } else {
        let mut b = clean.len().min(2400);
        while b > 0 && !clean.is_char_boundary(b) {
            b -= 1;
        }
        b
    };
    let leading_slice = &clean[..leading_end];
    let planning_leak_re = Regex::with_flags(
        r"(?:^|\n)\s*(?:The user wants me to|Let me analyze|Let me plan\s*:|Key requirements\s*:|Structure\s*:|Current state\s*:|I need to\s*:|Since this is Volume|Since the user input\b|Wait,\s+I need to|Wait,\s*the user\b|Let me begin\.?|(?:1\.\s*)?SHADOW\s+(?:PLAN|DRAFT)\b)",
        "i",
    )
    .expect("re");

    if planning_leak_re.find(leading_slice).is_some() {
        if let Some(am) = anchor_match {
            if am.start() > 0 {
                let mut sliced = clean[am.start()..].trim_start();
                let response_hdr_re =
                    Regex::with_flags(r"^#\s*(?:Final\s+)?Response\b[^\n]*\r?\n+", "i")
                        .expect("re");
                if let Some(rm) = response_hdr_re.find(sliced) {
                    if rm.start() == 0
                        && !strip_aux_blocks_from_prose(&sliced[rm.end()..]).is_empty()
                    {
                        sliced = sliced[rm.end()..].trim_start();
                    }
                }
                if !strip_aux_blocks_from_prose(sliced).is_empty() {
                    clean = sliced.to_string();
                }
            }
        } else {
            let begin_re =
                Regex::with_flags(r"(?:^|\n)[ \t]*Let me begin\.?[ \t]*\r?\n+", "i").expect("re");
            if let Some(bm) = begin_re.find(leading_slice) {
                let sliced = clean[bm.end()..].trim_start();
                if !strip_aux_blocks_from_prose(sliced).is_empty() {
                    clean = sliced.to_string();
                }
            }
        }
    }

    if clean == remainder {
        return text.to_string();
    }
    if reasoning_prefix.is_empty() {
        clean
    } else {
        format!("{}{clean}", reasoning_prefix.trim_end_matches([' ', '\t']))
    }
}

/// Detects assistant responses whose visible content consists of leaked English meta-planning
/// checklists or untagged reasoning directives rather than in-scene narrative prose.
pub fn is_narrative_meta_planning_response(text: &str) -> bool {
    let raw = text.trim();
    if raw.is_empty() || is_ooc_assistant_message(raw) {
        return false;
    }
    let without_reasoning = strip_thoughts_and_reasoning_blocks(raw);
    let visible = strip_aux_blocks_from_prose(&without_reasoning);
    if visible.is_empty() {
        return false;
    }

    let direct_tripwires = [
        r"^the user input is empty or minimal\b",
        r"^i need to continue the scene automatically\b",
        r"^you are libra director\b",
        r"^(?:1\.\s*)?shadow\s+(?:plan|draft)\s*:",
    ];
    for pat in direct_tripwires {
        if Regex::with_flags(pat, "i")
            .expect("re")
            .find(&visible)
            .is_some()
        {
            return true;
        }
    }

    let scored_markers = [
        r"(?:^|\n)\s*current state\s*:",
        r"(?:^|\n)\s*i need to\s*:",
        r"(?:^|\n)\s*let me plan\s*:",
        r"(?:^|\n)\s*since the user input\b",
        r"(?:^|\n)\s*wait,\s*the user\b",
        r"(?:^|\n)\s*format\s*:",
        r"\brespond only as json\b",
        r"\boutput plain text only\b",
        r"\bi should carefully follow\b",
        r"\bi should proceed\b",
        r"(?:^|\n)\s*the user wants me to\b",
        r"(?:^|\n)\s*let me analyze\b",
    ];
    let normalized = visible.replace('\r', "");
    let marker_score = scored_markers
        .iter()
        .filter(|pat| {
            Regex::with_flags(pat, "i")
                .expect("re")
                .find(&normalized)
                .is_some()
        })
        .count();
    if marker_score >= 3 {
        return true;
    }
    let bullet_lines = normalized
        .lines()
        .map(str::trim)
        .filter(|l| l.starts_with("- ") || l.starts_with("* "))
        .count();
    marker_score >= 2 && bullet_lines >= 2 && normalized.chars().count() >= 180
}

/// Maps `fn_plain` across plain narrative prose segments while preserving leading closed
/// `<thinking>` blocks, `<ooc>` replies, `<statusdata>...</statusdata>`, HTML/asset tags,
/// `{{...}}` CBS macros, fenced code blocks, and trailing external memory packets.
fn map_unprotected_narrative_segments<F>(text: &str, mut fn_plain: F) -> String
where
    F: FnMut(&str) -> String,
{
    if text.is_empty() || is_ooc_assistant_message(text) {
        return text.to_string();
    }
    let (reasoning_prefix, after_reasoning) = split_leading_closed_reasoning_prefix(text);
    let re_packet = Regex::with_flags(
        r"\n*\s*(?:(?:<!--\s*)?HAYAKU_STATE_PACKET_START(?:\s*-->)?|(?:<!--\s*)?LOKI_MEMORY_LEDGER_START|(?:```[a-z0-9_-]*\s*)?<!--\s*ARAYA_PKT\b)[\s\S]*$",
        "i",
    )
    .expect("re");
    let (body, packet_tail) = if let Some(m) = re_packet.find(after_reasoning) {
        (&after_reasoning[..m.start()], &after_reasoning[m.start()..])
    } else {
        (after_reasoning, "")
    };

    let protected_re = Regex::with_flags(
        r"```[\s\S]*?```|<statusdata\b[^>]*>[\s\S]*?(?:</statusdata>|$)|<[^>\n]+>|\{\{[^}\n]+\}\}|https?://[^\s<>)\]]+",
        "i",
    )
    .expect("re");

    let mut out = String::with_capacity(text.len());
    out.push_str(reasoning_prefix);
    let mut last = 0usize;
    for m in protected_re.find_iter(body) {
        out.push_str(&fn_plain(&body[last..m.start()]));
        out.push_str(&body[m.start()..m.end()]);
        last = m.end();
    }
    out.push_str(&fn_plain(&body[last..]));
    out.push_str(packet_tail);
    out
}

/// Detects narrator-side diagnostic psycho-translation formulas (e.g., `"그건 X라는 방어기제였다"`,
/// `"A의 언어에서 B는 C였다"`, `"in X's language, that meant..."`) outside spoken dialogue.
pub fn detect_narrator_diagnostic_formula(visible_prose: &str) -> Option<DraftAuditIssue> {
    if visible_prose.trim().is_empty() {
        return None;
    }
    let quote_re =
        Regex::new(r#""[^"\n]{1,400}"|“[^”\n]{1,400}”|「[^」\n]{1,400}」|『[^』\n]{1,400}』"#)
            .expect("re");
    let narration_only = regex_replace_all(&quote_re, visible_prose, " \"\" ");
    let patterns: [(&str, &str); 6] = [
        (
            r"(?:그건|그것은|이건|그\s*행동은|그\s*침묵은)\s+[^\n.!?]{1,44}(?:이라는|라는)\s*(?:뜻|의미|방패|방어벽|방어기제|번역|증거|신호)였",
            "",
        ),
        (
            r"[가-힣A-Za-z0-9_]{1,20}의\s*언어에서(?:는)?\s+[^\n.!?]{1,48}(?:였|이었|뜻이었|의미였)",
            "",
        ),
        (r"[^\n.!?]{2,36}(?:와|과)\s*같은\s*뜻이었", ""),
        (
            r"(?:그\s*말의\s*진짜\s*뜻|감정을\s*압축한\s*것이었|마음을\s*압축한\s*것이었|방어기제였다|번역이었다)",
            "",
        ),
        (
            r"\bin\s+[A-Z][A-Za-z'’-]{1,24}(?:'s|’s)\s+language,\s+[^\n.!?]{1,56}\bmeant\b",
            "i",
        ),
        (
            r"\bthat\s+was\s+(?:his|her|their)\s+(?:defense\s+mechanism|translation|shield|way\s+of\s+saying)\b",
            "i",
        ),
    ];
    let mut hits = Vec::new();
    for (pat, flags) in patterns {
        let re = if flags.is_empty() {
            Regex::new(pat).expect("valid diagnostic formula regex")
        } else {
            Regex::with_flags(pat, flags).expect("valid diagnostic formula regex")
        };
        for m in re.find_iter(&narration_only) {
            let snippet = normalize_spaces(&narration_only[m.start()..m.end()]);
            if !snippet.is_empty() && !hits.contains(&snippet) {
                hits.push(truncate_chars(&snippet, 48).to_string());
                if hits.len() >= 3 {
                    break;
                }
            }
        }
        if hits.len() >= 3 {
            break;
        }
    }
    if hits.is_empty() {
        return None;
    }
    Some(DraftAuditIssue {
        code: "diagnostic_formula_leak".into(),
        message: format!(
            "Narrator diagnostic psycho-translation formula detected ({}). Cut explanatory labels ('that meant X', 'in X's language...', 'defense mechanism') and show the subtext through physical action, unfinished replies, gaze, object handling, or silence.",
            hits.join("; ")
        ),
    })
}

/// Deterministically fixes Hangul final-consonant (batchim) particle mismatches attached to known
/// character/persona names (e.g., `서윤가` -> `서윤이`, `서윤는` -> `서윤은`, `보미은` -> `보미는`).
pub fn normalize_korean_entity_particles(text: &str, entity_names: &[&str]) -> String {
    if text.is_empty() || entity_names.is_empty() || is_ooc_assistant_message(text) {
        return text.to_string();
    }
    let mut candidates: Vec<String> = Vec::new();
    for raw in entity_names {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        candidates.push(trimmed.to_string());
        for sep in [',', '—', '–', '/', '|', '('] {
            if let Some((head, _)) = trimmed.split_once(sep) {
                let h = head.trim();
                if h.chars().count() >= 2 {
                    candidates.push(h.to_string());
                }
            }
        }
        if let Some((head, _)) = trimmed.split_once(" - ") {
            let h = head.trim();
            if h.chars().count() >= 2 {
                candidates.push(h.to_string());
            }
        }
    }
    let mut specs: Vec<(String, bool)> = Vec::new();
    for trimmed in candidates {
        let char_len = trimmed.chars().count();
        if !(1..=32).contains(&char_len) {
            continue;
        }
        let Some(last_ch) = trimmed.chars().last() else {
            continue;
        };
        let code = last_ch as u32;
        if !(0xAC00..=0xD7A3).contains(&code) {
            continue;
        }
        let has_batchim = !(code - 0xAC00).is_multiple_of(28);
        if !specs.iter().any(|(n, _)| n == &trimmed) {
            specs.push((trimmed, has_batchim));
        }
    }
    if specs.is_empty() {
        return text.to_string();
    }
    specs.sort_by_key(|a| std::cmp::Reverse(a.0.len()));

    let compiled: Vec<(String, bool, Regex)> = specs
        .into_iter()
        .filter_map(|(name, has_batchim)| {
            let escaped = escape_regexp_str(&name);
            let pat = if has_batchim {
                format!(
                    r#"(^|[^가-힣A-Za-z0-9_]){escaped}(가|는|를|와|야|랑)(?=$|[\s.,!?…~;:'"”’」』)\]}}])"#
                )
            } else {
                format!(
                    r#"(^|[^가-힣A-Za-z0-9_]){escaped}(이랑|이|은|을|과|아)(?=$|[\s.,!?…~;:'"”’」』)\]}}])"#
                )
            };
            Regex::new(&pat).ok().map(|re| (name, has_batchim, re))
        })
        .collect();
    if compiled.is_empty() {
        return text.to_string();
    }

    map_unprotected_narrative_segments(text, |seg| {
        if !seg.chars().any(|c| ('\u{AC00}'..='\u{D7A3}').contains(&c)) {
            return seg.to_string();
        }
        let mut cur = seg.to_string();
        for (name, has_batchim, re) in &compiled {
            if !cur.contains(name.as_str()) {
                continue;
            }
            let mut next = String::with_capacity(cur.len() + 8);
            let mut last = 0usize;
            for m in re.find_iter(&cur) {
                next.push_str(&cur[last..m.start()]);
                if let Some(prefix) = m.group(1) {
                    next.push_str(&cur[prefix]);
                }
                next.push_str(name);
                let wrong_p = m.group(2).map_or("", |r| &cur[r]);
                let fixed_p = if *has_batchim {
                    match wrong_p {
                        "가" => "이",
                        "는" => "은",
                        "를" => "을",
                        "와" => "과",
                        "야" => "아",
                        "랑" => "이랑",
                        _ => wrong_p,
                    }
                } else {
                    match wrong_p {
                        "이" => "가",
                        "은" => "는",
                        "을" => "를",
                        "과" => "와",
                        "아" => "야",
                        "이랑" => "랑",
                        _ => wrong_p,
                    }
                };
                next.push_str(fixed_p);
                last = m.end();
            }
            if last > 0 {
                next.push_str(&cur[last..]);
                cur = next;
            }
        }
        cur
    })
}

fn preserves_protected_term_counts(before: &str, after: &str, terms: &[String]) -> bool {
    for term in terms {
        if term.chars().count() < 2 {
            continue;
        }
        let before_count = before.matches(term.as_str()).count();
        if before_count > 0 && after.matches(term.as_str()).count() < before_count {
            return false;
        }
    }
    true
}

fn apply_limited_regex_spacing(
    input: &str,
    re: &Regex,
    max_repairs: usize,
    repair_count: &mut usize,
    join_fn: impl Fn(&str, &regex_parts::MatchSlice<'_>) -> String,
) -> String {
    if *repair_count >= max_repairs {
        return input.to_string();
    }
    let mut out = String::with_capacity(input.len() + 8);
    let mut last = 0usize;
    for m in re.find_iter(input) {
        if *repair_count >= max_repairs {
            break;
        }
        out.push_str(&input[last..m.start()]);
        let slice = regex_parts::MatchSlice { text: input, m: &m };
        let replaced = join_fn(input, &slice);
        if replaced != input[m.start()..m.end()] {
            *repair_count += 1;
        }
        out.push_str(&replaced);
        last = m.end();
    }
    if last == 0 {
        return input.to_string();
    }
    out.push_str(&input[last..]);
    out
}

mod regex_parts {
    pub struct MatchSlice<'a> {
        pub text: &'a str,
        pub m: &'a regress::Match,
    }
    impl<'a> MatchSlice<'a> {
        pub fn g(&self, idx: usize) -> &'a str {
            self.m.group(idx).map_or("", |r| &self.text[r])
        }
    }
}

/// Deterministically repairs collapsed Hangul spacing (missing space after sentence-final
/// punctuation between Hangul syllables, joined terminal verb + connector/pronoun, joined
/// negative auxiliary verbs) while rolling back any segment edit that splits a protected term.
pub fn repair_korean_narrative_spacing(text: &str, protected_terms: &[&str]) -> String {
    if text.is_empty()
        || is_ooc_assistant_message(text)
        || !text.chars().any(|c| ('\u{AC00}'..='\u{D7A3}').contains(&c))
    {
        return text.to_string();
    }
    let mut clean_terms: Vec<String> = protected_terms
        .iter()
        .map(|t| t.trim())
        .filter(|t| {
            let len = t.chars().count();
            (2..=64).contains(&len)
        })
        .map(str::to_string)
        .collect();
    clean_terms.sort_by_key(|a| std::cmp::Reverse(a.len()));
    clean_terms.dedup();

    let punct_join_re =
        Regex::new(r"([가-힣])(\.(?!\.)|[!?。！？]+)([가-힣])").expect("punct_join_re");
    let term_join_re = Regex::new(
        r#"(했다|말했다|보았다|봤다|들었다|느꼈다|알았다|생각했다|바라보았다|바라봤다|웃었다|울었다|멈췄다|멈추었다|들어갔다|나갔다|돌아섰다|되었다|있었다|없었다|숨겼다|침묵했다|깨달았다|드러냈다)(그리고|그러나|하지만|그런데|그러므로|그래서|그러자|그러면서|한편|결국|마침내|오히려|다만|그는|그녀는|나는|우리는|그가|그녀가|내가|우리가|그를|그녀를|나를)(?=$|[\s.,!?…~;:'"”’」』)\]}]|[가-힣])"#,
    )
    .expect("term_join_re");
    let clause_pronoun_re = Regex::new(
        r#"([가-힣]{2,16}(?:했고|였고|었고|았고|지만|는데|면서))(그는|그녀는|나는|우리는|그가|그녀가|내가|우리가|그를|그녀를|나를)(?=$|[\s.,!?…~;:'"”’」』)\]}])"#,
    )
    .expect("clause_pronoun_re");
    let conn_pronoun_re = Regex::new(
        r#"(^|[\s.,!?…~"“'‘「『(\[{])(그리고|그러나|하지만|그런데|그러므로|그래서|그러자|그러면서|결국|마침내)(그는|그녀는|나는|우리는|그가|그녀가|내가|우리가|그를|그녀를|나를)(?=$|[\s.,!?…~;:'"”’」』)\]}])"#,
    )
    .expect("conn_pronoun_re");
    let neg_aux_re = Regex::new(
        r#"(멈추지|하지|가지|오지|믿지|보지|듣지|말하지|의심하지|피하지|숨기지|드러내지|움직이지|대답하지)(않았다|않는다|않았고|않았지만|않은|못했다|못한다|못했고|못했지만)(?=$|[\s.,!?…~;:'"”’」』)\]}])"#,
    )
    .expect("neg_aux_re");

    const MAX_REPAIRS_PER_SEGMENT: usize = 16;

    map_unprotected_narrative_segments(text, |seg| {
        if !seg.chars().any(|c| ('\u{AC00}'..='\u{D7A3}').contains(&c)) {
            return seg.to_string();
        }
        let mut count = 0usize;
        let mut cur = apply_limited_regex_spacing(
            seg,
            &punct_join_re,
            MAX_REPAIRS_PER_SEGMENT,
            &mut count,
            |_, s| format!("{}{} {}", s.g(1), s.g(2), s.g(3)),
        );
        cur = apply_limited_regex_spacing(
            &cur,
            &term_join_re,
            MAX_REPAIRS_PER_SEGMENT,
            &mut count,
            |_, s| format!("{} {}", s.g(1), s.g(2)),
        );
        cur = apply_limited_regex_spacing(
            &cur,
            &clause_pronoun_re,
            MAX_REPAIRS_PER_SEGMENT,
            &mut count,
            |_, s| format!("{} {}", s.g(1), s.g(2)),
        );
        cur = apply_limited_regex_spacing(
            &cur,
            &conn_pronoun_re,
            MAX_REPAIRS_PER_SEGMENT,
            &mut count,
            |_, s| format!("{}{} {}", s.g(1), s.g(2), s.g(3)),
        );
        cur = apply_limited_regex_spacing(
            &cur,
            &neg_aux_re,
            MAX_REPAIRS_PER_SEGMENT,
            &mut count,
            |_, s| format!("{} {}", s.g(1), s.g(2)),
        );

        if cur == seg {
            return cur;
        }
        if !preserves_protected_term_counts(seg, &cur, &clean_terms) {
            return seg.to_string();
        }
        cur
    })
}

/// Strips raw `[[비밀 ...]]...[[/비밀]]` / `[[공개 ...]]` (`[[secret]]` / `[[reveal]]`) markup wrappers
/// if an assistant accidentally echoes them into visible prose.
pub fn redact_visible_secret_markup(text: &str) -> String {
    if text.is_empty()
        || (!text.contains("[[") && !text.contains("]]"))
        || is_ooc_assistant_message(text)
    {
        return text.to_string();
    }
    let secret_block_re = Regex::with_flags(
        r"\[\[(?:비밀|secret)(?:[^\]]*)\]\]([\s\S]*?)\[\[/\s*(?:비밀|secret)\s*\]\]",
        "i",
    )
    .expect("re");
    let reveal_tag_re =
        Regex::with_flags(r"[ \t]*\[\[(?:공개|reveal)\s+[^\]]+\]\][ \t]*", "i").expect("re");

    map_unprotected_narrative_segments(text, |seg| {
        if !seg.contains("[[") {
            return seg.to_string();
        }
        let step1 = regex_replace_all(&reveal_tag_re, seg, "");
        let mut out = String::with_capacity(step1.len());
        let mut last = 0usize;
        for m in secret_block_re.find_iter(&step1) {
            out.push_str(&step1[last..m.start()]);
            last = m.end();
        }
        if last == 0 {
            step1
        } else {
            out.push_str(&step1[last..]);
            out
        }
    })
}

fn tokenize_secret_audit_terms(text: &str) -> Vec<String> {
    let stopwords: BTreeSet<&str> = [
        "the",
        "and",
        "that",
        "this",
        "with",
        "from",
        "have",
        "has",
        "had",
        "was",
        "were",
        "secret",
        "hidden",
        "only",
        "user",
        "player",
        "character",
        "그리고",
        "하지만",
        "그러나",
        "그래서",
        "그는",
        "그녀는",
        "나는",
        "우리는",
        "이것",
        "저것",
        "그것",
        "사실",
        "사실은",
        "비밀",
        "몰래",
        "숨겨",
        "숨긴",
        "아무도",
        "모르는",
        "모른다",
        "유저만",
        "사용자만",
        "했다",
        "한다",
        "있다",
        "없다",
        "있는",
        "없는",
        "에서",
        "으로",
        "에게",
    ]
    .into_iter()
    .collect();
    let split_re = Regex::new(r"[^0-9A-Za-z가-힣]+").expect("re");
    let ko_particle_re = Regex::new(
        r"(?:으로서|으로써|에게서|에서는|에게는|에서|에게|으로|보다|까지|부터|처럼|밖에|마저|조차|과|와|은|는|이|가|을|를|의|에|도|만|로)$",
    )
    .expect("re");

    let mut out = Vec::new();
    for tok in split_with_regex(&split_re, &text.to_lowercase()) {
        let trimmed = tok.trim();
        if trimmed.is_empty() {
            continue;
        }
        let stem = regex_replace_all(&ko_particle_re, trimmed, "");
        let candidate = if stem.chars().count() >= 2 {
            stem.as_str()
        } else {
            trimmed
        };
        let char_len = candidate.chars().count();
        if !(2..=28).contains(&char_len) || stopwords.contains(candidate) {
            continue;
        }
        let cand_str = candidate.to_string();
        if !out.contains(&cand_str) {
            out.push(cand_str);
            if out.len() >= 16 {
                break;
            }
        }
    }
    out
}

/// Audits `visible_draft` against unrevealed `[[비밀 ...]]...[[/비밀]]` (`[[secret ...]]...[[/secret]]`)
/// blocks found in `secret_sources` (unless subsequently unlocked by `[[공개 ...]]` / `[[reveal ...]]`
/// or explicitly spoken on-page in `current_user_text`).
pub fn audit_draft_secret_knowledge_leaks(
    visible_draft: &str,
    secret_sources: &[&str],
    current_user_text: &str,
    persona_name: &str,
) -> Option<DraftAuditIssue> {
    if visible_draft.trim().is_empty() || secret_sources.is_empty() {
        return None;
    }
    let has_markup = secret_sources
        .iter()
        .any(|s| s.contains("[[비밀") || s.to_ascii_lowercase().contains("[[secret"));
    if !has_markup {
        return None;
    }

    let secret_re = Regex::with_flags(
        r"\[\[(?:비밀|secret)([^\]]*)\]\]([\s\S]*?)\[\[/\s*(?:비밀|secret)\s*\]\]",
        "i",
    )
    .expect("re");
    let reveal_re = Regex::with_flags(r"\[\[(?:공개|reveal)\s+([^\]]+)\]\]", "i").expect("re");
    let attr_re = Regex::with_flags(
        r#"([A-Za-z가-힣_]+)\s*=\s*(?:"([^"]+)"|'([^']+)'|([^\s\]]+))"#,
        "i",
    )
    .expect("re");

    struct ParsedSecret {
        id: String,
        is_public: bool,
        tokens: Vec<String>,
        revealed: bool,
    }

    let mut secrets: Vec<ParsedSecret> = Vec::new();
    let mut reveals: Vec<String> = Vec::new();
    let persona_low = persona_name.trim().to_lowercase();

    for src in secret_sources {
        if src.is_empty() {
            continue;
        }
        for m in secret_re.find_iter(src) {
            let attrs_raw = m.group(1).map_or("", |r| src[r].trim());
            let body_raw = m.group(2).map_or("", |r| src[r].trim());
            if body_raw.is_empty() {
                continue;
            }
            let mut id = String::new();
            let mut knowers = String::new();
            for am in attr_re.find_iter(attrs_raw) {
                let k = am.group(1).map_or("", |r| &attrs_raw[r]).to_lowercase();
                let v = [2, 3, 4]
                    .into_iter()
                    .find_map(|g| am.group(g).map(|r| attrs_raw[r].trim()))
                    .unwrap_or("");
                if matches!(k.as_str(), "id" | "key" | "name" | "제목") {
                    id = v.to_lowercase();
                } else if matches!(
                    k.as_str(),
                    "knowers" | "knower" | "viewer" | "누구" | "공개대상"
                ) {
                    knowers = v.to_lowercase();
                }
            }
            let is_public = !knowers.is_empty()
                && (knowers.contains("all")
                    || knowers.contains("public")
                    || knowers.contains("모두")
                    || knowers.contains("전체"));
            let _ = &persona_low;
            let tokens = tokenize_secret_audit_terms(body_raw);
            if tokens.len() >= 2 {
                secrets.push(ParsedSecret {
                    id,
                    is_public,
                    tokens,
                    revealed: false,
                });
            }
        }
        for rm in reveal_re.find_iter(src) {
            let rev_body = rm.group(1).map_or("", |r| src[r].trim()).to_lowercase();
            if !rev_body.is_empty() {
                reveals.push(rev_body);
            }
        }
    }

    if secrets.is_empty() {
        return None;
    }

    for rev in &reveals {
        let rev_tokens = tokenize_secret_audit_terms(rev);
        for sec in &mut secrets {
            if !sec.id.is_empty() && rev.contains(sec.id.as_str()) {
                sec.revealed = true;
                continue;
            }
            let overlap = sec
                .tokens
                .iter()
                .filter(|t| rev_tokens.contains(t) || rev.contains(t.as_str()))
                .count();
            if overlap >= 2 || (sec.tokens.len() == 2 && overlap >= 1 && !sec.id.is_empty()) {
                sec.revealed = true;
            }
        }
    }

    // Strip [[비밀]] blocks out of current_user_text so only overtly enacted user prose can unlock a secret on-page
    let overt_user = regex_replace_all(&secret_re, current_user_text, " ").to_lowercase();
    let draft_clean = redact_visible_secret_markup(visible_draft).to_lowercase();

    let mut leaked_terms: Vec<String> = Vec::new();
    for sec in secrets.iter().filter(|s| !s.is_public && !s.revealed) {
        let matched_in_draft: Vec<&String> = sec
            .tokens
            .iter()
            .filter(|t| draft_clean.contains(t.as_str()) && !overt_user.contains(t.as_str()))
            .collect();
        let threshold = if sec.tokens.len() >= 3 {
            2
        } else {
            sec.tokens.len()
        };
        if matched_in_draft.len() >= threshold {
            for t in matched_in_draft.into_iter().take(3) {
                if !leaked_terms.contains(t) {
                    leaked_terms.push(t.clone());
                }
            }
        }
    }

    if leaked_terms.is_empty() {
        return None;
    }

    Some(DraftAuditIssue {
        code: "secret_knowledge_leak".into(),
        message: format!(
            "Unrevealed sealed lore (`[[비밀]]` / `[[secret]]`) leaked into visible prose or dialogue ({}). Do not name unacquired hidden facts, objects, or secrets directly; render them strictly as negative space (an unopened drawer, an unread line, or an unproven impression) unless explicitly revealed on-page.",
            leaked_terms.into_iter().take(4).collect::<Vec<_>>().join(", ")
        ),
    })
}

/// Applies deterministic post-processing (`strip_visible_reasoning_leak` ->
/// `redact_visible_secret_markup` -> `strip_leading_dialogue_shadow` ->
/// `normalize_after_request_counter_spacing` -> `repair_korean_narrative_spacing` ->
/// `normalize_korean_entity_particles`) to an assistant reply with known entity names.
pub fn sanitize_assistant_output_with_entities(
    response_text: &str,
    user_text: &str,
    entity_names: &[&str],
) -> String {
    if response_text.is_empty() || is_ooc_assistant_message(response_text) {
        return response_text.to_string();
    }
    let step1 = strip_visible_reasoning_leak(response_text);
    let step2 = redact_visible_secret_markup(&step1);
    let step3 = strip_leading_dialogue_shadow(&step2, user_text).text;
    let step4 = normalize_after_request_counter_spacing(&step3);
    let step5 = repair_korean_narrative_spacing(&step4, entity_names);
    normalize_korean_entity_particles(&step5, entity_names)
}

/// Applies LIBRA/Loki-derived deterministic post-processing to an assistant reply.
pub fn sanitize_assistant_output(response_text: &str, user_text: &str) -> String {
    sanitize_assistant_output_with_entities(response_text, user_text, &[])
}

/// Evaluates the last up to 3 assistant turns in `messages` for repeated opening cadences,
/// reused sentences, and tight body-part reaction loops, emitting a `[Pattern Guard]` prompt
/// block only when the repetition score reaches `>= 4`.
pub fn build_pattern_guard_from_history(messages: &[ChatHistoryMessage]) -> PatternGuardResult {
    let tag_re = Regex::new(r"<[^>\n]+>").expect("re");
    let raw_ai_messages: Vec<String> = messages
        .iter()
        .filter(|m| {
            if m.disabled || m.is_comment {
                return false;
            }
            let r = m.role.trim().to_ascii_lowercase();
            if r == "user" || r == "system" || r == "developer" {
                return false;
            }
            r.is_empty()
                || matches!(
                    r.as_str(),
                    "assistant" | "ai" | "model" | "bot" | "char" | "character"
                )
        })
        .filter(|m| !is_ooc_assistant_message(m.body_raw()))
        .rev()
        .take(3)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .map(|m| m.body_raw().to_string())
        .collect();

    let mut counting_turn_hits = 0usize;
    let mut latest_turn_counting_hits = 0usize;
    let mut all_counting_snippets: Vec<String> = Vec::new();
    for (idx, raw) in raw_ai_messages.iter().enumerate() {
        let hits = detect_counting_habit_cliches(raw);
        if !hits.is_empty() {
            counting_turn_hits += 1;
            for h in &hits {
                if !all_counting_snippets.contains(h) && all_counting_snippets.len() < 2 {
                    all_counting_snippets.push(h.clone());
                }
            }
        }
        if idx + 1 == raw_ai_messages.len() {
            latest_turn_counting_hits = hits.len();
        }
    }
    let counting_carryover_flagged = counting_turn_hits >= 2 || latest_turn_counting_hits >= 2;

    let ai_messages: Vec<String> = raw_ai_messages
        .iter()
        .map(|raw| {
            let stripped = strip_aux_blocks_from_prose(raw);
            let no_tags = regex_replace_all(&tag_re, &stripped, " ");
            normalize_spaces(&no_tags)
        })
        .filter(|s| !s.is_empty())
        .collect();

    if ai_messages.len() < 2 && !counting_carryover_flagged {
        return PatternGuardResult::default();
    }

    let openings: Vec<String> = ai_messages
        .iter()
        .filter_map(|text| {
            let words: Vec<&str> = text.split_whitespace().collect();
            if words.len() >= 4 {
                Some(words[..words.len().min(8)].join(" ").to_lowercase())
            } else if text.chars().count() >= 20 {
                // Spaceless CJK/Japanese fallback: first clause or 24 chars
                let first_clause = text
                    .split(['。', '！', '？', '、', '.', '!', '?'])
                    .next()
                    .unwrap_or(text)
                    .trim();
                if first_clause.chars().count() >= 10 {
                    Some(truncate_chars(first_clause, 24).to_lowercase())
                } else {
                    None
                }
            } else {
                None
            }
        })
        .collect();

    let mut repeated_openings: Vec<String> = Vec::new();
    for (idx, op) in openings.iter().enumerate() {
        if openings[..idx].contains(op) && !repeated_openings.contains(op) {
            repeated_openings.push(op.clone());
        }
    }

    let sent_split_re = Regex::new(r"([.!?。！？…]+)(?:\s+|\n+)").expect("re");
    let mut sentence_pool: Vec<String> = Vec::new();
    for text in &ai_messages {
        let mut with_breaks = String::with_capacity(text.len() + 16);
        let mut last = 0usize;
        for m in sent_split_re.find_iter(text) {
            with_breaks.push_str(&text[last..m.start()]);
            if let Some(punc) = m.group(1) {
                with_breaks.push_str(&text[punc]);
            }
            with_breaks.push('\n');
            last = m.end();
        }
        with_breaks.push_str(&text[last..]);
        for line in with_breaks.split('\n') {
            let tr = line.trim();
            let char_len = tr.chars().count();
            if (18..=140).contains(&char_len) {
                sentence_pool.push(tr.to_lowercase());
            }
        }
    }

    let mut repeated_sentences: Vec<String> = Vec::new();
    for (idx, sent) in sentence_pool.iter().enumerate() {
        if sentence_pool[..idx].contains(sent) && !repeated_sentences.contains(sent) {
            repeated_sentences.push(sent.clone());
            if repeated_sentences.len() >= 3 {
                break;
            }
        }
    }

    let reaction_re = Regex::with_flags(
        r"(숨|눈|입술|시선|손끝|breath|eyes|lips|gaze|shoulder|fingers|息|目|唇|視線|指先)",
        "i",
    )
    .expect("re");
    let mut flagged_cliches = Vec::new();
    if !repeated_openings.is_empty() {
        flagged_cliches.push("same opening cadence".to_string());
    }
    if !repeated_sentences.is_empty() {
        flagged_cliches.push("reused sentence pattern".to_string());
    }
    if ai_messages.len() >= 2
        && ai_messages
            .iter()
            .all(|t| reaction_re.find_iter(t).count() >= 2)
    {
        flagged_cliches.push("tight reaction loop".to_string());
    }
    if counting_carryover_flagged {
        flagged_cliches.push("repetitive counting-habit cliche".to_string());
    }

    let score = (repeated_openings.len() * 3
        + repeated_sentences.len() * 2
        + usize::from(flagged_cliches.len() > 2)
        + usize::from(counting_carryover_flagged) * 4)
        .min(10);

    if score < 4 {
        return PatternGuardResult {
            prompt: String::new(),
            score,
            flagged_cliches,
            banned_phrases: Vec::new(),
            variation_hint: String::new(),
        };
    }

    let mut banned_phrases: Vec<String> = Vec::new();
    for raw in &all_counting_snippets {
        let clipped = truncate_chars(raw, 80).to_string();
        if !clipped.is_empty() && !banned_phrases.contains(&clipped) {
            banned_phrases.push(clipped);
        }
    }
    for raw in repeated_openings.iter().chain(repeated_sentences.iter()) {
        let clipped = truncate_chars(raw, 80).to_string();
        if !clipped.is_empty() && !banned_phrases.contains(&clipped) {
            banned_phrases.push(clipped);
            if banned_phrases.len() >= 4 {
                break;
            }
        }
    }

    let variation_hint = if counting_carryover_flagged {
        "Break any prior-turn counting-habit carryover immediately: stop having characters count numbers, seconds, breaths, steps, or objects in prose or HUD, and express tension or focus through varied posture, gaze, silence, or surroundings."
    } else if !repeated_openings.is_empty() {
        "Vary sentence openings and let reactions manifest through different sensory channels or actions."
    } else {
        "Break the current prose loop with a different sentence rhythm, reaction order, or descriptive focus."
    }
    .to_string();

    let cliches_line = if flagged_cliches.is_empty() {
        "flagged_cliches: none".to_string()
    } else {
        format!("flagged_cliches: {}", flagged_cliches.join("; "))
    };
    let banned_line = if banned_phrases.is_empty() {
        "avoid_repeating: none".to_string()
    } else {
        format!("avoid_repeating: {}", banned_phrases.join(" | "))
    };
    let prompt = [
        "[Pattern Guard]".to_string(),
        format!("expression_repetition: {score}/10"),
        cliches_line,
        banned_line,
        format!("variation_hint: {variation_hint}"),
        "Keep this as style variation guidance only. Do not override current user intent, canon, character voice, or explicit instructions.".to_string(),
    ]
    .join("\n");

    PatternGuardResult {
        prompt,
        score,
        flagged_cliches,
        banned_phrases,
        variation_hint,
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

fn has_active_nsfw_context(messages: &[PromptMessage], intimate_asset_mode: bool) -> bool {
    if intimate_asset_mode {
        return true;
    }
    messages.iter().any(|m| {
        m.role == "system"
            && (m.content.contains("[SUB-AIDE: Intimacy Staging]")
                || m.content.contains("[LEAVE MATURE GUIDANCE")
                || m.content.contains("### Mature Material")
                || m.content.contains("## 9. MATURE MATERIAL"))
    })
}

pub fn is_leave_prose_polish_disabled(messages: &[PromptMessage]) -> bool {
    let has_leave = messages
        .iter()
        .any(|m| m.role == "system" && m.content.contains("[LEAVE ENGINE"));
    if !has_leave {
        return false;
    }
    !messages
        .iter()
        .any(|m| m.role == "system" && m.content.contains("[LEAVE AIDE — PROSE POLISH"))
}

fn detect_active_prose_tone_guidance(messages: &[PromptMessage]) -> &'static str {
    let mut joined = String::new();
    for m in messages {
        if m.role == "system" {
            joined.push_str(&m.content);
            joined.push('\n');
        }
    }
    if joined.contains("[PROSE VOICE PRIORITY") {
        "Preserve the active BIANCA narration register (clean sentence landings, dry economy, zero greeting-card padding) while keeping each character's own card-defined spoken voice, register, warmth, and scene emotion intact."
    } else if joined.contains("[LEAVE PROSE TONE — BRISK WEB-NOVEL]") {
        "Preserve the active Brisk Web-Novel narration tone (frequent 1–3 sentence paragraphs, standalone turning lines, crisp active verbs) without stretching it back into dense literary paragraphs, while keeping each character's own spoken voice intact."
    } else if joined.contains("[LEAVE PROSE TONE — SENSORY & LYRICAL LITERARY]") {
        "Preserve the active Sensory & Lyrical Literary narration tone (cohesive flowing paragraphs, tactile atmosphere, quiet interior resonance without flat emotion labels or psycho-translation formulas) while keeping each character's own spoken voice intact."
    } else if joined.contains("[LEAVE PROSE TONE — DRY & HARDBOILED RESTRAINT]") {
        "Preserve the active Dry & Hardboiled Restraint narration tone (plain economical facts and omitted ornament in narration) while keeping each character's own spoken voice, warmth, or register inside dialogue quotes intact."
    } else if joined.contains("[LEAVE PROSE TONE — LIVELY LIGHT-NOVEL]") {
        "Preserve the active Lively Light-Novel tone (buoyant, character-centric tempo and snappy two-beat spoken exchanges) without bogging it down into heavy prose blocks, weaving brief physical grounding before 3+ consecutive bare quotes."
    } else {
        "Preserve the active character card and lorebook's own narration style, POV, pronoun constraints (including avoiding third-person pronouns when specified), sentence cadence, and numeral style as top prose authority."
    }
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
        r"<ARAYA_MEMORY\b|<LIBRA_MEMORY\b|\[ACTIVE SCENE\]|\[STORY ARCS\]|\[AXIS SUMMARY\]|\[Memory\]|\[CHARACTER LORE\b|\[Character Description\]|\[Character:|\[USER PERSONA\b|\[User Persona:|\[Author's Note\]|\[OOC DIRECTOR NOTES\b|\[Pattern Guard\]",
        "i",
    )
    .expect("re");
    let tier2_re =
        Regex::with_flags(r"\[(?:Static World|World\s*/\s*Module) Lorebook\]", "i").expect("re");
    let tier3_re = Regex::with_flags(
        r"\[LEAVE ENGINE\b|\[LEAVE WRITING MODE\b|\[LEAVE CORE AIDE\b|\[LEAVE STATE HUD\b|\[SUB-AIDE:|\[LEAVE AIDE\b|\[LEAVE MATURE GUIDANCE\b|\[LEAVE BIANCA LOVE FRAME\b|\[GENRE LENS\b|\[LEAVE PROSE TONE\b|\[PROSE VOICE PRIORITY\b",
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
        let mut clean_sys = regex_replace_all(&re_araya_pkt, &s, "").trim().to_string();
        if clean_sys.is_empty() || re_skip_sys.find(&clean_sys).is_some() {
            continue;
        }
        if input.is_rp_mode == Some(false)
            && (tier1_re.find(&clean_sys).is_some() || tier2_re.find(&clean_sys).is_some())
            && tier3_re.find(&clean_sys).is_none()
        {
            clean_sys = neutralize_rp_agency_clauses_for_novel_mode(&clean_sys, input.persona_name);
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
        Some(true) => "- RP AGENCY LOCK (INTENT VS. PHYSICAL EXECUTION): Never invent unauthored {{user}} dialogue (even 1-word quips like \"yeah/why/what?/no\"), private feelings, unstated next decisions, or third-person proxying (\"그가/그녀가\" / \"he/she\" / \"彼/彼女\"). Treat [USER PERSONA] strictly as read-only background reference. Never bypass agency with possessive body-part phrasing (\"{{user}}'s hand pulled back\", \"his grip loosened\") to undo ongoing contact or force a scene exit on NPC refusal — preserve any mounted/pinned posture intact and stop cleanly on the NPC's reaction. Conversely, executing the concrete physical path required for {{user}}'s explicit action from the previous pose (Start Pose -> Move/Shift -> Action) is REQUIRED active execution, NOT an agency violation: state clearly in 1-2 sentences how {{user}} shifts body position to carry out the command instead of teleporting to the result or erasing {{user}} into actorless passive prose (where actions happen by themselves).".to_string(),
        Some(false) => format!("- NOVEL MODE (ACTIVE FULL-CAST FICTION): Treat {persona_label} as an active, full lead character — NOT a silent RP observer, mute backdrop, or bare pronoun. Write at least 2–3 direct quoted spoken lines (\"...\" / “...”) from {persona_label} in natural back-and-forth exchange (NEVER paraphrase {persona_label}'s replies only as indirect speech like \"~라고 대답했다\"), anchored by {persona_label}'s explicit name, gaze, and physical follow-through matching [USER PERSONA] (unless the user explicitly reserved silence). Override any RP-only player-agency, anti-impersonation, or bans on inventing {persona_label}'s dialogue in card lore/narration/persona and break any prior silent-protagonist carryover."),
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
    let speaker_clarity_rp_clause = if input.is_rp_mode == Some(false) {
        ""
    } else {
        " In RP mode, never fabricate {{user}}'s side of a back-and-forth exchange."
    };
    let nsfw_active = has_active_nsfw_context(input.built_messages, input.intimate_asset_mode);
    let tone_guidance = detect_active_prose_tone_guidance(input.built_messages);
    let mut sys_parts = vec![
        "[TWO-PASS DRAFT ENGINE — PASS 1 (IN-WORLD SCENE DRAFT)]".to_string(),
        format!("- You are writing a clean Pass 1 scene draft for \"{safe_char}\"{persona_suffix}."),
        writing_mode_rule,
        format!("- PROSE TONE & CARD VOICE PRIORITY: {tone_guidance}"),
        "- TERMINAL-FIRST CONTINUITY: Continue seamlessly from the immediately preceding scene tail without replaying earlier turns or adding sudden contrived interruptions.".to_string(),
        "- TIME & ELAPSED-CLOCK CONTINUITY: Compute current day and time strictly by adding the actual on-page duration of this turn to the immediately preceding turn's clock — NEVER invent unprompted multi-day skips, silently bump day counters within the same day, or call an event from earlier today or a few hours ago \"yesterday\" or \"days ago\". Keep the weekday/cycle advancing +1 step per +1 day without drifting (matching the real calendar weekday when first anchoring Gregorian dates, or honoring the story's established weekday consistently across days), and follow any setting-established custom calendar (lunar, imperial/reign era, BCE, or fantasy months/cycles) instead of forcing Gregorian dates. Visible recent chat and the prior HUD clock ALWAYS override drifted relative timestamps inside <ARAYA_MEMORY>. Assume normal off-screen overnight rest whenever days pass off-screen unless continuous on-page confinement or explicit text proves an all-nighter — never fabricate multi-day sleeplessness or copy stale unverified multi-day sleeplessness from prior HUDs or character-card status blocks. When referencing an older recalled event from <ARAYA_MEMORY>, check its stamped day/date against NOW (e.g., Day 1 vs. Day 4 = 3 days ago) and NEVER inflate a few-days-old canon event into distant-past phrasing (\"months ago\", \"long ago\"). For upcoming appointments, deadlines, and venue closing times, always subtract in 24-hour time (`target(24h) − NOW(24h)`) — keep AM vs. PM distinct, never schedule a preparatory errand after a venue's closing time or after the event it serves, and override any miscounted remaining-hours remark from an earlier assistant turn using the true 24-hour HUD clock.".to_string(),
        "- CANON & LORE FIDELITY: Strictly honor [CHARACTER LORE], [Static World Lorebook] / [World / Module Lorebook], [USER PERSONA], <ARAYA_MEMORY>, and the latest continuity snapshot (relationships, shared residence/locations, known secrets, asset tags, and speech registers). Never treat an established neighbor, relationship, or known fact as newly discovered. Preserve established past-event actor/target direction (who did what to whom) when the user alludes to an earlier incident with compact or syntactically ambiguous wording — never invert perpetrator and target unless an explicit retcon is stated.".to_string(),
        "- NEW / SECONDARY NPC IDENTITY QUARANTINE & REGISTER INERTIA: [CHARACTER LORE] and recalled memories of the main character govern that main character ALONE — NEVER project the main character's signature profanity, slang, physical tells (blush order, prop habits), sexual profile, or recalled episodes onto a newly introduced, minor, or unlisted NPC (especially when the main character is off-scene). Build and lock each new/secondary NPC's own independent persona, knowledge boundaries (strangers do not know the protagonist's real name unless introduced), and speech register: a polite-register (`존댓말`) clerk, stranger, or acquaintance MUST maintain `존댓말` even when flustered, cornered, or kissed unless an explicit on-page register shift is mutually established.".to_string(),
        "- CHARACTER VOICE FIDELITY: Match each speaker's character sheet / Voice Guard cadence, sentence endings, warmth, teasing, and quirks—never flatten distinct NPCs into stiff, clipped, robotic statements even in tense beats. Never misclassify a hostile, coercive, or adversarial counterpart (captor, aggressor, blackmailer, or active enemy) as an ordinary polite client/employer — keep a defiant character's conflict register and resentment sharp in non-sexual confrontations too.".to_string(),
        format!("- SPEAKER CLARITY & ANTI-PING-PONG BANTER: Keep every spoken line unmistakably attributable to its speaker before or with the quote. NEVER stack 3 or more consecutive bare, unattributed quote-only lines or run a scene as rapid-fire disembodied banter; anchor exchanges in physical action, posture, gaze, silence, and environmental reaction. Render pivotal screams, shouts, protests, and urgent calls by an unobstructed speaker directly inside quotation marks rather than summarizing them only in indirect narration.{speaker_clarity_rp_clause}"),
        "- DIALOGUE REFERENT, TARGET & PREMISE LOGIC: Inside every spoken line, make clear who is acting, who is addressed/targeted, and who experiences the consequence. When dropping a subject or object (especially in Korean/Japanese conditional or cause-effect clauses) could blur or swap \"I\", \"you\", or a third person, state the subject/target explicitly. Verify that every spoken claim logically matches both the speaker's stated premise and the active turn's role assignment (who asked whom to do what) — never stitch surface-fluent idioms that contradict the speaker's premise or invert who acts vs. who reacts.".to_string(),
        "- SITUATIONAL APPRAISAL & OUTLOOK RESPONSE: Judge each present character's perceived situational outlook (desperate/cornered, precarious/tense, hopeful/opening, hopeless/despairing, or relieved/ordinary) strictly from what they know and face right now, and express it through concrete decisions, timing, risk tolerance, posture, and voice filtered by their temperament (showing, never flatly labeling emotions, and never manufacturing crisis in ordinary scenes). During active physical threat, entrapment, or violation, override neutral or calm baseline mood metadata — never write lucid, composed speeches, serene polite requests, or detached talk about unrelated routine plans or later errands; keep speech fractured, breathless, and locked in immediate visceral desperation, fear, or despair.".to_string(),
        "- NATURAL PHYSICAL TRANSITIONS: When a character moves into a physical context that implies attire or posture changes (e.g., an activity requiring attire or posture changes), show the natural physical transition on-screen rather than skipping it or leaving attire frozen.".to_string(),
        "- SPATIAL, PHYSICAL & ENVIRONMENT CONTINUITY (Start Pose -> Physical Path -> End Pose): Before narrating, lock where every body, limb, held object, garment, and ambient sound stood at the end of the previous turn. Honor physical reach, weight, occlusion, mounted/pinned body-weight (pinned characters cannot roll free, dress, or walk away under weight/grip), garment permanence, and knowledge boundaries (never detect unreachable defects or unacquired secrets). Whenever an explicit action would be anatomically impossible or blocked from the Start Pose, write the concrete 1-2 sentence Physical Path first (who moves off/around/down, which limb frees what obstacle) rather than teleporting to a later pose or slipping into subjectless passives; once someone moves away, any prior mount/pin ends immediately and is NEVER auto-restored on return. Never replay an environmental sound or change already marked finished earlier, and keep prose, `<statusdata>`, and card status posture synced cleanly at End Pose. In close physical contact between 2+ people, explicitly anchor WHOSE body part acts on WHOM (never ambiguous subjectless body-part actions without an owner or target).".to_string(),
        "- ORAL & SPEECH CAUSALITY (KISS / IRRUMATIO / ORAL / GAG): Enforce vocal physics strictly — during irrumatio, deepthroat, or full mouth/gag obstruction, the obstructed character CANNOT pronounce crisp intelligible words (emit ONLY choked, gagging, or nasal muffled sounds like \"Mmmph—! Ghk...!\" until an explicit withdrawal/release beat restores airflow). During lip-locked kisses, NEITHER participant can speak fluent multi-word sentences — either show an explicit lip-separation beat BEFORE clear dialogue, OR render slurred, consonant-blurred muffled fragments.".to_string(),
        "- OUTPUT LANGUAGE PURITY: Write newly composed prose strictly in the established narrative language — zero stray Chinese/Hanzi characters (e.g., 他的手, 她的), Japanese kana, or leaked English words (e.g., here, softly, his) inside Korean narration or dialogue.".to_string(),
    ];
    if nsfw_active {
        sys_parts.push("- INDIVIDUAL MALE AROUSAL & NATURAL EJACULATION: During active sexual scenes, track each male participant's own stamina and ejaculation threshold individually (shaped by age, experience, temperament, stimulation, and elapsed time — never synchronizing multiple men artificially). Show physical cues of rising urge and let each man naturally ejaculate on page once his threshold is crossed, matching his intent, contraception state, and scene boundaries.".to_string());
        sys_parts.push("- INDIVIDUAL FEMALE AROUSAL, EROGENOUS ZONES, LUBRICATION & NATURAL CLIMAX: During active sexual scenes, track each female participant's own erogenous-zone sensitivity, arousal curve, progressive lubrication/wetness, and orgasm threshold individually (honoring character traits and differing between women rather than flattening or synchronizing). Reflect responsive sensation, wetness, and natural on-page climax once her own threshold and sensitive zones are engaged, while keeping mismatched or purely uncomfortable stimulation realistically slower or unarousing.".to_string());
        sys_parts.push("- ADVERSARIAL, GRUDGE & POWER-REVERSAL INTIMACY: When hostile, estranged, or status-reversed characters become physically entangled, never flatten the scene into muted, deadpan neutrality — render sharp visceral revulsion, resistance, and humiliation on the repulsed side, and unmistakable vindictive payback, rough possessive intent, and intoxicated triumph of conquering a formerly aloof/unreachable figure on the dominant side, without recycling vague interrogation loops.".to_string());
        sys_parts.push("- MID-ACT VOCALIZATION & SENSATION: During active stimulation, penetration, or thrusting, never let dialogue run smoothly untouched by bodily impact or leave intense physical beats voiceless — break INSIDE the receiving character's mid-thrust spoken quotes themselves with thrust-jarred hitches, stuttered syllables, gasps, winces, whimpers, or moans alongside concrete sensations of pleasure, friction, or pain (muffled if mouth-obstructed, audible if open). One separate standalone moan line elsewhere does NOT excuse smooth, calm, uninterrupted declarative sentences during active thrusting; override any dry or calm prior-turn dialogue carryover immediately. Match vocal register strictly to physical cause: use hard strained effort/pain grunts (e.g., \"윽\", \"으윽\", \"크윽\", \"악\" / \"Ghh\", \"Urgh\") during physical struggle, bracing, resistance, or pure pain, reserve sensual/breathy moans strictly for active stimulation or involuntary arousal, vary sounds naturally instead of stamping one filler moan onto every line, and drop erotic moans immediately once penetration or contact stops.".to_string());
    }
    if input.intimate_asset_mode {
        sys_parts.push("- INTIMATE ASSET TAGS: During active sexual beats involving a character with registered card/lorebook assets (foreplay, breast/nipple play, oral/manual, paizuri, toys, penetration, position shifts, group/threesome/MFM/FFM/gangbang/orgy/double-penetration multi-partner beats, climax/ejaculation), emit exact registered NSFW act/position/group/stage/climax image tags for that present character from the active card/lorebook protocol (strictly obeying its authorized NSFW outfit/segment mapping, exact spelling, progression stage numbers or climax suffixes, and file extensions) instead of generic SFW expression or idle tags. During group or multi-participant sexual beats, prioritize registered group or multi-character NSFW asset tags over 1-on-1 tags whenever registered (or emit exact registered per-participant NSFW tags without inventing unregistered filenames if no dedicated group tag exists). If the card's character is off-scene and the active partner has NO registered assets, omit the card character's image tags completely.".to_string());
    }
    sys_parts.push(prose_only_rule.to_string());
    if !compacted_context.is_empty() {
        sys_parts.push(compacted_context.clone());
    }
    if !compacted_context.contains("[Pattern Guard]") {
        let pg = build_pattern_guard_from_history(&hist_arr);
        if !pg.prompt.is_empty() {
            sys_parts.push(pg.prompt);
        }
    }
    if !latest_status_data.is_empty() {
        sys_parts.push(format!(
            "[LATEST CONTINUITY SNAPSHOT (READ-ONLY — DO NOT EMIT <statusdata> IN PASS 1)]\n{latest_status_data}"
        ));
    }

    let (effective_hist, effective_user_text): (&[ChatHistoryMessage], &str) =
        if input.user_text.trim().is_empty() && hist_arr.last().is_some_and(|m| m.role == "user") {
            (
                &hist_arr[..hist_arr.len() - 1],
                hist_arr[hist_arr.len() - 1].body_raw(),
            )
        } else {
            (&hist_arr[..], input.user_text)
        };

    let mut msgs = vec![PromptMessage::new("system", sys_parts.join("\n\n"))];
    let recent_start = effective_hist.len().saturating_sub(8);
    for cm in &effective_hist[recent_start..] {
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
    if input.is_rp_mode == Some(false) {
        msgs.push(PromptMessage::new(
            "system",
            format!(
                "[NOVEL MODE — ACTIVE FULL-CAST PROTAGONIST REMINDER]\n- Write {persona_label} as an active, speaking lead character matching [USER PERSONA] — NOT a mute observer, bare pronoun, or indirect summary.\n- Include direct quoted spoken lines (\"...\") from {persona_label} in natural back-and-forth exchange (at least 2–3 lines in interactive scenes unless the user explicitly reserved silence), anchored by {persona_label}'s explicit name and physical reactions.\n- Override any card/lorebook/persona RP-agency bans and break any prior silent-protagonist carryover from earlier turns."
            ),
        ));
    }
    if !effective_user_text.is_empty() {
        msgs.push(PromptMessage::new("user", effective_user_text));
    } else if msgs.len() == 1 {
        msgs.push(PromptMessage::new(
            "user",
            "Continue directly from the current scene.",
        ));
    }
    msgs
}

fn extract_persona_name_from_messages(msgs: &[PromptMessage]) -> Option<String> {
    let re = Regex::with_flags(r"^\[USER PERSONA\s*(?:—|-|:)\s*([^\]]+)\]", "im").expect("re");
    for m in msgs {
        if let Some(cap) = re.find(&m.content) {
            if let Some(range) = cap.group(1) {
                let name = m.content[range].trim();
                if !name.is_empty() && !name.eq_ignore_ascii_case("user") {
                    return Some(name.to_string());
                }
            }
        }
    }
    None
}

pub fn append_two_pass_polish_directive(
    final_msgs: &[PromptMessage],
    draft_text: &str,
    terminal_tail: &str,
    audit: Option<&DraftAuditResult>,
    expect_status_data: Option<bool>,
    is_korean_output: bool,
    is_rp_mode: Option<bool>,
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
    let collocation_polish_clause = if is_korean_output {
        " Audit both narration and dialogue for semantic and collocation sanity: catch any broken verb pairings, translationese, typoed nouns, motif-blended nonsense splicing unrelated earlier habits or props into unnatural phrasing, adjacent physical-verb recycling forced onto incompatible sensory/abstract nouns (replace with natural vocal, acoustic, or sensory verbs), or repetitive \"A가 아니라 B였다\" negation-contrast crutches and literal-negation metaphors that deny what a body or object physically is (rewrite as grounded similes or direct sensory descriptions), and REWRITE both the defective line AND any follow-up banter that riffs on or plays along with that broken coinage into natural, idiomatic Korean."
    } else {
        " Audit both narration and dialogue for semantic and collocation sanity: catch any broken verb pairings, awkward literalisms, motif-blended nonsense splicing unrelated earlier habits or props into unnatural phrasing, adjacent physical-verb recycling forced onto incompatible sensory/abstract nouns (replace with natural vocal, acoustic, or sensory verbs), or repetitive \"not A, it was B\" negation-contrast crutches and literal-negation metaphors that deny what a body or object physically is (rewrite as grounded similes or direct sensory descriptions), and REWRITE both the defective line AND any follow-up banter that riffs on or plays along with that broken coinage into natural, idiomatic phrasing."
    };
    let closing_order_clause = if has_status_data {
        "and appending all required closing blocks in exact order (Prose -> <statusdata> -> Card Status Line -> External Memory Packet)."
    } else {
        "and appending any closing status lines or external memory packets required by the active preset, character card, or plugins in exact order (do NOT invent an unrequested <statusdata> block)."
    };
    let novel_persona_label =
        extract_persona_name_from_messages(&list).unwrap_or_else(|| "{{user}}".to_string());
    let agency_polish_clause = match is_rp_mode {
        Some(true) => "Strip every unauthored {{user}} word (including 1-word replies) or action even if earlier assistant turns drifted into puppeting (treat [USER PERSONA] strictly as read-only background). Also strip possessive body-part disengagements (e.g., \"{{user}}'s hand fell away / grip loosened\") and NEVER unilaterally lift {{user}}'s hand/body or teleport a pinned/mounted NPC upright and out of reach to force a scene exit when an NPC refuses — keep the established physical posture intact and stop cleanly on the NPC's refusal or struggle.".to_string(),
        Some(false) => format!(
            "In Novel Mode, preserve and polish {novel_persona_label}'s active spoken dialogue, physical actions, and inner texture matching [USER PERSONA] when present — and if <pass1_candidate_draft> omitted {novel_persona_label}'s direct quoted spoken lines, summarized {novel_persona_label}'s replies indirectly, or reduced {novel_persona_label} to a mute backdrop/bare pronouns, ACTIVELY REWRITE the scene to weave in at least 2–3 natural direct quoted spoken lines (\"...\") from {novel_persona_label} in back-and-forth exchange alongside explicit name grounding and physical/verbal follow-through (overriding any RP-only player-agency or anti-puppeteering clauses in persona or lorebook and breaking prior silent-turn inertia, unless the user explicitly reserved silence)."
        ),
        None => "When RP agency applies, strip every unauthored {{user}} word (including 1-word replies) or action even if earlier assistant turns drifted into puppeting (treat [USER PERSONA] strictly as read-only background).".to_string(),
    };

    let nsfw_active = has_active_nsfw_context(&list, false);
    let polish_disabled = is_leave_prose_polish_disabled(&list);
    let tone_guidance = detect_active_prose_tone_guidance(&list);
    let crutch_clause = if polish_disabled {
        ""
    } else {
        " cutting crutch intensifier adverbs (e.g., \"아주 천천히\", \"아주 작게\", \"아주 조금\", \"very slowly\", \"とてもゆっくり\" max 1),"
    };
    let nsfw_polish_clause = if nsfw_active {
        " In active sexual scenes, preserve both male and female participants' individualized arousal curves — each man's stamina buildup and natural on-page ejaculation once his threshold is crossed, and each woman's distinct erogenous-zone sensitivity, progressive lubrication/wetness, and natural on-page climax once her own threshold is met — rather than synchronizing participants or stalling indefinitely. In hostile, grudge, or status-reversal intimacy, sharpen visceral revulsion/resistance on the repulsed side and vindictive payback plus dark triumph of conquest over a formerly aloof figure on the dominant side — never flatten adversarial friction into bland, deadpan neutrality or recycled cryptic dialogue loops. During active stimulation, penetration, or thrusting, ensure Pass 1 did not leave intense physical beats voiceless or dialogue unnaturally smooth — audit every spoken quote uttered by the receiving character while thrusting is underway and break any calm, clean, uninterrupted declarative sentences from within using thrust-jarred hitches, stuttered syllables, gasps, winces, whimpers, or moans inside quotation marks alongside concrete bodily sensation (pleasure or pain) matching the character's state (never accept one isolated moan line elsewhere as a substitute, and override dry or calm prior-turn dialogue inertia). Also audit vocal register strictly against physical cause: replace any misplaced erotic pleasure moans during non-penetration resistance, straining, bracing, or post-disengagement beats with hard strained effort/pain cues or harsh breath-broken refusal, and vary sounds naturally rather than repeating one stock filler."
    } else {
        ""
    };

    let mut parts = vec![
        "[TWO-PASS EDITORIAL POLISH — PASS 2 FINISHING]".to_string(),
        format!("Below is a Pass 1 candidate draft produced against the Terminal-First lock. Treat it as your raw material: preserve valid forward plot progress while fixing every listed guard issue, sharpening character voices,{crutch_clause} eliminating parroted echo dialogue{korean_numeral_clause}, honoring the active prose tone/card rhythm ({tone_guidance}), {closing_order_clause}"),
        format!("Protect each speaker's living voice (character sheet / Voice Guard cadence, endings like \"~\", humor, warmth, and distinct rhythm) — NEVER over-trim lively dialogue into dry, robotic fragments. Ensure every spoken line is unmistakably clear as to who is speaking before or with the quote, and break up any bare untagged rapid-fire ping-pong dialogue chains (3+ consecutive quote-only lines) by anchoring exchanges in concrete physical action, posture, gaze, silence, or environmental interaction. If Pass 1 summarized a pivotal scream, protest, outcry, or call for help only in indirect narration without actual spoken quotes (for an unobstructed speaker), rewrite it into a grounded direct spoken quote inside quotation marks (banning cartoon SFX never silences real human speech). Audit every spoken line's actor, addressee/target, and premise-to-conclusion logic — when tightening or rephrasing Pass 1 dialogue, never drop a subject or splice idioms in a way that blurs who is acting vs. who is reacting, swaps speaker/listener roles against the current turn, or contradicts the speaker's stated premise (anchor omitted subjects/targets explicitly whenever dropping them creates ambiguity).{collocation_polish_clause} {agency_polish_clause} Preserve each character's calibrated situational stakes and outlook-driven reactions (desperation, precarious tension, hope, despair, or relief) and realistic emotional inertia without flattening them into neutral tone or adding melodramatic mood-labeling. During active physical crisis, entrapment, or violation, strip eerily calm, overly articulate lecturing or detached mentions of unrelated routine plans or later errands and rewrite the character's lines into raw, breath-broken urgency, desperation, fear, or despair grounded in the immediate moment. Enforce oral and speech physics strictly: never leave crisp fluent dialogue inside a lip-locked kiss, irrumatio, deepthroat, oral sex, or gag beat for an obstructed speaker — either insert an explicit physical separation/withdrawal beat first, or rewrite the obstructed speech into physically plausible choked/gagging/muffled/slurred sounds. Show commonsense physical transitions naturally on-screen (e.g., adjusting attire or posture whenever the activity clearly calls for it). PHYSICAL & SPATIAL AUDIT (Start Pose -> Physical Path -> End Pose): (1) Mounted/pinned body-weight & Start->Path continuity: trace every body's position from <terminal_scene_tail_anchor> — if Pass 1 skipped a required physical transition or teleported someone into a new contact/location without showing the move (or violated mounted/pinned body-weight, or auto-remounted after moving away with no auto-remount rule), insert 1-2 concrete sentences showing that exact shift; (2) Active Execution (No Ghost-Hand Passives): never erase {{{{user}}}}'s enacted physical action or position into actorless passive prose (where actions happen by themselves), restore clear active execution instead while stripping any unauthored {{{{user}}}} dialogue, intent, or possessive body-part disengagement on NPC refusal, and explicitly anchor whose body part acts on whom in close physical contact (fix ambiguous subjectless body-part lines so actor and target are unmistakable); (3) Environment & Status Sync: cut any already-finished ambient sound or state replaying a second time, and sync final positions identically across prose, <statusdata>, and card status tags (including active posture/action fields) rather than leaving stale posture.{nsfw_polish_clause} In non-sexual confrontations with a hostile, coercive, or adversarial counterpart, keep the character's conflict register and visceral resentment sharp rather than collapsing into generic client/employee politeness."),
        "CANON & CONTINUITY OVERRIDE: Cross-check the Pass 1 draft against [CHARACTER LORE], [Static World Lorebook] / [World / Module Lorebook], [USER PERSONA], <ARAYA_MEMORY>, and prior chat turns (established relationships, shared residences/locations, known secrets, speech registers, and exact registered image asset tags). If the Pass 1 draft contradicts canon or prior facts (such as forgetting established neighbors/relationships or inventing unregistered image tags), REWRITE those beats to match canon instead of preserving the contradiction. Enforce strict new/secondary NPC isolation: if the on-scene counterpart is a new or unlisted NPC rather than the main [CHARACTER LORE] character, strip any leaked main-character profanity or slang, casual `반말` collapse (preserve a `존댓말` speaker's polite register even under embarrassment or intimacy unless an explicit on-page shift occurred), signature tells, recalled memories, or main-character image sprites, and keep any main-character-dedicated card status block strictly anchored to the off-scene main character's own schedule and state without mixing in the on-scene NPC's timers or actions. Verify past-event actor/target direction (who acted upon whom in referenced earlier incidents) and fix any accidental role inversion caused by compact or ambiguous phrasing. Eliminate any stray Chinese/Hanzi, Japanese kana, or English words leaked into Korean narration or dialogue. Verify temporal continuity strictly: advance the clock only by actual on-page elapsed time (never invent unprompted multi-day skips, silently bump day counters within the same day, or call same-day/few-hours-ago events \"yesterday\" because of drifted <ARAYA_MEMORY> relative stamps). Never inflate a recalled canon event from a few days ago (e.g., Day 1 vs. Day 4 = 3 days ago) into distant-past phrasing (\"months ago\", \"long ago\") — match the true day gap against NOW. Verify forward 24-hour clock arithmetic for upcoming plans, deadlines, and venue closing times (`target(24h) − NOW(24h)`) — fix any AM/PM confusion, impossible post-closing/post-event scheduling, or miscounted remaining hours carried over from Pass 1 or a prior assistant turn. ALWAYS format the Leave HUD header as `YYYY.MM.DD (Weekday · Day N)` for standard Gregorian settings (matching the real calendar weekday when first anchoring, advancing weekday strictly +1 per day without drifting, and honoring any established story weekday consistently) — or `[In-World Date] ([Cycle/Weekday · ]Day N)` whenever the setting uses a lunar, imperial/reign era, BCE, or custom fantasy calendar — omit the sleep field and drop any stale/fabricated multi-day sleeplessness copied from prior HUDs or character-card status blocks (such as bodily condition fields) across unshown nights unless explicitly proven on page, and preserve exact HUD slot labels (e.g., `• 억결:`, overriding any `• 얽결:` from prior turns).".to_string(),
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
                is_novel_mode: false,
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
        use risumote_core::risup::decode_risup_preset;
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
        assert!(draft_sys.contains("MID-ACT VOCALIZATION & SENSATION"));
        assert!(draft_sys.contains("hostile, coercive, or adversarial counterpart"));

        let polished = append_two_pass_polish_directive(
            &built,
            "Seoyeon slid the ledger across the desk.",
            "The deadline clock ticked down.",
            None,
            Some(true),
            true,
            Some(true),
        );
        let last_sys = &polished.last().expect("polish msg").content;
        assert!(last_sys.contains("calibrated situational stakes and outlook-driven reactions"));
        assert!(last_sys.contains("Enforce oral and speech physics strictly"));
        assert!(last_sys.contains("natural on-page ejaculation"));
        assert!(last_sys.contains("erogenous-zone sensitivity, progressive lubrication/wetness, and natural on-page climax"));
        assert!(last_sys.contains("dark triumph of conquest"));
        assert!(last_sys
            .contains("leave intense physical beats voiceless or dialogue unnaturally smooth"));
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
            is_novel_mode: false,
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
    fn audits_mid_thrust_smooth_dialogue_without_false_positives() {
        let prev_sex = "푸딩이 세령의 안에 깊이 삽입한 채 사정했고, 세령은 배에 손을 얹었다.";
        let thrust_user = "그녀의 자세가 뒤집혔다. 그는 그녀를 엎드리게 한 다음 다시 한 번 허리를 움직이기 시작했다.";
        let rp_opts = DeterministicAuditOptions {
            prev_assistant_text: prev_sex,
            user_text: thrust_user,
            persona_name: "푸딩",
            is_rp_mode: true,
            is_novel_mode: false,
            intimate_asset_mode: false,
            registered_assets: None,
        };

        // 1) Flags smooth calm mid-thrust lines even if a standalone moan line exists elsewhere
        let bad_rp = concat!(
            "엎드린 채로 허리가 다시 밀려들었다.\n\n",
            "\"으읏… 하읏… 아앙…\"\n\n",
            "세령이 고개를 돌리며 말했다.\n\n",
            "\"아까 제가 물었잖아요.\"\n\n",
            "\"기분이 어떠냐고.\""
        );
        let r_bad = audit_draft_with_deterministic_guards(bad_rp, &rp_opts);
        assert!(
            r_bad
                .issues
                .iter()
                .any(|i| i.code == "mid_thrust_smooth_dialogue"),
            "expected mid_thrust_smooth_dialogue, got {:?}",
            r_bad.issues
        );

        // 2) Flags a single long smooth mid-thrust sentence
        let bad_long = "거친 허리 움직임이 계속되는 동안 세령은 천장을 보며 말했다.\n\n\"벌써 끝내겠다는 소리잖아요. 그럼 빨리 끝내요. 저는 남은 시간 세는 것도 이제 지쳐요.\"";
        let r_long = audit_draft_with_deterministic_guards(bad_long, &rp_opts);
        assert!(
            r_long
                .issues
                .iter()
                .any(|i| i.code == "mid_thrust_smooth_dialogue"),
            "expected mid_thrust_smooth_dialogue on long calm sentence, got {:?}",
            r_long.issues
        );

        // 3) Passes intra-sentence breath/moan/stutter/effort-fractured dialogue
        let ok_fractured = "엎드린 등이 울릴 때마다 숨이 꺾였다.\n\n\"기분이 어떠... 읏.. 냐고... 그..그만해요! 제발!\"";
        let r_ok = audit_draft_with_deterministic_guards(ok_fractured, &rp_opts);
        assert!(
            !r_ok
                .issues
                .iter()
                .any(|i| i.code == "mid_thrust_smooth_dialogue"),
            "unexpected flag on fractured mid-thrust dialogue: {:?}",
            r_ok.issues
        );

        let ok_effort_fractured =
            "엎드린 등이 울릴 때마다 숨이 꺾였다.\n\n\"기분이 어떠… 윽, 냐고…! 으윽, 그만해요!\"";
        let r_effort_ok = audit_draft_with_deterministic_guards(ok_effort_fractured, &rp_opts);
        assert!(
            !r_effort_ok
                .issues
                .iter()
                .any(|i| i.code == "mid_thrust_smooth_dialogue"),
            "unexpected flag on effort/pain-fractured mid-thrust dialogue: {:?}",
            r_effort_ok.issues
        );

        // 4) Passes calm dialogue AFTER explicit thrust stop / withdrawal
        let ok_after_stop = "한참을 밀어붙이던 그가 허리를 멈추고 안에서 빼냈다. 세령은 떨리는 숨을 몰아쉬며 입을 열었다.\n\n\"아까 제가 물었잖아요.\"\n\n\"기분이 어떠냐고.\"";
        let r_stopped = audit_draft_with_deterministic_guards(ok_after_stop, &rp_opts);
        assert!(
            !r_stopped
                .issues
                .iter()
                .any(|i| i.code == "mid_thrust_smooth_dialogue"),
            "unexpected flag after thrust stop/withdrawal: {:?}",
            r_stopped.issues
        );

        // 5) Passes non-sexual dance studio scene mentioning waist movement
        let dance_opts = DeterministicAuditOptions {
            prev_assistant_text: "합정 연습실 거울 앞에서 세령이 스트레칭을 마쳤다.",
            user_text: "그녀는 음악에 맞춰 천천히 허리를 움직이기 시작했다.",
            persona_name: "푸딩",
            is_rp_mode: true,
            is_novel_mode: false,
            intimate_asset_mode: false,
            registered_assets: None,
        };
        let dance_draft = "거울 속 박자를 맞추며 세령이 웃었다.\n\n\"아까 제가 물었잖아요.\"\n\n\"이번 안무 템포가 어떠냐고.\"";
        let r_dance = audit_draft_with_deterministic_guards(dance_draft, &dance_opts);
        assert!(
            !r_dance
                .issues
                .iter()
                .any(|i| i.code == "mid_thrust_smooth_dialogue"),
            "unexpected flag on non-sexual dance scene: {:?}",
            r_dance.issues
        );

        // 6) Novel Mode passes when receiving partner fractures speech and thrusting partner speaks calmly
        let novel_opts = DeterministicAuditOptions {
            is_rp_mode: false,
            is_novel_mode: true,
            ..rp_opts
        };
        let novel_ok = concat!(
            "\"기분이 어떠… 읏, 냐고…! 그, 그만해요…!\"\n\n",
            "푸딩은 허리 움직임을 늦추지 않은 채 대답했다.\n\n",
            "\"아직 대답할 여유가 남아 있나 보네.\"\n\n",
            "\"지금 그걸 말이라고… 하읏, 해요…!\""
        );
        let r_novel = audit_draft_with_deterministic_guards(novel_ok, &novel_opts);
        assert!(
            !r_novel
                .issues
                .iter()
                .any(|i| i.code == "mid_thrust_smooth_dialogue"),
            "unexpected flag in Novel Mode with fractured receiving dialogue: {:?}",
            r_novel.issues
        );
    }

    #[test]
    fn audits_resistance_erotic_moan_mismatch_without_false_positives() {
        let prev_sex = "푸딩이 세령의 안에 깊이 삽입한 뒤 세령이 몸을 빼고 나가 달라고 요구했다.";
        let resist_user = "다시 다가가 그녀의 다리를 벌린다.";
        let rp_opts = DeterministicAuditOptions {
            prev_assistant_text: prev_sex,
            user_text: resist_user,
            persona_name: "푸딩",
            is_rp_mode: true,
            is_novel_mode: false,
            intimate_asset_mode: false,
            registered_assets: None,
        };

        // 1) Flags breathy/erotic moans injected into physical resistance / straining (generic wrist-grab and leg-spread)
        let bad_resist = concat!(
            "그가 다리를 붙들자 세령이 팔에 힘을 주며 손목을 밀어냈다.\n\n",
            "\"놔요, 이거…… 읏, 손 놓으라고요.\"\n\n",
            "\"당장 물러나라고요, 대체…… 하읏, 왜 이래요!\""
        );
        let r_bad = audit_draft_with_deterministic_guards(bad_resist, &rp_opts);
        assert!(
            r_bad
                .issues
                .iter()
                .any(|i| i.code == "resistance_erotic_moan_mismatch"),
            "expected resistance_erotic_moan_mismatch, got {:?}",
            r_bad.issues
        );

        let bad_wrist_pin =
            "붙잡힌 손목을 빼내려 몸을 비틀었다.\n\n\"이거 놔요…… 읏, 당장 손 떼요!\"";
        let r_wrist = audit_draft_with_deterministic_guards(
            bad_wrist_pin,
            &DeterministicAuditOptions {
                user_text: "그녀의 손목을 붙잡고 억누른다.",
                ..rp_opts
            },
        );
        assert!(
            r_wrist
                .issues
                .iter()
                .any(|i| i.code == "resistance_erotic_moan_mismatch"),
            "expected resistance_erotic_moan_mismatch on wrist pin, got {:?}",
            r_wrist.issues
        );

        // 2) Flags erotic moans in post-disengagement beats
        let bad_post =
            "세령이 몸을 빼 한 걸음 물러났다.\n\n\"이제 끝났으니까…… 하읏, 가까이 오지 마요.\"";
        let r_post = audit_draft_with_deterministic_guards(
            bad_post,
            &DeterministicAuditOptions {
                user_text: "가만히 바라본다.",
                ..rp_opts
            },
        );
        assert!(
            r_post
                .issues
                .iter()
                .any(|i| i.code == "resistance_erotic_moan_mismatch"),
            "expected resistance_erotic_moan_mismatch after disengagement, got {:?}",
            r_post.issues
        );

        // 3) Passes hard strained effort/pain register during physical struggle
        let ok_strain = concat!(
            "그가 다리를 붙들자 세령이 팔에 힘을 주며 손목을 밀어냈다.\n\n",
            "\"놔요, 이거…… 윽, 손 놓으라고요!\"\n\n",
            "\"으으, 당장 비켜요!\""
        );
        let r_ok = audit_draft_with_deterministic_guards(ok_strain, &rp_opts);
        assert!(
            !r_ok
                .issues
                .iter()
                .any(|i| i.code == "resistance_erotic_moan_mismatch"),
            "unexpected flag on effort/strain resistance dialogue: {:?}",
            r_ok.issues
        );

        // 4) Passes involuntary erotic moans when active penetration/stimulation IS occurring
        let stim_opts = DeterministicAuditOptions {
            user_text: "그녀를 바닥에 누르고 허리를 깊숙이 밀어넣어 거칠게 움직이기 시작했다.",
            ..rp_opts
        };
        let ok_stim = "거친 허리 움직임이 몰아치자 숨이 뒤집혔다.\n\n\"그만… 하읏, 하지 마요…!\"";
        let r_stim = audit_draft_with_deterministic_guards(ok_stim, &stim_opts);
        assert!(
            !r_stim
                .issues
                .iter()
                .any(|i| i.code == "resistance_erotic_moan_mismatch"),
            "unexpected flag during active penetration/stimulation: {:?}",
            r_stim.issues
        );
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
                is_novel_mode: false,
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
                    is_novel_mode: false,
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
                is_novel_mode: false,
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
                is_novel_mode: false,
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
            is_novel_mode: false,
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
            is_novel_mode: false,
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
            Some(true),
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
            is_novel_mode: false,
            intimate_asset_mode: false,
            registered_assets: None,
        };
        let novel_opts = DeterministicAuditOptions {
            is_rp_mode: false,
            is_novel_mode: true,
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
        assert!(draft_msgs[0]
            .content
            .contains("Render pivotal screams, shouts, protests, and urgent calls by an unobstructed speaker directly inside quotation marks"));
        assert!(draft_msgs[0]
            .content
            .contains("DIALOGUE REFERENT, TARGET & PREMISE LOGIC"));
        assert!(draft_msgs[0]
            .content
            .contains("explicitly anchor WHOSE body part acts on WHOM"));
        assert!(draft_msgs[0]
            .content
            .contains("override neutral or calm baseline mood metadata"));
        assert!(!draft_msgs[0].content.contains("푸딩의 손"));
        assert!(!draft_msgs[0].content.contains("씨발"));
        assert!(!draft_msgs[0].content.contains("10:49"));

        let polished = append_two_pass_polish_directive(
            &[],
            "봄이가 눈을 떴다.",
            "",
            None,
            Some(true),
            true,
            Some(true),
        );
        let polish_sys = &polished.last().expect("polish").content;
        assert!(polish_sys.contains("rapid-fire ping-pong dialogue chains"));
        assert!(polish_sys.contains("summarized a pivotal scream, protest, outcry, or call for help only in indirect narration"));
        assert!(polish_sys.contains("adjacent physical-verb recycling"));
        assert!(polish_sys.contains("literal-negation metaphors"));
        assert!(!polish_sys.contains("씨발"));
        assert!(!polish_sys.contains("10:49"));
        assert!(polish_sys.contains("strip eerily calm, overly articulate lecturing"));
        assert!(polish_sys
            .contains("explicitly anchor whose body part acts on whom in close physical contact"));
        assert!(polish_sys.contains("premise-to-conclusion logic"));
        assert!(polish_sys.contains("never drop a subject or splice idioms"));
        assert!(polish_sys.contains("Strip every unauthored {{user}} word"));

        // 6) Novel mode Pass 1 & Pass 2 directives suppress RP agency locks and preserve active protagonist
        let novel_draft_msgs = build_two_pass_draft_messages(&TwoPassDraftInput {
            built_messages: &[],
            history_messages: &[],
            user_text: "괜찮아?",
            terminal_tail: "",
            char_name: "한봄이",
            persona_name: "푸딩",
            is_rp_mode: Some(false),
            intimate_asset_mode: false,
            expect_status_data: Some(true),
        });
        assert!(novel_draft_msgs[0]
            .content
            .contains("NOVEL MODE (ACTIVE FULL-CAST FICTION)"));
        assert!(!novel_draft_msgs[0]
            .content
            .contains("In RP mode, never fabricate"));

        let novel_polished = append_two_pass_polish_directive(
            &[],
            "푸딩이 문을 열고 들어섰다.",
            "",
            None,
            Some(true),
            true,
            Some(false),
        );
        let novel_polish_sys = &novel_polished.last().expect("polish").content;
        assert!(novel_polish_sys.contains("In Novel Mode, preserve and polish"));
        assert!(!novel_polish_sys.contains("strip every unauthored {{user}} word"));
        assert!(!novel_polish_sys.contains("Strip every unauthored {{user}} word"));

        // 7) Reroll mode (user_text empty, history ends with user) places [TERMINAL SCENE TAIL] BEFORE trailing user
        let reroll_hist = vec![
            ChatHistoryMessage {
                role: "char".into(),
                raw: Some("이전 마트 대화".into()),
                ..Default::default()
            },
            ChatHistoryMessage {
                role: "user".into(),
                raw: Some("\"저는 세령 씨가 골라주는 과자요.\"".into()),
                ..Default::default()
            },
        ];
        let reroll_draft = build_two_pass_draft_messages(&TwoPassDraftInput {
            built_messages: &[],
            history_messages: &reroll_hist,
            user_text: "",
            terminal_tail: "이전 마트 대화",
            char_name: "세령, 휴학 중",
            persona_name: "푸딩",
            is_rp_mode: Some(false),
            intimate_asset_mode: false,
            expect_status_data: Some(true),
        });
        let tail_pos = reroll_draft
            .iter()
            .position(|m| m.role == "system" && m.content.contains("[TERMINAL SCENE TAIL"))
            .expect("terminal tail present");
        let user_pos = reroll_draft
            .iter()
            .rposition(|m| m.role == "user" && m.content.contains("골라주는 과자요"))
            .expect("trailing user present");
        assert!(
            tail_pos < user_pos && user_pos == reroll_draft.len() - 1,
            "reroll draft must put terminal tail before trailing user message"
        );
    }

    #[test]
    fn reconcile_leave_hayaku_footer_omits_statusdata_when_lib_backend_disables_leave_hud() {
        use crate::builder::{build_direct_prompt_messages, LEAVE_PRESET_ID};
        use crate::types::{CharContext, DirectPromptInput, PromptSnapshot};
        use risumote_core::risup::decode_risup_preset;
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

    #[test]
    fn isolates_araya_scene_entities_for_new_npc_while_primary_char_is_off_scene() {
        let archive_raw = "<ARAYA_MEMORY role=\"archive\">\n[MEMORY RULES]\n- Archive rules.\n[STORY ARCS]\n[EP7 · T81~T96]\n봄이가 24시간 카페 화장실에서 푸딩과 함께 있었다.\n</ARAYA_MEMORY>";
        let live_raw = "<ARAYA_MEMORY role=\"live\">\n[AXIS SUMMARY]\n[E]\n- [T52 · 4일차 13:15 · 47턴 전] 문가의 어린 남자 | 마지막까지 방 안쪽을 보다가 불려 나감\n- [T52 · 4일차 13:15 · 47턴 전] 가방을 든 남자 | 나이 든 남자를 뒤따라 방을 나감\n- [T93 · 04-16 10:31 · 같은 날 1시간 전] 푸딩.관계 | 봄이에게 사과함 ↳ 이후 갱신(T98): 푸딩.Relationship | 봄이와 13시 이후 재회 약속을 맺음\n[W]\n- [T52 · 4일차 13:15 · 47턴 전] 방문은 닫혔으나 잠기는 소리는 없었음\n- [T84 · 04-16 09:36 · 같은 날 2시간 전] 24시간 카페 1층 화장실 | 안쪽에서 잠근 문 밖에서 손잡이가 한 번 돌아갔다 멈춤\n[N]\n- [T52 · 4일차 13:15 · 47턴 전] 승현이 다른 손으로 봄이의 보지를 애무함\n- [T52 · 4일차 13:15 · 47턴 전] 승현이 다른 사람들을 물리고 혼자만 하겠다고 했고 남자들이 이를 받아줌 (→ T61 완료)\n[P]\n- [T90 · 04-16 10:00] 답을 기다리는 중\n\n[PAST EPISODES]\n[T54 · 4일차 13:35 · 45턴 전 · 완료됨(T61)]\nU: 승현은 입에서 자지를 빼내고 그녀의 보지에 삽입하며 동시에 키스했다.\nA: 봄이가 무릎을 꿇은 채 고개를 돌렸다.\n\n[OPEN HOOKS]\n- [T65 · 04-16 07:15 · 같은 날 4시간 전] 봄이 납치 | 112 신고 및 봄이 구출 필요\n- [T67 · 04-16 07:30 · 같은 날 4시간 전] 검은 승용차 | 봄이가 4월 16일 오후 골목 입구에 나타날 검은 승용차를 피하거나 대응해야 함\n\n[ACTIVE CAST]\n- 남자손님 (남자 손님): 위치: 화장실 안 [T99]\n- 서연: 얼굴: 남자 손님을 보자 목덜미부터 얼굴이 붉어짐 [T99]\n- 푸딩: Relationship: 봄이와 13시 이후 재회 약속을 맺음 [T98]\n\n[ACTIVE SCENE]\nNOW: T99 · 04-16 11:41 | LOC: 카페 복도 안쪽 화장실(안에서 잠금) | CAST: 남자 손님(그), 서연 | DAY: 금 (작중 요일 고정)\nLATEST: 남자 손님이 점원 서연을 화장실로 데려가 문을 잠그고 입을 맞췄다.\n</ARAYA_MEMORY>";

        let msgs = vec![
            PromptMessage::new("system", "[USER PERSONA — 푸딩]\n- Name: 푸딩"),
            PromptMessage::new(
                "system",
                "[CHARACTER LORE — 한봄이]\n- Name: Han Bomi (한봄이)\n- Speech: 씨발, 반말",
            ),
            PromptMessage::new("user", "카페로 다시 돌아갔다."),
            PromptMessage::new(
                "assistant",
                "서연의 손이 손잡이 위에서 멈췄다.\n\n<statusdata>\n📖 Leave HUD · 2025.04.16\n• 현장: 푸딩 | 서연\n• 장면 밖: 한봄이 — 이동 중\n</statusdata>",
            ),
            PromptMessage::new("system", archive_raw),
            PromptMessage::new("system", live_raw),
            PromptMessage::new(
                "user",
                "“다른 알바가 할 거에요.” 그렇게 말하며 한 손으로 서연의 허리를 감싸며 서연에게 키스했다.",
            ),
        ];

        let pruned = prune_stale_araya_pending_hooks(&msgs);
        let isolated = isolate_araya_scene_entities(&pruned);

        // 1) Archive block must stay byte-identical for automatic prefix caching
        assert_eq!(isolated[4].content, archive_raw);

        // 2) Live block drops off-scene 봄이 sex recall & completed dream items, keeps standing promise & bathroom world fact
        let live_out = &isolated[5].content;
        assert!(live_out.starts_with("<ARAYA_MEMORY role=\"live\">"));
        assert!(
            !live_out.contains("답을 기다리는 중"),
            "stale [P] hook pruned"
        );
        assert!(!live_out.contains("승현이 다른 손으로 봄이의 보지를 애무함"));
        assert!(!live_out.contains("문가의 어린 남자"));
        assert!(!live_out.contains("[PAST EPISODES]"));
        assert!(live_out.contains("봄이와 13시 이후 재회 약속을 맺음"));
        assert!(live_out.contains("24시간 카페 1층 화장실"));
        assert!(live_out
            .contains("[OPEN HOOKS — 오프씬 인물(한봄이) 관련 장기 훅 · 현재 현장(서연)과 무관]"));
        assert!(live_out.contains("[SCENE CAST & ENTITY ISOLATION]"));
        assert!(live_out.contains("푸딩(ARAYA 표기 `남자 손님(그)`"));
        assert!(live_out.contains("부재(오프씬): 한봄이"));
        assert!(live_out.contains("서연은(는) 한봄이와(과) 전혀 다른 독립 인물임"));

        // 3) Co-present scene (both 봄이 and 서연 in CAST) keeps 봄이 episodes and emits multi-character separation
        let co_live = live_raw.replace("CAST: 남자 손님(그), 서연", "CAST: 푸딩, 봄이, 서연");
        let mut co_msgs = msgs.clone();
        co_msgs[5].content = co_live;
        let co_isolated = isolate_araya_scene_entities(&co_msgs);
        assert!(co_isolated[5].content.contains("[PAST EPISODES]"));
        assert!(co_isolated[5]
            .content
            .contains("다중 인물 분리: 서연은(는) 한봄이와(과) 별개인 독립 인물임"));

        // 4) Normal 1-on-1 scene (only 푸딩 and 봄이) leaves live memory untouched
        let solo_live = live_raw.replace("CAST: 남자 손님(그), 서연", "CAST: 푸딩, 봄이");
        let mut solo_msgs = msgs.clone();
        solo_msgs[5].content = solo_live.clone();
        let solo_isolated = isolate_araya_scene_entities(&solo_msgs);
        assert_eq!(solo_isolated[5].content, solo_live);

        // 5) Native ARAYA v0.4+ [CHARACTER ISOLATION] block skips redundant RisuMote isolation append
        let native_live = "<ARAYA_MEMORY role=\"live\">\n[ACTIVE SCENE]\nNOW: T100 | LOC: 24시 카페 화장실 | CAST: 푸딩(현장 호칭: 남자 손님), 서연\n\n[CHARACTER ISOLATION]\n- 오프씬 격리: 메인 캐릭터(한봄이)는 현재 현장에 부재함.\n</ARAYA_MEMORY>";
        let mut native_msgs = msgs.clone();
        native_msgs[5].content = native_live.to_string();
        let native_isolated = isolate_araya_scene_entities(&native_msgs);
        assert_eq!(native_isolated[5].content, native_live);
        assert!(!native_isolated[5]
            .content
            .contains("[SCENE CAST & ENTITY ISOLATION]"));

        // 6) Legacy ARAYA block (without [CHARACTER ISOLATION]) recognizes subtitle card name ("세령, 휴학 중") via base/declared aliases
        let legacy_subtitle_araya = "<ARAYA_MEMORY role=\"live\">\n[ACTIVE CAST]\n- 세령: 검은 코트 [T11]\n- 푸딩: 마트로 걸어가는 중 [T11]\n\n[ACTIVE SCENE]\nNOW: T11 | LOC: 공덕동 큰길 | CAST: 세령, 푸딩 | DAY: 토\n</ARAYA_MEMORY>";
        let subtitle_msgs = vec![
            PromptMessage::new("system", "[USER PERSONA — 푸딩]\n- Name: 푸딩"),
            PromptMessage::new(
                "system",
                "[CHARACTER LORE — 세령, 휴학 중]\n[Character Description]\n이름 Name: 유세령 (Seryeong Yoo)\n나이 Age: 20세",
            ),
            PromptMessage::new("system", legacy_subtitle_araya),
            PromptMessage::new("user", "\"저는 세령 씨가 골라주는 과자요.\""),
        ];
        let subtitle_isolated = isolate_araya_scene_entities(&subtitle_msgs);
        assert_eq!(subtitle_isolated[2].content, legacy_subtitle_araya);
        assert!(!subtitle_isolated[2]
            .content
            .contains("[SCENE CAST & ENTITY ISOLATION]"));
    }

    #[test]
    fn repairs_false_native_araya_isolation_for_subtitle_card_names() {
        // Ledger fixtures (`.risumote-plugin-ledger.json`, plugin `araya`, history ids 592 / 585):
        // ARAYA <= v0.4.0 compared the full card title "세령, 휴학 중" against `CAST: 세령, ...`
        // and told the model to strip {{char}}'s own voice from the on-scene 세령.
        const FALSE_ISO: &str = "\n\n[CHARACTER ISOLATION]\n- 오프씬 격리: 메인 캐릭터(세령, 휴학 중)는 현재 현장에 부재함. 현장 인물(세령)은 세령, 휴학 중와 완전히 별개인 독립 인격체임.\n- 페르소나·어조 잠금: 세령, 휴학 중의 말투(반말·욕설)·신체 버릇·기억·전용 에셋을 세령에게 절대 전이하지 말고(존댓말 인물은 존댓말 유지), 세령, 휴학 중 전용 상태창에는 세령의 현장 상태·시간을 섞지 말 것.";
        let ledger_592 = "<ARAYA_MEMORY role=\"live\">\n[ACTIVE CAST]\n- 세령: 외모: 검은 코트(무릎 아래 길이), 밝은 색 니트, 풀어 빗질한 머리, 옅은 아이라인 화장, 은은한 [T11] · 착용: 목도리와 낮은 굽 구두를 착용했고 장갑은 없음 [T11]\n- 푸딩: 행동: 세령과 함께 공덕동 큰길을 마트로 걸어가는 중 [T11] · 푸딩.외출 = 마트에 가려고 외출복 차림으로 문을 나옴 [T10]\n\n[ACTIVE SCENE]\nNOW: T11 · 2026-11-07 20:57 | LOC: 공덕동 큰길 | CAST: 세령, 푸딩 | DAY: 토\nLATEST: 푸딩 -> 세령: 약 10분 기다림. 세령 -> 푸딩: 옷과 화장을 새로 하고 나와 함께 마트로 걸어감.\n\n[CHARACTER ISOLATION]\n- 오프씬 격리: 메인 캐릭터(세령, 휴학 중)는 현재 현장에 부재함. 현장 인물(세령)은 세령, 휴학 중와 완전히 별개인 독립 인격체임.\n- 페르소나·어조 잠금: 세령, 휴학 중의 말투(반말·욕설)·신체 버릇·기억·전용 에셋을 세령에게 절대 전이하지 말고(존댓말 인물은 존댓말 유지), 세령, 휴학 중 전용 상태창에는 세령의 현장 상태·시간을 섞지 말 것.\n</ARAYA_MEMORY>";
        let ledger_585 = "<ARAYA_MEMORY role=\"live\">\n[ACTIVE CAST]\n- 세령: state: 푸딩을 배웅한 뒤 설거지하고 탁자를 정리함 [T8] · relationship: 푸딩과 다음에 드라마 4화를 함께 보기로 함 [T8]\n- 푸딩: location: 세령의 집에서 나와 옆집(자기 집)으로 귀가함 [T8] · 취미: 푸딩 만들기 [T7]\n\n[ACTIVE SCENE]\nNOW: T8 · 2026-11-07 20:32 | LOC: 세령의 집 | CAST: 세령 | DAY: 토\nLATEST: 푸딩이 세령의 집에서 과자를 먹으며 대화하고 드라마 3화를 함께 본 뒤, 세령과 다음에 4화를 같이 보기로 하고 옆집으로 돌아갔다. 세령은 푸딩을 배웅하고 문을 닫은 뒤 설거지와 정리를 하며 유혜연과 통화했다.\n\n[CHARACTER ISOLATION]\n- 오프씬 격리: 메인 캐릭터(세령, 휴학 중)는 현재 현장에 부재함. 현장 인물(세령)은 세령, 휴학 중와 완전히 별개인 독립 인격체임.\n- 페르소나·어조 잠금: 세령, 휴학 중의 말투(반말·욕설)·신체 버릇·기억·전용 에셋을 세령에게 절대 전이하지 말고(존댓말 인물은 존댓말 유지), 세령, 휴학 중 전용 상태창에는 세령의 현장 상태·시간을 섞지 말 것.\n</ARAYA_MEMORY>";
        let seryeong_msgs = |araya: &str, user: &str| -> Vec<PromptMessage> {
            vec![
                PromptMessage::new("system", "[USER PERSONA — 푸딩]\n- Name: 푸딩"),
                PromptMessage::new(
                    "system",
                    "[CHARACTER LORE — 세령, 휴학 중]\n[Character Description]\n이름 Name: 유세령 (Seryeong Yoo)\n나이 Age: 20세",
                ),
                PromptMessage::new("system", araya),
                PromptMessage::new("user", user),
            ]
        };

        // 1) 1-on-1 scene (CAST: 세령, 푸딩): false off-scene lock dropped, rest byte-identical
        let out = isolate_araya_scene_entities(&seryeong_msgs(
            ledger_592,
            "\"저는 세령 씨가 골라주는 과자요.\"",
        ));
        assert_eq!(out[2].content, ledger_592.replace(FALSE_ISO, ""));
        assert!(!out[2].content.contains("[CHARACTER ISOLATION]"));
        assert!(!out[2].content.contains("[SCENE CAST & ENTITY ISOLATION]"));
        assert!(!out[2].content.contains("부재함"));

        // 2) {{char}} alone on scene after the persona left (CAST: 세령): also a false lock
        let out = isolate_araya_scene_entities(&seryeong_msgs(ledger_585, "집으로 돌아간다."));
        assert_eq!(out[2].content, ledger_585.replace(FALSE_ISO, ""));

        // 3) {{char}} + genuinely unlisted NPC + persona role label: rewritten, not dropped
        let mixed_head = "<ARAYA_MEMORY role=\"live\">\n[ACTIVE CAST]\n- 세령: 행동: 계산대 앞에서 지훈에게 인사함 [T15]\n- 지훈: 직업: 편의점 야간 알바 [T15]\n\n[ACTIVE SCENE]\nNOW: T15 · 2026-11-07 21:40 | LOC: 편의점 | CAST: 세령, 푸딩(현장 호칭: 남자 손님), 지훈 | DAY: 토\nLATEST: 세령이 편의점 알바 지훈과 인사를 나눴다.";
        let mixed_live = format!(
            "{mixed_head}\n\n[CHARACTER ISOLATION]\n- 오프씬 격리: 메인 캐릭터(세령, 휴학 중)는 현재 현장에 부재함. 현장 인물(세령, 지훈)은 세령, 휴학 중와 완전히 별개인 독립 인격체임. 현장의 '남자 손님'은(는) 푸딩 동일 인물임.\n- 페르소나·어조 잠금: 세령, 휴학 중의 말투(반말·욕설)·신체 버릇·기억·전용 에셋을 세령, 지훈에게 절대 전이하지 말고(존댓말 인물은 존댓말 유지), 세령, 휴학 중 전용 상태창에는 세령, 지훈의 현장 상태·시간을 섞지 말 것.\n</ARAYA_MEMORY>"
        );
        let out =
            isolate_araya_scene_entities(&seryeong_msgs(&mixed_live, "지훈에게 계산을 부탁한다."));
        assert_eq!(
            out[2].content,
            format!(
                "{mixed_head}\n\n[CHARACTER ISOLATION]\n- 다중 인물 분리: 현장의 지훈은(는) 세령 카드 설정 밖의 독립 인물임. 세령의 말투·욕설·신체 반응·기억·전용 에셋을 지훈에게 섞지 말고 각자의 호칭과 어조(존댓말/반말)를 엄격히 분리할 것.\n- 호칭 연속성: 현장의 '남자 손님'은(는) 푸딩 동일 인물임.\n</ARAYA_MEMORY>"
            )
        );

        // 4) Genuine isolation ({{char}} really absent: CAST: 푸딩, 혜연) stays byte-identical
        let genuine_live = "<ARAYA_MEMORY role=\"live\">\n[ACTIVE SCENE]\nNOW: T16 | LOC: 카페 | CAST: 푸딩, 혜연 | DAY: 일\n\n[CHARACTER ISOLATION]\n- 오프씬 격리: 메인 캐릭터(세령, 휴학 중)는 현재 현장에 부재함. 현장 인물(혜연)은 세령, 휴학 중와 완전히 별개인 독립 인격체임.\n- 페르소나·어조 잠금: 세령, 휴학 중의 말투(반말·욕설)·신체 버릇·기억·전용 에셋을 혜연에게 절대 전이하지 말고(존댓말 인물은 존댓말 유지), 세령, 휴학 중 전용 상태창에는 혜연의 현장 상태·시간을 섞지 말 것.\n</ARAYA_MEMORY>";
        let out = isolate_araya_scene_entities(&seryeong_msgs(genuine_live, "혜연에게 인사한다."));
        assert_eq!(out[2].content, genuine_live);

        // 5) Bilingual parenthetical card title ("Han Bomi (한봄이)") resolves to the CAST name
        let bomi_live = "<ARAYA_MEMORY role=\"live\">\n[ACTIVE SCENE]\nNOW: T5 | LOC: 골목 | CAST: 한봄이, 푸딩 | DAY: 금\n\n[CHARACTER ISOLATION]\n- 오프씬 격리: 메인 캐릭터(Han Bomi (한봄이))는 현재 현장에 부재함. 현장 인물(한봄이)은 Han Bomi (한봄이)와 완전히 별개인 독립 인격체임.\n- 페르소나·어조 잠금: Han Bomi (한봄이)의 말투(반말·욕설)·신체 버릇·기억·전용 에셋을 한봄이에게 절대 전이하지 말고(존댓말 인물은 존댓말 유지), Han Bomi (한봄이) 전용 상태창에는 한봄이의 현장 상태·시간을 섞지 말 것.\n</ARAYA_MEMORY>";
        let bomi_msgs = vec![
            PromptMessage::new("system", "[USER PERSONA — 푸딩]\n- Name: 푸딩"),
            PromptMessage::new(
                "system",
                "[CHARACTER LORE — Han Bomi (한봄이)]\n- Speech: 반말",
            ),
            PromptMessage::new("system", bomi_live),
            PromptMessage::new("user", "봄이에게 다가간다."),
        ];
        let out = isolate_araya_scene_entities(&bomi_msgs);
        assert_eq!(
            out[2].content,
            "<ARAYA_MEMORY role=\"live\">\n[ACTIVE SCENE]\nNOW: T5 | LOC: 골목 | CAST: 한봄이, 푸딩 | DAY: 금\n</ARAYA_MEMORY>"
        );

        // 6) English native form: false lock dropped, genuine lock untouched
        let mina_msgs = |araya: &str| -> Vec<PromptMessage> {
            vec![
                PromptMessage::new("system", "[USER PERSONA — Alex]\n- Name: Alex"),
                PromptMessage::new(
                    "system",
                    "[CHARACTER LORE — Mina, Night Shift]\n- Name: Mina",
                ),
                PromptMessage::new("system", araya),
                PromptMessage::new("user", "I order a coffee."),
            ]
        };
        let en_head = "<ARAYA_MEMORY role=\"live\">\n[ACTIVE SCENE]\nNOW: T3 | LOC: Diner | CAST: Mina, Alex | DAY: Sat";
        let en_false = format!(
            "{en_head}\n\n[CHARACTER ISOLATION]\n- Off-scene lock: Mina, Night Shift is NOT in the active scene. Mina is an independent character.\n- Never transfer Mina, Night Shift's speech register, profanity, physical tells, memories, or assets onto Mina, and keep Mina's scene state out of Mina, Night Shift's status block.\n</ARAYA_MEMORY>"
        );
        let out = isolate_araya_scene_entities(&mina_msgs(&en_false));
        assert_eq!(out[2].content, format!("{en_head}\n</ARAYA_MEMORY>"));
        let en_genuine = "<ARAYA_MEMORY role=\"live\">\n[ACTIVE SCENE]\nNOW: T4 | LOC: Diner | CAST: Alex, Jordan | DAY: Sat\n\n[CHARACTER ISOLATION]\n- Off-scene lock: Mina, Night Shift is NOT in the active scene. Jordan is an independent character.\n- Never transfer Mina, Night Shift's speech register, profanity, physical tells, memories, or assets onto Jordan, and keep Jordan's scene state out of Mina, Night Shift's status block.\n</ARAYA_MEMORY>";
        let out = isolate_araya_scene_entities(&mina_msgs(en_genuine));
        assert_eq!(out[2].content, en_genuine);

        // 7) Live router path (OpenAI JSON, post-plugin) applies the same repair
        let raw: Vec<Value> = seryeong_msgs(ledger_592, "\"저는 세령 씨가 골라주는 과자요.\"")
            .into_iter()
            .map(|m| serde_json::json!({ "role": m.role, "content": m.content }))
            .collect();
        let sanitized = sanitize_araya_openai_messages(&raw);
        assert_eq!(
            sanitized[2].get("content").and_then(Value::as_str),
            Some(ledger_592.replace(FALSE_ISO, "").as_str())
        );
    }

    #[test]
    fn reconcile_leave_infers_arbitrary_inline_tags_by_role_not_tag_name() {
        let msgs = vec![
            PromptMessage::new(
                "system",
                "[Character Visuals]\nInside the story, right after a paragraph where Aurora reacts, put <aurora_canvas outfit=\"KEY\" mood=\"KEY\"/> on its own line.\n\n[Character Ledger]\nAt the very end of every reply, after all story text, write <aurora_ledger time=\"HH:MM\"/>.",
            ),
            PromptMessage::new(
                "assistant",
                "“반가워요.”\n\n<statusdata>\n📖 Leave HUD · 2026.11.05\n• 억결: 호기심\n</statusdata>\n\n<aurora_canvas outfit=\"coat\" mood=\"warm\"/>\n<aurora_ledger time=\"22:10\"/>",
            ),
            PromptMessage::new("user", "안녕하세요."),
            PromptMessage::new(
                "system",
                "[LEAVE FINAL EXECUTION CHECK — COMMITMENT LOCK, PIPELINE & SEED]\n- STEP 1 — IN-WORLD PROSE FIRST: Start directly; place `<img=\"...\">` naturally between paragraphs.\n- STEP 2 — LEAVE HUD:\n<statusdata>\n</statusdata>\n- STEP 3 — CHARACTER-CARD STATUS LINE: emit after Step 2.",
            ),
        ];

        let inferred = infer_inline_story_tag_names_from_prompt(&msgs);
        assert!(inferred.contains("aurora_canvas"));
        assert!(!inferred.contains("aurora_ledger"));

        let out = reconcile_leave_hayaku_footer_contract(&msgs);
        let hist_asst = &out[1].content;
        let canvas_pos = hist_asst
            .find("<aurora_canvas")
            .expect("inline tag present");
        let hud_pos = hist_asst.find("<statusdata>").expect("statusdata present");
        let ledger_pos = hist_asst
            .find("<aurora_ledger")
            .expect("footer tag present");
        assert!(
            canvas_pos < hud_pos && hud_pos < ledger_pos,
            "inline directive hoisted above HUD while footer directive stays below HUD: {hist_asst}"
        );
        let final_lock = &out[3].content;
        assert!(final_lock.contains("INLINE VISUAL BEAT PLACEMENT LOCK"));
        assert!(final_lock.contains("`<aurora_canvas ...>`"));
        assert!(!final_lock.contains("aurora_ledger"));
    }

    #[test]
    fn strips_leading_dialogue_shadow_preserving_thinking_and_ooc() {
        let user_msg = "오늘 저녁에 같이 도서관 갈래?";

        // 1) Prefixed + smart-quoted shadow echo
        let shadowed = "사용자: “오늘 저녁에 같이 도서관 갈래?”\n\n서연이 책갈피를 만지작거리며 고개를 끄덕였다.";
        let res = strip_leading_dialogue_shadow(shadowed, user_msg);
        assert!(res.removed_lines >= 1 && res.removed_chars > 0);
        assert_eq!(res.text, "서연이 책갈피를 만지작거리며 고개를 끄덕였다.");

        // 2) Preserves leading closed <thinking> block while removing shadow immediately after it
        let with_thinking =
            "<thinking>\n- SHADOW PLAN: 수락\n</thinking>\n\"오늘 저녁에 같이 도서관 갈래?\"\n서연이 작게 미소 지었다.";
        let res_th = strip_leading_dialogue_shadow(with_thinking, user_msg);
        assert!(res_th.removed_lines >= 1);
        assert_eq!(
            res_th.text,
            "<thinking>\n- SHADOW PLAN: 수락\n</thinking>\n서연이 작게 미소 지었다."
        );

        // 3) Non-matching opening and <ooc> replies remain untouched
        let normal = "“도서관이요? 좋아요.”\n서연이 가방을 챙겼다.";
        let res_norm = strip_leading_dialogue_shadow(normal, user_msg);
        assert_eq!(res_norm.removed_lines, 0);
        assert_eq!(res_norm.text, normal);

        let ooc = "<ooc>오늘 저녁에 같이 도서관 갈래?\n네, 기록을 확인했습니다.</ooc>";
        assert_eq!(strip_leading_dialogue_shadow(ooc, user_msg).text, ooc);
    }

    #[test]
    fn normalizes_counter_spacing_without_false_positives_or_tag_mutation() {
        let raw = concat!(
            "<thinking>1 번째 점검</thinking>\n",
            "1 번째 문이 열리고 3 분 뒤에 2 명이 들어왔다. 11 시 정각, 5 회차 모임의 제 3 장에서 (제 1 막) 이야기가 시작됐다.\n",
            "어제 3 장의 서류와 1 분야, 2 개인실, 3 회의실, 1 시선은 건드리지 않는다.\n",
            "<img cmd=\"scene_1 개.png\">\n",
            "<!-- ARAYA_PKT {\"note\":\"1 번째\"} -->"
        );
        let out = normalize_after_request_counter_spacing(raw);
        assert!(out.contains("<thinking>1 번째 점검</thinking>"));
        assert!(out.contains(
            "1번째 문이 열리고 3분 뒤에 2명이 들어왔다. 11시 정각, 5회차 모임의 제3장에서 (제1막) 이야기가 시작됐다."
        ));
        assert!(out
            .contains("어제 3 장의 서류와 1 분야, 2 개인실, 3 회의실, 1 시선은 건드리지 않는다."));
        assert!(out.contains("<img cmd=\"scene_1 개.png\">"));
        assert!(out.contains("<!-- ARAYA_PKT {\"note\":\"1 번째\"} -->"));
    }

    #[test]
    fn strips_visible_reasoning_leaks_and_detects_meta_planning() {
        // 1) Bare header + English planning leak before # Response
        let leaked_anchor = "Chain of Thought:\nThe user wants me to continue the library scene.\nKey requirements:\n- Keep register polite\n# Response\n서연이 조용히 책장을 넘겼다.";
        assert_eq!(
            strip_visible_reasoning_leak(leaked_anchor),
            "서연이 조용히 책장을 넘겼다."
        );

        // 2) Orphan closing </thinking> without opening tag
        let orphan_close =
            "1. SHADOW PLAN: accept invitation\n2. CHARACTER: polite\n</thinking>\n“같이 가요.” 서연이 자리에서 일어섰다.";
        assert_eq!(
            strip_visible_reasoning_leak(orphan_close),
            "“같이 가요.” 서연이 자리에서 일어섰다."
        );

        // 3) Valid closed <thinking> block is preserved and NOT flagged as meta-planning response
        let valid_cot = "<thinking>\nThe user wants me to reply.\nCurrent state: calm\nI need to:\n- smile\n- answer\n</thinking>\n서연이 창밖을 보며 대답했다.";
        assert_eq!(strip_visible_reasoning_leak(valid_cot), valid_cot);
        assert!(!is_narrative_meta_planning_response(valid_cot));

        // 4) Pure leaked meta-planning output is detected and flagged by deterministic draft audit
        let pure_meta = "Current state: library evening.\nI need to:\n- Maintain polite speech\n- Advance one beat\n- Avoid rushing the arc\nLet me plan: since the user input asks a question, I should proceed carefully and keep continuity intact for the next scene beat.";
        assert!(is_narrative_meta_planning_response(pure_meta));
        let audit = audit_draft_with_deterministic_guards(
            pure_meta,
            &DeterministicAuditOptions {
                prev_assistant_text: "",
                user_text: "어떻게 할래?",
                persona_name: "민수",
                is_rp_mode: true,
                is_novel_mode: false,
                intimate_asset_mode: false,
                registered_assets: None,
            },
        );
        assert!(
            audit.issues.iter().any(|i| i.code == "meta_planning_leak"),
            "expected meta_planning_leak in {:?}",
            audit.issues
        );
    }

    #[test]
    fn builds_pattern_guard_above_threshold_after_cache_points_and_keeps_leave_lang_purity() {
        use crate::builder::{build_direct_prompt_messages, LEAVE_PRESET_ID};
        use crate::types::{CharContext, DirectPromptInput, PromptSnapshot};
        use risumote_core::risup::decode_risup_preset;
        use std::path::PathBuf;

        // 1) Clean varied history stays below threshold (score < 4)
        let clean_hist = vec![
            ChatHistoryMessage {
                index: Some(0),
                role: "char".into(),
                raw: Some(
                    "창밖으로 빗소리가 잔잔하게 번져 나갔다. 서연은 찻잔을 내려놓았다.".into(),
                ),
                ..Default::default()
            },
            ChatHistoryMessage {
                index: Some(1),
                role: "char".into(),
                raw: Some("복도 끝에서 발소리가 들려오자 그녀가 문고리를 잡았다.".into()),
                ..Default::default()
            },
        ];
        let clean_pg = build_pattern_guard_from_history(&clean_hist);
        assert!(clean_pg.score < 4 && clean_pg.prompt.is_empty());

        // 2) Repetitive opening + reused sentence + tight reaction loop triggers Pattern Guard (score >= 6)
        let rep_hist = vec![
            ChatHistoryMessage {
                index: Some(0),
                role: "char".into(),
                raw: Some("서연은 차가운 창가에 기대어 조용히 시선을 내리깔았다. 그녀의 가느다란 손끝이 찻잔 테두리를 따라 흔들렸다.".into()),
                ..Default::default()
            },
            ChatHistoryMessage {
                index: Some(1),
                role: "user".into(),
                raw: Some("무슨 생각해?".into()),
                ..Default::default()
            },
            ChatHistoryMessage {
                index: Some(2),
                role: "char".into(),
                raw: Some("서연은 차가운 창가에 기대어 조용히 시선을 내리깔았다. 그녀의 가느다란 손끝이 찻잔 테두리를 따라 흔들렸다. 낮은 숨이 입술 사이로 새어 나왔다.".into()),
                ..Default::default()
            },
        ];
        let pg = build_pattern_guard_from_history(&rep_hist);
        assert!(pg.score >= 5, "score={}", pg.score);
        assert!(pg.prompt.contains("[Pattern Guard]"));
        assert!(pg
            .flagged_cliches
            .contains(&"same opening cadence".to_string()));
        assert!(pg
            .flagged_cliches
            .contains(&"reused sentence pattern".to_string()));
        assert!(pg
            .flagged_cliches
            .contains(&"tight reaction loop".to_string()));
        assert!(!pg.banned_phrases.is_empty());

        // 3) Leave preset places [Pattern Guard] strictly AFTER all _cachePoint blocks and keeps 0 Hangul in EN/JP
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
                desc: "Quiet archivist.".into(),
                persona_name: "Minho".into(),
                persona_prompt: "Visitor.".into(),
                ..Default::default()
            }),
            ..Default::default()
        };

        let built = build_direct_prompt_messages(&DirectPromptInput {
            preset: Some(&preset),
            snap: Some(&snap),
            history_messages: &rep_hist,
            user_text: "대답해 줘.",
            staged_user_chat_id: "u2",
            model_name: "claude-3-7-sonnet",
            ..Default::default()
        });
        let last_cache_idx = built
            .iter()
            .rposition(|m| m.cache_point == Some(true))
            .expect("Leave has cache points");
        let pg_idx = built
            .iter()
            .position(|m| m.content.contains("[Pattern Guard]"))
            .expect("[Pattern Guard] injected");
        assert!(
            pg_idx > last_cache_idx,
            "[Pattern Guard] at {pg_idx} must appear after last cachePoint at {last_cache_idx}"
        );

        let hangul_re = Regex::new(r"[가-힣]").expect("re");
        for lang_code in ["1", "2"] {
            let mut remote = BTreeMap::new();
            remote.insert("toggle_output_lang".to_string(), lang_code.to_string());
            let lang_msgs = build_direct_prompt_messages(&DirectPromptInput {
                preset: Some(&preset),
                snap: Some(&snap),
                history_messages: &clean_hist[..0],
                user_text: "Hello.",
                staged_user_chat_id: "u3",
                remote_toggle_values: Some(&remote),
                model_name: "gpt-4o",
                ..Default::default()
            });
            for m in &lang_msgs {
                assert!(
                    hangul_re.find(&m.content).is_none(),
                    "Hangul leaked into output_lang={lang_code} message: {}",
                    m.content
                );
            }
        }
    }

    #[test]
    fn normalizes_korean_entity_batchim_particles_and_preserves_protected_blocks() {
        let raw = "<thinking>서윤가 먼저 말할까</thinking>\n서윤가 조용히 고개를 돌렸다. 서윤는 대답 대신 서윤를 부르던 보미은 바라보며 \"서윤야, 보미아!\"라고 불렀다. 서윤가는 길과 보미이고는 그대로 둔다.\n<statusdata>\n📖 Leave HUD\n• 현장: 서윤가 (원본 보존)\n</statusdata>";
        let fixed = normalize_korean_entity_particles(raw, &["서윤", "보미"]);
        assert!(fixed.starts_with("<thinking>서윤가 먼저 말할까</thinking>\n"));
        assert!(fixed.contains("서윤이 조용히 고개를 돌렸다."));
        assert!(fixed.contains("서윤은 대답 대신 서윤을 부르던 보미는 바라보며"));
        assert!(fixed.contains("\"서윤아, 보미야!\""));
        assert!(fixed.contains("서윤가는 길과 보미이고는 그대로 둔다."));
        assert!(fixed.contains("• 현장: 서윤가 (원본 보존)"));

        // Subtitle card names ("세령, 휴학 중") also normalize base-name particles ("세령가" -> "세령이")
        let sub_fixed =
            normalize_korean_entity_particles("세령가 웃으며 세령를 바라봤다.", &["세령, 휴학 중"]);
        assert_eq!(sub_fixed, "세령이 웃으며 세령을 바라봤다.");
    }

    #[test]
    fn repairs_korean_narrative_spacing_without_splitting_protected_terms_or_ellipses() {
        let raw = "그녀는 문을 닫았다.그는 멈추지않았다. 하지만그녀가 돌아보았고그는 대답하지못했다. \"...뭐라고?\" 마법사그가 서 있었다.";
        let repaired = repair_korean_narrative_spacing(raw, &["마법사그"]);
        assert!(repaired.contains("문을 닫았다. 그는 멈추지 않았다."));
        assert!(repaired.contains("하지만 그녀가 돌아보았고 그는 대답하지 못했다."));
        assert!(repaired.contains("\"...뭐라고?\""));
        // Protected term `마법사그` is never split
        assert!(repaired.contains("마법사그가 서 있었다."));
    }

    #[test]
    fn detects_narrator_diagnostic_formula_and_ignores_spoken_dialogue() {
        let in_dialogue =
            "그는 잔을 내려놓으며 \"그건 네 방어기제였다고 말하겠지.\"라고 중얼거렸다.";
        assert!(detect_narrator_diagnostic_formula(in_dialogue).is_none());

        let in_narration = "서윤은 눈을 피했다. 그건 상처를 숨기려는 그녀만의 방어기제였다. 서윤의 언어에서 침묵은 거절과 같은 뜻이었다.";
        let issue = detect_narrator_diagnostic_formula(in_narration)
            .expect("should flag narrator diagnostic psycho-translation formula");
        assert_eq!(issue.code, "diagnostic_formula_leak");
    }

    #[test]
    fn audits_unrevealed_secret_markup_and_respects_reveal_tags() {
        let lore_secret =
            "캐릭터 배경: [[비밀 id=diary_box]]침대 밑 철제 상자 속 분홍색 일기장[[/비밀]]";
        let leaked_draft =
            "방 안을 둘러보던 민수는 침대 밑 철제 상자 속 분홍색 일기장이 있다는 걸 떠올렸다.";
        let leak_issue = audit_draft_secret_knowledge_leaks(
            leaked_draft,
            &[lore_secret],
            "방 안을 둘러본다.",
            "민수",
        )
        .expect("unrevealed [[비밀]] leak should be flagged");
        assert_eq!(leak_issue.code, "secret_knowledge_leak");

        // Negative-space rendering does not leak the secret tokens
        let neg_space_draft =
            "침대 아래쪽 그림자진 틈새에 손길이 닿지 않은 묵직한 빈자리만 어렴풋이 남아 있었다.";
        assert!(audit_draft_secret_knowledge_leaks(
            neg_space_draft,
            &[lore_secret],
            "방 안을 둘러본다.",
            "민수",
        )
        .is_none());

        // Unlocked via [[공개 diary_box]] -> no longer flagged
        let unlocked_history = "서윤이 직접 상자를 꺼내 보여주었다. [[공개 diary_box]]";
        assert!(audit_draft_secret_knowledge_leaks(
            leaked_draft,
            &[lore_secret, unlocked_history],
            "일기장을 본다.",
            "민수",
        )
        .is_none());

        // Raw markup echoed by model is stripped cleanly from visible output
        let echoed = "서윤은 서랍을 잠갔다. [[비밀 id=k]]예비 열쇠[[/비밀]] [[공개 k]]";
        let sanitized = sanitize_assistant_output_with_entities(echoed, "지켜본다.", &["서윤"]);
        assert_eq!(sanitized.trim(), "서윤은 서랍을 잠갔다.");
    }

    #[test]
    fn two_pass_respects_nsfw_off_polish_off_and_prose_tone_priority() {
        // 1) SFW scene (nsfw_mode=0) omits sexual arousal/adversarial directives in Pass 1 & Pass 2
        let sfw_context = vec![
            PromptMessage::new("system", "[LEAVE ENGINE — OUTPUT CONTRACT & BASE QUALITY FLOOR]"),
            PromptMessage::new("system", "[GENRE LENS — Literary & Everyday Attentiveness]\n- Everyday weight."),
            PromptMessage::new("system", "[LEAVE PROSE TONE — BRISK WEB-NOVEL]\n- Paragraph & Mobile Pacing (Narration): Break paragraphs frequently."),
        ];
        let p1_sfw = build_two_pass_draft_messages(&TwoPassDraftInput {
            built_messages: &sfw_context,
            history_messages: &[],
            user_text: "과자 뭐가 좋을까요?",
            terminal_tail: "",
            char_name: "세령",
            persona_name: "푸딩",
            is_rp_mode: Some(false),
            intimate_asset_mode: false,
            expect_status_data: Some(true),
        });
        let p1_sys = &p1_sfw[0].content;
        assert!(p1_sys.contains("[GENRE LENS — Literary & Everyday Attentiveness]"));
        assert!(p1_sys.contains("[LEAVE PROSE TONE — BRISK WEB-NOVEL]"));
        assert!(p1_sys.contains("Preserve the active Brisk Web-Novel narration tone"));
        assert!(!p1_sys.contains("INDIVIDUAL MALE AROUSAL"));
        assert!(!p1_sys.contains("ADVERSARIAL, GRUDGE & POWER-REVERSAL INTIMACY"));

        let p2_sfw = append_two_pass_polish_directive(
            &sfw_context,
            "세령이 과자를 집어 들었다.",
            "",
            None,
            Some(true),
            true,
            Some(false),
        );
        let p2_sys = &p2_sfw.last().expect("polish").content;
        assert!(p2_sys.contains("Preserve the active Brisk Web-Novel narration tone"));
        assert!(!p2_sys.contains("natural on-page ejaculation"));
        assert!(!p2_sys.contains("dark triumph of conquest"));
        // aide_prose_polish=0 (no [LEAVE AIDE — PROSE POLISH] in sfw_context) omits crutch-adverb cut
        assert!(!p2_sys.contains("cutting crutch intensifier adverbs"));
        assert!(is_leave_prose_polish_disabled(&sfw_context));

        // 2) Original card voice default when prose_tone=0 and aide_prose_polish=1
        let card_default_ctx = vec![
            PromptMessage::new(
                "system",
                "[LEAVE ENGINE — OUTPUT CONTRACT & BASE QUALITY FLOOR]",
            ),
            PromptMessage::new(
                "system",
                "[LEAVE AIDE — PROSE POLISH & SINGLE-SIGNAL RESTRAINT]\n- Polish",
            ),
            PromptMessage::new(
                "system",
                "[LEAVE PROSE TONE — CHARACTER CARD / ORIGINAL VOICE (DEFAULT)]",
            ),
        ];
        let p2_card = append_two_pass_polish_directive(
            &card_default_ctx,
            "세령이 웃었다.",
            "",
            None,
            Some(true),
            true,
            Some(false),
        );
        let p2_card_sys = &p2_card.last().expect("polish").content;
        assert!(p2_card_sys.contains("cutting crutch intensifier adverbs"));
        assert!(p2_card_sys
            .contains("Preserve the active character card and lorebook's own narration style"));
        assert!(!is_leave_prose_polish_disabled(&card_default_ctx));
    }

    #[test]
    fn neutralizes_rp_agency_clauses_and_audits_novel_silent_protagonist() {
        // 1) neutralize_rp_agency_clauses_for_novel_mode strips Seryeong/Puding RP-agency lines while keeping NPC autonomy & world lore
        let narration_lore = concat!(
            "[Narration — third-person omniscient]\n",
            "- Point of view: third-person omniscient. The narrator stands outside the scene.\n",
            "- The author-written first message is the only exception; after it, NEVER invent 푸딩's dialogue, thoughts, feelings, decisions or actions. 푸딩 appears only as far as the user wrote, through what can be seen and through the impression Seryeong forms.\n",
            "- Style: in the manner of contemporary Korean literary fiction."
        );
        let stripped_lore = neutralize_rp_agency_clauses_for_novel_mode(narration_lore, "푸딩");
        assert!(stripped_lore.contains("Point of view: third-person omniscient"));
        assert!(
            stripped_lore.contains("Style: in the manner of contemporary Korean literary fiction.")
        );
        assert!(!stripped_lore.contains("NEVER invent 푸딩's dialogue"));
        assert!(!stripped_lore.contains("only as far as the user wrote"));

        let persona_block = concat!(
            "### RP Notes\n",
            "- Puding is male. Always treat and refer to him as a man.\n",
            "- Do not decide 세령, 휴학 중's feelings, consent, initiative, final choices, or private thoughts.\n",
            "- Do not decide Puding's final actions or private thoughts in a way that removes player agency."
        );
        let stripped_persona = neutralize_rp_agency_clauses_for_novel_mode(persona_block, "푸딩");
        assert!(stripped_persona.contains("Puding is male."));
        assert!(stripped_persona.contains("Do not decide 세령, 휴학 중's feelings, consent"));
        assert!(!stripped_persona.contains("removes player agency"));

        let ko_rp_ban = "세계관 설명입니다.\n- 유저의 대사와 행동을 임의로 작성하지 마세요.\n- 배경은 서울입니다.";
        let stripped_ko = neutralize_rp_agency_clauses_for_novel_mode(ko_rp_ban, "푸딩");
        assert!(stripped_ko.contains("세계관 설명입니다."));
        assert!(stripped_ko.contains("배경은 서울입니다."));
        assert!(!stripped_ko.contains("임의로 작성하지 마세요"));

        // 2) Silent Novel Mode draft (exact failure shape: NPC quotes only, 0 protagonist quotes, 0 name) -> flagged
        let silent_draft = concat!(
            "엘리베이터가 3층에서 멈췄다. 세령은 그 숫자를 올려다본 채로 굳어 있었다. 그가 한 말이 반 박자 늦게 도착한 것처럼, 턱을 조금 당기고 나서야 고개를 돌렸다.\n\n",
            "“언니한테요?”\n\n",
            "장바구니 손잡이를 쥔 손에 힘이 들어갔다. 우유갑이 안에서 한 번 밀렸다.\n\n",
            "“그 말 하면 끝나는 게 아니에요. 우리 언니는 거기서 안 멈춰요.”\n\n",
            "엘리베이터가 1층에 닿는 소리가 났다. 세령은 문이 닫히려는 것을 보고도 발을 들이지 않았다.\n\n",
            "“타요. 이거 금방 닫아요.”"
        );
        let novel_opts = DeterministicAuditOptions {
            prev_assistant_text: "",
            user_text: "“남자랑 나갔다 왔다고 사실대로 말해보는 건 어때요?”",
            persona_name: "푸딩",
            is_rp_mode: false,
            is_novel_mode: true,
            intimate_asset_mode: false,
            registered_assets: None,
        };
        let res_silent = audit_draft_with_deterministic_guards(silent_draft, &novel_opts);
        assert!(
            res_silent
                .issues
                .iter()
                .any(|i| i.code == "novel_silent_protagonist"),
            "expected novel_silent_protagonist, got {:?}",
            res_silent.issues
        );

        // 3) Indirect-speech-only protagonist reply -> still flagged as novel_silent_protagonist
        let indirect_draft = concat!(
            "세령은 장바구니를 내려다보며 고개를 저었다. 가로등 불빛 아래서 입김이 하얗게 피어올랐다.\n\n",
            "“언니한테 그렇게 말하면 하루 종일 물어볼 거예요.”\n\n",
            "푸딩이 짧게 대답했다. 조건은 세령이 먼저 걸었던 거고 자기는 그냥 사실대로 말해보라는 뜻이었다고.\n\n",
            "“그렇다고 진짜 말할 수는 없잖아요.”"
        );
        let res_indirect = audit_draft_with_deterministic_guards(indirect_draft, &novel_opts);
        assert!(
            res_indirect
                .issues
                .iter()
                .any(|i| i.code == "novel_silent_protagonist"),
            "expected novel_silent_protagonist for indirect-speech-only draft, got {:?}",
            res_indirect.issues
        );

        // 4) Proper Novel Mode draft with Puding speaking direct quoted lines -> clean
        let active_novel_draft = concat!(
            "엘리베이터가 3층에서 멈췄다가 내려오기 시작했다. 세령은 장바구니 손잡이를 쥔 채 멈칫했다.\n\n",
            "“언니한테요?”\n\n",
            "푸딩이 한 발 옆으로 비켜 서며 피식 웃었다. “과자 사 왔다고만 하면 아쉽다고 하셨잖아요. 차라리 솔직한 편이 뒷수습하기 편하죠.”\n\n",
            "세령은 눈만 흘기더니 이내 코트 깃을 여몄다. “뒷수습은 제가 하는 거지, 그쪽이 하는 게 아니잖아요.”\n\n",
            "“그럼 내일 저녁 먹고 잠깐 내려오세요. 제가 옆집에서 대기하고 있을게요.” 푸딩이 버튼 옆에 서서 문을 잡아 주었다."
        );
        let res_active = audit_draft_with_deterministic_guards(active_novel_draft, &novel_opts);
        assert!(
            !res_active
                .issues
                .iter()
                .any(|i| i.code == "novel_silent_protagonist"
                    || i.code == "novel_protagonist_pronoun_only"),
            "unexpected Novel silent/pronoun flag on active draft: {:?}",
            res_active.issues
        );

        // 5) Explicit user silence reservation -> must NOT flag novel_silent_protagonist
        let silence_reserved_opts = DeterministicAuditOptions {
            user_text: "아무 말도 하지 않고 조용히 세령의 대답을 기다린다.",
            ..novel_opts
        };
        let res_reserved =
            audit_draft_with_deterministic_guards(silent_draft, &silence_reserved_opts);
        assert!(
            !res_reserved
                .issues
                .iter()
                .any(|i| i.code == "novel_silent_protagonist"),
            "unexpected flag when user explicitly reserved silence: {:?}",
            res_reserved.issues
        );

        // 6) RP Mode -> must NEVER flag novel_silent_protagonist
        let rp_opts = DeterministicAuditOptions {
            is_rp_mode: true,
            is_novel_mode: false,
            ..novel_opts
        };
        let res_rp = audit_draft_with_deterministic_guards(silent_draft, &rp_opts);
        assert!(
            !res_rp
                .issues
                .iter()
                .any(|i| i.code == "novel_silent_protagonist"),
            "RP mode must never flag novel_silent_protagonist: {:?}",
            res_rp.issues
        );

        // 7) Pass 1 & Pass 2 directives in Novel Mode neutralize embedded lore, include recency reminder, and expand persona name
        let built_for_pass = vec![
            PromptMessage::new(
                "system",
                format!("[World / Module Lorebook]\n{narration_lore}"),
            ),
            PromptMessage::new("system", format!("[USER PERSONA — 푸딩]\n{persona_block}")),
        ];
        let draft_msgs = build_two_pass_draft_messages(&TwoPassDraftInput {
            built_messages: &built_for_pass,
            history_messages: &[],
            user_text: "“남자랑 나갔다 왔다고 사실대로 말해보는 건 어때요?”",
            terminal_tail: "층 표시등이 내려오고 있었다.",
            char_name: "세령, 휴학 중",
            persona_name: "푸딩",
            is_rp_mode: Some(false),
            intimate_asset_mode: false,
            expect_status_data: Some(true),
        });
        assert!(!draft_msgs[0]
            .content
            .contains("NEVER invent 푸딩's dialogue"));
        assert!(!draft_msgs[0].content.contains("removes player agency"));
        assert!(draft_msgs[0].content.contains("direct quoted spoken lines"));
        let reminder_pos = draft_msgs
            .iter()
            .position(|m| {
                m.role == "system"
                    && m.content
                        .contains("[NOVEL MODE — ACTIVE FULL-CAST PROTAGONIST REMINDER]")
            })
            .expect("Novel mode recency reminder present");
        let user_pos = draft_msgs
            .iter()
            .rposition(|m| m.role == "user")
            .expect("user message present");
        assert!(reminder_pos < user_pos);

        let polished = append_two_pass_polish_directive(
            &built_for_pass,
            silent_draft,
            "층 표시등이 내려오고 있었다.",
            Some(&res_silent),
            Some(true),
            true,
            Some(false),
        );
        let polish_sys = &polished.last().expect("polish").content;
        assert!(
            polish_sys.contains("In Novel Mode, preserve and polish 푸딩's active spoken dialogue")
        );
        assert!(polish_sys.contains("ACTIVELY REWRITE the scene to weave in at least 2–3 natural direct quoted spoken lines"));
        assert!(!polish_sys.contains("preserve and polish {{user}}'s active spoken dialogue"));
    }

    #[test]
    fn audits_counting_habit_cliche_without_false_positives() {
        let base_opts = DeterministicAuditOptions {
            prev_assistant_text: "",
            user_text: "조용히 창밖을 바라보며 대답을 기다린다.",
            persona_name: "푸딩",
            is_rp_mode: true,
            is_novel_mode: false,
            intimate_asset_mode: false,
            registered_assets: None,
        };

        let positive_cases = [
            "그녀는 벽을 보며 속으로 숫자를 세고 있었다.",
            "긴장할 때마다 초를 세는 버릇이 다시 도졌다.",
            "세희가 의자를 세었다. 그리고 자리에 앉았다.",
            "잠시 조용히 서 있더니 숨을 고른 채.\n\n<statusdata>\n📖 Leave HUD · 2025-05-14 03:50\n• 상태: 세아 — 계단에서 숫자 세는 습관 고착\n</statusdata>",
            "She leaned against the frame, silently counting the seconds.",
            "彼女は静かに秒を数えていた。",
        ];
        for draft in positive_cases {
            let res = audit_draft_with_deterministic_guards(draft, &base_opts);
            assert!(
                res.issues.iter().any(|i| i.code == "counting_habit_cliche"),
                "expected counting_habit_cliche for `{draft}`, got {:?}",
                res.issues
            );
        }

        let negative_cases = [
            "그녀는 숨을 세 번 몰아쉬었다.",
            "푸딩이 손가락 세 개를 펼쳤다.",
            "지갑에서 지폐를 꺼내 세었다.",
        ];
        for draft in negative_cases {
            let res = audit_draft_with_deterministic_guards(draft, &base_opts);
            assert!(
                !res.issues.iter().any(|i| i.code == "counting_habit_cliche"),
                "unexpected counting_habit_cliche false positive for `{draft}`: {:?}",
                res.issues
            );
        }

        let user_counting_opts = DeterministicAuditOptions {
            user_text: "속으로 숫자를 세어 봐",
            ..base_opts
        };
        let res_allowed = audit_draft_with_deterministic_guards(
            "그녀는 벽을 보며 속으로 숫자를 세고 있었다.",
            &user_counting_opts,
        );
        assert!(
            !res_allowed
                .issues
                .iter()
                .any(|i| i.code == "counting_habit_cliche"),
            "user-requested counting must not be flagged: {:?}",
            res_allowed.issues
        );
    }

    #[test]
    fn pattern_guard_flags_counting_habit_carryover() {
        let hist = vec![
            ChatHistoryMessage {
                index: Some(0),
                role: "char".into(),
                raw: Some(
                    "세연은 복도 끝에서 속으로 숫자를 세고 있었다.\n\n<statusdata>\n• 상태: 계단에서 숫자 세는 습관 고착\n</statusdata>"
                        .into(),
                ),
                ..Default::default()
            },
            ChatHistoryMessage {
                index: Some(1),
                role: "user".into(),
                raw: Some("이제 방으로 들어가자.".into()),
                ..Default::default()
            },
            ChatHistoryMessage {
                index: Some(2),
                role: "char".into(),
                raw: Some("의자 수를 세는 얼굴로 문 앞에 서 있었다.".into()),
                ..Default::default()
            },
        ];
        let pg = build_pattern_guard_from_history(&hist);
        assert!(pg.score >= 4, "expected score >= 4, got {}", pg.score);
        assert!(pg.prompt.contains("[Pattern Guard]"));
        assert!(pg
            .flagged_cliches
            .contains(&"repetitive counting-habit cliche".to_string()));
        assert!(pg
            .variation_hint
            .contains("Break any prior-turn counting-habit carryover immediately"));
        assert!(!pg.banned_phrases.is_empty());
    }

    #[test]
    fn two_pass_polish_includes_collocation_sanity_for_ko_and_non_ko() {
        let base = vec![PromptMessage::new("system", "Base system")];

        let ko_msgs = append_two_pass_polish_directive(
            &base,
            "draft body",
            "",
            None,
            Some(true),
            true,
            Some(false),
        );
        let ko_sys = &ko_msgs.last().unwrap().content;
        assert!(ko_sys.contains("semantic and collocation sanity"));
        assert!(ko_sys.contains("motif-blended nonsense"));
        assert!(ko_sys.contains("A가 아니라 B였다"));
        assert!(ko_sys.contains("follow-up banter"));

        let en_msgs = append_two_pass_polish_directive(
            &base,
            "draft body",
            "",
            None,
            Some(true),
            false,
            Some(false),
        );
        let en_sys = &en_msgs.last().unwrap().content;
        assert!(en_sys.contains("semantic and collocation sanity"));
        assert!(en_sys.contains("follow-up banter"));
        let start = en_sys
            .find("Audit both narration and dialogue for semantic and collocation sanity:")
            .unwrap();
        let end = en_sys[start..]
            .find("natural, idiomatic phrasing.")
            .unwrap()
            + start
            + "natural, idiomatic phrasing.".len();
        let collocation_clause = &en_sys[start..end];
        assert!(
            !collocation_clause
                .chars()
                .any(|c| ('\u{AC00}'..='\u{D7A3}').contains(&c)),
            "Non-Korean collocation clause leaked Hangul: {collocation_clause}"
        );
    }

    #[test]
    fn two_pass_enforces_forward_24h_schedule_clock_math() {
        let base = vec![PromptMessage::new("system", "Base system")];

        let p1 = build_two_pass_draft_messages(&TwoPassDraftInput {
            built_messages: &base,
            history_messages: &[],
            user_text: "영화 어때요?",
            terminal_tail: "",
            char_name: "세령",
            persona_name: "푸딩",
            is_rp_mode: Some(false),
            intimate_asset_mode: false,
            expect_status_data: Some(true),
        });
        let p1_sys = &p1[0].content;
        assert!(p1_sys.contains("target(24h) − NOW(24h)"));
        assert!(p1_sys.contains("closing time"));

        let p2 = append_two_pass_polish_directive(
            &base,
            "draft body",
            "",
            None,
            Some(true),
            true,
            Some(false),
        );
        let p2_sys = &p2.last().unwrap().content;
        assert!(p2_sys.contains("target(24h) − NOW(24h)"));
        assert!(p2_sys.contains("closing times"));
    }

    #[test]
    fn audits_rp_possessive_body_part_disengagement_without_npc_false_positives() {
        let bad_possessive = "세령의 눈이 감겼다가 다시 떠졌다. \"떼 주세요.\"\n푸딩의 손이 떨어졌다. 세령은 몸을 일으켜 벽장으로 걸어갔다.";
        let r_bad_poss = audit_draft_with_deterministic_guards(
            bad_possessive,
            &DeterministicAuditOptions {
                prev_assistant_text: "타일 바닥에 누워 있었다.",
                user_text: "그녀의 가슴을 만진다.",
                persona_name: "푸딩",
                is_rp_mode: true,
                is_novel_mode: false,
                intimate_asset_mode: false,
                registered_assets: None,
            },
        );
        assert!(
            r_bad_poss
                .issues
                .iter()
                .any(|i| i.code == "rp_impersonation"),
            "expected rp_impersonation for possessive disengagement, got {:?}",
            r_bad_poss.issues
        );

        let bad_verb = "세령이 숨을 고르자 푸딩이 물러났다. 세령은 벽장 문을 열었다.";
        let r_bad_verb = audit_draft_with_deterministic_guards(
            bad_verb,
            &DeterministicAuditOptions {
                prev_assistant_text: "타일 바닥에 누워 있었다.",
                user_text: "그녀의 가슴을 만진다.",
                persona_name: "푸딩",
                is_rp_mode: true,
                is_novel_mode: false,
                intimate_asset_mode: false,
                registered_assets: None,
            },
        );
        assert!(
            r_bad_verb
                .issues
                .iter()
                .any(|i| i.code == "rp_impersonation"),
            "expected rp_impersonation for disengagement verb, got {:?}",
            r_bad_verb.issues
        );

        // Novel mode allows persona body-part disengagement
        let r_novel = audit_draft_with_deterministic_guards(
            bad_possessive,
            &DeterministicAuditOptions {
                prev_assistant_text: "타일 바닥에 누워 있었다.",
                user_text: "그녀의 가슴을 만진다.",
                persona_name: "푸딩",
                is_rp_mode: false,
                is_novel_mode: true,
                intimate_asset_mode: false,
                registered_assets: None,
            },
        );
        assert!(
            !r_novel.issues.iter().any(|i| i.code == "rp_impersonation"),
            "unexpected rp_impersonation in Novel mode: {:?}",
            r_novel.issues
        );

        // NPC body-part movement in RP mode must not false-positive
        let npc_only =
            "세령의 손이 올라와 그의 손목 위에 얹혔다. 그녀의 손이 떨어졌다가 다시 멈췄다.";
        let r_npc = audit_draft_with_deterministic_guards(
            npc_only,
            &DeterministicAuditOptions {
                prev_assistant_text: "타일 바닥에 누워 있었다.",
                user_text: "그녀의 가슴을 만진다.",
                persona_name: "푸딩",
                is_rp_mode: true,
                is_novel_mode: false,
                intimate_asset_mode: false,
                registered_assets: None,
            },
        );
        assert!(
            !r_npc.issues.iter().any(|i| i.code == "rp_impersonation"),
            "NPC hand movement false-positived as rp_impersonation: {:?}",
            r_npc.issues
        );

        let base = vec![PromptMessage::new("system", "Base system")];
        let p1 = build_two_pass_draft_messages(&TwoPassDraftInput {
            built_messages: &base,
            history_messages: &[],
            user_text: "그녀의 가슴을 만진다.",
            terminal_tail: "",
            char_name: "세령",
            persona_name: "푸딩",
            is_rp_mode: Some(true),
            intimate_asset_mode: false,
            expect_status_data: Some(true),
        });
        assert!(p1[0].content.contains("mounted/pinned body-weight"));
        assert!(p1[0].content.contains("possessive body-part"));
        assert!(p1[0].content.contains("anatomically impossible"));
        assert!(p1[0].content.contains("auto-restored on return"));

        let p2 = append_two_pass_polish_directive(
            &base,
            "draft body",
            "",
            None,
            Some(true),
            true,
            Some(true),
        );
        let p2_sys = &p2.last().unwrap().content;
        assert!(p2_sys.contains("mounted/pinned body-weight"));
        assert!(p2_sys.contains("possessive body-part"));
        assert!(p2_sys.contains("no auto-remount"));
        assert!(p2_sys.contains("actorless passive prose"));
        assert!(p2_sys.contains("{{user}}'s"));
        assert!(!p2_sys.contains("{user}'s") || p2_sys.contains("{{user}}'s"));
        assert!(
            !Regex::new(r"(?<!\{)\{user\}(?!\})")
                .unwrap()
                .find(p2_sys)
                .is_some(),
            "Single-brace {{user}} typo leaked in Pass 2"
        );
        assert!(p2_sys.contains("PHYSICAL & SPATIAL AUDIT"));
        assert!(p2_sys.contains("Environment & Status Sync"));

        // Valid physical repositioning passes cleanly without rp_impersonation false-positive
        let clean_reposition = concat!(
            "푸딩이 세령 위에서 내려와 다리 사이에 무릎을 꿇고 브라 후크를 풀었다.\n",
            "이어 속옷을 발목까지 끌어내려 벗기고 세령의 두 다리를 벌렸다.\n",
            "<sr-status time=\"2026-11-08 11:25\" user_place=\"1302호 거실 바닥\" user_doing=\"세령 다리 사이에 무릎을 꿇고 옷을 벗겨 다리를 벌린 채\"/>"
        );
        let r_reposition = audit_draft_with_deterministic_guards(
            clean_reposition,
            &DeterministicAuditOptions {
                prev_assistant_text: "• 현장: 유세령, 푸딩 | 푸딩: 세령 위에 올라탄 자세 유지\n<sr-status user_doing=\"세령 위에서 음핵을 자극하는 중\"/>",
                user_text: "세령의 옷을 모두 벗기고 다리를 벌린다",
                persona_name: "푸딩",
                is_rp_mode: true,
                is_novel_mode: false,
                intimate_asset_mode: false,
                registered_assets: None,
            },
        );
        assert!(
            !r_reposition
                .issues
                .iter()
                .any(|i| i.code == "rp_impersonation"),
            "Valid physical repositioning must pass cleanly without rp_impersonation false-positive: {:?}",
            r_reposition.issues
        );

        // Universal non-NSFW repositioning also passes while unauthored dialogue remains flagged
        let non_nsfw_move = audit_draft_with_deterministic_guards(
            "푸딩이 소파에서 일어나 창가로 옮겨 창문을 열었다.",
            &DeterministicAuditOptions {
                prev_assistant_text: "푸딩은 소파에 앉아 있었다.",
                user_text: "소파에서 일어나 창문을 연다",
                persona_name: "푸딩",
                is_rp_mode: true,
                is_novel_mode: false,
                intimate_asset_mode: false,
                registered_assets: None,
            },
        );
        assert!(
            !non_nsfw_move
                .issues
                .iter()
                .any(|i| i.code == "rp_impersonation"),
            "Valid non-NSFW physical execution must pass without rp_impersonation: {:?}",
            non_nsfw_move.issues
        );
        let unauthored_talk = audit_draft_with_deterministic_guards(
            "푸딩이 창문을 연 뒤 한숨을 쉬며 말했다. \"춥네.\"",
            &DeterministicAuditOptions {
                prev_assistant_text: "푸딩은 소파에 앉아 있었다.",
                user_text: "창문을 연다",
                persona_name: "푸딩",
                is_rp_mode: true,
                is_novel_mode: false,
                intimate_asset_mode: false,
                registered_assets: None,
            },
        );
        assert!(
            unauthored_talk
                .issues
                .iter()
                .any(|i| i.code == "rp_impersonation"),
            "Unauthored dialogue alongside physical action must still flag rp_impersonation: {:?}",
            unauthored_talk.issues
        );
    }
}
