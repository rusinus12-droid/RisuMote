// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt

use std::collections::HashSet;
use std::io::Cursor;
use std::time::Duration;

use reqwest::Client;
use rmpv::Value as MsgpackValue;
use serde_json::{json, Value};
use url::Url;

use super::LOCAL_DUMMY_API_KEY;
use crate::tts_config::{
    normalize_tts_config, normalize_tts_endpoint_url, tts_provider_meta, val_str,
    OPENAI_BUILTIN_VOICES,
};

const DISCOVERY_MIN_TIMEOUT_MS: u64 = 500;
const LOCAL_VOICES_CAP_TIMEOUT_MS: u64 = 3000;
const FISH_CLOUD_MODELS_URL: &str = "https://api.fish.audio/model?self=true&page_size=20";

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
    let mut req = http.get(url).timeout(Duration::from_millis(
        timeout_ms.max(DISCOVERY_MIN_TIMEOUT_MS),
    ));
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
            if let Some((buf, _)) =
                fetch_bytes_with_timeout(http, FISH_CLOUD_MODELS_URL, Some(key), false, timeout_ms)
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
        LOCAL_DUMMY_API_KEY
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
                    timeout_ms.min(LOCAL_VOICES_CAP_TIMEOUT_MS),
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
        let v: Vec<String> = OPENAI_BUILTIN_VOICES
            .iter()
            .map(|b| b.id.to_string())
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
