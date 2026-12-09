// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! ECMAScript regex script execution, trigger collection, toggle defaults, and asset indexing.

use std::collections::{BTreeSet, HashMap};

use regress::Regex;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::types::TriggerLuaEntry;

mod toggles_and_assets;
pub use toggles_and_assets::*;
mod leave_display;
pub use leave_display::*;

fn extract_order_flag(flag_str: &str) -> i64 {
    let re = Regex::with_flags(r"<order\s+(-?\d+)>", "i").expect("valid order regex");
    let Some(m) = re.find(flag_str) else {
        return 0;
    };
    m.group(1)
        .and_then(|r| flag_str.get(r))
        .and_then(|s| s.parse::<i64>().ok())
        .unwrap_or(0)
}

fn get_regex_bucket(flag_str: &str) -> i32 {
    if flag_str.contains("<move_top>") {
        0
    } else if flag_str.contains("<move_bottom>") {
        2
    } else {
        1
    }
}

fn strip_angle_tags(flag_text: &str) -> String {
    let mut out = String::with_capacity(flag_text.len());
    let mut in_tag = false;
    for ch in flag_text.chars() {
        match ch {
            '<' => in_tag = true,
            '>' if in_tag => in_tag = false,
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    out
}

fn parse_js_flags(flag_text: &str) -> (String, bool) {
    let mut chars: BTreeSet<char> = BTreeSet::new();
    let stripped = strip_angle_tags(flag_text);
    for ch in stripped.chars() {
        if matches!(ch, 'd' | 'g' | 'i' | 'm' | 's' | 'u' | 'v' | 'y') {
            chars.insert(ch);
        }
    }
    if flag_text.contains("<ignore_case>") {
        chars.insert('i');
    }
    if flag_text.contains("<multiline>") {
        chars.insert('m');
    }
    if flag_text.contains("<dotall>") {
        chars.insert('s');
    }
    if flag_text.contains("<global>") {
        chars.insert('g');
    }
    let has_no_g = flag_text.contains("<no_g>");
    let is_global = !has_no_g;

    // `regress` accepts i, m, s, u (strip g, d, v, y).
    let mut regress_flags = String::new();
    for ch in ['i', 'm', 's', 'u'] {
        if chars.contains(&ch) {
            regress_flags.push(ch);
        }
    }
    (regress_flags, is_global)
}

fn expand_replacement(raw_out: &str, input: &str, m: &regress::Match) -> String {
    let bytes = raw_out.as_bytes();
    let whole = &input[m.range()];
    let mut out = String::with_capacity(raw_out.len());
    let mut i = 0;

    while i < bytes.len() {
        if bytes[i] != b'$' {
            let ch = raw_out[i..].chars().next().expect("valid utf8");
            out.push(ch);
            i += ch.len_utf8();
            continue;
        }
        let Some(&next) = bytes.get(i + 1) else {
            out.push('$');
            break;
        };
        match next {
            b'$' => {
                out.push('$');
                i += 2;
            }
            b'&' => {
                out.push_str(whole);
                i += 2;
            }
            b'`' => {
                out.push_str(&input[..m.start()]);
                i += 2;
            }
            b'\'' => {
                out.push_str(&input[m.end()..]);
                i += 2;
            }
            b'<' => {
                if let Some(rel_end) = raw_out[i + 2..].find('>') {
                    let group_name = &raw_out[i + 2..i + 2 + rel_end];
                    if !group_name.is_empty() {
                        if let Some(r) = m.named_group(group_name) {
                            out.push_str(&input[r]);
                        }
                        i += 2 + rel_end + 1;
                        continue;
                    }
                }
                out.push('$');
                i += 1;
            }
            b'0'..=b'9' => {
                let mut len = 1;
                if bytes.get(i + 2).is_some_and(u8::is_ascii_digit) {
                    len = 2;
                }
                let n: usize = raw_out[i + 1..i + 1 + len].parse().unwrap_or(0);
                if n == 0 {
                    out.push_str(whole);
                } else if let Some(cap) = m.group(n) {
                    out.push_str(&input[cap]);
                }
                i += 1 + len;
            }
            _ => {
                out.push('$');
                i += 1;
            }
        }
    }

    out
}

/// Run RisuAI `customscript` / `regex` rules for a given `mode` (`editinput`, `editprocess`,
/// `editoutput`, `editdisplay`) against `text`.
pub fn run_regex_scripts<F>(mode: &str, text: &str, scripts: &[Value], mut cbs_fn: F) -> String
where
    F: FnMut(&str) -> String,
{
    let mut cur = text.replace("\r\n", "\n");
    if scripts.is_empty() {
        return cur;
    }

    struct Item<'a> {
        script: &'a Value,
        bucket: i32,
        order: i64,
        idx: usize,
    }

    let mut matching: Vec<Item<'_>> = Vec::new();
    for (idx, s) in scripts.iter().enumerate() {
        let Some(obj) = s.as_object() else {
            continue;
        };
        if obj.get("type").and_then(Value::as_str) != Some(mode) {
            continue;
        }
        let Some(in_pat) = obj.get("in").and_then(Value::as_str) else {
            continue;
        };
        if in_pat.is_empty() {
            continue;
        }
        let flag = obj.get("flag").and_then(Value::as_str).unwrap_or("");
        matching.push(Item {
            script: s,
            bucket: get_regex_bucket(flag),
            order: extract_order_flag(flag),
            idx,
        });
    }

    matching.sort_by(|a, b| {
        a.bucket
            .cmp(&b.bucket)
            .then_with(|| b.order.cmp(&a.order))
            .then_with(|| a.idx.cmp(&b.idx))
    });

    for item in matching {
        let Some(obj) = item.script.as_object() else {
            continue;
        };
        let able_flag = obj
            .get("ableFlag")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let flag_text = if able_flag {
            obj.get("flag").and_then(Value::as_str).unwrap_or("g")
        } else {
            "g"
        };
        let raw_in = obj.get("in").and_then(Value::as_str).unwrap_or("");
        let in_pattern = if able_flag && flag_text.contains("<cbs>") {
            cbs_fn(raw_in)
        } else {
            raw_in.to_string()
        };
        if in_pattern.is_empty() {
            continue;
        }

        let (regress_flags, is_global) = parse_js_flags(flag_text);
        let Ok(re) = Regex::with_flags(&in_pattern, regress_flags.as_str()) else {
            continue;
        };

        let first_match = re.find(&cur);
        if first_match.is_none() {
            continue;
        }

        let mut raw_out = obj
            .get("out")
            .and_then(Value::as_str)
            .unwrap_or("")
            .replace("\\n", "\n");
        if flag_text.contains("<no_end_nl>") && raw_out.ends_with('\n') {
            raw_out.pop();
        }

        let mut next = String::with_capacity(cur.len());
        let mut last_end = 0;

        if is_global {
            for m in re.find_iter(&cur) {
                if m.start() < last_end {
                    continue;
                }
                next.push_str(&cur[last_end..m.start()]);
                let mut sub = expand_replacement(&raw_out, &cur, &m);
                if sub.contains("{{") {
                    sub = cbs_fn(&sub);
                }
                next.push_str(&sub);
                last_end = m.end();
            }
        } else if let Some(m) = first_match {
            next.push_str(&cur[..m.start()]);
            let mut sub = expand_replacement(&raw_out, &cur, &m);
            if sub.contains("{{") {
                sub = cbs_fn(&sub);
            }
            next.push_str(&sub);
            last_end = m.end();
        }

        next.push_str(&cur[last_end..]);
        cur = next;
    }

    cur
}

#[cfg(test)]
mod tests;
