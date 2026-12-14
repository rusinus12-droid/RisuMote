// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! Plugin HTML/CSS asset rewriting and sanitizing helpers.

#[allow(unused_imports)]
use super::*;

pub(crate) fn strip_script_tags_ci(input: &str) -> String {
    let lower = input.to_ascii_lowercase();
    let mut out = String::with_capacity(input.len());
    let mut pos = 0usize;
    while let Some(rel) = lower[pos..].find("<script") {
        let start = pos + rel;
        let after = start + 7;
        let boundary_ok = lower
            .as_bytes()
            .get(after)
            .is_none_or(|&b| b.is_ascii_whitespace() || b == b'>' || b == b'/');
        if !boundary_ok {
            out.push_str(&input[pos..after]);
            pos = after;
            continue;
        }
        out.push_str(&input[pos..start]);
        if let Some(close_rel) = lower[after..].find("</script>") {
            pos = after + close_rel + 9;
        } else {
            pos = input.len();
            break;
        }
    }
    if pos < input.len() {
        out.push_str(&input[pos..]);
    }
    out
}

pub(crate) fn strip_paired_block_ci(input: &str, open_prefix: &str, close_tag: &str) -> String {
    let lower = input.to_ascii_lowercase();
    let open_low = open_prefix.to_ascii_lowercase();
    let close_low = close_tag.to_ascii_lowercase();
    if !lower.contains(&open_low) {
        return input.to_string();
    }
    let mut out = String::with_capacity(input.len());
    let mut pos = 0usize;
    while let Some(rel) = lower[pos..].find(&open_low) {
        let start = pos + rel;
        let after = start + open_low.len();
        let boundary_ok = lower
            .as_bytes()
            .get(after)
            .is_none_or(|&b| b.is_ascii_whitespace() || b == b'>' || b == b'/');
        if !boundary_ok {
            out.push_str(&input[pos..after]);
            pos = after;
            continue;
        }
        out.push_str(&input[pos..start]);
        if let Some(close_rel) = lower[after..].find(&close_low) {
            pos = after + close_rel + close_low.len();
        } else {
            pos = input.len();
            break;
        }
    }
    if pos < input.len() {
        out.push_str(&input[pos..]);
    }
    out
}

pub(crate) fn strip_leave_details_ci(input: &str) -> String {
    let lower = input.to_ascii_lowercase();
    if !lower.contains("<details") {
        return input.to_string();
    }
    let mut out = String::with_capacity(input.len());
    let mut pos = 0usize;
    while let Some(rel) = lower[pos..].find("<details") {
        let start = pos + rel;
        let after = start + 8;
        let boundary_ok = lower
            .as_bytes()
            .get(after)
            .is_none_or(|&b| b.is_ascii_whitespace() || b == b'>');
        let Some(gt_rel) = lower[after..].find('>') else {
            break;
        };
        let open_end = after + gt_rel;
        let header_low = &lower[start..=open_end];
        let is_leave_box =
            header_low.contains("leave-hud-card") || header_low.contains("leave-thought-box");
        if !boundary_ok || !is_leave_box {
            out.push_str(&input[pos..=open_end]);
            pos = open_end + 1;
            continue;
        }
        out.push_str(&input[pos..start]);
        if let Some(close_rel) = lower[open_end + 1..].find("</details>") {
            pos = open_end + 1 + close_rel + 10;
        } else {
            pos = input.len();
            break;
        }
    }
    if pos < input.len() {
        out.push_str(&input[pos..]);
    }
    out
}

pub(crate) fn strip_html_comments(input: &str) -> String {
    if !input.contains("<!--") {
        return input.to_string();
    }
    let mut out = String::with_capacity(input.len());
    let mut pos = 0usize;
    while let Some(rel) = input[pos..].find("<!--") {
        let start = pos + rel;
        out.push_str(&input[pos..start]);
        if let Some(end_rel) = input[start + 4..].find("-->") {
            pos = start + 4 + end_rel + 3;
        } else {
            pos = input.len();
            break;
        }
    }
    if pos < input.len() {
        out.push_str(&input[pos..]);
    }
    out
}

