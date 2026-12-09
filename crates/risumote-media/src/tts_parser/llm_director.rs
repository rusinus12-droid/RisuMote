// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt

use std::collections::HashSet;
use std::sync::OnceLock;

use regress::Regex;
use risumote_core::util::now_ms;
use serde_json::{json, Value};

use super::clean_and_rules::{is_speakable_text, split_long_text_chunks, strip_thought_markers};
use crate::tts_config::{
    clamp_chars, normalize_character_voice, normalize_gender, normalize_kind,
    normalize_speech_tags_by_model, normalize_tts_config, resolve_tts_speech_model_spec,
    sanitize_model_tone_tag, val_str, SpeechModelSpec, VALID_SPEECH_MODEL_SPEC_IDS,
};

const DIRECTOR_DESC_MAX_CHARS: usize = 700;
const DIRECTOR_LORE_MAX_CHARS: usize = 700;
const SEGMENT_INSTR_MAX_CHARS: usize = 260;
const CAST_ANALYSIS_MAX_VOICES: usize = 60;
const CAST_ANALYSIS_MAX_CHARS: usize = 12;
const CAST_DESC_MAX_CHARS: usize = 2500;
const CAST_LORE_MAX_CHARS: usize = 3200;
const CAST_FIRST_MSG_MAX_CHARS: usize = 1000;
const CAST_NOTE_MAX_CHARS: usize = 600;
const CAST_RECENT_DIALOGUE_MAX_CHARS: usize = 2200;

fn re_json_fence() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::with_flags(r"```(?:json)?\s*([\s\S]*?)```", "i").expect("re"))
}

fn re_strip_leading_tag() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::with_flags(r"^(?:\[[^\]]{1,40}\]|\([^)]{1,40}\))\s*", "").expect("re"))
}

fn format_saved_profile_hint(c: &Value, model_spec: &SpeechModelSpec) -> String {
    let name = c.get("name").and_then(Value::as_str).unwrap_or("");
    let gender = c.get("gender").and_then(Value::as_str).unwrap_or("neutral");
    let alias_list: Vec<&str> = c
        .get("aliases")
        .and_then(Value::as_array)
        .map(|arr| arr.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    let alias_part = if alias_list.is_empty() {
        String::new()
    } else {
        format!(" (aliases: {})", alias_list.join(", "))
    };
    let mut bits = vec![format!("- {name}{alias_part} [gender: {gender}]")];
    if let Some(p) = c
        .get("personality")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
    {
        bits.push(format!("personality: {p}"));
    }
    if let Some(s) = c
        .get("speechStyle")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
    {
        bits.push(format!("speechStyle: {s}"));
    }
    let model_tags = c
        .get("speechTagsByModel")
        .and_then(|m| m.get(model_spec.id));
    if model_spec.delivery_mode == "instruction" {
        let d_instr = model_tags
            .and_then(|m| m.get("dialogueInstruction"))
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .or_else(|| c.get("dialogueInstruction").and_then(Value::as_str))
            .unwrap_or("");
        let t_instr = model_tags
            .and_then(|m| m.get("thoughtInstruction"))
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .or_else(|| c.get("thoughtInstruction").and_then(Value::as_str))
            .unwrap_or("");
        if !d_instr.is_empty() {
            bits.push(format!("dialogueInstruction: {d_instr}"));
        }
        if !t_instr.is_empty() {
            bits.push(format!("thoughtInstruction: {t_instr}"));
        }
    } else {
        let d_tag = model_tags
            .and_then(|m| m.get("dialogueTag"))
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .or_else(|| c.get("dialogueToneTag").and_then(Value::as_str))
            .unwrap_or("");
        let t_tag = model_tags
            .and_then(|m| m.get("thoughtTag"))
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .or_else(|| c.get("thoughtToneTag").and_then(Value::as_str))
            .unwrap_or("");
        if !d_tag.is_empty() {
            bits.push(format!("dialogueTag: {d_tag}"));
        }
        if !t_tag.is_empty() {
            bits.push(format!("thoughtTag: {t_tag}"));
        }
    }
    bits.join(" | ")
}

pub struct DirectorPromptOptions<'a> {
    pub role: &'a str,
    pub char_name: &'a str,
    pub persona_name: &'a str,
    pub characters: &'a [Value],
    pub model_spec: &'a SpeechModelSpec,
    pub bot_context: Option<&'a Value>,
}

