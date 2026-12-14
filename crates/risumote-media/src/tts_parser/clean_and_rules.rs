// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt

use std::sync::OnceLock;

use regress::Regex;
use serde_json::{json, Value};

use super::{DEFAULT_TTS_CHUNK_CHARS, THOUGHT_CLOSE_MARK, THOUGHT_OPEN_MARK};
use crate::tts_config::normalize_gender;

const MIN_RULE_CHUNK_CHARS: usize = 40;
const SPEAKER_CTX_WINDOW_CHARS: usize = 100;

fn re_entity() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::with_flags(r"&(nbsp|amp|lt|gt|quot|#39|apos);", "i").expect("entity regex")
    })
}
fn re_comment() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::with_flags(r"<!--[\s\S]*?-->", "").expect("re"))
}
fn re_style() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::with_flags(r"<style\b[^>]*>[\s\S]*?</style>", "i").expect("re"))
}
fn re_script() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::with_flags(r"<script\b[^>]*>[\s\S]*?</script>", "i").expect("re"))
}
fn re_details() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::with_flags(r"<details\b[^>]*>[\s\S]*?</details>", "i").expect("re"))
}
fn re_non_spoken() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::with_flags(r"<(?:thinking|thoughts?|think|statusdata|ooc|bianca-aside)\b[^>]*>[\s\S]*?</(?:thinking|thoughts?|think|statusdata|ooc|bianca-aside)>", "i").expect("re"))
}
fn re_inlay() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::with_flags(
            r"\{\{(?:inlay|img|asset|raw|image|audio|video)::[^{}]*\}\}",
            "i",
        )
        .expect("re")
    })
}
fn re_md_img() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::with_flags(r"!\[[^\]]*\]\([^)]*\)", "").expect("re"))
}
fn re_md_link() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::with_flags(r"\[([^\]]+)\]\((?:https?://|data:)[^)]+\)", "i").expect("re")
    })
}
fn re_i_em() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::with_flags(r"<\s*(?:i|em)\b[^>]*>([\s\S]*?)<\s*/\s*(?:i|em)\s*>", "i").expect("re")
    })
}
fn re_any_tag() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::with_flags(r"<[^>]+>", "").expect("re"))
}
fn re_br() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::with_flags(r"<\s*br\s*/?>", "i").expect("re"))
}
fn re_block_end() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::with_flags(r"<\s*/\s*(?:p|div|li|blockquote|h[1-6]|tr)\s*>", "i").expect("re")
    })
}
fn re_code_fence() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::with_flags(r"```[\s\S]*?```", "").expect("re"))
}
fn re_code_inline() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::with_flags(r"`([^`]+)`", "").expect("re"))
}
fn re_heading() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::with_flags(r"^\s{0,3}#{1,6}\s+", "m").expect("re"))
}
fn re_hr() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::with_flags(r"^\s*[-*_]{3,}\s*$", "m").expect("re"))
}
fn re_bold_3() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::with_flags(r"\*\*\*([^*]+)\*\*\*", "").expect("re"))
}
fn re_bold_2() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::with_flags(r"\*\*([^*]+)\*\*", "").expect("re"))
}
fn re_under_2() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::with_flags(r"__([^_]+)__", "").expect("re"))
}
fn re_spaces() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::with_flags(r"[ \t\r]+", "").expect("re"))
}
fn re_newlines() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::with_flags(r"\n{3,}", "").expect("re"))
}
fn re_sent() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::with_flags(r"(?<=[.!?…。！？\n])\s+", "").expect("re"))
}
fn re_comma() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::with_flags(r"(?<=[,;，；])\s+", "").expect("re"))
}
fn re_prefix() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::with_flags(
            r"(?:^|\n)\s*(?:\[([^\[\]\n]{1,32})\]|([^\s:\n]{1,32}))\s*:\s*$",
            "",
        )
        .expect("prefix re")
    })
}

pub(super) fn tail_chars(s: &str, max_chars: usize) -> &str {
    let total = s.chars().count();
    if total <= max_chars {
        return s;
    }
    let skip = total - max_chars;
    match s.char_indices().nth(skip) {
        Some((idx, _)) => &s[idx..],
        None => s,
    }
}

