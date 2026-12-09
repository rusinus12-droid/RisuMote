// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! Shared cross-crate helpers (epoch timestamps, UTF-16 FNV-1a, MIME sniffing, scalar coercion).

use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::Value;

use crate::constants::BEARER_PREFIX;
use crate::lenient_serde::value_to_lenient_f64;

pub const FNV1A_OFFSET_BASIS: u32 = 0x811c_9dc5;
pub const FNV1A_PRIME: u32 = 0x0100_0193;

/// Current Unix epoch time in milliseconds.
pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis().min(u128::from(u64::MAX)) as u64)
        .unwrap_or(0)
}

/// 32-bit FNV-1a over UTF-16 code units (matches JS `charCodeAt` hashing).
pub fn fnv1a_utf16_u32(text: &str) -> u32 {
    let mut h = FNV1A_OFFSET_BASIS;
    for u in text.encode_utf16() {
        h ^= u32::from(u);
        h = h.wrapping_mul(FNV1A_PRIME);
    }
    h
}

/// 8-hex lowercase 32-bit FNV-1a digest over UTF-16 code units.
pub fn fnv1a_utf16_hex(text: &str) -> String {
    format!("{:08x}", fnv1a_utf16_u32(text))
}

/// Case-insensitively strip a `Bearer ` prefix from an `Authorization` header value.
pub fn strip_bearer_prefix(raw: &str) -> Option<&str> {
    let len = BEARER_PREFIX.len();
    if raw
        .get(..len)
        .is_some_and(|p| p.eq_ignore_ascii_case(BEARER_PREFIX))
    {
        Some(raw[len..].trim())
    } else {
        None
    }
}

/// Detect image MIME type and canonical extension from magic bytes.
pub fn detect_image_mime(bytes: &[u8]) -> (&'static str, &'static str) {
    if bytes.starts_with(&[0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A]) {
        return ("image/png", "png");
    }
    if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        return ("image/jpeg", "jpg");
    }
    if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        return ("image/gif", "gif");
    }
    if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        return ("image/webp", "webp");
    }
    if bytes.starts_with(b"BM") {
        return ("image/bmp", "bmp");
    }
    if bytes.len() >= 12
        && &bytes[4..8] == b"ftyp"
        && (&bytes[8..12] == b"avif" || &bytes[8..12] == b"avis")
    {
        return ("image/avif", "avif");
    }
    let head_len = bytes.len().min(256);
    if let Ok(head) = std::str::from_utf8(&bytes[..head_len]) {
        let low = head.trim_start().to_ascii_lowercase();
        if low.starts_with("<svg") || (low.starts_with("<?xml") && low.contains("<svg")) {
            return ("image/svg+xml", "svg");
        }
    }
    ("application/octet-stream", "bin")
}

/// Convert a JSON scalar (`Null`/`String`/`Number`/`Bool`) to plain `String`, returning `""` for `Null` or compound values.
pub fn json_scalar_to_string(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        Value::Bool(b) => b.to_string(),
        _ => String::new(),
    }
}

pub fn val_f64(v: &Value) -> Option<f64> {
    value_to_lenient_f64(v)
}

pub fn clamp_f64(v: f64, min: f64, max: f64) -> f64 {
    if !v.is_finite() {
        return min;
    }
    v.clamp(min, max)
}
