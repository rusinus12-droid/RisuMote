// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! `stop` subcommand and PID termination.

#[allow(unused_imports)]
use super::*;

pub(crate) fn run_stop(args: StopArgs) -> i32 {
    let root = resolve_root(args.root);
    let pid_path = resolve_read_path(&root, PID_FILE, LEGACY_PID_FILE);
    let cleanup_pid_files = || {
        let _ = fs::remove_file(root.join(PID_FILE));
        let _ = fs::remove_file(root.join(LEGACY_PID_FILE));
    };
    println!("======================================================");
    println!("  RisuMote Remote Relay Stop");
    println!("======================================================");

    let Ok(raw) = fs::read_to_string(&pid_path) else {
        println!("[INFO] 실행 중인 RisuMote 중계 서버 PID 파일(.risumote-pid)이 없습니다.");
        return 0;
    };
    let Ok(pid) = raw.trim().parse::<u32>() else {
        cleanup_pid_files();
        println!("[INFO] 유효하지 않은 PID 파일을 정리했습니다.");
        return 0;
    };
    if pid == 0 || pid == process::id() {
        cleanup_pid_files();
        println!("[INFO] 종료할 대상 서버 프로세스가 없습니다.");
        return 0;
    }

    let stopped = terminate_pid(pid);
    cleanup_pid_files();
    if stopped {
        println!("[OK] RisuMote 중계 서버 종료 완료 (PID: {pid})");
    } else {
        println!("[INFO] 실행 중인 RisuMote 중계 서버가 이미 종료되었습니다 (PID: {pid}).");
    }
    0
}

#[cfg(windows)]
pub(crate) fn terminate_pid(pid: u32) -> bool {
    let Ok(out) = Command::new("taskkill")
        .args(["/PID", &pid.to_string(), "/F", "/T"])
        .output()
    else {
        return false;
    };
    out.status.success()
}

#[cfg(unix)]
pub(crate) fn terminate_pid(pid: u32) -> bool {
    let pid_s = pid.to_string();
    let Ok(st) = Command::new("kill").args(["-TERM", &pid_s]).status() else {
        return false;
    };
    if !st.success() {
        return false;
    }
    for _ in 0..20 {
        std::thread::sleep(Duration::from_millis(100));
        let alive = Command::new("kill")
            .args(["-0", &pid_s])
            .status()
            .is_ok_and(|s| s.success());
        if !alive {
            return true;
        }
    }
    let _ = Command::new("kill").args(["-KILL", &pid_s]).status();
    true
}

#[cfg(not(any(windows, unix)))]
pub(crate) fn terminate_pid(_pid: u32) -> bool {
    false
}
