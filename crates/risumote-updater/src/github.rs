// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! GitHub Releases check and SHA-256 verified HTTPS asset download.

use std::cmp::Ordering;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use url::Url;

use crate::error::UpdateError;
use crate::platform::expected_asset_name;
use crate::verify::{
    compare_versions, is_valid_semver, normalize_digest, sha256_hex, MAX_ZIP_BYTES,
    REPOSITORY_SLUG, REPOSITORY_WEB,
};

const ENV_UPDATE_API_BASE: &str = "RISUMOTE_UPDATE_API_BASE";
const ENV_LEGACY_UPDATE_API_BASE: &str = "RISUSTAND_UPDATE_API_BASE";
const DEFAULT_GITHUB_API_BASE: &str = "https://api.github.com";
const UPDATER_USER_AGENT: &str = "RisuMote-Updater";
const GITHUB_ACCEPT_HEADER: &str = "application/vnd.github+json";
const ASSET_ACCEPT_HEADER: &str = "application/octet-stream";
const CHECK_TIMEOUT_SECS: u64 = 15;
const DOWNLOAD_TIMEOUT_SECS: u64 = 120;
const MAX_REDIRECTS: usize = 10;
const MAX_NOTES_CHARS: usize = 4000;
const INITIAL_BUF_CAP_MAX: usize = 4 * 1024 * 1024;
const HTTP_STATUS_NOT_FOUND: u16 = 404;

pub fn resolve_api_base(override_base: Option<&str>) -> String {
    let raw = override_base
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .or_else(|| {
            std::env::var(ENV_UPDATE_API_BASE)
                .ok()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
        })
        .or_else(|| {
            std::env::var(ENV_LEGACY_UPDATE_API_BASE)
                .ok()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
        })
        .unwrap_or_else(|| DEFAULT_GITHUB_API_BASE.to_string());
    raw.trim_end_matches('/').to_string()
}

pub fn is_loopback_http_url(raw: &str) -> bool {
    let Ok(u) = Url::parse(raw.trim()) else {
        return false;
    };
    if u.scheme() != "http" {
        return false;
    }
    risumote_core::security::is_loopback_host_header(u.host_str())
}

#[derive(Debug, Clone)]
pub struct CheckOptions {
    pub current_version: String,
    pub platform: String,
    pub api_base: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReleaseAsset {
    pub name: String,
    pub url: String,
    pub size: u64,
    pub sha256: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReleaseCheckInfo {
    pub ok: bool,
    pub available: bool,
    pub current_version: String,
    pub latest_version: Option<String>,
    pub tag: Option<String>,
    pub html_url: Option<String>,
    pub published_at: Option<String>,
    pub notes: String,
    pub reason: Option<String>,
    pub asset: Option<ReleaseAsset>,
}

pub async fn check_latest(opts: &CheckOptions) -> Result<ReleaseCheckInfo, UpdateError> {
    let base = resolve_api_base(opts.api_base.as_deref());
    let url = format!("{base}/repos/{REPOSITORY_SLUG}/releases/latest");
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(CHECK_TIMEOUT_SECS))
        .user_agent(UPDATER_USER_AGENT)
        .build()
        .map_err(|e| UpdateError::new("network_error", e.to_string()))?;

    let resp = client
        .get(&url)
        .header("Accept", GITHUB_ACCEPT_HEADER)
        .send()
        .await
        .map_err(|e| {
            UpdateError::new(
                "network_error",
                format!("GitHub에 연결하지 못했습니다: {e}"),
            )
        })?;

    if resp.status().as_u16() == HTTP_STATUS_NOT_FOUND {
        return Ok(ReleaseCheckInfo {
            ok: true,
            available: false,
            current_version: opts.current_version.clone(),
            latest_version: None,
            tag: None,
            html_url: None,
            published_at: None,
            notes: String::new(),
            reason: Some("no_release".to_string()),
            asset: None,
        });
    }
    if !resp.status().is_success() {
        return Err(UpdateError::new(
            "release_lookup_failed",
            format!(
                "릴리즈 정보를 가져오지 못했습니다 (HTTP {}).",
                resp.status().as_u16()
            ),
        ));
    }

    let rel: Value = resp
        .json()
        .await
        .map_err(|e| UpdateError::new("release_lookup_failed", e.to_string()))?;

    if rel.get("draft").and_then(Value::as_bool) == Some(true)
        || rel.get("prerelease").and_then(Value::as_bool) == Some(true)
    {
        return Ok(ReleaseCheckInfo {
            ok: true,
            available: false,
            current_version: opts.current_version.clone(),
            latest_version: None,
            tag: None,
            html_url: None,
            published_at: None,
            notes: String::new(),
            reason: Some("no_stable_release".to_string()),
            asset: None,
        });
    }

    let raw_tag = rel.get("tag_name").and_then(Value::as_str).unwrap_or("");
    let latest = raw_tag.trim_start_matches(['v', 'V']).to_string();
    if !is_valid_semver(&latest) {
        return Err(UpdateError::new(
            "release_tag_invalid",
            format!("릴리즈 태그 형식이 올바르지 않습니다: {raw_tag}"),
        ));
    }

    let want_name = expected_asset_name(&latest, &opts.platform);
    let assets_arr = rel.get("assets").and_then(Value::as_array);
    let asset = assets_arr.and_then(|arr| {
        arr.iter()
            .find(|a| a.get("name").and_then(Value::as_str) == Some(want_name.as_str()))
            .map(|raw| ReleaseAsset {
                name: want_name.clone(),
                url: raw
                    .get("browser_download_url")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
                size: raw.get("size").and_then(Value::as_u64).unwrap_or(0),
                sha256: raw
                    .get("digest")
                    .and_then(Value::as_str)
                    .and_then(normalize_digest),
            })
    });

    let available = compare_versions(&latest, &opts.current_version) == Ordering::Greater;
    let html_url = rel
        .get("html_url")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| format!("{REPOSITORY_WEB}/releases"));
    let published_at = rel
        .get("published_at")
        .and_then(Value::as_str)
        .map(str::to_string);
    let notes: String = rel
        .get("body")
        .and_then(Value::as_str)
        .unwrap_or("")
        .chars()
        .take(MAX_NOTES_CHARS)
        .collect();

