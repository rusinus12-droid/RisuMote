//! Per-plugin isolated QuickJS-NG (`rquickjs`) runtime actor and native host bindings.

use std::cell::RefCell;
use std::collections::HashMap;
use std::io::Write;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use aes_gcm::aead::{Aead, Payload};
use aes_gcm::{Aes128Gcm, Aes256Gcm, KeyInit, Nonce};
use base64::Engine as _;
use flate2::write::{
    DeflateDecoder, DeflateEncoder, GzDecoder, GzEncoder, ZlibDecoder, ZlibEncoder,
};
use flate2::Compression;
use hmac::{Hmac, Mac};
use rand::RngCore;
use rquickjs::{Context, Ctx, Error as QjsError, Function, Runtime, TypedArray, Value as QjsVal};
use serde_json::{json, Value};
use sha1::Sha1;
use sha2::{Digest, Sha256, Sha384, Sha512};
use tokio::sync::{mpsc, oneshot};
use url::Url;

use crate::types::BoxFuture;

const WEB_SHIMS_JS: &str = include_str!("../js/web_shims.js");
const HEADLESS_DOM_JS: &str = include_str!("../js/headless_dom.js");
const PLUGIN_BOOTSTRAP_JS: &str = include_str!("../js/plugin_bootstrap.js");

const SYNC_CPU_TIMEOUT_MS: u64 = 5000;

type HmacSha1 = Hmac<Sha1>;
type HmacSha256 = Hmac<Sha256>;
type HmacSha384 = Hmac<Sha384>;
type HmacSha512 = Hmac<Sha512>;

