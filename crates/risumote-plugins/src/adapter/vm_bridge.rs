// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! VM host dispatcher, host events/requests and VM host-call routing.

#[allow(unused_imports)]
use super::*;

pub(crate) struct AdapterVmDispatcher {
    pub(crate) adapter: Weak<PluginAdapter>,
}

impl VmHostDispatcher for AdapterVmDispatcher {
    fn dispatch_host_call(
        &self,
        plugin_name: String,
        op: String,
        args: Value,
    ) -> BoxFuture<'static, Result<Value, String>> {
        let Some(adapter) = self.adapter.upgrade() else {
            return Box::pin(async { Err("PluginAdapter disposed".to_string()) });
        };
        Box::pin(async move { adapter.handle_vm_host_call(&plugin_name, &op, args).await })
    }

    fn create_object_url(&self, plugin_name: String, bytes: Vec<u8>, mime: String) -> String {
        let Some(adapter) = self.adapter.upgrade() else {
            return String::new();
        };
        let Ok(mut st) = adapter.storage.lock() else {
            return String::new();
        };
        st.create_vm_object_url(&plugin_name, bytes, mime)
    }

    fn revoke_object_url(&self, url: String) {
        if let Some(adapter) = self.adapter.upgrade() {
            if let Ok(mut st) = adapter.storage.lock() {
                st.revoke_vm_object_url(&url);
            }
        }
    }

    fn web_storage_op(
        &self,
        plugin_name: String,
        scope: &str,
        op: &str,
        key: &str,
        val: &str,
    ) -> Value {
        let Some(adapter) = self.adapter.upgrade() else {
            return json!({});
        };
        let is_local = scope != "session";
        let store_kind = if is_local {
            "webLocalStorage"
        } else {
            "webSessionStorage"
        };
        let mut need_save = false;
        let result = {
            let Ok(mut st) = adapter.storage.lock() else {
                return json!({});
            };
            match op {
                "getItem" => {
                    st.record_storage_event(&plugin_name, "read", store_kind, key, true, "");
                    let map = if is_local {
                        &st.web_local_store
                    } else {
                        &st.web_session_store
                    };
                    if let Some(v) = map.get(key) {
                        json!({ "has": true, "value": v })
                    } else {
                        json!({ "has": false, "value": Value::Null })
                    }
                }
                "setItem" => {
                    {
                        let map = if is_local {
                            &mut st.web_local_store
                        } else {
                            &mut st.web_session_store
                        };
                        map.insert(key.to_string(), val.to_string());
                    }
                    st.record_storage_event(&plugin_name, "write", store_kind, key, true, "");
                    if is_local {
                        st.storage_dirty = true;
                        need_save = true;
                    }
                    json!({ "ok": true })
                }
                "removeItem" => {
                    {
                        let map = if is_local {
                            &mut st.web_local_store
                        } else {
                            &mut st.web_session_store
                        };
                        map.remove(key);
                    }
                    st.record_storage_event(&plugin_name, "write", store_kind, key, true, "");
                    if is_local {
                        st.storage_dirty = true;
                        need_save = true;
                    }
                    json!({ "ok": true })
                }
                "clear" => {
                    {
                        let map = if is_local {
                            &mut st.web_local_store
                        } else {
                            &mut st.web_session_store
                        };
                        map.clear();
                    }
                    st.record_storage_event(&plugin_name, "write", store_kind, "*", true, "");
                    if is_local {
                        st.storage_dirty = true;
                        need_save = true;
                    }
                    json!({ "ok": true })
                }
                "keys" => {
                    let map = if is_local {
                        &st.web_local_store
                    } else {
                        &st.web_session_store
                    };
                    let keys: Vec<String> = map.keys().cloned().collect();
                    json!({ "keys": keys })
                }
                "length" => {
                    let map = if is_local {
                        &st.web_local_store
                    } else {
                        &st.web_session_store
                    };
                    json!({ "length": map.len() })
                }
                _ => json!({}),
            }
        };
        if need_save {
            adapter.schedule_storage_save();
        }
        adapter.schedule_ledger_save();
        result
    }

    fn handle_host_event(&self, plugin_name: String, kind: String, payload: Value) {
        let Some(adapter) = self.adapter.upgrade() else {
            return;
        };
        adapter.on_vm_host_event(&plugin_name, &kind, payload);
    }
}

