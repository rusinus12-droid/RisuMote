// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! Transactional release installer, lock management, rollback & Windows running-exe swap.

mod fs_swap;
mod journal;

use std::cmp::Ordering;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::Value;

use crate::error::UpdateError;
use crate::github::{
    check_latest, download_asset, is_loopback_http_url, resolve_api_base, CheckOptions,
    ReleaseCheckInfo,
};
use crate::platform::current_platform;
use crate::verify::{
    compare_versions, is_executable_rel, is_launcher_rel, verify_release_archive, VerifiedRelease,
    VerifyOptions, META_FILES,
};

pub use fs_swap::{cleanup_old_binaries, replace_file_safe};
use journal::{
    iso_stamp_now, now_unix_secs, update_dir, write_journal, UpdateLock, BACKUPS_DIR,
    BACKUP_KEEP_COUNT, JOURNAL_SCHEMA_V1,
};
pub use journal::{read_installed_version, read_journal, JournalFileEntry, UpdateJournal};

const POLICY_PROGRAM_ONLY: &str = "program_only";
const FALLBACK_ZERO_VERSION: &str = "0.0.0";
const LAUNCHER_STAGED_SUFFIX: &str = ".new";

#[derive(Debug, Clone)]
pub struct InstallResult {
    pub from: String,
    pub to: String,
    pub staged_launchers: Vec<String>,
    pub backup_dir: PathBuf,
}

#[derive(Debug, Clone)]
pub struct RollbackResult {
    pub rolled_back: bool,
    pub from: Option<String>,
    pub to: Option<String>,
}

#[derive(Debug, Clone)]
pub struct UpdateToLatestResult {
    pub updated: bool,
    pub info: ReleaseCheckInfo,
    pub install: Option<InstallResult>,
}

pub fn assert_policy(verified: &VerifiedRelease, current_version: &str) -> Result<(), UpdateError> {
    let policy = verified
        .manifest
        .get("updatePolicy")
        .and_then(Value::as_str)
        .unwrap_or("");
    if policy != POLICY_PROGRAM_ONLY {
        return Err(UpdateError::new(
            "manual_update_required",
            format!(
                "v{}은 자동 업데이트를 지원하지 않습니다. 릴리즈 페이지에서 직접 설치해 주세요.",
                verified.version
            ),
        ));
    }
    let min_src = verified
        .manifest
        .get("minimumSourceVersion")
        .and_then(Value::as_str)
        .unwrap_or(FALLBACK_ZERO_VERSION);
    if compare_versions(current_version, min_src) == Ordering::Less {
        return Err(UpdateError::new(
            "source_version_too_old",
            format!("현재 v{current_version}은 너무 오래되어 자동 업데이트할 수 없습니다 (최소 v{min_src})."),
        ));
    }
    if compare_versions(&verified.version, current_version) != Ordering::Greater {
        return Err(UpdateError::new(
            "not_newer",
            format!("이미 v{current_version}입니다."),
        ));
    }
    Ok(())
}