pub(super) fn regex_replace_all<F>(re: &Regex, input: &str, mut replacer: F) -> String
where
    F: FnMut(&regress::Match, &str) -> String,
{
    let mut out = String::with_capacity(input.len());
    let mut last_end = 0;
    for m in re.find_iter(input) {
        if m.start() < last_end {
            continue;
        }
        out.push_str(&input[last_end..m.start()]);
        out.push_str(&replacer(&m, input));
        last_end = m.end();
    }
    out.push_str(&input[last_end..]);
    out
}

pub fn decode_basic_entities(s: &str) -> String {
    let re = re_entity();
    regex_replace_all(re, s, |m, src| {
        let code = m
            .group(1)
            .and_then(|r| src.get(r))
            .unwrap_or("")
            .to_ascii_lowercase();
        match code.as_str() {
            "nbsp" => " ".to_string(),
            "amp" => "&".to_string(),
            "lt" => "<".to_string(),
            "gt" => ">".to_string(),
            "quot" => "\"".to_string(),
            "#39" | "apos" => "'".to_string(),
            _ => src[m.range()].to_string(),
        }
    })
}

/// Strip RisuAI inlay/image tokens, HTML, and markdown while preserving `<i>`/`<em>` thought spans.
pub fn clean_text_for_tts(raw_text: &str, raw_html: &str) -> String {
    let mut src = raw_text.trim().to_string();
    let html_trimmed = raw_html.trim();
    if src.is_empty() && !html_trimmed.is_empty() {
        src = html_trimmed.to_string();
    }
    if src.is_empty() {
        return String::new();
    }

    let re_comment = re_comment();
    let re_style = re_style();
    let re_script = re_script();
    let re_details = re_details();
    let re_non_spoken_blocks = re_non_spoken();
    let re_inlay = re_inlay();
    let re_md_img = re_md_img();
    let re_md_link = re_md_link();

    src = regex_replace_all(re_comment, &src, |_, _| " ".into());
    src = regex_replace_all(re_style, &src, |_, _| " ".into());
    src = regex_replace_all(re_script, &src, |_, _| " ".into());
    src = regex_replace_all(re_details, &src, |_, _| " ".into());
    src = regex_replace_all(re_non_spoken_blocks, &src, |_, _| " ".into());
    src = regex_replace_all(re_inlay, &src, |_, _| " ".into());
    src = regex_replace_all(re_md_img, &src, |_, _| " ".into());
    src = regex_replace_all(re_md_link, &src, |m, s| {
        m.group(1).and_then(|r| s.get(r)).unwrap_or("").to_string()
    });

    let re_i_em = re_i_em();
    let re_any_tag = re_any_tag();
    src = regex_replace_all(re_i_em, &src, |m, s| {
        let inner = m.group(1).and_then(|r| s.get(r)).unwrap_or("");
        let stripped = regex_replace_all(re_any_tag, inner, |_, _| " ".into());
        let trimmed = stripped.trim();
        if trimmed.is_empty() {
            " ".to_string()
        } else {
            format!(" {THOUGHT_OPEN_MARK}{trimmed}{THOUGHT_CLOSE_MARK} ")
        }
    });

    let re_br = re_br();
    let re_block_end = re_block_end();
    src = regex_replace_all(re_br, &src, |_, _| "\n".into());
    src = regex_replace_all(re_block_end, &src, |_, _| "\n".into());
    src = regex_replace_all(re_any_tag, &src, |_, _| " ".into());

    src = decode_basic_entities(&src);

    let re_code_fence = re_code_fence();
    let re_code_inline = re_code_inline();
    let re_heading = re_heading();
    let re_hr = re_hr();
    let re_bold_3 = re_bold_3();
    let re_bold_2 = re_bold_2();
    let re_under_2 = re_under_2();
    let re_spaces = re_spaces();
    let re_newlines = re_newlines();

    src = regex_replace_all(re_code_fence, &src, |_, _| " ".into());
    src = regex_replace_all(re_code_inline, &src, |m, s| {
        m.group(1).and_then(|r| s.get(r)).unwrap_or("").to_string()
    });
    src = regex_replace_all(re_heading, &src, |_, _| String::new());
    src = regex_replace_all(re_hr, &src, |_, _| "\n".into());
    src = regex_replace_all(re_bold_3, &src, |m, s| {
        m.group(1).and_then(|r| s.get(r)).unwrap_or("").to_string()
    });
    src = regex_replace_all(re_bold_2, &src, |m, s| {
        m.group(1).and_then(|r| s.get(r)).unwrap_or("").to_string()
    });
    src = regex_replace_all(re_under_2, &src, |m, s| {
        m.group(1).and_then(|r| s.get(r)).unwrap_or("").to_string()
    });
    src = regex_replace_all(re_spaces, &src, |_, _| " ".into());
    src = regex_replace_all(re_newlines, &src, |_, _| "\n\n".into());

    src.trim().to_string()
}

