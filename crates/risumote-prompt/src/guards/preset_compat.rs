// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! Ecosystem preset compatibility rules (Leave / HAYAKU / LIBRA / LOKI).

#[allow(unused_imports)]
use super::*;

/// Maps model family name to Leave preset's `toggle_model_adapter` code (`1`..`4`).
pub fn detect_leave_model_adapter_code(model_name: &str) -> &'static str {
    let m = model_name.trim().to_ascii_lowercase();
    if m.is_empty() {
        return "";
    }
    if m.contains("claude") || m.contains("anthropic") {
        return "1";
    }
    if m.contains("gemini") || m.contains("gemma") {
        return "2";
    }
    let openai_re =
        Regex::with_flags(r"(?:^|/|\b)(?:gpt[-_.]|o[134](?:[-_]|$)|chatgpt)", "i").expect("re");
    if openai_re.find(&m).is_some() {
        return "3";
    }
    if m.contains("deepseek") {
        return "4";
    }
    ""
}

/// Infers custom XML-like directive tag names whose card/lorebook instructions specify
/// in-story / paragraph-level visual placement (as opposed to end-of-reply status placement),
/// purely from placement semantics rather than tag-name conventions.
pub fn infer_inline_story_tag_names_from_prompt(messages: &[PromptMessage]) -> BTreeSet<String> {
    let leave_meta_re = Regex::with_flags(
        r"^\s*(?:\[(?:LEAVE\b|PROCEDURAL PIPELINE\b|FINAL OUTPUT LOCK\b|RECENCY HARD LOCKS\b|REASONING EXIT GATE\b|SUB-AIDE:|GENRE LENS\b|MODEL ADAPTER\b|EXTERNAL MEMORY BLOCK\b|SURGICAL LANGUAGE-PURITY|PATTERN GUARD\b)|<ARAYA_MEMORY\b)",
        "i",
    )
    .expect("re");
    let section_split_re = Regex::with_flags(r"^(?=\[[A-Za-z가-힣0-9]|#{2,3}\s)", "m").expect("re");
    let tag_exemplar_re = Regex::new(r"<([a-zA-Z][a-zA-Z0-9_-]*)(?=[\s>/])[^>\n]*/?>").expect("re");
    let footer_cue_re = Regex::with_flags(
        r"(?:very\s+end|end\s+of\s+(?:every|each|the)\s+(?:reply|response|turn|message)|after\s+all\s+(?:story|prose)|at\s+the\s+bottom|last\s+line|맨\s*끝|마지막\s*줄|응답(?:의)?\s*(?:맨\s*)?끝|본문\s*뒤|최하단|하단에)",
        "i",
    )
    .expect("re");
    let inline_cue_re = Regex::with_flags(
        r"(?:inside\s+the\s+story|in\s+the\s+story|after\s+a\s+paragraph|between\s+paragraphs|throughout\s+the\s+(?:story|prose|scene)|within\s+the\s+(?:story|prose|narrative)|right\s+after\s+a\s+paragraph|as\s+many\s+or\s+as\s+few|문단\s*(?:뒤|사이|직후|마다)|본문\s*(?:중간|내|안|사이)|이야기\s*안|장면\s*(?:중간|사이)|중간중간)",
        "i",
    )
    .expect("re");

    let mut inline_candidates = BTreeSet::new();
    let mut footer_tags = BTreeSet::new();

    for m in messages {
        if m.role != "system" || leave_meta_re.find(&m.content).is_some() {
            continue;
        }
        let mut starts: Vec<usize> = vec![0];
        for sm in section_split_re.find_iter(&m.content) {
            if sm.start() > 0 {
                starts.push(sm.start());
            }
        }
        for idx in 0..starts.len() {
            let s = starts[idx];
            let e = starts.get(idx + 1).copied().unwrap_or(m.content.len());
            let section = &m.content[s..e];
            if leave_meta_re.find(section).is_some() {
                continue;
            }
            let has_footer = footer_cue_re.find(section).is_some();
            let has_inline = inline_cue_re.find(section).is_some();
            if !has_footer && !has_inline {
                continue;
            }
            for tm in tag_exemplar_re.find_iter(section) {
                let Some(r) = tm.group(1) else {
                    continue;
                };
                let name = section[r].to_ascii_lowercase();
                if name.len() < 2 || RESERVED_STRUCTURAL_TAG_NAMES.contains(&name.as_str()) {
                    continue;
                }
                if has_footer && !has_inline {
                    footer_tags.insert(name);
                } else if has_inline && !has_footer {
                    inline_candidates.insert(name);
                }
            }
        }
    }

    for ft in &footer_tags {
        inline_candidates.remove(ft);
    }
    inline_candidates
}

