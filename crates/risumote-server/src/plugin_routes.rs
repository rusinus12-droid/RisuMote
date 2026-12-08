// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! Backend plugin host bridge, unified LLM runner, HTML asset resolver, and `/api/plugins/*` routes.

use std::collections::{BTreeMap, HashMap};
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Weak};
use std::time::Duration;

use axum::body::Body;
use axum::extract::{Path, Query, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use base64::Engine;
use percent_encoding::{percent_decode_str, utf8_percent_encode, NON_ALPHANUMERIC};
use risumote_plugins::{
    BoxFuture, LiveGuiClientView, LiveGuiEventOptions, LiveGuiFileInput, PluginHost,
    RootWidgetClickOptions, RootWidgetDragOptions, SurfaceActionOptions,
};
use risumote_prompt::cbs::{eval_preset_cbs, CbsChatItem, CbsContext};
use risumote_prompt::guards::lookup_asset_token_with_fallback;
use risumote_router::llm::{call_llm_non_stream, BodyIntercepterFn, LlmCallOptions};
use risumote_router::messages::apply_prompt_override;
use serde::Deserialize;
use serde_json::{json, Map, Value};

use crate::module_routes::{
    refresh_display_snapshot, resolve_active_persona_name, schedule_surface_refresh,
};
use crate::routes::{
    apply_cors, json_response, require_asset_auth, require_auth, to_light_client_snapshot, PeerIp,
};
use crate::state::{now_ms, AppState};

struct HookDepthGuard<'a>(&'a AtomicUsize);

impl<'a> HookDepthGuard<'a> {
    fn acquire(counter: &'a AtomicUsize) -> (Self, usize) {
        let prev = counter.fetch_add(1, Ordering::SeqCst);
        (Self(counter), prev)
    }
}

impl Drop for HookDepthGuard<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

fn parse_json_body(headers: &HeaderMap, body_bytes: &[u8]) -> Result<Value, Response> {
    if body_bytes.is_empty() {
        return Ok(json!({}));
    }
    serde_json::from_slice::<Value>(body_bytes).map_err(|_| {
        json_response(
            StatusCode::BAD_REQUEST,
            json!({ "error": "Invalid JSON body" }),
            headers,
        )
    })
}

fn parse_optional_isize(val: Option<&Value>) -> Option<isize> {
    let v = val?;
    match v {
        Value::Number(n) => n.as_i64().map(|x| x as isize),
        Value::String(s) => s.trim().parse::<isize>().ok(),
        _ => None,
    }
}

fn value_as_string(v: Option<&Value>) -> String {
    match v {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(n)) => n.to_string(),
        Some(Value::Bool(b)) => b.to_string(),
        _ => String::new(),
    }
}

pub(crate) struct ServerPluginHost {
    state: Weak<AppState>,
}

impl ServerPluginHost {
    pub(crate) fn new(state: Weak<AppState>) -> Self {
        Self { state }
    }
}

fn json_map_to_string_map(v: Option<&Value>) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    if let Some(obj) = v.and_then(Value::as_object) {
        for (k, val) in obj {
            let s = match val {
                Value::String(s) => s.clone(),
                Value::Bool(b) => {
                    if *b {
                        "1".to_string()
                    } else {
                        "0".to_string()
                    }
                }
                Value::Number(n) => n.to_string(),
                _ => String::new(),
            };
            out.insert(k.clone(), s);
        }
    }
    out
}

pub(crate) fn build_cbs_ctx_from_snapshot(
    snap: Option<&Value>,
    catalog: &Value,
    msg_role: &str,
    msg_index: Option<isize>,
) -> CbsContext {
    let mut cbs = CbsContext {
        msg_role: msg_role.to_string(),
        chat_index: msg_index,
        ..Default::default()
    };

    let Some(obj) = snap.and_then(Value::as_object) else {
        return cbs;
    };
    let char_ctx = obj.get("charContext").and_then(Value::as_object);
    cbs.char_name = obj
        .get("charName")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            char_ctx
                .and_then(|c| c.get("name"))
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
        })
        .unwrap_or("Character")
        .to_string();
    cbs.persona_name = resolve_active_persona_name(snap, catalog);
    if let Some(cc) = char_ctx {
        cbs.persona_prompt = cc
            .get("personaPrompt")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        cbs.desc = cc
            .get("desc")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        cbs.note = cc
            .get("note")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        cbs.global_note = cc
            .get("replaceGlobalNote")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        cbs.first_message = cc
            .get("firstMessage")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        cbs.user_icon_url = cc
            .get("personaIcon")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        cbs.char_image_url = cc
            .get("charImage")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        if let Some(arr) = cc.get("charAssetNames").and_then(Value::as_array) {
            cbs.char_asset_names = arr
                .iter()
                .filter_map(|x| x.as_str().map(str::to_string))
                .collect();
        }
        if let Some(arr) = cc.get("emotionNames").and_then(Value::as_array) {
            cbs.emotion_names = arr
                .iter()
                .filter_map(|x| x.as_str().map(str::to_string))
                .collect();
        }
    }

    cbs.chat_vars = json_map_to_string_map(obj.get("chatVariables"));
    cbs.global_vars = json_map_to_string_map(obj.get("globalToggleValues"));
    if obj
        .get("useLocallySetGlobalVariables")
        .and_then(Value::as_bool)
        == Some(true)
    {
        for (k, v) in json_map_to_string_map(obj.get("localToggleValues")) {
            cbs.global_vars.insert(k, v);
        }
    }

    if let Some(msgs) = obj.get("messages").and_then(Value::as_array) {
        let mut list = Vec::new();
        for m in msgs {
            let Some(mo) = m.as_object() else { continue };
            let is_first = mo.get("isFirstMessage").and_then(Value::as_bool) == Some(true);
            let idx = mo.get("index").and_then(Value::as_i64).unwrap_or(0);
            if is_first || idx < 0 {
                continue;
            }
            let role = if mo.get("role").and_then(Value::as_str) == Some("user") {
                "user".to_string()
            } else {
                "assistant".to_string()
            };
            let content = mo
                .get("raw")
                .or_else(|| mo.get("text"))
                .or_else(|| mo.get("html"))
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            list.push(CbsChatItem {
                role,
                content,
                memo: None,
            });
        }
        let total = obj
            .get("totalMessages")
            .and_then(Value::as_u64)
            .map(|n| n as isize)
            .unwrap_or(list.len() as isize);
        cbs.last_message_id = Some((total - 1).max(0));
        cbs.chat_list = list;
    }

    cbs
}

fn build_cbs_ctx_from_eval_args(ctx: &Value) -> CbsContext {
    let mut cbs = CbsContext::default();
    if let Some(obj) = ctx.as_object() {
        if let Some(s) = obj.get("charName").and_then(Value::as_str) {
            cbs.char_name = s.to_string();
        }
        if let Some(s) = obj.get("personaName").and_then(Value::as_str) {
            cbs.persona_name = s.to_string();
        }
        if let Some(s) = obj.get("personaPrompt").and_then(Value::as_str) {
            cbs.persona_prompt = s.to_string();
        }
        if let Some(s) = obj.get("desc").and_then(Value::as_str) {
            cbs.desc = s.to_string();
        }
        if let Some(s) = obj.get("note").and_then(Value::as_str) {
            cbs.note = s.to_string();
        }
        if let Some(s) = obj.get("globalNote").and_then(Value::as_str) {
            cbs.global_note = s.to_string();
        }
        if let Some(s) = obj.get("firstMessage").and_then(Value::as_str) {
            cbs.first_message = s.to_string();
        }
        if let Some(s) = obj.get("msgRole").and_then(Value::as_str) {
            cbs.msg_role = s.to_string();
        }
        if let Some(idx) = risumote_core::lenient_serde::json_to_i64(obj.get("chatIndex")) {
            cbs.chat_index = Some(idx as isize);
        }
        if let Some(last_id) = risumote_core::lenient_serde::json_to_i64(obj.get("lastMessageId")) {
            cbs.last_message_id = Some(last_id as isize);
        }
        if let Some(arr) = obj.get("chatList").and_then(Value::as_array) {
            cbs.chat_list = arr
                .iter()
                .filter_map(|item| {
                    let o = item.as_object()?;
                    let role = o
                        .get("role")
                        .and_then(Value::as_str)
                        .unwrap_or("char")
                        .to_string();
                    let content = o
                        .get("content")
                        .or_else(|| o.get("data"))
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    let memo = o.get("memo").and_then(Value::as_str).map(str::to_string);
                    Some(CbsChatItem {
                        role,
                        content,
                        memo,
                    })
                })
                .collect();
        }
        cbs.chat_vars = json_map_to_string_map(obj.get("chatVars"));
        cbs.global_vars = json_map_to_string_map(obj.get("globalVars"));
        cbs.temp_vars = json_map_to_string_map(obj.get("tempVars"));
        cbs.slots = json_map_to_string_map(obj.get("slots"));
    }
    cbs
}

