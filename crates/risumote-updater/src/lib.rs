// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! RisuMote self-updater, archive verifier, GitHub client, and rollback engine (Phase 7).

pub mod error;
pub mod github;
pub mod install;
pub mod platform;
pub mod verify;
pub mod zip;

pub use error::UpdateError;
pub use github::{
    check_latest, download_asset, is_loopback_http_url, resolve_api_base, CheckOptions,
    ReleaseAsset, ReleaseCheckInfo,
};
pub use install::{
    assert_policy, cleanup_old_binaries, commit_installed, install_release, read_installed_version,
    read_journal, recover_if_needed, replace_file_safe, rollback, update_to_latest, InstallResult,
    JournalFileEntry, RollbackResult, UpdateJournal, UpdateToLatestResult,
};
pub use platform::{
    binary_name_for_platform, current_platform, expected_asset_name, expected_legacy_asset_name,
    parse_asset_name, verify_binary_magic, KNOWN_PLATFORMS,
};
pub use verify::{
    compare_versions, is_allowed_payload_rel, is_executable_rel, is_launcher_rel, is_valid_semver,
    normalize_digest, parse_sums, sha256_hex, verify_release_archive, VerifiedRelease,
    VerifyOptions, CORE_REQUIRED_COMMON, EXECUTABLE_LAUNCHER_FILES, LAUNCHER_FILES,
    MANIFEST_SCHEMA_V1, MANIFEST_SCHEMA_V2, MAX_ENTRIES, MAX_ENTRY_BYTES, MAX_ZIP_BYTES,
    META_FILES, REPOSITORY_OWNER, REPOSITORY_REPO, REPOSITORY_SLUG, REPOSITORY_WEB,
    UPDATER_CONTRACT,
};
pub use zip::{crc32, read_zip, write_zip, ZipEntry, ZipWriteEntry};

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Map, Value};
    use std::collections::BTreeMap;
    use std::fs;
    use std::path::PathBuf;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    struct DirGuard(PathBuf);
    impl Drop for DirGuard {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn temp_dir(prefix: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let d = std::env::temp_dir().join(format!("{prefix}_{}_{}", std::process::id(), nanos));
        fs::create_dir_all(&d).unwrap();
        d
    }

    fn fake_binary_for(plat: &str, marker: &str) -> Vec<u8> {
        let mut buf = if plat.starts_with("windows") {
            let mut v = vec![b'M', b'Z'];
            v.resize(64, 0);
            v
        } else if plat.starts_with("linux") {
            let mut v = vec![0x7f, b'E', b'L', b'F'];
            v.resize(32, 0);
            v
        } else {
            let mut v = vec![0xcf, 0xfa, 0xed, 0xfe];
            v.resize(32, 0);
            v
        };
        buf.extend_from_slice(marker.as_bytes());
        buf
    }

    fn build_test_release_zip(
        version: &str,
        plat: &str,
        policy: &str,
        min_src: &str,
        contract: u64,
        extra_files: Vec<(&str, Vec<u8>)>,
    ) -> Vec<u8> {
        let bin_name = binary_name_for_platform(plat);
        let prefix = format!("RisuMote-{version}/");
        let mut payload: BTreeMap<String, Vec<u8>> = BTreeMap::new();
        payload.insert(bin_name.to_string(), fake_binary_for(plat, version));
        payload.insert(
            "risumote.js".to_string(),
            format!("//@name risumote\n//@version {version}\n").into_bytes(),
        );
        payload.insert("VERSION".to_string(), format!("{version}\n").into_bytes());
        payload.insert(
            "release-policy.json".to_string(),
            serde_json::to_vec_pretty(&json!({
                "schema": "risumote.release-policy.v1",
                "version": version,
                "channel": "stable",
                "updatePolicy": policy,
                "minimumSourceVersion": min_src,
            }))
            .unwrap(),
        );
        payload.insert("LICENSE.txt".to_string(), b"LIBRA License 1.0\n".to_vec());
        payload.insert(
            "README.md".to_string(),
            format!("# RisuMote v{version}\n").into_bytes(),
        );
        payload.insert(
            "01-start-risumote-remote.bat".to_string(),
            b"@echo off\r\n".to_vec(),
        );
        payload.insert(
            "01-start-risumote-remote.sh".to_string(),
            b"#!/usr/bin/env bash\n".to_vec(),
        );
        for (k, v) in extra_files {
            payload.insert(k.to_string(), v);
        }

        let mut files_map = Map::new();
        for (rel, data) in &payload {
            files_map.insert(rel.clone(), Value::String(sha256_hex(data)));
        }
        let manifest = json!({
            "schema": MANIFEST_SCHEMA_V2,
            "repository": REPOSITORY_SLUG,
            "version": version,
            "tag": format!("v{version}"),
            "channel": "stable",
            "platform": plat,
            "binaryName": bin_name,
            "assetName": expected_asset_name(version, plat),
            "updatePolicy": policy,
            "minimumSourceVersion": min_src,
            "updaterContract": contract,
            "components": { "relay": version, "plugin": version, "updater": version },
            "files": files_map,
        });
        let manifest_bytes =
            format!("{}\n", serde_json::to_string_pretty(&manifest).unwrap()).into_bytes();

        let mut sums_items: Vec<(String, Vec<u8>)> = payload
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        sums_items.push(("update-manifest.json".to_string(), manifest_bytes.clone()));
        sums_items.sort_by(|a, b| a.0.cmp(&b.0));
        let sums_str = sums_items
            .iter()
            .map(|(rel, data)| format!("{}  {}", sha256_hex(data), rel))
            .collect::<Vec<_>>()
            .join("\n")
            + "\n";

        let mut zip_entries: Vec<ZipWriteEntry> = payload
            .into_iter()
            .map(|(rel, data)| ZipWriteEntry {
                mode: if is_executable_rel(&rel, plat) {
                    0o755
                } else {
                    0o644
                },
                name: format!("{prefix}{rel}"),
                data,
            })
            .collect();
        zip_entries.push(ZipWriteEntry {
            name: format!("{prefix}update-manifest.json"),
            data: manifest_bytes,
            mode: 0o644,
        });
        zip_entries.push(ZipWriteEntry {
            name: format!("{prefix}SHA256SUMS.txt"),
            data: sums_str.into_bytes(),
            mode: 0o644,
        });
        write_zip(&zip_entries, "2026-12-01T00:00:00Z").unwrap()
    }

    #[test]
    fn verify_rejects_tampering_traversal_unexpected_exe_and_bad_magic() {
        let plat = current_platform();
        let zip = build_test_release_zip("1.4.0", plat, "program_only", "1.2.0", 2, vec![]);

        let verified = verify_release_archive(
            &zip,
            &VerifyOptions {
                expected_version: "1.4.0".into(),
                expected_platform: Some(plat.into()),
            },
        )
        .expect("valid v2 archive");
        assert_eq!(verified.version, "1.4.0");
        assert_eq!(verified.platform.as_deref(), Some(plat));

        // Wrong expected platform
        let other_plat = if plat == "windows-x86_64" {
            "linux-x86_64"
        } else {
            "windows-x86_64"
        };
        let err = verify_release_archive(
            &zip,
            &VerifyOptions {
                expected_version: "1.4.0".into(),
                expected_platform: Some(other_plat.into()),
            },
        )
        .unwrap_err();
        assert_eq!(err.code, "manifest_mismatch");

        // CRC/byte tampering inside compressed payload & central directory
        let mut flipped = zip.clone();
        let mid = flipped.len() / 2;
        flipped[mid] ^= 0xff;
        assert!(verify_release_archive(
            &flipped,
            &VerifyOptions {
                expected_version: "1.4.0".into(),
                expected_platform: Some(plat.into()),
            },
        )
        .is_err());

        // Path traversal entry
        let raw_entries = read_zip(&zip, MAX_ENTRIES, MAX_ENTRY_BYTES).unwrap();
        let mut trav_entries: Vec<ZipWriteEntry> = raw_entries
            .iter()
            .map(|e| ZipWriteEntry {
                name: e.name.clone(),
                data: e.data.clone(),
                mode: e.mode,
            })
            .collect();
        trav_entries.push(ZipWriteEntry {
            name: "RisuMote-1.4.0/../evil.txt".into(),
            data: b"x".to_vec(),
            mode: 0o644,
        });
        let trav_zip = write_zip(&trav_entries, "2026-12-01T00:00:00Z").unwrap();
        let err = verify_release_archive(
            &trav_zip,
            &VerifyOptions {
                expected_version: "1.4.0".into(),
                expected_platform: Some(plat.into()),
            },
        )
        .unwrap_err();
        assert_eq!(err.code, "zip_entry_path_unsafe");

        // Unexpected payload.exe inside manifest & archive -> release_unexpected_file
        let bad_exe_zip = build_test_release_zip(
            "1.4.0",
            plat,
            "program_only",
            "1.2.0",
            2,
            vec![("evil.exe", b"MZ".to_vec())],
        );
        let err = verify_release_archive(
            &bad_exe_zip,
            &VerifyOptions {
                expected_version: "1.4.0".into(),
                expected_platform: Some(plat.into()),
            },
        )
        .unwrap_err();
        assert_eq!(err.code, "release_unexpected_file");

        // Corrupted binary magic -> payload_binary_invalid
        let bad_bin_zip = build_test_release_zip(
            "1.4.0",
            plat,
            "program_only",
            "1.2.0",
            2,
            vec![(
                binary_name_for_platform(plat),
                b"NOT_A_BINARY_HEADER_1234567890".repeat(3),
            )],
        );
        let err = verify_release_archive(
            &bad_bin_zip,
            &VerifyOptions {
                expected_version: "1.4.0".into(),
                expected_platform: Some(plat.into()),
            },
        )
        .unwrap_err();
        assert_eq!(err.code, "payload_binary_invalid");
    }

    #[test]
    fn install_preserves_secrets_stages_launchers_commits_and_rolls_back() {
        let dir = temp_dir("rs_up_inst");
        let _guard = DirGuard(dir.clone());
        let plat = current_platform();
        let bin_name = binary_name_for_platform(plat);

        fs::write(dir.join("VERSION"), "1.3.0\n").unwrap();
        fs::write(dir.join(bin_name), fake_binary_for(plat, "1.3.0")).unwrap();
        fs::write(dir.join("01-start-risumote-remote.bat"), "@echo old\r\n").unwrap();
        fs::write(dir.join(".risumote-token"), "keep-me-secret\n").unwrap();
        fs::write(dir.join(".risumote-config.json"), r#"{"keep":true}"#).unwrap();
        fs::write(dir.join(".risustand-token"), "keep-legacy-secret\n").unwrap();

        let zip = build_test_release_zip("1.4.0", plat, "program_only", "1.2.0", 2, vec![]);
        let verified = verify_release_archive(
            &zip,
            &VerifyOptions {
                expected_version: "1.4.0".into(),
                expected_platform: Some(plat.into()),
            },
        )
        .unwrap();

        let res = install_release(&dir, &verified, None, |_| {}).unwrap();
        assert_eq!(res.from, "1.3.0");
        assert_eq!(res.to, "1.4.0");
        assert_eq!(read_installed_version(&dir, "0.0.0"), "1.4.0");
        assert_eq!(
            fs::read_to_string(dir.join(".risumote-token")).unwrap(),
            "keep-me-secret\n"
        );
        assert_eq!(
            fs::read_to_string(dir.join(".risustand-token")).unwrap(),
            "keep-legacy-secret\n"
        );
        assert_eq!(
            res.staged_launchers,
            vec!["01-start-risumote-remote.bat".to_string()]
        );
        assert!(dir.join("01-start-risumote-remote.bat.new").exists());
        assert_eq!(read_journal(&dir).unwrap().state, "installed");

        // Rollback restores 1.3.0
        let rb = rollback(&dir, |_| {}).unwrap();
        assert!(rb.rolled_back);
        assert_eq!(read_installed_version(&dir, "0.0.0"), "1.3.0");
        assert_eq!(
            fs::read(dir.join(bin_name)).unwrap(),
            fake_binary_for(plat, "1.3.0")
        );
        assert_eq!(read_journal(&dir).unwrap().state, "rolled_back");

        // Re-install then commit
        install_release(&dir, &verified, None, |_| {}).unwrap();
        assert!(!commit_installed(&dir, "0.0.0").unwrap());
        assert!(commit_installed(&dir, "1.4.0").unwrap());
        assert_eq!(read_journal(&dir).unwrap().state, "committed");

        // Interrupted "installing" journal auto-recovers at startup
        let zip15 = build_test_release_zip("1.5.0", plat, "program_only", "1.2.0", 2, vec![]);
        let v15 = verify_release_archive(
            &zip15,
            &VerifyOptions {
                expected_version: "1.5.0".into(),
                expected_platform: Some(plat.into()),
            },
        )
        .unwrap();
        install_release(&dir, &v15, None, |_| {}).unwrap();
        let mut j = read_journal(&dir).unwrap();
        j.state = "installing".to_string();
        fs::write(
            dir.join(".update/journal.json"),
            serde_json::to_vec_pretty(&j).unwrap(),
        )
        .unwrap();
        let rec = recover_if_needed(&dir, |_| {}).unwrap();
        assert!(rec.rolled_back);
        assert_eq!(read_installed_version(&dir, "0.0.0"), "1.4.0");
    }

    #[test]
    fn policy_gates_block_manual_old_source_newer_contract_and_not_newer() {
        let dir = temp_dir("rs_up_pol");
        let _guard = DirGuard(dir.clone());
        let plat = current_platform();
        fs::write(dir.join("VERSION"), "1.3.0\n").unwrap();

        let man_zip = build_test_release_zip("1.4.0", plat, "manual_required", "1.2.0", 2, vec![]);
        let man_v = verify_release_archive(
            &man_zip,
            &VerifyOptions {
                expected_version: "1.4.0".into(),
                expected_platform: Some(plat.into()),
            },
        )
        .unwrap();
        assert_eq!(
            install_release(&dir, &man_v, None, |_| {})
                .unwrap_err()
                .code,
            "manual_update_required"
        );

        let old_src_zip = build_test_release_zip("1.4.0", plat, "program_only", "9.0.0", 2, vec![]);
        let old_src_v = verify_release_archive(
            &old_src_zip,
            &VerifyOptions {
                expected_version: "1.4.0".into(),
                expected_platform: Some(plat.into()),
            },
        )
        .unwrap();
        assert_eq!(
            install_release(&dir, &old_src_v, None, |_| {})
                .unwrap_err()
                .code,
            "source_version_too_old"
        );

        let newer_c_zip =
            build_test_release_zip("1.4.0", plat, "program_only", "1.2.0", 99, vec![]);
        assert_eq!(
            verify_release_archive(
                &newer_c_zip,
                &VerifyOptions {
                    expected_version: "1.4.0".into(),
                    expected_platform: Some(plat.into()),
                },
            )
            .unwrap_err()
            .code,
            "updater_contract_newer"
        );

        let same_zip = build_test_release_zip("1.3.0", plat, "program_only", "1.2.0", 2, vec![]);
        let same_v = verify_release_archive(
            &same_zip,
            &VerifyOptions {
                expected_version: "1.3.0".into(),
                expected_platform: Some(plat.into()),
            },
        )
        .unwrap();
        assert_eq!(
            install_release(&dir, &same_v, None, |_| {})
                .unwrap_err()
                .code,
            "not_newer"
        );
    }

    #[tokio::test]
    async fn update_to_latest_against_local_mock_github() {
        let plat = current_platform();
        let asset_name = expected_asset_name("1.4.0", plat);
        let zip = build_test_release_zip("1.4.0", plat, "program_only", "1.2.0", 2, vec![]);
        let zip_sha = sha256_hex(&zip);

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let zip_c = zip.clone();
        let asset_name_c = asset_name.clone();
        let srv_handle = tokio::spawn(async move {
            loop {
                let Ok((mut sock, _)) = listener.accept().await else {
                    break;
                };
                let zip_inner = zip_c.clone();
                let asset_inner = asset_name_c.clone();
                let sha_inner = zip_sha.clone();
                tokio::spawn(async move {
                    let mut buf = [0u8; 4096];
                    let n = sock.read(&mut buf).await.unwrap_or(0);
                    let req = String::from_utf8_lossy(&buf[..n]);
                    if req.starts_with("GET /repos/") {
                        let body = serde_json::to_vec(&json!({
                            "tag_name": "v1.4.0",
                            "draft": false,
                            "prerelease": false,
                            "html_url": "https://github.com/rusinus12-droid/RisuMote/releases/tag/v1.4.0",
                            "body": "Release 1.4.0",
                            "assets": [{
                                "name": asset_inner,
                                "browser_download_url": format!("http://{addr}/download.zip"),
                                "size": zip_inner.len(),
                                "digest": format!("sha256:{sha_inner}"),
                            }]
                        }))
                        .unwrap();
                        let hdr = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            body.len()
                        );
                        let _ = sock.write_all(hdr.as_bytes()).await;
                        let _ = sock.write_all(&body).await;
                    } else if req.starts_with("GET /download.zip") {
                        let hdr = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            zip_inner.len()
                        );
                        let _ = sock.write_all(hdr.as_bytes()).await;
                        let _ = sock.write_all(&zip_inner).await;
                    }
                });
            }
        });

        let dir = temp_dir("rs_up_gh");
        let _guard = DirGuard(dir.clone());
        fs::write(dir.join("VERSION"), "1.3.0\n").unwrap();
        fs::write(
            dir.join(binary_name_for_platform(plat)),
            fake_binary_for(plat, "1.3.0"),
        )
        .unwrap();

        let api_base = format!("http://{addr}");
        let mut phases = Vec::new();
        let res = update_to_latest(
            &dir,
            "1.3.0",
            Some(plat),
            Some(&api_base),
            |p, _| phases.push(p.to_string()),
            |_| {},
        )
        .await
        .unwrap();
        assert!(res.updated);
        assert_eq!(
            phases,
            vec!["checking", "downloading", "verifying", "installing"]
        );
        assert_eq!(read_installed_version(&dir, "0.0.0"), "1.4.0");
        assert!(commit_installed(&dir, "1.4.0").unwrap());

        srv_handle.abort();
    }
}
