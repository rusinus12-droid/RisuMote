// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! Plugin storage RPC (read cache, dirty ops, store_* calls).

#[allow(unused_imports)]
use super::*;

impl PluginAdapter {
    // ---- Cache & Dirty Store Replay ----
    pub async fn invalidate_read_cache(&self) {
        if let Ok(mut st) = self.storage.lock() {
            st.invalidate_read_cache("");
        }
    }

    pub(crate) async fn cached_rpc_read(
        &self,
        cache_key: &str,
        method: &str,
        args: Vec<Value>,
        timeout_ms: u64,
    ) -> Result<Value, String> {
        let (token, read) = {
            let mut st = self.storage.lock().map_err(|e| e.to_string())?;
            if let Some(hit) = st.get_fresh_read_cache(cache_key) {
                return Ok(hit);
            }
            st.join_or_start_read(cache_key, || {
                let host = self.host.clone();
                let method = method.to_string();
                Box::pin(async move { host.rpc_invoke(&method, args, timeout_ms).await })
            })
        };
        let res = read.await;
        if let Ok(mut st) = self.storage.lock() {
            let still_current = st.finish_read(cache_key, token);
            if let Ok(ref val) = res {
                if still_current && (method != "db.getDatabase" || val.is_object()) {
                    st.put_read_cache(cache_key.to_string(), val.clone());
                }
            }
        }
        res
    }

    pub async fn flush_dirty_store_ops(&self) -> (usize, usize) {
        if !self.host.is_rpc_connected().await {
            let rem = self
                .storage
                .lock()
                .map(|s| s.dirty_store_ops.len())
                .unwrap_or(0);
            return (0, rem);
        }
        let _guard = self.flush_dirty_lock.lock().await;
        let ops: Vec<(String, DirtyStoreOp)> = self
            .storage
            .lock()
            .map(|st| {
                st.dirty_store_order
                    .iter()
                    .filter_map(|dk| {
                        st.dirty_store_ops
                            .get(dk)
                            .map(|op| (dk.clone(), op.clone()))
                    })
                    .collect()
            })
            .unwrap_or_default();
        if ops.is_empty() {
            return (0, 0);
        }
        let mut flushed = 0usize;
        for (dk, entry) in ops {
            if !self.host.is_rpc_connected().await {
                break;
            }
            let res = match entry.op.as_str() {
                "clear" => {
                    self.host
                        .rpc_invoke(&format!("{}.clear", entry.store_kind), vec![], 15_000)
                        .await
                }
                "remove" => {
                    self.host
                        .rpc_invoke(
                            &format!("{}.removeItem", entry.store_kind),
                            vec![json!(entry.key)],
                            15_000,
                        )
                        .await
                }
                _ => {
                    self.host
                        .rpc_invoke(
                            &format!("{}.setItem", entry.store_kind),
                            vec![json!(entry.key), entry.value.unwrap_or(Value::Null)],
                            15_000,
                        )
                        .await
                }
            };
            if res.is_ok() {
                if let Ok(mut st) = self.storage.lock() {
                    st.remove_dirty_op(&dk);
                    st.delete_read_cache_key(&format!("store:{}:{}", entry.store_kind, entry.key));
                    st.delete_read_cache_key(&format!("storeKeys:{}", entry.store_kind));
                    st.storage_dirty = true;
                }
                flushed += 1;
            } else {
                break;
            }
        }
        if flushed > 0 {
            self.schedule_storage_save();
        }
        let rem = self
            .storage
            .lock()
            .map(|s| s.dirty_store_ops.len())
            .unwrap_or(0);
        (flushed, rem)
    }

    // ---- Shared Storage Primitives ----
    pub(crate) async fn store_get(&self, store_kind: &str, key: &str, plugin_name: &str) -> Value {
        let dirty_val: Option<Value> = {
            let Ok(mut st) = self.storage.lock() else {
                return Value::Null;
            };
            st.record_storage_event(plugin_name, "read", store_kind, key, true, "");
            if let Some(dirty) = st.dirty_store_ops.get(&format!("{store_kind}\0{key}")) {
                let v = if dirty.op == "remove" {
                    Value::Null
                } else {
                    dirty.value.clone().unwrap_or(Value::Null)
                };
                Some(v)
            } else if st
                .dirty_store_ops
                .get(&format!("{store_kind}\0*"))
                .is_some_and(|d| d.op == "clear")
            {
                Some(Value::Null)
            } else {
                None
            }
        };
        if let Some(v) = dirty_val {
            return v;
        }

        if store_kind == "pluginStorage" {
            let turn_hit = {
                let reg = self.registry.read().await;
                if reg.turn_cache.active {
                    reg.turn_cache.plugin_store_cache.get(key).cloned()
                } else {
                    None
                }
            };
            if let Some(v) = turn_hit {
                return v;
            }
        }

        let val = if self.host.is_rpc_connected().await {
            match self
                .cached_rpc_read(
                    &format!("store:{store_kind}:{key}"),
                    &format!("{store_kind}.getItem"),
                    vec![json!(key)],
                    15_000,
                )
                .await
            {
                Ok(v) => v,
                Err(_) => self
                    .storage
                    .lock()
                    .map(|st| st.read_fallback_store(store_kind, key))
                    .unwrap_or(Value::Null),
            }
        } else {
            self.storage
                .lock()
                .map(|st| st.read_fallback_store(store_kind, key))
                .unwrap_or(Value::Null)
        };

        if store_kind == "pluginStorage" {
            let mut reg = self.registry.write().await;
            if reg.turn_cache.active {
                reg.turn_cache
                    .plugin_store_cache
                    .insert(key.to_string(), val.clone());
            }
        }
        val
    }

