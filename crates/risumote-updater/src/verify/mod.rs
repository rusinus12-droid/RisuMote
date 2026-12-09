// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! Release archive verification, manifest/checksum validation, and payload allowlists.

mod allowlist;
mod checksum;
mod constants;
mod manifest;
mod semver;

use std::collections::BTreeMap;

use serde_json::Value;

use crate::error::UpdateError;
use crate::platform::{binary_name_for_platform, verify_binary_magic};
use crate::zip::read_zip;

pub use allowlist::{is_allowed_payload_rel, is_executable_rel, is_launcher_rel};
pub use checksum::{normalize_digest, parse_sums, sha256_hex};
pub use constants::{
    CORE_REQUIRED_COMMON, EXECUTABLE_LAUNCHER_FILES, LAUNCHER_FILES, MANIFEST_SCHEMA_V1,
    MANIFEST_SCHEMA_V2, MAX_ENTRIES, MAX_ENTRY_BYTES, MAX_ZIP_BYTES, META_FILES, REPOSITORY_OWNER,
    REPOSITORY_REPO, REPOSITORY_SLUG, REPOSITORY_WEB, UPDATER_CONTRACT,
};
use constants::{MANIFEST_FILE, VERSION_FILE};
pub use semver::{compare_versions, is_valid_semver, parse_semver_parts};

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

    let manifest_bytes = files.get(MANIFEST_FILE).expect("checked above");
    let manifest: Value = serde_json::from_slice(manifest_bytes).map_err(|_| {
        UpdateError::new(
            "manifest_invalid",
            "update-manifest.json을 읽지 못했습니다.",
        )
    })?;
    let vm =
        manifest::validate_manifest(&manifest, expected_ver, opts.expected_platform.as_deref())?;
    let m_obj = manifest.as_object().expect("validated object");
    manifest::verify_payload_and_checksums(&files, m_obj, &vm)?;

    let version_text = std::str::from_utf8(files.get(VERSION_FILE).expect("checked above"))
        .unwrap_or("")
        .trim()
        .to_string();
    if version_text != expected_ver {
        return Err(UpdateError::new(
            "payload_version_mismatch",
            format!("VERSION 파일({version_text})이 릴리즈({expected_ver})와 다릅니다."),
        ));
    }

    if let Some(plat) = vm.eff_platform.as_deref() {
        let bin = binary_name_for_platform(plat);
        if let Some(bin_data) = files.get(bin) {
            verify_binary_magic(bin, bin_data, plat)?;
        }
    }

    Ok(VerifiedRelease {
        version: version_text,
        platform: vm.eff_platform,
        manifest,
        files,
        modes,
        sha256: sha256_hex(buf),
    })
}
