// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! Restart supervisor and shutdown signal handling.

#[allow(unused_imports)]
use super::*;

pub(crate) fn resolve_root(root: Option<PathBuf>) -> PathBuf {
    root.unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")))
}

pub(crate) struct PidFileGuard {
    pub(crate) path: PathBuf,
    pub(crate) pid: u32,
}

impl PidFileGuard {
    pub(crate) fn write(root: &Path) -> Self {
        let path = root.join(PID_FILE);
        let pid = process::id();
        let _ = fs::write(&path, format!("{pid}\n"));
        Self { path, pid }
    }
}

impl Drop for PidFileGuard {
    fn drop(&mut self) {
        if let Ok(raw) = fs::read_to_string(&self.path) {
            if raw.trim().parse::<u32>().ok() == Some(self.pid) {
                let _ = fs::remove_file(&self.path);
            }
        }
    }
}

pub(crate) fn resolve_server_binary(root: &Path) -> PathBuf {
    let bin = root.join(binary_name_for_platform(current_platform()));
    if bin.exists() {
        bin
    } else {
        std::env::current_exe().unwrap_or(bin)
    }
}

pub(crate) fn forward_args_after_exe() -> Vec<std::ffi::OsString> {
    std::env::args_os().skip(1).collect()
}

pub(crate) fn spawn_and_supervise_restart(
    root: &Path,
    token: &str,
    port: u16,
    host: &str,
    guard_update: bool,
) -> i32 {
    let exe = resolve_server_binary(root);
    let args = forward_args_after_exe();

    let mut allow_rollback = guard_update;
    loop {
        let started = Instant::now();
        let mut cmd = Command::new(&exe);
        cmd.args(&args)
            .env("RISU_REMOTE_TOKEN", token)
            .env("PORT", port.to_string())
            .env("HOST", host)
            .stdin(Stdio::inherit())
            .stdout(Stdio::inherit())
            .stderr(Stdio::inherit());
        let mut child = match cmd.spawn() {
            Ok(c) => c,
            Err(e) => {
                eprintln!("[Update] 재시작 실패: {e}");
                return 1;
            }
        };
        let status = match child.wait() {
            Ok(s) => s,
            Err(e) => {
                eprintln!("[Update] 자식 프로세스 대기 오류: {e}");
                return 1;
            }
        };
        let code = status.code().unwrap_or(1);
        let quick_fail = started.elapsed() < Duration::from_secs(20) && code != 0;
        let is_installed = read_journal(root).is_some_and(|j| j.state == "installed");
        if allow_rollback && quick_fail && is_installed {
            eprintln!("[Update] 새 버전이 정상적으로 시작되지 않아 이전 버전으로 되돌립니다.");
            match rollback(root, |m| eprintln!("[RisuMote Updater] {m}")) {
                Ok(_) => {
                    allow_rollback = false;
                    continue;
                }
                Err(e) => {
                    eprintln!("[Update] 롤백 실패: {e}");
                    return 1;
                }
            }
        }
        return code;
    }
}

pub(crate) async fn wait_for_shutdown_signal() {
    #[cfg(unix)]
    {
        let mut sigterm =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()).ok();
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {}
            _ = async {
                if let Some(ref mut s) = sigterm {
                    s.recv().await;
                } else {
                    std::future::pending::<()>().await;
                }
            } => {}
        }
    }
    #[cfg(not(unix))]
    {
        let _ = tokio::signal::ctrl_c().await;
    }
}
