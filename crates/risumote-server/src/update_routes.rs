// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! Self-update status, check, and apply HTTP routes (`/api/update/*`).

use std::sync::Arc;
use std::time::Duration;

use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::response::Response;
use risumote_updater::{
    check_latest, current_platform, read_journal, update_to_latest, CheckOptions, ReleaseCheckInfo,
};
use serde_json::{json, Value};

use crate::routes::{json_response, require_auth, PeerIp};
use crate::state::AppState;

#[derive(Debug, Clone)]
pub struct UpdateRuntimeState {
    pub phase: String,
    pub message: String,
    pub error: Option<String>,
    pub target: Option<String>,
    pub checked_at: Option<String>,
    pub staged_launchers: Vec<String>,
    pub info: Option<ReleaseCheckInfo>,
}

impl Default for UpdateRuntimeState {
    fn default() -> Self {
        Self {
            phase: "idle".to_string(),
            message: String::new(),
            error: None,
            target: None,
            checked_at: None,
            staged_launchers: Vec::new(),
            info: None,
        }
    }
}

impl UpdateRuntimeState {
    pub fn is_busy(&self) -> bool {
        matches!(
            self.phase.as_str(),
            "checking" | "downloading" | "verifying" | "installing" | "restarting"
        )
    }
}

fn phase_label(phase: &str) -> &'static str {
    match phase {
        "checking" => "새 버전을 확인하는 중...",
        "downloading" => "업데이트 파일 내려받는 중...",
        "verifying" => "무결성(SHA-256) 검증 중...",
        "installing" => "프로그램 파일 교체 중...",
        "restarting" => "새 버전으로 재시작하는 중...",
        _ => "",
    }
}

pub fn now_iso_stamp() -> String {
    risumote_core::iso_utc_now()
}

pub async fn public_update_state(state: &AppState) -> Value {
    let plugin_ver = state.runtime.read().await.plugin_version.clone();
    let u = state.update_state.read().await.clone();
    let last_rollback = match read_journal(&state.root_dir) {
        Some(j) if j.state == "rolled_back" => json!({
            "failedVersion": j.to,
            "restoredVersion": j.from,
            "at": j.rolled_back_at,
        }),
        _ => Value::Null,
    };
    let latest = match u.info {
        Some(ref info) => json!({
            "version": info.latest_version,
            "updateAvailable": info.available,
            "htmlUrl": info.html_url,
            "publishedAt": info.published_at,
            "notes": info.notes,
            "hasAsset": info.asset.as_ref().and_then(|a| a.sha256.as_ref()).is_some(),
        }),
        None => Value::Null,
    };

    json!({
        "available": true,
        "relayVersion": state.relay_version,
        "pluginVersion": plugin_ver,
        "phase": u.phase,
        "message": u.message,
        "error": u.error,
        "target": u.target,
        "checkedAt": u.checked_at,
        "stagedLaunchers": u.staged_launchers,
        "lastRollback": last_rollback,
        "latest": latest,
    })
}

pub async fn get_update_status(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    peer: PeerIp,
) -> Response {
    if let Err(resp) = require_auth(&state, &headers, peer) {
        return resp;
    }
    let payload = public_update_state(&state).await;
    json_response(StatusCode::OK, payload, &headers)
}

pub async fn post_update_check(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    peer: PeerIp,
) -> Response {
    if let Err(resp) = require_auth(&state, &headers, peer) {
        return resp;
    }
    if state.update_state.read().await.is_busy() {
        let payload = public_update_state(&state).await;
        return json_response(StatusCode::OK, payload, &headers);
    }

    let info = match check_latest(&CheckOptions {
        current_version: state.relay_version.clone(),
        platform: current_platform().to_string(),
        api_base: None,
    })
    .await
    {
        Ok(i) => i,
        Err(e) => {
            return json_response(
                StatusCode::BAD_GATEWAY,
                json!({ "error": e.to_string(), "code": e.code }),
                &headers,
            );
        }
    };

    {
        let mut u = state.update_state.write().await;
        u.info = Some(info);
        u.checked_at = Some(now_iso_stamp());
        if u.phase == "error" {
            u.phase = "idle".to_string();
        }
    }
    let payload = public_update_state(&state).await;
    json_response(StatusCode::OK, payload, &headers)
}

