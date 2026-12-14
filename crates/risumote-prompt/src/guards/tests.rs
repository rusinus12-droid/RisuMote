// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
use super::*;

#[test]
fn restores_sliding_stripped_tags() {
    let pre = vec![
        PromptMessage::new("system", "Use <hy-status>ok</hy-status>."),
        PromptMessage::new("assistant", "First line here.\n\n<hy-status>s1</hy-status>")
            .with_memo(Some("a1".into())),
        PromptMessage::new("user", "next"),
        PromptMessage::new(
            "assistant",
            "Second line here.\n\n<hy-status>s2</hy-status>",
        )
        .with_memo(Some("a2".into())),
    ];
    let post = vec![
        PromptMessage::new("system", "Use <hy-status>ok</hy-status>."),
        PromptMessage::new("assistant", "First line here.").with_memo(Some("a1".into())),
        PromptMessage::new("user", "next"),
        PromptMessage::new(
            "assistant",
            "Second line here.\n\n<hy-status>s2</hy-status>",
        )
        .with_memo(Some("a2".into())),
    ];
    let restored = restore_sliding_stripped_assistant_tags(&pre, &post);
    assert!(restored[1].content.contains("<hy-status>s1</hy-status>"));
}

#[test]
fn audits_korean_foreign_leaks_and_impersonation() {
    let draft = "서연이 차분하게 숨을 고르며 창밖을 바라보았다. 바람이 불어오고 거리에는 조용한 오후의 햇살이 내려앉아 있었다. 무릎을 그의 손他的手 위로 올렸고 softly 미소 지었다.\n\n[☀️ 03/04 | Park]\n<statusdata>hud</statusdata>";
    let audit = audit_draft_with_deterministic_guards(
        draft,
        &DeterministicAuditOptions {
            prev_assistant_text: "",
            user_text: "창밖을 보자.",
            persona_name: "민수",
            is_rp_mode: true,
            is_novel_mode: false,
            intimate_asset_mode: false,
            registered_assets: None,
        },
    );
    let codes: Vec<&str> = audit.issues.iter().map(|i| i.code.as_str()).collect();
    assert!(codes.contains(&"cjk_language_leak"), "codes={codes:?}");
    assert!(codes.contains(&"english_language_leak"), "codes={codes:?}");
    assert!(codes.contains(&"footer_order_violation"), "codes={codes:?}");
}

#[test]
fn prunes_stale_transient_araya_hooks() {
    let msgs = vec![
        PromptMessage::new(
            "system",
            "<ARAYA_MEMORY>\n[AXIS SUMMARY]\n[P]\n- [T1] 답을 기다리는 중\n- [T1] 비밀 약속을 지켜야 함\n[N]\n- [T4] 산책함\n</ARAYA_MEMORY>",
        ),
        PromptMessage::new("user", "u1"),
        PromptMessage::new("assistant", "a1"),
        PromptMessage::new("user", "u2"),
        PromptMessage::new("assistant", "a2"),
        PromptMessage::new("user", "u3"),
        PromptMessage::new("assistant", "a3"),
        PromptMessage::new("user", "u4"),
        PromptMessage::new("assistant", "a4"),
    ];
    let pruned = prune_stale_araya_pending_hooks(&msgs);
    assert!(!pruned[0].content.contains("답을 기다리는 중"));
    assert!(pruned[0].content.contains("비밀 약속을 지켜야 함"));
}

#[test]
fn hoists_static_bot_block_and_moves_cache_point() {
    let long_static = format!(
        "[Opening rules]\nopening scenario: {}\nPICTURES (cat, dog)",
        "a".repeat(310)
    );
    let mut sys = PromptMessage::new("system", "Main sys");
    sys.cache_point = Some(true);
    let msgs = vec![
        sys,
        PromptMessage::new("assistant", "Hello").with_memo(Some("a1".into())),
        PromptMessage::new("user", "Real input").with_memo(Some("u1".into())),
        PromptMessage::new("system", long_static),
        PromptMessage::new("user", "[Scene]\n{\"latest\":1}"),
        PromptMessage::new("system", "[FINAL OUTPUT LOCK] Stop cleanly."),
    ];
    let normalized = normalize_post_chat_bot_injections(&msgs, &[], "u1", "Real input");
    assert!(normalized[0].cache_point.is_none());
    assert_eq!(normalized[1].cache_point, Some(true));
    assert_eq!(normalized[3].role, "system");
    assert!(normalized[3].content.contains("[Scene]"));
    assert_eq!(normalized[4].content, "Real input");
    assert!(normalized[5].content.contains("[FINAL OUTPUT LOCK]"));
}

#[test]
fn two_pass_preserves_situational_appraisal_aide_and_directive() {
    use crate::builder::{build_direct_prompt_messages, LEAVE_PRESET_ID};
    use crate::types::{CharContext, DirectPromptInput, PromptSnapshot};
    use risumote_core::risup::decode_risup_preset;
    use std::path::PathBuf;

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
            desc: "Archivist under pressure.".into(),
            persona_name: "Minho".into(),
            persona_prompt: "Investigative reporter.".into(),
            ..Default::default()
        }),
        ..Default::default()
    };
    let history = vec![ChatHistoryMessage {
        index: Some(0),
        role: "char".into(),
        raw: Some("The deadline clock ticked down.".into()),
        chat_id: Some("c0".into()),
        ..Default::default()
    }];

    let mut remote = BTreeMap::new();
    remote.insert("toggle_nsfw_mode".to_string(), "3".to_string());
    remote.insert("toggle_sub_intimacy".to_string(), "1".to_string());
    remote.insert("toggle_sub_intimacy_asset".to_string(), "1".to_string());
    remote.insert("toggle_sub_body_repro".to_string(), "1".to_string());

    let built = build_direct_prompt_messages(&DirectPromptInput {
        preset: Some(&preset),
        snap: Some(&snap),
        history_messages: &history,
        user_text: "Show me the ledger.",
        staged_user_chat_id: "u1",
        remote_toggle_values: Some(&remote),
        model_name: "claude-3-7-sonnet",
        ..Default::default()
    });

    let draft_msgs = build_two_pass_draft_messages(&TwoPassDraftInput {
        built_messages: &built,
        history_messages: &history,
        user_text: "Show me the ledger.",
        terminal_tail: "The deadline clock ticked down.",
        char_name: "Seoyeon",
        persona_name: "Minho",
        is_rp_mode: Some(true),
        intimate_asset_mode: true,
        expect_status_data: Some(true),
    });
    let draft_sys = draft_msgs
        .iter()
        .filter(|m| m.role == "system")
        .map(|m| m.content.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        draft_sys.contains("[SUB-AIDE: Situational Appraisal & Outlook Response]"),
        "Pass 1 must preserve Situational Appraisal Sub-AIDE without truncation"
    );
    assert!(draft_sys.contains("SITUATIONAL APPRAISAL & OUTLOOK RESPONSE"));
    assert!(draft_sys.contains("actor/target direction"));
    assert!(draft_sys.contains("off-screen overnight rest"));
    assert!(draft_sys.contains("distant-past phrasing"));
    assert!(draft_sys.contains("INDIVIDUAL MALE AROUSAL & NATURAL EJACULATION"));
    assert!(draft_sys
        .contains("INDIVIDUAL FEMALE AROUSAL, EROGENOUS ZONES, LUBRICATION & NATURAL CLIMAX"));
    assert!(draft_sys.contains("ADVERSARIAL, GRUDGE & POWER-REVERSAL INTIMACY"));
    assert!(draft_sys.contains("MID-ACT VOCALIZATION & SENSATION"));
    assert!(draft_sys.contains("hostile, coercive, or adversarial counterpart"));

    let polished = append_two_pass_polish_directive(
        &built,
        "Seoyeon slid the ledger across the desk.",
        "The deadline clock ticked down.",
        None,
        Some(true),
        true,
        Some(true),
    );
    let last_sys = &polished.last().expect("polish msg").content;
    assert!(last_sys.contains("calibrated situational stakes and outlook-driven reactions"));
    assert!(last_sys.contains("Enforce oral and speech physics strictly"));
    assert!(last_sys.contains("natural on-page ejaculation"));
    assert!(last_sys.contains(
        "erogenous-zone sensitivity, progressive lubrication/wetness, and natural on-page climax"
    ));
    assert!(last_sys.contains("dark triumph of conquest"));
    assert!(
        last_sys.contains("leave intense physical beats voiceless or dialogue unnaturally smooth")
    );
    assert!(last_sys.contains("actor/target direction"));
    assert!(last_sys.contains("`YYYY.MM.DD (Weekday · Day N)`"));
    assert!(last_sys.contains("custom fantasy calendar"));
    assert!(
        last_sys.contains("ALWAYS format the Leave HUD header as `YYYY.MM.DD (Weekday · Day N)`")
    );
    assert!(last_sys.contains("prior HUDs or character-card status blocks"));
    assert!(last_sys.contains("`• 억결:`"));
    assert!(last_sys.contains("distant-past phrasing"));
}

#[test]
fn audits_mouth_occupied_fluent_speech_for_irrumatio_and_kiss() {
    let base_opts = DeterministicAuditOptions {
        prev_assistant_text: "",
        user_text: "계속 진행해.",
        persona_name: "민수",
        is_rp_mode: true,
        is_novel_mode: false,
        intimate_asset_mode: false,
        registered_assets: None,
    };

    // 1) Irrumatio with fluent Korean speech -> flagged
    let bad_irrumatio =
        r#"목구멍 깊숙이 밀어 넣자 그녀가 "잠깐만, 숨 막혀서 죽을 것 같아!"라고 외쳤다."#;
    let res1 = audit_draft_with_deterministic_guards(bad_irrumatio, &base_opts);
    assert!(
        res1.issues
            .iter()
            .any(|i| i.code == "mouth_occupied_fluent_speech"),
        "expected mouth_occupied_fluent_speech for irrumatio, got {:?}",
        res1.issues
    );

    // 2) Lip-locked kiss with fluent Korean & English speech -> flagged
    let bad_kiss_ko =
        r#"입술을 깊게 겹친 채로 "나도 사실 오래전부터 기다렸어."라고 또렷이 말했다."#;
    let res2 = audit_draft_with_deterministic_guards(bad_kiss_ko, &base_opts);
    assert!(
        res2.issues
            .iter()
            .any(|i| i.code == "mouth_occupied_fluent_speech"),
        "expected mouth_occupied_fluent_speech for KO kiss, got {:?}",
        res2.issues
    );

    let bad_kiss_en =
        r#"With their lips still locked, she whispered, "I have been waiting for this all night.""#;
    let res3 = audit_draft_with_deterministic_guards(bad_kiss_en, &base_opts);
    assert!(
        res3.issues
            .iter()
            .any(|i| i.code == "mouth_occupied_fluent_speech"),
        "expected mouth_occupied_fluent_speech for EN kiss, got {:?}",
        res3.issues
    );

    // 3) Properly muffled/choked irrumatio vocalization -> clean
    let ok_irrumatio =
        r#"목구멍 깊숙이 밀어 넣자 "으극…! 으으읍…! 쿨럭…!" 하고 막힌 신음만 흘렸다."#;
    let res4 = audit_draft_with_deterministic_guards(ok_irrumatio, &base_opts);
    assert!(
        !res4
            .issues
            .iter()
            .any(|i| i.code == "mouth_occupied_fluent_speech"),
        "unexpected flag on muffled irrumatio: {:?}",
        res4.issues
    );

    // 4) Explicit separation / withdrawal before clear speech -> clean
    let ok_released = "입술을 깊게 겹친 채 숨을 섞다가 입술을 떼고 \"잠깐만, 숨 좀 돌리자.\"라고 말했다.\n\n목구멍 깊숙이 밀어 넣었다가 입에서 빼내자 기침하며 \"잠깐만, 숨 막혀.\"라고 말했다.";
    let res5 = audit_draft_with_deterministic_guards(ok_released, &base_opts);
    assert!(
        !res5
            .issues
            .iter()
            .any(|i| i.code == "mouth_occupied_fluent_speech"),
        "unexpected flag after release beat: {:?}",
        res5.issues
    );

    // 5) Two-Pass Pass 1 includes ORAL & SPEECH CAUSALITY
    let draft_msgs = build_two_pass_draft_messages(&TwoPassDraftInput {
        built_messages: &[],
        history_messages: &[],
        user_text: "계속 진행해.",
        terminal_tail: "",
        char_name: "서연",
        persona_name: "민수",
        is_rp_mode: Some(true),
        intimate_asset_mode: false,
        expect_status_data: Some(false),
    });
    assert!(draft_msgs[0].content.contains("ORAL & SPEECH CAUSALITY"));
}