    pub(crate) async fn store_set(
        &self,
        store_kind: &str,
        key: &str,
        value: Value,
        plugin_name: &str,
    ) -> bool {
        let normalized = {
            let Ok(mut st) = self.storage.lock() else {
                return false;
            };
            st.delete_read_cache_key(&format!("store:{store_kind}:{key}"));
            st.delete_read_cache_key(&format!("storeKeys:{store_kind}"));
            st.write_fallback_store(store_kind, key, &value)
        };
        if store_kind == "pluginStorage" {
            let mut reg = self.registry.write().await;
            if reg.turn_cache.active {
                reg.turn_cache
                    .plugin_store_cache
                    .insert(key.to_string(), normalized.clone());
            }
        }
        let dk = format!("{store_kind}\0{key}");
        if self.host.is_rpc_connected().await {
            let has_dirty = self
                .storage
                .lock()
                .map(|s| !s.dirty_store_ops.is_empty())
                .unwrap_or(false);
            if has_dirty {
                let _ = self.flush_dirty_store_ops().await;
            }
            match self
                .host
                .rpc_invoke(
                    &format!("{store_kind}.setItem"),
                    vec![json!(key), normalized.clone()],
                    15_000,
                )
                .await
            {
                Ok(_) => {
                    if let Ok(mut st) = self.storage.lock() {
                        st.remove_dirty_op(&dk);
                        st.record_storage_event(plugin_name, "write", store_kind, key, true, "");
                        st.storage_dirty = true;
                    }
                }
                Err(e) => {
                    if let Ok(mut st) = self.storage.lock() {
                        st.insert_dirty_op(
                            dk,
                            DirtyStoreOp {
                                store_kind: store_kind.to_string(),
                                key: key.to_string(),
                                op: "set".to_string(),
                                value: Some(normalized),
                            },
                        );
                        st.record_storage_event(plugin_name, "write", store_kind, key, false, &e);
                        st.storage_dirty = true;
                    }
                }
            }
        } else if let Ok(mut st) = self.storage.lock() {
            st.insert_dirty_op(
                dk,
                DirtyStoreOp {
                    store_kind: store_kind.to_string(),
                    key: key.to_string(),
                    op: "set".to_string(),
                    value: Some(normalized),
                },
            );
            st.record_storage_event(plugin_name, "write", store_kind, key, true, "");
            st.storage_dirty = true;
        }
        self.schedule_storage_save();
        self.schedule_ledger_save();
        true
    }

    pub(crate) async fn store_remove(
        &self,
        store_kind: &str,
        key: &str,
        plugin_name: &str,
    ) -> bool {
        if let Ok(mut st) = self.storage.lock() {
            st.delete_read_cache_key(&format!("store:{store_kind}:{key}"));
            st.delete_read_cache_key(&format!("storeKeys:{store_kind}"));
            match store_kind {
                "pluginStorage" => {
                    st.fallback_plugin_store.remove(key);
                }
                "safeLocalStorage" => {
                    st.fallback_safe_local.remove(key);
                }
                _ => {
                    st.fallback_local_plugin.remove(key);
                }
            }
        }
        if store_kind == "pluginStorage" {
            let mut reg = self.registry.write().await;
            if reg.turn_cache.active {
                reg.turn_cache
                    .plugin_store_cache
                    .insert(key.to_string(), Value::Null);
            }
        }
        let dk = format!("{store_kind}\0{key}");
        if self.host.is_rpc_connected().await {
            match self
                .host
                .rpc_invoke(
                    &format!("{store_kind}.removeItem"),
                    vec![json!(key)],
                    15_000,
                )
                .await
            {
                Ok(_) => {
                    if let Ok(mut st) = self.storage.lock() {
                        st.remove_dirty_op(&dk);
                        st.record_storage_event(plugin_name, "write", store_kind, key, true, "");
                        st.storage_dirty = true;
                    }
                }
                Err(e) => {
                    if let Ok(mut st) = self.storage.lock() {
                        st.insert_dirty_op(
                            dk,
                            DirtyStoreOp {
                                store_kind: store_kind.to_string(),
                                key: key.to_string(),
                                op: "remove".to_string(),
                                value: None,
                            },
                        );
                        st.record_storage_event(plugin_name, "write", store_kind, key, false, &e);
                        st.storage_dirty = true;
                    }
                }
            }
        } else if let Ok(mut st) = self.storage.lock() {
            st.insert_dirty_op(
                dk,
                DirtyStoreOp {
                    store_kind: store_kind.to_string(),
                    key: key.to_string(),
                    op: "remove".to_string(),
                    value: None,
                },
            );
            st.record_storage_event(plugin_name, "write", store_kind, key, true, "");
            st.storage_dirty = true;
        }
        self.schedule_storage_save();
        self.schedule_ledger_save();
        true
    }

