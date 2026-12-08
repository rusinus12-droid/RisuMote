// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! ECMAScript regex script execution, trigger collection, toggle defaults, and asset indexing.

use std::collections::{BTreeSet, HashMap};

use regress::Regex;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::types::TriggerLuaEntry;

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

pub fn assign_both_toggle_keys(out: &mut HashMap<String, String>, raw_key: &str, raw_val: &str) {
    let k = raw_key.trim();
    if k.is_empty() {
        return;
    }
    let v = raw_val.to_string();
    out.insert(k.to_string(), v.clone());
    if let Some(stripped) = k.strip_prefix("toggle_") {
        out.insert(stripped.to_string(), v);
    } else {
        out.insert(format!("toggle_{k}"), v);
    }
}

pub fn apply_toggle_syntax_defaults(
    toggle_syntax: &str,
    default_variables_text: &str,
    out: &mut HashMap<String, String>,
) {
    for raw_line in toggle_syntax.split('\n') {
        let line = raw_line.trim_end_matches('\r').trim();
        if line.is_empty()
            || line.starts_with("//")
            || line.starts_with('#')
            || line.starts_with("=group")
            || line.starts_with("=divider")
        {
            continue;
        }
        let parts: Vec<&str> = line.split('=').collect();
        if parts.len() < 2 {
            continue;
        }
        let key = parts[0].trim();
        if key.is_empty() || key.starts_with('=') {
            continue;
        }
        let kind = parts
            .get(2)
            .map(|s| s.trim().to_ascii_lowercase())
            .unwrap_or_default();
        if matches!(kind.as_str(), "caption" | "group" | "groupend" | "divider") {
            continue;
        }
        let def_val = if kind == "text" || kind == "textarea" {
            ""
        } else {
            "0"
        };
        assign_both_toggle_keys(out, key, def_val);
    }

    for raw_line in default_variables_text.split('\n') {
        let line = raw_line.trim_end_matches('\r').trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with("//") {
            continue;
        }
        if let Some((k, v)) = line.split_once('=') {
            let kt = k.trim();
            if !kt.is_empty() {
                assign_both_toggle_keys(out, kt, v.trim());
            }
        }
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

/// Collect `triggerlua` entries from a character card and active modules, in RisuAI evaluation order.
pub fn collect_trigger_lua_entries(
    char_obj: Option<&Value>,
    modules: &[Value],
) -> Vec<TriggerLuaEntry> {
    let mut entries = Vec::new();
    let char_low_level = char_obj
        .and_then(|c| c.get("lowLevelAccess"))
        .and_then(Value::as_bool)
        .unwrap_or(false);

    let mut push_from = |tr_list: &[Value],
                         source_name: &str,
                         source_id: &str,
                         low_level_access: bool,
                         source_kind: &str| {
        for (i, tr) in tr_list.iter().enumerate() {
            let Some(tr_obj) = tr.as_object() else {
                continue;
            };
            let Some(effects) = tr_obj.get("effect").and_then(Value::as_array) else {
                continue;
            };
            let tr_low = tr_obj
                .get("lowLevelAccess")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let eff_low = low_level_access || tr_low;
            for (j, ef) in effects.iter().enumerate() {
                let Some(ef_obj) = ef.as_object() else {
                    continue;
                };
                if ef_obj.get("type").and_then(Value::as_str) != Some("triggerlua") {
                    continue;
                }
                let Some(code) = ef_obj.get("code").and_then(Value::as_str) else {
                    continue;
                };
                if code.is_empty() {
                    continue;
                }
                let mut hasher = Sha256::new();
                hasher.update(code.as_bytes());
                let digest = hex::encode(hasher.finalize());
                let hash_prefix = &digest[..12.min(digest.len())];
                entries.push(TriggerLuaEntry {
                    key: format!("{source_id}:{i}:{j}:{hash_prefix}"),
                    source_name: source_name.to_string(),
                    source_id: source_id.to_string(),
                    source_kind: source_kind.to_string(),
                    code: code.to_string(),
                    low_level_access: eff_low,
                });
            }
        }
    };

    if let Some(ch) = char_obj {
        if let Some(tr_list) = ch.get("triggerscript").and_then(Value::as_array) {
            let name = ch
                .get("name")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .unwrap_or("character");
            let id_part = ch
                .get("chaId")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .or_else(|| {
                    ch.get("name")
                        .and_then(Value::as_str)
                        .filter(|s| !s.is_empty())
                })
                .unwrap_or("0");
            push_from(
                tr_list,
                name,
                &format!("char:{id_part}"),
                char_low_level,
                "bot",
            );
        }
    }

    for m in modules {
        let Some(m_obj) = m.as_object() else {
            continue;
        };
        let tr_list = m_obj
            .get("trigger")
            .and_then(Value::as_array)
            .or_else(|| m_obj.get("triggerscript").and_then(Value::as_array));
        let Some(tr_list) = tr_list else {
            continue;
        };
        let name = m_obj
            .get("name")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .or_else(|| {
                m_obj
                    .get("id")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
            })
            .unwrap_or("module");
        let id_part = m_obj
            .get("id")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .or_else(|| {
                m_obj
                    .get("name")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
            })
            .unwrap_or("0");
        let low = m_obj
            .get("lowLevelAccess")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        push_from(tr_list, name, &format!("mod:{id_part}"), low, "module");
    }

    entries
}

pub fn normalize_prompt_messages_from_lua(val: &Value) -> Vec<Value> {
    let parsed: Value = match val {
        Value::String(s) => match serde_json::from_str::<Value>(s) {
            Ok(Value::String(inner)) => return vec![json!({ "role": "user", "content": inner })],
            Ok(other) => other,
            Err(_) => {
                return if s.is_empty() {
                    Vec::new()
                } else {
                    vec![json!({ "role": "user", "content": s })]
                };
            }
        },
        other => other.clone(),
    };
    let Some(arr) = parsed.as_array() else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for item in arr {
        let Some(obj) = item.as_object() else {
            continue;
        };
        let raw_role = obj
            .get("role")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_ascii_lowercase();
        let role = match raw_role.as_str() {
            "char" | "model" | "assistant" | "bot" => "assistant",
            "system" | "sys" => "system",
            _ => "user",
        };
        let content_val = obj
            .get("content")
            .or_else(|| obj.get("data"))
            .or_else(|| obj.get("text"));
        let content = match content_val {
            Some(Value::String(s)) => s.clone(),
            Some(Value::Null) | None => String::new(),
            Some(other) => other.to_string(),
        };
        out.push(json!({ "role": role, "content": content }));
    }
    out
}

pub fn estimate_token_count(text: &str) -> usize {
    if text.is_empty() {
        return 0;
    }
    let mut ascii_chars = 0usize;
    let mut non_ascii_chars = 0usize;
    for ch in text.chars() {
        if (ch as u32) <= 0x7f {
            ascii_chars += 1;
        } else {
            non_ascii_chars += 1;
        }
    }
    ascii_chars.div_ceil(4) + non_ascii_chars
}

pub fn lua_options_val_to_array(val: &Value) -> Vec<String> {
    match val {
        Value::Array(arr) => arr.iter().map(value_to_string).collect(),
        Value::Object(obj) => {
            let mut pairs: Vec<(usize, String)> = obj
                .iter()
                .filter_map(|(k, v)| k.parse::<usize>().ok().map(|n| (n, value_to_string(v))))
                .collect();
            pairs.sort_by_key(|(n, _)| *n);
            pairs.into_iter().map(|(_, v)| v).collect()
        }
        _ => Vec::new(),
    }
}

pub fn value_to_string(v: &Value) -> String {
    match v {
        Value::Null => String::new(),
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => n.to_string(),
        Value::String(s) => s.clone(),
        other => serde_json::to_string(other).unwrap_or_default(),
    }
}

pub fn build_asset_path_index(
    char_obj: Option<&Value>,
    modules: &[Value],
) -> HashMap<String, String> {
    let mut map: HashMap<String, String> = HashMap::new();
    let media_ext_re = Regex::with_flags(
        r"\.(?:webp|png|jpe?g|gif|mp4|webm|avi|m4p|m4v|mp3|wav|ogg)$",
        "i",
    )
    .expect("valid ext regex");

    let mut add_entry = |raw_name: &str, raw_path: &str, ext: &str| {
        let name = raw_name.trim();
        let p = raw_path.trim();
        if name.is_empty() || p.is_empty() {
            return;
        }
        map.entry(name.to_string()).or_insert_with(|| p.to_string());
        let lower = name.to_ascii_lowercase();
        map.entry(lower.clone()).or_insert_with(|| p.to_string());
        if let Some(m) = media_ext_re.find(&lower) {
            let no_ext = &lower[..m.start()];
            if !no_ext.is_empty() {
                map.entry(no_ext.to_string())
                    .or_insert_with(|| p.to_string());
            }
        }
        if !ext.is_empty() && !lower.contains('.') {
            let with_ext = format!("{lower}.{}", ext.to_ascii_lowercase());
            map.entry(with_ext).or_insert_with(|| p.to_string());
        }
    };

    let mut push_list = |arr_opt: Option<&Vec<Value>>| {
        let Some(arr) = arr_opt else {
            return;
        };
        for item in arr {
            if let Some(tuple) = item.as_array() {
                let n = tuple.first().and_then(Value::as_str).unwrap_or("");
                let p = tuple.get(1).and_then(Value::as_str).unwrap_or("");
                let ext = tuple.get(2).and_then(Value::as_str).unwrap_or("");
                add_entry(n, p, ext);
            } else if let Some(obj) = item.as_object() {
                let n = obj.get("name").and_then(Value::as_str).unwrap_or("");
                let p = obj
                    .get("key")
                    .and_then(Value::as_str)
                    .or_else(|| obj.get("path").and_then(Value::as_str))
                    .unwrap_or("");
                let ext = obj.get("ext").and_then(Value::as_str).unwrap_or("");
                add_entry(n, p, ext);
            }
        }
    };

    if let Some(ch) = char_obj {
        push_list(ch.get("additionalAssets").and_then(Value::as_array));
        push_list(ch.get("emotionImages").and_then(Value::as_array));
    }
    for m in modules {
        push_list(m.get("assets").and_then(Value::as_array));
    }

    map
}

fn escape_html_basic(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(ch),
        }
    }
    out
}