impl PluginHost for ServerPluginHost {
    fn is_rpc_connected(&self) -> BoxFuture<'_, bool> {
        let Some(state) = self.state.upgrade() else {
            return Box::pin(async { false });
        };
        Box::pin(async move {
            let (pc_conn, pc_seen) = {
                let rt = state.runtime.read().await;
                (rt.pc_connected, rt.pc_last_seen)
            };
            state.rpc.is_connected(pc_conn, pc_seen)
        })
    }

    fn rpc_invoke(
        &self,
        method: &str,
        args: Vec<Value>,
        timeout_ms: u64,
    ) -> BoxFuture<'_, Result<Value, String>> {
        let Some(state) = self.state.upgrade() else {
            return Box::pin(async { Err("Server shutting down".to_string()) });
        };
        let method_owned = method.to_string();
        Box::pin(async move {
            let (pc_conn, pc_seen) = {
                let rt = state.runtime.read().await;
                (rt.pc_connected, rt.pc_last_seen)
            };
            state
                .rpc
                .invoke(
                    pc_conn,
                    pc_seen,
                    &method_owned,
                    args,
                    Duration::from_millis(timeout_ms.max(500)),
                )
                .await
                .map_err(|e| e.to_string())
        })
    }

    fn get_backend_plugins_config(&self) -> BoxFuture<'_, Map<String, Value>> {
        let Some(state) = self.state.upgrade() else {
            return Box::pin(async { Map::new() });
        };
        Box::pin(async move {
            let cfg = state.config.read().await;
            cfg.backend_plugins.as_object().cloned().unwrap_or_default()
        })
    }

    fn update_backend_plugins_config(
        &self,
        updater: Box<dyn FnOnce(&mut Map<String, Value>) + Send>,
    ) -> BoxFuture<'_, ()> {
        let Some(state) = self.state.upgrade() else {
            return Box::pin(async {});
        };
        Box::pin(async move {
            {
                let mut cfg = state.config.write().await;
                if !cfg.backend_plugins.is_object() {
                    cfg.backend_plugins = Value::Object(Map::new());
                }
                if let Some(map) = cfg.backend_plugins.as_object_mut() {
                    updater(map);
                }
            }
            state.persist_config().await;
        })
    }

    fn get_fallback_snapshot(&self) -> BoxFuture<'_, Option<Value>> {
        let Some(state) = self.state.upgrade() else {
            return Box::pin(async { None });
        };
        Box::pin(async move {
            let rt = state.runtime.read().await;
            rt.base_snapshot
                .clone()
                .or_else(|| rt.snapshot.is_object().then(|| rt.snapshot.clone()))
        })
    }

    fn get_fallback_location(&self) -> BoxFuture<'_, Option<(isize, isize)>> {
        let Some(state) = self.state.upgrade() else {
            return Box::pin(async { None });
        };
        Box::pin(async move {
            let rt = state.runtime.read().await;
            risumote_plugins::types::snapshot_location(
                rt.base_snapshot.as_ref().unwrap_or(&rt.snapshot),
            )
        })
    }

    fn run_llm(&self, req: Value, plugin_name: &str) -> BoxFuture<'_, Value> {
        let Some(state) = self.state.upgrade() else {
            return Box::pin(async {
                json!({ "type": "fail", "success": false, "result": "Server unavailable" })
            });
        };
        let label = if plugin_name.is_empty() {
            "plugin".to_string()
        } else {
            plugin_name.to_string()
        };
        Box::pin(async move { run_unified_backend_llm(&state, req, &label).await })
    }

    fn eval_cbs(&self, src: &str, ctx: Value) -> String {
        let mut cbs = build_cbs_ctx_from_eval_args(&ctx);
        eval_preset_cbs(src, &mut cbs)
    }

    fn eval_cbs_with_vars(&self, src: &str, ctx: Value) -> (String, Map<String, Value>) {
        let mut cbs = build_cbs_ctx_from_eval_args(&ctx);
        let rendered = eval_preset_cbs(src, &mut cbs);
        let out_vars: Map<String, Value> = cbs
            .chat_vars
            .into_iter()
            .map(|(k, v)| (k, Value::String(v)))
            .collect();
        (rendered, out_vars)
    }

    fn begin_activity(&self, payload: Value) -> BoxFuture<'_, Option<String>> {
        let Some(state) = self.state.upgrade() else {
            return Box::pin(async { None });
        };
        Box::pin(async move {
            let kind = payload
                .get("kind")
                .and_then(Value::as_str)
                .unwrap_or("plugin_hook");
            let stage = payload.get("stage").and_then(Value::as_str).unwrap_or("");
            let step = payload.get("step").and_then(Value::as_u64).unwrap_or(0);
            let total = payload.get("total").and_then(Value::as_u64).unwrap_or(0);
            let name = payload
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or("플러그인");
            let phase = payload.get("phase").and_then(Value::as_str).unwrap_or("");
            Some(
                state
                    .activity
                    .begin_activity(kind, stage, step, total, name, phase),
            )
        })
    }

    fn update_activity(&self, id: &str, phase: &str) -> BoxFuture<'_, ()> {
        let Some(state) = self.state.upgrade() else {
            return Box::pin(async {});
        };
        let id_owned = id.to_string();
        let phase_owned = phase.to_string();
        Box::pin(async move {
            state
                .activity
                .update_activity(&id_owned, Some(&phase_owned), None);
        })
    }

    fn end_activity(&self, id: Option<String>) -> BoxFuture<'_, ()> {
        let Some(state) = self.state.upgrade() else {
            return Box::pin(async {});
        };
        Box::pin(async move {
            state.activity.end_activity(id.as_deref());
        })
    }

    fn on_surface_mutated(&self, _plugin_name: &str) -> BoxFuture<'_, ()> {
        let Some(state) = self.state.upgrade() else {
            return Box::pin(async {});
        };
        Box::pin(async move { schedule_surface_refresh(&state, 60, false) })
    }

    fn on_db_mutated(
        &self,
        char_index: isize,
        chat_index: Option<isize>,
        char_obj: Option<Value>,
        chat_obj: Option<Value>,
    ) -> BoxFuture<'_, ()> {
        let Some(state) = self.state.upgrade() else {
            return Box::pin(async {});
        };
        Box::pin(async move {
            state.plugins.invalidate_read_cache().await;

            // Resolve journal target first without holding runtime write lock across chat_journal lock.
            if char_index >= 0 {
                let journal_target: Option<(isize, Value)> = if let Some(ref c_obj) = chat_obj {
                    Some((chat_index.unwrap_or(0), c_obj.clone()))
                } else if let Some(ref ch_obj) = char_obj {
                    let cur_idx = risumote_core::lenient_serde::json_to_i64(ch_obj.get("chatPage"))
                        .unwrap_or(0) as isize;
                    ch_obj
                        .get("chats")
                        .and_then(Value::as_array)
                        .and_then(|arr| usize::try_from(cur_idx).ok().and_then(|u| arr.get(u)))
                        .map(|c| (cur_idx, c.clone()))
                } else {
                    None
                };

                if let Some((j_chat_idx, j_chat_obj)) = journal_target {
                    let (cat_snap, snap_snap) = {
                        let rt = state.runtime.read().await;
                        (
                            rt.catalog.clone(),
                            rt.base_snapshot
                                .clone()
                                .unwrap_or_else(|| rt.snapshot.clone()),
                        )
                    };
                    state.chat_journal.write().await.record_commit(
                        char_index,
                        j_chat_idx,
                        &cat_snap,
                        Some(&snap_snap),
                        char_obj.as_ref(),
                        &j_chat_obj,
                        "plugin_db_mutated",
                        None,
                    );
                }
            }

            {
                let mut rt = state.runtime.write().await;
                if let Some(ref c_obj) = chat_obj {
                    if let Some(s_ci) =
                        risumote_core::lenient_serde::json_to_i64(rt.snapshot.get("charIndex"))
                    {
                        let s_chi =
                            risumote_core::lenient_serde::json_to_i64(rt.snapshot.get("chatIndex"));
                        if s_ci == char_index as i64
                            && (chat_index.is_none() || s_chi == chat_index.map(|v| v as i64))
                        {
                            crate::module_routes::sync_snap_vars_from_chat_obj(
                                &mut rt.snapshot,
                                c_obj,
                            );
                        }
                    }
                }
                if let Some(ref mut base) = rt.base_snapshot {
                    let b_ci = risumote_core::lenient_serde::json_to_i64(base.get("charIndex"));
                    let b_chi = risumote_core::lenient_serde::json_to_i64(base.get("chatIndex"));
                    if b_ci == Some(char_index as i64) {
                        let cur_chat_idx = b_chi.unwrap_or(0);
                        let target_chat_owned: Option<Value> = if let Some(ref c_obj) = chat_obj {
                            if chat_index.is_none() || chat_index == Some(cur_chat_idx as isize) {
                                Some(c_obj.clone())
                            } else {
                                None
                            }
                        } else if let Some(ref ch_obj) = char_obj {
                            ch_obj
                                .get("chats")
                                .and_then(Value::as_array)
                                .and_then(|arr| {
                                    usize::try_from(cur_chat_idx).ok().and_then(|u| arr.get(u))
                                })
                                .cloned()
                        } else {
                            None
                        };

                        if let Some(ref target_chat) = target_chat_owned {
                            crate::module_routes::sync_snap_vars_from_chat_obj(base, target_chat);
                            if let (Some(src_msgs), Some(dst_msgs)) = (
                                target_chat.get("message").and_then(Value::as_array),
                                base.get_mut("messages").and_then(Value::as_array_mut),
                            ) {
                                for m_val in dst_msgs.iter_mut() {
                                    let Some(m_obj) = m_val.as_object_mut() else {
                                        continue;
                                    };
                                    if m_obj.get("isFirstMessage").and_then(Value::as_bool)
                                        == Some(true)
                                    {
                                        continue;
                                    }
                                    let Some(idx) = risumote_core::lenient_serde::json_to_i64(
                                        m_obj.get("index"),
                                    )
                                    .and_then(|n| usize::try_from(n).ok()) else {
                                        continue;
                                    };
                                    let Some(src) = src_msgs.get(idx) else {
                                        continue;
                                    };
                                    let next_raw = src
                                        .get("data")
                                        .or_else(|| src.get("content"))
                                        .and_then(Value::as_str)
                                        .unwrap_or("")
                                        .to_string();
                                    let cur_raw =
                                        m_obj.get("raw").and_then(Value::as_str).unwrap_or("");
                                    if next_raw != cur_raw {
                                        m_obj.insert("raw".into(), Value::String(next_raw.clone()));
                                        m_obj
                                            .insert("html".into(), Value::String(next_raw.clone()));
                                        m_obj.insert("text".into(), Value::String(next_raw));
                                    }
                                }
                            }
                        }
                    }
                }
            }
            schedule_surface_refresh(&state, 40, true);
        })
    }
}

pub(crate) async fn run_unified_backend_llm(
    state: &Arc<AppState>,
    req: Value,
    caller_label: &str,
) -> Value {
    let mode = req
        .get("mode")
        .and_then(Value::as_str)
        .unwrap_or("model")
        .to_string();
    let allow_plugins = req
        .get("allowPlugins")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let mut msgs: Vec<Value> = req
        .get("messages")
        .or_else(|| req.get("prompt_chat"))
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();

    let resolved_profile = if mode != "model" {
        match state.aux_profile().await {
            Some(p) => Some(p),
            None => state.active_profile().await,
        }
    } else {
        state.active_profile().await
    };

    if allow_plugins {
        let registered = state.plugins.get_registered_provider_names().await;
        if !registered.is_empty() {
            let explicit_prov = req
                .get("provider")
                .or_else(|| req.get("staticModel"))
                .and_then(Value::as_str)
                .map(str::trim)
                .unwrap_or("");
            let chosen = if !explicit_prov.is_empty() {
                registered
                    .iter()
                    .find(|(name, _)| name == explicit_prov)
                    .map(|(name, _)| name.clone())
            } else if resolved_profile.is_none() {
                registered.first().map(|(name, _)| name.clone())
            } else {
                None
            };

            if let Some(provider_name) = chosen {
                let mut prov_req = req.as_object().cloned().unwrap_or_default();
                prov_req.insert("messages".into(), Value::Array(msgs.clone()));
                prov_req.insert("mode".into(), Value::String(mode.clone()));
                match state
                    .plugins
                    .invoke_provider(&provider_name, Value::Object(prov_req))
                    .await
                {
                    Ok(prov_res) => {
                        let ok = prov_res.get("success").and_then(Value::as_bool) == Some(true)
                            || prov_res.get("type").and_then(Value::as_str) == Some("success");
                        if ok {
                            let txt = prov_res
                                .get("content")
                                .or_else(|| prov_res.get("result"))
                                .map(|v| value_as_string(Some(v)))
                                .unwrap_or_default();
                            return json!({
                                "type": "success",
                                "success": true,
                                "result": txt,
                                "content": txt,
                                "model": provider_name,
                                "finishReason": "stop",
                            });
                        }
                        if prov_res.get("type").and_then(Value::as_str) == Some("fail") {
                            return prov_res;
                        }
                    }
                    Err(e) => {
                        return json!({
                            "type": "fail",
                            "success": false,
                            "result": e,
                            "error": e,
                        });
                    }
                }
            }
        }
    }

    let Some(profile) = resolved_profile else {
        return json!({
            "type": "fail",
            "success": false,
            "result": "활성화된 모델 프로필이 없습니다.",
            "error": "활성화된 모델 프로필이 없습니다.",
        });
    };

    let lore_entries = state.current_lore_entries().await;
    let temp = req.get("temperature").and_then(Value::as_f64);
    let max_tokens = req
        .get("max_tokens")
        .or_else(|| req.get("maxTokens"))
        .and_then(Value::as_f64);

    let has_enabled = state.plugins.has_enabled_plugins().await;
    let (_guard, prev_depth) = HookDepthGuard::acquire(&state.llm_hook_depth);
    let run_hooks = allow_plugins && prev_depth == 0 && has_enabled;

    if run_hooks {
        msgs = state.plugins.run_before_request(msgs, &mode).await;
    }

    let final_msgs = apply_prompt_override(&msgs, &profile);
    let intercept_body: Option<BodyIntercepterFn> = if run_hooks {
        let plugins = state.plugins.clone();
        Some(Arc::new(move |body: Value, body_type: String| {
            let p = plugins.clone();
            Box::pin(async move { p.run_body_intercepters(body, &body_type).await })
        }))
    } else {
        None
    };

    let req_timeout_ms = req
        .get("timeoutMs")
        .or_else(|| req.get("timeout"))
        .and_then(Value::as_u64)
        .map(|ms| ms.clamp(5_000, 300_000));

    let opts = LlmCallOptions {
        source: format!("{caller_label}:{mode}"),
        stream: false,
        temperature: temp,
        max_tokens,
        timeout_ms: req_timeout_ms,
        local_port: state.port,
        intercept_body,
        ..Default::default()
    };

    let started = std::time::Instant::now();
    match call_llm_non_stream(
        &state.llm,
        &profile,
        &final_msgs,
        &opts,
        &state.request_logs,
        &lore_entries,
    )
    .await
    {
        Ok(res) => {
            let elapsed_ms = started.elapsed().as_millis() as u64;
            if elapsed_ms >= 15_000 {
                tracing::warn!(
                    caller = caller_label,
                    mode = %mode,
                    profile = %profile.name,
                    model = %profile.model,
                    elapsed_ms,
                    "Slow backend auxiliary LLM response (may exceed plugin-side timeout)"
                );
            }
            let final_out = if run_hooks {
                state.plugins.run_after_request(&res.text, &mode).await
            } else {
                res.text
            };
            json!({
                "type": "success",
                "success": true,
                "result": final_out,
                "content": final_out,
                "model": res.model,
                "usage": res.usage,
                "finishReason": "stop",
            })
        }
        Err(e) => {
            let elapsed_ms = started.elapsed().as_millis() as u64;
            let msg = e.to_string();
            tracing::warn!(
                caller = caller_label,
                mode = %mode,
                profile = %profile.name,
                model = %profile.model,
                elapsed_ms,
                error = %msg,
                "Backend auxiliary LLM call failed"
            );
            json!({
                "type": "fail",
                "success": false,
                "result": msg,
                "error": msg,
            })
        }
    }
}

