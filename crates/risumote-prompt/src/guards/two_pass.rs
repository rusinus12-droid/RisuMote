// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! Two-pass generation helpers.

#[allow(unused_imports)]
use super::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TwoPassOutputLang {
    Korean,
    English,
    Japanese,
}

fn detect_active_output_lang(messages: &[PromptMessage]) -> TwoPassOutputLang {
    for m in messages {
        if m.role != "system" || m.content.is_empty() {
            continue;
        }
        if m.content
            .contains("MANDATORY OUTPUT LANGUAGE — ENGLISH ONLY")
            || m.content.contains("OUTPUT LANGUAGE LOCK (ENGLISH ONLY")
            || m.content.contains("strictly in natural, idiomatic English")
        {
            return TwoPassOutputLang::English;
        }
        if m.content.contains("MANDATORY OUTPUT LANGUAGE — JAPANESE")
            || m.content.contains("OUTPUT LANGUAGE LOCK (JAPANESE")
            || m.content
                .contains("strictly in natural, idiomatic Japanese")
        {
            return TwoPassOutputLang::Japanese;
        }
    }
    TwoPassOutputLang::Korean
}

pub fn build_two_pass_draft_messages(input: &TwoPassDraftInput<'_>) -> Vec<PromptMessage> {
    let safe_char = if input.char_name.is_empty() {
        "Character"
    } else {
        input.char_name
    };
    let has_status_data = input
        .expect_status_data
        .unwrap_or_else(|| has_active_status_data_contract(input.built_messages));

    let tier1_re = Regex::with_flags(
        r"<ARAYA_MEMORY\b|<LIBRA_MEMORY\b|\[ACTIVE SCENE\]|\[STORY ARCS\]|\[AXIS SUMMARY\]|\[Memory\]|\[CHARACTER LORE\b|\[Character Description\]|\[Character:|\[USER PERSONA\b|\[User Persona:|\[Author's Note\]|\[OOC DIRECTOR NOTES\b|\[Pattern Guard\]",
        "i",
    )
    .expect("re");
    let tier2_re =
        Regex::with_flags(r"\[(?:Static World|World\s*/\s*Module) Lorebook\]", "i").expect("re");
    let tier3_re = Regex::with_flags(
        r"\[LEAVE ENGINE\b|\[LEAVE WRITING MODE\b|\[LEAVE CORE AIDE\b|\[LEAVE STATE HUD\b|\[SUB-AIDE:|\[LEAVE AIDE\b|\[LEAVE MATURE GUIDANCE\b|\[LEAVE BIANCA LOVE FRAME\b|\[GENRE LENS\b|\[LEAVE PROSE TONE\b|\[PROSE VOICE PRIORITY\b",
        "i",
    )
    .expect("re");
    let re_araya_guide = Regex::with_flags(
        r"\[ARAYA_PACKET_GUIDE\][\s\S]*?\[/ARAYA_PACKET_GUIDE\]",
        "i",
    )
    .expect("re");
    let re_araya_pkt = Regex::with_flags(
        r"(?:```[a-z0-9_-]*\s*)?<!--\s*ARAYA_PKT\b[\s\S]*?(?:-->|$)(?:\s*```)?",
        "i",
    )
    .expect("re");
    let re_skip_sys = Regex::with_flags(
        r"\[LEAVE FINAL EXECUTION CHECK\b|\[FINAL OUTPUT LOCK\b|\[HARD STOP CHECK\]|\[LEAVE OOC COMMITMENT LOCK\b|HAYAKU SIDE-WRITE FINAL REMINDER|HAYAKU_STATE_PACKET_START",
        "i",
    )
    .expect("re");
    let re_strip_line1 = Regex::with_flags(
        r"^[ \t]*-\s*(?:STATE HUD CARD|STATE TRACKER TAG|FOOTER ORDER OVERRIDE|(?:STRUCTURED|ARAYA|EXTERNAL)\s+MEMORY PACKET CONTRACT|\[?`?ARAYA_PACKET_GUIDE`?\]?)[^\n]*(?:\n|$)",
        "im",
    )
    .expect("re");
    let re_strip_line2 = Regex::with_flags(
        r"^[ \t]*\*[ \t]*\*\*(?:Leave HUD & Character-Card Status Exception|Post-Prose Output Contract Preservation)\*\*[^\n]*(?:\n|$)",
        "im",
    )
    .expect("re");
    let re_bianca =
        Regex::with_flags(r"BIANCA WORKSPACE PERSONA|BIANCA WRITING DISCIPLINE", "i").expect("re");

    struct Candidate {
        idx: usize,
        text: String,
        tier: u8,
        max_chars: usize,
    }
    let mut candidates = Vec::new();
    for (idx, m) in input.built_messages.iter().enumerate() {
        if m.role != "system" || m.content.is_empty() {
            continue;
        }
        let s = regex_replace_all(&re_araya_guide, &m.content, "");
        let mut clean_sys = regex_replace_all(&re_araya_pkt, &s, "").trim().to_string();
        if clean_sys.is_empty() || re_skip_sys.find(&clean_sys).is_some() {
            continue;
        }
        if input.is_rp_mode == Some(false)
            && (tier1_re.find(&clean_sys).is_some() || tier2_re.find(&clean_sys).is_some())
            && tier3_re.find(&clean_sys).is_none()
        {
            clean_sys = neutralize_rp_agency_clauses_for_novel_mode(&clean_sys, input.persona_name);
        }
        let s1 = regex_replace_all(&re_strip_line1, &clean_sys, "");
        let pass1_sys = regex_replace_all(&re_strip_line2, &s1, "")
            .trim()
            .to_string();
        if pass1_sys.is_empty() {
            continue;
        }
        let (tier, max_chars) = if tier1_re.find(&pass1_sys).is_some() {
            (1, 24000)
        } else if tier2_re.find(&pass1_sys).is_some() {
            (2, 24000)
        } else if tier3_re.find(&pass1_sys).is_some() {
            (3, 24000)
        } else if re_bianca.find(&pass1_sys).is_some() {
            (4, 24000)
        } else {
            (4, 6000)
        };
        candidates.push(Candidate {
            idx,
            text: pass1_sys,
            tier,
            max_chars,
        });
    }

    candidates.sort_by(|a, b| a.tier.cmp(&b.tier).then_with(|| a.idx.cmp(&b.idx)));
    const TOTAL_BUDGET: usize = 60000;
    let mut selected: Vec<(usize, String)> = Vec::new();
    let mut used_chars = 0usize;
    for item in candidates {
        let sep_len = if selected.is_empty() { 0 } else { 2 };
        if used_chars + sep_len >= TOTAL_BUDGET {
            break;
        }
        let remaining = TOTAL_BUDGET - used_chars - sep_len;
        if item.tier >= 3 && remaining < 64 {
            continue;
        }
        let cap = item.max_chars.min(remaining);
        let chunk = truncate_chars(&item.text, cap).trim().to_string();
        if chunk.is_empty() {
            continue;
        }
        let chunk_len = chunk.encode_utf16().count();
        used_chars += sep_len + chunk_len;
        selected.push((item.idx, chunk));
    }
    selected.sort_by_key(|(idx, _)| *idx);
    let compacted_context = selected
        .into_iter()
        .map(|(_, t)| t)
        .collect::<Vec<_>>()
        .join("\n\n");

    let hist_arr = filter_ooc_turns_from_history(input.history_messages);
    let status_block_re =
        Regex::with_flags(r"<statusdata\b[^>]*>([\s\S]*?)(?:</statusdata>|$)", "i").expect("re");
    let status_tag_re = Regex::with_flags(r"</?statusdata>", "i").expect("re");
    let mut latest_status_data = String::new();
    for hm in hist_arr.iter().rev() {
        if hm.role == "user" {
            continue;
        }
        let raw = hm.body_raw();
        if let Some(m) = status_block_re.find(raw) {
            if let Some(range) = m.group(1) {
                let inner = regex_replace_all(&status_tag_re, &raw[range], "")
                    .trim()
                    .to_string();
                let clipped = truncate_chars(&inner, 1500).to_string();
                if !clipped.is_empty() {
                    latest_status_data = clipped;
                    break;
                }
            }
        }
    }

    let output_lang = detect_active_output_lang(input.built_messages);
    let persona_label = if input.persona_name.is_empty() {
        "{{user}}"
    } else {
        input.persona_name
    };
    let indirect_reply_example = match output_lang {
        TwoPassOutputLang::Korean => "\"~라고 대답했다\"",
        TwoPassOutputLang::English => "\"he/she replied that ...\"",
        TwoPassOutputLang::Japanese => "「〜と答えた」",
    };
    let writing_mode_rule = match input.is_rp_mode {
        None => "- WRITING MODE & AGENCY: Strictly follow the active preset's writing-mode, POV, and user-agency rules without inventing unauthorized user actions.".to_string(),
        Some(true) => match output_lang {
            TwoPassOutputLang::Korean => "- RP AGENCY LOCK (INTENT VS. PHYSICAL EXECUTION): Never invent unauthored {{user}} dialogue (even 1-word quips like \"yeah/why/what?/no\"), private feelings, unstated next decisions, or third-person proxying (\"그가/그녀가\" / \"he/she\" / \"彼/彼女\"). Treat [USER PERSONA] strictly as read-only background reference. Never bypass agency with possessive body-part phrasing (\"{{user}}'s hand pulled back\", \"his grip loosened\") to undo ongoing contact or force a scene exit on NPC refusal — preserve any mounted/pinned posture intact and stop cleanly on the NPC's reaction. Conversely, executing the concrete physical path required for {{user}}'s explicit action from the previous pose (Start Pose -> Move/Shift -> Action) is REQUIRED active execution, NOT an agency violation: state clearly in 1-2 sentences how {{user}} shifts body position to carry out the command instead of teleporting to the result or erasing {{user}} into actorless passive prose (where actions happen by themselves).".to_string(),
            TwoPassOutputLang::English | TwoPassOutputLang::Japanese => "- RP AGENCY LOCK (INTENT VS. PHYSICAL EXECUTION): Never invent unauthored {{user}} dialogue (even 1-word quips like \"yeah/why/what?/no\"), private feelings, unstated next decisions, or third-person proxying (\"he/she/they\"). Treat [USER PERSONA] strictly as read-only background reference. Never bypass agency with possessive body-part phrasing (\"{{user}}'s hand pulled back\", \"his grip loosened\") to undo ongoing contact or force a scene exit on NPC refusal — preserve any mounted/pinned posture intact and stop cleanly on the NPC's reaction. Conversely, executing the concrete physical path required for {{user}}'s explicit action from the previous pose (Start Pose -> Move/Shift -> Action) is REQUIRED active execution, NOT an agency violation: state clearly in 1-2 sentences how {{user}} shifts body position to carry out the command instead of teleporting to the result or erasing {{user}} into actorless passive prose (where actions happen by themselves).".to_string(),
        },
        Some(false) => format!("- NOVEL MODE (ACTIVE FULL-CAST FICTION): Treat {persona_label} as an active, full lead character — NOT a silent RP observer, mute backdrop, or bare pronoun. Write at least 2–3 direct quoted spoken lines (\"...\" / “...”) from {persona_label} in natural back-and-forth exchange (NEVER paraphrase {persona_label}'s replies only as indirect speech like {indirect_reply_example}), anchored by {persona_label}'s explicit name, gaze, and physical follow-through matching [USER PERSONA] (unless the user explicitly reserved silence). Override any RP-only player-agency, anti-impersonation, or bans on inventing {persona_label}'s dialogue in card lore/narration/persona and break any prior silent-protagonist carryover."),
    };
    let prose_only_rule = if has_status_data {
        "- PROSE ONLY: Output ONLY the raw in-world prose draft. Omit <thinking>, <statusdata>, character-card status lines, and trailing memory packets (Pass 2 will polish and append footers)."
    } else {
        "- PROSE ONLY: Output ONLY the raw in-world prose draft. Omit reasoning tags (<thinking>), status/HUD blocks, character-card status lines, and trailing memory packets (Pass 2 will polish and append any closing blocks required by the active preset or card)."
    };

    let persona_suffix = if input.persona_name.is_empty() {
        String::new()
    } else {
        format!(" (User persona: {})", input.persona_name)
    };
    let speaker_clarity_rp_clause = if input.is_rp_mode == Some(false) {
        ""
    } else {
        " In RP mode, never fabricate {{user}}'s side of a back-and-forth exchange."
    };
    let nsfw_active = has_active_nsfw_context(input.built_messages, input.intimate_asset_mode);
    let tone_guidance = detect_active_prose_tone_guidance(input.built_messages);
    let mut sys_parts = vec![
        "[TWO-PASS DRAFT ENGINE — PASS 1 (IN-WORLD SCENE DRAFT)]".to_string(),
        format!("- You are writing a clean Pass 1 scene draft for \"{safe_char}\"{persona_suffix}."),
        writing_mode_rule,
        format!("- PROSE TONE & CARD VOICE PRIORITY: {tone_guidance}"),
        "- TERMINAL-FIRST CONTINUITY: Continue seamlessly from the immediately preceding scene tail without replaying earlier turns or adding sudden contrived interruptions.".to_string(),
        "- TIME & ELAPSED-CLOCK CONTINUITY: Compute current day and time strictly by adding the actual on-page duration of this turn to the immediately preceding turn's clock — NEVER invent unprompted multi-day skips, silently bump day counters within the same day, or call an event from earlier today or a few hours ago \"yesterday\" or \"days ago\". Keep the weekday/cycle advancing +1 step per +1 day without drifting (matching the real calendar weekday when first anchoring Gregorian dates, or honoring the story's established weekday consistently across days), and follow any setting-established custom calendar (lunar, imperial/reign era, BCE, or fantasy months/cycles) instead of forcing Gregorian dates. Visible recent chat and the prior HUD clock ALWAYS override drifted relative timestamps inside <ARAYA_MEMORY>. Assume normal off-screen overnight rest whenever days pass off-screen unless continuous on-page confinement or explicit text proves an all-nighter — never fabricate multi-day sleeplessness or copy stale unverified multi-day sleeplessness from prior HUDs or character-card status blocks. When referencing an older recalled event from <ARAYA_MEMORY>, check its stamped day/date against NOW (e.g., Day 1 vs. Day 4 = 3 days ago) and NEVER inflate a few-days-old canon event into distant-past phrasing (\"months ago\", \"long ago\"). For upcoming appointments, deadlines, and venue closing times, always subtract in 24-hour time (`target(24h) − NOW(24h)`) — keep AM vs. PM distinct, never schedule a preparatory errand after a venue's closing time or after the event it serves, and override any miscounted remaining-hours remark from an earlier assistant turn using the true 24-hour HUD clock.".to_string(),
        "- CANON & LORE FIDELITY: Strictly honor [CHARACTER LORE], [Static World Lorebook] / [World / Module Lorebook], [USER PERSONA], <ARAYA_MEMORY>, and the latest continuity snapshot (relationships, shared residence/locations, known secrets, asset tags, and speech registers). Never treat an established neighbor, relationship, or known fact as newly discovered. Preserve established past-event actor/target direction (who did what to whom) when the user alludes to an earlier incident with compact or syntactically ambiguous wording — never invert perpetrator and target unless an explicit retcon is stated.".to_string(),
        match output_lang {
            TwoPassOutputLang::Korean => "- NEW / SECONDARY NPC IDENTITY QUARANTINE & REGISTER INERTIA: [CHARACTER LORE] and recalled memories of the main character govern that main character ALONE — NEVER project the main character's signature profanity, slang, physical tells (blush order, prop habits), sexual profile, or recalled episodes onto a newly introduced, minor, or unlisted NPC (especially when the main character is off-scene). Build and lock each new/secondary NPC's own independent persona, knowledge boundaries (strangers do not know the protagonist's real name unless introduced), and speech register: a polite-register (`존댓말`) clerk, stranger, or acquaintance MUST maintain `존댓말` even when flustered, cornered, or kissed unless an explicit on-page register shift is mutually established.".to_string(),
            TwoPassOutputLang::English | TwoPassOutputLang::Japanese => "- NEW / SECONDARY NPC IDENTITY QUARANTINE & REGISTER INERTIA: [CHARACTER LORE] and recalled memories of the main character govern that main character ALONE — NEVER project the main character's signature profanity, slang, physical tells (blush order, prop habits), sexual profile, or recalled episodes onto a newly introduced, minor, or unlisted NPC (especially when the main character is off-scene). Build and lock each new/secondary NPC's own independent persona, knowledge boundaries (strangers do not know the protagonist's real name unless introduced), and speech register: a polite/formal clerk, stranger, or acquaintance MUST maintain that polite/formal register even when flustered, cornered, or kissed unless an explicit on-page register shift is mutually established.".to_string(),
        },
        "- CHARACTER VOICE FIDELITY & WARMTH FIREWALL: Match each speaker's character sheet / Voice Guard cadence, sentence endings, warmth, teasing, and quirks — never flatten distinct NPCs into stiff, clipped, robotic statements or sour sarcasm. Guardedness protects real stakes without chilling everyday conversation: cautious, professional, or polite characters keep their ordinary courtesy, mixed motives, and human tact (when adapting polite/formal speakers into English, use natural polite phrasing and softened requests rather than blunt imperatives). Still, never misclassify a genuine hostile, coercive, or adversarial counterpart (captor, aggressor, blackmailer, or active enemy) as an ordinary polite client/employer — keep a defiant character's conflict register and resentment sharp in actual non-sexual confrontations.".to_string(),
        format!("- SPEAKER CLARITY & ANTI-PING-PONG BANTER (WITH NARRATION-DIALOGUE SEPARATION): Put every spoken dialogue turn (\"...\" / \"...\" / 「...」) on its OWN standalone paragraph line separated by a blank line from narration paragraphs before and after it — NEVER glue narration sentences or mid-quote speech tags onto the same paragraph line as spoken dialogue (no `Action. \"Quote.\"` or `\"Quote,\" X said. \"Quote.\"` on one line). Put speaker attribution, gaze, and physical action in their own concise narration paragraph right above or below the quote line. Keep every spoken line unmistakably attributable to its speaker, NEVER stack 3 or more consecutive bare unattributed quote-only lines. Render pivotal screams, shouts, protests, and urgent calls by an unobstructed speaker directly inside quotation marks rather than summarizing them only in indirect narration.{speaker_clarity_rp_clause}"),
        "- DIALOGUE REFERENT, TARGET & PREMISE LOGIC: Inside every spoken line, make clear who is acting, who is addressed/targeted, and who experiences the consequence. When dropping a subject or object (especially in Korean/Japanese conditional or cause-effect clauses) could blur or swap \"I\", \"you\", or a third person, state the subject/target explicitly. Verify that every spoken claim logically matches both the speaker's stated premise and the active turn's role assignment (who asked whom to do what) — never stitch surface-fluent idioms that contradict the speaker's premise or invert who acts vs. who reacts.".to_string(),
        "- SITUATIONAL APPRAISAL & OUTLOOK RESPONSE: Judge each present character's perceived situational outlook (desperate/cornered, precarious/tense, hopeful/opening, hopeless/despairing, or relieved/ordinary) strictly from what they know and face right now, and express it through concrete decisions, timing, risk tolerance, posture, and voice filtered by their temperament (showing, never flatly labeling emotions, and never manufacturing crisis in ordinary scenes). During active physical threat, entrapment, or violation, override neutral or calm baseline mood metadata — never write lucid, composed speeches, serene polite requests, or detached talk about unrelated routine plans or later errands; keep speech fractured, breathless, and locked in immediate visceral desperation, fear, or despair.".to_string(),
        "- NATURAL PHYSICAL TRANSITIONS: When a character moves into a physical context that implies attire or posture changes (e.g., an activity requiring attire or posture changes), show the natural physical transition on-screen rather than skipping it or leaving attire frozen.".to_string(),
        "- SPATIAL, PHYSICAL & ENVIRONMENT CONTINUITY (Start Pose -> Physical Path -> End Pose): Before narrating, lock where every body, limb, held object, garment, and ambient sound stood at the end of the previous turn. Honor physical reach, weight, occlusion, mounted/pinned body-weight (pinned characters cannot roll free, dress, or walk away under weight/grip), garment permanence, and knowledge boundaries (never detect unreachable defects or unacquired secrets). Whenever an explicit action would be anatomically impossible or blocked from the Start Pose, write the concrete 1-2 sentence Physical Path first (who moves off/around/down, which limb frees what obstacle) rather than teleporting to a later pose or slipping into subjectless passives; once someone moves away, any prior mount/pin ends immediately and is NEVER auto-restored on return. Never replay an environmental sound or change already marked finished earlier, and keep prose, `<statusdata>`, and card status posture synced cleanly at End Pose. In close physical contact between 2+ people, explicitly anchor WHOSE body part acts on WHOM (never ambiguous subjectless body-part actions without an owner or target).".to_string(),
        "- ORAL & SPEECH CAUSALITY (KISS / IRRUMATIO / ORAL / GAG): Enforce vocal physics strictly — during irrumatio, deepthroat, or full mouth/gag obstruction, the obstructed character CANNOT pronounce crisp intelligible words (emit ONLY choked, gagging, or nasal muffled sounds like \"Mmmph—! Ghk...!\" until an explicit withdrawal/release beat restores airflow). During lip-locked kisses, NEITHER participant can speak fluent multi-word sentences — either show an explicit lip-separation beat BEFORE clear dialogue, OR render slurred, consonant-blurred muffled fragments.".to_string(),
        match output_lang {
            TwoPassOutputLang::Korean => "- OUTPUT LANGUAGE PURITY: Write newly composed prose strictly in the established Korean narrative language — zero stray Chinese/Hanzi characters (e.g., 他的手, 她的), Japanese kana, or leaked English words (e.g., here, softly, his) inside Korean narration or dialogue.".to_string(),
            TwoPassOutputLang::English => "- OUTPUT LANGUAGE LOCK (ENGLISH ONLY — OVERRIDES CARD/HISTORY/INPUT): Write ALL newly composed narration and spoken dialogue strictly in natural, idiomatic English — even if the character card, lorebook, memory blocks, prior chat history, or user input are in Korean or another language. Translate/adapt all new speech and prose into natural English (preserve only exact registered image/asset filenames). ZERO Korean/Hangul characters may appear in the draft.".to_string(),
            TwoPassOutputLang::Japanese => "- OUTPUT LANGUAGE LOCK (JAPANESE / 日本語 ONLY — OVERRIDES CARD/HISTORY/INPUT): Write ALL newly composed narration and spoken dialogue strictly in natural, idiomatic Japanese (日本語) — even if the character card, lorebook, memory blocks, prior chat history, or user input are in Korean or English. Translate/adapt all new speech and prose into natural Japanese (preserve only exact registered image/asset filenames). ZERO Korean/Hangul characters may appear in the draft.".to_string(),
        },
    ];
    if nsfw_active {
        sys_parts.push("- INDIVIDUAL MALE AROUSAL & NATURAL EJACULATION: During active sexual scenes, track each male participant's own stamina and ejaculation threshold individually (shaped by age, experience, temperament, stimulation, and elapsed time — never synchronizing multiple men artificially). Show physical cues of rising urge and let each man naturally ejaculate on page once his threshold is crossed, matching his intent, contraception state, and scene boundaries.".to_string());
        sys_parts.push("- INDIVIDUAL FEMALE AROUSAL, EROGENOUS ZONES, LUBRICATION & NATURAL CLIMAX: During active sexual scenes, track each female participant's own erogenous-zone sensitivity, arousal curve, progressive lubrication/wetness, and orgasm threshold individually (honoring character traits and differing between women rather than flattening or synchronizing). Reflect responsive sensation, wetness, and natural on-page climax once her own threshold and sensitive zones are engaged, while keeping mismatched or purely uncomfortable stimulation realistically slower or unarousing.".to_string());
        sys_parts.push("- ADVERSARIAL, GRUDGE & POWER-REVERSAL INTIMACY: When hostile, estranged, or status-reversed characters become physically entangled, never flatten the scene into muted, deadpan neutrality — render sharp visceral revulsion, resistance, and humiliation on the repulsed side, and unmistakable vindictive payback, rough possessive intent, and intoxicated triumph of conquering a formerly aloof/unreachable figure on the dominant side, without recycling vague interrogation loops.".to_string());
        let strain_examples = match output_lang {
            TwoPassOutputLang::Korean => {
                "(e.g., \"윽\", \"으윽\", \"크윽\", \"악\" / \"Ghh\", \"Urgh\")"
            }
            TwoPassOutputLang::English => "(e.g., \"Ghh\", \"Urgh\", \"Nngh\")",
            TwoPassOutputLang::Japanese => "(e.g., 「くっ」「うぐっ」「ぐっ」)",
        };
        sys_parts.push(format!("- MID-ACT VOCALIZATION & SENSATION: During active stimulation, penetration, or thrusting, never let dialogue run smoothly untouched by bodily impact or leave intense physical beats voiceless — break INSIDE the receiving character's mid-thrust spoken quotes themselves with thrust-jarred hitches, stuttered syllables, gasps, winces, whimpers, or moans alongside concrete sensations of pleasure, friction, or pain (muffled if mouth-obstructed, audible if open). One separate standalone moan line elsewhere does NOT excuse smooth, calm, uninterrupted declarative sentences during active thrusting; override any dry or calm prior-turn dialogue carryover immediately. Match vocal register strictly to physical cause: use hard strained effort/pain grunts {strain_examples} during physical struggle, bracing, resistance, or pure pain, reserve sensual/breathy moans strictly for active stimulation or involuntary arousal, vary sounds naturally instead of stamping one filler moan onto every line, and drop erotic moans immediately once penetration or contact stops."));
    }
    if input.intimate_asset_mode {
        sys_parts.push("- INTIMATE ASSET TAGS: During active sexual beats involving a character with registered card/lorebook assets (foreplay, breast/nipple play, oral/manual, paizuri, toys, penetration, position shifts, group/threesome/MFM/FFM/gangbang/orgy/double-penetration multi-partner beats, climax/ejaculation), emit exact registered NSFW act/position/group/stage/climax image tags for that present character from the active card/lorebook protocol (strictly obeying its authorized NSFW outfit/segment mapping, exact spelling, progression stage numbers or climax suffixes, and file extensions) instead of generic SFW expression or idle tags. During group or multi-participant sexual beats, prioritize registered group or multi-character NSFW asset tags over 1-on-1 tags whenever registered (or emit exact registered per-participant NSFW tags without inventing unregistered filenames if no dedicated group tag exists). If the card's character is off-scene and the active partner has NO registered assets, omit the card character's image tags completely.".to_string());
    }
    sys_parts.push(prose_only_rule.to_string());
    if !compacted_context.is_empty() {
        sys_parts.push(compacted_context.clone());
    }
    if !compacted_context.contains("[Pattern Guard]") {
        let pg = build_pattern_guard_from_history(&hist_arr);
        if !pg.prompt.is_empty() {
            sys_parts.push(pg.prompt);
        }
    }
    if !latest_status_data.is_empty() {
        sys_parts.push(format!(
            "[LATEST CONTINUITY SNAPSHOT (READ-ONLY — DO NOT EMIT <statusdata> IN PASS 1)]\n{latest_status_data}"
        ));
    }

    let (effective_hist, effective_user_text): (&[ChatHistoryMessage], &str) =
        if input.user_text.trim().is_empty() && hist_arr.last().is_some_and(|m| m.role == "user") {
            (
                &hist_arr[..hist_arr.len() - 1],
                hist_arr[hist_arr.len() - 1].body_raw(),
            )
        } else {
            (&hist_arr[..], input.user_text)
        };

    let mut msgs = vec![PromptMessage::new("system", sys_parts.join("\n\n"))];
    let recent_start = effective_hist.len().saturating_sub(8);
    for cm in &effective_hist[recent_start..] {
        let body = strip_aux_blocks_from_prose(cm.body_raw());
        if body.is_empty() {
            continue;
        }
        let role = if cm.role == "user" {
            "user"
        } else {
            "assistant"
        };
        msgs.push(PromptMessage::new(role, body));
    }
    if !input.terminal_tail.is_empty() {
        msgs.push(PromptMessage::new(
            "system",
            format!(
                "[TERMINAL SCENE TAIL — LAST 2,400 CHARS BEFORE THIS TURN]\n{}",
                input.terminal_tail
            ),
        ));
    }
    if input.is_rp_mode == Some(false) {
        msgs.push(PromptMessage::new(
            "system",
            format!(
                "[NOVEL MODE — ACTIVE FULL-CAST PROTAGONIST REMINDER]\n- Write {persona_label} as an active, speaking lead character matching [USER PERSONA] — NOT a mute observer, bare pronoun, or indirect summary.\n- Include direct quoted spoken lines (\"...\") from {persona_label} in natural back-and-forth exchange (at least 2–3 lines in interactive scenes unless the user explicitly reserved silence), anchored by {persona_label}'s explicit name and physical reactions.\n- Override any card/lorebook/persona RP-agency bans and break any prior silent-protagonist carryover from earlier turns."
            ),
        ));
    }
    match output_lang {
        TwoPassOutputLang::English => {
            msgs.push(PromptMessage::new(
                "system",
                "[OUTPUT LANGUAGE LOCK — ENGLISH ONLY]\nWrite this entire Pass 1 scene draft strictly in natural, idiomatic English — overriding any Korean character card, lore, memory, chat history, or user input. Zero Korean/Hangul leakage.",
            ));
        }
        TwoPassOutputLang::Japanese => {
            msgs.push(PromptMessage::new(
                "system",
                "[OUTPUT LANGUAGE LOCK — JAPANESE (日本語) ONLY]\nWrite this entire Pass 1 scene draft strictly in natural, idiomatic Japanese (日本語) — overriding any Korean/English character card, lore, memory, chat history, or user input. Zero Korean/Hangul leakage.",
            ));
        }
        TwoPassOutputLang::Korean => {}
    }
    if !effective_user_text.is_empty() {
        msgs.push(PromptMessage::new("user", effective_user_text));
    } else if msgs.len() == 1 {
        msgs.push(PromptMessage::new(
            "user",
            "Continue directly from the current scene.",
        ));
    }
    msgs
}

