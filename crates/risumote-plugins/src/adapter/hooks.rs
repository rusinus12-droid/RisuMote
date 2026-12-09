// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! Turn lifecycle and request/response/display hook pipelines.

#[allow(unused_imports)]
use super::*;

impl PluginAdapter {
    // ---- Turn Context & Direct Hook Pipeline ----
    pub async fn prepare_turn(&self, char_index: isize, chat_index: isize) {
        self.invalidate_read_cache().await;
        let run_seq = self
            .storage
            .lock()
            .map(|mut st| {
                st.runtime_turn_run_seq += 1;
                st.runtime_turn_run_seq
            })
            .unwrap_or(1);

        let (mut char_obj, mut chat_obj) = if self.host.is_rpc_connected().await {
            let (co_res, cho_res) = tokio::join!(
                self.host
                    .rpc_invoke("db.getCharacter", vec![json!(char_index)], 15_000),
                self.host.rpc_invoke(
                    "db.getChat",
                    vec![json!(char_index), json!(chat_index)],
                    15_000
                ),
            );
            let fallback = self.get_or_seed_fallback_char(char_index).await;
            let co = co_res.ok().filter(Value::is_object).or(fallback);
            let cho = cho_res.ok().filter(Value::is_object).or_else(|| {
                co.as_ref()
                    .and_then(|c| c.get("chats"))
                    .and_then(Value::as_array)
                    .and_then(|a| a.get(chat_index.max(0) as usize))
                    .cloned()
            });
            (co, cho)
        } else {
            let co = self.get_or_seed_fallback_char(char_index).await;
            let cho = co
                .as_ref()
                .and_then(|c| c.get("chats"))
                .and_then(Value::as_array)
                .and_then(|a| a.get(chat_index.max(0) as usize))
                .cloned();
            (co, cho)
        };

        if let Some(ref mut ch) = chat_obj {
            Self::ensure_stable_ids(char_obj.as_ref(), char_index, ch, chat_index);
        }
        if let (Some(ref mut c), Some(ref ch)) = (&mut char_obj, &chat_obj) {
            if !c.get("chats").is_some_and(Value::is_array) {
                if let Some(co) = c.as_object_mut() {
                    co.insert("chats".into(), Value::Array(Vec::new()));
                }
            }
            if let Some(chats) = c.get_mut("chats").and_then(Value::as_array_mut) {
                let idx = chat_index.max(0) as usize;
                while chats.len() <= idx {
                    chats.push(Value::Null);
                }
                chats[idx] = ch.clone();
            }
        }

        let mut reg = self.registry.write().await;
        reg.turn_cache = PluginTurnContext {
            active: true,
            deferred_end: false,
            turn_run_id: run_seq,
            char_index,
            chat_index,
            char_obj,
            chat_obj,
            staged_user_idx: -1,
            staged_user_chat_id: String::new(),
            plugin_store_cache: HashMap::new(),
        };
    }

    pub async fn end_turn(&self, force: bool) {
        let mut reg = self.registry.write().await;
        if !force && reg.pending_chat_outputs > 0 && reg.turn_cache.active {
            reg.turn_cache.deferred_end = true;
            return;
        }
        reg.turn_cache.active = false;
        reg.turn_cache.deferred_end = false;
        reg.turn_cache.staged_user_idx = -1;
        reg.turn_cache.staged_user_chat_id.clear();
        reg.turn_cache.plugin_store_cache.clear();
    }

    pub async fn get_turn_context(&self) -> PluginTurnContext {
        self.registry.read().await.turn_cache.clone()
    }

    pub async fn set_turn_objects(&self, char_obj: Option<Value>, chat_obj: Option<Value>) {
        let mut reg = self.registry.write().await;
        if !reg.turn_cache.active {
            return;
        }
        if let Some(co) = char_obj {
            reg.turn_cache.char_obj = Some(co);
        }
        if let Some(cho) = chat_obj {
            reg.turn_cache.chat_obj = Some(cho);
        }
        let chi = reg.turn_cache.chat_index.max(0) as usize;
        if let (Some(ch), Some(ref mut c)) = (
            reg.turn_cache.chat_obj.clone(),
            &mut reg.turn_cache.char_obj,
        ) {
            if let Some(chats) = c.get_mut("chats").and_then(Value::as_array_mut) {
                while chats.len() <= chi {
                    chats.push(Value::Null);
                }
                chats[chi] = ch;
            }
        }
    }

