// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! Chat journal auto-replay, public persistence state and dismissal.

#[allow(unused_imports)]
use super::*;

impl ChatJournalStore {
    pub fn collect_auto_replay_candidates(
        &mut self,
        is_generating: bool,
    ) -> Vec<(String, JournalEntry, usize)> {
        if is_generating {
            return Vec::new();
        }
        let mut out = Vec::new();
        for (key, rb) in self.rollbacks_by_key.iter_mut() {
            let Some(entry) = self.disk.entries.get(key) else {
                continue;
            };
            let is_missing_chat = rb.get("missingChat").and_then(Value::as_bool) == Some(true);
            if is_missing_chat && entry.pc_persisted {
                continue;
            }
            if !entry.chat_obj.get("message").is_some_and(Value::is_array) {
                continue;
            }
            if rb.get("prefixVerified").and_then(Value::as_bool) == Some(false) {
                continue;
            }
            if rb
                .get("autoReplaySkipped")
                .and_then(Value::as_str)
                .is_some_and(|s| !s.is_empty())
            {
                continue;
            }
            if rb.get("autoReplaying").and_then(Value::as_bool) == Some(true) {
                continue;
            }
            if !self.pc_char_id.is_empty() && self.pc_char_id == entry.cha_id {
                continue;
            }
            if self.auto_replay_in_flight.contains(key) {
                continue;
            }
            let pc_msg_count = rb.get("pcMsgCount").and_then(Value::as_u64).unwrap_or(0) as usize;
            let sig = format!("{}:{pc_msg_count}", entry.updated_at);
            let prev_count = match self.auto_replay_attempts.get(key) {
                Some((prev_sig, c)) if prev_sig == &sig => *c,
                _ => 0,
            };
            if prev_count >= 3 {
                continue;
            }
            self.auto_replay_attempts
                .insert(key.clone(), (sig, prev_count + 1));
            if let Some(obj) = rb.as_object_mut() {
                obj.insert("autoReplaying".into(), Value::Bool(true));
            }
            self.auto_replay_in_flight.insert(key.clone());
            out.push((key.clone(), entry.clone(), pc_msg_count));
        }
        out
    }

    pub fn finish_auto_replay_success(
        &mut self,
        key: &str,
        persisted_to_disk: bool,
        restored_messages: usize,
    ) {
        self.auto_replay_in_flight.remove(key);
        self.rollbacks_by_key.remove(key);
        self.disk.dismissed_rollbacks.remove(key);
        if let Some(entry) = self.disk.entries.get_mut(key) {
            let now = now_ms();
            entry.pc_persisted = persisted_to_disk;
            entry.pc_persisted_at = if persisted_to_disk { now } else { 0 };
            self.last_auto_synced = Some(json!({
                "key": key,
                "chaId": entry.cha_id,
                "charName": entry.char_name,
                "chatName": entry.chat_name,
                "restoredMessages": restored_messages,
                "at": now,
            }));
        }
        self.save();
    }

    pub fn finish_auto_replay_failure(
        &mut self,
        key: &str,
        skipped_reason: Option<&str>,
        mark_failed: bool,
    ) {
        self.auto_replay_in_flight.remove(key);
        if let Some(rb) = self
            .rollbacks_by_key
            .get_mut(key)
            .and_then(Value::as_object_mut)
        {
            rb.insert("autoReplaying".into(), Value::Bool(false));
            if let Some(reason) = skipped_reason {
                rb.insert(
                    "autoReplaySkipped".into(),
                    Value::String(reason.to_string()),
                );
            }
            if mark_failed {
                rb.insert("autoReplayFailed".into(), Value::Bool(true));
            }
        }
    }