pub(crate) fn strip_html_tags_for_text(input: &str) -> String {
    let mut cur = strip_html_comments(input);
    cur = strip_leave_details_ci(&cur);
    cur = risumote_modules::strip_thought_blocks_for_display(&cur);
    for (open_p, close_t) in [
        ("<style", "</style>"),
        ("<script", "</script>"),
        ("<statusdata", "</statusdata>"),
    ] {
        cur = strip_paired_block_ci(&cur, open_p, close_t);
    }

    let mut plain = String::with_capacity(cur.len());
    let mut in_tag = false;
    for ch in cur.chars() {
        if ch == '<' {
            in_tag = true;
        } else if ch == '>' && in_tag {
            in_tag = false;
        } else if !in_tag {
            plain.push(ch);
        }
    }
    plain.trim().to_string()
}

pub(crate) fn strip_media_ext_ci(s: &str) -> &str {
    const EXTS: &[&str] = &[
        ".png", ".jpg", ".jpeg", ".webp", ".gif", ".avif", ".bmp", ".svg",
    ];
    let lower = s.to_ascii_lowercase();
    for ext in EXTS {
        if lower.ends_with(ext) {
            return &s[..s.len() - ext.len()];
        }
    }
    s
}

pub(crate) fn lookup_asset_map_ci(asset_map: Option<&Map<String, Value>>, tok: &str) -> String {
    let Some(map) = asset_map else {
        return String::new();
    };
    if let Some(v) = map.get(tok).and_then(Value::as_str) {
        return v.to_string();
    }
    let lower = tok.to_ascii_lowercase();
    for (k, v) in map {
        if k.eq_ignore_ascii_case(&lower) {
            if let Some(s) = v.as_str() {
                return s.to_string();
            }
        }
    }
    String::new()
}

pub(crate) async fn resolve_plugin_asset_token_url(
    state: &Arc<AppState>,
    raw_token: &str,
    asset_paths_by_name: &HashMap<String, String>,
    lua_asset_paths: Option<&HashMap<String, String>>,
    base_snap: Option<&Value>,
    out_images: Option<&mut Vec<String>>,
) -> String {
    let tok = raw_token.trim();
    if tok.is_empty() {
        return String::new();
    }
    if tok.len() > 12
        && tok
            .get(..10)
            .is_some_and(|p| p.eq_ignore_ascii_case("[[RSASSET:"))
        && tok.ends_with("]]")
    {
        let key = &tok[10..tok.len() - 2];
        return base_snap
            .and_then(|s| s.get("assetMap"))
            .and_then(|m| m.get(key))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
    }
    let lower = tok.to_ascii_lowercase();
    if lower.starts_with("[[rs") || lower == "none" || lower.starts_with("var(") {
        return String::new();
    }

    let mapped_path =
        lookup_asset_token_with_fallback(tok, |k| asset_paths_by_name.get(k).cloned());
    let from_lua = lua_asset_paths.is_some_and(|lm| {
        !lookup_asset_token_with_fallback(tok, |k| lm.get(k).cloned()).is_empty()
    });
    if from_lua && !mapped_path.is_empty() {
        let ref_str = format!("pcpath:{mapped_path}");
        let pc_url = state
            .assets
            .write()
            .await
            .register_pc_ref(&state.asset_hmac_key, &ref_str);
        if !pc_url.is_empty() {
            if let Some(imgs) = out_images {
                if !imgs.contains(&pc_url) {
                    imgs.push(pc_url.clone());
                }
            }
            return pc_url;
        }
    }

    let mut try_paths = Vec::new();
    if lower.starts_with("assets/") {
        try_paths.push(tok.to_string());
    } else if !mapped_path.is_empty() {
        try_paths.push(mapped_path);
        try_paths.push(tok.to_string());
    } else {
        try_paths.push(tok.to_string());
    }

    for p in try_paths {
        if let Some(bytes) = state.plugins.read_image(&p).await {
            if !bytes.is_empty() {
                let b64 = base64::engine::general_purpose::STANDARD.encode(&bytes);
                let data_uri = format!("data:image/png;base64,{b64}");
                let url = state
                    .assets
                    .write()
                    .await
                    .store_data_uri(&state.asset_hmac_key, &data_uri);
                if let Some(imgs) = out_images {
                    if !url.is_empty() && !imgs.contains(&url) {
                        imgs.push(url.clone());
                    }
                }
                return url;
            }
        }
    }

    let map_hit = lookup_asset_map_ci(
        base_snap
            .and_then(|s| s.get("assetMap"))
            .and_then(Value::as_object),
        tok,
    );
    if !map_hit.is_empty() {
        return map_hit;
    }
    String::new()
}

