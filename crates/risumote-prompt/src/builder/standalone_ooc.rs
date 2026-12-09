// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! Standalone OOC prompt message assembly.

#[allow(unused_imports)]
use super::*;

/// Assembles prompt messages for Standalone OOC mode (`<ooc>...</ooc>` assistant mode).
pub fn build_standalone_ooc_prompt_messages(input: &StandaloneOocInput<'_>) -> Vec<PromptMessage> {
    let p_code = if input.persona_mode == "2" { "2" } else { "1" };
    let lang_code = if input.output_lang.trim().is_empty() {
        "0"
    } else {
        input.output_lang.trim()
    };
    let mut remote_toggles = BTreeMap::new();
    remote_toggles.insert("toggle_ooc_mode".to_string(), p_code.to_string());
    remote_toggles.insert("toggle_output_lang".to_string(), lang_code.to_string());

    let mut msgs = build_direct_prompt_messages(&DirectPromptInput {
        preset: None,
        snap: input.snap,
        history_messages: input.history_messages,
        user_text: input.user_text,
        staged_user_chat_id: "",
        remote_toggle_values: Some(&remote_toggles),
        config_direct_preset_id: input.config_direct_preset_id,
        config_preset_toggles: input.config_preset_toggles,
        disabled_lore_uids: input.disabled_lore_uids,
        enabled_module_lore_uids: input.enabled_module_lore_uids,
        pinned_lore_uids: input.pinned_lore_uids,
        model_name: "",
        selected_ooc_entries: &[],
        ooc_thread_entries: input.ooc_thread_entries,
        disable_guards: false,
    });

    let persona_line = if p_code == "1" {
        "- ACTIVE OOC PERSONA: Warm, attentive, articulate creative co-writer assistant. Help the user brainstorm plot arcs, check character consistency, review pacing, or verify past story facts clearly and warmly."
    } else {
        "- ACTIVE OOC PERSONA: Objective OOC Assistant. Speak as a concise, neutral, clear OOC assistant. Answer questions, analyze plot/character continuity, and discuss writing direction directly without extra theatrical filler."
    };
    let lang_line = match lang_code {
        "1" => "- OUTPUT LANGUAGE: Respond in natural English.",
        "2" => "- OUTPUT LANGUAGE: Respond in natural Japanese.",
        _ => "- OUTPUT LANGUAGE: Respond in natural Korean.",
    };
    let ooc_header = [
        "[LIBRARIAN_OOC_MODE:ACTIVE]",
        "[RISUMOTE OOC MODE — OUT-OF-CHARACTER ASSISTANT]",
        "Stop all in-world narrative prose, scene continuation, character roleplay, and HUD/status emission. You are now speaking directly with the user Out-Of-Character (OOC).",
        persona_line,
        lang_line,
        "- OOC OUTPUT ENVELOPE & FORMAT RULES:",
        "  - Wrap your ENTIRE visible response inside <ooc>...</ooc> tags (start directly with <ooc> and end with </ooc>).",
        "  - Do NOT write in-world story prose, do NOT emit status/HUD blocks or character-card status lines, and do NOT emit any external memory write packets.",
        "  - Ground factual answers strictly in injected read-only memory blocks (`<ARAYA_MEMORY>`, LIBRA, HAYAKU, Flashback) and visible recent chat (citing exact dates, turn numbers, locations, or scenes when available). Never fabricate or guess unverified past dates or events.",
    ]
    .join("\n");

    let roleplay_lead_re =
        Regex::with_flags(r"^You are roleplaying as [^\n]*\n?", "i").expect("re");
    if msgs.first().is_some_and(|m| m.role == "system") {
        let cur = msgs[0].content.clone();
        msgs[0].content = if roleplay_lead_re.find(&cur).is_some() {
            regex_replace_all(&roleplay_lead_re, &cur, &format!("{ooc_header}\n\n"))
        } else {
            cur
        };
    } else {
        msgs.insert(0, PromptMessage::new("system", ooc_header));
    }

    msgs.push(PromptMessage::new(
        "system",
        [
            "[OOC COMMITMENT LOCK — DIRECT REPLY]",
            "- Respond directly to the user's latest OOC message inside <ooc>...</ooc>.",
            "- Omit all narrative prose, <thinking>/<Thoughts> tags, status/HUD blocks, character-card status lines, and trailing memory write packets.",
            "- Ground factual answers strictly in injected read-only memory blocks and visible recent chat; if a detail is absent, state honestly that it was not found rather than guessing.",
        ]
        .join("\n"),
    ));
    msgs
}
