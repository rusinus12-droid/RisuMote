// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! Release metadata, repository identity, archive limits, and file allowlists.

pub const REPOSITORY_OWNER: &str = "rusinus12-droid";
pub const REPOSITORY_REPO: &str = "RisuMote";
pub const REPOSITORY_SLUG: &str = "rusinus12-droid/RisuMote";
pub const REPOSITORY_WEB: &str = "https://github.com/rusinus12-droid/RisuMote";

pub const MANIFEST_SCHEMA_V1: &str = "risumote.update-manifest.v1";
pub const MANIFEST_SCHEMA_V2: &str = "risumote.update-manifest.v2";
pub const UPDATER_CONTRACT: u64 = 2;

pub const MANIFEST_FILE: &str = "update-manifest.json";
pub const CHECKSUMS_FILE: &str = "SHA256SUMS.txt";
pub const VERSION_FILE: &str = "VERSION";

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

pub const META_FILES: &[&str] = &[MANIFEST_FILE, CHECKSUMS_FILE];

pub const CORE_REQUIRED_COMMON: &[&str] = &[
    "risumote.js",
    VERSION_FILE,
    "release-policy.json",
    "LICENSE.txt",
    "README.md",
];

pub(super) const SAFE_EXTRA_EXTENSIONS: &[&str] = &[
    "js", "cjs", "mjs", "json", "txt", "md", "html", "css", "svg", "risup", "wasm", "lua", "bat",
    "sh",
];

pub(super) const BLOCKED_PREFIXES: &[&str] = &[".risumote-", ".risustand-", ".update/", ".git/"];
pub(super) const BLOCKED_SUFFIXES: &[&str] = &[".pem", ".key"];
pub(super) const VALID_UPDATE_POLICIES: &[&str] = &["program_only", "manual_required"];
