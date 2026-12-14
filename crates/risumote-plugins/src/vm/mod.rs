// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! Per-plugin isolated QuickJS-NG (`rquickjs`) runtime actor and native host bindings.

use std::cell::RefCell;
use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap};
use std::io::Write;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc as std_mpsc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use aes_gcm::aead::{Aead, Payload};
use aes_gcm::{Aes128Gcm, Aes256Gcm, KeyInit, Nonce};
use base64::Engine as _;
use flate2::write::{DeflateEncoder, GzEncoder, ZlibEncoder};
use flate2::Compression;
use futures_util::stream::{FuturesUnordered, StreamExt};
use hmac::{Hmac, Mac};
use rand::RngCore;
use rquickjs::function::This;
use rquickjs::{Context, Ctx, Error as QjsError, Function, Runtime, TypedArray, Value as QjsVal};
use serde_json::{json, Value};
use sha1::Sha1;
use sha2::{Digest, Sha256, Sha384, Sha512};
use tokio::sync::{mpsc, oneshot};
use url::Url;

use crate::types::BoxFuture;

mod timers;
use timers::*;
mod errors;
use errors::*;
mod natives;
use natives::*;

const WEB_SHIMS_JS: &str = concat!(
    include_str!("../../js/shims/00_core.js"),
    include_str!("../../js/shims/01_url_fetch_crypto.js"),
    include_str!("../../js/shims/02_storage_channels.js"),
    include_str!("../../js/shims/03_intl.js"),
);
const HEADLESS_DOM_JS: &str = concat!(
    include_str!("../../js/dom/00_compat_parser_selectors.js"),
    include_str!("../../js/dom/01_nodes.js"),
    include_str!("../../js/dom/02_layout_events.js"),
    include_str!("../../js/dom/03_surface_live.js"),
    include_str!("../../js/dom/04_globals_overlays.js"),
);
const PLUGIN_BOOTSTRAP_JS: &str = concat!(
    include_str!("../../js/bootstrap/00_state_fetch.js"),
    include_str!("../../js/bootstrap/01_risu_api.js"),
    include_str!("../../js/bootstrap/02_host_commands.js"),
);

/// Longest a plugin's top-level script may run before it is considered hung.
const BOOT_CPU_TIMEOUT_MS: u64 = 15_000;
/// Longest one event-loop turn (a hook, an event handler, its microtasks) may hold the VM.
/// Generous on purpose: the Node adapter had no limit here and an interrupted turn leaves the
/// plugin half-updated. A hung VM only blocks itself and is killed when it is unloaded.
const SYNC_CPU_TIMEOUT_MS: u64 = 60_000;
/// Queued host messages handled before due timers get their turn again.
const MESSAGES_PER_TURN: usize = 32;
const HOST_PAYLOAD_PARSE_TIMEOUT_MS: u64 = 30_000;

type HmacSha1 = Hmac<Sha1>;
type HmacSha256 = Hmac<Sha256>;
type HmacSha384 = Hmac<Sha384>;
type HmacSha512 = Hmac<Sha512>;

fn epoch_ms_u64() -> u64 {
    risumote_core::util::now_ms()
}

pub trait VmHostDispatcher: Send + Sync + 'static {
    fn dispatch_host_call(
        &self,
        plugin_name: String,
        op: String,
        args: Value,
    ) -> BoxFuture<'static, Result<Value, String>>;

    fn create_object_url(&self, plugin_name: String, bytes: Vec<u8>, mime: String) -> String;

    fn revoke_object_url(&self, url: String);

    fn web_storage_op(
        &self,
        plugin_name: String,
        scope: &str,
        op: &str,
        key: &str,
        val: &str,
    ) -> Value;

    fn handle_host_event(&self, plugin_name: String, kind: String, payload: Value);
}

enum VmMsg {
    HostCallDone {
        call_id: u64,
        ok: bool,
        payload_json: String,
    },
    CallJs {
        req_id: u64,
        method: String,
        args_json: String,
        reply_tx: oneshot::Sender<Result<Value, String>>,
    },
    Shutdown {
        ack_tx: oneshot::Sender<()>,
    },
}

