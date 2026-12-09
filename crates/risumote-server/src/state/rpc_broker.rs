// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! PC RPC broker (request/response correlation, connectivity).

#[allow(unused_imports)]
use super::*;

#[derive(Default)]
pub(crate) struct RpcInner {
    pub(crate) rpc_client_active: bool,
    pub(crate) pc_synced_once: bool,
    pub(crate) queue: VecDeque<Value>,
    pub(crate) waiters: VecDeque<oneshot::Sender<Vec<Value>>>,
    pub(crate) pending: HashMap<String, oneshot::Sender<Result<Value, String>>>,
}

pub struct RpcBroker {
    pub(crate) seq: AtomicU64,
    pub(crate) inner: Mutex<RpcInner>,
}

impl Default for RpcBroker {
    fn default() -> Self {
        Self::new()
    }
}

impl RpcBroker {
    pub fn new() -> Self {
        Self {
            seq: AtomicU64::new(0),
            inner: Mutex::new(RpcInner::default()),
        }
    }

    pub fn mark_client_active(&self) -> bool {
        let mut guard = self.inner.lock().expect("rpc lock poisoned");
        guard.rpc_client_active = true;
        let first = !guard.pc_synced_once;
        guard.pc_synced_once = true;
        first
    }

    pub fn is_connected(&self, pc_connected: bool, pc_last_seen: u64) -> bool {
        let active = self
            .inner
            .lock()
            .expect("rpc lock poisoned")
            .rpc_client_active;
        active
            && pc_connected
            && now_ms().saturating_sub(pc_last_seen)
                < crate::constants::PC_RPC_CONNECTED_THRESHOLD_MS
    }

    pub fn take_inline_calls(&self, max: usize) -> Vec<Value> {
        let mut guard = self.inner.lock().expect("rpc lock poisoned");
        if !guard.waiters.is_empty() || guard.queue.is_empty() {
            return Vec::new();
        }
        let n = max.min(guard.queue.len());
        guard.queue.drain(..n).collect()
    }

    pub async fn wait_for_calls(&self, timeout_ms: u64) -> Vec<Value> {
        let rx = {
            let mut guard = self.inner.lock().expect("rpc lock poisoned");
            if !guard.queue.is_empty() {
                let n = 64.min(guard.queue.len());
                return guard.queue.drain(..n).collect();
            }
            let (tx, rx) = oneshot::channel();
            guard.waiters.push_back(tx);
            rx
        };

        let mut rx = rx;
        match tokio::time::timeout(Duration::from_millis(timeout_ms), &mut rx).await {
            Ok(calls) => calls.unwrap_or_default(),
            Err(_) => {
                // Calls handed over in the instant the wait ran out must still reach the PC, or
                // they would sit unanswered until their own timeout.
                rx.close();
                rx.try_recv().unwrap_or_default()
            }
        }
    }

    pub(crate) fn flush_waiters_locked(guard: &mut RpcInner) {
        while !guard.queue.is_empty() {
            let Some(waiter) = guard.waiters.pop_front() else {
                break;
            };
            if waiter.is_closed() {
                continue;
            }
            let n = 64.min(guard.queue.len());
            let batch: Vec<Value> = guard.queue.drain(..n).collect();
            if let Err(unsent) = waiter.send(batch) {
                // Receiver dropped right as we sent: push back to front so nothing is lost.
                for item in unsent.into_iter().rev() {
                    guard.queue.push_front(item);
                }
            }
        }
    }

    pub async fn invoke(
        &self,
        pc_connected: bool,
        pc_last_seen: u64,
        op: &str,
        args: Vec<Value>,
        timeout: Duration,
    ) -> Result<Value, String> {
        if !self.is_connected(pc_connected, pc_last_seen) {
            return Err("PC RisuAI 브릿지 RPC가 연결되어 있지 않습니다.".to_string());
        }

        let seq = self.seq.fetch_add(1, Ordering::Relaxed) + 1;
        let id = format!("rpc_{seq}_{}", now_ms());
        let (tx, rx) = oneshot::channel();

        {
            let mut guard = self.inner.lock().expect("rpc lock poisoned");
            guard.pending.insert(id.clone(), tx);
            guard
                .queue
                .push_back(json!({ "id": id, "op": op, "args": args }));
            Self::flush_waiters_locked(&mut guard);
        }

        match tokio::time::timeout(timeout, rx).await {
            Ok(Ok(res)) => res,
            Ok(Err(_)) => Err(format!("Host RPC cancelled: {op}")),
            Err(_) => {
                let mut guard = self.inner.lock().expect("rpc lock poisoned");
                guard.pending.remove(&id);
                guard
                    .queue
                    .retain(|v| v.get("id").and_then(|x| x.as_str()) != Some(&id));
                Err(format!("Host RPC timeout: {op}"))
            }
        }
    }

    pub fn deliver_results(&self, results: Vec<Value>) {
        let mut guard = self.inner.lock().expect("rpc lock poisoned");
        for item in results {
            let Some(id) = item.get("id").and_then(|v| v.as_str()) else {
                continue;
            };
            let Some(tx) = guard.pending.remove(id) else {
                continue;
            };
            let ok = item.get("ok").and_then(|v| v.as_bool()).unwrap_or(false);
            if ok {
                let val = item.get("value").cloned().unwrap_or(Value::Null);
                let _ = tx.send(Ok(val));
            } else {
                let msg = item
                    .get("error")
                    .and_then(|v| v.as_str())
                    .unwrap_or("PC Host RPC error")
                    .to_string();
                let _ = tx.send(Err(msg));
            }
        }
    }

    pub fn shutdown(&self) {
        let mut guard = self.inner.lock().expect("rpc lock poisoned");
        while let Some(waiter) = guard.waiters.pop_front() {
            let _ = waiter.send(Vec::new());
        }
        for (_, tx) in guard.pending.drain() {
            let _ = tx.send(Err("Server shutting down".to_string()));
        }
        guard.queue.clear();
    }
}
