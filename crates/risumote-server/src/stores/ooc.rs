// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! OOC entry store.

#[allow(unused_imports)]
use super::*;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct OocStoredEntry {
    #[serde(deserialize_with = "risumote_core::lenient_serde::string_or_default")]
    pub id: String,
    #[serde(deserialize_with = "risumote_core::lenient_serde::string_or_default")]
    pub title: String,
    #[serde(deserialize_with = "risumote_core::lenient_serde::string_or_default")]
    pub question: String,
    #[serde(deserialize_with = "risumote_core::lenient_serde::string_or_default")]
    pub answer: String,
    #[serde(deserialize_with = "risumote_core::lenient_serde::string_or_default")]
    pub persona_mode: String,
    #[serde(deserialize_with = "risumote_core::lenient_serde::bool_or_default")]
    pub include_in_context: bool,
    #[serde(deserialize_with = "risumote_core::lenient_serde::string_or_default")]
    pub source: String,
    #[serde(deserialize_with = "risumote_core::lenient_serde::vec_string_or_default")]
    pub legacy_msg_ids: Vec<String>,
    #[serde(deserialize_with = "risumote_core::lenient_serde::u64_or_default")]
    pub created_at: u64,
    #[serde(deserialize_with = "risumote_core::lenient_serde::u64_or_default")]
    pub updated_at: u64,
}

impl Default for OocStoredEntry {
    fn default() -> Self {
        Self {
            id: String::new(),
            title: String::new(),
            question: String::new(),
            answer: String::new(),
            persona_mode: "1".to_string(),
            include_in_context: false,
            source: "drawer".to_string(),
            legacy_msg_ids: Vec::new(),
            created_at: 0,
            updated_at: 0,
        }
    }
}

