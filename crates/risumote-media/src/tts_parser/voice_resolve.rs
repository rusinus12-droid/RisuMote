// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt

use std::collections::HashSet;
use std::sync::OnceLock;

use regress::Regex;
use serde_json::Value;

use super::profiles::{find_character_profile, get_effective_tts_characters};
use crate::tts_config::{
    clamp_chars, clamp_f64, normalize_gender, normalize_kind, normalize_tts_config,
    resolve_tts_speech_model_spec, sanitize_model_tone_tag, val_f64, val_str, SpeechModelSpec,
};

const MERGED_INSTR_MAX_CHARS: usize = 360;
const TONE_TAG_MAX_CHARS: usize = 40;
const MAX_TONE_TAGS_PER_SEG: usize = 3;

fn re_leading_fish_tag() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::with_flags(r"^(?:\[[^\]]+\]|\([^)]+\))", "").expect("re"))
}

fn merge_instruction_text(base_instr: &str, seg_instr: &str, seg_tone: &str) -> String {
    let base = base_instr.trim();
    let seg = seg_instr.trim();
    let tone = seg_tone.trim();
    if !base.is_empty() && !seg.is_empty() {
        let bl = base.to_ascii_lowercase();
        let sl = seg.to_ascii_lowercase();
        if bl.contains(&sl) {
            return clamp_chars(base, MERGED_INSTR_MAX_CHARS);
        }
        if sl.contains(&bl) {
            return clamp_chars(seg, 360);
        }
        return clamp_chars(&format!("{base} / {seg}"), 360);
    }
    if !seg.is_empty() {
        return clamp_chars(seg, 360);
    }
    if !base.is_empty()
        && !tone.is_empty()
        && !base
            .to_ascii_lowercase()
            .contains(&tone.to_ascii_lowercase())
    {
        return clamp_chars(&format!("{base} ({tone})"), 360);
    }
    clamp_chars(base, 360)
}

pub fn sanitize_tone_tags_array(
    raw_tags: Option<&Value>,
    raw_single_tone: Option<&Value>,
    model_spec: Option<&SpeechModelSpec>,
) -> Vec<String> {
    let items: Vec<String> = if let Some(arr) = raw_tags.and_then(Value::as_array) {
        arr.iter().map(|v| val_str(Some(v))).collect()
    } else if let Some(s) = raw_single_tone.and_then(Value::as_str) {
        if s.contains(',') {
            s.split(',').map(str::to_string).collect()
        } else {
            vec![s.to_string()]
        }
    } else if let Some(v) = raw_single_tone {
        vec![val_str(Some(v))]
    } else {
        Vec::new()
    };

    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for raw_item in items {
        let clean = if model_spec.is_some() {
            sanitize_model_tone_tag(&raw_item, model_spec)
        } else {
            clamp_chars(
                raw_item
                    .trim()
                    .trim_start_matches(['[', '('])
                    .trim_end_matches([']', ')'])
                    .trim(),
                TONE_TAG_MAX_CHARS,
            )
        };
        if clean.is_empty() {
            continue;
        }
        if seen.insert(clean.to_ascii_lowercase()) {
            out.push(clean);
            if out.len() >= 3 {
                break;
            }
        }
    }
    out
}

#[derive(Debug, Clone)]
pub struct ResolvedVoice {
    pub kind: String,
    pub speaker: String,
    pub gender: String,
    pub voice_id: String,
    pub tone_tags: Vec<String>,
    pub instruction: String,
    pub speed: f64,
    pub temperature: f64,
    pub top_p: f64,
    pub matched_character: String,
    pub model_spec_id: String,
}

