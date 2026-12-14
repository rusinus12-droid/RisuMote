// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
use super::*;

#[test]
fn regex_bucket_and_order_sorting() {
    let scripts = vec![
        json!({ "type": "editoutput", "in": "A", "out": "B", "ableFlag": true, "flag": "<order 1>g" }),
        json!({ "type": "editoutput", "in": "B", "out": "C", "ableFlag": true, "flag": "<move_bottom>g" }),
        json!({ "type": "editoutput", "in": "C", "out": "D", "ableFlag": true, "flag": "<order 10>g" }),
        json!({ "type": "editoutput", "in": "A", "out": "Z", "ableFlag": true, "flag": "<move_top>g" }),
    ];
    // move_top turns A->Z first, then C->D (order 10), then A->B (never matches), then B->C.
    let out = run_regex_scripts("editoutput", "A C", &scripts, |s| s.to_string());
    assert_eq!(out, "Z D");
}

#[test]
fn regex_captures_named_groups_and_cbs() {
    let scripts = vec![json!({
        "type": "editdisplay",
        "in": r"<(?<tag>mood):(\w+)>",
        "out": "[$<tag>=$2|$&|$$|{{char}}]",
        "ableFlag": true,
        "flag": "<ignore_case><no_end_nl>g"
    })];
    let out = run_regex_scripts("editdisplay", "hi <MOOD:happy>!\r\n", &scripts, |s| {
        s.replace("{{char}}", "Risu")
    });
    assert_eq!(out, "hi [MOOD=happy|<MOOD:happy>|$|Risu]!\n");
}

#[test]
fn regex_cbs_in_pattern_and_no_g() {
    let scripts = vec![json!({
        "type": "editinput",
        "in": "{{word}}",
        "out": "X",
        "ableFlag": true,
        "flag": "<cbs><no_g>"
    })];
    let out = run_regex_scripts("editinput", "foo foo", &scripts, |s| {
        s.replace("{{word}}", "foo")
    });
    assert_eq!(out, "X foo");
}

#[test]
fn asset_index_preserves_meaningful_dots_and_strips_media_ext() {
    let char_obj = json!({
        "additionalAssets": [
            ["doggysex.cum", "assets/a1.png"],
            ["happy.png", "assets/happy.png"],
            ["idle", "assets/idle.webp", "webp"]
        ]
    });
    let idx = build_asset_path_index(Some(&char_obj), &[]);
    assert_eq!(
        idx.get("doggysex.cum").map(String::as_str),
        Some("assets/a1.png")
    );
    assert!(!idx.contains_key("doggysex"));
    assert_eq!(
        idx.get("happy").map(String::as_str),
        Some("assets/happy.png")
    );
    assert_eq!(
        idx.get("idle.webp").map(String::as_str),
        Some("assets/idle.webp")
    );
}

#[test]
fn normalize_prompt_messages_from_lua_handles_plain_strings_aliases_and_scalars() {
    let plain = normalize_prompt_messages_from_lua(&json!("Hello Lua"));
    assert_eq!(
        plain,
        vec![json!({ "role": "user", "content": "Hello Lua" })]
    );

    let json_str = normalize_prompt_messages_from_lua(&json!("\"Quoted prompt\""));
    assert_eq!(
        json_str,
        vec![json!({ "role": "user", "content": "Quoted prompt" })]
    );

    let aliases = normalize_prompt_messages_from_lua(&json!([
        { "role": "sys", "content": "System rules" },
        { "role": "bot", "data": 42 },
        { "role": "user", "text": true }
    ]));
    assert_eq!(
        aliases,
        vec![
            json!({ "role": "system", "content": "System rules" }),
            json!({ "role": "assistant", "content": "42" }),
            json!({ "role": "user", "content": "true" }),
        ]
    );
}

