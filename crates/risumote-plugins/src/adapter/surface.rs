// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! Chat surface projection, widgets and floating UI state.

#[allow(unused_imports)]
use super::*;

impl PluginAdapter {
    // ---- Surface, Floating Widgets & Overlays ----
    pub(crate) fn resolve_surface_asset_placeholders(
        m: Value,
        asset_map: Option<&Map<String, Value>>,
    ) -> Value {
        let Some(amap) = asset_map else {
            return m;
        };
        let Some(mut obj) = m.as_object().cloned() else {
            return m;
        };
        let resolve_str = |src: &str| -> String {
            if !src.contains("[[RSASSET:") {
                return src.to_string();
            }
            let mut out = src.to_string();
            for (k, v) in amap {
                if let Some(url) = v.as_str() {
                    let low = url.to_ascii_lowercase();
                    if low.starts_with("/api/asset/")
                        || low.starts_with("http://")
                        || low.starts_with("https://")
                    {
                        out = out.replace(&format!("[[RSASSET:{k}]]"), url);
                    }
                }
            }
            out
        };
        if let Some(h) = obj.get("html").and_then(Value::as_str).map(str::to_string) {
            if h.contains("[[RSASSET:") {
                obj.insert("html".into(), Value::String(resolve_str(&h)));
            }
        } else if let Some(r) = obj.get("raw").and_then(Value::as_str).map(str::to_string) {
            if r.contains("[[RSASSET:") {
                obj.insert("raw".into(), Value::String(resolve_str(&r)));
            }
        }
        Value::Object(obj)
    }

