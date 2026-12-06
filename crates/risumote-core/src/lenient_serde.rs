// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! Lenient serde deserialization helpers tolerating JS `null`, floats, and stringified scalars.

use std::collections::{BTreeMap, HashMap};

use serde::de::{self, Deserializer};
use serde::Deserialize;
use serde_json::{Map, Value};

/// Coerce a JSON `Value` reference to `i64`, accepting integers, finite floats, or numeric strings.
pub fn json_to_i64(v: Option<&Value>) -> Option<i64> {
    match v? {
        Value::Number(n) => n
            .as_i64()
            .or_else(|| n.as_u64().and_then(|u| i64::try_from(u).ok()))
            .or_else(|| n.as_f64().filter(|f| f.is_finite()).map(|f| f as i64)),
        Value::String(s) => {
            let trimmed = s.trim();
            if trimmed.is_empty() {
                None
            } else if let Ok(i) = trimmed.parse::<i64>() {
                Some(i)
            } else {
                trimmed
                    .parse::<f64>()
                    .ok()
                    .filter(|f| f.is_finite())
                    .map(|f| f as i64)
            }
        }
        Value::Bool(b) => Some(if *b { 1 } else { 0 }),
        _ => None,
    }
}

/// Coerce a JSON `Value` reference to `u64`, accepting non-negative integers, finite floats, or numeric strings.
pub fn json_to_u64(v: Option<&Value>) -> Option<u64> {
    match v? {
        Value::Number(n) => n.as_u64().or_else(|| {
            n.as_f64()
                .filter(|f| f.is_finite() && *f >= 0.0)
                .map(|f| f as u64)
        }),
        Value::String(s) => {
            let trimmed = s.trim();
            if trimmed.is_empty() {
                None
            } else if let Ok(u) = trimmed.parse::<u64>() {
                Some(u)
            } else {
                trimmed
                    .parse::<f64>()
                    .ok()
                    .filter(|f| f.is_finite() && *f >= 0.0)
                    .map(|f| f as u64)
            }
        }
        Value::Bool(b) => Some(if *b { 1 } else { 0 }),
        _ => None,
    }
}

pub fn value_to_lenient_string(v: Value) -> Option<String> {
    match v {
        Value::Null => None,
        Value::String(s) => Some(s),
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(b) => Some(b.to_string()),
        other => Some(other.to_string()),
    }
}

pub fn value_to_lenient_f64(v: &Value) -> Option<f64> {
    match v {
        Value::Number(n) => n.as_f64().filter(|f| f.is_finite()),
        Value::String(s) => {
            let trimmed = s.trim();
            if trimmed.is_empty() {
                None
            } else {
                trimmed.parse::<f64>().ok().filter(|f| f.is_finite())
            }
        }
        _ => None,
    }
}

pub fn value_to_lenient_bool(v: &Value) -> Option<bool> {
    match v {
        Value::Bool(b) => Some(*b),
        Value::Number(n) => Some(n.as_f64().is_some_and(|f| f != 0.0 && f.is_finite())),
        Value::String(s) => match s.trim().to_ascii_lowercase().as_str() {
            "true" | "1" | "yes" | "on" => Some(true),
            "false" | "0" | "no" | "off" | "" => Some(false),
            _ => None,
        },
        _ => None,
    }
}

/// Deserialize `String`, treating `null` as empty string and coercing scalars.
pub fn string_or_default<'de, D: Deserializer<'de>>(deserializer: D) -> Result<String, D::Error> {
    let v = Option::<Value>::deserialize(deserializer)?;
    Ok(v.and_then(value_to_lenient_string).unwrap_or_default())
}

/// Deserialize `Option<String>`, treating `null` as `None` and coercing scalars.
pub fn opt_string<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<String>, D::Error> {
    let v = Option::<Value>::deserialize(deserializer)?;
    Ok(v.and_then(value_to_lenient_string))
}

