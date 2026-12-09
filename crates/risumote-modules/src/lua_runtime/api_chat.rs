// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! Lua host API: debug logging, chat variables/metadata and chat message mutation.

#[allow(unused_imports)]
use super::*;

pub(crate) fn register_chat_api(
    lua: &Lua,
    globals: &Table,
    entry: &TriggerLuaEntry,
    active_ctx: &Arc<Mutex<ActiveTurnCtx>>,
) -> mlua::Result<()> {
    // Debug logging
    {
        let sname = entry.source_name.clone();
        globals.set(
            "print",
            lua.create_function(move |_, args: MultiValue| {
                tracing::debug!("[Module:{}] {}", sname, format_lua_args_for_log(args));
                Ok(())
            })?,
        )?;
    }
    {
        let sname = entry.source_name.clone();
        globals.set(
            "log",
            lua.create_function(move |_, args: MultiValue| {
                tracing::debug!("[Module:{}] {}", sname, format_lua_args_for_log(args));
                Ok(())
            })?,
        )?;
    }
    {
        let sname = entry.source_name.clone();
        globals.set(
            "logMain",
            lua.create_function(move |_, args: MultiValue| {
                tracing::debug!("[Module:{}] {}", sname, format_lua_args_for_log(args));
                Ok(())
            })?,
        )?;
    }

    // Chat variables & state
    {
        let ctx_arc = active_ctx.clone();
        globals.set(
            "getChatVar",
            lua.create_function(move |_, args: MultiValue| {
                let key = args
                    .into_iter()
                    .nth(1)
                    .map(|v| lua_val_to_string(&v))
                    .unwrap_or_default();
                let k = if key.starts_with('$') {
                    key
                } else {
                    format!("${key}")
                };
                let ctx = ctx_arc.lock().expect("active_ctx lock");
                let hit = ctx
                    .chat_obj
                    .as_ref()
                    .and_then(|c| c.get("scriptstate"))
                    .and_then(Value::as_object)
                    .and_then(|ss| ss.get(&k))
                    .filter(|v| !v.is_null())
                    .map(value_to_string);
                Ok(hit.unwrap_or_else(|| "null".to_string()))
            })?,
        )?;
    }
    {
        let ctx_arc = active_ctx.clone();
        globals.set(
            "setChatVar",
            lua.create_function(move |_, args: MultiValue| {
                let mut it = args.into_iter();
                let _id = it.next();
                let raw_k = it.next().map(|v| lua_val_to_string(&v)).unwrap_or_default();
                let val_opt = it.next();
                let k = if raw_k.starts_with('$') {
                    raw_k
                } else {
                    format!("${raw_k}")
                };
                let mut ctx = ctx_arc.lock().expect("active_ctx lock");
                if let Some(chat_obj) = ctx.chat_obj.as_mut().and_then(Value::as_object_mut) {
                    if !chat_obj.get("scriptstate").is_some_and(Value::is_object) {
                        chat_obj.insert("scriptstate".into(), Value::Object(Map::new()));
                    }
                    if let Some(ss) = chat_obj
                        .get_mut("scriptstate")
                        .and_then(Value::as_object_mut)
                    {
                        match val_opt {
                            Some(v) if !v.is_nil() => {
                                ss.insert(k, Value::String(lua_val_to_string(&v)));
                            }
                            _ => {
                                ss.remove(&k);
                            }
                        }
                    }
                }
                Ok(())
            })?,
        )?;
    }
    {
        let ctx_arc = active_ctx.clone();
        globals.set(
            "getGlobalVar",
            lua.create_function(move |_, args: MultiValue| {
                let k = args
                    .into_iter()
                    .nth(1)
                    .map(|v| lua_val_to_string(&v))
                    .unwrap_or_default();
                let ctx = ctx_arc.lock().expect("active_ctx lock");
                if let Some(val) = ctx.global_vars.get(&k) {
                    return Ok(val.clone());
                }
                if !k.starts_with("toggle_") {
                    if let Some(val) = ctx.global_vars.get(&format!("toggle_{k}")) {
                        return Ok(val.clone());
                    }
                }
                Ok("null".to_string())
            })?,
        )?;
    }

    // Character & chat metadata
    {
        let ctx_arc = active_ctx.clone();
        globals.set(
            "getName",
            lua.create_function(move |_, _: MultiValue| {
                let ctx = ctx_arc.lock().expect("active_ctx lock");
                Ok(ctx
                    .char_obj
                    .as_ref()
                    .and_then(|c| c.get("name"))
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                    .unwrap_or("Character")
                    .to_string())
            })?,
        )?;
    }
    {
        let ctx_arc = active_ctx.clone();
        globals.set(
            "getCharacterName",
            lua.create_function(move |_, _: MultiValue| {
                let ctx = ctx_arc.lock().expect("active_ctx lock");
                Ok(ctx
                    .char_obj
                    .as_ref()
                    .and_then(|c| c.get("name"))
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                    .unwrap_or("Character")
                    .to_string())
            })?,
        )?;
    }
    {
        let ctx_arc = active_ctx.clone();
        globals.set(
            "getPersonaName",
            lua.create_function(move |_, _: MultiValue| {
                let ctx = ctx_arc.lock().expect("active_ctx lock");
                Ok(if ctx.persona_name.is_empty() {
                    "User".to_string()
                } else {
                    ctx.persona_name.clone()
                })
            })?,
        )?;
    }
    {
        let ctx_arc = active_ctx.clone();
        globals.set(
            "getPersonaDescription",
            lua.create_function(move |_, _: MultiValue| {
                let mut ctx = ctx_arc.lock().expect("active_ctx lock");
                let prompt = ctx.persona_prompt.clone();
                Ok(run_cbs_on_ctx(&mut ctx, &prompt, None, None))
            })?,
        )?;
    }
    {
        let ctx_arc = active_ctx.clone();
        globals.set(
            "getCharacterDescription",
            lua.create_function(move |_, _: MultiValue| {
                let ctx = ctx_arc.lock().expect("active_ctx lock");
                Ok(ctx
                    .char_obj
                    .as_ref()
                    .and_then(|c| c.get("desc"))
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string())
            })?,
        )?;
    }
    {
        let ctx_arc = active_ctx.clone();
        globals.set(
            "getDescription",
            lua.create_function(move |_, _: MultiValue| {
                let ctx = ctx_arc.lock().expect("active_ctx lock");
                Ok(ctx
                    .char_obj
                    .as_ref()
                    .and_then(|c| c.get("desc"))
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string())
            })?,
        )?;
    }
    {
        let ctx_arc = active_ctx.clone();
        globals.set(
            "getBackgroundEmbedding",
            lua.create_function(move |_, _: MultiValue| {
                let ctx = ctx_arc.lock().expect("active_ctx lock");
                Ok(ctx
                    .char_obj
                    .as_ref()
                    .and_then(|c| c.get("backgroundHTML"))
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string())
            })?,
        )?;
    }
    {
        let ctx_arc = active_ctx.clone();
        globals.set(
            "setName",
            lua.create_function(move |_, args: MultiValue| {
                let val = args
                    .into_iter()
                    .nth(1)
                    .map(|v| lua_val_to_string(&v))
                    .unwrap_or_default();
                let mut ctx = ctx_arc.lock().expect("active_ctx lock");
                if let Some(ch) = ctx.char_obj.as_mut().and_then(Value::as_object_mut) {
                    ch.insert("name".into(), Value::String(val));
                }
                Ok(())
            })?,
        )?;
    }
    {
        let ctx_arc = active_ctx.clone();
        globals.set(
            "setDescription",
            lua.create_function(move |_, args: MultiValue| {
                let val = args
                    .into_iter()
                    .nth(1)
                    .map(|v| lua_val_to_string(&v))
                    .unwrap_or_default();
                let mut ctx = ctx_arc.lock().expect("active_ctx lock");
                if let Some(ch) = ctx.char_obj.as_mut().and_then(Value::as_object_mut) {
                    ch.insert("desc".into(), Value::String(val));
                }
                Ok(())
            })?,
        )?;
    }
    {
        let ctx_arc = active_ctx.clone();
        globals.set(
            "getAuthorsNote",
            lua.create_function(move |_, _: MultiValue| {
                let ctx = ctx_arc.lock().expect("active_ctx lock");
                Ok(ctx
                    .chat_obj
                    .as_ref()
                    .and_then(|c| c.get("note"))
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string())
            })?,
        )?;
    }
    {
        let ctx_arc = active_ctx.clone();
        globals.set(
            "setAuthorsNote",
            lua.create_function(move |_, args: MultiValue| {
                let val = args
                    .into_iter()
                    .nth(1)
                    .map(|v| lua_val_to_string(&v))
                    .unwrap_or_default();
                let mut ctx = ctx_arc.lock().expect("active_ctx lock");
                if let Some(ch) = ctx.chat_obj.as_mut().and_then(Value::as_object_mut) {
                    ch.insert("note".into(), Value::String(val));
                }
                Ok(())
            })?,
        )?;
    }
    {
        let ctx_arc = active_ctx.clone();
        globals.set(
            "getCharacterFirstMessage",
            lua.create_function(move |_, _: MultiValue| {
                let ctx = ctx_arc.lock().expect("active_ctx lock");
                Ok(ctx
                    .char_obj
                    .as_ref()
                    .and_then(|c| c.get("firstMessage"))
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string())
            })?,
        )?;
    }
    {
        let ctx_arc = active_ctx.clone();
        globals.set(
            "getCharacterLastMessage",
            lua.create_function(move |_, _: MultiValue| {
                let ctx = ctx_arc.lock().expect("active_ctx lock");
                if let Some(msgs) = ctx
                    .chat_obj
                    .as_ref()
                    .and_then(|c| c.get("message"))
                    .and_then(Value::as_array)
                {
                    for m in msgs.iter().rev() {
                        if m.get("role").and_then(Value::as_str) == Some("char") {
                            return Ok(m
                                .get("data")
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .to_string());
                        }
                    }
                }
                Ok(ctx
                    .char_obj
                    .as_ref()
                    .and_then(|c| c.get("firstMessage"))
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string())
            })?,
        )?;
    }
    {
        let ctx_arc = active_ctx.clone();
        globals.set(
            "getUserLastMessage",
            lua.create_function(move |_, _: MultiValue| {
                let ctx = ctx_arc.lock().expect("active_ctx lock");
                if let Some(msgs) = ctx
                    .chat_obj
                    .as_ref()
                    .and_then(|c| c.get("message"))
                    .and_then(Value::as_array)
                {
                    for m in msgs.iter().rev() {
                        if m.get("role").and_then(Value::as_str) == Some("user") {
                            return Ok(m
                                .get("data")
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .to_string());
                        }
                    }
                }
                Ok(String::new())
            })?,
        )?;
    }
    globals.set(
        "getTokensMain",
        lua.create_function(|_, args: MultiValue| {
            let val = args
                .into_iter()
                .nth(1)
                .map(|v| lua_val_to_string(&v))
                .unwrap_or_default();
            Ok(estimate_token_count(&val) as i64)
        })?,
    )?;

    // Chat message mutation
    {
        let ctx_arc = active_ctx.clone();
        globals.set(
            "getChatLength",
            lua.create_function(move |_, _: MultiValue| {
                let ctx = ctx_arc.lock().expect("active_ctx lock");
                let len = ctx
                    .chat_obj
                    .as_ref()
                    .and_then(|c| c.get("message"))
                    .and_then(Value::as_array)
                    .map(Vec::len)
                    .unwrap_or(0);
                Ok(len as i64)
            })?,
        )?;
    }
    {
        let ctx_arc = active_ctx.clone();
        globals.set(
            "getChatData",
            lua.create_function(move |_, args: MultiValue| {
                let idx_raw = args
                    .into_iter()
                    .nth(1)
                    .and_then(|v| lua_val_to_f64(&v))
                    .unwrap_or(0.0) as isize;
                let ctx = ctx_arc.lock().expect("active_ctx lock");
                let Some(msgs) = ctx
                    .chat_obj
                    .as_ref()
                    .and_then(|c| c.get("message"))
                    .and_then(Value::as_array)
                else {
                    return Ok(String::new());
                };
                let Some(idx) = normalize_msg_idx(idx_raw, msgs.len()) else {
                    return Ok(String::new());
                };
                Ok(msgs[idx]
                    .get("data")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string())
            })?,
        )?;
    }
    {
        let ctx_arc = active_ctx.clone();
        globals.set(
            "getChatRole",
            lua.create_function(move |_, args: MultiValue| {
                let idx_raw = args
                    .into_iter()
                    .nth(1)
                    .and_then(|v| lua_val_to_f64(&v))
                    .unwrap_or(0.0) as isize;
                let ctx = ctx_arc.lock().expect("active_ctx lock");
                let Some(msgs) = ctx
                    .chat_obj
                    .as_ref()
                    .and_then(|c| c.get("message"))
                    .and_then(Value::as_array)
                else {
                    return Ok(String::new());
                };
                let Some(idx) = normalize_msg_idx(idx_raw, msgs.len()) else {
                    return Ok(String::new());
                };
                Ok(msgs[idx]
                    .get("role")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string())
            })?,
        )?;
    }
    {
        let ctx_arc = active_ctx.clone();
        globals.set(
            "getRecentChatsMain",
            lua.create_function(move |_, args: MultiValue| {
                let n = args
                    .into_iter()
                    .nth(1)
                    .and_then(|v| lua_val_to_f64(&v))
                    .unwrap_or(0.0)
                    .floor()
                    .max(0.0) as usize;
                let ctx = ctx_arc.lock().expect("active_ctx lock");
                let msgs = ctx
                    .chat_obj
                    .as_ref()
                    .and_then(|c| c.get("message"))
                    .and_then(Value::as_array)
                    .map(Vec::as_slice)
                    .unwrap_or(&[]);
                let start = msgs.len().saturating_sub(n);
                let now = chrono::Utc::now().timestamp_millis();
                let out: Vec<Value> = if n == 0 {
                    Vec::new()
                } else {
                    msgs[start..]
                        .iter()
                        .map(|m| {
                            let role = if m.get("role").and_then(Value::as_str) == Some("user") {
                                "user"
                            } else {
                                "char"
                            };
                            json!({
                                "role": role,
                                "data": m.get("data").and_then(Value::as_str).unwrap_or(""),
                                "time": m.get("time").and_then(Value::as_i64).unwrap_or(now),
                                "chatId": m.get("chatId").and_then(Value::as_str).unwrap_or(""),
                            })
                        })
                        .collect()
                };
                Ok(Value::Array(out).to_string())
            })?,
        )?;
    }
    {
        let ctx_arc = active_ctx.clone();
        globals.set(
            "getFullChatMain",
            lua.create_function(move |_, _: MultiValue| {
                let ctx = ctx_arc.lock().expect("active_ctx lock");
                let msgs = ctx
                    .chat_obj
                    .as_ref()
                    .and_then(|c| c.get("message"))
                    .and_then(Value::as_array)
                    .map(Vec::as_slice)
                    .unwrap_or(&[]);
                let now = chrono::Utc::now().timestamp_millis();
                let out: Vec<Value> = msgs
                    .iter()
                    .map(|m| {
                        let role = if m.get("role").and_then(Value::as_str) == Some("user") {
                            "user"
                        } else {
                            "char"
                        };
                        let mut obj = Map::new();
                        obj.insert("role".into(), Value::String(role.into()));
                        obj.insert(
                            "data".into(),
                            Value::String(
                                m.get("data").and_then(Value::as_str).unwrap_or("").into(),
                            ),
                        );
                        obj.insert(
                            "time".into(),
                            json!(m.get("time").and_then(Value::as_i64).unwrap_or(now)),
                        );
                        obj.insert(
                            "chatId".into(),
                            Value::String(
                                m.get("chatId").and_then(Value::as_str).unwrap_or("").into(),
                            ),
                        );
                        if let Some(saying) = m.get("saying").filter(|s| !s.is_null()) {
                            obj.insert("saying".into(), saying.clone());
                        }
                        Value::Object(obj)
                    })
                    .collect();
                Ok(Value::Array(out).to_string())
            })?,
        )?;
    }
    {
        let ctx_arc = active_ctx.clone();
        globals.set(
            "setFullChatMain",
            lua.create_function(move |_, args: MultiValue| {
                let arg = args.into_iter().nth(1);
                let parsed: Value = match arg {
                    Some(LuaValue::String(s)) => {
                        serde_json::from_str(&s.to_string_lossy()).unwrap_or(Value::Null)
                    }
                    Some(other) => lua_value_to_json(&other, 0),
                    None => Value::Null,
                };
                let empty_arr = Vec::new();
                let arr: &[Value] = match &parsed {
                    Value::Array(a) => a.as_slice(),
                    Value::Object(m) if m.is_empty() => empty_arr.as_slice(),
                    _ => return Ok(()),
                };
                let now = chrono::Utc::now().timestamp_millis();
                let mapped: Vec<Value> = arr
                    .iter()
                    .map(|m| {
                        let role = if m.get("role").and_then(Value::as_str) == Some("user") {
                            "user"
                        } else {
                            "char"
                        };
                        let mut obj = Map::new();
                        obj.insert("role".into(), Value::String(role.into()));
                        obj.insert(
                            "data".into(),
                            Value::String(
                                m.get("data").and_then(Value::as_str).unwrap_or("").into(),
                            ),
                        );
                        obj.insert(
                            "time".into(),
                            json!(m.get("time").and_then(Value::as_i64).unwrap_or(now)),
                        );
                        let cid = m
                            .get("chatId")
                            .and_then(Value::as_str)
                            .filter(|s| !s.is_empty())
                            .map(str::to_string)
                            .unwrap_or_else(new_uuid_v4);
                        obj.insert("chatId".into(), Value::String(cid));
                        if let Some(saying) = m.get("saying").filter(|s| !s.is_null()) {
                            obj.insert("saying".into(), saying.clone());
                        }
                        Value::Object(obj)
                    })
                    .collect();
                let mut ctx = ctx_arc.lock().expect("active_ctx lock");
                if let Some(chat_obj) = ctx.chat_obj.as_mut().and_then(Value::as_object_mut) {
                    chat_obj.insert("message".into(), Value::Array(mapped));
                }
                Ok(())
            })?,
        )?;
    }
    {
        let ctx_arc = active_ctx.clone();
        globals.set(
            "getChatMain",
            lua.create_function(move |_, args: MultiValue| {
                let Some(idx_f) = args.into_iter().nth(1).and_then(|v| lua_val_to_f64(&v)) else {
                    return Ok("null".to_string());
                };
                let ctx = ctx_arc.lock().expect("active_ctx lock");
                let Some(msgs) = ctx
                    .chat_obj
                    .as_ref()
                    .and_then(|c| c.get("message"))
                    .and_then(Value::as_array)
                else {
                    return Ok("null".to_string());
                };
                let Some(idx) = normalize_msg_idx(idx_f as isize, msgs.len()) else {
                    return Ok("null".to_string());
                };
                let m = &msgs[idx];
                let now = chrono::Utc::now().timestamp_millis();
                let role = if m.get("role").and_then(Value::as_str) == Some("user") {
                    "user"
                } else {
                    "char"
                };
                let mut obj = Map::new();
                obj.insert("role".into(), Value::String(role.into()));
                obj.insert(
                    "data".into(),
                    Value::String(m.get("data").and_then(Value::as_str).unwrap_or("").into()),
                );
                obj.insert(
                    "time".into(),
                    json!(m.get("time").and_then(Value::as_i64).unwrap_or(now)),
                );
                obj.insert(
                    "chatId".into(),
                    Value::String(m.get("chatId").and_then(Value::as_str).unwrap_or("").into()),
                );
                if let Some(saying) = m.get("saying").filter(|s| !s.is_null()) {
                    obj.insert("saying".into(), saying.clone());
                }
                Ok(Value::Object(obj).to_string())
            })?,
        )?;
    }
    {
        let ctx_arc = active_ctx.clone();
        globals.set(
            "setChat",
            lua.create_function(move |_, args: MultiValue| {
                let mut it = args.into_iter();
                let _id = it.next();
                let Some(idx_f) = it.next().and_then(|v| lua_val_to_f64(&v)) else {
                    return Ok(());
                };
                let data = it.next().map(|v| lua_val_to_string(&v)).unwrap_or_default();
                let mut ctx = ctx_arc.lock().expect("active_ctx lock");
                if let Some(msgs) = ctx
                    .chat_obj
                    .as_mut()
                    .and_then(|c| c.get_mut("message"))
                    .and_then(Value::as_array_mut)
                {
                    if let Some(idx) = normalize_msg_idx(idx_f as isize, msgs.len()) {
                        if let Some(obj) = msgs[idx].as_object_mut() {
                            obj.insert("data".into(), Value::String(data));
                        }
                    }
                }
                Ok(())
            })?,
        )?;
    }
    {
        let ctx_arc = active_ctx.clone();
        globals.set(
            "setChatRole",
            lua.create_function(move |_, args: MultiValue| {
                let mut it = args.into_iter();
                let _id = it.next();
                let Some(idx_f) = it.next().and_then(|v| lua_val_to_f64(&v)) else {
                    return Ok(());
                };
                let role_raw = it.next().map(|v| lua_val_to_string(&v)).unwrap_or_default();
                let role = if role_raw == "user" { "user" } else { "char" };
                let mut ctx = ctx_arc.lock().expect("active_ctx lock");
                if let Some(msgs) = ctx
                    .chat_obj
                    .as_mut()
                    .and_then(|c| c.get_mut("message"))
                    .and_then(Value::as_array_mut)
                {
                    if let Some(idx) = normalize_msg_idx(idx_f as isize, msgs.len()) {
                        if let Some(obj) = msgs[idx].as_object_mut() {
                            obj.insert("role".into(), Value::String(role.into()));
                        }
                    }
                }
                Ok(())
            })?,
        )?;
    }
    {
        let ctx_arc = active_ctx.clone();
        globals.set(
            "addChat",
            lua.create_function(move |_, args: MultiValue| {
                let mut it = args.into_iter();
                let _id = it.next();
                let role_raw = it.next().map(|v| lua_val_to_string(&v)).unwrap_or_default();
                let data = it.next().map(|v| lua_val_to_string(&v)).unwrap_or_default();
                let role = if role_raw == "user" { "user" } else { "char" };
                let mut ctx = ctx_arc.lock().expect("active_ctx lock");
                if let Some(chat_obj) = ctx.chat_obj.as_mut().and_then(Value::as_object_mut) {
                    if !chat_obj.get("message").is_some_and(Value::is_array) {
                        chat_obj.insert("message".into(), Value::Array(Vec::new()));
                    }
                    if let Some(arr) = chat_obj.get_mut("message").and_then(Value::as_array_mut) {
                        arr.push(json!({
                            "role": role,
                            "data": data,
                            "chatId": new_uuid_v4(),
                            "time": chrono::Utc::now().timestamp_millis(),
                        }));
                    }
                }
                Ok(())
            })?,
        )?;
    }
    {
        let ctx_arc = active_ctx.clone();
        globals.set(
            "insertChat",
            lua.create_function(move |_, args: MultiValue| {
                let mut it = args.into_iter();
                let _id = it.next();
                let idx_f = it.next().and_then(|v| lua_val_to_f64(&v)).unwrap_or(-1.0);
                let role_raw = it.next().map(|v| lua_val_to_string(&v)).unwrap_or_default();
                let data = it.next().map(|v| lua_val_to_string(&v)).unwrap_or_default();
                let role = if role_raw == "user" { "user" } else { "char" };
                let mut ctx = ctx_arc.lock().expect("active_ctx lock");
                if let Some(chat_obj) = ctx.chat_obj.as_mut().and_then(Value::as_object_mut) {
                    if !chat_obj.get("message").is_some_and(Value::is_array) {
                        chat_obj.insert("message".into(), Value::Array(Vec::new()));
                    }
                    if let Some(arr) = chat_obj.get_mut("message").and_then(Value::as_array_mut) {
                        let len = arr.len() as isize;
                        let raw_idx = idx_f as isize;
                        let pos = if raw_idx < 0 {
                            (len + raw_idx).max(0) as usize
                        } else {
                            (raw_idx as usize).min(arr.len())
                        };
                        arr.insert(
                            pos,
                            json!({
                                "role": role,
                                "data": data,
                                "chatId": new_uuid_v4(),
                                "time": chrono::Utc::now().timestamp_millis(),
                            }),
                        );
                    }
                }
                Ok(())
            })?,
        )?;
    }
    {
        let ctx_arc = active_ctx.clone();
        globals.set(
            "removeChat",
            lua.create_function(move |_, args: MultiValue| {
                let Some(idx_f) = args.into_iter().nth(1).and_then(|v| lua_val_to_f64(&v)) else {
                    return Ok(());
                };
                let mut ctx = ctx_arc.lock().expect("active_ctx lock");
                if let Some(msgs) = ctx
                    .chat_obj
                    .as_mut()
                    .and_then(|c| c.get_mut("message"))
                    .and_then(Value::as_array_mut)
                {
                    if let Some(idx) = normalize_msg_idx(idx_f as isize, msgs.len()) {
                        msgs.remove(idx);
                    }
                }
                Ok(())
            })?,
        )?;
    }
    {
        let ctx_arc = active_ctx.clone();
        globals.set(
            "cutChat",
            lua.create_function(move |_, args: MultiValue| {
                let mut it = args.into_iter();
                let _id = it.next();
                let s_opt = it.next().and_then(|v| lua_val_to_f64(&v));
                let e_opt = it.next().and_then(|v| lua_val_to_f64(&v));
                let mut ctx = ctx_arc.lock().expect("active_ctx lock");
                if let Some(msgs) = ctx
                    .chat_obj
                    .as_mut()
                    .and_then(|c| c.get_mut("message"))
                    .and_then(Value::as_array_mut)
                {
                    let len = msgs.len() as isize;
                    let norm = |opt: Option<f64>, default_val: isize| -> usize {
                        match opt {
                            Some(v) => {
                                let n = v as isize;
                                if n < 0 {
                                    (len + n).max(0) as usize
                                } else {
                                    (n.min(len)) as usize
                                }
                            }
                            None => default_val.max(0) as usize,
                        }
                    };
                    let s_clamped = norm(s_opt, 0);
                    let e_clamped = norm(e_opt, len);
                    *msgs = if s_clamped < e_clamped {
                        msgs[s_clamped..e_clamped].to_vec()
                    } else {
                        Vec::new()
                    };
                }
                Ok(())
            })?,
        )?;
    }
    Ok(())
}
