// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt

use std::sync::OnceLock;

use regress::Regex;
use serde::{Deserialize, Serialize};

const DEFAULT_MIN_CACHE_TOKENS: u64 = 1024;
const DEEPSEEK_MIN_CACHE_TOKENS: u64 = 64;
const GEMINI_15_MIN_CACHE_TOKENS: u64 = 32_768;
const HAIKU_MIN_CACHE_TOKENS: u64 = 2048;

#[derive(Debug, Clone, Copy)]
pub struct ModelPricing {
    pub input_per_m: f64,
    pub read_per_m: f64,
    pub write_per_m: f64,
    pub out_per_m: f64,
}

fn pricing_rules() -> &'static [(Regex, ModelPricing)] {
    static RULES: OnceLock<Vec<(Regex, ModelPricing)>> = OnceLock::new();
    RULES.get_or_init(|| {
        let defs = [
            (
                r"claude[-_]?opus[-_.]?4(?:[._-]?[56])",
                5.0,
                0.5,
                6.25,
                25.0,
            ),
            (r"claude[-_]?opus[-_.]?4", 15.0, 1.5, 18.75, 75.0),
            (
                r"claude[-_.]?(?:3[._-]?[57][._-]?)?sonnet|claude[-_]?sonnet[-_.]?4",
                3.0,
                0.3,
                3.75,
                15.0,
            ),
            (r"claude[-_.]?haiku[-_.]?4(?:[._-]?5)?", 1.0, 0.1, 1.25, 5.0),
            (r"claude[-_.]?3[._-]?5[._-]?haiku", 0.8, 0.08, 1.0, 4.0),
            (r"gpt-4\.1-mini", 0.4, 0.1, 0.4, 1.6),
            (r"gpt-4\.1-nano", 0.1, 0.025, 0.1, 0.4),
            (r"gpt-4\.1", 2.0, 0.5, 2.0, 8.0),
            (r"gpt-4o-mini", 0.15, 0.075, 0.15, 0.6),
            (r"gpt-4o", 2.5, 1.25, 2.5, 10.0),
            (r"gpt-5", 1.25, 0.125, 1.25, 10.0),
            (r"\bo[134](?:-mini|-pro)?\b", 2.0, 0.5, 2.0, 8.0),
            (r"gemini[-_.]?2\.0[-_.]?flash", 0.1, 0.025, 0.1, 0.4),
            (r"gemini[-_.]?(?:2\.5|3)[-_.]?flash", 0.3, 0.075, 0.3, 2.5),
            (r"gemini[-_.]?(?:2\.5|3)[-_.]?pro", 1.25, 0.31, 1.25, 10.0),
            (r"deepseek", 0.27, 0.07, 0.27, 1.1),
        ];
        defs.into_iter()
            .map(|(pat, i, r, w, o)| {
                let re = Regex::with_flags(pat, "i").expect("valid pricing regex");
                (
                    re,
                    ModelPricing {
                        input_per_m: i,
                        read_per_m: r,
                        write_per_m: w,
                        out_per_m: o,
                    },
                )
            })
            .collect()
    })
}

pub fn cg_get_pricing_for_model(model: &str) -> Option<ModelPricing> {
    if model.is_empty() {
        return None;
    }
    pricing_rules()
        .iter()
        .find(|(re, _)| re.find(model).is_some())
        .map(|(_, p)| *p)
}

pub fn cg_get_min_cache_tokens_for_model(model: &str) -> u64 {
    let m = model.to_ascii_lowercase();
    if m.is_empty() {
        return DEFAULT_MIN_CACHE_TOKENS;
    }
    if m.contains("deepseek") {
        return DEEPSEEK_MIN_CACHE_TOKENS;
    }
    if m.contains("gemini-1.5") {
        return GEMINI_15_MIN_CACHE_TOKENS;
    }
    if m.contains("gemini") {
        return DEFAULT_MIN_CACHE_TOKENS;
    }
    if m.contains("haiku") {
        return HAIKU_MIN_CACHE_TOKENS;
    }
    DEFAULT_MIN_CACHE_TOKENS
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TurnCost {
    pub total_usd: f64,
    pub cache_savings_usd: f64,
    pub write_overhead_usd: f64,
}

pub(super) fn round6(v: f64) -> f64 {
    (v * 1e6).round() / 1e6
}

pub(super) fn round1(v: f64) -> f64 {
    (v * 10.0).round() / 10.0
}

pub fn cg_estimate_turn_cost(
    model: &str,
    prompt_tokens: u64,
    completion_tokens: u64,
    cached_tokens: u64,
    cache_creation_tokens: u64,
) -> Option<TurnCost> {
    let pricing = cg_get_pricing_for_model(model)?;
    let cached = cached_tokens.min(prompt_tokens);
    let uncached_input = prompt_tokens
        .saturating_sub(cached)
        .saturating_sub(cache_creation_tokens);
    let input_cost = (uncached_input as f64 / 1e6) * pricing.input_per_m
        + (cached as f64 / 1e6) * pricing.read_per_m
        + (cache_creation_tokens as f64 / 1e6) * pricing.write_per_m;
    let output_cost = (completion_tokens as f64 / 1e6) * pricing.out_per_m;
    let cache_savings_usd =
        (cached as f64 / 1e6) * (pricing.input_per_m - pricing.read_per_m).max(0.0);
    let write_overhead_usd =
        (cache_creation_tokens as f64 / 1e6) * (pricing.write_per_m - pricing.input_per_m).max(0.0);
    Some(TurnCost {
        total_usd: round6(input_cost + output_cost),
        cache_savings_usd: round6(cache_savings_usd),
        write_overhead_usd: round6(write_overhead_usd),
    })
}
