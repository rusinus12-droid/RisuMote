// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! Chat journal store: load/save, commits and PC reconciliation.

#[allow(unused_imports)]
use super::*;

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct JournalEntry {
    #[serde(deserialize_with = "risumote_core::lenient_serde::string_or_default")]
    pub key: String,
    #[serde(deserialize_with = "risumote_core::lenient_serde::string_or_default")]
    pub cha_id: String,
    #[serde(deserialize_with = "risumote_core::lenient_serde::isize_or_default")]
    pub char_index: isize,
    #[serde(deserialize_with = "risumote_core::lenient_serde::string_or_default")]
    pub char_name: String,
    #[serde(deserialize_with = "risumote_core::lenient_serde::isize_or_default")]
    pub chat_index: isize,
    #[serde(deserialize_with = "risumote_core::lenient_serde::string_or_default")]
    pub chat_id: String,
    #[serde(deserialize_with = "risumote_core::lenient_serde::string_or_default")]
    pub chat_name: String,
    #[serde(deserialize_with = "risumote_core::lenient_serde::usize_or_default")]
    pub message_count: usize,
    #[serde(deserialize_with = "risumote_core::lenient_serde::usize_or_default")]
    pub turn_count: usize,
    #[serde(deserialize_with = "risumote_core::lenient_serde::string_or_default")]
    pub last_msg_chat_id: String,
    #[serde(deserialize_with = "risumote_core::lenient_serde::vec_value_or_default")]
    pub tail: Vec<Value>,
    #[serde(deserialize_with = "risumote_core::lenient_serde::bool_or_default")]
    pub pc_persisted: bool,
    #[serde(deserialize_with = "risumote_core::lenient_serde::u64_or_default")]
    pub pc_persisted_at: u64,
    #[serde(deserialize_with = "risumote_core::lenient_serde::u64_or_default")]
    pub updated_at: u64,
    #[serde(deserialize_with = "risumote_core::lenient_serde::string_or_default")]
    pub source: String,
    #[serde(deserialize_with = "risumote_core::lenient_serde::value_or_object")]
    pub chat_obj: Value,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct ChatJournalDisk {
    #[serde(deserialize_with = "risumote_core::lenient_serde::u32_or_default")]
    pub(crate) version: u32,
    #[serde(deserialize_with = "risumote_core::lenient_serde::btree_map_skip_invalid")]
    pub(crate) entries: BTreeMap<String, JournalEntry>,
    #[serde(deserialize_with = "risumote_core::lenient_serde::btree_map_value_or_default")]
    pub(crate) dismissed_rollbacks: BTreeMap<String, Value>,
    #[serde(deserialize_with = "risumote_core::lenient_serde::btree_map_value_or_default")]
    pub(crate) dismissed_araya: BTreeMap<String, Value>,
}

impl Default for ChatJournalDisk {
    fn default() -> Self {
        Self {
            version: 1,
            entries: BTreeMap::new(),
            dismissed_rollbacks: BTreeMap::new(),
            dismissed_araya: BTreeMap::new(),
        }
    }
}

pub fn is_synthetic_index_chat_id(id: &str) -> bool {
    id.trim().starts_with("rs-chat-")
}

pub fn is_explicit_chat_uuid(id: &str) -> bool {
    let trimmed = id.trim();
    !trimmed.is_empty() && !is_synthetic_index_chat_id(trimmed) && trimmed.parse::<usize>().is_err()
}

pub(crate) fn find_catalog_chat_for_entry<'a>(
    cat_chats: &'a [Value],
    chat_id: &str,
    chat_index: isize,
    chat_name: &str,
) -> Option<&'a Value> {
    let has_explicit_uuid = is_explicit_chat_uuid(chat_id);
    if let Some(exact) = cat_chats.iter().find(|ch| {
        let id_str = ch
            .get("id")
            .and_then(Value::as_str)
            .map(ToString::to_string)
            .or_else(|| {
                ch.get("index")
                    .and_then(Value::as_i64)
                    .map(|n| n.to_string())
            })
            .unwrap_or_default();
        id_str == chat_id
    }) {
        return Some(exact);
    }
    if has_explicit_uuid {
        return None;
    }
    if chat_index >= 0 {
        if let Some(fallback) = cat_chats.get(chat_index as usize) {
            let fb_id = fallback.get("id").and_then(Value::as_str).unwrap_or("");
            if !is_explicit_chat_uuid(fb_id) {
                return Some(fallback);
            }
        }
    }
    let trimmed_name = chat_name.trim();
    if !trimmed_name.is_empty() {
        if let Some(by_name) = cat_chats.iter().find(|ch| {
            let cid = ch.get("id").and_then(Value::as_str).unwrap_or("");
            let cname = ch.get("name").and_then(Value::as_str).unwrap_or("").trim();
            !is_explicit_chat_uuid(cid) && cname == trimmed_name
        }) {
            return Some(by_name);
        }
    }
    let mut non_uuid_iter = cat_chats.iter().filter(|ch| {
        let cid = ch.get("id").and_then(Value::as_str).unwrap_or("");
        !is_explicit_chat_uuid(cid)
    });
    match (non_uuid_iter.next(), non_uuid_iter.next()) {
        (Some(only), None) => Some(only),
        _ => None,
    }
}

