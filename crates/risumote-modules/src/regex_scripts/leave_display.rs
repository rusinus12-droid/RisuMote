// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! Leave preset display compatibility (HUD rendering).

#[allow(unused_imports)]
use super::*;

pub(crate) fn escape_html_basic(s: &str) -> String {
    risumote_prompt::cbs::escape_cbs_html(s)
}

pub(crate) fn normalize_leave_hud_body(s: &str) -> String {
    let Ok(re) = Regex::new(r"(^|\r?\n)([ \t]*[•\-\*][ \t]*)(?:얽결|얼결)([ \t]*[:：])")
    else {
        return s.to_string();
    };
    let mut out = String::with_capacity(s.len());
    let mut last = 0usize;
    for m in re.find_iter(s) {
        if m.start() < last {
            continue;
        }
        out.push_str(&s[last..m.start()]);
        let g1 = m.group(1).and_then(|r| s.get(r)).unwrap_or("");
        let g2 = m.group(2).and_then(|r| s.get(r)).unwrap_or("");
        let g3 = m.group(3).and_then(|r| s.get(r)).unwrap_or(":");
        out.push_str(g1);
        out.push_str(g2);
        out.push_str("억결");
        out.push_str(g3);
        last = m.end();
    }
    out.push_str(&s[last..]);
    out
}

pub(crate) fn replace_all_regex_fn<F>(input: &str, re: &Regex, mut f: F) -> String
where
    F: FnMut(&str, &regress::Match) -> String,
{
    let mut out = String::with_capacity(input.len());
    let mut last = 0usize;
    for m in re.find_iter(input) {
        if m.start() < last {
            continue;
        }
        out.push_str(&input[last..m.start()]);
        out.push_str(&f(input, &m));
        last = m.end();
    }
    out.push_str(&input[last..]);
    out
}

/// Opening markup of the Leave `<bianca-aside>` card; mirrors the preset's own display regex.
const LEAVE_ASIDE_CARD_OPEN: &str = "<div class=\"leave-aside-card\" style=\"margin:12px 0;padding:12px 16px 12px 18px;border-left:3px solid rgba(196,167,231,.6);border-radius:4px 12px 12px 4px;background:rgba(32,26,46,.9);color:#e4daf0;font-style:italic;line-height:1.75;\"><div style=\"display:inline-flex;align-items:center;gap:6px;margin-bottom:6px;padding:1px 9px;border-radius:999px;background:rgba(110,86,150,.3);border:1px solid rgba(196,167,231,.32);color:#c9b0ec;font-size:11.5px;font-weight:800;font-style:normal;letter-spacing:.04em;\">🪶 비앙카 · 막간 독백</div><div style=\"white-space:pre-line;\">";

/// Collapsed variant of the `<bianca-aside>` card (`toggle_bianca_aside_display=1`).
const LEAVE_ASIDE_COLLAPSED_OPEN: &str = "<details class=\"leave-aside-card\" style=\"margin:12px 0;padding:10px 16px 10px 18px;border-left:3px solid rgba(196,167,231,.6);border-radius:4px 12px 12px 4px;background:rgba(32,26,46,.9);color:#e4daf0;line-height:1.75;\"><summary style=\"cursor:pointer;color:#c9b0ec;font-size:11.5px;font-weight:800;letter-spacing:.04em;\">🪶 비앙카 · 막간 독백 (눌러서 펼치기)</summary><div style=\"margin-top:8px;font-style:italic;white-space:pre-line;\">";

/// Span of a thought/reasoning block in source text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ThoughtSpan {
    outer_start: usize,
    inner_start: usize,
    inner_end: usize,
    outer_end: usize,
}

#[derive(Debug, Clone, Copy)]
struct TagToken {
    start: usize,
    end: usize,
    is_close: bool,
}

fn collect_same_tag_tokens(input: &str, start_pos: usize, tag_name: &str) -> Vec<TagToken> {
    let Ok(re) = Regex::with_flags(&format!(r"<(/)?{tag_name}\b([^>]*)>"), "i") else {
        return Vec::new();
    };
    let mut tokens = Vec::new();
    for m in re.find_iter(&input[start_pos..]) {
        let abs_start = start_pos + m.start();
        let abs_end = start_pos + m.end();
        let is_close = m.group(1).is_some_and(|r| !r.is_empty());
        let rest = m
            .group(2)
            .and_then(|r| input[start_pos..].get(r))
            .unwrap_or("");
        if is_close {
            if !rest.trim().is_empty() {
                continue;
            }
        } else if rest.trim_end().ends_with('/') {
            continue;
        }
        tokens.push(TagToken {
            start: abs_start,
            end: abs_end,
            is_close,
        });
    }
    tokens
}

