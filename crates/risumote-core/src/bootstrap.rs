// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! Single compile-time embed and cached accessors for `web/bootstrap-constants.json`.

use std::sync::OnceLock;

use serde_json::Value;

pub const BOOTSTRAP_CONSTANTS_JSON: &str = include_str!("../../../web/bootstrap-constants.json");

const FALLBACK_CONTINUE_TEXT: &str = "직전 상황을 이어서 묘사하세요.";

pub fn bootstrap_raw() -> &'static Value {
    static CACHE: OnceLock<Value> = OnceLock::new();
    CACHE.get_or_init(|| {
        serde_json::from_str(BOOTSTRAP_CONSTANTS_JSON)
            .expect("valid embedded web/bootstrap-constants.json")
    })
}

pub fn empty_input_continue_text() -> &'static str {
    bootstrap_raw()
        .get("emptyInputContinueText")
        .and_then(|v| v.as_str())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(FALLBACK_CONTINUE_TEXT)
}

pub fn ai_provider_presets_value() -> &'static Value {
    static EMPTY: OnceLock<Value> = OnceLock::new();
    bootstrap_raw()
        .get("aiProviderPresets")
        .unwrap_or_else(|| EMPTY.get_or_init(|| Value::Array(Vec::new())))
}
