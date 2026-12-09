// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt

use std::io::{Read, Write};

use base64::Engine as _;
use flate2::read::DeflateDecoder;
use flate2::write::DeflateEncoder;
use flate2::Compression;
use risumote_core::util::detect_image_mime;

use super::GeneratedImage;

const CRC32_POLY: u32 = 0xedb8_8320;
const MAX_ZIP_IMAGE_BYTES: usize = 64 * 1024 * 1024;
const ZIP_EOCD_SEARCH_MAX: usize = 65_557;
const ZIP_SIG_LOCAL: u32 = 0x0403_4b50;
const ZIP_SIG_CD: u32 = 0x0201_4b50;
const ZIP_SIG_EOCD: u32 = 0x0605_4b50;

pub fn detect_image_mime_from_bytes(buf: &[u8], name_hint: &str) -> &'static str {
    let (mime, _) = detect_image_mime(buf);
    if mime != "application/octet-stream" {
        return mime;
    }
    let lower = name_hint.to_ascii_lowercase();
    if lower.ends_with(".jpg") || lower.ends_with(".jpeg") {
        return "image/jpeg";
    }
    if lower.ends_with(".webp") {
        return "image/webp";
    }
    if lower.ends_with(".gif") {
        return "image/gif";
    }
    "image/png"
}

pub fn crc32(buf: &[u8]) -> u32 {
    let mut crc: u32 = 0xffff_ffff;
    for &byte in buf {
        crc ^= byte as u32;
        for _ in 0..8 {
            crc = if (crc & 1) != 0 {
                CRC32_POLY ^ (crc >> 1)
            } else {
                crc >> 1
            };
        }
    }
    crc ^ 0xffff_ffff
}

/// Create a minimal single-file ZIP archive (Stored or raw Deflate).
pub fn build_single_file_zip(filename: &str, data: &[u8], compress: bool) -> Vec<u8> {
    let fname = if filename.is_empty() {
        "image.png"
    } else {
        filename
    };
    let name_bytes = fname.as_bytes();
    let crc = crc32(data);

    let (method, body) = if compress {
        let mut enc = DeflateEncoder::new(Vec::new(), Compression::default());
        enc.write_all(data).expect("deflate write");
        (8u16, enc.finish().expect("deflate finish"))
    } else {
        (0u16, data.to_vec())
    };

    let mut lh = vec![0u8; 30];
    lh[0..4].copy_from_slice(&ZIP_SIG_LOCAL.to_le_bytes());
    lh[4..6].copy_from_slice(&20u16.to_le_bytes());
    lh[8..10].copy_from_slice(&method.to_le_bytes());
    lh[14..18].copy_from_slice(&crc.to_le_bytes());
    lh[18..22].copy_from_slice(&(body.len() as u32).to_le_bytes());
    lh[22..26].copy_from_slice(&(data.len() as u32).to_le_bytes());
    lh[26..28].copy_from_slice(&(name_bytes.len() as u16).to_le_bytes());

    let mut ch = vec![0u8; 46];
    ch[0..4].copy_from_slice(&ZIP_SIG_CD.to_le_bytes());
    ch[4..6].copy_from_slice(&20u16.to_le_bytes());
    ch[6..8].copy_from_slice(&20u16.to_le_bytes());
    ch[10..12].copy_from_slice(&method.to_le_bytes());
    ch[16..20].copy_from_slice(&crc.to_le_bytes());
    ch[20..24].copy_from_slice(&(body.len() as u32).to_le_bytes());
    ch[24..28].copy_from_slice(&(data.len() as u32).to_le_bytes());
    ch[28..30].copy_from_slice(&(name_bytes.len() as u16).to_le_bytes());
    ch[42..46].copy_from_slice(&0u32.to_le_bytes());

    let cd_offset = (lh.len() + name_bytes.len() + body.len()) as u32;
    let cd_size = (ch.len() + name_bytes.len()) as u32;
    let mut eocd = vec![0u8; 22];
    eocd[0..4].copy_from_slice(&ZIP_SIG_EOCD.to_le_bytes());
    eocd[8..10].copy_from_slice(&1u16.to_le_bytes());
    eocd[10..12].copy_from_slice(&1u16.to_le_bytes());
    eocd[12..16].copy_from_slice(&cd_size.to_le_bytes());
    eocd[16..20].copy_from_slice(&cd_offset.to_le_bytes());

    let mut out = Vec::with_capacity(lh.len() + name_bytes.len() * 2 + body.len() + ch.len() + 22);
    out.extend_from_slice(&lh);
    out.extend_from_slice(name_bytes);
    out.extend_from_slice(&body);
    out.extend_from_slice(&ch);
    out.extend_from_slice(name_bytes);
    out.extend_from_slice(&eocd);
    out
}

fn read_u16_le(buf: &[u8], off: usize) -> Option<u16> {
    let slice = buf.get(off..off + 2)?;
    Some(u16::from_le_bytes([slice[0], slice[1]]))
}

