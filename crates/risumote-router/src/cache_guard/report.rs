// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt

use std::collections::{HashMap, HashSet, VecDeque};

use serde_json::{json, Value};

use super::classify::{detect_auxiliary_or_sub_request, DetectAuxInput};
use super::diff::compute_prefix_diff;
use super::lanes::{build_lane_signature, find_matching_main_lane_idx, Lane, LaneTurn};
use super::pricing::{cg_estimate_turn_cost, cg_get_min_cache_tokens_for_model, round1, round6};
use super::segments::{build_segment_map, cg_extract_request_segments};
use crate::logs::RequestLogEntry;

const STRUCTURAL_BREAK_MATCH_PCT: f64 = 98.0;

pub fn build_cache_guard_session_summary(logs: &VecDeque<RequestLogEntry>) -> Value {
    let total_requests = logs.len();
    let mut narrative_count = 0usize;
    let mut excluded_count = 0usize;
    let mut broken_count = 0usize;
    let mut intact_count = 0usize;
    let mut baseline_count = 0usize;
    let mut total_prompt_tokens = 0u64;
    let mut total_cached_tokens = 0u64;
    let mut reported_prompt_tokens = 0u64;
    let mut total_savings_usd = 0.0f64;
    let mut estimated_loss_usd = 0.0f64;
    let mut lane_ids = HashSet::new();
    let mut lane_order = Vec::new();
    let mut lane_stats: HashMap<String, Value> = HashMap::new();

    for item in logs {
        let Some(cg) = item.cache_guard.as_ref().and_then(|v| v.as_object()) else {
            continue;
        };
        if !cg
            .get("eligible")
            .and_then(|v| v.as_bool())
            .unwrap_or(false)
        {
            excluded_count += 1;
            continue;
        }
        narrative_count += 1;
        let lane_id = cg
            .get("laneId")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        if lane_ids.insert(lane_id.clone()) {
            lane_order.push(lane_id.clone());
            lane_stats.insert(
                lane_id.clone(),
                json!({
                    "laneId": lane_id,
                    "laneLabel": cg.get("laneLabel").and_then(|v| v.as_str()).unwrap_or(""),
                    "namespace": cg.get("namespace").and_then(|v| v.as_str()).unwrap_or(""),
                    "turns": 0u64,
                    "broken": 0u64,
                    "sysPreview": cg.get("lanePreview").and_then(|v| v.as_str()).unwrap_or(""),
                }),
            );
        }
        let verdict = cg.get("verdict").and_then(|v| v.as_str()).unwrap_or("");
        let cache_broken = cg
            .get("cacheBroken")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        if let Some(ls) = lane_stats.get_mut(&lane_id).and_then(|v| v.as_object_mut()) {
            let t = ls.get("turns").and_then(|v| v.as_u64()).unwrap_or(0) + 1;
            ls.insert("turns".into(), json!(t));
            if verdict != "baseline" && cache_broken {
                let b = ls.get("broken").and_then(|v| v.as_u64()).unwrap_or(0) + 1;
                ls.insert("broken".into(), json!(b));
            }
        }
        if verdict == "baseline" {
            baseline_count += 1;
        } else if cache_broken {
            broken_count += 1;
        } else {
            intact_count += 1;
        }

        let pt = cg.get("promptTokens").and_then(|v| v.as_u64()).unwrap_or(0);
        let ct = cg.get("cachedTokens").and_then(|v| v.as_u64()).unwrap_or(0);
        total_prompt_tokens += pt;
        if cg.get("serverHitPct").is_some_and(|v| !v.is_null()) {
            reported_prompt_tokens += pt;
            total_cached_tokens += ct;
        }
        if let Some(sav) = cg
            .get("cost")
            .and_then(|c| c.get("cacheSavingsUsd"))
            .and_then(|v| v.as_f64())
        {
            total_savings_usd += sav;
        }
        if cache_broken {
            if let Some(loss) = cg
                .get("prevCost")
                .and_then(|c| c.get("cacheSavingsUsd"))
                .and_then(|v| v.as_f64())
            {
                estimated_loss_usd += loss;
            }
        }
    }

    let avg_server_hit_pct = if reported_prompt_tokens > 0 {
        Some(round1(
            (total_cached_tokens as f64 / reported_prompt_tokens as f64) * 100.0,
        ))
    } else {
        None
    };

    let lanes: Vec<Value> = lane_order
        .into_iter()
        .filter_map(|id| lane_stats.remove(&id))
        .collect();

    json!({
        "totalRequests": total_requests,
        "narrativeCount": narrative_count,
        "excludedCount": excluded_count,
        "laneCount": lane_ids.len(),
        "baselineCount": baseline_count,
        "intactCount": intact_count,
        "brokenCount": broken_count,
        "avgServerHitPct": avg_server_hit_pct,
        "totalPromptTokens": total_prompt_tokens,
        "totalCachedTokens": total_cached_tokens,
        "totalSavingsUsd": round6(total_savings_usd),
        "estimatedLossUsd": round6(estimated_loss_usd),
        "lanes": lanes,
    })
}

