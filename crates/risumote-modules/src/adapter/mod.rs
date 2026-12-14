// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! High-level `ModuleAdapter` coordinating regex scripts, Lua 5.4 engines, triggers, and display passes.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{json, Map, Value};

use crate::lua_runtime::{
    build_lua_engine, call_global_function_exists, coerce_edit_request_result, has_edit_handler,
    run_cbs_on_ctx, run_edit_handlers, run_trigger_call, ActiveTurnCtx, EngineHolder, PromptState,
};
use crate::regex_scripts::{
    apply_leave_preset_display_compat, apply_toggle_syntax_defaults, assign_both_toggle_keys,
    build_asset_path_index, collect_trigger_lua_entries, run_regex_scripts, shield_thought_blocks,
    value_to_string,
};
use crate::types::{
    DisplayLuaResult, InteractionOptions, InteractionResult, ManualTriggerOptions,
    ManualTriggerResult, ModuleHost, PromptPause, TriggerLuaEntry, TriggerRunResult,
    TurnPrepOptions,
};

mod display;
mod triggers;
mod vars;

const MAX_ENGINES: usize = 24;
const DISPLAY_CTX_TTL: Duration = Duration::from_millis(5000);
/// Host RPC timeouts (ms) used by the adapter.
const RPC_TURN_MODULES_TIMEOUT_MS: u64 = 15_000;
const RPC_DB_TIMEOUT_MS: u64 = 10_000;
const RPC_DISPLAY_META_TIMEOUT_MS: u64 = 6_000;
const RPC_CHAT_TIMEOUT_MS: u64 = 8_000;

#[derive(Clone)]
struct DisplayCtxCache {
    key: String,
    at: Instant,
    char_obj: Option<Value>,
    modules: Vec<Value>,
    global_chat_variables: HashMap<String, String>,
    global_display_scripts: Vec<Value>,
    asset_paths_by_name: HashMap<String, String>,
    has_lua_edit_display: bool,
}

struct TurnCtxRestoreGuard {
    target: Arc<Mutex<ActiveTurnCtx>>,
    prev: Option<ActiveTurnCtx>,
}

impl Drop for TurnCtxRestoreGuard {
    fn drop(&mut self) {
        if let Some(prev) = self.prev.take() {
            *self.target.lock().expect("active_ctx lock") = prev;
        }
    }
}

type SharedEngine = Arc<tokio::sync::Mutex<EngineHolder>>;
type EngineMap = HashMap<String, (u64, SharedEngine)>;

pub struct ModuleAdapter {
    host: Arc<dyn ModuleHost>,
    active_ctx: Arc<Mutex<ActiveTurnCtx>>,
    engines: tokio::sync::Mutex<EngineMap>,
    engine_use_seq: AtomicU64,
    display_cache: tokio::sync::Mutex<Option<DisplayCtxCache>>,
    display_pass_lock: tokio::sync::Mutex<()>,
    turns_starting: AtomicUsize,
}

impl ModuleAdapter {
    pub fn new(host: Arc<dyn ModuleHost>) -> Self {
        Self {
            host,
            active_ctx: Arc::new(Mutex::new(ActiveTurnCtx::default())),
            engines: tokio::sync::Mutex::new(HashMap::new()),
            engine_use_seq: AtomicU64::new(0),
            display_cache: tokio::sync::Mutex::new(None),
            display_pass_lock: tokio::sync::Mutex::new(()),
            turns_starting: AtomicUsize::new(0),
        }
    }

    pub fn is_active(&self) -> bool {
        self.active_ctx.lock().expect("active_ctx lock").active
    }

    pub fn get_turn_objects(&self) -> (Option<Value>, Option<Value>) {
        let ctx = self.active_ctx.lock().expect("active_ctx lock");
        (ctx.char_obj.clone(), ctx.chat_obj.clone())
    }

    pub fn sync_turn_objects(&self, char_obj: Option<Value>, chat_obj: Option<Value>) {
        let mut ctx = self.active_ctx.lock().expect("active_ctx lock");
        if !ctx.active {
            return;
        }
        if let Some(ch) = char_obj {
            ctx.char_obj = Some(ch);
        }
        if let Some(chat) = chat_obj {
            ctx.chat_obj = Some(chat);
        }
    }

    pub async fn invalidate_display_cache(&self) {
        *self.display_cache.lock().await = None;
    }

    pub async fn dispose(&self) {
        *self.display_cache.lock().await = None;
        self.engines.lock().await.clear();
    }

    pub async fn end_turn(&self) {
        self.invalidate_display_cache().await;
        let mut ctx = self.active_ctx.lock().expect("active_ctx lock");
        ctx.active = false;
        ctx.prompt_state = None;
    }

