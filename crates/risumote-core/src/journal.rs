// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! Chat journal helpers with UTF-16 FNV-1a digest parity.

use serde_json::Value;

use crate::util::{FNV1A_OFFSET_BASIS, FNV1A_PRIME};

pub fn make_chat_journal_key(cha_id: &str, chat_id: &str) -> String {
    format!("{}::{}", cha_id.trim(), chat_id.trim())
}

fn to_radix_36(mut n: u32) -> String {
    const DIGITS: &[u8; 36] = b"0123456789abcdefghijklmnopqrstuvwxyz";
    if n == 0 {
        return "0".to_string();
    }
    let mut buf = [0u8; 16];
    let mut i = buf.len();
    while n > 0 {
        i -= 1;
        buf[i] = DIGITS[(n % 36) as usize];
        n /= 36;
    }
    std::str::from_utf8(&buf[i..]).unwrap().to_string()
}

/// Exact parity with Node `hashChatMsgDigest(role, data)`:
/// JS `charCodeAt(i)` (UTF-16 code units) + `.length` (UTF-16 code unit count) with 32-bit FNV-1a.
pub fn hash_chat_msg_digest(role: &str, data: &str) -> String {
    let prefix = if role == "user" { "user:" } else { "char:" };
    let mut h: u32 = FNV1A_OFFSET_BASIS;
    let mut utf16_len: usize = 0;

    for unit in prefix.encode_utf16().chain(data.encode_utf16()) {
        h ^= u32::from(unit);
        h = h.wrapping_mul(FNV1A_PRIME);
        utf16_len += 1;
    }

    format!("{}:{}", utf16_len, to_radix_36(h))
}

pub fn is_strict_prefix_messages(pc_msgs: &[Value], journal_msgs: &[Value]) -> bool {
    if pc_msgs.len() >= journal_msgs.len() {
        return false;
    }
    for (pm, jm) in pc_msgs.iter().zip(journal_msgs.iter()) {
        let p_role = pm.get("role").and_then(|v| v.as_str()).unwrap_or("");
        let j_role = jm.get("role").and_then(|v| v.as_str()).unwrap_or("");
        if p_role != j_role {
            return false;
        }
        let p_data = pm.get("data").and_then(|v| v.as_str()).unwrap_or("");
        let j_data = jm.get("data").and_then(|v| v.as_str()).unwrap_or("");
        if p_data != j_data {
            return false;
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn digest_matches_node_utf16_golden_vectors() {
        assert_eq!(hash_chat_msg_digest("user", "hello"), "10:km9na8");
        assert_eq!(hash_chat_msg_digest("char", ""), "5:6acehx");
        assert_eq!(hash_chat_msg_digest("user", "안녕하세요"), "10:1faqirt");
        assert_eq!(
            hash_chat_msg_digest("char", "📖✨ 리수독서대 테스트!"),
            "19:wyx3i4"
        );
    }

    #[test]
    fn strict_prefix_check() {
        let a = serde_json::json!([{ "role": "user", "data": "hi" }]);
        let b = serde_json::json!([
            { "role": "user", "data": "hi" },
            { "role": "char", "data": "hello" }
        ]);
        assert!(is_strict_prefix_messages(
            a.as_array().unwrap(),
            b.as_array().unwrap()
        ));
        assert!(!is_strict_prefix_messages(
            b.as_array().unwrap(),
            a.as_array().unwrap()
        ));
    }
}
