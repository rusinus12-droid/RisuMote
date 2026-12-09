// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! Disk persistence for custom plugins, storage and runtime ledger.

#[allow(unused_imports)]
use super::*;

impl PluginStorageState {
    pub fn load_custom_plugins(&self) -> Vec<CustomPluginEntry> {
        if self.persist_disabled {
            return Vec::new();
        }
        let Some(ref path) = self.plugins_path else {
            return Vec::new();
        };
        let read_path = resolve_read_file(path);
        if !read_path.exists() {
            return Vec::new();
        }
        let Ok(raw) = fs::read_to_string(&read_path) else {
            return Vec::new();
        };
        let parsed_arr = match serde_json::from_str::<Value>(&raw) {
            Ok(Value::Array(arr)) => arr,
            Ok(_) => {
                tracing::warn!(path = %path.display(), "custom plugins JSON is not an array");
                return Vec::new();
            }
            Err(e) => {
                tracing::warn!(error = %e, path = %path.display(), "parse custom plugins failed");
                return Vec::new();
            }
        };
        let mut out = Vec::new();
        for (idx, item) in parsed_arr.into_iter().enumerate() {
            if !item.is_object() {
                continue;
            }
            match serde_json::from_value::<CustomPluginEntry>(item) {
                Ok(mut p) => {
                    if p.name.is_empty() {
                        continue;
                    }
                    if p.header.is_none() {
                        p.header = Some(parse_plugin_header(&p.script, &p.name));
                    }
                    out.push(p);
                }
                Err(e) => {
                    tracing::warn!(index = idx, error = %e, path = %path.display(), "skip malformed custom plugin entry");
                }
            }
        }
        out
    }

    pub fn save_custom_plugins(&self, plugins: &[CustomPluginEntry]) {
        if self.persist_disabled {
            return;
        }
        let Some(ref path) = self.plugins_path else {
            return;
        };
        if let Ok(text) = serde_json::to_string_pretty(plugins) {
            if let Err(e) = write_atomic_private(path, text.as_bytes()) {
                tracing::warn!(error = %e, path = %path.display(), "save custom plugins failed");
            }
        }
    }

    pub(crate) fn load_storage_from_disk(&mut self) {
        if self.persist_disabled {
            return;
        }
        let Some(ref path) = self.storage_path else {
            return;
        };
        let read_path = resolve_read_file(path);
        if !read_path.exists() {
            return;
        }
        let Ok(raw) = fs::read_to_string(&read_path) else {
            return;
        };
        let Ok(parsed) = serde_json::from_str::<Value>(&raw) else {
            return;
        };
        let Some(obj) = parsed.as_object() else {
            return;
        };
        if let Some(m) = obj.get("webLocal").and_then(Value::as_object) {
            for (k, v) in m {
                self.web_local_store
                    .insert(k.clone(), value_to_plain_str(v));
            }
        }
        if let Some(m) = obj.get("fallbackPluginStore").and_then(Value::as_object) {
            for (k, v) in m {
                let s = v.as_str().unwrap_or("null").to_string();
                self.fallback_plugin_store.insert(k.clone(), s);
            }
        }
        if let Some(m) = obj.get("fallbackSafeLocal").and_then(Value::as_object) {
            for (k, v) in m {
                self.fallback_safe_local
                    .insert(k.clone(), value_to_plain_str(v));
            }
        }
        if let Some(m) = obj.get("fallbackLocalPlugin").and_then(Value::as_object) {
            for (k, v) in m {
                self.fallback_local_plugin.insert(k.clone(), v.clone());
            }
        }
        if let Some(arr) = obj.get("dirtyStoreOps").and_then(Value::as_array) {
            for item in arr {
                if let Ok(op) = serde_json::from_value::<DirtyStoreOp>(item.clone()) {
                    let dk = format!("{}\0{}", op.store_kind, op.key);
                    self.insert_dirty_op(dk, op);
                }
            }
        }
    }

    pub fn serialize_storage_json(&mut self) -> Option<String> {
        if self.persist_disabled || !self.storage_dirty || self.storage_path.is_none() {
            return None;
        }
        self.storage_dirty = false;
        let dirty_arr: Vec<&DirtyStoreOp> = self
            .dirty_store_order
            .iter()
            .filter_map(|dk| self.dirty_store_ops.get(dk))
            .collect();
        let val = json!({
            "version": 1,
            "webLocal": self.web_local_store,
            "fallbackPluginStore": self.fallback_plugin_store,
            "fallbackSafeLocal": self.fallback_safe_local,
            "fallbackLocalPlugin": self.fallback_local_plugin,
            "dirtyStoreOps": dirty_arr,
        });
        serde_json::to_string_pretty(&val).ok()
    }

    pub fn save_storage_now(&mut self) {
        let Some(ref path) = self.storage_path.clone() else {
            return;
        };
        if let Some(text) = self.serialize_storage_json() {
            if let Err(e) = write_atomic_private(path, text.as_bytes()) {
                tracing::warn!(error = %e, path = %path.display(), "save plugin storage failed");
            }
        }
    }

