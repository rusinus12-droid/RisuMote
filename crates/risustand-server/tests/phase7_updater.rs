use std::collections::BTreeMap;
use std::fs;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::time::Duration;

use axum::body::Body;
use axum::extract::State;
use axum::http::{header, StatusCode};
use axum::response::IntoResponse;
use axum::routing::get;
use axum::Router;
use reqwest::Client;
use risustand_core::config::RelayConfig;
use risustand_server::{build_router, AppState, ServerOptions};
use risustand_updater::{
    binary_name_for_platform, current_platform, expected_asset_name, is_executable_rel,
    read_installed_version, read_journal, rollback, sha256_hex, write_zip, ZipWriteEntry,
    MANIFEST_SCHEMA_V2, REPOSITORY_SLUG, UPDATER_CONTRACT,
};
use serde_json::{json, Map, Value};
use tokio::sync::Mutex;

static ENV_LOCK: Mutex<()> = Mutex::const_new(());

fn temp_test_dir(prefix: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let d = std::env::temp_dir().join(format!("{prefix}_{}_{}", std::process::id(), nanos));
    fs::create_dir_all(&d).unwrap();
    d
}

struct DirCleanup(PathBuf);
impl Drop for DirCleanup {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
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

fn build_release_zip(version: &str, plat: &str) -> Vec<u8> {
    let bin_name = binary_name_for_platform(plat);
    let prefix = format!("RisuStand-{version}/");
    let mut payload: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    payload.insert(bin_name.to_string(), fake_binary_for(plat, version));
    payload.insert(
        "risustand.js".to_string(),
        format!("//@name risustand\n//@version {version}\n").into_bytes(),
    );
    payload.insert("VERSION".to_string(), format!("{version}\n").into_bytes());
    payload.insert(
        "release-policy.json".to_string(),
        serde_json::to_vec_pretty(&json!({
            "schema": "risustand.release-policy.v1",
            "version": version,
            "channel": "stable",
            "updatePolicy": "program_only",
            "minimumSourceVersion": "1.2.0",
        }))
        .unwrap(),
    );
    payload.insert("LICENSE".to_string(), b"PolyForm\n".to_vec());
    payload.insert(
        "README.md".to_string(),
        format!("# RisuStand v{version}\n").into_bytes(),
    );
    payload.insert(
        "01-start-risustand-remote.bat".to_string(),
        b"@echo new-launcher\r\n".to_vec(),
    );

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
        "updatePolicy": "program_only",
        "minimumSourceVersion": "1.2.0",
        "updaterContract": UPDATER_CONTRACT,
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

async fn spawn_relay(
    root_dir: &Path,
    token: &str,
) -> (String, Arc<AppState>, tokio::task::JoinHandle<()>) {
    let state = AppState::new(ServerOptions {
        root_dir: root_dir.to_path_buf(),
        port: 8787,
        token: token.to_string(),
        persist_disabled: false,
        config_override: Some(RelayConfig::default()),
    });
    let app = build_router(state.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let handle = tokio::spawn(async move {
        axum::serve(
            listener,
            app.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .await
        .unwrap();
    });
    (format!("http://{addr}"), state, handle)
}

fn next_patch_version(ver: &str) -> String {
    let mut parts = ver.split('.').map(|p| p.parse::<u64>().unwrap_or(0));
    let major = parts.next().unwrap_or(1);
    let minor = parts.next().unwrap_or(0);
    let patch = parts.next().unwrap_or(0);
    format!("{major}.{minor}.{}", patch + 1)
}

#[tokio::test]
async fn http_update_status_check_apply_and_rollback_journal() {
    let _env_guard = ENV_LOCK.lock().await;
    let dir = temp_test_dir("rs_p7_http");
    let _cleanup = DirCleanup(dir.clone());
    let plat = current_platform();
    let bin_name = binary_name_for_platform(plat);
    let cur_ver = env!("CARGO_PKG_VERSION");
    let next_ver = next_patch_version(cur_ver);

    fs::write(dir.join("VERSION"), format!("{cur_ver}\n")).unwrap();
    fs::write(dir.join(bin_name), fake_binary_for(plat, cur_ver)).unwrap();
    fs::write(dir.join("01-start-risustand-remote.bat"), "@echo old\r\n").unwrap();
    fs::write(dir.join(".risustand-token"), "tok-keep-secret\n").unwrap();
    fs::write(dir.join(".risustand-config.json"), r#"{"keep":true}"#).unwrap();

    let zip = build_release_zip(&next_ver, plat);
    let zip_sha = sha256_hex(&zip);
    let asset_name = expected_asset_name(&next_ver, plat);

    #[derive(Clone)]
    struct MockGh {
        version: String,
        asset_name: String,
        zip: Vec<u8>,
        sha: String,
        self_base: Arc<std::sync::Mutex<String>>,
    }

    let mock_gh = MockGh {
        version: next_ver.clone(),
        asset_name,
        zip,
        sha: zip_sha,
        self_base: Arc::new(std::sync::Mutex::new(String::new())),
    };

    async fn gh_latest(State(st): State<MockGh>) -> axum::Json<Value> {
        let base = st.self_base.lock().unwrap().clone();
        axum::Json(json!({
            "tag_name": format!("v{}", st.version),
            "draft": false,
            "prerelease": false,
            "html_url": format!("https://github.com/rusinus12-droid/RisuStand/releases/tag/v{}", st.version),
            "published_at": "2026-12-02T00:00:00Z",
            "body": format!("v{} notes", st.version),
            "assets": [{
                "name": st.asset_name,
                "browser_download_url": format!("{base}/download.zip"),
                "size": st.zip.len(),
                "digest": format!("sha256:{}", st.sha),
            }]
        }))
    }

    async fn gh_download(State(st): State<MockGh>) -> impl IntoResponse {
        (
            StatusCode::OK,
            [(header::CONTENT_TYPE, "application/octet-stream")],
            Body::from(st.zip),
        )
    }

    let gh_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let gh_addr = gh_listener.local_addr().unwrap();
    let gh_base = format!("http://{gh_addr}");
    *mock_gh.self_base.lock().unwrap() = gh_base.clone();
    let gh_app = Router::new()
        .route(
            "/repos/rusinus12-droid/RisuStand/releases/latest",
            get(gh_latest),
        )
        .route("/download.zip", get(gh_download))
        .with_state(mock_gh);
    let h_gh = tokio::spawn(async move {
        axum::serve(gh_listener, gh_app).await.unwrap();
    });

    std::env::set_var("RISUSTAND_UPDATE_API_BASE", &gh_base);

    let token = "tok-p7-http";
    let (base, state, h_srv) = spawn_relay(&dir, token).await;
    let mut restart_rx = state.install_restart_channel();
    let cli = Client::new();

    // Unauthorized access blocked
    assert_eq!(
        cli.get(format!("{base}/api/update/status"))
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::UNAUTHORIZED
    );

    let st0: Value = cli
        .get(format!("{base}/api/update/status"))
        .header("x-risustand-token", token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(st0["available"], true);
    assert_eq!(st0["relayVersion"], cur_ver);
    assert_eq!(st0["phase"], "idle");

    let chk: Value = cli
        .post(format!("{base}/api/update/check"))
        .header("x-risustand-token", token)
        .json(&json!({}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(chk["latest"]["version"], next_ver);
    assert_eq!(chk["latest"]["updateAvailable"], true);
    assert_eq!(chk["latest"]["hasAsset"], true);

    let app_res = cli
        .post(format!("{base}/api/update/apply"))
        .header("x-risustand-token", token)
        .json(&json!({}))
        .send()
        .await
        .unwrap();
    assert_eq!(app_res.status(), StatusCode::ACCEPTED);

    let guard_flag = tokio::time::timeout(Duration::from_secs(10), &mut restart_rx)
        .await
        .expect("timed out waiting for restart trigger")
        .expect("restart channel closed");
    assert!(guard_flag);

    assert_eq!(read_installed_version(&dir, "0.0.0"), next_ver);
    assert_eq!(
        fs::read_to_string(dir.join(".risustand-token")).unwrap(),
        "tok-keep-secret\n"
    );
    assert!(dir.join("01-start-risustand-remote.bat.new").exists());
    assert_eq!(read_journal(&dir).unwrap().state, "installed");

    // Simulate rollback reporting in GET /api/update/status
    let rb = rollback(&dir, |_| {}).unwrap();
    assert!(rb.rolled_back);
    let st_rb: Value = cli
        .get(format!("{base}/api/update/status"))
        .header("x-risustand-token", token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(st_rb["lastRollback"]["failedVersion"], next_ver);
    assert_eq!(st_rb["lastRollback"]["restoredVersion"], cur_ver);

    std::env::remove_var("RISUSTAND_UPDATE_API_BASE");
    state.plugins.dispose().await;
    h_srv.abort();
    h_gh.abort();
}

#[test]
fn cli_binary_admin_and_offline_release_zip_and_recover() {
    let bin = env!("CARGO_BIN_EXE_risustand");
    let dir = temp_test_dir("rs_p7_cli");
    let _cleanup = DirCleanup(dir.clone());
    let plat = current_platform();
    let bin_name = binary_name_for_platform(plat);

    // --version
    let ver_out = Command::new(bin).arg("--version").output().unwrap();
    assert!(ver_out.status.success());
    assert!(String::from_utf8_lossy(&ver_out.stdout).contains(env!("CARGO_PKG_VERSION")));

    // admin port set / get / --reset
    assert!(Command::new(bin)
        .args(["admin", "port", "--set", "9123", "--root"])
        .arg(&dir)
        .status()
        .unwrap()
        .success());
    let get_p = Command::new(bin)
        .args(["admin", "port", "get", "--root"])
        .arg(&dir)
        .output()
        .unwrap();
    assert_eq!(String::from_utf8_lossy(&get_p.stdout).trim(), "9123");

    assert!(Command::new(bin)
        .args(["admin", "port", "--reset", "--root"])
        .arg(&dir)
        .status()
        .unwrap()
        .success());
    let get_p2 = Command::new(bin)
        .args(["admin", "port", "get", "--root"])
        .arg(&dir)
        .output()
        .unwrap();
    assert_eq!(String::from_utf8_lossy(&get_p2.stdout).trim(), "8787");

    // admin token --set / show / --revoke
    assert!(Command::new(bin)
        .args(["admin", "token", "--set", "custom-p7-tok-1234", "--root"])
        .arg(&dir)
        .status()
        .unwrap()
        .success());
    let show_t = Command::new(bin)
        .args(["admin", "token", "show", "--root"])
        .arg(&dir)
        .output()
        .unwrap();
    assert_eq!(
        String::from_utf8_lossy(&show_t.stdout).trim(),
        "cust...1234"
    );
    assert!(Command::new(bin)
        .args(["admin", "token", "--revoke", "--root"])
        .arg(&dir)
        .status()
        .unwrap()
        .success());
    assert!(!dir.join(".risustand-token").exists());

    // Offline update --release-zip & --recover
    fs::write(dir.join("VERSION"), "1.3.0\n").unwrap();
    fs::write(dir.join(bin_name), fake_binary_for(plat, "1.3.0")).unwrap();
    let zip = build_release_zip("1.4.0", plat);
    let zip_sha = sha256_hex(&zip);
    let zip_path = dir.join(expected_asset_name("1.4.0", plat));
    fs::write(&zip_path, &zip).unwrap();

    let up_out = Command::new(bin)
        .args(["update", "--release-zip"])
        .arg(&zip_path)
        .args(["--expected-sha256", &zip_sha, "--root"])
        .arg(&dir)
        .output()
        .unwrap();
    assert!(
        up_out.status.success(),
        "update cli failed: {}",
        String::from_utf8_lossy(&up_out.stderr)
    );
    assert_eq!(read_installed_version(&dir, "0.0.0"), "1.4.0");

    // Mark as "installing" (interrupted) and test update --recover
    let mut j = read_journal(&dir).unwrap();
    j.state = "installing".to_string();
    fs::write(
        dir.join(".update/journal.json"),
        serde_json::to_vec_pretty(&j).unwrap(),
    )
    .unwrap();
    let rec_out = Command::new(bin)
        .args(["update", "--recover", "--root"])
        .arg(&dir)
        .output()
        .unwrap();
    assert!(rec_out.status.success());
    assert_eq!(read_installed_version(&dir, "0.0.0"), "1.3.0");
}
