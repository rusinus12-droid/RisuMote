// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt

use std::collections::HashSet;

use super::classify::RequestClassification;
use super::hashing::{cg_fnv1a_hex, cg_sample_hash, utf16_slice, utf16_suffix};
use super::pricing::TurnCost;
use super::segments::{ExtractedSegments, RequestSegment};
use crate::logs::RequestLogEntry;

const SYS_PREVIEW_CHARS: usize = 80;
const ANCHOR_512_UNITS: usize = 512;
const ANCHOR_256_UNITS: usize = 256;
const ANCHOR_2048_UNITS: usize = 2048;
const CONV_FIRST_ANCHOR_UNITS: usize = 48;
const MIN_CONV_ANCHOR_LEN: usize = 24;
const MIN_CONV_HIST_LEN: usize = 80;

const SCORE_SCOPE_KEY_EXACT: u32 = 120;
const SCORE_SYS_EXACT: u32 = 100;
const SCORE_ANCHOR_2048: u32 = 90;
const SCORE_ANCHOR_512: u32 = 80;
const SCORE_PARTIAL_HITS: u32 = 75;
const SCORE_CONV_OVERLAP_BASE: u32 = 60;
const SCORE_CONV_OVERLAP_BONUS_CAP: u32 = 20;

#[derive(Debug, Clone)]
pub struct LaneSignature {
    pub namespace: String,
    pub chat_scope_key: String,
    pub char_name: String,
    pub is_remote_prompt: bool,
    pub preset_name: String,
    pub main_narrative_kind: String,
    pub system_hash: String,
    pub sys_head_hash: String,
    pub sys_mid_hash: String,
    pub sys_tail_hash: String,
    pub sys_anchor_512: String,
    pub sys_anchor_2048: String,
    pub conv_seg_hashes: Vec<String>,
    pub substantial_conv_hashes: Vec<String>,
    pub sys_preview: String,
}

pub fn build_lane_signature(
    entry: &RequestLogEntry,
    seg_info: &ExtractedSegments,
    cls: &RequestClassification,
) -> LaneSignature {
    let namespace = if entry.source == "proxy" {
        "proxy".to_string()
    } else {
        "direct".to_string()
    };
    let sys_all: String = seg_info
        .segments
        .iter()
        .filter(|s| s.kind == "system")
        .map(|s| s.text.as_str())
        .collect::<Vec<_>>()
        .join("\n\n");
    let sys_units_len = sys_all.encode_utf16().count();
    let system_hash = if sys_all.is_empty() {
        "none".to_string()
    } else {
        cg_fnv1a_hex(&sys_all)
    };
    let sys_head_hash = if sys_all.is_empty() {
        String::new()
    } else {
        cg_sample_hash(&utf16_slice(&sys_all, 0, ANCHOR_512_UNITS))
    };
    let mid_start = if sys_units_len > ANCHOR_512_UNITS {
        (sys_units_len / 2).saturating_sub(ANCHOR_256_UNITS)
    } else {
        0
    };
    let sys_mid_hash = if sys_units_len > ANCHOR_512_UNITS {
        cg_sample_hash(&utf16_slice(&sys_all, mid_start, ANCHOR_512_UNITS))
    } else {
        String::new()
    };
    let sys_tail_hash = if sys_units_len > ANCHOR_256_UNITS {
        cg_sample_hash(&utf16_suffix(&sys_all, ANCHOR_512_UNITS))
    } else {
        String::new()
    };
    let sys_anchor_512 = if sys_units_len >= CONV_FIRST_ANCHOR_UNITS {
        cg_fnv1a_hex(&utf16_slice(&sys_all, 0, ANCHOR_512_UNITS))
    } else {
        String::new()
    };
    let sys_anchor_2048 = if sys_units_len >= ANCHOR_256_UNITS {
        cg_fnv1a_hex(&utf16_slice(&sys_all, 0, ANCHOR_2048_UNITS))
    } else {
        String::new()
    };

    let conv_seg_hashes: Vec<String> = seg_info
        .segments
        .iter()
        .filter(|s| s.kind == "chat" && s.len >= MIN_CONV_ANCHOR_LEN)
        .map(|s| s.exact_hash.clone())
        .collect();
    let substantial_conv_hashes: Vec<String> = seg_info
        .segments
        .iter()
        .filter(|s| s.kind == "chat" && s.len >= MIN_CONV_HIST_LEN)
        .map(|s| s.exact_hash.clone())
        .collect();
    let sys_preview: String = sys_all
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(SYS_PREVIEW_CHARS)
        .collect();

    LaneSignature {
        namespace: namespace.clone(),
        chat_scope_key: entry.narrative_scope_key.clone(),
        char_name: entry.char_name.clone(),
        is_remote_prompt: entry.remote_prompt || cls.is_remote_prompt,
        preset_name: if !entry.preset_name.is_empty() {
            entry.preset_name.clone()
        } else {
            cls.detected_preset_name.clone()
        },
        main_narrative_kind: if !cls.main_narrative_kind.is_empty() {
            cls.main_narrative_kind.clone()
        } else if namespace == "proxy" {
            "proxy_narrative".to_string()
        } else {
            "direct_chat".to_string()
        },
        system_hash,
        sys_head_hash,
        sys_mid_hash,
        sys_tail_hash,
        sys_anchor_512,
        sys_anchor_2048,
        conv_seg_hashes,
        substantial_conv_hashes,
        sys_preview,
    }
}