pub fn build_script_director_messages(
    clean_text: &str,
    opts: &DirectorPromptOptions<'_>,
) -> Vec<Value> {
    let cast_lines: Vec<String> = opts
        .characters
        .iter()
        .filter(|c| {
            c.get("name")
                .and_then(Value::as_str)
                .is_some_and(|s| !s.is_empty())
        })
        .map(|c| format_saved_profile_hint(c, opts.model_spec))
        .collect();
    let cast_hint = if cast_lines.is_empty() {
        "Saved Bot Character Speech Profiles: (none saved yet — analyze speakers from text/context and emit characterProfiles)".to_string()
    } else {
        format!(
            "Saved Bot Character Speech Profiles:\n{}",
            cast_lines.join("\n")
        )
    };

    let mut ctx_bits = Vec::new();
    if let Some(bc) = opts.bot_context {
        if let Some(desc) = bc
            .get("desc")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            ctx_bits.push(format!(
                "Character Sheet Summary:\n{}",
                clamp_chars(desc, DIRECTOR_DESC_MAX_CHARS)
            ));
        }
        if let Some(lore) = bc
            .get("loreSummary")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            ctx_bits.push(format!(
                "World/Cast Notes:\n{}",
                clamp_chars(lore, DIRECTOR_LORE_MAX_CHARS)
            ));
        }
    }
    let bot_ctx_block = if ctx_bits.is_empty() {
        String::new()
    } else {
        format!("{}\n\n", ctx_bits.join("\n\n"))
    };

    let rec_hint = if opts.model_spec.recommended_tags.is_empty() {
        String::new()
    } else {
        format!(
            "Recommended tags for {}: {}",
            opts.model_spec.id,
            opts.model_spec.recommended_tags.join(", ")
        )
    };
    let is_user = opts.role.trim().eq_ignore_ascii_case("user");
    let fallback_sp = if is_user {
        opts.persona_name
    } else {
        opts.char_name
    };

    let mut sys_lines = vec![
        "You are an advanced TTS Script Director & Character Voice Profiler for a roleplay/novel reader.".to_string(),
        "Analyze each speaking character's personality, temperament, speech habits, and situational emotion, then split the input message into ordered voice-acting segments.".to_string(),
        format!("Active Speech Model: {}", opts.model_spec.label),
        format!("Model Tag Specification: {}", opts.model_spec.llm_guide),
    ];
    if !rec_hint.is_empty() {
        sys_lines.push(rec_hint);
    }
    sys_lines.extend([
        "Output ONLY valid JSON matching:".to_string(),
        "{\"characterProfiles\":[{\"name\":\"string\",\"aliases\":[\"string\"],\"gender\":\"female\"|\"male\"|\"neutral\",\"personality\":\"short personality traits\",\"speechStyle\":\"voice cadence & speaking style\",\"dialogueTag\":\"model-appropriate default dialogue cue\",\"thoughtTag\":\"model-appropriate default inner-thought cue\",\"dialogueInstruction\":\"voice acting direction for dialogue\",\"thoughtInstruction\":\"voice acting direction for inner thought\"}],\"segments\":[{\"kind\":\"narration\"|\"dialogue\"|\"thought\",\"speaker\":\"string\",\"gender\":\"female\"|\"male\"|\"neutral\",\"tone\":\"string\",\"instruction\":\"string\",\"text\":\"string\"}]}".to_string(),
        "Rules:".to_string(),
        "1. Preserve the exact original text in chronological order without summarizing, translating, or dropping words.".to_string(),
        "2. Strip surrounding quotation marks (\"\", “”, 「」, '', ‘’, 『』, **) AND strip any inline [tag] or (tag) markers from `text`.".to_string(),
        "3. Classify `kind` strictly:".to_string(),
        "   - \"dialogue\": spoken lines aloud (\"...\", “...”, 「...」)".to_string(),
        "   - \"thought\": silent inner thoughts/monologue ('...', ‘...’, 『...』, *...*, or clear internal thoughts)".to_string(),
        "   - \"narration\": descriptive prose and action beats".to_string(),
        format!("4. Set `speaker` to \"Narrator\" for narration. For dialogue/thought, match the exact Saved Bot Character Speech Profile `name` when speaking, otherwise infer the true character name (fallback: \"{fallback_sp}\"). Never use \"Narrator\" as a character."),
        "5. Set `gender` to \"female\", \"male\", or \"neutral\" consistently with the character's profile and context.".to_string(),
        "6. Tailor `tone` and `instruction` for each segment to BOTH the character's underlying personality AND the line's momentary emotion, strictly following the Active Speech Model specification above.".to_string(),
        "7. In `characterProfiles`, include every distinct speaking character (excluding \"Narrator\") who speaks/thinks in the message, with concise `personality`, `speechStyle`, and model-appropriate default speech tags/instructions so their profile can be saved for this bot.".to_string(),
        "8. Do NOT output markdown fences or any commentary outside the JSON object.".to_string(),
    ]);

    let role_line = if is_user {
        format!("Message Role: user ({})", opts.persona_name)
    } else {
        format!("Message Role: assistant ({})", opts.char_name)
    };
    let user_prompt =
        format!("{role_line}\n\n{cast_hint}\n\n{bot_ctx_block}Input Text:\n{clean_text}");

    vec![
        json!({ "role": "system", "content": sys_lines.join("\n") }),
        json!({ "role": "user", "content": user_prompt }),
    ]
}

