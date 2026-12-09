// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! Plugin header parsing, URL security filtering, diff/recall analysis, and helpers.

use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;

use rand::RngCore;
use regress::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use url::Url;

use crate::types::{PluginArgDef, PluginHeader, PluginUiItem};

mod parse;
pub use parse::*;
mod heuristics;
pub use heuristics::*;
mod prompt_diff;
pub use prompt_diff::*;

pub const URL_BLACKLIST: &[&str] = &["risuai.xyz", "risuai.net", "sionyw.com"];

pub fn check_url_allowed(raw_url: &str) -> Result<Url, String> {
    let base = Url::parse("http://127.0.0.1").expect("valid base url");
    let parsed = base
        .join(raw_url.trim())
        .or_else(|_| Url::parse(raw_url.trim()))
        .map_err(|e| format!("Invalid URL: {e}"))?;
    let scheme = parsed.scheme();
    if scheme != "http" && scheme != "https" {
        return Err(format!("Unsupported URL protocol: {scheme}:"));
    }
    let hostname = parsed
        .host_str()
        .unwrap_or("")
        .to_ascii_lowercase()
        .trim_end_matches('.')
        .to_string();
    for blocked in URL_BLACKLIST {
        if hostname == *blocked || hostname.ends_with(&format!(".{blocked}")) {
            return Err(format!(
                "Requests to {blocked} are blocked by RisuAI plugin security policy."
            ));
        }
    }
    Ok(parsed)
}