pub(crate) async fn resolve_plugin_inlay_url(
    state: &Arc<AppState>,
    raw_id: &str,
    out_images: Option<&mut Vec<String>>,
) -> String {
    let id = raw_id.trim();
    if id.is_empty() {
        return String::new();
    }
    if let Some(inlay) = state.plugins.read_inlay(id).await {
        if let Some(data_uri) = inlay.get("data").and_then(Value::as_str) {
            if data_uri.starts_with("data:image/") {
                let url = state
                    .assets
                    .write()
                    .await
                    .store_data_uri(&state.asset_hmac_key, data_uri);
                if let Some(imgs) = out_images {
                    if !url.is_empty() && !imgs.contains(&url) {
                        imgs.push(url.clone());
                    }
                }
                return url;
            }
        }
    }
    String::new()
}

pub(crate) fn collect_turn_asset_paths(
    tctx_char: Option<&Value>,
    extra: &HashMap<String, String>,
) -> HashMap<String, String> {
    let mut map = HashMap::new();
    let mut add = |raw_name: &str, raw_path: &str| {
        let name = raw_name.trim();
        let p = raw_path.trim();
        if name.is_empty() || p.is_empty() {
            return;
        }
        map.entry(name.to_string()).or_insert_with(|| p.to_string());
        let lower = name.to_ascii_lowercase();
        map.entry(lower.clone()).or_insert_with(|| p.to_string());
        let no_ext = strip_media_ext_ci(&lower);
        if !no_ext.is_empty() {
            map.entry(no_ext.to_string())
                .or_insert_with(|| p.to_string());
        }
    };
    for (k, v) in extra {
        add(k, v);
    }
    if let Some(arr) = tctx_char
        .and_then(|c| c.get("additionalAssets"))
        .and_then(Value::as_array)
    {
        for entry in arr {
            if let Some(pair) = entry.as_array() {
                if let (Some(n), Some(p)) = (
                    pair.first().and_then(Value::as_str),
                    pair.get(1).and_then(Value::as_str),
                ) {
                    add(n, p);
                }
            } else if let Some(obj) = entry.as_object() {
                if let (Some(n), Some(p)) = (
                    obj.get("name").and_then(Value::as_str),
                    obj.get("key")
                        .or_else(|| obj.get("path"))
                        .and_then(Value::as_str),
                ) {
                    add(n, p);
                }
            }
        }
    }
    map
}

pub(crate) fn replace_all_async<'a, F>(
    input: &'a str,
    prefix: &'a str,
    suffix: &'a str,
    mut replacer: F,
) -> Pin<Box<dyn Future<Output = String> + Send + 'a>>
where
    F: FnMut(String) -> Pin<Box<dyn Future<Output = String> + Send>> + Send + 'a,
{
    Box::pin(async move {
        let lower = input.to_ascii_lowercase();
        let p_lower = prefix.to_ascii_lowercase();
        let s_lower = suffix.to_ascii_lowercase();
        let mut out = String::with_capacity(input.len());
        let mut pos = 0usize;
        while let Some(rel) = lower[pos..].find(&p_lower) {
            let start = pos + rel;
            let body_start = start + prefix.len();
            let Some(end_rel) = lower[body_start..].find(&s_lower) else {
                break;
            };
            let end = body_start + end_rel;
            out.push_str(&input[pos..start]);
            let inner = input[body_start..end].to_string();
            let replacement = replacer(inner).await;
            out.push_str(&replacement);
            pos = end + suffix.len();
        }
        out.push_str(&input[pos..]);
        out
    })
}

