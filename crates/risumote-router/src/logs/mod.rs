// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! Request logging, secret redaction, and Prompt Cache Guard integration.

mod redact;
mod store;

pub use redact::{
    redact_url_secrets, safe_json_for_log, sanitize_log_headers, sanitize_log_messages,
    strip_data_uri_base64, truncate_log_text, SanitizedLogMessage,
};
pub use risumote_core::iso_utc_now;
pub use store::{
    summarize_request_log, RequestLogEntry, RequestLogInput, RequestLogStore,
    REQUEST_LOG_BODY_CHAR_LIMIT, REQUEST_LOG_MAX, REQUEST_LOG_MSG_CHAR_LIMIT,
    REQUEST_LOG_RESP_CHAR_LIMIT,
};

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::collections::BTreeMap;

    #[test]
    fn redacts_headers_and_json_secrets() {
        let mut hdrs = BTreeMap::new();
        hdrs.insert("Authorization".into(), "Bearer sk-123456".into());
        hdrs.insert("x-api-key".into(), "ant-secret".into());
        hdrs.insert("Content-Type".into(), "application/json".into());
        let san = sanitize_log_headers(&hdrs);
        assert_eq!(san["Authorization"], "Bearer [REDACTED]");
        assert_eq!(san["x-api-key"], "[REDACTED]");
        assert_eq!(san["Content-Type"], "application/json");

        let j = safe_json_for_log(&json!({ "apiKey": "sk-secret", "model": "gpt-4.1" }), 5000);
        assert!(!j.contains("sk-secret"));
        assert!(j.contains("[REDACTED]"));
        assert!(j.contains("gpt-4.1"));
    }
}