fn strip_script_tags_ci(input: &str) -> String {
    let lower = input.to_ascii_lowercase();
    let mut out = String::with_capacity(input.len());
    let mut pos = 0usize;
    while let Some(rel) = lower[pos..].find("<script") {
        let start = pos + rel;
        let after = start + 7;
        let boundary_ok = lower
            .as_bytes()
            .get(after)
            .is_none_or(|&b| b.is_ascii_whitespace() || b == b'>' || b == b'/');
        if !boundary_ok {
            out.push_str(&input[pos..after]);
            pos = after;
            continue;
        }
        out.push_str(&input[pos..start]);
        if let Some(close_rel) = lower[after..].find("</script>") {
            pos = after + close_rel + 9;
        } else {
            pos = input.len();
            break;
        }
    }
    if pos < input.len() {
        out.push_str(&input[pos..]);
    }
    out
}

fn strip_paired_block_ci(input: &str, open_prefix: &str, close_tag: &str) -> String {
    let lower = input.to_ascii_lowercase();
    let open_low = open_prefix.to_ascii_lowercase();
    let close_low = close_tag.to_ascii_lowercase();
    if !lower.contains(&open_low) {
        return input.to_string();
    }
    let mut out = String::with_capacity(input.len());
    let mut pos = 0usize;
    while let Some(rel) = lower[pos..].find(&open_low) {
        let start = pos + rel;
        let after = start + open_low.len();
        let boundary_ok = lower
            .as_bytes()
            .get(after)
            .is_none_or(|&b| b.is_ascii_whitespace() || b == b'>' || b == b'/');
        if !boundary_ok {
            out.push_str(&input[pos..after]);
            pos = after;
            continue;
        }
        out.push_str(&input[pos..start]);
        if let Some(close_rel) = lower[after..].find(&close_low) {
            pos = after + close_rel + close_low.len();
        } else {
            pos = input.len();
            break;
        }
    }
    if pos < input.len() {
        out.push_str(&input[pos..]);
    }
    out
}

fn strip_leave_details_ci(input: &str) -> String {
    let lower = input.to_ascii_lowercase();
    if !lower.contains("<details") {
        return input.to_string();
    }
    let mut out = String::with_capacity(input.len());
    let mut pos = 0usize;
    while let Some(rel) = lower[pos..].find("<details") {
        let start = pos + rel;
        let after = start + 8;
        let boundary_ok = lower
            .as_bytes()
            .get(after)
            .is_none_or(|&b| b.is_ascii_whitespace() || b == b'>');
        let Some(gt_rel) = lower[after..].find('>') else {
            break;
        };
        let open_end = after + gt_rel;
        let header_low = &lower[start..=open_end];
        let is_leave_box =
            header_low.contains("leave-hud-card") || header_low.contains("leave-thought-box");
        if !boundary_ok || !is_leave_box {
            out.push_str(&input[pos..=open_end]);
            pos = open_end + 1;
            continue;
        }
        out.push_str(&input[pos..start]);
        if let Some(close_rel) = lower[open_end + 1..].find("</details>") {
            pos = open_end + 1 + close_rel + 10;
        } else {
            pos = input.len();
            break;
        }
    }
    if pos < input.len() {
        out.push_str(&input[pos..]);
    }
    out
}

fn strip_html_comments(input: &str) -> String {
    if !input.contains("<!--") {
        return input.to_string();
    }
    let mut out = String::with_capacity(input.len());
    let mut pos = 0usize;
    while let Some(rel) = input[pos..].find("<!--") {
        let start = pos + rel;
        out.push_str(&input[pos..start]);
        if let Some(end_rel) = input[start + 4..].find("-->") {
            pos = start + 4 + end_rel + 3;
        } else {
            pos = input.len();
            break;
        }
    }
    if pos < input.len() {
        out.push_str(&input[pos..]);
    }
    out
}

pub(crate) fn strip_html_tags_for_text(input: &str) -> String {
    let mut cur = strip_html_comments(input);
    cur = strip_leave_details_ci(&cur);
    for (open_p, close_t) in [
        ("<style", "</style>"),
        ("<script", "</script>"),
        ("<statusdata", "</statusdata>"),
        ("<thinking", "</thinking>"),
        ("<thoughts", "</thoughts>"),
        ("<think", "</think>"),
    ] {
        cur = strip_paired_block_ci(&cur, open_p, close_t);
    }

    let mut plain = String::with_capacity(cur.len());
    let mut in_tag = false;
    for ch in cur.chars() {
        if ch == '<' {
            in_tag = true;
        } else if ch == '>' && in_tag {
            in_tag = false;
        } else if !in_tag {
            plain.push(ch);
        }
    }
    plain.trim().to_string()
}

fn strip_media_ext_ci(s: &str) -> &str {
    const EXTS: &[&str] = &[
        ".png", ".jpg", ".jpeg", ".webp", ".gif", ".avif", ".bmp", ".svg",
    ];
    let lower = s.to_ascii_lowercase();
    for ext in EXTS {
        if lower.ends_with(ext) {
            return &s[..s.len() - ext.len()];
        }
    }
    s
}

fn lookup_asset_map_ci(asset_map: Option<&Map<String, Value>>, tok: &str) -> String {
    let Some(map) = asset_map else {
        return String::new();
    };
    if let Some(v) = map.get(tok).and_then(Value::as_str) {
        return v.to_string();
    }
    let lower = tok.to_ascii_lowercase();
    for (k, v) in map {
        if k.eq_ignore_ascii_case(&lower) {
            if let Some(s) = v.as_str() {
                return s.to_string();
            }
        }
    }
    String::new()
}

pub(crate) async fn resolve_plugin_asset_token_url(
    state: &Arc<AppState>,
    raw_token: &str,
    asset_paths_by_name: &HashMap<String, String>,
    lua_asset_paths: Option<&HashMap<String, String>>,
    base_snap: Option<&Value>,
    out_images: Option<&mut Vec<String>>,
) -> String {
    let tok = raw_token.trim();
    if tok.is_empty() {
        return String::new();
    }
    if tok.len() > 12
        && tok
            .get(..10)
            .is_some_and(|p| p.eq_ignore_ascii_case("[[RSASSET:"))
        && tok.ends_with("]]")
    {
        let key = &tok[10..tok.len() - 2];
        return base_snap
            .and_then(|s| s.get("assetMap"))
            .and_then(|m| m.get(key))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
    }
    let lower = tok.to_ascii_lowercase();
    if lower.starts_with("[[rs") || lower == "none" || lower.starts_with("var(") {
        return String::new();
    }

    let mapped_path =
        lookup_asset_token_with_fallback(tok, |k| asset_paths_by_name.get(k).cloned());
    let from_lua = lua_asset_paths.is_some_and(|lm| {
        !lookup_asset_token_with_fallback(tok, |k| lm.get(k).cloned()).is_empty()
    });
    if from_lua && !mapped_path.is_empty() {
        let ref_str = format!("pcpath:{mapped_path}");
        let pc_url = state
            .assets
            .write()
            .await
            .register_pc_ref(&state.asset_hmac_key, &ref_str);
        if !pc_url.is_empty() {
            if let Some(imgs) = out_images {
                if !imgs.contains(&pc_url) {
                    imgs.push(pc_url.clone());
                }
            }
            return pc_url;
        }
    }

    let mut try_paths = Vec::new();
    if lower.starts_with("assets/") {
        try_paths.push(tok.to_string());
    } else if !mapped_path.is_empty() {
        try_paths.push(mapped_path);
        try_paths.push(tok.to_string());
    } else {
        try_paths.push(tok.to_string());
    }

    for p in try_paths {
        if let Some(bytes) = state.plugins.read_image(&p).await {
            if !bytes.is_empty() {
                let b64 = base64::engine::general_purpose::STANDARD.encode(&bytes);
                let data_uri = format!("data:image/png;base64,{b64}");
                let url = state
                    .assets
                    .write()
                    .await
                    .store_data_uri(&state.asset_hmac_key, &data_uri);
                if let Some(imgs) = out_images {
                    if !url.is_empty() && !imgs.contains(&url) {
                        imgs.push(url.clone());
                    }
                }
                return url;
            }
        }
    }

    let map_hit = lookup_asset_map_ci(
        base_snap
            .and_then(|s| s.get("assetMap"))
            .and_then(Value::as_object),
        tok,
    );
    if !map_hit.is_empty() {
        return map_hit;
    }
    String::new()
}

pub(crate) async fn resolve_plugin_inlay_url(
    state: &Arc<AppState>,
    raw_id: &str,
    out_images: Option<&mut Vec<String>>,
) -> String {
    let id = raw_id.trim();
    if id.is_empty() {
        return String::new();
    }
    if let Some(inlay) = state.plugins.read_inlay(id).await {
        if let Some(data_uri) = inlay.get("data").and_then(Value::as_str) {
            if data_uri.starts_with("data:image/") {
                let url = state
                    .assets
                    .write()
                    .await
                    .store_data_uri(&state.asset_hmac_key, data_uri);
                if let Some(imgs) = out_images {
                    if !url.is_empty() && !imgs.contains(&url) {
                        imgs.push(url.clone());
                    }
                }
                return url;
            }
        }
    }
    String::new()
}

