// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! Display-phase Lua execution for chat snapshots.

#[allow(unused_imports)]
use super::*;

impl ModuleAdapter {
    pub async fn run_display_lua_for_snapshot(
        &self,
        base_snap: &Value,
        messages: Option<&[Value]>,
        persona_name_opt: Option<&str>,
        toggle_overrides: Option<&HashMap<String, String>>,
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
                    RPC_DB_TIMEOUT_MS,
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
                        RPC_DB_TIMEOUT_MS
                    ),
                    async {
                        if let Ok(meta) = self
                            .host
                            .rpc_invoke(
                                "db.getCharacterDisplayMeta",
                                vec![json!(c_idx)],
                                RPC_DISPLAY_META_TIMEOUT_MS,
                            )
                            .await
                        {
                            if meta.is_object() {
                                return Ok(meta);
                            }
                        }
                        self.host
                            .rpc_invoke("db.getCharacter", vec![json!(c_idx)], RPC_DB_TIMEOUT_MS)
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
                                    RPC_DB_TIMEOUT_MS,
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
                                .rpc_invoke(
                                    "db.getCharacter",
                                    vec![json!(c_idx)],
                                    RPC_DB_TIMEOUT_MS,
                                )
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
                .rpc_invoke(
                    "db.getChat",
                    vec![json!(c_idx), json!(ch_idx)],
                    RPC_CHAT_TIMEOUT_MS,
                )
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
            let (shielded_source, shielded_blocks) = shield_thought_blocks(&source);
            let transformed_val = self
                .run_edit_phase(
                    "editDisplay",
                    Value::String(shielded_source.clone()),
                    json!({ "index": msg_index, "role": role, "chatId": chat_id }),
                    true,
                )
                .await;
            let Some(transformed) = transformed_val.as_str() else {
                continue;
            };
            if transformed == shielded_source {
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
            for (token, raw_block) in &shielded_blocks {
                final_html = final_html.replace(token, raw_block);
            }
            {
                let mut merged_vars = {
                    let ctx = self.active_ctx.lock().expect("active_ctx lock");
                    ctx.global_vars.clone()
                };
                if let Some(overrides) = toggle_overrides {
                    for (k, v) in overrides {
                        merged_vars.insert(k.clone(), v.clone());
                    }
                }
                final_html = apply_leave_preset_display_compat(&final_html, &merged_vars);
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
