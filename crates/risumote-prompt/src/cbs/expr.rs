// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! JS-compatible arithmetic/comparison expression evaluator for CBS.

#[allow(unused_imports)]
use super::*;

#[derive(Debug, Clone)]
pub(crate) enum ExprVal {
    Num(f64),
    Str(String),
}

impl ExprVal {
    pub(crate) fn as_num(&self) -> f64 {
        match self {
            ExprVal::Num(n) => *n,
            ExprVal::Str(s) => {
                let t = s.trim();
                if t.is_empty() {
                    0.0
                } else {
                    t.parse::<f64>().unwrap_or(f64::NAN)
                }
            }
        }
    }

    pub(crate) fn as_num_or_zero(&self) -> f64 {
        let n = self.as_num();
        if n.is_finite() {
            n
        } else {
            0.0
        }
    }

    pub(crate) fn as_js_string(&self) -> String {
        match self {
            ExprVal::Str(s) => s.clone(),
            ExprVal::Num(n) => format_js_number(*n),
        }
    }

    pub(crate) fn is_finite_numeric_repr(&self) -> bool {
        match self {
            ExprVal::Num(n) => n.is_finite(),
            ExprVal::Str(s) => {
                let t = s.trim();
                !t.is_empty() && t.parse::<f64>().is_ok_and(f64::is_finite)
            }
        }
    }

    pub(crate) fn is_truthy(&self) -> bool {
        match self {
            ExprVal::Num(n) => *n != 0.0 && !n.is_nan(),
            ExprVal::Str(s) => is_cbs_truthy(s),
        }
    }
}

pub(crate) fn format_js_number(n: f64) -> String {
    if n.is_nan() {
        return "NaN".to_string();
    }
    if n == 0.0 {
        return "0".to_string();
    }
    if n.is_infinite() {
        return if n.is_sign_positive() {
            "Infinity".to_string()
        } else {
            "-Infinity".to_string()
        };
    }
    if n.fract() == 0.0 && n.abs() < 1e15 {
        return format!("{}", n as i64);
    }
    format!("{n}")
}

pub(crate) fn parse_js_number(s: &str) -> Option<f64> {
    let t = s.trim();
    if t.is_empty() {
        return None;
    }
    t.parse::<f64>().ok().filter(|n| n.is_finite())
}

pub(crate) struct ExprParser<'a> {
    pub(crate) src: &'a str,
    pub(crate) pos: usize,
}

impl<'a> ExprParser<'a> {
    pub(crate) fn new(src: &'a str) -> Self {
        Self { src, pos: 0 }
    }

    pub(crate) fn skip_ws(&mut self) {
        while let Some(ch) = self.src[self.pos..].chars().next() {
            if ch.is_whitespace() {
                self.pos += ch.len_utf8();
            } else {
                break;
            }
        }
    }

