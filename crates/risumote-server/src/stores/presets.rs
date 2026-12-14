// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! Direct preset store (bundled Leave preset, custom presets, toggles).

#[allow(unused_imports)]
use super::*;

pub(crate) fn normalize_preset_sampling(parsed: &Value) -> (Option<f64>, Option<u64>) {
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
    pub(crate) root_dir: PathBuf,
    pub(crate) presets_path: PathBuf,
    pub(crate) persist_disabled: bool,
    pub(crate) custom_presets: Vec<Value>,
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

    pub(crate) fn save_custom(&self) {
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
            .unwrap_or("Leave — Bianca Author Engine r5")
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
                "rawName": leave.preset.name,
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

pub(crate) fn sanitize_uploaded_preset_entry(
    parsed: &Value,
    filename: &str,
) -> Result<Value, String> {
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
