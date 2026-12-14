// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! GUI iframe RPC handling and batching.

#[allow(unused_imports)]
use super::*;

impl PluginAdapter {
    // ---- Browser GUI RPC ----
    pub async fn handle_gui_rpc(
        &self,
        plugin_name: &str,
        method: &str,
        args: Vec<Value>,
        gui_instance_id: &str,
    ) -> Result<Value, String> {
        let entry = {
            let reg = self.registry.read().await;
            Self::get_plugin_entry_from_reg(&reg, plugin_name)
        }
        .ok_or_else(|| format!("Plugin '{plugin_name}' not found"))?;

        let arg0 = args.first().map(value_to_plain_str).unwrap_or_default();

        if method == "getArgument" || method == "getArg" {
            let k = if method == "getArg" {
                arg0.split_once("::").map(|x| x.1).unwrap_or(&arg0)
            } else {
                &arg0
            };
            let cfg_map = self.host.get_backend_plugins_config().await;
            let merged = Self::merge_plugin_args(&entry, &cfg_map);
            return Ok(merged.get(k).cloned().unwrap_or(Value::Null));
        }
        if method == "setArgument" || method == "setArg" {
            let k = if method == "setArg" {
                arg0.split_once("::").map(|x| x.1).unwrap_or(&arg0)
            } else {
                &arg0
            };
            if !k.is_empty() {
                let mut m = Map::new();
                m.insert(k.to_string(), args.get(1).cloned().unwrap_or(Value::Null));
                self.update_plugin_args(plugin_name, &m).await?;
            }
            return Ok(Value::Bool(true));
        }

        if let Some(op) = method.strip_prefix("webStorage.") {
            let scope = if arg0 == "session" {
                "session"
            } else {
                "local"
            };
            let store_kind = if scope == "session" {
                "webSessionStorage"
            } else {
                "webLocalStorage"
            };
            let key = args.get(1).map(value_to_plain_str).unwrap_or_default();
            if op == "getAll" {
                let mut st = self.storage.lock().unwrap_or_else(|e| e.into_inner());
                let mut all: Map<String, Value> = if scope == "session" {
                    st.web_session_store
                        .iter()
                        .map(|(k, v)| (k.clone(), Value::String(v.clone())))
                        .collect()
                } else {
                    st.web_local_store
                        .iter()
                        .map(|(k, v)| (k.clone(), Value::String(v.clone())))
                        .collect()
                };
                if let Some(overlay) = st.get_gui_overlay(plugin_name, gui_instance_id, false) {
                    let prefix = format!("{store_kind}\0");
                    for (ok, hit) in overlay.iter() {
                        if let Some(k) = ok.strip_prefix(&prefix) {
                            if hit.op == "remove" {
                                all.remove(k);
                            } else {
                                all.insert(k.to_string(), hit.value.clone());
                            }
                        }
                    }
                }
                return Ok(Value::Object(all));
            }
            if (op == "setItem" || op == "removeItem") && is_gui_instance_lock_key(&key) {
                let mut st = self.storage.lock().unwrap_or_else(|e| e.into_inner());
                st.write_gui_overlay(
                    plugin_name,
                    gui_instance_id,
                    store_kind,
                    &key,
                    if op == "setItem" { "set" } else { "remove" },
                    args.get(2).unwrap_or(&Value::Null),
                );
                return Ok(Value::Bool(true));
            }
            let val = args.get(2).map(value_to_plain_str).unwrap_or_default();
            {
                let mut st = self.storage.lock().unwrap_or_else(|e| e.into_inner());
                match op {
                    "setItem" => {
                        if scope == "session" {
                            st.web_session_store.insert(key.clone(), val);
                        } else {
                            st.web_local_store.insert(key.clone(), val);
                            st.storage_dirty = true;
                        }
                        st.record_storage_event(plugin_name, "write", store_kind, &key, true, "");
                    }
                    "removeItem" => {
                        if scope == "session" {
                            st.web_session_store.remove(&key);
                        } else {
                            st.web_local_store.remove(&key);
                            st.storage_dirty = true;
                        }
                        st.record_storage_event(plugin_name, "write", store_kind, &key, true, "");
                    }
                    "clear" => {
                        st.drop_gui_overlay_kind(plugin_name, gui_instance_id, store_kind);
                        if scope == "session" {
                            st.web_session_store.clear();
                        } else {
                            st.web_local_store.clear();
                            st.storage_dirty = true;
                        }
                        st.record_storage_event(plugin_name, "write", store_kind, "*", true, "");
                    }
                    _ => return Ok(Value::Null),
                }
            }
            if scope != "session" {
                self.schedule_storage_save();
            }
            self.schedule_ledger_save();
            return Ok(Value::Bool(true));
        }

        if let Some((kind, op)) = method.split_once('.') {
            if matches!(
                kind,
                "pluginStorage" | "safeLocalStorage" | "localPluginStorage"
            ) {
                let is_item_op = matches!(op, "getItem" | "setItem" | "removeItem");
                if is_item_op && is_gui_instance_lock_key(&arg0) {
                    if op == "getItem" {
                        let own = self.storage.lock().ok().and_then(|mut st| {
                            st.read_gui_overlay(plugin_name, gui_instance_id, kind, &arg0)
                        });
                        if let Some(v) = own {
                            return Ok(v);
                        }
                        return Ok(self.store_get(kind, &arg0, plugin_name).await);
                    }
                    let mut st = self.storage.lock().unwrap_or_else(|e| e.into_inner());
                    st.write_gui_overlay(
                        plugin_name,
                        gui_instance_id,
                        kind,
                        &arg0,
                        if op == "setItem" { "set" } else { "remove" },
                        args.get(1).unwrap_or(&Value::Null),
                    );
                    return Ok(Value::Bool(true));
                }
                match op {
                    "getItem" => return Ok(self.store_get(kind, &arg0, plugin_name).await),
                    "setItem" => {
                        let ok = self
                            .store_set(
                                kind,
                                &arg0,
                                args.get(1).cloned().unwrap_or(Value::Null),
                                plugin_name,
                            )
                            .await;
                        if ok
                            && self.bundle_maru_provider
                            && kind == "pluginStorage"
                            && (arg0 == crate::maru::MARU_STORAGE_KEY
                                || arg0 == crate::maru::MARU_LEGACY_STORAGE_KEY)
                        {
                            if let Some(self_arc) =
                                self.self_weak.read().ok().and_then(|w| w.upgrade())
                            {
                                self.tokio_handle.spawn(async move {
                                    let _ = self_arc.reload_maru().await;
                                });
                            }
                        }
                        return Ok(Value::Bool(ok));
                    }
                    "removeItem" => {
                        let ok = self.store_remove(kind, &arg0, plugin_name).await;
                        if ok
                            && self.bundle_maru_provider
                            && kind == "pluginStorage"
                            && (arg0 == crate::maru::MARU_STORAGE_KEY
                                || arg0 == crate::maru::MARU_LEGACY_STORAGE_KEY)
                        {
                            if let Some(self_arc) =
                                self.self_weak.read().ok().and_then(|w| w.upgrade())
                            {
                                self.tokio_handle.spawn(async move {
                                    let _ = self_arc.reload_maru().await;
                                });
                            }
                        }
                        return Ok(Value::Bool(ok));
                    }
                    "clear" => {
                        if let Ok(mut st) = self.storage.lock() {
                            st.drop_gui_overlay_kind(plugin_name, gui_instance_id, kind);
                        }
                        let ok = self.store_clear(kind, plugin_name).await;
                        if ok
                            && self.bundle_maru_provider
                            && kind == "pluginStorage"
                            && plugin_name == crate::maru::MARU_PLUGIN_NAME
                        {
                            if let Some(self_arc) =
                                self.self_weak.read().ok().and_then(|w| w.upgrade())
                            {
                                self.tokio_handle.spawn(async move {
                                    let _ = self_arc.reload_maru().await;
                                });
                            }
                        }
                        return Ok(Value::Bool(ok));
                    }
                    "keys" | "key" | "length" => {
                        let raw_keys = self.store_keys(kind, plugin_name).await;
                        let keys = self
                            .storage
                            .lock()
                            .map(|mut st| {
                                st.apply_gui_overlay_to_keys(
                                    plugin_name,
                                    gui_instance_id,
                                    kind,
                                    raw_keys.clone(),
                                )
                            })
                            .unwrap_or(raw_keys);
                        if op == "keys" {
                            return Ok(Value::Array(keys.into_iter().map(Value::String).collect()));
                        } else if op == "key" {
                            let Some(idx) =
                                json_to_i64(args.first()).and_then(|n| usize::try_from(n).ok())
                            else {
                                return Ok(Value::Null);
                            };
                            return Ok(keys
                                .get(idx)
                                .cloned()
                                .map(Value::String)
                                .unwrap_or(Value::Null));
                        } else {
                            return Ok(json!(keys.len()));
                        }
                    }
                    _ => {}
                }
            }
        }

        match method {
            "db.getCurrentCharacterIndex" => Ok(json!(self.db_get_current_indices().await.0)),
            "db.getCurrentChatIndex" => Ok(json!(self.db_get_current_indices().await.1)),
            "db.getCharacterActive" => {
                let (ci, _) = self.db_get_current_indices().await;
                Ok(self
                    .db_get_character_from_index(ci)
                    .await
                    .unwrap_or(Value::Null))
            }
            "db.setCharacterActive" => {
                let (ci, _) = self.db_get_current_indices().await;
                Ok(Value::Bool(
                    self.db_set_character_to_index(
                        ci,
                        args.first().cloned().unwrap_or(Value::Null),
                    )
                    .await,
                ))
            }
            "db.getCharacter" => {
                let ci = json_to_i64(args.first()).unwrap_or(-1) as isize;
                Ok(self
                    .db_get_character_from_index(ci)
                    .await
                    .unwrap_or(Value::Null))
            }
            "db.setCharacter" => {
                let ci = json_to_i64(args.first()).unwrap_or(-1) as isize;
                Ok(Value::Bool(
                    self.db_set_character_to_index(ci, args.get(1).cloned().unwrap_or(Value::Null))
                        .await,
                ))
            }
            "db.getChatActive" => {
                let (ci, chi) = self.db_get_current_indices().await;
                Ok(self
                    .db_get_chat_from_index(ci, chi)
                    .await
                    .unwrap_or(Value::Null))
            }
            "db.setChatActive" => {
                let (ci, chi) = self.db_get_current_indices().await;
                Ok(Value::Bool(
                    self.db_set_chat_to_index(
                        ci,
                        chi,
                        args.first().cloned().unwrap_or(Value::Null),
                    )
                    .await,
                ))
            }
            "db.getChat" => {
                let ci = json_to_i64(args.first()).unwrap_or(-1) as isize;
                let chi = json_to_i64(args.get(1)).unwrap_or(-1) as isize;
                Ok(self
                    .db_get_chat_from_index(ci, chi)
                    .await
                    .unwrap_or(Value::Null))
            }
            "db.setChat" => {
                let ci = json_to_i64(args.first()).unwrap_or(-1) as isize;
                let chi = json_to_i64(args.get(1)).unwrap_or(-1) as isize;
                Ok(Value::Bool(
                    self.db_set_chat_to_index(ci, chi, args.get(2).cloned().unwrap_or(Value::Null))
                        .await,
                ))
            }
            "db.getDatabase" => Ok(self
                .db_get_database(args.first().cloned().unwrap_or(Value::Null))
                .await),
            "db.setDatabaseLite" | "db.setDatabase" => Ok(Value::Bool(
                self.db_set_database(method, args.first().cloned().unwrap_or_else(|| json!({})))
                    .await,
            )),
            "db.reloadPcPlugins" => {
                let target = if !arg0.is_empty() {
                    arg0
                } else {
                    plugin_name.to_string()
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
            "asset.readImage" => Ok(match self.read_image(&arg0).await {
                Some(bytes) => json!({
                    "__b64": base64::engine::general_purpose::STANDARD.encode(bytes)
                }),
                None => Value::Null,
            }),
            "asset.saveAsset" => Ok(Value::String(
                self.save_asset(args.first().unwrap_or(&Value::Null))
                    .await?,
            )),
            "asset.readInlay" => Ok(self.read_inlay(&arg0).await.unwrap_or(Value::Null)),
            "asset.createInlay" => Ok(self
                .create_inlay(
                    args.first().unwrap_or(&Value::Null),
                    args.get(1)
                        .and_then(|v| v.get("name"))
                        .and_then(Value::as_str),
                )
                .await?
                .map(Value::String)
                .unwrap_or(Value::Null)),
            "nativeFetch" => {
                let opts = args.get(1).cloned().unwrap_or_else(|| json!({}));
                let res = self.proxy_fetch_for_plugin("", &arg0, &opts, false).await?;
                Ok(json!({
                    "status": res.get("status").and_then(Value::as_u64).unwrap_or(200),
                    "statusText": res.get("statusText").and_then(Value::as_str).unwrap_or(""),
                    "headers": res.get("headers").cloned().unwrap_or_else(|| json!({})),
                    "bodyBase64": res.get("bodyB64").and_then(Value::as_str).unwrap_or(""),
                }))
            }
            "risuFetch" => {
                let opts = args.get(1).cloned().unwrap_or_else(|| json!({}));
                let res = self.proxy_fetch_for_plugin("", &arg0, &opts, true).await?;
                Ok(json!({
                    "ok": res.get("ok").and_then(Value::as_bool).unwrap_or(false),
                    "status": res.get("status").and_then(Value::as_u64).unwrap_or(0),
                    "headers": res.get("headers").cloned().unwrap_or_else(|| json!({})),
                    "data": res.get("data").cloned().unwrap_or(Value::Null),
                }))
            }
            "runLLMModel" => {
                let req = args.first().cloned().unwrap_or_else(|| json!({}));
                Ok(self.host.run_llm(req, plugin_name).await)
            }
            "parseRisuChat" => {
                let opts = args.get(1).cloned().unwrap_or_else(|| json!({}));
                Ok(Value::String(
                    self.parse_risu_chat_for_plugin(&arg0, opts).await,
                ))
            }
            "ipc.post" => Ok(Value::Bool(
                self.post_ipc_message(
                    plugin_name,
                    &arg0,
                    &args.get(1).map(value_to_plain_str).unwrap_or_default(),
                    args.get(2).cloned().unwrap_or(Value::Null),
                )
                .await,
            )),
            "ipc.poll" => {
                let after_seq = json_to_u64(args.first()).unwrap_or(0);
                let init_cursor = args.get(1).and_then(value_to_lenient_bool).unwrap_or(false);
                let st = self.storage.lock().unwrap_or_else(|e| e.into_inner());
                Ok(st.poll_gui_ipc(plugin_name, after_seq, init_cursor))
            }
            _ => Err(format!("Unsupported GUI RPC method: {method}")),
        }
    }

    pub(crate) fn is_mutating_gui_rpc_method(method: &str, args: &[Value]) -> bool {
        if method == "parseRisuChat" {
            return args
                .get(1)
                .and_then(|v| v.get("runVar"))
                .and_then(Value::as_bool)
                .unwrap_or(false);
        }
        let low = method.to_ascii_lowercase();
        low.contains("set")
            || low.contains("remove")
            || low.contains("clear")
            || low.contains("save")
            || low.contains("create")
            || low.contains("reload")
            || low.contains("post")
            || low.contains("update")
            || low.contains("write")
    }

    pub async fn handle_gui_rpc_batch(
        &self,
        plugin_name: &str,
        calls: Vec<Value>,
        gui_instance_id: &str,
    ) -> Vec<Value> {
        if calls.is_empty() {
            return Vec::new();
        }
        let slice: Vec<Value> = calls.into_iter().take(64).collect();
        let has_mutation = slice.iter().any(|c| {
            let m = c.get("method").and_then(Value::as_str).unwrap_or("");
            let a = c
                .get("args")
                .and_then(Value::as_array)
                .map(Vec::as_slice)
                .unwrap_or(&[]);
            Self::is_mutating_gui_rpc_method(m, a)
        });

        // Coalesce >= 2 uncached *.getItem calls per store kind into *.getMany
        if !has_mutation && self.host.is_rpc_connected().await {
            let mut uncached: HashMap<&str, HashSet<String>> = HashMap::from([
                ("pluginStorage", HashSet::new()),
                ("localPluginStorage", HashSet::new()),
                ("safeLocalStorage", HashSet::new()),
            ]);
            {
                let reg = self.registry.read().await;
                let mut st = self.storage.lock().unwrap_or_else(|e| e.into_inner());
                for c in &slice {
                    let m = c.get("method").and_then(Value::as_str).unwrap_or("");
                    let Some(kind) = m.strip_suffix(".getItem") else {
                        continue;
                    };
                    if !uncached.contains_key(kind) {
                        continue;
                    }
                    let k = c
                        .get("args")
                        .and_then(Value::as_array)
                        .and_then(|a| a.first())
                        .map(value_to_plain_str)
                        .unwrap_or_default();
                    if kind == "pluginStorage"
                        && reg.turn_cache.active
                        && reg.turn_cache.plugin_store_cache.contains_key(&k)
                    {
                        continue;
                    }
                    if st
                        .get_fresh_read_cache(&format!("store:{kind}:{k}"))
                        .is_some()
                    {
                        continue;
                    }
                    if let Some(set) = uncached.get_mut(kind) {
                        set.insert(k);
                    }
                }
            }

            for (kind, key_set) in uncached {
                if key_set.len() < 2 {
                    continue;
                }
                let keys_arr: Vec<Value> = key_set.into_iter().map(Value::String).collect();
                if let Ok(map_val) = self
                    .host
                    .rpc_invoke(
                        &format!("{kind}.getMany"),
                        vec![Value::Array(keys_arr)],
                        15_000,
                    )
                    .await
                {
                    if let Some(obj) = map_val.as_object() {
                        let mut st = self.storage.lock().unwrap_or_else(|e| e.into_inner());
                        let mut reg = self.registry.try_write().ok();
                        for (k, v) in obj {
                            st.put_read_cache(format!("store:{kind}:{k}"), v.clone());
                            if kind == "pluginStorage" {
                                if let Some(ref mut r) = reg {
                                    if r.turn_cache.active {
                                        r.turn_cache
                                            .plugin_store_cache
                                            .insert(k.clone(), v.clone());
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }

        let mut results = Vec::with_capacity(slice.len());
        if has_mutation || slice.len() <= 1 {
            for c in slice {
                results.push(
                    self.run_one_batch_rpc(plugin_name, gui_instance_id, c)
                        .await,
                );
            }
        } else {
            let futs: Vec<_> = slice
                .into_iter()
                .map(|c| self.run_one_batch_rpc(plugin_name, gui_instance_id, c))
                .collect();
            results = futures_util::future::join_all(futs).await;
        }
        results
    }

    pub(crate) async fn run_one_batch_rpc(
        &self,
        default_plugin: &str,
        gui_instance_id: &str,
        c: Value,
    ) -> Value {
        let req_id = c
            .get("reqId")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let p_name = c
            .get("pluginName")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .unwrap_or(default_plugin);
        let method = c.get("method").and_then(Value::as_str).unwrap_or("");
        let args = c
            .get("args")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        match self
            .handle_gui_rpc(p_name, method, args, gui_instance_id)
            .await
        {
            Ok(value) => json!({ "reqId": req_id, "ok": true, "value": value }),
            Err(error) => json!({ "reqId": req_id, "ok": false, "error": error }),
        }
    }
}
