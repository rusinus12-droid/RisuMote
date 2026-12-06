// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! TTS text cleaning, dialogue/thought/narration segmentation, LLM Script Director,
//! character profile merging, and voice resolution.

use std::collections::HashSet;

use regress::Regex;
use serde_json::{json, Value};

use crate::tts_config::{
    build_tts_bot_key, build_tts_bot_key_str, clamp_chars, clamp_f64, normalize_character_voice,
    normalize_gender, normalize_kind, normalize_speech_tags_by_model, normalize_tts_config,
    resolve_tts_speech_model_spec, sanitize_model_tone_tag, val_f64, val_str, SpeechModelSpec,
    VALID_SPEECH_MODEL_SPEC_IDS,
};

pub const THOUGHT_OPEN_MARK: char = '\u{E000}';
pub const THOUGHT_CLOSE_MARK: char = '\u{E001}';

fn tail_chars(s: &str, max_chars: usize) -> &str {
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

fn regex_replace_all<F>(re: &Regex, input: &str, mut replacer: F) -> String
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
    let re = Regex::with_flags(r"&(nbsp|amp|lt|gt|quot|#39|apos);", "i").expect("entity regex");
    regex_replace_all(&re, s, |m, src| {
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

    let re_comment = Regex::with_flags(r"<!--[\s\S]*?-->", "").expect("re");
    let re_style = Regex::with_flags(r"<style\b[^>]*>[\s\S]*?</style>", "i").expect("re");
    let re_script = Regex::with_flags(r"<script\b[^>]*>[\s\S]*?</script>", "i").expect("re");
    let re_details = Regex::with_flags(r"<details\b[^>]*>[\s\S]*?</details>", "i").expect("re");
    let re_non_spoken_blocks = Regex::with_flags(
        r"<(?:thinking|thoughts?|think|statusdata|ooc)\b[^>]*>[\s\S]*?</(?:thinking|thoughts?|think|statusdata|ooc)>",
        "i",
    )
    .expect("re");
    let re_inlay = Regex::with_flags(
        r"\{\{(?:inlay|img|asset|raw|image|audio|video)::[^{}]*\}\}",
        "i",
    )
    .expect("re");
    let re_md_img = Regex::with_flags(r"!\[[^\]]*\]\([^)]*\)", "").expect("re");
    let re_md_link =
        Regex::with_flags(r"\[([^\]]+)\]\((?:https?://|data:)[^)]+\)", "i").expect("re");

    src = regex_replace_all(&re_comment, &src, |_, _| " ".into());
    src = regex_replace_all(&re_style, &src, |_, _| " ".into());
    src = regex_replace_all(&re_script, &src, |_, _| " ".into());
    src = regex_replace_all(&re_details, &src, |_, _| " ".into());
    src = regex_replace_all(&re_non_spoken_blocks, &src, |_, _| " ".into());
    src = regex_replace_all(&re_inlay, &src, |_, _| " ".into());
    src = regex_replace_all(&re_md_img, &src, |_, _| " ".into());
    src = regex_replace_all(&re_md_link, &src, |m, s| {
        m.group(1).and_then(|r| s.get(r)).unwrap_or("").to_string()
    });

    let re_i_em =
        Regex::with_flags(r"<\s*(?:i|em)\b[^>]*>([\s\S]*?)<\s*/\s*(?:i|em)\s*>", "i").expect("re");
    let re_any_tag = Regex::with_flags(r"<[^>]+>", "").expect("re");
    src = regex_replace_all(&re_i_em, &src, |m, s| {
        let inner = m.group(1).and_then(|r| s.get(r)).unwrap_or("");
        let stripped = regex_replace_all(&re_any_tag, inner, |_, _| " ".into());
        let trimmed = stripped.trim();
        if trimmed.is_empty() {
            " ".to_string()
        } else {
            format!(" {THOUGHT_OPEN_MARK}{trimmed}{THOUGHT_CLOSE_MARK} ")
        }
    });

    let re_br = Regex::with_flags(r"<\s*br\s*/?>", "i").expect("re");
    let re_block_end =
        Regex::with_flags(r"<\s*/\s*(?:p|div|li|blockquote|h[1-6]|tr)\s*>", "i").expect("re");
    src = regex_replace_all(&re_br, &src, |_, _| "\n".into());
    src = regex_replace_all(&re_block_end, &src, |_, _| "\n".into());
    src = regex_replace_all(&re_any_tag, &src, |_, _| " ".into());

    src = decode_basic_entities(&src);

    let re_code_fence = Regex::with_flags(r"```[\s\S]*?```", "").expect("re");
    let re_code_inline = Regex::with_flags(r"`([^`]+)`", "").expect("re");
    let re_heading = Regex::with_flags(r"^\s{0,3}#{1,6}\s+", "m").expect("re");
    let re_hr = Regex::with_flags(r"^\s*[-*_]{3,}\s*$", "m").expect("re");
    let re_bold_3 = Regex::with_flags(r"\*\*\*([^*]+)\*\*\*", "").expect("re");
    let re_bold_2 = Regex::with_flags(r"\*\*([^*]+)\*\*", "").expect("re");
    let re_under_2 = Regex::with_flags(r"__([^_]+)__", "").expect("re");
    let re_spaces = Regex::with_flags(r"[ \t\r]+", "").expect("re");
    let re_newlines = Regex::with_flags(r"\n{3,}", "").expect("re");

    src = regex_replace_all(&re_code_fence, &src, |_, _| " ".into());
    src = regex_replace_all(&re_code_inline, &src, |m, s| {
        m.group(1).and_then(|r| s.get(r)).unwrap_or("").to_string()
    });
    src = regex_replace_all(&re_heading, &src, |_, _| String::new());
    src = regex_replace_all(&re_hr, &src, |_, _| "\n".into());
    src = regex_replace_all(&re_bold_3, &src, |m, s| {
        m.group(1).and_then(|r| s.get(r)).unwrap_or("").to_string()
    });
    src = regex_replace_all(&re_bold_2, &src, |m, s| {
        m.group(1).and_then(|r| s.get(r)).unwrap_or("").to_string()
    });
    src = regex_replace_all(&re_under_2, &src, |m, s| {
        m.group(1).and_then(|r| s.get(r)).unwrap_or("").to_string()
    });
    src = regex_replace_all(&re_spaces, &src, |_, _| " ".into());
    src = regex_replace_all(&re_newlines, &src, |_, _| "\n\n".into());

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
    let max_c = if max_chars == 0 { 260 } else { max_chars };
    if s.chars().count() <= max_c {
        return vec![s.to_string()];
    }

    let re_sent = Regex::with_flags(r"(?<=[.!?…。！？\n])\s+", "").expect("re");
    let re_comma = Regex::with_flags(r"(?<=[,;，；])\s+", "").expect("re");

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

    for part in split_by_re(&re_sent, s) {
        let p_len = part.chars().count();
        if buf.is_empty() {
            if p_len <= max_c {
                buf = part;
                buf_len = p_len;
            } else {
                let mut sub_buf = String::new();
                let mut sub_len = 0usize;
                for sp in split_by_re(&re_comma, &part) {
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

    let tail = tail_chars(preceding_text, 100);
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

fn strip_thought_markers(s: &str) -> String {
    s.chars()
        .filter(|&c| c != THOUGHT_OPEN_MARK && c != THOUGHT_CLOSE_MARK)
        .collect()
}

pub fn parse_segments_rule_based(raw_text: &str, opts: &RuleParseOptions) -> Vec<Value> {
    let cleaned = clean_text_for_tts(raw_text, &opts.html);
    if cleaned.is_empty() {
        return Vec::new();
    }
    let max_chunk = if opts.max_chunk_chars > 40 {
        opts.max_chunk_chars
    } else {
        260
    };

    let re_prefix = Regex::with_flags(
        r"(?:^|\n)\s*(?:\[([^\[\]\n]{1,32})\]|([^\s:\n]{1,32}))\s*:\s*$",
        "",
    )
    .expect("prefix re");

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

fn format_saved_profile_hint(c: &Value, model_spec: &SpeechModelSpec) -> String {
    let name = c.get("name").and_then(Value::as_str).unwrap_or("");
    let gender = c.get("gender").and_then(Value::as_str).unwrap_or("neutral");
    let alias_list: Vec<&str> = c
        .get("aliases")
        .and_then(Value::as_array)
        .map(|arr| arr.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    let alias_part = if alias_list.is_empty() {
        String::new()
    } else {
        format!(" (aliases: {})", alias_list.join(", "))
    };
    let mut bits = vec![format!("- {name}{alias_part} [gender: {gender}]")];
    if let Some(p) = c
        .get("personality")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
    {
        bits.push(format!("personality: {p}"));
    }
    if let Some(s) = c
        .get("speechStyle")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
    {
        bits.push(format!("speechStyle: {s}"));
    }
    let model_tags = c
        .get("speechTagsByModel")
        .and_then(|m| m.get(model_spec.id));
    if model_spec.delivery_mode == "instruction" {
        let d_instr = model_tags
            .and_then(|m| m.get("dialogueInstruction"))
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .or_else(|| c.get("dialogueInstruction").and_then(Value::as_str))
            .unwrap_or("");
        let t_instr = model_tags
            .and_then(|m| m.get("thoughtInstruction"))
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .or_else(|| c.get("thoughtInstruction").and_then(Value::as_str))
            .unwrap_or("");
        if !d_instr.is_empty() {
            bits.push(format!("dialogueInstruction: {d_instr}"));
        }
        if !t_instr.is_empty() {
            bits.push(format!("thoughtInstruction: {t_instr}"));
        }
    } else {
        let d_tag = model_tags
            .and_then(|m| m.get("dialogueTag"))
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .or_else(|| c.get("dialogueToneTag").and_then(Value::as_str))
            .unwrap_or("");
        let t_tag = model_tags
            .and_then(|m| m.get("thoughtTag"))
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .or_else(|| c.get("thoughtToneTag").and_then(Value::as_str))
            .unwrap_or("");
        if !d_tag.is_empty() {
            bits.push(format!("dialogueTag: {d_tag}"));
        }
        if !t_tag.is_empty() {
            bits.push(format!("thoughtTag: {t_tag}"));
        }
    }
    bits.join(" | ")
}

pub struct DirectorPromptOptions<'a> {
    pub role: &'a str,
    pub char_name: &'a str,
    pub persona_name: &'a str,
    pub characters: &'a [Value],
    pub model_spec: &'a SpeechModelSpec,
    pub bot_context: Option<&'a Value>,
}

pub fn build_script_director_messages(
    clean_text: &str,
    opts: &DirectorPromptOptions<'_>,
) -> Vec<Value> {
    let cast_lines: Vec<String> = opts
        .characters
        .iter()
        .filter(|c| {
            c.get("name")
                .and_then(Value::as_str)
                .is_some_and(|s| !s.is_empty())
        })
        .map(|c| format_saved_profile_hint(c, opts.model_spec))
        .collect();
    let cast_hint = if cast_lines.is_empty() {
        "Saved Bot Character Speech Profiles: (none saved yet — analyze speakers from text/context and emit characterProfiles)".to_string()
    } else {
        format!(
            "Saved Bot Character Speech Profiles:\n{}",
            cast_lines.join("\n")
        )
    };

    let mut ctx_bits = Vec::new();
    if let Some(bc) = opts.bot_context {
        if let Some(desc) = bc
            .get("desc")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            ctx_bits.push(format!(
                "Character Sheet Summary:\n{}",
                clamp_chars(desc, 700)
            ));
        }
        if let Some(lore) = bc
            .get("loreSummary")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            ctx_bits.push(format!("World/Cast Notes:\n{}", clamp_chars(lore, 700)));
        }
    }
    let bot_ctx_block = if ctx_bits.is_empty() {
        String::new()
    } else {
        format!("{}\n\n", ctx_bits.join("\n\n"))
    };

    let rec_hint = if opts.model_spec.recommended_tags.is_empty() {
        String::new()
    } else {
        format!(
            "Recommended tags for {}: {}",
            opts.model_spec.id,
            opts.model_spec.recommended_tags.join(", ")
        )
    };
    let is_user = opts.role.trim().eq_ignore_ascii_case("user");
    let fallback_sp = if is_user {
        opts.persona_name
    } else {
        opts.char_name
    };

    let mut sys_lines = vec![
        "You are an advanced TTS Script Director & Character Voice Profiler for a roleplay/novel reader.".to_string(),
        "Analyze each speaking character's personality, temperament, speech habits, and situational emotion, then split the input message into ordered voice-acting segments.".to_string(),
        format!("Active Speech Model: {}", opts.model_spec.label),
        format!("Model Tag Specification: {}", opts.model_spec.llm_guide),
    ];
    if !rec_hint.is_empty() {
        sys_lines.push(rec_hint);
    }
    sys_lines.extend([
        "Output ONLY valid JSON matching:".to_string(),
        "{\"characterProfiles\":[{\"name\":\"string\",\"aliases\":[\"string\"],\"gender\":\"female\"|\"male\"|\"neutral\",\"personality\":\"short personality traits\",\"speechStyle\":\"voice cadence & speaking style\",\"dialogueTag\":\"model-appropriate default dialogue cue\",\"thoughtTag\":\"model-appropriate default inner-thought cue\",\"dialogueInstruction\":\"voice acting direction for dialogue\",\"thoughtInstruction\":\"voice acting direction for inner thought\"}],\"segments\":[{\"kind\":\"narration\"|\"dialogue\"|\"thought\",\"speaker\":\"string\",\"gender\":\"female\"|\"male\"|\"neutral\",\"tone\":\"string\",\"instruction\":\"string\",\"text\":\"string\"}]}".to_string(),
        "Rules:".to_string(),
        "1. Preserve the exact original text in chronological order without summarizing, translating, or dropping words.".to_string(),
        "2. Strip surrounding quotation marks (\"\", “”, 「」, '', ‘’, 『』, **) AND strip any inline [tag] or (tag) markers from `text`.".to_string(),
        "3. Classify `kind` strictly:".to_string(),
        "   - \"dialogue\": spoken lines aloud (\"...\", “...”, 「...」)".to_string(),
        "   - \"thought\": silent inner thoughts/monologue ('...', ‘...’, 『...』, *...*, or clear internal thoughts)".to_string(),
        "   - \"narration\": descriptive prose and action beats".to_string(),
        format!("4. Set `speaker` to \"Narrator\" for narration. For dialogue/thought, match the exact Saved Bot Character Speech Profile `name` when speaking, otherwise infer the true character name (fallback: \"{fallback_sp}\"). Never use \"Narrator\" as a character."),
        "5. Set `gender` to \"female\", \"male\", or \"neutral\" consistently with the character's profile and context.".to_string(),
        "6. Tailor `tone` and `instruction` for each segment to BOTH the character's underlying personality AND the line's momentary emotion, strictly following the Active Speech Model specification above.".to_string(),
        "7. In `characterProfiles`, include every distinct speaking character (excluding \"Narrator\") who speaks/thinks in the message, with concise `personality`, `speechStyle`, and model-appropriate default speech tags/instructions so their profile can be saved for this bot.".to_string(),
        "8. Do NOT output markdown fences or any commentary outside the JSON object.".to_string(),
    ]);

    let role_line = if is_user {
        format!("Message Role: user ({})", opts.persona_name)
    } else {
        format!("Message Role: assistant ({})", opts.char_name)
    };
    let user_prompt =
        format!("{role_line}\n\n{cast_hint}\n\n{bot_ctx_block}Input Text:\n{clean_text}");

    vec![
        json!({ "role": "system", "content": sys_lines.join("\n") }),
        json!({ "role": "user", "content": user_prompt }),
    ]
}

pub fn extract_json_payload(raw_output: &str) -> Result<Value, String> {
    let mut s = raw_output.trim().to_string();
    if s.is_empty() {
        return Err("LLM 대본 분석 응답이 비어 있습니다.".to_string());
    }
    let re_fence = Regex::with_flags(r"```(?:json)?\s*([\s\S]*?)```", "i").expect("re");
    if let Some(m) = re_fence.find(&s) {
        if let Some(inner) = m.group(1).and_then(|r| s.get(r)) {
            s = inner.trim().to_string();
        }
    }
    if let Ok(v) = serde_json::from_str::<Value>(&s) {
        return Ok(v);
    }
    if let (Some(fo), Some(lo)) = (s.find('{'), s.rfind('}')) {
        if lo > fo {
            if let Ok(v) = serde_json::from_str::<Value>(&s[fo..=lo]) {
                return Ok(v);
            }
        }
    }
    if let (Some(fa), Some(la)) = (s.find('['), s.rfind(']')) {
        if la > fa {
            if let Ok(v) = serde_json::from_str::<Value>(&s[fa..=la]) {
                return Ok(v);
            }
        }
    }
    Err("LLM 대본 분석 JSON 파싱에 실패했습니다.".to_string())
}

fn normalize_model_character_profile_draft(
    raw: &Value,
    model_spec: Option<&SpeechModelSpec>,
    idx: usize,
) -> Option<Value> {
    let obj = raw.as_object()?;
    let name = val_str(obj.get("name")).trim().to_string();
    if name.is_empty() || name.eq_ignore_ascii_case("narrator") {
        return None;
    }
    let spec_id = model_spec
        .map(|s| s.id)
        .filter(|id| VALID_SPEECH_MODEL_SPEC_IDS.contains(id))
        .unwrap_or("fish_s2");
    let d_tag_raw = val_str(
        obj.get("dialogueTag")
            .or_else(|| obj.get("dialogueToneTag")),
    );
    let t_tag_raw = val_str(obj.get("thoughtTag").or_else(|| obj.get("thoughtToneTag")));
    let is_inline = model_spec.is_some_and(|s| s.delivery_mode == "inline_tag");
    let d_tag = if is_inline {
        sanitize_model_tone_tag(&d_tag_raw, model_spec)
    } else {
        clamp_chars(d_tag_raw.trim(), 60)
    };
    let t_tag = if is_inline {
        sanitize_model_tone_tag(&t_tag_raw, model_spec)
    } else {
        clamp_chars(t_tag_raw.trim(), 60)
    };
    let d_instr = clamp_chars(val_str(obj.get("dialogueInstruction")).trim(), 260);
    let t_instr = clamp_chars(val_str(obj.get("thoughtInstruction")).trim(), 260);

    let mut speech_tags_by_model = normalize_speech_tags_by_model(obj.get("speechTagsByModel"))
        .as_object()
        .cloned()
        .unwrap_or_default();
    if !d_tag.is_empty() || !t_tag.is_empty() || !d_instr.is_empty() || !t_instr.is_empty() {
        let eff_t = if t_tag.is_empty() && is_inline {
            "whispering".to_string()
        } else {
            t_tag.clone()
        };
        speech_tags_by_model.insert(
            spec_id.to_string(),
            json!({
                "dialogueTag": d_tag,
                "thoughtTag": eff_t,
                "dialogueInstruction": d_instr,
                "thoughtInstruction": t_instr,
            }),
        );
    }

    let now_ms = chrono_now_ms();
    let id = {
        let s = val_str(obj.get("id")).trim().to_string();
        if s.is_empty() {
            format!("tts-char-{now_ms}-{}", idx + 1)
        } else {
            s
        }
    };
    let voice_id = val_str(obj.get("voiceId")).trim().to_string();
    let voice_group = {
        let vg = val_str(obj.get("voiceGroup"));
        if !vg.is_empty() {
            vg
        } else if !voice_id.is_empty() {
            model_spec.map(|s| s.voice_group).unwrap_or("").to_string()
        } else {
            String::new()
        }
    };

    normalize_character_voice(
        &json!({
            "id": id,
            "name": name,
            "aliases": obj.get("aliases").cloned().unwrap_or(Value::Array(Vec::new())),
            "gender": obj.get("gender").cloned().unwrap_or_else(|| json!("neutral")),
            "voiceGroup": voice_group,
            "voiceId": voice_id,
            "personality": obj.get("personality").cloned().unwrap_or_else(|| json!("")),
            "speechStyle": obj.get("speechStyle").cloned().unwrap_or_else(|| json!("")),
            "dialogueToneTag": d_tag,
            "thoughtToneTag": if t_tag.is_empty() { "whispering" } else { t_tag.as_str() },
            "dialogueInstruction": d_instr,
            "thoughtInstruction": t_instr,
            "speechTagsByModel": Value::Object(speech_tags_by_model),
            "speed": obj.get("speed").cloned().unwrap_or_else(|| json!(1.0)),
            "thoughtSpeed": obj.get("thoughtSpeed").cloned().unwrap_or_else(|| json!(0.94)),
            "autoGenerated": true,
            "updatedAt": now_ms,
        }),
        idx,
    )
}

#[derive(Debug, Clone)]
pub struct ScriptDirectorResult {
    pub segments: Vec<Value>,
    pub character_profiles: Vec<Value>,
}

pub fn parse_script_director_result(
    raw_output: &str,
    fallback_speaker: &str,
    max_chunk_chars: usize,
    model_spec: Option<&SpeechModelSpec>,
) -> Result<ScriptDirectorResult, String> {
    let parsed = extract_json_payload(raw_output)?;
    let list = if let Some(arr) = parsed.as_array() {
        arr.clone()
    } else if let Some(arr) = parsed.get("segments").and_then(Value::as_array) {
        arr.clone()
    } else {
        return Err("LLM 대본 분석 결과에 segments 배열이 없습니다.".to_string());
    };
    if list.is_empty() {
        return Err("LLM 대본 분석 결과에 segments 배열이 없습니다.".to_string());
    }

    let re_strip_leading_tag =
        Regex::with_flags(r"^(?:\[[^\]]{1,40}\]|\([^)]{1,40}\))\s*", "").expect("re");
    let is_instr_mode = model_spec.is_some_and(|s| s.delivery_mode == "instruction");

    let mut segments = Vec::new();
    for item in &list {
        let Some(obj) = item.as_object() else {
            continue;
        };
        let kind = normalize_kind(&val_str(obj.get("kind")));
        let gender = if kind == "narration" {
            "neutral"
        } else {
            normalize_gender(&val_str(obj.get("gender")))
        };
        let speaker = if kind == "narration" {
            "Narrator".to_string()
        } else {
            let sp = val_str(obj.get("speaker")).trim().to_string();
            if sp.is_empty() {
                fallback_speaker.to_string()
            } else {
                sp
            }
        };
        let raw_tone = val_str(obj.get("tone").or_else(|| obj.get("speechTag")));
        let tone = if model_spec.is_some() {
            sanitize_model_tone_tag(&raw_tone, model_spec)
        } else {
            raw_tone
                .trim()
                .trim_start_matches(['[', '('])
                .trim_end_matches([']', ')'])
                .to_string()
        };
        let instruction = clamp_chars(
            val_str(
                obj.get("instruction")
                    .or_else(|| obj.get("actingDirection")),
            )
            .trim(),
            260,
        );
        let mut text = strip_thought_markers(&val_str(obj.get("text")))
            .trim()
            .to_string();
        if is_instr_mode {
            if let Some(m) = re_strip_leading_tag.find(&text) {
                if m.start() == 0 {
                    text = text[m.end()..].trim().to_string();
                }
            }
        }
        if !is_speakable_text(&text) {
            continue;
        }
        for chunk in split_long_text_chunks(&text, max_chunk_chars) {
            if !is_speakable_text(&chunk) {
                continue;
            }
            segments.push(json!({
                "kind": kind,
                "speaker": speaker,
                "gender": gender,
                "tone": tone,
                "instruction": instruction,
                "text": chunk,
            }));
        }
    }

    if segments.is_empty() {
        return Err("LLM 대본 분석에서 유효한 발화 구간을 찾지 못했습니다.".to_string());
    }

    let raw_profiles = parsed
        .get("characterProfiles")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let character_profiles = raw_profiles
        .iter()
        .enumerate()
        .filter_map(|(i, p)| normalize_model_character_profile_draft(p, model_spec, i))
        .collect();

    Ok(ScriptDirectorResult {
        segments,
        character_profiles,
    })
}

pub fn build_bot_cast_analysis_messages(
    bot_context: &Value,
    existing_characters: &[Value],
    tts_cfg: &Value,
    available_voices: &[Value],
) -> Vec<Value> {
    let cfg = normalize_tts_config(tts_cfg);
    let spec = resolve_tts_speech_model_spec(&cfg);
    let bot_name = bot_context
        .get("botName")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("Character");

    let voice_lines: Vec<String> = available_voices
        .iter()
        .filter(|v| {
            v.get("id")
                .and_then(Value::as_str)
                .is_some_and(|s| !s.is_empty())
        })
        .take(60)
        .map(|v| {
            let id = v.get("id").and_then(Value::as_str).unwrap_or("");
            let label = v
                .get("label")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .unwrap_or(id);
            let gen =
                normalize_gender(v.get("gender").and_then(Value::as_str).unwrap_or("neutral"));
            format!("- {id} ({label}, gender: {gen})")
        })
        .collect();

    let existing_lines: Vec<String> = existing_characters
        .iter()
        .filter(|c| {
            c.get("name")
                .and_then(Value::as_str)
                .is_some_and(|s| !s.is_empty())
        })
        .map(|c| {
            let hint = format_saved_profile_hint(c, &spec);
            let vid = c.get("voiceId").and_then(Value::as_str).unwrap_or("");
            if vid.is_empty() {
                hint
            } else {
                format!("{hint} | voiceId: {vid}")
            }
        })
        .collect();

    let mut sys_lines = vec![
        "You are a Character Voice Casting & Speech Profile Designer for a roleplay TTS engine.".to_string(),
        "Analyze the bot character sheet, world lore, and recent dialogue to extract recurring speaking characters (excluding Narrator and unnamed extras), analyze each character's personality and speaking style, assign a fitting Voice ID from the provided Available Voices list (if available), and generate speech tags/directions strictly matched to the Active Speech Model.".to_string(),
        format!("Active Speech Model: {}", spec.label),
        format!("Model Tag Specification: {}", spec.llm_guide),
    ];
    if !spec.recommended_tags.is_empty() {
        sys_lines.push(format!(
            "Allowed / Recommended Tags: {}",
            spec.recommended_tags.join(", ")
        ));
    }
    sys_lines.extend([
        "Output ONLY valid JSON matching:".to_string(),
        "{\"characters\":[{\"name\":\"string\",\"aliases\":[\"string\"],\"gender\":\"female\"|\"male\"|\"neutral\",\"personality\":\"concise Korean/English summary of personality\",\"speechStyle\":\"concise voice timbre, pacing, and habit summary\",\"voiceId\":\"matching id from Available Voices or empty string\",\"dialogueTag\":\"default dialogue cue for this model\",\"thoughtTag\":\"default inner-thought cue for this model\",\"dialogueInstruction\":\"personality-matched voice acting direction for dialogue\",\"thoughtInstruction\":\"personality-matched voice acting direction for inner thought\",\"speed\":1.0,\"thoughtSpeed\":0.94}]}".to_string(),
        "Rules:".to_string(),
        "1. Return up to 12 main speaking characters. Never include \"Narrator\".".to_string(),
        "2. `voiceId` MUST be copied verbatim from Available Voices (prefer matching gender and distinct voices per character), or \"\" if no Available Voices list is provided.".to_string(),
        "3. If a character already exists in Existing Saved Characters, keep their canonical `name` and refine/complete their personality, speechStyle, and speech tags for the Active Speech Model.".to_string(),
        "4. Strictly follow the Active Speech Model specification for `dialogueTag`, `thoughtTag`, `dialogueInstruction`, and `thoughtInstruction`.".to_string(),
        "5. Output raw JSON only, no markdown fences.".to_string(),
    ]);

    let mut user_sections = vec![
        format!("Bot Name: {bot_name}"),
        if voice_lines.is_empty() {
            format!(
                "Available Voices ({}): (none registered — leave voiceId as \"\")",
                spec.voice_group
            )
        } else {
            format!(
                "Available Voices ({}):\n{}",
                spec.voice_group,
                voice_lines.join("\n")
            )
        },
        if existing_lines.is_empty() {
            "Existing Saved Characters: (none)".to_string()
        } else {
            format!("Existing Saved Characters:\n{}", existing_lines.join("\n"))
        },
    ];
    if let Some(d) = bot_context
        .get("desc")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        user_sections.push(format!(
            "Character Description / Sheet:\n{}",
            clamp_chars(d, 2500)
        ));
    }
    if let Some(l) = bot_context
        .get("loreSummary")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        user_sections.push(format!("Lorebook Summary:\n{}", clamp_chars(l, 3200)));
    }
    if let Some(f) = bot_context
        .get("firstMessage")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        user_sections.push(format!("First Message:\n{}", clamp_chars(f, 1000)));
    }
    if let Some(n) = bot_context
        .get("note")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        user_sections.push(format!("Author Note:\n{}", clamp_chars(n, 600)));
    }
    if let Some(r) = bot_context
        .get("recentDialogue")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        user_sections.push(format!("Recent Chat Excerpt:\n{}", clamp_chars(r, 2200)));
    }

    vec![
        json!({ "role": "system", "content": sys_lines.join("\n") }),
        json!({ "role": "user", "content": user_sections.join("\n\n") }),
    ]
}

pub fn parse_bot_cast_analysis_response(
    raw_output: &str,
    model_spec: Option<&SpeechModelSpec>,
    available_voice_ids: &[String],
) -> Result<Vec<Value>, String> {
    let parsed = extract_json_payload(raw_output)?;
    let list = if let Some(arr) = parsed.as_array() {
        arr.clone()
    } else if let Some(arr) = parsed.get("characters").and_then(Value::as_array) {
        arr.clone()
    } else {
        return Err("LLM 봇 캐릭터 분석 결과에 characters 배열이 없습니다.".to_string());
    };
    if list.is_empty() {
        return Err("LLM 봇 캐릭터 분석 결과에 characters 배열이 없습니다.".to_string());
    }
    let valid_set: HashSet<&str> = available_voice_ids
        .iter()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .collect();
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for (i, item) in list.iter().enumerate() {
        if out.len() >= 12 {
            break;
        }
        let Some(mut obj) = item.as_object().cloned() else {
            continue;
        };
        let raw_vid = val_str(obj.get("voiceId")).trim().to_string();
        let safe_vid = if valid_set.is_empty() || valid_set.contains(raw_vid.as_str()) {
            raw_vid
        } else {
            String::new()
        };
        obj.insert("voiceId".into(), Value::String(safe_vid.clone()));
        let vg = if !safe_vid.is_empty() {
            model_spec.map(|s| s.voice_group).unwrap_or("")
        } else {
            ""
        };
        obj.insert("voiceGroup".into(), Value::String(vg.into()));
        let Some(norm) =
            normalize_model_character_profile_draft(&Value::Object(obj), model_spec, i)
        else {
            continue;
        };
        let lower = norm["name"].as_str().unwrap_or("").to_ascii_lowercase();
        if seen.insert(lower) {
            out.push(norm);
        }
    }
    if out.is_empty() {
        return Err("유효한 등장인물 스피치 프로필을 추출하지 못했습니다.".to_string());
    }
    Ok(out)
}

#[derive(Debug, Clone)]
pub struct MergeProfilesResult {
    pub characters: Vec<Value>,
    pub changed: bool,
    pub added_count: usize,
    pub updated_count: usize,
}

pub fn merge_character_speech_profiles(
    existing_list: &[Value],
    incoming_list: &[Value],
    model_spec_id: &str,
    overwrite_tags: bool,
    overwrite_voices: bool,
) -> MergeProfilesResult {
    let spec_id = if VALID_SPEECH_MODEL_SPEC_IDS.contains(&model_spec_id) {
        model_spec_id
    } else {
        "fish_s2"
    };
    let now = chrono_now_ms();
    let mut next: Vec<Value> = existing_list
        .iter()
        .enumerate()
        .filter_map(|(i, c)| normalize_character_voice(c, i))
        .collect();
    let mut changed = false;
    let mut added_count = 0usize;
    let mut updated_count = 0usize;

    let collect_names = |ch: &Value| -> Vec<String> {
        let mut names = Vec::new();
        if let Some(n) = ch.get("name").and_then(Value::as_str) {
            let t = n.trim().to_ascii_lowercase();
            if !t.is_empty() {
                names.push(t);
            }
        }
        if let Some(als) = ch.get("aliases").and_then(Value::as_array) {
            for a in als {
                if let Some(s) = a.as_str() {
                    let t = s.trim().to_ascii_lowercase();
                    if !t.is_empty() {
                        names.push(t);
                    }
                }
            }
        }
        names
    };

    for (i, raw_inc) in incoming_list.iter().enumerate() {
        let Some(inc) = normalize_character_voice(raw_inc, next.len() + i) else {
            continue;
        };
        if inc["name"]
            .as_str()
            .unwrap_or("")
            .eq_ignore_ascii_case("narrator")
        {
            continue;
        }
        let inc_spec_entry = inc
            .get("speechTagsByModel")
            .and_then(|m| m.get(spec_id))
            .cloned()
            .unwrap_or_else(|| {
                json!({
                    "dialogueTag": inc.get("dialogueToneTag").and_then(Value::as_str).unwrap_or(""),
                    "thoughtTag": inc.get("thoughtToneTag").and_then(Value::as_str).unwrap_or(""),
                    "dialogueInstruction": inc.get("dialogueInstruction").and_then(Value::as_str).unwrap_or(""),
                    "thoughtInstruction": inc.get("thoughtInstruction").and_then(Value::as_str).unwrap_or(""),
                })
            });

        let inc_names = collect_names(&inc);
        let found_idx = next.iter().position(|c| {
            let c_names = collect_names(c);
            inc_names.iter().any(|t| c_names.contains(t))
        });

        let Some(idx) = found_idx else {
            let mut inc_obj = inc.as_object().cloned().unwrap_or_default();
            let mut next_map = inc_obj
                .get("speechTagsByModel")
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default();
            let has_spec = [
                "dialogueTag",
                "thoughtTag",
                "dialogueInstruction",
                "thoughtInstruction",
            ]
            .iter()
            .any(|k| {
                inc_spec_entry
                    .get(*k)
                    .and_then(Value::as_str)
                    .is_some_and(|s| !s.is_empty())
            });
            if has_spec {
                next_map.insert(spec_id.to_string(), inc_spec_entry);
            }
            inc_obj.insert("speechTagsByModel".into(), Value::Object(next_map));
            if raw_inc.get("autoGenerated").is_none() {
                inc_obj.insert("autoGenerated".into(), Value::Bool(true));
            }
            inc_obj.insert("updatedAt".into(), json!(now));
            if let Some(norm) = normalize_character_voice(&Value::Object(inc_obj), next.len()) {
                next.push(norm);
                changed = true;
                added_count += 1;
            }
            continue;
        };

        let cur = next[idx].clone();
        let mut item_changed = false;
        let mut merged_aliases: Vec<String> = cur["aliases"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default();
        let mut alias_set: HashSet<String> =
            std::iter::once(cur["name"].as_str().unwrap_or("").to_ascii_lowercase())
                .chain(merged_aliases.iter().map(|a| a.to_ascii_lowercase()))
                .collect();
        if let Some(als) = inc["aliases"].as_array() {
            for a in als {
                if let Some(s) = a.as_str().map(str::trim).filter(|s| !s.is_empty()) {
                    if alias_set.insert(s.to_ascii_lowercase()) {
                        merged_aliases.push(s.to_string());
                        item_changed = true;
                    }
                }
            }
        }

        let cur_gender = cur["gender"].as_str().unwrap_or("neutral");
        let inc_gender = inc["gender"].as_str().unwrap_or("neutral");
        let next_gender = if (cur_gender == "neutral" && inc_gender != "neutral")
            || (overwrite_tags && inc_gender != "neutral")
        {
            inc_gender
        } else {
            cur_gender
        };
        if next_gender != cur_gender {
            item_changed = true;
        }

        let pick_str = |cur_k: &str, inc_k: &str, overwrite: bool| -> String {
            let cv = cur.get(cur_k).and_then(Value::as_str).unwrap_or("");
            let iv = inc.get(inc_k).and_then(Value::as_str).unwrap_or("");
            if (overwrite || cv.is_empty()) && !iv.is_empty() {
                iv.to_string()
            } else {
                cv.to_string()
            }
        };

        let next_pers = pick_str("personality", "personality", overwrite_tags);
        let next_style = pick_str("speechStyle", "speechStyle", overwrite_tags);
        if next_pers != cur["personality"].as_str().unwrap_or("")
            || next_style != cur["speechStyle"].as_str().unwrap_or("")
        {
            item_changed = true;
        }

        let cur_vid = cur["voiceId"].as_str().unwrap_or("");
        let inc_vid = inc["voiceId"].as_str().unwrap_or("");
        let next_vid = pick_str("voiceId", "voiceId", overwrite_voices);
        let next_vg = if (overwrite_voices || cur_vid.is_empty())
            && !inc_vid.is_empty()
            && !inc["voiceGroup"].as_str().unwrap_or("").is_empty()
        {
            inc["voiceGroup"].as_str().unwrap_or("").to_string()
        } else {
            cur["voiceGroup"].as_str().unwrap_or("").to_string()
        };
        if next_vid != cur_vid || next_vg != cur["voiceGroup"].as_str().unwrap_or("") {
            item_changed = true;
        }

        let mut cur_tags_by_model = cur
            .get("speechTagsByModel")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        let cur_me = cur_tags_by_model.get(spec_id);
        let merge_tag_field = |k: &str| -> String {
            let cv = cur_me
                .and_then(|o| o.get(k))
                .and_then(Value::as_str)
                .unwrap_or("");
            let iv = inc_spec_entry.get(k).and_then(Value::as_str).unwrap_or("");
            if (overwrite_tags || cv.is_empty()) && !iv.is_empty() {
                iv.to_string()
            } else {
                cv.to_string()
            }
        };
        let next_me = json!({
            "dialogueTag": merge_tag_field("dialogueTag"),
            "thoughtTag": merge_tag_field("thoughtTag"),
            "dialogueInstruction": merge_tag_field("dialogueInstruction"),
            "thoughtInstruction": merge_tag_field("thoughtInstruction"),
        });
        let cur_me_val = cur_me.cloned().unwrap_or_else(|| json!({}));
        if next_me != cur_me_val {
            let any_non_empty = [
                "dialogueTag",
                "thoughtTag",
                "dialogueInstruction",
                "thoughtInstruction",
            ]
            .iter()
            .any(|k| {
                next_me
                    .get(*k)
                    .and_then(Value::as_str)
                    .is_some_and(|s| !s.is_empty())
            });
            if any_non_empty {
                cur_tags_by_model.insert(spec_id.to_string(), next_me);
                item_changed = true;
            }
        }

        let next_dt = pick_str("dialogueToneTag", "dialogueToneTag", overwrite_tags);
        let next_tt = pick_str("thoughtToneTag", "thoughtToneTag", overwrite_tags);
        let next_di = pick_str("dialogueInstruction", "dialogueInstruction", overwrite_tags);
        let next_ti = pick_str("thoughtInstruction", "thoughtInstruction", overwrite_tags);
        if next_dt != cur["dialogueToneTag"].as_str().unwrap_or("")
            || next_tt != cur["thoughtToneTag"].as_str().unwrap_or("")
            || next_di != cur["dialogueInstruction"].as_str().unwrap_or("")
            || next_ti != cur["thoughtInstruction"].as_str().unwrap_or("")
        {
            item_changed = true;
        }

        if item_changed {
            let mut merged_obj = cur.as_object().cloned().unwrap_or_default();
            merged_obj.insert("aliases".into(), json!(merged_aliases));
            merged_obj.insert("gender".into(), Value::String(next_gender.into()));
            merged_obj.insert("voiceId".into(), Value::String(next_vid));
            merged_obj.insert("voiceGroup".into(), Value::String(next_vg));
            merged_obj.insert("personality".into(), Value::String(next_pers));
            merged_obj.insert("speechStyle".into(), Value::String(next_style));
            merged_obj.insert("dialogueToneTag".into(), Value::String(next_dt));
            merged_obj.insert("thoughtToneTag".into(), Value::String(next_tt));
            merged_obj.insert("dialogueInstruction".into(), Value::String(next_di));
            merged_obj.insert("thoughtInstruction".into(), Value::String(next_ti));
            merged_obj.insert("speechTagsByModel".into(), Value::Object(cur_tags_by_model));
            merged_obj.insert("updatedAt".into(), json!(now));
            if let Some(norm) = normalize_character_voice(&Value::Object(merged_obj), idx) {
                next[idx] = norm;
                changed = true;
                updated_count += 1;
            }
        }
    }

    MergeProfilesResult {
        characters: next,
        changed,
        added_count,
        updated_count,
    }
}

pub fn find_character_profile<'a>(speaker: &str, characters: &'a [Value]) -> Option<&'a Value> {
    let sp = speaker.trim().to_ascii_lowercase();
    if sp.is_empty() {
        return None;
    }
    for ch in characters {
        let Some(name) = ch
            .get("name")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        if name.to_ascii_lowercase() == sp {
            return Some(ch);
        }
        if let Some(aliases) = ch.get("aliases").and_then(Value::as_array) {
            if aliases.iter().any(|a| {
                a.as_str()
                    .is_some_and(|s| s.trim().to_ascii_lowercase() == sp)
            }) {
                return Some(ch);
            }
        }
    }
    None
}

