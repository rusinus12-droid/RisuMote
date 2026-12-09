// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! Repetition pattern guard built from history.

#[allow(unused_imports)]
use super::*;

/// Evaluates the last up to 3 assistant turns in `messages` for repeated opening cadences,
/// reused sentences, and tight body-part reaction loops, emitting a `[Pattern Guard]` prompt
/// block only when the repetition score reaches `>= 4`.
pub fn build_pattern_guard_from_history(messages: &[ChatHistoryMessage]) -> PatternGuardResult {
    let tag_re = Regex::new(r"<[^>\n]+>").expect("re");
    let raw_ai_messages: Vec<String> = messages
        .iter()
        .filter(|m| {
            if m.disabled || m.is_comment {
                return false;
            }
            let r = m.role.trim().to_ascii_lowercase();
            if r == "user" || r == "system" || r == "developer" {
                return false;
            }
            r.is_empty()
                || matches!(
                    r.as_str(),
                    "assistant" | "ai" | "model" | "bot" | "char" | "character"
                )
        })
        .filter(|m| !is_ooc_assistant_message(m.body_raw()))
        .rev()
        .take(3)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .map(|m| m.body_raw().to_string())
        .collect();

    let mut counting_turn_hits = 0usize;
    let mut latest_turn_counting_hits = 0usize;
    let mut all_counting_snippets: Vec<String> = Vec::new();
    for (idx, raw) in raw_ai_messages.iter().enumerate() {
        let hits = detect_counting_habit_cliches(raw);
        if !hits.is_empty() {
            counting_turn_hits += 1;
            for h in &hits {
                if !all_counting_snippets.contains(h) && all_counting_snippets.len() < 2 {
                    all_counting_snippets.push(h.clone());
                }
            }
        }
        if idx + 1 == raw_ai_messages.len() {
            latest_turn_counting_hits = hits.len();
        }
    }
    let counting_carryover_flagged = counting_turn_hits >= 2 || latest_turn_counting_hits >= 2;

    let ai_messages: Vec<String> = raw_ai_messages
        .iter()
        .map(|raw| {
            let stripped = strip_aux_blocks_from_prose(raw);
            let no_tags = regex_replace_all(&tag_re, &stripped, " ");
            normalize_spaces(&no_tags)
        })
        .filter(|s| !s.is_empty())
        .collect();

    if ai_messages.len() < 2 && !counting_carryover_flagged {
        return PatternGuardResult::default();
    }

    let openings: Vec<String> = ai_messages
        .iter()
        .filter_map(|text| {
            let words: Vec<&str> = text.split_whitespace().collect();
            if words.len() >= 4 {
                Some(words[..words.len().min(8)].join(" ").to_lowercase())
            } else if text.chars().count() >= 20 {
                // Spaceless CJK/Japanese fallback: first clause or 24 chars
                let first_clause = text
                    .split(['。', '！', '？', '、', '.', '!', '?'])
                    .next()
                    .unwrap_or(text)
                    .trim();
                if first_clause.chars().count() >= 10 {
                    Some(truncate_chars(first_clause, 24).to_lowercase())
                } else {
                    None
                }
            } else {
                None
            }
        })
        .collect();

    let mut repeated_openings: Vec<String> = Vec::new();
    for (idx, op) in openings.iter().enumerate() {
        if openings[..idx].contains(op) && !repeated_openings.contains(op) {
            repeated_openings.push(op.clone());
        }
    }

    let sent_split_re = Regex::new(r"([.!?。！？…]+)(?:\s+|\n+)").expect("re");
    let mut sentence_pool: Vec<String> = Vec::new();
    for text in &ai_messages {
        let mut with_breaks = String::with_capacity(text.len() + 16);
        let mut last = 0usize;
        for m in sent_split_re.find_iter(text) {
            with_breaks.push_str(&text[last..m.start()]);
            if let Some(punc) = m.group(1) {
                with_breaks.push_str(&text[punc]);
            }
            with_breaks.push('\n');
            last = m.end();
        }
        with_breaks.push_str(&text[last..]);
        for line in with_breaks.split('\n') {
            let tr = line.trim();
            let char_len = tr.chars().count();
            if (18..=140).contains(&char_len) {
                sentence_pool.push(tr.to_lowercase());
            }
        }
    }

    let mut repeated_sentences: Vec<String> = Vec::new();
    for (idx, sent) in sentence_pool.iter().enumerate() {
        if sentence_pool[..idx].contains(sent) && !repeated_sentences.contains(sent) {
            repeated_sentences.push(sent.clone());
            if repeated_sentences.len() >= 3 {
                break;
            }
        }
    }

    let reaction_re = Regex::with_flags(
        r"(숨|눈|입술|시선|손끝|breath|eyes|lips|gaze|shoulder|fingers|息|目|唇|視線|指先)",
        "i",
    )
    .expect("re");
    let mut flagged_cliches = Vec::new();
    if !repeated_openings.is_empty() {
        flagged_cliches.push("same opening cadence".to_string());
    }
    if !repeated_sentences.is_empty() {
        flagged_cliches.push("reused sentence pattern".to_string());
    }
    if ai_messages.len() >= 2
        && ai_messages
            .iter()
            .all(|t| reaction_re.find_iter(t).count() >= 2)
    {
        flagged_cliches.push("tight reaction loop".to_string());
    }
    if counting_carryover_flagged {
        flagged_cliches.push("repetitive counting-habit cliche".to_string());
    }

    let score = (repeated_openings.len() * 3
        + repeated_sentences.len() * 2
        + usize::from(flagged_cliches.len() > 2)
        + usize::from(counting_carryover_flagged) * 4)
        .min(10);

    if score < 4 {
        return PatternGuardResult {
            prompt: String::new(),
            score,
            flagged_cliches,
            banned_phrases: Vec::new(),
            variation_hint: String::new(),
        };
    }

    let mut banned_phrases: Vec<String> = Vec::new();
    for raw in &all_counting_snippets {
        let clipped = truncate_chars(raw, 80).to_string();
        if !clipped.is_empty() && !banned_phrases.contains(&clipped) {
            banned_phrases.push(clipped);
        }
    }
    for raw in repeated_openings.iter().chain(repeated_sentences.iter()) {
        let clipped = truncate_chars(raw, 80).to_string();
        if !clipped.is_empty() && !banned_phrases.contains(&clipped) {
            banned_phrases.push(clipped);
            if banned_phrases.len() >= 4 {
                break;
            }
        }
    }

    let variation_hint = if counting_carryover_flagged {
        "Break any prior-turn counting-habit carryover immediately: stop having characters count numbers, seconds, breaths, steps, or objects in prose or HUD, and express tension or focus through varied posture, gaze, silence, or surroundings."
    } else if !repeated_openings.is_empty() {
        "Vary sentence openings and let reactions manifest through different sensory channels or actions."
    } else {
        "Break the current prose loop with a different sentence rhythm, reaction order, or descriptive focus."
    }
    .to_string();

    let cliches_line = if flagged_cliches.is_empty() {
        "flagged_cliches: none".to_string()
    } else {
        format!("flagged_cliches: {}", flagged_cliches.join("; "))
    };
    let banned_line = if banned_phrases.is_empty() {
        "avoid_repeating: none".to_string()
    } else {
        format!("avoid_repeating: {}", banned_phrases.join(" | "))
    };
    let prompt = [
        "[Pattern Guard]".to_string(),
        format!("expression_repetition: {score}/10"),
        cliches_line,
        banned_line,
        format!("variation_hint: {variation_hint}"),
        "Keep this as style variation guidance only. Do not override current user intent, canon, character voice, or explicit instructions.".to_string(),
    ]
    .join("\n");

    PatternGuardResult {
        prompt,
        score,
        flagged_cliches,
        banned_phrases,
        variation_hint,
    }
}
