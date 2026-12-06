// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! RisuAI Curly-Brace Syntax (`{{...}}`) evaluator, toggle parser, and prompt text utilities.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use chrono::{Datelike, Local, Timelike, Utc};
use rand::Rng;
use regress::Regex;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Truncate a string to at most `max_chars` Unicode scalar values.
pub fn truncate_chars(s: &str, max_chars: usize) -> &str {
    match s.char_indices().nth(max_chars) {
        Some((idx, _)) => &s[..idx],
        None => s,
    }
}

/// Take at most the trailing `max_chars` Unicode scalar values of `s`.
pub fn tail_chars(s: &str, max_chars: usize) -> &str {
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

/// Minimal chat message view exposed to CBS macros (`{{lastmessage}}`, `{{history}}`, etc.).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct CbsChatItem {
    pub role: String,
    pub content: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub memo: Option<String>,
}

/// User-defined `#func` body stored during CBS evaluation.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CbsFunction {
    pub data: String,
    pub params: Vec<String>,
}

/// Mutable evaluation context for [`eval_preset_cbs`].
#[derive(Debug, Clone)]
pub struct CbsContext {
    pub global_vars: BTreeMap<String, String>,
    pub chat_vars: BTreeMap<String, String>,
    pub temp_vars: BTreeMap<String, String>,
    pub slots: BTreeMap<String, String>,
    pub functions: HashMap<String, CbsFunction>,
    pub call_args: Option<Vec<String>>,
    pub call_stack: usize,
    pub chat_list: Vec<CbsChatItem>,
    pub last_message_id: Option<isize>,
    pub chat_index: Option<isize>,
    pub last_user_message_time: Option<i64>,
    pub msg_role: String,
    pub user_icon_url: String,
    pub char_image_url: String,
    pub first_message: String,
    pub char_name: String,
    pub char_asset_names: Vec<String>,
    pub emotion_names: Vec<String>,
    pub module_asset_map: BTreeMap<String, Vec<String>>,
    pub persona_name: String,
    pub persona_prompt: String,
    pub desc: String,
    pub personality: String,
    pub scenario: String,
    pub note: String,
    pub global_note: String,
    pub main_prompt: String,
    pub jailbreak: String,
    pub pt_positions: BTreeMap<String, Vec<String>>,
}

impl Default for CbsContext {
    fn default() -> Self {
        Self {
            global_vars: BTreeMap::new(),
            chat_vars: BTreeMap::new(),
            temp_vars: BTreeMap::new(),
            slots: BTreeMap::new(),
            functions: HashMap::new(),
            call_args: None,
            call_stack: 0,
            chat_list: Vec::new(),
            last_message_id: None,
            chat_index: None,
            last_user_message_time: None,
            msg_role: "char".to_string(),
            user_icon_url: String::new(),
            char_image_url: String::new(),
            first_message: String::new(),
            char_name: "Character".to_string(),
            char_asset_names: Vec::new(),
            emotion_names: Vec::new(),
            module_asset_map: BTreeMap::new(),
            persona_name: "User".to_string(),
            persona_prompt: String::new(),
            desc: String::new(),
            personality: String::new(),
            scenario: String::new(),
            note: String::new(),
            global_note: String::new(),
            main_prompt: String::new(),
            jailbreak: String::new(),
            pt_positions: BTreeMap::new(),
        }
    }
}

impl CbsContext {
    fn set_slot(&mut self, name: &str, val: String) {
        self.slots.insert(name.to_string(), val);
    }

    fn remove_slot(&mut self, name: &str) {
        self.slots.remove(name);
    }

    fn first_slot_value(&self) -> Option<&str> {
        self.slots.values().next().map(String::as_str)
    }
}

fn json_scalar_to_string(val: &Value) -> String {
    match val {
        Value::Null => String::new(),
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => n.to_string(),
        Value::String(s) => s.clone(),
        Value::Array(_) | Value::Object(_) => val.to_string(),
    }
}

fn assign_toggle_pair(out: &mut BTreeMap<String, String>, raw_key: &str, val: &str) {
    let k = raw_key.trim();
    if k.is_empty() {
        return;
    }
    let full_key = if k.starts_with("toggle_") {
        k.to_string()
    } else {
        format!("toggle_{k}")
    };
    let v = val.to_string();
    out.insert(k.to_string(), v.clone());
    out.insert(full_key, v);
}

