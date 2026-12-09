// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! `.risup` preset codec (`RPack` byte substitution + gzip/deflate + MsgPack + AES-256-GCM).

use std::io::{Cursor, Read, Write};

use aes_gcm::aead::{Aead, KeyInit};
use aes_gcm::{Aes256Gcm, Nonce};
use flate2::read::{DeflateDecoder, GzDecoder};
use flate2::write::GzEncoder;
use flate2::Compression;
use rmpv::Value as MpValue;
use serde_json::{Map, Number, Value as JsonValue};
use sha2::{Digest, Sha256};
use thiserror::Error;

#[rustfmt::skip]
const RISUP_ENCODE_MAP: [u8; 256] = [
    196,13,30,11,189,43,63,85,252,69,110,245,102,83,79,26,224,187,48,148,134,186,107,191,65,80,111,155,239,222,183,16,
    97,23,32,223,50,137,168,157,109,171,201,144,0,12,93,175,210,193,86,229,22,100,145,130,101,116,151,202,35,214,82,209,
    255,180,160,232,47,138,88,56,90,96,25,150,73,219,215,200,59,62,67,75,165,99,71,170,106,41,146,244,21,207,98,52,
    120,211,29,60,226,5,142,42,87,14,27,205,76,45,242,64,44,37,121,72,15,178,122,181,167,108,55,230,156,123,84,126,
    254,135,220,154,2,228,51,162,235,177,46,3,221,153,166,176,231,213,136,24,131,124,246,190,225,92,159,195,33,70,31,8,
    78,208,118,18,95,238,253,143,68,234,163,94,139,40,9,53,158,105,204,10,199,133,7,173,74,243,119,233,103,212,218,132,
    128,147,182,77,115,250,39,38,127,4,198,251,241,114,57,81,194,54,169,104,172,248,237,197,185,203,206,117,164,61,129,217,
    66,112,28,149,17,188,216,140,152,249,89,161,19,247,20,125,179,236,113,192,227,141,240,1,174,91,49,6,36,34,58,184,
];

#[rustfmt::skip]
const RISUP_DECODE_MAP: [u8; 256] = [
    44,247,132,139,201,101,251,182,159,174,179,3,45,1,105,116,31,228,163,236,238,92,52,33,147,74,15,106,226,98,2,158,
    34,156,253,60,252,113,199,198,173,89,103,5,112,109,138,68,18,250,36,134,95,175,209,122,71,206,254,80,99,221,81,6,
    111,24,224,82,168,9,157,86,115,76,184,83,108,195,160,14,25,207,62,13,126,7,50,104,70,234,72,249,153,46,171,164,
    73,32,94,85,53,56,12,188,211,177,88,22,121,40,10,26,225,242,205,196,57,219,162,186,96,114,118,125,149,239,127,200,
    192,222,55,148,191,181,20,129,146,37,69,172,231,245,102,167,43,54,90,193,19,227,75,58,232,141,131,27,124,39,176,154,
    66,235,135,170,220,84,142,120,38,210,87,41,212,183,248,47,143,137,117,240,65,119,194,30,255,216,21,17,229,4,151,23,
    243,49,208,155,0,215,202,180,79,42,59,217,178,107,218,93,161,63,48,97,189,145,61,78,230,223,190,77,130,140,29,35,
    16,152,100,244,133,51,123,144,67,187,169,136,241,214,165,28,246,204,110,185,91,11,150,237,213,233,197,203,8,166,128,64,
];

#[derive(Debug, Error)]
pub enum RisupError {
    #[error("Empty .risup buffer")]
    Empty,
    #[error("Decompression failed: {0}")]
    Decompress(String),
    #[error("Compression failed: {0}")]
    Compress(String),
    #[error("MessagePack decode failed: {0}")]
    MsgPackDecode(String),
    #[error("MessagePack encode failed: {0}")]
    MsgPackEncode(String),
    #[error("Invalid .risup payload")]
    InvalidPayload,
    #[error("AES-GCM decryption failed")]
    Decrypt,
    #[error("AES-GCM encryption failed")]
    Encrypt,
}