fn remaining_can_close(tokens: &[TagToken], from_idx: usize, init_depth: usize) -> bool {
    let mut depth = init_depth;
    for tok in &tokens[from_idx..] {
        if tok.is_close {
            depth -= 1;
            if depth == 0 {
                return true;
            }
        } else {
            depth += 1;
        }
    }
    false
}

fn advance_trailing_ws(input: &str, mut idx: usize) -> usize {
    for (rel, ch) in input[idx..].char_indices() {
        if !ch.is_whitespace() {
            return idx + rel;
        }
    }
    idx = input.len();
    idx
}

fn find_open_thought_spans(input: &str) -> Vec<ThoughtSpan> {
    let Ok(open_re) = Regex::with_flags(r"<(thinking|thoughts?|think|reasoning)\b([^>]*)>", "i")
    else {
        return Vec::new();
    };
    let mut spans = Vec::new();
    let mut cursor = 0usize;

    while cursor < input.len() {
        let Some(m) = open_re.find(&input[cursor..]) else {
            break;
        };
        let open_start = cursor + m.start();
        let open_end = cursor + m.end();
        let rest = m
            .group(2)
            .and_then(|r| input[cursor..].get(r))
            .unwrap_or("");
        if rest.trim_end().ends_with('/') {
            cursor = open_end;
            continue;
        }
        let tag_name = m
            .group(1)
            .and_then(|r| input[cursor..].get(r))
            .unwrap_or("")
            .to_ascii_lowercase();
        let tokens = collect_same_tag_tokens(input, open_end, &tag_name);
        let mut depth = 1usize;
        let mut inner_end = input.len();
        let mut close_end = input.len();
        let mut ti = 0usize;

        while ti < tokens.len() {
            let tok = tokens[ti];
            if tok.is_close {
                depth -= 1;
                if depth == 0 {
                    inner_end = tok.start;
                    close_end = tok.end;
                    // If the immediately following token for this tag is another closing tag
                    // (no intervening opening tag), an inner/quoted closing tag ended the
                    // first pass early; extend through consecutive orphan closes.
                    while ti + 1 < tokens.len() && tokens[ti + 1].is_close {
                        ti += 1;
                        inner_end = tokens[ti].start;
                        close_end = tokens[ti].end;
                    }
                    break;
                }
            } else if remaining_can_close(&tokens, ti + 1, depth + 1) {
                depth += 1;
            }
            ti += 1;
        }

        let outer_end = advance_trailing_ws(input, close_end);
        spans.push(ThoughtSpan {
            outer_start: open_start,
            inner_start: open_end,
            inner_end,
            outer_end,
        });
        cursor = outer_end.max(open_end);
    }

    spans
}

fn find_last_orphan_close(input: &str, floor_idx: usize) -> Option<(usize, usize)> {
    let Ok(close_re) = Regex::with_flags(r"</(thinking|thoughts?|think|reasoning)\s*>", "i") else {
        return None;
    };
    let mut last_match: Option<(usize, usize)> = None;
    for m in close_re.find_iter(&input[floor_idx..]) {
        last_match = Some((floor_idx + m.start(), floor_idx + m.end()));
    }
    last_match
}

fn unique_shield_prefix(input: &str) -> String {
    let mut prefix = "__RS_THOUGHT_SHIELD_".to_string();
    while input.contains(&prefix) {
        prefix.push('_');
    }
    prefix
}

fn make_thought_box_html(inner: &str) -> String {
    format!(
        "<details class=\"leave-thought-box\"><summary>💭 생각의 사슬</summary><div class=\"leave-thought-body\">{}</div></details>",
        escape_html_basic(inner)
    )
}

