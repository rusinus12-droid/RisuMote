// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! Persistent Phase 3B stores: PresetStore, OocStore, and ChatJournalStore.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use base64::Engine as _;
use rand::RngCore;
use risumote_core::atomic_fs::{resolve_read_file, resolve_read_path, write_atomic_private};
use risumote_core::config::RelayConfig;
use risumote_core::journal::{hash_chat_msg_digest, make_chat_journal_key};
use risumote_core::risup::decode_risup_preset;
use risumote_prompt::{
    build_ooc_auto_title, extract_legacy_ooc_turns, is_leave_preset_id, ChatHistoryMessage,
    OocThreadEntry, PresetData, LEAVE_PRESET_ID,
};
use risumote_router::messages::{compute_ua_turn_stats, parse_optional_number};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use crate::state::now_ms;

pub const PRESETS_FILE: &str = ".risumote-presets.json";
pub const LEGACY_PRESETS_FILE: &str = ".risustand-presets.json";
pub const OOC_STORE_FILE: &str = ".risumote-ooc-store.json";
pub const LEGACY_OOC_STORE_FILE: &str = ".risustand-ooc-store.json";
pub const CHAT_JOURNAL_FILE: &str = ".risumote-chat-journal.json";
pub const LEGACY_CHAT_JOURNAL_FILE: &str = ".risustand-chat-journal.json";
pub const PLUGIN_STORAGE_FILE: &str = ".risumote-plugin-storage.json";
const JOURNAL_MAX_ENTRIES: usize = 120;

pub fn new_uuid_v4() -> String {
    let mut b = [0u8; 16];
    rand::thread_rng().fill_bytes(&mut b);
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    format!(
        "{:02x}{:02x}{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7], b[8], b[9], b[10], b[11], b[12], b[13], b[14], b[15]
    )
}

fn new_hex_id(bytes: usize) -> String {
    let mut b = vec![0u8; bytes];
    rand::thread_rng().fill_bytes(&mut b);
    hex::encode(b)
}

fn normalize_preset_sampling(parsed: &Value) -> (Option<f64>, Option<u64>) {
    let raw_temp = parse_optional_number(parsed.get("temperature"));
    let temperature = raw_temp.map(|t| {
        if t > 2.0 {
            ((t / 100.0) * 1000.0).round() / 1000.0
        } else {
            t
        }
    });
    let max_resp = parse_optional_number(parsed.get("maxResponse"))
        .filter(|&m| m > 0.0)
        .map(|m| m.floor() as u64);
    (temperature, max_resp)
}

#[derive(Debug, Clone)]
pub struct BundledLeavePreset {
    pub preset: PresetData,
    pub raw_risup: Vec<u8>,
    pub html_path: PathBuf,
    pub has_guide: bool,
    pub filename: String,
}

#[derive(Debug, Clone)]
pub struct PresetStore {
    root_dir: PathBuf,
    presets_path: PathBuf,
    persist_disabled: bool,
    custom_presets: Vec<Value>,
}

impl PresetStore {
    pub fn load(root_dir: &Path, persist_disabled: bool) -> Self {
        let presets_path = root_dir.join(PRESETS_FILE);
        let read_path = resolve_read_path(root_dir, PRESETS_FILE, LEGACY_PRESETS_FILE);
        let mut custom_presets = Vec::new();
        if let Ok(raw) = fs::read_to_string(&read_path) {
            if let Ok(Value::Array(items)) = serde_json::from_str::<Value>(&raw) {
                custom_presets = items
                    .into_iter()
                    .filter(|p| {
                        p.get("id")
                            .and_then(Value::as_str)
                            .is_some_and(|s| !s.is_empty())
                            && p.get("promptTemplate").is_some_and(Value::is_array)
                    })
                    .collect();
            }
        }
        Self {
            root_dir: root_dir.to_path_buf(),
            presets_path,
            persist_disabled,
            custom_presets,
        }
    }

    fn save_custom(&self) {
        if self.persist_disabled {
            return;
        }
        if let Ok(body) = serde_json::to_string_pretty(&self.custom_presets) {
            if let Err(e) = write_atomic_private(&self.presets_path, body.as_bytes()) {
                tracing::warn!("[Presets] 커스텀 프리셋 저장 실패: {e}");
            }
        }
    }

    pub fn load_bundled_leave_preset(&self) -> Option<BundledLeavePreset> {
        let risup_path = self
            .root_dir
            .join("prompt")
            .join("Leave_RisuAI_Preset.risup");
        let html_path = self
            .root_dir
            .join("prompt")
            .join("Leave_RisuAI_Preset.html");
        let raw_risup = fs::read(&risup_path).ok()?;
        let parsed = decode_risup_preset(&raw_risup).ok()?;
        let has_guide = html_path.is_file();
        let (temperature, max_response) = normalize_preset_sampling(&parsed);

        let name = parsed
            .get("name")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .unwrap_or("Leave — Wandering Librarian Engine r2")
            .to_string();
        let toggle_syntax = parsed
            .get("customPromptTemplateToggle")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let default_vars = parsed
            .get("templateDefaultVariables")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let global_note = parsed
            .get("globalNote")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let main_prompt = parsed
            .get("mainPrompt")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let jailbreak = parsed
            .get("jailbreak")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();

        let mut preset: PresetData = match serde_json::from_value(parsed) {
            Ok(p) => p,
            Err(e) => {
                tracing::warn!("[Presets] bundled Leave PresetData 역직렬화 실패: {e}");
                PresetData::default()
            }
        };
        preset.id = LEAVE_PRESET_ID.to_string();
        preset.name = name;
        preset.toggle_syntax = toggle_syntax.clone();
        preset.custom_prompt_template_toggle = toggle_syntax;
        preset.default_variables = default_vars.clone();
        preset.template_default_variables = default_vars;
        preset.global_note = global_note;
        preset.main_prompt = main_prompt;
        preset.jailbreak = jailbreak;
        preset.temperature = temperature;
        preset.max_response = max_response;

        Some(BundledLeavePreset {
            preset,
            raw_risup,
            html_path,
            has_guide,
            filename: "Leave_RisuAI_Preset.risup".to_string(),
        })
    }

    pub fn list_direct_presets(&self) -> Vec<Value> {
        let mut out = vec![json!({
            "id": "off",
            "name": "사용 안 함 (기본 간이 프롬프트)",
            "kind": "off",
            "templateCount": 0,
            "hasToggles": false,
        })];

        if let Some(leave) = self.load_bundled_leave_preset() {
            out.push(json!({
                "id": "bundled:leave",
                "name": format!("🍃 {} (내장 .risup)", leave.preset.name),
                "kind": "bundled",
                "templateCount": leave.preset.prompt_template.len(),
                "hasToggles": !leave.preset.toggle_syntax.is_empty(),
            }));
        }

        for p in &self.custom_presets {
            let cid = p.get("id").and_then(Value::as_str).unwrap_or("");
            let name = p
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or("Custom Preset");
            let filename = p.get("filename").and_then(Value::as_str).unwrap_or("");
            let tpl_len = p
                .get("promptTemplate")
                .and_then(Value::as_array)
                .map_or(0, Vec::len);
            let has_toggles = p
                .get("customPromptTemplateToggle")
                .and_then(Value::as_str)
                .is_some_and(|s| !s.is_empty());
            out.push(json!({
                "id": format!("custom:{cid}"),
                "customId": cid,
                "name": format!("📄 {name}"),
                "filename": filename,
                "kind": "custom",
                "templateCount": tpl_len,
                "hasToggles": has_toggles,
            }));
        }

        out
    }

    pub fn resolve_direct_preset(&self, preset_id: &str) -> Option<PresetData> {
        let id = preset_id.trim();
        if id.is_empty() || id == "off" {
            return None;
        }
        if id == "bundled:leave" {
            return self.load_bundled_leave_preset().map(|b| b.preset);
        }
        if let Some(cid) = id.strip_prefix("custom:") {
            let raw = self
                .custom_presets
                .iter()
                .find(|p| p.get("id").and_then(Value::as_str) == Some(cid))?;
            return match serde_json::from_value(raw.clone()) {
                Ok(p) => Some(p),
                Err(e) => {
                    tracing::warn!("[Presets] custom PresetData({cid}) 역직렬화 실패: {e}");
                    None
                }
            };
        }
        None
    }

    pub fn sync_direct_preset_toggles(&self, cfg: &mut RelayConfig) -> bool {
        let mut changed = false;
        let active_direct_id = if cfg.direct_preset_id.trim().is_empty() {
            "bundled:leave".to_string()
        } else {
            cfg.direct_preset_id.trim().to_string()
        };

        if let Some(leave) = self.load_bundled_leave_preset() {
            if !leave.preset.toggle_syntax.trim().is_empty() {
                let next_name = format!("🍃 {}", leave.preset.name);
                let should_enable = active_direct_id == "bundled:leave";
                let existing_idx = cfg.preset_toggles.iter().position(|pt| {
                    pt.get("id")
                        .and_then(Value::as_str)
                        .is_some_and(is_leave_preset_id)
                        || pt.get("parentPresetId").and_then(Value::as_str) == Some("bundled:leave")
                });
                if let Some(idx) = existing_idx {
                    if let Some(obj) = cfg.preset_toggles[idx].as_object_mut() {
                        if obj.get("id").and_then(Value::as_str) != Some(LEAVE_PRESET_ID) {
                            obj.insert(
                                "id".to_string(),
                                Value::String(LEAVE_PRESET_ID.to_string()),
                            );
                            changed = true;
                        }
                        if obj.get("parentPresetId").and_then(Value::as_str)
                            != Some("bundled:leave")
                        {
                            obj.insert(
                                "parentPresetId".to_string(),
                                Value::String("bundled:leave".to_string()),
                            );
                            changed = true;
                        }
                        if obj.get("syntax").and_then(Value::as_str)
                            != Some(leave.preset.toggle_syntax.as_str())
                        {
                            obj.insert(
                                "syntax".to_string(),
                                Value::String(leave.preset.toggle_syntax.clone()),
                            );
                            changed = true;
                        }
                        if obj.get("name").and_then(Value::as_str) != Some(next_name.as_str()) {
                            obj.insert("name".to_string(), Value::String(next_name));
                            changed = true;
                        }
                        if obj.get("enabled").and_then(Value::as_bool) != Some(should_enable) {
                            obj.insert("enabled".to_string(), Value::Bool(should_enable));
                            changed = true;
                        }
                    }
                    let mut seen_idx = 0usize;
                    let before_dedupe = cfg.preset_toggles.len();
                    cfg.preset_toggles.retain(|pt| {
                        let is_leave_entry = pt
                            .get("id")
                            .and_then(Value::as_str)
                            .is_some_and(is_leave_preset_id)
                            || pt.get("parentPresetId").and_then(Value::as_str)
                                == Some("bundled:leave");
                        if !is_leave_entry {
                            return true;
                        }
                        let keep = seen_idx == 0;
                        seen_idx += 1;
                        keep
                    });
                    if cfg.preset_toggles.len() != before_dedupe {
                        changed = true;
                    }
                } else {
                    cfg.preset_toggles.insert(
                        0,
                        json!({
                            "id": LEAVE_PRESET_ID,
                            "parentPresetId": "bundled:leave",
                            "name": next_name,
                            "enabled": should_enable,
                            "syntax": leave.preset.toggle_syntax,
                        }),
                    );
                    changed = true;
                }
            }
        }

        let valid_custom_ids: BTreeSet<String> = self
            .custom_presets
            .iter()
            .filter_map(|p| p.get("id").and_then(Value::as_str).map(ToString::to_string))
            .collect();

        let before_len = cfg.preset_toggles.len();
        cfg.preset_toggles.retain(|pt| {
            let Some(obj) = pt.as_object() else {
                return false;
            };
            if let Some(pid) = obj.get("parentPresetId").and_then(Value::as_str) {
                if let Some(cid) = pid.strip_prefix("custom:") {
                    return valid_custom_ids.contains(cid);
                }
            }
            true
        });
        if cfg.preset_toggles.len() != before_len {
            changed = true;
        }

        for cp in &self.custom_presets {
            let Some(cid) = cp
                .get("id")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
            else {
                continue;
            };
            let parent_id = format!("custom:{cid}");
            let pt_id = format!("pt-{cid}");
            let syntax_str = cp
                .get("customPromptTemplateToggle")
                .and_then(Value::as_str)
                .unwrap_or("");
            let auto_reg = cp.get("autoRegisterToggle").and_then(Value::as_bool) != Some(false);
            let existing_idx = cfg
                .preset_toggles
                .iter()
                .position(|pt| pt.get("id").and_then(Value::as_str) == Some(pt_id.as_str()));

            if !syntax_str.trim().is_empty() && auto_reg {
                let cp_name = cp.get("name").and_then(Value::as_str).unwrap_or("Custom");
                let next_name = format!("📄 {cp_name}");
                let should_enable = active_direct_id == parent_id;
                if let Some(idx) = existing_idx {
                    if let Some(obj) = cfg.preset_toggles[idx].as_object_mut() {
                        if obj.get("parentPresetId").and_then(Value::as_str)
                            != Some(parent_id.as_str())
                        {
                            obj.insert("parentPresetId".into(), Value::String(parent_id));
                            changed = true;
                        }
                        if obj.get("name").and_then(Value::as_str) != Some(next_name.as_str()) {
                            obj.insert("name".into(), Value::String(next_name));
                            changed = true;
                        }
                        if obj.get("syntax").and_then(Value::as_str) != Some(syntax_str) {
                            obj.insert("syntax".into(), Value::String(syntax_str.to_string()));
                            changed = true;
                        }
                        if obj.get("enabled").and_then(Value::as_bool) != Some(should_enable) {
                            obj.insert("enabled".into(), Value::Bool(should_enable));
                            changed = true;
                        }
                    }
                } else {
                    cfg.preset_toggles.insert(
                        0,
                        json!({
                            "id": pt_id,
                            "parentPresetId": parent_id,
                            "name": next_name,
                            "enabled": should_enable,
                            "syntax": syntax_str,
                        }),
                    );
                    changed = true;
                }
            } else if let Some(idx) = existing_idx {
                if let Some(obj) = cfg.preset_toggles[idx].as_object_mut() {
                    if obj
                        .get("parentPresetId")
                        .and_then(Value::as_str)
                        .is_none_or(str::is_empty)
                    {
                        obj.insert("parentPresetId".into(), Value::String(parent_id));
                        changed = true;
                    }
                }
            }
        }

        for pt in &mut cfg.preset_toggles {
            let Some(obj) = pt.as_object_mut() else {
                continue;
            };
            let has_parent = obj
                .get("parentPresetId")
                .and_then(Value::as_str)
                .is_some_and(|s| !s.is_empty());
            if !has_parent {
                if obj
                    .get("id")
                    .and_then(Value::as_str)
                    .is_some_and(is_leave_preset_id)
                {
                    obj.insert(
                        "parentPresetId".into(),
                        Value::String("bundled:leave".into()),
                    );
                    changed = true;
                } else if let Some(cid) = obj
                    .get("id")
                    .and_then(Value::as_str)
                    .and_then(|s| s.strip_prefix("pt-"))
                {
                    if valid_custom_ids.contains(cid) {
                        obj.insert(
                            "parentPresetId".into(),
                            Value::String(format!("custom:{cid}")),
                        );
                        changed = true;
                    }
                }
            }
            if let Some(pid) = obj.get("parentPresetId").and_then(Value::as_str) {
                let should_enable = pid == active_direct_id;
                if obj.get("enabled").and_then(Value::as_bool) != Some(should_enable) {
                    obj.insert("enabled".into(), Value::Bool(should_enable));
                    changed = true;
                }
            }
        }

        changed
    }