    pub fn build_public_persistence_state(
        &mut self,
        catalog: &Value,
        snapshot: Option<&Value>,
        active_reroll: Option<&Value>,
        suppress_open_char_araya: bool,
    ) -> Value {
        let mut unpersisted_map: BTreeMap<String, Value> = BTreeMap::new();
        for u in &self.pc_unpersisted_chars {
            let cid = u.get("chaId").and_then(Value::as_str).unwrap_or("").trim();
            if cid.is_empty() {
                continue;
            }
            let chid = u.get("chatId").and_then(Value::as_str).unwrap_or("").trim();
            let uk = if !chid.is_empty() {
                make_chat_journal_key(cid, chid)
            } else {
                cid.to_string()
            };
            unpersisted_map.insert(uk, u.clone());
        }
        for entry in self.disk.entries.values() {
            if entry.pc_persisted {
                continue;
            }
            let uk = if !entry.chat_id.trim().is_empty() {
                make_chat_journal_key(&entry.cha_id, &entry.chat_id)
            } else {
                entry.cha_id.clone()
            };
            if unpersisted_map.contains_key(&uk) || unpersisted_map.contains_key(&entry.cha_id) {
                continue;
            }
            unpersisted_map.insert(
                uk,
                json!({
                    "charIndex": entry.char_index,
                    "chaId": entry.cha_id,
                    "charName": entry.char_name,
                    "chatIndex": entry.chat_index,
                    "chatId": entry.chat_id,
                    "chatName": entry.chat_name,
                    "messageCount": entry.message_count,
                    "turnCount": entry.turn_count,
                    "walProtected": true,
                    "walFailed": false,
                    "autoReplayedAt": 0,
                    "updatedAt": entry.updated_at,
                }),
            );
        }

        let raw_araya = self.get_cached_araya_recoverable();
        let chars = catalog
            .get("characters")
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        let mut open_chat_ids = BTreeSet::new();
        if let Some(msgs) = snapshot
            .and_then(|s| s.get("messages"))
            .and_then(Value::as_array)
        {
            for m in msgs {
                if let Some(cid) = m.get("chatId").and_then(Value::as_str).map(str::trim) {
                    if !cid.is_empty() {
                        open_chat_ids.insert(cid.to_string());
                    }
                }
            }
        }

        let reroll_ci = active_reroll
            .and_then(|ar| ar.get("charIndex"))
            .and_then(Value::as_i64);
        let mut araya_recoverable = Vec::new();
        for ar in raw_araya {
            let base = ar.base_char_name.to_lowercase();
            let matched_char = chars
                .iter()
                .find(|c| {
                    c.get("name")
                        .and_then(Value::as_str)
                        .map(|n| n.trim().to_lowercase() == base)
                        .unwrap_or(false)
                })
                .or_else(|| {
                    chars.iter().find(|c| {
                        !base.is_empty()
                            && c.get("name")
                                .and_then(Value::as_str)
                                .is_some_and(|n| n.trim().to_lowercase().contains(&base))
                    })
                });

            if let Some(mc) = matched_char {
                if reroll_ci == mc.get("index").and_then(Value::as_i64) {
                    continue;
                }
            }

            let open_is_this_char = matched_char.is_some_and(|mc| {
                snapshot
                    .and_then(|s| s.get("charIndex"))
                    .and_then(Value::as_i64)
                    == mc.get("index").and_then(Value::as_i64)
            });
            if open_is_this_char && suppress_open_char_araya {
                continue;
            }

            let mut matched_chat_idx = 0usize;
            let mut pc_turn_count: Option<usize> = None;
            let mut pc_msg_count: Option<usize> = None;
            if let Some(chats) = matched_char
                .and_then(|mc| mc.get("chats"))
                .and_then(Value::as_array)
            {
                if !chats.is_empty() {
                    let open_chat = if open_is_this_char {
                        let s_chi = snapshot
                            .and_then(|s| s.get("chatIndex"))
                            .and_then(Value::as_i64);
                        chats
                            .iter()
                            .find(|ch| ch.get("index").and_then(Value::as_i64) == s_chi)
                    } else {
                        None
                    };
                    let chosen = open_chat
                        .filter(|oc| {
                            let tc =
                                oc.get("turnCount").and_then(Value::as_u64).unwrap_or(0) as usize;
                            tc == ar.active_count || tc > ar.last_recoverable_turn_idx
                        })
                        .or_else(|| {
                            chats.iter().find(|ch| {
                                ch.get("turnCount").and_then(Value::as_u64)
                                    == Some(ar.active_count as u64)
                            })
                        })
                        .or(open_chat)
                        .or_else(|| {
                            let page = matched_char
                                .and_then(|mc| mc.get("chatPage"))
                                .and_then(Value::as_u64)
                                .unwrap_or(0) as usize;
                            chats.get(page)
                        })
                        .or_else(|| chats.first());
                    if let Some(ch) = chosen {
                        matched_chat_idx =
                            ch.get("index").and_then(Value::as_u64).unwrap_or(0) as usize;
                        pc_turn_count =
                            Some(ch.get("turnCount").and_then(Value::as_u64).unwrap_or(0) as usize);
                        pc_msg_count =
                            Some(ch.get("msgCount").and_then(Value::as_u64).unwrap_or(0) as usize);
                    }
                }
            }

            let mut known_chat_ids = if open_is_this_char {
                open_chat_ids.clone()
            } else {
                BTreeSet::new()
            };
            if let Some(mc) = matched_char {
                let mc_cha = mc.get("chaId").and_then(Value::as_str).unwrap_or("");
                let mc_idx = mc.get("index").and_then(Value::as_i64);
                let m_chats = mc
                    .get("chats")
                    .and_then(Value::as_array)
                    .map(Vec::as_slice)
                    .unwrap_or(&[]);
                for entry in self.disk.entries.values() {
                    let same_char = (!mc_cha.is_empty() && entry.cha_id == mc_cha)
                        || (Some(entry.char_index as i64) == mc_idx);
                    if !same_char {
                        continue;
                    }
                    let live_limit = m_chats
                        .iter()
                        .find(|ch| {
                            (!entry.chat_id.is_empty()
                                && ch.get("id").and_then(Value::as_str)
                                    == Some(entry.chat_id.as_str()))
                                || ch.get("index").and_then(Value::as_i64)
                                    == Some(entry.chat_index as i64)
                        })
                        .and_then(|ch| ch.get("msgCount"))
                        .and_then(Value::as_u64)
                        .unwrap_or(0) as usize;
                    if let Some(jmsgs) = entry.chat_obj.get("message").and_then(Value::as_array) {
                        for jm in jmsgs.iter().take(live_limit.min(jmsgs.len())) {
                            if let Some(cid) =
                                jm.get("chatId").and_then(Value::as_str).map(str::trim)
                            {
                                if !cid.is_empty() {
                                    known_chat_ids.insert(cid.to_string());
                                }
                            }
                        }
                    }
                }
            }

            let mut pending_user_text = String::new();
            if open_is_this_char {
                if let Some(msgs) = snapshot
                    .and_then(|s| s.get("messages"))
                    .and_then(Value::as_array)
                {
                    if let Some(last) = msgs.iter().rev().find(|m| {
                        m.get("isFirstMessage").and_then(Value::as_bool) != Some(true)
                            && m.get("index")
                                .and_then(Value::as_i64)
                                .is_some_and(|i| i >= 0)
                    }) {
                        if last.get("role").and_then(Value::as_str) == Some("user") {
                            pending_user_text = last
                                .get("raw")
                                .and_then(Value::as_str)
                                .or_else(|| last.get("text").and_then(Value::as_str))
                                .unwrap_or("")
                                .trim()
                                .to_string();
                        }
                    }
                }
            }

            let turns: Vec<&ArayaRecoverableTurn> = ar
                .turns
                .iter()
                .filter(|t| {
                    !t.msg_chat_ids
                        .iter()
                        .any(|id| !id.is_empty() && known_chat_ids.contains(id))
                })
                .filter(|t| {
                    pending_user_text.is_empty()
                        || !(t.turn_idx == ar.active_count && t.raw_u.trim() == pending_user_text)
                })
                .collect();
            if turns.is_empty() {
                continue;
            }
            let first_idx = turns[0].turn_idx;
            let last_idx = turns[turns.len() - 1].turn_idx;
            if pc_turn_count.is_some_and(|ptc| ptc > last_idx) {
                continue;
            }
            if let Some(dis) = self.disk.dismissed_araya.get(&ar.araya_chat_key) {
                let dis_up = dis.get("updatedAt").and_then(Value::as_u64).unwrap_or(0);
                let dis_last = dis
                    .get("lastRecoverableTurnIdx")
                    .and_then(Value::as_i64)
                    .unwrap_or(-1);
                if dis_up == ar.updated_at && dis_last >= last_idx as i64 {
                    continue;
                }
            }

            araya_recoverable.push(json!({
                "arayaChatKey": ar.araya_chat_key,
                "label": ar.label,
                "baseCharName": ar.base_char_name,
                "matchedCharIndex": matched_char.and_then(|c| c.get("index")).and_then(Value::as_i64).unwrap_or(-1),
                "matchedChatIndex": matched_chat_idx,
                "pcTurnCount": pc_turn_count,
                "pcMsgCount": pc_msg_count,
                "activeCount": ar.active_count,
                "firstRecoverableTurnIdx": first_idx,
                "lastRecoverableTurnIdx": last_idx,
                "recoverableTurnCount": turns.len(),
                "updatedAt": ar.updated_at,
            }));
        }

        json!({
            "pcCharIndex": self.pc_char_index,
            "pcCharId": self.pc_char_id,
            "unpersisted": unpersisted_map.into_values().collect::<Vec<_>>(),
            "rollbacks": self.rollbacks_by_key.values().cloned().collect::<Vec<_>>(),
            "arayaRecoverable": araya_recoverable,
            "lastAutoSynced": self.last_auto_synced,
        })
    }

