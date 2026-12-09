// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! `#when` condition evaluation and CBS variable lookup.

#[allow(unused_imports)]
use super::*;

pub(crate) fn lookup_cbs_var(name: &str, ctx: &CbsContext) -> String {
    let k = name.trim();
    if k.is_empty() {
        return String::new();
    }
    if let Some(v) = ctx.chat_vars.get(k) {
        return v.clone();
    }
    if let Some(v) = ctx.global_vars.get(k) {
        return v.clone();
    }
    if !k.starts_with("toggle_") {
        if let Some(v) = ctx.global_vars.get(&format!("toggle_{k}")) {
            return v.clone();
        }
    }
    String::new()
}

pub(crate) fn eval_cbs_when_atomic(slice: &[&str], ctx: &mut CbsContext, depth: usize) -> bool {
    if slice.is_empty() {
        return false;
    }
    let mut idx = 0;
    let mut negate = false;
    while idx < slice.len() && slice[idx].trim().eq_ignore_ascii_case("not") {
        negate = !negate;
        idx += 1;
    }
    let rem = &slice[idx..];
    let res = if rem.len() == 1 {
        let evaluated = eval_preset_cbs_inner(rem[0], ctx, depth + 1)
            .trim()
            .to_string();
        let var_val = if !rem[0].contains("{{") {
            lookup_cbs_var(&evaluated, ctx)
        } else {
            String::new()
        };
        let v = if !var_val.is_empty() {
            var_val
        } else {
            evaluated
        };
        is_cbs_truthy(&v)
    } else if rem.len() == 2 {
        let op = rem[0].trim().to_ascii_lowercase();
        let arg = eval_preset_cbs_inner(rem[1], ctx, depth + 1)
            .trim()
            .to_string();
        if op == "var" || op == "toggle" || op == "vis" {
            let lv = lookup_cbs_var(&arg, ctx);
            let chosen = if !lv.is_empty() {
                lv
            } else if op == "vis" {
                arg
            } else {
                String::new()
            };
            is_cbs_truthy(&chosen)
        } else if op == "visnot" {
            let lv = lookup_cbs_var(&arg, ctx);
            let chosen = if !lv.is_empty() { lv } else { arg };
            !is_cbs_truthy(&chosen)
        } else {
            let joined = rem.join("::");
            is_cbs_truthy(&eval_preset_cbs_inner(&joined, ctx, depth + 1))
        }
    } else if rem.is_empty() {
        false
    } else {
        let second_op = rem[1].trim().to_ascii_lowercase();
        if second_op == "vis" || second_op == "visnot" {
            let var_key = eval_preset_cbs_inner(rem[0], ctx, depth + 1)
                .trim()
                .to_string();
            let lhs = ctx.chat_vars.get(&var_key).cloned().unwrap_or_default();
            let rhs = eval_preset_cbs_inner(&rem[2..].join("::"), ctx, depth + 1)
                .trim()
                .to_string();
            if second_op == "vis" {
                lhs == rhs
            } else {
                lhs != rhs
            }
        } else if second_op == "tis" || second_op == "tisnot" {
            let tog_key = eval_preset_cbs_inner(rem[0], ctx, depth + 1)
                .trim()
                .to_string();
            let lhs = ctx
                .global_vars
                .get(&format!("toggle_{tog_key}"))
                .or_else(|| ctx.global_vars.get(&tog_key))
                .cloned()
                .unwrap_or_default();
            let rhs = eval_preset_cbs_inner(&rem[2..].join("::"), ctx, depth + 1)
                .trim()
                .to_string();
            if second_op == "tis" {
                lhs == rhs
            } else {
                lhs != rhs
            }
        } else {
            let head_op = rem[0].trim().to_ascii_lowercase();
            let (lhs, op_idx) = if (head_op == "var" || head_op == "toggle") && rem.len() >= 4 {
                let k = eval_preset_cbs_inner(rem[1], ctx, depth + 1)
                    .trim()
                    .to_string();
                (lookup_cbs_var(&k, ctx), 2usize)
            } else {
                let raw_lhs = rem[0];
                let eval_lhs = eval_preset_cbs_inner(raw_lhs, ctx, depth + 1);
                let lv = if !raw_lhs.contains("{{") {
                    lookup_cbs_var(&eval_lhs, ctx)
                } else {
                    String::new()
                };
                let lhs = if !lv.is_empty() { lv } else { eval_lhs };
                (lhs, 1usize)
            };
            let op = rem
                .get(op_idx)
                .map(|s| s.trim().to_ascii_lowercase())
                .unwrap_or_default();
            let rhs = if op_idx + 1 < rem.len() {
                eval_preset_cbs_inner(&rem[op_idx + 1..].join("::"), ctx, depth + 1)
            } else {
                String::new()
            };
            let lhs_num = parse_js_number(&lhs);
            let rhs_num = parse_js_number(&rhs);
            let both_nums = lhs_num.is_some() && rhs_num.is_some();
            match op.as_str() {
                "is" | "equal" => lhs == rhs,
                "==" | "===" | "eq" => lhs == rhs || (both_nums && lhs_num == rhs_num),
                "isnot" | "notequal" | "not_equal" => lhs != rhs,
                "!=" | "!==" | "neq" => lhs != rhs && !(both_nums && lhs_num == rhs_num),
                ">" | "gt" | "greater" | "greaterthan" | "greater_than" => {
                    lhs_num.unwrap_or(f64::NAN) > rhs_num.unwrap_or(f64::NAN)
                }
                "<" | "lt" | "less" | "lessthan" | "less_than" => {
                    lhs_num.unwrap_or(f64::NAN) < rhs_num.unwrap_or(f64::NAN)
                }
                ">=" | "gte" | "greater_equal" | "greaterequal" | "greater_than_equal"
                | "greaterthanequal" => lhs_num.unwrap_or(f64::NAN) >= rhs_num.unwrap_or(f64::NAN),
                "<=" | "lte" | "less_equal" | "lessequal" | "less_than_equal" | "lessthanequal" => {
                    lhs_num.unwrap_or(f64::NAN) <= rhs_num.unwrap_or(f64::NAN)
                }
                _ => is_cbs_truthy(&lhs),
            }
        }
    };
    if negate {
        !res
    } else {
        res
    }
}

