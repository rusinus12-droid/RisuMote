use std::net::SocketAddr;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::body::Body;
use axum::extract::{Path as AxumPath, Query, State};
use axum::http::{header, StatusCode};
use axum::response::IntoResponse;
use axum::routing::{get, post};
use axum::{Json, Router};
use reqwest::Client;
use risustand_core::config::{ModelProfile, RelayConfig};
use risustand_media::build_single_file_zip;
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
struct MockExternalState {
    novelai_reqs: Mutex<Vec<Value>>,
    comfy_reqs: Mutex<Vec<Value>>,
    fish_tts_reqs: Mutex<Vec<Value>>,
    openai_tts_reqs: Mutex<Vec<Value>>,
    llm_reqs: Mutex<Vec<Value>>,
}

async fn spawn_mock_externals() -> (String, Arc<MockExternalState>, tokio::task::JoinHandle<()>) {
    let mstate = Arc::new(MockExternalState::default());

    async fn handle_novelai(
        State(ms): State<Arc<MockExternalState>>,
        Json(v): Json<Value>,
    ) -> impl IntoResponse {
        ms.novelai_reqs.lock().unwrap().push(v);
        let png = [0x89u8, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 1, 2, 3, 4];
        let zip = build_single_file_zip("image_0.png", &png, true);
        (
            StatusCode::OK,
            [(header::CONTENT_TYPE, "application/zip")],
            Body::from(zip),
        )
    }

    async fn handle_comfy_prompt(
        State(ms): State<Arc<MockExternalState>>,
        Json(v): Json<Value>,
    ) -> Json<Value> {
        ms.comfy_reqs.lock().unwrap().push(v);
        Json(json!({ "prompt_id": "pid-1" }))
    }

    async fn handle_comfy_history(AxumPath(pid): AxumPath<String>) -> Json<Value> {
        json!({
            pid: {
                "outputs": {
                    "9": {
                        "images": [{ "filename": "comfy_01.png", "subfolder": "", "type": "output" }]
                    }
                }
            }
        })
        .into()
    }

    async fn handle_comfy_view(Query(_q): Query<Value>) -> impl IntoResponse {
        let png = [0x89u8, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 9, 8, 7, 6];
        (
            StatusCode::OK,
            [(header::CONTENT_TYPE, "image/png")],
            Body::from(png.to_vec()),
        )
    }

    async fn handle_fish_tts(
        State(ms): State<Arc<MockExternalState>>,
        Json(v): Json<Value>,
    ) -> impl IntoResponse {
        ms.fish_tts_reqs.lock().unwrap().push(v);
        let audio = b"ID3\x03\x00MOCK_FISH_AUDIO".to_vec();
        (
            StatusCode::OK,
            [(header::CONTENT_TYPE, "audio/mpeg")],
            Body::from(audio),
        )
    }

    async fn handle_openai_tts(
        State(ms): State<Arc<MockExternalState>>,
        Json(v): Json<Value>,
    ) -> impl IntoResponse {
        ms.openai_tts_reqs.lock().unwrap().push(v);
        let audio = b"RIFF\x00\x00\x00\x00WAVEMOCK_OA".to_vec();
        (
            StatusCode::OK,
            [(header::CONTENT_TYPE, "audio/wav")],
            Body::from(audio),
        )
    }

    async fn handle_fish_health() -> Json<Value> {
        Json(json!({ "status": "ok" }))
    }

    async fn handle_fish_defaults() -> Json<Value> {
        Json(json!({ "model_family": "s2-pro", "chunk_length": 200 }))
    }

    async fn handle_fish_refs() -> impl IntoResponse {
        let mp = rmpv::Value::Map(vec![(
            rmpv::Value::String("reference_ids".into()),
            rmpv::Value::Array(vec![
                rmpv::Value::String("aria_ref".into()),
                rmpv::Value::String("narrator_ref".into()),
            ]),
        )]);
        let mut buf = Vec::new();
        rmpv::encode::write_value(&mut buf, &mp).unwrap();
        (
            StatusCode::OK,
            [(header::CONTENT_TYPE, "application/msgpack")],
            Body::from(buf),
        )
    }

    async fn handle_openai_models() -> Json<Value> {
        Json(json!({
            "data": [{ "id": "tts-1" }, { "id": "qwen3-tts-custom" }]
        }))
    }

    async fn handle_llm(
        State(ms): State<Arc<MockExternalState>>,
        Json(v): Json<Value>,
    ) -> Json<Value> {
        ms.llm_reqs.lock().unwrap().push(v.clone());
        let msgs_str = v["messages"].to_string();
        let content = if msgs_str.contains("Character Voice Casting") {
            json!({
                "characters": [
                    {
                        "name": "Aria",
                        "aliases": ["Princess"],
                        "gender": "female",
                        "personality": "Playful knight",
                        "speechStyle": "Bright cadence",
                        "voiceId": "aria_ref",
                        "dialogueTag": "playful",
                        "thoughtTag": "whispering"
                    }
                ]
            })
            .to_string()
        } else {
            json!({
                "characterProfiles": [
                    {
                        "name": "Aria",
                        "gender": "female",
                        "personality": "Calm strategist",
                        "dialogueTag": "calm",
                        "thoughtTag": "whispering"
                    }
                ],
                "segments": [
                    { "kind": "narration", "speaker": "Narrator", "gender": "neutral", "tone": "calm", "text": "Wind blew softly." },
                    { "kind": "dialogue", "speaker": "Aria", "gender": "female", "tone": "playful", "text": "Good morning!" }
                ]
            })
            .to_string()
        };
        Json(json!({
            "id": "chatcmpl-tts",
            "model": "gpt-mock",
            "choices": [{ "message": { "role": "assistant", "content": content } }],
            "usage": { "prompt_tokens": 10, "completion_tokens": 10, "total_tokens": 20 }
        }))
    }

    let app = Router::new()
        .route("/ai/generate-image", post(handle_novelai))
        .route("/prompt", post(handle_comfy_prompt))
        .route("/history/{pid}", get(handle_comfy_history))
        .route("/view", get(handle_comfy_view))
        .route("/v1/tts", post(handle_fish_tts))
        .route("/v1/audio/speech", post(handle_openai_tts))
        .route("/v1/health", get(handle_fish_health))
        .route("/v1/tts/defaults", get(handle_fish_defaults))
        .route("/v1/references/list", get(handle_fish_refs))
        .route("/v1/models", get(handle_openai_models))
        .route("/v1/chat/completions", post(handle_llm))
        .with_state(mstate.clone());

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let handle_task = tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    (format!("http://{addr}"), mstate, handle_task)
}