pub(crate) fn decode_percent_lossy(raw: &str) -> String {
    if !raw.contains('%') {
        return raw.to_string();
    }
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0usize;
    let hex_val = |b: u8| -> Option<u8> {
        match b {
            b'0'..=b'9' => Some(b - b'0'),
            b'a'..=b'f' => Some(b - b'a' + 10),
            b'A'..=b'F' => Some(b - b'A' + 10),
            _ => None,
        }
    };
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(hi), Some(lo)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2])) {
                out.push((hi << 4) | lo);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

pub(crate) async fn resolve_asset_or_mustache_url(
    state: &Arc<AppState>,
    raw_ref: &str,
    asset_paths: &HashMap<String, String>,
    lua_paths: Option<&HashMap<String, String>>,
    base_snap: Option<&Value>,
    mut out_images: Option<&mut Vec<String>>,
) -> Option<String> {
    let trimmed = raw_ref.trim();
    if trimmed.is_empty() {
        return None;
    }
    let low = trimmed.to_ascii_lowercase();
    if low.starts_with("data:image/") {
        let url = state
            .assets
            .write()
            .await
            .store_data_uri(&state.asset_hmac_key, trimmed);
        if let Some(imgs) = out_images.as_deref_mut() {
            if !url.is_empty() && !imgs.contains(&url) {
                imgs.push(url.clone());
            }
        }
        return Some(url);
    }
    if let Some(inner) = strip_mustache_tag_ci(trimmed, &["inlay", "inlayed"]) {
        return Some(resolve_plugin_inlay_url(state, inner, out_images).await);
    }
    if let Some(inner) = strip_mustache_tag_ci(
        trimmed,
        &["raw", "img", "asset", "image", "path", "emotion"],
    ) {
        return Some(
            resolve_plugin_asset_token_url(
                state,
                inner,
                asset_paths,
                lua_paths,
                base_snap,
                out_images,
            )
            .await,
        );
    }
    if low.starts_with("data:")
        || low.starts_with("http:")
        || low.starts_with("https:")
        || low.starts_with("blob:")
        || low.starts_with('/')
        || low.starts_with('#')
        || low.starts_with("[[rs")
        || low == "none"
        || low.starts_with("var(")
    {
        return None;
    }
    let decoded = decode_percent_lossy(trimmed);
    let mut url = if decoded != trimmed {
        resolve_plugin_asset_token_url(
            state,
            &decoded,
            asset_paths,
            lua_paths,
            base_snap,
            out_images.as_deref_mut(),
        )
        .await
    } else {
        String::new()
    };
    if url.is_empty() {
        url = resolve_plugin_asset_token_url(
            state,
            trimmed,
            asset_paths,
            lua_paths,
            base_snap,
            out_images,
        )
        .await;
    }
    Some(url)
}

pub(crate) async fn rewrite_css_urls(
    state: &Arc<AppState>,
    css: &str,
    asset_paths: &HashMap<String, String>,
    lua_paths: Option<&HashMap<String, String>>,
    base_snap: Option<&Value>,
    quote_char: char,
    mut out_images: Option<&mut Vec<String>>,
) -> String {
    let lower = css.to_ascii_lowercase();
    let mut out = String::with_capacity(css.len());
    let mut pos = 0usize;
    while let Some(rel) = lower[pos..].find("url(") {
        let start = pos + rel;
        let inner_start = start + 4;
        let Some(end_rel) = css[inner_start..].find(')') else {
            break;
        };
        let end = inner_start + end_rel;
        out.push_str(&css[pos..start]);
        let raw_inner = css[inner_start..end].trim();
        let unquoted = raw_inner
            .strip_prefix('"')
            .and_then(|s| s.strip_suffix('"'))
            .or_else(|| {
                raw_inner
                    .strip_prefix('\'')
                    .and_then(|s| s.strip_suffix('\''))
            })
            .unwrap_or(raw_inner)
            .trim();
        let resolved_opt = resolve_asset_or_mustache_url(
            state,
            unquoted,
            asset_paths,
            lua_paths,
            base_snap,
            out_images.as_deref_mut(),
        )
        .await;
        match resolved_opt {
            Some(resolved) if !resolved.is_empty() => {
                out.push_str("url(");
                out.push(quote_char);
                out.push_str(&resolved);
                out.push(quote_char);
                out.push(')');
            }
            _ => {
                out.push_str(&css[start..=end]);
            }
        }
        pos = end + 1;
    }
    out.push_str(&css[pos..]);
    out
}

pub(crate) async fn rewrite_img_tags_and_css(
    state: &Arc<AppState>,
    html: &str,
    asset_paths: &HashMap<String, String>,
    lua_paths: Option<&HashMap<String, String>>,
    base_snap: Option<&Value>,
    mut out_images: Option<&mut Vec<String>>,
) -> String {
    let mut cur = html.to_string();
    let lower_init = cur.to_ascii_lowercase();
    if lower_init.contains("<img") {
        let mut rebuilt = String::with_capacity(cur.len());
        let mut pos = 0usize;
        while let Some(rel) = cur[pos..].to_ascii_lowercase().find("<img") {
            let tag_start = pos + rel;
            let after_img = tag_start + 4;
            let boundary_ok = cur
                .as_bytes()
                .get(after_img)
                .is_none_or(|&b| b.is_ascii_whitespace() || b == b'=' || b == b'>' || b == b'/');
            let Some(gt_rel) = cur[after_img..].find('>') else {
                break;
            };
            let tag_end = after_img + gt_rel;
            if !boundary_ok {
                rebuilt.push_str(&cur[pos..=tag_end]);
                pos = tag_end + 1;
                continue;
            }
            rebuilt.push_str(&cur[pos..tag_start]);
            let tag_slice = &cur[tag_start..=tag_end];
            if let Some(new_tag) = rewrite_single_img_tag(
                state,
                tag_slice,
                asset_paths,
                lua_paths,
                base_snap,
                out_images.as_deref_mut(),
            )
            .await
            {
                rebuilt.push_str(&new_tag);
            } else {
                rebuilt.push_str(tag_slice);
            }
            pos = tag_end + 1;
        }
        rebuilt.push_str(&cur[pos..]);
        cur = rebuilt;
    }

    if cur.to_ascii_lowercase().contains("url(") {
        // Rewrite inline style="..." / style='...'
        let mut rebuilt = String::with_capacity(cur.len());
        let mut pos = 0usize;
        while let Some(rel) = cur[pos..].to_ascii_lowercase().find("style") {
            let st_start = pos + rel;
            let mut scan = st_start + 5;
            let bytes = cur.as_bytes();
            let before_ok = st_start == 0
                || !bytes[st_start - 1].is_ascii_alphanumeric() && bytes[st_start - 1] != b'-';
            while scan < bytes.len() && bytes[scan].is_ascii_whitespace() {
                scan += 1;
            }
            if !before_ok || bytes.get(scan) != Some(&b'=') {
                rebuilt.push_str(&cur[pos..st_start + 5]);
                pos = st_start + 5;
                continue;
            }
            scan += 1;
            while scan < bytes.len() && bytes[scan].is_ascii_whitespace() {
                scan += 1;
            }
            let Some(&quote) = bytes.get(scan).filter(|&&b| b == b'"' || b == b'\'') else {
                rebuilt.push_str(&cur[pos..scan]);
                pos = scan;
                continue;
            };
            let val_start = scan + 1;
            let Some(val_end_rel) = cur[val_start..].find(quote as char) else {
                break;
            };
            let val_end = val_start + val_end_rel;
            rebuilt.push_str(&cur[pos..val_start]);
            let val_slice = &cur[val_start..val_end];
            if val_slice.to_ascii_lowercase().contains("url(") {
                let inner_q = if quote == b'"' { '\'' } else { '"' };
                let rw = rewrite_css_urls(
                    state,
                    val_slice,
                    asset_paths,
                    lua_paths,
                    base_snap,
                    inner_q,
                    out_images.as_deref_mut(),
                )
                .await;
                rebuilt.push_str(&rw);
            } else {
                rebuilt.push_str(val_slice);
            }
            rebuilt.push(quote as char);
            pos = val_end + 1;
        }
        rebuilt.push_str(&cur[pos..]);
        cur = rebuilt;

        // Rewrite <style>...</style>
        if cur.to_ascii_lowercase().contains("<style") {
            let mut rebuilt2 = String::with_capacity(cur.len());
            let mut pos2 = 0usize;
            while let Some(rel) = cur[pos2..].to_ascii_lowercase().find("<style") {
                let s_start = pos2 + rel;
                let Some(gt_rel) = cur[s_start..].find('>') else {
                    break;
                };
                let css_start = s_start + gt_rel + 1;
                let Some(close_rel) = cur[css_start..].to_ascii_lowercase().find("</style>") else {
                    break;
                };
                let css_end = css_start + close_rel;
                rebuilt2.push_str(&cur[pos2..css_start]);
                let css_body = &cur[css_start..css_end];
                if css_body.to_ascii_lowercase().contains("url(") {
                    let rw = rewrite_css_urls(
                        state,
                        css_body,
                        asset_paths,
                        lua_paths,
                        base_snap,
                        '\'',
                        out_images.as_deref_mut(),
                    )
                    .await;
                    rebuilt2.push_str(&rw);
                } else {
                    rebuilt2.push_str(css_body);
                }
                rebuilt2.push_str(&cur[css_end..css_end + 8]);
                pos2 = css_end + 8;
            }
            rebuilt2.push_str(&cur[pos2..]);
            cur = rebuilt2;
        }
    }

    cur
}

pub(crate) async fn rewrite_single_img_tag(
    state: &Arc<AppState>,
    tag: &str,
    asset_paths: &HashMap<String, String>,
    lua_paths: Option<&HashMap<String, String>>,
    base_snap: Option<&Value>,
    mut out_images: Option<&mut Vec<String>>,
) -> Option<String> {
    if tag.len() > 5 && tag.ends_with('>') {
        let inner = tag[4..tag.len() - 1].trim();
        let inner = inner.strip_suffix('/').map(str::trim).unwrap_or(inner);
        if let Some(after_eq) = inner.strip_prefix('=') {
            let raw_eq = after_eq.trim();
            let unquoted = raw_eq
                .strip_prefix('"')
                .and_then(|s| s.strip_suffix('"'))
                .or_else(|| raw_eq.strip_prefix('\'').and_then(|s| s.strip_suffix('\'')))
                .unwrap_or(raw_eq)
                .trim();
            if let Some(resolved) = resolve_asset_or_mustache_url(
                state,
                unquoted,
                asset_paths,
                lua_paths,
                base_snap,
                out_images.as_deref_mut(),
            )
            .await
            {
                if !resolved.is_empty() {
                    return Some(format!("<img class=\"msg-img\" src=\"{resolved}\" />"));
                }
            }
        }
    }

    let lower = tag.to_ascii_lowercase();
    let bytes = tag.as_bytes();
    let mut scan = 0usize;
    while let Some(rel) = lower[scan..].find("src") {
        let idx = scan + rel;
        let before_ok =
            idx > 0 && !bytes[idx - 1].is_ascii_alphanumeric() && bytes[idx - 1] != b'-';
        let mut after = idx + 3;
        while after < bytes.len() && bytes[after].is_ascii_whitespace() {
            after += 1;
        }
        if !before_ok || bytes.get(after) != Some(&b'=') {
            scan = idx + 3;
            continue;
        }
        after += 1;
        while after < bytes.len() && bytes[after].is_ascii_whitespace() {
            after += 1;
        }
        let (val_start, val_end, raw_src) = match bytes.get(after) {
            Some(&q @ (b'"' | b'\'')) => {
                let vs = after + 1;
                let ve_rel = tag[vs..].find(q as char)?;
                (after, vs + ve_rel + 1, tag[vs..vs + ve_rel].trim())
            }
            _ => {
                let vs = after;
                let mut ve = vs;
                while ve < bytes.len() && !bytes[ve].is_ascii_whitespace() && bytes[ve] != b'>' {
                    ve += 1;
                }
                (vs, ve, tag[vs..ve].trim())
            }
        };

        let src_low = raw_src.to_ascii_lowercase();
        let next_url = resolve_asset_or_mustache_url(
            state,
            raw_src,
            asset_paths,
            lua_paths,
            base_snap,
            out_images,
        )
        .await?;

        if next_url.is_empty() && !src_low.starts_with("{{") {
            return None;
        }
        let mut out = String::with_capacity(tag.len());
        out.push_str(&tag[..val_start]);
        out.push('"');
        out.push_str(&next_url);
        out.push('"');
        out.push_str(&tag[val_end..]);
        return Some(out);
    }
    None
}

pub(crate) fn strip_mustache_tag_ci<'a>(raw: &'a str, prefixes: &[&str]) -> Option<&'a str> {
    let trimmed = raw.trim();
    if !trimmed.starts_with("{{") || !trimmed.ends_with("}}") {
        return None;
    }
    let inner = &trimmed[2..trimmed.len() - 2];
    for p in prefixes {
        let prefix = format!("{p}::");
        if inner
            .get(..prefix.len())
            .is_some_and(|head| head.eq_ignore_ascii_case(&prefix))
        {
            return Some(inner[prefix.len()..].trim());
        }
    }
    None
}

