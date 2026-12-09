// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! Update journal persistence, lockfile management, and version reading.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::error::UpdateError;
use crate::verify::is_valid_semver;

pub(super) const UPDATE_DIR: &str = ".update";
pub(super) const JOURNAL_FILE: &str = "journal.json";
pub(super) const LOCK_FILE: &str = "lock";
pub(super) const VERSION_FILE: &str = "VERSION";
pub(super) const BACKUPS_DIR: &str = "backups";
pub(super) const JOURNAL_SCHEMA_V1: &str = "risumote.update-journal.v1";
pub(super) const LOCK_STALE_TTL: Duration = Duration::from_secs(10 * 60);
pub(super) const BACKUP_KEEP_COUNT: usize = 2;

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

pub(super) fn update_dir(root: &Path) -> PathBuf {
    root.join(UPDATE_DIR)
}

fn journal_path(root: &Path) -> PathBuf {
    update_dir(root).join(JOURNAL_FILE)
}

pub(super) fn now_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

pub(super) fn iso_stamp_now() -> String {
    risumote_core::iso_utc_now()
}

pub fn read_installed_version(root: &Path, fallback: &str) -> String {
    match fs::read_to_string(root.join(VERSION_FILE)) {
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

pub(super) fn write_journal(root: &Path, journal: &mut UpdateJournal) -> Result<(), UpdateError> {
    fs::create_dir_all(update_dir(root))?;
    journal.updated_at = iso_stamp_now();
    let bytes = serde_json::to_vec_pretty(journal)
        .map_err(|e| UpdateError::new("io_error", e.to_string()))?;
    risumote_core::atomic_fs::write_atomic_private(&journal_path(root), &bytes)?;
    Ok(())
}

pub(super) struct UpdateLock {
    path: PathBuf,
}

impl UpdateLock {
    pub(super) fn acquire(root: &Path) -> Result<Self, UpdateError> {
        fs::create_dir_all(update_dir(root))?;
        let lock = update_dir(root).join(LOCK_FILE);
        if let Ok(meta) = fs::metadata(&lock) {
            if let Ok(modified) = meta.modified() {
                if let Ok(age) = SystemTime::now().duration_since(modified) {
                    if age > LOCK_STALE_TTL {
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
