// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! RisuAI Lorebook decorator parser, keyword/regex matcher, recursive scanner, and bucketing.

use std::collections::{BTreeMap, BTreeSet};

use regress::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::cbs::{clean_preset_prompt_text, eval_preset_cbs, CbsChatItem, CbsContext};

/// RisuAI default `insertorder` for lorebook entries lacking one.
pub const DEFAULT_INSERT_ORDER: i64 = 100;
/// Maximum recursive scan passes when `loreRecursive` is enabled.
pub const LORE_RECURSIVE_MAX_PASSES: usize = 3;
/// Default chat scan depth when `loreDepth` is 0/unset.
pub const DEFAULT_LORE_DEPTH: usize = 10;
/// Default lorebook token budget when `loreTokenBudget` is 0/unset.
pub const DEFAULT_LORE_TOKEN_BUDGET: usize = 16000;
/// Approximate chars-per-token used for the lorebook character budget.
const LORE_CHARS_PER_TOKEN: usize = 3;
/// Floor for the lorebook character budget.
const LORE_MIN_CHAR_BUDGET: usize = 12000;

/// Input representation of a character/module lorebook entry.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct LoreEntry {
    #[serde(deserialize_with = "crate::types::lenient_serde::string_or_default")]
    pub uid: String,
    #[serde(deserialize_with = "crate::types::lenient_serde::string_or_default")]
    pub key: String,
    #[serde(deserialize_with = "crate::types::lenient_serde::string_or_default")]
    pub secondkey: String,
    #[serde(deserialize_with = "crate::types::lenient_serde::string_or_default")]
    pub comment: String,
    #[serde(deserialize_with = "crate::types::lenient_serde::string_or_default")]
    pub content: String,
    #[serde(deserialize_with = "crate::types::lenient_serde::string_or_default")]
    pub source: String,
    #[serde(deserialize_with = "crate::types::lenient_serde::string_or_default")]
    pub mode: String,
    #[serde(deserialize_with = "crate::types::lenient_serde::bool_default_true")]
    pub enabled: bool,
    #[serde(deserialize_with = "crate::types::lenient_serde::bool_default_false")]
    pub always_active: bool,
    #[serde(deserialize_with = "crate::types::lenient_serde::bool_default_false")]
    pub selective: bool,
    #[serde(deserialize_with = "crate::types::lenient_serde::bool_default_false")]
    pub use_regex: bool,
    #[serde(deserialize_with = "crate::types::lenient_serde::i64_default_100")]
    pub insertorder: i64,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl Default for LoreEntry {
    fn default() -> Self {
        Self {
            uid: String::new(),
            key: String::new(),
            secondkey: String::new(),
            comment: String::new(),
            content: String::new(),
            source: String::new(),
            mode: String::new(),
            enabled: true,
            always_active: false,
            selective: false,
            use_regex: false,
            insertorder: DEFAULT_INSERT_ORDER,
            extra: Map::new(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LoreForceState {
    #[default]
    None,
    Activate,
    Deactivate,
}

#[derive(Debug, Clone, Default)]
pub struct LoreDecorators {
    pub content: String,
    pub pos: String,
    pub depth: isize,
    pub role: String,
    pub scan_depth: Option<usize>,
    pub priority: Option<i64>,
    pub force_state: LoreForceState,
    pub activate_only_after: Option<usize>,
    pub activate_only_every: Option<usize>,
    pub is_greeting: Option<isize>,
    pub additional_keys: Vec<String>,
    pub exclude_keys: Vec<String>,
    pub exclude_keys_all: Vec<String>,
    pub full_word: Option<bool>,
    pub recursive: Option<bool>,
    pub no_recursive_search: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct EvaluatedLoreItem {
    pub idx: usize,
    pub insertorder: i64,
    pub priority: i64,
    pub pos: String,
    pub depth: isize,
    pub role: String,
    pub is_static_always_active: bool,
    pub content: String,
    pub raw_evaluated: String,
    pub title: String,
    pub scene_triggered: bool,
}

#[derive(Debug, Clone, Default)]
pub struct LoreBuckets {
    pub normal: Vec<EvaluatedLoreItem>,
    pub before_desc: Vec<EvaluatedLoreItem>,
    pub after_desc: Vec<EvaluatedLoreItem>,
    pub personality: Vec<EvaluatedLoreItem>,
    pub scenario: Vec<EvaluatedLoreItem>,
    pub depth_entries: Vec<EvaluatedLoreItem>,
    pub post_everything: Vec<EvaluatedLoreItem>,
    pub pt_positions: BTreeMap<String, Vec<String>>,
}

/// Parses leading `@@decorator` directives out of a lorebook entry body.
pub fn parse_lore_decorators(raw_content: &str) -> LoreDecorators {
    let normalized = raw_content.replace("\r\n", "\n");
    let lines: Vec<&str> = normalized.split('\n').collect();
    let mut out = LoreDecorators {
        role: "system".to_string(),
        force_state: LoreForceState::None,
        ..Default::default()
    };

    let mut idx = 0usize;
    while idx < lines.len() && lines[idx].trim().is_empty() {
        idx += 1;
    }
    while idx < lines.len() {
        let line = lines[idx].trim();
        let Some(after_at) = line.strip_prefix("@@") else {
            break;
        };
        let body = after_at.trim();
        if !body.is_empty() {
            let parts: Vec<&str> = body.split_whitespace().collect();
            let name = parts.first().copied().unwrap_or("").to_ascii_lowercase();
            let arg = &parts[1..];
            match name.as_str() {
                "end" => {
                    out.pos = "depth".to_string();
                    out.depth = 0;
                }
                "depth" | "reverse_depth" => {
                    if let Some(n) = arg.first().and_then(|s| s.parse::<isize>().ok()) {
                        out.depth = n;
                        out.pos = name;
                    }
                }
                "role" => {
                    if let Some(r) = arg.first() {
                        let rl = r.to_ascii_lowercase();
                        if matches!(rl.as_str(), "user" | "assistant" | "system") {
                            out.role = rl;
                        }
                    }
                }
                "scan_depth" => {
                    if let Some(n) = arg.first().and_then(|s| s.parse::<usize>().ok()) {
                        if n > 0 {
                            out.scan_depth = Some(n);
                        }
                    }
                }
                "priority" => {
                    if let Some(n) = arg.first().and_then(|s| s.parse::<i64>().ok()) {
                        out.priority = Some(n);
                    }
                }
                "position" => {
                    if let Some(p) = arg.first() {
                        if p.starts_with("pt_")
                            || matches!(
                                *p,
                                "postEverything"
                                    | "after_desc"
                                    | "before_desc"
                                    | "personality"
                                    | "scenario"
                            )
                        {
                            out.pos = (*p).to_string();
                        }
                    }
                }
                "activate" => out.force_state = LoreForceState::Activate,
                "dont_activate" => out.force_state = LoreForceState::Deactivate,
                "activate_only_after" => {
                    if let Some(n) = arg.first().and_then(|s| s.parse::<usize>().ok()) {
                        out.activate_only_after = Some(n);
                    }
                }
                "activate_only_every" => {
                    if let Some(n) = arg.first().and_then(|s| s.parse::<usize>().ok()) {
                        if n > 0 {
                            out.activate_only_every = Some(n);
                        }
                    }
                }
                "is_greeting" => {
                    if let Some(n) = arg.first().and_then(|s| s.parse::<isize>().ok()) {
                        out.is_greeting = Some(n);
                    }
                }
                "additional_keys" => {
                    for k in arg.join(" ").split(',') {
                        let t = k.trim();
                        if !t.is_empty() {
                            out.additional_keys.push(t.to_string());
                        }
                    }
                }
                "exclude_keys" => {
                    for k in arg.join(" ").split(',') {
                        let t = k.trim();
                        if !t.is_empty() {
                            out.exclude_keys.push(t.to_string());
                        }
                    }
                }
                "exclude_keys_all" => {
                    for k in arg.join(" ").split(',') {
                        let t = k.trim();
                        if !t.is_empty() {
                            out.exclude_keys_all.push(t.to_string());
                        }
                    }
                }
                "match_full_word" => out.full_word = Some(true),
                "match_partial_word" => out.full_word = Some(false),
                "recursive" => out.recursive = Some(true),
                "unrecursive" | "dont_activate_recursive" => out.recursive = Some(false),
                "no_recursive_search" => out.no_recursive_search = true,
                _ => {}
            }
        }
        idx += 1;
    }
    out.content = lines[idx..].join("\n").trim().to_string();
    out
}

pub fn escape_regexp_str(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        if matches!(
            ch,
            '.' | '*' | '+' | '?' | '^' | '$' | '{' | '}' | '(' | ')' | '|' | '[' | ']' | '\\'
        ) {
            out.push('\\');
        }
        out.push(ch);
    }
    out
}

fn compile_js_lore_regex(key: &str) -> Option<Regex> {
    if let Some(rest) = key.strip_prefix('/') {
        if let Some(last_slash) = rest.rfind('/') {
            let pat = &rest[..last_slash];
            let raw_flags = &rest[last_slash + 1..];
            if !pat.is_empty()
                && raw_flags
                    .chars()
                    .all(|c| matches!(c, 'g' | 'i' | 'm' | 's' | 'u' | 'y'))
            {
                let flags: String = raw_flags
                    .chars()
                    .filter(|c| matches!(c, 'i' | 'm' | 's' | 'u'))
                    .collect();
                let flags = if flags.is_empty() {
                    "i".to_string()
                } else {
                    flags
                };
                return Regex::with_flags(pat, flags.as_str()).ok();
            }
        }
    }
    Regex::with_flags(key, "i").ok()
}

/// Checks if `corpus` matches `keys` (exact/full-word/regex, all-or-any).
pub fn matches_lore_keys(
    corpus: &str,
    keys: &[String],
    use_regex: bool,
    full_word: bool,
    require_all: bool,
) -> bool {
    let clean_keys: Vec<&str> = keys
        .iter()
        .map(|k| k.trim())
        .filter(|k| !k.is_empty())
        .collect();
    if clean_keys.is_empty() {
        return false;
    }
    let lower_text = corpus.to_lowercase();

    let hit_one = |k: &str| -> bool {
        if use_regex {
            if let Some(re) = compile_js_lore_regex(k) {
                return re.find(corpus).is_some();
            }
            return lower_text.contains(&k.to_lowercase());
        }
        if full_word && !k.is_empty() && k.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
            let pat = format!(
                r"(^|[^a-zA-Z0-9_]){}([^a-zA-Z0-9_]|$)",
                escape_regexp_str(k)
            );
            if let Ok(re) = Regex::with_flags(&pat, "i") {
                return re.find(corpus).is_some();
            }
        }
        lower_text.contains(&k.to_lowercase())
    };

    if require_all {
        clean_keys.iter().all(|k| hit_one(k))
    } else {
        clean_keys.iter().any(|k| hit_one(k))
    }
}

pub fn is_module_lore_entry(entry: &LoreEntry) -> bool {
    entry.source.eq_ignore_ascii_case("module") || entry.uid.starts_with("module:")
}

/// Expands `{{user}}` and `{{char}}` identity placeholders cleanly.
pub fn expand_identity_cbs(text: &str, persona_name: &str, char_name: &str) -> String {
    if !text.contains("{{") {
        return text.to_string();
    }
    let user_name = if persona_name.is_empty() {
        "User"
    } else {
        persona_name
    };
    let char_disp = if char_name.is_empty() {
        "Character"
    } else {
        char_name
    };
    let re_user = Regex::with_flags(r"\{\{\s*user\s*\}\}", "i").expect("valid regex");
    let re_char = Regex::with_flags(r"\{\{\s*char\s*\}\}", "i").expect("valid regex");
    let step1 = regex_replace_all(&re_user, text, user_name);
    regex_replace_all(&re_char, &step1, char_disp)
}

pub(crate) fn regex_replace_all(re: &Regex, input: &str, replacement: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut last = 0usize;
    for m in re.find_iter(input) {
        out.push_str(&input[last..m.start()]);
        out.push_str(replacement);
        last = m.end();
    }
    if last == 0 {
        return input.to_string();
    }
    out.push_str(&input[last..]);
    out
}

/// Strips `<statusdata>`, `<ooc>`, `<bianca-aside>`, Hayaku/Araya packets, and reasoning blocks
/// before lore scan.
pub fn strip_aux_blocks_for_lore_scan(text: &str) -> String {
    let re_status =
        Regex::with_flags(r"<statusdata\b[^>]*>[\s\S]*?(?:</statusdata>|$)", "i").expect("re");
    let re_ooc = Regex::with_flags(r"<ooc\b[^>]*>[\s\S]*?</ooc>", "i").expect("re");
    let re_hayaku_comment = Regex::with_flags(
        r"<!--\s*HAYAKU_STATE_PACKET_START[\s\S]*?HAYAKU_STATE_PACKET_END\s*-->",
        "i",
    )
    .expect("re");
    let re_hayaku_bare = Regex::with_flags(
        r"HAYAKU_STATE_PACKET_START[\s\S]*?HAYAKU_STATE_PACKET_END",
        "i",
    )
    .expect("re");
    let re_araya = Regex::with_flags(
        r"(?:```[a-z0-9_-]*\s*)?<!--\s*ARAYA_PKT\b[\s\S]*?(?:-->|$)(?:\s*```)?",
        "i",
    )
    .expect("re");
    let re_think = Regex::with_flags(
        r"<(?:thinking|Thoughts|think|thought|reasoning)\b[^>]*>[\s\S]*?</(?:thinking|Thoughts|think|thought|reasoning)>",
        "i",
    )
    .expect("re");

    let s = regex_replace_all(&re_status, text, "");
    let s = regex_replace_all(&re_ooc, &s, "");
    let s = regex_replace_all(&re_hayaku_comment, &s, "");
    let s = regex_replace_all(&re_hayaku_bare, &s, "");
    let s = regex_replace_all(&re_araya, &s, "");
    let s = crate::ooc::strip_bianca_aside_blocks(&s);
    regex_replace_all(&re_think, &s, "")
}

/// Determines whether a lorebook entry reads dynamic per-turn variables or functions.
pub fn is_dynamic_lore_content(content: &str, chat_vars: &BTreeMap<String, String>) -> bool {
    let dyn_re = Regex::with_flags(
        r"\{\{(?:getvar|getchatvar|chat_index|lastmessageid|previous_chat_log|time|date|isodate|isotime|unixtime|idle_duration|idleduration|random|roll|pick|position|#if)\b",
        "i",
    )
    .expect("re");
    if dyn_re.find(content).is_some() {
        return true;
    }
    let when_head_re = Regex::with_flags(r"\{\{#when\b", "i").expect("re");
    if when_head_re.find(content).is_some() {
        let when_re = Regex::with_flags(r"\{\{#when(?:\s+|::)([^}]+)\}\}", "i").expect("re");
        let kw_or_eval = Regex::with_flags(r"\b(?:keep|eval)\b", "i").expect("re");
        let static_tok_re = Regex::with_flags(
            r"^(?:not|!|var|toggle|is|tis|isnot|vis|and|or|gt|lt|gte|lte|>=|<=|>|<|==|!=|true|false|-?\d+(?:\.\d+)?)$",
            "i",
        )
        .expect("re");
        let mut saw_when = false;
        for m in when_re.find_iter(content) {
            saw_when = true;
            let Some(range) = m.group(1) else {
                return true;
            };
            let expr = content[range].trim();
            if expr.is_empty() || kw_or_eval.find(expr).is_some() || expr.contains("{{") {
                return true;
            }
            let tokens: Vec<&str> = expr
                .split("::")
                .map(str::trim)
                .filter(|t| !t.is_empty())
                .collect();
            if tokens.is_empty() {
                return true;
            }
            for tok in tokens {
                if static_tok_re.find(tok).is_some() {
                    continue;
                }
                let stripped = tok.strip_prefix("toggle_").unwrap_or(tok);
                if chat_vars.contains_key(tok)
                    || chat_vars.contains_key(stripped)
                    || chat_vars.contains_key(&format!("toggle_{stripped}"))
                {
                    return true;
                }
            }
        }
        if !saw_when {
            return true;
        }
    }
    false
}

/// Parameters for [`evaluate_lorebook_entries`].
pub struct EvaluateLorebookParams<'a> {
    pub lore_entries: &'a [LoreEntry],
    pub chat_list: &'a [CbsChatItem],
    pub lore_depth: usize,
    pub lore_token_budget: usize,
    pub lore_recursive: bool,
    pub lore_full_word: bool,
    pub fm_index: isize,
    pub total_chat_messages: usize,
    pub disabled_lore_uids: &'a [String],
    pub enabled_module_lore_uids: &'a [String],
    pub pinned_lore_uids: &'a [String],
}

/// Runs decorator filtering, recursive keyword/regex matching, priority budget pruning,
/// and position bucketing across lorebook entries.
pub fn evaluate_lorebook_entries(
    params: &EvaluateLorebookParams<'_>,
    cbs_ctx: &mut CbsContext,
) -> LoreBuckets {
    let disabled_set: BTreeSet<&str> = params
        .disabled_lore_uids
        .iter()
        .map(String::as_str)
        .collect();
    let enabled_mod_set: BTreeSet<&str> = params
        .enabled_module_lore_uids
        .iter()
        .map(String::as_str)
        .collect();
    let pinned_set: BTreeSet<&str> = params.pinned_lore_uids.iter().map(String::as_str).collect();

    struct ParsedEntry<'a> {
        idx: usize,
        raw: &'a LoreEntry,
        dec: LoreDecorators,
        pinned: bool,
        insertorder: i64,
        priority: i64,
    }

    let msg_count = if params.total_chat_messages > 0 {
        params.total_chat_messages
    } else {
        params.chat_list.len()
    };

    let mut parsed = Vec::new();
    for (idx, raw) in params.lore_entries.iter().enumerate() {
        if !raw.enabled || raw.mode == "folder" {
            continue;
        }
        if is_module_lore_entry(raw) {
            if raw.uid.is_empty() || !enabled_mod_set.contains(raw.uid.as_str()) {
                continue;
            }
        } else if !raw.uid.is_empty() && disabled_set.contains(raw.uid.as_str()) {
            continue;
        }
        let dec = parse_lore_decorators(&raw.content);
        if dec.content.is_empty() {
            continue;
        }
        if let Some(after) = dec.activate_only_after {
            if msg_count < after {
                continue;
            }
        }
        if let Some(every) = dec.activate_only_every {
            if every > 0 && (msg_count % every != 0) {
                continue;
            }
        }
        if let Some(greet) = dec.is_greeting {
            if params.fm_index + 1 != greet {
                continue;
            }
        }
        if dec.force_state == LoreForceState::Deactivate {
            continue;
        }
        let base_order = raw.insertorder;
        let priority = dec.priority.unwrap_or(base_order);
        let pinned = !raw.uid.is_empty() && pinned_set.contains(raw.uid.as_str());
        parsed.push(ParsedEntry {
            idx,
            raw,
            dec,
            pinned,
            insertorder: base_order,
            priority,
        });
    }

    let sanitized_chat: Vec<String> = params
        .chat_list
        .iter()
        .map(|m| strip_aux_blocks_for_lore_scan(&m.content))
        .collect();
    let mut active_map: BTreeMap<usize, EvaluatedLoreItem> = BTreeMap::new();
    let mut recursive_texts: Vec<String> = Vec::new();
    let max_passes = if params.lore_recursive {
        LORE_RECURSIVE_MAX_PASSES
    } else {
        1
    };
    let default_depth = if params.lore_depth == 0 {
        DEFAULT_LORE_DEPTH
    } else {
        params.lore_depth
    };

    for pass in 0..max_passes {
        let mut added_in_pass = false;
        let recursive_chunk = if pass > 0 {
            recursive_texts.join("\n")
        } else {
            String::new()
        };

        for item in &parsed {
            if active_map.contains_key(&item.idx) {
                continue;
            }
            if pass > 0 && (item.dec.recursive == Some(false) || item.dec.no_recursive_search) {
                continue;
            }
            let raw = item.raw;
            let dec = &item.dec;
            let depth = dec.scan_depth.unwrap_or(default_depth).max(1);
            let start = sanitized_chat.len().saturating_sub(depth);
            let base_corpus = sanitized_chat[start..].join("\n");
            let corpus = if pass > 0 && !recursive_chunk.is_empty() {
                format!("{base_corpus}\n{recursive_chunk}")
            } else {
                base_corpus
            };
            let fw = dec.full_word.unwrap_or(params.lore_full_word);
            let use_regex = raw.use_regex;

            let is_always_or_pinned =
                raw.always_active || item.pinned || dec.force_state == LoreForceState::Activate;
            let mut hit = is_always_or_pinned;
            if !hit && pass == 0 && raw.key.trim().is_empty() && dec.additional_keys.is_empty() {
                hit = false;
            } else if !hit {
                let primary_keys: Vec<String> =
                    raw.key.split(',').map(ToString::to_string).collect();
                hit = matches_lore_keys(&corpus, &primary_keys, use_regex, fw, false);
                if hit && raw.selective && !raw.secondkey.trim().is_empty() {
                    let second_keys: Vec<String> =
                        raw.secondkey.split(',').map(ToString::to_string).collect();
                    hit = matches_lore_keys(&corpus, &second_keys, use_regex, fw, false);
                }
                if hit && !dec.additional_keys.is_empty() {
                    hit = matches_lore_keys(&corpus, &dec.additional_keys, use_regex, fw, false);
                }
            }
            if hit
                && !dec.exclude_keys.is_empty()
                && matches_lore_keys(&corpus, &dec.exclude_keys, use_regex, fw, false)
            {
                hit = false;
            }
            if hit
                && !dec.exclude_keys_all.is_empty()
                && matches_lore_keys(&corpus, &dec.exclude_keys_all, use_regex, fw, true)
            {
                hit = false;
            }
            if !hit {
                continue;
            }

            let eval_raw = eval_preset_cbs(&dec.content, cbs_ctx);
            let evaluated = clean_preset_prompt_text(&expand_identity_cbs(
                &eval_raw,
                &cbs_ctx.persona_name,
                &cbs_ctx.char_name,
            ));
            if evaluated.is_empty() {
                continue;
            }
            let is_static_always_active = (raw.always_active || item.pinned)
                && !is_dynamic_lore_content(&dec.content, &cbs_ctx.chat_vars);
            let comment_title = if !raw.comment.is_empty() {
                let c_eval = eval_preset_cbs(&raw.comment, cbs_ctx);
                clean_preset_prompt_text(&expand_identity_cbs(
                    &c_eval,
                    &cbs_ctx.persona_name,
                    &cbs_ctx.char_name,
                ))
            } else {
                String::new()
            };
            let formatted = if comment_title.is_empty() {
                evaluated.clone()
            } else {
                format!("[{comment_title}]\n{evaluated}")
            };

            active_map.insert(
                item.idx,
                EvaluatedLoreItem {
                    idx: item.idx,
                    insertorder: item.insertorder,
                    priority: item.priority,
                    pos: dec.pos.clone(),
                    depth: dec.depth,
                    role: dec.role.clone(),
                    is_static_always_active,
                    content: formatted,
                    raw_evaluated: evaluated.clone(),
                    title: comment_title,
                    scene_triggered: !is_always_or_pinned,
                },
            );
            added_in_pass = true;
            let allow_recursive_emit = if is_always_or_pinned {
                dec.recursive == Some(true)
            } else {
                dec.recursive != Some(false)
            };
            if allow_recursive_emit {
                recursive_texts.push(evaluated);
            }
        }
        if !added_in_pass {
            break;
        }
    }

    let mut by_priority: Vec<EvaluatedLoreItem> = active_map.into_values().collect();
    by_priority.sort_by(|a, b| b.priority.cmp(&a.priority).then_with(|| a.idx.cmp(&b.idx)));

    let budget_tokens = if params.lore_token_budget == 0 {
        DEFAULT_LORE_TOKEN_BUDGET
    } else {
        params.lore_token_budget
    };
    let max_chars = (budget_tokens * LORE_CHARS_PER_TOKEN).max(LORE_MIN_CHAR_BUDGET);
    let mut accepted = Vec::new();
    let mut seen_lore_content = BTreeSet::new();
    let mut used_chars = 0usize;

    for item in by_priority {
        let dedup_body = if item.raw_evaluated.is_empty() {
            item.content.trim()
        } else {
            item.raw_evaluated.trim()
        };
        let dedup_key = format!("{}|{}|{}|{}", item.pos, item.depth, item.role, dedup_body);
        if !dedup_body.is_empty() && seen_lore_content.contains(&dedup_key) {
            continue;
        }
        let item_utf16_len = item.content.encode_utf16().count();
        if used_chars + item_utf16_len > max_chars {
            continue;
        }
        if !dedup_body.is_empty() {
            seen_lore_content.insert(dedup_key);
        }
        used_chars += item_utf16_len;
        accepted.push(item);
    }

    accepted.sort_by(|a, b| {
        a.insertorder
            .cmp(&b.insertorder)
            .then_with(|| a.idx.cmp(&b.idx))
    });

    let mut buckets = LoreBuckets::default();
    let mut post_assistant = Vec::new();
    for item in accepted {
        let p = item.pos.as_str();
        if p == "before_desc" {
            buckets.before_desc.push(item);
        } else if p == "after_desc" {
            buckets.after_desc.push(item);
        } else if p == "personality" {
            buckets.personality.push(item);
        } else if p == "scenario" {
            buckets.scenario.push(item);
        } else if (p == "depth" && item.depth == 0)
            || p == "postEverything"
            || p == "pt_postEverything"
        {
            if item.role == "assistant" {
                post_assistant.push(item);
            } else {
                buckets.post_everything.push(item);
            }
        } else if (p == "depth" && item.depth > 0) || p == "reverse_depth" {
            buckets.depth_entries.push(item);
        } else if let Some(short_key) = p.strip_prefix("pt_") {
            buckets
                .pt_positions
                .entry(p.to_string())
                .or_default()
                .push(item.content.clone());
            if !short_key.is_empty() {
                buckets
                    .pt_positions
                    .entry(short_key.to_string())
                    .or_default()
                    .push(item.content.clone());
            }
        } else {
            buckets.normal.push(item);
        }
    }
    buckets.post_everything.extend(post_assistant);
    buckets
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_decorators_and_evaluates_recursive_lorebook() {
        let entries = vec![
            LoreEntry {
                uid: "1".into(),
                key: "dragon".into(),
                comment: "Dragon Lore".into(),
                content:
                    "@@depth 2\n@@role system\n{{char}} remembers the ancient pact of Valyria."
                        .into(),
                insertorder: 50,
                ..Default::default()
            },
            LoreEntry {
                uid: "2".into(),
                key: "Valyria".into(),
                comment: "Valyria".into(),
                content: "City of obsidian spires.".into(),
                insertorder: 100,
                ..Default::default()
            },
            LoreEntry {
                uid: "3".into(),
                key: "unused".into(),
                always_active: true,
                content: "Always active static rule for {{user}}.".into(),
                insertorder: 10,
                ..Default::default()
            },
        ];
        let chat = vec![CbsChatItem {
            role: "user".into(),
            content: "Tell me about the dragon.".into(),
            memo: None,
        }];
        let mut ctx = CbsContext {
            char_name: "Elara".into(),
            persona_name: "Minho".into(),
            ..Default::default()
        };
        let buckets = evaluate_lorebook_entries(
            &EvaluateLorebookParams {
                lore_entries: &entries,
                chat_list: &chat,
                lore_depth: 10,
                lore_token_budget: 16000,
                lore_recursive: true,
                lore_full_word: false,
                fm_index: -1,
                total_chat_messages: 1,
                disabled_lore_uids: &[],
                enabled_module_lore_uids: &[],
                pinned_lore_uids: &[],
            },
            &mut ctx,
        );
        assert_eq!(buckets.depth_entries.len(), 1);
        assert!(buckets.depth_entries[0]
            .content
            .contains("Elara remembers the ancient pact of Valyria."));
        assert_eq!(buckets.normal.len(), 2);
        assert!(buckets.normal[0].is_static_always_active);
        assert!(buckets.normal[0]
            .content
            .contains("Always active static rule for Minho."));
        assert_eq!(buckets.normal[1].title, "Valyria");
    }
}
