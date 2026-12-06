// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! Sandboxed Lua 5.4 runtime (`mlua`) implementing RisuAI's `triggerscript` host API.

use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use chrono::format::StrftimeItems;
use chrono::{Datelike, Local, NaiveDate, TimeZone, Timelike, Utc};
use mlua::{
    Function, HookTriggers, Lua, LuaOptions, LuaSerdeExt, MultiValue, StdLib, Table,
    Value as LuaValue, VmState,
};
use risumote_prompt::cbs::{eval_preset_cbs, CbsChatItem, CbsContext};
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};

use crate::regex_scripts::{
    estimate_token_count, lua_options_val_to_array, normalize_prompt_messages_from_lua,
    value_to_string,
};
use crate::types::{
    ModuleHost, ModuleImageRequest, ModuleLlmRequest, PromptPause, TriggerLuaEntry, TriggerNotice,
};

pub const PROMPT_PAUSE_SENTINEL: &str = "__RS_LUA_PROMPT_PAUSE__";

pub const LUA_PREAMBLE: &str = r#"
json = require("json")
if rawget(_G, "null") == nil then
    rawset(_G, "null", json.null)
end

local __rsPromiseMeta = {
    __index = {
        await = function(self)
            return self.__val
        end
    },
    __tostring = function(self)
        return tostring(self.__val)
    end
}

local function __rsMakePromise(val)
    return setmetatable({ __rs_promise = true, __val = val }, __rsPromiseMeta)
end

function async(fn)
    return function(...)
        return __rsMakePromise(fn(...))
    end
end

__rsEditHandlers = {
    editRequest = {},
    editDisplay = {},
    editInput = {},
    editOutput = {},
}

function listenEdit(kind, fn)
    local k = tostring(kind or "")
    if type(fn) ~= "function" then return end
    if not __rsEditHandlers[k] then __rsEditHandlers[k] = {} end
    table.insert(__rsEditHandlers[k], fn)
end

local function __rsAwaitIfPromise(val)
    if type(val) == "table" or type(val) == "userdata" then
        local ok, awaitFn = pcall(function() return val.await end)
        if ok and type(awaitFn) == "function" then
            return val:await()
        end
    end
    return val
end

function __rsCallTrigger(fnName, ...)
    local fn = rawget(_G, fnName)
    if type(fn) ~= "function" then return nil end
    return __rsAwaitIfPromise(fn(...))
end

function __rsHasEditHandler(kind)
    local l = __rsEditHandlers[tostring(kind or "")]
    return l ~= nil and #l > 0
end

function __rsRunEditHandlers(kind, id, data, meta)
    local list = __rsEditHandlers[tostring(kind or "")]
    if not list or #list == 0 then
        return data
    end
    local cur = data
    for i = 1, #list do
        local fn = list[i]
        local res = __rsAwaitIfPromise(fn(id, cur, meta))
        if res ~= nil then
            cur = res
        end
    end
    return cur
end

function getState(id, name)
    local raw = getChatVar(id, "__" .. tostring(name or ""))
    if raw == nil or raw == "" or raw == "null" then
        return nil
    end
    local ok, decoded = pcall(json.decode, raw)
    if ok then return decoded end
    return nil
end

function setState(id, name, val)
    if val == nil then
        setChatVar(id, "__" .. tostring(name or ""), "null")
        return
    end
    setChatVar(id, "__" .. tostring(name or ""), json.encode(val))
end

function getFullChat(id)
    local raw = getFullChatMain(id)
    if not raw or raw == "" then return {} end
    local ok, decoded = pcall(json.decode, raw)
    if ok and type(decoded) == "table" then return decoded end
    return {}
end

function setFullChat(id, tbl)
    setFullChatMain(id, json.encode(tbl or {}))
end

function getRecentChats(id, count)
    local raw = getRecentChatsMain(id, tonumber(count) or 0)
    if not raw or raw == "" then return {} end
    local ok, decoded = pcall(json.decode, raw)
    if ok and type(decoded) == "table" then return decoded end
    return {}
end

function getChat(id, idx)
    local raw = getChatMain(id, idx)
    if not raw or raw == "" or raw == "null" then return nil end
    local ok, decoded = pcall(json.decode, raw)
    if ok then return decoded end
    return nil
end

function getLoreBooks(id, search)
    local raw = getLoreBooksMain(id, tostring(search or ""))
    if not raw or raw == "" then return {} end
    local ok, decoded = pcall(json.decode, raw)
    if ok and type(decoded) == "table" then return decoded end
    return {}
end

function loadLoreBooks(id, reserveTokens)
    local raw = loadLoreBooksMain(id, tonumber(reserveTokens) or 0)
    if not raw or raw == "" then return {} end
    local ok, decoded = pcall(json.decode, raw)
    if ok and type(decoded) == "table" then return decoded end
    return {}