#[test]
fn audits_mid_thrust_smooth_dialogue_without_false_positives() {
    let prev_sex = "푸딩이 세령의 안에 깊이 삽입한 채 사정했고, 세령은 배에 손을 얹었다.";
    let thrust_user =
        "그녀의 자세가 뒤집혔다. 그는 그녀를 엎드리게 한 다음 다시 한 번 허리를 움직이기 시작했다.";
    let rp_opts = DeterministicAuditOptions {
        prev_assistant_text: prev_sex,
        user_text: thrust_user,
        persona_name: "푸딩",
        is_rp_mode: true,
        is_novel_mode: false,
        intimate_asset_mode: false,
        registered_assets: None,
    };

    // 1) Flags smooth calm mid-thrust lines even if a standalone moan line exists elsewhere
    let bad_rp = concat!(
        "엎드린 채로 허리가 다시 밀려들었다.\n\n",
        "\"으읏… 하읏… 아앙…\"\n\n",
        "세령이 고개를 돌리며 말했다.\n\n",
        "\"아까 제가 물었잖아요.\"\n\n",
        "\"기분이 어떠냐고.\""
    );
    let r_bad = audit_draft_with_deterministic_guards(bad_rp, &rp_opts);
    assert!(
        r_bad
            .issues
            .iter()
            .any(|i| i.code == "mid_thrust_smooth_dialogue"),
        "expected mid_thrust_smooth_dialogue, got {:?}",
        r_bad.issues
    );

    // 2) Flags a single long smooth mid-thrust sentence
    let bad_long = "거친 허리 움직임이 계속되는 동안 세령은 천장을 보며 말했다.\n\n\"벌써 끝내겠다는 소리잖아요. 그럼 빨리 끝내요. 저는 남은 시간 세는 것도 이제 지쳐요.\"";
    let r_long = audit_draft_with_deterministic_guards(bad_long, &rp_opts);
    assert!(
        r_long
            .issues
            .iter()
            .any(|i| i.code == "mid_thrust_smooth_dialogue"),
        "expected mid_thrust_smooth_dialogue on long calm sentence, got {:?}",
        r_long.issues
    );

    // 3) Passes intra-sentence breath/moan/stutter/effort-fractured dialogue
    let ok_fractured = "엎드린 등이 울릴 때마다 숨이 꺾였다.\n\n\"기분이 어떠... 읏.. 냐고... 그..그만해요! 제발!\"";
    let r_ok = audit_draft_with_deterministic_guards(ok_fractured, &rp_opts);
    assert!(
        !r_ok
            .issues
            .iter()
            .any(|i| i.code == "mid_thrust_smooth_dialogue"),
        "unexpected flag on fractured mid-thrust dialogue: {:?}",
        r_ok.issues
    );

    let ok_effort_fractured =
        "엎드린 등이 울릴 때마다 숨이 꺾였다.\n\n\"기분이 어떠… 윽, 냐고…! 으윽, 그만해요!\"";
    let r_effort_ok = audit_draft_with_deterministic_guards(ok_effort_fractured, &rp_opts);
    assert!(
        !r_effort_ok
            .issues
            .iter()
            .any(|i| i.code == "mid_thrust_smooth_dialogue"),
        "unexpected flag on effort/pain-fractured mid-thrust dialogue: {:?}",
        r_effort_ok.issues
    );

    // 4) Passes calm dialogue AFTER explicit thrust stop / withdrawal
    let ok_after_stop = "한참을 밀어붙이던 그가 허리를 멈추고 안에서 빼냈다. 세령은 떨리는 숨을 몰아쉬며 입을 열었다.\n\n\"아까 제가 물었잖아요.\"\n\n\"기분이 어떠냐고.\"";
    let r_stopped = audit_draft_with_deterministic_guards(ok_after_stop, &rp_opts);
    assert!(
        !r_stopped
            .issues
            .iter()
            .any(|i| i.code == "mid_thrust_smooth_dialogue"),
        "unexpected flag after thrust stop/withdrawal: {:?}",
        r_stopped.issues
    );

    // 5) Passes non-sexual dance studio scene mentioning waist movement
    let dance_opts = DeterministicAuditOptions {
        prev_assistant_text: "합정 연습실 거울 앞에서 세령이 스트레칭을 마쳤다.",
        user_text: "그녀는 음악에 맞춰 천천히 허리를 움직이기 시작했다.",
        persona_name: "푸딩",
        is_rp_mode: true,
        is_novel_mode: false,
        intimate_asset_mode: false,
        registered_assets: None,
    };
    let dance_draft = "거울 속 박자를 맞추며 세령이 웃었다.\n\n\"아까 제가 물었잖아요.\"\n\n\"이번 안무 템포가 어떠냐고.\"";
    let r_dance = audit_draft_with_deterministic_guards(dance_draft, &dance_opts);
    assert!(
        !r_dance
            .issues
            .iter()
            .any(|i| i.code == "mid_thrust_smooth_dialogue"),
        "unexpected flag on non-sexual dance scene: {:?}",
        r_dance.issues
    );

    // 6) Novel Mode passes when receiving partner fractures speech and thrusting partner speaks calmly
    let novel_opts = DeterministicAuditOptions {
        is_rp_mode: false,
        is_novel_mode: true,
        ..rp_opts
    };
    let novel_ok = concat!(
        "\"기분이 어떠… 읏, 냐고…! 그, 그만해요…!\"\n\n",
        "푸딩은 허리 움직임을 늦추지 않은 채 대답했다.\n\n",
        "\"아직 대답할 여유가 남아 있나 보네.\"\n\n",
        "\"지금 그걸 말이라고… 하읏, 해요…!\""
    );
    let r_novel = audit_draft_with_deterministic_guards(novel_ok, &novel_opts);
    assert!(
        !r_novel
            .issues
            .iter()
            .any(|i| i.code == "mid_thrust_smooth_dialogue"),
        "unexpected flag in Novel Mode with fractured receiving dialogue: {:?}",
        r_novel.issues
    );
}

#[test]
fn audits_resistance_erotic_moan_mismatch_without_false_positives() {
    let prev_sex = "푸딩이 세령의 안에 깊이 삽입한 뒤 세령이 몸을 빼고 나가 달라고 요구했다.";
    let resist_user = "다시 다가가 그녀의 다리를 벌린다.";
    let rp_opts = DeterministicAuditOptions {
        prev_assistant_text: prev_sex,
        user_text: resist_user,
        persona_name: "푸딩",
        is_rp_mode: true,
        is_novel_mode: false,
        intimate_asset_mode: false,
        registered_assets: None,
    };

    // 1) Flags breathy/erotic moans injected into physical resistance / straining (generic wrist-grab and leg-spread)
    let bad_resist = concat!(
        "그가 다리를 붙들자 세령이 팔에 힘을 주며 손목을 밀어냈다.\n\n",
        "\"놔요, 이거…… 읏, 손 놓으라고요.\"\n\n",
        "\"당장 물러나라고요, 대체…… 하읏, 왜 이래요!\""
    );
    let r_bad = audit_draft_with_deterministic_guards(bad_resist, &rp_opts);
    assert!(
        r_bad
            .issues
            .iter()
            .any(|i| i.code == "resistance_erotic_moan_mismatch"),
        "expected resistance_erotic_moan_mismatch, got {:?}",
        r_bad.issues
    );

    let bad_wrist_pin = "붙잡힌 손목을 빼내려 몸을 비틀었다.\n\n\"이거 놔요…… 읏, 당장 손 떼요!\"";
    let r_wrist = audit_draft_with_deterministic_guards(
        bad_wrist_pin,
        &DeterministicAuditOptions {
            user_text: "그녀의 손목을 붙잡고 억누른다.",
            ..rp_opts
        },
    );
    assert!(
        r_wrist
            .issues
            .iter()
            .any(|i| i.code == "resistance_erotic_moan_mismatch"),
        "expected resistance_erotic_moan_mismatch on wrist pin, got {:?}",
        r_wrist.issues
    );

    // 2) Flags erotic moans in post-disengagement beats
    let bad_post =
        "세령이 몸을 빼 한 걸음 물러났다.\n\n\"이제 끝났으니까…… 하읏, 가까이 오지 마요.\"";
    let r_post = audit_draft_with_deterministic_guards(
        bad_post,
        &DeterministicAuditOptions {
            user_text: "가만히 바라본다.",
            ..rp_opts
        },
    );
    assert!(
        r_post
            .issues
            .iter()
            .any(|i| i.code == "resistance_erotic_moan_mismatch"),
        "expected resistance_erotic_moan_mismatch after disengagement, got {:?}",
        r_post.issues
    );

    // 3) Passes hard strained effort/pain register during physical struggle
    let ok_strain = concat!(
        "그가 다리를 붙들자 세령이 팔에 힘을 주며 손목을 밀어냈다.\n\n",
        "\"놔요, 이거…… 윽, 손 놓으라고요!\"\n\n",
        "\"으으, 당장 비켜요!\""
    );
    let r_ok = audit_draft_with_deterministic_guards(ok_strain, &rp_opts);
    assert!(
        !r_ok
            .issues
            .iter()
            .any(|i| i.code == "resistance_erotic_moan_mismatch"),
        "unexpected flag on effort/strain resistance dialogue: {:?}",
        r_ok.issues
    );

    // 4) Passes involuntary erotic moans when active penetration/stimulation IS occurring
    let stim_opts = DeterministicAuditOptions {
        user_text: "그녀를 바닥에 누르고 허리를 깊숙이 밀어넣어 거칠게 움직이기 시작했다.",
        ..rp_opts
    };
    let ok_stim = "거친 허리 움직임이 몰아치자 숨이 뒤집혔다.\n\n\"그만… 하읏, 하지 마요…!\"";
    let r_stim = audit_draft_with_deterministic_guards(ok_stim, &stim_opts);
    assert!(
        !r_stim
            .issues
            .iter()
            .any(|i| i.code == "resistance_erotic_moan_mismatch"),
        "unexpected flag during active penetration/stimulation: {:?}",
        r_stim.issues
    );
}

#[test]
fn audits_group_sex_intimate_asset_mismatch_and_valid_group_tags() {
    let group_assets = vec![
        "alice_doggy.png".to_string(),
        "alice_mfm.png".to_string(),
        "alice_ffm_2.png".to_string(),
        "groupsex_1.png".to_string(),
        "alice_shy.png".to_string(),
    ];
    let single_only_assets = vec![
        "alice_doggy.png".to_string(),
        "alice_blowjob.png".to_string(),
    ];

    // 1) Group sex prose + 1-on-1 asset when group assets exist -> group mismatch only
    let draft_mismatch =
        "두 남자가 앞뒤로 찔러 넣는 쓰리썸 속에서 양구멍이 동시에 채워졌다.\n<img cmd=\"alice_doggy.png\">";
    let res1 = audit_draft_with_deterministic_guards(
        draft_mismatch,
        &DeterministicAuditOptions {
            prev_assistant_text: "",
            user_text: "계속.",
            persona_name: "민수",
            is_rp_mode: true,
            is_novel_mode: false,
            intimate_asset_mode: true,
            registered_assets: Some(&group_assets),
        },
    );
    let codes1: Vec<&str> = res1.issues.iter().map(|i| i.code.as_str()).collect();
    assert!(
        codes1.contains(&"intimate_asset_group_mismatch"),
        "codes1={codes1:?}"
    );
    assert!(
        !codes1.contains(&"intimate_asset_sfw_fallback"),
        "codes1={codes1:?}"
    );
    let msg1 = &res1
        .issues
        .iter()
        .find(|i| i.code == "intimate_asset_group_mismatch")
        .unwrap()
        .message;
    assert!(msg1.contains("alice_mfm.png") && msg1.contains("groupsex_1.png"));

    // 2) Valid registered group asset -> clean
    for tag in ["alice_mfm.png", "alice_ffm_2.png", "groupsex_1.png"] {
        let ok_draft = format!("세 명이 함께 얽힌 쓰리썸 정사가 이어졌다.\n<img cmd=\"{tag}\">");
        let res_ok = audit_draft_with_deterministic_guards(
            &ok_draft,
            &DeterministicAuditOptions {
                prev_assistant_text: "",
                user_text: "계속.",
                persona_name: "민수",
                is_rp_mode: true,
                is_novel_mode: false,
                intimate_asset_mode: true,
                registered_assets: Some(&group_assets),
            },
        );
        assert!(
            res_ok.issues.is_empty(),
            "expected clean result for {tag}, got {:?}",
            res_ok.issues
        );
    }

    // 3) Group sex prose + card with NO group assets -> clean (no hallucination pressure)
    let res_no_group_reg = audit_draft_with_deterministic_guards(
        draft_mismatch,
        &DeterministicAuditOptions {
            prev_assistant_text: "",
            user_text: "계속.",
            persona_name: "민수",
            is_rp_mode: true,
            is_novel_mode: false,
            intimate_asset_mode: true,
            registered_assets: Some(&single_only_assets),
        },
    );
    assert!(
        !res_no_group_reg
            .issues
            .iter()
            .any(|i| i.code == "intimate_asset_group_mismatch"),
        "must not flag mismatch when card registers no group assets: {:?}",
        res_no_group_reg.issues
    );

    // 4) Group sex prose + SFW fallback when group assets exist -> flags BOTH sfw_fallback and group_mismatch
    let sfw_draft =
        "During the threesome, both partners moved in rhythm.\n<img cmd=\"alice_shy.png\">";
    let res_both = audit_draft_with_deterministic_guards(
        sfw_draft,
        &DeterministicAuditOptions {
            prev_assistant_text: "",
            user_text: "Continue.",
            persona_name: "Minho",
            is_rp_mode: true,
            is_novel_mode: false,
            intimate_asset_mode: true,
            registered_assets: Some(&group_assets),
        },
    );
    let codes_both: Vec<&str> = res_both.issues.iter().map(|i| i.code.as_str()).collect();
    assert!(
        codes_both.contains(&"intimate_asset_sfw_fallback"),
        "codes={codes_both:?}"
    );
    assert!(
        codes_both.contains(&"intimate_asset_group_mismatch"),
        "codes={codes_both:?}"
    );

    // 5) Two-Pass Pass 1 includes group/multi-participant asset guidance
    let draft_msgs = build_two_pass_draft_messages(&TwoPassDraftInput {
        built_messages: &[],
        history_messages: &[],
        user_text: "Continue.",
        terminal_tail: "",
        char_name: "Alice",
        persona_name: "Minho",
        is_rp_mode: Some(true),
        intimate_asset_mode: true,
        expect_status_data: Some(false),
    });
    assert!(draft_msgs[0]
        .content
        .contains("group/threesome/MFM/FFM/gangbang/orgy/double-penetration"));
}

#[test]
fn audits_unprompted_multiday_temporal_drift_and_preserves_dialogue() {
    let normal_user = "\"위에 깔 온열매트 하나 가져와.\"";
    let base_opts = DeterministicAuditOptions {
        prev_assistant_text: "",
        user_text: normal_user,
        persona_name: "푸딩",
        is_rp_mode: true,
        is_novel_mode: false,
        intimate_asset_mode: false,
        registered_assets: None,
    };

    // 1) Unprompted KO and EN multi-day narration leaps -> flagged
    for bad in [
        "나흘 후, 창고 문이 다시 열렸다.",
        "4일이 지났다. 그녀는 여전히 방 안에 있었다.",
        "Four days later, the iron door creaked open.",
    ] {
        let res = audit_draft_with_deterministic_guards(bad, &base_opts);
        assert!(
            res.issues
                .iter()
                .any(|i| i.code == "temporal_continuity_drift"),
            "expected temporal_continuity_drift for `{bad}`, got {:?}",
            res.issues
        );
    }

    // 2) Explicit user-requested time skip -> clean
    let skip_opts = DeterministicAuditOptions {
        prev_assistant_text: "",
        user_text: "나흘 뒤 아침으로 넘어가자.",
        persona_name: "푸딩",
        is_rp_mode: true,
        is_novel_mode: false,
        intimate_asset_mode: false,
        registered_assets: None,
    };
    let res_skip =
        audit_draft_with_deterministic_guards("나흘 후, 창고 문이 다시 열렸다.", &skip_opts);
    assert!(
        !res_skip
            .issues
            .iter()
            .any(|i| i.code == "temporal_continuity_drift"),
        "unexpected flag when user requested timeskip: {:?}",
        res_skip.issues
    );

    // 3) Dialogue mentioning multi-day duration -> clean
    let dialogue_draft =
        r#"그녀가 차분히 말했다. "사흘 뒤에 정산하자고요. 4일이 지나도 마찬가지예요.""#;
    let res_dialogue = audit_draft_with_deterministic_guards(dialogue_draft, &base_opts);
    assert!(
        !res_dialogue
            .issues
            .iter()
            .any(|i| i.code == "temporal_continuity_drift"),
        "unexpected flag on dialogue: {:?}",
        res_dialogue.issues
    );

    // 4) Pass 1 and Pass 2 include temporal continuity directives
    let draft_msgs = build_two_pass_draft_messages(&TwoPassDraftInput {
        built_messages: &[],
        history_messages: &[],
        user_text: normal_user,
        terminal_tail: "",
        char_name: "한봄이",
        persona_name: "푸딩",
        is_rp_mode: Some(true),
        intimate_asset_mode: false,
        expect_status_data: Some(true),
    });
    assert!(draft_msgs[0]
        .content
        .contains("TIME & ELAPSED-CLOCK CONTINUITY"));

    let polished = append_two_pass_polish_directive(
        &[],
        "남자가 온열매트를 들고 들어왔다.",
        "",
        None,
        Some(true),
        true,
        Some(true),
    );
    assert!(polished
        .last()
        .expect("polish")
        .content
        .contains("Verify temporal continuity strictly"));
}