pub(crate) struct ChatMetaResolved<'a> {
    pub(crate) ci: isize,
    pub(crate) chi: isize,
    pub(crate) cha_id: String,
    pub(crate) char_name: String,
    pub(crate) chat_id: String,
    pub(crate) chat_name: String,
    pub(crate) cat_char: Option<&'a Value>,
}

pub(crate) fn resolve_chat_meta_core<'a>(
    ci: isize,
    chi: isize,
    catalog: &'a Value,
    snap: Option<&Value>,
    char_obj: Option<&Value>,
    chat_obj: Option<&Value>,
    rpc_result: Option<&Value>,
) -> ChatMetaResolved<'a> {
    let chars = catalog
        .get("characters")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let cat_char = if ci >= 0 {
        chars
            .iter()
            .find(|c| c.get("index").and_then(Value::as_i64) == Some(ci as i64))
            .or_else(|| chars.get(ci as usize))
    } else {
        None
    };
    let cat_chats = cat_char
        .and_then(|c| c.get("chats"))
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let cat_chat = if chi >= 0 {
        cat_chats
            .iter()
            .find(|ch| ch.get("index").and_then(Value::as_i64) == Some(chi as i64))
            .or_else(|| cat_chats.get(chi as usize))
    } else {
        None
    };

    let snap_match = snap
        .and_then(|s| s.get("charIndex"))
        .and_then(Value::as_i64)
        .is_some_and(|v| v as isize == ci);
    let snap_chat_match = snap_match
        && snap
            .and_then(|s| s.get("chatIndex"))
            .and_then(Value::as_i64)
            .is_some_and(|v| v as isize == chi);

    let cha_id = rpc_result
        .and_then(|r| r.get("chaId"))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            char_obj
                .and_then(|c| c.get("chaId"))
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
        })
        .or_else(|| {
            cat_char
                .and_then(|c| c.get("chaId"))
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
        })
        .or_else(|| {
            if snap_match {
                snap.and_then(|s| s.get("charContext"))
                    .and_then(|c| c.get("charId"))
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
            } else {
                None
            }
        })
        .map(|s| s.trim().to_string())
        .unwrap_or_else(|| {
            if ci >= 0 {
                ci.to_string()
            } else {
                String::new()
            }
        });

    let char_name = rpc_result
        .and_then(|r| r.get("charName"))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            char_obj
                .and_then(|c| c.get("name"))
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
        })
        .or_else(|| {
            cat_char
                .and_then(|c| c.get("name"))
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
        })
        .or_else(|| {
            if snap_match {
                snap.and_then(|s| s.get("charName"))
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
            } else {
                None
            }
        })
        .map(|s| s.trim().to_string())
        .unwrap_or_else(|| {
            if cha_id.is_empty() {
                "Character".to_string()
            } else {
                format!("Character {cha_id}")
            }
        });

    let chat_id = chat_obj
        .and_then(|c| c.get("id"))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            cat_chat
                .and_then(|c| c.get("id"))
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
        })
        .or_else(|| {
            if snap_chat_match {
                snap.and_then(|s| s.get("chatUuid"))
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
            } else {
                None
            }
        })
        .map(|s| s.trim().to_string())
        .unwrap_or_else(|| {
            if chi >= 0 {
                chi.to_string()
            } else {
                String::new()
            }
        });

    let chat_name = chat_obj
        .and_then(|c| c.get("name"))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            cat_chat
                .and_then(|c| c.get("name"))
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
        })
        .or_else(|| {
            if snap_chat_match {
                snap.and_then(|s| s.get("chatName"))
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
            } else {
                None
            }
        })
        .map(|s| s.trim().to_string())
        .unwrap_or_else(|| format!("Chat {}", if chi >= 0 { chi + 1 } else { 1 }));

    ChatMetaResolved {
        ci,
        chi,
        cha_id,
        char_name,
        chat_id,
        chat_name,
        cat_char,
    }
}