end

function upsertLocalLoreBook(id, name, content, options)
    return upsertLocalLoreBookMain(id, tostring(name or ""), tostring(content or ""), json.encode(options or {}))
end

function getTokens(id, value)
    return __rsMakePromise(getTokensMain(id, value))
end

function alertConfirm(id, msg)
    return __rsMakePromise(alertConfirmMain(id, msg))
end

function alertInput(id, msg)
    return __rsMakePromise(alertInputMain(id, msg))
end

function alertSelect(id, options, msg)
    return __rsMakePromise(alertSelectMain(id, options, msg))
end

function generateImage(id, positive, negative, optionsArg)
    return __rsMakePromise(generateImageMain(id, positive, negative, optionsArg))
end

__rsResolvedMeta = {
    __index = {
        await = function(self)
            return self
        end
    }
}

local function __rsWrapLLMResult(resJson, fallbackMsg)
    local ok, decoded = pcall(json.decode, resJson)
    if ok and type(decoded) == "table" then
        return setmetatable(decoded, __rsResolvedMeta)
    end
    return setmetatable({ success = false, result = tostring(resJson or fallbackMsg) }, __rsResolvedMeta)
end

function LLM(id, prompt, useMultimodal, options)
    local pJson = type(prompt) == "string" and prompt or json.encode(prompt or {})
    local oJson = type(options) == "string" and options or json.encode(options or {})
    local resJson = LLMMain(id, pJson, useMultimodal == true, oJson)
    return __rsWrapLLMResult(resJson, "LLM decode error")
end

function axLLM(id, prompt, useMultimodal, options)
    local pJson = type(prompt) == "string" and prompt or json.encode(prompt or {})
    local oJson = type(options) == "string" and options or json.encode(options or {})
    local resJson = axLLMMain(id, pJson, useMultimodal == true, oJson)
    return __rsWrapLLMResult(resJson, "axLLM decode error")
end

function simpleLLM(id, prompt)
    local promptStr = tostring(prompt or "")
    local resJson = simpleLLMMain(id, promptStr)
    return __rsWrapLLMResult(resJson, "simpleLLM decode error")
end
"#;

#[derive(Debug, Clone)]
pub struct PromptState {
    pub active: bool,
    pub cursor: usize,
    pub answers: Vec<String>,
    pub trigger_name: String,
    pub pause: Option<PromptPause>,
}

#[derive(Debug, Clone, Default)]
pub struct ActiveTurnCtx {
    pub active: bool,
    pub char_index: isize,
    pub chat_index: isize,
    pub char_obj: Option<Value>,
    pub chat_obj: Option<Value>,
    pub modules: Vec<Value>,
    pub global_vars: HashMap<String, String>,
    pub persona_name: String,
    pub persona_prompt: String,
    pub stop_sending: bool,
    pub needs_display_refresh: bool,
    pub prompt_state: Option<PromptState>,
}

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

pub fn lua_val_to_string(v: &LuaValue) -> String {
    match v {
        LuaValue::Nil => String::new(),
        LuaValue::Boolean(b) => b.to_string(),
        LuaValue::Integer(n) => n.to_string(),
        LuaValue::Number(n) => {
            if n.fract() == 0.0 && *n >= (i64::MIN as f64) && *n <= (i64::MAX as f64) {
                (*n as i64).to_string()
            } else {
                n.to_string()
            }
        }
        LuaValue::String(s) => s.to_string_lossy(),
        other => lua_value_to_json(other, 0).to_string(),
    }
}

pub fn lua_val_to_f64(v: &LuaValue) -> Option<f64> {
    match v {
        LuaValue::Integer(n) => Some(*n as f64),
        LuaValue::Number(n) => Some(*n),
        LuaValue::String(s) => s.to_string_lossy().trim().parse::<f64>().ok(),
        _ => None,
    }
}

pub fn lua_value_to_json(val: &LuaValue, depth: usize) -> Value {
    if depth > 32 {
        return Value::Null;
    }
    match val {
        LuaValue::Nil => Value::Null,
        LuaValue::Boolean(b) => Value::Bool(*b),
        LuaValue::Integer(n) => json!(*n),
        LuaValue::Number(n) => {
            if n.is_finite() {
                json!(*n)
            } else {
                Value::Null
            }
        }
        LuaValue::String(s) => Value::String(s.to_string_lossy()),
        LuaValue::LightUserData(ud) if ud.0.is_null() => Value::Null,
        LuaValue::Table(t) => lua_table_to_json(t, depth + 1),
        _ => Value::Null,
    }
}