    pub async fn stage_user_turn_message(&self, user_text: &str) -> isize {
        if user_text.is_empty() {
            return -1;
        }
        let mut reg = self.registry.write().await;
        if !reg.turn_cache.active {
            return -1;
        }
        let Some(ref mut chat_obj) = reg.turn_cache.chat_obj else {
            return -1;
        };
        let Some(co) = chat_obj.as_object_mut() else {
            return -1;
        };
        if !co.get("message").is_some_and(Value::is_array) {
            co.insert("message".into(), Value::Array(Vec::new()));
        }
        let chat_id = new_uuid_v4();
        let idx = if let Some(msgs) = co.get_mut("message").and_then(Value::as_array_mut) {
            msgs.push(json!({
                "role": "user",
                "data": user_text,
                "chatId": chat_id,
                "time": now_ms(),
            }));
            (msgs.len() as isize) - 1
        } else {
            -1
        };
        reg.turn_cache.staged_user_idx = idx;
        reg.turn_cache.staged_user_chat_id = chat_id;
        let chi = reg.turn_cache.chat_index.max(0) as usize;
        let updated_chat = reg.turn_cache.chat_obj.clone();
        if let (Some(uc), Some(ref mut c)) = (updated_chat, &mut reg.turn_cache.char_obj) {
            if let Some(chats) = c.get_mut("chats").and_then(Value::as_array_mut) {
                while chats.len() <= chi {
                    chats.push(Value::Null);
                }
                chats[chi] = uc;
            }
        }
        idx
    }

    pub async fn unstage_user_turn_message(&self) {
        let mut reg = self.registry.write().await;
        let staged = reg.turn_cache.staged_user_idx;
        if !reg.turn_cache.active || staged < 0 {
            return;
        }
        if let Some(msgs) = reg
            .turn_cache
            .chat_obj
            .as_mut()
            .and_then(|c| c.get_mut("message"))
            .and_then(Value::as_array_mut)
        {
            if (staged as usize) < msgs.len() {
                msgs.remove(staged as usize);
            }
        }
        reg.turn_cache.staged_user_idx = -1;
        reg.turn_cache.staged_user_chat_id.clear();
    }

    pub(crate) async fn collect_vms_with_hook<F>(
        &self,
        pred: F,
    ) -> Vec<(String, String, Arc<PluginVmHandle>)>
    where
        F: Fn(&ActivePluginMeta) -> bool,
    {
        let reg = self.registry.read().await;
        reg.active_order
            .iter()
            .filter_map(|name| {
                let inst = reg.active_hosts.get(name)?;
                let ok = inst.meta.read().map(|m| pred(&m)).unwrap_or(false);
                if ok {
                    Some((
                        name.clone(),
                        inst.entry.display_name.clone(),
                        inst.vm.clone(),
                    ))
                } else {
                    None
                }
            })
            .collect()
    }

