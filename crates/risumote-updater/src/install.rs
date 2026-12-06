// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! Transactional release installer, lock management, rollback & Windows running-exe swap.

use std::cmp::Ordering;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use rand::RngCore;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::error::UpdateError;
use crate::github::{
    check_latest, download_asset, is_loopback_http_url, resolve_api_base, CheckOptions,
    ReleaseCheckInfo,
};
use crate::platform::{binary_name_for_platform, current_platform};
use crate::verify::{
    compare_versions, is_executable_rel, is_launcher_rel, is_valid_semver, verify_release_archive,
    VerifiedRelease, VerifyOptions, META_FILES,
};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JournalFileEntry {
    pub rel: String,
    pub had_original: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateJournal {
    pub schema: String,
    pub state: String,
    pub from: String,
    pub to: String,
    pub backup_dir: String,
    #[serde(default)]
    pub files: Vec<JournalFileEntry>,
    #[serde(default)]
    pub staged_launchers: Vec<String>,
    #[serde(default)]
    pub started_at: String,
    #[serde(default)]
    pub updated_at: String,
    #[serde(default)]
    pub committed_at: Option<String>,
    #[serde(default)]
    pub rolled_back_at: Option<String>,
}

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

fn update_dir(root: &Path) -> PathBuf {
    root.join(".update")
}

fn journal_path(root: &Path) -> PathBuf {
    update_dir(root).join("journal.json")
}

fn now_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn iso_stamp_now() -> String {
    risumote_core::iso_utc_now()
}

fn rand_hex6() -> String {
    let mut b = [0u8; 6];
    rand::thread_rng().fill_bytes(&mut b);
    hex::encode(b)
}

pub fn read_installed_version(root: &Path, fallback: &str) -> String {
    match fs::read_to_string(root.join("VERSION")) {
        Ok(raw) => {
            let trimmed = raw.trim().to_string();
            if is_valid_semver(&trimmed) {
                trimmed
            } else {
                fallback.to_string()
            }
        }
        Err(_) => fallback.to_string(),
    }
}

pub fn read_journal(root: &Path) -> Option<UpdateJournal> {
    let raw = fs::read_to_string(journal_path(root)).ok()?;
    serde_json::from_str::<UpdateJournal>(&raw).ok()
}

fn write_journal(root: &Path, journal: &mut UpdateJournal) -> Result<(), UpdateError> {
    fs::create_dir_all(update_dir(root))?;
    journal.updated_at = iso_stamp_now();
    let bytes = serde_json::to_vec_pretty(journal)
        .map_err(|e| UpdateError::new("io_error", e.to_string()))?;
    risumote_core::atomic_fs::write_atomic_private(&journal_path(root), &bytes)?;
    Ok(())
}

struct UpdateLock {
    path: PathBuf,
}

impl UpdateLock {
    fn acquire(root: &Path) -> Result<Self, UpdateError> {
        fs::create_dir_all(update_dir(root))?;
        let lock = update_dir(root).join("lock");
        if let Ok(meta) = fs::metadata(&lock) {
            if let Ok(modified) = meta.modified() {
                if let Ok(age) = SystemTime::now().duration_since(modified) {
                    if age > Duration::from_secs(10 * 60) {
                        let _ = fs::remove_file(&lock);
                    }
                }
            }
        }
        let mut f = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&lock)
            .map_err(|_| UpdateError::new("update_locked", "다른 업데이트가 진행 중입니다."))?;
        let _ = write!(f, "{}", std::process::id());
        Ok(Self { path: lock })
    }
}

impl Drop for UpdateLock {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

/// Atomically writes `data` into `target`, handling Windows running-binary `.old` swap.
pub fn replace_file_safe(target: &Path, data: &[u8], executable: bool) -> Result<(), UpdateError> {
    if let Some(parent) = target.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
    }
    let tmp = {
        let mut os = target.as_os_str().to_os_string();
        os.push(format!(".rs-tmp-{}", rand_hex6()));
        PathBuf::from(os)
    };

    let write_res: io::Result<()> = (|| {
        let mut f = OpenOptions::new().write(true).create_new(true).open(&tmp)?;
        f.write_all(data)?;
        f.sync_all()?;
        drop(f);

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = if executable { 0o755 } else { 0o644 };
            fs::set_permissions(&tmp, fs::Permissions::from_mode(mode))?;
        }
        let _ = executable;

        for attempt in 0..=12u32 {
            match fs::rename(&tmp, target) {
                Ok(()) => return Ok(()),
                Err(err) => {
                    let retryable = matches!(err.kind(), io::ErrorKind::PermissionDenied)
                        || matches!(err.raw_os_error(), Some(5) | Some(32));
                    if retryable && target.exists() {
                        // Windows running binary swap or locked target: park existing target as .old
                        let old_path = {
                            let mut os = target.as_os_str().to_os_string();
                            os.push(".old");
                            let p = PathBuf::from(os);
                            if p.exists() && fs::remove_file(&p).is_err() {
                                let mut os2 = target.as_os_str().to_os_string();
                                os2.push(format!(".old-{}", rand_hex6()));
                                PathBuf::from(os2)
                            } else {
                                p
                            }
                        };
                        if fs::rename(target, &old_path).is_ok() {
                            if fs::rename(&tmp, target).is_ok() {
                                let _ = fs::remove_file(&old_path);
                                return Ok(());
                            }
                            let _ = fs::rename(&old_path, target);
                        }
                    }
                    if !retryable || attempt == 12 {
                        return Err(err);
                    }
                    std::thread::sleep(Duration::from_millis(50 * u64::from(attempt + 1)));
                }
            }
        }
        unreachable!()
    })();

    if write_res.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    write_res.map_err(UpdateError::from)
}

/// Removes leftover `.old*` / `.rs-failed-*` binaries left behind from Windows live swaps.
pub fn cleanup_old_binaries(root: &Path) {
    let Ok(rd) = fs::read_dir(root) else {
        return;
    };
    for entry in rd.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        if name.starts_with("risumote.exe.old")
            || name.starts_with("risumote.old")
            || name.starts_with("risustand.exe.old")
            || name.starts_with("risustand.old")
            || name.contains(".rs-failed-")
        {
            let _ = fs::remove_file(entry.path());
        }
    }
}

pub fn assert_policy(verified: &VerifiedRelease, current_version: &str) -> Result<(), UpdateError> {
    let policy = verified
        .manifest
        .get("updatePolicy")
        .and_then(Value::as_str)
        .unwrap_or("");
    if policy != "program_only" {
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
        .unwrap_or("0.0.0");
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
        .unwrap_or_else(|| read_installed_version(&root, "0.0.0"));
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
        .join("backups")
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
        schema: "risumote.update-journal.v1".to_string(),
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
                os.push(".new");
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

    // Keep the 2 newest backup directories
    let backups_root = update_dir(root).join("backups");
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
        for (old_dir, _) in dirs.into_iter().skip(2) {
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
            expected_platform: Some(plat.clone()),
        },
    )?;

    on_phase("installing", Some(latest_ver));
    let install = install_release(root, &verified, Some(current_version), &mut log)?;
    let _ = json!({
        "platform": plat,
        "binary": binary_name_for_platform(&plat),
    });

    Ok(UpdateToLatestResult {
        updated: true,
        info,
        install: Some(install),
    })
}
