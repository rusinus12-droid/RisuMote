// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! Shared HTTP request helpers for route modules (JSON body parsing, lenient index args).

use axum::http::{HeaderMap, StatusCode};
use axum::response::Response;
use serde_json::{json, Value};

use crate::routes::json_response;

/// Parses a JSON request body; an empty body yields `{}`.
/// Malformed JSON returns `400 {"error": <serde message>}`.
pub(crate) fn parse_json_body(headers: &HeaderMap, body_bytes: &[u8]) -> Result<Value, Response> {
    parse_json_body_inner(headers, body_bytes, None)
}

/// Like [`parse_json_body`] but reports a fixed error message instead of the serde detail.
pub(crate) fn parse_json_body_with_message(
    headers: &HeaderMap,
    body_bytes: &[u8],
    message: &str,
) -> Result<Value, Response> {
    parse_json_body_inner(headers, body_bytes, Some(message))
}

fn parse_json_body_inner(
    headers: &HeaderMap,
    body_bytes: &[u8],
    fixed_message: Option<&str>,
) -> Result<Value, Response> {
    if body_bytes.is_empty() {
        return Ok(json!({}));
    }
    serde_json::from_slice::<Value>(body_bytes).map_err(|e| {
        let error = fixed_message.map_or_else(|| e.to_string(), str::to_string);
        json_response(StatusCode::BAD_REQUEST, json!({ "error": error }), headers)
    })
}

/// Lenient `isize` coercion for index arguments (numbers or trimmed numeric strings).
pub(crate) fn parse_optional_isize(val: Option<&Value>) -> Option<isize> {
    match val? {
        Value::Number(n) => n.as_i64().map(|x| x as isize),
        Value::String(s) => s.trim().parse::<isize>().ok(),
        _ => None,
    }
}