#[test]
fn audits_untagged_dialogue_pingpong_and_expanded_rp_impersonation() {
    let pingpong_3 = "\"뭐?\"\n\n\"같이 가자고.\"\n\n\"같이.\"\n\n봄이가 물병을 집어 들었다.";
    let pingpong_4 = "\"봄이 씨.\"\n\n\"왜.\"\n\n\"그 꿈.\"\n\n\"안 말할 거야.\"";
    let grounded = "봄이가 물병을 내려놓으며 말했다. \"같이 가자고.\"\n\n침대 모서리가 삐걱거렸다. 그녀는 시선을 떨군 채 \"상관없어요.\"라고 덧붙였다.";

    let rp_opts = DeterministicAuditOptions {
        prev_assistant_text: "",
        user_text: "안 돼. 같이 가.",
        persona_name: "푸딩",
        is_rp_mode: true,
        is_novel_mode: false,
        intimate_asset_mode: false,
        registered_assets: None,
    };
    let novel_opts = DeterministicAuditOptions {
        is_rp_mode: false,
        is_novel_mode: true,
        ..rp_opts
    };

    // 1) RP mode with 3 consecutive bare quote lines -> flagged
    let res_rp3 = audit_draft_with_deterministic_guards(pingpong_3, &rp_opts);
    assert!(
        res_rp3
            .issues
            .iter()
            .any(|i| i.code == "untagged_dialogue_pingpong"),
        "expected untagged_dialogue_pingpong in RP mode for 3 bare quotes, got {:?}",
        res_rp3.issues
    );

    // 2) Novel mode with 3 consecutive bare quote lines -> clean; 4 -> flagged
    let res_nov3 = audit_draft_with_deterministic_guards(pingpong_3, &novel_opts);
    assert!(
        !res_nov3
            .issues
            .iter()
            .any(|i| i.code == "untagged_dialogue_pingpong"),
        "unexpected untagged_dialogue_pingpong in Novel mode for 3 bare quotes: {:?}",
        res_nov3.issues
    );
    let res_nov4 = audit_draft_with_deterministic_guards(pingpong_4, &novel_opts);
    assert!(
        res_nov4
            .issues
            .iter()
            .any(|i| i.code == "untagged_dialogue_pingpong"),
        "expected untagged_dialogue_pingpong in Novel mode for 4 bare quotes, got {:?}",
        res_nov4.issues
    );

    // 3) Grounded dialogue with action/attribution -> clean
    let res_grounded = audit_draft_with_deterministic_guards(grounded, &rp_opts);
    assert!(
        !res_grounded
            .issues
            .iter()
            .any(|i| i.code == "untagged_dialogue_pingpong"),
        "unexpected flag on grounded dialogue: {:?}",
        res_grounded.issues
    );

    // 4) Expanded Korean RP impersonation verbs -> flagged in RP mode, clean when authored or in Novel mode
    for bad_rp in ["푸딩이 고개를 저었다.", "푸딩이 자리에서 일어났다."] {
        let r_bad = audit_draft_with_deterministic_guards(bad_rp, &rp_opts);
        assert!(
            r_bad.issues.iter().any(|i| i.code == "rp_impersonation"),
            "expected rp_impersonation for `{bad_rp}`, got {:?}",
            r_bad.issues
        );
        let r_nov = audit_draft_with_deterministic_guards(bad_rp, &novel_opts);
        assert!(
            !r_nov.issues.iter().any(|i| i.code == "rp_impersonation"),
            "unexpected rp_impersonation in Novel mode: {:?}",
            r_nov.issues
        );
        let authored_opts = DeterministicAuditOptions {
            user_text: bad_rp,
            ..rp_opts
        };
        let r_auth = audit_draft_with_deterministic_guards(bad_rp, &authored_opts);
        assert!(
            !r_auth.issues.iter().any(|i| i.code == "rp_impersonation"),
            "unexpected rp_impersonation when user authored `{bad_rp}`: {:?}",
            r_auth.issues
        );
    }

    // 5) Pass 1 and Pass 2 directives include RP agency carryover & anti-ping-pong rules
    let draft_msgs = build_two_pass_draft_messages(&TwoPassDraftInput {
        built_messages: &[],
        history_messages: &[],
        user_text: "괜찮아?",
        terminal_tail: "",
        char_name: "한봄이",
        persona_name: "푸딩",
        is_rp_mode: Some(true),
        intimate_asset_mode: false,
        expect_status_data: Some(true),
    });
    assert!(draft_msgs[0]
        .content
        .contains("Treat [USER PERSONA] strictly as read-only background reference"));
    assert!(draft_msgs[0]
        .content
        .contains("SPEAKER CLARITY & ANTI-PING-PONG BANTER"));
    assert!(draft_msgs[0]
        .content
        .contains("Render pivotal screams, shouts, protests, and urgent calls by an unobstructed speaker directly inside quotation marks"));
    assert!(draft_msgs[0]
        .content
        .contains("DIALOGUE REFERENT, TARGET & PREMISE LOGIC"));
    assert!(draft_msgs[0]
        .content
        .contains("explicitly anchor WHOSE body part acts on WHOM"));
    assert!(draft_msgs[0]
        .content
        .contains("override neutral or calm baseline mood metadata"));
    assert!(!draft_msgs[0].content.contains("푸딩의 손"));
    assert!(!draft_msgs[0].content.contains("씨발"));
    assert!(!draft_msgs[0].content.contains("10:49"));

    let polished = append_two_pass_polish_directive(
        &[],
        "봄이가 눈을 떴다.",
        "",
        None,
        Some(true),
        true,
        Some(true),
    );
    let polish_sys = &polished.last().expect("polish").content;
    assert!(polish_sys.contains("rapid-fire ping-pong dialogue chains"));
    assert!(polish_sys.contains(
        "summarized a pivotal scream, protest, outcry, or call for help only in indirect narration"
    ));
    assert!(polish_sys.contains("adjacent physical-verb recycling"));
    assert!(polish_sys.contains("literal-negation metaphors"));
    assert!(!polish_sys.contains("씨발"));
    assert!(!polish_sys.contains("10:49"));
    assert!(polish_sys.contains("strip eerily calm, overly articulate lecturing"));
    assert!(polish_sys
        .contains("explicitly anchor whose body part acts on whom in close physical contact"));
    assert!(polish_sys.contains("premise-to-conclusion logic"));
    assert!(polish_sys.contains("never drop a subject or splice idioms"));
    assert!(polish_sys.contains("Strip every unauthored {{user}} word"));

    // 6) Novel mode Pass 1 & Pass 2 directives suppress RP agency locks and preserve active protagonist
    let novel_draft_msgs = build_two_pass_draft_messages(&TwoPassDraftInput {
        built_messages: &[],
        history_messages: &[],
        user_text: "괜찮아?",
        terminal_tail: "",
        char_name: "한봄이",
        persona_name: "푸딩",
        is_rp_mode: Some(false),
        intimate_asset_mode: false,
        expect_status_data: Some(true),
    });
    assert!(novel_draft_msgs[0]
        .content
        .contains("NOVEL MODE (ACTIVE FULL-CAST FICTION)"));
    assert!(!novel_draft_msgs[0]
        .content
        .contains("In RP mode, never fabricate"));

    let novel_polished = append_two_pass_polish_directive(
        &[],
        "푸딩이 문을 열고 들어섰다.",
        "",
        None,
        Some(true),
        true,
        Some(false),
    );
    let novel_polish_sys = &novel_polished.last().expect("polish").content;
    assert!(novel_polish_sys.contains("In Novel Mode, preserve and polish"));
    assert!(!novel_polish_sys.contains("strip every unauthored {{user}} word"));
    assert!(!novel_polish_sys.contains("Strip every unauthored {{user}} word"));

    // 7) Reroll mode (user_text empty, history ends with user) places [TERMINAL SCENE TAIL] BEFORE trailing user
    let reroll_hist = vec![
        ChatHistoryMessage {
            role: "char".into(),
            raw: Some("이전 마트 대화".into()),
            ..Default::default()
        },
        ChatHistoryMessage {
            role: "user".into(),
            raw: Some("\"저는 세령 씨가 골라주는 과자요.\"".into()),
            ..Default::default()
        },
    ];
    let reroll_draft = build_two_pass_draft_messages(&TwoPassDraftInput {
        built_messages: &[],
        history_messages: &reroll_hist,
        user_text: "",
        terminal_tail: "이전 마트 대화",
        char_name: "세령, 휴학 중",
        persona_name: "푸딩",
        is_rp_mode: Some(false),
        intimate_asset_mode: false,
        expect_status_data: Some(true),
    });
    let tail_pos = reroll_draft
        .iter()
        .position(|m| m.role == "system" && m.content.contains("[TERMINAL SCENE TAIL"))
        .expect("terminal tail present");
    let user_pos = reroll_draft
        .iter()
        .rposition(|m| m.role == "user" && m.content.contains("골라주는 과자요"))
        .expect("trailing user present");
    assert!(
        tail_pos < user_pos && user_pos == reroll_draft.len() - 1,
        "reroll draft must put terminal tail before trailing user message"
    );
}

#[test]
fn reconcile_leave_hayaku_footer_omits_statusdata_when_lib_backend_disables_leave_hud() {
    use crate::builder::{build_direct_prompt_messages, LEAVE_PRESET_ID};
    use crate::types::{CharContext, DirectPromptInput, PromptSnapshot};
    use risumote_core::risup::decode_risup_preset;
    use std::path::PathBuf;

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
            desc: "Archivist.".into(),
            persona_name: "Minho".into(),
            persona_prompt: "Reporter.".into(),
            ..Default::default()
        }),
        ..Default::default()
    };
    let mut remote = BTreeMap::new();
    remote.insert("toggle_memory_backend".to_string(), "4".to_string());
    let mut built = build_direct_prompt_messages(&DirectPromptInput {
        preset: Some(&preset),
        snap: Some(&snap),
        user_text: "Open the file.",
        staged_user_chat_id: "u1",
        remote_toggle_values: Some(&remote),
        model_name: "claude-3-7-sonnet",
        ..Default::default()
    });
    assert!(
        !has_active_status_data_contract(&built),
        "LIB Legacy backend (4) must disable Leave <statusdata> contract"
    );
    built.push(PromptMessage {
        role: "system".to_string(),
        content: "[HAYAKU_STATE_PACKET]\nPlace the packet IMMEDIATELY BEFORE </statusdata>. FINAL CONTENT MUST END WITH: </statusdata>".to_string(),
        ..Default::default()
    });
    let reconciled = reconcile_leave_hayaku_footer_contract(&built);
    let hayaku_msg = &reconciled.last().expect("hayaku msg").content;
    assert!(hayaku_msg.contains("after all prose and any character-card status line"));
    assert!(!hayaku_msg.contains("</statusdata>"));
}

#[test]
fn preset_defines_toggle_handles_multibyte_korean_without_panicking() {
    let preset = PresetData {
        toggle_syntax: "한국어=1\n".to_string(),
        ..Default::default()
    };
    assert!(preset_defines_toggle(&preset, "  한국어  "));
    assert!(!preset_defines_toggle(&preset, "일본어"));
}

