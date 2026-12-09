// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! Novel-mode user agency guard.

#[allow(unused_imports)]
use super::*;

/// Strips RP-only anti-user-impersonation / anti-puppeteering clauses from card lore,
/// system prompts, or user persona blocks when Novel Mode is active, while preserving
/// NPC-autonomy rules (e.g. "Do not decide Seryeong's feelings") and world lore.
pub fn neutralize_rp_agency_clauses_for_novel_mode(text: &str, persona_name: &str) -> String {
    if text.trim().is_empty() {
        return text.to_string();
    }
    let prohibit_re = Regex::with_flags(
        r"(?:\b(?:never|do\s+not|don't|must\s+not|avoid|forbid|prohibit)\b|only\s+as\s+far\s+as\s+the\s+user\s+wrote|removes?\s+player\s+agency|without\s+removing\s+player\s+agency|anti-?puppeteering|\bno\s+(?:godmoding|puppeting)\b|금지|하지\s*마|하지\s*말|작성하지|묘사하지|결정하지|대신\s*(?:쓰|말|행동)하지|임의로\s*(?:작성|생성|결정|묘사)|사칭\s*(?:금지|하지)|조종\s*(?:금지|하지)|禁止|勝手に|書かない|代弁しない)",
        "i",
    )
    .expect("re");

    let clean_persona = persona_name.trim();
    let target_pat = if clean_persona.chars().count() >= 2
        && !clean_persona.eq_ignore_ascii_case("user")
    {
        let escaped = escape_regexp_str(clean_persona);
        format!(
            r"(?:\{{\{{user\}}\}}|\b(?:the\s+)?user(?:'s)?\b|\bplayer(?:'s)?\b|player\s+agency|user\s+agency|유저|사용자|플레이어|ユーザー|プレイヤー|{escaped})"
        )
    } else {
        r"(?:\{\{user\}\}|\b(?:the\s+)?user(?:'s)?\b|\bplayer(?:'s)?\b|player\s+agency|user\s+agency|유저|사용자|플레이어|ユーザー|プレイヤー)".to_string()
    };
    let target_re = Regex::with_flags(&target_pat, "i").expect("re");

    let object_re = Regex::with_flags(
        r"(?:\b(?:dialogue|dialog|speech|words|lines|thoughts|feelings|decisions|actions|control|agency)\b|(?:act|speak|write)\s+for|puppet|godmod|impersonat|as\s+far\s+as\s+the\s+user\s+wrote|대사|발언|행동|생각|감정|내면|결정|사칭|조종|주도권|セリフ|台詞|発言|行動|思考|感情|代弁)",
        "i",
    )
    .expect("re");

    let is_rp_agency_clause = |segment: &str| -> bool {
        prohibit_re.find(segment).is_some()
            && target_re.find(segment).is_some()
            && object_re.find(segment).is_some()
    };

    let sent_split_re = Regex::new(r"(?<=[.!?。！？])\s+").expect("re");
    let mut changed = false;
    let mut out_lines: Vec<String> = Vec::new();

    for raw_line in text.split('\n') {
        let trimmed = raw_line.trim();
        if trimmed.is_empty() {
            out_lines.push(raw_line.to_string());
            continue;
        }
        if trimmed.chars().count() <= 420 {
            if is_rp_agency_clause(trimmed) {
                changed = true;
                continue;
            }
            out_lines.push(raw_line.to_string());
        } else {
            let sentences = split_with_regex(&sent_split_re, raw_line);
            let mut kept = Vec::new();
            let mut line_changed = false;
            for sent in sentences {
                if !sent.trim().is_empty() && is_rp_agency_clause(sent) {
                    line_changed = true;
                    changed = true;
                } else if !sent.trim().is_empty() {
                    kept.push(sent.trim());
                }
            }
            if !line_changed {
                out_lines.push(raw_line.to_string());
            } else if !kept.is_empty() {
                out_lines.push(kept.join(" "));
            }
        }
    }

    if !changed {
        return text.to_string();
    }
    let joined = out_lines.join("\n");
    let multi_nl = Regex::new(r"\n{3,}").expect("re");
    regex_replace_all(&multi_nl, &joined, "\n\n")
        .trim()
        .to_string()
}
