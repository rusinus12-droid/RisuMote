// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! Release archive verification, manifest/checksum validation, and payload allowlists.

use std::cmp::Ordering;
use std::collections::BTreeMap;

use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::error::UpdateError;
use crate::platform::{
    binary_name_for_platform, expected_asset_name, expected_legacy_asset_name, verify_binary_magic,
    KNOWN_PLATFORMS,
};
use crate::zip::read_zip;

pub const REPOSITORY_OWNER: &str = "rusinus12-droid";
pub const REPOSITORY_REPO: &str = "RisuMote";
pub const REPOSITORY_SLUG: &str = "rusinus12-droid/RisuMote";
pub const REPOSITORY_WEB: &str = "https://github.com/rusinus12-droid/RisuMote";

pub const MANIFEST_SCHEMA_V1: &str = "risumote.update-manifest.v1";
pub const MANIFEST_SCHEMA_V2: &str = "risumote.update-manifest.v2";
pub const UPDATER_CONTRACT: u64 = 2;

pub const MAX_ZIP_BYTES: usize = 128 * 1024 * 1024;
pub const MAX_ENTRY_BYTES: usize = 128 * 1024 * 1024;
pub const MAX_ENTRIES: usize = 200;

pub const LAUNCHER_FILES: &[&str] = &[
    "01-start-risumote-remote.bat",
    "01-start-risumote-remote.sh",
    "02-stop-risumote-remote.bat",
    "02-stop-risumote-remote.sh",
    "03-update-risumote.bat",
    "03-update-risumote.sh",
    "04-change-risumote-port.bat",
    "04-change-risumote-port.sh",
    "05-rotate-risumote-token.bat",
    "05-rotate-risumote-token.sh",
];

pub const EXECUTABLE_LAUNCHER_FILES: &[&str] = &[
    "01-start-risumote-remote.sh",
    "02-stop-risumote-remote.sh",
    "03-update-risumote.sh",
    "04-change-risumote-port.sh",
    "05-rotate-risumote-token.sh",
];

pub const META_FILES: &[&str] = &["update-manifest.json", "SHA256SUMS.txt"];

pub const CORE_REQUIRED_COMMON: &[&str] = &[
    "risumote.js",
    "VERSION",
    "release-policy.json",
    "LICENSE.txt",
    "README.md",
];

const SAFE_EXTRA_EXTENSIONS: &[&str] = &[
    "js", "cjs", "mjs", "json", "txt", "md", "html", "css", "svg", "risup", "wasm", "lua", "bat",
    "sh",
];

#[derive(Debug, Clone, Default)]
pub struct VerifyOptions {
    pub expected_version: String,
    pub expected_platform: Option<String>,
}

#[derive(Debug, Clone)]
pub struct VerifiedRelease {
    pub version: String,
    pub platform: Option<String>,
    pub manifest: Value,
    pub files: BTreeMap<String, Vec<u8>>,
    pub modes: BTreeMap<String, u32>,
    pub sha256: String,
}

pub fn sha256_hex(data: &[u8]) -> String {
    hex::encode(Sha256::digest(data))
}

pub fn normalize_digest(value: &str) -> Option<String> {
    let trimmed = value.trim();
    let hex_part = trimmed
        .strip_prefix("sha256:")
        .or_else(|| trimmed.strip_prefix("SHA256:"))?;
    if hex_part.len() == 64 && hex_part.bytes().all(|b| b.is_ascii_hexdigit()) {
        Some(hex_part.to_ascii_lowercase())
    } else {
        None
    }
}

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
    if lower.starts_with(".risumote-")
        || lower.starts_with(".risustand-")
        || lower.starts_with(".update/")
        || lower.starts_with(".git/")
        || lower.ends_with(".pem")
        || lower.ends_with(".key")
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
    // Check clean character set + allowed non-binary extension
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

