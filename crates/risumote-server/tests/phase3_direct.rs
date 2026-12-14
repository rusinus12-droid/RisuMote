use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::extract::State;
use axum::routing::post;
use axum::{Json, Router};
use base64::Engine as _;
use reqwest::Client;
use risumote_core::config::{ModelProfile, RelayConfig};
use risumote_core::risup::encode_risup_preset;
use risumote_server::{build_router, AppState, ServerOptions};
use serde_json::{json, Value};

fn temp_test_dir(prefix: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("{prefix}_{}_{}", std::process::id(), nanos));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

struct DirCleanup(PathBuf);
impl Drop for DirCleanup {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

async fn spawn_relay(
    root_dir: &Path,
    token: &str,
    persist_disabled: bool,
    cfg: RelayConfig,
) -> (String, Arc<AppState>, tokio::task::JoinHandle<()>) {
    let state = AppState::new(ServerOptions {
        root_dir: root_dir.to_path_buf(),
        port: 8787,
        token: token.to_string(),
        persist_disabled,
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
struct MockOpenAiState {
    requests: Mutex<Vec<Value>>,
    ooc_mode: Mutex<bool>,
    raw_override: Mutex<Option<String>>,
}

async fn spawn_mock_openai() -> (String, Arc<MockOpenAiState>, tokio::task::JoinHandle<()>) {
    let mstate = Arc::new(MockOpenAiState::default());

    async fn handle(State(ms): State<Arc<MockOpenAiState>>, Json(v): Json<Value>) -> Json<Value> {
        ms.requests.lock().unwrap().push(v.clone());
        let msgs_str = v["messages"].to_string();
        if msgs_str.contains("SLEEP_FOR_CANCEL") {
            tokio::time::sleep(Duration::from_secs(3)).await;
        }
        let custom_reply = ms.raw_override.lock().unwrap().clone();
        let content =
            if *ms.ooc_mode.lock().unwrap() || msgs_str.contains("[LIBRARIAN_OOC_MODE:ACTIVE]") {
                "<thinking>check</thinking>\n<ooc>Verified turn 1: Rain started at 21:00.</ooc>"
                    .to_string()
            } else if let Some(ov) = custom_reply {
                ov
            } else if msgs_str.contains("[TWO-PASS DRAFT ENGINE") {
                "First draft prose advancing cleanly.".to_string()
            } else if msgs_str.contains("[TWO-PASS EDITORIAL POLISH") {
                "Polished final prose response.".to_string()
            } else {
                "Mock direct reply".to_string()
            };
        Json(json!({
            "id": "chatcmpl-mock",
            "model": v["model"].as_str().unwrap_or("mock-model"),
            "choices": [{ "message": { "role": "assistant", "content": content } }],
            "usage": { "prompt_tokens": 10, "completion_tokens": 5, "total_tokens": 15 }
        }))
    }

    let app = Router::new()
        .route("/v1/chat/completions", post(handle))
        .with_state(mstate.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let handle_task = tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    (format!("http://{addr}"), mstate, handle_task)
}

fn make_cfg_for_mock(mock_base: &str) -> RelayConfig {
    let mut cfg = RelayConfig {
        active_profile_id: "p1".into(),
        remote_direct_only: true,
        direct_preset_id: "off".into(),
        ..Default::default()
    };
    cfg.profiles = vec![ModelProfile {
        id: "p1".into(),
        name: "Mock OpenAI".into(),
        provider_type: "openai_compat".into(),
        base_url: format!("{mock_base}/v1/chat/completions"),
        api_key: "sk-mock".into(),
        model: "gpt-mock".into(),
        ..Default::default()
    }];
    cfg
}

#[tokio::test]
async fn presets_leave_custom_upload_switch_and_delete() {
    let token = "tok-presets";
    let repo_root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let (base_repo, _s1, h1) = spawn_relay(&repo_root, token, true, RelayConfig::default()).await;
    let client = Client::new();

    let leave_res = client
        .get(format!("{base_repo}/api/presets/leave"))
        .header("x-risumote-token", token)
        .send()
        .await
        .unwrap();
    assert_eq!(leave_res.status(), 200);
    let leave_json: Value = leave_res.json().await.unwrap();
    assert_eq!(leave_json["ok"], true);
    assert_eq!(leave_json["name"], "Leave — Bianca Author Engine r5");
    assert_eq!(leave_json["filename"], "Leave_RisuAI_Preset.risup");
    assert_eq!(leave_json["hasGuide"], true);

    let dl_res = client
        .get(format!("{base_repo}/api/presets/leave/download"))
        .header("x-risumote-token", token)
        .send()
        .await
        .unwrap();
    assert_eq!(dl_res.status(), 200);
    let dl_bytes = dl_res.bytes().await.unwrap();
    assert!(!dl_bytes.is_empty());

    let guide_res = client
        .get(format!("{base_repo}/api/presets/leave/guide"))
        .header("x-risumote-token", token)
        .send()
        .await
        .unwrap();
    assert_eq!(guide_res.status(), 200);
    let guide_html = guide_res.text().await.unwrap();
    assert!(guide_html.contains("Bianca"));
    assert!(guide_html.contains("Leave r5"));

    let direct_list: Value = client
        .get(format!("{base_repo}/api/presets/direct"))
        .header("x-risumote-token", token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let bundled_entry = direct_list["presets"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["id"] == "bundled:leave")
        .expect("bundled:leave preset entry");
    assert_eq!(bundled_entry["rawName"], leave_json["name"]);

    h1.abort();

    // Verify legacy preset-leave-r1.1 and preset-leave-r1.2 toggle entries migrate cleanly to preset-leave-r2 without duplicates
    let legacy_cfg = RelayConfig {
        preset_toggles: vec![
            json!({
                "id": "preset-leave-r1.1",
                "name": "Old Leave r1.1",
                "enabled": true,
                "syntax": "old_syntax_1",
                "parentPresetId": "bundled:leave"
            }),
            json!({
                "id": "preset-leave-r1.2",
                "name": "Old Leave r1.2",
                "enabled": true,
                "syntax": "old_syntax_2",
                "parentPresetId": "bundled:leave"
            }),
        ],
        ..RelayConfig::default()
    };
    let (base_mig, _sm, hm) = spawn_relay(&repo_root, token, true, legacy_cfg).await;
    let mig_cfg: Value = client
        .get(format!("{base_mig}/api/router/config"))
        .header("x-risumote-token", token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let leave_entries: Vec<&Value> = mig_cfg["presetToggles"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|pt| pt["parentPresetId"] == "bundled:leave")
        .collect();
    assert_eq!(leave_entries.len(), 1);
    assert_eq!(leave_entries[0]["id"], "preset-leave-r2");
    assert_eq!(
        leave_entries[0]["name"],
        format!("🍃 {}", leave_json["name"].as_str().unwrap())
    );
    hm.abort();

    // Test custom preset upload (.risup + JSON), switch, and delete in isolated temp dir
    let dir = temp_test_dir("risumote_p3_presets");
    let _guard = DirCleanup(dir.clone());
    let (base, _s2, h2) = spawn_relay(&dir, token, false, RelayConfig::default()).await;

    let sample_risup_json = json!({
        "name": "Encoded Risup Preset",
        "customPromptTemplateToggle": "style=Style=select",
        "templateDefaultVariables": "style=1",
        "promptTemplate": [
            { "type": "plain", "role": "system", "text": "System {{char}}" },
            { "type": "chat", "rangeStart": 0, "rangeEnd": "end" }
        ]
    });
    let risup_bytes = encode_risup_preset(&sample_risup_json).unwrap();
    let risup_b64 = base64::engine::general_purpose::STANDARD.encode(risup_bytes);

    let upload_res: Value = client
        .post(format!("{base}/api/presets/custom"))
        .header("x-risumote-token", token)
        .json(&json!({
            "filename": "custom.risup",
            "dataBase64": risup_b64,
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(upload_res["ok"], true);
    let custom_id = upload_res["preset"]["id"].as_str().unwrap().to_string();
    assert!(custom_id.starts_with("custom:"));
    assert_eq!(upload_res["config"]["directPresetId"], custom_id);

    let switch_off: Value = client
        .post(format!("{base}/api/presets/direct"))
        .header("x-risumote-token", token)
        .json(&json!({ "directPresetId": "off" }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(switch_off["directPresetId"], "off");

    let del_res: Value = client
        .delete(format!("{base}/api/presets/custom/{custom_id}"))
        .header("x-risumote-token", token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(del_res["ok"], true);
    assert_eq!(del_res["config"]["directPresetId"], "off");

    h2.abort();
}

#[tokio::test]
async fn lorebook_inspector_and_selection_persistence() {
    let dir = temp_test_dir("risumote_p3_lore");
    let _guard = DirCleanup(dir.clone());
    let token = "tok-lore";
    let (base, _state, handle) = spawn_relay(&dir, token, false, RelayConfig::default()).await;
    let client = Client::new();

    client
        .post(format!("{base}/api/pc/poll"))
        .header("x-risumote-token", token)
        .json(&json!({
            "snapshot": {
                "charIndex": 0,
                "chatIndex": 0,
                "charName": "Seoyeon",
                "charContext": {
                    "charId": "cha-001",
                    "name": "Seoyeon",
                    "loreEntries": [
                        { "uid": "c1", "comment": "Room", "key": "room", "content": "@@depth 2\nQuiet apartment." },
                        { "uid": "module:m1", "source": "module", "sourceName": "Hayaku", "comment": "HUD", "key": "hud", "content": "@@position before_desc\nStatus rules." }
                    ]
                },
                "messages": []
            }
        }))
        .send()
        .await
        .unwrap();

    let lore: Value = client
        .get(format!("{base}/api/lorebook"))
        .header("x-risumote-token", token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(lore["ok"], true);
    assert_eq!(lore["charKey"], "cha-001");
    assert_eq!(lore["charEntries"].as_array().unwrap().len(), 1);
    assert_eq!(lore["charEntries"][0]["decorator"], "@@depth 2");
    assert_eq!(lore["moduleEntries"].as_array().unwrap().len(), 1);
    assert_eq!(
        lore["moduleEntries"][0]["decorator"],
        "@@position before_desc"
    );

    let sel1: Value = client
        .post(format!("{base}/api/lorebook/selection"))
        .header("x-risumote-token", token)
        .json(&json!({ "charKey": "cha-001", "uid": "c1", "enabled": false }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(sel1["disabledUids"], json!(["c1"]));

    let sel2: Value = client
        .post(format!("{base}/api/lorebook/selection"))
        .header("x-risumote-token", token)
        .json(&json!({ "charKey": "cha-001", "uid": "module:m1", "enabled": true, "pinned": true }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(sel2["enabledModuleUids"], json!(["module:m1"]));
    assert_eq!(sel2["pinnedUids"], json!(["module:m1"]));

    handle.abort();
}

#[tokio::test]
async fn ooc_store_crud_migrate_and_ask() {
    let dir = temp_test_dir("risumote_p3_ooc");
    let _guard = DirCleanup(dir.clone());
    let (mock_base, _mock_state, mock_h) = spawn_mock_openai().await;
    let token = "tok-ooc";
    let (base, _state, handle) =
        spawn_relay(&dir, token, false, make_cfg_for_mock(&mock_base)).await;
    let client = Client::new();

    client
        .post(format!("{base}/api/pc/poll"))
        .header("x-risumote-token", token)
        .json(&json!({
            "snapshot": {
                "charIndex": 0,
                "chatIndex": 0,
                "chatUuid": "chat-uuid-1",
                "charName": "Seoyeon",
                "chatName": "Main Room",
                "charContext": { "charId": "cha-ooc-1", "name": "Seoyeon" },
                "messages": [
                    { "index": 0, "role": "user", "raw": "@리브라 earlier turn?", "chatId": "u0" },
                    { "index": 1, "role": "char", "raw": "<ooc>Earlier at 19:00</ooc>", "chatId": "c1" },
                    { "index": 2, "role": "user", "raw": "Normal story input", "chatId": "u2" },
                    { "index": 3, "role": "char", "raw": "Story reply", "chatId": "c3" }
                ]
            }
        }))
        .send()
        .await
        .unwrap();

    let init_entries: Value = client
        .get(format!("{base}/api/ooc/entries?charIndex=0&chatIndex=0"))
        .header("x-risumote-token", token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(init_entries["ok"], true);
    assert_eq!(init_entries["legacyTurns"].as_array().unwrap().len(), 1);

    let saved_manual: Value = client
        .post(format!("{base}/api/ooc/entry/save"))
        .header("x-risumote-token", token)
        .json(&json!({
            "charIndex": 0,
            "chatIndex": 0,
            "title": "Plot rule",
            "answer": "Keep umbrella scene consistent.",
            "includeInContext": true
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(saved_manual["ok"], true);
    assert_eq!(saved_manual["activeCount"], 1);
    let entry_id = saved_manual["entry"]["id"].as_str().unwrap().to_string();

    let ask_res: Value = client
        .post(format!("{base}/api/ooc/ask"))
        .header("x-risumote-token", token)
        .json(&json!({
            "charIndex": 0,
            "chatIndex": 0,
            "question": "When did the rain start?",
            "personaMode": "2"
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(ask_res["ok"], true);
    assert_eq!(
        ask_res["entry"]["answer"],
        "Verified turn 1: Rain started at 21:00."
    );
    assert_eq!(ask_res["entries"].as_array().unwrap().len(), 2);

    let tog_res: Value = client
        .post(format!("{base}/api/ooc/entry/toggle"))
        .header("x-risumote-token", token)
        .json(&json!({ "charIndex": 0, "chatIndex": 0, "all": true, "includeInContext": true }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(tog_res["activeCount"], 2);

    let mig_res: Value = client
        .post(format!("{base}/api/ooc/migrate"))
        .header("x-risumote-token", token)
        .json(&json!({ "charIndex": 0, "chatIndex": 0, "mode": "move", "includeInContext": false }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(mig_res["ok"], true);
    assert_eq!(mig_res["migratedCount"], 1);
    assert_eq!(mig_res["removedCount"], 2);
    assert_eq!(mig_res["legacyTurns"].as_array().unwrap().len(), 0);

    let state_json: Value = client
        .get(format!("{base}/api/state"))
        .header("x-risumote-token", token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(state_json["oocSummary"]["totalCount"], 3);
    assert_eq!(state_json["oocSummary"]["activeCount"], 2);

    let del_res: Value = client
        .post(format!("{base}/api/ooc/entry/delete"))
        .header("x-risumote-token", token)
        .json(&json!({ "charIndex": 0, "chatIndex": 0, "id": entry_id }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(del_res["ok"], true);
    assert_eq!(del_res["entries"].as_array().unwrap().len(), 2);

    handle.abort();
    mock_h.abort();
}

#[tokio::test]
async fn direct_chat_single_two_pass_ooc_redirect_reroll_and_cancel() {
    let dir = temp_test_dir("risumote_p3_chat");
    let _guard = DirCleanup(dir.clone());
    let (mock_base, mock_state, mock_h) = spawn_mock_openai().await;
    let token = "tok-chat";
    let (base, relay_state, handle) =
        spawn_relay(&dir, token, false, make_cfg_for_mock(&mock_base)).await;
    let client = Client::new();

    client
        .post(format!("{base}/api/pc/poll"))
        .header("x-risumote-token", token)
        .json(&json!({
            "snapshot": {
                "charIndex": 0,
                "chatIndex": 0,
                "chatUuid": "chat-d1",
                "charName": "Seoyeon",
                "charContext": {
                    "charId": "cha-d1",
                    "name": "Seoyeon",
                    "desc": "{{char}} smiles.",
                    "personaName": "Minho"
                },
                "messages": [
                    { "index": 0, "role": "user", "raw": "Hello", "chatId": "m0" },
                    { "index": 1, "role": "char", "raw": "Hi!", "chatId": "m1" }
                ]
            }
        }))
        .send()
        .await
        .unwrap();

    // 1) Single-pass direct chat send -> queued append_messages
    let send1: Value = client
        .post(format!("{base}/api/chat/send"))
        .header("x-risumote-token", token)
        .json(&json!({ "charIndex": 0, "chatIndex": 0, "text": "Walk to the cafe" }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(send1["ok"], true);
    assert_eq!(send1["mode"], "direct_router");

    let mut got_cmd = None;
    for _ in 0..40 {
        let poll: Value = client
            .post(format!("{base}/api/pc/poll"))
            .header("x-risumote-token", token)
            .json(&json!({}))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        if poll["command"].is_object() {
            got_cmd = Some(poll["command"].clone());
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    let cmd1 = got_cmd.expect("append_messages command queued");
    assert_eq!(cmd1["type"], "append_messages");
    assert_eq!(cmd1["payload"]["messages"][1]["data"], "Mock direct reply");

    // 2) Two-pass mode with custom preset -> verifies Pass 1 & Pass 2 calls
    client
        .post(format!("{base}/api/presets/custom"))
        .header("x-risumote-token", token)
        .json(&json!({
            "filename": "tp.json",
            "jsonObject": {
                "name": "TwoPass Test",
                "promptTemplate": [
                    { "type": "plain", "role": "system", "text": "System rules" },
                    { "type": "description" },
                    { "type": "chat", "rangeStart": 0, "rangeEnd": "end" }
                ]
            }
        }))
        .send()
        .await
        .unwrap();
    {
        relay_state.config.write().await.direct_pipeline_mode = "two_pass".into();
    }
    mock_state.requests.lock().unwrap().clear();

    client
        .post(format!("{base}/api/chat/send"))
        .header("x-risumote-token", token)
        .json(&json!({ "charIndex": 0, "chatIndex": 0, "text": "Order coffee" }))
        .send()
        .await
        .unwrap();

    let mut got_two_pass_cmd = None;
    for _ in 0..40 {
        let poll: Value = client
            .post(format!("{base}/api/pc/poll"))
            .header("x-risumote-token", token)
            .json(&json!({}))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        if poll["command"].is_object() {
            got_two_pass_cmd = Some(poll["command"].clone());
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    let cmd2 = got_two_pass_cmd.expect("two-pass command queued");
    assert_eq!(
        cmd2["payload"]["messages"][1]["data"],
        "Polished final prose response."
    );
    let captured = mock_state.requests.lock().unwrap().clone();
    assert_eq!(captured.len(), 2);
    assert!(captured[0]["messages"]
        .to_string()
        .contains("[TWO-PASS DRAFT ENGINE"));
    assert!(captured[1]["messages"]
        .to_string()
        .contains("[TWO-PASS EDITORIAL POLISH"));

    // 3) Reroll queues replace_message_with_swipe
    {
        relay_state.config.write().await.direct_pipeline_mode = "single".into();
    }
    let reroll_res: Value = client
        .post(format!("{base}/api/chat/reroll"))
        .header("x-risumote-token", token)
        .json(&json!({ "charIndex": 0, "chatIndex": 0, "msgIndex": 1 }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(reroll_res["ok"], true);
    let mut got_reroll = None;
    for _ in 0..40 {
        let poll: Value = client
            .post(format!("{base}/api/pc/poll"))
            .header("x-risumote-token", token)
            .json(&json!({}))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        if poll["command"].is_object() {
            got_reroll = Some(poll["command"].clone());
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert_eq!(
        got_reroll.expect("reroll cmd")["type"],
        "replace_message_with_swipe"
    );

    // 4) OOC mode redirect via /api/chat/send when toggle_ooc_mode is active
    {
        *mock_state.ooc_mode.lock().unwrap() = true;
        relay_state
            .config
            .write()
            .await
            .remote_toggle_values
            .insert("toggle_ooc_mode".into(), "1".into());
    }
    let ooc_redirect: Value = client
        .post(format!("{base}/api/chat/send"))
        .header("x-risumote-token", token)
        .json(&json!({ "charIndex": 0, "chatIndex": 0, "text": "Summarize scene?" }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(ooc_redirect["ok"], true);
    assert_eq!(ooc_redirect["mode"], "ooc_drawer");
    assert_eq!(ooc_redirect["redirectedToOoc"], true);
    for _ in 0..40 {
        if !relay_state.runtime.read().await.direct_generating {
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    {
        *mock_state.ooc_mode.lock().unwrap() = false;
        relay_state
            .config
            .write()
            .await
            .remote_toggle_values
            .remove("toggle_ooc_mode");
    }

    // 5) Cancel active direct request cleanly
    client
        .post(format!("{base}/api/chat/send"))
        .header("x-risumote-token", token)
        .json(&json!({ "charIndex": 0, "chatIndex": 0, "text": "SLEEP_FOR_CANCEL" }))
        .send()
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(40)).await;
    let cancel_res: Value = client
        .post(format!("{base}/api/chat/cancel"))
        .header("x-risumote-token", token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(cancel_res["ok"], true);
    assert_eq!(cancel_res["cancelled"], true);
    assert_eq!(cancel_res["outcome"], "cancelled");
    assert!(!relay_state.runtime.read().await.direct_generating);

    handle.abort();
    mock_h.abort();
}

#[tokio::test]
async fn chat_journal_rpc_commit_rollback_restore_and_dismiss() {
    let dir = temp_test_dir("risumote_p3_journal");
    let _guard = DirCleanup(dir.clone());
    let (mock_base, _ms, mock_h) = spawn_mock_openai().await;
    let token = "tok-journal";
    let (base, _relay_state, handle) =
        spawn_relay(&dir, token, false, make_cfg_for_mock(&mock_base)).await;
    let client = Client::new();

    let pc_chat = Arc::new(Mutex::new(json!({
        "id": "chat-j1",
        "name": "Room 1",
        "message": [
            { "role": "user", "data": "Hello", "chatId": "m0" },
            { "role": "char", "data": "Hi", "chatId": "m1" }
        ]
    })));
    let rpc_persisted_flag = Arc::new(Mutex::new(false));

    // Initial poll announces PC bridge + catalog + snapshot
    client
        .post(format!("{base}/api/pc/poll"))
        .header("x-risumote-token", token)
        .json(&json!({
            "catalog": {
                "pcActiveCharIndex": -1,
                "characters": [{
                    "index": 0,
                    "chaId": "cha-j1",
                    "name": "Seoyeon",
                    "chats": [{ "index": 0, "id": "chat-j1", "name": "Room 1", "msgCount": 2, "turnCount": 1 }]
                }]
            },
            "snapshot": {
                "charIndex": 0,
                "chatIndex": 0,
                "chatUuid": "chat-j1",
                "charName": "Seoyeon",
                "chatName": "Room 1",
                "totalMessages": 2,
                "charContext": { "charId": "cha-j1", "name": "Seoyeon" },
                "messages": [
                    { "index": 0, "role": "user", "raw": "Hello", "chatId": "m0" },
                    { "index": 1, "role": "char", "raw": "Hi", "chatId": "m1" }
                ]
            }
        }))
        .send()
        .await
        .unwrap();

    // Background PC RPC worker servicing db.getCharacter, db.getChat, db.setChat
    let rpc_base = base.clone();
    let rpc_chat = pc_chat.clone();
    let rpc_flag = rpc_persisted_flag.clone();
    let rpc_worker = tokio::spawn(async move {
        let cli = Client::new();
        loop {
            let wait_res = cli
                .post(format!("{rpc_base}/api/pc/rpc-wait"))
                .header("x-risumote-token", token)
                .json(&json!({ "timeoutMs": 5000 }))
                .send()
                .await;
            let Ok(resp) = wait_res else { break };
            let Ok(v) = resp.json::<Value>().await else {
                break;
            };
            let calls = v["calls"].as_array().cloned().unwrap_or_default();
            for call in calls {
                let id = call["id"].as_str().unwrap_or("").to_string();
                let op = call["op"].as_str().unwrap_or("");
                let result = match op {
                    "db.getCharacter" => json!({ "chaId": "cha-j1", "name": "Seoyeon" }),
                    "db.getChat" => rpc_chat.lock().unwrap().clone(),
                    "db.setChat" => {
                        let new_chat = call["args"][2].clone();
                        *rpc_chat.lock().unwrap() = new_chat;
                        let p = *rpc_flag.lock().unwrap();
                        json!({ "ok": true, "persistedToDisk": p })
                    }
                    _ => Value::Null,
                };
                let _ = cli
                    .post(format!("{rpc_base}/api/pc/rpc-result"))
                    .header("x-risumote-token", token)
                    .json(&json!({ "results": [{ "id": id, "ok": true, "value": result }] }))
                    .send()
                    .await;
            }
        }
    });

    tokio::time::sleep(Duration::from_millis(60)).await;

    // Send turn -> commits 4 messages via RPC (persistedToDisk: false)
    client
        .post(format!("{base}/api/chat/send"))
        .header("x-risumote-token", token)
        .json(&json!({ "charIndex": 0, "chatIndex": 0, "text": "New message" }))
        .send()
        .await
        .unwrap();

    for _ in 0..60 {
        if pc_chat.lock().unwrap()["message"].as_array().unwrap().len() == 4 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(30)).await;
    }
    assert_eq!(
        pc_chat.lock().unwrap()["message"].as_array().unwrap().len(),
        4
    );

    // Wait briefly for recordCommit to complete
    tokio::time::sleep(Duration::from_millis(40)).await;

    // Simulate PC rollback while character is still open on PC (manual dismiss/restore)
    *pc_chat.lock().unwrap() = json!({
        "id": "chat-j1",
        "name": "Room 1",
        "message": [
            { "role": "user", "data": "Hello", "chatId": "m0" },
            { "role": "char", "data": "Hi", "chatId": "m1" }
        ]
    });
    client
        .post(format!("{base}/api/pc/poll"))
        .header("x-risumote-token", token)
        .json(&json!({
            "pcCharIndex": 0,
            "pcCharId": "cha-j1",
            "catalog": {
                "pcActiveCharIndex": 0,
                "characters": [{
                    "index": 0,
                    "chaId": "cha-j1",
                    "name": "Seoyeon",
                    "isPcActive": true,
                    "chats": [{ "index": 0, "id": "chat-j1", "name": "Room 1", "msgCount": 2, "turnCount": 1 }]
                }]
            }
        }))
        .send()
        .await
        .unwrap();

    let st1: Value = client
        .get(format!("{base}/api/chat-journal/status"))
        .header("x-risumote-token", token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(st1["rollbacks"].as_array().unwrap().len(), 1);
    assert_eq!(st1["rollbacks"][0]["missingMessages"], 2);
    let rb_key = st1["rollbacks"][0]["key"].as_str().unwrap().to_string();

    // Test dismiss first
    let dis_res: Value = client
        .post(format!("{base}/api/chat-journal/dismiss"))
        .header("x-risumote-token", token)
        .json(&json!({ "key": rb_key }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(
        dis_res["chatPersistence"]["rollbacks"]
            .as_array()
            .unwrap()
            .len(),
        0
    );

    // Now test explicit restore (force or fresh rollback)
    *rpc_persisted_flag.lock().unwrap() = true;
    let res_restore: Value = client
        .post(format!("{base}/api/chat-journal/restore"))
        .header("x-risumote-token", token)
        .json(&json!({ "key": rb_key }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(res_restore["ok"], true);
    assert_eq!(res_restore["persistedToDisk"], true);
    assert_eq!(
        pc_chat.lock().unwrap()["message"].as_array().unwrap().len(),
        4
    );

    rpc_worker.abort();
    handle.abort();
    mock_h.abort();
}

#[tokio::test]
async fn chat_journal_auto_replay_and_araya_abandoned_timeline_filter() {
    let dir = temp_test_dir("rs_p3_autoreplay");
    let _cleanup = DirCleanup(dir.clone());

    // 1) ARAYA abandoned-timeline filter: dormant records created before the live chain's root turn
    //    must be ignored, while dormant turns created after the live chain's root are still found.
    let storage_path = dir.join(".risumote-plugin-storage.json");
    let araya_fixture = json!({
        "version": 1,
        "fallbackPluginStore": {
            "araya:v1:chats": serde_json::to_string(&json!({
                "chatkey1": { "label": "Kaguya #1", "updatedAt": 6000 }
            })).unwrap(),
            "araya:v1:c:chatkey1:manifest": serde_json::to_string(&json!({
                "chatKey": "chatkey1",
                "updatedAt": 6000,
                "activeChain": ["live_t0"],
                "inheritedIds": [],
                "chunkIds": [0]
            })).unwrap(),
            "araya:v1:c:chatkey1:chunk:0": serde_json::to_string(&json!({
                "chunkId": 0,
                "records": [
                    { "id": "old_t0", "turnIdx": 0, "createdAt": 1000, "rawU": "old0", "rawA": "oldA0", "msgChatIds": ["ou0", "oa0"] },
                    { "id": "old_t1", "turnIdx": 1, "createdAt": 2000, "rawU": "old1", "rawA": "oldA1", "msgChatIds": ["ou1", "oa1"] },
                    { "id": "live_t0", "turnIdx": 0, "createdAt": 5000, "rawU": "new0", "rawA": "newA0", "msgChatIds": ["nu0", "na0"] }
                ]
            })).unwrap()
        }
    });
    std::fs::write(&storage_path, serde_json::to_vec(&araya_fixture).unwrap()).unwrap();
    let only_abandoned = risumote_server::stores::extract_araya_recoverable_chats(&storage_path);
    assert!(
        only_abandoned.is_empty(),
        "abandoned timeline turns created before live root should be ignored: {only_abandoned:?}"
    );

    let araya_fixture_with_real_lost = json!({
        "version": 1,
        "fallbackPluginStore": {
            "araya:v1:chats": serde_json::to_string(&json!({
                "chatkey1": { "label": "Kaguya #1", "updatedAt": 6500 }
            })).unwrap(),
            "araya:v1:c:chatkey1:manifest": serde_json::to_string(&json!({
                "chatKey": "chatkey1",
                "updatedAt": 6500,
                "activeChain": ["live_t0"],
                "inheritedIds": [],
                "chunkIds": [0]
            })).unwrap(),
            "araya:v1:c:chatkey1:chunk:0": serde_json::to_string(&json!({
                "chunkId": 0,
                "records": [
                    { "id": "old_t1", "turnIdx": 1, "createdAt": 2000, "rawU": "old1", "rawA": "oldA1", "msgChatIds": ["ou1", "oa1"] },
                    { "id": "live_t0", "turnIdx": 0, "createdAt": 5000, "rawU": "new0", "rawA": "newA0", "msgChatIds": ["nu0", "na0"] },
                    { "id": "lost_t1", "turnIdx": 1, "createdAt": 6000, "rawU": "new1", "rawA": "newA1", "msgChatIds": ["nu1", "na1"] }
                ]
            })).unwrap()
        }
    });
    std::fs::write(
        &storage_path,
        serde_json::to_vec(&araya_fixture_with_real_lost).unwrap(),
    )
    .unwrap();
    let with_real = risumote_server::stores::extract_araya_recoverable_chats(&storage_path);
    assert_eq!(with_real.len(), 1);
    assert_eq!(with_real[0].turns.len(), 1);
    assert_eq!(with_real[0].turns[0].id, "lost_t1");

    // 2) WAL background auto-replay when PC leaves the character and drops 2 messages
    let (mock_base, _ms, mock_h) = spawn_mock_openai().await;
    let token = "tok-ar-1234";
    let (base, _state, handle) =
        spawn_relay(&dir, token, false, make_cfg_for_mock(&mock_base)).await;
    let client = Client::new();

    let pc_chat = Arc::new(Mutex::new(json!({
        "id": "chat-ar1",
        "name": "Room 1",
        "message": [
            { "role": "user", "data": "Hello", "chatId": "m0" },
            { "role": "char", "data": "Hi", "chatId": "m1" }
        ]
    })));
    let rpc_persisted_flag = Arc::new(Mutex::new(false));
    let poll_payload = json!({
        "catalog": {
            "pcActiveCharIndex": 0,
            "pcActiveChatIndex": 0,
            "characters": [{
                "index": 0,
                "chaId": "cha-ar1",
                "name": "Seoyeon",
                "chats": [{ "index": 0, "id": "chat-ar1", "name": "Room 1", "msgCount": 2, "turnCount": 1 }]
            }]
        },
        "snapshot": {
            "charName": "Seoyeon",
            "charIndex": 0,
            "chatIndex": 0,
            "chatUuid": "chat-ar1",
            "charContext": { "charId": "cha-ar1", "name": "Seoyeon" },
            "messages": [
                { "index": 0, "role": "user", "raw": "Hello", "chatId": "m0" },
                { "index": 1, "role": "char", "raw": "Hi", "chatId": "m1" }
            ]
        }
    });
    client
        .post(format!("{base}/api/pc/poll"))
        .header("x-risumote-token", token)
        .json(&poll_payload)
        .send()
        .await
        .unwrap();

    let rpc_chat = pc_chat.clone();
    let rpc_flag = rpc_persisted_flag.clone();
    let rpc_base = base.clone();
    let rpc_worker = tokio::spawn(async move {
        let cli = Client::new();
        loop {
            let Ok(resp) = cli
                .post(format!("{rpc_base}/api/pc/rpc-wait"))
                .header("x-risumote-token", token)
                .json(&json!({ "timeoutMs": 5000 }))
                .send()
                .await
            else {
                break;
            };
            let Ok(v) = resp.json::<Value>().await else {
                break;
            };
            for call in v["calls"].as_array().cloned().unwrap_or_default() {
                let id = call["id"].as_str().unwrap_or("").to_string();
                let op = call["op"].as_str().unwrap_or("");
                let result = match op {
                    "db.getCharacter" => json!({ "chaId": "cha-ar1", "name": "Seoyeon" }),
                    "db.getChat" => rpc_chat.lock().unwrap().clone(),
                    "db.setChat" => {
                        *rpc_chat.lock().unwrap() = call["args"][2].clone();
                        let p = *rpc_flag.lock().unwrap();
                        json!({ "ok": true, "persistedToDisk": p })
                    }
                    _ => Value::Null,
                };
                let _ = cli
                    .post(format!("{rpc_base}/api/pc/rpc-result"))
                    .header("x-risumote-token", token)
                    .json(&json!({ "results": [{ "id": id, "ok": true, "value": result }] }))
                    .send()
                    .await;
            }
        }
    });
    tokio::time::sleep(Duration::from_millis(60)).await;

    client
        .post(format!("{base}/api/chat/send"))
        .header("x-risumote-token", token)
        .json(&json!({ "charIndex": 0, "chatIndex": 0, "text": "New message" }))
        .send()
        .await
        .unwrap();

    for _ in 0..60 {
        if pc_chat.lock().unwrap()["message"].as_array().unwrap().len() == 4 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(30)).await;
    }
    assert_eq!(
        pc_chat.lock().unwrap()["message"].as_array().unwrap().len(),
        4
    );
    tokio::time::sleep(Duration::from_millis(40)).await;

    // Simulate PC dropping 2 messages after closing the character (pcActiveCharIndex: -1)
    *rpc_persisted_flag.lock().unwrap() = true;
    *pc_chat.lock().unwrap() = json!({
        "id": "chat-ar1",
        "name": "Room 1",
        "message": [
            { "role": "user", "data": "Hello", "chatId": "m0" },
            { "role": "char", "data": "Hi", "chatId": "m1" }
        ]
    });
    client
        .post(format!("{base}/api/pc/poll"))
        .header("x-risumote-token", token)
        .json(&json!({
            "pcCharIndex": -1,
            "pcCharId": "",
            "catalog": {
                "pcActiveCharIndex": -1,
                "characters": [{
                    "index": 0,
                    "chaId": "cha-ar1",
                    "name": "Seoyeon",
                    "isPcActive": false,
                    "chats": [{ "index": 0, "id": "chat-ar1", "name": "Room 1", "msgCount": 2, "turnCount": 1 }]
                }]
            }
        }))
        .send()
        .await
        .unwrap();

    // Auto-replay should restore all 4 messages back to PC in background
    let mut restored_ok = false;
    for _ in 0..80 {
        if pc_chat.lock().unwrap()["message"].as_array().unwrap().len() == 4 {
            let st: Value = client
                .get(format!("{base}/api/chat-journal/status"))
                .header("x-risumote-token", token)
                .send()
                .await
                .unwrap()
                .json()
                .await
                .unwrap();
            if st["rollbacks"].as_array().unwrap().is_empty()
                && st["lastAutoSynced"]["restoredMessages"] == json!(2)
            {
                restored_ok = true;
                break;
            }
        }
        tokio::time::sleep(Duration::from_millis(30)).await;
    }
    assert!(
        restored_ok,
        "expected WAL background auto-replay to restore 2 lost messages"
    );

    rpc_worker.abort();
    handle.abort();
    mock_h.abort();
}

#[tokio::test]
async fn chat_journal_detects_and_restores_missing_branch_without_overwriting_chat0() {
    let dir = temp_test_dir("rs_p3_missing_branch");
    let _cleanup = DirCleanup(dir.clone());
    let (mock_base, _ms, mock_h) = spawn_mock_openai().await;
    let token = "tok-mb-1234";
    let (base, state, handle) =
        spawn_relay(&dir, token, false, make_cfg_for_mock(&mock_base)).await;
    let client = Client::new();

    let pc_char = Arc::new(Mutex::new(json!({
        "chaId": "cha-hb",
        "name": "한봄이",
        "chatPage": 0,
        "chats": [{
            "id": "chat-root",
            "name": "Chat 1",
            "message": [
                { "role": "user", "data": "Root U0", "chatId": "ru0" },
                { "role": "char", "data": "Root A0", "chatId": "ra0" }
            ]
        }]
    })));

    let branch_chat_obj = json!({
        "id": "chat-branch",
        "name": "Chat 1 · 분기 #36 · 분기 #91",
        "message": [
            { "role": "user", "data": "Root U0", "chatId": "ru0" },
            { "role": "char", "data": "Root A0", "chatId": "ra0" },
            { "role": "user", "data": "Branch U1", "chatId": "bu1" },
            { "role": "char", "data": "Branch A1", "chatId": "ba1" }
        ]
    });

    // Seed unpersisted branch entry in chat_journal whose chatIndex was 0 (due to unshift)
    // while PC catalog only holds chat-root at chats[0].
    let branch_catalog = json!({
        "characters": [{
            "index": 0,
            "chaId": "cha-hb",
            "name": "한봄이",
            "isPcActive": true,
            "chats": [{ "index": 0, "id": "chat-branch", "name": "Chat 1 · 분기 #36 · 분기 #91", "msgCount": 4, "turnCount": 2 }]
        }]
    });
    let seeded = {
        let mut j = state.chat_journal.write().await;
        j.record_commit(
            0,
            0,
            &branch_catalog,
            None,
            None,
            &branch_chat_obj,
            "direct_chat",
            Some(&json!({ "persistedToDisk": false })),
        )
        .expect("seed branch entry")
    };
    assert!(!seeded.pc_persisted);

    // Spawn mock PC bridge RPC worker supporting db.getCharacter / db.setCharacter / db.getChat / db.setChat
    let rpc_char = pc_char.clone();
    let rpc_set_chat_calls = Arc::new(Mutex::new(0usize));
    let rpc_set_chat_cnt = rpc_set_chat_calls.clone();
    let rpc_base = base.clone();
    let rpc_worker = tokio::spawn(async move {
        let cli = Client::new();
        loop {
            let Ok(resp) = cli
                .post(format!("{rpc_base}/api/pc/rpc-wait"))
                .header("x-risumote-token", token)
                .json(&json!({ "timeoutMs": 5000 }))
                .send()
                .await
            else {
                break;
            };
            let Ok(v) = resp.json::<Value>().await else {
                break;
            };
            for call in v["calls"].as_array().cloned().unwrap_or_default() {
                let id = call["id"].as_str().unwrap_or("").to_string();
                let op = call["op"].as_str().unwrap_or("");
                let result = match op {
                    "db.getCharacter" => rpc_char.lock().unwrap().clone(),
                    "db.setCharacter" => {
                        *rpc_char.lock().unwrap() = call["args"][1].clone();
                        json!({ "ok": true, "persistedToDisk": true })
                    }
                    "db.getChat" => {
                        let chi = call["args"][1].as_u64().unwrap_or(0) as usize;
                        rpc_char.lock().unwrap()["chats"][chi].clone()
                    }
                    "db.setChat" => {
                        *rpc_set_chat_cnt.lock().unwrap() += 1;
                        let chi = call["args"][1].as_u64().unwrap_or(0) as usize;
                        let mut guard = rpc_char.lock().unwrap();
                        if let Some(arr) = guard["chats"].as_array_mut() {
                            if chi < arr.len() {
                                arr[chi] = call["args"][2].clone();
                            }
                        }
                        json!({ "ok": true, "persistedToDisk": true })
                    }
                    _ => Value::Null,
                };
                let _ = cli
                    .post(format!("{rpc_base}/api/pc/rpc-result"))
                    .header("x-risumote-token", token)
                    .json(&json!({ "results": [{ "id": id, "ok": true, "value": result }] }))
                    .send()
                    .await;
            }
        }
    });
    tokio::time::sleep(Duration::from_millis(60)).await;

    // Poll PC where 한봄이 is active (`pcActiveCharIndex: 0`), so auto-replay holds off
    // while chat-root sits at chats[0] and chat-branch is missing from PC catalog.
    client
        .post(format!("{base}/api/pc/poll"))
        .header("x-risumote-token", token)
        .json(&json!({
            "pcCharIndex": 0,
            "pcCharId": "cha-hb",
            "catalog": {
                "pcActiveCharIndex": 0,
                "pcActiveChatIndex": 0,
                "characters": [{
                    "index": 0,
                    "chaId": "cha-hb",
                    "name": "한봄이",
                    "isPcActive": true,
                    "chats": [{ "index": 0, "id": "chat-root", "name": "Chat 1", "msgCount": 2, "turnCount": 1 }]
                }]
            },
            "snapshot": {
                "charName": "한봄이",
                "charIndex": 0,
                "chatIndex": 0,
                "chatUuid": "chat-root",
                "charContext": { "charId": "cha-hb", "name": "한봄이" },
                "messages": [
                    { "index": 0, "role": "user", "raw": "Root U0", "chatId": "ru0" },
                    { "index": 1, "role": "char", "raw": "Root A0", "chatId": "ra0" }
                ]
            }
        }))
        .send()
        .await
        .unwrap();

    // Status endpoint must report missingChat: true rather than confusing chat-branch with chat-root
    let st: Value = client
        .get(format!("{base}/api/chat-journal/status"))
        .header("x-risumote-token", token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let rbs = st["rollbacks"].as_array().unwrap();
    assert_eq!(
        rbs.len(),
        1,
        "expected 1 missing branch rollback, got: {st}"
    );
    assert_eq!(rbs[0]["key"], json!(seeded.key));
    assert_eq!(rbs[0]["missingChat"], json!(true));
    assert_eq!(rbs[0]["chatIndex"], json!(-1));

    // Manual restore must re-insert chat-branch as chats[1] via db.setCharacter WITHOUT touching chat-root at chats[0]
    let res: Value = client
        .post(format!("{base}/api/chat-journal/restore"))
        .header("x-risumote-token", token)
        .json(&json!({ "key": seeded.key }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(res["ok"], json!(true), "restore failed: {res}");
    assert_eq!(res["chatIndex"], json!(1));
    assert_eq!(
        *rpc_set_chat_calls.lock().unwrap(),
        0,
        "must not overwrite chats[0]"
    );

    let final_char = pc_char.lock().unwrap().clone();
    let chats = final_char["chats"].as_array().unwrap();
    assert_eq!(chats.len(), 2);
    assert_eq!(chats[0]["id"], json!("chat-root"));
    assert_eq!(chats[0]["message"].as_array().unwrap().len(), 2);
    assert_eq!(chats[1]["id"], json!("chat-branch"));
    assert_eq!(chats[1]["message"].as_array().unwrap().len(), 4);

    rpc_worker.abort();
    handle.abort();
    mock_h.abort();
}

#[tokio::test]
async fn chat_journal_araya_post_rollback_filter_and_truncate_dismiss() {
    let dir = temp_test_dir("rs_p3_araya_rollback");
    let _cleanup = DirCleanup(dir.clone());

    // 1) Continued timeline after rollback: live_t0 (ts=1000), live_t1_new (ts=5000)
    //    vs dormant_t2 (ts=3000) -> dormant_t2 is older than live_max_created_at (5000) -> 0 false positives.
    let storage_path = dir.join(".risumote-plugin-storage.json");
    let continued_fixture = json!({
        "version": 1,
        "fallbackPluginStore": {
            "araya:v1:chats": serde_json::to_string(&json!({
                "ck_hb": { "label": "한봄이 #3", "updatedAt": 5500 }
            })).unwrap(),
            "araya:v1:c:ck_hb:manifest": serde_json::to_string(&json!({
                "chatKey": "ck_hb",
                "updatedAt": 5500,
                "activeChain": ["live_t0", "live_t1_new"],
                "inheritedIds": [],
                "chunkIds": [0]
            })).unwrap(),
            "araya:v1:c:ck_hb:chunk:0": serde_json::to_string(&json!({
                "chunkId": 0,
                "records": [
                    { "id": "live_t0", "turnIdx": 0, "createdAt": 1000, "rawU": "u0", "rawA": "a0", "msgChatIds": ["u0", "a0"] },
                    { "id": "dormant_t2", "turnIdx": 2, "createdAt": 3000, "rawU": "old_u2", "rawA": "old_a2", "msgChatIds": ["ou2", "oa2"] },
                    { "id": "live_t1_new", "turnIdx": 1, "createdAt": 5000, "rawU": "new_u1", "rawA": "new_a1", "msgChatIds": ["nu1", "na1"] }
                ]
            })).unwrap()
        }
    });
    std::fs::write(
        &storage_path,
        serde_json::to_vec(&continued_fixture).unwrap(),
    )
    .unwrap();
    let res = risumote_server::stores::extract_araya_recoverable_chats(&storage_path);
    assert!(
        res.is_empty(),
        "dormant turn older than live_max_created_at must be filtered out: {res:?}"
    );

    // 2) Dormant turn newer than live_max_created_at (freshly truncated, before continuing)
    //    must be dismissed immediately by POST /api/command truncate_chat.
    let fresh_truncate_fixture = json!({
        "version": 1,
        "fallbackPluginStore": {
            "araya:v1:chats": serde_json::to_string(&json!({
                "ck_hb": { "label": "한봄이 #3", "updatedAt": 6000 }
            })).unwrap(),
            "araya:v1:c:ck_hb:manifest": serde_json::to_string(&json!({
                "chatKey": "ck_hb",
                "updatedAt": 6000,
                "activeChain": ["live_t0"],
                "inheritedIds": [],
                "chunkIds": [0]
            })).unwrap(),
            "araya:v1:c:ck_hb:chunk:0": serde_json::to_string(&json!({
                "chunkId": 0,
                "records": [
                    { "id": "live_t0", "turnIdx": 0, "createdAt": 1000, "rawU": "u0", "rawA": "a0", "msgChatIds": ["u0", "a0"] },
                    { "id": "dormant_t1", "turnIdx": 1, "createdAt": 4000, "rawU": "ou1", "rawA": "oa1", "msgChatIds": ["ou1", "oa1"] }
                ]
            })).unwrap()
        }
    });
    std::fs::write(
        &storage_path,
        serde_json::to_vec(&fresh_truncate_fixture).unwrap(),
    )
    .unwrap();

    let (mock_base, _ms, mock_h) = spawn_mock_openai().await;
    let token = "tok-araya-trunc";
    let (base, _state, handle) =
        spawn_relay(&dir, token, false, make_cfg_for_mock(&mock_base)).await;
    let client = Client::new();

    client
        .post(format!("{base}/api/pc/poll"))
        .header("x-risumote-token", token)
        .json(&json!({
            "catalog": {
                "pcActiveCharIndex": -1,
                "characters": [{
                    "index": 0,
                    "chaId": "cha-hb",
                    "name": "한봄이",
                    "chats": [{ "index": 0, "id": "chat-hb", "name": "Chat 1", "msgCount": 2, "turnCount": 1 }]
                }]
            },
            "snapshot": {
                "charName": "한봄이",
                "charIndex": 0,
                "chatIndex": 0,
                "chatUuid": "chat-hb",
                "charContext": { "charId": "cha-hb", "name": "한봄이" },
                "messages": [
                    { "index": 0, "role": "user", "raw": "u0", "chatId": "u0" },
                    { "index": 1, "role": "char", "raw": "a0", "chatId": "a0" },
                    { "index": 2, "role": "user", "raw": "u1", "chatId": "u1" },
                    { "index": 3, "role": "char", "raw": "a1", "chatId": "a1" }
                ]
            }
        }))
        .send()
        .await
        .unwrap();

    let st_before: Value = client
        .get(format!("{base}/api/chat-journal/status"))
        .header("x-risumote-token", token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(st_before["arayaRecoverable"].as_array().unwrap().len(), 1);

    let trunc_resp = client
        .post(format!("{base}/api/command"))
        .header("x-risumote-token", token)
        .json(&json!({
            "type": "truncate_chat",
            "payload": { "charIndex": 0, "chatIndex": 0, "msgIndex": 1, "msgChatId": "a0" }
        }))
        .send()
        .await
        .unwrap();
    assert!(trunc_resp.status().is_success());

    let st_after: Value = client
        .get(format!("{base}/api/chat-journal/status"))
        .header("x-risumote-token", token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(
        st_after["arayaRecoverable"].as_array().unwrap().is_empty(),
        "truncate_chat must dismiss ARAYA recoverable turns for the character: {st_after}"
    );

    handle.abort();
    mock_h.abort();
}

#[tokio::test]
async fn chat_journal_boot_rpc_race_and_sequential_multi_branch_autoreplay() {
    let dir = temp_test_dir("rs_p3_seq_replay");
    let _cleanup = DirCleanup(dir.clone());
    let (mock_base, _ms, mock_h) = spawn_mock_openai().await;
    let token = "tok-seq-1234";
    let (base, state, handle) =
        spawn_relay(&dir, token, false, make_cfg_for_mock(&mock_base)).await;
    let client = Client::new();

    // Seed two unpersisted missing branches on the same character (cha-seq)
    let seed_cat = json!({
        "characters": [{
            "index": 0,
            "chaId": "cha-seq",
            "name": "MultiBot",
            "chats": [
                { "index": 0, "id": "b1", "name": "Branch 1", "msgCount": 2, "turnCount": 1 },
                { "index": 1, "id": "b2", "name": "Branch 2", "msgCount": 2, "turnCount": 1 }
            ]
        }]
    });
    let b1 = json!({
        "id": "b1",
        "name": "Branch 1",
        "message": [
            { "role": "user", "data": "B1 U", "chatId": "b1u" },
            { "role": "char", "data": "B1 A", "chatId": "b1a" }
        ]
    });
    let b2 = json!({
        "id": "b2",
        "name": "Branch 2",
        "message": [
            { "role": "user", "data": "B2 U", "chatId": "b2u" },
            { "role": "char", "data": "B2 A", "chatId": "b2a" }
        ]
    });
    {
        let mut j = state.chat_journal.write().await;
        j.record_commit(
            0,
            0,
            &seed_cat,
            None,
            None,
            &b1,
            "branch_chat",
            Some(&json!({ "persistedToDisk": false })),
        );
        j.record_commit(
            0,
            1,
            &seed_cat,
            None,
            None,
            &b2,
            "branch_chat",
            Some(&json!({ "persistedToDisk": false })),
        );
    }

    // 1) Poll FIRST before rpc-wait has connected (simulating PC boot race).
    //    PC only has root chat at chats[0].
    client
        .post(format!("{base}/api/pc/poll"))
        .header("x-risumote-token", token)
        .json(&json!({
            "pcCharIndex": -1,
            "pcCharId": "",
            "catalog": {
                "pcActiveCharIndex": -1,
                "characters": [{
                    "index": 0,
                    "chaId": "cha-seq",
                    "name": "MultiBot",
                    "isPcActive": false,
                    "chats": [{ "index": 0, "id": "root", "name": "Chat 1", "msgCount": 2, "turnCount": 1 }]
                }]
            }
        }))
        .send()
        .await
        .unwrap();

    // 2) Now start RPC worker (first POST /api/pc/rpc-wait).
    //    post_pc_rpc_wait must trigger flush_pending_auto_replays and restore b1 & b2 sequentially.
    let pc_char = Arc::new(Mutex::new(json!({
        "chaId": "cha-seq",
        "name": "MultiBot",
        "chatPage": 0,
        "chats": [{
            "id": "root",
            "name": "Chat 1",
            "message": [
                { "role": "user", "data": "R U", "chatId": "ru" },
                { "role": "char", "data": "R A", "chatId": "ra" }
            ]
        }]
    })));
    let rpc_char = pc_char.clone();
    let rpc_base = base.clone();
    let rpc_worker = tokio::spawn(async move {
        let cli = Client::new();
        loop {
            let Ok(resp) = cli
                .post(format!("{rpc_base}/api/pc/rpc-wait"))
                .header("x-risumote-token", token)
                .json(&json!({ "timeoutMs": 5000 }))
                .send()
                .await
            else {
                break;
            };
            let Ok(v) = resp.json::<Value>().await else {
                break;
            };
            for call in v["calls"].as_array().cloned().unwrap_or_default() {
                let id = call["id"].as_str().unwrap_or("").to_string();
                let op = call["op"].as_str().unwrap_or("");
                let result = match op {
                    "db.getCharacter" => rpc_char.lock().unwrap().clone(),
                    "db.setCharacter" => {
                        *rpc_char.lock().unwrap() = call["args"][1].clone();
                        json!({ "ok": true, "persistedToDisk": true })
                    }
                    "db.getChat" => {
                        let chi = call["args"][1].as_u64().unwrap_or(0) as usize;
                        rpc_char.lock().unwrap()["chats"][chi].clone()
                    }
                    _ => Value::Null,
                };
                let _ = cli
                    .post(format!("{rpc_base}/api/pc/rpc-result"))
                    .header("x-risumote-token", token)
                    .json(&json!({ "results": [{ "id": id, "ok": true, "value": result }] }))
                    .send()
                    .await;
            }
        }
    });

    let mut both_restored = false;
    for _ in 0..80 {
        let len = pc_char.lock().unwrap()["chats"].as_array().unwrap().len();
        if len == 3 {
            both_restored = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(30)).await;
    }
    assert!(
        both_restored,
        "expected both missing branches to be sequentially restored without clobbering"
    );
    let final_chats = pc_char.lock().unwrap()["chats"].as_array().unwrap().clone();
    let ids: Vec<&str> = final_chats
        .iter()
        .filter_map(|c| c["id"].as_str())
        .collect();
    assert_eq!(ids.len(), 3);
    assert!(ids.contains(&"root"));
    assert!(ids.contains(&"b1"));
    assert!(ids.contains(&"b2"));

    rpc_worker.abort();
    handle.abort();
    mock_h.abort();
}

#[tokio::test]
async fn chat_journal_synthetic_id_matching_journal_commits_and_eviction() {
    let dir = temp_test_dir("rs_p3_synth_evict");
    let _cleanup = DirCleanup(dir.clone());
    let (mock_base, _ms, mock_h) = spawn_mock_openai().await;
    let token = "tok-synth-1234";
    let (base, state, handle) =
        spawn_relay(&dir, token, false, make_cfg_for_mock(&mock_base)).await;
    let client = Client::new();

    assert!(!risumote_server::stores::is_explicit_chat_uuid(
        "rs-chat-cha1-0"
    ));
    assert!(!risumote_server::stores::is_explicit_chat_uuid("0"));
    assert!(risumote_server::stores::is_explicit_chat_uuid(
        "004cb17c-34a5-4ecf-a237-efec25fe97cb"
    ));

    // Seed journal entry with synthetic rs-chat-* id and verify reconciliation matches catalog id="0" without missingChat
    let legacy_cat = json!({
        "characters": [{
            "index": 0,
            "chaId": "cha-legacy",
            "name": "LegacyBot",
            "chats": [{ "index": 0, "id": "0", "name": "Chat 1", "msgCount": 2, "turnCount": 1 }]
        }]
    });
    {
        let mut j = state.chat_journal.write().await;
        j.record_commit(
            0,
            0,
            &legacy_cat,
            None,
            None,
            &json!({
                "id": "rs-chat-cha_legacy-0",
                "name": "Chat 1",
                "message": [
                    { "role": "user", "data": "hi", "chatId": "m0" },
                    { "role": "char", "data": "hello", "chatId": "m1" }
                ]
            }),
            "direct_chat",
            Some(&json!({ "persistedToDisk": false })),
        );
        j.reconcile_with_pc(&legacy_cat, None, Some(-1), Some(""), None, None);
        assert!(
            j.rollbacks_by_key.is_empty(),
            "synthetic rs-chat-* must match legacy index chat without missingChat: {:?}",
            j.rollbacks_by_key
        );
    }

    // Verify journalCommits in POST /api/pc/poll persists branch_chat into ChatJournalStore
    let poll_resp = client
        .post(format!("{base}/api/pc/poll"))
        .header("x-risumote-token", token)
        .json(&json!({
            "pcCharIndex": -1,
            "pcCharId": "",
            "catalog": {
                "pcActiveCharIndex": -1,
                "characters": [{
                    "index": 0,
                    "chaId": "cha-legacy",
                    "name": "LegacyBot",
                    "chats": [
                        { "index": 0, "id": "branch-uuid-1", "name": "Chat 1 · 분기 #2", "msgCount": 2, "turnCount": 1 },
                        { "index": 1, "id": "0", "name": "Chat 1", "msgCount": 2, "turnCount": 1 }
                    ]
                }]
            },
            "journalCommits": [{
                "charIndex": 0,
                "chatIndex": 0,
                "chaId": "cha-legacy",
                "charName": "LegacyBot",
                "persistedToDisk": false,
                "source": "branch_chat",
                "chatObj": {
                    "id": "branch-uuid-1",
                    "name": "Chat 1 · 분기 #2",
                    "message": [
                        { "role": "user", "data": "hi", "chatId": "m0" },
                        { "role": "char", "data": "hello", "chatId": "m1" }
                    ]
                }
            }]
        }))
        .send()
        .await
        .unwrap();
    assert!(poll_resp.status().is_success());
    {
        let j = state.chat_journal.read().await;
        let entry = j
            .get_entry("cha-legacy::branch-uuid-1")
            .expect("branch_chat journalCommit must be persisted");
        assert_eq!(entry.source, "branch_chat");
        assert!(!entry.pc_persisted);
    }

    // Verify eviction prefers keeping pc_persisted == false entries when exceeding 120 entries
    {
        let mut j = state.chat_journal.write().await;
        for i in 0..130 {
            let cid = format!("cha-evict-{i}");
            let chid = format!("chat-evict-{i}");
            let persisted = i >= 10; // first 10 are unpersisted
            let cat = json!({
                "characters": [{
                    "index": 0,
                    "chaId": cid,
                    "name": "EvictBot",
                    "chats": [{ "index": 0, "id": chid, "name": "Chat 1", "msgCount": 1, "turnCount": 0 }]
                }]
            });
            j.record_commit(
                0,
                0,
                &cat,
                None,
                None,
                &json!({ "id": chid, "name": "Chat 1", "message": [{ "role": "user", "data": "x" }] }),
                "test_evict",
                Some(&json!({ "persistedToDisk": persisted })),
            );
        }
        for i in 0..10 {
            let key = format!("cha-evict-{i}::chat-evict-{i}");
            assert!(
                j.get_entry(&key).is_some(),
                "unpersisted entry {key} must not be evicted before persisted entries"
            );
        }
    }

    handle.abort();
    mock_h.abort();
}

#[tokio::test]
async fn direct_guards_toggle_disables_two_pass_and_output_sanitizers_for_risuai_parity() {
    let dir = temp_test_dir("risumote_p3_guards_toggle");
    let _guard = DirCleanup(dir.clone());
    let (mock_base, mock_state, mock_h) = spawn_mock_openai().await;
    let token = "tok-guards-toggle";
    let (base, _relay_state, handle) =
        spawn_relay(&dir, token, false, make_cfg_for_mock(&mock_base)).await;
    let client = Client::new();

    // Default config exposes directGuardsEnabled = true
    let initial_cfg: Value = client
        .get(format!("{base}/api/router/config"))
        .header("x-risumote-token", token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(initial_cfg["directGuardsEnabled"], true);

    // Disable guards + enable two_pass to verify guards-off forces single-pass & skips output sanitizers
    let updated_cfg: Value = client
        .post(format!("{base}/api/router/config"))
        .header("x-risumote-token", token)
        .json(&json!({
            "directPipelineMode": "two_pass",
            "directGuardsEnabled": false
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(updated_cfg["directPipelineMode"], "two_pass");
    assert_eq!(updated_cfg["directGuardsEnabled"], false);

    // Register a custom preset + snapshot
    client
        .post(format!("{base}/api/presets/custom"))
        .header("x-risumote-token", token)
        .json(&json!({
            "filename": "vanilla.json",
            "jsonObject": {
                "name": "Vanilla Parity Preset",
                "promptTemplate": [
                    { "type": "plain", "role": "system", "text": "System rules" },
                    { "type": "description" },
                    { "type": "chat", "rangeStart": 0, "rangeEnd": "end" }
                ]
            }
        }))
        .send()
        .await
        .unwrap();

    client
        .post(format!("{base}/api/pc/poll"))
        .header("x-risumote-token", token)
        .json(&json!({
            "snapshot": {
                "charIndex": 0,
                "chatIndex": 0,
                "chatUuid": "chat-guards-off",
                "charName": "Seoyeon",
                "charContext": {
                    "charId": "cha-guards-off",
                    "name": "Seoyeon",
                    "desc": "{{char}} smiles.",
                    "personaName": "Minho"
                },
                "messages": [
                    { "index": 0, "role": "user", "raw": "Hello", "chatId": "m0" }
                ]
            }
        }))
        .send()
        .await
        .unwrap();

    *mock_state.raw_override.lock().unwrap() = Some("1 번째로 문을 열었다.".to_string());
    mock_state.requests.lock().unwrap().clear();

    client
        .post(format!("{base}/api/chat/send"))
        .header("x-risumote-token", token)
        .json(&json!({ "charIndex": 0, "chatIndex": 0, "text": "Open the door" }))
        .send()
        .await
        .unwrap();

    let mut got_cmd = None;
    for _ in 0..40 {
        let poll: Value = client
            .post(format!("{base}/api/pc/poll"))
            .header("x-risumote-token", token)
            .json(&json!({}))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        if poll["command"].is_object() {
            got_cmd = Some(poll["command"].clone());
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    let cmd = got_cmd.expect("append_messages command queued");
    // Must NOT apply normalize_after_request_counter_spacing ("1 번째" -> "1번째") when guards are OFF
    assert_eq!(
        cmd["payload"]["messages"][1]["data"],
        "1 번째로 문을 열었다."
    );
    // Must perform only 1 LLM call (bypassing Pass 1/Pass 2 even though directPipelineMode == "two_pass")
    let captured = mock_state.requests.lock().unwrap().clone();
    assert_eq!(captured.len(), 1);
    assert!(!captured[0]["messages"]
        .to_string()
        .contains("[TWO-PASS DRAFT ENGINE"));

    handle.abort();
    mock_h.abort();
}