impl PluginAdapter {
    pub(crate) fn schedule_storage_save(&self) {
        schedule_debounced_save(
            self.storage.clone(),
            self.storage_save_pending.clone(),
            false,
            120,
            &self.tokio_handle,
        );
    }

    pub(crate) fn schedule_ledger_save(&self) {
        schedule_debounced_save(
            self.storage.clone(),
            self.ledger_save_pending.clone(),
            true,
            300,
            &self.tokio_handle,
        );
    }

    pub(crate) fn append_hook_step_log(&self, plugin_name: &str, text: &str) {
        let clean: String = text
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .chars()
            .take(300)
            .collect();
        if clean.is_empty() {
            return;
        }
        if let Ok(mut tr) = self.tracker.lock() {
            if let Some(frame) = tr.hook_frame_mut(plugin_name) {
                if frame.logs.last() != Some(&clean) && frame.logs.len() < 20 {
                    frame.logs.push(clean);
                }
            }
        }
    }

    pub(crate) fn update_hook_task_detail(&self, plugin_name: &str, detail: &str, explicit: bool) {
        let clean: String = detail
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .chars()
            .take(100)
            .collect();
        if clean.is_empty() {
            return;
        }
        self.append_hook_step_log(plugin_name, &clean);
        let activity_update: Option<(String, String)> = {
            let Ok(mut tr) = self.tracker.lock() else {
                return;
            };
            let Some(frame) = tr.hook_frame_mut(plugin_name) else {
                return;
            };
            if !explicit && frame.explicit {
                return;
            }
            if explicit {
                frame.explicit = true;
            }
            frame.activity_id.clone().map(|id| (id, clean))
        };
        if let Some((id, phase)) = activity_update {
            let host = self.host.clone();
            self.tokio_handle.spawn(async move {
                host.update_activity(&id, &phase).await;
            });
        }
    }

    pub(crate) fn get_plugin_meta(
        &self,
        plugin_name: &str,
    ) -> Option<Arc<StdRwLock<ActivePluginMeta>>> {
        self.metas
            .read()
            .ok()
            .and_then(|m| m.get(plugin_name).cloned())
    }

