// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! Model output sanitization.

#[allow(unused_imports)]
use super::*;

pub(crate) fn split_leading_closed_reasoning_prefix(text: &str) -> (&str, &str) {
    let re = Regex::with_flags(
        r"^(?:\s*<(?:thinking|thoughts?|think|reasoning)\b[^>]*>[\s\S]*?</(?:thinking|thoughts?|think|reasoning)>\s*)+",
        "i",
    )
    .expect("re");
    if let Some(m) = re.find(text) {
        if m.start() == 0 {
            return (&text[..m.end()], &text[m.end()..]);
        }
    }
    ("", text)
}

pub(crate) fn normalize_dialogue_shadow_line(value: &str) -> String {
    let trim_chars = [
        '>', '-', '*', ' ', '\t', '\r', '\n', '"', '\'', '`', '“', '”', '‘', '’', '「', '」', '『',
        '』',
    ];
    let s1 = value.trim_matches(|c: char| trim_chars.contains(&c));
    if s1.is_empty() {
        return String::new();
    }
    let role_prefix_re =
        Regex::with_flags(r"^(?:user|you|human|사용자|유저|나)\s*[:：]\s*", "i").expect("re");
    let s2 = if let Some(m) = role_prefix_re.find(s1) {
        if m.start() == 0 {
            &s1[m.end()..]
        } else {
            s1
        }
    } else {
        s1
    };
    let s3 = s2.trim_matches(|c: char| trim_chars.contains(&c));
    normalize_spaces(s3).to_lowercase()
}

/// Deterministically strips leading lines (within the first 3 lines of visible output)
/// that parrot the current user turn verbatim (`User: ...` or quoted/unquoted line echo),
/// while preserving any leading `<thinking>...</thinking>` block and `<ooc>` replies.
pub fn strip_leading_dialogue_shadow(response_text: &str, user_text: &str) -> ShadowSanitizeResult {
    let unmodified = || ShadowSanitizeResult {
        text: response_text.to_string(),
        removed_chars: 0,
        removed_lines: 0,
    };
    let user_trimmed = user_text.trim();
    if response_text.is_empty()
        || user_trimmed.chars().count() < 4
        || is_ooc_assistant_message(response_text)
    {
        return unmodified();
    }
    let user_norm = normalize_dialogue_shadow_line(user_trimmed);
    if user_norm.is_empty() {
        return unmodified();
    }
    let user_line_norms: Vec<String> = user_trimmed
        .lines()
        .map(normalize_dialogue_shadow_line)
        .filter(|s| !s.is_empty())
        .collect();

    let (reasoning_prefix, visible_body) = split_leading_closed_reasoning_prefix(response_text);
    if visible_body.trim().is_empty() {
        return unmodified();
    }

    let lines: Vec<&str> = visible_body.split('\n').collect();
    let mut idx = 0usize;
    let mut inspected = 0usize;
    let mut matched_shadow = false;
    let mut multi_cursor = 0usize;

    while idx < lines.len() && inspected < 3 {
        let candidate = lines[idx].trim_end_matches('\r').trim();
        if candidate.is_empty() {
            idx += 1;
            inspected += 1;
            continue;
        }
        let cand_norm = normalize_dialogue_shadow_line(candidate);
        if cand_norm == user_norm {
            matched_shadow = true;
            idx += 1;
            inspected += 1;
            continue;
        }
        if user_line_norms.len() >= 2
            && user_line_norms.len() <= 3
            && multi_cursor < user_line_norms.len()
            && cand_norm == user_line_norms[multi_cursor]
        {
            multi_cursor += 1;
            idx += 1;
            inspected += 1;
            if multi_cursor == user_line_norms.len() {
                matched_shadow = true;
            }
            continue;
        }
        break;
    }

    if !matched_shadow || idx == 0 {
        return unmodified();
    }

    while idx < lines.len() && lines[idx].trim_end_matches('\r').trim().is_empty() {
        idx += 1;
    }

    let remaining_visible = lines[idx..].join("\n");
    let trimmed_visible = remaining_visible.trim();
    if trimmed_visible.is_empty() || strip_aux_blocks_from_prose(trimmed_visible).is_empty() {
        return unmodified();
    }

    let rebuilt = if reasoning_prefix.is_empty() {
        trimmed_visible.to_string()
    } else {
        format!(
            "{}{trimmed_visible}",
            reasoning_prefix.trim_end_matches([' ', '\t'])
        )
    };
    let removed_chars = response_text
        .chars()
        .count()
        .saturating_sub(rebuilt.chars().count());
    ShadowSanitizeResult {
        text: rebuilt,
        removed_chars,
        removed_lines: idx,
    }
}