    pub(crate) async fn store_clear(&self, store_kind: &str, plugin_name: &str) -> bool {
        if let Ok(mut st) = self.storage.lock() {
            st.invalidate_read_cache(&format!("store:{store_kind}:"));
            st.delete_read_cache_key(&format!("storeKeys:{store_kind}"));
            match store_kind {
                "pluginStorage" => st.fallback_plugin_store.clear(),
                "safeLocalStorage" => st.fallback_safe_local.clear(),
                _ => st.fallback_local_plugin.clear(),
            }
            st.clear_dirty_ops_for_store(store_kind);
        }
        if store_kind == "pluginStorage" {
            let mut reg = self.registry.write().await;
            if reg.turn_cache.active {
                reg.turn_cache.plugin_store_cache.clear();
            }
        }
        if self.host.is_rpc_connected().await {
            match self
                .host
                .rpc_invoke(&format!("{store_kind}.clear"), vec![], 15_000)
                .await
            {
                Ok(_) => {
                    if let Ok(mut st) = self.storage.lock() {
                        st.record_storage_event(plugin_name, "write", store_kind, "*", true, "");
                        st.storage_dirty = true;
                    }
                }
                Err(e) => {
                    if let Ok(mut st) = self.storage.lock() {
                        st.insert_dirty_op(
                            format!("{store_kind}\0*"),
                            DirtyStoreOp {
                                store_kind: store_kind.to_string(),
                                key: "*".to_string(),
                                op: "clear".to_string(),
                                value: None,
                            },
                        );
                        st.record_storage_event(plugin_name, "write", store_kind, "*", false, &e);
                        st.storage_dirty = true;
                    }
                }
            }
        } else if let Ok(mut st) = self.storage.lock() {
            st.insert_dirty_op(
                format!("{store_kind}\0*"),
                DirtyStoreOp {
                    store_kind: store_kind.to_string(),
                    key: "*".to_string(),
                    op: "clear".to_string(),
                    value: None,
                },
            );
            st.record_storage_event(plugin_name, "write", store_kind, "*", true, "");
            st.storage_dirty = true;
        }
        self.schedule_storage_save();
        self.schedule_ledger_save();
        true
    }

    pub(crate) async fn store_keys(&self, store_kind: &str, plugin_name: &str) -> Vec<String> {
        let has_pending_clear = if let Ok(mut st) = self.storage.lock() {
            st.record_storage_event(plugin_name, "read", store_kind, "*", true, "");
            st.dirty_store_ops.contains_key(&format!("{store_kind}\0*"))
        } else {
            false
        };

        let base_keys: Vec<String> = if has_pending_clear {
            Vec::new()
        } else if self.host.is_rpc_connected().await {
            match self
                .cached_rpc_read(
                    &format!("storeKeys:{store_kind}"),
                    &format!("{store_kind}.keys"),
                    vec![],
                    15_000,
                )
                .await
            {
                Ok(v) => v
                    .as_array()
                    .map(|arr| arr.iter().map(value_to_plain_str).collect())
                    .unwrap_or_default(),
                Err(_) => self.fallback_keys(store_kind),
            }
        } else {
            self.fallback_keys(store_kind)
        };

        let mut key_set: HashSet<String> = base_keys.into_iter().collect();
        if let Ok(st) = self.storage.lock() {
            let prefix = format!("{store_kind}\0");
            for (dk, entry) in &st.dirty_store_ops {
                if !dk.starts_with(&prefix) {
                    continue;
                }
                if entry.op == "set" && !entry.key.is_empty() {
                    key_set.insert(entry.key.clone());
                } else if entry.op == "remove" && !entry.key.is_empty() {
                    key_set.remove(&entry.key);
                }
            }
        }
        key_set.into_iter().collect()
    }

    pub(crate) fn fallback_keys(&self, store_kind: &str) -> Vec<String> {
        let Ok(st) = self.storage.lock() else {
            return Vec::new();
        };
        match store_kind {
            "pluginStorage" => st.fallback_plugin_store.keys().cloned().collect(),
            "safeLocalStorage" => st.fallback_safe_local.keys().cloned().collect(),
            _ => st.fallback_local_plugin.keys().cloned().collect(),
        }
    }
}
