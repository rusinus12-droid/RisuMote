// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! Activity and live-generation tracking (SSE feed).

#[allow(unused_imports)]
use super::*;

#[derive(Clone, Debug)]
pub(crate) struct ActivityEntry {
    pub(crate) id: u64,
    pub(crate) kind: String,
    pub(crate) stage: String,
    pub(crate) step: u64,
    pub(crate) total: u64,
    pub(crate) name: String,
    pub(crate) phase: String,
    pub(crate) started_at: u64,
}

#[derive(Clone, Debug)]
pub(crate) struct RecentActivityEntry {
    pub(crate) id: u64,
    pub(crate) kind: String,
    pub(crate) stage: String,
    pub(crate) step: u64,
    pub(crate) total: u64,
    pub(crate) name: String,
    pub(crate) phase: String,
    pub(crate) ended_at: u64,
}

#[derive(Clone, Debug)]
pub(crate) struct LiveGeneration {
    pub(crate) id: u64,
    pub(crate) active: bool,
    pub(crate) status: String,
    pub(crate) source: String,
    pub(crate) provider: String,
    pub(crate) profile_name: String,
    pub(crate) provider_type: String,
    pub(crate) model: String,
    pub(crate) output_tokens: u64,
    pub(crate) token_estimated: bool,
    pub(crate) started_at: u64,
    pub(crate) first_token_at: u64,
    pub(crate) ended_at: u64,
    pub(crate) error: String,
    pub(crate) last_broadcast_ms: u64,
}

#[derive(Default)]
pub(crate) struct ActivityInner {
    pub(crate) seq: u64,
    pub(crate) next_id: u64,
    pub(crate) active_map: BTreeMap<u64, ActivityEntry>,
    pub(crate) recent_list: Vec<RecentActivityEntry>,
    pub(crate) generation: Option<LiveGeneration>,
    pub(crate) cleanup_handle: Option<tokio::task::AbortHandle>,
    pub(crate) gen_cleanup_handle: Option<tokio::task::AbortHandle>,
}

pub struct ActivityTracker {
    pub(crate) inner: Mutex<ActivityInner>,
    pub(crate) tx: broadcast::Sender<Value>,
}

impl ActivityTracker {
    pub fn new() -> Arc<Self> {
        let (tx, _) = broadcast::channel(64);
        Arc::new(Self {
            inner: Mutex::new(ActivityInner::default()),
            tx,
        })
    }

    pub fn subscribe(&self) -> broadcast::Receiver<Value> {
        self.tx.subscribe()
    }

    pub(crate) fn build_generation_locked(inner: &ActivityInner, now: u64) -> Value {
        let Some(ref g) = inner.generation else {
            return Value::Null;
        };
        if !g.active && g.ended_at > 0 && now.saturating_sub(g.ended_at) > 5000 {
            return Value::Null;
        }
        let end_ref = if g.active {
            now
        } else if g.ended_at > 0 {
            g.ended_at
        } else {
            now
        };
        let elapsed_ms = end_ref.saturating_sub(g.started_at);
        let rate_win = if g.first_token_at > 0 {
            end_ref.saturating_sub(g.first_token_at).max(200)
        } else {
            elapsed_ms.max(250)
        };
        let tok_per_sec = if g.output_tokens > 0 {
            (((g.output_tokens as f64) / ((rate_win as f64) / 1000.0)) * 10.0).round() / 10.0
        } else {
            0.0
        };
        json!({
            "id": g.id,
            "active": g.active,
            "status": g.status,
            "source": g.source,
            "provider": g.provider,
            "profileName": g.profile_name,
            "providerType": g.provider_type,
            "model": g.model,
            "outputTokens": g.output_tokens,
            "tokenEstimated": g.token_estimated,
            "tokPerSec": tok_per_sec,
            "startedAt": g.started_at,
            "firstTokenAt": g.first_token_at,
            "endedAt": g.ended_at,
            "elapsedMs": elapsed_ms,
            "error": g.error,
        })
    }

    pub(crate) fn build_snapshot_locked(inner: &mut ActivityInner, now: u64) -> Value {
        inner
            .recent_list
            .retain(|x| now.saturating_sub(x.ended_at) < 1400);
        let active: Vec<Value> = inner
            .active_map
            .values()
            .map(|e| {
                json!({
                    "id": e.id,
                    "kind": e.kind,
                    "stage": e.stage,
                    "step": e.step,
                    "total": e.total,
                    "name": e.name,
                    "phase": e.phase,
                    "startedAt": e.started_at,
                })
            })
            .collect();
        let start = inner.recent_list.len().saturating_sub(4);
        let recent: Vec<Value> = inner.recent_list[start..]
            .iter()
            .map(|e| {
                json!({
                    "id": e.id,
                    "kind": e.kind,
                    "stage": e.stage,
                    "step": e.step,
                    "total": e.total,
                    "name": e.name,
                    "phase": e.phase,
                    "endedAt": e.ended_at,
                })
            })
            .collect();
        let generation = Self::build_generation_locked(inner, now);
        json!({
            "seq": inner.seq,
            "active": active,
            "recent": recent,
            "generation": generation,
        })
    }