const RISUP_AES_KEY_SEED: &[u8] = b"risupreset";
const RISUP_NONCE: [u8; 12] = [0u8; 12];
const AES_GCM_TAG_LEN: usize = 16;
const MAX_DECOMPRESSED_BYTES: usize = 64 * 1024 * 1024;
const RISUP_PRESET_VERSION: i64 = 2;

fn aes_key() -> [u8; 32] {
    let digest = Sha256::digest(RISUP_AES_KEY_SEED);
    let mut key = [0u8; 32];
    key.copy_from_slice(&digest);
    key
}

fn mp_to_json(val: MpValue) -> JsonValue {
    match val {
        MpValue::Nil => JsonValue::Null,
        MpValue::Boolean(b) => JsonValue::Bool(b),
        MpValue::Integer(i) => {
            if let Some(n) = i.as_i64() {
                JsonValue::Number(Number::from(n))
            } else if let Some(u) = i.as_u64() {
                JsonValue::Number(Number::from(u))
            } else {
                JsonValue::Null
            }
        }
        MpValue::F32(f) => Number::from_f64(f64::from(f))
            .map(JsonValue::Number)
            .unwrap_or(JsonValue::Null),
        MpValue::F64(f) => Number::from_f64(f)
            .map(JsonValue::Number)
            .unwrap_or(JsonValue::Null),
        MpValue::String(s) => JsonValue::String(s.into_str().unwrap_or_default()),
        MpValue::Binary(bytes) => {
            JsonValue::Array(bytes.into_iter().map(JsonValue::from).collect())
        }
        MpValue::Array(items) => JsonValue::Array(items.into_iter().map(mp_to_json).collect()),
        MpValue::Map(pairs) => {
            let mut map = Map::with_capacity(pairs.len());
            for (k, v) in pairs {
                let key_str = match k {
                    MpValue::String(s) => s.into_str().unwrap_or_default(),
                    MpValue::Integer(i) => i.to_string(),
                    MpValue::Boolean(b) => b.to_string(),
                    other => mp_to_json(other).to_string(),
                };
                map.insert(key_str, mp_to_json(v));
            }
            JsonValue::Object(map)
        }
        MpValue::Ext(_, _) => JsonValue::Null,
    }
}

fn json_to_mp(val: &JsonValue) -> MpValue {
    match val {
        JsonValue::Null => MpValue::Nil,
        JsonValue::Bool(b) => MpValue::Boolean(*b),
        JsonValue::Number(n) => {
            if let Some(i) = n.as_i64() {
                MpValue::Integer(i.into())
            } else if let Some(u) = n.as_u64() {
                MpValue::Integer(u.into())
            } else if let Some(f) = n.as_f64() {
                MpValue::F64(f)
            } else {
                MpValue::Nil
            }
        }
        JsonValue::String(s) => MpValue::String(s.as_str().into()),
        JsonValue::Array(arr) => MpValue::Array(arr.iter().map(json_to_mp).collect()),
        JsonValue::Object(map) => MpValue::Map(
            map.iter()
                .map(|(k, v)| (MpValue::String(k.as_str().into()), json_to_mp(v)))
                .collect(),
        ),
    }
}

