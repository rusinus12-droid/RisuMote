// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! Plugin registry, load/unload, PC sync, custom plugins and args.

#[allow(unused_imports)]
use super::*;

impl PluginAdapter {
    // ---- Helper methods for entry lookup & plugin args ----
    pub(crate) fn get_plugin_entry_from_reg(
        reg: &PluginRegistry,
        name: &str,
    ) -> Option<ResolvedPluginEntry> {
        if let Some(c) = reg.custom_plugins.iter().find(|p| p.name == name) {
            let header = c
                .header
                .clone()
                .unwrap_or_else(|| parse_plugin_header(&c.script, &c.name));
            return Some(ResolvedPluginEntry {
                name: c.name.clone(),
                display_name: if c.display_name.is_empty() {
                    header.display_name.clone()
                } else {
                    c.display_name.clone()
                },
                version: if c.version.is_empty() {
                    header.version.clone()
                } else {
                    c.version.clone()
                },
                filename: c.filename.clone(),
                script: c.script.clone(),
                header,
                source: "custom".to_string(),
                default_enabled: c.default_enabled,
                pc_real_arg: Map::new(),
                pc_enabled: true,
                updated_at: c.updated_at,
            });
        }
        if let Some(p) = reg.pc_plugins.get(name) {
            return Some(ResolvedPluginEntry {
                name: p.name.clone(),
                display_name: p.display_name.clone(),
                version: p.version.clone(),
                filename: format!("{}.js", p.name),
                script: p.script.clone(),
                header: p.header.clone(),
                source: "pc".to_string(),
                default_enabled: false,
                pc_real_arg: p.pc_real_arg.clone(),
                pc_enabled: p.pc_enabled,
                updated_at: p.updated_at,
            });
        }
        None
    }

    pub(crate) fn all_known_entries_from_reg(reg: &PluginRegistry) -> Vec<ResolvedPluginEntry> {
        let mut out = Vec::new();
        let mut seen = HashSet::new();
        for c in &reg.custom_plugins {
            if c.name.is_empty() || !seen.insert(c.name.clone()) {
                continue;
            }
            if let Some(e) = Self::get_plugin_entry_from_reg(reg, &c.name) {
                out.push(e);
            }
        }
        for p_name in &reg.pc_order {
            if !seen.insert(p_name.clone()) {
                continue;
            }
            if let Some(e) = Self::get_plugin_entry_from_reg(reg, p_name) {
                out.push(e);
            }
        }
        for p_name in reg.pc_plugins.keys() {
            if !seen.insert(p_name.clone()) {
                continue;
            }
            if let Some(e) = Self::get_plugin_entry_from_reg(reg, p_name) {
                out.push(e);
            }
        }
        out
    }

    pub(crate) fn is_entry_enabled(
        entry: &ResolvedPluginEntry,
        cfg_map: &Map<String, Value>,
    ) -> bool {
        if let Some(en) = cfg_map
            .get(&entry.name)
            .and_then(|v| v.get("enabled"))
            .and_then(Value::as_bool)
        {
            return en;
        }
        entry.source == "custom" && entry.default_enabled
    }

    pub(crate) fn merge_plugin_args(
        entry: &ResolvedPluginEntry,
        cfg_map: &Map<String, Value>,
    ) -> Map<String, Value> {
        let mut out = Map::new();
        for def in &entry.header.args {
            out.insert(def.key.clone(), def.default_value.clone());
        }
        for (k, v) in &entry.pc_real_arg {
            if !v.is_null() || out.contains_key(k) {
                out.insert(k.clone(), v.clone());
            }
        }
        if let Some(overrides) = cfg_map
            .get(&entry.name)
            .and_then(|v| v.get("argOverrides"))
            .and_then(Value::as_object)
        {
            for (k, v) in overrides {
                if !v.is_null() {
                    out.insert(k.clone(), v.clone());
                }
            }
        }
        out
    }

    pub(crate) async fn get_plugin_display_name(&self, plugin_name: &str) -> String {
        let reg = self.registry.read().await;
        Self::get_plugin_entry_from_reg(&reg, plugin_name)
            .map(|e| e.display_name)
            .unwrap_or_else(|| plugin_name.to_string())
    }