pub fn extract_json_payload(raw_output: &str) -> Result<Value, String> {
    let mut s = raw_output.trim().to_string();
    if s.is_empty() {
        return Err("LLM 대본 분석 응답이 비어 있습니다.".to_string());
    }
    let re_fence = re_json_fence();
    if let Some(m) = re_fence.find(&s) {
        if let Some(inner) = m.group(1).and_then(|r| s.get(r)) {
            s = inner.trim().to_string();
        }
    }
    if let Ok(v) = serde_json::from_str::<Value>(&s) {
        return Ok(v);
    }
    if let (Some(fo), Some(lo)) = (s.find('{'), s.rfind('}')) {
        if lo > fo {
            if let Ok(v) = serde_json::from_str::<Value>(&s[fo..=lo]) {
                return Ok(v);
            }
        }
    }
    if let (Some(fa), Some(la)) = (s.find('['), s.rfind(']')) {
        if la > fa {
            if let Ok(v) = serde_json::from_str::<Value>(&s[fa..=la]) {
                return Ok(v);
            }
        }
    }
    Err("LLM 대본 분석 JSON 파싱에 실패했습니다.".to_string())
}

pub(super) fn normalize_model_character_profile_draft(
    raw: &Value,
    model_spec: Option<&SpeechModelSpec>,
    idx: usize,
) -> Option<Value> {
    let obj = raw.as_object()?;
    let name = val_str(obj.get("name")).trim().to_string();
    if name.is_empty() || name.eq_ignore_ascii_case("narrator") {
        return None;
    }
    let spec_id = model_spec
        .map(|s| s.id)
        .filter(|id| VALID_SPEECH_MODEL_SPEC_IDS.contains(id))
        .unwrap_or("fish_s2");
    let d_tag_raw = val_str(
        obj.get("dialogueTag")
            .or_else(|| obj.get("dialogueToneTag")),
    );
    let t_tag_raw = val_str(obj.get("thoughtTag").or_else(|| obj.get("thoughtToneTag")));
    let is_inline = model_spec.is_some_and(|s| s.delivery_mode == "inline_tag");
    let d_tag = if is_inline {
        sanitize_model_tone_tag(&d_tag_raw, model_spec)
    } else {
        clamp_chars(d_tag_raw.trim(), 60)
    };
    let t_tag = if is_inline {
        sanitize_model_tone_tag(&t_tag_raw, model_spec)
    } else {
        clamp_chars(t_tag_raw.trim(), 60)
    };
    let d_instr = clamp_chars(
        val_str(obj.get("dialogueInstruction")).trim(),
        SEGMENT_INSTR_MAX_CHARS,
    );
    let t_instr = clamp_chars(
        val_str(obj.get("thoughtInstruction")).trim(),
        SEGMENT_INSTR_MAX_CHARS,
    );

    let mut speech_tags_by_model = normalize_speech_tags_by_model(obj.get("speechTagsByModel"))
        .as_object()
        .cloned()
        .unwrap_or_default();
    if !d_tag.is_empty() || !t_tag.is_empty() || !d_instr.is_empty() || !t_instr.is_empty() {
        let eff_t = if t_tag.is_empty() && is_inline {
            "whispering".to_string()
        } else {
            t_tag.clone()
        };
        speech_tags_by_model.insert(
            spec_id.to_string(),
            json!({
                "dialogueTag": d_tag,
                "thoughtTag": eff_t,
                "dialogueInstruction": d_instr,
                "thoughtInstruction": t_instr,
            }),
        );
    }

    let now_ms = now_ms();
    let id = {
        let s = val_str(obj.get("id")).trim().to_string();
        if s.is_empty() {
            format!("tts-char-{now_ms}-{}", idx + 1)
        } else {
            s
        }
    };
    let voice_id = val_str(obj.get("voiceId")).trim().to_string();
    let voice_group = {
        let vg = val_str(obj.get("voiceGroup"));
        if !vg.is_empty() {
            vg
        } else if !voice_id.is_empty() {
            model_spec.map(|s| s.voice_group).unwrap_or("").to_string()
        } else {
            String::new()
        }
    };

    normalize_character_voice(
        &json!({
            "id": id,
            "name": name,
            "aliases": obj.get("aliases").cloned().unwrap_or(Value::Array(Vec::new())),
            "gender": obj.get("gender").cloned().unwrap_or_else(|| json!("neutral")),
            "voiceGroup": voice_group,
            "voiceId": voice_id,
            "personality": obj.get("personality").cloned().unwrap_or_else(|| json!("")),
            "speechStyle": obj.get("speechStyle").cloned().unwrap_or_else(|| json!("")),
            "dialogueToneTag": d_tag,
            "thoughtToneTag": if t_tag.is_empty() { "whispering" } else { t_tag.as_str() },
            "dialogueInstruction": d_instr,
            "thoughtInstruction": t_instr,
            "speechTagsByModel": Value::Object(speech_tags_by_model),
            "speed": obj.get("speed").cloned().unwrap_or_else(|| json!(1.0)),
            "thoughtSpeed": obj.get("thoughtSpeed").cloned().unwrap_or_else(|| json!(0.94)),
            "autoGenerated": true,
            "updatedAt": now_ms,
        }),
        idx,
    )
}

