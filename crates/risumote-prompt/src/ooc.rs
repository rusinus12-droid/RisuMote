// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! OOC block detection/extraction, legacy OOC filtering, context formatting, and status-line dedup.

use std::collections::{BTreeMap, BTreeSet};

use chrono::Utc;
use regress::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::cbs::truncate_chars;
use crate::lorebook::regex_replace_all;

/// Minimal history turn representation consumed by OOC filtering / extraction.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct ChatHistoryMessage {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "crate::types::lenient_serde::opt_isize"
    )]
    pub index: Option<isize>,
    #[serde(deserialize_with = "crate::types::lenient_serde::string_or_default")]
    pub role: String,
    #[serde(
        skip_serializing_if = "Option::is_none",
        deserialize_with = "crate::types::lenient_serde::opt_string"
    )]
    pub raw: Option<String>,
    #[serde(
        skip_serializing_if = "Option::is_none",
        deserialize_with = "crate::types::lenient_serde::opt_string"
    )]
    pub text: Option<String>,
    #[serde(
        skip_serializing_if = "Option::is_none",
        deserialize_with = "crate::types::lenient_serde::opt_string"
    )]
    pub content: Option<String>,
    #[serde(
        skip_serializing_if = "Option::is_none",
        deserialize_with = "crate::types::lenient_serde::opt_string"
    )]
    pub data: Option<String>,
    #[serde(
        skip_serializing_if = "Option::is_none",
        deserialize_with = "crate::types::lenient_serde::opt_string"
    )]
    pub chat_id: Option<String>,
    #[serde(
        skip_serializing_if = "Option::is_none",
        deserialize_with = "crate::types::lenient_serde::opt_string"
    )]
    pub memo: Option<String>,
    #[serde(deserialize_with = "crate::types::lenient_serde::bool_default_false")]
    pub disabled: bool,
    #[serde(deserialize_with = "crate::types::lenient_serde::bool_default_false")]
    pub is_comment: bool,
    #[serde(deserialize_with = "crate::types::lenient_serde::bool_default_false")]
    pub is_first_message: bool,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "crate::types::lenient_serde::opt_i64"
    )]
    pub time: Option<i64>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl ChatHistoryMessage {
    /// Returns the preferred prose body string (`raw` > `text` > `content` > `data`).
    pub fn body_raw(&self) -> &str {
        self.raw
            .as_deref()
            .or(self.text.as_deref())
            .or(self.content.as_deref())
            .or(self.data.as_deref())
            .unwrap_or("")
    }

    /// Returns the data-preferred body string (`data` > `raw` > `text` > `content`).
    pub fn body_data_first(&self) -> &str {
        self.data
            .as_deref()
            .or(self.raw.as_deref())
            .or(self.text.as_deref())
            .or(self.content.as_deref())
            .unwrap_or("")
    }
}

/// Persisted or legacy OOC thread exchange entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct OocThreadEntry {
    #[serde(default = "default_neg_one")]
    pub user_msg_index: isize,
    pub user_chat_id: String,
    pub question: String,
    #[serde(default = "default_neg_one")]
    pub assistant_msg_index: isize,
    pub assistant_chat_id: String,
    pub answer: String,
    pub title: String,
    pub include_in_context: bool,
    pub time: i64,
}

fn default_neg_one() -> isize {
    -1
}

const STATUS_EMOJIS: &[&str] = &[
    "☀️", "☀", "🌤️", "🌤", "⛅", "🌥️", "🌥", "🌦️", "🌦", "🌧️", "🌧", "⛈️", "⛈", "🌩️", "🌩", "❄️", "❄",
    "🌫️", "🌫", "🌙", "✨",
];

