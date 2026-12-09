// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt

use std::sync::OnceLock;

use regress::Regex;
use serde_json::Value;

use super::segments::{cg_is_non_chat_media_request, RequestSegment};

const SYS_PROBE_CHAR_CAP: usize = 3500;
const SHORT_TURN_PROBE_CAP_FEW: usize = 2500;
const SHORT_TURN_PROBE_CAP_MANY: usize = 400;
const MULTI_TURN_MIN_CHAT_SEGS: usize = 4;

pub fn detect_remote_prompt_main_narrative(segments: &[RequestSegment]) -> (bool, String) {
    let sys_combined: String = segments
        .iter()
        .filter(|s| s.kind == "system" || s.kind == "sys_tail")
        .map(|s| s.text.as_str())
        .collect::<Vec<_>>()
        .join("\n\n");
    if sys_combined.is_empty() {
        return (false, String::new());
    }
    static LEAVE_RE: OnceLock<Regex> = OnceLock::new();
    let leave_re = LEAVE_RE.get_or_init(|| {
        Regex::with_flags(
            r"\[LEAVE ENGINE\b|\[LEAVE WRITING MODE\b|\[LEAVE FINAL EXECUTION CHECK\b|\[LEAVE CORE AIDE\b|\[LEAVE\s*[×x]\s*GRADIA|\[LEAVE OOC COMMITMENT LOCK",
            "i",
        )
        .expect("valid leave regex")
    });
    if leave_re.find(&sys_combined).is_some() {
        return (true, "Leave — Wandering Librarian Engine".to_string());
    }
    (false, String::new())
}

#[derive(Debug, Clone)]
pub struct RequestClassification {
    pub eligible: bool,
    pub is_remote_prompt: bool,
    pub main_narrative_kind: String,
    pub detected_preset_name: String,
    pub excluded_reason: String,
    pub excluded_label: String,
}

pub struct DetectAuxInput<'a> {
    pub source: &'a str,
    pub endpoint: &'a str,
    pub ok: bool,
    pub status: u16,
    pub raw_body: Option<&'a Value>,
    pub segments: &'a [RequestSegment],
    pub remote_prompt: bool,
    pub preset_name: &'a str,
}

