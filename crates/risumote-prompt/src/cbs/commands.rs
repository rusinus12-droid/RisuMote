// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! CBS command dispatch, date formatting, HTML escaping, asset macros.

#[allow(unused_imports)]
use super::*;

pub(crate) fn format_cbs_datetime(fmt: &str) -> String {
    let d = Local::now();
    let days = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
    let yyyy = format!("{:04}", d.year());
    let yy = yyyy.get(yyyy.len().saturating_sub(2)..).unwrap_or("00");
    let mm = format!("{:02}", d.month());
    let dd = format!("{:02}", d.day());
    let hh = format!("{:02}", d.hour());
    let min = format!("{:02}", d.minute());
    let ss = format!("{:02}", d.second());
    let ddd = days[d.weekday().num_days_from_sunday() as usize];

    let template = if fmt.trim().is_empty() {
        "HH:mm:ss"
    } else {
        fmt.trim()
    };
    let mut out = String::with_capacity(template.len());
    let mut i = 0;
    while i < template.len() {
        let rest = &template[i..];
        if rest.starts_with("YYYY") {
            out.push_str(&yyyy);
            i += 4;
        } else if rest.starts_with("YY") {
            out.push_str(yy);
            i += 2;
        } else if rest.starts_with("MM") {
            out.push_str(&mm);
            i += 2;
        } else if rest.starts_with("DD") {
            out.push_str(&dd);
            i += 2;
        } else if rest.starts_with("HH") {
            out.push_str(&hh);
            i += 2;
        } else if rest.starts_with("mm") {
            out.push_str(&min);
            i += 2;
        } else if rest.starts_with("ss") {
            out.push_str(&ss);
            i += 2;
        } else if rest.starts_with("ddd") {
            out.push_str(ddd);
            i += 3;
        } else if let Some(ch) = rest.chars().next() {
            out.push(ch);
            i += ch.len_utf8();
        }
    }
    out
}