pub fn is_speakable_text(text: &str) -> bool {
    text.chars().any(char::is_alphanumeric)
}

pub fn split_long_text_chunks(text: &str, max_chars: usize) -> Vec<String> {
    let s = text.trim();
    if s.is_empty() {
        return Vec::new();
    }
    let max_c = if max_chars == 0 {
        DEFAULT_TTS_CHUNK_CHARS
    } else {
        max_chars
    };
    if s.chars().count() <= max_c {
        return vec![s.to_string()];
    }

    let re_sent = re_sent();
    let re_comma = re_comma();

    let split_by_re = |re: &Regex, input: &str| -> Vec<String> {
        let mut parts = Vec::new();
        let mut last = 0;
        for m in re.find_iter(input) {
            if m.start() < last {
                continue;
            }
            let piece = input[last..m.start()].trim();
            if !piece.is_empty() {
                parts.push(piece.to_string());
            }
            last = m.end();
        }
        let tail = input[last..].trim();
        if !tail.is_empty() {
            parts.push(tail.to_string());
        }
        parts
    };

    let mut out = Vec::new();
    let mut buf = String::new();
    let mut buf_len = 0usize;

    for part in split_by_re(re_sent, s) {
        let p_len = part.chars().count();
        if buf.is_empty() {
            if p_len <= max_c {
                buf = part;
                buf_len = p_len;
            } else {
                let mut sub_buf = String::new();
                let mut sub_len = 0usize;
                for sp in split_by_re(re_comma, &part) {
                    let sp_len = sp.chars().count();
                    if sub_buf.is_empty() {
                        if sp_len <= max_c {
                            sub_buf = sp;
                            sub_len = sp_len;
                        } else {
                            let chars: Vec<char> = sp.chars().collect();
                            for chunk in chars.chunks(max_c) {
                                let t: String = chunk.iter().collect();
                                let trimmed = t.trim();
                                if !trimmed.is_empty() {
                                    out.push(trimmed.to_string());
                                }
                            }
                        }
                    } else if sub_len + 1 + sp_len <= max_c {
                        sub_buf.push(' ');
                        sub_buf.push_str(&sp);
                        sub_len += 1 + sp_len;
                    } else {
                        out.push(sub_buf);
                        sub_buf = sp;
                        sub_len = sp_len;
                    }
                }
                if !sub_buf.is_empty() {
                    buf = sub_buf;
                    buf_len = sub_len;
                }
            }
        } else if buf_len + 1 + p_len <= max_c {
            buf.push(' ');
            buf.push_str(&part);
            buf_len += 1 + p_len;
        } else {
            out.push(buf);
            if p_len <= max_c {
                buf = part;
                buf_len = p_len;
            } else {
                buf = String::new();
                buf_len = 0;
                out.extend(split_long_text_chunks(&part, max_c));
            }
        }
    }

    if !buf.is_empty() {
        out.push(buf);
    }
    out.into_iter().filter(|x| !x.is_empty()).collect()
}

fn find_character_in_context(context_text: &str, characters: &[Value]) -> Option<(String, String)> {
    if context_text.is_empty() || characters.is_empty() {
        return None;
    }
    let lower_ctx = context_text.to_lowercase();
    let mut best: Option<(usize, String, String)> = None;
    for ch in characters {
        let Some(name) = ch
            .get("name")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        let gender = normalize_gender(
            ch.get("gender")
                .and_then(Value::as_str)
                .unwrap_or("neutral"),
        );
        let mut names = vec![name];
        if let Some(aliases) = ch.get("aliases").and_then(Value::as_array) {
            for al in aliases {
                if let Some(s) = al.as_str() {
                    if !s.is_empty() {
                        names.push(s);
                    }
                }
            }
        }
        for n in names {
            let needle = n.trim().to_lowercase();
            if needle.is_empty() {
                continue;
            }
            if let Some(pos) = lower_ctx.rfind(&needle) {
                let take = match &best {
                    None => true,
                    Some((prev_pos, _, _)) => pos >= *prev_pos,
                };
                if take {
                    best = Some((pos, name.to_string(), gender.to_string()));
                }
            }
        }
    }
    best.map(|(_, n, g)| (n, g))
}

