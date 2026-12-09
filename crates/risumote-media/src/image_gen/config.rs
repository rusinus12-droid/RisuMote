// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt

use risumote_core::config::{mask_key, DEFAULT_NEGATIVE_BASE};
use risumote_core::constants::{
    DEFAULT_COMFY_TIMEOUT_MS, DEFAULT_IMAGE_SCALE, DEFAULT_IMAGE_WIDTH,
};
use serde_json::{json, Value};

use super::{
    ImageDimensions, DEFAULT_COMFYUI_URL, DEFAULT_NAI_MODEL, DEFAULT_NAI_SAMPLER,
    DEFAULT_NOVELAI_URL, DEFAULT_OPENAI_IMAGE_URL, DEFAULT_WEBUI_URL,
};
use crate::tts_config::{clamp_f64, val_f64, val_str};

fn clamp_i64(v: Option<&Value>, fallback: i64, min: i64, max: i64) -> i64 {
    let n = val_f64(v).map(|x| x.trunc() as i64).unwrap_or(fallback);
    n.clamp(min, max)
}

const IMAGE_DIM_MIN: i64 = 64;
const IMAGE_DIM_MAX: i64 = 4096;
const IMAGE_STEPS_MIN: i64 = 1;
const IMAGE_STEPS_MAX: i64 = 150;
const IMAGE_SCALE_MIN: f64 = 0.0;
const IMAGE_SCALE_MAX: f64 = 50.0;
const IMAGE_COMFY_TIMEOUT_MIN: i64 = 5_000;
const IMAGE_COMFY_TIMEOUT_MAX: i64 = 600_000;
const LANDSCAPE_WIDTH: u32 = 1216;
const LANDSCAPE_HEIGHT: u32 = 832;
const DIM_QUANTUM: i64 = 64;

pub fn default_image_gen_config() -> Value {
    json!({
        "source": "pc_risu",
        "provider": "novelai",
        "apiUrl": "",
        "apiKey": "",
        "model": DEFAULT_NAI_MODEL,
        "width": DEFAULT_IMAGE_WIDTH,
        "height": 1024,
        "steps": 28,
        "scale": 5,
        "sampler": DEFAULT_NAI_SAMPLER,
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
        "comfyTimeoutMs": DEFAULT_COMFY_TIMEOUT_MS as i64,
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
        "width": clamp_i64(obj.get("width"), 1024, IMAGE_DIM_MIN, IMAGE_DIM_MAX),
        "height": clamp_i64(obj.get("height"), 1024, 64, 4096),
        "steps": clamp_i64(obj.get("steps"), 28, IMAGE_STEPS_MIN, IMAGE_STEPS_MAX),
        "scale": clamp_f64(obj.get("scale"), DEFAULT_IMAGE_SCALE, IMAGE_SCALE_MIN, IMAGE_SCALE_MAX),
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
        "comfyTimeoutMs": clamp_i64(obj.get("comfyTimeoutMs"), 120_000, IMAGE_COMFY_TIMEOUT_MIN, IMAGE_COMFY_TIMEOUT_MAX),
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
                    DEFAULT_NOVELAI_URL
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
                    DEFAULT_COMFYUI_URL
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
                    DEFAULT_WEBUI_URL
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
            next.insert("apiUrl".into(), json!(DEFAULT_OPENAI_IMAGE_URL));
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
            w = f64::from(LANDSCAPE_WIDTH);
            h = f64::from(LANDSCAPE_HEIGHT);
        } else if w < h {
            std::mem::swap(&mut w, &mut h);
        }
    } else if ori == "portrait" {
        if opt_w <= 0.0 && opt_h <= 0.0 {
            w = f64::from(LANDSCAPE_HEIGHT);
            h = f64::from(LANDSCAPE_WIDTH);
        } else if w > h {
            std::mem::swap(&mut w, &mut h);
        }
    }
    let round64 = |n: f64| -> u32 {
        let q = DIM_QUANTUM as f64;
        let r = (n / q).round() * q;
        (r.max(q)) as u32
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
