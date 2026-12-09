// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! TTS configuration schema, normalization, endpoint presets, and speech model specs.

mod catalog;
mod model_spec;
mod schema;

use risumote_core::util::{clamp_f64 as core_clamp_f64, val_f64 as core_val_f64};
use serde_json::Value;

pub use catalog::{
    builtin_voices_for_group, tts_endpoint_presets, tts_provider_meta, BuiltinVoiceRef,
    TtsProviderMeta, OPENAI_BUILTIN_VOICES, QWEN_BUILTIN_VOICES,
};
pub use model_spec::{
    normalize_tts_endpoint_url, resolve_tts_speech_model_spec, sanitize_model_tone_tag,
    speech_model_spec_by_id, SpeechModelSpec,
};
pub use schema::{
    build_tts_bot_key, build_tts_bot_key_str, build_tts_chat_key, default_tts_config,
    normalize_bot_characters_map, normalize_character_voice, normalize_speech_tags_by_model,
    normalize_tts_config, normalize_voice_profiles, sanitize_tts_for_client,
};

pub const VALID_PROVIDERS: &[&str] = &[
    "fish_local",
    "openai_compat_local",
    "fish_cloud",
    "openai_compat_cloud",
];
pub const VALID_FORMATS: &[&str] = &["mp3", "wav", "opus"];
pub const VALID_FISH_TAG_STYLES: &[&str] = &["brackets", "parens", "none"];
pub const VALID_PARSE_MODES: &[&str] = &["hybrid", "llm", "rule"];
pub const VALID_LLM_SOURCES: &[&str] = &["translator", "active", "aux"];
pub const VALID_SPEECH_MODEL_SPEC_IDS: &[&str] = &["fish_s2", "fish_s1", "openai_tts", "qwen3_tts"];

pub fn val_str(v: Option<&Value>) -> String {
    match v {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(s)) => s.clone(),
        Some(Value::Bool(b)) => b.to_string(),
        Some(Value::Number(n)) => n.to_string(),
        Some(other) => serde_json::to_string(other).unwrap_or_default(),
    }
}

pub fn val_f64(v: Option<&Value>) -> Option<f64> {
    v.and_then(core_val_f64)
}

pub fn clamp_f64(v: Option<&Value>, fallback: f64, min: f64, max: f64) -> f64 {
    core_clamp_f64(val_f64(v).unwrap_or(fallback), min, max)
}

pub fn clamp_chars(s: &str, max_chars: usize) -> String {
    s.chars().take(max_chars).collect()
}

pub fn normalize_gender(g: &str) -> &'static str {
    match g.trim().to_ascii_lowercase().as_str() {
        "female" | "f" | "woman" | "girl" | "여성" | "여" => "female",
        "male" | "m" | "man" | "boy" | "남성" | "남" => "male",
        _ => "neutral",
    }
}

pub fn normalize_kind(k: &str) -> &'static str {
    match k.trim().to_ascii_lowercase().as_str() {
        "dialogue" | "speech" | "spoken" | "대사" | "대화" => "dialogue",
        "thought" | "monologue" | "inner" | "inner_thought" | "속마음" | "독백" => "thought",
        _ => "narration",
    }
}

pub fn normalize_voice_group(g: &str, fallback: &str) -> String {
    match g.trim().to_ascii_lowercase().as_str() {
        "fish" | "fish_local" | "fish_cloud" => "fish".to_string(),
        "openai" | "openai_compat_cloud" | "openai_qwen" => "openai".to_string(),
        "qwen" | "qwen3" | "qwen3-tts" | "openai_compat_local" => "qwen".to_string(),
        _ => fallback.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn endpoint_url_normalization() {
        assert_eq!(
            normalize_tts_endpoint_url("127.0.0.1:8081", "fish_local"),
            "http://127.0.0.1:8081/v1/tts"
        );
        assert_eq!(
            normalize_tts_endpoint_url("http://127.0.0.1:8881/v1", "openai_compat_local"),
            "http://127.0.0.1:8881/v1/audio/speech"
        );
        assert_eq!(
            normalize_tts_endpoint_url(
                "https://api.openai.com/v1/audio/speech",
                "openai_compat_cloud"
            ),
            "https://api.openai.com/v1/audio/speech"
        );
    }

    #[test]
    fn speech_spec_and_s1_alias_mapping() {
        let s1_cfg = json!({ "provider": "fish_local", "model": "s1", "fishTagStyle": "parens" });
        let spec = resolve_tts_speech_model_spec(&s1_cfg);
        assert_eq!(spec.id, "fish_s1");
        assert_eq!(
            sanitize_model_tone_tag("[happy, loud]", Some(&spec)),
            "joyful"
        );
        assert_eq!(sanitize_model_tone_tag("shy", Some(&spec)), "embarrassed");

        let s2_spec =
            resolve_tts_speech_model_spec(&json!({ "provider": "fish_local", "model": "s2-pro" }));
        assert_eq!(s2_spec.id, "fish_s2");
        assert_eq!(
            sanitize_model_tone_tag("[playful]", Some(&s2_spec)),
            "playful"
        );
    }

    #[test]
    fn legacy_openai_qwen_voice_profile_migration() {
        let vp = normalize_voice_profiles(&json!({
            "openai_qwen": [
                { "id": "Sohee", "label": "Sohee" },
                { "id": "nova", "label": "Nova", "gender": "female" },
                { "id": "my-qwen-clone", "label": "Qwen Clone" }
            ]
        }));
        assert_eq!(vp["openai"].as_array().unwrap().len(), 1);
        assert_eq!(vp["openai"][0]["id"], "nova");
        assert_eq!(vp["qwen"].as_array().unwrap().len(), 2);
    }

    #[test]
    fn bot_and_chat_key_generation() {
        assert_eq!(build_tts_bot_key(&json!({ "botKey": "cha-1:r3" })), "cha-1");
        assert_eq!(
            build_tts_chat_key(&json!({ "charContext": { "charId": "cha-1" }, "chatIndex": 2 })),
            "cha-1:r2"
        );
    }
}
