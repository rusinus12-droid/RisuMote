// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! Instruction/memory budget and sandboxed `os`/`json` globals.

#[allow(unused_imports)]
use super::*;

pub(crate) const LUA_MAX_INSTRUCTIONS_PER_CALL: u64 = 10_000_000;
pub(crate) const LUA_MEMORY_LIMIT_BYTES: usize = 64 * 1024 * 1024;
/// Instruction-hook stride used to charge the Lua step budget.
pub(crate) const LUA_HOOK_INSTRUCTION_STRIDE: u32 = 50_000;

pub(crate) fn reset_lua_instruction_budget(lua: &Lua) {
    if let Some(counter) = lua.app_data_ref::<Arc<AtomicU64>>() {
        counter.store(0, Ordering::Relaxed);
    }
}

pub(crate) fn install_safe_os_and_json(lua: &Lua) -> mlua::Result<()> {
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
