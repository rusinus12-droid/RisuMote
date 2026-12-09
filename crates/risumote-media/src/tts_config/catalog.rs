// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt

use serde_json::{json, Value};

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
