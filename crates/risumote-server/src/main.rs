// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! CLI entrypoint for the RisuMote Rust binary (`serve`, `stop`, `admin`, `update`).

use std::fs;
use std::io::{self, BufRead, Write};
use std::net::{IpAddr, SocketAddr};
use std::path::{Path, PathBuf};
use std::process::{self, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use clap::{Args, Parser, Subcommand};
use risumote_core::admin::{
    ensure_token_file, mask_token, read_port_file, read_token_file, reset_port_file, revoke_token,
    rotate_token, write_port_file, DEFAULT_PORT, MAX_PORT, MIN_PORT,
};
use risumote_core::atomic_fs::resolve_read_path;
use risumote_core::RELAY_VERSION;
use risumote_server::{build_router, AppState, ServerOptions};
use risumote_updater::{
    binary_name_for_platform, check_latest, cleanup_old_binaries, commit_installed,
    current_platform, install_release, parse_asset_name, read_installed_version, read_journal,
    recover_if_needed, rollback, sha256_hex, update_to_latest, verify_release_archive,
    CheckOptions, VerifyOptions,
};
use tracing_subscriber::EnvFilter;

const PID_FILE: &str = ".risumote-pid";
const LEGACY_PID_FILE: &str = ".risustand-pid";

#[derive(Parser)]
#[command(
    name = "risumote",
    version = RELAY_VERSION,
    about = "RisuMote Remote Relay Server & Admin CLI"
)]
struct Cli {
    #[command(subcommand)]
    command: Option<Commands>,
}

#[derive(Subcommand)]
enum Commands {
    /// Start the RisuMote HTTP/SSE relay server (default)
    Serve(ServeArgs),
    /// Stop a running RisuMote background/terminal relay server
    Stop(StopArgs),
    /// Manage server port and security token
    Admin {
        #[command(subcommand)]
        action: AdminCommands,
    },
    /// Check or apply official GitHub releases
    Update(UpdateArgs),
}

#[derive(Args, Default)]
struct ServeArgs {
    #[arg(long, env = "HOST", default_value = "0.0.0.0")]
    host: String,

    #[arg(long, env = "PORT")]
    port: Option<u16>,

    #[arg(long)]
    root: Option<PathBuf>,

    #[arg(long, env = "RISU_REMOTE_TOKEN")]
    token: Option<String>,

    #[arg(long)]
    no_persist: bool,
}

#[derive(Args, Default)]
struct StopArgs {
    #[arg(long)]
    root: Option<PathBuf>,
}

#[derive(Subcommand)]
enum AdminCommands {
    /// Manage `.risumote-port`
    Port {
        #[command(subcommand)]
        action: Option<PortCommands>,
        #[arg(long)]
        set: Option<String>,
        #[arg(long)]
        reset: bool,
        #[arg(long)]
        root: Option<PathBuf>,
    },
    /// Manage `.risumote-token`
    Token {
        #[command(subcommand)]
        action: Option<TokenCommands>,
        #[arg(long)]
        rotate: bool,
        #[arg(long)]
        set: Option<String>,
        #[arg(long)]
        revoke: bool,
        #[arg(long)]
        root: Option<PathBuf>,
    },
}

#[derive(Subcommand)]
enum PortCommands {
    Get {
        #[arg(long)]
        root: Option<PathBuf>,
    },
    Set {
        port: String,
        #[arg(long)]
        root: Option<PathBuf>,
    },
    Reset {
        #[arg(long)]
        root: Option<PathBuf>,
    },
}

#[derive(Subcommand)]
enum TokenCommands {
    Show {
        #[arg(long)]
        root: Option<PathBuf>,
    },
    Rotate {
        #[arg(long)]
        custom: Option<String>,
        #[arg(long)]
        root: Option<PathBuf>,
    },
    Revoke {
        #[arg(long)]
        root: Option<PathBuf>,
    },
}

