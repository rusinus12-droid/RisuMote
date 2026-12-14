// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! RisuMote Lua 5.4 (`mlua`) and ECMAScript regex (`regress`) module adapter (Phase 4).

pub mod adapter;
pub mod lua_runtime;
pub mod regex_scripts;
pub mod types;

pub use adapter::ModuleAdapter;
pub use regex_scripts::{
    apply_leave_preset_display_compat, apply_toggle_syntax_defaults, assign_both_toggle_keys,
    build_asset_path_index, collect_trigger_lua_entries, estimate_token_count,
    lua_options_val_to_array, normalize_prompt_messages_from_lua, run_regex_scripts,
    shield_thought_blocks, strip_thought_blocks_for_display,
};
pub use types::{
    BoxFuture, DisplayLuaResult, InteractionOptions, InteractionResult, ManualTriggerOptions,
    ManualTriggerResult, ModuleHost, ModuleImageRequest, ModuleLlmRequest, ModuleLlmResponse,
    PromptPause, ToggleContext, TriggerLuaEntry, TriggerNotice, TriggerRunResult, TurnPrepOptions,
};
