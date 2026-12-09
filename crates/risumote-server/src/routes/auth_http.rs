// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! Auth guards, CORS and JSON response helpers.

#[allow(unused_imports)]
use super::*;

pub(crate) fn header_str<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    headers.get(name).and_then(|v| v.to_str().ok())
}

pub(crate) fn apply_cors(headers: &HeaderMap, out: &mut HeaderMap) {
    let origin = header_str(headers, "origin");
    let host = header_str(headers, "host");
    for (k, v) in cors_headers(origin, host) {
        if let (Ok(hn), Ok(hv)) = (
            HeaderName::from_bytes(k.as_bytes()),
            HeaderValue::from_str(&v),
        ) {
            out.insert(hn, hv);
        }
    }
}

pub(crate) fn json_response(status: StatusCode, data: Value, req_headers: &HeaderMap) -> Response {
    json_response_with_headers(status, data, req_headers, &[])
}

pub(crate) fn json_response_with_headers(
    status: StatusCode,
    data: Value,
    req_headers: &HeaderMap,
    extra: &[(&str, &str)],
) -> Response {
    let body = serde_json::to_string(&data).unwrap_or_else(|_| "{}".to_string());
    let mut out = HeaderMap::new();
    out.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/json; charset=utf-8"),
    );
    apply_cors(req_headers, &mut out);
    for (k, v) in extra {
        if let (Ok(hn), Ok(hv)) = (
            HeaderName::from_bytes(k.as_bytes()),
            HeaderValue::from_str(v),
        ) {
            if hn == header::SET_COOKIE {
                out.append(hn, hv);
            } else {
                out.insert(hn, hv);
            }
        }
    }
    (status, out, body).into_response()
}

pub(crate) struct PeerIp(pub(crate) String);

impl<S> FromRequestParts<S> for PeerIp
where
    S: Send + Sync,
{
    type Rejection = Infallible;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        let ip = parts
            .extensions
            .get::<ConnectInfo<SocketAddr>>()
            .map(|ConnectInfo(addr)| addr.ip().to_string())
            .unwrap_or_else(|| "unknown".to_string());
        Ok(Self(ip))
    }
}

pub(crate) fn require_auth(
    state: &AppState,
    req_headers: &HeaderMap,
    peer: PeerIp,
) -> Result<(), Response> {
    let ip = peer.0;
    if state.auth_limiter.is_blocked(&ip) {
        return Err(json_response_with_headers(
            StatusCode::TOO_MANY_REQUESTS,
            json!({ "error": "Too many failed authentication attempts. Try again later." }),
            req_headers,
            &[("Retry-After", "60")],
        ));
    }
    let provided = extract_request_token(
        header_str(req_headers, "x-risumote-token")
            .or_else(|| header_str(req_headers, "x-risustand-token")),
        header_str(req_headers, "authorization"),
    );
    if !safe_token_equal(&provided, &state.token) {
        let blocked = state.auth_limiter.record_failure(&ip);
        if blocked {
            return Err(json_response_with_headers(
                StatusCode::TOO_MANY_REQUESTS,
                json!({ "error": "Too many failed authentication attempts. Try again later." }),
                req_headers,
                &[("Retry-After", "60")],
            ));
        }
        return Err(json_response(
            StatusCode::UNAUTHORIZED,
            json!({ "error": "Unauthorized: Invalid token" }),
            req_headers,
        ));
    }
    state.auth_limiter.reset(&ip);
    Ok(())
}

pub(crate) fn require_asset_auth(
    state: &AppState,
    req_headers: &HeaderMap,
) -> Result<(), Response> {
    let provided = extract_request_token(
        header_str(req_headers, "x-risumote-token")
            .or_else(|| header_str(req_headers, "x-risustand-token")),
        header_str(req_headers, "authorization"),
    );
    let header_ok = safe_token_equal(&provided, &state.token);
    let cookie_ok = req_headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|raw| extract_cookie_values(Some(raw), "rs_asset_sid"))
        .any(|val| safe_token_equal(&val, &state.asset_cookie_val));
    if !header_ok && !cookie_ok {
        return Err(json_response(
            StatusCode::UNAUTHORIZED,
            json!({ "error": "Unauthorized: Invalid token" }),
            req_headers,
        ));
    }
    Ok(())
}

pub(crate) async fn options_cors_middleware(req: Request, next: Next) -> Response {
    if req.method() == Method::OPTIONS {
        let mut out = HeaderMap::new();
        apply_cors(req.headers(), &mut out);
        return (StatusCode::NO_CONTENT, out).into_response();
    }
    next.run(req).await
}

pub(crate) async fn handle_fallback(headers: HeaderMap) -> Response {
    json_response(
        StatusCode::NOT_FOUND,
        json!({ "error": "Not found" }),
        &headers,
    )
}