pub fn get_effective_tts_characters(tts_cfg: &Value, bot_or_chat_key: &str) -> Vec<Value> {
    let cfg = normalize_tts_config(tts_cfg);
    if !cfg
        .get("characterVoicesEnabled")
        .and_then(Value::as_bool)
        .unwrap_or(true)
    {
        return Vec::new();
    }
    let bot_key = build_tts_bot_key_str(bot_or_chat_key);
    let bot_chars = if !bot_key.is_empty() {
        cfg.get("botCharacters")
            .and_then(|bc| bc.get(&bot_key))
            .and_then(|entry| entry.get("characters"))
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
    } else {
        Vec::new()
    };
    let global_chars = cfg
        .get("characters")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if bot_chars.is_empty() {
        return global_chars;
    }
    if global_chars.is_empty() {
        return bot_chars;
    }
    let mut seen: HashSet<String> = bot_chars
        .iter()
        .filter_map(|c| c.get("name").and_then(Value::as_str))
        .map(|s| s.to_ascii_lowercase())
        .collect();
    let mut combined = bot_chars;
    for gc in global_chars {
        if let Some(name) = gc.get("name").and_then(Value::as_str) {
            if seen.insert(name.to_ascii_lowercase()) {
                combined.push(gc);
            }
        }
    }
    combined
}

