// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! Lua <-> JSON value conversion and argument helpers.

#[allow(unused_imports)]
use super::*;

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

pub(crate) fn lua_table_to_json(t: &Table, depth: usize) -> Value {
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

pub(crate) fn pick_two_arg(args: MultiValue) -> Option<LuaValue> {
    let mut iter = args.into_iter();
    let a = iter.next();
    let b = iter.next();
    match b {
        Some(v) if !v.is_nil() => Some(v),
        _ => a,
    }
}

pub(crate) fn format_lua_args_for_log(args: MultiValue) -> String {
    args.into_iter()
        .map(|v| lua_val_to_string(&v))
        .collect::<Vec<_>>()
        .join(" ")
}

pub(crate) fn normalize_msg_idx(idx: isize, len: usize) -> Option<usize> {
    let resolved = if idx < 0 { len as isize + idx } else { idx };
    if resolved >= 0 && (resolved as usize) < len {
        Some(resolved as usize)
    } else {
        None
    }
}
