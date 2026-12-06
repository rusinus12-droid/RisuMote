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
    build_asset_path_index, collect_trigger_lua_entries, run_regex_scripts, value_to_string,
};
use crate::types::{
    DisplayLuaResult, InteractionOptions, InteractionResult, ManualTriggerOptions,
    ManualTriggerResult, ModuleHost, PromptPause, TriggerLuaEntry, TriggerRunResult,
    TurnPrepOptions,
};

const MAX_ENGINES: usize = 24;
const DISPLAY_CTX_TTL: Duration = Duration::from_millis(5000);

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

    async fn compute_global_vars(
        &self,
        char_obj: Option<&Value>,
        chat_obj: Option<&Value>,
        modules: &[Value],
        db_globals: &HashMap<String, String>,
    ) -> HashMap<String, String> {
        let mut out = HashMap::new();
        let t_ctx = self.host.get_toggle_context().await;
        if !t_ctx.preset_toggle_syntax.is_empty() || !t_ctx.preset_default_variables.is_empty() {
            apply_toggle_syntax_defaults(
                &t_ctx.preset_toggle_syntax,
                &t_ctx.preset_default_variables,
                &mut out,
            );
        }
        for m in modules {
            if let Some(syn) = m.get("customModuleToggle").and_then(Value::as_str) {
                if !syn.is_empty() {
                    apply_toggle_syntax_defaults(syn, "", &mut out);
                }
            }
        }
        if let Some(syn) = char_obj
            .and_then(|c| c.get("customModuleToggle"))
            .and_then(Value::as_str)
        {
            if !syn.is_empty() {
                apply_toggle_syntax_defaults(syn, "", &mut out);
            }
        }
        for (k, v) in db_globals {
            assign_both_toggle_keys(&mut out, k, v);
        }
        for (k, v) in &t_ctx.global_toggle_values {
            assign_both_toggle_keys(&mut out, k, v);
        }
        let remote_toggles = self.host.get_remote_toggle_values().await;
        for (k, v) in &remote_toggles {
            if !k.is_empty() {
                assign_both_toggle_keys(&mut out, k, v);
            }
        }
        let use_local = chat_obj
            .and_then(|c| c.get("useLocallySetGlobalVariables"))
            .and_then(Value::as_bool)
            .unwrap_or(false)
            || t_ctx.use_local;
        if use_local {
            for (k, v) in &t_ctx.local_toggle_values {
                if !k.is_empty() {
                    assign_both_toggle_keys(&mut out, k, v);
                }
            }
            if let Some(gl) = chat_obj
                .and_then(|c| c.get("GLGlobalVariables"))
                .and_then(Value::as_object)
            {
                for (k, v) in gl {
                    if !k.is_empty() && !v.is_null() {
                        assign_both_toggle_keys(&mut out, k, &value_to_string(v));
                    }
                }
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
                15_000,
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

    pub async fn run_trigger_mode(
        &self,
        mode: &str,
        data: &str,
        meta: Option<Value>,
    ) -> TriggerRunResult {
        let (is_active, char_obj, modules, char_index, chat_index) = {
            let ctx = self.active_ctx.lock().expect("active_ctx lock");
            (
                ctx.active,
                ctx.char_obj.clone(),
                ctx.modules.clone(),
                ctx.char_index,
                ctx.chat_index,
            )
        };
        if !is_active {
            return TriggerRunResult::default();
        }
        let Some(lua_fn_name) = (match mode {
            "start" => Some("onStart"),
            "input" => Some("onInput"),
            "output" => Some("onOutput"),
            "onButtonClick" => Some("onButtonClick"),
            "onFormSubmit" => Some("onFormSubmit"),
            _ => None,
        }) else {
            return TriggerRunResult::default();
        };

        let entries = collect_trigger_lua_entries(char_obj.as_ref(), &modules);
        let mut handled = false;
        let trigger_id = format!("rs_{char_index}_{chat_index}");

        for entry in entries {
            let holder_arc = match self.create_or_get_engine(&entry).await {
                Ok(h) => h,
                Err(e) => {
                    tracing::warn!("[Module:{}] compile error: {e}", entry.source_name);
                    continue;
                }
            };
            let holder = holder_arc.lock().await;
            if !call_global_function_exists(&holder.lua, lua_fn_name) {
                continue;
            }
            handled = true;
            let prev_ll = holder
                .allow_low_level
                .swap(entry.low_level_access, Ordering::Relaxed);
            let call_args = match mode {
                "onButtonClick" => vec![json!(trigger_id), json!(data)],
                "onFormSubmit" => {
                    let key = meta
                        .as_ref()
                        .and_then(|m| m.get("key"))
                        .and_then(Value::as_str)
                        .filter(|s| !s.is_empty())
                        .unwrap_or(data)
                        .to_string();
                    let form_vals = meta
                        .as_ref()
                        .and_then(|m| m.get("formValues"))
                        .cloned()
                        .unwrap_or_else(|| json!({}));
                    let payload = json!({ "data": form_vals }).to_string();
                    vec![json!(trigger_id), json!(key), json!(payload)]
                }
                _ => vec![json!(trigger_id)],
            };

            let act_kind = if entry.source_kind == "bot" {
                "bot_module"
            } else {
                "module"
            };
            let act_id = self
                .host
                .begin_activity(act_kind, &entry.source_name, lua_fn_name)
                .await;
            let call_res = run_trigger_call(&holder.lua, lua_fn_name, call_args).await;
            self.host.end_activity(act_id).await;
            holder.allow_low_level.store(prev_ll, Ordering::Relaxed);

            match call_res {
                Ok(ret) => {
                    if mode == "onButtonClick" && !ret.is_null() {
                        break;
                    }
                }
                Err(e) => {
                    tracing::warn!("[Module:{}] {lua_fn_name} error: {e}", entry.source_name);
                }
            }
        }

        let ctx = self.active_ctx.lock().expect("active_ctx lock");
        TriggerRunResult {
            stop_sending: ctx.stop_sending,
            needs_display_refresh: ctx.needs_display_refresh,
            handled,
        }
    }

    pub async fn run_edit_phase(
        &self,
        phase: &str,
        data: Value,
        meta: Value,
        skip_regex: bool,
    ) -> Value {
        let regex_mode = match phase {
            "editInput" => Some("editinput"),
            "editRequest" => Some("editprocess"),
            "editOutput" => Some("editoutput"),
            "editDisplay" => Some("editdisplay"),
            _ => None,
        };

        let (is_active, scripts) = {
            let ctx = self.active_ctx.lock().expect("active_ctx lock");
            (
                ctx.active,
                if ctx.active {
                    Self::get_all_merged_scripts_from(&ctx)
                } else {
                    Vec::new()
                },
            )
        };

        let mut current = data;

        // 1) Custom regex scripts
        if !skip_regex {
            if let Some(rmode) = regex_mode {
                let has_match_script = scripts.iter().any(|s| {
                    s.get("type").and_then(Value::as_str) == Some(rmode)
                        && s.get("in")
                            .and_then(Value::as_str)
                            .is_some_and(|p| !p.is_empty())
                });
                if has_match_script {
                    let act_id = self
                        .host
                        .begin_activity("module", "정규식 스크립트", phase)
                        .await;
                    if phase == "editRequest" {
                        if let Some(arr) = current.as_array() {
                            let last_id = (arr.len() as isize - 1).max(0);
                            let mut next_arr = Vec::with_capacity(arr.len());
                            for (m_idx, m) in arr.iter().enumerate() {
                                let mut obj = m.as_object().cloned().unwrap_or_default();
                                let content =
                                    obj.get("content").map(value_to_string).unwrap_or_default();
                                let updated = run_regex_scripts(rmode, &content, &scripts, |t| {
                                    let mut ctx = self.active_ctx.lock().expect("active_ctx lock");
                                    run_cbs_on_ctx(&mut ctx, t, Some(m_idx as isize), Some(last_id))
                                });
                                obj.insert("content".into(), Value::String(updated));
                                next_arr.push(Value::Object(obj));
                            }
                            current = Value::Array(next_arr);
                        }
                    } else if let Some(s) = current.as_str() {
                        let updated = run_regex_scripts(rmode, s, &scripts, |t| {
                            let mut ctx = self.active_ctx.lock().expect("active_ctx lock");
                            run_cbs_on_ctx(&mut ctx, t, None, None)
                        });
                        current = Value::String(updated);
                    }
                    self.host.end_activity(act_id).await;
                }
            }
        }

        if !is_active {
            return current;
        }

        // 2) Lua listenEdit handlers
        let (char_obj, modules, char_index, chat_index) = {
            let ctx = self.active_ctx.lock().expect("active_ctx lock");
            (
                ctx.char_obj.clone(),
                ctx.modules.clone(),
                ctx.char_index,
                ctx.chat_index,
            )
        };
        let entries = collect_trigger_lua_entries(char_obj.as_ref(), &modules);
        let trigger_id = format!("rs_{char_index}_{chat_index}");

        for entry in entries {
            let holder_arc = match self.create_or_get_engine(&entry).await {
                Ok(h) => h,
                Err(e) => {
                    tracing::warn!("[Module:{}] compile error: {e}", entry.source_name);
                    continue;
                }
            };
            let holder = holder_arc.lock().await;
            let prev_ll = holder.allow_low_level.swap(false, Ordering::Relaxed);
            let has_handlers = has_edit_handler(&holder.lua, phase).await.unwrap_or(true);
            if !has_handlers {
                holder.allow_low_level.store(prev_ll, Ordering::Relaxed);
                continue;
            }

            let act_kind = if entry.source_kind == "bot" {
                "bot_module"
            } else {
                "module"
            };
            let act_id = self
                .host
                .begin_activity(act_kind, &entry.source_name, phase)
                .await;
            let res = run_edit_handlers(&holder.lua, phase, &trigger_id, &current, &meta).await;
            self.host.end_activity(act_id).await;
            holder.allow_low_level.store(prev_ll, Ordering::Relaxed);

            match res {
                Ok(val) if !val.is_null() => {
                    if phase == "editRequest" {
                        if let Some(arr) = coerce_edit_request_result(val) {
                            current = Value::Array(arr);
                        }
                    } else if let Value::String(s) = val {
                        current = Value::String(s);
                    }
                }
                Ok(_) => {}
                Err(e) => {
                    tracing::warn!(
                        "[Module:{}] listenEdit({phase}) error: {e}",
                        entry.source_name
                    );
                }
            }
        }

        current
    }

    pub async fn run_manual_trigger(&self, opts: ManualTriggerOptions) -> ManualTriggerResult {
        let target = opts.trigger_name.trim().to_string();
        if target.is_empty() {
            return ManualTriggerResult {
                handled: false,
                pause: None,
                chat_obj: opts.chat_obj,
                char_obj: opts.char_obj,
            };
        }
        let was_active = self.is_active();
        self.prepare_turn(TurnPrepOptions {
            char_index: opts.char_index,
            chat_index: opts.chat_index,
            char_obj: opts.char_obj,
            chat_obj: opts.chat_obj,
            modules_override: opts.modules_override,
            global_vars_override: None,
            persona_name: opts.persona_name,
            persona_prompt: opts.persona_prompt,
        })
        .await;

        {
            let mut ctx = self.active_ctx.lock().expect("active_ctx lock");
            ctx.prompt_state = Some(PromptState {
                active: true,
                cursor: 0,
                answers: opts.prompt_answers,
                trigger_name: target.clone(),
                pause: None,
            });
        }

        let mut handled = false;
        let mut early_pause: Option<PromptPause> = None;

        // Layer 1: Non-Lua manual triggers (`setvar` / `v2SetVar`)
        let layer1_hit = {
            let mut ctx = self.active_ctx.lock().expect("active_ctx lock");
            let mut trig_sources: Vec<(String, String, Vec<Value>)> = Vec::new();
            if let Some(ch) = ctx.char_obj.as_ref() {
                if let Some(list) = ch.get("triggerscript").and_then(Value::as_array) {
                    let name = ch
                        .get("name")
                        .and_then(Value::as_str)
                        .unwrap_or("character")
                        .to_string();
                    trig_sources.push((name, "bot_module".to_string(), list.clone()));
                }
            }
            for m in &ctx.modules {
                let list_opt = m
                    .get("trigger")
                    .and_then(Value::as_array)
                    .or_else(|| m.get("triggerscript").and_then(Value::as_array));
                if let Some(list) = list_opt {
                    let name = m
                        .get("name")
                        .and_then(Value::as_str)
                        .or_else(|| m.get("id").and_then(Value::as_str))
                        .unwrap_or("module")
                        .to_string();
                    trig_sources.push((name, "module".to_string(), list.clone()));
                }
            }

            let mut applied_source: Option<(String, String)> = None;
            'outer: for (src_name, src_kind, list) in trig_sources {
                for tr in list {
                    if tr.get("type").and_then(Value::as_str) != Some("manual") {
                        continue;
                    }
                    let comment = tr.get("comment").and_then(Value::as_str).unwrap_or("");
                    let tid = tr.get("id").and_then(Value::as_str).unwrap_or("");
                    if comment != target && tid != target {
                        continue;
                    }
                    let Some(chat_obj) = ctx.chat_obj.as_mut().and_then(Value::as_object_mut)
                    else {
                        continue;
                    };
                    if !chat_obj.get("scriptstate").is_some_and(Value::is_object) {
                        chat_obj.insert("scriptstate".into(), Value::Object(Map::new()));
                    }
                    let Some(ss) = chat_obj
                        .get_mut("scriptstate")
                        .and_then(Value::as_object_mut)
                    else {
                        continue;
                    };
                    let mut applied = false;
                    if let Some(effects) = tr.get("effect").and_then(Value::as_array) {
                        for ef in effects {
                            let ef_type = ef.get("type").and_then(Value::as_str).unwrap_or("");
                            if ef_type != "setvar" && ef_type != "v2SetVar" {
                                continue;
                            }
                            let Some(var_name) = ef.get("var").and_then(Value::as_str) else {
                                continue;
                            };
                            if var_name.is_empty() {
                                continue;
                            }
                            let clean_key = var_name.strip_prefix('$').unwrap_or(var_name);
                            let full_key = format!("${clean_key}");
                            let op = ef.get("operator").and_then(Value::as_str).unwrap_or("=");
                            let val = ef.get("value").map(value_to_string).unwrap_or_default();
                            match op {
                                "+=" => {
                                    let cur_n = ss
                                        .get(&full_key)
                                        .and_then(|v| value_to_string(v).parse::<f64>().ok())
                                        .unwrap_or(0.0);
                                    let delta = val.parse::<f64>().unwrap_or(0.0);
                                    ss.insert(full_key, Value::String(format_num(cur_n + delta)));
                                }
                                "-=" => {
                                    let cur_n = ss
                                        .get(&full_key)
                                        .and_then(|v| value_to_string(v).parse::<f64>().ok())
                                        .unwrap_or(0.0);
                                    let delta = val.parse::<f64>().unwrap_or(0.0);
                                    ss.insert(full_key, Value::String(format_num(cur_n - delta)));
                                }
                                _ => {
                                    ss.insert(full_key, Value::String(val));
                                }
                            }
                            applied = true;
                        }
                    }
                    if applied {
                        applied_source = Some((src_kind, src_name));
                        break 'outer;
                    }
                }
            }
            applied_source
        };

        if let Some((src_kind, src_name)) = layer1_hit {
            let act_id = self
                .host
                .begin_activity(&src_kind, &src_name, &format!("메뉴: {target}"))
                .await;
            self.host.end_activity(act_id).await;
            let (char_obj, chat_obj) = self.get_turn_objects();
            {
                self.active_ctx
                    .lock()
                    .expect("active_ctx lock")
                    .prompt_state = None;
            }
            if !was_active {
                self.end_turn().await;
            }
            return ManualTriggerResult {
                handled: true,
                pause: None,
                chat_obj,
                char_obj,
            };
        }

        // Layer 2: Lua trigger functions named `target`
        let (char_obj, modules, char_index, chat_index) = {
            let ctx = self.active_ctx.lock().expect("active_ctx lock");
            (
                ctx.char_obj.clone(),
                ctx.modules.clone(),
                ctx.char_index,
                ctx.chat_index,
            )
        };
        let entries = collect_trigger_lua_entries(char_obj.as_ref(), &modules);
        let trigger_id = format!("rs_{char_index}_{chat_index}");

        for entry in entries {
            let holder_arc = match self.create_or_get_engine(&entry).await {
                Ok(h) => h,
                Err(e) => {
                    tracing::warn!("[Module:{}] compile error: {e}", entry.source_name);
                    continue;
                }
            };
            let holder = holder_arc.lock().await;
            if !call_global_function_exists(&holder.lua, &target) {
                continue;
            }
            handled = true;
            let prev_ll = holder
                .allow_low_level
                .swap(entry.low_level_access, Ordering::Relaxed);
            let act_kind = if entry.source_kind == "bot" {
                "bot_module"
            } else {
                "module"
            };
            let act_id = self
                .host
                .begin_activity(act_kind, &entry.source_name, &format!("트리거: {target}"))
                .await;
            let call_res = run_trigger_call(&holder.lua, &target, vec![json!(trigger_id)]).await;
            self.host.end_activity(act_id).await;
            holder.allow_low_level.store(prev_ll, Ordering::Relaxed);

            match call_res {
                Ok(_) => break,
                Err(e) => {
                    let pause_now = self
                        .active_ctx
                        .lock()
                        .expect("active_ctx lock")
                        .prompt_state
                        .as_ref()
                        .and_then(|ps| ps.pause.clone());
                    if let Some(p) = pause_now {
                        early_pause = Some(p);
                        break;
                    }
                    tracing::warn!(
                        "[Module:{}] manual trigger {target} error: {e}",
                        entry.source_name
                    );
                }
            }
        }

        let pause = if let Some(p) = early_pause {
            Some(p)
        } else {
            self.active_ctx
                .lock()
                .expect("active_ctx lock")
                .prompt_state
                .as_ref()
                .and_then(|ps| ps.pause.clone())
        };
        let (final_char, final_chat) = self.get_turn_objects();
        {
            self.active_ctx
                .lock()
                .expect("active_ctx lock")
                .prompt_state = None;
        }
        if !was_active {
            self.end_turn().await;
        }

        ManualTriggerResult {
            handled,
            pause,
            chat_obj: final_chat,
            char_obj: final_char,
        }
    }

    pub async fn run_interaction(&self, opts: InteractionOptions) -> InteractionResult {
        let was_active = self.is_active();
        self.prepare_turn(TurnPrepOptions {
            char_index: opts.char_index,
            chat_index: opts.chat_index,
            char_obj: opts.char_obj,
            chat_obj: opts.chat_obj,
            modules_override: opts.modules_override,
            global_vars_override: None,
            persona_name: opts.persona_name,
            persona_prompt: opts.persona_prompt,
        })
        .await;

        let res = if opts.kind == "form" {
            self.run_trigger_mode(
                "onFormSubmit",
                "",
                Some(json!({ "key": opts.key, "formValues": opts.form_values })),
            )
            .await
        } else {
            self.run_trigger_mode("onButtonClick", &opts.code, None)
                .await
        };

        let (char_obj, chat_obj) = self.get_turn_objects();
        if !was_active {
            self.end_turn().await;
        }

        InteractionResult {
            handled: res.handled,
            stop_sending: res.stop_sending,
            needs_display_refresh: res.needs_display_refresh,
            chat_obj,
            char_obj,
        }
    }

    pub async fn run_display_lua_for_snapshot(
        &self,
        base_snap: &Value,
        messages: Option<&[Value]>,
        persona_name_opt: Option<&str>,
    ) -> Option<DisplayLuaResult> {
        let _pass_guard = self.display_pass_lock.lock().await;
        if !self.host.is_rpc_connected().await
            || self.is_active()
            || self.turns_starting.load(Ordering::SeqCst) > 0
            || !base_snap.is_object()
        {
            return None;
        }

        let msg_list = messages.or_else(|| {
            base_snap
                .get("messages")
                .and_then(Value::as_array)
                .map(Vec::as_slice)
        })?;
        if msg_list.is_empty() {
            return None;
        }

        let c_idx = base_snap
            .get("charIndex")
            .and_then(Value::as_i64)
            .unwrap_or(-1) as isize;
        let ch_idx = base_snap
            .get("chatIndex")
            .and_then(Value::as_i64)
            .unwrap_or(0) as isize;
        if c_idx < 0 {
            return None;
        }

        let mod_sig = base_snap
            .get("chatModules")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .map(|m| {
                        let id = m.get("id").and_then(Value::as_str).unwrap_or("");
                        let en = if m.get("enabled").and_then(Value::as_bool).unwrap_or(false) {
                            1
                        } else {
                            0
                        };
                        format!("{id}:{en}")
                    })
                    .collect::<Vec<_>>()
                    .join(",")
            })
            .unwrap_or_default();
        let cache_key = format!("{c_idx}:{ch_idx}:{mod_sig}");
        let now = Instant::now();

        let mut cached = {
            let guard = self.display_cache.lock().await;
            guard.as_ref().and_then(|c| {
                if c.key == cache_key && now.duration_since(c.at) < DISPLAY_CTX_TTL {
                    Some(c.clone())
                } else {
                    None
                }
            })
        };

        let mut bundled_chat: Option<Value> = None;

        if cached.is_none() {
            let mut char_obj: Option<Value> = None;
            let mut mods: Vec<Value> = Vec::new();
            let mut global_chat_variables: HashMap<String, String> = HashMap::new();
            let mut global_display_scripts: Vec<Value> = Vec::new();

            if let Ok(bundle) = self
                .host
                .rpc_invoke(
                    "db.getDisplayLuaBundle",
                    vec![json!(c_idx), json!(ch_idx)],
                    10_000,
                )
                .await
            {
                if bundle.get("charObj").is_some_and(|v| !v.is_null()) {
                    char_obj = bundle.get("charObj").cloned();
                    mods = bundle
                        .get("modules")
                        .and_then(Value::as_array)
                        .cloned()
                        .unwrap_or_default();
                    if let Some(gcv) = bundle.get("globalChatVariables").and_then(Value::as_object)
                    {
                        for (k, v) in gcv {
                            if !v.is_null() {
                                global_chat_variables.insert(k.clone(), value_to_string(v));
                            }
                        }
                    }
                    bundled_chat = bundle.get("chatObj").filter(|v| !v.is_null()).cloned();
                    global_display_scripts = bundle
                        .get("globalDisplayScripts")
                        .and_then(Value::as_array)
                        .cloned()
                        .unwrap_or_default();
                }
            }

            if char_obj.is_none() {
                let (mod_res, char_res) = tokio::join!(
                    self.host.rpc_invoke(
                        "db.getActiveModules",
                        vec![json!(c_idx), json!(ch_idx)],
                        10_000
                    ),
                    async {
                        if let Ok(meta) = self
                            .host
                            .rpc_invoke("db.getCharacterDisplayMeta", vec![json!(c_idx)], 6_000)
                            .await
                        {
                            if meta.is_object() {
                                return Ok(meta);
                            }
                        }
                        self.host
                            .rpc_invoke("db.getCharacter", vec![json!(c_idx)], 10_000)
                            .await
                    }
                );
                let Ok(fetched_char) = char_res else {
                    return None;
                };
                if fetched_char.is_null() {
                    return None;
                }
                char_obj = Some(fetched_char);
                if let Ok(mp) = mod_res {
                    mods = mp
                        .get("modules")
                        .and_then(Value::as_array)
                        .cloned()
                        .unwrap_or_default();
                    if let Some(gcv) = mp.get("globalChatVariables").and_then(Value::as_object) {
                        for (k, v) in gcv {
                            if !v.is_null() {
                                global_chat_variables.insert(k.clone(), value_to_string(v));
                            }
                        }
                    }
                }
            }

            let entries = collect_trigger_lua_entries(char_obj.as_ref(), &mods);
            let has_lua_edit_display = entries
                .iter()
                .any(|e| e.code.to_ascii_lowercase().contains("listenedit"));

            let lua_reads_lore = has_lua_edit_display
                && entries.iter().any(|e| {
                    e.code.contains("getLoreBooks")
                        || e.code.contains("loadLoreBooks")
                        || e.code.contains("getPriorityLoreBook")
                });
            let needs_mod_lore = lua_reads_lore
                && mods
                    .iter()
                    .any(|m| !m.get("lorebook").is_some_and(Value::is_array));
            let needs_char_lore = lua_reads_lore
                && !char_obj
                    .as_ref()
                    .and_then(|c| c.get("globalLore"))
                    .is_some_and(Value::is_array);

            if needs_mod_lore || needs_char_lore {
                let (full_mod_res, full_char_res) = tokio::join!(
                    async {
                        if needs_mod_lore {
                            self.host
                                .rpc_invoke(
                                    "db.getActiveModules",
                                    vec![json!(c_idx), json!(ch_idx)],
                                    10_000,
                                )
                                .await
                                .ok()
                        } else {
                            None
                        }
                    },
                    async {
                        if needs_char_lore {
                            self.host
                                .rpc_invoke("db.getCharacter", vec![json!(c_idx)], 10_000)
                                .await
                                .ok()
                        } else {
                            None
                        }
                    }
                );
                if let Some(full) = full_mod_res {
                    let mut by_id: HashMap<String, Value> = HashMap::new();
                    if let Some(fmods) = full.get("modules").and_then(Value::as_array) {
                        for fm in fmods {
                            if let Some(id) = fm.get("id").and_then(Value::as_str) {
                                by_id.insert(id.to_string(), fm.clone());
                            }
                        }
                    }
                    for m in &mut mods {
                        if let Some(id) = m.get("id").and_then(Value::as_str).map(str::to_string) {
                            if let Some(full_mod) = by_id.get(&id) {
                                if let Some(lb) = full_mod.get("lorebook").filter(|v| v.is_array())
                                {
                                    if let Some(obj) = m.as_object_mut() {
                                        obj.insert("lorebook".into(), lb.clone());
                                    }
                                }
                            }
                        }
                    }
                }
                if let Some(full_ch) = full_char_res {
                    if let Some(gl) = full_ch.get("globalLore").filter(|v| v.is_array()) {
                        if let Some(ch_mut) = char_obj.as_mut().and_then(Value::as_object_mut) {
                            ch_mut.insert("globalLore".into(), gl.clone());
                        }
                    }
                }
            }

            let asset_paths_by_name = build_asset_path_index(char_obj.as_ref(), &mods);
            let next_cache = DisplayCtxCache {
                key: cache_key.clone(),
                at: now,
                char_obj,
                modules: mods,
                global_chat_variables,
                global_display_scripts,
                asset_paths_by_name,
                has_lua_edit_display,
            };
            *self.display_cache.lock().await = Some(next_cache.clone());
            cached = Some(next_cache);
        }

        let mut cached = cached?;
        if !cached.has_lua_edit_display {
            return None;
        }
        let entries = collect_trigger_lua_entries(cached.char_obj.as_ref(), &cached.modules);
        if entries.is_empty() {
            return None;
        }

        let mut fresh_chat = bundled_chat;
        if fresh_chat.is_none() {
            if let Ok(ch) = self
                .host
                .rpc_invoke("db.getChat", vec![json!(c_idx), json!(ch_idx)], 8_000)
                .await
            {
                if ch.is_object() {
                    fresh_chat = Some(ch);
                }
            }
        }
        if fresh_chat.is_none() && ch_idx >= 0 {
            if let Some(chats) = cached
                .char_obj
                .as_ref()
                .and_then(|c| c.get("chats"))
                .and_then(Value::as_array)
            {
                fresh_chat = chats.get(ch_idx as usize).cloned();
            }
        }

        let mut chat_clone = match fresh_chat {
            Some(c) if c.is_object() => c,
            _ => json!({ "message": [], "scriptstate": {} }),
        };
        if !chat_clone.get("scriptstate").is_some_and(Value::is_object) {
            if let Some(obj) = chat_clone.as_object_mut() {
                obj.insert("scriptstate".into(), Value::Object(Map::new()));
            }
        }
        let has_msgs = chat_clone
            .get("message")
            .and_then(Value::as_array)
            .is_some_and(|a| !a.is_empty());
        if !has_msgs {
            let max_idx_plus_one = msg_list
                .iter()
                .filter_map(|m| m.get("index").and_then(Value::as_i64))
                .filter(|&i| i >= 0)
                .map(|i| (i + 1) as usize)
                .max()
                .unwrap_or(0);
            let total_msgs = base_snap
                .get("totalMessages")
                .and_then(Value::as_u64)
                .unwrap_or(0) as usize;
            let synth_len = total_msgs.max(max_idx_plus_one);
            let mut synth = vec![json!({ "role": "char", "data": "", "chatId": "" }); synth_len];
            for m in msg_list {
                if let Some(idx) = m.get("index").and_then(Value::as_i64).filter(|&i| i >= 0) {
                    let u = idx as usize;
                    if u < synth.len() {
                        let role = if m.get("role").and_then(Value::as_str) == Some("user") {
                            "user"
                        } else {
                            "char"
                        };
                        let data = m
                            .get("raw")
                            .or_else(|| m.get("text"))
                            .or_else(|| m.get("html"))
                            .and_then(Value::as_str)
                            .unwrap_or("");
                        let chat_id = m.get("chatId").and_then(Value::as_str).unwrap_or("");
                        synth[u] = json!({ "role": role, "data": data, "chatId": chat_id });
                    }
                }
            }
            if let Some(obj) = chat_clone.as_object_mut() {
                obj.insert("message".into(), Value::Array(synth));
            }
        }
        if let Some(chat_vars) = base_snap.get("chatVariables").and_then(Value::as_object) {
            if let Some(ss) = chat_clone
                .get_mut("scriptstate")
                .and_then(Value::as_object_mut)
            {
                for (k, v) in chat_vars {
                    if v.is_null() {
                        continue;
                    }
                    let key = if k.starts_with('$') {
                        k.clone()
                    } else {
                        format!("${k}")
                    };
                    if !ss.contains_key(&key) {
                        ss.insert(key, Value::String(value_to_string(v)));
                    }
                }
            }
        }

        // Metadata fetching awaited RPCs: bail if a turn became active meanwhile.
        if self.is_active() || self.turns_starting.load(Ordering::SeqCst) > 0 {
            return None;
        }

        let prev_ctx = {
            let guard = self.active_ctx.lock().expect("active_ctx lock");
            guard.clone()
        };
        let _restore_guard = TurnCtxRestoreGuard {
            target: self.active_ctx.clone(),
            prev: Some(prev_ctx),
        };

        let persona_name = persona_name_opt
            .filter(|s| !s.is_empty())
            .or_else(|| {
                base_snap
                    .get("charContext")
                    .and_then(|c| c.get("personaName"))
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
            })
            .or_else(|| base_snap.get("personaName").and_then(Value::as_str))
            .unwrap_or("User")
            .to_string();
        let persona_prompt = base_snap
            .get("charContext")
            .and_then(|c| c.get("personaPrompt"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();

        self.build_turn_context(
            TurnPrepOptions {
                char_index: c_idx,
                chat_index: ch_idx,
                char_obj: cached.char_obj.clone(),
                chat_obj: Some(chat_clone.clone()),
                modules_override: Some(cached.modules.clone()),
                global_vars_override: Some(cached.global_chat_variables.clone()),
                persona_name,
                persona_prompt,
            },
            false,
        )
        .await;

        let mut any_handler = false;
        for entry in &entries {
            if !entry.code.to_ascii_lowercase().contains("listenedit") {
                continue;
            }
            if let Ok(holder_arc) = self.create_or_get_engine(entry).await {
                let holder = holder_arc.lock().await;
                if has_edit_handler(&holder.lua, "editDisplay")
                    .await
                    .unwrap_or(false)
                {
                    any_handler = true;
                    break;
                }
            }
        }
        if !any_handler {
            cached.has_lua_edit_display = false;
            *self.display_cache.lock().await = Some(cached);
            return None;
        }

        let mut display_scripts = cached.global_display_scripts.clone();
        {
            let ctx = self.active_ctx.lock().expect("active_ctx lock");
            display_scripts.extend(Self::get_all_merged_scripts_from(&ctx));
        }
        let last_msg_id = chat_clone
            .get("message")
            .and_then(Value::as_array)
            .map(|a| (a.len() as isize - 1).max(0))
            .unwrap_or(0);

        let mut html_by_index: HashMap<i64, String> = HashMap::new();
        for m in msg_list {
            if !m.is_object() {
                continue;
            }
            let raw_opt = m.get("raw").and_then(Value::as_str);
            let raw = raw_opt.unwrap_or("");
            let source = if !raw.is_empty() {
                raw.to_string()
            } else {
                m.get("html")
                    .and_then(Value::as_str)
                    .or_else(|| m.get("text").and_then(Value::as_str))
                    .unwrap_or("")
                    .to_string()
            };
            if source.is_empty() {
                continue;
            }
            let msg_index = m.get("index").and_then(Value::as_i64).unwrap_or(0);
            let role = m.get("role").and_then(Value::as_str).unwrap_or("char");
            let chat_id = m.get("chatId").and_then(Value::as_str).unwrap_or("");
            let transformed_val = self
                .run_edit_phase(
                    "editDisplay",
                    Value::String(source.clone()),
                    json!({ "index": msg_index, "role": role, "chatId": chat_id }),
                    true,
                )
                .await;
            let Some(transformed) = transformed_val.as_str() else {
                continue;
            };
            if transformed == source {
                continue;
            }
            let mut final_html = if raw_opt.is_some_and(|s| !s.is_empty()) {
                let after_regex =
                    run_regex_scripts("editdisplay", transformed, &display_scripts, |t| {
                        let mut ctx = self.active_ctx.lock().expect("active_ctx lock");
                        run_cbs_on_ctx(&mut ctx, t, Some(msg_index as isize), Some(last_msg_id))
                    });
                if after_regex.contains("{{") && after_regex.contains("}}") {
                    let mut ctx = self.active_ctx.lock().expect("active_ctx lock");
                    run_cbs_on_ctx(
                        &mut ctx,
                        &after_regex,
                        Some(msg_index as isize),
                        Some(last_msg_id),
                    )
                } else {
                    after_regex
                }
            } else {
                transformed.to_string()
            };
            {
                let ctx = self.active_ctx.lock().expect("active_ctx lock");
                final_html = apply_leave_preset_display_compat(&final_html, &ctx.global_vars);
            }
            let existing_html = m.get("html").and_then(Value::as_str).unwrap_or("");
            if final_html != existing_html {
                html_by_index.insert(msg_index, final_html);
            }
        }

        if html_by_index.is_empty() {
            None
        } else {
            Some(DisplayLuaResult {
                html_by_index,
                asset_paths_by_name: cached.asset_paths_by_name,
            })
        }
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
mod tests {
    use super::*;
    use crate::types::{
        BoxFuture, ModuleImageRequest, ModuleLlmRequest, ModuleLlmResponse, ToggleContext,
        TriggerNotice,
    };

    struct MockHost {
        llm_calls: Mutex<Vec<ModuleLlmRequest>>,
        notices: Mutex<Vec<TriggerNotice>>,
        rpc_connected: Mutex<bool>,
        rpc_responses: Mutex<HashMap<String, Value>>,
    }

    impl MockHost {
        fn new() -> Self {
            Self {
                llm_calls: Mutex::new(Vec::new()),
                notices: Mutex::new(Vec::new()),
                rpc_connected: Mutex::new(false),
                rpc_responses: Mutex::new(HashMap::new()),
            }
        }
    }

    impl ModuleHost for MockHost {
        fn is_rpc_connected(&self) -> BoxFuture<'_, bool> {
            let v = *self.rpc_connected.lock().unwrap();
            Box::pin(async move { v })
        }

        fn rpc_invoke(
            &self,
            method: &str,
            _args: Vec<Value>,
            _timeout_ms: u64,
        ) -> BoxFuture<'_, Result<Value, String>> {
            let hit = self.rpc_responses.lock().unwrap().get(method).cloned();
            let method = method.to_string();
            Box::pin(async move { hit.ok_or_else(|| format!("no mock for {method}")) })
        }

        fn get_toggle_context(&self) -> BoxFuture<'_, ToggleContext> {
            Box::pin(async {
                ToggleContext {
                    preset_toggle_syntax: "test_flag=Test\n".to_string(),
                    global_toggle_values: HashMap::from([(
                        "toggle_foo".to_string(),
                        "bar".to_string(),
                    )]),
                    ..Default::default()
                }
            })
        }

        fn get_remote_toggle_values(&self) -> BoxFuture<'_, HashMap<String, String>> {
            Box::pin(async { HashMap::new() })
        }

        fn run_llm(
            &self,
            req: ModuleLlmRequest,
            _source_label: &str,
        ) -> BoxFuture<'_, ModuleLlmResponse> {
            self.llm_calls.lock().unwrap().push(req);
            Box::pin(async {
                ModuleLlmResponse {
                    ok: true,
                    result: "lua-llm-ok".to_string(),
                }
            })
        }

        fn generate_image(
            &self,
            _req: ModuleImageRequest,
        ) -> BoxFuture<'_, Result<String, String>> {
            Box::pin(async { Ok("{{inlay::img1}}".to_string()) })
        }

        fn on_trigger_notice(&self, notice: TriggerNotice) -> BoxFuture<'_, ()> {
            self.notices.lock().unwrap().push(notice);
            Box::pin(async {})
        }

        fn begin_activity(
            &self,
            _kind: &str,
            _name: &str,
            _phase: &str,
        ) -> BoxFuture<'_, Option<String>> {
            Box::pin(async { Some("act-1".to_string()) })
        }

        fn end_activity(&self, _id: Option<String>) -> BoxFuture<'_, ()> {
            Box::pin(async {})
        }
    }

    fn make_module(code: &str, low_level: bool) -> Value {
        json!({
            "id": "mod-1",
            "name": "TestMod",
            "lowLevelAccess": low_level,
            "regex": [
                {
                    "type": "editoutput",
                    "in": "BAD",
                    "out": "GOOD",
                    "ableFlag": true,
                    "flag": "g"
                }
            ],
            "trigger": [
                {
                    "effect": [
                        { "type": "triggerlua", "code": code }
                    ]
                }
            ]
        })
    }

    #[tokio::test]
    async fn lua_triggers_state_chat_and_low_level_llm() {
        let host = Arc::new(MockHost::new());
        let adapter = ModuleAdapter::new(host.clone());
        let code = r#"
onInput = async(function(id)
    local cur = getState(id, "count") or 0
    setState(id, "count", cur + 1)
    setChatVar(id, "gv", getGlobalVar(id, "foo"))
    local tok = getTokens(id, "hello world"):await()
    setChatVar(id, "toks", tostring(tok))
    setChatVar(id, "hashed", hash(id, "abc"))
end)

onOutput = async(function(id)
    local r = LLM(id, { { role = "user", content = "summarize" } }):await()
    if r.success then
        local idx = getChatLength(id) - 1
        setChat(id, idx, getChatData(id, idx) .. " | " .. r.result)
    end
end)

function stopNow(id)
    stopChat(id)
end
"#;
        let mod1 = make_module(code, true);
        let char_obj = json!({ "name": "Alice", "desc": "Knight", "firstMessage": "Hi" });
        let chat_obj = json!({
            "message": [
                { "role": "user", "data": "ping" },
                { "role": "char", "data": "pong" }
            ],
            "scriptstate": {}
        });

        adapter
            .prepare_turn(TurnPrepOptions {
                char_index: 0,
                chat_index: 0,
                char_obj: Some(char_obj),
                chat_obj: Some(chat_obj),
                modules_override: Some(vec![mod1]),
                persona_name: "Bob".into(),
                ..Default::default()
            })
            .await;

        let in_res = adapter.run_trigger_mode("input", "", None).await;
        assert!(in_res.handled);
        assert!(!in_res.stop_sending);

        let out_res = adapter.run_trigger_mode("output", "", None).await;
        assert!(out_res.handled);
        assert_eq!(host.llm_calls.lock().unwrap().len(), 1);

        let (_, final_chat) = adapter.get_turn_objects();
        let final_chat = final_chat.unwrap();
        assert_eq!(final_chat["scriptstate"]["$__count"], "1");
        assert_eq!(final_chat["scriptstate"]["$gv"], "bar");
        assert_eq!(final_chat["scriptstate"]["$toks"], "3");
        assert_eq!(
            final_chat["scriptstate"]["$hashed"],
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(final_chat["message"][1]["data"], "pong | lua-llm-ok");

        adapter.end_turn().await;
    }

    #[tokio::test]
    async fn lua_listen_edit_denies_low_level_and_edits_request_and_output() {
        let host = Arc::new(MockHost::new());
        let adapter = ModuleAdapter::new(host.clone());
        let code = r#"
listenEdit("editRequest", async(function(id, msgs)
    local r = LLM(id, { { role = "user", content = "nope" } }):await()
    table.insert(msgs, { role = "system", content = r.result })
    return msgs
end))

listenEdit("editOutput", function(id, text)
    return text .. " [edited]"
end)
"#;
        let mod1 = make_module(code, true);
        adapter
            .prepare_turn(TurnPrepOptions {
                char_index: 0,
                chat_index: 0,
                char_obj: Some(json!({ "name": "A" })),
                chat_obj: Some(json!({ "message": [], "scriptstate": {} })),
                modules_override: Some(vec![mod1]),
                ..Default::default()
            })
            .await;

        let edited_req = adapter
            .run_edit_phase(
                "editRequest",
                json!([{ "role": "user", "content": "hi" }]),
                json!({}),
                false,
            )
            .await;
        let arr = edited_req.as_array().unwrap();
        assert_eq!(arr.len(), 2);
        assert_eq!(arr[1]["content"], "Low level access is required");
        assert_eq!(host.llm_calls.lock().unwrap().len(), 0);

        let edited_out = adapter
            .run_edit_phase("editOutput", json!("this is BAD"), json!({}), false)
            .await;
        assert_eq!(edited_out, json!("this is GOOD [edited]"));

        adapter.end_turn().await;
    }

    #[tokio::test]
    async fn manual_trigger_layer1_and_layer2_pause_resume() {
        let host = Arc::new(MockHost::new());
        let adapter = ModuleAdapter::new(host.clone());

        let layer1_char = json!({
            "name": "Char",
            "triggerscript": [
                {
                    "type": "manual",
                    "comment": "menu_inc",
                    "effect": [
                        { "type": "setvar", "var": "gold", "operator": "+=", "value": "5" }
                    ]
                }
            ]
        });
        let chat = json!({ "scriptstate": { "$gold": "10" }, "message": [] });
        let r1 = adapter
            .run_manual_trigger(ManualTriggerOptions {
                char_index: 0,
                chat_index: 0,
                char_obj: Some(layer1_char),
                chat_obj: Some(chat),
                modules_override: Some(vec![]),
                trigger_name: "menu_inc".into(),
                ..Default::default()
            })
            .await;
        assert!(r1.handled);
        assert!(r1.pause.is_none());
        assert_eq!(r1.chat_obj.unwrap()["scriptstate"]["$gold"], "15");

        let code = r#"
askWizard = async(function(id)
    local name = alertInput(id, "Enter name"):await()
    local pick = alertSelect(id, { "Sword", "Staff" }, "Choose weapon"):await()
    setChatVar(id, "wiz", name .. ":" .. pick)
end)
"#;
        let mod_p = make_module(code, false);
        let r2 = adapter
            .run_manual_trigger(ManualTriggerOptions {
                char_index: 0,
                chat_index: 0,
                char_obj: Some(json!({ "name": "C" })),
                chat_obj: Some(json!({ "scriptstate": {}, "message": [] })),
                modules_override: Some(vec![mod_p.clone()]),
                trigger_name: "askWizard".into(),
                prompt_answers: vec![],
                ..Default::default()
            })
            .await;
        assert!(r2.handled);
        let pause1 = r2.pause.unwrap();
        assert_eq!(pause1.kind, "prompt_input");
        assert_eq!(pause1.message, "Enter name");

        let r3 = adapter
            .run_manual_trigger(ManualTriggerOptions {
                char_index: 0,
                chat_index: 0,
                char_obj: Some(json!({ "name": "C" })),
                chat_obj: Some(json!({ "scriptstate": {}, "message": [] })),
                modules_override: Some(vec![mod_p.clone()]),
                trigger_name: "askWizard".into(),
                prompt_answers: vec!["Merlin".into()],
                ..Default::default()
            })
            .await;
        let pause2 = r3.pause.unwrap();
        assert_eq!(pause2.kind, "prompt_select");
        assert_eq!(pause2.options, vec!["Sword", "Staff"]);

        let r4 = adapter
            .run_manual_trigger(ManualTriggerOptions {
                char_index: 0,
                chat_index: 0,
                char_obj: Some(json!({ "name": "C" })),
                chat_obj: Some(json!({ "scriptstate": {}, "message": [] })),
                modules_override: Some(vec![mod_p]),
                trigger_name: "askWizard".into(),
                prompt_answers: vec!["Merlin".into(), "1".into()],
                ..Default::default()
            })
            .await;
        assert!(r4.handled);
        assert!(r4.pause.is_none());
        assert_eq!(r4.chat_obj.unwrap()["scriptstate"]["$wiz"], "Merlin:1");
    }

    #[tokio::test]
    async fn interaction_button_and_form_triggers() {
        let host = Arc::new(MockHost::new());
        let adapter = ModuleAdapter::new(host);
        let code = r#"
function onButtonClick(id, code)
    setChatVar(id, "clicked", code)
    return true
end
function onFormSubmit(id, key, payloadJson)
    local p = json.decode(payloadJson)
    setChatVar(id, "submitted", key .. "=" .. tostring(p.data.hp or ""))
end
"#;
        let mod_i = make_module(code, false);
        let btn = adapter
            .run_interaction(InteractionOptions {
                char_index: 0,
                chat_index: 0,
                char_obj: Some(json!({ "name": "C" })),
                chat_obj: Some(json!({ "scriptstate": {}, "message": [] })),
                modules_override: Some(vec![mod_i.clone()]),
                kind: "button".into(),
                code: "attack_1".into(),
                ..Default::default()
            })
            .await;
        assert!(btn.handled);
        assert_eq!(btn.chat_obj.unwrap()["scriptstate"]["$clicked"], "attack_1");

        let form = adapter
            .run_interaction(InteractionOptions {
                char_index: 0,
                chat_index: 0,
                char_obj: Some(json!({ "name": "C" })),
                chat_obj: Some(json!({ "scriptstate": {}, "message": [] })),
                modules_override: Some(vec![mod_i]),
                kind: "form".into(),
                key: "stats".into(),
                form_values: json!({ "hp": "100" }),
                ..Default::default()
            })
            .await;
        assert!(form.handled);
        assert_eq!(
            form.chat_obj.unwrap()["scriptstate"]["$submitted"],
            "stats=100"
        );
    }

    #[tokio::test]
    async fn lua_json_null_is_nil_plain_llm_and_empty_set_full_chat_works() {
        let host = Arc::new(MockHost::new());
        let adapter = ModuleAdapter::new(host.clone());
        let code = r#"
function runCheck(id)
    local decoded = json.decode('{"present":true,"absent":null}')
    local absentTruthy = decoded.absent and "yes" or "no"
    setChatVar(id, "absent_truthy", absentTruthy)

    local r = LLM(id, "plain prompt string"):await()
    setChatVar(id, "plain_res", tostring(r.result or ""))

    setFullChat(id, {})
    return true
end
"#;
        let mod_chk = make_module(code, true);
        let res = adapter
            .run_manual_trigger(ManualTriggerOptions {
                char_index: 0,
                chat_index: 0,
                char_obj: Some(json!({ "name": "C" })),
                chat_obj: Some(json!({
                    "scriptstate": {},
                    "message": [
                        { "role": "user", "data": "old user" },
                        { "role": "char", "data": "old char" }
                    ]
                })),
                modules_override: Some(vec![mod_chk]),
                trigger_name: "runCheck".into(),
                ..Default::default()
            })
            .await;
        assert!(res.handled);
        let final_chat = res.chat_obj.unwrap();
        assert_eq!(final_chat["scriptstate"]["$absent_truthy"], "no");
        assert_eq!(final_chat["scriptstate"]["$plain_res"], "lua-llm-ok");
        assert_eq!(final_chat["message"], json!([]));

        let llm_calls = host.llm_calls.lock().unwrap();
        assert_eq!(llm_calls.len(), 1);
        assert_eq!(
            llm_calls[0].messages,
            vec![json!({ "role": "user", "content": "plain prompt string" })]
        );
    }
}