/// Applies a verified release archive to `root` cleanly with backup & rollback safety.
pub fn install_release(
    root: &Path,
    verified: &VerifiedRelease,
    current_version_override: Option<&str>,
    mut log: impl FnMut(&str),
) -> Result<InstallResult, UpdateError> {
    let root = fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    let current_version = current_version_override
        .map(str::to_string)
        .unwrap_or_else(|| read_installed_version(&root, FALLBACK_ZERO_VERSION));
    assert_policy(verified, &current_version)?;

    let _lock = UpdateLock::acquire(&root)?;
    if let Some(pending) = read_journal(&root) {
        if pending.state == "installing" || pending.state == "installed" {
            return Err(UpdateError::new(
                "update_pending",
                "이전 업데이트가 아직 확정되지 않았습니다. 서버를 다시 시작하거나 --recover를 실행해 주세요.",
            ));
        }
    }

    let backup_dir = update_dir(&root)
        .join(BACKUPS_DIR)
        .join(format!("v{current_version}-{}", now_unix_secs()));
    fs::create_dir_all(&backup_dir)?;

    let program_rels: Vec<String> = verified
        .files
        .keys()
        .filter(|rel| !META_FILES.contains(&rel.as_str()) && !is_launcher_rel(rel))
        .cloned()
        .collect();
    let files_meta: Vec<JournalFileEntry> = program_rels
        .iter()
        .map(|rel| JournalFileEntry {
            rel: rel.clone(),
            had_original: root.join(rel).exists(),
        })
        .collect();

    let mut journal = UpdateJournal {
        schema: JOURNAL_SCHEMA_V1.to_string(),
        state: "installing".to_string(),
        from: current_version.clone(),
        to: verified.version.clone(),
        backup_dir: backup_dir.to_string_lossy().to_string(),
        files: files_meta.clone(),
        staged_launchers: Vec::new(),
        started_at: iso_stamp_now(),
        updated_at: iso_stamp_now(),
        committed_at: None,
        rolled_back_at: None,
    };
    write_journal(&root, &mut journal)?;

    let plat = verified.platform.as_deref().unwrap_or(current_platform());

    let step_res: Result<Vec<String>, UpdateError> = (|| {
        for f in &files_meta {
            if f.had_original {
                let dst = backup_dir.join(&f.rel);
                if let Some(parent) = dst.parent() {
                    fs::create_dir_all(parent)?;
                }
                fs::copy(root.join(&f.rel), dst)?;
            }
        }
        log(&format!("백업 완료: {}", backup_dir.display()));

        for f in &files_meta {
            let data = verified
                .files
                .get(&f.rel)
                .ok_or_else(|| UpdateError::new("release_file_missing", f.rel.clone()))?;
            let exec = is_executable_rel(&f.rel, plat);
            replace_file_safe(&root.join(&f.rel), data, exec)?;
        }

        let launcher_rels: Vec<String> = verified
            .files
            .keys()
            .filter(|rel| !META_FILES.contains(&rel.as_str()) && is_launcher_rel(rel))
            .cloned()
            .collect();
        let mut staged = Vec::new();
        for rel in launcher_rels {
            let Some(data) = verified.files.get(&rel) else {
                continue;
            };
            let target = root.join(&rel);
            let exec = is_executable_rel(&rel, plat);
            if !target.exists() {
                replace_file_safe(&target, data, exec)?;
            } else if fs::read(&target).ok().as_deref() != Some(data.as_slice()) {
                let mut os = target.as_os_str().to_os_string();
                os.push(LAUNCHER_STAGED_SUFFIX);
                replace_file_safe(&PathBuf::from(os), data, exec)?;
                staged.push(rel);
            }
        }

        journal.state = "installed".to_string();
        journal.staged_launchers = staged.clone();
        write_journal(&root, &mut journal)?;
        log(&format!(
            "v{current_version} → v{} 파일 교체 완료",
            verified.version
        ));
        Ok(staged)
    })();

    match step_res {
        Ok(staged_launchers) => Ok(InstallResult {
            from: current_version,
            to: verified.version.clone(),
            staged_launchers,
            backup_dir,
        }),
        Err(err) => {
            let _ = rollback_unlocked(&root, &mut log);
            Err(err)
        }
    }
}

fn rollback_unlocked(
    root: &Path,
    mut log: impl FnMut(&str),
) -> Result<RollbackResult, UpdateError> {
    let Some(mut j) = read_journal(root) else {
        return Ok(RollbackResult {
            rolled_back: false,
            from: None,
            to: None,
        });
    };
    if j.state != "installing" && j.state != "installed" {
        return Ok(RollbackResult {
            rolled_back: false,
            from: None,
            to: None,
        });
    }
    let backup_dir = PathBuf::from(&j.backup_dir);
    let plat = current_platform();
    for f in &j.files {
        let target = root.join(&f.rel);
        let backup = backup_dir.join(&f.rel);
        if f.had_original && backup.exists() {
            let bytes = fs::read(&backup)?;
            let exec = is_executable_rel(&f.rel, plat);
            replace_file_safe(&target, &bytes, exec)?;
        } else if !f.had_original && target.exists() {
            let _ = fs::remove_file(&target);
        }
    }
    j.state = "rolled_back".to_string();
    j.rolled_back_at = Some(iso_stamp_now());
    write_journal(root, &mut j)?;
    log(&format!("업데이트를 되돌렸습니다: v{} → v{}", j.to, j.from));
    Ok(RollbackResult {
        rolled_back: true,
        from: Some(j.to),
        to: Some(j.from),
    })
}

