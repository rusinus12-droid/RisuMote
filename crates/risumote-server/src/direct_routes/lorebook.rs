// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! Lorebook endpoints.

#[allow(unused_imports)]
use super::*;

// ======================= Lorebook Endpoints =======================

pub async fn get_lorebook(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    peer: PeerIp,
) -> Response {
    if let Err(resp) = require_auth(&state, &headers, peer) {
        return resp;
    }
    let snap_val = { state.runtime.read().await.snapshot.clone() };
    let snap_typed = parse_prompt_snapshot(&snap_val);
    let char_key = get_lore_char_key_from_snap(Some(&snap_typed));
    let raw_entries = snap_val
        .get("charContext")
        .and_then(|c| c.get("loreEntries"))
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();

    let mut entries = Vec::with_capacity(raw_entries.len());
    for (idx, e) in raw_entries.iter().enumerate() {
        let typed: LoreEntry = serde_json::from_value(e.clone()).unwrap_or_default();
        let dec: LoreDecorators = parse_lore_decorators(&typed.content);
        let mut dec_tags = Vec::new();
        if dec.pos == "depth" {
            dec_tags.push(format!("@@depth {}", dec.depth));
        } else if dec.pos == "reverse_depth" {
            dec_tags.push(format!("@@reverse_depth {}", dec.depth));
        } else if !dec.pos.is_empty() {
            dec_tags.push(format!("@@position {}", dec.pos));
        }
        if !dec.role.is_empty() && dec.role != "system" {
            dec_tags.push(format!("@@role {}", dec.role));
        }
        let uid = if typed.uid.is_empty() {
            format!("idx:{idx}")
        } else {
            typed.uid.clone()
        };
        let is_module = is_module_lore_entry(&typed);
        let source_name = e
            .get("sourceName")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let char_len = dec.content.encode_utf16().count();
        let content_disp = if dec.content.is_empty() {
            typed.content
        } else {
            dec.content
        };
        entries.push(json!({
            "uid": uid,
            "source": if typed.source.is_empty() { "char" } else { typed.source.as_str() },
            "isModule": is_module,
            "sourceName": source_name,
            "comment": typed.comment,
            "key": typed.key,
            "secondkey": typed.secondkey,
            "alwaysActive": typed.always_active,
            "insertorder": typed.insertorder,
            "decorator": dec_tags.join(" "),
            "charLen": char_len,
            "content": content_disp,
        }));
    }

    let char_entries: Vec<Value> = entries
        .iter()
        .filter(|e| e.get("isModule").and_then(Value::as_bool) != Some(true))
        .cloned()
        .collect();
    let module_entries: Vec<Value> = entries
        .iter()
        .filter(|e| e.get("isModule").and_then(Value::as_bool) == Some(true))
        .cloned()
        .collect();

    let cfg = state.config.read().await;
    let disabled_uids = cfg
        .disabled_lore_entries
        .get(&char_key)
        .cloned()
        .unwrap_or_default();
    let enabled_module_uids = cfg
        .enabled_module_lore_entries
        .get(&char_key)
        .cloned()
        .unwrap_or_default();
    let pinned_uids = cfg
        .pinned_lore_entries
        .get(&char_key)
        .cloned()
        .unwrap_or_default();

    json_response(
        StatusCode::OK,
        json!({
            "ok": true,
            "charKey": char_key,
            "charName": snap_typed.char_name,
            "charIndex": snap_typed.char_index.unwrap_or(-1),
            "chatIndex": snap_val.get("chatIndex").and_then(Value::as_i64).unwrap_or(-1),
            "disabledUids": disabled_uids,
            "enabledModuleUids": enabled_module_uids,
            "pinnedUids": pinned_uids,
            "entries": entries,
            "charEntries": char_entries,
            "moduleEntries": module_entries,
        }),
        &headers,
    )
}