/// Reconciles conflicting Leave footer vs Hayaku side-write packet placement rules
/// and enforces role-based inline visual directive placement across arbitrary card syntaxes.
pub fn reconcile_leave_hayaku_footer_contract(messages: &[PromptMessage]) -> Vec<PromptMessage> {
    if messages.is_empty() {
        return Vec::new();
    }
    let has_leave_re =
        Regex::with_flags(r"\[LEAVE FINAL EXECUTION CHECK\b|<statusdata>", "i").expect("re");
    let has_step3_re =
        Regex::with_flags(r"STEP 3\s*—\s*CHARACTER-CARD STATUS LINE|LEAVE HUD", "i").expect("re");
    let has_leave_footer = messages.iter().any(|m| {
        has_leave_re.find(&m.content).is_some() && has_step3_re.find(&m.content).is_some()
    });
    if !has_leave_footer {
        return messages.to_vec();
    }

    let hayaku_re = Regex::with_flags(r"HAYAKU|HAYAKU_STATE_PACKET", "i").expect("re");
    let status_tag_re = Regex::with_flags(r"</?statusdata>", "i").expect("re");
    let re1 = Regex::with_flags(
        r"IMMEDIATELY BEFORE </statusdata>\.\s*FINAL CONTENT MUST END WITH:\s*</statusdata>",
        "i",
    )
    .expect("re");
    let re2 = Regex::with_flags(
        r"(?:place|emit|output|put|append)\b[^.\n]*?\binside\s*<statusdata>[^.\n]*?</statusdata>",
        "i",
    )
    .expect("re");
    let re3 = Regex::with_flags(r"FINAL CONTENT MUST END WITH:\s*</statusdata>", "i").expect("re");

    let has_status_data = has_active_status_data_contract(messages);
    let hayaku_footer_replacement = if has_status_data {
        LEAVE_HAYAKU_FOOTER_REPLACEMENT
    } else {
        "Place the entire HAYAKU packet at the very bottom of the response (after all prose and any character-card status line)."
    };
    let hayaku_end_replacement = if has_status_data {
        "FINAL CONTENT MUST END WITH THE HAYAKU PACKET AFTER </statusdata> AND ANY STATUS LINE"
    } else {
        "FINAL CONTENT MUST END WITH THE HAYAKU PACKET AFTER ALL PROSE AND ANY STATUS LINE"
    };

    let inline_tags = infer_inline_story_tag_names_from_prompt(messages);
    let active_tag_hint = if !inline_tags.is_empty() {
        let joined = inline_tags
            .iter()
            .map(|t| format!("`<{t} ...>`"))
            .collect::<Vec<_>>()
            .join(", ");
        format!(" (including active inline directive {joined})")
    } else {
        String::new()
    };
    let universal_inline_lock = format!(
        "- INLINE VISUAL BEAT PLACEMENT LOCK: Judge every card/lorebook directive strictly by its ROLE, never by tag name or syntax: (a) directives that depict in-story visuals, expressions, outfits, scenes, or illustrations{active_tag_hint} MUST be woven on their own lines THROUGHOUT Step 1 prose right after the paragraphs where the character's expression, gaze, posture, or action shifts (honoring the card's exact syntax and count rules and copying registered asset names verbatim — across a multi-beat scene without a stricter cap, weave 2–3 varied visual beats rather than lumping 1 at the end, even if prior turns had zero); (b) directives that record end-of-turn state/summary belong in Step 3 AFTER `</statusdata>`. NEVER defer in-story visual directives to the footer after `<statusdata>`."
    );

    let step1_re = Regex::new(r"- STEP 1 — IN-WORLD PROSE FIRST:[^\n]*").expect("re");
    let step1_replacement = "- STEP 1 — IN-WORLD PROSE FIRST: Start directly with opening scene prose (never `<statusdata>`, any end-of-turn status block, or metadata); whenever the active card or lorebook defines inline visual, illustration, expression, or scene-media directives (in ANY tag, bracket, or macro syntax), weave varied visual beats at their card-defined line positions BETWEEN story paragraphs right after emotional, posture, or action shifts (honoring the card's exact syntax and count rules — NEVER save a single inline visual directive for the end or place inline visual directives after `<statusdata>`).";
    let inline_lock_re = Regex::new(r"- INLINE VISUAL BEAT PLACEMENT LOCK:[^\n]*").expect("re");

    let final_check_re = Regex::with_flags(r"\[LEAVE FINAL EXECUTION CHECK\b", "i").expect("re");

    let mut out = Vec::with_capacity(messages.len());
    for m in messages {
        if m.role == "assistant" && m.content.to_ascii_lowercase().contains("</statusdata>") {
            let mut copy = m.clone();
            copy.content =
                crate::ooc::dedupe_trailing_status_lines_with_inline_tags(&m.content, &inline_tags);
            out.push(copy);
            continue;
        }
        let mut content = if step1_re.find(&m.content).is_some() {
            regex_replace_all(&step1_re, &m.content, step1_replacement)
        } else {
            m.content.clone()
        };
        if final_check_re.find(&content).is_some() {
            if inline_lock_re.find(&content).is_some() {
                content = regex_replace_all(&inline_lock_re, &content, &universal_inline_lock);
            } else {
                content.push('\n');
                content.push_str(&universal_inline_lock);
            }
        }
        if hayaku_re.find(&content).is_none() || status_tag_re.find(&content).is_none() {
            let mut copy = m.clone();
            copy.content = content;
            out.push(copy);
            continue;
        }
        let s1 = regex_replace_all(&re1, &content, hayaku_footer_replacement);
        let mut next = regex_replace_all(&re2, &s1, hayaku_footer_replacement);
        if next == content {
            next = regex_replace_all(&re3, &content, hayaku_end_replacement);
        }
        content = next;
        let mut copy = m.clone();
        copy.content = content;
        out.push(copy);
    }
    out
}

