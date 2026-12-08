// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! Axum HTTP handlers & host bridge for Phase 4 (`risumote-modules`).

use std::collections::HashMap;
use std::sync::{Arc, Weak};
use std::time::Duration;

use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::response::Response;
use risumote_media::{
    build_fallback_inlay_entry, generate_image_bytes, map_pc_db_config_to_image_gen,
    normalize_image_gen_config,
};
use risumote_modules::{
    apply_leave_preset_display_compat, assign_both_toggle_keys, BoxFuture, InteractionOptions,
    ManualTriggerOptions, ModuleHost, ModuleImageRequest, ModuleLlmRequest, ModuleLlmResponse,
    ToggleContext, TriggerNotice,
};
use serde_json::{json, Map, Value};

use crate::routes::{json_response, require_auth, to_light_client_snapshot, PeerIp};
use crate::state::{now_ms, AppState};
use crate::stores::new_uuid_v4;

pub struct ServerModuleHost {
    state: Weak<AppState>,
}

impl ServerModuleHost {
    pub fn new(state: Weak<AppState>) -> Self {
        Self { state }
    }
}

fn value_map_to_string_map(v_opt: Option<&Value>) -> HashMap<String, String> {
    let mut out = HashMap::new();
    let Some(obj) = v_opt.and_then(Value::as_object) else {
        return out;
    };
    for (k, v) in obj {
        if v.is_null() {
            continue;
        }
        let s = match v {
            Value::String(s) => s.clone(),
            Value::Bool(b) => b.to_string(),
            Value::Number(n) => n.to_string(),
            other => serde_json::to_string(other).unwrap_or_default(),
        };
        out.insert(k.clone(), s);
    }
    out
}

