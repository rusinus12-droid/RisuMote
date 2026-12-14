// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! TTS text cleaning, dialogue/thought/narration segmentation, LLM Script Director,
//! character profile merging, and voice resolution.

mod clean_and_rules;
mod llm_director;
mod profiles;
mod voice_resolve;

use serde_json::{json, Value};

use crate::tts_config::{
    build_tts_bot_key, build_tts_bot_key_str, normalize_tts_config, resolve_tts_speech_model_spec,
};

pub use clean_and_rules::{
    clean_text_for_tts, decode_basic_entities, is_speakable_text, parse_segments_rule_based,
    split_long_text_chunks, RuleParseOptions,
};
pub use llm_director::{
    build_bot_cast_analysis_messages, build_script_director_messages, extract_json_payload,
    parse_bot_cast_analysis_response, parse_script_director_result, DirectorPromptOptions,
    ScriptDirectorResult,
};
pub use profiles::{
    get_effective_tts_characters, merge_character_speech_profiles, MergeProfilesResult,
};
pub use voice_resolve::{
    format_fish_tagged_text, resolve_segment_voice, sanitize_tone_tags_array, ResolvedVoice,
};

pub const THOUGHT_OPEN_MARK: char = '\u{E000}';
pub const THOUGHT_CLOSE_MARK: char = '\u{E001}';
pub(crate) const DEFAULT_TTS_CHUNK_CHARS: usize = 260;

pub struct AnalyzeSegmentsInput<'a> {
    pub text: &'a str,
    pub html: &'a str,
    pub role: &'a str,
    pub char_name: &'a str,
    pub persona_name: &'a str,
    pub chat_key: &'a str,
    pub bot_key: &'a str,
    pub bot_context: Option<&'a Value>,
    pub tts_config: &'a Value,
}

#[derive(Debug, Clone)]
pub struct AnalyzeSegmentsOutput {
    pub segments: Vec<Value>,
    pub mode_used: String,
    pub warning: String,
    pub learned_profiles: Vec<Value>,
    pub model_spec: Value,
    pub bot_key: String,
}

