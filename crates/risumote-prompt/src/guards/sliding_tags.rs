// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! Sliding structural tag window handling.

#[allow(unused_imports)]
use super::*;

pub(crate) fn strip_all_xml_tags_normalized(text: &str) -> String {
    let re_tag = Regex::new(r"<[^>]+>").expect("re");
    let re_ws = Regex::new(r"\s+").expect("re");
    let no_tags = regex_replace_all(&re_tag, text, " ");
    regex_replace_all(&re_ws, &no_tags, " ").trim().to_string()
}

pub(crate) fn extract_xml_tag_names(text: &str) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    let re = Regex::new(r"<([a-zA-Z][a-zA-Z0-9_-]*)(?=[\s>/])[^>]*\/?>").expect("re");
    for m in re.find_iter(text) {
        if let Some(range) = m.group(1) {
            let tag = text[range].to_ascii_lowercase();
            if !tag.is_empty() && !SLIDING_TAG_EXCLUDE.contains(&tag.as_str()) {
                out.insert(tag);
            }
        }
    }
    out
}

pub(crate) fn remove_tag_names_from_text(text: &str, tag_names: &BTreeSet<String>) -> String {
    let mut out = text.to_string();
    for tag in tag_names {
        let esc = escape_regexp_str(tag);
        let paired_pat = format!(r"<{esc}\b[^>]*>[\s\S]*?</{esc}\s*>");
        let single_pat = format!(r"<{esc}\b[^>]*/?>");
        if let Ok(re_paired) = Regex::with_flags(&paired_pat, "i") {
            out = regex_replace_all(&re_paired, &out, "");
        }
        if let Ok(re_single) = Regex::with_flags(&single_pat, "i") {
            out = regex_replace_all(&re_single, &out, "");
        }
    }
    out
}

pub(crate) fn normalize_paragraph_spacing(text: &str) -> String {
    let unix = text.replace("\r\n", "\n");
    let re_nl = Regex::new(r"\n{3,}").expect("re");
    regex_replace_all(&re_nl, &unix, "\n\n").trim().to_string()
}