#[test]
fn isolates_araya_scene_entities_for_new_npc_while_primary_char_is_off_scene() {
    let archive_raw = "<ARAYA_MEMORY role=\"archive\">\n[MEMORY RULES]\n- Archive rules.\n[STORY ARCS]\n[EP7 · T81~T96]\n봄이가 24시간 카페 화장실에서 푸딩과 함께 있었다.\n</ARAYA_MEMORY>";
    let live_raw = "<ARAYA_MEMORY role=\"live\">\n[AXIS SUMMARY]\n[E]\n- [T52 · 4일차 13:15 · 47턴 전] 문가의 어린 남자 | 마지막까지 방 안쪽을 보다가 불려 나감\n- [T52 · 4일차 13:15 · 47턴 전] 가방을 든 남자 | 나이 든 남자를 뒤따라 방을 나감\n- [T93 · 04-16 10:31 · 같은 날 1시간 전] 푸딩.관계 | 봄이에게 사과함 ↳ 이후 갱신(T98): 푸딩.Relationship | 봄이와 13시 이후 재회 약속을 맺음\n[W]\n- [T52 · 4일차 13:15 · 47턴 전] 방문은 닫혔으나 잠기는 소리는 없었음\n- [T84 · 04-16 09:36 · 같은 날 2시간 전] 24시간 카페 1층 화장실 | 안쪽에서 잠근 문 밖에서 손잡이가 한 번 돌아갔다 멈춤\n[N]\n- [T52 · 4일차 13:15 · 47턴 전] 승현이 다른 손으로 봄이의 보지를 애무함\n- [T52 · 4일차 13:15 · 47턴 전] 승현이 다른 사람들을 물리고 혼자만 하겠다고 했고 남자들이 이를 받아줌 (→ T61 완료)\n[P]\n- [T90 · 04-16 10:00] 답을 기다리는 중\n\n[PAST EPISODES]\n[T54 · 4일차 13:35 · 45턴 전 · 완료됨(T61)]\nU: 승현은 입에서 자지를 빼내고 그녀의 보지에 삽입하며 동시에 키스했다.\nA: 봄이가 무릎을 꿇은 채 고개를 돌렸다.\n\n[OPEN HOOKS]\n- [T65 · 04-16 07:15 · 같은 날 4시간 전] 봄이 납치 | 112 신고 및 봄이 구출 필요\n- [T67 · 04-16 07:30 · 같은 날 4시간 전] 검은 승용차 | 봄이가 4월 16일 오후 골목 입구에 나타날 검은 승용차를 피하거나 대응해야 함\n\n[ACTIVE CAST]\n- 남자손님 (남자 손님): 위치: 화장실 안 [T99]\n- 서연: 얼굴: 남자 손님을 보자 목덜미부터 얼굴이 붉어짐 [T99]\n- 푸딩: Relationship: 봄이와 13시 이후 재회 약속을 맺음 [T98]\n\n[ACTIVE SCENE]\nNOW: T99 · 04-16 11:41 | LOC: 카페 복도 안쪽 화장실(안에서 잠금) | CAST: 남자 손님(그), 서연 | DAY: 금 (작중 요일 고정)\nLATEST: 남자 손님이 점원 서연을 화장실로 데려가 문을 잠그고 입을 맞췄다.\n</ARAYA_MEMORY>";

    let msgs = vec![
        PromptMessage::new("system", "[USER PERSONA — 푸딩]\n- Name: 푸딩"),
        PromptMessage::new(
            "system",
            "[CHARACTER LORE — 한봄이]\n- Name: Han Bomi (한봄이)\n- Speech: 씨발, 반말",
        ),
        PromptMessage::new("user", "카페로 다시 돌아갔다."),
        PromptMessage::new(
            "assistant",
            "서연의 손이 손잡이 위에서 멈췄다.\n\n<statusdata>\n📖 Leave HUD · 2025.04.16\n• 현장: 푸딩 | 서연\n• 장면 밖: 한봄이 — 이동 중\n</statusdata>",
        ),
        PromptMessage::new("system", archive_raw),
        PromptMessage::new("system", live_raw),
        PromptMessage::new(
            "user",
            "“다른 알바가 할 거에요.” 그렇게 말하며 한 손으로 서연의 허리를 감싸며 서연에게 키스했다.",
        ),
    ];

    let pruned = prune_stale_araya_pending_hooks(&msgs);
    let isolated = isolate_araya_scene_entities(&pruned);

    // 1) Archive block must stay byte-identical for automatic prefix caching
    assert_eq!(isolated[4].content, archive_raw);

    // 2) Live block drops off-scene 봄이 sex recall & completed dream items, keeps standing promise & bathroom world fact
    let live_out = &isolated[5].content;
    assert!(live_out.starts_with("<ARAYA_MEMORY role=\"live\">"));
    assert!(
        !live_out.contains("답을 기다리는 중"),
        "stale [P] hook pruned"
    );
    assert!(!live_out.contains("승현이 다른 손으로 봄이의 보지를 애무함"));
    assert!(!live_out.contains("문가의 어린 남자"));
    assert!(!live_out.contains("[PAST EPISODES]"));
    assert!(live_out.contains("봄이와 13시 이후 재회 약속을 맺음"));
    assert!(live_out.contains("24시간 카페 1층 화장실"));
    assert!(live_out
        .contains("[OPEN HOOKS — 오프씬 인물(한봄이) 관련 장기 훅 · 현재 현장(서연)과 무관]"));
    assert!(live_out.contains("[SCENE CAST & ENTITY ISOLATION]"));
    assert!(live_out.contains("푸딩(ARAYA 표기 `남자 손님(그)`"));
    assert!(live_out.contains("부재(오프씬): 한봄이"));
    assert!(live_out.contains("서연은(는) 한봄이와(과) 전혀 다른 독립 인물임"));

    // 3) Co-present scene (both 봄이 and 서연 in CAST) keeps 봄이 episodes and emits multi-character separation
    let co_live = live_raw.replace("CAST: 남자 손님(그), 서연", "CAST: 푸딩, 봄이, 서연");
    let mut co_msgs = msgs.clone();
    co_msgs[5].content = co_live;
    let co_isolated = isolate_araya_scene_entities(&co_msgs);
    assert!(co_isolated[5].content.contains("[PAST EPISODES]"));
    assert!(co_isolated[5]
        .content
        .contains("다중 인물 분리: 서연은(는) 한봄이와(과) 별개인 독립 인물임"));

    // 4) Normal 1-on-1 scene (only 푸딩 and 봄이) leaves live memory untouched
    let solo_live = live_raw.replace("CAST: 남자 손님(그), 서연", "CAST: 푸딩, 봄이");
    let mut solo_msgs = msgs.clone();
    solo_msgs[5].content = solo_live.clone();
    let solo_isolated = isolate_araya_scene_entities(&solo_msgs);
    assert_eq!(solo_isolated[5].content, solo_live);

    // 5) Native ARAYA v0.4+ [CHARACTER ISOLATION] block skips redundant RisuMote isolation append
    let native_live = "<ARAYA_MEMORY role=\"live\">\n[ACTIVE SCENE]\nNOW: T100 | LOC: 24시 카페 화장실 | CAST: 푸딩(현장 호칭: 남자 손님), 서연\n\n[CHARACTER ISOLATION]\n- 오프씬 격리: 메인 캐릭터(한봄이)는 현재 현장에 부재함.\n</ARAYA_MEMORY>";
    let mut native_msgs = msgs.clone();
    native_msgs[5].content = native_live.to_string();
    let native_isolated = isolate_araya_scene_entities(&native_msgs);
    assert_eq!(native_isolated[5].content, native_live);
    assert!(!native_isolated[5]
        .content
        .contains("[SCENE CAST & ENTITY ISOLATION]"));

    // 6) Legacy ARAYA block (without [CHARACTER ISOLATION]) recognizes subtitle card name ("세령, 휴학 중") via base/declared aliases
    let legacy_subtitle_araya = "<ARAYA_MEMORY role=\"live\">\n[ACTIVE CAST]\n- 세령: 검은 코트 [T11]\n- 푸딩: 마트로 걸어가는 중 [T11]\n\n[ACTIVE SCENE]\nNOW: T11 | LOC: 공덕동 큰길 | CAST: 세령, 푸딩 | DAY: 토\n</ARAYA_MEMORY>";
    let subtitle_msgs = vec![
        PromptMessage::new("system", "[USER PERSONA — 푸딩]\n- Name: 푸딩"),
        PromptMessage::new(
            "system",
            "[CHARACTER LORE — 세령, 휴학 중]\n[Character Description]\n이름 Name: 유세령 (Seryeong Yoo)\n나이 Age: 20세",
        ),
        PromptMessage::new("system", legacy_subtitle_araya),
        PromptMessage::new("user", "\"저는 세령 씨가 골라주는 과자요.\""),
    ];
    let subtitle_isolated = isolate_araya_scene_entities(&subtitle_msgs);
    assert_eq!(subtitle_isolated[2].content, legacy_subtitle_araya);
    assert!(!subtitle_isolated[2]
        .content
        .contains("[SCENE CAST & ENTITY ISOLATION]"));
}

#[test]
fn repairs_false_native_araya_isolation_for_subtitle_card_names() {
    // Ledger fixtures (`.risumote-plugin-ledger.json`, plugin `araya`, history ids 592 / 585):
    // ARAYA <= v0.4.0 compared the full card title "세령, 휴학 중" against `CAST: 세령, ...`
    // and told the model to strip {{char}}'s own voice from the on-scene 세령.
    const FALSE_ISO: &str = "\n\n[CHARACTER ISOLATION]\n- 오프씬 격리: 메인 캐릭터(세령, 휴학 중)는 현재 현장에 부재함. 현장 인물(세령)은 세령, 휴학 중와 완전히 별개인 독립 인격체임.\n- 페르소나·어조 잠금: 세령, 휴학 중의 말투(반말·욕설)·신체 버릇·기억·전용 에셋을 세령에게 절대 전이하지 말고(존댓말 인물은 존댓말 유지), 세령, 휴학 중 전용 상태창에는 세령의 현장 상태·시간을 섞지 말 것.";
    let ledger_592 = "<ARAYA_MEMORY role=\"live\">\n[ACTIVE CAST]\n- 세령: 외모: 검은 코트(무릎 아래 길이), 밝은 색 니트, 풀어 빗질한 머리, 옅은 아이라인 화장, 은은한 [T11] · 착용: 목도리와 낮은 굽 구두를 착용했고 장갑은 없음 [T11]\n- 푸딩: 행동: 세령과 함께 공덕동 큰길을 마트로 걸어가는 중 [T11] · 푸딩.외출 = 마트에 가려고 외출복 차림으로 문을 나옴 [T10]\n\n[ACTIVE SCENE]\nNOW: T11 · 2026-11-07 20:57 | LOC: 공덕동 큰길 | CAST: 세령, 푸딩 | DAY: 토\nLATEST: 푸딩 -> 세령: 약 10분 기다림. 세령 -> 푸딩: 옷과 화장을 새로 하고 나와 함께 마트로 걸어감.\n\n[CHARACTER ISOLATION]\n- 오프씬 격리: 메인 캐릭터(세령, 휴학 중)는 현재 현장에 부재함. 현장 인물(세령)은 세령, 휴학 중와 완전히 별개인 독립 인격체임.\n- 페르소나·어조 잠금: 세령, 휴학 중의 말투(반말·욕설)·신체 버릇·기억·전용 에셋을 세령에게 절대 전이하지 말고(존댓말 인물은 존댓말 유지), 세령, 휴학 중 전용 상태창에는 세령의 현장 상태·시간을 섞지 말 것.\n</ARAYA_MEMORY>";
    let ledger_585 = "<ARAYA_MEMORY role=\"live\">\n[ACTIVE CAST]\n- 세령: state: 푸딩을 배웅한 뒤 설거지하고 탁자를 정리함 [T8] · relationship: 푸딩과 다음에 드라마 4화를 함께 보기로 함 [T8]\n- 푸딩: location: 세령의 집에서 나와 옆집(자기 집)으로 귀가함 [T8] · 취미: 푸딩 만들기 [T7]\n\n[ACTIVE SCENE]\nNOW: T8 · 2026-11-07 20:32 | LOC: 세령의 집 | CAST: 세령 | DAY: 토\nLATEST: 푸딩이 세령의 집에서 과자를 먹으며 대화하고 드라마 3화를 함께 본 뒤, 세령과 다음에 4화를 같이 보기로 하고 옆집으로 돌아갔다. 세령은 푸딩을 배웅하고 문을 닫은 뒤 설거지와 정리를 하며 유혜연과 통화했다.\n\n[CHARACTER ISOLATION]\n- 오프씬 격리: 메인 캐릭터(세령, 휴학 중)는 현재 현장에 부재함. 현장 인물(세령)은 세령, 휴학 중와 완전히 별개인 독립 인격체임.\n- 페르소나·어조 잠금: 세령, 휴학 중의 말투(반말·욕설)·신체 버릇·기억·전용 에셋을 세령에게 절대 전이하지 말고(존댓말 인물은 존댓말 유지), 세령, 휴학 중 전용 상태창에는 세령의 현장 상태·시간을 섞지 말 것.\n</ARAYA_MEMORY>";
    let seryeong_msgs = |araya: &str, user: &str| -> Vec<PromptMessage> {
        vec![
            PromptMessage::new("system", "[USER PERSONA — 푸딩]\n- Name: 푸딩"),
            PromptMessage::new(
                "system",
                "[CHARACTER LORE — 세령, 휴학 중]\n[Character Description]\n이름 Name: 유세령 (Seryeong Yoo)\n나이 Age: 20세",
            ),
            PromptMessage::new("system", araya),
            PromptMessage::new("user", user),
        ]
    };

    // 1) 1-on-1 scene (CAST: 세령, 푸딩): false off-scene lock dropped, rest byte-identical
    let out = isolate_araya_scene_entities(&seryeong_msgs(
        ledger_592,
        "\"저는 세령 씨가 골라주는 과자요.\"",
    ));
    assert_eq!(out[2].content, ledger_592.replace(FALSE_ISO, ""));
    assert!(!out[2].content.contains("[CHARACTER ISOLATION]"));
    assert!(!out[2].content.contains("[SCENE CAST & ENTITY ISOLATION]"));
    assert!(!out[2].content.contains("부재함"));

    // 2) {{char}} alone on scene after the persona left (CAST: 세령): also a false lock
    let out = isolate_araya_scene_entities(&seryeong_msgs(ledger_585, "집으로 돌아간다."));
    assert_eq!(out[2].content, ledger_585.replace(FALSE_ISO, ""));

    // 3) {{char}} + genuinely unlisted NPC + persona role label: rewritten, not dropped
    let mixed_head = "<ARAYA_MEMORY role=\"live\">\n[ACTIVE CAST]\n- 세령: 행동: 계산대 앞에서 지훈에게 인사함 [T15]\n- 지훈: 직업: 편의점 야간 알바 [T15]\n\n[ACTIVE SCENE]\nNOW: T15 · 2026-11-07 21:40 | LOC: 편의점 | CAST: 세령, 푸딩(현장 호칭: 남자 손님), 지훈 | DAY: 토\nLATEST: 세령이 편의점 알바 지훈과 인사를 나눴다.";
    let mixed_live = format!(
        "{mixed_head}\n\n[CHARACTER ISOLATION]\n- 오프씬 격리: 메인 캐릭터(세령, 휴학 중)는 현재 현장에 부재함. 현장 인물(세령, 지훈)은 세령, 휴학 중와 완전히 별개인 독립 인격체임. 현장의 '남자 손님'은(는) 푸딩 동일 인물임.\n- 페르소나·어조 잠금: 세령, 휴학 중의 말투(반말·욕설)·신체 버릇·기억·전용 에셋을 세령, 지훈에게 절대 전이하지 말고(존댓말 인물은 존댓말 유지), 세령, 휴학 중 전용 상태창에는 세령, 지훈의 현장 상태·시간을 섞지 말 것.\n</ARAYA_MEMORY>"
    );
    let out =
        isolate_araya_scene_entities(&seryeong_msgs(&mixed_live, "지훈에게 계산을 부탁한다."));
    assert_eq!(
        out[2].content,
        format!(
            "{mixed_head}\n\n[CHARACTER ISOLATION]\n- 다중 인물 분리: 현장의 지훈은(는) 세령 카드 설정 밖의 독립 인물임. 세령의 말투·욕설·신체 반응·기억·전용 에셋을 지훈에게 섞지 말고 각자의 호칭과 어조(존댓말/반말)를 엄격히 분리할 것.\n- 호칭 연속성: 현장의 '남자 손님'은(는) 푸딩 동일 인물임.\n</ARAYA_MEMORY>"
        )
    );

    // 4) Genuine isolation ({{char}} really absent: CAST: 푸딩, 혜연) stays byte-identical
    let genuine_live = "<ARAYA_MEMORY role=\"live\">\n[ACTIVE SCENE]\nNOW: T16 | LOC: 카페 | CAST: 푸딩, 혜연 | DAY: 일\n\n[CHARACTER ISOLATION]\n- 오프씬 격리: 메인 캐릭터(세령, 휴학 중)는 현재 현장에 부재함. 현장 인물(혜연)은 세령, 휴학 중와 완전히 별개인 독립 인격체임.\n- 페르소나·어조 잠금: 세령, 휴학 중의 말투(반말·욕설)·신체 버릇·기억·전용 에셋을 혜연에게 절대 전이하지 말고(존댓말 인물은 존댓말 유지), 세령, 휴학 중 전용 상태창에는 혜연의 현장 상태·시간을 섞지 말 것.\n</ARAYA_MEMORY>";
    let out = isolate_araya_scene_entities(&seryeong_msgs(genuine_live, "혜연에게 인사한다."));
    assert_eq!(out[2].content, genuine_live);

    // 5) Bilingual parenthetical card title ("Han Bomi (한봄이)") resolves to the CAST name
    let bomi_live = "<ARAYA_MEMORY role=\"live\">\n[ACTIVE SCENE]\nNOW: T5 | LOC: 골목 | CAST: 한봄이, 푸딩 | DAY: 금\n\n[CHARACTER ISOLATION]\n- 오프씬 격리: 메인 캐릭터(Han Bomi (한봄이))는 현재 현장에 부재함. 현장 인물(한봄이)은 Han Bomi (한봄이)와 완전히 별개인 독립 인격체임.\n- 페르소나·어조 잠금: Han Bomi (한봄이)의 말투(반말·욕설)·신체 버릇·기억·전용 에셋을 한봄이에게 절대 전이하지 말고(존댓말 인물은 존댓말 유지), Han Bomi (한봄이) 전용 상태창에는 한봄이의 현장 상태·시간을 섞지 말 것.\n</ARAYA_MEMORY>";
    let bomi_msgs = vec![
        PromptMessage::new("system", "[USER PERSONA — 푸딩]\n- Name: 푸딩"),
        PromptMessage::new(
            "system",
            "[CHARACTER LORE — Han Bomi (한봄이)]\n- Speech: 반말",
        ),
        PromptMessage::new("system", bomi_live),
        PromptMessage::new("user", "봄이에게 다가간다."),
    ];
    let out = isolate_araya_scene_entities(&bomi_msgs);
    assert_eq!(
        out[2].content,
        "<ARAYA_MEMORY role=\"live\">\n[ACTIVE SCENE]\nNOW: T5 | LOC: 골목 | CAST: 한봄이, 푸딩 | DAY: 금\n</ARAYA_MEMORY>"
    );

    // 6) English native form: false lock dropped, genuine lock untouched
    let mina_msgs = |araya: &str| -> Vec<PromptMessage> {
        vec![
            PromptMessage::new("system", "[USER PERSONA — Alex]\n- Name: Alex"),
            PromptMessage::new(
                "system",
                "[CHARACTER LORE — Mina, Night Shift]\n- Name: Mina",
            ),
            PromptMessage::new("system", araya),
            PromptMessage::new("user", "I order a coffee."),
        ]
    };
    let en_head = "<ARAYA_MEMORY role=\"live\">\n[ACTIVE SCENE]\nNOW: T3 | LOC: Diner | CAST: Mina, Alex | DAY: Sat";
    let en_false = format!(
        "{en_head}\n\n[CHARACTER ISOLATION]\n- Off-scene lock: Mina, Night Shift is NOT in the active scene. Mina is an independent character.\n- Never transfer Mina, Night Shift's speech register, profanity, physical tells, memories, or assets onto Mina, and keep Mina's scene state out of Mina, Night Shift's status block.\n</ARAYA_MEMORY>"
    );
    let out = isolate_araya_scene_entities(&mina_msgs(&en_false));
    assert_eq!(out[2].content, format!("{en_head}\n</ARAYA_MEMORY>"));
    let en_genuine = "<ARAYA_MEMORY role=\"live\">\n[ACTIVE SCENE]\nNOW: T4 | LOC: Diner | CAST: Alex, Jordan | DAY: Sat\n\n[CHARACTER ISOLATION]\n- Off-scene lock: Mina, Night Shift is NOT in the active scene. Jordan is an independent character.\n- Never transfer Mina, Night Shift's speech register, profanity, physical tells, memories, or assets onto Jordan, and keep Jordan's scene state out of Mina, Night Shift's status block.\n</ARAYA_MEMORY>";
    let out = isolate_araya_scene_entities(&mina_msgs(en_genuine));
    assert_eq!(out[2].content, en_genuine);

    // 7) Live router path (OpenAI JSON, post-plugin) applies the same repair
    let raw: Vec<Value> = seryeong_msgs(ledger_592, "\"저는 세령 씨가 골라주는 과자요.\"")
        .into_iter()
        .map(|m| serde_json::json!({ "role": m.role, "content": m.content }))
        .collect();
    let sanitized = sanitize_araya_openai_messages(&raw);
    assert_eq!(
        sanitized[2].get("content").and_then(Value::as_str),
        Some(ledger_592.replace(FALSE_ISO, "").as_str())
    );
}