    pub fn add_custom_preset_from_payload(
        &mut self,
        filename: &str,
        data_base64: &str,
        json_object: Option<&Value>,
        register_toggle: bool,
    ) -> Result<(String, Option<Value>), String> {
        let clean_name = filename.trim();
        let parsed = if let Some(obj) = json_object.filter(|v| v.is_object()) {
            obj.clone()
        } else {
            let b64 = data_base64.trim();
            if b64.is_empty() {
                return Err("프리셋 파일 데이터가 비어 있습니다.".into());
            }
            let cleaned: String = b64.chars().filter(|c| !c.is_whitespace()).collect();
            let buf = base64::engine::general_purpose::STANDARD
                .decode(cleaned)
                .map_err(|_| "프리셋 파일 디코딩에 실패했습니다.".to_string())?;
            if buf.is_empty() {
                return Err("프리셋 파일 디코딩에 실패했습니다.".into());
            }
            if clean_name.to_ascii_lowercase().ends_with(".json") {
                serde_json::from_slice::<Value>(&buf)
                    .map_err(|e| format!("JSON 프리셋 파싱 실패: {e}"))?
            } else {
                decode_risup_preset(&buf).map_err(|e| e.to_string())?
            }
        };

        let mut entry = sanitize_uploaded_preset_entry(&parsed, clean_name)?;
        if let Some(obj) = entry.as_object_mut() {
            obj.insert("autoRegisterToggle".into(), Value::Bool(register_toggle));
        }
        let cid = entry
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        self.custom_presets.push(entry);
        self.save_custom();
        let full_id = format!("custom:{cid}");
        let summary = self
            .list_direct_presets()
            .into_iter()
            .find(|p| p.get("id").and_then(Value::as_str) == Some(full_id.as_str()));
        Ok((full_id, summary))
    }

    pub fn delete_custom_preset(&mut self, raw_id: &str) -> Option<String> {
        let cid = raw_id.strip_prefix("custom:").unwrap_or(raw_id);
        let before = self.custom_presets.len();
        self.custom_presets
            .retain(|p| p.get("id").and_then(Value::as_str) != Some(cid));
        if self.custom_presets.len() == before {
            return None;
        }
        self.save_custom();
        Some(cid.to_string())
    }
}

