// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! `admin` subcommand (port/token management).

#[allow(unused_imports)]
use super::*;

pub(crate) fn ask_line(prompt: &str) -> String {
    print!("{prompt}");
    let _ = io::stdout().flush();
    let stdin = io::stdin();
    let mut line = String::new();
    let _ = stdin.lock().read_line(&mut line);
    line.trim().to_string()
}

pub(crate) fn print_token_next_steps() {
    println!();
    println!("  [적용 방법]");
    println!("  1. 실행 중인 중계 서버를 끄고(02-stop-risumote-remote) 다시 켜 주세요(01-start-risumote-remote).");
    println!(
        "  2. PC RisuAI -> RisuMote 원격 접속 설정 및 Custom API 키에 새 토큰을 입력해 주세요."
    );
    println!("  3. 기존 기기는 401 로그아웃되며 새 토큰으로 재로그인해야 합니다.");
}

pub(crate) fn print_port_next_steps(port: u16) {
    println!();
    println!("  [적용 방법]");
    println!("  1. 서버를 재시작해 주세요: 02-stop-risumote-remote -> 01-start-risumote-remote");
    println!("  2. PC RisuAI 브릿지 주소 : http://127.0.0.1:{port}");
    println!("  3. PC RisuAI 프록시 URL    : http://127.0.0.1:{port}/v1/chat/completions");
}

pub(crate) fn run_admin(action: AdminCommands) -> i32 {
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
