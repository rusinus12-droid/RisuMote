// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! Lua host API: lorebook discovery/upsert and CBS/hash helpers.

#[allow(unused_imports)]
use super::*;

pub(crate) fn register_lore_api(
    lua: &Lua,
    globals: &Table,
    active_ctx: &Arc<Mutex<ActiveTurnCtx>>,
) -> mlua::Result<()> {
    // Lorebook discovery & upsert
    {
        let ctx_arc = active_ctx.clone();
        globals.set(
            "getLoreBooksMain",
            lua.create_function(move |_, args: MultiValue| {
                let target = args
                    .into_iter()
                    .nth(1)
                    .map(|v| lua_val_to_string(&v))
                    .unwrap_or_default();
                let mut ctx = ctx_arc.lock().expect("active_ctx lock");
                let mut pool = Vec::new();
                if let Some(arr) = ctx
                    .chat_obj
                    .as_ref()
                    .and_then(|c| c.get("localLore"))
                    .and_then(Value::as_array)
                {
                    pool.extend(arr.iter().cloned());
                }
                if let Some(arr) = ctx
                    .char_obj
                    .as_ref()
                    .and_then(|c| c.get("globalLore"))
                    .and_then(Value::as_array)
                {
                    pool.extend(arr.iter().cloned());
                }
                for m in &ctx.modules {
                    if let Some(arr) = m.get("lorebook").and_then(Value::as_array) {
                        pool.extend(arr.iter().cloned());
                    }
                }
                let mut matches = Vec::new();
                for b in pool {
                    let Some(mut obj) = b.as_object().cloned() else {
                        continue;
                    };
                    if obj.get("comment").and_then(Value::as_str) != Some(target.as_str()) {
                        continue;
                    }
                    let raw_content = obj
                        .get("content")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    let evaluated = run_cbs_on_ctx(&mut ctx, &raw_content, None, None);
                    obj.insert("content".into(), Value::String(evaluated));
                    matches.push(Value::Object(obj));
                }
                Ok(Value::Array(matches).to_string())
            })?,
        )?;
    }
    {
        let ctx_arc = active_ctx.clone();
        globals.set(
            "loadLoreBooksMain",
            lua.create_function(move |_, _: MultiValue| {
                let mut ctx = ctx_arc.lock().expect("active_ctx lock");
                let mut pool = Vec::new();
                if let Some(arr) = ctx
                    .chat_obj
                    .as_ref()
                    .and_then(|c| c.get("localLore"))
                    .and_then(Value::as_array)
                {
                    pool.extend(arr.iter().cloned());
                }
                if let Some(arr) = ctx
                    .char_obj
                    .as_ref()
                    .and_then(|c| c.get("globalLore"))
                    .and_then(Value::as_array)
                {
                    pool.extend(arr.iter().cloned());
                }
                for m in &ctx.modules {
                    if let Some(arr) = m.get("lorebook").and_then(Value::as_array) {
                        pool.extend(arr.iter().cloned());
                    }
                }
                let mut out = Vec::new();
                for b in pool {
                    let Some(obj) = b.as_object() else {
                        continue;
                    };
                    let always = obj
                        .get("alwaysActive")
                        .and_then(Value::as_bool)
                        .unwrap_or(false);
                    let mode = obj.get("mode").and_then(Value::as_str).unwrap_or("");
                    if !always || mode == "folder" {
                        continue;
                    }
                    let raw_content = obj
                        .get("content")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    let evaluated = run_cbs_on_ctx(&mut ctx, &raw_content, None, None);
                    out.push(json!({ "data": evaluated, "role": "system" }));
                }
                Ok(Value::Array(out).to_string())
            })?,
        )?;
    }
    {
        let ctx_arc = active_ctx.clone();
        globals.set(
            "upsertLocalLoreBookMain",
            lua.create_function(move |_, args: MultiValue| {
                let mut it = args.into_iter();
                let _id = it.next();
                let name = it.next().map(|v| lua_val_to_string(&v)).unwrap_or_default();
                let content = it.next().map(|v| lua_val_to_string(&v)).unwrap_or_default();
                let opt_json = it.next().map(|v| lua_val_to_string(&v)).unwrap_or_default();
                let opts: Value = if opt_json.is_empty() {
                    json!({})
                } else {
                    serde_json::from_str(&opt_json).unwrap_or_else(|_| json!({}))
                };
                let key = opts
                    .get("key")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                    .unwrap_or(&name)
                    .to_string();
                let secondkey = opts
                    .get("secondkey")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                let insertorder = opts
                    .get("insertorder")
                    .and_then(Value::as_i64)
                    .unwrap_or(100);
                let always_active = opts
                    .get("alwaysActive")
                    .and_then(Value::as_bool)
                    .unwrap_or(true);
                let selective = opts
                    .get("selective")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);

                let mut ctx = ctx_arc.lock().expect("active_ctx lock");
                let Some(chat_obj) = ctx.chat_obj.as_mut().and_then(Value::as_object_mut) else {
                    return Ok(());
                };
                if !chat_obj.get("localLore").is_some_and(Value::is_array) {
                    chat_obj.insert("localLore".into(), Value::Array(Vec::new()));
                }
                let Some(arr) = chat_obj.get_mut("localLore").and_then(Value::as_array_mut) else {
                    return Ok(());
                };
                let idx_opt = arr
                    .iter()
                    .position(|b| b.get("comment").and_then(Value::as_str) == Some(name.as_str()));
                let mut entry_map = if let Some(idx) = idx_opt {
                    arr[idx].as_object().cloned().unwrap_or_default()
                } else {
                    Map::new()
                };
                entry_map.insert("key".into(), Value::String(key));
                entry_map.insert("secondkey".into(), Value::String(secondkey));
                entry_map.insert("insertorder".into(), json!(insertorder));
                entry_map.insert("comment".into(), Value::String(name));
                entry_map.insert("content".into(), Value::String(content));
                entry_map.insert("mode".into(), Value::String("normal".into()));
                entry_map.insert("alwaysActive".into(), Value::Bool(always_active));
                entry_map.insert("selective".into(), Value::Bool(selective));
                if let Some(idx) = idx_opt {
                    arr[idx] = Value::Object(entry_map);
                } else {
                    arr.push(Value::Object(entry_map));
                }
                Ok(())
            })?,
        )?;
    }

    // CBS & Hashing
    {
        let ctx_arc = active_ctx.clone();
        globals.set(
            "cbs",
            lua.create_function(move |_, args: MultiValue| {
                let text = pick_two_arg(args)
                    .map(|v| lua_val_to_string(&v))
                    .unwrap_or_default();
                let mut ctx = ctx_arc.lock().expect("active_ctx lock");
                Ok(run_cbs_on_ctx(&mut ctx, &text, None, None))
            })?,
        )?;
    }
    globals.set(
        "hash",
        lua.create_function(|_, args: MultiValue| {
            let text = pick_two_arg(args)
                .map(|v| lua_val_to_string(&v))
                .unwrap_or_default();
            let mut hasher = Sha256::new();
            hasher.update(text.as_bytes());
            Ok(hex::encode(hasher.finalize()))
        })?,
    )?;
    Ok(())
}