pub(super) struct LaneTurn {
    pub log_id: String,
    pub model: String,
    pub segments: Vec<RequestSegment>,
    pub last_cache_breakpoint_seg_idx: isize,
    pub prompt_tokens: u64,
    pub cached_tokens: u64,
    pub cache_creation_tokens: u64,
    pub cost: Option<TurnCost>,
}

pub(super) struct Lane {
    pub lane_id: String,
    pub lane_number: usize,
    pub lane_label: String,
    pub namespace: String,
    pub chat_scope_key: String,
    pub char_name: String,
    pub is_remote_prompt: bool,
    pub preset_name: String,
    pub system_hash: String,
    pub sys_head_hash: String,
    pub sys_mid_hash: String,
    pub sys_tail_hash: String,
    pub sys_anchor_512: String,
    pub sys_anchor_2048: String,
    pub sys_preview: String,
    pub recent_conv_hash_set: HashSet<String>,
    pub last_turn_seq: usize,
    pub turns: Vec<LaneTurn>,
}

pub(super) fn find_matching_main_lane_idx(lanes: &[Lane], sig: &LaneSignature) -> Option<usize> {
    let mut best_idx: Option<usize> = None;
    let mut best_score = 0u32;

    for (idx, lane) in lanes.iter().enumerate() {
        if lane.namespace != sig.namespace {
            continue;
        }
        if !sig.chat_scope_key.is_empty()
            && !lane.chat_scope_key.is_empty()
            && sig.chat_scope_key != lane.chat_scope_key
        {
            continue;
        }
        let mut score = 0u32;
        if !sig.chat_scope_key.is_empty()
            && !lane.chat_scope_key.is_empty()
            && sig.chat_scope_key == lane.chat_scope_key
        {
            score = SCORE_SCOPE_KEY_EXACT;
        } else if sig.system_hash != "none" && lane.system_hash == sig.system_hash {
            score = SCORE_SYS_EXACT;
        } else {
            if !sig.sys_anchor_2048.is_empty() && lane.sys_anchor_2048 == sig.sys_anchor_2048 {
                score = score.max(SCORE_ANCHOR_2048);
            } else if !sig.sys_anchor_512.is_empty() && lane.sys_anchor_512 == sig.sys_anchor_512 {
                score = score.max(SCORE_ANCHOR_512);
            } else {
                let mut partial_hits = 0u32;
                if !sig.sys_head_hash.is_empty() && lane.sys_head_hash == sig.sys_head_hash {
                    partial_hits += 1;
                }
                if !sig.sys_mid_hash.is_empty() && lane.sys_mid_hash == sig.sys_mid_hash {
                    partial_hits += 1;
                }
                if !sig.sys_tail_hash.is_empty() && lane.sys_tail_hash == sig.sys_tail_hash {
                    partial_hits += 1;
                }
                if partial_hits >= 2 {
                    score = score.max(SCORE_PARTIAL_HITS);
                }
            }
            if !sig.conv_seg_hashes.is_empty() && !lane.recent_conv_hash_set.is_empty() {
                let overlap = sig
                    .conv_seg_hashes
                    .iter()
                    .filter(|h| lane.recent_conv_hash_set.contains(*h))
                    .count();
                let substantial_overlap = sig
                    .substantial_conv_hashes
                    .iter()
                    .filter(|h| lane.recent_conv_hash_set.contains(*h))
                    .count();
                let anchors_conflict = !sig.sys_anchor_512.is_empty()
                    && !lane.sys_anchor_512.is_empty()
                    && sig.sys_anchor_512 != lane.sys_anchor_512;
                if overlap >= 2 || (!anchors_conflict && substantial_overlap >= 1 && overlap >= 1) {
                    score = score.max(
                        SCORE_CONV_OVERLAP_BASE
                            + (overlap as u32).min(SCORE_CONV_OVERLAP_BONUS_CAP),
                    );
                }
            }
        }

        let tie_win = score > 0
            && score == best_score
            && best_idx.is_some_and(|bi| lane.last_turn_seq > lanes[bi].last_turn_seq);
        if score > best_score || tie_win {
            best_score = score;
            best_idx = Some(idx);
        }
    }

    best_idx
}
