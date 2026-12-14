// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! Displayed snapshot rebuild and surface refresh scheduling.

#[allow(unused_imports)]
use super::*;

pub fn resolve_active_persona_name(base_snap: Option<&Value>, catalog: &Value) -> String {
    let from_ctx = base_snap
        .and_then(|s| s.get("charContext").and_then(|c| c.get("personaName")))
        .or_else(|| base_snap.and_then(|s| s.get("personaName")))
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("");
    let from_cat = catalog
        .get("selectedPersona")
        .and_then(Value::as_i64)
        .and_then(|sel_idx| {
            let personas = catalog.get("personas")?.as_array()?;
            let found = personas
                .iter()
                .find(|p| p.get("index").and_then(Value::as_i64) == Some(sel_idx))
                .or_else(|| {
                    if sel_idx >= 0 {
                        personas.get(sel_idx as usize)
                    } else {
                        None
                    }
                })?;
            found
                .get("name")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
        })
        .unwrap_or("");
    if !from_ctx.is_empty() && from_ctx != "User" {
        return from_ctx.to_string();
    }
    if !from_cat.is_empty() {
        return from_cat.to_string();
    }
    if !from_ctx.is_empty() {
        from_ctx.to_string()
    } else {
        "User".to_string()
    }
}

pub fn module_persona_from_snap(snap: &Value, state_snap: Option<&Value>) -> (String, String) {
    let ctx = snap
        .get("charContext")
        .or_else(|| state_snap.and_then(|s| s.get("charContext")));
    let name = ctx
        .and_then(|c| c.get("personaName"))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .unwrap_or("User")
        .to_string();
    let prompt = ctx
        .and_then(|c| c.get("personaPrompt"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    (name, prompt)
}

pub fn sync_snap_vars_from_chat_obj(snap: &mut Value, chat_obj: &Value) {
    let Some(ss) = chat_obj.get("scriptstate").and_then(Value::as_object) else {
        return;
    };
    let Some(snap_obj) = snap.as_object_mut() else {
        return;
    };
    if !snap_obj.get("chatVariables").is_some_and(Value::is_object) {
        snap_obj.insert("chatVariables".into(), Value::Object(Map::new()));
    }
    if let Some(vars) = snap_obj
        .get_mut("chatVariables")
        .and_then(Value::as_object_mut)
    {
        for (k, v) in ss {
            let clean = k.strip_prefix('$').unwrap_or(k);
            if clean.is_empty() {
                continue;
            }
            let s = match v {
                Value::Null => String::new(),
                Value::String(s) => s.clone(),
                Value::Bool(b) => b.to_string(),
                Value::Number(n) => n.to_string(),
                other => serde_json::to_string(other).unwrap_or_default(),
            };
            vars.insert(clean.to_string(), Value::String(s));
        }
    }
}

pub(crate) fn ensure_prepared_messages(base_snap: &Value) -> Vec<Value> {
    let raw_char_id = base_snap
        .get("charContext")
        .and_then(|c| c.get("charId"))
        .and_then(Value::as_str)
        .or_else(|| base_snap.get("charName").and_then(Value::as_str))
        .map(str::to_string)
        .unwrap_or_else(|| {
            base_snap
                .get("charIndex")
                .and_then(Value::as_i64)
                .unwrap_or(0)
                .to_string()
        });
    let char_id_part: String = raw_char_id
        .chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || ch == '_' || ch == '-' {
                ch
            } else {
                '_'
            }
        })
        .collect();
    let chat_idx = base_snap
        .get("chatIndex")
        .and_then(Value::as_i64)
        .unwrap_or(0)
        .max(0);
    let ensured_chat_uuid = base_snap
        .get("chatUuid")
        .and_then(Value::as_str)
        .or_else(|| base_snap.get("chatId").and_then(Value::as_str))
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| format!("rs-chat-{char_id_part}-{chat_idx}"));

    let Some(msgs) = base_snap.get("messages").and_then(Value::as_array) else {
        return Vec::new();
    };
    msgs.iter()
        .map(|m| {
            let Some(mut obj) = m.as_object().cloned() else {
                return m.clone();
            };
            let is_first = obj
                .get("isFirstMessage")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let idx = obj.get("index").and_then(Value::as_i64).unwrap_or(-1);
            if !is_first && idx >= 0 {
                let has_id = obj
                    .get("chatId")
                    .and_then(Value::as_str)
                    .is_some_and(|s| !s.trim().is_empty());
                if !has_id {
                    obj.insert(
                        "chatId".into(),
                        Value::String(format!("rs-msg-{ensured_chat_uuid}-{idx}")),
                    );
                }
            }
            Value::Object(obj)
        })
        .collect()
}