#[test]
fn leave_display_compat_renders_statusdata_ooc_and_thought_cards() {
    let mut vars = HashMap::new();
    vars.insert("toggle_thought_display".into(), "1".into());
    let src = "<thinking>내부 추론</thinking>\n“커피요.”\n\n<statusdata>\n📖 Leave HUD · 2026.11.05\n• 얽결: 호기심\n</statusdata>\n\n<img class=\"msg-img\" src=\"a1.png\" />\n<ooc>노트</ooc>";
    let rendered = apply_leave_preset_display_compat(src, &vars);
    assert!(rendered.contains("<details class=\"leave-thought-box\"><summary>💭 생각의 사슬</summary><div class=\"leave-thought-body\">내부 추론</div></details>"));
    assert!(rendered.contains("<details class=\"leave-hud-card\"><summary>📖 Leave HUD · 2026.11.05</summary><div class=\"leave-hud-body\">• 억결: 호기심</div></details>"));
    assert!(rendered.contains("<img class=\"msg-img\" src=\"a1.png\" />"));
    assert!(rendered.contains("<div class=\"leave-ooc-card\">"));

    vars.insert("toggle_state_tracker".into(), "2".into());
    let stripped = apply_leave_preset_display_compat(src, &vars);
    assert!(!stripped.contains("leave-hud-card"));
    assert!(!stripped.contains("<statusdata>"));

    let multi_thought = "<thinking>t1</thinking>\n<Thoughts>t2</Thoughts>\n<thought>t3</thought>\n<think>t4</think>\n본문입니다.\n<img class=\"msg-img\" src=\"a1.png\" />";
    let mut shown_vars = HashMap::new();
    shown_vars.insert("toggle_thought_display".into(), "1".into());
    let shown = apply_leave_preset_display_compat(multi_thought, &shown_vars);
    assert!(shown.contains("<details class=\"leave-thought-box\"><summary>💭 생각의 사슬</summary><div class=\"leave-thought-body\">t1</div></details>"));
    assert!(shown.contains("<details class=\"leave-thought-box\"><summary>💭 생각의 사슬</summary><div class=\"leave-thought-body\">t2</div></details>"));

    let mut hidden_vars = HashMap::new();
    hidden_vars.insert("toggle_thought_display".into(), "0".into());
    let hidden = apply_leave_preset_display_compat(multi_thought, &hidden_vars);
    assert!(!hidden.contains("t1"));
    assert!(!hidden.contains("t2"));
    assert!(!hidden.contains("t3"));
    assert!(!hidden.contains("t4"));
    assert!(!hidden.contains("<Thoughts>"));
    assert!(!hidden.contains("leave-thought-box"));
    assert!(hidden.contains("본문입니다."));
    assert!(hidden.contains("<img class=\"msg-img\" src=\"a1.png\" />"));

    let default_hidden = apply_leave_preset_display_compat(multi_thought, &HashMap::new());
    assert!(!default_hidden.contains("t1"));
    assert!(!default_hidden.contains("t2"));
    assert!(!default_hidden.contains("t3"));
    assert!(!default_hidden.contains("t4"));
    assert!(default_hidden.contains("본문입니다."));
    assert!(default_hidden.contains("<img class=\"msg-img\" src=\"a1.png\" />"));
}

