// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt

use std::sync::Mutex;
use std::time::Duration;

use reqwest::Client;
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};

use super::{
    detect_audio_mime_from_bytes, is_likely_json_or_html_error, CachedAudioEntry,
    SynthesizeOptions, SynthesizedAudio, TestTtsOptions, TtsAudioCache, DEFAULT_OPENAI_VOICE,
    DEFAULT_TEST_PHRASE, ERR_PREVIEW_MAX_CHARS,
};
use crate::tts_config::{
    clamp_chars, normalize_gender, normalize_kind, normalize_tts_config, tts_provider_meta, val_str,
};
use crate::tts_parser::{
    format_fish_tagged_text, is_speakable_text, resolve_segment_voice, THOUGHT_CLOSE_MARK,
    THOUGHT_OPEN_MARK,
};

const HTTP_CONNECT_TIMEOUT_SECS: u64 = 10;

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
            .connect_timeout(Duration::from_secs(HTTP_CONNECT_TIMEOUT_SECS))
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
            .filter(|&c| c != THOUGHT_OPEN_MARK && c != THOUGHT_CLOSE_MARK)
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
                obj.insert(
                    "voice".into(),
                    Value::String(DEFAULT_OPENAI_VOICE.to_string()),
                );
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
            let preview = clamp_chars(&err_txt, ERR_PREVIEW_MAX_CHARS);
            return Err(format!("TTS 서버 HTTP {status}: {preview}"));
        }

        let bytes = resp
            .bytes()
            .await
            .map_err(|e| format!("TTS 오디오 응답 읽기 실패: {e}"))?
            .to_vec();
        if bytes.is_empty() || is_likely_json_or_html_error(&bytes, &ct) {
            let preview_bytes = &bytes[..bytes.len().min(ERR_PREVIEW_MAX_CHARS)];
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
            DEFAULT_TEST_PHRASE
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
