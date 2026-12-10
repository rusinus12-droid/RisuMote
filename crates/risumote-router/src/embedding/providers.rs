// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! Embedding provider wire adapters (OpenAI-compat, Cohere, Gemini, Ollama, Vertex AI).

use std::collections::HashMap;
use std::fmt;
use std::net::IpAddr;
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use base64::engine::general_purpose::{STANDARD as B64_STANDARD, URL_SAFE_NO_PAD as B64_URL_NO_PAD};
use base64::Engine as _;
use percent_encoding::{utf8_percent_encode, AsciiSet, NON_ALPHANUMERIC};
use reqwest::header::{HeaderMap, HeaderValue, CONTENT_TYPE};
use reqwest::Client;
use ring::rand::SystemRandom;
use ring::signature::{RsaKeyPair, RSA_PKCS1_SHA256};
use risumote_core::config::{
    canonical_embed_provider, embed_provider_allows_empty_key, EmbeddingConfig,
};
use risumote_core::constants::{
    DEFAULT_EMBED_TIMEOUT_MS, DEFAULT_GEMINI_API_BASE, DEFAULT_OLLAMA_EMBED_MODEL,
    DEFAULT_OLLAMA_EMBED_URL,
};
use risumote_core::util::strip_bearer_prefix;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use url::Url;

use crate::providers::join_provider_endpoint;

const DEFAULT_VERTEX_TOKEN_URL: &str = "https://oauth2.googleapis.com/token";
const VERTEX_TOKEN_TTL_SECS: u64 = 3500;
const VERTEX_TOKEN_REQ_TIMEOUT_SECS: u64 = 15;
const ERR_BODY_SNIPPET_CHARS: usize = 300;

const ECMA_URI_COMPONENT_SET: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'_')
    .remove(b'.')
    .remove(b'!')
    .remove(b'~')
    .remove(b'*')
    .remove(b'\'')
    .remove(b'(')
    .remove(b')');

#[derive(Debug, Clone)]
pub(crate) enum EmbedProviderError {
    Auth(String),
    Other(String),
}

impl fmt::Display for EmbedProviderError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Auth(msg) | Self::Other(msg) => f.write_str(msg),
        }
    }
}

pub(crate) struct VertexTokenCache {
    tokens: HashMap<String, (String, Instant)>,
    pub(crate) token_url_override: Option<String>,
}

impl Default for VertexTokenCache {
    fn default() -> Self {
        Self {
            tokens: HashMap::new(),
            token_url_override: None,
        }
    }
}

impl VertexTokenCache {
    pub(crate) fn clear(&mut self) {
        self.tokens.clear();
    }
}

pub fn resolve_embed_base_url(provider: &str, raw_url: &str) -> String {
    let prov = canonical_embed_provider(provider);
    let trimmed = raw_url.trim();
    if !trimmed.is_empty() {
        return trimmed.to_string();
    }
    match prov.as_str() {
        "openai" => "https://api.openai.com".to_string(),
        "gemini" => DEFAULT_GEMINI_API_BASE.to_string(),
        "ollama" => DEFAULT_OLLAMA_EMBED_URL.to_string(),
        "lmstudio" => "http://127.0.0.1:1234".to_string(),
        "voyageai" => "https://api.voyageai.com".to_string(),
        "cohere" => "https://api.cohere.com".to_string(),
        "jina" => "https://api.jina.ai".to_string(),
        "mistral" => "https://api.mistral.ai".to_string(),
        _ => String::new(),
    }
}

pub fn is_probably_local_network_url(raw_url: &str) -> bool {
    let Ok(parsed) = Url::parse(raw_url.trim()) else {
        return false;
    };
    if parsed.scheme() != "http" && parsed.scheme() != "https" {
        return false;
    }
    let Some(host) = parsed.host_str() else {
        return false;
    };
    let clean = host
        .trim_start_matches('[')
        .trim_end_matches(']')
        .to_ascii_lowercase();
    if clean == "localhost" {
        return true;
    }
    if let Ok(ip) = clean.parse::<IpAddr>() {
        return match ip {
            IpAddr::V4(v4) => {
                let o = v4.octets();
                v4.is_loopback()
                    || v4.is_unspecified()
                    || o[0] == 10
                    || (o[0] == 192 && o[1] == 168)
                    || (o[0] == 172 && (16..=31).contains(&o[1]))
            }
            IpAddr::V6(v6) => v6.is_loopback() || v6.is_unspecified(),
        };
    }
    false
}

