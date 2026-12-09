// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! Index/favicon and `/api/state` snapshot endpoints.

#[allow(unused_imports)]
use super::*;

pub(crate) async fn get_index(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    Html(render_web_app(state.port, &state.relay_version))
}

pub(crate) async fn get_favicon() -> impl IntoResponse {
    (
        StatusCode::NO_CONTENT,
        [(header::CACHE_CONTROL, "public, max-age=86400")],
    )
}

#[derive(Deserialize)]
pub(crate) struct StateQuery {
    pub(crate) cv: Option<String>,
    pub(crate) sv: Option<String>,
}

pub(crate) fn parse_rev(raw: Option<&str>) -> Option<u64> {
    let s = raw?.trim();
    if s.is_empty() {
        return None;
    }
    s.parse::<u64>().ok()
}

pub(crate) fn to_light_client_snapshot(snap: &Value) -> Value {
    let Some(obj) = snap.as_object() else {
        return snap.clone();
    };
    let Some(ctx) = obj.get("charContext").and_then(|v| v.as_object()) else {
        return snap.clone();
    };
    if !ctx.contains_key("loreEntries") {
        return snap.clone();
    }
    let mut light_ctx = ctx.clone();
    light_ctx.remove("loreEntries");
    let mut out = obj.clone();
    out.insert("charContext".to_string(), Value::Object(light_ctx));
    Value::Object(out)
}

pub(crate) async fn get_state(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    peer: PeerIp,
    Query(query): Query<StateQuery>,
) -> Response {
    if let Err(resp) = require_auth(&state, &headers, peer) {
        return resp;
    }

    let req_cv = parse_rev(query.cv.as_deref());
    let req_sv = parse_rev(query.sv.as_deref());
    let now = now_ms();

    let (
        connected,
        bridge_version,
        plugin_version,
        generating,
        direct_generating,
        last_direct_error,
        last_direct_run,
        last_trigger_event,
        catalog_version,
        snapshot_version,
        last_ooc_event,
        catalog_opt,
        snapshot_opt,
        full_catalog,
        full_snap,
        active_reroll,
    ) = {
        let mut rt = state.runtime.write().await;
        let connected =
            now.saturating_sub(rt.pc_last_seen) < crate::constants::PC_UI_ONLINE_THRESHOLD_MS;
        rt.pc_connected = connected;
        let native_pending = rt.native_request_pending_since > 0
            && connected
            && now.saturating_sub(rt.native_request_pending_since)
                < crate::constants::NATIVE_REQUEST_PENDING_TIMEOUT_MS;

        if let Some(ev_at) = rt
            .last_trigger_event
            .as_ref()
            .and_then(|v| v.get("at"))
            .and_then(|v| v.as_u64())
        {
            if ev_at > 0 && now.saturating_sub(ev_at) > 120_000 {
                rt.last_trigger_event = None;
            }
        }

        let catalog_opt = if req_cv != Some(rt.catalog_version) {
            Some(rt.catalog.clone())
        } else {
            None
        };
        let snapshot_opt = if req_sv != Some(rt.snapshot_version) {
            Some(to_light_client_snapshot(&rt.snapshot))
        } else {
            None
        };

        (
            connected,
            rt.bridge_version.clone(),
            rt.plugin_version.clone(),
            rt.generating || native_pending,
            rt.direct_generating,
            rt.last_direct_error.clone(),
            rt.last_direct_run.clone(),
            rt.last_trigger_event.clone(),
            rt.catalog_version,
            rt.snapshot_version,
            rt.last_ooc_event.clone(),
            catalog_opt,
            snapshot_opt,
            rt.catalog.clone(),
            rt.base_snapshot
                .clone()
                .unwrap_or_else(|| rt.snapshot.clone()),
            rt.active_reroll.clone(),
        )
    };

    let bot_thumbs = state.public_bot_thumbs().await;
    let (chat_persistence, ooc_summary) = {
        let mut journal = state.chat_journal.write().await;
        let cp = journal.build_public_persistence_state(
            &full_catalog,
            Some(&full_snap),
            active_reroll.as_ref(),
            generating || direct_generating,
        );
        let ooc_sum = state.ooc_store.read().await.get_summary_for_snapshot(
            &full_snap,
            &full_catalog,
            &journal,
        );
        (cp, ooc_sum)
    };
    let update_available = state
        .update_state
        .read()
        .await
        .info
        .as_ref()
        .is_some_and(|i| i.available);
    let mut payload = json!({
        "pcConnected": connected,
        "bridgeVersion": bridge_version,
        "relayVersion": state.relay_version,
        "pluginVersion": plugin_version,
        "updateAvailable": update_available,
        "generating": generating,
        "directGenerating": direct_generating,
        "liveGeneration": state.live_generation_snapshot(),
        "lastDirectError": last_direct_error,
        "lastDirectRun": last_direct_run,
        "lastTriggerEvent": last_trigger_event,
        "catalogVersion": catalog_version,
        "snapshotVersion": snapshot_version,
        "runtimeActivity": state.activity_snapshot(),
        "pluginFloatingUi": crate::plugin_routes::resolve_plugin_ui_assets(
            &state,
            state.plugins.get_floating_ui_state(false).await,
            Some(&full_snap),
        )
        .await,
        "botThumbs": Value::Object(bot_thumbs),
        "chatPersistence": chat_persistence,
        "oocSummary": ooc_summary,
        "lastOocEvent": last_ooc_event,
    });

    if let Some(obj) = payload.as_object_mut() {
        if let Some(cat) = catalog_opt {
            obj.insert("catalog".to_string(), cat);
        }
        if let Some(snap) = snapshot_opt {
            obj.insert("snapshot".to_string(), snap);
        }
    }

    let cookie = format!(
        "rs_asset_sid={}; Path=/api; HttpOnly; SameSite=Strict",
        state.asset_cookie_val
    );
    let expire_legacy_cookie =
        "rs_asset_sid=; Path=/api/asset; Max-Age=0; HttpOnly; SameSite=Strict";
    json_response_with_headers(
        StatusCode::OK,
        payload,
        &headers,
        &[
            ("Set-Cookie", &cookie),
            ("Set-Cookie", expire_legacy_cookie),
        ],
    )
}
