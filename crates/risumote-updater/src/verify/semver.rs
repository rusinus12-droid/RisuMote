// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! Strict `major.minor.patch` semantic version parsing and comparison.

use std::cmp::Ordering;

pub fn is_valid_semver(s: &str) -> bool {
    let mut parts = s.trim().split('.');
    let Some(a) = parts.next() else { return false };
    let Some(b) = parts.next() else { return false };
    let Some(c) = parts.next() else { return false };
    if parts.next().is_some() {
        return false;
    }
    [a, b, c].iter().all(|p| {
        if p.is_empty() || !p.bytes().all(|ch| ch.is_ascii_digit()) {
            return false;
        }
        p == &"0" || !p.starts_with('0')
    })
}

pub fn parse_semver_parts(s: &str) -> Option<(u64, u64, u64)> {
    let clean = s.trim().trim_start_matches(['v', 'V']);
    if !is_valid_semver(clean) {
        return None;
    }
    let mut it = clean.split('.');
    Some((
        it.next()?.parse().ok()?,
        it.next()?.parse().ok()?,
        it.next()?.parse().ok()?,
    ))
}

pub fn compare_versions(a: &str, b: &str) -> Ordering {
    let pa = parse_semver_parts(a).unwrap_or((0, 0, 0));
    let pb = parse_semver_parts(b).unwrap_or((0, 0, 0));
    pa.cmp(&pb)
}
