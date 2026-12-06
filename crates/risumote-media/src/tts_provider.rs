// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! TTS HTTP synthesis drivers (Fish Speech / OpenAI-compat), LRU audio cache,
//! msgpack/JSON endpoint discovery, and persistent `.risumote-tts-scripts.json` store.

use std::collections::{HashMap, HashSet, VecDeque};
use std::fs;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

use reqwest::Client;
use risumote_core::atomic_fs::{resolve_read_path, write_atomic_private};
use rmpv::Value as MsgpackValue;
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use url::Url;

use crate::tts_config::{
    build_tts_bot_key_str, clamp_chars, normalize_gender, normalize_kind, normalize_tts_config,
    normalize_tts_endpoint_url, tts_provider_meta, val_f64, val_str, SpeechModelSpec,
};
use crate::tts_parser::{
    chrono_now_ms, clean_text_for_tts, format_fish_tagged_text, is_speakable_text,
    resolve_segment_voice, sanitize_tone_tags_array,
};

pub const TTS_SCRIPTS_FILE: &str = ".risumote-tts-scripts.json";
pub const LEGACY_TTS_SCRIPTS_FILE: &str = ".risustand-tts-scripts.json";
const MAX_CACHE_ENTRIES: usize = 120;
const MAX_CACHE_BYTES: usize = 48 * 1024 * 1024;
const MAX_SCRIPT_ENTRIES: usize = 500;

pub fn format_to_mime(format: &str) -> &'static str {
    match format {
        "wav" => "audio/wav",
        "opus" => "audio/ogg",
        _ => "audio/mpeg",
    }
}

pub fn detect_audio_mime_from_bytes(buf: &[u8], fallback_format: &str) -> &'static str {
    if buf.len() >= 4 {
        if &buf[0..4] == b"RIFF" {
            return "audio/wav";
        }
        if &buf[0..4] == b"OggS" {
            return "audio/ogg";
        }
        if &buf[0..4] == b"fLaC" {
            return "audio/flac";
        }
        if &buf[0..3] == b"ID3" || (buf[0] == 0xFF && (buf[1] & 0xE0) == 0xE0) {
            return "audio/mpeg";
        }
    }
    format_to_mime(fallback_format)
}

pub fn is_likely_json_or_html_error(buf: &[u8], content_type: &str) -> bool {
    let ct = content_type.to_ascii_lowercase();
    if ct.contains("application/json") || ct.contains("text/html") || ct.starts_with("text/plain") {
        return true;
    }
    if buf.is_empty() {
        return true;
    }
    let head_len = buf.len().min(64);
    let head = String::from_utf8_lossy(&buf[..head_len]);
    let trimmed = head.trim_start();
    trimmed.starts_with('{') || trimmed.starts_with("<html") || trimmed.starts_with("<!DOCTYPE")
}

#[derive(Debug, Clone)]
pub struct CachedAudioEntry {
    pub bytes: Vec<u8>,
    pub mime: String,
    pub voice_id: String,
    pub tone_tags: Vec<String>,
    pub instruction: String,
    pub provider: String,
}

#[derive(Debug, Clone)]
pub struct SynthesizedAudio {
    pub bytes: Vec<u8>,
    pub mime: String,
    pub voice_id: String,
    pub tone_tags: Vec<String>,
    pub instruction: String,
    pub provider: String,
    pub cache_hit: bool,
}

#[derive(Default)]
struct TtsAudioCache {
    order: VecDeque<String>,
    map: HashMap<String, CachedAudioEntry>,
    total_bytes: usize,
}

impl TtsAudioCache {
    fn get(&mut self, key: &str) -> Option<CachedAudioEntry> {
        let entry = self.map.get(key)?.clone();
        self.order.retain(|k| k != key);
        self.order.push_back(key.to_string());
        Some(entry)
    }

    fn put(&mut self, key: String, entry: CachedAudioEntry) {
        if entry.bytes.is_empty() || entry.bytes.len() > MAX_CACHE_BYTES {
            return;
        }
        if let Some(old) = self.map.remove(&key) {
            self.total_bytes = self.total_bytes.saturating_sub(old.bytes.len());
            self.order.retain(|k| k != &key);
        }
        while (self.map.len() >= MAX_CACHE_ENTRIES
            || self.total_bytes + entry.bytes.len() > MAX_CACHE_BYTES)
            && !self.order.is_empty()
        {
            if let Some(oldest_k) = self.order.pop_front() {
                if let Some(removed) = self.map.remove(&oldest_k) {
                    self.total_bytes = self.total_bytes.saturating_sub(removed.bytes.len());
                }
            }
        }
        self.total_bytes += entry.bytes.len();
        self.order.push_back(key.clone());
        self.map.insert(key, entry);
    }

    fn clear(&mut self) {
        self.order.clear();
        self.map.clear();
        self.total_bytes = 0;
    }
}

#[derive(Debug, Clone, Default)]
pub struct SynthesizeOptions {
    pub char_name: String,
    pub override_voice_id: String,
    pub chat_key: String,
    pub timeout_ms: Option<u64>,
}

#[derive(Debug, Clone, Default)]
pub struct TestTtsOptions {
    pub text: String,
    pub kind: String,
    pub speaker: String,
    pub gender: String,
    pub voice_id: String,
    pub tone_tag: String,
    pub tone_tags: Option<Vec<String>>,
    pub instruction: String,
    pub speed: Option<f64>,
    pub manual_override: bool,
    pub chat_key: String,
}

pub struct TtsProvider {
    http: Client,
    cache: Mutex<TtsAudioCache>,
}

impl Default for TtsProvider {
    fn default() -> Self {
        Self::new()
    }
}

impl TtsProvider {
    pub fn new() -> Self {
        let http = Client::builder()
            .connect_timeout(Duration::from_secs(10))
            .build()
            .expect("build tts reqwest client");
        Self {
            http,
            cache: Mutex::new(TtsAudioCache::default()),
        }
    }

    pub fn clear_cache(&self) {
        self.cache.lock().expect("tts cache lock").clear();
    }

    pub fn cache_stats(&self) -> (usize, usize) {
        let g = self.cache.lock().expect("tts cache lock");
        (g.map.len(), g.total_bytes)
    }