/// Rebuild `state.snapshot` from `state.base_snapshot` by running active Lua `editDisplay` hooks and plugin surface/display hooks.
pub async fn rebuild_displayed_snapshot(state: &Arc<AppState>, expected_seq: u64) -> bool {
    let (base_snap, catalog) = {
        let rt = state.runtime.read().await;
        let Some(base) = rt.base_snapshot.clone() else {
            return false;
        };
        if rt.base_snapshot_seq != expected_seq {
            return false;
        }
        (base, rt.catalog.clone())
    };

    let msgs_len = base_snap
        .get("messages")
        .and_then(Value::as_array)
        .map(Vec::len)
        .unwrap_or(0);
    if msgs_len == 0 {
        return false;
    }

    let prepared = ensure_prepared_messages(&base_snap);
    let mut leave_display_vars: HashMap<String, String> = HashMap::new();
    if let Some(gt) = base_snap
        .get("globalToggleValues")
        .and_then(Value::as_object)
    {
        for (k, v) in gt {
            if !k.is_empty() {
                if let Some(s) = v.as_str() {
                    assign_both_toggle_keys(&mut leave_display_vars, k, s);
                } else if !v.is_null() {
                    assign_both_toggle_keys(&mut leave_display_vars, k, &v.to_string());
                }
            }
        }
    }
    if base_snap
        .get("useLocallySetGlobalVariables")
        .and_then(Value::as_bool)
        == Some(true)
    {
        if let Some(lt) = base_snap
            .get("localToggleValues")
            .and_then(Value::as_object)
        {
            for (k, v) in lt {
                if !k.is_empty() {
                    if let Some(s) = v.as_str() {
                        assign_both_toggle_keys(&mut leave_display_vars, k, s);
                    } else if !v.is_null() {
                        assign_both_toggle_keys(&mut leave_display_vars, k, &v.to_string());
                    }
                }
            }
        }
    }
    {
        let cfg = state.config.read().await;
        for (k, v) in &cfg.remote_toggle_values {
            if !k.is_empty() {
                assign_both_toggle_keys(&mut leave_display_vars, k, v);
            }
        }
    }
    let has_leave_compat_tags = prepared.iter().any(|m| {
        ["html", "raw"].iter().any(|field| {
            m.get(*field).and_then(Value::as_str).is_some_and(|s| {
                let low = s.to_ascii_lowercase();
                low.contains("<thinking")
                    || low.contains("</thinking")
                    || low.contains("<thought")
                    || low.contains("</thought")
                    || low.contains("<think")
                    || low.contains("</think")
                    || low.contains("<reasoning")
                    || low.contains("</reasoning")
                    || low.contains("<statusdata")
                    || low.contains("<ooc")
                    || low.contains("<bianca-aside")
            })
        })
    });

    let persona_name = resolve_active_persona_name(Some(&base_snap), &catalog);
    let lua_res = state
        .modules
        .run_display_lua_for_snapshot(
            &base_snap,
            Some(&prepared),
            Some(&persona_name),
            Some(&leave_display_vars),
        )
        .await;
    let has_edit_display = state.plugins.has_edit_display_handlers().await;
    let has_surface = state.plugins.has_active_surface_plugins().await
        || state.plugins.has_enabled_plugins().await;

    if lua_res.is_none() && !has_edit_display && !has_surface && !has_leave_compat_tags {
        return false;
    }

    let raw_uuid = base_snap
        .get("chatUuid")
        .or_else(|| base_snap.get("chatId"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let ensured_chat_uuid = if raw_uuid.is_empty() {
        let char_raw = base_snap
            .get("charContext")
            .and_then(|c| c.get("charId"))
            .or_else(|| base_snap.get("charName"))
            .or_else(|| base_snap.get("charIndex"))
            .map(|v| match v {
                Value::String(s) => s.clone(),
                Value::Number(n) => n.to_string(),
                _ => "0".to_string(),
            })
            .unwrap_or_else(|| "0".to_string());
        let char_part: String = char_raw
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                    c
                } else {
                    '_'
                }
            })
            .collect();
        let chat_idx = base_snap
            .get("chatIndex")
            .and_then(Value::as_i64)
            .unwrap_or(0)
            .max(0);
        format!("rs-chat-{char_part}-{chat_idx}")
    } else {
        raw_uuid
    };

    let mut messages_for_surface = Vec::with_capacity(prepared.len());
    for m in &prepared {
        let Some(mut obj) = m.as_object().cloned() else {
            messages_for_surface.push(m.clone());
            continue;
        };
        if let Some(idx) = obj.get("index").and_then(Value::as_i64) {
            if let Some(ref lr) = lua_res {
                if let Some(l_html) = lr.html_by_index.get(&idx) {
                    if !l_html.is_empty() {
                        obj.insert("html".into(), Value::String(l_html.clone()));
                    }
                }
            }
        }
        messages_for_surface.push(Value::Object(obj));
    }

    let surface_proj = if has_surface {
        let mut snap_for_surface = base_snap.as_object().cloned().unwrap_or_default();
        snap_for_surface.insert("chatUuid".into(), Value::String(ensured_chat_uuid.clone()));
        snap_for_surface.insert("messages".into(), Value::Array(messages_for_surface));
        Some(
            state
                .plugins
                .sync_and_project_chat_surface(&Value::Object(snap_for_surface))
                .await,
        )
    } else {
        None
    };

    let mut merged_asset_paths: HashMap<String, String> = HashMap::new();
    let lua_asset_paths: Option<HashMap<String, String>> = lua_res.as_ref().map(|lr| {
        lr.asset_paths_by_name
            .iter()
            .filter(|(k, v)| !k.is_empty() && !v.is_empty())
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect()
    });
    if let Some(ref lp) = lua_asset_paths {
        for (k, v) in lp {
            merged_asset_paths
                .entry(k.clone())
                .or_insert_with(|| v.clone());
        }
    }
    if let Some(sp_map) = surface_proj
        .as_ref()
        .and_then(|sp| sp.get("assetPathsByName"))
        .and_then(Value::as_object)
    {
        for (k, v) in sp_map {
            if let Some(s) = v.as_str().filter(|s| !s.is_empty()) {
                merged_asset_paths
                    .entry(k.clone())
                    .or_insert_with(|| s.to_string());
            }
        }
    }

    let mut rebuilt_msgs = Vec::with_capacity(prepared.len());
    for m in prepared {
        let Some(mut obj) = m.as_object().cloned() else {
            rebuilt_msgs.push(m);
            continue;
        };
        let m_cid = obj
            .get("chatId")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("")
            .to_string();
        let idx = obj.get("index").and_then(Value::as_i64).unwrap_or(-1);
        let idx_str = idx.to_string();

        let surface_body_html = if !m_cid.is_empty() {
            surface_proj
                .as_ref()
                .and_then(|sp| sp.get("bodyHtmlByChatId"))
                .and_then(|b| b.get(&m_cid))
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string()
        } else {
            String::new()
        };

        let raw_footer = surface_proj
            .as_ref()
            .and_then(|sp| {
                let by_cid = if !m_cid.is_empty() {
                    sp.get("footersByChatId")
                        .and_then(|f| f.get(&m_cid))
                        .and_then(Value::as_str)
                } else {
                    None
                };
                by_cid.or_else(|| {
                    sp.get("footersByIndex")
                        .and_then(|f| f.get(&idx_str))
                        .and_then(Value::as_str)
                })
            })
            .unwrap_or("")
            .to_string();
        let plugin_footer_html = if !raw_footer.is_empty() {
            crate::plugin_routes::resolve_plugin_html_assets(
                state,
                &raw_footer,
                &merged_asset_paths,
                lua_asset_paths.as_ref(),
                Some(&base_snap),
            )
            .await
        } else {
            String::new()
        };

        let lua_html = lua_res
            .as_ref()
            .and_then(|lr| lr.html_by_index.get(&idx))
            .cloned()
            .unwrap_or_default();
        let orig_html = obj
            .get("html")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let orig_raw = obj
            .get("raw")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let orig_cmp = if !orig_html.is_empty() {
            &orig_html
        } else {
            &orig_raw
        };
        let lua_changed = !lua_html.is_empty() && &lua_html != orig_cmp;
        let base_html = if !surface_body_html.is_empty() {
            surface_body_html.clone()
        } else if !lua_html.is_empty() {
            lua_html.clone()
        } else if !orig_html.is_empty() {
            orig_html.clone()
        } else {
            orig_raw
        };

        let mut next_html = if has_edit_display {
            state.plugins.run_edit_display(&base_html).await
        } else {
            base_html
        };
        if next_html.contains('<') {
            next_html = apply_leave_preset_display_compat(&next_html, &leave_display_vars);
        }

        let lower_check = next_html.to_ascii_lowercase();
        let has_asset_or_url = lower_check.contains("::")
            || lower_check.contains("data:image/")
            || lower_check.contains("url(")
            || lower_check.contains("<img");
        let has_any_cbs = next_html.contains("{{") && next_html.contains("}}");

        if next_html == orig_html
            && !has_any_cbs
            && !has_asset_or_url
            && surface_body_html.is_empty()
            && !lua_changed
        {
            if !plugin_footer_html.is_empty() {
                obj.insert("pluginFooterHtml".into(), Value::String(plugin_footer_html));
            }
            rebuilt_msgs.push(Value::Object(obj));
            continue;
        }

        if has_any_cbs
            || has_asset_or_url
            || !surface_body_html.is_empty()
            || next_html != orig_html
        {
            let mut next_images: Vec<String> = obj
                .get("images")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(|v| v.as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default();
            if has_any_cbs || has_asset_or_url {
                next_html = crate::plugin_routes::resolve_plugin_html_assets_with_images(
                    state,
                    &next_html,
                    &merged_asset_paths,
                    lua_asset_paths.as_ref(),
                    Some(&base_snap),
                    Some(&mut next_images),
                )
                .await;
            }
            if !next_html.is_empty() || next_html != orig_html {
                obj.insert("html".into(), Value::String(next_html.clone()));
                let stripped = crate::plugin_routes::strip_html_tags_for_text(&next_html);
                if !stripped.is_empty() {
                    obj.insert("text".into(), Value::String(stripped));
                } else if !next_images.is_empty() {
                    let placeholders: Vec<String> = (0..next_images.len())
                        .map(|i| format!("[[RSIMG:{i}]]"))
                        .collect();
                    obj.insert("text".into(), Value::String(placeholders.join("\n")));
                } else {
                    obj.insert("text".into(), Value::String(String::new()));
                }
            }
            if !next_images.is_empty() {
                obj.insert(
                    "images".into(),
                    Value::Array(next_images.into_iter().map(Value::String).collect()),
                );
            }
        }
        if !plugin_footer_html.is_empty() {
            obj.insert("pluginFooterHtml".into(), Value::String(plugin_footer_html));
        }
        rebuilt_msgs.push(Value::Object(obj));
    }

    let mut next_snap = base_snap;
    if let Some(obj) = next_snap.as_object_mut() {
        obj.insert("chatUuid".into(), Value::String(ensured_chat_uuid));
        obj.insert("messages".into(), Value::Array(rebuilt_msgs));
        if let Some(styles) = surface_proj
            .as_ref()
            .and_then(|sp| sp.get("styles").or_else(|| sp.get("surfaceStyles")))
            .filter(|v| {
                v.as_array().is_some_and(|a| !a.is_empty())
                    || v.as_str().is_some_and(|s| !s.is_empty())
            })
        {
            obj.insert("pluginSurfaceStyles".into(), styles.clone());
        }
    }

    let mut rt = state.runtime.write().await;
    if rt.base_snapshot_seq != expected_seq {
        return false;
    }
    rt.snapshot = next_snap;
    true
}