pub(crate) fn normalize_counter_spacing_plain_segment(seg: &str) -> String {
    if seg.is_empty() {
        return String::new();
    }
    let counter_re = Regex::new(
        r#"(\d+)[ \t]+(번째|번|회차|차례|회|개|명|시|분)(?=$|[\s.,!?…~;:'"”’)\]}]|(?:이|가|은|는|을|를|의|에|에서|으로|로|과|와|도|만|부터|까지|마다|씩|쯤|정도|가량|간|동안|뒤|후|전|만에|째|차|뿐|이나|나|이라도|라도|이며|며|이고|고)(?=$|[\s.,!?…~;:'"”’)\]}]))"#,
    )
    .expect("re");
    let ordinal_re = Regex::new(
        r#"(^|[^가-힣A-Za-z0-9])(?:제[ \t]+(\d+)[ \t]*(화|장|권|막)|제(\d+)[ \t]+(화|장|권|막))(?=$|[\s.,!?…~;:'"”’)\]}]|(?:이|가|은|는|을|를|의|에|에서|으로|로|과|와|도|만|부터|까지|째|차)(?=$|[\s.,!?…~;:'"”’)\]}]))"#,
    )
    .expect("re");

    let mut pass1 = String::with_capacity(seg.len());
    let mut last = 0usize;
    for m in counter_re.find_iter(seg) {
        pass1.push_str(&seg[last..m.start()]);
        pass1.push_str(m.group(1).map_or("", |r| &seg[r]));
        pass1.push_str(m.group(2).map_or("", |r| &seg[r]));
        last = m.end();
    }
    pass1.push_str(&seg[last..]);

    let mut pass2 = String::with_capacity(pass1.len());
    let mut last2 = 0usize;
    for m in ordinal_re.find_iter(&pass1) {
        pass2.push_str(&pass1[last2..m.start()]);
        pass2.push_str(m.group(1).map_or("", |r| &pass1[r]));
        let num = m.group(2).or_else(|| m.group(4)).map_or("", |r| &pass1[r]);
        let unit = m.group(3).or_else(|| m.group(5)).map_or("", |r| &pass1[r]);
        pass2.push('제');
        pass2.push_str(num);
        pass2.push_str(unit);
        last2 = m.end();
    }
    pass2.push_str(&pass1[last2..]);
    pass2
}

/// Normalizes erroneous spaces in Korean numeral-counter expressions (`1 번째` -> `1번째`,
/// `3 분` -> `3분`, `제 3 장` -> `제3장`) while leaving `<thinking>`, `<ooc>`, HTML/asset tags,
/// CBS macros, and trailing external memory packets untouched.
pub fn normalize_after_request_counter_spacing(text: &str) -> String {
    if text.is_empty() || is_ooc_assistant_message(text) {
        return text.to_string();
    }
    let (reasoning_prefix, after_reasoning) = split_leading_closed_reasoning_prefix(text);
    let re_packet = Regex::with_flags(
        r"\n*\s*(?:(?:<!--\s*)?HAYAKU_STATE_PACKET_START(?:\s*-->)?|(?:<!--\s*)?LOKI_MEMORY_LEDGER_START|(?:```[a-z0-9_-]*\s*)?<!--\s*ARAYA_PKT\b)[\s\S]*$",
        "i",
    )
    .expect("re");
    let (body, packet_tail) = if let Some(m) = re_packet.find(after_reasoning) {
        (&after_reasoning[..m.start()], &after_reasoning[m.start()..])
    } else {
        (after_reasoning, "")
    };

    let protected_re = Regex::new(r"<[^>\n]+>|\{\{[^}\n]+\}\}").expect("re");
    let mut out = String::with_capacity(text.len());
    out.push_str(reasoning_prefix);
    let mut last = 0usize;
    for m in protected_re.find_iter(body) {
        out.push_str(&normalize_counter_spacing_plain_segment(
            &body[last..m.start()],
        ));
        out.push_str(&body[m.start()..m.end()]);
        last = m.end();
    }
    out.push_str(&normalize_counter_spacing_plain_segment(&body[last..]));
    out.push_str(packet_tail);
    out
}

