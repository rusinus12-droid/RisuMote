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

/// Applies Leave preset display compatibility rules (`<statusdata>` HUD card, `<ooc>` card,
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

    let show_thought = global_vars
        .get("toggle_thought_display")
        .or_else(|| global_vars.get("thought_display"))
        .map(|s| s.trim())
        == Some("1");
    if out.contains('<') {
        if let Ok(re_think) = Regex::with_flags(
            r"<(thinking|thoughts?|think)\b[^>]*>([\s\S]*?)</\1>\s*",
            "i",
        ) {
            if show_thought {
                out = replace_all_regex_fn(&out, &re_think, |src, m| {
                    let inner = m.group(2).and_then(|r| src.get(r)).unwrap_or("");
                    format!(
                        "<details class=\"leave-thought-box\"><summary>💭 생각의 사슬</summary><div class=\"leave-thought-body\">{}</div></details>",
                        escape_html_basic(inner)
                    )
                });
            } else {
                out = replace_all_regex_fn(&out, &re_think, |_, _| String::new());
            }
        }
    }

    out
}