fn merge_instruction_text(base_instr: &str, seg_instr: &str, seg_tone: &str) -> String {
    let base = base_instr.trim();
    let seg = seg_instr.trim();
    let tone = seg_tone.trim();
    if !base.is_empty() && !seg.is_empty() {
        let bl = base.to_ascii_lowercase();
        let sl = seg.to_ascii_lowercase();
        if bl.contains(&sl) {
            return clamp_chars(base, 360);
        }
        if sl.contains(&bl) {
            return clamp_chars(seg, 360);
        }
        return clamp_chars(&format!("{base} / {seg}"), 360);
    }
    if !seg.is_empty() {
        return clamp_chars(seg, 360);
    }
    if !base.is_empty()
        && !tone.is_empty()
        && !base
            .to_ascii_lowercase()
            .contains(&tone.to_ascii_lowercase())
    {
        return clamp_chars(&format!("{base} ({tone})"), 360);
    }
    clamp_chars(base, 360)
}

pub fn sanitize_tone_tags_array(
    raw_tags: Option<&Value>,
    raw_single_tone: Option<&Value>,
    model_spec: Option<&SpeechModelSpec>,
) -> Vec<String> {
    let items: Vec<String> = if let Some(arr) = raw_tags.and_then(Value::as_array) {
        arr.iter().map(|v| val_str(Some(v))).collect()
    } else if let Some(s) = raw_single_tone.and_then(Value::as_str) {
        if s.contains(',') {
            s.split(',').map(str::to_string).collect()
        } else {
            vec![s.to_string()]
        }
    } else if let Some(v) = raw_single_tone {
        vec![val_str(Some(v))]
    } else {
        Vec::new()
    };

    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for raw_item in items {
        let clean = if model_spec.is_some() {
            sanitize_model_tone_tag(&raw_item, model_spec)
        } else {
            clamp_chars(
                raw_item
                    .trim()
                    .trim_start_matches(['[', '('])
                    .trim_end_matches([']', ')'])
                    .trim(),
                40,
            )
        };
        if clean.is_empty() {
            continue;
        }
        if seen.insert(clean.to_ascii_lowercase()) {
            out.push(clean);
            if out.len() >= 3 {
                break;
            }
        }
    }
    out
}