/// Strips untagged Chain-of-Thought headers, orphan closing `</thinking>` prefixes, and
/// anchor-bounded English meta-planning preambles leaked outside `<thinking>` tags,
/// preserving legitimate closed `<thinking>...</thinking>` blocks and `<ooc>` replies.
pub fn strip_visible_reasoning_leak(text: &str) -> String {
    if text.is_empty() || is_ooc_assistant_message(text) {
        return text.to_string();
    }
    let (reasoning_prefix, remainder) = split_leading_closed_reasoning_prefix(text);
    if remainder.is_empty() {
        return text.to_string();
    }
    let mut clean = remainder.to_string();

    // 1) Orphan closing </thinking> / </Thoughts> / </think> without a matching open tag before it
    let orphan_close_re =
        Regex::with_flags(r"</(?:thinking|thoughts?|think)>\s*", "i").expect("re");
    let any_open_re = Regex::with_flags(r"<(?:thinking|thoughts?|think)\b", "i").expect("re");
    if let Some(cm) = orphan_close_re.find(&clean) {
        if cm.start() <= 12_000 && any_open_re.find(&clean[..cm.start()]).is_none() {
            let after_close = clean[cm.end()..].trim_start();
            if !after_close.is_empty() && !strip_aux_blocks_from_prose(after_close).is_empty() {
                clean = after_close.to_string();
            }
        }
    }

    // 2) Bare CoT header line at the top of visible output
    let bare_header_re = Regex::with_flags(
        r"^\s*(?:생각의\s*사슬|chain\s+of\s+thought|thinking\s+process|internal\s+reasoning)\s*:?\s*(?:\r?\n)+",
        "i",
    )
    .expect("re");
    if let Some(hm) = bare_header_re.find(&clean) {
        if hm.start() == 0 {
            let after_hdr = &clean[hm.end()..];
            if !strip_aux_blocks_from_prose(after_hdr).is_empty() {
                clean = after_hdr.to_string();
            }
        }
    }

    // 3) Anchor-bounded English / procedural planning leak
    let anchor_re = Regex::with_flags(
        r"(?:^|\n)(#\s*(?:Final\s+)?Response\b[^\n]*|##\s*Volume\b|\[\s*(?:Name|Customer Name|Client Name|Customer Age|Client Age)\s*:)",
        "i",
    )
    .expect("re");
    let anchor_match = anchor_re.find(&clean);
    let leading_end = if let Some(ref am) = anchor_match {
        am.start()
    } else {
        let mut b = clean.len().min(2400);
        while b > 0 && !clean.is_char_boundary(b) {
            b -= 1;
        }
        b
    };
    let leading_slice = &clean[..leading_end];
    let planning_leak_re = Regex::with_flags(
        r"(?:^|\n)\s*(?:The user wants me to|Let me analyze|Let me plan\s*:|Key requirements\s*:|Structure\s*:|Current state\s*:|I need to\s*:|Since this is Volume|Since the user input\b|Wait,\s+I need to|Wait,\s*the user\b|Let me begin\.?|(?:1\.\s*)?SHADOW\s+(?:PLAN|DRAFT)\b)",
        "i",
    )
    .expect("re");

    if planning_leak_re.find(leading_slice).is_some() {
        if let Some(am) = anchor_match {
            if am.start() > 0 {
                let mut sliced = clean[am.start()..].trim_start();
                let response_hdr_re =
                    Regex::with_flags(r"^#\s*(?:Final\s+)?Response\b[^\n]*\r?\n+", "i")
                        .expect("re");
                if let Some(rm) = response_hdr_re.find(sliced) {
                    if rm.start() == 0
                        && !strip_aux_blocks_from_prose(&sliced[rm.end()..]).is_empty()
                    {
                        sliced = sliced[rm.end()..].trim_start();
                    }
                }
                if !strip_aux_blocks_from_prose(sliced).is_empty() {
                    clean = sliced.to_string();
                }
            }
        } else {
            let begin_re =
                Regex::with_flags(r"(?:^|\n)[ \t]*Let me begin\.?[ \t]*\r?\n+", "i").expect("re");
            if let Some(bm) = begin_re.find(leading_slice) {
                let sliced = clean[bm.end()..].trim_start();
                if !strip_aux_blocks_from_prose(sliced).is_empty() {
                    clean = sliced.to_string();
                }
            }
        }
    }

    if clean == remainder {
        return text.to_string();
    }
    if reasoning_prefix.is_empty() {
        clean
    } else {
        format!("{}{clean}", reasoning_prefix.trim_end_matches([' ', '\t']))
    }
}