/// Replaces all thought/reasoning blocks (balanced, nested, extended across inner closing tags,
/// unclosed-to-EOF, and orphan leading closing tags) with collision-free placeholders so Lua
/// `editDisplay` and `editdisplay` regex passes cannot mangle or split them.
pub fn shield_thought_blocks(input: &str) -> (String, Vec<(String, String)>) {
    if !input.contains('<') {
        return (input.to_string(), Vec::new());
    }
    let open_spans = find_open_thought_spans(input);
    let prefix = unique_shield_prefix(input);
    let mut pairs: Vec<(String, String)> = Vec::new();
    let mut pass1 = String::with_capacity(input.len());
    let mut last = 0usize;
    let mut last_token_end = 0usize;

    for sp in open_spans {
        if sp.outer_start < last {
            continue;
        }
        pass1.push_str(&input[last..sp.outer_start]);
        let token = format!("{prefix}{}__", pairs.len());
        pairs.push((
            token.clone(),
            input[sp.outer_start..sp.outer_end].to_string(),
        ));
        pass1.push_str(&token);
        last_token_end = pass1.len();
        last = sp.outer_end;
    }
    pass1.push_str(&input[last..]);

    if let Some((close_start, close_end)) = find_last_orphan_close(&pass1, last_token_end) {
        let outer_end = advance_trailing_ws(&pass1, close_end);
        let token = format!("{prefix}{}__", pairs.len());
        pairs.push((token.clone(), pass1[last_token_end..outer_end].to_string()));
        let mut pass2 = String::with_capacity(pass1.len());
        pass2.push_str(&pass1[..last_token_end]);
        pass2.push_str(&token);
        pass2.push_str(&pass1[outer_end..]);
        let _ = close_start;
        return (pass2, pairs);
    }

    (pass1, pairs)
}

/// Strips all thought/reasoning blocks (`<thinking>`, `<Thoughts>`, `<thought>`, `<think>`,
/// `<reasoning>`, including blocks containing inner closing tags, unclosed tags, and orphan
/// closing tags) for clean visible display.
pub fn strip_thought_blocks_for_display(input: &str) -> String {
    if !input.contains('<') {
        return input.to_string();
    }
    let open_spans = find_open_thought_spans(input);
    let mut pass1 = String::with_capacity(input.len());
    let mut last = 0usize;
    for sp in open_spans {
        if sp.outer_start < last {
            continue;
        }
        pass1.push_str(&input[last..sp.outer_start]);
        last = sp.outer_end;
    }
    pass1.push_str(&input[last..]);

    if let Some((_close_start, close_end)) = find_last_orphan_close(&pass1, 0) {
        let outer_end = advance_trailing_ws(&pass1, close_end);
        return pass1[outer_end..].to_string();
    }
    pass1
}

