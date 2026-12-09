// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! Trigger/edit-handler invocation and misc runtime helpers.

#[allow(unused_imports)]
use super::*;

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