/// Restores custom inline/status tags stripped from older assistant turns by sliding-window module scripts,
/// preserving prefix KV cache.
pub fn restore_sliding_stripped_assistant_tags(
    pre_edit_messages: &[PromptMessage],
    post_edit_messages: &[PromptMessage],
) -> Vec<PromptMessage> {
    if pre_edit_messages.is_empty() || post_edit_messages.is_empty() {
        return post_edit_messages.to_vec();
    }

    let pre_assts: Vec<(usize, &PromptMessage)> = pre_edit_messages
        .iter()
        .enumerate()
        .filter(|(_, m)| m.role == "assistant")
        .collect();
    let post_assts: Vec<(usize, &PromptMessage)> = post_edit_messages
        .iter()
        .enumerate()
        .filter(|(_, m)| m.role == "assistant")
        .collect();
    if pre_assts.len() < 2 || post_assts.len() < 2 {
        return post_edit_messages.to_vec();
    }

    let mut memo_to_pre_idx: BTreeMap<String, usize> = BTreeMap::new();
    for (i, (_, m)) in pre_assts.iter().enumerate() {
        if let Some(memo) = m.memo.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            memo_to_pre_idx.entry(memo.to_string()).or_insert(i);
        }
    }

    let mut used_pre = BTreeSet::new();
    let mut seq_cursor = 0usize;
    struct MsgPair<'a> {
        pre: &'a PromptMessage,
        post: &'a PromptMessage,
        post_msg_idx: usize,
    }
    let mut pairs: Vec<MsgPair<'_>> = Vec::new();
    let pre_norm_cache: Vec<String> = pre_assts
        .iter()
        .map(|(_, m)| strip_all_xml_tags_normalized(&m.content))
        .collect();

    for (post_msg_idx, post_msg) in post_assts {
        let mut matched_pre_idx: Option<usize> = None;
        if let Some(memo) = post_msg
            .memo
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            if let Some(&cand) = memo_to_pre_idx.get(memo) {
                if !used_pre.contains(&cand) {
                    matched_pre_idx = Some(cand);
                }
            }
        }
        if matched_pre_idx.is_none() {
            let post_norm = strip_all_xml_tags_normalized(&post_msg.content);
            for (j, pre_norm) in pre_norm_cache.iter().enumerate().skip(seq_cursor) {
                if !used_pre.contains(&j) && pre_norm == &post_norm {
                    matched_pre_idx = Some(j);
                    break;
                }
            }
            if matched_pre_idx.is_none() && post_norm.chars().count() >= 24 {
                let probe = truncate_chars(&post_norm, 40);
                for (j, pre_norm) in pre_norm_cache.iter().enumerate().skip(seq_cursor) {
                    if used_pre.contains(&j) {
                        continue;
                    }
                    let pre_probe = truncate_chars(pre_norm, 40);
                    if pre_norm.contains(probe)
                        || (pre_norm.chars().count() >= 24 && post_norm.contains(pre_probe))
                    {
                        matched_pre_idx = Some(j);
                        break;
                    }
                }
            }
        }
        if let Some(idx) = matched_pre_idx {
            used_pre.insert(idx);
            seq_cursor = seq_cursor.max(idx + 1);
            pairs.push(MsgPair {
                pre: pre_assts[idx].1,
                post: post_msg,
                post_msg_idx,
            });
        }
    }

    if pairs.len() < 2 {
        return post_edit_messages.to_vec();
    }

    let mut system_tag_schemas = BTreeSet::new();
    for m in post_edit_messages {
        if m.role == "system" {
            for t in extract_xml_tag_names(&m.content) {
                system_tag_schemas.insert(t);
            }
        }
    }

    let last_idx = pairs.len() - 1;
    #[derive(Default)]
    struct TagStat {
        kept_indices: Vec<usize>,
        stripped_indices: Vec<usize>,
        pre_had_on_last: bool,
        post_kept_on_last: bool,
    }
    let mut tag_stats: BTreeMap<String, TagStat> = BTreeMap::new();
    for (p, pair) in pairs.iter().enumerate() {
        let pre_tags = extract_xml_tag_names(&pair.pre.content);
        for tag in pre_tags {
            let present_in_post =
                Regex::with_flags(&format!(r"<{}(?=[\s>/])", escape_regexp_str(&tag)), "i")
                    .is_ok_and(|re| re.find(&pair.post.content).is_some());
            let st = tag_stats.entry(tag).or_default();
            if p == last_idx {
                st.pre_had_on_last = true;
            }
            if present_in_post {
                st.kept_indices.push(p);
                if p == last_idx {
                    st.post_kept_on_last = true;
                }
            } else {
                st.stripped_indices.push(p);
            }
        }
    }

    let any_tag_kept_on_last = tag_stats
        .values()
        .any(|st| st.kept_indices.contains(&last_idx));
    let mut sliding_tags = BTreeSet::new();
    for (tag, st) in &tag_stats {
        if st.stripped_indices.is_empty() {
            continue;
        }
        if st.pre_had_on_last && !st.post_kept_on_last {
            continue;
        }
        let max_kept = st.kept_indices.iter().copied().max();
        let max_stripped = st.stripped_indices.iter().copied().max().unwrap_or(0);
        if max_kept.is_some_and(|mk| mk > max_stripped) {
            sliding_tags.insert(tag.clone());
            continue;
        }
        if st.stripped_indices.iter().all(|&idx| idx < last_idx)
            && !st.pre_had_on_last
            && system_tag_schemas.contains(tag)
            && (any_tag_kept_on_last || tag.contains('-'))
        {
            sliding_tags.insert(tag.clone());
        }
    }

    if sliding_tags.is_empty() {
        return post_edit_messages.to_vec();
    }

    let sliding_alt = sliding_tags
        .iter()
        .map(|s| escape_regexp_str(s))
        .collect::<Vec<_>>()
        .join("|");
    let sliding_token_pat = format!(
        r"<(?:{sliding_alt})\b[^>]*>[\s\S]*?</(?:{sliding_alt})\s*>|<(?:{sliding_alt})\b[^>]*/?>"
    );
    let Ok(sliding_token_re) = Regex::with_flags(&sliding_token_pat, "i") else {
        return post_edit_messages.to_vec();
    };
    let head_tag_re = Regex::new(r"^<([a-zA-Z][a-zA-Z0-9_-]*)").expect("re");

    let mut out = post_edit_messages.to_vec();
    for pair in &pairs {
        let pre_content = &pair.pre.content;
        let post_content = &pair.post.content;
        let pre_tags = extract_xml_tag_names(pre_content);
        let lost_sliding = sliding_tags.iter().any(|t| {
            pre_tags.contains(t)
                && Regex::with_flags(&format!(r"<{}(?=[\s>/])", escape_regexp_str(t)), "i")
                    .is_ok_and(|re| re.find(post_content).is_none())
        });
        if !lost_sliding {
            continue;
        }

        if normalize_paragraph_spacing(&remove_tag_names_from_text(pre_content, &sliding_tags))
            == normalize_paragraph_spacing(post_content)
        {
            if post_content != pre_content {
                out[pair.post_msg_idx].content = pre_content.clone();
            }
            continue;
        }

        let mut next_content = post_content.clone();
        for m in sliding_token_re.find_iter(pre_content) {
            let raw_tag = &pre_content[m.start()..m.end()];
            let tag_name = head_tag_re
                .find(raw_tag)
                .and_then(|hm| hm.group(1))
                .map(|r| raw_tag[r].to_ascii_lowercase())
                .unwrap_or_default();
            if tag_name.is_empty() || next_content.contains(raw_tag) {
                continue;
            }
            let before_plain = remove_tag_names_from_text(&pre_content[..m.start()], &sliding_tags)
                .trim_end()
                .to_string();
            let after_plain = remove_tag_names_from_text(&pre_content[m.end()..], &sliding_tags)
                .trim_start()
                .to_string();
            if after_plain.is_empty() {
                next_content = format!("{}\n\n{raw_tag}", next_content.trim_end());
                continue;
            }
            let anchor = tail_chars(&before_plain, 36).trim();
            if anchor.chars().count() >= 8 {
                if let Some(anchor_idx) = next_content.rfind(anchor) {
                    let insert_pos = anchor_idx + anchor.len();
                    let head = next_content[..insert_pos].trim_end();
                    let tail = next_content[insert_pos..].trim_start();
                    next_content = format!("{head}\n\n{raw_tag}\n\n{tail}");
                    continue;
                }
            }
            next_content = format!("{}\n\n{raw_tag}", next_content.trim_end());
        }
        if &next_content != post_content {
            out[pair.post_msg_idx].content = next_content;
        }
    }

    out
}
