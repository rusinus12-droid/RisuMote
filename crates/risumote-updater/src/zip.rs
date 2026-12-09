// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! Minimal ZIP32 reader/writer (Stored + Deflate) with CRC32 & traversal validation.

use std::collections::HashSet;
use std::io::{Read, Write};
use std::sync::OnceLock;

use flate2::read::DeflateDecoder;
use flate2::write::DeflateEncoder;
use flate2::Compression;

use crate::error::UpdateError;

const CRC32_POLY: u32 = 0xedb8_8320;
const ZIP_MAX_NAME_LEN: usize = 300;
const ZIP_EOCD_MIN_LEN: usize = 22;
const ZIP_CD_HEADER_LEN: usize = 46;
const ZIP_LOCAL_HEADER_LEN: usize = 30;
const ZIP_EOCD_MAX_COMMENT: usize = 0xffff;
const ZIP_SIG_EOCD: u32 = 0x0605_4b50;
const ZIP_SIG_CD: u32 = 0x0201_4b50;
const ZIP_SIG_LOCAL: u32 = 0x0403_4b50;
const ZIP_FLAG_ENCRYPTED: u16 = 0x01;
const ZIP_FLAG_UTF8: u16 = 0x0800;
const ZIP_METHOD_STORE: u16 = 0;
const ZIP_METHOD_DEFLATE: u16 = 8;
const ZIP_VERSION_20: u16 = 20;
const ZIP_UNIX_CREATOR_VERSION: u16 = (3 << 8) | ZIP_VERSION_20;
const ZIP_UNIX_REGULAR_FILE_ATTR: u32 = 0o100_000;
const ZIP_DEFAULT_FILE_MODE: u32 = 0o644;
const DOS_EPOCH_YEAR: u16 = 1980;

#[derive(Debug, Clone)]
pub struct ZipEntry {
    pub name: String,
    pub data: Vec<u8>,
    pub mode: u32,
}

#[derive(Debug, Clone)]
pub struct ZipWriteEntry {
    pub name: String,
    pub data: Vec<u8>,
    pub mode: u32,
}

fn crc_table() -> &'static [u32; 256] {
    static TABLE: OnceLock<[u32; 256]> = OnceLock::new();
    TABLE.get_or_init(|| {
        let mut t = [0u32; 256];
        for (n, slot) in t.iter_mut().enumerate() {
            let mut c = n as u32;
            for _ in 0..8 {
                c = if (c & 1) != 0 {
                    CRC32_POLY ^ (c >> 1)
                } else {
                    c >> 1
                };
            }
            *slot = c;
        }
        t
    })
}

pub fn crc32(data: &[u8]) -> u32 {
    let table = crc_table();
    let mut c = 0xffff_ffffu32;
    for &b in data {
        c = table[((c ^ u32::from(b)) & 0xff) as usize] ^ (c >> 8);
    }
    !c
}

fn read_u16_le(buf: &[u8], off: usize) -> Result<u16, UpdateError> {
    let s = buf
        .get(off..off + 2)
        .ok_or_else(|| UpdateError::new("zip_invalid", "ZIP 데이터가 손상되었습니다."))?;
    Ok(u16::from_le_bytes([s[0], s[1]]))
}

