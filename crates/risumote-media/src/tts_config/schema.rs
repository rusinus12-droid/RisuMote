// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt

use std::collections::{HashMap, HashSet};

use risumote_core::config::mask_key;
use serde_json::{json, Map, Value};

use super::{
    clamp_chars, clamp_f64, normalize_gender, normalize_tts_endpoint_url, normalize_voice_group,
    tts_provider_meta, val_f64, val_str, QWEN_BUILTIN_VOICES, VALID_FISH_TAG_STYLES, VALID_FORMATS,
    VALID_LLM_SOURCES, VALID_PARSE_MODES, VALID_PROVIDERS, VALID_SPEECH_MODEL_SPEC_IDS,
};

const ID_KEY_MAX_CHARS: usize = 160;
const LABEL_MAX_CHARS: usize = 120;
const CHAT_KEY_MAX_CHARS: usize = 200;
const INSTR_MAX_CHARS: usize = 260;
const PERSONA_STYLE_MAX_CHARS: usize = 280;
const DEFAULT_TIMEOUT_MS: f64 = 60_000.0;
const MIN_TIMEOUT_MS: f64 = 5_000.0;
const MAX_TIMEOUT_MS: f64 = 180_000.0;

fn normalize_voice_profile_entry(raw: &Value) -> Option<Value> {
    if let Some(s) = raw.as_str() {
        let id = clamp_chars(s.trim(), ID_KEY_MAX_CHARS);
        if id.is_empty() {
            return None;
        }
        let label = clamp_chars(&id, LABEL_MAX_CHARS);
        return Some(json!({ "id": id, "label": label, "gender": "neutral" }));
    }
    let obj = raw.as_object()?;
    let raw_id = val_str(
        obj.get("id")
            .or_else(|| obj.get("voiceId"))
            .or_else(|| obj.get("referenceId")),
    );
    let id = clamp_chars(raw_id.trim(), ID_KEY_MAX_CHARS);
    if id.is_empty() {
        return None;
    }
    let raw_label = val_str(obj.get("label").or_else(|| obj.get("name")));
    let label_trimmed = raw_label.trim();
    let label = if label_trimmed.is_empty() {
        id.clone()
    } else {
        clamp_chars(label_trimmed, LABEL_MAX_CHARS)
    };
    let gender = normalize_gender(&val_str(obj.get("gender")));
    Some(json!({ "id": id, "label": label, "gender": gender }))
}

fn is_qwen_voice_entry(entry: &Value) -> bool {
    let id = entry.get("id").and_then(Value::as_str).unwrap_or("").trim();
    let label = entry
        .get("label")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim();
    if QWEN_BUILTIN_VOICES
        .iter()
        .any(|v| v.id.eq_ignore_ascii_case(id))
    {
        return true;
    }
    id.to_ascii_lowercase().contains("qwen") || label.to_ascii_lowercase().contains("qwen")
}

pub fn normalize_voice_profiles(raw: &Value) -> Value {
    let mut out = json!({ "fish": [], "openai": [], "qwen": [] });
    let Some(obj) = raw.as_object() else {
        return out;
    };
    let mut seen: HashMap<&str, HashSet<String>> = HashMap::from([
        ("fish", HashSet::new()),
        ("openai", HashSet::new()),
        ("qwen", HashSet::new()),
    ]);

    let mut push_unique = |group: &'static str, item: &Value| {
        let Some(entry) = normalize_voice_profile_entry(item) else {
            return;
        };
        let id = entry
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        if let Some(set) = seen.get_mut(group) {
            if !set.insert(id) {
                return;
            }
        }
        if let Some(arr) = out.get_mut(group).and_then(Value::as_array_mut) {
            arr.push(entry);
        }
    };

    for group in ["fish", "openai", "qwen"] {
        if let Some(arr) = obj.get(group).and_then(Value::as_array) {
            for item in arr {
                push_unique(group, item);
            }
        }
    }
    if let Some(legacy_arr) = obj.get("openai_qwen").and_then(Value::as_array) {
        for item in legacy_arr {
            if let Some(entry) = normalize_voice_profile_entry(item) {
                let grp = if is_qwen_voice_entry(&entry) {
                    "qwen"
                } else {
                    "openai"
                };
                push_unique(grp, &entry);
            }
        }
    }
    out
}

