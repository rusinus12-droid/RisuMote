// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! TTS config merge, bot context and script scope helpers.

#[allow(unused_imports)]
use super::*;

pub(crate) fn tts_val_from_config(cfg: &RelayConfig) -> Value {
    serde_json::to_value(&cfg.tts).unwrap_or(Value::Null)
}

pub(crate) fn merge_tts_patch(base_tts: &Value, patch: &Map<String, Value>) -> Value {
    let mut base_obj = normalize_tts_config(base_tts)
        .as_object()
        .cloned()
        .unwrap_or_default();
    let prev_key = base_obj
        .get("apiKey")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let prev_url = base_obj
        .get("apiUrl")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let explicit_key = patch
        .get("apiKey")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let next_url = patch
        .get("apiUrl")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let origin_changed = match (
        next_url.and_then(risumote_core::security::http_origin_tuple),
        risumote_core::security::http_origin_tuple(&prev_url),
    ) {
        (Some(n), Some(p)) => n != p,
        (Some(_), None) => !prev_url.trim().is_empty(),
        _ => false,
    };
    for (k, v) in patch {
        if k == "apiKey" {
            let s = v.as_str().unwrap_or("");
            base_obj.insert(
                "apiKey".into(),
                Value::String(if s.is_empty() {
                    if origin_changed {
                        String::new()
                    } else {
                        prev_key.clone()
                    }
                } else {
                    s.to_string()
                }),
            );
        } else {
            base_obj.insert(k.clone(), v.clone());
        }
    }
    if explicit_key.is_none() && origin_changed {
        base_obj.insert("apiKey".into(), Value::String(String::new()));
    }
    normalize_tts_config(&Value::Object(base_obj))
}

pub(crate) async fn resolve_tts_llm_profile(state: &AppState) -> Option<ModelProfile> {
    let cfg = state.config.read().await.clone();
    let tts_val = normalize_tts_config(&tts_val_from_config(&cfg));
    let llm_source = tts_val
        .get("llmSource")
        .and_then(Value::as_str)
        .unwrap_or("translator");
    if llm_source == "active" {
        return state.active_profile().await;
    }
    if llm_source == "aux" {
        return match state.aux_profile().await {
            Some(p) => Some(p),
            None => state.active_profile().await,
        };
    }
    let resolved_tr = state.resolve_translator_profile_async(&cfg).await;
    let tr = &cfg.translator;
    let is_custom_tr =
        tr.profile_id == "custom" || (tr.profile_id.is_empty() && !tr.use_active_profile);
    if is_custom_tr
        && resolved_tr.api_key.is_empty()
        && resolved_tr.provider_type != "openai_compat"
    {
        return state.active_profile().await;
    }
    if resolved_tr.provider_type == "maru"
        || !resolved_tr.base_url.is_empty()
        || !resolved_tr.model.is_empty()
    {
        let mut prof = resolved_tr;
        prof.name = "TTS Script Director (Translator)".to_string();
        prof.temperature = json!(0.15);
        prof.max_tokens = json!(2048);
        return Some(prof);
    }
    state.active_profile().await
}