    pub(crate) fn load_ledger_from_disk(&mut self) {
        if self.persist_disabled {
            return;
        }
        let Some(ref path) = self.ledger_path else {
            return;
        };
        let read_path = resolve_read_file(path);
        if !read_path.exists() {
            return;
        }
        let Ok(raw) = fs::read_to_string(&read_path) else {
            return;
        };
        let Ok(parsed) = serde_json::from_str::<Value>(&raw) else {
            return;
        };
        let Some(obj) = parsed.as_object() else {
            return;
        };
        let mut max_id = obj
            .get("runtimeRecallSeq")
            .and_then(Value::as_u64)
            .unwrap_or(0);
        if let Some(plugins) = obj.get("plugins").and_then(Value::as_object) {
            for (p_name, raw_rec) in plugins {
                if p_name.is_empty() || !raw_rec.is_object() {
                    continue;
                }
                match serde_json::from_value::<RuntimeLedgerRecord>(raw_rec.clone()) {
                    Ok(mut rec) => {
                        rec.plugin_name = p_name.clone();
                        if rec.history.len() > 12 {
                            let start = rec.history.len() - 12;
                            rec.history.drain(..start);
                        }
                        if rec.recent_storage_keys.len() > 24 {
                            rec.recent_storage_keys.truncate(24);
                        }
                        for h in &rec.history {
                            if let Some(id) = h.get("id").and_then(Value::as_u64) {
                                if id > max_id {
                                    max_id = id;
                                }
                            }
                        }
                        self.runtime_ledger.insert(p_name.clone(), rec);
                    }
                    Err(e) => {
                        tracing::warn!(plugin = %p_name, error = %e, "skip malformed plugin ledger record");
                    }
                }
            }
        }
        if max_id > self.runtime_recall_seq {
            self.runtime_recall_seq = max_id;
        }
    }

    pub fn serialize_ledger_json(&mut self) -> Option<String> {
        if self.persist_disabled || !self.ledger_dirty || self.ledger_path.is_none() {
            return None;
        }
        self.ledger_dirty = false;
        let mut plugins_map = Map::new();
        for (p_name, rec) in &self.runtime_ledger {
            if p_name.is_empty() {
                continue;
            }
            let mut copy = rec.clone();
            if copy.history.len() > 12 {
                let start = copy.history.len() - 12;
                copy.history.drain(..start);
            }
            if copy.recent_storage_keys.len() > 24 {
                copy.recent_storage_keys.truncate(24);
            }
            if let Ok(v) = serde_json::to_value(copy) {
                plugins_map.insert(p_name.clone(), v);
            }
        }
        let val = json!({
            "version": 1,
            "runtimeRecallSeq": self.runtime_recall_seq,
            "plugins": plugins_map,
        });
        serde_json::to_string_pretty(&val).ok()
    }

    pub fn save_ledger_now(&mut self) {
        let Some(ref path) = self.ledger_path.clone() else {
            return;
        };
        if let Some(text) = self.serialize_ledger_json() {
            if let Err(e) = write_atomic_private(path, text.as_bytes()) {
                tracing::warn!(error = %e, path = %path.display(), "save plugin ledger failed");
            }
        }
    }

    pub fn ensure_ledger_mut(&mut self, plugin_name: &str) -> &mut RuntimeLedgerRecord {
        self.runtime_ledger
            .entry(plugin_name.to_string())
            .or_insert_with(|| RuntimeLedgerRecord::new(plugin_name))
    }

    pub fn record_storage_event(
        &mut self,
        plugin_name: &str,
        op: &str,
        store_kind: &str,
        key: &str,
        ok: bool,
        error: &str,
    ) {
        let p_name = plugin_name.trim();
        if p_name.is_empty() {
            return;
        }
        let rec = self.ensure_ledger_mut(p_name);
        if op == "read" {
            rec.storage_reads += 1;
            return;
        }
        if op == "write" {
            if ok {
                rec.storage_writes += 1;
                rec.last_storage_write_at = now_ms();
            } else {
                rec.storage_errors += 1;
                rec.last_storage_error = error.chars().take(240).collect();
            }
            if !key.is_empty() {
                let tag: String = format!("{store_kind}:{key}").chars().take(120).collect();
                rec.recent_storage_keys.retain(|x| x != &tag);
                rec.recent_storage_keys.insert(0, tag);
                rec.recent_storage_keys.truncate(24);
            }
            self.ledger_dirty = true;
        }
    }
}

pub fn schedule_debounced_save(
    storage: Arc<std::sync::Mutex<PluginStorageState>>,
    pending_flag: Arc<AtomicBool>,
    is_ledger: bool,
    delay_ms: u64,
    handle: &tokio::runtime::Handle,
) {
    if pending_flag.swap(true, Ordering::SeqCst) {
        return;
    }
    handle.spawn(async move {
        tokio::time::sleep(std::time::Duration::from_millis(delay_ms)).await;
        pending_flag.store(false, Ordering::SeqCst);
        let serialized: Option<(PathBuf, String)> = {
            if let Ok(mut st) = storage.lock() {
                if is_ledger {
                    st.ledger_path
                        .clone()
                        .and_then(|p| st.serialize_ledger_json().map(|t| (p, t)))
                } else {
                    st.storage_path
                        .clone()
                        .and_then(|p| st.serialize_storage_json().map(|t| (p, t)))
                }
            } else {
                None
            }
        };
        if let Some((path, text)) = serialized {
            if let Err(e) = write_atomic_private(&path, text.as_bytes()) {
                tracing::warn!(error = %e, path = %path.display(), "debounced plugin save failed");
            }
        }
    });
}
