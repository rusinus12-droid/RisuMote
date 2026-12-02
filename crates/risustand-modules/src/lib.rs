//! RisuStand Lua 5.4 (`mlua`) and ECMAScript regex (`regress`) module adapter (Phase 4).

pub mod adapter;
pub mod lua_runtime;
pub mod regex_scripts;
pub mod types;

pub use adapter::ModuleAdapter;
pub use regex_scripts::{
    apply_toggle_syntax_defaults, assign_both_toggle_keys, build_asset_path_index,
    collect_trigger_lua_entries, estimate_token_count, lua_options_val_to_array,
    normalize_prompt_messages_from_lua, run_regex_scripts,
};
pub use types::{
    BoxFuture, DisplayLuaResult, InteractionOptions, InteractionResult, ManualTriggerOptions,
    ManualTriggerResult, ModuleHost, ModuleImageRequest, ModuleLlmRequest, ModuleLlmResponse,
    PromptPause, ToggleContext, TriggerLuaEntry, TriggerNotice, TriggerRunResult, TurnPrepOptions,
};