/// Detects assistant responses whose visible content consists of leaked English meta-planning
/// checklists or untagged reasoning directives rather than in-scene narrative prose.
pub fn is_narrative_meta_planning_response(text: &str) -> bool {
    let raw = text.trim();
    if raw.is_empty() || is_ooc_assistant_message(raw) {
        return false;
    }
    let without_reasoning = strip_thoughts_and_reasoning_blocks(raw);
    let visible = strip_aux_blocks_from_prose(&without_reasoning);
    if visible.is_empty() {
        return false;
    }

    let direct_tripwires = [
        r"^the user input is empty or minimal\b",
        r"^i need to continue the scene automatically\b",
        r"^you are libra director\b",
        r"^(?:1\.\s*)?shadow\s+(?:plan|draft)\s*:",
    ];
    for pat in direct_tripwires {
        if Regex::with_flags(pat, "i")
            .expect("re")
            .find(&visible)
            .is_some()
        {
            return true;
        }
    }

    let scored_markers = [
        r"(?:^|\n)\s*current state\s*:",
        r"(?:^|\n)\s*i need to\s*:",
        r"(?:^|\n)\s*let me plan\s*:",
        r"(?:^|\n)\s*since the user input\b",
        r"(?:^|\n)\s*wait,\s*the user\b",
        r"(?:^|\n)\s*format\s*:",
        r"\brespond only as json\b",
        r"\boutput plain text only\b",
        r"\bi should carefully follow\b",
        r"\bi should proceed\b",
        r"(?:^|\n)\s*the user wants me to\b",
        r"(?:^|\n)\s*let me analyze\b",
    ];
    let normalized = visible.replace('\r', "");
    let marker_score = scored_markers
        .iter()
        .filter(|pat| {
            Regex::with_flags(pat, "i")
                .expect("re")
                .find(&normalized)
                .is_some()
        })
        .count();
    if marker_score >= 3 {
        return true;
    }
    let bullet_lines = normalized
        .lines()
        .map(str::trim)
        .filter(|l| l.starts_with("- ") || l.starts_with("* "))
        .count();
    marker_score >= 2 && bullet_lines >= 2 && normalized.chars().count() >= 180
}

/// Maps `fn_plain` across plain narrative prose segments while preserving leading closed
/// `<thinking>` blocks, `<ooc>` replies, `<statusdata>...</statusdata>`, HTML/asset tags,
/// `{{...}}` CBS macros, fenced code blocks, and trailing external memory packets.
pub(crate) fn map_unprotected_narrative_segments<F>(text: &str, mut fn_plain: F) -> String
where
    F: FnMut(&str) -> String,
{
    if text.is_empty() || is_ooc_assistant_message(text) {
        return text.to_string();
    }
    let (reasoning_prefix, after_reasoning) = split_leading_closed_reasoning_prefix(text);
    let re_packet = Regex::with_flags(
        r"\n*\s*(?:(?:<!--\s*)?HAYAKU_STATE_PACKET_START(?:\s*-->)?|(?:<!--\s*)?LOKI_MEMORY_LEDGER_START|(?:```[a-z0-9_-]*\s*)?<!--\s*ARAYA_PKT\b)[\s\S]*$",
        "i",
    )
    .expect("re");
    let (body, packet_tail) = if let Some(m) = re_packet.find(after_reasoning) {
        (&after_reasoning[..m.start()], &after_reasoning[m.start()..])
    } else {
        (after_reasoning, "")
    };

    let protected_re = Regex::with_flags(
        r"```[\s\S]*?```|<statusdata\b[^>]*>[\s\S]*?(?:</statusdata>|$)|<[^>\n]+>|\{\{[^}\n]+\}\}|https?://[^\s<>)\]]+",
        "i",
    )
    .expect("re");

    let mut out = String::with_capacity(text.len());
    out.push_str(reasoning_prefix);
    let mut last = 0usize;
    for m in protected_re.find_iter(body) {
        out.push_str(&fn_plain(&body[last..m.start()]));
        out.push_str(&body[m.start()..m.end()]);
        last = m.end();
    }
    out.push_str(&fn_plain(&body[last..]));
    out.push_str(packet_tail);
    out
}