pub(crate) async fn resolve_plugin_html_assets_with_images(
    state: &Arc<AppState>,
    raw_html: &str,
    asset_paths_by_name: &HashMap<String, String>,
    lua_asset_paths: Option<&HashMap<String, String>>,
    base_snap: Option<&Value>,
    out_images: Option<&mut Vec<String>>,
) -> String {
    if raw_html.is_empty() {
        return String::new();
    }
    let mut next_html = strip_script_tags_ci(raw_html);
    if next_html.contains("{{") && next_html.contains("}}") {
        let catalog = state.runtime.read().await.catalog.clone();
        let mut cbs = build_cbs_ctx_from_snapshot(base_snap, &catalog, "char", None);
        next_html = eval_preset_cbs(&next_html, &mut cbs);
    }

    let tctx = state.plugins.get_turn_context().await;
    let combined_paths = collect_turn_asset_paths(tctx.char_obj.as_ref(), asset_paths_by_name);

    let mut collected_imgs = out_images.as_deref().cloned().unwrap_or_default();
    next_html = rewrite_img_tags_and_css(
        state,
        &next_html,
        &combined_paths,
        lua_asset_paths,
        base_snap,
        Some(&mut collected_imgs),
    )
    .await;

    if next_html.to_ascii_lowercase().contains("::") {
        let imgs_shared = Arc::new(std::sync::Mutex::new(std::mem::take(&mut collected_imgs)));
        let push_local_imgs = |target: &Arc<std::sync::Mutex<Vec<String>>>, items: Vec<String>| {
            if !items.is_empty() {
                let mut g = target.lock().unwrap();
                for u in items {
                    if !u.is_empty() && !g.contains(&u) {
                        g.push(u);
                    }
                }
            }
        };
        for tag in ["{{inlay::", "{{inlayed::"] {
            if next_html.to_ascii_lowercase().contains(tag) {
                next_html = replace_all_async(&next_html, tag, "}}", |inner| {
                    let st = state.clone();
                    let dst = imgs_shared.clone();
                    Box::pin(async move {
                        let mut local = Vec::new();
                        let url = resolve_plugin_inlay_url(&st, &inner, Some(&mut local)).await;
                        push_local_imgs(&dst, local);
                        if url.is_empty() {
                            String::new()
                        } else {
                            format!("<img class=\"msg-img\" src=\"{url}\" />")
                        }
                    })
                })
                .await;
            }
        }
        for tag in ["{{raw::", "{{path::"] {
            if next_html.to_ascii_lowercase().contains(tag) {
                let cp = combined_paths.clone();
                let lp = lua_asset_paths.cloned();
                let bs = base_snap.cloned();
                next_html = replace_all_async(&next_html, tag, "}}", |inner| {
                    let st = state.clone();
                    let cp_c = cp.clone();
                    let lp_c = lp.clone();
                    let bs_c = bs.clone();
                    let dst = imgs_shared.clone();
                    Box::pin(async move {
                        let mut local = Vec::new();
                        let url = resolve_plugin_asset_token_url(
                            &st,
                            &inner,
                            &cp_c,
                            lp_c.as_ref(),
                            bs_c.as_ref(),
                            Some(&mut local),
                        )
                        .await;
                        push_local_imgs(&dst, local);
                        url
                    })
                })
                .await;
            }
        }
        for tag in ["{{img::", "{{asset::", "{{image::", "{{emotion::"] {
            if next_html.to_ascii_lowercase().contains(tag) {
                let cp = combined_paths.clone();
                let lp = lua_asset_paths.cloned();
                let bs = base_snap.cloned();
                next_html = replace_all_async(&next_html, tag, "}}", |inner| {
                    let st = state.clone();
                    let cp_c = cp.clone();
                    let lp_c = lp.clone();
                    let bs_c = bs.clone();
                    let dst = imgs_shared.clone();
                    Box::pin(async move {
                        let mut local = Vec::new();
                        let url = resolve_plugin_asset_token_url(
                            &st,
                            &inner,
                            &cp_c,
                            lp_c.as_ref(),
                            bs_c.as_ref(),
                            Some(&mut local),
                        )
                        .await;
                        push_local_imgs(&dst, local);
                        if url.is_empty() {
                            String::new()
                        } else {
                            format!("<img class=\"msg-img\" src=\"{url}\" />")
                        }
                    })
                })
                .await;
            }
        }
        collected_imgs = imgs_shared.lock().unwrap().clone();
    }

    if let Some(dst) = out_images {
        for u in collected_imgs {
            if !u.is_empty() && !dst.contains(&u) {
                dst.push(u);
            }
        }
    }
    next_html
}