#[derive(Debug, Clone)]
pub struct RuleParseOptions {
    pub html: String,
    pub role: String,
    pub char_name: String,
    pub persona_name: String,
    pub characters: Vec<Value>,
    pub max_chunk_chars: usize,
}

impl Default for RuleParseOptions {
    fn default() -> Self {
        Self {
            html: String::new(),
            role: "char".to_string(),
            char_name: "Character".to_string(),
            persona_name: "나".to_string(),
            characters: Vec::new(),
            max_chunk_chars: 260,
        }
    }
}

fn infer_speaker_from_context(
    preceding_text: &str,
    explicit_speaker: &str,
    opts: &RuleParseOptions,
) -> (String, String) {
    let default_speaker = if opts.role.trim().eq_ignore_ascii_case("user") {
        let p = opts.persona_name.trim();
        if p.is_empty() {
            "나"
        } else {
            p
        }
    } else {
        let c = opts.char_name.trim();
        if c.is_empty() {
            "Character"
        } else {
            c
        }
    };

    if !explicit_speaker.is_empty() {
        if let Some((sp, gen)) = find_character_in_context(explicit_speaker, &opts.characters) {
            return (sp, gen);
        }
        return (explicit_speaker.to_string(), "neutral".to_string());
    }

    let tail = tail_chars(preceding_text, SPEAKER_CTX_WINDOW_CHARS);
    if let Some((sp, gen)) = find_character_in_context(tail, &opts.characters) {
        return (sp, gen);
    }
    if let Some((sp, gen)) = find_character_in_context(default_speaker, &opts.characters) {
        return (sp, gen);
    }
    (default_speaker.to_string(), "neutral".to_string())
}

struct SpanToken {
    start: usize,
    end: usize,
    inner: String,
    kind: &'static str,
}

fn find_next_span_token(text: &str, start_byte: usize) -> Option<SpanToken> {
    let slice = text.get(start_byte..)?;
    for (rel_i, ch) in slice.char_indices() {
        let abs_i = start_byte + rel_i;
        let after_ch = abs_i + ch.len_utf8();

        // 1) Preserved <i>/<em> thought marker
        if ch == THOUGHT_OPEN_MARK {
            if let Some(rel_close) = text[after_ch..].find(THOUGHT_CLOSE_MARK) {
                if rel_close > 0 {
                    let close_abs = after_ch + rel_close;
                    return Some(SpanToken {
                        start: abs_i,
                        end: close_abs + THOUGHT_CLOSE_MARK.len_utf8(),
                        inner: text[after_ch..close_abs].to_string(),
                        kind: "thought",
                    });
                }
            }
        }

        // 2) Dialogue quotes
        if ch == '"' || ch == '“' || ch == '「' {
            let close_ch = match ch {
                '“' => '”',
                '「' => '」',
                _ => '"',
            };
            if let Some(rel_close) = text[after_ch..].find(close_ch) {
                let close_abs = after_ch + rel_close;
                return Some(SpanToken {
                    start: abs_i,
                    end: close_abs + close_ch.len_utf8(),
                    inner: text[after_ch..close_abs].to_string(),
                    kind: "dialogue",
                });
            }
        }

        // 3) Unicode single quotes
        if ch == '‘' || ch == '『' {
            let close_ch = if ch == '‘' { '’' } else { '』' };
            if let Some(rel_close) = text[after_ch..].find(close_ch) {
                let close_abs = after_ch + rel_close;
                return Some(SpanToken {
                    start: abs_i,
                    end: close_abs + close_ch.len_utf8(),
                    inner: text[after_ch..close_abs].to_string(),
                    kind: "thought",
                });
            }
        }

        // 3b) ASCII single quote (guarded against contractions like don't / I'm / Elena's)
        if ch == '\'' {
            let prev_is_alnum = text[..abs_i]
                .chars()
                .next_back()
                .is_some_and(|c| c.is_ascii_alphanumeric());
            if prev_is_alnum {
                continue;
            }
            let mut search_from = after_ch;
            while search_from < text.len() {
                let Some(rel_close) = text[search_from..].find('\'') else {
                    break;
                };
                let close_abs = search_from + rel_close;
                let next_is_alnum = text[close_abs + 1..]
                    .chars()
                    .next()
                    .is_some_and(|c| c.is_ascii_alphanumeric());
                if next_is_alnum {
                    search_from = close_abs + 1;
                    continue;
                }
                if close_abs > after_ch {
                    return Some(SpanToken {
                        start: abs_i,
                        end: close_abs + 1,
                        inner: text[after_ch..close_abs].to_string(),
                        kind: "thought",
                    });
                }
                break;
            }
        }

        // 4) Asterisk thought/emphasis spans: *...*
        if ch == '*' {
            let next_ch = text[after_ch..].chars().next();
            if next_ch.is_some_and(|c| !c.is_whitespace() && c != '*') {
                if let Some(rel_close) = text[after_ch..].find('*') {
                    if rel_close > 0 {
                        let inner = &text[after_ch..after_ch + rel_close];
                        if !inner.contains("\n\n") && is_speakable_text(inner) {
                            return Some(SpanToken {
                                start: abs_i,
                                end: after_ch + rel_close + 1,
                                inner: inner.to_string(),
                                kind: "thought",
                            });
                        }
                    }
                }
            }
        }
    }
    None
}

