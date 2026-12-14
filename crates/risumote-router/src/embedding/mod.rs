// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! LIBRA-compatible embedding service: LRU cache, concurrency limit, in-flight dedup, and auth lock.

pub mod providers;

use std::collections::{HashMap, VecDeque};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use reqwest::Client;
use risumote_core::config::{canonical_embed_provider, is_embedding_configured, EmbeddingConfig};
use serde::Serialize;
use sha2::{Digest, Sha256};
use tokio::sync::{broadcast, Semaphore};

use crate::providers::RouterError;

pub use providers::{
    is_probably_local_network_url, normalize_gemini_embed_endpoint, normalize_ollama_embed_base,
    resolve_embed_base_url,
};
use providers::{request_embedding_vector, EmbedProviderError, VertexTokenCache};

const EMBED_CACHE_CAPACITY: usize = 5_000;
const EMBED_MAX_CONCURRENT: usize = 2;
const EMBED_MAX_INPUT_CHARS: usize = 8_000;
const EMBED_MAX_BATCH: usize = 64;
const EMBED_AUTH_LOCK_MS: u64 = 300_000;
const CONNECT_TIMEOUT_SECS: u64 = 20;

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

pub fn is_valid_vector(vec: &[f64]) -> bool {
    !vec.is_empty() && vec.iter().all(|n| n.is_finite())
}

pub fn cosine_similarity(a: &[f64], b: &[f64]) -> f64 {
    if a.is_empty() || a.len() != b.len() {
        return 0.0;
    }
    let mut dot = 0.0;
    let mut norm_a = 0.0;
    let mut norm_b = 0.0;
    for (x, y) in a.iter().zip(b.iter()) {
        if !x.is_finite() || !y.is_finite() {
            return 0.0;
        }
        dot += x * y;
        norm_a += x * x;
        norm_b += y * y;
    }
    if norm_a > 0.0 && norm_b > 0.0 {
        dot / (norm_a.sqrt() * norm_b.sqrt())
    } else {
        0.0
    }
}

struct LruVectorCache {
    capacity: usize,
    map: HashMap<String, Vec<f64>>,
    order: VecDeque<String>,
}

impl LruVectorCache {
    fn new(capacity: usize) -> Self {
        Self {
            capacity: capacity.max(1),
            map: HashMap::new(),
            order: VecDeque::new(),
        }
    }

    fn get(&mut self, key: &str) -> Option<Vec<f64>> {
        let val = self.map.get(key).cloned()?;
        self.touch(key);
        Some(val)
    }

    fn insert(&mut self, key: String, val: Vec<f64>) {
        if self.map.contains_key(&key) {
            self.map.insert(key.clone(), val);
            self.touch(&key);
            return;
        }
        while self.map.len() >= self.capacity {
            if let Some(oldest) = self.order.pop_front() {
                self.map.remove(&oldest);
            } else {
                break;
            }
        }
        self.order.push_back(key.clone());
        self.map.insert(key, val);
    }

    fn touch(&mut self, key: &str) {
        if let Some(pos) = self.order.iter().position(|k| k == key) {
            self.order.remove(pos);
            self.order.push_back(key.to_string());
        }
    }

    fn clear(&mut self) -> usize {
        let len = self.map.len();
        self.map.clear();
        self.order.clear();
        len
    }

    fn len(&self) -> usize {
        self.map.len()
    }
}

#[derive(Default)]
struct AuthFailureLock {
    signature: String,
    disabled_until_ms: u64,
    reason: String,
}

