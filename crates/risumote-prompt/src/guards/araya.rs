// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! ARAYA memory packet compatibility.

#[allow(unused_imports)]
use super::*;

use std::sync::OnceLock;

/// `<ARAYA_MEMORY ...>\n...\n</ARAYA_MEMORY>` packet (group 1 = attrs, group 2 = body).
fn araya_block_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"<ARAYA_MEMORY\b([^>]*)>\r?\n([\s\S]*?)\r?\n</ARAYA_MEMORY>").expect("re")
    })
}

/// `role="archive"` attribute on an ARAYA packet.
fn araya_archive_attr_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::with_flags(r#"role\s*=\s*["']archive["']"#, "i").expect("re"))
}

/// Prunes superseded transient `[P]` hooks older than 3 turns inside `<ARAYA_MEMORY>`.
pub fn prune_stale_araya_pending_hooks(messages: &[PromptMessage]) -> Vec<PromptMessage> {
    if messages.is_empty() {
        return Vec::new();
    }

    let mut saw_first_user = false;
    let mut assistant_after_first_user = 0usize;
    for m in messages {
        if m.role == "user" {
            saw_first_user = true;
        } else if m.role == "assistant" && saw_first_user {
            assistant_after_first_user += 1;
        }
    }

    let transient_re = Regex::with_flags(
        r"답을 기다|전송 후.*기다|기다리는 중|신호가 바뀌|건너려 함|따라 나와|동행해야|메뉴를 골라|화면 꺼지기 전|waiting for (?:a )?reply|waiting for the (?:signal|light)|about to cross|follow (?:her|him) down",
        "i",
    )
    .expect("re");
    let long_term_re = Regex::with_flags(
        r"시험|합격|마감|기한|돌려주|비밀|빚|약속|계약|목표|계획|exam|deadline|promise|secret|return|plan",
        "i",
    )
    .expect("re");
    let block_re = araya_block_re();
    let archive_attr_re = araya_archive_attr_re();
    let turn_tag_re = Regex::new(r"(?:\[T(\d+)\b[^\]]*\]|\bNOW:\s*T(\d+)\b)").expect("re");
    let next_sec_re =
        Regex::new(r"\n\[(?:ACTIVE SCENE|ACTIVE CAST|OPEN HOOKS|STORY ARCS|PAST EPISODES)\]")
            .expect("re");
    let p_sec_re = Regex::new(r"(?:^|\n)\[P\]\r?\n([\s\S]*?)(?=\n\[(?:E|W|N|P)\]|$)").expect("re");
    let item_re = Regex::new(r"^\s*-\s*\[T(\d+)\b[^\]]*\]\s*(.+)$").expect("re");
    let any_axis_re = Regex::new(r"\n?\[(?:E|W|N|P)\]\r?\n").expect("re");
    let nl3_re = Regex::new(r"\n{3,}").expect("re");

    let mut out = Vec::with_capacity(messages.len());
    for m in messages {
        if m.role != "system" {
            out.push(m.clone());
            continue;
        }
        let src = &m.content;
        let Some(block_match) = block_re.find(src) else {
            out.push(m.clone());
            continue;
        };
        let attrs = block_match.group(1).map(|r| &src[r]).unwrap_or("");
        if archive_attr_re.find(attrs).is_some() {
            out.push(m.clone());
            continue;
        }
        let Some(inner_range) = block_match.group(2) else {
            out.push(m.clone());
            continue;
        };
        let inner = &src[inner_range];
        let mut max_turn_tag = 0usize;
        for tm in turn_tag_re.find_iter(inner) {
            for grp in [1, 2] {
                if let Some(tr) = tm.group(grp) {
                    if let Ok(n) = inner[tr].parse::<usize>() {
                        max_turn_tag = max_turn_tag.max(n);
                    }
                }
            }
        }
        let latest_turn = assistant_after_first_user.max(max_turn_tag);
        let Some(axis_start) = inner.find("[AXIS SUMMARY]") else {
            out.push(m.clone());
            continue;
        };
        let after_header = axis_start + "[AXIS SUMMARY]".len();
        let axis_end = next_sec_re
            .find(&inner[after_header..])
            .map(|nm| after_header + nm.start())
            .unwrap_or(inner.len());
        let axis_seg = &inner[axis_start..axis_end];
        let Some(p_match) = p_sec_re.find(axis_seg) else {
            out.push(m.clone());
            continue;
        };
        let Some(p_inner_range) = p_match.group(1) else {
            out.push(m.clone());
            continue;
        };
        let mut kept_lines = Vec::new();
        let mut pruned_any = false;
        for line in axis_seg[p_inner_range].split(['\n', '\r']) {
            if let Some(im) = item_re.find(line) {
                if let (Some(tr), Some(br)) = (im.group(1), im.group(2)) {
                    let turn_num = line[tr].parse::<usize>().unwrap_or(0);
                    let body = &line[br];
                    if latest_turn.saturating_sub(turn_num) >= 3
                        && transient_re.find(body).is_some()
                        && long_term_re.find(body).is_none()
                    {
                        pruned_any = true;
                        continue;
                    }
                }
            }
            if !line.trim().is_empty() {
                kept_lines.push(line);
            }
        }
        if !pruned_any {
            out.push(m.clone());
            continue;
        }
        let p_block_full = &axis_seg[p_match.start()..p_match.end()];
        let p_replacement = if kept_lines.is_empty() {
            String::new()
        } else {
            let lead = if p_block_full.starts_with('\n') {
                "\n"
            } else {
                ""
            };
            format!("{lead}[P]\n{}", kept_lines.join("\n"))
        };
        let mut next_axis = format!(
            "{}{}{}",
            &axis_seg[..p_match.start()],
            p_replacement,
            &axis_seg[p_match.end()..]
        );
        if any_axis_re.find(&next_axis).is_none() {
            next_axis.clear();
        }
        let next_inner_raw = format!(
            "{}{}{}",
            &inner[..axis_start],
            next_axis,
            &inner[axis_end..]
        );
        let next_inner = regex_replace_all(&nl3_re, &next_inner_raw, "\n\n")
            .trim()
            .to_string();
        let next_block = format!("<ARAYA_MEMORY{attrs}>\n{next_inner}\n</ARAYA_MEMORY>");
        let mut copy = m.clone();
        copy.content = format!(
            "{}{}{}",
            &src[..block_match.start()],
            next_block,
            &src[block_match.end()..]
        );
        out.push(copy);
    }
    out
}