/// Strips `<thinking>` / `<Thoughts>` reasoning blocks and leading whitespace from history.
pub fn strip_reasoning_tags_from_history(text: &str) -> String {
    let re1 = Regex::with_flags(r"<thinking>[\s\S]*?</thinking>", "i").expect("re");
    let re2 = Regex::with_flags(r"<Thoughts>[\s\S]*?</Thoughts>", "i").expect("re");
    let s = regex_replace_all(&re1, text, "");
    let s = regex_replace_all(&re2, &s, "");
    let s = strip_bianca_aside_blocks(&s);
    s.trim_start().to_string()
}

/// Leave `<bianca-aside>` block: Bianca's toggled mid-prose desk monologue. It is author
/// marginalia, never canon, so history, lore scans, and prose audits drop it.
const BIANCA_ASIDE_BLOCK_PATTERN: &str =
    r"(?:\r?\n)*[ \t]*<bianca-aside\b[^>]*>[\s\S]*?</bianca-aside>[ \t]*(?:\r?\n)*";

/// Removes Leave `<bianca-aside>` desk-monologue blocks, closing the paragraph gap they leave.
pub fn strip_bianca_aside_blocks(text: &str) -> String {
    if !text.to_ascii_lowercase().contains("<bianca-aside") {
        return text.to_string();
    }
    let re = Regex::with_flags(BIANCA_ASIDE_BLOCK_PATTERN, "i").expect("re");
    regex_replace_all(&re, text, "\n\n")
}

/// Drops only the `<bianca-aside>` wrapper tags and keeps the monologue text, so checks that
/// must still read it (language purity) see it as ordinary prose.
pub fn unwrap_bianca_aside_tags(text: &str) -> String {
    if !text.to_ascii_lowercase().contains("<bianca-aside") {
        return text.to_string();
    }
    let re = Regex::with_flags(r"</?bianca-aside\b[^>]*>", "i").expect("re");
    regex_replace_all(&re, text, "\n\n")
}

pub(crate) fn is_emoji_status_bracket_line(trimmed: &str) -> bool {
    let Some(rest) = trimmed.strip_prefix('[') else {
        return false;
    };
    if !trimmed.ends_with(']') || trimmed.contains('\n') {
        return false;
    }
    STATUS_EMOJIS.iter().any(|em| rest.starts_with(em))
}

/// Strips thinking tags, `<statusdata>`, `<ooc>`, `<bianca-aside>`, Hayaku/Araya packets,
/// `◈CG` blocks, and status lines.
pub fn strip_aux_blocks_from_prose(text: &str) -> String {
    let re1 = Regex::with_flags(r"<thinking>[\s\S]*?</thinking>", "i").expect("re");
    let re2 = Regex::with_flags(r"<Thoughts>[\s\S]*?</Thoughts>", "i").expect("re");
    let re_status =
        Regex::with_flags(r"<statusdata\b[^>]*>[\s\S]*?(?:</statusdata>|$)", "i").expect("re");
    let re_ooc = Regex::with_flags(r"<ooc\b[^>]*>[\s\S]*?</ooc>", "i").expect("re");
    let re_hayaku = Regex::with_flags(
        r"(?:<!--\s*)?HAYAKU_STATE_PACKET_START(?:\s*-->)?[\s\S]*?(?:(?:<!--\s*)?HAYAKU_STATE_PACKET_END(?:\s*-->)?|$)",
        "i",
    )
    .expect("re");
    let re_araya = Regex::with_flags(
        r"(?:```[a-z0-9_-]*\s*)?<!--\s*ARAYA_PKT\b[\s\S]*?(?:-->|$)(?:\s*```)?",
        "i",
    )
    .expect("re");
    let re_cg = Regex::with_flags(r"^\s*◈CG\b[\s\S]*?^\s*◈\s*$", "m").expect("re");

    let s = regex_replace_all(&re1, text, "");
    let s = regex_replace_all(&re2, &s, "");
    let s = regex_replace_all(&re_status, &s, "");
    let s = regex_replace_all(&re_ooc, &s, "");
    let s = strip_bianca_aside_blocks(&s);
    let s = regex_replace_all(&re_hayaku, &s, "");
    let s = regex_replace_all(&re_araya, &s, "");
    let s = regex_replace_all(&re_cg, &s, "");

    let kept_lines: Vec<&str> = s
        .split('\n')
        .map(|line| {
            if is_emoji_status_bracket_line(line.trim()) {
                ""
            } else {
                line
            }
        })
        .collect();
    let joined = kept_lines.join("\n");
    let re_nl = Regex::new(r"\n{3,}").expect("re");
    regex_replace_all(&re_nl, &joined, "\n\n")
        .trim()
        .to_string()
}

