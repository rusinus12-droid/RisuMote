// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

use risumote_core::atomic_fs::{resolve_read_path, write_atomic_private};
use risumote_core::util::now_ms;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use super::{LEGACY_TTS_SCRIPTS_FILE, MAX_SCRIPT_ENTRIES, TTS_SCRIPTS_FILE};
use crate::tts_config::{
    build_tts_bot_key_str, clamp_chars, normalize_gender, normalize_kind, normalize_tts_config,
    val_f64, val_str, SpeechModelSpec,
};
use crate::tts_parser::{
    clean_text_for_tts, is_speakable_text, resolve_segment_voice, sanitize_tone_tags_array,
    THOUGHT_CLOSE_MARK, THOUGHT_OPEN_MARK,
};

const SCRIPT_KEY_HEX_LEN: usize = 24;
const SEG_TONE_MAX_CHARS: usize = 40;
const SEG_INSTR_MAX_CHARS: usize = 360;
const SEG_VOICE_ID_MAX_CHARS: usize = 160;
const SEG_CHAR_NAME_MAX_CHARS: usize = 120;
const RECORD_PREVIEW_MAX_CHARS: usize = 140;
const RECORD_CHAT_KEY_MAX_CHARS: usize = 200;

// ================= Persistent TTS Script Store =================

pub fn build_tts_script_key(bot_key: &str, role: &str, text: &str, html: &str) -> String {
    let cleaned = clean_text_for_tts(text, html);
    if cleaned.is_empty() {
        return String::new();
    }
    let b = build_tts_bot_key_str(bot_key);
    let r = {
        let lower = role.trim().to_ascii_lowercase();
        if lower.is_empty() {
            "char".to_string()
        } else {
            lower
        }
    };
    let payload = json!({ "b": b, "r": r, "t": cleaned }).to_string();
    let mut hasher = Sha256::new();
    hasher.update(payload.as_bytes());
    let hex_str = hex::encode(hasher.finalize());
    hex_str[..SCRIPT_KEY_HEX_LEN.min(hex_str.len())].to_string()
}

pub fn normalize_tts_script_segment(
    raw: &Value,
    model_spec: Option<&SpeechModelSpec>,
    manual_override: bool,
) -> Option<Value> {
    let obj = raw.as_object()?;
    let text_clean: String = val_str(obj.get("text"))
        .chars()
        .filter(|&c| c != THOUGHT_OPEN_MARK && c != THOUGHT_CLOSE_MARK)
        .collect();
    let text = text_clean.trim().to_string();
    if !is_speakable_text(&text) {
        return None;
    }
    let kind = normalize_kind(&val_str(obj.get("kind")));
    let sp_raw = val_str(obj.get("speaker")).trim().to_string();
    let speaker = if kind == "narration" {
        if sp_raw.is_empty() {
            "Narrator".into()
        } else {
            sp_raw
        }
    } else if sp_raw.is_empty() {
        "Character".into()
    } else {
        sp_raw
    };
    let gender = if kind == "narration" {
        "neutral"
    } else {
        normalize_gender(&val_str(obj.get("gender")))
    };
    let tone_tags = sanitize_tone_tags_array(obj.get("toneTags"), obj.get("tone"), model_spec);
    let tone = tone_tags
        .first()
        .cloned()
        .unwrap_or_else(|| clamp_chars(val_str(obj.get("tone")).trim(), SEG_TONE_MAX_CHARS));
    let instruction = clamp_chars(val_str(obj.get("instruction")).trim(), SEG_INSTR_MAX_CHARS);
    let spec_id = {
        let s = val_str(obj.get("modelSpecId")).trim().to_string();
        if !s.is_empty() {
            s
        } else {
            model_spec.map(|sp| sp.id).unwrap_or("").to_string()
        }
    };

    let mut out = json!({
        "kind": kind,
        "speaker": speaker,
        "gender": gender,
        "voiceId": clamp_chars(val_str(obj.get("voiceId")).trim(), SEG_VOICE_ID_MAX_CHARS),
        "tone": tone,
        "toneTags": tone_tags,
        "instruction": instruction,
        "text": text,
        "matchedCharacter": clamp_chars(val_str(obj.get("matchedCharacter")).trim(), SEG_CHAR_NAME_MAX_CHARS),
        "modelSpecId": spec_id,
        "manualOverride": manual_override || obj.get("manualOverride").and_then(Value::as_bool).unwrap_or(false),
    });
    if let Some(sp) = obj.get("speed").and_then(|v| val_f64(Some(v))) {
        if let Some(m) = out.as_object_mut() {
            m.insert("speed".into(), json!(sp.clamp(0.5, 2.0)));
        }
    }
    Some(out)
}