pub fn recompute_request_logs_cache_guard(
    logs: &mut VecDeque<RequestLogEntry>,
    lore_entries: &[Value],
) -> Value {
    let mut lanes: Vec<Lane> = Vec::new();
    let mut next_lane_seq = 0usize;

    // logs is newest-first -> iterate oldest-first
    for item in logs.iter_mut().rev() {
        let parsed_body: Option<Value> = if item.raw_body_obj.is_some() {
            item.raw_body_obj.clone()
        } else if !item.request_json.is_empty() {
            serde_json::from_str(&item.request_json).ok()
        } else {
            None
        };
        let fallback_msgs: Vec<Value> = item
            .messages
            .iter()
            .map(|m| json!({ "role": m.role, "content": m.content }))
            .collect();
        let seg_info =
            cg_extract_request_segments(parsed_body.as_ref(), &fallback_msgs, &item.provider_type);
        let cls = detect_auxiliary_or_sub_request(DetectAuxInput {
            source: &item.source,
            endpoint: &item.endpoint,
            ok: item.ok,
            status: item.status,
            raw_body: parsed_body.as_ref(),
            segments: &seg_info.segments,
            remote_prompt: item.remote_prompt,
            preset_name: &item.preset_name,
        });

        if !cls.eligible {
            item.cache_guard = Some(json!({
                "eligible": false,
                "excludedReason": cls.excluded_reason,
                "excludedLabel": cls.excluded_label,
            }));
            continue;
        }

        let est_prompt_tokens: u64 = seg_info.segments.iter().map(|s| s.tokens as u64).sum();
        let prompt_tokens = if item.usage.prompt_tokens > 0 {
            item.usage.prompt_tokens
        } else {
            est_prompt_tokens
        };
        let cached_tokens = item.usage.cached_tokens;
        let cache_creation_tokens = item.usage.cache_creation_tokens;
        let cache_reported =
            item.usage.cache_reported || cached_tokens > 0 || cache_creation_tokens > 0;
        let server_hit_pct = if cache_reported && prompt_tokens > 0 {
            Some(round1(
                (cached_tokens.min(prompt_tokens) as f64 / prompt_tokens as f64) * 100.0,
            ))
        } else {
            None
        };
        let min_cache_tokens = cg_get_min_cache_tokens_for_model(&item.model);
        let below_min_cache_tokens = prompt_tokens > 0 && prompt_tokens < min_cache_tokens;

        let sig = build_lane_signature(item, &seg_info, &cls);
        let lane_idx = if let Some(idx) = find_matching_main_lane_idx(&lanes, &sig) {
            let lane = &mut lanes[idx];
            for h in &sig.conv_seg_hashes {
                lane.recent_conv_hash_set.insert(h.clone());
            }
            if lane.system_hash == "none" && sig.system_hash != "none" {
                lane.system_hash = sig.system_hash.clone();
            }
            if lane.sys_anchor_512.is_empty() && !sig.sys_anchor_512.is_empty() {
                lane.sys_anchor_512 = sig.sys_anchor_512.clone();
            }
            if lane.sys_anchor_2048.is_empty() && !sig.sys_anchor_2048.is_empty() {
                lane.sys_anchor_2048 = sig.sys_anchor_2048.clone();
            }
            if !lane.is_remote_prompt && sig.is_remote_prompt {
                lane.is_remote_prompt = true;
            }
            if lane.preset_name.is_empty() && !sig.preset_name.is_empty() {
                lane.preset_name = sig.preset_name.clone();
            }
            if lane.char_name.is_empty() && !sig.char_name.is_empty() {
                lane.char_name = sig.char_name.clone();
                lane.lane_label = format!("그룹 #{} · {}", lane.lane_number, sig.char_name);
            }
            idx
        } else {
            next_lane_seq += 1;
            let lane_label = if sig.char_name.is_empty() {
                format!("그룹 #{next_lane_seq}")
            } else {
                format!("그룹 #{next_lane_seq} · {}", sig.char_name)
            };
            lanes.push(Lane {
                lane_id: format!("{}-lane-{next_lane_seq}", sig.namespace),
                lane_number: next_lane_seq,
                lane_label,
                namespace: sig.namespace.clone(),
                chat_scope_key: sig.chat_scope_key.clone(),
                char_name: sig.char_name.clone(),
                is_remote_prompt: sig.is_remote_prompt,
                preset_name: sig.preset_name.clone(),
                system_hash: sig.system_hash.clone(),
                sys_head_hash: sig.sys_head_hash.clone(),
                sys_mid_hash: sig.sys_mid_hash.clone(),
                sys_tail_hash: sig.sys_tail_hash.clone(),
                sys_anchor_512: sig.sys_anchor_512.clone(),
                sys_anchor_2048: sig.sys_anchor_2048.clone(),
                sys_preview: sig.sys_preview.clone(),
                recent_conv_hash_set: sig.conv_seg_hashes.iter().cloned().collect(),
                last_turn_seq: 0,
                turns: Vec::new(),
            });
            lanes.len() - 1
        };

        let lane = &mut lanes[lane_idx];
        let turn_index = lane.turns.len() + 1;
        lane.last_turn_seq += 1;
        let cost = cg_estimate_turn_cost(
            &item.model,
            prompt_tokens,
            item.usage.completion_tokens,
            cached_tokens,
            cache_creation_tokens,
        );

        let cg_val = if let Some(prev_turn) = lane.turns.last() {
            let diff = compute_prefix_diff(
                &prev_turn.model,
                &prev_turn.segments,
                prev_turn.last_cache_breakpoint_seg_idx,
                &item.model,
                &seg_info.segments,
                seg_info.last_cache_breakpoint_seg_idx,
                lore_entries,
            );
            let structural_break = diff.cause_code == "model_changed"
                || (diff.prefix_match_pct < STRUCTURAL_BREAK_MATCH_PCT
                    && !diff.after_breakpoint
                    && !diff.tail_shift_only);
            let server_miss_on_intact = !structural_break
                && !below_min_cache_tokens
                && cache_reported
                && cached_tokens == 0
                && (prev_turn.cached_tokens > 0
                    || prev_turn.cache_creation_tokens > 0
                    || (server_hit_pct == Some(0.0)
                        && prev_turn.prompt_tokens >= min_cache_tokens));
            let cache_broken = structural_break || server_miss_on_intact;

            let mut verdict = "ok";
            let mut verdict_label = "캐시 유지".to_string();
            let mut cause_code = diff.cause_code.clone();
            let mut cause_label = diff.cause_label.clone();
            if cache_broken {
                verdict = "broken";
                verdict_label = "캐시 깨짐".to_string();
                if server_miss_on_intact && !structural_break {
                    cause_code = "server_cache_miss".to_string();
                    cause_label = "프리픽스 동일하나 서버 KV 캐시 미스 (TTL 만료 또는 라우팅 변경)"
                        .to_string();
                }
            } else if let Some(hit) = server_hit_pct.filter(|&h| h > 0.0) {
                verdict_label = format!("캐시 적중 {hit}%");
            }

            json!({
                "eligible": true,
                "namespace": sig.namespace,
                "isRemotePrompt": sig.is_remote_prompt || lane.is_remote_prompt,
                "mainNarrativeKind": sig.main_narrative_kind,
                "presetName": if !sig.preset_name.is_empty() { &sig.preset_name } else { &lane.preset_name },
                "charName": if !sig.char_name.is_empty() { &sig.char_name } else { &lane.char_name },
                "laneId": lane.lane_id,
                "laneNumber": lane.lane_number,
                "laneLabel": lane.lane_label,
                "lanePreview": lane.sys_preview,
                "turnIndex": turn_index,
                "prevLogId": prev_turn.log_id,
                "verdict": verdict,
                "verdictLabel": verdict_label,
                "cacheBroken": cache_broken,
                "prefixMatchPct": diff.prefix_match_pct,
                "serverHitPct": server_hit_pct,
                "cachedTokens": cached_tokens,
                "cacheCreationTokens": cache_creation_tokens,
                "promptTokens": prompt_tokens,
                "minCacheTokens": min_cache_tokens,
                "belowMinCacheTokens": below_min_cache_tokens,
                "causeCode": cause_code,
                "causeLabel": cause_label,
                "afterBreakpoint": diff.after_breakpoint,
                "tailShiftOnly": diff.tail_shift_only,
                "culpritLorebook": diff.culprit_lorebook,
                "firstDiff": diff.first_diff,
                "segmentMap": diff.segment_map,
                "cost": cost,
                "prevCost": prev_turn.cost,
            })
        } else {
            json!({
                "eligible": true,
                "namespace": sig.namespace,
                "isRemotePrompt": sig.is_remote_prompt || lane.is_remote_prompt,
                "mainNarrativeKind": sig.main_narrative_kind,
                "presetName": if !sig.preset_name.is_empty() { &sig.preset_name } else { &lane.preset_name },
                "charName": if !sig.char_name.is_empty() { &sig.char_name } else { &lane.char_name },
                "laneId": lane.lane_id,
                "laneNumber": lane.lane_number,
                "laneLabel": lane.lane_label,
                "lanePreview": lane.sys_preview,
                "turnIndex": turn_index,
                "prevLogId": Value::Null,
                "verdict": "baseline",
                "verdictLabel": "기준선 (첫 턴)",
                "cacheBroken": false,
                "prefixMatchPct": Value::Null,
                "serverHitPct": server_hit_pct,
                "cachedTokens": cached_tokens,
                "cacheCreationTokens": cache_creation_tokens,
                "promptTokens": prompt_tokens,
                "minCacheTokens": min_cache_tokens,
                "belowMinCacheTokens": below_min_cache_tokens,
                "causeCode": "baseline",
                "causeLabel": if sig.is_remote_prompt || lane.is_remote_prompt {
                    "원격 프롬프트 메인 서사 그룹의 첫 턴입니다."
                } else {
                    "그룹의 첫 서사 요청입니다."
                },
                "afterBreakpoint": false,
                "tailShiftOnly": false,
                "culpritLorebook": Value::Null,
                "firstDiff": Value::Null,
                "segmentMap": build_segment_map(&seg_info.segments, -1),
                "cost": cost,
                "prevCost": Value::Null,
            })
        };

        item.cache_guard = Some(cg_val);
        lane.turns.push(LaneTurn {
            log_id: item.id.clone(),
            model: item.model.clone(),
            segments: seg_info.segments,
            last_cache_breakpoint_seg_idx: seg_info.last_cache_breakpoint_seg_idx,
            prompt_tokens,
            cached_tokens,
            cache_creation_tokens,
            cost,
        });
    }

    build_cache_guard_session_summary(logs)
}