#[derive(Debug, Clone)]
pub struct ResolvedVoice {
    pub kind: String,
    pub speaker: String,
    pub gender: String,
    pub voice_id: String,
    pub tone_tags: Vec<String>,
    pub instruction: String,
    pub speed: f64,
    pub temperature: f64,
    pub top_p: f64,
    pub matched_character: String,
    pub model_spec_id: String,
}

pub fn resolve_segment_voice(
    segment: &Value,
    tts_cfg: &Value,
    default_char_name: &str,
    chat_key: &str,
) -> ResolvedVoice {
    let cfg = normalize_tts_config(tts_cfg);
    let model_spec = resolve_tts_speech_model_spec(&cfg);
    let is_manual = segment
        .get("manualOverride")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let kind = normalize_kind(
        segment
            .get("kind")
            .and_then(Value::as_str)
            .unwrap_or("narration"),
    );

    let speaker = if kind == "narration" {
        let s = val_str(segment.get("speaker")).trim().to_string();
        if s.is_empty() {
            "Narrator".into()
        } else {
            s
        }
    } else {
        let s = val_str(segment.get("speaker")).trim().to_string();
        if !s.is_empty() {
            s
        } else if !default_char_name.trim().is_empty() {
            default_char_name.trim().to_string()
        } else {
            "Character".into()
        }
    };

    if kind == "narration" {
        let nar = &cfg["narration"];
        let seg_tone = sanitize_model_tone_tag(&val_str(segment.get("tone")), Some(&model_spec));
        let mut tags = Vec::new();
        if is_manual
            && (segment.get("toneTags").is_some_and(Value::is_array)
                || segment.get("tone").is_some())
        {
            tags.extend(sanitize_tone_tags_array(
                segment.get("toneTags"),
                segment.get("tone"),
                Some(&model_spec),
            ));
        } else {
            let nar_tag = sanitize_model_tone_tag(
                nar.get("toneTag").and_then(Value::as_str).unwrap_or(""),
                Some(&model_spec),
            );
            if !nar_tag.is_empty() {
                tags.push(nar_tag);
            }
            if !seg_tone.is_empty() && !tags.iter().any(|t| t.eq_ignore_ascii_case(&seg_tone)) {
                tags.push(seg_tone.clone());
            }
        }
        let manual_voice = val_str(segment.get("voiceId")).trim().to_string();
        let voice_id = if is_manual && !manual_voice.is_empty() {
            manual_voice
        } else {
            let nv = nar.get("voiceId").and_then(Value::as_str).unwrap_or("");
            if !nv.is_empty() {
                nv.to_string()
            } else {
                cfg["defaultVoices"]["neutral"]["voiceId"]
                    .as_str()
                    .unwrap_or("")
                    .to_string()
            }
        };
        let instruction = if is_manual && segment.get("instruction").is_some() {
            clamp_chars(val_str(segment.get("instruction")).trim(), 360)
        } else {
            merge_instruction_text(
                nar.get("instruction").and_then(Value::as_str).unwrap_or(""),
                &val_str(segment.get("instruction")),
                &seg_tone,
            )
        };
        let nar_speed = val_f64(nar.get("speed")).unwrap_or(0.96);
        let speed = if is_manual {
            clamp_f64(segment.get("speed"), nar_speed, 0.5, 2.0)
        } else {
            nar_speed
        };
        return ResolvedVoice {
            kind: kind.to_string(),
            speaker,
            gender: nar
                .get("gender")
                .and_then(Value::as_str)
                .unwrap_or("neutral")
                .to_string(),
            voice_id,
            tone_tags: tags,
            instruction,
            speed,
            temperature: val_f64(nar.get("temperature")).unwrap_or(0.72),
            top_p: val_f64(nar.get("topP")).unwrap_or(0.75),
            matched_character: String::new(),
            model_spec_id: model_spec.id.to_string(),
        };
    }

    let effective_chars = get_effective_tts_characters(&cfg, chat_key);
    let matched = find_character_profile(&speaker, &effective_chars);
    let gender = matched
        .and_then(|m| m.get("gender").and_then(Value::as_str))
        .unwrap_or_else(|| normalize_gender(&val_str(segment.get("gender"))))
        .to_string();
    let gender_preset = cfg["defaultVoices"]
        .get(&gender)
        .unwrap_or(&cfg["defaultVoices"]["neutral"]);
    let is_thought = kind == "thought";
    let matched_model_tags = matched
        .and_then(|m| m.get("speechTagsByModel"))
        .and_then(|st| st.get(model_spec.id));

    let manual_voice = val_str(segment.get("voiceId")).trim().to_string();
    let voice_id = if is_manual && !manual_voice.is_empty() {
        manual_voice
    } else {
        matched
            .and_then(|m| m.get("voiceId").and_then(Value::as_str))
            .filter(|s| !s.is_empty())
            .or_else(|| gender_preset.get("voiceId").and_then(Value::as_str))
            .unwrap_or("")
            .to_string()
    };

    let raw_preset_tag = if is_thought {
        matched_model_tags
            .and_then(|mt| mt.get("thoughtTag").and_then(Value::as_str))
            .filter(|s| !s.is_empty())
            .or_else(|| {
                matched
                    .and_then(|m| m.get("thoughtToneTag").and_then(Value::as_str))
                    .filter(|s| !s.is_empty())
            })
            .or_else(|| gender_preset.get("thoughtToneTag").and_then(Value::as_str))
            .unwrap_or("")
    } else {
        matched_model_tags
            .and_then(|mt| mt.get("dialogueTag").and_then(Value::as_str))
            .filter(|s| !s.is_empty())
            .or_else(|| {
                matched
                    .and_then(|m| m.get("dialogueToneTag").and_then(Value::as_str))
                    .filter(|s| !s.is_empty())
            })
            .or_else(|| gender_preset.get("dialogueToneTag").and_then(Value::as_str))
            .unwrap_or("")
    };
    let preset_tag = sanitize_model_tone_tag(raw_preset_tag, Some(&model_spec));
    let seg_tone = sanitize_model_tone_tag(&val_str(segment.get("tone")), Some(&model_spec));

    let mut tone_tags = Vec::new();
    if is_manual
        && (segment.get("toneTags").is_some_and(Value::is_array) || segment.get("tone").is_some())
    {
        tone_tags.extend(sanitize_tone_tags_array(
            segment.get("toneTags"),
            segment.get("tone"),
            Some(&model_spec),
        ));
    } else {
        if !preset_tag.is_empty() {
            tone_tags.push(preset_tag);
        }
        if !seg_tone.is_empty() && !tone_tags.iter().any(|t| t.eq_ignore_ascii_case(&seg_tone)) {
            tone_tags.push(seg_tone.clone());
        }
    }

    let fallback_profile_instr = matched
        .map(|m| {
            let p = m.get("personality").and_then(Value::as_str).unwrap_or("");
            let s = m.get("speechStyle").and_then(Value::as_str).unwrap_or("");
            [p, s]
                .into_iter()
                .filter(|x| !x.is_empty())
                .collect::<Vec<_>>()
                .join(", ")
        })
        .unwrap_or_default();

    let char_base_instr = if is_thought {
        matched_model_tags
            .and_then(|mt| mt.get("thoughtInstruction").and_then(Value::as_str))
            .filter(|s| !s.is_empty())
            .or_else(|| {
                matched
                    .and_then(|m| m.get("thoughtInstruction").and_then(Value::as_str))
                    .filter(|s| !s.is_empty())
            })
            .or_else(|| {
                (!fallback_profile_instr.is_empty()).then_some(fallback_profile_instr.as_str())
            })
            .or_else(|| {
                gender_preset
                    .get("thoughtInstruction")
                    .and_then(Value::as_str)
            })
            .unwrap_or("")
    } else {
        matched_model_tags
            .and_then(|mt| mt.get("dialogueInstruction").and_then(Value::as_str))
            .filter(|s| !s.is_empty())
            .or_else(|| {
                matched
                    .and_then(|m| m.get("dialogueInstruction").and_then(Value::as_str))
                    .filter(|s| !s.is_empty())
            })
            .or_else(|| {
                (!fallback_profile_instr.is_empty()).then_some(fallback_profile_instr.as_str())
            })
            .or_else(|| {
                gender_preset
                    .get("dialogueInstruction")
                    .and_then(Value::as_str)
            })
            .unwrap_or("")
    };

    let instruction = if is_manual && segment.get("instruction").is_some() {
        clamp_chars(val_str(segment.get("instruction")).trim(), 360)
    } else {
        merge_instruction_text(
            char_base_instr,
            &val_str(segment.get("instruction")),
            &seg_tone,
        )
    };

    let base_speed = if is_thought {
        matched
            .and_then(|m| val_f64(m.get("thoughtSpeed")))
            .or_else(|| val_f64(gender_preset.get("thoughtSpeed")))
            .unwrap_or(0.94)
    } else {
        matched
            .and_then(|m| val_f64(m.get("speed")))
            .or_else(|| val_f64(gender_preset.get("speed")))
            .unwrap_or(1.0)
    };
    let speed = if is_manual {
        clamp_f64(segment.get("speed"), base_speed, 0.5, 2.0)
    } else {
        base_speed
    };
    let matched_name = matched
        .and_then(|m| m.get("name").and_then(Value::as_str))
        .unwrap_or("")
        .to_string();

    ResolvedVoice {
        kind: kind.to_string(),
        speaker: if !matched_name.is_empty() {
            matched_name.clone()
        } else {
            speaker
        },
        gender,
        voice_id,
        tone_tags,
        instruction,
        speed,
        temperature: val_f64(gender_preset.get("temperature")).unwrap_or(0.8),
        top_p: val_f64(gender_preset.get("topP")).unwrap_or(0.8),
        matched_character: matched_name,
        model_spec_id: model_spec.id.to_string(),
    }
}