/// Deserialize `bool`, treating `null` as `false` and coercing `"true"`/`1`/`0`.
pub fn bool_or_default<'de, D: Deserializer<'de>>(deserializer: D) -> Result<bool, D::Error> {
    let v = Option::<Value>::deserialize(deserializer)?;
    Ok(v.as_ref().and_then(value_to_lenient_bool).unwrap_or(false))
}

/// Deserialize `u32`, tolerating `null`, finite floats, or numeric strings (fallback `0`).
pub fn u32_or_default<'de, D: Deserializer<'de>>(deserializer: D) -> Result<u32, D::Error> {
    let v = Option::<Value>::deserialize(deserializer)?;
    Ok(json_to_u64(v.as_ref())
        .map(|n| n.min(u32::MAX as u64) as u32)
        .unwrap_or(0))
}

/// Deserialize `u64`, tolerating `null`, finite floats, or numeric strings (fallback `0`).
pub fn u64_or_default<'de, D: Deserializer<'de>>(deserializer: D) -> Result<u64, D::Error> {
    let v = Option::<Value>::deserialize(deserializer)?;
    Ok(json_to_u64(v.as_ref()).unwrap_or(0))
}

/// Deserialize `usize`, tolerating `null`, finite floats, or numeric strings (fallback `0`).
pub fn usize_or_default<'de, D: Deserializer<'de>>(deserializer: D) -> Result<usize, D::Error> {
    let v = Option::<Value>::deserialize(deserializer)?;
    Ok(json_to_u64(v.as_ref())
        .and_then(|u| usize::try_from(u).ok())
        .unwrap_or(0))
}

/// Deserialize `isize`, tolerating `null`, negative/float numbers, or numeric strings (fallback `0`).
pub fn isize_or_default<'de, D: Deserializer<'de>>(deserializer: D) -> Result<isize, D::Error> {
    let v = Option::<Value>::deserialize(deserializer)?;
    Ok(json_to_i64(v.as_ref()).map(|i| i as isize).unwrap_or(0))
}

/// Deserialize `f64`, tolerating `null` or numeric strings (fallback `0.0`).
pub fn f64_or_default<'de, D: Deserializer<'de>>(deserializer: D) -> Result<f64, D::Error> {
    let v = Option::<Value>::deserialize(deserializer)?;
    Ok(v.as_ref().and_then(value_to_lenient_f64).unwrap_or(0.0))
}

/// Deserialize `Option<f64>`, tolerating `null` or numeric strings.
pub fn opt_f64<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<f64>, D::Error> {
    let v = Option::<Value>::deserialize(deserializer)?;
    Ok(v.as_ref().and_then(value_to_lenient_f64))
}

/// Deserialize `Option<u64>`, tolerating `null`, floats, or numeric strings.
pub fn opt_u64<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<u64>, D::Error> {
    let v = Option::<Value>::deserialize(deserializer)?;
    Ok(json_to_u64(v.as_ref()))
}

/// Deserialize `Option<usize>`, tolerating `null`, floats, or numeric strings.
pub fn opt_usize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<usize>, D::Error> {
    let v = Option::<Value>::deserialize(deserializer)?;
    Ok(json_to_u64(v.as_ref()).and_then(|u| usize::try_from(u).ok()))
}

/// Deserialize `Option<isize>`, tolerating `null`, negative/float numbers, or numeric strings.
pub fn opt_isize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<isize>, D::Error> {
    let v = Option::<Value>::deserialize(deserializer)?;
    Ok(json_to_i64(v.as_ref()).map(|i| i as isize))
}

/// Deserialize `Vec<String>`, coercing scalar elements and skipping nulls.
pub fn vec_string_or_default<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Vec<String>, D::Error> {
    let v = Option::<Value>::deserialize(deserializer)?;
    let Some(Value::Array(arr)) = v else {
        return Ok(Vec::new());
    };
    Ok(arr
        .into_iter()
        .filter_map(value_to_lenient_string)
        .collect())
}