fn sanitize_uploaded_preset_entry(parsed: &Value, filename: &str) -> Result<Value, String> {
    let Some(obj) = parsed.as_object() else {
        return Err("올바른 RisuAI 프리셋 형식이 아닙니다.".into());
    };
    let mut prompt_template: Vec<Value> = obj
        .get("promptTemplate")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let main_prompt = obj
        .get("mainPrompt")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let global_note = obj
        .get("globalNote")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let jailbreak = obj
        .get("jailbreak")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();

    if prompt_template.is_empty()
        && (!main_prompt.is_empty() || !global_note.is_empty() || !jailbreak.is_empty())
    {
        if !main_prompt.is_empty() {
            prompt_template.push(json!({
                "type": "plain",
                "type2": "main",
                "role": "system",
                "text": main_prompt,
            }));
        }
        prompt_template.push(json!({ "type": "persona" }));
        prompt_template.push(json!({ "type": "description" }));
        prompt_template.push(json!({ "type": "lorebook" }));
        prompt_template.push(json!({ "type": "authornote" }));
        prompt_template.push(json!({ "type": "chat", "rangeStart": 0, "rangeEnd": "end" }));
        if !global_note.is_empty() {
            prompt_template.push(json!({
                "type": "plain",
                "type2": "globalNote",
                "role": "system",
                "text": global_note,
            }));
        }
        if !jailbreak.is_empty() {
            prompt_template.push(json!({
                "type": "jailbreak",
                "role": "system",
                "text": jailbreak,
            }));
        }
    }

    if prompt_template.is_empty() {
        return Err("프리셋에 promptTemplate 또는 mainPrompt가 없습니다.".into());
    }

    let stripped_fn = filename
        .strip_suffix(".risup")
        .or_else(|| filename.strip_suffix(".RISUP"))
        .or_else(|| filename.strip_suffix(".json"))
        .or_else(|| filename.strip_suffix(".JSON"))
        .unwrap_or(filename);
    let raw_name = obj
        .get("name")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(if stripped_fn.is_empty() {
            "Custom Preset"
        } else {
            stripped_fn
        })
        .trim();
    let base_name: String = raw_name.chars().take(120).collect();
    let safe_fn: String = filename.chars().take(160).collect();
    let (temperature, max_response) = normalize_preset_sampling(parsed);

    let sanitized_tpl: Vec<Value> = prompt_template
        .into_iter()
        .map(|it| {
            let mut m = Map::new();
            let it_obj = it.as_object();
            m.insert(
                "type".into(),
                Value::String(
                    it_obj
                        .and_then(|o| o.get("type"))
                        .and_then(Value::as_str)
                        .unwrap_or("plain")
                        .to_string(),
                ),
            );
            for k in ["type2", "role", "role2", "name", "text", "innerFormat"] {
                if let Some(v) = it_obj.and_then(|o| o.get(k)) {
                    if let Some(s) = v.as_str() {
                        if k == "text" || !s.is_empty() {
                            m.insert(k.into(), Value::String(s.to_string()));
                        }
                    } else if k == "text" && !v.is_null() {
                        m.insert(k.into(), Value::String(v.to_string()));
                    }
                }
            }
            for k in ["rangeStart", "rangeEnd"] {
                if let Some(v) = it_obj.and_then(|o| o.get(k)).filter(|v| !v.is_null()) {
                    m.insert(k.into(), v.clone());
                }
            }
            Value::Object(m)
        })
        .collect();

    let mut out = Map::new();
    out.insert(
        "id".into(),
        Value::String(format!("custom-{}", new_hex_id(6))),
    );
    out.insert("name".into(), Value::String(base_name));
    out.insert("filename".into(), Value::String(safe_fn));
    out.insert("createdAt".into(), json!(now_ms()));
    out.insert("promptTemplate".into(), Value::Array(sanitized_tpl));
    out.insert(
        "customPromptTemplateToggle".into(),
        Value::String(
            obj.get("customPromptTemplateToggle")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
        ),
    );
    out.insert(
        "templateDefaultVariables".into(),
        Value::String(
            obj.get("templateDefaultVariables")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
        ),
    );
    out.insert(
        "autoRegisterToggle".into(),
        Value::Bool(obj.get("autoRegisterToggle").and_then(Value::as_bool) != Some(false)),
    );
    out.insert("globalNote".into(), Value::String(global_note));
    out.insert("mainPrompt".into(), Value::String(main_prompt));
    out.insert("jailbreak".into(), Value::String(jailbreak));
    if let Some(t) = temperature {
        out.insert("temperature".into(), json!(t));
    }
    if let Some(m) = max_response {
        out.insert("maxResponse".into(), json!(m));
    }
    Ok(Value::Object(out))
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct OocStoredEntry {
    #[serde(deserialize_with = "risumote_core::lenient_serde::string_or_default")]
    pub id: String,
    #[serde(deserialize_with = "risumote_core::lenient_serde::string_or_default")]
    pub title: String,
    #[serde(deserialize_with = "risumote_core::lenient_serde::string_or_default")]
    pub question: String,
    #[serde(deserialize_with = "risumote_core::lenient_serde::string_or_default")]
    pub answer: String,
    #[serde(deserialize_with = "risumote_core::lenient_serde::string_or_default")]
    pub persona_mode: String,
    #[serde(deserialize_with = "risumote_core::lenient_serde::bool_or_default")]
    pub include_in_context: bool,
    #[serde(deserialize_with = "risumote_core::lenient_serde::string_or_default")]
    pub source: String,
    #[serde(deserialize_with = "risumote_core::lenient_serde::vec_string_or_default")]
    pub legacy_msg_ids: Vec<String>,
    #[serde(deserialize_with = "risumote_core::lenient_serde::u64_or_default")]
    pub created_at: u64,
    #[serde(deserialize_with = "risumote_core::lenient_serde::u64_or_default")]
    pub updated_at: u64,
}

impl Default for OocStoredEntry {
    fn default() -> Self {
        Self {
            id: String::new(),
            title: String::new(),
            question: String::new(),
            answer: String::new(),
            persona_mode: "1".to_string(),
            include_in_context: false,
            source: "drawer".to_string(),
            legacy_msg_ids: Vec::new(),
            created_at: 0,
            updated_at: 0,
        }
    }
}

impl OocStoredEntry {
    pub fn to_prompt_entry(&self) -> OocThreadEntry {
        OocThreadEntry {
            user_msg_index: -1,
            user_chat_id: String::new(),
            question: self.question.clone(),
            assistant_msg_index: -1,
            assistant_chat_id: String::new(),
            answer: self.answer.clone(),
            title: self.title.clone(),
            include_in_context: self.include_in_context,
            time: self.created_at as i64,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct OocRoomRecord {
    #[serde(deserialize_with = "risumote_core::lenient_serde::string_or_default")]
    pub key: String,
    #[serde(deserialize_with = "risumote_core::lenient_serde::string_or_default")]
    pub cha_id: String,
    #[serde(deserialize_with = "risumote_core::lenient_serde::string_or_default")]
    pub chat_id: String,
    #[serde(deserialize_with = "risumote_core::lenient_serde::string_or_default")]
    pub char_name: String,
    #[serde(deserialize_with = "risumote_core::lenient_serde::string_or_default")]
    pub chat_name: String,
    #[serde(deserialize_with = "risumote_core::lenient_serde::vec_skip_invalid")]
    pub entries: Vec<OocStoredEntry>,
    #[serde(deserialize_with = "risumote_core::lenient_serde::u64_or_default")]
    pub updated_at: u64,
}

#[derive(Debug, Clone)]
pub struct OocRoomMeta {
    pub key: String,
    pub cha_id: String,
    pub chat_id: String,
    pub char_index: isize,
    pub chat_index: isize,
    pub char_name: String,
    pub chat_name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct OocStoreDisk {
    #[serde(deserialize_with = "risumote_core::lenient_serde::u32_or_default")]
    version: u32,
    #[serde(deserialize_with = "risumote_core::lenient_serde::btree_map_skip_invalid")]
    rooms: BTreeMap<String, OocRoomRecord>,
}

impl Default for OocStoreDisk {
    fn default() -> Self {
        Self {
            version: 1,
            rooms: BTreeMap::new(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct OocStore {
    path: PathBuf,
    persist_disabled: bool,
    disk: OocStoreDisk,
}

impl OocStore {
    pub fn load(root_dir: &Path, persist_disabled: bool) -> Self {
        let path = root_dir.join(OOC_STORE_FILE);
        let read_path = resolve_read_path(root_dir, OOC_STORE_FILE, LEGACY_OOC_STORE_FILE);
        let disk = match fs::read_to_string(&read_path) {
            Ok(s) => match serde_json::from_str::<Value>(&s) {
                Ok(val) => serde_json::from_value::<OocStoreDisk>(val).unwrap_or_else(|e| {
                    tracing::warn!("[OocStore] {} 로드 실패: {e}", read_path.display());
                    OocStoreDisk::default()
                }),
                Err(e) => {
                    tracing::warn!("[OocStore] {} JSON 파싱 실패: {e}", read_path.display());
                    OocStoreDisk::default()
                }
            },
            Err(_) => OocStoreDisk::default(),
        };
        Self {
            path,
            persist_disabled,
            disk,
        }
    }

    fn save(&self) {
        if self.persist_disabled {
            return;
        }
        if let Ok(body) = serde_json::to_string_pretty(&self.disk) {
            if let Err(e) = write_atomic_private(&self.path, body.as_bytes()) {
                tracing::warn!("[OocStore] 저장 실패: {e}");
            }
        }
    }

    pub fn resolve_room_meta(
        &self,
        char_index: isize,
        chat_index: isize,
        catalog: &Value,
        snap: Option<&Value>,
        char_obj: Option<&Value>,
        chat_obj: Option<&Value>,
    ) -> OocRoomMeta {
        let ci = if char_index >= 0 {
            char_index
        } else {
            snap.and_then(|s| s.get("charIndex"))
                .and_then(Value::as_i64)
                .map(|n| n as isize)
                .unwrap_or(-1)
        };
        let chi = if chat_index >= 0 {
            chat_index
        } else {
            snap.and_then(|s| s.get("chatIndex"))
                .and_then(Value::as_i64)
                .map(|n| n as isize)
                .unwrap_or(0)
        };
        let meta = resolve_chat_meta_core(ci, chi, catalog, snap, char_obj, chat_obj, None);
        let snap_match = snap
            .and_then(|s| s.get("charIndex"))
            .and_then(Value::as_i64)
            .is_some_and(|v| v as isize == ci);
        let snap_chat_match = snap_match
            && snap
                .and_then(|s| s.get("chatIndex"))
                .and_then(Value::as_i64)
                .is_some_and(|v| v as isize == chi);

        let cha_id = if !meta.cha_id.is_empty() {
            meta.cha_id
        } else if snap_match {
            snap.and_then(|s| s.get("charContext"))
                .and_then(|c| c.get("charId"))
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_string()
        } else if ci >= 0 {
            format!("idx:{ci}")
        } else {
            "default".to_string()
        };
        let cha_id = if cha_id.is_empty() {
            if ci >= 0 {
                format!("idx:{ci}")
            } else {
                "default".to_string()
            }
        } else {
            cha_id
        };

        let chat_id = if !meta.chat_id.is_empty() {
            meta.chat_id
        } else if snap_chat_match {
            snap.and_then(|s| s.get("chatUuid"))
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string)
                .unwrap_or_else(|| format!("chat:{chi}"))
        } else {
            format!("chat:{chi}")
        };

        let key = make_chat_journal_key(&cha_id, &chat_id);
        OocRoomMeta {
            key,
            cha_id,
            chat_id,
            char_index: ci,
            chat_index: chi,
            char_name: meta.char_name,
            chat_name: meta.chat_name,
        }
    }

    fn ensure_room_mut(&mut self, meta: &OocRoomMeta) -> &mut OocRoomRecord {
        let entry = self
            .disk
            .rooms
            .entry(meta.key.clone())
            .or_insert_with(|| OocRoomRecord {
                key: meta.key.clone(),
                cha_id: meta.cha_id.clone(),
                chat_id: meta.chat_id.clone(),
                char_name: meta.char_name.clone(),
                chat_name: meta.chat_name.clone(),
                entries: Vec::new(),
                updated_at: now_ms(),
            });
        if !meta.char_name.is_empty() {
            entry.char_name = meta.char_name.clone();
        }
        if !meta.chat_name.is_empty() {
            entry.chat_name = meta.chat_name.clone();
        }
        entry
    }

    pub fn get_room_entries(&self, key: &str) -> Vec<OocStoredEntry> {
        self.disk
            .rooms
            .get(key)
            .map(|r| r.entries.clone())
            .unwrap_or_default()
    }

    pub fn get_selected_entries(&self, key: &str) -> Vec<OocThreadEntry> {
        self.get_room_entries(key)
            .into_iter()
            .filter(|e| e.include_in_context)
            .map(|e| e.to_prompt_entry())
            .collect()
    }

    pub fn get_summary_for_snapshot(
        &self,
        snap: &Value,
        catalog: &Value,
        journal: &ChatJournalStore,
    ) -> Value {
        let c_idx = snap.get("charIndex").and_then(Value::as_i64).unwrap_or(-1) as isize;
        if c_idx < 0 {
            return json!({
                "roomKey": "",
                "totalCount": 0,
                "activeCount": 0,
                "legacyCount": 0,
            });
        }
        let ch_idx = snap.get("chatIndex").and_then(Value::as_i64).unwrap_or(0) as isize;
        let meta = self.resolve_room_meta(c_idx, ch_idx, catalog, Some(snap), None, None);
        let entries = self.get_room_entries(&meta.key);
        let active_count = entries.iter().filter(|e| e.include_in_context).count();

        let snap_msgs = snap
            .get("messages")
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        let j_msgs = journal
            .get_entry(&meta.key)
            .and_then(|e| e.chat_obj.get("message"))
            .and_then(Value::as_array);
        let raw_msgs = match j_msgs {
            Some(jm) if jm.len() >= snap_msgs.len() => jm.as_slice(),
            _ => snap_msgs,
        };
        let typed_msgs: Vec<ChatHistoryMessage> = raw_msgs
            .iter()
            .filter_map(|v| serde_json::from_value::<ChatHistoryMessage>(v.clone()).ok())
            .collect();
        let legacy_count = extract_legacy_ooc_turns(&typed_msgs).len();
        json!({
            "roomKey": meta.key,
            "totalCount": entries.len(),
            "activeCount": active_count,
            "legacyCount": legacy_count,
        })
    }

    pub fn add_entry(&mut self, meta: &OocRoomMeta, spec: NewOocEntry<'_>) -> OocStoredEntry {
        let now = now_ms();
        let clean_q = spec.question.trim().to_string();
        let clean_a = spec.answer.trim().to_string();
        let clean_title = if spec.title.trim().is_empty() {
            build_ooc_auto_title(&clean_q, &clean_a)
        } else {
            spec.title.trim().to_string()
        };
        let entry = OocStoredEntry {
            id: new_uuid_v4(),
            title: clean_title,
            question: clean_q,
            answer: clean_a,
            persona_mode: if spec.persona_mode.is_empty() {
                "1".to_string()
            } else {
                spec.persona_mode.to_string()
            },
            include_in_context: spec.include_in_context,
            source: if spec.source.is_empty() {
                "drawer".to_string()
            } else {
                spec.source.to_string()
            },
            legacy_msg_ids: Vec::new(),
            created_at: now,
            updated_at: now,
        };
        {
            let room = self.ensure_room_mut(meta);
            room.entries.push(entry.clone());
            room.updated_at = now;
        }
        self.save();
        entry
    }

    pub fn update_entry(
        &mut self,
        key: &str,
        id: &str,
        title: Option<&str>,
        question: Option<&str>,
        answer: Option<&str>,
        include_in_context: Option<bool>,
    ) -> Result<(OocStoredEntry, Vec<OocStoredEntry>, usize), String> {
        let room = self
            .disk
            .rooms
            .get_mut(key)
            .ok_or_else(|| "OOC 보관함을 찾을 수 없습니다.".to_string())?;
        let idx = room
            .entries
            .iter()
            .position(|e| e.id == id)
            .ok_or_else(|| "수정할 OOC 항목을 찾을 수 없습니다.".to_string())?;
        if let Some(q) = question {
            room.entries[idx].question = q.trim().to_string();
        }
        if let Some(a) = answer {
            room.entries[idx].answer = a.trim().to_string();
        }
        if let Some(t) = title {
            let trimmed = t.trim();
            room.entries[idx].title = if trimmed.is_empty() {
                build_ooc_auto_title(&room.entries[idx].question, &room.entries[idx].answer)
            } else {
                trimmed.to_string()
            };
        }
        if let Some(inc) = include_in_context {
            room.entries[idx].include_in_context = inc;
        }
        let now = now_ms();
        room.entries[idx].updated_at = now;
        room.updated_at = now;
        let entry = room.entries[idx].clone();
        let entries = room.entries.clone();
        let active_count = entries.iter().filter(|e| e.include_in_context).count();
        self.save();
        Ok((entry, entries, active_count))
    }

    pub fn toggle_entry(
        &mut self,
        key: &str,
        id: &str,
        include_in_context: Option<bool>,
    ) -> Result<(Vec<OocStoredEntry>, usize), String> {
        let room = self
            .disk
            .rooms
            .get_mut(key)
            .ok_or_else(|| "OOC 보관함을 찾을 수 없습니다.".to_string())?;
        let entry = room
            .entries
            .iter_mut()
            .find(|e| e.id == id)
            .ok_or_else(|| "OOC 항목을 찾을 수 없습니다.".to_string())?;
        entry.include_in_context = include_in_context.unwrap_or(!entry.include_in_context);
        let now = now_ms();
        entry.updated_at = now;
        room.updated_at = now;
        let entries = room.entries.clone();
        let active_count = entries.iter().filter(|e| e.include_in_context).count();
        self.save();
        Ok((entries, active_count))
    }

    pub fn toggle_all(
        &mut self,
        key: &str,
        include_in_context: bool,
    ) -> (Vec<OocStoredEntry>, usize) {
        let Some(room) = self.disk.rooms.get_mut(key) else {
            return (Vec::new(), 0);
        };
        let now = now_ms();
        for entry in &mut room.entries {
            entry.include_in_context = include_in_context;
            entry.updated_at = now;
        }
        room.updated_at = now;
        let entries = room.entries.clone();
        let active_count = entries.iter().filter(|e| e.include_in_context).count();
        self.save();
        (entries, active_count)
    }

    pub fn delete_entry(
        &mut self,
        key: &str,
        id: &str,
    ) -> Result<(Vec<OocStoredEntry>, usize), String> {
        let room = self
            .disk
            .rooms
            .get_mut(key)
            .ok_or_else(|| "OOC 보관함을 찾을 수 없습니다.".to_string())?;
        let before = room.entries.len();
        room.entries.retain(|e| e.id != id);
        if room.entries.len() == before {
            return Err("삭제할 OOC 항목을 찾을 수 없습니다.".into());
        }
        room.updated_at = now_ms();
        let entries = room.entries.clone();
        let active_count = entries.iter().filter(|e| e.include_in_context).count();
        self.save();
        Ok((entries, active_count))
    }

    pub fn migrate_legacy_turns(
        &mut self,
        meta: &OocRoomMeta,
        legacy_turns: &[OocThreadEntry],
        include_in_context: bool,
    ) -> (usize, Vec<OocStoredEntry>, usize) {
        let room = self.ensure_room_mut(meta);
        let mut existing_msg_ids = BTreeSet::new();
        let mut existing_text_keys = BTreeSet::new();
        for e in &room.entries {
            for mid in &e.legacy_msg_ids {
                if !mid.is_empty() {
                    existing_msg_ids.insert(mid.clone());
                }
            }
            existing_text_keys.insert(format!("{}::{}", e.question.trim(), e.answer.trim()));
        }

        let now = now_ms();
        let mut migrated_count = 0usize;
        for lt in legacy_turns {
            if lt.answer.trim().is_empty() {
                continue;
            }
            let mut msg_ids = Vec::new();
            if !lt.user_chat_id.is_empty() {
                msg_ids.push(lt.user_chat_id.clone());
            }
            if !lt.assistant_chat_id.is_empty() {
                msg_ids.push(lt.assistant_chat_id.clone());
            }
            let text_key = format!("{}::{}", lt.question.trim(), lt.answer.trim());
            let dup_by_id =
                !msg_ids.is_empty() && msg_ids.iter().any(|id| existing_msg_ids.contains(id));
            let dup_by_text = existing_text_keys.contains(&text_key);
            if dup_by_id || dup_by_text {
                continue;
            }
            let created_at = if lt.time > 0 { lt.time as u64 } else { now };
            room.entries.push(OocStoredEntry {
                id: new_uuid_v4(),
                title: build_ooc_auto_title(&lt.question, &lt.answer),
                question: lt.question.trim().to_string(),
                answer: lt.answer.trim().to_string(),
                persona_mode: "1".to_string(),
                include_in_context,
                source: "migrated".to_string(),
                legacy_msg_ids: msg_ids.clone(),
                created_at,
                updated_at: now,
            });
            for mid in msg_ids {
                existing_msg_ids.insert(mid);
            }
            existing_text_keys.insert(text_key);
            migrated_count += 1;
        }
        if migrated_count > 0 {
            room.updated_at = now_ms();
        }
        let entries = room.entries.clone();
        let active_count = entries.iter().filter(|e| e.include_in_context).count();
        if migrated_count > 0 {
            self.save();
        }
        (migrated_count, entries, active_count)
    }

    pub fn drop_chat(&mut self, cha_id: &str, chat_id: &str) -> bool {
        let key = make_chat_journal_key(cha_id, chat_id);
        if self.disk.rooms.remove(&key).is_some() {
            self.save();
            true
        } else {
            false
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct JournalEntry {
    #[serde(deserialize_with = "risumote_core::lenient_serde::string_or_default")]
    pub key: String,
    #[serde(deserialize_with = "risumote_core::lenient_serde::string_or_default")]
    pub cha_id: String,
    #[serde(deserialize_with = "risumote_core::lenient_serde::isize_or_default")]
    pub char_index: isize,
    #[serde(deserialize_with = "risumote_core::lenient_serde::string_or_default")]
    pub char_name: String,
    #[serde(deserialize_with = "risumote_core::lenient_serde::isize_or_default")]
    pub chat_index: isize,
    #[serde(deserialize_with = "risumote_core::lenient_serde::string_or_default")]
    pub chat_id: String,
    #[serde(deserialize_with = "risumote_core::lenient_serde::string_or_default")]
    pub chat_name: String,
    #[serde(deserialize_with = "risumote_core::lenient_serde::usize_or_default")]
    pub message_count: usize,
    #[serde(deserialize_with = "risumote_core::lenient_serde::usize_or_default")]
    pub turn_count: usize,
    #[serde(deserialize_with = "risumote_core::lenient_serde::string_or_default")]
    pub last_msg_chat_id: String,
    #[serde(deserialize_with = "risumote_core::lenient_serde::vec_value_or_default")]
    pub tail: Vec<Value>,
    #[serde(deserialize_with = "risumote_core::lenient_serde::bool_or_default")]
    pub pc_persisted: bool,
    #[serde(deserialize_with = "risumote_core::lenient_serde::u64_or_default")]
    pub pc_persisted_at: u64,
    #[serde(deserialize_with = "risumote_core::lenient_serde::u64_or_default")]
    pub updated_at: u64,
    #[serde(deserialize_with = "risumote_core::lenient_serde::string_or_default")]
    pub source: String,
    #[serde(deserialize_with = "risumote_core::lenient_serde::value_or_object")]
    pub chat_obj: Value,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct ChatJournalDisk {
    #[serde(deserialize_with = "risumote_core::lenient_serde::u32_or_default")]
    version: u32,
    #[serde(deserialize_with = "risumote_core::lenient_serde::btree_map_skip_invalid")]
    entries: BTreeMap<String, JournalEntry>,
    #[serde(deserialize_with = "risumote_core::lenient_serde::btree_map_value_or_default")]
    dismissed_rollbacks: BTreeMap<String, Value>,
    #[serde(deserialize_with = "risumote_core::lenient_serde::btree_map_value_or_default")]
    dismissed_araya: BTreeMap<String, Value>,
}

impl Default for ChatJournalDisk {
    fn default() -> Self {
        Self {
            version: 1,
            entries: BTreeMap::new(),
            dismissed_rollbacks: BTreeMap::new(),
            dismissed_araya: BTreeMap::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ArayaRecoverableTurn {
    pub turn_idx: usize,
    pub id: String,
    pub created_at: u64,
    pub msg_chat_ids: Vec<String>,
    pub raw_u: String,
    pub raw_a: String,
}

#[derive(Debug, Clone)]
pub struct ArayaRecoverableChat {
    pub araya_chat_key: String,
    pub label: String,
    pub base_char_name: String,
    pub active_count: usize,
    pub dormant_count: usize,
    pub max_active_turn_idx: isize,
    pub first_recoverable_turn_idx: usize,
    pub last_recoverable_turn_idx: usize,
    pub updated_at: u64,
    pub turns: Vec<ArayaRecoverableTurn>,
}

pub fn is_synthetic_index_chat_id(id: &str) -> bool {
    id.trim().starts_with("rs-chat-")
}

pub fn is_explicit_chat_uuid(id: &str) -> bool {
    let trimmed = id.trim();
    !trimmed.is_empty() && !is_synthetic_index_chat_id(trimmed) && trimmed.parse::<usize>().is_err()
}

fn find_catalog_chat_for_entry<'a>(
    cat_chats: &'a [Value],
    chat_id: &str,
    chat_index: isize,
    chat_name: &str,
) -> Option<&'a Value> {
    let has_explicit_uuid = is_explicit_chat_uuid(chat_id);
    if let Some(exact) = cat_chats.iter().find(|ch| {
        let id_str = ch
            .get("id")
            .and_then(Value::as_str)
            .map(ToString::to_string)
            .or_else(|| {
                ch.get("index")
                    .and_then(Value::as_i64)
                    .map(|n| n.to_string())
            })
            .unwrap_or_default();
        id_str == chat_id
    }) {
        return Some(exact);
    }
    if has_explicit_uuid {
        return None;
    }
    if chat_index >= 0 {
        if let Some(fallback) = cat_chats.get(chat_index as usize) {
            let fb_id = fallback.get("id").and_then(Value::as_str).unwrap_or("");
            if !is_explicit_chat_uuid(fb_id) {
                return Some(fallback);
            }
        }
    }
    let trimmed_name = chat_name.trim();
    if !trimmed_name.is_empty() {
        if let Some(by_name) = cat_chats.iter().find(|ch| {
            let cid = ch.get("id").and_then(Value::as_str).unwrap_or("");
            let cname = ch.get("name").and_then(Value::as_str).unwrap_or("").trim();
            !is_explicit_chat_uuid(cid) && cname == trimmed_name
        }) {
            return Some(by_name);
        }
    }
    let mut non_uuid_iter = cat_chats.iter().filter(|ch| {
        let cid = ch.get("id").and_then(Value::as_str).unwrap_or("");
        !is_explicit_chat_uuid(cid)
    });
    match (non_uuid_iter.next(), non_uuid_iter.next()) {
        (Some(only), None) => Some(only),
        _ => None,
    }
}

struct ChatMetaResolved<'a> {
    ci: isize,
    chi: isize,
    cha_id: String,
    char_name: String,
    chat_id: String,
    chat_name: String,
    cat_char: Option<&'a Value>,
}

fn resolve_chat_meta_core<'a>(
    ci: isize,
    chi: isize,
    catalog: &'a Value,
    snap: Option<&Value>,
    char_obj: Option<&Value>,
    chat_obj: Option<&Value>,
    rpc_result: Option<&Value>,
) -> ChatMetaResolved<'a> {
    let chars = catalog
        .get("characters")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let cat_char = if ci >= 0 {
        chars
            .iter()
            .find(|c| c.get("index").and_then(Value::as_i64) == Some(ci as i64))
            .or_else(|| chars.get(ci as usize))
    } else {
        None
    };
    let cat_chats = cat_char
        .and_then(|c| c.get("chats"))
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let cat_chat = if chi >= 0 {
        cat_chats
            .iter()
            .find(|ch| ch.get("index").and_then(Value::as_i64) == Some(chi as i64))
            .or_else(|| cat_chats.get(chi as usize))
    } else {
        None
    };

    let snap_match = snap
        .and_then(|s| s.get("charIndex"))
        .and_then(Value::as_i64)
        .is_some_and(|v| v as isize == ci);
    let snap_chat_match = snap_match
        && snap
            .and_then(|s| s.get("chatIndex"))
            .and_then(Value::as_i64)
            .is_some_and(|v| v as isize == chi);

    let cha_id = rpc_result
        .and_then(|r| r.get("chaId"))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            char_obj
                .and_then(|c| c.get("chaId"))
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
        })
        .or_else(|| {
            cat_char
                .and_then(|c| c.get("chaId"))
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
        })
        .or_else(|| {
            if snap_match {
                snap.and_then(|s| s.get("charContext"))
                    .and_then(|c| c.get("charId"))
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
            } else {
                None
            }
        })
        .map(|s| s.trim().to_string())
        .unwrap_or_else(|| {
            if ci >= 0 {
                ci.to_string()
            } else {
                String::new()
            }
        });

    let char_name = rpc_result
        .and_then(|r| r.get("charName"))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            char_obj
                .and_then(|c| c.get("name"))
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
        })
        .or_else(|| {
            cat_char
                .and_then(|c| c.get("name"))
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
        })
        .or_else(|| {
            if snap_match {
                snap.and_then(|s| s.get("charName"))
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
            } else {
                None
            }
        })
        .map(|s| s.trim().to_string())
        .unwrap_or_else(|| {
            if cha_id.is_empty() {
                "Character".to_string()
            } else {
                format!("Character {cha_id}")
            }
        });

    let chat_id = chat_obj
        .and_then(|c| c.get("id"))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            cat_chat
                .and_then(|c| c.get("id"))
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
        })
        .or_else(|| {
            if snap_chat_match {
                snap.and_then(|s| s.get("chatUuid"))
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
            } else {
                None
            }
        })
        .map(|s| s.trim().to_string())
        .unwrap_or_else(|| {
            if chi >= 0 {
                chi.to_string()
            } else {
                String::new()
            }
        });

    let chat_name = chat_obj
        .and_then(|c| c.get("name"))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            cat_chat
                .and_then(|c| c.get("name"))
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
        })
        .or_else(|| {
            if snap_chat_match {
                snap.and_then(|s| s.get("chatName"))
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
            } else {
                None
            }
        })
        .map(|s| s.trim().to_string())
        .unwrap_or_else(|| format!("Chat {}", if chi >= 0 { chi + 1 } else { 1 }));

    ChatMetaResolved {
        ci,
        chi,
        cha_id,
        char_name,
        chat_id,
        chat_name,
        cat_char,
    }
}

fn build_chat_tail_summary(chat_obj: &Value) -> (usize, usize, String, Vec<Value>) {
    let msgs = chat_obj
        .get("message")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let start = msgs.len().saturating_sub(6);
    let mut tail = Vec::new();
    for (idx, m) in msgs.iter().enumerate().skip(start) {
        let role_raw = m.get("role").and_then(Value::as_str).unwrap_or("");
        let role = if role_raw == "user" { "user" } else { "char" };
        let data = m
            .get("data")
            .and_then(Value::as_str)
            .or_else(|| m.get("content").and_then(Value::as_str))
            .unwrap_or("");
        let chat_id = m.get("chatId").and_then(Value::as_str).unwrap_or("");
        tail.push(json!({
            "index": idx,
            "role": role,
            "chatId": chat_id,
            "digest": hash_chat_msg_digest(role, data),
        }));
    }
    let last_msg_chat_id = tail
        .last()
        .and_then(|t| t.get("chatId"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let turn_count = compute_ua_turn_stats(msgs).completed_turns;
    (msgs.len(), turn_count, last_msg_chat_id, tail)
}

#[derive(Debug, Clone)]
pub struct ChatJournalStore {
    path: PathBuf,
    plugin_storage_path: PathBuf,
    persist_disabled: bool,
    disk: ChatJournalDisk,
    pub pc_char_index: isize,
    pub pc_char_id: String,
    pub pc_unpersisted_chars: Vec<Value>,
    pub rollbacks_by_key: BTreeMap<String, Value>,
    pub last_auto_synced: Option<Value>,
    auto_replay_in_flight: BTreeSet<String>,
    auto_replay_attempts: BTreeMap<String, (String, u32)>,
    araya_cache: Option<(u64, Vec<ArayaRecoverableChat>)>,
}

impl ChatJournalStore {
    pub fn load(root_dir: &Path, persist_disabled: bool) -> Self {
        let path = root_dir.join(CHAT_JOURNAL_FILE);
        let read_path = resolve_read_path(root_dir, CHAT_JOURNAL_FILE, LEGACY_CHAT_JOURNAL_FILE);
        let plugin_storage_path = root_dir.join(PLUGIN_STORAGE_FILE);
        let disk = match fs::read_to_string(&read_path) {
            Ok(s) => match serde_json::from_str::<Value>(&s) {
                Ok(val) => serde_json::from_value::<ChatJournalDisk>(val).unwrap_or_else(|e| {
                    tracing::warn!("[ChatJournal] {} 로드 실패: {e}", read_path.display());
                    ChatJournalDisk::default()
                }),
                Err(e) => {
                    tracing::warn!("[ChatJournal] {} JSON 파싱 실패: {e}", read_path.display());
                    ChatJournalDisk::default()
                }
            },
            Err(_) => ChatJournalDisk::default(),
        };
        Self {
            path,
            plugin_storage_path,
            persist_disabled,
            disk,
            pc_char_index: -1,
            pc_char_id: String::new(),
            pc_unpersisted_chars: Vec::new(),
            rollbacks_by_key: BTreeMap::new(),
            last_auto_synced: None,
            auto_replay_in_flight: BTreeSet::new(),
            auto_replay_attempts: BTreeMap::new(),
            araya_cache: None,
        }
    }

    fn save(&mut self) {
        if self.persist_disabled {
            return;
        }
        if self.disk.entries.len() > JOURNAL_MAX_ENTRIES {
            let mut keys: Vec<(bool, u64, String)> = self
                .disk
                .entries
                .iter()
                .map(|(k, e)| (e.pc_persisted, e.updated_at, k.clone()))
                .collect();
            keys.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
            let to_drop = keys.len() - JOURNAL_MAX_ENTRIES;
            for (_, _, k) in keys.into_iter().take(to_drop) {
                self.disk.entries.remove(&k);
            }
        }
        if let Ok(body) = serde_json::to_string(&self.disk) {
            if let Err(e) = write_atomic_private(&self.path, body.as_bytes()) {
                tracing::warn!("[ChatJournal] 저장 실패: {e}");
            }
        }
    }

    pub fn get_entry(&self, key: &str) -> Option<&JournalEntry> {
        self.disk.entries.get(key)
    }

    pub fn get_entry_mut(&mut self, key: &str) -> Option<&mut JournalEntry> {
        self.disk.entries.get_mut(key)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn record_commit(
        &mut self,
        char_index: isize,
        chat_index: isize,
        catalog: &Value,
        snap: Option<&Value>,
        char_obj: Option<&Value>,
        chat_obj: &Value,
        source: &str,
        rpc_result: Option<&Value>,
    ) -> Option<JournalEntry> {
        chat_obj.get("message").and_then(Value::as_array)?;
        let meta = resolve_chat_meta_core(
            char_index,
            chat_index,
            catalog,
            snap,
            char_obj,
            Some(chat_obj),
            rpc_result,
        );
        if meta.cha_id.is_empty() || meta.chat_id.is_empty() {
            return None;
        }
        let key = make_chat_journal_key(&meta.cha_id, &meta.chat_id);
        let (msg_count, turn_count, last_msg_chat_id, tail) = build_chat_tail_summary(chat_obj);
        let persisted_to_disk = rpc_result
            .and_then(|r| r.get("persistedToDisk"))
            .and_then(Value::as_bool)
            .unwrap_or_else(|| {
                meta.cat_char
                    .and_then(|c| c.get("isPcActive"))
                    .and_then(Value::as_bool)
                    .unwrap_or(false)
                    || (!self.pc_char_id.is_empty() && self.pc_char_id == meta.cha_id)
            });
        let now = now_ms();
        let entry = JournalEntry {
            key: key.clone(),
            cha_id: meta.cha_id,
            char_index: meta.ci,
            char_name: meta.char_name,
            chat_index: meta.chi,
            chat_id: meta.chat_id,
            chat_name: meta.chat_name,
            message_count: msg_count,
            turn_count,
            last_msg_chat_id,
            tail,
            pc_persisted: persisted_to_disk,
            pc_persisted_at: if persisted_to_disk { now } else { 0 },
            updated_at: now,
            source: if source.is_empty() {
                "rpc".to_string()
            } else {
                source.to_string()
            },
            chat_obj: chat_obj.clone(),
        };
        self.disk.entries.insert(key.clone(), entry.clone());
        self.disk.dismissed_rollbacks.remove(&key);
        self.rollbacks_by_key.remove(&key);
        self.auto_replay_attempts.remove(&key);
        self.save();
        Some(entry)
    }

    pub fn mark_persisted(&mut self, key: &str, persisted: bool) {
        if let Some(entry) = self.disk.entries.get_mut(key) {
            entry.pc_persisted = persisted;
            entry.pc_persisted_at = if persisted { now_ms() } else { 0 };
            self.disk.dismissed_rollbacks.remove(key);
            self.rollbacks_by_key.remove(key);
            self.auto_replay_attempts.remove(key);
            self.save();
        }
    }

    pub fn set_entry_chat_index(&mut self, key: &str, char_index: isize, chat_index: isize) {
        if let Some(entry) = self.disk.entries.get_mut(key) {
            let mut changed = false;
            if char_index >= 0 && entry.char_index != char_index {
                entry.char_index = char_index;
                changed = true;
            }
            if chat_index >= 0 && entry.chat_index != chat_index {
                entry.chat_index = chat_index;
                changed = true;
            }
            if changed {
                self.save();
            }
        }
    }

    pub fn drop_chat(&mut self, cha_id: &str, chat_id: &str) -> bool {
        let key = make_chat_journal_key(cha_id, chat_id);
        let mut changed = false;
        if self.disk.entries.remove(&key).is_some() {
            changed = true;
        }
        if self.disk.dismissed_rollbacks.remove(&key).is_some() {
            changed = true;
        }
        self.rollbacks_by_key.remove(&key);
        self.auto_replay_attempts.remove(&key);
        if changed {
            self.save();
        }
        changed
    }

    pub fn apply_local_command(
        &mut self,
        cmd_type: &str,
        payload: &Value,
        catalog: &Value,
        snap: Option<&Value>,
    ) {
        let Some(c_idx) = payload.get("charIndex").and_then(Value::as_i64) else {
            return;
        };
        let Some(ch_idx) = payload.get("chatIndex").and_then(Value::as_i64) else {
            return;
        };
        if c_idx < 0 || ch_idx < 0 {
            return;
        }
        let meta = resolve_chat_meta_core(
            c_idx as isize,
            ch_idx as isize,
            catalog,
            snap,
            None,
            None,
            None,
        );
        let key = make_chat_journal_key(&meta.cha_id, &meta.chat_id);
        let Some(entry) = self.disk.entries.get_mut(&key) else {
            return;
        };
        let Some(arr) = entry
            .chat_obj
            .get_mut("message")
            .and_then(Value::as_array_mut)
        else {
            return;
        };
        let m_idx = payload
            .get("msgIndex")
            .and_then(Value::as_i64)
            .unwrap_or(-1);
        match cmd_type {
            "delete_message" if m_idx >= 0 && (m_idx as usize) < arr.len() => {
                arr.remove(m_idx as usize);
            }
            "edit_message" if m_idx >= 0 && (m_idx as usize) < arr.len() => {
                if let Some(obj) = arr[m_idx as usize].as_object_mut() {
                    let text = payload.get("text").and_then(Value::as_str).unwrap_or("");
                    obj.insert("data".into(), Value::String(text.to_string()));
                }
            }
            "truncate_chat" => {
                let anchor_id = payload
                    .get("msgChatId")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .unwrap_or("");
                let cut = if !anchor_id.is_empty() {
                    arr.iter()
                        .position(|m| m.get("chatId").and_then(Value::as_str) == Some(anchor_id))
                } else if m_idx >= 0 {
                    Some(m_idx as usize)
                } else {
                    None
                };
                if let Some(c) = cut {
                    if c + 1 < arr.len() {
                        arr.truncate(c + 1);
                    } else {
                        return;
                    }
                } else {
                    return;
                }
            }
            _ => return,
        }
        let (msg_count, turn_count, last_msg_chat_id, tail) =
            build_chat_tail_summary(&entry.chat_obj);
        entry.message_count = msg_count;
        entry.turn_count = turn_count;
        entry.last_msg_chat_id = last_msg_chat_id;
        entry.tail = tail;
        entry.updated_at = now_ms();
        if !(!self.pc_char_id.is_empty() && self.pc_char_id == entry.cha_id) {
            entry.pc_persisted = false;
            entry.pc_persisted_at = 0;
        }
        self.rollbacks_by_key.remove(&key);
        self.save();
    }

    pub fn reconcile_with_pc(
        &mut self,
        catalog: &Value,
        snapshot: Option<&Value>,
        pc_char_index: Option<isize>,
        pc_char_id: Option<&str>,
        unpersisted_chars: Option<&Value>,
        active_reroll: Option<&Value>,
    ) {
        if let Some(idx) = pc_char_index {
            self.pc_char_index = idx;
        } else if let Some(idx) = catalog.get("pcActiveCharIndex").and_then(Value::as_i64) {
            self.pc_char_index = idx as isize;
        }

        let chars = catalog
            .get("characters")
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or(&[]);

        if self.pc_char_index < 0 {
            self.pc_char_id.clear();
        } else if let Some(cid) = pc_char_id.filter(|s| !s.is_empty()) {
            self.pc_char_id = cid.to_string();
        } else {
            let active_char = chars
                .iter()
                .find(|c| c.get("index").and_then(Value::as_i64) == Some(self.pc_char_index as i64))
                .or_else(|| chars.get(self.pc_char_index as usize));
            if let Some(cid) = active_char
                .and_then(|c| c.get("chaId"))
                .and_then(Value::as_str)
            {
                self.pc_char_id = cid.to_string();
            }
        }

        if let Some(arr) = unpersisted_chars.and_then(Value::as_array) {
            self.pc_unpersisted_chars = arr
                .iter()
                .filter(|u| u.is_object())
                .map(|u| {
                    json!({
                        "charIndex": u.get("charIndex").and_then(Value::as_i64).unwrap_or(-1),
                        "chaId": u.get("chaId").and_then(Value::as_str).unwrap_or(""),
                        "charName": u.get("charName").and_then(Value::as_str).unwrap_or(""),
                        "chatIndex": u.get("chatIndex").and_then(Value::as_i64).unwrap_or(0),
                        "chatId": u.get("chatId").and_then(Value::as_str).unwrap_or(""),
                        "chatName": u.get("chatName").and_then(Value::as_str).unwrap_or(""),
                        "messageCount": u.get("messageCount").and_then(Value::as_u64).unwrap_or(0),
                        "turnCount": u.get("turnCount").and_then(Value::as_u64).unwrap_or(0),
                        "walProtected": u.get("walProtected").and_then(Value::as_bool).unwrap_or(false),
                        "walFailed": u.get("walFailed").and_then(Value::as_bool).unwrap_or(false),
                        "autoReplayedAt": u.get("autoReplayedAt").and_then(Value::as_u64).unwrap_or(0),
                        "updatedAt": u.get("updatedAt").and_then(Value::as_u64).unwrap_or(0),
                    })
                })
                .collect();
        }

        let mut unpersisted_chat_keys: BTreeSet<String> = BTreeSet::new();
        let mut unpersisted_chars_no_chat: BTreeSet<String> = BTreeSet::new();
        for u in &self.pc_unpersisted_chars {
            let cid = u.get("chaId").and_then(Value::as_str).unwrap_or("").trim();
            if cid.is_empty() {
                continue;
            }
            let chid = u.get("chatId").and_then(Value::as_str).unwrap_or("").trim();
            if !chid.is_empty() {
                unpersisted_chat_keys.insert(make_chat_journal_key(cid, chid));
            } else {
                unpersisted_chars_no_chat.insert(cid.to_string());
            }
        }

        let reroll_ci = active_reroll
            .and_then(|ar| ar.get("charIndex"))
            .and_then(Value::as_i64);
        let reroll_chi = active_reroll
            .and_then(|ar| ar.get("chatIndex"))
            .and_then(Value::as_i64);

        let mut journal_changed = false;
        let keys: Vec<String> = self.disk.entries.keys().cloned().collect();
        for key in keys {
            let Some(entry) = self.disk.entries.get_mut(&key) else {
                continue;
            };
            let cat_char = chars
                .iter()
                .find(|c| {
                    let id_str = c
                        .get("chaId")
                        .and_then(Value::as_str)
                        .map(ToString::to_string)
                        .or_else(|| {
                            c.get("index")
                                .and_then(Value::as_i64)
                                .map(|n| n.to_string())
                        })
                        .unwrap_or_default();
                    id_str == entry.cha_id
                })
                .or_else(|| {
                    if entry.char_index >= 0 {
                        chars.get(entry.char_index as usize)
                    } else {
                        None
                    }
                });
            let cat_chats = cat_char
                .and_then(|c| c.get("chats"))
                .and_then(Value::as_array)
                .map(Vec::as_slice)
                .unwrap_or(&[]);
            let has_explicit_uuid = is_explicit_chat_uuid(&entry.chat_id);
            let cat_chat = find_catalog_chat_for_entry(
                cat_chats,
                &entry.chat_id,
                entry.chat_index,
                &entry.chat_name,
            );

            let snap_matches = snapshot.is_some_and(|s| {
                s.get("chatUuid").and_then(Value::as_str) == Some(entry.chat_id.as_str())
                    || (!has_explicit_uuid
                        && s.get("charIndex").and_then(Value::as_i64)
                            == Some(
                                cat_char
                                    .and_then(|c| c.get("index"))
                                    .and_then(Value::as_i64)
                                    .unwrap_or(entry.char_index as i64),
                            )
                        && s.get("chatIndex").and_then(Value::as_i64)
                            == Some(
                                cat_chat
                                    .and_then(|c| c.get("index"))
                                    .and_then(Value::as_i64)
                                    .unwrap_or(entry.chat_index as i64),
                            ))
            });

            let matched_char_idx = cat_char
                .and_then(|c| c.get("index"))
                .and_then(Value::as_i64)
                .map(|n| n as isize)
                .or_else(|| {
                    if snap_matches {
                        snapshot
                            .and_then(|s| s.get("charIndex"))
                            .and_then(Value::as_i64)
                            .map(|n| n as isize)
                    } else {
                        None
                    }
                })
                .unwrap_or(entry.char_index);

            if cat_char.is_some() && cat_chat.is_none() && has_explicit_uuid && !snap_matches {
                let dismissed = self.disk.dismissed_rollbacks.get(&key);
                let is_dismissed = dismissed.is_some_and(|dis| {
                    dis.get("journalUpdatedAt")
                        .and_then(Value::as_u64)
                        .unwrap_or(0)
                        == entry.updated_at
                        && dis.get("pcMsgCount").and_then(Value::as_u64).unwrap_or(0) == 0
                });
                let is_pc_active_char = cat_char
                    .and_then(|c| c.get("isPcActive"))
                    .and_then(Value::as_bool)
                    .unwrap_or(false)
                    || (!self.pc_char_id.is_empty() && self.pc_char_id == entry.cha_id);
                let is_unpersisted = unpersisted_chat_keys.contains(&key)
                    || unpersisted_chars_no_chat.contains(&entry.cha_id);
                if entry.pc_persisted && !is_unpersisted && is_pc_active_char {
                    self.disk.dismissed_rollbacks.insert(
                        key.clone(),
                        json!({
                            "journalUpdatedAt": entry.updated_at,
                            "pcMsgCount": 0,
                            "dismissedAt": now_ms(),
                        }),
                    );
                    journal_changed = true;
                    self.rollbacks_by_key.remove(&key);
                    continue;
                }
                if !is_dismissed
                    && entry.message_count > 0
                    && entry.chat_obj.get("message").is_some_and(Value::is_array)
                {
                    if entry.pc_persisted && !is_pc_active_char {
                        entry.pc_persisted = false;
                        entry.pc_persisted_at = 0;
                        journal_changed = true;
                    }
                    let mut rb = json!({
                        "key": entry.key,
                        "chaId": entry.cha_id,
                        "charIndex": matched_char_idx,
                        "charName": entry.char_name,
                        "chatIndex": -1,
                        "chatId": entry.chat_id,
                        "chatName": entry.chat_name,
                        "pcMsgCount": 0,
                        "pcTurnCount": 0,
                        "journalMsgCount": entry.message_count,
                        "journalTurnCount": entry.turn_count,
                        "missingMessages": entry.message_count,
                        "missingTurns": entry.turn_count,
                        "updatedAt": entry.updated_at,
                        "prefixVerified": true,
                        "missingChat": true,
                    });
                    if let Some(obj) = rb.as_object_mut() {
                        if self.auto_replay_in_flight.contains(&key) {
                            obj.insert("autoReplaying".into(), Value::Bool(true));
                        } else if let Some(prev) = self.rollbacks_by_key.get(&key) {
                            let same_counts = prev.get("pcMsgCount") == obj.get("pcMsgCount")
                                && prev.get("journalMsgCount") == obj.get("journalMsgCount");
                            if same_counts {
                                if let Some(skipped) = prev.get("autoReplaySkipped") {
                                    obj.insert("autoReplaySkipped".into(), skipped.clone());
                                }
                                if let Some(failed) = prev.get("autoReplayFailed") {
                                    obj.insert("autoReplayFailed".into(), failed.clone());
                                }
                            }
                        }
                    }
                    self.rollbacks_by_key.insert(key, rb);
                } else {
                    self.rollbacks_by_key.remove(&key);
                }
                continue;
            }

            let matched_chat_idx = cat_chat
                .and_then(|c| c.get("index"))
                .and_then(Value::as_i64)
                .map(|n| n as isize)
                .or_else(|| {
                    if snap_matches {
                        snapshot
                            .and_then(|s| s.get("chatIndex"))
                            .and_then(Value::as_i64)
                            .map(|n| n as isize)
                    } else {
                        None
                    }
                })
                .unwrap_or(entry.chat_index);

            if cat_chat.is_some() && matched_chat_idx >= 0 && entry.chat_index != matched_chat_idx {
                entry.chat_index = matched_chat_idx;
                journal_changed = true;
            }
            if cat_char.is_some() && matched_char_idx >= 0 && entry.char_index != matched_char_idx {
                entry.char_index = matched_char_idx;
                journal_changed = true;
            }

            let (pc_msg_count, pc_turn_count) = if let Some(mc) = cat_chat
                .and_then(|c| c.get("msgCount"))
                .and_then(Value::as_u64)
            {
                let tc = cat_chat
                    .and_then(|c| c.get("turnCount"))
                    .and_then(Value::as_u64)
                    .unwrap_or(0) as usize;
                (mc as usize, tc)
            } else if snap_matches {
                if let Some(tm) = snapshot
                    .and_then(|s| s.get("totalMessages"))
                    .and_then(Value::as_u64)
                {
                    let tt = snapshot
                        .and_then(|s| s.get("totalTurns"))
                        .and_then(Value::as_u64)
                        .unwrap_or(0) as usize;
                    (tm as usize, tt)
                } else {
                    continue;
                }
            } else {
                continue;
            };

            if pc_msg_count >= entry.message_count {
                self.rollbacks_by_key.remove(&key);
                let pc_opened = cat_char
                    .and_then(|c| c.get("isPcActive"))
                    .and_then(Value::as_bool)
                    .unwrap_or(false)
                    || (!self.pc_char_id.is_empty() && self.pc_char_id == entry.cha_id);
                let is_unpersisted = unpersisted_chat_keys.contains(&key)
                    || unpersisted_chars_no_chat.contains(&entry.cha_id);
                if !entry.pc_persisted
                    && !is_unpersisted
                    && (pc_opened || pc_msg_count > entry.message_count)
                {
                    entry.pc_persisted = true;
                    entry.pc_persisted_at = now_ms();
                    journal_changed = true;
                }
                continue;
            }

            if reroll_ci == Some(matched_char_idx as i64)
                && reroll_chi == Some(matched_chat_idx as i64)
            {
                self.rollbacks_by_key.remove(&key);
                continue;
            }

            let dismissed = self.disk.dismissed_rollbacks.get(&key);
            if let Some(mut rb) = detect_chat_rollback_against_journal(
                entry,
                matched_char_idx,
                matched_chat_idx,
                pc_msg_count,
                pc_turn_count,
                if snap_matches { snapshot } else { None },
                dismissed,
            ) {
                if let Some(obj) = rb.as_object_mut() {
                    if self.auto_replay_in_flight.contains(&key) {
                        obj.insert("autoReplaying".into(), Value::Bool(true));
                    } else if let Some(prev) = self.rollbacks_by_key.get(&key) {
                        let same_counts = prev.get("pcMsgCount") == obj.get("pcMsgCount")
                            && prev.get("journalMsgCount") == obj.get("journalMsgCount");
                        if same_counts {
                            if let Some(skipped) = prev.get("autoReplaySkipped") {
                                obj.insert("autoReplaySkipped".into(), skipped.clone());
                            }
                            if let Some(failed) = prev.get("autoReplayFailed") {
                                obj.insert("autoReplayFailed".into(), failed.clone());
                            }
                        }
                    }
                }
                self.rollbacks_by_key.insert(key, rb);
            } else {
                self.rollbacks_by_key.remove(&key);
            }
        }

        if journal_changed {
            self.save();
        }
    }

    pub fn collect_auto_replay_candidates(
        &mut self,
        is_generating: bool,
    ) -> Vec<(String, JournalEntry, usize)> {
        if is_generating {
            return Vec::new();
        }
        let mut out = Vec::new();
        for (key, rb) in self.rollbacks_by_key.iter_mut() {
            let Some(entry) = self.disk.entries.get(key) else {
                continue;
            };
            let is_missing_chat = rb.get("missingChat").and_then(Value::as_bool) == Some(true);
            if is_missing_chat && entry.pc_persisted {
                continue;
            }
            if !entry.chat_obj.get("message").is_some_and(Value::is_array) {
                continue;
            }
            if rb.get("prefixVerified").and_then(Value::as_bool) == Some(false) {
                continue;
            }
            if rb
                .get("autoReplaySkipped")
                .and_then(Value::as_str)
                .is_some_and(|s| !s.is_empty())
            {
                continue;
            }
            if rb.get("autoReplaying").and_then(Value::as_bool) == Some(true) {
                continue;
            }
            if !self.pc_char_id.is_empty() && self.pc_char_id == entry.cha_id {
                continue;
            }
            if self.auto_replay_in_flight.contains(key) {
                continue;
            }
            let pc_msg_count = rb.get("pcMsgCount").and_then(Value::as_u64).unwrap_or(0) as usize;
            let sig = format!("{}:{pc_msg_count}", entry.updated_at);
            let prev_count = match self.auto_replay_attempts.get(key) {
                Some((prev_sig, c)) if prev_sig == &sig => *c,
                _ => 0,
            };
            if prev_count >= 3 {
                continue;
            }
            self.auto_replay_attempts
                .insert(key.clone(), (sig, prev_count + 1));
            if let Some(obj) = rb.as_object_mut() {
                obj.insert("autoReplaying".into(), Value::Bool(true));
            }
            self.auto_replay_in_flight.insert(key.clone());
            out.push((key.clone(), entry.clone(), pc_msg_count));
        }
        out
    }

    pub fn finish_auto_replay_success(
        &mut self,
        key: &str,
        persisted_to_disk: bool,
        restored_messages: usize,
    ) {
        self.auto_replay_in_flight.remove(key);
        self.rollbacks_by_key.remove(key);
        self.disk.dismissed_rollbacks.remove(key);
        if let Some(entry) = self.disk.entries.get_mut(key) {
            let now = now_ms();
            entry.pc_persisted = persisted_to_disk;
            entry.pc_persisted_at = if persisted_to_disk { now } else { 0 };
            self.last_auto_synced = Some(json!({
                "key": key,
                "chaId": entry.cha_id,
                "charName": entry.char_name,
                "chatName": entry.chat_name,
                "restoredMessages": restored_messages,
                "at": now,
            }));
        }
        self.save();
    }

    pub fn finish_auto_replay_failure(
        &mut self,
        key: &str,
        skipped_reason: Option<&str>,
        mark_failed: bool,
    ) {
        self.auto_replay_in_flight.remove(key);
        if let Some(rb) = self
            .rollbacks_by_key
            .get_mut(key)
            .and_then(Value::as_object_mut)
        {
            rb.insert("autoReplaying".into(), Value::Bool(false));
            if let Some(reason) = skipped_reason {
                rb.insert(
                    "autoReplaySkipped".into(),
                    Value::String(reason.to_string()),
                );
            }
            if mark_failed {
                rb.insert("autoReplayFailed".into(), Value::Bool(true));
            }
        }
    }

    pub fn build_public_persistence_state(
        &mut self,
        catalog: &Value,
        snapshot: Option<&Value>,
        active_reroll: Option<&Value>,
        suppress_open_char_araya: bool,
    ) -> Value {
        let mut unpersisted_map: BTreeMap<String, Value> = BTreeMap::new();
        for u in &self.pc_unpersisted_chars {
            let cid = u.get("chaId").and_then(Value::as_str).unwrap_or("").trim();
            if cid.is_empty() {
                continue;
            }
            let chid = u.get("chatId").and_then(Value::as_str).unwrap_or("").trim();
            let uk = if !chid.is_empty() {
                make_chat_journal_key(cid, chid)
            } else {
                cid.to_string()
            };
            unpersisted_map.insert(uk, u.clone());
        }
        for entry in self.disk.entries.values() {
            if entry.pc_persisted {
                continue;
            }
            let uk = if !entry.chat_id.trim().is_empty() {
                make_chat_journal_key(&entry.cha_id, &entry.chat_id)
            } else {
                entry.cha_id.clone()
            };
            if unpersisted_map.contains_key(&uk) || unpersisted_map.contains_key(&entry.cha_id) {
                continue;
            }
            unpersisted_map.insert(
                uk,
                json!({
                    "charIndex": entry.char_index,
                    "chaId": entry.cha_id,
                    "charName": entry.char_name,
                    "chatIndex": entry.chat_index,
                    "chatId": entry.chat_id,
                    "chatName": entry.chat_name,
                    "messageCount": entry.message_count,
                    "turnCount": entry.turn_count,
                    "walProtected": true,
                    "walFailed": false,
                    "autoReplayedAt": 0,
                    "updatedAt": entry.updated_at,
                }),
            );
        }

        let raw_araya = self.get_cached_araya_recoverable();
        let chars = catalog
            .get("characters")
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        let mut open_chat_ids = BTreeSet::new();
        if let Some(msgs) = snapshot
            .and_then(|s| s.get("messages"))
            .and_then(Value::as_array)
        {
            for m in msgs {
                if let Some(cid) = m.get("chatId").and_then(Value::as_str).map(str::trim) {
                    if !cid.is_empty() {
                        open_chat_ids.insert(cid.to_string());
                    }
                }
            }
        }

        let reroll_ci = active_reroll
            .and_then(|ar| ar.get("charIndex"))
            .and_then(Value::as_i64);
        let mut araya_recoverable = Vec::new();
        for ar in raw_araya {
            let base = ar.base_char_name.to_lowercase();
            let matched_char = chars
                .iter()
                .find(|c| {
                    c.get("name")
                        .and_then(Value::as_str)
                        .map(|n| n.trim().to_lowercase() == base)
                        .unwrap_or(false)
                })
                .or_else(|| {
                    chars.iter().find(|c| {
                        !base.is_empty()
                            && c.get("name")
                                .and_then(Value::as_str)
                                .is_some_and(|n| n.trim().to_lowercase().contains(&base))
                    })
                });

            if let Some(mc) = matched_char {
                if reroll_ci == mc.get("index").and_then(Value::as_i64) {
                    continue;
                }
            }

            let open_is_this_char = matched_char.is_some_and(|mc| {
                snapshot
                    .and_then(|s| s.get("charIndex"))
                    .and_then(Value::as_i64)
                    == mc.get("index").and_then(Value::as_i64)
            });
            if open_is_this_char && suppress_open_char_araya {
                continue;
            }

            let mut matched_chat_idx = 0usize;
            let mut pc_turn_count: Option<usize> = None;
            let mut pc_msg_count: Option<usize> = None;
            if let Some(chats) = matched_char
                .and_then(|mc| mc.get("chats"))
                .and_then(Value::as_array)
            {
                if !chats.is_empty() {
                    let open_chat = if open_is_this_char {
                        let s_chi = snapshot
                            .and_then(|s| s.get("chatIndex"))
                            .and_then(Value::as_i64);
                        chats
                            .iter()
                            .find(|ch| ch.get("index").and_then(Value::as_i64) == s_chi)
                    } else {
                        None
                    };
                    let chosen = open_chat
                        .filter(|oc| {
                            let tc =
                                oc.get("turnCount").and_then(Value::as_u64).unwrap_or(0) as usize;
                            tc == ar.active_count || tc > ar.last_recoverable_turn_idx
                        })
                        .or_else(|| {
                            chats.iter().find(|ch| {
                                ch.get("turnCount").and_then(Value::as_u64)
                                    == Some(ar.active_count as u64)
                            })
                        })
                        .or(open_chat)
                        .or_else(|| {
                            let page = matched_char
                                .and_then(|mc| mc.get("chatPage"))
                                .and_then(Value::as_u64)
                                .unwrap_or(0) as usize;
                            chats.get(page)
                        })
                        .or_else(|| chats.first());
                    if let Some(ch) = chosen {
                        matched_chat_idx =
                            ch.get("index").and_then(Value::as_u64).unwrap_or(0) as usize;
                        pc_turn_count =
                            Some(ch.get("turnCount").and_then(Value::as_u64).unwrap_or(0) as usize);
                        pc_msg_count =
                            Some(ch.get("msgCount").and_then(Value::as_u64).unwrap_or(0) as usize);
                    }
                }
            }

            let mut known_chat_ids = if open_is_this_char {
                open_chat_ids.clone()
            } else {
                BTreeSet::new()
            };
            if let Some(mc) = matched_char {
                let mc_cha = mc.get("chaId").and_then(Value::as_str).unwrap_or("");
                let mc_idx = mc.get("index").and_then(Value::as_i64);
                let m_chats = mc
                    .get("chats")
                    .and_then(Value::as_array)
                    .map(Vec::as_slice)
                    .unwrap_or(&[]);
                for entry in self.disk.entries.values() {
                    let same_char = (!mc_cha.is_empty() && entry.cha_id == mc_cha)
                        || (Some(entry.char_index as i64) == mc_idx);
                    if !same_char {
                        continue;
                    }
                    let live_limit = m_chats
                        .iter()
                        .find(|ch| {
                            (!entry.chat_id.is_empty()
                                && ch.get("id").and_then(Value::as_str)
                                    == Some(entry.chat_id.as_str()))
                                || ch.get("index").and_then(Value::as_i64)
                                    == Some(entry.chat_index as i64)
                        })
                        .and_then(|ch| ch.get("msgCount"))
                        .and_then(Value::as_u64)
                        .unwrap_or(0) as usize;
                    if let Some(jmsgs) = entry.chat_obj.get("message").and_then(Value::as_array) {
                        for jm in jmsgs.iter().take(live_limit.min(jmsgs.len())) {
                            if let Some(cid) =
                                jm.get("chatId").and_then(Value::as_str).map(str::trim)
                            {
                                if !cid.is_empty() {
                                    known_chat_ids.insert(cid.to_string());
                                }
                            }
                        }
                    }
                }
            }

            let mut pending_user_text = String::new();
            if open_is_this_char {
                if let Some(msgs) = snapshot
                    .and_then(|s| s.get("messages"))
                    .and_then(Value::as_array)
                {
                    if let Some(last) = msgs.iter().rev().find(|m| {
                        m.get("isFirstMessage").and_then(Value::as_bool) != Some(true)
                            && m.get("index")
                                .and_then(Value::as_i64)
                                .is_some_and(|i| i >= 0)
                    }) {
                        if last.get("role").and_then(Value::as_str) == Some("user") {
                            pending_user_text = last
                                .get("raw")
                                .and_then(Value::as_str)
                                .or_else(|| last.get("text").and_then(Value::as_str))
                                .unwrap_or("")
                                .trim()
                                .to_string();
                        }
                    }
                }
            }

            let turns: Vec<&ArayaRecoverableTurn> = ar
                .turns
                .iter()
                .filter(|t| {
                    !t.msg_chat_ids
                        .iter()
                        .any(|id| !id.is_empty() && known_chat_ids.contains(id))
                })
                .filter(|t| {
                    pending_user_text.is_empty()
                        || !(t.turn_idx == ar.active_count && t.raw_u.trim() == pending_user_text)
                })
                .collect();
            if turns.is_empty() {
                continue;
            }
            let first_idx = turns[0].turn_idx;
            let last_idx = turns[turns.len() - 1].turn_idx;
            if pc_turn_count.is_some_and(|ptc| ptc > last_idx) {
                continue;
            }
            if let Some(dis) = self.disk.dismissed_araya.get(&ar.araya_chat_key) {
                let dis_up = dis.get("updatedAt").and_then(Value::as_u64).unwrap_or(0);
                let dis_last = dis
                    .get("lastRecoverableTurnIdx")
                    .and_then(Value::as_i64)
                    .unwrap_or(-1);
                if dis_up == ar.updated_at && dis_last >= last_idx as i64 {
                    continue;
                }
            }

            araya_recoverable.push(json!({
                "arayaChatKey": ar.araya_chat_key,
                "label": ar.label,
                "baseCharName": ar.base_char_name,
                "matchedCharIndex": matched_char.and_then(|c| c.get("index")).and_then(Value::as_i64).unwrap_or(-1),
                "matchedChatIndex": matched_chat_idx,
                "pcTurnCount": pc_turn_count,
                "pcMsgCount": pc_msg_count,
                "activeCount": ar.active_count,
                "firstRecoverableTurnIdx": first_idx,
                "lastRecoverableTurnIdx": last_idx,
                "recoverableTurnCount": turns.len(),
                "updatedAt": ar.updated_at,
            }));
        }

        json!({
            "pcCharIndex": self.pc_char_index,
            "pcCharId": self.pc_char_id,
            "unpersisted": unpersisted_map.into_values().collect::<Vec<_>>(),
            "rollbacks": self.rollbacks_by_key.values().cloned().collect::<Vec<_>>(),
            "arayaRecoverable": araya_recoverable,
            "lastAutoSynced": self.last_auto_synced,
        })
    }

    pub fn list_journal_summaries(&self) -> Vec<Value> {
        let mut items: Vec<&JournalEntry> = self.disk.entries.values().collect();
        items.sort_by_key(|a| std::cmp::Reverse(a.updated_at));
        items
            .into_iter()
            .map(|e| {
                json!({
                    "key": e.key,
                    "chaId": e.cha_id,
                    "charIndex": e.char_index,
                    "charName": e.char_name,
                    "chatIndex": e.chat_index,
                    "chatId": e.chat_id,
                    "chatName": e.chat_name,
                    "messageCount": e.message_count,
                    "turnCount": e.turn_count,
                    "pcPersisted": e.pc_persisted,
                    "pcPersistedAt": e.pc_persisted_at,
                    "updatedAt": e.updated_at,
                    "source": e.source,
                })
            })
            .collect()
    }

    pub fn resolve_target_indices(entry: &JournalEntry, catalog: &Value) -> (isize, isize) {
        let chars = catalog
            .get("characters")
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        let cat_char = chars
            .iter()
            .find(|c| {
                let cid = c
                    .get("chaId")
                    .and_then(Value::as_str)
                    .map(ToString::to_string)
                    .or_else(|| {
                        c.get("index")
                            .and_then(Value::as_i64)
                            .map(|n| n.to_string())
                    })
                    .unwrap_or_default();
                cid == entry.cha_id
            })
            .or_else(|| {
                if entry.char_index >= 0 {
                    chars.get(entry.char_index as usize)
                } else {
                    None
                }
            });
        let char_index = cat_char
            .and_then(|c| c.get("index"))
            .and_then(Value::as_i64)
            .map(|n| n as isize)
            .unwrap_or(entry.char_index);
        let cat_chats = cat_char
            .and_then(|c| c.get("chats"))
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        let has_explicit_uuid = is_explicit_chat_uuid(&entry.chat_id);
        let cat_chat = find_catalog_chat_for_entry(
            cat_chats,
            &entry.chat_id,
            entry.chat_index,
            &entry.chat_name,
        );
        let chat_index = if cat_char.is_some() && cat_chat.is_none() && has_explicit_uuid {
            -1
        } else {
            cat_chat
                .and_then(|c| c.get("index"))
                .and_then(Value::as_i64)
                .map(|n| n as isize)
                .unwrap_or(entry.chat_index)
        };
        (char_index, chat_index)
    }

    pub fn dismiss(
        &mut self,
        key: &str,
        araya_chat_key: &str,
        updated_at: Option<u64>,
        last_recoverable_turn_idx: Option<isize>,
    ) {
        if !key.is_empty() {
            let pc_msg_count = self
                .rollbacks_by_key
                .get(key)
                .and_then(|rb| rb.get("pcMsgCount"))
                .and_then(Value::as_u64)
                .unwrap_or(0);
            if let Some(entry) = self.disk.entries.get(key) {
                self.disk.dismissed_rollbacks.insert(
                    key.to_string(),
                    json!({
                        "journalUpdatedAt": entry.updated_at,
                        "pcMsgCount": pc_msg_count,
                        "dismissedAt": now_ms(),
                    }),
                );
            }
            self.rollbacks_by_key.remove(key);
        }
        if !araya_chat_key.is_empty() {
            let items = self.get_cached_araya_recoverable();
            let hit = items.iter().find(|x| x.araya_chat_key == araya_chat_key);
            let up_at = hit
                .map(|h| h.updated_at)
                .unwrap_or_else(|| updated_at.unwrap_or(0));
            let last_idx = hit
                .map(|h| h.last_recoverable_turn_idx as isize)
                .unwrap_or_else(|| last_recoverable_turn_idx.unwrap_or(-1));
            self.disk.dismissed_araya.insert(
                araya_chat_key.to_string(),
                json!({
                    "updatedAt": up_at,
                    "lastRecoverableTurnIdx": last_idx,
                    "dismissedAt": now_ms(),
                }),
            );
        }
        self.save();
    }

    pub fn dismiss_araya_for_char(&mut self, cha_id: &str, char_name_hint: &str, catalog: &Value) {
        let mut target_name = char_name_hint.trim().to_string();
        if target_name.is_empty() && !cha_id.trim().is_empty() {
            if let Some(chars) = catalog.get("characters").and_then(Value::as_array) {
                if let Some(c) = chars
                    .iter()
                    .find(|c| c.get("chaId").and_then(Value::as_str) == Some(cha_id.trim()))
                {
                    if let Some(n) = c.get("name").and_then(Value::as_str) {
                        target_name = n.trim().to_string();
                    }
                }
            }
        }
        if target_name.is_empty() {
            return;
        }
        let base = target_name.to_lowercase();
        let items = self.get_cached_araya_recoverable();
        let mut changed = false;
        let now = now_ms();
        for item in items {
            let item_base = item.base_char_name.trim().to_lowercase();
            let matched = !item_base.is_empty() && (item_base == base || base.contains(&item_base));
            if !matched {
                continue;
            }
            self.disk.dismissed_araya.insert(
                item.araya_chat_key,
                json!({
                    "updatedAt": item.updated_at,
                    "lastRecoverableTurnIdx": item.last_recoverable_turn_idx as isize,
                    "dismissedAt": now,
                }),
            );
            changed = true;
        }
        if changed {
            self.save();
        }
    }

    pub fn resolve_key_for_indices(
        &self,
        char_index: isize,
        chat_index: isize,
        catalog: &Value,
        snap: Option<&Value>,
    ) -> String {
        let meta = resolve_chat_meta_core(char_index, chat_index, catalog, snap, None, None, None);
        make_chat_journal_key(&meta.cha_id, &meta.chat_id)
    }

    pub fn get_cached_araya_recoverable(&mut self) -> Vec<ArayaRecoverableChat> {
        let read_path = resolve_read_file(&self.plugin_storage_path);
        let Ok(meta) = fs::metadata(&read_path) else {
            self.araya_cache = None;
            return Vec::new();
        };
        let mtime = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);
        if let Some((cached_mtime, ref items)) = self.araya_cache {
            if cached_mtime == mtime {
                return items.clone();
            }
        }
        let items = extract_araya_recoverable_chats(&read_path);
        self.araya_cache = Some((mtime, items.clone()));
        items
    }
}

fn detect_chat_rollback_against_journal(
    entry: &JournalEntry,
    char_index: isize,
    chat_index: isize,
    pc_msg_count: usize,
    pc_turn_count: usize,
    snapshot: Option<&Value>,
    dismissed: Option<&Value>,
) -> Option<Value> {
    if pc_msg_count >= entry.message_count {
        return None;
    }
    if let Some(dis) = dismissed {
        let dis_up = dis
            .get("journalUpdatedAt")
            .and_then(Value::as_u64)
            .unwrap_or(0);
        let dis_pc = dis.get("pcMsgCount").and_then(Value::as_u64).unwrap_or(0) as usize;
        if dis_up == entry.updated_at && dis_pc == pc_msg_count {
            return None;
        }
    }

    let mut prefix_verified: Option<bool> = None;
    let j_msgs = entry
        .chat_obj
        .get("message")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    if let Some(snap) = snapshot {
        if snap.get("chatUuid").and_then(Value::as_str) == Some(entry.chat_id.as_str()) {
            if let Some(snap_all) = snap.get("messages").and_then(Value::as_array) {
                let snap_body: Vec<&Value> = snap_all
                    .iter()
                    .filter(|m| {
                        m.get("isFirstMessage").and_then(Value::as_bool) != Some(true)
                            && m.get("index")
                                .and_then(Value::as_i64)
                                .is_some_and(|i| i >= 0)
                    })
                    .collect();
                if pc_msg_count == 0 {
                    prefix_verified = Some(snap_body.is_empty());
                } else if let Some(snap_last) = snap_body.last() {
                    if j_msgs.len() >= pc_msg_count {
                        let idx = snap_last
                            .get("index")
                            .and_then(Value::as_u64)
                            .unwrap_or(usize::MAX as u64)
                            as usize;
                        if let Some(j_at) = j_msgs.get(idx) {
                            let same_id = snap_last
                                .get("chatId")
                                .and_then(Value::as_str)
                                .filter(|s| !s.is_empty())
                                .is_some_and(|id| {
                                    j_at.get("chatId").and_then(Value::as_str) == Some(id)
                                });
                            let s_role =
                                snap_last.get("role").and_then(Value::as_str).unwrap_or("");
                            let s_data = snap_last
                                .get("raw")
                                .and_then(Value::as_str)
                                .or_else(|| snap_last.get("text").and_then(Value::as_str))
                                .unwrap_or("");
                            let j_role = j_at.get("role").and_then(Value::as_str).unwrap_or("");
                            let j_data = j_at.get("data").and_then(Value::as_str).unwrap_or("");
                            let same_digest = hash_chat_msg_digest(s_role, s_data)
                                == hash_chat_msg_digest(j_role, j_data);
                            prefix_verified = Some(same_id || same_digest);
                        }
                    }
                }
            }
        }
    }

    Some(json!({
        "key": entry.key,
        "chaId": entry.cha_id,
        "charIndex": if char_index >= 0 { char_index } else { entry.char_index },
        "charName": entry.char_name,
        "chatIndex": if chat_index >= 0 { chat_index } else { entry.chat_index },
        "chatId": entry.chat_id,
        "chatName": entry.chat_name,
        "pcMsgCount": pc_msg_count,
        "pcTurnCount": pc_turn_count,
        "journalMsgCount": entry.message_count,
        "journalTurnCount": entry.turn_count,
        "missingMessages": entry.message_count - pc_msg_count,
        "missingTurns": entry.turn_count.saturating_sub(pc_turn_count),
        "updatedAt": entry.updated_at,
        "prefixVerified": prefix_verified,
    }))
}

fn normalize_araya_label_base(label: &str) -> String {
    let trimmed = label.trim();
    if let Some(pos) = trimmed.rfind(" #") {
        let suffix = &trimmed[pos + 2..];
        if !suffix.is_empty() && suffix.bytes().all(|b| b.is_ascii_digit()) {
            return trimmed[..pos].trim().to_string();
        }
    }
    trimmed.to_string()
}

pub fn extract_araya_recoverable_chats(storage_path: &Path) -> Vec<ArayaRecoverableChat> {
    let Ok(raw_str) = fs::read_to_string(storage_path) else {
        return Vec::new();
    };
    let Ok(parsed) = serde_json::from_str::<Value>(&raw_str) else {
        return Vec::new();
    };
    let Some(fps) = parsed
        .get("fallbackPluginStore")
        .and_then(Value::as_object)
        .or_else(|| parsed.as_object())
    else {
        return Vec::new();
    };

    let chats_meta: Map<String, Value> = match fps.get("araya:v1:chats") {
        Some(Value::String(s)) => serde_json::from_str(s).unwrap_or_default(),
        Some(Value::Object(m)) => m.clone(),
        _ => Map::new(),
    };

    let mut chat_keys: BTreeSet<String> = chats_meta.keys().cloned().collect();
    for k in fps.keys() {
        if let Some(rest) = k.strip_prefix("araya:v1:c:") {
            if let Some(ck) = rest.strip_suffix(":manifest") {
                if !ck.contains(':') && !ck.is_empty() {
                    chat_keys.insert(ck.to_string());
                }
            }
        }
    }

    let mut results = Vec::new();
    for chat_key in chat_keys {
        let manifest_key = format!("araya:v1:c:{chat_key}:manifest");
        let manifest: Value = match fps.get(&manifest_key) {
            Some(Value::String(s)) => match serde_json::from_str(s) {
                Ok(v) => v,
                Err(_) => continue,
            },
            Some(v @ Value::Object(_)) => v.clone(),
            _ => continue,
        };
        let Some(m_obj) = manifest.as_object() else {
            continue;
        };
        let live_chain_set: BTreeSet<String> = m_obj
            .get("activeChain")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(|v| v.as_str().map(ToString::to_string))
                    .collect()
            })
            .unwrap_or_default();
        let mut active_set = live_chain_set.clone();
        if let Some(inh) = m_obj.get("inheritedIds").and_then(Value::as_array) {
            for v in inh {
                if let Some(s) = v.as_str() {
                    active_set.insert(s.to_string());
                }
            }
        }
        let chunk_ids = m_obj
            .get("chunkIds")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();

        let mut all_records: Vec<Value> = Vec::new();
        for cid_val in chunk_ids {
            let cid = match cid_val {
                Value::String(s) => s,
                Value::Number(n) => n.to_string(),
                _ => continue,
            };
            let chunk_key = format!("araya:v1:c:{chat_key}:chunk:{cid}");
            let chunk_val: Value = match fps.get(&chunk_key) {
                Some(Value::String(s)) => match serde_json::from_str(s) {
                    Ok(v) => v,
                    Err(_) => continue,
                },
                Some(v) => v.clone(),
                None => continue,
            };
            let recs: Vec<Value> = if let Some(a) = chunk_val.as_array() {
                a.clone()
            } else if let Some(recs_val) = chunk_val.get("records") {
                if let Some(a) = recs_val.as_array() {
                    a.clone()
                } else if let Some(m) = recs_val.as_object() {
                    m.values().cloned().collect()
                } else {
                    Vec::new()
                }
            } else if let Some(m) = chunk_val.as_object() {
                m.values().cloned().collect()
            } else {
                Vec::new()
            };
            for r in recs {
                if r.is_object()
                    && r.get("id")
                        .and_then(Value::as_str)
                        .is_some_and(|s| !s.is_empty())
                {
                    all_records.push(r);
                }
            }
        }
        if all_records.is_empty() {
            continue;
        }

        let mut max_active_turn_idx = -1isize;
        let mut live_root_created_at = 0u64;
        let mut live_max_created_at = 0u64;
        let mut dormant_count = 0usize;
        for r in &all_records {
            let rid = r.get("id").and_then(Value::as_str).unwrap_or("");
            let t_idx = r.get("turnIdx").and_then(Value::as_i64);
            let c_at = r.get("createdAt").and_then(Value::as_u64).unwrap_or(0);
            if live_chain_set.contains(rid) {
                if let Some(ti) = t_idx {
                    max_active_turn_idx = max_active_turn_idx.max(ti as isize);
                }
                if c_at > 0 && (live_root_created_at == 0 || c_at < live_root_created_at) {
                    live_root_created_at = c_at;
                }
                if c_at > live_max_created_at {
                    live_max_created_at = c_at;
                }
            } else if !active_set.contains(rid) {
                dormant_count += 1;
            }
        }

        struct Cand {
            order: usize,
            turn: ArayaRecoverableTurn,
        }
        let mut latest_by_turn: BTreeMap<usize, Cand> = BTreeMap::new();
        for (order, r) in all_records.iter().enumerate() {
            let rid = r.get("id").and_then(Value::as_str).unwrap_or("");
            if active_set.contains(rid) {
                continue;
            }
            if r.get("origin").and_then(Value::as_str) == Some("inherited") {
                continue;
            }
            let Some(t_idx_i64) = r.get("turnIdx").and_then(Value::as_i64) else {
                continue;
            };
            if t_idx_i64 < 0 || (t_idx_i64 as isize) <= max_active_turn_idx {
                continue;
            }
            let t_idx = t_idx_i64 as usize;
            let raw_u = r
                .get("rawU")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let raw_a = r
                .get("rawA")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            if raw_u.is_empty() && raw_a.is_empty() {
                continue;
            }
            let created_at = r.get("createdAt").and_then(Value::as_u64).unwrap_or(0);
            if (live_root_created_at > 0 && created_at > 0 && created_at < live_root_created_at)
                || (live_max_created_at > 0 && created_at > 0 && created_at < live_max_created_at)
            {
                continue;
            }
            let msg_chat_ids = r
                .get("msgChatIds")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .map(|x| x.as_str().unwrap_or("").to_string())
                        .collect()
                })
                .unwrap_or_default();

            let replace = match latest_by_turn.get(&t_idx) {
                None => true,
                Some(prev) => {
                    created_at > prev.turn.created_at
                        || (created_at == prev.turn.created_at && order > prev.order)
                }
            };
            if replace {
                latest_by_turn.insert(
                    t_idx,
                    Cand {
                        order,
                        turn: ArayaRecoverableTurn {
                            turn_idx: t_idx,
                            id: rid.to_string(),
                            created_at,
                            msg_chat_ids,
                            raw_u,
                            raw_a,
                        },
                    },
                );
            }
        }
        if latest_by_turn.is_empty() {
            continue;
        }

        let turns: Vec<ArayaRecoverableTurn> =
            latest_by_turn.into_values().map(|c| c.turn).collect();
        let meta_entry = chats_meta.get(&chat_key);
        let label = meta_entry
            .and_then(|m| m.get("label"))
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .unwrap_or(chat_key.as_str())
            .to_string();
        let updated_at = meta_entry
            .and_then(|m| m.get("updatedAt"))
            .and_then(Value::as_u64)
            .or_else(|| m_obj.get("updatedAt").and_then(Value::as_u64))
            .unwrap_or(0);
        let first_idx = turns[0].turn_idx;
        let last_idx = turns[turns.len() - 1].turn_idx;

        results.push(ArayaRecoverableChat {
            araya_chat_key: chat_key,
            base_char_name: normalize_araya_label_base(&label),
            label,
            active_count: live_chain_set.len(),
            dormant_count,
            max_active_turn_idx,
            first_recoverable_turn_idx: first_idx,
            last_recoverable_turn_idx: last_idx,
            updated_at,
            turns,
        });
    }

    results.sort_by_key(|a| std::cmp::Reverse(a.updated_at));
    results
}

#[derive(Debug, Clone, Copy)]
pub struct NewOocEntry<'a> {
    pub title: &'a str,
    pub question: &'a str,
    pub answer: &'a str,
    pub persona_mode: &'a str,
    pub include_in_context: bool,
    pub source: &'a str,
}