fn collect_turn_asset_paths(
    tctx_char: Option<&Value>,
    extra: &HashMap<String, String>,
) -> HashMap<String, String> {
    let mut map = HashMap::new();
    let mut add = |raw_name: &str, raw_path: &str| {
        let name = raw_name.trim();
        let p = raw_path.trim();
        if name.is_empty() || p.is_empty() {
            return;
        }
        map.entry(name.to_string()).or_insert_with(|| p.to_string());
        let lower = name.to_ascii_lowercase();
        map.entry(lower.clone()).or_insert_with(|| p.to_string());
        let no_ext = strip_media_ext_ci(&lower);
        if !no_ext.is_empty() {
            map.entry(no_ext.to_string())
                .or_insert_with(|| p.to_string());
        }
    };
    for (k, v) in extra {
        add(k, v);
    }
    if let Some(arr) = tctx_char
        .and_then(|c| c.get("additionalAssets"))
        .and_then(Value::as_array)
    {
        for entry in arr {
            if let Some(pair) = entry.as_array() {
                if let (Some(n), Some(p)) = (
                    pair.first().and_then(Value::as_str),
                    pair.get(1).and_then(Value::as_str),
                ) {
                    add(n, p);
                }
            } else if let Some(obj) = entry.as_object() {
                if let (Some(n), Some(p)) = (
                    obj.get("name").and_then(Value::as_str),
                    obj.get("key")
                        .or_else(|| obj.get("path"))
                        .and_then(Value::as_str),
                ) {
                    add(n, p);
                }
            }
        }
    }
    map
}

fn replace_all_async<'a, F>(
    input: &'a str,
    prefix: &'a str,
    suffix: &'a str,
    mut replacer: F,
) -> Pin<Box<dyn Future<Output = String> + Send + 'a>>
where
    F: FnMut(String) -> Pin<Box<dyn Future<Output = String> + Send>> + Send + 'a,
{
    Box::pin(async move {
        let lower = input.to_ascii_lowercase();
        let p_lower = prefix.to_ascii_lowercase();
        let s_lower = suffix.to_ascii_lowercase();
        let mut out = String::with_capacity(input.len());
        let mut pos = 0usize;
        while let Some(rel) = lower[pos..].find(&p_lower) {
            let start = pos + rel;
            let body_start = start + prefix.len();
            let Some(end_rel) = lower[body_start..].find(&s_lower) else {
                break;
            };
            let end = body_start + end_rel;
            out.push_str(&input[pos..start]);
            let inner = input[body_start..end].to_string();
            let replacement = replacer(inner).await;
            out.push_str(&replacement);
            pos = end + suffix.len();
        }
        out.push_str(&input[pos..]);
        out
    })
}

fn decode_percent_lossy(raw: &str) -> String {
    if !raw.contains('%') {
        return raw.to_string();
    }
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0usize;
    let hex_val = |b: u8| -> Option<u8> {
        match b {
            b'0'..=b'9' => Some(b - b'0'),
            b'a'..=b'f' => Some(b - b'a' + 10),
            b'A'..=b'F' => Some(b - b'A' + 10),
            _ => None,
        }
    };
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(hi), Some(lo)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2])) {
                out.push((hi << 4) | lo);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

async fn resolve_asset_or_mustache_url(
    state: &Arc<AppState>,
    raw_ref: &str,
    asset_paths: &HashMap<String, String>,
    lua_paths: Option<&HashMap<String, String>>,
    base_snap: Option<&Value>,
    mut out_images: Option<&mut Vec<String>>,
) -> Option<String> {
    let trimmed = raw_ref.trim();
    if trimmed.is_empty() {
        return None;
    }
    let low = trimmed.to_ascii_lowercase();
    if low.starts_with("data:image/") {
        let url = state
            .assets
            .write()
            .await
            .store_data_uri(&state.asset_hmac_key, trimmed);
        if let Some(imgs) = out_images.as_deref_mut() {
            if !url.is_empty() && !imgs.contains(&url) {
                imgs.push(url.clone());
            }
        }
        return Some(url);
    }
    if let Some(inner) = strip_mustache_tag_ci(trimmed, &["inlay", "inlayed"]) {
        return Some(resolve_plugin_inlay_url(state, inner, out_images).await);
    }
    if let Some(inner) = strip_mustache_tag_ci(
        trimmed,
        &["raw", "img", "asset", "image", "path", "emotion"],
    ) {
        return Some(
            resolve_plugin_asset_token_url(
                state,
                inner,
                asset_paths,
                lua_paths,
                base_snap,
                out_images,
            )
            .await,
        );
    }
    if low.starts_with("data:")
        || low.starts_with("http:")
        || low.starts_with("https:")
        || low.starts_with("blob:")
        || low.starts_with('/')
        || low.starts_with('#')
        || low.starts_with("[[rs")
        || low == "none"
        || low.starts_with("var(")
    {
        return None;
    }
    let decoded = decode_percent_lossy(trimmed);
    let mut url = if decoded != trimmed {
        resolve_plugin_asset_token_url(
            state,
            &decoded,
            asset_paths,
            lua_paths,
            base_snap,
            out_images.as_deref_mut(),
        )
        .await
    } else {
        String::new()
    };
    if url.is_empty() {
        url = resolve_plugin_asset_token_url(
            state,
            trimmed,
            asset_paths,
            lua_paths,
            base_snap,
            out_images,
        )
        .await;
    }
    Some(url)
}

async fn rewrite_css_urls(
    state: &Arc<AppState>,
    css: &str,
    asset_paths: &HashMap<String, String>,
    lua_paths: Option<&HashMap<String, String>>,
    base_snap: Option<&Value>,
    quote_char: char,
    mut out_images: Option<&mut Vec<String>>,
) -> String {
    let lower = css.to_ascii_lowercase();
    let mut out = String::with_capacity(css.len());
    let mut pos = 0usize;
    while let Some(rel) = lower[pos..].find("url(") {
        let start = pos + rel;
        let inner_start = start + 4;
        let Some(end_rel) = css[inner_start..].find(')') else {
            break;
        };
        let end = inner_start + end_rel;
        out.push_str(&css[pos..start]);
        let raw_inner = css[inner_start..end].trim();
        let unquoted = raw_inner
            .strip_prefix('"')
            .and_then(|s| s.strip_suffix('"'))
            .or_else(|| {
                raw_inner
                    .strip_prefix('\'')
                    .and_then(|s| s.strip_suffix('\''))
            })
            .unwrap_or(raw_inner)
            .trim();
        let resolved_opt = resolve_asset_or_mustache_url(
            state,
            unquoted,
            asset_paths,
            lua_paths,
            base_snap,
            out_images.as_deref_mut(),
        )
        .await;
        match resolved_opt {
            Some(resolved) if !resolved.is_empty() => {
                out.push_str("url(");
                out.push(quote_char);
                out.push_str(&resolved);
                out.push(quote_char);
                out.push(')');
            }
            _ => {
                out.push_str(&css[start..=end]);
            }
        }
        pos = end + 1;
    }
    out.push_str(&css[pos..]);
    out
}

async fn rewrite_img_tags_and_css(
    state: &Arc<AppState>,
    html: &str,
    asset_paths: &HashMap<String, String>,
    lua_paths: Option<&HashMap<String, String>>,
    base_snap: Option<&Value>,
    mut out_images: Option<&mut Vec<String>>,
) -> String {
    let mut cur = html.to_string();
    let lower_init = cur.to_ascii_lowercase();
    if lower_init.contains("<img") {
        let mut rebuilt = String::with_capacity(cur.len());
        let mut pos = 0usize;
        while let Some(rel) = cur[pos..].to_ascii_lowercase().find("<img") {
            let tag_start = pos + rel;
            let after_img = tag_start + 4;
            let boundary_ok = cur
                .as_bytes()
                .get(after_img)
                .is_none_or(|&b| b.is_ascii_whitespace() || b == b'=' || b == b'>' || b == b'/');
            let Some(gt_rel) = cur[after_img..].find('>') else {
                break;
            };
            let tag_end = after_img + gt_rel;
            if !boundary_ok {
                rebuilt.push_str(&cur[pos..=tag_end]);
                pos = tag_end + 1;
                continue;
            }
            rebuilt.push_str(&cur[pos..tag_start]);
            let tag_slice = &cur[tag_start..=tag_end];
            if let Some(new_tag) = rewrite_single_img_tag(
                state,
                tag_slice,
                asset_paths,
                lua_paths,
                base_snap,
                out_images.as_deref_mut(),
            )
            .await
            {
                rebuilt.push_str(&new_tag);
            } else {
                rebuilt.push_str(tag_slice);
            }
            pos = tag_end + 1;
        }
        rebuilt.push_str(&cur[pos..]);
        cur = rebuilt;
    }

    if cur.to_ascii_lowercase().contains("url(") {
        // Rewrite inline style="..." / style='...'
        let mut rebuilt = String::with_capacity(cur.len());
        let mut pos = 0usize;
        while let Some(rel) = cur[pos..].to_ascii_lowercase().find("style") {
            let st_start = pos + rel;
            let mut scan = st_start + 5;
            let bytes = cur.as_bytes();
            let before_ok = st_start == 0
                || !bytes[st_start - 1].is_ascii_alphanumeric() && bytes[st_start - 1] != b'-';
            while scan < bytes.len() && bytes[scan].is_ascii_whitespace() {
                scan += 1;
            }
            if !before_ok || bytes.get(scan) != Some(&b'=') {
                rebuilt.push_str(&cur[pos..st_start + 5]);
                pos = st_start + 5;
                continue;
            }
            scan += 1;
            while scan < bytes.len() && bytes[scan].is_ascii_whitespace() {
                scan += 1;
            }
            let Some(&quote) = bytes.get(scan).filter(|&&b| b == b'"' || b == b'\'') else {
                rebuilt.push_str(&cur[pos..scan]);
                pos = scan;
                continue;
            };
            let val_start = scan + 1;
            let Some(val_end_rel) = cur[val_start..].find(quote as char) else {
                break;
            };
            let val_end = val_start + val_end_rel;
            rebuilt.push_str(&cur[pos..val_start]);
            let val_slice = &cur[val_start..val_end];
            if val_slice.to_ascii_lowercase().contains("url(") {
                let inner_q = if quote == b'"' { '\'' } else { '"' };
                let rw = rewrite_css_urls(
                    state,
                    val_slice,
                    asset_paths,
                    lua_paths,
                    base_snap,
                    inner_q,
                    out_images.as_deref_mut(),
                )
                .await;
                rebuilt.push_str(&rw);
            } else {
                rebuilt.push_str(val_slice);
            }
            rebuilt.push(quote as char);
            pos = val_end + 1;
        }
        rebuilt.push_str(&cur[pos..]);
        cur = rebuilt;

        // Rewrite <style>...</style>
        if cur.to_ascii_lowercase().contains("<style") {
            let mut rebuilt2 = String::with_capacity(cur.len());
            let mut pos2 = 0usize;
            while let Some(rel) = cur[pos2..].to_ascii_lowercase().find("<style") {
                let s_start = pos2 + rel;
                let Some(gt_rel) = cur[s_start..].find('>') else {
                    break;
                };
                let css_start = s_start + gt_rel + 1;
                let Some(close_rel) = cur[css_start..].to_ascii_lowercase().find("</style>") else {
                    break;
                };
                let css_end = css_start + close_rel;
                rebuilt2.push_str(&cur[pos2..css_start]);
                let css_body = &cur[css_start..css_end];
                if css_body.to_ascii_lowercase().contains("url(") {
                    let rw = rewrite_css_urls(
                        state,
                        css_body,
                        asset_paths,
                        lua_paths,
                        base_snap,
                        '\'',
                        out_images.as_deref_mut(),
                    )
                    .await;
                    rebuilt2.push_str(&rw);
                } else {
                    rebuilt2.push_str(css_body);
                }
                rebuilt2.push_str(&cur[css_end..css_end + 8]);
                pos2 = css_end + 8;
            }
            rebuilt2.push_str(&cur[pos2..]);
            cur = rebuilt2;
        }
    }

    cur
}

async fn rewrite_single_img_tag(
    state: &Arc<AppState>,
    tag: &str,
    asset_paths: &HashMap<String, String>,
    lua_paths: Option<&HashMap<String, String>>,
    base_snap: Option<&Value>,
    mut out_images: Option<&mut Vec<String>>,
) -> Option<String> {
    if tag.len() > 5 && tag.ends_with('>') {
        let inner = tag[4..tag.len() - 1].trim();
        let inner = inner.strip_suffix('/').map(str::trim).unwrap_or(inner);
        if let Some(after_eq) = inner.strip_prefix('=') {
            let raw_eq = after_eq.trim();
            let unquoted = raw_eq
                .strip_prefix('"')
                .and_then(|s| s.strip_suffix('"'))
                .or_else(|| raw_eq.strip_prefix('\'').and_then(|s| s.strip_suffix('\'')))
                .unwrap_or(raw_eq)
                .trim();
            if let Some(resolved) = resolve_asset_or_mustache_url(
                state,
                unquoted,
                asset_paths,
                lua_paths,
                base_snap,
                out_images.as_deref_mut(),
            )
            .await
            {
                if !resolved.is_empty() {
                    return Some(format!("<img class=\"msg-img\" src=\"{resolved}\" />"));
                }
            }
        }
    }

    let lower = tag.to_ascii_lowercase();
    let bytes = tag.as_bytes();
    let mut scan = 0usize;
    while let Some(rel) = lower[scan..].find("src") {
        let idx = scan + rel;
        let before_ok =
            idx > 0 && !bytes[idx - 1].is_ascii_alphanumeric() && bytes[idx - 1] != b'-';
        let mut after = idx + 3;
        while after < bytes.len() && bytes[after].is_ascii_whitespace() {
            after += 1;
        }
        if !before_ok || bytes.get(after) != Some(&b'=') {
            scan = idx + 3;
            continue;
        }
        after += 1;
        while after < bytes.len() && bytes[after].is_ascii_whitespace() {
            after += 1;
        }
        let (val_start, val_end, raw_src) = match bytes.get(after) {
            Some(&q @ (b'"' | b'\'')) => {
                let vs = after + 1;
                let ve_rel = tag[vs..].find(q as char)?;
                (after, vs + ve_rel + 1, tag[vs..vs + ve_rel].trim())
            }
            _ => {
                let vs = after;
                let mut ve = vs;
                while ve < bytes.len() && !bytes[ve].is_ascii_whitespace() && bytes[ve] != b'>' {
                    ve += 1;
                }
                (vs, ve, tag[vs..ve].trim())
            }
        };

        let src_low = raw_src.to_ascii_lowercase();
        let next_url = resolve_asset_or_mustache_url(
            state,
            raw_src,
            asset_paths,
            lua_paths,
            base_snap,
            out_images,
        )
        .await?;

        if next_url.is_empty() && !src_low.starts_with("{{") {
            return None;
        }
        let mut out = String::with_capacity(tag.len());
        out.push_str(&tag[..val_start]);
        out.push('"');
        out.push_str(&next_url);
        out.push('"');
        out.push_str(&tag[val_end..]);
        return Some(out);
    }
    None
}

fn strip_mustache_tag_ci<'a>(raw: &'a str, prefixes: &[&str]) -> Option<&'a str> {
    let trimmed = raw.trim();
    if !trimmed.starts_with("{{") || !trimmed.ends_with("}}") {
        return None;
    }
    let inner = &trimmed[2..trimmed.len() - 2];
    for p in prefixes {
        let prefix = format!("{p}::");
        if inner
            .get(..prefix.len())
            .is_some_and(|head| head.eq_ignore_ascii_case(&prefix))
        {
            return Some(inner[prefix.len()..].trim());
        }
    }
    None
}