pub(crate) fn extract_tts_bot_context(
    snap: &Value,
    fallback_bot_key: &str,
    fallback_bot_name: &str,
) -> Value {
    let raw_ctx = snap.get("charContext").and_then(Value::as_object);
    let bot_key = if !fallback_bot_key.is_empty() {
        build_tts_bot_key(&json!(fallback_bot_key))
    } else {
        build_tts_bot_key(snap)
    };
    let bot_name = if !fallback_bot_name.trim().is_empty() {
        fallback_bot_name.trim().to_string()
    } else {
        snap.get("charName")
            .and_then(Value::as_str)
            .or_else(|| raw_ctx.and_then(|c| c.get("name").and_then(Value::as_str)))
            .unwrap_or("")
            .trim()
            .to_string()
    };

    let lore_list = raw_ctx
        .and_then(|c| c.get("loreEntries"))
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let mut lore_snips = Vec::new();
    let mut lore_chars = 0usize;
    for raw in lore_list {
        let Ok(entry) = serde_json::from_value::<LoreEntry>(raw.clone()) else {
            continue;
        };
        if !entry.enabled || entry.mode == "folder" || is_module_lore_entry(&entry) {
            continue;
        }
        let parsed = parse_lore_decorators(&entry.content);
        let clean_body = parsed.content.trim();
        if clean_body.is_empty() {
            continue;
        }
        let title = if !entry.comment.trim().is_empty() {
            entry.comment.trim()
        } else {
            entry.key.trim()
        };
        let line = if title.is_empty() {
            clean_body.to_string()
        } else {
            format!("[{title}] {clean_body}")
        };
        let line_chars = line.chars().count();
        if lore_chars + line_chars > 3400 && !lore_snips.is_empty() {
            break;
        }
        lore_snips.push(line);
        lore_chars += line_chars;
    }

    let msgs = snap
        .get("messages")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let start = msgs.len().saturating_sub(10);
    let recent_dialogue: String = msgs[start..]
        .iter()
        .filter_map(|m| {
            let role = m.get("role").and_then(Value::as_str).unwrap_or("char");
            let who = if role == "user" {
                snap.get("personaName")
                    .and_then(Value::as_str)
                    .or_else(|| raw_ctx.and_then(|c| c.get("personaName").and_then(Value::as_str)))
                    .unwrap_or("User")
            } else if bot_name.is_empty() {
                "Character"
            } else {
                bot_name.as_str()
            };
            let collapsed: String = m
                .get("text")
                .and_then(Value::as_str)
                .unwrap_or("")
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
                .chars()
                .take(320)
                .collect();
            (!collapsed.is_empty()).then(|| format!("{who}: {collapsed}"))
        })
        .collect::<Vec<_>>()
        .join("\n")
        .chars()
        .take(2400)
        .collect();

    let clamp_ctx = |key: &str, max_c: usize| -> String {
        raw_ctx
            .and_then(|c| c.get(key))
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .chars()
            .take(max_c)
            .collect()
    };

    json!({
        "botKey": bot_key,
        "botName": bot_name,
        "desc": clamp_ctx("desc", 2500),
        "firstMessage": clamp_ctx("firstMessage", 1200),
        "note": clamp_ctx("note", 800),
        "loreSummary": lore_snips.join("\n").chars().take(3500).collect::<String>(),
        "recentDialogue": recent_dialogue,
    })
}

pub(crate) async fn active_snap_clone(state: &AppState) -> Value {
    let rt = state.runtime.read().await;
    rt.base_snapshot
        .clone()
        .unwrap_or_else(|| rt.snapshot.clone())
}

pub(crate) fn resolve_script_scope(
    body: &Value,
    active_snap: &Value,
) -> (String, String, String, String) {
    let char_name = body
        .get("charName")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .or_else(|| active_snap.get("charName").and_then(Value::as_str))
        .unwrap_or("Character")
        .to_string();
    let persona_name = body
        .get("personaName")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .or_else(|| active_snap.get("personaName").and_then(Value::as_str))
        .or_else(|| {
            active_snap
                .get("charContext")
                .and_then(|c| c.get("personaName"))
                .and_then(Value::as_str)
        })
        .unwrap_or("나")
        .to_string();
    let bot_src = body
        .get("botKey")
        .or_else(|| body.get("chatKey"))
        .unwrap_or(active_snap);
    let effective_bot_key = build_tts_bot_key(bot_src);
    let effective_chat_key = body
        .get("chatKey")
        .and_then(Value::as_str)
        .map(str::to_string)
        .unwrap_or_else(|| build_tts_chat_key(active_snap));
    (
        char_name,
        persona_name,
        effective_bot_key,
        effective_chat_key,
    )
}

pub(crate) fn audio_binary_response(
    bytes: Vec<u8>,
    mime: &str,
    req_headers: &HeaderMap,
    extra: &[(&str, &str)],
) -> Response {
    let mut out = HeaderMap::new();
    let ct = HeaderValue::from_str(mime).unwrap_or_else(|_| HeaderValue::from_static("audio/mpeg"));
    out.insert(header::CONTENT_TYPE, ct);
    out.insert(
        header::CONTENT_LENGTH,
        HeaderValue::from_str(&bytes.len().to_string()).unwrap(),
    );
    out.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    out.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    apply_cors(req_headers, &mut out);
    for (k, v) in extra {
        if let (Ok(hn), Ok(hv)) = (
            header::HeaderName::from_bytes(k.as_bytes()),
            HeaderValue::from_str(v),
        ) {
            out.insert(hn, hv);
        }
    }
    (StatusCode::OK, out, Body::from(bytes)).into_response()
}