fn strip_room_suffix(raw: &str) -> String {
    let s = raw.trim();
    if let Some(colon) = s.rfind(":r") {
        let suffix = &s[colon + 2..];
        if !suffix.is_empty() && suffix.chars().all(|c| c.is_ascii_digit()) {
            return s[..colon].trim().to_string();
        }
    }
    s.to_string()
}

pub fn build_tts_bot_key_str(raw: &str) -> String {
    let s = raw.trim();
    if s.is_empty() || s == "__global__" {
        return String::new();
    }
    clamp_chars(&strip_room_suffix(s), ID_KEY_MAX_CHARS)
}

pub fn build_tts_bot_key(input: &Value) -> String {
    if let Some(s) = input.as_str() {
        return build_tts_bot_key_str(s);
    }
    let Some(obj) = input.as_object() else {
        return String::new();
    };
    let char_ctx = obj.get("charContext").and_then(Value::as_object);
    let raw_id = char_ctx
        .and_then(|c| c.get("charId").or_else(|| c.get("chaId")))
        .or_else(|| obj.get("botKey"))
        .or_else(|| obj.get("chaId"))
        .or_else(|| obj.get("charId"))
        .map(|v| val_str(Some(v)))
        .unwrap_or_default();
    let clean_id = raw_id.trim();
    if !clean_id.is_empty() && clean_id != "__global__" {
        return clamp_chars(&strip_room_suffix(clean_id), ID_KEY_MAX_CHARS);
    }
    if let Some(idx_val) = obj.get("charIndex").or_else(|| obj.get("index")) {
        if let Some(idx) = val_f64(Some(idx_val)).map(|x| x.trunc() as i64) {
            if idx >= 0 {
                return format!("c{idx}");
            }
        }
    }
    let char_name = val_str(
        obj.get("charName")
            .or_else(|| char_ctx.and_then(|c| c.get("name")))
            .or_else(|| obj.get("name")),
    );
    let trimmed = char_name.trim();
    if !trimmed.is_empty() {
        return clamp_chars(&format!("name:{trimmed}"), ID_KEY_MAX_CHARS);
    }
    String::new()
}

pub fn build_tts_chat_key(snap: &Value) -> String {
    if !snap.is_object() {
        return String::new();
    }
    let char_part = build_tts_bot_key(snap);
    let chat_part = if let Some(idx) = snap
        .get("chatIndex")
        .and_then(|v| val_f64(Some(v)))
        .map(|x| x.trunc() as i64)
        .filter(|&i| i >= 0)
    {
        format!("r{idx}")
    } else {
        val_str(snap.get("chatUuid").or_else(|| snap.get("chatId")))
            .trim()
            .to_string()
    };
    if char_part.is_empty() || chat_part.is_empty() {
        return String::new();
    }
    clamp_chars(&format!("{char_part}:{chat_part}"), CHAT_KEY_MAX_CHARS)
}

