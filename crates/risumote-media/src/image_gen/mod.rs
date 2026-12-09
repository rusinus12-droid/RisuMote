// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! RisuAI-compatible `generateImage` providers (`novelai`, `comfyui`, `webui`, `openai`)
//! and zero-dependency single-file ZIP extraction (`flate2`).

mod config;
mod providers;
mod zip;

use reqwest::Client;
use serde_json::{json, Map, Value};

use providers::{call_comfyui, call_novelai, call_openai_image, call_webui};

pub use config::{
    default_image_gen_config, map_pc_db_config_to_image_gen, normalize_image_gen_config,
    resolve_dimensions, sanitize_image_gen_for_client, split_multi_char_prompt,
};
pub use zip::{
    build_single_file_zip, crc32, detect_image_mime_from_bytes, extract_first_image_from_zip,
};

pub(super) const DEFAULT_NOVELAI_URL: &str = "https://image.novelai.net/ai/generate-image";
pub(super) const DEFAULT_COMFYUI_URL: &str = "http://127.0.0.1:8188";
pub(super) const DEFAULT_WEBUI_URL: &str = "http://127.0.0.1:7860";
pub(super) const DEFAULT_OPENAI_IMAGE_URL: &str = "https://api.openai.com/v1/images/generations";
pub(super) const DEFAULT_NAI_MODEL: &str = "nai-diffusion-4-5-full";
pub(super) const DEFAULT_NAI_SAMPLER: &str = "k_euler_ancestral";
pub(super) const DEFAULT_ERR_PREVIEW_CHARS: usize = 300;

#[derive(Debug, Clone)]
pub struct GeneratedImage {
    pub bytes: Vec<u8>,
    pub mime: String,
    pub filename: String,
    pub data_uri: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ImageDimensions {
    pub width: u32,
    pub height: u32,
    pub landscape: bool,
    pub portrait: bool,
}

pub async fn generate_image_bytes(
    http: &Client,
    positive: &str,
    negative: &str,
    options: &Value,
    char_obj: Option<&Value>,
    effective_cfg: &Value,
) -> Result<GeneratedImage, String> {
    let cfg = normalize_image_gen_config(effective_cfg);
    let sd_data = char_obj.and_then(|c| c.get("sdData"));
    let char_pos = sd_data
        .and_then(|s| s.get("positive"))
        .and_then(Value::as_str)
        .unwrap_or("");
    let char_neg = sd_data
        .and_then(|s| s.get("negative"))
        .and_then(Value::as_str)
        .unwrap_or("");

    let pos_parts: Vec<&str> = [char_pos, positive]
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect();
    let combined_pos = pos_parts.join(", ").trim().to_string();

    let neg_base = cfg
        .get("negativeBase")
        .and_then(Value::as_str)
        .unwrap_or("");
    let neg_parts: Vec<&str> = [neg_base, char_neg, negative]
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect();
    let combined_neg = neg_parts.join(", ").trim().to_string();

    let dims = resolve_dimensions(&cfg, options);
    let provider = cfg
        .get("provider")
        .and_then(Value::as_str)
        .unwrap_or("novelai");

    match provider {
        "comfyui" => call_comfyui(http, &combined_pos, &combined_neg, &cfg).await,
        "webui" => call_webui(http, &combined_pos, &combined_neg, dims, &cfg).await,
        "openai" => call_openai_image(http, &combined_pos, dims, &cfg).await,
        _ => call_novelai(http, &combined_pos, &combined_neg, dims, &cfg).await,
    }
}

/// Serialize a `Map<String, Value>` fallback inlay record cleanly.
pub fn build_fallback_inlay_entry(data_uri: &str, mime: &str, name: &str, now_ms: u64) -> Value {
    let ext = mime
        .strip_prefix("image/")
        .unwrap_or("png")
        .to_ascii_lowercase();
    let mut map = Map::new();
    map.insert("data".into(), Value::String(data_uri.to_string()));
    map.insert("ext".into(), Value::String(ext));
    map.insert("type".into(), Value::String("image".into()));
    map.insert("name".into(), Value::String(name.to_string()));
    map.insert("created".into(), json!(now_ms));
    Value::Object(map)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn zip_roundtrip_stored_and_deflated_png() {
        let png_sig = [0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 1, 2, 3, 4];
        for compress in [false, true] {
            let zip = build_single_file_zip("out/sample.png", &png_sig, compress);
            let out = extract_first_image_from_zip(&zip).expect("extract zip");
            assert_eq!(out.bytes, png_sig);
            assert_eq!(out.mime, "image/png");
            assert_eq!(out.filename, "out/sample.png");
            assert!(out.data_uri.starts_with("data:image/png;base64,"));
        }
    }

    #[test]
    fn map_pc_db_to_image_gen_providers() {
        let nai = map_pc_db_config_to_image_gen(
            &json!({
                "sdProvider": "novelai",
                "NAIApiKey": "nai-secret-key-9999",
                "NAIImgModel": "nai-diffusion-4-5-full",
                "NAIImgConfig": { "width": 832, "height": 1216, "steps": 30, "variety_plus": true }
            }),
            &json!({}),
        );
        assert_eq!(nai["provider"], "novelai");
        assert_eq!(nai["width"], 832);
        assert_eq!(nai["varietyPlus"], true);

        let sanitized = sanitize_image_gen_for_client(&nai);
        assert!(sanitized.get("apiKey").is_none());
        assert_eq!(sanitized["hasKey"], true);
        assert_eq!(sanitized["keyPreview"], "nai-...9999");

        let comfy = map_pc_db_config_to_image_gen(
            &json!({
                "sdProvider": "comfy",
                "comfyUiUrl": "http://127.0.0.1:8188",
                "comfyConfig": { "timeout": 90, "posNodeID": "6", "workflow": "{\"6\":{\"inputs\":{\"text\":\"\"}}}" }
            }),
            &json!({}),
        );
        assert_eq!(comfy["provider"], "comfyui");
        assert_eq!(comfy["comfyTimeoutMs"], 90_000);
        assert_eq!(comfy["comfyPosNodeId"], "6");
    }

    #[test]
    fn resolve_dims_and_multi_char_prompt() {
        let cfg = normalize_image_gen_config(&json!({ "width": 832, "height": 1216 }));
        let d1 = resolve_dimensions(&cfg, &json!({ "orientation": "landscape" }));
        assert_eq!((d1.width, d1.height), (1216, 832));

        let d2 = resolve_dimensions(
            &cfg,
            &json!({ "width": 500, "height": 900, "orientation": "landscape" }),
        );
        assert_eq!((d2.width, d2.height), (896, 512));

        let (base, chars) = split_multi_char_prompt("forest bg | 1girl, red eyes | 1boy, cloak");
        assert_eq!(base, "forest bg");
        assert_eq!(chars, vec!["1girl, red eyes", "1boy, cloak"]);
    }
}