fn epoch_ms_u64() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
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
    TimerFired {
        timer_id: u64,
        is_interval: bool,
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

pub struct PluginVmHandle {
    pub plugin_name: String,
    tx: mpsc::UnboundedSender<VmMsg>,
    next_req_id: AtomicU64,
    timers: Arc<StdMutex<HashMap<u64, tokio::task::AbortHandle>>>,
    thread: Option<JoinHandle<()>>,
}

impl PluginVmHandle {
    pub fn spawn(
        plugin_name: String,
        display_name: String,
        api_version: String,
        script: String,
        dispatcher: Arc<dyn VmHostDispatcher>,
        tokio_handle: tokio::runtime::Handle,
    ) -> Result<Self, String> {
        let (tx, mut rx) = mpsc::unbounded_channel::<VmMsg>();
        let timers: Arc<StdMutex<HashMap<u64, tokio::task::AbortHandle>>> =
            Arc::new(StdMutex::new(HashMap::new()));
        let (boot_tx, boot_rx) = std::sync::mpsc::sync_channel::<Result<(), String>>(1);

        let p_name_thread = plugin_name.clone();
        let tx_clone = tx.clone();
        let timers_clone = timers.clone();

        let thread = std::thread::Builder::new()
            .name(format!("qjs-{plugin_name}"))
            .spawn(move || {
                let res = run_vm_thread(
                    &p_name_thread,
                    &display_name,
                    &api_version,
                    &script,
                    dispatcher,
                    tokio_handle,
                    tx_clone,
                    timers_clone.clone(),
                    &mut rx,
                    &boot_tx,
                );
                if let Err(e) = res {
                    let _ = boot_tx.send(Err(e));
                }
                if let Ok(mut map) = timers_clone.lock() {
                    for (_, h) in map.drain() {
                        h.abort();
                    }
                }
            })
            .map_err(|e| format!("Failed to spawn QuickJS thread for {plugin_name}: {e}"))?;

        match boot_rx.recv() {
            Ok(Ok(())) => Ok(Self {
                plugin_name,
                tx,
                next_req_id: AtomicU64::new(1),
                timers,
                thread: Some(thread),
            }),
            Ok(Err(e)) => {
                let _ = thread.join();
                Err(e)
            }
            Err(_) => {
                let _ = thread.join();
                Err(format!(
                    "QuickJS thread terminated unexpectedly for {plugin_name}"
                ))
            }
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

    pub async fn shutdown(mut self) {
        if let Ok(mut map) = self.timers.lock() {
            for (_, h) in map.drain() {
                h.abort();
            }
        }
        let (ack_tx, ack_rx) = oneshot::channel();
        if self.tx.send(VmMsg::Shutdown { ack_tx }).is_ok() {
            let _ = tokio::time::timeout(Duration::from_millis(1200), ack_rx).await;
        }
        if let Some(handle) = self.thread.take() {
            let _ = tokio::task::spawn_blocking(move || {
                let _ = handle.join();
            })
            .await;
        }
    }
}

impl Drop for PluginVmHandle {
    fn drop(&mut self) {
        if let Ok(mut map) = self.timers.lock() {
            for (_, h) in map.drain() {
                h.abort();
            }
        }
    }
}

fn qjs_err_to_string(ctx: &Ctx<'_>, err: QjsError) -> String {
    match err {
        QjsError::Exception => {
            let exc = ctx.catch();
            if let Some(obj) = exc.as_object() {
                let msg = obj.get::<_, String>("message").ok().unwrap_or_default();
                let name = obj
                    .get::<_, String>("name")
                    .ok()
                    .unwrap_or_else(|| "Error".to_string());
                let stack = obj.get::<_, String>("stack").ok().unwrap_or_default();
                if !msg.is_empty() {
                    if !stack.is_empty() {
                        return format!("{name}: {msg}\n{stack}");
                    }
                    return format!("{name}: {msg}");
                }
            }
            if let Some(s) = exc.as_string().and_then(|s| s.to_string().ok()) {
                return s;
            }
            "JavaScript Exception".to_string()
        }
        other => other.to_string(),
    }
}

fn drain_jobs(ctx: &Context, deadline_ms: &Arc<AtomicU64>) {
    ctx.with(|c| {
        for _ in 0..256 {
            deadline_ms.store(epoch_ms_u64() + SYNC_CPU_TIMEOUT_MS, Ordering::Relaxed);
            let res = c.drain_jobs();
            deadline_ms.store(0, Ordering::Relaxed);
            match res {
                Ok(()) => break,
                Err(job_err) => {
                    tracing::warn!(error = ?job_err, "QuickJS pending job threw exception");
                }
            }
        }
    });
}

fn extract_u8_vec(val: &QjsVal<'_>) -> Vec<u8> {
    if let Ok(ta) = TypedArray::<u8>::from_value(val.clone()) {
        // SAFETY: We copy the underlying bytes immediately while holding no other JS borrows
        // and without invoking any JS code or mutating the runtime.
        if let Some(raw) = unsafe { ta.as_bytes() } {
            return raw.to_vec();
        }
    }
    if let Some(obj) = val.as_object() {
        if let Some(ab) = obj.as_array_buffer() {
            // SAFETY: Same as above; immediate copy with zero JS re-entrancy.
            if let Some(raw) = unsafe { ab.as_bytes() } {
                return raw.to_vec();
            }
        }
    }
    if let Some(s) = val.as_string().and_then(|s| s.to_string().ok()) {
        return s.into_bytes();
    }
    Vec::new()
}

fn native_utf8_encode<'js>(ctx: Ctx<'js>, s: String) -> rquickjs::Result<TypedArray<'js, u8>> {
    TypedArray::new(ctx, s.into_bytes())
}

fn native_utf8_decode(val: QjsVal<'_>, label: String) -> String {
    let bytes = extract_u8_vec(&val);
    let enc = label.trim().to_ascii_lowercase();
    if enc == "latin1" || enc == "iso-8859-1" || enc == "ascii" {
        bytes.iter().map(|&b| b as char).collect()
    } else {
        String::from_utf8_lossy(&bytes).into_owned()
    }
}

fn native_b64_encode(val: QjsVal<'_>) -> String {
    base64::engine::general_purpose::STANDARD.encode(extract_u8_vec(&val))
}

fn native_b64_decode<'js>(ctx: Ctx<'js>, b64: String) -> rquickjs::Result<TypedArray<'js, u8>> {
    let clean: String = b64.chars().filter(|c| !c.is_whitespace()).collect();
    let decoded = base64::engine::general_purpose::STANDARD
        .decode(clean.as_bytes())
        .unwrap_or_default();
    TypedArray::new(ctx, decoded)
}

