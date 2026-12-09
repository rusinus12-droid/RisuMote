// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt

use std::sync::Arc;

use risumote_core::config::ModelProfile;
use risumote_core::constants::OLLAMA_DEFAULT_PORT;
use risumote_core::security::is_loopback_host_header;
use serde_json::Value;

const CJK_TOKEN_WEIGHT: f64 = 1.15;
const OTHER_TOKEN_DIVISOR: f64 = 3.8;
const CANCEL_ERROR_MSG: &str = "요청이 취소되었습니다.";
const NON_TRACKED_SOURCES: &[&str] = &["translate", "tts", "tts_parse"];
const PROVIDER_HOST_LABELS: &[(&str, &str)] = &[
    ("openrouter.ai", "OpenRouter"),
    ("api.openai.com", "OpenAI"),
    ("deepseek.com", "DeepSeek"),
    ("anthropic.com", "Anthropic"),
    ("generativelanguage.googleapis.com", "Gemini"),
    ("api.x.ai", "xAI"),
    ("api.groq.com", "Groq"),
    ("together.xyz", "Together"),
    ("mistral.ai", "Mistral"),
];

#[derive(Debug, Clone)]
pub struct GenerationStartInfo {
    pub source: String,
    pub provider: String,
    pub profile_name: String,
    pub provider_type: String,
    pub model: String,
}

pub trait GenerationTracker: Send + Sync {
    fn begin_generation(&self, info: GenerationStartInfo) -> u64;
    fn progress_generation(&self, id: u64, text: &str, model: Option<&str>, usage: Option<&Value>);
    fn end_generation(
        &self,
        id: u64,
        ok: bool,
        text: &str,
        model: Option<&str>,
        usage: Option<&Value>,
        error: &str,
    );
}

pub fn estimate_output_tokens(text: &str) -> u64 {
    if text.is_empty() {
        return 0;
    }
    let mut total_utf16 = 0usize;
    let mut cjk_count = 0usize;
    for cu in text.encode_utf16() {
        total_utf16 += 1;
        if (0x3000..=0x9FFF).contains(&cu)
            || (0xAC00..=0xD7AF).contains(&cu)
            || (0xF900..=0xFAFF).contains(&cu)
        {
            cjk_count += 1;
        }
    }
    let other_count = total_utf16.saturating_sub(cjk_count);
    (((cjk_count as f64) * CJK_TOKEN_WEIGHT) + ((other_count as f64) / OTHER_TOKEN_DIVISOR))
        .round()
        .max(1.0) as u64
}

pub fn extract_completion_tokens(usage: Option<&Value>) -> Option<u64> {
    let u = usage?.as_object()?;
    for key in ["completion_tokens", "output_tokens", "candidatesTokenCount"] {
        if let Some(v) = u.get(key) {
            let n = v
                .as_u64()
                .or_else(|| v.as_f64().map(|f| f.max(0.0).round() as u64))
                .unwrap_or(0);
            return Some(n);
        }
    }
    None
}

pub fn should_track_live_generation(source: &str) -> bool {
    !NON_TRACKED_SOURCES.contains(&source)
}

pub fn format_provider_label(profile: &ModelProfile) -> String {
    let pt = profile.provider_type.to_ascii_lowercase();
    if pt == "anthropic" {
        return "Anthropic".to_string();
    }
    if pt == "gemini" {
        return "Gemini".to_string();
    }
    let raw_url = profile.base_url.trim();
    if !raw_url.is_empty() {
        let with_scheme = if raw_url.contains("://") {
            raw_url.to_string()
        } else {
            format!("http://{raw_url}")
        };
        if let Ok(u) = url::Url::parse(&with_scheme) {
            if let Some(h_raw) = u.host_str() {
                let h = h_raw.to_ascii_lowercase();
                for &(needle, label) in PROVIDER_HOST_LABELS {
                    if h.contains(needle) {
                        return label.to_string();
                    }
                }
                if h.contains("ollama.com")
                    || u.port().map(|p| p.to_string()).as_deref() == Some(OLLAMA_DEFAULT_PORT)
                {
                    return "Ollama".to_string();
                }
                if is_loopback_host_header(Some(h_raw)) {
                    if !profile.name.is_empty() {
                        return profile.name.clone();
                    }
                    return h_raw.to_string();
                }
                return h_raw.to_string();
            }
        }
    }
    if !profile.name.is_empty() {
        profile.name.clone()
    } else {
        "OpenAI-Compat".to_string()
    }
}

pub(super) struct GenerationGuard {
    pub tracker: Arc<dyn GenerationTracker>,
    pub id: u64,
    pub finished: bool,
}

impl GenerationGuard {
    pub(super) fn progress(&self, text: &str, model: Option<&str>, usage: Option<&Value>) {
        if !self.finished {
            self.tracker
                .progress_generation(self.id, text, model, usage);
        }
    }

    pub(super) fn end(
        &mut self,
        ok: bool,
        text: &str,
        model: Option<&str>,
        usage: Option<&Value>,
        error: &str,
    ) {
        if self.finished {
            return;
        }
        self.finished = true;
        self.tracker
            .end_generation(self.id, ok, text, model, usage, error);
    }
}

impl Drop for GenerationGuard {
    fn drop(&mut self) {
        if !self.finished {
            self.finished = true;
            self.tracker
                .end_generation(self.id, false, "", None, None, CANCEL_ERROR_MSG);
        }
    }
}