#[derive(Debug, Clone)]
pub struct ScriptDirectorResult {
    pub segments: Vec<Value>,
    pub character_profiles: Vec<Value>,
}

pub fn parse_script_director_result(
    raw_output: &str,
    fallback_speaker: &str,
    max_chunk_chars: usize,
    model_spec: Option<&SpeechModelSpec>,
) -> Result<ScriptDirectorResult, String> {
    let parsed = extract_json_payload(raw_output)?;
    let list = if let Some(arr) = parsed.as_array() {
        arr.clone()
    } else if let Some(arr) = parsed.get("segments").and_then(Value::as_array) {
        arr.clone()
    } else {
        return Err("LLM 대본 분석 결과에 segments 배열이 없습니다.".to_string());
    };
    if list.is_empty() {
        return Err("LLM 대본 분석 결과에 segments 배열이 없습니다.".to_string());
    }

    let re_strip_leading_tag = re_strip_leading_tag();
    let is_instr_mode = model_spec.is_some_and(|s| s.delivery_mode == "instruction");

    let mut segments = Vec::new();
    for item in &list {
        let Some(obj) = item.as_object() else {
            continue;
        };
        let kind = normalize_kind(&val_str(obj.get("kind")));
        let gender = if kind == "narration" {
            "neutral"
        } else {
            normalize_gender(&val_str(obj.get("gender")))
        };
        let speaker = if kind == "narration" {
            "Narrator".to_string()
        } else {
            let sp = val_str(obj.get("speaker")).trim().to_string();
            if sp.is_empty() {
                fallback_speaker.to_string()
            } else {
                sp
            }
        };
        let raw_tone = val_str(obj.get("tone").or_else(|| obj.get("speechTag")));
        let tone = if model_spec.is_some() {
            sanitize_model_tone_tag(&raw_tone, model_spec)
        } else {
            raw_tone
                .trim()
                .trim_start_matches(['[', '('])
                .trim_end_matches([']', ')'])
                .to_string()
        };
        let instruction = clamp_chars(
            val_str(
                obj.get("instruction")
                    .or_else(|| obj.get("actingDirection")),
            )
            .trim(),
            SEGMENT_INSTR_MAX_CHARS,
        );
        let mut text = strip_thought_markers(&val_str(obj.get("text")))
            .trim()
            .to_string();
        if is_instr_mode {
            if let Some(m) = re_strip_leading_tag.find(&text) {
                if m.start() == 0 {
                    text = text[m.end()..].trim().to_string();
                }
            }
        }
        if !is_speakable_text(&text) {
            continue;
        }
        for chunk in split_long_text_chunks(&text, max_chunk_chars) {
            if !is_speakable_text(&chunk) {
                continue;
            }
            segments.push(json!({
                "kind": kind,
                "speaker": speaker,
                "gender": gender,
                "tone": tone,
                "instruction": instruction,
                "text": chunk,
            }));
        }
    }

    if segments.is_empty() {
        return Err("LLM 대본 분석에서 유효한 발화 구간을 찾지 못했습니다.".to_string());
    }

    let raw_profiles = parsed
        .get("characterProfiles")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let character_profiles = raw_profiles
        .iter()
        .enumerate()
        .filter_map(|(i, p)| normalize_model_character_profile_draft(p, model_spec, i))
        .collect();

    Ok(ScriptDirectorResult {
        segments,
        character_profiles,
    })
}