fn native_random_bytes<'js>(ctx: Ctx<'js>, len: usize) -> rquickjs::Result<TypedArray<'js, u8>> {
    let safe_len = len.min(4 * 1024 * 1024);
    let mut buf = vec![0u8; safe_len];
    rand::thread_rng().fill_bytes(&mut buf);
    TypedArray::new(ctx, buf)
}

fn native_crypto_digest<'js>(
    ctx: Ctx<'js>,
    alg: String,
    data: QjsVal<'js>,
) -> rquickjs::Result<TypedArray<'js, u8>> {
    let bytes = extract_u8_vec(&data);
    let digest: Vec<u8> = match alg.as_str() {
        "SHA1" | "SHA-1" => Sha1::digest(&bytes).to_vec(),
        "SHA384" | "SHA-384" => Sha384::digest(&bytes).to_vec(),
        "SHA512" | "SHA-512" => Sha512::digest(&bytes).to_vec(),
        _ => Sha256::digest(&bytes).to_vec(),
    };
    TypedArray::new(ctx, digest)
}

fn compute_hmac(alg: &str, key: &[u8], data: &[u8]) -> Vec<u8> {
    match alg {
        "SHA1" | "SHA-1" => {
            let mut m = <HmacSha1 as Mac>::new_from_slice(key).expect("HMAC accepts any key");
            m.update(data);
            m.finalize().into_bytes().to_vec()
        }
        "SHA384" | "SHA-384" => {
            let mut m = <HmacSha384 as Mac>::new_from_slice(key).expect("HMAC accepts any key");
            m.update(data);
            m.finalize().into_bytes().to_vec()
        }
        "SHA512" | "SHA-512" => {
            let mut m = <HmacSha512 as Mac>::new_from_slice(key).expect("HMAC accepts any key");
            m.update(data);
            m.finalize().into_bytes().to_vec()
        }
        _ => {
            let mut m = <HmacSha256 as Mac>::new_from_slice(key).expect("HMAC accepts any key");
            m.update(data);
            m.finalize().into_bytes().to_vec()
        }
    }
}

fn native_crypto_hmac<'js>(
    ctx: Ctx<'js>,
    sign: bool,
    alg: String,
    key: QjsVal<'js>,
    sig: QjsVal<'js>,
    data: QjsVal<'js>,
) -> rquickjs::Result<QjsVal<'js>> {
    let k = extract_u8_vec(&key);
    let d = extract_u8_vec(&data);
    let s = extract_u8_vec(&sig);
    let tag = compute_hmac(&alg, &k, &d);
    if sign {
        Ok(TypedArray::new(ctx, tag)?.into_value())
    } else {
        let eq = tag.len() == s.len()
            && tag.iter().zip(s.iter()).fold(0u8, |a, (x, y)| a | (x ^ y)) == 0;
        Ok(QjsVal::new_bool(ctx, eq))
    }
}

fn native_crypto_pbkdf2<'js>(
    ctx: Ctx<'js>,
    alg: String,
    password: QjsVal<'js>,
    salt: QjsVal<'js>,
    iterations: f64,
    out_len: f64,
) -> rquickjs::Result<TypedArray<'js, u8>> {
    let iters = iterations.clamp(1.0, 10_000_000.0) as u32;
    let len = out_len.clamp(0.0, (1024 * 1024) as f64) as usize;
    let pw = extract_u8_vec(&password);
    let salt_b = extract_u8_vec(&salt);
    let mut dk = Vec::with_capacity(len);
    let mut block_idx: u32 = 1;
    while dk.len() < len {
        let mut msg = Vec::with_capacity(salt_b.len() + 4);
        msg.extend_from_slice(&salt_b);
        msg.extend_from_slice(&block_idx.to_be_bytes());
        let mut u = compute_hmac(&alg, &pw, &msg);
        let mut t = u.clone();
        for _ in 1..iters {
            u = compute_hmac(&alg, &pw, &u);
            for (tb, ub) in t.iter_mut().zip(u.iter()) {
                *tb ^= *ub;
            }
        }
        dk.extend_from_slice(&t);
        block_idx = block_idx.saturating_add(1);
    }
    dk.truncate(len);
    TypedArray::new(ctx, dk)
}