pub fn normalize_saved_tts_script_record(
    raw: &Value,
    model_spec: Option<&SpeechModelSpec>,
) -> Option<Value> {
    let obj = raw.as_object()?;
    let script_key = clamp_chars(val_str(obj.get("scriptKey")).trim(), 64);
    if script_key.is_empty() {
        return None;
    }
    let manually_edited = obj
        .get("manuallyEdited")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let segments: Vec<Value> = obj
        .get("segments")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|s| normalize_tts_script_segment(s, model_spec, manually_edited))
                .collect()
        })
        .unwrap_or_default();
    if segments.is_empty() {
        return None;
    }
    let now = now_ms();
    let created_at = obj
        .get("createdAt")
        .and_then(|v| val_f64(Some(v)))
        .filter(|&n| n > 0.0)
        .map(|n| n.trunc() as u64)
        .unwrap_or(now);
    let updated_at = obj
        .get("updatedAt")
        .and_then(|v| val_f64(Some(v)))
        .filter(|&n| n > 0.0)
        .map(|n| n.trunc() as u64)
        .unwrap_or(now);
    let msg_index = obj
        .get("msgIndex")
        .and_then(|v| val_f64(Some(v)))
        .map(|n| Value::from(n.trunc() as i64))
        .unwrap_or(Value::Null);
    let role = {
        let r = val_str(obj.get("role")).trim().to_ascii_lowercase();
        if r.is_empty() {
            "char".into()
        } else {
            r
        }
    };
    let preview: String = val_str(obj.get("sourceTextPreview"))
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(RECORD_PREVIEW_MAX_CHARS)
        .collect();
    let spec_id = {
        let s = val_str(obj.get("modelSpecId")).trim().to_string();
        if !s.is_empty() {
            clamp_chars(&s, 40)
        } else {
            model_spec.map(|sp| sp.id).unwrap_or("").to_string()
        }
    };
    let mode_used = {
        let s = val_str(obj.get("modeUsed")).trim().to_string();
        if !s.is_empty() {
            clamp_chars(&s, 32)
        } else if manually_edited {
            "manual".to_string()
        } else {
            "llm".to_string()
        }
    };

    Some(json!({
        "scriptKey": script_key,
        "botKey": build_tts_bot_key_str(&val_str(obj.get("botKey"))),
        "botName": clamp_chars(val_str(obj.get("botName")).trim(), 120),
        "chatKey": clamp_chars(val_str(obj.get("chatKey")).trim(), RECORD_CHAT_KEY_MAX_CHARS),
        "msgIndex": msg_index,
        "role": role,
        "charName": clamp_chars(val_str(obj.get("charName")).trim(), 120),
        "sourceTextPreview": preview,
        "modelSpecId": spec_id,
        "modeUsed": mode_used,
        "manuallyEdited": manually_edited,
        "createdAt": created_at,
        "updatedAt": updated_at,
        "segments": segments,
    }))
}