pub fn detect_auxiliary_or_sub_request(input: DetectAuxInput<'_>) -> RequestClassification {
    let DetectAuxInput {
        source,
        endpoint,
        ok,
        status,
        raw_body,
        segments,
        remote_prompt,
        preset_name,
    } = input;
    let excluded = |reason: &str, label: &str| RequestClassification {
        eligible: false,
        is_remote_prompt: false,
        main_narrative_kind: String::new(),
        detected_preset_name: String::new(),
        excluded_reason: reason.to_string(),
        excluded_label: label.to_string(),
    };

    if source != "proxy" && source != "direct_chat" && source != "direct_reroll" {
        return if source == "translate" {
            excluded("translate", "번역 요청")
        } else {
            excluded(
                "non_narrative_source",
                &format!(
                    "비서사 출처 ({})",
                    if source.is_empty() { "llm" } else { source }
                ),
            )
        };
    }
    if !ok || (status > 0 && !(200..300).contains(&status)) {
        return excluded("http_error", "오류 응답 (집계 제외)");
    }
    if cg_is_non_chat_media_request(endpoint, raw_body) {
        return excluded("non_chat_media", "미디어/임베딩 요청");
    }
    if segments.is_empty() {
        return excluded("empty_messages", "빈 프롬프트");
    }

    let (rm_matched, rm_name) = detect_remote_prompt_main_narrative(segments);
    if source == "direct_chat" || source == "direct_reroll" {
        let is_rp = remote_prompt || rm_matched;
        return RequestClassification {
            eligible: true,
            is_remote_prompt: is_rp,
            main_narrative_kind: if is_rp {
                "remote_prompt".to_string()
            } else {
                "direct_chat".to_string()
            },
            detected_preset_name: if !preset_name.is_empty() {
                preset_name.to_string()
            } else {
                rm_name
            },
            excluded_reason: String::new(),
            excluded_label: String::new(),
        };
    }

    if source == "proxy" && rm_matched {
        return RequestClassification {
            eligible: true,
            is_remote_prompt: true,
            main_narrative_kind: "remote_prompt_proxy".to_string(),
            detected_preset_name: rm_name,
            excluded_reason: String::new(),
            excluded_label: String::new(),
        };
    }

    let sys_segs: Vec<&RequestSegment> = segments.iter().filter(|s| s.kind == "system").collect();
    let chat_segs: Vec<&RequestSegment> = segments.iter().filter(|s| s.kind == "chat").collect();
    let sys_probe: String = sys_segs
        .iter()
        .map(|s| s.text.chars().take(SYS_PROBE_CHAR_CAP).collect::<String>())
        .collect::<Vec<_>>()
        .join("\n");
    let short_turn_probe: String = segments
        .iter()
        .map(|s| {
            let cap = if chat_segs.len() <= 2 {
                SHORT_TURN_PROBE_CAP_FEW
            } else {
                SHORT_TURN_PROBE_CAP_MANY
            };
            s.text.chars().take(cap).collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n");
    let probe_text = format!("{sys_probe}\n{short_turn_probe}");

    static AUX_DIR_RE: OnceLock<Regex> = OnceLock::new();
    static HAYAKU_RE: OnceLock<Regex> = OnceLock::new();
    static SUMM_SYS_RE: OnceLock<Regex> = OnceLock::new();
    static SUMM_BODY_RE: OnceLock<Regex> = OnceLock::new();
    static FLASH_RE: OnceLock<Regex> = OnceLock::new();
    static FLASH_BODY_RE: OnceLock<Regex> = OnceLock::new();
    static ARAYA_RE: OnceLock<Regex> = OnceLock::new();
    static TRANS_RE: OnceLock<Regex> = OnceLock::new();
    static PLUGIN_AUX_RE: OnceLock<Regex> = OnceLock::new();

    let aux_dir_re = AUX_DIR_RE.get_or_init(|| {
        Regex::with_flags(r"^(?:\s|[\r\n])*(?:\[?\s*hayaku\b|<hayaku\b|##\s*hayaku|FLASHBACK\s*Memory|\[?\s*flashback\b|<flashback\b|You are a (?:precise|macro) narrative memory archivist|\[LBDATA|<lb-|\[StatusPanel\]|AssetMaid)", "i").unwrap()
    });
    let starts_with_aux = aux_dir_re.find(&sys_probe).is_some();
    let looks_multi_turn = chat_segs.len() >= MULTI_TURN_MIN_CHAT_SEGS && !starts_with_aux;

    if !looks_multi_turn {
        let hayaku_re = HAYAKU_RE.get_or_init(|| {
            Regex::with_flags(r"\[?\s*hayaku\b|<hayaku\b|##\s*hayaku|hayaku_|하야쿠|서사\s*요약|\[?\s*hypamemory|HypaV[23]|\[?\s*supamemory|장기\s*기억\s*요약", "i").unwrap()
        });
        let summ_sys_re = SUMM_SYS_RE.get_or_init(|| {
            Regex::with_flags(r"^(?:\s|[\r\n])*(?:you are (?:a|an) )?(?:helpful )?(?:ai |assistant )?(?:that |whose job is to )?summariz", "im").unwrap()
        });
        let summ_body_re = SUMM_BODY_RE.get_or_init(|| {
            Regex::with_flags(r"(?:summarize the following (?:conversation|chat|story|roleplay|events|messages)|write a concise summary of (?:the )?(?:story|conversation|roleplay)|다음\s*(?:대화|서사|내용)(?:을|를)\s*요약)", "i").unwrap()
        });
        if hayaku_re.find(&probe_text).is_some()
            || (chat_segs.len() <= 3
                && (summ_sys_re.find(&sys_probe).is_some()
                    || summ_body_re.find(&short_turn_probe).is_some()))
        {
            return excluded("hayaku", "하야쿠 / 요약 보조 요청");
        }

        let flash_re = FLASH_RE.get_or_init(|| {
            Regex::with_flags(r"FLASHBACK\s*Memory|flashback_memory|\[?\s*flashback\b|<flashback\b|##\s*flashback|플래시백|회상\s*메모리", "i").unwrap()
        });
        let flash_body_re = FLASH_BODY_RE.get_or_init(|| {
            Regex::with_flags(r"(?:extract relevant memor|select relevant (?:past )?memor|retrieve relevant memor|memory retrieval|기억\s*검색|회상\s*추출)", "i").unwrap()
        });
        if flash_re.find(&probe_text).is_some()
            || (chat_segs.len() <= 3 && flash_body_re.find(&short_turn_probe).is_some())
        {
            return excluded("flashback", "플래시백 / 기억 검색 요청");
        }

        let araya_re = ARAYA_RE.get_or_init(|| {
            Regex::with_flags(r"(?:You are a (?:precise|macro) narrative memory archivist|consolidating a multi-turn episode into ONE concise episode memory|\[PREVIOUS SCENE ANCHOR\]|\[EPISODE LOG\]|\[TURN SPAN:\s*T\d+~T\d+)", "i").unwrap()
        });
        if araya_re.find(&probe_text).is_some() {
            return excluded("araya", "아라야 기억 분석/재요약 요청");
        }

        let trans_re = TRANS_RE.get_or_init(|| {
            Regex::with_flags(r"(?:<translate_request|\[translation\]|translation_only|translate the following (?:text|dialogue|passage) (?:to|into)|다음\s*(?:문장|텍스트)(?:을|를)\s*(?:한국어|영어|일본어)로\s*번역)", "i").unwrap()
        });
        if chat_segs.len() <= 2 && trans_re.find(&short_turn_probe).is_some() {
            return excluded("translator_prompt", "번역 보조 요청");
        }

        let plugin_aux_re = PLUGIN_AUX_RE.get_or_init(|| {
            Regex::with_flags(r"(?:\[LBDATA|<lb-|StatusPanel|\[StatusPanel\]|AssetMaid|asset\s*maid|hanurai|generate\s+(?:an?\s+)?(?:image\s+generation|danbooru|stable\s*diffusion|novelai)\s+prompt|삽화\s*프롬프트\s*생성|상태창\s*업데이트)", "i").unwrap()
        });
        if plugin_aux_re.find(&probe_text).is_some() {
            return excluded("plugin_aux", "플러그인/모듈 보조 요청");
        }
    }

    RequestClassification {
        eligible: true,
        is_remote_prompt: false,
        main_narrative_kind: "proxy_narrative".to_string(),
        detected_preset_name: String::new(),
        excluded_reason: String::new(),
        excluded_label: String::new(),
    }
}