pub fn decode_risup_preset(buf: &[u8]) -> Result<JsonValue, RisupError> {
    if buf.is_empty() {
        return Err(RisupError::Empty);
    }
    let decoded: Vec<u8> = buf.iter().map(|&b| RISUP_DECODE_MAP[b as usize]).collect();

    let mut unzipped = Vec::new();
    let gz_res = GzDecoder::new(&decoded[..])
        .take((MAX_DECOMPRESSED_BYTES + 1) as u64)
        .read_to_end(&mut unzipped);
    if gz_res.is_err() || unzipped.is_empty() || unzipped.len() > MAX_DECOMPRESSED_BYTES {
        unzipped.clear();
        DeflateDecoder::new(&decoded[..])
            .take((MAX_DECOMPRESSED_BYTES + 1) as u64)
            .read_to_end(&mut unzipped)
            .map_err(|e| RisupError::Decompress(e.to_string()))?;
    }
    if unzipped.len() > MAX_DECOMPRESSED_BYTES {
        return Err(RisupError::Decompress(
            "decompressed preset exceeds 64 MiB limit".to_string(),
        ));
    }

    let mut cursor = Cursor::new(&unzipped[..]);
    let outer = rmpv::decode::read_value(&mut cursor)
        .map_err(|e| RisupError::MsgPackDecode(e.to_string()))?;

    let enc_bytes = match outer {
        MpValue::Map(pairs) => pairs
            .into_iter()
            .find_map(|(k, v)| {
                let key = k.as_str()?;
                if key == "preset" || key == "pres" {
                    match v {
                        MpValue::Binary(b) => Some(b),
                        MpValue::Array(arr) => arr
                            .into_iter()
                            .map(|x| x.as_u64().and_then(|n| u8::try_from(n).ok()))
                            .collect::<Option<Vec<u8>>>(),
                        _ => None,
                    }
                } else {
                    None
                }
            })
            .ok_or(RisupError::InvalidPayload)?,
        _ => return Err(RisupError::InvalidPayload),
    };

    if enc_bytes.len() <= AES_GCM_TAG_LEN {
        return Err(RisupError::InvalidPayload);
    }

    let cipher = Aes256Gcm::new_from_slice(&aes_key()).map_err(|_| RisupError::Decrypt)?;
    let nonce = Nonce::from_slice(&RISUP_NONCE);
    let decrypted = cipher
        .decrypt(nonce, enc_bytes.as_slice())
        .map_err(|_| RisupError::Decrypt)?;

    let mut inner_cursor = Cursor::new(&decrypted[..]);
    let inner = rmpv::decode::read_value(&mut inner_cursor)
        .map_err(|e| RisupError::MsgPackDecode(e.to_string()))?;
    Ok(mp_to_json(inner))
}