pub fn format_fish_tagged_text(text: &str, tone_tags: &[String], fish_tag_style: &str) -> String {
    let clean = text.trim();
    if clean.is_empty() {
        return String::new();
    }
    if fish_tag_style == "none" || tone_tags.is_empty() {
        return clean.to_string();
    }
    let re_already = Regex::with_flags(r"^(?:\[[^\]]+\]|\([^)]+\))", "").expect("re");
    if re_already.find(clean).is_some() {
        return clean.to_string();
    }
    let sanitized: Vec<String> = tone_tags
        .iter()
        .map(|t| {
            t.trim()
                .trim_start_matches(['[', '('])
                .trim_end_matches([']', ')'])
                .trim()
                .to_string()
        })
        .filter(|s| !s.is_empty())
        .take(3)
        .collect();
    if sanitized.is_empty() {
        return clean.to_string();
    }
    let prefix: String = sanitized
        .into_iter()
        .map(|t| {
            if fish_tag_style == "parens" {
                format!("({t})")
            } else {
                format!("[{t}]")
            }
        })
        .collect();
    format!("{prefix} {clean}")
}

pub struct AnalyzeSegmentsInput<'a> {
    pub text: &'a str,
    pub html: &'a str,
    pub role: &'a str,
    pub char_name: &'a str,
    pub persona_name: &'a str,
    pub chat_key: &'a str,
    pub bot_key: &'a str,
    pub bot_context: Option<&'a Value>,
    pub tts_config: &'a Value,
}

