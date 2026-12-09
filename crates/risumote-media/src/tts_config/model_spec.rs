// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt

use serde_json::{json, Value};
use url::Url;

use super::{tts_provider_meta, VALID_FISH_TAG_STYLES, VALID_PROVIDERS};

const TONE_TAG_MAX_CHARS: usize = 40;

#[derive(Debug, Clone)]
pub struct SpeechModelSpec {
    pub id: &'static str,
    pub voice_group: &'static str,
    pub delivery_mode: &'static str,
    pub tag_syntax: &'static str,
    pub label: &'static str,
    pub recommended_tags: &'static [&'static str],
    pub llm_guide: &'static str,
}

impl SpeechModelSpec {
    pub fn to_summary_json(&self) -> Value {
        json!({
            "id": self.id,
            "label": self.label,
            "deliveryMode": self.delivery_mode,
            "tagSyntax": self.tag_syntax,
            "voiceGroup": self.voice_group,
        })
    }
}

const FISH_S2_TAGS: &[&str] = &[
    "calm",
    "soft",
    "gentle",
    "happy",
    "cheerful",
    "excited",
    "sad",
    "melancholic",
    "angry",
    "cold",
    "nervous",
    "shy",
    "fearful",
    "surprised",
    "sarcastic",
    "serious",
    "confident",
    "playful",
    "affectionate",
    "whispering",
    "quiet",
    "softly",
    "sighing",
    "breathless",
    "shouting",
    "hesitant",
    "tired",
    "laughing",
    "chuckling",
    "crying",
    "soft tone",
];

const FISH_S1_TAGS: &[&str] = &[
    "angry",
    "sad",
    "disdainful",
    "excited",
    "surprised",
    "satisfied",
    "anxious",
    "delighted",
    "scared",
    "worried",
    "indifferent",
    "upset",
    "impatient",
    "nervous",
    "guilty",
    "scornful",
    "frustrated",
    "depressed",
    "panicked",
    "furious",
    "empathetic",
    "embarrassed",
    "reluctant",
    "disgusted",
    "moved",
    "proud",
    "relaxed",
    "grateful",
    "confident",
    "interested",
    "curious",
    "confused",
    "joyful",
    "whispering",
    "shouting",
    "soft tone",
    "sighing",
    "laughing",
    "chuckling",
    "sobbing",
    "panting",
];

const FISH_PLAIN_TAGS: &[&str] = &["calm", "soft", "happy", "sad", "angry", "whispering"];

const OPENAI_QWEN_TAGS: &[&str] = &[
    "calm",
    "warm",
    "playful",
    "gentle",
    "whispering",
    "serious",
    "sarcastic",
    "sad",
    "angry",
    "nervous",
    "excited",
    "shy",
];

pub fn speech_model_spec_by_id(id: &str) -> SpeechModelSpec {
    match id {
        "fish_s1" => SpeechModelSpec {
            id: "fish_s1",
            voice_group: "fish",
            delivery_mode: "inline_tag",
            tag_syntax: "parens",
            label: "Fish Audio S1 ((소괄호) 감정·발성 태그)",
            recommended_tags: FISH_S1_TAGS,
            llm_guide: "Target TTS model is Fish Audio S1 (fixed (tag) parenthesis cue vocabulary). Choose `tone` strictly from the Fish S1 vocabulary (e.g. \"joyful\", \"relaxed\", \"soft tone\", \"whispering\", \"embarrassed\", \"scornful\", \"sighing\", \"laughing\") WITHOUT parentheses — the backend prepends (...). NEVER put (tag) or [tag] inside `text`. Keep `instruction` brief or empty.",
        },
        "fish_plain" => SpeechModelSpec {
            id: "fish_plain",
            voice_group: "fish",
            delivery_mode: "none",
            tag_syntax: "none",
            label: "Fish Audio (태그 삽입 비활성)",
            recommended_tags: FISH_PLAIN_TAGS,
            llm_guide: "Inline tags are disabled for this Fish setup. Do NOT embed [tag] or (tag) inside `text`. Optionally put a simple emotion keyword in `tone` for metadata only.",
        },
        "openai_tts" => SpeechModelSpec {
            id: "openai_tts",
            voice_group: "openai",
            delivery_mode: "instruction",
            tag_syntax: "instruction",
            label: "OpenAI TTS (instructions 발성·연기 지시문)",
            recommended_tags: &OPENAI_QWEN_TAGS[..11],
            llm_guide: "Target TTS model is OpenAI TTS (gpt-4o-mini-tts), which uses a separate `instructions` acting parameter instead of inline bracket tags. NEVER write [tag] or (tag) inside `text` (OpenAI reads bracketed words aloud!). Instead, write a concise 1-sentence English voice acting direction in `instruction` describing vocal tone, personality attitude, emotion, and pacing (e.g. \"Warm, teasing female voice; speak lightly with amused energy and slightly brisk pace.\"), plus a 1-word mood in `tone`.",
        },
        "qwen3_tts" => SpeechModelSpec {
            id: "qwen3_tts",
            voice_group: "qwen",
            delivery_mode: "instruction",
            tag_syntax: "instruction",
            label: "Qwen3-TTS (instructions 감정·말투 지시문)",
            recommended_tags: OPENAI_QWEN_TAGS,
            llm_guide: "Target TTS model is Qwen3-TTS (/v1/audio/speech with `instructions` style prompt). NEVER put [tag] or (tag) inside `text` (it would be spoken aloud!). Instead, write a concise natural-language vocal acting direction in `instruction` (Korean or English) describing the character's personality-driven timbre, emotion, and delivery pace (e.g. \"밝고 장난기 어린 한국어 여성 목소리, 살짝 들뜬 어조로 자연스럽게 말하기\"), plus a short emotion keyword in `tone`.",
        },
        _ => SpeechModelSpec {
            id: "fish_s2",
            voice_group: "fish",
            delivery_mode: "inline_tag",
            tag_syntax: "brackets",
            label: "Fish Audio S2 ([대괄호] 감정·발성 태그)",
            recommended_tags: FISH_S2_TAGS,
            llm_guide: "Target TTS model is Fish Audio S2 (supports inline [tag] bracket cues). For each segment, put 1-2 short English emotion/delivery cues in `tone` reflecting the character's personality and line emotion (e.g. \"playful\", \"shy\", \"whispering\", \"soft tone\", \"sighing\", \"chuckling\") WITHOUT brackets — the backend prepends [...]. NEVER put [tag] inside `text`. Keep `instruction` brief or empty.",
        },
    }
}