fn lua_table_to_json(t: &Table, depth: usize) -> Value {
    let mut int_keys: Vec<(usize, Value)> = Vec::new();
    let mut str_map: Map<String, Value> = Map::new();
    let mut has_non_seq = false;

    for pair in t.pairs::<LuaValue, LuaValue>() {
        let Ok((k, v)) = pair else {
            continue;
        };
        let jv = lua_value_to_json(&v, depth);
        match &k {
            LuaValue::Integer(i) if *i >= 1 => {
                int_keys.push((*i as usize, jv.clone()));
                str_map.insert(i.to_string(), jv);
            }
            LuaValue::String(s) => {
                has_non_seq = true;
                str_map.insert(s.to_string_lossy(), jv);
            }
            _ => {
                has_non_seq = true;
                str_map.insert(lua_val_to_string(&k), jv);
            }
        }
    }

    if !has_non_seq && !int_keys.is_empty() {
        int_keys.sort_by_key(|(idx, _)| *idx);
        let max_k = int_keys.last().map(|(i, _)| *i).unwrap_or(0);
        if max_k == int_keys.len()
            && int_keys
                .iter()
                .enumerate()
                .all(|(pos, (k, _))| *k == pos + 1)
        {
            return Value::Array(int_keys.into_iter().map(|(_, v)| v).collect());
        }
    }

    // Empty `{}` maps to object `{}` (except caller helpers coerce `{}` to array where needed).
    Value::Object(str_map)
}

pub fn json_to_lua_value(lua: &Lua, val: &Value) -> mlua::Result<LuaValue> {
    match val {
        Value::Null => Ok(LuaValue::Nil),
        Value::Bool(b) => Ok(LuaValue::Boolean(*b)),
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                Ok(LuaValue::Integer(i))
            } else if let Some(f) = n.as_f64() {
                Ok(LuaValue::Number(f))
            } else {
                Ok(LuaValue::Nil)
            }
        }
        Value::String(s) => Ok(LuaValue::String(lua.create_string(s)?)),
        Value::Array(arr) => {
            let tbl = lua.create_table_with_capacity(arr.len(), 0)?;
            for (idx, item) in arr.iter().enumerate() {
                tbl.set(idx + 1, json_to_lua_value(lua, item)?)?;
            }
            Ok(LuaValue::Table(tbl))
        }
        Value::Object(obj) => {
            let tbl = lua.create_table_with_capacity(0, obj.len())?;
            for (k, v) in obj {
                tbl.set(k.as_str(), json_to_lua_value(lua, v)?)?;
            }
            Ok(LuaValue::Table(tbl))
        }
    }
}

pub fn coerce_edit_request_result(val: Value) -> Option<Vec<Value>> {
    match val {
        Value::Array(arr) => Some(arr),
        Value::Object(obj) => {
            if obj.is_empty() {
                return Some(Vec::new());
            }
            let mut numbered: Vec<(usize, Value)> = obj
                .into_iter()
                .filter_map(|(k, v)| k.parse::<usize>().ok().filter(|n| *n >= 1).map(|n| (n, v)))
                .collect();
            if numbered.is_empty() {
                return None;
            }
            numbered.sort_by_key(|(n, _)| *n);
            Some(numbered.into_iter().map(|(_, v)| v).collect())
        }
        _ => None,
    }
}

fn pick_two_arg(args: MultiValue) -> Option<LuaValue> {
    let mut iter = args.into_iter();
    let a = iter.next();
    let b = iter.next();
    match b {
        Some(v) if !v.is_nil() => Some(v),
        _ => a,
    }
}

fn format_lua_args_for_log(args: MultiValue) -> String {
    args.into_iter()
        .map(|v| lua_val_to_string(&v))
        .collect::<Vec<_>>()
        .join(" ")
}

fn normalize_msg_idx(idx: isize, len: usize) -> Option<usize> {
    let resolved = if idx < 0 { len as isize + idx } else { idx };
    if resolved >= 0 && (resolved as usize) < len {
        Some(resolved as usize)
    } else {
        None
    }
}

const LUA_MAX_INSTRUCTIONS_PER_CALL: u64 = 10_000_000;
const LUA_MEMORY_LIMIT_BYTES: usize = 64 * 1024 * 1024;

fn reset_lua_instruction_budget(lua: &Lua) {
    if let Some(counter) = lua.app_data_ref::<Arc<AtomicU64>>() {
        counter.store(0, Ordering::Relaxed);
    }
}