    pub async fn synthesize_segment(
        &self,
        segment: &Value,
        raw_tts_cfg: &Value,
        opts: &SynthesizeOptions,
    ) -> Result<SynthesizedAudio, String> {
        let cfg = normalize_tts_config(raw_tts_cfg);
        let seg_val = if segment.is_object() {
            segment.clone()
        } else {
            json!({ "text": val_str(Some(segment)) })
        };
        let text: String = val_str(seg_val.get("text"))
            .chars()
            .filter(|&c| c != '\u{E000}' && c != '\u{E001}')
            .collect();
        let text = text.trim().to_string();
        if !is_speakable_text(&text) {
            return Err("합성할 대사 또는 지문 텍스트가 비어 있습니다.".to_string());
        }

        let default_char = if opts.char_name.is_empty() {
            "Character"
        } else {
            opts.char_name.as_str()
        };
        let mut resolved = resolve_segment_voice(&seg_val, &cfg, default_char, &opts.chat_key);
        if !opts.override_voice_id.trim().is_empty() {
            resolved.voice_id = opts.override_voice_id.trim().to_string();
        }

        let provider = cfg
            .get("provider")
            .and_then(Value::as_str)
            .unwrap_or("fish_local");
        let meta = tts_provider_meta(provider);
        let endpoint = {
            let u = val_str(cfg.get("apiUrl"));
            if u.is_empty() {
                meta.api_url.to_string()
            } else {
                u
            }
        };
        let model = val_str(cfg.get("model"));
        let format = val_str(cfg.get("format"));
        let fish_tag_style = val_str(cfg.get("fishTagStyle"));

        let sig_json = json!({
            "provider": provider,
            "endpoint": endpoint,
            "model": model,
            "format": format,
            "fishTagStyle": fish_tag_style,
            "voiceId": resolved.voice_id,
            "toneTags": resolved.tone_tags,
            "instruction": if meta.kind == "openai_compat" { &resolved.instruction } else { "" },
            "speed": if meta.kind == "openai_compat" { json!(resolved.speed) } else { json!(1) },
            "temperature": resolved.temperature,
            "topP": resolved.top_p,
            "text": text,
        });
        let mut hasher = Sha256::new();
        hasher.update(sig_json.to_string().as_bytes());
        let key_sig = hex::encode(hasher.finalize());

        if let Some(hit) = self.cache.lock().expect("tts cache lock").get(&key_sig) {
            return Ok(SynthesizedAudio {
                bytes: hit.bytes,
                mime: hit.mime,
                voice_id: hit.voice_id,
                tone_tags: hit.tone_tags,
                instruction: hit.instruction,
                provider: hit.provider,
                cache_hit: true,
            });
        }

        let api_key = val_str(cfg.get("apiKey"));
        if !meta.is_local && api_key.is_empty() {
            return Err(format!(
                "{} API 키가 비어 있습니다. [모델/번역] 탭의 TTS 설정에서 API 키를 입력하세요.",
                meta.label
            ));
        }

        let mut req_builder = self.http.post(&endpoint);
        if let Some(ms) = opts.timeout_ms.filter(|&m| m > 0) {
            req_builder = req_builder.timeout(Duration::from_millis(ms));
        }

        let payload = if meta.kind == "fish" {
            let tagged_text = format_fish_tagged_text(&text, &resolved.tone_tags, &fish_tag_style);
            if !api_key.is_empty() {
                req_builder = req_builder.header("Authorization", format!("Bearer {api_key}"));
            }
            if !model.is_empty() {
                req_builder = req_builder.header("model", &model);
            }
            let mut obj = Map::new();
            obj.insert("text".into(), Value::String(tagged_text));
            obj.insert(
                "format".into(),
                Value::String(if format.is_empty() {
                    "mp3".into()
                } else {
                    format.clone()
                }),
            );
            obj.insert("temperature".into(), json!(resolved.temperature));
            obj.insert("top_p".into(), json!(resolved.top_p));
            if !resolved.voice_id.is_empty() {
                obj.insert(
                    "reference_id".into(),
                    Value::String(resolved.voice_id.clone()),
                );
            }
            Value::Object(obj)
        } else {
            let auth_val = if api_key.is_empty() {
                "local"
            } else {
                api_key.as_str()
            };
            req_builder = req_builder.header("Authorization", format!("Bearer {auth_val}"));
            let mut obj = Map::new();
            obj.insert(
                "model".into(),
                Value::String(if model.is_empty() {
                    meta.model.to_string()
                } else {
                    model
                }),
            );
            obj.insert("input".into(), Value::String(text));
            if !resolved.voice_id.is_empty() {
                obj.insert("voice".into(), Value::String(resolved.voice_id.clone()));
            } else if provider != "openai_compat_local" {
                obj.insert("voice".into(), Value::String("alloy".to_string()));
            }
            obj.insert(
                "response_format".into(),
                Value::String(if format.is_empty() {
                    "mp3".into()
                } else {
                    format.clone()
                }),
            );
            obj.insert("speed".into(), json!(resolved.speed));
            if !resolved.instruction.is_empty() {
                obj.insert(
                    "instructions".into(),
                    Value::String(resolved.instruction.clone()),
                );
            }
            Value::Object(obj)
        };

        let resp = req_builder
            .json(&payload)
            .send()
            .await
            .map_err(|e| format!("TTS 요청 실패: {e}"))?;
        let ct = resp
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_string();

        if !resp.status().is_success() {
            let status = resp.status().as_u16();
            let err_txt = resp.text().await.unwrap_or_default();
            let preview = clamp_chars(&err_txt, 300);
            return Err(format!("TTS 서버 HTTP {status}: {preview}"));
        }

        let bytes = resp
            .bytes()
            .await
            .map_err(|e| format!("TTS 오디오 응답 읽기 실패: {e}"))?
            .to_vec();
        if bytes.is_empty() || is_likely_json_or_html_error(&bytes, &ct) {
            let preview_bytes = &bytes[..bytes.len().min(300)];
            let preview = String::from_utf8_lossy(preview_bytes);
            return Err(format!(
                "TTS 서버가 오디오 대신 오류 응답을 반환했습니다: {preview}"
            ));
        }

        let mime = if ct.to_ascii_lowercase().starts_with("audio/") {
            ct.split(';')
                .next()
                .unwrap_or("audio/mpeg")
                .trim()
                .to_string()
        } else {
            detect_audio_mime_from_bytes(&bytes, &format).to_string()
        };

        let cached_entry = CachedAudioEntry {
            bytes: bytes.clone(),
            mime: mime.clone(),
            voice_id: resolved.voice_id.clone(),
            tone_tags: resolved.tone_tags.clone(),
            instruction: resolved.instruction.clone(),
            provider: provider.to_string(),
        };
        self.cache
            .lock()
            .expect("tts cache lock")
            .put(key_sig, cached_entry);

        Ok(SynthesizedAudio {
            bytes,
            mime,
            voice_id: resolved.voice_id,
            tone_tags: resolved.tone_tags,
            instruction: resolved.instruction,
            provider: provider.to_string(),
            cache_hit: false,
        })
    }

