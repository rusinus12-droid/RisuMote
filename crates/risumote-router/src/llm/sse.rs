// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt

use std::collections::BTreeMap;

use futures_util::StreamExt;
use reqwest::header::{HeaderMap, HeaderName, HeaderValue};
use serde_json::Value;

use super::LlmCallOptions;

pub(super) async fn apply_body_intercepter(
    opts: &LlmCallOptions,
    body: Value,
    provider_kind: &str,
) -> Value {
    let Some(ref cb) = opts.intercept_body else {
        return body;
    };
    let next = cb(body.clone(), provider_kind.to_string()).await;
    if next.is_object() {
        next
    } else {
        body
    }
}

pub(super) fn to_reqwest_headers(map: &BTreeMap<String, String>) -> HeaderMap {
    let mut out = HeaderMap::new();
    for (k, v) in map {
        if let (Ok(hn), Ok(hv)) = (
            HeaderName::from_bytes(k.as_bytes()),
            HeaderValue::from_str(v),
        ) {
            out.insert(hn, hv);
        }
    }
    out
}

pub(super) fn drain_utf8_lines(raw_buf: &mut Vec<u8>, mut on_line: impl FnMut(&str)) {
    while let Some(nl_pos) = raw_buf.iter().position(|&b| b == b'\n') {
        let mut line_bytes: Vec<u8> = raw_buf.drain(..=nl_pos).collect();
        while matches!(line_bytes.last(), Some(b'\n' | b'\r')) {
            line_bytes.pop();
        }
        let line = String::from_utf8_lossy(&line_bytes);
        on_line(&line);
    }
}

pub(super) fn consume_sse_line<F: FnMut(Value)>(raw_line: &str, on_event: &mut F) {
    let line = raw_line.trim();
    let Some(rest) = line.strip_prefix("data:") else {
        return;
    };
    let payload = rest.trim();
    if payload.is_empty() || payload == "[DONE]" {
        return;
    }
    if let Ok(parsed) = serde_json::from_str::<Value>(payload) {
        on_event(parsed);
    }
}

pub(super) async fn read_sse_events<F>(
    resp: reqwest::Response,
    mut on_event: F,
) -> Result<(), String>
where
    F: FnMut(Value),
{
    let mut stream = resp.bytes_stream();
    let mut raw_buf: Vec<u8> = Vec::new();

    while let Some(chunk) = stream.next().await {
        let bytes = chunk.map_err(|e| e.to_string())?;
        raw_buf.extend_from_slice(&bytes);
        drain_utf8_lines(&mut raw_buf, |line| consume_sse_line(line, &mut on_event));
    }
    if !raw_buf.is_empty() {
        let line = String::from_utf8_lossy(&raw_buf);
        consume_sse_line(&line, &mut on_event);
    }
    Ok(())
}
