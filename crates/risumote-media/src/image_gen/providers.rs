// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt

use std::time::Duration;

use base64::Engine as _;
use percent_encoding::{utf8_percent_encode, NON_ALPHANUMERIC};
use rand::Rng;
use reqwest::Client;
use serde_json::{json, Value};

use super::config::split_multi_char_prompt;
use super::zip::{detect_image_mime_from_bytes, extract_first_image_from_zip};
use super::{
    GeneratedImage, ImageDimensions, DEFAULT_COMFYUI_URL, DEFAULT_ERR_PREVIEW_CHARS,
    DEFAULT_NAI_MODEL, DEFAULT_NAI_SAMPLER, DEFAULT_NOVELAI_URL, DEFAULT_OPENAI_IMAGE_URL,
    DEFAULT_WEBUI_URL,
};
use crate::tts_config::{val_f64, val_str};

const COMFY_HISTORY_POLL_MS: u64 = 350;
const NAI_V45_SIGMA: f64 = 58.0;
const NAI_V4_SIGMA: f64 = 19.0;

pub(super) async fn call_novelai(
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
            DEFAULT_NOVELAI_URL.to_string()
        } else {
            u
        }
    };
    let model = {
        let m = val_str(cfg.get("model"));
        if m.is_empty() {
            DEFAULT_NAI_MODEL.to_string()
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
            DEFAULT_NAI_SAMPLER.to_string()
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
            json!(if is_v45 { NAI_V45_SIGMA } else { NAI_V4_SIGMA })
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
        let preview: String = err_txt.chars().take(DEFAULT_ERR_PREVIEW_CHARS).collect();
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

pub(super) async fn call_comfyui(
    http: &Client,
    positive: &str,
    negative: &str,
    cfg: &Value,
) -> Result<GeneratedImage, String> {
    let base_raw = val_str(cfg.get("apiUrl"));
    let base = if base_raw.is_empty() {
        DEFAULT_COMFYUI_URL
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
        tokio::time::sleep(Duration::from_millis(COMFY_HISTORY_POLL_MS)).await;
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

pub(super) async fn call_webui(
    http: &Client,
    positive: &str,
    negative: &str,
    dims: ImageDimensions,
    cfg: &Value,
) -> Result<GeneratedImage, String> {
    let base_raw = val_str(cfg.get("apiUrl"));
    let base = if base_raw.is_empty() {
        DEFAULT_WEBUI_URL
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

pub(super) async fn call_openai_image(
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
            DEFAULT_OPENAI_IMAGE_URL.to_string()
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