/// Deterministically fixes Hangul final-consonant (batchim) particle mismatches attached to known
/// character/persona names (e.g., `서윤가` -> `서윤이`, `서윤는` -> `서윤은`, `보미은` -> `보미는`).
pub fn normalize_korean_entity_particles(text: &str, entity_names: &[&str]) -> String {
    if text.is_empty() || entity_names.is_empty() || is_ooc_assistant_message(text) {
        return text.to_string();
    }
    let mut candidates: Vec<String> = Vec::new();
    for raw in entity_names {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        candidates.push(trimmed.to_string());
        for sep in [',', '—', '–', '/', '|', '('] {
            if let Some((head, _)) = trimmed.split_once(sep) {
                let h = head.trim();
                if h.chars().count() >= 2 {
                    candidates.push(h.to_string());
                }
            }
        }
        if let Some((head, _)) = trimmed.split_once(" - ") {
            let h = head.trim();
            if h.chars().count() >= 2 {
                candidates.push(h.to_string());
            }
        }
    }
    let mut specs: Vec<(String, bool)> = Vec::new();
    for trimmed in candidates {
        let char_len = trimmed.chars().count();
        if !(1..=32).contains(&char_len) {
            continue;
        }
        let Some(last_ch) = trimmed.chars().last() else {
            continue;
        };
        let code = last_ch as u32;
        if !(0xAC00..=0xD7A3).contains(&code) {
            continue;
        }
        let has_batchim = !(code - 0xAC00).is_multiple_of(28);
        if !specs.iter().any(|(n, _)| n == &trimmed) {
            specs.push((trimmed, has_batchim));
        }
    }
    if specs.is_empty() {
        return text.to_string();
    }
    specs.sort_by_key(|a| std::cmp::Reverse(a.0.len()));

    let compiled: Vec<(String, bool, Regex)> = specs
        .into_iter()
        .filter_map(|(name, has_batchim)| {
            let escaped = escape_regexp_str(&name);
            let pat = if has_batchim {
                format!(
                    r#"(^|[^가-힣A-Za-z0-9_]){escaped}(가|는|를|와|야|랑)(?=$|[\s.,!?…~;:'"”’」』)\]}}])"#
                )
            } else {
                format!(
                    r#"(^|[^가-힣A-Za-z0-9_]){escaped}(이랑|이|은|을|과|아)(?=$|[\s.,!?…~;:'"”’」』)\]}}])"#
                )
            };
            Regex::new(&pat).ok().map(|re| (name, has_batchim, re))
        })
        .collect();
    if compiled.is_empty() {
        return text.to_string();
    }

    map_unprotected_narrative_segments(text, |seg| {
        if !seg.chars().any(|c| ('\u{AC00}'..='\u{D7A3}').contains(&c)) {
            return seg.to_string();
        }
        let mut cur = seg.to_string();
        for (name, has_batchim, re) in &compiled {
            if !cur.contains(name.as_str()) {
                continue;
            }
            let mut next = String::with_capacity(cur.len() + 8);
            let mut last = 0usize;
            for m in re.find_iter(&cur) {
                next.push_str(&cur[last..m.start()]);
                if let Some(prefix) = m.group(1) {
                    next.push_str(&cur[prefix]);
                }
                next.push_str(name);
                let wrong_p = m.group(2).map_or("", |r| &cur[r]);
                let fixed_p = if *has_batchim {
                    match wrong_p {
                        "가" => "이",
                        "는" => "은",
                        "를" => "을",
                        "와" => "과",
                        "야" => "아",
                        "랑" => "이랑",
                        _ => wrong_p,
                    }
                } else {
                    match wrong_p {
                        "이" => "가",
                        "은" => "는",
                        "을" => "를",
                        "과" => "와",
                        "아" => "야",
                        "이랑" => "랑",
                        _ => wrong_p,
                    }
                };
                next.push_str(fixed_p);
                last = m.end();
            }
            if last > 0 {
                next.push_str(&cur[last..]);
                cur = next;
            }
        }
        cur
    })
}

pub(crate) fn preserves_protected_term_counts(before: &str, after: &str, terms: &[String]) -> bool {
    for term in terms {
        if term.chars().count() < 2 {
            continue;
        }
        let before_count = before.matches(term.as_str()).count();
        if before_count > 0 && after.matches(term.as_str()).count() < before_count {
            return false;
        }
    }
    true
}

