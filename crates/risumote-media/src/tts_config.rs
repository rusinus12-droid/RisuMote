// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! TTS configuration schema, normalization, endpoint presets, and speech model specs.

use std::collections::{HashMap, HashSet};

use risumote_core::config::mask_key;
use serde_json::{json, Map, Value};
use url::Url;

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

#[derive(Debug, Clone, Copy)]
pub struct TtsProviderMeta {
    pub label: &'static str,
    pub api_url: &'static str,
    pub model: &'static str,
    pub kind: &'static str,
    pub is_local: bool,
}

pub fn tts_provider_meta(provider: &str) -> TtsProviderMeta {
    match provider {
        "openai_compat_local" => TtsProviderMeta {
            label: "OpenAI 호환 로컬 허브 (LocalAI / TTS-WebUI / vLLM-Omni / Qwen3-TTS)",
            api_url: "http://127.0.0.1:8881/v1/audio/speech",
            model: "tts-1",
            kind: "openai_compat",
            is_local: true,
        },
        "fish_cloud" => TtsProviderMeta {
            label: "Fish Audio Cloud (상용 · api.fish.audio)",
            api_url: "https://api.fish.audio/v1/tts",
            model: "s2-pro",
            kind: "fish",
            is_local: false,
        },
        "openai_compat_cloud" => TtsProviderMeta {
            label: "OpenAI TTS / 호환 상용 API (gpt-4o-mini-tts 등)",
            api_url: "https://api.openai.com/v1/audio/speech",
            model: "gpt-4o-mini-tts",
            kind: "openai_compat",
            is_local: false,
        },
        _ => TtsProviderMeta {
            label: "Fish Speech 로컬 (기본 · /v1/tts)",
            api_url: "http://127.0.0.1:8080/v1/tts",
            model: "s2-pro",
            kind: "fish",
            is_local: true,
        },
    }
}

pub fn tts_endpoint_presets() -> Value {
    json!([
        {
            "id": "fish_local_8081",
            "label": "Fish Speech S2-Pro 로컬 (127.0.0.1:8081)",
            "provider": "fish_local",
            "apiUrl": "http://127.0.0.1:8081/v1/tts",
            "model": "s2-pro",
            "fishTagStyle": "brackets",
        },
        {
            "id": "fish_local_8080",
            "label": "Fish Speech 로컬 기본 (127.0.0.1:8080)",
            "provider": "fish_local",
            "apiUrl": "http://127.0.0.1:8080/v1/tts",
            "model": "s2-pro",
            "fishTagStyle": "brackets",
        },
        {
            "id": "localai_8080",
            "label": "LocalAI 로컬 허브 (127.0.0.1:8080)",
            "provider": "openai_compat_local",
            "apiUrl": "http://127.0.0.1:8080/v1/audio/speech",
            "model": "fish-speech-s2-pro",
            "fishTagStyle": "none",
        },
        {
            "id": "qwen3_8881",
            "label": "Qwen3-TTS FastAPI 로컬 (127.0.0.1:8881)",
            "provider": "openai_compat_local",
            "apiUrl": "http://127.0.0.1:8881/v1/audio/speech",
            "model": "tts-1",
            "fishTagStyle": "none",
        },
        {
            "id": "vllm_8000",
            "label": "vLLM-Omni / TTS-WebUI 로컬 (127.0.0.1:8000)",
            "provider": "openai_compat_local",
            "apiUrl": "http://127.0.0.1:8000/v1/audio/speech",
            "model": "fishaudio/s2-pro",
            "fishTagStyle": "none",
        },
        {
            "id": "fish_cloud",
            "label": "Fish Audio Cloud (상용 · api.fish.audio)",
            "provider": "fish_cloud",
            "apiUrl": "https://api.fish.audio/v1/tts",
            "model": "s2-pro",
            "fishTagStyle": "brackets",
        },
        {
            "id": "openai_cloud",
            "label": "OpenAI TTS (상용 · gpt-4o-mini-tts)",
            "provider": "openai_compat_cloud",
            "apiUrl": "https://api.openai.com/v1/audio/speech",
            "model": "gpt-4o-mini-tts",
            "fishTagStyle": "none",
        },
    ])
}