    pub(crate) fn on_vm_host_event(&self, plugin_name: &str, kind: &str, payload: Value) {
        match kind {
            "initSettled" => {
                if let Ok(mut w) = self.init_waiters.lock() {
                    if let Some(tx) = w.remove(plugin_name) {
                        let _ = tx.send(());
                    }
                }
            }
            "initError" => {
                let msg = payload
                    .get("error")
                    .and_then(Value::as_str)
                    .unwrap_or("Async init error")
                    .to_string();
                if let Ok(mut reg) = self.registry.try_write() {
                    reg.last_errors.insert(plugin_name.to_string(), msg);
                } else if let Some(this) = self.self_weak.read().ok().and_then(|w| w.upgrade()) {
                    let pn = plugin_name.to_string();
                    self.tokio_handle.spawn(async move {
                        this.registry.write().await.last_errors.insert(pn, msg);
                    });
                }
            }
            "console" => {
                let level = payload.get("level").and_then(Value::as_str).unwrap_or("");
                let text = payload.get("text").and_then(Value::as_str).unwrap_or("");
                self.append_hook_step_log(plugin_name, text);
                if level == "warn" || level == "error" {
                    let clean: String = format!("[{level}] {text}")
                        .split_whitespace()
                        .collect::<Vec<_>>()
                        .join(" ")
                        .chars()
                        .take(640)
                        .collect();
                    if !clean.is_empty() {
                        if let Some(meta_arc) = self.get_plugin_meta(plugin_name) {
                            if let Ok(mut meta) = meta_arc.write() {
                                if meta.live_gui.capturing_logs
                                    && meta.live_gui.captured_logs.len() < 12
                                {
                                    meta.live_gui.captured_logs.push(clean);
                                }
                            }
                        }
                    }
                }
            }
            "toast" => {
                if let Some(txt) = payload.get("text").and_then(Value::as_str) {
                    self.update_hook_task_detail(plugin_name, txt, true);
                }
            }
            "chatPanel" => {
                let html = payload.get("html").and_then(Value::as_str).unwrap_or("");
                let status = extract_clean_panel_status_text(html);
                if !status.is_empty() {
                    self.update_hook_task_detail(plugin_name, &status, true);
                }
            }
            "surfaceMutated" => {
                if let Ok(mut tr) = self.tracker.lock() {
                    tr.mark_actions(|act| act.surface_mutated = true);
                }
                let host = self.host.clone();
                let pn = plugin_name.to_string();
                self.tokio_handle.spawn(async move {
                    host.on_surface_mutated(&pn).await;
                });
            }
            "showContainer" => {
                if let Some(meta_arc) = self.get_plugin_meta(plugin_name) {
                    if let Ok(mut meta) = meta_arc.write() {
                        meta.live_gui.open = true;
                        meta.live_gui.open_seq = payload
                            .get("openSeq")
                            .and_then(Value::as_u64)
                            .unwrap_or(meta.live_gui.open_seq + 1);
                    }
                }
                if let Ok(mut tr) = self.tracker.lock() {
                    tr.mark_actions(|act| {
                        if act.opened_container_plugin.is_empty() {
                            act.opened_container_plugin = plugin_name.to_string();
                        }
                    });
                }
            }
            "hideContainer" => {
                if let Some(meta_arc) = self.get_plugin_meta(plugin_name) {
                    if let Ok(mut meta) = meta_arc.write() {
                        meta.live_gui.open = false;
                    }
                }
            }
            "hooksChanged" => {
                if let Some(meta_arc) = self.get_plugin_meta(plugin_name) {
                    if let Ok(mut meta) = meta_arc.write() {
                        if let Some(items) = payload.get("uiItems").and_then(Value::as_array) {
                            meta.ui_items = items
                                .iter()
                                .filter_map(|v| serde_json::from_value(v.clone()).ok())
                                .collect();
                        }
                        if let Some(hk) = payload.get("hooks") {
                            if let Some(arr) = hk.get("replacers").and_then(Value::as_array) {
                                meta.hooks.replacers = arr
                                    .iter()
                                    .filter_map(|v| v.as_str().map(str::to_string))
                                    .collect();
                            }
                            if let Some(arr) = hk.get("scriptHandlers").and_then(Value::as_array) {
                                meta.hooks.script_handlers = arr
                                    .iter()
                                    .filter_map(|v| v.as_str().map(str::to_string))
                                    .collect();
                            }
                            if let Some(arr) = hk.get("chatListeners").and_then(Value::as_array) {
                                meta.hooks.chat_listeners = arr
                                    .iter()
                                    .filter_map(|v| v.as_str().map(str::to_string))
                                    .collect();
                            }
                            if let Some(bi) = hk.get("hasBodyIntercepter").and_then(Value::as_bool)
                            {
                                meta.has_body_intercepter = bi;
                            }
                        }
                        if let Some(provs) = payload.get("providers").and_then(Value::as_array) {
                            meta.providers = provs
                                .iter()
                                .filter_map(|v| v.as_str().map(str::to_string))
                                .collect();
                        }
                        if let Some(details) =
                            payload.get("providerDetails").and_then(Value::as_array)
                        {
                            meta.provider_details = details
                                .iter()
                                .filter_map(|v| {
                                    let name = v.get("name").and_then(Value::as_str)?.to_string();
                                    let options = v.get("options").cloned().unwrap_or(Value::Null);
                                    Some((name, options))
                                })
                                .collect();
                        }
                    }
                }
            }
            "defaultAction" => {
                self.queue_host_request(plugin_name, &payload);
            }
            _ => {}
        }
    }

