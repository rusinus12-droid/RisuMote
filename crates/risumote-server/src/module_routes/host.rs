// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! `ModuleHost` implementation backed by server state.

#[allow(unused_imports)]
use super::*;

pub struct ServerModuleHost {
    pub(crate) state: Weak<AppState>,
}

impl ServerModuleHost {
    pub fn new(state: Weak<AppState>) -> Self {
        Self { state }
    }
}

pub(crate) fn value_map_to_string_map(v_opt: Option<&Value>) -> HashMap<String, String> {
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
