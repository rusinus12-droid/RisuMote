// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! Release manifest and checksum cross-verification helpers.

use std::collections::BTreeMap;

use serde_json::{Map, Value};

use super::allowlist::is_allowed_payload_rel;
use super::checksum::{parse_sums, sha256_hex};
use super::constants::{
    CHECKSUMS_FILE, CORE_REQUIRED_COMMON, MANIFEST_SCHEMA_V1, MANIFEST_SCHEMA_V2, META_FILES,
    REPOSITORY_SLUG, UPDATER_CONTRACT, VALID_UPDATE_POLICIES,
};
use super::semver::is_valid_semver;
use crate::error::UpdateError;
use crate::platform::{
    binary_name_for_platform, expected_asset_name, expected_legacy_asset_name, KNOWN_PLATFORMS,
};

pub(super) struct ValidatedManifest<'a> {
    pub is_v2: bool,
    pub manifest_platform: Option<String>,
    pub eff_platform: Option<String>,
    pub manifest_files: &'a Map<String, Value>,
}

pub(super) fn validate_manifest<'a>(
    manifest: &'a Value,
    expected_ver: &str,
    expected_platform: Option<&str>,
) -> Result<ValidatedManifest<'a>, UpdateError> {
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
        if let Some(exp_plat) = expected_platform.filter(|s| !s.is_empty()) {
            if plat != exp_plat {
                return Err(UpdateError::new(
                    "manifest_mismatch",
                    format!("update-manifest.json platform 불일치 ({plat} ≠ {exp_plat})"),
                ));
            }
        }
    } else if let Some(exp_plat) = expected_platform.filter(|s| !s.is_empty()) {
        if let Some(plat) = manifest_platform.as_deref() {
            if plat != exp_plat {
                return Err(UpdateError::new(
                    "manifest_mismatch",
                    format!("update-manifest.json platform 불일치 ({plat} ≠ {exp_plat})"),
                ));
            }
        }
    }

    let eff_platform = expected_platform
        .map(str::to_string)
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
    if !VALID_UPDATE_POLICIES.contains(&policy) {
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
    if contract_val.unwrap_or(0) > UPDATER_CONTRACT {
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

    Ok(ValidatedManifest {
        is_v2,
        manifest_platform,
        eff_platform,
        manifest_files,
    })
}

pub(super) fn verify_payload_and_checksums(
    files: &BTreeMap<String, Vec<u8>>,
    manifest_obj: &Map<String, Value>,
    vm: &ValidatedManifest<'_>,
) -> Result<(), UpdateError> {
    for rel in files.keys() {
        if META_FILES.contains(&rel.as_str()) {
            continue;
        }
        if !vm.manifest_files.contains_key(rel)
            || !is_allowed_payload_rel(rel, vm.eff_platform.as_deref())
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
    if vm.is_v2 {
        let plat = vm.manifest_platform.as_deref().unwrap_or("");
        let bin = binary_name_for_platform(plat);
        if !files.contains_key(bin) {
            return Err(UpdateError::new(
                "release_file_missing",
                format!("필수 실행 파일이 없습니다: {bin}"),
            ));
        }
        if let Some(bin_name_field) = manifest_obj.get("binaryName").and_then(Value::as_str) {
            if bin_name_field != bin {
                return Err(UpdateError::new(
                    "manifest_mismatch",
                    format!("update-manifest.json binaryName 불일치 ({bin_name_field} ≠ {bin})"),
                ));
            }
        }
    }

    let sums_bytes = files.get(CHECKSUMS_FILE).expect("checked above");
    let sums_str = std::str::from_utf8(sums_bytes)
        .map_err(|_| UpdateError::new("checksums_invalid", "SHA256SUMS.txt UTF-8 인코딩 오류"))?;
    let sums = parse_sums(sums_str)?;

    for (rel, data) in files {
        if rel == CHECKSUMS_FILE {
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
    if vm.manifest_files.len() != payload_count {
        return Err(UpdateError::new(
            "manifest_files_mismatch",
            "update-manifest.json의 파일 목록이 ZIP 내용과 다릅니다.",
        ));
    }
    for rel in files.keys() {
        if META_FILES.contains(&rel.as_str()) {
            continue;
        }
        let mf_hash = vm
            .manifest_files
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
    Ok(())
}