    pub(crate) fn queue_host_request(&self, plugin_name: &str, req: &Value) {
        let req_kind = req.get("kind").and_then(Value::as_str).unwrap_or("");
        let out_obj: Option<Value> = match req_kind {
            "download" => {
                let href = req.get("href").and_then(Value::as_str).unwrap_or("");
                let filename = req
                    .get("filename")
                    .and_then(Value::as_str)
                    .unwrap_or("download");
                let reg_dl = self
                    .storage
                    .lock()
                    .ok()
                    .and_then(|mut st| st.register_vm_download(plugin_name, href, filename));
                reg_dl.map(|(id, safe_name, mime)| {
                    json!({
                        "kind": "download",
                        "url": format!("/api/plugins/vm-download/{id}"),
                        "filename": safe_name,
                        "mime": mime,
                        "pluginName": plugin_name,
                    })
                })
            }
            "filePick" => {
                let node_id = req.get("nodeId").and_then(Value::as_u64).unwrap_or(0);
                if node_id == 0 {
                    None
                } else {
                    let accept: String = req
                        .get("accept")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .chars()
                        .take(300)
                        .collect();
                    let multiple = req
                        .get("multiple")
                        .and_then(Value::as_bool)
                        .unwrap_or(false);
                    Some(json!({
                        "kind": "filePick",
                        "nodeId": node_id,
                        "accept": accept,
                        "multiple": multiple,
                        "pluginName": plugin_name,
                    }))
                }
            }
            "clipboard" => {
                let text = req.get("text").and_then(Value::as_str).unwrap_or("");
                if text.len() > LIVE_GUI_CLIPBOARD_MAX_CHARS {
                    None
                } else {
                    Some(json!({
                        "kind": "clipboard",
                        "text": text,
                        "pluginName": plugin_name,
                    }))
                }
            }
            _ => None,
        };
        let Some(item) = out_obj else {
            return;
        };
        if let Some(meta_arc) = self.get_plugin_meta(plugin_name) {
            if let Ok(mut meta) = meta_arc.write() {
                let at = now_ms();
                meta.live_gui.host_requests.push((at, item));
                let len = meta.live_gui.host_requests.len();
                if len > LIVE_GUI_HOST_REQUEST_MAX {
                    meta.live_gui
                        .host_requests
                        .drain(..len - LIVE_GUI_HOST_REQUEST_MAX);
                }
            }
        }
    }

    pub(crate) fn drain_meta_host_requests(&self, plugin_name: &str) -> Vec<Value> {
        let Some(meta_arc) = self.get_plugin_meta(plugin_name) else {
            return Vec::new();
        };
        let Ok(mut meta) = meta_arc.write() else {
            return Vec::new();
        };
        if meta.live_gui.host_requests.is_empty() {
            return Vec::new();
        }
        let now = now_ms();
        let out: Vec<Value> = meta
            .live_gui
            .host_requests
            .drain(..)
            .filter(|(at, _)| now.saturating_sub(*at) <= LIVE_GUI_HOST_REQUEST_TTL_MS)
            .map(|(_, v)| v)
            .collect();
        out
    }