pub(crate) async fn resolve_plugin_html_assets(
    state: &Arc<AppState>,
    raw_html: &str,
    asset_paths_by_name: &HashMap<String, String>,
    lua_asset_paths: Option<&HashMap<String, String>>,
    base_snap: Option<&Value>,
) -> String {
    resolve_plugin_html_assets_with_images(
        state,
        raw_html,
        asset_paths_by_name,
        lua_asset_paths,
        base_snap,
        None,
    )
    .await
}

pub(crate) async fn resolve_plugin_ui_assets(
    state: &Arc<AppState>,
    ui_val: Value,
    base_snap: Option<&Value>,
) -> Value {
    let empty_paths = HashMap::new();
    let Some(mut obj) = ui_val.as_object().cloned() else {
        return ui_val;
    };
    if let Some(html) = obj.get("html").and_then(Value::as_str).map(str::to_string) {
        let resolved =
            resolve_plugin_html_assets(state, &html, &empty_paths, None, base_snap).await;
        obj.insert("html".into(), Value::String(resolved));
        return Value::Object(obj);
    }
    if let Some(arr) = obj.get("rootWidgets").and_then(Value::as_array).cloned() {
        let mut next_widgets = Vec::with_capacity(arr.len());
        for w in arr {
            if let Some(mut w_obj) = w.as_object().cloned() {
                if let Some(html) = w_obj
                    .get("html")
                    .and_then(Value::as_str)
                    .map(str::to_string)
                {
                    let resolved =
                        resolve_plugin_html_assets(state, &html, &empty_paths, None, base_snap)
                            .await;
                    w_obj.insert("html".into(), Value::String(resolved));
                }
                next_widgets.push(Value::Object(w_obj));
            } else {
                next_widgets.push(w);
            }
        }
        obj.insert("rootWidgets".into(), Value::Array(next_widgets));
    }
    Value::Object(obj)
}

