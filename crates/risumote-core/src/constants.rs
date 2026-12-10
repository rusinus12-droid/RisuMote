// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! Centralized protocol, endpoint, file-naming, and default constants shared across workspace crates.

pub const HEADER_TOKEN: &str = "x-risumote-token";
pub const HEADER_LEGACY_TOKEN: &str = "x-risustand-token";
pub const HEADER_TOKEN_TITLE: &str = "X-RisuMote-Token";
pub const HEADER_LEGACY_TOKEN_TITLE: &str = "X-RisuStand-Token";
pub const HEADER_ANTHROPIC_VERSION: &str = "anthropic-version";
pub const ANTHROPIC_API_VERSION: &str = "2023-06-01";
pub const BEARER_PREFIX: &str = "bearer ";

pub const TEMP_FILE_PREFIX: &str = ".rs-tmp-";
pub const RISUMOTE_DOT_PREFIX: &str = ".risumote-";
pub const RISUSTAND_DOT_PREFIX: &str = ".risustand-";

pub const DEFAULT_OPENAI_CHAT_URL: &str = "https://api.openai.com/v1/chat/completions";
pub const DEFAULT_ANTHROPIC_MESSAGES_URL: &str = "https://api.anthropic.com/v1/messages";
pub const DEFAULT_GEMINI_API_BASE: &str = "https://generativelanguage.googleapis.com/v1beta";
pub const OLLAMA_DEFAULT_PORT: &str = "11434";
pub const LMSTUDIO_DEFAULT_PORT: &str = "1234";
pub const BUNDLED_LEAVE_PRESET_ID: &str = "bundled:leave";

pub const DEFAULT_IMAGE_WIDTH: u32 = 1024;
pub const DEFAULT_IMAGE_HEIGHT: u32 = 1024;
pub const DEFAULT_IMAGE_STEPS: u32 = 28;
pub const DEFAULT_IMAGE_SCALE: f64 = 5.0;
pub const DEFAULT_COMFY_TIMEOUT_MS: u64 = 120_000;
pub const DEFAULT_TTS_TIMEOUT_MS: u64 = 60_000;
pub const DEFAULT_EMBED_TIMEOUT_MS: u64 = 30_000;
pub const DEFAULT_EMBED_MODEL: &str = "text-embedding-3-small";
pub const DEFAULT_OLLAMA_EMBED_URL: &str = "http://localhost:11434/api/embed";
pub const DEFAULT_OLLAMA_EMBED_MODEL: &str = "nomic-embed-text";
pub const DEFAULT_CLAUDE_MAX_TOKENS: &str = "4096";

pub const MEDIA_EXTENSIONS: &[&str] = &[
    "png", "jpg", "jpeg", "webp", "gif", "bmp", "svg", "avif", "apng", "mp4", "webm", "mp3", "wav",
    "ogg", "m4a",
];
