// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! RisuMote embedded QuickJS-NG (`rquickjs`) plugin adapter (Phase 6).

pub mod adapter;
pub mod gui_templates;
pub mod header;
pub mod storage;
pub mod types;
pub mod vm;

pub use adapter::PluginAdapter;
pub use gui_templates::{build_live_gui_viewer_srcdoc, build_plugin_gui_srcdoc};
pub use header::{
    check_url_allowed, compute_plugin_script_sig, diff_plugin_prompt_injection,
    is_gui_instance_lock_key, parse_plugin_header, pick_preferred_plugin_gui_entry,
    resolve_last_user_preview, URL_BLACKLIST,
};
pub use types::{
    BoxFuture, LiveGuiClientView, LiveGuiEventOptions, LiveGuiFileInput, PluginAdapterOptions,
    PluginArgDef, PluginHeader, PluginHooksSummary, PluginHost, PluginListItem, PluginTurnContext,
    PluginUiItem, RootWidgetClickOptions, RootWidgetDragOptions, SurfaceActionOptions, VmBlobEntry,
    VmDownloadEntry,
};

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Map, Value};
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex};

    struct MockHost {
        rpc_connected: Mutex<bool>,
        rpc_delay_ms: Mutex<u64>,
        rpc_store: Mutex<HashMap<String, Value>>,
        rpc_log: Mutex<Vec<(String, Vec<Value>)>>,
        cfg_map: Mutex<Map<String, Value>>,
        snap: Mutex<Option<Value>>,
    }

    impl MockHost {
        fn new(rpc_connected: bool) -> Arc<Self> {
            Arc::new(Self {
                rpc_connected: Mutex::new(rpc_connected),
                rpc_delay_ms: Mutex::new(0),
                rpc_store: Mutex::new(HashMap::new()),
                rpc_log: Mutex::new(Vec::new()),
                cfg_map: Mutex::new(Map::new()),
                snap: Mutex::new(Some(json!({
                    "charIndex": 0,
                    "chatIndex": 0,
                    "charName": "Araya",
                    "chatUuid": "chat-1",
                    "charContext": {
                        "name": "Araya",
                        "personaName": "User",
                        "desc": "Bot desc"
                    },
                    "messages": [
                        { "index": 0, "role": "char", "raw": "Hello traveler", "html": "Hello traveler", "chatId": "m-0" }
                    ],
                    "chatVariables": { "mood": "happy" }
                }))),
            })
        }
    }

    impl PluginHost for MockHost {
        fn is_rpc_connected(&self) -> BoxFuture<'_, bool> {
            let v = *self.rpc_connected.lock().unwrap();
            Box::pin(async move { v })
        }

        fn rpc_invoke(
            &self,
            method: &str,
            args: Vec<Value>,
            _timeout_ms: u64,
        ) -> BoxFuture<'_, Result<Value, String>> {
            self.rpc_log
                .lock()
                .unwrap()
                .push((method.to_string(), args.clone()));
            let out: Result<Value, String> = if let Some((kind, op)) = method.split_once('.') {
                match op {
                    "getItem" => {
                        let k = args.first().and_then(Value::as_str).unwrap_or("");
                        let store = self.rpc_store.lock().unwrap();
                        Ok(store
                            .get(&format!("{kind}:{k}"))
                            .cloned()
                            .unwrap_or(Value::Null))
                    }
                    "getMany" => {
                        let store = self.rpc_store.lock().unwrap();
                        let mut res = Map::new();
                        if let Some(arr) = args.first().and_then(Value::as_array) {
                            for kv in arr {
                                if let Some(k) = kv.as_str() {
                                    res.insert(
                                        k.to_string(),
                                        store
                                            .get(&format!("{kind}:{k}"))
                                            .cloned()
                                            .unwrap_or(Value::Null),
                                    );
                                }
                            }
                        }
                        Ok(Value::Object(res))
                    }
                    "setItem" => {
                        let k = args.first().and_then(Value::as_str).unwrap_or("");
                        let v = args.get(1).cloned().unwrap_or(Value::Null);
                        self.rpc_store
                            .lock()
                            .unwrap()
                            .insert(format!("{kind}:{k}"), v);
                        Ok(Value::Bool(true))
                    }
                    "removeItem" => {
                        let k = args.first().and_then(Value::as_str).unwrap_or("");
                        self.rpc_store
                            .lock()
                            .unwrap()
                            .remove(&format!("{kind}:{k}"));
                        Ok(Value::Bool(true))
                    }
                    "keys" => {
                        let prefix = format!("{kind}:");
                        let keys: Vec<Value> = self
                            .rpc_store
                            .lock()
                            .unwrap()
                            .keys()
                            .filter_map(|k| {
                                k.strip_prefix(&prefix)
                                    .map(|s| Value::String(s.to_string()))
                            })
                            .collect();
                        Ok(Value::Array(keys))
                    }
                    "clear" => {
                        let prefix = format!("{kind}:");
                        self.rpc_store
                            .lock()
                            .unwrap()
                            .retain(|k, _| !k.starts_with(&prefix));
                        Ok(Value::Bool(true))
                    }
                    "getDatabase" => {
                        let store = self.rpc_store.lock().unwrap();
                        Ok(store
                            .get("db:getDatabase")
                            .cloned()
                            .unwrap_or_else(|| json!({ "characters": [] })))
                    }
                    _ => Ok(Value::Null),
                }
            } else {
                Ok(Value::Null)
            };
            let delay = *self.rpc_delay_ms.lock().unwrap();
            Box::pin(async move {
                if delay > 0 {
                    tokio::time::sleep(std::time::Duration::from_millis(delay)).await;
                }
                out
            })
        }

        fn get_backend_plugins_config(&self) -> BoxFuture<'_, Map<String, Value>> {
            let m = self.cfg_map.lock().unwrap().clone();
            Box::pin(async move { m })
        }

        fn update_backend_plugins_config(
            &self,
            updater: Box<dyn FnOnce(&mut Map<String, Value>) + Send>,
        ) -> BoxFuture<'_, ()> {
            let mut m = self.cfg_map.lock().unwrap();
            updater(&mut m);
            Box::pin(async {})
        }

        fn get_fallback_snapshot(&self) -> BoxFuture<'_, Option<Value>> {
            let s = self.snap.lock().unwrap().clone();
            Box::pin(async move { s })
        }

        fn run_llm(&self, req: Value, plugin_name: &str) -> BoxFuture<'_, Value> {
            let p = plugin_name.to_string();
            Box::pin(async move {
                json!({
                    "type": "success",
                    "result": format!("llm-for-{p}:{}", req.get("mode").and_then(Value::as_str).unwrap_or("model"))
                })
            })
        }

        fn eval_cbs(&self, src: &str, _ctx: Value) -> String {
            src.to_string()
        }

        fn begin_activity(&self, _payload: Value) -> BoxFuture<'_, Option<String>> {
            Box::pin(async { None })
        }

        fn update_activity(&self, _id: &str, _phase: &str) -> BoxFuture<'_, ()> {
            Box::pin(async {})
        }

        fn end_activity(&self, _id: Option<String>) -> BoxFuture<'_, ()> {
            Box::pin(async {})
        }

        fn on_surface_mutated(&self, _plugin_name: &str) -> BoxFuture<'_, ()> {
            Box::pin(async {})
        }

        fn on_db_mutated(
            &self,
            _char_index: isize,
            _chat_index: Option<isize>,
            _char_obj: Option<Value>,
            _chat_obj: Option<Value>,
        ) -> BoxFuture<'_, ()> {
            Box::pin(async {})
        }
    }

    #[test]
    fn header_parse_blacklist_and_script_sig() {
        let src = r#"
//@name my-test-plugin
//@display-name My Test Plugin
//@api 3.0
//@version 1.2.3
//@allowed-ipc peer-a, peer-b
//@arg ns::limit int Max memories
//@arg endpoint string Leave blank uses http://localhost:8080
console.log('hi');
"#;
        let h = parse_plugin_header(src, "fallback.js");
        assert_eq!(h.name, "my-test-plugin");
        assert_eq!(h.display_name, "My Test Plugin");
        assert_eq!(h.api_version, "3.0");
        assert_eq!(h.version, "1.2.3");
        assert_eq!(h.allowed_ipc, vec!["peer-a", "peer-b"]);
        assert_eq!(h.args.len(), 2);
        assert_eq!(h.args[0].key, "limit");
        assert_eq!(h.args[0].arg_type, "int");
        assert_eq!(h.args[1].key, "endpoint");
        assert_eq!(
            h.args[1].placeholder.as_deref(),
            Some("http://localhost:8080")
        );

        assert!(check_url_allowed("https://api.openai.com/v1/chat").is_ok());
        assert!(check_url_allowed("https://risuai.xyz/api").is_err());
        assert!(check_url_allowed("https://sub.sionyw.com/x").is_err());
        assert!(check_url_allowed("file:///etc/passwd").is_err());

        let sig = compute_plugin_script_sig("hello world");
        assert!(sig.starts_with("11:"));
        assert!(is_gui_instance_lock_key("asset_maid:v1:active-instance"));
        assert!(!is_gui_instance_lock_key("asset_maid:v1:settings"));
    }

    #[test]
    fn prompt_injection_diff_added_modified_and_stripped() {
        let before = vec![
            json!({ "role": "system", "content": "Base system prompt" }),
            json!({ "role": "user", "content": "Hello" }),
        ];
        let after = vec![
            json!({ "role": "system", "content": "Base system prompt\n[MEMORY]\nHero met Aria." }),
            json!({ "role": "system", "content": "Extra injected block" }),
            json!({ "role": "user", "content": "Hello" }),
        ];
        let diff = diff_plugin_prompt_injection(&before, &after);
        assert!(diff.changed);
        assert_eq!(diff.injected_count, 2);
        assert_eq!(diff.injected_blocks[0].kind, "modified");
        assert!(diff.injected_blocks[0].text.contains("Hero met Aria."));
        assert_eq!(diff.injected_blocks[1].kind, "added");
    }

    #[tokio::test]
    async fn quickjs_hooks_pipeline_provider_and_recall() {
        let host = MockHost::new(false);
        let adapter = PluginAdapter::new(
            host.clone(),
            PluginAdapterOptions {
                persist_disabled: true,
                ..Default::default()
            },
        );

        let script = r#"
//@name hook-suite
//@display-name Hook Suite
//@api 3.0
//@version 1.0.0
//@arg threshold int Threshold
(async () => {
  await risuai.addRisuScriptHandler('input', (s) => s + ' [in]');
  await risuai.addRisuReplacer('beforeRequest', async (msgs, mode) => {
    await risuai.pluginStorage.setItem('lastMode', mode);
    return [...msgs, { role: 'system', content: 'InjectedMemory' }];
  });
  await risuai.registerBodyIntercepter(async (body, type) => {
    body.interceptedBy = 'hook-suite:' + type;
    return body;
  });
  await risuai.addRisuReplacer('afterRequest', async (txt) => txt + ' [after]');
  await risuai.addRisuScriptHandler('display', (txt) => txt.replace('Raw', 'Displayed'));
  await risuai.addRisuChatListener('output', async (ev) => {
    await risuai.pluginStorage.setItem('sawOutputMsg', ev.messageIndex);
  });
  await risuai.addProvider('MockCustomProv', async (req) => ({
    success: true,
    content: 'prov:' + (req.messages ? req.messages.length : 0),
  }), {});
})();
"#;
        let list = adapter
            .add_custom_plugin("hook-suite.js", script, true)
            .await
            .expect("add plugin");
        assert_eq!(list.len(), 1);
        assert!(list[0].loaded);
        assert!(list[0].has_body_intercepter);

        adapter.prepare_turn(0, 0).await;
        let edited_in = adapter.run_edit_input("Hi").await;
        assert_eq!(edited_in, "Hi [in]");

        let msgs = adapter
            .run_before_request(vec![json!({ "role": "user", "content": "Hi" })], "model")
            .await;
        assert_eq!(msgs.len(), 2);
        assert_eq!(msgs[1]["content"], "InjectedMemory");

        let body = adapter
            .run_body_intercepters(json!({ "messages": msgs }), "openai")
            .await;
        assert_eq!(body["interceptedBy"], "hook-suite:openai");

        let after_out = adapter.run_after_request("Answer", "model").await;
        assert_eq!(after_out, "Answer [after]");

        assert!(adapter.has_edit_display_handlers().await);
        let disp_out = adapter.run_edit_display("Raw text").await;
        assert_eq!(disp_out, "Displayed text");

        adapter.dispatch_chat_output(0, 0, 2).await;
        adapter.end_turn(false).await;

        let saw = adapter
            .handle_gui_rpc(
                "hook-suite",
                "pluginStorage.getItem",
                vec![json!("sawOutputMsg")],
                "",
            )
            .await
            .unwrap();
        assert_eq!(saw, json!(2));

        let prov_res = adapter
            .invoke_provider(
                "MockCustomProv",
                json!({ "messages": [{ "role": "user", "content": "x" }] }),
            )
            .await
            .unwrap();
        assert_eq!(prov_res["content"], "prov:1");

        let recall = adapter.get_plugin_runtime_recall("hook-suite", "").await;
        assert_eq!(recall["beforeRequestRuns"], 1);
        assert_eq!(recall["bodyIntercepterRuns"], 1);
        assert_eq!(recall["afterRequestRuns"], 1);
        assert_eq!(recall["outputRuns"], 1);
        assert_eq!(recall["history"][0]["totalInjectedChars"], 14);

        adapter.dispose().await;
    }

    #[tokio::test]
    async fn quickjs_storage_dirty_replay_and_gui_overlay() {
        let host = MockHost::new(false);
        let adapter = PluginAdapter::new(
            host.clone(),
            PluginAdapterOptions {
                persist_disabled: true,
                ..Default::default()
            },
        );
        adapter
            .add_custom_plugin(
                "overlay-test.js",
                "//@name overlay-test\n//@api 3.0\n",
                true,
            )
            .await
            .unwrap();

        // While offline, write a shared setting AND a lock key via GUI instance 1
        adapter
            .handle_gui_rpc(
                "overlay-test",
                "pluginStorage.setItem",
                vec![json!("theme"), json!("dark")],
                "gui-1",
            )
            .await
            .unwrap();
        adapter
            .handle_gui_rpc(
                "overlay-test",
                "pluginStorage.setItem",
                vec![json!("active-instance"), json!("gui-claim")],
                "gui-1",
            )
            .await
            .unwrap();

        // Backend VM copy (no guiInstanceId) does not see gui-1's instance lock claim
        let vm_lock = adapter
            .handle_gui_rpc(
                "overlay-test",
                "pluginStorage.getItem",
                vec![json!("active-instance")],
                "",
            )
            .await
            .unwrap();
        assert!(vm_lock.is_null());

        let g1_lock = adapter
            .handle_gui_rpc(
                "overlay-test",
                "pluginStorage.getItem",
                vec![json!("active-instance")],
                "gui-1",
            )
            .await
            .unwrap();
        assert_eq!(g1_lock, json!("gui-claim"));

        // Connect PC RPC and flush dirty store ops
        *host.rpc_connected.lock().unwrap() = true;
        let (flushed, rem) = adapter.flush_dirty_store_ops().await;
        assert_eq!(flushed, 1);
        assert_eq!(rem, 0);
        assert_eq!(
            host.rpc_store.lock().unwrap().get("pluginStorage:theme"),
            Some(&json!("dark"))
        );
        assert!(!host
            .rpc_store
            .lock()
            .unwrap()
            .contains_key("pluginStorage:active-instance"));

        // Batch coalesce test
        let batch = adapter
            .handle_gui_rpc_batch(
                "overlay-test",
                vec![
                    json!({ "reqId": "1", "method": "pluginStorage.getItem", "args": ["theme"] }),
                    json!({ "reqId": "2", "method": "pluginStorage.getItem", "args": ["missing"] }),
                ],
                "gui-1",
            )
            .await;
        assert_eq!(batch.len(), 2);
        assert_eq!(batch[0]["value"], json!("dark"));
        assert!(batch[1]["value"].is_null());

        adapter.dispose().await;
    }

    #[tokio::test]
    async fn quickjs_dom_live_gui_blob_crypto_ipc_and_timeout_guard() {
        let host = MockHost::new(false);
        let adapter = PluginAdapter::new(
            host.clone(),
            PluginAdapterOptions {
                persist_disabled: true,
                ..Default::default()
            },
        );

        let gui_plugin = r#"
//@name live-ui-test
//@display-name Live UI
//@api 3.0
//@allowed-ipc peer-ok
(async () => {
  await risuai.registerSetting('Main UI', async () => {
    const doc = document;
    const btn = doc.createElement('button');
    btn.id = 'btn-click';
    btn.textContent = 'ClickMe';
    const img = doc.createElement('img');
    const blob = new Blob([new Uint8Array([0x89, 0x50, 0x4E, 0x47, 13, 10, 26, 10, 0, 0, 0, 1])], { type: 'image/png' });
    const blobUrl = URL.createObjectURL(blob);
    img.src = blobUrl;
    const digestBuf = await crypto.subtle.digest('SHA-256', new TextEncoder().encode('abc'));
    btn.setAttribute('data-sha', String(new Uint8Array(digestBuf)[0]));
    btn.addEventListener('click', () => {
      btn.textContent = 'Clicked!';
    });
    const wrap = doc.createElement('div');
    wrap.appendChild(btn);
    wrap.appendChild(img);
    doc.body.appendChild(wrap);
    await risuai.showContainer();
  });
})();
"#;
        let peer_plugin = r#"
//@name peer-ok
//@api 3.0
//@allowed-ipc live-ui-test
(async () => {
  await risuai.addPluginChannelListener('ping', async (msg, meta) => {
    await risuai.pluginStorage.setItem('gotPing', meta.sender + ':' + msg.x);
  });
})();
"#;
        let blocked_plugin = r#"
//@name peer-blocked
//@api 3.0
(async () => {
  await risuai.addPluginChannelListener('ping', async () => {
    await risuai.pluginStorage.setItem('gotPing', 'bad');
  });
})();
"#;

        adapter
            .add_custom_plugin("live.js", gui_plugin, true)
            .await
            .unwrap();
        adapter
            .add_custom_plugin("peer.js", peer_plugin, true)
            .await
            .unwrap();
        adapter
            .add_custom_plugin("blk.js", blocked_plugin, true)
            .await
            .unwrap();

        let opened = adapter
            .open_live_backend_gui("live-ui-test", "", false)
            .await
            .unwrap();
        let html = opened["html"].as_str().unwrap_or("");
        assert!(html.contains("ClickMe"));
        assert!(html.contains("/api/plugins/vm-blob/"));
        assert!(html.contains("data-sha=\"186\"")); // 0xBA == 186 first byte of SHA-256("abc")

        // Extract blob id and read it back
        let prefix = "/api/plugins/vm-blob/";
        let start = html.find(prefix).unwrap() + prefix.len();
        let blob_id = &html[start..start + 32];
        let blob = adapter.read_vm_object_url(blob_id).unwrap();
        assert_eq!(blob.mime, "image/png");
        assert_eq!(&blob.bytes[..4], &[0x89, 0x50, 0x4E, 0x47]);

        // Extract data-rs-vm-nid of #btn-click and fire click event
        let btn_pos = html.find("id=\"btn-click\"").unwrap();
        let tag_start = html[..btn_pos].rfind('<').unwrap();
        let nid_prefix = "data-rs-vm-nid=\"";
        let nid_pos = html[tag_start..].find(nid_prefix).unwrap() + tag_start + nid_prefix.len();
        let nid_end = html[nid_pos..].find('"').unwrap() + nid_pos;
        let nid: u64 = html[nid_pos..nid_end].parse().unwrap();

        let ev_res = adapter
            .dispatch_live_backend_gui_event(
                LiveGuiEventOptions {
                    plugin_name: "live-ui-test".into(),
                    node_id: nid,
                    event_type: "click".into(),
                    ..Default::default()
                },
                &LiveGuiClientView::default(),
            )
            .await
            .unwrap();
        assert!(ev_res["matched"].as_bool().unwrap());
        assert!(ev_res["html"].as_str().unwrap().contains("Clicked!"));

        let closed = adapter.close_live_backend_gui("live-ui-test").await;
        assert_eq!(closed["ok"], true);

        // IPC permission check
        let ok_ipc = adapter
            .handle_gui_rpc(
                "live-ui-test",
                "ipc.post",
                vec![json!("peer-ok"), json!("ping"), json!({ "x": 42 })],
                "",
            )
            .await
            .unwrap();
        assert_eq!(ok_ipc, json!(true));
        let blocked_ipc = adapter
            .handle_gui_rpc(
                "live-ui-test",
                "ipc.post",
                vec![json!("peer-blocked"), json!("ping"), json!({ "x": 99 })],
                "",
            )
            .await
            .unwrap();
        assert_eq!(blocked_ipc, json!(false));

        tokio::time::sleep(std::time::Duration::from_millis(40)).await;
        let got = adapter
            .handle_gui_rpc(
                "peer-ok",
                "pluginStorage.getItem",
                vec![json!("gotPing")],
                "",
            )
            .await
            .unwrap();
        assert_eq!(got, json!("live-ui-test:42"));

        // Runaway CPU loop interrupts cleanly without hanging
        let hung = adapter
            .add_custom_plugin(
                "infinite.js",
                "//@name infinite-loop\n//@api 3.0\nwhile (true) {}\n",
                true,
            )
            .await
            .unwrap();
        let inf_item = hung.iter().find(|p| p.name == "infinite-loop").unwrap();
        assert!(!inf_item.loaded);
        assert!(!inf_item.last_error.is_empty());

        adapter.dispose().await;
    }

    #[tokio::test]
    async fn quickjs_intl_and_web_api_shims() {
        let host = MockHost::new(false);
        let adapter = PluginAdapter::new(
            host.clone(),
            PluginAdapterOptions {
                persist_disabled: true,
                ..Default::default()
            },
        );

        let intl_plugin = r#"
//@name intl-shim-test
//@api 3.0
(() => {
  const tzNoNew = Intl.DateTimeFormat().resolvedOptions().timeZone;
  const dtfUtc = new Intl.DateTimeFormat('en-US', {
    timeZone: 'UTC',
    year: 'numeric',
    month: '2-digit',
    day: '2-digit',
  });
  const formattedDate = dtfUtc.format(0);
  const datePartsCount = dtfUtc.formatToParts(0).length;

  const nfDetached = Intl.NumberFormat('en-US', {
    style: 'currency',
    currency: 'USD',
  }).format;
  const formattedCurrency = nfDetached(1234.5);

  const collatorOk = new Intl.Collator('en', { numeric: true }).compare('item2', 'item10') < 0;

  const words = Array.from(
    new Intl.Segmenter('ko', { granularity: 'word' }).segment('안녕 world')
  )
    .filter((s) => s.isWordLike)
    .map((s) => s.segment);

  const pr1 = new Intl.PluralRules('en').select(1);
  const pr2 = new Intl.PluralRules('en').select(2);
  const rtf = new Intl.RelativeTimeFormat('en', { numeric: 'auto' }).format(-1, 'day');
  const lf = new Intl.ListFormat('en').format(['a', 'b', 'c']);
  const dn = new Intl.DisplayNames('en', { type: 'language' }).of('ko');
  const localeRegion = new Intl.Locale('ko-KR').region;
  const canonLocales = Intl.getCanonicalLocales(['en_us', 'KO-kr']);

  const canParseOk = URL.canParse('https://example.com') && !URL.canParse('not a url');
  const jsonResp = Response.json({ ok: true });

  const c1 = new AbortController();
  const c2 = new AbortController();
  const combined = AbortSignal.any([c1.signal, c2.signal]);
  c2.abort('boom');

  const snapshot = {
    tzOk: typeof tzNoNew === 'string' && tzNoNew.length > 0,
    formattedDate,
    datePartsOk: datePartsCount >= 5,
    formattedCurrency,
    collatorOk,
    words,
    pr1,
    pr2,
    rtf,
    lf,
    dn,
    localeRegion,
    canonLocales,
    canParseOk,
    jsonContentType: jsonResp.headers.get('content-type'),
    anyAborted: combined.aborted === true && combined.reason === 'boom',
  };

  risuai.addRisuScriptHandler('input', async () => {
    const body = await jsonResp.json();
    return JSON.stringify({ ...snapshot, jsonOk: body && body.ok === true });
  });
})();
"#;

        let list = adapter
            .add_custom_plugin("intl.js", intl_plugin, true)
            .await
            .unwrap();
        let item = list.iter().find(|p| p.name == "intl-shim-test").unwrap();
        assert!(
            item.loaded && item.last_error.is_empty(),
            "plugin failed to load: {}",
            item.last_error
        );

        let out_str = adapter.run_edit_input("").await;
        let out: Value = serde_json::from_str(&out_str).expect("expected JSON report");
        assert_eq!(out["tzOk"], json!(true));
        assert_eq!(out["formattedDate"], json!("01/01/1970"));
        assert_eq!(out["datePartsOk"], json!(true));
        assert_eq!(out["formattedCurrency"], json!("$1,234.50"));
        assert_eq!(out["collatorOk"], json!(true));
        assert_eq!(out["words"], json!(["안녕", "world"]));
        assert_eq!(out["pr1"], json!("one"));
        assert_eq!(out["pr2"], json!("other"));
        assert_eq!(out["rtf"], json!("yesterday"));
        assert_eq!(out["lf"], json!("a, b, and c"));
        assert_eq!(out["dn"], json!("Korean"));
        assert_eq!(out["localeRegion"], json!("KR"));
        assert_eq!(out["canonLocales"], json!(["en-US", "ko-KR"]));
        assert_eq!(out["canParseOk"], json!(true));
        assert_eq!(out["jsonContentType"], json!("application/json"));
        assert_eq!(out["anyAborted"], json!(true));
        assert_eq!(out["jsonOk"], json!(true));

        adapter.dispose().await;
    }

    #[tokio::test]
    async fn webcrypto_extended_undefined_arg_and_lenient_custom_plugin_storage() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("rs_plg_lenient_{nanos}"));
        std::fs::create_dir_all(&dir).unwrap();
        let plugins_path = dir.join("plugins.json");

        let valid_script = r#"