pub(crate) fn is_valid_hex32(id: &str) -> bool {
    id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit())
}

pub(crate) fn is_safe_blob_mime(mime: &str) -> bool {
    let lower = mime.trim().to_ascii_lowercase();
    if let Some(rest) = lower.strip_prefix("image/") {
        matches!(rest, "png" | "jpeg" | "gif" | "webp" | "avif" | "bmp")
    } else if let Some(rest) = lower.strip_prefix("audio/") {
        !rest.is_empty()
            && rest
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'+' | b'-'))
    } else if let Some(rest) = lower.strip_prefix("video/") {
        !rest.is_empty()
            && rest
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'+' | b'-'))
    } else {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::strip_html_tags_for_text;

    #[test]
    fn strip_html_tags_for_text_removes_nested_orphan_and_variant_thought_blocks() {
        let with_inner = "<Thoughts>Step 1.\nClose </Thoughts> before prose.\nStep 2.</Thoughts>\n\nVisible prose.";
        assert_eq!(strip_html_tags_for_text(with_inner), "Visible prose.");

        let with_orphan = "Leaked reasoning.\n</Thoughts>\n\nVisible prose.";
        assert_eq!(strip_html_tags_for_text(with_orphan), "Visible prose.");

        let variants = "<thought>T1</thought>\n<reasoning>R1</reasoning>\nActual text.";
        assert_eq!(strip_html_tags_for_text(variants), "Actual text.");
    }
}