    pub async fn test_connection(
        &self,
        raw_tts_cfg: &Value,
        opts: &TestTtsOptions,
    ) -> Result<SynthesizedAudio, String> {
        let cfg = normalize_tts_config(raw_tts_cfg);
        let sample_text = if opts.text.trim().is_empty() {
            "안녕하세요. RisuMote 음성 테스트입니다."
        } else {
            opts.text.trim()
        };
        let mut seg = Map::new();
        seg.insert(
            "kind".into(),
            Value::String(normalize_kind(&opts.kind).into()),
        );
        seg.insert(
            "speaker".into(),
            Value::String(if opts.speaker.trim().is_empty() {
                "Tester".into()
            } else {
                opts.speaker.trim().into()
            }),
        );
        seg.insert(
            "gender".into(),
            Value::String(normalize_gender(&opts.gender).into()),
        );
        seg.insert("tone".into(), Value::String(opts.tone_tag.trim().into()));
        if let Some(ref tags) = opts.tone_tags {
            seg.insert("toneTags".into(), json!(tags));
        }
        seg.insert(
            "instruction".into(),
            Value::String(opts.instruction.trim().into()),
        );
        if let Some(sp) = opts.speed.filter(|x| x.is_finite()) {
            seg.insert("speed".into(), json!(sp));
        }
        if opts.manual_override {
            seg.insert("manualOverride".into(), Value::Bool(true));
        }
        if !opts.voice_id.trim().is_empty() {
            seg.insert("voiceId".into(), Value::String(opts.voice_id.trim().into()));
        }
        seg.insert("text".into(), Value::String(sample_text.into()));

        let timeout_ms = cfg.get("timeoutMs").and_then(Value::as_u64);
        self.synthesize_segment(
            &Value::Object(seg),
            &cfg,
            &SynthesizeOptions {
                char_name: String::new(),
                override_voice_id: opts.voice_id.trim().to_string(),
                chat_key: opts.chat_key.clone(),
                timeout_ms,
            },
        )
        .await
    }
}

// ================= Discovery & Models =================

pub fn parse_fish_references_payload(buf: &[u8], content_type: &str) -> Vec<String> {
    let ct = content_type.to_ascii_lowercase();
    let txt = String::from_utf8_lossy(buf);
    let trimmed = txt.trim_start();
    if ct.contains("json") || trimmed.starts_with('{') || trimmed.starts_with('[') {
        if let Ok(j) = serde_json::from_str::<Value>(trimmed) {
            let arr_opt = j
                .as_array()
                .or_else(|| j.get("reference_ids").and_then(Value::as_array));
            if let Some(arr) = arr_opt {
                return arr
                    .iter()
                    .map(|v| val_str(Some(v)).trim().to_string())
                    .filter(|s| !s.is_empty())
                    .collect();
            }
        }
        return Vec::new();
    }

    let mut cur = Cursor::new(buf);
    if let Ok(MsgpackValue::Map(entries)) = rmpv::decode::read_value(&mut cur) {
        for (k, v) in entries {
            if k.as_str() == Some("reference_ids") {
                if let Some(arr) = v.as_array() {
                    return arr
                        .iter()
                        .filter_map(|x| x.as_str().map(str::trim))
                        .filter(|s| !s.is_empty())
                        .map(str::to_string)
                        .collect();
                }
            }
        }
    }
    Vec::new()
}

fn derive_endpoint_roots(resolved_endpoint: &str) -> (String, String) {
    let Ok(u) = Url::parse(resolved_endpoint) else {
        return (
            resolved_endpoint.to_string(),
            format!("{resolved_endpoint}/v1"),
        );
    };
    let origin = u.origin().ascii_serialization();
    let p = u.path().trim_end_matches('/');
    let v1_base = if let Some(prefix) = p.strip_suffix("/v1/audio/speech") {
        format!("{origin}{prefix}/v1")
    } else if let Some(prefix) = p.strip_suffix("/v1/tts") {
        format!("{origin}{prefix}/v1")
    } else if let Some(prefix) = p.strip_suffix("/audio/speech") {
        format!("{origin}{prefix}")
    } else if let Some(prefix) = p.strip_suffix("/tts") {
        format!("{origin}{prefix}")
    } else if !p.is_empty() && p != "/" {
        format!("{origin}{p}")
    } else {
        format!("{origin}/v1")
    };
    (origin, v1_base)
}

fn dedupe_models(list: Vec<(&str, &str)>) -> Vec<Value> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for (id_raw, label_raw) in list {
        let id = id_raw.trim();
        if id.is_empty() || !seen.insert(id.to_string()) {
            continue;
        }
        let label = label_raw.trim();
        out.push(json!({
            "id": id,
            "label": if label.is_empty() { id } else { label },
        }));
    }
    out
}

fn dedupe_model_values(list: Vec<Value>) -> Vec<Value> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for item in list {
        let id = if let Some(s) = item.as_str() {
            s.trim().to_string()
        } else {
            val_str(item.get("id")).trim().to_string()
        };
        if id.is_empty() || !seen.insert(id.clone()) {
            continue;
        }
        let label = item
            .get("label")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(&id)
            .to_string();
        out.push(json!({ "id": id, "label": label }));
    }
    out
}

fn map_fish_family_to_model(family: &str) -> Option<(String, String)> {
    let f = family.trim().to_ascii_lowercase();
    if f.is_empty() {
        return None;
    }
    match f.as_str() {
        "s2" | "s2-pro" | "dual_ar" => Some(("s2-pro".into(), "s2-pro (로드됨 · S2-Pro)".into())),
        "drama3" | "drama-3" | "fish_omni" | "omni" => {
            Some(("drama-3".into(), "drama-3 (로드됨 · Drama 3)".into()))
        }
        "s1" => Some(("s1".into(), "s1 (로드됨 · S1)".into())),
        _ => Some((f.clone(), format!("{f} (로드됨)"))),
    }
}

