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

mod cli;
use cli::*;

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
