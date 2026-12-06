// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! RisuAI-compatible `generateImage` providers (`novelai`, `comfyui`, `webui`, `openai`)
//! and zero-dependency single-file ZIP extraction (`flate2`).

use std::io::{Read, Write};
use std::time::Duration;

use base64::Engine as _;
use flate2::read::DeflateDecoder;
use flate2::write::DeflateEncoder;
use flate2::Compression;
use percent_encoding::{utf8_percent_encode, NON_ALPHANUMERIC};
use rand::Rng;
use reqwest::Client;
use risumote_core::config::{mask_key, DEFAULT_NEGATIVE_BASE};
use serde_json::{json, Map, Value};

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

fn val_str(v: Option<&Value>) -> String {
    match v {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(s)) => s.clone(),
        Some(Value::Bool(b)) => b.to_string(),
        Some(Value::Number(n)) => n.to_string(),
        Some(other) => serde_json::to_string(other).unwrap_or_default(),
    }
}

fn val_f64(v: Option<&Value>) -> Option<f64> {
    match v? {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s.trim().parse::<f64>().ok(),
        _ => None,
    }
    .filter(|x| x.is_finite())
}

fn clamp_f64(v: Option<&Value>, fallback: f64, min: f64, max: f64) -> f64 {
    val_f64(v).unwrap_or(fallback).clamp(min, max)
}

fn clamp_i64(v: Option<&Value>, fallback: i64, min: i64, max: i64) -> i64 {
    let n = val_f64(v).map(|x| x.trunc() as i64).unwrap_or(fallback);
    n.clamp(min, max)
}

pub fn default_image_gen_config() -> Value {
    json!({
        "source": "pc_risu",
        "provider": "novelai",
        "apiUrl": "",
        "apiKey": "",
        "model": "nai-diffusion-4-5-full",
        "width": 1024,
        "height": 1024,
        "steps": 28,
        "scale": 5,
        "sampler": "k_euler_ancestral",
        "noiseSchedule": "karras",
        "negativeBase": DEFAULT_NEGATIVE_BASE,
        "varietyPlus": false,
        "sm": false,
        "smDyn": false,
        "cfgRescale": 0,
        "comfyWorkflowJson": "",
        "comfyPosNodeId": "",
        "comfyPosInputName": "text",
        "comfyNegNodeId": "",
        "comfyNegInputName": "text",
        "comfyTimeoutMs": 120_000,
        "openaiQuality": "standard",
    })
}

pub fn normalize_image_gen_config(raw: &Value) -> Value {
    let def = default_image_gen_config();
    let Some(obj) = raw.as_object() else {
        return def;
    };

    let prov_raw = val_str(obj.get("provider"))
        .to_ascii_lowercase()
        .trim()
        .to_string();
    let provider = match prov_raw.as_str() {
        "comfy" | "comfyui" => "comfyui",
        "dalle" | "openai" => "openai",
        "webui" => "webui",
        "novelai" => "novelai",
        _ => "novelai",
    };

    let source = if obj.get("source").and_then(Value::as_str) == Some("custom") {
        "custom"
    } else {
        "pc_risu"
    };

    let model = {
        let m = val_str(obj.get("model")).trim().to_string();
        if m.is_empty() {
            "nai-diffusion-4-5-full".to_string()
        } else {
            m
        }
    };
    let sampler = {
        let s = val_str(obj.get("sampler")).trim().to_string();
        if s.is_empty() {
            "k_euler_ancestral".to_string()
        } else {
            s
        }
    };
    let noise_schedule = {
        let s = val_str(obj.get("noiseSchedule")).trim().to_string();
        if s.is_empty() {
            "karras".to_string()
        } else {
            s
        }
    };
    let neg_base = obj
        .get("negativeBase")
        .filter(|v| !v.is_null())
        .map(|v| val_str(Some(v)))
        .unwrap_or_else(|| DEFAULT_NEGATIVE_BASE.to_string());

    let pos_in = {
        let s = val_str(obj.get("comfyPosInputName")).trim().to_string();
        if s.is_empty() {
            "text".to_string()
        } else {
            s
        }
    };
    let neg_in = {
        let s = val_str(obj.get("comfyNegInputName")).trim().to_string();
        if s.is_empty() {
            "text".to_string()
        } else {
            s
        }
    };
    let oa_quality = {
        let s = val_str(obj.get("openaiQuality")).trim().to_string();
        if s.is_empty() {
            "standard".to_string()
        } else {
            s
        }
    };

    json!({
        "source": source,
        "provider": provider,
        "apiUrl": val_str(obj.get("apiUrl")).trim(),
        "apiKey": val_str(obj.get("apiKey")).trim(),
        "model": model,
        "width": clamp_i64(obj.get("width"), 1024, 64, 4096),
        "height": clamp_i64(obj.get("height"), 1024, 64, 4096),
        "steps": clamp_i64(obj.get("steps"), 28, 1, 150),
        "scale": clamp_f64(obj.get("scale"), 5.0, 0.0, 50.0),
        "sampler": sampler,
        "noiseSchedule": noise_schedule,
        "negativeBase": neg_base,
        "varietyPlus": obj.get("varietyPlus").and_then(Value::as_bool).unwrap_or(false),
        "sm": obj.get("sm").and_then(Value::as_bool).unwrap_or(false),
        "smDyn": obj.get("smDyn").and_then(Value::as_bool).unwrap_or(false),
        "cfgRescale": clamp_f64(obj.get("cfgRescale"), 0.0, 0.0, 1.0),
        "comfyWorkflowJson": val_str(obj.get("comfyWorkflowJson")),
        "comfyPosNodeId": val_str(obj.get("comfyPosNodeId")).trim(),
        "comfyPosInputName": pos_in,
        "comfyNegNodeId": val_str(obj.get("comfyNegNodeId")).trim(),
        "comfyNegInputName": neg_in,
        "comfyTimeoutMs": clamp_i64(obj.get("comfyTimeoutMs"), 120_000, 5_000, 600_000),
        "openaiQuality": oa_quality,
    })
}

