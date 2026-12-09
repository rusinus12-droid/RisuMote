// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! CBS evaluation against the active turn context.

#[allow(unused_imports)]
use super::*;

pub fn run_cbs_on_ctx(
    ctx: &mut ActiveTurnCtx,
    text: &str,
    msg_index: Option<isize>,
    last_msg_id: Option<isize>,
) -> String {
    let mut c_vars = BTreeMap::new();
    if let Some(scriptstate) = ctx
        .chat_obj
        .as_ref()
        .and_then(|c| c.get("scriptstate"))
        .and_then(Value::as_object)
    {
        for (k, v) in scriptstate {
            let clean = k.strip_prefix('$').unwrap_or(k);
            if clean.is_empty() {
                continue;
            }
            let str_val = match v {
                Value::Null => String::new(),
                Value::String(s) => s.clone(),
                Value::Bool(b) => b.to_string(),
                Value::Number(n) => n.to_string(),
                other => serde_json::to_string(other).unwrap_or_default(),
            };
            c_vars.insert(clean.to_string(), str_val);
        }
    }

    let raw_msgs = ctx
        .chat_obj
        .as_ref()
        .and_then(|c| c.get("message"))
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[]);

    let chat_list: Vec<CbsChatItem> = raw_msgs
        .iter()
        .map(|m| {
            let role = if m.get("role").and_then(Value::as_str) == Some("user") {
                "user"
            } else {
                "assistant"
            };
            let content = m
                .get("data")
                .or_else(|| m.get("content"))
                .or_else(|| m.get("text"))
                .or_else(|| m.get("raw"))
                .map(value_to_string)
                .unwrap_or_default();
            CbsChatItem {
                role: role.to_string(),
                content,
                memo: None,
            }
        })
        .collect();

    let eff_last = last_msg_id.unwrap_or_else(|| (chat_list.len() as isize - 1).max(0));
    let eff_idx = msg_index.unwrap_or(eff_last);
    let prev_vars = c_vars.clone();

    let g_vars: BTreeMap<String, String> = ctx
        .global_vars
        .iter()
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();

    let mut cbs_ctx = CbsContext {
        char_name: ctx
            .char_obj
            .as_ref()
            .and_then(|c| c.get("name"))
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .unwrap_or("Character")
            .to_string(),
        persona_name: if ctx.persona_name.is_empty() {
            "User".to_string()
        } else {
            ctx.persona_name.clone()
        },
        chat_vars: c_vars,
        global_vars: g_vars,
        chat_list,
        chat_index: Some(eff_idx),
        last_message_id: Some(eff_last),
        ..Default::default()
    };

    let result = eval_preset_cbs(text, &mut cbs_ctx);
    if let Some(chat_obj) = ctx.chat_obj.as_mut().and_then(Value::as_object_mut) {
        if !chat_obj.get("scriptstate").is_some_and(Value::is_object) {
            chat_obj.insert("scriptstate".into(), Value::Object(Map::new()));
        }
        if let Some(ss) = chat_obj
            .get_mut("scriptstate")
            .and_then(Value::as_object_mut)
        {
            for (k, next_val) in &cbs_ctx.chat_vars {
                if prev_vars.get(k) == Some(next_val) {
                    continue;
                }
                let key_name = if k.starts_with('$') {
                    k.clone()
                } else {
                    format!("${k}")
                };
                ss.insert(key_name, Value::String(next_val.clone()));
            }
        }
    }
    result
}
