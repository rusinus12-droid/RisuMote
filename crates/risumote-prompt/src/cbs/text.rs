// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! Chat slicing and prompt text cleanup helpers.

#[allow(unused_imports)]
use super::*;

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

pub(crate) fn collapse_newlines(input: &str, re: &Regex) -> String {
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