    pub fn snapshot(&self) -> Value {
        let now = now_ms();
        let mut inner = self.inner.lock().unwrap();
        Self::build_snapshot_locked(&mut inner, now)
    }

    pub fn live_generation_snapshot(&self) -> Value {
        let now = now_ms();
        let inner = self.inner.lock().unwrap();
        Self::build_generation_locked(&inner, now)
    }

    pub(crate) fn schedule_recent_cleanup(self: &Arc<Self>) {
        let Ok(rt) = tokio::runtime::Handle::try_current() else {
            return;
        };
        let weak = Arc::downgrade(self);
        let handle = rt
            .spawn(async move {
                loop {
                    tokio::time::sleep(Duration::from_millis(1450)).await;
                    let Some(tracker) = weak.upgrade() else {
                        break;
                    };
                    let (snap_opt, again) = {
                        let now = now_ms();
                        let mut inner = tracker.inner.lock().unwrap();
                        inner.cleanup_handle = None;
                        inner.seq += 1;
                        let snap = Self::build_snapshot_locked(&mut inner, now);
                        let has_recent = !inner.recent_list.is_empty();
                        (Some(snap), has_recent)
                    };
                    if let Some(snap) = snap_opt {
                        let _ = tracker.tx.send(snap);
                    }
                    if !again {
                        break;
                    }
                }
            })
            .abort_handle();
        let mut inner = self.inner.lock().unwrap();
        if let Some(prev) = inner.cleanup_handle.replace(handle) {
            prev.abort();
        }
    }

    pub fn begin_activity(
        &self,
        kind: &str,
        stage: &str,
        step: u64,
        total: u64,
        name: &str,
        phase: &str,
    ) -> String {
        let now = now_ms();
        let (id, snap) = {
            let mut inner = self.inner.lock().unwrap();
            inner.next_id += 1;
            let id = inner.next_id;
            inner.active_map.insert(
                id,
                ActivityEntry {
                    id,
                    kind: if kind.is_empty() {
                        "plugin_hook".to_string()
                    } else {
                        kind.to_string()
                    },
                    stage: stage.to_string(),
                    step,
                    total,
                    name: if name.is_empty() {
                        "플러그인".to_string()
                    } else {
                        name.to_string()
                    },
                    phase: phase.to_string(),
                    started_at: now,
                },
            );
            inner.seq += 1;
            (id, Self::build_snapshot_locked(&mut inner, now))
        };
        let _ = self.tx.send(snap);
        id.to_string()
    }

    pub fn update_activity(&self, id_str: &str, phase: Option<&str>, name: Option<&str>) {
        let Ok(id) = id_str.parse::<u64>() else {
            return;
        };
        let now = now_ms();
        let snap = {
            let mut inner = self.inner.lock().unwrap();
            let Some(cur) = inner.active_map.get_mut(&id) else {
                return;
            };
            if let Some(p) = phase {
                cur.phase = p.to_string();
            }
            if let Some(n) = name.filter(|s| !s.is_empty()) {
                cur.name = n.to_string();
            }
            inner.seq += 1;
            Self::build_snapshot_locked(&mut inner, now)
        };
        let _ = self.tx.send(snap);
    }

    pub fn end_activity(self: &Arc<Self>, id_opt: Option<&str>) {
        let Some(id) = id_opt.and_then(|s| s.parse::<u64>().ok()) else {
            return;
        };
        let now = now_ms();
        let (snap, need_cleanup) = {
            let mut inner = self.inner.lock().unwrap();
            let Some(removed) = inner.active_map.remove(&id) else {
                return;
            };
            inner.recent_list.push(RecentActivityEntry {
                id: removed.id,
                kind: removed.kind,
                stage: removed.stage,
                step: removed.step,
                total: removed.total,
                name: removed.name,
                phase: removed.phase,
                ended_at: now,
            });
            if inner.recent_list.len() > 10 {
                let drop_n = inner.recent_list.len() - 10;
                inner.recent_list.drain(..drop_n);
            }
            inner.seq += 1;
            let snap = Self::build_snapshot_locked(&mut inner, now);
            let need_cleanup = !inner.recent_list.is_empty() && inner.cleanup_handle.is_none();
            (snap, need_cleanup)
        };
        let _ = self.tx.send(snap);
        if need_cleanup {
            self.schedule_recent_cleanup();
        }
    }
}

pub(crate) struct ActivityGenerationTracker(pub(crate) Arc<ActivityTracker>);

