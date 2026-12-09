// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! Toggle defaults, trigger Lua collection, prompt normalization and asset indexing.

#[allow(unused_imports)]
use super::*;

pub fn assign_both_toggle_keys(out: &mut HashMap<String, String>, raw_key: &str, raw_val: &str) {
    let k = raw_key.trim();
    if k.is_empty() {
        return;
    }
    let v = raw_val.to_string();
    out.insert(k.to_string(), v.clone());
    if let Some(stripped) = k.strip_prefix("toggle_") {
        out.insert(stripped.to_string(), v);
    } else {
        out.insert(format!("toggle_{k}"), v);
    }
}

pub fn apply_toggle_syntax_defaults(
    toggle_syntax: &str,
    default_variables_text: &str,
    out: &mut HashMap<String, String>,
) {
    for raw_line in toggle_syntax.split('\n') {
        let line = raw_line.trim_end_matches('\r').trim();
        if line.is_empty()
            || line.starts_with("//")
            || line.starts_with('#')
            || line.starts_with("=group")
            || line.starts_with("=divider")
        {
            continue;
        }
        let parts: Vec<&str> = line.split('=').collect();
        if parts.len() < 2 {
            continue;
        }
        let key = parts[0].trim();
        if key.is_empty() || key.starts_with('=') {
            continue;
        }
        let kind = parts
            .get(2)
            .map(|s| s.trim().to_ascii_lowercase())
            .unwrap_or_default();
        if matches!(kind.as_str(), "caption" | "group" | "groupend" | "divider") {
            continue;
        }
        let def_val = if kind == "text" || kind == "textarea" {
            ""
        } else {
            "0"
        };
        assign_both_toggle_keys(out, key, def_val);
    }

    for raw_line in default_variables_text.split('\n') {
        let line = raw_line.trim_end_matches('\r').trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with("//") {
            continue;
        }
        if let Some((k, v)) = line.split_once('=') {
            let kt = k.trim();
            if !kt.is_empty() {
                assign_both_toggle_keys(out, kt, v.trim());
            }
        }
    }
}

/// Collect `triggerlua` entries from a character card and active modules, in RisuAI evaluation order.
pub fn collect_trigger_lua_entries(
    char_obj: Option<&Value>,
    modules: &[Value],
) -> Vec<TriggerLuaEntry> {
    let mut entries = Vec::new();
    let char_low_level = char_obj
        .and_then(|c| c.get("lowLevelAccess"))
        .and_then(Value::as_bool)
        .unwrap_or(false);

    let mut push_from = |tr_list: &[Value],
                         source_name: &str,
                         source_id: &str,
                         low_level_access: bool,
                         source_kind: &str| {
        for (i, tr) in tr_list.iter().enumerate() {
            let Some(tr_obj) = tr.as_object() else {
                continue;
            };
            let Some(effects) = tr_obj.get("effect").and_then(Value::as_array) else {
                continue;
            };
            let tr_low = tr_obj
                .get("lowLevelAccess")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let eff_low = low_level_access || tr_low;
            for (j, ef) in effects.iter().enumerate() {
                let Some(ef_obj) = ef.as_object() else {
                    continue;
                };
                if ef_obj.get("type").and_then(Value::as_str) != Some("triggerlua") {
                    continue;
                }
                let Some(code) = ef_obj.get("code").and_then(Value::as_str) else {
                    continue;
                };
                if code.is_empty() {
                    continue;
                }
                let mut hasher = Sha256::new();
                hasher.update(code.as_bytes());
                let digest = hex::encode(hasher.finalize());
                let hash_prefix = &digest[..12.min(digest.len())];
                entries.push(TriggerLuaEntry {
                    key: format!("{source_id}:{i}:{j}:{hash_prefix}"),
                    source_name: source_name.to_string(),
                    source_id: source_id.to_string(),
                    source_kind: source_kind.to_string(),
                    code: code.to_string(),
                    low_level_access: eff_low,
                });
            }
        }
    };

    if let Some(ch) = char_obj {
        if let Some(tr_list) = ch.get("triggerscript").and_then(Value::as_array) {
            let name = ch
                .get("name")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .unwrap_or("character");
            let id_part = ch
                .get("chaId")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .or_else(|| {
                    ch.get("name")
                        .and_then(Value::as_str)
                        .filter(|s| !s.is_empty())
                })
                .unwrap_or("0");
            push_from(
                tr_list,
                name,
                &format!("char:{id_part}"),
                char_low_level,
                "bot",
            );
        }
    }

    for m in modules {
        let Some(m_obj) = m.as_object() else {
            continue;
        };
        let tr_list = m_obj
            .get("trigger")
            .and_then(Value::as_array)
            .or_else(|| m_obj.get("triggerscript").and_then(Value::as_array));
        let Some(tr_list) = tr_list else {
            continue;
        };
        let name = m_obj
            .get("name")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .or_else(|| {
                m_obj
                    .get("id")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
            })
            .unwrap_or("module");
        let id_part = m_obj
            .get("id")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .or_else(|| {
                m_obj
                    .get("name")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
            })
            .unwrap_or("0");
        let low = m_obj
            .get("lowLevelAccess")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        push_from(tr_list, name, &format!("mod:{id_part}"), low, "module");
    }

    entries
}