#[test]
fn reconcile_leave_infers_arbitrary_inline_tags_by_role_not_tag_name() {
    let msgs = vec![
        PromptMessage::new(
            "system",
            "[Character Visuals]\nInside the story, right after a paragraph where Aurora reacts, put <aurora_canvas outfit=\"KEY\" mood=\"KEY\"/> on its own line.\n\n[Character Ledger]\nAt the very end of every reply, after all story text, write <aurora_ledger time=\"HH:MM\"/>.",
        ),
        PromptMessage::new(
            "assistant",
            "“반가워요.”\n\n<statusdata>\n📖 Leave HUD · 2026.11.05\n• 억결: 호기심\n</statusdata>\n\n<aurora_canvas outfit=\"coat\" mood=\"warm\"/>\n<aurora_ledger time=\"22:10\"/>",
        ),
        PromptMessage::new("user", "안녕하세요."),
        PromptMessage::new(
            "system",
            "[LEAVE FINAL EXECUTION CHECK — COMMITMENT LOCK, PIPELINE & SEED]\n- STEP 1 — IN-WORLD PROSE FIRST: Start directly; place `<img=\"...\">` naturally between paragraphs.\n- STEP 2 — LEAVE HUD:\n<statusdata>\n</statusdata>\n- STEP 3 — CHARACTER-CARD STATUS LINE: emit after Step 2.",
        ),
    ];

    let inferred = infer_inline_story_tag_names_from_prompt(&msgs);
    assert!(inferred.contains("aurora_canvas"));
    assert!(!inferred.contains("aurora_ledger"));

    let out = reconcile_leave_hayaku_footer_contract(&msgs);
    let hist_asst = &out[1].content;
    let canvas_pos = hist_asst
        .find("<aurora_canvas")
        .expect("inline tag present");
    let hud_pos = hist_asst.find("<statusdata>").expect("statusdata present");
    let ledger_pos = hist_asst
        .find("<aurora_ledger")
        .expect("footer tag present");
    assert!(
        canvas_pos < hud_pos && hud_pos < ledger_pos,
        "inline directive hoisted above HUD while footer directive stays below HUD: {hist_asst}"
    );
    let final_lock = &out[3].content;
    assert!(final_lock.contains("INLINE VISUAL BEAT PLACEMENT LOCK"));
    assert!(final_lock.contains("copying registered asset names verbatim"));
    assert!(final_lock.contains("`<aurora_canvas ...>`"));
    assert!(!final_lock.contains("aurora_ledger"));
}

#[test]
fn strips_leading_dialogue_shadow_preserving_thinking_and_ooc() {
    let user_msg = "오늘 저녁에 같이 도서관 갈래?";

    // 1) Prefixed + smart-quoted shadow echo
    let shadowed =
        "사용자: “오늘 저녁에 같이 도서관 갈래?”\n\n서연이 책갈피를 만지작거리며 고개를 끄덕였다.";
    let res = strip_leading_dialogue_shadow(shadowed, user_msg);
    assert!(res.removed_lines >= 1 && res.removed_chars > 0);
    assert_eq!(res.text, "서연이 책갈피를 만지작거리며 고개를 끄덕였다.");

    // 2) Preserves leading closed <thinking> block while removing shadow immediately after it
    let with_thinking =
        "<thinking>\n- SHADOW PLAN: 수락\n</thinking>\n\"오늘 저녁에 같이 도서관 갈래?\"\n서연이 작게 미소 지었다.";
    let res_th = strip_leading_dialogue_shadow(with_thinking, user_msg);
    assert!(res_th.removed_lines >= 1);
    assert_eq!(
        res_th.text,
        "<thinking>\n- SHADOW PLAN: 수락\n</thinking>\n서연이 작게 미소 지었다."
    );

    // 3) Non-matching opening and <ooc> replies remain untouched
    let normal = "“도서관이요? 좋아요.”\n서연이 가방을 챙겼다.";
    let res_norm = strip_leading_dialogue_shadow(normal, user_msg);
    assert_eq!(res_norm.removed_lines, 0);
    assert_eq!(res_norm.text, normal);

    let ooc = "<ooc>오늘 저녁에 같이 도서관 갈래?\n네, 기록을 확인했습니다.</ooc>";
    assert_eq!(strip_leading_dialogue_shadow(ooc, user_msg).text, ooc);
}

#[test]
fn normalizes_counter_spacing_without_false_positives_or_tag_mutation() {
    let raw = concat!(
        "<thinking>1 번째 점검</thinking>\n",
        "1 번째 문이 열리고 3 분 뒤에 2 명이 들어왔다. 11 시 정각, 5 회차 모임의 제 3 장에서 (제 1 막) 이야기가 시작됐다.\n",
        "어제 3 장의 서류와 1 분야, 2 개인실, 3 회의실, 1 시선은 건드리지 않는다.\n",
        "<img cmd=\"scene_1 개.png\">\n",
        "<!-- ARAYA_PKT {\"note\":\"1 번째\"} -->"
    );
    let out = normalize_after_request_counter_spacing(raw);
    assert!(out.contains("<thinking>1 번째 점검</thinking>"));
    assert!(out.contains(
        "1번째 문이 열리고 3분 뒤에 2명이 들어왔다. 11시 정각, 5회차 모임의 제3장에서 (제1막) 이야기가 시작됐다."
    ));
    assert!(
        out.contains("어제 3 장의 서류와 1 분야, 2 개인실, 3 회의실, 1 시선은 건드리지 않는다.")
    );
    assert!(out.contains("<img cmd=\"scene_1 개.png\">"));
    assert!(out.contains("<!-- ARAYA_PKT {\"note\":\"1 번째\"} -->"));
}

#[test]
fn strips_visible_reasoning_leaks_and_detects_meta_planning() {
    // 1) Bare header + English planning leak before # Response
    let leaked_anchor = "Chain of Thought:\nThe user wants me to continue the library scene.\nKey requirements:\n- Keep register polite\n# Response\n서연이 조용히 책장을 넘겼다.";
    assert_eq!(
        strip_visible_reasoning_leak(leaked_anchor),
        "서연이 조용히 책장을 넘겼다."
    );

    // 2) Orphan closing </thinking> without opening tag
    let orphan_close =
        "1. SHADOW PLAN: accept invitation\n2. CHARACTER: polite\n</thinking>\n“같이 가요.” 서연이 자리에서 일어섰다.";
    assert_eq!(
        strip_visible_reasoning_leak(orphan_close),
        "“같이 가요.” 서연이 자리에서 일어섰다."
    );

    // 3) Valid closed <thinking> block is preserved and NOT flagged as meta-planning response
    let valid_cot = "<thinking>\nThe user wants me to reply.\nCurrent state: calm\nI need to:\n- smile\n- answer\n</thinking>\n서연이 창밖을 보며 대답했다.";
    assert_eq!(strip_visible_reasoning_leak(valid_cot), valid_cot);
    assert!(!is_narrative_meta_planning_response(valid_cot));

    // 4) Pure leaked meta-planning output is detected and flagged by deterministic draft audit
    let pure_meta = "Current state: library evening.\nI need to:\n- Maintain polite speech\n- Advance one beat\n- Avoid rushing the arc\nLet me plan: since the user input asks a question, I should proceed carefully and keep continuity intact for the next scene beat.";
    assert!(is_narrative_meta_planning_response(pure_meta));
    let audit = audit_draft_with_deterministic_guards(
        pure_meta,
        &DeterministicAuditOptions {
            prev_assistant_text: "",
            user_text: "어떻게 할래?",
            persona_name: "민수",
            is_rp_mode: true,
            is_novel_mode: false,
            intimate_asset_mode: false,
            registered_assets: None,
        },
    );
    assert!(
        audit.issues.iter().any(|i| i.code == "meta_planning_leak"),
        "expected meta_planning_leak in {:?}",
        audit.issues
    );
}