pub async fn post_update_apply(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    peer: PeerIp,
) -> Response {
    if let Err(resp) = require_auth(&state, &headers, peer) {
        return resp;
    }
    {
        let mut u = state.update_state.write().await;
        if u.is_busy() {
            return json_response(
                StatusCode::CONFLICT,
                json!({ "error": "업데이트가 이미 진행 중입니다." }),
                &headers,
            );
        }
        u.phase = "checking".to_string();
        u.message = phase_label("checking").to_string();
        u.error = None;
        u.staged_launchers.clear();
    }

    let st_bg = state.clone();
    tokio::spawn(async move {
        struct UpdatePanicReset(Arc<AppState>, bool);
        impl Drop for UpdatePanicReset {
            fn drop(&mut self) {
                if self.1 {
                    let st = self.0.clone();
                    if let Ok(h) = tokio::runtime::Handle::try_current() {
                        h.spawn(async move {
                            let mut u = st.update_state.write().await;
                            if u.is_busy() && u.phase != "restarting" {
                                u.phase = "error".to_string();
                                u.error =
                                    Some("업데이트 작업이 예기치 않게 중단되었습니다.".to_string());
                                u.message =
                                    "업데이트 실패 — 기존 버전이 그대로 유지됩니다.".to_string();
                            }
                        });
                    }
                }
            }
        }
        let mut guard = UpdatePanicReset(st_bg.clone(), true);
        let root_dir = st_bg.root_dir.clone();
        let cur_ver = st_bg.relay_version.clone();
        let plat = current_platform().to_string();

        let st_phase = st_bg.clone();
        let res = update_to_latest(
            &root_dir,
            &cur_ver,
            Some(&plat),
            None,
            |phase, ver_opt| {
                let st_p = st_phase.clone();
                let ph = phase.to_string();
                let ver_s = ver_opt.map(str::to_string);
                if let Ok(mut u) = st_p.update_state.try_write() {
                    u.phase = ph.clone();
                    u.message = phase_label(&ph).to_string();
                    if let Some(v) = ver_s {
                        u.target = Some(v);
                    }
                }
                tracing::info!("[Update] {} {}", phase, ver_opt.unwrap_or(""));
            },
            |msg| {
                tracing::info!("[Update] {msg}");
            },
        )
        .await;

        match res {
            Ok(out) => {
                guard.1 = false;
                if !out.updated {
                    let mut u = st_bg.update_state.write().await;
                    u.info = Some(out.info);
                    u.checked_at = Some(now_iso_stamp());
                    u.phase = "idle".to_string();
                    u.message = "이미 최신 버전입니다.".to_string();
                    return;
                }
                let staged = out
                    .install
                    .as_ref()
                    .map(|i| i.staged_launchers.clone())
                    .unwrap_or_default();
                {
                    let mut u = st_bg.update_state.write().await;
                    u.info = Some(out.info);
                    u.checked_at = Some(now_iso_stamp());
                    u.staged_launchers = staged;
                    u.phase = "restarting".to_string();
                    u.message = phase_label("restarting").to_string();
                }
                tokio::time::sleep(Duration::from_millis(1200)).await;
                let _ = st_bg.request_restart(true);
            }
            Err(err) => {
                guard.1 = false;
                let mut u = st_bg.update_state.write().await;
                u.phase = "error".to_string();
                u.error = Some(err.message.clone());
                u.message = "업데이트 실패 — 기존 버전이 그대로 유지됩니다.".to_string();
                tracing::error!("[Update] 실패: {} ({})", err.message, err.code);
            }
        }
    });

    let payload = public_update_state(&state).await;
    json_response(StatusCode::ACCEPTED, payload, &headers)
}