pub fn normalize_prompt_messages_from_lua(val: &Value) -> Vec<Value> {
    let parsed: Value = match val {
        Value::String(s) => match serde_json::from_str::<Value>(s) {
            Ok(Value::String(inner)) => return vec![json!({ "role": "user", "content": inner })],
            Ok(other) => other,
            Err(_) => {
                return if s.is_empty() {
                    Vec::new()
                } else {
                    vec![json!({ "role": "user", "content": s })]
                };
            }
        },
        other => other.clone(),
    };
    let Some(arr) = parsed.as_array() else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for item in arr {
        let Some(obj) = item.as_object() else {
            continue;
        };
        let raw_role = obj
            .get("role")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_ascii_lowercase();
        let role = match raw_role.as_str() {
            "char" | "model" | "assistant" | "bot" => "assistant",
            "system" | "sys" => "system",
            _ => "user",
        };
        let content_val = obj
            .get("content")
            .or_else(|| obj.get("data"))
            .or_else(|| obj.get("text"));
        let content = match content_val {
            Some(Value::String(s)) => s.clone(),
            Some(Value::Null) | None => String::new(),
            Some(other) => other.to_string(),
        };
        out.push(json!({ "role": role, "content": content }));
    }
    out
}

pub fn estimate_token_count(text: &str) -> usize {
    if text.is_empty() {
        return 0;
    }
    let mut ascii_chars = 0usize;
    let mut non_ascii_chars = 0usize;
    for ch in text.chars() {
        if (ch as u32) <= 0x7f {
            ascii_chars += 1;
        } else {
            non_ascii_chars += 1;
        }
    }
    ascii_chars.div_ceil(4) + non_ascii_chars
}

pub fn lua_options_val_to_array(val: &Value) -> Vec<String> {
    match val {
        Value::Array(arr) => arr.iter().map(value_to_string).collect(),
        Value::Object(obj) => {
            let mut pairs: Vec<(usize, String)> = obj
                .iter()
                .filter_map(|(k, v)| k.parse::<usize>().ok().map(|n| (n, value_to_string(v))))
                .collect();
            pairs.sort_by_key(|(n, _)| *n);
            pairs.into_iter().map(|(_, v)| v).collect()
        }
        _ => Vec::new(),
    }
}

pub fn value_to_string(v: &Value) -> String {
    risumote_prompt::cbs::json_scalar_to_string(v)
}

pub fn build_asset_path_index(
    char_obj: Option<&Value>,
    modules: &[Value],
) -> HashMap<String, String> {
    let mut map: HashMap<String, String> = HashMap::new();
    let media_ext_re = Regex::with_flags(risumote_prompt::guards::MEDIA_EXT_PATTERN, "i")
        .expect("valid ext regex");

    let mut add_entry = |raw_name: &str, raw_path: &str, ext: &str| {
        let name = raw_name.trim();
        let p = raw_path.trim();
        if name.is_empty() || p.is_empty() {
            return;
        }
        map.entry(name.to_string()).or_insert_with(|| p.to_string());
        let lower = name.to_ascii_lowercase();
        map.entry(lower.clone()).or_insert_with(|| p.to_string());
        if let Some(m) = media_ext_re.find(&lower) {
            let no_ext = &lower[..m.start()];
            if !no_ext.is_empty() {
                map.entry(no_ext.to_string())
                    .or_insert_with(|| p.to_string());
            }
        }
        if !ext.is_empty() && !lower.contains('.') {
            let with_ext = format!("{lower}.{}", ext.to_ascii_lowercase());
            map.entry(with_ext).or_insert_with(|| p.to_string());
        }
    };

    let mut push_list = |arr_opt: Option<&Vec<Value>>| {
        let Some(arr) = arr_opt else {
            return;
        };
        for item in arr {
            if let Some(tuple) = item.as_array() {
                let n = tuple.first().and_then(Value::as_str).unwrap_or("");
                let p = tuple.get(1).and_then(Value::as_str).unwrap_or("");
                let ext = tuple.get(2).and_then(Value::as_str).unwrap_or("");
                add_entry(n, p, ext);
            } else if let Some(obj) = item.as_object() {
                let n = obj.get("name").and_then(Value::as_str).unwrap_or("");
                let p = obj
                    .get("key")
                    .and_then(Value::as_str)
                    .or_else(|| obj.get("path").and_then(Value::as_str))
                    .unwrap_or("");
                let ext = obj.get("ext").and_then(Value::as_str).unwrap_or("");
                add_entry(n, p, ext);
            }
        }
    };

    if let Some(ch) = char_obj {
        push_list(ch.get("additionalAssets").and_then(Value::as_array));
        push_list(ch.get("emotionImages").and_then(Value::as_array));
    }
    for m in modules {
        push_list(m.get("assets").and_then(Value::as_array));
    }

    map
}