pub async fn refresh_display_snapshot(state: &Arc<AppState>) {
    let _running = state.surface_refresh.running.lock().await;
    rebuild_and_bump(state, true).await;
}

pub(crate) async fn rebuild_and_bump(state: &Arc<AppState>, always_bump: bool) {
    let (seq, before) = {
        let rt = state.runtime.read().await;
        if rt.base_snapshot.is_none() {
            return;
        }
        let before = (!always_bump).then(|| rt.snapshot.clone());
        (rt.base_snapshot_seq, before)
    };
    let _ = rebuild_displayed_snapshot(state, seq).await;
    {
        let mut rt = state.runtime.write().await;
        if before.is_some_and(|b| b == rt.snapshot) {
            return;
        }
        rt.snapshot_version += 1;
    }
    state.snapshot_notify.notify_waiters();
}

/// Rebuilds the displayed chat soon, because plugins changed something it is built from.
///
/// Plugins report every DOM or database change separately, and rebuilding syncs the chat back
/// into every plugin VM, which usually makes surface plugins touch their DOM again. So requests
/// are merged over `delay_ms` and run one at a time; a rebuild that changed nothing is not
/// announced to clients (each announcement makes them re-render the whole chat).
pub fn schedule_surface_refresh(state: &Arc<AppState>, delay_ms: u64, db_changed: bool) {
    use std::sync::atomic::Ordering;
    let sched = &state.surface_refresh;
    if db_changed {
        sched.force_bump.store(true, Ordering::SeqCst);
    }
    if sched.pending.swap(true, Ordering::SeqCst) {
        return;
    }
    let st = state.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(delay_ms)).await;
        let sched = &st.surface_refresh;
        let _running = sched.running.lock().await;
        sched.pending.store(false, Ordering::SeqCst);
        let force = sched.force_bump.swap(false, Ordering::SeqCst);
        rebuild_and_bump(&st, force).await;
    });
}

pub(crate) use crate::http_util::parse_optional_isize;
