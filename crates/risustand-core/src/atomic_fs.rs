//! Atomic file writes with restrictive permissions (`0o600` on Unix).

use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use rand::RngCore;

fn temp_path_for(target: &Path) -> PathBuf {
    let mut bytes = [0u8; 6];
    rand::thread_rng().fill_bytes(&mut bytes);
    let suffix = hex::encode(bytes);
    let mut os = target.as_os_str().to_os_string();
    os.push(format!(".rs-tmp-{suffix}"));
    PathBuf::from(os)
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
            opts.mode(0o600);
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
                    // On Windows, overwriting an existing target via rename can fail in some environments.
                    if path.exists() {
                        let _ = fs::remove_file(path);
                        return fs::rename(&tmp, path);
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