#[tokio::test]
async fn lua_generate_image_novelai_and_comfyui_via_rpc() {
    let dir = temp_test_dir("rs_p5_img");
    let _cleanup = DirCleanup(dir.clone());
    let token = "tok-p5-img";
    let (mock_base, ext, mock_h) = spawn_mock_externals().await;
    let (base, state, h) = spawn_relay(&dir, token, RelayConfig::default()).await;
    let client = Client::new();

    let lua_code = r#"
makeArt = async(function(id)
    local tok = generateImage(id, "1girl, silver hair", "blurry", { orientation = "portrait" }):await()
    setChatVar(id, "art_tok", tok)
end)
"#;
    let db_cfg = Arc::new(Mutex::new(json!({
        "sdProvider": "novelai",
        "NAIImgUrl": format!("{mock_base}/ai/generate-image"),
        "NAIApiKey": "nai-test-key",
        "NAIImgModel": "nai-diffusion-4-5-full"
    })));
    let char_obj = json!({
        "chaId": "c-art",
        "name": "ArtBot",
        "lowLevelAccess": true,
        "sdData": { "positive": "masterpiece", "negative": "lowres" },
        "triggerscript": [{ "effect": [{ "type": "triggerlua", "code": lua_code }] }]
    });
    let chat_obj = Arc::new(Mutex::new(json!({
        "id": "ch-art",
        "scriptstate": {},
        "message": [{ "role": "char", "data": "hi", "chatId": "m0" }]
    })));

    client
        .post(format!("{base}/api/pc/poll"))
        .header("x-risustand-token", token)
        .json(&json!({
            "catalog": { "characters": [{ "index": 0, "chaId": "c-art", "name": "ArtBot", "chats": [{ "index": 0, "id": "ch-art" }] }] },
            "snapshot": { "charIndex": 0, "chatIndex": 0, "chatUuid": "ch-art", "charName": "ArtBot", "totalMessages": 1, "messages": [] }
        }))
        .send()
        .await
        .unwrap();

    let created_inlays = Arc::new(Mutex::new(Vec::<Value>::new()));
    let rpc = {
        let base = base.clone();
        let db_cfg = db_cfg.clone();
        let chat_obj = chat_obj.clone();
        let created_inlays = created_inlays.clone();
        tokio::spawn(async move {
            let cli = Client::new();
            loop {
                let Ok(resp) = cli
                    .post(format!("{base}/api/pc/rpc-wait"))
                    .header("x-risustand-token", token)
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
                        "db.getCharacter" => char_obj.clone(),
                        "db.getChat" => chat_obj.lock().unwrap().clone(),
                        "db.setChat" => {
                            *chat_obj.lock().unwrap() = call["args"][2].clone();
                            json!({ "ok": true, "persistedToDisk": true })
                        }
                        "db.getActiveModules" => {
                            json!({ "modules": [], "globalChatVariables": {} })
                        }
                        "db.getImageGenConfig" => db_cfg.lock().unwrap().clone(),
                        "asset.createInlay" => {
                            created_inlays.lock().unwrap().push(call["args"][0].clone());
                            json!(format!("inlay-id-{}", created_inlays.lock().unwrap().len()))
                        }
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
    };
    tokio::time::sleep(Duration::from_millis(60)).await;

    // 1) NovelAI ZIP + V4 payload via PC config
    let r1: Value = client
        .post(format!("{base}/api/triggers/run"))
        .header("x-risustand-token", token)
        .json(&json!({ "charIndex": 0, "chatIndex": 0, "trigger": "makeArt" }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(r1["handled"], true);
    assert_eq!(
        chat_obj.lock().unwrap()["scriptstate"]["$art_tok"],
        "{{inlay::inlay-id-1}}"
    );
    {
        let nai_reqs = ext.novelai_reqs.lock().unwrap();
        assert_eq!(nai_reqs.len(), 1);
        assert_eq!(nai_reqs[0]["parameters"]["width"], 832);
        assert_eq!(nai_reqs[0]["parameters"]["height"], 1216);
        assert!(nai_reqs[0]["input"]
            .as_str()
            .unwrap()
            .contains("masterpiece, 1girl, silver hair"));
    }

    // 2) ComfyUI via custom config + local fallback inlay when configured via /api/router/config
    client
        .post(format!("{base}/api/router/config"))
        .header("x-risustand-token", token)
        .json(&json!({
            "imageGen": {
                "source": "custom",
                "provider": "comfyui",
                "apiUrl": mock_base,
                "comfyWorkflowJson": "{\"6\":{\"inputs\":{\"text\":\"{{risu_prompt}}\",\"seed\":1}}}"
            }
        }))
        .send()
        .await
        .unwrap();

    let r2: Value = client
        .post(format!("{base}/api/triggers/run"))
        .header("x-risustand-token", token)
        .json(&json!({ "charIndex": 0, "chatIndex": 0, "trigger": "makeArt" }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(r2["handled"], true);
    assert_eq!(
        chat_obj.lock().unwrap()["scriptstate"]["$art_tok"],
        "{{inlay::inlay-id-2}}"
    );
    {
        let c_reqs = ext.comfy_reqs.lock().unwrap();
        assert_eq!(c_reqs.len(), 1);
        assert!(c_reqs[0]["prompt"]["6"]["inputs"]["text"]
            .as_str()
            .unwrap()
            .contains("1girl, silver hair"));
    }

    let _ = state.fallback_inlays.read().await.len();
    rpc.abort();
    h.abort();
    mock_h.abort();
}

#[tokio::test]
async fn tts_full_lifecycle_analyze_scripts_cast_synthesize_and_models() {
    let dir = temp_test_dir("rs_p5_tts");
    let _cleanup = DirCleanup(dir.clone());
    let token = "tok-p5-tts";
    let (mock_base, ext, mock_h) = spawn_mock_externals().await;

    let mut cfg = RelayConfig {
        active_profile_id: "p1".into(),
        profiles: vec![ModelProfile {
            id: "p1".into(),
            name: "Mock LLM".into(),
            provider_type: "openai_compat".into(),
            base_url: format!("{mock_base}/v1/chat/completions"),
            api_key: "sk-llm".into(),
            model: "gpt-mock".into(),
            ..Default::default()
        }],
        ..Default::default()
    };
    cfg.translator.use_active_profile = true;

    let (base, _state, h) = spawn_relay(&dir, token, cfg).await;
    let client = Client::new();

    // Seed active snapshot
    client
        .post(format!("{base}/api/pc/poll"))
        .header("x-risustand-token", token)
        .json(&json!({
            "snapshot": {
                "charIndex": 0,
                "chatIndex": 0,
                "charName": "Aria",
                "personaName": "Bob",
                "charContext": {
                    "charId": "cha-aria",
                    "name": "Aria",
                    "desc": "Silver-haired knight"
                },
                "messages": [{ "index": 0, "role": "char", "text": "Good morning!" }]
            }
        }))
        .send()
        .await
        .unwrap();

    // 1) Configure Fish TTS endpoint via /api/router/config (verifying key sanitization)
    let cfg_res: Value = client
        .post(format!("{base}/api/router/config"))
        .header("x-risustand-token", token)
        .json(&json!({
            "tts": {
                "provider": "fish_local",
                "apiUrl": mock_base,
                "apiKey": "fish-secret-1234",
                "parseMode": "llm"
            }
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(cfg_res["tts"].get("apiKey").is_none());
    assert_eq!(cfg_res["tts"]["hasKey"], true);
    assert_eq!(cfg_res["tts"]["keyPreview"], "fish...1234");
    assert_eq!(cfg_res["tts"]["apiUrl"], format!("{mock_base}/v1/tts"));

    // 2) Voice profiles upsert + delete
    let vp_res: Value = client
        .post(format!("{base}/api/tts/voice-profiles"))
        .header("x-risustand-token", token)
        .json(&json!({
            "group": "fish",
            "action": "upsert",
            "item": { "id": "aria_ref", "label": "Aria Voice", "gender": "female" }
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(vp_res["tts"]["voiceProfiles"]["fish"][0]["id"], "aria_ref");

    // 3) Analyze-bot-cast with mock LLM
    let cast_res: Value = client
        .post(format!("{base}/api/tts/analyze-bot-cast"))
        .header("x-risustand-token", token)
        .json(&json!({ "botKey": "cha-aria" }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(cast_res["ok"], true);
    assert_eq!(cast_res["botKey"], "cha-aria");
    assert_eq!(cast_res["characters"][0]["name"], "Aria");
    assert_eq!(cast_res["characters"][0]["voiceId"], "aria_ref");

    // 4) Analyze script -> LLM runs once, auto-saves script, second call hits saved store
    let a1: Value = client
        .post(format!("{base}/api/tts/analyze"))
        .header("x-risustand-token", token)
        .json(&json!({ "text": "Wind blew softly. \"Good morning!\"", "botKey": "cha-aria" }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(a1["ok"], true);
    assert_eq!(a1["modeUsed"], "llm");
    assert_eq!(a1["scriptSaved"], true);
    assert_eq!(a1["scriptHit"], false);
    assert_eq!(a1["segments"][1]["voiceId"], "aria_ref");
    let script_key = a1["scriptKey"].as_str().unwrap().to_string();

    let a2: Value = client
        .post(format!("{base}/api/tts/analyze"))
        .header("x-risustand-token", token)
        .json(&json!({ "scriptKey": script_key }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(a2["scriptHit"], true);

    // 5) Script save / get / list / delete
    let save_res: Value = client
        .post(format!("{base}/api/tts/script/save"))
        .header("x-risustand-token", token)
        .json(&json!({
            "scriptKey": script_key,
            "botKey": "cha-aria",
            "segments": [{ "kind": "dialogue", "speaker": "Aria", "tone": "happy", "text": "Edited line!" }]
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(save_res["script"]["manuallyEdited"], true);

    let list_res: Value = client
        .get(format!("{base}/api/tts/scripts?botKey=cha-aria"))
        .header("x-risustand-token", token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(list_res["total"], 1);

    let got_res: Value = client
        .post(format!("{base}/api/tts/script/get"))
        .header("x-risustand-token", token)
        .json(&json!({ "scriptKey": script_key }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(got_res["exists"], true);
    assert_eq!(got_res["script"]["segments"][0]["text"], "Edited line!");

    // 6) Synthesize -> Fish MISS then HIT
    let seg_payload = json!({
        "segment": { "kind": "dialogue", "speaker": "Aria", "tone": "happy", "text": "Let's go!" },
        "botKey": "cha-aria"
    });
    let s1 = client
        .post(format!("{base}/api/tts/synthesize"))
        .header("x-risustand-token", token)
        .json(&seg_payload)
        .send()
        .await
        .unwrap();
    assert_eq!(s1.status(), 200);
    assert_eq!(s1.headers().get("x-tts-cache").unwrap(), "MISS");
    assert_eq!(s1.headers().get("x-tts-voice").unwrap(), "aria_ref");
    let bytes1 = s1.bytes().await.unwrap();
    assert!(bytes1.starts_with(b"ID3"));

    let s2 = client
        .post(format!("{base}/api/tts/synthesize"))
        .header("x-risustand-token", token)
        .json(&seg_payload)
        .send()
        .await
        .unwrap();
    assert_eq!(s2.headers().get("x-tts-cache").unwrap(), "HIT");
    assert_eq!(ext.fish_tts_reqs.lock().unwrap().len(), 1);
    assert!(ext.fish_tts_reqs.lock().unwrap()[0]["text"]
        .as_str()
        .unwrap()
        .contains("[happy] Let's go!"));

    // 7) Test connection via OpenAI override
    let test_res = client
        .post(format!("{base}/api/tts/test"))
        .header("x-risustand-token", token)
        .json(&json!({
            "text": "Test openAI wav",
            "ttsOverride": {
                "provider": "openai_compat_local",
                "apiUrl": format!("{mock_base}/v1/audio/speech"),
                "format": "wav"
            },
            "voiceId": "Sohee"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(test_res.status(), 200);
    assert_eq!(test_res.headers().get("content-type").unwrap(), "audio/wav");
    assert_eq!(ext.openai_tts_reqs.lock().unwrap().len(), 1);

    // 8) List models against mock Fish msgpack references & OpenAI models
    let models_fish: Value = client
        .post(format!("{base}/api/tts/models"))
        .header("x-risustand-token", token)
        .json(&json!({ "group": "fish", "apiUrl": format!("{mock_base}/v1/tts") }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(models_fish["healthy"], true);
    assert_eq!(models_fish["voices"], json!(["aria_ref", "narrator_ref"]));

    let models_qwen: Value = client
        .post(format!("{base}/api/tts/models"))
        .header("x-risustand-token", token)
        .json(&json!({ "group": "qwen", "apiUrl": format!("{mock_base}/v1/audio/speech") }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(models_qwen["healthy"], true);
    assert_eq!(models_qwen["models"][0]["id"], "tts-1");

    // 9) Discover & Delete script
    let disc: Value = client
        .get(format!("{base}/api/tts/discover"))
        .header("x-risustand-token", token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(disc["ok"], true);
    assert!(disc["presets"].as_array().unwrap().len() >= 5);

    let del_res: Value = client
        .post(format!("{base}/api/tts/script/delete"))
        .header("x-risustand-token", token)
        .json(&json!({ "scriptKey": script_key }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(del_res["deleted"], true);

    h.abort();
    mock_h.abort();
}

#[tokio::test]
async fn tts_analyze_aux_inherit_falls_back_to_active_profile() {
    let dir = temp_test_dir("rs_p5_aux_inherit");
    let _cleanup = DirCleanup(dir.clone());
    let token = "tok-p5-aux";
    let (mock_base, ext, mock_h) = spawn_mock_externals().await;

    let mut cfg = RelayConfig {
        active_profile_id: "p1".into(),
        aux_profile_id: "inherit".into(),
        profiles: vec![ModelProfile {
            id: "p1".into(),
            name: "Active Mock".into(),
            provider_type: "openai_compat".into(),
            base_url: format!("{mock_base}/v1/chat/completions"),
            api_key: "sk-llm".into(),
            model: "gpt-mock".into(),
            ..Default::default()
        }],
        ..Default::default()
    };
    cfg.tts.llm_source = "aux".into();

    let (base, _state, h) = spawn_relay(&dir, token, cfg).await;
    let client = Client::new();

    let res = client
        .post(format!("{base}/api/tts/analyze"))
        .header("x-risustand-token", token)
        .json(&json!({
            "text": "\"안녕!\"",
            "mode": "hybrid"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 200);
    let body: Value = res.json().await.unwrap();
    assert_eq!(body["ok"], true);
    assert!(!ext.llm_reqs.lock().unwrap().is_empty());

    h.abort();
    mock_h.abort();
}