impl OocStoredEntry {
    pub fn to_prompt_entry(&self) -> OocThreadEntry {
        OocThreadEntry {
            user_msg_index: -1,
            user_chat_id: String::new(),
            question: self.question.clone(),
            assistant_msg_index: -1,
            assistant_chat_id: String::new(),
            answer: self.answer.clone(),
            title: self.title.clone(),
            include_in_context: self.include_in_context,
            time: self.created_at as i64,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct OocRoomRecord {
    #[serde(deserialize_with = "risumote_core::lenient_serde::string_or_default")]
    pub key: String,
    #[serde(deserialize_with = "risumote_core::lenient_serde::string_or_default")]
    pub cha_id: String,
    #[serde(deserialize_with = "risumote_core::lenient_serde::string_or_default")]
    pub chat_id: String,
    #[serde(deserialize_with = "risumote_core::lenient_serde::string_or_default")]
    pub char_name: String,
    #[serde(deserialize_with = "risumote_core::lenient_serde::string_or_default")]
    pub chat_name: String,
    #[serde(deserialize_with = "risumote_core::lenient_serde::vec_skip_invalid")]
    pub entries: Vec<OocStoredEntry>,
    #[serde(deserialize_with = "risumote_core::lenient_serde::u64_or_default")]
    pub updated_at: u64,
}

#[derive(Debug, Clone)]
pub struct OocRoomMeta {
    pub key: String,
    pub cha_id: String,
    pub chat_id: String,
    pub char_index: isize,
    pub chat_index: isize,
    pub char_name: String,
    pub chat_name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct OocStoreDisk {
    #[serde(deserialize_with = "risumote_core::lenient_serde::u32_or_default")]
    pub(crate) version: u32,
    #[serde(deserialize_with = "risumote_core::lenient_serde::btree_map_skip_invalid")]
    pub(crate) rooms: BTreeMap<String, OocRoomRecord>,
}

impl Default for OocStoreDisk {
    fn default() -> Self {
        Self {
            version: 1,
            rooms: BTreeMap::new(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct OocStore {
    pub(crate) path: PathBuf,
    pub(crate) persist_disabled: bool,
    pub(crate) disk: OocStoreDisk,
}

impl OocStore {
    pub fn load(root_dir: &Path, persist_disabled: bool) -> Self {
        let path = root_dir.join(OOC_STORE_FILE);
        let read_path = resolve_read_path(root_dir, OOC_STORE_FILE, LEGACY_OOC_STORE_FILE);
        let disk = match fs::read_to_string(&read_path) {
            Ok(s) => match serde_json::from_str::<Value>(&s) {
                Ok(val) => serde_json::from_value::<OocStoreDisk>(val).unwrap_or_else(|e| {
                    tracing::warn!("[OocStore] {} 로드 실패: {e}", read_path.display());
                    OocStoreDisk::default()
                }),
                Err(e) => {
                    tracing::warn!("[OocStore] {} JSON 파싱 실패: {e}", read_path.display());
                    OocStoreDisk::default()
                }
            },
            Err(_) => OocStoreDisk::default(),
        };
        Self {
            path,
            persist_disabled,
            disk,
        }
    }

    pub(crate) fn save(&self) {
        if self.persist_disabled {
            return;
        }
        if let Ok(body) = serde_json::to_string_pretty(&self.disk) {
            if let Err(e) = write_atomic_private(&self.path, body.as_bytes()) {
                tracing::warn!("[OocStore] 저장 실패: {e}");
            }
        }
    }

    pub fn resolve_room_meta(
        &self,
        char_index: isize,
        chat_index: isize,
        catalog: &Value,
        snap: Option<&Value>,
        char_obj: Option<&Value>,
        chat_obj: Option<&Value>,
    ) -> OocRoomMeta {
        let ci = if char_index >= 0 {
            char_index
        } else {
            snap.and_then(|s| s.get("charIndex"))
                .and_then(Value::as_i64)
                .map(|n| n as isize)
                .unwrap_or(-1)
        };
        let chi = if chat_index >= 0 {
            chat_index
        } else {
            snap.and_then(|s| s.get("chatIndex"))
                .and_then(Value::as_i64)
                .map(|n| n as isize)
                .unwrap_or(0)
        };
        let meta = resolve_chat_meta_core(ci, chi, catalog, snap, char_obj, chat_obj, None);
        let snap_match = snap
            .and_then(|s| s.get("charIndex"))
            .and_then(Value::as_i64)
            .is_some_and(|v| v as isize == ci);
        let snap_chat_match = snap_match
            && snap
                .and_then(|s| s.get("chatIndex"))
                .and_then(Value::as_i64)
                .is_some_and(|v| v as isize == chi);

        let cha_id = if !meta.cha_id.is_empty() {
            meta.cha_id
        } else if snap_match {
            snap.and_then(|s| s.get("charContext"))
                .and_then(|c| c.get("charId"))
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_string()
        } else if ci >= 0 {
            format!("idx:{ci}")
        } else {
            "default".to_string()
        };
        let cha_id = if cha_id.is_empty() {
            if ci >= 0 {
                format!("idx:{ci}")
            } else {
                "default".to_string()
            }
        } else {
            cha_id
        };

        let chat_id = if !meta.chat_id.is_empty() {
            meta.chat_id
        } else if snap_chat_match {
            snap.and_then(|s| s.get("chatUuid"))
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string)
                .unwrap_or_else(|| format!("chat:{chi}"))
        } else {
            format!("chat:{chi}")
        };

        let key = make_chat_journal_key(&cha_id, &chat_id);
        OocRoomMeta {
            key,
            cha_id,
            chat_id,
            char_index: ci,
            chat_index: chi,
            char_name: meta.char_name,
            chat_name: meta.chat_name,
        }
    }

    pub(crate) fn ensure_room_mut(&mut self, meta: &OocRoomMeta) -> &mut OocRoomRecord {
        let entry = self
            .disk
            .rooms
            .entry(meta.key.clone())
            .or_insert_with(|| OocRoomRecord {
                key: meta.key.clone(),
                cha_id: meta.cha_id.clone(),
                chat_id: meta.chat_id.clone(),
                char_name: meta.char_name.clone(),
                chat_name: meta.chat_name.clone(),
                entries: Vec::new(),
                updated_at: now_ms(),
            });
        if !meta.char_name.is_empty() {
            entry.char_name = meta.char_name.clone();
        }
        if !meta.chat_name.is_empty() {
            entry.chat_name = meta.chat_name.clone();
        }
        entry
    }

    pub fn get_room_entries(&self, key: &str) -> Vec<OocStoredEntry> {
        self.disk
            .rooms
            .get(key)
            .map(|r| r.entries.clone())
            .unwrap_or_default()
    }

    pub fn get_selected_entries(&self, key: &str) -> Vec<OocThreadEntry> {
        self.get_room_entries(key)
            .into_iter()
            .filter(|e| e.include_in_context)
            .map(|e| e.to_prompt_entry())
            .collect()
    }

    pub fn get_summary_for_snapshot(
        &self,
        snap: &Value,
        catalog: &Value,
        journal: &ChatJournalStore,
    ) -> Value {
        let c_idx = snap.get("charIndex").and_then(Value::as_i64).unwrap_or(-1) as isize;
        if c_idx < 0 {
            return json!({
                "roomKey": "",
                "totalCount": 0,
                "activeCount": 0,
                "legacyCount": 0,
            });
        }
        let ch_idx = snap.get("chatIndex").and_then(Value::as_i64).unwrap_or(0) as isize;
        let meta = self.resolve_room_meta(c_idx, ch_idx, catalog, Some(snap), None, None);
        let entries = self.get_room_entries(&meta.key);
        let active_count = entries.iter().filter(|e| e.include_in_context).count();

        let snap_msgs = snap
            .get("messages")
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        let j_msgs = journal
            .get_entry(&meta.key)
            .and_then(|e| e.chat_obj.get("message"))
            .and_then(Value::as_array);
        let raw_msgs = match j_msgs {
            Some(jm) if jm.len() >= snap_msgs.len() => jm.as_slice(),
            _ => snap_msgs,
        };
        let typed_msgs: Vec<ChatHistoryMessage> = raw_msgs
            .iter()
            .filter_map(|v| serde_json::from_value::<ChatHistoryMessage>(v.clone()).ok())
            .collect();
        let legacy_count = extract_legacy_ooc_turns(&typed_msgs).len();
        json!({
            "roomKey": meta.key,
            "totalCount": entries.len(),
            "activeCount": active_count,
            "legacyCount": legacy_count,
        })
    }

    pub fn add_entry(&mut self, meta: &OocRoomMeta, spec: NewOocEntry<'_>) -> OocStoredEntry {
        let now = now_ms();
        let clean_q = spec.question.trim().to_string();
        let clean_a = spec.answer.trim().to_string();
        let clean_title = if spec.title.trim().is_empty() {
            build_ooc_auto_title(&clean_q, &clean_a)
        } else {
            spec.title.trim().to_string()
        };
        let entry = OocStoredEntry {
            id: new_uuid_v4(),
            title: clean_title,
            question: clean_q,
            answer: clean_a,
            persona_mode: if spec.persona_mode.is_empty() {
                "1".to_string()
            } else {
                spec.persona_mode.to_string()
            },
            include_in_context: spec.include_in_context,
            source: if spec.source.is_empty() {
                "drawer".to_string()
            } else {
                spec.source.to_string()
            },
            legacy_msg_ids: Vec::new(),
            created_at: now,
            updated_at: now,
        };
        {
            let room = self.ensure_room_mut(meta);
            room.entries.push(entry.clone());
            room.updated_at = now;
        }
        self.save();
        entry
    }

    pub fn update_entry(
        &mut self,
        key: &str,
        id: &str,
        title: Option<&str>,
        question: Option<&str>,
        answer: Option<&str>,
        include_in_context: Option<bool>,
    ) -> Result<(OocStoredEntry, Vec<OocStoredEntry>, usize), String> {
        let room = self
            .disk
            .rooms
            .get_mut(key)
            .ok_or_else(|| "OOC 보관함을 찾을 수 없습니다.".to_string())?;
        let idx = room
            .entries
            .iter()
            .position(|e| e.id == id)
            .ok_or_else(|| "수정할 OOC 항목을 찾을 수 없습니다.".to_string())?;
        if let Some(q) = question {
            room.entries[idx].question = q.trim().to_string();
        }
        if let Some(a) = answer {
            room.entries[idx].answer = a.trim().to_string();
        }
        if let Some(t) = title {
            let trimmed = t.trim();
            room.entries[idx].title = if trimmed.is_empty() {
                build_ooc_auto_title(&room.entries[idx].question, &room.entries[idx].answer)
            } else {
                trimmed.to_string()
            };
        }
        if let Some(inc) = include_in_context {
            room.entries[idx].include_in_context = inc;
        }
        let now = now_ms();
        room.entries[idx].updated_at = now;
        room.updated_at = now;
        let entry = room.entries[idx].clone();
        let entries = room.entries.clone();
        let active_count = entries.iter().filter(|e| e.include_in_context).count();
        self.save();
        Ok((entry, entries, active_count))
    }

    pub fn toggle_entry(
        &mut self,
        key: &str,
        id: &str,
        include_in_context: Option<bool>,
    ) -> Result<(Vec<OocStoredEntry>, usize), String> {
        let room = self
            .disk
            .rooms
            .get_mut(key)
            .ok_or_else(|| "OOC 보관함을 찾을 수 없습니다.".to_string())?;
        let entry = room
            .entries
            .iter_mut()
            .find(|e| e.id == id)
            .ok_or_else(|| "OOC 항목을 찾을 수 없습니다.".to_string())?;
        entry.include_in_context = include_in_context.unwrap_or(!entry.include_in_context);
        let now = now_ms();
        entry.updated_at = now;
        room.updated_at = now;
        let entries = room.entries.clone();
        let active_count = entries.iter().filter(|e| e.include_in_context).count();
        self.save();
        Ok((entries, active_count))
    }

    pub fn toggle_all(
        &mut self,
        key: &str,
        include_in_context: bool,
    ) -> (Vec<OocStoredEntry>, usize) {
        let Some(room) = self.disk.rooms.get_mut(key) else {
            return (Vec::new(), 0);
        };
        let now = now_ms();
        for entry in &mut room.entries {
            entry.include_in_context = include_in_context;
            entry.updated_at = now;
        }
        room.updated_at = now;
        let entries = room.entries.clone();
        let active_count = entries.iter().filter(|e| e.include_in_context).count();
        self.save();
        (entries, active_count)
    }

    pub fn delete_entry(
        &mut self,
        key: &str,
        id: &str,
    ) -> Result<(Vec<OocStoredEntry>, usize), String> {
        let room = self
            .disk
            .rooms
            .get_mut(key)
            .ok_or_else(|| "OOC 보관함을 찾을 수 없습니다.".to_string())?;
        let before = room.entries.len();
        room.entries.retain(|e| e.id != id);
        if room.entries.len() == before {
            return Err("삭제할 OOC 항목을 찾을 수 없습니다.".into());
        }
        room.updated_at = now_ms();
        let entries = room.entries.clone();
        let active_count = entries.iter().filter(|e| e.include_in_context).count();
        self.save();
        Ok((entries, active_count))
    }

    pub fn migrate_legacy_turns(
        &mut self,
        meta: &OocRoomMeta,
        legacy_turns: &[OocThreadEntry],
        include_in_context: bool,
    ) -> (usize, Vec<OocStoredEntry>, usize) {
        let room = self.ensure_room_mut(meta);
        let mut existing_msg_ids = BTreeSet::new();
        let mut existing_text_keys = BTreeSet::new();
        for e in &room.entries {
            for mid in &e.legacy_msg_ids {
                if !mid.is_empty() {
                    existing_msg_ids.insert(mid.clone());
                }
            }
            existing_text_keys.insert(format!("{}::{}", e.question.trim(), e.answer.trim()));
        }

        let now = now_ms();
        let mut migrated_count = 0usize;
        for lt in legacy_turns {
            if lt.answer.trim().is_empty() {
                continue;
            }
            let mut msg_ids = Vec::new();
            if !lt.user_chat_id.is_empty() {
                msg_ids.push(lt.user_chat_id.clone());
            }
            if !lt.assistant_chat_id.is_empty() {
                msg_ids.push(lt.assistant_chat_id.clone());
            }
            let text_key = format!("{}::{}", lt.question.trim(), lt.answer.trim());
            let dup_by_id =
                !msg_ids.is_empty() && msg_ids.iter().any(|id| existing_msg_ids.contains(id));
            let dup_by_text = existing_text_keys.contains(&text_key);
            if dup_by_id || dup_by_text {
                continue;
            }
            let created_at = if lt.time > 0 { lt.time as u64 } else { now };
            room.entries.push(OocStoredEntry {
                id: new_uuid_v4(),
                title: build_ooc_auto_title(&lt.question, &lt.answer),
                question: lt.question.trim().to_string(),
                answer: lt.answer.trim().to_string(),
                persona_mode: "1".to_string(),
                include_in_context,
                source: "migrated".to_string(),
                legacy_msg_ids: msg_ids.clone(),
                created_at,
                updated_at: now,
            });
            for mid in msg_ids {
                existing_msg_ids.insert(mid);
            }
            existing_text_keys.insert(text_key);
            migrated_count += 1;
        }
        if migrated_count > 0 {
            room.updated_at = now_ms();
        }
        let entries = room.entries.clone();
        let active_count = entries.iter().filter(|e| e.include_in_context).count();
        if migrated_count > 0 {
            self.save();
        }
        (migrated_count, entries, active_count)
    }

    pub fn drop_chat(&mut self, cha_id: &str, chat_id: &str) -> bool {
        let key = make_chat_journal_key(cha_id, chat_id);
        if self.disk.rooms.remove(&key).is_some() {
            self.save();
            true
        } else {
            false
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct NewOocEntry<'a> {
    pub title: &'a str,
    pub question: &'a str,
    pub answer: &'a str,
    pub persona_mode: &'a str,
    pub include_in_context: bool,
    pub source: &'a str,
}