pub fn build_bot_cast_analysis_messages(
    bot_context: &Value,
    existing_characters: &[Value],
    tts_cfg: &Value,
    available_voices: &[Value],
) -> Vec<Value> {
    let cfg = normalize_tts_config(tts_cfg);
    let spec = resolve_tts_speech_model_spec(&cfg);
    let bot_name = bot_context
        .get("botName")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("Character");

    let voice_lines: Vec<String> = available_voices
        .iter()
        .filter(|v| {
            v.get("id")
                .and_then(Value::as_str)
                .is_some_and(|s| !s.is_empty())
        })
        .take(CAST_ANALYSIS_MAX_VOICES)
        .map(|v| {
            let id = v.get("id").and_then(Value::as_str).unwrap_or("");
            let label = v
                .get("label")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .unwrap_or(id);
            let gen =
                normalize_gender(v.get("gender").and_then(Value::as_str).unwrap_or("neutral"));
            format!("- {id} ({label}, gender: {gen})")
        })
        .collect();

    let existing_lines: Vec<String> = existing_characters
        .iter()
        .filter(|c| {
            c.get("name")
                .and_then(Value::as_str)
                .is_some_and(|s| !s.is_empty())
        })
        .map(|c| {
            let hint = format_saved_profile_hint(c, &spec);
            let vid = c.get("voiceId").and_then(Value::as_str).unwrap_or("");
            if vid.is_empty() {
                hint
            } else {
                format!("{hint} | voiceId: {vid}")
            }
        })
        .collect();

    let mut sys_lines = vec![
        "You are a Character Voice Casting & Speech Profile Designer for a roleplay TTS engine.".to_string(),
        "Analyze the bot character sheet, world lore, and recent dialogue to extract recurring speaking characters (excluding Narrator and unnamed extras), analyze each character's personality and speaking style, assign a fitting Voice ID from the provided Available Voices list (if available), and generate speech tags/directions strictly matched to the Active Speech Model.".to_string(),
        format!("Active Speech Model: {}", spec.label),
        format!("Model Tag Specification: {}", spec.llm_guide),
    ];
    if !spec.recommended_tags.is_empty() {
        sys_lines.push(format!(
            "Allowed / Recommended Tags: {}",
            spec.recommended_tags.join(", ")
        ));
    }
    sys_lines.extend([
        "Output ONLY valid JSON matching:".to_string(),
        "{\"characters\":[{\"name\":\"string\",\"aliases\":[\"string\"],\"gender\":\"female\"|\"male\"|\"neutral\",\"personality\":\"concise Korean/English summary of personality\",\"speechStyle\":\"concise voice timbre, pacing, and habit summary\",\"voiceId\":\"matching id from Available Voices or empty string\",\"dialogueTag\":\"default dialogue cue for this model\",\"thoughtTag\":\"default inner-thought cue for this model\",\"dialogueInstruction\":\"personality-matched voice acting direction for dialogue\",\"thoughtInstruction\":\"personality-matched voice acting direction for inner thought\",\"speed\":1.0,\"thoughtSpeed\":0.94}]}".to_string(),
        "Rules:".to_string(),
        format!(
            "1. Return up to {CAST_ANALYSIS_MAX_CHARS} main speaking characters. Never include \"Narrator\"."
        ),
        "2. `voiceId` MUST be copied verbatim from Available Voices (prefer matching gender and distinct voices per character), or \"\" if no Available Voices list is provided.".to_string(),
        "3. If a character already exists in Existing Saved Characters, keep their canonical `name` and refine/complete their personality, speechStyle, and speech tags for the Active Speech Model.".to_string(),
        "4. Strictly follow the Active Speech Model specification for `dialogueTag`, `thoughtTag`, `dialogueInstruction`, and `thoughtInstruction`.".to_string(),
        "5. Output raw JSON only, no markdown fences.".to_string(),
    ]);

    let mut user_sections = vec![
        format!("Bot Name: {bot_name}"),
        if voice_lines.is_empty() {
            format!(
                "Available Voices ({}): (none registered — leave voiceId as \"\")",
                spec.voice_group
            )
        } else {
            format!(
                "Available Voices ({}):\n{}",
                spec.voice_group,
                voice_lines.join("\n")
            )
        },
        if existing_lines.is_empty() {
            "Existing Saved Characters: (none)".to_string()
        } else {
            format!("Existing Saved Characters:\n{}", existing_lines.join("\n"))
        },
    ];
    if let Some(d) = bot_context
        .get("desc")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        user_sections.push(format!(
            "Character Description / Sheet:\n{}",
            clamp_chars(d, CAST_DESC_MAX_CHARS)
        ));
    }
    if let Some(l) = bot_context
        .get("loreSummary")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        user_sections.push(format!(
            "Lorebook Summary:\n{}",
            clamp_chars(l, CAST_LORE_MAX_CHARS)
        ));
    }
    if let Some(f) = bot_context
        .get("firstMessage")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        user_sections.push(format!(
            "First Message:\n{}",
            clamp_chars(f, CAST_FIRST_MSG_MAX_CHARS)
        ));
    }
    if let Some(n) = bot_context
        .get("note")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        user_sections.push(format!(
            "Author Note:\n{}",
            clamp_chars(n, CAST_NOTE_MAX_CHARS)
        ));
    }
    if let Some(r) = bot_context
        .get("recentDialogue")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        user_sections.push(format!(
            "Recent Chat Excerpt:\n{}",
            clamp_chars(r, CAST_RECENT_DIALOGUE_MAX_CHARS)
        ));
    }

    vec![
        json!({ "role": "system", "content": sys_lines.join("\n") }),
        json!({ "role": "user", "content": user_sections.join("\n\n") }),
    ]
}