pub fn resolve_tts_speech_model_spec(tts_cfg: &Value) -> SpeechModelSpec {
    let prov_raw = tts_cfg
        .get("provider")
        .and_then(Value::as_str)
        .unwrap_or("fish_local")
        .trim()
        .to_ascii_lowercase();
    let provider = if VALID_PROVIDERS.contains(&prov_raw.as_str()) {
        prov_raw.as_str()
    } else {
        "fish_local"
    };
    let meta = tts_provider_meta(provider);
    let model = tts_cfg
        .get("model")
        .and_then(Value::as_str)
        .unwrap_or(meta.model)
        .trim();
    let tag_style_raw = tts_cfg
        .get("fishTagStyle")
        .and_then(Value::as_str)
        .unwrap_or("brackets")
        .trim()
        .to_ascii_lowercase();
    let fish_tag_style = if VALID_FISH_TAG_STYLES.contains(&tag_style_raw.as_str()) {
        tag_style_raw.as_str()
    } else {
        "brackets"
    };

    if meta.kind == "fish" {
        if fish_tag_style == "none" {
            return speech_model_spec_by_id("fish_plain");
        }
        let m_lower = model.to_ascii_lowercase();
        let is_s1 = m_lower == "s1"
            || m_lower.starts_with("s1 ")
            || m_lower.starts_with("s1-")
            || m_lower.contains("speech-1");
        if fish_tag_style == "parens" || is_s1 {
            return speech_model_spec_by_id("fish_s1");
        }
        return speech_model_spec_by_id("fish_s2");
    }
    if provider == "openai_compat_cloud" {
        speech_model_spec_by_id("openai_tts")
    } else {
        speech_model_spec_by_id("qwen3_tts")
    }
}

pub fn sanitize_model_tone_tag(raw_tag: &str, model_spec: Option<&SpeechModelSpec>) -> String {
    let mut s = raw_tag
        .trim()
        .trim_start_matches(['[', '('])
        .trim_end_matches([']', ')'])
        .trim()
        .to_string();
    if s.is_empty() {
        return String::new();
    }
    if let Some((first, _)) = s.split_once(',') {
        s = first.trim().to_string();
    }
    let truncated: String = s.chars().take(TONE_TAG_MAX_CHARS).collect();
    s = truncated.trim().to_string();
    if s.is_empty() {
        return String::new();
    }
    if let Some(spec) = model_spec {
        if spec.id == "fish_s1" {
            let lower = s.to_ascii_lowercase();
            let mapped = match lower.as_str() {
                "happy" | "cheerful" => Some("joyful"),
                "playful" => Some("delighted"),
                "soft" | "gentle" | "softly" => Some("soft tone"),
                "affectionate" => Some("empathetic"),
                "shy" => Some("embarrassed"),
                "calm" | "tired" => Some("relaxed"),
                "quiet" => Some("whispering"),
                "fearful" => Some("scared"),
                "hesitant" => Some("reluctant"),
                "sarcastic" => Some("scornful"),
                "cold" => Some("indifferent"),
                "crying" => Some("sobbing"),
                "breathless" => Some("panting"),
                "melancholic" => Some("depressed"),
                "serious" => Some("confident"),
                _ => None,
            };
            if let Some(alias) = mapped {
                return alias.to_string();
            }
            if let Some(exact) = FISH_S1_TAGS.iter().find(|t| t.eq_ignore_ascii_case(&lower)) {
                return (*exact).to_string();
            }
            return lower;
        }
    }
    s
}

pub fn normalize_tts_endpoint_url(raw_url: &str, provider: &str) -> String {
    let raw = raw_url.trim();
    if raw.is_empty() {
        return String::new();
    }
    let lower = raw.to_ascii_lowercase();
    let candidate = if lower.starts_with("http://") || lower.starts_with("https://") {
        raw.to_string()
    } else {
        format!("http://{raw}")
    };
    let Ok(mut parsed) = Url::parse(&candidate) else {
        return raw.trim_end_matches('/').to_string();
    };
    let meta = tts_provider_meta(provider);
    let suffix = if meta.kind == "fish" {
        "/v1/tts"
    } else {
        "/v1/audio/speech"
    };
    let v1_tail = if meta.kind == "fish" {
        "/tts"
    } else {
        "/audio/speech"
    };
    let p = parsed.path().trim_end_matches('/');
    let next_p = if p.is_empty() {
        suffix.to_string()
    } else if p == "/v1" {
        format!("/v1{v1_tail}")
    } else {
        p.to_string()
    };
    parsed.set_path(&next_p);
    parsed.to_string()
}
