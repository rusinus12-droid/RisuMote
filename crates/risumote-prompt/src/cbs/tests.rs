// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
use super::*;
use serde_json::json;

#[test]
fn parses_toggles_and_default_variables() {
    let vars = parse_preset_default_toggles(
        "=group General\nwriting_mode=Mode=select\nauthor_note=Note=text\n=divider",
        "# comment\nwriting_mode=1\nnsfw_mode=2",
    );
    assert_eq!(
        vars.get("toggle_writing_mode").map(String::as_str),
        Some("1")
    );
    assert_eq!(vars.get("writing_mode").map(String::as_str), Some("1"));
    assert_eq!(vars.get("toggle_author_note").map(String::as_str), Some(""));
    assert_eq!(vars.get("toggle_nsfw_mode").map(String::as_str), Some("2"));
}

#[test]
fn evaluates_when_if_each_func_and_math() {
    let mut ctx = CbsContext {
        char_name: "Alice".to_string(),
        persona_name: "Bob".to_string(),
        chat_list: vec![
            CbsChatItem {
                role: "user".into(),
                content: "hi".into(),
                memo: None,
            },
            CbsChatItem {
                role: "char".into(),
                content: "hello".into(),
                memo: None,
            },
        ],
        ..Default::default()
    };
    ctx.global_vars
        .insert("toggle_mode".to_string(), "1".to_string());
    ctx.chat_vars
        .insert("affection".to_string(), "5".to_string());

    let tpl = concat!(
        "{{#func greet}}Hi {{arg::1}} from {{char}}{{/func}}",
        "{{#when::toggle::mode::is::1}}ON{{#if {{? {{getvar::affection}} >= 5 }}}}!{{:else}}?{{/if}}{{/when}}",
        " {{#each {{array::x::y}} it}}[{{slot::it}}]{{/each}}",
        " {{call::greet::{{user}}}}",
        " {{addvar::affection::3}}{{getvar::affection}}",
    );
    let out = eval_preset_cbs(tpl, &mut ctx);
    assert_eq!(out, "ON! [x][y] Hi Bob from Alice 8");
}

#[test]
fn preserves_asset_macros_and_utf8_substr() {
    let mut ctx = CbsContext::default();
    ctx.chat_vars.insert("pose".into(), "미소".into());
    let out = eval_preset_cbs(
        "{{img::{{getvar::pose}}.png}}|{{substr::가나다라마::1::3}}|{{slice::가나다::-2}}",
        &mut ctx,
    );
    assert_eq!(out, "{{img::미소.png}}|나다|나다");
}

#[test]
fn slice_chat_range_handles_negative_and_end() {
    let items = [0, 1, 2, 3, 4];
    assert_eq!(slice_chat_range(&items, &json!(-2), &json!("end")), &[3, 4]);
    assert_eq!(slice_chat_range(&items, &json!(1), &json!(-1)), &[1, 2, 3]);
}

#[test]
fn expr_parser_handles_unquoted_korean_without_panicking() {
    let mut ctx = CbsContext::default();
    let out = eval_preset_cbs(
        "{{? 활성 == 1}}|{{? 가나다 and 1}}|{{calc::한글}}",
        &mut ctx,
    );
    assert_eq!(out, "0|0|0");
}