impl GenerationTracker for ActivityGenerationTracker {
    fn begin_generation(&self, info: GenerationStartInfo) -> u64 {
        let now = now_ms();
        let (id, snap) = {
            let mut inner = self.0.inner.lock().unwrap();
            if let Some(prev) = inner.gen_cleanup_handle.take() {
                prev.abort();
            }
            inner.next_id += 1;
            let id = inner.next_id;
            inner.generation = Some(LiveGeneration {
                id,
                active: true,
                status: "generating".to_string(),
                source: if info.source.is_empty() {
                    "llm".to_string()
                } else {
                    info.source
                },
                provider: if info.provider.is_empty() {
                    "LLM".to_string()
                } else {
                    info.provider
                },
                profile_name: info.profile_name,
                provider_type: info.provider_type,
                model: info.model,
                output_tokens: 0,
                token_estimated: true,
                started_at: now,
                first_token_at: 0,
                ended_at: 0,
                error: String::new(),
                last_broadcast_ms: now,
            });
            inner.seq += 1;
            (id, ActivityTracker::build_snapshot_locked(&mut inner, now))
        };
        let _ = self.0.tx.send(snap);
        id
    }

    fn progress_generation(&self, id: u64, text: &str, model: Option<&str>, usage: Option<&Value>) {
        let now = now_ms();
        let snap_opt = {
            let mut inner = self.0.inner.lock().unwrap();
            let Some(ref mut g) = inner.generation else {
                return;
            };
            if g.id != id || !g.active {
                return;
            }
            if let Some(m) = model.filter(|s| !s.is_empty()) {
                g.model = m.to_string();
            }
            if let Some(exact) = extract_completion_tokens(usage).filter(|&n| n > 0) {
                g.output_tokens = exact;
                g.token_estimated = false;
            } else if !text.is_empty() {
                let est = estimate_output_tokens(text);
                if est > g.output_tokens {
                    g.output_tokens = est;
                    g.token_estimated = true;
                }
            }
            if g.first_token_at == 0 && (g.output_tokens > 0 || !text.is_empty()) {
                g.first_token_at = now;
            }
            if now.saturating_sub(g.last_broadcast_ms) >= 250 {
                g.last_broadcast_ms = now;
                inner.seq += 1;
                Some(ActivityTracker::build_snapshot_locked(&mut inner, now))
            } else {
                None
            }
        };
        if let Some(snap) = snap_opt {
            let _ = self.0.tx.send(snap);
        }
    }

    fn end_generation(
        &self,
        id: u64,
        ok: bool,
        text: &str,
        model: Option<&str>,
        usage: Option<&Value>,
        error: &str,
    ) {
        let now = now_ms();
        let snap = {
            let mut inner = self.0.inner.lock().unwrap();
            if let Some(prev) = inner.gen_cleanup_handle.take() {
                prev.abort();
            }
            let Some(ref mut g) = inner.generation else {
                return;
            };
            if g.id != id || !g.active {
                return;
            }
            if let Some(m) = model.filter(|s| !s.is_empty()) {
                g.model = m.to_string();
            }
            if let Some(exact) = extract_completion_tokens(usage).filter(|&n| n > 0) {
                g.output_tokens = exact;
                g.token_estimated = false;
            } else if !text.is_empty() {
                let est = estimate_output_tokens(text);
                if est > g.output_tokens {
                    g.output_tokens = est;
                    g.token_estimated = true;
                }
            }
            g.active = false;
            g.ended_at = now;
            g.status = if ok {
                "done".to_string()
            } else {
                "error".to_string()
            };
            g.error = if ok {
                String::new()
            } else if error.is_empty() {
                "요청 오류".to_string()
            } else {
                error.to_string()
            };
            inner.seq += 1;
            ActivityTracker::build_snapshot_locked(&mut inner, now)
        };
        let _ = self.0.tx.send(snap);

        if let Ok(rt) = tokio::runtime::Handle::try_current() {
            let weak = Arc::downgrade(&self.0);
            let handle = rt
                .spawn(async move {
                    tokio::time::sleep(Duration::from_millis(5100)).await;
                    let Some(tracker) = weak.upgrade() else {
                        return;
                    };
                    let snap_opt = {
                        let now = now_ms();
                        let mut inner = tracker.inner.lock().unwrap();
                        inner.gen_cleanup_handle = None;
                        if inner
                            .generation
                            .as_ref()
                            .is_some_and(|g| g.id == id && !g.active)
                        {
                            inner.generation = None;
                            inner.seq += 1;
                            Some(ActivityTracker::build_snapshot_locked(&mut inner, now))
                        } else {
                            None
                        }
                    };
                    if let Some(snap) = snap_opt {
                        let _ = tracker.tx.send(snap);
                    }
                })
                .abort_handle();
            let mut inner = self.0.inner.lock().unwrap();
            if inner
                .generation
                .as_ref()
                .is_some_and(|g| g.id == id && !g.active)
            {
                if let Some(prev) = inner.gen_cleanup_handle.replace(handle) {
                    prev.abort();
                }
            } else {
                handle.abort();
            }
        }
    }
}
