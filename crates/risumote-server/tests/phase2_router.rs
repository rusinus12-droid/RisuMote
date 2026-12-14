use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use axum::body::Body;
use axum::extract::State;
use axum::http::{header, HeaderMap, HeaderValue, Request as HttpRequest, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::Router;
use reqwest::Client;
use risumote_core::config::{ModelProfile, RelayConfig, TranslatorConfig};
use risumote_server::{build_router, AppState, ServerOptions};
use serde_json::{json, Value};
use tower::ServiceExt;

async fn spawn_relay_with_config(
    token: &str,
    cfg: RelayConfig,
) -> (String, Arc<AppState>, tokio::task::JoinHandle<()>) {
    let state = AppState::new(ServerOptions {
        root_dir: PathBuf::from("."),
        port: 8787,
        token: token.to_string(),
        persist_disabled: true,
        config_override: Some(cfg),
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

#[derive(Default)]
struct MockUpstreamState {
    captured: Mutex<Vec<(String, Value, Option<String>)>>,
    tr_calls: Mutex<usize>,
}

async fn spawn_mock_upstream() -> (String, Arc<MockUpstreamState>, tokio::task::JoinHandle<()>) {
    let mstate = Arc::new(MockUpstreamState::default());

    async fn handle_openai(
        State(ms): State<Arc<MockUpstreamState>>,
        headers: HeaderMap,
        body: bytes::Bytes,
    ) -> Response {
        let v: Value = serde_json::from_slice(&body).unwrap_or(json!({}));
        let auth = headers
            .get("authorization")
            .and_then(|x| x.to_str().ok())
            .map(str::to_string);
        let stream = v.get("stream").and_then(|x| x.as_bool()).unwrap_or(false);
        ms.captured
            .lock()
            .unwrap()
            .push(("openai".to_string(), v.clone(), auth));

        if stream {
            let sse = "data: {\"id\":\"c1\",\"model\":\"gpt-mock\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"Hello \"}}]}\n\ndata: {\"id\":\"c1\",\"model\":\"gpt-mock\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"World\"}}],\"usage\":{\"prompt_tokens\":10,\"completion_tokens\":2,\"total_tokens\":12}}\n\ndata: [DONE]\n\n";
            let mut h = HeaderMap::new();
            h.insert(
                header::CONTENT_TYPE,
                HeaderValue::from_static("text/event-stream; charset=utf-8"),
            );
            return (StatusCode::OK, h, sse).into_response();
        }
        let calls = {
            let mut c = ms.tr_calls.lock().unwrap();
            *c += 1;
            *c
        };
        let content = if v["messages"][1]["content"]
            .as_str()
            .unwrap_or("")
            .contains("⟦1⟧")
        {
            "⟦1⟧ 안녕\n⟦2⟧ 세계"
        } else if v["messages"][0]["content"]
            .as_str()
            .unwrap_or("")
            .contains("Translate")
        {
            "번역결과"
        } else {
            "OpenAI reply"
        };
        axum::Json(json!({
            "id": format!("mock-{calls}"),
            "model": v["model"].as_str().unwrap_or("gpt-mock"),
            "choices": [{ "message": { "role": "assistant", "content": content } }],
            "usage": { "prompt_tokens": 12, "completion_tokens": 4, "total_tokens": 16 }
        }))
        .into_response()
    }

    async fn handle_anthropic(
        State(ms): State<Arc<MockUpstreamState>>,
        headers: HeaderMap,
        body: bytes::Bytes,
    ) -> Response {
        let v: Value = serde_json::from_slice(&body).unwrap_or(json!({}));
        let xk = headers
            .get("x-api-key")
            .and_then(|x| x.to_str().ok())
            .map(str::to_string);
        ms.captured
            .lock()
            .unwrap()
            .push(("anthropic".to_string(), v, xk));
        axum::Json(json!({
            "model": "claude-mock",
            "content": [{ "type": "text", "text": "Claude reply" }],
            "usage": {
                "input_tokens": 20,
                "cache_read_input_tokens": 80,
                "cache_creation_input_tokens": 0,
                "output_tokens": 5
            }
        }))
        .into_response()
    }

    async fn handle_gemini(
        State(ms): State<Arc<MockUpstreamState>>,
        headers: HeaderMap,
        body: bytes::Bytes,
    ) -> Response {
        let v: Value = serde_json::from_slice(&body).unwrap_or(json!({}));
        let gk = headers
            .get("x-goog-api-key")
            .and_then(|x| x.to_str().ok())
            .map(str::to_string);
        ms.captured
            .lock()
            .unwrap()
            .push(("gemini".to_string(), v, gk));
        axum::Json(json!({
            "candidates": [{ "content": { "parts": [{ "text": "Gemini reply" }] } }],
            "usageMetadata": {
                "promptTokenCount": 30,
                "candidatesTokenCount": 6,
                "cachedContentTokenCount": 10,
                "totalTokenCount": 36
            }
        }))
        .into_response()
    }

    async fn handle_models() -> Response {
        axum::Json(json!({
            "data": [{ "id": "mock-model-a", "name": "Mock Model A" }]
        }))
        .into_response()
    }

    let app = Router::new()
        .route("/v1/chat/completions", post(handle_openai))
        .route("/v1/models", get(handle_models))
        .route("/v1/messages", post(handle_anthropic))
        .route("/v1beta/models/{m}", post(handle_gemini))
        .with_state(mstate.clone());

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let handle = tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    (format!("http://{addr}"), mstate, handle)
}

#[tokio::test]
async fn proxy_auth_loopback_origin_and_remote_401_429() {
    let cfg = RelayConfig {
        active_profile_id: "p-test".into(),
        profiles: vec![ModelProfile {
            id: "p-test".into(),
            name: "Test".into(),
            provider_type: "openai_compat".into(),
            base_url: "http://127.0.0.1:1/v1/chat/completions".into(),
            api_key: "up-key".into(),
            model: "gpt-test".into(),
            ..Default::default()
        }],
        ..Default::default()
    };

    let (base, state, handle) = spawn_relay_with_config("proxy-secret", cfg).await;
    let client = Client::new();

    // 1) Loopback GET /v1/models without token is allowed
    let r_loop = client
        .get(format!("{base}/v1/models"))
        .send()
        .await
        .unwrap();
    assert_eq!(r_loop.status(), 200);
    let m_json: Value = r_loop.json().await.unwrap();
    assert_eq!(m_json["data"][0]["id"], "risumote-router");
    assert_eq!(m_json["data"][1]["id"], "gpt-test");

    // 2) Loopback with untrusted Origin -> 403
    let r_403 = client
        .get(format!("{base}/v1/models"))
        .header("Origin", "https://evil.example")
        .send()
        .await
        .unwrap();
    assert_eq!(r_403.status(), 403);

    // 3) Non-loopback (no ConnectInfo -> peer ip "unknown") requires Bearer token
    let app = build_router(state.clone());
    let r_401 = app
        .clone()
        .oneshot(
            HttpRequest::builder()
                .uri("/v1/models")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(r_401.status(), 401);

    let r_ok = app
        .clone()
        .oneshot(
            HttpRequest::builder()
                .uri("/v1/models")
                .header("Authorization", "Bearer proxy-secret")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(r_ok.status(), 200);

    for _ in 0..15 {
        let r = app
            .clone()
            .oneshot(
                HttpRequest::builder()
                    .uri("/v1/models")
                    .header("Authorization", "Bearer wrong")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(r.status(), 401);
    }
    let r_429 = app
        .oneshot(
            HttpRequest::builder()
                .uri("/v1/models")
                .header("Authorization", "Bearer wrong")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(r_429.status(), 429);

    handle.abort();
}

#[tokio::test]
async fn router_providers_openai_anthropic_gemini_logs_and_translation() {
    let (up_base, ms, up_handle) = spawn_mock_upstream().await;
    let cfg = RelayConfig {
        active_profile_id: "p-oai".into(),
        profiles: vec![
            ModelProfile {
                id: "p-oai".into(),
                name: "Mock OpenAI".into(),
                provider_type: "openai_compat".into(),
                base_url: format!("{up_base}/v1/chat/completions"),
                api_key: "sk-oai-secret".into(),
                model: "gpt-override".into(),
                temperature: json!("0.35"),
                max_tokens: json!("512"),
                override_mode: "append".into(),
                system_override: "Extra rule".into(),
                ..Default::default()
            },
            ModelProfile {
                id: "p-ant".into(),
                name: "Mock Anthropic".into(),
                provider_type: "anthropic".into(),
                base_url: format!("{up_base}/v1/messages"),
                api_key: "ant-secret-key".into(),
                model: "claude-sonnet".into(),
                ..Default::default()
            },
            ModelProfile {
                id: "p-gem".into(),
                name: "Mock Gemini".into(),
                provider_type: "gemini".into(),
                base_url: format!("{up_base}/v1beta"),
                api_key: "gem-secret-key".into(),
                model: "gemini-2.5-pro".into(),
                ..Default::default()
            },
        ],
        translator: TranslatorConfig {
            profile_id: "p-oai".into(),
            ..Default::default()
        },
        ..Default::default()
    };

    let (base, _state, handle) = spawn_relay_with_config("tok-phase2", cfg).await;
    let client = Client::new();

    // 1) OpenAI non-stream
    let r_oai: Value = client
        .post(format!("{base}/v1/chat/completions"))
        .json(&json!({
            "model": "risumote-router",
            "messages": [
                { "role": "system", "content": "Base" },
                { "role": "user", "content": "Hi" }
            ]
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(r_oai["choices"][0]["message"]["content"], "OpenAI reply");
    {
        let cap = ms.captured.lock().unwrap();
        assert_eq!(cap[0].1["model"], "gpt-override");
        assert_eq!(cap[0].1["temperature"], 0.35);
        assert_eq!(cap[0].1["max_tokens"], 512);
        assert_eq!(cap[0].1["messages"][0]["content"], "Base\n\nExtra rule");
        assert_eq!(cap[0].2.as_deref(), Some("Bearer sk-oai-secret"));
    }

    // 2) OpenAI streaming passthrough
    let r_stream = client
        .post(format!("{base}/v1/chat/completions"))
        .json(&json!({
            "model": "risumote-router",
            "stream": true,
            "messages": [{ "role": "user", "content": "Stream?" }]
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(r_stream.status(), 200);
    let sse_text = r_stream.text().await.unwrap();
    assert!(sse_text.contains("Hello ") && sse_text.contains("[DONE]"));

    // 3) Switch active profile to Anthropic via /api/router/config (keeping existing key when empty)
    let cfg_update: Value = client
        .post(format!("{base}/api/router/config"))
        .header("X-RisuMote-Token", "tok-phase2")
        .json(&json!({
            "activeProfileId": "p-ant",
            "profiles": [
                {
                    "id": "p-oai",
                    "name": "Mock OpenAI",
                    "providerType": "openai_compat",
                    "baseUrl": format!("{up_base}/v1/chat/completions"),
                    "apiKey": "",
                    "model": "gpt-override"
                },
                {
                    "id": "p-ant",
                    "name": "Mock Anthropic",
                    "providerType": "anthropic",
                    "baseUrl": format!("{up_base}/v1/messages"),
                    "apiKey": "",
                    "model": "claude-sonnet"
                },
                {
                    "id": "p-gem",
                    "name": "Mock Gemini",
                    "providerType": "gemini",
                    "baseUrl": format!("{up_base}/v1beta"),
                    "apiKey": "",
                    "model": "gemini-2.5-pro"
                }
            ]
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(cfg_update["activeProfileId"], "p-ant");
    assert_eq!(cfg_update["profiles"][1]["hasKey"], true);

    // Anthropic synthetic SSE
    let r_ant = client
        .post(format!("{base}/v1/chat/completions"))
        .json(&json!({
            "stream": true,
            "messages": [{ "role": "user", "content": "Hello Claude" }]
        }))
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(r_ant.contains("Claude reply") && r_ant.contains("[DONE]"));

    // 4) Switch to Gemini
    client
        .post(format!("{base}/api/router/config"))
        .header("X-RisuMote-Token", "tok-phase2")
        .json(&json!({ "activeProfileId": "p-gem" }))
        .send()
        .await
        .unwrap();
    let r_gem: Value = client
        .post(format!("{base}/v1/chat/completions"))
        .json(&json!({
            "messages": [{ "role": "user", "content": "Hello Gemini" }]
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(r_gem["choices"][0]["message"]["content"], "Gemini reply");
    assert_eq!(r_gem["usage"]["cached_tokens"], 10);

    // 5) Request logs + redaction + detail + delete
    let logs_list: Value = client
        .get(format!("{base}/api/logs"))
        .header("X-RisuMote-Token", "tok-phase2")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(logs_list["ok"], true);
    let first_id = logs_list["logs"][0]["id"].as_str().unwrap().to_string();
    let detail: Value = client
        .get(format!("{base}/api/logs/{first_id}"))
        .header("X-RisuMote-Token", "tok-phase2")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let hdr_str = detail["log"]["headers"].to_string();
    assert!(!hdr_str.contains("gem-secret-key"));
    assert!(hdr_str.contains("[REDACTED]"));

    // 6) Translation endpoints (translate + segments + cached + lookup)
    let tr_single: Value = client
        .post(format!("{base}/api/translate"))
        .header("X-RisuMote-Token", "tok-phase2")
        .json(&json!({ "text": "Hello world" }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(tr_single["translated"], "번역결과");

    let tr_seg_1: Value = client
        .post(format!("{base}/api/translations/segments"))
        .header("X-RisuMote-Token", "tok-phase2")
        .json(&json!({ "key": "seg_key_12345", "segments": ["Hello", "World"] }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(tr_seg_1["cached"], false);
    assert_eq!(tr_seg_1["segments"], json!(["안녕", "세계"]));

    let tr_seg_2: Value = client
        .post(format!("{base}/api/translations/segments"))
        .header("X-RisuMote-Token", "tok-phase2")
        .json(&json!({ "key": "seg_key_12345", "segments": ["Hello", "World"] }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(tr_seg_2["cached"], true);

    let tr_lookup: Value = client
        .post(format!("{base}/api/translations/lookup"))
        .header("X-RisuMote-Token", "tok-phase2")
        .json(&json!({ "keys": ["seg_key_12345", "missing_key_99"] }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(tr_lookup["found"]["seg_key_12345"], json!(["안녕", "세계"]));

    // 7) Provider presets & models list
    let provs: Value = client
        .get(format!("{base}/api/router/providers"))
        .header("X-RisuMote-Token", "tok-phase2")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(!provs["providers"].as_array().unwrap().is_empty());

    let models_res: Value = client
        .post(format!("{base}/api/router/models"))
        .header("X-RisuMote-Token", "tok-phase2")
        .json(&json!({
            "provider": "custom",
            "providerType": "openai_compat",
            "baseUrl": format!("{up_base}/v1/chat/completions"),
            "apiKey": "k"
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(models_res["models"][0]["id"], "mock-model-a");

    // 8) Clear logs
    let del_logs: Value = client
        .delete(format!("{base}/api/logs"))
        .header("X-RisuMote-Token", "tok-phase2")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(del_logs["summary"]["totalRequests"], 0);

    handle.abort();
    up_handle.abort();
}

#[tokio::test]
async fn activity_stream_and_live_generation_tracking() {
    let (up_base, _up_state, up_handle) = spawn_mock_upstream().await;
    let cfg = RelayConfig {
        active_profile_id: "p-stream".into(),
        profiles: vec![ModelProfile {
            id: "p-stream".into(),
            name: "LocalMock".into(),
            provider_type: "openai_compat".into(),
            base_url: format!("{up_base}/v1/chat/completions"),
            api_key: "sk-test".into(),
            model: "gpt-initial".into(),
            ..Default::default()
        }],
        ..Default::default()
    };

    let (base, state, handle) = spawn_relay_with_config("tok-act-1234", cfg).await;
    let client = Client::new();

    let mut sse_resp = client
        .get(format!("{base}/api/activity/stream"))
        .header("X-RisuMote-Token", "tok-act-1234")
        .send()
        .await
        .unwrap();
    assert_eq!(sse_resp.status(), 200);

    let events: Arc<Mutex<Vec<Value>>> = Arc::new(Mutex::new(Vec::new()));
    let notify = Arc::new(tokio::sync::Notify::new());
    let events_bg = events.clone();
    let notify_bg = notify.clone();
    let reader_task = tokio::spawn(async move {
        let mut buf = String::new();
        while let Ok(Some(chunk)) = sse_resp.chunk().await {
            buf.push_str(&String::from_utf8_lossy(&chunk));
            while let Some(nl) = buf.find('\n') {
                let line = buf[..nl].trim().to_string();
                buf.drain(..=nl);
                if let Some(rest) = line.strip_prefix("data:") {
                    let raw = rest.trim();
                    if let Ok(v) = serde_json::from_str::<Value>(raw) {
                        events_bg.lock().unwrap().push(v);
                        notify_bg.notify_waiters();
                    }
                }
            }
        }
    });

    async fn wait_for_event(
        events: &Arc<Mutex<Vec<Value>>>,
        notify: &Arc<tokio::sync::Notify>,
        pred: impl Fn(&Value) -> bool,
    ) -> Value {
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(3);
        loop {
            if let Some(found) = events.lock().unwrap().iter().find(|v| pred(v)).cloned() {
                return found;
            }
            let notified = notify.notified();
            if tokio::time::Instant::now() >= deadline {
                panic!(
                    "timed out waiting for SSE activity event; seen={:?}",
                    events.lock().unwrap().as_slice()
                );
            }
            let _ = tokio::time::timeout(std::time::Duration::from_millis(200), notified).await;
        }
    }

    // 1) Initial snapshot arrives cleanly
    let init_ev = wait_for_event(&events, &notify, |v| {
        v.get("seq").is_some() && v.get("active").is_some()
    })
    .await;
    assert_eq!(init_ev["active"], json!([]));
    assert_eq!(init_ev["generation"], Value::Null);

    // 2) Plugin/module hook activity begin -> update -> end emits standard snapshots
    let act_id =
        state
            .activity
            .begin_activity("plugin_hook", "beforeRequest", 1, 2, "MyPlugin", "전처리");
    let act_begin = wait_for_event(&events, &notify, |v| {
        v["active"]
            .as_array()
            .is_some_and(|arr| arr.iter().any(|e| e["name"] == "MyPlugin"))
    })
    .await;
    assert_eq!(act_begin["active"][0]["stage"], "beforeRequest");
    assert_eq!(act_begin["active"][0]["step"], 1);
    assert_eq!(act_begin["active"][0]["total"], 2);

    state
        .activity
        .update_activity(&act_id, Some("세부 처리"), None);
    let _act_upd = wait_for_event(&events, &notify, |v| {
        v["active"]
            .as_array()
            .is_some_and(|arr| arr.iter().any(|e| e["phase"] == "세부 처리"))
    })
    .await;

    state.activity.end_activity(Some(&act_id));
    let act_end = wait_for_event(&events, &notify, |v| {
        v["active"].as_array().is_some_and(|a| a.is_empty())
            && v["recent"]
                .as_array()
                .is_some_and(|r| r.iter().any(|e| e["name"] == "MyPlugin"))
    })
    .await;
    assert_eq!(act_end["recent"][0]["phase"], "세부 처리");

    // 3) Streaming /v1/chat/completions updates liveGeneration start -> done
    let proxy_res = client
        .post(format!("{base}/v1/chat/completions"))
        .json(&json!({
            "stream": true,
            "messages": [{ "role": "user", "content": "Hi" }]
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(proxy_res.status(), 200);
    let sse_text = proxy_res.text().await.unwrap();
    assert!(sse_text.contains("World"));

    let gen_start = wait_for_event(&events, &notify, |v| {
        v["generation"].is_object()
            && v["generation"]["active"] == json!(true)
            && v["generation"]["status"] == json!("generating")
    })
    .await;
    assert_eq!(gen_start["generation"]["provider"], "LocalMock");
    assert_eq!(gen_start["generation"]["model"], "gpt-initial");

    let gen_done = wait_for_event(&events, &notify, |v| {
        v["generation"].is_object()
            && v["generation"]["active"] == json!(false)
            && v["generation"]["status"] == json!("done")
    })
    .await;
    assert_eq!(gen_done["generation"]["model"], "gpt-mock");
    assert_eq!(gen_done["generation"]["outputTokens"], 2);
    assert_eq!(gen_done["generation"]["tokenEstimated"], false);

    // 4) /api/state reflects liveGeneration and runtimeActivity
    let st: Value = client
        .get(format!("{base}/api/state"))
        .header("X-RisuMote-Token", "tok-act-1234")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(st["liveGeneration"]["status"], "done");
    assert_eq!(st["liveGeneration"]["outputTokens"], 2);
    assert_eq!(st["runtimeActivity"]["generation"]["status"], "done");

    reader_task.abort();
    handle.abort();
    up_handle.abort();
}

#[tokio::test]
async fn router_config_presets_state_update_flag_and_sse_shutdown() {
    let ws_root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let state = AppState::new(ServerOptions {
        root_dir: ws_root,
        port: 8787,
        token: "tok-upd-sse".to_string(),
        persist_disabled: true,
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
    let base = format!("http://{addr}");
    let client = Client::new();

    // 1) /api/router/config includes non-empty directPresets and presetDefaultToggleValues
    let cfg_res: Value = client
        .get(format!("{base}/api/router/config"))
        .header("X-RisuMote-Token", "tok-upd-sse")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let presets = cfg_res["directPresets"].as_array().unwrap();
    assert!(!presets.is_empty());
    assert!(presets.iter().any(|p| p["id"] == "off"));
    assert!(presets.iter().any(|p| p["id"] == "bundled:leave"));
    let def_toggles = cfg_res["presetDefaultToggleValues"].as_object().unwrap();
    assert!(!def_toggles.is_empty());
    assert!(def_toggles.keys().all(|k| k.starts_with("toggle_")));

    // 2) /api/state reflects update_state.info.available
    {
        let mut u = state.update_state.write().await;
        u.info = Some(risumote_updater::ReleaseCheckInfo {
            ok: true,
            available: true,
            current_version: "2.0.0".into(),
            latest_version: Some("2.1.0".into()),
            tag: Some("v2.1.0".into()),
            html_url: None,
            published_at: None,
            notes: String::new(),
            reason: None,
            asset: None,
        });
    }
    let st_res: Value = client
        .get(format!("{base}/api/state"))
        .header("X-RisuMote-Token", "tok-upd-sse")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(st_res["updateAvailable"], json!(true));

    // 3) /api/activity/stream terminates cleanly on trigger_shutdown()
    let mut sse_resp = client
        .get(format!("{base}/api/activity/stream"))
        .header("X-RisuMote-Token", "tok-upd-sse")
        .send()
        .await
        .unwrap();
    assert_eq!(sse_resp.status(), 200);
    let first_chunk = tokio::time::timeout(std::time::Duration::from_secs(2), sse_resp.chunk())
        .await
        .unwrap()
        .unwrap();
    assert!(first_chunk.is_some());

    state.trigger_shutdown();
    let eof_res = tokio::time::timeout(std::time::Duration::from_secs(2), async {
        while let Ok(Some(_)) = sse_resp.chunk().await {}
    })
    .await;
    assert!(
        eof_res.is_ok(),
        "expected SSE stream to terminate promptly after trigger_shutdown()"
    );

    handle.abort();
}

#[tokio::test]
async fn embedding_config_proxy_test_and_cache() {
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    #[derive(Default)]
    struct EmbedUpstreamState {
        openai_calls: AtomicUsize,
        cohere_calls: AtomicUsize,
        gemini_calls: AtomicUsize,
        ollama_embed_calls: AtomicUsize,
        ollama_legacy_calls: AtomicUsize,
        ollama_404: AtomicBool,
    }

    let up_state = Arc::new(EmbedUpstreamState::default());

    async fn up_openai_embed(
        State(st): State<Arc<EmbedUpstreamState>>,
        headers: HeaderMap,
        body: bytes::Bytes,
    ) -> Response {
        st.openai_calls.fetch_add(1, Ordering::SeqCst);
        let auth = headers
            .get("authorization")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("");
        assert_eq!(auth, "Bearer sk-embed-secret-9999");
        let v: Value = serde_json::from_slice(&body).unwrap();
        let text = v["input"][0].as_str().unwrap_or("");
        let vec = if text == "connection probe" {
            vec![0.5, 0.5, 0.5]
        } else {
            vec![0.1, 0.2, 0.3]
        };
        axum::Json(json!({
            "object": "list",
            "data": [{ "object": "embedding", "index": 0, "embedding": vec }],
            "model": v["model"]
        }))
        .into_response()
    }

    async fn up_cohere_embed(
        State(st): State<Arc<EmbedUpstreamState>>,
        headers: HeaderMap,
        body: bytes::Bytes,
    ) -> Response {
        st.cohere_calls.fetch_add(1, Ordering::SeqCst);
        assert_eq!(
            headers.get("authorization").and_then(|v| v.to_str().ok()),
            Some("Bearer co-secret-1234")
        );
        let v: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(v["input_type"], "search_document");
        axum::Json(json!({ "embeddings": { "float": [[0.2, 0.4, 0.6, 0.8]] } })).into_response()
    }

    async fn up_gemini_embed(
        State(st): State<Arc<EmbedUpstreamState>>,
        headers: HeaderMap,
        _body: bytes::Bytes,
    ) -> Response {
        st.gemini_calls.fetch_add(1, Ordering::SeqCst);
        assert_eq!(
            headers.get("x-goog-api-key").and_then(|v| v.to_str().ok()),
            Some("AIza-embed-1234")
        );
        axum::Json(json!({ "embedding": { "values": [0.9, 0.1] } })).into_response()
    }

    async fn up_ollama_embed(
        State(st): State<Arc<EmbedUpstreamState>>,
        headers: HeaderMap,
        _body: bytes::Bytes,
    ) -> Response {
        st.ollama_embed_calls.fetch_add(1, Ordering::SeqCst);
        assert!(headers.get("authorization").is_none());
        if st.ollama_404.load(Ordering::SeqCst) {
            return (StatusCode::NOT_FOUND, "not found").into_response();
        }
        axum::Json(json!({ "embeddings": [[0.3, 0.6, 0.9]] })).into_response()
    }

    async fn up_ollama_legacy(
        State(st): State<Arc<EmbedUpstreamState>>,
        body: bytes::Bytes,
    ) -> Response {
        st.ollama_legacy_calls.fetch_add(1, Ordering::SeqCst);
        let v: Value = serde_json::from_slice(&body).unwrap();
        assert!(v["prompt"].as_str().is_some());
        axum::Json(json!({ "embedding": [0.7, 0.8] })).into_response()
    }

    async fn up_models() -> Response {
        axum::Json(json!({
            "data": [{ "id": "text-embedding-3-small" }, { "id": "text-embedding-3-large" }]
        }))
        .into_response()
    }

    let up_app = Router::new()
        .route("/v1/embeddings", post(up_openai_embed))
        .route("/v2/embed", post(up_cohere_embed))
        .route("/models/{model_action}", post(up_gemini_embed))
        .route("/api/embed", post(up_ollama_embed))
        .route("/api/embeddings", post(up_ollama_legacy))
        .route("/v1/models", get(up_models))
        .with_state(up_state.clone());

    let up_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let up_addr = up_listener.local_addr().unwrap();
    let up_handle = tokio::spawn(async move {
        axum::serve(up_listener, up_app).await.unwrap();
    });
    let up_base = format!("http://{up_addr}");

    let cfg = RelayConfig {
        active_profile_id: "p1".into(),
        profiles: vec![ModelProfile {
            id: "p1".into(),
            name: "Main".into(),
            provider_type: "openai_compat".into(),
            model: "gpt-main-test".into(),
            ..Default::default()
        }],
        ..Default::default()
    };
    let (base, state, handle) = spawn_relay_with_config("emb-proxy-secret", cfg).await;
    let client = Client::new();

    // 1) Save OpenAI-compatible embedding config and check sanitization
    let save_resp: Value = client
        .post(format!("{base}/api/router/config"))
        .header("X-RisuMote-Token", "emb-proxy-secret")
        .json(&json!({
            "embedding": {
                "provider": "openai",
                "baseUrl": format!("{up_base}/v1"),
                "apiKey": "sk-embed-secret-9999",
                "model": "text-embedding-3-small",
                "timeoutMs": 10000
            }
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(save_resp["embedding"].get("apiKey").is_none());
    assert_eq!(save_resp["embedding"]["hasKey"], true);
    assert_eq!(save_resp["embedding"]["keyPreview"], "sk-e...9999");
    assert_eq!(save_resp["embedding"]["configured"], true);

    // Preserves stored apiKey when updated with empty apiKey
    let save_resp2: Value = client
        .post(format!("{base}/api/router/config"))
        .header("X-RisuMote-Token", "emb-proxy-secret")
        .json(&json!({
            "embedding": {
                "provider": "openai",
                "baseUrl": format!("{up_base}/v1"),
                "apiKey": "",
                "model": "text-embedding-3-large"
            }
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(save_resp2["embedding"]["hasKey"], true);
    assert_eq!(save_resp2["embedding"]["model"], "text-embedding-3-large");

    // 2) Cross-origin stored-key guard rejects test & model fetch to different origin without apiKey
    let bad_origin_test = client
        .post(format!("{base}/api/embedding/test"))
        .header("X-RisuMote-Token", "emb-proxy-secret")
        .json(&json!({
            "embedding": {
                "provider": "openai",
                "baseUrl": "https://evil.example/v1",
                "apiKey": "",
                "model": "text-embedding-3-small"
            }
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(bad_origin_test.status(), 400);

    // Same-origin test uses stored key
    let test_ok: Value = client
        .post(format!("{base}/api/embedding/test"))
        .header("X-RisuMote-Token", "emb-proxy-secret")
        .json(&json!({}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(test_ok["ok"], true);
    assert_eq!(test_ok["dims"], 3);

    // 3) GET /v1/models preserves index 0/1 and appends risumote-embedding
    let models_json: Value = client
        .get(format!("{base}/v1/models"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(models_json["data"][0]["id"], "risumote-router");
    assert_eq!(models_json["data"][1]["id"], "gpt-main-test");
    assert!(models_json["data"]
        .as_array()
        .unwrap()
        .iter()
        .any(|m| m["id"] == "risumote-embedding"));

    // 4) POST /v1/embeddings (loopback + remote bearer auth + LRU cache)
    let calls_before = up_state.openai_calls.load(Ordering::SeqCst);
    let proxy_res: Value = client
        .post(format!("{base}/v1/embeddings"))
        .json(&json!({ "model": "risumote-embedding", "input": ["hello libra", "second item"] }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(proxy_res["object"], "list");
    assert_eq!(proxy_res["data"].as_array().unwrap().len(), 2);
    assert_eq!(proxy_res["data"][0]["embedding"], json!([0.1, 0.2, 0.3]));
    assert_eq!(
        up_state.openai_calls.load(Ordering::SeqCst),
        calls_before + 2
    );

    // Repeat identical input via /api/embedding/embed -> cache hit
    let embed_cached: Value = client
        .post(format!("{base}/api/embedding/embed"))
        .header("X-RisuMote-Token", "emb-proxy-secret")
        .json(&json!({ "text": "hello libra" }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(embed_cached["ok"], true);
    assert_eq!(embed_cached["cached"], true);
    assert_eq!(
        up_state.openai_calls.load(Ordering::SeqCst),
        calls_before + 2
    );

    // Remote proxy auth check on /v1/embeddings
    let app = build_router(state.clone());
    let unauth = app
        .clone()
        .oneshot(
            HttpRequest::builder()
                .method("POST")
                .uri("/v1/embeddings")
                .header("content-type", "application/json")
                .body(Body::from(r#"{"input":"hi"}"#))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(unauth.status(), 401);

    let authed = app
        .oneshot(
            HttpRequest::builder()
                .method("POST")
                .uri("/v1/embeddings")
                .header("authorization", "Bearer emb-proxy-secret")
                .header("content-type", "application/json")
                .body(Body::from(r#"{"input":"hello libra"}"#))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(authed.status(), 200);

    // Status & cache clear
    let st_json: Value = client
        .get(format!("{base}/api/embedding/status"))
        .header("X-RisuMote-Token", "emb-proxy-secret")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(st_json["configured"], true);
    assert!(st_json["cacheHits"].as_u64().unwrap() >= 1);

    let clr_json: Value = client
        .post(format!("{base}/api/embedding/cache/clear"))
        .header("X-RisuMote-Token", "emb-proxy-secret")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(clr_json["ok"], true);
    assert!(clr_json["cleared"].as_u64().unwrap() >= 1);

    // 5) Gemini, Cohere, and Ollama (including 404 fallback) through /api/router/config + /api/embedding/embed
    for (prov, url, key, model, expected_dims) in [
        (
            "gemini",
            up_base.clone(),
            "AIza-embed-1234",
            "gemini-embedding-001",
            2,
        ),
        (
            "cohere",
            up_base.clone(),
            "co-secret-1234",
            "embed-multilingual-v3.0",
            4,
        ),
        (
            "ollama",
            format!("{up_base}/api/embed"),
            "",
            "nomic-embed-text",
            3,
        ),
    ] {
        let mut emb_patch = json!({
            "provider": prov,
            "baseUrl": url,
            "model": model
        });
        if key.is_empty() {
            emb_patch["clearKey"] = json!(true);
        } else {
            emb_patch["apiKey"] = json!(key);
        }
        client
            .post(format!("{base}/api/router/config"))
            .header("X-RisuMote-Token", "emb-proxy-secret")
            .json(&json!({ "embedding": emb_patch }))
            .send()
            .await
            .unwrap();
        let res: Value = client
            .post(format!("{base}/api/embedding/embed"))
            .header("X-RisuMote-Token", "emb-proxy-secret")
            .json(&json!({ "text": format!("probe-{prov}") }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(res["ok"], true, "failed for provider {prov}: {res}");
        assert_eq!(res["dims"], expected_dims);
    }

    up_state.ollama_404.store(true, Ordering::SeqCst);
    let ol_fallback: Value = client
        .post(format!("{base}/api/embedding/embed"))
        .header("X-RisuMote-Token", "emb-proxy-secret")
        .json(&json!({ "text": "ollama-legacy-fallback" }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(ol_fallback["ok"], true);
    assert_eq!(ol_fallback["dims"], 2);
    assert_eq!(up_state.ollama_legacy_calls.load(Ordering::SeqCst), 1);

    handle.abort();
    up_handle.abort();
}

#[tokio::test]
async fn maru_remote_provider_proxy_and_sanitized_config() {
    let (up_base, up_state, up_handle) = spawn_mock_upstream().await;
    let (base, _state, handle) =
        spawn_relay_with_config("maru-proxy-secret", RelayConfig::default()).await;
    let client = Client::new();

    let maru_state = json!({
        "entries": [{
            "id": "maru-mock-oai",
            "displayName": "Mock GPT via MARU",
            "format": "openai",
            "modelId": "gpt-mock-maru",
            "endpoint": format!("{up_base}/v1/chat/completions"),
            "apiKey": "sk-test-maru-secret-9999",
            "platformConfig": {
                "platform": "direct",
                "disableStreaming": true,
                "enableMcpTools": false
            },
            "enabled": true
        }]
    });

    let rpc_res: Value = client
        .post(format!("{base}/api/plugins/gui-rpc"))
        .header("X-RisuMote-Token", "maru-proxy-secret")
        .json(&json!({
            "pluginName": "maru-provider-hub",
            "method": "pluginStorage.setItem",
            "args": ["maru_provider_state_v2", maru_state.to_string()]
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(rpc_res["ok"], true);

    let sync_res: Value = client
        .post(format!("{base}/api/maru/sync"))
        .header("X-RisuMote-Token", "maru-proxy-secret")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(sync_res["ok"], true);
    assert_eq!(sync_res["maru"]["loaded"], true);
    assert_eq!(sync_res["maru"]["entries"][0]["id"], "maru:maru-mock-oai");

    let cfg_post: Value = client
        .post(format!("{base}/api/router/config"))
        .header("X-RisuMote-Token", "maru-proxy-secret")
        .json(&json!({ "activeProfileId": "maru:maru-mock-oai" }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(cfg_post["activeProfileId"], "maru:maru-mock-oai");
    assert_eq!(cfg_post["maru"]["activeEntryId"], "maru:maru-mock-oai");
    assert_eq!(cfg_post["maru"]["entries"][0]["hasKey"], true);
    assert_eq!(cfg_post["maru"]["entries"][0]["keyPreview"], "sk-t••••9999");
    assert!(
        !cfg_post.to_string().contains("sk-test-maru-secret-9999"),
        "raw MARU API key must never leak in /api/router/config"
    );

    let chat_res: Value = client
        .post(format!("{base}/v1/chat/completions"))
        .header("Authorization", "Bearer maru-proxy-secret")
        .json(&json!({
            "model": "risumote-router",
            "messages": [
                { "role": "system", "content": "Be concise." },
                { "role": "user", "content": "Hello MARU" }
            ],
            "stream": false
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(chat_res["choices"][0]["message"]["content"], "OpenAI reply");
    assert_eq!(chat_res["usage"]["prompt_tokens"], 12);
    assert_eq!(chat_res["usage"]["completion_tokens"], 4);

    {
        let captured = up_state.captured.lock().unwrap();
        assert_eq!(captured.len(), 1);
        assert_eq!(captured[0].0, "openai");
        assert_eq!(
            captured[0].2.as_deref(),
            Some("Bearer sk-test-maru-secret-9999")
        );
    }

    let logs_res: Value = client
        .get(format!("{base}/api/logs"))
        .header("X-RisuMote-Token", "maru-proxy-secret")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(logs_res["ok"], true);
    assert!(
        logs_res["logs"]
            .as_array()
            .is_some_and(|arr| !arr.is_empty()),
        "MARU proxy call must be recorded in /api/logs"
    );

    handle.abort();
    up_handle.abort();
}

#[tokio::test]
async fn maru_4slot_aux_routing_separate_params_and_cache_boundary() {
    let (up_base, up_state, up_handle) = spawn_mock_upstream().await;
    let (base, state, handle) =
        spawn_relay_with_config("maru-4slot-secret", RelayConfig::default()).await;
    let client = Client::new();

    let maru_state = json!({
        "entries": [
            {
                "id": "maru-main-oai",
                "displayName": "Main OpenAI",
                "format": "openai",
                "modelId": "gpt-main-mock",
                "endpoint": format!("{up_base}/v1/chat/completions"),
                "apiKey": "sk-main-test-1111",
                "params": { "temperature": 0.9, "maxTokens": 4000 },
                "platformConfig": { "platform": "direct", "disableStreaming": true, "enableMcpTools": false },
                "enabled": true
            },
            {
                "id": "maru-aux-anth",
                "displayName": "Aux Anthropic",
                "format": "anthropic",
                "modelId": "claude-sonnet-4-20250514",
                "endpoint": format!("{up_base}/v1/messages"),
                "apiKey": "sk-ant-test-2222",
                "autoCache": true,
                "params": { "temperature": 0.95, "maxTokens": 3000 },
                "platformConfig": {
                    "platform": "direct",
                    "disableStreaming": true,
                    "enableMcpTools": false,
                    "cacheDefenseMode": "advisor"
                },
                "enabled": true
            }
        ]
    });

    let rpc_res: Value = client
        .post(format!("{base}/api/plugins/gui-rpc"))
        .header("X-RisuMote-Token", "maru-4slot-secret")
        .json(&json!({
            "pluginName": "maru-provider-hub",
            "method": "pluginStorage.setItem",
            "args": ["maru_provider_state_v2", maru_state.to_string()]
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(rpc_res["ok"], true);

    let sync_res: Value = client
        .post(format!("{base}/api/maru/sync"))
        .header("X-RisuMote-Token", "maru-4slot-secret")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(sync_res["ok"], true);
    assert_eq!(sync_res["maru"]["entries"].as_array().unwrap().len(), 2);

    let cfg_post: Value = client
        .post(format!("{base}/api/router/config"))
        .header("X-RisuMote-Token", "maru-4slot-secret")
        .json(&json!({
            "activeProfileId": "maru:maru-main-oai",
            "separateModels": {
                "memory": "maru:maru-aux-anth",
                "emotion": "otherAx",
                "translate": "maru:maru-aux-anth",
                "otherAx": "maru:maru-aux-anth"
            },
            "separateParametersEnabled": true,
            "separateParameters": {
                "memory": { "temperature": 0.15, "maxTokens": 777 },
                "emotion": {},
                "translate": { "temperature": 0.1 },
                "otherAx": {}
            }
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();

    assert_eq!(cfg_post["separateModels"]["memory"], "maru:maru-aux-anth");
    assert_eq!(cfg_post["separateModels"]["emotion"], "otherAx");
    assert_eq!(
        cfg_post["separateModels"]["translate"],
        "maru:maru-aux-anth"
    );
    assert_eq!(cfg_post["separateModels"]["otherAx"], "maru:maru-aux-anth");
    assert_eq!(cfg_post["separateParametersEnabled"], true);
    assert_eq!(
        cfg_post["separateParameters"]["memory"]["temperature"],
        0.15
    );
    assert_eq!(cfg_post["separateParameters"]["memory"]["maxTokens"], 777);

    assert_eq!(
        state.aux_profile_for_mode("memory").await.unwrap().id,
        "maru:maru-aux-anth"
    );
    assert_eq!(
        state.aux_profile_for_mode("emotion").await.unwrap().id,
        "maru:maru-aux-anth"
    );
    assert_eq!(
        state.aux_profile_for_mode("translate").await.unwrap().id,
        "maru:maru-aux-anth"
    );

    // Memory virtual alias -> routes to Aux Anthropic with separateParameters + _cachePoint split
    let mem_res: Value = client
        .post(format!("{base}/v1/chat/completions"))
        .header("Authorization", "Bearer maru-4slot-secret")
        .json(&json!({
            "model": "risumote-memory",
            "messages": [
                { "role": "system", "content": "STATIC_MEMORY_RULES", "_cachePoint": true },
                { "role": "system", "content": "DYNAMIC_LORE_TURN_1" },
                { "role": "user", "content": "Summarize turn 1" }
            ],
            "stream": false
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(mem_res["choices"][0]["message"]["content"], "Claude reply");
    // Anthropic mock returns input_tokens:20 + cache_read:80 + cache_creation:0 (=100 total input) + output:5 = 105
    assert_eq!(mem_res["usage"]["prompt_tokens"], 100);
    assert_eq!(mem_res["usage"]["total_tokens"], 105);

    {
        let captured = up_state.captured.lock().unwrap();
        assert_eq!(captured.len(), 1);
        assert_eq!(captured[0].0, "anthropic");
        let body = &captured[0].1;
        assert_eq!(body["temperature"], 0.15);
        assert_eq!(body["max_tokens"], 777);
        let sys_arr = body["system"].as_array().expect("anthropic system array");
        assert_eq!(sys_arr.len(), 1);
        assert_eq!(sys_arr[0]["text"], "STATIC_MEMORY_RULES");
        assert!(sys_arr[0].get("cache_control").is_some());
        let msgs_arr = body["messages"].as_array().expect("anthropic messages");
        let first_user_text = msgs_arr[0]["content"][0]["text"].as_str().unwrap_or("");
        assert!(
            first_user_text.contains("DYNAMIC_LORE_TURN_1"),
            "dynamic system block after _cachePoint must move to turns instead of polluting systemText: {first_user_text}"
        );
    }

    handle.abort();
    up_handle.abort();
}
