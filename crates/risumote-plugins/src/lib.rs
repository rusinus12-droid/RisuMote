// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! RisuMote embedded QuickJS-NG (`rquickjs`) plugin adapter (Phase 6).

pub mod adapter;
pub mod gui_templates;
pub mod header;
pub mod maru;
pub mod storage;
pub mod types;
pub mod vm;

pub use adapter::PluginAdapter;
pub use gui_templates::{build_live_gui_viewer_srcdoc, build_plugin_gui_srcdoc};
pub use header::{
    check_url_allowed, compute_plugin_script_sig, diff_plugin_prompt_injection,
    is_gui_instance_lock_key, parse_plugin_header, pick_preferred_plugin_gui_entry,
    resolve_last_user_preview, URL_BLACKLIST,
};
pub use maru::{
    MaruEntryInfo, MaruHubStatus, BUNDLED_MARU_SCRIPT, MARU_LEGACY_STORAGE_KEY, MARU_PLUGIN_NAME,
    MARU_STORAGE_KEY,
};
pub use types::{
    BoxFuture, LiveGuiClientView, LiveGuiEventOptions, LiveGuiFileInput, PluginAdapterOptions,
    PluginArgDef, PluginHeader, PluginHooksSummary, PluginHost, PluginListItem, PluginTurnContext,
    PluginUiItem, RootWidgetClickOptions, RootWidgetDragOptions, SurfaceActionOptions, VmBlobEntry,
    VmDownloadEntry,
};

#[cfg(test)]
mod tests;