    pub fn list_journal_summaries(&self) -> Vec<Value> {
        let mut items: Vec<&JournalEntry> = self.disk.entries.values().collect();
        items.sort_by_key(|a| std::cmp::Reverse(a.updated_at));
        items
            .into_iter()
            .map(|e| {
                json!({
                    "key": e.key,
                    "chaId": e.cha_id,
                    "charIndex": e.char_index,
                    "charName": e.char_name,
                    "chatIndex": e.chat_index,
                    "chatId": e.chat_id,
                    "chatName": e.chat_name,
                    "messageCount": e.message_count,
                    "turnCount": e.turn_count,
                    "pcPersisted": e.pc_persisted,
                    "pcPersistedAt": e.pc_persisted_at,
                    "updatedAt": e.updated_at,
                    "source": e.source,
                })
            })
            .collect()
    }

    pub fn resolve_target_indices(entry: &JournalEntry, catalog: &Value) -> (isize, isize) {
        let chars = catalog
            .get("characters")
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        let cat_char = chars
            .iter()
            .find(|c| {
                let cid = c
                    .get("chaId")
                    .and_then(Value::as_str)
                    .map(ToString::to_string)
                    .or_else(|| {
                        c.get("index")
                            .and_then(Value::as_i64)
                            .map(|n| n.to_string())
                    })
                    .unwrap_or_default();
                cid == entry.cha_id
            })
            .or_else(|| {
                if entry.char_index >= 0 {
                    chars.get(entry.char_index as usize)
                } else {
                    None
                }
            });
        let char_index = cat_char
            .and_then(|c| c.get("index"))
            .and_then(Value::as_i64)
            .map(|n| n as isize)
            .unwrap_or(entry.char_index);
        let cat_chats = cat_char
            .and_then(|c| c.get("chats"))
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        let has_explicit_uuid = is_explicit_chat_uuid(&entry.chat_id);
        let cat_chat = find_catalog_chat_for_entry(
            cat_chats,
            &entry.chat_id,
            entry.chat_index,
            &entry.chat_name,
        );
        let chat_index = if cat_char.is_some() && cat_chat.is_none() && has_explicit_uuid {
            -1
        } else {
            cat_chat
                .and_then(|c| c.get("index"))
                .and_then(Value::as_i64)
                .map(|n| n as isize)
                .unwrap_or(entry.chat_index)
        };
        (char_index, chat_index)
    }