pub(crate) async fn resolve_plugin_html_assets_with_images(
    state: &Arc<AppState>,
    raw_html: &str,
    asset_paths_by_name: &HashMap<String, String>,
    lua_asset_paths: Option<&HashMap<String, String>>,
    base_snap: Option<&Value>,
    out_images: Option<&mut Vec<String>>,
) -> String {
    if raw_html.is_empty() {
        return String::new();
    }
    let mut next_html = strip_script_tags_ci(raw_html);
    if next_html.contains("{{") && next_html.contains("}}") {
        let catalog = state.runtime.read().await.catalog.clone();
        let mut cbs = build_cbs_ctx_from_snapshot(base_snap, &catalog, "char", None);
        next_html = eval_preset_cbs(&next_html, &mut cbs);
    }

    let tctx = state.plugins.get_turn_context().await;
    let combined_paths = collect_turn_asset_paths(tctx.char_obj.as_ref(), asset_paths_by_name);

    let mut collected_imgs = out_images.as_deref().cloned().unwrap_or_default();
    next_html = rewrite_img_tags_and_css(
        state,
        &next_html,
        &combined_paths,
        lua_asset_paths,
        base_snap,
        Some(&mut collected_imgs),
    )
    .await;

    if next_html.to_ascii_lowercase().contains("::") {
        let imgs_shared = Arc::new(std::sync::Mutex::new(std::mem::take(&mut collected_imgs)));
        let push_local_imgs = |target: &Arc<std::sync::Mutex<Vec<String>>>, items: Vec<String>| {
            if !items.is_empty() {
                let mut g = target.lock().unwrap();
                for u in items {
                    if !u.is_empty() && !g.contains(&u) {
                        g.push(u);
                    }
                }
            }
        };
        for tag in ["{{inlay::", "{{inlayed::"] {
            if next_html.to_ascii_lowercase().contains(tag) {
                next_html = replace_all_async(&next_html, tag, "}}", |inner| {
                    let st = state.clone();
                    let dst = imgs_shared.clone();
                    Box::pin(async move {
                        let mut local = Vec::new();
                        let url = resolve_plugin_inlay_url(&st, &inner, Some(&mut local)).await;
                        push_local_imgs(&dst, local);
                        if url.is_empty() {
                            String::new()
                        } else {
                            format!("<img class=\"msg-img\" src=\"{url}\" />")
                        }
                    })
                })
                .await;
            }
        }
        for tag in ["{{raw::", "{{path::"] {
            if next_html.to_ascii_lowercase().contains(tag) {
                let cp = combined_paths.clone();
                let lp = lua_asset_paths.cloned();
                let bs = base_snap.cloned();
                next_html = replace_all_async(&next_html, tag, "}}", |inner| {
                    let st = state.clone();
                    let cp_c = cp.clone();
                    let lp_c = lp.clone();
                    let bs_c = bs.clone();
                    let dst = imgs_shared.clone();
                    Box::pin(async move {
                        let mut local = Vec::new();
                        let url = resolve_plugin_asset_token_url(
                            &st,
                            &inner,
                            &cp_c,
                            lp_c.as_ref(),
                            bs_c.as_ref(),
                            Some(&mut local),
                        )
                        .await;
                        push_local_imgs(&dst, local);
                        url
                    })
                })
                .await;
            }
        }
        for tag in ["{{img::", "{{asset::", "{{image::", "{{emotion::"] {
            if next_html.to_ascii_lowercase().contains(tag) {
                let cp = combined_paths.clone();
                let lp = lua_asset_paths.cloned();
                let bs = base_snap.cloned();
                next_html = replace_all_async(&next_html, tag, "}}", |inner| {
                    let st = state.clone();
                    let cp_c = cp.clone();
                    let lp_c = lp.clone();
                    let bs_c = bs.clone();
                    let dst = imgs_shared.clone();
                    Box::pin(async move {
                        let mut local = Vec::new();
                        let url = resolve_plugin_asset_token_url(
                            &st,
                            &inner,
                            &cp_c,
                            lp_c.as_ref(),
                            bs_c.as_ref(),
                            Some(&mut local),
                        )
                        .await;
                        push_local_imgs(&dst, local);
                        if url.is_empty() {
                            String::new()
                        } else {
                            format!("<img class=\"msg-img\" src=\"{url}\" />")
                        }
                    })
                })
                .await;
            }
        }
        collected_imgs = imgs_shared.lock().unwrap().clone();
    }

    if let Some(dst) = out_images {
        for u in collected_imgs {
            if !u.is_empty() && !dst.contains(&u) {
                dst.push(u);
            }
        }
    }
    next_html
}

pub(crate) async fn resolve_plugin_html_assets(
    state: &Arc<AppState>,
    raw_html: &str,
    asset_paths_by_name: &HashMap<String, String>,
    lua_asset_paths: Option<&HashMap<String, String>>,
    base_snap: Option<&Value>,
) -> String {
    resolve_plugin_html_assets_with_images(
        state,
        raw_html,
        asset_paths_by_name,
        lua_asset_paths,
        base_snap,
        None,
    )
    .await
}

pub(crate) async fn resolve_plugin_ui_assets(
    state: &Arc<AppState>,
    ui_val: Value,
    base_snap: Option<&Value>,
) -> Value {
    let empty_paths = HashMap::new();
    let Some(mut obj) = ui_val.as_object().cloned() else {
        return ui_val;
    };
    if let Some(html) = obj.get("html").and_then(Value::as_str).map(str::to_string) {
        let resolved =
            resolve_plugin_html_assets(state, &html, &empty_paths, None, base_snap).await;
        obj.insert("html".into(), Value::String(resolved));
        return Value::Object(obj);
    }
    if let Some(arr) = obj.get("rootWidgets").and_then(Value::as_array).cloned() {
        let mut next_widgets = Vec::with_capacity(arr.len());
        for w in arr {
            if let Some(mut w_obj) = w.as_object().cloned() {
                if let Some(html) = w_obj
                    .get("html")
                    .and_then(Value::as_str)
                    .map(str::to_string)
                {
                    let resolved =
                        resolve_plugin_html_assets(state, &html, &empty_paths, None, base_snap)
                            .await;
                    w_obj.insert("html".into(), Value::String(resolved));
                }
                next_widgets.push(Value::Object(w_obj));
            } else {
                next_widgets.push(w);
            }
        }
        obj.insert("rootWidgets".into(), Value::Array(next_widgets));
    }
    Value::Object(obj)
}

fn is_valid_hex32(id: &str) -> bool {
    id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit())
}

fn is_safe_blob_mime(mime: &str) -> bool {
    let lower = mime.trim().to_ascii_lowercase();
    if let Some(rest) = lower.strip_prefix("image/") {
        matches!(rest, "png" | "jpeg" | "gif" | "webp" | "avif" | "bmp")
    } else if let Some(rest) = lower.strip_prefix("audio/") {
        !rest.is_empty()
            && rest
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'+' | b'-'))
    } else if let Some(rest) = lower.strip_prefix("video/") {
        !rest.is_empty()
            && rest
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'+' | b'-'))
    } else {
        false
    }
}

