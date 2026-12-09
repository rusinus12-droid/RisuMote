// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! ARAYA recoverable-chat extraction.

#[allow(unused_imports)]
use super::*;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ArayaRecoverableTurn {
    pub turn_idx: usize,
    pub id: String,
    pub created_at: u64,
    pub msg_chat_ids: Vec<String>,
    pub raw_u: String,
    pub raw_a: String,
}

#[derive(Debug, Clone)]
pub struct ArayaRecoverableChat {
    pub araya_chat_key: String,
    pub label: String,
    pub base_char_name: String,
    pub active_count: usize,
    pub dormant_count: usize,
    pub max_active_turn_idx: isize,
    pub first_recoverable_turn_idx: usize,
    pub last_recoverable_turn_idx: usize,
    pub updated_at: u64,
    pub turns: Vec<ArayaRecoverableTurn>,
}

pub(crate) fn normalize_araya_label_base(label: &str) -> String {
    let trimmed = label.trim();
    if let Some(pos) = trimmed.rfind(" #") {
        let suffix = &trimmed[pos + 2..];
        if !suffix.is_empty() && suffix.bytes().all(|b| b.is_ascii_digit()) {
            return trimmed[..pos].trim().to_string();
        }
    }
    trimmed.to_string()
}

pub fn extract_araya_recoverable_chats(storage_path: &Path) -> Vec<ArayaRecoverableChat> {
    let Ok(raw_str) = fs::read_to_string(storage_path) else {
        return Vec::new();
    };
    let Ok(parsed) = serde_json::from_str::<Value>(&raw_str) else {
        return Vec::new();
    };
    let Some(fps) = parsed
        .get("fallbackPluginStore")
        .and_then(Value::as_object)
        .or_else(|| parsed.as_object())
    else {
        return Vec::new();
    };

    let chats_meta: Map<String, Value> = match fps.get("araya:v1:chats") {
        Some(Value::String(s)) => serde_json::from_str(s).unwrap_or_default(),
        Some(Value::Object(m)) => m.clone(),
        _ => Map::new(),
    };

    let mut chat_keys: BTreeSet<String> = chats_meta.keys().cloned().collect();
    for k in fps.keys() {
        if let Some(rest) = k.strip_prefix("araya:v1:c:") {
            if let Some(ck) = rest.strip_suffix(":manifest") {
                if !ck.contains(':') && !ck.is_empty() {
                    chat_keys.insert(ck.to_string());
                }
            }
        }
    }

    let mut results = Vec::new();
    for chat_key in chat_keys {
        let manifest_key = format!("araya:v1:c:{chat_key}:manifest");
        let manifest: Value = match fps.get(&manifest_key) {
            Some(Value::String(s)) => match serde_json::from_str(s) {
                Ok(v) => v,
                Err(_) => continue,
            },
            Some(v @ Value::Object(_)) => v.clone(),
            _ => continue,
        };
        let Some(m_obj) = manifest.as_object() else {
            continue;
        };
        let live_chain_set: BTreeSet<String> = m_obj
            .get("activeChain")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(|v| v.as_str().map(ToString::to_string))
                    .collect()
            })
            .unwrap_or_default();
        let mut active_set = live_chain_set.clone();
        if let Some(inh) = m_obj.get("inheritedIds").and_then(Value::as_array) {
            for v in inh {
                if let Some(s) = v.as_str() {
                    active_set.insert(s.to_string());
                }
            }
        }
        let chunk_ids = m_obj
            .get("chunkIds")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();

        let mut all_records: Vec<Value> = Vec::new();
        for cid_val in chunk_ids {
            let cid = match cid_val {
                Value::String(s) => s,
                Value::Number(n) => n.to_string(),
                _ => continue,
            };
            let chunk_key = format!("araya:v1:c:{chat_key}:chunk:{cid}");
            let chunk_val: Value = match fps.get(&chunk_key) {
                Some(Value::String(s)) => match serde_json::from_str(s) {
                    Ok(v) => v,
                    Err(_) => continue,
                },
                Some(v) => v.clone(),
                None => continue,
            };
            let recs: Vec<Value> = if let Some(a) = chunk_val.as_array() {
                a.clone()
            } else if let Some(recs_val) = chunk_val.get("records") {
                if let Some(a) = recs_val.as_array() {
                    a.clone()
                } else if let Some(m) = recs_val.as_object() {
                    m.values().cloned().collect()
                } else {
                    Vec::new()
                }
            } else if let Some(m) = chunk_val.as_object() {
                m.values().cloned().collect()
            } else {
                Vec::new()
            };
            for r in recs {
                if r.is_object()
                    && r.get("id")
                        .and_then(Value::as_str)
                        .is_some_and(|s| !s.is_empty())
                {
                    all_records.push(r);
                }
            }
        }
        if all_records.is_empty() {
            continue;
        }

        let mut max_active_turn_idx = -1isize;
        let mut live_root_created_at = 0u64;
        let mut live_max_created_at = 0u64;
        let mut dormant_count = 0usize;
        for r in &all_records {
            let rid = r.get("id").and_then(Value::as_str).unwrap_or("");
            let t_idx = r.get("turnIdx").and_then(Value::as_i64);
            let c_at = r.get("createdAt").and_then(Value::as_u64).unwrap_or(0);
            if live_chain_set.contains(rid) {
                if let Some(ti) = t_idx {
                    max_active_turn_idx = max_active_turn_idx.max(ti as isize);
                }
                if c_at > 0 && (live_root_created_at == 0 || c_at < live_root_created_at) {
                    live_root_created_at = c_at;
                }
                if c_at > live_max_created_at {
                    live_max_created_at = c_at;
                }
            } else if !active_set.contains(rid) {
                dormant_count += 1;
            }
        }

        struct Cand {
            order: usize,
            turn: ArayaRecoverableTurn,
        }
        let mut latest_by_turn: BTreeMap<usize, Cand> = BTreeMap::new();
        for (order, r) in all_records.iter().enumerate() {
            let rid = r.get("id").and_then(Value::as_str).unwrap_or("");
            if active_set.contains(rid) {
                continue;
            }
            if r.get("origin").and_then(Value::as_str) == Some("inherited") {
                continue;
            }
            let Some(t_idx_i64) = r.get("turnIdx").and_then(Value::as_i64) else {
                continue;
            };
            if t_idx_i64 < 0 || (t_idx_i64 as isize) <= max_active_turn_idx {
                continue;
            }
            let t_idx = t_idx_i64 as usize;
            let raw_u = r
                .get("rawU")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let raw_a = r
                .get("rawA")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            if raw_u.is_empty() && raw_a.is_empty() {
                continue;
            }
            let created_at = r.get("createdAt").and_then(Value::as_u64).unwrap_or(0);
            if (live_root_created_at > 0 && created_at > 0 && created_at < live_root_created_at)
                || (live_max_created_at > 0 && created_at > 0 && created_at < live_max_created_at)
            {
                continue;
            }
            let msg_chat_ids = r
                .get("msgChatIds")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .map(|x| x.as_str().unwrap_or("").to_string())
                        .collect()
                })
                .unwrap_or_default();

            let replace = match latest_by_turn.get(&t_idx) {
                None => true,
                Some(prev) => {
                    created_at > prev.turn.created_at
                        || (created_at == prev.turn.created_at && order > prev.order)
                }
            };
            if replace {
                latest_by_turn.insert(
                    t_idx,
                    Cand {
                        order,
                        turn: ArayaRecoverableTurn {
                            turn_idx: t_idx,
                            id: rid.to_string(),
                            created_at,
                            msg_chat_ids,
                            raw_u,
                            raw_a,
                        },
                    },
                );
            }
        }
        if latest_by_turn.is_empty() {
            continue;
        }

        let turns: Vec<ArayaRecoverableTurn> =
            latest_by_turn.into_values().map(|c| c.turn).collect();
        let meta_entry = chats_meta.get(&chat_key);
        let label = meta_entry
            .and_then(|m| m.get("label"))
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .unwrap_or(chat_key.as_str())
            .to_string();
        let updated_at = meta_entry
            .and_then(|m| m.get("updatedAt"))
            .and_then(Value::as_u64)
            .or_else(|| m_obj.get("updatedAt").and_then(Value::as_u64))
            .unwrap_or(0);
        let first_idx = turns[0].turn_idx;
        let last_idx = turns[turns.len() - 1].turn_idx;

        results.push(ArayaRecoverableChat {
            araya_chat_key: chat_key,
            base_char_name: normalize_araya_label_base(&label),
            label,
            active_count: live_chain_set.len(),
            dormant_count,
            max_active_turn_idx,
            first_recoverable_turn_idx: first_idx,
            last_recoverable_turn_idx: last_idx,
            updated_at,
            turns,
        });
    }

    results.sort_by_key(|a| std::cmp::Reverse(a.updated_at));
    results
}
