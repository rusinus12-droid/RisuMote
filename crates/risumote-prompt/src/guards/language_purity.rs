// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! Language purity (KO/EN leak) guards.

#[allow(unused_imports)]
use super::*;

/// Detects stray Chinese/Hanzi, Japanese kana, or English word leaks inside Korean prose.
pub fn detect_foreign_language_leaks_in_korean_prose(
    text: &str,
    user_text: &str,
    char_name: &str,
    persona_name: &str,
    allowed_terms: &[String],
) -> ForeignLanguageLeaks {
    // A `<bianca-aside>` monologue is still visible Korean prose, so it stays in the leak scan.
    let visible = strip_aux_blocks_from_prose(&crate::ooc::unwrap_bianca_aside_tags(text));
    let re_fenced = Regex::new(r"```[\s\S]*?```").expect("re");
    let re_inline_code = Regex::new(r"`[^`\n]+`").expect("re");
    let re_lbdata = Regex::with_flags(r"\[LBDATA START\][\s\S]*?\[LBDATA END\]", "i").expect("re");
    let re_date_line = Regex::new(r"^\s*\[\s*\d{2}/\d{2}[^\n]*\]\s*$").expect("re");
    let re_cg_line = Regex::new(r"^\s*◈CG[^\n]*$").expect("re");
    let re_clock_line = Regex::new(r"^\s*⏱️[^\n]*$").expect("re");
    let re_heading = Regex::new(r"^\s*#{1,4}\s*(?:Chatindex|응답)[^\n]*$").expect("re");
    let re_tag = Regex::new(r"<[^>]+>").expect("re");
    let re_cbs = Regex::new(r"\{\{[^}]+\}\}").expect("re");
    let re_url = Regex::with_flags(r"https?://\S+", "i").expect("re");

    let s = regex_replace_all(&re_fenced, &visible, " ");
    let s = regex_replace_all(&re_inline_code, &s, " ");
    let s = regex_replace_all(&re_lbdata, &s, " ");
    let s = regex_replace_all(&re_date_line, &s, " ");
    let s = regex_replace_all(&re_cg_line, &s, " ");
    let s = regex_replace_all(&re_clock_line, &s, " ");
    let s = regex_replace_all(&re_heading, &s, " ");
    let s = s
        .split('\n')
        .map(|l| {
            if is_emoji_status_bracket_line(l.trim()) {
                " "
            } else {
                l
            }
        })
        .collect::<Vec<_>>()
        .join("\n");
    let s = regex_replace_all(&re_tag, &s, " ");
    let s = regex_replace_all(&re_cbs, &s, " ");
    let plain = regex_replace_all(&re_url, &s, " ");

    let hangul_count = plain
        .chars()
        .filter(|c| ('\u{AC00}'..='\u{D7A3}').contains(c))
        .count();
    let latin_count = plain.chars().filter(|c| c.is_ascii_alphabetic()).count();
    if hangul_count < 30 || hangul_count <= latin_count * 2 {
        return ForeignLanguageLeaks::default();
    }

    let push_unique = |arr: &mut Vec<String>, seen: &mut BTreeSet<String>, tok: &str| {
        if !tok.is_empty() && seen.insert(tok.to_string()) {
            arr.push(tok.to_string());
        }
    };

    let re_parens = Regex::new(r"\([^)\n]{1,40}\)").expect("re");
    let plain_for_cjk = regex_replace_all(&re_parens, &plain, " ");
    let cjk_re = Regex::new(
        r"[\u4E00-\u9FFF]{2,}|(?<=[가-힣])[\u4E00-\u9FFF]|[\u4E00-\u9FFF](?=[가-힣])|(?<=[가-힣\s])[他她它这那们着过为说让把被的了](?=[가-힣\s,.!?…—])|[\u3040-\u309F\u30A0-\u30FF]+",
    )
    .expect("re");
    let mut cjk_leaks = Vec::new();
    let mut cjk_seen = BTreeSet::new();
    for m in cjk_re.find_iter(&plain_for_cjk) {
        let tok = &plain_for_cjk[m.start()..m.end()];
        if !user_text.contains(tok) {
            push_unique(&mut cjk_leaks, &mut cjk_seen, tok);
        }
    }

    let mut allowed_words: BTreeSet<String> = COMMON_KO_LOAN_ABBREVS
        .iter()
        .map(|s| (*s).to_string())
        .collect();
    let word_re = Regex::new(r"[A-Za-z]{2,}").expect("re");
    for src in [user_text, char_name, persona_name]
        .into_iter()
        .chain(allowed_terms.iter().map(String::as_str))
    {
        for m in word_re.find_iter(src) {
            allowed_words.insert(src[m.start()..m.end()].to_ascii_lowercase());
        }
    }

    let mut english_leaks = Vec::new();
    let mut en_seen = BTreeSet::new();
    let lower_re = Regex::new(
        r"(?<![A-Za-z0-9_]|(?:[A-Za-z0-9_]\.))[a-z]{2,}(?![A-Za-z0-9_]|(?:\.[A-Za-z0-9_]))",
    )
    .expect("re");
    for m in lower_re.find_iter(&plain) {
        let w = &plain[m.start()..m.end()];
        if !allowed_words.contains(w) {
            push_unique(&mut english_leaks, &mut en_seen, w);
        }
    }

    let cap_re = Regex::new(
        r"(?<![A-Za-z0-9_]|(?:[A-Za-z0-9_]\.))[A-Z][a-z]+(?![A-Za-z0-9_]|(?:\.[A-Za-z0-9_]))",
    )
    .expect("re");
    for line in plain.split(['\n', '\r']) {
        if !line.chars().any(|c| ('\u{AC00}'..='\u{D7A3}').contains(&c)) {
            continue;
        }
        for m in cap_re.find_iter(line) {
            let w = &line[m.start()..m.end()];
            if CAPITALIZED_EN_PROSE_LEAKS.contains(&w)
                && !allowed_words.contains(&w.to_ascii_lowercase())
            {
                push_unique(&mut english_leaks, &mut en_seen, w);
            }
        }
    }

    let mut all_leaks = Vec::with_capacity(cjk_leaks.len() + english_leaks.len());
    all_leaks.extend(cjk_leaks.iter().cloned());
    all_leaks.extend(english_leaks.iter().cloned());
    ForeignLanguageLeaks {
        cjk_leaks,
        english_leaks,
        all_leaks,
    }
}