fn install_safe_os_and_json(lua: &Lua) -> mlua::Result<()> {
    let globals = lua.globals();
    globals.set("dofile", LuaValue::Nil)?;
    globals.set("loadfile", LuaValue::Nil)?;
    if let Ok(str_tbl) = globals.get::<Table>("string") {
        let _ = str_tbl.set("dump", LuaValue::Nil);
    }
    if let Ok(orig_load) = globals.get::<Function>("load") {
        let safe_load = lua.create_function(move |lua_ctx, mut args: MultiValue| {
            let chunk = args.pop_front().unwrap_or(LuaValue::Nil);
            let chunkname = args.pop_front().unwrap_or(LuaValue::Nil);
            let _ignored_mode = args.pop_front();
            let env = args.pop_front();
            let mut call_args = MultiValue::new();
            call_args.push_back(chunk);
            call_args.push_back(chunkname);
            call_args.push_back(LuaValue::String(
                // Never allow binary Lua bytecode (`mode = "b"` / `"bt"`).
                lua_ctx.create_string("t")?,
            ));
            if let Some(env_val) = env {
                call_args.push_back(env_val);
            }
            orig_load.call::<MultiValue>(call_args)
        })?;
        globals.set("load", safe_load)?;
    }
    if let Ok(pkg) = globals.get::<Table>("package") {
        let _ = pkg.set("loadlib", LuaValue::Nil);
        let _ = pkg.set("cpath", "");
        let _ = pkg.set("path", "");
        if let Ok(preload) = pkg.get::<Table>("preload") {
            let json_loader = lua.create_function(|lua, _: MultiValue| {
                let tbl = lua.create_table()?;
                tbl.set("null", lua.null())?;
                let encode_fn = lua.create_function(|_, val: LuaValue| {
                    let jv = lua_value_to_json(&val, 0);
                    serde_json::to_string(&jv).map_err(|e| mlua::Error::RuntimeError(e.to_string()))
                })?;
                let decode_fn = lua.create_function(|lua, s: String| {
                    let jv: Value = serde_json::from_str(&s)
                        .map_err(|e| mlua::Error::RuntimeError(e.to_string()))?;
                    json_to_lua_value(lua, &jv)
                })?;
                tbl.set("encode", encode_fn)?;
                tbl.set("decode", decode_fn)?;
                Ok(tbl)
            })?;
            preload.set("json", json_loader)?;
        }
    }

    // Install minimal safe `os` table (time, date, difftime, clock).
    let os_tbl = lua.create_table()?;
    let start_instant = std::time::Instant::now();
    os_tbl.set(
        "clock",
        lua.create_function(move |_, ()| Ok(start_instant.elapsed().as_secs_f64()))?,
    )?;
    os_tbl.set(
        "difftime",
        lua.create_function(|_, (t2, t1): (i64, i64)| Ok((t2 - t1) as f64))?,
    )?;
    os_tbl.set(
        "time",
        lua.create_function(|_, tbl_opt: Option<Table>| {
            if let Some(tbl) = tbl_opt {
                let year: i32 = tbl.get("year")?;
                let month: u32 = tbl.get("month")?;
                let day: u32 = tbl.get("day")?;
                let hour: u32 = tbl.get::<Option<u32>>("hour")?.unwrap_or(12);
                let min: u32 = tbl.get::<Option<u32>>("min")?.unwrap_or(0);
                let sec: u32 = tbl.get::<Option<u32>>("sec")?.unwrap_or(0);
                let nd = NaiveDate::from_ymd_opt(year, month, day)
                    .and_then(|d| d.and_hms_opt(hour, min, sec))
                    .ok_or_else(|| mlua::Error::RuntimeError("invalid date table".into()))?;
                let ts = Local
                    .from_local_datetime(&nd)
                    .single()
                    .map(|dt| dt.timestamp())
                    .unwrap_or_else(|| nd.and_utc().timestamp());
                return Ok(ts);
            }
            Ok(Utc::now().timestamp())
        })?,
    )?;
    os_tbl.set(
        "date",
        lua.create_function(|lua, (fmt_opt, time_opt): (Option<String>, Option<i64>)| {
            let mut fmt = fmt_opt.unwrap_or_else(|| "%c".to_string());
            let use_utc = if let Some(rest) = fmt.strip_prefix('!') {
                fmt = rest.to_string();
                true
            } else {
                false
            };
            let ts = time_opt.unwrap_or_else(|| Utc::now().timestamp());
            if fmt == "*t" {
                let tbl = lua.create_table()?;
                if use_utc {
                    let dt = Utc.timestamp_opt(ts, 0).single().unwrap_or_else(Utc::now);
                    tbl.set("year", dt.year())?;
                    tbl.set("month", dt.month())?;
                    tbl.set("day", dt.day())?;
                    tbl.set("hour", dt.hour())?;
                    tbl.set("min", dt.minute())?;
                    tbl.set("sec", dt.second())?;
                    tbl.set("wday", dt.weekday().num_days_from_sunday() + 1)?;
                    tbl.set("yday", dt.ordinal())?;
                    tbl.set("isdst", false)?;
                } else {
                    let dt = Local
                        .timestamp_opt(ts, 0)
                        .single()
                        .unwrap_or_else(Local::now);
                    tbl.set("year", dt.year())?;
                    tbl.set("month", dt.month())?;
                    tbl.set("day", dt.day())?;
                    tbl.set("hour", dt.hour())?;
                    tbl.set("min", dt.minute())?;
                    tbl.set("sec", dt.second())?;
                    tbl.set("wday", dt.weekday().num_days_from_sunday() + 1)?;
                    tbl.set("yday", dt.ordinal())?;
                    tbl.set("isdst", false)?;
                }
                return Ok(LuaValue::Table(tbl));
            }
            if StrftimeItems::new(&fmt).any(|it| matches!(it, chrono::format::Item::Error)) {
                return Err(mlua::Error::RuntimeError(
                    "invalid os.date format specifier".into(),
                ));
            }
            let rendered = if use_utc {
                Utc.timestamp_opt(ts, 0)
                    .single()
                    .unwrap_or_else(Utc::now)
                    .format(&fmt)
                    .to_string()
            } else {
                Local
                    .timestamp_opt(ts, 0)
                    .single()
                    .unwrap_or_else(Local::now)
                    .format(&fmt)
                    .to_string()
            };
            Ok(LuaValue::String(lua.create_string(&rendered)?))
        })?,
    )?;
    globals.set("os", os_tbl)?;

    Ok(())
}