pub async fn analyze_tts_segments<F, Fut>(
    input: AnalyzeSegmentsInput<'_>,
    call_llm: Option<F>,
) -> Result<AnalyzeSegmentsOutput, String>
where
    F: FnOnce(Vec<Value>) -> Fut,
    Fut: std::future::Future<Output = Result<String, String>>,
{
    let cfg = normalize_tts_config(input.tts_config);
    let model_spec = resolve_tts_speech_model_spec(&cfg);
    let model_spec_summary = model_spec.to_summary_json();

    let effective_bot_key = if !input.bot_key.trim().is_empty() {
        build_tts_bot_key_str(input.bot_key)
    } else if !input.chat_key.trim().is_empty() {
        build_tts_bot_key_str(input.chat_key)
    } else if let Some(bc) = input.bot_context {
        build_tts_bot_key(bc)
    } else if !input.char_name.is_empty() {
        build_tts_bot_key(&json!({ "charName": input.char_name }))
    } else {
        String::new()
    };

    let scope_key = if !effective_bot_key.is_empty() {
        effective_bot_key.as_str()
    } else {
        input.chat_key
    };
    let clean = clean_text_for_tts(input.text, input.html);
    if clean.is_empty() {
        return Ok(AnalyzeSegmentsOutput {
            segments: Vec::new(),
            mode_used: "rule".into(),
            warning: String::new(),
            learned_profiles: Vec::new(),
            model_spec: model_spec_summary,
            bot_key: effective_bot_key,
        });
    }

    let effective_chars = get_effective_tts_characters(&cfg, scope_key);
    let default_char_for_role = if input.role.eq_ignore_ascii_case("user") {
        input.persona_name
    } else {
        input.char_name
    };
    let attach_voice = |segs: Vec<Value>, active_cfg: &Value| -> Vec<Value> {
        segs.into_iter()
            .map(|seg| {
                let resolved =
                    resolve_segment_voice(&seg, active_cfg, default_char_for_role, scope_key);
                let mut obj = seg.as_object().cloned().unwrap_or_default();
                obj.insert("speaker".into(), json!(resolved.speaker));
                obj.insert("gender".into(), json!(resolved.gender));
                obj.insert("voiceId".into(), json!(resolved.voice_id));
                obj.insert("toneTags".into(), json!(resolved.tone_tags));
                obj.insert("instruction".into(), json!(resolved.instruction));
                obj.insert("speed".into(), json!(resolved.speed));
                obj.insert("matchedCharacter".into(), json!(resolved.matched_character));
                obj.insert("modelSpecId".into(), json!(resolved.model_spec_id));
                Value::Object(obj)
            })
            .collect()
    };

    let parse_mode = cfg
        .get("parseMode")
        .and_then(Value::as_str)
        .unwrap_or("hybrid");
    let rule_opts = RuleParseOptions {
        html: input.html.to_string(),
        role: input.role.to_string(),
        char_name: input.char_name.to_string(),
        persona_name: input.persona_name.to_string(),
        characters: effective_chars.clone(),
        max_chunk_chars: DEFAULT_TTS_CHUNK_CHARS,
    };

    if parse_mode == "rule" {
        let segs = attach_voice(parse_segments_rule_based(input.text, &rule_opts), &cfg);
        return Ok(AnalyzeSegmentsOutput {
            segments: segs,
            mode_used: "rule".into(),
            warning: String::new(),
            learned_profiles: Vec::new(),
            model_spec: model_spec_summary,
            bot_key: effective_bot_key,
        });
    }

    let fallback_speaker = default_char_for_role;
    let plain_for_llm: String = clean
        .chars()
        .map(|c| {
            if c == THOUGHT_OPEN_MARK || c == THOUGHT_CLOSE_MARK {
                '*'
            } else {
                c
            }
        })
        .collect();

    let llm_attempt: Result<AnalyzeSegmentsOutput, String> = async {
        let llm_fn =
            call_llm.ok_or_else(|| "대본 분석용 LLM이 설정되지 않았습니다.".to_string())?;
        let messages = build_script_director_messages(
            &plain_for_llm,
            &DirectorPromptOptions {
                role: input.role,
                char_name: input.char_name,
                persona_name: input.persona_name,
                characters: &effective_chars,
                model_spec: &model_spec,
                bot_context: input.bot_context,
            },
        );
        let raw_out = llm_fn(messages).await?;
        let parsed_res =
            parse_script_director_result(&raw_out, fallback_speaker, 260, Some(&model_spec))?;
        let mut cfg_for_res = cfg.clone();
        if cfg
            .get("characterVoicesEnabled")
            .and_then(Value::as_bool)
            .unwrap_or(true)
            && !parsed_res.character_profiles.is_empty()
        {
            let target_key = if effective_bot_key.is_empty() {
                "__ephemeral__"
            } else {
                effective_bot_key.as_str()
            };
            let merged = merge_character_speech_profiles(
                &effective_chars,
                &parsed_res.character_profiles,
                model_spec.id,
                false,
                false,
            );
            if let Some(bc_map) = cfg_for_res
                .get_mut("botCharacters")
                .and_then(Value::as_object_mut)
            {
                bc_map.insert(
                    target_key.to_string(),
                    json!({
                        "botKey": target_key,
                        "botName": input.char_name,
                        "updatedAt": chrono_now_ms(),
                        "characters": merged.characters,
                    }),
                );
            }
        }
        Ok(AnalyzeSegmentsOutput {
            segments: attach_voice(parsed_res.segments, &cfg_for_res),
            mode_used: "llm".into(),
            warning: String::new(),
            learned_profiles: parsed_res.character_profiles,
            model_spec: model_spec_summary.clone(),
            bot_key: effective_bot_key.clone(),
        })
    }
    .await;

    match llm_attempt {
        Ok(res) => Ok(res),
        Err(err_msg) => {
            if parse_mode == "llm" {
                return Err(err_msg);
            }
            let segs = attach_voice(parse_segments_rule_based(input.text, &rule_opts), &cfg);
            Ok(AnalyzeSegmentsOutput {
                segments: segs,
                mode_used: "rule_fallback".into(),
                warning: if err_msg.is_empty() {
                    "LLM 대본 분석 실패로 규칙 파싱을 사용했습니다.".to_string()
                } else {
                    err_msg
                },
                learned_profiles: Vec::new(),
                model_spec: model_spec_summary,
                bot_key: effective_bot_key,
            })
        }
    }
}