pub fn strip_thoughts_and_reasoning_blocks(text: &str) -> String {
    let re = Regex::with_flags(
        r"<(?:thinking|Thoughts|think|thought|reasoning)\b[^>]*>[\s\S]*?</(?:thinking|Thoughts|think|thought|reasoning)>",
        "i",
    )
    .expect("re");
    regex_replace_all(&re, text, "").trim().to_string()
}

pub fn is_ooc_assistant_message(text: &str) -> bool {
    let cleaned = strip_thoughts_and_reasoning_blocks(text);
    if cleaned.is_empty() {
        return false;
    }
    let starts_ooc = Regex::with_flags(r"^<ooc\b", "i").expect("re");
    if starts_ooc.find(&cleaned).is_none() {
        return false;
    }
    let re_closed = Regex::with_flags(r"<ooc\b[^>]*>[\s\S]*?</ooc>", "i").expect("re");
    let without_closed = regex_replace_all(&re_closed, &cleaned, "")
        .trim()
        .to_string();
    if without_closed.is_empty() {
        return true;
    }
    let re_open = Regex::with_flags(r"^<ooc\b[^>]*>", "i").expect("re");
    let re_close = Regex::with_flags(r"</ooc>", "i").expect("re");
    re_open.find(&without_closed).is_some() && re_close.find(&without_closed).is_none()
}

pub fn extract_ooc_inner_text(text: &str) -> String {
    let cleaned = strip_thoughts_and_reasoning_blocks(text);
    if cleaned.is_empty() {
        return String::new();
    }
    let re = Regex::with_flags(r"<ooc\b[^>]*>([\s\S]*?)</ooc>", "i").expect("re");
    let mut blocks = Vec::new();
    for m in re.find_iter(&cleaned) {
        if let Some(range) = m.group(1) {
            let inner = cleaned[range].trim();
            if !inner.is_empty() {
                blocks.push(inner.to_string());
            }
        }
    }
    if !blocks.is_empty() {
        return blocks.join("\n\n").trim().to_string();
    }
    let re_lead = Regex::with_flags(r"^<ooc\b[^>]*>", "i").expect("re");
    let re_trail = Regex::with_flags(r"</ooc>\s*$", "i").expect("re");
    let s = regex_replace_all(&re_lead, &cleaned, "");
    regex_replace_all(&re_trail, &s, "").trim().to_string()
}

pub fn strip_ooc_blocks_from_text(text: &str) -> String {
    let re_ooc = Regex::with_flags(r"<ooc\b[^>]*>[\s\S]*?</ooc>\s*", "i").expect("re");
    let s = regex_replace_all(&re_ooc, text, "");
    let re_nl = Regex::new(r"\n{3,}").expect("re");
    regex_replace_all(&re_nl, &s, "\n\n").trim().to_string()
}

