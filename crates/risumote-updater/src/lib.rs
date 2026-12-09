// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! RisuMote self-updater, archive verifier, GitHub client, and rollback engine (Phase 7).

pub mod error;
pub mod github;
pub mod install;
pub mod platform;
pub mod verify;
pub mod zip;

pub use error::UpdateError;
pub use github::{
    check_latest, download_asset, is_loopback_http_url, resolve_api_base, CheckOptions,
    ReleaseAsset, ReleaseCheckInfo,
};
pub use install::{
    assert_policy, cleanup_old_binaries, commit_installed, install_release, read_installed_version,
    read_journal, recover_if_needed, replace_file_safe, rollback, update_to_latest, InstallResult,
    JournalFileEntry, RollbackResult, UpdateJournal, UpdateToLatestResult,
};
pub use platform::{
    binary_name_for_platform, current_platform, expected_asset_name, expected_legacy_asset_name,
    parse_asset_name, verify_binary_magic, KNOWN_PLATFORMS,
};
pub use verify::{
    compare_versions, is_allowed_payload_rel, is_executable_rel, is_launcher_rel, is_valid_semver,
    normalize_digest, parse_sums, sha256_hex, verify_release_archive, VerifiedRelease,
    VerifyOptions, CORE_REQUIRED_COMMON, EXECUTABLE_LAUNCHER_FILES, LAUNCHER_FILES,
    MANIFEST_SCHEMA_V1, MANIFEST_SCHEMA_V2, MAX_ENTRIES, MAX_ENTRY_BYTES, MAX_ZIP_BYTES,
    META_FILES, REPOSITORY_OWNER, REPOSITORY_REPO, REPOSITORY_SLUG, REPOSITORY_WEB,
    UPDATER_CONTRACT,
};
pub use zip::{crc32, read_zip, write_zip, ZipEntry, ZipWriteEntry};