fn native_crypto_hkdf<'js>(
    ctx: Ctx<'js>,
    alg: String,
    ikm: QjsVal<'js>,
    salt: QjsVal<'js>,
    info: QjsVal<'js>,
    out_len: f64,
) -> rquickjs::Result<TypedArray<'js, u8>> {
    let len = out_len.clamp(0.0, (255 * 64) as f64) as usize;
    let ikm_b = extract_u8_vec(&ikm);
    let mut salt_b = extract_u8_vec(&salt);
    let info_b = extract_u8_vec(&info);
    let hash_len = match alg.as_str() {
        "SHA1" | "SHA-1" => 20,
        "SHA384" | "SHA-384" => 48,
        "SHA512" | "SHA-512" => 64,
        _ => 32,
    };
    if salt_b.is_empty() {
        salt_b = vec![0u8; hash_len];
    }
    if len > 255 * hash_len {
        let s = rquickjs::String::from_str(ctx.clone(), "HKDF requested length exceeds maximum")?;
        return Err(ctx.throw(s.into_value()));
    }
    let prk = compute_hmac(&alg, &salt_b, &ikm_b);
    let mut okm = Vec::with_capacity(len);
    let mut t_prev: Vec<u8> = Vec::new();
    let mut counter: u8 = 1;
    while okm.len() < len {
        let mut msg = Vec::with_capacity(t_prev.len() + info_b.len() + 1);
        msg.extend_from_slice(&t_prev);
        msg.extend_from_slice(&info_b);
        msg.push(counter);
        let t = compute_hmac(&alg, &prk, &msg);
        okm.extend_from_slice(&t);
        t_prev = t;
        counter = counter.wrapping_add(1);
    }
    okm.truncate(len);
    TypedArray::new(ctx, okm)
}

fn native_crypto_aes_gcm<'js>(
    ctx: Ctx<'js>,
    encrypt: bool,
    key: QjsVal<'js>,
    iv: QjsVal<'js>,
    aad: QjsVal<'js>,
    data: QjsVal<'js>,
) -> rquickjs::Result<TypedArray<'js, u8>> {
    let k = extract_u8_vec(&key);
    let iv_b = extract_u8_vec(&iv);
    let aad_b = extract_u8_vec(&aad);
    let d = extract_u8_vec(&data);
    if iv_b.len() != 12 {
        let s = rquickjs::String::from_str(ctx.clone(), "AES-GCM requires 12-byte IV")?;
        return Err(ctx.throw(s.into_value()));
    }
    let nonce = Nonce::from_slice(&iv_b);
    let payload = Payload {
        msg: &d,
        aad: &aad_b,
    };
    let out_res = if k.len() == 16 {
        let c = Aes128Gcm::new_from_slice(&k).unwrap();
        if encrypt {
            c.encrypt(nonce, payload)
        } else {
            c.decrypt(nonce, payload)
        }
    } else if k.len() == 32 {
        let c = Aes256Gcm::new_from_slice(&k).unwrap();
        if encrypt {
            c.encrypt(nonce, payload)
        } else {
            c.decrypt(nonce, payload)
        }
    } else {
        let s = rquickjs::String::from_str(ctx.clone(), "AES-GCM key must be 16 or 32 bytes")?;
        return Err(ctx.throw(s.into_value()));
    };
    let Ok(out) = out_res else {
        let s = rquickjs::String::from_str(ctx.clone(), "AES-GCM operation failed")?;
        return Err(ctx.throw(s.into_value()));
    };
    TypedArray::new(ctx, out)
}