pub fn sanitize_image_gen_for_client(raw: &Value) -> Value {
    let mut cfg = normalize_image_gen_config(raw);
    if let Some(obj) = cfg.as_object_mut() {
        let key = obj
            .remove("apiKey")
            .and_then(|v| v.as_str().map(str::to_string))
            .unwrap_or_default();
        obj.insert("hasKey".into(), Value::Bool(!key.is_empty()));
        obj.insert("keyPreview".into(), Value::String(mask_key(&key)));
    }
    cfg
}

pub fn detect_image_mime_from_bytes(buf: &[u8], name_hint: &str) -> &'static str {
    if buf.len() >= 12 {
        if buf[0] == 0x89 && buf[1] == 0x50 && buf[2] == 0x4E && buf[3] == 0x47 {
            return "image/png";
        }
        if buf[0] == 0xFF && buf[1] == 0xD8 && buf[2] == 0xFF {
            return "image/jpeg";
        }
        if &buf[0..4] == b"RIFF" && &buf[8..12] == b"WEBP" {
            return "image/webp";
        }
        if &buf[0..4] == b"GIF8" {
            return "image/gif";
        }
    }
    let lower = name_hint.to_ascii_lowercase();
    if lower.ends_with(".jpg") || lower.ends_with(".jpeg") {
        return "image/jpeg";
    }
    if lower.ends_with(".webp") {
        return "image/webp";
    }
    if lower.ends_with(".gif") {
        return "image/gif";
    }
    "image/png"
}

pub fn crc32(buf: &[u8]) -> u32 {
    let mut crc: u32 = 0xffff_ffff;
    for &byte in buf {
        crc ^= byte as u32;
        for _ in 0..8 {
            crc = if (crc & 1) != 0 {
                0xedb8_8320 ^ (crc >> 1)
            } else {
                crc >> 1
            };
        }
    }
    crc ^ 0xffff_ffff
}

/// Create a minimal single-file ZIP archive (Stored or raw Deflate).
pub fn build_single_file_zip(filename: &str, data: &[u8], compress: bool) -> Vec<u8> {
    let fname = if filename.is_empty() {
        "image.png"
    } else {
        filename
    };
    let name_bytes = fname.as_bytes();
    let crc = crc32(data);

    let (method, body) = if compress {
        let mut enc = DeflateEncoder::new(Vec::new(), Compression::default());
        enc.write_all(data).expect("deflate write");
        (8u16, enc.finish().expect("deflate finish"))
    } else {
        (0u16, data.to_vec())
    };

    let mut lh = vec![0u8; 30];
    lh[0..4].copy_from_slice(&0x0403_4b50u32.to_le_bytes());
    lh[4..6].copy_from_slice(&20u16.to_le_bytes());
    lh[8..10].copy_from_slice(&method.to_le_bytes());
    lh[14..18].copy_from_slice(&crc.to_le_bytes());
    lh[18..22].copy_from_slice(&(body.len() as u32).to_le_bytes());
    lh[22..26].copy_from_slice(&(data.len() as u32).to_le_bytes());
    lh[26..28].copy_from_slice(&(name_bytes.len() as u16).to_le_bytes());

    let mut ch = vec![0u8; 46];
    ch[0..4].copy_from_slice(&0x0201_4b50u32.to_le_bytes());
    ch[4..6].copy_from_slice(&20u16.to_le_bytes());
    ch[6..8].copy_from_slice(&20u16.to_le_bytes());
    ch[10..12].copy_from_slice(&method.to_le_bytes());
    ch[16..20].copy_from_slice(&crc.to_le_bytes());
    ch[20..24].copy_from_slice(&(body.len() as u32).to_le_bytes());
    ch[24..28].copy_from_slice(&(data.len() as u32).to_le_bytes());
    ch[28..30].copy_from_slice(&(name_bytes.len() as u16).to_le_bytes());
    ch[42..46].copy_from_slice(&0u32.to_le_bytes());

    let cd_offset = (lh.len() + name_bytes.len() + body.len()) as u32;
    let cd_size = (ch.len() + name_bytes.len()) as u32;
    let mut eocd = vec![0u8; 22];
    eocd[0..4].copy_from_slice(&0x0605_4b50u32.to_le_bytes());
    eocd[8..10].copy_from_slice(&1u16.to_le_bytes());
    eocd[10..12].copy_from_slice(&1u16.to_le_bytes());
    eocd[12..16].copy_from_slice(&cd_size.to_le_bytes());
    eocd[16..20].copy_from_slice(&cd_offset.to_le_bytes());

    let mut out = Vec::with_capacity(lh.len() + name_bytes.len() * 2 + body.len() + ch.len() + 22);
    out.extend_from_slice(&lh);
    out.extend_from_slice(name_bytes);
    out.extend_from_slice(&body);
    out.extend_from_slice(&ch);
    out.extend_from_slice(name_bytes);
    out.extend_from_slice(&eocd);
    out
}

fn read_u16_le(buf: &[u8], off: usize) -> Option<u16> {
    let slice = buf.get(off..off + 2)?;
    Some(u16::from_le_bytes([slice[0], slice[1]]))
}

