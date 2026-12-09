// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
use super::*;
use crate::types::{
    BoxFuture, ModuleImageRequest, ModuleLlmRequest, ModuleLlmResponse, ToggleContext,
    TriggerNotice,
};

struct MockHost {
    llm_calls: Mutex<Vec<ModuleLlmRequest>>,
    notices: Mutex<Vec<TriggerNotice>>,
    rpc_connected: Mutex<bool>,
    rpc_responses: Mutex<HashMap<String, Value>>,
}

impl MockHost {
    fn new() -> Self {
        Self {
            llm_calls: Mutex::new(Vec::new()),
            notices: Mutex::new(Vec::new()),
            rpc_connected: Mutex::new(false),
            rpc_responses: Mutex::new(HashMap::new()),
        }
    }
}

impl ModuleHost for MockHost {
    fn is_rpc_connected(&self) -> BoxFuture<'_, bool> {
        let v = *self.rpc_connected.lock().unwrap();
        Box::pin(async move { v })
    }

    fn rpc_invoke(
        &self,
        method: &str,
        _args: Vec<Value>,
        _timeout_ms: u64,
    ) -> BoxFuture<'_, Result<Value, String>> {
        let hit = self.rpc_responses.lock().unwrap().get(method).cloned();
        let method = method.to_string();
        Box::pin(async move { hit.ok_or_else(|| format!("no mock for {method}")) })
    }

    fn get_toggle_context(&self) -> BoxFuture<'_, ToggleContext> {
        Box::pin(async {
            ToggleContext {
                preset_toggle_syntax: "test_flag=Test\n".to_string(),
                global_toggle_values: HashMap::from([(
                    "toggle_foo".to_string(),
                    "bar".to_string(),
                )]),
                ..Default::default()
            }
        })
    }

    fn get_remote_toggle_values(&self) -> BoxFuture<'_, HashMap<String, String>> {
        Box::pin(async { HashMap::new() })
    }

    fn run_llm(
        &self,
        req: ModuleLlmRequest,
        _source_label: &str,
    ) -> BoxFuture<'_, ModuleLlmResponse> {
        self.llm_calls.lock().unwrap().push(req);
        Box::pin(async {
            ModuleLlmResponse {
                ok: true,
                result: "lua-llm-ok".to_string(),
            }
        })
    }

    fn generate_image(&self, _req: ModuleImageRequest) -> BoxFuture<'_, Result<String, String>> {
        Box::pin(async { Ok("{{inlay::img1}}".to_string()) })
    }

    fn on_trigger_notice(&self, notice: TriggerNotice) -> BoxFuture<'_, ()> {
        self.notices.lock().unwrap().push(notice);
        Box::pin(async {})
    }

    fn begin_activity(
        &self,
        _kind: &str,
        _name: &str,
        _phase: &str,
    ) -> BoxFuture<'_, Option<String>> {
        Box::pin(async { Some("act-1".to_string()) })
    }

    fn end_activity(&self, _id: Option<String>) -> BoxFuture<'_, ()> {
        Box::pin(async {})
    }
}

fn make_module(code: &str, low_level: bool) -> Value {
    json!({
        "id": "mod-1",
        "name": "TestMod",
        "lowLevelAccess": low_level,
        "regex": [
            {
                "type": "editoutput",
                "in": "BAD",
                "out": "GOOD",
                "ableFlag": true,
                "flag": "g"
            }
        ],
        "trigger": [
            {
                "effect": [
                    { "type": "triggerlua", "code": code }
                ]
            }
        ]
    })
}

