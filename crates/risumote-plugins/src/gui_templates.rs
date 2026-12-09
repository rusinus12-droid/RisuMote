// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! Sandboxed iframe srcdoc builders for Plugin GUI and Live Backend GUI.

use serde_json::{json, Map, Value};

use crate::types::PluginUiItem;

const LIVE_GUI_VIEWER_TEMPLATE: &str = include_str!("../templates/live_gui_viewer.html");
const PLUGIN_GUI_TEMPLATE: &str = include_str!("../templates/plugin_gui.html");

fn escape_json_for_script_tag(val: &Value) -> String {
    serde_json::to_string(val)
        .unwrap_or_else(|_| "{}".to_string())
        .replace("</", "<\\/")
}

fn theme_palette(theme: &str) -> (&'static str, &'static str, &'static str) {
    if theme == "light" {
        ("light", "#ffffff", "#1b1c1d")
    } else {
        ("dark", "#0f172a", "#e2e8f0")
    }
}

pub fn build_live_gui_viewer_srcdoc(
    plugin_name: &str,
    display_name: &str,
    theme: &str,
    transparent: bool,
) -> String {
    let (scheme, opaque_bg, text) = theme_palette(theme);
    let bg = if transparent {
        "transparent"
    } else {
        opaque_bg
    };
    let safe_meta_json = escape_json_for_script_tag(&json!({
        "name": plugin_name,
        "displayName": if display_name.is_empty() { plugin_name } else { display_name },
        "theme": scheme,
        "transparent": transparent,
    }));
    LIVE_GUI_VIEWER_TEMPLATE
        .replace("__THEME_SCHEME__", scheme)
        .replace("__THEME_BG__", bg)
        .replace("__THEME_TEXT__", text)
        .replace("__SAFE_META_JSON__", &safe_meta_json)
}

#[allow(clippy::too_many_arguments)]
pub fn build_plugin_gui_srcdoc(
    plugin_name: &str,
    display_name: &str,
    script: &str,
    ui_items: &[PluginUiItem],
    entry_id: &str,
    theme: &str,
    web_local_snapshot: &Map<String, Value>,
    web_session_snapshot: &Map<String, Value>,
) -> String {
    let (scheme, bg, text) = theme_palette(theme);
    let safe_script_json = escape_json_for_script_tag(&Value::String(script.to_string()));
    let safe_meta_json = escape_json_for_script_tag(&json!({
        "name": plugin_name,
        "displayName": if display_name.is_empty() { plugin_name } else { display_name },
        "entryId": entry_id,
        "knownUiItems": ui_items,
        "theme": scheme,
        "webLocalSnapshot": web_local_snapshot,
        "webSessionSnapshot": web_session_snapshot,
    }));
    PLUGIN_GUI_TEMPLATE
        .replace("__THEME_SCHEME__", scheme)
        .replace("__THEME_BG__", bg)
        .replace("__THEME_TEXT__", text)
        .replace("__SAFE_META_JSON__", &safe_meta_json)
        .replace("__SAFE_SCRIPT_JSON__", &safe_script_json)
}
