// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
use super::*;
use crate::types::{BoxFuture, ModuleHost, ModuleLlmResponse, ToggleContext};

struct DummyHost;
impl ModuleHost for DummyHost {
    fn is_rpc_connected(&self) -> BoxFuture<'_, bool> {
        Box::pin(async { false })
    }
    fn rpc_invoke(&self, _: &str, _: Vec<Value>, _: u64) -> BoxFuture<'_, Result<Value, String>> {
        Box::pin(async { Ok(Value::Null) })
    }
    fn get_toggle_context(&self) -> BoxFuture<'_, ToggleContext> {
        Box::pin(async { ToggleContext::default() })
    }
    fn get_remote_toggle_values(&self) -> BoxFuture<'_, HashMap<String, String>> {
        Box::pin(async { HashMap::new() })
    }
    fn run_llm(&self, _: ModuleLlmRequest, _: &str) -> BoxFuture<'_, ModuleLlmResponse> {
        Box::pin(async {
            ModuleLlmResponse {
                ok: false,
                result: String::new(),
            }
        })
    }
    fn generate_image(&self, _: ModuleImageRequest) -> BoxFuture<'_, Result<String, String>> {
        Box::pin(async { Ok(String::new()) })
    }
    fn on_trigger_notice(&self, _: TriggerNotice) -> BoxFuture<'_, ()> {
        Box::pin(async {})
    }
    fn begin_activity(&self, _: &str, _: &str, _: &str) -> BoxFuture<'_, Option<String>> {
        Box::pin(async { None })
    }
    fn end_activity(&self, _: Option<String>) -> BoxFuture<'_, ()> {
        Box::pin(async {})
    }
}

async fn build_test_engine(code: &str) -> mlua::Result<EngineHolder> {
    let entry = TriggerLuaEntry {
        key: "test".into(),
        source_name: "test".into(),
        source_id: "test".into(),
        source_kind: "module".into(),
        code: code.into(),
        low_level_access: false,
    };
    let ctx = Arc::new(Mutex::new(ActiveTurnCtx::default()));
    let host: Arc<dyn ModuleHost> = Arc::new(DummyHost);
    build_lua_engine(&entry, ctx, host).await
}

#[tokio::test]
async fn lua_sandbox_blocks_os_date_panic_bytecode_and_infinite_loop() {
    let eng = build_test_engine("").await.expect("empty engine");
    let date_res: mlua::Result<String> = eng.lua.load(r#"return os.date("%")"#).eval();
    assert!(date_res.is_err());

    let bc_res: mlua::Result<LuaValue> = eng
        .lua
        .load(r#"local f, err = load("\27Lua"); assert(f == nil and err ~= nil); return true"#)
        .eval();
    assert!(bc_res.is_ok());

    reset_lua_instruction_budget(&eng.lua);
    let loop_res: mlua::Result<()> = eng.lua.load("while true do end").exec();
    assert!(loop_res.is_err());
}

#[tokio::test]
async fn lua_cut_chat_and_insert_chat_handle_indices() {
    let entry = TriggerLuaEntry {
        key: "cut".into(),
        source_name: "cut".into(),
        source_id: "cut".into(),
        source_kind: "module".into(),
        code: "".into(),
        low_level_access: false,
    };
    let ctx = Arc::new(Mutex::new(ActiveTurnCtx {
        chat_obj: Some(json!({ "message": [{"data":"a"},{"data":"b"},{"data":"c"}] })),
        ..Default::default()
    }));
    let host: Arc<dyn ModuleHost> = Arc::new(DummyHost);
    let eng = build_lua_engine(&entry, ctx.clone(), host).await.unwrap();
    eng.lua.load("cutChat('id', 0, -1)").exec().unwrap();
    {
        let left = ctx.lock().unwrap().chat_obj.clone().unwrap();
        assert_eq!(left["message"].as_array().unwrap().len(), 2);
    }
    eng.lua
        .load("insertChat('id', 1, 'user', 'mid')")
        .exec()
        .unwrap();
    let after = ctx.lock().unwrap().chat_obj.clone().unwrap();
    let msgs = after["message"].as_array().unwrap();
    assert_eq!(msgs.len(), 3);
    assert_eq!(msgs[1]["role"], "user");
    assert_eq!(msgs[1]["data"], "mid");
}