pub async fn post_lorebook_selection(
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
    let snap_val = { state.runtime.read().await.snapshot.clone() };
    let snap_typed = parse_prompt_snapshot(&snap_val);
    let char_key = body
        .get("charKey")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
        .unwrap_or_else(|| get_lore_char_key_from_snap(Some(&snap_typed)));
    if char_key.is_empty() {
        return json_response(
            StatusCode::BAD_REQUEST,
            json!({ "error": "Missing charKey" }),
            &headers,
        );
    }

    let parse_str_array = |key: &str| -> Option<Vec<String>> {
        body.get(key).and_then(Value::as_array).map(|arr| {
            let mut set = BTreeSet::new();
            let mut out = Vec::new();
            for x in arr {
                let s = x.as_str().unwrap_or("");
                if !s.is_empty() && set.insert(s.to_string()) {
                    out.push(s.to_string());
                }
            }
            out
        })
    };

    let (disabled, enabled_mod, pinned) = {
        let mut cfg = state.config.write().await;
        if let Some(next) = parse_str_array("disabledUids") {
            if next.is_empty() {
                cfg.disabled_lore_entries.remove(&char_key);
            } else {
                cfg.disabled_lore_entries.insert(char_key.clone(), next);
            }
        }
        if let Some(next_m) = parse_str_array("enabledModuleUids") {
            let enabled_set: BTreeSet<String> = next_m.iter().cloned().collect();
            if next_m.is_empty() {
                cfg.enabled_module_lore_entries.remove(&char_key);
            } else {
                cfg.enabled_module_lore_entries
                    .insert(char_key.clone(), next_m);
            }
            if let Some(pins) = cfg.pinned_lore_entries.get_mut(&char_key) {
                pins.retain(|u| !u.starts_with("module:") || enabled_set.contains(u));
                if pins.is_empty() {
                    cfg.pinned_lore_entries.remove(&char_key);
                }
            }
        }
        if let Some(next_p) = parse_str_array("pinnedUids") {
            if next_p.is_empty() {
                cfg.pinned_lore_entries.remove(&char_key);
            } else {
                cfg.pinned_lore_entries.insert(char_key.clone(), next_p);
            }
        }

        if let Some(uid) = body
            .get("uid")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        {
            let raw_entries = snap_val
                .get("charContext")
                .and_then(|c| c.get("loreEntries"))
                .and_then(Value::as_array)
                .map(Vec::as_slice)
                .unwrap_or(&[]);
            let matched_raw = raw_entries
                .iter()
                .find(|item| item.get("uid").and_then(Value::as_str) == Some(uid))
                .and_then(|v| serde_json::from_value::<LoreEntry>(v.clone()).ok());
            let target_is_module = body.get("isModule").and_then(Value::as_bool) == Some(true)
                || uid.starts_with("module:")
                || matched_raw.as_ref().is_some_and(is_module_lore_entry);

            let mut dis_set: BTreeSet<String> = cfg
                .disabled_lore_entries
                .get(&char_key)
                .cloned()
                .unwrap_or_default()
                .into_iter()
                .collect();
            let mut mod_en_set: BTreeSet<String> = cfg
                .enabled_module_lore_entries
                .get(&char_key)
                .cloned()
                .unwrap_or_default()
                .into_iter()
                .collect();
            let mut pin_set: BTreeSet<String> = cfg
                .pinned_lore_entries
                .get(&char_key)
                .cloned()
                .unwrap_or_default()
                .into_iter()
                .collect();

            if let Some(en) = body.get("enabled").and_then(Value::as_bool) {
                if target_is_module {
                    if en {
                        mod_en_set.insert(uid.to_string());
                    } else {
                        mod_en_set.remove(uid);
                        pin_set.remove(uid);
                    }
                    dis_set.remove(uid);
                    if mod_en_set.is_empty() {
                        cfg.enabled_module_lore_entries.remove(&char_key);
                    } else {
                        cfg.enabled_module_lore_entries
                            .insert(char_key.clone(), mod_en_set.iter().cloned().collect());
                    }
                    if dis_set.is_empty() {
                        cfg.disabled_lore_entries.remove(&char_key);
                    } else {
                        cfg.disabled_lore_entries
                            .insert(char_key.clone(), dis_set.iter().cloned().collect());
                    }
                    if pin_set.is_empty() {
                        cfg.pinned_lore_entries.remove(&char_key);
                    } else {
                        cfg.pinned_lore_entries
                            .insert(char_key.clone(), pin_set.iter().cloned().collect());
                    }
                } else {
                    if en {
                        dis_set.remove(uid);
                    } else {
                        dis_set.insert(uid.to_string());
                    }
                    if dis_set.is_empty() {
                        cfg.disabled_lore_entries.remove(&char_key);
                    } else {
                        cfg.disabled_lore_entries
                            .insert(char_key.clone(), dis_set.iter().cloned().collect());
                    }
                }
            }

            if let Some(pin) = body.get("pinned").and_then(Value::as_bool) {
                if pin {
                    if !target_is_module || mod_en_set.contains(uid) {
                        pin_set.insert(uid.to_string());
                    }
                } else {
                    pin_set.remove(uid);
                }
                if pin_set.is_empty() {
                    cfg.pinned_lore_entries.remove(&char_key);
                } else {
                    cfg.pinned_lore_entries
                        .insert(char_key.clone(), pin_set.into_iter().collect());
                }
            }
        }

        (
            cfg.disabled_lore_entries
                .get(&char_key)
                .cloned()
                .unwrap_or_default(),
            cfg.enabled_module_lore_entries
                .get(&char_key)
                .cloned()
                .unwrap_or_default(),
            cfg.pinned_lore_entries
                .get(&char_key)
                .cloned()
                .unwrap_or_default(),
        )
    };
    state.persist_config().await;
    json_response(
        StatusCode::OK,
        json!({
            "ok": true,
            "charKey": char_key,
            "disabledUids": disabled,
            "enabledModuleUids": enabled_mod,
            "pinnedUids": pinned,
        }),
        &headers,
    )
}
