//! Token revoke/rotate and server port management (`risustand-admin.cjs` parity).

use std::fs;
use std::io;
use std::path::Path;

use rand::RngCore;
use thiserror::Error;

use crate::atomic_fs::{write_atomic_private, write_new_private};

pub const DEFAULT_PORT: u16 = 8787;
pub const MIN_PORT: u16 = 1024;
pub const MAX_PORT: u16 = 65535;
pub const TOKEN_FILE: &str = ".risustand-token";
pub const PORT_FILE: &str = ".risustand-port";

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

/// Read saved port from `.risustand-port` (`1..=65535` allowed in legacy `loadSavedPort`,
/// falling back to `DEFAULT_PORT` on missing or invalid).
pub fn read_port_file(root: &Path) -> u16 {
    let port_path = root.join(PORT_FILE);
    let Ok(raw) = fs::read_to_string(port_path) else {
        return DEFAULT_PORT;
    };
    let trimmed = raw.trim();
    if trimmed.is_empty() || !trimmed.bytes().all(|b| b.is_ascii_digit()) {
        return DEFAULT_PORT;
    }
    match trimmed.parse::<u16>() {
        Ok(n) if n >= 1 => n,
        _ => DEFAULT_PORT,
    }
}

pub fn write_port_file(root: &Path, raw_port: &str) -> Result<u16, AdminError> {
    let port = parse_port_number(raw_port)?;
    write_atomic_private(&root.join(PORT_FILE), format!("{port}\n").as_bytes())?;
    Ok(port)
}

pub fn reset_port_file(root: &Path) -> u16 {
    let _ = fs::remove_file(root.join(PORT_FILE));
    DEFAULT_PORT
}

pub fn read_token_file(root: &Path) -> String {
    match fs::read_to_string(root.join(TOKEN_FILE)) {
        Ok(s) => s.trim().to_string(),
        Err(_) => String::new(),
    }
}

pub fn generate_random_token() -> String {
    let mut buf = [0u8; 16];
    rand::thread_rng().fill_bytes(&mut buf);
    hex::encode(buf)
}

/// Load existing `.risustand-token`, or atomically create a new 32-hex random token.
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
    if !(8..=128).contains(&len) {
        return Err(AdminError::Validation(
            "토큰은 8자 이상 128자 이하여야 합니다.".to_string(),
        ));
    }
    if tok.chars().any(|c| c.is_whitespace() || (c as u32) <= 0x1f) {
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
    Ok((previous, next))
}

pub fn revoke_token(root: &Path) -> bool {
    let p = root.join(TOKEN_FILE);
    let existed = p.exists();
    let _ = fs::remove_file(p);
    existed
}

pub fn mask_token(tok: &str) -> String {
    let s = tok.trim();
    if s.is_empty() {
        return "(없음)".to_string();
    }
    let chars: Vec<char> = s.chars().collect();
    if chars.len() <= 8 {
        let head: String = chars.iter().take(2).collect();
        let tail: String = chars
            .iter()
            .rev()
            .take(2)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect();
        return format!("{head}...{tail}");
    }
    let head: String = chars.iter().take(4).collect();
    let tail: String = chars.iter().skip(chars.len() - 4).collect();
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
}