#[derive(Default, Clone)]
struct EmbedStats {
    total_calls: u64,
    cache_hits: u64,
    provider_calls: u64,
    last_provider: String,
    last_model: String,
    last_dims: usize,
    last_status: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EmbeddingResult {
    pub provider: String,
    pub model: String,
    pub dims: usize,
    pub cached: bool,
    pub latency_ms: u64,
    pub embedding: Vec<f64>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EmbeddingBatchResult {
    pub provider: String,
    pub model: String,
    pub dims: usize,
    pub latency_ms: u64,
    pub embeddings: Vec<Vec<f64>>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EmbeddingTestResult {
    pub ok: bool,
    pub provider: String,
    pub model: String,
    pub dims: usize,
    pub latency_ms: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EmbeddingStatus {
    pub configured: bool,
    pub provider: String,
    pub model: String,
    pub total_calls: u64,
    pub cache_hits: u64,
    pub provider_calls: u64,
    pub cache_size: usize,
    pub last_provider: String,
    pub last_model: String,
    pub last_dims: usize,
    pub last_status: String,
}

fn config_signature(cfg: &EmbeddingConfig) -> String {
    let prov = canonical_embed_provider(&cfg.provider);
    let url = resolve_embed_base_url(&prov, &cfg.base_url);
    let key_hash = hex::encode(Sha256::digest(cfg.api_key.trim().as_bytes()));
    let payload = format!("{}|{}|{}|{}", prov, url, cfg.model.trim(), key_hash);
    hex::encode(Sha256::digest(payload.as_bytes()))
}

fn truncate_chars(s: &str, max_chars: usize) -> String {
    s.chars().take(max_chars).collect()
}

type InFlightSender = broadcast::Sender<Result<Vec<f64>, String>>;

pub struct EmbeddingService {
    http: Client,
    semaphore: Semaphore,
    cache: Mutex<LruVectorCache>,
    in_flight: Mutex<HashMap<String, InFlightSender>>,
    auth_lock: Mutex<AuthFailureLock>,
    stats: Mutex<EmbedStats>,
    vertex_cache: Mutex<VertexTokenCache>,
}

impl Default for EmbeddingService {
    fn default() -> Self {
        Self::new()
    }
}

impl EmbeddingService {
    pub fn new() -> Self {
        let http = Client::builder()
            .connect_timeout(Duration::from_secs(CONNECT_TIMEOUT_SECS))
            .build()
            .expect("build embedding reqwest client");
        Self {
            http,
            semaphore: Semaphore::new(EMBED_MAX_CONCURRENT),
            cache: Mutex::new(LruVectorCache::new(EMBED_CACHE_CAPACITY)),
            in_flight: Mutex::new(HashMap::new()),
            auth_lock: Mutex::new(AuthFailureLock::default()),
            stats: Mutex::new(EmbedStats {
                last_status: "idle".to_string(),
                ..Default::default()
            }),
            vertex_cache: Mutex::new(VertexTokenCache::default()),
        }
    }

    #[cfg(test)]
    #[allow(dead_code)]
    pub(crate) fn set_vertex_token_url_override(&self, url: impl Into<String>) {
        self.vertex_cache
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .token_url_override = Some(url.into());
    }

    pub async fn embed(
        &self,
        cfg: &EmbeddingConfig,
        text: &str,
    ) -> Result<EmbeddingResult, RouterError> {
        let started = Instant::now();
        let clean = truncate_chars(text, EMBED_MAX_INPUT_CHARS);
        if clean.trim().is_empty() {
            return Err(RouterError::Message(
                "임베딩할 텍스트가 비어 있습니다.".to_string(),
            ));
        }
        if !is_embedding_configured(cfg) {
            return Err(RouterError::Message(
                "임베딩 연결이 설정되지 않았습니다.".to_string(),
            ));
        }

        let prov = canonical_embed_provider(&cfg.provider);
        let model = cfg.model.trim().to_string();
        let sig = config_signature(cfg);
        let cache_key = format!("{sig}::{clean}");

        {
            let mut st = self.stats.lock().unwrap_or_else(|e| e.into_inner());
            st.total_calls += 1;
        }

        if let Some(vec) = self
            .cache
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&cache_key)
        {
            let dims = vec.len();
            let mut st = self.stats.lock().unwrap_or_else(|e| e.into_inner());
            st.cache_hits += 1;
            st.last_provider = prov.clone();
            st.last_model = model.clone();
            st.last_dims = dims;
            st.last_status = "cache-hit".to_string();
            return Ok(EmbeddingResult {
                provider: prov,
                model,
                dims,
                cached: true,
                latency_ms: started.elapsed().as_millis() as u64,
                embedding: vec,
            });
        }

        // Check auth failure lock before joining/spawning upstream request.
        {
            let lock = self.auth_lock.lock().unwrap_or_else(|e| e.into_inner());
            if lock.signature == sig && now_ms() < lock.disabled_until_ms {
                let reason = lock.reason.clone();
                drop(lock);
                let mut st = self.stats.lock().unwrap_or_else(|e| e.into_inner());
                st.last_provider = prov;
                st.last_model = model;
                st.last_status = "disabled-auth".to_string();
                return Err(RouterError::Message(format!(
                    "임베딩 API 키 인증 오류로 일시 중지됨: {reason}"
                )));
            }
        }

        let (tx, existing_rx) = {
            let mut map = self.in_flight.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(existing) = map.get(&cache_key) {
                (None, Some(existing.subscribe()))
            } else {
                let (tx, _) = broadcast::channel(1);
                map.insert(cache_key.clone(), tx.clone());
                (Some(tx), None)
            }
        };

        if let Some(mut rx) = existing_rx {
            let res = rx
                .recv()
                .await
                .map_err(|e| RouterError::Message(format!("In-flight embed join error: {e}")))?;
            return match res {
                Ok(vec) => {
                    let dims = vec.len();
                    Ok(EmbeddingResult {
                        provider: prov,
                        model,
                        dims,
                        cached: false,
                        latency_ms: started.elapsed().as_millis() as u64,
                        embedding: vec,
                    })
                }
                Err(msg) => Err(RouterError::Message(msg)),
            };
        }

        let tx = tx.expect("leader sender");
        let outcome = self
            .execute_upstream_embed(cfg, &prov, &model, &sig, &cache_key, &clean)
            .await;
        {
            let mut map = self.in_flight.lock().unwrap_or_else(|e| e.into_inner());
            map.remove(&cache_key);
        }
        match &outcome {
            Ok(vec) => {
                let _ = tx.send(Ok(vec.clone()));
                let dims = vec.len();
                Ok(EmbeddingResult {
                    provider: prov,
                    model,
                    dims,
                    cached: false,
                    latency_ms: started.elapsed().as_millis() as u64,
                    embedding: vec.clone(),
                })
            }
            Err(msg) => {
                let _ = tx.send(Err(msg.clone()));
                Err(RouterError::Message(msg.clone()))
            }
        }
    }

    async fn execute_upstream_embed(
        &self,
        cfg: &EmbeddingConfig,
        prov: &str,
        model: &str,
        sig: &str,
        cache_key: &str,
        clean: &str,
    ) -> Result<Vec<f64>, String> {
        let _permit = self
            .semaphore
            .acquire()
            .await
            .map_err(|_| "Embedding queue closed".to_string())?;

        // Re-check auth lock after waiting in queue.
        {
            let lock = self.auth_lock.lock().unwrap_or_else(|e| e.into_inner());
            if lock.signature == sig && now_ms() < lock.disabled_until_ms {
                let reason = lock.reason.clone();
                drop(lock);
                let mut st = self.stats.lock().unwrap_or_else(|e| e.into_inner());
                st.last_provider = prov.to_string();
                st.last_model = model.to_string();
                st.last_status = "disabled-auth".to_string();
                return Err(format!("임베딩 API 키 인증 오류로 일시 중지됨: {reason}"));
            }
        }

        {
            let mut st = self.stats.lock().unwrap_or_else(|e| e.into_inner());
            st.provider_calls += 1;
            st.last_provider = prov.to_string();
            st.last_model = model.to_string();
            st.last_status = "start".to_string();
        }

        match request_embedding_vector(&self.http, &self.vertex_cache, cfg, clean).await {
            Ok(vec) if is_valid_vector(&vec) => {
                let dims = vec.len();
                self.cache
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .insert(cache_key.to_string(), vec.clone());
                {
                    let mut lock = self.auth_lock.lock().unwrap_or_else(|e| e.into_inner());
                    if lock.signature == sig {
                        *lock = AuthFailureLock::default();
                    }
                }
                {
                    let mut st = self.stats.lock().unwrap_or_else(|e| e.into_inner());
                    st.last_dims = dims;
                    st.last_status = "success".to_string();
                }
                Ok(vec)
            }
            Ok(_) => {
                let mut st = self.stats.lock().unwrap_or_else(|e| e.into_inner());
                st.last_dims = 0;
                st.last_status = "empty".to_string();
                Err("임베딩 서버가 유효한 벡터를 반환하지 않았습니다.".to_string())
            }
            Err(EmbedProviderError::Auth(msg)) => {
                {
                    let mut lock = self.auth_lock.lock().unwrap_or_else(|e| e.into_inner());
                    *lock = AuthFailureLock {
                        signature: sig.to_string(),
                        disabled_until_ms: now_ms().saturating_add(EMBED_AUTH_LOCK_MS),
                        reason: msg.clone(),
                    };
                }
                {
                    let mut st = self.stats.lock().unwrap_or_else(|e| e.into_inner());
                    st.last_status = "disabled-auth".to_string();
                }
                Err(msg)
            }
            Err(EmbedProviderError::Other(msg)) => {
                {
                    let mut lock = self.auth_lock.lock().unwrap_or_else(|e| e.into_inner());
                    if lock.signature == sig {
                        *lock = AuthFailureLock::default();
                    }
                }
                {
                    let mut st = self.stats.lock().unwrap_or_else(|e| e.into_inner());
                    st.last_status = "error".to_string();
                }
                Err(msg)
            }
        }
    }

    pub async fn embed_many(
        &self,
        cfg: &EmbeddingConfig,
        texts: &[String],
    ) -> Result<EmbeddingBatchResult, RouterError> {
        if texts.is_empty() {
            return Err(RouterError::Message(
                "임베딩할 입력 배열이 비어 있습니다.".to_string(),
            ));
        }
        let started = Instant::now();
        let prov = canonical_embed_provider(&cfg.provider);
        let model = cfg.model.trim().to_string();
        let slice = &texts[..texts.len().min(EMBED_MAX_BATCH)];
        let mut out = Vec::with_capacity(slice.len());
        let mut dims = 0usize;
        for t in slice {
            let res = self.embed(cfg, t).await?;
            dims = res.dims;
            out.push(res.embedding);
        }
        Ok(EmbeddingBatchResult {
            provider: prov,
            model,
            dims,
            latency_ms: started.elapsed().as_millis() as u64,
            embeddings: out,
        })
    }

    pub async fn test_connection(
        &self,
        cfg: &EmbeddingConfig,
    ) -> Result<EmbeddingTestResult, RouterError> {
        let started = Instant::now();
        let prov = canonical_embed_provider(&cfg.provider);
        let model = cfg.model.trim().to_string();
        let vec = request_embedding_vector(&self.http, &self.vertex_cache, cfg, "connection probe")
            .await
            .map_err(|e| RouterError::Message(e.to_string()))?;
        if !is_valid_vector(&vec) {
            return Err(RouterError::Message("벡터를 받지 못했습니다.".to_string()));
        }
        Ok(EmbeddingTestResult {
            ok: true,
            provider: prov,
            model,
            dims: vec.len(),
            latency_ms: started.elapsed().as_millis() as u64,
        })
    }

    pub fn status(&self, cfg: &EmbeddingConfig) -> EmbeddingStatus {
        let cache_size = self.cache.lock().unwrap_or_else(|e| e.into_inner()).len();
        let st = self.stats.lock().unwrap_or_else(|e| e.into_inner()).clone();
        EmbeddingStatus {
            configured: is_embedding_configured(cfg),
            provider: canonical_embed_provider(&cfg.provider),
            model: cfg.model.trim().to_string(),
            total_calls: st.total_calls,
            cache_hits: st.cache_hits,
            provider_calls: st.provider_calls,
            cache_size,
            last_provider: st.last_provider,
            last_model: st.last_model,
            last_dims: st.last_dims,
            last_status: st.last_status,
        }
    }

    pub fn clear_cache(&self) -> usize {
        let cleared = self.cache.lock().unwrap_or_else(|e| e.into_inner()).clear();
        *self.auth_lock.lock().unwrap_or_else(|e| e.into_inner()) = AuthFailureLock::default();
        self.vertex_cache
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
        cleared
    }
}

#[cfg(test)]
mod tests {
    use std::net::SocketAddr;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    use serde_json::json;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    use super::*;

    #[test]
    fn url_normalization_and_similarity_helpers() {
        assert_eq!(
            resolve_embed_base_url("openai", ""),
            "https://api.openai.com"
        );
        assert_eq!(
            resolve_embed_base_url("voyageai", ""),
            "https://api.voyageai.com"
        );
        assert_eq!(
            resolve_embed_base_url("ollama", ""),
            "http://localhost:11434/api/embed"
        );

        assert_eq!(
            normalize_gemini_embed_endpoint("", "models/gemini-embedding-001"),
            "https://generativelanguage.googleapis.com/v1beta/models/gemini-embedding-001:embedContent"
        );
        assert_eq!(
            normalize_gemini_embed_endpoint(
                "https://generativelanguage.googleapis.com",
                "text-embedding-004"
            ),
            "https://generativelanguage.googleapis.com/v1beta/models/text-embedding-004:embedContent"
        );
        assert_eq!(
            normalize_gemini_embed_endpoint(
                "https://proxy.example.com/gem",
                "gemini-embedding-001"
            ),
            "https://proxy.example.com/gem/models/gemini-embedding-001:embedContent"
        );

        assert_eq!(
            normalize_ollama_embed_base("http://localhost:11434/v1/embeddings"),
            "http://localhost:11434"
        );
        assert_eq!(
            normalize_ollama_embed_base("http://127.0.0.1:11434/api/embed/"),
            "http://127.0.0.1:11434"
        );

        assert!(is_probably_local_network_url(
            "http://localhost:11434/api/embed"
        ));
        assert!(is_probably_local_network_url("http://192.168.1.50:11434"));
        assert!(!is_probably_local_network_url("https://api.openai.com/v1"));

        assert!((cosine_similarity(&[1.0, 0.0], &[1.0, 0.0]) - 1.0).abs() < 1e-9);
        assert!((cosine_similarity(&[1.0, 0.0], &[0.0, 1.0]) - 0.0).abs() < 1e-9);
        assert_eq!(cosine_similarity(&[1.0], &[1.0, 2.0]), 0.0);
        assert!(is_valid_vector(&[0.1, -0.2]));
        assert!(!is_valid_vector(&[]));
        assert!(!is_valid_vector(&[f64::NAN]));
    }

    #[derive(Default)]
    struct MockEmbedState {
        openai_calls: AtomicUsize,
        cohere_calls: AtomicUsize,
        gemini_calls: AtomicUsize,
        ollama_embed_calls: AtomicUsize,
        ollama_legacy_calls: AtomicUsize,
        fail_401: std::sync::atomic::AtomicBool,
        ollama_404: std::sync::atomic::AtomicBool,
    }

    async fn read_http_request(stream: &mut tokio::net::TcpStream) -> (String, String, String) {
        let mut buf = Vec::with_capacity(4096);
        let mut tmp = [0u8; 2048];
        let header_end;
        loop {
            let n = stream.read(&mut tmp).await.unwrap();
            if n == 0 {
                header_end = buf.len();
                break;
            }
            buf.extend_from_slice(&tmp[..n]);
            if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                header_end = pos + 4;
                break;
            }
        }
        let head = String::from_utf8_lossy(&buf[..header_end]).to_string();
        let content_len = head
            .lines()
            .find_map(|l| {
                let (k, v) = l.split_once(':')?;
                if k.trim().eq_ignore_ascii_case("content-length") {
                    v.trim().parse::<usize>().ok()
                } else {
                    None
                }
            })
            .unwrap_or(0);
        while buf.len() < header_end + content_len {
            let n = stream.read(&mut tmp).await.unwrap();
            if n == 0 {
                break;
            }
            buf.extend_from_slice(&tmp[..n]);
        }
        let path = head
            .lines()
            .next()
            .and_then(|l| l.split_whitespace().nth(1))
            .unwrap_or("/")
            .to_string();
        let body = String::from_utf8_lossy(&buf[header_end..]).to_string();
        (path, head, body)
    }

    async fn write_http_response(
        stream: &mut tokio::net::TcpStream,
        status: u16,
        reason: &str,
        body: &str,
    ) {
        let resp = format!(
            "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        let _ = stream.write_all(resp.as_bytes()).await;
    }

    async fn spawn_mock_embed_server() -> (String, Arc<MockEmbedState>, tokio::task::JoinHandle<()>)
    {
        let st = Arc::new(MockEmbedState::default());
        let st_bg = st.clone();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr: SocketAddr = listener.local_addr().unwrap();
        let handle = tokio::spawn(async move {
            loop {
                let Ok((mut stream, _)) = listener.accept().await else {
                    break;
                };
                let st = st_bg.clone();
                tokio::spawn(async move {
                    let (path, head, body) = read_http_request(&mut stream).await;
                    let low_head = head.to_ascii_lowercase();
                    if path == "/v1/embeddings" {
                        st.openai_calls.fetch_add(1, Ordering::SeqCst);
                        if st.fail_401.load(Ordering::SeqCst) {
                            write_http_response(
                                &mut stream,
                                401,
                                "Unauthorized",
                                &json!({ "error": { "message": "Invalid API key" } }).to_string(),
                            )
                            .await;
                            return;
                        }
                        assert!(low_head.contains("authorization: bearer "));
                        let v: serde_json::Value = serde_json::from_str(&body).unwrap();
                        let input = v["input"][0].as_str().unwrap_or("");
                        let vec = if input == "connection probe" {
                            vec![0.5, 0.5, 0.5]
                        } else {
                            vec![0.1, 0.2, 0.3]
                        };
                        write_http_response(
                            &mut stream,
                            200,
                            "OK",
                            &json!({
                                "object": "list",
                                "data": [{ "object": "embedding", "index": 0, "embedding": vec }],
                                "model": v["model"]
                            })
                            .to_string(),
                        )
                        .await;
                    } else if path == "/v2/embed" {
                        st.cohere_calls.fetch_add(1, Ordering::SeqCst);
                        let v: serde_json::Value = serde_json::from_str(&body).unwrap();
                        assert_eq!(v["input_type"], "search_document");
                        assert_eq!(v["embedding_types"][0], "float");
                        write_http_response(
                            &mut stream,
                            200,
                            "OK",
                            &json!({ "embeddings": { "float": [[0.4, 0.5, 0.6, 0.7]] } })
                                .to_string(),
                        )
                        .await;
                    } else if path.starts_with("/models/") && path.ends_with(":embedContent") {
                        st.gemini_calls.fetch_add(1, Ordering::SeqCst);
                        assert!(low_head.contains("x-goog-api-key:"));
                        let v: serde_json::Value = serde_json::from_str(&body).unwrap();
                        assert!(v["content"]["parts"][0]["text"].as_str().is_some());
                        write_http_response(
                            &mut stream,
                            200,
                            "OK",
                            &json!({ "embedding": { "values": [0.9, 0.8] } }).to_string(),
                        )
                        .await;
                    } else if path == "/api/embed" {
                        st.ollama_embed_calls.fetch_add(1, Ordering::SeqCst);
                        assert!(!low_head.contains("authorization:"));
                        if st.ollama_404.load(Ordering::SeqCst) {
                            write_http_response(&mut stream, 404, "Not Found", "{}").await;
                            return;
                        }
                        write_http_response(
                            &mut stream,
                            200,
                            "OK",
                            &json!({ "embeddings": [[0.11, 0.22, 0.33]] }).to_string(),
                        )
                        .await;
                    } else if path == "/api/embeddings" {
                        st.ollama_legacy_calls.fetch_add(1, Ordering::SeqCst);
                        let v: serde_json::Value = serde_json::from_str(&body).unwrap();
                        assert!(v["prompt"].as_str().is_some());
                        write_http_response(
                            &mut stream,
                            200,
                            "OK",
                            &json!({ "embedding": [0.44, 0.55] }).to_string(),
                        )
                        .await;
                    } else {
                        write_http_response(&mut stream, 404, "Not Found", "{}").await;
                    }
                });
            }
        });
        (format!("http://{addr}"), st, handle)
    }

    #[tokio::test]
    async fn embedding_providers_cache_auth_lock_and_ollama_fallback() {
        let (base, st, handle) = spawn_mock_embed_server().await;
        let svc = EmbeddingService::new();

        // 1) OpenAI compat + LRU cache hit
        let oa_cfg = EmbeddingConfig {
            provider: "openai".to_string(),
            base_url: format!("{base}/v1"),
            api_key: "sk-test-123".to_string(),
            model: "text-embedding-3-small".to_string(),
            timeout_ms: 5_000,
            extra: Default::default(),
        };
        let r1 = svc.embed(&oa_cfg, "hello world").await.unwrap();
        assert!(!r1.cached);
        assert_eq!(r1.dims, 3);
        let r2 = svc.embed(&oa_cfg, "hello world").await.unwrap();
        assert!(r2.cached);
        assert_eq!(st.openai_calls.load(Ordering::SeqCst), 1);

        let test_res = svc.test_connection(&oa_cfg).await.unwrap();
        assert!(test_res.ok);
        assert_eq!(test_res.dims, 3);

        // 2) Cohere
        let co_cfg = EmbeddingConfig {
            provider: "cohere".to_string(),
            base_url: base.clone(),
            api_key: "co-key".to_string(),
            model: "embed-multilingual-v3.0".to_string(),
            timeout_ms: 5_000,
            extra: Default::default(),
        };
        let co_res = svc.embed(&co_cfg, "cohere doc").await.unwrap();
        assert_eq!(co_res.dims, 4);
        assert_eq!(st.cohere_calls.load(Ordering::SeqCst), 1);

        // 3) Gemini
        let gem_cfg = EmbeddingConfig {
            provider: "gemini".to_string(),
            base_url: base.clone(),
            api_key: "AIza-test".to_string(),
            model: "gemini-embedding-001".to_string(),
            timeout_ms: 5_000,
            extra: Default::default(),
        };
        let gem_res = svc.embed(&gem_cfg, "gem text").await.unwrap();
        assert_eq!(gem_res.dims, 2);
        assert_eq!(st.gemini_calls.load(Ordering::SeqCst), 1);

        // 4) Ollama primary + 404 legacy fallback
        let ol_cfg = EmbeddingConfig {
            provider: "ollama".to_string(),
            base_url: format!("{base}/api/embed"),
            api_key: "ignored-local-key".to_string(),
            model: "nomic-embed-text".to_string(),
            timeout_ms: 5_000,
            extra: Default::default(),
        };
        let ol_res = svc.embed(&ol_cfg, "local one").await.unwrap();
        assert_eq!(ol_res.dims, 3);
        st.ollama_404.store(true, Ordering::SeqCst);
        let ol_legacy = svc.embed(&ol_cfg, "local two").await.unwrap();
        assert_eq!(ol_legacy.dims, 2);
        assert_eq!(st.ollama_legacy_calls.load(Ordering::SeqCst), 1);

        // 5) Auth lock on 401 + clear_cache resets lock
        st.fail_401.store(true, Ordering::SeqCst);
        let calls_before = st.openai_calls.load(Ordering::SeqCst);
        assert!(svc.embed(&oa_cfg, "uncached auth test").await.is_err());
        assert_eq!(st.openai_calls.load(Ordering::SeqCst), calls_before + 1);
        // Locked -> does not hit upstream again
        assert!(svc.embed(&oa_cfg, "uncached auth test 2").await.is_err());
        assert_eq!(st.openai_calls.load(Ordering::SeqCst), calls_before + 1);

        svc.clear_cache();
        st.fail_401.store(false, Ordering::SeqCst);
        let recovered = svc.embed(&oa_cfg, "uncached auth test 2").await.unwrap();
        assert_eq!(recovered.dims, 3);

        handle.abort();
    }
}