pub struct EngineHolder {
    pub lua: Lua,
    pub allow_low_level: Arc<AtomicBool>,
}

pub async fn build_lua_engine(
    entry: &TriggerLuaEntry,
    active_ctx: Arc<Mutex<ActiveTurnCtx>>,
    host: Arc<dyn ModuleHost>,
) -> mlua::Result<EngineHolder> {
    let stdlib = StdLib::TABLE
        | StdLib::STRING
        | StdLib::UTF8
        | StdLib::MATH
        | StdLib::COROUTINE
        | StdLib::PACKAGE;
    let lua = Lua::new_with(stdlib, LuaOptions::default())?;
    let _ = lua.set_memory_limit(LUA_MEMORY_LIMIT_BYTES);
    let step_budget = Arc::new(AtomicU64::new(0));
    lua.set_app_data(Arc::clone(&step_budget));
    let hook_counter = Arc::clone(&step_budget);
    lua.set_hook(
        HookTriggers::new().every_nth_instruction(50_000),
        move |_lua, _debug| {
            let prev = hook_counter.fetch_add(50_000, Ordering::Relaxed);
            if prev >= LUA_MAX_INSTRUCTIONS_PER_CALL {
                return Err(mlua::Error::RuntimeError(
                    "Lua instruction limit exceeded".into(),
                ));
            }
            Ok(VmState::Continue)
        },
    );
    install_safe_os_and_json(&lua)?;

    let allow_low_level = Arc::new(AtomicBool::new(false));
    let globals = lua.globals();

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

    // Stop / reload controls
    {
        let ctx_arc = active_ctx.clone();
        globals.set(
            "stopChat",
            lua.create_function(move |_, _: MultiValue| {
                let mut ctx = ctx_arc.lock().expect("active_ctx lock");
                ctx.stop_sending = true;
                Ok(())
            })?,
        )?;
    }
    for fn_name in ["reloadDisplay", "reloadChat"] {
        let ctx_arc = active_ctx.clone();
        globals.set(
            fn_name,
            lua.create_function(move |_, _: MultiValue| {
                let mut ctx = ctx_arc.lock().expect("active_ctx lock");
                ctx.needs_display_refresh = true;
                Ok(())
            })?,
        )?;
    }

    // Alerts (notices)
    for (fn_name, kind) in [
        ("alert", "notice"),
        ("alertNormal", "notice"),
        ("alertError", "alert_error"),
    ] {
        let host_arc = host.clone();
        let sname = entry.source_name.clone();
        globals.set(
            fn_name,
            lua.create_async_function(move |_, args: MultiValue| {
                let host_arc = host_arc.clone();
                let sname = sname.clone();
                async move {
                    let msg = pick_two_arg(args)
                        .map(|v| lua_val_to_string(&v))
                        .unwrap_or_default();
                    host_arc
                        .on_trigger_notice(TriggerNotice {
                            kind: kind.to_string(),
                            title: sname,
                            message: msg,
                        })
                        .await;
                    Ok(())
                }
            })?,
        )?;
    }

    // Interactive prompt pause/resume (`alertConfirmMain`, `alertInputMain`, `alertSelectMain`)
    {
        let ctx_arc = active_ctx.clone();
        globals.set(
            "alertConfirmMain",
            lua.create_async_function(move |_, args: MultiValue| {
                let ctx_arc = ctx_arc.clone();
                async move {
                    let msg = args
                        .into_iter()
                        .nth(1)
                        .filter(|v| !v.is_nil())
                        .map(|v| lua_val_to_string(&v))
                        .unwrap_or_else(|| "계속할까요?".to_string());
                    let mut ctx = ctx_arc.lock().expect("active_ctx lock");
                    let char_idx = ctx.char_index;
                    let chat_idx = ctx.chat_index;
                    let Some(ps) = ctx.prompt_state.as_mut().filter(|p| p.active) else {
                        return Ok(true);
                    };
                    if ps.cursor < ps.answers.len() {
                        let ans = ps.answers[ps.cursor].clone();
                        ps.cursor += 1;
                        return Ok(ans == "0");
                    }
                    ps.pause = Some(PromptPause {
                        kind: "prompt_select".to_string(),
                        message: msg,
                        options: vec!["확인".to_string(), "취소".to_string()],
                        trigger: ps.trigger_name.clone(),
                        char_index: char_idx,
                        chat_index: chat_idx,
                        answers_so_far: ps.answers.clone(),
                    });
                    Err(mlua::Error::RuntimeError(PROMPT_PAUSE_SENTINEL.into()))
                }
            })?,
        )?;
    }
    {
        let ctx_arc = active_ctx.clone();
        globals.set(
            "alertInputMain",
            lua.create_async_function(move |_, args: MultiValue| {
                let ctx_arc = ctx_arc.clone();
                async move {
                    let msg = args
                        .into_iter()
                        .nth(1)
                        .filter(|v| !v.is_nil())
                        .map(|v| lua_val_to_string(&v))
                        .unwrap_or_else(|| "값을 입력하세요".to_string());
                    let mut ctx = ctx_arc.lock().expect("active_ctx lock");
                    let char_idx = ctx.char_index;
                    let chat_idx = ctx.chat_index;
                    let Some(ps) = ctx.prompt_state.as_mut().filter(|p| p.active) else {
                        return Ok(String::new());
                    };
                    if ps.cursor < ps.answers.len() {
                        let ans = ps.answers[ps.cursor].clone();
                        ps.cursor += 1;
                        return Ok(ans);
                    }
                    ps.pause = Some(PromptPause {
                        kind: "prompt_input".to_string(),
                        message: msg,
                        options: Vec::new(),
                        trigger: ps.trigger_name.clone(),
                        char_index: char_idx,
                        chat_index: chat_idx,
                        answers_so_far: ps.answers.clone(),
                    });
                    Err(mlua::Error::RuntimeError(PROMPT_PAUSE_SENTINEL.into()))
                }
            })?,
        )?;
    }
    {
        let ctx_arc = active_ctx.clone();
        globals.set(
            "alertSelectMain",
            lua.create_async_function(move |_, args: MultiValue| {
                let ctx_arc = ctx_arc.clone();
                async move {
                    let mut it = args.into_iter();
                    let _id = it.next();
                    let opts_val = it
                        .next()
                        .map(|v| lua_value_to_json(&v, 0))
                        .unwrap_or(Value::Null);
                    let msg = it
                        .next()
                        .filter(|v| !v.is_nil())
                        .map(|v| lua_val_to_string(&v))
                        .unwrap_or_else(|| "항목을 선택하세요".to_string());
                    let mut ctx = ctx_arc.lock().expect("active_ctx lock");
                    let char_idx = ctx.char_index;
                    let chat_idx = ctx.chat_index;
                    let Some(ps) = ctx.prompt_state.as_mut().filter(|p| p.active) else {
                        return Ok("0".to_string());
                    };
                    if ps.cursor < ps.answers.len() {
                        let ans = ps.answers[ps.cursor].clone();
                        ps.cursor += 1;
                        return Ok(ans);
                    }
                    ps.pause = Some(PromptPause {
                        kind: "prompt_select".to_string(),
                        message: msg,
                        options: lua_options_val_to_array(&opts_val),
                        trigger: ps.trigger_name.clone(),
                        char_index: char_idx,
                        chat_index: chat_idx,
                        answers_so_far: ps.answers.clone(),
                    });
                    Err(mlua::Error::RuntimeError(PROMPT_PAUSE_SENTINEL.into()))
                }
            })?,
        )?;
    }

    // Low-level LLM APIs
    for (fn_name, default_mode, phase_label, suffix) in [
        ("LLMMain", "model", "메인 LLM 호출", ""),
        ("axLLMMain", "otherAx", "보조 LLM 호출", ":ax"),
    ] {
        let host_arc = host.clone();
        let ll_flag = allow_low_level.clone();
        let act_kind = if entry.source_kind == "bot" {
            "bot_module"
        } else {
            "module"
        }
        .to_string();
        let sname = entry.source_name.clone();
        globals.set(
            fn_name,
            lua.create_async_function(move |_, args: MultiValue| {
                let host_arc = host_arc.clone();
                let ll_flag = ll_flag.clone();
                let act_kind = act_kind.clone();
                let sname = sname.clone();
                async move {
                    if !ll_flag.load(Ordering::Relaxed) {
                        return Ok(
                            json!({ "success": false, "result": "Low level access is required" })
                                .to_string(),
                        );
                    }
                    let mut it = args.into_iter();
                    let _id = it.next();
                    let prompt_val = it
                        .next()
                        .map(|v| lua_value_to_json(&v, 0))
                        .unwrap_or(Value::Null);
                    let _use_mm = it.next();
                    let options_str = it
                        .next()
                        .filter(|v| !v.is_nil())
                        .map(|v| lua_val_to_string(&v))
                        .unwrap_or_default();
                    let opts: Value = if options_str.is_empty() {
                        json!({})
                    } else {
                        serde_json::from_str(&options_str).unwrap_or_else(|_| json!({}))
                    };
                    let mode = if default_mode == "otherAx" {
                        opts.get("mode")
                            .and_then(Value::as_str)
                            .filter(|s| !s.is_empty())
                            .unwrap_or("otherAx")
                            .to_string()
                    } else {
                        "model".to_string()
                    };
                    let messages = normalize_prompt_messages_from_lua(&prompt_val);
                    let act_id = host_arc
                        .begin_activity(&act_kind, &sname, phase_label)
                        .await;
                    let res = host_arc
                        .run_llm(
                            ModuleLlmRequest {
                                mode,
                                messages,
                                options: opts,
                            },
                            &format!("module:{sname}{suffix}"),
                        )
                        .await;
                    host_arc.end_activity(act_id).await;
                    Ok(json!({ "success": res.ok, "result": res.result }).to_string())
                }
            })?,
        )?;
    }

    {
        let host_arc = host.clone();
        let ll_flag = allow_low_level.clone();
        let act_kind = if entry.source_kind == "bot" {
            "bot_module"
        } else {
            "module"
        }
        .to_string();
        let sname = entry.source_name.clone();
        globals.set(
            "simpleLLMMain",
            lua.create_async_function(move |_, args: MultiValue| {
                let host_arc = host_arc.clone();
                let ll_flag = ll_flag.clone();
                let act_kind = act_kind.clone();
                let sname = sname.clone();
                async move {
                    if !ll_flag.load(Ordering::Relaxed) {
                        return Ok(
                            json!({ "success": false, "result": "Low level access is required" })
                                .to_string(),
                        );
                    }
                    let prompt_str = args
                        .into_iter()
                        .nth(1)
                        .map(|v| lua_val_to_string(&v))
                        .unwrap_or_default();
                    let act_id = host_arc
                        .begin_activity(&act_kind, &sname, "간이 LLM 호출")
                        .await;
                    let res = host_arc
                        .run_llm(
                            ModuleLlmRequest {
                                mode: "otherAx".to_string(),
                                messages: vec![json!({ "role": "user", "content": prompt_str })],
                                options: json!({}),
                            },
                            &format!("module:{sname}:simple"),
                        )
                        .await;
                    host_arc.end_activity(act_id).await;
                    Ok(json!({ "success": res.ok, "result": res.result }).to_string())
                }
            })?,
        )?;
    }

    // Image generation API
    {
        let host_arc = host.clone();
        let ctx_arc = active_ctx.clone();
        let ll_flag = allow_low_level.clone();
        let act_kind = if entry.source_kind == "bot" {
            "bot_module"
        } else {
            "module"
        }
        .to_string();
        let sname = entry.source_name.clone();
        globals.set(
            "generateImageMain",
            lua.create_async_function(move |lua, args: MultiValue| {
                let host_arc = host_arc.clone();
                let ctx_arc = ctx_arc.clone();
                let ll_flag = ll_flag.clone();
                let act_kind = act_kind.clone();
                let sname = sname.clone();
                async move {
                    if !ll_flag.load(Ordering::Relaxed) {
                        return Ok(LuaValue::Nil);
                    }
                    let mut it = args.into_iter();
                    let _id = it.next();
                    let positive = it.next().map(|v| lua_val_to_string(&v)).unwrap_or_default();
                    let negative = it.next().map(|v| lua_val_to_string(&v)).unwrap_or_default();
                    let opts = match it.next() {
                        Some(LuaValue::String(s)) => {
                            serde_json::from_str(&s.to_string_lossy()).unwrap_or_else(|_| json!({}))
                        }
                        Some(LuaValue::Table(t)) => lua_table_to_json(&t, 0),
                        _ => json!({}),
                    };
                    let char_obj = {
                        let ctx = ctx_arc.lock().expect("active_ctx lock");
                        ctx.char_obj.clone()
                    };
                    let act_id = host_arc
                        .begin_activity(&act_kind, &sname, "삽화 생성")
                        .await;
                    let res = host_arc
                        .generate_image(ModuleImageRequest {
                            positive,
                            negative,
                            options: opts,
                            char_obj,
                        })
                        .await;
                    host_arc.end_activity(act_id).await;
                    match res {
                        Ok(token) if !token.is_empty() => {
                            Ok(LuaValue::String(lua.create_string(&token)?))
                        }
                        Ok(_) => {
                            host_arc
                                .on_trigger_notice(TriggerNotice {
                                    kind: "alert_error".to_string(),
                                    title: sname,
                                    message: "이미지 생성 실패: ".to_string(),
                                })
                                .await;
                            Ok(LuaValue::String(lua.create_string("Error: ")?))
                        }
                        Err(msg) => {
                            let err_text = if msg.is_empty() {
                                "Image generation failed".to_string()
                            } else {
                                msg
                            };
                            host_arc
                                .on_trigger_notice(TriggerNotice {
                                    kind: "alert_error".to_string(),
                                    title: sname,
                                    message: format!("이미지 생성 실패: {err_text}"),
                                })
                                .await;
                            Ok(LuaValue::String(
                                lua.create_string(format!("Error: {err_text}"))?,
                            ))
                        }
                    }
                }
            })?,
        )?;
    }

    reset_lua_instruction_budget(&lua);
    lua.load(LUA_PREAMBLE).exec_async().await?;
    reset_lua_instruction_budget(&lua);
    lua.load(&entry.code).exec_async().await?;

    Ok(EngineHolder {
        lua,
        allow_low_level,
    })
}