#[derive(Debug, Clone)]
pub struct BuiltinVoiceRef {
    pub id: &'static str,
    pub label: &'static str,
    pub gender: &'static str,
}

pub const OPENAI_BUILTIN_VOICES: &[BuiltinVoiceRef] = &[
    BuiltinVoiceRef {
        id: "alloy",
        label: "Alloy · 중성/균형 (OpenAI)",
        gender: "neutral",
    },
    BuiltinVoiceRef {
        id: "ash",
        label: "Ash · 남성/차분 (OpenAI)",
        gender: "male",
    },
    BuiltinVoiceRef {
        id: "ballad",
        label: "Ballad · 남성/부드러움 (OpenAI)",
        gender: "male",
    },
    BuiltinVoiceRef {
        id: "coral",
        label: "Coral · 여성/따뜻함 (OpenAI)",
        gender: "female",
    },
    BuiltinVoiceRef {
        id: "echo",
        label: "Echo · 남성/중저음 (OpenAI)",
        gender: "male",
    },
    BuiltinVoiceRef {
        id: "fable",
        label: "Fable · 중성/서사적 (OpenAI)",
        gender: "neutral",
    },
    BuiltinVoiceRef {
        id: "nova",
        label: "Nova · 여성/밝고 선명 (OpenAI)",
        gender: "female",
    },
    BuiltinVoiceRef {
        id: "onyx",
        label: "Onyx · 남성/낮고 중후 (OpenAI)",
        gender: "male",
    },
    BuiltinVoiceRef {
        id: "sage",
        label: "Sage · 여성/지적·차분 (OpenAI)",
        gender: "female",
    },
    BuiltinVoiceRef {
        id: "shimmer",
        label: "Shimmer · 여성/맑고 부드러움 (OpenAI)",
        gender: "female",
    },
    BuiltinVoiceRef {
        id: "verse",
        label: "Verse · 남성/표현력 (OpenAI)",
        gender: "male",
    },
];

pub const QWEN_BUILTIN_VOICES: &[BuiltinVoiceRef] = &[
    BuiltinVoiceRef {
        id: "Sohee",
        label: "Sohee · 소희 / 한국어 여성 (Qwen3)",
        gender: "female",
    },
    BuiltinVoiceRef {
        id: "Vivian",
        label: "Vivian · 여성 (Qwen3)",
        gender: "female",
    },
    BuiltinVoiceRef {
        id: "Serena",
        label: "Serena · 여성 (Qwen3)",
        gender: "female",
    },
    BuiltinVoiceRef {
        id: "Ono_Anna",
        label: "Ono_Anna · 일본어 여성 (Qwen3)",
        gender: "female",
    },
    BuiltinVoiceRef {
        id: "Ryan",
        label: "Ryan · 남성 (Qwen3)",
        gender: "male",
    },
    BuiltinVoiceRef {
        id: "Aiden",
        label: "Aiden · 남성 (Qwen3)",
        gender: "male",
    },
    BuiltinVoiceRef {
        id: "Dylan",
        label: "Dylan · 남성 (Qwen3)",
        gender: "male",
    },
    BuiltinVoiceRef {
        id: "Uncle_Fu",
        label: "Uncle_Fu · 중년 남성 (Qwen3)",
        gender: "male",
    },
    BuiltinVoiceRef {
        id: "Eric",
        label: "Eric · 남성 (Qwen3)",
        gender: "male",
    },
];

pub fn builtin_voices_for_group(group: &str) -> Vec<Value> {
    let slice = match group {
        "openai" => OPENAI_BUILTIN_VOICES,
        "qwen" => QWEN_BUILTIN_VOICES,
        _ => &[],
    };
    slice
        .iter()
        .map(|v| {
            json!({
                "id": v.id,
                "label": v.label,
                "gender": v.gender,
                "source": "builtin",
            })
        })
        .collect()
}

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
    let truncated: String = s.chars().take(40).collect();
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
    match v? {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s.trim().parse::<f64>().ok(),
        _ => None,
    }
    .filter(|x| x.is_finite())
}