pub fn build_two_pass_foreign_leak_repair_messages(
    draft_text: &str,
    leaks: &[String],
) -> Vec<PromptMessage> {
    let preview = leaks
        .iter()
        .take(12)
        .cloned()
        .collect::<Vec<_>>()
        .join(", ");
    vec![
        PromptMessage::new(
            "system",
            [
                "[SURGICAL LANGUAGE-PURITY REPAIR — KOREAN PROSE ONLY]".to_string(),
                format!("The completed draft below accidentally leaked stray foreign words/characters into Korean prose ({preview})."),
                "Replace ONLY those leaked foreign/Chinese/Japanese/English words or phrases in narration and spoken dialogue with natural, idiomatic Korean matching the surrounding sentence and speaker voice.".to_string(),
                "STRICT PRESERVATION RULES:".to_string(),
                "- Preserve EVERY non-prose markup tag, inline asset/visual directive, `<statusdata>...</statusdata>` block, trailing status block/line, and HTML comment packet verbatim in its exact position.".to_string(),
                "- Preserve plot events, paragraph breaks, character voices, and valid parenthetical Hanja glosses like `대인(大人)`.".to_string(),
                "- Keep any `<bianca-aside>` desk-monologue block in place with both tags on their own lines; repair leaks inside it without straightening its deliberately twisted logic.".to_string(),
                "- Output ONLY the repaired full response with zero commentary.".to_string(),
            ]
            .join("\n"),
        ),
        PromptMessage::new("user", draft_text),
    ]
}

/// Resolves an image/media asset token with exact, case-insensitive, whitespace-collapsed,
/// and hallucinated trailing stage digit (` 1`..` 4`) fallback lookup.
pub fn lookup_asset_token_with_fallback<F>(raw_token: &str, mut lookup_fn: F) -> String
where
    F: FnMut(&str) -> Option<String>,
{
    let tok = raw_token.trim();
    if tok.is_empty() {
        return String::new();
    }
    let ext_re = Regex::with_flags(MEDIA_EXT_PATTERN, "i").expect("re");
    let lower = tok.to_lowercase();
    let ext_str = ext_re
        .find(&lower)
        .map(|m| lower[m.start()..m.end()].to_string())
        .unwrap_or_default();
    let no_ext = regex_replace_all(&ext_re, &lower, "");

    let mut try_keys = |keys: &[&str]| -> String {
        for k in keys {
            if k.is_empty() {
                continue;
            }
            if let Some(hit) = lookup_fn(k) {
                if !hit.is_empty() {
                    return hit;
                }
            }
        }
        String::new()
    };

    let exact_hit = try_keys(&[tok, &lower, &no_ext]);
    if !exact_hit.is_empty() {
        return exact_hit;
    }

    let ws_re = Regex::new(r"\s+").expect("re");
    let collapsed = regex_replace_all(&ws_re, &lower, " ").trim().to_string();
    let collapsed_no_ext = regex_replace_all(&ext_re, &collapsed, "");
    if collapsed != lower {
        let hit = try_keys(&[&collapsed, &collapsed_no_ext]);
        if !hit.is_empty() {
            return hit;
        }
    }

    let stage_re = Regex::new(r"\s+[1-4]$").expect("re");
    if stage_re.find(&collapsed_no_ext).is_some() {
        let stripped_no_ext = regex_replace_all(&stage_re, &collapsed_no_ext, "")
            .trim()
            .to_string();
        if !stripped_no_ext.is_empty() {
            let stripped_with_ext = if ext_str.is_empty() {
                stripped_no_ext.clone()
            } else {
                format!("{stripped_no_ext}{ext_str}")
            };
            let hit = try_keys(&[&stripped_with_ext, &stripped_no_ext]);
            if !hit.is_empty() {
                return hit;
            }
        }
    }

    String::new()
}
