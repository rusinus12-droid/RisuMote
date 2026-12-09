// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! Message normalization, prompt override, turn stats, and usage mapping.

mod turns;
mod usage;

pub use turns::{
    apply_prompt_override, compute_ua_turn_stats, normalize_message_text, normalize_turn_messages,
    parse_optional_number, NormalizedTurn, NormalizedTurnMessages, SysBlock, TurnStats,
};
pub use usage::{map_usage_to_openai, merge_stream_usage, OpenAiUsage};

#[cfg(test)]
mod tests {
    use super::*;
    use risumote_core::config::ModelProfile;
    use serde_json::json;

    #[test]
    fn prompt_override_modes() {
        let msgs = vec![
            json!({ "role": "system", "content": "Base" }),
            json!({ "role": "user", "content": "Hi" }),
        ];
        let mut p = ModelProfile {
            override_mode: "append".to_string(),
            system_override: "Extra".to_string(),
            ..Default::default()
        };
        assert_eq!(
            apply_prompt_override(&msgs, &p)[0]["content"],
            "Base\n\nExtra"
        );

        p.override_mode = "replace".to_string();
        p.system_override = "Only".to_string();
        assert_eq!(
            apply_prompt_override(&msgs, &p),
            vec![
                json!({ "role": "system", "content": "Only" }),
                json!({ "role": "user", "content": "Hi" }),
            ]
        );
    }

    #[test]
    fn normalize_turns_anthropic_gemini_and_trailing_sys() {
        let msgs = vec![
            json!({ "role": "system", "content": "Sys" }),
            json!({ "role": "assistant", "content": "First" }),
            json!({ "role": "assistant", "content": "Second" }),
            json!({ "role": "user", "content": "U1" }),
            json!({ "role": "user", "content": "U2" }),
        ];
        let norm_a = normalize_turn_messages(&msgs, "assistant", true);
        assert_eq!(norm_a.sys_parts, vec!["Sys"]);
        assert_eq!(
            norm_a.turns,
            vec![
                NormalizedTurn {
                    role: "user".into(),
                    text: "[Start]".into()
                },
                NormalizedTurn {
                    role: "assistant".into(),
                    text: "First\n\nSecond".into()
                },
                NormalizedTurn {
                    role: "user".into(),
                    text: "U1\n\nU2".into()
                },
            ]
        );

        let anchor_msgs = vec![
            json!({ "role": "system", "content": "Top", "_cachePoint": true }),
            json!({ "role": "user", "content": "Hello" }),
            json!({ "role": "assistant", "content": "Anchor" }),
            json!({ "role": "system", "content": "Lock" }),
        ];
        let norm_anchor = normalize_turn_messages(&anchor_msgs, "assistant", true);
        assert_eq!(norm_anchor.sys_parts, vec!["Top"]);
        assert!(norm_anchor.sys_blocks[0].cache_point);
        assert_eq!(norm_anchor.turns.last().unwrap().role, "user");
        assert_eq!(norm_anchor.turns.last().unwrap().text, "Lock");
    }

    #[test]
    fn usage_mapping_variants() {
        let anthropic = json!({
            "input_tokens": 100,
            "cache_read_input_tokens": 800,
            "cache_creation_input_tokens": 100,
            "output_tokens": 50
        });
        let mapped = map_usage_to_openai(Some(&anthropic));
        assert_eq!(mapped.prompt_tokens, 1000);
        assert_eq!(mapped.cached_tokens, 800);
        assert_eq!(mapped.cache_creation_tokens, 100);
        assert_eq!(mapped.completion_tokens, 50);
        assert!(mapped.cache_reported);

        let merged = merge_stream_usage(
            Some(&json!({ "input_tokens": 100, "cache_read_input_tokens": 500 })),
            Some(&json!({ "output_tokens": 42 })),
        )
        .unwrap();
        assert_eq!(merged["input_tokens"], 100);
        assert_eq!(merged["output_tokens"], 42);
    }
}
