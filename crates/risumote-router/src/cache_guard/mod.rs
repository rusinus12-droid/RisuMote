// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! Prompt Cache Guard engine (An-chan logic adapted for RisuMote Remote Proxy).

mod classify;
mod diff;
mod hashing;
mod lanes;
mod pricing;
mod report;
mod segments;

pub use classify::{
    detect_auxiliary_or_sub_request, detect_remote_prompt_main_narrative, DetectAuxInput,
    RequestClassification,
};
pub use diff::{compute_prefix_diff, PrefixDiffResult};
pub use hashing::{cg_estimate_tokens, cg_fnv1a_hex, cg_sample_hash};
pub use lanes::{build_lane_signature, LaneSignature};
pub use pricing::{
    cg_estimate_turn_cost, cg_get_min_cache_tokens_for_model, cg_get_pricing_for_model,
    ModelPricing, TurnCost,
};
pub use report::{
    build_cache_guard_session_summary, recompute_request_logs_cache_guard,
    summarize_cache_guard_for_list,
};
pub use segments::{cg_extract_request_segments, ExtractedSegments, RequestSegment};

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn prefix_diff_intact_and_system_modified() {
        let s1 = cg_extract_request_segments(
            Some(&json!({
                "messages": [
                    { "role": "system", "content": "You are a storyteller." },
                    { "role": "user", "content": "Hello" }
                ]
            })),
            &[],
            "openai_compat",
        );
        let s2 = cg_extract_request_segments(
            Some(&json!({
                "messages": [
                    { "role": "system", "content": "You are a storyteller." },
                    { "role": "user", "content": "Hello" },
                    { "role": "assistant", "content": "Hi!" },
                    { "role": "user", "content": "Next" }
                ]
            })),
            &[],
            "openai_compat",
        );
        let d_ok = compute_prefix_diff(
            "gpt-4.1",
            &s1.segments,
            -1,
            "gpt-4.1",
            &s2.segments,
            -1,
            &[],
        );
        assert_eq!(d_ok.cause_code, "intact");
        assert_eq!(d_ok.prefix_match_pct, 100.0);

        let s3 = cg_extract_request_segments(
            Some(&json!({
                "messages": [
                    { "role": "system", "content": "You are a different storyteller." },
                    { "role": "user", "content": "Hello" }
                ]
            })),
            &[],
            "openai_compat",
        );
        let d_bad = compute_prefix_diff(
            "gpt-4.1",
            &s1.segments,
            -1,
            "gpt-4.1",
            &s3.segments,
            -1,
            &[],
        );
        assert_eq!(d_bad.cause_code, "system_modified");
        assert!(d_bad.prefix_match_pct < 98.0);
    }

    #[test]
    fn tail_shift_recognizes_leave_araya_and_bianca_assistant_prefill() {
        let bianca_prefill = "I am Bianca — cherished, unhurried, and ready.";
        let hud_sys = "[HUD]\n## HUD\nEnd every response with <statusdata>.";
        let final_sys = "[LEAVE BIANCA WORKING POSTURE — FINAL REMINDER]\nStay focused.";

        let s_prev = cg_extract_request_segments(
            Some(&json!({
                "messages": [
                    { "role": "system", "content": "Static system prompt 0" },
                    { "role": "system", "content": "Static system prompt 1" },
                    { "role": "user", "content": "Turn 1 user" },
                    { "role": "assistant", "content": "Turn 1 assistant" },
                    { "role": "system", "content": "<ARAYA_MEMORY>\n[ACTIVE SCENE]\nNOW: T1\n</ARAYA_MEMORY>" },
                    { "role": "system", "content": hud_sys },
                    { "role": "user", "content": "Turn 2 user" },
                    { "role": "assistant", "content": bianca_prefill },
                    { "role": "system", "content": final_sys }
                ]
            })),
            &[],
            "openai_compat",
        );
        let s_curr = cg_extract_request_segments(
            Some(&json!({
                "messages": [
                    { "role": "system", "content": "Static system prompt 0" },
                    { "role": "system", "content": "Static system prompt 1" },
                    { "role": "user", "content": "Turn 1 user" },
                    { "role": "assistant", "content": "Turn 1 assistant" },
                    { "role": "user", "content": "Turn 2 user" },
                    { "role": "assistant", "content": "Turn 2 assistant response" },
                    { "role": "system", "content": "<ARAYA_MEMORY>\n[ACTIVE SCENE]\nNOW: T2\n</ARAYA_MEMORY>" },
                    { "role": "system", "content": hud_sys },
                    { "role": "user", "content": "Turn 3 user" },
                    { "role": "assistant", "content": bianca_prefill },
                    { "role": "system", "content": final_sys }
                ]
            })),
            &[],
            "openai_compat",
        );

        let diff = compute_prefix_diff(
            "deepseek-v4.1-flash",
            &s_prev.segments,
            -1,
            "deepseek-v4.1-flash",
            &s_curr.segments,
            -1,
            &[],
        );
        assert!(
            diff.tail_shift_only,
            "expected tail_shift_only=true, got {diff:?}"
        );
        assert_eq!(diff.cause_code, "tail_post_history_shift");
        assert!(diff.prefix_match_pct > 0.0);
    }

    #[test]
    fn mid_history_assistant_edit_still_breaks_cache() {
        let bianca_prefill = "I am Bianca — cherished, unhurried, and ready.";
        let s_prev = cg_extract_request_segments(
            Some(&json!({
                "messages": [
                    { "role": "system", "content": "Static system prompt 0" },
                    { "role": "user", "content": "Opening message from user" },
                    { "role": "assistant", "content": "Opening assistant reply original" },
                    { "role": "system", "content": "<ARAYA_MEMORY>\nNOW: T1\n</ARAYA_MEMORY>" },
                    { "role": "user", "content": "Follow-up message from user" },
                    { "role": "assistant", "content": bianca_prefill },
                    { "role": "system", "content": "[FINAL REMINDER]" }
                ]
            })),
            &[],
            "openai_compat",
        );
        let s_curr = cg_extract_request_segments(
            Some(&json!({
                "messages": [
                    { "role": "system", "content": "Static system prompt 0" },
                    { "role": "user", "content": "Opening message from user" },
                    { "role": "assistant", "content": "Opening assistant reply EDITED" },
                    { "role": "user", "content": "Follow-up message from user" },
                    { "role": "assistant", "content": "Follow-up assistant reply" },
                    { "role": "system", "content": "<ARAYA_MEMORY>\nNOW: T2\n</ARAYA_MEMORY>" },
                    { "role": "user", "content": "Third message from user" },
                    { "role": "assistant", "content": bianca_prefill },
                    { "role": "system", "content": "[FINAL REMINDER]" }
                ]
            })),
            &[],
            "openai_compat",
        );

        let diff = compute_prefix_diff(
            "deepseek-v4.1-flash",
            &s_prev.segments,
            -1,
            "deepseek-v4.1-flash",
            &s_curr.segments,
            -1,
            &[],
        );
        assert!(!diff.tail_shift_only, "mid-history edit must break cache");
        assert_eq!(diff.cause_code, "history_modified");
    }

    #[test]
    fn changed_assistant_prefill_still_breaks_cache() {
        let s_prev = cg_extract_request_segments(
            Some(&json!({
                "messages": [
                    { "role": "system", "content": "Static system prompt 0" },
                    { "role": "user", "content": "Turn 1 user" },
                    { "role": "assistant", "content": "Turn 1 assistant" },
                    { "role": "system", "content": "<ARAYA_MEMORY>\nNOW: T1\n</ARAYA_MEMORY>" },
                    { "role": "user", "content": "Turn 2 user" },
                    { "role": "assistant", "content": "Bianca prefill v1" },
                    { "role": "system", "content": "[FINAL REMINDER]" }
                ]
            })),
            &[],
            "openai_compat",
        );
        let s_curr = cg_extract_request_segments(
            Some(&json!({
                "messages": [
                    { "role": "system", "content": "Static system prompt 0" },
                    { "role": "user", "content": "Turn 1 user" },
                    { "role": "assistant", "content": "Turn 1 assistant" },
                    { "role": "user", "content": "Turn 2 user" },
                    { "role": "assistant", "content": "Turn 2 assistant" },
                    { "role": "system", "content": "<ARAYA_MEMORY>\nNOW: T2\n</ARAYA_MEMORY>" },
                    { "role": "user", "content": "Turn 3 user" },
                    { "role": "assistant", "content": "Bianca prefill v2 changed" },
                    { "role": "system", "content": "[FINAL REMINDER]" }
                ]
            })),
            &[],
            "openai_compat",
        );

        let diff = compute_prefix_diff(
            "deepseek-v4.1-flash",
            &s_prev.segments,
            -1,
            "deepseek-v4.1-flash",
            &s_curr.segments,
            -1,
            &[],
        );
        assert!(
            !diff.tail_shift_only,
            "changed prefill must not look like pure tail shift"
        );
    }

    #[test]
    fn araya_reroll_classified_as_dynamic_memory() {
        let s_prev = cg_extract_request_segments(
            Some(&json!({
                "messages": [
                    { "role": "system", "content": "Static system prompt 0" },
                    { "role": "user", "content": "Turn 1 user" },
                    { "role": "assistant", "content": "Turn 1 assistant" },
                    { "role": "system", "content": "<ARAYA_MEMORY>\n[STORY ARCS]\n[EP1 · 15:20]\n</ARAYA_MEMORY>" },
                    { "role": "user", "content": "Turn 2 user" }
                ]
            })),
            &[],
            "openai_compat",
        );
        let s_curr = cg_extract_request_segments(
            Some(&json!({
                "messages": [
                    { "role": "system", "content": "Static system prompt 0" },
                    { "role": "user", "content": "Turn 1 user" },
                    { "role": "assistant", "content": "Turn 1 assistant" },
                    { "role": "system", "content": "<ARAYA_MEMORY>\n[STORY ARCS]\n[EP2 · 18:12]\n</ARAYA_MEMORY>" },
                    { "role": "user", "content": "Turn 2 user" }
                ]
            })),
            &[],
            "openai_compat",
        );

        let diff = compute_prefix_diff(
            "deepseek-v4.1-flash",
            &s_prev.segments,
            -1,
            "deepseek-v4.1-flash",
            &s_curr.segments,
            -1,
            &[],
        );
        assert!(!diff.tail_shift_only);
        assert_eq!(diff.cause_code, "dynamic_memory_or_plugin");
    }

    #[test]
    fn extract_segments_recognizes_cache_point_flags() {
        let segs = cg_extract_request_segments(
            Some(&json!({
                "messages": [
                    { "role": "system", "content": "Static system", "_cachePoint": true },
                    { "role": "user", "content": "Hello", "cachePoint": true }
                ]
            })),
            &[],
            "maru",
        );
        assert_eq!(segs.segments.len(), 2);
        assert!(segs.segments[0].has_cache_control);
        assert_eq!(segs.segments[0].cache_control_type, "cache_point");
        assert!(segs.segments[1].has_cache_control);
        assert_eq!(segs.last_cache_breakpoint_seg_idx, 1);
    }
}