pub(super) fn strip_thought_markers(s: &str) -> String {
    s.chars()
        .filter(|&c| c != THOUGHT_OPEN_MARK && c != THOUGHT_CLOSE_MARK)
        .collect()
}

pub fn parse_segments_rule_based(raw_text: &str, opts: &RuleParseOptions) -> Vec<Value> {
    let cleaned = clean_text_for_tts(raw_text, &opts.html);
    if cleaned.is_empty() {
        return Vec::new();
    }
    let max_chunk = if opts.max_chunk_chars > MIN_RULE_CHUNK_CHARS {
        opts.max_chunk_chars
    } else {
        DEFAULT_TTS_CHUNK_CHARS
    };

    let re_prefix = re_prefix();

    #[derive(Clone)]
    struct RawSeg {
        kind: &'static str,
        speaker: String,
        gender: String,
        tone: &'static str,
        text: String,
    }

    let mut raw_segments: Vec<RawSeg> = Vec::new();
    let mut cursor = 0usize;

    while cursor < cleaned.len() {
        let Some(tok) = find_next_span_token(&cleaned, cursor) else {
            let tail = strip_thought_markers(&cleaned[cursor..]).trim().to_string();
            if is_speakable_text(&tail) {
                raw_segments.push(RawSeg {
                    kind: "narration",
                    speaker: "Narrator".into(),
                    gender: "neutral".into(),
                    tone: "",
                    text: tail,
                });
            }
            break;
        };

        let mut pre = strip_thought_markers(&cleaned[cursor..tok.start]);
        let mut explicit_speaker = String::new();
        if let Some(m) = re_prefix.find(&pre) {
            explicit_speaker = m
                .group(1)
                .or_else(|| m.group(2))
                .and_then(|r| pre.get(r))
                .unwrap_or("")
                .trim()
                .to_string();
            pre.truncate(pre.len() - m.range().len());
        }

        let pre_trimmed = pre.trim();
        if is_speakable_text(pre_trimmed) {
            raw_segments.push(RawSeg {
                kind: "narration",
                speaker: "Narrator".into(),
                gender: "neutral".into(),
                tone: "",
                text: pre_trimmed.to_string(),
            });
        }

        let inner_text = strip_thought_markers(&tok.inner).trim().to_string();
        if is_speakable_text(&inner_text) {
            let ctx_window = if !pre_trimmed.is_empty() {
                pre_trimmed
            } else {
                raw_segments.last().map(|s| s.text.as_str()).unwrap_or("")
            };
            let (speaker, gender) = infer_speaker_from_context(ctx_window, &explicit_speaker, opts);
            raw_segments.push(RawSeg {
                kind: tok.kind,
                speaker,
                gender,
                tone: if tok.kind == "thought" {
                    "whispering"
                } else {
                    ""
                },
                text: inner_text,
            });
        }
        cursor = tok.end;
    }

    let mut out = Vec::new();
    for seg in raw_segments {
        for part in split_long_text_chunks(&seg.text, max_chunk) {
            if !is_speakable_text(&part) {
                continue;
            }
            out.push(json!({
                "kind": seg.kind,
                "speaker": seg.speaker,
                "gender": seg.gender,
                "tone": seg.tone,
                "text": part,
            }));
        }
    }
    out
}
