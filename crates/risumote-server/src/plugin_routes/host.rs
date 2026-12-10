// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! `PluginHost` implementation backed by server state.

#[allow(unused_imports)]
use super::*;

pub(crate) struct ServerPluginHost {
    pub(crate) state: Weak<AppState>,
}

impl ServerPluginHost {
    pub(crate) fn new(state: Weak<AppState>) -> Self {
        Self { state }
    }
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

    fn run_embedding(&self, req: Value, _plugin_name: &str) -> BoxFuture<'_, Value> {
        let Some(state) = self.state.upgrade() else {
            return Box::pin(async {
                json!({ "ok": false, "error": "Server unavailable" })
            });
        };
        Box::pin(async move {
            let action = req
                .get("action")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim();
            let cfg = state.config.read().await.embedding.clone();
            if action == "status" {
                let st = state.embedding.status(&cfg);
                let mut obj = match serde_json::to_value(&st) {
                    Ok(Value::Object(m)) => m,
                    _ => Map::new(),
                };
                obj.insert("ok".to_string(), Value::Bool(true));
                return Value::Object(obj);
            }
            if action == "similarity" {
                let a: Vec<f64> = req
                    .get("a")
                    .and_then(Value::as_array)
                    .map(|arr| arr.iter().filter_map(Value::as_f64).collect())
                    .unwrap_or_default();
                let b: Vec<f64> = req
                    .get("b")
                    .and_then(Value::as_array)
                    .map(|arr| arr.iter().filter_map(Value::as_f64).collect())
                    .unwrap_or_default();
                return json!({
                    "ok": true,
                    "score": risumote_router::embedding::cosine_similarity(&a, &b),
                });
            }
            if action == "embedMany" || req.get("texts").and_then(Value::as_array).is_some() {
                let texts: Vec<String> = req
                    .get("texts")
                    .and_then(Value::as_array)
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|v| v.as_str().map(str::to_string))
                            .collect()
                    })
                    .unwrap_or_default();
                if texts.is_empty() {
                    return json!({ "ok": false, "error": "texts array is empty" });
                }
                return match state.embedding.embed_many(&cfg, &texts).await {
                    Ok(res) => json!({
                        "ok": true,
                        "provider": res.provider,
                        "model": res.model,
                        "dims": res.dims,
                        "embeddings": res.embeddings,
                    }),
                    Err(e) => json!({ "ok": false, "error": e.to_string() }),
                };
            }
            let text = req.get("text").and_then(Value::as_str).unwrap_or("");
            if text.trim().is_empty() {
                return json!({ "ok": false, "error": "text is required" });
            }
            match state.embedding.embed(&cfg, text).await {
                Ok(res) => json!({
                    "ok": true,
                    "provider": res.provider,
                    "model": res.model,
                    "dims": res.dims,
                    "cached": res.cached,
                    "embedding": res.embedding,
                }),
                Err(e) => json!({ "ok": false, "error": e.to_string() }),
            }
        })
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
