// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt

use risumote_core::util::fnv1a_utf16_hex;

const SAMPLE_HASH_FULL_CUTOFF: usize = 2048;
const SAMPLE_HASH_EDGE_UNITS: usize = 512;
const SAMPLE_HASH_MID_HALF: usize = 256;
const ASCII_TOKEN_DIVISOR: f64 = 3.8;
const NON_ASCII_TOKEN_DIVISOR: f64 = 1.4;

pub fn cg_fnv1a_hex(input: &str) -> String {
    fnv1a_utf16_hex(input)
}

pub fn cg_sample_hash(input: &str) -> String {
    if input.is_empty() {
        return "00000000".to_string();
    }
    let units: Vec<u16> = input.encode_utf16().collect();
    if units.len() <= SAMPLE_HASH_FULL_CUTOFF {
        return cg_fnv1a_hex(input);
    }
    let mid = units.len() / 2;
    let head = String::from_utf16_lossy(&units[..SAMPLE_HASH_EDGE_UNITS]);
    let middle =
        String::from_utf16_lossy(&units[mid - SAMPLE_HASH_MID_HALF..mid + SAMPLE_HASH_MID_HALF]);
    let tail = String::from_utf16_lossy(&units[units.len() - SAMPLE_HASH_EDGE_UNITS..]);
    let sample = format!("{head}|{middle}|{tail}|{}", units.len());
    cg_fnv1a_hex(&sample)
}

pub fn cg_estimate_tokens(text: &str) -> usize {
    if text.is_empty() {
        return 0;
    }
    let mut total = 0usize;
    let mut non_ascii = 0usize;
    for unit in text.encode_utf16() {
        total += 1;
        if unit > 127 {
            non_ascii += 1;
        }
    }
    let ascii = total - non_ascii;
    ((ascii as f64 / ASCII_TOKEN_DIVISOR + non_ascii as f64 / NON_ASCII_TOKEN_DIVISOR).ceil()
        as usize)
        .max(1)
}

pub(super) fn utf16_slice(s: &str, start: usize, len: usize) -> String {
    let units: Vec<u16> = s.encode_utf16().collect();
    if start >= units.len() {
        return String::new();
    }
    let end = (start + len).min(units.len());
    String::from_utf16_lossy(&units[start..end])
}

pub(super) fn utf16_suffix(s: &str, len: usize) -> String {
    let units: Vec<u16> = s.encode_utf16().collect();
    let start = units.len().saturating_sub(len);
    String::from_utf16_lossy(&units[start..])
}

pub(super) fn cg_snippet_around(text: &str, offset_utf16: usize, radius: usize) -> String {
    if text.is_empty() {
        return String::new();
    }
    let units: Vec<u16> = text.encode_utf16().collect();
    let start = offset_utf16.saturating_sub(radius);
    let end = (offset_utf16 + radius).min(units.len());
    let body = String::from_utf16_lossy(&units[start..end]);
    format!(
        "{}{}{}",
        if start > 0 { "..." } else { "" },
        body,
        if end < units.len() { "..." } else { "" }
    )
}

pub(super) fn cg_find_first_char_diff(a: &str, b: &str) -> isize {
    let ua: Vec<u16> = a.encode_utf16().collect();
    let ub: Vec<u16> = b.encode_utf16().collect();
    let lim = ua.len().min(ub.len());
    for i in 0..lim {
        if ua[i] != ub[i] {
            return i as isize;
        }
    }
    if ua.len() != ub.len() {
        return lim as isize;
    }
    -1
}