pub fn hydrate_saved_script_segments(
    record: &Value,
    tts_cfg: &Value,
    default_char_name: &str,
    bot_or_chat_key: &str,
) -> Vec<Value> {
    let Some(segs) = record.get("segments").and_then(Value::as_array) else {
        return Vec::new();
    };
    let cfg = normalize_tts_config(tts_cfg);
    let scope_key = if !bot_or_chat_key.is_empty() {
        bot_or_chat_key.to_string()
    } else {
        val_str(record.get("botKey").or_else(|| record.get("chatKey")))
    };
    let fallback_char = if !default_char_name.trim().is_empty() {
        default_char_name
    } else {
        record
            .get("charName")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .unwrap_or("Character")
    };
    let is_manual_record = record
        .get("manuallyEdited")
        .and_then(Value::as_bool)
        .unwrap_or(false);

    segs.iter()
        .map(|seg| {
            let mut input_seg = if is_manual_record {
                let mut obj = seg.as_object().cloned().unwrap_or_default();
                obj.insert("manualOverride".into(), Value::Bool(true));
                Value::Object(obj)
            } else {
                let tone = seg
                    .get("tone")
                    .and_then(Value::as_str)
                    .map(str::to_string)
                    .unwrap_or_else(|| {
                        seg.get("toneTags")
                            .and_then(Value::as_array)
                            .and_then(|a| a.first())
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string()
                    });
                let mut obj = json!({
                    "kind": seg.get("kind").cloned().unwrap_or_else(|| json!("narration")),
                    "speaker": seg.get("speaker").cloned().unwrap_or_else(|| json!("")),
                    "gender": seg.get("gender").cloned().unwrap_or_else(|| json!("neutral")),
                    "tone": tone,
                    "instruction": seg.get("instruction").cloned().unwrap_or_else(|| json!("")),
                    "text": seg.get("text").cloned().unwrap_or_else(|| json!("")),
                });
                if seg.get("manualOverride").and_then(Value::as_bool) == Some(true) {
                    if let Some(m) = obj.as_object_mut() {
                        m.insert("manualOverride".into(), Value::Bool(true));
                        if let Some(v) = seg.get("voiceId") {
                            m.insert("voiceId".into(), v.clone());
                        }
                    }
                }
                obj
            };
            if let Some(spd) = seg.get("speed").filter(|v| val_f64(Some(v)).is_some()) {
                if let Some(m) = input_seg.as_object_mut() {
                    m.insert("speed".into(), spd.clone());
                }
            }
            let resolved = resolve_segment_voice(&input_seg, &cfg, fallback_char, &scope_key);
            let seg_manual = is_manual_record
                || seg
                    .get("manualOverride")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
            json!({
                "kind": resolved.kind,
                "speaker": resolved.speaker,
                "gender": resolved.gender,
                "voiceId": resolved.voice_id,
                "tone": resolved.tone_tags.first().cloned().unwrap_or_default(),
                "toneTags": resolved.tone_tags,
                "instruction": resolved.instruction,
                "speed": resolved.speed,
                "text": seg.get("text").and_then(Value::as_str).unwrap_or(""),
                "matchedCharacter": resolved.matched_character,
                "modelSpecId": resolved.model_spec_id,
                "manualOverride": seg_manual,
            })
        })
        .collect()
}

pub struct TtsScriptStore {
    file_path: PathBuf,
    persist_disabled: bool,
    scripts: HashMap<String, Value>,
}

impl TtsScriptStore {
    pub fn load(root_dir: &Path, persist_disabled: bool) -> Self {
        let file_path = root_dir.join(TTS_SCRIPTS_FILE);
        let read_path = resolve_read_path(root_dir, TTS_SCRIPTS_FILE, LEGACY_TTS_SCRIPTS_FILE);
        let mut scripts = HashMap::new();
        if !persist_disabled && read_path.exists() {
            if let Ok(raw_str) = fs::read_to_string(&read_path) {
                if let Ok(raw_val) = serde_json::from_str::<Value>(&raw_str) {
                    let map_opt = raw_val
                        .get("scripts")
                        .and_then(Value::as_object)
                        .or_else(|| raw_val.as_object());
                    if let Some(entries) = map_opt {
                        for (k, v) in entries {
                            let mut obj = v.as_object().cloned().unwrap_or_default();
                            if !obj
                                .get("scriptKey")
                                .and_then(Value::as_str)
                                .is_some_and(|s| !s.is_empty())
                            {
                                obj.insert("scriptKey".into(), Value::String(k.clone()));
                            }
                            if let Some(norm) =
                                normalize_saved_tts_script_record(&Value::Object(obj), None)
                            {
                                if let Some(sk) = norm["scriptKey"].as_str() {
                                    scripts.insert(sk.to_string(), norm);
                                }
                            }
                        }
                    }
                }
            }
        }
        Self {
            file_path,
            persist_disabled,
            scripts,
        }
    }

    fn persist(&self) {
        if self.persist_disabled {
            return;
        }
        let payload = json!({
            "version": 1,
            "scripts": self.scripts,
        });
        if let Ok(text) = serde_json::to_string_pretty(&payload) {
            if let Err(e) = write_atomic_private(&self.file_path, text.as_bytes()) {
                tracing::warn!("[TTS Scripts] 저장 대본 파일 기록 실패: {e}");
            }
        }
    }