pub fn escape_cbs_html(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

pub(crate) fn unescape_cbs_html(s: &str) -> String {
    s.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&amp;", "&")
}

/// Evaluates RisuAI Curly-Brace Syntax (`{{...}}`) against `ctx`.
pub fn eval_preset_cbs(input: &str, ctx: &mut CbsContext) -> String {
    eval_preset_cbs_inner(input, ctx, 0)
}

pub(crate) fn eval_preset_cbs_inner(str_in: &str, ctx: &mut CbsContext, depth: usize) -> String {
    if !str_in.contains("{{") || depth > 200 {
        return str_in.to_string();
    }
    let mut out = String::with_capacity(str_in.len());
    let mut pos = 0usize;
    while pos < str_in.len() {
        let Some(rel_open) = str_in[pos..].find("{{") else {
            out.push_str(&str_in[pos..]);
            break;
        };
        let open_idx = pos + rel_open;
        out.push_str(&str_in[pos..open_idx]);
        let Some(close_idx) = find_matching_cbs_close(str_in, open_idx) else {
            out.push_str(&str_in[open_idx..]);
            break;
        };
        let inner = &str_in[open_idx + 2..close_idx];
        let trimmed = inner.trim();

        if trimmed.starts_with("//") {
            pos = close_idx + 2;
            continue;
        }

        if let Some((rendered, next_pos)) =
            eval_cbs_block_if_present(str_in, open_idx, close_idx, trimmed, ctx, depth)
        {
            out.push_str(&rendered);
            pos = next_pos;
            continue;
        }

        if let Some(expr) = trimmed.strip_prefix('?') {
            let evaluated = eval_preset_cbs_inner(expr, ctx, depth + 1);
            out.push_str(&eval_simple_cbs_expr(&evaluated));
            pos = close_idx + 2;
            continue;
        }

        if let Some(asset_out) = try_eval_asset_macro(inner, ctx, depth) {
            out.push_str(&asset_out);
            pos = close_idx + 2;
            continue;
        }

        let parts = split_cbs_top_level_args(inner);
        let raw_cmd = parts.first().copied().unwrap_or("");
        let eval_raw_cmd = if raw_cmd.contains("{{") {
            eval_preset_cbs_inner(raw_cmd, ctx, depth + 1)
        } else {
            raw_cmd.to_string()
        };
        let mut cmd = eval_raw_cmd.trim().to_ascii_lowercase();
        let mut args: Vec<String> = parts[1..]
            .iter()
            .map(|a| eval_preset_cbs_inner(a, ctx, depth + 1))
            .collect();
        if parts.len() == 1 {
            if let Some(colon_idx) = eval_raw_cmd.find(':') {
                cmd = eval_raw_cmd[..colon_idx].trim().to_ascii_lowercase();
                args = vec![eval_preset_cbs_inner(
                    &eval_raw_cmd[colon_idx + 1..],
                    ctx,
                    depth + 1,
                )];
            }
        }

        if let Some(replaced) = eval_cbs_command(&cmd, &args, ctx, depth) {
            out.push_str(&replaced);
        } else {
            out.push_str(&str_in[open_idx..close_idx + 2]);
        }
        pos = close_idx + 2;
    }
    out
}

pub(crate) fn try_eval_asset_macro(
    inner: &str,
    ctx: &mut CbsContext,
    depth: usize,
) -> Option<String> {
    let trimmed_start = inner.trim_start();
    for kw in [
        "inlayed", "inlay", "emotion", "image", "asset", "path", "raw", "img",
    ] {
        if let Some(rest) = strip_ci_prefix(trimmed_start, kw) {
            if let Some(arg) = rest.strip_prefix("::") {
                if !arg.is_empty() {
                    let resolved = eval_preset_cbs_inner(arg, ctx, depth + 1)
                        .trim()
                        .to_string();
                    return Some(format!("{{{{{kw}::{resolved}}}}}"));
                }
            }
        }
    }
    None
}

pub(crate) fn eval_cbs_command(
    cmd: &str,
    args: &[String],
    ctx: &mut CbsContext,
    depth: usize,
) -> Option<String> {
    let arg0 = args.first().map(String::as_str).unwrap_or("");
    let arg1 = args.get(1).map(String::as_str).unwrap_or("");
    let arg2 = args.get(2).map(String::as_str).unwrap_or("");

    let replaced = match cmd {
        "getglobalvar" | "globalvar" | "toggle" => {
            let k = arg0.trim();
            if let Some(v) = ctx.global_vars.get(k) {
                v.clone()
            } else if !k.is_empty() && !k.starts_with("toggle_") {
                ctx.global_vars
                    .get(&format!("toggle_{k}"))
                    .cloned()
                    .unwrap_or_else(|| "null".to_string())
            } else {
                "null".to_string()
            }
        }
        "getvar" | "getchatvar" | "var" => {
            let k = arg0.trim();
            if let Some(v) = ctx.chat_vars.get(k) {
                v.clone()
            } else if let Some(v) = ctx.global_vars.get(k) {
                v.clone()
            } else {
                "null".to_string()
            }
        }
        "setvar" => {
            let k = arg0.trim();
            if !k.is_empty() {
                let v = if args.len() > 1 {
                    args[1..].join("::")
                } else {
                    String::new()
                };
                ctx.chat_vars.insert(k.to_string(), v);
            }
            String::new()
        }
        "setdefaultvar" => {
            let k = arg0.trim();
            if !k.is_empty() {
                let empty_or_null = ctx
                    .chat_vars
                    .get(k)
                    .is_none_or(|v| v.is_empty() || v == "null");
                if empty_or_null {
                    let v = if args.len() > 1 {
                        args[1..].join("::")
                    } else {
                        String::new()
                    };
                    ctx.chat_vars.insert(k.to_string(), v);
                }
            }
            String::new()
        }
        "addvar" | "subvar" | "mulvar" | "divvar" => {
            let k = arg0.trim();
            if !k.is_empty() {
                let operand = parse_js_number(arg1).unwrap_or(0.0);
                let cur_num = ctx
                    .chat_vars
                    .get(k)
                    .and_then(|s| parse_js_number(s))
                    .unwrap_or(0.0);
                let next = match cmd {
                    "addvar" => cur_num + operand,
                    "subvar" => cur_num - operand,
                    "mulvar" => cur_num * operand,
                    _ => {
                        if operand == 0.0 {
                            0.0
                        } else {
                            cur_num / operand
                        }
                    }
                };
                ctx.chat_vars.insert(k.to_string(), format_js_number(next));
            }
            String::new()
        }
        "tempvar" | "gettempvar" => {
            let k = arg0.trim();
            ctx.temp_vars.get(k).cloned().unwrap_or_default()
        }
        "settempvar" => {
            let k = arg0.trim();
            if !k.is_empty() {
                let v = if args.len() > 1 {
                    args[1..].join("::")
                } else {
                    String::new()
                };
                ctx.temp_vars.insert(k.to_string(), v);
            }
            String::new()
        }
        "slot" => {
            let k = arg0.trim();
            if !k.is_empty() {
                ctx.slots.get(k).cloned().unwrap_or_default()
            } else {
                ctx.first_slot_value().unwrap_or("").to_string()
            }
        }
        "array" | "makearray" | "a" => serde_json::to_string(args).unwrap_or_else(|_| "[]".into()),
        "length" => {
            let trimmed_val = arg0.trim();
            if trimmed_val.starts_with('[') {
                if let Ok(Value::Array(parsed)) = serde_json::from_str::<Value>(trimmed_val) {
                    return Some(parsed.len().to_string());
                }
            }
            arg0.chars().count().to_string()
        }
        "chat_index" | "chatindex" | "chat_id" => {
            let fallback = if ctx.chat_list.is_empty() {
                0isize
            } else {
                (ctx.chat_list.len() - 1) as isize
            };
            ctx.chat_index
                .or(ctx.last_message_id)
                .unwrap_or(fallback)
                .to_string()
        }
        "lastmessageid" | "last_message_id" => {
            let fallback = if ctx.chat_list.is_empty() {
                0isize
            } else {
                (ctx.chat_list.len() - 1) as isize
            };
            ctx.last_message_id.unwrap_or(fallback).to_string()
        }
        "message_count" | "msgcount" => ctx.chat_list.len().to_string(),
        "is_first_msg" | "isfirstmsg" => {
            if matches!(ctx.chat_index, Some(-1 | 0)) {
                "1".to_string()
            } else {
                "0".to_string()
            }
        }
        "is_last_msg" | "islastmsg" => {
            let fallback = if ctx.chat_list.is_empty() {
                0isize
            } else {
                (ctx.chat_list.len() - 1) as isize
            };
            let last_id = ctx.last_message_id.unwrap_or(fallback);
            if ctx.chat_index == Some(last_id) {
                "1".to_string()
            } else {
                "0".to_string()
            }
        }
        "role" => ctx.msg_role.clone(),
        "lastmessage" => ctx
            .chat_list
            .last()
            .map(|m| m.content.clone())
            .unwrap_or_default(),
        "lastcharmessage" => ctx
            .chat_list
            .iter()
            .rev()
            .find(|m| m.role != "user")
            .map(|m| m.content.clone())
            .unwrap_or_default(),
        "lastusermessage" => ctx
            .chat_list
            .iter()
            .rev()
            .find(|m| m.role == "user")
            .map(|m| m.content.clone())
            .unwrap_or_default(),
        "firstmessage" => ctx.first_message.clone(),
        "source" => match arg0.trim().to_ascii_lowercase().as_str() {
            "user" => ctx.user_icon_url.clone(),
            "char" => ctx.char_image_url.clone(),
            _ => String::new(),
        },
        "button" => {
            let lbl = arg0.trim();
            let trig = arg1.trim();
            if trig.is_empty() {
                String::new()
            } else {
                let text = if lbl.is_empty() { trig } else { lbl };
                format!(
                    "<button type=\"button\" class=\"risu-cbs-btn\" risu-trigger=\"{}\">{}</button>",
                    escape_cbs_html(trig),
                    escape_cbs_html(text)
                )
            }
        }
        "assetlist" | "char_assetlist" => {
            serde_json::to_string(&ctx.char_asset_names).unwrap_or_else(|_| "[]".into())
        }
        "emotionlist" => serde_json::to_string(&ctx.emotion_names).unwrap_or_else(|_| "[]".into()),
        "module_assetlist" | "moduleassetlist" => {
            let ns = args.join("::");
            let ns_trim = ns.trim();
            let list: Vec<String> = if !ns_trim.is_empty() {
                ctx.module_asset_map
                    .get(ns_trim)
                    .or_else(|| ctx.module_asset_map.get(&ns_trim.to_ascii_lowercase()))
                    .cloned()
                    .unwrap_or_default()
            } else {
                let mut seen = BTreeSet::new();
                let mut out = Vec::new();
                for arr in ctx.module_asset_map.values() {
                    for item in arr {
                        if seen.insert(item.clone()) {
                            out.push(item.clone());
                        }
                    }
                }
                out
            };
            serde_json::to_string(&list).unwrap_or_else(|_| "[]".into())
        }
        "previous_chat_log" | "previouschatlog" => {
            let idx = arg0.trim().parse::<usize>().ok();
            idx.and_then(|i| ctx.chat_list.get(i))
                .map(|m| m.content.clone())
                .unwrap_or_default()
        }
        "history" | "raw_history" => {
            let sub = arg0.trim().to_ascii_lowercase();
            let items: Vec<String> = if sub == "role" {
                ctx.chat_list
                    .iter()
                    .map(|m| {
                        let r = if m.role == "user" { "user" } else { "char" };
                        format!("{r}: {}", m.content)
                    })
                    .collect()
            } else {
                ctx.chat_list.iter().map(|m| m.content.clone()).collect()
            };
            serde_json::to_string(&items).unwrap_or_else(|_| "[]".into())
        }
        "position" => {
            let pos_key = arg0.trim();
            let bare = pos_key.strip_prefix("pt_").unwrap_or(pos_key);
            let list = ctx
                .pt_positions
                .get(pos_key)
                .or_else(|| ctx.pt_positions.get(&format!("pt_{pos_key}")))
                .or_else(|| ctx.pt_positions.get(bare));
            list.map(|v| {
                v.iter()
                    .filter(|s| !s.is_empty())
                    .cloned()
                    .collect::<Vec<_>>()
                    .join("\n\n")
            })
            .unwrap_or_default()
        }
        "random" => {
            let mut choices: Vec<String> = if args.len() == 1 {
                if arg0.contains(':') {
                    arg0.split(':').map(ToString::to_string).collect()
                } else if arg0.contains(',') {
                    arg0.split(',').map(ToString::to_string).collect()
                } else {
                    vec![arg0.to_string()]
                }
            } else {
                args.to_vec()
            };
            if choices.is_empty() {
                String::new()
            } else {
                let idx = rand::thread_rng().gen_range(0..choices.len());
                choices.swap_remove(idx)
            }
        }
        "roll" => {
            let spec = if arg0.trim().is_empty() {
                "20"
            } else {
                arg0.trim()
            };
            let mut rng = rand::thread_rng();
            if let Some((lhs, rhs)) = spec.split_once(['d', 'D']) {
                if let (Ok(cnt_raw), Ok(sides_raw)) = (lhs.parse::<usize>(), rhs.parse::<usize>()) {
                    let cnt = cnt_raw.clamp(1, 100);
                    let sides = sides_raw.max(1);
                    let total: usize = (0..cnt).map(|_| rng.gen_range(1..=sides)).sum();
                    return Some(total.to_string());
                }
            }
            let sides = spec.parse::<usize>().unwrap_or(20).max(1);
            rng.gen_range(1..=sides).to_string()
        }
        "time" => format_cbs_datetime(if arg0.is_empty() { "HH:mm:ss" } else { arg0 }),
        "date" => format_cbs_datetime(if arg0.is_empty() { "YYYY-MM-DD" } else { arg0 }),
        "isodate" => Utc::now().format("%Y-%m-%d").to_string(),
        "isotime" => Utc::now().format("%H:%M:%S").to_string(),
        "unixtime" => Utc::now().timestamp().to_string(),
        "idle_duration" | "idleduration" => {
            if let Some(last_ms) = ctx.last_user_message_time.filter(|&t| t > 0) {
                let now_ms = Utc::now().timestamp_millis();
                let secs = ((now_ms - last_ms) / 1000).max(0);
                if secs < 60 {
                    format!("{secs}s")
                } else if secs < 3600 {
                    format!("{}m", secs / 60)
                } else {
                    format!("{}h", secs / 3600)
                }
            } else {
                "0s".to_string()
            }
        }
        "ruby" => format!("<ruby>{arg0}<rt>{arg1}</rt></ruby>"),
        "u" | "unicode" => u32::from_str_radix(arg0.trim(), 16)
            .ok()
            .and_then(char::from_u32)
            .map(|c| c.to_string())
            .unwrap_or_default(),
        "calc" => eval_simple_cbs_expr(&args.join("::")),
        "call" => {
            if ctx.call_stack <= 20 {
                let func_name = arg0.trim();
                if let Some(fn_def) = ctx.functions.get(func_name).cloned() {
                    let mut fn_body = fn_def.data;
                    for (ai, val) in args.iter().enumerate() {
                        fn_body = fn_body.replace(&format!("{{{{arg::{ai}}}}}"), val);
                    }
                    let prev_args = ctx.call_args.replace(args.to_vec());
                    ctx.call_stack += 1;
                    let rendered = eval_preset_cbs_inner(&fn_body, ctx, depth + 1);
                    ctx.call_stack -= 1;
                    ctx.call_args = prev_args;
                    rendered
                } else {
                    String::new()
                }
            } else {
                String::new()
            }
        }
        "arg" => arg0
            .trim()
            .parse::<usize>()
            .ok()
            .and_then(|idx| ctx.call_args.as_ref().and_then(|a| a.get(idx)))
            .cloned()
            .unwrap_or_default(),
        "return" => arg0.to_string(),
        "equal" | "eq" | "==" => {
            let num_eq = cmd != "equal"
                && parse_js_number(arg0).is_some()
                && parse_js_number(arg1).is_some()
                && parse_js_number(arg0) == parse_js_number(arg1);
            if arg0 == arg1 || num_eq {
                "1".to_string()
            } else {
                "0".to_string()
            }
        }
        "notequal" | "not_equal" | "neq" | "!=" => {
            let num_eq = !matches!(cmd, "notequal" | "not_equal")
                && parse_js_number(arg0).is_some()
                && parse_js_number(arg1).is_some()
                && parse_js_number(arg0) == parse_js_number(arg1);
            if arg0 != arg1 && !num_eq {
                "1".to_string()
            } else {
                "0".to_string()
            }
        }
        "any" | "or" => {
            if args.iter().any(|x| is_cbs_truthy(x)) {
                "1".to_string()
            } else {
                "0".to_string()
            }
        }
        "all" | "and" => {
            if !args.is_empty() && args.iter().all(|x| is_cbs_truthy(x)) {
                "1".to_string()
            } else {
                "0".to_string()
            }
        }
        "not" => {
            if is_cbs_truthy(arg0) {
                "0".to_string()
            } else {
                "1".to_string()
            }
        }
        "greater" | "gt" | "greaterthan" | "greater_than" | ">" => {
            if parse_js_number(arg0).unwrap_or(f64::NAN) > parse_js_number(arg1).unwrap_or(f64::NAN)
            {
                "1".to_string()
            } else {
                "0".to_string()
            }
        }
        "less" | "lt" | "lessthan" | "less_than" | "<" => {
            if parse_js_number(arg0).unwrap_or(f64::NAN) < parse_js_number(arg1).unwrap_or(f64::NAN)
            {
                "1".to_string()
            } else {
                "0".to_string()
            }
        }
        "greater_equal" | "greaterequal" | "gte" | "greaterthanequal" | "greater_than_equal"
        | ">=" => {
            if parse_js_number(arg0).unwrap_or(f64::NAN)
                >= parse_js_number(arg1).unwrap_or(f64::NAN)
            {
                "1".to_string()
            } else {
                "0".to_string()
            }
        }
        "less_equal" | "lessequal" | "lte" | "lessthanequal" | "less_than_equal" | "<=" => {
            if parse_js_number(arg0).unwrap_or(f64::NAN)
                <= parse_js_number(arg1).unwrap_or(f64::NAN)
            {
                "1".to_string()
            } else {
                "0".to_string()
            }
        }
        "trim" => args.join("::").trim().to_string(),
        "lower" | "lowercase" => args.join("::").to_lowercase(),
        "upper" | "uppercase" => args.join("::").to_uppercase(),
        "abs" => format_js_number(parse_js_number(arg0).unwrap_or(0.0).abs()),
        "round" => format_js_number(js_round(parse_js_number(arg0).unwrap_or(0.0))),
        "floor" => format_js_number(parse_js_number(arg0).unwrap_or(0.0).floor()),
        "ceil" => format_js_number(parse_js_number(arg0).unwrap_or(0.0).ceil()),
        "rem" | "mod" => {
            let a = parse_js_number(arg0).unwrap_or(0.0);
            let b = parse_js_number(arg1).unwrap_or(0.0);
            if b == 0.0 {
                "0".to_string()
            } else {
                format_js_number(a % b)
            }
        }
        "fixnum" | "tofixed" => {
            let n = parse_js_number(arg0).unwrap_or(0.0);
            let dec = (parse_js_number(arg1).unwrap_or(0.0).trunc() as i64).clamp(0, 20) as usize;
            format!("{n:.dec$}")
        }
        "substr" | "substring" | "slice" => {
            let chars: Vec<char> = arg0.chars().collect();
            let len = chars.len() as i64;
            let raw_start = parse_js_number(arg1).unwrap_or(0.0).trunc() as i64;
            let norm_idx = |v: i64| -> usize {
                if cmd == "slice" {
                    if v < 0 {
                        (len + v).max(0) as usize
                    } else {
                        v.min(len) as usize
                    }
                } else {
                    v.clamp(0, len) as usize
                }
            };
            let s_idx = norm_idx(raw_start);
            if args.len() > 2 {
                let raw_end = parse_js_number(arg2).unwrap_or(0.0).trunc() as i64;
                let e_idx = norm_idx(raw_end);
                if cmd == "substring" && s_idx > e_idx {
                    chars[e_idx..s_idx].iter().collect()
                } else if e_idx <= s_idx {
                    String::new()
                } else {
                    chars[s_idx..e_idx].iter().collect()
                }
            } else {
                chars[s_idx..].iter().collect()
            }
        }
        "tonumber" => format_js_number(parse_js_number(arg0).unwrap_or(0.0)),
        "min" => args
            .iter()
            .filter_map(|x| parse_js_number(x))
            .reduce(f64::min)
            .map(format_js_number)
            .unwrap_or_else(|| "0".to_string()),
        "max" => args
            .iter()
            .filter_map(|x| parse_js_number(x))
            .reduce(f64::max)
            .map(format_js_number)
            .unwrap_or_else(|| "0".to_string()),
        "sum" => {
            let sum: f64 = args.iter().map(|x| parse_js_number(x).unwrap_or(0.0)).sum();
            format_js_number(sum)
        }
        "contains" | "includes" => {
            let mut found = arg0.contains(arg1);
            if !found && cmd == "includes" && arg0.trim().starts_with('[') {
                if let Ok(Value::Array(arr)) = serde_json::from_str::<Value>(arg0.trim()) {
                    found = arr.iter().any(|x| json_scalar_to_string(x) == arg1);
                }
            }
            if found {
                "1".to_string()
            } else {
                "0".to_string()
            }
        }
        "index_of" | "indexof" => {
            if arg0.trim().starts_with('[') {
                if let Ok(Value::Array(arr)) = serde_json::from_str::<Value>(arg0.trim()) {
                    let idx = arr
                        .iter()
                        .position(|x| json_scalar_to_string(x) == arg1)
                        .map(|i| i as i64)
                        .unwrap_or(-1);
                    return Some(idx.to_string());
                }
                return Some("-1".to_string());
            }
            let idx = arg0
                .find(arg1)
                .map(|byte_pos| arg0[..byte_pos].chars().count() as i64)
                .unwrap_or(-1);
            idx.to_string()
        }
        "split" => {
            let sep = if args.len() > 1 { arg1 } else { "," };
            let items: Vec<&str> = arg0.split(sep).collect();
            serde_json::to_string(&items).unwrap_or_else(|_| "[]".into())
        }
        "join" => {
            let raw_arr = arg0.trim();
            let sep = if args.len() > 1 { arg1 } else { "," };
            let items: Vec<String> = if raw_arr.starts_with('[') {
                serde_json::from_str::<Value>(raw_arr)
                    .ok()
                    .and_then(|v| match v {
                        Value::Array(a) => {
                            Some(a.iter().map(json_scalar_to_string).collect::<Vec<_>>())
                        }
                        _ => None,
                    })
                    .unwrap_or_default()
            } else if !raw_arr.is_empty() {
                raw_arr.split('§').map(ToString::to_string).collect()
            } else {
                Vec::new()
            };
            items.join(sep)
        }
        "array_element" | "arrayelement" => {
            let raw_arr = arg0.trim();
            let idx = parse_js_number(arg1).unwrap_or(0.0).trunc() as i64;
            if let Ok(Value::Array(items)) = serde_json::from_str::<Value>(raw_arr) {
                let len = items.len() as i64;
                let ri = if idx < 0 { len + idx } else { idx };
                if ri >= 0 && ri < len {
                    json_scalar_to_string(&items[ri as usize])
                } else {
                    String::new()
                }
            } else {
                String::new()
            }
        }
        "array_length" | "arraylength" => {
            let len = if let Ok(Value::Array(items)) = serde_json::from_str::<Value>(arg0.trim()) {
                items.len()
            } else {
                0
            };
            len.to_string()
        }
        "dictelement" | "dict_element" | "object_element" => {
            if let Ok(Value::Object(map)) = serde_json::from_str::<Value>(arg0.trim()) {
                map.get(arg1).map(json_scalar_to_string).unwrap_or_default()
            } else {
                String::new()
            }
        }
        "startswith" => {
            if arg0.starts_with(arg1) {
                "1".to_string()
            } else {
                "0".to_string()
            }
        }
        "endswith" => {
            if arg0.ends_with(arg1) {
                "1".to_string()
            } else {
                "0".to_string()
            }
        }
        "replace" => arg0.replace(arg1, arg2),
        "capitalize" => {
            let s = args.join("::");
            let mut chars = s.chars();
            match chars.next() {
                Some(first) => format!("{}{}", first.to_uppercase(), chars.as_str()),
                None => String::new(),
            }
        }
        "ltrim" => args.join("::").trim_start().to_string(),
        "rtrim" => args.join("::").trim_end().to_string(),
        "padstart" | "padend" => {
            let target_len = (parse_js_number(arg1).unwrap_or(0.0).trunc().max(0.0)) as usize;
            let fill = if args.len() > 2 && !arg2.is_empty() {
                arg2
            } else {
                " "
            };
            let cur_len = arg0.chars().count();
            if cur_len >= target_len {
                arg0.to_string()
            } else {
                let needed = target_len - cur_len;
                let pad: String = fill.chars().cycle().take(needed).collect();
                if cmd == "padstart" {
                    format!("{pad}{arg0}")
                } else {
                    format!("{arg0}{pad}")
                }
            }
        }
        "repeat" => {
            let cnt = (parse_js_number(arg1).unwrap_or(0.0).trunc() as i64).clamp(0, 1000) as usize;
            arg0.repeat(cnt)
        }
        "reverse" => {
            let s = args.join("::");
            if s.trim().starts_with('[') {
                if let Ok(Value::Array(mut arr)) = serde_json::from_str::<Value>(s.trim()) {
                    arr.reverse();
                    return Some(serde_json::to_string(&arr).unwrap_or_else(|_| "[]".to_string()));
                }
            }
            s.chars().rev().collect()
        }
        "escape" => escape_cbs_html(&args.join("::")),
        "unescape" => unescape_cbs_html(&args.join("::")),
        "object_keys" | "object_values" => {
            if let Ok(Value::Object(map)) = serde_json::from_str::<Value>(arg0.trim()) {
                if cmd == "object_keys" {
                    let keys: Vec<&String> = map.keys().collect();
                    serde_json::to_string(&keys).unwrap_or_else(|_| "[]".into())
                } else {
                    let vals: Vec<&Value> = map.values().collect();
                    serde_json::to_string(&vals).unwrap_or_else(|_| "[]".into())
                }
            } else {
                "[]".to_string()
            }
        }
        "makedict" | "dict" => {
            let mut map = serde_json::Map::new();
            for pair in args {
                if let Some(eq_idx) = pair.find('=') {
                    if eq_idx > 0 {
                        let k = pair[..eq_idx].trim().to_string();
                        let v = pair[eq_idx + 1..].to_string();
                        map.insert(k, Value::String(v));
                    }
                }
            }
            serde_json::to_string(&map).unwrap_or_else(|_| "{}".into())
        }
        "array_push" => {
            let mut arr = match serde_json::from_str::<Value>(arg0.trim()) {
                Ok(Value::Array(a)) => a,
                _ => Vec::new(),
            };
            for extra in args.iter().skip(1) {
                arr.push(Value::String(extra.clone()));
            }
            serde_json::to_string(&arr).unwrap_or_else(|_| "[]".into())
        }
        "array_slice" => {
            let arr = match serde_json::from_str::<Value>(arg0.trim()) {
                Ok(Value::Array(a)) => a,
                _ => Vec::new(),
            };
            let len = arr.len() as i64;
            let raw_start = parse_js_number(arg1).unwrap_or(0.0).trunc() as i64;
            let s_idx = if raw_start < 0 {
                (len + raw_start).max(0) as usize
            } else {
                raw_start.min(len) as usize
            };
            let slice = if args.len() > 2 {
                let raw_end = parse_js_number(arg2).unwrap_or(0.0).trunc() as i64;
                let e_idx = if raw_end < 0 {
                    (len + raw_end).max(0) as usize
                } else {
                    raw_end.min(len) as usize
                };
                if e_idx <= s_idx {
                    &arr[..0]
                } else {
                    &arr[s_idx..e_idx]
                }
            } else {
                &arr[s_idx..]
            };
            serde_json::to_string(slice).unwrap_or_else(|_| "[]".into())
        }
        "array_includes" => {
            let ok = match serde_json::from_str::<Value>(arg0.trim()) {
                Ok(Value::Array(a)) => a.iter().any(|x| json_scalar_to_string(x) == arg1),
                _ => false,
            };
            if ok {
                "1".to_string()
            } else {
                "0".to_string()
            }
        }
        "range" => {
            let a = parse_js_number(arg0).unwrap_or(0.0).trunc() as i64;
            let (s, e) = if args.len() > 1 {
                let b = parse_js_number(arg1).unwrap_or(0.0).trunc() as i64;
                (a, b)
            } else {
                (0, a)
            };
            let step = if args.len() > 2 {
                let st = parse_js_number(arg2).unwrap_or(1.0).trunc() as i64;
                if st == 0 {
                    1
                } else {
                    st
                }
            } else if s <= e {
                1
            } else {
                -1
            };
            let mut res = Vec::new();
            let mut v = s;
            while if step > 0 { v < e } else { v > e } {
                if res.len() >= 2000 {
                    break;
                }
                res.push(v);
                v += step;
            }
            serde_json::to_string(&res).unwrap_or_else(|_| "[]".into())
        }
        "spread" => match serde_json::from_str::<Value>(arg0.trim()) {
            Ok(Value::Array(a)) => a
                .iter()
                .map(json_scalar_to_string)
                .collect::<Vec<_>>()
                .join("::"),
            _ => String::new(),
        },
        "blank" | "comment" | "hiddenkey" | "hidden_key" => String::new(),
        "char" => {
            if ctx.char_name.is_empty() {
                "Character".to_string()
            } else {
                ctx.char_name.clone()
            }
        }
        "user" => {
            if ctx.persona_name.is_empty() {
                "User".to_string()
            } else {
                ctx.persona_name.clone()
            }
        }
        "persona" => ctx.persona_prompt.clone(),
        "description" | "char_desc" => ctx.desc.clone(),
        "personality" => ctx.personality.clone(),
        "scenario" => ctx.scenario.clone(),
        "authorsnote" | "authornote" => ctx.note.clone(),
        "globalnote" => ctx.global_note.clone(),
        "mainprompt" => ctx.main_prompt.clone(),
        "jailbreak" => ctx.jailbreak.clone(),
        "newline" | "br" => "\n".to_string(),
        _ => return None,
    };
    Some(replaced)
}