#[test]
fn builds_pattern_guard_above_threshold_after_cache_points_and_keeps_leave_lang_purity() {
    use crate::builder::{build_direct_prompt_messages, LEAVE_PRESET_ID};
    use crate::types::{CharContext, DirectPromptInput, PromptSnapshot};
    use risumote_core::risup::decode_risup_preset;
    use std::path::PathBuf;

    // 1) Clean varied history stays below threshold (score < 4)
    let clean_hist = vec![
        ChatHistoryMessage {
            index: Some(0),
            role: "char".into(),
            raw: Some("창밖으로 빗소리가 잔잔하게 번져 나갔다. 서연은 찻잔을 내려놓았다.".into()),
            ..Default::default()
        },
        ChatHistoryMessage {
            index: Some(1),
            role: "char".into(),
            raw: Some("복도 끝에서 발소리가 들려오자 그녀가 문고리를 잡았다.".into()),
            ..Default::default()
        },
    ];
    let clean_pg = build_pattern_guard_from_history(&clean_hist);
    assert!(clean_pg.score < 4 && clean_pg.prompt.is_empty());

    // 2) Repetitive opening + reused sentence + tight reaction loop triggers Pattern Guard (score >= 6)
    let rep_hist = vec![
        ChatHistoryMessage {
            index: Some(0),
            role: "char".into(),
            raw: Some("서연은 차가운 창가에 기대어 조용히 시선을 내리깔았다. 그녀의 가느다란 손끝이 찻잔 테두리를 따라 흔들렸다.".into()),
            ..Default::default()
        },
        ChatHistoryMessage {
            index: Some(1),
            role: "user".into(),
            raw: Some("무슨 생각해?".into()),
            ..Default::default()
        },
        ChatHistoryMessage {
            index: Some(2),
            role: "char".into(),
            raw: Some("서연은 차가운 창가에 기대어 조용히 시선을 내리깔았다. 그녀의 가느다란 손끝이 찻잔 테두리를 따라 흔들렸다. 낮은 숨이 입술 사이로 새어 나왔다.".into()),
            ..Default::default()
        },
    ];
    let pg = build_pattern_guard_from_history(&rep_hist);
    assert!(pg.score >= 5, "score={}", pg.score);
    assert!(pg.prompt.contains("[Pattern Guard]"));
    assert!(pg
        .flagged_cliches
        .contains(&"same opening cadence".to_string()));
    assert!(pg
        .flagged_cliches
        .contains(&"reused sentence pattern".to_string()));
    assert!(pg
        .flagged_cliches
        .contains(&"tight reaction loop".to_string()));
    assert!(!pg.banned_phrases.is_empty());

    // 3) Leave preset places [Pattern Guard] strictly AFTER all _cachePoint blocks and keeps 0 Hangul in EN/JP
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
            persona_prompt: "Visitor.".into(),
            ..Default::default()
        }),
        ..Default::default()
    };

    let built = build_direct_prompt_messages(&DirectPromptInput {
        preset: Some(&preset),
        snap: Some(&snap),
        history_messages: &rep_hist,
        user_text: "대답해 줘.",
        staged_user_chat_id: "u2",
        model_name: "claude-3-7-sonnet",
        ..Default::default()
    });
    let last_cache_idx = built
        .iter()
        .rposition(|m| m.cache_point == Some(true))
        .expect("Leave has cache points");
    let pg_idx = built
        .iter()
        .position(|m| m.content.contains("[Pattern Guard]"))
        .expect("[Pattern Guard] injected");
    assert!(
        pg_idx > last_cache_idx,
        "[Pattern Guard] at {pg_idx} must appear after last cachePoint at {last_cache_idx}"
    );

    let hangul_re = Regex::new(r"[가-힣]").expect("re");
    for lang_code in ["1", "2"] {
        let mut remote = BTreeMap::new();
        remote.insert("toggle_output_lang".to_string(), lang_code.to_string());
        let lang_msgs = build_direct_prompt_messages(&DirectPromptInput {
            preset: Some(&preset),
            snap: Some(&snap),
            history_messages: &clean_hist[..0],
            user_text: "Hello.",
            staged_user_chat_id: "u3",
            remote_toggle_values: Some(&remote),
            model_name: "gpt-4o",
            ..Default::default()
        });
        for m in &lang_msgs {
            assert!(
                hangul_re.find(&m.content).is_none(),
                "Hangul leaked into output_lang={lang_code} message: {}",
                m.content
            );
        }
    }
}

#[test]
fn normalizes_korean_entity_batchim_particles_and_preserves_protected_blocks() {
    let raw = "<thinking>서윤가 먼저 말할까</thinking>\n서윤가 조용히 고개를 돌렸다. 서윤는 대답 대신 서윤를 부르던 보미은 바라보며 \"서윤야, 보미아!\"라고 불렀다. 서윤가는 길과 보미이고는 그대로 둔다.\n<statusdata>\n📖 Leave HUD\n• 현장: 서윤가 (원본 보존)\n</statusdata>";
    let fixed = normalize_korean_entity_particles(raw, &["서윤", "보미"]);
    assert!(fixed.starts_with("<thinking>서윤가 먼저 말할까</thinking>\n"));
    assert!(fixed.contains("서윤이 조용히 고개를 돌렸다."));
    assert!(fixed.contains("서윤은 대답 대신 서윤을 부르던 보미는 바라보며"));
    assert!(fixed.contains("\"서윤아, 보미야!\""));
    assert!(fixed.contains("서윤가는 길과 보미이고는 그대로 둔다."));
    assert!(fixed.contains("• 현장: 서윤가 (원본 보존)"));

    // Subtitle card names ("세령, 휴학 중") also normalize base-name particles ("세령가" -> "세령이")
    let sub_fixed =
        normalize_korean_entity_particles("세령가 웃으며 세령를 바라봤다.", &["세령, 휴학 중"]);
    assert_eq!(sub_fixed, "세령이 웃으며 세령을 바라봤다.");
}

#[test]
fn repairs_korean_narrative_spacing_without_splitting_protected_terms_or_ellipses() {
    let raw = "그녀는 문을 닫았다.그는 멈추지않았다. 하지만그녀가 돌아보았고그는 대답하지못했다. \"...뭐라고?\" 마법사그가 서 있었다.";
    let repaired = repair_korean_narrative_spacing(raw, &["마법사그"]);
    assert!(repaired.contains("문을 닫았다. 그는 멈추지 않았다."));
    assert!(repaired.contains("하지만 그녀가 돌아보았고 그는 대답하지 못했다."));
    assert!(repaired.contains("\"...뭐라고?\""));
    // Protected term `마법사그` is never split
    assert!(repaired.contains("마법사그가 서 있었다."));
}

#[test]
fn detects_narrator_diagnostic_formula_and_ignores_spoken_dialogue() {
    let in_dialogue = "그는 잔을 내려놓으며 \"그건 네 방어기제였다고 말하겠지.\"라고 중얼거렸다.";
    assert!(detect_narrator_diagnostic_formula(in_dialogue).is_none());

    let in_narration = "서윤은 눈을 피했다. 그건 상처를 숨기려는 그녀만의 방어기제였다. 서윤의 언어에서 침묵은 거절과 같은 뜻이었다.";
    let issue = detect_narrator_diagnostic_formula(in_narration)
        .expect("should flag narrator diagnostic psycho-translation formula");
    assert_eq!(issue.code, "diagnostic_formula_leak");
}

#[test]
fn audits_unrevealed_secret_markup_and_respects_reveal_tags() {
    let lore_secret =
        "캐릭터 배경: [[비밀 id=diary_box]]침대 밑 철제 상자 속 분홍색 일기장[[/비밀]]";
    let leaked_draft =
        "방 안을 둘러보던 민수는 침대 밑 철제 상자 속 분홍색 일기장이 있다는 걸 떠올렸다.";
    let leak_issue = audit_draft_secret_knowledge_leaks(
        leaked_draft,
        &[lore_secret],
        "방 안을 둘러본다.",
        "민수",
    )
    .expect("unrevealed [[비밀]] leak should be flagged");
    assert_eq!(leak_issue.code, "secret_knowledge_leak");

    // Negative-space rendering does not leak the secret tokens
    let neg_space_draft =
        "침대 아래쪽 그림자진 틈새에 손길이 닿지 않은 묵직한 빈자리만 어렴풋이 남아 있었다.";
    assert!(audit_draft_secret_knowledge_leaks(
        neg_space_draft,
        &[lore_secret],
        "방 안을 둘러본다.",
        "민수",
    )
    .is_none());

    // Unlocked via [[공개 diary_box]] -> no longer flagged
    let unlocked_history = "서윤이 직접 상자를 꺼내 보여주었다. [[공개 diary_box]]";
    assert!(audit_draft_secret_knowledge_leaks(
        leaked_draft,
        &[lore_secret, unlocked_history],
        "일기장을 본다.",
        "민수",
    )
    .is_none());

    // Raw markup echoed by model is stripped cleanly from visible output
    let echoed = "서윤은 서랍을 잠갔다. [[비밀 id=k]]예비 열쇠[[/비밀]] [[공개 k]]";
    let sanitized = sanitize_assistant_output_with_entities(echoed, "지켜본다.", &["서윤"]);
    assert_eq!(sanitized.trim(), "서윤은 서랍을 잠갔다.");
}

#[test]
fn two_pass_respects_nsfw_off_polish_off_and_prose_tone_priority() {
    // 1) SFW scene (nsfw_mode=0) omits sexual arousal/adversarial directives in Pass 1 & Pass 2
    let sfw_context = vec![
        PromptMessage::new("system", "[LEAVE ENGINE — OUTPUT CONTRACT & BASE QUALITY FLOOR]"),
        PromptMessage::new("system", "[GENRE LENS — Literary & Everyday Attentiveness]\n- Everyday weight."),
        PromptMessage::new("system", "[LEAVE PROSE TONE — BRISK WEB-NOVEL]\n- Paragraph & Mobile Pacing (Narration): Break paragraphs frequently."),
    ];
    let p1_sfw = build_two_pass_draft_messages(&TwoPassDraftInput {
        built_messages: &sfw_context,
        history_messages: &[],
        user_text: "과자 뭐가 좋을까요?",
        terminal_tail: "",
        char_name: "세령",
        persona_name: "푸딩",
        is_rp_mode: Some(false),
        intimate_asset_mode: false,
        expect_status_data: Some(true),
    });
    let p1_sys = &p1_sfw[0].content;
    assert!(p1_sys.contains("[GENRE LENS — Literary & Everyday Attentiveness]"));
    assert!(p1_sys.contains("[LEAVE PROSE TONE — BRISK WEB-NOVEL]"));
    assert!(p1_sys.contains("Preserve the active Brisk Web-Novel narration tone"));
    assert!(!p1_sys.contains("INDIVIDUAL MALE AROUSAL"));
    assert!(!p1_sys.contains("ADVERSARIAL, GRUDGE & POWER-REVERSAL INTIMACY"));

    let p2_sfw = append_two_pass_polish_directive(
        &sfw_context,
        "세령이 과자를 집어 들었다.",
        "",
        None,
        Some(true),
        true,
        Some(false),
    );
    let p2_sys = &p2_sfw.last().expect("polish").content;
    assert!(p2_sys.contains("Preserve the active Brisk Web-Novel narration tone"));
    assert!(!p2_sys.contains("natural on-page ejaculation"));
    assert!(!p2_sys.contains("dark triumph of conquest"));
    // aide_prose_polish=0 (no [LEAVE AIDE — PROSE POLISH] in sfw_context) omits crutch-adverb cut
    assert!(!p2_sys.contains("cutting crutch intensifier adverbs"));
    assert!(is_leave_prose_polish_disabled(&sfw_context));

    // 2) Original card voice default when prose_tone=0 and aide_prose_polish=1
    let card_default_ctx = vec![
        PromptMessage::new(
            "system",
            "[LEAVE ENGINE — OUTPUT CONTRACT & BASE QUALITY FLOOR]",
        ),
        PromptMessage::new(
            "system",
            "[LEAVE AIDE — PROSE POLISH & SINGLE-SIGNAL RESTRAINT]\n- Polish",
        ),
        PromptMessage::new(
            "system",
            "[LEAVE PROSE TONE — CHARACTER CARD / ORIGINAL VOICE (DEFAULT)]",
        ),
    ];
    let p2_card = append_two_pass_polish_directive(
        &card_default_ctx,
        "세령이 웃었다.",
        "",
        None,
        Some(true),
        true,
        Some(false),
    );
    let p2_card_sys = &p2_card.last().expect("polish").content;
    assert!(p2_card_sys.contains("cutting crutch intensifier adverbs"));
    assert!(p2_card_sys
        .contains("Preserve the active character card and lorebook's own narration style"));
    assert!(!is_leave_prose_polish_disabled(&card_default_ctx));
}