fn read_u32_le(buf: &[u8], off: usize) -> Option<u32> {
    let slice = buf.get(off..off + 4)?;
    Some(u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

fn is_image_filename(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.ends_with(".png")
        || lower.ends_with(".jpg")
        || lower.ends_with(".jpeg")
        || lower.ends_with(".webp")
        || lower.ends_with(".gif")
}

/// Extract the first image entry from a ZIP archive (supports Stored & Deflate methods).
pub fn extract_first_image_from_zip(buf: &[u8]) -> Result<GeneratedImage, String> {
    if buf.len() < 22 {
        return Err("NovelAI ZIP 응답이 너무 짧습니다.".to_string());
    }

    let decode_entry =
        |method: u16, comp_slice: &[u8], name_hint: &str| -> Result<GeneratedImage, String> {
            let raw_bytes = match method {
                0 => comp_slice.to_vec(),
                8 => {
                    let mut dec =
                        DeflateDecoder::new(comp_slice).take((MAX_ZIP_IMAGE_BYTES + 1) as u64);
                    let mut out = Vec::new();
                    dec.read_to_end(&mut out)
                        .map_err(|e| format!("ZIP 압축 해제 실패: {e}"))?;
                    if out.len() > MAX_ZIP_IMAGE_BYTES {
                        return Err("압축 해제된 이미지 크기가 64MB 제한을 초과했습니다.".into());
                    }
                    out
                }
                other => {
                    return Err(format!(
                        "지원하지 않는 ZIP 압축 방식입니다 (method={other})."
                    ));
                }
            };
            let mime = detect_image_mime_from_bytes(&raw_bytes, name_hint).to_string();
            let data_uri = format!(
                "data:{mime};base64,{}",
                base64::engine::general_purpose::STANDARD.encode(&raw_bytes)
            );
            Ok(GeneratedImage {
                bytes: raw_bytes,
                mime,
                filename: name_hint.to_string(),
                data_uri,
            })
        };

    // 1) Central Directory scan from EOCD
    let min_search = buf.len().saturating_sub(ZIP_EOCD_SEARCH_MAX);
    let mut eocd_offset = None;
    for i in (min_search..=buf.len() - 22).rev() {
        if read_u32_le(buf, i) == Some(ZIP_SIG_EOCD) {
            eocd_offset = Some(i);
            break;
        }
    }

    if let Some(eocd_off) = eocd_offset {
        let total_entries = read_u16_le(buf, eocd_off + 10).unwrap_or(0) as usize;
        let cd_offset = read_u32_le(buf, eocd_off + 16).unwrap_or(0) as usize;
        let mut ptr = cd_offset;
        let mut fallback_entry: Option<(u16, usize, usize, String)> = None;

        for _ in 0..total_entries {
            if ptr + 46 > eocd_off || read_u32_le(buf, ptr) != Some(ZIP_SIG_CD) {
                break;
            }
            let method = read_u16_le(buf, ptr + 10).unwrap_or(0);
            let comp_size = read_u32_le(buf, ptr + 20).unwrap_or(0) as usize;
            let name_len = read_u16_le(buf, ptr + 28).unwrap_or(0) as usize;
            let extra_len = read_u16_le(buf, ptr + 30).unwrap_or(0) as usize;
            let comment_len = read_u16_le(buf, ptr + 32).unwrap_or(0) as usize;
            let local_off = read_u32_le(buf, ptr + 42).unwrap_or(0) as usize;
            let name_end = ptr + 46 + name_len;
            if name_end > eocd_off {
                break;
            }
            let name = String::from_utf8_lossy(&buf[ptr + 46..name_end]).to_string();
            ptr = name_end + extra_len + comment_len;

            if name.ends_with('/') || local_off + 30 > buf.len() {
                continue;
            }
            if read_u32_le(buf, local_off) != Some(ZIP_SIG_LOCAL) {
                continue;
            }
            let lh_name_len = read_u16_le(buf, local_off + 26).unwrap_or(0) as usize;
            let lh_extra_len = read_u16_le(buf, local_off + 28).unwrap_or(0) as usize;
            let data_start = local_off + 30 + lh_name_len + lh_extra_len;
            if data_start + comp_size > buf.len() {
                continue;
            }

            if is_image_filename(&name) {
                return decode_entry(method, &buf[data_start..data_start + comp_size], &name);
            }
            if fallback_entry.is_none() && comp_size > 0 {
                fallback_entry = Some((method, data_start, comp_size, name));
            }
        }

        if let Some((method, data_start, comp_size, name)) = fallback_entry {
            return decode_entry(method, &buf[data_start..data_start + comp_size], &name);
        }
    }

    // 2) Fallback: sequential Local File Headers
    let mut pos = 0usize;
    while pos + 30 <= buf.len() {
        if read_u32_le(buf, pos) != Some(ZIP_SIG_LOCAL) {
            break;
        }
        let method = read_u16_le(buf, pos + 8).unwrap_or(0);
        let comp_size = read_u32_le(buf, pos + 18).unwrap_or(0) as usize;
        let name_len = read_u16_le(buf, pos + 26).unwrap_or(0) as usize;
        let extra_len = read_u16_le(buf, pos + 28).unwrap_or(0) as usize;
        let Some(name_slice) = buf.get(pos + 30..pos + 30 + name_len) else {
            break;
        };
        let name = String::from_utf8_lossy(name_slice).to_string();
        let data_start = pos + 30 + name_len + extra_len;
        if !name.ends_with('/') && comp_size > 0 && data_start + comp_size <= buf.len() {
            return decode_entry(method, &buf[data_start..data_start + comp_size], &name);
        }
        if comp_size == 0 {
            break;
        }
        pos = data_start + comp_size;
    }

    Err("ZIP 응답에서 이미지 파일을 찾지 못했습니다.".to_string())
}
