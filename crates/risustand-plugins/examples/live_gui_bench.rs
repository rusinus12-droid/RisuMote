//! Loads a real RisuAI plugin bundle against an in-memory fake PC and times the adapter's
//! hot paths (boot, live GUI open / event / poll, floating UI, chat surface projection).
//!
//! `cargo run --release -p risustand-plugins --example live_gui_bench -- <plugin.js> [entryId]`
//! Set `RUST_LOG=info` to see the plugin's own console output.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use risustand_plugins::types::ConfigUpdaterFn;
use risustand_plugins::{
    BoxFuture, LiveGuiClientView, LiveGuiEventOptions, PluginAdapter, PluginAdapterOptions,
    PluginHost,
};
use serde_json::{json, Map, Value};

#[derive(Default)]
struct FakePc {
    store: Mutex<HashMap<String, Value>>,
    cfg: Mutex<Map<String, Value>>,
    calls: Mutex<HashMap<String, usize>>,
}

fn fake_char() -> Value {
    let msgs: Vec<Value> = (0..40)
        .map(|i| {
            json!({
                "role": if i % 2 == 0 { "user" } else { "char" },
                "data": format!("message {i} {}", "lorem ipsum ".repeat(60)),
                "chatId": format!("m-{i}"),
            })
        })
        .collect();
    json!({
        "chaId": "char-1",
        "name": "Bench",
        "desc": "desc",
        "type": "character",
        "chatPage": 0,
        "globalLore": [],
        "additionalAssets": [],
        "emotionImages": [],
        "customscript": [],
        "chats": [{
            "id": "chat-1", "name": "Chat 1", "note": "", "message": msgs,
            "localLore": [], "scriptstate": {}, "fmIndex": -1,
        }],
    })
}

impl PluginHost for FakePc {
    fn is_rpc_connected(&self) -> BoxFuture<'_, bool> {
        Box::pin(async { true })
    }

    fn rpc_invoke(
        &self,
        method: &str,
        args: Vec<Value>,
        _timeout_ms: u64,
    ) -> BoxFuture<'_, Result<Value, String>> {
        *self
            .calls
            .lock()
            .unwrap()
            .entry(method.to_string())
            .or_insert(0) += 1;
        let key = args.first().and_then(Value::as_str).unwrap_or("");
        let (kind, op) = method.split_once('.').unwrap_or((method, ""));
        let full_key = format!("{kind}:{key}");
        let mut store = self.store.lock().unwrap();
        let out = match op {
            "getItem" => store.get(&full_key).cloned().unwrap_or(Value::Null),
            "setItem" => {
                store.insert(full_key, args.get(1).cloned().unwrap_or(Value::Null));
                json!(true)
            }
            "removeItem" => {
                store.remove(&full_key);
                json!(true)
            }
            "keys" => {
                let prefix = format!("{kind}:");
                json!(store
                    .keys()
                    .filter_map(|k| k.strip_prefix(&prefix))
                    .collect::<Vec<_>>())
            }
            "getCurrentIndices" => json!({ "charIndex": 0, "chatIndex": 0 }),
            "getCharacter" => fake_char(),
            "getChat" => fake_char()["chats"][0].clone(),
            "getDatabase" => json!({
                "characters": [fake_char()],
                "personas": [{ "name": "User", "personaPrompt": "" }],
                "selectedPersona": 0,
                "enabledModules": [],
                "modules": [],
                "plugins": [],
            }),
            _ => Value::Null,
        };
        drop(store);
        Box::pin(async move {
            // A PC bridge round trip is never instant.
            tokio::time::sleep(Duration::from_millis(5)).await;
            Ok(out)
        })
    }

    fn get_backend_plugins_config(&self) -> BoxFuture<'_, Map<String, Value>> {
        let m = self.cfg.lock().unwrap().clone();
        Box::pin(async move { m })
    }

    fn update_backend_plugins_config(&self, updater: ConfigUpdaterFn) -> BoxFuture<'_, ()> {
        updater(&mut self.cfg.lock().unwrap());
        Box::pin(async {})
    }

    fn get_fallback_snapshot(&self) -> BoxFuture<'_, Option<Value>> {
        Box::pin(async {
            Some(json!({
                "charIndex": 0, "chatIndex": 0, "charName": "Bench", "chatUuid": "chat-1",
            }))
        })
    }

    fn run_llm(&self, _req: Value, _plugin_name: &str) -> BoxFuture<'_, Value> {
        Box::pin(async { json!({ "type": "success", "result": "ok" }) })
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

fn ms(t: Instant) -> f64 {
    (t.elapsed().as_secs_f64() * 10_000.0).round() / 10.0
}

fn text_len(v: &Value) -> usize {
    match v {
        Value::String(s) => s.len(),
        Value::Array(a) => a.iter().map(text_len).sum(),
        _ => 0,
    }
}