pub fn normalize_gemini_embed_endpoint(raw_url: &str, model: &str) -> String {
    let clean_model = model.trim().strip_prefix("models/").unwrap_or(model.trim());
    let enc_model = utf8_percent_encode(clean_model, ECMA_URI_COMPONENT_SET).to_string();
    let mut base = raw_url.trim().trim_end_matches('/').to_string();
    if base.is_empty() {
        base = DEFAULT_GEMINI_API_BASE.to_string();
    }
    let lower = base.to_ascii_lowercase();
    if !lower.contains("generativelanguage.googleapis.com") {
        let tail = base.rsplit('/').next().unwrap_or("");
        if let Some((_, act)) = tail.split_once(':') {
            if !act.is_empty() && act.chars().all(|c| c.is_ascii_alphabetic()) {
                return base;
            }
        }
        return format!("{base}/models/{enc_model}:embedContent");
    }
    let has_version = has_gemini_version_suffix(&lower);
    let has_models_seg = lower.contains("/models/");
    if !has_version && !has_models_seg {
        base.push_str("/v1beta");
    }
    let lower_after = base.to_ascii_lowercase();
    if lower_after.ends_with(":embedcontent") {
        return base;
    }
    if let Some(idx) = lower_after.rfind("/models/") {
        let after_models = &base[idx + "/models/".len()..];
        if !after_models.is_empty() && !after_models.contains('/') && !after_models.contains(':') {
            return format!("{base}:embedContent");
        }
        return base;
    }
    format!("{base}/models/{enc_model}:embedContent")
}

fn has_gemini_version_suffix(lower: &str) -> bool {
    let Some(last) = lower.rsplit('/').next() else {
        return false;
    };
    let mut chars = last.chars();
    matches!(chars.next(), Some('v')) && matches!(chars.next(), Some(c) if c.is_ascii_digit())
}

pub fn normalize_ollama_embed_base(raw_url: &str) -> String {
    let mut s = raw_url.trim().trim_end_matches('/').to_string();
    let lower = s.to_ascii_lowercase();
    const SUFFIXES: &[&str] = &[
        "/v1/chat/completions",
        "/v1/embeddings",
        "/v1/models",
        "/api/embeddings",
        "/api/embed",
        "/api/chat",
        "/api/generate",
        "/v1",
    ];
    for suf in SUFFIXES {
        if lower.ends_with(suf) {
            s.truncate(s.len() - suf.len());
            break;
        }
    }
    s
}

fn clean_api_key(raw: &str) -> String {
    let t = raw.trim();
    strip_bearer_prefix(t).unwrap_or(t).trim().to_string()
}

fn is_auth_error_message(status: u16, msg: &str) -> bool {
    if status == 401 {
        return true;
    }
    let low = msg.to_ascii_lowercase();
    low.contains("provided api key is invalid") || low.contains("invalid api key")
}

fn extract_error_detail(status: u16, text: &str) -> String {
    if let Ok(v) = serde_json::from_str::<Value>(text) {
        if let Some(msg) = v
            .get("error")
            .and_then(|e| e.get("message").or_else(|| e.as_str().map(|_| e)))
            .and_then(Value::as_str)
            .or_else(|| v.get("message").and_then(Value::as_str))
            .or_else(|| v.get("detail").and_then(Value::as_str))
        {
            return format!("HTTP {status}: {msg}");
        }
    }
    let snippet: String = text.trim().chars().take(ERR_BODY_SNIPPET_CHARS).collect();
    if snippet.is_empty() {
        format!("HTTP {status}")
    } else {
        format!("HTTP {status}: {snippet}")
    }
}

async fn post_json_with_status(
    http: &Client,
    url: &str,
    headers: HeaderMap,
    body: &Value,
    timeout: Duration,
) -> Result<Value, (u16, String)> {
    let resp = http
        .post(url)
        .headers(headers)
        .json(body)
        .timeout(timeout)
        .send()
        .await
        .map_err(|e| (0u16, e.to_string()))?;
    let status = resp.status().as_u16();
    let ok = resp.status().is_success();
    let text = resp.text().await.unwrap_or_default();
    if !ok {
        return Err((status, extract_error_detail(status, &text)));
    }
    serde_json::from_str::<Value>(&text)
        .map_err(|e| (status, format!("Invalid JSON response: {e}")))
}

fn map_http_err(status: u16, msg: String) -> EmbedProviderError {
    if is_auth_error_message(status, &msg) {
        EmbedProviderError::Auth(msg)
    } else {
        EmbedProviderError::Other(msg)
    }
}