    pub fn dismiss(
        &mut self,
        key: &str,
        araya_chat_key: &str,
        updated_at: Option<u64>,
        last_recoverable_turn_idx: Option<isize>,
    ) {
        if !key.is_empty() {
            let pc_msg_count = self
                .rollbacks_by_key
                .get(key)
                .and_then(|rb| rb.get("pcMsgCount"))
                .and_then(Value::as_u64)
                .unwrap_or(0);
            if let Some(entry) = self.disk.entries.get(key) {
                self.disk.dismissed_rollbacks.insert(
                    key.to_string(),
                    json!({
                        "journalUpdatedAt": entry.updated_at,
                        "pcMsgCount": pc_msg_count,
                        "dismissedAt": now_ms(),
                    }),
                );
            }
            self.rollbacks_by_key.remove(key);
        }
        if !araya_chat_key.is_empty() {
            let items = self.get_cached_araya_recoverable();
            let hit = items.iter().find(|x| x.araya_chat_key == araya_chat_key);
            let up_at = hit
                .map(|h| h.updated_at)
                .unwrap_or_else(|| updated_at.unwrap_or(0));
            let last_idx = hit
                .map(|h| h.last_recoverable_turn_idx as isize)
                .unwrap_or_else(|| last_recoverable_turn_idx.unwrap_or(-1));
            self.disk.dismissed_araya.insert(
                araya_chat_key.to_string(),
                json!({
                    "updatedAt": up_at,
                    "lastRecoverableTurnIdx": last_idx,
                    "dismissedAt": now_ms(),
                }),
            );
        }
        self.save();
    }

