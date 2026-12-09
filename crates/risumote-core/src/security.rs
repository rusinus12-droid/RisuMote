// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! Token authentication, constant-time comparison, CORS, loopback detection, and IP rate limiting.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;
use url::Url;

use crate::constants::{HEADER_LEGACY_TOKEN_TITLE, HEADER_TOKEN_TITLE};
use crate::util::strip_bearer_prefix;

pub const AUTH_WINDOW: Duration = Duration::from_secs(60);
pub const AUTH_MAX_FAILURES: u32 = 15;
const MAX_TRACKED_IPS: usize = 500;
const TRUSTED_TAURI_ORIGINS: &[&str] = &[
    "tauri://localhost",
    "http://tauri.localhost",
    "https://tauri.localhost",
];
const CORS_ALLOWED_METHODS: &str = "GET, POST, PUT, DELETE, OPTIONS";

/// Constant-time token comparison via SHA-256 digests (returns `false` if either is empty).
pub fn safe_token_equal(provided: &str, expected: &str) -> bool {
    if provided.is_empty() || expected.is_empty() {
        return false;
    }
    let da = Sha256::digest(provided.as_bytes());
    let db = Sha256::digest(expected.as_bytes());
    bool::from(da.ct_eq(&db))
}

pub fn is_loopback_address(addr: &str) -> bool {
    let raw = addr.trim();
    raw == "127.0.0.1" || raw == "::1" || raw == "::ffff:127.0.0.1"
}

fn is_localhost_origin_url(origin: &str) -> bool {
    let Ok(u) = Url::parse(origin) else {
        return false;
    };
    if u.scheme() != "http" && u.scheme() != "https" {
        return false;
    }
    if !u.username().is_empty() || u.password().is_some() {
        return false;
    }
    let path_ok = u.path().is_empty() || u.path() == "/";
    if !path_ok || u.query().is_some() || u.fragment().is_some() {
        return false;
    }
    matches!(
        u.host_str().map(|h| h.to_ascii_lowercase()).as_deref(),
        Some("localhost") | Some("127.0.0.1") | Some("[::1]") | Some("::1")
    )
}

pub fn is_loopback_host_header(host: Option<&str>) -> bool {
    let Some(raw) = host.map(str::trim).filter(|s| !s.is_empty()) else {
        return false;
    };
    let host_only = if raw.starts_with('[') {
        raw.split(']').next().unwrap_or("").trim_start_matches('[')
    } else if raw.matches(':').count() == 1 {
        raw.split(':').next().unwrap_or("")
    } else {
        raw
    };
    matches!(
        host_only.to_ascii_lowercase().as_str(),
        "localhost" | "127.0.0.1" | "::1"
    )
}

/// Returns `(scheme, host_lower, effective_port)` for comparing whether two URLs share an origin.
pub fn http_origin_tuple(raw: &str) -> Option<(String, String, u16)> {
    let u = Url::parse(raw.trim()).ok()?;
    let scheme = u.scheme().to_ascii_lowercase();
    let host = u.host_str()?.to_ascii_lowercase();
    let port = u.port_or_known_default()?;
    Some((scheme, host, port))
}

/// Parity with `isTrustedOrigin(origin, hostHeader)`.
pub fn is_trusted_origin(origin: Option<&str>, host_header: Option<&str>) -> bool {
    let Some(raw) = origin.map(str::trim).filter(|s| !s.is_empty()) else {
        return true;
    };
    if is_localhost_origin_url(raw) {
        return true;
    }
    let lower = raw.to_ascii_lowercase();
    if TRUSTED_TAURI_ORIGINS.contains(&lower.as_str()) {
        return true;
    }
    if let Some(host) = host_header.map(str::trim).filter(|s| !s.is_empty()) {
        if let Ok(u) = Url::parse(raw) {
            let origin_host = match (u.host_str(), u.port()) {
                (Some(h), Some(p)) => format!("{h}:{p}"),
                (Some(h), None) => h.to_string(),
                _ => String::new(),
            };
            if !origin_host.is_empty() && origin_host == host {
                return true;
            }
        }
    }
    false
}

pub fn cors_headers(
    origin: Option<&str>,
    host_header: Option<&str>,
) -> Vec<(&'static str, String)> {
    let Some(orig) = origin.map(str::trim).filter(|s| !s.is_empty()) else {
        return Vec::new();
    };
    if !is_trusted_origin(Some(orig), host_header) {
        return Vec::new();
    }
    vec![
        ("Access-Control-Allow-Origin", orig.to_string()),
        (
            "Access-Control-Allow-Headers",
            format!(
                "Content-Type, Authorization, {HEADER_TOKEN_TITLE}, {HEADER_LEGACY_TOKEN_TITLE}"
            ),
        ),
        (
            "Access-Control-Allow-Methods",
            CORS_ALLOWED_METHODS.to_string(),
        ),
        ("Vary", "Origin".to_string()),
    ]
}

/// Extract token from `X-RisuMote-Token` / `X-RisuStand-Token` or `Authorization: Bearer ...` (never query params).
pub fn extract_request_token(x_token: Option<&str>, authorization: Option<&str>) -> String {
    if let Some(h) = x_token.map(str::trim).filter(|s| !s.is_empty()) {
        return h.to_string();
    }
    if let Some(token) = authorization.and_then(strip_bearer_prefix) {
        return token.to_string();
    }
    String::new()
}

