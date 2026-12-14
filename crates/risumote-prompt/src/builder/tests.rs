// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
use std::path::PathBuf;

use super::*;
use risumote_core::risup::decode_risup_preset;

#[test]
fn builds_direct_prompt_from_bundled_leave_risup_preset() {
    let path =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../prompt/Leave_RisuAI_Preset.risup");
    let raw_bytes = std::fs::read(&path).expect("Leave_RisuAI_Preset.risup present");
    let decoded = decode_risup_preset(&raw_bytes).expect("decode leave preset");
    let mut preset: PresetData = serde_json::from_value(decoded).expect("deserialize leave preset");
    preset.id = LEAVE_PRESET_ID.to_string();

    let snap = PromptSnapshot {
        char_index: Some(0),
        char_name: "서연".to_string(),
        char_context: Some(CharContext {
            name: "서연".into(),
            desc: "{{char}} lives in Seoul with {{user}}.".into(),
            persona_name: "민수".into(),
            persona_prompt: "Calm software engineer.".into(),
            ..Default::default()
        }),
        ..Default::default()
    };
    let history = vec![ChatHistoryMessage {
        index: Some(0),
        role: "char".into(),
        raw: Some("창밖으로 비가 내리고 있었다.".into()),
        chat_id: Some("c0".into()),
        ..Default::default()
    }];
    let mut remote = BTreeMap::new();
    remote.insert("toggle_output_lang".to_string(), "0".to_string());

    let msgs = build_direct_prompt_messages(&DirectPromptInput {
        preset: Some(&preset),
        snap: Some(&snap),
        history_messages: &history,
        user_text: "우산 챙겼어?",
        staged_user_chat_id: "u1",
        remote_toggle_values: Some(&remote),
        model_name: "claude-3-7-sonnet",
        ..Default::default()
    });

    assert!(msgs.len() >= 4, "expected structured preset messages");
    let all_text = msgs
        .iter()
        .map(|m| m.content.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(all_text.contains("서연 lives in Seoul with 민수."));
    assert!(all_text.contains("우산 챙겼어?"));
    assert!(all_text.contains("[LONG-TERM MEMORY USAGE — DEFAULT / NATIVE & EXTERNAL MEMORY]"));
    assert!(all_text.contains("NEW-CHARACTER & OFF-SCENE ISOLATION LOCK"));
    assert!(
        all_text.contains("REGISTERED ASSET NAME FIDELITY"),
        "exact asset-name rule must apply without the intimate asset toggles"
    );
    assert!(!all_text.contains("{{char}}"));
    assert!(!all_text.contains("{{user}}"));
    assert!(msgs.iter().any(|m| m.cache_point == Some(true)));

    // Verify English (1) and Japanese (2) modes emit zero Hangul characters from Leave preset
    for lang in ["1", "2"] {
        let en_snap = PromptSnapshot {
            char_index: Some(0),
            char_name: "Alice".to_string(),
            char_context: Some(CharContext {
                name: "Alice".into(),
                desc: "{{char}} works at a cafe.".into(),
                persona_name: "Leo".into(),
                persona_prompt: "Regular visitor.".into(),
                ..Default::default()
            }),
            ..Default::default()
        };
        let mut lang_remote = BTreeMap::new();
        lang_remote.insert("toggle_output_lang".to_string(), lang.to_string());
        lang_remote.insert("toggle_writing_mode".to_string(), "1".to_string());
        lang_remote.insert("toggle_pipeline_mode".to_string(), "2".to_string());
        lang_remote.insert("toggle_nsfw_mode".to_string(), "3".to_string());
        lang_remote.insert("toggle_sub_intimacy".to_string(), "1".to_string());
        lang_remote.insert("toggle_sub_intimacy_asset".to_string(), "1".to_string());
        let lang_msgs = build_direct_prompt_messages(&DirectPromptInput {
            preset: Some(&preset),
            snap: Some(&en_snap),
            history_messages: &[],
            user_text: "Hello.",
            staged_user_chat_id: "u1",
            remote_toggle_values: Some(&lang_remote),
            model_name: "claude-3-7-sonnet",
            ..Default::default()
        });
        let joined = lang_msgs
            .iter()
            .map(|m| m.content.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        assert!(
            !joined
                .chars()
                .any(|c| ('\u{AC00}'..='\u{D7A3}').contains(&c)),
            "unexpected Hangul leak in output_lang={lang}"
        );
    }
}

#[test]
fn builds_standalone_ooc_prompt_wrapping_header_and_lock() {
    let snap = PromptSnapshot {
        char_name: "서연".into(),
        ..Default::default()
    };
    let msgs = build_standalone_ooc_prompt_messages(&StandaloneOocInput {
        snap: Some(&snap),
        user_text: "방금 장면 턴 정리해줘",
        persona_mode: "2",
        output_lang: "1",
        ..Default::default()
    });
    assert!(msgs[0].content.contains("[LIBRARIAN_OOC_MODE:ACTIVE]"));
    assert!(msgs[0].content.contains("Objective OOC Assistant"));
    assert!(msgs[0].content.contains("Respond in natural English."));
    assert!(msgs
        .last()
        .expect("lock")
        .content
        .contains("[OOC COMMITMENT LOCK — DIRECT REPLY]"));
}

#[test]
fn deserializes_real_pc_snapshot_with_negative_first_message_index_and_nulls() {
    let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../prompt/Leave_RisuAI_Preset.risup");
    let raw_bytes = std::fs::read(&path).expect("Leave_RisuAI_Preset.risup present");
    let decoded = decode_risup_preset(&raw_bytes).expect("decode leave preset");
    let mut preset: PresetData = serde_json::from_value(decoded).expect("deserialize leave preset");
    preset.id = LEAVE_PRESET_ID.to_string();

    let snap_json: serde_json::Value = serde_json::from_str(
        r#"{
        "charName": "Kaguya",
        "charIndex": 15,
        "chatIndex": 0,
        "fmIndex": -1,
        "totalMessages": 2,
        "globalToggleValues": null,
        "localToggleValues": {},
        "customToggleBlocks": [{ "syntax": null }],
        "useLocallySetGlobalVariables": false,
        "chatVariables": {},
        "messages": [
            {
                "index": -1,
                "role": "char",
                "text": "Opening greeting",
                "raw": "Opening greeting",
                "isFirstMessage": true,
                "disabled": null
            },
            {
                "index": 0,
                "role": "user",
                "text": "Visit with cake",
                "raw": "Visit with cake",
                "chatId": "u0"
            }
        ],
        "charContext": {
            "charId": "1411b676",
            "name": "Kaguya",
            "desc": "{{char}} lives on the moon and plays games.",
            "personality": null,
            "scenario": null,
            "systemPrompt": null,
            "note": null,
            "memory": null,
            "depthPrompt": null,
            "loreDepth": 10.0,
            "loreTokenBudget": 16000.0,
            "loreRecursive": true,
            "loreFullWord": false,
            "fmIndex": -1,
            "totalChatMessages": 2.0,
            "personaName": "Iroha",
            "personaPrompt": "Music producer living in Tokyo.",
            "charAssetNames": ["kaguya_smile.png", "kaguya_cake.png"],
            "emotionNames": null,
            "moduleAssetMap": { "lightboard": ["lb_bg.png"] },
            "loreEntries": [
                {
                    "uid": "char:asset-guide",
                    "source": "char",
                    "key": "",
                    "secondkey": null,
                    "comment": "Asset Guide",
                    "content": "Available images: kaguya_smile.png, kaguya_cake.png. Assets JSON={{assetlist}}",
                    "insertorder": 100.0,
                    "alwaysActive": true,
                    "selective": false,
                    "useRegex": false,
                    "enabled": true
                }
            ]
        }
    }"#,
    )
    .expect("valid JSON fixture");

    let snap: PromptSnapshot =
        serde_json::from_value(snap_json).expect("real PC snapshot must deserialize cleanly");
    assert_eq!(snap.messages[0].index, Some(-1));
    assert!(snap.char_context.is_some());

    let history = select_source_history_for_turn(None, Some(&snap), None);
    let msgs = build_direct_prompt_messages(&DirectPromptInput {
        preset: Some(&preset),
        snap: Some(&snap),
        history_messages: &history,
        user_text: "",
        model_name: "deepseek-v4.1-flash:1017-cloud",
        ..Default::default()
    });

    let joined = msgs
        .iter()
        .map(|m| m.content.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        joined.contains("[Character Description]") && joined.contains("Kaguya lives on the moon"),
        "missing character description in assembled prompt"
    );
    assert!(
        joined.contains("Available images: kaguya_smile.png, kaguya_cake.png"),
        "missing asset lorebook entry in assembled prompt"
    );
    assert!(
        joined.contains("kaguya_smile.png") && joined.contains("kaguya_cake.png"),
        "missing charAssetNames evaluation"
    );
    assert!(
        joined.contains("Iroha") && joined.contains("Music producer living in Tokyo."),
        "missing persona prompt"
    );
}

#[test]
fn select_source_history_excludes_rerolled_turn_when_chat_obj_truncated() {
    let truncated_chat = serde_json::json!({
        "message": [
            { "role": "user", "data": "첫 인사", "chatId": "u0" },
            { "role": "char", "data": "응답 1", "chatId": "c1" },
            { "role": "user", "data": "과자 골라주세요", "chatId": "u2" }
        ]
    });
    // Real snapshot still contains the old assistant message being rerolled at index 2 (or 3)
    // plus an opening greeting at index -1.
    let snap_json = serde_json::json!({
        "charName": "세령",
        "fmIndex": -1,
        "messages": [
            { "index": -1, "role": "char", "text": "오프닝", "raw": "오프닝", "isFirstMessage": true },
            { "index": 0, "role": "user", "text": "첫 인사", "raw": "첫 인사", "chatId": "u0" },
            { "index": 1, "role": "char", "text": "응답 1", "raw": "응답 1", "chatId": "c1" },
            { "index": 2, "role": "user", "text": "과자 골라주세요", "raw": "과자 골라주세요", "chatId": "u2" },
            { "index": 3, "role": "char", "text": "리롤될 이전 응답", "raw": "리롤될 이전 응답", "chatId": "c3" }
        ]
    });
    let snap: PromptSnapshot = serde_json::from_value(snap_json).expect("snap deserializes");

    // Reroll at msg_index = 3: truncated chat_obj has 3 messages (0,1,2) while snap has 5 (-1,0,1,2,3)
    let selected = select_source_history_for_turn(Some(&truncated_chat), Some(&snap), Some(3));
    let texts: Vec<&str> = selected.iter().map(|m| m.body_raw()).collect();
    assert_eq!(
        texts,
        vec!["오프닝", "첫 인사", "응답 1", "과자 골라주세요"]
    );
    assert!(!texts.contains(&"리롤될 이전 응답"));
}

#[test]
fn leave_preset_situational_appraisal_aide_toggles_and_i18n_hud() {
    let path =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../prompt/Leave_RisuAI_Preset.risup");
    let raw_bytes = std::fs::read(&path).expect("Leave_RisuAI_Preset.risup present");
    let decoded = decode_risup_preset(&raw_bytes).expect("decode leave preset");
    let mut preset: PresetData = serde_json::from_value(decoded).expect("deserialize leave preset");
    preset.id = LEAVE_PRESET_ID.to_string();

    let default_vars = parse_preset_default_toggles(
        preset.effective_toggle_syntax(),
        preset.effective_default_variables(),
    );
    assert_eq!(
        default_vars
            .get("toggle_sub_situation_appraisal")
            .map(String::as_str),
        Some("1"),
        "default toggle_sub_situation_appraisal must be 1"
    );

    let snap = PromptSnapshot {
        char_index: Some(0),
        char_name: "Seoyeon".to_string(),
        char_context: Some(CharContext {
            name: "Seoyeon".into(),
            desc: "Quiet archivist.".into(),
            persona_name: "Minho".into(),
            persona_prompt: "Investigative reporter.".into(),
            ..Default::default()
        }),
        ..Default::default()
    };
    let history = vec![ChatHistoryMessage {
        index: Some(0),
        role: "char".into(),
        raw: Some("The vault door clicked shut.".into()),
        chat_id: Some("c0".into()),
        ..Default::default()
    }];

    let run_case = |pairs: &[(&str, &str)]| -> Vec<PromptMessage> {
        let mut remote = BTreeMap::new();
        for (k, v) in pairs {
            remote.insert((*k).to_string(), (*v).to_string());
        }
        build_direct_prompt_messages(&DirectPromptInput {
            preset: Some(&preset),
            snap: Some(&snap),
            history_messages: &history,
            user_text: "Check the lock.",
            staged_user_chat_id: "u1",
            remote_toggle_values: Some(&remote),
            model_name: "claude-3-7-sonnet",
            ..Default::default()
        })
    };

    let join_sys = |msgs: &[PromptMessage]| -> String {
        msgs.iter()
            .filter(|m| m.role == "system")
            .map(|m| m.content.as_str())
            .collect::<Vec<_>>()
            .join("\n")
    };

    // 1) Default KO (pipeline_mode=1)
    let ko_msgs = run_case(&[("toggle_output_lang", "0"), ("toggle_pipeline_mode", "1")]);
    let ko_sys = join_sys(&ko_msgs);
    assert!(ko_sys.contains("[SUB-AIDE: Situational Appraisal & Outlook Response]"));
    assert!(ko_sys.contains("per-cast outlook"));
    assert!(ko_sys.contains("outlook & inertia"));
    assert!(ko_sys.contains("• 국면:"));
    assert!(!ko_sys.contains("{{#if"));
    assert!(!ko_sys.contains("{{/if}}"));
    assert!(!ko_sys.contains("{{getglobalvar::"));

    // 2) Pipeline Mode 2
    let m2_msgs = run_case(&[("toggle_output_lang", "0"), ("toggle_pipeline_mode", "2")]);
    let m2_sys = join_sys(&m2_msgs);
    assert!(m2_sys.contains("per-cast outlook"));
    assert!(m2_sys.contains("· Outlook & inertia"));

    // 3) EN (output_lang=1) — zero Hangul in Leave system blocks
    let en_msgs = run_case(&[("toggle_output_lang", "1"), ("toggle_pipeline_mode", "1")]);
    let en_sys = join_sys(&en_msgs);
    assert!(en_sys.contains("[SUB-AIDE: Situational Appraisal & Outlook Response]"));
    assert!(en_sys.contains("• Outlook:"));
    assert!(!en_sys.contains("• 국면:"));
    assert!(
        !en_sys
            .chars()
            .any(|c| ('\u{AC00}'..='\u{D7A3}').contains(&c)),
        "EN Leave system messages leaked Hangul"
    );

    // 4) JP (output_lang=2) — zero Hangul in Leave system blocks
    let jp_msgs = run_case(&[("toggle_output_lang", "2"), ("toggle_pipeline_mode", "1")]);
    let jp_sys = join_sys(&jp_msgs);
    assert!(jp_sys.contains("[SUB-AIDE: Situational Appraisal & Outlook Response]"));
    assert!(jp_sys.contains("• 局面:"));
    assert!(!jp_sys.contains("• 국면:"));
    assert!(
        !jp_sys
            .chars()
            .any(|c| ('\u{AC00}'..='\u{D7A3}').contains(&c)),
        "JP Leave system messages leaked Hangul"
    );

    // 5) Disabled (toggle_sub_situation_appraisal=0)
    let off_msgs = run_case(&[("toggle_sub_situation_appraisal", "0")]);
    let off_sys = join_sys(&off_msgs);
    assert!(!off_sys.contains("[SUB-AIDE: Situational Appraisal & Outlook Response]"));
    assert!(!off_sys.contains("• 국면:"));
    assert!(!off_sys.contains("• Outlook:"));
    assert!(!off_sys.contains("• 局面:"));

    // 6) OOC mode omits the Sub-AIDE
    let ooc_msgs = run_case(&[("toggle_ooc_mode", "1")]);
    assert!(!join_sys(&ooc_msgs).contains("[SUB-AIDE: Situational Appraisal & Outlook Response]"));
}

#[test]
fn leave_preset_oral_speech_physics_i18n_and_recency_lock() {
    let path =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../prompt/Leave_RisuAI_Preset.risup");
    let raw_bytes = std::fs::read(&path).expect("Leave_RisuAI_Preset.risup present");
    let decoded = decode_risup_preset(&raw_bytes).expect("decode leave preset");
    let mut preset: PresetData = serde_json::from_value(decoded).expect("deserialize leave preset");
    preset.id = LEAVE_PRESET_ID.to_string();

    let snap = PromptSnapshot {
        char_index: Some(0),
        char_name: "Seoyeon".to_string(),
        char_context: Some(CharContext {
            name: "Seoyeon".into(),
            desc: "Quiet archivist.".into(),
            persona_name: "Minho".into(),
            persona_prompt: "Investigative reporter.".into(),
            ..Default::default()
        }),
        ..Default::default()
    };
    let history = vec![ChatHistoryMessage {
        index: Some(0),
        role: "char".into(),
        raw: Some("She leaned closer.".into()),
        chat_id: Some("c0".into()),
        ..Default::default()
    }];

    let run_case = |pairs: &[(&str, &str)]| -> String {
        let mut remote = BTreeMap::new();
        for (k, v) in pairs {
            remote.insert((*k).to_string(), (*v).to_string());
        }
        let msgs = build_direct_prompt_messages(&DirectPromptInput {
            preset: Some(&preset),
            snap: Some(&snap),
            history_messages: &history,
            user_text: "Hold her close.",
            staged_user_chat_id: "u1",
            remote_toggle_values: Some(&remote),
            model_name: "claude-3-7-sonnet",
            ..Default::default()
        });
        msgs.iter()
            .filter(|m| m.role == "system")
            .map(|m| m.content.as_str())
            .collect::<Vec<_>>()
            .join("\n")
    };

    // NSFW off (default): speech physics stays, but only with non-sexual examples.
    let ko_sys = run_case(&[("toggle_output_lang", "0"), ("toggle_pipeline_mode", "1")]);
    assert!(ko_sys.contains("Full Obstruction (gag"));
    assert!(ko_sys.contains("Lip-Locked Kiss"));
    assert!(ko_sys.contains("ORAL & SPEECH PHYSICS LOCK:"));
    assert!(ko_sys.contains("재갈이 물린 채"));
    for banned in [
        "irrumatio",
        "deepthroat",
        "목구멍 깊숙이",
        "climax vocals",
        "Involuntary Climax Vocalization",
    ] {
        assert!(!ko_sys.contains(banned), "NSFW-off build leaked `{banned}`");
    }
    assert!(!ko_sys.contains("{{#if"));
    assert!(!ko_sys.contains("{{/if}}"));

    // NSFW on: the deep-oral examples and climax vocalization come back.
    let ko_nsfw = run_case(&[
        ("toggle_output_lang", "0"),
        ("toggle_pipeline_mode", "1"),
        ("toggle_nsfw_mode", "3"),
    ]);
    assert!(ko_nsfw.contains("deep oral/throat insertion"));
    assert!(ko_nsfw.contains("목구멍 깊숙이 밀어 넣자"));
    assert!(ko_nsfw.contains("Involuntary Climax Vocalization"));

    let en_sys = run_case(&[("toggle_output_lang", "1"), ("toggle_pipeline_mode", "1")]);
    assert!(en_sys.contains("ORAL & SPEECH PHYSICS LOCK:"));
    assert!(en_sys.contains("Gagged, she shouted clearly"));
    assert!(!en_sys.contains("While thrusting deep down her throat"));
    assert!(
        !en_sys
            .chars()
            .any(|c| ('\u{AC00}'..='\u{D7A3}').contains(&c)),
        "EN Leave system messages leaked Hangul"
    );
    let en_nsfw = run_case(&[
        ("toggle_output_lang", "1"),
        ("toggle_pipeline_mode", "1"),
        ("toggle_nsfw_mode", "3"),
    ]);
    assert!(en_nsfw.contains("While thrusting deep down her throat"));
    assert!(
        !en_nsfw
            .chars()
            .any(|c| ('\u{AC00}'..='\u{D7A3}').contains(&c)),
        "EN NSFW Leave system messages leaked Hangul"
    );

    let jp_sys = run_case(&[("toggle_output_lang", "2"), ("toggle_pipeline_mode", "1")]);
    assert!(jp_sys.contains("ORAL & SPEECH PHYSICS LOCK:"));
    assert!(jp_sys.contains("猿ぐつわ"));
    assert!(!jp_sys.contains("喉奥まで押し込まれたまま"));
    assert!(
        !jp_sys
            .chars()
            .any(|c| ('\u{AC00}'..='\u{D7A3}').contains(&c)),
        "JP Leave system messages leaked Hangul"
    );
    let jp_nsfw = run_case(&[
        ("toggle_output_lang", "2"),
        ("toggle_pipeline_mode", "1"),
        ("toggle_nsfw_mode", "3"),
    ]);
    assert!(jp_nsfw.contains("喉奥まで押し込まれたまま"));

    let off_sys = run_case(&[("toggle_sub_dialogue", "0")]);
    assert!(!off_sys.contains("ORAL & SPEECH PHYSICS LOCK:"));
    assert!(!off_sys.contains("[SUB-AIDE: Dialogue & Speechcraft]"));
}

#[test]
fn leave_preset_group_intimate_asset_alignment_and_i18n() {
    let path =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../prompt/Leave_RisuAI_Preset.risup");
    let raw_bytes = std::fs::read(&path).expect("Leave_RisuAI_Preset.risup present");
    let decoded = decode_risup_preset(&raw_bytes).expect("decode leave preset");
    let mut preset: PresetData = serde_json::from_value(decoded).expect("deserialize leave preset");
    preset.id = LEAVE_PRESET_ID.to_string();

    let snap = PromptSnapshot {
        char_index: Some(0),
        char_name: "Alice".to_string(),
        char_context: Some(CharContext {
            name: "Alice".into(),
            desc: "Companion.".into(),
            persona_name: "Minho".into(),
            persona_prompt: "Traveler.".into(),
            ..Default::default()
        }),
        ..Default::default()
    };
    let history = vec![ChatHistoryMessage {
        index: Some(0),
        role: "char".into(),
        raw: Some("The room grew quiet.".into()),
        chat_id: Some("c0".into()),
        ..Default::default()
    }];

    let run_case = |pairs: &[(&str, &str)]| -> String {
        let mut remote = BTreeMap::new();
        for (k, v) in pairs {
            remote.insert((*k).to_string(), (*v).to_string());
        }
        let msgs = build_direct_prompt_messages(&DirectPromptInput {
            preset: Some(&preset),
            snap: Some(&snap),
            history_messages: &history,
            user_text: "Continue.",
            staged_user_chat_id: "u1",
            remote_toggle_values: Some(&remote),
            model_name: "claude-3-7-sonnet",
            ..Default::default()
        });
        msgs.iter()
            .filter(|m| m.role == "system")
            .map(|m| m.content.as_str())
            .collect::<Vec<_>>()
            .join("\n")
    };

    for lang in ["0", "1", "2"] {
        let sys = run_case(&[
            ("toggle_output_lang", lang),
            ("toggle_nsfw_mode", "3"),
            ("toggle_sub_intimacy", "1"),
            ("toggle_sub_intimacy_asset", "1"),
        ]);
        assert!(
            sys.contains("Group & Multi-Participant Asset Alignment"),
            "missing group alignment rule for lang={lang}"
        );
        assert!(
            sys.contains("Individual Male Arousal Buildup & Natural Ejaculation"),
            "missing male climax rule for lang={lang}"
        );
        assert!(
            sys.contains(
                "Individual Female Arousal, Erogenous Sensitivity, Lubrication & Natural Climax"
            ),
            "missing female climax rule for lang={lang}"
        );
        assert!(
            sys.contains("Adversarial, Grudge & Power-Reversal Intimacy"),
            "missing adversarial intimacy rule for lang={lang}"
        );
        assert!(
            sys.contains("Hostile / Repulsed Target"),
            "missing hostile target clause for lang={lang}"
        );
        assert!(
            sys.contains("Vengeful / Dominant / Status-Reversal Aggressor"),
            "missing vengeful aggressor clause for lang={lang}"
        );
        assert!(
            sys.contains("diverges from mental resistance"),
            "missing physiological reflex clause for lang={lang}"
        );
        assert!(
            !sys.contains("Consent & Halt (binds every rule below)"),
            "unexpected Consent & Halt override for lang={lang}"
        );
        assert!(
            sys.contains("multi-partner/group/3P/MFM/FFM/gangbang/DP"),
            "missing group clause in recency lock for lang={lang}"
        );
        assert!(
            sys.contains("Direct Spoken Outcries & Calls (No Narration-Only Summary)"),
            "missing direct spoken outcries rule for lang={lang}"
        );
        assert!(
            sys.contains(
                "render pivotal shouts/protests by unobstructed speakers directly in quotes"
            ),
            "missing recency direct outcry clause for lang={lang}"
        );
        assert!(
            sys.contains("Body-Part Ownership & Target Clarity"),
            "missing body-part ownership rule for lang={lang}"
        );
        assert!(
            sys.contains("Acute Crisis & Visceral Urgency"),
            "missing acute crisis rule for lang={lang}"
        );
        assert!(
            sys.contains("ACUTE CRISIS REALISM LOCK:"),
            "missing recency acute crisis lock for lang={lang}"
        );
        assert!(
            sys.contains("Mid-Act & Involuntary Climax Vocalization"),
            "missing mid-act vocalization rule for lang={lang}"
        );
        assert!(
            sys.contains("FAIL (smooth mid-thrust dialogue):"),
            "missing mid-thrust FAIL example for lang={lang}"
        );
        assert!(
            sys.contains("FIX (intra-sentence breath/moan fracture):"),
            "missing mid-thrust FIX example for lang={lang}"
        );
        assert!(
            sys.contains("INTIMATE VOCAL & SENSATION LOCK:"),
            "missing recency intimate vocal & sensation lock for lang={lang}"
        );
        assert!(
            sys.contains(
                "never leave calm uninterrupted mid-thrust lines; override dry prior-turn inertia"
            ),
            "missing intra-sentence recency clause for lang={lang}"
        );
        assert!(
            sys.contains("FAIL (erotic moan during resistance/straining):"),
            "missing resistance moan mismatch FAIL example for lang={lang}"
        );
        assert!(
            sys.contains("FIX (effort/strain register):"),
            "missing resistance effort/strain FIX example for lang={lang}"
        );
        assert!(
            sys.contains("Match vocal register to cause"),
            "missing vocal register separation recency clause for lang={lang}"
        );
        if lang == "0" {
            assert!(
                sys.contains("지금 여기선… 윽, 안 돼요…!"),
                "missing KO intra-sentence fracture example"
            );
            assert!(
                sys.contains("놔요, 이거…… 윽, 손 놓으라고요! 으으, 당장 비켜요!"),
                "missing KO resistance effort/strain example"
            );
        } else if lang == "1" {
            assert!(
                sys.contains("Not— ngh, here...!"),
                "missing EN intra-sentence fracture example"
            );
            assert!(
                sys.contains("Let go— ghh, get your hands off me! Urgh, back off right now!"),
                "missing EN resistance effort/strain example"
            );
        } else if lang == "2" {
            assert!(
                sys.contains("ここじゃ……っ、だ、め……っ！"),
                "missing JP intra-sentence fracture example"
            );
            assert!(
                sys.contains("離して……ぐっ、手を離せって言ってるでしょ！ うぅっ、今すぐどいて！"),
                "missing JP resistance effort/strain example"
            );
        }
        if lang == "1" || lang == "2" {
            assert!(
                !sys.chars().any(|c| ('\u{AC00}'..='\u{D7A3}').contains(&c)),
                "lang={lang} Leave system messages leaked Hangul"
            );
        }
    }

    let off_sys = run_case(&[
        ("toggle_nsfw_mode", "3"),
        ("toggle_sub_intimacy", "1"),
        ("toggle_sub_intimacy_asset", "0"),
    ]);
    assert!(!off_sys.contains("Group & Multi-Participant Asset Alignment"));

    // Level 1 (soft) keeps staging but drops physiological mechanics and Level 2+ deep-oral/climax speech cues.
    let l1_sys = run_case(&[("toggle_nsfw_mode", "1"), ("toggle_sub_intimacy", "1")]);
    assert!(l1_sys.contains("[SUB-AIDE: Intimacy Staging]"));
    assert!(l1_sys.contains("Level 1 stays with sensation and interiority"));
    assert!(!l1_sys.contains("Individual Male Arousal Buildup & Natural Ejaculation"));
    assert!(!l1_sys.contains("Individual Female Arousal, Erogenous Sensitivity"));
    for l2_only in [
        "deep oral/throat",
        "Involuntary Climax Vocalization",
        "INTIMATE VOCAL & SENSATION LOCK:",
        "목구멍 깊숙이",
        "smooth mid-thrust dialogue",
        "intra-sentence breath/moan fracture",
        "erotic moan during resistance/straining",
        "effort/strain register",
    ] {
        assert!(!l1_sys.contains(l2_only), "Level 1 leaked `{l2_only}`");
    }
}

#[test]
fn leave_preset_temporal_continuity_clock_and_i18n_hud() {
    let path =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../prompt/Leave_RisuAI_Preset.risup");
    let raw_bytes = std::fs::read(&path).expect("Leave_RisuAI_Preset.risup present");
    let decoded = decode_risup_preset(&raw_bytes).expect("decode leave preset");
    let mut preset: PresetData = serde_json::from_value(decoded).expect("deserialize leave preset");
    preset.id = LEAVE_PRESET_ID.to_string();

    let snap = PromptSnapshot {
        char_index: Some(0),
        char_name: "Bomi".to_string(),
        char_context: Some(CharContext {
            name: "Bomi".into(),
            desc: "College student.".into(),
            persona_name: "Puding".into(),
            persona_prompt: "Neighbor.".into(),
            ..Default::default()
        }),
        ..Default::default()
    };
    let history = vec![ChatHistoryMessage {
        index: Some(0),
        role: "char".into(),
        raw: Some("Monday 09:20.".into()),
        chat_id: Some("c0".into()),
        ..Default::default()
    }];

    let run_case = |lang: &str| -> String {
        let mut remote = BTreeMap::new();
        remote.insert("toggle_output_lang".to_string(), lang.to_string());
        remote.insert("toggle_pipeline_mode".to_string(), "1".to_string());
        remote.insert("toggle_sub_forced_bond".to_string(), "1".to_string());
        remote.insert("toggle_memory_backend".to_string(), "3".to_string());
        let msgs = build_direct_prompt_messages(&DirectPromptInput {
            preset: Some(&preset),
            snap: Some(&snap),
            history_messages: &history,
            user_text: "Bring a heated mat.",
            staged_user_chat_id: "u1",
            remote_toggle_values: Some(&remote),
            model_name: "deepseek-v4.1-flash",
            ..Default::default()
        });
        msgs.iter()
            .filter(|m| m.role == "system")
            .map(|m| m.content.as_str())
            .collect::<Vec<_>>()
            .join("\n")
    };

    let ko_sys = run_case("0");
    assert!(ko_sys.contains("Timestamp Drift Override"));
    assert!(ko_sys.contains("Past-Event Actor/Target Fidelity"));
    assert!(ko_sys.contains("Adversarial / Coercive Register Separation"));
    assert!(ko_sys.contains("9. Temporal Continuity & Clock Arithmetic (Anti-Time-Drift)"));
    assert!(ko_sys.contains("Calendar System, Weekday & Story-Day Format (Always Anchored)"));
    assert!(ko_sys.contains("Recalled Past-Event Distance Cap"));
    assert!(ko_sys.contains("assume normal rest across unshown nights"));
    assert!(ko_sys.contains("drop stale sleeplessness"));
    assert!(ko_sys.contains("TIME, CALENDAR & REST LOCK:"));
    assert!(ko_sys.contains("[YYYY.MM.DD (요일 · N일차) 또는 작중 역법 날짜 (요일/주기 · N일차) · 시각 (직전 대비 +경과)]"));
    assert!(ko_sys.contains("라벨 '억결' 고정"));
    assert!(!ko_sys.contains("{{#if"));
    assert!(!ko_sys.contains("{{/if}}"));

    let en_sys = run_case("1");
    assert!(en_sys.contains("Timestamp Drift Override"));
    assert!(en_sys.contains("Past-Event Actor/Target Fidelity"));
    assert!(en_sys.contains("Adversarial / Coercive Register Separation"));
    assert!(en_sys.contains("9. Temporal Continuity & Clock Arithmetic (Anti-Time-Drift)"));
    assert!(en_sys.contains("Calendar System, Weekday & Story-Day Format (Always Anchored)"));
    assert!(en_sys.contains("Recalled Past-Event Distance Cap"));
    assert!(en_sys.contains("assume normal rest across unshown nights"));
    assert!(en_sys.contains("drop stale sleeplessness"));
    assert!(en_sys.contains("TIME, CALENDAR & REST LOCK:"));
    assert!(en_sys.contains(
        "[YYYY.MM.DD (Weekday · Day N) or In-World Date (Cycle · Day N) · Time (+elapsed)]"
    ));
    assert!(
        !en_sys
            .chars()
            .any(|c| ('\u{AC00}'..='\u{D7A3}').contains(&c)),
        "EN Leave system messages leaked Hangul"
    );

    let jp_sys = run_case("2");
    assert!(jp_sys.contains("Timestamp Drift Override"));
    assert!(jp_sys.contains("Past-Event Actor/Target Fidelity"));
    assert!(jp_sys.contains("Adversarial / Coercive Register Separation"));
    assert!(jp_sys.contains("9. Temporal Continuity & Clock Arithmetic (Anti-Time-Drift)"));
    assert!(jp_sys.contains("Calendar System, Weekday & Story-Day Format (Always Anchored)"));
    assert!(jp_sys.contains("Recalled Past-Event Distance Cap"));
    assert!(jp_sys.contains("assume normal rest across unshown nights"));
    assert!(jp_sys.contains("drop stale sleeplessness"));
    assert!(jp_sys.contains("TIME, CALENDAR & REST LOCK:"));
    assert!(jp_sys.contains(
        "[YYYY.MM.DD (曜日 · N日目) または作中暦日付 (曜日/周期 · N日目) · 時刻 (前回比 +経過)]"
    ));
    assert!(
        !jp_sys
            .chars()
            .any(|c| ('\u{AC00}'..='\u{D7A3}').contains(&c)),
        "JP Leave system messages leaked Hangul"
    );
}

#[test]
fn leave_preset_memory_backend_order_and_no_gradia() {
    let path =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../prompt/Leave_RisuAI_Preset.risup");
    let raw_bytes = std::fs::read(&path).expect("Leave_RisuAI_Preset.risup present");
    let decoded = decode_risup_preset(&raw_bytes).expect("decode leave preset");
    let mut preset: PresetData = serde_json::from_value(decoded).expect("deserialize leave preset");
    preset.id = LEAVE_PRESET_ID.to_string();

    assert!(
        !preset
            .effective_toggle_syntax()
            .contains("gradia_compat_mode"),
        "gradia_compat_mode toggle must be removed"
    );
    assert!(
        preset.effective_toggle_syntax().contains(
            "memory_backend=장기기억 연동 (기본: 끔)=select=끔 (기본 · 미사용 / 기본·기타 장기기억),WM 슬림 (LIBRA World Manager · Leave HUD 생략 · 권장),WM 표준 (LIBRA World Manager · Leave HUD 유지),ARAYA (단독 장기기억),LIB 레거시 (LIBRA · HAYAKU · Flashback)"
        ),
        "memory_backend select options must match r4 order: 0. Off 1. WM Slim 2. WM Standard 3. ARAYA 4. LIB Legacy"
    );
    assert!(
        !preset
            .effective_default_variables()
            .contains("toggle_gradia_compat_mode"),
        "toggle_gradia_compat_mode default must be removed"
    );
    assert!(
        preset
            .effective_default_variables()
            .contains("toggle_memory_backend=0"),
        "toggle_memory_backend default must be 0"
    );

    let snap = PromptSnapshot {
        char_index: Some(0),
        char_name: "Bomi".to_string(),
        char_context: Some(CharContext {
            name: "Bomi".into(),
            desc: "College student.".into(),
            persona_name: "Puding".into(),
            persona_prompt: "Neighbor.".into(),
            ..Default::default()
        }),
        ..Default::default()
    };
    let history = vec![ChatHistoryMessage {
        index: Some(0),
        role: "char".into(),
        raw: Some("Hello.".into()),
        chat_id: Some("c0".into()),
        ..Default::default()
    }];

    let run_case = |mem: Option<&str>, lang: &str| -> String {
        let mut remote = BTreeMap::new();
        remote.insert("toggle_output_lang".to_string(), lang.to_string());
        if let Some(m) = mem {
            remote.insert("toggle_memory_backend".to_string(), m.to_string());
        }
        let built = build_direct_prompt_messages(&DirectPromptInput {
            preset: Some(&preset),
            snap: Some(&snap),
            history_messages: &history,
            user_text: "Next turn.",
            staged_user_chat_id: "u1",
            remote_toggle_values: Some(&remote),
            config_direct_preset_id: LEAVE_PRESET_ID,
            model_name: "deepseek-chat",
            ..Default::default()
        });
        built
            .iter()
            .filter(|m| m.role == "system")
            .map(|m| m.content.as_str())
            .collect::<Vec<_>>()
            .join("\n")
    };

    for m in [None, Some("0")] {
        let sys = run_case(m, "0");
        assert!(sys.contains("[LONG-TERM MEMORY USAGE — DEFAULT / NATIVE & EXTERNAL MEMORY]"));
        assert!(!sys.contains("LIB LEGACY"));
        assert!(!sys.to_ascii_lowercase().contains("gradia"));
    }

    let wm_slim = run_case(Some("1"), "0");
    assert!(wm_slim.contains("[LEAVE_COMPAT_MODE:WM_SLIM]"));
    assert!(wm_slim.contains("[EXTERNAL MEMORY & WORLD MANAGER GUIDE — WM (LIBRA WORLD MANAGER)]"));
    assert!(!wm_slim.to_ascii_lowercase().contains("gradia"));

    let wm_std = run_case(Some("2"), "0");
    assert!(wm_std.contains("[LEAVE_COMPAT_MODE:WM]"));
    assert!(wm_std.contains("[EXTERNAL MEMORY & WORLD MANAGER GUIDE — WM (LIBRA WORLD MANAGER)]"));
    assert!(!wm_std.to_ascii_lowercase().contains("gradia"));

    let araya = run_case(Some("3"), "0");
    assert!(araya.contains("[EXTERNAL MEMORY BLOCK — ARAYA STANDALONE MEMORY GUIDE]"));
    assert!(!araya.contains("LIB LEGACY"));
    assert!(!araya.to_ascii_lowercase().contains("gradia"));

    let lib = run_case(Some("4"), "0");
    assert!(lib.contains("LIB LEGACY (LIBRA · HAYAKU · FLASHBACK)"));
    assert!(!lib.contains("[EXTERNAL MEMORY BLOCK — ARAYA STANDALONE MEMORY GUIDE]"));
    assert!(!lib.to_ascii_lowercase().contains("gradia"));

    for m in ["0", "1", "2", "3", "4"] {
        for lang in ["1", "2"] {
            let sys = run_case(Some(m), lang);
            assert!(!sys.to_ascii_lowercase().contains("gradia"));
            assert!(
                !sys.chars().any(|c| ('\u{AC00}'..='\u{D7A3}').contains(&c)),
                "mem={m} lang={lang} Leave system messages leaked Hangul"
            );
        }
    }
}

#[test]
fn leave_preset_rp_agency_recency_lock_and_anti_pingpong() {
    let path =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../prompt/Leave_RisuAI_Preset.risup");
    let raw_bytes = std::fs::read(&path).expect("Leave_RisuAI_Preset.risup present");
    let decoded = decode_risup_preset(&raw_bytes).expect("decode leave preset");
    let mut preset: PresetData = serde_json::from_value(decoded).expect("deserialize leave preset");
    preset.id = LEAVE_PRESET_ID.to_string();

    let snap = PromptSnapshot {
        char_index: Some(0),
        char_name: "한봄이".to_string(),
        char_context: Some(CharContext {
            name: "한봄이".into(),
            desc: "Neighbor across the hall.".into(),
            persona_name: "푸딩".into(),
            persona_prompt: "Friendly neighbor.".into(),
            ..Default::default()
        }),
        ..Default::default()
    };
    let history = vec![ChatHistoryMessage {
        index: Some(0),
        role: "char".into(),
        raw: Some("봄이가 천천히 눈을 떴다.".into()),
        chat_id: Some("c0".into()),
        ..Default::default()
    }];

    let run_case = |writing_mode: &str, lang: &str| -> String {
        let mut remote = BTreeMap::new();
        remote.insert("toggle_writing_mode".to_string(), writing_mode.to_string());
        remote.insert("toggle_output_lang".to_string(), lang.to_string());
        remote.insert("toggle_pipeline_mode".to_string(), "2".to_string());
        remote.insert("toggle_target_length".to_string(), "2".to_string());
        remote.insert("toggle_sub_intimacy_asset".to_string(), "1".to_string());
        remote.insert("toggle_nsfw_mode".to_string(), "2".to_string());
        let built = build_direct_prompt_messages(&DirectPromptInput {
            preset: Some(&preset),
            snap: Some(&snap),
            history_messages: &history,
            user_text: "괜찮아?",
            staged_user_chat_id: "u1",
            remote_toggle_values: Some(&remote),
            config_direct_preset_id: LEAVE_PRESET_ID,
            model_name: "deepseek-v4.1-flash:1017-cloud",
            ..Default::default()
        });
        built
            .iter()
            .filter(|m| m.role == "system")
            .map(|m| m.content.as_str())
            .collect::<Vec<_>>()
            .join("\n")
    };

    // 1) RP Mode KO (writing_mode=0, lang=0)
    let rp_ko = run_case("0", "0");
    assert!(rp_ko.contains("Prior-Turn Impersonation Carryover Override"));
    assert!(rp_ko.contains("RP USER AGENCY LOCK:"));
    assert!(rp_ko.contains("In RP Mode, NEVER fabricate"));
    assert!(rp_ko.contains("RP: zero unauthored"));
    assert!(!rp_ko.contains("NOVEL MODE LOCK:"));
    assert!(rp_ko.contains("Speaker Clarity & Anti-Ping-Pong Banter"));
    assert!(rp_ko.contains("SPEAKER CLARITY LOCK:"));
    assert!(!rp_ko.contains("{{#if"));
    assert!(!rp_ko.contains("{{/if}}"));

    // 2) Novel Mode KO (writing_mode=1, lang=0)
    let novel_ko = run_case("1", "0");
    assert!(novel_ko.contains("LEAVE NOVEL MODE"));
    assert!(novel_ko.contains("NOVEL MODE LOCK:"));
    assert!(novel_ko.contains("active full-cast presence (Novel:"));
    assert!(novel_ko.contains("SPEAKER CLARITY LOCK:"));
    assert!(!novel_ko.contains("RP USER AGENCY LOCK:"));
    assert!(!novel_ko.contains("In RP Mode, NEVER fabricate"));
    assert!(!novel_ko.contains("RP: zero unauthored"));
    assert!(!novel_ko.contains("in RP mode, treat this as an upper ceiling"));
    assert!(!novel_ko.contains("{{#if"));
    assert!(!novel_ko.contains("{{/if}}"));

    // 3) EN (lang=1) & JP (lang=2) in both RP and Novel Mode -> contain expected locks & ZERO Hangul in system text
    for lang in ["1", "2"] {
        for writing_mode in ["0", "1"] {
            // Use neutral English char/persona names so [CHARACTER] slot checks only preset Hangul leaks
            let mut remote = BTreeMap::new();
            remote.insert("toggle_writing_mode".to_string(), writing_mode.to_string());
            remote.insert("toggle_output_lang".to_string(), lang.to_string());
            remote.insert("toggle_pipeline_mode".to_string(), "2".to_string());
            remote.insert("toggle_target_length".to_string(), "2".to_string());
            let neutral_snap = PromptSnapshot {
                char_index: Some(0),
                char_name: "Bomi".to_string(),
                char_context: Some(CharContext {
                    name: "Bomi".into(),
                    desc: "Neighbor across the hall.".into(),
                    persona_name: "Puding".into(),
                    persona_prompt: "Friendly neighbor.".into(),
                    ..Default::default()
                }),
                ..Default::default()
            };
            let neutral_history = vec![ChatHistoryMessage {
                index: Some(0),
                role: "char".into(),
                raw: Some("Bomi opened her eyes.".into()),
                chat_id: Some("c0".into()),
                ..Default::default()
            }];
            let built = build_direct_prompt_messages(&DirectPromptInput {
                preset: Some(&preset),
                snap: Some(&neutral_snap),
                history_messages: &neutral_history,
                user_text: "Are you okay?",
                staged_user_chat_id: "u1",
                remote_toggle_values: Some(&remote),
                config_direct_preset_id: LEAVE_PRESET_ID,
                model_name: "deepseek-v4.1-flash:1017-cloud",
                ..Default::default()
            });
            let sys = built
                .iter()
                .filter(|m| m.role == "system")
                .map(|m| m.content.as_str())
                .collect::<Vec<_>>()
                .join("\n");
            if writing_mode == "0" {
                assert!(sys.contains("RP USER AGENCY LOCK:"));
                assert!(!sys.contains("NOVEL MODE LOCK:"));
            } else {
                assert!(sys.contains("NOVEL MODE LOCK:"));
                assert!(!sys.contains("RP USER AGENCY LOCK:"));
            }
            assert!(sys.contains("SPEAKER CLARITY LOCK:"));
            assert!(
                !sys.chars().any(|c| ('\u{AC00}'..='\u{D7A3}').contains(&c)),
                "lang={lang} writing_mode={writing_mode} Leave system messages leaked Hangul"
            );
        }
    }

    // 4) Regression check: generalized Leave preset contains none of the removed card-specific tokens
    let removed_tokens = [
        "◈ HBM",
        "◈CG",
        "[☀️][7°C]",
        "[ MM/DD",
        "masturbation2",
        "breast_caress",
        "조별과제",
        "교복",
        "27주",
        "6인실",
        "302호",
        "11층",
        "26층",
    ];
    for (label, text) in [("rp_ko", &rp_ko), ("novel_ko", &novel_ko)] {
        for tok in removed_tokens {
            assert!(
                !text.contains(tok),
                "{label} rendered system text still contains hardcoded token `{tok}`"
            );
        }
    }
    for item in &preset.prompt_template {
        let item_text = item.text.as_deref().unwrap_or("");
        let item_name = item.name.as_deref().unwrap_or("");
        if item_name.starts_with("08-B.")
            || item_name.starts_with("08-C.")
            || item_name.starts_with("09-P.")
        {
            continue;
        }
        for tok in removed_tokens {
            assert!(
                !item_text.contains(tok),
                "Leave preset item `{item_name}` still contains hardcoded token `{tok}`",
            );
        }
    }
}

#[test]
fn leave_preset_patched_lite_defaults_ooc_null_safe_and_lib_hud_suppression() {
    let path =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../prompt/Leave_RisuAI_Preset.risup");
    let raw_bytes = std::fs::read(&path).expect("Leave_RisuAI_Preset.risup present");
    let decoded = decode_risup_preset(&raw_bytes).expect("decode leave preset");
    let regex_arr = decoded
        .get("regex")
        .and_then(|v| v.as_array())
        .expect("regex array present")
        .clone();
    let ooc_rx = regex_arr
        .iter()
        .find(|r| {
            r.get("comment")
                .and_then(|v| v.as_str())
                .is_some_and(|s| s.contains("<ooc>"))
        })
        .expect("Leave OOC card regex present");
    assert_eq!(ooc_rx.get("flag").and_then(|v| v.as_str()), Some("gsi"));
    assert!(ooc_rx
        .get("out")
        .and_then(|v| v.as_str())
        .is_some_and(|s| s.contains("white-space:pre-line;")));

    let mut preset: PresetData = serde_json::from_value(decoded).expect("deserialize leave preset");
    preset.id = LEAVE_PRESET_ID.to_string();

    assert!(
        preset
            .effective_default_variables()
            .contains("toggle_ooc_mode=0"),
        "default variables must include toggle_ooc_mode=0"
    );
    assert!(
        preset
            .effective_default_variables()
            .contains("toggle_sub_intimacy=1"),
        "default variables must include toggle_sub_intimacy=1"
    );

    let snap = PromptSnapshot {
        char_index: Some(0),
        char_name: "Bomi".to_string(),
        char_context: Some(CharContext {
            name: "Bomi".into(),
            desc: "Neighbor.".into(),
            persona_name: "Puding".into(),
            persona_prompt: "Friend.".into(),
            ..Default::default()
        }),
        ..Default::default()
    };
    let history = vec![ChatHistoryMessage {
        index: Some(0),
        role: "char".into(),
        raw: Some("Hello.".into()),
        chat_id: Some("c0".into()),
        ..Default::default()
    }];

    // 1) Null-safe OOC check: toggle_ooc_mode="null" stays in normal narrative mode
    let mut null_remote = BTreeMap::new();
    null_remote.insert("toggle_ooc_mode".to_string(), "null".to_string());
    let null_msgs = build_direct_prompt_messages(&DirectPromptInput {
        preset: Some(&preset),
        snap: Some(&snap),
        history_messages: &history,
        user_text: "Walk in.",
        staged_user_chat_id: "u1",
        remote_toggle_values: Some(&null_remote),
        config_direct_preset_id: LEAVE_PRESET_ID,
        model_name: "claude-3-7-sonnet",
        ..Default::default()
    });
    let null_sys = null_msgs
        .iter()
        .filter(|m| m.role == "system")
        .map(|m| m.content.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(null_sys.contains("[LEAVE ENGINE — OUTPUT CONTRACT & BASE QUALITY FLOOR]"));
    assert!(!null_sys.contains("[LIBRARIAN_OOC_MODE:ACTIVE]"));

    // 2) LIB Legacy (toggle_memory_backend=4) suppresses Leave HUD across KO/EN/JP
    for lang in ["0", "1", "2"] {
        let mut lib_remote = BTreeMap::new();
        lib_remote.insert("toggle_memory_backend".to_string(), "4".to_string());
        lib_remote.insert("toggle_output_lang".to_string(), lang.to_string());
        let lib_msgs = build_direct_prompt_messages(&DirectPromptInput {
            preset: Some(&preset),
            snap: Some(&snap),
            history_messages: &history,
            user_text: "Next beat.",
            staged_user_chat_id: "u1",
            remote_toggle_values: Some(&lib_remote),
            config_direct_preset_id: LEAVE_PRESET_ID,
            model_name: "deepseek-chat",
            ..Default::default()
        });
        let lib_sys = lib_msgs
            .iter()
            .filter(|m| m.role == "system")
            .map(|m| m.content.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        assert!(
            lib_sys.contains("STEP 2 — LEAVE HUD: Disabled for this session (skip Leave HUD)."),
            "missing HUD skip notice for lang={lang}"
        );
        assert!(!lib_sys.contains("STATE HUD CARD:"));
        assert!(!lib_sys.contains("📖 Leave HUD"));
        if lang == "1" || lang == "2" {
            assert!(
                !lib_sys
                    .chars()
                    .any(|c| ('\u{AC00}'..='\u{D7A3}').contains(&c)),
                "LIB backend lang={lang} leaked Hangul"
            );
        }
    }
}

#[test]
fn leave_preset_dialogue_referent_and_premise_logic_i18n() {
    let path =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../prompt/Leave_RisuAI_Preset.risup");
    let raw_bytes = std::fs::read(&path).expect("Leave_RisuAI_Preset.risup present");
    let decoded = decode_risup_preset(&raw_bytes).expect("decode leave preset");
    let mut preset: PresetData = serde_json::from_value(decoded).expect("deserialize leave preset");
    preset.id = LEAVE_PRESET_ID.to_string();

    let snap = PromptSnapshot {
        char_index: Some(0),
        char_name: "Alice".to_string(),
        char_context: Some(CharContext {
            name: "Alice".into(),
            desc: "Neighbor across the hall.".into(),
            persona_name: "Minho".into(),
            persona_prompt: "Friendly neighbor.".into(),
            ..Default::default()
        }),
        ..Default::default()
    };
    let history = vec![ChatHistoryMessage {
        index: Some(0),
        role: "char".into(),
        raw: Some("Alice paused near the shelf.".into()),
        chat_id: Some("c0".into()),
        ..Default::default()
    }];

    let run_case = |pairs: &[(&str, &str)]| -> String {
        let mut remote = BTreeMap::new();
        for (k, v) in pairs {
            remote.insert((*k).to_string(), (*v).to_string());
        }
        let msgs = build_direct_prompt_messages(&DirectPromptInput {
            preset: Some(&preset),
            snap: Some(&snap),
            history_messages: &history,
            user_text: "Pick one for me.",
            staged_user_chat_id: "u1",
            remote_toggle_values: Some(&remote),
            config_direct_preset_id: LEAVE_PRESET_ID,
            model_name: "deepseek-v4.1-flash:1017-cloud",
            ..Default::default()
        });
        msgs.iter()
            .filter(|m| m.role == "system")
            .map(|m| m.content.as_str())
            .collect::<Vec<_>>()
            .join("\n")
    };

    let ko_light = run_case(&[("toggle_output_lang", "0"), ("toggle_pipeline_mode", "1")]);
    assert!(ko_light.contains("Dialogue Referent, Target & Premise-Logic Clarity"));
    assert!(ko_light.contains("주체·전제 역전"));
    assert!(ko_light.contains("dialogue referent/premise logic"));
    assert!(ko_light.contains("SPEAKER CLARITY LOCK:"));
    assert!(ko_light.contains("actor, addressee/target, and experiencer"));

    let ko_full = run_case(&[("toggle_output_lang", "0"), ("toggle_pipeline_mode", "2")]);
    assert!(ko_full.contains("referent/target & premise logic"));

    let en_sys = run_case(&[("toggle_output_lang", "1"), ("toggle_pipeline_mode", "1")]);
    assert!(en_sys.contains("Dialogue Referent, Target & Premise-Logic Clarity"));
    assert!(en_sys.contains("referent/premise inversion"));
    assert!(
        !en_sys
            .chars()
            .any(|c| ('\u{AC00}'..='\u{D7A3}').contains(&c)),
        "EN Leave system messages leaked Hangul"
    );

    let jp_sys = run_case(&[("toggle_output_lang", "2"), ("toggle_pipeline_mode", "2")]);
    assert!(jp_sys.contains("Dialogue Referent, Target & Premise-Logic Clarity"));
    assert!(jp_sys.contains("主語・前提の逆転"));
    assert!(
        !jp_sys
            .chars()
            .any(|c| ('\u{AC00}'..='\u{D7A3}').contains(&c)),
        "JP Leave system messages leaked Hangul"
    );

    let off_sys = run_case(&[("toggle_sub_dialogue", "0")]);
    assert!(!off_sys.contains("Dialogue Referent, Target & Premise-Logic Clarity"));
}

#[test]
fn leave_preset_prose_tone_bianca_and_polish_isolation_i18n() {
    let path =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../prompt/Leave_RisuAI_Preset.risup");
    let raw_bytes = std::fs::read(&path).expect("Leave_RisuAI_Preset.risup present");
    let decoded = decode_risup_preset(&raw_bytes).expect("decode leave preset");
    let mut preset: PresetData = serde_json::from_value(decoded).expect("deserialize leave preset");
    preset.id = LEAVE_PRESET_ID.to_string();

    let snap = PromptSnapshot {
        char_index: Some(0),
        char_name: "Alice".to_string(),
        char_context: Some(CharContext {
            name: "Alice".into(),
            desc: "Neighbor across the hall.".into(),
            persona_name: "Minho".into(),
            persona_prompt: "Friendly neighbor.".into(),
            ..Default::default()
        }),
        ..Default::default()
    };
    let history = vec![ChatHistoryMessage {
        index: Some(0),
        role: "char".into(),
        raw: Some("Alice paused by the door.".into()),
        chat_id: Some("c0".into()),
        ..Default::default()
    }];

    let run_case = |pairs: &[(&str, &str)]| -> String {
        let mut remote = BTreeMap::new();
        for (k, v) in pairs {
            remote.insert((*k).to_string(), (*v).to_string());
        }
        let msgs = build_direct_prompt_messages(&DirectPromptInput {
            preset: Some(&preset),
            snap: Some(&snap),
            history_messages: &history,
            user_text: "Hello.",
            staged_user_chat_id: "u1",
            remote_toggle_values: Some(&remote),
            config_direct_preset_id: LEAVE_PRESET_ID,
            model_name: "claude-3-7-sonnet",
            ..Default::default()
        });
        msgs.iter()
            .filter(|m| m.role == "system")
            .map(|m| m.content.as_str())
            .collect::<Vec<_>>()
            .join("\n")
    };

    // 1) aide_prose_polish=0 must hide BOTH the prose-polish header, item 4, and Tone Authority (no orphan items)
    let no_polish = run_case(&[("toggle_aide_prose_polish", "0")]);
    assert!(!no_polish.contains("[LEAVE AIDE — PROSE POLISH"));
    assert!(!no_polish.contains("4. Speaker Grounding"));
    assert!(!no_polish.contains("4. Tone Authority Over Polish Cadence"));

    let with_polish = run_case(&[("toggle_aide_prose_polish", "1")]);
    assert!(with_polish.contains("4. Tone Authority Over Polish Cadence"));

    // 1b) Null/empty toggles fall back to Leave r4 defaults: global off-page Bianca active, card voice + Bianca craft, lightweight 4-step desk pipeline
    let null_vars = run_case(&[
        ("toggle_bianca_monologue", "null"),
        ("toggle_pipeline_mode", "null"),
        ("toggle_sub_dialogue", "null"),
    ]);
    assert!(null_vars.contains("BIANCA WORKSPACE PERSONA"));
    assert!(null_vars.contains("## 1. AUTHOR IDENTITY (OFF-PAGE NOVELIST)"));
    assert!(null_vars.contains("## 2. AUTHOR'S DESK MONOLOGUE & NARRATION REGISTER"));
    assert!(null_vars.contains("Monologue Depth (Natural Default)"));
    assert!(null_vars.contains("[PROSE VOICE PRIORITY — BIANCA NARRATION REGISTER]"));
    assert!(null_vars.contains("[LEAVE PROSE TONE — CHARACTER CARD / ORIGINAL VOICE (DEFAULT)]"));
    assert!(null_vars.contains("[PROCEDURAL PIPELINE — LIGHTWEIGHT 4-STEP CHECK · BIANCA'S DESK]"));
    assert!(null_vars.contains("[SUB-AIDE: Dialogue & Speechcraft]"));

    // 1c) bianca_monologue=0/1/2 and pipeline_mode=1/2 emit Bianca desk monologue & red-pen workflow across KO/EN/JP with zero Hangul in EN/JP
    for (mono_code, expected_marker) in [
        ("0", "Monologue Depth (Natural Default)"),
        ("1", "Monologue Depth (Deep)"),
        ("2", "Monologue Depth (Minimal)"),
    ] {
        for pipe in ["1", "2"] {
            for lang in ["0", "1", "2"] {
                let sys = run_case(&[
                    ("toggle_output_lang", lang),
                    ("toggle_bianca_monologue", mono_code),
                    ("toggle_pipeline_mode", pipe),
                ]);
                assert!(
                    sys.contains(expected_marker),
                    "missing {expected_marker} for mono={mono_code} pipe={pipe} lang={lang}"
                );
                if pipe == "1" {
                    assert!(sys.contains("1. OPENING THE PAGE (SHADOW PLAN):"));
                    assert!(sys.contains("4. CUTTING COMFORT DRIFT & MARGIN PREP"));
                } else {
                    assert!(sys.contains("1. ROUGH DESK DRAFT (SHADOW DRAFT):"));
                    assert!(sys.contains("4. §8 CUT, PROSE & MARGIN RED-PEN"));
                }
                assert!(sys.contains(
                    "OFF-PAGE BOUNDARY: Keep Bianca's desk monologue strictly inside reasoning"
                ));
                if lang == "1" || lang == "2" {
                    assert!(
                        !sys.chars().any(|c| ('\u{AC00}'..='\u{D7A3}').contains(&c)),
                        "bianca_monologue={mono_code} pipe={pipe} lang={lang} leaked Hangul"
                    );
                }
            }
        }
    }

    // 1d) OOC Mode: 1 = Author Bianca, 2 = Objective OOC Assistant (both Hangul-free in EN/JP once @기억 triggers are ignored)
    let ooc_bianca_ko = run_case(&[("toggle_output_lang", "0"), ("toggle_ooc_mode", "1")]);
    assert!(ooc_bianca_ko.contains("[LIBRARIAN_OOC_MODE:ACTIVE]"));
    assert!(ooc_bianca_ko.contains("Author Bianca (비앙카):"));
    assert!(!ooc_bianca_ko.contains("Wandering Librarian Leave"));
    let ooc_obj_en = run_case(&[("toggle_output_lang", "1"), ("toggle_ooc_mode", "2")]);
    assert!(ooc_obj_en.contains("Objective OOC Assistant:"));

    // 2) prose_tone=0 emits CHARACTER CARD / ORIGINAL VOICE authority + Bianca Narration Register + Rhythm & Paragraphing, drops PROSE TONE LOCK & "그녀는"
    let tone0_ko = run_case(&[("toggle_output_lang", "0"), ("toggle_prose_tone", "0")]);
    assert!(tone0_ko.contains("[LEAVE PROSE TONE — CHARACTER CARD / ORIGINAL VOICE (DEFAULT)]"));
    assert!(tone0_ko.contains("[PROSE VOICE PRIORITY — BIANCA NARRATION REGISTER]"));
    assert!(tone0_ko.contains("Rhythm & Paragraphing:"));
    assert!(!tone0_ko.contains("PROSE TONE LOCK ("));
    assert!(!tone0_ko.contains("그녀는 대답 대신"));

    // 3) prose_tone=1..4 across KO/EN/JP emit exact headers, Author Adaptation, recency PROSE TONE LOCK, and pipeline check while keeping Bianca §8 checks & ZERO Hangul in EN/JP
    let expected_headers = [
        (
            "1",
            "[LEAVE PROSE TONE — BRISK WEB-NOVEL]",
            "PROSE TONE LOCK (Brisk Web-Novel):",
        ),
        (
            "2",
            "[LEAVE PROSE TONE — SENSORY & LYRICAL LITERARY]",
            "PROSE TONE LOCK (Sensory & Lyrical Literary):",
        ),
        (
            "3",
            "[LEAVE PROSE TONE — DRY & HARDBOILED RESTRAINT]",
            "PROSE TONE LOCK (Dry & Hardboiled):",
        ),
        (
            "4",
            "[LEAVE PROSE TONE — LIVELY LIGHT-NOVEL]",
            "PROSE TONE LOCK (Lively Light-Novel):",
        ),
    ];
    for (tone_code, header, lock_prefix) in expected_headers {
        for lang in ["0", "1", "2"] {
            let sys = run_case(&[
                ("toggle_output_lang", lang),
                ("toggle_prose_tone", tone_code),
            ]);
            assert!(sys.contains(header), "missing {header} for lang={lang}");
            assert!(
                sys.contains("Author Adaptation: Bianca"),
                "missing Bianca tone adaptation for tone={tone_code} lang={lang}"
            );
            assert!(
                sys.contains(lock_prefix),
                "missing {lock_prefix} for lang={lang}"
            );
            assert!(
                sys.contains("match active prose tone"),
                "missing pipeline prose tone check for tone={tone_code} lang={lang}"
            );
            assert!(
                sys.contains("## 8. CHECKS BEFORE COMMITTING A SCENE"),
                "prose_tone={tone_code} lost Bianca §8 checks"
            );
            assert!(
                !sys.contains("[PROSE VOICE PRIORITY"),
                "prose_tone={tone_code} kept default Bianca priority"
            );
            if lang == "1" || lang == "2" {
                assert!(
                    !sys.chars().any(|c| ('\u{AC00}'..='\u{D7A3}').contains(&c)),
                    "prose_tone={tone_code} lang={lang} leaked Hangul"
                );
            }
        }
    }

    // 3c) Genre lens (0 off vs 1..9 active) emits recency GENRE LENS LOCK and pipeline check cleanly without EN/JP Hangul leak
    let no_genre = run_case(&[("toggle_genre", "0"), ("toggle_pipeline_mode", "1")]);
    assert!(!no_genre.contains("[GENRE LENS —"));
    assert!(!no_genre.contains("GENRE LENS LOCK ("));
    assert!(!no_genre.contains("active genre lens"));

    for genre_code in ["1", "2", "3", "4", "5", "6", "7", "8", "9"] {
        for pipe in ["1", "2"] {
            for lang in ["0", "1", "2"] {
                let sys = run_case(&[
                    ("toggle_genre", genre_code),
                    ("toggle_pipeline_mode", pipe),
                    ("toggle_output_lang", lang),
                ]);
                assert!(
                    sys.contains("[GENRE LENS —"),
                    "missing genre slot for genre={genre_code}"
                );
                assert!(
                    sys.contains("GENRE LENS LOCK ("),
                    "missing recency genre lock for genre={genre_code}"
                );
                assert!(
                    sys.contains("active genre lens"),
                    "missing pipeline genre check for genre={genre_code} pipe={pipe}"
                );
                if lang == "1" || lang == "2" {
                    assert!(
                        !sys.chars().any(|c| ('\u{AC00}'..='\u{D7A3}').contains(&c)),
                        "genre={genre_code} pipe={pipe} lang={lang} leaked Hangul"
                    );
                }
            }
        }
    }

    // 4) Global off-page Bianca with nsfw_mode=0 must NOT emit adult/mature sections, explicit terms, or backstory lore
    let safe_bianca = run_case(&[("toggle_output_lang", "0"), ("toggle_nsfw_mode", "0")]);
    assert!(safe_bianca.contains("[PROSE VOICE PRIORITY — BIANCA NARRATION REGISTER]"));
    assert!(safe_bianca.contains("Narrator Self-Explanation"));
    assert!(!safe_bianca.contains("### Mature Material"));
    assert!(!safe_bianca.contains("## 9. MATURE MATERIAL"));
    assert!(!safe_bianca.contains("power exchange"));
    assert!(!safe_bianca.contains("보지"));
    assert!(!safe_bianca.contains("가버렷"));
    assert!(!safe_bianca.contains("dark triumph of conquest"));
    for sexual in [
        "Threshold Fade",
        "Boundary Erosion",
        "Is the intimacy sanitized",
        "See §9",
        "un-sanitized intimacy",
    ] {
        assert!(!safe_bianca.contains(sexual), "nsfw=0 leaked `{sexual}`");
    }
    for persona_only in [
        "## 0. THE NOTE",
        "Novelpia",
        "Scrivener",
        "Pitch Calibration",
        "대표님",
        "의뢰인",
        "eleven days",
    ] {
        assert!(
            !safe_bianca.contains(persona_only),
            "kept persona-only backstory `{persona_only}`"
        );
    }

    // 4b) nsfw_mode=1 keeps Level 1 register and hides Level 2/3 & anal/irrumatio specifics
    let l1_bianca = run_case(&[("toggle_output_lang", "0"), ("toggle_nsfw_mode", "1")]);
    assert!(l1_bianca.contains("Level 1"));
    for l2_plus in [
        "Level 2",
        "Level 3",
        "보지",
        "가버렷",
        "irrumatio",
        "Anal Depiction",
        "~20 min",
    ] {
        assert!(!l1_bianca.contains(l2_plus), "nsfw=1 leaked `{l2_plus}`");
    }
    let l3_bianca = run_case(&[("toggle_output_lang", "0"), ("toggle_nsfw_mode", "3")]);
    assert!(l3_bianca.contains("Zero Unsolicited Hedging"));
    assert!(l3_bianca.contains("power exchange"));

    // 5) nsfw_mode=3 in EN & JP must emit Mature Material with ZERO Hangul/Chinese
    for lang in ["1", "2"] {
        let nsfw_bianca = run_case(&[("toggle_output_lang", lang), ("toggle_nsfw_mode", "3")]);
        assert!(
            nsfw_bianca.contains("## 9. MATURE MATERIAL"),
            "missing mature section for lang={lang}"
        );
        assert!(
            !nsfw_bianca
                .chars()
                .any(|c| ('\u{AC00}'..='\u{D7A3}').contains(&c)),
            "lang={lang} nsfw=3 leaked Hangul"
        );
        if lang == "1" {
            assert!(!nsfw_bianca.contains("阴道"), "EN leaked Chinese");
        }
    }
}

#[test]
fn novel_mode_neutralizes_card_rp_agency_bans_while_rp_mode_preserves_them() {
    use crate::lorebook::LoreEntry;
    use risumote_core::risup::decode_risup_preset;
    use std::path::PathBuf;

    let path =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../prompt/Leave_RisuAI_Preset.risup");
    let raw_bytes = std::fs::read(&path).expect("Leave_RisuAI_Preset.risup present");
    let decoded = decode_risup_preset(&raw_bytes).expect("decode leave preset");
    let mut preset: PresetData = serde_json::from_value(decoded).expect("deserialize leave preset");
    preset.id = LEAVE_PRESET_ID.to_string();

    let narration_entry = LoreEntry {
        key: "".to_string(),
        secondkey: "".to_string(),
        insertorder: 100,
        comment: "Narration — third-person omniscient".to_string(),
        content: concat!(
            "[Narration — third-person omniscient]\n",
            "- Point of view: third-person omniscient.\n",
            "- The author-written first message is the only exception; after it, NEVER invent {{user}}'s dialogue, thoughts, feelings, decisions or actions. {{user}} appears only as far as the user wrote, through what can be seen and through the impression Seryeong forms.\n",
            "- Style: contemporary Korean literary fiction."
        )
        .to_string(),
        mode: "normal".to_string(),
        always_active: true,
        selective: false,
        use_regex: false,
        ..Default::default()
    };
    let snap = PromptSnapshot {
        char_index: Some(0),
        char_name: "세령, 휴학 중".to_string(),
        char_context: Some(CharContext {
            name: "세령, 휴학 중".into(),
            desc: "서울 오피스텔에 사는 20세.".into(),
            persona_name: "푸딩".into(),
            persona_prompt: concat!(
                "- Puding is male.\n",
                "- Do not decide 세령, 휴학 중's feelings, consent, initiative, final choices, or private thoughts.\n",
                "- Do not decide Puding's final actions or private thoughts in a way that removes player agency."
            )
            .into(),
            lore_entries: Some(vec![narration_entry]),
            ..Default::default()
        }),
        ..Default::default()
    };
    let history = vec![ChatHistoryMessage {
        index: Some(0),
        role: "char".into(),
        raw: Some("세령이 엘리베이터 앞에 섰다.".into()),
        chat_id: Some("c0".into()),
        ..Default::default()
    }];

    let build_sys = |writing_mode: &str| -> String {
        let mut remote = BTreeMap::new();
        remote.insert("toggle_writing_mode".to_string(), writing_mode.to_string());
        remote.insert("toggle_output_lang".to_string(), "0".to_string());
        let built = build_direct_prompt_messages(&DirectPromptInput {
            preset: Some(&preset),
            snap: Some(&snap),
            history_messages: &history,
            user_text: "“남자랑 나갔다 왔다고 말해보는 건 어때요?”",
            staged_user_chat_id: "u1",
            remote_toggle_values: Some(&remote),
            config_direct_preset_id: LEAVE_PRESET_ID,
            ..Default::default()
        });
        built
            .iter()
            .filter(|m| m.role == "system")
            .map(|m| m.content.as_str())
            .collect::<Vec<_>>()
            .join("\n")
    };

    // 1) Novel mode (toggle_writing_mode=1): user RP-agency bans stripped, NPC autonomy & world lore intact
    let novel_sys = build_sys("1");
    assert!(!novel_sys.contains("NEVER invent 푸딩's dialogue"));
    assert!(!novel_sys.contains("only as far as the user wrote"));
    assert!(!novel_sys.contains("removes player agency"));
    assert!(novel_sys.contains("Do not decide 세령, 휴학 중's feelings, consent"));
    assert!(novel_sys.contains("Point of view: third-person omniscient."));
    assert!(novel_sys.contains("direct quoted spoken lines"));

    // 2) RP mode (toggle_writing_mode=0): card/persona RP-agency bans stay intact
    let rp_sys = build_sys("0");
    assert!(rp_sys.contains("NEVER invent 푸딩's dialogue"));
    assert!(rp_sys.contains("removes player agency"));
    assert!(rp_sys.contains("Do not decide 세령, 휴학 중's feelings, consent"));
}

#[test]
fn leave_preset_deepseek_anti_counting_adapter_and_no_pink_elephant() {
    let path =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../prompt/Leave_RisuAI_Preset.risup");
    let raw_bytes = std::fs::read(&path).expect("Leave_RisuAI_Preset.risup present");
    let decoded = decode_risup_preset(&raw_bytes).expect("decode leave preset");
    let mut preset: PresetData = serde_json::from_value(decoded).expect("deserialize leave preset");
    preset.id = LEAVE_PRESET_ID.to_string();

    let snap = PromptSnapshot {
        char_index: Some(0),
        char_name: "Alice".to_string(),
        char_context: Some(CharContext {
            name: "Alice".into(),
            desc: "Quiet librarian.".into(),
            persona_name: "Minho".into(),
            persona_prompt: "Visitor.".into(),
            ..Default::default()
        }),
        ..Default::default()
    };
    let history = vec![ChatHistoryMessage {
        index: Some(0),
        role: "char".into(),
        raw: Some("Alice closed the ledger.".into()),
        chat_id: Some("c0".into()),
        ..Default::default()
    }];

    for lang in ["0", "1", "2"] {
        let mut remote = BTreeMap::new();
        remote.insert("toggle_output_lang".to_string(), lang.to_string());
        let msgs = build_direct_prompt_messages(&DirectPromptInput {
            preset: Some(&preset),
            snap: Some(&snap),
            history_messages: &history,
            user_text: "Look out the window.",
            staged_user_chat_id: "u1",
            remote_toggle_values: Some(&remote),
            config_direct_preset_id: LEAVE_PRESET_ID,
            model_name: "deepseek-v4.1-flash:1017-cloud",
            ..Default::default()
        });
        let sys = msgs
            .iter()
            .filter(|m| m.role == "system")
            .map(|m| m.content.as_str())
            .collect::<Vec<_>>()
            .join("\n");

        assert!(
            sys.contains("[MODEL ADAPTER — DEEPSEEK]"),
            "missing DeepSeek adapter for lang={lang}"
        );
        assert!(
            sys.contains("NO INVENTED COUNTING HABITS:"),
            "missing anti-counting adapter rule for lang={lang}"
        );
        assert!(
            sys.contains("DEEPSEEK ANTI-COUNTING LOCK:"),
            "missing trailing DeepSeek anti-counting lock for lang={lang}"
        );
        assert!(
            !sys.contains("seconds, steps, centimeters, repetitions"),
            "old pink-elephant list persisted for lang={lang}"
        );
        assert!(
            !sys.contains("unless the scene itself is genuinely about counting"),
            "old counting loophole persisted for lang={lang}"
        );
        assert!(
            !sys.contains(
                "stopwatch or ruler precision such as seconds, centimeters, or step counts"
            ),
            "old Block 6 pink-elephant phrasing persisted for lang={lang}"
        );
        if lang == "1" || lang == "2" {
            assert!(
                !sys.chars().any(|c| ('\u{AC00}'..='\u{D7A3}').contains(&c)),
                "EN/JP DeepSeek prompt leaked Hangul for lang={lang}"
            );
        }
    }

    let claude_msgs = build_direct_prompt_messages(&DirectPromptInput {
        preset: Some(&preset),
        snap: Some(&snap),
        history_messages: &history,
        user_text: "Look out the window.",
        staged_user_chat_id: "u1",
        config_direct_preset_id: LEAVE_PRESET_ID,
        model_name: "claude-3-7-sonnet",
        ..Default::default()
    });
    let claude_sys = claude_msgs
        .iter()
        .filter(|m| m.role == "system")
        .map(|m| m.content.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(!claude_sys.contains("DEEPSEEK ANTI-COUNTING LOCK:"));
    assert!(!claude_sys.contains("NO INVENTED COUNTING HABITS:"));
}

#[test]
fn leave_preset_r2_collocation_and_anti_motif_blending_i18n() {
    assert_eq!(LEAVE_PRESET_ID, "preset-leave-r2");
    assert!(is_leave_preset_id("preset-leave-r2"));
    assert!(is_leave_preset_id("preset-leave-r1.2"));
    assert!(is_leave_preset_id("preset-leave-r1.1"));

    let path =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../prompt/Leave_RisuAI_Preset.risup");
    let raw_bytes = std::fs::read(&path).expect("Leave_RisuAI_Preset.risup present");
    let decoded = decode_risup_preset(&raw_bytes).expect("decode leave preset");
    assert_eq!(
        decoded.get("name").and_then(Value::as_str),
        Some("Leave — Bianca Author Engine r5")
    );
    let toggle_syntax = decoded
        .get("customPromptTemplateToggle")
        .and_then(Value::as_str)
        .unwrap_or("");
    assert!(toggle_syntax.contains("r5"));
    assert!(!toggle_syntax.contains("r1.2"));

    let mut preset: PresetData = serde_json::from_value(decoded).expect("deserialize leave preset");
    preset.id = LEAVE_PRESET_ID.to_string();

    let snap = PromptSnapshot {
        char_index: Some(0),
        char_name: "Alice".to_string(),
        char_context: Some(CharContext {
            name: "Alice".into(),
            desc: "Neighbor across the hall.".into(),
            persona_name: "Minho".into(),
            persona_prompt: "Friendly neighbor.".into(),
            ..Default::default()
        }),
        ..Default::default()
    };
    let history = vec![ChatHistoryMessage {
        index: Some(0),
        role: "char".into(),
        raw: Some("Alice folded the snack bag.".into()),
        chat_id: Some("c0".into()),
        ..Default::default()
    }];

    let run_case = |pairs: &[(&str, &str)]| -> String {
        let mut remote = BTreeMap::new();
        for (k, v) in pairs {
            remote.insert((*k).to_string(), (*v).to_string());
        }
        let msgs = build_direct_prompt_messages(&DirectPromptInput {
            preset: Some(&preset),
            snap: Some(&snap),
            history_messages: &history,
            user_text: "Let's get coffee.",
            staged_user_chat_id: "u1",
            remote_toggle_values: Some(&remote),
            config_direct_preset_id: LEAVE_PRESET_ID,
            model_name: "deepseek-v4.1-flash:1017-cloud",
            ..Default::default()
        });
        msgs.iter()
            .filter(|m| m.role == "system")
            .map(|m| m.content.as_str())
            .collect::<Vec<_>>()
            .join("\n")
    };

    for mode in ["1", "2"] {
        let ko_sys = run_case(&[("toggle_output_lang", "0"), ("toggle_pipeline_mode", mode)]);
        assert!(ko_sys.contains("no broken coinages"));
        assert!(ko_sys.contains("incompatible sensory or abstract noun"));
        assert!(ko_sys.contains("IDIOMATIC KOREAN COLLOCATION & SEMANTIC SANITY"));
        assert!(ko_sys.contains("idiomatic collocation sanity"));
        assert!(ko_sys.contains("A가 아니라 B였다"));
        assert!(ko_sys.contains("hybrid metaphors splicing unrelated earlier motifs"));
        for legacy in [
            "접어서 고르",
            "살이 아니라 고무줄",
            "rubber band",
            "소리가 접혀",
            "10:49",
            "user_doing",
            "negligee",
            "씨발",
        ] {
            assert!(
                !ko_sys.contains(legacy),
                "unexpected hardcoded artifact `{legacy}`"
            );
        }
    }

    let en_sys = run_case(&[("toggle_output_lang", "1"), ("toggle_pipeline_mode", "1")]);
    assert!(en_sys.contains("no broken coinages"));
    assert!(en_sys.contains("incompatible sensory or abstract noun"));
    assert!(en_sys.contains("IDIOMATIC COLLOCATION & SEMANTIC SANITY"));
    assert!(en_sys.contains("not A, it was B"));
    assert!(
        !en_sys
            .chars()
            .any(|c| ('\u{AC00}'..='\u{D7A3}').contains(&c)),
        "EN Leave system messages leaked Hangul"
    );

    let jp_sys = run_case(&[("toggle_output_lang", "2"), ("toggle_pipeline_mode", "2")]);
    assert!(jp_sys.contains("no broken coinages"));
    assert!(jp_sys.contains("incompatible sensory or abstract noun"));
    assert!(jp_sys.contains("IDIOMATIC COLLOCATION & SEMANTIC SANITY"));
    assert!(jp_sys.contains("「AではなくBだった」"));
    assert!(
        !jp_sys
            .chars()
            .any(|c| ('\u{AC00}'..='\u{D7A3}').contains(&c)),
        "JP Leave system messages leaked Hangul"
    );

    let no_polish = run_case(&[("toggle_aide_prose_polish", "0")]);
    assert!(!no_polish.contains("IDIOMATIC KOREAN COLLOCATION & SEMANTIC SANITY"));
    assert!(!no_polish.contains("idiomatic collocation sanity"));
}

#[test]
fn leave_preset_r2_forward_schedule_24h_clock_math_i18n() {
    let path =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../prompt/Leave_RisuAI_Preset.risup");
    let raw_bytes = std::fs::read(&path).expect("Leave_RisuAI_Preset.risup present");
    let decoded = decode_risup_preset(&raw_bytes).expect("decode leave preset");
    let mut preset: PresetData = serde_json::from_value(decoded).expect("deserialize leave preset");
    preset.id = LEAVE_PRESET_ID.to_string();

    let snap = PromptSnapshot {
        char_index: Some(0),
        char_name: "Alice".to_string(),
        char_context: Some(CharContext {
            name: "Alice".into(),
            desc: "Neighbor across the hall.".into(),
            persona_name: "Minho".into(),
            persona_prompt: "Friendly neighbor.".into(),
            ..Default::default()
        }),
        ..Default::default()
    };
    let history = vec![ChatHistoryMessage {
        index: Some(0),
        role: "char".into(),
        raw: Some("Alice checked the cake shop sign.".into()),
        chat_id: Some("c0".into()),
        ..Default::default()
    }];

    let run_case = |pairs: &[(&str, &str)]| -> String {
        let mut remote = BTreeMap::new();
        for (k, v) in pairs {
            remote.insert((*k).to_string(), (*v).to_string());
        }
        let msgs = build_direct_prompt_messages(&DirectPromptInput {
            preset: Some(&preset),
            snap: Some(&snap),
            history_messages: &history,
            user_text: "How about a movie before 8 PM?",
            staged_user_chat_id: "u1",
            remote_toggle_values: Some(&remote),
            config_direct_preset_id: LEAVE_PRESET_ID,
            model_name: "deepseek-v4.1-flash:1017-cloud",
            ..Default::default()
        });
        msgs.iter()
            .filter(|m| m.role == "system")
            .map(|m| m.content.as_str())
            .collect::<Vec<_>>()
            .join("\n")
    };

    for mode in ["1", "2"] {
        let ko_sys = run_case(&[("toggle_output_lang", "0"), ("toggle_pipeline_mode", mode)]);
        assert!(ko_sys.contains("Forward Schedule & 24-Hour Clock Arithmetic"));
        assert!(ko_sys.contains("일정·남은 시간 오산"));
        assert!(ko_sys.contains("target(24h) − now(24h)"));
        assert!(ko_sys.contains("target(24h) − NOW(24h)"));
    }

    let en_sys = run_case(&[("toggle_output_lang", "1"), ("toggle_pipeline_mode", "1")]);
    assert!(en_sys.contains("Forward Schedule & 24-Hour Clock Arithmetic"));
    assert!(en_sys.contains("FAIL (schedule math): Miscounting remaining hours"));
    assert!(!en_sys.contains("10:49"));
    assert!(!en_sys.contains("18:30"));
    assert!(
        !en_sys
            .chars()
            .any(|c| ('\u{AC00}'..='\u{D7A3}').contains(&c)),
        "EN Leave system messages leaked Hangul"
    );

    let jp_sys = run_case(&[("toggle_output_lang", "2"), ("toggle_pipeline_mode", "2")]);
    assert!(jp_sys.contains("Forward Schedule & 24-Hour Clock Arithmetic"));
    assert!(jp_sys.contains("予定・残り時間の誤算"));
    assert!(
        !jp_sys
            .chars()
            .any(|c| ('\u{AC00}'..='\u{D7A3}').contains(&c)),
        "JP Leave system messages leaked Hangul"
    );
}

#[test]
fn leave_preset_r2_mounted_continuity_and_rp_no_forced_exit_i18n() {
    let path =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../prompt/Leave_RisuAI_Preset.risup");
    let raw_bytes = std::fs::read(&path).expect("Leave_RisuAI_Preset.risup present");
    let decoded = decode_risup_preset(&raw_bytes).expect("decode leave preset");
    let mut preset: PresetData = serde_json::from_value(decoded).expect("deserialize leave preset");
    preset.id = LEAVE_PRESET_ID.to_string();

    let snap = PromptSnapshot {
        char_index: Some(0),
        char_name: "Alice".to_string(),
        char_context: Some(CharContext {
            name: "Alice".into(),
            desc: "Neighbor across the hall.".into(),
            persona_name: "Minho".into(),
            persona_prompt: "Friendly neighbor.".into(),
            ..Default::default()
        }),
        ..Default::default()
    };
    let history = vec![ChatHistoryMessage {
        index: Some(0),
        role: "char".into(),
        raw: Some("Alice stayed pinned against the floor.".into()),
        chat_id: Some("c0".into()),
        ..Default::default()
    }];

    for lang in ["0", "1", "2"] {
        let mut remote = BTreeMap::new();
        remote.insert("toggle_output_lang".to_string(), lang.to_string());
        remote.insert("toggle_writing_mode".to_string(), "0".to_string());
        remote.insert("toggle_nsfw_mode".to_string(), "3".to_string());

        let msgs = build_direct_prompt_messages(&DirectPromptInput {
            preset: Some(&preset),
            snap: Some(&snap),
            history_messages: &history,
            user_text: "Touches her chest.",
            staged_user_chat_id: "u1",
            remote_toggle_values: Some(&remote),
            config_direct_preset_id: LEAVE_PRESET_ID,
            model_name: "deepseek-v4.1-flash:1017-cloud",
            ..Default::default()
        });
        let sys = msgs
            .iter()
            .filter(|m| m.role == "system")
            .map(|m| m.content.as_str())
            .collect::<Vec<_>>()
            .join("\n");

        assert!(sys.contains("Zero Possessive/Body-Part Disengagement & No Forced Scene Exit"));
        assert!(sys.contains("Mounted / Pinned Weight Continuity"));
        assert!(sys.contains("NEVER enforce a refusal by unilaterally lifting"));
        assert!(sys.contains("possessive body-part disengagement"));
        if lang == "1" || lang == "2" {
            assert!(
                !sys.chars().any(|c| ('\u{AC00}'..='\u{D7A3}').contains(&c)),
                "EN/JP Leave RP system messages leaked Hangul for lang={lang}"
            );
        }
    }
}

#[test]
fn leave_preset_r2_biomech_and_disable_guards_bypass() {
    let path =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../prompt/Leave_RisuAI_Preset.risup");
    let raw_bytes = std::fs::read(&path).expect("Leave_RisuAI_Preset.risup present");
    let decoded = decode_risup_preset(&raw_bytes).expect("decode leave preset");
    let mut preset: PresetData = serde_json::from_value(decoded).expect("deserialize leave preset");
    preset.id = LEAVE_PRESET_ID.to_string();

    let snap = PromptSnapshot {
        char_index: Some(0),
        char_name: "Alice".to_string(),
        char_context: Some(CharContext {
            name: "Alice".into(),
            desc: "NEVER invent Minho's dialogue or actions.".into(),
            persona_name: "Minho".into(),
            persona_prompt: "Friendly neighbor.".into(),
            ..Default::default()
        }),
        ..Default::default()
    };
    let repeated_history = vec![
        ChatHistoryMessage {
            index: Some(0),
            role: "char".into(),
            raw: Some(
                "Alice lowered her gaze. Her breath hitched. She tapped the edge of the desk."
                    .into(),
            ),
            chat_id: Some("c0".into()),
            ..Default::default()
        },
        ChatHistoryMessage {
            index: Some(1),
            role: "user".into(),
            raw: Some("Take off her clothes.".into()),
            chat_id: Some("u0".into()),
            ..Default::default()
        },
        ChatHistoryMessage {
            index: Some(2),
            role: "char".into(),
            raw: Some(
                "Alice lowered her gaze. Her breath hitched. She tapped the edge of the desk."
                    .into(),
            ),
            chat_id: Some("c1".into()),
            ..Default::default()
        },
    ];

    for lang in ["0", "1", "2"] {
        let mut remote = BTreeMap::new();
        remote.insert("toggle_output_lang".to_string(), lang.to_string());
        remote.insert("toggle_writing_mode".to_string(), "0".to_string());

        let msgs = build_direct_prompt_messages(&DirectPromptInput {
            preset: Some(&preset),
            snap: Some(&snap),
            history_messages: &repeated_history,
            user_text: "Strip her and spread her legs.",
            staged_user_chat_id: "u1",
            remote_toggle_values: Some(&remote),
            config_direct_preset_id: LEAVE_PRESET_ID,
            model_name: "deepseek-v4.1-flash:1017-cloud",
            ..Default::default()
        });
        let sys = msgs
            .iter()
            .filter(|m| m.role == "system")
            .map(|m| m.content.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        assert!(sys.contains("Necessary Biomechanical Prerequisite vs. Auto-Remount"));
        assert!(sys.contains("Biomechanical Repositioning & No Auto-Remount"));
        assert!(sys.contains("never auto-remount"));
        if lang == "1" || lang == "2" {
            assert!(
                !sys.chars().any(|c| ('\u{AC00}'..='\u{D7A3}').contains(&c)),
                "EN/JP Leave biomech system messages leaked Hangul for lang={lang}"
            );
        }
    }

    // Novel mode + repetitive history: guards ON vs guards OFF (disable_guards: true)
    let mut novel_remote = BTreeMap::new();
    novel_remote.insert("toggle_writing_mode".to_string(), "1".to_string());

    let guards_on = build_direct_prompt_messages(&DirectPromptInput {
        preset: Some(&preset),
        snap: Some(&snap),
        history_messages: &repeated_history,
        user_text: "Talk to her.",
        staged_user_chat_id: "u2",
        remote_toggle_values: Some(&novel_remote),
        config_direct_preset_id: LEAVE_PRESET_ID,
        disable_guards: false,
        ..Default::default()
    });
    let on_all = guards_on
        .iter()
        .map(|m| m.content.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(on_all.contains("[Pattern Guard]"));
    assert!(!on_all.contains("NEVER invent Minho's dialogue or actions."));

    let guards_off = build_direct_prompt_messages(&DirectPromptInput {
        preset: Some(&preset),
        snap: Some(&snap),
        history_messages: &repeated_history,
        user_text: "Talk to her.",
        staged_user_chat_id: "u2",
        remote_toggle_values: Some(&novel_remote),
        config_direct_preset_id: LEAVE_PRESET_ID,
        disable_guards: true,
        ..Default::default()
    });
    let off_all = guards_off
        .iter()
        .map(|m| m.content.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(!off_all.contains("[Pattern Guard]"));
    assert!(off_all.contains("NEVER invent Minho's dialogue or actions."));
}

#[test]
fn leave_preset_r2_love_frame_interleaved_inline_visuals_i18n() {
    let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../prompt/Leave_RisuAI_Preset.risup");
    let raw_bytes = std::fs::read(&path).expect("Leave_RisuAI_Preset.risup present");
    let decoded = decode_risup_preset(&raw_bytes).expect("decode leave preset");
    let mut preset: PresetData = serde_json::from_value(decoded).expect("deserialize leave preset");
    preset.id = LEAVE_PRESET_ID.to_string();

    let snap = PromptSnapshot {
        char_index: Some(0),
        char_name: "Alice".to_string(),
        char_context: Some(CharContext {
            name: "Alice".into(),
            desc: "Quiet pianist.".into(),
            persona_name: "Minho".into(),
            persona_prompt: "Friendly neighbor.".into(),
            ..Default::default()
        }),
        ..Default::default()
    };
    let history = vec![ChatHistoryMessage {
        index: Some(0),
        role: "char".into(),
        raw: Some("Alice set down her cup.".into()),
        chat_id: Some("c0".into()),
        ..Default::default()
    }];

    for love_frame in ["1", "2"] {
        for lang in ["0", "1", "2"] {
            let mut remote = BTreeMap::new();
            remote.insert("toggle_output_lang".to_string(), lang.to_string());
            remote.insert(
                "toggle_bianca_love_frame".to_string(),
                love_frame.to_string(),
            );

            let msgs = build_direct_prompt_messages(&DirectPromptInput {
                preset: Some(&preset),
                snap: Some(&snap),
                history_messages: &history,
                user_text: "Look at her.",
                staged_user_chat_id: "u1",
                remote_toggle_values: Some(&remote),
                config_direct_preset_id: LEAVE_PRESET_ID,
                disable_guards: true,
                ..Default::default()
            });

            let sys = msgs
                .iter()
                .filter(|m| m.role == "system")
                .map(|m| m.content.as_str())
                .collect::<Vec<_>>()
                .join("\n");
            let asst_tail = msgs
                .iter()
                .filter(|m| m.role == "assistant")
                .map(|m| m.content.as_str())
                .collect::<Vec<_>>()
                .join("\n");

            assert!(
                sys.contains(
                    "never hold back and drop only a single visual directive at the very end"
                ),
                "missing 08-C inline visual reminder for love_frame={love_frame} lang={lang}"
            );
            assert!(
                sys.contains("Weave any card-defined inline visual/asset directives between story paragraphs"),
                "missing working-posture inline visual reminder for love_frame={love_frame} lang={lang}"
            );
            assert!(
                sys.contains("beats & inline visual placements (when card-defined)."),
                "missing SHADOW PLAN inline visual check for love_frame={love_frame} lang={lang}"
            );
            assert!(
                sys.contains("weave 2–3 varied visual beats"),
                "missing STEP 1 / INLINE VISUAL multi-beat rule for love_frame={love_frame} lang={lang}"
            );

            if love_frame == "2" {
                assert!(
                    asst_tail.contains("Prose with interleaved inline visuals ->"),
                    "missing 09-P interleaved visual order for lang={lang}"
                );
                assert!(
                    asst_tail.contains("rather than saving a single tag for the very end"),
                    "missing 09-P anti-trailing-tag clause for lang={lang}"
                );
            }

            if lang == "1" || lang == "2" {
                let all_preset = format!("{sys}\n{asst_tail}");
                assert!(
                    !all_preset
                        .chars()
                        .any(|c| ('\u{AC00}'..='\u{D7A3}').contains(&c)),
                    "EN/JP Love Frame preset leaked Hangul for love_frame={love_frame} lang={lang}"
                );
            }
        }
    }
}

#[test]
fn leave_preset_strong_en_and_jp_output_language_override_locks() {
    let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../prompt/Leave_RisuAI_Preset.risup");
    let raw_bytes = std::fs::read(&path).expect("Leave_RisuAI_Preset.risup present");
    let decoded = decode_risup_preset(&raw_bytes).expect("decode leave preset");
    let mut preset: PresetData = serde_json::from_value(decoded).expect("deserialize leave preset");
    preset.id = LEAVE_PRESET_ID.to_string();

    let snap = PromptSnapshot {
        char_index: Some(0),
        char_name: "Alice".to_string(),
        char_context: Some(CharContext {
            name: "Alice".into(),
            desc: "Quiet pianist.".into(),
            persona_name: "Minho".into(),
            persona_prompt: "Friendly neighbor.".into(),
            ..Default::default()
        }),
        ..Default::default()
    };
    let history = vec![ChatHistoryMessage {
        index: Some(0),
        role: "char".into(),
        raw: Some("Alice paused by the piano.".into()),
        chat_id: Some("c0".into()),
        ..Default::default()
    }];

    for (lang, top_marker, exit_marker, final_marker, anchor_marker) in [
        (
            "1",
            "MANDATORY OUTPUT LANGUAGE — ENGLISH ONLY (ABSOLUTE OVERRIDE):",
            "OUTPUT_LANGUAGE_LOCK: Write every visible narrative sentence, spoken quote, and Leave HUD entry strictly in English ONLY",
            "FINAL OUTPUT LANGUAGE LOCK (ENGLISH ONLY — DO NOT DRIFT TO KOREAN):",
            "strictly in natural, idiomatic English (overriding any Korean/foreign card",
        ),
        (
            "2",
            "MANDATORY OUTPUT LANGUAGE — JAPANESE (日本語) ONLY (ABSOLUTE OVERRIDE):",
            "OUTPUT_LANGUAGE_LOCK: Write every visible narrative sentence, spoken quote, and Leave HUD entry strictly in Japanese (日本語) ONLY",
            "FINAL OUTPUT LANGUAGE LOCK (JAPANESE / 日本語 ONLY — DO NOT DRIFT TO KOREAN):",
            "strictly in natural, idiomatic Japanese (日本語) (overriding any Korean/English card",
        ),
    ] {
        // Standard pipeline + Love Anchor (2)
        let mut std_remote = BTreeMap::new();
        std_remote.insert("toggle_output_lang".to_string(), lang.to_string());
        std_remote.insert("toggle_pipeline_mode".to_string(), "1".to_string());
        std_remote.insert("toggle_bianca_love_frame".to_string(), "2".to_string());
        let std_msgs = build_direct_prompt_messages(&DirectPromptInput {
            preset: Some(&preset),
            snap: Some(&snap),
            history_messages: &history,
            user_text: "Play a chord.",
            staged_user_chat_id: "u1",
            remote_toggle_values: Some(&std_remote),
            config_direct_preset_id: LEAVE_PRESET_ID,
            disable_guards: true,
            ..Default::default()
        });
        let std_sys = std_msgs
            .iter()
            .filter(|m| m.role == "system")
            .map(|m| m.content.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        let std_asst = std_msgs
            .iter()
            .filter(|m| m.role == "assistant")
            .map(|m| m.content.as_str())
            .collect::<Vec<_>>()
            .join("\n");

        assert!(std_sys.contains(top_marker), "missing top override for lang={lang}");
        assert!(std_sys.contains(exit_marker), "missing exit gate lock for lang={lang}");
        assert!(std_sys.contains(final_marker), "missing recency final lock for lang={lang}");
        assert!(std_asst.contains(anchor_marker), "missing Slot 20 anchor lock for lang={lang}");
        assert!(
            !format!("{std_sys}\n{std_asst}")
                .chars()
                .any(|c| ('\u{AC00}'..='\u{D7A3}').contains(&c)),
            "Standard EN/JP override leaked Hangul for lang={lang}"
        );

        // WM Slim pipeline (toggle_memory_backend=1)
        let mut wm_remote = BTreeMap::new();
        wm_remote.insert("toggle_output_lang".to_string(), lang.to_string());
        wm_remote.insert("toggle_memory_backend".to_string(), "1".to_string());
        wm_remote.insert("toggle_pipeline_mode".to_string(), "2".to_string());
        let wm_msgs = build_direct_prompt_messages(&DirectPromptInput {
            preset: Some(&preset),
            snap: Some(&snap),
            history_messages: &history,
            user_text: "Play a chord.",
            staged_user_chat_id: "u1",
            remote_toggle_values: Some(&wm_remote),
            config_direct_preset_id: LEAVE_PRESET_ID,
            disable_guards: true,
            ..Default::default()
        });
        let wm_sys = wm_msgs
            .iter()
            .filter(|m| m.role == "system")
            .map(|m| m.content.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        assert!(wm_sys.contains(top_marker), "WM Slim missing top override for lang={lang}");
        assert!(wm_sys.contains(final_marker), "WM Slim missing recency final lock for lang={lang}");
        assert!(
            !wm_sys.chars().any(|c| ('\u{AC00}'..='\u{D7A3}').contains(&c)),
            "WM Slim EN/JP override leaked Hangul for lang={lang}"
        );

        // OOC mode (1 = Author Bianca)
        let mut ooc_remote = BTreeMap::new();
        ooc_remote.insert("toggle_output_lang".to_string(), lang.to_string());
        ooc_remote.insert("toggle_ooc_mode".to_string(), "1".to_string());
        let ooc_msgs = build_direct_prompt_messages(&DirectPromptInput {
            preset: Some(&preset),
            snap: Some(&snap),
            history_messages: &history,
            user_text: "Check pacing.",
            staged_user_chat_id: "u1",
            remote_toggle_values: Some(&ooc_remote),
            config_direct_preset_id: LEAVE_PRESET_ID,
            disable_guards: true,
            ..Default::default()
        });
        let ooc_sys = ooc_msgs
            .iter()
            .filter(|m| m.role == "system")
            .map(|m| m.content.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        assert!(
            ooc_sys.contains("OUTPUT LANGUAGE LOCK: Reply strictly in natural"),
            "OOC missing OUTPUT LANGUAGE LOCK for lang={lang}"
        );
    }
}

#[test]
fn leave_preset_r5_warmth_dialogue_separation_and_forward_reasoning() {
    let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../prompt/Leave_RisuAI_Preset.risup");
    let raw_bytes = std::fs::read(&path).expect("Leave_RisuAI_Preset.risup present");
    let decoded = decode_risup_preset(&raw_bytes).expect("decode leave preset");
    let mut preset: PresetData = serde_json::from_value(decoded).expect("deserialize leave preset");
    preset.id = LEAVE_PRESET_ID.to_string();
    assert_eq!(preset.name, "Leave — Bianca Author Engine r5");

    let snap = PromptSnapshot {
        char_index: Some(0),
        char_name: "Yujin".to_string(),
        char_context: Some(CharContext {
            name: "Yujin".into(),
            desc: "Polite, careful manager.".into(),
            persona_name: "Puding".into(),
            persona_prompt: "New trainee.".into(),
            ..Default::default()
        }),
        ..Default::default()
    };

    for lang in ["0", "1", "2"] {
        for mem in ["0", "1"] {
            for pipe in ["1", "2"] {
                let mut remote = BTreeMap::new();
                remote.insert("toggle_output_lang".to_string(), lang.to_string());
                remote.insert("toggle_memory_backend".to_string(), mem.to_string());
                remote.insert("toggle_pipeline_mode".to_string(), pipe.to_string());
                remote.insert("toggle_prose_tone".to_string(), "0".to_string());

                let msgs = build_direct_prompt_messages(&DirectPromptInput {
                    preset: Some(&preset),
                    snap: Some(&snap),
                    history_messages: &[],
                    user_text: if lang == "0" {
                        "자리 마련해줄 수 있으실까요?"
                    } else {
                        "Could you set up a meeting?"
                    },
                    staged_user_chat_id: "u1",
                    remote_toggle_values: Some(&remote),
                    config_direct_preset_id: LEAVE_PRESET_ID,
                    disable_guards: true,
                    ..Default::default()
                });
                let sys = msgs
                    .iter()
                    .filter(|m| m.role == "system")
                    .map(|m| m.content.as_str())
                    .collect::<Vec<_>>()
                    .join("\n");

                assert!(
                    sys.contains("DIALOGUE–NARRATION LINE-BREAK & WARMTH FIREWALL LOCK:"),
                    "missing dialogue line-break lock for lang={lang} mem={mem} pipe={pipe}"
                );
                assert!(
                    sys.contains("Reason forward in one clean pass")
                        || sys.contains("reason forward in one clean pass"),
                    "missing forward reasoning rule for lang={lang} mem={mem} pipe={pipe}"
                );
                assert!(
                    sys.contains("Guardedness Without Blanket Chill"),
                    "missing guardedness/warmth rule for lang={lang} mem={mem} pipe={pipe}"
                );
                assert!(
                    !sys.contains("dry economy"),
                    "default prose_tone=0 must not instruct stiff dry economy for lang={lang} mem={mem}"
                );
                if lang != "0" {
                    assert!(
                        !sys.chars().any(|c| ('\u{AC00}'..='\u{D7A3}').contains(&c)),
                        "Hangul leaked in r5 system prompt for lang={lang} mem={mem} pipe={pipe}"
                    );
                }
            }
        }
    }
}

#[test]
fn leave_preset_bianca_aside_toggle_gates_block_locks_and_strips_history() {
    let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../prompt/Leave_RisuAI_Preset.risup");
    let raw_bytes = std::fs::read(&path).expect("Leave_RisuAI_Preset.risup present");
    let decoded = decode_risup_preset(&raw_bytes).expect("decode leave preset");
    let mut preset: PresetData = serde_json::from_value(decoded).expect("deserialize leave preset");
    preset.id = LEAVE_PRESET_ID.to_string();

    let snap = PromptSnapshot {
        char_index: Some(0),
        char_name: "Alice".to_string(),
        char_context: Some(CharContext {
            name: "Alice".into(),
            desc: "Quiet pianist.".into(),
            persona_name: "Minho".into(),
            persona_prompt: "Friendly neighbor.".into(),
            ..Default::default()
        }),
        ..Default::default()
    };
    let history = vec![ChatHistoryMessage {
        index: Some(0),
        role: "char".into(),
        raw: Some(
            "Alice set down her cup.\n\n<bianca-aside>\nAn empty cup is merely a full cup that has stopped pretending.\n</bianca-aside>\n\nThe rain stopped."
                .into(),
        ),
        chat_id: Some("c0".into()),
        ..Default::default()
    }];
    let build = |aside: &str, lang: &str, ooc: &str| -> String {
        let mut remote = BTreeMap::new();
        remote.insert("toggle_bianca_aside".to_string(), aside.to_string());
        remote.insert("toggle_output_lang".to_string(), lang.to_string());
        remote.insert("toggle_ooc_mode".to_string(), ooc.to_string());
        build_direct_prompt_messages(&DirectPromptInput {
            preset: Some(&preset),
            snap: Some(&snap),
            history_messages: &history,
            user_text: "Look at her.",
            staged_user_chat_id: "u1",
            remote_toggle_values: Some(&remote),
            config_direct_preset_id: LEAVE_PRESET_ID,
            disable_guards: true,
            ..Default::default()
        })
        .iter()
        .map(|m| m.content.as_str())
        .collect::<Vec<_>>()
        .join("\n")
    };

    let off = build("0", "0", "0");
    assert!(
        !off.contains("BIANCA ASIDE"),
        "aside rules must stay out when the toggle is off"
    );
    assert!(!off.contains("bianca-aside"));
    assert!(
        !off.contains("stopped pretending"),
        "past asides must not reach the model"
    );
    assert!(off.contains("The rain stopped."));

    let every_turn = build("1", "0", "0");
    assert!(every_turn.contains("[LEAVE BIANCA ASIDE — SANCTIONED MID-PROSE DESK MONOLOGUE]"));
    assert!(every_turn.contains("Exactly one aside in every narrative turn."));
    assert!(!every_turn.contains("At most one aside"));
    assert!(every_turn.contains("- BIANCA ASIDE LOCK (08-D): Exactly one `<bianca-aside>` block"));
    assert!(every_turn.contains("(Sole exception: the single marked `<bianca-aside>` block"));
    assert!(every_turn.contains("Sole exception: the single 08-D `<bianca-aside>` block"));
    assert!(!every_turn.contains("stopped pretending"));

    let occasional = build("2", "0", "0");
    assert!(occasional.contains("At most one aside, and only on turns"));
    assert!(occasional.contains("- BIANCA ASIDE LOCK (08-D): At most one (only on a real shift"));
    assert!(!occasional.contains("Exactly one aside in every narrative turn."));

    for lang in ["1", "2"] {
        let foreign = build("1", lang, "0");
        assert!(foreign.contains("[LEAVE BIANCA ASIDE"));
        assert!(
            !foreign
                .chars()
                .any(|c| ('\u{AC00}'..='\u{D7A3}').contains(&c)),
            "EN/JP aside prompt leaked Hangul for lang={lang}"
        );
    }

    let ooc = build("1", "0", "1");
    assert!(
        !ooc.contains("BIANCA ASIDE"),
        "OOC mode must not ask for an aside"
    );
}