fn read_u32_le(buf: &[u8], off: usize) -> Option<u32> {
    let slice = buf.get(off..off + 4)?;
    Some(u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

fn is_image_filename(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.ends_with(".png")
        || lower.ends_with(".jpg")
        || lower.ends_with(".jpeg")
        || lower.ends_with(".webp")
        || lower.ends_with(".gif")
}

/// Extract the first image entry from a ZIP archive (supports Stored & Deflate methods).
pub fn extract_first_image_from_zip(buf: &[u8]) -> Result<GeneratedImage, String> {
    if buf.len() < 22 {
        return Err("NovelAI ZIP 응답이 너무 짧습니다.".to_string());
    }

    let decode_entry =
        |method: u16, comp_slice: &[u8], name_hint: &str| -> Result<GeneratedImage, String> {
            let raw_bytes = match method {
                0 => comp_slice.to_vec(),
                8 => {
                    const MAX_ZIP_IMAGE_BYTES: usize = 64 * 1024 * 1024;
                    let mut dec =
                        DeflateDecoder::new(comp_slice).take((MAX_ZIP_IMAGE_BYTES + 1) as u64);
                    let mut out = Vec::new();
                    dec.read_to_end(&mut out)
                        .map_err(|e| format!("ZIP 압축 해제 실패: {e}"))?;
                    if out.len() > MAX_ZIP_IMAGE_BYTES {
                        return Err("압축 해제된 이미지 크기가 64MB 제한을 초과했습니다.".into());
                    }
                    out
                }
                other => {
                    return Err(format!(
                        "지원하지 않는 ZIP 압축 방식입니다 (method={other})."
                    ));
                }
            };
            let mime = detect_image_mime_from_bytes(&raw_bytes, name_hint).to_string();
            let data_uri = format!(
                "data:{mime};base64,{}",
                base64::engine::general_purpose::STANDARD.encode(&raw_bytes)
            );
            Ok(GeneratedImage {
                bytes: raw_bytes,
                mime,
                filename: name_hint.to_string(),
                data_uri,
            })
        };

    // 1) Central Directory scan from EOCD
    let min_search = buf.len().saturating_sub(65_557);
    let mut eocd_offset = None;
    for i in (min_search..=buf.len() - 22).rev() {
        if read_u32_le(buf, i) == Some(0x0605_4b50) {
            eocd_offset = Some(i);
            break;
        }
    }

    if let Some(eocd_off) = eocd_offset {
        let total_entries = read_u16_le(buf, eocd_off + 10).unwrap_or(0) as usize;
        let cd_offset = read_u32_le(buf, eocd_off + 16).unwrap_or(0) as usize;
        let mut ptr = cd_offset;
        let mut fallback_entry: Option<(u16, usize, usize, String)> = None;

        for _ in 0..total_entries {
            if ptr + 46 > eocd_off || read_u32_le(buf, ptr) != Some(0x0201_4b50) {
                break;
            }
            let method = read_u16_le(buf, ptr + 10).unwrap_or(0);
            let comp_size = read_u32_le(buf, ptr + 20).unwrap_or(0) as usize;
            let name_len = read_u16_le(buf, ptr + 28).unwrap_or(0) as usize;
            let extra_len = read_u16_le(buf, ptr + 30).unwrap_or(0) as usize;
            let comment_len = read_u16_le(buf, ptr + 32).unwrap_or(0) as usize;
            let local_off = read_u32_le(buf, ptr + 42).unwrap_or(0) as usize;
            let name_end = ptr + 46 + name_len;
            if name_end > eocd_off {
                break;
            }
            let name = String::from_utf8_lossy(&buf[ptr + 46..name_end]).to_string();
            ptr = name_end + extra_len + comment_len;

            if name.ends_with('/') || local_off + 30 > buf.len() {
                continue;
            }
            if read_u32_le(buf, local_off) != Some(0x0403_4b50) {
                continue;
            }
            let lh_name_len = read_u16_le(buf, local_off + 26).unwrap_or(0) as usize;
            let lh_extra_len = read_u16_le(buf, local_off + 28).unwrap_or(0) as usize;
            let data_start = local_off + 30 + lh_name_len + lh_extra_len;
            if data_start + comp_size > buf.len() {
                continue;
            }

            if is_image_filename(&name) {
                return decode_entry(method, &buf[data_start..data_start + comp_size], &name);
            }
            if fallback_entry.is_none() && comp_size > 0 {
                fallback_entry = Some((method, data_start, comp_size, name));
            }
        }

        if let Some((method, data_start, comp_size, name)) = fallback_entry {
            return decode_entry(method, &buf[data_start..data_start + comp_size], &name);
        }
    }

    // 2) Fallback: sequential Local File Headers
    let mut pos = 0usize;
    while pos + 30 <= buf.len() {
        if read_u32_le(buf, pos) != Some(0x0403_4b50) {
            break;
        }
        let method = read_u16_le(buf, pos + 8).unwrap_or(0);
        let comp_size = read_u32_le(buf, pos + 18).unwrap_or(0) as usize;
        let name_len = read_u16_le(buf, pos + 26).unwrap_or(0) as usize;
        let extra_len = read_u16_le(buf, pos + 28).unwrap_or(0) as usize;
        let Some(name_slice) = buf.get(pos + 30..pos + 30 + name_len) else {
            break;
        };
        let name = String::from_utf8_lossy(name_slice).to_string();
        let data_start = pos + 30 + name_len + extra_len;
        if !name.ends_with('/') && comp_size > 0 && data_start + comp_size <= buf.len() {
            return decode_entry(method, &buf[data_start..data_start + comp_size], &name);
        }
        if comp_size == 0 {
            break;
        }
        pos = data_start + comp_size;
    }

    Err("ZIP 응답에서 이미지 파일을 찾지 못했습니다.".to_string())
}

pub fn map_pc_db_config_to_image_gen(db_cfg: &Value, custom_cfg: &Value) -> Value {
    let base = normalize_image_gen_config(custom_cfg);
    let Some(db_obj) = db_cfg.as_object() else {
        return base;
    };
    let raw_prov = val_str(db_obj.get("sdProvider"))
        .trim()
        .to_ascii_lowercase();
    if raw_prov.is_empty() {
        return base;
    }

    let mut next = base.as_object().cloned().unwrap_or_default();
    let nai = db_obj.get("NAIImgConfig").and_then(Value::as_object);
    let comfy = db_obj.get("comfyConfig").and_then(Value::as_object);
    let sd = db_obj.get("sdConfig").and_then(Value::as_object);

    match raw_prov.as_str() {
        "novelai" => {
            next.insert("source".into(), json!("pc_risu"));
            next.insert("provider".into(), json!("novelai"));
            let url = val_str(db_obj.get("NAIImgUrl"));
            next.insert(
                "apiUrl".into(),
                json!(if url.is_empty() {
                    "https://image.novelai.net/ai/generate-image"
                } else {
                    url.as_str()
                }),
            );
            let key = val_str(db_obj.get("NAIApiKey"));
            if !key.is_empty() {
                next.insert("apiKey".into(), json!(key));
            }
            let model = val_str(db_obj.get("NAIImgModel"));
            next.insert(
                "model".into(),
                json!(if model.is_empty() {
                    "nai-diffusion-4-5-full"
                } else {
                    model.as_str()
                }),
            );
            if let Some(n) = nai {
                if let Some(v) = n.get("width").filter(|v| !v.is_null()) {
                    next.insert("width".into(), v.clone());
                }
                if let Some(v) = n.get("height").filter(|v| !v.is_null()) {
                    next.insert("height".into(), v.clone());
                }
                if let Some(v) = n.get("steps").filter(|v| !v.is_null()) {
                    next.insert("steps".into(), v.clone());
                }
                if let Some(v) = n.get("scale").filter(|v| !v.is_null()) {
                    next.insert("scale".into(), v.clone());
                }
                let sampler = val_str(n.get("sampler"));
                if !sampler.is_empty() {
                    next.insert("sampler".into(), json!(sampler));
                }
                let ns = val_str(n.get("noise_schedule"));
                if !ns.is_empty() {
                    next.insert("noiseSchedule".into(), json!(ns));
                }
                next.insert(
                    "varietyPlus".into(),
                    json!(n
                        .get("variety_plus")
                        .and_then(Value::as_bool)
                        .unwrap_or(false)),
                );
                next.insert(
                    "sm".into(),
                    json!(n.get("sm").and_then(Value::as_bool).unwrap_or(false)),
                );
                next.insert(
                    "smDyn".into(),
                    json!(n.get("sm_dyn").and_then(Value::as_bool).unwrap_or(false)),
                );
                if let Some(v) = n.get("cfg_rescale").filter(|v| !v.is_null()) {
                    next.insert("cfgRescale".into(), v.clone());
                }
            }
        }
        "comfy" | "comfyui" => {
            next.insert("source".into(), json!("pc_risu"));
            next.insert("provider".into(), json!("comfyui"));
            let url = val_str(db_obj.get("comfyUiUrl"));
            next.insert(
                "apiUrl".into(),
                json!(if url.is_empty() {
                    "http://127.0.0.1:8188"
                } else {
                    url.as_str()
                }),
            );
            if let Some(c) = comfy {
                let wf = val_str(c.get("workflow"));
                if !wf.is_empty() {
                    next.insert("comfyWorkflowJson".into(), json!(wf));
                }
                next.insert("comfyPosNodeId".into(), json!(val_str(c.get("posNodeID"))));
                let pin = val_str(c.get("posInputName"));
                next.insert(
                    "comfyPosInputName".into(),
                    json!(if pin.is_empty() { "text" } else { pin.as_str() }),
                );
                next.insert("comfyNegNodeId".into(), json!(val_str(c.get("negNodeID"))));
                let nin = val_str(c.get("negInputName"));
                next.insert(
                    "comfyNegInputName".into(),
                    json!(if nin.is_empty() { "text" } else { nin.as_str() }),
                );
                if let Some(t) = val_f64(c.get("timeout")) {
                    let ms = if t > 0.0 && t < 1000.0 { t * 1000.0 } else { t };
                    if ms > 0.0 {
                        next.insert("comfyTimeoutMs".into(), json!(ms));
                    }
                }
            }
        }
        "webui" => {
            next.insert("source".into(), json!("pc_risu"));
            next.insert("provider".into(), json!("webui"));
            let url = val_str(db_obj.get("webUiUrl"));
            next.insert(
                "apiUrl".into(),
                json!(if url.is_empty() {
                    "http://127.0.0.1:7860"
                } else {
                    url.as_str()
                }),
            );
            if let Some(s) = sd {
                if let Some(v) = s.get("width").filter(|v| !v.is_null()) {
                    next.insert("width".into(), v.clone());
                }
                if let Some(v) = s.get("height").filter(|v| !v.is_null()) {
                    next.insert("height".into(), v.clone());
                }
                let sn = val_str(s.get("sampler_name"));
                if !sn.is_empty() {
                    next.insert("sampler".into(), json!(sn));
                }
            }
            if let Some(v) = db_obj.get("sdSteps").filter(|v| !v.is_null()) {
                next.insert("steps".into(), v.clone());
            }
            if let Some(v) = db_obj.get("sdCFG").filter(|v| !v.is_null()) {
                next.insert("scale".into(), v.clone());
            }
        }
        "dalle" | "openai" => {
            next.insert("source".into(), json!("pc_risu"));
            next.insert("provider".into(), json!("openai"));
            next.insert(
                "apiUrl".into(),
                json!("https://api.openai.com/v1/images/generations"),
            );
            let key = val_str(db_obj.get("openAIKey"));
            if !key.is_empty() {
                next.insert("apiKey".into(), json!(key));
            }
            next.insert("model".into(), json!("dall-e-3"));
            let q = val_str(db_obj.get("dallEQuality"));
            next.insert(
                "openaiQuality".into(),
                json!(if q.is_empty() { "standard" } else { q.as_str() }),
            );
        }
        _ => return base,
    }

    normalize_image_gen_config(&Value::Object(next))
}

pub fn resolve_dimensions(cfg: &Value, options: &Value) -> ImageDimensions {
    let opt_w = options
        .get("width")
        .and_then(|v| val_f64(Some(v)))
        .unwrap_or(0.0);
    let opt_h = options
        .get("height")
        .and_then(|v| val_f64(Some(v)))
        .unwrap_or(0.0);
    let mut w = if opt_w > 0.0 {
        opt_w
    } else {
        val_f64(cfg.get("width")).unwrap_or(1024.0)
    };
    let mut h = if opt_h > 0.0 {
        opt_h
    } else {
        val_f64(cfg.get("height")).unwrap_or(1024.0)
    };
    let ori = val_str(options.get("orientation")).to_ascii_lowercase();
    if ori == "landscape" {
        if opt_w <= 0.0 && opt_h <= 0.0 {
            w = 1216.0;
            h = 832.0;
        } else if w < h {
            std::mem::swap(&mut w, &mut h);
        }
    } else if ori == "portrait" {
        if opt_w <= 0.0 && opt_h <= 0.0 {
            w = 832.0;
            h = 1216.0;
        } else if w > h {
            std::mem::swap(&mut w, &mut h);
        }
    }
    let round64 = |n: f64| -> u32 {
        let r = (n / 64.0).round() * 64.0;
        (r.max(64.0)) as u32
    };
    ImageDimensions {
        width: round64(w),
        height: round64(h),
        landscape: ori == "landscape",
        portrait: ori == "portrait",
    }
}

pub fn split_multi_char_prompt(text: &str) -> (String, Vec<String>) {
    let parts: Vec<String> = text.split(" | ").map(|s| s.trim().to_string()).collect();
    let base = parts.first().cloned().unwrap_or_default();
    let chars = parts
        .into_iter()
        .skip(1)
        .filter(|s| !s.is_empty())
        .collect();
    (base, chars)
}

async fn call_novelai(
    http: &Client,
    positive: &str,
    negative: &str,
    dims: ImageDimensions,
    cfg: &Value,
) -> Result<GeneratedImage, String> {
    let api_key = val_str(cfg.get("apiKey"));
    if api_key.is_empty() {
        return Err("NovelAI API 키가 설정되지 않았습니다. PC RisuAI [기타 봇 - 이미지 생성] 또는 RisuMote [모델/번역]에서 키를 입력해 주세요.".to_string());
    }
    let endpoint = {
        let u = val_str(cfg.get("apiUrl"));
        if u.is_empty() {
            "https://image.novelai.net/ai/generate-image".to_string()
        } else {
            u
        }
    };
    let model = {
        let m = val_str(cfg.get("model"));
        if m.is_empty() {
            "nai-diffusion-4-5-full".to_string()
        } else {
            m
        }
    };
    let lower_model = model.to_ascii_lowercase();
    let is_v4 = lower_model.starts_with("nai-diffusion-4");
    let seed: u32 = rand::thread_rng().gen_range(0..i32::MAX as u32);
    let scale = val_f64(cfg.get("scale")).unwrap_or(5.0);
    let steps = cfg.get("steps").and_then(Value::as_u64).unwrap_or(28);
    let sampler = {
        let s = val_str(cfg.get("sampler"));
        if s.is_empty() {
            "k_euler_ancestral".to_string()
        } else {
            s
        }
    };
    let noise_schedule = val_str(cfg.get("noiseSchedule"));
    let cfg_rescale = val_f64(cfg.get("cfgRescale")).unwrap_or(0.0);
    let variety_plus = cfg
        .get("varietyPlus")
        .and_then(Value::as_bool)
        .unwrap_or(false);

    let parameters = if is_v4 {
        let (pos_base, pos_chars) = split_multi_char_prompt(positive);
        let (neg_base, neg_chars) = split_multi_char_prompt(negative);
        let pos_char_captions: Vec<Value> = pos_chars
            .iter()
            .map(|p| json!({ "char_caption": p, "centers": [{ "x": 0.5, "y": 0.5 }] }))
            .collect();
        let neg_char_captions: Vec<Value> = (0..pos_chars.len())
            .map(|i| {
                json!({
                    "char_caption": neg_chars.get(i).map(String::as_str).unwrap_or(""),
                    "centers": [{ "x": 0.5, "y": 0.5 }]
                })
            })
            .collect();
        let character_prompts: Vec<Value> = pos_chars
            .iter()
            .enumerate()
            .map(|(i, p)| {
                json!({
                    "prompt": p,
                    "uc": neg_chars.get(i).map(String::as_str).unwrap_or(""),
                    "center": { "x": 0.5, "y": 0.5 },
                    "enabled": true,
                })
            })
            .collect();
        let is_v45 = lower_model.contains("4-5") || lower_model.contains("4.5");
        let skip_sigma = if variety_plus {
            json!(if is_v45 { 58 } else { 19 })
        } else {
            Value::Null
        };
        json!({
            "params_version": 3,
            "width": dims.width,
            "height": dims.height,
            "scale": scale,
            "sampler": sampler,
            "steps": steps,
            "n_samples": 1,
            "ucPreset": 0,
            "qualityToggle": false,
            "autoSmea": false,
            "dynamic_thresholding": false,
            "controlnet_strength": 1,
            "legacy": false,
            "add_original_image": true,
            "cfg_rescale": cfg_rescale,
            "noise_schedule": if noise_schedule.is_empty() { "karras" } else { noise_schedule.as_str() },
            "legacy_v3_extend": false,
            "skip_cfg_above_sigma": skip_sigma,
            "use_coords": false,
            "seed": seed,
            "characterPrompts": character_prompts,
            "v4_prompt": {
                "caption": { "base_caption": pos_base, "char_captions": pos_char_captions },
                "use_coords": false,
                "use_order": true,
            },
            "v4_negative_prompt": {
                "caption": { "base_caption": neg_base, "char_captions": neg_char_captions },
                "legacy_uc": false,
            },
            "negative_prompt": neg_base,
        })
    } else {
        json!({
            "width": dims.width,
            "height": dims.height,
            "scale": scale,
            "sampler": sampler,
            "steps": steps,
            "n_samples": 1,
            "ucPreset": 0,
            "qualityToggle": false,
            "sm": cfg.get("sm").and_then(Value::as_bool).unwrap_or(false),
            "sm_dyn": cfg.get("smDyn").and_then(Value::as_bool).unwrap_or(false),
            "dynamic_thresholding": false,
            "controlnet_strength": 1,
            "legacy": false,
            "add_original_image": false,
            "cfg_rescale": cfg_rescale,
            "noise_schedule": if noise_schedule.is_empty() { "native" } else { noise_schedule.as_str() },
            "seed": seed,
            "negative_prompt": negative,
        })
    };

    let resp = http
        .post(&endpoint)
        .header("Authorization", format!("Bearer {api_key}"))
        .json(&json!({
            "input": positive,
            "model": model,
            "action": "generate",
            "parameters": parameters,
        }))
        .send()
        .await
        .map_err(|e| format!("NovelAI 요청 실패: {e}"))?;

    if !resp.status().is_success() {
        let status = resp.status().as_u16();
        let err_txt = resp.text().await.unwrap_or_default();
        let preview: String = err_txt.chars().take(300).collect();
        return Err(format!("NovelAI HTTP {status}: {preview}"));
    }

    let bytes = resp
        .bytes()
        .await
        .map_err(|e| format!("NovelAI 응답 읽기 실패: {e}"))?;
    extract_first_image_from_zip(&bytes)
}

fn json_escape_inner(s: &str) -> String {
    let serialized = serde_json::to_string(s).unwrap_or_else(|_| "\"\"".to_string());
    if serialized.len() >= 2 {
        serialized[1..serialized.len() - 1].to_string()
    } else {
        String::new()
    }
}

async fn call_comfyui(
    http: &Client,
    positive: &str,
    negative: &str,
    cfg: &Value,
) -> Result<GeneratedImage, String> {
    let base_raw = val_str(cfg.get("apiUrl"));
    let base = if base_raw.is_empty() {
        "http://127.0.0.1:8188"
    } else {
        base_raw.trim_end_matches('/')
    };
    let wf_raw = val_str(cfg.get("comfyWorkflowJson"));
    if wf_raw.trim().is_empty() {
        return Err("ComfyUI 워크플로우 JSON이 비어 있습니다. PC RisuAI 또는 RisuMote [모델/번역]에서 ComfyUI API Workflow JSON을 설정해 주세요.".to_string());
    }

    let workflow_str = if wf_raw.contains("{{risu_prompt}}") || wf_raw.contains("{{risu_neg}}") {
        wf_raw
            .replace("{{risu_prompt}}", &json_escape_inner(positive))
            .replace("{{risu_neg}}", &json_escape_inner(negative))
    } else {
        wf_raw
    };

    let mut workflow: Value = serde_json::from_str(&workflow_str)
        .map_err(|e| format!("ComfyUI 워크플로우 JSON 파싱 실패: {e}"))?;

    let pos_node_id = val_str(cfg.get("comfyPosNodeId"));
    let pos_in_name = {
        let s = val_str(cfg.get("comfyPosInputName"));
        if s.is_empty() {
            "text".to_string()
        } else {
            s
        }
    };
    let neg_node_id = val_str(cfg.get("comfyNegNodeId"));
    let neg_in_name = {
        let s = val_str(cfg.get("comfyNegInputName"));
        if s.is_empty() {
            "text".to_string()
        } else {
            s
        }
    };

    if let Some(wf_obj) = workflow.as_object_mut() {
        if !pos_node_id.is_empty() {
            if let Some(inputs) = wf_obj
                .get_mut(&pos_node_id)
                .and_then(|n| n.get_mut("inputs"))
                .and_then(Value::as_object_mut)
            {
                inputs.insert(pos_in_name, Value::String(positive.to_string()));
            }
        }
        if !neg_node_id.is_empty() {
            if let Some(inputs) = wf_obj
                .get_mut(&neg_node_id)
                .and_then(|n| n.get_mut("inputs"))
                .and_then(Value::as_object_mut)
            {
                inputs.insert(neg_in_name, Value::String(negative.to_string()));
            }
        }
        let mut rng = rand::thread_rng();
        for node in wf_obj.values_mut() {
            if let Some(inputs) = node.get_mut("inputs").and_then(Value::as_object_mut) {
                if inputs.get("seed").is_some_and(Value::is_number) {
                    inputs.insert("seed".into(), json!(rng.gen_range(0..i32::MAX as u32)));
                } else if inputs.get("noise_seed").is_some_and(Value::is_number) {
                    inputs.insert(
                        "noise_seed".into(),
                        json!(rng.gen_range(0..i32::MAX as u32)),
                    );
                }
            }
        }
    }

    let q_resp = http
        .post(format!("{base}/prompt"))
        .json(&json!({ "prompt": workflow }))
        .send()
        .await
        .map_err(|e| format!("ComfyUI /prompt 요청 실패: {e}"))?;
    if !q_resp.status().is_success() {
        let status = q_resp.status().as_u16();
        let err_txt = q_resp.text().await.unwrap_or_default();
        let preview: String = err_txt.chars().take(300).collect();
        return Err(format!("ComfyUI /prompt HTTP {status}: {preview}"));
    }
    let q_data: Value = q_resp
        .json()
        .await
        .map_err(|e| format!("ComfyUI 응답 파싱 실패: {e}"))?;
    let prompt_id = q_data
        .get("prompt_id")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "ComfyUI가 prompt_id를 반환하지 않았습니다.".to_string())?
        .to_string();

    let timeout_ms = cfg
        .get("comfyTimeoutMs")
        .and_then(Value::as_u64)
        .unwrap_or(120_000)
        .max(5_000);
    let deadline = tokio::time::Instant::now() + Duration::from_millis(timeout_ms);
    let encoded_pid = utf8_percent_encode(&prompt_id, NON_ALPHANUMERIC).to_string();
    let mut image_meta: Option<Value> = None;

    while tokio::time::Instant::now() < deadline {
        let mut h_json: Option<Value> = None;
        if let Ok(h_resp) = http
            .get(format!("{base}/history/{encoded_pid}"))
            .send()
            .await
        {
            if h_resp.status().is_success() {
                h_json = h_resp.json::<Value>().await.ok();
            } else if let Ok(all_resp) = http.get(format!("{base}/history")).send().await {
                if all_resp.status().is_success() {
                    h_json = all_resp.json::<Value>().await.ok();
                }
            }
        }

        if let Some(ref hj) = h_json {
            let entry = hj.get(&prompt_id).or_else(|| {
                if hj.get("outputs").is_some() {
                    Some(hj)
                } else {
                    None
                }
            });
            if let Some(outputs) = entry
                .and_then(|e| e.get("outputs"))
                .and_then(Value::as_object)
            {
                for node_out in outputs.values() {
                    if let Some(first_img) = node_out
                        .get("images")
                        .and_then(Value::as_array)
                        .and_then(|a| a.first())
                    {
                        image_meta = Some(first_img.clone());
                        break;
                    }
                }
            }
        }
        if image_meta.is_some() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(350)).await;
    }

    let meta =
        image_meta.ok_or_else(|| "ComfyUI 이미지 생성 대기 시간을 초과했습니다.".to_string())?;
    let filename = meta
        .get("filename")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "ComfyUI 이미지 생성 대기 시간을 초과했습니다.".to_string())?;
    let subfolder = meta.get("subfolder").and_then(Value::as_str).unwrap_or("");
    let img_type = meta.get("type").and_then(Value::as_str).unwrap_or("output");

    let mut view_url =
        url::Url::parse(&format!("{base}/view")).map_err(|e| format!("ComfyUI URL 오류: {e}"))?;
    view_url
        .query_pairs_mut()
        .append_pair("filename", filename)
        .append_pair("subfolder", subfolder)
        .append_pair("type", img_type);

    let v_resp = http
        .get(view_url)
        .send()
        .await
        .map_err(|e| format!("ComfyUI /view 요청 실패: {e}"))?;
    if !v_resp.status().is_success() {
        return Err(format!("ComfyUI /view HTTP {}", v_resp.status().as_u16()));
    }
    let bytes = v_resp
        .bytes()
        .await
        .map_err(|e| format!("ComfyUI 이미지 읽기 실패: {e}"))?
        .to_vec();
    let mime = detect_image_mime_from_bytes(&bytes, filename).to_string();
    let data_uri = format!(
        "data:{mime};base64,{}",
        base64::engine::general_purpose::STANDARD.encode(&bytes)
    );
    Ok(GeneratedImage {
        bytes,
        mime,
        filename: filename.to_string(),
        data_uri,
    })
}