impl ModuleHost for ServerModuleHost {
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
            return Box::pin(async { Err("Server state dropped".to_string()) });
        };
        let method = method.to_string();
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
                    &method,
                    args,
                    Duration::from_millis(timeout_ms),
                )
                .await
        })
    }

    fn get_toggle_context(&self) -> BoxFuture<'_, ToggleContext> {
        let Some(state) = self.state.upgrade() else {
            return Box::pin(async { ToggleContext::default() });
        };
        Box::pin(async move {
            let cfg = state.config.read().await.clone();
            let cur_direct_id = if cfg.direct_preset_id.trim().is_empty() {
                "bundled:leave"
            } else {
                cfg.direct_preset_id.trim()
            };
            let preset = state
                .presets
                .read()
                .await
                .resolve_direct_preset(cur_direct_id);
            let mut syntax_parts: Vec<String> = cfg
                .preset_toggles
                .iter()
                .filter_map(|pt| {
                    let enabled = pt.get("enabled").and_then(Value::as_bool) != Some(false);
                    let syn = pt.get("syntax").and_then(Value::as_str).unwrap_or("");
                    let parent = pt
                        .get("parentPresetId")
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    if enabled && !syn.is_empty() && (parent.is_empty() || parent == cur_direct_id)
                    {
                        Some(syn.to_string())
                    } else {
                        None
                    }
                })
                .collect();
            if let Some(ref p) = preset {
                if !p.toggle_syntax.is_empty() {
                    syntax_parts.push(p.toggle_syntax.clone());
                }
            }
            let rt = state.runtime.read().await;
            let snap = &rt.snapshot;
            ToggleContext {
                preset_toggle_syntax: syntax_parts.join("\n"),
                preset_default_variables: preset
                    .as_ref()
                    .map(|p| p.default_variables.clone())
                    .unwrap_or_default(),
                global_toggle_values: value_map_to_string_map(snap.get("globalToggleValues")),
                local_toggle_values: value_map_to_string_map(snap.get("localToggleValues")),
                use_local: snap
                    .get("useLocallySetGlobalVariables")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
            }
        })
    }

    fn get_remote_toggle_values(&self) -> BoxFuture<'_, HashMap<String, String>> {
        let Some(state) = self.state.upgrade() else {
            return Box::pin(async { HashMap::new() });
        };
        Box::pin(async move {
            state
                .config
                .read()
                .await
                .remote_toggle_values
                .iter()
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect()
        })
    }

    fn run_llm(
        &self,
        req: ModuleLlmRequest,
        source_label: &str,
    ) -> BoxFuture<'_, ModuleLlmResponse> {
        let Some(state) = self.state.upgrade() else {
            return Box::pin(async {
                ModuleLlmResponse {
                    ok: false,
                    result: "LLM runner unavailable".to_string(),
                }
            });
        };
        let src = if source_label.is_empty() {
            "module".to_string()
        } else {
            source_label.to_string()
        };
        Box::pin(async move {
            let mut req_obj = req.options.as_object().cloned().unwrap_or_default();
            req_obj.insert("mode".into(), Value::String(req.mode));
            req_obj.insert("messages".into(), Value::Array(req.messages));
            req_obj
                .entry("allowPlugins".to_string())
                .or_insert(Value::Bool(false));
            let res =
                crate::plugin_routes::run_unified_backend_llm(&state, Value::Object(req_obj), &src)
                    .await;
            let ok = res.get("success").and_then(Value::as_bool) == Some(true)
                || res.get("type").and_then(Value::as_str) == Some("success");
            let text = res
                .get("result")
                .or_else(|| res.get("content"))
                .or_else(|| res.get("error"))
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            ModuleLlmResponse { ok, result: text }
        })
    }

    fn generate_image(&self, req: ModuleImageRequest) -> BoxFuture<'_, Result<String, String>> {
        let Some(state) = self.state.upgrade() else {
            return Box::pin(async {
                Err("이미지 생성 제공자가 설정되지 않았습니다.".to_string())
            });
        };
        Box::pin(async move {
            let raw_img = {
                let cfg = state.config.read().await;
                serde_json::to_value(&cfg.image_gen).unwrap_or(Value::Null)
            };
            let custom_cfg = normalize_image_gen_config(&raw_img);
            let (pc_conn, pc_seen) = {
                let rt = state.runtime.read().await;
                (rt.pc_connected, rt.pc_last_seen)
            };
            let effective_cfg = if custom_cfg.get("source").and_then(Value::as_str)
                == Some("pc_risu")
                && state.rpc.is_connected(pc_conn, pc_seen)
            {
                match state
                    .rpc
                    .invoke(
                        pc_conn,
                        pc_seen,
                        "db.getImageGenConfig",
                        vec![],
                        Duration::from_secs(10),
                    )
                    .await
                {
                    Ok(db_cfg)
                        if db_cfg
                            .get("sdProvider")
                            .and_then(Value::as_str)
                            .is_some_and(|s| !s.is_empty()) =>
                    {
                        map_pc_db_config_to_image_gen(&db_cfg, &custom_cfg)
                    }
                    _ => custom_cfg,
                }
            } else {
                custom_cfg
            };

            let img = generate_image_bytes(
                state.llm.http(),
                &req.positive,
                &req.negative,
                &req.options,
                req.char_obj.as_ref(),
                &effective_cfg,
            )
            .await?;

            let (pc_conn, pc_seen) = {
                let rt = state.runtime.read().await;
                (rt.pc_connected, rt.pc_last_seen)
            };
            let fname = if img.filename.is_empty() {
                "risumote-gen.png".to_string()
            } else {
                img.filename.clone()
            };
            let inlay_id = match state
                .plugins
                .create_inlay(&Value::String(img.data_uri.clone()), Some(&fname))
                .await
            {
                Ok(Some(id_str)) if !id_str.trim().is_empty() => {
                    if !state.rpc.is_connected(pc_conn, pc_seen) {
                        let entry =
                            build_fallback_inlay_entry(&img.data_uri, &img.mime, &fname, now_ms());
                        let mut map = state.fallback_inlays.write().await;
                        while map.len() >= 32 {
                            if let Some(k) = map.keys().next().cloned() {
                                map.remove(&k);
                            } else {
                                break;
                            }
                        }
                        map.insert(id_str.clone(), entry);
                    }
                    id_str
                }
                Ok(_) => return Err("RisuAI Inlay 저장에 실패했습니다.".to_string()),
                Err(e) => {
                    if state.rpc.is_connected(pc_conn, pc_seen) {
                        return Err(e);
                    }
                    let id_str = new_uuid_v4();
                    let entry =
                        build_fallback_inlay_entry(&img.data_uri, &img.mime, &fname, now_ms());
                    let mut map = state.fallback_inlays.write().await;
                    while map.len() >= 32 {
                        if let Some(k) = map.keys().next().cloned() {
                            map.remove(&k);
                        } else {
                            break;
                        }
                    }
                    map.insert(id_str.clone(), entry);
                    id_str
                }
            };

            Ok(format!("{{{{inlay::{inlay_id}}}}}",))
        })
    }

    fn on_trigger_notice(&self, notice: TriggerNotice) -> BoxFuture<'_, ()> {
        let Some(state) = self.state.upgrade() else {
            return Box::pin(async {});
        };
        Box::pin(async move {
            let mut rt = state.runtime.write().await;
            rt.last_trigger_event = Some(json!({
                "id": new_uuid_v4(),
                "at": now_ms(),
                "kind": notice.kind,
                "title": notice.title,
                "message": notice.message,
            }));
        })
    }

    fn begin_activity(&self, kind: &str, name: &str, phase: &str) -> BoxFuture<'_, Option<String>> {
        let Some(state) = self.state.upgrade() else {
            return Box::pin(async { None });
        };
        let k = kind.to_string();
        let n = name.to_string();
        let p = phase.to_string();
        Box::pin(async move { Some(state.activity.begin_activity(&k, "", 0, 0, &n, &p)) })
    }

    fn end_activity(&self, id: Option<String>) -> BoxFuture<'_, ()> {
        let Some(state) = self.state.upgrade() else {
            return Box::pin(async {});
        };
        Box::pin(async move {
            state.activity.end_activity(id.as_deref());
        })
    }
}

pub fn resolve_active_persona_name(base_snap: Option<&Value>, catalog: &Value) -> String {
    let from_ctx = base_snap
        .and_then(|s| s.get("charContext").and_then(|c| c.get("personaName")))
        .or_else(|| base_snap.and_then(|s| s.get("personaName")))
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("");
    let from_cat = catalog
        .get("selectedPersona")
        .and_then(Value::as_i64)
        .and_then(|sel_idx| {
            let personas = catalog.get("personas")?.as_array()?;
            let found = personas
                .iter()
                .find(|p| p.get("index").and_then(Value::as_i64) == Some(sel_idx))
                .or_else(|| {
                    if sel_idx >= 0 {
                        personas.get(sel_idx as usize)
                    } else {
                        None
                    }
                })?;
            found
                .get("name")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
        })
        .unwrap_or("");
    if !from_ctx.is_empty() && from_ctx != "User" {
        return from_ctx.to_string();
    }
    if !from_cat.is_empty() {
        return from_cat.to_string();
    }
    if !from_ctx.is_empty() {
        from_ctx.to_string()
    } else {
        "User".to_string()
    }
}