/// Parses RisuAI `toggleSyntax` and `defaultVariables` declarations into both bare
/// and `toggle_`-prefixed keys.
pub fn parse_preset_default_toggles(
    toggle_syntax: &str,
    default_variables_text: &str,
) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for raw_line in toggle_syntax.split(['\n', '\r']) {
        let line = raw_line.trim();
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
        assign_toggle_pair(&mut out, key, def_val);
    }

    for raw_line in default_variables_text.split(['\n', '\r']) {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with("//") {
            continue;
        }
        if let Some(eq) = line.find('=') {
            if eq == 0 {
                continue;
            }
            let key = line[..eq].trim();
            let val = line[eq + 1..].trim();
            assign_toggle_pair(&mut out, key, val);
        }
    }
    out
}

/// Merges toggle values from `src` into `target`, populating both `toggle_*` and bare keys.
pub fn normalize_toggle_map_into(
    target: &mut BTreeMap<String, String>,
    src: &BTreeMap<String, String>,
) {
    for (raw_key, raw_val) in src {
        let k = raw_key.trim();
        if k.is_empty() {
            continue;
        }
        target.insert(k.to_string(), raw_val.clone());
        if let Some(bare) = k.strip_prefix("toggle_") {
            target.insert(bare.to_string(), raw_val.clone());
        } else {
            target.insert(format!("toggle_{k}"), raw_val.clone());
        }
    }
}

/// Merges toggle values from a JSON object into `target`.
pub fn normalize_toggle_json_into(
    target: &mut BTreeMap<String, String>,
    src: &serde_json::Map<String, Value>,
) {
    for (raw_key, raw_val) in src {
        let k = raw_key.trim();
        if k.is_empty() {
            continue;
        }
        let v = json_scalar_to_string(raw_val);
        target.insert(k.to_string(), v.clone());
        if let Some(bare) = k.strip_prefix("toggle_") {
            target.insert(bare.to_string(), v);
        } else {
            target.insert(format!("toggle_{k}"), v);
        }
    }
}

/// CBS truthiness check matching RisuAI/Node semantics.
pub fn is_cbs_truthy(val: &str) -> bool {
    let s = val.trim().to_ascii_lowercase();
    !s.is_empty() && s != "0" && s != "false" && s != "null" && s != "undefined" && s != "nan"
}

fn find_matching_cbs_close(src: &str, open_idx: usize) -> Option<usize> {
    let bytes = src.as_bytes();
    let mut depth = 0usize;
    let mut i = open_idx;
    while i + 1 < bytes.len() {
        if bytes[i] == b'{' && bytes[i + 1] == b'{' {
            depth += 1;
            i += 2;
        } else if bytes[i] == b'}' && bytes[i + 1] == b'}' {
            depth = depth.saturating_sub(1);
            if depth == 0 {
                return Some(i);
            }
            i += 2;
        } else {
            i += 1;
        }
    }
    None
}

fn split_cbs_top_level_args(inner: &str) -> Vec<&str> {
    let bytes = inner.as_bytes();
    let mut parts = Vec::new();
    let mut depth = 0usize;
    let mut start = 0usize;
    let mut i = 0usize;
    while i + 1 < bytes.len() {
        if bytes[i] == b'{' && bytes[i + 1] == b'{' {
            depth += 1;
            i += 2;
        } else if bytes[i] == b'}' && bytes[i + 1] == b'}' {
            depth = depth.saturating_sub(1);
            i += 2;
        } else if depth == 0 && bytes[i] == b':' && bytes[i + 1] == b':' {
            parts.push(&inner[start..i]);
            i += 2;
            start = i;
        } else {
            i += 1;
        }
    }
    parts.push(&inner[start..]);
    parts
}

fn is_block_open_tag(tag_inner: &str) -> bool {
    let lower = tag_inner.to_ascii_lowercase();
    for prefix in [
        "#if_pure",
        "#if",
        "#when",
        "#each",
        "#func",
        "#pure_display",
        "#puredisplay",
        "#pure",
        "#escape",
    ] {
        if let Some(rest) = lower.strip_prefix(prefix) {
            if rest.is_empty() || rest.starts_with(char::is_whitespace) || rest.starts_with(':') {
                return true;
            }
        }
    }
    false
}