#[derive(Args)]
struct UpdateArgs {
    #[arg(long)]
    check: bool,
    #[arg(long)]
    apply: bool,
    #[arg(long = "release-zip")]
    release_zip: Option<PathBuf>,
    #[arg(long = "expected-sha256")]
    expected_sha256: Option<String>,
    #[arg(long)]
    recover: bool,
    #[arg(long)]
    root: Option<PathBuf>,
}

fn resolve_root(root: Option<PathBuf>) -> PathBuf {
    root.unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")))
}

struct PidFileGuard {
    path: PathBuf,
    pid: u32,
}

impl PidFileGuard {
    fn write(root: &Path) -> Self {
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

fn resolve_server_binary(root: &Path) -> PathBuf {
    let bin = root.join(binary_name_for_platform(current_platform()));
    if bin.exists() {
        bin
    } else {
        std::env::current_exe().unwrap_or(bin)
    }
}

fn forward_args_after_exe() -> Vec<std::ffi::OsString> {
    std::env::args_os().skip(1).collect()
}

fn spawn_and_supervise_restart(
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

#[tokio::main]
async fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .init();

    let cli = Cli::parse();
    let code = match cli.command {
        None => run_serve(ServeArgs::default()).await,
        Some(Commands::Serve(args)) => run_serve(args).await,
        Some(Commands::Stop(args)) => run_stop(args),
        Some(Commands::Admin { action }) => run_admin(action),
        Some(Commands::Update(args)) => run_update(args).await,
    };
    if code != 0 {
        process::exit(code);
    }
}

async fn wait_for_shutdown_signal() {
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

async fn run_serve(args: ServeArgs) -> i32 {
    let root_dir = resolve_root(args.root);
    cleanup_old_binaries(&root_dir);

    let port = args.port.unwrap_or_else(|| read_port_file(&root_dir));
    let token = match args
        .token
        .map(|t| t.trim().to_string())
        .filter(|t| !t.is_empty())
    {
        Some(t) => t,
        None => match ensure_token_file(&root_dir) {
            Ok(t) => t,
            Err(e) => {
                eprintln!("[ERROR] 토큰 초기화 실패: {e}");
                return 1;
            }
        },
    };

    let host_str = if args.host.trim().is_empty() {
        "0.0.0.0".to_string()
    } else {
        args.host.trim().to_string()
    };

    match recover_if_needed(&root_dir, |m| println!("[RisuMote Updater] {m}")) {
        Ok(r) if r.rolled_back => {
            println!("[Update] 중단된 업데이트를 되돌렸습니다. 복구된 버전으로 다시 시작합니다.");
            return spawn_and_supervise_restart(&root_dir, &token, port, &host_str, false);
        }
        Ok(_) => {}
        Err(e) => {
            eprintln!("[Update] 미완료 업데이트 복구 실패: {e}");
        }
    }

    let ip: IpAddr = match host_str.parse() {
        Ok(ip) => ip,
        Err(e) => {
            eprintln!("[ERROR] 올바르지 않은 호스트 주소 '{host_str}': {e}");
            return 1;
        }
    };

    let addr = SocketAddr::new(ip, port);
    let listener = match tokio::net::TcpListener::bind(addr).await {
        Ok(l) => l,
        Err(e) => {
            if e.kind() == io::ErrorKind::AddrInUse {
                eprintln!();
                eprintln!("[Server Error] 포트 {port} 번이 이미 사용 중입니다.");
                eprintln!(
                    "이미 켜져 있는 중계 서버를 끄려면 02-stop-risumote-remote 를 먼저 실행하거나 기존 창을 닫은 뒤 다시 시도하세요."
                );
            } else {
                eprintln!("[ERROR] 포트 {port} 바인딩 실패 ({addr}): {e}");
            }
            return 1;
        }
    };

    let pid_guard = PidFileGuard::write(&root_dir);
    if let Ok(true) = commit_installed(&root_dir, RELAY_VERSION) {
        println!("[RisuMote Updater] v{RELAY_VERSION} 업데이트가 확정되었습니다.");
    }

    let state = AppState::new(ServerOptions {
        root_dir: root_dir.clone(),
        port,
        token: token.clone(),
        persist_disabled: args.no_persist,
        config_override: None,
    });
    let restart_rx = state.install_restart_channel();

    // Non-blocking startup update check + console notice
    let state_for_update = state.clone();
    tokio::spawn(async move {
        if let Ok(info) = check_latest(&CheckOptions {
            current_version: state_for_update.relay_version.clone(),
            platform: current_platform().to_string(),
            api_base: None,
        })
        .await
        {
            if info.available {
                if let Some(ref latest) = info.latest_version {
                    println!(
                        "[RisuMote Updater] 새 버전 v{latest} 이(가) 있습니다. 모바일 '모듈/설정' 탭 또는 03-update-risumote 로 업데이트하세요."
                    );
                }
            }
            let mut u = state_for_update.update_state.write().await;
            u.info = Some(info);
            u.checked_at = Some(risumote_core::iso_utc_now());
        }
    });

    let state_for_shutdown = state.clone();
    let app = build_router(state);

    println!("======================================================");
    println!("  RisuMote Rust Relay Server v{RELAY_VERSION}");
    println!("======================================================");
    println!("  PC Bridge URL  : http://127.0.0.1:{port}");
    println!("  Proxy Router   : http://127.0.0.1:{port}/v1/chat/completions");
    println!("  Security Token : {token}");
    println!("======================================================");

    let restart_decision: Arc<Mutex<Option<bool>>> = Arc::new(Mutex::new(None));
    let rd_c = restart_decision.clone();
    let shutdown_fut = async move {
        tokio::select! {
            _ = wait_for_shutdown_signal() => {}
            res = restart_rx => {
                if let Ok(guard_update) = res {
                    if let Ok(mut d) = rd_c.lock() {
                        *d = Some(guard_update);
                    }
                }
            }
        }
        state_for_shutdown.trigger_shutdown();
    };

    let serve_res = axum::serve(
        listener,
        app.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .with_graceful_shutdown(shutdown_fut)
    .await;

    drop(pid_guard);

    if let Err(e) = serve_res {
        eprintln!("[ERROR] 서버 종료 오류: {e}");
        return 1;
    }

    let restart_guard = restart_decision.lock().ok().and_then(|d| *d);
    if let Some(guard_update) = restart_guard {
        tokio::time::sleep(Duration::from_millis(350)).await;
        return spawn_and_supervise_restart(&root_dir, &token, port, &host_str, guard_update);
    }

    0
}

fn run_stop(args: StopArgs) -> i32 {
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
fn terminate_pid(pid: u32) -> bool {
    let Ok(out) = Command::new("taskkill")
        .args(["/PID", &pid.to_string(), "/F", "/T"])
        .output()
    else {
        return false;
    };
    out.status.success()
}

#[cfg(unix)]
fn terminate_pid(pid: u32) -> bool {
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
fn terminate_pid(_pid: u32) -> bool {
    false
}

fn ask_line(prompt: &str) -> String {
    print!("{prompt}");
    let _ = io::stdout().flush();
    let stdin = io::stdin();
    let mut line = String::new();
    let _ = stdin.lock().read_line(&mut line);
    line.trim().to_string()
}

fn print_token_next_steps() {
    println!();
    println!("  [적용 방법]");
    println!("  1. 실행 중인 중계 서버를 끄고(02-stop-risumote-remote) 다시 켜 주세요(01-start-risumote-remote).");
    println!(
        "  2. PC RisuAI -> RisuMote 원격 접속 설정 및 Custom API 키에 새 토큰을 입력해 주세요."
    );
    println!("  3. 기존 기기는 401 로그아웃되며 새 토큰으로 재로그인해야 합니다.");
}

fn print_port_next_steps(port: u16) {
    println!();
    println!("  [적용 방법]");
    println!("  1. 서버를 재시작해 주세요: 02-stop-risumote-remote -> 01-start-risumote-remote");
    println!("  2. PC RisuAI 브릿지 주소 : http://127.0.0.1:{port}");
    println!("  3. PC RisuAI 프록시 URL    : http://127.0.0.1:{port}/v1/chat/completions");
}

fn run_admin(action: AdminCommands) -> i32 {
    match action {
        AdminCommands::Port {
            action: sub,
            set,
            reset,
            root,
        } => {
            if let Some(sub_cmd) = sub {
                match sub_cmd {
                    PortCommands::Get { root: r2 } => {
                        let r = resolve_root(r2.or(root));
                        println!("{}", read_port_file(&r));
                        return 0;
                    }
                    PortCommands::Set { port, root: r2 } => {
                        let r = resolve_root(r2.or(root));
                        return match write_port_file(&r, &port) {
                            Ok(p) => {
                                println!(
                                    "[OK] 서버 포트를 {p} 번으로 저장했습니다 (.risumote-port)."
                                );
                                print_port_next_steps(p);
                                0
                            }
                            Err(e) => {
                                eprintln!("[ERROR] {e}");
                                1
                            }
                        };
                    }
                    PortCommands::Reset { root: r2 } => {
                        let r = resolve_root(r2.or(root));
                        reset_port_file(&r);
                        println!("[OK] 서버 포트를 기본값({DEFAULT_PORT})으로 초기화했습니다.");
                        print_port_next_steps(DEFAULT_PORT);
                        return 0;
                    }
                }
            }
            let r = resolve_root(root);
            if reset {
                reset_port_file(&r);
                println!("[OK] 서버 포트를 기본값({DEFAULT_PORT})으로 초기화했습니다.");
                print_port_next_steps(DEFAULT_PORT);
                return 0;
            }
            if let Some(port_val) = set {
                return match write_port_file(&r, &port_val) {
                    Ok(p) => {
                        println!("[OK] 서버 포트를 {p} 번으로 변경했습니다 (.risumote-port).");
                        print_port_next_steps(p);
                        0
                    }
                    Err(e) => {
                        eprintln!("[ERROR] {e}");
                        1
                    }
                };
            }
            let cur = read_port_file(&r);
            println!("======================================================");
            println!("  RisuMote 중계 서버 포트 변경");
            println!("======================================================");
            println!("  현재 설정 포트 : {cur}");
            println!("  입력 가능 범위 : {MIN_PORT}~{MAX_PORT} (기본값 복원은 8787 또는 reset)");
            println!("  취소하려면 빈 칸으로 Enter를 누르세요.");
            println!();
            let raw = ask_line("새 포트 번호 입력: ");
            if raw.is_empty() {
                println!("취소되었습니다.");
                return 0;
            }
            if raw.eq_ignore_ascii_case("reset") || raw == DEFAULT_PORT.to_string() {
                reset_port_file(&r);
                println!("[OK] 서버 포트를 기본값 {DEFAULT_PORT} 번으로 설정했습니다.");
                print_port_next_steps(DEFAULT_PORT);
                return 0;
            }
            match write_port_file(&r, &raw) {
                Ok(next) => {
                    println!("[OK] 서버 포트를 {next} 번으로 저장했습니다 (.risumote-port).");
                    print_port_next_steps(next);
                    0
                }
                Err(e) => {
                    eprintln!("[ERROR] {e}");
                    1
                }
            }
        }
        AdminCommands::Token {
            action: sub,
            rotate,
            set,
            revoke,
            root,
        } => {
            if let Some(sub_cmd) = sub {
                match sub_cmd {
                    TokenCommands::Show { root: r2 } => {
                        let r = resolve_root(r2.or(root));
                        let cur = read_token_file(&r);
                        println!("{}", mask_token(&cur));
                        return 0;
                    }
                    TokenCommands::Rotate { custom, root: r2 } => {
                        let r = resolve_root(r2.or(root));
                        return match rotate_token(&r, custom.as_deref()) {
                            Ok((_, tok)) => {
                                println!("[OK] 새 보안 토큰: {tok}");
                                print_token_next_steps();
                                0
                            }
                            Err(e) => {
                                eprintln!("[ERROR] {e}");
                                1
                            }
                        };
                    }
                    TokenCommands::Revoke { root: r2 } => {
                        let r = resolve_root(r2.or(root));
                        if revoke_token(&r) {
                            println!("[OK] 기존 .risumote-token 파일을 완전히 삭제(폐기)했습니다.");
                        } else {
                            println!("[INFO] 삭제할 .risumote-token 파일이 이미 없습니다.");
                        }
                        print_token_next_steps();
                        return 0;
                    }
                }
            }
            let r = resolve_root(root);
            if rotate {
                return match rotate_token(&r, None) {
                    Ok((_, tok)) => {
                        println!("[OK] 기존 토큰을 폐기하고 새 랜덤 토큰을 발급했습니다.");
                        println!("  새 보안 토큰: {tok}");
                        print_token_next_steps();
                        0
                    }
                    Err(e) => {
                        eprintln!("[ERROR] {e}");
                        1
                    }
                };
            }
            if let Some(custom_val) = set {
                return match rotate_token(&r, Some(&custom_val)) {
                    Ok((_, tok)) => {
                        println!("[OK] 기존 토큰을 폐기하고 지정한 토큰으로 변경했습니다.");
                        println!("  새 보안 토큰: {tok}");
                        print_token_next_steps();
                        0
                    }
                    Err(e) => {
                        eprintln!("[ERROR] {e}");
                        1
                    }
                };
            }
            if revoke {
                if revoke_token(&r) {
                    println!("[OK] 기존 .risumote-token 파일을 완전히 삭제(폐기)했습니다.");
                } else {
                    println!("[INFO] 삭제할 .risumote-token 파일이 이미 없습니다.");
                }
                println!("  * 다음 서버 시작 시 새로운 랜덤 토큰이 자동 생성됩니다.");
                print_token_next_steps();
                return 0;
            }

            let cur = read_token_file(&r);
            println!("======================================================");
            println!("  RisuMote 보안 토큰 폐기 / 변경");
            println!("======================================================");
            println!("  현재 토큰 : {}", mask_token(&cur));
            println!();
            println!("  1) 새 랜덤 토큰 재발급 (기존 토큰 즉시 폐기)");
            println!("  2) 원하는 토큰으로 직접 변경 (8자 이상)");
            println!("  3) 토큰 파일 완전 폐기 (삭제 — 다음 서버 실행 시 자동 생성)");
            println!("  0) 취소");
            println!();
            let choice = ask_line("번호를 선택하세요 [1/2/3/0]: ");
            match choice.as_str() {
                "1" => match rotate_token(&r, None) {
                    Ok((_, tok)) => {
                        println!("[OK] 새 랜덤 토큰이 발급되었습니다: {tok}");
                        print_token_next_steps();
                        0
                    }
                    Err(e) => {
                        eprintln!("[ERROR] {e}");
                        1
                    }
                },
                "2" => {
                    let custom = ask_line("새 토큰 입력 (공백 없이 8자 이상): ");
                    match rotate_token(&r, Some(&custom)) {
                        Ok((_, tok)) => {
                            println!("[OK] 토큰이 변경되었습니다: {tok}");
                            print_token_next_steps();
                            0
                        }
                        Err(e) => {
                            eprintln!("[ERROR] {e}");
                            1
                        }
                    }
                }
                "3" => {
                    if revoke_token(&r) {
                        println!("[OK] 토큰 파일(.risumote-token)을 완전히 폐기했습니다.");
                    } else {
                        println!("[INFO] 이미 토큰 파일이 없습니다.");
                    }
                    print_token_next_steps();
                    0
                }
                _ => {
                    println!("취소되었습니다.");
                    0
                }
            }
        }
    }
}

async fn run_update(args: UpdateArgs) -> i32 {
    let root = resolve_root(args.root);
    let current = read_installed_version(&root, RELAY_VERSION);
    let plat = current_platform().to_string();
    let log = |msg: &str| println!("[RisuMote Updater] {msg}");
    log(&format!("설치된 버전: v{current} ({plat})"));

    if args.recover {
        return match rollback(&root, log) {
            Ok(r) if r.rolled_back => 0,
            Ok(_) => {
                log("되돌릴 미완료 업데이트가 없습니다.");
                0
            }
            Err(e) => {
                eprintln!("[RisuMote Updater] 실패: {e} ({})", e.code);
                1
            }
        };
    }

    if let Some(zip_path) = args.release_zip {
        let file_name = zip_path.file_name().and_then(|s| s.to_str()).unwrap_or("");
        let Some((ver, parsed_plat)) = parse_asset_name(file_name) else {
            eprintln!(
                "[RisuMote Updater] 실패: ZIP 이름은 RisuMote-x.y.z-<platform>.zip 이어야 합니다."
            );
            return 1;
        };
        let bytes = match fs::read(&zip_path) {
            Ok(b) => b,
            Err(e) => {
                eprintln!("[RisuMote Updater] 실패: {e}");
                return 1;
            }
        };
        if let Some(expected) = args.expected_sha256 {
            if !expected.trim().is_empty()
                && sha256_hex(&bytes) != expected.trim().to_ascii_lowercase()
            {
                eprintln!("[RisuMote Updater] 실패: ZIP의 SHA-256이 지정한 값과 다릅니다.");
                return 1;
            }
        }
        let verified = match verify_release_archive(
            &bytes,
            &VerifyOptions {
                expected_version: ver,
                expected_platform: parsed_plat.or_else(|| Some(plat.clone())),
            },
        ) {
            Ok(v) => v,
            Err(e) => {
                eprintln!("[RisuMote Updater] 실패: {e} ({})", e.code);
                return 1;
            }
        };
        return match install_release(&root, &verified, Some(&current), log) {
            Ok(r) => {
                let _ = commit_installed(&root, &r.to);
                for rel in &r.staged_launchers {
                    log(&format!(
                        "런처가 변경되었습니다: {rel}.new 를 확인 후 {rel} 에 덮어써 주세요."
                    ));
                }
                log("완료. 릴레이 서버를 다시 실행해 주세요.");
                0
            }
            Err(e) => {
                eprintln!("[RisuMote Updater] 실패: {e} ({})", e.code);
                1
            }
        };
    }

    if args.apply && !args.check {
        let res = update_to_latest(
            &root,
            &current,
            Some(&plat),
            None,
            |phase, ver_opt| {
                if let Some(v) = ver_opt {
                    log(&format!("{phase} v{v}..."));
                } else {
                    log(&format!("{phase}..."));
                }
            },
            log,
        )
        .await;
        return match res {
            Ok(r) if !r.updated => {
                log("이미 최신 버전입니다.");
                0
            }
            Ok(r) => {
                if let Some(inst) = r.install {
                    let _ = commit_installed(&root, &inst.to);
                    for rel in &inst.staged_launchers {
                        log(&format!(
                            "런처가 변경되었습니다: {rel}.new 를 확인 후 {rel} 에 덮어써 주세요."
                        ));
                    }
                    log(&format!(
                        "v{} 설치 완료. 릴레이 서버를 다시 실행해 주세요. 플러그인(risumote.js)은 RisuAI에서 업데이트됩니다.",
                        inst.to
                    ));
                }
                0
            }
            Err(e) => {
                eprintln!("[RisuMote Updater] 실패: {e} ({})", e.code);
                1
            }
        };
    }

    match check_latest(&CheckOptions {
        current_version: current.clone(),
        platform: plat,
        api_base: None,
    })
    .await
    {
        Ok(info) if info.available => {
            log(&format!(
                "새 버전 v{} 이(가) 있습니다: {}\n  설치: risumote update --apply",
                info.latest_version.as_deref().unwrap_or(""),
                info.html_url.as_deref().unwrap_or("")
            ));
            0
        }
        Ok(_) => {
            log("최신 버전입니다.");
            0
        }
        Err(e) => {
            eprintln!("[RisuMote Updater] 실패: {e} ({})", e.code);
            1
        }
    }
}
