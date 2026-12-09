// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! Live backend GUI sessions (open/delta/poll/close).

#[allow(unused_imports)]
use super::*;

impl PluginAdapter {
    pub(crate) fn build_live_gui_payload(
        &self,
        snap: &Value,
    ) -> (Vec<Value>, String, Value, String, String, bool) {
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
        let raw_html = snap.get("html").and_then(Value::as_str).unwrap_or("");
        let html = st.externalize_vm_text(raw_html);
        let root_attrs = snap
            .get("rootAttrs")
            .map(|v| st.externalize_vm_value(v))
            .unwrap_or(Value::Null);
        let styles_rev = Self::compute_styles_rev(&styles);
        let rev = Self::compute_live_gui_rev(&styles, &html, &root_attrs);
        let has_content = !html.trim().is_empty();
        (styles, html, root_attrs, styles_rev, rev, has_content)
    }

    /// Waits until the plugin's container stopped changing and the work it started for this
    /// screen is done, then takes one snapshot. `baseline_pending` is how many host calls were
    /// already running before the interaction (background work that should not hold it up).
    pub(crate) async fn settle_live_gui_dom(
        &self,
        vm: &Arc<PluginVmHandle>,
        wait_for_non_empty: bool,
        max_wait_ms: u64,
        baseline_pending: u64,
        quiet_ms: u64,
    ) -> Result<Value, String> {
        let deadline = now_ms() + max_wait_ms;
        let mut last_seq = None;
        let mut last_change_at = now_ms();
        while let Ok(probe) = vm.call_js("liveProbe", json!({}), 5000).await {
            let now = now_ms();
            let seq = probe.get("seq").and_then(Value::as_u64);
            if seq != last_seq {
                last_seq = seq;
                last_change_at = now;
            }
            let pending = probe.get("pending").and_then(Value::as_u64).unwrap_or(0);
            let has_content = !wait_for_non_empty
                || probe.get("hasContent").and_then(Value::as_bool) == Some(true);
            let settled = pending <= baseline_pending
                && has_content
                && now.saturating_sub(last_change_at) >= quiet_ms;
            if settled || now >= deadline {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10.min(deadline - now))).await;
        }
        vm.call_js("liveSerialize", json!({}), 8000).await
    }

    pub async fn get_live_gui_viewer_srcdoc(
        &self,
        plugin_name: &str,
        theme: &str,
        transparent: bool,
    ) -> Option<Value> {
        let reg = self.registry.read().await;
        let entry = Self::get_plugin_entry_from_reg(&reg, plugin_name)?;
        let srcdoc =
            build_live_gui_viewer_srcdoc(&entry.name, &entry.display_name, theme, transparent);
        Some(json!({
            "plugin": {
                "name": entry.name,
                "displayName": entry.display_name,
                "version": entry.version,
            },
            "srcdoc": srcdoc,
        }))
    }

    pub async fn get_gui_srcdoc(
        &self,
        plugin_name: &str,
        entry_id: &str,
        theme: &str,
    ) -> Option<Value> {
        let (entry, ui_items) = {
            let reg = self.registry.read().await;
            let entry = Self::get_plugin_entry_from_reg(&reg, plugin_name)?;
            let ui_items = reg
                .active_hosts
                .get(plugin_name)
                .and_then(|i| i.meta.read().ok().map(|m| m.ui_items.clone()))
                .unwrap_or_default();
            (entry, ui_items)
        };
        let (web_local, web_session) = {
            let st = self.storage.lock().unwrap_or_else(|e| e.into_inner());
            let wl: Map<String, Value> = st
                .web_local_store
                .iter()
                .map(|(k, v)| (k.clone(), Value::String(v.clone())))
                .collect();
            let ws: Map<String, Value> = st
                .web_session_store
                .iter()
                .map(|(k, v)| (k.clone(), Value::String(v.clone())))
                .collect();
            (wl, ws)
        };
        let srcdoc = build_plugin_gui_srcdoc(
            &entry.name,
            &entry.display_name,
            &entry.script,
            &ui_items,
            entry_id,
            theme,
            &web_local,
            &web_session,
        );
        Some(json!({
            "plugin": {
                "name": entry.name,
                "displayName": entry.display_name,
                "version": entry.version,
            },
            "srcdoc": srcdoc,
        }))
    }

    pub async fn open_live_backend_gui(
        &self,
        plugin_name: &str,
        entry_id: &str,
        attach: bool,
    ) -> Result<Value, String> {
        let p_name = plugin_name.trim().to_string();
        let inst = {
            let reg = self.registry.read().await;
            reg.active_hosts.get(&p_name).cloned()
        }
        .ok_or_else(|| {
            format!("플러그인 '{p_name}'이(가) 백엔드 어댑터에 활성화되어 있지 않습니다.")
        })?;

        let display_name = inst.entry.display_name.clone();
        let ui_items = inst
            .meta
            .read()
            .map(|m| m.ui_items.clone())
            .unwrap_or_default();

        if attach {
            if let Ok(mut meta) = inst.meta.write() {
                meta.live_gui.attached = true;
                meta.live_gui.had_content = false;
                meta.live_gui.active_entry_id.clear();
                meta.live_gui.captured_logs.clear();
                meta.live_gui.capturing_logs = true;
            }
            let _ = inst.vm.call_js("liveAttachState", json!({}), 3000).await;
            // Show whatever the plugin itself opened, as soon as it is visible. Work it still
            // has running reaches the viewer through polling.
            let snap = self
                .settle_live_gui_dom(&inst.vm, true, 1500, u64::MAX, 30)
                .await;
            return Ok(self.finish_live_gui_open(
                &inst,
                snap,
                json!({ "attached": true, "entryId": "", "entryName": "" }),
                String::new(),
            ));
        }

        self.invalidate_read_cache().await;
        let was_open = inst
            .meta
            .read()
            .map(|m| m.live_gui.open || m.live_gui.attached)
            .unwrap_or(false);
        if was_open {
            let _ = self.close_live_backend_gui(&p_name).await;
        }
        let Some(pick) = pick_preferred_plugin_gui_entry(&ui_items, entry_id).cloned() else {
            return Ok(json!({
                "ok": true,
                "pluginName": p_name,
                "displayName": display_name,
                "entryId": "",
                "entryName": "",
                "uiItems": ui_items,
                "styles": [],
                "html": "",
                "rootAttrs": Value::Null,
                "diagnostics": [],
                "rev": Self::compute_live_gui_rev(&[], "", &Value::Null),
                "stylesRev": Self::compute_styles_rev(&[]),
                "hasContent": false,
                "closed": true,
            }));
        };

        if let Ok(mut meta) = inst.meta.write() {
            meta.live_gui.open = true;
            meta.live_gui.attached = false;
            meta.live_gui.had_content = false;
            meta.live_gui.active_entry_id = pick.id.clone();
            meta.live_gui.captured_logs.clear();
            meta.live_gui.capturing_logs = true;
        }

        let run_res = inst
            .vm
            .call_js(
                "liveSnapshotPreOpenAndRunEntry",
                json!({ "entryId": pick.id }),
                12_000,
            )
            .await;
        let baseline = Self::pending_before(&run_res);
        let run_error = match run_res {
            Ok(v) => v
                .get("runError")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
            Err(e) => e,
        };
        let snap = self
            .settle_live_gui_dom(&inst.vm, true, 3500, baseline, 25)
            .await;
        Ok(self.finish_live_gui_open(
            &inst,
            snap,
            json!({ "attached": false, "entryId": pick.id, "entryName": pick.name }),
            run_error,
        ))
    }

    pub(crate) fn pending_before(res: &Result<Value, String>) -> u64 {
        res.as_ref()
            .ok()
            .and_then(|v| v.get("pendingBefore"))
            .and_then(Value::as_u64)
            .unwrap_or(0)
    }

    pub(crate) fn stop_live_gui_log_capture(inst: &ActiveHostEntry) -> Vec<String> {
        match inst.meta.write() {
            Ok(mut meta) => {
                meta.live_gui.capturing_logs = false;
                meta.live_gui.captured_logs.clone()
            }
            Err(_) => Vec::new(),
        }
    }

    pub(crate) fn finish_live_gui_open(
        &self,
        inst: &ActiveHostEntry,
        snap: Result<Value, String>,
        target: Value,
        run_error: String,
    ) -> Value {
        let diagnostics = Self::stop_live_gui_log_capture(inst);
        let (snap, error) = match snap {
            Ok(s) => (s, run_error),
            // The VM is busy: the viewer opens empty and catches up by polling.
            Err(e) if run_error.is_empty() => (json!({ "open": true }), e),
            Err(_) => (json!({ "open": true }), run_error),
        };
        let (styles, html, root_attrs, styles_rev, rev, has_content) =
            self.build_live_gui_payload(&snap);
        let live_open = snap.get("open").and_then(Value::as_bool).unwrap_or(true);
        let open_seq = snap.get("openSeq").and_then(Value::as_u64).unwrap_or(0);
        let ui_items = match inst.meta.write() {
            Ok(mut meta) => {
                meta.live_gui.open = live_open;
                meta.live_gui.open_seq = meta.live_gui.open_seq.max(open_seq);
                meta.live_gui.had_content = has_content;
                meta.ui_items.clone()
            }
            Err(_) => Vec::new(),
        };
        let mut out = json!({
            "ok": true,
            "pluginName": inst.entry.name,
            "displayName": inst.entry.display_name,
            "uiItems": ui_items,
            "styles": styles,
            "html": html,
            "rootAttrs": root_attrs,
            "diagnostics": diagnostics,
            "rev": rev,
            "stylesRev": styles_rev,
            "snapSeq": snap.get("snapSeq"),
            "openSeq": open_seq,
            "hasContent": has_content,
            "closed": !live_open && !has_content,
            "hiddenByPlugin": !live_open,
            "error": error,
            "hostRequests": self.drain_meta_host_requests(&inst.entry.name),
        });
        if let (Some(obj), Value::Object(target)) = (out.as_object_mut(), target) {
            obj.extend(target);
        }
        out
    }

    /// Response to an event or poll, relative to what the viewer says it is showing. Viewers
    /// that do not say get the full screen.
    pub(crate) fn build_live_gui_delta(
        &self,
        inst: &ActiveHostEntry,
        snap: &Value,
        view: &LiveGuiClientView,
        mut extra: Map<String, Value>,
    ) -> Value {
        let (styles, html, root_attrs, styles_rev, rev, has_content) =
            self.build_live_gui_payload(snap);
        let pending = snap.get("pending").and_then(Value::as_u64).unwrap_or(0);
        let (live_open, had_content) = match inst.meta.write() {
            Ok(mut meta) => {
                let live = &mut meta.live_gui;
                live.open = snap
                    .get("open")
                    .and_then(Value::as_bool)
                    .unwrap_or(live.open);
                live.had_content |= has_content;
                (live.open, live.had_content)
            }
            Err(_) => (true, has_content),
        };
        let closed = !live_open || (had_content && !has_content && pending == 0);
        let unchanged = view.rev == rev;
        let styles_unchanged = unchanged || view.styles_rev == styles_rev;
        extra.insert("ok".into(), json!(true));
        extra.insert("unchanged".into(), json!(unchanged));
        extra.insert("stylesUnchanged".into(), json!(styles_unchanged));
        if !styles_unchanged {
            extra.insert("styles".into(), Value::Array(styles));
        }
        if !unchanged {
            extra.insert("html".into(), Value::String(html));
            extra.insert("rootAttrs".into(), root_attrs);
        }
        extra.insert("rev".into(), Value::String(rev));
        extra.insert("stylesRev".into(), Value::String(styles_rev));
        extra.insert(
            "snapSeq".into(),
            snap.get("snapSeq").cloned().unwrap_or(Value::Null),
        );
        extra.insert("hasContent".into(), json!(has_content));
        extra.insert("closed".into(), json!(closed));
        // The plugin called hideContainer() itself, as opposed to merely being empty.
        extra.insert("hiddenByPlugin".into(), json!(!live_open));
        extra.insert(
            "hostRequests".into(),
            Value::Array(self.drain_meta_host_requests(&inst.entry.name)),
        );
        Value::Object(extra)
    }

    /// The VM did not answer in time: keep the viewer as it is and let it poll again.
    pub(crate) fn live_gui_busy_response(
        &self,
        inst: &ActiveHostEntry,
        view: &LiveGuiClientView,
        mut extra: Map<String, Value>,
    ) -> Value {
        let (live_open, had_content, open_seq) = inst
            .meta
            .read()
            .map(|m| (m.live_gui.open, m.live_gui.had_content, m.live_gui.open_seq))
            .unwrap_or((false, false, 0));
        extra.insert("ok".into(), json!(true));
        extra.insert("unchanged".into(), json!(true));
        extra.insert("stylesUnchanged".into(), json!(true));
        extra.insert("busy".into(), json!(true));
        extra.insert("rev".into(), json!(view.rev));
        extra.insert("stylesRev".into(), json!(view.styles_rev));
        extra.insert("hasContent".into(), json!(had_content));
        extra.insert("closed".into(), json!(!live_open));
        extra.insert("hiddenByPlugin".into(), json!(!live_open));
        extra.insert("openSeq".into(), json!(open_seq));
        extra.insert(
            "hostRequests".into(),
            Value::Array(self.drain_meta_host_requests(&inst.entry.name)),
        );
        Value::Object(extra)
    }

    pub(crate) async fn find_active_host(
        &self,
        plugin_name: &str,
    ) -> Result<ActiveHostEntry, String> {
        let p_name = plugin_name.trim();
        let reg = self.registry.read().await;
        reg.active_hosts.get(p_name).cloned().ok_or_else(|| {
            format!("플러그인 '{p_name}'이(가) 백엔드 어댑터에 활성화되어 있지 않습니다.")
        })
    }

    /// Shared tail of event and file dispatch: settle, snapshot, answer.
    pub(crate) async fn respond_after_live_gui_dispatch(
        &self,
        inst: &ActiveHostEntry,
        dispatched: Result<Value, String>,
        max_wait_ms: u64,
        view: &LiveGuiClientView,
    ) -> Value {
        let baseline = Self::pending_before(&dispatched);
        let snap = self
            .settle_live_gui_dom(&inst.vm, false, max_wait_ms, baseline, 18)
            .await;
        let mut extra = Map::new();
        let error = match &dispatched {
            Ok(v) => {
                extra.insert(
                    "matched".into(),
                    json!(v.get("matched").and_then(Value::as_bool) == Some(true)),
                );
                v.get("error").and_then(Value::as_str).unwrap_or("")
            }
            Err(e) => {
                extra.insert("matched".into(), json!(false));
                e.as_str()
            }
        };
        if !error.is_empty() {
            tracing::warn!(plugin = %inst.entry.name, %error, "live GUI event failed");
            extra.insert("error".into(), json!(error));
        }
        extra.insert(
            "diagnostics".into(),
            json!(Self::stop_live_gui_log_capture(inst)),
        );
        match snap {
            Ok(s) => self.build_live_gui_delta(inst, &s, view, extra),
            Err(_) => self.live_gui_busy_response(inst, view, extra),
        }
    }

    pub async fn dispatch_live_backend_gui_event(
        &self,
        opts: LiveGuiEventOptions,
        view: &LiveGuiClientView,
    ) -> Result<Value, String> {
        let inst = self.find_active_host(&opts.plugin_name).await?;
        if let Ok(mut meta) = inst.meta.write() {
            meta.live_gui.captured_logs.clear();
            meta.live_gui.capturing_logs = true;
        }
        let args = serde_json::to_value(&opts).map_err(|e| e.to_string())?;
        let res = inst.vm.call_js("liveDispatchEvent", args, 8000).await;
        Ok(self
            .respond_after_live_gui_dispatch(&inst, res, 900, view)
            .await)
    }

    pub async fn set_live_gui_files(
        &self,
        plugin_name: &str,
        node_id: u64,
        files: Vec<LiveGuiFileInput>,
        view: &LiveGuiClientView,
    ) -> Result<Value, String> {
        let inst = self.find_active_host(plugin_name).await?;

        let mut total_bytes = 0usize;
        for f in files.iter().take(LIVE_GUI_FILES_MAX_COUNT) {
            total_bytes += f.data_b64.len() / 4 * 3;
            if total_bytes > LIVE_GUI_FILES_MAX_BYTES {
                return Err(format!(
                    "선택한 파일이 너무 큽니다 (최대 {}MB).",
                    LIVE_GUI_FILES_MAX_BYTES / 1024 / 1024
                ));
            }
        }

        let sliced: Vec<Value> = files
            .into_iter()
            .take(LIVE_GUI_FILES_MAX_COUNT)
            .map(|f| {
                json!({
                    "name": f.name.chars().take(255).collect::<String>(),
                    "type": f.r#type.chars().take(120).collect::<String>(),
                    "lastModified": if f.last_modified > 0 { f.last_modified } else { now_ms() },
                    "dataB64": f.data_b64,
                })
            })
            .collect();

        if let Ok(mut meta) = inst.meta.write() {
            meta.live_gui.captured_logs.clear();
            meta.live_gui.capturing_logs = true;
        }
        let res = inst
            .vm
            .call_js(
                "liveDispatchFiles",
                json!({ "nodeId": node_id, "files": sliced }),
                15_000,
            )
            .await;
        Ok(self
            .respond_after_live_gui_dispatch(&inst, res, 1500, view)
            .await)
    }

    pub async fn poll_live_backend_gui(
        &self,
        plugin_name: &str,
        view: &LiveGuiClientView,
    ) -> Value {
        let Ok(inst) = self.find_active_host(plugin_name).await else {
            return json!({ "ok": false, "closed": true });
        };
        match inst.vm.call_js("liveSerialize", json!({}), 5000).await {
            Ok(snap) => {
                let mut extra = Map::new();
                extra.insert(
                    "openSeq".into(),
                    json!(snap.get("openSeq").and_then(Value::as_u64).unwrap_or(0)),
                );
                self.build_live_gui_delta(&inst, &snap, view, extra)
            }
            Err(_) => self.live_gui_busy_response(&inst, view, Map::new()),
        }
    }

    pub async fn close_live_backend_gui(&self, plugin_name: &str) -> Value {
        let p_name = plugin_name.trim().to_string();
        let inst_opt = {
            let reg = self.registry.read().await;
            reg.active_hosts.get(&p_name).cloned()
        };
        let Some(inst) = inst_opt else {
            return json!({ "ok": false });
        };
        let (attached, open) = inst
            .meta
            .read()
            .map(|m| (m.live_gui.attached, m.live_gui.open))
            .unwrap_or((false, false));

        if attached {
            if open {
                // Ask the plugin to close itself: Escape first, then its own close button.
                for (step, max_wait_ms) in [
                    ("liveCloseAttachedEscape", 300),
                    ("liveCloseAttachedClick", 400),
                ] {
                    let _ = inst.vm.call_js(step, json!({}), 3000).await;
                    let _ = self
                        .settle_live_gui_dom(&inst.vm, false, max_wait_ms, 0, 20)
                        .await;
                    if !inst.meta.read().map(|m| m.live_gui.open).unwrap_or(false) {
                        break;
                    }
                }
            }
            let _ = inst
                .vm
                .call_js("liveCloseFinish", json!({ "attached": true }), 3000)
                .await;
            if let Ok(mut meta) = inst.meta.write() {
                meta.live_gui.open = false;
                meta.live_gui.attached = false;
                meta.live_gui.had_content = false;
                meta.live_gui.active_entry_id.clear();
            }
            return json!({ "ok": true, "attached": true });
        }

        let _ = inst
            .vm
            .call_js("liveCloseFinish", json!({ "attached": false }), 3000)
            .await;
        if let Ok(mut meta) = inst.meta.write() {
            meta.live_gui.open = false;
            meta.live_gui.attached = false;
            meta.live_gui.had_content = false;
            meta.live_gui.active_entry_id.clear();
        }
        json!({ "ok": true })
    }

    pub fn read_vm_object_url(&self, id: &str) -> Option<VmBlobEntry> {
        let mut entry = self
            .storage
            .lock()
            .ok()
            .and_then(|st| st.vm_object_url_ids.get(id).cloned())?;
        let low = entry.mime.trim().to_ascii_lowercase();
        if low.is_empty() || low == "application/octet-stream" {
            entry.mime = detect_image_mime_from_buf(&entry.bytes).to_string();
        } else {
            entry.mime = low;
        }
        Some(entry)
    }

    pub fn read_vm_download(&self, id: &str) -> Option<VmDownloadEntry> {
        self.storage
            .lock()
            .ok()
            .and_then(|mut st| st.read_vm_download(id))
    }

    pub async fn drain_plugin_host_requests(&self, plugin_name: &str) -> Vec<Value> {
        self.drain_meta_host_requests(plugin_name.trim())
    }

    pub async fn drain_all_host_requests(&self) -> Vec<Value> {
        let names: Vec<String> = self.registry.read().await.active_order.clone();
        let mut out = Vec::new();
        for name in names {
            out.extend(self.drain_meta_host_requests(&name));
        }
        out
    }
}