/// Deserialize `BTreeMap<String, String>`, coercing scalar values and dropping nulls.
pub fn btree_map_string_or_default<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<BTreeMap<String, String>, D::Error> {
    let v = Option::<Value>::deserialize(deserializer)?;
    let Some(Value::Object(obj)) = v else {
        return Ok(BTreeMap::new());
    };
    let mut out = BTreeMap::new();
    for (k, val) in obj {
        if let Some(s) = value_to_lenient_string(val) {
            out.insert(k, s);
        }
    }
    Ok(out)
}

/// Deserialize `HashMap<String, String>`, coercing scalar values and dropping nulls.
pub fn hash_map_string_or_default<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<HashMap<String, String>, D::Error> {
    let v = Option::<Value>::deserialize(deserializer)?;
    let Some(Value::Object(obj)) = v else {
        return Ok(HashMap::new());
    };
    let mut out = HashMap::new();
    for (k, val) in obj {
        if let Some(s) = value_to_lenient_string(val) {
            out.insert(k, s);
        }
    }
    Ok(out)
}

/// Deserialize `BTreeMap<String, Vec<String>>`, tolerating nulls/scalars inside lists.
pub fn btree_map_vec_string_or_default<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<BTreeMap<String, Vec<String>>, D::Error> {
    let v = Option::<Value>::deserialize(deserializer)?;
    let Some(Value::Object(obj)) = v else {
        return Ok(BTreeMap::new());
    };
    let mut out = BTreeMap::new();
    for (k, val) in obj {
        if let Value::Array(arr) = val {
            out.insert(
                k,
                arr.into_iter()
                    .filter_map(value_to_lenient_string)
                    .collect(),
            );
        }
    }
    Ok(out)
}

/// Deserialize `Vec<Value>`, treating `null` or non-arrays as empty `Vec`.
pub fn vec_value_or_default<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Vec<Value>, D::Error> {
    let v = Option::<Value>::deserialize(deserializer)?;
    Ok(match v {
        Some(Value::Array(arr)) => arr,
        _ => Vec::new(),
    })
}

/// Deserialize `BTreeMap<String, Value>`, treating `null` or non-objects as empty `BTreeMap`.
pub fn btree_map_value_or_default<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<BTreeMap<String, Value>, D::Error> {
    let v = Option::<Value>::deserialize(deserializer)?;
    Ok(match v {
        Some(Value::Object(obj)) => obj.into_iter().collect(),
        _ => BTreeMap::new(),
    })
}

/// Deserialize `Value` defaulting non-objects to `{}`.
pub fn value_or_object<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Value, D::Error> {
    let v = Option::<Value>::deserialize(deserializer)?;
    Ok(match v {
        Some(obj @ Value::Object(_)) => obj,
        _ => Value::Object(Map::new()),
    })
}

/// Deserialize `Vec<T>` element-by-element, skipping malformed items instead of failing the whole vector.
pub fn vec_skip_invalid<'de, T, D>(deserializer: D) -> Result<Vec<T>, D::Error>
where
    T: de::DeserializeOwned,
    D: Deserializer<'de>,
{
    let v = Option::<Value>::deserialize(deserializer)?;
    let Some(Value::Array(arr)) = v else {
        return Ok(Vec::new());
    };
    Ok(arr
        .into_iter()
        .filter_map(|item| serde_json::from_value::<T>(item).ok())
        .collect())
}

/// Deserialize `BTreeMap<String, T>` entry-by-entry, skipping malformed items instead of failing the whole map.
pub fn btree_map_skip_invalid<'de, T, D>(deserializer: D) -> Result<BTreeMap<String, T>, D::Error>
where
    T: de::DeserializeOwned,
    D: Deserializer<'de>,
{
    let v = Option::<Value>::deserialize(deserializer)?;
    let Some(Value::Object(obj)) = v else {
        return Ok(BTreeMap::new());
    };
    let mut out = BTreeMap::new();
    for (k, val) in obj {
        if let Ok(parsed) = serde_json::from_value::<T>(val) {
            out.insert(k, parsed);
        }
    }
    Ok(out)
}