pub fn summarize_cache_guard_for_list(cg: Option<&Value>) -> Value {
    let Some(obj) = cg.and_then(|v| v.as_object()) else {
        return Value::Null;
    };
    if !obj
        .get("eligible")
        .and_then(|v| v.as_bool())
        .unwrap_or(false)
    {
        return json!({
            "eligible": false,
            "excludedReason": obj.get("excludedReason").and_then(|v| v.as_str()).unwrap_or(""),
            "excludedLabel": obj.get("excludedLabel").and_then(|v| v.as_str()).unwrap_or(""),
        });
    }
    json!({
        "eligible": true,
        "namespace": obj.get("namespace").cloned().unwrap_or(Value::Null),
        "isRemotePrompt": obj.get("isRemotePrompt").and_then(|v| v.as_bool()).unwrap_or(false),
        "mainNarrativeKind": obj.get("mainNarrativeKind").and_then(|v| v.as_str()).unwrap_or(""),
        "presetName": obj.get("presetName").and_then(|v| v.as_str()).unwrap_or(""),
        "charName": obj.get("charName").and_then(|v| v.as_str()).unwrap_or(""),
        "laneId": obj.get("laneId").cloned().unwrap_or(Value::Null),
        "laneNumber": obj.get("laneNumber").cloned().unwrap_or(Value::Null),
        "laneLabel": obj.get("laneLabel").cloned().unwrap_or(Value::Null),
        "turnIndex": obj.get("turnIndex").cloned().unwrap_or(Value::Null),
        "prevLogId": obj.get("prevLogId").cloned().unwrap_or(Value::Null),
        "verdict": obj.get("verdict").cloned().unwrap_or(Value::Null),
        "verdictLabel": obj.get("verdictLabel").cloned().unwrap_or(Value::Null),
        "cacheBroken": obj.get("cacheBroken").and_then(|v| v.as_bool()).unwrap_or(false),
        "prefixMatchPct": obj.get("prefixMatchPct").cloned().unwrap_or(Value::Null),
        "serverHitPct": obj.get("serverHitPct").cloned().unwrap_or(Value::Null),
        "cachedTokens": obj.get("cachedTokens").cloned().unwrap_or(Value::Null),
        "promptTokens": obj.get("promptTokens").cloned().unwrap_or(Value::Null),
        "belowMinCacheTokens": obj.get("belowMinCacheTokens").and_then(|v| v.as_bool()).unwrap_or(false),
        "causeCode": obj.get("causeCode").cloned().unwrap_or(Value::Null),
        "causeLabel": obj.get("causeLabel").cloned().unwrap_or(Value::Null),
        "cost": obj.get("cost").cloned().unwrap_or(Value::Null),
    })
}