#[test]
fn leave_display_and_preset_regexes_never_swallow_prose_into_thoughts_on_statusdata_mention() {
    use risumote_core::risup::decode_risup_preset;
    use risumote_prompt::cbs::{eval_preset_cbs, CbsContext};
    use std::path::PathBuf;

    let sample = "<thinking>Let me check.\nThere's `<statusdata>` but WM Slim mode suppresses it.\nAlso <statusdata>note</statusdata> or <ooc>note</ooc>.</thinking>\n\nHer hand was still on the practice-room handle.";
    let mut vars = HashMap::new();
    vars.insert("toggle_thought_display".into(), "1".into());
    vars.insert("toggle_state_tracker".into(), "0".into());

    // 1) Rust display compat helper shields <thinking> before <statusdata> / <ooc>
    let compat_out = apply_leave_preset_display_compat(sample, &vars);
    assert!(compat_out.contains("<details class=\"leave-thought-box\"><summary>💭 생각의 사슬</summary><div class=\"leave-thought-body\">"));
    assert!(compat_out.contains("</div></details>Her hand was still on the practice-room handle."));
    assert!(!compat_out.contains("leave-hud-card"));
    assert!(!compat_out.contains("leave-ooc-card"));

    // 2) Bundled Leave_RisuAI_Preset.risup editdisplay regex scripts do NOT swallow </Thoughts> or prose
    let risup_path =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../prompt/Leave_RisuAI_Preset.risup");
    let raw = std::fs::read(&risup_path).expect("Leave_RisuAI_Preset.risup must exist");
    let decoded = decode_risup_preset(&raw).expect("decode Leave .risup");
    let scripts: Vec<Value> = decoded
        .get("regex")
        .and_then(Value::as_array)
        .cloned()
        .expect("regex array");

    let mut cbs_ctx = CbsContext::default();
    cbs_ctx
        .global_vars
        .insert("toggle_thought_display".into(), "1".into());
    cbs_ctx
        .global_vars
        .insert("toggle_state_tracker".into(), "0".into());

    let preset_out = run_regex_scripts("editdisplay", sample, &scripts, |s| {
        eval_preset_cbs(s, &mut cbs_ctx)
    });
    assert!(
        preset_out.contains("</Thoughts>\n\nHer hand was still on the practice-room handle."),
        "Prose must remain outside </Thoughts>: {preset_out}"
    );
    assert!(
        !preset_out.contains("<details "),
        "Inline <statusdata> mention inside <Thoughts> must not render a HUD card: {preset_out}"
    );

    // 3) Valid post-prose <statusdata> (closed and truncated EOF) still renders as HUD card after </Thoughts>
    let with_hud = "<thinking>There's `<statusdata>` in reasoning.</thinking>\n\nProse line.\n\n<statusdata>\n📖 Leave HUD · Day 1\n• On-Scene: Alice";
    let hud_out = run_regex_scripts("editdisplay", with_hud, &scripts, |s| {
        eval_preset_cbs(s, &mut cbs_ctx)
    });
    assert!(
        hud_out.contains("</Thoughts>\n\nProse line."),
        "Prose before HUD must stay outside </Thoughts>: {hud_out}"
    );
    assert!(
        hud_out.contains("📖 Leave HUD · Day 1</summary>"),
        "Trailing truncated EOF <statusdata> must still render as HUD card: {hud_out}"
    );
}

#[test]
fn leave_bianca_aside_renders_as_card_and_is_stripped_from_requests() {
    use risumote_core::risup::decode_risup_preset;
    use risumote_prompt::cbs::{eval_preset_cbs, CbsContext};
    use std::path::PathBuf;

    let reply = "Alice set down her cup.\n\n<bianca-aside>\nAn empty cup is a full cup that has <stopped> pretending.\n</bianca-aside>\n\nThe rain stopped.";

    // 1) Rust display fallback renders an escaped margin-note card between the paragraphs.
    let compat = apply_leave_preset_display_compat(reply, &HashMap::new());
    assert!(
        compat.contains("<div class=\"leave-aside-card\""),
        "{compat}"
    );
    assert!(compat.contains("🪶 비앙카 · 막간 독백"));
    assert!(compat.contains("has &lt;stopped&gt; pretending."));
    assert!(compat.starts_with("Alice set down her cup.\n\n<div"));
    assert!(compat.ends_with("</div></div>\n\nThe rain stopped."));

    // 2) The bundled preset's own regexes: editdisplay renders the card, editprocess drops
    //    the aside from history but never rewrites the preset's instruction text.
    let risup_path =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../prompt/Leave_RisuAI_Preset.risup");
    let raw = std::fs::read(&risup_path).expect("Leave_RisuAI_Preset.risup must exist");
    let decoded = decode_risup_preset(&raw).expect("decode Leave .risup");
    let scripts: Vec<Value> = decoded
        .get("regex")
        .and_then(Value::as_array)
        .cloned()
        .expect("regex array");
    let mut cbs_ctx = CbsContext::default();
    let shown = run_regex_scripts("editdisplay", reply, &scripts, |s| {
        eval_preset_cbs(s, &mut cbs_ctx)
    });
    assert!(shown.contains("<div class=\"leave-aside-card\""), "{shown}");
    assert!(shown.contains("The rain stopped."));

    let plain = reply.replace("<stopped>", "stopped");
    let sent = run_regex_scripts("editprocess", &plain, &scripts, |s| {
        eval_preset_cbs(s, &mut cbs_ctx)
    });
    assert_eq!(sent, "Alice set down her cup.\n\nThe rain stopped.");

    for block in decoded
        .get("promptTemplate")
        .and_then(Value::as_array)
        .expect("promptTemplate")
    {
        let Some(text) = block.get("text").and_then(Value::as_str) else {
            continue;
        };
        let after = run_regex_scripts("editprocess", text, &scripts, |s| {
            eval_preset_cbs(s, &mut cbs_ctx)
        });
        assert_eq!(
            after,
            text,
            "editprocess must not rewrite preset block {:?}",
            block.get("name")
        );
    }
}