    pub async fn run_edit_input(&self, user_text: &str) -> String {
        let targets = self
            .collect_vms_with_hook(|m| m.hooks.script_handlers.iter().any(|h| h == "input"))
            .await;
        let mut out = user_text.to_string();
        for (name, _disp, vm) in targets {
            match vm
                .call_js("runEditInput", json!({ "text": out }), HOOK_TIMEOUT_MS)
                .await
            {
                Ok(v) => {
                    if let Some(s) = v.as_str() {
                        out = s.to_string();
                    }
                }
                Err(e) => {
                    tracing::warn!(plugin = %name, error = %e, "editinput error");
                }
            }
        }
        out
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn run_hook_step_with_activity<F, Fut>(
        &self,
        stage: &str,
        step: usize,
        total: usize,
        plugin_name: &str,
        display_name: &str,
        initial_task: &str,
        f: F,
    ) -> (Value, usize, usize, Vec<String>)
    where
        F: FnOnce() -> Fut,
        Fut: std::future::Future<Output = Value>,
    {
        let activity_id = self
            .host
            .begin_activity(json!({
                "kind": "plugin_hook",
                "stage": stage,
                "step": step,
                "total": total,
                "pluginName": plugin_name,
                "name": display_name,
                "phase": initial_task,
            }))
            .await;

        let frame_id = {
            let mut tr = self.tracker.lock().unwrap_or_else(|e| e.into_inner());
            tr.next_id += 1;
            let id = tr.next_id;
            tr.hook_frames.push((
                id,
                HookFrame {
                    stage: stage.to_string(),
                    plugin_name: plugin_name.to_string(),
                    explicit: false,
                    activity_id: activity_id.clone(),
                    logs: Vec::new(),
                    fetch_count: 0,
                    llm_count: 0,
                },
            ));
            id
        };

        let res = f().await;

        let (fetch_count, llm_count, logs) = {
            let mut tr = self.tracker.lock().unwrap_or_else(|e| e.into_inner());
            match tr.hook_frames.iter().position(|(id, _)| *id == frame_id) {
                Some(pos) => {
                    let (_, f) = tr.hook_frames.remove(pos);
                    (f.fetch_count, f.llm_count, f.logs)
                }
                None => (0, 0, Vec::new()),
            }
        };
        self.host.end_activity(activity_id).await;
        (res, fetch_count, llm_count, logs)
    }

    pub async fn run_before_request(&self, messages: Vec<Value>, mode: &str) -> Vec<Value> {
        let ep_targets = self
            .collect_vms_with_hook(|m| m.hooks.script_handlers.iter().any(|h| h == "process"))
            .await;
        let br_targets = self
            .collect_vms_with_hook(|m| m.hooks.replacers.iter().any(|r| r == "beforeRequest"))
            .await;
        let total = ep_targets.len() + br_targets.len();
        if total == 0 {
            return messages;
        }

        let mut msgs = messages;
        let (eff_run_id, turn_ci, turn_chi, chat_uuid, char_name, chat_name, turn_chat_obj) = {
            let reg = self.registry.read().await;
            let run_id = if reg.turn_cache.active && reg.turn_cache.turn_run_id > 0 {
                reg.turn_cache.turn_run_id
            } else {
                self.storage
                    .lock()
                    .map(|mut st| {
                        st.runtime_turn_run_seq += 1;
                        st.runtime_turn_run_seq
                    })
                    .unwrap_or(1)
            };
            (
                run_id,
                if reg.turn_cache.active {
                    reg.turn_cache.char_index
                } else {
                    reg.last_active_location.0
                },
                if reg.turn_cache.active {
                    reg.turn_cache.chat_index
                } else {
                    reg.last_active_location.1
                },
                reg.turn_cache
                    .chat_obj
                    .as_ref()
                    .and_then(|c| c.get("id"))
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
                reg.turn_cache
                    .char_obj
                    .as_ref()
                    .and_then(|c| c.get("name"))
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
                reg.turn_cache
                    .chat_obj
                    .as_ref()
                    .and_then(|c| c.get("name"))
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
                reg.turn_cache.chat_obj.clone(),
            )
        };

        struct BatchAcc {
            at: u64,
            duration_ms: u64,
            kind: String,
            mode: String,
            turn_run_id: u64,
            char_index: isize,
            chat_index: isize,
            chat_uuid: String,
            char_name: String,
            chat_name: String,
            user_preview: String,
            before_count: usize,
            after_count: usize,
            injected_blocks: Vec<Value>,
            total_injected_chars: usize,
            stripped_count: usize,
            total_removed_chars: usize,
            fetch_count: usize,
            llm_count: usize,
            step_logs: Vec<String>,
            error: String,
            had_before_request: bool,
            has_changed: bool,
        }

        let mut per_plugin_batch: HashMap<String, BatchAcc> = HashMap::new();
        let mut step_idx = 0usize;

        let all_steps: Vec<(String, String, String, Arc<PluginVmHandle>)> = ep_targets
            .into_iter()
            .map(|(n, d, v)| ("editprocess".to_string(), n, d, v))
            .chain(
                br_targets
                    .into_iter()
                    .map(|(n, d, v)| ("beforeRequest".to_string(), n, d, v)),
            )
            .collect();

        for (kind, p_name, disp_name, vm) in all_steps {
            step_idx += 1;
            let initial_task = if kind == "editprocess" {
                "요청 텍스트 전처리 중"
            } else {
                "프롬프트·컨텍스트 구성 중"
            };
            let before_snap = msgs.clone();
            let started_at = now_ms();
            let mut step_err = String::new();

            let (step_val, fetch_count, llm_count, step_logs) = self
                .run_hook_step_with_activity(
                    "beforeRequest",
                    step_idx,
                    total,
                    &p_name,
                    &disp_name,
                    initial_task,
                    || async {
                        if kind == "editprocess" {
                            let (ci, chi) = self.db_get_current_indices().await;
                            let (co, cho) = tokio::join!(
                                self.db_get_character_from_index(ci),
                                self.db_get_chat_from_index(ci, chi),
                            );
                            let snap = self.host.get_fallback_snapshot().await;
                            let persona_name = snap
                                .as_ref()
                                .and_then(|s| s.get("charContext"))
                                .and_then(|c| c.get("personaName"))
                                .and_then(Value::as_str)
                                .unwrap_or("User");
                            let c_name = co
                                .as_ref()
                                .and_then(|c| c.get("name"))
                                .and_then(Value::as_str)
                                .unwrap_or("Character");
                            let mut chat_vars = Map::new();
                            if let Some(ss) = cho
                                .as_ref()
                                .and_then(|c| c.get("scriptstate"))
                                .and_then(Value::as_object)
                            {
                                for (k, v) in ss {
                                    let clean = k.strip_prefix('$').unwrap_or(k);
                                    chat_vars.insert(
                                        clean.to_string(),
                                        Value::String(value_to_plain_str(v)),
                                    );
                                }
                            }
                            let chat_msgs = cho
                                .as_ref()
                                .and_then(|c| c.get("message"))
                                .and_then(Value::as_array)
                                .cloned()
                                .unwrap_or_default();
                            match vm
                                .call_js(
                                    "runEditProcess",
                                    json!({
                                        "messages": msgs,
                                        "chatMessages": chat_msgs,
                                        "chatVars": chat_vars,
                                        "charName": c_name,
                                        "personaName": persona_name,
                                    }),
                                    HOOK_TIMEOUT_MS,
                                )
                                .await
                            {
                                Ok(v) => json!({ "ok": true, "value": v }),
                                Err(e) => json!({ "ok": false, "error": e }),
                            }
                        } else {
                            match vm
                                .call_js(
                                    "runBeforeRequest",
                                    json!({ "messages": msgs, "mode": mode }),
                                    HOOK_TIMEOUT_MS,
                                )
                                .await
                            {
                                Ok(v) => json!({ "ok": true, "value": v }),
                                Err(e) => json!({ "ok": false, "error": e }),
                            }
                        }
                    },
                )
                .await;

            if step_val.get("ok").and_then(Value::as_bool) == Some(true) {
                let inner = step_val.get("value").cloned().unwrap_or(Value::Null);
                if kind == "editprocess" {
                    if let Some(arr) = inner.get("messages").and_then(Value::as_array) {
                        msgs = arr.clone();
                    }
                } else if let Some(arr) = inner.as_array() {
                    msgs = arr.clone();
                } else if let Some(arr) = inner.get("content").and_then(Value::as_array) {
                    msgs = arr.clone();
                }
            } else {
                step_err = step_val
                    .get("error")
                    .and_then(Value::as_str)
                    .unwrap_or("Hook failed")
                    .to_string();
                tracing::warn!(plugin = %p_name, kind = %kind, error = %step_err, "beforeRequest step error");
            }

            let diff = diff_plugin_prompt_injection(&before_snap, &msgs);
            let now = now_ms();
            let duration_ms = now.saturating_sub(started_at);

            let entry = per_plugin_batch.entry(p_name).or_insert_with(|| BatchAcc {
                at: now,
                duration_ms: 0,
                kind: kind.clone(),
                mode: mode.to_string(),
                turn_run_id: eff_run_id,
                char_index: turn_ci,
                chat_index: turn_chi,
                chat_uuid: chat_uuid.clone(),
                char_name: char_name.clone(),
                chat_name: chat_name.clone(),
                user_preview: resolve_last_user_preview(&before_snap, turn_chat_obj.as_ref()),
                before_count: diff.before_count,
                after_count: diff.after_count,
                injected_blocks: Vec::new(),
                total_injected_chars: 0,
                stripped_count: 0,
                total_removed_chars: 0,
                fetch_count: 0,
                llm_count: 0,
                step_logs: Vec::new(),
                error: String::new(),
                had_before_request: false,
                has_changed: false,
            });
            entry.at = now;
            entry.duration_ms += duration_ms;
            entry.after_count = diff.after_count;
            if kind == "beforeRequest" {
                entry.had_before_request = true;
                entry.kind = "beforeRequest".to_string();
            }
            if diff.changed {
                entry.has_changed = true;
            }
            for blk in diff.injected_blocks {
                if entry.injected_blocks.len() >= 32 {
                    break;
                }
                if let Ok(bv) = serde_json::to_value(blk) {
                    entry.injected_blocks.push(bv);
                }
            }
            entry.total_injected_chars = entry
                .injected_blocks
                .iter()
                .map(|b| b.get("addedChars").and_then(Value::as_u64).unwrap_or(0) as usize)
                .sum();
            entry.stripped_count += diff.stripped_count;
            entry.total_removed_chars += diff.total_removed_chars;
            entry.fetch_count += fetch_count;
            entry.llm_count += llm_count;
            for lg in step_logs {
                if entry.step_logs.len() >= 20 {
                    break;
                }
                if entry.step_logs.last().map(String::as_str) != Some(lg.as_str()) {
                    entry.step_logs.push(lg);
                }
            }
            if !step_err.is_empty() {
                if !entry.error.is_empty() {
                    entry.error.push_str("; ");
                }
                entry.error.push_str(&step_err);
            }
        }

        let mut recorded_any = false;
        if let Ok(mut st) = self.storage.lock() {
            for (plugin_name, batch) in per_plugin_batch {
                if !batch.had_before_request && !batch.has_changed && batch.error.is_empty() {
                    continue;
                }
                let seq_id = if mode == "model" || batch.has_changed || !batch.error.is_empty() {
                    st.runtime_recall_seq += 1;
                    Some(st.runtime_recall_seq)
                } else {
                    None
                };
                let rec = st.ensure_ledger_mut(&plugin_name);
                rec.before_request_runs += 1;
                rec.last_before_request_at = batch.at;
                if let Some(id) = seq_id {
                    rec.history.push(json!({
                        "id": id,
                        "at": batch.at,
                        "durationMs": batch.duration_ms,
                        "kind": batch.kind,
                        "mode": batch.mode,
                        "turnRunId": batch.turn_run_id,
                        "charIndex": batch.char_index,
                        "chatIndex": batch.chat_index,
                        "chatUuid": batch.chat_uuid,
                        "charName": batch.char_name,
                        "chatName": batch.chat_name,
                        "userPreview": batch.user_preview,
                        "beforeCount": batch.before_count,
                        "afterCount": batch.after_count,
                        "injectedCount": batch.injected_blocks.len(),
                        "totalInjectedChars": batch.total_injected_chars,
                        "strippedCount": batch.stripped_count,
                        "totalRemovedChars": batch.total_removed_chars,
                        "injectedBlocks": batch.injected_blocks,
                        "fetchCount": batch.fetch_count,
                        "llmCount": batch.llm_count,
                        "stepLogs": batch.step_logs,
                        "error": batch.error,
                    }));
                    if rec.history.len() > 12 {
                        let start = rec.history.len() - 12;
                        rec.history.drain(..start);
                    }
                }
                st.ledger_dirty = true;
                recorded_any = true;
            }
        }
        if recorded_any {
            self.schedule_ledger_save();
        }
        msgs
    }

    pub async fn run_body_intercepters(&self, body_obj: Value, body_type: &str) -> Value {
        let targets = self.collect_vms_with_hook(|m| m.has_body_intercepter).await;
        if targets.is_empty() {
            return body_obj;
        }
        let total = targets.len();
        let (eff_run_id, turn_ci, turn_chi, chat_uuid, char_name, chat_name, turn_chat_obj) = {
            let reg = self.registry.read().await;
            (
                if reg.turn_cache.active {
                    reg.turn_cache.turn_run_id
                } else {
                    0
                },
                if reg.turn_cache.active {
                    reg.turn_cache.char_index
                } else {
                    reg.last_active_location.0
                },
                if reg.turn_cache.active {
                    reg.turn_cache.chat_index
                } else {
                    reg.last_active_location.1
                },
                reg.turn_cache
                    .chat_obj
                    .as_ref()
                    .and_then(|c| c.get("id"))
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
                reg.turn_cache
                    .char_obj
                    .as_ref()
                    .and_then(|c| c.get("name"))
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
                reg.turn_cache
                    .chat_obj
                    .as_ref()
                    .and_then(|c| c.get("name"))
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
                reg.turn_cache.chat_obj.clone(),
            )
        };

        let mut current = body_obj;
        for (idx, (p_name, disp_name, vm)) in targets.into_iter().enumerate() {
            let before_body_msgs =
                msg_values_from_simple(&extract_messages_from_request_body(&current, body_type));
            let started_at = now_ms();
            let (step_val, fetch_count, llm_count, step_logs) = self
                .run_hook_step_with_activity(
                    "bodyIntercepter",
                    idx + 1,
                    total,
                    &p_name,
                    &disp_name,
                    "요청 바디 인터셉트 중",
                    || async {
                        match vm
                            .call_js(
                                "runBodyIntercepter",
                                json!({ "body": current, "type": body_type }),
                                HOOK_TIMEOUT_MS,
                            )
                            .await
                        {
                            Ok(v) => json!({ "ok": true, "value": v }),
                            Err(e) => json!({ "ok": false, "error": e }),
                        }
                    },
                )
                .await;

            let mut step_err = String::new();
            if step_val.get("ok").and_then(Value::as_bool) == Some(true) {
                if let Some(next_b) = step_val.get("value").filter(|v| v.is_object()) {
                    current = next_b.clone();
                }
            } else {
                step_err = step_val
                    .get("error")
                    .and_then(Value::as_str)
                    .unwrap_or("bodyIntercepter failed")
                    .to_string();
                tracing::warn!(plugin = %p_name, error = %step_err, "bodyIntercepter error");
            }

            let after_body_msgs =
                msg_values_from_simple(&extract_messages_from_request_body(&current, body_type));
            let diff = diff_plugin_prompt_injection(&before_body_msgs, &after_body_msgs);
            let now = now_ms();
            let duration_ms = now.saturating_sub(started_at);

            if let Ok(mut st) = self.storage.lock() {
                let mut need_push_id = None;
                let has_activity = diff.changed
                    || !step_err.is_empty()
                    || fetch_count > 0
                    || llm_count > 0
                    || !step_logs.is_empty();
                let mut merged_into_prev = false;

                if has_activity {
                    if let Some(rec) = st.runtime_ledger.get_mut(&p_name) {
                        if let Some(prev) = rec.history.last_mut().and_then(Value::as_object_mut) {
                            let same_turn = eff_run_id > 0
                                && prev.get("turnRunId").and_then(Value::as_u64)
                                    == Some(eff_run_id)
                                && prev.get("chatUuid").and_then(Value::as_str).unwrap_or("")
                                    == chat_uuid;
                            if same_turn {
                                merged_into_prev = true;
                                prev.insert("at".into(), json!(now));
                                let prev_dur =
                                    prev.get("durationMs").and_then(Value::as_u64).unwrap_or(0);
                                prev.insert("durationMs".into(), json!(prev_dur + duration_ms));
                                if prev.get("kind").and_then(Value::as_str) == Some("beforeRequest")
                                {
                                    prev.insert(
                                        "kind".into(),
                                        Value::String("beforeRequest+bodyIntercepter".to_string()),
                                    );
                                }
                                let mut blks = prev
                                    .get("injectedBlocks")
                                    .and_then(Value::as_array)
                                    .cloned()
                                    .unwrap_or_default();
                                for b in &diff.injected_blocks {
                                    if blks.len() >= 32 {
                                        break;
                                    }
                                    if let Ok(bv) = serde_json::to_value(b) {
                                        blks.push(bv);
                                    }
                                }
                                let inj_chars: usize = blks
                                    .iter()
                                    .map(|b| {
                                        b.get("addedChars").and_then(Value::as_u64).unwrap_or(0)
                                            as usize
                                    })
                                    .sum();
                                prev.insert("injectedCount".into(), json!(blks.len()));
                                prev.insert("totalInjectedChars".into(), json!(inj_chars));
                                prev.insert("injectedBlocks".into(), Value::Array(blks));
                                let prev_str =
                                    prev.get("strippedCount")
                                        .and_then(Value::as_u64)
                                        .unwrap_or(0) as usize;
                                prev.insert(
                                    "strippedCount".into(),
                                    json!(prev_str + diff.stripped_count),
                                );
                                let prev_rem =
                                    prev.get("totalRemovedChars")
                                        .and_then(Value::as_u64)
                                        .unwrap_or(0) as usize;
                                prev.insert(
                                    "totalRemovedChars".into(),
                                    json!(prev_rem + diff.total_removed_chars),
                                );
                                let prev_fc =
                                    prev.get("fetchCount").and_then(Value::as_u64).unwrap_or(0)
                                        as usize;
                                prev.insert("fetchCount".into(), json!(prev_fc + fetch_count));
                                let prev_lc =
                                    prev.get("llmCount").and_then(Value::as_u64).unwrap_or(0)
                                        as usize;
                                prev.insert("llmCount".into(), json!(prev_lc + llm_count));
                                if !step_err.is_empty() {
                                    let pe =
                                        prev.get("error").and_then(Value::as_str).unwrap_or("");
                                    let next_e = if pe.is_empty() {
                                        step_err.clone()
                                    } else {
                                        format!("{pe}; {step_err}")
                                    };
                                    prev.insert("error".into(), Value::String(next_e));
                                }
                            }
                        }
                    }
                    if !merged_into_prev {
                        st.runtime_recall_seq += 1;
                        need_push_id = Some(st.runtime_recall_seq);
                    }
                }

                let rec = st.ensure_ledger_mut(&p_name);
                rec.body_intercepter_runs += 1;
                rec.last_body_intercepter_at = now;
                if let Some(id) = need_push_id {
                    rec.history.push(json!({
                        "id": id,
                        "at": now,
                        "durationMs": duration_ms,
                        "kind": "bodyIntercepter",
                        "mode": body_type,
                        "turnRunId": eff_run_id,
                        "charIndex": turn_ci,
                        "chatIndex": turn_chi,
                        "chatUuid": chat_uuid,
                        "charName": char_name,
                        "chatName": chat_name,
                        "userPreview": resolve_last_user_preview(&before_body_msgs, turn_chat_obj.as_ref()),
                        "beforeCount": diff.before_count,
                        "afterCount": diff.after_count,
                        "injectedCount": diff.injected_count,
                        "totalInjectedChars": diff.total_injected_chars,
                        "strippedCount": diff.stripped_count,
                        "totalRemovedChars": diff.total_removed_chars,
                        "injectedBlocks": diff.injected_blocks,
                        "fetchCount": fetch_count,
                        "llmCount": llm_count,
                        "stepLogs": step_logs,
                        "error": step_err,
                    }));
                    if rec.history.len() > 12 {
                        let start = rec.history.len() - 12;
                        rec.history.drain(..start);
                    }
                }
                st.ledger_dirty = true;
            }
            self.schedule_ledger_save();
        }
        current
    }

    pub async fn run_after_request(&self, text: &str, mode: &str) -> String {
        let ar_targets = self
            .collect_vms_with_hook(|m| m.hooks.replacers.iter().any(|r| r == "afterRequest"))
            .await;
        let eo_targets = self
            .collect_vms_with_hook(|m| m.hooks.script_handlers.iter().any(|h| h == "output"))
            .await;
        let total = ar_targets.len() + eo_targets.len();
        if total == 0 {
            return text.to_string();
        }

        let steps: Vec<(&str, String, String, Arc<PluginVmHandle>)> = ar_targets
            .into_iter()
            .map(|(n, d, v)| ("afterRequest", n, d, v))
            .chain(
                eo_targets
                    .into_iter()
                    .map(|(n, d, v)| ("editoutput", n, d, v)),
            )
            .collect();

        let mut out = text.to_string();
        for (idx, (kind, p_name, disp_name, vm)) in steps.into_iter().enumerate() {
            let initial_task = if kind == "editoutput" {
                "응답 출력 정규화 중"
            } else {
                "응답 후처리·기억/상태 갱신 중"
            };
            let before_out = out.clone();
            let started_at = now_ms();
            let (step_val, fetch_count, llm_count, step_logs) = self
                .run_hook_step_with_activity(
                    "afterRequest",
                    idx + 1,
                    total,
                    &p_name,
                    &disp_name,
                    initial_task,
                    || async {
                        let res = if kind == "afterRequest" {
                            vm.call_js(
                                "runAfterRequest",
                                json!({ "text": out, "mode": mode }),
                                HOOK_TIMEOUT_MS,
                            )
                            .await
                        } else {
                            vm.call_js("runEditOutput", json!({ "text": out }), HOOK_TIMEOUT_MS)
                                .await
                        };
                        match res {
                            Ok(v) => json!({ "ok": true, "value": v }),
                            Err(e) => json!({ "ok": false, "error": e }),
                        }
                    },
                )
                .await;

            let mut step_err = String::new();
            if step_val.get("ok").and_then(Value::as_bool) == Some(true) {
                if let Some(s) = step_val.get("value").and_then(Value::as_str) {
                    out = s.to_string();
                }
            } else {
                step_err = step_val
                    .get("error")
                    .and_then(Value::as_str)
                    .unwrap_or("Hook failed")
                    .to_string();
                tracing::warn!(plugin = %p_name, kind = %kind, error = %step_err, "afterRequest step error");
            }

            if kind == "afterRequest" || out != before_out || !step_err.is_empty() {
                if let Ok(mut st) = self.storage.lock() {
                    let now = now_ms();
                    let delta = out.chars().count() as isize - before_out.chars().count() as isize;
                    let rec = st.ensure_ledger_mut(&p_name);
                    rec.after_request_runs += 1;
                    rec.last_after_request_at = now;
                    rec.last_after_request = Some(json!({
                        "at": now,
                        "durationMs": now.saturating_sub(started_at),
                        "kind": kind,
                        "mode": mode,
                        "outputChanged": out != before_out,
                        "deltaChars": delta,
                        "fetchCount": fetch_count,
                        "llmCount": llm_count,
                        "stepLogs": step_logs,
                        "error": step_err,
                    }));
                    st.ledger_dirty = true;
                }
                self.schedule_ledger_save();
            }
        }
        out
    }

    pub async fn run_edit_display(&self, text: &str) -> String {
        let targets = self
            .collect_vms_with_hook(|m| m.hooks.script_handlers.iter().any(|h| h == "display"))
            .await;
        let mut out = text.to_string();
        for (name, _disp, vm) in targets {
            match vm
                .call_js("runEditDisplay", json!({ "text": out }), 10_000)
                .await
            {
                Ok(v) => {
                    if let Some(s) = v.as_str() {
                        out = s.to_string();
                    }
                }
                Err(e) => {
                    tracing::warn!(plugin = %name, error = %e, "editdisplay error");
                }
            }
        }
        out
    }

    /// Notifies chat-output listeners of a new reply. The turn waits for them at most 5s; slower
    /// ones (memory extraction, summaries) finish in the background with the turn's cached
    /// character and chat still in place.
    pub async fn dispatch_chat_output(
        &self,
        char_index: isize,
        chat_index: isize,
        message_index: isize,
    ) {
        let targets = self
            .collect_vms_with_hook(|m| m.hooks.chat_listeners.iter().any(|l| l == "output"))
            .await;
        let Some(this) = self.self_weak.read().ok().and_then(|w| w.upgrade()) else {
            return;
        };
        if targets.is_empty() {
            return;
        }
        let captured_run_id = {
            let mut reg = self.registry.write().await;
            reg.pending_chat_outputs += 1;
            if reg.turn_cache.active {
                reg.turn_cache.turn_run_id
            } else {
                0
            }
        };
        let work = self.tokio_handle.spawn(async move {
            this.run_chat_output_listeners(targets, char_index, chat_index, message_index)
                .await;
            let should_end_turn = {
                let mut reg = this.registry.write().await;
                reg.pending_chat_outputs = reg.pending_chat_outputs.saturating_sub(1);
                reg.pending_chat_outputs == 0
                    && reg.turn_cache.active
                    && reg.turn_cache.deferred_end
                    && reg.turn_cache.turn_run_id == captured_run_id
            };
            if should_end_turn {
                this.end_turn(true).await;
                this.invalidate_read_cache().await;
            }
        });
        let _ = tokio::time::timeout(Duration::from_millis(5000), work).await;
    }

    pub(crate) async fn run_chat_output_listeners(
        &self,
        targets: Vec<(String, String, Arc<PluginVmHandle>)>,
        char_index: isize,
        chat_index: isize,
        message_index: isize,
    ) {
        let char_snap = self
            .db_get_character_from_index(char_index)
            .await
            .unwrap_or(Value::Null);
        let chat_snap = self
            .db_get_chat_from_index(char_index, chat_index)
            .await
            .unwrap_or(Value::Null);
        let args = json!({
            "char": char_snap,
            "chat": chat_snap,
            "characterIndex": char_index,
            "chatIndex": chat_index,
            "messageIndex": message_index,
        });
        futures_util::future::join_all(targets.into_iter().map(|(p_name, _disp, vm)| {
            let args = args.clone();
            async move {
                let started_at = now_ms();
                let err_msg = vm
                    .call_js("runChatOutput", args, HOOK_TIMEOUT_MS)
                    .await
                    .err()
                    .unwrap_or_default();
                if !err_msg.is_empty() {
                    tracing::warn!(plugin = %p_name, error = %err_msg, "chatOutput listener error");
                }
                if let Ok(mut st) = self.storage.lock() {
                    let now = now_ms();
                    let rec = st.ensure_ledger_mut(&p_name);
                    rec.output_runs += 1;
                    rec.last_output_at = now;
                    rec.last_output = Some(json!({
                        "at": now,
                        "durationMs": now.saturating_sub(started_at),
                        "charIndex": char_index,
                        "chatIndex": chat_index,
                        "messageIndex": message_index,
                        "error": err_msg,
                    }));
                    st.ledger_dirty = true;
                }
                self.schedule_ledger_save();
            }
        }))
        .await;
    }
}
