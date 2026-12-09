// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! CBS context construction from snapshots for plugins.

#[allow(unused_imports)]
use super::*;

pub(crate) fn build_cbs_ctx_from_snapshot(
    snap: Option<&Value>,
    catalog: &Value,
    msg_role: &str,
    msg_index: Option<isize>,
) -> CbsContext {
    let mut cbs = CbsContext {
        msg_role: msg_role.to_string(),
        chat_index: msg_index,
        ..Default::default()
    };

    let Some(obj) = snap.and_then(Value::as_object) else {
        return cbs;
    };
    let char_ctx = obj.get("charContext").and_then(Value::as_object);
    cbs.char_name = obj
        .get("charName")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            char_ctx
                .and_then(|c| c.get("name"))
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
        })
        .unwrap_or("Character")
        .to_string();
    cbs.persona_name = resolve_active_persona_name(snap, catalog);
    if let Some(cc) = char_ctx {
        cbs.persona_prompt = cc
            .get("personaPrompt")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        cbs.desc = cc
            .get("desc")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        cbs.note = cc
            .get("note")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        cbs.global_note = cc
            .get("replaceGlobalNote")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        cbs.first_message = cc
            .get("firstMessage")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        cbs.user_icon_url = cc
            .get("personaIcon")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        cbs.char_image_url = cc
            .get("charImage")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        if let Some(arr) = cc.get("charAssetNames").and_then(Value::as_array) {
            cbs.char_asset_names = arr
                .iter()
                .filter_map(|x| x.as_str().map(str::to_string))
                .collect();
        }
        if let Some(arr) = cc.get("emotionNames").and_then(Value::as_array) {
            cbs.emotion_names = arr
                .iter()
                .filter_map(|x| x.as_str().map(str::to_string))
                .collect();
        }
    }

    cbs.chat_vars = json_map_to_string_map(obj.get("chatVariables"));
    cbs.global_vars = json_map_to_string_map(obj.get("globalToggleValues"));
    if obj
        .get("useLocallySetGlobalVariables")
        .and_then(Value::as_bool)
        == Some(true)
    {
        for (k, v) in json_map_to_string_map(obj.get("localToggleValues")) {
            cbs.global_vars.insert(k, v);
        }
    }

    if let Some(msgs) = obj.get("messages").and_then(Value::as_array) {
        let mut list = Vec::new();
        for m in msgs {
            let Some(mo) = m.as_object() else { continue };
            let is_first = mo.get("isFirstMessage").and_then(Value::as_bool) == Some(true);
            let idx = mo.get("index").and_then(Value::as_i64).unwrap_or(0);
            if is_first || idx < 0 {
                continue;
            }
            let role = if mo.get("role").and_then(Value::as_str) == Some("user") {
                "user".to_string()
            } else {
                "assistant".to_string()
            };
            let content = mo
                .get("raw")
                .or_else(|| mo.get("text"))
                .or_else(|| mo.get("html"))
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            list.push(CbsChatItem {
                role,
                content,
                memo: None,
            });
        }
        let total = obj
            .get("totalMessages")
            .and_then(Value::as_u64)
            .map(|n| n as isize)
            .unwrap_or(list.len() as isize);
        cbs.last_message_id = Some((total - 1).max(0));
        cbs.chat_list = list;
    }

    cbs
}

pub(crate) fn build_cbs_ctx_from_eval_args(ctx: &Value) -> CbsContext {
    let mut cbs = CbsContext::default();
    if let Some(obj) = ctx.as_object() {
        if let Some(s) = obj.get("charName").and_then(Value::as_str) {
            cbs.char_name = s.to_string();
        }
        if let Some(s) = obj.get("personaName").and_then(Value::as_str) {
            cbs.persona_name = s.to_string();
        }
        if let Some(s) = obj.get("personaPrompt").and_then(Value::as_str) {
            cbs.persona_prompt = s.to_string();
        }
        if let Some(s) = obj.get("desc").and_then(Value::as_str) {
            cbs.desc = s.to_string();
        }
        if let Some(s) = obj.get("note").and_then(Value::as_str) {
            cbs.note = s.to_string();
        }
        if let Some(s) = obj.get("globalNote").and_then(Value::as_str) {
            cbs.global_note = s.to_string();
        }
        if let Some(s) = obj.get("firstMessage").and_then(Value::as_str) {
            cbs.first_message = s.to_string();
        }
        if let Some(s) = obj.get("msgRole").and_then(Value::as_str) {
            cbs.msg_role = s.to_string();
        }
        if let Some(idx) = risumote_core::lenient_serde::json_to_i64(obj.get("chatIndex")) {
            cbs.chat_index = Some(idx as isize);
        }
        if let Some(last_id) = risumote_core::lenient_serde::json_to_i64(obj.get("lastMessageId")) {
            cbs.last_message_id = Some(last_id as isize);
        }
        if let Some(arr) = obj.get("chatList").and_then(Value::as_array) {
            cbs.chat_list = arr
                .iter()
                .filter_map(|item| {
                    let o = item.as_object()?;
                    let role = o
                        .get("role")
                        .and_then(Value::as_str)
                        .unwrap_or("char")
                        .to_string();
                    let content = o
                        .get("content")
                        .or_else(|| o.get("data"))
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    let memo = o.get("memo").and_then(Value::as_str).map(str::to_string);
                    Some(CbsChatItem {
                        role,
                        content,
                        memo,
                    })
                })
                .collect();
        }
        cbs.chat_vars = json_map_to_string_map(obj.get("chatVars"));
        cbs.global_vars = json_map_to_string_map(obj.get("globalVars"));
        cbs.temp_vars = json_map_to_string_map(obj.get("tempVars"));
        cbs.slots = json_map_to_string_map(obj.get("slots"));
    }
    cbs
}