fn parse_float_vec(val: Option<&Value>) -> Option<Vec<f64>> {
    let arr = val?.as_array()?;
    if arr.is_empty() {
        return None;
    }
    let mut out = Vec::with_capacity(arr.len());
    for item in arr {
        let f = item.as_f64()?;
        if !f.is_finite() {
            return None;
        }
        out.push(f);
    }
    Some(out)
}

fn decode_pkcs8_pem(private_key: &str) -> Result<Vec<u8>, EmbedProviderError> {
    let unescaped = private_key.replace("\\n", "\n");
    let body: String = unescaped
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with("-----BEGIN ") && !l.starts_with("-----END "))
        .collect::<Vec<_>>()
        .join("");
    let compact: String = body.chars().filter(|c| !c.is_whitespace()).collect();
    B64_STANDARD
        .decode(compact.as_bytes())
        .map_err(|e| EmbedProviderError::Other(format!("Invalid Vertex private_key base64: {e}")))
}

async fn get_vertex_access_token(
    http: &Client,
    cache: &Mutex<VertexTokenCache>,
    raw_key: &str,
) -> Result<String, EmbedProviderError> {
    let trimmed = raw_key.trim();
    if trimmed.is_empty() {
        return Err(EmbedProviderError::Auth(
            "API Key is missing. Please check your settings.".to_string(),
        ));
    }
    let key_hash = hex::encode(Sha256::digest(trimmed.as_bytes()));
    let token_url = {
        let guard = cache.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((tok, exp)) = guard.tokens.get(&key_hash) {
            if Instant::now() < *exp {
                return Ok(tok.clone());
            }
        }
        guard
            .token_url_override
            .clone()
            .unwrap_or_else(|| DEFAULT_VERTEX_TOKEN_URL.to_string())
    };

    let creds: Value = serde_json::from_str(trimmed).map_err(|_| {
        EmbedProviderError::Other(
            "Vertex AI Key must be a JSON service account credential. e.g. {\"client_email\":\"...\",\"private_key\":\"...\"}".to_string(),
        )
    })?;
    let client_email = creds
        .get("client_email")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim();
    let private_key = creds
        .get("private_key")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim();
    if client_email.is_empty() || private_key.is_empty() {
        return Err(EmbedProviderError::Other(
            "Vertex AI credentials missing client_email or private_key".to_string(),
        ));
    }

    let pkcs8 = decode_pkcs8_pem(private_key)?;
    let key_pair = RsaKeyPair::from_pkcs8(&pkcs8).map_err(|_| {
        EmbedProviderError::Other("Invalid Vertex AI PKCS#8 RSA private_key".to_string())
    })?;

    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let header_b64 = B64_URL_NO_PAD.encode(r#"{"alg":"RS256","typ":"JWT"}"#);
    let claims = json!({
        "iss": client_email,
        "scope": "https://www.googleapis.com/auth/cloud-platform",
        "aud": DEFAULT_VERTEX_TOKEN_URL,
        "exp": now + 3600,
        "iat": now,
    });
    let claims_b64 = B64_URL_NO_PAD.encode(claims.to_string().as_bytes());
    let signing_input = format!("{header_b64}.{claims_b64}");

    let rng = SystemRandom::new();
    let mut sig = vec![0u8; key_pair.public().modulus_len()];
    key_pair
        .sign(&RSA_PKCS1_SHA256, &rng, signing_input.as_bytes(), &mut sig)
        .map_err(|_| EmbedProviderError::Other("Failed to sign Vertex AI JWT".to_string()))?;
    let jwt = format!("{signing_input}.{}", B64_URL_NO_PAD.encode(&sig));

    let resp = http
        .post(&token_url)
        .header(CONTENT_TYPE, "application/x-www-form-urlencoded")
        .body(format!(
            "grant_type=urn%3Aietf%3Aparams%3Aoauth%3Agrant-type%3Ajwt-bearer&assertion={jwt}"
        ))
        .timeout(Duration::from_secs(VERTEX_TOKEN_REQ_TIMEOUT_SECS))
        .send()
        .await
        .map_err(|e| EmbedProviderError::Other(format!("Vertex token request failed: {e}")))?;
    let status = resp.status().as_u16();
    let ok = resp.status().is_success();
    let text = resp.text().await.unwrap_or_default();
    if !ok {
        let msg = format!(
            "Failed to get Vertex AI access token: {}",
            extract_error_detail(status, &text)
        );
        return Err(map_http_err(status, msg));
    }
    let data: Value = serde_json::from_str(&text)
        .map_err(|e| EmbedProviderError::Other(format!("Invalid Vertex token JSON: {e}")))?;
    let access_token = data
        .get("access_token")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    if access_token.is_empty() {
        return Err(EmbedProviderError::Other(
            "No access token in Vertex AI token response".to_string(),
        ));
    }

    let mut guard = cache.lock().unwrap_or_else(|e| e.into_inner());
    guard.tokens.insert(
        key_hash,
        (
            access_token.clone(),
            Instant::now() + Duration::from_secs(VERTEX_TOKEN_TTL_SECS),
        ),
    );
    Ok(access_token)
}

pub(crate) async fn request_embedding_vector(
    http: &Client,
    vertex_cache: &Mutex<VertexTokenCache>,
    cfg: &EmbeddingConfig,
    text: &str,
) -> Result<Vec<f64>, EmbedProviderError> {
    let provider = canonical_embed_provider(&cfg.provider);
    let timeout_ms = if cfg.timeout_ms == 0 {
        DEFAULT_EMBED_TIMEOUT_MS
    } else {
        cfg.timeout_ms.clamp(1_000, 600_000)
    };
    let timeout = Duration::from_millis(timeout_ms);
    let raw_key = cfg.api_key.trim();
    let key = clean_api_key(raw_key);

    if !embed_provider_allows_empty_key(&provider) && provider != "custom" && key.is_empty() {
        return Err(EmbedProviderError::Auth(
            "API Key is missing. Please check your settings.".to_string(),
        ));
    }

    match provider.as_str() {
        "gemini" => {
            if cfg.model.trim().is_empty() {
                return Err(EmbedProviderError::Other(
                    "임베딩 모델 ID가 비어 있습니다.".to_string(),
                ));
            }
            let url = normalize_gemini_embed_endpoint(&cfg.base_url, &cfg.model);
            if url.trim().is_empty() {
                return Err(EmbedProviderError::Other(
                    "Embedding API URL is missing. Please check your settings.".to_string(),
                ));
            }
            let clean_model = cfg
                .model
                .trim()
                .strip_prefix("models/")
                .unwrap_or(cfg.model.trim());
            let mut headers = HeaderMap::new();
            headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
            if let Ok(hv) = HeaderValue::from_str(&key) {
                headers.insert("x-goog-api-key", hv);
            }
            let body = json!({
                "model": format!("models/{clean_model}"),
                "content": { "parts": [{ "text": text }] }
            });
            let data = post_json_with_status(http, &url, headers, &body, timeout)
                .await
                .map_err(|(st, m)| map_http_err(st, m))?;
            parse_float_vec(data.get("embedding").and_then(|e| e.get("values"))).ok_or_else(|| {
                EmbedProviderError::Other(
                    "Gemini 응답에서 임베딩 벡터를 찾을 수 없습니다.".to_string(),
                )
            })
        }
        "ollama" => {
            let base = resolve_embed_base_url("ollama", &cfg.base_url);
            let normalized_base = normalize_ollama_embed_base(&base);
            if normalized_base.is_empty() {
                return Err(EmbedProviderError::Other(
                    "Embedding API URL is missing. Please check your settings.".to_string(),
                ));
            }
            let mut headers = HeaderMap::new();
            headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
            if !key.is_empty() && !is_probably_local_network_url(&base) {
                if let Ok(hv) = HeaderValue::from_str(&format!("Bearer {key}")) {
                    headers.insert("Authorization", hv);
                }
            }
            let model = if cfg.model.trim().is_empty() {
                DEFAULT_OLLAMA_EMBED_MODEL.to_string()
            } else {
                cfg.model.trim().to_string()
            };
            let embed_url = join_provider_endpoint(&normalized_base, "/api/embed");
            let body = json!({ "model": model, "input": text });
            match post_json_with_status(http, &embed_url, headers.clone(), &body, timeout).await {
                Ok(data) => {
                    if let Some(vec) = parse_float_vec(
                        data.get("embeddings")
                            .and_then(|e| e.get(0))
                            .or_else(|| data.get("embedding")),
                    ) {
                        return Ok(vec);
                    }
                    Err(EmbedProviderError::Other(
                        "Ollama 응답에서 임베딩 벡터를 찾을 수 없습니다.".to_string(),
                    ))
                }
                Err((404, _)) => {
                    let legacy_url = join_provider_endpoint(&normalized_base, "/api/embeddings");
                    let legacy_body = json!({ "model": model, "prompt": text });
                    let data =
                        post_json_with_status(http, &legacy_url, headers, &legacy_body, timeout)
                            .await
                            .map_err(|(st, m)| map_http_err(st, m))?;
                    parse_float_vec(
                        data.get("embedding")
                            .or_else(|| data.get("embeddings").and_then(|e| e.get(0))),
                    )
                    .ok_or_else(|| {
                        EmbedProviderError::Other(
                            "Ollama 응답에서 임베딩 벡터를 찾을 수 없습니다.".to_string(),
                        )
                    })
                }
                Err((st, m)) => Err(map_http_err(st, m)),
            }
        }
        "vertex" => {
            let url = cfg.base_url.trim();
            if url.is_empty() {
                return Err(EmbedProviderError::Other(
                    "Embedding API URL is missing. Please check your settings.".to_string(),
                ));
            }
            let access_token = get_vertex_access_token(http, vertex_cache, raw_key).await?;
            let mut headers = HeaderMap::new();
            headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
            if let Ok(hv) = HeaderValue::from_str(&format!("Bearer {access_token}")) {
                headers.insert("Authorization", hv);
            }
            let body = json!({
                "instances": [{ "content": text }],
                "parameters": { "autoTruncate": true }
            });
            let data = post_json_with_status(http, url, headers, &body, timeout)
                .await
                .map_err(|(st, m)| map_http_err(st, m))?;
            let vec_val = data
                .get("predictions")
                .and_then(|p| p.get(0))
                .and_then(|p| p.get("embeddings"))
                .and_then(|e| e.get("values"))
                .or_else(|| data.get("embedding").and_then(|e| e.get("values")))
                .or_else(|| {
                    data.get("embeddings")
                        .and_then(|e| e.get(0))
                        .and_then(|e| e.get("values"))
                });
            parse_float_vec(vec_val).ok_or_else(|| {
                EmbedProviderError::Other(
                    "Vertex AI 응답에서 임베딩 벡터를 찾을 수 없습니다.".to_string(),
                )
            })
        }
        "cohere" => {
            let base = resolve_embed_base_url("cohere", &cfg.base_url);
            if base.is_empty() {
                return Err(EmbedProviderError::Other(
                    "Embedding API URL is missing. Please check your settings.".to_string(),
                ));
            }
            let url = join_provider_endpoint(&base, "/v2/embed");
            let mut headers = HeaderMap::new();
            headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
            if !key.is_empty() {
                if let Ok(hv) = HeaderValue::from_str(&format!("Bearer {key}")) {
                    headers.insert("Authorization", hv);
                }
            }
            let body = json!({
                "model": cfg.model.trim(),
                "texts": [text],
                "input_type": "search_document",
                "embedding_types": ["float"],
                "truncate": "NONE"
            });
            let data = post_json_with_status(http, &url, headers, &body, timeout)
                .await
                .map_err(|(st, m)| map_http_err(st, m))?;
            let vec_val = data
                .get("embeddings")
                .and_then(|e| e.get("float"))
                .and_then(|f| f.get(0))
                .or_else(|| data.get("embeddings").and_then(|e| e.get(0)));
            parse_float_vec(vec_val).ok_or_else(|| {
                EmbedProviderError::Other(
                    "Cohere 응답에서 임베딩 벡터를 찾을 수 없습니다.".to_string(),
                )
            })
        }
        _ => {
            let base = resolve_embed_base_url(&provider, &cfg.base_url);
            if base.is_empty() {
                return Err(EmbedProviderError::Other(
                    "Embedding API URL is missing. Please check your settings.".to_string(),
                ));
            }
            let url = join_provider_endpoint(&base, "/v1/embeddings");
            let mut headers = HeaderMap::new();
            headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
            if !key.is_empty() {
                if let Ok(hv) = HeaderValue::from_str(&format!("Bearer {key}")) {
                    headers.insert("Authorization", hv);
                }
            }
            let mut body = serde_json::Map::new();
            body.insert("input".to_string(), json!([text]));
            if !cfg.model.trim().is_empty() {
                body.insert("model".to_string(), json!(cfg.model.trim()));
            }
            let data = post_json_with_status(http, &url, headers, &Value::Object(body), timeout)
                .await
                .map_err(|(st, m)| map_http_err(st, m))?;
            let vec_val = data
                .get("data")
                .and_then(|d| d.get(0))
                .and_then(|item| item.get("embedding"));
            parse_float_vec(vec_val).ok_or_else(|| {
                EmbedProviderError::Other(
                    "응답에서 임베딩 벡터를 찾을 수 없습니다.".to_string(),
                )
            })
        }
    }
}