fn normalize_leave_hud_body(s: &str) -> String {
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

fn replace_all_regex_fn<F>(input: &str, re: &Regex, mut f: F) -> String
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn regex_bucket_and_order_sorting() {
        let scripts = vec![
            json!({ "type": "editoutput", "in": "A", "out": "B", "ableFlag": true, "flag": "<order 1>g" }),
            json!({ "type": "editoutput", "in": "B", "out": "C", "ableFlag": true, "flag": "<move_bottom>g" }),
            json!({ "type": "editoutput", "in": "C", "out": "D", "ableFlag": true, "flag": "<order 10>g" }),
            json!({ "type": "editoutput", "in": "A", "out": "Z", "ableFlag": true, "flag": "<move_top>g" }),
        ];
        // move_top turns A->Z first, then C->D (order 10), then A->B (never matches), then B->C.
        let out = run_regex_scripts("editoutput", "A C", &scripts, |s| s.to_string());
        assert_eq!(out, "Z D");
    }

    #[test]
    fn regex_captures_named_groups_and_cbs() {
        let scripts = vec![json!({
            "type": "editdisplay",
            "in": r"<(?<tag>mood):(\w+)>",
            "out": "[$<tag>=$2|$&|$$|{{char}}]",
            "ableFlag": true,
            "flag": "<ignore_case><no_end_nl>g"
        })];
        let out = run_regex_scripts("editdisplay", "hi <MOOD:happy>!\r\n", &scripts, |s| {
            s.replace("{{char}}", "Risu")
        });
        assert_eq!(out, "hi [MOOD=happy|<MOOD:happy>|$|Risu]!\n");
    }

    #[test]
    fn regex_cbs_in_pattern_and_no_g() {
        let scripts = vec![json!({
            "type": "editinput",
            "in": "{{word}}",
            "out": "X",
            "ableFlag": true,
            "flag": "<cbs><no_g>"
        })];
        let out = run_regex_scripts("editinput", "foo foo", &scripts, |s| {
            s.replace("{{word}}", "foo")
        });
        assert_eq!(out, "X foo");
    }

    #[test]
    fn asset_index_preserves_meaningful_dots_and_strips_media_ext() {
        let char_obj = json!({
            "additionalAssets": [
                ["doggysex.cum", "assets/a1.png"],
                ["happy.png", "assets/happy.png"],
                ["idle", "assets/idle.webp", "webp"]
            ]
        });
        let idx = build_asset_path_index(Some(&char_obj), &[]);
        assert_eq!(
            idx.get("doggysex.cum").map(String::as_str),
            Some("assets/a1.png")
        );
        assert!(!idx.contains_key("doggysex"));
        assert_eq!(
            idx.get("happy").map(String::as_str),
            Some("assets/happy.png")
        );
        assert_eq!(
            idx.get("idle.webp").map(String::as_str),
            Some("assets/idle.webp")
        );
    }

    #[test]
    fn normalize_prompt_messages_from_lua_handles_plain_strings_aliases_and_scalars() {
        let plain = normalize_prompt_messages_from_lua(&json!("Hello Lua"));
        assert_eq!(
            plain,
            vec![json!({ "role": "user", "content": "Hello Lua" })]
        );

        let json_str = normalize_prompt_messages_from_lua(&json!("\"Quoted prompt\""));
        assert_eq!(
            json_str,
            vec![json!({ "role": "user", "content": "Quoted prompt" })]
        );

        let aliases = normalize_prompt_messages_from_lua(&json!([
            { "role": "sys", "content": "System rules" },
            { "role": "bot", "data": 42 },
            { "role": "user", "text": true }
        ]));
        assert_eq!(
            aliases,
            vec![
                json!({ "role": "system", "content": "System rules" }),
                json!({ "role": "assistant", "content": "42" }),
                json!({ "role": "user", "content": "true" }),
            ]
        );
    }

    #[test]
    fn leave_display_compat_renders_statusdata_ooc_and_thought_cards() {
        let mut vars = HashMap::new();
        vars.insert("toggle_thought_display".into(), "1".into());
        let src = "<thinking>내부 추론</thinking>\n“커피요.”\n\n<statusdata>\n📖 Leave HUD · 2026.11.05\n• 얽결: 호기심\n</statusdata>\n\n<img class=\"msg-img\" src=\"a1.png\" />\n<ooc>노트</ooc>";
        let rendered = apply_leave_preset_display_compat(src, &vars);
        assert!(rendered.contains("<details class=\"leave-thought-box\"><summary>💭 생각의 사슬</summary><div class=\"leave-thought-body\">내부 추론</div></details>"));
        assert!(rendered.contains("<details class=\"leave-hud-card\"><summary>📖 Leave HUD · 2026.11.05</summary><div class=\"leave-hud-body\">• 억결: 호기심</div></details>"));
        assert!(rendered.contains("<img class=\"msg-img\" src=\"a1.png\" />"));
        assert!(rendered.contains("<div class=\"leave-ooc-card\">"));

        vars.insert("toggle_state_tracker".into(), "2".into());
        let stripped = apply_leave_preset_display_compat(src, &vars);
        assert!(!stripped.contains("leave-hud-card"));
        assert!(!stripped.contains("<statusdata>"));

        let multi_thought = "<thinking>t1</thinking>\n<Thoughts>t2</Thoughts>\n<thought>t3</thought>\n<think>t4</think>\n본문입니다.\n<img class=\"msg-img\" src=\"a1.png\" />";
        let mut shown_vars = HashMap::new();
        shown_vars.insert("toggle_thought_display".into(), "1".into());
        let shown = apply_leave_preset_display_compat(multi_thought, &shown_vars);
        assert!(shown.contains("<details class=\"leave-thought-box\"><summary>💭 생각의 사슬</summary><div class=\"leave-thought-body\">t1</div></details>"));
        assert!(shown.contains("<details class=\"leave-thought-box\"><summary>💭 생각의 사슬</summary><div class=\"leave-thought-body\">t2</div></details>"));

        let mut hidden_vars = HashMap::new();
        hidden_vars.insert("toggle_thought_display".into(), "0".into());
        let hidden = apply_leave_preset_display_compat(multi_thought, &hidden_vars);
        assert!(!hidden.contains("t1"));
        assert!(!hidden.contains("t2"));
        assert!(!hidden.contains("t3"));
        assert!(!hidden.contains("t4"));
        assert!(!hidden.contains("<Thoughts>"));
        assert!(!hidden.contains("leave-thought-box"));
        assert!(hidden.contains("본문입니다."));
        assert!(hidden.contains("<img class=\"msg-img\" src=\"a1.png\" />"));

        let default_hidden = apply_leave_preset_display_compat(multi_thought, &HashMap::new());
        assert!(!default_hidden.contains("t1"));
        assert!(!default_hidden.contains("t2"));
        assert!(!default_hidden.contains("t3"));
        assert!(!default_hidden.contains("t4"));
        assert!(default_hidden.contains("본문입니다."));
        assert!(default_hidden.contains("<img class=\"msg-img\" src=\"a1.png\" />"));
    }
}
