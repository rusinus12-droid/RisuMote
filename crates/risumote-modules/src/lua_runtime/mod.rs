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

mod cbs_bridge;
pub use cbs_bridge::*;
mod convert;
pub use convert::*;
mod sandbox;
use sandbox::*;
mod exec;
pub use exec::*;
mod api_chat;
use api_chat::*;
mod api_lore;
use api_lore::*;
mod api_host;
use api_host::*;

pub const PROMPT_PAUSE_SENTINEL: &str = "__RS_LUA_PROMPT_PAUSE__";

pub const LUA_PREAMBLE: &str = include_str!("preamble.lua");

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
        HookTriggers::new().every_nth_instruction(LUA_HOOK_INSTRUCTION_STRIDE),
        move |_lua, _debug| {
            let prev =
                hook_counter.fetch_add(u64::from(LUA_HOOK_INSTRUCTION_STRIDE), Ordering::Relaxed);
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

    register_chat_api(&lua, &globals, entry, &active_ctx)?;
    register_lore_api(&lua, &globals, &active_ctx)?;
    register_host_api(&lua, &globals, entry, &active_ctx, &host, &allow_low_level)?;

    reset_lua_instruction_budget(&lua);
    lua.load(LUA_PREAMBLE).exec_async().await?;
    reset_lua_instruction_budget(&lua);
    lua.load(&entry.code).exec_async().await?;

    Ok(EngineHolder {
        lua,
        allow_low_level,
    })
}

#[cfg(test)]
mod tests;