pub fn preset_defines_toggle(preset: &PresetData, toggle_key: &str) -> bool {
    let trimmed = toggle_key.trim();
    let bare = trimmed
        .strip_prefix("toggle_")
        .or_else(|| {
            trimmed
                .get(..7)
                .filter(|p| p.eq_ignore_ascii_case("toggle_"))
                .map(|_| &trimmed[7..])
        })
        .unwrap_or(trimmed)
        .trim();
    if bare.is_empty() {
        return false;
    }
    let full = format!("toggle_{bare}");
    let syntax = preset.effective_toggle_syntax();
    let def_vars = preset.effective_default_variables();
    let key_pat = format!(
        r"(?:^|\r?\n)\s*(?:{}|{})\s*=",
        escape_regexp_str(bare),
        escape_regexp_str(&full)
    );
    if let Ok(re) = Regex::with_flags(&key_pat, "i") {
        if re.find(syntax).is_some() || re.find(def_vars).is_some() {
            return true;
        }
    }
    let macro_pat = format!(r"\b{}\b", escape_regexp_str(&full));
    if let Ok(re) = Regex::with_flags(&macro_pat, "i") {
        return preset
            .prompt_template
            .iter()
            .any(|it| it.text.as_deref().is_some_and(|t| re.find(t).is_some()));
    }
    false
}

pub fn preset_supports_native_ooc_toggle(preset: &PresetData) -> bool {
    let re = Regex::with_flags(r"toggle_ooc_mode\b", "i").expect("re");
    preset
        .prompt_template
        .iter()
        .any(|it| it.text.as_deref().is_some_and(|t| re.find(t).is_some()))
}