pub fn module_persona_from_snap(snap: &Value, state_snap: Option<&Value>) -> (String, String) {
    let ctx = snap
        .get("charContext")
        .or_else(|| state_snap.and_then(|s| s.get("charContext")));
    let name = ctx
        .and_then(|c| c.get("personaName"))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .unwrap_or("User")
        .to_string();
    let prompt = ctx
        .and_then(|c| c.get("personaPrompt"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    (name, prompt)
}

pub fn sync_snap_vars_from_chat_obj(snap: &mut Value, chat_obj: &Value) {
    let Some(ss) = chat_obj.get("scriptstate").and_then(Value::as_object) else {
        return;
    };
    let Some(snap_obj) = snap.as_object_mut() else {
        return;
    };
    if !snap_obj.get("chatVariables").is_some_and(Value::is_object) {
        snap_obj.insert("chatVariables".into(), Value::Object(Map::new()));
    }
    if let Some(vars) = snap_obj
        .get_mut("chatVariables")
        .and_then(Value::as_object_mut)
    {
        for (k, v) in ss {
            let clean = k.strip_prefix('$').unwrap_or(k);
            if clean.is_empty() {
                continue;
            }
            let s = match v {
                Value::Null => String::new(),
                Value::String(s) => s.clone(),
                Value::Bool(b) => b.to_string(),
                Value::Number(n) => n.to_string(),
                other => serde_json::to_string(other).unwrap_or_default(),
            };
            vars.insert(clean.to_string(), Value::String(s));
        }
    }
}

fn ensure_prepared_messages(base_snap: &Value) -> Vec<Value> {
    let raw_char_id = base_snap
        .get("charContext")
        .and_then(|c| c.get("charId"))
        .and_then(Value::as_str)
        .or_else(|| base_snap.get("charName").and_then(Value::as_str))
        .map(str::to_string)
        .unwrap_or_else(|| {
            base_snap
                .get("charIndex")
                .and_then(Value::as_i64)
                .unwrap_or(0)
                .to_string()
        });
    let char_id_part: String = raw_char_id
        .chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || ch == '_' || ch == '-' {
                ch
            } else {
                '_'
            }
        })
        .collect();
    let chat_idx = base_snap
        .get("chatIndex")
        .and_then(Value::as_i64)
        .unwrap_or(0)
        .max(0);
    let ensured_chat_uuid = base_snap
        .get("chatUuid")
        .and_then(Value::as_str)
        .or_else(|| base_snap.get("chatId").and_then(Value::as_str))
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| format!("rs-chat-{char_id_part}-{chat_idx}"));

    let Some(msgs) = base_snap.get("messages").and_then(Value::as_array) else {
        return Vec::new();
    };
    msgs.iter()
        .map(|m| {
            let Some(mut obj) = m.as_object().cloned() else {
                return m.clone();
            };
            let is_first = obj
                .get("isFirstMessage")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let idx = obj.get("index").and_then(Value::as_i64).unwrap_or(-1);
            if !is_first && idx >= 0 {
                let has_id = obj
                    .get("chatId")
                    .and_then(Value::as_str)
                    .is_some_and(|s| !s.trim().is_empty());
                if !has_id {
                    obj.insert(
                        "chatId".into(),
                        Value::String(format!("rs-msg-{ensured_chat_uuid}-{idx}")),
                    );
                }
            }
            Value::Object(obj)
        })
        .collect()
}

