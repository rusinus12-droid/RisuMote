// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! `#if` / `#when` / `#each` block evaluation.

#[allow(unused_imports)]
use super::*;

pub(crate) fn strip_ci_prefix<'a>(s: &'a str, kw: &str) -> Option<&'a str> {
    let head = s.get(..kw.len())?;
    if head.eq_ignore_ascii_case(kw) {
        Some(&s[kw.len()..])
    } else {
        None
    }
}

pub(crate) fn eval_cbs_block_if_present(
    str_in: &str,
    open_idx: usize,
    close_idx: usize,
    trimmed: &str,
    ctx: &mut CbsContext,
    depth: usize,
) -> Option<(String, usize)> {
    // 1) #escape
    if let Some(rest) = strip_ci_prefix(trimmed, "#escape") {
        if rest.is_empty() || rest.starts_with(char::is_whitespace) || rest.starts_with(':') {
            if let Some(bounds) = find_matching_cbs_block_end(str_in, close_idx + 2) {
                return Some((
                    str_in[close_idx + 2..bounds.end_start].to_string(),
                    bounds.end_close + 2,
                ));
            }
            return Some((str_in[open_idx..close_idx + 2].to_string(), close_idx + 2));
        }
    }

    // 2) #pure / #pure_display
    for prefix in ["#pure_display", "#puredisplay", "#pure"] {
        if let Some(rest) = strip_ci_prefix(trimmed, prefix) {
            if rest.is_empty() || rest.starts_with(char::is_whitespace) || rest.starts_with(':') {
                if let Some(bounds) = find_matching_cbs_block_end(str_in, close_idx + 2) {
                    let rendered = eval_preset_cbs_inner(
                        &str_in[close_idx + 2..bounds.end_start],
                        ctx,
                        depth + 1,
                    );
                    return Some((rendered, bounds.end_close + 2));
                }
            }
        }
    }

    // 3) #func
    if let Some(rest) = strip_ci_prefix(trimmed, "#func") {
        if rest.is_empty() || rest.starts_with(char::is_whitespace) || rest.starts_with("::") {
            let Some(bounds) = find_matching_cbs_block_end(str_in, close_idx + 2) else {
                return Some((str_in[open_idx..close_idx + 2].to_string(), close_idx + 2));
            };
            let header_raw = rest.trim_start();
            let header_raw = header_raw.strip_prefix("::").unwrap_or(header_raw);
            let mut tokens: Vec<String> = Vec::new();
            for chunk in header_raw.split("::") {
                for ws in chunk.split_whitespace() {
                    if !ws.is_empty() {
                        tokens.push(ws.to_string());
                    }
                }
            }
            if let Some(func_name) = tokens.first().filter(|s| !s.is_empty()) {
                let raw_body = str_in[close_idx + 2..bounds.end_start].trim().to_string();
                ctx.functions.insert(
                    func_name.clone(),
                    CbsFunction {
                        data: raw_body,
                        params: tokens[1..].to_vec(),
                    },
                );
            }
            return Some((String::new(), bounds.end_close + 2));
        }
    }

    // 4) #each
    if let Some(rest) = strip_ci_prefix(trimmed, "#each") {
        let rest_opt = if let Some(stripped) = rest.strip_prefix("::") {
            Some(stripped)
        } else if rest.starts_with(char::is_whitespace) {
            Some(rest.trim_start())
        } else {
            None
        };
        if let Some(arg_str) = rest_opt {
            let Some(bounds) = find_matching_cbs_block_end(str_in, close_idx + 2) else {
                return Some((str_in[open_idx..close_idx + 2].to_string(), close_idx + 2));
            };
            let (iter_expr, slot_name) = parse_preset_each_header(arg_str);
            let raw_list = eval_preset_cbs_inner(&iter_expr, ctx, depth + 1)
                .trim()
                .to_string();
            let mut arr: Vec<String> = Vec::new();
            if raw_list.starts_with('[') {
                if let Ok(Value::Array(parsed)) = serde_json::from_str::<Value>(&raw_list) {
                    arr = parsed.iter().map(json_scalar_to_string).collect();
                }
            } else if let Ok(n) = raw_list.parse::<i64>() {
                if n >= 0 && !(ctx.chat_list.is_empty() && n == 0) {
                    let count = (n + 1).min(5000) as usize;
                    arr = (0..count).map(|idx| idx.to_string()).collect();
                }
            } else if !raw_list.is_empty() {
                arr = raw_list
                    .split("::")
                    .filter(|s| !s.is_empty())
                    .map(ToString::to_string)
                    .collect();
            }

            let mut body_to_render = &str_in[close_idx + 2..bounds.end_start];
            if let Some(stripped) = body_to_render.strip_prefix("\r\n") {
                body_to_render = stripped;
            } else if let Some(stripped) = body_to_render.strip_prefix('\n') {
                body_to_render = stripped;
            }

            let prev_val = if slot_name.is_empty() {
                None
            } else {
                Some(ctx.slots.get(&slot_name).cloned())
            };
            let limit = arr.len().min(20000);
            let mut chunk_out = String::new();
            for item in arr.iter().take(limit) {
                if !slot_name.is_empty() {
                    ctx.set_slot(&slot_name, item.clone());
                }
                let iter_out = eval_preset_cbs_inner(body_to_render, ctx, depth + 1);
                if iter_out.chars().any(|c| !c.is_whitespace()) {
                    chunk_out.push_str(&iter_out);
                }
            }
            if let Some(prev) = prev_val {
                match prev {
                    Some(v) => ctx.set_slot(&slot_name, v),
                    None => ctx.remove_slot(&slot_name),
                }
            }
            return Some((chunk_out, bounds.end_close + 2));
        }
    }

    // 5) #if / #if_pure
    for prefix in ["#if_pure", "#if"] {
        if let Some(rest) = strip_ci_prefix(trimmed, prefix) {
            if rest.is_empty() || rest.starts_with(char::is_whitespace) {
                let Some(bounds) = find_matching_cbs_if_end(str_in, close_idx + 2) else {
                    return Some((str_in[open_idx..close_idx + 2].to_string(), close_idx + 2));
                };
                let cond_raw = rest.trim_start();
                let cond_val = eval_preset_cbs_inner(cond_raw, ctx, depth + 1);
                let branch = if is_cbs_truthy(&cond_val) {
                    let end = bounds.else_start.unwrap_or(bounds.end_start);
                    &str_in[close_idx + 2..end]
                } else if bounds.else_start.is_some() {
                    &str_in[bounds.else_end..bounds.end_start]
                } else {
                    ""
                };
                let rendered = eval_preset_cbs_inner(branch, ctx, depth + 1);
                return Some((rendered, bounds.end_close + 2));
            }
        }
    }

    // 6) #when
    if let Some(rest) = strip_ci_prefix(trimmed, "#when") {
        let cond_opt = if rest.is_empty() {
            Some("")
        } else if let Some(after_colons) = rest.strip_prefix("::") {
            Some(after_colons)
        } else if rest.starts_with(char::is_whitespace) {
            Some(rest.trim_start())
        } else {
            None
        };
        if let Some(cond_raw) = cond_opt {
            let Some(bounds) = find_matching_cbs_if_end(str_in, close_idx + 2) else {
                return Some((str_in[open_idx..close_idx + 2].to_string(), close_idx + 2));
            };
            let ok = eval_cbs_when_condition(cond_raw, ctx, depth);
            let branch = if ok {
                let end = bounds.else_start.unwrap_or(bounds.end_start);
                &str_in[close_idx + 2..end]
            } else if bounds.else_start.is_some() {
                &str_in[bounds.else_end..bounds.end_start]
            } else {
                ""
            };
            let rendered = eval_preset_cbs_inner(branch, ctx, depth + 1);
            return Some((rendered, bounds.end_close + 2));
        }
    }

    None
}