fn native_compress<'js>(
    ctx: Ctx<'js>,
    fmt: String,
    data: QjsVal<'js>,
) -> rquickjs::Result<TypedArray<'js, u8>> {
    let d = extract_u8_vec(&data);
    let out = match fmt.as_str() {
        "deflate" => {
            let mut enc = ZlibEncoder::new(Vec::new(), Compression::default());
            let _ = enc.write_all(&d);
            enc.finish().unwrap_or_default()
        }
        "deflate-raw" => {
            let mut enc = DeflateEncoder::new(Vec::new(), Compression::default());
            let _ = enc.write_all(&d);
            enc.finish().unwrap_or_default()
        }
        _ => {
            let mut enc = GzEncoder::new(Vec::new(), Compression::default());
            let _ = enc.write_all(&d);
            enc.finish().unwrap_or_default()
        }
    };
    TypedArray::new(ctx, out)
}

fn native_decompress<'js>(
    ctx: Ctx<'js>,
    fmt: String,
    data: QjsVal<'js>,
) -> rquickjs::Result<TypedArray<'js, u8>> {
    let d = extract_u8_vec(&data);
    let out = match fmt.as_str() {
        "deflate" => {
            let mut dec = ZlibDecoder::new(Vec::new());
            let _ = dec.write_all(&d);
            dec.finish().unwrap_or_default()
        }
        "deflate-raw" => {
            let mut dec = DeflateDecoder::new(Vec::new());
            let _ = dec.write_all(&d);
            dec.finish().unwrap_or_default()
        }
        _ => {
            let mut dec = GzDecoder::new(Vec::new());
            let _ = dec.write_all(&d);
            dec.finish().unwrap_or_default()
        }
    };
    TypedArray::new(ctx, out)
}