pub fn clamp_f64(v: Option<&Value>, fallback: f64, min: f64, max: f64) -> f64 {
    val_f64(v).unwrap_or(fallback).clamp(min, max)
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

fn normalize_voice_profile_entry(raw: &Value) -> Option<Value> {
    if let Some(s) = raw.as_str() {
        let id = clamp_chars(s.trim(), 160);
        if id.is_empty() {
            return None;
        }
        let label = clamp_chars(&id, 120);
        return Some(json!({ "id": id, "label": label, "gender": "neutral" }));
    }
    let obj = raw.as_object()?;
    let raw_id = val_str(
        obj.get("id")
            .or_else(|| obj.get("voiceId"))
            .or_else(|| obj.get("referenceId")),
    );
    let id = clamp_chars(raw_id.trim(), 160);
    if id.is_empty() {
        return None;
    }
    let raw_label = val_str(obj.get("label").or_else(|| obj.get("name")));
    let label_trimmed = raw_label.trim();
    let label = if label_trimmed.is_empty() {
        id.clone()
    } else {
        clamp_chars(label_trimmed, 120)
    };
    let gender = normalize_gender(&val_str(obj.get("gender")));
    Some(json!({ "id": id, "label": label, "gender": gender }))
}

fn is_qwen_voice_entry(entry: &Value) -> bool {
    let id = entry.get("id").and_then(Value::as_str).unwrap_or("").trim();
    let label = entry
        .get("label")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim();
    if QWEN_BUILTIN_VOICES
        .iter()
        .any(|v| v.id.eq_ignore_ascii_case(id))
    {
        return true;
    }
    id.to_ascii_lowercase().contains("qwen") || label.to_ascii_lowercase().contains("qwen")
}

pub fn normalize_voice_profiles(raw: &Value) -> Value {
    let mut out = json!({ "fish": [], "openai": [], "qwen": [] });
    let Some(obj) = raw.as_object() else {
        return out;
    };
    let mut seen: HashMap<&str, HashSet<String>> = HashMap::from([
        ("fish", HashSet::new()),
        ("openai", HashSet::new()),
        ("qwen", HashSet::new()),
    ]);

    let mut push_unique = |group: &'static str, item: &Value| {
        let Some(entry) = normalize_voice_profile_entry(item) else {
            return;
        };
        let id = entry
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        if let Some(set) = seen.get_mut(group) {
            if !set.insert(id) {
                return;
            }
        }
        if let Some(arr) = out.get_mut(group).and_then(Value::as_array_mut) {
            arr.push(entry);
        }
    };

    for group in ["fish", "openai", "qwen"] {
        if let Some(arr) = obj.get(group).and_then(Value::as_array) {
            for item in arr {
                push_unique(group, item);
            }
        }
    }
    if let Some(legacy_arr) = obj.get("openai_qwen").and_then(Value::as_array) {
        for item in legacy_arr {
            if let Some(entry) = normalize_voice_profile_entry(item) {
                let grp = if is_qwen_voice_entry(&entry) {
                    "qwen"
                } else {
                    "openai"
                };
                push_unique(grp, &entry);
            }
        }
    }
    out
}

fn strip_room_suffix(raw: &str) -> String {
    let s = raw.trim();
    if let Some(colon) = s.rfind(":r") {
        let suffix = &s[colon + 2..];
        if !suffix.is_empty() && suffix.chars().all(|c| c.is_ascii_digit()) {
            return s[..colon].trim().to_string();
        }
    }
    s.to_string()
}

pub fn build_tts_bot_key_str(raw: &str) -> String {
    let s = raw.trim();
    if s.is_empty() || s == "__global__" {
        return String::new();
    }
    clamp_chars(&strip_room_suffix(s), 160)
}

