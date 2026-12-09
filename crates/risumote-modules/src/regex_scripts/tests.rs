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