#[test]
fn leave_bianca_aside_display_toggle_shows_collapses_or_hides() {
    use risumote_core::risup::decode_risup_preset;
    use risumote_prompt::cbs::{eval_preset_cbs, CbsContext};
    use std::path::PathBuf;

    let reply = "Alice set down her cup.\n\n<bianca-aside>\nAn empty cup is a full cup that has stopped pretending.\n</bianca-aside>\n\nThe rain stopped.";
    let risup_path =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../prompt/Leave_RisuAI_Preset.risup");
    let raw = std::fs::read(&risup_path).expect("Leave_RisuAI_Preset.risup must exist");
    let decoded = decode_risup_preset(&raw).expect("decode Leave .risup");
    let scripts: Vec<Value> = decoded
        .get("regex")
        .and_then(Value::as_array)
        .cloned()
        .expect("regex array");
    assert!(decoded
        .get("templateDefaultVariables")
        .and_then(Value::as_str)
        .is_some_and(|s| s.contains("toggle_bianca_aside_display=0")));

    for mode in [None, Some("0"), Some("1"), Some("2")] {
        let mut vars = HashMap::new();
        let mut cbs_ctx = CbsContext::default();
        if let Some(m) = mode {
            vars.insert("toggle_bianca_aside_display".to_string(), m.to_string());
            cbs_ctx
                .global_vars
                .insert("toggle_bianca_aside_display".into(), m.into());
        }
        let preset_out = run_regex_scripts("editdisplay", reply, &scripts, |s| {
            eval_preset_cbs(s, &mut cbs_ctx)
        });
        let compat_out = apply_leave_preset_display_compat(reply, &vars);
        for (label, out) in [("preset", &preset_out), ("compat", &compat_out)] {
            assert!(
                !out.contains("<bianca-aside"),
                "{label} {mode:?}: raw tag left: {out}"
            );
            assert!(
                out.starts_with("Alice set down her cup."),
                "{label} {mode:?}: {out}"
            );
            assert!(
                out.ends_with("The rain stopped."),
                "{label} {mode:?}: {out}"
            );
            match mode {
                Some("2") => {
                    assert!(!out.contains("stopped pretending"), "{label} hidden: {out}");
                    assert!(!out.contains("leave-aside-card"), "{label} hidden: {out}");
                    assert_eq!(out, "Alice set down her cup.\n\nThe rain stopped.");
                }
                Some("1") => {
                    assert!(
                        out.contains("<details class=\"leave-aside-card\""),
                        "{label}: {out}"
                    );
                    assert!(out.contains("(눌러서 펼치기)</summary>"), "{label}: {out}");
                    assert!(out.contains("stopped pretending."), "{label}: {out}");
                }
                _ => {
                    assert!(
                        out.contains("<div class=\"leave-aside-card\""),
                        "{label}: {out}"
                    );
                    assert!(!out.contains("<details"), "{label}: {out}");
                    assert!(out.contains("stopped pretending."), "{label}: {out}");
                }
            }
        }
    }
}