async fn fetch_bytes_with_timeout(
    http: &Client,
    url: &str,
    auth_bearer: Option<&str>,
    accept_json: bool,
    timeout_ms: u64,
) -> Option<(Vec<u8>, String)> {
    let mut req = http
        .get(url)
        .timeout(Duration::from_millis(timeout_ms.max(500)));
    if let Some(tok) = auth_bearer {
        req = req.header("Authorization", format!("Bearer {tok}"));
    }
    if accept_json {
        req = req.header("Accept", "application/json");
    }
    let resp = req.send().await.ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let ct = resp
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_string();
    let bytes = resp.bytes().await.ok()?.to_vec();
    Some((bytes, ct))
}

pub async fn list_tts_models(http: &Client, raw_tts_cfg: &Value, timeout_ms: u64) -> Value {
    let cfg = normalize_tts_config(raw_tts_cfg);
    let provider = cfg
        .get("provider")
        .and_then(Value::as_str)
        .unwrap_or("fish_local");
    let meta = tts_provider_meta(provider);
    let raw_url = val_str(cfg.get("apiUrl"));
    let norm_url = normalize_tts_endpoint_url(&raw_url, provider);
    let resolved_endpoint = if norm_url.is_empty() {
        meta.api_url.to_string()
    } else {
        norm_url
    };
    let (origin, v1_base) = derive_endpoint_roots(&resolved_endpoint);
    let api_key = val_str(cfg.get("apiKey"));
    let auth_opt = (!api_key.is_empty()).then_some(api_key.as_str());

    if provider == "fish_local" {
        let u_health = format!("{origin}/v1/health");
        let u_def = format!("{origin}/v1/tts/defaults");
        let u_refs = format!("{origin}/v1/references/list");
        let (health_r, def_r, refs_r) = tokio::join!(
            fetch_bytes_with_timeout(http, &u_health, auth_opt, false, timeout_ms),
            fetch_bytes_with_timeout(http, &u_def, auth_opt, false, timeout_ms),
            fetch_bytes_with_timeout(http, &u_refs, auth_opt, true, timeout_ms)
        );
        let healthy = health_r.is_some();
        let mut detected_family = String::new();
        let mut models = Vec::new();
        if let Some((buf, _)) = def_r {
            if let Ok(def_json) = serde_json::from_slice::<Value>(&buf) {
                detected_family = val_str(def_json.get("model_family")).trim().to_string();
                if let Some((mid, mlabel)) = map_fish_family_to_model(&detected_family) {
                    models.push(json!({ "id": mid, "label": mlabel }));
                }
            }
        }
        models.push(json!({ "id": "s2-pro", "label": "s2-pro" }));
        models.push(json!({ "id": "drama-3", "label": "drama-3" }));
        models.push(json!({ "id": "s1", "label": "s1" }));

        let voices = refs_r
            .map(|(buf, ct)| parse_fish_references_payload(&buf, &ct))
            .unwrap_or_default();
        let voice_items: Vec<Value> = voices
            .iter()
            .map(|id| json!({ "id": id, "label": id, "group": "fish" }))
            .collect();
        let deduped = dedupe_model_values(models);
        let status_msg = if healthy {
            let fam_msg = if detected_family.is_empty() {
                "응답 정상".to_string()
            } else {
                format!("로드됨: {detected_family}")
            };
            format!(
                "Fish 로컬 서버 연결됨 ({fam_msg}) · 보이스 {}개",
                voices.len()
            )
        } else {
            "로컬 Fish 서버에 연결하지 못했습니다. 기본 모델 목록만 표시합니다.".to_string()
        };
        return json!({
            "models": deduped,
            "voices": voices,
            "voiceGroup": "fish",
            "voiceItems": voice_items,
            "detectedFamily": detected_family,
            "healthy": healthy,
            "resolvedEndpoint": resolved_endpoint,
            "statusMsg": status_msg,
        });
    }

    if provider == "fish_cloud" {
        let models = dedupe_models(vec![
            ("s2-pro", "s2-pro (최신 S2-Pro)"),
            ("s2.1-pro", "s2.1-pro"),
            ("s2.1-pro-free", "s2.1-pro-free"),
            ("drama-3", "drama-3"),
            ("s1", "s1"),
        ]);
        let mut voices = Vec::new();
        let mut voice_items = Vec::new();
        if let Some(key) = auth_opt {
            if let Some((buf, _)) = fetch_bytes_with_timeout(
                http,
                "https://api.fish.audio/model?self=true&page_size=20",
                Some(key),
                false,
                timeout_ms,
            )
            .await
            {
                if let Ok(vj) = serde_json::from_slice::<Value>(&buf) {
                    let items = vj
                        .get("items")
                        .and_then(Value::as_array)
                        .or_else(|| vj.as_array())
                        .cloned()
                        .unwrap_or_default();
                    for x in items {
                        let id = val_str(x.get("_id").or_else(|| x.get("id")))
                            .trim()
                            .to_string();
                        if id.is_empty() {
                            continue;
                        }
                        let title = val_str(x.get("title").or_else(|| x.get("name")))
                            .trim()
                            .to_string();
                        let label = if title.is_empty() {
                            id.clone()
                        } else {
                            format!("{title} ({id})")
                        };
                        voices.push(id.clone());
                        voice_items.push(json!({ "id": id, "label": label, "group": "fish" }));
                    }
                }
            }
        }
        let extra = if voices.is_empty() {
            String::new()
        } else {
            format!(" · 내 보이스 {}개", voices.len())
        };
        return json!({
            "models": models,
            "voices": voices,
            "voiceGroup": "fish",
            "voiceItems": voice_items,
            "detectedFamily": "",
            "healthy": true,
            "resolvedEndpoint": resolved_endpoint,
            "statusMsg": format!("Fish Audio Cloud 모델 {}개{extra}", models.len()),
        });
    }

    let oa_auth = if api_key.is_empty() {
        "local"
    } else {
        api_key.as_str()
    };
    let u_models = format!("{v1_base}/models");
    let u_voices = format!("{v1_base}/audio/voices");
    let (m_res, v_res) = tokio::join!(
        fetch_bytes_with_timeout(http, &u_models, Some(oa_auth), false, timeout_ms),
        async {
            if provider == "openai_compat_local" {
                fetch_bytes_with_timeout(
                    http,
                    &u_voices,
                    Some(oa_auth),
                    false,
                    timeout_ms.min(3000),
                )
                .await
            } else {
                None
            }
        }
    );

    let healthy = m_res.is_some();
    let mut raw_ids = Vec::new();
    if let Some((buf, _)) = m_res {
        if let Ok(mj) = serde_json::from_slice::<Value>(&buf) {
            let arr = mj
                .get("data")
                .and_then(Value::as_array)
                .or_else(|| mj.get("models").and_then(Value::as_array))
                .or_else(|| mj.as_array())
                .cloned()
                .unwrap_or_default();
            for x in arr {
                let id = if let Some(s) = x.as_str() {
                    s.trim().to_string()
                } else {
                    val_str(x.get("id").or_else(|| x.get("name")))
                        .trim()
                        .to_string()
                };
                if !id.is_empty() {
                    raw_ids.push(id);
                }
            }
        }
    }

    let (models, voices): (Vec<Value>, Vec<String>) = if provider == "openai_compat_cloud" {
        let mut base_list = vec![
            json!({ "id": "gpt-4o-mini-tts", "label": "gpt-4o-mini-tts (톤 지시 지원)" }),
            json!({ "id": "tts-1", "label": "tts-1" }),
            json!({ "id": "tts-1-hd", "label": "tts-1-hd" }),
        ];
        for id in raw_ids {
            let low = id.to_ascii_lowercase();
            if [
                "tts", "speech", "audio", "kokoro", "fish", "s2-pro", "drama",
            ]
            .iter()
            .any(|kw| low.contains(kw))
            {
                base_list.push(json!({ "id": id, "label": id }));
            }
        }
        let v = vec![
            "alloy", "ash", "ballad", "coral", "echo", "fable", "nova", "onyx", "sage", "shimmer",
            "verse",
        ]
        .into_iter()
        .map(str::to_string)
        .collect();
        (dedupe_model_values(base_list), v)
    } else {
        let src: Vec<Value> = if raw_ids.is_empty() {
            vec![
                json!("tts-1"),
                json!("fish-speech-s2-pro"),
                json!("kokoro"),
                json!("qwen3-tts"),
            ]
        } else {
            raw_ids.into_iter().map(Value::String).collect()
        };
        let mut v = Vec::new();
        if let Some((buf, _)) = v_res {
            if let Ok(vj) = serde_json::from_slice::<Value>(&buf) {
                let varr = vj
                    .get("voices")
                    .and_then(Value::as_array)
                    .or_else(|| vj.as_array())
                    .cloned()
                    .unwrap_or_default();
                for x in varr {
                    let id = if let Some(s) = x.as_str() {
                        s.trim().to_string()
                    } else {
                        val_str(x.get("id").or_else(|| x.get("name")))
                            .trim()
                            .to_string()
                    };
                    if !id.is_empty() {
                        v.push(id);
                    }
                }
            }
        }
        (dedupe_model_values(src), v)
    };

    let resolved_voice_group = if provider == "openai_compat_cloud" {
        "openai"
    } else {
        "qwen"
    };
    let voice_items: Vec<Value> = voices
        .iter()
        .map(|id| json!({ "id": id, "label": id, "group": resolved_voice_group }))
        .collect();
    let status_msg = if healthy {
        let extra = if voices.is_empty() {
            String::new()
        } else {
            format!(" · 보이스 {}개", voices.len())
        };
        format!("서버에서 {}개 모델을 불러왔습니다.{extra}", models.len())
    } else if provider == "openai_compat_cloud" {
        format!(
            "기본 OpenAI TTS 모델 {}개 표시 (API 키를 입력하면 실시간 조회 가능)",
            models.len()
        )
    } else {
        "로컬 /v1/models 조회 실패 — 기본 모델 목록을 표시합니다.".to_string()
    };

    json!({
        "models": models,
        "voices": voices,
        "voiceGroup": resolved_voice_group,
        "voiceItems": voice_items,
        "detectedFamily": "",
        "healthy": healthy,
        "resolvedEndpoint": resolved_endpoint,
        "statusMsg": status_msg,
    })
}