type HostCallJob = (u64, BoxFuture<'static, Result<Value, String>>);

/// Drives one plugin's host calls on a single task. They start in the order the plugin issued
/// them and interleave only at await points, like async functions on a JS event loop, so two
/// un-awaited `setItem` calls can never overtake each other.
fn spawn_host_call_executor(
    handle: &tokio::runtime::Handle,
    vm_tx: std_mpsc::Sender<VmMsg>,
) -> mpsc::UnboundedSender<HostCallJob> {
    let (job_tx, mut job_rx) = mpsc::unbounded_channel::<HostCallJob>();
    handle.spawn(async move {
        let mut running = FuturesUnordered::new();
        let mut accepting = true;
        loop {
            tokio::select! {
                biased;
                job = job_rx.recv(), if accepting => match job {
                    Some((call_id, fut)) => running.push(async move { (call_id, fut.await) }),
                    // VM gone: finish what it already started (storage writes), then stop.
                    None => accepting = false,
                },
                Some((call_id, res)) = running.next(), if !running.is_empty() => {
                    let (ok, payload_json) = match res {
                        Ok(v) => (true, serde_json::to_string(&v).unwrap_or_else(|_| "null".into())),
                        Err(e) => (false, json!({ "error": e }).to_string()),
                    };
                    let _ = vm_tx.send(VmMsg::HostCallDone { call_id, ok, payload_json });
                }
                else => break,
            }
        }
    });
    job_tx
}

pub struct PluginVmHandle {
    pub plugin_name: String,
    tx: std_mpsc::Sender<VmMsg>,
    next_req_id: AtomicU64,
    killed: Arc<AtomicBool>,
}

impl PluginVmHandle {
    pub async fn spawn(
        plugin_name: String,
        display_name: String,
        api_version: String,
        script: Arc<str>,
        dispatcher: Arc<dyn VmHostDispatcher>,
        tokio_handle: tokio::runtime::Handle,
    ) -> Result<Self, String> {
        let (tx, rx) = std_mpsc::channel::<VmMsg>();
        let (boot_tx, boot_rx) = oneshot::channel::<Result<(), String>>();
        let killed = Arc::new(AtomicBool::new(false));

        let job_tx = spawn_host_call_executor(&tokio_handle, tx.clone());
        let boot = VmBoot {
            plugin_name: plugin_name.clone(),
            display_name,
            api_version,
            script,
            dispatcher,
            job_tx,
            killed: killed.clone(),
        };
        std::thread::Builder::new()
            .name(format!("qjs-{plugin_name}"))
            .stack_size(16 * 1024 * 1024)
            .spawn(move || run_vm_thread(boot, rx, boot_tx))
            .map_err(|e| format!("Failed to spawn QuickJS thread for {plugin_name}: {e}"))?;

        match boot_rx.await {
            Ok(Ok(())) => Ok(Self {
                plugin_name,
                tx,
                next_req_id: AtomicU64::new(1),
                killed,
            }),
            Ok(Err(e)) => Err(e),
            Err(_) => Err(format!(
                "QuickJS thread terminated unexpectedly for {plugin_name}"
            )),
        }
    }

    pub async fn call_js(
        &self,
        method: &str,
        args: Value,
        timeout_ms: u64,
    ) -> Result<Value, String> {
        let req_id = self.next_req_id.fetch_add(1, Ordering::Relaxed);
        let args_json = serde_json::to_string(&args).unwrap_or_else(|_| "{}".to_string());
        let (reply_tx, reply_rx) = oneshot::channel();
        self.tx
            .send(VmMsg::CallJs {
                req_id,
                method: method.to_string(),
                args_json,
                reply_tx,
            })
            .map_err(|_| format!("Plugin VM '{}' is closed", self.plugin_name))?;

        match tokio::time::timeout(Duration::from_millis(timeout_ms.max(50)), reply_rx).await {
            Ok(Ok(res)) => res,
            Ok(Err(_)) => Err(format!(
                "Plugin VM '{}' dropped response channel for '{method}'",
                self.plugin_name
            )),
            Err(_) => Err(format!(
                "Plugin VM '{}' timed out on '{method}' after {timeout_ms}ms",
                self.plugin_name
            )),
        }
    }

    /// Stops the VM: gracefully if it is responsive, otherwise by interrupting the running
    /// script. Other holders of this handle get "closed" errors from then on.
    pub async fn shutdown(&self) {
        let (ack_tx, ack_rx) = oneshot::channel();
        if self.tx.send(VmMsg::Shutdown { ack_tx }).is_ok() {
            let _ = tokio::time::timeout(Duration::from_millis(1200), ack_rx).await;
        }
        self.killed.store(true, Ordering::Relaxed);
    }
}

impl Drop for PluginVmHandle {
    fn drop(&mut self) {
        // The host-call executor holds a sender of its own, so the channel never closes by
        // itself; without this an unloaded plugin would keep running in the background.
        self.killed.store(true, Ordering::Relaxed);
        let (ack_tx, _) = oneshot::channel();
        let _ = self.tx.send(VmMsg::Shutdown { ack_tx });
    }
}

struct VmBoot {
    plugin_name: String,
    display_name: String,
    api_version: String,
    script: Arc<str>,
    dispatcher: Arc<dyn VmHostDispatcher>,
    job_tx: mpsc::UnboundedSender<HostCallJob>,
    killed: Arc<AtomicBool>,
}

struct VmRuntime {
    // Field order matters: the context must be dropped before its runtime.
    ctx: Context,
    _rt: Runtime,
    plugin_name: String,
    deadline_ms: Arc<AtomicU64>,
    killed: Arc<AtomicBool>,
    pending_replies: PendingRepliesMap,
    timers: Rc<RefCell<TimerQueue>>,
    script: Arc<str>,
}

impl VmRuntime {
    fn is_killed(&self) -> bool {
        self.killed.load(Ordering::Relaxed)
    }

    /// Runs one turn of JS plus the microtasks it queued.
    fn turn<R>(&self, cpu_timeout_ms: u64, f: impl FnOnce(&Ctx<'_>) -> R) -> R {
        self.deadline_ms
            .store(epoch_ms_u64() + cpu_timeout_ms, Ordering::Relaxed);
        let out = self.ctx.with(|c| f(&c));
        self.deadline_ms.store(0, Ordering::Relaxed);
        if !self.is_killed() {
            drain_jobs(&self.ctx, &self.deadline_ms, &self.script);
        }
        out
    }

    fn run_due_timers(&self) {
        let now = Instant::now();
        let seq_limit = self.timers.borrow().next_seq;
        while !self.is_killed() {
            let due = self.timers.borrow_mut().pop_due(now, seq_limit);
            let Some((timer_id, interval)) = due else {
                break;
            };
            self.turn(SYNC_CPU_TIMEOUT_MS, |c| {
                let Ok(fire_fn) = c.globals().get::<_, Function>("__rsFireTimer") else {
                    return;
                };
                if let Err(e) = fire_fn.call::<_, ()>((timer_id as f64, interval.is_some())) {
                    tracing::warn!(plugin = %self.plugin_name, error = %qjs_err_to_string(c, e), "QuickJS timer aborted");
                }
            });
            if let Some(period) = interval {
                self.timers.borrow_mut().rearm_interval(timer_id, period);
            }
        }
    }

    /// Returns false when the VM should stop.
    fn handle_message(&self, msg: VmMsg) -> bool {
        match msg {
            VmMsg::HostCallDone {
                call_id,
                ok,
                payload_json,
            } => self.handle_host_call_done(call_id, ok, payload_json),
            VmMsg::CallJs {
                req_id,
                method,
                args_json,
                reply_tx,
            } => self.handle_call_js(req_id, method, args_json, reply_tx),
            VmMsg::Shutdown { ack_tx } => {
                let _ = ack_tx.send(());
                return false;
            }
        }
        !self.is_killed()
    }

    fn handle_host_call_done(&self, call_id: u64, ok: bool, payload_json: String) {
        let payload_len = payload_json.len();
        let plugin_name = &self.plugin_name;
        self.turn(HOST_PAYLOAD_PARSE_TIMEOUT_MS, |c| {
            let Ok(resolve_fn) = c.globals().get::<_, Function>("__rsResolveCall") else {
                return;
            };
            let parsed = if payload_json.is_empty() {
                Ok(QjsVal::new_undefined(c.clone()))
            } else {
                c.json_parse(payload_json.into_bytes())
            };
            let call_res = match parsed {
                Ok(val) => resolve_fn.call::<_, ()>((call_id as f64, ok, val, true)),
                Err(e) => {
                    let err_str = qjs_err_to_string(c, e);
                    tracing::warn!(
                        plugin = %plugin_name,
                        call_id,
                        bytes = payload_len,
                        error = %err_str,
                        "QuickJS failed to parse HostCallDone JSON payload"
                    );
                    let err_json = json!({
                        "error": format!("Host payload JSON parse failed ({payload_len} bytes): {err_str}")
                    })
                    .to_string();
                    resolve_fn.call::<_, ()>((call_id as f64, false, err_json, false))
                }
            };
            if let Err(e) = call_res {
                tracing::warn!(
                    plugin = %plugin_name,
                    call_id,
                    bytes = payload_len,
                    error = %qjs_err_to_string(c, e),
                    "QuickJS __rsResolveCall failed"
                );
            }
        });
    }

    fn handle_call_js(
        &self,
        req_id: u64,
        method: String,
        args_json: String,
        reply_tx: oneshot::Sender<Result<Value, String>>,
    ) {
        // The caller gave up waiting while the VM was busy: skip pure reads instead of letting
        // them pile up in front of real work.
        if reply_tx.is_closed() && is_read_only_vm_method(&method) {
            return;
        }
        self.pending_replies.borrow_mut().insert(req_id, reply_tx);
        self.turn(SYNC_CPU_TIMEOUT_MS, |c| {
            let invoke_res: rquickjs::Result<()> = (|| {
                let inv: Function = c.globals().get("__rsInvokeFromHost")?;
                inv.call((req_id as f64, method, args_json))
            })();
            if let Err(e) = invoke_res {
                let msg = qjs_err_to_string(c, e);
                if let Some(tx_reply) = self.pending_replies.borrow_mut().remove(&req_id) {
                    let _ = tx_reply.send(Err(msg));
                }
            }
        });
    }
}

fn is_read_only_vm_method(method: &str) -> bool {
    matches!(
        method,
        "liveProbe"
            | "liveSerialize"
            | "getRootFloatingWidgets"
            | "getOverlaySnapshot"
            | "extractOverlayBlocks"
            | "extractChatSurface"
    )
}

/// The plugin's event loop: due timers, then queued host messages, then sleep until either.
fn run_vm_thread(
    boot: VmBoot,
    rx: std_mpsc::Receiver<VmMsg>,
    boot_tx: oneshot::Sender<Result<(), String>>,
) {
    let vm = match boot_vm(boot) {
        Ok(vm) => {
            let _ = boot_tx.send(Ok(()));
            vm
        }
        Err(e) => {
            let _ = boot_tx.send(Err(e));
            return;
        }
    };

    while !vm.is_killed() {
        vm.run_due_timers();

        let deadline = vm.timers.borrow_mut().next_deadline();
        let received = match deadline {
            Some(at) => rx.recv_timeout(at.saturating_duration_since(Instant::now())),
            None => rx
                .recv()
                .map_err(|_| std_mpsc::RecvTimeoutError::Disconnected),
        };
        let mut next = match received {
            Ok(msg) => Some(msg),
            Err(std_mpsc::RecvTimeoutError::Timeout) => continue,
            Err(std_mpsc::RecvTimeoutError::Disconnected) => return,
        };
        let mut budget = MESSAGES_PER_TURN;
        while let Some(msg) = next.take() {
            if !vm.handle_message(msg) {
                return;
            }
            budget -= 1;
            if budget > 0 {
                next = rx.try_recv().ok();
            }
        }
    }
}

fn boot_vm(boot: VmBoot) -> Result<VmRuntime, String> {
    let VmBoot {
        plugin_name,
        display_name,
        api_version,
        script,
        dispatcher,
        job_tx,
        killed,
    } = boot;
    let rt = Runtime::new().map_err(|e| format!("Runtime::new failed: {e}"))?;
    rt.set_memory_limit(1024 * 1024 * 1024);
    rt.set_max_stack_size(8 * 1024 * 1024);

    let deadline_ms = Arc::new(AtomicU64::new(0));
    let (dl_guard, kill_guard) = (deadline_ms.clone(), killed.clone());
    rt.set_interrupt_handler(Some(Box::new(move || {
        let d = dl_guard.load(Ordering::Relaxed);
        kill_guard.load(Ordering::Relaxed) || (d > 0 && epoch_ms_u64() >= d)
    })));

    let ctx = Context::full(&rt).map_err(|e| format!("Context::full failed: {e}"))?;
    let vm = VmRuntime {
        ctx,
        _rt: rt,
        plugin_name,
        deadline_ms,
        killed,
        pending_replies: Rc::new(RefCell::new(HashMap::new())),
        timers: Rc::new(RefCell::new(TimerQueue::default())),
        script,
    };
    let plugin_name = &vm.plugin_name;

    vm.ctx.with(|c| {
        install_native_globals(
            &c,
            plugin_name,
            vm.script.clone(),
            dispatcher.clone(),
            job_tx,
            vm.timers.clone(),
            vm.pending_replies.clone(),
            Instant::now(),
        )
        .map_err(|e| {
            format!(
                "Failed installing native globals: {}",
                qjs_err_to_string(&c, e)
            )
        })?;

        for (label, src) in [
            ("web_shims.js", WEB_SHIMS_JS),
            ("headless_dom.js", HEADLESS_DOM_JS),
            ("plugin_bootstrap.js", PLUGIN_BOOTSTRAP_JS),
        ] {
            if let Err(e) = c.eval::<(), _>(src) {
                return Err(format!(
                    "Boot script {label} failed: {}",
                    qjs_err_to_string(&c, e)
                ));
            }
        }

        let init_fn: Function = c
            .globals()
            .get("__rsInitPluginRealm")
            .map_err(|e| format!("Missing __rsInitPluginRealm: {}", qjs_err_to_string(&c, e)))?;
        let init_payload = json!({
            "pluginName": plugin_name,
            "displayName": display_name,
            "apiVersion": api_version,
        })
        .to_string();
        if let Err(e) = init_fn.call::<_, ()>((init_payload,)) {
            return Err(format!(
                "__rsInitPluginRealm failed: {}",
                qjs_err_to_string(&c, e)
            ));
        }

        Ok(())
    })?;
    drain_jobs(&vm.ctx, &vm.deadline_ms, &vm.script);

    // Evaluate the plugin script. Async plugins evaluate to a promise: report when it settles.
    let observes_promise = vm.turn(BOOT_CPU_TIMEOUT_MS, |c| -> Result<bool, String> {
        let mut opts = rquickjs::context::EvalOptions::default();
        opts.strict = false;
        let eval_val: QjsVal = c
            .eval_with_options(&*vm.script, opts)
            .map_err(|e| qjs_err_to_string(c, e))?;
        let Some(obj) = eval_val.as_object() else {
            return Ok(false);
        };
        let Ok(then_fn) = obj.get::<_, Function>("then") else {
            return Ok(false);
        };
        let p_name_ok = plugin_name.clone();
        let disp_ok = dispatcher.clone();
        let on_resolve = Function::new(c.clone(), move || {
            disp_ok.handle_host_event(p_name_ok.clone(), "initSettled".to_string(), json!({}));
        });
        let p_name = plugin_name.clone();
        let disp = dispatcher.clone();
        let on_reject = Function::new(c.clone(), move |err: QjsVal| {
            let msg = qjs_val_to_error_string(err);
            disp.handle_host_event(
                p_name.clone(),
                "initError".to_string(),
                json!({ "error": msg }),
            );
            disp.handle_host_event(p_name.clone(), "initSettled".to_string(), json!({}));
        });
        // `then` needs its promise as `this`; without it the call throws and neither callback
        // ever fires.
        match then_fn.call::<_, QjsVal>((This(obj.clone()), on_resolve, on_reject)) {
            Ok(_) => Ok(true),
            Err(e) => {
                tracing::warn!(plugin = %plugin_name, error = %qjs_err_to_string(c, e), "plugin init promise could not be observed");
                Ok(false)
            }
        }
    })?;
    if !observes_promise {
        dispatcher.handle_host_event(plugin_name.clone(), "initSettled".to_string(), json!({}));
    }
    Ok(vm)
}

type PendingRepliesMap = Rc<RefCell<HashMap<u64, oneshot::Sender<Result<Value, String>>>>>;

#[allow(clippy::too_many_arguments)]
fn install_native_globals<'js>(
    ctx: &Ctx<'js>,
    plugin_name: &str,
    script_src: Arc<str>,
    dispatcher: Arc<dyn VmHostDispatcher>,
    job_tx: mpsc::UnboundedSender<HostCallJob>,
    timers: Rc<RefCell<TimerQueue>>,
    pending_replies: PendingRepliesMap,
    started_at: Instant,
) -> rquickjs::Result<()> {
    let g = ctx.globals();

    // __native_dispatch(callId, op, payloadJson)
    {
        let p_name = plugin_name.to_string();
        let disp = dispatcher.clone();
        g.set(
            "__native_dispatch",
            Function::new(
                ctx.clone(),
                move |call_id: f64, op: String, payload_json: String| {
                    let args: Value = serde_json::from_str(&payload_json).unwrap_or(Value::Null);
                    let fut = disp.dispatch_host_call(p_name.clone(), op, args);
                    let _ = job_tx.send((call_id as u64, fut));
                },
            )?,
        )?;
    }

    // __native_reply(reqId, ok, payloadJson)
    {
        let pending = pending_replies;
        g.set(
            "__native_reply",
            Function::new(
                ctx.clone(),
                move |req_id: f64, ok: bool, payload_json: String| {
                    let rid = req_id as u64;
                    if let Some(reply_tx) = pending.borrow_mut().remove(&rid) {
                        let parsed: Value =
                            serde_json::from_str(&payload_json).unwrap_or(Value::Null);
                        if ok {
                            let _ = reply_tx.send(Ok(parsed));
                        } else {
                            let err_msg = parsed
                                .get("error")
                                .and_then(Value::as_str)
                                .unwrap_or("Host invocation error")
                                .to_string();
                            let _ = reply_tx.send(Err(err_msg));
                        }
                    }
                },
            )?,
        )?;
    }

    // __native_set_timer / __native_clear_timer
    {
        let timers_set = timers.clone();
        g.set(
            "__native_set_timer",
            Function::new(
                ctx.clone(),
                move |timer_id: f64, delay_ms: f64, is_interval: bool| {
                    let ms = delay_ms.clamp(0.0, 86_400_000.0) as u64;
                    let delay = Duration::from_millis(if is_interval { ms.max(1) } else { ms });
                    timers_set.borrow_mut().arm(
                        timer_id as u64,
                        delay,
                        is_interval.then_some(delay),
                    );
                },
            )?,
        )?;
        g.set(
            "__native_clear_timer",
            Function::new(ctx.clone(), move |timer_id: f64| {
                timers.borrow_mut().clear(timer_id as u64);
            })?,
        )?;
    }

    // Codec / Binary / WebCrypto native helpers
    g.set(
        "__native_utf8_encode",
        Function::new(ctx.clone(), native_utf8_encode)?,
    )?;
    g.set(
        "__native_utf8_decode",
        Function::new(ctx.clone(), native_utf8_decode)?,
    )?;
    g.set(
        "__native_b64_encode",
        Function::new(ctx.clone(), native_b64_encode)?,
    )?;
    g.set(
        "__native_b64_decode",
        Function::new(ctx.clone(), native_b64_decode)?,
    )?;
    g.set(
        "__native_random_bytes",
        Function::new(ctx.clone(), native_random_bytes)?,
    )?;
    g.set(
        "__native_crypto_digest",
        Function::new(ctx.clone(), native_crypto_digest)?,
    )?;
    g.set(
        "__native_crypto_hmac",
        Function::new(ctx.clone(), native_crypto_hmac)?,
    )?;
    g.set(
        "__native_crypto_pbkdf2",
        Function::new(ctx.clone(), native_crypto_pbkdf2)?,
    )?;
    g.set(
        "__native_crypto_hkdf",
        Function::new(ctx.clone(), native_crypto_hkdf)?,
    )?;
    g.set(
        "__native_crypto_aes_gcm",
        Function::new(ctx.clone(), native_crypto_aes_gcm)?,
    )?;
    g.set(
        "__native_crypto_rsa_sign",
        Function::new(ctx.clone(), native_crypto_rsa_sign)?,
    )?;
    g.set(
        "__native_compress",
        Function::new(ctx.clone(), native_compress)?,
    )?;
    g.set(
        "__native_decompress",
        Function::new(ctx.clone(), native_decompress)?,
    )?;

    // __native_parse_url
    g.set(
        "__native_parse_url",
        Function::new(ctx.clone(), |raw: String, base: Option<String>| -> String {
            let parsed = match base {
                Some(ref b) => Url::parse(b).and_then(|bu| bu.join(&raw)),
                None => Url::parse(&raw),
            };
            match parsed {
                Ok(u) => {
                    let protocol = format!("{}:", u.scheme());
                    let hostname = u.host_str().unwrap_or("").to_string();
                    let port = u.port().map(|p| p.to_string()).unwrap_or_default();
                    let host = if port.is_empty() {
                        hostname.clone()
                    } else {
                        format!("{hostname}:{port}")
                    };
                    let origin = if hostname.is_empty() {
                        "null".to_string()
                    } else {
                        format!("{protocol}//{host}")
                    };
                    let search = u
                        .query()
                        .filter(|q| !q.is_empty())
                        .map(|q| format!("?{q}"))
                        .unwrap_or_default();
                    let hash = u
                        .fragment()
                        .filter(|f| !f.is_empty())
                        .map(|f| format!("#{f}"))
                        .unwrap_or_default();
                    json!({
                        "ok": true,
                        "href": u.as_str(),
                        "origin": origin,
                        "protocol": protocol,
                        "username": u.username(),
                        "password": u.password().unwrap_or(""),
                        "host": host,
                        "hostname": hostname,
                        "port": port,
                        "pathname": u.path(),
                        "search": search,
                        "hash": hash,
                    })
                    .to_string()
                }
                Err(e) => json!({ "ok": false, "error": e.to_string() }).to_string(),
            }
        })?,
    )?;

    // Object URLs
    {
        let p_name = plugin_name.to_string();
        let disp = dispatcher.clone();
        g.set(
            "__native_create_object_url",
            Function::new(
                ctx.clone(),
                move |val: QjsVal<'_>, mime: String| -> String {
                    disp.create_object_url(p_name.clone(), extract_u8_vec(&val), mime)
                },
            )?,
        )?;
        let disp_rev = dispatcher.clone();
        g.set(
            "__native_revoke_object_url",
            Function::new(ctx.clone(), move |url: String| {
                disp_rev.revoke_object_url(url);
            })?,
        )?;
    }

    // Random UUID & Time
    g.set(
        "__native_random_uuid",
        Function::new(ctx.clone(), crate::storage::new_uuid_v4)?,
    )?;
    g.set(
        "__native_now_ms",
        Function::new(ctx.clone(), move || {
            started_at.elapsed().as_secs_f64() * 1000.0
        })?,
    )?;

    // Sync Web Storage
    {
        let p_name = plugin_name.to_string();
        let disp = dispatcher.clone();
        g.set(
            "__native_web_storage",
            Function::new(
                ctx.clone(),
                move |scope: String, op: String, key: String, val: String| -> String {
                    disp.web_storage_op(p_name.clone(), &scope, &op, &key, &val)
                        .to_string()
                },
            )?,
        )?;
    }

    // Console & Host Events
    {
        let p_name = plugin_name.to_string();
        let script_for_console = script_src.clone();
        g.set(
            "__native_console",
            Function::new(ctx.clone(), move |level: String, text: String| {
                let snippet = if level == "error" || level == "warn" {
                    extract_eval_script_snippet(&script_for_console, &text)
                } else {
                    None
                };
                match (level.as_str(), snippet) {
                    ("error", Some(ref snip)) => {
                        tracing::error!(plugin = %p_name, "[Plugin] {text} {snip}")
                    }
                    ("error", None) => tracing::error!(plugin = %p_name, "[Plugin] {text}"),
                    ("warn", Some(ref snip)) => {
                        tracing::warn!(plugin = %p_name, "[Plugin] {text} {snip}")
                    }
                    ("warn", None) => tracing::warn!(plugin = %p_name, "[Plugin] {text}"),
                    _ => tracing::info!(plugin = %p_name, "[Plugin] {text}"),
                }
            })?,
        )?;
    }
    {
        let p_name = plugin_name.to_string();
        let disp = dispatcher;
        g.set(
            "__native_host_event",
            Function::new(ctx.clone(), move |kind: String, payload_json: String| {
                let mut payload: Value = serde_json::from_str(&payload_json).unwrap_or(Value::Null);
                if kind == "console" {
                    if let Some(obj) = payload.as_object_mut() {
                        let lvl = obj.get("level").and_then(Value::as_str).unwrap_or("");
                        if lvl == "error" || lvl == "warn" {
                            if let Some(txt) = obj.get("text").and_then(Value::as_str) {
                                if let Some(snip) = extract_eval_script_snippet(&script_src, txt) {
                                    let combined = format!("{txt} {snip}");
                                    obj.insert("text".to_string(), Value::String(combined));
                                }
                            }
                        }
                    }
                }
                disp.handle_host_event(p_name.clone(), kind, payload);
            })?,
        )?;
    }

    Ok(())
}