pub fn parse_bot_cast_analysis_response(
    raw_output: &str,
    model_spec: Option<&SpeechModelSpec>,
    available_voice_ids: &[String],
) -> Result<Vec<Value>, String> {
    let parsed = extract_json_payload(raw_output)?;
    let list = if let Some(arr) = parsed.as_array() {
        arr.clone()
    } else if let Some(arr) = parsed.get("characters").and_then(Value::as_array) {
        arr.clone()
    } else {
        return Err("LLM 봇 캐릭터 분석 결과에 characters 배열이 없습니다.".to_string());
    };
    if list.is_empty() {
        return Err("LLM 봇 캐릭터 분석 결과에 characters 배열이 없습니다.".to_string());
    }
    let valid_set: HashSet<&str> = available_voice_ids
        .iter()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .collect();
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for (i, item) in list.iter().enumerate() {
        if out.len() >= CAST_ANALYSIS_MAX_CHARS {
            break;
        }
        let Some(mut obj) = item.as_object().cloned() else {
            continue;
        };
        let raw_vid = val_str(obj.get("voiceId")).trim().to_string();
        let safe_vid = if valid_set.is_empty() || valid_set.contains(raw_vid.as_str()) {
            raw_vid
        } else {
            String::new()
        };
        obj.insert("voiceId".into(), Value::String(safe_vid.clone()));
        let vg = if !safe_vid.is_empty() {
            model_spec.map(|s| s.voice_group).unwrap_or("")
        } else {
            ""
        };
        obj.insert("voiceGroup".into(), Value::String(vg.into()));
        let Some(norm) =
            normalize_model_character_profile_draft(&Value::Object(obj), model_spec, i)
        else {
            continue;
        };
        let lower = norm["name"].as_str().unwrap_or("").to_ascii_lowercase();
        if seen.insert(lower) {
            out.push(norm);
        }
    }
    if out.is_empty() {
        return Err("유효한 등장인물 스피치 프로필을 추출하지 못했습니다.".to_string());
    }
    Ok(out)
}