    // ---- Dispatcher for VM host calls ----
    pub(crate) async fn handle_vm_host_call(
        &self,
        plugin_name: &str,
        op: &str,
        args: Value,
    ) -> Result<Value, String> {
        let a = args.as_array().map(Vec::as_slice).unwrap_or(&[]);
        let arg0_str = a.first().map(value_to_plain_str).unwrap_or_default();

        match op {
            "getArgument" => {
                let cfg_map = self.host.get_backend_plugins_config().await;
                let reg = self.registry.read().await;
                let Some(entry) = Self::get_plugin_entry_from_reg(&reg, plugin_name) else {
                    return Ok(json!({ "__rsUndefined": true }));
                };
                let merged = Self::merge_plugin_args(&entry, &cfg_map);
                Ok(merged
                    .get(&arg0_str)
                    .cloned()
                    .unwrap_or_else(|| json!({ "__rsUndefined": true })))
            }
            "setArgument" => {
                if !arg0_str.is_empty() {
                    let mut m = Map::new();
                    m.insert(arg0_str, a.get(1).cloned().unwrap_or(Value::Null));
                    let _ = self.update_plugin_args(plugin_name, &m).await?;
                }
                Ok(Value::Bool(true))
            }
            "storeGet" => {
                let key = a.get(1).map(value_to_plain_str).unwrap_or_default();
                Ok(self.store_get(&arg0_str, &key, plugin_name).await)
            }
            "storeSet" => {
                let key = a.get(1).map(value_to_plain_str).unwrap_or_default();
                let val = a.get(2).cloned().unwrap_or(Value::Null);
                Ok(Value::Bool(
                    self.store_set(&arg0_str, &key, val, plugin_name).await,
                ))
            }
            "storeRemove" => {
                let key = a.get(1).map(value_to_plain_str).unwrap_or_default();
                Ok(Value::Bool(
                    self.store_remove(&arg0_str, &key, plugin_name).await,
                ))
            }
            "storeClear" => Ok(Value::Bool(self.store_clear(&arg0_str, plugin_name).await)),
            "storeKeys" => Ok(Value::Array(
                self.store_keys(&arg0_str, plugin_name)
                    .await
                    .into_iter()
                    .map(Value::String)
                    .collect(),
            )),
            "fetch" => {
                let req = a.first().cloned().unwrap_or_else(|| json!({}));
                let url = req.get("url").and_then(Value::as_str).unwrap_or("");
                let is_risu = req
                    .get("isRisuFetch")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                self.proxy_fetch_for_plugin(plugin_name, url, &req, is_risu)
                    .await
            }
            "runLLMModel" => {
                let req = a.first().cloned().unwrap_or_else(|| json!({}));
                let req_mode = req.get("mode").and_then(Value::as_str).unwrap_or("model");
                let phase = self.tracker.lock().ok().and_then(|mut tr| {
                    let frame = tr.hook_frame_mut(plugin_name)?;
                    frame.llm_count += 1;
                    Some(match (req_mode, frame.stage.as_str()) {
                        ("otherAx", "beforeRequest") => "보조 모델(OtherAx) 분석 중",
                        ("otherAx", _) => "보조 모델(OtherAx) 후처리 중",
                        _ => "모델 파이프라인 호출 중",
                    })
                });
                if let Some(msg) = phase {
                    self.update_hook_task_detail(plugin_name, msg, false);
                }
                Ok(self.host.run_llm(req, plugin_name).await)
            }
            "runEmbedding" => {
                let req = a.first().cloned().unwrap_or_else(|| json!({}));
                Ok(self.host.run_embedding(req, plugin_name).await)
            }
            "ipcPost" => {
                let target = arg0_str;
                let channel = a.get(1).map(value_to_plain_str).unwrap_or_default();
                let msg = a.get(2).cloned().unwrap_or(Value::Null);
                Ok(Value::Bool(
                    self.post_ipc_message(plugin_name, &target, &channel, msg)
                        .await,
                ))
            }
            "dbGetCurrentCharacterIndex" => Ok(json!(self.db_get_current_indices().await.0)),
            "dbGetCurrentChatIndex" => Ok(json!(self.db_get_current_indices().await.1)),
            "dbGetCharacterActive" => {
                let (ci, _) = self.db_get_current_indices().await;
                Ok(self
                    .db_get_character_from_index(ci)
                    .await
                    .unwrap_or(Value::Null))
            }
            "dbSetCharacterActive" => {
                let (ci, _) = self.db_get_current_indices().await;
                let c = a.first().cloned().unwrap_or(Value::Null);
                Ok(Value::Bool(self.db_set_character_to_index(ci, c).await))
            }
            "dbGetCharacter" => {
                let ci = json_to_i64(a.first()).unwrap_or(-1) as isize;
                Ok(self
                    .db_get_character_from_index(ci)
                    .await
                    .unwrap_or(Value::Null))
            }
            "dbSetCharacter" => {
                let ci = json_to_i64(a.first()).unwrap_or(-1) as isize;
                let c = a.get(1).cloned().unwrap_or(Value::Null);
                Ok(Value::Bool(self.db_set_character_to_index(ci, c).await))
            }
            "dbGetChatActive" => {
                let (ci, chi) = self.db_get_current_indices().await;
                Ok(self
                    .db_get_chat_from_index(ci, chi)
                    .await
                    .unwrap_or(Value::Null))
            }
            "dbSetChatActive" => {
                let (ci, chi) = self.db_get_current_indices().await;
                let chat = a.first().cloned().unwrap_or(Value::Null);
                Ok(Value::Bool(self.db_set_chat_to_index(ci, chi, chat).await))
            }
            "dbGetChat" => {
                let ci = json_to_i64(a.first()).unwrap_or(-1) as isize;
                let chi = json_to_i64(a.get(1)).unwrap_or(-1) as isize;
                Ok(self
                    .db_get_chat_from_index(ci, chi)
                    .await
                    .unwrap_or(Value::Null))
            }
            "dbSetChat" => {
                let ci = json_to_i64(a.first()).unwrap_or(-1) as isize;
                let chi = json_to_i64(a.get(1)).unwrap_or(-1) as isize;
                let chat = a.get(2).cloned().unwrap_or(Value::Null);
                Ok(Value::Bool(self.db_set_chat_to_index(ci, chi, chat).await))
            }
            "dbGetDatabase" => {
                let keys = a.first().cloned().unwrap_or(Value::Null);
                Ok(self.db_get_database(keys).await)
            }
            "dbSetDatabase" => {
                let method = arg0_str;
                let patch = a.get(1).cloned().unwrap_or_else(|| json!({}));
                Ok(Value::Bool(self.db_set_database(&method, patch).await))
            }
            "parseRisuChat" => {
                let opts = a.get(1).cloned().unwrap_or_else(|| json!({}));
                Ok(Value::String(
                    self.parse_risu_chat_for_plugin(&arg0_str, opts).await,
                ))
            }
            "evalCbs" => {
                let ctx = a.get(1).cloned().unwrap_or_else(|| json!({}));
                Ok(Value::String(self.host.eval_cbs(&arg0_str, ctx)))
            }
            "reloadPlugins" => {
                let target = if arg0_str.is_empty() {
                    plugin_name.to_string()
                } else {
                    arg0_str
                };
                if self.host.is_rpc_connected().await {
                    let _ = self
                        .host
                        .rpc_invoke("db.reloadPcPlugins", vec![], 8000)
                        .await;
                }
                if let Some(self_arc) = self.self_weak.read().ok().and_then(|w| w.upgrade()) {
                    self.tokio_handle.spawn(async move {
                        tokio::time::sleep(Duration::from_millis(25)).await;
                        let _ = self_arc.reload_plugins(&target).await;
                    });
                }
                Ok(Value::Bool(true))
            }
            "assetReadImage" => match self.read_image(&arg0_str).await {
                Some(bytes) => Ok(json!({
                    "__b64": base64::engine::general_purpose::STANDARD.encode(bytes)
                })),
                None => Ok(Value::Null),
            },
            "assetSaveAsset" => {
                let data = a.first().cloned().unwrap_or(Value::Null);
                Ok(Value::String(self.save_asset(&data).await?))
            }
            "assetReadInlay" => Ok(self.read_inlay(&arg0_str).await.unwrap_or(Value::Null)),
            "assetCreateInlay" => {
                let data = a.first().cloned().unwrap_or(Value::Null);
                let name = a.get(1).and_then(|v| v.get("name")).and_then(Value::as_str);
                Ok(self
                    .create_inlay(&data, name)
                    .await?
                    .map(Value::String)
                    .unwrap_or(Value::Null))
            }
            _ => Err(format!("Unsupported VM host op: {op}")),
        }
    }
}
