use std::net::SocketAddr;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::post;
use axum::{Json, Router};
use reqwest::Client;
use risumote_core::config::{ModelProfile, RelayConfig};
use risumote_plugins::compute_plugin_script_sig;
use risumote_server::{build_router, AppState, ServerOptions};
use serde_json::{json, Value};

fn temp_test_dir(prefix: &str) -> std::path::PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("{prefix}_{}_{}", std::process::id(), nanos));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

struct DirCleanup(std::path::PathBuf);
impl Drop for DirCleanup {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

async fn spawn_relay(
    root_dir: &Path,
    token: &str,
    cfg: RelayConfig,
) -> (String, Arc<AppState>, tokio::task::JoinHandle<()>) {
    let state = AppState::new(ServerOptions {
        root_dir: root_dir.to_path_buf(),
        port: 8787,
        token: token.to_string(),
        persist_disabled: false,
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
struct MockLlmState {
    requests: Mutex<Vec<Value>>,
}

async fn spawn_mock_openai(
    reply_text: &'static str,
) -> (String, Arc<MockLlmState>, tokio::task::JoinHandle<()>) {
    let mstate = Arc::new(MockLlmState::default());

    async fn handle(
        State((ms, txt)): State<(Arc<MockLlmState>, &'static str)>,
        Json(v): Json<Value>,
    ) -> Json<Value> {
        ms.requests.lock().unwrap().push(v.clone());
        Json(json!({
            "id": "chatcmpl-p6",
            "model": v["model"].as_str().unwrap_or("mock-model"),
            "choices": [{ "message": { "role": "assistant", "content": txt } }],
            "usage": { "prompt_tokens": 12, "completion_tokens": 8, "total_tokens": 20 }
        }))
    }

    let app = Router::new()
        .route("/v1/chat/completions", post(handle))
        .route("/chat/completions", post(handle))
        .with_state((mstate.clone(), reply_text));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let handle_srv = tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    (format!("http://{addr}"), mstate, handle_srv)
}

#[derive(Default)]
struct MockPcState {
    char_obj: Mutex<Value>,
    chat_obj: Mutex<Value>,
    pc_plugins: Mutex<Vec<Value>>,
    kv_store: Mutex<std::collections::HashMap<String, Value>>,
    reload_calls: AtomicUsize,
}

fn spawn_pc_rpc_worker(
    base: String,
    token: &'static str,
    db: Arc<MockPcState>,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let cli = Client::new();
        loop {
            let Ok(resp) = cli
                .post(format!("{base}/api/pc/rpc-wait"))
                .header("x-risumote-token", token)
                .json(&json!({ "timeoutMs": 5000 }))
                .send()
                .await
            else {
                break;
            };
            let Ok(v) = resp.json::<Value>().await else {
                tokio::time::sleep(Duration::from_millis(20)).await;
                continue;
            };
            let Some(calls) = v.get("calls").and_then(Value::as_array) else {
                continue;
            };
            for c in calls {
                let id = c
                    .get("id")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                let method = c
                    .get("op")
                    .or_else(|| c.get("method"))
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let args = c
                    .get("args")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                let result = match method {
                    "db.getCharacter" => db.char_obj.lock().unwrap().clone(),
                    "db.getChat" => db.chat_obj.lock().unwrap().clone(),
                    "db.setChat" => {
                        if let Some(chat) = args.get(2) {
                            *db.chat_obj.lock().unwrap() = chat.clone();
                        }
                        json!(true)
                    }
                    "db.listPluginsMeta" => {
                        let list = db.pc_plugins.lock().unwrap().clone();
                        let metas: Vec<Value> = list
                            .into_iter()
                            .map(|p| {
                                let script = p["script"].as_str().unwrap_or("");
                                json!({
                                    "name": p["name"],
                                    "displayName": p["displayName"],
                                    "version": p["version"],
                                    "scriptLen": script.encode_utf16().count(),
                                    "scriptSig": compute_plugin_script_sig(script),
                                    "realArg": p.get("realArg").cloned().unwrap_or_else(|| json!({})),
                                    "enabled": p.get("enabled").and_then(Value::as_bool).unwrap_or(true),
                                })
                            })
                            .collect();
                        Value::Array(metas)
                    }
                    "db.getPluginScriptChunk" => {
                        let name = args.first().and_then(Value::as_str).unwrap_or("");
                        let offset = args.get(1).and_then(Value::as_u64).unwrap_or(0) as usize;
                        let max_chars = args.get(2).and_then(Value::as_u64).unwrap_or(100) as usize;
                        let list = db.pc_plugins.lock().unwrap();
                        if let Some(p) = list.iter().find(|p| p["name"].as_str() == Some(name)) {
                            let script = p["script"].as_str().unwrap_or("");
                            let units: Vec<u16> = script.encode_utf16().collect();
                            let total_len = units.len();
                            let end = (offset + max_chars).min(total_len);
                            let chunk = if offset < total_len {
                                String::from_utf16_lossy(&units[offset..end])
                            } else {
                                String::new()
                            };
                            json!({
                                "chunk": chunk,
                                "eof": end >= total_len,
                                "totalLen": total_len,
                            })
                        } else {
                            json!({ "chunk": "", "eof": true, "totalLen": 0 })
                        }
                    }
                    "db.reloadPcPlugins" => {
                        db.reload_calls.fetch_add(1, Ordering::SeqCst);
                        json!(true)
                    }
                    "pluginStorage.setItem"
                    | "localPluginStorage.setItem"
                    | "safeLocalStorage.setItem" => {
                        let k = args
                            .first()
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string();
                        let val = args.get(1).cloned().unwrap_or(Value::Null);
                        if !k.is_empty() {
                            db.kv_store
                                .lock()
                                .unwrap()
                                .insert(format!("{method}:{k}"), val.clone());
                            if let Some(bare) = k.strip_prefix("") {
                                db.kv_store
                                    .lock()
                                    .unwrap()
                                    .insert(format!("kv:{}", bare), val);
                            }
                        }
                        json!(true)
                    }
                    "pluginStorage.getItem"
                    | "localPluginStorage.getItem"
                    | "safeLocalStorage.getItem" => {
                        let k = args.first().and_then(Value::as_str).unwrap_or("");
                        db.kv_store
                            .lock()
                            .unwrap()
                            .get(&format!("kv:{k}"))
                            .cloned()
                            .unwrap_or(Value::Null)
                    }
                    "pluginStorage.getMany"
                    | "localPluginStorage.getMany"
                    | "safeLocalStorage.getMany" => {
                        let keys = args
                            .first()
                            .and_then(Value::as_array)
                            .cloned()
                            .unwrap_or_default();
                        let kv = db.kv_store.lock().unwrap();
                        let mut m = serde_json::Map::new();
                        for k_v in keys {
                            if let Some(k) = k_v.as_str() {
                                if let Some(v) = kv.get(&format!("kv:{k}")) {
                                    m.insert(k.to_string(), v.clone());
                                }
                            }
                        }
                        Value::Object(m)
                    }
                    _ => Value::Null,
                };
                let _ = cli
                    .post(format!("{base}/api/pc/rpc-result"))
                    .header("x-risumote-token", token)
                    .json(&json!({ "results": [{ "id": id, "ok": true, "value": result }] }))
                    .send()
                    .await;
            }
        }
    })
}

async fn poll_pc(cli: &Client, base: &str, token: &str) {
    cli.post(format!("{base}/api/pc/poll"))
        .header("x-risumote-token", token)
        .json(&json!({
            "catalog": {
                "pcActiveCharIndex": 0,
                "characters": [{
                    "index": 0,
                    "chaId": "c0",
                    "name": "Aria",
                    "chats": [{ "index": 0, "id": "ch0", "name": "Room", "msgCount": 1 }]
                }]
            },
            "snapshot": {
                "isPcActive": true,
                "charIndex": 0,
                "chatIndex": 0,
                "chatUuid": "ch0",
                "charName": "Aria",
                "totalMessages": 1,
                "charContext": { "charId": "c0", "name": "Aria" },
                "messages": [{
                    "index": 0,
                    "role": "char",
                    "raw": "Initial raw greeting",
                    "html": "Initial raw greeting",
                    "chatId": "m0"
                }]
            }
        }))
        .send()
        .await
        .unwrap();
}

#[tokio::test]
async fn plugins_crud_settings_and_pc_chunked_sync() {
    let dir = temp_test_dir("rs_p6_crud");
    let _cleanup = DirCleanup(dir.clone());
    let token = "tok-p6-crud";
    let (base, state, h_srv) = spawn_relay(&dir, token, RelayConfig::default()).await;
    let cli = Client::new();

    let pc_script = r#"//@name pc_chunked
//@display-name PC Chunked Plugin
//@api 3.0
//@version 2.1.0
(async () => {
  await risuai.pluginStorage.setItem('booted', 'pc_yes');
})();
"#;
    let db = Arc::new(MockPcState {
        char_obj: Mutex::new(json!({ "chaId": "c0", "name": "Aria" })),
        chat_obj: Mutex::new(json!({ "id": "ch0", "message": [] })),
        pc_plugins: Mutex::new(vec![json!({
            "name": "pc_chunked",
            "displayName": "PC Chunked Plugin",
            "version": "2.1.0",
            "script": pc_script,
            "enabled": true,
            "realArg": {},
        })]),
        kv_store: Mutex::new(Default::default()),
        reload_calls: AtomicUsize::new(0),
    });

    poll_pc(&cli, &base, token).await;
    let h_rpc = spawn_pc_rpc_worker(base.clone(), token, db.clone());
    tokio::time::sleep(Duration::from_millis(80)).await;

    // Chunked PC sync (also triggered on first connect or explicitly via endpoint)
    let sync_res: Value = cli
        .post(format!("{base}/api/plugins/sync-pc"))
        .header("x-risumote-token", token)
        .json(&json!({}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(sync_res["ok"], true);
    let synced_plugins = sync_res["plugins"].as_array().unwrap();
    assert!(synced_plugins
        .iter()
        .any(|p| p["name"] == "pc_chunked" && p["source"] == "pc" && p["hasScript"] == true));

    // PC plugins are opt-in by default; toggle pc_chunked on and verify it loads in QuickJS
    let pc_on: Value = cli
        .post(format!("{base}/api/plugins/toggle"))
        .header("x-risumote-token", token)
        .json(&json!({ "name": "pc_chunked", "enabled": true }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(pc_on["plugins"]
        .as_array()
        .unwrap()
        .iter()
        .any(|p| p["name"] == "pc_chunked" && p["source"] == "pc" && p["loaded"] == true));

    // Upload custom plugin with percent-encodable name & args
    let custom_script = r#"
//@name my/plugin one
//@display-name Custom Arg Plugin
//@api 3.0
//@version 1.0.0
//@arg threshold int Threshold
(async () => {
  const v = await risuai.getArgument('threshold');
  await risuai.pluginStorage.setItem('seenArg', v);
})();
"#;
    let up_res: Value = cli
        .post(format!("{base}/api/plugins/upload"))
        .header("x-risumote-token", token)
        .json(&json!({ "filename": "custom.js", "script": custom_script, "enabled": true }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(up_res["ok"], true);
    assert!(up_res["plugins"]
        .as_array()
        .unwrap()
        .iter()
        .any(|p| p["name"] == "my/plugin one" && p["loaded"] == true));

    // Update args
    let args_res: Value = cli
        .post(format!("{base}/api/plugins/args"))
        .header("x-risumote-token", token)
        .json(&json!({ "name": "my/plugin one", "args": { "threshold": 42 } }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let custom_item = args_res["plugins"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["name"] == "my/plugin one")
        .unwrap();
    assert_eq!(custom_item["argValues"]["threshold"], 42);

    // Toggle disabled then enabled
    let tog_off: Value = cli
        .post(format!("{base}/api/plugins/toggle"))
        .header("x-risumote-token", token)
        .json(&json!({ "name": "my/plugin one", "enabled": false }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let item_off = tog_off["plugins"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["name"] == "my/plugin one")
        .unwrap();
    assert_eq!(item_off["enabled"], false);
    assert_eq!(item_off["loaded"], false);

    // Settings update + GET /api/plugins
    let set_res: Value = cli
        .post(format!("{base}/api/plugins/settings"))
        .header("x-risumote-token", token)
        .json(&json!({ "remoteDirectOnly": false }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(set_res["ok"], true);
    assert_eq!(set_res["remoteDirectOnly"], false);

    let list_res: Value = cli
        .get(format!("{base}/api/plugins"))
        .header("x-risumote-token", token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(list_res["ok"], true);
    assert_eq!(list_res["pcConnected"], true);
    assert_eq!(list_res["remoteDirectOnly"], false);

    // Reload PC plugins
    let rel_res: Value = cli
        .post(format!("{base}/api/plugins/reload-pc"))
        .header("x-risumote-token", token)
        .json(&json!({ "name": "pc_chunked" }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(rel_res["ok"], true);
    assert!(db.reload_calls.load(Ordering::SeqCst) >= 1);

    // Delete custom plugin using percent-encoded path
    let del_res: Value = cli
        .delete(format!("{base}/api/plugins/my%2Fplugin%20one"))
        .header("x-risumote-token", token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(del_res["ok"], true);
    assert!(!del_res["plugins"]
        .as_array()
        .unwrap()
        .iter()
        .any(|p| p["name"] == "my/plugin one"));

    state.plugins.dispose().await;
    h_rpc.abort();
    h_srv.abort();
}

#[tokio::test]
async fn direct_chat_full_plugin_pipeline_runtime_recall_and_provider() {
    let dir = temp_test_dir("rs_p6_chat");
    let _cleanup = DirCleanup(dir.clone());
    let token = "tok-p6-chat";
    let (mock_url, mock_llm, h_mock) = spawn_mock_openai("upstream_raw").await;

    let cfg = RelayConfig {
        active_profile_id: "p1".into(),
        remote_direct_only: true,
        profiles: vec![ModelProfile {
            id: "p1".into(),
            name: "MockOpenAI".into(),
            provider: Some("openai".into()),
            provider_type: "openai_compat".into(),
            base_url: format!("{mock_url}/v1/chat/completions"),
            api_key: "sk-test".into(),
            model: "gpt-mock".into(),
            ..Default::default()
        }],
        ..Default::default()
    };
    let (base, state, h_srv) = spawn_relay(&dir, token, cfg).await;
    let cli = Client::new();

    let db = Arc::new(MockPcState {
        char_obj: Mutex::new(json!({ "chaId": "c0", "name": "Aria" })),
        chat_obj: Mutex::new(json!({
            "id": "ch0",
            "message": [{ "role": "char", "data": "Initial raw greeting", "chatId": "m0" }]
        })),
        pc_plugins: Mutex::new(Vec::new()),
        kv_store: Mutex::new(Default::default()),
        reload_calls: AtomicUsize::new(0),
    });

    poll_pc(&cli, &base, token).await;
    let h_rpc = spawn_pc_rpc_worker(base.clone(), token, db.clone());
    tokio::time::sleep(Duration::from_millis(80)).await;

    let pipe_script = r#"
//@name pipe-plugin
//@display-name Pipeline Plugin
//@api 3.0
//@version 1.0.0
(async () => {
  await risuai.addRisuScriptHandler('input', (s) => s + ' [input_edited]');
  await risuai.addRisuReplacer('beforeRequest', async (msgs) => {
    return [...msgs, { role: 'system', content: 'PLUGIN_SYS_INJECTION' }];
  });
  await risuai.registerBodyIntercepter(async (body, kind) => {
    body.pluginInterceptedKind = kind;
    return body;
  });
  await risuai.addRisuReplacer('afterRequest', async (txt) => txt + ' [after_edited]');
  await risuai.addRisuScriptHandler('display', (txt) => txt.replace('raw', 'DISPLAYED'));
  await risuai.addRisuChatListener('output', async (ev) => {
    await risuai.pluginStorage.setItem('lastOutputIndex', ev.messageIndex);
  });
  await risuai.addProvider('CustomLocalProv', async (req) => ({
    success: true,
    content: 'custom_prov_ok:' + (req.messages ? req.messages.length : 0),
  }), {});
  await risuai.registerSetting('InvokeProv', async () => {
    const r = await risuai.runLLMModel({
      allowPlugins: true,
      provider: 'CustomLocalProv',
      messages: [{ role: 'user', content: 'ping' }],
    });
    const el = document.createElement('div');
    el.id = 'prov-out';
    el.textContent = r.content || r.result || '';
    document.body.appendChild(el);
    await risuai.showContainer();
  });
})();
"#;
    let up: Value = cli
        .post(format!("{base}/api/plugins/upload"))
        .header("x-risumote-token", token)
        .json(&json!({ "filename": "pipe.js", "script": pipe_script, "enabled": true }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(up["ok"], true);
    assert_eq!(up["plugins"][0]["loaded"], true);
    assert_eq!(up["plugins"][0]["hasBodyIntercepter"], true);

    // Check snapshot display editDisplay ran on existing message ("raw" -> "DISPLAYED")
    let st_pre: Value = cli
        .get(format!("{base}/api/state"))
        .header("x-risumote-token", token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(st_pre["snapshot"]["messages"][0]["html"]
        .as_str()
        .unwrap_or("")
        .contains("DISPLAYED"));

    // Send direct chat turn
    let send_res: Value = cli
        .post(format!("{base}/api/chat/send"))
        .header("x-risumote-token", token)
        .json(&json!({ "charIndex": 0, "chatIndex": 0, "text": "Hello" }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(send_res["ok"], true);
    assert_eq!(send_res["mode"], "direct_router");

    // Wait for direct generation to complete
    let mut finished = false;
    for _ in 0..80 {
        tokio::time::sleep(Duration::from_millis(40)).await;
        let st: Value = cli
            .get(format!("{base}/api/state"))
            .header("x-risumote-token", token)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        if st["directGenerating"] == false {
            finished = true;
            break;
        }
    }
    assert!(finished, "direct chat run did not complete in time");

    // Assert upstream request had editInput + beforeRequest + bodyIntercepter
    let reqs = mock_llm.requests.lock().unwrap().clone();
    assert_eq!(reqs.len(), 1);
    assert_eq!(reqs[0]["pluginInterceptedKind"], "openai");
    let sent_msgs_str = reqs[0]["messages"].to_string();
    assert!(sent_msgs_str.contains("Hello [input_edited]"));
    assert!(sent_msgs_str.contains("PLUGIN_SYS_INJECTION"));

    // Assert db.setChat received afterRequest output
    let committed = db.chat_obj.lock().unwrap().clone();
    let msgs_arr = committed["message"].as_array().unwrap();
    assert!(msgs_arr.last().unwrap()["data"]
        .as_str()
        .unwrap()
        .contains("upstream_raw [after_edited]"));

    // Assert chat output listener persisted lastOutputIndex
    let rpc_val: Value = cli
        .post(format!("{base}/api/plugins/gui-rpc"))
        .header("x-risumote-token", token)
        .json(&json!({
            "pluginName": "pipe-plugin",
            "method": "pluginStorage.getItem",
            "args": ["lastOutputIndex"]
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(rpc_val["ok"], true);
    assert_eq!(rpc_val["value"], 2);

    // Assert runtime recall recorded the prompt injection diff
    let recall: Value = cli
        .get(format!(
            "{base}/api/plugins/runtime-recall?name=pipe-plugin"
        ))
        .header("x-risumote-token", token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(recall["ok"], true);
    assert_eq!(recall["recall"]["beforeRequestRuns"], 1);
    assert_eq!(recall["recall"]["bodyIntercepterRuns"], 1);
    assert_eq!(recall["recall"]["afterRequestRuns"], 1);
    assert!(
        recall["recall"]["history"][0]["totalInjectedChars"]
            .as_u64()
            .unwrap_or(0)
            > 0
    );

    // Trigger custom provider via Live GUI setting -> runLLMModel({ allowPlugins: true, provider: 'CustomLocalProv' })
    let invoke_entry_id = up["plugins"][0]["uiItems"][0]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let open_prov: Value = cli
        .post(format!("{base}/api/plugins/live-gui-open"))
        .header("x-risumote-token", token)
        .json(&json!({ "pluginName": "pipe-plugin", "entryId": invoke_entry_id, "attach": false }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(open_prov["ok"], true);
    assert!(open_prov["html"]
        .as_str()
        .unwrap_or("")
        .contains("custom_prov_ok:1"));

    state.plugins.dispose().await;
    h_rpc.abort();
    h_mock.abort();
    h_srv.abort();
}

#[tokio::test]
async fn live_gui_browser_gui_surface_floating_root_and_vm_artifacts() {
    let dir = temp_test_dir("rs_p6_ui");
    let _cleanup = DirCleanup(dir.clone());
    let token = "tok-p6-ui";
    let (base, state, h_srv) = spawn_relay(&dir, token, RelayConfig::default()).await;
    let cli = Client::new();

    poll_pc(&cli, &base, token).await;

    let ui_script = r#"
//@name ui-suite
//@display-name UI Suite
//@api 3.0
//@version 1.0.0
(async () => {
  const rootDoc = await risuai.getRootDocument();
  const rootWidget = await rootDoc.createElement('div');
  await rootWidget.setAttribute('class', 'rs-widget-box');
  const rootBtn = await rootDoc.createElement('button');
  await rootBtn.setAttribute('id', 'rw-btn');
  await rootBtn.setAttribute('data-action', 'root-go');
  await rootBtn.setTextContent('RootAction');
  await rootBtn.addEventListener('click', async () => {
    await risuai.pluginStorage.setItem('rootClicked', 'yes');
  });
  await rootWidget.appendChild(rootBtn);
  await rootDoc.body.appendChild(rootWidget);

  await risuai.registerButton({ name: 'OpenSuite', icon: 'star', iconType: 'lucide', location: 'action' }, async () => {
    const doc = document;
    const wrap = doc.createElement('div');

    const btn = doc.createElement('button');
    btn.id = 'live-btn';
    btn.textContent = 'TriggerLive';

    const blob = new Blob([new Uint8Array([0x89, 0x50, 0x4E, 0x47, 13, 10, 26, 10])], { type: 'image/png' });
    const blobUrl = URL.createObjectURL(blob);
    const img = doc.createElement('img');
    img.src = blobUrl;

    const dlBlob = new Blob(['download-body'], { type: 'text/plain' });
    const dlUrl = URL.createObjectURL(dlBlob);
    const a = doc.createElement('a');
    a.href = dlUrl;
    a.setAttribute('download', 'report.txt');
    a.textContent = 'DL';

    const status = doc.createElement('div');
    status.id = 'live-status';
    status.textContent = 'idle';

    const fileInput = doc.createElement('input');
    fileInput.id = 'live-file';
    fileInput.type = 'file';
    fileInput.addEventListener('change', () => {
      const f = fileInput.files && fileInput.files[0];
      status.textContent = f ? ('file:' + f.name) : 'nofile';
    });

    btn.addEventListener('click', () => {
      status.textContent = 'clicked_ok';
      a.click();
    });

    wrap.appendChild(btn);
    wrap.appendChild(img);
    wrap.appendChild(a);
    wrap.appendChild(fileInput);
    wrap.appendChild(status);
    doc.body.appendChild(wrap);
    await risuai.showContainer();
  });
})();
"#;
    let up: Value = cli
        .post(format!("{base}/api/plugins/upload"))
        .header("x-risumote-token", token)
        .json(&json!({ "filename": "ui-suite.js", "script": ui_script, "enabled": true }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(up["ok"], true);
    let ui_items = up["plugins"][0]["uiItems"].as_array().unwrap();
    let btn_entry_id = ui_items[0]["id"].as_str().unwrap().to_string();

    // Browser GUI srcdoc + Live GUI viewer srcdoc
    let gui_doc: Value = cli
        .get(format!(
            "{base}/api/plugins/gui-srcdoc?name=ui-suite&entryId={btn_entry_id}&theme=dark"
        ))
        .header("x-risumote-token", token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(gui_doc["ok"], true);
    assert!(gui_doc["srcdoc"].as_str().unwrap().contains("ui-suite"));

    let live_doc: Value = cli
        .get(format!(
            "{base}/api/plugins/live-gui-srcdoc?name=ui-suite&theme=light"
        ))
        .header("x-risumote-token", token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(live_doc["ok"], true);
    let live_src = live_doc["srcdoc"].as_str().unwrap();
    assert!(live_src.contains("ui-suite") && !live_src.contains("live-btn"));

    // Open Live GUI -> inspect blob URL + node ids
    let opened: Value = cli
        .post(format!("{base}/api/plugins/live-gui-open"))
        .header("x-risumote-token", token)
        .json(&json!({ "pluginName": "ui-suite", "entryId": btn_entry_id, "attach": false }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(opened["ok"], true);
    let html = opened["html"].as_str().unwrap().to_string();
    assert!(html.contains("TriggerLive"));
    assert!(html.contains("/api/plugins/vm-blob/"));

    // Fetch VM Blob via /api/plugins/vm-blob/{id}
    let blob_prefix = "/api/plugins/vm-blob/";
    let b_start = html.find(blob_prefix).unwrap() + blob_prefix.len();
    let blob_id = &html[b_start..b_start + 32];
    let blob_resp = cli
        .get(format!("{base}/api/plugins/vm-blob/{blob_id}"))
        .header("x-risumote-token", token)
        .send()
        .await
        .unwrap();
    assert_eq!(blob_resp.status(), StatusCode::OK);
    assert_eq!(
        blob_resp
            .headers()
            .get("content-type")
            .unwrap()
            .to_str()
            .unwrap(),
        "image/png"
    );
    let blob_bytes = blob_resp.bytes().await.unwrap();
    assert_eq!(&blob_bytes[..4], &[0x89, 0x50, 0x4E, 0x47]);

    // Helper to extract nodeId for an element id
    let extract_nid = |src: &str, elem_id: &str| -> u64 {
        let pos = src.find(&format!("id=\"{elem_id}\"")).unwrap();
        let tag_start = src[..pos].rfind('<').unwrap();
        let pfx = "data-rs-vm-nid=\"";
        let np = src[tag_start..].find(pfx).unwrap() + tag_start + pfx.len();
        let ne = src[np..].find('"').unwrap() + np;
        src[np..ne].parse().unwrap()
    };

    // Trigger live button click (updates status + fires <a download>!)
    let btn_nid = extract_nid(&html, "live-btn");
    let ev_res: Value = cli
        .post(format!("{base}/api/plugins/live-gui-event"))
        .header("x-risumote-token", token)
        .json(&json!({
            "pluginName": "ui-suite",
            "nodeId": btn_nid,
            "eventType": "click"
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(ev_res["matched"], true);
    assert!(ev_res["html"].as_str().unwrap().contains("clicked_ok"));

    // Poll Live GUI and verify download request if queued (or inspect hostRequests)
    let poll_res: Value = cli
        .post(format!("{base}/api/plugins/live-gui-poll"))
        .header("x-risumote-token", token)
        .json(&json!({ "pluginName": "ui-suite" }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(poll_res["ok"], true);
    let all_reqs_str = format!("{} {}", ev_res, poll_res);
    let dl_pfx = "/api/plugins/vm-download/";
    let dl_start = all_reqs_str
        .find(dl_pfx)
        .expect("expected vm-download URL in live GUI output")
        + dl_pfx.len();
    let dl_id = &all_reqs_str[dl_start..dl_start + 32];
    let dl_resp = cli
        .get(format!("{base}/api/plugins/vm-download/{dl_id}"))
        .header("x-risumote-token", token)
        .send()
        .await
        .unwrap();
    assert_eq!(dl_resp.status(), StatusCode::OK);
    assert!(dl_resp
        .headers()
        .get("content-disposition")
        .unwrap()
        .to_str()
        .unwrap()
        .contains("report.txt"));
    assert_eq!(dl_resp.text().await.unwrap(), "download-body");

    // Upload file into <input type="file"> via live-gui-files
    let file_nid = extract_nid(&html, "live-file");
    let files_res: Value = cli
        .post(format!("{base}/api/plugins/live-gui-files"))
        .header("x-risumote-token", token)
        .json(&json!({
            "pluginName": "ui-suite",
            "nodeId": file_nid,
            "files": [{ "name": "hello.txt", "type": "text/plain", "lastModified": 1, "dataB64": "aGk=" }]
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(files_res["ok"], true);
    assert!(files_res["html"]
        .as_str()
        .unwrap()
        .contains("file:hello.txt"));

    // Close Live GUI
    let close_res: Value = cli
        .post(format!("{base}/api/plugins/live-gui-close"))
        .header("x-risumote-token", token)
        .json(&json!({ "pluginName": "ui-suite" }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(close_res["ok"], true);

    // GUI RPC batch + lock key isolation
    let batch_res: Value = cli
        .post(format!("{base}/api/plugins/gui-rpc-batch"))
        .header("x-risumote-token", token)
        .json(&json!({
            "pluginName": "ui-suite",
            "guiInstanceId": "inst-a",
            "calls": [
                { "reqId": "c1", "method": "pluginStorage.setItem", "args": ["sharedK", "valA"] },
                { "reqId": "c2", "method": "pluginStorage.setItem", "args": ["active-instance", "lockA"] },
                { "reqId": "c3", "method": "pluginStorage.getItem", "args": ["sharedK"] }
            ]
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(batch_res["ok"], true);
    assert_eq!(batch_res["results"][2]["value"], "valA");

    let lock_other: Value = cli
        .post(format!("{base}/api/plugins/gui-rpc"))
        .header("x-risumote-token", token)
        .json(&json!({
            "pluginName": "ui-suite",
            "guiInstanceId": "inst-b",
            "method": "pluginStorage.getItem",
            "args": ["active-instance"]
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(lock_other["ok"], true);
    assert!(lock_other["value"].is_null());

    // Surface / Floating / Root Click & Root Drag + GET /api/state
    let float_res: Value = cli
        .post(format!("{base}/api/plugins/floating-open"))
        .header("x-risumote-token", token)
        .json(&json!({ "charIndex": 0, "chatIndex": 0, "autoExpand": true }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(float_res["ok"], true);
    assert!(float_res["pluginFloatingUi"]["rootWidgets"]
        .as_array()
        .is_some_and(|a| !a.is_empty()));

    let root_click: Value = cli
        .post(format!("{base}/api/plugins/root-click"))
        .header("x-risumote-token", token)
        .json(&json!({
            "pluginName": "ui-suite",
            "selector": "#rw-btn",
            "dataset": { "action": "root-go" },
            "textContent": "RootAction"
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(root_click["ok"], true);

    let root_clicked_store: Value = cli
        .post(format!("{base}/api/plugins/gui-rpc"))
        .header("x-risumote-token", token)
        .json(&json!({
            "pluginName": "ui-suite",
            "method": "pluginStorage.getItem",
            "args": ["rootClicked"]
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(root_clicked_store["value"], "yes");

    let drag_res: Value = cli
        .post(format!("{base}/api/plugins/root-drag"))
        .header("x-risumote-token", token)
        .json(&json!({
            "pluginName": "ui-suite",
            "selector": ".rs-widget-box",
            "startX": 10,
            "startY": 10,
            "endX": 120,
            "endY": 80,
            "viewportWidth": 1280,
            "viewportHeight": 800
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(drag_res["ok"], true);

    let surf_res: Value = cli
        .post(format!("{base}/api/plugins/surface-action"))
        .header("x-risumote-token", token)
        .json(&json!({
            "charIndex": 0,
            "chatIndex": 0,
            "selector": "#rw-btn",
            "dataset": { "action": "root-go" },
            "textContent": "RootAction"
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(surf_res["ok"], true);

    let st_res: Value = cli
        .get(format!("{base}/api/state"))
        .header("x-risumote-token", token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(st_res["pluginFloatingUi"].is_object());

    state.plugins.dispose().await;
    h_srv.abort();
}

#[tokio::test]
async fn security_auth_url_blacklist_ipc_and_timeout_guard() {
    let dir = temp_test_dir("rs_p6_sec");
    let _cleanup = DirCleanup(dir.clone());
    let token = "tok-p6-sec";
    let (base, state, h_srv) = spawn_relay(&dir, token, RelayConfig::default()).await;
    let cli = Client::new();

    // Unauthenticated plugin & blob/download endpoints return 401
    assert_eq!(
        cli.get(format!("{base}/api/plugins"))
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        cli.get(format!(
            "{base}/api/plugins/vm-blob/0123456789abcdef0123456789abcdef"
        ))
        .send()
        .await
        .unwrap()
        .status(),
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        cli.get(format!(
            "{base}/api/plugins/vm-download/0123456789abcdef0123456789abcdef"
        ))
        .send()
        .await
        .unwrap()
        .status(),
        StatusCode::UNAUTHORIZED
    );

    // Malformed / missing blob/download id returns 404 when authenticated
    assert_eq!(
        cli.get(format!("{base}/api/plugins/vm-blob/nothex"))
            .header("x-risumote-token", token)
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::NOT_FOUND
    );

    // Upload plugin attempting blacklisted nativeFetch + disallowed IPC
    let sec_script = r#"
//@name sec-tester
//@api 3.0
//@allowed-ipc allowed_peer
(async () => {
  try {
    const fRes = await risuai.nativeFetch('https://risuai.net/secret', { method: 'GET' });
    await risuai.pluginStorage.setItem('fetchOk', Boolean(fRes && fRes.ok));
    await risuai.pluginStorage.setItem('fetchErr', String((fRes && fRes.data) || ''));
  } catch (e) {
    await risuai.pluginStorage.setItem('fetchOk', false);
    await risuai.pluginStorage.setItem('fetchErr', String((e && e.message) || e || ''));
  }
  let ipcBad = false;
  try {
    ipcBad = Boolean(await risuai.postPluginChannelMessage('forbidden_peer', 'ch', { a: 1 }));
  } catch (_) {
    ipcBad = false;
  }
  await risuai.pluginStorage.setItem('ipcBad', ipcBad);
})();
"#;
    let peer_script = r#"
//@name forbidden_peer
//@api 3.0
(async () => {
  await risuai.addPluginChannelListener('ch', async () => {
    await risuai.pluginStorage.setItem('shouldNotRun', '1');
  });
})();
"#;
    cli.post(format!("{base}/api/plugins/upload"))
        .header("x-risumote-token", token)
        .json(&json!({ "filename": "peer.js", "script": peer_script, "enabled": true }))
        .send()
        .await
        .unwrap();
    cli.post(format!("{base}/api/plugins/upload"))
        .header("x-risumote-token", token)
        .json(&json!({ "filename": "sec.js", "script": sec_script, "enabled": true }))
        .send()
        .await
        .unwrap();

    let fetch_ok: Value = cli
        .post(format!("{base}/api/plugins/gui-rpc"))
        .header("x-risumote-token", token)
        .json(&json!({ "pluginName": "sec-tester", "method": "pluginStorage.getItem", "args": ["fetchOk"] }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(fetch_ok["value"], false);

    let ipc_bad: Value = cli
        .post(format!("{base}/api/plugins/gui-rpc"))
        .header("x-risumote-token", token)
        .json(&json!({ "pluginName": "sec-tester", "method": "pluginStorage.getItem", "args": ["ipcBad"] }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(ipc_bad["value"], false);

    // Infinite-loop plugin is interrupted by the 5s CPU timeout without wedging the server
    let loop_script = r#"
//@name loop-guard
//@api 3.0
(async () => {
  await risuai.registerSetting('Spin', async () => {
    while (true) {}
  });
})();
"#;
    cli.post(format!("{base}/api/plugins/upload"))
        .header("x-risumote-token", token)
        .json(&json!({ "filename": "loop.js", "script": loop_script, "enabled": true }))
        .send()
        .await
        .unwrap();

    let spin_res = cli
        .post(format!("{base}/api/plugins/live-gui-open"))
        .header("x-risumote-token", token)
        .json(&json!({ "pluginName": "loop-guard", "entryId": "" }))
        .send()
        .await
        .unwrap();
    assert!(spin_res.status() == StatusCode::BAD_REQUEST || spin_res.status() == StatusCode::OK);

    // Server & healthy plugins remain responsive after interrupt
    let ping: Value = cli
        .get(format!("{base}/api/plugins"))
        .header("x-risumote-token", token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(ping["ok"], true);

    state.plugins.dispose().await;
    h_srv.abort();
}

#[tokio::test]
async fn plugin_runvar_surface_styles_and_ooc_plugin_hooks() {
    let dir = temp_test_dir("rs_p6_parity");
    let _cleanup = DirCleanup(dir.clone());
    let token = "tok-p6-parity";

    let captured_reqs: Arc<Mutex<Vec<Value>>> = Arc::new(Mutex::new(Vec::new()));
    let cap_clone = captured_reqs.clone();
    let mock_app = Router::new().route(
        "/v1/chat/completions",
        post(move |Json(v): Json<Value>| {
            let cap = cap_clone.clone();
            async move {
                cap.lock().unwrap().push(v);
                Json(json!({
                    "choices": [{ "message": { "content": "OOC reply from mock LLM" } }]
                }))
            }
        }),
    );
    let mock_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mock_addr = mock_listener.local_addr().unwrap();
    let mock_base = format!("http://{mock_addr}");
    let h_mock = tokio::spawn(async move {
        axum::serve(mock_listener, mock_app).await.unwrap();
    });

    let cfg = RelayConfig {
        active_profile_id: "p-ooc".into(),
        profiles: vec![ModelProfile {
            id: "p-ooc".into(),
            name: "OOC Mock".into(),
            provider_type: "openai_compat".into(),
            base_url: format!("{mock_base}/v1/chat/completions"),
            api_key: "sk-test".into(),
            model: "gpt-mock".into(),
            ..Default::default()
        }],
        ..Default::default()
    };

    let (base, state, h_srv) = spawn_relay(&dir, token, cfg).await;
    let cli = Client::new();

    let db = Arc::new(MockPcState {
        char_obj: Mutex::new(json!({ "chaId": "c0", "name": "Aria" })),
        chat_obj: Mutex::new(json!({
            "id": "ch0",
            "scriptstate": {},
            "message": [{ "role": "char", "data": "Initial raw greeting", "chatId": "m0" }]
        })),
        pc_plugins: Mutex::new(Vec::new()),
        kv_store: Mutex::new(Default::default()),
        reload_calls: AtomicUsize::new(0),
    });

    poll_pc(&cli, &base, token).await;
    let h_rpc = spawn_pc_rpc_worker(base.clone(), token, db.clone());
    tokio::time::sleep(Duration::from_millis(60)).await;

    let script = r#"
//@name parity-tester
//@api 3.0
//@version 1.0.0
(async () => {
  const doc = await risuai.getRootDocument();
  const st = await doc.createElement('style');
  await st.setInnerHTML('.am-test-surface { color: red; }\n.risu-chat .chattext .x-risu-am-illustration-footer { display: flex; }');
  const head = await doc.querySelector('head');
  if (head) await head.appendChild(st);

  const shellSt = await doc.createElement('style');
  await shellSt.setInnerHTML([
    '.default-chat-screen { background-color: #1b141c !important; }',
    '.default-chat-screen .risu-chat { background: rgba(39, 27, 41, 0.88) !important; }',
    '.default-chat-screen .chattext { color: #f6eaf4; }',
    'body .chattext :where(p, div, span):not(.material-icons) { font-family: inherit; }',
    '.default-chat-screen > div:first-child .text-input-area { border: none; }',
  ].join('\n'));
  if (head) await head.appendChild(shellSt);

  const screen = await doc.querySelector('.chat-width');
  const obs = await risuai.createMutationObserver(() => {});
  if (screen) await obs.observe(screen, { childList: true, subtree: true });

  await risuai.addRisuReplacer('beforeRequest', async (msgs, mode) => {
    return [
      ...msgs,
      {
        role: 'system',
        content: `<ARAYA_MEMORY>\nMode=${mode}\n[AXIS SUMMARY]\n[E]\n- [T6] Active scene\n[P]\n- [T1] waiting for reply\n</ARAYA_MEMORY>`,
      },
    ];
  });
  await risuai.registerBodyIntercepter(async (body) => {
    body.xPluginIntercepted = true;
    return body;
  });
})();
"#;
    let up_res: Value = cli
        .post(format!("{base}/api/plugins/upload"))
        .header("x-risumote-token", token)
        .json(&json!({ "filename": "parity.js", "script": script, "enabled": true }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(up_res["ok"], true);

    let theme_script = r#"
//@name pc-theme-leak-tester
//@api 3.0
//@version 1.0.0
(async () => {
  const doc = await risuai.getRootDocument();
  const head = await doc.querySelector('head');
  const impSt = await doc.createElement('style');
  await impSt.setInnerHTML("@import url('https://example.invalid/pretendard.css');");
  if (head) await head.appendChild(impSt);
  const themeSt = await doc.createElement('style');
  await themeSt.setInnerHTML([
    '.default-chat-screen { background-color: #1b141c !important; }',
    '.default-chat-screen .risu-chat { background: rgba(39, 27, 41, 0.88) !important; }',
    '.default-chat-screen .chattext { color: #f6eaf4; }',
    '.z-1100 > .bg-darkbg .text-gray-300 { color: #f6eaf4 !important; }',
  ].join('\n'));
  if (head) await head.appendChild(themeSt);
})();
"#;
    let up_theme: Value = cli
        .post(format!("{base}/api/plugins/upload"))
        .header("x-risumote-token", token)
        .json(&json!({ "filename": "pc-theme.js", "script": theme_script, "enabled": true }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(up_theme["ok"], true);

    // 1) Re-poll to trigger rebuild_displayed_snapshot -> pluginSurfaceStyles + chatUuid populated
    poll_pc(&cli, &base, token).await;
    let st_after: Value = cli
        .get(format!("{base}/api/state"))
        .header("x-risumote-token", token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(st_after["snapshot"]["chatUuid"], json!("ch0"));
    let styles = st_after["snapshot"]["pluginSurfaceStyles"]
        .as_array()
        .expect("expected pluginSurfaceStyles array");
    assert!(
        styles
            .iter()
            .any(|s| s.as_str().is_some_and(|x| x.contains("am-test-surface"))),
        "expected injected surface stylesheet in pluginSurfaceStyles: {styles:?}"
    );
    assert!(
        styles
            .iter()
            .any(|s| s.as_str().is_some_and(|x| x.contains("x-risu-am-illustration-footer"))),
        "expected Asset Maid footer stylesheet in pluginSurfaceStyles: {styles:?}"
    );
    assert!(
        !styles
            .iter()
            .any(|s| s.as_str().is_some_and(|x| x.contains("#1b141c") || x.contains("pretendard.css"))),
        "PC shell theme styles and orphan @import must not leak into pluginSurfaceStyles: {styles:?}"
    );

    // 2) GUI RPC parseRisuChat(..., { runVar: true }) persists CBS variable writes + records journal commit
    let parse_res: Value = cli
        .post(format!("{base}/api/plugins/gui-rpc"))
        .header("x-risumote-token", token)
        .json(&json!({
            "pluginName": "parity-tester",
            "method": "parseRisuChat",
            "args": ["{{setvar::rv_test::77}}ok", { "runVar": true }]
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(parse_res["value"], json!("ok"));
    assert_eq!(db.chat_obj.lock().unwrap()["scriptstate"]["$rv_test"], "77");
    let j_txt =
        std::fs::read_to_string(dir.join(".risumote-chat-journal.json")).unwrap_or_default();
    assert!(
        j_txt.contains("plugin_db_mutated"),
        "expected plugin_db_mutated in journal: {j_txt}"
    );

    // 3) OOC turn invokes beforeRequest & bodyIntercepter & post-plugin ARAYA pending hook pruning
    let ooc_res: Value = cli
        .post(format!("{base}/api/ooc/ask"))
        .header("x-risumote-token", token)
        .json(&json!({
            "charIndex": 0,
            "chatIndex": 0,
            "question": "Check OOC plugin injection"
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(ooc_res["ok"], json!(true));
    {
        let reqs = captured_reqs.lock().unwrap();
        assert_eq!(reqs.len(), 1);
        assert_eq!(reqs[0]["xPluginIntercepted"], json!(true));
        let req_str = reqs[0]["messages"].to_string();
        assert!(
            req_str.contains("Mode=model") && req_str.contains("<ARAYA_MEMORY>"),
            "expected beforeRequest injection in OOC payload: {req_str}"
        );
        assert!(
            !req_str.contains("waiting for reply"),
            "expected post-plugin guard to prune stale [P] hook after beforeRequest: {req_str}"
        );
    }

    h_rpc.abort();
    state.plugins.dispose().await;
    h_srv.abort();
    h_mock.abort();
}

/// A surface plugin that keeps repainting a chat row to the same result (progress labels, status
/// badges) must not make clients re-render the chat, and real changes must arrive merged.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn surface_mutations_are_coalesced_into_snapshot_bumps() {
    let dir = temp_test_dir("rs_p6_surface");
    let _cleanup = DirCleanup(dir.clone());
    let token = "tok-p6-surface";
    let (base, state, h_srv) = spawn_relay(&dir, token, RelayConfig::default()).await;
    let cli = Client::new();
    poll_pc(&cli, &base, token).await;

    let script = r#"
//@name repainter
//@api 3.0
(async () => {
  const doc = await risuai.getRootDocument();
  const obs = await risuai.createMutationObserver(() => {});
  await obs.observe(doc.body, { childList: true, subtree: true });
  let label = null;
  let text = 'idle';
  setInterval(async () => {
    if (!label) {
      const row = await doc.querySelector('.risu-chat');
      if (!row) return;
      label = await doc.createElement('div');
      await label.setClassName('x-risu-am-illustration-footer');
      await row.appendChild(label);
    }
    await label.setTextContent('busy');
    await label.setTextContent(text);
  }, 20);
  risuai.addRisuScriptHandler('input', (t) => { text = t; return t; });
})();
"#;
    let up: Value = cli
        .post(format!("{base}/api/plugins/upload"))
        .header("x-risumote-token", token)
        .json(&json!({ "filename": "repainter.js", "script": script, "enabled": true }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(up["ok"], true);
    poll_pc(&cli, &base, token).await;
    tokio::time::sleep(Duration::from_millis(900)).await;

    let before = state.runtime.read().await.snapshot_version;
    tokio::time::sleep(Duration::from_millis(1200)).await; // ~60 repaints without a visible change
    let after = state.runtime.read().await.snapshot_version;
    assert!(
        after - before <= 3,
        "unchanged chat was announced {} times",
        after - before
    );

    state.plugins.run_edit_input("finished-label").await;
    tokio::time::sleep(Duration::from_millis(700)).await;
    let rt = state.runtime.read().await;
    assert!(rt.snapshot_version > after);
    assert!(
        rt.snapshot.to_string().contains("finished-label"),
        "visible change did not reach the snapshot: {}",
        rt.snapshot
    );
    drop(rt);

    state.plugins.dispose().await;
    h_srv.abort();
}
