// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! Atomic file replacement and Windows running-binary `.old` swap cleanup.

use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use rand::RngCore;
use risumote_core::constants::TEMP_FILE_PREFIX;

use crate::error::UpdateError;

const TMP_RAND_BYTES: usize = 6;
const RENAME_MAX_ATTEMPTS: u32 = 12;
const RENAME_BACKOFF_STEP_MS: u64 = 50;
const WIN_ERROR_ACCESS_DENIED: i32 = 5;
const WIN_ERROR_SHARING_VIOLATION: i32 = 32;
#[cfg(unix)]
const MODE_EXECUTABLE: u32 = 0o755;
#[cfg(unix)]
const MODE_REGULAR: u32 = 0o644;

const OLD_BINARY_PREFIXES: &[&str] = &[
    "risumote.exe.old",
    "risumote.old",
    "risustand.exe.old",
    "risustand.old",
];
const FAILED_SWAP_MARKER: &str = ".rs-failed-";

fn rand_hex6() -> String {
    let mut b = [0u8; TMP_RAND_BYTES];
    rand::thread_rng().fill_bytes(&mut b);
    hex::encode(b)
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
        os.push(format!("{TEMP_FILE_PREFIX}{}", rand_hex6()));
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
            let mode = if executable {
                MODE_EXECUTABLE
            } else {
                MODE_REGULAR
            };
            fs::set_permissions(&tmp, fs::Permissions::from_mode(mode))?;
        }
        let _ = executable;

        for attempt in 0..=RENAME_MAX_ATTEMPTS {
            match fs::rename(&tmp, target) {
                Ok(()) => return Ok(()),
                Err(err) => {
                    let retryable = matches!(err.kind(), io::ErrorKind::PermissionDenied)
                        || matches!(
                            err.raw_os_error(),
                            Some(WIN_ERROR_ACCESS_DENIED) | Some(WIN_ERROR_SHARING_VIOLATION)
                        );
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
                    if !retryable || attempt == RENAME_MAX_ATTEMPTS {
                        return Err(err);
                    }
                    std::thread::sleep(Duration::from_millis(
                        RENAME_BACKOFF_STEP_MS * u64::from(attempt + 1),
                    ));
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
        if OLD_BINARY_PREFIXES.iter().any(|p| name.starts_with(p))
            || name.contains(FAILED_SWAP_MARKER)
        {
            let _ = fs::remove_file(entry.path());
        }
    }
}
