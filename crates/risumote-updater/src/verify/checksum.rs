// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! SHA-256 hashing and `SHA256SUMS.txt` parsing.

use std::collections::BTreeMap;

use sha2::{Digest, Sha256};

use crate::error::UpdateError;

const SHA256_HEX_LEN: usize = 64;
const CHECKSUM_LINE_MIN_LEN: usize = SHA256_HEX_LEN + 3;

pub fn sha256_hex(data: &[u8]) -> String {
    hex::encode(Sha256::digest(data))
}

pub fn normalize_digest(value: &str) -> Option<String> {
    let trimmed = value.trim();
    let hex_part = trimmed
        .strip_prefix("sha256:")
        .or_else(|| trimmed.strip_prefix("SHA256:"))?;
    if hex_part.len() == SHA256_HEX_LEN && hex_part.bytes().all(|b| b.is_ascii_hexdigit()) {
        Some(hex_part.to_ascii_lowercase())
    } else {
        None
    }
}

pub fn parse_sums(text: &str) -> Result<BTreeMap<String, String>, UpdateError> {
    let mut map = BTreeMap::new();
    for line in text.split('\n') {
        let clean = line.trim_end_matches('\r');
        if clean.trim().is_empty() {
            continue;
        }
        if clean.len() < CHECKSUM_LINE_MIN_LEN {
            return Err(UpdateError::new(
                "checksums_invalid",
                "SHA256SUMS.txt 형식이 올바르지 않습니다.",
            ));
        }
        let hash = &clean[..SHA256_HEX_LEN];
        let sep = &clean[SHA256_HEX_LEN..SHA256_HEX_LEN + 2];
        let rel = &clean[SHA256_HEX_LEN + 2..];
        if !hash.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
            || (sep != "  " && sep != " *")
            || rel.is_empty()
        {
            return Err(UpdateError::new(
                "checksums_invalid",
                "SHA256SUMS.txt 형식이 올바르지 않습니다.",
            ));
        }
        if map.insert(rel.to_string(), hash.to_string()).is_some() {
            return Err(UpdateError::new(
                "checksums_invalid",
                "SHA256SUMS.txt에 중복 항목이 있습니다.",
            ));
        }
    }
    Ok(map)
}