pub fn encode_risup_preset(preset: &JsonValue) -> Result<Vec<u8>, RisupError> {
    if !preset.is_object() {
        return Err(RisupError::InvalidPayload);
    }
    let inner_mp = json_to_mp(preset);
    let mut inner_bytes = Vec::new();
    rmpv::encode::write_value(&mut inner_bytes, &inner_mp)
        .map_err(|e| RisupError::MsgPackEncode(e.to_string()))?;

    let cipher = Aes256Gcm::new_from_slice(&aes_key()).map_err(|_| RisupError::Encrypt)?;
    let nonce = Nonce::from_slice(&RISUP_NONCE);
    let enc_buf = cipher
        .encrypt(nonce, inner_bytes.as_slice())
        .map_err(|_| RisupError::Encrypt)?;

    let outer = MpValue::Map(vec![
        (
            MpValue::String("presetVersion".into()),
            MpValue::Integer(RISUP_PRESET_VERSION.into()),
        ),
        (
            MpValue::String("type".into()),
            MpValue::String("preset".into()),
        ),
        (MpValue::String("preset".into()), MpValue::Binary(enc_buf)),
    ]);
    let mut outer_bytes = Vec::new();
    rmpv::encode::write_value(&mut outer_bytes, &outer)
        .map_err(|e| RisupError::MsgPackEncode(e.to_string()))?;

    let mut gz = GzEncoder::new(Vec::new(), Compression::default());
    gz.write_all(&outer_bytes)
        .map_err(|e| RisupError::Compress(e.to_string()))?;
    let zipped = gz
        .finish()
        .map_err(|e| RisupError::Compress(e.to_string()))?;

    Ok(zipped
        .into_iter()
        .map(|b| RISUP_ENCODE_MAP[b as usize])
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn roundtrip_bundled_leave_risup() {
        let risup_path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../prompt/Leave_RisuAI_Preset.risup");
        let raw = std::fs::read(&risup_path).expect("Leave_RisuAI_Preset.risup must exist");
        let decoded = decode_risup_preset(&raw).expect("decode Leave .risup");
        let obj = decoded.as_object().expect("decoded preset must be object");
        let name = obj.get("name").and_then(|v| v.as_str()).unwrap_or("");
        assert!(!name.is_empty(), "preset name missing");
        let tpl = obj
            .get("promptTemplate")
            .and_then(|v| v.as_array())
            .expect("promptTemplate array missing");
        assert!(!tpl.is_empty(), "promptTemplate empty");

        let regexes = obj
            .get("regex")
            .and_then(|v| v.as_array())
            .expect("regex array missing");
        let idx_disp = regexes.iter().position(|r| {
            r.get("type").and_then(|v| v.as_str()) == Some("editdisplay")
                && r.get("out")
                    .and_then(|v| v.as_str())
                    .is_some_and(|s| s.contains("억결"))
        });
        let idx_out = regexes.iter().position(|r| {
            r.get("type").and_then(|v| v.as_str()) == Some("editoutput")
                && r.get("out")
                    .and_then(|v| v.as_str())
                    .is_some_and(|s| s.contains("억결"))
        });
        let idx_card = regexes.iter().position(|r| {
            r.get("comment")
                .and_then(|v| v.as_str())
                .is_some_and(|s| s.contains("<statusdata> 자동 카드 표시"))
        });
        assert!(
            matches!((idx_disp, idx_out, idx_card), (Some(d), Some(o), Some(c)) if d < c && o < c),
            "Leave HUD 억결 normalization regexes must appear before <statusdata> card renderer"
        );
        let idx_cnt_out = regexes.iter().position(|r| {
            r.get("type").and_then(|v| v.as_str()) == Some("editoutput")
                && r.get("comment")
                    .and_then(|v| v.as_str())
                    .is_some_and(|s| s.contains("수사·단위 공백 교정"))
        });
        let idx_cot_out = regexes.iter().position(|r| {
            r.get("type").and_then(|v| v.as_str()) == Some("editoutput")
                && r.get("comment")
                    .and_then(|v| v.as_str())
                    .is_some_and(|s| s.contains("노출 추론 헤더 정리"))
        });
        assert!(
            matches!((idx_cnt_out, idx_cot_out, idx_card), (Some(cnt), Some(cot), Some(c)) if cnt < c && cot < c),
            "Leave counter-spacing and CoT-header cleanup regexes must appear before <statusdata> card renderer"
        );
        let idx_secret_out = regexes.iter().position(|r| {
            r.get("type").and_then(|v| v.as_str()) == Some("editoutput")
                && r.get("in")
                    .and_then(|v| v.as_str())
                    .is_some_and(|s| s.contains("비밀|secret") && s.contains("[\\s\\S]*?"))
        });
        let idx_secret_disp = regexes.iter().position(|r| {
            r.get("type").and_then(|v| v.as_str()) == Some("editdisplay")
                && r.get("in")
                    .and_then(|v| v.as_str())
                    .is_some_and(|s| s.contains("비밀|secret") && s.contains("[\\s\\S]*?"))
        });
        assert!(
            matches!((idx_secret_out, idx_secret_disp, idx_card), (Some(so), Some(sd), Some(c)) if so < c && sd < c),
            "Leave [[비밀]]/[[secret]] editoutput and editdisplay regexes must appear before <statusdata> card renderer"
        );
        assert!(
            !regexes.iter().any(|r| {
                matches!(
                    r.get("type").and_then(|v| v.as_str()),
                    Some("editinput" | "editprocess")
                ) && r
                    .get("in")
                    .and_then(|v| v.as_str())
                    .is_some_and(|s| s.contains("비밀|secret"))
            }),
            "Secret hiding regexes must never rewrite editinput or editprocess"
        );

        let reencoded = encode_risup_preset(&decoded).expect("re-encode .risup");
        let redecoded = decode_risup_preset(&reencoded).expect("decode re-encoded .risup");
        assert_eq!(redecoded, decoded);
    }
}