/// Removes standalone OOC assistant turns (plus immediately preceding user OOC prompt)
/// and strips inline `<ooc>` blocks from mixed turns.
pub fn filter_ooc_turns_from_history(messages: &[ChatHistoryMessage]) -> Vec<ChatHistoryMessage> {
    if messages.is_empty() {
        return Vec::new();
    }
    let mut skip_indices = BTreeSet::new();
    for (i, m) in messages.iter().enumerate() {
        let role = m.role.to_ascii_lowercase();
        if role == "user" || role == "system" {
            continue;
        }
        let raw = m.body_raw();
        if !is_ooc_assistant_message(raw) {
            continue;
        }
        skip_indices.insert(i);
        if i > 0
            && !skip_indices.contains(&(i - 1))
            && messages[i - 1].role.eq_ignore_ascii_case("user")
        {
            skip_indices.insert(i - 1);
        }
    }

    let ooc_detect = Regex::with_flags(r"<ooc\b", "i").expect("re");
    let mut out = Vec::new();
    for (i, m) in messages.iter().enumerate() {
        if skip_indices.contains(&i) {
            continue;
        }
        let role = m.role.to_ascii_lowercase();
        if role != "user" && role != "system" {
            let orig_val = m.body_raw();
            if ooc_detect.find(orig_val).is_some() {
                let stripped = strip_ooc_blocks_from_text(orig_val);
                if stripped.is_empty() {
                    continue;
                }
                let mut copy = m.clone();
                if copy.raw.is_some() {
                    copy.raw = copy.raw.as_deref().map(strip_ooc_blocks_from_text);
                }
                if copy.text.is_some() {
                    copy.text = copy.text.as_deref().map(strip_ooc_blocks_from_text);
                }
                if copy.content.is_some() {
                    copy.content = copy.content.as_deref().map(strip_ooc_blocks_from_text);
                }
                if copy.data.is_some() {
                    copy.data = copy.data.as_deref().map(strip_ooc_blocks_from_text);
                }
                out.push(copy);
                continue;
            }
        }
        out.push(m.clone());
    }
    out
}

/// Extracts legacy inline OOC pairs from a chat log for migration into the OOC store.
pub fn extract_legacy_ooc_turns(messages: &[ChatHistoryMessage]) -> Vec<OocThreadEntry> {
    let mut out = Vec::new();
    let now_ms = Utc::now().timestamp_millis();
    for (i, m) in messages.iter().enumerate() {
        let role = m.role.to_ascii_lowercase();
        if role == "user" || role == "system" {
            continue;
        }
        if m.disabled || m.is_comment || m.is_first_message {
            continue;
        }
        let raw = m.body_data_first();
        if !is_ooc_assistant_message(raw) {
            continue;
        }
        let answer = extract_ooc_inner_text(raw);
        if answer.is_empty() {
            continue;
        }
        let assistant_msg_index = m.index.unwrap_or(i as isize);
        let mut user_msg_index = -1isize;
        let mut user_chat_id = String::new();
        let mut question = String::new();
        if i > 0 {
            let prev = &messages[i - 1];
            if prev.role.eq_ignore_ascii_case("user")
                && !prev.disabled
                && !prev.is_comment
                && !prev.is_first_message
            {
                user_msg_index = prev.index.unwrap_or((i - 1) as isize);
                user_chat_id = prev.chat_id.clone().unwrap_or_default();
                question = prev.body_data_first().trim().to_string();
            }
        }
        out.push(OocThreadEntry {
            user_msg_index,
            user_chat_id,
            question,
            assistant_msg_index,
            assistant_chat_id: m.chat_id.clone().unwrap_or_default(),
            answer,
            title: String::new(),
            include_in_context: false,
            time: m.time.filter(|&t| t > 0).unwrap_or(now_ms),
        });
    }
    out
}

fn clean_title_line(s: &str) -> String {
    let re_tag = Regex::new(r"<[^>]+>").expect("re");
    let re_bold = Regex::new(r"\*\*([^*]+)\*\*").expect("re");
    let re_ws = Regex::new(r"\s+").expect("re");
    let s = regex_replace_all(&re_tag, s, " ");
    let mut bold_out = String::with_capacity(s.len());
    let mut last = 0;
    for m in re_bold.find_iter(&s) {
        bold_out.push_str(&s[last..m.start()]);
        if let Some(r) = m.group(1) {
            bold_out.push_str(&s[r]);
        }
        last = m.end();
    }
    bold_out.push_str(&s[last..]);
    let trimmed = bold_out.trim_start_matches(['#', '>', '*', '-', ' ', '\t']);
    regex_replace_all(&re_ws, trimmed, " ").trim().to_string()
}