async fn call_webui(
    http: &Client,
    positive: &str,
    negative: &str,
    dims: ImageDimensions,
    cfg: &Value,
) -> Result<GeneratedImage, String> {
    let base_raw = val_str(cfg.get("apiUrl"));
    let base = if base_raw.is_empty() {
        "http://127.0.0.1:7860"
    } else {
        base_raw.trim_end_matches('/')
    };
    let steps = cfg.get("steps").and_then(Value::as_u64).unwrap_or(25);
    let scale = val_f64(cfg.get("scale")).unwrap_or(7.0);
    let sampler = {
        let s = val_str(cfg.get("sampler"));
        if s.is_empty() {
            "Euler a".to_string()
        } else {
            s
        }
    };

    let resp = http
        .post(format!("{base}/sdapi/v1/txt2img"))
        .json(&json!({
            "prompt": positive,
            "negative_prompt": negative,
            "width": dims.width,
            "height": dims.height,
            "steps": steps,
            "cfg_scale": scale,
            "sampler_name": sampler,
            "seed": -1,
        }))
        .send()
        .await
        .map_err(|e| format!("SD WebUI 요청 실패: {e}"))?;
    if !resp.status().is_success() {
        let status = resp.status().as_u16();
        let err_txt = resp.text().await.unwrap_or_default();
        let preview: String = err_txt.chars().take(300).collect();
        return Err(format!("SD WebUI HTTP {status}: {preview}"));
    }
    let data: Value = resp
        .json()
        .await
        .map_err(|e| format!("SD WebUI 응답 파싱 실패: {e}"))?;
    let b64_raw = data
        .get("images")
        .and_then(Value::as_array)
        .and_then(|a| a.first())
        .and_then(Value::as_str)
        .unwrap_or("");
    if b64_raw.is_empty() {
        return Err("SD WebUI가 이미지를 반환하지 않았습니다.".to_string());
    }
    let clean_b64 = match b64_raw.strip_prefix("data:image/") {
        Some(rest) => rest.split_once(";base64,").map(|x| x.1).unwrap_or(b64_raw),
        None => b64_raw,
    };
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(clean_b64.trim())
        .map_err(|e| format!("SD WebUI base64 디코딩 실패: {e}"))?;
    let mime = detect_image_mime_from_bytes(&bytes, "webui.png").to_string();
    let data_uri = format!(
        "data:{mime};base64,{}",
        base64::engine::general_purpose::STANDARD.encode(&bytes)
    );
    Ok(GeneratedImage {
        bytes,
        mime,
        filename: "webui.png".to_string(),
        data_uri,
    })
}