pub fn chrono_now_ms() -> u64 {
    risumote_core::util::now_ms()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clean_text_strips_inlays_html_and_preserves_thoughts() {
        let raw = "Hello {{inlay::abc}} <em>quietly thinking</em> <b>bold</b> [link](https://example.com) world";
        let cleaned = clean_text_for_tts(raw, "");
        assert!(cleaned.contains(&format!(
            "{THOUGHT_OPEN_MARK}quietly thinking{THOUGHT_CLOSE_MARK}"
        )));
        assert!(cleaned.contains("bold"));
        assert!(cleaned.contains("link"));
        assert!(!cleaned.contains("inlay"));
        assert!(!cleaned.contains("https://"));
    }

    #[test]
    fn rule_parser_dialogue_thought_contractions_and_prefixes() {
        let text = "Elena's shadow moved. *I don't trust this.* Elena: \"Stay back!\"";
        let opts = RuleParseOptions {
            char_name: "Aria".into(),
            characters: vec![json!({ "name": "Elena", "gender": "female" })],
            ..Default::default()
        };
        let segs = parse_segments_rule_based(text, &opts);
        assert_eq!(segs.len(), 3);
        assert_eq!(segs[0]["kind"], "narration");
        assert_eq!(segs[0]["text"], "Elena's shadow moved.");
        assert_eq!(segs[1]["kind"], "thought");
        assert_eq!(segs[1]["speaker"], "Elena");
        assert_eq!(segs[1]["gender"], "female");
        assert_eq!(segs[1]["text"], "I don't trust this.");
        assert_eq!(segs[2]["kind"], "dialogue");
        assert_eq!(segs[2]["speaker"], "Elena");
        assert_eq!(segs[2]["text"], "Stay back!");
    }

    #[test]
    fn split_korean_chunks_is_utf8_safe() {
        let long_kr = "가나다라마바사아자차카타파하 ".repeat(25);
        let chunks = split_long_text_chunks(&long_kr, 80);
        assert!(chunks.len() > 2);
        for c in chunks {
            assert!(c.chars().count() <= 80);
        }
    }

    #[test]
    fn fish_tag_formatting_respects_style_and_no_double_tags() {
        assert_eq!(
            format_fish_tagged_text("Hello!", &["happy".into(), "whispering".into()], "brackets"),
            "[happy][whispering] Hello!"
        );
        assert_eq!(
            format_fish_tagged_text("Hello!", &["happy".into()], "parens"),
            "(happy) Hello!"
        );
        assert_eq!(
            format_fish_tagged_text("[calm] Already tagged", &["happy".into()], "brackets"),
            "[calm] Already tagged"
        );
    }

    #[test]
    fn clean_text_for_tts_strips_thinking_status_and_ooc_blocks() {
        let raw = "<thinking>내부 생각입니다</thinking>\n<statusdata>HP: 100</statusdata>\n<ooc>OOC 메모</ooc>\n<bianca-aside>비어 있으므로 가득하다.</bianca-aside>\n안녕!";
        assert_eq!(clean_text_for_tts(raw, ""), "안녕!");
    }
}