async fn probe_local_tts_candidate(
    http: &Client,
    origin: &str,
    tag: &str,
    timeout_ms: u64,
) -> Option<Value> {
    if let Some((buf, _)) = fetch_bytes_with_timeout(
        http,
        &format!("{origin}/v1/tts/defaults"),
        None,
        false,
        timeout_ms,
    )
    .await
    {
        if let Ok(j) = serde_json::from_slice::<Value>(&buf) {
            if j.get("model_family").is_some() || j.get("chunk_length").is_some() {
                let family = val_str(j.get("model_family"));
                let (mid, mlabel) = map_fish_family_to_model(&family)
                    .unwrap_or_else(|| ("s2-pro".into(), "s2-pro".into()));
                return Some(json!({
                    "id": format!("fish_{tag}"),
                    "label": format!("Fish Speech ({mid}) · {tag}"),
                    "provider": "fish_local",
                    "apiUrl": format!("{origin}/v1/tts"),
                    "model": mid,
                    "models": dedupe_model_values(vec![
                        json!({ "id": mid, "label": mlabel }),
                        json!("s2-pro"),
                        json!("drama-3"),
                        json!("s1"),
                    ]),
                    "fishTagStyle": "brackets",
                }));
            }
        }
    }

    if let Some((buf, _)) = fetch_bytes_with_timeout(
        http,
        &format!("{origin}/v1/models"),
        None,
        false,
        timeout_ms,
    )
    .await
    {
        if let Ok(mj) = serde_json::from_slice::<Value>(&buf) {
            let arr = mj
                .get("data")
                .and_then(Value::as_array)
                .or_else(|| mj.get("models").and_then(Value::as_array))
                .cloned()
                .unwrap_or_default();
            let ids: Vec<String> = arr
                .iter()
                .filter_map(|x| {
                    let id = if let Some(s) = x.as_str() {
                        s.trim().to_string()
                    } else {
                        val_str(x.get("id").or_else(|| x.get("name")))
                            .trim()
                            .to_string()
                    };
                    (!id.is_empty()).then_some(id)
                })
                .collect();
            let first_model = ids.first().cloned().unwrap_or_else(|| "tts-1".to_string());
            let models_arr: Vec<Value> = if ids.is_empty() {
                vec![json!("tts-1")]
            } else {
                ids.iter().cloned().map(Value::String).collect()
            };
            return Some(json!({
                "id": format!("openai_{tag}"),
                "label": format!(
                    "OpenAI 호환 로컬 허브 ({}) · {tag}",
                    if ids.is_empty() { "대기중" } else { first_model.as_str() }
                ),
                "provider": "openai_compat_local",
                "apiUrl": format!("{origin}/v1/audio/speech"),
                "model": first_model,
                "models": dedupe_model_values(models_arr),
                "fishTagStyle": "none",
            }));
        }
    }

    None
}