/// Rebuild `state.snapshot` from `state.base_snapshot` by running active Lua `editDisplay` hooks and plugin surface/display hooks.
pub async fn rebuild_displayed_snapshot(state: &Arc<AppState>, expected_seq: u64) -> bool {
    let (base_snap, catalog) = {
        let rt = state.runtime.read().await;
        let Some(base) = rt.base_snapshot.clone() else {
            return false;
        };
        if rt.base_snapshot_seq != expected_seq {
            return false;
        }
        (base, rt.catalog.clone())
    };

    let msgs_len = base_snap
        .get("messages")
        .and_then(Value::as_array)
        .map(Vec::len)
        .unwrap_or(0);
    if msgs_len == 0 {
        return false;
    }

    let prepared = ensure_prepared_messages(&base_snap);
    let mut leave_display_vars: HashMap<String, String> = HashMap::new();
    if let Some(gt) = base_snap.get("globalToggleValues").and_then(Value::as_object) {
        for (k, v) in gt {
            if !k.is_empty() {
                if let Some(s) = v.as_str() {
                    assign_both_toggle_keys(&mut leave_display_vars, k, s);
                } else if !v.is_null() {
                    assign_both_toggle_keys(&mut leave_display_vars, k, &v.to_string());
                }
            }
        }
    }
    if base_snap
        .get("useLocallySetGlobalVariables")
        .and_then(Value::as_bool)
        == Some(true)
    {
        if let Some(lt) = base_snap.get("localToggleValues").and_then(Value::as_object) {
            for (k, v) in lt {
                if !k.is_empty() {
                    if let Some(s) = v.as_str() {
                        assign_both_toggle_keys(&mut leave_display_vars, k, s);
                    } else if !v.is_null() {
                        assign_both_toggle_keys(&mut leave_display_vars, k, &v.to_string());
                    }
                }
            }
        }
    }
    {
        let cfg = state.config.read().await;
        for (k, v) in &cfg.remote_toggle_values {
            if !k.is_empty() {
                assign_both_toggle_keys(&mut leave_display_vars, k, v);
            }
        }
    }
    let has_leave_compat_tags = prepared.iter().any(|m| {
        ["html", "raw"].iter().any(|field| {
            m.get(*field)
                .and_then(Value::as_str)
                .is_some_and(|s| {
                    let low = s.to_ascii_lowercase();
                    low.contains("<thinking")
                        || low.contains("<thought")
                        || low.contains("<think")
                        || low.contains("<statusdata")
                        || low.contains("<ooc")
                })
        })
    });

    let persona_name = resolve_active_persona_name(Some(&base_snap), &catalog);
    let lua_res = state
        .modules
        .run_display_lua_for_snapshot(&base_snap, Some(&prepared), Some(&persona_name))
        .await;
    let has_edit_display = state.plugins.has_edit_display_handlers().await;
    let has_surface = state.plugins.has_active_surface_plugins().await
        || state.plugins.has_enabled_plugins().await;

    if lua_res.is_none() && !has_edit_display && !has_surface && !has_leave_compat_tags {
        return false;
    }

    let raw_uuid = base_snap
        .get("chatUuid")
        .or_else(|| base_snap.get("chatId"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let ensured_chat_uuid = if raw_uuid.is_empty() {
        let char_raw = base_snap
            .get("charContext")
            .and_then(|c| c.get("charId"))
            .or_else(|| base_snap.get("charName"))
            .or_else(|| base_snap.get("charIndex"))
            .map(|v| match v {
                Value::String(s) => s.clone(),
                Value::Number(n) => n.to_string(),
                _ => "0".to_string(),
            })
            .unwrap_or_else(|| "0".to_string());
        let char_part: String = char_raw
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                    c
                } else {
                    '_'
                }
            })
            .collect();
        let chat_idx = base_snap
            .get("chatIndex")
            .and_then(Value::as_i64)
            .unwrap_or(0)
            .max(0);
        format!("rs-chat-{char_part}-{chat_idx}")
    } else {
        raw_uuid
    };

    let mut messages_for_surface = Vec::with_capacity(prepared.len());
    for m in &prepared {
        let Some(mut obj) = m.as_object().cloned() else {
            messages_for_surface.push(m.clone());
            continue;
        };
        if let Some(idx) = obj.get("index").and_then(Value::as_i64) {
            if let Some(ref lr) = lua_res {
                if let Some(l_html) = lr.html_by_index.get(&idx) {
                    if !l_html.is_empty() {
                        obj.insert("html".into(), Value::String(l_html.clone()));
                    }
                }
            }
        }
        messages_for_surface.push(Value::Object(obj));
    }

    let surface_proj = if has_surface {
        let mut snap_for_surface = base_snap.as_object().cloned().unwrap_or_default();
        snap_for_surface.insert("chatUuid".into(), Value::String(ensured_chat_uuid.clone()));
        snap_for_surface.insert("messages".into(), Value::Array(messages_for_surface));
        Some(
            state
                .plugins
                .sync_and_project_chat_surface(&Value::Object(snap_for_surface))
                .await,
        )
    } else {
        None
    };

    let mut merged_asset_paths: HashMap<String, String> = HashMap::new();
    let lua_asset_paths: Option<HashMap<String, String>> = lua_res.as_ref().map(|lr| {
        lr.asset_paths_by_name
            .iter()
            .filter(|(k, v)| !k.is_empty() && !v.is_empty())
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect()
    });
    if let Some(ref lp) = lua_asset_paths {
        for (k, v) in lp {
            merged_asset_paths
                .entry(k.clone())
                .or_insert_with(|| v.clone());
        }
    }
    if let Some(sp_map) = surface_proj
        .as_ref()
        .and_then(|sp| sp.get("assetPathsByName"))
        .and_then(Value::as_object)
    {
        for (k, v) in sp_map {
            if let Some(s) = v.as_str().filter(|s| !s.is_empty()) {
                merged_asset_paths
                    .entry(k.clone())
                    .or_insert_with(|| s.to_string());
            }
        }
    }

    let mut rebuilt_msgs = Vec::with_capacity(prepared.len());
    for m in prepared {
        let Some(mut obj) = m.as_object().cloned() else {
            rebuilt_msgs.push(m);
            continue;
        };
        let m_cid = obj
            .get("chatId")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("")
            .to_string();
        let idx = obj.get("index").and_then(Value::as_i64).unwrap_or(-1);
        let idx_str = idx.to_string();

        let surface_body_html = if !m_cid.is_empty() {
            surface_proj
                .as_ref()
                .and_then(|sp| sp.get("bodyHtmlByChatId"))
                .and_then(|b| b.get(&m_cid))
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string()
        } else {
            String::new()
        };

        let raw_footer = surface_proj
            .as_ref()
            .and_then(|sp| {
                let by_cid = if !m_cid.is_empty() {
                    sp.get("footersByChatId")
                        .and_then(|f| f.get(&m_cid))
                        .and_then(Value::as_str)
                } else {
                    None
                };
                by_cid.or_else(|| {
                    sp.get("footersByIndex")
                        .and_then(|f| f.get(&idx_str))
                        .and_then(Value::as_str)
                })
            })
            .unwrap_or("")
            .to_string();
        let plugin_footer_html = if !raw_footer.is_empty() {
            crate::plugin_routes::resolve_plugin_html_assets(
                state,
                &raw_footer,
                &merged_asset_paths,
                lua_asset_paths.as_ref(),
                Some(&base_snap),
            )
            .await
        } else {
            String::new()
        };

        let lua_html = lua_res
            .as_ref()
            .and_then(|lr| lr.html_by_index.get(&idx))
            .cloned()
            .unwrap_or_default();
        let orig_html = obj
            .get("html")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let orig_raw = obj
            .get("raw")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let orig_cmp = if !orig_html.is_empty() {
            &orig_html
        } else {
            &orig_raw
        };
        let lua_changed = !lua_html.is_empty() && &lua_html != orig_cmp;
        let base_html = if !surface_body_html.is_empty() {
            surface_body_html.clone()
        } else if !lua_html.is_empty() {
            lua_html.clone()
        } else if !orig_html.is_empty() {
            orig_html.clone()
        } else {
            orig_raw
        };

        let mut next_html = if has_edit_display {
            state.plugins.run_edit_display(&base_html).await
        } else {
            base_html
        };
        if next_html.contains('<') {
            next_html = apply_leave_preset_display_compat(&next_html, &leave_display_vars);
        }

        let lower_check = next_html.to_ascii_lowercase();
        let has_asset_or_url = lower_check.contains("::")
            || lower_check.contains("data:image/")
            || lower_check.contains("url(")
            || lower_check.contains("<img");
        let has_any_cbs = next_html.contains("{{") && next_html.contains("}}");

        if next_html == orig_html
            && !has_any_cbs
            && !has_asset_or_url
            && surface_body_html.is_empty()
            && !lua_changed
        {
            if !plugin_footer_html.is_empty() {
                obj.insert("pluginFooterHtml".into(), Value::String(plugin_footer_html));
            }
            rebuilt_msgs.push(Value::Object(obj));
            continue;
        }

        if has_any_cbs
            || has_asset_or_url
            || !surface_body_html.is_empty()
            || next_html != orig_html
        {
            let mut next_images: Vec<String> = obj
                .get("images")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(|v| v.as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default();
            if has_any_cbs || has_asset_or_url {
                next_html = crate::plugin_routes::resolve_plugin_html_assets_with_images(
                    state,
                    &next_html,
                    &merged_asset_paths,
                    lua_asset_paths.as_ref(),
                    Some(&base_snap),
                    Some(&mut next_images),
                )
                .await;
            }
            if !next_html.is_empty() {
                obj.insert("html".into(), Value::String(next_html.clone()));
                let stripped = crate::plugin_routes::strip_html_tags_for_text(&next_html);
                if !stripped.is_empty() {
                    obj.insert("text".into(), Value::String(stripped));
                } else if !next_images.is_empty() {
                    let placeholders: Vec<String> = (0..next_images.len())
                        .map(|i| format!("[[RSIMG:{i}]]"))
                        .collect();
                    obj.insert("text".into(), Value::String(placeholders.join("\n")));
                }
            }
            if !next_images.is_empty() {
                obj.insert(
                    "images".into(),
                    Value::Array(next_images.into_iter().map(Value::String).collect()),
                );
            }
        }
        if !plugin_footer_html.is_empty() {
            obj.insert("pluginFooterHtml".into(), Value::String(plugin_footer_html));
        }
        rebuilt_msgs.push(Value::Object(obj));
    }

    let mut next_snap = base_snap;
    if let Some(obj) = next_snap.as_object_mut() {
        obj.insert("chatUuid".into(), Value::String(ensured_chat_uuid));
        obj.insert("messages".into(), Value::Array(rebuilt_msgs));
        if let Some(styles) = surface_proj
            .as_ref()
            .and_then(|sp| sp.get("styles").or_else(|| sp.get("surfaceStyles")))
            .filter(|v| {
                v.as_array().is_some_and(|a| !a.is_empty())
                    || v.as_str().is_some_and(|s| !s.is_empty())
            })
        {
            obj.insert("pluginSurfaceStyles".into(), styles.clone());
        }
    }

    let mut rt = state.runtime.write().await;
    if rt.base_snapshot_seq != expected_seq {
        return false;
    }
    rt.snapshot = next_snap;
    true
}

