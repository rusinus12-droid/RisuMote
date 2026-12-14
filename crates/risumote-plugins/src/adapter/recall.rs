// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! Plugin runtime recall summaries.

#[allow(unused_imports)]
use super::*;

impl PluginAdapter {
    // ---- Runtime Recall ----
    pub(crate) fn pick_primary_recall_index(reversed_history: &[Value]) -> isize {
        if reversed_history.is_empty() {
            return -1;
        }
        if let Some(idx) = reversed_history.iter().position(|h| {
            h.get("matchesCurrentChat").and_then(Value::as_bool) == Some(true)
                && h.get("totalInjectedChars")
                    .and_then(Value::as_u64)
                    .unwrap_or(0)
                    > 0
        }) {
            return idx as isize;
        }
        if let Some(idx) = reversed_history
            .iter()
            .position(|h| h.get("matchesCurrentChat").and_then(Value::as_bool) == Some(true))
        {
            return idx as isize;
        }
        if let Some(idx) = reversed_history.iter().position(|h| {
            h.get("totalInjectedChars")
                .and_then(Value::as_u64)
                .unwrap_or(0)
                > 0
        }) {
            return idx as isize;
        }
        0
    }

    pub async fn get_plugin_runtime_recall(&self, plugin_name: &str, chat_uuid: &str) -> Value {
        let target = plugin_name.trim();
        let target_chat_uuid = chat_uuid.trim();
        if !target.is_empty() {
            let disp = self.get_plugin_display_name(target).await;
            let st = self.storage.lock().unwrap_or_else(|e| e.into_inner());
            let rec = st
                .runtime_ledger
                .get(target)
                .cloned()
                .unwrap_or_else(|| RuntimeLedgerRecord::new(target));
            let dirty_count = st.dirty_store_ops.len();
            drop(st);

            let history: Vec<Value> = rec
                .history
                .iter()
                .rev()
                .map(|item| {
                    let mut copy = item.clone();
                    if let Some(obj) = copy.as_object_mut() {
                        let block_stats = obj
                            .get("injectedBlocks")
                            .and_then(Value::as_array)
                            .filter(|blocks| !blocks.is_empty())
                            .map(|blocks| {
                                let total_c: usize = blocks
                                    .iter()
                                    .map(|b| {
                                        b.get("addedChars")
                                            .and_then(Value::as_u64)
                                            .map(|n| n as usize)
                                            .unwrap_or_else(|| {
                                                b.get("text")
                                                    .and_then(Value::as_str)
                                                    .map(|s| s.chars().count())
                                                    .unwrap_or(0)
                                            })
                                    })
                                    .sum();
                                (blocks.len(), total_c)
                            });
                        if let Some((cnt, total_c)) = block_stats {
                            obj.insert("injectedCount".into(), json!(cnt));
                            obj.insert("totalInjectedChars".into(), json!(total_c));
                        }
                        let matches = !target_chat_uuid.is_empty()
                            && obj.get("chatUuid").and_then(Value::as_str)
                                == Some(target_chat_uuid);
                        obj.insert("matchesCurrentChat".into(), Value::Bool(matches));
                    }
                    copy
                })
                .collect();
            let rec_idx = Self::pick_primary_recall_index(&history);
            return json!({
                "pluginName": rec.plugin_name,
                "displayName": disp,
                "beforeRequestRuns": rec.before_request_runs,
                "bodyIntercepterRuns": rec.body_intercepter_runs,
                "afterRequestRuns": rec.after_request_runs,
                "outputRuns": rec.output_runs,
                "storageReads": rec.storage_reads,
                "storageWrites": rec.storage_writes,
                "storageErrors": rec.storage_errors,
                "lastBeforeRequestAt": rec.last_before_request_at,
                "lastBodyIntercepterAt": rec.last_body_intercepter_at,
                "lastAfterRequestAt": rec.last_after_request_at,
                "lastOutputAt": rec.last_output_at,
                "lastStorageWriteAt": rec.last_storage_write_at,
                "lastStorageError": rec.last_storage_error,
                "recentStorageKeys": rec.recent_storage_keys,
                "pendingDirtyCount": dirty_count,
                "lastAfterRequest": rec.last_after_request,
                "lastOutput": rec.last_output,
                "recommendedIndex": rec_idx,
                "history": history,
            });
        }

        let cfg_map = self.host.get_backend_plugins_config().await;
        let known_names: Vec<(String, String)> = {
            let reg = self.registry.read().await;
            Self::all_known_entries_from_reg(&reg)
                .into_iter()
                .filter(|e| Self::is_entry_enabled(&reg, e, &cfg_map))
                .map(|e| (e.name, e.display_name))
                .collect()
        };

        let mut names_map: HashMap<String, String> = known_names.into_iter().collect();
        let st = self.storage.lock().unwrap_or_else(|e| e.into_inner());
        for k in st.runtime_ledger.keys() {
            names_map.entry(k.clone()).or_insert_with(|| k.clone());
        }
        let mut names: Vec<String> = names_map.keys().cloned().collect();
        names.sort();

        let mut list = Vec::new();
        for name in names {
            let disp = names_map
                .get(&name)
                .cloned()
                .unwrap_or_else(|| name.clone());
            let rec = st.runtime_ledger.get(&name);
            let rev_hist: Vec<Value> = rec
                .map(|r| {
                    r.history
                        .iter()
                        .rev()
                        .map(|item| {
                            let mut c = item.clone();
                            if let Some(o) = c.as_object_mut() {
                                let matches = !target_chat_uuid.is_empty()
                                    && o.get("chatUuid").and_then(Value::as_str)
                                        == Some(target_chat_uuid);
                                o.insert("matchesCurrentChat".into(), Value::Bool(matches));
                            }
                            c
                        })
                        .collect()
                })
                .unwrap_or_default();
            let pick_idx = Self::pick_primary_recall_index(&rev_hist);
            let primary = if pick_idx >= 0 {
                rev_hist.get(pick_idx as usize)
            } else {
                None
            };
            let primary_blocks = primary
                .and_then(|p| p.get("injectedBlocks"))
                .and_then(Value::as_array);
            let primary_count = match primary_blocks {
                Some(arr) if !arr.is_empty() => arr.len(),
                _ => primary
                    .and_then(|p| p.get("injectedCount"))
                    .and_then(Value::as_u64)
                    .unwrap_or(0) as usize,
            };
            let primary_chars = match primary_blocks {
                Some(arr) if !arr.is_empty() => arr
                    .iter()
                    .map(|b| {
                        b.get("addedChars")
                            .and_then(Value::as_u64)
                            .map(|n| n as usize)
                            .unwrap_or_else(|| {
                                b.get("text")
                                    .and_then(Value::as_str)
                                    .map(|s| s.chars().count())
                                    .unwrap_or(0)
                            })
                    })
                    .sum(),
                _ => primary
                    .and_then(|p| p.get("totalInjectedChars"))
                    .and_then(Value::as_u64)
                    .unwrap_or(0) as usize,
            };
            list.push(json!({
                "pluginName": name,
                "displayName": disp,
                "beforeRequestRuns": rec.map(|r| r.before_request_runs).unwrap_or(0),
                "bodyIntercepterRuns": rec.map(|r| r.body_intercepter_runs).unwrap_or(0),
                "afterRequestRuns": rec.map(|r| r.after_request_runs).unwrap_or(0),
                "outputRuns": rec.map(|r| r.output_runs).unwrap_or(0),
                "storageReads": rec.map(|r| r.storage_reads).unwrap_or(0),
                "storageWrites": rec.map(|r| r.storage_writes).unwrap_or(0),
                "storageErrors": rec.map(|r| r.storage_errors).unwrap_or(0),
                "lastBeforeRequestAt": rec.map(|r| r.last_before_request_at).unwrap_or(0),
                "lastBodyIntercepterAt": rec.map(|r| r.last_body_intercepter_at).unwrap_or(0),
                "lastAfterRequestAt": rec.map(|r| r.last_after_request_at).unwrap_or(0),
                "lastOutputAt": rec.map(|r| r.last_output_at).unwrap_or(0),
                "lastStorageWriteAt": rec.map(|r| r.last_storage_write_at).unwrap_or(0),
                "lastStorageError": rec.map(|r| r.last_storage_error.as_str()).unwrap_or(""),
                "recentStorageKeys": rec.map(|r| r.recent_storage_keys.clone()).unwrap_or_default(),
                "latestInjectedCount": primary_count,
                "latestInjectedChars": primary_chars,
                "latestChatUuid": primary.and_then(|p| p.get("chatUuid")).and_then(Value::as_str).unwrap_or(""),
                "matchesCurrentChat": primary.and_then(|p| p.get("matchesCurrentChat")).and_then(Value::as_bool).unwrap_or(false),
            }));
        }
        Value::Array(list)
    }
}