pub async fn get_plugins(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    peer: PeerIp,
) -> Response {
    if let Err(resp) = require_auth(&state, &headers, peer) {
        return resp;
    }
    let (pc_conn, pc_seen) = {
        let rt = state.runtime.read().await;
        (rt.pc_connected, rt.pc_last_seen)
    };
    let pc_alive = pc_conn && now_ms().saturating_sub(pc_seen) < 12_000;
    let rpc_alive = state.rpc.is_connected(pc_conn, pc_seen);
    let remote_direct_only = state.config.read().await.remote_direct_only;
    let plugins = state.plugins.list_plugins().await;
    json_response(
        StatusCode::OK,
        json!({
            "ok": true,
            "pcConnected": pc_alive,
            "rpcConnected": rpc_alive,
            "remoteDirectOnly": remote_direct_only,
            "plugins": plugins,
        }),
        &headers,
    )
}

pub async fn post_plugins_settings(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    peer: PeerIp,
    body_bytes: bytes::Bytes,
) -> Response {
    if let Err(resp) = require_auth(&state, &headers, peer) {
        return resp;
    }
    let body = match parse_json_body(&headers, &body_bytes) {
        Ok(v) => v,
        Err(resp) => return resp,
    };
    let mut changed = false;
    {
        let mut cfg = state.config.write().await;
        if let Some(rdo) = body.get("remoteDirectOnly").and_then(Value::as_bool) {
            cfg.remote_direct_only = rdo;
            changed = true;
        }
        if let Some(bp) = body.get("backendPlugins").and_then(Value::as_object) {
            if !cfg.backend_plugins.is_object() {
                cfg.backend_plugins = Value::Object(Map::new());
            }
            if let Some(dst) = cfg.backend_plugins.as_object_mut() {
                for (k, v) in bp {
                    dst.insert(k.clone(), v.clone());
                }
            }
            changed = true;
        }
    }
    if changed {
        state.persist_config().await;
        state.plugins.reconcile_enabled_plugins().await;
    }
    let remote_direct_only = state.config.read().await.remote_direct_only;
    let plugins = state.plugins.list_plugins().await;
    json_response(
        StatusCode::OK,
        json!({
            "ok": true,
            "remoteDirectOnly": remote_direct_only,
            "plugins": plugins,
        }),
        &headers,
    )
}

pub async fn post_plugins_sync_pc(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    peer: PeerIp,
) -> Response {
    if let Err(resp) = require_auth(&state, &headers, peer) {
        return resp;
    }
    match state.plugins.sync_pc_plugins().await {
        Ok(plugins) => {
            refresh_display_snapshot(&state).await;
            json_response(
                StatusCode::OK,
                json!({ "ok": true, "plugins": plugins }),
                &headers,
            )
        }
        Err(e) => json_response(StatusCode::BAD_GATEWAY, json!({ "error": e }), &headers),
    }
}

pub async fn post_plugins_reload_pc(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    peer: PeerIp,
    body_bytes: bytes::Bytes,
) -> Response {
    if let Err(resp) = require_auth(&state, &headers, peer) {
        return resp;
    }
    let body = match parse_json_body(&headers, &body_bytes) {
        Ok(v) => v,
        Err(resp) => return resp,
    };
    let target_name = body
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let (pc_conn, pc_seen) = {
        let rt = state.runtime.read().await;
        (rt.pc_connected, rt.pc_last_seen)
    };
    if state.rpc.is_connected(pc_conn, pc_seen) {
        let _ = state
            .rpc
            .invoke(
                pc_conn,
                pc_seen,
                "db.reloadPcPlugins",
                Vec::new(),
                Duration::from_secs(8),
            )
            .await;
        tokio::time::sleep(Duration::from_millis(150)).await;
    }
    match state.plugins.reload_plugins(&target_name).await {
        Ok(plugins) => {
            refresh_display_snapshot(&state).await;
            json_response(
                StatusCode::OK,
                json!({ "ok": true, "plugins": plugins }),
                &headers,
            )
        }
        Err(e) => json_response(StatusCode::BAD_GATEWAY, json!({ "error": e }), &headers),
    }
}

pub async fn post_plugins_upload(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    peer: PeerIp,
    body_bytes: bytes::Bytes,
) -> Response {
    if let Err(resp) = require_auth(&state, &headers, peer) {
        return resp;
    }
    let body = match parse_json_body(&headers, &body_bytes) {
        Ok(v) => v,
        Err(resp) => return resp,
    };
    let filename = body.get("filename").and_then(Value::as_str).unwrap_or("");
    let script = body.get("script").and_then(Value::as_str).unwrap_or("");
    let enabled = body.get("enabled").and_then(Value::as_bool) != Some(false);
    match state
        .plugins
        .add_custom_plugin(filename, script, enabled)
        .await
    {
        Ok(plugins) => {
            refresh_display_snapshot(&state).await;
            json_response(
                StatusCode::OK,
                json!({ "ok": true, "plugins": plugins }),
                &headers,
            )
        }
        Err(e) => json_response(StatusCode::BAD_REQUEST, json!({ "error": e }), &headers),
    }
}

pub async fn post_plugins_toggle(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    peer: PeerIp,
    body_bytes: bytes::Bytes,
) -> Response {
    if let Err(resp) = require_auth(&state, &headers, peer) {
        return resp;
    }
    let body = match parse_json_body(&headers, &body_bytes) {
        Ok(v) => v,
        Err(resp) => return resp,
    };
    let name = body.get("name").and_then(Value::as_str).unwrap_or("");
    let enabled = body.get("enabled").and_then(Value::as_bool) == Some(true);
    match state.plugins.toggle_plugin(name, enabled).await {
        Ok(plugins) => {
            refresh_display_snapshot(&state).await;
            json_response(
                StatusCode::OK,
                json!({ "ok": true, "plugins": plugins }),
                &headers,
            )
        }
        Err(e) => json_response(StatusCode::BAD_REQUEST, json!({ "error": e }), &headers),
    }
}

pub async fn post_plugins_args(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    peer: PeerIp,
    body_bytes: bytes::Bytes,
) -> Response {
    if let Err(resp) = require_auth(&state, &headers, peer) {
        return resp;
    }
    let body = match parse_json_body(&headers, &body_bytes) {
        Ok(v) => v,
        Err(resp) => return resp,
    };
    let name = body.get("name").and_then(Value::as_str).unwrap_or("");
    let args = body
        .get("args")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    match state.plugins.update_plugin_args(name, &args).await {
        Ok(plugins) => {
            refresh_display_snapshot(&state).await;
            json_response(
                StatusCode::OK,
                json!({ "ok": true, "plugins": plugins }),
                &headers,
            )
        }
        Err(e) => json_response(StatusCode::BAD_REQUEST, json!({ "error": e }), &headers),
    }
}

#[derive(Deserialize)]
pub struct GuiSrcdocQuery {
    name: Option<String>,
    #[serde(rename = "entryId")]
    entry_id: Option<String>,
    theme: Option<String>,
    transparent: Option<String>,
}

pub async fn get_plugins_gui_srcdoc(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    peer: PeerIp,
    Query(q): Query<GuiSrcdocQuery>,
) -> Response {
    if let Err(resp) = require_auth(&state, &headers, peer) {
        return resp;
    }
    state.plugins.invalidate_read_cache().await;
    let p_name = q.name.as_deref().unwrap_or("");
    let entry_id = q.entry_id.as_deref().unwrap_or("");
    let theme = q.theme.as_deref().unwrap_or("dark");
    let Some(mut out) = state.plugins.get_gui_srcdoc(p_name, entry_id, theme).await else {
        return json_response(
            StatusCode::NOT_FOUND,
            json!({ "error": "플러그인을 찾을 수 없습니다." }),
            &headers,
        );
    };
    if let Some(obj) = out.as_object_mut() {
        obj.insert("ok".into(), Value::Bool(true));
    }
    json_response(StatusCode::OK, out, &headers)
}

pub async fn get_plugins_live_gui_srcdoc(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    peer: PeerIp,
    Query(q): Query<GuiSrcdocQuery>,
) -> Response {
    if let Err(resp) = require_auth(&state, &headers, peer) {
        return resp;
    }
    let p_name = q.name.as_deref().unwrap_or("");
    let theme = q.theme.as_deref().unwrap_or("dark");
    let transparent = matches!(q.transparent.as_deref(), Some("1" | "true" | "yes"));
    let Some(mut out) = state
        .plugins
        .get_live_gui_viewer_srcdoc(p_name, theme, transparent)
        .await
    else {
        return json_response(
            StatusCode::NOT_FOUND,
            json!({ "error": "플러그인을 찾을 수 없습니다." }),
            &headers,
        );
    };
    if let Some(obj) = out.as_object_mut() {
        obj.insert("ok".into(), Value::Bool(true));
    }
    json_response(StatusCode::OK, out, &headers)
}

pub async fn post_plugins_live_gui_open(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    peer: PeerIp,
    body_bytes: bytes::Bytes,
) -> Response {
    if let Err(resp) = require_auth(&state, &headers, peer) {
        return resp;
    }
    let body = match parse_json_body(&headers, &body_bytes) {
        Ok(v) => v,
        Err(resp) => return resp,
    };
    let plugin_name = body.get("pluginName").and_then(Value::as_str).unwrap_or("");
    let entry_id = body.get("entryId").and_then(Value::as_str).unwrap_or("");
    let attach = body.get("attach").and_then(Value::as_bool) == Some(true);
    match state
        .plugins
        .open_live_backend_gui(plugin_name, entry_id, attach)
        .await
    {
        Ok(out) => {
            let base_snap = state.runtime.read().await.base_snapshot.clone();
            let resolved = resolve_plugin_ui_assets(&state, out, base_snap.as_ref()).await;
            json_response(StatusCode::OK, resolved, &headers)
        }
        Err(e) => json_response(StatusCode::BAD_REQUEST, json!({ "error": e }), &headers),
    }
}

fn live_gui_client_view(body: &Value) -> LiveGuiClientView {
    let field = |name: &str| -> String {
        body.get(name)
            .and_then(Value::as_str)
            .unwrap_or("")
            .chars()
            .take(64)
            .collect()
    };
    LiveGuiClientView {
        rev: field("rev"),
        styles_rev: field("stylesRev"),
    }
}

pub async fn post_plugins_live_gui_event(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    peer: PeerIp,
    body_bytes: bytes::Bytes,
) -> Response {
    if let Err(resp) = require_auth(&state, &headers, peer) {
        return resp;
    }
    let body = match parse_json_body(&headers, &body_bytes) {
        Ok(v) => v,
        Err(resp) => return resp,
    };
    let slice32 = |field: &str| -> String {
        body.get(field)
            .and_then(Value::as_str)
            .unwrap_or("")
            .chars()
            .take(32)
            .collect()
    };
    let opts = LiveGuiEventOptions {
        plugin_name: body
            .get("pluginName")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        node_id: risumote_core::lenient_serde::json_to_u64(body.get("nodeId")).unwrap_or(0),
        event_type: body
            .get("eventType")
            .and_then(Value::as_str)
            .unwrap_or("click")
            .to_string(),
        value: body.get("value").cloned(),
        checked: body.get("checked").and_then(Value::as_bool),
        fire_click: body.get("fireClick").and_then(Value::as_bool) == Some(true),
        x: body.get("x").and_then(Value::as_f64).unwrap_or(24.0),
        y: body.get("y").and_then(Value::as_f64).unwrap_or(24.0),
        key: slice32("key"),
        code: slice32("code"),
        alt_key: body.get("altKey").and_then(Value::as_bool) == Some(true),
        ctrl_key: body.get("ctrlKey").and_then(Value::as_bool) == Some(true),
        meta_key: body.get("metaKey").and_then(Value::as_bool) == Some(true),
        shift_key: body.get("shiftKey").and_then(Value::as_bool) == Some(true),
    };
    let view = live_gui_client_view(&body);
    match state
        .plugins
        .dispatch_live_backend_gui_event(opts, &view)
        .await
    {
        Ok(out) => {
            let base_snap = state.runtime.read().await.base_snapshot.clone();
            let resolved = resolve_plugin_ui_assets(&state, out, base_snap.as_ref()).await;
            json_response(StatusCode::OK, resolved, &headers)
        }
        Err(e) => json_response(StatusCode::BAD_REQUEST, json!({ "error": e }), &headers),
    }
}