    fn evict_if_needed(&mut self) {
        while self.scripts.len() > MAX_SCRIPT_ENTRIES {
            let victim = self
                .scripts
                .iter()
                .filter(|(_, v)| {
                    !v.get("manuallyEdited")
                        .and_then(Value::as_bool)
                        .unwrap_or(false)
                })
                .min_by_key(|(_, v)| {
                    v.get("updatedAt")
                        .or_else(|| v.get("createdAt"))
                        .and_then(Value::as_u64)
                        .unwrap_or(0)
                })
                .map(|(k, _)| k.clone())
                .or_else(|| {
                    self.scripts
                        .iter()
                        .min_by_key(|(_, v)| {
                            v.get("updatedAt")
                                .or_else(|| v.get("createdAt"))
                                .and_then(Value::as_u64)
                                .unwrap_or(0)
                        })
                        .map(|(k, _)| k.clone())
                });
            let Some(vk) = victim else {
                break;
            };
            self.scripts.remove(&vk);
        }
    }

    pub fn get(&self, script_key: &str) -> Option<Value> {
        let k = script_key.trim();
        if k.is_empty() {
            return None;
        }
        self.scripts.get(k).cloned()
    }

    pub fn set(&mut self, script_key: &str, record: Value) -> Option<Value> {
        let mut obj = record.as_object().cloned().unwrap_or_default();
        let k = if !script_key.trim().is_empty() {
            script_key.trim().to_string()
        } else {
            val_str(obj.get("scriptKey")).trim().to_string()
        };
        let prev_created = self
            .scripts
            .get(&k)
            .and_then(|p| p.get("createdAt"))
            .and_then(Value::as_u64);
        let now = now_ms();
        obj.insert("scriptKey".into(), Value::String(k));
        if let Some(pc) = prev_created {
            obj.insert("createdAt".into(), json!(pc));
        } else if obj.get("createdAt").and_then(Value::as_u64).unwrap_or(0) == 0 {
            obj.insert("createdAt".into(), json!(now));
        }
        obj.insert("updatedAt".into(), json!(now));

        let norm = normalize_saved_tts_script_record(&Value::Object(obj), None)?;
        let sk = norm["scriptKey"].as_str()?.to_string();
        self.scripts.insert(sk, norm.clone());
        self.evict_if_needed();
        self.persist();
        Some(norm)
    }

    pub fn delete(&mut self, script_key: &str) -> bool {
        let k = script_key.trim();
        if k.is_empty() || self.scripts.remove(k).is_none() {
            return false;
        }
        self.persist();
        true
    }

    pub fn list(&self, bot_key: &str) -> Vec<Value> {
        let filter_bot = build_tts_bot_key_str(bot_key);
        let mut items: Vec<Value> = self
            .scripts
            .values()
            .filter(|rec| {
                filter_bot.is_empty()
                    || rec.get("botKey").and_then(Value::as_str) == Some(filter_bot.as_str())
            })
            .map(|rec| {
                json!({
                    "scriptKey": rec["scriptKey"],
                    "botKey": rec["botKey"],
                    "botName": rec["botName"],
                    "chatKey": rec["chatKey"],
                    "msgIndex": rec["msgIndex"],
                    "role": rec["role"],
                    "charName": rec["charName"],
                    "sourceTextPreview": rec["sourceTextPreview"],
                    "modelSpecId": rec["modelSpecId"],
                    "modeUsed": rec["modeUsed"],
                    "manuallyEdited": rec["manuallyEdited"],
                    "segmentCount": rec["segments"].as_array().map(Vec::len).unwrap_or(0),
                    "createdAt": rec["createdAt"],
                    "updatedAt": rec["updatedAt"],
                })
            })
            .collect();
        items.sort_by(|a, b| {
            let ta = a.get("updatedAt").and_then(Value::as_u64).unwrap_or(0);
            let tb = b.get("updatedAt").and_then(Value::as_u64).unwrap_or(0);
            tb.cmp(&ta)
        });
        items
    }

    pub fn clear(&mut self) {
        self.scripts.clear();
        self.persist();
    }
}
