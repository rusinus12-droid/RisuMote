// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! Lua host API: reload/stop controls, alerts, prompt pause, LLM and image generation.

#[allow(unused_imports)]
use super::*;

pub(crate) fn register_host_api(
    lua: &Lua,
    globals: &Table,
    entry: &TriggerLuaEntry,
    active_ctx: &Arc<Mutex<ActiveTurnCtx>>,
    host: &Arc<dyn ModuleHost>,
    allow_low_level: &Arc<AtomicBool>,
) -> mlua::Result<()> {
    // Stop / reload controls
    {
        let ctx_arc = active_ctx.clone();
        globals.set(
            "stopChat",
            lua.create_function(move |_, _: MultiValue| {
                let mut ctx = ctx_arc.lock().expect("active_ctx lock");
                ctx.stop_sending = true;
                Ok(())
            })?,
        )?;
    }
    for fn_name in ["reloadDisplay", "reloadChat"] {
        let ctx_arc = active_ctx.clone();
        globals.set(
            fn_name,
            lua.create_function(move |_, _: MultiValue| {
                let mut ctx = ctx_arc.lock().expect("active_ctx lock");
                ctx.needs_display_refresh = true;
                Ok(())
            })?,
        )?;
    }

    // Alerts (notices)
    for (fn_name, kind) in [
        ("alert", "notice"),
        ("alertNormal", "notice"),
        ("alertError", "alert_error"),
    ] {
        let host_arc = host.clone();
        let sname = entry.source_name.clone();
        globals.set(
            fn_name,
            lua.create_async_function(move |_, args: MultiValue| {
                let host_arc = host_arc.clone();
                let sname = sname.clone();
                async move {
                    let msg = pick_two_arg(args)
                        .map(|v| lua_val_to_string(&v))
                        .unwrap_or_default();
                    host_arc
                        .on_trigger_notice(TriggerNotice {
                            kind: kind.to_string(),
                            title: sname,
                            message: msg,
                        })
                        .await;
                    Ok(())
                }
            })?,
        )?;
    }

    // Interactive prompt pause/resume (`alertConfirmMain`, `alertInputMain`, `alertSelectMain`)
    {
        let ctx_arc = active_ctx.clone();
        globals.set(
            "alertConfirmMain",
            lua.create_async_function(move |_, args: MultiValue| {
                let ctx_arc = ctx_arc.clone();
                async move {
                    let msg = args
                        .into_iter()
                        .nth(1)
                        .filter(|v| !v.is_nil())
                        .map(|v| lua_val_to_string(&v))
                        .unwrap_or_else(|| "계속할까요?".to_string());
                    let mut ctx = ctx_arc.lock().expect("active_ctx lock");
                    let char_idx = ctx.char_index;
                    let chat_idx = ctx.chat_index;
                    let Some(ps) = ctx.prompt_state.as_mut().filter(|p| p.active) else {
                        return Ok(true);
                    };
                    if ps.cursor < ps.answers.len() {
                        let ans = ps.answers[ps.cursor].clone();
                        ps.cursor += 1;
                        return Ok(ans == "0");
                    }
                    ps.pause = Some(PromptPause {
                        kind: "prompt_select".to_string(),
                        message: msg,
                        options: vec!["확인".to_string(), "취소".to_string()],
                        trigger: ps.trigger_name.clone(),
                        char_index: char_idx,
                        chat_index: chat_idx,
                        answers_so_far: ps.answers.clone(),
                    });
                    Err(mlua::Error::RuntimeError(PROMPT_PAUSE_SENTINEL.into()))
                }
            })?,
        )?;
    }
    {
        let ctx_arc = active_ctx.clone();
        globals.set(
            "alertInputMain",
            lua.create_async_function(move |_, args: MultiValue| {
                let ctx_arc = ctx_arc.clone();
                async move {
                    let msg = args
                        .into_iter()
                        .nth(1)
                        .filter(|v| !v.is_nil())
                        .map(|v| lua_val_to_string(&v))
                        .unwrap_or_else(|| "값을 입력하세요".to_string());
                    let mut ctx = ctx_arc.lock().expect("active_ctx lock");
                    let char_idx = ctx.char_index;
                    let chat_idx = ctx.chat_index;
                    let Some(ps) = ctx.prompt_state.as_mut().filter(|p| p.active) else {
                        return Ok(String::new());
                    };
                    if ps.cursor < ps.answers.len() {
                        let ans = ps.answers[ps.cursor].clone();
                        ps.cursor += 1;
                        return Ok(ans);
                    }
                    ps.pause = Some(PromptPause {
                        kind: "prompt_input".to_string(),
                        message: msg,
                        options: Vec::new(),
                        trigger: ps.trigger_name.clone(),
                        char_index: char_idx,
                        chat_index: chat_idx,
                        answers_so_far: ps.answers.clone(),
                    });
                    Err(mlua::Error::RuntimeError(PROMPT_PAUSE_SENTINEL.into()))
                }
            })?,
        )?;
    }
    {
        let ctx_arc = active_ctx.clone();
        globals.set(
            "alertSelectMain",
            lua.create_async_function(move |_, args: MultiValue| {
                let ctx_arc = ctx_arc.clone();
                async move {
                    let mut it = args.into_iter();
                    let _id = it.next();
                    let opts_val = it
                        .next()
                        .map(|v| lua_value_to_json(&v, 0))
                        .unwrap_or(Value::Null);
                    let msg = it
                        .next()
                        .filter(|v| !v.is_nil())
                        .map(|v| lua_val_to_string(&v))
                        .unwrap_or_else(|| "항목을 선택하세요".to_string());
                    let mut ctx = ctx_arc.lock().expect("active_ctx lock");
                    let char_idx = ctx.char_index;
                    let chat_idx = ctx.chat_index;
                    let Some(ps) = ctx.prompt_state.as_mut().filter(|p| p.active) else {
                        return Ok("0".to_string());
                    };
                    if ps.cursor < ps.answers.len() {
                        let ans = ps.answers[ps.cursor].clone();
                        ps.cursor += 1;
                        return Ok(ans);
                    }
                    ps.pause = Some(PromptPause {
                        kind: "prompt_select".to_string(),
                        message: msg,
                        options: lua_options_val_to_array(&opts_val),
                        trigger: ps.trigger_name.clone(),
                        char_index: char_idx,
                        chat_index: chat_idx,
                        answers_so_far: ps.answers.clone(),
                    });
                    Err(mlua::Error::RuntimeError(PROMPT_PAUSE_SENTINEL.into()))
                }
            })?,
        )?;
    }

    // Low-level LLM APIs
    for (fn_name, default_mode, phase_label, suffix) in [
        ("LLMMain", "model", "메인 LLM 호출", ""),
        ("axLLMMain", "otherAx", "보조 LLM 호출", ":ax"),
    ] {
        let host_arc = host.clone();
        let ll_flag = allow_low_level.clone();
        let act_kind = if entry.source_kind == "bot" {
            "bot_module"
        } else {
            "module"
        }
        .to_string();
        let sname = entry.source_name.clone();
        globals.set(
            fn_name,
            lua.create_async_function(move |_, args: MultiValue| {
                let host_arc = host_arc.clone();
                let ll_flag = ll_flag.clone();
                let act_kind = act_kind.clone();
                let sname = sname.clone();
                async move {
                    if !ll_flag.load(Ordering::Relaxed) {
                        return Ok(
                            json!({ "success": false, "result": "Low level access is required" })
                                .to_string(),
                        );
                    }
                    let mut it = args.into_iter();
                    let _id = it.next();
                    let prompt_val = it
                        .next()
                        .map(|v| lua_value_to_json(&v, 0))
                        .unwrap_or(Value::Null);
                    let _use_mm = it.next();
                    let options_str = it
                        .next()
                        .filter(|v| !v.is_nil())
                        .map(|v| lua_val_to_string(&v))
                        .unwrap_or_default();
                    let opts: Value = if options_str.is_empty() {
                        json!({})
                    } else {
                        serde_json::from_str(&options_str).unwrap_or_else(|_| json!({}))
                    };
                    let mode = if default_mode == "otherAx" {
                        opts.get("mode")
                            .and_then(Value::as_str)
                            .filter(|s| !s.is_empty())
                            .unwrap_or("otherAx")
                            .to_string()
                    } else {
                        "model".to_string()
                    };
                    let messages = normalize_prompt_messages_from_lua(&prompt_val);
                    let act_id = host_arc
                        .begin_activity(&act_kind, &sname, phase_label)
                        .await;
                    let res = host_arc
                        .run_llm(
                            ModuleLlmRequest {
                                mode,
                                messages,
                                options: opts,
                            },
                            &format!("module:{sname}{suffix}"),
                        )
                        .await;
                    host_arc.end_activity(act_id).await;
                    Ok(json!({ "success": res.ok, "result": res.result }).to_string())
                }
            })?,
        )?;
    }

    {
        let host_arc = host.clone();
        let ll_flag = allow_low_level.clone();
        let act_kind = if entry.source_kind == "bot" {
            "bot_module"
        } else {
            "module"
        }
        .to_string();
        let sname = entry.source_name.clone();
        globals.set(
            "simpleLLMMain",
            lua.create_async_function(move |_, args: MultiValue| {
                let host_arc = host_arc.clone();
                let ll_flag = ll_flag.clone();
                let act_kind = act_kind.clone();
                let sname = sname.clone();
                async move {
                    if !ll_flag.load(Ordering::Relaxed) {
                        return Ok(
                            json!({ "success": false, "result": "Low level access is required" })
                                .to_string(),
                        );
                    }
                    let prompt_str = args
                        .into_iter()
                        .nth(1)
                        .map(|v| lua_val_to_string(&v))
                        .unwrap_or_default();
                    let act_id = host_arc
                        .begin_activity(&act_kind, &sname, "간이 LLM 호출")
                        .await;
                    let res = host_arc
                        .run_llm(
                            ModuleLlmRequest {
                                mode: "otherAx".to_string(),
                                messages: vec![json!({ "role": "user", "content": prompt_str })],
                                options: json!({}),
                            },
                            &format!("module:{sname}:simple"),
                        )
                        .await;
                    host_arc.end_activity(act_id).await;
                    Ok(json!({ "success": res.ok, "result": res.result }).to_string())
                }
            })?,
        )?;
    }

    // Image generation API
    {
        let host_arc = host.clone();
        let ctx_arc = active_ctx.clone();
        let ll_flag = allow_low_level.clone();
        let act_kind = if entry.source_kind == "bot" {
            "bot_module"
        } else {
            "module"
        }
        .to_string();
        let sname = entry.source_name.clone();
        globals.set(
            "generateImageMain",
            lua.create_async_function(move |lua, args: MultiValue| {
                let host_arc = host_arc.clone();
                let ctx_arc = ctx_arc.clone();
                let ll_flag = ll_flag.clone();
                let act_kind = act_kind.clone();
                let sname = sname.clone();
                async move {
                    if !ll_flag.load(Ordering::Relaxed) {
                        return Ok(LuaValue::Nil);
                    }
                    let mut it = args.into_iter();
                    let _id = it.next();
                    let positive = it.next().map(|v| lua_val_to_string(&v)).unwrap_or_default();
                    let negative = it.next().map(|v| lua_val_to_string(&v)).unwrap_or_default();
                    let opts = match it.next() {
                        Some(LuaValue::String(s)) => {
                            serde_json::from_str(&s.to_string_lossy()).unwrap_or_else(|_| json!({}))
                        }
                        Some(LuaValue::Table(t)) => lua_table_to_json(&t, 0),
                        _ => json!({}),
                    };
                    let char_obj = {
                        let ctx = ctx_arc.lock().expect("active_ctx lock");
                        ctx.char_obj.clone()
                    };
                    let act_id = host_arc
                        .begin_activity(&act_kind, &sname, "삽화 생성")
                        .await;
                    let res = host_arc
                        .generate_image(ModuleImageRequest {
                            positive,
                            negative,
                            options: opts,
                            char_obj,
                        })
                        .await;
                    host_arc.end_activity(act_id).await;
                    match res {
                        Ok(token) if !token.is_empty() => {
                            Ok(LuaValue::String(lua.create_string(&token)?))
                        }
                        Ok(_) => {
                            host_arc
                                .on_trigger_notice(TriggerNotice {
                                    kind: "alert_error".to_string(),
                                    title: sname,
                                    message: "이미지 생성 실패: ".to_string(),
                                })
                                .await;
                            Ok(LuaValue::String(lua.create_string("Error: ")?))
                        }
                        Err(msg) => {
                            let err_text = if msg.is_empty() {
                                "Image generation failed".to_string()
                            } else {
                                msg
                            };
                            host_arc
                                .on_trigger_notice(TriggerNotice {
                                    kind: "alert_error".to_string(),
                                    title: sname,
                                    message: format!("이미지 생성 실패: {err_text}"),
                                })
                                .await;
                            Ok(LuaValue::String(
                                lua.create_string(format!("Error: {err_text}"))?,
                            ))
                        }
                    }
                }
            })?,
        )?;
    }
    Ok(())
}
