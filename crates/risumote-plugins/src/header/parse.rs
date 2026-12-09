// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! Plugin script signature and `//@` header parsing.

#[allow(unused_imports)]
use super::*;

pub fn compute_plugin_script_sig(script: &str) -> String {
    let units: Vec<u16> = script.encode_utf16().collect();
    let len = units.len();
    let mut h1: u32 = 0x811c_9dc5;
    let step = (len / 4096).max(1);
    let mut i = 0usize;
    while i < len {
        h1 ^= u32::from(units[i]);
        h1 = h1.wrapping_mul(0x0100_0193);
        i += step;
    }
    format!("{len}:{h1:x}")
}

pub fn parse_plugin_header(source_text: &str, fallback_name: &str) -> PluginHeader {
    let head: String = source_text.chars().take(32768).collect();
    let mut name = String::new();
    let mut display_name = String::new();
    let mut api_version = "3.0".to_string();
    let mut version = String::new();
    let mut link = String::new();
    let mut allowed_ipc: Vec<String> = Vec::new();
    let mut allowed_seen: HashSet<String> = HashSet::new();
    let mut args: Vec<PluginArgDef> = Vec::new();

    static ARG_RX: OnceLock<Regex> = OnceLock::new();
    static BLANK_RX: OnceLock<Regex> = OnceLock::new();
    let arg_rx = ARG_RX.get_or_init(|| {
        Regex::with_flags(r"^(\S+)\s+(int|string)(?:\s+([\s\S]*))?$", "i").expect("valid arg regex")
    });
    let blank_rx = BLANK_RX.get_or_init(|| {
        Regex::with_flags(r"blank uses ([^;.\n]+)", "i").expect("valid blank regex")
    });

    for raw_line in head.lines() {
        let line = raw_line.trim();
        let Some(after_prefix) = line.strip_prefix("//@") else {
            continue;
        };
        let body = after_prefix.trim();
        if body.is_empty() {
            continue;
        }
        let (directive_raw, rest_raw) = match body.find(char::is_whitespace) {
            Some(pos) => (&body[..pos], body[pos..].trim()),
            None => (body, ""),
        };
        let directive = directive_raw.to_ascii_lowercase();
        let rest = rest_raw.trim();

        match directive.as_str() {
            "name" if name.is_empty() => name = rest.to_string(),
            "display-name" if display_name.is_empty() => display_name = rest.to_string(),
            "api" => {
                api_version = if rest.is_empty() {
                    "3.0".to_string()
                } else {
                    rest.to_string()
                };
            }
            "version" | "plugin-version" if version.is_empty() => version = rest.to_string(),
            "link" if link.is_empty() => link = rest.to_string(),
            "allowed-ipc" => {
                for peer in rest.split(|c: char| c.is_whitespace() || c == ',') {
                    if !peer.is_empty() && allowed_seen.insert(peer.to_string()) {
                        allowed_ipc.push(peer.to_string());
                    }
                }
            }
            "arg" | "risu-arg" => {
                if let Some(m) = arg_rx.find(rest) {
                    let raw_key = m.group(1).map(|r| &rest[r]).unwrap_or("").trim();
                    let type_str = m
                        .group(2)
                        .map(|r| &rest[r])
                        .unwrap_or("string")
                        .to_ascii_lowercase();
                    let description = m
                        .group(3)
                        .map(|r| &rest[r])
                        .unwrap_or("")
                        .trim()
                        .to_string();
                    let clean_key = match raw_key.find("::") {
                        Some(idx) => raw_key[idx + 2..].to_string(),
                        None => raw_key.to_string(),
                    };
                    let arg_type = if type_str == "int" {
                        "int".to_string()
                    } else {
                        "string".to_string()
                    };
                    let default_value = if arg_type == "int" {
                        Value::Number(0.into())
                    } else {
                        Value::String(String::new())
                    };
                    let placeholder = if arg_type == "string" {
                        blank_rx
                            .find(&description)
                            .and_then(|bm| bm.group(1).map(|r| description[r].trim().to_string()))
                    } else {
                        None
                    };
                    args.push(PluginArgDef {
                        key: clean_key,
                        arg_type,
                        description,
                        default_value,
                        placeholder,
                    });
                }
            }
            _ => {}
        }
    }

    let mut stripped_fb = fallback_name.to_string();
    if let Some(dot) = stripped_fb.rfind('.') {
        let ext = &stripped_fb[dot + 1..];
        if !ext.is_empty() && ext.chars().all(|c| c.is_ascii_alphanumeric()) {
            stripped_fb.truncate(dot);
        }
    }
    let clean_fb: String = stripped_fb
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-') {
                c
            } else {
                '_'
            }
        })
        .collect();

    let resolved_name = if !name.trim().is_empty() {
        name.trim().to_string()
    } else if !clean_fb.trim().is_empty() {
        clean_fb.trim().to_string()
    } else {
        let mut bytes = [0u8; 4];
        rand::thread_rng().fill_bytes(&mut bytes);
        format!("plugin_{}", hex::encode(bytes))
    };

    PluginHeader {
        display_name: if display_name.is_empty() {
            resolved_name.clone()
        } else {
            display_name
        },
        name: resolved_name,
        api_version,
        version: if version.is_empty() {
            "0.0.0".to_string()
        } else {
            version
        },
        link,
        allowed_ipc,
        args,
    }
}
