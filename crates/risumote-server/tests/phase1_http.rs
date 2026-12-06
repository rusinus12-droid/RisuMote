use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use reqwest::Client;
use risumote_server::{build_router, AppState, ServerOptions};
use serde_json::{json, Value};

async fn spawn_test_server(token: &str) -> (String, Arc<AppState>, tokio::task::JoinHandle<()>) {
    let state = AppState::new(ServerOptions {
        root_dir: PathBuf::from("."),
        port: 8787,
        token: token.to_string(),
        persist_disabled: true,
        config_override: None,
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

#[tokio::test]
async fn auth_query_rejection_and_rate_limit_429() {
    let (base, _state, handle) = spawn_test_server("secret-test-token").await;
    let client = Client::new();

    let r1 = client
        .get(format!("{base}/api/state"))
        .send()
        .await
        .unwrap();
    assert_eq!(r1.status(), 401);

    let r2 = client
        .get(format!("{base}/api/state?token=secret-test-token"))
        .send()
        .await
        .unwrap();
    assert_eq!(r2.status(), 401);

    let r_ok = client
        .get(format!("{base}/api/state"))
        .header("X-RisuMote-Token", "secret-test-token")
        .send()
        .await
        .unwrap();
    assert_eq!(r_ok.status(), 200);

    let r_legacy = client
        .get(format!("{base}/api/state"))
        .header("X-RisuStand-Token", "secret-test-token")
        .send()
        .await
        .unwrap();
    assert_eq!(r_legacy.status(), 200);
    let set_cookie = r_ok
        .headers()
        .get("set-cookie")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    assert!(set_cookie.contains("rs_asset_sid="));

    let r_bearer = client
        .get(format!("{base}/api/state"))
        .header("Authorization", "Bearer secret-test-token")
        .send()
        .await
        .unwrap();
    assert_eq!(r_bearer.status(), 200);

    // 15 bad attempts -> 15th returns 429 with Retry-After: 60
    for i in 1..15 {
        let r = client
            .get(format!("{base}/api/state"))
            .header("X-RisuMote-Token", "wrong-token")
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 401, "attempt {i}");
    }
    let r15 = client
        .get(format!("{base}/api/state"))
        .header("X-RisuMote-Token", "wrong-token")
        .send()
        .await
        .unwrap();
    assert_eq!(r15.status(), 429);
    assert_eq!(
        r15.headers()
            .get("retry-after")
            .and_then(|v| v.to_str().ok()),
        Some("60")
    );

    handle.abort();
}

#[tokio::test]
async fn cors_options_and_untrusted_origin() {
    let (base, _state, handle) = spawn_test_server("tok-cors-1234").await;
    let client = Client::new();

    let r_trusted = client
        .request(reqwest::Method::OPTIONS, format!("{base}/api/state"))
        .header("Origin", "http://localhost:3000")
        .send()
        .await
        .unwrap();
    assert_eq!(r_trusted.status(), 204);
    assert_eq!(
        r_trusted
            .headers()
            .get("access-control-allow-origin")
            .and_then(|v| v.to_str().ok()),
        Some("http://localhost:3000")
    );

    let r_untrusted = client
        .request(reqwest::Method::OPTIONS, format!("{base}/api/state"))
        .header("Origin", "https://evil.example")
        .send()
        .await
        .unwrap();
    assert_eq!(r_untrusted.status(), 204);
    assert!(r_untrusted
        .headers()
        .get("access-control-allow-origin")
        .is_none());

    handle.abort();
}

#[tokio::test]
async fn poll_state_delta_lore_strip_assets_and_commands() {
    let (base, _state, handle) = spawn_test_server("tok-poll-1234").await;
    let client = Client::new();

    // Minimal 1x1 PNG data URI
    let data_uri = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=";
    let poll_resp = client
        .post(format!("{base}/api/pc/poll"))
        .header("X-RisuMote-Token", "tok-poll-1234")
        .json(&json!({
            "bridgeVersion": "1.3.0",
            "pluginVersion": "1.3.0",
            "generating": false,
            "supportsBatchCommands": true,
            "catalog": {
                "pcActiveCharIndex": 0,
                "pcActiveChatIndex": 0,
                "characters": [{ "index": 0, "chaId": "c0", "name": "Alice" }],
                "modules": [],
                "personas": []
            },
            "snapshot": {
                "charName": "Alice",
                "charIndex": 0,
                "chatIndex": 0,
                "chatName": "Room 1",
                "isPcActive": true,
                "assetMap": { "hero": data_uri },
                "messages": [{ "index": 0, "role": "char", "text": "Hi", "images": ["[[RSASSET:hero]]"] }],
                "charContext": {
                    "name": "Alice",
                    "loreEntries": [{ "key": "secret", "content": "hidden from /api/state" }]
                }
            }
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(poll_resp.status(), 200);
    let poll_json: Value = poll_resp.json().await.unwrap();
    assert_eq!(poll_json["ok"], true);
    assert_eq!(poll_json["needFullSync"], false);

    // /api/state returns catalog & snapshot without loreEntries, plus asset cookie
    let st_resp = client
        .get(format!("{base}/api/state"))
        .header("X-RisuMote-Token", "tok-poll-1234")
        .send()
        .await
        .unwrap();
    assert_eq!(st_resp.status(), 200);
    let set_cookies: Vec<String> = st_resp
        .headers()
        .get_all("set-cookie")
        .iter()
        .filter_map(|v| v.to_str().ok())
        .map(str::to_string)
        .collect();
    assert!(
        set_cookies
            .iter()
            .any(|c| c.contains("rs_asset_sid=") && c.contains("Path=/api;")),
        "expected Path=/api rs_asset_sid Set-Cookie, got {set_cookies:?}"
    );
    assert!(
        set_cookies.iter().any(|c| c.contains("rs_asset_sid=;")
            && c.contains("Path=/api/asset")
            && c.contains("Max-Age=0")),
        "expected legacy Path=/api/asset expiration Set-Cookie, got {set_cookies:?}"
    );
    let set_cookie = set_cookies.first().cloned().unwrap();
    let cookie_pair = set_cookie.split(';').next().unwrap().to_string();

    let st_json: Value = st_resp.json().await.unwrap();
    let cv = st_json["catalogVersion"].as_u64().unwrap();
    let sv = st_json["snapshotVersion"].as_u64().unwrap();
    assert!(st_json["snapshot"]["charContext"]
        .get("loreEntries")
        .is_none());
    let asset_url = st_json["snapshot"]["assetMap"]["hero"].as_str().unwrap();
    assert!(asset_url.starts_with("/api/asset/"));
    assert_eq!(st_json["snapshot"]["messages"][0]["images"][0], asset_url);

    // Fetch externalized asset using rs_asset_sid cookie
    let asset_resp = client
        .get(format!("{base}{asset_url}"))
        .header("Cookie", &cookie_pair)
        .send()
        .await
        .unwrap();
    assert_eq!(asset_resp.status(), 200);
    assert_eq!(
        asset_resp
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok()),
        Some("image/png")
    );

    // Fetch externalized asset when a stale legacy cookie appears first in Cookie header
    let asset_shadow_resp = client
        .get(format!("{base}{asset_url}"))
        .header(
            "Cookie",
            format!("rs_asset_sid=stale_old_token; {cookie_pair}"),
        )
        .send()
        .await
        .unwrap();
    assert_eq!(asset_shadow_resp.status(), 200);
    assert_eq!(
        asset_shadow_resp
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok()),
        Some("image/png")
    );

    // Delta suppression with cv & sv
    let st_delta: Value = client
        .get(format!("{base}/api/state?cv={cv}&sv={sv}"))
        .header("X-RisuMote-Token", "tok-poll-1234")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(st_delta.get("catalog").is_none());
    assert!(st_delta.get("snapshot").is_none());

    // Queue two commands via /api/command and inspect single vs batch poll delivery
    for kind in ["toggle_module", "sync_all"] {
        let cmd_r = client
            .post(format!("{base}/api/command"))
            .header("X-RisuMote-Token", "tok-poll-1234")
            .json(&json!({ "type": kind, "payload": { "x": 1 } }))
            .send()
            .await
            .unwrap();
        assert_eq!(cmd_r.status(), 200);
    }

    // Single command poll gets only the first command
    let p_single: Value = client
        .post(format!("{base}/api/pc/poll"))
        .header("X-RisuMote-Token", "tok-poll-1234")
        .json(&json!({}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(p_single["command"]["type"], "toggle_module");

    // Batch command poll gets remaining command(s)
    let p_batch: Value = client
        .post(format!("{base}/api/pc/poll"))
        .header("X-RisuMote-Token", "tok-poll-1234")
        .json(&json!({ "supportsBatchCommands": true }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(p_batch["commands"].as_array().unwrap().len(), 1);
    assert_eq!(p_batch["commands"][0]["type"], "sync_all");

    handle.abort();
}

#[tokio::test]
async fn rpc_wait_and_result_roundtrip() {
    let (base, state, handle) = spawn_test_server("tok-rpc-1234").await;
    let client = Client::new();

    // Register RPC client as active via initial rpc-wait timeout or poll
    client
        .post(format!("{base}/api/pc/poll"))
        .header("X-RisuMote-Token", "tok-rpc-1234")
        .json(&json!({}))
        .send()
        .await
        .unwrap();
    state.rpc.mark_client_active();

    let base_wait = base.clone();
    let client_wait = client.clone();
    let waiter_task = tokio::spawn(async move {
        let wait_res: Value = client_wait
            .post(format!("{base_wait}/api/pc/rpc-wait"))
            .header("X-RisuMote-Token", "tok-rpc-1234")
            .json(&json!({ "timeoutMs": 3000 }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let calls = wait_res["calls"].as_array().unwrap();
        assert_eq!(calls.len(), 1);
        let call_id = calls[0]["id"].as_str().unwrap().to_string();
        assert_eq!(calls[0]["op"], "db.ping");

        let res_post = client_wait
            .post(format!("{base_wait}/api/pc/rpc-result"))
            .header("X-RisuMote-Token", "tok-rpc-1234")
            .json(&json!({
                "results": [{ "id": call_id, "ok": true, "value": { "pong": 42 } }]
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(res_post.status(), 200);
    });

    // Give waiter a moment to park inside /api/pc/rpc-wait
    tokio::time::sleep(Duration::from_millis(80)).await;
    let (pc_conn, pc_seen) = {
        let rt = state.runtime.read().await;
        (rt.pc_connected, rt.pc_last_seen)
    };
    let val = state
        .rpc
        .invoke(
            pc_conn,
            pc_seen,
            "db.ping",
            vec![json!(123)],
            Duration::from_secs(3),
        )
        .await
        .unwrap();
    assert_eq!(val["pong"], 42);
    waiter_task.await.unwrap();

    handle.abort();
}

#[tokio::test]
async fn sse_activity_stream_and_web_index() {
    let (base, _state, handle) = spawn_test_server("tok-sse-1234").await;
    let client = Client::new();

    let html_resp = client.get(format!("{base}/")).send().await.unwrap();
    assert_eq!(html_resp.status(), 200);
    let html = html_resp.text().await.unwrap();
    let expected_title = format!("<title>RisuMote v{}</title>", env!("CARGO_PKG_VERSION"));
    assert!(html.contains(&expected_title));

    let mut sse_resp = client
        .get(format!("{base}/api/activity/stream"))
        .header("X-RisuMote-Token", "tok-sse-1234")
        .send()
        .await
        .unwrap();
    assert_eq!(sse_resp.status(), 200);
    let ct = sse_resp
        .headers()
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    assert!(ct.starts_with("text/event-stream"));

    let first_chunk = tokio::time::timeout(Duration::from_secs(2), sse_resp.chunk())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    let text = String::from_utf8_lossy(&first_chunk);
    assert!(text.contains("data:") && text.contains("\"seq\""));

    handle.abort();
}
