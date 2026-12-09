// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! Request message extraction and prompt-injection diffing.

#[allow(unused_imports)]
use super::*;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SimpleMessage {
    pub role: String,
    pub content: String,
}

pub fn extract_message_text(m: &Value) -> String {
    if let Some(s) = m.as_str() {
        return s.to_string();
    }
    let Some(obj) = m.as_object() else {
        return String::new();
    };
    if let Some(content) = obj.get("content") {
        if let Some(s) = content.as_str() {
            return s.to_string();
        }
        if let Some(arr) = content.as_array() {
            let parts: Vec<String> = arr
                .iter()
                .filter_map(|p| {
                    if let Some(s) = p.as_str() {
                        Some(s.to_string())
                    } else if let Some(po) = p.as_object() {
                        po.get("text")
                            .and_then(Value::as_str)
                            .or_else(|| po.get("content").and_then(Value::as_str))
                            .map(str::to_string)
                    } else {
                        None
                    }
                })
                .filter(|s| !s.is_empty())
                .collect();
            return parts.join("\n");
        }
    }
    if let Some(parts) = obj.get("parts").and_then(Value::as_array) {
        let out: Vec<String> = parts
            .iter()
            .filter_map(|p| {
                if let Some(s) = p.as_str() {
                    Some(s.to_string())
                } else {
                    p.get("text").and_then(Value::as_str).map(str::to_string)
                }
            })
            .filter(|s| !s.is_empty())
            .collect();
        return out.join("\n");
    }
    if let Some(t) = obj.get("text").and_then(Value::as_str) {
        return t.to_string();
    }
    match obj.get("content") {
        Some(Value::Null) | None => String::new(),
        Some(Value::String(s)) => s.clone(),
        Some(Value::Bool(b)) => b.to_string(),
        Some(Value::Number(n)) => n.to_string(),
        Some(other) => serde_json::to_string(other).unwrap_or_default(),
    }
}