#[test]
fn leave_display_handles_quoted_inner_close_nested_orphan_unclosed_and_reasoning_tags() {
    let mut hidden_vars = HashMap::new();
    hidden_vars.insert("toggle_thought_display".into(), "0".into());
    let mut shown_vars = HashMap::new();
    shown_vars.insert("toggle_thought_display".into(), "1".into());

    // 1. Inner / quoted </Thoughts> inside <Thoughts>...</Thoughts> must not expose remaining reasoning
    let inner_close = "<Thoughts>Step 1.\nRemember to close </Thoughts> before prose.\nStep 2.</Thoughts>\n\nVisible prose.";
    assert_eq!(
        apply_leave_preset_display_compat(inner_close, &hidden_vars),
        "Visible prose."
    );
    let inner_shown = apply_leave_preset_display_compat(inner_close, &shown_vars);
    assert!(inner_shown.starts_with("<details class=\"leave-thought-box\">"));
    assert!(inner_shown.contains("Step 2."));
    assert!(inner_shown.ends_with("</details>Visible prose."));

    // 2. Lone quoted <Thoughts> inside <Thoughts>...</Thoughts> must not swallow following prose
    let lone_open = "<Thoughts>Note: never emit <Thoughts> twice.</Thoughts>\n\nVisible prose.";
    assert_eq!(
        apply_leave_preset_display_compat(lone_open, &hidden_vars),
        "Visible prose."
    );

    // 3. Properly nested <Thoughts>...<Thoughts>...</Thoughts>...</Thoughts>
    let nested = "<Thoughts>Outer <Thoughts>Inner</Thoughts> Tail</Thoughts>\n\nVisible prose.";
    assert_eq!(
        apply_leave_preset_display_compat(nested, &hidden_vars),
        "Visible prose."
    );
    let nested_shown = apply_leave_preset_display_compat(nested, &shown_vars);
    assert!(nested_shown.contains("Outer &lt;Thoughts&gt;Inner&lt;/Thoughts&gt; Tail"));
    assert!(nested_shown.ends_with("</details>Visible prose."));

    // 4. Two separate thought blocks keep prose between them intact
    let two_blocks = "<Thoughts>A</Thoughts>\n\nProse 1.\n\n<Thoughts>B</Thoughts>\n\nProse 2.";
    assert_eq!(
        apply_leave_preset_display_compat(two_blocks, &hidden_vars),
        "Prose 1.\n\nProse 2."
    );

    // 5. Orphan leading closing tag (missing opening tag)
    let orphan =
        "Clock: 21:21 + ~5 min = 21:26.\nLet me write the prose.\n</Thoughts>\n\nVisible prose.";
    assert_eq!(
        apply_leave_preset_display_compat(orphan, &hidden_vars),
        "Visible prose."
    );
    let orphan_shown = apply_leave_preset_display_compat(orphan, &shown_vars);
    assert!(orphan_shown.contains("Clock: 21:21"));
    assert!(orphan_shown.ends_with("</details>Visible prose."));

    // 6. Unclosed <Thoughts> to EOF
    let unclosed = "<Thoughts>\nClock: 21:21 + ~5 min = 21:26.\nLet me write the prose.";
    assert_eq!(
        apply_leave_preset_display_compat(unclosed, &hidden_vars),
        ""
    );
    let unclosed_shown = apply_leave_preset_display_compat(unclosed, &shown_vars);
    assert!(unclosed_shown.starts_with("<details class=\"leave-thought-box\">"));
    assert!(unclosed_shown.contains("Clock: 21:21"));

    // 7. <reasoning> and <thought> variants
    let variants = "<reasoning>R1</reasoning>\n\n<thought>T1</thought>\n\nFinal line.";
    assert_eq!(
        apply_leave_preset_display_compat(variants, &hidden_vars),
        "Final line."
    );
}
