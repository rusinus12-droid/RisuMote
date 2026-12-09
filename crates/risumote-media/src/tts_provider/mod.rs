// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! TTS HTTP synthesis drivers (Fish Speech / OpenAI-compat), LRU audio cache,
//! msgpack/JSON endpoint discovery, and persistent `.risumote-tts-scripts.json` store.

mod discovery;
mod script_store;
mod synth;

use std::collections::{HashMap, VecDeque};

pub use discovery::{list_tts_models, parse_fish_references_payload, scan_local_tts_servers};
pub use script_store::{
    build_tts_script_key, hydrate_saved_script_segments, normalize_saved_tts_script_record,
    normalize_tts_script_segment, TtsScriptStore,
};
pub use synth::TtsProvider;

pub const TTS_SCRIPTS_FILE: &str = ".risumote-tts-scripts.json";
pub const LEGACY_TTS_SCRIPTS_FILE: &str = ".risustand-tts-scripts.json";
pub(super) const MAX_CACHE_ENTRIES: usize = 120;
pub(super) const MAX_CACHE_BYTES: usize = 48 * 1024 * 1024;
pub(super) const MAX_SCRIPT_ENTRIES: usize = 500;
pub(super) const ERR_SNIFF_HEAD_BYTES: usize = 64;
pub(super) const ERR_PREVIEW_MAX_CHARS: usize = 300;
pub(super) const LOCAL_DUMMY_API_KEY: &str = "local";
pub(super) const DEFAULT_OPENAI_VOICE: &str = "alloy";
pub(super) const DEFAULT_TEST_PHRASE: &str = "안녕하세요. RisuMote 음성 테스트입니다.";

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
    let head_len = buf.len().min(ERR_SNIFF_HEAD_BYTES);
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
pub(super) struct TtsAudioCache {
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

#[cfg(test)]
mod tests {
    use super::*;
    use rmpv::Value as MsgpackValue;
    use serde_json::json;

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