pub fn rollback(root: &Path, mut log: impl FnMut(&str)) -> Result<RollbackResult, UpdateError> {
    let root = fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    let _lock = UpdateLock::acquire(&root)?;
    rollback_unlocked(&root, &mut log)
}

pub fn recover_if_needed(
    root: &Path,
    mut log: impl FnMut(&str),
) -> Result<RollbackResult, UpdateError> {
    if let Some(j) = read_journal(root) {
        if j.state == "installing" {
            return rollback(root, &mut log);
        }
    }
    Ok(RollbackResult {
        rolled_back: false,
        from: None,
        to: None,
    })
}

pub fn commit_installed(root: &Path, running_version: &str) -> Result<bool, UpdateError> {
    let Some(mut j) = read_journal(root) else {
        return Ok(false);
    };
    if j.state != "installed" || j.to != running_version {
        return Ok(false);
    }
    j.state = "committed".to_string();
    j.committed_at = Some(iso_stamp_now());
    write_journal(root, &mut j)?;

    let backups_root = update_dir(root).join(BACKUPS_DIR);
    if let Ok(rd) = fs::read_dir(&backups_root) {
        let mut dirs: Vec<(PathBuf, SystemTime)> = rd
            .flatten()
            .filter_map(|e| {
                let m = e.metadata().ok()?;
                if !m.is_dir() {
                    return None;
                }
                Some((e.path(), m.modified().unwrap_or(UNIX_EPOCH)))
            })
            .collect();
        dirs.sort_by_key(|a| std::cmp::Reverse(a.1));
        for (old_dir, _) in dirs.into_iter().skip(BACKUP_KEEP_COUNT) {
            let _ = fs::remove_dir_all(old_dir);
        }
    }
    cleanup_old_binaries(root);
    Ok(true)
}

pub async fn update_to_latest<F, L>(
    root: &Path,
    current_version: &str,
    platform: Option<&str>,
    api_base: Option<&str>,
    mut on_phase: F,
    mut log: L,
) -> Result<UpdateToLatestResult, UpdateError>
where
    F: FnMut(&str, Option<&str>),
    L: FnMut(&str),
{
    let plat = platform.unwrap_or(current_platform()).to_string();
    let eff_api = resolve_api_base(api_base);
    let allow_local_http = is_loopback_http_url(&eff_api);

    on_phase("checking", None);
    let info = check_latest(&CheckOptions {
        current_version: current_version.to_string(),
        platform: plat.clone(),
        api_base: Some(eff_api),
    })
    .await?;

    if !info.available {
        return Ok(UpdateToLatestResult {
            updated: false,
            info,
            install: None,
        });
    }

    let asset = info.asset.as_ref().ok_or_else(|| {
        UpdateError::new(
            "release_asset_missing",
            "릴리즈에 공식 업데이트 ZIP이 없습니다.",
        )
    })?;
    let latest_ver = info.latest_version.as_deref().unwrap_or("");
    on_phase("downloading", Some(latest_ver));
    let zip_bytes = download_asset(asset, allow_local_http).await?;

    on_phase("verifying", Some(latest_ver));
    let verified = verify_release_archive(
        &zip_bytes,
        &VerifyOptions {
            expected_version: latest_ver.to_string(),
            expected_platform: Some(plat),
        },
    )?;

    on_phase("installing", Some(latest_ver));
    let install = install_release(root, &verified, Some(current_version), &mut log)?;

    Ok(UpdateToLatestResult {
        updated: true,
        info,
        install: Some(install),
    })
}
