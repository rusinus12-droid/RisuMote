// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! Archive payload path allowlist and launcher/executable classification.

use super::constants::{
    BLOCKED_PREFIXES, BLOCKED_SUFFIXES, CORE_REQUIRED_COMMON, EXECUTABLE_LAUNCHER_FILES,
    LAUNCHER_FILES, SAFE_EXTRA_EXTENSIONS,
};
use crate::platform::binary_name_for_platform;

pub fn is_launcher_rel(rel: &str) -> bool {
    let lower = rel.to_ascii_lowercase();
    LAUNCHER_FILES.contains(&rel) || lower.ends_with(".bat") || lower.ends_with(".sh")
}

pub fn is_executable_rel(rel: &str, platform: &str) -> bool {
    EXECUTABLE_LAUNCHER_FILES.contains(&rel)
        || rel.to_ascii_lowercase().ends_with(".sh")
        || (!platform.starts_with("windows") && rel == binary_name_for_platform(platform))
}

pub fn is_allowed_payload_rel(rel: &str, platform: Option<&str>) -> bool {
    if rel.is_empty() {
        return false;
    }
    let lower = rel.to_ascii_lowercase();
    if BLOCKED_PREFIXES.iter().any(|p| lower.starts_with(p))
        || BLOCKED_SUFFIXES.iter().any(|s| lower.ends_with(s))
    {
        return false;
    }
    for seg in rel.split('/') {
        if seg.is_empty() || seg.starts_with('.') {
            return false;
        }
        let seg_low = seg.to_ascii_lowercase();
        if seg_low == ".env" || seg_low.starts_with(".env.") {
            return false;
        }
    }
    if let Some(plat) = platform {
        if rel == binary_name_for_platform(plat) {
            return true;
        }
    }
    if CORE_REQUIRED_COMMON.contains(&rel) || LAUNCHER_FILES.contains(&rel) || rel == "LICENSE" {
        return true;
    }
    if !rel
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-' | b'/'))
    {
        return false;
    }
    if let Some((_, ext)) = rel.rsplit_once('.') {
        let ext_low = ext.to_ascii_lowercase();
        return SAFE_EXTRA_EXTENSIONS.contains(&ext_low.as_str());
    }
    false
}