pub async fn post_plugins_live_gui_close(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    peer: PeerIp,
    body_bytes: bytes::Bytes,
) -> Response {
    if let Err(resp) = require_auth(&state, &headers, peer) {
        return resp;
    }
    let body = match parse_json_body(&headers, &body_bytes) {
        Ok(v) => v,
        Err(resp) => return resp,
    };
    let plugin_name = body.get("pluginName").and_then(Value::as_str).unwrap_or("");
    let mut out = state.plugins.close_live_backend_gui(plugin_name).await;
    let raw_ui = state.plugins.get_floating_ui_state(false).await;
    let base_snap = state.runtime.read().await.base_snapshot.clone();
    let plugin_floating_ui = resolve_plugin_ui_assets(&state, raw_ui, base_snap.as_ref()).await;
    if let Some(obj) = out.as_object_mut() {
        obj.insert("pluginFloatingUi".into(), plugin_floating_ui);
    }
    json_response(StatusCode::OK, out, &headers)
}

pub async fn post_plugins_live_gui_poll(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    peer: PeerIp,
    body_bytes: bytes::Bytes,
) -> Response {
    if let Err(resp) = require_auth(&state, &headers, peer) {
        return resp;
    }
    let body = match parse_json_body(&headers, &body_bytes) {
        Ok(v) => v,
        Err(resp) => return resp,
    };
    let plugin_name = body.get("pluginName").and_then(Value::as_str).unwrap_or("");
    let out = state
        .plugins
        .poll_live_backend_gui(plugin_name, &live_gui_client_view(&body))
        .await;
    let base_snap = state.runtime.read().await.base_snapshot.clone();
    let resolved = resolve_plugin_ui_assets(&state, out, base_snap.as_ref()).await;
    json_response(StatusCode::OK, resolved, &headers)
}

pub async fn get_plugins_vm_blob(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    if !is_valid_hex32(&id) {
        return json_response(
            StatusCode::NOT_FOUND,
            json!({ "error": "Not found" }),
            &headers,
        );
    }
    if let Err(resp) = require_asset_auth(&state, &headers) {
        return resp;
    }
    let Some(blob) = state.plugins.read_vm_object_url(&id) else {
        return (
            StatusCode::NOT_FOUND,
            [
                (header::CONTENT_TYPE, "application/json; charset=utf-8"),
                (header::CACHE_CONTROL, "no-store"),
            ],
            json!({ "error": "Not found" }).to_string(),
        )
            .into_response();
    };
    if blob.bytes.is_empty() {
        return (
            StatusCode::NOT_FOUND,
            [
                (header::CONTENT_TYPE, "application/json; charset=utf-8"),
                (header::CACHE_CONTROL, "no-store"),
            ],
            json!({ "error": "Not found" }).to_string(),
        )
            .into_response();
    }
    let safe_mime = if is_safe_blob_mime(&blob.mime) {
        blob.mime
    } else {
        "application/octet-stream".to_string()
    };
    let mut out_headers = HeaderMap::new();
    apply_cors(&headers, &mut out_headers);
    if let Ok(hv) = safe_mime.parse() {
        out_headers.insert(header::CONTENT_TYPE, hv);
    }
    if let Ok(hv) = blob.bytes.len().to_string().parse() {
        out_headers.insert(header::CONTENT_LENGTH, hv);
    }
    out_headers.insert(
        header::CACHE_CONTROL,
        "private, max-age=3600".parse().expect("valid header"),
    );
    out_headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        "nosniff".parse().expect("valid header"),
    );
    out_headers.insert(
        header::CONTENT_SECURITY_POLICY,
        "default-src 'none'; sandbox".parse().expect("valid header"),
    );
    (StatusCode::OK, out_headers, Body::from(blob.bytes)).into_response()
}

pub async fn get_plugins_vm_download(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    if !is_valid_hex32(&id) {
        return json_response(
            StatusCode::NOT_FOUND,
            json!({ "error": "Not found" }),
            &headers,
        );
    }
    if let Err(resp) = require_asset_auth(&state, &headers) {
        return resp;
    }
    let Some(dl) = state.plugins.read_vm_download(&id) else {
        return (
            StatusCode::NOT_FOUND,
            [
                (header::CONTENT_TYPE, "application/json; charset=utf-8"),
                (header::CACHE_CONTROL, "no-store"),
            ],
            json!({ "error": "Not found" }).to_string(),
        )
            .into_response();
    };
    let raw_name = if dl.filename.trim().is_empty() {
        "download"
    } else {
        dl.filename.trim()
    };
    const URI_COMPONENT_ENCODE_SET: &percent_encoding::AsciiSet = &NON_ALPHANUMERIC
        .remove(b'-')
        .remove(b'_')
        .remove(b'.')
        .remove(b'!')
        .remove(b'~')
        .remove(b'*')
        .remove(b'\'')
        .remove(b'(')
        .remove(b')');
    let encoded_name = utf8_percent_encode(raw_name, URI_COMPONENT_ENCODE_SET).to_string();
    let disposition = format!("attachment; filename=\"download\"; filename*=UTF-8''{encoded_name}");

    let mut out_headers = HeaderMap::new();
    apply_cors(&headers, &mut out_headers);
    out_headers.insert(
        header::CONTENT_TYPE,
        "application/octet-stream".parse().expect("valid header"),
    );
    if let Ok(hv) = dl.bytes.len().to_string().parse() {
        out_headers.insert(header::CONTENT_LENGTH, hv);
    }
    if let Ok(hv) = disposition.parse() {
        out_headers.insert(header::CONTENT_DISPOSITION, hv);
    }
    out_headers.insert(header::CACHE_CONTROL, "no-store".parse().expect("valid"));
    out_headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        "nosniff".parse().expect("valid header"),
    );
    out_headers.insert(
        header::CONTENT_SECURITY_POLICY,
        "default-src 'none'; sandbox".parse().expect("valid header"),
    );
    (StatusCode::OK, out_headers, Body::from(dl.bytes)).into_response()
}

pub async fn post_plugins_live_gui_files(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    peer: PeerIp,
    body_bytes: bytes::Bytes,
) -> Response {
    if let Err(resp) = require_auth(&state, &headers, peer) {
        return resp;
    }
    let body = match parse_json_body(&headers, &body_bytes) {
        Ok(v) => v,
        Err(resp) => return resp,
    };
    let plugin_name = body.get("pluginName").and_then(Value::as_str).unwrap_or("");
    let node_id = risumote_core::lenient_serde::json_to_u64(body.get("nodeId")).unwrap_or(0);
    let files: Vec<LiveGuiFileInput> = body
        .get("files")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .map(|f| LiveGuiFileInput {
                    name: f
                        .get("name")
                        .and_then(Value::as_str)
                        .unwrap_or("file")
                        .to_string(),
                    r#type: f
                        .get("type")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string(),
                    last_modified: risumote_core::lenient_serde::json_to_u64(f.get("lastModified"))
                        .unwrap_or(0),
                    data_b64: f
                        .get("dataB64")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string(),
                })
                .collect()
        })
        .unwrap_or_default();
    match state
        .plugins
        .set_live_gui_files(plugin_name, node_id, files, &live_gui_client_view(&body))
        .await
    {
        Ok(out) => {
            let base_snap = state.runtime.read().await.base_snapshot.clone();
            let resolved = resolve_plugin_ui_assets(&state, out, base_snap.as_ref()).await;
            json_response(StatusCode::OK, resolved, &headers)
        }
        Err(e) => json_response(StatusCode::BAD_REQUEST, json!({ "error": e }), &headers),
    }
}

#[derive(Deserialize)]
pub struct RuntimeRecallQuery {
    name: Option<String>,
    #[serde(rename = "chatUuid")]
    chat_uuid: Option<String>,
}

pub async fn get_plugins_runtime_recall(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    peer: PeerIp,
    Query(q): Query<RuntimeRecallQuery>,
) -> Response {
    if let Err(resp) = require_auth(&state, &headers, peer) {
        return resp;
    }
    let p_name = q.name.as_deref().unwrap_or("");
    let chat_uuid = q.chat_uuid.as_deref().unwrap_or("");
    let data = state
        .plugins
        .get_plugin_runtime_recall(p_name, chat_uuid)
        .await;
    if p_name.is_empty() {
        json_response(
            StatusCode::OK,
            json!({ "ok": true, "plugins": data }),
            &headers,
        )
    } else {
        json_response(
            StatusCode::OK,
            json!({ "ok": true, "recall": data }),
            &headers,
        )
    }
}

pub async fn post_plugins_gui_rpc(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    peer: PeerIp,
    body_bytes: bytes::Bytes,
) -> Response {
    if let Err(resp) = require_auth(&state, &headers, peer) {
        return resp;
    }
    let body = match parse_json_body(&headers, &body_bytes) {
        Ok(v) => v,
        Err(resp) => return resp,
    };
    let plugin_name = body.get("pluginName").and_then(Value::as_str).unwrap_or("");
    let method = body.get("method").and_then(Value::as_str).unwrap_or("");
    let args = body
        .get("args")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let gui_instance_id = body
        .get("guiInstanceId")
        .and_then(Value::as_str)
        .unwrap_or("");
    match state
        .plugins
        .handle_gui_rpc(plugin_name, method, args, gui_instance_id)
        .await
    {
        Ok(value) => json_response(
            StatusCode::OK,
            json!({ "ok": true, "value": value }),
            &headers,
        ),
        Err(e) => json_response(StatusCode::BAD_REQUEST, json!({ "error": e }), &headers),
    }
}

pub async fn post_plugins_gui_rpc_batch(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    peer: PeerIp,
    body_bytes: bytes::Bytes,
) -> Response {
    if let Err(resp) = require_auth(&state, &headers, peer) {
        return resp;
    }
    let body = match parse_json_body(&headers, &body_bytes) {
        Ok(v) => v,
        Err(resp) => return resp,
    };
    let plugin_name = body.get("pluginName").and_then(Value::as_str).unwrap_or("");
    let calls = body
        .get("calls")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let gui_instance_id = body
        .get("guiInstanceId")
        .and_then(Value::as_str)
        .unwrap_or("");
    let results = state
        .plugins
        .handle_gui_rpc_batch(plugin_name, calls, gui_instance_id)
        .await;
    json_response(
        StatusCode::OK,
        json!({ "ok": true, "results": results }),
        &headers,
    )
}