struct IfBounds {
    else_start: Option<usize>,
    else_end: usize,
    end_start: usize,
    end_close: usize,
}

fn find_matching_cbs_if_end(src: &str, start_idx: usize) -> Option<IfBounds> {
    let mut block_depth = 0usize;
    let mut else_start: Option<usize> = None;
    let mut else_end = 0usize;
    let mut i = start_idx;
    while i + 1 < src.len() {
        let rel_open = src[i..].find("{{")?;
        let open_idx = i + rel_open;
        let close_idx = find_matching_cbs_close(src, open_idx)?;
        let tag_inner = src[open_idx + 2..close_idx].trim();
        if is_block_open_tag(tag_inner) {
            block_depth += 1;
        } else if tag_inner.starts_with('/') && !tag_inner.starts_with("//") {
            if block_depth == 0 {
                return Some(IfBounds {
                    else_start,
                    else_end,
                    end_start: open_idx,
                    end_close: close_idx,
                });
            }
            block_depth -= 1;
        } else if block_depth == 0
            && tag_inner.eq_ignore_ascii_case(":else")
            && else_start.is_none()
        {
            else_start = Some(open_idx);
            else_end = close_idx + 2;
        }
        i = close_idx + 2;
    }
    None
}

struct BlockBounds {
    end_start: usize,
    end_close: usize,
}

fn find_matching_cbs_block_end(src: &str, start_idx: usize) -> Option<BlockBounds> {
    let mut block_depth = 0usize;
    let mut i = start_idx;
    while i + 1 < src.len() {
        let rel_open = src[i..].find("{{")?;
        let open_idx = i + rel_open;
        let close_idx = find_matching_cbs_close(src, open_idx)?;
        let tag_inner = src[open_idx + 2..close_idx].trim();
        if is_block_open_tag(tag_inner) {
            block_depth += 1;
        } else if tag_inner.starts_with('/') && !tag_inner.starts_with("//") {
            if block_depth == 0 {
                return Some(BlockBounds {
                    end_start: open_idx,
                    end_close: close_idx,
                });
            }
            block_depth -= 1;
        }
        i = close_idx + 2;
    }
    None
}

#[derive(Debug, Clone)]
enum ExprVal {
    Num(f64),
    Str(String),
}

impl ExprVal {
    fn as_num(&self) -> f64 {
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

    fn as_num_or_zero(&self) -> f64 {
        let n = self.as_num();
        if n.is_finite() {
            n
        } else {
            0.0
        }
    }

    fn as_js_string(&self) -> String {
        match self {
            ExprVal::Str(s) => s.clone(),
            ExprVal::Num(n) => format_js_number(*n),
        }
    }

    fn is_finite_numeric_repr(&self) -> bool {
        match self {
            ExprVal::Num(n) => n.is_finite(),
            ExprVal::Str(s) => {
                let t = s.trim();
                !t.is_empty() && t.parse::<f64>().is_ok_and(f64::is_finite)
            }
        }
    }

    fn is_truthy(&self) -> bool {
        match self {
            ExprVal::Num(n) => *n != 0.0 && !n.is_nan(),
            ExprVal::Str(s) => is_cbs_truthy(s),
        }
    }
}

fn format_js_number(n: f64) -> String {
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

fn parse_js_number(s: &str) -> Option<f64> {
    let t = s.trim();
    if t.is_empty() {
        return None;
    }
    t.parse::<f64>().ok().filter(|n| n.is_finite())
}

struct ExprParser<'a> {
    src: &'a str,
    pos: usize,
}

impl<'a> ExprParser<'a> {
    fn new(src: &'a str) -> Self {
        Self { src, pos: 0 }
    }

    fn skip_ws(&mut self) {
        while let Some(ch) = self.src[self.pos..].chars().next() {
            if ch.is_whitespace() {
                self.pos += ch.len_utf8();
            } else {
                break;
            }
        }
    }

    fn peek_rest(&mut self) -> &'a str {
        self.skip_ws();
        &self.src[self.pos..]
    }