pub async fn refresh_display_snapshot(state: &Arc<AppState>) {
    let _running = state.surface_refresh.running.lock().await;
    rebuild_and_bump(state, true).await;
}

async fn rebuild_and_bump(state: &Arc<AppState>, always_bump: bool) {
    let (seq, before) = {
        let rt = state.runtime.read().await;
        if rt.base_snapshot.is_none() {
            return;
        }
        let before = (!always_bump).then(|| rt.snapshot.clone());
        (rt.base_snapshot_seq, before)
    };
    let _ = rebuild_displayed_snapshot(state, seq).await;
    {
        let mut rt = state.runtime.write().await;
        if before.is_some_and(|b| b == rt.snapshot) {
            return;
        }
        rt.snapshot_version += 1;
    }
    state.snapshot_notify.notify_waiters();
}

/// Rebuilds the displayed chat soon, because plugins changed something it is built from.
///
/// Plugins report every DOM or database change separately, and rebuilding syncs the chat back
/// into every plugin VM, which usually makes surface plugins touch their DOM again. So requests
/// are merged over `delay_ms` and run one at a time; a rebuild that changed nothing is not
/// announced to clients (each announcement makes them re-render the whole chat).
pub fn schedule_surface_refresh(state: &Arc<AppState>, delay_ms: u64, db_changed: bool) {
    use std::sync::atomic::Ordering;
    let sched = &state.surface_refresh;
    if db_changed {
        sched.force_bump.store(true, Ordering::SeqCst);
    }
    if sched.pending.swap(true, Ordering::SeqCst) {
        return;
    }
    let st = state.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(delay_ms)).await;
        let sched = &st.surface_refresh;
        let _running = sched.running.lock().await;
        sched.pending.store(false, Ordering::SeqCst);
        let force = sched.force_bump.swap(false, Ordering::SeqCst);
        rebuild_and_bump(&st, force).await;
    });
}