    pub(crate) fn peek_rest(&mut self) -> &'a str {
        self.skip_ws();
        &self.src[self.pos..]
    }

    pub(crate) fn has_word_keyword(rest: &str, kw: &str) -> bool {
        let Some(head) = rest.get(..kw.len()) else {
            return false;
        };
        let Some(tail) = rest.get(kw.len()..) else {
            return false;
        };
        if !head.eq_ignore_ascii_case(kw) {
            return false;
        }
        !tail
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphanumeric() || c == '_')
    }

    pub(crate) fn parse_or(&mut self) -> ExprVal {
        let mut left = self.parse_and();
        loop {
            let rest = self.peek_rest();
            if rest.starts_with("||") || Self::has_word_keyword(rest, "or") {
                self.pos += 2;
            } else {
                break;
            }
            let right = self.parse_and();
            left = ExprVal::Num(if left.is_truthy() || right.is_truthy() {
                1.0
            } else {
                0.0
            });
        }
        left
    }

    pub(crate) fn parse_and(&mut self) -> ExprVal {
        let mut left = self.parse_cmp();
        loop {
            let rest = self.peek_rest();
            if rest.starts_with("&&") {
                self.pos += 2;
            } else if Self::has_word_keyword(rest, "and") {
                self.pos += 3;
            } else {
                break;
            }
            let right = self.parse_cmp();
            left = ExprVal::Num(if left.is_truthy() && right.is_truthy() {
                1.0
            } else {
                0.0
            });
        }
        left
    }

    pub(crate) fn parse_cmp(&mut self) -> ExprVal {
        let mut left = self.parse_add();
        loop {
            let rest = self.peek_rest();
            let op = ["===", "!==", "==", "!=", ">=", "<=", "=", ">", "<"]
                .into_iter()
                .find(|op| rest.starts_with(op));
            let Some(op) = op else {
                break;
            };
            self.pos += op.len();
            let right = self.parse_add();
            let both_num = left.is_finite_numeric_repr() && right.is_finite_numeric_repr();
            let res = match op {
                "=" | "==" | "===" => {
                    left.as_js_string() == right.as_js_string()
                        || (both_num && left.as_num() == right.as_num())
                }
                "!=" | "!==" => {
                    left.as_js_string() != right.as_js_string()
                        && !(both_num && left.as_num() == right.as_num())
                }
                ">" => left.as_num() > right.as_num(),
                "<" => left.as_num() < right.as_num(),
                ">=" => left.as_num() >= right.as_num(),
                "<=" => left.as_num() <= right.as_num(),
                _ => false,
            };
            left = ExprVal::Num(if res { 1.0 } else { 0.0 });
        }
        left
    }

    pub(crate) fn parse_add(&mut self) -> ExprVal {
        let mut left = self.parse_mul();
        loop {
            let rest = self.peek_rest();
            let Some(op) = rest.chars().next().filter(|c| *c == '+' || *c == '-') else {
                break;
            };
            self.pos += 1;
            let right = self.parse_mul();
            if op == '+' && (matches!(left, ExprVal::Str(_)) || matches!(right, ExprVal::Str(_))) {
                left = ExprVal::Str(format!("{}{}", left.as_js_string(), right.as_js_string()));
            } else if op == '+' {
                left = ExprVal::Num(left.as_num_or_zero() + right.as_num_or_zero());
            } else {
                left = ExprVal::Num(left.as_num_or_zero() - right.as_num_or_zero());
            }
        }
        left
    }

    pub(crate) fn parse_mul(&mut self) -> ExprVal {
        let mut left = self.parse_unary();
        loop {
            let rest = self.peek_rest();
            let Some(op) = rest
                .chars()
                .next()
                .filter(|c| *c == '*' || *c == '/' || *c == '%')
            else {
                break;
            };
            self.pos += 1;
            let right = self.parse_unary().as_num_or_zero();
            let l = left.as_num_or_zero();
            let next = match op {
                '*' => l * right,
                '/' => {
                    if right == 0.0 {
                        0.0
                    } else {
                        l / right
                    }
                }
                '%' => {
                    if right == 0.0 {
                        0.0
                    } else {
                        l % right
                    }
                }
                _ => l,
            };
            left = ExprVal::Num(next);
        }
        left
    }

    pub(crate) fn parse_unary(&mut self) -> ExprVal {
        let rest = self.peek_rest();
        if rest.starts_with('!') {
            self.pos += 1;
            let v = self.parse_unary();
            return ExprVal::Num(if v.is_truthy() { 0.0 } else { 1.0 });
        }
        if Self::has_word_keyword(rest, "not") {
            self.pos += 3;
            let v = self.parse_unary();
            return ExprVal::Num(if v.is_truthy() { 0.0 } else { 1.0 });
        }
        if rest.starts_with('-') && !rest[1..].chars().next().is_some_and(|c| c.is_ascii_digit()) {
            self.pos += 1;
            return ExprVal::Num(-self.parse_unary().as_num_or_zero());
        }
        if rest.starts_with('+') && !rest[1..].chars().next().is_some_and(|c| c.is_ascii_digit()) {
            self.pos += 1;
            return ExprVal::Num(self.parse_unary().as_num_or_zero());
        }
        self.parse_primary()
    }

    pub(crate) fn parse_primary(&mut self) -> ExprVal {
        self.skip_ws();
        let rest = &self.src[self.pos..];
        if rest.starts_with('(') {
            self.pos += 1;
            let v = self.parse_or();
            self.skip_ws();
            if self.src[self.pos..].starts_with(')') {
                self.pos += 1;
            }
            return v;
        }
        if let Some(q) = rest.chars().next().filter(|c| *c == '"' || *c == '\'') {
            self.pos += 1;
            let mut out = String::new();
            while let Some(ch) = self.src[self.pos..].chars().next() {
                if ch == q {
                    self.pos += 1;
                    break;
                }
                if ch == '\\' {
                    self.pos += 1;
                    if let Some(esc) = self.src[self.pos..].chars().next() {
                        out.push(esc);
                        self.pos += esc.len_utf8();
                    }
                    continue;
                }
                out.push(ch);
                self.pos += ch.len_utf8();
            }
            return ExprVal::Str(out);
        }

        if let Some(num_len) = match_number_prefix(rest) {
            let num_str = &rest[..num_len];
            self.pos += num_len;
            return ExprVal::Num(num_str.parse::<f64>().unwrap_or(0.0));
        }

        if let Some(id_len) = match_ident_prefix(rest) {
            let id = &rest[..id_len];
            self.pos += id_len;
            return match id {
                "true" => ExprVal::Num(1.0),
                "false" | "null" | "undefined" => ExprVal::Num(0.0),
                other => ExprVal::Str(other.to_string()),
            };
        }

        ExprVal::Num(0.0)
    }
}

pub(crate) fn match_number_prefix(s: &str) -> Option<usize> {
    let bytes = s.as_bytes();
    let mut i = 0;
    if bytes.first() == Some(&b'-') {
        i += 1;
    }
    let digit_start = i;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        i += 1;
    }
    if i == digit_start {
        return None;
    }
    if i + 1 < bytes.len() && bytes[i] == b'.' && bytes[i + 1].is_ascii_digit() {
        i += 1;
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            i += 1;
        }
    }
    Some(i)
}

pub(crate) fn match_ident_prefix(s: &str) -> Option<usize> {
    let bytes = s.as_bytes();
    let first = *bytes.first()?;
    if !(first.is_ascii_alphabetic() || first == b'_') {
        return None;
    }
    let mut i = 1;
    while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
        i += 1;
    }
    Some(i)
}

/// Evaluates `{{?...}}` / `{{calc::...}}` arithmetic and boolean expressions.
pub fn eval_simple_cbs_expr(expr: &str) -> String {
    let src = expr.trim();
    if src.is_empty() {
        return "0".to_string();
    }
    let mut parser = ExprParser::new(src);
    let res = parser.parse_or();
    match res {
        ExprVal::Num(n) if !n.is_finite() => "0".to_string(),
        other => other.as_js_string(),
    }
}

pub(crate) fn js_round(n: f64) -> f64 {
    if !n.is_finite() {
        return n;
    }
    (n + 0.5).floor()
}