    pub fn dismiss_araya_for_char(&mut self, cha_id: &str, char_name_hint: &str, catalog: &Value) {
        let mut target_name = char_name_hint.trim().to_string();
        if target_name.is_empty() && !cha_id.trim().is_empty() {
            if let Some(chars) = catalog.get("characters").and_then(Value::as_array) {
                if let Some(c) = chars
                    .iter()
                    .find(|c| c.get("chaId").and_then(Value::as_str) == Some(cha_id.trim()))
                {
                    if let Some(n) = c.get("name").and_then(Value::as_str) {
                        target_name = n.trim().to_string();
                    }
                }
            }
        }
        if target_name.is_empty() {
            return;
        }
        let base = target_name.to_lowercase();
        let items = self.get_cached_araya_recoverable();
        let mut changed = false;
        let now = now_ms();
        for item in items {
            let item_base = item.base_char_name.trim().to_lowercase();
            let matched = !item_base.is_empty() && (item_base == base || base.contains(&item_base));
            if !matched {
                continue;
            }
            self.disk.dismissed_araya.insert(
                item.araya_chat_key,
                json!({
                    "updatedAt": item.updated_at,
                    "lastRecoverableTurnIdx": item.last_recoverable_turn_idx as isize,
                    "dismissedAt": now,
                }),
            );
            changed = true;
        }
        if changed {
            self.save();
        }
    }

    pub fn resolve_key_for_indices(
        &self,
        char_index: isize,
        chat_index: isize,
        catalog: &Value,
        snap: Option<&Value>,
    ) -> String {
        let meta = resolve_chat_meta_core(char_index, chat_index, catalog, snap, None, None, None);
        make_chat_journal_key(&meta.cha_id, &meta.chat_id)
    }

    pub fn get_cached_araya_recoverable(&mut self) -> Vec<ArayaRecoverableChat> {
        let read_path = resolve_read_file(&self.plugin_storage_path);
        let Ok(meta) = fs::metadata(&read_path) else {
            self.araya_cache = None;
            return Vec::new();
        };
        let mtime = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);
        if let Some((cached_mtime, ref items)) = self.araya_cache {
            if cached_mtime == mtime {
                return items.clone();
            }
        }
        let items = extract_araya_recoverable_chats(&read_path);
        self.araya_cache = Some((mtime, items.clone()));
        items
    }
}