pub async fn scan_local_tts_servers(http: &Client, timeout_ms: u64) -> Vec<Value> {
    let (a, b, c, d) = tokio::join!(
        probe_local_tts_candidate(http, "http://127.0.0.1:8081", "127.0.0.1:8081", timeout_ms),
        probe_local_tts_candidate(http, "http://127.0.0.1:8080", "127.0.0.1:8080", timeout_ms),
        probe_local_tts_candidate(http, "http://127.0.0.1:8881", "127.0.0.1:8881", timeout_ms),
        probe_local_tts_candidate(http, "http://127.0.0.1:8000", "127.0.0.1:8000", timeout_ms),
    );
    [a, b, c, d].into_iter().flatten().collect()
}

// ================= Persistent TTS Script Store =================

pub fn build_tts_script_key(bot_key: &str, role: &str, text: &str, html: &str) -> String {
    let cleaned = clean_text_for_tts(text, html);
    if cleaned.is_empty() {
        return String::new();
    }
    let b = build_tts_bot_key_str(bot_key);
    let r = {
        let lower = role.trim().to_ascii_lowercase();
        if lower.is_empty() {
            "char".to_string()
        } else {
            lower
        }
    };
    let payload = json!({ "b": b, "r": r, "t": cleaned }).to_string();
    let mut hasher = Sha256::new();
    hasher.update(payload.as_bytes());
    let hex_str = hex::encode(hasher.finalize());
    hex_str[..24.min(hex_str.len())].to_string()
}

pub fn normalize_tts_script_segment(
    raw: &Value,
    model_spec: Option<&SpeechModelSpec>,
    manual_override: bool,
) -> Option<Value> {
    let obj = raw.as_object()?;
    let text_clean: String = val_str(obj.get("text"))
        .chars()
        .filter(|&c| c != '\u{E000}' && c != '\u{E001}')
        .collect();
    let text = text_clean.trim().to_string();
    if !is_speakable_text(&text) {
        return None;
    }
    let kind = normalize_kind(&val_str(obj.get("kind")));
    let sp_raw = val_str(obj.get("speaker")).trim().to_string();
    let speaker = if kind == "narration" {
        if sp_raw.is_empty() {
            "Narrator".into()
        } else {
            sp_raw
        }
    } else if sp_raw.is_empty() {
        "Character".into()
    } else {
        sp_raw
    };
    let gender = if kind == "narration" {
        "neutral"
    } else {
        normalize_gender(&val_str(obj.get("gender")))
    };
    let tone_tags = sanitize_tone_tags_array(obj.get("toneTags"), obj.get("tone"), model_spec);
    let tone = tone_tags
        .first()
        .cloned()
        .unwrap_or_else(|| clamp_chars(val_str(obj.get("tone")).trim(), 40));
    let instruction = clamp_chars(val_str(obj.get("instruction")).trim(), 360);
    let spec_id = {
        let s = val_str(obj.get("modelSpecId")).trim().to_string();
        if !s.is_empty() {
            s
        } else {
            model_spec.map(|sp| sp.id).unwrap_or("").to_string()
        }
    };

    let mut out = json!({
        "kind": kind,
        "speaker": speaker,
        "gender": gender,
        "voiceId": clamp_chars(val_str(obj.get("voiceId")).trim(), 160),
        "tone": tone,
        "toneTags": tone_tags,
        "instruction": instruction,
        "text": text,
        "matchedCharacter": clamp_chars(val_str(obj.get("matchedCharacter")).trim(), 120),
        "modelSpecId": spec_id,
        "manualOverride": manual_override || obj.get("manualOverride").and_then(Value::as_bool).unwrap_or(false),
    });
    if let Some(sp) = obj.get("speed").and_then(|v| val_f64(Some(v))) {
        if let Some(m) = out.as_object_mut() {
            m.insert("speed".into(), json!(sp.clamp(0.5, 2.0)));
        }
    }
    Some(out)
}

pub fn normalize_saved_tts_script_record(
    raw: &Value,
    model_spec: Option<&SpeechModelSpec>,
) -> Option<Value> {
    let obj = raw.as_object()?;
    let script_key = clamp_chars(val_str(obj.get("scriptKey")).trim(), 64);
    if script_key.is_empty() {
        return None;
    }
    let manually_edited = obj
        .get("manuallyEdited")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let segments: Vec<Value> = obj
        .get("segments")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|s| normalize_tts_script_segment(s, model_spec, manually_edited))
                .collect()
        })
        .unwrap_or_default();
    if segments.is_empty() {
        return None;
    }
    let now = chrono_now_ms();
    let created_at = obj
        .get("createdAt")
        .and_then(|v| val_f64(Some(v)))
        .filter(|&n| n > 0.0)
        .map(|n| n.trunc() as u64)
        .unwrap_or(now);
    let updated_at = obj
        .get("updatedAt")
        .and_then(|v| val_f64(Some(v)))
        .filter(|&n| n > 0.0)
        .map(|n| n.trunc() as u64)
        .unwrap_or(now);
    let msg_index = obj
        .get("msgIndex")
        .and_then(|v| val_f64(Some(v)))
        .map(|n| Value::from(n.trunc() as i64))
        .unwrap_or(Value::Null);
    let role = {
        let r = val_str(obj.get("role")).trim().to_ascii_lowercase();
        if r.is_empty() {
            "char".into()
        } else {
            r
        }
    };
    let preview: String = val_str(obj.get("sourceTextPreview"))
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(140)
        .collect();
    let spec_id = {
        let s = val_str(obj.get("modelSpecId")).trim().to_string();
        if !s.is_empty() {
            clamp_chars(&s, 40)
        } else {
            model_spec.map(|sp| sp.id).unwrap_or("").to_string()
        }
    };
    let mode_used = {
        let s = val_str(obj.get("modeUsed")).trim().to_string();
        if !s.is_empty() {
            clamp_chars(&s, 32)
        } else if manually_edited {
            "manual".to_string()
        } else {
            "llm".to_string()
        }
    };

    Some(json!({
        "scriptKey": script_key,
        "botKey": build_tts_bot_key_str(&val_str(obj.get("botKey"))),
        "botName": clamp_chars(val_str(obj.get("botName")).trim(), 120),
        "chatKey": clamp_chars(val_str(obj.get("chatKey")).trim(), 200),
        "msgIndex": msg_index,
        "role": role,
        "charName": clamp_chars(val_str(obj.get("charName")).trim(), 120),
        "sourceTextPreview": preview,
        "modelSpecId": spec_id,
        "modeUsed": mode_used,
        "manuallyEdited": manually_edited,
        "createdAt": created_at,
        "updatedAt": updated_at,
        "segments": segments,
    }))
}