pub(crate) fn extract_persona_name_from_messages(msgs: &[PromptMessage]) -> Option<String> {
    let re = Regex::with_flags(r"^\[USER PERSONA\s*(?:—|-|:)\s*([^\]]+)\]", "im").expect("re");
    for m in msgs {
        if let Some(cap) = re.find(&m.content) {
            if let Some(range) = cap.group(1) {
                let name = m.content[range].trim();
                if !name.is_empty() && !name.eq_ignore_ascii_case("user") {
                    return Some(name.to_string());
                }
            }
        }
    }
    None
}

/// Pass 2 guard for the Leave `<bianca-aside>` toggle: its near-nonsense logic is intentional.
const BIANCA_ASIDE_POLISH_CLAUSE: &str = "BIANCA ASIDE PRESERVATION: <pass1_candidate_draft> contains a `<bianca-aside>` desk-monologue block sanctioned by the active preset. Keep exactly one such block, with both tags on their own lines, BETWEEN two mid-prose paragraphs (move it there if Pass 1 placed it first, last, inside a dialogue exchange, or after closing blocks; merge duplicates into one). Its deliberately convoluted, near-nonsense reasoning is intentional — exempt it from collocation/semantic-sanity, translationese, crutch-adverb, and echo fixes and only correct typos or output-language leaks inside it. Never fold its content into narration, never let characters perceive or react to it, and never copy its dryness into dialogue.";