    fn has_word_keyword(rest: &str, kw: &str) -> bool {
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

    fn parse_or(&mut self) -> ExprVal {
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

    fn parse_and(&mut self) -> ExprVal {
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

    fn parse_cmp(&mut self) -> ExprVal {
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

    fn parse_add(&mut self) -> ExprVal {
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

    fn parse_mul(&mut self) -> ExprVal {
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

    fn parse_unary(&mut self) -> ExprVal {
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

    fn parse_primary(&mut self) -> ExprVal {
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

fn match_number_prefix(s: &str) -> Option<usize> {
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

fn match_ident_prefix(s: &str) -> Option<usize> {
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

fn lookup_cbs_var(name: &str, ctx: &CbsContext) -> String {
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

fn eval_cbs_when_atomic(slice: &[&str], ctx: &mut CbsContext, depth: usize) -> bool {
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

fn parse_preset_each_header(arg_str: &str) -> (String, String) {
    let top_parts = split_cbs_top_level_args(arg_str);
    if top_parts.len() >= 2 {
        let iter_expr = top_parts[..top_parts.len() - 1]
            .join("::")
            .trim()
            .to_string();
        let slot_name = top_parts[top_parts.len() - 1].trim().to_string();
        return (iter_expr, slot_name);
    }

    let bytes = arg_str.as_bytes();
    let mut depth = 0usize;
    let mut last_ws_start: Option<usize> = None;
    let mut last_ws_end: usize = 0;
    let mut i = 0usize;
    while i < bytes.len() {
        if i + 1 < bytes.len() && bytes[i] == b'{' && bytes[i + 1] == b'{' {
            depth += 1;
            i += 2;
            continue;
        }
        if i + 1 < bytes.len() && bytes[i] == b'}' && bytes[i + 1] == b'}' {
            depth = depth.saturating_sub(1);
            i += 2;
            continue;
        }
        if depth == 0 {
            let ch = arg_str[i..].chars().next().unwrap_or('\0');
            if ch.is_whitespace() {
                let start = i;
                while i < bytes.len() {
                    let c = arg_str[i..].chars().next().unwrap_or('\0');
                    if c.is_whitespace() {
                        i += c.len_utf8();
                    } else {
                        break;
                    }
                }
                if i < bytes.len() {
                    last_ws_start = Some(start);
                    last_ws_end = i;
                }
                continue;
            }
            i += ch.len_utf8();
        } else {
            i += 1;
        }
    }
    if let Some(ws_start) = last_ws_start {
        return (
            arg_str[..ws_start].trim().to_string(),
            arg_str[last_ws_end..].trim().to_string(),
        );
    }
    (arg_str.trim().to_string(), String::new())
}

fn format_cbs_datetime(fmt: &str) -> String {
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

fn escape_cbs_html(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

fn unescape_cbs_html(s: &str) -> String {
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

fn strip_ci_prefix<'a>(s: &'a str, kw: &str) -> Option<&'a str> {
    let head = s.get(..kw.len())?;
    if head.eq_ignore_ascii_case(kw) {
        Some(&s[kw.len()..])
    } else {
        None
    }
}

fn eval_cbs_block_if_present(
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

fn eval_preset_cbs_inner(str_in: &str, ctx: &mut CbsContext, depth: usize) -> String {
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

fn try_eval_asset_macro(inner: &str, ctx: &mut CbsContext, depth: usize) -> Option<String> {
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

fn eval_cbs_command(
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

fn js_round(n: f64) -> f64 {
    if !n.is_finite() {
        return n;
    }
    (n + 0.5).floor()
}

/// Resolves RisuAI preset chat range (`rangeStart` / `rangeEnd` with negatives and `'end'`).
pub fn slice_chat_range<'a, T>(list: &'a [T], range_start: &Value, range_end: &Value) -> &'a [T] {
    let len = list.len();
    if len == 0 {
        return &[];
    }
    let resolve_idx = |val: &Value, def: usize| -> usize {
        match val {
            Value::Null => def,
            Value::String(s) if s.is_empty() => def,
            Value::String(s) if s.eq_ignore_ascii_case("end") => len,
            Value::String(s) => match s.trim().parse::<i64>() {
                Ok(n) => {
                    if n < 0 {
                        (len as i64 + n).max(0) as usize
                    } else {
                        (n as usize).min(len)
                    }
                }
                Err(_) => def,
            },
            Value::Number(n) => {
                if let Some(i) = n.as_i64() {
                    if i < 0 {
                        (len as i64 + i).max(0) as usize
                    } else {
                        (i as usize).min(len)
                    }
                } else {
                    def
                }
            }
            _ => def,
        }
    };
    let start = resolve_idx(range_start, 0);
    let end = resolve_idx(range_end, len);
    if end <= start {
        return &[];
    }
    &list[start..end]
}

/// Normalizes CRLF, strips trailing spaces per line, collapses 3+ newlines to `\n\n`, and trims.
pub fn clean_preset_prompt_text(text: &str) -> String {
    let unix = text.replace("\r\n", "\n");
    let mut cleaned = String::with_capacity(unix.len());
    for (idx, line) in unix.split('\n').enumerate() {
        if idx > 0 {
            cleaned.push('\n');
        }
        cleaned.push_str(line.trim_end_matches([' ', '\t']));
    }
    let re = Regex::new(r"\n{3,}").expect("valid regex");
    let collapsed = collapse_newlines(&cleaned, &re);
    collapsed.trim().to_string()
}

fn collapse_newlines(input: &str, re: &Regex) -> String {
    let mut out = String::with_capacity(input.len());
    let mut last = 0;
    for m in re.find_iter(input) {
        out.push_str(&input[last..m.start()]);
        out.push_str("\n\n");
        last = m.end();
    }
    out.push_str(&input[last..]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_toggles_and_default_variables() {
        let vars = parse_preset_default_toggles(
            "=group General\nwriting_mode=Mode=select\nauthor_note=Note=text\n=divider",
            "# comment\nwriting_mode=1\nnsfw_mode=2",
        );
        assert_eq!(
            vars.get("toggle_writing_mode").map(String::as_str),
            Some("1")
        );
        assert_eq!(vars.get("writing_mode").map(String::as_str), Some("1"));
        assert_eq!(vars.get("toggle_author_note").map(String::as_str), Some(""));
        assert_eq!(vars.get("toggle_nsfw_mode").map(String::as_str), Some("2"));
    }

    #[test]
    fn evaluates_when_if_each_func_and_math() {
        let mut ctx = CbsContext {
            char_name: "Alice".to_string(),
            persona_name: "Bob".to_string(),
            chat_list: vec![
                CbsChatItem {
                    role: "user".into(),
                    content: "hi".into(),
                    memo: None,
                },
                CbsChatItem {
                    role: "char".into(),
                    content: "hello".into(),
                    memo: None,
                },
            ],
            ..Default::default()
        };
        ctx.global_vars
            .insert("toggle_mode".to_string(), "1".to_string());
        ctx.chat_vars
            .insert("affection".to_string(), "5".to_string());

        let tpl = concat!(
            "{{#func greet}}Hi {{arg::1}} from {{char}}{{/func}}",
            "{{#when::toggle::mode::is::1}}ON{{#if {{? {{getvar::affection}} >= 5 }}}}!{{:else}}?{{/if}}{{/when}}",
            " {{#each {{array::x::y}} it}}[{{slot::it}}]{{/each}}",
            " {{call::greet::{{user}}}}",
            " {{addvar::affection::3}}{{getvar::affection}}",
        );
        let out = eval_preset_cbs(tpl, &mut ctx);
        assert_eq!(out, "ON! [x][y] Hi Bob from Alice 8");
    }

    #[test]
    fn preserves_asset_macros_and_utf8_substr() {
        let mut ctx = CbsContext::default();
        ctx.chat_vars.insert("pose".into(), "미소".into());
        let out = eval_preset_cbs(
            "{{img::{{getvar::pose}}.png}}|{{substr::가나다라마::1::3}}|{{slice::가나다::-2}}",
            &mut ctx,
        );
        assert_eq!(out, "{{img::미소.png}}|나다|나다");
    }

    #[test]
    fn slice_chat_range_handles_negative_and_end() {
        let items = [0, 1, 2, 3, 4];
        assert_eq!(slice_chat_range(&items, &json!(-2), &json!("end")), &[3, 4]);
        assert_eq!(slice_chat_range(&items, &json!(1), &json!(-1)), &[1, 2, 3]);
    }

    #[test]
    fn expr_parser_handles_unquoted_korean_without_panicking() {
        let mut ctx = CbsContext::default();
        let out = eval_preset_cbs(
            "{{? 활성 == 1}}|{{? 가나다 and 1}}|{{calc::한글}}",
            &mut ctx,
        );
        assert_eq!(out, "0|0|0");
    }
}