pub fn build_ooc_auto_title(question: &str, answer: &str) -> String {
    let q_first_line = question.split(['\n', '\r']).next().unwrap_or("");
    let q_cleaned = clean_title_line(q_first_line);
    let re_mention = Regex::new(r"^@(?:기억|리브라|하야쿠|플래시백|아라야)\s*").expect("re");
    let q_line = regex_replace_all(&re_mention, &q_cleaned, "")
        .trim()
        .to_string();
    let src = if !q_line.is_empty() {
        q_line
    } else {
        answer
            .split(['\n', '\r'])
            .map(clean_title_line)
            .find(|l| !l.is_empty())
            .unwrap_or_default()
    };
    if src.is_empty() {
        return "OOC 메모".to_string();
    }
    if src.chars().count() > 48 {
        format!("{}…", truncate_chars(&src, 47).trim_end())
    } else {
        src
    }
}

pub fn format_selected_ooc_context_block(entries: &[OocThreadEntry]) -> String {
    let selected: Vec<&OocThreadEntry> = entries
        .iter()
        .filter(|e| {
            e.include_in_context && (!e.answer.trim().is_empty() || !e.question.trim().is_empty())
        })
        .collect();
    if selected.is_empty() {
        return String::new();
    }
    let mut lines = vec![
        "[OOC DIRECTOR NOTES — ACTIVE USER-PINNED GUIDANCE]".to_string(),
        "The following out-of-character notes were explicitly pinned by the user for this chatroom. Follow their agreed direction, canon clarifications, and constraints naturally inside the narrative without breaking character or mentioning OOC.".to_string(),
        String::new(),
    ];
    let re_ws = Regex::new(r"\s+").expect("re");
    for (idx, e) in selected.iter().enumerate() {
        let title = if e.title.trim().is_empty() {
            build_ooc_auto_title(&e.question, &e.answer)
        } else {
            e.title.trim().to_string()
        };
        let body = if !e.answer.trim().is_empty() {
            e.answer.trim()
        } else {
            e.question.trim()
        };
        lines.push(format!("### {}. {title}", idx + 1));
        if !e.question.trim().is_empty() && !e.answer.trim().is_empty() {
            let q_one_line = regex_replace_all(&re_ws, e.question.trim(), " ");
            lines.push(format!("(User prompt: {q_one_line})"));
        }
        lines.push(body.to_string());
        lines.push(String::new());
    }
    lines.join("\n").trim().to_string()
}

pub fn format_recent_ooc_thread_block(entries: &[OocThreadEntry], max_entries: usize) -> String {
    let filtered: Vec<&OocThreadEntry> = entries
        .iter()
        .filter(|e| !e.question.trim().is_empty() || !e.answer.trim().is_empty())
        .collect();
    let keep = max_entries.max(1);
    let start = filtered.len().saturating_sub(keep);
    let list = &filtered[start..];
    if list.is_empty() {
        return String::new();
    }
    let mut lines = vec![
        "[RECENT OOC CONVERSATION — FOR OOC CONTINUITY ONLY]".to_string(),
        "Previous OOC exchanges in this chatroom (kept out of the narrative log):".to_string(),
        String::new(),
    ];
    for e in list {
        if !e.question.trim().is_empty() {
            lines.push(format!("User: {}", e.question.trim()));
        }
        if !e.answer.trim().is_empty() {
            lines.push(format!("OOC: {}", e.answer.trim()));
        }
        lines.push(String::new());
    }
    lines.join("\n").trim().to_string()
}

pub fn is_ooc_mode_active_from_vars(vars: &BTreeMap<String, String>) -> bool {
    matches!(
        vars.get("toggle_ooc_mode").map(|s| s.trim()),
        Some("1" | "2")
    )
}