pub(crate) fn apply_limited_regex_spacing(
    input: &str,
    re: &Regex,
    max_repairs: usize,
    repair_count: &mut usize,
    join_fn: impl Fn(&str, &regex_parts::MatchSlice<'_>) -> String,
) -> String {
    if *repair_count >= max_repairs {
        return input.to_string();
    }
    let mut out = String::with_capacity(input.len() + 8);
    let mut last = 0usize;
    for m in re.find_iter(input) {
        if *repair_count >= max_repairs {
            break;
        }
        out.push_str(&input[last..m.start()]);
        let slice = regex_parts::MatchSlice { text: input, m: &m };
        let replaced = join_fn(input, &slice);
        if replaced != input[m.start()..m.end()] {
            *repair_count += 1;
        }
        out.push_str(&replaced);
        last = m.end();
    }
    if last == 0 {
        return input.to_string();
    }
    out.push_str(&input[last..]);
    out
}

pub(crate) mod regex_parts {
    pub struct MatchSlice<'a> {
        pub text: &'a str,
        pub m: &'a regress::Match,
    }
    impl<'a> MatchSlice<'a> {
        pub fn g(&self, idx: usize) -> &'a str {
            self.m.group(idx).map_or("", |r| &self.text[r])
        }
    }
}

/// Deterministically repairs collapsed Hangul spacing (missing space after sentence-final
/// punctuation between Hangul syllables, joined terminal verb + connector/pronoun, joined
/// negative auxiliary verbs) while rolling back any segment edit that splits a protected term.
pub fn repair_korean_narrative_spacing(text: &str, protected_terms: &[&str]) -> String {
    if text.is_empty()
        || is_ooc_assistant_message(text)
        || !text.chars().any(|c| ('\u{AC00}'..='\u{D7A3}').contains(&c))
    {
        return text.to_string();
    }
    let mut clean_terms: Vec<String> = protected_terms
        .iter()
        .map(|t| t.trim())
        .filter(|t| {
            let len = t.chars().count();
            (2..=64).contains(&len)
        })
        .map(str::to_string)
        .collect();
    clean_terms.sort_by_key(|a| std::cmp::Reverse(a.len()));
    clean_terms.dedup();

    let punct_join_re =
        Regex::new(r"([가-힣])(\.(?!\.)|[!?。！？]+)([가-힣])").expect("punct_join_re");
    let term_join_re = Regex::new(
        r#"(했다|말했다|보았다|봤다|들었다|느꼈다|알았다|생각했다|바라보았다|바라봤다|웃었다|울었다|멈췄다|멈추었다|들어갔다|나갔다|돌아섰다|되었다|있었다|없었다|숨겼다|침묵했다|깨달았다|드러냈다)(그리고|그러나|하지만|그런데|그러므로|그래서|그러자|그러면서|한편|결국|마침내|오히려|다만|그는|그녀는|나는|우리는|그가|그녀가|내가|우리가|그를|그녀를|나를)(?=$|[\s.,!?…~;:'"”’」』)\]}]|[가-힣])"#,
    )
    .expect("term_join_re");
    let clause_pronoun_re = Regex::new(
        r#"([가-힣]{2,16}(?:했고|였고|었고|았고|지만|는데|면서))(그는|그녀는|나는|우리는|그가|그녀가|내가|우리가|그를|그녀를|나를)(?=$|[\s.,!?…~;:'"”’」』)\]}])"#,
    )
    .expect("clause_pronoun_re");
    let conn_pronoun_re = Regex::new(
        r#"(^|[\s.,!?…~"“'‘「『(\[{])(그리고|그러나|하지만|그런데|그러므로|그래서|그러자|그러면서|결국|마침내)(그는|그녀는|나는|우리는|그가|그녀가|내가|우리가|그를|그녀를|나를)(?=$|[\s.,!?…~;:'"”’」』)\]}])"#,
    )
    .expect("conn_pronoun_re");
    let neg_aux_re = Regex::new(
        r#"(멈추지|하지|가지|오지|믿지|보지|듣지|말하지|의심하지|피하지|숨기지|드러내지|움직이지|대답하지)(않았다|않는다|않았고|않았지만|않은|못했다|못한다|못했고|못했지만)(?=$|[\s.,!?…~;:'"”’」』)\]}])"#,
    )
    .expect("neg_aux_re");

    const MAX_REPAIRS_PER_SEGMENT: usize = 16;

    map_unprotected_narrative_segments(text, |seg| {
        if !seg.chars().any(|c| ('\u{AC00}'..='\u{D7A3}').contains(&c)) {
            return seg.to_string();
        }
        let mut count = 0usize;
        let mut cur = apply_limited_regex_spacing(
            seg,
            &punct_join_re,
            MAX_REPAIRS_PER_SEGMENT,
            &mut count,
            |_, s| format!("{}{} {}", s.g(1), s.g(2), s.g(3)),
        );
        cur = apply_limited_regex_spacing(
            &cur,
            &term_join_re,
            MAX_REPAIRS_PER_SEGMENT,
            &mut count,
            |_, s| format!("{} {}", s.g(1), s.g(2)),
        );
        cur = apply_limited_regex_spacing(
            &cur,
            &clause_pronoun_re,
            MAX_REPAIRS_PER_SEGMENT,
            &mut count,
            |_, s| format!("{} {}", s.g(1), s.g(2)),
        );
        cur = apply_limited_regex_spacing(
            &cur,
            &conn_pronoun_re,
            MAX_REPAIRS_PER_SEGMENT,
            &mut count,
            |_, s| format!("{}{} {}", s.g(1), s.g(2), s.g(3)),
        );
        cur = apply_limited_regex_spacing(
            &cur,
            &neg_aux_re,
            MAX_REPAIRS_PER_SEGMENT,
            &mut count,
            |_, s| format!("{} {}", s.g(1), s.g(2)),
        );

        if cur == seg {
            return cur;
        }
        if !preserves_protected_term_counts(seg, &cur, &clean_terms) {
            return seg.to_string();
        }
        cur
    })
}

