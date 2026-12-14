// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! RisuMote CBS evaluator, Lorebook scanner, OOC processor, guards, and Direct Chat prompt builder (Phase 3A).

pub mod builder;
pub mod cbs;
pub mod guards;
pub mod lorebook;
pub mod ooc;
pub mod types;

pub use builder::{
    build_direct_prompt_messages, build_standalone_ooc_prompt_messages,
    get_lore_char_key_from_snap, is_leave_preset_id, resolve_effective_intimate_asset_mode,
    resolve_effective_toggle_vars, resolve_effective_writing_rp_mode,
    select_source_history_for_turn, sync_snap_vars_from_chat_obj, LEAVE_PRESET_ID,
    LEGACY_LEAVE_PRESET_IDS,
};
pub use cbs::{
    clean_preset_prompt_text, eval_cbs_when_condition, eval_preset_cbs, eval_simple_cbs_expr,
    is_cbs_truthy, normalize_toggle_json_into, normalize_toggle_map_into,
    parse_preset_default_toggles, slice_chat_range, CbsChatItem, CbsContext,
};
pub use guards::{
    append_two_pass_polish_directive, audit_draft_secret_knowledge_leaks,
    audit_draft_with_deterministic_guards, build_pattern_guard_from_history,
    build_two_pass_draft_messages, build_two_pass_foreign_leak_repair_messages,
    detect_foreign_language_leaks_in_korean_prose, detect_leave_model_adapter_code,
    detect_narrator_diagnostic_formula, extract_terminal_scene_tail,
    has_active_status_data_contract, infer_inline_story_tag_names_from_prompt,
    is_leave_prose_polish_disabled, is_narrative_meta_planning_response,
    isolate_araya_scene_entities, lookup_asset_token_with_fallback,
    neutralize_rp_agency_clauses_for_novel_mode, normalize_after_request_counter_spacing,
    normalize_chat_obj_messages_for_history, normalize_korean_entity_particles,
    normalize_post_chat_bot_injections, preset_defines_toggle, preset_supports_native_ooc_toggle,
    prune_stale_araya_pending_hooks, reconcile_leave_hayaku_footer_contract,
    redact_visible_secret_markup, repair_korean_narrative_spacing,
    restore_sliding_stripped_assistant_tags, sanitize_araya_openai_messages,
    sanitize_assistant_output, sanitize_assistant_output_with_entities,
    select_cache_friendly_history, strip_leading_dialogue_shadow, strip_visible_reasoning_leak,
    DeterministicAuditOptions,
};
pub use lorebook::{
    evaluate_lorebook_entries, expand_identity_cbs, is_dynamic_lore_content, is_module_lore_entry,
    matches_lore_keys, parse_lore_decorators, strip_aux_blocks_for_lore_scan,
    EvaluateLorebookParams, EvaluatedLoreItem, LoreBuckets, LoreDecorators, LoreEntry,
    LoreForceState,
};
pub use ooc::{
    build_ooc_auto_title, dedupe_trailing_status_lines,
    dedupe_trailing_status_lines_with_inline_tags, extract_legacy_ooc_turns,
    extract_ooc_inner_text, filter_ooc_turns_from_history, format_recent_ooc_thread_block,
    format_selected_ooc_context_block, is_ooc_assistant_message, is_ooc_mode_active_from_vars,
    normalize_leave_hud_labels, strip_aux_blocks_from_prose, strip_bianca_aside_blocks,
    strip_ooc_blocks_from_text, strip_reasoning_tags_from_history,
    strip_thoughts_and_reasoning_blocks, unwrap_bianca_aside_tags, ChatHistoryMessage,
    OocThreadEntry,
};
pub use types::{
    CharContext, CustomToggleBlock, DepthPrompt, DirectPromptInput, DraftAuditIssue,
    DraftAuditResult, ForeignLanguageLeaks, ManualPresetToggle, PatternGuardResult, PresetData,
    PresetTemplateItem, PromptMessage, PromptSnapshot, ShadowSanitizeResult, StandaloneOocInput,
    TwoPassDraftInput,
};
