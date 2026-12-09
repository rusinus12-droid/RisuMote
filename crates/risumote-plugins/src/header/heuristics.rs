// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! GUI/asset/fetch heuristics and small text helpers.

#[allow(unused_imports)]
use super::*;

pub fn is_gui_instance_lock_key(key: &str) -> bool {
    static LOCK_RX: OnceLock<Regex> = OnceLock::new();
    let rx = LOCK_RX.get_or_init(|| {
        Regex::with_flags(
            r"active[-_]?instance|instance[-_]?(?:id|token|lock)|leader|heartbeat",
            "i",
        )
        .expect("valid lock regex")
    });
    rx.find(key).is_some()
}

pub fn detect_image_mime_from_buf(buf: &[u8]) -> &'static str {
    if buf.len() >= 12 {
        if buf.starts_with(&[0x89, 0x50, 0x4E, 0x47]) {
            return "image/png";
        }
        if buf.starts_with(&[0xFF, 0xD8, 0xFF]) {
            return "image/jpeg";
        }
        if buf.starts_with(b"GIF8") {
            return "image/gif";
        }
        if &buf[0..4] == b"RIFF" && &buf[8..12] == b"WEBP" {
            return "image/webp";
        }
        if &buf[4..8] == b"ftyp" {
            return "image/avif";
        }
    }
    "image/png"
}

pub fn sanitize_download_filename(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .filter(|&c| (c as u32) > 0x1f && (c as u32) != 0x7f)
        .map(|c| {
            if matches!(c, '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|') {
                '_'
            } else {
                c
            }
        })
        .collect::<String>()
        .trim()
        .chars()
        .take(180)
        .collect();
    if cleaned.is_empty() || cleaned == "." || cleaned == ".." {
        "download".to_string()
    } else {
        cleaned
    }
}

pub fn decode_basic_entities(s: &str) -> String {
    s.replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&nbsp;", " ")
}

pub fn extract_clean_panel_status_text(html: &str) -> String {
    if html.trim().is_empty() {
        return String::new();
    }
    static PREV_RX: OnceLock<Regex> = OnceLock::new();
    static STYLE_RX: OnceLock<Regex> = OnceLock::new();
    static SCRIPT_RX: OnceLock<Regex> = OnceLock::new();
    static BUTTON_RX: OnceLock<Regex> = OnceLock::new();
    static TAG_RX: OnceLock<Regex> = OnceLock::new();

    let prev_rx = PREV_RX.get_or_init(|| {
        Regex::with_flags(
            r#"<span\b[^>]*class\s*=\s*["'][^"']*\bmscs-preview\b[^"']*["'][^>]*>([\s\S]*?)</span>"#,
            "i",
        )
        .unwrap()
    });
    let tag_rx = TAG_RX.get_or_init(|| Regex::new(r"<[^>]+>").unwrap());

    if let Some(m) = prev_rx.find(html) {
        if let Some(r) = m.group(1) {
            let stripped = tag_rx.replace_all(&html[r], " ");
            let clean = decode_basic_entities(&stripped)
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ");
            if !clean.is_empty() {
                return clean.chars().take(100).collect();
            }
        }
    }

    let style_rx =
        STYLE_RX.get_or_init(|| Regex::with_flags(r"<style\b[\s\S]*?</style>", "i").unwrap());
    let script_rx =
        SCRIPT_RX.get_or_init(|| Regex::with_flags(r"<script\b[\s\S]*?</script>", "i").unwrap());
    let button_rx =
        BUTTON_RX.get_or_init(|| Regex::with_flags(r"<button\b[\s\S]*?</button>", "i").unwrap());

    let s1 = style_rx.replace_all(html, " ");
    let s2 = script_rx.replace_all(&s1, " ");
    let s3 = button_rx.replace_all(&s2, " ");
    let s4 = tag_rx.replace_all(&s3, " ");
    decode_basic_entities(&s4)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(100)
        .collect()
}