#[derive(Debug, Clone)]
pub struct AnalyzeSegmentsOutput {
    pub segments: Vec<Value>,
    pub mode_used: String,
    pub warning: String,
    pub learned_profiles: Vec<Value>,
    pub model_spec: Value,
    pub bot_key: String,
}

pub async fn analyze_tts_segments<F, Fut>(
    input: AnalyzeSegmentsInput<'_>,
    call_llm: Option<F>,
) -> Result<AnalyzeSegmentsOutput, String>
where
    F: FnOnce(Vec<Value>) -> Fut,
    Fut: std::future::Future<Output = Result<String, String>>,
{
    let cfg = normalize_tts_config(input.tts_config);
    let model_spec = resolve_tts_speech_model_spec(&cfg);
    let model_spec_summary = model_spec.to_summary_json();

    let effective_bot_key = if !input.bot_key.trim().is_empty() {
        build_tts_bot_key_str(input.bot_key)
    } else if !input.chat_key.trim().is_empty() {
        build_tts_bot_key_str(input.chat_key)
    } else if let Some(bc) = input.bot_context {
        build_tts_bot_key(bc)
    } else if !input.char_name.is_empty() {
        build_tts_bot_key(&json!({ "charName": input.char_name }))
    } else {
        String::new()
    };

    let scope_key = if !effective_bot_key.is_empty() {
        effective_bot_key.as_str()
    } else {
        input.chat_key
    };
    let clean = clean_text_for_tts(input.text, input.html);
    if clean.is_empty() {
        return Ok(AnalyzeSegmentsOutput {
            segments: Vec::new(),
            mode_used: "rule".into(),
            warning: String::new(),
            learned_profiles: Vec::new(),
            model_spec: model_spec_summary,
            bot_key: effective_bot_key,
        });
    }

    let effective_chars = get_effective_tts_characters(&cfg, scope_key);
    let default_char_for_role = if input.role.eq_ignore_ascii_case("user") {
        input.persona_name
    } else {
        input.char_name
    };
    let attach_voice = |segs: Vec<Value>, active_cfg: &Value| -> Vec<Value> {
        segs.into_iter()
            .map(|seg| {
                let resolved =
                    resolve_segment_voice(&seg, active_cfg, default_char_for_role, scope_key);
                let mut obj = seg.as_object().cloned().unwrap_or_default();
                obj.insert("speaker".into(), json!(resolved.speaker));
                obj.insert("gender".into(), json!(resolved.gender));
                obj.insert("voiceId".into(), json!(resolved.voice_id));
                obj.insert("toneTags".into(), json!(resolved.tone_tags));
                obj.insert("instruction".into(), json!(resolved.instruction));
                obj.insert("speed".into(), json!(resolved.speed));
                obj.insert("matchedCharacter".into(), json!(resolved.matched_character));
                obj.insert("modelSpecId".into(), json!(resolved.model_spec_id));
                Value::Object(obj)
            })
            .collect()
    };

    let parse_mode = cfg
        .get("parseMode")
        .and_then(Value::as_str)
        .unwrap_or("hybrid");
    let rule_opts = RuleParseOptions {
        html: input.html.to_string(),
        role: input.role.to_string(),
        char_name: input.char_name.to_string(),
        persona_name: input.persona_name.to_string(),
        characters: effective_chars.clone(),
        max_chunk_chars: 260,
    };

    if parse_mode == "rule" {
        let segs = attach_voice(parse_segments_rule_based(input.text, &rule_opts), &cfg);
        return Ok(AnalyzeSegmentsOutput {
            segments: segs,
            mode_used: "rule".into(),
            warning: String::new(),
            learned_profiles: Vec::new(),
            model_spec: model_spec_summary,
            bot_key: effective_bot_key,
        });
    }

    let fallback_speaker = default_char_for_role;
    let plain_for_llm: String = clean
        .chars()
        .map(|c| {
            if c == THOUGHT_OPEN_MARK || c == THOUGHT_CLOSE_MARK {
                '*'
            } else {
                c
            }
        })
        .collect();

    let llm_attempt: Result<AnalyzeSegmentsOutput, String> = async {
        let llm_fn =
            call_llm.ok_or_else(|| "대본 분석용 LLM이 설정되지 않았습니다.".to_string())?;
        let messages = build_script_director_messages(
            &plain_for_llm,
            &DirectorPromptOptions {
                role: input.role,
                char_name: input.char_name,
                persona_name: input.persona_name,
                characters: &effective_chars,
                model_spec: &model_spec,
                bot_context: input.bot_context,
            },
        );
        let raw_out = llm_fn(messages).await?;
        let parsed_res =
            parse_script_director_result(&raw_out, fallback_speaker, 260, Some(&model_spec))?;
        let mut cfg_for_res = cfg.clone();
        if cfg
            .get("characterVoicesEnabled")
            .and_then(Value::as_bool)
            .unwrap_or(true)
            && !parsed_res.character_profiles.is_empty()
        {
            let target_key = if effective_bot_key.is_empty() {
                "__ephemeral__"
            } else {
                effective_bot_key.as_str()
            };
            let merged = merge_character_speech_profiles(
                &effective_chars,
                &parsed_res.character_profiles,
                model_spec.id,
                false,
                false,
            );
            if let Some(bc_map) = cfg_for_res
                .get_mut("botCharacters")
                .and_then(Value::as_object_mut)
            {
                bc_map.insert(
                    target_key.to_string(),
                    json!({
                        "botKey": target_key,
                        "botName": input.char_name,
                        "updatedAt": chrono_now_ms(),
                        "characters": merged.characters,
                    }),
                );
            }
        }
        Ok(AnalyzeSegmentsOutput {
            segments: attach_voice(parsed_res.segments, &cfg_for_res),
            mode_used: "llm".into(),
            warning: String::new(),
            learned_profiles: parsed_res.character_profiles,
            model_spec: model_spec_summary.clone(),
            bot_key: effective_bot_key.clone(),
        })
    }
    .await;

    match llm_attempt {
        Ok(res) => Ok(res),
        Err(err_msg) => {
            if parse_mode == "llm" {
                return Err(err_msg);
            }
            let segs = attach_voice(parse_segments_rule_based(input.text, &rule_opts), &cfg);
            Ok(AnalyzeSegmentsOutput {
                segments: segs,
                mode_used: "rule_fallback".into(),
                warning: if err_msg.is_empty() {
                    "LLM 대본 분석 실패로 규칙 파싱을 사용했습니다.".to_string()
                } else {
                    err_msg
                },
                learned_profiles: Vec::new(),
                model_spec: model_spec_summary,
                bot_key: effective_bot_key,
            })
        }
    }
}

