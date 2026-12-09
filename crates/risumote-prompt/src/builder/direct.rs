// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! Direct (PC-less) prompt message assembly.

#[allow(unused_imports)]
use super::*;

/// Assembles RisuAI Direct Chat prompt messages (`promptTemplate`, CBS, Lorebook, OOC, cache points).
pub fn build_direct_prompt_messages(input: &DirectPromptInput<'_>) -> Vec<PromptMessage> {
    let default_snap = PromptSnapshot::default();
    let s = input.snap.unwrap_or(&default_snap);
    let fallback_ctx = CharContext {
        name: if s.char_name.is_empty() {
            "Character".to_string()
        } else {
            s.char_name.clone()
        },
        ..Default::default()
    };
    let raw_ctx = s.char_context.as_ref().unwrap_or(&fallback_ctx);

    let eff_direct_id = match input.preset {
        None => "off".to_string(),
        Some(p) if is_leave_preset_id(&p.id) => "bundled:leave".to_string(),
        Some(p) if !p.id.is_empty() => format!("custom:{}", p.id),
        Some(_) if !input.config_direct_preset_id.is_empty() => {
            input.config_direct_preset_id.to_string()
        }
        Some(_) => "off".to_string(),
    };

    let manual_preset_toggle_syntax = input
        .config_preset_toggles
        .iter()
        .filter(|pt| {
            pt.enabled
                && !pt.syntax.is_empty()
                && (pt.parent_preset_id.is_empty() || pt.parent_preset_id == eff_direct_id)
        })
        .map(|pt| pt.syntax.as_str())
        .collect::<Vec<_>>()
        .join("\n");

    let mod_toggle_syntax = s
        .custom_toggle_blocks
        .iter()
        .filter(|b| !b.syntax.is_empty())
        .map(|b| b.syntax.as_str())
        .collect::<Vec<_>>()
        .join("\n");

    let preset_toggle_syntax = input
        .preset
        .map(PresetData::effective_toggle_syntax)
        .unwrap_or("");

    let combined_toggle_syntax = [
        manual_preset_toggle_syntax.as_str(),
        mod_toggle_syntax.as_str(),
        preset_toggle_syntax,
    ]
    .into_iter()
    .filter(|p| !p.is_empty())
    .collect::<Vec<_>>()
    .join("\n");

    let mut global_vars = parse_preset_default_toggles(
        &combined_toggle_syntax,
        input
            .preset
            .map(PresetData::effective_default_variables)
            .unwrap_or(""),
    );
    normalize_toggle_map_json_helper(&mut global_vars, &s.global_toggle_values);
    if let Some(remote) = input.remote_toggle_values {
        normalize_toggle_map_into(&mut global_vars, remote);
    }
    if s.use_locally_set_global_variables {
        normalize_toggle_map_json_helper(&mut global_vars, &s.local_toggle_values);
    }
    if !input.model_name.is_empty()
        && (global_vars.contains_key("toggle_model_adapter")
            || combined_toggle_syntax.contains("model_adapter="))
    {
        let cur_adapter = global_vars
            .get("toggle_model_adapter")
            .map(|x| x.trim())
            .unwrap_or("");
        if cur_adapter.is_empty() || cur_adapter == "0" || cur_adapter == "null" {
            let detected = detect_leave_model_adapter_code(input.model_name);
            if !detected.is_empty() {
                global_vars.insert("toggle_model_adapter".to_string(), detected.to_string());
            }
        }
    }

    let is_ooc_request = is_ooc_mode_active_from_vars(&global_vars);
    let is_novel_mode = !is_ooc_request
        && resolve_effective_writing_rp_mode(input.preset, input.snap, input.remote_toggle_values)
            == Some(false);

    let mut chat_vars = BTreeMap::new();
    for (k, v) in &s.chat_variables {
        if !k.is_empty() {
            chat_vars.insert(k.clone(), value_to_string(v));
        }
    }

    let filtered_history = filter_ooc_turns_from_history(input.history_messages);
    let mut chat_list: Vec<CbsChatItem> = filtered_history
        .iter()
        .map(|m| {
            let is_user = m.role == "user";
            let raw_content = m.raw.as_deref().or(m.text.as_deref()).unwrap_or("");
            let clean_content = if is_user {
                raw_content.to_string()
            } else {
                strip_reasoning_tags_from_history(raw_content)
            };
            CbsChatItem {
                role: if is_user {
                    "user".to_string()
                } else {
                    "assistant".to_string()
                },
                content: clean_content,
                memo: m.chat_id.as_ref().filter(|id| !id.is_empty()).cloned(),
            }
        })
        .collect();
    if !input.user_text.is_empty() {
        chat_list.push(CbsChatItem {
            role: "user".to_string(),
            content: input.user_text.to_string(),
            memo: if input.staged_user_chat_id.is_empty() {
                None
            } else {
                Some(input.staged_user_chat_id.to_string())
            },
        });
    }

    let last_msg_id = if chat_list.is_empty() {
        0isize
    } else {
        (chat_list.len() - 1) as isize
    };
    let char_name = if !raw_ctx.name.is_empty() {
        raw_ctx.name.clone()
    } else if !s.char_name.is_empty() {
        s.char_name.clone()
    } else {
        "Character".to_string()
    };
    let persona_name = if !raw_ctx.persona_name.is_empty() {
        raw_ctx.persona_name.clone()
    } else {
        "User".to_string()
    };

    let mut base_ctx = CbsContext {
        global_vars: global_vars.clone(),
        chat_vars,
        chat_list: chat_list.clone(),
        last_message_id: Some(last_msg_id),
        chat_index: Some(last_msg_id),
        char_name,
        char_asset_names: raw_ctx.char_asset_names.clone(),
        emotion_names: raw_ctx.emotion_names.clone(),
        module_asset_map: raw_ctx.module_asset_map.clone(),
        persona_name,
        global_note: input
            .preset
            .map(|p| p.global_note.clone())
            .unwrap_or_default(),
        main_prompt: input
            .preset
            .map(|p| p.main_prompt.clone())
            .unwrap_or_default(),
        jailbreak: input
            .preset
            .map(|p| p.jailbreak.clone())
            .unwrap_or_default(),
        ..Default::default()
    };

    let eval_field = |val: &str, ctx: &mut CbsContext| -> String {
        let step1 = eval_preset_cbs(val, ctx);
        let step2 = expand_identity_cbs(&step1, &ctx.persona_name, &ctx.char_name);
        clean_preset_prompt_text(&step2)
    };

    let mut sys_prompt_text = eval_field(&raw_ctx.system_prompt, &mut base_ctx);
    base_ctx.desc = eval_field(&raw_ctx.desc, &mut base_ctx);
    base_ctx.personality = eval_field(&raw_ctx.personality, &mut base_ctx);
    base_ctx.scenario = eval_field(&raw_ctx.scenario, &mut base_ctx);
    base_ctx.persona_prompt = eval_field(&raw_ctx.persona_prompt, &mut base_ctx);
    if is_novel_mode && !input.disable_guards {
        let p_name = base_ctx.persona_name.clone();
        sys_prompt_text = neutralize_rp_agency_clauses_for_novel_mode(&sys_prompt_text, &p_name);
        base_ctx.desc = neutralize_rp_agency_clauses_for_novel_mode(&base_ctx.desc, &p_name);
        base_ctx.personality =
            neutralize_rp_agency_clauses_for_novel_mode(&base_ctx.personality, &p_name);
        base_ctx.scenario =
            neutralize_rp_agency_clauses_for_novel_mode(&base_ctx.scenario, &p_name);
        base_ctx.persona_prompt =
            neutralize_rp_agency_clauses_for_novel_mode(&base_ctx.persona_prompt, &p_name);
    }
    base_ctx.note = eval_field(&raw_ctx.note, &mut base_ctx);
    let memory_text = eval_field(&raw_ctx.memory, &mut base_ctx);

    let original_macro_re = Regex::with_flags(r"\{\{original\}\}", "i").expect("re");
    let resolve_global_note = |fallback_text: &str, ctx: &mut CbsContext| -> String {
        let orig = if !fallback_text.is_empty() {
            fallback_text
        } else {
            ctx.global_note.as_str()
        };
        let chosen = if !raw_ctx.replace_global_note.is_empty() {
            regex_replace_all(&original_macro_re, &raw_ctx.replace_global_note, orig)
        } else {
            orig.to_string()
        };
        let step1 = eval_preset_cbs(&chosen, ctx);
        let step2 = expand_identity_cbs(&step1, &ctx.persona_name, &ctx.char_name);
        clean_preset_prompt_text(&step2)
    };

    let mut lore_buckets = if let Some(entries) = raw_ctx.lore_entries.as_deref() {
        evaluate_lorebook_entries(
            &EvaluateLorebookParams {
                lore_entries: entries,
                chat_list: &chat_list,
                lore_depth: raw_ctx.lore_depth,
                lore_token_budget: raw_ctx.lore_token_budget,
                lore_recursive: raw_ctx.lore_recursive,
                lore_full_word: raw_ctx.lore_full_word,
                fm_index: raw_ctx.fm_index.or(s.fm_index).unwrap_or(-1),
                total_chat_messages: raw_ctx
                    .total_chat_messages
                    .or(s.total_messages)
                    .unwrap_or(chat_list.len()),
                disabled_lore_uids: input.disabled_lore_uids,
                enabled_module_lore_uids: input.enabled_module_lore_uids,
                pinned_lore_uids: input.pinned_lore_uids,
            },
            &mut base_ctx,
        )
    } else {
        let mut buckets = LoreBuckets::default();
        if !raw_ctx.module_lore.is_empty() {
            let evaluated = eval_field(&raw_ctx.module_lore, &mut base_ctx);
            let dec = parse_lore_decorators(&evaluated);
            let content = if dec.content.is_empty() {
                evaluated
            } else {
                dec.content
            };
            if !content.is_empty() {
                buckets.normal.push(EvaluatedLoreItem {
                    role: "system".to_string(),
                    content,
                    ..Default::default()
                });
            }
        }
        buckets
    };
    base_ctx.pt_positions = lore_buckets.pt_positions.clone();

    if let Some(dp) = raw_ctx
        .depth_prompt
        .as_ref()
        .filter(|d| !d.prompt.is_empty())
    {
        let dp_text = eval_field(&dp.prompt, &mut base_ctx);
        if !dp_text.is_empty() {
            if dp.depth == 0 {
                lore_buckets.post_everything.push(EvaluatedLoreItem {
                    role: "system".to_string(),
                    content: dp_text,
                    ..Default::default()
                });
            } else {
                lore_buckets.depth_entries.push(EvaluatedLoreItem {
                    role: "system".to_string(),
                    content: dp_text,
                    pos: "depth".to_string(),
                    depth: dp.depth,
                    ..Default::default()
                });
            }
        }
    }

    if is_novel_mode && !input.disable_guards {
        let p_name = base_ctx.persona_name.as_str();
        let sanitize_bucket = |items: &mut Vec<EvaluatedLoreItem>| {
            for item in items.iter_mut() {
                item.content = neutralize_rp_agency_clauses_for_novel_mode(&item.content, p_name);
            }
            items.retain(|item| !item.content.trim().is_empty());
        };
        sanitize_bucket(&mut lore_buckets.normal);
        sanitize_bucket(&mut lore_buckets.before_desc);
        sanitize_bucket(&mut lore_buckets.after_desc);
        sanitize_bucket(&mut lore_buckets.personality);
        sanitize_bucket(&mut lore_buckets.scenario);
        sanitize_bucket(&mut lore_buckets.depth_entries);
        sanitize_bucket(&mut lore_buckets.post_everything);
    }

    let normal_lore_text = lore_buckets
        .normal
        .iter()
        .map(|x| x.content.as_str())
        .filter(|c| !c.is_empty())
        .collect::<Vec<_>>()
        .join("\n\n");

    let build_desc_text = |ctx: &CbsContext| -> String {
        let mut parts: Vec<String> = Vec::new();
        for x in &lore_buckets.before_desc {
            parts.push(x.content.clone());
        }
        if !sys_prompt_text.is_empty() {
            parts.push(sys_prompt_text.clone());
        }
        if !ctx.desc.is_empty() {
            parts.push(format!("[Character Description]\n{}", ctx.desc));
        }
        for x in &lore_buckets.after_desc {
            parts.push(x.content.clone());
        }
        let pers_combined = std::iter::once(ctx.personality.as_str())
            .chain(lore_buckets.personality.iter().map(|x| x.content.as_str()))
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join("\n\n");
        if !pers_combined.is_empty() {
            parts.push(format!("[Personality]\n{pers_combined}"));
        }
        let scen_combined = std::iter::once(ctx.scenario.as_str())
            .chain(lore_buckets.scenario.iter().map(|x| x.content.as_str()))
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join("\n\n");
        if !scen_combined.is_empty() {
            parts.push(format!("[Scenario]\n{scen_combined}"));
        }
        clean_preset_prompt_text(&parts.join("\n\n"))
    };

    let mut chat_stream: Vec<PromptMessage> = chat_list
        .iter()
        .map(|cm| {
            PromptMessage::new(cm.role.clone(), cm.content.clone()).with_memo(cm.memo.clone())
        })
        .collect();
    if !lore_buckets.depth_entries.is_empty() {
        for d in &lore_buckets.depth_entries {
            let role = if d.role.is_empty() {
                "system".to_string()
            } else {
                d.role.clone()
            };
            let msg_obj = PromptMessage::new(role, d.content.clone());
            if chat_stream.is_empty() {
                chat_stream.push(msg_obj);
                continue;
            }
            let len = chat_stream.len();
            let target_idx = if d.pos == "reverse_depth" {
                let dep = d.depth.max(0) as usize;
                dep.min(len - 1)
            } else {
                let dep = if d.depth <= 0 {
                    1usize
                } else {
                    d.depth as usize
                };
                len.saturating_sub(dep).min(len - 1)
            };
            chat_stream.insert(target_idx, msg_obj);
        }
    }

    let ooc_director_block = if !is_ooc_request {
        format_selected_ooc_context_block(input.selected_ooc_entries)
    } else {
        String::new()
    };
    let ooc_thread_block = if is_ooc_request {
        format_recent_ooc_thread_block(input.ooc_thread_entries, 6)
    } else {
        String::new()
    };
    let pattern_guard_block = if !is_ooc_request && !input.disable_guards {
        build_pattern_guard_from_history(input.history_messages).prompt
    } else {
        String::new()
    };
    let post_author_ooc_block = {
        let base_ooc = if !ooc_director_block.is_empty() {
            ooc_director_block
        } else {
            ooc_thread_block
        };
        match (base_ooc.is_empty(), pattern_guard_block.is_empty()) {
            (true, true) => String::new(),
            (false, true) => base_ooc,
            (true, false) => pattern_guard_block,
            (false, false) => format!("{base_ooc}\n\n{pattern_guard_block}"),
        }
    };

    let Some(preset) = input.preset.filter(|p| !p.prompt_template.is_empty()) else {
        let mut sys_parts = vec![format!(
            "You are roleplaying as {}. Stay in character and respond naturally.",
            base_ctx.char_name
        )];
        let desc_block = build_desc_text(&base_ctx);
        if !desc_block.is_empty() {
            sys_parts.push(desc_block);
        }
        if !normal_lore_text.is_empty() {
            sys_parts.push(format!("[World / Module Lorebook]\n{normal_lore_text}"));
        }
        if !raw_ctx.persona_name.is_empty() || !base_ctx.persona_prompt.is_empty() {
            sys_parts.push(format!(
                "[User Persona: {}]\n{}",
                base_ctx.persona_name, base_ctx.persona_prompt
            ));
        }
        if !memory_text.is_empty() {
            sys_parts.push(format!("[Memory]\n{memory_text}"));
        }
        if !base_ctx.note.is_empty() {
            sys_parts.push(format!("[Author's Note]\n{}", base_ctx.note));
        }
        if !post_author_ooc_block.is_empty() {
            sys_parts.push(post_author_ooc_block);
        }
        let gn = resolve_global_note("", &mut base_ctx);
        if !gn.is_empty() {
            sys_parts.push(gn);
        }
        let mut out = vec![PromptMessage::new("system", sys_parts.join("\n\n"))];
        out.extend(chat_stream);
        for pe in &lore_buckets.post_everything {
            let role = if pe.role.is_empty() {
                "system"
            } else {
                pe.role.as_str()
            };
            out.push(PromptMessage::new(role, pe.content.clone()));
        }
        return out;
    };

    let slot_macro_re = Regex::with_flags(r"\{\{slot\}\}", "i").expect("re");
    let apply_inner_format =
        |item: &PresetTemplateItem, content: String, ctx: &mut CbsContext| -> String {
            if content.is_empty() {
                return String::new();
            }
            if let Some(fmt) = item
                .inner_format
                .as_deref()
                .filter(|f| slot_macro_re.find(f).is_some())
            {
                let replaced = regex_replace_all(&slot_macro_re, fmt, &content);
                clean_preset_prompt_text(&eval_preset_cbs(&replaced, ctx))
            } else {
                content
            }
        };

    let first_chat_idx = preset
        .prompt_template
        .iter()
        .position(|it| it.kind == "chat");
    let first_lore_idx = preset
        .prompt_template
        .iter()
        .position(|it| it.kind == "lorebook");
    let has_cache_block = preset.prompt_template.iter().any(|it| it.kind == "cache");
    let split_static_lore_for_cache = has_cache_block
        && first_chat_idx.is_some()
        && first_lore_idx.is_some_and(|li| li > first_chat_idx.unwrap_or(0));

    let static_normal_items: Vec<&EvaluatedLoreItem> = if split_static_lore_for_cache {
        lore_buckets
            .normal
            .iter()
            .filter(|x| x.is_static_always_active)
            .collect()
    } else {
        Vec::new()
    };
    let dynamic_normal_items: Vec<&EvaluatedLoreItem> = if split_static_lore_for_cache {
        lore_buckets
            .normal
            .iter()
            .filter(|x| !x.is_static_always_active)
            .collect()
    } else {
        lore_buckets.normal.iter().collect()
    };
    let static_normal_lore_text = static_normal_items
        .iter()
        .map(|x| x.content.as_str())
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("\n\n");
    let dynamic_normal_lore_text = dynamic_normal_items
        .iter()
        .map(|x| x.content.as_str())
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("\n\n");
    let lore_template_item = first_lore_idx.and_then(|i| preset.prompt_template.get(i));
    let mut emitted_static_lore = false;

    let mut msgs: Vec<PromptMessage> = Vec::new();
    let mut saw_chat_block = false;
    let mut emitted_post_everything = false;
    let mut emitted_ooc_block = false;

    for item in &preset.prompt_template {
        let kind = if item.kind.is_empty() {
            "plain"
        } else {
            item.kind.as_str()
        };
        match kind {
            "plain" => {
                if item.type2.as_deref() == Some("globalNote") {
                    let gn = resolve_global_note(item.text.as_deref().unwrap_or(""), &mut base_ctx);
                    if !gn.is_empty() {
                        msgs.push(PromptMessage::new(resolve_item_role(item), gn));
                    }
                    continue;
                }
                let raw_text = match item.text.as_deref() {
                    Some(t) if !t.is_empty() => t.to_string(),
                    Some(_) if item.type2.as_deref() == Some("main") => {
                        base_ctx.main_prompt.clone()
                    }
                    None if item.type2.as_deref() == Some("main") => base_ctx.main_prompt.clone(),
                    Some(t) => t.to_string(),
                    None => String::new(),
                };
                let evaluated =
                    clean_preset_prompt_text(&eval_preset_cbs(&raw_text, &mut base_ctx));
                if !evaluated.is_empty() {
                    msgs.push(PromptMessage::new(resolve_item_role(item), evaluated));
                }
            }
            "jailbreak" => {
                let raw_text = item
                    .text
                    .as_deref()
                    .unwrap_or(base_ctx.jailbreak.as_str())
                    .to_string();
                let evaluated =
                    clean_preset_prompt_text(&eval_preset_cbs(&raw_text, &mut base_ctx));
                if !evaluated.is_empty() {
                    msgs.push(PromptMessage::new(resolve_item_role(item), evaluated));
                }
            }
            "persona" => {
                if let Some(fmt) = item
                    .inner_format
                    .as_deref()
                    .filter(|f| slot_macro_re.find(f).is_some())
                {
                    let fallback_slot = if !raw_ctx.persona_name.is_empty() {
                        format!("[User: {}]", base_ctx.persona_name)
                    } else {
                        String::new()
                    };
                    let slot_val =
                        clean_preset_prompt_text(if !base_ctx.persona_prompt.is_empty() {
                            &base_ctx.persona_prompt
                        } else {
                            &fallback_slot
                        });
                    let replaced = regex_replace_all(&slot_macro_re, fmt, &slot_val);
                    let body = clean_preset_prompt_text(&eval_preset_cbs(&replaced, &mut base_ctx));
                    if !body.is_empty() {
                        msgs.push(PromptMessage::new(resolve_item_role(item), body));
                    }
                } else if !raw_ctx.persona_name.is_empty() || !base_ctx.persona_prompt.is_empty() {
                    let raw_persona = format!(
                        "[User Persona: {}]\n{}",
                        base_ctx.persona_name, base_ctx.persona_prompt
                    );
                    let body = apply_inner_format(
                        item,
                        clean_preset_prompt_text(&raw_persona),
                        &mut base_ctx,
                    );
                    if !body.is_empty() {
                        msgs.push(PromptMessage::new(resolve_item_role(item), body));
                    }
                }
            }
            "description" => {
                let body = apply_inner_format(item, build_desc_text(&base_ctx), &mut base_ctx);
                if !body.is_empty() {
                    msgs.push(PromptMessage::new(resolve_item_role(item), body));
                }
                if split_static_lore_for_cache
                    && !static_normal_lore_text.is_empty()
                    && !emitted_static_lore
                {
                    let raw_static = clean_preset_prompt_text(&format!(
                        "[Static World Lorebook]\n{static_normal_lore_text}"
                    ));
                    let static_body = if let Some(lt) = lore_template_item {
                        apply_inner_format(lt, raw_static, &mut base_ctx)
                    } else {
                        raw_static
                    };
                    if !static_body.is_empty() {
                        let role = resolve_item_role(lore_template_item.unwrap_or(item));
                        msgs.push(PromptMessage::new(role, static_body));
                    }
                    emitted_static_lore = true;
                }
            }
            "lorebook" => {
                let lore_content = if split_static_lore_for_cache {
                    if emitted_static_lore {
                        dynamic_normal_lore_text.as_str()
                    } else {
                        normal_lore_text.as_str()
                    }
                } else {
                    normal_lore_text.as_str()
                };
                if !lore_content.is_empty() {
                    let items_in_block: Vec<&EvaluatedLoreItem> =
                        if split_static_lore_for_cache && emitted_static_lore {
                            dynamic_normal_items.clone()
                        } else {
                            lore_buckets.normal.iter().collect()
                        };
                    let mut seen_titles = BTreeSet::new();
                    let mut scene_titles = Vec::new();
                    for x in items_in_block {
                        let t = x.title.trim();
                        if x.scene_triggered && !t.is_empty() && seen_titles.insert(t.to_string()) {
                            scene_titles.push(t.to_string());
                            if scene_titles.len() >= 12 {
                                break;
                            }
                        }
                    }
                    let scene_note = if scene_titles.is_empty() {
                        String::new()
                    } else {
                        format!(
                            "\n\n[Scene-triggered this turn: {}] — called up by the current scene; surface these first as in-hand texture.",
                            scene_titles.join(" · ")
                        )
                    };
                    let raw_lore = clean_preset_prompt_text(&format!(
                        "[World / Module Lorebook]\n{lore_content}{scene_note}"
                    ));
                    let body = apply_inner_format(item, raw_lore, &mut base_ctx);
                    if !body.is_empty() {
                        msgs.push(PromptMessage::new(resolve_item_role(item), body));
                    }
                }
            }
            "memory" => {
                let mut body_parts = Vec::new();
                if let Some(t) = item.text.as_deref().filter(|s| !s.is_empty()) {
                    let ev = eval_field(t, &mut base_ctx);
                    if !ev.is_empty() {
                        body_parts.push(ev);
                    }
                }
                if !memory_text.is_empty() {
                    body_parts.push(memory_text.clone());
                }
                let body = apply_inner_format(
                    item,
                    clean_preset_prompt_text(&body_parts.join("\n\n")),
                    &mut base_ctx,
                );
                if !body.is_empty() {
                    msgs.push(PromptMessage::new(resolve_item_role(item), body));
                }
            }
            "authornote" => {
                if !base_ctx.note.is_empty() {
                    let raw_note = if item
                        .inner_format
                        .as_deref()
                        .is_some_and(|f| slot_macro_re.find(f).is_some())
                    {
                        base_ctx.note.clone()
                    } else {
                        format!("[Author's Note]\n{}", base_ctx.note)
                    };
                    let body = apply_inner_format(
                        item,
                        clean_preset_prompt_text(&raw_note),
                        &mut base_ctx,
                    );
                    if !body.is_empty() {
                        msgs.push(PromptMessage::new(resolve_item_role(item), body));
                    }
                }
                if !post_author_ooc_block.is_empty() && !emitted_ooc_block {
                    msgs.push(PromptMessage::new("system", post_author_ooc_block.clone()));
                    emitted_ooc_block = true;
                }
            }
            "chat" => {
                saw_chat_block = true;
                for cm in slice_chat_range(&chat_stream, &item.range_start, &item.range_end) {
                    if !cm.content.is_empty() || cm.role == "user" {
                        msgs.push(cm.clone());
                    }
                }
            }
            "postEverything" => {
                if !post_author_ooc_block.is_empty() && !emitted_ooc_block {
                    msgs.push(PromptMessage::new("system", post_author_ooc_block.clone()));
                    emitted_ooc_block = true;
                }
                emitted_post_everything = true;
                if let Some(text) = item.text.as_deref().filter(|t| !t.is_empty()) {
                    let evaluated = clean_preset_prompt_text(&eval_preset_cbs(text, &mut base_ctx));
                    if !evaluated.is_empty() {
                        msgs.push(PromptMessage::new(
                            map_prompt_role(item.role.as_deref(), "system"),
                            evaluated,
                        ));
                    }
                }
                for pe in &lore_buckets.post_everything {
                    let role = if pe.role.is_empty() {
                        "system"
                    } else {
                        pe.role.as_str()
                    };
                    msgs.push(PromptMessage::new(role, pe.content.clone()));
                }
            }
            "cache" => {
                if let Some(text) = item.text.as_deref().filter(|t| !t.is_empty()) {
                    let evaluated = clean_preset_prompt_text(&eval_preset_cbs(text, &mut base_ctx));
                    if !evaluated.is_empty() {
                        msgs.push(PromptMessage::new(
                            map_prompt_role(item.role.as_deref(), "system"),
                            evaluated,
                        ));
                    }
                }
                if let Some(last) = msgs.last_mut() {
                    last.cache_point = Some(true);
                }
            }
            _ => {
                if let Some(text) = item.text.as_deref().filter(|t| !t.is_empty()) {
                    let evaluated = clean_preset_prompt_text(&eval_preset_cbs(text, &mut base_ctx));
                    if !evaluated.is_empty() {
                        msgs.push(PromptMessage::new(
                            map_prompt_role(item.role.as_deref(), "system"),
                            evaluated,
                        ));
                    }
                }
            }
        }
    }

    if !saw_chat_block && !chat_stream.is_empty() {
        msgs.extend(chat_stream);
    }
    if !post_author_ooc_block.is_empty() && !emitted_ooc_block {
        msgs.push(PromptMessage::new("system", post_author_ooc_block));
    }
    if !emitted_post_everything && !lore_buckets.post_everything.is_empty() {
        for pe in &lore_buckets.post_everything {
            let role = if pe.role.is_empty() {
                "system"
            } else {
                pe.role.as_str()
            };
            msgs.push(PromptMessage::new(role, pe.content.clone()));
        }
    }
    msgs
}