pub fn extract_cookie_values(cookie_header: Option<&str>, name: &str) -> Vec<String> {
    let Some(raw) = cookie_header else {
        return Vec::new();
    };
    let mut values = Vec::new();
    for part in raw.split(';') {
        if let Some((k, v)) = part.split_once('=') {
            if k.trim() == name {
                values.push(v.trim().to_string());
            }
        }
    }
    values
}

pub fn extract_cookie_value(cookie_header: Option<&str>, name: &str) -> String {
    extract_cookie_values(cookie_header, name)
        .into_iter()
        .next()
        .unwrap_or_default()
}

#[derive(Debug, Clone)]
struct FailureEntry {
    count: u32,
    window_start: Instant,
    seq: u64,
}

#[derive(Debug, Default)]
struct LimiterState {
    seq: u64,
    failures: HashMap<String, FailureEntry>,
}

#[derive(Debug, Default)]
pub struct AuthRateLimiter {
    inner: Mutex<LimiterState>,
}

impl AuthRateLimiter {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_blocked(&self, client_key: &str) -> bool {
        self.is_blocked_at(client_key, Instant::now())
    }

    pub fn is_blocked_at(&self, client_key: &str, now: Instant) -> bool {
        let mut guard = self.inner.lock().expect("auth limiter poisoned");
        let Some(entry) = guard.failures.get(client_key) else {
            return false;
        };
        if now.saturating_duration_since(entry.window_start) >= AUTH_WINDOW {
            guard.failures.remove(client_key);
            return false;
        }
        entry.count >= AUTH_MAX_FAILURES
    }

    pub fn record_failure(&self, client_key: &str) -> bool {
        self.record_failure_at(client_key, Instant::now())
    }

    pub fn record_failure_at(&self, client_key: &str, now: Instant) -> bool {
        let mut guard = self.inner.lock().expect("auth limiter poisoned");
        let expired_or_missing = match guard.failures.get(client_key) {
            Some(e) => now.saturating_duration_since(e.window_start) >= AUTH_WINDOW,
            None => true,
        };
        if expired_or_missing {
            if !guard.failures.contains_key(client_key) && guard.failures.len() >= MAX_TRACKED_IPS {
                if let Some(oldest_key) = guard
                    .failures
                    .iter()
                    .min_by_key(|(_, v)| v.seq)
                    .map(|(k, _)| k.clone())
                {
                    guard.failures.remove(&oldest_key);
                }
            }
            guard.seq += 1;
            let seq = guard.seq;
            guard.failures.insert(
                client_key.to_string(),
                FailureEntry {
                    count: 1,
                    window_start: now,
                    seq,
                },
            );
            return 1 >= AUTH_MAX_FAILURES;
        }
        let entry = guard.failures.get_mut(client_key).unwrap();
        entry.count += 1;
        entry.count >= AUTH_MAX_FAILURES
    }

    pub fn reset(&self, client_key: &str) {
        let mut guard = self.inner.lock().expect("auth limiter poisoned");
        guard.failures.remove(client_key);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn token_and_origin_checks() {
        assert!(safe_token_equal("abc123", "abc123"));
        assert!(!safe_token_equal("abc123", "abc124"));
        assert!(!safe_token_equal("", ""));

        assert!(is_loopback_address("127.0.0.1"));
        assert!(is_loopback_address("::1"));
        assert!(is_loopback_address("::ffff:127.0.0.1"));
        assert!(!is_loopback_address("100.64.0.5"));

        assert!(is_trusted_origin(
            Some("http://localhost:8787"),
            Some("localhost:8787")
        ));
        assert!(is_trusted_origin(
            Some("http://100.64.0.5:8787"),
            Some("100.64.0.5:8787")
        ));
        assert!(is_trusted_origin(
            Some("tauri://localhost"),
            Some("127.0.0.1:8787")
        ));
        assert!(!is_trusted_origin(
            Some("https://evil.example"),
            Some("100.64.0.5:8787")
        ));
        assert!(!is_trusted_origin(
            Some("http://localhost.evil.com"),
            Some("127.0.0.1:8787")
        ));
    }

    #[test]
    fn rate_limiter_blocks_at_15_and_resets_after_window() {
        let limiter = AuthRateLimiter::new();
        let t0 = Instant::now();
        for i in 1..15 {
            assert!(!limiter.record_failure_at("10.0.0.2", t0), "step {i}");
            assert!(!limiter.is_blocked_at("10.0.0.2", t0));
        }
        assert!(limiter.record_failure_at("10.0.0.2", t0));
        assert!(limiter.is_blocked_at("10.0.0.2", t0));
        assert!(!limiter.is_blocked_at("10.0.0.2", t0 + Duration::from_secs(61)));
    }

    #[test]
    fn extract_cookie_values_returns_all_duplicates() {
        let header = Some("rs_asset_sid=old; other=1; rs_asset_sid=new");
        assert_eq!(
            extract_cookie_values(header, "rs_asset_sid"),
            vec!["old".to_string(), "new".to_string()]
        );
        assert_eq!(extract_cookie_value(header, "rs_asset_sid"), "old");
        assert!(extract_cookie_values(None, "rs_asset_sid").is_empty());
    }
}
