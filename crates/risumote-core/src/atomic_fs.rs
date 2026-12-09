// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! Atomic file writes with restrictive permissions (`0o600` on Unix).

use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use rand::RngCore;

use crate::constants::{RISUMOTE_DOT_PREFIX, RISUSTAND_DOT_PREFIX, TEMP_FILE_PREFIX};

const TMP_RAND_BYTES: usize = 6;
#[cfg(unix)]
const PRIVATE_FILE_MODE: u32 = 0o600;

fn temp_path_for(target: &Path) -> PathBuf {
    let mut bytes = [0u8; TMP_RAND_BYTES];
    rand::thread_rng().fill_bytes(&mut bytes);
    let suffix = hex::encode(bytes);
    let mut os = target.as_os_str().to_os_string();
    os.push(format!("{TEMP_FILE_PREFIX}{suffix}"));
    PathBuf::from(os)
}

#[cfg(windows)]
fn windows_replace_file(src: &Path, dst: &Path) -> io::Result<()> {
    use std::ffi::OsStr;
    use std::iter::once;
    use std::os::windows::ffi::OsStrExt;

    extern "system" {
        fn MoveFileExW(
            lp_existing_file_name: *const u16,
            lp_new_file_name: *const u16,
            dw_flags: u32,
        ) -> i32;
    }

    const MOVEFILE_REPLACE_EXISTING: u32 = 0x1;
    const MOVEFILE_WRITE_THROUGH: u32 = 0x8;

    fn to_wide(s: &OsStr) -> Vec<u16> {
        s.encode_wide().chain(once(0)).collect()
    }

    let src_w = to_wide(src.as_os_str());
    let dst_w = to_wide(dst.as_os_str());
    // SAFETY: `src_w` and `dst_w` are null-terminated UTF-16 buffers valid for the call duration.
    let ok = unsafe {
        MoveFileExW(
            src_w.as_ptr(),
            dst_w.as_ptr(),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        )
    };
    if ok != 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

/// Write `content` to a sibling temp file (with `0o600` mode on Unix) and rename into `path`.
pub fn write_atomic_private(path: &Path, content: &[u8]) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
    }

    let tmp = temp_path_for(path);
    let write_res = (|| -> io::Result<()> {
        let mut opts = OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(PRIVATE_FILE_MODE);
        }
        let mut f = opts.open(&tmp)?;
        f.write_all(content)?;
        f.sync_all()?;
        drop(f);

        match fs::rename(&tmp, path) {
            Ok(()) => Ok(()),
            Err(err) => {
                #[cfg(windows)]
                {
                    if let Ok(()) = windows_replace_file(&tmp, path) {
                        return Ok(());
                    }
                }
                Err(err)
            }
        }
    })();

    if write_res.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    write_res
}

/// Write `content` exclusively if `path` does not yet exist (`create_new`), with `0o600` on Unix.
pub fn write_new_private(path: &Path, content: &[u8]) -> io::Result<bool> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
    }
    let mut opts = OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    match opts.open(path) {
        Ok(mut f) => {
            f.write_all(content)?;
            f.sync_all()?;
            Ok(true)
        }
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => Ok(false),
        Err(e) => Err(e),
    }
}

/// Resolve `primary` under `root`, falling back to `legacy` if `primary` does not exist.
pub fn resolve_read_path(root: &Path, primary: &str, legacy: &str) -> PathBuf {
    let p = root.join(primary);
    if p.exists() {
        return p;
    }
    let l = root.join(legacy);
    if l.exists() {
        return l;
    }
    p
}

/// If `path` exists, returns it; otherwise if its filename starts with `.risumote-`,
/// checks the sibling `.risustand-*` legacy filename and returns it if it exists.
pub fn resolve_read_file(path: &Path) -> PathBuf {
    if path.exists() {
        return path.to_path_buf();
    }
    if let Some(name) = path.file_name().and_then(|s| s.to_str()) {
        if let Some(rest) = name.strip_prefix(RISUMOTE_DOT_PREFIX) {
            let legacy = path.with_file_name(format!("{RISUSTAND_DOT_PREFIX}{rest}"));
            if legacy.exists() {
                return legacy;
            }
        }
    }
    path.to_path_buf()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let mut b = [0u8; 4];
        rand::thread_rng().fill_bytes(&mut b);
        let dir = std::env::temp_dir().join(format!("rs-atomic-{name}-{}", hex::encode(b)));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn write_atomic_creates_and_overwrites() {
        let dir = temp_dir("overwrite");
        let file = dir.join("sample.txt");

        write_atomic_private(&file, b"first\n").unwrap();
        assert_eq!(fs::read_to_string(&file).unwrap(), "first\n");

        write_atomic_private(&file, b"second\n").unwrap();
        assert_eq!(fs::read_to_string(&file).unwrap(), "second\n");

        let leftovers: Vec<_> = fs::read_dir(&dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name().to_string_lossy().contains(".rs-tmp-"))
            .collect();
        assert!(leftovers.is_empty());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn write_new_private_does_not_overwrite() {
        let dir = temp_dir("exclusive");
        let file = dir.join("token");
        assert!(write_new_private(&file, b"tok1\n").unwrap());
        assert!(!write_new_private(&file, b"tok2\n").unwrap());
        assert_eq!(fs::read_to_string(&file).unwrap(), "tok1\n");
        let _ = fs::remove_dir_all(&dir);
    }
}