    fn get_all_merged_scripts_from(ctx: &ActiveTurnCtx) -> Vec<Value> {
        let mut out = Vec::new();
        if let Some(ch) = ctx.char_obj.as_ref() {
            if let Some(arr) = ch
                .get("customscript")
                .and_then(Value::as_array)
                .or_else(|| ch.get("customScripts").and_then(Value::as_array))
            {
                out.extend(arr.iter().cloned());
            }
        }
        for m in &ctx.modules {
            if let Some(arr) = m
                .get("regex")
                .and_then(Value::as_array)
                .or_else(|| m.get("customScripts").and_then(Value::as_array))
            {
                out.extend(arr.iter().cloned());
            }
        }
        out
    }

    async fn load_active_modules_for_turn(&self, char_index: isize, chat_index: isize) -> Value {
        if !self.host.is_rpc_connected().await {
            return json!({ "modules": [], "globalChatVariables": {} });
        }
        match self
            .host
            .rpc_invoke(
                "db.getActiveModules",
                vec![json!(char_index), json!(chat_index)],
                RPC_TURN_MODULES_TIMEOUT_MS,
            )
            .await
        {
            Ok(v) if v.is_object() => v,
            _ => json!({ "modules": [], "globalChatVariables": {} }),
        }
    }

    async fn create_or_get_engine(
        &self,
        entry: &TriggerLuaEntry,
    ) -> Result<Arc<tokio::sync::Mutex<EngineHolder>>, String> {
        let seq = self.engine_use_seq.fetch_add(1, Ordering::Relaxed) + 1;
        {
            let mut map = self.engines.lock().await;
            if let Some((last_used, holder)) = map.get_mut(&entry.key) {
                *last_used = seq;
                return Ok(holder.clone());
            }
        }

        let holder = build_lua_engine(entry, self.active_ctx.clone(), self.host.clone())
            .await
            .map_err(|e| e.to_string())?;
        let arc_holder = Arc::new(tokio::sync::Mutex::new(holder));

        let mut map = self.engines.lock().await;
        if let Some((last_used, existing)) = map.get_mut(&entry.key) {
            *last_used = seq;
            return Ok(existing.clone());
        }
        if map.len() >= MAX_ENGINES {
            if let Some(oldest_key) = map
                .iter()
                .min_by_key(|(_, (used, _))| *used)
                .map(|(k, _)| k.clone())
            {
                map.remove(&oldest_key);
            }
        }
        map.insert(entry.key.clone(), (seq, arc_holder.clone()));
        Ok(arc_holder)
    }

    async fn build_turn_context(&self, opts: TurnPrepOptions, wait_for_display_pass: bool) {
        let (modules, db_globals, char_low_level) = if let Some(mods) = opts.modules_override {
            (mods, opts.global_vars_override.unwrap_or_default(), false)
        } else {
            let payload = self
                .load_active_modules_for_turn(opts.char_index, opts.chat_index)
                .await;
            let mods = payload
                .get("modules")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            let mut gmap = HashMap::new();
            if let Some(obj) = payload
                .get("globalChatVariables")
                .and_then(Value::as_object)
            {
                for (k, v) in obj {
                    if !v.is_null() {
                        gmap.insert(k.clone(), value_to_string(v));
                    }
                }
            }
            let cll = payload
                .get("charLowLevelAccess")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            (mods, gmap, cll)
        };

        let mut char_obj = opts.char_obj;
        if char_low_level {
            if let Some(obj) = char_obj.as_mut().and_then(Value::as_object_mut) {
                if !obj.contains_key("lowLevelAccess") {
                    obj.insert("lowLevelAccess".into(), Value::Bool(true));
                }
            }
        }

        let _display_guard = if wait_for_display_pass {
            Some(self.display_pass_lock.lock().await)
        } else {
            None
        };

        let persona_name = char_obj
            .as_ref()
            .and_then(|c| c.get("personaName"))
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| {
                if opts.persona_name.is_empty() {
                    "User".to_string()
                } else {
                    opts.persona_name.clone()
                }
            });

        let global_vars = self
            .compute_global_vars(
                char_obj.as_ref(),
                opts.chat_obj.as_ref(),
                &modules,
                &db_globals,
            )
            .await;

        let mut ctx = self.active_ctx.lock().expect("active_ctx lock");
        *ctx = ActiveTurnCtx {
            active: true,
            char_index: opts.char_index,
            chat_index: opts.chat_index,
            char_obj,
            chat_obj: opts.chat_obj,
            modules,
            global_vars,
            persona_name,
            persona_prompt: opts.persona_prompt,
            stop_sending: false,
            needs_display_refresh: false,
            prompt_state: None,
        };
    }

    pub async fn prepare_turn(&self, opts: TurnPrepOptions) {
        self.turns_starting.fetch_add(1, Ordering::SeqCst);
        self.build_turn_context(opts, true).await;
        self.turns_starting.fetch_sub(1, Ordering::SeqCst);
    }
}

fn format_num(n: f64) -> String {
    if n.fract() == 0.0 && n >= (i64::MIN as f64) && n <= (i64::MAX as f64) {
        (n as i64).to_string()
    } else {
        n.to_string()
    }
}

#[cfg(test)]
mod tests;