//@name crypto-and-arg-test
//@api 3.0
//@version 1.0.0
//@arg threshold int Threshold
(() => {
  risuai.addRisuScriptHandler('input', async () => {
    const missingArg = await risuai.getArgument('does_not_exist');
    const enc = new TextEncoder();

    const hmacKey = await crypto.subtle.importKey(
      'raw',
      enc.encode('secret-key'),
      { name: 'HMAC', hash: 'SHA-1' },
      true,
      ['sign', 'verify']
    );
    const sig = await crypto.subtle.sign('HMAC', hmacKey, enc.encode('hello'));
    const hmacOk = await crypto.subtle.verify('HMAC', hmacKey, sig, enc.encode('hello'));

    const pwKey = await crypto.subtle.importKey('raw', enc.encode('pass'), 'PBKDF2', false, ['deriveBits', 'deriveKey']);
    const derivedBits = await crypto.subtle.deriveBits({ name: 'PBKDF2', salt: enc.encode('salty'), iterations: 10, hash: 'SHA-256' }, pwKey, 256);
    const aesDerived = await crypto.subtle.deriveKey({ name: 'PBKDF2', salt: enc.encode('salty'), iterations: 10, hash: 'SHA-256' }, pwKey, { name: 'AES-GCM', length: 256 }, true, ['encrypt', 'decrypt', 'wrapKey', 'unwrapKey']);

    const hkdfBase = await crypto.subtle.importKey('raw', enc.encode('ikm-material'), 'HKDF', false, ['deriveBits']);
    const hkdfBits = await crypto.subtle.deriveBits({ name: 'HKDF', hash: 'SHA-256', salt: enc.encode('salt'), info: enc.encode('info') }, hkdfBase, 128);

    const jwkOut = await crypto.subtle.exportKey('jwk', hmacKey);
    const jwkBack = await crypto.subtle.importKey('jwk', jwkOut, { name: 'HMAC', hash: 'SHA-1' }, true, ['verify']);
    const jwkVerifyOk = await crypto.subtle.verify('HMAC', jwkBack, sig, enc.encode('hello'));

    const iv = new Uint8Array(12);
    const wrapped = await crypto.subtle.wrapKey('raw', hmacKey, aesDerived, { name: 'AES-GCM', iv });
    const unwrapped = await crypto.subtle.unwrapKey('raw', wrapped, aesDerived, { name: 'AES-GCM', iv }, { name: 'HMAC', hash: 'SHA-1' }, true, ['verify']);
    const unwrapOk = await crypto.subtle.verify('HMAC', unwrapped, sig, enc.encode('hello'));

    return JSON.stringify({
      missingIsUndefined: missingArg === undefined,
      hmacSigLen: sig.byteLength,
      hmacOk,
      derivedLen: derivedBits.byteLength,
      hkdfLen: hkdfBits.byteLength,
      jwkKty: jwkOut.kty,
      jwkVerifyOk,
      unwrapOk,
    });
  });
})();
"#;
        // Include one broken item + one valid item with null optional fields
        let raw_plugins = json!([
            "not-an-object",
            {
                "name": "crypto-and-arg-test",
                "displayName": null,
                "version": null,
                "filename": null,
                "script": valid_script,
                "defaultEnabled": "true",
                "updatedAt": 1234.0
            }
        ]);
        std::fs::write(&plugins_path, serde_json::to_string(&raw_plugins).unwrap()).unwrap();

        let host = MockHost::new(false);
        let adapter = PluginAdapter::new(
            host,
            PluginAdapterOptions {
                plugins_path: Some(plugins_path),
                persist_disabled: false,
                ..Default::default()
            },
        );
        adapter.reconcile_enabled_plugins().await;

        let out_str = adapter.run_edit_input("").await;
        let out: Value = serde_json::from_str(&out_str).expect("expected crypto JSON report");
        assert_eq!(out["missingIsUndefined"], json!(true));
        assert_eq!(out["hmacSigLen"], json!(20));
        assert_eq!(out["hmacOk"], json!(true));
        assert_eq!(out["derivedLen"], json!(32));
        assert_eq!(out["hkdfLen"], json!(16));
        assert_eq!(out["jwkKty"], json!("oct"));
        assert_eq!(out["jwkVerifyOk"], json!(true));
        assert_eq!(out["unwrapOk"], json!(true));

        adapter.dispose().await;
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn quickjs_error_formatting_v8_shims_intl_prototypes_and_live_gui_diagnostics() {
        let host = MockHost::new(false);
        let adapter = PluginAdapter::new(
            host,
            PluginAdapterOptions {
                persist_disabled: true,
                ..Default::default()
            },
        );

        let script = r#"
//@name parity-shims-test
//@api 3.0
//@version 1.0.0
(() => {
  risuai.registerButton({ id: 'open-diag', name: 'Open Diag' }, async () => {
    function innerFail() {
      throw new TypeError('boom');
    }
    try {
      innerFail();
    } catch (e) {
      console.error(e);
    }
  });

  risuai.addRisuScriptHandler('input', async () => {
    console.groupCollapsed('grp');
    console.assert(true, 'ok');
    console.groupEnd();

    function CustomErr(msg) {
      this.name = 'CustomErr';
      this.message = msg;
      Error.captureStackTrace(this, CustomErr);
    }
    const ce = new CustomErr('traced');
    const hasCaptureStack = typeof ce.stack === 'string' && ce.stack.length > 0;

    const m = performance.mark('render-start', { detail: { step: 1 } });
    const markOk = m.name === 'render-start' && performance.getEntriesByName('render-start', 'mark').length === 1;
    performance.clearMarks('render-start');

    const u = new URL('https://example.com:3000/old?a=1#h');
    u.pathname = '/v2';
    u.hash = '#top';
    u.port = '8080';
    const mutatedHref = u.href;

    const f32 = new Float32Array([1.5, 2.5]);
    const clonedF32 = structuredClone(f32);
    const bObj = new Blob(['xy'], { type: 'text/plain' });
    const clonedBlob = structuredClone(bObj);
    const fObj = new File(['abc'], 'note.txt', { type: 'text/plain', lastModified: 42 });
    const clonedFile = structuredClone(fObj);
    const errObj = new TypeError('cloned-type');
    const clonedErr = structuredClone(errObj);

    const mm = matchMedia('(prefers-color-scheme: dark)');
    let mmOk = mm.media === '(prefers-color-scheme: dark)' && typeof mm.addListener === 'function';
    mm.addListener(() => {});
    mm.removeListener(() => {});

    const dtf = new Intl.DateTimeFormat('en-US', { timeZone: 'UTC', year: 'numeric' });
    const dtfParts = Intl.DateTimeFormat.prototype.formatToParts.call(dtf, new Date('2026-01-01T00:00:00Z'));
    const nf = new Intl.NumberFormat('en-US', { style: 'currency', currency: 'USD' });
    const nfOpts = Intl.NumberFormat.prototype.resolvedOptions.call(nf);

    return JSON.stringify({
      hasCaptureStack,
      markOk,
      mutatedHref,
      isFloat32: clonedF32 instanceof Float32Array && clonedF32[1] === 2.5,
      isBlob: clonedBlob instanceof Blob && !(clonedBlob instanceof File) && clonedBlob.size === 2,
      isFile: clonedFile instanceof File && clonedFile.name === 'note.txt' && clonedFile.size === 3,
      isError: clonedErr instanceof Error && clonedErr.name === 'TypeError' && clonedErr.message === 'cloned-type',
      mmOk,
      hasYearPart: Array.isArray(dtfParts) && dtfParts.some((p) => p.type === 'year' && p.value === '2026'),
      nfCurrency: nfOpts.currency,
    });
  });
})();
"#;
        adapter
            .add_custom_plugin("parity.js", script, true)
            .await
            .expect("add plugin");

        let out_str = adapter.run_edit_input("").await;
        let out: Value = serde_json::from_str(&out_str).expect("expected parity JSON report");
        assert_eq!(out["hasCaptureStack"], json!(true));
        assert_eq!(out["markOk"], json!(true));
        assert_eq!(
            out["mutatedHref"],
            json!("https://example.com:8080/v2?a=1#top")
        );
        assert_eq!(out["isFloat32"], json!(true));
        assert_eq!(out["isBlob"], json!(true));
        assert_eq!(out["isFile"], json!(true));
        assert_eq!(out["isError"], json!(true));
        assert_eq!(out["mmOk"], json!(true));
        assert_eq!(out["hasYearPart"], json!(true));
        assert_eq!(out["nfCurrency"], json!("USD"));

        let gui = adapter
            .open_live_backend_gui("parity-shims-test", "open-diag", false)
            .await
            .expect("open live gui");
        let diags = gui["diagnostics"].as_array().expect("diagnostics array");
        let joined = diags
            .iter()
            .filter_map(Value::as_str)
            .collect::<Vec<_>>()
            .join("\n");
        assert!(
            joined.contains("TypeError: boom"),
            "expected 'TypeError: boom' in diagnostics, got: {joined}"
        );
        assert!(
            joined.contains("at "),
            "expected stack frame 'at ' in diagnostics, got: {joined}"
        );

        adapter.dispose().await;
    }

    #[tokio::test]
    async fn live_gui_async_paint_lifecycle_and_floating_location_cache() {
        let host = MockHost::new(false);
        *host.snap.lock().unwrap() = None;
        let adapter = PluginAdapter::new(
            host,
            PluginAdapterOptions {
                persist_disabled: true,
                ..Default::default()
            },
        );

        let script = r#"
//@name live-async-and-float
//@api 3.0
//@version 1.0.0
(() => {
  let activeBox = null;
  risuai.registerButton({ id: 'open-loading', name: 'Open Loading' }, async () => {
    await risuai.showContainer();
  });
  risuai.registerButton({ id: 'open-async', name: 'Open Async' }, async () => {
    await risuai.showContainer();
    setTimeout(() => {
      const el = document.createElement('div');
      el.id = 'async-panel';
      el.innerHTML = '<button id="close-panel-btn">Close</button>';
      el.querySelector('#close-panel-btn').addEventListener('click', () => {
        if (activeBox) {
          activeBox.remove();
          activeBox = null;
        }
        void risuai.hideContainer();
      });
      activeBox = el;
      document.body.appendChild(el);
    }, 150);
  });

  (async () => {
    const doc = await risuai.getRootDocument();
    const host = await doc.createElement('div');
    await host.setInnerHTML(
      '<div data-am-count-region="1" x-am-count-visible="false"><button data-am-runtime-generation-count-action="toggle">0</button></div>'
    );
    await doc.body.appendChild(host);
  })();

  risuai.addRisuScriptHandler('input', async () => {
    const ci = await risuai.getCurrentCharacterIndex();
    const chi = await risuai.getCurrentChatIndex();
    return `${ci}:${chi}`;
  });
})();
"#;
        adapter
            .add_custom_plugin("live-async-float.js", script, true)
            .await
            .expect("add plugin");
        tokio::time::sleep(std::time::Duration::from_millis(80)).await;

        // 1) prepare_floating_popup_widgets(..., auto_expand = false) should record active location
        // and return idle floating widgets.
        let prep = adapter.prepare_floating_popup_widgets(7, 3, false).await;
        let rw = prep["rootWidgets"]
            .as_array()
            .expect("rootWidgets array in floating-open");
        assert!(
            rw.iter().any(|w| {
                w["pluginName"] == "live-async-and-float" && w["fromIdleInclude"] == true
            }),
            "expected idle widget in floating-open, got: {prep}"
        );
        assert_eq!(adapter.run_edit_input("").await, "7:3");

        // 2) Before first paint (live_open == true && had_content == false),
        // poll_live_backend_gui must keep closed: false.
        let loading_open = adapter
            .open_live_backend_gui("live-async-and-float", "open-loading", false)
            .await
            .expect("open loading live gui");
        assert_eq!(loading_open["ok"], json!(true));
        assert_eq!(loading_open["hasContent"], json!(false));
        assert_eq!(loading_open["closed"], json!(false));
        let early_poll = adapter
            .poll_live_backend_gui("live-async-and-float", &LiveGuiClientView::default())
            .await;
        assert_eq!(early_poll["hasContent"], json!(false));
        assert_eq!(early_poll["closed"], json!(false));
        let _ = adapter.close_live_backend_gui("live-async-and-float").await;

        // 3) Async paint renders DOM -> hasContent: true, closed: false, then close -> closed: true
        let open_res = adapter
            .open_live_backend_gui("live-async-and-float", "open-async", false)
            .await
            .expect("open async live gui");
        assert_eq!(open_res["ok"], json!(true));
        assert_eq!(open_res["hasContent"], json!(true));
        assert_eq!(open_res["closed"], json!(false));
        assert!(
            open_res["html"]
                .as_str()
                .unwrap_or("")
                .contains("async-panel"),
            "expected async-panel HTML on open, got: {open_res}"
        );
        let painted_poll = adapter
            .poll_live_backend_gui("live-async-and-float", &LiveGuiClientView::default())
            .await;
        assert_eq!(painted_poll["hasContent"], json!(true));
        assert_eq!(painted_poll["closed"], json!(false));

        let close_res = adapter.close_live_backend_gui("live-async-and-float").await;
        assert_eq!(close_res["ok"], json!(true));
        let after_close_poll = adapter
            .poll_live_backend_gui("live-async-and-float", &LiveGuiClientView::default())
            .await;
        assert_eq!(after_close_poll["closed"], json!(true));

        adapter.dispose().await;
    }

    #[tokio::test]
    async fn large_get_database_payload_parses_in_vm() {
        let host = MockHost::new(true);
        let padding = "x".repeat(4096);
        let chars: Vec<Value> = (0..350)
            .map(|i| {
                json!({
                    "chaId": format!("char-{i}"),
                    "name": format!("Character {i}"),
                    "desc": padding,
                })
            })
            .collect();
        let db_val = json!({ "characters": chars });
        let serialized_len = serde_json::to_string(&db_val).unwrap().len();
        assert!(
            serialized_len > 1_000_000,
            "expected >1MB test DB payload, got {serialized_len}"
        );
        host.rpc_store
            .lock()
            .unwrap()
            .insert("db:getDatabase".to_string(), db_val);

        let adapter = PluginAdapter::new(
            host,
            PluginAdapterOptions {
                persist_disabled: true,
                ..Default::default()
            },
        );

        let script = r#"
//@name large-db-test
//@api 3.0
//@version 1.0.0
(() => {
  risuai.addRisuScriptHandler('input', async () => {
    const db = await risuai.getDatabase(['characters']);
    return JSON.stringify({
      isArray: Boolean(db && Array.isArray(db.characters)),
      count: db && Array.isArray(db.characters) ? db.characters.length : -1,
      lastId: db && Array.isArray(db.characters) && db.characters.length ? db.characters[db.characters.length - 1].chaId : '',
    });
  });
})();
"#;
        adapter
            .add_custom_plugin("large-db.js", script, true)
            .await
            .expect("add plugin");

        let out_str = adapter.run_edit_input("").await;
        let out: Value = serde_json::from_str(&out_str).expect("expected large db JSON report");
        assert_eq!(out["isArray"], json!(true));
        assert_eq!(out["count"], json!(350));
        assert_eq!(out["lastId"], json!("char-349"));

        adapter.dispose().await;
    }

    #[tokio::test]
    async fn dom_treewalker_sheet_messagechannel_and_eval_snippet_diagnostics() {
        let host = MockHost::new(false);
        let adapter = PluginAdapter::new(
            host,
            PluginAdapterOptions {
                persist_disabled: true,
                ..Default::default()
            },
        );

        let script = r#"
//@name dom-shims-and-snippet-test
//@api 3.0
//@version 1.0.0
(() => {
  risuai.registerButton({ id: 'open-err', name: 'Open Err' }, async () => {
    try {
      const missingFnObj = {};
      missingFnObj.definitelyNotAFunction();
    } catch (e) {
      console.error(e);
    }
  });

  risuai.addRisuScriptHandler('input', async () => {
    const wrap = document.createElement('div');
    const a = document.createElement('span');
    a.textContent = 'one';
    const b = document.createElement('b');
    b.textContent = 'two';
    wrap.append(a, b);
    document.body.appendChild(wrap);

    const walker = document.createTreeWalker(wrap, NodeFilter.SHOW_ELEMENT);
    const first = walker.nextNode();
    const second = walker.nextNode();

    const styleEl = document.createElement('style');
    document.head.appendChild(styleEl);
    styleEl.sheet.insertRule('.x { color: red; }', 0);

    a.scrollBy(0, 10);
    a.setPointerCapture(1);
    const anim = a.animate([], { duration: 10 });
    const cs = getComputedStyle(null);
    const rect = new DOMRect(1, 2, 3, 4);
    const fev = new FocusEvent('focus', { relatedTarget: b });
    const idleFired = await new Promise((resolve) => {
      requestIdleCallback(() => resolve(true));
    });
    const ch = new MessageChannel();
    const msgBack = await new Promise((resolve) => {
      ch.port2.onmessage = (ev) => resolve(ev.data);
      ch.port1.postMessage('ping-mc');
    });
    const abSig = AbortSignal.timeout(50);

    return JSON.stringify({
      walkOk: first === a && second === b,
      rootIsDoc: a.getRootNode() === document,
      cmpPos: Boolean(a.compareDocumentPosition(b) & Node.DOCUMENT_POSITION_FOLLOWING),
      protoContains: Node.prototype.contains.call(wrap, a),
      sheetRule: styleEl.sheet.cssRules.length === 1,
      csProp: cs.getPropertyValue('display') === '',
      rectRight: rect.right === 4,
      fevType: fev.type === 'focus',
      animFinished: Boolean(anim && anim.finished),
      idleFired,
      msgBack,
      abSigOk: abSig.aborted === false,
    });
  });
})();
"#;
        adapter
            .add_custom_plugin("dom-shims-and-snippet.js", script, true)
            .await
            .expect("add plugin");

        let out_str = adapter.run_edit_input("").await;
        let out: Value = serde_json::from_str(&out_str).expect("expected DOM shim JSON report");
        assert_eq!(out["walkOk"], json!(true));
        assert_eq!(out["rootIsDoc"], json!(true));
        assert_eq!(out["cmpPos"], json!(true));
        assert_eq!(out["protoContains"], json!(true));
        assert_eq!(out["sheetRule"], json!(true));
        assert_eq!(out["csProp"], json!(true));
        assert_eq!(out["rectRight"], json!(true));
        assert_eq!(out["fevType"], json!(true));
        assert_eq!(out["animFinished"], json!(true));
        assert_eq!(out["idleFired"], json!(true));
        assert_eq!(out["msgBack"], json!("ping-mc"));
        assert_eq!(out["abSigOk"], json!(true));

        let gui = adapter
            .open_live_backend_gui("dom-shims-and-snippet-test", "open-err", false)
            .await
            .expect("open live gui");
        let diags = gui["diagnostics"].as_array().expect("diagnostics array");
        let joined = diags
            .iter()
            .filter_map(Value::as_str)
            .collect::<Vec<_>>()
            .join("\n");
        assert!(
            joined.contains("[src eval_script:"),
            "expected eval_script snippet in diagnostics, got: {joined}"
        );
        assert!(
            joined.contains("definitelyNotAFunction"),
            "expected failing expression in snippet, got: {joined}"
        );

        adapter.dispose().await;
    }

    #[tokio::test]
    async fn vm_blob_revoked_grace_and_root_attrs_externalization() {
        let host = MockHost::new(false);
        let adapter = PluginAdapter::new(
            host,
            PluginAdapterOptions {
                persist_disabled: true,
                ..Default::default()
            },
        );

        let script = r#"
//@name blob-grace-test
//@api 3.0
//@version 1.0.0
(() => {
  risuai.registerButton({ id: 'open-blob', name: 'Open Blob' }, async () => {
    await risuai.showContainer();
    const pngBytes = new Uint8Array([0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A]);
    const url = URL.createObjectURL(new Blob([pngBytes], { type: 'image/png' }));
    // Simulate React cleanup revoking immediately after assigning img src
    URL.revokeObjectURL(url);
    document.documentElement.style.backgroundImage = `url('${url}')`;
    const box = document.createElement('div');
    const img = document.createElement('img');
    img.src = url;
    box.appendChild(img);
    document.body.appendChild(box);
  });
})();
"#;
        adapter
            .add_custom_plugin("blob-grace.js", script, true)
            .await
            .expect("add plugin");

        let gui = adapter
            .open_live_backend_gui("blob-grace-test", "open-blob", false)
            .await
            .expect("open live gui");
        let html = gui["html"].as_str().unwrap_or("");
        assert!(
            html.contains("/api/plugins/vm-blob/"),
            "revoked blob URL should still externalize during grace period, got: {html}"
        );
        assert!(
            !html.contains("blob:risumote:"),
            "raw blob:risumote URL leaked into html: {html}"
        );
        let html_style = gui["rootAttrs"]["htmlStyle"].as_str().unwrap_or("");
        assert!(
            html_style.contains("/api/plugins/vm-blob/") && !html_style.contains("blob:risumote:"),
            "rootAttrs.htmlStyle should externalize blob URLs, got: {html_style}"
        );

        let pfx = "/api/plugins/vm-blob/";
        let start = html.find(pfx).unwrap() + pfx.len();
        let blob_id = &html[start..start + 32];
        let blob = adapter
            .read_vm_object_url(blob_id)
            .expect("revoked blob bytes readable during grace period");
        assert_eq!(blob.mime, "image/png");
        assert_eq!(&blob.bytes[..4], &[0x89, 0x50, 0x4E, 0x47]);

        // Verify truly unknown blob:risumote and legacy blob:risustand tokens are neutralized instead of leaking
        let mut st = storage::PluginStorageState::new(None, None, None, true);
        let neutralized = st.externalize_vm_text(
            r#"<img src="blob:risumote:00000000-0000-0000-0000-000000000000"><img src="blob:risustand:00000000-0000-0000-0000-000000000001">"#,
        );
        assert!(!neutralized.contains("blob:risumote:"));
        assert!(!neutralized.contains("blob:risustand:"));
        assert!(neutralized.contains("data:image/gif;base64,"));

        // Verify externalize_vm_value handles nested objects
        let known_url = st.create_vm_object_url("p", vec![1, 2, 3], "image/png".into());
        let wrapped = st.externalize_vm_value(&json!({
            "htmlStyle": format!("background:url('{known_url}')"),
            "nested": [known_url]
        }));
        assert!(wrapped["htmlStyle"]
            .as_str()
            .unwrap()
            .contains("/api/plugins/vm-blob/"));
        assert!(!wrapped["nested"][0]
            .as_str()
            .unwrap()
            .contains("blob:risumote:"));

        adapter.dispose().await;
    }

    fn test_adapter(host: &Arc<MockHost>) -> Arc<PluginAdapter> {
        PluginAdapter::new(
            host.clone(),
            PluginAdapterOptions {
                persist_disabled: true,
                ..Default::default()
            },
        )
    }

    /// `rev` / `stylesRev` a viewer would report after rendering `res`.
    fn view_of(res: &Value) -> LiveGuiClientView {
        LiveGuiClientView {
            rev: res["rev"].as_str().unwrap_or("").into(),
            styles_rev: res["stylesRev"].as_str().unwrap_or("").into(),
        }
    }

    fn node_id_of(html: &str, marker: &str) -> u64 {
        let at = html.find(marker).expect("marker in html");
        let tag = &html[html[..at].rfind('<').unwrap()..];
        tag.split("data-rs-vm-nid=\"")
            .nth(1)
            .and_then(|t| t.split('"').next())
            .and_then(|t| t.parse().ok())
            .expect("node id")
    }

    async fn click(
        adapter: &PluginAdapter,
        plugin: &str,
        node_id: u64,
        view: &LiveGuiClientView,
    ) -> Value {
        adapter
            .dispatch_live_backend_gui_event(
                LiveGuiEventOptions {
                    plugin_name: plugin.into(),
                    node_id,
                    event_type: "click".into(),
                    ..Default::default()
                },
                view,
            )
            .await
            .expect("click")
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn host_calls_and_timers_keep_js_order() {
        let host = MockHost::new(true);
        let adapter = test_adapter(&host);
        let script = r#"
//@name ordering
//@api 3.0
(async () => {
  const fired = [];
  for (let i = 0; i < 300; i += 1) void risuai.pluginStorage.setItem('k', i);
  for (let i = 0; i < 300; i += 1) setTimeout(() => fired.push(i), 0);
  await new Promise((r) => setTimeout(r, 60));
  await risuai.pluginStorage.setItem('timersInOrder', fired.length === 300 && fired.every((v, i) => v === i));
})();
"#;
        adapter
            .add_custom_plugin("ordering.js", script, true)
            .await
            .unwrap();
        tokio::time::sleep(std::time::Duration::from_millis(250)).await;
        let sent: Vec<i64> = host
            .rpc_log
            .lock()
            .unwrap()
            .iter()
            .filter(|(m, a)| m == "pluginStorage.setItem" && a[0] == "k")
            .filter_map(|(_, a)| a[1].as_i64())
            .collect();
        assert_eq!(sent, (0..300).collect::<Vec<i64>>());
        let store = host.rpc_store.lock().unwrap();
        assert_eq!(store["pluginStorage:k"], json!(299));
        assert_eq!(store["pluginStorage:timersInOrder"], json!(true));
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn slow_interval_does_not_bury_host_calls() {
        let host = MockHost::new(false);
        let adapter = test_adapter(&host);
        let script = r#"
//@name busy-interval
//@api 3.0
(() => {
  risuai.addRisuScriptHandler('input', (t) => t + '!');
  setInterval(() => { const end = Date.now() + 30; while (Date.now() < end) {} }, 1);
})();
"#;
        adapter
            .add_custom_plugin("busy.js", script, true)
            .await
            .unwrap();
        // Long enough for hundreds of 1ms ticks to pile up if they were queued.
        tokio::time::sleep(std::time::Duration::from_millis(900)).await;
        let t = std::time::Instant::now();
        assert_eq!(adapter.run_edit_input("a").await, "a!");
        let waited = t.elapsed().as_millis();
        assert!(waited < 400, "hook waited {waited}ms behind interval ticks");
        adapter.dispose().await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn unloading_stops_the_vm_even_while_a_call_is_pending() {
        let host = MockHost::new(true);
        let adapter = test_adapter(&host);
        let script = r#"
//@name ticker
//@api 3.0
(() => {
  risuai.addRisuScriptHandler('input', () => new Promise(() => {}));
  let n = 0;
  setInterval(() => { n += 1; void risuai.pluginStorage.setItem('n', n); }, 10);
})();
"#;
        adapter
            .add_custom_plugin("ticker.js", script, true)
            .await
            .unwrap();
        // A hook that never settles keeps a handle to the VM alive.
        let hanging = adapter.clone();
        let hook = tokio::spawn(async move { hanging.run_edit_input("x").await });
        tokio::time::sleep(std::time::Duration::from_millis(120)).await;
        assert!(host
            .rpc_store
            .lock()
            .unwrap()
            .contains_key("pluginStorage:n"));
        adapter.toggle_plugin("ticker", false).await.unwrap();
        // Writes already on their way still complete.
        tokio::time::sleep(std::time::Duration::from_millis(60)).await;
        let after_unload = host.rpc_store.lock().unwrap()["pluginStorage:n"].clone();
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        assert_eq!(
            host.rpc_store.lock().unwrap()["pluginStorage:n"],
            after_unload,
            "unloaded plugin kept running"
        );
        let released = tokio::time::timeout(std::time::Duration::from_secs(2), hook).await;
        assert_eq!(released.expect("pending hook is released").unwrap(), "x");
    }

    #[tokio::test]
    async fn async_init_settles_promptly_and_reports_errors() {
        let host = MockHost::new(false);
        let adapter = test_adapter(&host);
        let t = std::time::Instant::now();
        adapter
            .add_custom_plugin(
                "ok.js",
                "//@name async-ok\n//@api 3.0\n(async () => { await risuai.getArgument('x'); })();",
                true,
            )
            .await
            .unwrap();
        let took = t.elapsed().as_millis();
        assert!(took < 600, "async init was not observed ({took}ms)");
        let list = adapter
            .add_custom_plugin(
                "bad.js",
                "//@name async-bad\n//@api 3.0\n(async () => { await risuai.getArgument('x'); throw new Error('boom-init'); })();",
                true,
            )
            .await
            .unwrap();
        let bad = list.iter().find(|p| p.name == "async-bad").unwrap();
        assert!(bad.last_error.contains("boom-init"), "{}", bad.last_error);
        adapter.dispose().await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn live_gui_open_waits_for_the_plugins_own_data_loads() {
        let host = MockHost::new(true);
        *host.rpc_delay_ms.lock().unwrap() = 45;
        let adapter = test_adapter(&host);
        let script = r#"
//@name loads-data
//@api 3.0
(() => {
  risuai.registerSetting('Main', async () => {
    await risuai.showContainer();
    const box = document.createElement('div');
    box.innerHTML = '<p id="status">Loading</p>';
    document.body.appendChild(box);
    void (async () => {
      for (let i = 0; i < 4; i += 1) await risuai.getDatabase(['k' + i]);
      box.querySelector('#status').textContent = 'Ready';
    })();
  }, '', 'none', 'main');
})();
"#;
        adapter
            .add_custom_plugin("loads.js", script, true)
            .await
            .unwrap();
        let res = adapter
            .open_live_backend_gui("loads-data", "main", false)
            .await
            .unwrap();
        let html = res["html"].as_str().unwrap();
        assert!(html.contains("Ready"), "half-loaded screen: {html}");
        adapter.dispose().await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn live_gui_delta_follows_what_the_viewer_actually_rendered() {
        let host = MockHost::new(false);
        let adapter = test_adapter(&host);
        let script = r#"
//@name delta
//@api 3.0
(() => {
  risuai.registerSetting('Main', async () => {
    await risuai.showContainer();
    document.head.innerHTML = '<style id="st">.a{color:red}</style>';
    document.body.innerHTML = '<div><button id="inc">0</button><button id="slow">s</button></div>';
    const inc = document.getElementById('inc');
    inc.addEventListener('click', () => { inc.textContent = String(Number(inc.textContent) + 1); });
    document.getElementById('slow').addEventListener('click', async () => {
      inc.textContent = 'working';
      await new Promise((r) => setTimeout(r, 6000));
    });
  }, '', 'none', 'main');
})();
"#;
        adapter
            .add_custom_plugin("delta.js", script, true)
            .await
            .unwrap();
        let opened = adapter
            .open_live_backend_gui("delta", "main", false)
            .await
            .unwrap();
        let shown = view_of(&opened);
        let html = opened["html"].as_str().unwrap();
        let (inc, slow) = (
            node_id_of(html, "id=\"inc\""),
            node_id_of(html, "id=\"slow\""),
        );

        // The response to this click is lost on the way: the viewer still shows "0".
        let lost = click(&adapter, "delta", inc, &shown).await;
        assert!(lost["html"].as_str().unwrap().contains(">1<"));
        let poll = adapter.poll_live_backend_gui("delta", &shown).await;
        assert_eq!(poll["unchanged"], json!(false));
        assert_eq!(poll["stylesUnchanged"], json!(true));
        assert!(poll["html"].as_str().unwrap().contains(">1<"));
        assert!(poll["snapSeq"].as_u64() > lost["snapSeq"].as_u64());

        // Once rendered, nothing is re-sent; a fresh viewer gets everything.
        let idle = adapter
            .poll_live_backend_gui("delta", &view_of(&poll))
            .await;
        assert_eq!(idle["unchanged"], json!(true));
        assert!(idle.get("html").is_none());
        let fresh = adapter
            .poll_live_backend_gui("delta", &LiveGuiClientView::default())
            .await;
        assert!(fresh["html"].as_str().is_some() && fresh["styles"].as_array().is_some());

        // A handler that takes long answers early with the in-between screen.
        let t = std::time::Instant::now();
        let busy = click(&adapter, "delta", slow, &view_of(&poll)).await;
        assert!(t.elapsed().as_millis() < 4500);
        assert!(busy["html"].as_str().unwrap().contains("working"));
        adapter.dispose().await;
    }

    #[tokio::test]
    async fn reopening_a_build_once_gui_shows_it_again() {
        let host = MockHost::new(false);
        let adapter = test_adapter(&host);
        let script = r#"
//@name build-once
//@api 3.0
(() => {
  let root = null;
  risuai.registerSetting('Main', async () => {
    if (!root) {
      root = document.createElement('div');
      root.innerHTML = '<button id="hide">once</button>';
      root.querySelector('#hide').addEventListener('click', () => risuai.hideContainer());
      document.body.appendChild(root);
    }
    await risuai.showContainer();
  }, '', 'none', 'main');
})();
"#;
        adapter
            .add_custom_plugin("once.js", script, true)
            .await
            .unwrap();
        for round in 0..3 {
            let res = adapter
                .open_live_backend_gui("build-once", "main", false)
                .await
                .unwrap();
            let html = res["html"].as_str().unwrap();
            assert!(html.contains("once"), "round {round}: {res}");
            if round == 1 {
                // The plugin closes itself this time.
                let nid = node_id_of(html, "id=\"hide\"");
                let ev = click(&adapter, "build-once", nid, &view_of(&res)).await;
                assert_eq!(ev["hiddenByPlugin"], json!(true));
                assert_eq!(ev["closed"], json!(true));
            }
            adapter.close_live_backend_gui("build-once").await;
        }
        adapter.dispose().await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn a_read_overtaken_by_a_write_is_not_cached() {
        let host = MockHost::new(true);
        host.rpc_store
            .lock()
            .unwrap()
            .insert("pluginStorage:k".into(), json!("old"));
        *host.rpc_delay_ms.lock().unwrap() = 60;
        let adapter = test_adapter(&host);
        let script = r#"
//@name stale-read
//@api 3.0
(() => {
  risuai.addRisuScriptHandler('input', async () => {
    const early = risuai.pluginStorage.getItem('k');
    await new Promise((r) => setTimeout(r, 10));
    const write = risuai.pluginStorage.setItem('k', 'new');
    const first = await early;
    await write;
    return first + '>' + await risuai.pluginStorage.getItem('k');
  });
})();
"#;
        adapter
            .add_custom_plugin("stale.js", script, true)
            .await
            .unwrap();
        assert_eq!(adapter.run_edit_input("").await, "old>new");
        adapter.dispose().await;
    }

    #[tokio::test]
    async fn libra_book_dock_bar_rect_and_inline_dashboard_menu() {
        let host = MockHost::new(false);
        let adapter = test_adapter(&host);
        let script = r#"
//@name libra-dock-test
//@api 3.0
(async () => {
  const doc = await risuai.getRootDocument();
  const bar = await doc.createElement('div');
  await bar.setAttribute('x-libra-book-dock', 'root');
  await bar.setAttribute('x-lbd-edge', 'right');
  await bar.setStyleAttribute('position:fixed;z-index:9940;box-sizing:border-box;display:flex;flex-direction:column;align-items:center;gap:4px;padding:6px 4px;border:1px solid #d9b26a;left:calc(100% - 8px);top:calc(8px + (100% - 16px) * 0.6200);transform:translate(-100%,-62%);');
  const btn = await doc.createElement('button');
  await btn.setAttribute('x-lbd-part', 'menu');
  await btn.setAttribute('x-lbd-btn', '1');
  await btn.setStyleAttribute('width:34px;height:30px;padding:0;');
  await btn.setTextContent('🎛');
  await bar.appendChild(btn);
  await doc.body.appendChild(bar);

  const rect = await bar.getBoundingClientRect();
  await risuai.pluginStorage.setItem('barRect', JSON.stringify(rect));

  let menu = null;
  await btn.addEventListener('click', async () => {
    if (menu) {
      await menu.remove();
      menu = null;
      return;
    }
    const r = await bar.getBoundingClientRect();
    const off = Math.max(Number(r.width) || 44, 44) + 6;
    menu = await doc.createElement('div');
    await menu.setAttribute('x-libra-book-dock', 'menu');
    await menu.setAttribute('x-lbd-edge', 'right');
    await menu.setStyleAttribute(`position:fixed;z-index:9941;left:calc(100% - ${8 + Math.round(off)}px);top:calc(8px + (100% - 16px) * 0.6200);transform:translate(-100%,-62%);width:min(340px,calc(100% - 66px));`);
    const closeBtn = await doc.createElement('button');
    await closeBtn.setAttribute('x-lbd-part', 'menu-close');
    await closeBtn.setAttribute('x-lbd-btn', '1');
    await closeBtn.setTextContent('✕');
    await closeBtn.addEventListener('click', async () => {
      if (menu) {
        await menu.remove();
        menu = null;
      }
    });
    await menu.appendChild(closeBtn);
    await doc.body.appendChild(menu);
  });
})();
"#;
        adapter
            .add_custom_plugin("libra-dock-test.js", script, true)
            .await
            .unwrap();
        tokio::time::sleep(std::time::Duration::from_millis(80)).await;

        let rect_raw = adapter
            .handle_gui_rpc(
                "libra-dock-test",
                "pluginStorage.getItem",
                vec![json!("barRect")],
                "",
            )
            .await
            .unwrap();
        let bar_rect: Value = serde_json::from_str(rect_raw.as_str().unwrap()).unwrap();
        let bar_w = bar_rect["width"].as_f64().unwrap();
        assert!(
            (40.0..=50.0).contains(&bar_w),
            "expected compact vertical bar width (~44px), got {bar_rect}"
        );

        let open_opts: RootWidgetClickOptions = serde_json::from_value(json!({
            "pluginName": "libra-dock-test",
            "dataset": { "x-lbd-part": "menu" },
            "textContent": "🎛"
        }))
        .unwrap();
        let open_res = adapter.dispatch_root_widget_click(open_opts).await.unwrap();
        assert!(
            open_res["activeOverlay"].is_null(),
            "LIBRA dashboard menu must not trigger fullscreen action overlay modal: {open_res}"
        );

        let ui = adapter.get_floating_ui_state(false).await;
        let rw = ui["rootWidgets"].as_array().unwrap();
        assert_eq!(rw.len(), 1);
        let html = rw[0]["html"].as_str().unwrap();
        assert!(html.contains("x-libra-book-dock=\"root\""), "{html}");
        assert!(html.contains("x-libra-book-dock=\"menu\""), "{html}");
        // 8px gap + 44px bar width + 6px menu gap = 58px (not ~238px from default 224px rect)
        assert!(
            html.contains("calc(100% - 58px)"),
            "expected menu anchored right next to 44px bar, got {html}"
        );

        let close_opts: RootWidgetClickOptions = serde_json::from_value(json!({
            "pluginName": "libra-dock-test",
            "dataset": { "x-lbd-part": "menu-close" },
            "textContent": "✕"
        }))
        .unwrap();
        let _ = adapter.dispatch_root_widget_click(close_opts).await.unwrap();
        let ui_after = adapter.get_floating_ui_state(false).await;
        let html_after = ui_after["rootWidgets"][0]["html"].as_str().unwrap();
        assert!(!html_after.contains("x-libra-book-dock=\"menu\""), "{html_after}");

        adapter.dispose().await;
    }

    #[test]
    fn live_gui_viewer_srcdoc_transparency_mode() {
        let transparent_doc = build_live_gui_viewer_srcdoc("libra", "LIBRA", "light", true);
        assert!(transparent_doc.contains("color-scheme: light;"));
        assert!(transparent_doc.contains("--bg: transparent;"));
        assert!(transparent_doc.contains("\"transparent\":true"));

        let opaque_dark = build_live_gui_viewer_srcdoc("libra", "LIBRA", "dark", false);
        assert!(opaque_dark.contains("color-scheme: dark;"));
        assert!(opaque_dark.contains("--bg: #0f172a;"));
        assert!(opaque_dark.contains("\"transparent\":false"));
    }
}
