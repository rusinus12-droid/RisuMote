//! RisuStand embedded QuickJS-NG (`rquickjs`) plugin adapter (Phase 6).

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
    BoxFuture, LiveGuiEventOptions, LiveGuiFileInput, PluginAdapterOptions, PluginArgDef,
    PluginHeader, PluginHooksSummary, PluginHost, PluginListItem, PluginTurnContext, PluginUiItem,
    RootWidgetClickOptions, RootWidgetDragOptions, SurfaceActionOptions, VmBlobEntry,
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
        rpc_store: Mutex<HashMap<String, Value>>,
        rpc_log: Mutex<Vec<(String, Vec<Value>)>>,
        cfg_map: Mutex<Map<String, Value>>,
        snap: Mutex<Option<Value>>,
    }

    impl MockHost {
        fn new(rpc_connected: bool) -> Arc<Self> {
            Arc::new(Self {
                rpc_connected: Mutex::new(rpc_connected),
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
                    _ => Ok(Value::Null),
                }
            } else {
                Ok(Value::Null)
            };
            Box::pin(async move { out })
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
            .dispatch_live_backend_gui_event(LiveGuiEventOptions {
                plugin_name: "live-ui-test".into(),
                node_id: nid,
                event_type: "click".into(),
                ..Default::default()
            })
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
}
