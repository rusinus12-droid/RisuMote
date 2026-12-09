// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! `update` subcommand.

#[allow(unused_imports)]
use super::*;

pub(crate) async fn run_update(args: UpdateArgs) -> i32 {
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
