// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

fn merge_nested_object(
    merged: &mut Map<String, Value>,
    prev: &Map<String, Value>,
    inc: &Map<String, Value>,
    key: &str,
) {
    let prev_sub = prev.get(key).and_then(|v| v.as_object());
    let inc_sub = inc.get(key).and_then(|v| v.as_object());
    if prev_sub.is_some() || inc_sub.is_some() {
        let mut out = Map::new();
        if let Some(p) = prev_sub {
            for (k, v) in p {
                out.insert(k.clone(), v.clone());
            }
        }
        if let Some(i) = inc_sub {
            for (k, v) in i {
                out.insert(k.clone(), v.clone());
            }
        }
        merged.insert(key.to_string(), Value::Object(out));
    }
}

pub fn merge_stream_usage(prev: Option<&Value>, incoming: Option<&Value>) -> Option<Value> {
    let Some(inc_obj) = incoming.and_then(|v| v.as_object()) else {
        return prev.cloned();
    };
    let Some(prev_obj) = prev.and_then(|v| v.as_object()) else {
        return Some(Value::Object(inc_obj.clone()));
    };

    let mut merged = prev_obj.clone();
    for (k, v) in inc_obj {
        merged.insert(k.clone(), v.clone());
    }
    for sub in [
        "prompt_tokens_details",
        "input_tokens_details",
        "completion_tokens_details",
        "output_tokens_details",
    ] {
        merge_nested_object(&mut merged, prev_obj, inc_obj, sub);
    }

    for k in [
        "prompt_tokens",
        "completion_tokens",
        "total_tokens",
        "input_tokens",
        "output_tokens",
        "cache_read_input_tokens",
        "cache_creation_input_tokens",
        "prompt_cache_hit_tokens",
        "prompt_cache_miss_tokens",
        "promptTokenCount",
        "candidatesTokenCount",
        "cachedContentTokenCount",
        "totalTokenCount",
        "thoughtsTokenCount",
    ] {
        let pv = prev_obj.get(k).and_then(|v| v.as_u64()).unwrap_or(0);
        let iv = inc_obj.get(k).and_then(|v| v.as_u64()).unwrap_or(0);
        if pv > 0 && iv == 0 && k != "output_tokens" && k != "completion_tokens" {
            merged.insert(k.to_string(), json!(pv));
        }
    }

    Some(Value::Object(merged))
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct OpenAiUsage {
    pub prompt_tokens: u64,
    pub completion_tokens: u64,
    pub total_tokens: u64,
    pub cached_tokens: u64,
    pub cache_creation_tokens: u64,
    pub reasoning_tokens: u64,
    pub cache_reported: bool,
}

fn num_u64(v: Option<&Value>) -> u64 {
    match v {
        Some(Value::Number(n)) => n
            .as_u64()
            .or_else(|| n.as_f64().map(|f| f.max(0.0) as u64))
            .unwrap_or(0),
        _ => 0,
    }
}

pub fn map_usage_to_openai(usage: Option<&Value>) -> OpenAiUsage {
    let Some(u) = usage.and_then(|v| v.as_object()) else {
        return OpenAiUsage::default();
    };
    if u.get("prompt_tokens").is_some_and(|v| v.is_number())
        || u.get("completion_tokens").is_some_and(|v| v.is_number())
    {
        let ds_hit = num_u64(u.get("prompt_cache_hit_tokens"));
        let ds_miss = num_u64(u.get("prompt_cache_miss_tokens"));
        let p_det = u.get("prompt_tokens_details").and_then(|v| v.as_object());
        let i_det = u.get("input_tokens_details").and_then(|v| v.as_object());
        let c_det = u
            .get("completion_tokens_details")
            .and_then(|v| v.as_object());

        let cached = p_det
            .and_then(|d| d.get("cached_tokens"))
            .or_else(|| i_det.and_then(|d| d.get("cached_tokens")))
            .or_else(|| u.get("cache_read_input_tokens"))
            .map(|v| num_u64(Some(v)))
            .unwrap_or(ds_hit);

        let cache_write = p_det
            .and_then(|d| {
                d.get("cache_write_tokens")
                    .or_else(|| d.get("cached_creation_tokens"))
            })
            .or_else(|| u.get("cache_creation_input_tokens"))
            .map(|v| num_u64(Some(v)))
            .unwrap_or(0);

        let reasoning = num_u64(c_det.and_then(|d| d.get("reasoning_tokens")));
        let prompt = {
            let p = num_u64(u.get("prompt_tokens"));
            if p > 0 {
                p
            } else {
                ds_hit + ds_miss
            }
        };
        let completion = num_u64(u.get("completion_tokens"));
        let total = {
            let t = num_u64(u.get("total_tokens"));
            if t > 0 {
                t
            } else {
                prompt + completion
            }
        };
        let cache_reported = p_det.is_some_and(|d| d.contains_key("cached_tokens"))
            || i_det.is_some_and(|d| d.contains_key("cached_tokens"))
            || u.contains_key("prompt_cache_hit_tokens")
            || u.contains_key("cache_read_input_tokens");
        return OpenAiUsage {
            prompt_tokens: prompt,
            completion_tokens: completion,
            total_tokens: total,
            cached_tokens: cached,
            cache_creation_tokens: cache_write,
            reasoning_tokens: reasoning,
            cache_reported,
        };
    }

    if u.get("input_tokens").is_some_and(|v| v.is_number())
        || u.get("output_tokens").is_some_and(|v| v.is_number())
    {
        let i_det = u.get("input_tokens_details").and_then(|v| v.as_object());
        let o_det = u.get("output_tokens_details").and_then(|v| v.as_object());
        let base_input = num_u64(u.get("input_tokens"));
        let cached = u
            .get("cache_read_input_tokens")
            .or_else(|| i_det.and_then(|d| d.get("cached_tokens")))
            .map(|v| num_u64(Some(v)))
            .unwrap_or(0);
        let cache_write = num_u64(u.get("cache_creation_input_tokens"));
        let is_anthropic = u.contains_key("cache_read_input_tokens")
            || u.contains_key("cache_creation_input_tokens");
        let prompt = if is_anthropic {
            base_input + cached + cache_write
        } else {
            base_input
        };
        let completion = num_u64(u.get("output_tokens"));
        let reasoning = num_u64(o_det.and_then(|d| d.get("reasoning_tokens")));
        let cache_reported = is_anthropic || i_det.is_some_and(|d| d.contains_key("cached_tokens"));
        return OpenAiUsage {
            prompt_tokens: prompt,
            completion_tokens: completion,
            total_tokens: prompt + completion,
            cached_tokens: cached,
            cache_creation_tokens: cache_write,
            reasoning_tokens: reasoning,
            cache_reported,
        };
    }

    if u.get("promptTokenCount").is_some_and(|v| v.is_number())
        || u.get("candidatesTokenCount").is_some_and(|v| v.is_number())
    {
        let prompt = num_u64(u.get("promptTokenCount"));
        let completion = num_u64(u.get("candidatesTokenCount"));
        let cached = num_u64(u.get("cachedContentTokenCount"));
        let reasoning = num_u64(u.get("thoughtsTokenCount"));
        let total = {
            let t = num_u64(u.get("totalTokenCount"));
            if t > 0 {
                t
            } else {
                prompt + completion + reasoning
            }
        };
        return OpenAiUsage {
            prompt_tokens: prompt,
            completion_tokens: completion + reasoning,
            total_tokens: total,
            cached_tokens: cached,
            cache_creation_tokens: 0,
            reasoning_tokens: reasoning,
            cache_reported: u.contains_key("cachedContentTokenCount"),
        };
    }

    OpenAiUsage::default()
}