pub fn resolve_segment_voice(
    segment: &Value,
    tts_cfg: &Value,
    default_char_name: &str,
    chat_key: &str,
) -> ResolvedVoice {
    let cfg = normalize_tts_config(tts_cfg);
    let model_spec = resolve_tts_speech_model_spec(&cfg);
    let is_manual = segment
        .get("manualOverride")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let kind = normalize_kind(
        segment
            .get("kind")
            .and_then(Value::as_str)
            .unwrap_or("narration"),
    );

    let speaker = if kind == "narration" {
        let s = val_str(segment.get("speaker")).trim().to_string();
        if s.is_empty() {
            "Narrator".into()
        } else {
            s
        }
    } else {
        let s = val_str(segment.get("speaker")).trim().to_string();
        if !s.is_empty() {
            s
        } else if !default_char_name.trim().is_empty() {
            default_char_name.trim().to_string()
        } else {
            "Character".into()
        }
    };

    if kind == "narration" {
        let nar = &cfg["narration"];
        let seg_tone = sanitize_model_tone_tag(&val_str(segment.get("tone")), Some(&model_spec));
        let mut tags = Vec::new();
        if is_manual
            && (segment.get("toneTags").is_some_and(Value::is_array)
                || segment.get("tone").is_some())
        {
            tags.extend(sanitize_tone_tags_array(
                segment.get("toneTags"),
                segment.get("tone"),
                Some(&model_spec),
            ));
        } else {
            let nar_tag = sanitize_model_tone_tag(
                nar.get("toneTag").and_then(Value::as_str).unwrap_or(""),
                Some(&model_spec),
            );
            if !nar_tag.is_empty() {
                tags.push(nar_tag);
            }
            if !seg_tone.is_empty() && !tags.iter().any(|t| t.eq_ignore_ascii_case(&seg_tone)) {
                tags.push(seg_tone.clone());
            }
        }
        let manual_voice = val_str(segment.get("voiceId")).trim().to_string();
        let voice_id = if is_manual && !manual_voice.is_empty() {
            manual_voice
        } else {
            let nv = nar.get("voiceId").and_then(Value::as_str).unwrap_or("");
            if !nv.is_empty() {
                nv.to_string()
            } else {
                cfg["defaultVoices"]["neutral"]["voiceId"]
                    .as_str()
                    .unwrap_or("")
                    .to_string()
            }
        };
        let instruction = if is_manual && segment.get("instruction").is_some() {
            clamp_chars(val_str(segment.get("instruction")).trim(), 360)
        } else {
            merge_instruction_text(
                nar.get("instruction").and_then(Value::as_str).unwrap_or(""),
                &val_str(segment.get("instruction")),
                &seg_tone,
            )
        };
        let nar_speed = val_f64(nar.get("speed")).unwrap_or(0.96);
        let speed = if is_manual {
            clamp_f64(segment.get("speed"), nar_speed, 0.5, 2.0)
        } else {
            nar_speed
        };
        return ResolvedVoice {
            kind: kind.to_string(),
            speaker,
            gender: nar
                .get("gender")
                .and_then(Value::as_str)
                .unwrap_or("neutral")
                .to_string(),
            voice_id,
            tone_tags: tags,
            instruction,
            speed,
            temperature: val_f64(nar.get("temperature")).unwrap_or(0.72),
            top_p: val_f64(nar.get("topP")).unwrap_or(0.75),
            matched_character: String::new(),
            model_spec_id: model_spec.id.to_string(),
        };
    }

    let effective_chars = get_effective_tts_characters(&cfg, chat_key);
    let matched = find_character_profile(&speaker, &effective_chars);
    let gender = matched
        .and_then(|m| m.get("gender").and_then(Value::as_str))
        .unwrap_or_else(|| normalize_gender(&val_str(segment.get("gender"))))
        .to_string();
    let gender_preset = cfg["defaultVoices"]
        .get(&gender)
        .unwrap_or(&cfg["defaultVoices"]["neutral"]);
    let is_thought = kind == "thought";
    let matched_model_tags = matched
        .and_then(|m| m.get("speechTagsByModel"))
        .and_then(|st| st.get(model_spec.id));

    let manual_voice = val_str(segment.get("voiceId")).trim().to_string();
    let voice_id = if is_manual && !manual_voice.is_empty() {
        manual_voice
    } else {
        matched
            .and_then(|m| m.get("voiceId").and_then(Value::as_str))
            .filter(|s| !s.is_empty())
            .or_else(|| gender_preset.get("voiceId").and_then(Value::as_str))
            .unwrap_or("")
            .to_string()
    };

    let raw_preset_tag = if is_thought {
        matched_model_tags
            .and_then(|mt| mt.get("thoughtTag").and_then(Value::as_str))
            .filter(|s| !s.is_empty())
            .or_else(|| {
                matched
                    .and_then(|m| m.get("thoughtToneTag").and_then(Value::as_str))
                    .filter(|s| !s.is_empty())
            })
            .or_else(|| gender_preset.get("thoughtToneTag").and_then(Value::as_str))
            .unwrap_or("")
    } else {
        matched_model_tags
            .and_then(|mt| mt.get("dialogueTag").and_then(Value::as_str))
            .filter(|s| !s.is_empty())
            .or_else(|| {
                matched
                    .and_then(|m| m.get("dialogueToneTag").and_then(Value::as_str))
                    .filter(|s| !s.is_empty())
            })
            .or_else(|| gender_preset.get("dialogueToneTag").and_then(Value::as_str))
            .unwrap_or("")
    };
    let preset_tag = sanitize_model_tone_tag(raw_preset_tag, Some(&model_spec));
    let seg_tone = sanitize_model_tone_tag(&val_str(segment.get("tone")), Some(&model_spec));

    let mut tone_tags = Vec::new();
    if is_manual
        && (segment.get("toneTags").is_some_and(Value::is_array) || segment.get("tone").is_some())
    {
        tone_tags.extend(sanitize_tone_tags_array(
            segment.get("toneTags"),
            segment.get("tone"),
            Some(&model_spec),
        ));
    } else {
        if !preset_tag.is_empty() {
            tone_tags.push(preset_tag);
        }
        if !seg_tone.is_empty() && !tone_tags.iter().any(|t| t.eq_ignore_ascii_case(&seg_tone)) {
            tone_tags.push(seg_tone.clone());
        }
    }

    let fallback_profile_instr = matched
        .map(|m| {
            let p = m.get("personality").and_then(Value::as_str).unwrap_or("");
            let s = m.get("speechStyle").and_then(Value::as_str).unwrap_or("");
            [p, s]
                .into_iter()
                .filter(|x| !x.is_empty())
                .collect::<Vec<_>>()
                .join(", ")
        })
        .unwrap_or_default();

    let char_base_instr = if is_thought {
        matched_model_tags
            .and_then(|mt| mt.get("thoughtInstruction").and_then(Value::as_str))
            .filter(|s| !s.is_empty())
            .or_else(|| {
                matched
                    .and_then(|m| m.get("thoughtInstruction").and_then(Value::as_str))
                    .filter(|s| !s.is_empty())
            })
            .or_else(|| {
                (!fallback_profile_instr.is_empty()).then_some(fallback_profile_instr.as_str())
            })
            .or_else(|| {
                gender_preset
                    .get("thoughtInstruction")
                    .and_then(Value::as_str)
            })
            .unwrap_or("")
    } else {
        matched_model_tags
            .and_then(|mt| mt.get("dialogueInstruction").and_then(Value::as_str))
            .filter(|s| !s.is_empty())
            .or_else(|| {
                matched
                    .and_then(|m| m.get("dialogueInstruction").and_then(Value::as_str))
                    .filter(|s| !s.is_empty())
            })
            .or_else(|| {
                (!fallback_profile_instr.is_empty()).then_some(fallback_profile_instr.as_str())
            })
            .or_else(|| {
                gender_preset
                    .get("dialogueInstruction")
                    .and_then(Value::as_str)
            })
            .unwrap_or("")
    };

    let instruction = if is_manual && segment.get("instruction").is_some() {
        clamp_chars(val_str(segment.get("instruction")).trim(), 360)
    } else {
        merge_instruction_text(
            char_base_instr,
            &val_str(segment.get("instruction")),
            &seg_tone,
        )
    };

    let base_speed = if is_thought {
        matched
            .and_then(|m| val_f64(m.get("thoughtSpeed")))
            .or_else(|| val_f64(gender_preset.get("thoughtSpeed")))
            .unwrap_or(0.94)
    } else {
        matched
            .and_then(|m| val_f64(m.get("speed")))
            .or_else(|| val_f64(gender_preset.get("speed")))
            .unwrap_or(1.0)
    };
    let speed = if is_manual {
        clamp_f64(segment.get("speed"), base_speed, 0.5, 2.0)
    } else {
        base_speed
    };
    let matched_name = matched
        .and_then(|m| m.get("name").and_then(Value::as_str))
        .unwrap_or("")
        .to_string();

    ResolvedVoice {
        kind: kind.to_string(),
        speaker: if !matched_name.is_empty() {
            matched_name.clone()
        } else {
            speaker
        },
        gender,
        voice_id,
        tone_tags,
        instruction,
        speed,
        temperature: val_f64(gender_preset.get("temperature")).unwrap_or(0.8),
        top_p: val_f64(gender_preset.get("topP")).unwrap_or(0.8),
        matched_character: matched_name,
        model_spec_id: model_spec.id.to_string(),
    }
}

pub fn format_fish_tagged_text(text: &str, tone_tags: &[String], fish_tag_style: &str) -> String {
    let clean = text.trim();
    if clean.is_empty() {
        return String::new();
    }
    if fish_tag_style == "none" || tone_tags.is_empty() {
        return clean.to_string();
    }
    let re_already = re_leading_fish_tag();
    if re_already.find(clean).is_some() {
        return clean.to_string();
    }
    let sanitized: Vec<String> = tone_tags
        .iter()
        .map(|t| {
            t.trim()
                .trim_start_matches(['[', '('])
                .trim_end_matches([']', ')'])
                .trim()
                .to_string()
        })
        .filter(|s| !s.is_empty())
        .take(MAX_TONE_TAGS_PER_SEG)
        .collect();
    if sanitized.is_empty() {
        return clean.to_string();
    }
    let prefix: String = sanitized
        .into_iter()
        .map(|t| {
            if fish_tag_style == "parens" {
                format!("({t})")
            } else {
                format!("[{t}]")
            }
        })
        .collect();
    format!("{prefix} {clean}")
}