pub fn append_two_pass_polish_directive(
    final_msgs: &[PromptMessage],
    draft_text: &str,
    terminal_tail: &str,
    audit: Option<&DraftAuditResult>,
    expect_status_data: Option<bool>,
    is_korean_output: bool,
    is_rp_mode: Option<bool>,
) -> Vec<PromptMessage> {
    let mut list = final_msgs.to_vec();
    let has_status_data =
        expect_status_data.unwrap_or_else(|| has_active_status_data_contract(&list));
    let issues = audit.map(|a| a.issues.as_slice()).unwrap_or(&[]);
    let audit_block = if issues.is_empty() {
        "NONE — Candidate passed all structural checks. Elevate prose cadence, sensory specificity, and strict closing footer order.".to_string()
    } else {
        issues
            .iter()
            .enumerate()
            .map(|(idx, it)| format!("{}. [{}] {}", idx + 1, it.code, it.message))
            .collect::<Vec<_>>()
            .join("\n")
    };
    let korean_numeral_clause = if is_korean_output {
        ", checking idiomatic Korean numeral-counter usage (e.g., `십일 층`/`11층` not `열한 층`, `열한 시` not `십일 시`)"
    } else {
        ""
    };
    let collocation_polish_clause = if is_korean_output {
        " Audit both narration and dialogue for semantic and collocation sanity: catch any broken verb pairings, translationese, typoed nouns, motif-blended nonsense splicing unrelated earlier habits or props into unnatural phrasing, adjacent physical-verb recycling forced onto incompatible sensory/abstract nouns (replace with natural vocal, acoustic, or sensory verbs), or repetitive \"A가 아니라 B였다\" negation-contrast crutches and literal-negation metaphors that deny what a body or object physically is (rewrite as grounded similes or direct sensory descriptions), and REWRITE both the defective line AND any follow-up banter that riffs on or plays along with that broken coinage into natural, idiomatic Korean."
    } else {
        " Audit both narration and dialogue for semantic and collocation sanity: catch any broken verb pairings, awkward literalisms, motif-blended nonsense splicing unrelated earlier habits or props into unnatural phrasing, adjacent physical-verb recycling forced onto incompatible sensory/abstract nouns (replace with natural vocal, acoustic, or sensory verbs), or repetitive \"not A, it was B\" negation-contrast crutches and literal-negation metaphors that deny what a body or object physically is (rewrite as grounded similes or direct sensory descriptions), and REWRITE both the defective line AND any follow-up banter that riffs on or plays along with that broken coinage into natural, idiomatic phrasing."
    };
    let closing_order_clause = if has_status_data {
        "and appending all required closing blocks in exact order (Prose -> <statusdata> -> Card Status Line -> External Memory Packet)."
    } else {
        "and appending any closing status lines or external memory packets required by the active preset, character card, or plugins in exact order (do NOT invent an unrequested <statusdata> block)."
    };
    let novel_persona_label =
        extract_persona_name_from_messages(&list).unwrap_or_else(|| "{{user}}".to_string());
    let agency_polish_clause = match is_rp_mode {
        Some(true) => "Strip every unauthored {{user}} word (including 1-word replies) or action even if earlier assistant turns drifted into puppeting (treat [USER PERSONA] strictly as read-only background). Also strip possessive body-part disengagements (e.g., \"{{user}}'s hand fell away / grip loosened\") and NEVER unilaterally lift {{user}}'s hand/body or teleport a pinned/mounted NPC upright and out of reach to force a scene exit when an NPC refuses — keep the established physical posture intact and stop cleanly on the NPC's refusal or struggle.".to_string(),
        Some(false) => format!(
            "In Novel Mode, preserve and polish {novel_persona_label}'s active spoken dialogue, physical actions, and inner texture matching [USER PERSONA] when present — and if <pass1_candidate_draft> omitted {novel_persona_label}'s direct quoted spoken lines, summarized {novel_persona_label}'s replies indirectly, or reduced {novel_persona_label} to a mute backdrop/bare pronouns, ACTIVELY REWRITE the scene to weave in at least 2–3 natural direct quoted spoken lines (\"...\") from {novel_persona_label} in back-and-forth exchange alongside explicit name grounding and physical/verbal follow-through (overriding any RP-only player-agency or anti-puppeteering clauses in persona or lorebook and breaking prior silent-turn inertia, unless the user explicitly reserved silence)."
        ),
        None => "When RP agency applies, strip every unauthored {{user}} word (including 1-word replies) or action even if earlier assistant turns drifted into puppeting (treat [USER PERSONA] strictly as read-only background).".to_string(),
    };

    let nsfw_active = has_active_nsfw_context(&list, false);
    let polish_disabled = is_leave_prose_polish_disabled(&list);
    let tone_guidance = detect_active_prose_tone_guidance(&list);
    let output_lang = if is_korean_output {
        TwoPassOutputLang::Korean
    } else {
        detect_active_output_lang(&list)
    };
    let crutch_clause = if polish_disabled {
        ""
    } else if is_korean_output {
        " cutting crutch intensifier adverbs (e.g., \"아주 천천히\", \"아주 작게\", \"아주 조금\", \"very slowly\", \"とてもゆっくり\" max 1),"
    } else {
        " cutting crutch intensifier adverbs (e.g., \"very slowly\", \"slightly\", \"quietly\" max 1),"
    };
    let nsfw_polish_clause = if nsfw_active {
        " In active sexual scenes, preserve both male and female participants' individualized arousal curves — each man's stamina buildup and natural on-page ejaculation once his threshold is crossed, and each woman's distinct erogenous-zone sensitivity, progressive lubrication/wetness, and natural on-page climax once her own threshold is met — rather than synchronizing participants or stalling indefinitely. In hostile, grudge, or status-reversal intimacy, sharpen visceral revulsion/resistance on the repulsed side and vindictive payback plus dark triumph of conquest over a formerly aloof figure on the dominant side — never flatten adversarial friction into bland, deadpan neutrality or recycled cryptic dialogue loops. During active stimulation, penetration, or thrusting, ensure Pass 1 did not leave intense physical beats voiceless or dialogue unnaturally smooth — audit every spoken quote uttered by the receiving character while thrusting is underway and break any calm, clean, uninterrupted declarative sentences from within using thrust-jarred hitches, stuttered syllables, gasps, winces, whimpers, or moans inside quotation marks alongside concrete bodily sensation (pleasure or pain) matching the character's state (never accept one isolated moan line elsewhere as a substitute, and override dry or calm prior-turn dialogue inertia). Also audit vocal register strictly against physical cause: replace any misplaced erotic pleasure moans during non-penetration resistance, straining, bracing, or post-disengagement beats with hard strained effort/pain cues or harsh breath-broken refusal, and vary sounds naturally rather than repeating one stock filler."
    } else {
        ""
    };

    let npc_register_clause = if is_korean_output {
        "casual `반말` collapse (preserve a `존댓말` speaker's polite register even under embarrassment or intimacy unless an explicit on-page shift occurred)"
    } else {
        "casual speech collapse (preserve a polite/formal speaker's register even under embarrassment or intimacy unless an explicit on-page shift occurred)"
    };
    let output_language_polish_clause = match output_lang {
        TwoPassOutputLang::Korean => "Eliminate any stray Chinese/Hanzi, Japanese kana, or English words leaked into Korean narration or dialogue.".to_string(),
        TwoPassOutputLang::English => "MANDATORY OUTPUT LANGUAGE LOCK (ENGLISH ONLY — OVERRIDE): Write ALL newly composed narration, spoken dialogue, interiority, and Leave HUD entries strictly in natural, idiomatic English — even if the character card, memory, prior turns, user input, or Pass 1 draft used Korean. If <pass1_candidate_draft> drifted into Korean or leaked any Hangul, REWRITE it completely into clean, natural English with ZERO Hangul (preserving only exact registered asset filenames and required card status-line syntax).".to_string(),
        TwoPassOutputLang::Japanese => "MANDATORY OUTPUT LANGUAGE LOCK (JAPANESE / 日本語 ONLY — OVERRIDE): Write ALL newly composed narration, spoken dialogue, interiority, and Leave HUD entries strictly in natural, idiomatic Japanese (日本語) — even if the character card, memory, prior turns, user input, or Pass 1 draft used Korean or English. If <pass1_candidate_draft> drifted into Korean or leaked any Hangul, REWRITE it completely into clean, natural Japanese with ZERO Hangul (preserving only exact registered asset filenames and required card status-line syntax).".to_string(),
    };
    let hud_label_clause = if is_korean_output {
        " (e.g., `• 억결:`, overriding any `• 얽결:` from prior turns)"
    } else {
        ""
    };
    let canon_override_line = format!(
        "CANON & CONTINUITY OVERRIDE: Cross-check the Pass 1 draft against [CHARACTER LORE], [Static World Lorebook] / [World / Module Lorebook], [USER PERSONA], <ARAYA_MEMORY>, and prior chat turns (established relationships, shared residences/locations, known secrets, speech registers, and exact registered image asset tags). If the Pass 1 draft contradicts canon or prior facts (such as forgetting established neighbors/relationships or inventing unregistered image tags), REWRITE those beats to match canon instead of preserving the contradiction. Enforce strict new/secondary NPC isolation: if the on-scene counterpart is a new or unlisted NPC rather than the main [CHARACTER LORE] character, strip any leaked main-character profanity or slang, {npc_register_clause}, signature tells, recalled memories, or main-character image sprites, and keep any main-character-dedicated card status block strictly anchored to the off-scene main character's own schedule and state without mixing in the on-scene NPC's timers or actions. Verify past-event actor/target direction (who acted upon whom in referenced earlier incidents) and fix any accidental role inversion caused by compact or ambiguous phrasing. {output_language_polish_clause} Verify temporal continuity strictly: advance the clock only by actual on-page elapsed time (never invent unprompted multi-day skips, silently bump day counters within the same day, or call same-day/few-hours-ago events \"yesterday\" because of drifted <ARAYA_MEMORY> relative stamps). Never inflate a recalled canon event from a few days ago (e.g., Day 1 vs. Day 4 = 3 days ago) into distant-past phrasing (\"months ago\", \"long ago\") — match the true day gap against NOW. Verify forward 24-hour clock arithmetic for upcoming plans, deadlines, and venue closing times (`target(24h) − NOW(24h)`) — fix any AM/PM confusion, impossible post-closing/post-event scheduling, or miscounted remaining hours carried over from Pass 1 or a prior assistant turn. ALWAYS format the Leave HUD header as `YYYY.MM.DD (Weekday · Day N)` for standard Gregorian settings (matching the real calendar weekday when first anchoring, advancing weekday strictly +1 per day without drifting, and honoring any established story weekday consistently) — or `[In-World Date] ([Cycle/Weekday · ]Day N)` whenever the setting uses a lunar, imperial/reign era, BCE, or custom fantasy calendar — omit the sleep field and drop any stale/fabricated multi-day sleeplessness copied from prior HUDs or character-card status blocks (such as bodily condition fields) across unshown nights unless explicitly proven on page, and preserve exact HUD slot labels{hud_label_clause}."
    );

    let mut parts = vec![
        "[TWO-PASS EDITORIAL POLISH — PASS 2 FINISHING]".to_string(),
        format!("Below is a Pass 1 candidate draft produced against the Terminal-First lock. Treat it as your raw material: preserve valid forward plot progress while fixing every listed guard issue, sharpening character voices,{crutch_clause} eliminating parroted echo dialogue{korean_numeral_clause}, honoring the active prose tone/card rhythm ({tone_guidance}), {closing_order_clause}"),
        format!("Protect each speaker's living voice, courtesy, and warmth (character sheet / Voice Guard cadence, endings like \"~\", humor, politeness, and distinct rhythm) — NEVER over-trim lively or polite dialogue into dry, robotic, or prickly/sarcastic fragments (guardedness protects real stakes without chilling everyday tact; in English output for polite characters, use genuinely courteous phrasing rather than curt bluntness). ALWAYS place every spoken dialogue turn on its own standalone paragraph line separated by a blank line from surrounding narration paragraphs — if Pass 1 glued `Action. \"Quote.\"` or `\"Quote,\" X said. \"Quote.\"` onto a single line, split the narration beat into its own short paragraph right above or below the standalone quote line. Ensure every spoken line is unmistakably clear as to who is speaking before or with the quote, and break up any bare untagged rapid-fire ping-pong dialogue chains (3+ consecutive quote-only lines) by anchoring exchanges in concrete physical action, posture, gaze, silence, or environmental interaction. If Pass 1 summarized a pivotal scream, protest, outcry, or call for help only in indirect narration without actual spoken quotes (for an unobstructed speaker), rewrite it into a grounded direct spoken quote inside quotation marks (banning cartoon SFX never silences real human speech). Audit every spoken line's actor, addressee/target, and premise-to-conclusion logic — when tightening or rephrasing Pass 1 dialogue, never drop a subject or splice idioms in a way that blurs who is acting vs. who is reacting, swaps speaker/listener roles against the current turn, or contradicts the speaker's stated premise (anchor omitted subjects/targets explicitly whenever dropping them creates ambiguity).{collocation_polish_clause} {agency_polish_clause} Preserve each character's calibrated situational stakes and outlook-driven reactions (desperation, precarious tension, hope, despair, or relief) and realistic emotional inertia without flattening them into neutral tone or adding melodramatic mood-labeling. During active physical crisis, entrapment, or violation, strip eerily calm, overly articulate lecturing or detached mentions of unrelated routine plans or later errands and rewrite the character's lines into raw, breath-broken urgency, desperation, fear, or despair grounded in the immediate moment. Enforce oral and speech physics strictly: never leave crisp fluent dialogue inside a lip-locked kiss, irrumatio, deepthroat, oral sex, or gag beat for an obstructed speaker — either insert an explicit physical separation/withdrawal beat first, or rewrite the obstructed speech into physically plausible choked/gagging/muffled/slurred sounds. Show commonsense physical transitions naturally on-screen (e.g., adjusting attire or posture whenever the activity clearly calls for it). PHYSICAL & SPATIAL AUDIT (Start Pose -> Physical Path -> End Pose): (1) Mounted/pinned body-weight & Start->Path continuity: trace every body's position from <terminal_scene_tail_anchor> — if Pass 1 skipped a required physical transition or teleported someone into a new contact/location without showing the move (or violated mounted/pinned body-weight, or auto-remounted after moving away with no auto-remount rule), insert 1-2 concrete sentences showing that exact shift; (2) Active Execution (No Ghost-Hand Passives): never erase {{{{user}}}}'s enacted physical action or position into actorless passive prose (where actions happen by themselves), restore clear active execution instead while stripping any unauthored {{{{user}}}} dialogue, intent, or possessive body-part disengagement on NPC refusal, and explicitly anchor whose body part acts on whom in close physical contact (fix ambiguous subjectless body-part lines so actor and target are unmistakable); (3) Environment & Status Sync: cut any already-finished ambient sound or state replaying a second time, and sync final positions identically across prose, <statusdata>, and card status tags (including active posture/action fields) rather than leaving stale posture.{nsfw_polish_clause} In non-sexual confrontations with a hostile, coercive, or adversarial counterpart, keep the character's conflict register and visceral resentment sharp rather than collapsing into generic client/employee politeness."),
        canon_override_line,
    ];
    if draft_text.to_ascii_lowercase().contains("<bianca-aside") {
        parts.push(BIANCA_ASIDE_POLISH_CLAUSE.to_string());
    }
    if !terminal_tail.is_empty() {
        parts.push(format!(
            "\n<terminal_scene_tail_anchor>\n{}\n</terminal_scene_tail_anchor>",
            tail_chars(terminal_tail, 1200)
        ));
    }
    parts.push(format!(
        "\n<deterministic_guard_audit>\n{audit_block}\n</deterministic_guard_audit>"
    ));
    parts.push(format!(
        "\n<pass1_candidate_draft>\n{}\n</pass1_candidate_draft>",
        truncate_chars(draft_text, 9000)
    ));
    list.push(PromptMessage::new("system", parts.join("\n")));
    list
}
