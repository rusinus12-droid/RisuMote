// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! Activity SSE stream and snapshot wait helpers.

#[allow(unused_imports)]
use super::*;

pub(crate) async fn get_activity_stream(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    peer: PeerIp,
) -> Response {
    if let Err(resp) = require_auth(&state, &headers, peer) {
        return resp;
    }

    let initial = state.activity_snapshot();
    let rx = state.activity.subscribe();
    let shutdown_rx = state.subscribe_shutdown();

    let combined: std::pin::Pin<Box<dyn Stream<Item = Result<Event, Infallible>> + Send>> =
        Box::pin(futures_util::stream::unfold(
            (Some(initial), rx, shutdown_rx),
            |(mut initial_opt, mut rx, mut shutdown_rx)| async move {
                if let Some(init) = initial_opt.take() {
                    if *shutdown_rx.borrow() {
                        return None;
                    }
                    let ev =
                        Event::default().data(serde_json::to_string(&init).unwrap_or_default());
                    return Some((Ok(ev), (None, rx, shutdown_rx)));
                }
                loop {
                    if *shutdown_rx.borrow() {
                        return None;
                    }
                    tokio::select! {
                        biased;
                        _ = shutdown_rx.changed() => return None,
                        msg = rx.recv() => match msg {
                            Ok(val) => {
                                if let Ok(s) = serde_json::to_string(&val) {
                                    return Some((Ok(Event::default().data(s)), (None, rx, shutdown_rx)));
                                }
                            }
                            Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                            Err(tokio::sync::broadcast::error::RecvError::Closed) => return None,
                        }
                    }
                }
            },
        ));

    let sse = Sse::new(combined).keep_alive(
        KeepAlive::new()
            .interval(Duration::from_secs(20))
            .text("keepalive"),
    );

    let mut resp = sse.into_response();
    let mut extra = HeaderMap::new();
    apply_cors(&headers, &mut extra);
    resp.headers_mut().extend(extra);
    resp
}

pub(crate) async fn get_router_config(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    peer: PeerIp,
) -> Response {
    if let Err(resp) = require_auth(&state, &headers, peer) {
        return resp;
    }
    let (changed, mut sanitized, cfg_snapshot) = {
        let presets = state.presets.read().await;
        let mut cfg = state.config.write().await;
        let changed = presets.sync_direct_preset_toggles(&mut cfg);
        let sanitized = state.sanitize_full_config_with_presets(&cfg, &presets);
        (changed, sanitized, cfg.clone())
    };
    if changed {
        state.persist_config().await;
    }
    let maru_payload = state.maru_ui_payload(&cfg_snapshot).await;
    if let Some(obj) = sanitized.as_object_mut() {
        obj.insert("maru".to_string(), maru_payload);
    }
    json_response(StatusCode::OK, sanitized, &headers)
}

pub(crate) fn json_val_to_i64(v: Option<&Value>) -> Option<i64> {
    match v? {
        Value::Number(n) => n.as_i64().or_else(|| n.as_f64().map(|f| f as i64)),
        Value::String(s) => s.trim().parse::<i64>().ok(),
        _ => None,
    }
}

pub(crate) async fn wait_for_snapshot_bump(
    state: &AppState,
    prev_ver: u64,
    timeout: Duration,
) -> bool {
    let deadline = tokio::time::Instant::now() + timeout;
    loop {
        if state.runtime.read().await.snapshot_version > prev_ver {
            return true;
        }
        let now = tokio::time::Instant::now();
        if now >= deadline {
            return false;
        }
        let rem = deadline - now;
        let _ = tokio::time::timeout(rem, state.snapshot_notify.notified()).await;
    }
}
