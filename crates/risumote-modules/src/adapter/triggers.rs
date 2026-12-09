// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! Trigger modes, edit phases, manual triggers and interactions.

#[allow(unused_imports)]
use super::*;

impl ModuleAdapter {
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
}
