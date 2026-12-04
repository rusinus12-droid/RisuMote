use std::net::SocketAddr;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::extract::State;
use axum::routing::post;
use axum::{Json, Router};
use reqwest::Client;
use risustand_core::config::{ModelProfile, RelayConfig};
use risustand_server::{build_router, AppState, ServerOptions};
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
struct MockLlmState {
    requests: Mutex<Vec<Value>>,
}

async fn spawn_mock_openai() -> (String, Arc<MockLlmState>, tokio::task::JoinHandle<()>) {
    let mstate = Arc::new(MockLlmState::default());

    async fn handle(State(ms): State<Arc<MockLlmState>>, Json(v): Json<Value>) -> Json<Value> {
        ms.requests.lock().unwrap().push(v.clone());
        Json(json!({
            "id": "chatcmpl-mod",
            "model": v["model"].as_str().unwrap_or("mock-model"),
            "choices": [{ "message": { "role": "assistant", "content": "raw BAD reply" } }],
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

fn make_cfg(mock_base: &str) -> RelayConfig {
    RelayConfig {
        active_profile_id: "p1".into(),
        remote_direct_only: true,
        direct_preset_id: "off".into(),
        profiles: vec![ModelProfile {
            id: "p1".into(),
            name: "Mock OpenAI".into(),
            provider_type: "openai_compat".into(),
            base_url: format!("{mock_base}/v1/chat/completions"),
            api_key: "sk-mock".into(),
            model: "gpt-mock".into(),
            ..Default::default()
        }],
        ..Default::default()
    }
}

struct MockPcDb {
    char_obj: Mutex<Value>,
    chat_obj: Mutex<Value>,
    modules: Mutex<Vec<Value>>,
    display_bundle: Mutex<Option<Value>>,
}

fn spawn_rpc_worker(
    base: String,
    token: &'static str,
    db: Arc<MockPcDb>,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let cli = Client::new();
        loop {
            let wait_res = cli
                .post(format!("{base}/api/pc/rpc-wait"))
                .header("x-risustand-token", token)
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
                    "db.getCharacter" | "db.getCharacterDisplayMeta" => {
                        db.char_obj.lock().unwrap().clone()
                    }
                    "db.getChat" => db.chat_obj.lock().unwrap().clone(),
                    "db.setChat" => {
                        let next = call["args"][2].clone();
                        *db.chat_obj.lock().unwrap() = next;
                        json!({ "ok": true, "persistedToDisk": true })
                    }
                    "db.getActiveModules" => {
                        let mods = db.modules.lock().unwrap().clone();
                        json!({ "modules": mods, "globalChatVariables": {} })
                    }
                    "db.getDisplayLuaBundle" => db
                        .display_bundle
                        .lock()
                        .unwrap()
                        .clone()
                        .unwrap_or(Value::Null),
                    _ => Value::Null,
                };
                let _ = cli
                    .post(format!("{base}/api/pc/rpc-result"))
                    .header("x-risustand-token", token)
                    .json(&json!({ "results": [{ "id": id, "ok": true, "value": result }] }))
                    .send()
                    .await;
            }
        }
    })
}

#[tokio::test]
async fn triggers_run_layer1_and_layer2_pause_resume() {
    let dir = temp_test_dir("rs_p4_trig");
    let _cleanup = DirCleanup(dir.clone());
    let token = "tok-p4-trig";
    let (base, _state, h) = spawn_relay(&dir, token, RelayConfig::default()).await;
    let client = Client::new();

    let lua_code = r#"
chooseQuest = async(function(id)
    local q = alertInput(id, "Quest name?"):await()
    local diff = alertSelect(id, { "Normal", "Hard" }, "Difficulty?"):await()
    setChatVar(id, "quest", q .. ":" .. diff)
end)
"#;
    let db = Arc::new(MockPcDb {
        char_obj: Mutex::new(json!({
            "chaId": "c0",
            "name": "Aria",
            "triggerscript": [
                {
                    "type": "manual",
                    "comment": "incGold",
                    "effect": [{ "type": "setvar", "var": "gold", "operator": "+=", "value": "5" }]
                },
                {
                    "effect": [{ "type": "triggerlua", "code": lua_code }]
                }
            ]
        })),
        chat_obj: Mutex::new(json!({
            "id": "ch0",
            "scriptstate": { "$gold": "10" },
            "message": [{ "role": "char", "data": "Hello", "chatId": "m0" }]
        })),
        modules: Mutex::new(vec![]),
        display_bundle: Mutex::new(None),
    });

    client
        .post(format!("{base}/api/pc/poll"))
        .header("x-risustand-token", token)
        .json(&json!({
            "catalog": {
                "pcActiveCharIndex": 0,
                "characters": [{
                    "index": 0, "chaId": "c0", "name": "Aria",
                    "chats": [{ "index": 0, "id": "ch0", "name": "Room", "msgCount": 1 }]
                }]
            },
            "snapshot": {
                "charIndex": 0, "chatIndex": 0, "chatUuid": "ch0", "charName": "Aria",
                "totalMessages": 1,
                "charContext": { "charId": "c0", "name": "Aria" },
                "messages": [{ "index": 0, "role": "char", "raw": "Hello", "html": "Hello", "chatId": "m0" }]
            }
        }))
        .send()
        .await
        .unwrap();

    let rpc = spawn_rpc_worker(base.clone(), token, db.clone());
    tokio::time::sleep(Duration::from_millis(60)).await;

    // Layer 1 manual setvar trigger
    let r1: Value = client
        .post(format!("{base}/api/triggers/run"))
        .header("x-risustand-token", token)
        .json(&json!({ "charIndex": 0, "chatIndex": 0, "trigger": "incGold" }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(r1["ok"], true);
    assert_eq!(r1["mode"], "backend_instant");
    assert_eq!(r1["handled"], true);
    assert_eq!(db.chat_obj.lock().unwrap()["scriptstate"]["$gold"], "15");
    assert_eq!(r1["snapshot"]["chatVariables"]["gold"], "15");

    // Layer 2 prompt_input pause
    let r2: Value = client
        .post(format!("{base}/api/triggers/run"))
        .header("x-risustand-token", token)
        .json(&json!({ "charIndex": 0, "chatIndex": 0, "trigger": "chooseQuest" }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(r2["pause"]["kind"], "prompt_input");
    assert_eq!(r2["pause"]["message"], "Quest name?");

    // Resume step 1 -> prompt_select pause
    let r3: Value = client
        .post(format!("{base}/api/triggers/run"))
        .header("x-risustand-token", token)
        .json(&json!({
            "charIndex": 0, "chatIndex": 0, "trigger": "chooseQuest",
            "promptAnswers": ["Dragon"]
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(r3["pause"]["kind"], "prompt_select");
    assert_eq!(r3["pause"]["options"], json!(["Normal", "Hard"]));

    // Resume final step -> completes & commits via db.setChat
    let r4: Value = client
        .post(format!("{base}/api/triggers/run"))
        .header("x-risustand-token", token)
        .json(&json!({
            "charIndex": 0, "chatIndex": 0, "trigger": "chooseQuest",
            "promptAnswers": ["Dragon", "1"]
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(r4["handled"], true);
    assert!(r4["pause"].is_null());
    assert_eq!(
        db.chat_obj.lock().unwrap()["scriptstate"]["$quest"],
        "Dragon:1"
    );

    rpc.abort();
    h.abort();
}

#[tokio::test]
async fn modules_interaction_and_display_lua_rebuild() {
    let dir = temp_test_dir("rs_p4_int");
    let _cleanup = DirCleanup(dir.clone());
    let token = "tok-p4-int";
    let (base, _state, h) = spawn_relay(&dir, token, RelayConfig::default()).await;
    let client = Client::new();

    let lua_code = r#"
function onButtonClick(id, code)
    setChatVar(id, "hp", code == "heal" and "100" or "50")
    setChat(id, 0, "Updated body")
    reloadDisplay(id)
    alertNormal(id, "Healed!")
    return true
end
function onFormSubmit(id, key, payloadJson)
    local p = json.decode(payloadJson)
    setChatVar(id, "mode", tostring(p.data.mode or ""))
end
listenEdit("editDisplay", function(id, text)
    local hp = getChatVar(id, "hp")
    return "[DISPLAY hp=" .. hp .. "] " .. text
end)
"#;
    let char_obj = json!({ "chaId": "c1", "name": "Bibi" });
    let mod_obj = json!({
        "id": "m-disp",
        "name": "DispMod",
        "regex": [{
            "type": "editdisplay",
            "in": "Updated",
            "out": "RENDERED",
            "ableFlag": true,
            "flag": "g"
        }],
        "trigger": [{ "effect": [{ "type": "triggerlua", "code": lua_code }] }]
    });
    let db = Arc::new(MockPcDb {
        char_obj: Mutex::new(char_obj.clone()),
        chat_obj: Mutex::new(json!({
            "id": "ch1",
            "scriptstate": { "$hp": "50" },
            "message": [{ "role": "char", "data": "Hello world", "chatId": "m0" }]
        })),
        modules: Mutex::new(vec![mod_obj.clone()]),
        display_bundle: Mutex::new(Some(json!({
            "charObj": char_obj,
            "modules": [mod_obj],
            "globalChatVariables": {},
            "globalDisplayScripts": []
        }))),
    });

    let rpc = spawn_rpc_worker(base.clone(), token, db.clone());
    tokio::time::sleep(Duration::from_millis(60)).await;

    // Initial poll -> post_pc_poll triggers rebuild_displayed_snapshot via editDisplay Lua
    client
        .post(format!("{base}/api/pc/poll"))
        .header("x-risustand-token", token)
        .json(&json!({
            "catalog": {
                "pcActiveCharIndex": 0,
                "characters": [{ "index": 0, "chaId": "c1", "name": "Bibi", "chats": [{ "index": 0, "id": "ch1" }] }]
            },
            "snapshot": {
                "charIndex": 0, "chatIndex": 0, "chatUuid": "ch1", "charName": "Bibi",
                "totalMessages": 1,
                "chatVariables": { "hp": "50" },
                "chatModules": [{ "id": "m-disp", "enabled": true }],
                "charContext": { "charId": "c1", "name": "Bibi" },
                "messages": [{ "index": 0, "role": "char", "raw": "Hello world", "html": "Hello world", "chatId": "m0" }]
            }
        }))
        .send()
        .await
        .unwrap();

    let st: Value = client
        .get(format!("{base}/api/state"))
        .header("x-risustand-token", token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(
        st["snapshot"]["messages"][0]["html"],
        "[DISPLAY hp=50] Hello world"
    );

    // Button interaction modifies $hp, message[0], raises alertNormal, and refreshes display HTML (Lua + regex)
    let int_res: Value = client
        .post(format!("{base}/api/modules/interaction"))
        .header("x-risustand-token", token)
        .json(&json!({ "charIndex": 0, "chatIndex": 0, "kind": "button", "code": "heal" }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(int_res["ok"], true);
    assert_eq!(int_res["handled"], true);
    assert_eq!(int_res["triggerEvent"]["message"], "Healed!");
    assert_eq!(
        int_res["snapshot"]["messages"][0]["html"],
        "[DISPLAY hp=100] RENDERED body"
    );
    assert_eq!(db.chat_obj.lock().unwrap()["scriptstate"]["$hp"], "100");

    // Form interaction
    let form_res: Value = client
        .post(format!("{base}/api/modules/interaction"))
        .header("x-risustand-token", token)
        .json(&json!({
            "charIndex": 0, "chatIndex": 0, "kind": "form",
            "key": "cfg", "formValues": { "mode": "hard" }
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(form_res["ok"], true);
    assert_eq!(form_res["handled"], true);
    assert_eq!(db.chat_obj.lock().unwrap()["scriptstate"]["$mode"], "hard");

    rpc.abort();
    h.abort();
}

#[tokio::test]
async fn direct_chat_runs_full_module_pipeline_and_stop_chat() {
    let dir = temp_test_dir("rs_p4_chat");
    let _cleanup = DirCleanup(dir.clone());
    let token = "tok-p4-chat";
    let (mock_base, mock_llm, mock_h) = spawn_mock_openai().await;
    let (base, _state, h) = spawn_relay(&dir, token, make_cfg(&mock_base)).await;
    let client = Client::new();

    let lua_code = r#"
function onInput(id)
    setChatVar(id, "in_seen", getUserLastMessage(id))
end
function onStart(id)
    if getChatVar(id, "block_next") == "1" then
        stopChat(id)
    end
end
listenEdit("editRequest", function(id, msgs)
    table.insert(msgs, { role = "system", content = "[REQ_INJECTED]" })
    return msgs
end)
function onOutput(id)
    local idx = getChatLength(id) - 1
    setChat(id, idx, getChatData(id, idx) .. " [ON_OUT]")
end
"#;
    let mod_obj = json!({
        "id": "m-chat",
        "name": "ChatMod",
        "regex": [
            { "type": "editinput", "in": "foo", "out": "BAR", "ableFlag": true, "flag": "g" },
            { "type": "editoutput", "in": "BAD", "out": "CLEAN", "ableFlag": true, "flag": "g" }
        ],
        "trigger": [{ "effect": [{ "type": "triggerlua", "code": lua_code }] }]
    });
    let db = Arc::new(MockPcDb {
        char_obj: Mutex::new(json!({ "chaId": "c2", "name": "Clara" })),
        chat_obj: Mutex::new(json!({
            "id": "ch2",
            "scriptstate": {},
            "message": [{ "role": "char", "data": "Greeting", "chatId": "m0" }]
        })),
        modules: Mutex::new(vec![mod_obj]),
        display_bundle: Mutex::new(None),
    });

    client
        .post(format!("{base}/api/pc/poll"))
        .header("x-risustand-token", token)
        .json(&json!({
            "catalog": {
                "pcActiveCharIndex": -1,
                "characters": [{
                    "index": 0, "chaId": "c2", "name": "Clara",
                    "chats": [{ "index": 0, "id": "ch2", "name": "Room", "msgCount": 1 }]
                }]
            },
            "snapshot": {
                "charIndex": 0, "chatIndex": 0, "chatUuid": "ch2", "charName": "Clara",
                "totalMessages": 1,
                "charContext": { "charId": "c2", "name": "Clara" },
                "messages": [{ "index": 0, "role": "char", "raw": "Greeting", "chatId": "m0" }]
            }
        }))
        .send()
        .await
        .unwrap();

    let rpc = spawn_rpc_worker(base.clone(), token, db.clone());
    tokio::time::sleep(Duration::from_millis(60)).await;

    // 1) Normal chat turn runs editInput -> onInput -> onStart -> editRequest -> LLM -> editOutput -> onOutput
    let send_res: Value = client
        .post(format!("{base}/api/chat/send"))
        .header("x-risustand-token", token)
        .json(&json!({ "charIndex": 0, "chatIndex": 0, "text": "hello foo" }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(send_res["ok"], true);

    for _ in 0..80 {
        if db.chat_obj.lock().unwrap()["message"]
            .as_array()
            .unwrap()
            .len()
            == 3
        {
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }

    {
        let reqs = mock_llm.requests.lock().unwrap();
        assert_eq!(reqs.len(), 1);
        let req_str = reqs[0]["messages"].to_string();
        assert!(req_str.contains("hello BAR"), "req messages: {req_str}");
        assert!(
            req_str.contains("[REQ_INJECTED]"),
            "req messages: {req_str}"
        );
    }
    {
        let chat = db.chat_obj.lock().unwrap().clone();
        assert_eq!(chat["scriptstate"]["$in_seen"], "hello BAR");
        assert_eq!(chat["message"].as_array().unwrap().len(), 3);
        assert_eq!(chat["message"][1]["data"], "hello BAR");
        assert_eq!(chat["message"][2]["data"], "raw CLEAN reply [ON_OUT]");
    }

    // 2) Turn with $block_next = "1": onStart calls stopChat(), unstages user message, does NOT call LLM
    {
        let mut chat = db.chat_obj.lock().unwrap();
        chat["scriptstate"]["$block_next"] = json!("1");
    }
    let stop_res: Value = client
        .post(format!("{base}/api/chat/send"))
        .header("x-risustand-token", token)
        .json(&json!({ "charIndex": 0, "chatIndex": 0, "text": "blocked foo" }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(stop_res["ok"], true);

    for _ in 0..80 {
        let st: Value = client
            .get(format!("{base}/api/state"))
            .header("x-risustand-token", token)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        if st["directGenerating"] == false && st["lastDirectRun"].is_object() {
            // Wait until run 2 finishes (if started)
            if db.chat_obj.lock().unwrap()["scriptstate"]["$in_seen"] == "blocked BAR" {
                break;
            }
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }

    assert_eq!(mock_llm.requests.lock().unwrap().len(), 1);
    assert_eq!(
        db.chat_obj.lock().unwrap()["message"]
            .as_array()
            .unwrap()
            .len(),
        3
    );

    rpc.abort();
    h.abort();
    mock_h.abort();
}

#[tokio::test]
async fn pc_poll_rebuilds_snapshot_via_edit_display_lua_and_regex() {
    let dir = temp_test_dir("rs_p4_disp");
    let _cleanup = DirCleanup(dir.clone());
    let token = "tok-p4-disp";
    let (base, _state, h) = spawn_relay(&dir, token, RelayConfig::default()).await;
    let client = Client::new();

    let lua_code = r#"
listenEdit("editDisplay", function(id, text)
    return "LUA:" .. text
end)
"#;
    let char_obj = json!({ "chaId": "c3", "name": "Dina" });
    let mod_obj = json!({
        "id": "m-regex-disp",
        "name": "RegexDisp",
        "regex": [{
            "type": "editdisplay",
            "in": "raw_tok",
            "out": "REPLACED_TOK",
            "ableFlag": true,
            "flag": "g"
        }],
        "trigger": [{ "effect": [{ "type": "triggerlua", "code": lua_code }] }]
    });
    let db = Arc::new(MockPcDb {
        char_obj: Mutex::new(char_obj.clone()),
        chat_obj: Mutex::new(json!({
            "id": "ch3",
            "scriptstate": {},
            "message": [{ "role": "char", "data": "say raw_tok", "chatId": "m0" }]
        })),
        modules: Mutex::new(vec![mod_obj.clone()]),
        display_bundle: Mutex::new(Some(json!({
            "charObj": char_obj,
            "modules": [mod_obj],
            "globalChatVariables": {},
            "globalDisplayScripts": []
        }))),
    });

    let rpc = spawn_rpc_worker(base.clone(), token, db.clone());
    tokio::time::sleep(Duration::from_millis(60)).await;

    client
        .post(format!("{base}/api/pc/poll"))
        .header("x-risustand-token", token)
        .json(&json!({
            "catalog": {
                "pcActiveCharIndex": 0,
                "characters": [{ "index": 0, "chaId": "c3", "name": "Dina", "chats": [{ "index": 0, "id": "ch3" }] }]
            },
            "snapshot": {
                "charIndex": 0, "chatIndex": 0, "chatUuid": "ch3", "charName": "Dina",
                "totalMessages": 1,
                "chatModules": [{ "id": "m-regex-disp", "enabled": true }],
                "charContext": { "charId": "c3", "name": "Dina" },
                "messages": [{ "index": 0, "role": "char", "raw": "say raw_tok", "html": "say raw_tok", "chatId": "m0" }]
            }
        }))
        .send()
        .await
        .unwrap();

    let st: Value = client
        .get(format!("{base}/api/state"))
        .header("x-risustand-token", token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(
        st["snapshot"]["messages"][0]["html"],
        "LUA:say REPLACED_TOK"
    );

    rpc.abort();
    h.abort();
}

#[tokio::test]
async fn display_lua_resolves_char_global_lore_css_raw_img_eq_and_preserves_leave_hud() {
    let dir = temp_test_dir("rs_p4_sr_disp");
    let _cleanup = DirCleanup(dir.clone());
    let token = "tok-p4-sr-disp";
    let (base, _state, h) = spawn_relay(&dir, token, RelayConfig::default()).await;
    let client = Client::new();

    let lua_code = r#"
listenEdit("editDisplay", function(id, text)
    local lbs = getLoreBooks(id, "sr_cfg")
    local prefix = (#lbs > 0 and lbs[1].content) or "missing"
    local out = text:gsub('<sr%-img%s+outfit="([^"]+)"%s+emotion="([^"]+)"%s+place="([^"]+)"%s*/>',
        '<div data-cfg="' .. prefix .. '" style="background-image: url(\'{{raw::bg_corridor}}\')"><img="%1_%2"></div>')
    out = out:gsub('<sr%-status[^>]*/>', '')
    return out
end)
"#;
    let full_char = json!({
        "chaId": "c-sr",
        "name": "세령, 휴학 중",
        "additionalAssets": [
            ["denim_smile", "assets/denim_smile.png"],
            ["bg_corridor", "assets/bg_corridor.png"]
        ],
        "globalLore": [
            { "comment": "sr_cfg", "content": "lore_ok", "alwaysActive": false }
        ],
        "triggerscript": [
            { "effect": [{ "type": "triggerlua", "code": lua_code }] }
        ]
    });
    // Slim bundle intentionally omits globalLore to exercise the db.getCharacter fallback too
    let slim_char = json!({
        "chaId": "c-sr",
        "name": "세령, 휴학 중",
        "additionalAssets": [
            ["denim_smile", "assets/denim_smile.png"],
            ["bg_corridor", "assets/bg_corridor.png"]
        ],
        "triggerscript": [
            { "effect": [{ "type": "triggerlua", "code": lua_code }] }
        ]
    });
    let raw_msg = "“커피요.”\n\n<statusdata>\n📖 Leave HUD · 2026.11.05\n• 얽결: 호기심\n</statusdata>\n\n<sr-img outfit=\"denim\" emotion=\"smile\" place=\"none\"/>\n<sr-status time=\"2026-11-05 22:10\"/>";
    let db = Arc::new(MockPcDb {
        char_obj: Mutex::new(full_char),
        chat_obj: Mutex::new(json!({
            "id": "ch-sr",
            "scriptstate": {},
            "message": [{ "role": "char", "data": raw_msg, "chatId": "m-sr-0" }]
        })),
        modules: Mutex::new(vec![]),
        display_bundle: Mutex::new(Some(json!({
            "charObj": slim_char,
            "modules": [],
            "globalChatVariables": {},
            "globalDisplayScripts": []
        }))),
    });

    let rpc = spawn_rpc_worker(base.clone(), token, db.clone());
    tokio::time::sleep(Duration::from_millis(60)).await;

    client
        .post(format!("{base}/api/pc/poll"))
        .header("x-risustand-token", token)
        .json(&json!({
            "catalog": {
                "pcActiveCharIndex": 0,
                "characters": [{ "index": 0, "chaId": "c-sr", "name": "세령, 휴학 중", "chats": [{ "index": 0, "id": "ch-sr" }] }]
            },
            "snapshot": {
                "charIndex": 0, "chatIndex": 0, "chatUuid": "ch-sr", "charName": "세령, 휴학 중",
                "totalMessages": 1,
                "charContext": { "charId": "c-sr", "name": "세령, 휴학 중" },
                "messages": [{ "index": 0, "role": "char", "raw": raw_msg, "html": raw_msg, "chatId": "m-sr-0" }]
            }
        }))
        .send()
        .await
        .unwrap();

    let st: Value = client
        .get(format!("{base}/api/state"))
        .header("x-risustand-token", token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let html = st["snapshot"]["messages"][0]["html"].as_str().unwrap_or("");
    let text = st["snapshot"]["messages"][0]["text"].as_str().unwrap_or("");
    let imgs = st["snapshot"]["messages"][0]["images"]
        .as_array()
        .cloned()
        .unwrap_or_default();

    assert!(
        html.contains("data-cfg=\"lore_ok\""),
        "char globalLore must be visible to Lua editDisplay: {html}"
    );
    assert!(
        html.contains("background-image: url('/api/asset/"),
        "CSS url({{{{raw::...}}}}) must resolve to /api/asset/: {html}"
    );
    assert!(
        html.contains("<img class=\"msg-img\" src=\"/api/asset/"),
        "<img=\"...\"> shorthand must resolve to <img class=\"msg-img\" src=\"/api/asset/...\" />: {html}"
    );
    assert!(
        html.contains("<details class=\"leave-hud-card\">") && html.contains("• 억결: 호기심"),
        "Leave <statusdata> HUD card and 억결 normalization must be preserved after Lua editDisplay: {html}"
    );
    assert!(!html.contains("<sr-img") && !html.contains("<sr-status"));
    assert_eq!(
        imgs.len(),
        2,
        "both CSS background and <img> assets must be recorded in images"
    );
    assert_eq!(text, "“커피요.”");

    rpc.abort();
    h.abort();
}