#[tokio::test]
async fn lua_triggers_state_chat_and_low_level_llm() {
    let host = Arc::new(MockHost::new());
    let adapter = ModuleAdapter::new(host.clone());
    let code = r#"
onInput = async(function(id)
local cur = getState(id, "count") or 0
setState(id, "count", cur + 1)
setChatVar(id, "gv", getGlobalVar(id, "foo"))
local tok = getTokens(id, "hello world"):await()
setChatVar(id, "toks", tostring(tok))
setChatVar(id, "hashed", hash(id, "abc"))
end)

onOutput = async(function(id)
local r = LLM(id, { { role = "user", content = "summarize" } }):await()
if r.success then
    local idx = getChatLength(id) - 1
    setChat(id, idx, getChatData(id, idx) .. " | " .. r.result)
end
end)

function stopNow(id)
stopChat(id)
end
"#;
    let mod1 = make_module(code, true);
    let char_obj = json!({ "name": "Alice", "desc": "Knight", "firstMessage": "Hi" });
    let chat_obj = json!({
        "message": [
            { "role": "user", "data": "ping" },
            { "role": "char", "data": "pong" }
        ],
        "scriptstate": {}
    });

    adapter
        .prepare_turn(TurnPrepOptions {
            char_index: 0,
            chat_index: 0,
            char_obj: Some(char_obj),
            chat_obj: Some(chat_obj),
            modules_override: Some(vec![mod1]),
            persona_name: "Bob".into(),
            ..Default::default()
        })
        .await;

    let in_res = adapter.run_trigger_mode("input", "", None).await;
    assert!(in_res.handled);
    assert!(!in_res.stop_sending);

    let out_res = adapter.run_trigger_mode("output", "", None).await;
    assert!(out_res.handled);
    assert_eq!(host.llm_calls.lock().unwrap().len(), 1);

    let (_, final_chat) = adapter.get_turn_objects();
    let final_chat = final_chat.unwrap();
    assert_eq!(final_chat["scriptstate"]["$__count"], "1");
    assert_eq!(final_chat["scriptstate"]["$gv"], "bar");
    assert_eq!(final_chat["scriptstate"]["$toks"], "3");
    assert_eq!(
        final_chat["scriptstate"]["$hashed"],
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
    assert_eq!(final_chat["message"][1]["data"], "pong | lua-llm-ok");

    adapter.end_turn().await;
}

#[tokio::test]
async fn lua_listen_edit_denies_low_level_and_edits_request_and_output() {
    let host = Arc::new(MockHost::new());
    let adapter = ModuleAdapter::new(host.clone());
    let code = r#"
listenEdit("editRequest", async(function(id, msgs)
local r = LLM(id, { { role = "user", content = "nope" } }):await()
table.insert(msgs, { role = "system", content = r.result })
return msgs
end))

listenEdit("editOutput", function(id, text)
return text .. " [edited]"
end)
"#;
    let mod1 = make_module(code, true);
    adapter
        .prepare_turn(TurnPrepOptions {
            char_index: 0,
            chat_index: 0,
            char_obj: Some(json!({ "name": "A" })),
            chat_obj: Some(json!({ "message": [], "scriptstate": {} })),
            modules_override: Some(vec![mod1]),
            ..Default::default()
        })
        .await;

    let edited_req = adapter
        .run_edit_phase(
            "editRequest",
            json!([{ "role": "user", "content": "hi" }]),
            json!({}),
            false,
        )
        .await;
    let arr = edited_req.as_array().unwrap();
    assert_eq!(arr.len(), 2);
    assert_eq!(arr[1]["content"], "Low level access is required");
    assert_eq!(host.llm_calls.lock().unwrap().len(), 0);

    let edited_out = adapter
        .run_edit_phase("editOutput", json!("this is BAD"), json!({}), false)
        .await;
    assert_eq!(edited_out, json!("this is GOOD [edited]"));

    adapter.end_turn().await;
}

#[tokio::test]
async fn manual_trigger_layer1_and_layer2_pause_resume() {
    let host = Arc::new(MockHost::new());
    let adapter = ModuleAdapter::new(host.clone());

    let layer1_char = json!({
        "name": "Char",
        "triggerscript": [
            {
                "type": "manual",
                "comment": "menu_inc",
                "effect": [
                    { "type": "setvar", "var": "gold", "operator": "+=", "value": "5" }
                ]
            }
        ]
    });
    let chat = json!({ "scriptstate": { "$gold": "10" }, "message": [] });
    let r1 = adapter
        .run_manual_trigger(ManualTriggerOptions {
            char_index: 0,
            chat_index: 0,
            char_obj: Some(layer1_char),
            chat_obj: Some(chat),
            modules_override: Some(vec![]),
            trigger_name: "menu_inc".into(),
            ..Default::default()
        })
        .await;
    assert!(r1.handled);
    assert!(r1.pause.is_none());
    assert_eq!(r1.chat_obj.unwrap()["scriptstate"]["$gold"], "15");

    let code = r#"
askWizard = async(function(id)
local name = alertInput(id, "Enter name"):await()
local pick = alertSelect(id, { "Sword", "Staff" }, "Choose weapon"):await()
setChatVar(id, "wiz", name .. ":" .. pick)
end)
"#;
    let mod_p = make_module(code, false);
    let r2 = adapter
        .run_manual_trigger(ManualTriggerOptions {
            char_index: 0,
            chat_index: 0,
            char_obj: Some(json!({ "name": "C" })),
            chat_obj: Some(json!({ "scriptstate": {}, "message": [] })),
            modules_override: Some(vec![mod_p.clone()]),
            trigger_name: "askWizard".into(),
            prompt_answers: vec![],
            ..Default::default()
        })
        .await;
    assert!(r2.handled);
    let pause1 = r2.pause.unwrap();
    assert_eq!(pause1.kind, "prompt_input");
    assert_eq!(pause1.message, "Enter name");

    let r3 = adapter
        .run_manual_trigger(ManualTriggerOptions {
            char_index: 0,
            chat_index: 0,
            char_obj: Some(json!({ "name": "C" })),
            chat_obj: Some(json!({ "scriptstate": {}, "message": [] })),
            modules_override: Some(vec![mod_p.clone()]),
            trigger_name: "askWizard".into(),
            prompt_answers: vec!["Merlin".into()],
            ..Default::default()
        })
        .await;
    let pause2 = r3.pause.unwrap();
    assert_eq!(pause2.kind, "prompt_select");
    assert_eq!(pause2.options, vec!["Sword", "Staff"]);

    let r4 = adapter
        .run_manual_trigger(ManualTriggerOptions {
            char_index: 0,
            chat_index: 0,
            char_obj: Some(json!({ "name": "C" })),
            chat_obj: Some(json!({ "scriptstate": {}, "message": [] })),
            modules_override: Some(vec![mod_p]),
            trigger_name: "askWizard".into(),
            prompt_answers: vec!["Merlin".into(), "1".into()],
            ..Default::default()
        })
        .await;
    assert!(r4.handled);
    assert!(r4.pause.is_none());
    assert_eq!(r4.chat_obj.unwrap()["scriptstate"]["$wiz"], "Merlin:1");
}

#[tokio::test]
async fn interaction_button_and_form_triggers() {
    let host = Arc::new(MockHost::new());
    let adapter = ModuleAdapter::new(host);
    let code = r#"
function onButtonClick(id, code)
setChatVar(id, "clicked", code)
return true
end
function onFormSubmit(id, key, payloadJson)
local p = json.decode(payloadJson)
setChatVar(id, "submitted", key .. "=" .. tostring(p.data.hp or ""))
end
"#;
    let mod_i = make_module(code, false);
    let btn = adapter
        .run_interaction(InteractionOptions {
            char_index: 0,
            chat_index: 0,
            char_obj: Some(json!({ "name": "C" })),
            chat_obj: Some(json!({ "scriptstate": {}, "message": [] })),
            modules_override: Some(vec![mod_i.clone()]),
            kind: "button".into(),
            code: "attack_1".into(),
            ..Default::default()
        })
        .await;
    assert!(btn.handled);
    assert_eq!(btn.chat_obj.unwrap()["scriptstate"]["$clicked"], "attack_1");

    let form = adapter
        .run_interaction(InteractionOptions {
            char_index: 0,
            chat_index: 0,
            char_obj: Some(json!({ "name": "C" })),
            chat_obj: Some(json!({ "scriptstate": {}, "message": [] })),
            modules_override: Some(vec![mod_i]),
            kind: "form".into(),
            key: "stats".into(),
            form_values: json!({ "hp": "100" }),
            ..Default::default()
        })
        .await;
    assert!(form.handled);
    assert_eq!(
        form.chat_obj.unwrap()["scriptstate"]["$submitted"],
        "stats=100"
    );
}

#[tokio::test]
async fn lua_json_null_is_nil_plain_llm_and_empty_set_full_chat_works() {
    let host = Arc::new(MockHost::new());
    let adapter = ModuleAdapter::new(host.clone());
    let code = r#"
function runCheck(id)
local decoded = json.decode('{"present":true,"absent":null}')
local absentTruthy = decoded.absent and "yes" or "no"
setChatVar(id, "absent_truthy", absentTruthy)

local r = LLM(id, "plain prompt string"):await()
setChatVar(id, "plain_res", tostring(r.result or ""))

setFullChat(id, {})
return true
end
"#;
    let mod_chk = make_module(code, true);
    let res = adapter
        .run_manual_trigger(ManualTriggerOptions {
            char_index: 0,
            chat_index: 0,
            char_obj: Some(json!({ "name": "C" })),
            chat_obj: Some(json!({
                "scriptstate": {},
                "message": [
                    { "role": "user", "data": "old user" },
                    { "role": "char", "data": "old char" }
                ]
            })),
            modules_override: Some(vec![mod_chk]),
            trigger_name: "runCheck".into(),
            ..Default::default()
        })
        .await;
    assert!(res.handled);
    let final_chat = res.chat_obj.unwrap();
    assert_eq!(final_chat["scriptstate"]["$absent_truthy"], "no");
    assert_eq!(final_chat["scriptstate"]["$plain_res"], "lua-llm-ok");
    assert_eq!(final_chat["message"], json!([]));

    let llm_calls = host.llm_calls.lock().unwrap();
    assert_eq!(llm_calls.len(), 1);
    assert_eq!(
        llm_calls[0].messages,
        vec![json!({ "role": "user", "content": "plain prompt string" })]
    );
}