#[test]
fn neutralizes_rp_agency_clauses_and_audits_novel_silent_protagonist() {
    // 1) neutralize_rp_agency_clauses_for_novel_mode strips Seryeong/Puding RP-agency lines while keeping NPC autonomy & world lore
    let narration_lore = concat!(
        "[Narration — third-person omniscient]\n",
        "- Point of view: third-person omniscient. The narrator stands outside the scene.\n",
        "- The author-written first message is the only exception; after it, NEVER invent 푸딩's dialogue, thoughts, feelings, decisions or actions. 푸딩 appears only as far as the user wrote, through what can be seen and through the impression Seryeong forms.\n",
        "- Style: in the manner of contemporary Korean literary fiction."
    );
    let stripped_lore = neutralize_rp_agency_clauses_for_novel_mode(narration_lore, "푸딩");
    assert!(stripped_lore.contains("Point of view: third-person omniscient"));
    assert!(stripped_lore.contains("Style: in the manner of contemporary Korean literary fiction."));
    assert!(!stripped_lore.contains("NEVER invent 푸딩's dialogue"));
    assert!(!stripped_lore.contains("only as far as the user wrote"));

    let persona_block = concat!(
        "### RP Notes\n",
        "- Puding is male. Always treat and refer to him as a man.\n",
        "- Do not decide 세령, 휴학 중's feelings, consent, initiative, final choices, or private thoughts.\n",
        "- Do not decide Puding's final actions or private thoughts in a way that removes player agency."
    );
    let stripped_persona = neutralize_rp_agency_clauses_for_novel_mode(persona_block, "푸딩");
    assert!(stripped_persona.contains("Puding is male."));
    assert!(stripped_persona.contains("Do not decide 세령, 휴학 중's feelings, consent"));
    assert!(!stripped_persona.contains("removes player agency"));

    let ko_rp_ban =
        "세계관 설명입니다.\n- 유저의 대사와 행동을 임의로 작성하지 마세요.\n- 배경은 서울입니다.";
    let stripped_ko = neutralize_rp_agency_clauses_for_novel_mode(ko_rp_ban, "푸딩");
    assert!(stripped_ko.contains("세계관 설명입니다."));
    assert!(stripped_ko.contains("배경은 서울입니다."));
    assert!(!stripped_ko.contains("임의로 작성하지 마세요"));

    // 2) Silent Novel Mode draft (exact failure shape: NPC quotes only, 0 protagonist quotes, 0 name) -> flagged
    let silent_draft = concat!(
        "엘리베이터가 3층에서 멈췄다. 세령은 그 숫자를 올려다본 채로 굳어 있었다. 그가 한 말이 반 박자 늦게 도착한 것처럼, 턱을 조금 당기고 나서야 고개를 돌렸다.\n\n",
        "“언니한테요?”\n\n",
        "장바구니 손잡이를 쥔 손에 힘이 들어갔다. 우유갑이 안에서 한 번 밀렸다.\n\n",
        "“그 말 하면 끝나는 게 아니에요. 우리 언니는 거기서 안 멈춰요.”\n\n",
        "엘리베이터가 1층에 닿는 소리가 났다. 세령은 문이 닫히려는 것을 보고도 발을 들이지 않았다.\n\n",
        "“타요. 이거 금방 닫아요.”"
    );
    let novel_opts = DeterministicAuditOptions {
        prev_assistant_text: "",
        user_text: "“남자랑 나갔다 왔다고 사실대로 말해보는 건 어때요?”",
        persona_name: "푸딩",
        is_rp_mode: false,
        is_novel_mode: true,
        intimate_asset_mode: false,
        registered_assets: None,
    };
    let res_silent = audit_draft_with_deterministic_guards(silent_draft, &novel_opts);
    assert!(
        res_silent
            .issues
            .iter()
            .any(|i| i.code == "novel_silent_protagonist"),
        "expected novel_silent_protagonist, got {:?}",
        res_silent.issues
    );

    // 3) Indirect-speech-only protagonist reply -> still flagged as novel_silent_protagonist
    let indirect_draft = concat!(
        "세령은 장바구니를 내려다보며 고개를 저었다. 가로등 불빛 아래서 입김이 하얗게 피어올랐다.\n\n",
        "“언니한테 그렇게 말하면 하루 종일 물어볼 거예요.”\n\n",
        "푸딩이 짧게 대답했다. 조건은 세령이 먼저 걸었던 거고 자기는 그냥 사실대로 말해보라는 뜻이었다고.\n\n",
        "“그렇다고 진짜 말할 수는 없잖아요.”"
    );
    let res_indirect = audit_draft_with_deterministic_guards(indirect_draft, &novel_opts);
    assert!(
        res_indirect
            .issues
            .iter()
            .any(|i| i.code == "novel_silent_protagonist"),
        "expected novel_silent_protagonist for indirect-speech-only draft, got {:?}",
        res_indirect.issues
    );

    // 4) Proper Novel Mode draft with Puding speaking direct quoted lines -> clean
    let active_novel_draft = concat!(
        "엘리베이터가 3층에서 멈췄다가 내려오기 시작했다. 세령은 장바구니 손잡이를 쥔 채 멈칫했다.\n\n",
        "“언니한테요?”\n\n",
        "푸딩이 한 발 옆으로 비켜 서며 피식 웃었다. “과자 사 왔다고만 하면 아쉽다고 하셨잖아요. 차라리 솔직한 편이 뒷수습하기 편하죠.”\n\n",
        "세령은 눈만 흘기더니 이내 코트 깃을 여몄다. “뒷수습은 제가 하는 거지, 그쪽이 하는 게 아니잖아요.”\n\n",
        "“그럼 내일 저녁 먹고 잠깐 내려오세요. 제가 옆집에서 대기하고 있을게요.” 푸딩이 버튼 옆에 서서 문을 잡아 주었다."
    );
    let res_active = audit_draft_with_deterministic_guards(active_novel_draft, &novel_opts);
    assert!(
        !res_active
            .issues
            .iter()
            .any(|i| i.code == "novel_silent_protagonist"
                || i.code == "novel_protagonist_pronoun_only"),
        "unexpected Novel silent/pronoun flag on active draft: {:?}",
        res_active.issues
    );

    // 5) Explicit user silence reservation -> must NOT flag novel_silent_protagonist
    let silence_reserved_opts = DeterministicAuditOptions {
        user_text: "아무 말도 하지 않고 조용히 세령의 대답을 기다린다.",
        ..novel_opts
    };
    let res_reserved = audit_draft_with_deterministic_guards(silent_draft, &silence_reserved_opts);
    assert!(
        !res_reserved
            .issues
            .iter()
            .any(|i| i.code == "novel_silent_protagonist"),
        "unexpected flag when user explicitly reserved silence: {:?}",
        res_reserved.issues
    );

    // 6) RP Mode -> must NEVER flag novel_silent_protagonist
    let rp_opts = DeterministicAuditOptions {
        is_rp_mode: true,
        is_novel_mode: false,
        ..novel_opts
    };
    let res_rp = audit_draft_with_deterministic_guards(silent_draft, &rp_opts);
    assert!(
        !res_rp
            .issues
            .iter()
            .any(|i| i.code == "novel_silent_protagonist"),
        "RP mode must never flag novel_silent_protagonist: {:?}",
        res_rp.issues
    );

    // 7) Pass 1 & Pass 2 directives in Novel Mode neutralize embedded lore, include recency reminder, and expand persona name
    let built_for_pass = vec![
        PromptMessage::new(
            "system",
            format!("[World / Module Lorebook]\n{narration_lore}"),
        ),
        PromptMessage::new("system", format!("[USER PERSONA — 푸딩]\n{persona_block}")),
    ];
    let draft_msgs = build_two_pass_draft_messages(&TwoPassDraftInput {
        built_messages: &built_for_pass,
        history_messages: &[],
        user_text: "“남자랑 나갔다 왔다고 사실대로 말해보는 건 어때요?”",
        terminal_tail: "층 표시등이 내려오고 있었다.",
        char_name: "세령, 휴학 중",
        persona_name: "푸딩",
        is_rp_mode: Some(false),
        intimate_asset_mode: false,
        expect_status_data: Some(true),
    });
    assert!(!draft_msgs[0]
        .content
        .contains("NEVER invent 푸딩's dialogue"));
    assert!(!draft_msgs[0].content.contains("removes player agency"));
    assert!(draft_msgs[0].content.contains("direct quoted spoken lines"));
    let reminder_pos = draft_msgs
        .iter()
        .position(|m| {
            m.role == "system"
                && m.content
                    .contains("[NOVEL MODE — ACTIVE FULL-CAST PROTAGONIST REMINDER]")
        })
        .expect("Novel mode recency reminder present");
    let user_pos = draft_msgs
        .iter()
        .rposition(|m| m.role == "user")
        .expect("user message present");
    assert!(reminder_pos < user_pos);

    let polished = append_two_pass_polish_directive(
        &built_for_pass,
        silent_draft,
        "층 표시등이 내려오고 있었다.",
        Some(&res_silent),
        Some(true),
        true,
        Some(false),
    );
    let polish_sys = &polished.last().expect("polish").content;
    assert!(polish_sys.contains("In Novel Mode, preserve and polish 푸딩's active spoken dialogue"));
    assert!(polish_sys.contains(
        "ACTIVELY REWRITE the scene to weave in at least 2–3 natural direct quoted spoken lines"
    ));
    assert!(!polish_sys.contains("preserve and polish {{user}}'s active spoken dialogue"));
}

#[test]
fn audits_counting_habit_cliche_without_false_positives() {
    let base_opts = DeterministicAuditOptions {
        prev_assistant_text: "",
        user_text: "조용히 창밖을 바라보며 대답을 기다린다.",
        persona_name: "푸딩",
        is_rp_mode: true,
        is_novel_mode: false,
        intimate_asset_mode: false,
        registered_assets: None,
    };

    let positive_cases = [
        "그녀는 벽을 보며 속으로 숫자를 세고 있었다.",
        "긴장할 때마다 초를 세는 버릇이 다시 도졌다.",
        "세희가 의자를 세었다. 그리고 자리에 앉았다.",
        "잠시 조용히 서 있더니 숨을 고른 채.\n\n<statusdata>\n📖 Leave HUD · 2025-05-14 03:50\n• 상태: 세아 — 계단에서 숫자 세는 습관 고착\n</statusdata>",
        "She leaned against the frame, silently counting the seconds.",
        "彼女は静かに秒を数えていた。",
    ];
    for draft in positive_cases {
        let res = audit_draft_with_deterministic_guards(draft, &base_opts);
        assert!(
            res.issues.iter().any(|i| i.code == "counting_habit_cliche"),
            "expected counting_habit_cliche for `{draft}`, got {:?}",
            res.issues
        );
    }

    let negative_cases = [
        "그녀는 숨을 세 번 몰아쉬었다.",
        "푸딩이 손가락 세 개를 펼쳤다.",
        "지갑에서 지폐를 꺼내 세었다.",
    ];
    for draft in negative_cases {
        let res = audit_draft_with_deterministic_guards(draft, &base_opts);
        assert!(
            !res.issues.iter().any(|i| i.code == "counting_habit_cliche"),
            "unexpected counting_habit_cliche false positive for `{draft}`: {:?}",
            res.issues
        );
    }

    let user_counting_opts = DeterministicAuditOptions {
        user_text: "속으로 숫자를 세어 봐",
        ..base_opts
    };
    let res_allowed = audit_draft_with_deterministic_guards(
        "그녀는 벽을 보며 속으로 숫자를 세고 있었다.",
        &user_counting_opts,
    );
    assert!(
        !res_allowed
            .issues
            .iter()
            .any(|i| i.code == "counting_habit_cliche"),
        "user-requested counting must not be flagged: {:?}",
        res_allowed.issues
    );
}

#[test]
fn pattern_guard_flags_counting_habit_carryover() {
    let hist = vec![
        ChatHistoryMessage {
            index: Some(0),
            role: "char".into(),
            raw: Some(
                "세연은 복도 끝에서 속으로 숫자를 세고 있었다.\n\n<statusdata>\n• 상태: 계단에서 숫자 세는 습관 고착\n</statusdata>"
                    .into(),
            ),
            ..Default::default()
        },
        ChatHistoryMessage {
            index: Some(1),
            role: "user".into(),
            raw: Some("이제 방으로 들어가자.".into()),
            ..Default::default()
        },
        ChatHistoryMessage {
            index: Some(2),
            role: "char".into(),
            raw: Some("의자 수를 세는 얼굴로 문 앞에 서 있었다.".into()),
            ..Default::default()
        },
    ];
    let pg = build_pattern_guard_from_history(&hist);
    assert!(pg.score >= 4, "expected score >= 4, got {}", pg.score);
    assert!(pg.prompt.contains("[Pattern Guard]"));
    assert!(pg
        .flagged_cliches
        .contains(&"repetitive counting-habit cliche".to_string()));
    assert!(pg
        .variation_hint
        .contains("Break any prior-turn counting-habit carryover immediately"));
    assert!(!pg.banned_phrases.is_empty());
}

#[test]
fn two_pass_polish_includes_collocation_sanity_for_ko_and_non_ko() {
    let base = vec![PromptMessage::new("system", "Base system")];

    let ko_msgs = append_two_pass_polish_directive(
        &base,
        "draft body",
        "",
        None,
        Some(true),
        true,
        Some(false),
    );
    let ko_sys = &ko_msgs.last().unwrap().content;
    assert!(ko_sys.contains("semantic and collocation sanity"));
    assert!(ko_sys.contains("motif-blended nonsense"));
    assert!(ko_sys.contains("A가 아니라 B였다"));
    assert!(ko_sys.contains("follow-up banter"));

    let en_msgs = append_two_pass_polish_directive(
        &base,
        "draft body",
        "",
        None,
        Some(true),
        false,
        Some(false),
    );
    let en_sys = &en_msgs.last().unwrap().content;
    assert!(en_sys.contains("semantic and collocation sanity"));
    assert!(en_sys.contains("follow-up banter"));
    let start = en_sys
        .find("Audit both narration and dialogue for semantic and collocation sanity:")
        .unwrap();
    let end = en_sys[start..]
        .find("natural, idiomatic phrasing.")
        .unwrap()
        + start
        + "natural, idiomatic phrasing.".len();
    let collocation_clause = &en_sys[start..end];
    assert!(
        !collocation_clause
            .chars()
            .any(|c| ('\u{AC00}'..='\u{D7A3}').contains(&c)),
        "Non-Korean collocation clause leaked Hangul: {collocation_clause}"
    );
}

#[test]
fn two_pass_enforces_forward_24h_schedule_clock_math() {
    let base = vec![PromptMessage::new("system", "Base system")];

    let p1 = build_two_pass_draft_messages(&TwoPassDraftInput {
        built_messages: &base,
        history_messages: &[],
        user_text: "영화 어때요?",
        terminal_tail: "",
        char_name: "세령",
        persona_name: "푸딩",
        is_rp_mode: Some(false),
        intimate_asset_mode: false,
        expect_status_data: Some(true),
    });
    let p1_sys = &p1[0].content;
    assert!(p1_sys.contains("target(24h) − NOW(24h)"));
    assert!(p1_sys.contains("closing time"));

    let p2 = append_two_pass_polish_directive(
        &base,
        "draft body",
        "",
        None,
        Some(true),
        true,
        Some(false),
    );
    let p2_sys = &p2.last().unwrap().content;
    assert!(p2_sys.contains("target(24h) − NOW(24h)"));
    assert!(p2_sys.contains("closing times"));
}