fn is_card_status_line(trimmed: &str) -> bool {
    if trimmed.contains('\n') {
        return false;
    }
    if is_emoji_status_bracket_line(trimmed) {
        return true;
    }
    if trimmed.starts_with('[') && trimmed.ends_with(']') {
        let pipe_count = trimmed.matches('|').count();
        if pipe_count >= 2 && trimmed.len() > 4 {
            return true;
        }
    }
    let re_cg = Regex::new(r"^◈CG\b[^\n]*$").expect("re");
    re_cg.find(trimmed).is_some()
}

/// Normalizes misspelled Leave HUD slot labels (e.g. `• 얽결:` / `• 얼결:` -> `• 억결:`)
/// strictly inside `<statusdata>...</statusdata>` blocks without touching prose.
pub fn normalize_leave_hud_labels(text: &str) -> String {
    if text.is_empty() || (!text.contains("얽결") && !text.contains("얼결")) {
        return text.to_string();
    }
    let re_status =
        Regex::with_flags(r"<statusdata\b[^>]*>[\s\S]*?(?:</statusdata>|$)", "i").expect("re");
    let re_label = Regex::with_flags(
        r"(^|\r?\n)([ \t]*[•\-\*][ \t]*)(?:얽결|얼결)([ \t]*[:：])",
        "m",
    )
    .expect("re");

    let mut out = String::with_capacity(text.len());
    let mut outer_last = 0usize;
    for bm in re_status.find_iter(text) {
        out.push_str(&text[outer_last..bm.start()]);
        let block = &text[bm.start()..bm.end()];
        let mut inner_last = 0usize;
        for lm in re_label.find_iter(block) {
            out.push_str(&block[inner_last..lm.start()]);
            out.push_str(lm.group(1).map_or("", |r| &block[r]));
            out.push_str(lm.group(2).map_or("", |r| &block[r]));
            out.push_str("억결");
            out.push_str(lm.group(3).map_or("", |r| &block[r]));
            inner_last = lm.end();
        }
        out.push_str(&block[inner_last..]);
        outer_last = bm.end();
    }
    out.push_str(&text[outer_last..]);
    out
}

/// Deduplicates repeated trailing character-card status lines after `<statusdata>`
/// while normalizing Leave HUD slot labels and preserving any trailing Hayaku/Araya memory packet verbatim.
pub fn dedupe_trailing_status_lines(text: &str) -> String {
    dedupe_trailing_status_lines_with_inline_tags(text, &BTreeSet::new())
}

fn is_inline_media_or_tag_line(trimmed: &str, inline_tags: &BTreeSet<String>) -> bool {
    if trimmed.is_empty() || trimmed.contains('\n') {
        return false;
    }
    let std_media_re = Regex::with_flags(
        r"^(?:<img\b[^>]*>|\{\{(?:img|asset|image|emotion|inlay|inlayed|raw|path)::[^}]+\}\}|!\[[^\]]*\]\([^)]+\))$",
        "i",
    )
    .expect("re");
    if std_media_re.find(trimmed).is_some() {
        return true;
    }
    if inline_tags.is_empty() || !trimmed.starts_with('<') || !trimmed.ends_with('>') {
        return false;
    }
    let tag_re = Regex::new(r"^<([a-zA-Z][a-zA-Z0-9_-]*)(?=[\s>/])[^>]*>$").expect("re");
    if let Some(m) = tag_re.find(trimmed) {
        if let Some(r) = m.group(1) {
            let name = trimmed[r].to_ascii_lowercase();
            return inline_tags.contains(&name);
        }
    }
    false
}