/// Repairs a false ARAYA-native `[CHARACTER ISOLATION]` off-scene lock inside a live
/// `<ARAYA_MEMORY>` body. ARAYA ≤ v0.4.0 compares the full card title (e.g. `세령, 휴학 중`) with
/// the scene CAST, so while `{{char}}` is on scene under its base name (`CAST: 세령, 푸딩`) it
/// declares the main character absent and orders the model to strip `{{char}}`'s own voice from
/// `세령`. When the "absent" main character's base name (subtitle / parenthetical stripped) or a
/// declared card alias matches an `[ACTIVE SCENE]` CAST name, the false lock is dropped; genuinely
/// unlisted on-scene NPCs keep a multi-cast separation line and a persona role alias keeps its
/// alias-continuity line. Returns `None` (leave untouched) for genuine off-scene isolations.
pub(crate) fn repair_false_araya_native_isolation(
    inner: &str,
    char_aliases: &[String],
    char_lore_body: &str,
) -> Option<String> {
    const HDR: &str = "[CHARACTER ISOLATION]";
    let mut sec_start = None;
    let mut from = 0;
    while let Some(rel) = inner[from..].find(HDR) {
        let pos = from + rel;
        if pos == 0 || inner[..pos].ends_with('\n') {
            sec_start = Some(pos);
            break;
        }
        from = pos + HDR.len();
    }
    let sec_start = sec_start?;
    // The section is the header line plus its directly following `- ` bullet lines.
    let hdr_end = sec_start + HDR.len();
    let mut sec_end = inner[hdr_end..]
        .find('\n')
        .map_or(inner.len(), |i| hdr_end + i);
    while sec_end < inner.len() {
        let line_start = sec_end + 1;
        let line_end = inner[line_start..]
            .find('\n')
            .map_or(inner.len(), |i| line_start + i);
        if !inner[line_start..line_end].trim_start().starts_with('-') {
            break;
        }
        sec_end = line_end;
    }
    let section = &inner[sec_start..sec_end];

    let ko_re = Regex::new(
        r"메인 캐릭터\((.+?)\)는 현재 현장에 부재함\. 현장 인물\((.+?)\)은 .+?와 완전히 별개인 독립 인격체임\.(?: 현장의 '([^'\n]+)'은\(는\) (.+?) 동일 인물임\.)?",
    )
    .expect("re");
    let en_re = Regex::new(
        r"Off-scene lock: (.+?) is NOT in the active scene\. (.+?) is an independent character(?:; '([^'\n]+)' is (.+?))?\.(?=[ \t]*(?:\r?\n|$))",
    )
    .expect("re");
    let (ko, caps) = match ko_re.find(section) {
        Some(c) => (true, c),
        None => (false, en_re.find(section)?),
    };
    let grp = |i: usize| caps.group(i).map(|r| section[r].trim().to_string());
    let absent = grp(1)?;
    let on_scene = grp(2).unwrap_or_default();
    let role_map = grp(3).zip(grp(4));

    fn push_name(target: &mut Vec<String>, s: &str) {
        let t = s.trim();
        if t.chars().count() >= 2 && !target.iter().any(|x| x.eq_ignore_ascii_case(t)) {
            target.push(t.to_string());
        }
    }
    let paren_re = Regex::new(r"\s*\(([^()\n]*)\)\s*").expect("re");
    let strip_parens = |s: &str| regex_replace_all(&paren_re, s, "").trim().to_string();

    // Base names of the "absent" main character: full title, parenthetical-stripped, bilingual
    // parenthetical, and the head before a `, subtitle` / `— subtitle` style separator.
    let mut primary_names: Vec<String> = Vec::new();
    push_name(&mut primary_names, &absent);
    let bare = strip_parens(&absent);
    push_name(&mut primary_names, &bare);
    for pm in paren_re.find_iter(&absent) {
        if let Some(r) = pm.group(1) {
            push_name(&mut primary_names, &absent[r]);
        }
    }
    for sep in [",", "—", "–", "/", "|", " - "] {
        if let Some((head, _)) = bare.split_once(sep) {
            push_name(&mut primary_names, head);
        }
    }
    // Same card as RisuMote's resolved `{{char}}` → also accept its declared aliases.
    if primary_names
        .iter()
        .any(|n| char_aliases.iter().any(|a| a.eq_ignore_ascii_case(n)))
    {
        for a in char_aliases {
            push_name(&mut primary_names, a);
        }
    }
    let is_primary = |name: &str| {
        let clean = strip_parens(name);
        let raw = name.trim();
        primary_names
            .iter()
            .any(|a| a.eq_ignore_ascii_case(&clean) || a.eq_ignore_ascii_case(raw))
    };

    let cast_re = Regex::with_flags(r"^\[ACTIVE SCENE\]\r?\n[^\n]*\|\s*CAST:\s*([^|\r\n]+)", "m")
        .expect("re");
    let cast_raw = cast_re
        .find(inner)
        .and_then(|c| c.group(1))
        .map(|r| strip_parens(&inner[r]))?;
    // Genuine isolation (main character really absent from CAST) → leave ARAYA's note untouched.
    let main_on_scene = cast_raw
        .split([',', '·'])
        .map(str::trim)
        .find(|t| !t.is_empty() && is_primary(t))?
        .to_string();

    // Keep separation only for on-scene NPCs that are neither {{char}} nor named in the card lore
    // (ARAYA's own multi-cast semantics) and are not the persona behind a role label.
    let on_scene = if absent.contains(", ") {
        on_scene.replace(absent.as_str(), "")
    } else {
        on_scene
    };
    let mut genuine: Vec<String> = Vec::new();
    for raw in on_scene.split(", ") {
        let clean = strip_parens(raw);
        if clean.is_empty()
            || is_primary(raw)
            || (!char_lore_body.is_empty() && char_lore_body.contains(clean.as_str()))
            || role_map.as_ref().is_some_and(|(_, who)| *who == clean)
            || genuine.iter().any(|g| g.eq_ignore_ascii_case(&clean))
        {
            continue;
        }
        genuine.push(clean);
    }

    let mut lines: Vec<String> = Vec::new();
    if !genuine.is_empty() {
        let g = genuine.join(", ");
        lines.push(if ko {
            format!(
                "- 다중 인물 분리: 현장의 {g}은(는) {main_on_scene} 카드 설정 밖의 독립 인물임. {main_on_scene}의 말투·욕설·신체 반응·기억·전용 에셋을 {g}에게 섞지 말고 각자의 호칭과 어조(존댓말/반말)를 엄격히 분리할 것."
            )
        } else {
            format!(
                "- Multi-cast lock: {g} is distinct from {main_on_scene}. Keep each character's speech register, habits, memories, and assets strictly separate."
            )
        });
    }
    if let Some((label, who)) = &role_map {
        lines.push(if ko {
            format!("- 호칭 연속성: 현장의 '{label}'은(는) {who} 동일 인물임.")
        } else {
            format!("- Alias continuity: '{label}' is {who}.")
        });
    }
    let replacement = if lines.is_empty() {
        String::new()
    } else {
        format!("{HDR}\n{}", lines.join("\n"))
    };
    let joined = format!(
        "{}{}{}",
        &inner[..sec_start],
        replacement,
        &inner[sec_end..]
    );
    let nl3_re = Regex::new(r"\n{3,}").expect("re");
    Some(
        regex_replace_all(&nl3_re, &joined, "\n\n")
            .trim()
            .to_string(),
    )
}