/// Evaluates a `{{#when ...}}` condition expression.
pub fn eval_cbs_when_condition(cond_expr: &str, ctx: &mut CbsContext, depth: usize) -> bool {
    let raw = cond_expr.trim();
    if raw.is_empty() {
        return false;
    }
    if !raw.contains("::") {
        let evaluated = eval_preset_cbs_inner(raw, ctx, depth + 1)
            .trim()
            .to_string();
        if evaluated.is_empty()
            || matches!(
                evaluated.to_ascii_lowercase().as_str(),
                "0" | "1" | "true" | "false" | "null" | "undefined" | "nan"
            )
        {
            return is_cbs_truthy(&evaluated);
        }
        let v = lookup_cbs_var(&evaluated, ctx);
        return if !v.is_empty() {
            is_cbs_truthy(&v)
        } else {
            is_cbs_truthy(&evaluated)
        };
    }

    let mut tokens = split_cbs_top_level_args(raw);
    while tokens
        .first()
        .is_some_and(|t| matches!(t.trim().to_ascii_lowercase().as_str(), "keep" | "legacy"))
    {
        tokens.remove(0);
    }
    if tokens.is_empty() {
        return false;
    }

    let mut or_groups: Vec<Vec<&str>> = vec![Vec::new()];
    for tok in tokens {
        if tok.trim().eq_ignore_ascii_case("or") {
            or_groups.push(Vec::new());
        } else if let Some(last) = or_groups.last_mut() {
            last.push(tok);
        }
    }

    for grp in or_groups {
        let mut and_parts: Vec<Vec<&str>> = vec![Vec::new()];
        for tok in grp {
            if tok.trim().eq_ignore_ascii_case("and") {
                and_parts.push(Vec::new());
            } else if let Some(last) = and_parts.last_mut() {
                last.push(tok);
            }
        }
        if and_parts
            .iter()
            .all(|slice| eval_cbs_when_atomic(slice, ctx, depth))
        {
            return true;
        }
    }
    false
}