    // ---- Lifecycle: load / unload / reconcile / registry mutations ----
    pub(crate) async fn unload_plugin(&self, name: &str) {
        let _guard = self.lifecycle_lock.lock().await;
        self.unload_plugin_locked(name).await;
    }

    pub(crate) async fn unload_plugin_locked(&self, name: &str) {
        let removed: Option<ActiveHostEntry> = {
            let mut reg = self.registry.write().await;
            reg.active_order.retain(|x| x != name);
            reg.active_hosts.remove(name)
        };
        if let Ok(mut m) = self.metas.write() {
            m.remove(name);
        }
        if let Some(inst) = removed {
            let _ = inst.vm.call_js("runUnloads", json!({}), 5000).await;
            inst.vm.shutdown().await;
        }
        if let Ok(mut st) = self.storage.lock() {
            st.revoke_plugin_object_urls(name);
        }
    }

    pub(crate) async fn load_plugin(&self, name: &str) -> bool {
        let _guard = self.lifecycle_lock.lock().await;
        let entry_opt = {
            let reg = self.registry.read().await;
            Self::get_plugin_entry_from_reg(&reg, name)
        };
        let Some(entry) = entry_opt else {
            return false;
        };
        self.unload_plugin_locked(name).await;
        {
            let mut reg = self.registry.write().await;
            reg.last_errors.remove(name);
        }

        let meta_arc = Arc::new(StdRwLock::new(ActivePluginMeta::default()));
        if let Ok(mut m) = self.metas.write() {
            m.insert(name.to_string(), meta_arc.clone());
        }

        let weak_self = self
            .self_weak
            .read()
            .ok()
            .map(|w| w.clone())
            .unwrap_or_default();
        let dispatcher: Arc<dyn VmHostDispatcher> =
            Arc::new(AdapterVmDispatcher { adapter: weak_self });

        let (init_tx, init_rx) = tokio::sync::oneshot::channel();
        if let Ok(mut w) = self.init_waiters.lock() {
            w.insert(name.to_string(), init_tx);
        }

        let spawned = PluginVmHandle::spawn(
            entry.name.clone(),
            entry.display_name.clone(),
            entry.header.api_version.clone(),
            entry.script.clone(),
            dispatcher,
            self.tokio_handle.clone(),
        )
        .await;

        match spawned {
            Ok(vm) => {
                // Race async init completion up to 800ms, then give tick-0 microtasks/timers a brief flush.
                let _ = tokio::time::timeout(Duration::from_millis(800), init_rx).await;
                if let Ok(mut w) = self.init_waiters.lock() {
                    w.remove(name);
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
                let mut reg = self.registry.write().await;
                reg.active_order.retain(|x| x != name);
                reg.active_order.push(name.to_string());
                reg.active_hosts.insert(
                    name.to_string(),
                    ActiveHostEntry {
                        vm: Arc::new(vm),
                        entry,
                        meta: meta_arc,
                    },
                );
                true
            }
            Err(err_msg) => {
                if let Ok(mut w) = self.init_waiters.lock() {
                    w.remove(name);
                }
                if let Ok(mut m) = self.metas.write() {
                    m.remove(name);
                }
                let mut reg = self.registry.write().await;
                reg.last_errors.insert(name.to_string(), err_msg);
                false
            }
        }
    }

    pub async fn reconcile_enabled_plugins(&self) {
        let cfg_map = self.host.get_backend_plugins_config().await;
        let plan: Vec<(String, bool, bool)> = {
            let reg = self.registry.read().await;
            Self::all_known_entries_from_reg(&reg)
                .into_iter()
                .map(|e| {
                    let want = Self::is_entry_enabled(&e, &cfg_map);
                    let active = reg.active_hosts.contains_key(&e.name);
                    (e.name, want, active)
                })
                .collect()
        };
        for (name, want, active) in plan {
            if want && !active {
                self.load_plugin(&name).await;
            } else if !want && active {
                self.unload_plugin(&name).await;
            }
        }
    }

    pub async fn list_plugins(&self) -> Vec<PluginListItem> {
        let cfg_map = self.host.get_backend_plugins_config().await;
        let reg = self.registry.read().await;
        Self::all_known_entries_from_reg(&reg)
            .into_iter()
            .map(|entry| {
                let inst = reg.active_hosts.get(&entry.name);
                let enabled = Self::is_entry_enabled(&entry, &cfg_map);
                let (ui_items, hooks, has_body_intercepter) = match inst {
                    Some(i) => match i.meta.read() {
                        Ok(m) => (m.ui_items.clone(), m.hooks.clone(), m.has_body_intercepter),
                        Err(_) => (Vec::new(), PluginHooksSummary::default(), false),
                    },
                    None => (Vec::new(), PluginHooksSummary::default(), false),
                };
                PluginListItem {
                    name: entry.name.clone(),
                    display_name: entry.display_name.clone(),
                    version: entry.version.clone(),
                    source: entry.source.clone(),
                    enabled,
                    loaded: inst.is_some(),
                    ui_items,
                    hooks,
                    has_body_intercepter,
                    args_schema: entry.header.args.clone(),
                    arg_values: Self::merge_plugin_args(&entry, &cfg_map),
                    last_error: reg
                        .last_errors
                        .get(&entry.name)
                        .cloned()
                        .unwrap_or_default(),
                    has_script: !entry.script.is_empty(),
                }
            })
            .collect()
    }

    pub async fn has_enabled_plugins(&self) -> bool {
        !self.registry.read().await.active_hosts.is_empty()
    }

    pub async fn has_active_surface_plugins(&self) -> bool {
        self.has_enabled_plugins().await
    }

    pub async fn has_edit_display_handlers(&self) -> bool {
        let reg = self.registry.read().await;
        reg.active_hosts.values().any(|i| {
            i.meta
                .read()
                .map(|m| m.hooks.script_handlers.iter().any(|h| h == "display"))
                .unwrap_or(false)
        })
    }

    pub async fn get_registered_provider_names(&self) -> Vec<(String, String)> {
        let reg = self.registry.read().await;
        let mut out = Vec::new();
        for p_name in &reg.active_order {
            if let Some(inst) = reg.active_hosts.get(p_name) {
                if let Ok(meta) = inst.meta.read() {
                    for prov in &meta.providers {
                        out.push((prov.clone(), p_name.clone()));
                    }
                }
            }
        }
        out
    }

    pub async fn has_providers(&self) -> bool {
        let reg = self.registry.read().await;
        reg.active_hosts.values().any(|i| {
            i.meta
                .read()
                .map(|m| !m.providers.is_empty())
                .unwrap_or(false)
        })
    }

    pub async fn invoke_provider(&self, provider_name: &str, req: Value) -> Result<Value, String> {
        let vm_opt: Option<Arc<PluginVmHandle>> = {
            let reg = self.registry.read().await;
            reg.active_order.iter().find_map(|pn| {
                let inst = reg.active_hosts.get(pn)?;
                let has = inst
                    .meta
                    .read()
                    .map(|m| m.providers.iter().any(|p| p == provider_name))
                    .unwrap_or(false);
                if has {
                    Some(inst.vm.clone())
                } else {
                    None
                }
            })
        };
        let Some(vm) = vm_opt else {
            return Err(format!("Plugin provider '{provider_name}' not found"));
        };
        vm.call_js(
            "invokeProvider",
            json!({ "providerName": provider_name, "req": req }),
            HOOK_TIMEOUT_MS,
        )
        .await
    }

    pub(crate) async fn fetch_pc_plugin_list_for_sync(&self) -> Result<Vec<Value>, String> {
        let meta_res = self
            .host
            .rpc_invoke("db.listPluginsMeta", vec![json!(true)], 30_000)
            .await;
        let meta_list = match meta_res {
            Ok(v) => v,
            Err(err) => {
                if !err.to_ascii_lowercase().contains("unsupported host rpc op") {
                    return Err(err);
                }
                let legacy = self
                    .host
                    .rpc_invoke("db.getPlugins", vec![], 90_000)
                    .await?;
                return Ok(legacy.as_array().cloned().unwrap_or_default());
            }
        };
        let Some(arr) = meta_list.as_array() else {
            return Ok(Vec::new());
        };
        let prev_scripts: HashMap<String, PluginScript> = {
            let reg = self.registry.read().await;
            reg.pc_plugins
                .iter()
                .map(|(k, v)| (k.clone(), v.script.clone()))
                .collect()
        };

        let mut out = Vec::new();
        for meta in arr {
            let p_name = meta.get("name").and_then(Value::as_str).unwrap_or("");
            if p_name.is_empty() || p_name == "risumote" || p_name == "risustand" {
                continue;
            }
            let expected_len = meta
                .get("scriptLen")
                .and_then(Value::as_u64)
                .map(|n| n as usize);
            let expected_sig = meta.get("scriptSig").and_then(Value::as_str).unwrap_or("");

            let reused = prev_scripts.get(p_name).and_then(|prev| {
                let matches_len = expected_len.is_some_and(|el| prev.encode_utf16().count() == el);
                if matches_len
                    && !expected_sig.is_empty()
                    && compute_plugin_script_sig(prev) == expected_sig
                {
                    Some(prev.to_string())
                } else {
                    None
                }
            });

            let script = if let Some(s) = reused {
                s
            } else if expected_len == Some(0) {
                continue;
            } else {
                let mut parts = String::new();
                let mut offset = 0usize;
                let limit_len = expected_len.filter(|&l| l > 0).unwrap_or(usize::MAX);
                while offset < limit_len {
                    let part = self
                        .host
                        .rpc_invoke(
                            "db.getPluginScriptChunk",
                            vec![
                                json!(p_name),
                                json!(offset),
                                json!(PLUGIN_SCRIPT_CHUNK_CHARS),
                            ],
                            30_000,
                        )
                        .await?;
                    let Some(chunk) = part.get("chunk").and_then(Value::as_str) else {
                        break;
                    };
                    if chunk.is_empty() {
                        break;
                    }
                    parts.push_str(chunk);
                    offset += chunk.encode_utf16().count();
                    let eof = part.get("eof").and_then(Value::as_bool).unwrap_or(false);
                    let total_len = part
                        .get("totalLen")
                        .and_then(Value::as_u64)
                        .map(|n| n as usize);
                    if eof || total_len.is_some_and(|tl| offset >= tl) {
                        break;
                    }
                }
                parts
            };

            if script.is_empty() {
                continue;
            }
            let mut full = meta.as_object().cloned().unwrap_or_default();
            full.insert("script".into(), Value::String(script));
            out.push(Value::Object(full));
        }
        Ok(out)
    }

    pub async fn sync_pc_plugins(&self) -> Result<Vec<PluginListItem>, String> {
        if !self.host.is_rpc_connected().await {
            return Ok(self.list_plugins().await);
        }
        let _guard = self.sync_pc_lock.lock().await;
        let raw_list = match self.fetch_pc_plugin_list_for_sync().await {
            Ok(l) => l,
            Err(err) => {
                if err.to_ascii_lowercase().contains("host rpc timeout") {
                    return Err(format!("{err} — 대용량 플러그인 전송이 지연되었거나 PC RisuAI에 DB 권한 허용 팝업이 대기 중일 수 있습니다."));
                }
                return Err(err);
            }
        };

        let mut to_reload: Vec<String> = Vec::new();
        {
            let mut reg = self.registry.write().await;
            let prev_scripts: HashMap<String, PluginScript> = reg
                .pc_plugins
                .iter()
                .map(|(k, v)| (k.clone(), v.script.clone()))
                .collect();
            reg.pc_plugins.clear();
            reg.pc_order.clear();
            for raw in raw_list {
                let raw_name = raw.get("name").and_then(Value::as_str).unwrap_or("");
                let script = raw.get("script").and_then(Value::as_str).unwrap_or("");
                if script.is_empty() || raw_name == "risumote" || raw_name == "risustand" {
                    continue;
                }
                let header = parse_plugin_header(script, raw_name);
                let p_name = if raw_name.is_empty() {
                    header.name.clone()
                } else {
                    raw_name.to_string()
                };
                let display_name = raw
                    .get("displayName")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                    .unwrap_or(&header.display_name)
                    .to_string();
                let version = raw
                    .get("versionOfPlugin")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                    .unwrap_or(&header.version)
                    .to_string();
                let pc_real_arg = raw
                    .get("realArg")
                    .and_then(Value::as_object)
                    .cloned()
                    .unwrap_or_default();
                let pc_enabled = raw.get("enabled").and_then(Value::as_bool) != Some(false);
                if reg.active_hosts.contains_key(&p_name)
                    && prev_scripts.get(&p_name).map(|s| &**s) != Some(script)
                {
                    to_reload.push(p_name.clone());
                }
                reg.pc_order.push(p_name.clone());
                reg.pc_plugins.insert(
                    p_name.clone(),
                    PcPluginEntry {
                        name: p_name,
                        display_name,
                        version,
                        script: script.into(),
                        header,
                        pc_real_arg,
                        pc_enabled,
                        updated_at: now_ms(),
                    },
                );
            }
        }
        for name in to_reload {
            self.load_plugin(&name).await;
        }
        self.reconcile_enabled_plugins().await;
        Ok(self.list_plugins().await)
    }

    pub async fn reload_plugins(&self, target_name: &str) -> Result<Vec<PluginListItem>, String> {
        if self.host.is_rpc_connected().await {
            let _ = self.sync_pc_plugins().await;
        }
        let cfg_map = self.host.get_backend_plugins_config().await;
        let t = target_name.trim();
        if !t.is_empty() {
            let (entry_opt, active) = {
                let reg = self.registry.read().await;
                (
                    Self::get_plugin_entry_from_reg(&reg, t),
                    reg.active_hosts.contains_key(t),
                )
            };
            if let Some(entry) = entry_opt {
                if Self::is_entry_enabled(&entry, &cfg_map) {
                    self.load_plugin(t).await;
                } else if active {
                    self.unload_plugin(t).await;
                }
            }
            return Ok(self.list_plugins().await);
        }
        let entries: Vec<(ResolvedPluginEntry, bool)> = {
            let reg = self.registry.read().await;
            Self::all_known_entries_from_reg(&reg)
                .into_iter()
                .map(|e| {
                    let act = reg.active_hosts.contains_key(&e.name);
                    (e, act)
                })
                .collect()
        };
        for (entry, active) in entries {
            if Self::is_entry_enabled(&entry, &cfg_map) {
                self.load_plugin(&entry.name).await;
            } else if active {
                self.unload_plugin(&entry.name).await;
            }
        }
        Ok(self.list_plugins().await)
    }

    pub async fn add_custom_plugin(
        &self,
        filename: &str,
        script: &str,
        enabled: bool,
    ) -> Result<Vec<PluginListItem>, String> {
        if script.trim().is_empty() {
            return Err("플러그인 스크립트가 비어 있습니다.".to_string());
        }
        let header = parse_plugin_header(script, filename);
        let item_name = header.name.clone();
        let item = CustomPluginEntry {
            name: item_name.clone(),
            display_name: header.display_name.clone(),
            version: header.version.clone(),
            filename: if filename.is_empty() {
                format!("{item_name}.js")
            } else {
                filename.to_string()
            },
            script: script.into(),
            header: Some(header),
            default_enabled: enabled,
            updated_at: now_ms(),
        };
        let snapshot_custom: Vec<CustomPluginEntry> = {
            let mut reg = self.registry.write().await;
            if let Some(existing) = reg.custom_plugins.iter_mut().find(|p| p.name == item_name) {
                *existing = item;
            } else {
                reg.custom_plugins.push(item);
            }
            reg.custom_plugins.clone()
        };
        if let Ok(st) = self.storage.lock() {
            st.save_custom_plugins(&snapshot_custom);
        }
        let pn = item_name.clone();
        self.host
            .update_backend_plugins_config(Box::new(move |cfg_map| {
                let prev_overrides = cfg_map
                    .get(&pn)
                    .and_then(|v| v.get("argOverrides"))
                    .and_then(Value::as_object)
                    .cloned()
                    .unwrap_or_default();
                cfg_map.insert(
                    pn,
                    json!({
                        "enabled": enabled,
                        "argOverrides": prev_overrides,
                    }),
                );
            }))
            .await;

        // If already loaded, reload with updated script; otherwise reconcile
        let was_active = self
            .registry
            .read()
            .await
            .active_hosts
            .contains_key(&item_name);
        if enabled && was_active {
            self.load_plugin(&item_name).await;
        } else {
            self.reconcile_enabled_plugins().await;
        }
        Ok(self.list_plugins().await)
    }

    pub async fn remove_plugin(&self, name: &str) -> Result<Vec<PluginListItem>, String> {
        let n = name.trim();
        let updated_custom: Option<Vec<CustomPluginEntry>> = {
            let mut reg = self.registry.write().await;
            let prev_len = reg.custom_plugins.len();
            reg.custom_plugins.retain(|p| p.name != n);
            reg.last_errors.remove(n);
            if reg.custom_plugins.len() != prev_len {
                Some(reg.custom_plugins.clone())
            } else {
                None
            }
        };
        if let Some(list) = updated_custom {
            if let Ok(st) = self.storage.lock() {
                st.save_custom_plugins(&list);
            }
        }
        self.unload_plugin(n).await;
        let key = n.to_string();
        self.host
            .update_backend_plugins_config(Box::new(move |cfg_map| {
                cfg_map.remove(&key);
            }))
            .await;
        Ok(self.list_plugins().await)
    }

    pub async fn toggle_plugin(
        &self,
        name: &str,
        enabled: bool,
    ) -> Result<Vec<PluginListItem>, String> {
        let n = name.trim();
        let exists = {
            let reg = self.registry.read().await;
            Self::get_plugin_entry_from_reg(&reg, n).is_some()
        };
        if !exists {
            return Err(format!("플러그인 '{n}'을 찾을 수 없습니다."));
        }
        let key = n.to_string();
        self.host
            .update_backend_plugins_config(Box::new(move |cfg_map| {
                let prev_overrides = cfg_map
                    .get(&key)
                    .and_then(|v| v.get("argOverrides"))
                    .and_then(Value::as_object)
                    .cloned()
                    .unwrap_or_default();
                cfg_map.insert(
                    key,
                    json!({
                        "enabled": enabled,
                        "argOverrides": prev_overrides,
                    }),
                );
            }))
            .await;
        if enabled {
            self.load_plugin(n).await;
        } else {
            self.unload_plugin(n).await;
        }
        Ok(self.list_plugins().await)
    }

    pub async fn update_plugin_args(
        &self,
        name: &str,
        next_args: &Map<String, Value>,
    ) -> Result<Vec<PluginListItem>, String> {
        let n = name.trim();
        let entry = {
            let reg = self.registry.read().await;
            Self::get_plugin_entry_from_reg(&reg, n)
        }
        .ok_or_else(|| format!("플러그인 '{n}'을 찾을 수 없습니다."))?;

        let mut coerced = Map::new();
        for (k, v) in next_args {
            if k.is_empty() {
                continue;
            }
            let is_int = entry
                .header
                .args
                .iter()
                .any(|a| a.key == *k && a.arg_type == "int");
            if is_int && !v.is_null() && v.as_str() != Some("") {
                let num = v
                    .as_f64()
                    .or_else(|| v.as_str().and_then(|s| s.parse::<f64>().ok()))
                    .unwrap_or(0.0);
                if num.fract() == 0.0 {
                    coerced.insert(k.clone(), json!(num as i64));
                } else {
                    coerced.insert(k.clone(), json!(num));
                }
            } else {
                coerced.insert(k.clone(), v.clone());
            }
        }
        let key = n.to_string();
        let default_enabled = entry.source == "custom" && entry.default_enabled;
        self.host
            .update_backend_plugins_config(Box::new(move |cfg_map| {
                let prev_enabled = cfg_map
                    .get(&key)
                    .and_then(|v| v.get("enabled"))
                    .and_then(Value::as_bool)
                    .unwrap_or(default_enabled);
                let mut overrides = cfg_map
                    .get(&key)
                    .and_then(|v| v.get("argOverrides"))
                    .and_then(Value::as_object)
                    .cloned()
                    .unwrap_or_default();
                for (k, v) in coerced {
                    overrides.insert(k, v);
                }
                cfg_map.insert(
                    key,
                    json!({
                        "enabled": prev_enabled,
                        "argOverrides": overrides,
                    }),
                );
            }))
            .await;
        Ok(self.list_plugins().await)
    }
}