/// Isolates newly introduced / non-card scene entities inside live `<ARAYA_MEMORY>` blocks so
/// an absent `{{char}}`'s recalled episodes, speech register, tells, and assets do not contaminate
/// a new or secondary NPC, while reconciling role-label aliases (`남자 손님(그)` = `{{user}}`).
/// A false ARAYA-native `[CHARACTER ISOLATION]` lock against an on-scene `{{char}}` whose card
/// title carries a subtitle is repaired first (see `repair_false_araya_native_isolation`).
pub fn isolate_araya_scene_entities(messages: &[PromptMessage]) -> Vec<PromptMessage> {
    if messages.is_empty() {
        return Vec::new();
    }
    let has_araya_live = messages
        .iter()
        .any(|m| m.role == "system" && m.content.contains("<ARAYA_MEMORY"));
    if !has_araya_live {
        return messages.to_vec();
    }

    let char_header_re = Regex::with_flags(
        r"\[(?:CHARACTER LORE\s*[—\-:]\s*|Character:\s*)([^\]\n]+)\]",
        "i",
    )
    .expect("re");
    let char_desc_h2_re = Regex::with_flags(
        r"\[Character Description\]\s*(?:#+\s*)?([^\r\n]+?)(?:\s+profile)?\s*(?:\r?\n|$)",
        "i",
    )
    .expect("re");
    let name_field_re = Regex::with_flags(
        r"(?:^|\n)\s*(?:[-*•]\s*)?(?:이름\s*(?:Name)?|성명|Name|名前)\s*:\s*([^\r\n]+)",
        "i",
    )
    .expect("re");
    let persona_header_re = Regex::with_flags(
        r"\[(?:USER PERSONA\s*[—\-:]\s*|User Persona:\s*|User:\s*)([^\]\n]+)\]",
        "i",
    )
    .expect("re");

    let mut primary_char_name = String::new();
    let mut char_lore_body = String::new();
    let mut persona_name = String::new();
    let mut output_lang = "ko";
    let mut latest_user_text = String::new();
    let mut hud_on_scene = String::new();

    for m in messages {
        if m.role == "system" {
            if m.content.contains("strictly in natural, idiomatic English") {
                output_lang = "en";
            } else if m
                .content
                .contains("strictly in natural, idiomatic Japanese")
            {
                output_lang = "ja";
            }
            if primary_char_name.is_empty() {
                if let Some(cm) = char_header_re.find(&m.content) {
                    if let Some(r) = cm.group(1) {
                        let cand = m.content[r].trim();
                        if !cand.is_empty()
                            && !cand.eq_ignore_ascii_case("character")
                            && !cand.contains("{{")
                        {
                            primary_char_name = cand.to_string();
                            char_lore_body = m.content.clone();
                        }
                    }
                } else if let Some(cm) = char_desc_h2_re.find(&m.content) {
                    if let Some(r) = cm.group(1) {
                        let cand = m.content[r].trim();
                        if !cand.is_empty() && !cand.contains("{{") {
                            primary_char_name = cand.to_string();
                            char_lore_body = m.content.clone();
                        }
                    }
                }
            }
            if persona_name.is_empty() {
                if let Some(pm) = persona_header_re.find(&m.content) {
                    if let Some(r) = pm.group(1) {
                        let cand = m.content[r].trim();
                        if !cand.is_empty()
                            && !cand.eq_ignore_ascii_case("user")
                            && !cand.contains("{{")
                        {
                            persona_name = cand.to_string();
                        }
                    }
                }
            }
        } else if m.role == "user" {
            latest_user_text = m.content.clone();
        }
    }

    let status_block_re =
        Regex::with_flags(r"<statusdata\b[^>]*>([\s\S]*?)(?:</statusdata>|$)", "i").expect("re");
    let hud_on_re =
        Regex::with_flags(r"^\s*[•·\-*]\s*(?:현장|On-Scene|現場)\s*:\s*(.+)$", "m").expect("re");
    for m in messages.iter().rev() {
        if m.role != "assistant" {
            continue;
        }
        if let Some(sm) = status_block_re.find(&m.content) {
            if let Some(sr) = sm.group(1) {
                let hud_txt = &m.content[sr];
                if let Some(om) = hud_on_re.find(hud_txt) {
                    if let Some(orng) = om.group(1) {
                        hud_on_scene = hud_txt[orng].trim().to_string();
                    }
                }
                break;
            }
        }
    }

    let mut char_aliases: Vec<String> = Vec::new();
    fn push_alias(target: &mut Vec<String>, s: &str) {
        let t = s.trim();
        if t.chars().count() >= 2
            && !t.eq_ignore_ascii_case("character")
            && !target.iter().any(|x| x.eq_ignore_ascii_case(t))
        {
            target.push(t.to_string());
        }
    }
    if !primary_char_name.is_empty() {
        push_alias(&mut char_aliases, &primary_char_name);
        for sep in [',', '—', '–', '/', '|', '('] {
            if let Some((head, _)) = primary_char_name.split_once(sep) {
                push_alias(&mut char_aliases, head);
            }
        }
        if let Some((head, _)) = primary_char_name.split_once(" - ") {
            push_alias(&mut char_aliases, head);
        }
    }
    if !char_lore_body.is_empty() {
        if let Some(nm) = name_field_re.find(&char_lore_body) {
            if let Some(nr) = nm.group(1) {
                let raw_line = char_lore_body[nr].trim();
                let paren_re = Regex::new(r"\(([^()\n]{2,32})\)").expect("re");
                for pm in paren_re.find_iter(raw_line) {
                    if let Some(pr) = pm.group(1) {
                        push_alias(&mut char_aliases, &raw_line[pr]);
                    }
                }
                let outside = regex_replace_all(&paren_re, raw_line, "")
                    .trim()
                    .to_string();
                if !outside.is_empty() {
                    push_alias(&mut char_aliases, &outside);
                    let parts: Vec<&str> = outside.split_whitespace().collect();
                    if parts.len() == 2 {
                        for pt in parts {
                            if pt.chars().count() >= 3 && char_lore_body.contains(pt) {
                                push_alias(&mut char_aliases, pt);
                            }
                        }
                    }
                }
            }
        }
    }
    // Derive 2-syllable Korean given-name alias (e.g. "한봄이" -> "봄이") when attested in non-lore context.
    let non_lore_corpus: String = messages
        .iter()
        .filter(|m| m.content != char_lore_body)
        .map(|m| m.content.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    let base_aliases = char_aliases.clone();
    for al in &base_aliases {
        let chs: Vec<char> = al.chars().collect();
        if chs.len() == 3 && chs.iter().all(|c| ('\u{AC00}'..='\u{D7A3}').contains(c)) {
            let given: String = chs[1..].iter().collect();
            let scrubbed = non_lore_corpus.replace(al.as_str(), " ");
            if scrubbed.contains(&given) {
                push_alias(&mut char_aliases, &given);
            }
        }
    }

    let block_re = araya_block_re();
    let archive_attr_re = araya_archive_attr_re();
    let active_scene_cast_re = Regex::with_flags(
        r"^\[ACTIVE SCENE\]\r?\n[^\n]*\|\s*CAST:\s*([^|\r\n]+)(?:\s*\|\s*[^\r\n]*)?$",
        "m",
    )
    .expect("re");
    let paren_strip_re = Regex::new(r"\s*\([^()\n]*\)\s*").expect("re");
    let crowd_re = Regex::with_flags(
        r"^(?:none|없음|—|-|사람들|행인들|손님들|남자들|여자들|학생들|시민들|점원들|직장인들|crowd|people|passersby|customers|students)$",
        "i",
    )
    .expect("re");
    let role_placeholder_re = Regex::with_flags(
        r"^(?:남자\s*손님|남자손님|여자\s*손님|여자손님|손님|남성\s*손님|여성\s*손님|남자|여자|청년|학생|고객|그|그녀|(?:male|female)\s+(?:customer|guest|client)|customer|guest|client|man|woman|男性客|女性客|お客さん|客)$",
        "i",
    )
    .expect("re");
    let pronoun_tag_re =
        Regex::with_flags(r"\((?:그|그녀|남|여|he|she|him|her|彼|彼女)\)", "i").expect("re");
    let completed_marker_re = Regex::new(r"(?:완료됨|→\s*T\d+\s*완료|\bcompleted\b)").expect("re");
    let turn_header_re = Regex::new(r"\[T(\d+)\b[^\]]*\]").expect("re");
    let standing_rel_re = Regex::with_flags(
        r"관계|Relationship|약속|재회|기한|시까지|시\s*이후|만나기로|기다리|promise|appointment|meet|deadline|約束|再会",
        "i",
    )
    .expect("re");
    let sec_header_re = Regex::with_flags(
        r"^\[(?:AXIS SUMMARY|PAST EPISODES|OPEN HOOKS|ACTIVE CAST|ACTIVE SCENE|STORY ARCS|MEMORY RULES)\b[^\]]*\]\s*$",
        "m",
    )
    .expect("re");
    let nl3_re = Regex::new(r"\n{3,}").expect("re");

    // Drop/rewrite a false native off-scene lock first, so the pass below sees the repaired block.
    let repaired: Vec<PromptMessage> = messages
        .iter()
        .map(|m| {
            if m.role != "system" || !m.content.contains("[CHARACTER ISOLATION]") {
                return m.clone();
            }
            let src = &m.content;
            let Some(bm) = block_re.find(src) else {
                return m.clone();
            };
            let attrs = bm.group(1).map(|r| &src[r]).unwrap_or("");
            if archive_attr_re.find(attrs).is_some() {
                return m.clone();
            }
            let Some(ir) = bm.group(2) else {
                return m.clone();
            };
            match repair_false_araya_native_isolation(&src[ir], &char_aliases, &char_lore_body) {
                Some(next_inner) => {
                    let mut copy = m.clone();
                    copy.content = format!(
                        "{}<ARAYA_MEMORY{attrs}>\n{next_inner}\n</ARAYA_MEMORY>{}",
                        &src[..bm.start()],
                        &src[bm.end()..]
                    );
                    copy
                }
                None => m.clone(),
            }
        })
        .collect();

    let mut out = Vec::with_capacity(repaired.len());
    for m in &repaired {
        if m.role != "system" || !m.content.contains("<ARAYA_MEMORY") {
            out.push(m.clone());
            continue;
        }
        let src = &m.content;
        let Some(bm) = block_re.find(src) else {
            out.push(m.clone());
            continue;
        };
        let attrs = bm.group(1).map(|r| &src[r]).unwrap_or("");
        if archive_attr_re.find(attrs).is_some() {
            out.push(m.clone());
            continue;
        }
        let Some(inner_range) = bm.group(2) else {
            out.push(m.clone());
            continue;
        };
        let inner = &src[inner_range];
        if inner.contains("[SCENE CAST & ENTITY ISOLATION]")
            || inner.contains("[CHARACTER ISOLATION]")
        {
            out.push(m.clone());
            continue;
        }
        let Some(cm) = active_scene_cast_re.find(inner) else {
            out.push(m.clone());
            continue;
        };
        let Some(cast_range) = cm.group(1) else {
            out.push(m.clone());
            continue;
        };
        let cast_raw = inner[cast_range].trim();

        let active_cast_has_persona = !persona_name.is_empty()
            && inner.contains(&format!("- {persona_name}:"))
            || (!persona_name.is_empty() && hud_on_scene.contains(persona_name.as_str()));

        let raw_tokens: Vec<&str> = cast_raw
            .split([',', '·'])
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .collect();
        let mut cast_has_primary = false;
        let mut cast_has_persona_by_name = false;
        for &rt in &raw_tokens {
            let clean = regex_replace_all(&paren_strip_re, rt, "")
                .trim()
                .to_string();
            if !persona_name.is_empty() && clean.eq_ignore_ascii_case(&persona_name) {
                cast_has_persona_by_name = true;
            }
        }

        let mut persona_role_alias: Option<String> = None;
        let mut other_on_scene_npcs: Vec<String> = Vec::new();

        for &rt in &raw_tokens {
            let clean = regex_replace_all(&paren_strip_re, rt, "")
                .trim()
                .to_string();
            if clean.is_empty() || crowd_re.find(&clean).is_some() {
                continue;
            }
            if char_aliases
                .iter()
                .any(|a| clean.eq_ignore_ascii_case(a) || clean == *a)
            {
                cast_has_primary = true;
                continue;
            }
            if !persona_name.is_empty() && clean.eq_ignore_ascii_case(&persona_name) {
                continue;
            }
            if !cast_has_persona_by_name
                && persona_role_alias.is_none()
                && !persona_name.is_empty()
                && role_placeholder_re.find(&clean).is_some()
                && (pronoun_tag_re.find(rt).is_some() || active_cast_has_persona)
            {
                persona_role_alias = Some(rt.to_string());
                continue;
            }
            if !other_on_scene_npcs
                .iter()
                .any(|x| x.eq_ignore_ascii_case(&clean))
            {
                other_on_scene_npcs.push(clean);
            }
        }

        let unlisted_in_card_npcs: Vec<String> = other_on_scene_npcs
            .iter()
            .filter(|npc| char_lore_body.is_empty() || !char_lore_body.contains(npc.as_str()))
            .cloned()
            .collect();

        let user_mentions_primary = char_aliases
            .iter()
            .any(|a| latest_user_text.contains(a.as_str()));
        let primary_char_off_scene = !primary_char_name.is_empty()
            && !char_aliases.is_empty()
            && !cast_has_primary
            && !user_mentions_primary
            && !unlisted_in_card_npcs.is_empty();

        if unlisted_in_card_npcs.is_empty() && persona_role_alias.is_none() {
            out.push(m.clone());
            continue;
        }

        // Collect turn numbers marked as completed inside this memory block (e.g. `완료됨`, `→ T61 완료`).
        let mut completed_turns = BTreeSet::new();
        for line in inner.lines() {
            if completed_marker_re.find(line).is_some() {
                for tm in turn_header_re.find_iter(line) {
                    if let Some(tr) = tm.group(1) {
                        if let Ok(n) = line[tr].parse::<usize>() {
                            completed_turns.insert(n);
                        }
                    }
                }
            }
        }

        // Split `inner` into top-level `[SECTION]` blocks for clean surgical editing.
        struct SecSlice {
            header: String,
            body: String,
        }
        let mut sections: Vec<SecSlice> = Vec::new();
        let mut header_spans: Vec<(usize, usize, String)> = Vec::new();
        for hm in sec_header_re.find_iter(inner) {
            header_spans.push((
                hm.start(),
                hm.end(),
                inner[hm.start()..hm.end()].trim().to_string(),
            ));
        }

        let mut rebuilt = if header_spans.is_empty() {
            inner.to_string()
        } else {
            let preamble = inner[..header_spans[0].0].trim().to_string();
            for i in 0..header_spans.len() {
                let (_, h_end, ref h_txt) = header_spans[i];
                let b_end = if i + 1 < header_spans.len() {
                    header_spans[i + 1].0
                } else {
                    inner.len()
                };
                sections.push(SecSlice {
                    header: h_txt.clone(),
                    body: inner[h_end..b_end].trim().to_string(),
                });
            }

            let mut rendered_secs: Vec<String> = Vec::new();
            if !preamble.is_empty() {
                rendered_secs.push(preamble);
            }

            let episode_split_re = Regex::with_flags(r"^\[T\d+\b[^\]]*\]", "m").expect("re");
            let axis_sub_re = Regex::new(r"^\[([EWNP])\]$").expect("re");
            let axis_item_re = Regex::new(r"^\s*-\s*\[T(\d+)\b[^\]]*\]\s*(.+)$").expect("re");

            for sec in sections {
                if primary_char_off_scene && sec.header == "[PAST EPISODES]" {
                    let starts: Vec<usize> = episode_split_re
                        .find_iter(&sec.body)
                        .map(|m| m.start())
                        .collect();
                    if starts.is_empty() {
                        if other_on_scene_npcs
                            .iter()
                            .any(|npc| sec.body.contains(npc.as_str()))
                        {
                            rendered_secs.push(format!("{}\n{}", sec.header, sec.body));
                        }
                    } else {
                        let mut kept_eps = Vec::new();
                        for j in 0..starts.len() {
                            let s_idx = starts[j];
                            let e_idx = if j + 1 < starts.len() {
                                starts[j + 1]
                            } else {
                                sec.body.len()
                            };
                            let chunk = sec.body[s_idx..e_idx].trim();
                            let mentions_active_npc = other_on_scene_npcs
                                .iter()
                                .any(|npc| chunk.contains(npc.as_str()));
                            let mentions_absent_primary =
                                char_aliases.iter().any(|a| chunk.contains(a.as_str()));
                            let is_done = completed_marker_re.find(chunk).is_some();
                            if mentions_active_npc || (!mentions_absent_primary && !is_done) {
                                kept_eps.push(chunk.to_string());
                            }
                        }
                        if !kept_eps.is_empty() {
                            rendered_secs.push(format!(
                                "{}\n{}",
                                sec.header,
                                kept_eps.join("\n\n")
                            ));
                        }
                    }
                    continue;
                }

                if primary_char_off_scene && sec.header == "[AXIS SUMMARY]" {
                    let mut cur_sub = String::new();
                    let mut sub_order: Vec<String> = Vec::new();
                    let mut sub_items: BTreeMap<String, Vec<String>> = BTreeMap::new();
                    for raw_line in sec.body.lines() {
                        let tr = raw_line.trim();
                        if tr.is_empty() {
                            continue;
                        }
                        if let Some(sm) = axis_sub_re.find(tr) {
                            if let Some(sr) = sm.group(1) {
                                cur_sub = tr[sr].to_string();
                                if !sub_order.contains(&cur_sub) {
                                    sub_order.push(cur_sub.clone());
                                }
                                continue;
                            }
                        }
                        if cur_sub.is_empty() {
                            continue;
                        }
                        let mut keep_line = true;
                        if let Some(im) = axis_item_re.find(tr) {
                            let t_num = im
                                .group(1)
                                .and_then(|r| tr[r].parse::<usize>().ok())
                                .unwrap_or(0);
                            let mentions_active_npc = other_on_scene_npcs
                                .iter()
                                .any(|npc| tr.contains(npc.as_str()));
                            let is_persona_standing = !persona_name.is_empty()
                                && tr.contains(persona_name.as_str())
                                && standing_rel_re.find(tr).is_some();
                            let mentions_absent_primary =
                                char_aliases.iter().any(|a| tr.contains(a.as_str()));
                            let is_completed_turn = completed_turns.contains(&t_num)
                                || completed_marker_re.find(tr).is_some();

                            if mentions_active_npc || is_persona_standing {
                                keep_line = true;
                            } else if is_completed_turn
                                || ((cur_sub == "E" || cur_sub == "N") && mentions_absent_primary)
                            {
                                keep_line = false;
                            }
                        }
                        if keep_line {
                            sub_items
                                .entry(cur_sub.clone())
                                .or_default()
                                .push(raw_line.to_string());
                        }
                    }
                    let mut axis_parts = Vec::new();
                    for sub in sub_order {
                        if let Some(lines) = sub_items.get(&sub).filter(|v| !v.is_empty()) {
                            axis_parts.push(format!("[{sub}]\n{}", lines.join("\n")));
                        }
                    }
                    if !axis_parts.is_empty() {
                        rendered_secs.push(format!("[AXIS SUMMARY]\n{}", axis_parts.join("\n")));
                    }
                    continue;
                }

                if primary_char_off_scene && sec.header == "[OPEN HOOKS]" && !sec.body.is_empty() {
                    let hook_lines: Vec<&str> = sec
                        .body
                        .lines()
                        .map(str::trim)
                        .filter(|l| !l.is_empty())
                        .collect();
                    let all_for_absent_primary = !hook_lines.is_empty()
                        && hook_lines.iter().all(|l| {
                            char_aliases.iter().any(|a| l.contains(a.as_str()))
                                && !other_on_scene_npcs
                                    .iter()
                                    .any(|npc| l.contains(npc.as_str()))
                        });
                    if all_for_absent_primary {
                        let npcs_label = unlisted_in_card_npcs.join(", ");
                        let scoped_hdr = match output_lang {
                            "en" => format!(
                                "[OPEN HOOKS — Off-scene ({primary_char_name}) hooks · unrelated to on-scene {npcs_label}]"
                            ),
                            "ja" => format!(
                                "[OPEN HOOKS — 場面外({primary_char_name})の長期フック · 現場の{npcs_label}とは無関係]"
                            ),
                            _ => format!(
                                "[OPEN HOOKS — 오프씬 인물({primary_char_name}) 관련 장기 훅 · 현재 현장({npcs_label})과 무관]"
                            ),
                        };
                        rendered_secs.push(format!("{scoped_hdr}\n{}", sec.body));
                        continue;
                    }
                }

                if sec.body.is_empty() {
                    rendered_secs.push(sec.header);
                } else {
                    rendered_secs.push(format!("{}\n{}", sec.header, sec.body));
                }
            }
            rendered_secs.join("\n\n")
        };

        let npcs_joined = unlisted_in_card_npcs.join(", ");
        let isolation_note = if primary_char_off_scene {
            match output_lang {
                "en" => {
                    let alias_clause = match persona_role_alias.as_deref() {
                        Some(al) => format!(
                            "{persona_name} (recorded as `{al}` in ARAYA because {npcs_joined} does not know {persona_name}'s name yet)"
                        ),
                        None if !persona_name.is_empty() => persona_name.clone(),
                        None => "Protagonist".to_string(),
                    };
                    format!(
                        "[SCENE CAST & ENTITY ISOLATION]\n- On-Scene Now: {alias_clause}, {npcs_joined} | Off-Scene (Absent): {primary_char_name}\n- Anti-Bleed Quarantine: {npcs_joined} is an independent character, NOT {primary_char_name}. NEVER project [CHARACTER LORE — {primary_char_name}]'s speech register, profanity, signature tells, sexual profile, character-specific image tags, or recalled memories onto {npcs_joined}. Maintain {npcs_joined}'s own social distance, knowledge boundary (unaware of {persona_name}'s name unless introduced and unaware of {primary_char_name}'s private life), and established speech register, and keep any {primary_char_name}-dedicated status block strictly anchored to off-scene {primary_char_name}."
                    )
                }
                "ja" => {
                    let alias_clause = match persona_role_alias.as_deref() {
                        Some(al) => format!(
                            "{persona_name}(ARAYA表記 `{al}` — {npcs_joined}はまだ本名を知らず役割呼称で認識している同一人物)"
                        ),
                        None if !persona_name.is_empty() => persona_name.clone(),
                        None => "主人公".to_string(),
                    };
                    format!(
                        "[SCENE CAST & ENTITY ISOLATION]\n- 現場の人物: {alias_clause}, {npcs_joined} | 不在(オフシーン): {primary_char_name}\n- 人物混同禁止: {npcs_joined}は{primary_char_name}とは全く別の独立した人物である。[CHARACTER LORE — {primary_char_name}]の口調(タメ口・罵倒語)・癖・性的傾向・専用画像タグおよび過去の記憶を{npcs_joined}へ絶対に投影しないこと。{npcs_joined}固有の距離感・立場・知識境界・現在の敬語/口調を維持し、{primary_char_name}専用ステータス欄がある場合は現場の{npcs_joined}と混ぜずオフシーンの{primary_char_name}基準のみで記述すること。"
                    )
                }
                _ => {
                    let alias_clause = match persona_role_alias.as_deref() {
                        Some(al) => format!(
                            "{persona_name}(ARAYA 표기 `{al}` — {npcs_joined} 측이 아직 본명을 몰라 역할 호칭으로 부르는 동일 인물)"
                        ),
                        None if !persona_name.is_empty() => persona_name.clone(),
                        None => "주인공".to_string(),
                    };
                    format!(
                        "[SCENE CAST & ENTITY ISOLATION]\n- 현장 인물: {alias_clause}, {npcs_joined} | 부재(오프씬): {primary_char_name}\n- 인물 혼입 금지: {npcs_joined}은(는) {primary_char_name}와(과) 전혀 다른 독립 인물임. [CHARACTER LORE — {primary_char_name}]의 말투(반말·욕설)·신체 버릇·성적 성향·전용 에셋 태그 및 {primary_char_name}의 과거 기억을 {npcs_joined}에게 절대 투사하지 말 것. {npcs_joined} 고유의 사회적 거리감·직업/상황 입장·지식 경계(소개받기 전까지 {persona_name}의 본명과 {primary_char_name}의 사생활을 모름)와 설정된 말투(존댓말 기조 — 명시적 계기 없는 급작스러운 반말·욕설 전환 금지)를 일관되게 유지하고, {primary_char_name} 전용 카드 상태창은 현장의 {npcs_joined} 상황과 섞지 말고 오프씬 {primary_char_name} 기준으로만 기록할 것."
                    )
                }
            }
        } else if !unlisted_in_card_npcs.is_empty() && !primary_char_name.is_empty() {
            match output_lang {
                "en" => format!(
                    "[SCENE CAST & ENTITY ISOLATION]\n- Multi-Character Separation: {npcs_joined} is an independent character distinct from {primary_char_name}. Keep [CHARACTER LORE — {primary_char_name}]'s speech habits, profanity, tells, and recalled memories strictly on {primary_char_name}, and preserve {npcs_joined}'s own register, social distance, and knowledge boundaries."
                ),
                "ja" => format!(
                    "[SCENE CAST & ENTITY ISOLATION]\n- 複数人物の分離: {npcs_joined}は{primary_char_name}とは別の独立した人物である。[CHARACTER LORE — {primary_char_name}]の口調・罵倒語・癖・記憶を{npcs_joined}に混ぜず、それぞれの呼称・敬語/タメ口・距離感・知識境界を厳格に分離すること。"
                ),
                _ => format!(
                    "[SCENE CAST & ENTITY ISOLATION]\n- 다중 인물 분리: {npcs_joined}은(는) {primary_char_name}와(과) 별개인 독립 인물임. [CHARACTER LORE — {primary_char_name}]의 말투·욕설·버릇·기억을 {npcs_joined}에게 섞지 말고, 각 인물의 호칭·말투(존댓말/반말)·관계 거리감·지식 경계를 엄격히 분리할 것."
                ),
            }
        } else if let Some(ref al) = persona_role_alias {
            match output_lang {
                "en" => format!(
                    "[SCENE CAST & ENTITY ISOLATION]\n- Alias Continuity: `{al}` in [ACTIVE SCENE]/[ACTIVE CAST] refers to {persona_name} (whose name the counterpart does not yet know)."
                ),
                "ja" => format!(
                    "[SCENE CAST & ENTITY ISOLATION]\n- 呼称連続性: [ACTIVE SCENE]/[ACTIVE CAST]の `{al}` は{persona_name}本人を指す(相手はまだ本名を知らない状態)。"
                ),
                _ => format!(
                    "[SCENE CAST & ENTITY ISOLATION]\n- 호칭 연속성: [ACTIVE SCENE]/[ACTIVE CAST]의 `{al}` 표기는 {persona_name} 본인을 가리킴(상대 인물이 아직 본명을 모르는 상태)."
                ),
            }
        } else {
            String::new()
        };

        if !isolation_note.is_empty() {
            rebuilt = format!("{}\n\n{isolation_note}", rebuilt.trim());
        }
        let next_inner = regex_replace_all(&nl3_re, &rebuilt, "\n\n")
            .trim()
            .to_string();
        let next_block = format!("<ARAYA_MEMORY{attrs}>\n{next_inner}\n</ARAYA_MEMORY>");
        let mut copy = m.clone();
        copy.content = format!("{}{}{}", &src[..bm.start()], next_block, &src[bm.end()..]);
        out.push(copy);
    }
    out
}

/// Applies non-cached post-plugin ARAYA sanitization (`prune_stale_araya_pending_hooks` +
/// `isolate_araya_scene_entities`) onto raw OpenAI-format JSON messages while preserving
/// `cache_control` and all extra JSON fields on untouched messages.
pub fn sanitize_araya_openai_messages(raw_msgs: &[Value]) -> Vec<Value> {
    if raw_msgs.is_empty() {
        return Vec::new();
    }
    let has_live_araya = raw_msgs.iter().any(|v| {
        v.get("role").and_then(Value::as_str) == Some("system")
            && v.get("cache_control").is_none()
            && v.get("content")
                .and_then(Value::as_str)
                .is_some_and(|s| s.contains("<ARAYA_MEMORY"))
    });
    if !has_live_araya {
        return raw_msgs.to_vec();
    }
    let typed: Vec<PromptMessage> = raw_msgs
        .iter()
        .map(|v| {
            let role = v
                .get("role")
                .and_then(Value::as_str)
                .unwrap_or("system")
                .to_string();
            let content = match v.get("content") {
                Some(Value::String(s)) => s.clone(),
                Some(Value::Array(arr)) => arr
                    .iter()
                    .filter_map(|p| p.get("text").and_then(Value::as_str))
                    .collect::<Vec<_>>()
                    .join("\n"),
                _ => String::new(),
            };
            PromptMessage::new(role, content)
        })
        .collect();
    let step1 = prune_stale_araya_pending_hooks(&typed);
    let step2 = isolate_araya_scene_entities(&step1);
    raw_msgs
        .iter()
        .enumerate()
        .map(|(i, orig)| {
            if orig.get("role").and_then(Value::as_str) == Some("system")
                && orig.get("cache_control").is_none()
                && orig.get("content").and_then(Value::as_str).is_some()
                && step2.get(i).is_some_and(|m| m.content != typed[i].content)
            {
                let mut cloned = orig.clone();
                if let Some(obj) = cloned.as_object_mut() {
                    obj.insert(
                        "content".to_string(),
                        Value::String(step2[i].content.clone()),
                    );
                }
                cloned
            } else {
                orig.clone()
            }
        })
        .collect()
}
