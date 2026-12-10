// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! Embedded mobile Web UI template and byte-exact constant interpolation.

use std::sync::OnceLock;

use percent_encoding::{utf8_percent_encode, AsciiSet, NON_ALPHANUMERIC};
use serde::Deserialize;
use serde_json::Value;

const INDEX_HTML_TEMPLATE: &str = include_str!("../../../web/index.html");
use risumote_core::bootstrap::BOOTSTRAP_CONSTANTS_JSON;

/// Matches ECMAScript `encodeURIComponent` unescaped set: `A-Za-z0-9 - _ . ! ~ * ' ( )`.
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

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct BootstrapConstants {
    rs_logo_svg: String,
    rs_mark_svg: String,
    ai_provider_presets: Value,
    embedding_provider_presets: Value,
    empty_input_continue_text: String,
    tts_voice_groups: Value,
    tts_builtin_voice_references: Value,
    tts_tone_tag_presets: Value,
    tts_speech_model_specs: Value,
    #[cfg_attr(not(test), allow(dead_code))]
    #[serde(rename = "expectedSha256Port8787V130")]
    expected_sha256_port_8787_v130: String,
}

fn constants() -> &'static BootstrapConstants {
    static CACHE: OnceLock<BootstrapConstants> = OnceLock::new();
    CACHE.get_or_init(|| {
        serde_json::from_str(BOOTSTRAP_CONSTANTS_JSON)
            .expect("valid embedded web/bootstrap-constants.json")
    })
}

pub fn render_web_app(port: u16, relay_version: &str) -> String {
    let c = constants();
    let logo_enc = utf8_percent_encode(&c.rs_logo_svg, ECMA_URI_COMPONENT_SET).to_string();
    let presets_json = serde_json::to_string(&c.ai_provider_presets)
        .expect("serialize aiProviderPresets")
        .replace("</", "<\\/");
    let embed_presets_json = serde_json::to_string(&c.embedding_provider_presets)
        .expect("serialize embeddingProviderPresets")
        .replace("</", "<\\/");
    let empty_cont = serde_json::to_string(&c.empty_input_continue_text)
        .expect("serialize emptyInputContinueText");
    let tts_groups = serde_json::to_string(&c.tts_voice_groups).expect("serialize ttsVoiceGroups");
    let tts_refs = serde_json::to_string(&c.tts_builtin_voice_references)
        .expect("serialize ttsBuiltinVoiceReferences");
    let tts_tags =
        serde_json::to_string(&c.tts_tone_tag_presets).expect("serialize ttsToneTagPresets");
    let tts_specs =
        serde_json::to_string(&c.tts_speech_model_specs).expect("serialize ttsSpeechModelSpecs");

    INDEX_HTML_TEMPLATE
        .replace("__RS_RELAY_VERSION__", relay_version)
        .replace("__RS_LOGO_SVG_ENC__", &logo_enc)
        .replace("__RS_MARK_SVG__", &c.rs_mark_svg)
        .replace("__RS_PORT__", &port.to_string())
        .replace("__RS_AI_PROVIDER_PRESETS__", &presets_json)
        .replace("__RS_EMBEDDING_PROVIDER_PRESETS__", &embed_presets_json)
        .replace("__RS_EMPTY_INPUT_CONTINUE_TEXT__", &empty_cont)
        .replace("__RS_TTS_VOICE_GROUPS__", &tts_groups)
        .replace("__RS_TTS_BUILTIN_VOICE_REFERENCES__", &tts_refs)
        .replace("__RS_TTS_TONE_TAG_PRESETS__", &tts_tags)
        .replace("__RS_TTS_SPEECH_MODEL_SPECS__", &tts_specs)
}

#[cfg(test)]
mod tests {
    use super::*;
    use sha2::{Digest, Sha256};

    #[test]
    fn render_web_app_matches_node_sha256_byte_for_byte() {
        let html = render_web_app(8787, "1.3.0");
        let digest = hex::encode(Sha256::digest(html.as_bytes()));
        assert_eq!(digest, constants().expected_sha256_port_8787_v130);
    }
}