pub fn call_global_function_exists(lua: &Lua, name: &str) -> bool {
    matches!(
        lua.globals().get::<LuaValue>(name),
        Ok(LuaValue::Function(_))
    )
}

pub async fn run_trigger_call(lua: &Lua, fn_name: &str, args: Vec<Value>) -> mlua::Result<Value> {
    reset_lua_instruction_budget(lua);
    let call_fn: Function = lua.globals().get("__rsCallTrigger")?;
    let mut mv = MultiValue::new();
    mv.push_back(LuaValue::String(lua.create_string(fn_name)?));
    for a in &args {
        mv.push_back(json_to_lua_value(lua, a)?);
    }
    let ret: LuaValue = call_fn.call_async(mv).await?;
    Ok(lua_value_to_json(&ret, 0))
}

pub async fn has_edit_handler(lua: &Lua, phase: &str) -> mlua::Result<bool> {
    let check_fn: Function = lua.globals().get("__rsHasEditHandler")?;
    check_fn.call_async(phase.to_string()).await
}

pub async fn run_edit_handlers(
    lua: &Lua,
    phase: &str,
    trigger_id: &str,
    data: &Value,
    meta: &Value,
) -> mlua::Result<Value> {
    reset_lua_instruction_budget(lua);
    let run_fn: Function = lua.globals().get("__rsRunEditHandlers")?;
    let lua_data = json_to_lua_value(lua, data)?;
    let lua_meta = json_to_lua_value(lua, meta)?;
    let ret: LuaValue = run_fn
        .call_async((
            phase.to_string(),
            trigger_id.to_string(),
            lua_data,
            lua_meta,
        ))
        .await?;
    Ok(lua_value_to_json(&ret, 0))
}

pub fn new_uuid_v4() -> String {
    let mut bytes = [0u8; 16];
    rand::RngCore::fill_bytes(&mut rand::thread_rng(), &mut bytes);
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    format!(
        "{:08x}-{:04x}-{:04x}-{:04x}-{:012x}",
        u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]),
        u16::from_be_bytes([bytes[4], bytes[5]]),
        u16::from_be_bytes([bytes[6], bytes[7]]),
        u16::from_be_bytes([bytes[8], bytes[9]]),
        ((bytes[10] as u64) << 40)
            | ((bytes[11] as u64) << 32)
            | ((bytes[12] as u64) << 24)
            | ((bytes[13] as u64) << 16)
            | ((bytes[14] as u64) << 8)
            | (bytes[15] as u64),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::{BoxFuture, ModuleHost, ModuleLlmResponse, ToggleContext};

    struct DummyHost;
    impl ModuleHost for DummyHost {
        fn is_rpc_connected(&self) -> BoxFuture<'_, bool> {
            Box::pin(async { false })
        }
        fn rpc_invoke(
            &self,
            _: &str,
            _: Vec<Value>,
            _: u64,
        ) -> BoxFuture<'_, Result<Value, String>> {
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
}