pub fn parse_sums(text: &str) -> Result<BTreeMap<String, String>, UpdateError> {
    let mut map = BTreeMap::new();
    for line in text.split('\n') {
        let clean = line.trim_end_matches('\r');
        if clean.trim().is_empty() {
            continue;
        }
        if clean.len() < 67 {
            return Err(UpdateError::new(
                "checksums_invalid",
                "SHA256SUMS.txt 형식이 올바르지 않습니다.",
            ));
        }
        let hash = &clean[..64];
        let sep = &clean[64..66];
        let rel = &clean[66..];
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

/// Verifies an official RisuMote release ZIP (v1 or v2).
pub fn verify_release_archive(
    buf: &[u8],
    opts: &VerifyOptions,
) -> Result<VerifiedRelease, UpdateError> {
    if !is_valid_semver(&opts.expected_version) {
        return Err(UpdateError::new(
            "release_version_invalid",
            "릴리즈 버전을 알 수 없습니다.",
        ));
    }
    let expected_ver = opts.expected_version.trim();
    let prefix = format!("RisuMote-{expected_ver}/");
    let entries = read_zip(buf, MAX_ENTRIES, MAX_ENTRY_BYTES)?;

    let mut files = BTreeMap::new();
    let mut modes = BTreeMap::new();
    for e in entries {
        let Some(rel) = e.name.strip_prefix(&prefix) else {
            return Err(UpdateError::new(
                "release_layout_invalid",
                format!("ZIP 최상위 폴더가 {prefix} 가 아닙니다: {}", e.name),
            ));
        };
        if rel.is_empty() {
            return Err(UpdateError::new(
                "release_layout_invalid",
                format!("예상하지 못한 하위 경로: {}", e.name),
            ));
        }
        files.insert(rel.to_string(), e.data);
        modes.insert(rel.to_string(), e.mode);
    }

    for &req in META_FILES {
        if !files.contains_key(req) {
            return Err(UpdateError::new(
                "release_file_missing",
                format!("필수 파일이 없습니다: {req}"),
            ));
        }
    }

    let manifest_bytes = files.get("update-manifest.json").expect("checked above");
    let manifest: Value = serde_json::from_slice(manifest_bytes).map_err(|_| {
        UpdateError::new(
            "manifest_invalid",
            "update-manifest.json을 읽지 못했습니다.",
        )
    })?;
    let m_obj = manifest.as_object().ok_or_else(|| {
        UpdateError::new(
            "manifest_invalid",
            "update-manifest.json이 객체가 아닙니다.",
        )
    })?;

    let schema = m_obj.get("schema").and_then(Value::as_str).unwrap_or("");
    if schema != MANIFEST_SCHEMA_V1 && schema != MANIFEST_SCHEMA_V2 {
        return Err(UpdateError::new(
            "manifest_mismatch",
            format!("update-manifest.json schema 불일치 ({schema})"),
        ));
    }
    let is_v2 = schema == MANIFEST_SCHEMA_V2;

    let manifest_platform = m_obj
        .get("platform")
        .and_then(Value::as_str)
        .map(str::to_string);
    if is_v2 {
        let plat = manifest_platform.as_deref().ok_or_else(|| {
            UpdateError::new(
                "manifest_invalid",
                "update-manifest.json에 platform이 없습니다.",
            )
        })?;
        if !KNOWN_PLATFORMS.contains(&plat) {
            return Err(UpdateError::new(
                "manifest_mismatch",
                format!("알 수 없는 platform: {plat}"),
            ));
        }
        if let Some(exp_plat) = opts.expected_platform.as_deref().filter(|s| !s.is_empty()) {
            if plat != exp_plat {
                return Err(UpdateError::new(
                    "manifest_mismatch",
                    format!("update-manifest.json platform 불일치 ({plat} ≠ {exp_plat})"),
                ));
            }
        }
    } else if let Some(exp_plat) = opts.expected_platform.as_deref().filter(|s| !s.is_empty()) {
        if let Some(plat) = manifest_platform.as_deref() {
            if plat != exp_plat {
                return Err(UpdateError::new(
                    "manifest_mismatch",
                    format!("update-manifest.json platform 불일치 ({plat} ≠ {exp_plat})"),
                ));
            }
        }
    }

    let eff_platform = opts
        .expected_platform
        .clone()
        .or_else(|| manifest_platform.clone());

    let want_asset = if is_v2 {
        expected_asset_name(expected_ver, manifest_platform.as_deref().unwrap_or(""))
    } else {
        expected_legacy_asset_name(expected_ver)
    };
    let want_tag = format!("v{expected_ver}");
    for (k, want) in [
        ("repository", REPOSITORY_SLUG),
        ("version", expected_ver),
        ("tag", want_tag.as_str()),
        ("assetName", want_asset.as_str()),
    ] {
        let actual = m_obj.get(k).and_then(Value::as_str).unwrap_or("");
        if actual != want {
            return Err(UpdateError::new(
                "manifest_mismatch",
                format!("update-manifest.json {k} 불일치 ({actual} ≠ {want})"),
            ));
        }
    }

    let policy = m_obj
        .get("updatePolicy")
        .and_then(Value::as_str)
        .unwrap_or("");
    if policy != "program_only" && policy != "manual_required" {
        return Err(UpdateError::new(
            "manifest_policy_invalid",
            "알 수 없는 업데이트 정책입니다.",
        ));
    }
    let min_src = m_obj
        .get("minimumSourceVersion")
        .and_then(Value::as_str)
        .unwrap_or("");
    if !is_valid_semver(min_src) {
        return Err(UpdateError::new(
            "manifest_invalid",
            "minimumSourceVersion이 올바르지 않습니다.",
        ));
    }
    let contract_val = m_obj.get("updaterContract").and_then(Value::as_u64);
    if is_v2 && contract_val.is_none() {
        return Err(UpdateError::new(
            "manifest_invalid",
            "update-manifest.json의 updaterContract 형식이 올바르지 않습니다.",
        ));
    }
    let contract = contract_val.unwrap_or(0);
    if contract > UPDATER_CONTRACT {
        return Err(UpdateError::new(
            "updater_contract_newer",
            "이 업데이트는 더 새로운 업데이터가 필요합니다. 릴리즈 페이지에서 직접 받아 주세요.",
        ));
    }
    let manifest_files = m_obj
        .get("files")
        .and_then(Value::as_object)
        .ok_or_else(|| {
            UpdateError::new(
                "manifest_files_mismatch",
                "update-manifest.json의 files 항목이 올바르지 않습니다.",
            )
        })?;

    for rel in files.keys() {
        if META_FILES.contains(&rel.as_str()) {
            continue;
        }
        if !manifest_files.contains_key(rel)
            || !is_allowed_payload_rel(rel, eff_platform.as_deref())
        {
            return Err(UpdateError::new(
                "release_unexpected_file",
                format!("예상하지 못한 파일: {rel}"),
            ));
        }
    }
    for &req in CORE_REQUIRED_COMMON {
        if !files.contains_key(req) {
            return Err(UpdateError::new(
                "release_file_missing",
                format!("필수 파일이 없습니다: {req}"),
            ));
        }
    }
    if is_v2 {
        let plat = manifest_platform.as_deref().unwrap_or("");
        let bin = binary_name_for_platform(plat);
        if !files.contains_key(bin) {
            return Err(UpdateError::new(
                "release_file_missing",
                format!("필수 실행 파일이 없습니다: {bin}"),
            ));
        }
        if let Some(bin_name_field) = m_obj.get("binaryName").and_then(Value::as_str) {
            if bin_name_field != bin {
                return Err(UpdateError::new(
                    "manifest_mismatch",
                    format!("update-manifest.json binaryName 불일치 ({bin_name_field} ≠ {bin})"),
                ));
            }
        }
    }

    let sums_bytes = files.get("SHA256SUMS.txt").expect("checked above");
    let sums_str = std::str::from_utf8(sums_bytes)
        .map_err(|_| UpdateError::new("checksums_invalid", "SHA256SUMS.txt UTF-8 인코딩 오류"))?;
    let sums = parse_sums(sums_str)?;

    for (rel, data) in &files {
        if rel == "SHA256SUMS.txt" {
            continue;
        }
        let Some(expected_hash) = sums.get(rel) else {
            return Err(UpdateError::new(
                "checksum_missing",
                format!("SHA256SUMS.txt에 {rel} 항목이 없습니다."),
            ));
        };
        if &sha256_hex(data) != expected_hash {
            return Err(UpdateError::new(
                "checksum_mismatch",
                format!("파일 해시 불일치: {rel}"),
            ));
        }
    }
    for rel in sums.keys() {
        if !files.contains_key(rel) {
            return Err(UpdateError::new(
                "checksum_extra",
                format!("SHA256SUMS.txt의 {rel} 파일이 ZIP에 없습니다."),
            ));
        }
    }

    let payload_count = files
        .keys()
        .filter(|rel| !META_FILES.contains(&rel.as_str()))
        .count();
    if manifest_files.len() != payload_count {
        return Err(UpdateError::new(
            "manifest_files_mismatch",
            "update-manifest.json의 파일 목록이 ZIP 내용과 다릅니다.",
        ));
    }
    for rel in files.keys() {
        if META_FILES.contains(&rel.as_str()) {
            continue;
        }
        let mf_hash = manifest_files
            .get(rel)
            .and_then(Value::as_str)
            .unwrap_or("");
        if sums.get(rel).map(String::as_str) != Some(mf_hash) {
            return Err(UpdateError::new(
                "manifest_files_mismatch",
                format!("update-manifest.json 해시 불일치: {rel}"),
            ));
        }
    }

    let version_text = std::str::from_utf8(files.get("VERSION").expect("checked above"))
        .unwrap_or("")
        .trim()
        .to_string();
    if version_text != expected_ver {
        return Err(UpdateError::new(
            "payload_version_mismatch",
            format!("VERSION 파일({version_text})이 릴리즈({expected_ver})와 다릅니다."),
        ));
    }

    if let Some(plat) = eff_platform.as_deref() {
        let bin = binary_name_for_platform(plat);
        if let Some(bin_data) = files.get(bin) {
            verify_binary_magic(bin, bin_data, plat)?;
        }
    }

    Ok(VerifiedRelease {
        version: version_text,
        platform: eff_platform,
        manifest,
        files,
        modes,
        sha256: sha256_hex(buf),
    })
}