    pub async fn sync_and_project_chat_surface(&self, base_snap: &Value) -> Value {
        let active_vms = self.collect_vms_with_hook(|_| true).await;
        let messages = base_snap.get("messages").and_then(Value::as_array);
        if active_vms.is_empty() || messages.is_none() {
            return json!({
                "footersByChatId": {},
                "footersByIndex": {},
                "bodyHtmlByChatId": {},
                "assetPathsByName": {},
                "styles": [],
            });
        }
        let messages = messages.unwrap();
        let c_idx = base_snap
            .get("charIndex")
            .and_then(Value::as_i64)
            .unwrap_or(0) as isize;
        let ch_idx = base_snap
            .get("chatIndex")
            .and_then(Value::as_i64)
            .unwrap_or(0) as isize;
        let char_id_raw = base_snap
            .get("charContext")
            .and_then(|c| c.get("charId"))
            .and_then(Value::as_str)
            .or_else(|| base_snap.get("charName").and_then(Value::as_str))
            .map(str::to_string)
            .unwrap_or_else(|| c_idx.to_string());
        let char_id_part: String = char_id_raw
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                    c
                } else {
                    '_'
                }
            })
            .collect();
        let base_chat_uuid = base_snap
            .get("chatUuid")
            .and_then(Value::as_str)
            .or_else(|| base_snap.get("chatId").and_then(Value::as_str))
            .map(str::to_string)
            .unwrap_or_else(|| format!("rs-chat-{char_id_part}-{}", ch_idx.max(0)));
        let asset_map = base_snap.get("assetMap").and_then(Value::as_object);

        let msgs_with_ids: Vec<Value> = messages
            .iter()
            .map(|m| {
                let is_fm = m.get("isFirstMessage").and_then(Value::as_bool) == Some(true);
                let m_idx = m.get("index").and_then(Value::as_i64).unwrap_or(-1);
                if is_fm || m_idx < 0 {
                    return m.clone();
                }
                let mut m_val = m.clone();
                if m_val
                    .get("chatId")
                    .and_then(Value::as_str)
                    .is_none_or(|s| s.is_empty())
                {
                    if let Some(mo) = m_val.as_object_mut() {
                        mo.insert(
                            "chatId".into(),
                            Value::String(format!("rs-msg-{base_chat_uuid}-{m_idx}")),
                        );
                    }
                }
                Self::resolve_surface_asset_placeholders(m_val, asset_map)
            })
            .collect();

        {
            let mut reg = self.registry.write().await;
            if c_idx >= 0 && ch_idx >= 0 {
                reg.last_active_location = (c_idx, ch_idx);
            }
            reg.last_surface_sync = Some(SurfaceSyncCache {
                char_index: c_idx,
                chat_index: ch_idx,
                messages: msgs_with_ids.clone(),
            });
        }

        let expected_char_ids: Vec<String> = msgs_with_ids
            .iter()
            .filter_map(|m| {
                let is_fm = m.get("isFirstMessage").and_then(Value::as_bool) == Some(true);
                let idx = m.get("index").and_then(Value::as_i64).unwrap_or(-1);
                let role = m.get("role").and_then(Value::as_str).unwrap_or("");
                let cid = m.get("chatId").and_then(Value::as_str).unwrap_or("");
                let txt = m
                    .get("raw")
                    .and_then(Value::as_str)
                    .or_else(|| m.get("text").and_then(Value::as_str))
                    .or_else(|| m.get("html").and_then(Value::as_str))
                    .unwrap_or("");
                if !is_fm && idx >= 0 && role != "user" && !cid.is_empty() && !txt.trim().is_empty()
                {
                    Some(cid.to_string())
                } else {
                    None
                }
            })
            .collect();

        let mut footers_by_chat_id = Map::new();
        let mut footers_by_index = Map::new();
        let mut body_html_by_chat_id = Map::new();
        let mut styles: Vec<String> = Vec::new();
        let mut seen_styles = HashSet::new();
        let mut has_observers = false;

        for (_name, _disp, vm) in &active_vms {
            if let Ok(res) = vm
                .call_js(
                    "syncChatAndExtractSurface",
                    json!({ "messages": msgs_with_ids }),
                    5000,
                )
                .await
            {
                if res.get("obsCount").and_then(Value::as_u64).unwrap_or(0) > 0 {
                    has_observers = true;
                }
                if let Some(m) = res.get("footersByChatId").and_then(Value::as_object) {
                    for (k, v) in m {
                        footers_by_chat_id.insert(k.clone(), v.clone());
                    }
                }
                if let Some(m) = res.get("footersByIndex").and_then(Value::as_object) {
                    for (k, v) in m {
                        footers_by_index.insert(k.clone(), v.clone());
                    }
                }
                if let Some(m) = res.get("bodyHtmlByChatId").and_then(Value::as_object) {
                    for (k, v) in m {
                        body_html_by_chat_id.insert(k.clone(), v.clone());
                    }
                }
                if let Some(arr) = res.get("styles").and_then(Value::as_array) {
                    for st_val in arr {
                        if let Some(s) = st_val.as_str() {
                            if !s.is_empty() && seen_styles.insert(s.to_string()) {
                                styles.push(s.to_string());
                            }
                        }
                    }
                }
            }
        }

        if has_observers && !expected_char_ids.is_empty() {
            for _ in 0..6 {
                if expected_char_ids
                    .iter()
                    .all(|cid| footers_by_chat_id.contains_key(cid))
                {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(25)).await;
                footers_by_chat_id.clear();
                footers_by_index.clear();
                body_html_by_chat_id.clear();
                styles.clear();
                seen_styles.clear();
                for (_name, _disp, vm) in &active_vms {
                    if let Ok(res) = vm.call_js("extractChatSurface", json!({}), 5000).await {
                        if let Some(m) = res.get("footersByChatId").and_then(Value::as_object) {
                            for (k, v) in m {
                                footers_by_chat_id.insert(k.clone(), v.clone());
                            }
                        }
                        if let Some(m) = res.get("footersByIndex").and_then(Value::as_object) {
                            for (k, v) in m {
                                footers_by_index.insert(k.clone(), v.clone());
                            }
                        }
                        if let Some(m) = res.get("bodyHtmlByChatId").and_then(Value::as_object) {
                            for (k, v) in m {
                                body_html_by_chat_id.insert(k.clone(), v.clone());
                            }
                        }
                        if let Some(arr) = res.get("styles").and_then(Value::as_array) {
                            for st_val in arr {
                                if let Some(s) = st_val.as_str() {
                                    if !s.is_empty() && seen_styles.insert(s.to_string()) {
                                        styles.push(s.to_string());
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }

        let mut asset_paths_by_name = Map::new();
        let cached_char = {
            let st_char = self
                .storage
                .lock()
                .ok()
                .and_then(|st| st.fallback_char_cache.get(&c_idx).cloned());
            let reg = self.registry.read().await;
            st_char.or_else(|| {
                if reg.turn_cache.active && reg.turn_cache.char_index == c_idx {
                    reg.turn_cache.char_obj.clone()
                } else {
                    None
                }
            })
        };
        if let Some(assets) = cached_char
            .as_ref()
            .and_then(|c| c.get("additionalAssets"))
            .and_then(Value::as_array)
        {
            for entry in assets {
                if let Some(arr) = entry.as_array() {
                    if let (Some(k), Some(v)) = (
                        arr.first().and_then(Value::as_str),
                        arr.get(1).and_then(Value::as_str),
                    ) {
                        asset_paths_by_name.insert(k.to_string(), Value::String(v.to_string()));
                    }
                } else if let Some(obj) = entry.as_object() {
                    if let (Some(k), Some(v)) = (
                        obj.get("name").and_then(Value::as_str),
                        obj.get("key")
                            .or_else(|| obj.get("path"))
                            .and_then(Value::as_str),
                    ) {
                        asset_paths_by_name.insert(k.to_string(), Value::String(v.to_string()));
                    }
                }
            }
        }

        let st = self.storage.lock().unwrap_or_else(|e| e.into_inner());
        let ext_footers_cid = st.externalize_vm_text_map(&Value::Object(footers_by_chat_id));
        let ext_footers_idx = st.externalize_vm_text_map(&Value::Object(footers_by_index));
        let ext_bodies = st.externalize_vm_text_map(&Value::Object(body_html_by_chat_id));
        let ext_styles: Vec<Value> = styles
            .into_iter()
            .map(|s| Value::String(st.externalize_vm_text(&s)))
            .collect();

        json!({
            "footersByChatId": ext_footers_cid,
            "footersByIndex": ext_footers_idx,
            "bodyHtmlByChatId": ext_bodies,
            "assetPathsByName": asset_paths_by_name,
            "styles": ext_styles,
        })
    }

    pub(crate) async fn until_container_opened<F>(&self, action: &ActionScope, fut: F)
    where
        F: std::future::Future<Output = ()> + Send + 'static,
    {
        let mut task = self.tokio_handle.spawn(fut);
        let mut tick = tokio::time::interval(Duration::from_millis(20));
        loop {
            tokio::select! {
                _ = &mut task => break,
                _ = tick.tick() => {
                    if !action.snapshot().opened_container_plugin.is_empty() {
                        break;
                    }
                }
            }
        }
    }

    pub async fn dispatch_surface_action(
        &self,
        opts: SurfaceActionOptions,
    ) -> Result<Value, String> {
        let c_idx = opts.char_index;
        let ch_idx = opts.chat_index;
        let synced_msgs = {
            let mut reg = self.registry.write().await;
            if c_idx >= 0 && ch_idx >= 0 {
                reg.last_active_location = (c_idx, ch_idx);
            }
            if let Some(ref cache) = reg.last_surface_sync {
                if cache.char_index == c_idx && cache.chat_index == ch_idx {
                    cache.messages.clone()
                } else {
                    Vec::new()
                }
            } else {
                Vec::new()
            }
        };
        let synced_msgs = if !synced_msgs.is_empty() {
            synced_msgs
        } else if let Some(snap) = self.host.get_fallback_snapshot().await {
            let base_uuid = snap
                .get("chatUuid")
                .and_then(Value::as_str)
                .or_else(|| snap.get("chatId").and_then(Value::as_str))
                .map(str::to_string)
                .unwrap_or_else(|| format!("rs-chat-{}-{}", c_idx.max(0), ch_idx.max(0)));
            let amap = snap.get("assetMap").and_then(Value::as_object);
            snap.get("messages")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .map(|m| {
                            let mut mv = m.clone();
                            let is_fm =
                                mv.get("isFirstMessage").and_then(Value::as_bool) == Some(true);
                            let idx = mv.get("index").and_then(Value::as_i64).unwrap_or(-1);
                            if !is_fm
                                && idx >= 0
                                && mv
                                    .get("chatId")
                                    .and_then(Value::as_str)
                                    .is_none_or(|s| s.is_empty())
                            {
                                if let Some(mo) = mv.as_object_mut() {
                                    mo.insert(
                                        "chatId".into(),
                                        Value::String(format!("rs-msg-{base_uuid}-{idx}")),
                                    );
                                }
                            }
                            Self::resolve_surface_asset_placeholders(mv, amap)
                        })
                        .collect()
                })
                .unwrap_or_default()
        } else {
            Vec::new()
        };

        let resolved_cid = if !opts.chat_id.trim().is_empty() {
            opts.chat_id.trim().to_string()
        } else {
            synced_msgs
                .iter()
                .find(|m| m.get("index").and_then(Value::as_i64) == Some(opts.msg_index as i64))
                .and_then(|m| m.get("chatId"))
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string()
        };

        let vms = self.collect_vms_with_hook(|_| true).await;
        let mut before_overlay_by_plugin = HashMap::new();
        for (p_name, _disp, vm) in &vms {
            if let Ok(blks) = vm.call_js("extractOverlayBlocks", json!({}), 5000).await {
                let joined = blks
                    .as_array()
                    .map(|a| {
                        a.iter()
                            .filter_map(Value::as_str)
                            .collect::<Vec<_>>()
                            .join("\n")
                    })
                    .unwrap_or_default();
                before_overlay_by_plugin.insert(p_name.clone(), joined);
            }
        }

        let action = ActionScope::begin(&self.tracker);

        let match_opts = json!({
            "msgIndex": opts.msg_index,
            "chatId": resolved_cid,
            "selector": opts.selector,
            "actionHtml": opts.action_html,
            "dataset": opts.dataset,
            "textContent": opts.text_content,
            "ariaLabel": opts.aria_label,
            "title": opts.title,
            "className": opts.class_name,
            "siblingIndex": opts.sibling_index,
        });

        let mut dispatched_count = 0usize;
        let mut matched_live = false;
        let mut plugin_errors = Vec::new();

        for (p_name, _disp, vm) in &vms {
            let vm_c = vm.clone();
            let args = json!({
                "syncedMsgs": synced_msgs,
                "matchOpts": match_opts,
                "actionHtml": opts.action_html,
                "dataset": opts.dataset,
                "msgIndex": opts.msg_index,
                "chatId": resolved_cid,
            });
            let res_holder = Arc::new(StdMutex::new(None));
            let rh = res_holder.clone();
            self.until_container_opened(&action, async move {
                let r = vm_c.call_js("dispatchSurfaceAction", args, 15_000).await;
                if let Ok(mut g) = rh.lock() {
                    *g = Some(r);
                }
            })
            .await;

            let outcome = res_holder.lock().ok().and_then(|mut g| g.take());
            match outcome {
                Some(Ok(val)) => {
                    dispatched_count += 1;
                    if val.get("matchedLive").and_then(Value::as_bool) == Some(true) {
                        matched_live = true;
                    }
                }
                Some(Err(err)) => {
                    self.registry
                        .write()
                        .await
                        .last_errors
                        .insert(p_name.clone(), err.clone());
                    plugin_errors.push(format!("{p_name}: {err}"));
                }
                None => {
                    // Container opened early while dispatch finishes asynchronously
                    dispatched_count += 1;
                }
            }
        }

        if dispatched_count == 0 && !plugin_errors.is_empty() {
            return Err(plugin_errors[0].clone());
        }

        let check_overlays = || async {
            for (p_name, disp_name, vm) in &vms {
                if let Ok(snap) = vm.call_js("getOverlaySnapshot", json!({}), 5000).await {
                    if let Some(html) = snap.get("html").and_then(Value::as_str) {
                        let prev_h = before_overlay_by_plugin
                            .get(p_name)
                            .map(String::as_str)
                            .unwrap_or("");
                        if !html.is_empty() && html != prev_h {
                            let st = self.storage.lock().unwrap_or_else(|e| e.into_inner());
                            let styles: Vec<Value> = snap
                                .get("styles")
                                .and_then(Value::as_array)
                                .map(|a| {
                                    a.iter()
                                        .filter_map(Value::as_str)
                                        .map(|s| Value::String(st.externalize_vm_text(s)))
                                        .collect()
                                })
                                .unwrap_or_default();
                            return Some(json!({
                                "pluginName": p_name,
                                "displayName": disp_name,
                                "styles": styles,
                                "html": st.externalize_vm_text(html),
                            }));
                        }
                    }
                }
            }
            None
        };

        let mut opened_overlay: Option<Value> = None;
        if dispatched_count > 0 {
            tokio::time::sleep(Duration::from_millis(40)).await;
            opened_overlay = check_overlays().await;
            for _ in 0..10 {
                let t = action.snapshot();
                if opened_overlay.is_some()
                    || !t.opened_container_plugin.is_empty()
                    || t.db_mutated
                    || t.surface_mutated
                {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(35)).await;
                opened_overlay = check_overlays().await;
            }
            let t = action.snapshot();
            if t.db_mutated || t.surface_mutated || opened_overlay.is_some() {
                tokio::time::sleep(Duration::from_millis(25)).await;
                if let Some(settled) = check_overlays().await {
                    opened_overlay = Some(settled);
                }
            }
        }

        let tracker = action.snapshot();

        let open_plugin_gui = if !tracker.opened_container_plugin.is_empty() {
            let disp = self
                .get_plugin_display_name(&tracker.opened_container_plugin)
                .await;
            Some(json!({
                "pluginName": tracker.opened_container_plugin,
                "displayName": disp,
            }))
        } else {
            None
        };

        let floating_ui = self.get_floating_ui_state(false).await;
        Ok(json!({
            "ok": true,
            "dispatchedCount": dispatched_count,
            "matchedLive": matched_live,
            "dbMutated": tracker.db_mutated,
            "surfaceMutated": tracker.surface_mutated,
            "openedOverlay": opened_overlay,
            "openPluginGui": open_plugin_gui,
            "pluginFloatingUi": floating_ui,
        }))
    }

    pub async fn dispatch_root_widget_click(
        &self,
        opts: RootWidgetClickOptions,
    ) -> Result<Value, String> {
        let p_name = opts.plugin_name.trim().to_string();
        let vm_opt: Option<Arc<PluginVmHandle>> = {
            let mut reg = self.registry.write().await;
            if opts.char_index >= 0 && opts.chat_index >= 0 {
                reg.last_active_location = (opts.char_index, opts.chat_index);
            }
            reg.active_hosts.get(&p_name).map(|i| i.vm.clone())
        };
        let Some(vm) = vm_opt else {
            return Ok(json!({
                "ok": false,
                "dispatchedCount": 0,
                "activeOverlay": Value::Null,
            }));
        };

        let action = ActionScope::begin(&self.tracker);

        let match_opts = json!({
            "selector": opts.selector,
            "countNode": opts.count_node,
            "actionHtml": opts.action_html,
            "dataset": opts.dataset,
            "textContent": opts.text_content,
            "ariaLabel": opts.aria_label,
            "title": opts.title,
            "className": opts.class_name,
            "siblingIndex": opts.sibling_index,
        });
        let args = json!({
            "matchOpts": match_opts,
            "actionHtml": opts.action_html,
            "dataset": opts.dataset,
            "eventType": opts.event_type,
            "value": opts.value,
            "checked": opts.checked,
            "x": opts.x,
            "y": opts.y,
        });

        let res_holder = Arc::new(StdMutex::new(None));
        let rh = res_holder.clone();
        let vm_c = vm.clone();
        self.until_container_opened(&action, async move {
            let r = vm_c.call_js("dispatchRootWidgetClick", args, 15_000).await;
            if let Ok(mut g) = rh.lock() {
                *g = Some(r);
            }
        })
        .await;

        let click_val = res_holder
            .lock()
            .ok()
            .and_then(|mut g| g.take())
            .and_then(Result::ok)
            .unwrap_or_else(|| json!({ "matchedLive": true, "beforeOverlayHtml": "" }));
        let matched_live = click_val
            .get("matchedLive")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let before_overlay = click_val
            .get("beforeOverlayHtml")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();

        tokio::time::sleep(Duration::from_millis(if matched_live { 35 } else { 25 })).await;

        let active_overlay = self.get_plugin_overlay_snapshot(&p_name, &vm).await;
        let overlay_changed = active_overlay
            .as_ref()
            .and_then(|o| o.get("html"))
            .and_then(Value::as_str)
            .is_some_and(|h| h != before_overlay);

        let tracker = action.snapshot();

        let open_plugin_gui = if !tracker.opened_container_plugin.is_empty() {
            let disp = self
                .get_plugin_display_name(&tracker.opened_container_plugin)
                .await;
            Some(json!({
                "pluginName": tracker.opened_container_plugin,
                "displayName": disp,
            }))
        } else {
            None
        };

        Ok(json!({
            "ok": true,
            "dispatchedCount": 1,
            "matchedLive": matched_live,
            "dbMutated": tracker.db_mutated,
            "surfaceMutated": tracker.surface_mutated,
            "overlayChanged": overlay_changed,
            "activeOverlay": active_overlay,
            "openPluginGui": open_plugin_gui,
        }))
    }

    pub async fn dispatch_root_widget_drag(
        &self,
        opts: RootWidgetDragOptions,
    ) -> Result<Value, String> {
        let p_name = opts.plugin_name.trim().to_string();
        let vm_opt = {
            let reg = self.registry.read().await;
            reg.active_hosts.get(&p_name).map(|i| i.vm.clone())
        };
        let Some(vm) = vm_opt else {
            return Ok(json!({ "ok": false, "matchedLive": false }));
        };

        let action = ActionScope::begin(&self.tracker);
        let match_opts = json!({
            "selector": opts.selector,
            "countNode": opts.count_node,
            "actionHtml": opts.action_html,
            "dataset": opts.dataset,
            "textContent": opts.text_content,
            "ariaLabel": opts.aria_label,
            "title": opts.title,
            "className": opts.class_name,
            "siblingIndex": opts.sibling_index,
        });
        let res = vm
            .call_js(
                "dispatchRootWidgetDrag",
                json!({
                    "matchOpts": match_opts,
                    "startX": opts.start_x,
                    "startY": opts.start_y,
                    "endX": opts.end_x,
                    "endY": opts.end_y,
                    "viewportWidth": opts.viewport_width,
                    "viewportHeight": opts.viewport_height,
                }),
                10_000,
            )
            .await?;
        let matched = res
            .get("matchedLive")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        if matched {
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        let tracker = action.snapshot();
        Ok(json!({
            "ok": true,
            "matchedLive": matched,
            "dbMutated": tracker.db_mutated,
        }))
    }

    pub(crate) async fn get_plugin_overlay_snapshot(
        &self,
        plugin_name: &str,
        vm: &Arc<PluginVmHandle>,
    ) -> Option<Value> {
        let snap = vm
            .call_js("getOverlaySnapshot", json!({}), 5000)
            .await
            .ok()?;
        if snap.is_null() {
            return None;
        }
        let html = snap.get("html").and_then(Value::as_str)?;
        let st = self.storage.lock().unwrap_or_else(|e| e.into_inner());
        let styles: Vec<Value> = snap
            .get("styles")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(Value::as_str)
                    .map(|s| Value::String(st.externalize_vm_text(s)))
                    .collect()
            })
            .unwrap_or_default();
        let disp = snap
            .get("displayName")
            .and_then(Value::as_str)
            .unwrap_or(plugin_name);
        Some(json!({
            "pluginName": plugin_name,
            "displayName": disp,
            "styles": styles,
            "html": st.externalize_vm_text(html),
            "modalKey": snap.get("modalKey").and_then(Value::as_str).unwrap_or(""),
            "modalLabel": snap.get("modalLabel").and_then(Value::as_str).unwrap_or(""),
            "autoPopup": snap.get("autoPopup").and_then(Value::as_bool).unwrap_or(true),
        }))
    }

    pub async fn prepare_floating_popup_widgets(
        &self,
        char_index: isize,
        chat_index: isize,
        auto_expand: bool,
    ) -> Value {
        if char_index >= 0 && chat_index >= 0 {
            let mut reg = self.registry.write().await;
            reg.last_active_location = (char_index, chat_index);
        }
        if auto_expand {
            let vms = self.collect_vms_with_hook(|_| true).await;
            for (_name, _disp, vm) in vms {
                let _ = vm
                    .call_js(
                        "prepareFloatingPopupWidgets",
                        json!({ "autoExpand": true }),
                        5000,
                    )
                    .await;
            }
        }
        self.get_floating_ui_state(true).await
    }

    pub async fn get_floating_ui_state(&self, include_idle_widgets: bool) -> Value {
        let entries: Vec<(ResolvedPluginEntry, ActiveHostEntry)> = {
            let reg = self.registry.read().await;
            Self::all_known_entries_from_reg(&reg)
                .into_iter()
                .filter_map(|e| reg.active_hosts.get(&e.name).map(|i| (e, i.clone())))
                .collect()
        };

        let mut buttons = Vec::new();
        let mut root_widgets = Vec::new();
        let mut modals_by_plugin = Map::new();
        let mut containers = Vec::new();

        for (entry, inst) in entries {
            let ui_items = inst
                .meta
                .read()
                .map(|m| m.ui_items.clone())
                .unwrap_or_default();
            let btn_items: Vec<&PluginUiItem> =
                ui_items.iter().filter(|u| u.kind == "button").collect();
            let pick_items: Vec<&PluginUiItem> = if !btn_items.is_empty() {
                btn_items
            } else if let Some(first) = ui_items.first() {
                vec![first]
            } else {
                Vec::new()
            };
            let multi = pick_items.len() > 1;
            let mut seen_names = HashSet::new();
            for u in pick_items {
                let icon_t = if u.icon_type.is_empty() {
                    "none"
                } else {
                    &u.icon_type
                };
                let dedup = format!("{icon_t}:{}:{}", u.name, u.icon);
                if multi && !seen_names.insert(dedup) {
                    continue;
                }
                buttons.push(json!({
                    "uid": format!("{}::{}", entry.name, u.id),
                    "pluginName": entry.name,
                    "displayName": entry.display_name,
                    "entryId": u.id,
                    "kind": if u.kind.is_empty() { "button" } else { &u.kind },
                    "location": if u.location.is_empty() { "action" } else { &u.location },
                    "label": if u.name.is_empty() { &entry.display_name } else { &u.name },
                    "icon": u.icon,
                    "iconType": icon_t,
                }));
            }

            let snap_opt: Option<FloatingWidgetCache> = match inst
                .vm
                .call_js(
                    "getRootFloatingWidgets",
                    json!({ "includeIdleWidgets": include_idle_widgets }),
                    3000,
                )
                .await
            {
                Ok(w) => {
                    let modals = w
                        .get("modals")
                        .and_then(Value::as_array)
                        .cloned()
                        .unwrap_or_default();
                    let container_visible =
                        w.get("containerVisible").and_then(Value::as_bool) == Some(true);
                    let from_idle_include = w
                        .get("fromIdleInclude")
                        .and_then(Value::as_bool)
                        .unwrap_or(false);
                    let blocks: Vec<String> = w
                        .get("blocks")
                        .and_then(Value::as_array)
                        .map(|arr| {
                            arr.iter()
                                .filter_map(Value::as_str)
                                .map(str::to_string)
                                .collect()
                        })
                        .unwrap_or_default();
                    let styles: Vec<Value> = {
                        let st = self.storage.lock().unwrap_or_else(|e| e.into_inner());
                        w.get("styles")
                            .and_then(Value::as_array)
                            .map(|a| {
                                a.iter()
                                    .filter_map(Value::as_str)
                                    .map(|s| Value::String(st.externalize_vm_text(s)))
                                    .collect()
                            })
                            .unwrap_or_default()
                    };
                    let snap = FloatingWidgetCache {
                        blocks,
                        styles,
                        modals,
                        from_idle_include,
                        container_visible,
                    };
                    if let Ok(mut meta) = inst.meta.write() {
                        meta.last_floating_snapshot = Some(snap.clone());
                    }
                    Some(snap)
                }
                Err(_) => inst
                    .meta
                    .read()
                    .ok()
                    .and_then(|m| m.last_floating_snapshot.clone()),
            };

            if let Some(snap) = snap_opt {
                if !snap.modals.is_empty() {
                    modals_by_plugin.insert(entry.name.clone(), Value::Array(snap.modals.clone()));
                }
                if snap.container_visible {
                    let (open_seq, attached, active_entry_id) = inst
                        .meta
                        .read()
                        .map(|m| {
                            (
                                m.live_gui.open_seq,
                                m.live_gui.attached,
                                m.live_gui.active_entry_id.clone(),
                            )
                        })
                        .unwrap_or((0, false, String::new()));
                    containers.push(json!({
                        "pluginName": entry.name,
                        "displayName": entry.display_name,
                        "openSeq": open_seq,
                        "attached": attached,
                        "entryId": active_entry_id,
                    }));
                }
                if !snap.blocks.is_empty() {
                    let st = self.storage.lock().unwrap_or_else(|e| e.into_inner());
                    let joined = snap.blocks.join("\n");
                    root_widgets.push(json!({
                        "pluginName": entry.name,
                        "displayName": entry.display_name,
                        "styles": snap.styles,
                        "html": st.externalize_vm_text(&joined),
                        "modals": snap.modals,
                        "fromIdleInclude": snap.from_idle_include,
                    }));
                }
            }
        }

        let sig_payload = json!({
            "buttons": buttons,
            "rootWidgets": root_widgets,
            "modalsByPlugin": modals_by_plugin,
            "containers": containers,
        });
        let sig = hex::encode(Sha1::digest(sig_payload.to_string().as_bytes()));
        let rev = &sig[..12.min(sig.len())];

        json!({
            "rev": rev,
            "buttons": buttons,
            "rootWidgets": root_widgets,
            "modalsByPlugin": modals_by_plugin,
            "containers": containers,
        })
    }

    pub async fn get_open_plugin_containers(&self) -> Vec<Value> {
        let ui = self.get_floating_ui_state(false).await;
        ui.get("containers")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
    }

    // ---- Live Backend GUI ----
    pub(crate) fn compute_styles_rev(styles: &[Value]) -> String {
        let joined: Vec<&str> = styles.iter().filter_map(Value::as_str).collect();
        let hex_s = hex::encode(Sha1::digest(joined.join("\n\n").as_bytes()));
        hex_s[..12.min(hex_s.len())].to_string()
    }

    pub(crate) fn compute_live_gui_rev(styles: &[Value], html: &str, root_attrs: &Value) -> String {
        let payload = json!({
            "styles": styles,
            "html": html,
            "rootAttrs": root_attrs,
        })
        .to_string();
        let hex_s = hex::encode(Sha1::digest(payload.as_bytes()));
        hex_s[..12.min(hex_s.len())].to_string()
    }
}
