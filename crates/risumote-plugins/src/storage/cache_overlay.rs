// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! Dirty ops, fallback stores, read cache and GUI overlays.

#[allow(unused_imports)]
use super::*;

impl PluginStorageState {
    pub fn insert_dirty_op(&mut self, dk: String, op: DirtyStoreOp) {
        self.dirty_store_order.retain(|k| k != &dk);
        self.dirty_store_order.push_back(dk.clone());
        self.dirty_store_ops.insert(dk, op);
    }

    pub fn remove_dirty_op(&mut self, dk: &str) {
        self.dirty_store_ops.remove(dk);
        self.dirty_store_order.retain(|k| k != dk);
    }

    pub fn clear_dirty_ops_for_store(&mut self, store_kind: &str) {
        let prefix = format!("{store_kind}\0");
        self.dirty_store_ops.retain(|k, _| !k.starts_with(&prefix));
        self.dirty_store_order.retain(|k| !k.starts_with(&prefix));
    }

    pub fn read_fallback_store(&self, store_kind: &str, key: &str) -> Value {
        match store_kind {
            "pluginStorage" => self
                .fallback_plugin_store
                .get(key)
                .and_then(|s| serde_json::from_str::<Value>(s).ok())
                .unwrap_or(Value::Null),
            "safeLocalStorage" => self
                .fallback_safe_local
                .get(key)
                .map(|s| Value::String(s.clone()))
                .unwrap_or(Value::Null),
            _ => self
                .fallback_local_plugin
                .get(key)
                .cloned()
                .unwrap_or(Value::Null),
        }
    }

    pub fn write_fallback_store(&mut self, store_kind: &str, key: &str, value: &Value) -> Value {
        match store_kind {
            "pluginStorage" => {
                let json_str = serde_json::to_string(value).unwrap_or_else(|_| "null".to_string());
                let normalized = serde_json::from_str::<Value>(&json_str).unwrap_or(Value::Null);
                self.fallback_plugin_store.insert(key.to_string(), json_str);
                normalized
            }
            "safeLocalStorage" => {
                let s = value_to_plain_str(value);
                self.fallback_safe_local.insert(key.to_string(), s.clone());
                Value::String(s)
            }
            _ => {
                let cloned = value.clone();
                self.fallback_local_plugin
                    .insert(key.to_string(), cloned.clone());
                cloned
            }
        }
    }

    pub fn invalidate_read_cache(&mut self, prefix: &str) {
        if prefix.is_empty() {
            self.rpc_read_cache.clear();
            self.rpc_read_order.clear();
            self.rpc_read_inflight.clear();
            return;
        }
        self.rpc_read_cache.retain(|k, _| !k.starts_with(prefix));
        self.rpc_read_order.retain(|k| !k.starts_with(prefix));
        self.rpc_read_inflight.retain(|k, _| !k.starts_with(prefix));
    }

    /// Joins the read already in flight for `key`, or starts one.
    pub fn join_or_start_read(
        &mut self,
        key: &str,
        start: impl FnOnce() -> BoxFuture<'static, Result<Value, String>>,
    ) -> (u64, SharedRead) {
        if let Some((token, read)) = self.rpc_read_inflight.get(key) {
            return (*token, read.clone());
        }
        self.rpc_read_token += 1;
        let read = start().shared();
        self.rpc_read_inflight
            .insert(key.to_string(), (self.rpc_read_token, read.clone()));
        (self.rpc_read_token, read)
    }

    /// True if the value read under `token` is still current, i.e. nothing was written to (or
    /// invalidated) `key` while the read was on its way. Only then may it be cached: caching it
    /// otherwise would hand plugins the value from before their own write.
    pub fn finish_read(&mut self, key: &str, token: u64) -> bool {
        let current = self
            .rpc_read_inflight
            .get(key)
            .is_some_and(|(t, _)| *t == token);
        if current {
            self.rpc_read_inflight.remove(key);
        }
        current
    }

    pub fn delete_read_cache_key(&mut self, key: &str) {
        self.rpc_read_inflight.remove(key);
        self.rpc_read_cache.remove(key);
        self.rpc_read_order.retain(|k| k != key);
    }

    pub fn get_fresh_read_cache(&mut self, key: &str) -> Option<Value> {
        let now = now_ms();
        let val = match self.rpc_read_cache.get(key) {
            Some(entry) if now.saturating_sub(entry.at_ms) < READ_CACHE_TTL_MS => {
                Some(entry.val.clone())
            }
            Some(_) => None,
            None => return None,
        };
        if val.is_none() {
            self.delete_read_cache_key(key);
        }
        val
    }