pub fn default_tts_config() -> Value {
    json!({
        "enabled": true,
        "provider": "fish_local",
        "apiUrl": "",
        "apiKey": "",
        "model": "s2-pro",
        "fishTagStyle": "brackets",
        "format": "mp3",
        "parseMode": "hybrid",
        "llmSource": "translator",
        "timeoutMs": 60_000,
        "narration": {
            "voiceId": "",
            "gender": "neutral",
            "toneTag": "calm",
            "instruction": "차분하고 몰입감 있는 소설 나레이터 톤으로 읽어주세요.",
            "speed": 0.96,
            "temperature": 0.72,
            "topP": 0.75,
        },
        "defaultVoices": {
            "female": {
                "voiceId": "",
                "dialogueToneTag": "",
                "thoughtToneTag": "whispering",
                "dialogueInstruction": "자연스럽고 생동감 있는 여성 대화 톤.",
                "thoughtInstruction": "속으로 조용히 생각하는 낮고 속삭이는 독백 톤.",
                "speed": 1.0,
                "thoughtSpeed": 0.94,
                "temperature": 0.8,
                "topP": 0.8,
            },
            "male": {
                "voiceId": "",
                "dialogueToneTag": "",
                "thoughtToneTag": "whispering",
                "dialogueInstruction": "자연스럽고 안정감 있는 남성 대화 톤.",
                "thoughtInstruction": "속으로 조용히 생각하는 낮고 차분한 독백 톤.",
                "speed": 1.0,
                "thoughtSpeed": 0.94,
                "temperature": 0.8,
                "topP": 0.8,
            },
            "neutral": {
                "voiceId": "",
                "dialogueToneTag": "",
                "thoughtToneTag": "whispering",
                "dialogueInstruction": "자연스러운 대화 톤.",
                "thoughtInstruction": "조용한 속마음 톤.",
                "speed": 1.0,
                "thoughtSpeed": 0.94,
                "temperature": 0.8,
                "topP": 0.8,
            },
        },
        "characterVoicesEnabled": true,
        "autoLearnBotProfiles": true,
        "characters": [],
        "botCharacters": {},
        "chatCharacters": {},
        "voiceProfiles": {
            "fish": [],
            "openai": [],
            "qwen": [],
        },
        "effects": {
            "thoughtFxEnabled": true,
            "thoughtReverbMix": 0.32,
            "thoughtFilterHz": 2800,
            "thoughtGain": 0.85,
            "thoughtRate": 0.95,
            "narrationGain": 0.92,
            "narrationRate": 0.96,
            "dialogueGain": 1.0,
            "masterRate": 1.0,
        },
    })
}

fn normalize_voice_preset(raw: Option<&Value>, def: &Value) -> Value {
    let src = raw.and_then(Value::as_object);
    let get_str_or = |key: &str| -> String {
        match src.and_then(|o| o.get(key)).filter(|v| !v.is_null()) {
            Some(v) => val_str(Some(v)).trim().to_string(),
            None => val_str(def.get(key)).trim().to_string(),
        }
    };
    json!({
        "voiceId": src.and_then(|o| o.get("voiceId")).map(|v| val_str(Some(v))).unwrap_or_default().trim(),
        "dialogueToneTag": get_str_or("dialogueToneTag"),
        "thoughtToneTag": get_str_or("thoughtToneTag"),
        "dialogueInstruction": get_str_or("dialogueInstruction"),
        "thoughtInstruction": get_str_or("thoughtInstruction"),
        "speed": clamp_f64(src.and_then(|o| o.get("speed")), val_f64(def.get("speed")).unwrap_or(1.0), 0.5, 2.0),
        "thoughtSpeed": clamp_f64(src.and_then(|o| o.get("thoughtSpeed")), val_f64(def.get("thoughtSpeed")).unwrap_or(0.94), 0.5, 2.0),
        "temperature": clamp_f64(src.and_then(|o| o.get("temperature")), val_f64(def.get("temperature")).unwrap_or(0.8), 0.1, 1.2),
        "topP": clamp_f64(src.and_then(|o| o.get("topP")), val_f64(def.get("topP")).unwrap_or(0.8), 0.1, 1.0),
    })
}

pub fn normalize_speech_tags_by_model(raw_map: Option<&Value>) -> Value {
    let mut out = Map::new();
    let Some(obj) = raw_map.and_then(Value::as_object) else {
        return Value::Object(out);
    };
    for &key in VALID_SPEECH_MODEL_SPEC_IDS {
        let Some(src) = obj.get(key).and_then(Value::as_object) else {
            continue;
        };
        let d_tag = clamp_chars(
            val_str(
                src.get("dialogueTag")
                    .or_else(|| src.get("dialogueToneTag")),
            )
            .trim(),
            60,
        );
        let t_tag = clamp_chars(
            val_str(src.get("thoughtTag").or_else(|| src.get("thoughtToneTag"))).trim(),
            60,
        );
        let d_instr = clamp_chars(
            val_str(src.get("dialogueInstruction")).trim(),
            INSTR_MAX_CHARS,
        );
        let t_instr = clamp_chars(
            val_str(src.get("thoughtInstruction")).trim(),
            INSTR_MAX_CHARS,
        );
        if !d_tag.is_empty() || !t_tag.is_empty() || !d_instr.is_empty() || !t_instr.is_empty() {
            out.insert(
                key.to_string(),
                json!({
                    "dialogueTag": d_tag,
                    "thoughtTag": t_tag,
                    "dialogueInstruction": d_instr,
                    "thoughtInstruction": t_instr,
                }),
            );
        }
    }
    Value::Object(out)
}