async fn call_openai_image(
    http: &Client,
    positive: &str,
    dims: ImageDimensions,
    cfg: &Value,
) -> Result<GeneratedImage, String> {
    let api_key = val_str(cfg.get("apiKey"));
    if api_key.is_empty() {
        return Err("OpenAI 이미지 생성 API 키가 비어 있습니다.".to_string());
    }
    let endpoint = {
        let u = val_str(cfg.get("apiUrl"));
        if u.is_empty() {
            "https://api.openai.com/v1/images/generations".to_string()
        } else {
            u
        }
    };
    let size = if dims.landscape {
        "1792x1024"
    } else if dims.portrait {
        "1024x1792"
    } else {
        "1024x1024"
    };
    let model = {
        let m = val_str(cfg.get("model"));
        if m.is_empty() {
            "dall-e-3".to_string()
        } else {
            m
        }
    };
    let quality = {
        let q = val_str(cfg.get("openaiQuality"));
        if q.is_empty() {
            "standard".to_string()
        } else {
            q
        }
    };

    let resp = http
        .post(&endpoint)
        .header("Authorization", format!("Bearer {api_key}"))
        .json(&json!({
            "model": model,
            "prompt": positive,
            "n": 1,
            "size": size,
            "quality": quality,
            "response_format": "b64_json",
        }))
        .send()
        .await
        .map_err(|e| format!("OpenAI Image 요청 실패: {e}"))?;

    if !resp.status().is_success() {
        let status = resp.status().as_u16();
        let err_txt = resp.text().await.unwrap_or_default();
        let preview: String = err_txt.chars().take(300).collect();
        return Err(format!("OpenAI Image HTTP {status}: {preview}"));
    }
    let data: Value = resp
        .json()
        .await
        .map_err(|e| format!("OpenAI Image 응답 파싱 실패: {e}"))?;
    let item = data
        .get("data")
        .and_then(Value::as_array)
        .and_then(|a| a.first());

    if let Some(b64) = item.and_then(|i| i.get("b64_json")).and_then(Value::as_str) {
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(b64.trim())
            .map_err(|e| format!("OpenAI b64 디코딩 실패: {e}"))?;
        let mime = detect_image_mime_from_bytes(&bytes, "openai.png").to_string();
        let data_uri = format!(
            "data:{mime};base64,{}",
            base64::engine::general_purpose::STANDARD.encode(&bytes)
        );
        return Ok(GeneratedImage {
            bytes,
            mime,
            filename: "openai.png".to_string(),
            data_uri,
        });
    }

    if let Some(img_url) = item.and_then(|i| i.get("url")).and_then(Value::as_str) {
        let img_resp = http
            .get(img_url)
            .send()
            .await
            .map_err(|e| format!("OpenAI Image URL 요청 실패: {e}"))?;
        if !img_resp.status().is_success() {
            return Err(format!(
                "OpenAI Image URL HTTP {}",
                img_resp.status().as_u16()
            ));
        }
        let bytes = img_resp
            .bytes()
            .await
            .map_err(|e| format!("OpenAI Image URL 읽기 실패: {e}"))?
            .to_vec();
        let mime = detect_image_mime_from_bytes(&bytes, "openai.png").to_string();
        let data_uri = format!(
            "data:{mime};base64,{}",
            base64::engine::general_purpose::STANDARD.encode(&bytes)
        );
        return Ok(GeneratedImage {
            bytes,
            mime,
            filename: "openai.png".to_string(),
            data_uri,
        });
    }

    Err("OpenAI Image 응답에 이미지 데이터가 없습니다.".to_string())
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