pub async fn post_plugins_surface_action(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    peer: PeerIp,
    body_bytes: bytes::Bytes,
) -> Response {
    if let Err(resp) = require_auth(&state, &headers, peer) {
        return resp;
    }
    let body = match parse_json_body(&headers, &body_bytes) {
        Ok(v) => v,
        Err(resp) => return resp,
    };
    let (snap_ci, snap_chi, prev_ver, pc_conn, pc_seen) = {
        let rt = state.runtime.read().await;
        (
            rt.snapshot
                .get("charIndex")
                .and_then(Value::as_i64)
                .unwrap_or(-1) as isize,
            rt.snapshot
                .get("chatIndex")
                .and_then(Value::as_i64)
                .unwrap_or(-1) as isize,
            rt.snapshot_version,
            rt.pc_connected,
            rt.pc_last_seen,
        )
    };
    let char_index = parse_optional_isize(body.get("charIndex")).unwrap_or(snap_ci);
    let chat_index = parse_optional_isize(body.get("chatIndex")).unwrap_or(snap_chi);

    let opts = SurfaceActionOptions {
        char_index,
        chat_index,
        msg_index: parse_optional_isize(body.get("msgIndex")).unwrap_or(-1),
        chat_id: body
            .get("chatId")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        action_html: body
            .get("actionHtml")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        dataset: body
            .get("dataset")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default(),
        selector: body
            .get("selector")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        text_content: body
            .get("textContent")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        aria_label: body
            .get("ariaLabel")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        title: body
            .get("title")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        class_name: body
            .get("className")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        sibling_index: parse_optional_isize(body.get("siblingIndex")).unwrap_or(-1),
    };

    let out = match state.plugins.dispatch_surface_action(opts).await {
        Ok(v) => v,
        Err(e) => return json_response(StatusCode::BAD_REQUEST, json!({ "error": e }), &headers),
    };

    if out.get("dbMutated").and_then(Value::as_bool) == Some(true)
        && state.rpc.is_connected(pc_conn, pc_seen)
    {
        state.wait_for_snapshot_bump(prev_ver, 280).await;
    }
    refresh_display_snapshot(&state).await;

    let (base_snap, light_snap, snap_ver) = {
        let rt = state.runtime.read().await;
        (
            rt.base_snapshot.clone(),
            to_light_client_snapshot(&rt.snapshot),
            rt.snapshot_version,
        )
    };
    let opened_overlay = match out.get("openedOverlay").filter(|v| !v.is_null()).cloned() {
        Some(ov) => resolve_plugin_ui_assets(&state, ov, base_snap.as_ref()).await,
        None => Value::Null,
    };
    let raw_floating = out
        .get("pluginFloatingUi")
        .filter(|v| !v.is_null())
        .cloned();
    let floating_src = match raw_floating {
        Some(v) => v,
        None => state.plugins.get_floating_ui_state(false).await,
    };
    let plugin_floating_ui =
        resolve_plugin_ui_assets(&state, floating_src, base_snap.as_ref()).await;
    let host_requests = state.plugins.drain_all_host_requests().await;

    let mut resp_obj = out.as_object().cloned().unwrap_or_default();
    resp_obj.insert("ok".into(), Value::Bool(true));
    resp_obj.insert("openedOverlay".into(), opened_overlay);
    resp_obj.insert("pluginFloatingUi".into(), plugin_floating_ui);
    resp_obj.insert("hostRequests".into(), Value::Array(host_requests));
    resp_obj.insert("snapshot".into(), light_snap);
    resp_obj.insert("snapshotVersion".into(), json!(snap_ver));
    json_response(StatusCode::OK, Value::Object(resp_obj), &headers)
}

pub async fn post_plugins_floating_open(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    peer: PeerIp,
    body_bytes: bytes::Bytes,
) -> Response {
    if let Err(resp) = require_auth(&state, &headers, peer) {
        return resp;
    }
    let body = match parse_json_body(&headers, &body_bytes) {
        Ok(v) => v,
        Err(resp) => return resp,
    };
    let (snap_ci, snap_chi, base_snap) = {
        let rt = state.runtime.read().await;
        (
            rt.snapshot
                .get("charIndex")
                .and_then(Value::as_i64)
                .unwrap_or(-1) as isize,
            rt.snapshot
                .get("chatIndex")
                .and_then(Value::as_i64)
                .unwrap_or(-1) as isize,
            rt.base_snapshot.clone(),
        )
    };
    let char_index = parse_optional_isize(body.get("charIndex")).unwrap_or(snap_ci);
    let chat_index = parse_optional_isize(body.get("chatIndex")).unwrap_or(snap_chi);
    let auto_expand = body.get("autoExpand").and_then(Value::as_bool) != Some(false);

    let raw_ui = state
        .plugins
        .prepare_floating_popup_widgets(char_index, chat_index, auto_expand)
        .await;
    let ui = resolve_plugin_ui_assets(&state, raw_ui, base_snap.as_ref()).await;
    json_response(
        StatusCode::OK,
        json!({ "ok": true, "pluginFloatingUi": ui }),
        &headers,
    )
}

pub async fn post_plugins_root_drag(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    peer: PeerIp,
    body_bytes: bytes::Bytes,
) -> Response {
    if let Err(resp) = require_auth(&state, &headers, peer) {
        return resp;
    }
    let body = match parse_json_body(&headers, &body_bytes) {
        Ok(v) => v,
        Err(resp) => return resp,
    };
    let num = |k: &str| body.get(k).and_then(Value::as_f64).unwrap_or(0.0);
    let opts = RootWidgetDragOptions {
        plugin_name: body
            .get("pluginName")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        selector: body
            .get("selector")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        count_node: body
            .get("countNode")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        action_html: body
            .get("actionHtml")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        dataset: body
            .get("dataset")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default(),
        text_content: body
            .get("textContent")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        aria_label: body
            .get("ariaLabel")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        title: body
            .get("title")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        class_name: body
            .get("className")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        sibling_index: parse_optional_isize(body.get("siblingIndex")).unwrap_or(-1),
        start_x: num("startX"),
        start_y: num("startY"),
        end_x: num("endX"),
        end_y: num("endY"),
        viewport_width: num("viewportWidth"),
        viewport_height: num("viewportHeight"),
    };
    let out = match state.plugins.dispatch_root_widget_drag(opts).await {
        Ok(v) => v,
        Err(e) => return json_response(StatusCode::BAD_REQUEST, json!({ "error": e }), &headers),
    };
    let base_snap = state.runtime.read().await.base_snapshot.clone();
    let raw_ui = state.plugins.get_floating_ui_state(false).await;
    let plugin_floating_ui = resolve_plugin_ui_assets(&state, raw_ui, base_snap.as_ref()).await;
    let mut resp_obj = out.as_object().cloned().unwrap_or_default();
    resp_obj.insert("ok".into(), Value::Bool(true));
    resp_obj.insert("pluginFloatingUi".into(), plugin_floating_ui);
    json_response(StatusCode::OK, Value::Object(resp_obj), &headers)
}

pub async fn post_plugins_root_click(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    peer: PeerIp,
    body_bytes: bytes::Bytes,
) -> Response {
    if let Err(resp) = require_auth(&state, &headers, peer) {
        return resp;
    }
    let body = match parse_json_body(&headers, &body_bytes) {
        Ok(v) => v,
        Err(resp) => return resp,
    };
    let (snap_ci, snap_chi, prev_ver, pc_conn, pc_seen) = {
        let rt = state.runtime.read().await;
        (
            rt.snapshot
                .get("charIndex")
                .and_then(Value::as_i64)
                .unwrap_or(-1) as isize,
            rt.snapshot
                .get("chatIndex")
                .and_then(Value::as_i64)
                .unwrap_or(-1) as isize,
            rt.snapshot_version,
            rt.pc_connected,
            rt.pc_last_seen,
        )
    };
    let char_index = parse_optional_isize(body.get("charIndex")).unwrap_or(snap_ci);
    let chat_index = parse_optional_isize(body.get("chatIndex")).unwrap_or(snap_chi);

    let opts = RootWidgetClickOptions {
        plugin_name: body
            .get("pluginName")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        char_index,
        chat_index,
        selector: body
            .get("selector")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        count_node: body
            .get("countNode")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        action_html: body
            .get("actionHtml")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        dataset: body
            .get("dataset")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default(),
        text_content: body
            .get("textContent")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        aria_label: body
            .get("ariaLabel")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        title: body
            .get("title")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        class_name: body
            .get("className")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        sibling_index: parse_optional_isize(body.get("siblingIndex")).unwrap_or(-1),
        event_type: body
            .get("eventType")
            .and_then(Value::as_str)
            .unwrap_or("click")
            .to_string(),
        value: body.get("value").cloned(),
        checked: body.get("checked").and_then(Value::as_bool),
        x: body.get("x").and_then(Value::as_f64).unwrap_or(24.0),
        y: body.get("y").and_then(Value::as_f64).unwrap_or(24.0),
    };

    let out = match state.plugins.dispatch_root_widget_click(opts).await {
        Ok(v) => v,
        Err(e) => return json_response(StatusCode::BAD_REQUEST, json!({ "error": e }), &headers),
    };
    let db_mut = out.get("dbMutated").and_then(Value::as_bool) == Some(true);
    let surf_mut = out.get("surfaceMutated").and_then(Value::as_bool) == Some(true);
    if db_mut && state.rpc.is_connected(pc_conn, pc_seen) {
        state.wait_for_snapshot_bump(prev_ver, 260).await;
    }
    if db_mut || surf_mut {
        refresh_display_snapshot(&state).await;
    } else if state.plugins.has_edit_display_handlers().await {
        schedule_surface_refresh(&state, 60, false);
    }

    let (base_snap, light_snap, snap_ver) = {
        let rt = state.runtime.read().await;
        (
            rt.base_snapshot.clone(),
            to_light_client_snapshot(&rt.snapshot),
            rt.snapshot_version,
        )
    };
    let active_overlay = match out.get("activeOverlay").filter(|v| !v.is_null()).cloned() {
        Some(ov) => resolve_plugin_ui_assets(&state, ov, base_snap.as_ref()).await,
        None => Value::Null,
    };
    let raw_floating = state.plugins.get_floating_ui_state(false).await;
    let plugin_floating_ui =
        resolve_plugin_ui_assets(&state, raw_floating, base_snap.as_ref()).await;
    let host_requests = state.plugins.drain_all_host_requests().await;

    let mut resp_obj = out.as_object().cloned().unwrap_or_default();
    resp_obj.insert("ok".into(), Value::Bool(true));
    resp_obj.insert("activeOverlay".into(), active_overlay);
    resp_obj.insert("pluginFloatingUi".into(), plugin_floating_ui);
    resp_obj.insert("hostRequests".into(), Value::Array(host_requests));
    resp_obj.insert("snapshot".into(), light_snap);
    resp_obj.insert("snapshotVersion".into(), json!(snap_ver));
    json_response(StatusCode::OK, Value::Object(resp_obj), &headers)
}

pub async fn delete_plugin(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    peer: PeerIp,
    Path(raw_name): Path<String>,
) -> Response {
    if let Err(resp) = require_auth(&state, &headers, peer) {
        return resp;
    }
    let decoded = percent_decode_str(&raw_name)
        .decode_utf8()
        .map(|cow| cow.into_owned())
        .unwrap_or(raw_name);
    match state.plugins.remove_plugin(&decoded).await {
        Ok(plugins) => {
            refresh_display_snapshot(&state).await;
            json_response(
                StatusCode::OK,
                json!({ "ok": true, "plugins": plugins }),
                &headers,
            )
        }
        Err(e) => json_response(StatusCode::BAD_REQUEST, json!({ "error": e }), &headers),
    }
}