pub fn normalize_character_voice(raw: &Value, idx: usize) -> Option<Value> {
    let obj = raw.as_object()?;
    let name = val_str(obj.get("name")).trim().to_string();
    if name.is_empty() {
        return None;
    }
    let aliases: Vec<String> = if let Some(arr) = obj.get("aliases").and_then(Value::as_array) {
        arr.iter()
            .map(|a| val_str(Some(a)).trim().to_string())
            .filter(|s| !s.is_empty())
            .collect()
    } else {
        val_str(obj.get("aliases"))
            .split(',')
            .map(|a| a.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect()
    };
    let id = {
        let s = val_str(obj.get("id")).trim().to_string();
        if s.is_empty() {
            format!("tts-char-{}", idx + 1)
        } else {
            s
        }
    };
    let d_tag = val_str(
        obj.get("dialogueToneTag")
            .or_else(|| obj.get("dialogueTag")),
    )
    .trim()
    .to_string();
    let t_tag = match obj
        .get("thoughtToneTag")
        .or_else(|| obj.get("thoughtTag"))
        .filter(|v| !v.is_null())
    {
        Some(v) => val_str(Some(v)).trim().to_string(),
        None => "whispering".to_string(),
    };
    let updated_at = val_f64(obj.get("updatedAt"))
        .filter(|&n| n > 0.0)
        .map(|n| n.trunc() as u64)
        .unwrap_or(0);

    Some(json!({
        "id": id,
        "name": name,
        "aliases": aliases,
        "gender": normalize_gender(&val_str(obj.get("gender"))),
        "voiceGroup": normalize_voice_group(&val_str(obj.get("voiceGroup")), ""),
        "voiceId": val_str(obj.get("voiceId")).trim(),
        "personality": clamp_chars(val_str(obj.get("personality")).trim(), PERSONA_STYLE_MAX_CHARS),
        "speechStyle": clamp_chars(val_str(obj.get("speechStyle")).trim(), PERSONA_STYLE_MAX_CHARS),
        "dialogueToneTag": d_tag,
        "thoughtToneTag": t_tag,
        "dialogueInstruction": clamp_chars(val_str(obj.get("dialogueInstruction")).trim(), INSTR_MAX_CHARS),
        "thoughtInstruction": clamp_chars(val_str(obj.get("thoughtInstruction")).trim(), INSTR_MAX_CHARS),
        "speechTagsByModel": normalize_speech_tags_by_model(obj.get("speechTagsByModel")),
        "speed": clamp_f64(obj.get("speed"), 1.0, 0.5, 2.0),
        "thoughtSpeed": clamp_f64(obj.get("thoughtSpeed"), 0.94, 0.5, 2.0),
        "autoGenerated": obj.get("autoGenerated").and_then(Value::as_bool).unwrap_or(false),
        "updatedAt": updated_at,
    }))
}

pub fn normalize_bot_characters_map(raw_bot_chars: Option<&Value>) -> Value {
    let mut out = Map::new();
    let Some(obj) = raw_bot_chars.and_then(Value::as_object) else {
        return Value::Object(out);
    };
    for (raw_key, raw_val) in obj {
        let bot_key = build_tts_bot_key_str(raw_key);
        if bot_key.is_empty() {
            continue;
        }
        let raw_list = if let Some(arr) = raw_val.as_array() {
            arr
        } else if let Some(arr) = raw_val.get("characters").and_then(Value::as_array) {
            arr
        } else {
            continue;
        };
        let mut seen = HashSet::new();
        let mut characters = Vec::new();
        for (i, item) in raw_list.iter().enumerate() {
            let Some(norm) = normalize_character_voice(item, i) else {
                continue;
            };
            let lower = norm["name"].as_str().unwrap_or("").to_ascii_lowercase();
            if seen.insert(lower) {
                characters.push(norm);
            }
        }
        let bot_name = raw_val
            .as_object()
            .and_then(|o| o.get("botName"))
            .map(|v| clamp_chars(val_str(Some(v)).trim(), LABEL_MAX_CHARS))
            .unwrap_or_default();
        let updated_at = raw_val
            .as_object()
            .and_then(|o| o.get("updatedAt"))
            .and_then(|v| val_f64(Some(v)))
            .map(|n| n.max(0.0).trunc() as u64)
            .unwrap_or(0);
        out.insert(
            bot_key.clone(),
            json!({
                "botKey": bot_key,
                "botName": bot_name,
                "updatedAt": updated_at,
                "characters": characters,
            }),
        );
    }
    Value::Object(out)
}

pub fn normalize_tts_config(raw: &Value) -> Value {
    let def = default_tts_config();
    let Some(obj) = raw.as_object() else {
        return def;
    };

    let prov_raw = val_str(obj.get("provider")).trim().to_ascii_lowercase();
    let provider = if VALID_PROVIDERS.contains(&prov_raw.as_str()) {
        prov_raw.as_str()
    } else {
        "fish_local"
    };
    let meta = tts_provider_meta(provider);

    let fmt_raw = val_str(obj.get("format")).trim().to_ascii_lowercase();
    let format = if VALID_FORMATS.contains(&fmt_raw.as_str()) {
        fmt_raw.as_str()
    } else {
        "mp3"
    };

    let ts_raw = val_str(obj.get("fishTagStyle")).trim().to_ascii_lowercase();
    let fish_tag_style = if VALID_FISH_TAG_STYLES.contains(&ts_raw.as_str()) {
        ts_raw.as_str()
    } else {
        "brackets"
    };

    let pm_raw = val_str(obj.get("parseMode")).trim().to_ascii_lowercase();
    let parse_mode = if VALID_PARSE_MODES.contains(&pm_raw.as_str()) {
        pm_raw.as_str()
    } else {
        "hybrid"
    };

    let ls_raw = val_str(obj.get("llmSource")).trim().to_ascii_lowercase();
    let llm_source = if VALID_LLM_SOURCES.contains(&ls_raw.as_str()) {
        ls_raw.as_str()
    } else {
        "translator"
    };

    let nar_src = obj.get("narration").and_then(Value::as_object);
    let nar_def = &def["narration"];
    let narration = json!({
        "voiceId": nar_src.and_then(|o| o.get("voiceId")).map(|v| val_str(Some(v))).unwrap_or_default().trim(),
        "gender": normalize_gender(&nar_src.and_then(|o| o.get("gender")).map(|v| val_str(Some(v))).unwrap_or_else(|| "neutral".into())),
        "toneTag": nar_src.and_then(|o| o.get("toneTag")).filter(|v| !v.is_null()).map(|v| val_str(Some(v)).trim().to_string()).unwrap_or_else(|| val_str(nar_def.get("toneTag"))),
        "instruction": nar_src.and_then(|o| o.get("instruction")).filter(|v| !v.is_null()).map(|v| val_str(Some(v)).trim().to_string()).unwrap_or_else(|| val_str(nar_def.get("instruction"))),
        "speed": clamp_f64(nar_src.and_then(|o| o.get("speed")), 0.96, 0.5, 2.0),
        "temperature": clamp_f64(nar_src.and_then(|o| o.get("temperature")), 0.72, 0.1, 1.2),
        "topP": clamp_f64(nar_src.and_then(|o| o.get("topP")), 0.75, 0.1, 1.0),
    });

    let dv_src = obj.get("defaultVoices").and_then(Value::as_object);
    let default_voices = json!({
        "female": normalize_voice_preset(dv_src.and_then(|o| o.get("female")), &def["defaultVoices"]["female"]),
        "male": normalize_voice_preset(dv_src.and_then(|o| o.get("male")), &def["defaultVoices"]["male"]),
        "neutral": normalize_voice_preset(dv_src.and_then(|o| o.get("neutral")), &def["defaultVoices"]["neutral"]),
    });

    let mut characters = Vec::new();
    let mut seen_names = HashSet::new();
    if let Some(arr) = obj.get("characters").and_then(Value::as_array) {
        for (i, item) in arr.iter().enumerate() {
            if let Some(c) = normalize_character_voice(item, i) {
                let lower = c["name"].as_str().unwrap_or("").to_ascii_lowercase();
                if seen_names.insert(lower) {
                    characters.push(c);
                }
            }
        }
    }
    // Migrate legacy `chatCharacters` into global `characters`
    if let Some(cc) = obj.get("chatCharacters").and_then(Value::as_object) {
        for v in cc.values() {
            if let Some(arr) = v.as_array() {
                for item in arr {
                    if let Some(c) = normalize_character_voice(item, characters.len()) {
                        let lower = c["name"].as_str().unwrap_or("").to_ascii_lowercase();
                        if seen_names.insert(lower) {
                            characters.push(c);
                        }
                    }
                }
            }
        }
    }

    let voice_profiles = obj
        .get("voiceProfiles")
        .map(normalize_voice_profiles)
        .unwrap_or_else(|| json!({ "fish": [], "openai": [], "qwen": [] }));
    let bot_characters = normalize_bot_characters_map(obj.get("botCharacters"));

    let fx_src = obj.get("effects").and_then(Value::as_object);
    let effects = json!({
        "thoughtFxEnabled": fx_src.and_then(|o| o.get("thoughtFxEnabled")).and_then(Value::as_bool).unwrap_or(true),
        "thoughtReverbMix": clamp_f64(fx_src.and_then(|o| o.get("thoughtReverbMix")), 0.32, 0.0, 1.0),
        "thoughtFilterHz": clamp_f64(fx_src.and_then(|o| o.get("thoughtFilterHz")), 2800.0, 600.0, 12000.0).trunc() as i64,
        "thoughtGain": clamp_f64(fx_src.and_then(|o| o.get("thoughtGain")), 0.85, 0.1, 1.5),
        "thoughtRate": clamp_f64(fx_src.and_then(|o| o.get("thoughtRate")), 0.95, 0.6, 1.4),
        "narrationGain": clamp_f64(fx_src.and_then(|o| o.get("narrationGain")), 0.92, 0.1, 1.5),
        "narrationRate": clamp_f64(fx_src.and_then(|o| o.get("narrationRate")), 0.96, 0.6, 1.4),
        "dialogueGain": clamp_f64(fx_src.and_then(|o| o.get("dialogueGain")), 1.0, 0.1, 1.5),
        "masterRate": clamp_f64(fx_src.and_then(|o| o.get("masterRate")), 1.0, 0.6, 1.6),
    });

    let model = obj
        .get("model")
        .filter(|v| !v.is_null())
        .map(|v| val_str(Some(v)).trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| meta.model.to_string());

    json!({
        "enabled": obj.get("enabled").and_then(Value::as_bool).unwrap_or(true),
        "provider": provider,
        "apiUrl": normalize_tts_endpoint_url(&val_str(obj.get("apiUrl")), provider),
        "apiKey": val_str(obj.get("apiKey")).trim(),
        "model": model,
        "fishTagStyle": fish_tag_style,
        "format": format,
        "parseMode": parse_mode,
        "llmSource": llm_source,
        "timeoutMs": clamp_f64(obj.get("timeoutMs"), DEFAULT_TIMEOUT_MS, MIN_TIMEOUT_MS, MAX_TIMEOUT_MS).trunc() as i64,
        "narration": narration,
        "defaultVoices": default_voices,
        "characterVoicesEnabled": obj.get("characterVoicesEnabled").and_then(Value::as_bool).unwrap_or(true),
        "autoLearnBotProfiles": obj.get("autoLearnBotProfiles").and_then(Value::as_bool).unwrap_or(true),
        "characters": characters,
        "botCharacters": bot_characters,
        "chatCharacters": {},
        "voiceProfiles": voice_profiles,
        "effects": effects,
    })
}

pub fn sanitize_tts_for_client(raw: &Value) -> Value {
    let mut cfg = normalize_tts_config(raw);
    if let Some(obj) = cfg.as_object_mut() {
        let key = obj
            .remove("apiKey")
            .and_then(|v| v.as_str().map(str::to_string))
            .unwrap_or_default();
        obj.insert("hasKey".into(), Value::Bool(!key.is_empty()));
        obj.insert("keyPreview".into(), Value::String(mask_key(&key)));
    }
    cfg
}