fn read_u32_le(buf: &[u8], off: usize) -> Result<u32, UpdateError> {
    let s = buf
        .get(off..off + 4)
        .ok_or_else(|| UpdateError::new("zip_invalid", "ZIP 데이터가 손상되었습니다."))?;
    Ok(u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
}

pub fn assert_safe_entry_name(name: &str) -> Result<(), UpdateError> {
    if name.is_empty() || name.len() > ZIP_MAX_NAME_LEN {
        return Err(UpdateError::new(
            "zip_entry_name_invalid",
            format!("잘못된 ZIP 항목 이름: {name}"),
        ));
    }
    let bytes = name.as_bytes();
    let has_drive = bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':';
    if name.contains('\\') || name.contains('\0') || name.starts_with('/') || has_drive {
        return Err(UpdateError::new(
            "zip_entry_path_unsafe",
            format!("안전하지 않은 ZIP 경로: {name}"),
        ));
    }
    for seg in name.split('/') {
        if seg == ".." || seg == "." {
            return Err(UpdateError::new(
                "zip_entry_path_unsafe",
                format!("안전하지 않은 ZIP 경로: {name}"),
            ));
        }
    }
    Ok(())
}

/// Decodes a ZIP32 archive (Stored + Deflate) while enforcing entry count, size, path safety & CRC.
pub fn read_zip(
    buf: &[u8],
    max_entries: usize,
    max_entry_bytes: usize,
) -> Result<Vec<ZipEntry>, UpdateError> {
    if buf.len() < ZIP_EOCD_MIN_LEN {
        return Err(UpdateError::new("zip_invalid", "ZIP 파일이 아닙니다."));
    }
    let search_start = buf
        .len()
        .saturating_sub(ZIP_EOCD_MIN_LEN + ZIP_EOCD_MAX_COMMENT);
    let mut eocd = None;
    for i in (search_start..=buf.len() - ZIP_EOCD_MIN_LEN).rev() {
        if read_u32_le(buf, i)? == ZIP_SIG_EOCD {
            eocd = Some(i);
            break;
        }
    }
    let eocd =
        eocd.ok_or_else(|| UpdateError::new("zip_invalid", "ZIP 끝 레코드를 찾지 못했습니다."))?;

    let count = usize::from(read_u16_le(buf, eocd + 10)?);
    let cd_size = read_u32_le(buf, eocd + 12)? as usize;
    let cd_offset = read_u32_le(buf, eocd + 16)? as usize;

    if count > max_entries {
        return Err(UpdateError::new(
            "zip_too_many_entries",
            "ZIP 항목이 너무 많습니다.",
        ));
    }
    match cd_offset.checked_add(cd_size) {
        Some(end) if end <= eocd => {}
        _ => {
            return Err(UpdateError::new(
                "zip_invalid",
                "ZIP 중앙 디렉터리가 손상되었습니다.",
            ));
        }
    }

    let mut entries = Vec::with_capacity(count);
    let mut seen = HashSet::with_capacity(count);
    let mut p = cd_offset;
    for _ in 0..count {
        if p + ZIP_CD_HEADER_LEN > eocd || read_u32_le(buf, p)? != ZIP_SIG_CD {
            return Err(UpdateError::new(
                "zip_invalid",
                "ZIP 중앙 디렉터리 항목이 손상되었습니다.",
            ));
        }
        let flags = read_u16_le(buf, p + 8)?;
        let method = read_u16_le(buf, p + 10)?;
        let crc = read_u32_le(buf, p + 16)?;
        let csize = read_u32_le(buf, p + 20)? as usize;
        let usize_hdr = read_u32_le(buf, p + 24)? as usize;
        let nlen = usize::from(read_u16_le(buf, p + 28)?);
        let xlen = usize::from(read_u16_le(buf, p + 30)?);
        let clen = usize::from(read_u16_le(buf, p + 32)?);
        let ext_attr = read_u32_le(buf, p + 38)?;
        let local = read_u32_le(buf, p + 42)? as usize;

        let name_end = p + ZIP_CD_HEADER_LEN + nlen;
        let name_bytes = buf
            .get(p + ZIP_CD_HEADER_LEN..name_end)
            .ok_or_else(|| UpdateError::new("zip_invalid", "ZIP 파일 이름이 잘렸습니다."))?;
        let name = if (flags & ZIP_FLAG_UTF8) != 0 {
            String::from_utf8(name_bytes.to_vec())
                .map_err(|_| UpdateError::new("zip_invalid", "ZIP UTF-8 경로가 손상되었습니다."))?
        } else {
            name_bytes.iter().map(|&b| char::from(b)).collect()
        };
        p = name_end + xlen + clen;

        if (flags & ZIP_FLAG_ENCRYPTED) != 0 {
            return Err(UpdateError::new(
                "zip_encrypted",
                "암호화된 ZIP은 지원하지 않습니다.",
            ));
        }
        assert_safe_entry_name(&name)?;
        if !seen.insert(name.clone()) {
            return Err(UpdateError::new(
                "zip_duplicate_entry",
                format!("중복된 ZIP 항목: {name}"),
            ));
        }
        if name.ends_with('/') {
            continue;
        }
        if usize_hdr > max_entry_bytes || csize > max_entry_bytes {
            return Err(UpdateError::new(
                "zip_entry_too_large",
                format!("ZIP 항목이 너무 큽니다: {name}"),
            ));
        }
        if local + ZIP_LOCAL_HEADER_LEN > cd_offset || read_u32_le(buf, local)? != ZIP_SIG_LOCAL {
            return Err(UpdateError::new(
                "zip_invalid",
                "ZIP 로컬 헤더가 손상되었습니다.",
            ));
        }
        let l_nlen = usize::from(read_u16_le(buf, local + 26)?);
        let l_xlen = usize::from(read_u16_le(buf, local + 28)?);
        let data_start = local + ZIP_LOCAL_HEADER_LEN + l_nlen + l_xlen;
        let data_end = data_start
            .checked_add(csize)
            .ok_or_else(|| UpdateError::new("zip_invalid", "ZIP 오프셋 오버플로우"))?;
        let raw = buf.get(data_start..data_end).ok_or_else(|| {
            UpdateError::new("zip_invalid", format!("ZIP 데이터가 잘렸습니다: {name}"))
        })?;

        let data = match method {
            ZIP_METHOD_STORE => raw.to_vec(),
            ZIP_METHOD_DEFLATE => {
                let mut dec = DeflateDecoder::new(raw).take((max_entry_bytes + 1) as u64);
                let mut out = Vec::new();
                dec.read_to_end(&mut out).map_err(|e| {
                    UpdateError::new("zip_invalid", format!("ZIP 압축 해제 실패 ({name}): {e}"))
                })?;
                if out.len() > max_entry_bytes {
                    return Err(UpdateError::new(
                        "zip_entry_too_large",
                        format!("ZIP 항목이 너무 큽니다: {name}"),
                    ));
                }
                out
            }
            _ => {
                return Err(UpdateError::new(
                    "zip_method_unsupported",
                    format!("지원하지 않는 압축 방식: {name}"),
                ));
            }
        };

        if data.len() != usize_hdr || crc32(&data) != crc {
            return Err(UpdateError::new(
                "zip_crc_mismatch",
                format!("ZIP CRC 검증 실패: {name}"),
            ));
        }
        entries.push(ZipEntry {
            name,
            data,
            mode: (ext_attr >> 16) & 0o777,
        });
    }
    Ok(entries)
}

fn dos_date_time(mtime_utc: &str) -> (u16, u16) {
    // Parse YYYY-MM-DDTHH:MM:SS...
    let mut y = DOS_EPOCH_YEAR;
    let mut mo = 1u16;
    let mut d = 1u16;
    let mut h = 0u16;
    let mut mi = 0u16;
    let mut s = 0u16;
    if let Some((date_part, rest)) = mtime_utc.trim().split_once('T') {
        let mut dp = date_part.split('-');
        if let (Some(ys), Some(ms), Some(ds)) = (dp.next(), dp.next(), dp.next()) {
            y = ys
                .parse::<u16>()
                .unwrap_or(DOS_EPOCH_YEAR)
                .max(DOS_EPOCH_YEAR);
            mo = ms.parse::<u16>().unwrap_or(1).clamp(1, 12);
            d = ds.parse::<u16>().unwrap_or(1).clamp(1, 31);
        }
        let time_clean = rest.trim_end_matches('Z');
        let mut tp = time_clean.split(':');
        if let (Some(hs), Some(mis), Some(ss)) = (tp.next(), tp.next(), tp.next()) {
            h = hs.parse::<u16>().unwrap_or(0).min(23);
            mi = mis.parse::<u16>().unwrap_or(0).min(59);
            let sec_f: f64 = ss.split('+').next().unwrap_or("0").parse().unwrap_or(0.0);
            s = (sec_f.clamp(0.0, 59.0) as u16) / 2;
        }
    }
    let time = (h << 11) | (mi << 5) | s;
    let date = ((y - DOS_EPOCH_YEAR) << 9) | (mo << 5) | d;
    (time, date)
}

/// Writes a deterministic sorted ZIP32 archive with Deflate level 9 / Stored fallback.
pub fn write_zip(entries: &[ZipWriteEntry], mtime_utc: &str) -> Result<Vec<u8>, UpdateError> {
    let (time, date) = dos_date_time(mtime_utc);
    let mut sorted: Vec<&ZipWriteEntry> = entries.iter().collect();
    sorted.sort_by(|a, b| a.name.cmp(&b.name));

    let mut out = Vec::new();
    let mut centrals = Vec::new();

    for e in sorted {
        let name_bytes = e.name.as_bytes();
        let crc = crc32(&e.data);
        let mut enc = DeflateEncoder::new(Vec::new(), Compression::best());
        enc.write_all(&e.data)?;
        let deflated = enc.finish()?;
        let (method, body): (u16, &[u8]) = if deflated.len() < e.data.len() {
            (ZIP_METHOD_DEFLATE, &deflated)
        } else {
            (ZIP_METHOD_STORE, &e.data)
        };
        let mode = if e.mode == 0 {
            ZIP_DEFAULT_FILE_MODE
        } else {
            e.mode
        };
        let offset = out.len() as u32;

        // Local file header (30 bytes)
        out.extend_from_slice(&ZIP_SIG_LOCAL.to_le_bytes());
        out.extend_from_slice(&ZIP_VERSION_20.to_le_bytes());
        out.extend_from_slice(&ZIP_FLAG_UTF8.to_le_bytes());
        out.extend_from_slice(&method.to_le_bytes());
        out.extend_from_slice(&time.to_le_bytes());
        out.extend_from_slice(&date.to_le_bytes());
        out.extend_from_slice(&crc.to_le_bytes());
        out.extend_from_slice(&(body.len() as u32).to_le_bytes());
        out.extend_from_slice(&(e.data.len() as u32).to_le_bytes());
        out.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(name_bytes);
        out.extend_from_slice(body);

        // Central directory header (46 bytes)
        centrals.extend_from_slice(&ZIP_SIG_CD.to_le_bytes());
        centrals.extend_from_slice(&ZIP_UNIX_CREATOR_VERSION.to_le_bytes());
        centrals.extend_from_slice(&ZIP_VERSION_20.to_le_bytes());
        centrals.extend_from_slice(&ZIP_FLAG_UTF8.to_le_bytes());
        centrals.extend_from_slice(&method.to_le_bytes());
        centrals.extend_from_slice(&time.to_le_bytes());
        centrals.extend_from_slice(&date.to_le_bytes());
        centrals.extend_from_slice(&crc.to_le_bytes());
        centrals.extend_from_slice(&(body.len() as u32).to_le_bytes());
        centrals.extend_from_slice(&(e.data.len() as u32).to_le_bytes());
        centrals.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
        centrals.extend_from_slice(&0u16.to_le_bytes());
        centrals.extend_from_slice(&0u16.to_le_bytes());
        centrals.extend_from_slice(&0u16.to_le_bytes());
        centrals.extend_from_slice(&0u16.to_le_bytes());
        centrals.extend_from_slice(
            &(ZIP_UNIX_REGULAR_FILE_ATTR | mode)
                .wrapping_shl(16)
                .to_le_bytes(),
        );
        centrals.extend_from_slice(&offset.to_le_bytes());
        centrals.extend_from_slice(name_bytes);
    }

    let cd_offset = out.len() as u32;
    let cd_size = centrals.len() as u32;
    let count = entries.len() as u16;
    out.extend_from_slice(&centrals);

    // End of central directory record (22 bytes)
    out.extend_from_slice(&ZIP_SIG_EOCD.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&count.to_le_bytes());
    out.extend_from_slice(&count.to_le_bytes());
    out.extend_from_slice(&cd_size.to_le_bytes());
    out.extend_from_slice(&cd_offset.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());

    Ok(out)
}
