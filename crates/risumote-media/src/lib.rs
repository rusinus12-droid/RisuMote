// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! RisuMote image generation and TTS providers (Phase 5).

pub mod image_gen;
pub mod tts_config;
pub mod tts_parser;
pub mod tts_provider;

pub use image_gen::{
    build_fallback_inlay_entry, build_single_file_zip, default_image_gen_config,
    detect_image_mime_from_bytes, extract_first_image_from_zip, generate_image_bytes,
    map_pc_db_config_to_image_gen, normalize_image_gen_config, sanitize_image_gen_for_client,
    GeneratedImage, ImageDimensions,
};
pub use tts_config::{
    build_tts_bot_key, build_tts_bot_key_str, build_tts_chat_key, builtin_voices_for_group,
    default_tts_config, normalize_tts_config, normalize_tts_endpoint_url, normalize_voice_group,
    normalize_voice_profiles, resolve_tts_speech_model_spec, sanitize_tts_for_client,
    tts_endpoint_presets, tts_provider_meta, SpeechModelSpec,
};
pub use tts_parser::{
    analyze_tts_segments, build_bot_cast_analysis_messages, clean_text_for_tts,
    get_effective_tts_characters, merge_character_speech_profiles,
    parse_bot_cast_analysis_response, parse_segments_rule_based, resolve_segment_voice,
    AnalyzeSegmentsInput, AnalyzeSegmentsOutput, MergeProfilesResult, ResolvedVoice,
    RuleParseOptions,
};
pub use tts_provider::{
    build_tts_script_key, hydrate_saved_script_segments, list_tts_models,
    normalize_saved_tts_script_record, normalize_tts_script_segment, parse_fish_references_payload,
    scan_local_tts_servers, SynthesizeOptions, SynthesizedAudio, TestTtsOptions, TtsProvider,
    TtsScriptStore, TTS_SCRIPTS_FILE,
};
