// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! Target platform identification, asset naming, and native binary format checks.

use crate::error::UpdateError;

pub const KNOWN_PLATFORMS: &[&str] = &[
    "windows-x86_64",
    "linux-x86_64",
    "macos-arm64",
    "macos-x86_64",
];

const WINDOWS_BIN_NAME: &str = "risumote.exe";
const UNIX_BIN_NAME: &str = "risumote";
const ASSET_PREFIX: &str = "RisuMote-";
const ASSET_EXT: &str = ".zip";

const PE_MIN_BYTES: usize = 64;
const ELF_MIN_BYTES: usize = 16;
const MACHO_MIN_BYTES: usize = 16;
const PE_MAGIC: &[u8; 2] = b"MZ";
const ELF_MAGIC: &[u8; 4] = b"\x7fELF";
const MACHO_MAGICS: &[[u8; 4]] = &[
    [0xcf, 0xfa, 0xed, 0xfe],
    [0xfe, 0xed, 0xfa, 0xcf],
    [0xce, 0xfa, 0xed, 0xfe],
    [0xfe, 0xed, 0xfa, 0xce],
    [0xca, 0xfe, 0xba, 0xbe],
    [0xbe, 0xba, 0xfe, 0xca],
];

pub fn current_platform() -> &'static str {
    #[cfg(all(target_os = "windows", target_arch = "x86_64"))]
    {
        "windows-x86_64"
    }
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    {
        "linux-x86_64"
    }
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    {
        "macos-arm64"
    }
    #[cfg(all(target_os = "macos", target_arch = "x86_64"))]
    {
        "macos-x86_64"
    }
    #[cfg(not(any(
        all(target_os = "windows", target_arch = "x86_64"),
        all(target_os = "linux", target_arch = "x86_64"),
        all(target_os = "macos", target_arch = "aarch64"),
        all(target_os = "macos", target_arch = "x86_64")
    )))]
    {
        "unknown"
    }
}

pub fn binary_name_for_platform(platform: &str) -> &'static str {
    if platform.starts_with("windows") {
        WINDOWS_BIN_NAME
    } else {
        UNIX_BIN_NAME
    }
}

pub fn expected_asset_name(version: &str, platform: &str) -> String {
    if platform.trim().is_empty() {
        expected_legacy_asset_name(version)
    } else {
        format!("{ASSET_PREFIX}{version}-{platform}{ASSET_EXT}")
    }
}

pub fn expected_legacy_asset_name(version: &str) -> String {
    format!("{ASSET_PREFIX}{version}{ASSET_EXT}")
}

/// Parses `RisuMote-<x.y.z>-<platform>.zip` or `RisuMote-<x.y.z>.zip`.
pub fn parse_asset_name(name: &str) -> Option<(String, Option<String>)> {
    let trimmed = name.trim();
    let stem = trimmed
        .strip_prefix(ASSET_PREFIX)?
        .strip_suffix(ASSET_EXT)?;
    if let Some((ver, plat)) = stem.split_once('-') {
        if crate::verify::is_valid_semver(ver) && KNOWN_PLATFORMS.contains(&plat) {
            return Some((ver.to_string(), Some(plat.to_string())));
        }
        return None;
    }
    if crate::verify::is_valid_semver(stem) {
        return Some((stem.to_string(), None));
    }
    None
}

pub fn verify_binary_magic(rel: &str, data: &[u8], platform: &str) -> Result<(), UpdateError> {
    let expected_bin = binary_name_for_platform(platform);
    if rel != expected_bin {
        return Ok(());
    }
    if platform.starts_with("windows") {
        if data.len() < PE_MIN_BYTES || &data[..2] != PE_MAGIC {
            return Err(UpdateError::new(
                "payload_binary_invalid",
                format!("실행 파일 헤더(PE/MZ)가 올바르지 않습니다: {rel}"),
            ));
        }
        return Ok(());
    }
    if platform.starts_with("linux") {
        if data.len() < ELF_MIN_BYTES || &data[..4] != ELF_MAGIC {
            return Err(UpdateError::new(
                "payload_binary_invalid",
                format!("실행 파일 헤더(ELF)가 올바르지 않습니다: {rel}"),
            ));
        }
        return Ok(());
    }
    if platform.starts_with("macos") {
        if data.len() < MACHO_MIN_BYTES {
            return Err(UpdateError::new(
                "payload_binary_invalid",
                format!("실행 파일 크기가 너무 작습니다: {rel}"),
            ));
        }
        let m: [u8; 4] = [data[0], data[1], data[2], data[3]];
        if !MACHO_MAGICS.contains(&m) {
            return Err(UpdateError::new(
                "payload_binary_invalid",
                format!("실행 파일 헤더(Mach-O)가 올바르지 않습니다: {rel}"),
            ));
        }
    }
    Ok(())
}