/// Variant of `dedupe_trailing_status_lines` that also hoists any misplaced post-`</statusdata>`
/// inline visual directives (standard media tokens or prompt-inferred inline tag names, regardless
/// of tag naming convention) back above `<statusdata>`.
pub fn dedupe_trailing_status_lines_with_inline_tags(
    text: &str,
    inline_tags: &BTreeSet<String>,
) -> String {
    if text.is_empty() {
        return String::new();
    }
    let normalized = normalize_leave_hud_labels(text);
    let text = normalized.as_str();
    let re_packet = Regex::with_flags(
        r"\n*\s*(?:(?:<!--\s*)?HAYAKU_STATE_PACKET_START(?:\s*-->)?|(?:```[a-z0-9_-]*\s*)?<!--\s*ARAYA_PKT\b)[\s\S]*$",
        "i",
    )
    .expect("re");
    let (body, packet_tail) = if let Some(m) = re_packet.find(text) {
        (&text[..m.start()], &text[m.start()..])
    } else {
        (text, "")
    };

    let lower_body = body.to_ascii_lowercase();
    let last_close_idx = lower_body.rfind("</statusdata>");
    let lines: Vec<&str> = body.split('\n').collect();
    let mut footer_start_line = lines.len();
    if let Some(close_idx) = last_close_idx {
        let up_to_close = &body[..close_idx + "</statusdata>".len()];
        footer_start_line = up_to_close.split('\n').count();
    } else {
        let mut i = lines.len();
        while i > 0 {
            i -= 1;
            let tr = lines[i].trim();
            if tr.is_empty() || is_card_status_line(tr) {
                footer_start_line = i;
            } else {
                break;
            }
        }
    }

    if footer_start_line >= lines.len() {
        return text.to_string();
    }

    let head_lines = &lines[..footer_start_line];
    let tail_lines = &lines[footer_start_line..];
    let mut seen_status = BTreeSet::new();
    let mut hoisted_pics: Vec<String> = Vec::new();
    let mut cleaned_tail: Vec<String> = Vec::new();
    for line in tail_lines {
        let tr = line.trim();
        if last_close_idx.is_some() && tr.eq_ignore_ascii_case("</statusdata>") {
            continue;
        }
        if last_close_idx.is_some() && is_inline_media_or_tag_line(tr, inline_tags) {
            hoisted_pics.push(tr.to_string());
            continue;
        }
        if is_card_status_line(tr) {
            if !seen_status.insert(tr.to_string()) {
                continue;
            }
            cleaned_tail.push(tr.to_string());
            continue;
        }
        cleaned_tail.push((*line).to_string());
    }

    let merged_tail_raw = cleaned_tail.join("\n");
    let merged_tail = merged_tail_raw.trim();
    let merged_head_raw = head_lines.join("\n");
    let mut merged_head = merged_head_raw.trim_end().to_string();
    if !hoisted_pics.is_empty() {
        let pic_block = hoisted_pics.join("\n");
        let head_lower = merged_head.to_ascii_lowercase();
        if let Some(open_idx) = head_lower.rfind("<statusdata") {
            let before_hud = merged_head[..open_idx].trim_end();
            let hud_and_after = &merged_head[open_idx..];
            merged_head = if before_hud.is_empty() {
                format!("{pic_block}\n\n{hud_and_after}")
            } else {
                format!("{before_hud}\n\n{pic_block}\n\n{hud_and_after}")
            };
        } else if merged_head.is_empty() {
            merged_head = pic_block;
        } else {
            merged_head = format!("{merged_head}\n\n{pic_block}");
        }
    }
    let combined_body = if !merged_tail.is_empty() {
        if !merged_head.is_empty() {
            format!("{merged_head}\n\n{merged_tail}")
        } else {
            merged_tail.to_string()
        }
    } else {
        merged_head
    };

    if packet_tail.is_empty() {
        combined_body
    } else {
        format!("{combined_body}\n\n{}", packet_tail.trim_start())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filters_legacy_ooc_turns_and_strips_inline_blocks() {
        let history = vec![
            ChatHistoryMessage {
                index: Some(0),
                role: "user".into(),
                raw: Some("In-world move".into()),
                ..Default::default()
            },
            ChatHistoryMessage {
                index: Some(1),
                role: "char".into(),
                raw: Some("<thinking>hmm</thinking>\nStory line <ooc>side note</ooc>".into()),
                ..Default::default()
            },
            ChatHistoryMessage {
                index: Some(2),
                role: "user".into(),
                raw: Some("@리브라 status?".into()),
                ..Default::default()
            },
            ChatHistoryMessage {
                index: Some(3),
                role: "char".into(),
                raw: Some("<Thoughts>plan</Thoughts>\n<ooc>OOC answer</ooc>".into()),
                ..Default::default()
            },
        ];

        let legacy = extract_legacy_ooc_turns(&history);
        assert_eq!(legacy.len(), 1);
        assert_eq!(legacy[0].question, "@리브라 status?");
        assert_eq!(legacy[0].answer, "OOC answer");

        let filtered = filter_ooc_turns_from_history(&history);
        assert_eq!(filtered.len(), 2);
        assert_eq!(
            filtered[1].raw.as_deref(),
            Some("<thinking>hmm</thinking>\nStory line")
        );
    }

    #[test]
    fn dedupes_trailing_status_lines_preserving_packet() {
        let input =
            "Prose.\n</statusdata>\n[☀️ 10/12 | Cafe]\n[☀️ 10/12 | Cafe]\n\n<!-- ARAYA_PKT {} -->";
        let out = dedupe_trailing_status_lines(input);
        assert_eq!(
            out,
            "Prose.\n</statusdata>\n\n[☀️ 10/12 | Cafe]\n\n<!-- ARAYA_PKT {} -->"
        );
    }

    #[test]
    fn normalizes_leave_hud_eokgyeol_label_only_inside_statusdata() {
        let input = "봄이가 얽결에 대답했다.\n• 얽결: 본문 문장\n\n<statusdata>\n📖 Leave HUD · 2026.05.12 (4일차)\n• 얽결: A\n- 얼결: B\n</statusdata>";
        let expected = "봄이가 얽결에 대답했다.\n• 얽결: 본문 문장\n\n<statusdata>\n📖 Leave HUD · 2026.05.12 (4일차)\n• 억결: A\n- 억결: B\n</statusdata>";
        assert_eq!(normalize_leave_hud_labels(input), expected);
        assert_eq!(dedupe_trailing_status_lines(input), expected);
    }

    #[test]
    fn hoists_misplaced_post_hud_inline_directives_above_statusdata_independently_of_tag_name() {
        let inline_tags = BTreeSet::from(["aurora_frame".to_string()]);
        let input = "“이름이요.”\n\n<statusdata>\n📖 Leave HUD · 2026.11.05\n• 억결: 호기심\n</statusdata>\n\n<aurora_frame outfit=\"denim\" mood=\"curious\"/>\n<aurora_log time=\"2026-11-05 22:14\"/>";
        let out = dedupe_trailing_status_lines_with_inline_tags(input, &inline_tags);
        assert_eq!(
            out,
            "“이름이요.”\n\n<aurora_frame outfit=\"denim\" mood=\"curious\"/>\n\n<statusdata>\n📖 Leave HUD · 2026.11.05\n• 억결: 호기심\n</statusdata>\n\n<aurora_log time=\"2026-11-05 22:14\"/>"
        );
    }

    #[test]
    fn ooc_mode_active_only_for_explicit_codes_1_or_2() {
        let mut vars = BTreeMap::new();
        assert!(!is_ooc_mode_active_from_vars(&vars));
        for inactive in ["", "0", "null", "false", " 0 "] {
            vars.insert("toggle_ooc_mode".to_string(), inactive.to_string());
            assert!(
                !is_ooc_mode_active_from_vars(&vars),
                "expected inactive for {inactive:?}"
            );
        }
        for active in ["1", "2", " 1 "] {
            vars.insert("toggle_ooc_mode".to_string(), active.to_string());
            assert!(
                is_ooc_mode_active_from_vars(&vars),
                "expected active for {active:?}"
            );
        }
    }
}