fn parse_optional_isize(v: Option<&Value>) -> Option<isize> {
    match v {
        Some(Value::Number(n)) => n.as_i64().map(|x| x as isize),
        Some(Value::String(s)) => s.trim().parse::<isize>().ok(),
        _ => None,
    }
}

async fn fetch_pc_char_and_chat(
    state: &AppState,
    char_index: isize,
    chat_index: isize,
) -> (Option<Value>, Option<Value>) {
    let (pc_conn, pc_seen) = {
        let rt = state.runtime.read().await;
        (rt.pc_connected, rt.pc_last_seen)
    };
    if !state.rpc.is_connected(pc_conn, pc_seen) {
        return (None, None);
    }
    let (char_res, chat_res) = tokio::join!(
        state.rpc.invoke(
            pc_conn,
            pc_seen,
            "db.getCharacter",
            vec![json!(char_index)],
            Duration::from_secs(15)
        ),
        state.rpc.invoke(
            pc_conn,
            pc_seen,
            "db.getChat",
            vec![json!(char_index), json!(chat_index)],
            Duration::from_secs(15)
        )
    );
    (
        char_res.ok().filter(Value::is_object),
        chat_res.ok().filter(Value::is_object),
    )
}

pub async fn post_triggers_run(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    peer: PeerIp,
    body_bytes: bytes::Bytes,
) -> Response {
    if let Err(resp) = require_auth(&state, &headers, peer) {
        return resp;
    }
    let body: Value = if body_bytes.is_empty() {
        json!({})
    } else {
        match serde_json::from_slice(&body_bytes) {
            Ok(v) => v,
            Err(e) => {
                return json_response(
                    StatusCode::BAD_REQUEST,
                    json!({ "error": e.to_string() }),
                    &headers,
                );
            }
        }
    };

    let (snap_now, base_snap_now, catalog_now, pc_conn, pc_seen, prev_snap_ver) = {
        let rt = state.runtime.read().await;
        (
            rt.snapshot.clone(),
            rt.base_snapshot.clone(),
            rt.catalog.clone(),
            rt.pc_connected,
            rt.pc_last_seen,
            rt.snapshot_version,
        )
    };

    let char_index = parse_optional_isize(body.get("charIndex"))
        .or_else(|| parse_optional_isize(snap_now.get("charIndex")))
        .unwrap_or(-1);
    let chat_index = parse_optional_isize(body.get("chatIndex"))
        .or_else(|| parse_optional_isize(snap_now.get("chatIndex")))
        .unwrap_or(-1);
    let trigger = body
        .get("trigger")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    if trigger.is_empty() {
        return json_response(
            StatusCode::BAD_REQUEST,
            json!({ "error": "Missing trigger" }),
            &headers,
        );
    }
    let prompt_answers: Vec<String> = body
        .get("promptAnswers")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .map(|v| match v {
                    Value::String(s) => s.clone(),
                    Value::Null => String::new(),
                    other => other.to_string(),
                })
                .collect()
        })
        .unwrap_or_default();

    if state.rpc.is_connected(pc_conn, pc_seen) && char_index >= 0 && chat_index >= 0 {
        let (char_obj_opt, chat_obj_opt) =
            fetch_pc_char_and_chat(&state, char_index, chat_index).await;
        let use_plugins = state.plugins.has_enabled_plugins().await;
        if use_plugins {
            state.plugins.prepare_turn(char_index, chat_index).await;
            state
                .plugins
                .set_turn_objects(char_obj_opt.clone(), chat_obj_opt.clone())
                .await;
        }
        let persona_name = resolve_active_persona_name(base_snap_now.as_ref(), &catalog_now);
        let (_, persona_prompt) = module_persona_from_snap(&snap_now, None);

        let trig_res = state
            .modules
            .run_manual_trigger(ManualTriggerOptions {
                char_index,
                chat_index,
                char_obj: char_obj_opt.clone(),
                chat_obj: chat_obj_opt,
                modules_override: None,
                trigger_name: trigger.clone(),
                prompt_answers: prompt_answers.clone(),
                persona_name,
                persona_prompt,
            })
            .await;

        if trig_res.handled {
            if let Some(pause) = trig_res.pause {
                if use_plugins {
                    state.plugins.end_turn(false).await;
                }
                let trig_ev = state.runtime.read().await.last_trigger_event.clone();
                return json_response(
                    StatusCode::OK,
                    json!({
                        "ok": true,
                        "mode": "backend_instant",
                        "handled": true,
                        "pause": pause,
                        "triggerEvent": trig_ev,
                    }),
                    &headers,
                );
            }

            if let Some(ref updated_chat) = trig_res.chat_obj {
                let (conn_now, seen_now) = {
                    let rt = state.runtime.read().await;
                    (rt.pc_connected, rt.pc_last_seen)
                };
                if let Ok(rpc_res) = state
                    .rpc
                    .invoke(
                        conn_now,
                        seen_now,
                        "db.setChat",
                        vec![json!(char_index), json!(chat_index), updated_chat.clone()],
                        Duration::from_secs(20),
                    )
                    .await
                {
                    let (cat_now, snap_for_journal) = {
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
                        chat_index,
                        &cat_now,
                        Some(&snap_for_journal),
                        trig_res.char_obj.as_ref().or(char_obj_opt.as_ref()),
                        updated_chat,
                        "manual_trigger",
                        Some(&rpc_res),
                    );
                }

                let mut rt = state.runtime.write().await;
                let s_ci = rt.snapshot.get("charIndex").and_then(Value::as_i64);
                let s_chi = rt.snapshot.get("chatIndex").and_then(Value::as_i64);
                if s_ci == Some(char_index as i64) && s_chi == Some(chat_index as i64) {
                    sync_snap_vars_from_chat_obj(&mut rt.snapshot, updated_chat);
                }
                if let Some(ref mut base) = rt.base_snapshot {
                    let b_ci = base.get("charIndex").and_then(Value::as_i64);
                    let b_chi = base.get("chatIndex").and_then(Value::as_i64);
                    if b_ci == Some(char_index as i64) && b_chi == Some(chat_index as i64) {
                        sync_snap_vars_from_chat_obj(base, updated_chat);
                        rt.base_snapshot_seq += 1;
                    }
                }
            }

            if use_plugins {
                state.plugins.end_turn(false).await;
            }
            state.modules.invalidate_display_cache().await;
            state.wait_for_snapshot_bump(prev_snap_ver, 260).await;
            refresh_display_snapshot(&state).await;
            let rt = state.runtime.read().await;
            let light_snap = if rt.snapshot.is_object() {
                Some(to_light_client_snapshot(&rt.snapshot))
            } else {
                None
            };
            return json_response(
                StatusCode::OK,
                json!({
                    "ok": true,
                    "mode": "backend_instant",
                    "handled": true,
                    "pause": Value::Null,
                    "triggerEvent": rt.last_trigger_event,
                    "snapshotVersion": rt.snapshot_version,
                    "snapshot": light_snap,
                }),
                &headers,
            );
        }
        if use_plugins {
            state.plugins.end_turn(false).await;
        }
    }

    let mut rt = state.runtime.write().await;
    rt.queue_command(
        "run_trigger",
        json!({
            "charIndex": char_index,
            "chatIndex": chat_index,
            "trigger": trigger,
            "promptAnswers": prompt_answers,
        }),
        false,
    );
    json_response(
        StatusCode::OK,
        json!({ "ok": true, "mode": "queued", "handled": false }),
        &headers,
    )
}