/// Applies Leave preset display compatibility rules (`<statusdata>` HUD card, `<ooc>` card,
/// `<bianca-aside>` card (shown, collapsed, or hidden per `toggle_bianca_aside_display`),
/// and optional `<thinking>` box), matching Leave preset display compatibility.
pub fn apply_leave_preset_display_compat(
    input: &str,
    global_vars: &HashMap<String, String>,
) -> String {
    let mut out = input.to_string();
    let tracker_mode = global_vars
        .get("toggle_state_tracker")
        .or_else(|| global_vars.get("state_tracker"))
        .map(|s| s.trim())
        .unwrap_or("");

    let show_thought = global_vars
        .get("toggle_thought_display")
        .or_else(|| global_vars.get("thought_display"))
        .map(|s| s.trim())
        == Some("1");
    let mut shielded_thoughts: Vec<(String, String)> = Vec::new();
    if out.contains('<') {
        if show_thought {
            let prefix = unique_shield_prefix(&out);
            let open_spans = find_open_thought_spans(&out);
            let mut pass1 = String::with_capacity(out.len());
            let mut last = 0usize;
            let mut last_token_end = 0usize;
            for sp in open_spans {
                if sp.outer_start < last {
                    continue;
                }
                pass1.push_str(&out[last..sp.outer_start]);
                let rendered = make_thought_box_html(&out[sp.inner_start..sp.inner_end]);
                let token = format!("{prefix}{}__", shielded_thoughts.len());
                shielded_thoughts.push((token.clone(), rendered));
                pass1.push_str(&token);
                last_token_end = pass1.len();
                last = sp.outer_end;
            }
            pass1.push_str(&out[last..]);

            if let Some((close_start, close_end)) = find_last_orphan_close(&pass1, last_token_end) {
                let outer_end = advance_trailing_ws(&pass1, close_end);
                let rendered = make_thought_box_html(&pass1[last_token_end..close_start]);
                let token = format!("{prefix}{}__", shielded_thoughts.len());
                shielded_thoughts.push((token.clone(), rendered));
                let mut pass2 = String::with_capacity(pass1.len());
                pass2.push_str(&pass1[..last_token_end]);
                pass2.push_str(&token);
                pass2.push_str(&pass1[outer_end..]);
                out = pass2;
            } else {
                out = pass1;
            }
        } else {
            out = strip_thought_blocks_for_display(&out);
        }
    }

    if out.to_ascii_lowercase().contains("<statusdata") {
        if tracker_mode == "2" {
            if let Ok(re_strip) = Regex::with_flags(
                r"<statusdata>(?:(?!<details\b|</statusdata>)[\s\S])*?</statusdata>\s*",
                "i",
            ) {
                out = replace_all_regex_fn(&out, &re_strip, |_, _| String::new());
            }
        } else {
            if let Ok(re_titled) = Regex::with_flags(
                r"<statusdata>\s*(?:📖\s*)?([^\r\n<]+)\r?\n((?:(?!<details\b|</statusdata>)[\s\S])+?)\s*</statusdata>\s*",
                "i",
            ) {
                out = replace_all_regex_fn(&out, &re_titled, |src, m| {
                    let title = m.group(1).and_then(|r| src.get(r)).unwrap_or("").trim();
                    let body = m.group(2).and_then(|r| src.get(r)).unwrap_or("");
                    let norm_body = normalize_leave_hud_body(body);
                    format!(
                        "<details class=\"leave-hud-card\"><summary>📖 {}</summary><div class=\"leave-hud-body\">{}</div></details>",
                        escape_html_basic(title),
                        escape_html_basic(norm_body.trim())
                    )
                });
            }
            if let Ok(re_plain) = Regex::with_flags(
                r"<statusdata>((?:(?!<details\b|</statusdata>)[\s\S])*?)</statusdata>\s*",
                "i",
            ) {
                out = replace_all_regex_fn(&out, &re_plain, |src, m| {
                    let body = m.group(1).and_then(|r| src.get(r)).unwrap_or("");
                    let norm_body = normalize_leave_hud_body(body);
                    let trimmed = norm_body.trim();
                    if trimmed.is_empty() {
                        String::new()
                    } else {
                        format!(
                            "<details class=\"leave-hud-card\"><summary>📖 Leave HUD</summary><div class=\"leave-hud-body\">{}</div></details>",
                            escape_html_basic(trimmed)
                        )
                    }
                });
            }
        }
    }

    if out.to_ascii_lowercase().contains("<ooc>") {
        if let Ok(re_ooc) = Regex::with_flags(r"<ooc>([\s\S]*?)</ooc>\s*", "i") {
            out = replace_all_regex_fn(&out, &re_ooc, |src, m| {
                let inner = m.group(1).and_then(|r| src.get(r)).unwrap_or("");
                format!(
                    "<div class=\"leave-ooc-card\"><div class=\"leave-ooc-badge\">🍃 OOC</div><div style=\"white-space:pre-line;\">{}</div></div>",
                    escape_html_basic(inner)
                )
            });
        }
    }

    if out.to_ascii_lowercase().contains("<bianca-aside") {
        // toggle_bianca_aside_display: 0/unset = card, 1 = collapsed card, 2 = hidden.
        let aside_display = global_vars
            .get("toggle_bianca_aside_display")
            .or_else(|| global_vars.get("bianca_aside_display"))
            .map(|s| s.trim())
            .unwrap_or("");
        if let Ok(re_aside) = Regex::with_flags(
            r"((?:\r?\n)*)[ \t]*<bianca-aside\b[^>]*>\s*([\s\S]*?)\s*</bianca-aside>",
            "i",
        ) {
            out = replace_all_regex_fn(&out, &re_aside, |src, m| {
                let lead = m.group(1).and_then(|r| src.get(r)).unwrap_or("");
                let inner = escape_html_basic(m.group(2).and_then(|r| src.get(r)).unwrap_or(""));
                match aside_display {
                    "2" => String::new(),
                    "1" => format!("{lead}{LEAVE_ASIDE_COLLAPSED_OPEN}{inner}</div></details>"),
                    _ => format!("{lead}{LEAVE_ASIDE_CARD_OPEN}{inner}</div></div>"),
                }
            });
        }
    }

    for (token, rendered) in shielded_thoughts {
        out = out.replace(&token, &rendered);
    }

    out
}