pub fn chrono_now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clean_text_strips_inlays_html_and_preserves_thoughts() {
        let raw = "Hello {{inlay::abc}} <em>quietly thinking</em> <b>bold</b> [link](https://example.com) world";
        let cleaned = clean_text_for_tts(raw, "");
        assert!(cleaned.contains(&format!(
            "{THOUGHT_OPEN_MARK}quietly thinking{THOUGHT_CLOSE_MARK}"
        )));
        assert!(cleaned.contains("bold"));
        assert!(cleaned.contains("link"));
        assert!(!cleaned.contains("inlay"));
        assert!(!cleaned.contains("https://"));
    }

    #[test]
    fn rule_parser_dialogue_thought_contractions_and_prefixes() {
        let text = "Elena's shadow moved. *I don't trust this.* Elena: \"Stay back!\"";
        let opts = RuleParseOptions {
            char_name: "Aria".into(),
            characters: vec![json!({ "name": "Elena", "gender": "female" })],
            ..Default::default()
        };
        let segs = parse_segments_rule_based(text, &opts);
        assert_eq!(segs.len(), 3);
        assert_eq!(segs[0]["kind"], "narration");
        assert_eq!(segs[0]["text"], "Elena's shadow moved.");
        assert_eq!(segs[1]["kind"], "thought");
        assert_eq!(segs[1]["speaker"], "Elena");
        assert_eq!(segs[1]["gender"], "female");
        assert_eq!(segs[1]["text"], "I don't trust this.");
        assert_eq!(segs[2]["kind"], "dialogue");
        assert_eq!(segs[2]["speaker"], "Elena");
        assert_eq!(segs[2]["text"], "Stay back!");
    }

    #[test]
    fn split_korean_chunks_is_utf8_safe() {
        let long_kr = "가나다라마바사아자차카타파하 ".repeat(25);
        let chunks = split_long_text_chunks(&long_kr, 80);
        assert!(chunks.len() > 2);
        for c in chunks {
            assert!(c.chars().count() <= 80);
        }
    }

    #[test]
    fn fish_tag_formatting_respects_style_and_no_double_tags() {
        assert_eq!(
            format_fish_tagged_text("Hello!", &["happy".into(), "whispering".into()], "brackets"),
            "[happy][whispering] Hello!"
        );
        assert_eq!(
            format_fish_tagged_text("Hello!", &["happy".into()], "parens"),
            "(happy) Hello!"
        );
        assert_eq!(
            format_fish_tagged_text("[calm] Already tagged", &["happy".into()], "brackets"),
            "[calm] Already tagged"
        );
    }

    #[test]
    fn clean_text_for_tts_strips_thinking_status_and_ooc_blocks() {
        let raw = "<thinking>내부 생각입니다</thinking>\n<statusdata>HP: 100</statusdata>\n<ooc>OOC 메모</ooc>\n안녕!";
        assert_eq!(clean_text_for_tts(raw, ""), "안녕!");
    }
}