pub fn has_active_status_data_contract(messages: &[PromptMessage]) -> bool {
    let re = Regex::with_flags(
        r"<statusdata>|STEP 2\s*—\s*LEAVE (?:HUD|STATE TRACKER)|STATE HUD CARD:|STATE TRACKER TAG:",
        "i",
    )
    .expect("re");
    let mut saw_contract = false;
    for m in messages {
        if m.role != "system" || m.content.is_empty() {
            continue;
        }
        if m.content.contains("STEP 2 — LEAVE HUD: Disabled") {
            return false;
        }
        if re.find(&m.content).is_some() {
            saw_contract = true;
        }
    }
    saw_contract
}

pub(crate) fn has_active_nsfw_context(
    messages: &[PromptMessage],
    intimate_asset_mode: bool,
) -> bool {
    if intimate_asset_mode {
        return true;
    }
    messages.iter().any(|m| {
        m.role == "system"
            && (m.content.contains("[SUB-AIDE: Intimacy Staging]")
                || m.content.contains("[LEAVE MATURE GUIDANCE")
                || m.content.contains("### Mature Material")
                || m.content.contains("## 9. MATURE MATERIAL"))
    })
}

pub fn is_leave_prose_polish_disabled(messages: &[PromptMessage]) -> bool {
    let has_leave = messages
        .iter()
        .any(|m| m.role == "system" && m.content.contains("[LEAVE ENGINE"));
    if !has_leave {
        return false;
    }
    !messages
        .iter()
        .any(|m| m.role == "system" && m.content.contains("[LEAVE AIDE — PROSE POLISH"))
}

pub(crate) fn detect_active_prose_tone_guidance(messages: &[PromptMessage]) -> &'static str {
    let mut joined = String::new();
    for m in messages {
        if m.role == "system" {
            joined.push_str(&m.content);
            joined.push('\n');
        }
    }
    if joined.contains("[PROSE VOICE PRIORITY") {
        "Preserve the active BIANCA narration register (supple, observant, human-textured prose with clean sentence landings and natural cadence variation responsive to each scene's emotional temperature — never stiff hardboiled chop or greeting-card padding) while keeping every spoken dialogue line on its own standalone paragraph separated by a blank line from narration, and keeping each character's own card-defined spoken voice, courtesy/polite register, warmth, and scene emotion intact."
    } else if joined.contains("[LEAVE PROSE TONE — BRISK WEB-NOVEL]") {
        "Preserve the active Brisk Web-Novel narration tone (frequent 1–3 sentence paragraphs, standalone dialogue and turning lines separated by blank lines, crisp active verbs) without stretching it back into dense literary paragraphs, while keeping each character's own spoken voice and warmth intact."
    } else if joined.contains("[LEAVE PROSE TONE — SENSORY & LYRICAL LITERARY]") {
        "Preserve the active Sensory & Lyrical Literary narration tone (cohesive flowing narration paragraphs, tactile atmosphere, quiet interior resonance without flat emotion labels or psycho-translation formulas) while keeping every spoken dialogue line cleanly separated on its own paragraph and keeping each character's own spoken voice and warmth intact."
    } else if joined.contains("[LEAVE PROSE TONE — DRY & HARDBOILED RESTRAINT]") {
        "Preserve the active Dry & Hardboiled Restraint narration tone (plain economical facts and omitted ornament in narration without turning restraint into emotional coldness) while keeping every spoken dialogue line separated onto its own paragraph and keeping each character's own spoken voice, politeness, warmth, or register inside dialogue quotes intact."
    } else if joined.contains("[LEAVE PROSE TONE — LIVELY LIGHT-NOVEL]") {
        "Preserve the active Lively Light-Novel tone (buoyant, character-centric tempo and snappy two-beat spoken exchanges with standalone dialogue paragraph breaks) without bogging it down into heavy prose blocks, weaving brief physical grounding before 3+ consecutive bare quotes."
    } else {
        "Preserve the active character card and lorebook's own narration style, POV, pronoun constraints (including avoiding third-person pronouns when specified), sentence cadence, and numeral style as top prose authority."
    }
}
