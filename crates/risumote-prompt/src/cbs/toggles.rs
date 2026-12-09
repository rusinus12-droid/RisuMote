// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! Preset toggle parsing/normalization and CBS truthiness.

#[allow(unused_imports)]
use super::*;

/// JS-style scalar coercion (`null` → "", arrays/objects → compact JSON).
pub fn json_scalar_to_string(val: &Value) -> String {
    match val {
        Value::Null => String::new(),
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => n.to_string(),
        Value::String(s) => s.clone(),
        Value::Array(_) | Value::Object(_) => val.to_string(),
    }
}

pub(crate) fn assign_toggle_pair(out: &mut BTreeMap<String, String>, raw_key: &str, val: &str) {
    let k = raw_key.trim();
    if k.is_empty() {
        return;
    }
    let full_key = if k.starts_with("toggle_") {
        k.to_string()
    } else {
        format!("toggle_{k}")
    };
    let v = val.to_string();
    out.insert(k.to_string(), v.clone());
    out.insert(full_key, v);
}

/// Parses RisuAI `toggleSyntax` and `defaultVariables` declarations into both bare
/// and `toggle_`-prefixed keys.
pub fn parse_preset_default_toggles(
    toggle_syntax: &str,
    default_variables_text: &str,
) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for raw_line in toggle_syntax.split(['\n', '\r']) {
        let line = raw_line.trim();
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
        assign_toggle_pair(&mut out, key, def_val);
    }

    for raw_line in default_variables_text.split(['\n', '\r']) {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with("//") {
            continue;
        }
        if let Some(eq) = line.find('=') {
            if eq == 0 {
                continue;
            }
            let key = line[..eq].trim();
            let val = line[eq + 1..].trim();
            assign_toggle_pair(&mut out, key, val);
        }
    }
    out
}

/// Merges toggle values from `src` into `target`, populating both `toggle_*` and bare keys.
pub fn normalize_toggle_map_into(
    target: &mut BTreeMap<String, String>,
    src: &BTreeMap<String, String>,
) {
    for (raw_key, raw_val) in src {
        let k = raw_key.trim();
        if k.is_empty() {
            continue;
        }
        target.insert(k.to_string(), raw_val.clone());
        if let Some(bare) = k.strip_prefix("toggle_") {
            target.insert(bare.to_string(), raw_val.clone());
        } else {
            target.insert(format!("toggle_{k}"), raw_val.clone());
        }
    }
}

/// Merges toggle values from a JSON object into `target`.
pub fn normalize_toggle_json_into(
    target: &mut BTreeMap<String, String>,
    src: &serde_json::Map<String, Value>,
) {
    for (raw_key, raw_val) in src {
        let k = raw_key.trim();
        if k.is_empty() {
            continue;
        }
        let v = json_scalar_to_string(raw_val);
        target.insert(k.to_string(), v.clone());
        if let Some(bare) = k.strip_prefix("toggle_") {
            target.insert(bare.to_string(), v);
        } else {
            target.insert(format!("toggle_{k}"), v);
        }
    }
}

/// CBS truthiness check matching RisuAI/Node semantics.
pub fn is_cbs_truthy(val: &str) -> bool {
    let s = val.trim().to_ascii_lowercase();
    !s.is_empty() && s != "0" && s != "false" && s != "null" && s != "undefined" && s != "nan"
}
