// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt

use std::sync::OnceLock;

use regress::Regex;
use serde_json::{json, Value};

use super::hashing::{cg_find_first_char_diff, cg_snippet_around, utf16_slice};
use super::pricing::round1;
use super::segments::{build_segment_map, RequestSegment};

const LORE_MIN_CONTENT_CHARS: usize = 16;
const LORE_NEEDLE_CHARS: usize = 64;
const LORE_HEAD_CHARS: usize = 48;
const LORE_MIN_SNIPPET_CHARS: usize = 24;
const DIFF_SNIPPET_RADIUS: usize = 90;
const DIFF_WINDOW_OFFSET_BACK: usize = 120;
const DIFF_WINDOW_LEN: usize = 520;

fn identify_lorebook_culprit(
    prev_snippet: &str,
    curr_snippet: &str,
    lore_entries: &[Value],
) -> Option<(String, String)> {
    if lore_entries.is_empty() {
        return None;
    }
    let prev_clean = prev_snippet.trim();
    let curr_clean = curr_snippet.trim();
    for entry in lore_entries {
        let Some(obj) = entry.as_object() else {
            continue;
        };
        let name = obj
            .get("comment")
            .or_else(|| obj.get("key"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim();
        let content = obj
            .get("content")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim();
        if content.chars().count() < LORE_MIN_CONTENT_CHARS {
            continue;
        }
        let needle: String = content.chars().take(LORE_NEEDLE_CHARS).collect();
        let curr_head: String = curr_clean.chars().take(LORE_HEAD_CHARS).collect();
        let prev_head: String = prev_clean.chars().take(LORE_HEAD_CHARS).collect();
        let in_curr = curr_clean.contains(&needle)
            || (curr_clean.chars().count() >= LORE_MIN_SNIPPET_CHARS
                && content.contains(&curr_head));
        let in_prev = prev_clean.contains(&needle)
            || (prev_clean.chars().count() >= LORE_MIN_SNIPPET_CHARS
                && content.contains(&prev_head));
        let label = if name.is_empty() {
            "이름 없는 로어북".to_string()
        } else {
            name.to_string()
        };
        if in_curr && !in_prev {
            return Some(("injected".to_string(), label));
        }
        if in_prev && !in_curr {
            return Some(("removed".to_string(), label));
        }
        if in_curr && in_prev {
            return Some(("modified".to_string(), label));
        }
    }
    None
}

#[derive(Debug)]
pub struct PrefixDiffResult {
    pub prefix_match_pct: f64,
    pub diff_seg_idx: isize,
    pub after_breakpoint: bool,
    pub tail_shift_only: bool,
    pub cause_code: String,
    pub cause_label: String,
    pub culprit_lorebook: Option<Value>,
    pub first_diff: Option<Value>,
    pub segment_map: Vec<Value>,
}

pub fn compute_prefix_diff(
    prev_model: &str,
    prev_segs: &[RequestSegment],
    prev_last_bp: isize,
    curr_model: &str,
    curr_segs: &[RequestSegment],
    curr_last_bp: isize,
    lore_entries: &[Value],
) -> PrefixDiffResult {
    let prev_total_chars = prev_segs.iter().map(|s| s.len).sum::<usize>().max(1);
    let mut matched_chars = 0usize;
    let mut diff_seg_idx = -1isize;
    let mut diff_offset = 0usize;

    for (i, p) in prev_segs.iter().enumerate() {
        if let Some(c) = curr_segs.get(i) {
            if p.role == c.role && p.exact_hash == c.exact_hash {
                matched_chars += p.len;
                continue;
            }
            diff_seg_idx = i as isize;
            let off = cg_find_first_char_diff(&p.text, &c.text);
            if off > 0 {
                diff_offset = off as usize;
                matched_chars += diff_offset;
            }
            break;
        } else {
            diff_seg_idx = i as isize;
            diff_offset = 0;
            break;
        }
    }

    let prefix_match_pct =
        round1((matched_chars as f64 / prev_total_chars as f64) * 100.0).clamp(0.0, 100.0);
    let segment_map = build_segment_map(curr_segs, diff_seg_idx);

    if !prev_model.is_empty() && !curr_model.is_empty() && prev_model != curr_model {
        let role = if diff_seg_idx >= 0 {
            prev_segs
                .get(diff_seg_idx as usize)
                .map(|s| s.role.as_str())
                .unwrap_or("system")
        } else {
            "system"
        };
        return PrefixDiffResult {
            prefix_match_pct,
            diff_seg_idx,
            after_breakpoint: false,
            tail_shift_only: false,
            cause_code: "model_changed".to_string(),
            cause_label: format!("모델 변경 ({prev_model} → {curr_model})"),
            culprit_lorebook: None,
            first_diff: Some(json!({
                "segIdx": diff_seg_idx,
                "role": role,
                "offset": diff_offset,
                "prevSnippet": prev_model,
                "currSnippet": curr_model,
            })),
            segment_map,
        };
    }

    if diff_seg_idx < 0 {
        return PrefixDiffResult {
            prefix_match_pct: 100.0,
            diff_seg_idx: -1,
            after_breakpoint: false,
            tail_shift_only: false,
            cause_code: "intact".to_string(),
            cause_label: "프리픽스 100% 일치".to_string(),
            culprit_lorebook: None,
            first_diff: None,
            segment_map,
        };
    }

    let d_idx = diff_seg_idx as usize;
    let p_seg = prev_segs.get(d_idx);
    let c_seg = curr_segs.get(d_idx);
    let prev_snippet = cg_snippet_around(
        p_seg.map(|s| s.text.as_str()).unwrap_or(""),
        diff_offset,
        DIFF_SNIPPET_RADIUS,
    );
    let curr_snippet = cg_snippet_around(
        c_seg.map(|s| s.text.as_str()).unwrap_or(""),
        diff_offset,
        DIFF_SNIPPET_RADIUS,
    );

    let after_breakpoint = (curr_last_bp >= 0 && diff_seg_idx > curr_last_bp)
        || (prev_last_bp >= 0 && diff_seg_idx > prev_last_bp);

    let multi_block_tail_shift = (|| -> bool {
        let Some(ps) = p_seg else { return false };
        if d_idx == 0 || ps.kind == "system" || curr_segs.len() <= prev_segs.len() {
            return false;
        }
        let prev_tail = &prev_segs[d_idx..];
        if prev_tail.is_empty() || prev_tail.len() > 12 {
            return false;
        }
        let prev_assts: Vec<(usize, &RequestSegment)> = prev_tail
            .iter()
            .enumerate()
            .filter(|(_, s)| s.role == "assistant")
            .collect();
        if prev_assts.len() > 2 {
            return false;
        }
        let prev_first_sys = prev_tail.iter().position(|s| s.kind == "sys_tail");
        let curr_tail = &curr_segs[d_idx..];
        for (rel_idx, pa) in &prev_assts {
            if prev_tail.len() - rel_idx > 3 {
                return false;
            }
            if prev_tail.len() > 3 && !prev_first_sys.is_some_and(|fs| *rel_idx > fs) {
                return false;
            }
            let prev_dist_end = (prev_tail.len() - rel_idx) as isize;
            let matched = curr_tail.iter().enumerate().any(|(c_rel, ct)| {
                ct.role == "assistant"
                    && ct.exact_hash == pa.exact_hash
                    && c_rel > *rel_idx
                    && curr_tail.len() - c_rel <= 3
                    && ((curr_tail.len() - c_rel) as isize - prev_dist_end).abs() <= 1
            });
            if !matched {
                return false;
            }
        }
        let prev_sys_tails: Vec<&RequestSegment> =
            prev_tail.iter().filter(|s| s.kind == "sys_tail").collect();
        if prev_sys_tails.is_empty() {
            return false;
        }
        static AN_RE: OnceLock<Regex> = OnceLock::new();
        static HAYAKU_HEAD_RE: OnceLock<Regex> = OnceLock::new();
        let an_re = AN_RE.get_or_init(|| {
            Regex::with_flags(r"^\[(?:Author's Note|LEAVE AUTHOR'S NOTE)\]", "i").unwrap()
        });
        let hayaku_head_re = HAYAKU_HEAD_RE.get_or_init(|| {
            Regex::with_flags(r"^\s*(?:\[HAYAKU\b|<ARAYA_MEMORY>|<LIBRA_MEMORY>)", "i").unwrap()
        });

        for pt in prev_sys_tails {
            if an_re.find(&pt.text).is_some()
                && !curr_tail.iter().any(|ct| {
                    ct.kind == "sys_tail" && ct.role == pt.role && ct.exact_hash == pt.exact_hash
                })
            {
                return false;
            }
        }
        for pu in prev_tail
            .iter()
            .filter(|s| s.role == "user" && hayaku_head_re.find(&s.text).is_none())
        {
            if !curr_tail
                .iter()
                .any(|ct| ct.role == "user" && ct.exact_hash == pu.exact_hash)
            {
                return false;
            }
        }
        curr_tail.iter().any(|ct| ct.kind == "sys_tail")
    })();

    let tail_shift_only = (d_idx + 1 == prev_segs.len()
        && p_seg.is_some_and(|s| s.kind == "sys_tail")
        && curr_segs.len() > prev_segs.len()
        && curr_segs
            .last()
            .zip(p_seg)
            .is_some_and(|(last, ps)| last.exact_hash == ps.exact_hash))
        || multi_block_tail_shift;

    let lore_match = identify_lorebook_culprit(
        &utf16_slice(
            p_seg.map(|s| s.text.as_str()).unwrap_or(""),
            diff_offset.saturating_sub(DIFF_WINDOW_OFFSET_BACK),
            DIFF_WINDOW_LEN,
        ),
        &utf16_slice(
            c_seg.map(|s| s.text.as_str()).unwrap_or(""),
            diff_offset.saturating_sub(DIFF_WINDOW_OFFSET_BACK),
            DIFF_WINDOW_LEN,
        ),
        lore_entries,
    );

    static MEM_RE: OnceLock<Regex> = OnceLock::new();
    static MACRO_RE: OnceLock<Regex> = OnceLock::new();
    let mem_re = MEM_RE.get_or_init(|| {
        Regex::with_flags(r"(?:\[LBDATA|<lb-|<ARAYA_MEMORY>|<LIBRA_MEMORY>|\[STORY ARCS\]|\[ACTIVE SCENE\]|StatusPanel|Hayaku|Flashback|currentTime|currentDate|\[?Time:|\[?Turn[:\s]|\[?Day\s+\d+|HP:|MP:|호감도|affection)", "i").unwrap()
    });
    let macro_re = MACRO_RE.get_or_init(|| {
        Regex::with_flags(r"(?:\d{4}[-/.]\d{1,2}[-/.]\d{1,2}|\d{1,2}:\d{2}(?::\d{2})?|\{\{\s*(?:time|date|random|roll|pick|idle_duration)\b)", "i").unwrap()
    });
    let combined_snip = format!("{prev_snippet}\n{curr_snippet}");

    let (cause_code, cause_label) = if after_breakpoint {
        (
            "after_breakpoint".to_string(),
            "캐시 브레이크포인트 이후 변경 (상위 캐시 유지)".to_string(),
        )
    } else if tail_shift_only {
        (
            "tail_post_history_shift".to_string(),
            "후미 시스템/탈옥 블록 위치 이동 (정상 턴 증가)".to_string(),
        )
    } else if let Some((ref act, ref name)) = lore_match {
        let act_ko = match act.as_str() {
            "injected" => "삽입",
            "removed" => "제거",
            _ => "수정",
        };
        (
            format!("lorebook_{act}"),
            format!("로어북 {act_ko}: {name}"),
        )
    } else if mem_re.find(&combined_snip).is_some() {
        (
            "dynamic_memory_or_plugin".to_string(),
            "동적 상태창/플러그인 블록 변동".to_string(),
        )
    } else if macro_re.find(&combined_snip).is_some() {
        (
            "dynamic_macro".to_string(),
            "동적 매크로/시간값 변동".to_string(),
        )
    } else if p_seg.is_some_and(|s| s.kind == "system") {
        (
            "system_modified".to_string(),
            "시스템 프롬프트 변경".to_string(),
        )
    } else {
        (
            "history_modified".to_string(),
            format!("이전 대화 세그먼트 변경 (#{})", d_idx + 1),
        )
    };

    let culprit_lorebook =
        lore_match.map(|(action, name)| json!({ "action": action, "name": name }));
    let diff_role = p_seg
        .map(|s| s.role.as_str())
        .or_else(|| c_seg.map(|s| s.role.as_str()))
        .unwrap_or("unknown");
    let diff_kind = p_seg
        .map(|s| s.kind.as_str())
        .or_else(|| c_seg.map(|s| s.kind.as_str()))
        .unwrap_or("chat");

    PrefixDiffResult {
        prefix_match_pct,
        diff_seg_idx,
        after_breakpoint,
        tail_shift_only,
        cause_code,
        cause_label,
        culprit_lorebook,
        first_diff: Some(json!({
            "segIdx": diff_seg_idx,
            "role": diff_role,
            "kind": diff_kind,
            "offset": diff_offset,
            "prevSnippet": prev_snippet,
            "currSnippet": curr_snippet,
        })),
        segment_map,
    }
}
