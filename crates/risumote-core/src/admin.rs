// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! Token revoke/rotate and server port management.

use std::fs;
use std::io;
use std::path::Path;

use rand::RngCore;
use thiserror::Error;

use crate::atomic_fs::{resolve_read_path, write_atomic_private, write_new_private};

pub const DEFAULT_PORT: u16 = 8787;
pub const MIN_PORT: u16 = 1024;
pub const MAX_PORT: u16 = 65535;
const MIN_PORT_FILE_VALUE: u16 = 1;
const RANDOM_TOKEN_BYTES: usize = 16;
const MIN_CUSTOM_TOKEN_LEN: usize = 8;
const MAX_CUSTOM_TOKEN_LEN: usize = 128;
const ASCII_CTRL_MAX: u32 = 0x1f;
const MASK_SHORT_MAX_LEN: usize = 8;
const MASK_SHORT_EDGE: usize = 2;
const MASK_LONG_EDGE: usize = 4;
pub const TOKEN_FILE: &str = ".risumote-token";
pub const LEGACY_TOKEN_FILE: &str = ".risustand-token";
pub const PORT_FILE: &str = ".risumote-port";
pub const LEGACY_PORT_FILE: &str = ".risustand-port";

#[derive(Debug, Error)]
pub enum AdminError {
    #[error("{0}")]
    Validation(String),
    #[error("I/O error: {0}")]
    Io(#[from] io::Error),
}

pub fn parse_port_number(raw: &str) -> Result<u16, AdminError> {
    let s = raw.trim();
    if s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit()) {
        return Err(AdminError::Validation(format!(
            "올바른 포트 번호(숫자 {MIN_PORT}~{MAX_PORT})를 입력하세요."
        )));
    }
    let n: u32 = s.parse().map_err(|_| {
        AdminError::Validation(format!(
            "포트 번호는 {MIN_PORT}~{MAX_PORT} 사이여야 합니다."
        ))
    })?;
    if n < u32::from(MIN_PORT) || n > u32::from(MAX_PORT) {
        return Err(AdminError::Validation(format!(
            "포트 번호는 {MIN_PORT}~{MAX_PORT} 사이여야 합니다."
        )));
    }
    Ok(n as u16)
}

/// Read saved port from `.risumote-port` (with `.risustand-port` fallback;
/// `1..=65535` allowed, falling back to `DEFAULT_PORT` on missing or invalid).
pub fn read_port_file(root: &Path) -> u16 {
    let port_path = resolve_read_path(root, PORT_FILE, LEGACY_PORT_FILE);
    let Ok(raw) = fs::read_to_string(port_path) else {
        return DEFAULT_PORT;
    };
    let trimmed = raw.trim();
    if trimmed.is_empty() || !trimmed.bytes().all(|b| b.is_ascii_digit()) {
        return DEFAULT_PORT;
    }
    match trimmed.parse::<u16>() {
        Ok(n) if n >= MIN_PORT_FILE_VALUE => n,
        _ => DEFAULT_PORT,
    }
}

pub fn write_port_file(root: &Path, raw_port: &str) -> Result<u16, AdminError> {
    let port = parse_port_number(raw_port)?;
    write_atomic_private(&root.join(PORT_FILE), format!("{port}\n").as_bytes())?;
    let _ = fs::remove_file(root.join(LEGACY_PORT_FILE));
    Ok(port)
}

pub fn reset_port_file(root: &Path) -> u16 {
    let _ = fs::remove_file(root.join(PORT_FILE));
    let _ = fs::remove_file(root.join(LEGACY_PORT_FILE));
    DEFAULT_PORT
}

pub fn read_token_file(root: &Path) -> String {
    let path = resolve_read_path(root, TOKEN_FILE, LEGACY_TOKEN_FILE);
    match fs::read_to_string(path) {
        Ok(s) => s.trim().to_string(),
        Err(_) => String::new(),
    }
}

pub fn generate_random_token() -> String {
    let mut buf = [0u8; RANDOM_TOKEN_BYTES];
    rand::thread_rng().fill_bytes(&mut buf);
    hex::encode(buf)
}

/// Load existing `.risumote-token` (or `.risustand-token` fallback), or atomically create a new 32-hex random token.
pub fn ensure_token_file(root: &Path) -> Result<String, AdminError> {
    let existing = read_token_file(root);
    if !existing.is_empty() {
        return Ok(existing);
    }
    let generated = generate_random_token();
    let token_path = root.join(TOKEN_FILE);
    if write_new_private(&token_path, format!("{generated}\n").as_bytes())? {
        return Ok(generated);
    }
    let race_winner = read_token_file(root);
    if !race_winner.is_empty() {
        return Ok(race_winner);
    }
    write_atomic_private(&token_path, format!("{generated}\n").as_bytes())?;
    Ok(generated)
}

pub fn validate_custom_token(raw: &str) -> Result<String, AdminError> {
    let tok = raw.trim();
    let len = tok.chars().count();
    if !(MIN_CUSTOM_TOKEN_LEN..=MAX_CUSTOM_TOKEN_LEN).contains(&len) {
        return Err(AdminError::Validation(format!(
            "토큰은 {MIN_CUSTOM_TOKEN_LEN}자 이상 {MAX_CUSTOM_TOKEN_LEN}자 이하여야 합니다."
        )));
    }
    if tok
        .chars()
        .any(|c| c.is_whitespace() || (c as u32) <= ASCII_CTRL_MAX)
    {
        return Err(AdminError::Validation(
            "토큰에는 공백이나 제어 문자를 포함할 수 없습니다.".to_string(),
        ));
    }
    Ok(tok.to_string())
}