    Ok(ReleaseCheckInfo {
        ok: true,
        available,
        current_version: opts.current_version.clone(),
        latest_version: Some(latest),
        tag: Some(raw_tag.to_string()),
        html_url: Some(html_url),
        published_at,
        notes,
        reason: None,
        asset,
    })
}

fn is_trusted_github_asset_url(raw_url: &str) -> bool {
    let Ok(parsed) = Url::parse(raw_url.trim()) else {
        return false;
    };
    if parsed.scheme() != "https" {
        return false;
    }
    let Some(host) = parsed.host_str().map(|h| h.to_ascii_lowercase()) else {
        return false;
    };
    host == "github.com"
        || host == "api.github.com"
        || host.ends_with(".githubusercontent.com")
        || host.ends_with(".github.com")
}

pub async fn download_asset(
    asset: &ReleaseAsset,
    allow_local_http: bool,
) -> Result<Vec<u8>, UpdateError> {
    if asset.url.trim().is_empty() {
        return Err(UpdateError::new(
            "release_asset_missing",
            "릴리즈에 공식 업데이트 ZIP이 없습니다.",
        ));
    }
    let https_ok = is_trusted_github_asset_url(&asset.url);
    let local_http_ok = allow_local_http && is_loopback_http_url(&asset.url);
    if !https_ok && !local_http_ok {
        return Err(UpdateError::new(
            "release_asset_url_invalid",
            "HTTPS 공식 GitHub 릴리즈 URL만 허용됩니다.",
        ));
    }
    let expected_sha = asset.sha256.as_deref().ok_or_else(|| {
        UpdateError::new(
            "release_asset_digest_missing",
            "릴리즈 ZIP의 SHA-256 정보가 없어 업데이트를 거부합니다.",
        )
    })?;
    if asset.size as usize > MAX_ZIP_BYTES {
        return Err(UpdateError::new(
            "release_asset_too_large",
            "업데이트 파일이 너무 큽니다.",
        ));
    }

    let redirect_policy = reqwest::redirect::Policy::custom(move |attempt| {
        if attempt.previous().len() >= MAX_REDIRECTS {
            attempt.error("too many redirects")
        } else if !local_http_ok && attempt.url().scheme() != "https" {
            attempt.error("HTTPS downgrade blocked")
        } else {
            attempt.follow()
        }
    });

    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(DOWNLOAD_TIMEOUT_SECS))
        .user_agent(UPDATER_USER_AGENT)
        .redirect(redirect_policy)
        .build()
        .map_err(|e| UpdateError::new("network_error", e.to_string()))?;

    let mut resp = client
        .get(asset.url.trim())
        .header("Accept", ASSET_ACCEPT_HEADER)
        .send()
        .await
        .map_err(|e| {
            UpdateError::new(
                "network_error",
                format!("GitHub에 연결하지 못했습니다: {e}"),
            )
        })?;
    if !resp.status().is_success() {
        return Err(UpdateError::new(
            "download_failed",
            format!(
                "업데이트 파일 다운로드 실패 (HTTP {}).",
                resp.status().as_u16()
            ),
        ));
    }

    let mut buf = Vec::with_capacity((asset.size as usize).min(INITIAL_BUF_CAP_MAX));
    while let Some(chunk) = resp
        .chunk()
        .await
        .map_err(|e| UpdateError::new("network_error", format!("다운로드 스트림 오류: {e}")))?
    {
        if buf.len() + chunk.len() > MAX_ZIP_BYTES {
            return Err(UpdateError::new(
                "release_asset_too_large",
                "업데이트 파일이 너무 큽니다.",
            ));
        }
        buf.extend_from_slice(&chunk);
    }

    if sha256_hex(&buf) != expected_sha {
        return Err(UpdateError::new(
            "release_sha256_mismatch",
            "다운로드한 파일의 SHA-256이 GitHub 릴리즈와 다릅니다.",
        ));
    }
    Ok(buf)
}
