// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! RisuAI database RPC emulation and snapshot fallbacks.

#[allow(unused_imports)]
use super::*;

impl PluginAdapter {
    // ---- Shared DB Primitives ----
    pub(crate) fn ensure_stable_ids(
        char_obj: Option<&Value>,
        char_idx: isize,
        chat_obj: &mut Value,
        chat_idx: isize,
    ) {
        let Some(co) = chat_obj.as_object_mut() else {
            return;
        };
        let raw_owner = char_obj
            .and_then(|c| c.get("chaId"))
            .and_then(Value::as_str)
            .map(str::to_string)
            .unwrap_or_else(|| char_idx.max(0).to_string());
        let owner_clean: String = raw_owner
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                    c
                } else {
                    '_'
                }
            })
            .collect();
        if co
            .get("id")
            .and_then(Value::as_str)
            .is_none_or(|s| s.trim().is_empty())
        {
            co.insert(
                "id".into(),
                Value::String(format!("rs-chat-{owner_clean}-{}", chat_idx.max(0))),
            );
        }
        let base_id = co
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or("chat")
            .to_string();
        if let Some(msgs) = co.get_mut("message").and_then(Value::as_array_mut) {
            for (i, m) in msgs.iter_mut().enumerate() {
                if let Some(mo) = m.as_object_mut() {
                    if mo
                        .get("chatId")
                        .and_then(Value::as_str)
                        .is_none_or(|s| s.trim().is_empty())
                    {
                        mo.insert(
                            "chatId".into(),
                            Value::String(format!("rs-msg-{base_id}-{i}")),
                        );
                    }
                }
            }
        }
    }

    pub(crate) fn build_snapshot_char_fallback(snap: &Value) -> Option<Value> {
        let obj = snap.as_object()?;
        let ctx = obj.get("charContext").and_then(Value::as_object);
        let c_idx = obj
            .get("charIndex")
            .and_then(Value::as_i64)
            .unwrap_or(0)
            .max(0) as isize;
        let ch_idx = obj
            .get("chatIndex")
            .and_then(Value::as_i64)
            .unwrap_or(0)
            .max(0) as isize;
        let char_id = ctx
            .and_then(|c| c.get("charId"))
            .and_then(Value::as_str)
            .or_else(|| obj.get("charName").and_then(Value::as_str))
            .map(str::to_string)
            .unwrap_or_else(|| format!("char_{c_idx}"));
        let msgs: Vec<Value> = obj
            .get("messages")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter(|m| {
                        m.get("isFirstMessage").and_then(Value::as_bool) != Some(true)
                            && m.get("index")
                                .and_then(Value::as_i64)
                                .is_some_and(|i| i >= 0)
                    })
                    .map(|m| {
                        let role = if m.get("role").and_then(Value::as_str) == Some("user") {
                            "user"
                        } else {
                            "char"
                        };
                        let data = m
                            .get("raw")
                            .and_then(Value::as_str)
                            .or_else(|| m.get("text").and_then(Value::as_str))
                            .unwrap_or("");
                        let mut mo = Map::new();
                        mo.insert("role".into(), Value::String(role.to_string()));
                        mo.insert("data".into(), Value::String(data.to_string()));
                        if let Some(cid) = m.get("chatId").and_then(Value::as_str) {
                            if !cid.is_empty() {
                                mo.insert("chatId".into(), Value::String(cid.to_string()));
                            }
                        }
                        Value::Object(mo)
                    })
                    .collect()
            })
            .unwrap_or_default();

        let owner_clean: String = char_id
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                    c
                } else {
                    '_'
                }
            })
            .collect();
        let chat_uuid = obj
            .get("chatUuid")
            .and_then(Value::as_str)
            .or_else(|| obj.get("chatId").and_then(Value::as_str))
            .map(str::to_string)
            .unwrap_or_else(|| format!("rs-chat-{owner_clean}-{ch_idx}"));
        let mut scriptstate = Map::new();
        if let Some(vars) = obj.get("chatVariables").and_then(Value::as_object) {
            for (k, v) in vars {
                scriptstate.insert(format!("${k}"), Value::String(value_to_plain_str(v)));
            }
        }
        let mut chat_obj = json!({
            "id": chat_uuid,
            "name": obj.get("chatName").and_then(Value::as_str).map(str::to_string).unwrap_or_else(|| format!("Chat {}", ch_idx + 1)),
            "note": ctx.and_then(|c| c.get("note")).and_then(Value::as_str).unwrap_or(""),
            "message": msgs,
            "scriptstate": scriptstate,
            "fmIndex": obj.get("fmIndex").and_then(Value::as_i64).unwrap_or(-1),
        });

        let mut chats_vec = vec![Value::Null; (ch_idx as usize) + 1];
        chats_vec[ch_idx as usize] = chat_obj.clone();
        let mut char_obj = json!({
            "chaId": char_id,
            "name": ctx.and_then(|c| c.get("name")).and_then(Value::as_str).or_else(|| obj.get("charName").and_then(Value::as_str)).unwrap_or("Character"),
            "lowLevelAccess": ctx.and_then(|c| c.get("lowLevelAccess")).and_then(Value::as_bool).unwrap_or(false),
            "desc": ctx.and_then(|c| c.get("desc")).and_then(Value::as_str).unwrap_or(""),
            "personality": ctx.and_then(|c| c.get("personality")).and_then(Value::as_str).unwrap_or(""),
            "scenario": ctx.and_then(|c| c.get("scenario")).and_then(Value::as_str).unwrap_or(""),
            "systemPrompt": ctx.and_then(|c| c.get("systemPrompt")).and_then(Value::as_str).unwrap_or(""),
            "replaceGlobalNote": ctx.and_then(|c| c.get("replaceGlobalNote")).and_then(Value::as_str).unwrap_or(""),
            "chatPage": ch_idx,
            "chats": chats_vec,
        });
        Self::ensure_stable_ids(Some(&char_obj), c_idx, &mut chat_obj, ch_idx);
        if let Some(arr) = char_obj.get_mut("chats").and_then(Value::as_array_mut) {
            arr[ch_idx as usize] = chat_obj;
        }
        Some(char_obj)
    }

    pub(crate) async fn get_or_seed_fallback_char(&self, c_idx: isize) -> Option<Value> {
        let snap = self.host.get_fallback_snapshot().await;
        let Ok(mut st) = self.storage.lock() else {
            return None;
        };
        let mut cached = st.fallback_char_cache.get(&c_idx).cloned();
        if let Some(ref snap_val) = snap {
            if snap_val.get("charIndex").and_then(Value::as_i64) == Some(c_idx as i64) {
                if let Some(fresh) = Self::build_snapshot_char_fallback(snap_val) {
                    if let Some(ref mut cur) = cached {
                        let ch_idx = snap_val
                            .get("chatIndex")
                            .and_then(Value::as_i64)
                            .unwrap_or(0)
                            .max(0) as usize;
                        let fresh_chat = fresh
                            .get("chats")
                            .and_then(Value::as_array)
                            .and_then(|a| a.get(ch_idx))
                            .cloned();
                        if let Some(mut fchat) = fresh_chat {
                            let cur_snap_id = cur
                                .get("chats")
                                .and_then(Value::as_array)
                                .and_then(|a| a.get(ch_idx))
                                .and_then(|c| c.get("id"))
                                .and_then(Value::as_str)
                                .unwrap_or("");
                            let cur_len = cur
                                .get("chats")
                                .and_then(Value::as_array)
                                .and_then(|a| a.get(ch_idx))
                                .and_then(|c| c.get("message"))
                                .and_then(Value::as_array)
                                .map(|a| a.len())
                                .unwrap_or(0);
                            let fresh_id = fchat.get("id").and_then(Value::as_str).unwrap_or("");
                            let fresh_len = fchat
                                .get("message")
                                .and_then(Value::as_array)
                                .map(|a| a.len())
                                .unwrap_or(0);
                            if cur_len == 0 || cur_snap_id != fresh_id || fresh_len > cur_len {
                                if !cur.get("chats").is_some_and(Value::is_array) {
                                    if let Some(co) = cur.as_object_mut() {
                                        co.insert("chats".into(), Value::Array(Vec::new()));
                                    }
                                }
                                if let Some(chats) =
                                    cur.get_mut("chats").and_then(Value::as_array_mut)
                                {
                                    while chats.len() <= ch_idx {
                                        chats.push(Value::Null);
                                    }
                                    Self::ensure_stable_ids(
                                        None,
                                        c_idx,
                                        &mut fchat,
                                        ch_idx as isize,
                                    );
                                    chats[ch_idx] = fchat;
                                }
                            }
                        }
                    } else {
                        st.fallback_char_cache.insert(c_idx, fresh.clone());
                        cached = Some(fresh);
                    }
                }
            }
        }
        cached
    }

    pub(crate) async fn db_get_current_indices(&self) -> (isize, isize) {
        {
            let reg = self.registry.read().await;
            if reg.turn_cache.active && reg.turn_cache.char_index >= 0 {
                return (reg.turn_cache.char_index, reg.turn_cache.chat_index.max(0));
            }
        }
        if let Some(loc) = self.host.get_fallback_location().await {
            return loc;
        }
        {
            let reg = self.registry.read().await;
            if reg.last_active_location.0 >= 0 {
                return (
                    reg.last_active_location.0,
                    reg.last_active_location.1.max(0),
                );
            }
        }
        if self.host.is_rpc_connected().await {
            if let Ok(idx) = self
                .host
                .rpc_invoke("db.getCurrentIndices", vec![], 10_000)
                .await
            {
                if let Some(obj) = idx.as_object() {
                    let ci = obj
                        .get("viewCharIndex")
                        .and_then(Value::as_i64)
                        .filter(|&v| v >= 0)
                        .or_else(|| obj.get("charIndex").and_then(Value::as_i64))
                        .unwrap_or(0);
                    let chi = obj
                        .get("viewChatIndex")
                        .and_then(Value::as_i64)
                        .filter(|&v| v >= 0)
                        .or_else(|| obj.get("chatIndex").and_then(Value::as_i64))
                        .unwrap_or(0)
                        .max(0);
                    return (ci as isize, chi as isize);
                }
            }
        }
        (0, 0)
    }

    pub(crate) async fn db_get_character_from_index(&self, c_idx: isize) -> Option<Value> {
        if c_idx < 0 {
            return None;
        }
        {
            let reg = self.registry.read().await;
            if reg.turn_cache.active && reg.turn_cache.char_index == c_idx {
                if let Some(mut copy) = reg.turn_cache.char_obj.clone() {
                    if let Some(ref chat_obj) = reg.turn_cache.chat_obj {
                        let chi = reg.turn_cache.chat_index.max(0) as usize;
                        if let Some(chats) = copy.get_mut("chats").and_then(Value::as_array_mut) {
                            while chats.len() <= chi {
                                chats.push(Value::Null);
                            }
                            chats[chi] = chat_obj.clone();
                        }
                    }
                    let cha_id = copy
                        .get("chaId")
                        .and_then(Value::as_str)
                        .map(str::to_string);
                    let ref_char = cha_id.map(|id| json!({ "chaId": id }));
                    if let Some(chats) = copy.get_mut("chats").and_then(Value::as_array_mut) {
                        for (ci, ch) in chats.iter_mut().enumerate() {
                            Self::ensure_stable_ids(ref_char.as_ref(), c_idx, ch, ci as isize);
                        }
                    }
                    return Some(copy);
                }
            }
        }
        if self.host.is_rpc_connected().await {
            if let Ok(mut ch) = self
                .cached_rpc_read(
                    &format!("dbChar:{c_idx}"),
                    "db.getCharacter",
                    vec![json!(c_idx)],
                    15_000,
                )
                .await
            {
                if ch.is_object() {
                    let cha_id = ch.get("chaId").and_then(Value::as_str).map(str::to_string);
                    let ref_char = cha_id.map(|id| json!({ "chaId": id }));
                    if let Some(chats) = ch.get_mut("chats").and_then(Value::as_array_mut) {
                        for (ci, c) in chats.iter_mut().enumerate() {
                            Self::ensure_stable_ids(ref_char.as_ref(), c_idx, c, ci as isize);
                        }
                    }
                    if let Ok(mut st) = self.storage.lock() {
                        st.fallback_char_cache.insert(c_idx, ch.clone());
                    }
                    return Some(ch);
                }
            }
        }
        self.get_or_seed_fallback_char(c_idx).await
    }

    pub(crate) async fn db_set_character_to_index(
        &self,
        c_idx: isize,
        mut char_obj: Value,
    ) -> bool {
        if c_idx < 0 || !char_obj.is_object() {
            return false;
        }
        if let Ok(mut st) = self.storage.lock() {
            st.invalidate_read_cache("db:");
            st.invalidate_read_cache(&format!("dbChar:{c_idx}"));
            st.invalidate_read_cache(&format!("dbChat:{c_idx}:"));
        }
        let cha_id = char_obj
            .get("chaId")
            .and_then(Value::as_str)
            .map(str::to_string);
        let ref_char = cha_id.map(|id| json!({ "chaId": id }));
        if let Some(chats) = char_obj.get_mut("chats").and_then(Value::as_array_mut) {
            for (ci, c) in chats.iter_mut().enumerate() {
                Self::ensure_stable_ids(ref_char.as_ref(), c_idx, c, ci as isize);
            }
        }
        {
            let mut reg = self.registry.write().await;
            if reg.turn_cache.active && reg.turn_cache.char_index == c_idx {
                let chi = reg.turn_cache.chat_index.max(0) as usize;
                reg.turn_cache.char_obj = Some(char_obj.clone());
                if let Some(ch) = char_obj
                    .get("chats")
                    .and_then(Value::as_array)
                    .and_then(|a| a.get(chi))
                {
                    reg.turn_cache.chat_obj = Some(ch.clone());
                }
            }
        }
        if let Ok(mut st) = self.storage.lock() {
            st.fallback_char_cache.insert(c_idx, char_obj.clone());
        }
        if let Ok(mut tr) = self.tracker.lock() {
            tr.mark_actions(|act| act.db_mutated = true);
        }
        if self.host.is_rpc_connected().await {
            let _ = self
                .host
                .rpc_invoke(
                    "db.setCharacter",
                    vec![json!(c_idx), char_obj.clone()],
                    15_000,
                )
                .await;
        }
        self.host
            .on_db_mutated(c_idx, None, Some(char_obj), None)
            .await;
        true
    }

    pub(crate) async fn db_get_chat_from_index(
        &self,
        c_idx: isize,
        ch_idx: isize,
    ) -> Option<Value> {
        if c_idx < 0 || ch_idx < 0 {
            return None;
        }
        {
            let reg = self.registry.read().await;
            if reg.turn_cache.active
                && reg.turn_cache.char_index == c_idx
                && reg.turn_cache.chat_index == ch_idx
            {
                if let Some(mut chat) = reg.turn_cache.chat_obj.clone() {
                    Self::ensure_stable_ids(
                        reg.turn_cache.char_obj.as_ref(),
                        c_idx,
                        &mut chat,
                        ch_idx,
                    );
                    return Some(chat);
                }
            }
        }
        if self.host.is_rpc_connected().await {
            if let Ok(mut chat) = self
                .cached_rpc_read(
                    &format!("dbChat:{c_idx}:{ch_idx}"),
                    "db.getChat",
                    vec![json!(c_idx), json!(ch_idx)],
                    15_000,
                )
                .await
            {
                if chat.is_object() {
                    Self::ensure_stable_ids(None, c_idx, &mut chat, ch_idx);
                    return Some(chat);
                }
            }
        }
        let fb = self.get_or_seed_fallback_char(c_idx).await?;
        let mut chat = fb
            .get("chats")
            .and_then(Value::as_array)
            .and_then(|a| a.get(ch_idx as usize))
            .cloned()?;
        Self::ensure_stable_ids(Some(&fb), c_idx, &mut chat, ch_idx);
        Some(chat)
    }

    pub(crate) async fn db_set_chat_to_index(
        &self,
        c_idx: isize,
        ch_idx: isize,
        mut chat_obj: Value,
    ) -> bool {
        if c_idx < 0 || ch_idx < 0 || !chat_obj.is_object() {
            return false;
        }
        if let Ok(mut st) = self.storage.lock() {
            st.invalidate_read_cache("db:");
            st.delete_read_cache_key(&format!("dbChar:{c_idx}"));
            st.delete_read_cache_key(&format!("dbChat:{c_idx}:{ch_idx}"));
        }
        let cached_char = {
            let st_char = self
                .storage
                .lock()
                .ok()
                .and_then(|st| st.fallback_char_cache.get(&c_idx).cloned());
            let reg = self.registry.read().await;
            st_char.or_else(|| reg.turn_cache.char_obj.clone())
        };
        Self::ensure_stable_ids(cached_char.as_ref(), c_idx, &mut chat_obj, ch_idx);
        {
            let mut reg = self.registry.write().await;
            if reg.turn_cache.active
                && reg.turn_cache.char_index == c_idx
                && reg.turn_cache.chat_index == ch_idx
            {
                reg.turn_cache.chat_obj = Some(chat_obj.clone());
                if let Some(ref mut ch) = reg.turn_cache.char_obj {
                    if let Some(chats) = ch.get_mut("chats").and_then(Value::as_array_mut) {
                        while chats.len() <= ch_idx as usize {
                            chats.push(Value::Null);
                        }
                        chats[ch_idx as usize] = chat_obj.clone();
                    }
                }
            }
        }
        let mut fb = self.get_or_seed_fallback_char(c_idx).await.unwrap_or_else(
            || json!({ "chaId": format!("char_{c_idx}"), "name": "Character", "chats": [] }),
        );
        if !fb.get("chats").is_some_and(Value::is_array) {
            if let Some(fo) = fb.as_object_mut() {
                fo.insert("chats".into(), Value::Array(Vec::new()));
            }
        }
        if let Some(chats) = fb.get_mut("chats").and_then(Value::as_array_mut) {
            while chats.len() <= ch_idx as usize {
                chats.push(Value::Null);
            }
            chats[ch_idx as usize] = chat_obj.clone();
        }
        if let Ok(mut st) = self.storage.lock() {
            st.fallback_char_cache.insert(c_idx, fb);
        }
        if let Ok(mut tr) = self.tracker.lock() {
            tr.mark_actions(|act| act.db_mutated = true);
        }
        if self.host.is_rpc_connected().await {
            let _ = self
                .host
                .rpc_invoke(
                    "db.setChat",
                    vec![json!(c_idx), json!(ch_idx), chat_obj.clone()],
                    15_000,
                )
                .await;
        }
        self.host
            .on_db_mutated(c_idx, Some(ch_idx), None, Some(chat_obj))
            .await;
        true
    }

    pub(crate) async fn db_get_database(&self, keys: Value) -> Value {
        let want = if keys.is_null() {
            Value::String("all".to_string())
        } else {
            keys
        };
        let includes_plugins = want.as_str() == Some("all")
            || want
                .as_array()
                .is_some_and(|a| a.iter().any(|x| x.as_str() == Some("plugins")));
        let includes_heavy = want.as_str() == Some("all")
            || want.as_array().is_some_and(|a| {
                a.iter()
                    .any(|x| matches!(x.as_str(), Some("plugins" | "characters" | "modules")))
            });

        let mut out = if self.host.is_rpc_connected().await {
            let db_key = match want.as_array() {
                Some(arr) => {
                    let mut parts: Vec<String> = arr.iter().map(value_to_plain_str).collect();
                    parts.sort();
                    format!("db:{}", parts.join(","))
                }
                None => format!("db:{}", value_to_plain_str(&want)),
            };
            match self
                .cached_rpc_read(
                    &db_key,
                    "db.getDatabase",
                    vec![want],
                    if includes_heavy { 60_000 } else { 15_000 },
                )
                .await
            {
                Ok(val) if val.is_object() => val,
                Ok(other) => {
                    tracing::warn!(
                        db_key = %db_key,
                        value_type = %if other.is_null() { "null" } else { "non-object" },
                        "db.getDatabase RPC returned non-object"
                    );
                    json!({})
                }
                Err(err) => {
                    tracing::warn!(db_key = %db_key, error = %err, "db.getDatabase RPC failed");
                    json!({})
                }
            }
        } else {
            let snap = self.host.get_fallback_snapshot().await;
            let c_idx = snap
                .as_ref()
                .and_then(|s| s.get("charIndex"))
                .and_then(Value::as_i64)
                .unwrap_or(0) as isize;
            let fb_char = self.get_or_seed_fallback_char(c_idx).await;
            let persona_name = snap
                .as_ref()
                .and_then(|s| s.get("charContext"))
                .and_then(|c| c.get("personaName"))
                .and_then(Value::as_str)
                .unwrap_or("User");
            let persona_prompt = snap
                .as_ref()
                .and_then(|s| s.get("charContext"))
                .and_then(|c| c.get("personaPrompt"))
                .and_then(Value::as_str)
                .unwrap_or("");
            json!({
                "characters": fb_char.into_iter().collect::<Vec<_>>(),
                "personas": [{ "name": persona_name, "personaPrompt": persona_prompt }],
                "selectedPersona": 0,
                "enabledModules": [],
                "modules": [],
                "plugins": [],
            })
        };

        if !out.is_object() {
            out = json!({});
        }
        let cfg_map = if includes_plugins {
            self.host.get_backend_plugins_config().await
        } else {
            Map::new()
        };
        {
            let reg = self.registry.read().await;
            if reg.turn_cache.active && reg.turn_cache.char_index >= 0 {
                if let Some(ref c_obj) = reg.turn_cache.char_obj {
                    let ci = reg.turn_cache.char_index as usize;
                    if let Some(chars) = out.get_mut("characters").and_then(Value::as_array_mut) {
                        if ci < chars.len() {
                            let mut clone_c = c_obj.clone();
                            if let Some(ref ch_obj) = reg.turn_cache.chat_obj {
                                let chi = reg.turn_cache.chat_index.max(0) as usize;
                                if let Some(chats) =
                                    clone_c.get_mut("chats").and_then(Value::as_array_mut)
                                {
                                    while chats.len() <= chi {
                                        chats.push(Value::Null);
                                    }
                                    chats[chi] = ch_obj.clone();
                                }
                            }
                            chars[ci] = clone_c;
                        }
                    }
                }
            }
            if includes_plugins {
                let mut merged = out
                    .get("plugins")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                for entry in Self::all_known_entries_from_reg(&reg) {
                    if !merged
                        .iter()
                        .any(|p| p.get("name").and_then(Value::as_str) == Some(&entry.name))
                    {
                        merged.push(json!({
                            "name": entry.name,
                            "displayName": entry.display_name,
                            "version": "3.0",
                            "versionOfPlugin": entry.version,
                            "script": &*entry.script,
                            "enabled": Self::is_entry_enabled(&reg, &entry, &cfg_map),
                            "allowedIPC": entry.header.allowed_ipc,
                            "realArg": Self::merge_plugin_args(&entry, &cfg_map),
                        }));
                    }
                }
                if let Some(obj) = out.as_object_mut() {
                    obj.insert("plugins".into(), Value::Array(merged));
                }
            }
        }
        out
    }

    pub(crate) async fn db_set_database(&self, method: &str, patch: Value) -> bool {
        if let Ok(mut st) = self.storage.lock() {
            st.invalidate_read_cache("db");
        }
        {
            let mut reg = self.registry.write().await;
            if reg.turn_cache.active {
                let ci = reg.turn_cache.char_index.max(0) as usize;
                let chi = reg.turn_cache.chat_index.max(0) as usize;
                if let Some(c) = patch
                    .get("characters")
                    .and_then(Value::as_array)
                    .and_then(|a| a.get(ci))
                {
                    if c.is_object() {
                        reg.turn_cache.char_obj = Some(c.clone());
                        if let Some(ch) = c
                            .get("chats")
                            .and_then(Value::as_array)
                            .and_then(|a| a.get(chi))
                        {
                            reg.turn_cache.chat_obj = Some(ch.clone());
                        }
                    }
                }
            }
        }
        if self.host.is_rpc_connected().await {
            let timeout = if patch.get("plugins").is_some_and(Value::is_array) {
                60_000
            } else {
                15_000
            };
            let _ = self.host.rpc_invoke(method, vec![patch], timeout).await;
        }
        true
    }

    pub(crate) async fn parse_risu_chat_for_plugin(&self, src: &str, opts: Value) -> String {
        let (ci, chi) = self.db_get_current_indices().await;
        let (char_obj, chat_obj_opt) = tokio::join!(
            self.db_get_character_from_index(ci),
            self.db_get_chat_from_index(ci, chi),
        );
        let mut chat_vars = Map::new();
        if let Some(ss) = chat_obj_opt
            .as_ref()
            .and_then(|c| c.get("scriptstate"))
            .and_then(Value::as_object)
        {
            for (k, v) in ss {
                if !k.is_empty() {
                    let clean = k.strip_prefix('$').unwrap_or(k);
                    chat_vars.insert(clean.to_string(), Value::String(value_to_plain_str(v)));
                }
            }
        }
        let msg_arr_len = chat_obj_opt
            .as_ref()
            .and_then(|c| c.get("message"))
            .and_then(Value::as_array)
            .map(|a| a.len())
            .unwrap_or(0);
        let fallback_idx = msg_arr_len.saturating_sub(1);
        let chat_index = opts
            .get("messageIndex")
            .and_then(Value::as_i64)
            .filter(|&n| n >= 0)
            .map(|n| n as usize)
            .unwrap_or(fallback_idx);
        let snap = self.host.get_fallback_snapshot().await;
        let persona_name = snap
            .as_ref()
            .and_then(|s| s.get("charContext"))
            .and_then(|c| c.get("personaName"))
            .and_then(Value::as_str)
            .unwrap_or("User")
            .to_string();
        let char_name = char_obj
            .as_ref()
            .and_then(|c| c.get("name"))
            .and_then(Value::as_str)
            .unwrap_or("Character")
            .to_string();

        let before_vars = chat_vars.clone();
        let ctx = json!({
            "charName": char_name,
            "personaName": persona_name,
            "chatVars": chat_vars,
            "chatIndex": chat_index,
            "lastMessageId": fallback_idx,
        });
        let (rendered, after_vars) = self.host.eval_cbs_with_vars(src, ctx);
        let run_var = opts
            .get("runVar")
            .and_then(value_to_lenient_bool)
            .unwrap_or(false);
        if run_var && !after_vars.is_empty() && after_vars != before_vars {
            if let Some(mut chat_obj) = chat_obj_opt {
                let mut mutated = false;
                if let Some(chat_map) = chat_obj.as_object_mut() {
                    if !chat_map.get("scriptstate").is_some_and(Value::is_object) {
                        chat_map.insert("scriptstate".into(), Value::Object(Map::new()));
                    }
                    if let Some(ss) = chat_map
                        .get_mut("scriptstate")
                        .and_then(Value::as_object_mut)
                    {
                        for (k, v) in &after_vars {
                            let clean_k = k.strip_prefix('$').unwrap_or(k);
                            if before_vars.get(clean_k) != Some(v) {
                                ss.insert(
                                    format!("${clean_k}"),
                                    Value::String(value_to_plain_str(v)),
                                );
                                mutated = true;
                            }
                        }
                        for old_k in before_vars.keys() {
                            if !after_vars.contains_key(old_k) {
                                ss.remove(&format!("${old_k}"));
                                mutated = true;
                            }
                        }
                    }
                }
                if mutated {
                    {
                        let mut reg = self.registry.write().await;
                        if reg.turn_cache.active
                            && reg.turn_cache.char_index == ci
                            && reg.turn_cache.chat_index == chi
                        {
                            reg.turn_cache.chat_obj = Some(chat_obj.clone());
                        }
                    }
                    let _ = self.db_set_chat_to_index(ci, chi, chat_obj).await;
                }
            }
        }
        rendered
    }
}