pub fn rotate_token(root: &Path, custom: Option<&str>) -> Result<(String, String), AdminError> {
    let previous = read_token_file(root);
    let next = match custom.map(str::trim).filter(|s| !s.is_empty()) {
        Some(c) => validate_custom_token(c)?,
        None => generate_random_token(),
    };
    write_atomic_private(&root.join(TOKEN_FILE), format!("{next}\n").as_bytes())?;
    let _ = fs::remove_file(root.join(LEGACY_TOKEN_FILE));
    Ok((previous, next))
}

pub fn revoke_token(root: &Path) -> bool {
    let p = root.join(TOKEN_FILE);
    let legacy = root.join(LEGACY_TOKEN_FILE);
    let existed = p.exists() || legacy.exists();
    let _ = fs::remove_file(p);
    let _ = fs::remove_file(legacy);
    existed
}

pub fn mask_token(tok: &str) -> String {
    let s = tok.trim();
    if s.is_empty() {
        return "(없음)".to_string();
    }
    let chars: Vec<char> = s.chars().collect();
    if chars.len() <= MASK_SHORT_MAX_LEN {
        let head: String = chars.iter().take(MASK_SHORT_EDGE).collect();
        let tail: String = chars
            .iter()
            .rev()
            .take(MASK_SHORT_EDGE)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect();
        return format!("{head}...{tail}");
    }
    let head: String = chars.iter().take(MASK_LONG_EDGE).collect();
    let tail: String = chars.iter().skip(chars.len() - MASK_LONG_EDGE).collect();
    format!("{head}...{tail}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn tmp_dir(tag: &str) -> PathBuf {
        let mut b = [0u8; 4];
        rand::thread_rng().fill_bytes(&mut b);
        let p = std::env::temp_dir().join(format!("rs-admin-{tag}-{}", hex::encode(b)));
        fs::create_dir_all(&p).unwrap();
        p
    }

    #[test]
    fn port_parse_write_reset() {
        let dir = tmp_dir("port");
        assert_eq!(read_port_file(&dir), DEFAULT_PORT);
        assert!(parse_port_number("80").is_err());
        assert!(parse_port_number("70000").is_err());
        assert!(parse_port_number("abc").is_err());
        assert_eq!(parse_port_number("8787").unwrap(), 8787);
        assert_eq!(write_port_file(&dir, "9090").unwrap(), 9090);
        assert_eq!(read_port_file(&dir), 9090);
        assert_eq!(reset_port_file(&dir), DEFAULT_PORT);
        assert_eq!(read_port_file(&dir), DEFAULT_PORT);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn token_validate_rotate_revoke_mask() {
        let dir = tmp_dir("tok");
        assert_eq!(mask_token(""), "(없음)");
        assert_eq!(mask_token("12345678"), "12...78");
        assert_eq!(mask_token("1234567890abcdef"), "1234...cdef");

        assert!(validate_custom_token("short").is_err());
        assert!(validate_custom_token("has space 123").is_err());
        assert!(validate_custom_token("ctrl\x07char12").is_err());
        assert_eq!(
            validate_custom_token("  valid-token-123  ").unwrap(),
            "valid-token-123"
        );

        let t1 = ensure_token_file(&dir).unwrap();
        assert_eq!(t1.len(), 32);
        assert_eq!(ensure_token_file(&dir).unwrap(), t1);

        let (prev, t2) = rotate_token(&dir, None).unwrap();
        assert_eq!(prev, t1);
        assert_ne!(t2, t1);
        assert_eq!(read_token_file(&dir), t2);

        let (prev2, t3) = rotate_token(&dir, Some("custom-token-999")).unwrap();
        assert_eq!(prev2, t2);
        assert_eq!(t3, "custom-token-999");

        assert!(revoke_token(&dir));
        assert!(!revoke_token(&dir));
        assert_eq!(read_token_file(&dir), "");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn legacy_token_and_port_fallback_and_cleanup() {
        let dir = tmp_dir("legacy");
        fs::write(dir.join(LEGACY_TOKEN_FILE), "legacy-secret-1234\n").unwrap();
        fs::write(dir.join(LEGACY_PORT_FILE), "9123\n").unwrap();

        assert_eq!(read_token_file(&dir), "legacy-secret-1234");
        assert_eq!(ensure_token_file(&dir).unwrap(), "legacy-secret-1234");
        assert_eq!(read_port_file(&dir), 9123);

        let (prev, next) = rotate_token(&dir, Some("new-risumote-token")).unwrap();
        assert_eq!(prev, "legacy-secret-1234");
        assert_eq!(next, "new-risumote-token");
        assert!(!dir.join(LEGACY_TOKEN_FILE).exists());
        assert_eq!(read_token_file(&dir), "new-risumote-token");

        assert!(revoke_token(&dir));
        assert_eq!(read_token_file(&dir), "");

        fs::write(dir.join(LEGACY_TOKEN_FILE), "legacy-only-token\n").unwrap();
        assert!(revoke_token(&dir));
        assert!(!dir.join(LEGACY_TOKEN_FILE).exists());

        assert_eq!(reset_port_file(&dir), DEFAULT_PORT);
        assert!(!dir.join(LEGACY_PORT_FILE).exists());
        assert_eq!(read_port_file(&dir), DEFAULT_PORT);

        let _ = fs::remove_dir_all(&dir);
    }
}