pub fn hydrate_saved_script_segments(
    record: &Value,
    tts_cfg: &Value,
    default_char_name: &str,
    bot_or_chat_key: &str,
) -> Vec<Value> {
    let Some(segs) = record.get("segments").and_then(Value::as_array) else {
        return Vec::new();
    };
    let cfg = normalize_tts_config(tts_cfg);
    let scope_key = if !bot_or_chat_key.is_empty() {
        bot_or_chat_key.to_string()
    } else {
        val_str(record.get("botKey").or_else(|| record.get("chatKey")))
    };
    let fallback_char = if !default_char_name.trim().is_empty() {
        default_char_name
    } else {
        record
            .get("charName")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .unwrap_or("Character")
    };
    let is_manual_record = record
        .get("manuallyEdited")
        .and_then(Value::as_bool)
        .unwrap_or(false);

    segs.iter()
        .map(|seg| {
            let mut input_seg = if is_manual_record {
                let mut obj = seg.as_object().cloned().unwrap_or_default();
                obj.insert("manualOverride".into(), Value::Bool(true));
                Value::Object(obj)
            } else {
                let tone = seg
                    .get("tone")
                    .and_then(Value::as_str)
                    .map(str::to_string)
                    .unwrap_or_else(|| {
                        seg.get("toneTags")
                            .and_then(Value::as_array)
                            .and_then(|a| a.first())
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string()
                    });
                let mut obj = json!({
                    "kind": seg.get("kind").cloned().unwrap_or_else(|| json!("narration")),
                    "speaker": seg.get("speaker").cloned().unwrap_or_else(|| json!("")),
                    "gender": seg.get("gender").cloned().unwrap_or_else(|| json!("neutral")),
                    "tone": tone,
                    "instruction": seg.get("instruction").cloned().unwrap_or_else(|| json!("")),
                    "text": seg.get("text").cloned().unwrap_or_else(|| json!("")),
                });
                if seg.get("manualOverride").and_then(Value::as_bool) == Some(true) {
                    if let Some(m) = obj.as_object_mut() {
                        m.insert("manualOverride".into(), Value::Bool(true));
                        if let Some(v) = seg.get("voiceId") {
                            m.insert("voiceId".into(), v.clone());
                        }
                    }
                }
                obj
            };
            if let Some(spd) = seg.get("speed").filter(|v| val_f64(Some(v)).is_some()) {
                if let Some(m) = input_seg.as_object_mut() {
                    m.insert("speed".into(), spd.clone());
                }
            }
            let resolved = resolve_segment_voice(&input_seg, &cfg, fallback_char, &scope_key);
            let seg_manual = is_manual_record
                || seg
                    .get("manualOverride")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
            json!({
                "kind": resolved.kind,
                "speaker": resolved.speaker,
                "gender": resolved.gender,
                "voiceId": resolved.voice_id,
                "tone": resolved.tone_tags.first().cloned().unwrap_or_default(),
                "toneTags": resolved.tone_tags,
                "instruction": resolved.instruction,
                "speed": resolved.speed,
                "text": seg.get("text").and_then(Value::as_str).unwrap_or(""),
                "matchedCharacter": resolved.matched_character,
                "modelSpecId": resolved.model_spec_id,
                "manualOverride": seg_manual,
            })
        })
        .collect()
}

pub struct TtsScriptStore {
    file_path: PathBuf,
    persist_disabled: bool,
    scripts: HashMap<String, Value>,
}

impl TtsScriptStore {
    pub fn load(root_dir: &Path, persist_disabled: bool) -> Self {
        let file_path = root_dir.join(TTS_SCRIPTS_FILE);
        let read_path = resolve_read_path(root_dir, TTS_SCRIPTS_FILE, LEGACY_TTS_SCRIPTS_FILE);
        let mut scripts = HashMap::new();
        if !persist_disabled && read_path.exists() {
            if let Ok(raw_str) = fs::read_to_string(&read_path) {
                if let Ok(raw_val) = serde_json::from_str::<Value>(&raw_str) {
                    let map_opt = raw_val
                        .get("scripts")
                        .and_then(Value::as_object)
                        .or_else(|| raw_val.as_object());
                    if let Some(entries) = map_opt {
                        for (k, v) in entries {
                            let mut obj = v.as_object().cloned().unwrap_or_default();
                            if !obj
                                .get("scriptKey")
                                .and_then(Value::as_str)
                                .is_some_and(|s| !s.is_empty())
                            {
                                obj.insert("scriptKey".into(), Value::String(k.clone()));
                            }
                            if let Some(norm) =
                                normalize_saved_tts_script_record(&Value::Object(obj), None)
                            {
                                if let Some(sk) = norm["scriptKey"].as_str() {
                                    scripts.insert(sk.to_string(), norm);
                                }
                            }
                        }
                    }
                }
            }
        }
        Self {
            file_path,
            persist_disabled,
            scripts,
        }
    }

    fn persist(&self) {
        if self.persist_disabled {
            return;
        }
        let payload = json!({
            "version": 1,
            "scripts": self.scripts,
        });
        if let Ok(text) = serde_json::to_string_pretty(&payload) {
            if let Err(e) = write_atomic_private(&self.file_path, text.as_bytes()) {
                tracing::warn!("[TTS Scripts] 저장 대본 파일 기록 실패: {e}");
            }
        }
    }