pub fn build_tts_bot_key(input: &Value) -> String {
    if let Some(s) = input.as_str() {
        return build_tts_bot_key_str(s);
    }
    let Some(obj) = input.as_object() else {
        return String::new();
    };
    let char_ctx = obj.get("charContext").and_then(Value::as_object);
    let raw_id = char_ctx
        .and_then(|c| c.get("charId").or_else(|| c.get("chaId")))
        .or_else(|| obj.get("botKey"))
        .or_else(|| obj.get("chaId"))
        .or_else(|| obj.get("charId"))
        .map(|v| val_str(Some(v)))
        .unwrap_or_default();
    let clean_id = raw_id.trim();
    if !clean_id.is_empty() && clean_id != "__global__" {
        return clamp_chars(&strip_room_suffix(clean_id), 160);
    }
    if let Some(idx_val) = obj.get("charIndex").or_else(|| obj.get("index")) {
        if let Some(idx) = val_f64(Some(idx_val)).map(|x| x.trunc() as i64) {
            if idx >= 0 {
                return format!("c{idx}");
            }
        }
    }
    let char_name = val_str(
        obj.get("charName")
            .or_else(|| char_ctx.and_then(|c| c.get("name")))
            .or_else(|| obj.get("name")),
    );
    let trimmed = char_name.trim();
    if !trimmed.is_empty() {
        return clamp_chars(&format!("name:{trimmed}"), 160);
    }
    String::new()
}

pub fn build_tts_chat_key(snap: &Value) -> String {
    if !snap.is_object() {
        return String::new();
    }
    let char_part = build_tts_bot_key(snap);
    let chat_part = if let Some(idx) = snap
        .get("chatIndex")
        .and_then(|v| val_f64(Some(v)))
        .map(|x| x.trunc() as i64)
        .filter(|&i| i >= 0)
    {
        format!("r{idx}")
    } else {
        val_str(snap.get("chatUuid").or_else(|| snap.get("chatId")))
            .trim()
            .to_string()
    };
    if char_part.is_empty() || chat_part.is_empty() {
        return String::new();
    }
    clamp_chars(&format!("{char_part}:{chat_part}"), 200)
}

pub fn default_tts_config() -> Value {
    json!({
        "enabled": true,
        "provider": "fish_local",
        "apiUrl": "",
        "apiKey": "",
        "model": "s2-pro",
        "fishTagStyle": "brackets",
        "format": "mp3",
        "parseMode": "hybrid",
        "llmSource": "translator",
        "timeoutMs": 60_000,
        "narration": {
            "voiceId": "",
            "gender": "neutral",
            "toneTag": "calm",
            "instruction": "차분하고 몰입감 있는 소설 나레이터 톤으로 읽어주세요.",
            "speed": 0.96,
            "temperature": 0.72,
            "topP": 0.75,
        },
        "defaultVoices": {
            "female": {
                "voiceId": "",
                "dialogueToneTag": "",
                "thoughtToneTag": "whispering",
                "dialogueInstruction": "자연스럽고 생동감 있는 여성 대화 톤.",
                "thoughtInstruction": "속으로 조용히 생각하는 낮고 속삭이는 독백 톤.",
                "speed": 1.0,
                "thoughtSpeed": 0.94,
                "temperature": 0.8,
                "topP": 0.8,
            },
            "male": {
                "voiceId": "",
                "dialogueToneTag": "",
                "thoughtToneTag": "whispering",
                "dialogueInstruction": "자연스럽고 안정감 있는 남성 대화 톤.",
                "thoughtInstruction": "속으로 조용히 생각하는 낮고 차분한 독백 톤.",
                "speed": 1.0,
                "thoughtSpeed": 0.94,
                "temperature": 0.8,
                "topP": 0.8,
            },
            "neutral": {
                "voiceId": "",
                "dialogueToneTag": "",
                "thoughtToneTag": "whispering",
                "dialogueInstruction": "자연스러운 대화 톤.",
                "thoughtInstruction": "조용한 속마음 톤.",
                "speed": 1.0,
                "thoughtSpeed": 0.94,
                "temperature": 0.8,
                "topP": 0.8,
            },
        },
        "characterVoicesEnabled": true,
        "autoLearnBotProfiles": true,
        "characters": [],
        "botCharacters": {},
        "chatCharacters": {},
        "voiceProfiles": {
            "fish": [],
            "openai": [],
            "qwen": [],
        },
        "effects": {
            "thoughtFxEnabled": true,
            "thoughtReverbMix": 0.32,
            "thoughtFilterHz": 2800,
            "thoughtGain": 0.85,
            "thoughtRate": 0.95,
            "narrationGain": 0.92,
            "narrationRate": 0.96,
            "dialogueGain": 1.0,
            "masterRate": 1.0,
        },
    })
}