pub async fn post_modules_interaction(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    peer: PeerIp,
    body_bytes: bytes::Bytes,
) -> Response {
    if let Err(resp) = require_auth(&state, &headers, peer) {
        return resp;
    }
    let body: Value = if body_bytes.is_empty() {
        json!({})
    } else {
        match serde_json::from_slice(&body_bytes) {
            Ok(v) => v,
            Err(e) => {
                return json_response(
                    StatusCode::BAD_REQUEST,
                    json!({ "error": e.to_string() }),
                    &headers,
                );
            }
        }
    };

    let (snap_now, base_snap_now, catalog_now, prev_notice_id) = {
        let rt = state.runtime.read().await;
        let nid = rt
            .last_trigger_event
            .as_ref()
            .and_then(|e| e.get("id"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        (
            rt.snapshot.clone(),
            rt.base_snapshot.clone(),
            rt.catalog.clone(),
            nid,
        )
    };

    let char_index = parse_optional_isize(body.get("charIndex"))
        .or_else(|| parse_optional_isize(snap_now.get("charIndex")))
        .unwrap_or(-1);
    let chat_index = parse_optional_isize(body.get("chatIndex"))
        .or_else(|| parse_optional_isize(snap_now.get("chatIndex")))
        .unwrap_or(-1);
    let kind = if body.get("kind").and_then(Value::as_str) == Some("form") {
        "form".to_string()
    } else {
        "button".to_string()
    };
    let code = body
        .get("code")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let key = body
        .get("key")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let form_values = body
        .get("formValues")
        .filter(|v| v.is_object())
        .cloned()
        .unwrap_or_else(|| json!({}));

    let (char_obj_opt, chat_obj_opt) = if char_index >= 0 && chat_index >= 0 {
        fetch_pc_char_and_chat(&state, char_index, chat_index).await
    } else {
        (None, None)
    };
    let use_plugins = state.plugins.has_enabled_plugins().await;
    if use_plugins {
        state.plugins.prepare_turn(char_index, chat_index).await;
        state
            .plugins
            .set_turn_objects(char_obj_opt.clone(), chat_obj_opt.clone())
            .await;
    }

    let persona_name = resolve_active_persona_name(base_snap_now.as_ref(), &catalog_now);
    let (_, persona_prompt) = module_persona_from_snap(&snap_now, None);

    let res_int = state
        .modules
        .run_interaction(InteractionOptions {
            char_index,
            chat_index,
            char_obj: char_obj_opt.clone(),
            chat_obj: chat_obj_opt,
            modules_override: None,
            persona_name,
            persona_prompt,
            kind,
            code,
            key,
            form_values,
        })
        .await;
    if use_plugins {
        state.plugins.end_turn(false).await;
    }

    if let Some(ref updated_chat) = res_int.chat_obj {
        let (pc_conn, pc_seen) = {
            let rt = state.runtime.read().await;
            (rt.pc_connected, rt.pc_last_seen)
        };
        if state.rpc.is_connected(pc_conn, pc_seen) {
            if let Ok(rpc_res) = state
                .rpc
                .invoke(
                    pc_conn,
                    pc_seen,
                    "db.setChat",
                    vec![json!(char_index), json!(chat_index), updated_chat.clone()],
                    Duration::from_secs(20),
                )
                .await
            {
                let (cat_now, snap_for_journal) = {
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
                    chat_index,
                    &cat_now,
                    Some(&snap_for_journal),
                    res_int.char_obj.as_ref().or(char_obj_opt.as_ref()),
                    updated_chat,
                    "module_interaction",
                    Some(&rpc_res),
                );
            }
        }

        let mut rt = state.runtime.write().await;
        let matches_base = rt.base_snapshot.as_ref().is_some_and(|b| {
            b.get("charIndex").and_then(Value::as_i64) == Some(char_index as i64)
                && b.get("chatIndex").and_then(Value::as_i64) == Some(chat_index as i64)
        });
        if matches_base {
            let mut next_chat_vars = Map::new();
            if let Some(ss) = updated_chat.get("scriptstate").and_then(Value::as_object) {
                for (vk, vv) in ss {
                    let clean_vk = vk.strip_prefix('$').unwrap_or(vk);
                    if !clean_vk.is_empty() && !vv.is_null() {
                        let str_v = match vv {
                            Value::String(s) => s.clone(),
                            Value::Bool(b) => b.to_string(),
                            Value::Number(n) => n.to_string(),
                            other => serde_json::to_string(other).unwrap_or_default(),
                        };
                        next_chat_vars.insert(clean_vk.to_string(), Value::String(str_v));
                    }
                }
            }

            if let Some(base_obj) = rt.base_snapshot.as_mut().and_then(Value::as_object_mut) {
                base_obj.insert("chatVariables".into(), Value::Object(next_chat_vars));
                if let Some(new_msgs) = updated_chat.get("message").and_then(Value::as_array) {
                    let prev_msgs = base_obj
                        .get("messages")
                        .and_then(Value::as_array)
                        .cloned()
                        .unwrap_or_default();
                    let preserved_head: Vec<Value> = prev_msgs
                        .iter()
                        .filter(|m| {
                            m.get("isFirstMessage").and_then(Value::as_bool) == Some(true)
                                || m.get("index").and_then(Value::as_i64).unwrap_or(0) < 0
                        })
                        .cloned()
                        .collect();
                    let mut by_idx: HashMap<i64, Value> = HashMap::new();
                    for m in &prev_msgs {
                        let is_first = m
                            .get("isFirstMessage")
                            .and_then(Value::as_bool)
                            .unwrap_or(false);
                        if !is_first {
                            if let Some(idx) =
                                m.get("index").and_then(Value::as_i64).filter(|&i| i >= 0)
                            {
                                by_idx.insert(idx, m.clone());
                            }
                        }
                    }
                    let mut next_base_msgs = preserved_head;
                    for (idx, cm) in new_msgs.iter().enumerate() {
                        let idx_i64 = idx as i64;
                        let cm_role = if cm.get("role").and_then(Value::as_str) == Some("user") {
                            "user"
                        } else {
                            "char"
                        };
                        let cm_data = cm.get("data").and_then(Value::as_str).unwrap_or("");
                        let cm_chat_id = cm.get("chatId").and_then(Value::as_str).unwrap_or("");
                        if let Some(mut existing) = by_idx.get(&idx_i64).cloned() {
                            let ex_raw = existing.get("raw").and_then(Value::as_str).unwrap_or("");
                            let ex_role =
                                existing.get("role").and_then(Value::as_str).unwrap_or("");
                            if ex_raw == cm_data && ex_role == cm_role {
                                if !cm_chat_id.is_empty()
                                    && existing
                                        .get("chatId")
                                        .and_then(Value::as_str)
                                        .unwrap_or("")
                                        .is_empty()
                                {
                                    if let Some(obj) = existing.as_object_mut() {
                                        obj.insert(
                                            "chatId".into(),
                                            Value::String(cm_chat_id.into()),
                                        );
                                    }
                                }
                                next_base_msgs.push(existing);
                                continue;
                            }
                        }
                        next_base_msgs.push(json!({
                            "index": idx,
                            "role": cm_role,
                            "raw": cm_data,
                            "html": cm_data,
                            "text": cm_data,
                            "images": [],
                            "chatId": cm_chat_id,
                        }));
                    }
                    base_obj.insert("messages".into(), Value::Array(next_base_msgs));
                    base_obj.insert("totalMessages".into(), json!(new_msgs.len()));
                }
            }
            if let Some(base_clone) = rt.base_snapshot.clone() {
                rt.base_snapshot_seq += 1;
                rt.snapshot = base_clone;
            }
        }
    }

    state.modules.invalidate_display_cache().await;
    refresh_display_snapshot(&state).await;

    let rt = state.runtime.read().await;
    let new_trigger_event = rt
        .last_trigger_event
        .as_ref()
        .filter(|ev| {
            ev.get("id")
                .and_then(Value::as_str)
                .is_some_and(|id| id != prev_notice_id)
        })
        .cloned();
    let light_snap = if rt.snapshot.is_object() {
        to_light_client_snapshot(&rt.snapshot)
    } else {
        rt.snapshot.clone()
    };

    json_response(
        StatusCode::OK,
        json!({
            "ok": true,
            "handled": res_int.handled,
            "triggerEvent": new_trigger_event,
            "snapshot": light_snap,
            "snapshotVersion": rt.snapshot_version,
        }),
        &headers,
    )
}