pub(crate) fn build_chat_tail_summary(chat_obj: &Value) -> (usize, usize, String, Vec<Value>) {
    let msgs = chat_obj
        .get("message")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let start = msgs.len().saturating_sub(6);
    let mut tail = Vec::new();
    for (idx, m) in msgs.iter().enumerate().skip(start) {
        let role_raw = m.get("role").and_then(Value::as_str).unwrap_or("");
        let role = if role_raw == "user" { "user" } else { "char" };
        let data = m
            .get("data")
            .and_then(Value::as_str)
            .or_else(|| m.get("content").and_then(Value::as_str))
            .unwrap_or("");
        let chat_id = m.get("chatId").and_then(Value::as_str).unwrap_or("");
        tail.push(json!({
            "index": idx,
            "role": role,
            "chatId": chat_id,
            "digest": hash_chat_msg_digest(role, data),
        }));
    }
    let last_msg_chat_id = tail
        .last()
        .and_then(|t| t.get("chatId"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let turn_count = compute_ua_turn_stats(msgs).completed_turns;
    (msgs.len(), turn_count, last_msg_chat_id, tail)
}

#[derive(Debug, Clone)]
pub struct ChatJournalStore {
    pub(crate) path: PathBuf,
    pub(crate) plugin_storage_path: PathBuf,
    pub(crate) persist_disabled: bool,
    pub(crate) disk: ChatJournalDisk,
    pub pc_char_index: isize,
    pub pc_char_id: String,
    pub pc_unpersisted_chars: Vec<Value>,
    pub rollbacks_by_key: BTreeMap<String, Value>,
    pub last_auto_synced: Option<Value>,
    pub(crate) auto_replay_in_flight: BTreeSet<String>,
    pub(crate) auto_replay_attempts: BTreeMap<String, (String, u32)>,
    pub(crate) araya_cache: Option<(u64, Vec<ArayaRecoverableChat>)>,
}

impl ChatJournalStore {
    pub fn load(root_dir: &Path, persist_disabled: bool) -> Self {
        let path = root_dir.join(CHAT_JOURNAL_FILE);
        let read_path = resolve_read_path(root_dir, CHAT_JOURNAL_FILE, LEGACY_CHAT_JOURNAL_FILE);
        let plugin_storage_path = root_dir.join(PLUGIN_STORAGE_FILE);
        let disk = match fs::read_to_string(&read_path) {
            Ok(s) => match serde_json::from_str::<Value>(&s) {
                Ok(val) => serde_json::from_value::<ChatJournalDisk>(val).unwrap_or_else(|e| {
                    tracing::warn!("[ChatJournal] {} 로드 실패: {e}", read_path.display());
                    ChatJournalDisk::default()
                }),
                Err(e) => {
                    tracing::warn!("[ChatJournal] {} JSON 파싱 실패: {e}", read_path.display());
                    ChatJournalDisk::default()
                }
            },
            Err(_) => ChatJournalDisk::default(),
        };
        Self {
            path,
            plugin_storage_path,
            persist_disabled,
            disk,
            pc_char_index: -1,
            pc_char_id: String::new(),
            pc_unpersisted_chars: Vec::new(),
            rollbacks_by_key: BTreeMap::new(),
            last_auto_synced: None,
            auto_replay_in_flight: BTreeSet::new(),
            auto_replay_attempts: BTreeMap::new(),
            araya_cache: None,
        }
    }

    pub(crate) fn save(&mut self) {
        if self.persist_disabled {
            return;
        }
        if self.disk.entries.len() > JOURNAL_MAX_ENTRIES {
            let mut keys: Vec<(bool, u64, String)> = self
                .disk
                .entries
                .iter()
                .map(|(k, e)| (e.pc_persisted, e.updated_at, k.clone()))
                .collect();
            keys.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
            let to_drop = keys.len() - JOURNAL_MAX_ENTRIES;
            for (_, _, k) in keys.into_iter().take(to_drop) {
                self.disk.entries.remove(&k);
            }
        }
        if let Ok(body) = serde_json::to_string(&self.disk) {
            if let Err(e) = write_atomic_private(&self.path, body.as_bytes()) {
                tracing::warn!("[ChatJournal] 저장 실패: {e}");
            }
        }
    }

    pub fn get_entry(&self, key: &str) -> Option<&JournalEntry> {
        self.disk.entries.get(key)
    }

    pub fn get_entry_mut(&mut self, key: &str) -> Option<&mut JournalEntry> {
        self.disk.entries.get_mut(key)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn record_commit(
        &mut self,
        char_index: isize,
        chat_index: isize,
        catalog: &Value,
        snap: Option<&Value>,
        char_obj: Option<&Value>,
        chat_obj: &Value,
        source: &str,
        rpc_result: Option<&Value>,
    ) -> Option<JournalEntry> {
        chat_obj.get("message").and_then(Value::as_array)?;
        let meta = resolve_chat_meta_core(
            char_index,
            chat_index,
            catalog,
            snap,
            char_obj,
            Some(chat_obj),
            rpc_result,
        );
        if meta.cha_id.is_empty() || meta.chat_id.is_empty() {
            return None;
        }
        let key = make_chat_journal_key(&meta.cha_id, &meta.chat_id);
        let (msg_count, turn_count, last_msg_chat_id, tail) = build_chat_tail_summary(chat_obj);
        let persisted_to_disk = rpc_result
            .and_then(|r| r.get("persistedToDisk"))
            .and_then(Value::as_bool)
            .unwrap_or_else(|| {
                meta.cat_char
                    .and_then(|c| c.get("isPcActive"))
                    .and_then(Value::as_bool)
                    .unwrap_or(false)
                    || (!self.pc_char_id.is_empty() && self.pc_char_id == meta.cha_id)
            });
        let now = now_ms();
        let entry = JournalEntry {
            key: key.clone(),
            cha_id: meta.cha_id,
            char_index: meta.ci,
            char_name: meta.char_name,
            chat_index: meta.chi,
            chat_id: meta.chat_id,
            chat_name: meta.chat_name,
            message_count: msg_count,
            turn_count,
            last_msg_chat_id,
            tail,
            pc_persisted: persisted_to_disk,
            pc_persisted_at: if persisted_to_disk { now } else { 0 },
            updated_at: now,
            source: if source.is_empty() {
                "rpc".to_string()
            } else {
                source.to_string()
            },
            chat_obj: chat_obj.clone(),
        };
        self.disk.entries.insert(key.clone(), entry.clone());
        self.disk.dismissed_rollbacks.remove(&key);
        self.rollbacks_by_key.remove(&key);
        self.auto_replay_attempts.remove(&key);
        self.save();
        Some(entry)
    }

    pub fn mark_persisted(&mut self, key: &str, persisted: bool) {
        if let Some(entry) = self.disk.entries.get_mut(key) {
            entry.pc_persisted = persisted;
            entry.pc_persisted_at = if persisted { now_ms() } else { 0 };
            self.disk.dismissed_rollbacks.remove(key);
            self.rollbacks_by_key.remove(key);
            self.auto_replay_attempts.remove(key);
            self.save();
        }
    }

    pub fn set_entry_chat_index(&mut self, key: &str, char_index: isize, chat_index: isize) {
        if let Some(entry) = self.disk.entries.get_mut(key) {
            let mut changed = false;
            if char_index >= 0 && entry.char_index != char_index {
                entry.char_index = char_index;
                changed = true;
            }
            if chat_index >= 0 && entry.chat_index != chat_index {
                entry.chat_index = chat_index;
                changed = true;
            }
            if changed {
                self.save();
            }
        }
    }

    pub fn drop_chat(&mut self, cha_id: &str, chat_id: &str) -> bool {
        let key = make_chat_journal_key(cha_id, chat_id);
        let mut changed = false;
        if self.disk.entries.remove(&key).is_some() {
            changed = true;
        }
        if self.disk.dismissed_rollbacks.remove(&key).is_some() {
            changed = true;
        }
        self.rollbacks_by_key.remove(&key);
        self.auto_replay_attempts.remove(&key);
        if changed {
            self.save();
        }
        changed
    }

    pub fn apply_local_command(
        &mut self,
        cmd_type: &str,
        payload: &Value,
        catalog: &Value,
        snap: Option<&Value>,
    ) {
        let Some(c_idx) = payload.get("charIndex").and_then(Value::as_i64) else {
            return;
        };
        let Some(ch_idx) = payload.get("chatIndex").and_then(Value::as_i64) else {
            return;
        };
        if c_idx < 0 || ch_idx < 0 {
            return;
        }
        let meta = resolve_chat_meta_core(
            c_idx as isize,
            ch_idx as isize,
            catalog,
            snap,
            None,
            None,
            None,
        );
        let key = make_chat_journal_key(&meta.cha_id, &meta.chat_id);
        let Some(entry) = self.disk.entries.get_mut(&key) else {
            return;
        };
        let Some(arr) = entry
            .chat_obj
            .get_mut("message")
            .and_then(Value::as_array_mut)
        else {
            return;
        };
        let m_idx = payload
            .get("msgIndex")
            .and_then(Value::as_i64)
            .unwrap_or(-1);
        match cmd_type {
            "delete_message" if m_idx >= 0 && (m_idx as usize) < arr.len() => {
                arr.remove(m_idx as usize);
            }
            "edit_message" if m_idx >= 0 && (m_idx as usize) < arr.len() => {
                if let Some(obj) = arr[m_idx as usize].as_object_mut() {
                    let text = payload.get("text").and_then(Value::as_str).unwrap_or("");
                    obj.insert("data".into(), Value::String(text.to_string()));
                }
            }
            "truncate_chat" => {
                let anchor_id = payload
                    .get("msgChatId")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .unwrap_or("");
                let cut = if !anchor_id.is_empty() {
                    arr.iter()
                        .position(|m| m.get("chatId").and_then(Value::as_str) == Some(anchor_id))
                } else if m_idx >= 0 {
                    Some(m_idx as usize)
                } else {
                    None
                };
                if let Some(c) = cut {
                    if c + 1 < arr.len() {
                        arr.truncate(c + 1);
                    } else {
                        return;
                    }
                } else {
                    return;
                }
            }
            _ => return,
        }
        let (msg_count, turn_count, last_msg_chat_id, tail) =
            build_chat_tail_summary(&entry.chat_obj);
        entry.message_count = msg_count;
        entry.turn_count = turn_count;
        entry.last_msg_chat_id = last_msg_chat_id;
        entry.tail = tail;
        entry.updated_at = now_ms();
        if !(!self.pc_char_id.is_empty() && self.pc_char_id == entry.cha_id) {
            entry.pc_persisted = false;
            entry.pc_persisted_at = 0;
        }
        self.rollbacks_by_key.remove(&key);
        self.save();
    }

    pub fn reconcile_with_pc(
        &mut self,
        catalog: &Value,
        snapshot: Option<&Value>,
        pc_char_index: Option<isize>,
        pc_char_id: Option<&str>,
        unpersisted_chars: Option<&Value>,
        active_reroll: Option<&Value>,
    ) {
        if let Some(idx) = pc_char_index {
            self.pc_char_index = idx;
        } else if let Some(idx) = catalog.get("pcActiveCharIndex").and_then(Value::as_i64) {
            self.pc_char_index = idx as isize;
        }

        let chars = catalog
            .get("characters")
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or(&[]);

        if self.pc_char_index < 0 {
            self.pc_char_id.clear();
        } else if let Some(cid) = pc_char_id.filter(|s| !s.is_empty()) {
            self.pc_char_id = cid.to_string();
        } else {
            let active_char = chars
                .iter()
                .find(|c| c.get("index").and_then(Value::as_i64) == Some(self.pc_char_index as i64))
                .or_else(|| chars.get(self.pc_char_index as usize));
            if let Some(cid) = active_char
                .and_then(|c| c.get("chaId"))
                .and_then(Value::as_str)
            {
                self.pc_char_id = cid.to_string();
            }
        }

        if let Some(arr) = unpersisted_chars.and_then(Value::as_array) {
            self.pc_unpersisted_chars = arr
                .iter()
                .filter(|u| u.is_object())
                .map(|u| {
                    json!({
                        "charIndex": u.get("charIndex").and_then(Value::as_i64).unwrap_or(-1),
                        "chaId": u.get("chaId").and_then(Value::as_str).unwrap_or(""),
                        "charName": u.get("charName").and_then(Value::as_str).unwrap_or(""),
                        "chatIndex": u.get("chatIndex").and_then(Value::as_i64).unwrap_or(0),
                        "chatId": u.get("chatId").and_then(Value::as_str).unwrap_or(""),
                        "chatName": u.get("chatName").and_then(Value::as_str).unwrap_or(""),
                        "messageCount": u.get("messageCount").and_then(Value::as_u64).unwrap_or(0),
                        "turnCount": u.get("turnCount").and_then(Value::as_u64).unwrap_or(0),
                        "walProtected": u.get("walProtected").and_then(Value::as_bool).unwrap_or(false),
                        "walFailed": u.get("walFailed").and_then(Value::as_bool).unwrap_or(false),
                        "autoReplayedAt": u.get("autoReplayedAt").and_then(Value::as_u64).unwrap_or(0),
                        "updatedAt": u.get("updatedAt").and_then(Value::as_u64).unwrap_or(0),
                    })
                })
                .collect();
        }

        let mut unpersisted_chat_keys: BTreeSet<String> = BTreeSet::new();
        let mut unpersisted_chars_no_chat: BTreeSet<String> = BTreeSet::new();
        for u in &self.pc_unpersisted_chars {
            let cid = u.get("chaId").and_then(Value::as_str).unwrap_or("").trim();
            if cid.is_empty() {
                continue;
            }
            let chid = u.get("chatId").and_then(Value::as_str).unwrap_or("").trim();
            if !chid.is_empty() {
                unpersisted_chat_keys.insert(make_chat_journal_key(cid, chid));
            } else {
                unpersisted_chars_no_chat.insert(cid.to_string());
            }
        }

        let reroll_ci = active_reroll
            .and_then(|ar| ar.get("charIndex"))
            .and_then(Value::as_i64);
        let reroll_chi = active_reroll
            .and_then(|ar| ar.get("chatIndex"))
            .and_then(Value::as_i64);

        let mut journal_changed = false;
        let keys: Vec<String> = self.disk.entries.keys().cloned().collect();
        for key in keys {
            let Some(entry) = self.disk.entries.get_mut(&key) else {
                continue;
            };
            let cat_char = chars
                .iter()
                .find(|c| {
                    let id_str = c
                        .get("chaId")
                        .and_then(Value::as_str)
                        .map(ToString::to_string)
                        .or_else(|| {
                            c.get("index")
                                .and_then(Value::as_i64)
                                .map(|n| n.to_string())
                        })
                        .unwrap_or_default();
                    id_str == entry.cha_id
                })
                .or_else(|| {
                    if entry.char_index >= 0 {
                        chars.get(entry.char_index as usize)
                    } else {
                        None
                    }
                });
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

            let snap_matches = snapshot.is_some_and(|s| {
                s.get("chatUuid").and_then(Value::as_str) == Some(entry.chat_id.as_str())
                    || (!has_explicit_uuid
                        && s.get("charIndex").and_then(Value::as_i64)
                            == Some(
                                cat_char
                                    .and_then(|c| c.get("index"))
                                    .and_then(Value::as_i64)
                                    .unwrap_or(entry.char_index as i64),
                            )
                        && s.get("chatIndex").and_then(Value::as_i64)
                            == Some(
                                cat_chat
                                    .and_then(|c| c.get("index"))
                                    .and_then(Value::as_i64)
                                    .unwrap_or(entry.chat_index as i64),
                            ))
            });

            let matched_char_idx = cat_char
                .and_then(|c| c.get("index"))
                .and_then(Value::as_i64)
                .map(|n| n as isize)
                .or_else(|| {
                    if snap_matches {
                        snapshot
                            .and_then(|s| s.get("charIndex"))
                            .and_then(Value::as_i64)
                            .map(|n| n as isize)
                    } else {
                        None
                    }
                })
                .unwrap_or(entry.char_index);

            if cat_char.is_some() && cat_chat.is_none() && has_explicit_uuid && !snap_matches {
                let dismissed = self.disk.dismissed_rollbacks.get(&key);
                let is_dismissed = dismissed.is_some_and(|dis| {
                    dis.get("journalUpdatedAt")
                        .and_then(Value::as_u64)
                        .unwrap_or(0)
                        == entry.updated_at
                        && dis.get("pcMsgCount").and_then(Value::as_u64).unwrap_or(0) == 0
                });
                let is_pc_active_char = cat_char
                    .and_then(|c| c.get("isPcActive"))
                    .and_then(Value::as_bool)
                    .unwrap_or(false)
                    || (!self.pc_char_id.is_empty() && self.pc_char_id == entry.cha_id);
                let is_unpersisted = unpersisted_chat_keys.contains(&key)
                    || unpersisted_chars_no_chat.contains(&entry.cha_id);
                if entry.pc_persisted && !is_unpersisted && is_pc_active_char {
                    self.disk.dismissed_rollbacks.insert(
                        key.clone(),
                        json!({
                            "journalUpdatedAt": entry.updated_at,
                            "pcMsgCount": 0,
                            "dismissedAt": now_ms(),
                        }),
                    );
                    journal_changed = true;
                    self.rollbacks_by_key.remove(&key);
                    continue;
                }
                if !is_dismissed
                    && entry.message_count > 0
                    && entry.chat_obj.get("message").is_some_and(Value::is_array)
                {
                    if entry.pc_persisted && !is_pc_active_char {
                        entry.pc_persisted = false;
                        entry.pc_persisted_at = 0;
                        journal_changed = true;
                    }
                    let mut rb = json!({
                        "key": entry.key,
                        "chaId": entry.cha_id,
                        "charIndex": matched_char_idx,
                        "charName": entry.char_name,
                        "chatIndex": -1,
                        "chatId": entry.chat_id,
                        "chatName": entry.chat_name,
                        "pcMsgCount": 0,
                        "pcTurnCount": 0,
                        "journalMsgCount": entry.message_count,
                        "journalTurnCount": entry.turn_count,
                        "missingMessages": entry.message_count,
                        "missingTurns": entry.turn_count,
                        "updatedAt": entry.updated_at,
                        "prefixVerified": true,
                        "missingChat": true,
                    });
                    if let Some(obj) = rb.as_object_mut() {
                        if self.auto_replay_in_flight.contains(&key) {
                            obj.insert("autoReplaying".into(), Value::Bool(true));
                        } else if let Some(prev) = self.rollbacks_by_key.get(&key) {
                            let same_counts = prev.get("pcMsgCount") == obj.get("pcMsgCount")
                                && prev.get("journalMsgCount") == obj.get("journalMsgCount");
                            if same_counts {
                                if let Some(skipped) = prev.get("autoReplaySkipped") {
                                    obj.insert("autoReplaySkipped".into(), skipped.clone());
                                }
                                if let Some(failed) = prev.get("autoReplayFailed") {
                                    obj.insert("autoReplayFailed".into(), failed.clone());
                                }
                            }
                        }
                    }
                    self.rollbacks_by_key.insert(key, rb);
                } else {
                    self.rollbacks_by_key.remove(&key);
                }
                continue;
            }

            let matched_chat_idx = cat_chat
                .and_then(|c| c.get("index"))
                .and_then(Value::as_i64)
                .map(|n| n as isize)
                .or_else(|| {
                    if snap_matches {
                        snapshot
                            .and_then(|s| s.get("chatIndex"))
                            .and_then(Value::as_i64)
                            .map(|n| n as isize)
                    } else {
                        None
                    }
                })
                .unwrap_or(entry.chat_index);

            if cat_chat.is_some() && matched_chat_idx >= 0 && entry.chat_index != matched_chat_idx {
                entry.chat_index = matched_chat_idx;
                journal_changed = true;
            }
            if cat_char.is_some() && matched_char_idx >= 0 && entry.char_index != matched_char_idx {
                entry.char_index = matched_char_idx;
                journal_changed = true;
            }

            let (pc_msg_count, pc_turn_count) = if let Some(mc) = cat_chat
                .and_then(|c| c.get("msgCount"))
                .and_then(Value::as_u64)
            {
                let tc = cat_chat
                    .and_then(|c| c.get("turnCount"))
                    .and_then(Value::as_u64)
                    .unwrap_or(0) as usize;
                (mc as usize, tc)
            } else if snap_matches {
                if let Some(tm) = snapshot
                    .and_then(|s| s.get("totalMessages"))
                    .and_then(Value::as_u64)
                {
                    let tt = snapshot
                        .and_then(|s| s.get("totalTurns"))
                        .and_then(Value::as_u64)
                        .unwrap_or(0) as usize;
                    (tm as usize, tt)
                } else {
                    continue;
                }
            } else {
                continue;
            };

            if pc_msg_count >= entry.message_count {
                self.rollbacks_by_key.remove(&key);
                let pc_opened = cat_char
                    .and_then(|c| c.get("isPcActive"))
                    .and_then(Value::as_bool)
                    .unwrap_or(false)
                    || (!self.pc_char_id.is_empty() && self.pc_char_id == entry.cha_id);
                let is_unpersisted = unpersisted_chat_keys.contains(&key)
                    || unpersisted_chars_no_chat.contains(&entry.cha_id);
                if !entry.pc_persisted
                    && !is_unpersisted
                    && (pc_opened || pc_msg_count > entry.message_count)
                {
                    entry.pc_persisted = true;
                    entry.pc_persisted_at = now_ms();
                    journal_changed = true;
                }
                continue;
            }

            if reroll_ci == Some(matched_char_idx as i64)
                && reroll_chi == Some(matched_chat_idx as i64)
            {
                self.rollbacks_by_key.remove(&key);
                continue;
            }

            let dismissed = self.disk.dismissed_rollbacks.get(&key);
            if let Some(mut rb) = detect_chat_rollback_against_journal(
                entry,
                matched_char_idx,
                matched_chat_idx,
                pc_msg_count,
                pc_turn_count,
                if snap_matches { snapshot } else { None },
                dismissed,
            ) {
                if let Some(obj) = rb.as_object_mut() {
                    if self.auto_replay_in_flight.contains(&key) {
                        obj.insert("autoReplaying".into(), Value::Bool(true));
                    } else if let Some(prev) = self.rollbacks_by_key.get(&key) {
                        let same_counts = prev.get("pcMsgCount") == obj.get("pcMsgCount")
                            && prev.get("journalMsgCount") == obj.get("journalMsgCount");
                        if same_counts {
                            if let Some(skipped) = prev.get("autoReplaySkipped") {
                                obj.insert("autoReplaySkipped".into(), skipped.clone());
                            }
                            if let Some(failed) = prev.get("autoReplayFailed") {
                                obj.insert("autoReplayFailed".into(), failed.clone());
                            }
                        }
                    }
                }
                self.rollbacks_by_key.insert(key, rb);
            } else {
                self.rollbacks_by_key.remove(&key);
            }
        }

        if journal_changed {
            self.save();
        }
    }
}

pub(crate) fn detect_chat_rollback_against_journal(
    entry: &JournalEntry,
    char_index: isize,
    chat_index: isize,
    pc_msg_count: usize,
    pc_turn_count: usize,
    snapshot: Option<&Value>,
    dismissed: Option<&Value>,
) -> Option<Value> {
    if pc_msg_count >= entry.message_count {
        return None;
    }
    if let Some(dis) = dismissed {
        let dis_up = dis
            .get("journalUpdatedAt")
            .and_then(Value::as_u64)
            .unwrap_or(0);
        let dis_pc = dis.get("pcMsgCount").and_then(Value::as_u64).unwrap_or(0) as usize;
        if dis_up == entry.updated_at && dis_pc == pc_msg_count {
            return None;
        }
    }

    let mut prefix_verified: Option<bool> = None;
    let j_msgs = entry
        .chat_obj
        .get("message")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    if let Some(snap) = snapshot {
        if snap.get("chatUuid").and_then(Value::as_str) == Some(entry.chat_id.as_str()) {
            if let Some(snap_all) = snap.get("messages").and_then(Value::as_array) {
                let snap_body: Vec<&Value> = snap_all
                    .iter()
                    .filter(|m| {
                        m.get("isFirstMessage").and_then(Value::as_bool) != Some(true)
                            && m.get("index")
                                .and_then(Value::as_i64)
                                .is_some_and(|i| i >= 0)
                    })
                    .collect();
                if pc_msg_count == 0 {
                    prefix_verified = Some(snap_body.is_empty());
                } else if let Some(snap_last) = snap_body.last() {
                    if j_msgs.len() >= pc_msg_count {
                        let idx = snap_last
                            .get("index")
                            .and_then(Value::as_u64)
                            .unwrap_or(usize::MAX as u64)
                            as usize;
                        if let Some(j_at) = j_msgs.get(idx) {
                            let same_id = snap_last
                                .get("chatId")
                                .and_then(Value::as_str)
                                .filter(|s| !s.is_empty())
                                .is_some_and(|id| {
                                    j_at.get("chatId").and_then(Value::as_str) == Some(id)
                                });
                            let s_role =
                                snap_last.get("role").and_then(Value::as_str).unwrap_or("");
                            let s_data = snap_last
                                .get("raw")
                                .and_then(Value::as_str)
                                .or_else(|| snap_last.get("text").and_then(Value::as_str))
                                .unwrap_or("");
                            let j_role = j_at.get("role").and_then(Value::as_str).unwrap_or("");
                            let j_data = j_at.get("data").and_then(Value::as_str).unwrap_or("");
                            let same_digest = hash_chat_msg_digest(s_role, s_data)
                                == hash_chat_msg_digest(j_role, j_data);
                            prefix_verified = Some(same_id || same_digest);
                        }
                    }
                }
            }
        }
    }

    Some(json!({
        "key": entry.key,
        "chaId": entry.cha_id,
        "charIndex": if char_index >= 0 { char_index } else { entry.char_index },
        "charName": entry.char_name,
        "chatIndex": if chat_index >= 0 { chat_index } else { entry.chat_index },
        "chatId": entry.chat_id,
        "chatName": entry.chat_name,
        "pcMsgCount": pc_msg_count,
        "pcTurnCount": pc_turn_count,
        "journalMsgCount": entry.message_count,
        "journalTurnCount": entry.turn_count,
        "missingMessages": entry.message_count - pc_msg_count,
        "missingTurns": entry.turn_count.saturating_sub(pc_turn_count),
        "updatedAt": entry.updated_at,
        "prefixVerified": prefix_verified,
    }))
}