pub fn infer_fetch_hook_task(parsed_url: &Url, stage: &str) -> String {
    let href = parsed_url.as_str().to_ascii_lowercase();
    let host = parsed_url.host_str().unwrap_or("");
    static EMBED_RX: OnceLock<Regex> = OnceLock::new();
    static MEM_RX: OnceLock<Regex> = OnceLock::new();
    static LLM_RX: OnceLock<Regex> = OnceLock::new();
    static IMG_RX: OnceLock<Regex> = OnceLock::new();

    let embed_rx =
        EMBED_RX.get_or_init(|| Regex::new(r"embed(?:ding)?s?\b|/v1/embeddings").unwrap());
    let mem_rx = MEM_RX
        .get_or_init(|| Regex::new(r"memory|recall|vector|retrieval|librarian|retrace").unwrap());
    let llm_rx = LLM_RX.get_or_init(|| {
        Regex::new(r"chat/completions|generatecontent|/v1/messages|/responses").unwrap()
    });
    let img_rx = IMG_RX.get_or_init(|| Regex::new(r"novelai|generate-image|/prompt\b").unwrap());

    if embed_rx.find(&href).is_some() {
        return if stage == "beforeRequest" {
            "임베딩 벡터 회상 조회 중".to_string()
        } else {
            "임베딩 벡터 인덱싱·저장 중".to_string()
        };
    }
    if href.contains("rerank") {
        return "기억 리랭킹 중".to_string();
    }
    if mem_rx.find(&href).is_some() {
        return if stage == "beforeRequest" {
            "기억 스토리지 조회 중".to_string()
        } else {
            "기억 스토리지 저장 중".to_string()
        };
    }
    if llm_rx.find(&href).is_some() {
        return if stage == "beforeRequest" {
            "보조 LLM 분석 요청 중".to_string()
        } else {
            "보조 LLM 후처리 요청 중".to_string()
        };
    }
    if img_rx.find(&href).is_some() {
        return "삽화 생성 API 요청 중".to_string();
    }
    format!("외부 API 통신 중 ({host})")
}

pub fn pick_preferred_plugin_gui_entry<'a>(
    items: &'a [PluginUiItem],
    target_id: &str,
) -> Option<&'a PluginUiItem> {
    if items.is_empty() {
        return None;
    }
    let wanted = target_id.trim();
    if !wanted.is_empty() {
        if let Some(exact) = items.iter().find(|u| u.id == wanted || u.name == wanted) {
            return Some(exact);
        }
    }

    static LOC_RX: OnceLock<Regex> = OnceLock::new();
    static POS_RX: OnceLock<Regex> = OnceLock::new();
    static NEG_RX: OnceLock<Regex> = OnceLock::new();
    let loc_rx = LOC_RX.get_or_init(|| {
        Regex::with_flags(
            r"^(?:setting|settings|hamburger|sidebar|menu|drawer|global)$",
            "i",
        )
        .unwrap()
    });
    let pos_rx = POS_RX.get_or_init(|| {
        Regex::with_flags(
            r"(?:설정|setting|config|main|메인|대시보드|dashboard|관리|manager|studio|스튜디오|panel|패널|gui|옵션|option|열기|open)",
            "i",
        )
        .unwrap()
    });
    let neg_rx = NEG_RX.get_or_init(|| {
        Regex::with_flags(
            r"(?:인풋|input|작성|compose|이어가기|continue|확장|expand|전송|send|리롤|reroll|생성|generate|번역|translate)",
            "i",
        )
        .unwrap()
    });

    let score_entry = |u: &PluginUiItem| -> i32 {
        let mut score = 0;
        let kind = u.kind.to_ascii_lowercase();
        let loc = u.location.to_ascii_lowercase();
        if kind == "setting" {
            score += 100;
        } else if kind == "button" && loc_rx.find(&loc).is_some() {
            score += 60;
        } else {
            score += 20;
        }
        if pos_rx.find(&u.name).is_some() {
            score += 25;
        }
        if neg_rx.find(&u.name).is_some() {
            score -= 50;
        }
        score
    };

    let mut best = &items[0];
    let mut best_score = score_entry(best);
    for item in &items[1..] {
        let sc = score_entry(item);
        if sc > best_score {
            best = item;
            best_score = sc;
        }
    }
    Some(best)
}
