// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! Request parsing and snapshot helpers for direct routes.

#[allow(unused_imports)]
use super::*;

pub(crate) fn parse_optional_isize_str(s: Option<&str>) -> Option<isize> {
    s.map(str::trim)
        .filter(|x| !x.is_empty())
        .and_then(|x| x.parse::<isize>().ok())
}

pub(crate) fn snapshot_ends_with_user_message(snap: &Value) -> bool {
    let Some(msgs) = snap.get("messages").and_then(Value::as_array) else {
        return false;
    };
    msgs.last()
        .and_then(|m| m.get("role"))
        .and_then(Value::as_str)
        == Some("user")
}

pub(crate) fn manual_toggles_from_config(raw: &[Value]) -> Vec<ManualPresetToggle> {
    raw.iter()
        .filter_map(|v| serde_json::from_value::<ManualPresetToggle>(v.clone()).ok())
        .collect()
}

pub(crate) fn collect_registered_asset_names(snap: &Value) -> Vec<String> {
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    let mut push = |s: &str| {
        let t = s.trim();
        if !t.is_empty() && seen.insert(t.to_string()) {
            out.push(t.to_string());
        }
    };
    if let Some(ctx) = snap.get("charContext").and_then(Value::as_object) {
        for key in ["charAssetNames", "emotionNames"] {
            if let Some(arr) = ctx.get(key).and_then(Value::as_array) {
                for item in arr {
                    if let Some(s) = item.as_str() {
                        push(s);
                    }
                }
            }
        }
        if let Some(map) = ctx.get("moduleAssetMap").and_then(Value::as_object) {
            for arr_val in map.values() {
                if let Some(arr) = arr_val.as_array() {
                    for item in arr {
                        if let Some(s) = item.as_str() {
                            push(s);
                        }
                    }
                }
            }
        }
    }
    if let Some(amap) = snap.get("assetMap").and_then(Value::as_object) {
        for k in amap.keys() {
            push(k);
        }
    }
    out
}

pub(crate) fn parse_prompt_snapshot(snap_val: &Value) -> PromptSnapshot {
    match serde_json::from_value::<PromptSnapshot>(snap_val.clone()) {
        Ok(s) => s,
        Err(e) => {
            tracing::warn!("[DirectPrompt] PromptSnapshot deserialization failed: {e}");
            PromptSnapshot::default()
        }
    }
}