    pub fn put_read_cache(&mut self, key: String, val: Value) {
        if !self.rpc_read_cache.contains_key(&key) {
            while self.rpc_read_cache.len() >= READ_CACHE_MAX_ENTRIES {
                if let Some(oldest) = self.rpc_read_order.pop_front() {
                    self.rpc_read_cache.remove(&oldest);
                } else {
                    break;
                }
            }
            self.rpc_read_order.push_back(key.clone());
        }
        self.rpc_read_cache.insert(
            key,
            ReadCacheEntry {
                at_ms: now_ms(),
                val,
            },
        );
    }

    // ---- GUI instance overlay helpers ----
    pub fn get_gui_overlay(
        &mut self,
        plugin_name: &str,
        gui_instance_id: &str,
        create: bool,
    ) -> Option<&mut HashMap<String, GuiOverlayEntry>> {
        let trimmed_id: String = gui_instance_id.chars().take(128).collect();
        let composite = format!("{plugin_name}\0{trimmed_id}");
        if self.gui_overlays.contains_key(&composite) {
            self.gui_overlay_order.retain(|k| k != &composite);
            self.gui_overlay_order.push_back(composite.clone());
            return self.gui_overlays.get_mut(&composite);
        }
        if !create {
            return None;
        }
        while self.gui_overlays.len() >= GUI_OVERLAY_MAX_INSTANCES {
            if let Some(oldest) = self.gui_overlay_order.pop_front() {
                self.gui_overlays.remove(&oldest);
            } else {
                break;
            }
        }
        self.gui_overlay_order.push_back(composite.clone());
        self.gui_overlays.insert(composite.clone(), HashMap::new());
        self.gui_overlays.get_mut(&composite)
    }

    pub fn read_gui_overlay(
        &mut self,
        plugin_name: &str,
        gui_instance_id: &str,
        store_kind: &str,
        key: &str,
    ) -> Option<Value> {
        let overlay = self.get_gui_overlay(plugin_name, gui_instance_id, false)?;
        let hit = overlay.get(&format!("{store_kind}\0{key}"))?;
        if hit.op == "remove" {
            Some(Value::Null)
        } else {
            Some(hit.value.clone())
        }
    }

    pub fn write_gui_overlay(
        &mut self,
        plugin_name: &str,
        gui_instance_id: &str,
        store_kind: &str,
        key: &str,
        op: &str,
        value: &Value,
    ) {
        let overlay = self
            .get_gui_overlay(plugin_name, gui_instance_id, true)
            .expect("created overlay");
        let entry = if op == "remove" {
            GuiOverlayEntry {
                op: "remove".to_string(),
                value: Value::Null,
            }
        } else {
            let norm = match store_kind {
                "pluginStorage" => {
                    let s = serde_json::to_string(value).unwrap_or_else(|_| "null".to_string());
                    serde_json::from_str(&s).unwrap_or(Value::Null)
                }
                "safeLocalStorage" | "webLocalStorage" | "webSessionStorage" => {
                    Value::String(value_to_plain_str(value))
                }
                _ => value.clone(),
            };
            GuiOverlayEntry {
                op: op.to_string(),
                value: norm,
            }
        };
        overlay.insert(format!("{store_kind}\0{key}"), entry);
    }

    pub fn drop_gui_overlay_kind(
        &mut self,
        plugin_name: &str,
        gui_instance_id: &str,
        store_kind: &str,
    ) {
        if let Some(overlay) = self.get_gui_overlay(plugin_name, gui_instance_id, false) {
            let prefix = format!("{store_kind}\0");
            overlay.retain(|k, _| !k.starts_with(&prefix));
        }
    }

    pub fn apply_gui_overlay_to_keys(
        &mut self,
        plugin_name: &str,
        gui_instance_id: &str,
        store_kind: &str,
        keys: Vec<String>,
    ) -> Vec<String> {
        let Some(overlay) = self.get_gui_overlay(plugin_name, gui_instance_id, false) else {
            return keys;
        };
        if overlay.is_empty() {
            return keys;
        }
        let mut set: HashSet<String> = keys.into_iter().collect();
        let prefix = format!("{store_kind}\0");
        for (ok, entry) in overlay.iter() {
            if let Some(k) = ok.strip_prefix(&prefix) {
                if entry.op == "remove" {
                    set.remove(k);
                } else {
                    set.insert(k.to_string());
                }
            }
        }
        set.into_iter().collect()
    }
}