#[test]
fn audits_rp_possessive_body_part_disengagement_without_npc_false_positives() {
    let bad_possessive = "세령의 눈이 감겼다가 다시 떠졌다. \"떼 주세요.\"\n푸딩의 손이 떨어졌다. 세령은 몸을 일으켜 벽장으로 걸어갔다.";
    let r_bad_poss = audit_draft_with_deterministic_guards(
        bad_possessive,
        &DeterministicAuditOptions {
            prev_assistant_text: "타일 바닥에 누워 있었다.",
            user_text: "그녀의 가슴을 만진다.",
            persona_name: "푸딩",
            is_rp_mode: true,
            is_novel_mode: false,
            intimate_asset_mode: false,
            registered_assets: None,
        },
    );
    assert!(
        r_bad_poss
            .issues
            .iter()
            .any(|i| i.code == "rp_impersonation"),
        "expected rp_impersonation for possessive disengagement, got {:?}",
        r_bad_poss.issues
    );

    let bad_verb = "세령이 숨을 고르자 푸딩이 물러났다. 세령은 벽장 문을 열었다.";
    let r_bad_verb = audit_draft_with_deterministic_guards(
        bad_verb,
        &DeterministicAuditOptions {
            prev_assistant_text: "타일 바닥에 누워 있었다.",
            user_text: "그녀의 가슴을 만진다.",
            persona_name: "푸딩",
            is_rp_mode: true,
            is_novel_mode: false,
            intimate_asset_mode: false,
            registered_assets: None,
        },
    );
    assert!(
        r_bad_verb
            .issues
            .iter()
            .any(|i| i.code == "rp_impersonation"),
        "expected rp_impersonation for disengagement verb, got {:?}",
        r_bad_verb.issues
    );

    // Novel mode allows persona body-part disengagement
    let r_novel = audit_draft_with_deterministic_guards(
        bad_possessive,
        &DeterministicAuditOptions {
            prev_assistant_text: "타일 바닥에 누워 있었다.",
            user_text: "그녀의 가슴을 만진다.",
            persona_name: "푸딩",
            is_rp_mode: false,
            is_novel_mode: true,
            intimate_asset_mode: false,
            registered_assets: None,
        },
    );
    assert!(
        !r_novel.issues.iter().any(|i| i.code == "rp_impersonation"),
        "unexpected rp_impersonation in Novel mode: {:?}",
        r_novel.issues
    );

    // NPC body-part movement in RP mode must not false-positive
    let npc_only = "세령의 손이 올라와 그의 손목 위에 얹혔다. 그녀의 손이 떨어졌다가 다시 멈췄다.";
    let r_npc = audit_draft_with_deterministic_guards(
        npc_only,
        &DeterministicAuditOptions {
            prev_assistant_text: "타일 바닥에 누워 있었다.",
            user_text: "그녀의 가슴을 만진다.",
            persona_name: "푸딩",
            is_rp_mode: true,
            is_novel_mode: false,
            intimate_asset_mode: false,
            registered_assets: None,
        },
    );
    assert!(
        !r_npc.issues.iter().any(|i| i.code == "rp_impersonation"),
        "NPC hand movement false-positived as rp_impersonation: {:?}",
        r_npc.issues
    );

    let base = vec![PromptMessage::new("system", "Base system")];
    let p1 = build_two_pass_draft_messages(&TwoPassDraftInput {
        built_messages: &base,
        history_messages: &[],
        user_text: "그녀의 가슴을 만진다.",
        terminal_tail: "",
        char_name: "세령",
        persona_name: "푸딩",
        is_rp_mode: Some(true),
        intimate_asset_mode: false,
        expect_status_data: Some(true),
    });
    assert!(p1[0].content.contains("mounted/pinned body-weight"));
    assert!(p1[0].content.contains("possessive body-part"));
    assert!(p1[0].content.contains("anatomically impossible"));
    assert!(p1[0].content.contains("auto-restored on return"));

    let p2 = append_two_pass_polish_directive(
        &base,
        "draft body",
        "",
        None,
        Some(true),
        true,
        Some(true),
    );
    let p2_sys = &p2.last().unwrap().content;
    assert!(p2_sys.contains("mounted/pinned body-weight"));
    assert!(p2_sys.contains("possessive body-part"));
    assert!(p2_sys.contains("no auto-remount"));
    assert!(p2_sys.contains("actorless passive prose"));
    assert!(p2_sys.contains("{{user}}'s"));
    assert!(!p2_sys.contains("{user}'s") || p2_sys.contains("{{user}}'s"));
    assert!(
        !Regex::new(r"(?<!\{)\{user\}(?!\})")
            .unwrap()
            .find(p2_sys)
            .is_some(),
        "Single-brace {{user}} typo leaked in Pass 2"
    );
    assert!(p2_sys.contains("PHYSICAL & SPATIAL AUDIT"));
    assert!(p2_sys.contains("Environment & Status Sync"));

    // Valid physical repositioning passes cleanly without rp_impersonation false-positive
    let clean_reposition = concat!(
        "푸딩이 세령 위에서 내려와 다리 사이에 무릎을 꿇고 브라 후크를 풀었다.\n",
        "이어 속옷을 발목까지 끌어내려 벗기고 세령의 두 다리를 벌렸다.\n",
        "<sr-status time=\"2026-11-08 11:25\" user_place=\"1302호 거실 바닥\" user_doing=\"세령 다리 사이에 무릎을 꿇고 옷을 벗겨 다리를 벌린 채\"/>"
    );
    let r_reposition = audit_draft_with_deterministic_guards(
        clean_reposition,
        &DeterministicAuditOptions {
            prev_assistant_text: "• 현장: 유세령, 푸딩 | 푸딩: 세령 위에 올라탄 자세 유지\n<sr-status user_doing=\"세령 위에서 음핵을 자극하는 중\"/>",
            user_text: "세령의 옷을 모두 벗기고 다리를 벌린다",
            persona_name: "푸딩",
            is_rp_mode: true,
            is_novel_mode: false,
            intimate_asset_mode: false,
            registered_assets: None,
        },
    );
    assert!(
        !r_reposition
            .issues
            .iter()
            .any(|i| i.code == "rp_impersonation"),
        "Valid physical repositioning must pass cleanly without rp_impersonation false-positive: {:?}",
        r_reposition.issues
    );

    // Universal non-NSFW repositioning also passes while unauthored dialogue remains flagged
    let non_nsfw_move = audit_draft_with_deterministic_guards(
        "푸딩이 소파에서 일어나 창가로 옮겨 창문을 열었다.",
        &DeterministicAuditOptions {
            prev_assistant_text: "푸딩은 소파에 앉아 있었다.",
            user_text: "소파에서 일어나 창문을 연다",
            persona_name: "푸딩",
            is_rp_mode: true,
            is_novel_mode: false,
            intimate_asset_mode: false,
            registered_assets: None,
        },
    );
    assert!(
        !non_nsfw_move
            .issues
            .iter()
            .any(|i| i.code == "rp_impersonation"),
        "Valid non-NSFW physical execution must pass without rp_impersonation: {:?}",
        non_nsfw_move.issues
    );
    let unauthored_talk = audit_draft_with_deterministic_guards(
        "푸딩이 창문을 연 뒤 한숨을 쉬며 말했다. \"춥네.\"",
        &DeterministicAuditOptions {
            prev_assistant_text: "푸딩은 소파에 앉아 있었다.",
            user_text: "창문을 연다",
            persona_name: "푸딩",
            is_rp_mode: true,
            is_novel_mode: false,
            intimate_asset_mode: false,
            registered_assets: None,
        },
    );
    assert!(
        unauthored_talk
            .issues
            .iter()
            .any(|i| i.code == "rp_impersonation"),
        "Unauthored dialogue alongside physical action must still flag rp_impersonation: {:?}",
        unauthored_talk.issues
    );
}

#[test]
fn two_pass_enforces_english_and_japanese_output_locks_without_korean_bans() {
    use crate::builder::{build_direct_prompt_messages, LEAVE_PRESET_ID};
    use crate::types::{CharContext, DirectPromptInput, PromptSnapshot};
    use risumote_core::risup::decode_risup_preset;
    use std::path::PathBuf;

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
            desc: "Quiet pianist.".into(),
            persona_name: "Minho".into(),
            persona_prompt: "Friendly neighbor.".into(),
            ..Default::default()
        }),
        ..Default::default()
    };

    for (lang, p1_lock, p1_recency, p2_lock) in [
        (
            "1",
            "OUTPUT LANGUAGE LOCK (ENGLISH ONLY — OVERRIDES CARD/HISTORY/INPUT):",
            "[OUTPUT LANGUAGE LOCK — ENGLISH ONLY]",
            "MANDATORY OUTPUT LANGUAGE LOCK (ENGLISH ONLY — OVERRIDE):",
        ),
        (
            "2",
            "OUTPUT LANGUAGE LOCK (JAPANESE / 日本語 ONLY — OVERRIDES CARD/HISTORY/INPUT):",
            "[OUTPUT LANGUAGE LOCK — JAPANESE (日本語) ONLY]",
            "MANDATORY OUTPUT LANGUAGE LOCK (JAPANESE / 日本語 ONLY — OVERRIDE):",
        ),
    ] {
        let mut remote = BTreeMap::new();
        remote.insert("toggle_output_lang".to_string(), lang.to_string());
        remote.insert("toggle_nsfw_mode".to_string(), "3".to_string());
        remote.insert("toggle_writing_mode".to_string(), "1".to_string());

        let built = build_direct_prompt_messages(&DirectPromptInput {
            preset: Some(&preset),
            snap: Some(&snap),
            history_messages: &[],
            user_text: "Open the door.",
            staged_user_chat_id: "u1",
            remote_toggle_values: Some(&remote),
            config_direct_preset_id: LEAVE_PRESET_ID,
            ..Default::default()
        });

        let p1 = build_two_pass_draft_messages(&TwoPassDraftInput {
            built_messages: &built,
            history_messages: &[],
            terminal_tail: "",
            user_text: "Open the door.",
            char_name: "Alice",
            persona_name: "Minho",
            is_rp_mode: Some(false),
            intimate_asset_mode: false,
            expect_status_data: Some(true),
        });
        let p1_sys = p1
            .iter()
            .filter(|m| m.role == "system")
            .map(|m| m.content.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        assert!(p1_sys.contains(p1_lock), "Pass 1 missing {p1_lock}");
        assert!(p1_sys.contains(p1_recency), "Pass 1 missing {p1_recency}");
        assert!(p1_sys.contains("NARRATION-DIALOGUE SEPARATION"));
        assert!(p1_sys.contains("WARMTH FIREWALL"));
        assert!(!p1_sys.contains("leaked English words"));
        assert!(!p1_sys.contains("inside Korean narration"));
        assert!(
            !p1_sys
                .chars()
                .any(|c| ('\u{AC00}'..='\u{D7A3}').contains(&c)),
            "Pass 1 leaked Hangul for lang={lang}"
        );

        let p2 = append_two_pass_polish_directive(
            &built,
            "Candidate scene draft.",
            "",
            None,
            Some(true),
            false,
            Some(false),
        );
        let p2_sys = p2.last().expect("Pass 2 polish message").content.as_str();
        assert!(p2_sys.contains(p2_lock), "Pass 2 missing {p2_lock}");
        assert!(p2_sys.contains("own standalone paragraph line separated by a blank line"));
        assert!(p2_sys.contains("prickly/sarcastic fragments"));
        assert!(!p2_sys.contains("leaked into Korean narration"));
        assert!(
            !p2_sys
                .chars()
                .any(|c| ('\u{AC00}'..='\u{D7A3}').contains(&c)),
            "Pass 2 leaked Hangul for lang={lang}"
        );
    }

    // Korean mode keeps Korean purity rule
    let mut ko_remote = BTreeMap::new();
    ko_remote.insert("toggle_output_lang".to_string(), "0".to_string());
    let ko_built = build_direct_prompt_messages(&DirectPromptInput {
        preset: Some(&preset),
        snap: Some(&snap),
        history_messages: &[],
        user_text: "문을 열었다.",
        staged_user_chat_id: "u1",
        remote_toggle_values: Some(&ko_remote),
        config_direct_preset_id: LEAVE_PRESET_ID,
        ..Default::default()
    });
    let ko_p2 = append_two_pass_polish_directive(
        &ko_built,
        "초안 본문.",
        "",
        None,
        Some(true),
        true,
        Some(false),
    );
    let ko_p2_sys = &ko_p2.last().expect("KO Pass 2").content;
    assert!(ko_p2_sys.contains("leaked into Korean narration"));
}

#[test]
fn audits_registered_asset_names_in_every_mode_and_keeps_unquoted_multiword_names_whole() {
    let registered: Vec<String> = [
        "Yebin.happy tears",
        "Yebin.looking away shyly",
        "Yebin.paizuri",
        "Yebin.paizuri cum shot",
        "Yebin.missionary position",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    let prose = "예빈은 창가에 기대어 한참 동안 말이 없었다. 손끝으로 머그잔 가장자리를 천천히 문지르던 그녀가 마침내 고개를 들었다.";
    let invalid_tag_messages = |tag: &str, intimate: bool| -> Vec<String> {
        let draft = format!("{prose}\n\n{tag}\n\n{prose}");
        audit_draft_with_deterministic_guards(
            &draft,
            &DeterministicAuditOptions {
                prev_assistant_text: "",
                user_text: "",
                persona_name: "민수",
                is_rp_mode: true,
                is_novel_mode: false,
                intimate_asset_mode: intimate,
                registered_assets: Some(&registered),
            },
        )
        .issues
        .into_iter()
        .filter(|i| i.code == "asset_invalid_tag")
        .map(|i| i.message)
        .collect()
    };

    // Exact registered multi-word names pass in every tag syntax, SFW and intimate alike.
    for intimate in [false, true] {
        for tag in [
            "<img=\"Yebin.happy tears\">",
            "<img='Yebin.happy tears'>",
            "<img=Yebin.happy tears>",
            "<img=Yebin.looking away shyly />",
            "{{img::Yebin.looking away shyly}}",
            "<img src=\"{{raw::Yebin.happy tears}}\">",
            "<img=\"yebin.Happy Tears.png\">",
            "<img src=\"https://example.com/a b.png\">",
        ] {
            let msgs = invalid_tag_messages(tag, intimate);
            assert!(
                msgs.is_empty(),
                "{tag} (intimate={intimate}) must pass: {msgs:?}"
            );
        }
    }

    // Near-miss or invented names are flagged even while the intimate asset mode is off.
    let msgs = invalid_tag_messages("<img=\"Yebin.happy  tears\">", false);
    assert!(
        msgs.iter().any(|m| m.contains("-> \"Yebin.happy tears\"")),
        "{msgs:?}"
    );
    let msgs = invalid_tag_messages("<img=Yebin.paizuri 2>", false);
    assert!(
        msgs.iter()
            .any(|m| m.contains("\"Yebin.paizuri 2\" -> \"Yebin.paizuri\"")),
        "{msgs:?}"
    );
    assert!(!invalid_tag_messages("<img=\"Yebin.happy_tears\">", false).is_empty());
    assert!(!invalid_tag_messages("{{img::happy tears}}", false).is_empty());
}

#[test]
fn bianca_aside_is_dropped_from_history_and_audits_but_kept_for_language_and_polish() {
    let aside = "<bianca-aside>\n찻잔이 비었다는 건, 엄밀히 말해 찻잔이 가장 가득한 순간이라는 뜻이다.\n</bianca-aside>";
    let reply = format!("유리가 찻잔을 내려놓았다.\n\n{aside}\n\n창밖으로 비가 그쳤다.");

    // History and prose audits drop the aside and close the paragraph gap.
    assert_eq!(
        crate::ooc::strip_reasoning_tags_from_history(&reply),
        "유리가 찻잔을 내려놓았다.\n\n창밖으로 비가 그쳤다."
    );
    let visible = strip_aux_blocks_from_prose(&reply);
    assert!(!visible.contains("찻잔이 비었다는"), "{visible}");
    assert!(visible.contains("창밖으로 비가 그쳤다."));

    // Language purity still reads the aside text, so leaks inside it are caught.
    let leaky = reply.replace("엄밀히 말해", "technically");
    let leaks = detect_foreign_language_leaks_in_korean_prose(&leaky, "", "유리", "민호", &[]);
    assert!(
        leaks.all_leaks.iter().any(|l| l.contains("technically")),
        "{:?}",
        leaks.all_leaks
    );
    let repair = build_two_pass_foreign_leak_repair_messages(&leaky, &leaks.all_leaks);
    assert!(repair[0]
        .content
        .contains("Keep any `<bianca-aside>` desk-monologue block"));

    // Pass 2 keeps the aside's deliberate nonsense only when the draft actually has one.
    let base = vec![PromptMessage::new("system", "Write the scene.")];
    let with_aside =
        append_two_pass_polish_directive(&base, &reply, "", None, Some(false), true, Some(true));
    let last = &with_aside.last().expect("polish msg").content;
    assert!(last.contains("BIANCA ASIDE PRESERVATION"));
    assert!(last.contains("exempt it from collocation/semantic-sanity"));
    let without_aside = append_two_pass_polish_directive(
        &base,
        "유리가 찻잔을 내려놓았다.",
        "",
        None,
        Some(false),
        true,
        Some(true),
    );
    assert!(!without_aside
        .last()
        .expect("polish msg")
        .content
        .contains("BIANCA ASIDE PRESERVATION"));
}