/// Strips raw `[[비밀 ...]]...[[/비밀]]` / `[[공개 ...]]` (`[[secret]]` / `[[reveal]]`) markup wrappers
/// if an assistant accidentally echoes them into visible prose.
pub fn redact_visible_secret_markup(text: &str) -> String {
    if text.is_empty()
        || (!text.contains("[[") && !text.contains("]]"))
        || is_ooc_assistant_message(text)
    {
        return text.to_string();
    }
    let secret_block_re = Regex::with_flags(
        r"\[\[(?:비밀|secret)(?:[^\]]*)\]\]([\s\S]*?)\[\[/\s*(?:비밀|secret)\s*\]\]",
        "i",
    )
    .expect("re");
    let reveal_tag_re =
        Regex::with_flags(r"[ \t]*\[\[(?:공개|reveal)\s+[^\]]+\]\][ \t]*", "i").expect("re");

    map_unprotected_narrative_segments(text, |seg| {
        if !seg.contains("[[") {
            return seg.to_string();
        }
        let step1 = regex_replace_all(&reveal_tag_re, seg, "");
        let mut out = String::with_capacity(step1.len());
        let mut last = 0usize;
        for m in secret_block_re.find_iter(&step1) {
            out.push_str(&step1[last..m.start()]);
            last = m.end();
        }
        if last == 0 {
            step1
        } else {
            out.push_str(&step1[last..]);
            out
        }
    })
}

/// Applies deterministic post-processing (`strip_visible_reasoning_leak` ->
/// `redact_visible_secret_markup` -> `strip_leading_dialogue_shadow` ->
/// `normalize_after_request_counter_spacing` -> `repair_korean_narrative_spacing` ->
/// `normalize_korean_entity_particles`) to an assistant reply with known entity names.
pub fn sanitize_assistant_output_with_entities(
    response_text: &str,
    user_text: &str,
    entity_names: &[&str],
) -> String {
    if response_text.is_empty() || is_ooc_assistant_message(response_text) {
        return response_text.to_string();
    }
    let step1 = strip_visible_reasoning_leak(response_text);
    let step2 = redact_visible_secret_markup(&step1);
    let step3 = strip_leading_dialogue_shadow(&step2, user_text).text;
    let step4 = normalize_after_request_counter_spacing(&step3);
    let step5 = repair_korean_narrative_spacing(&step4, entity_names);
    normalize_korean_entity_particles(&step5, entity_names)
}

/// Applies LIBRA/Loki-derived deterministic post-processing to an assistant reply.
pub fn sanitize_assistant_output(response_text: &str, user_text: &str) -> String {
    sanitize_assistant_output_with_entities(response_text, user_text, &[])
}