/// `(node id, label)` of enabled buttons, in document order.
fn buttons(html: &str) -> Vec<(u64, String)> {
    let mut out = Vec::new();
    for part in html.split("<button").skip(1) {
        let (tag, rest) = part.split_once('>').unwrap_or((part, ""));
        if tag.contains(" disabled") {
            continue;
        }
        let attr = |name: &str| {
            tag.split(&format!("{name}=\""))
                .nth(1)
                .and_then(|s| s.split('"').next())
                .map(str::to_string)
        };
        let Some(nid) = attr("data-rs-vm-nid").and_then(|s| s.parse().ok()) else {
            continue;
        };
        let body = rest.split("</button").next().unwrap_or("");
        let mut text = String::new();
        let mut depth = 0i32;
        for c in body.chars() {
            match c {
                '<' => depth += 1,
                '>' => depth -= 1,
                _ if depth == 0 => text.push(c),
                _ => {}
            }
        }
        let label = attr("aria-label").unwrap_or_else(|| text.trim().to_string());
        out.push((nid, label.chars().take(24).collect()));
    }
    out
}

#[tokio::main]
async fn main() {
    if let Ok(filter) = std::env::var("RUST_LOG") {
        tracing_subscriber::fmt().with_env_filter(filter).init();
    }
    let mut argv = std::env::args().skip(1);
    let path = argv
        .next()
        .expect("usage: live_gui_bench <plugin.js> [entryId]");
    let entry_id = argv.next().unwrap_or_default();
    let script = std::fs::read_to_string(&path).expect("read plugin");
    let host = Arc::new(FakePc::default());
    let adapter = PluginAdapter::new(
        host.clone(),
        PluginAdapterOptions {
            persist_disabled: true,
            ..Default::default()
        },
    );

    let t = Instant::now();
    let list = adapter
        .add_custom_plugin("bench.js", &script, true)
        .await
        .expect("add plugin");
    let p = &list[0];
    println!(
        "boot            {:>8} ms  loaded={} ui={:?} err={}",
        ms(t),
        p.loaded,
        p.ui_items.iter().map(|u| u.id.as_str()).collect::<Vec<_>>(),
        p.last_error
    );
    let name = p.name.clone();
    tokio::time::sleep(Duration::from_millis(1500)).await;

    let mut last_html = String::new();
    let mut view = LiveGuiClientView::default();
    let seen = |res: &Value| LiveGuiClientView {
        rev: res["rev"].as_str().unwrap_or("").into(),
        styles_rev: res["stylesRev"].as_str().unwrap_or("").into(),
    };
    for i in 0..2 {
        let t = Instant::now();
        let res = adapter
            .open_live_backend_gui(&name, &entry_id, false)
            .await
            .expect("open");
        println!(
            "open #{i}         {:>8} ms  entry={} html={}B styles={}B hasContent={} closed={} err={} diag={}",
            ms(t),
            res["entryId"],
            text_len(&res["html"]),
            text_len(&res["styles"]),
            res["hasContent"],
            res["closed"],
            res["error"],
            res["diagnostics"]
        );
        last_html = res["html"].as_str().unwrap_or("").to_string();
        view = seen(&res);
    }
    tokio::time::sleep(Duration::from_millis(1500)).await;

    let t = Instant::now();
    let p1 = adapter.poll_live_backend_gui(&name, &view).await;
    view = seen(&p1);
    println!(
        "poll after open {:>8} ms  unchanged={}",
        ms(t),
        p1["unchanged"]
    );
    if let Some(h) = p1["html"].as_str() {
        last_html = h.to_string();
    }
    let t = Instant::now();
    for _ in 0..10 {
        let _ = adapter.poll_live_backend_gui(&name, &view).await;
    }
    println!("poll idle x10   {:>8} ms avg", ms(t) / 10.0);

    let t = Instant::now();
    for _ in 0..5 {
        let _ = adapter.get_floating_ui_state(true).await;
    }
    println!("floating ui x5  {:>8} ms avg", ms(t) / 5.0);

    let btns = buttons(&last_html);
    println!("buttons: {}", btns.len());
    for (nid, label) in btns.iter().take(12) {
        let t = Instant::now();
        let ev = adapter
            .dispatch_live_backend_gui_event(
                LiveGuiEventOptions {
                    plugin_name: name.clone(),
                    node_id: *nid,
                    event_type: "click".into(),
                    x: 24.0,
                    y: 24.0,
                    ..Default::default()
                },
                &view,
            )
            .await;
        if let Ok(v) = &ev {
            view = seen(v);
        }
        match ev {
            Ok(v) => println!(
                "click {nid:<8}  {:>8} ms  '{label}' matched={} unchanged={} closed={} html={}B",
                ms(t),
                v["matched"],
                v["unchanged"],
                v["closed"],
                text_len(&v["html"]),
            ),
            Err(e) => println!("click {nid} failed: {e}"),
        }
    }

    let snap = json!({
        "charIndex": 0, "chatIndex": 0, "charName": "Bench", "chatUuid": "chat-1",
        "messages": (0..40).map(|i| json!({
            "index": i,
            "role": if i % 2 == 0 { "user" } else { "char" },
            "raw": format!("message {i}"),
            "html": format!("<p>message {i} {}</p>", "lorem ipsum ".repeat(60)),
            "chatId": format!("m-{i}"),
        })).collect::<Vec<_>>(),
    });
    for i in 0..3 {
        let t = Instant::now();
        let _ = adapter.sync_and_project_chat_surface(&snap).await;
        println!("surface sync #{i} {:>8} ms", ms(t));
    }
    let mut calls: Vec<_> = host.calls.lock().unwrap().clone().into_iter().collect();
    calls.sort();
    println!("rpc calls: {calls:?}");
    adapter.dispose().await;
}
