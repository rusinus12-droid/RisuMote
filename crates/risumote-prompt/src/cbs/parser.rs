// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! CBS tag scanning: matching closes, top-level args, block bounds.

#[allow(unused_imports)]
use super::*;

pub(crate) fn find_matching_cbs_close(src: &str, open_idx: usize) -> Option<usize> {
    let bytes = src.as_bytes();
    let mut depth = 0usize;
    let mut i = open_idx;
    while i + 1 < bytes.len() {
        if bytes[i] == b'{' && bytes[i + 1] == b'{' {
            depth += 1;
            i += 2;
        } else if bytes[i] == b'}' && bytes[i + 1] == b'}' {
            depth = depth.saturating_sub(1);
            if depth == 0 {
                return Some(i);
            }
            i += 2;
        } else {
            i += 1;
        }
    }
    None
}

pub(crate) fn split_cbs_top_level_args(inner: &str) -> Vec<&str> {
    let bytes = inner.as_bytes();
    let mut parts = Vec::new();
    let mut depth = 0usize;
    let mut start = 0usize;
    let mut i = 0usize;
    while i + 1 < bytes.len() {
        if bytes[i] == b'{' && bytes[i + 1] == b'{' {
            depth += 1;
            i += 2;
        } else if bytes[i] == b'}' && bytes[i + 1] == b'}' {
            depth = depth.saturating_sub(1);
            i += 2;
        } else if depth == 0 && bytes[i] == b':' && bytes[i + 1] == b':' {
            parts.push(&inner[start..i]);
            i += 2;
            start = i;
        } else {
            i += 1;
        }
    }
    parts.push(&inner[start..]);
    parts
}

pub(crate) fn is_block_open_tag(tag_inner: &str) -> bool {
    let lower = tag_inner.to_ascii_lowercase();
    for prefix in [
        "#if_pure",
        "#if",
        "#when",
        "#each",
        "#func",
        "#pure_display",
        "#puredisplay",
        "#pure",
        "#escape",
    ] {
        if let Some(rest) = lower.strip_prefix(prefix) {
            if rest.is_empty() || rest.starts_with(char::is_whitespace) || rest.starts_with(':') {
                return true;
            }
        }
    }
    false
}

pub(crate) struct IfBounds {
    pub(crate) else_start: Option<usize>,
    pub(crate) else_end: usize,
    pub(crate) end_start: usize,
    pub(crate) end_close: usize,
}

pub(crate) fn find_matching_cbs_if_end(src: &str, start_idx: usize) -> Option<IfBounds> {
    let mut block_depth = 0usize;
    let mut else_start: Option<usize> = None;
    let mut else_end = 0usize;
    let mut i = start_idx;
    while i + 1 < src.len() {
        let rel_open = src[i..].find("{{")?;
        let open_idx = i + rel_open;
        let close_idx = find_matching_cbs_close(src, open_idx)?;
        let tag_inner = src[open_idx + 2..close_idx].trim();
        if is_block_open_tag(tag_inner) {
            block_depth += 1;
        } else if tag_inner.starts_with('/') && !tag_inner.starts_with("//") {
            if block_depth == 0 {
                return Some(IfBounds {
                    else_start,
                    else_end,
                    end_start: open_idx,
                    end_close: close_idx,
                });
            }
            block_depth -= 1;
        } else if block_depth == 0
            && tag_inner.eq_ignore_ascii_case(":else")
            && else_start.is_none()
        {
            else_start = Some(open_idx);
            else_end = close_idx + 2;
        }
        i = close_idx + 2;
    }
    None
}

pub(crate) struct BlockBounds {
    pub(crate) end_start: usize,
    pub(crate) end_close: usize,
}

pub(crate) fn find_matching_cbs_block_end(src: &str, start_idx: usize) -> Option<BlockBounds> {
    let mut block_depth = 0usize;
    let mut i = start_idx;
    while i + 1 < src.len() {
        let rel_open = src[i..].find("{{")?;
        let open_idx = i + rel_open;
        let close_idx = find_matching_cbs_close(src, open_idx)?;
        let tag_inner = src[open_idx + 2..close_idx].trim();
        if is_block_open_tag(tag_inner) {
            block_depth += 1;
        } else if tag_inner.starts_with('/') && !tag_inner.starts_with("//") {
            if block_depth == 0 {
                return Some(BlockBounds {
                    end_start: open_idx,
                    end_close: close_idx,
                });
            }
            block_depth -= 1;
        }
        i = close_idx + 2;
    }
    None
}

pub(crate) fn parse_preset_each_header(arg_str: &str) -> (String, String) {
    let top_parts = split_cbs_top_level_args(arg_str);
    if top_parts.len() >= 2 {
        let iter_expr = top_parts[..top_parts.len() - 1]
            .join("::")
            .trim()
            .to_string();
        let slot_name = top_parts[top_parts.len() - 1].trim().to_string();
        return (iter_expr, slot_name);
    }

    let bytes = arg_str.as_bytes();
    let mut depth = 0usize;
    let mut last_ws_start: Option<usize> = None;
    let mut last_ws_end: usize = 0;
    let mut i = 0usize;
    while i < bytes.len() {
        if i + 1 < bytes.len() && bytes[i] == b'{' && bytes[i + 1] == b'{' {
            depth += 1;
            i += 2;
            continue;
        }
        if i + 1 < bytes.len() && bytes[i] == b'}' && bytes[i + 1] == b'}' {
            depth = depth.saturating_sub(1);
            i += 2;
            continue;
        }
        if depth == 0 {
            let ch = arg_str[i..].chars().next().unwrap_or('\0');
            if ch.is_whitespace() {
                let start = i;
                while i < bytes.len() {
                    let c = arg_str[i..].chars().next().unwrap_or('\0');
                    if c.is_whitespace() {
                        i += c.len_utf8();
                    } else {
                        break;
                    }
                }
                if i < bytes.len() {
                    last_ws_start = Some(start);
                    last_ws_end = i;
                }
                continue;
            }
            i += ch.len_utf8();
        } else {
            i += 1;
        }
    }
    if let Some(ws_start) = last_ws_start {
        return (
            arg_str[..ws_start].trim().to_string(),
            arg_str[last_ws_end..].trim().to_string(),
        );
    }
    (arg_str.trim().to_string(), String::new())
}