fn normalize_voice_preset(raw: Option<&Value>, def: &Value) -> Value {
    let src = raw.and_then(Value::as_object);
    let get_str_or = |key: &str| -> String {
        match src.and_then(|o| o.get(key)).filter(|v| !v.is_null()) {
            Some(v) => val_str(Some(v)).trim().to_string(),
            None => val_str(def.get(key)).trim().to_string(),
        }
    };
    json!({
        "voiceId": src.and_then(|o| o.get("voiceId")).map(|v| val_str(Some(v))).unwrap_or_default().trim(),
        "dialogueToneTag": get_str_or("dialogueToneTag"),
        "thoughtToneTag": get_str_or("thoughtToneTag"),
        "dialogueInstruction": get_str_or("dialogueInstruction"),
        "thoughtInstruction": get_str_or("thoughtInstruction"),
        "speed": clamp_f64(src.and_then(|o| o.get("speed")), val_f64(def.get("speed")).unwrap_or(1.0), 0.5, 2.0),
        "thoughtSpeed": clamp_f64(src.and_then(|o| o.get("thoughtSpeed")), val_f64(def.get("thoughtSpeed")).unwrap_or(0.94), 0.5, 2.0),
        "temperature": clamp_f64(src.and_then(|o| o.get("temperature")), val_f64(def.get("temperature")).unwrap_or(0.8), 0.1, 1.2),
        "topP": clamp_f64(src.and_then(|o| o.get("topP")), val_f64(def.get("topP")).unwrap_or(0.8), 0.1, 1.0),
    })
}

pub fn normalize_speech_tags_by_model(raw_map: Option<&Value>) -> Value {
    let mut out = Map::new();
    let Some(obj) = raw_map.and_then(Value::as_object) else {
        return Value::Object(out);
    };
    for &key in VALID_SPEECH_MODEL_SPEC_IDS {
        let Some(src) = obj.get(key).and_then(Value::as_object) else {
            continue;
        };
        let d_tag = clamp_chars(
            val_str(
                src.get("dialogueTag")
                    .or_else(|| src.get("dialogueToneTag")),
            )
            .trim(),
            60,
        );
        let t_tag = clamp_chars(
            val_str(src.get("thoughtTag").or_else(|| src.get("thoughtToneTag"))).trim(),
            60,
        );
        let d_instr = clamp_chars(val_str(src.get("dialogueInstruction")).trim(), 260);
        let t_instr = clamp_chars(val_str(src.get("thoughtInstruction")).trim(), 260);
        if !d_tag.is_empty() || !t_tag.is_empty() || !d_instr.is_empty() || !t_instr.is_empty() {
            out.insert(
                key.to_string(),
                json!({
                    "dialogueTag": d_tag,
                    "thoughtTag": t_tag,
                    "dialogueInstruction": d_instr,
                    "thoughtInstruction": t_instr,
                }),
            );
        }
    }
    Value::Object(out)
}