#[allow(clippy::too_many_arguments)]
fn run_vm_thread(
    plugin_name: &str,
    display_name: &str,
    api_version: &str,
    script: &str,
    dispatcher: Arc<dyn VmHostDispatcher>,
    tokio_handle: tokio::runtime::Handle,
    tx: mpsc::UnboundedSender<VmMsg>,
    timers: Arc<StdMutex<HashMap<u64, tokio::task::AbortHandle>>>,
    rx: &mut mpsc::UnboundedReceiver<VmMsg>,
    boot_tx: &std::sync::mpsc::SyncSender<Result<(), String>>,
) -> Result<(), String> {
    let rt = Runtime::new().map_err(|e| format!("Runtime::new failed: {e}"))?;
    rt.set_memory_limit(256 * 1024 * 1024);
    rt.set_max_stack_size(8 * 1024 * 1024);

    let deadline_ms = Arc::new(AtomicU64::new(0));
    let dl_guard = deadline_ms.clone();
    rt.set_interrupt_handler(Some(Box::new(move || {
        let d = dl_guard.load(Ordering::Relaxed);
        d > 0 && epoch_ms_u64() >= d
    })));

    let ctx = Context::full(&rt).map_err(|e| format!("Context::full failed: {e}"))?;
    let pending_replies: PendingRepliesMap = Rc::new(RefCell::new(HashMap::new()));
    let started_at = Instant::now();

    let init_res: Result<(), String> = ctx.with(|c| {
        install_native_globals(
            &c,
            plugin_name,
            dispatcher.clone(),
            tokio_handle.clone(),
            tx.clone(),
            timers.clone(),
            pending_replies.clone(),
            started_at,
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
    });

    init_res?;
    drain_jobs(&ctx, &deadline_ms);

    // Evaluate user plugin script inside 5s CPU guard
    deadline_ms.store(epoch_ms_u64() + SYNC_CPU_TIMEOUT_MS, Ordering::Relaxed);
    let mut is_thenable = false;
    let eval_res: Result<(), String> = ctx.with(|c| {
        let mut opts = rquickjs::context::EvalOptions::default();
        opts.strict = false;
        let eval_val: QjsVal = match c.eval_with_options(script, opts) {
            Ok(v) => v,
            Err(e) => return Err(qjs_err_to_string(&c, e)),
        };

        if let Some(obj) = eval_val.as_object() {
            if let Ok(then_fn) = obj.get::<_, Function>("then") {
                is_thenable = true;
                let p_name_ok = plugin_name.to_string();
                let disp_ok = dispatcher.clone();
                let on_resolve = Function::new(c.clone(), move || {
                    disp_ok.handle_host_event(
                        p_name_ok.clone(),
                        "initSettled".to_string(),
                        json!({}),
                    );
                });
                let p_name = plugin_name.to_string();
                let disp = dispatcher.clone();
                let on_reject = Function::new(c.clone(), move |err: QjsVal| {
                    let msg = if let Some(eo) = err.as_object() {
                        eo.get::<_, String>("message")
                            .ok()
                            .unwrap_or_else(|| "Async init error".to_string())
                    } else if let Some(s) = err.as_string().and_then(|s| s.to_string().ok()) {
                        s
                    } else {
                        "Async init error".to_string()
                    };
                    disp.handle_host_event(
                        p_name.clone(),
                        "initError".to_string(),
                        json!({ "error": msg }),
                    );
                    disp.handle_host_event(p_name.clone(), "initSettled".to_string(), json!({}));
                });
                let _ = then_fn.call::<_, QjsVal>((on_resolve, on_reject));
            }
        }
        Ok(())
    });
    deadline_ms.store(0, Ordering::Relaxed);

    eval_res?;

    drain_jobs(&ctx, &deadline_ms);
    if !is_thenable {
        dispatcher.handle_host_event(
            plugin_name.to_string(),
            "initSettled".to_string(),
            json!({}),
        );
    }
    let _ = boot_tx.send(Ok(()));

    while let Some(msg) = rx.blocking_recv() {
        match msg {
            VmMsg::HostCallDone {
                call_id,
                ok,
                payload_json,
            } => {
                deadline_ms.store(epoch_ms_u64() + SYNC_CPU_TIMEOUT_MS, Ordering::Relaxed);
                ctx.with(|c| {
                    if let Ok(resolve_fn) = c.globals().get::<_, Function>("__rsResolveCall") {
                        let _ = resolve_fn.call::<_, ()>((call_id as f64, ok, payload_json));
                    }
                });
                deadline_ms.store(0, Ordering::Relaxed);
                drain_jobs(&ctx, &deadline_ms);
            }
            VmMsg::TimerFired {
                timer_id,
                is_interval,
            } => {
                if !is_interval {
                    if let Ok(mut map) = timers.lock() {
                        map.remove(&timer_id);
                    }
                }
                deadline_ms.store(epoch_ms_u64() + SYNC_CPU_TIMEOUT_MS, Ordering::Relaxed);
                ctx.with(|c| {
                    if let Ok(fire_fn) = c.globals().get::<_, Function>("__rsFireTimer") {
                        let _ = fire_fn.call::<_, ()>((timer_id as f64, is_interval));
                    }
                });
                deadline_ms.store(0, Ordering::Relaxed);
                drain_jobs(&ctx, &deadline_ms);
            }
            VmMsg::CallJs {
                req_id,
                method,
                args_json,
                reply_tx,
            } => {
                pending_replies.borrow_mut().insert(req_id, reply_tx);
                deadline_ms.store(epoch_ms_u64() + SYNC_CPU_TIMEOUT_MS, Ordering::Relaxed);
                ctx.with(|c| {
                    let invoke_res: rquickjs::Result<()> = (|| {
                        let inv: Function = c.globals().get("__rsInvokeFromHost")?;
                        inv.call((req_id as f64, method, args_json))
                    })();
                    if let Err(e) = invoke_res {
                        let msg = qjs_err_to_string(&c, e);
                        if let Some(tx_reply) = pending_replies.borrow_mut().remove(&req_id) {
                            let _ = tx_reply.send(Err(msg));
                        }
                    }
                });
                deadline_ms.store(0, Ordering::Relaxed);
                drain_jobs(&ctx, &deadline_ms);
            }
            VmMsg::Shutdown { ack_tx } => {
                if let Ok(mut map) = timers.lock() {
                    for (_, h) in map.drain() {
                        h.abort();
                    }
                }
                let _ = ack_tx.send(());
                break;
            }
        }
    }

    Ok(())
}

type PendingRepliesMap = Rc<RefCell<HashMap<u64, oneshot::Sender<Result<Value, String>>>>>;

#[allow(clippy::too_many_arguments)]
fn install_native_globals<'js>(
    ctx: &Ctx<'js>,
    plugin_name: &str,
    dispatcher: Arc<dyn VmHostDispatcher>,
    tokio_handle: tokio::runtime::Handle,
    tx: mpsc::UnboundedSender<VmMsg>,
    timers: Arc<StdMutex<HashMap<u64, tokio::task::AbortHandle>>>,
    pending_replies: PendingRepliesMap,
    started_at: Instant,
) -> rquickjs::Result<()> {
    let g = ctx.globals();

    // __native_dispatch(callId, op, payloadJson)
    {
        let p_name = plugin_name.to_string();
        let disp = dispatcher.clone();
        let th = tokio_handle.clone();
        let vm_tx = tx.clone();
        g.set(
            "__native_dispatch",
            Function::new(
                ctx.clone(),
                move |call_id: f64, op: String, payload_json: String| {
                    let cid = call_id as u64;
                    let args: Value = serde_json::from_str(&payload_json).unwrap_or(Value::Null);
                    let fut = disp.dispatch_host_call(p_name.clone(), op, args);
                    let tx_done = vm_tx.clone();
                    th.spawn(async move {
                        let (ok, payload_json) = match fut.await {
                            Ok(v) => (
                                true,
                                serde_json::to_string(&v).unwrap_or_else(|_| "null".into()),
                            ),
                            Err(e) => (false, json!({ "error": e }).to_string()),
                        };
                        let _ = tx_done.send(VmMsg::HostCallDone {
                            call_id: cid,
                            ok,
                            payload_json,
                        });
                    });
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
        let th = tokio_handle;
        let vm_tx = tx;
        let timers_set = timers.clone();
        g.set(
            "__native_set_timer",
            Function::new(
                ctx.clone(),
                move |timer_id: f64, delay_ms: f64, is_interval: bool| {
                    let tid = timer_id as u64;
                    let ms = delay_ms.clamp(0.0, 86_400_000.0) as u64;
                    let tx_t = vm_tx.clone();
                    let abort_handle = if is_interval {
                        let period = Duration::from_millis(ms.max(1));
                        th.spawn(async move {
                            let mut iv = tokio::time::interval(period);
                            iv.tick().await;
                            loop {
                                iv.tick().await;
                                if tx_t
                                    .send(VmMsg::TimerFired {
                                        timer_id: tid,
                                        is_interval: true,
                                    })
                                    .is_err()
                                {
                                    break;
                                }
                            }
                        })
                        .abort_handle()
                    } else {
                        th.spawn(async move {
                            if ms > 0 {
                                tokio::time::sleep(Duration::from_millis(ms)).await;
                            } else {
                                tokio::task::yield_now().await;
                            }
                            let _ = tx_t.send(VmMsg::TimerFired {
                                timer_id: tid,
                                is_interval: false,
                            });
                        })
                        .abort_handle()
                    };
                    if let Ok(mut map) = timers_set.lock() {
                        if let Some(old) = map.insert(tid, abort_handle) {
                            old.abort();
                        }
                    }
                },
            )?,
        )?;

        g.set(
            "__native_clear_timer",
            Function::new(ctx.clone(), move |timer_id: f64| {
                let tid = timer_id as u64;
                if let Ok(mut map) = timers.lock() {
                    if let Some(h) = map.remove(&tid) {
                        h.abort();
                    }
                }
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
        g.set(
            "__native_console",
            Function::new(
                ctx.clone(),
                move |level: String, text: String| match level.as_str() {
                    "error" => tracing::error!(plugin = %p_name, "[Plugin] {text}"),
                    "warn" => tracing::warn!(plugin = %p_name, "[Plugin] {text}"),
                    _ => tracing::info!(plugin = %p_name, "[Plugin] {text}"),
                },
            )?,
        )?;
    }
    {
        let p_name = plugin_name.to_string();
        let disp = dispatcher;
        g.set(
            "__native_host_event",
            Function::new(ctx.clone(), move |kind: String, payload_json: String| {
                let payload: Value = serde_json::from_str(&payload_json).unwrap_or(Value::Null);
                disp.handle_host_event(p_name.clone(), kind, payload);
            })?,
        )?;
    }

    Ok(())
}