    fn evict_if_needed(&mut self) {
        while self.scripts.len() > MAX_SCRIPT_ENTRIES {
            let victim = self
                .scripts
                .iter()
                .filter(|(_, v)| {
                    !v.get("manuallyEdited")
                        .and_then(Value::as_bool)
                        .unwrap_or(false)
                })
                .min_by_key(|(_, v)| {
                    v.get("updatedAt")
                        .or_else(|| v.get("createdAt"))
                        .and_then(Value::as_u64)
                        .unwrap_or(0)
                })
                .map(|(k, _)| k.clone())
                .or_else(|| {
                    self.scripts
                        .iter()
                        .min_by_key(|(_, v)| {
                            v.get("updatedAt")
                                .or_else(|| v.get("createdAt"))
                                .and_then(Value::as_u64)
                                .unwrap_or(0)
                        })
                        .map(|(k, _)| k.clone())
                });
            let Some(vk) = victim else {
                break;
            };
            self.scripts.remove(&vk);
        }
    }

    pub fn get(&self, script_key: &str) -> Option<Value> {
        let k = script_key.trim();
        if k.is_empty() {
            return None;
        }
        self.scripts.get(k).cloned()
    }

    pub fn set(&mut self, script_key: &str, record: Value) -> Option<Value> {
        let mut obj = record.as_object().cloned().unwrap_or_default();
        let k = if !script_key.trim().is_empty() {
            script_key.trim().to_string()
        } else {
            val_str(obj.get("scriptKey")).trim().to_string()
        };
        let prev_created = self
            .scripts
            .get(&k)
            .and_then(|p| p.get("createdAt"))
            .and_then(Value::as_u64);
        let now = chrono_now_ms();
        obj.insert("scriptKey".into(), Value::String(k));
        if let Some(pc) = prev_created {
            obj.insert("createdAt".into(), json!(pc));
        } else if obj.get("createdAt").and_then(Value::as_u64).unwrap_or(0) == 0 {
            obj.insert("createdAt".into(), json!(now));
        }
        obj.insert("updatedAt".into(), json!(now));

        let norm = normalize_saved_tts_script_record(&Value::Object(obj), None)?;
        let sk = norm["scriptKey"].as_str()?.to_string();
        self.scripts.insert(sk, norm.clone());
        self.evict_if_needed();
        self.persist();
        Some(norm)
    }

    pub fn delete(&mut self, script_key: &str) -> bool {
        let k = script_key.trim();
        if k.is_empty() || self.scripts.remove(k).is_none() {
            return false;
        }
        self.persist();
        true
    }

    pub fn list(&self, bot_key: &str) -> Vec<Value> {
        let filter_bot = build_tts_bot_key_str(bot_key);
        let mut items: Vec<Value> = self
            .scripts
            .values()
            .filter(|rec| {
                filter_bot.is_empty()
                    || rec.get("botKey").and_then(Value::as_str) == Some(filter_bot.as_str())
            })
            .map(|rec| {
                json!({
                    "scriptKey": rec["scriptKey"],
                    "botKey": rec["botKey"],
                    "botName": rec["botName"],
                    "chatKey": rec["chatKey"],
                    "msgIndex": rec["msgIndex"],
                    "role": rec["role"],
                    "charName": rec["charName"],
                    "sourceTextPreview": rec["sourceTextPreview"],
                    "modelSpecId": rec["modelSpecId"],
                    "modeUsed": rec["modeUsed"],
                    "manuallyEdited": rec["manuallyEdited"],
                    "segmentCount": rec["segments"].as_array().map(Vec::len).unwrap_or(0),
                    "createdAt": rec["createdAt"],
                    "updatedAt": rec["updatedAt"],
                })
            })
            .collect();
        items.sort_by(|a, b| {
            let ta = a.get("updatedAt").and_then(Value::as_u64).unwrap_or(0);
            let tb = b.get("updatedAt").and_then(Value::as_u64).unwrap_or(0);
            tb.cmp(&ta)
        });
        items
    }

    pub fn clear(&mut self) {
        self.scripts.clear();
        self.persist();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn audio_mime_and_error_sniffing() {
        assert_eq!(
            detect_audio_mime_from_bytes(b"RIFF\x00\x00\x00\x00WAVE", "mp3"),
            "audio/wav"
        );
        assert_eq!(
            detect_audio_mime_from_bytes(b"OggS\x00\x02", "mp3"),
            "audio/ogg"
        );
        assert_eq!(
            detect_audio_mime_from_bytes(b"ID3\x03\x00", "wav"),
            "audio/mpeg"
        );
        assert!(is_likely_json_or_html_error(
            br#"{"error":"bad"}"#,
            "application/octet-stream"
        ));
        assert!(!is_likely_json_or_html_error(
            b"ID3\x03\x00\x01\x02",
            "audio/mpeg"
        ));
    }

    #[test]
    fn parse_fish_references_json_and_msgpack() {
        let json_refs =
            parse_fish_references_payload(br#"{"reference_ids":["v1","v2"]}"#, "application/json");
        assert_eq!(json_refs, vec!["v1", "v2"]);

        let mp_val = MsgpackValue::Map(vec![(
            MsgpackValue::String("reference_ids".into()),
            MsgpackValue::Array(vec![
                MsgpackValue::String("voice_a".into()),
                MsgpackValue::String("voice_b".into()),
            ]),
        )]);
        let mut mp_buf = Vec::new();
        rmpv::encode::write_value(&mut mp_buf, &mp_val).unwrap();
        let mp_refs = parse_fish_references_payload(&mp_buf, "application/msgpack");
        assert_eq!(mp_refs, vec!["voice_a", "voice_b"]);
    }

    #[test]
    fn script_store_persist_reload_and_eviction() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir =
            std::env::temp_dir().join(format!("rs_tts_store_{}_{}", std::process::id(), nanos));
        std::fs::create_dir_all(&dir).unwrap();

        {
            let mut store = TtsScriptStore::load(&dir, false);
            let rec = store
                .set(
                    "sk-1",
                    json!({
                        "botKey": "cha-1",
                        "charName": "Aria",
                        "manuallyEdited": true,
                        "segments": [{ "kind": "dialogue", "speaker": "Aria", "text": "Hello!" }]
                    }),
                )
                .expect("save script");
            assert_eq!(rec["manuallyEdited"], true);
            assert_eq!(store.list("cha-1").len(), 1);
        }

        let reloaded = TtsScriptStore::load(&dir, false);
        let got = reloaded.get("sk-1").expect("reloaded");
        assert_eq!(got["segments"][0]["text"], "Hello!");

        let _ = std::fs::remove_dir_all(&dir);
    }
}