pub fn normalize_character_voice(raw: &Value, idx: usize) -> Option<Value> {
    let obj = raw.as_object()?;
    let name = val_str(obj.get("name")).trim().to_string();
    if name.is_empty() {
        return None;
    }
    let aliases: Vec<String> = if let Some(arr) = obj.get("aliases").and_then(Value::as_array) {
        arr.iter()
            .map(|a| val_str(Some(a)).trim().to_string())
            .filter(|s| !s.is_empty())
            .collect()
    } else {
        val_str(obj.get("aliases"))
            .split(',')
            .map(|a| a.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect()
    };
    let id = {
        let s = val_str(obj.get("id")).trim().to_string();
        if s.is_empty() {
            format!("tts-char-{}", idx + 1)
        } else {
            s
        }
    };
    let d_tag = val_str(
        obj.get("dialogueToneTag")
            .or_else(|| obj.get("dialogueTag")),
    )
    .trim()
    .to_string();
    let t_tag = match obj
        .get("thoughtToneTag")
        .or_else(|| obj.get("thoughtTag"))
        .filter(|v| !v.is_null())
    {
        Some(v) => val_str(Some(v)).trim().to_string(),
        None => "whispering".to_string(),
    };
    let updated_at = val_f64(obj.get("updatedAt"))
        .filter(|&n| n > 0.0)
        .map(|n| n.trunc() as u64)
        .unwrap_or(0);

    Some(json!({
        "id": id,
        "name": name,
        "aliases": aliases,
        "gender": normalize_gender(&val_str(obj.get("gender"))),
        "voiceGroup": normalize_voice_group(&val_str(obj.get("voiceGroup")), ""),
        "voiceId": val_str(obj.get("voiceId")).trim(),
        "personality": clamp_chars(val_str(obj.get("personality")).trim(), 280),
        "speechStyle": clamp_chars(val_str(obj.get("speechStyle")).trim(), 280),
        "dialogueToneTag": d_tag,
        "thoughtToneTag": t_tag,
        "dialogueInstruction": clamp_chars(val_str(obj.get("dialogueInstruction")).trim(), 260),
        "thoughtInstruction": clamp_chars(val_str(obj.get("thoughtInstruction")).trim(), 260),
        "speechTagsByModel": normalize_speech_tags_by_model(obj.get("speechTagsByModel")),
        "speed": clamp_f64(obj.get("speed"), 1.0, 0.5, 2.0),
        "thoughtSpeed": clamp_f64(obj.get("thoughtSpeed"), 0.94, 0.5, 2.0),
        "autoGenerated": obj.get("autoGenerated").and_then(Value::as_bool).unwrap_or(false),
        "updatedAt": updated_at,
    }))
}

pub fn normalize_bot_characters_map(raw_bot_chars: Option<&Value>) -> Value {
    let mut out = Map::new();
    let Some(obj) = raw_bot_chars.and_then(Value::as_object) else {
        return Value::Object(out);
    };
    for (raw_key, raw_val) in obj {
        let bot_key = build_tts_bot_key_str(raw_key);
        if bot_key.is_empty() {
            continue;
        }
        let raw_list = if let Some(arr) = raw_val.as_array() {
            arr
        } else if let Some(arr) = raw_val.get("characters").and_then(Value::as_array) {
            arr
        } else {
            continue;
        };
        let mut seen = HashSet::new();
        let mut characters = Vec::new();
        for (i, item) in raw_list.iter().enumerate() {
            let Some(norm) = normalize_character_voice(item, i) else {
                continue;
            };
            let lower = norm["name"].as_str().unwrap_or("").to_ascii_lowercase();
            if seen.insert(lower) {
                characters.push(norm);
            }
        }
        let bot_name = raw_val
            .as_object()
            .and_then(|o| o.get("botName"))
            .map(|v| clamp_chars(val_str(Some(v)).trim(), 120))
            .unwrap_or_default();
        let updated_at = raw_val
            .as_object()
            .and_then(|o| o.get("updatedAt"))
            .and_then(|v| val_f64(Some(v)))
            .map(|n| n.max(0.0).trunc() as u64)
            .unwrap_or(0);
        out.insert(
            bot_key.clone(),
            json!({
                "botKey": bot_key,
                "botName": bot_name,
                "updatedAt": updated_at,
                "characters": characters,
            }),
        );
    }
    Value::Object(out)
}

pub fn normalize_tts_config(raw: &Value) -> Value {
    let def = default_tts_config();
    let Some(obj) = raw.as_object() else {
        return def;
    };

    let prov_raw = val_str(obj.get("provider")).trim().to_ascii_lowercase();
    let provider = if VALID_PROVIDERS.contains(&prov_raw.as_str()) {
        prov_raw.as_str()
    } else {
        "fish_local"
    };
    let meta = tts_provider_meta(provider);

    let fmt_raw = val_str(obj.get("format")).trim().to_ascii_lowercase();
    let format = if VALID_FORMATS.contains(&fmt_raw.as_str()) {
        fmt_raw.as_str()
    } else {
        "mp3"
    };

    let ts_raw = val_str(obj.get("fishTagStyle")).trim().to_ascii_lowercase();
    let fish_tag_style = if VALID_FISH_TAG_STYLES.contains(&ts_raw.as_str()) {
        ts_raw.as_str()
    } else {
        "brackets"
    };

    let pm_raw = val_str(obj.get("parseMode")).trim().to_ascii_lowercase();
    let parse_mode = if VALID_PARSE_MODES.contains(&pm_raw.as_str()) {
        pm_raw.as_str()
    } else {
        "hybrid"
    };

    let ls_raw = val_str(obj.get("llmSource")).trim().to_ascii_lowercase();
    let llm_source = if VALID_LLM_SOURCES.contains(&ls_raw.as_str()) {
        ls_raw.as_str()
    } else {
        "translator"
    };

    let nar_src = obj.get("narration").and_then(Value::as_object);
    let nar_def = &def["narration"];
    let narration = json!({
        "voiceId": nar_src.and_then(|o| o.get("voiceId")).map(|v| val_str(Some(v))).unwrap_or_default().trim(),
        "gender": normalize_gender(&nar_src.and_then(|o| o.get("gender")).map(|v| val_str(Some(v))).unwrap_or_else(|| "neutral".into())),
        "toneTag": nar_src.and_then(|o| o.get("toneTag")).filter(|v| !v.is_null()).map(|v| val_str(Some(v)).trim().to_string()).unwrap_or_else(|| val_str(nar_def.get("toneTag"))),
        "instruction": nar_src.and_then(|o| o.get("instruction")).filter(|v| !v.is_null()).map(|v| val_str(Some(v)).trim().to_string()).unwrap_or_else(|| val_str(nar_def.get("instruction"))),
        "speed": clamp_f64(nar_src.and_then(|o| o.get("speed")), 0.96, 0.5, 2.0),
        "temperature": clamp_f64(nar_src.and_then(|o| o.get("temperature")), 0.72, 0.1, 1.2),
        "topP": clamp_f64(nar_src.and_then(|o| o.get("topP")), 0.75, 0.1, 1.0),
    });

    let dv_src = obj.get("defaultVoices").and_then(Value::as_object);
    let default_voices = json!({
        "female": normalize_voice_preset(dv_src.and_then(|o| o.get("female")), &def["defaultVoices"]["female"]),
        "male": normalize_voice_preset(dv_src.and_then(|o| o.get("male")), &def["defaultVoices"]["male"]),
        "neutral": normalize_voice_preset(dv_src.and_then(|o| o.get("neutral")), &def["defaultVoices"]["neutral"]),
    });

    let mut characters = Vec::new();
    let mut seen_names = HashSet::new();
    if let Some(arr) = obj.get("characters").and_then(Value::as_array) {
        for (i, item) in arr.iter().enumerate() {
            if let Some(c) = normalize_character_voice(item, i) {
                let lower = c["name"].as_str().unwrap_or("").to_ascii_lowercase();
                if seen_names.insert(lower) {
                    characters.push(c);
                }
            }
        }
    }
    // Migrate legacy `chatCharacters` into global `characters`
    if let Some(cc) = obj.get("chatCharacters").and_then(Value::as_object) {
        for v in cc.values() {
            if let Some(arr) = v.as_array() {
                for item in arr {
                    if let Some(c) = normalize_character_voice(item, characters.len()) {
                        let lower = c["name"].as_str().unwrap_or("").to_ascii_lowercase();
                        if seen_names.insert(lower) {
                            characters.push(c);
                        }
                    }
                }
            }
        }
    }

    let voice_profiles = obj
        .get("voiceProfiles")
        .map(normalize_voice_profiles)
        .unwrap_or_else(|| json!({ "fish": [], "openai": [], "qwen": [] }));
    let bot_characters = normalize_bot_characters_map(obj.get("botCharacters"));

    let fx_src = obj.get("effects").and_then(Value::as_object);
    let effects = json!({
        "thoughtFxEnabled": fx_src.and_then(|o| o.get("thoughtFxEnabled")).and_then(Value::as_bool).unwrap_or(true),
        "thoughtReverbMix": clamp_f64(fx_src.and_then(|o| o.get("thoughtReverbMix")), 0.32, 0.0, 1.0),
        "thoughtFilterHz": clamp_f64(fx_src.and_then(|o| o.get("thoughtFilterHz")), 2800.0, 600.0, 12000.0).trunc() as i64,
        "thoughtGain": clamp_f64(fx_src.and_then(|o| o.get("thoughtGain")), 0.85, 0.1, 1.5),
        "thoughtRate": clamp_f64(fx_src.and_then(|o| o.get("thoughtRate")), 0.95, 0.6, 1.4),
        "narrationGain": clamp_f64(fx_src.and_then(|o| o.get("narrationGain")), 0.92, 0.1, 1.5),
        "narrationRate": clamp_f64(fx_src.and_then(|o| o.get("narrationRate")), 0.96, 0.6, 1.4),
        "dialogueGain": clamp_f64(fx_src.and_then(|o| o.get("dialogueGain")), 1.0, 0.1, 1.5),
        "masterRate": clamp_f64(fx_src.and_then(|o| o.get("masterRate")), 1.0, 0.6, 1.6),
    });

    let model = obj
        .get("model")
        .filter(|v| !v.is_null())
        .map(|v| val_str(Some(v)).trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| meta.model.to_string());

    json!({
        "enabled": obj.get("enabled").and_then(Value::as_bool).unwrap_or(true),
        "provider": provider,
        "apiUrl": normalize_tts_endpoint_url(&val_str(obj.get("apiUrl")), provider),
        "apiKey": val_str(obj.get("apiKey")).trim(),
        "model": model,
        "fishTagStyle": fish_tag_style,
        "format": format,
        "parseMode": parse_mode,
        "llmSource": llm_source,
        "timeoutMs": clamp_f64(obj.get("timeoutMs"), 60_000.0, 5_000.0, 180_000.0).trunc() as i64,
        "narration": narration,
        "defaultVoices": default_voices,
        "characterVoicesEnabled": obj.get("characterVoicesEnabled").and_then(Value::as_bool).unwrap_or(true),
        "autoLearnBotProfiles": obj.get("autoLearnBotProfiles").and_then(Value::as_bool).unwrap_or(true),
        "characters": characters,
        "botCharacters": bot_characters,
        "chatCharacters": {},
        "voiceProfiles": voice_profiles,
        "effects": effects,
    })
}

pub fn sanitize_tts_for_client(raw: &Value) -> Value {
    let mut cfg = normalize_tts_config(raw);
    if let Some(obj) = cfg.as_object_mut() {
        let key = obj
            .remove("apiKey")
            .and_then(|v| v.as_str().map(str::to_string))
            .unwrap_or_default();
        obj.insert("hasKey".into(), Value::Bool(!key.is_empty()));
        obj.insert("keyPreview".into(), Value::String(mask_key(&key)));
    }
    cfg
}

#[cfg(test)]
mod tests {
    use super::*;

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