pub fn extract_messages_from_request_body(body_obj: &Value, kind_raw: &str) -> Vec<SimpleMessage> {
    let Some(obj) = body_obj.as_object() else {
        return Vec::new();
    };
    let kind = if kind_raw.is_empty() {
        "openai".to_string()
    } else {
        kind_raw.to_ascii_lowercase()
    };
    let mut out = Vec::new();

    if kind == "anthropic" {
        if let Some(sys) = obj.get("system") {
            if let Some(s) = sys.as_str() {
                out.push(SimpleMessage {
                    role: "system".to_string(),
                    content: s.to_string(),
                });
            } else if let Some(arr) = sys.as_array() {
                for blk in arr {
                    let txt = if let Some(s) = blk.as_str() {
                        s.to_string()
                    } else if let Some(t) = blk.get("text").and_then(Value::as_str) {
                        t.to_string()
                    } else {
                        extract_message_text(blk)
                    };
                    if !txt.is_empty() {
                        out.push(SimpleMessage {
                            role: "system".to_string(),
                            content: txt,
                        });
                    }
                }
            }
        }
        if let Some(msgs) = obj.get("messages").and_then(Value::as_array) {
            for m in msgs {
                out.push(SimpleMessage {
                    role: m
                        .get("role")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string(),
                    content: extract_message_text(m),
                });
            }
        }
        return out;
    }

    if kind == "gemini" {
        if let Some(sys_inst) = obj
            .get("systemInstruction")
            .or_else(|| obj.get("system_instruction"))
        {
            if let Some(s) = sys_inst.as_str() {
                out.push(SimpleMessage {
                    role: "system".to_string(),
                    content: s.to_string(),
                });
            } else if sys_inst.is_object() {
                let txt = extract_message_text(sys_inst);
                if !txt.is_empty() {
                    out.push(SimpleMessage {
                        role: "system".to_string(),
                        content: txt,
                    });
                }
            }
        }
        if let Some(contents) = obj.get("contents").and_then(Value::as_array) {
            for c in contents {
                out.push(SimpleMessage {
                    role: c
                        .get("role")
                        .and_then(Value::as_str)
                        .unwrap_or("user")
                        .to_string(),
                    content: extract_message_text(c),
                });
            }
        }
        return out;
    }

    let list = obj
        .get("messages")
        .and_then(Value::as_array)
        .or_else(|| obj.get("input").and_then(Value::as_array));
    if let Some(arr) = list {
        for m in arr {
            out.push(SimpleMessage {
                role: m
                    .get("role")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
                content: extract_message_text(m),
            });
        }
    }
    out
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InjectedBlock {
    pub kind: String,
    pub role: String,
    pub index: usize,
    pub added_chars: usize,
    pub removed_chars: usize,
    pub text: String,
    pub truncated: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StrippedBlock {
    pub role: String,
    pub index: usize,
    pub removed_chars: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PromptInjectionDiff {
    pub before_count: usize,
    pub after_count: usize,
    pub injected_blocks: Vec<InjectedBlock>,
    pub injected_count: usize,
    pub total_injected_chars: usize,
    pub stripped_count: usize,
    pub total_removed_chars: usize,
    pub stripped_blocks: Vec<StrippedBlock>,
    pub changed: bool,
}

pub(crate) fn common_edges_chars(a: &str, b: &str) -> (usize, usize) {
    let ac: Vec<char> = a.chars().collect();
    let bc: Vec<char> = b.chars().collect();
    let min_len = ac.len().min(bc.len());
    let mut p = 0usize;
    while p < min_len && ac[p] == bc[p] {
        p += 1;
    }
    let mut s = 0usize;
    while p + s < min_len && ac[ac.len() - 1 - s] == bc[bc.len() - 1 - s] {
        s += 1;
    }
    (p, s)
}

pub(crate) fn slice_chars(text: &str, start: usize, end_from_right: usize) -> String {
    let chars: Vec<char> = text.chars().collect();
    let end = chars.len().saturating_sub(end_from_right);
    if start >= end {
        String::new()
    } else {
        chars[start..end].iter().collect()
    }
}

pub(crate) fn is_line_subsequence_match(p_trim: &str, n_trim: &str) -> bool {
    if n_trim.is_empty() || p_trim == n_trim {
        return true;
    }
    let p_norm: String = p_trim.split_whitespace().collect::<Vec<_>>().join(" ");
    let n_norm: String = n_trim.split_whitespace().collect::<Vec<_>>().join(" ");
    !n_norm.is_empty() && p_norm.contains(&n_norm)
}

pub(crate) fn extract_modified_insertion(prev_text: &str, next_text: &str) -> (String, usize) {
    let prev_lines: Vec<&str> = prev_text
        .split('\n')
        .map(|l| l.trim_end_matches('\r'))
        .collect();
    let next_lines: Vec<&str> = next_text
        .split('\n')
        .map(|l| l.trim_end_matches('\r'))
        .collect();
    let p_non_empty: Vec<&str> = prev_lines
        .iter()
        .map(|l| l.trim())
        .filter(|l| !l.is_empty())
        .collect();
    let n_non_empty: Vec<&str> = next_lines
        .iter()
        .map(|l| l.trim())
        .filter(|l| !l.is_empty())
        .collect();

    if n_non_empty.is_empty() {
        return (
            String::new(),
            prev_text
                .chars()
                .count()
                .saturating_sub(next_text.chars().count()),
        );
    }

    let mut pi_check = 0usize;
    let mut all_matched = true;
    for n_trim in &n_non_empty {
        while pi_check < p_non_empty.len()
            && !is_line_subsequence_match(p_non_empty[pi_check], n_trim)
        {
            pi_check += 1;
        }
        if pi_check >= p_non_empty.len() {
            all_matched = false;
            break;
        }
        pi_check += 1;
    }
    if all_matched {
        return (
            String::new(),
            prev_text
                .chars()
                .count()
                .saturating_sub(next_text.chars().count()),
        );
    }

    let p_len = prev_lines.len();
    let n_len = next_lines.len();
    if p_len * n_len > 160_000 {
        let p_trimmed = prev_text.trim();
        let n_trimmed = next_text.trim();
        let (p, s) = common_edges_chars(p_trimmed, n_trimmed);
        return (
            slice_chars(n_trimmed, p, s),
            slice_chars(p_trimmed, p, s).chars().count(),
        );
    }

    let p_trims: Vec<&str> = prev_lines.iter().map(|l| l.trim()).collect();
    let n_trims: Vec<&str> = next_lines.iter().map(|l| l.trim()).collect();
    let cols = n_len + 1;
    let mut dp = vec![0i32; (p_len + 1) * cols];
    for i in (0..p_len).rev() {
        let row_off = i * cols;
        let next_off = (i + 1) * cols;
        for j in (0..n_len).rev() {
            if p_trims[i] == n_trims[j] {
                dp[row_off + j] = 1 + dp[next_off + j + 1];
            } else {
                let down = dp[next_off + j];
                let right = dp[row_off + j + 1];
                dp[row_off + j] = down.max(right);
            }
        }
    }

    let mut matched_line_pairs = Vec::new();
    let (mut li, mut lj) = (0usize, 0usize);
    while li < p_len && lj < n_len {
        if p_trims[li] == n_trims[lj] {
            matched_line_pairs.push((li as isize, lj as isize));
            li += 1;
            lj += 1;
        } else if dp[(li + 1) * cols + lj] >= dp[li * cols + lj + 1] {
            li += 1;
        } else {
            lj += 1;
        }
    }

    let mut line_anchors = Vec::with_capacity(matched_line_pairs.len() + 2);
    line_anchors.push((-1isize, -1isize));
    line_anchors.extend(matched_line_pairs);
    line_anchors.push((p_len as isize, n_len as isize));

    let mut added_chunks: Vec<String> = Vec::new();
    let mut total_removed = 0usize;
    for w in line_anchors.windows(2) {
        let (pi0, ni0) = w[0];
        let (pi1, ni1) = w[1];
        let p_gap = &prev_lines[(pi0 + 1) as usize..pi1 as usize];
        let n_gap = &next_lines[(ni0 + 1) as usize..ni1 as usize];
        let p_gap_non_empty: Vec<&str> = p_gap
            .iter()
            .copied()
            .filter(|l| !l.trim().is_empty())
            .collect();
        let n_gap_non_empty: Vec<&str> = n_gap
            .iter()
            .copied()
            .filter(|l| !l.trim().is_empty())
            .collect();
        if p_gap_non_empty.len() == 1 && n_gap_non_empty.len() == 1 {
            let p_single = p_gap_non_empty[0];
            let n_single = n_gap_non_empty[0];
            if is_line_subsequence_match(p_single.trim(), n_single.trim()) {
                total_removed += p_single
                    .chars()
                    .count()
                    .saturating_sub(n_single.chars().count());
                continue;
            }
            let (p, s) = common_edges_chars(p_single, n_single);
            let line_ins = slice_chars(n_single, p, s);
            let line_rem = slice_chars(p_single, p, s);
            total_removed += line_rem.chars().count();
            if !line_ins.trim().is_empty() {
                added_chunks.push(line_ins);
            }
            continue;
        }
        for pl in p_gap_non_empty {
            total_removed += pl.chars().count();
        }
        for nl in n_gap_non_empty {
            added_chunks.push(nl.to_string());
        }
    }

    let inserted = added_chunks.join("\n").trim().to_string();
    let removed_chars = if total_removed > 0 {
        total_removed
    } else if inserted.is_empty() {
        prev_text
            .chars()
            .count()
            .saturating_sub(next_text.chars().count())
    } else {
        0
    };
    (inserted, removed_chars)
}

pub fn diff_plugin_prompt_injection(
    before_msgs: &[Value],
    after_msgs: &[Value],
) -> PromptInjectionDiff {
    let normalize = |arr: &[Value]| -> Vec<SimpleMessage> {
        arr.iter()
            .map(|m| SimpleMessage {
                role: m
                    .get("role")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
                content: extract_message_text(m),
            })
            .collect()
    };
    let before = normalize(before_msgs);
    let after = normalize(after_msgs);
    diff_simple_messages(&before, &after)
}

pub fn diff_simple_messages(
    before: &[SimpleMessage],
    after: &[SimpleMessage],
) -> PromptInjectionDiff {
    let n = before.len();
    let m = after.len();
    let b_keys: Vec<String> = before
        .iter()
        .map(|x| format!("{}\0{}", x.role, x.content))
        .collect();
    let a_keys: Vec<String> = after
        .iter()
        .map(|x| format!("{}\0{}", x.role, x.content))
        .collect();

    let mut matched_pairs: Vec<(isize, isize)> = Vec::new();
    if n > 0 && m > 0 {
        if n * m <= 160_000 {
            let cols = m + 1;
            let mut dp = vec![0i32; (n + 1) * cols];
            for i in (0..n).rev() {
                let row_off = i * cols;
                let next_off = (i + 1) * cols;
                for j in (0..m).rev() {
                    if b_keys[i] == a_keys[j] {
                        dp[row_off + j] = 1 + dp[next_off + j + 1];
                    } else {
                        let down = dp[next_off + j];
                        let right = dp[row_off + j + 1];
                        dp[row_off + j] = down.max(right);
                    }
                }
            }
            let (mut i, mut j) = (0usize, 0usize);
            while i < n && j < m {
                if b_keys[i] == a_keys[j] {
                    matched_pairs.push((i as isize, j as isize));
                    i += 1;
                    j += 1;
                } else if dp[(i + 1) * cols + j] >= dp[i * cols + j + 1] {
                    i += 1;
                } else {
                    j += 1;
                }
            }
        } else {
            let mut start_j = 0usize;
            for (i, bk) in b_keys.iter().enumerate() {
                for (j, ak) in a_keys.iter().enumerate().skip(start_j) {
                    if bk == ak {
                        matched_pairs.push((i as isize, j as isize));
                        start_j = j + 1;
                        break;
                    }
                }
            }
        }
    }

    const MAX_BLOCK_CHARS: usize = 48_000;
    const MAX_BLOCKS: usize = 32;
    let mut injected_blocks: Vec<InjectedBlock> = Vec::new();
    let mut stripped_blocks: Vec<StrippedBlock> = Vec::new();
    let mut stripped_count = 0usize;
    let mut total_removed_chars = 0usize;

    let mut anchors = Vec::with_capacity(matched_pairs.len() + 2);
    anchors.push((-1isize, -1isize));
    anchors.extend(matched_pairs);
    anchors.push((n as isize, m as isize));

    let score_message_pair = |b_content: &str, a_content: &str| -> usize {
        let b_trim = b_content.trim();
        let a_trim = a_content.trim();
        if b_trim.is_empty() || a_trim.is_empty() {
            return 0;
        }
        let (p, s) = common_edges_chars(b_trim, a_trim);
        let mut score = p + s;
        let b_lines: HashSet<&str> = b_trim
            .lines()
            .map(str::trim)
            .filter(|l| l.chars().count() >= 6)
            .collect();
        if !b_lines.is_empty() {
            let mut line_overlap = 0usize;
            for line in a_trim.lines() {
                let t = line.trim();
                if t.chars().count() >= 6 && b_lines.contains(t) {
                    line_overlap += t.chars().count();
                }
            }
            if line_overlap > score {
                score = line_overlap;
            }
        }
        score
    };

    for w in anchors.windows(2) {
        if injected_blocks.len() >= MAX_BLOCKS {
            break;
        }
        let (bi0, ai0) = w[0];
        let (bi1, ai1) = w[1];
        let b_gap: Vec<usize> = ((bi0 + 1) as usize..(bi1 as usize)).collect();
        let a_gap: Vec<usize> = ((ai0 + 1) as usize..(ai1 as usize)).collect();
        if a_gap.is_empty() {
            continue;
        }

        let mut pair_for_a: HashMap<usize, usize> = HashMap::new();
        let mut used_a: HashSet<usize> = HashSet::new();
        let mut used_b: HashSet<usize> = HashSet::new();

        for &bi in &b_gap {
            let mut best_ai: Option<usize> = None;
            let mut best_score = 5usize;
            for &ai in &a_gap {
                if used_a.contains(&ai) || before[bi].role != after[ai].role {
                    continue;
                }
                let sc = score_message_pair(&before[bi].content, &after[ai].content);
                if sc > best_score {
                    best_score = sc;
                    best_ai = Some(ai);
                }
            }
            if let Some(ai) = best_ai {
                pair_for_a.insert(ai, bi);
                used_a.insert(ai);
                used_b.insert(bi);
            }
        }

        let rem_b: Vec<usize> = b_gap
            .iter()
            .copied()
            .filter(|bi| !used_b.contains(bi))
            .collect();
        let rem_a: Vec<usize> = a_gap
            .iter()
            .copied()
            .filter(|ai| !used_a.contains(ai))
            .collect();
        for (&bi, &ai) in rem_b.iter().zip(rem_a.iter()) {
            let (p, s) = common_edges_chars(&before[bi].content, &after[ai].content);
            if p + s > 0 || before[bi].role == after[ai].role {
                pair_for_a.insert(ai, bi);
            }
        }

        for &ai in &a_gap {
            if injected_blocks.len() >= MAX_BLOCKS {
                break;
            }
            let after_msg = &after[ai];
            match pair_for_a.get(&ai) {
                None => {
                    let raw_text = &after_msg.content;
                    if raw_text.trim().is_empty() {
                        continue;
                    }
                    let char_len = raw_text.chars().count();
                    let clipped: String = raw_text.chars().take(MAX_BLOCK_CHARS).collect();
                    injected_blocks.push(InjectedBlock {
                        kind: "added".to_string(),
                        role: after_msg.role.clone(),
                        index: ai,
                        added_chars: char_len,
                        removed_chars: 0,
                        text: clipped,
                        truncated: char_len > MAX_BLOCK_CHARS,
                    });
                }
                Some(&matched_bi) => {
                    let prev_text = &before[matched_bi].content;
                    let next_text = &after_msg.content;
                    if prev_text == next_text {
                        continue;
                    }
                    let (inserted, removed_chars) =
                        extract_modified_insertion(prev_text, next_text);
                    if inserted.is_empty() && removed_chars == 0 {
                        continue;
                    }
                    if inserted.trim().is_empty() {
                        let effective_removed = if removed_chars > 0 {
                            removed_chars
                        } else {
                            prev_text
                                .chars()
                                .count()
                                .saturating_sub(next_text.chars().count())
                        };
                        stripped_count += 1;
                        total_removed_chars += effective_removed;
                        if stripped_blocks.len() < MAX_BLOCKS {
                            stripped_blocks.push(StrippedBlock {
                                role: after_msg.role.clone(),
                                index: ai,
                                removed_chars: effective_removed,
                            });
                        }
                        continue;
                    }
                    let ins_len = inserted.chars().count();
                    let clipped: String = inserted.chars().take(MAX_BLOCK_CHARS).collect();
                    injected_blocks.push(InjectedBlock {
                        kind: "modified".to_string(),
                        role: after_msg.role.clone(),
                        index: ai,
                        added_chars: ins_len,
                        removed_chars,
                        text: clipped,
                        truncated: ins_len > MAX_BLOCK_CHARS,
                    });
                }
            }
        }
    }

    let total_injected_chars = injected_blocks.iter().map(|b| b.added_chars).sum();
    let changed = !injected_blocks.is_empty() || stripped_count > 0;
    PromptInjectionDiff {
        before_count: n,
        after_count: m,
        injected_blocks,
        injected_count: 0, // set below
        total_injected_chars,
        stripped_count,
        total_removed_chars,
        stripped_blocks,
        changed,
    }
    .with_counted_blocks()
}

impl PromptInjectionDiff {
    pub(crate) fn with_counted_blocks(mut self) -> Self {
        self.injected_count = self.injected_blocks.len();
        self
    }
}

pub fn resolve_last_user_preview(msgs: &[Value], chat_obj: Option<&Value>) -> String {
    let norm_preview = |raw: &str| -> String {
        raw.split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .chars()
            .take(140)
            .collect()
    };

    static MEMO_NON_CHAT_RX: OnceLock<Regex> = OnceLock::new();
    static SYN_JSON_RX: OnceLock<Regex> = OnceLock::new();
    static SYN_TAG_RX: OnceLock<Regex> = OnceLock::new();
    static SYN_XML_RX: OnceLock<Regex> = OnceLock::new();

    let memo_non_chat_rx = MEMO_NON_CHAT_RX.get_or_init(|| {
        Regex::with_flags(
            r"^(?:lorebook|posteverything|authornote|system|globalnote|memory|plugin)\b",
            "i",
        )
        .unwrap()
    });
    let syn_json_rx =
        SYN_JSON_RX.get_or_init(|| Regex::new(r"^\s*\[[^\]]{3,80}\]\s*(?:\[\s*\{|\{)").unwrap());
    let syn_tag_rx = SYN_TAG_RX.get_or_init(|| {
        Regex::with_flags(r"^\s*\[(?:HAYAKU|ARAYA|SYSTEM|LORE|STATUS|OOC)\b", "i").unwrap()
    });
    let syn_xml_rx = SYN_XML_RX.get_or_init(|| {
        Regex::with_flags(r"^\s*<(?:ARAYA_MEMORY|statusdata|system|lore)\b", "i").unwrap()
    });

    let has_chat_provenance = |m: &Value| -> bool {
        let Some(obj) = m.as_object() else {
            return false;
        };
        if obj.get("isChatMessage").and_then(Value::as_bool) == Some(true) {
            return true;
        }
        if obj
            .get("chatId")
            .and_then(Value::as_str)
            .is_some_and(|s| !s.trim().is_empty())
        {
            return true;
        }
        if let Some(memo) = obj
            .get("memo")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return memo_non_chat_rx.find(memo).is_none();
        }
        false
    };

    let is_synthetic = |text: &str| -> bool {
        syn_json_rx.find(text).is_some()
            || syn_tag_rx.find(text).is_some()
            || syn_xml_rx.find(text).is_some()
    };

    if let Some(chat_msgs) = chat_obj
        .and_then(|c| c.get("message"))
        .and_then(Value::as_array)
    {
        for cm in chat_msgs.iter().rev() {
            let role = cm
                .get("role")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_ascii_lowercase();
            if role != "user" {
                continue;
            }
            let raw = {
                let t = extract_message_text(cm);
                if t.is_empty() {
                    cm.get("data")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string()
                } else {
                    t
                }
            };
            let clean = norm_preview(&raw);
            if !clean.is_empty() {
                return clean;
            }
        }
    }

    for m in msgs.iter().rev() {
        let role = m
            .get("role")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_ascii_lowercase();
        if role != "user" || !has_chat_provenance(m) {
            continue;
        }
        let clean = norm_preview(&extract_message_text(m));
        if !clean.is_empty() {
            return clean;
        }
    }

    for m in msgs.iter().rev() {
        let role = m
            .get("role")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_ascii_lowercase();
        if role != "user" {
            continue;
        }
        let raw = extract_message_text(m);
        if is_synthetic(&raw) {
            continue;
        }
        let clean = norm_preview(&raw);
        if !clean.is_empty() {
            return clean;
        }
    }

    for m in msgs.iter().rev() {
        let role = m
            .get("role")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_ascii_lowercase();
        if role != "user" {
            continue;
        }
        let clean = norm_preview(&extract_message_text(m));
        if !clean.is_empty() {
            return clean;
        }
    }

    String::new()
}

pub fn msg_values_from_simple(list: &[SimpleMessage]) -> Vec<Value> {
    list.iter()
        .map(|m| json!({ "role": m.role, "content": m.content }))
        .collect()
}
