// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! Draft audit heuristics.

#[allow(unused_imports)]
use super::*;

pub struct DeterministicAuditOptions<'a> {
    pub prev_assistant_text: &'a str,
    pub user_text: &'a str,
    pub persona_name: &'a str,
    pub is_rp_mode: bool,
    pub is_novel_mode: bool,
    pub intimate_asset_mode: bool,
    pub registered_assets: Option<&'a [String]>,
}

pub(crate) fn normalize_spaces(s: &str) -> String {
    let ws_re = Regex::new(r"\s+").expect("re");
    regex_replace_all(&ws_re, s, " ").trim().to_string()
}

pub(crate) fn split_with_regex<'a>(re: &Regex, input: &'a str) -> Vec<&'a str> {
    let mut out = Vec::new();
    let mut last = 0usize;
    for m in re.find_iter(input) {
        out.push(&input[last..m.start()]);
        last = m.end();
    }
    out.push(&input[last..]);
    out
}

pub(crate) fn user_prompt_requests_counting(user_text: &str) -> bool {
    let re = Regex::with_flags(
        r"(?:(?:숫자|초|숨|호흡|박자|걸음|계단|횟수|손가락|몇\s*개|몇\s*번)(?:을|를)?\s*)?(?:세어|세고|세는|세라|세봐|세\s*봐|세기|카운트)|\b(?:count|counting|tally)\b|(?:数え|カウント)",
        "i",
    )
    .expect("re");
    re.find(user_text).is_some()
}

pub(crate) fn detect_counting_habit_cliches(text: &str) -> Vec<String> {
    if text.trim().is_empty() {
        return Vec::new();
    }
    let patterns = [
        Regex::new(
            r"(?:숫자|호흡|박자|리듬|걸음|계단|손가락|횟수|순서|촉감|의자|창문|타일|마디|멈춤|(?:^|[^가-힣])(?:초|숨|문|칸))(?:을|를)?\s*(?:세(?:고|었|며|기|려|는|어|다)|셌다|센다)",
        )
        .expect("re"),
        Regex::new(
            r"세는\s*(?:습관|버릇|사람|얼굴|모양)|(?:숫자|손가락)\s*세기(?:\s*(?:습관|버릇|실패|중단|포기|고착))?",
        )
        .expect("re"),
        Regex::new(
            r"(?:속으로|입속으로|습관처럼|습관적으로|무의식적으로)\s*(?:숫자를?\s*)?(?:세(?:고|었|며|기|려|는|어|다)|셌다|센다)|(?:무엇|무언가|뭔가)를?\s*(?:세(?:고|었|며|는)|셌다|센다)",
        )
        .expect("re"),
        Regex::with_flags(
            r"\b(?:silently\s+|habitually\s+|mentally\s+)?(?:counting|counted|tallying)\s+(?:the\s+)?(?:seconds|breaths|beats|steps|tiles|fingers|numbers|repetitions|chairs|doors)\b|\bhabit\s+of\s+counting\b",
            "i",
        )
        .expect("re"),
        Regex::new(r"(?:数字|秒|息|呼吸|歩数|階段|指|回数)を(?:数え|かぞえ)").expect("re"),
    ];
    let mut matches = Vec::new();
    for re in &patterns {
        for m in re.find_iter(text) {
            let snippet = normalize_spaces(text[m.range()].trim());
            if !snippet.is_empty() && !matches.contains(&snippet) {
                matches.push(snippet);
                if matches.len() >= 5 {
                    return matches;
                }
            }
        }
    }
    matches
}

/// Extracts the asset names a draft references through `<img="…">` / `<img=…>` shorthand,
/// `<img src|cmd="…">` attributes, and `{{img|asset|image|emotion::…}}` macros.
///
/// Unquoted `<img=…>` shorthand runs to the closing `>`, so multi-word names such as
/// `<img=Yebin.happy tears>` stay whole (unquoted `src=` values still stop at whitespace).
/// A `src` wrapping `{{raw|path|img|asset|image|emotion::name}}` yields `name`; URLs, paths,
/// and dynamic macro payloads are skipped because they are not registered asset names.
pub(crate) fn extract_draft_image_asset_names(text: &str) -> Vec<String> {
    let cmd_re = Regex::with_flags(
        r#"<img\s*=\s*(?:"([^"]+)"|'([^']+)'|([^"'>]+?))\s*/?>|<img\b[^>]*?\s(?:cmd|src)\s*=\s*(?:"([^"]+)"|'([^']+)'|([^\s>]+))|\{\{(?:img|asset|image|emotion)::([^}]+)\}\}"#,
        "i",
    )
    .expect("re");
    let src_macro_re = Regex::with_flags(
        r"^\{\{(?:raw|path|img|asset|image|emotion)::([\s\S]+)\}\}$",
        "i",
    )
    .expect("re");
    let ext_url_re = Regex::with_flags(r"^(?:https?:|data:|blob:)", "i").expect("re");
    let mut names = Vec::new();
    for m in cmd_re.find_iter(text) {
        let raw = (1..=7)
            .find_map(|g| m.group(g).map(|r| text[r].trim()))
            .unwrap_or("");
        let val = src_macro_re
            .find(raw)
            .and_then(|mm| mm.group(1).map(|r| raw[r].trim()))
            .unwrap_or(raw);
        if val.is_empty()
            || ext_url_re.find(val).is_some()
            || val.contains(['/', '\\'])
            || val.contains("{{")
            || val.contains("[[")
        {
            continue;
        }
        names.push(val.to_string());
    }
    names
}

/// Runs all 10 deterministic guards on a Pass 1 draft before Pass 2 polish.
pub fn audit_draft_with_deterministic_guards(
    draft_text: &str,
    opts: &DeterministicAuditOptions<'_>,
) -> DraftAuditResult {
    let mut issues = Vec::new();
    let visible_draft = strip_aux_blocks_from_prose(draft_text);

    // 1) Prior-turn regression check
    let prev_norm = normalize_spaces(&strip_aux_blocks_from_prose(opts.prev_assistant_text));
    if prev_norm.chars().count() >= 30 && visible_draft.chars().count() >= 30 {
        let sent_re = Regex::new(r"(?<=[.!?…。！？\n])\s+").expect("re");
        let draft_sentences: Vec<String> = split_with_regex(&sent_re, &visible_draft)
            .into_iter()
            .map(normalize_spaces)
            .filter(|s| s.chars().count() >= 16)
            .collect();
        if draft_sentences.len() >= 2 {
            let matched = draft_sentences
                .iter()
                .filter(|s| prev_norm.contains(s.as_str()))
                .count();
            if (matched as f64 / draft_sentences.len() as f64) >= 0.35 {
                issues.push(DraftAuditIssue {
                    code: "prior_turn_regression".into(),
                    message: format!(
                        "Prior-turn regression ({matched}/{} sentences repeat the previous assistant response). Advance forward directly from the terminal boundary instead of replaying earlier beats.",
                        draft_sentences.len()
                    ),
                });
            }
        }
    }

    // 2) RP Persona impersonation check
    if opts.is_rp_mode {
        let clean_persona = opts.persona_name.trim();
        let user_norm_lower = normalize_spaces(opts.user_text).to_lowercase();
        let third_person_patterns = [
            r"(?:^|[\s.!?…”’'\x22])(?:그가|그녀가)\s+[가-힣]{1,12}(?:을|를|에|에서|에게|로|으로)?\s*(?:들었|받았|받아\s*들|주워\s*들|말했|웃었|고개를|일어섰|걸어|내밀|바라보|움직|대답|물었)",
            r"(?:^|[.!?…”’'\x22\n]\s*)(?:he|she)\s+(?:took|picked\s+up|replied|nodded|grabbed|smiled|stood\s+up|walked\s+over|handed|reached\s+out|answered)\b",
            r"(?:^|[。！？「」『』\n\s])(?:彼|彼女)(?:は|が)[^。！？\n]{0,16}(?:受け取|拾い上げ|拾っ|拾い|言っ|言い|笑っ|笑い|頷い|立ち上が|歩き出|手を伸ば|握っ|握り)",
        ];
        let mut impersonated = false;
        if clean_persona.chars().count() >= 2 && !clean_persona.eq_ignore_ascii_case("user") {
            let escaped = escape_regexp_str(clean_persona);
            let persona_patterns = [
                (
                    format!(
                        r"{escaped}(?:은|는|이|가)\s+[^.!?\n]{{0,32}}(?:했다|말했다|물었다|되물었다|내뱉었다|중얼거렸다|속삭였다|외쳤다|덧붙였다|받았다|들었다|웃었다|움직였다|대답했다|일어났다|일어섰다|내려놓았다|집어\s*들었다|잡았다|뻗었다|돌아섰다|걸어갔다|나갔다|돌아왔다|앉았다|누웠다|물러났다|물러섰다|내려왔다|비켰다|떼었다|떼어냈다|풀었다|멈췄다|고개를\s*(?:저었|끄덕였|돌렸|들었|숙였)|입을\s*열었|손을\s*(?:뻗|내밀|잡|올렸|떼었|풀었))"
                    ),
                    "",
                ),
                (
                    format!(
                        r"{escaped}의\s+(?:손|양손|손바닥|손가락|손목|팔|몸|무릎|체중|어깨|고개|입술)(?:이|가)\s+[^.!?\n]{{0,16}}(?:떨어졌|물러났|물러섰|풀렸|비켰|내려왔|내려갔|떼어졌|움직였|멈췄|거둬졌|빠져나갔|올라갔|돌아갔)"
                    ),
                    "",
                ),
                (
                    format!(
                        r"\b{escaped}\s+(?:said|asked|replied|took|picked\s+up|grabbed|smiled|nodded|turned|stood\s+up|walked|reached|answered)\b"
                    ),
                    "i",
                ),
                (
                    format!(
                        r"\b{escaped}'s\s+(?:hand|hands|arm|arms|grip|fingers|body|weight)\s+(?:pulled\s+back|lifted|dropped|loosened|let\s+go|moved\s+away|shifted\s+off|fell\s+away)\b"
                    ),
                    "i",
                ),
                (
                    format!(
                        r"{escaped}(?:は|が)[^。！？\n]{{0,20}}(?:言った|聞いた|答えた|受け取った|拾った|笑った|頷いた|立ち上がった|歩いた|掴んだ)"
                    ),
                    "",
                ),
                (
                    format!(
                        r"{escaped}の(?:手|腕|指|体|膝|体重)が[^。！？\n]{{0,12}}(?:離れた|引いた|緩んだ|どいた|下りた|止まった)"
                    ),
                    "",
                ),
            ];
            let user_enacted_phys_re = Regex::with_flags(
                r"벗기|벌리|앉|눕|일어나|다가가|물러|돌아|안|끌어|옮기|올리|내리|열|닫|꺼내|잡|\b(?:strip|undress|spread|sit|lie|stand|move|approach|step|hug|pull|lift|open|close|take)\b",
                "i",
            )
            .expect("re");
            let user_has_phys_cmd = user_enacted_phys_re.find(opts.user_text).is_some();
            let phys_exec_re = Regex::with_flags(
                r"내려와|내려왔|내려앉|물러나|물러났|옮겨|옮겼|비켜|비켰|무릎|다리\s*사이|발치|벗기|벗겼|벌리|벌렸|풀었|열었|닫았|\b(?:shifted|moved|slid|kneel|unhook|removed|spread|opened|closed)\b",
                "i",
            )
            .expect("re");
            let unprompted_withdraw_re = Regex::with_flags(
                r"떨어졌|거둬졌|멈췄|\b(?:pulled\s+back|fell\s+away|loosened|let\s+go)\b",
                "i",
            )
            .expect("re");
            let dialogue_verb_re = Regex::with_flags(
                r"말했|물었|되물었|내뱉었|중얼거렸|속삭였|외쳤|덧붙였|대답했|\b(?:said|asked|replied|answered)\b|言った|聞いた|答えた",
                "i",
            )
            .expect("re");
            for (pat, flags) in persona_patterns {
                if let Ok(re) = Regex::with_flags(&pat, flags) {
                    if let Some(m) = re.find(&visible_draft) {
                        let snippet = normalize_spaces(&visible_draft[m.start()..m.end()]);
                        let head = truncate_chars(&snippet, 14).to_lowercase();
                        if !user_norm_lower.contains(&head) {
                            if user_has_phys_cmd
                                && phys_exec_re.find(&snippet).is_some()
                                && dialogue_verb_re.find(&snippet).is_none()
                                && unprompted_withdraw_re.find(&snippet).is_none()
                            {
                                continue;
                            }
                            impersonated = true;
                            break;
                        }
                    }
                }
            }
        }
        if !impersonated {
            for pat in third_person_patterns {
                if let Ok(re) = Regex::with_flags(pat, "i") {
                    if let Some(m) = re.find(&visible_draft) {
                        let hit_norm =
                            normalize_spaces(&visible_draft[m.start()..m.end()]).to_lowercase();
                        if !user_norm_lower.contains(&hit_norm) {
                            impersonated = true;
                            break;
                        }
                    }
                }
            }
        }
        if impersonated {
            issues.push(DraftAuditIssue {
                code: "rp_impersonation".into(),
                message: "RP agency violation detected (inventing {{user}} actions/dialogue, possessive body-part disengagement like `{{user}}의 손이 떨어졌다`, or third-person proxying via 그가/그녀가 / he/she / 彼/彼女). Delete every invented {{user}} beat, preserve any mounted/pinned physical posture instead of teleporting a pinned NPC away, and stop cleanly at the NPC/world reaction.".into(),
            });
        }
    }

    // 2b) Novel Mode silent-protagonist & pronoun-only check
    if opts.is_novel_mode && !opts.is_rp_mode && visible_draft.chars().count() >= 120 {
        let user_silence_re = Regex::with_flags(
            r"(?:아무\s*말도\s*(?:하지|안)|말\s*없이|말없이|입을\s*다물|침묵(?:을|만|하며|한\s*채)|대답하지\s*않|묵묵히|혼자\s*있는|단독\s*시점|자고\s*있|잠든|기절|재갈|stay\s+silent|say\s+nothing|without\s+speaking|doesn'?t\s+speak|remains?\s+silent|off-?scene|solo\s+scene|黙ったまま|何も言わ|無言で)",
            "i",
        )
        .expect("re");
        if user_silence_re.find(opts.user_text).is_none() {
            let mut paras: Vec<String> = Vec::new();
            for raw_line in visible_draft.split('\n') {
                let trimmed = raw_line.trim();
                if trimmed.is_empty() {
                    continue;
                }
                let lower = trimmed.to_ascii_lowercase();
                if (lower.starts_with('<') && lower.ends_with('>'))
                    || (trimmed.starts_with("{{") && trimmed.ends_with("}}"))
                    || trimmed.starts_with("◈CG")
                    || trimmed.starts_with("⏱️")
                    || trimmed.starts_with('#')
                    || trimmed.starts_with("---")
                    || is_emoji_status_bracket_line(trimmed)
                    || (trimmed.starts_with('[') && trimmed.ends_with(']'))
                {
                    continue;
                }
                paras.push(trimmed.to_string());
            }

            let quote_span_re =
                Regex::new(r"“[^”\n]+”|\x22[^\x22\n]+\x22|「[^」\n]+」|『[^』\n]+』").expect("re");
            let quote_strip_re =
                Regex::new(r"“[^”\n]*”|\x22[^\x22\n]*\x22|「[^」\n]*」|『[^』\n]*』").expect("re");
            let sent_split_re = Regex::new(r"(?<=[.!?…。！？])\s+").expect("re");

            let clean_persona = opts.persona_name.trim();
            let has_named_persona =
                clean_persona.chars().count() >= 2 && !clean_persona.eq_ignore_ascii_case("user");
            let persona_label = if has_named_persona {
                clean_persona
            } else {
                "{{user}}"
            };

            let persona_speech_re = if has_named_persona {
                let escaped = escape_regexp_str(clean_persona);
                let pat = format!(
                    r"(?:(?:^|[.!?…”’\x22\n]\s*){escaped}(?:은|는|이|가|도)\s+[^.!?\n]{{0,45}}(?:말했|물었|되물었|답했|대답했|받아쳤|덧붙였|내뱉었|웃으며|피식|씩\s*웃|입을\s*열|중얼거렸|속삭였|외쳤|건넸|던졌|찔렀|놀렸|받았|응수했|대꾸했|끼어들었|말을\s*이|입을\s*뗐|꺼냈|물어봤|웃었|농담|장난|대꾸|응수|반박|제안|부탁|청했|투덜|소리쳤|대답|질문)|{escaped}의\s*(?:목소리|말투|대답|웃음소리|음성)|(?:^|\s){escaped}\s*[:：]|\b{escaped}\s+(?:said|asked|replied|answered|retorted|teased|added|murmured|whispered|laughed|chuckled|grinned|smiled|shrugged|leaned|stepped|cut\s+in|shot\s+back|chimed\s+in|offered|countered|spoke|called|rejoined|sighed|quipped|protested|insisted|interjected)\b|(?:^|[。！？「」『』\n]\s*){escaped}(?:は|が|も)(?!\s*(?:言った言葉|の言葉))[^。！？\n]{{0,24}}(?:言っ|聞い|答え|返し|笑っ|呟い|囁い|口を開|尋ね|からかっ))"
                );
                Regex::with_flags(&pat, "i").ok()
            } else {
                None
            };
            let persona_start_re = if has_named_persona {
                let escaped = escape_regexp_str(clean_persona);
                let pat = format!(
                    r"^(?:{escaped}(?:은|는|이|가|도)\b|{escaped}\s+\w|{escaped}(?:は|が|も))"
                );
                Regex::with_flags(&pat, "i").ok()
            } else {
                None
            };
            let any_speech_verb_re = Regex::with_flags(
                r"(?:말했|물었|되물었|답했|대답했|받아쳤|덧붙였|내뱉었|속삭였|중얼거렸|외쳤|대꾸했|응수했|\b(?:said|asked|replied|answered|whispered|murmured|retorted)\b|言った|聞いた|答えた)",
                "i",
            )
            .expect("re");

            let pronoun_speech_re = Regex::with_flags(
                r"(?:(?:^|[.!?…”’\x22\n]\s*)(?:그가|그는|그도|그녀가|그녀는|그녀도)\s+[^.!?\n]{0,40}(?:말했|물었|되물었|답했|대답했|받아쳤|덧붙였|내뱉었|웃으며|피식|씩\s*웃|입을\s*열|중얼거렸|속삭였|외쳤|건넸|던졌|찔렀|놀렸|받았|응수했|대꾸했|끼어들었|말을\s*이|입을\s*뗐|꺼냈|물어봤|웃었|농담|장난|대꾸|응수|반박|제안)|(?:^|[.!?…”’\x22\n]\s*)(?:he|she)\s+(?:said|asked|replied|answered|retorted|teased|added|murmured|whispered|laughed|chuckled|grinned|shot\s+back|cut\s+in|offered|countered|spoke|quipped)\b|(?:^|[。！？「」『』\n]\s*)(?:彼|彼女)(?:は|が|も)[^。！？\n]{0,20}(?:言った|聞いた|答えた|返した|笑った|呟いた|囁いた|口を開いた|尋ねた|からかった)|(?:^|[.!?…”’\x22\n]\s*)(?:내가|나는|나도)\s+[^.!?\n]{0,36}(?:말했|물었|되물었|답했|대답했|받아쳤|덧붙였|웃으며|입을\s*열|중얼거렸|건넸|던졌|응수했|대꾸했|물어봤|웃었)|(?:^|[.!?…”’\x22\n]\s*)I\s+(?:said|asked|replied|answered|retorted|teased|added|murmured|laughed|chuckled|grinned|quipped)\b|(?:^|[。！？「」『』\n]\s*)(?:俺|僕|私)(?:は|が|も)[^。！？\n]{0,20}(?:言った|聞いた|答えた|返した|笑った|呟いた|尋ねた))",
                "i",
            )
            .expect("re");

            let is_protagonist_speech_seg = |seg: &str, allow_action_beat: bool| -> bool {
                let s = seg.trim();
                if s.is_empty() {
                    return false;
                }
                if persona_speech_re
                    .as_ref()
                    .is_some_and(|re| re.find(s).is_some())
                {
                    return true;
                }
                if pronoun_speech_re.find(s).is_some() {
                    return true;
                }
                if allow_action_beat
                    && persona_start_re
                        .as_ref()
                        .is_some_and(|re| re.find(s).is_some())
                    && any_speech_verb_re.find(s).is_none()
                {
                    return true;
                }
                false
            };

            let mut quote_para_count = 0usize;
            let mut protagonist_spoken_beats = 0usize;
            let mut narration_parts: Vec<String> = Vec::with_capacity(paras.len());
            let mut stripped_paras: Vec<String> = Vec::with_capacity(paras.len());
            let mut has_quote: Vec<bool> = Vec::with_capacity(paras.len());

            for p in &paras {
                let q = quote_span_re.find(p).is_some();
                let stripped = regex_replace_all(&quote_strip_re, p, " ")
                    .trim()
                    .to_string();
                has_quote.push(q);
                narration_parts.push(stripped.clone());
                stripped_paras.push(stripped);
            }

            for i in 0..paras.len() {
                if !has_quote[i] {
                    continue;
                }
                quote_para_count += 1;
                let cur_narration = &stripped_paras[i];
                let mut matched = is_protagonist_speech_seg(cur_narration, true);

                if !matched && i > 0 && !stripped_paras[i - 1].is_empty() {
                    let indirect_speech_re =
                        Regex::new(r"(?:다고|라고|냐고|자고)[.!?…]*(?:\s|$)").expect("re");
                    if indirect_speech_re.find(&stripped_paras[i - 1]).is_none() {
                        let prev_sents = split_with_regex(&sent_split_re, &stripped_paras[i - 1]);
                        if let Some(last_sent) =
                            prev_sents.iter().rev().find(|s| !s.trim().is_empty())
                        {
                            if is_protagonist_speech_seg(last_sent, !has_quote[i - 1]) {
                                matched = true;
                            }
                        }
                    }
                }
                if !matched
                    && cur_narration.is_empty()
                    && i + 1 < paras.len()
                    && !stripped_paras[i + 1].is_empty()
                {
                    let indirect_speech_re =
                        Regex::new(r"(?:다고|라고|냐고|자고)[.!?…]*(?:\s|$)").expect("re");
                    if indirect_speech_re.find(&stripped_paras[i + 1]).is_none() {
                        let next_sents = split_with_regex(&sent_split_re, &stripped_paras[i + 1]);
                        if let Some(first_sent) = next_sents.iter().find(|s| !s.trim().is_empty()) {
                            if is_protagonist_speech_seg(first_sent, false) {
                                matched = true;
                            }
                        }
                    }
                }
                if matched {
                    protagonist_spoken_beats += 1;
                }
            }

            let narration_all = narration_parts.join("\n");
            let persona_mentions = if has_named_persona {
                let escaped = escape_regexp_str(clean_persona);
                Regex::with_flags(&escaped, "i")
                    .ok()
                    .map(|re| re.find_iter(&narration_all).count())
                    .unwrap_or(0)
            } else {
                0
            };

            if quote_para_count >= 2 && protagonist_spoken_beats == 0 {
                let name_note = if has_named_persona && persona_mentions == 0 {
                    format!(" and never refers to {persona_label} by name in narration")
                } else {
                    String::new()
                };
                issues.push(DraftAuditIssue {
                    code: "novel_silent_protagonist".into(),
                    message: format!(
                        "Novel Mode silent-protagonist violation: the draft has {quote_para_count} quoted dialogue paragraphs but 0 direct quoted spoken lines attributed to {persona_label}{name_note}. Rewrite the scene so {persona_label} actively speaks in at least 2-3 natural direct quoted lines (\"...\") — NOT indirect speech summaries or mute backdrop — with explicit name grounding ({persona_label}) and physical/verbal reactions matching [USER PERSONA], overriding any RP-agency bans in card lorebook or persona."
                    ),
                });
            } else if has_named_persona
                && visible_draft.chars().count() >= 300
                && persona_mentions == 0
            {
                let bare_pronoun_re = Regex::new(
                    r"(?:그가|그는|그의|그를|그에게|그녀가|그녀는|그녀의|그녀를|그녀에게)",
                )
                .expect("re");
                let pronoun_count = bare_pronoun_re.find_iter(&narration_all).count();
                if pronoun_count >= 2 {
                    issues.push(DraftAuditIssue {
                        code: "novel_protagonist_pronoun_only".into(),
                        message: format!(
                            "Novel Mode protagonist-grounding issue: {persona_label} is referred to only via third-person pronouns ({pronoun_count} times) with 0 explicit name mentions in narration. Anchor {persona_label} explicitly by name in narration while keeping unknown NPC dialogue free of {persona_label}'s name if unintroduced."
                        ),
                    });
                }
            }
        }
    }

    // 3) Crutch adverb overuse check
    let ko_crutch = Regex::new(r"아주\s*(?:천천히|짧게|낮게|미세하게|조용하게|조용히|느리게|얇게|가볍게|살짝|잠시|작게|조금|살며시|조심스럽게|은근히)").expect("re");
    let en_crutch = Regex::with_flags(
        r"\b(?:very|ever\s+so|almost|barely|faintly|slightly)\s+(?:slowly|quietly|softly|slightly|gently|briefly|lowly|faintly)\b",
        "i",
    )
    .expect("re");
    let jp_crutch = Regex::new(
        r"(?:とても|ごく|ほんの|かすかに|すごく)\s*(?:ゆっくり|小さく|わずかに|静かに|低く|薄く|少し|軽く|短く)",
    )
    .expect("re");
    let crutch_count = ko_crutch.find_iter(&visible_draft).count()
        + en_crutch.find_iter(&visible_draft).count()
        + jp_crutch.find_iter(&visible_draft).count();
    if crutch_count >= 2 {
        issues.push(DraftAuditIssue {
            code: "crutch_adverb_overuse".into(),
            message: format!("Repetitive crutch intensifier adverbs detected ({crutch_count} matches). Keep at most 1 per scene and replace the rest with concrete physical timing or motion."),
        });
    }

    // 3b) Invented counting-habit cliche check (prose + <statusdata> HUD)
    if !user_prompt_requests_counting(opts.user_text) {
        let mut counting_hits = detect_counting_habit_cliches(&visible_draft);
        let status_block_re =
            Regex::with_flags(r"<statusdata\b[^>]*>([\s\S]*?)(?:</statusdata>|$)", "i")
                .expect("re");
        let hud_counting_re =
            Regex::new(r"(?:숫자|손가락)\s*세(?:기|는|고|었)|세는\s*(?:습관|버릇)").expect("re");
        for sm in status_block_re.find_iter(draft_text) {
            if let Some(range) = sm.group(1) {
                let inner = &draft_text[range];
                for hit in detect_counting_habit_cliches(inner) {
                    if !counting_hits.contains(&hit) && counting_hits.len() < 5 {
                        counting_hits.push(hit);
                    }
                }
                for hm in hud_counting_re.find_iter(inner) {
                    let snippet = normalize_spaces(inner[hm.range()].trim());
                    if !snippet.is_empty()
                        && !counting_hits.contains(&snippet)
                        && counting_hits.len() < 5
                    {
                        counting_hits.push(snippet);
                    }
                }
            }
        }
        if !counting_hits.is_empty() {
            let preview = counting_hits.join(", ");
            issues.push(DraftAuditIssue {
                code: "counting_habit_cliche".into(),
                message: format!(
                    "Invented character counting-habit cliche detected ({preview}). Remove unprompted counting/tallying habits from prose and HUD/status lines unless explicitly defined in the character card or requested by the user; show tension, focus, or endurance through varied physical action, posture, gaze, silence, or surroundings instead."
                ),
            });
        }
    }

    // 4) User-quote echo in opening
    let user_quote_re =
        Regex::new(r#"(?:["“']([^"”']{6,40})["”']|[「『]([^」』]{4,40})[」』])"#).expect("re");
    if let Some(m) = user_quote_re.find(opts.user_text) {
        let quoted_raw = m
            .group(1)
            .or_else(|| m.group(2))
            .map(|r| &opts.user_text[r])
            .unwrap_or("");
        let quoted = normalize_spaces(quoted_raw);
        if !quoted.is_empty() {
            let head = normalize_spaces(truncate_chars(&visible_draft, 240));
            if head.contains(&format!("\"{quoted}\""))
                || head.contains(&format!("“{quoted}”"))
                || head.contains(&format!("「{quoted}」"))
                || head.contains(&format!("『{quoted}』"))
                || head.contains(&quoted)
            {
                issues.push(DraftAuditIssue {
                    code: "user_quote_echo".into(),
                    message: format!("Echo-loop detected: opening repeats user phrase \"{quoted}\". Open directly with the NPC's own voice or physical reaction."),
                });
            }
        }
    }

    // 4b) Intra-scene verbatim ellipsis-echoed dialogue
    {
        let quote_re =
            Regex::new(r#"(?:["“]([^"”\n]{1,60})["”]|[「『]([^」』\n]{1,60})[」』])"#).expect("re");
        struct Span {
            raw: String,
            idx: usize,
            end: usize,
        }
        let mut quote_spans = Vec::new();
        for m in quote_re.find_iter(&visible_draft) {
            let raw = m
                .group(1)
                .or_else(|| m.group(2))
                .map(|r| visible_draft[r].trim().to_string())
                .unwrap_or_default();
            quote_spans.push(Span {
                raw,
                idx: m.start(),
                end: m.end(),
            });
        }
        let trivial_echoes: BTreeSet<&str> = [
            "네",
            "예",
            "응",
            "어",
            "아니",
            "아니요",
            "아니야",
            "뭐",
            "왜",
            "잠깐",
            "잠깐만",
            "글쎄",
            "알았어",
            "알겠어요",
            "괜찮아",
            "괜찮아요",
            "고마워",
            "미안",
            "yes",
            "no",
            "yeah",
            "ok",
            "okay",
            "what",
            "why",
            "wait",
            "はい",
            "いいえ",
            "うん",
            "えっ",
            "なに",
        ]
        .into_iter()
        .collect();
        let has_word_char_re = Regex::new(r"[가-힣A-Za-zぁ-んァ-ヶ一-龥]").expect("re");
        let ellipsis_lead_re = Regex::new(r"^[….\-—]").expect("re");
        let norm_echo_quote = |s: &str| -> String {
            let trimmed = s
                .trim_start_matches(['…', '.', '-', '—', '·', ' ', '\t'])
                .trim_end_matches(['.', '?', '!', '~', '…', ' ', '\t']);
            normalize_spaces(trimmed)
        };
        let mut echo_hits = Vec::new();
        for pair in quote_spans.windows(2) {
            let prev = &pair[0];
            let curr = &pair[1];
            if curr.idx.saturating_sub(prev.end) > 260 {
                continue;
            }
            if prev.raw.contains([':', '{', '}', '[', ']'])
                || curr.raw.contains([':', '{', '}', '[', ']'])
            {
                continue;
            }
            let a = norm_echo_quote(&prev.raw);
            let b = norm_echo_quote(&curr.raw);
            if a.is_empty() || b.chars().count() < 2 {
                continue;
            }
            if has_word_char_re.find(&b).is_none() {
                continue;
            }
            if trivial_echoes.contains(b.to_lowercase().as_str()) {
                continue;
            }
            if a == b && ellipsis_lead_re.find(&curr.raw).is_some() {
                echo_hits.push(format!("\"{}\" -> \"{}\"", prev.raw, curr.raw));
            }
        }
        if !echo_hits.is_empty() {
            issues.push(DraftAuditIssue {
                code: "dialogue_echo_loop".into(),
                message: format!(
                    "Echo dialogue detected ({}). Replace parroted repeat lines with a direct character reaction, deflection, action, or counter-move.",
                    echo_hits.into_iter().take(3).collect::<Vec<_>>().join("; ")
                ),
            });
        }
    }

    // 4c) Leading dialogue/input shadow check (unquoted or prefixed full-line user echo)
    if !issues.iter().any(|i| i.code == "user_quote_echo") {
        let shadow = strip_leading_dialogue_shadow(&visible_draft, opts.user_text);
        if shadow.removed_lines > 0 {
            issues.push(DraftAuditIssue {
                code: "user_quote_echo".into(),
                message: "Leading dialogue shadow detected: opening line repeats the user's input verbatim. Delete the echoed user line and open directly with the NPC's own reaction or action.".into(),
            });
        }
    }

    // 5) Footer order check
    let hud_re = Regex::with_flags(r"<statusdata>", "i").expect("re");
    let hud_idx = hud_re.find(draft_text).map(|m| m.start());
    let card_date_re = Regex::new(r"^\s*\[\s*\d{2}/\d{2}\b[^\n]*\]").expect("re");
    let card_cg_re = Regex::new(r"^\s*(?:◈CG\b|<hy-status\b)").expect("re");
    let card_status_idx =
        find_first_card_status_byte_offset(draft_text, &card_date_re, &card_cg_re);
    if let (Some(h), Some(c)) = (hud_idx, card_status_idx) {
        if c < h {
            issues.push(DraftAuditIssue {
                code: "footer_order_violation".into(),
                message: "Footer order violation: Character-Card Status Line appeared before <statusdata>. Always output Prose -> <statusdata> -> Card Status Line -> External Memory Packet (HAYAKU / ARAYA).".into(),
            });
        }
    }

    // 6) Foreign language leaks
    let lang_leaks = detect_foreign_language_leaks_in_korean_prose(
        &visible_draft,
        opts.user_text,
        "",
        opts.persona_name,
        &[],
    );
    if !lang_leaks.cjk_leaks.is_empty() {
        issues.push(DraftAuditIssue {
            code: "cjk_language_leak".into(),
            message: format!(
                "Stray Chinese/Hanzi or Japanese kana leaked into Korean prose ({}). Replace every leaked foreign character with natural pure Korean.",
                lang_leaks.cjk_leaks.into_iter().take(4).collect::<Vec<_>>().join(", ")
            ),
        });
    }
    if !lang_leaks.english_leaks.is_empty() {
        issues.push(DraftAuditIssue {
            code: "english_language_leak".into(),
            message: format!(
                "Stray English words leaked into Korean prose ({}). Replace every leaked foreign word with natural pure Korean.",
                lang_leaks.english_leaks.into_iter().take(6).collect::<Vec<_>>().join(", ")
            ),
        });
    }

    // 7) Registered asset name validation (every mode) + intimate SFW fallback & group guards
    let img_cmds = extract_draft_image_asset_names(&visible_draft);
    if !img_cmds.is_empty() {
        let mut invalid_details = Vec::new();
        let ext_re = Regex::with_flags(MEDIA_EXT_PATTERN, "i").expect("re");
        let ws2_re = Regex::new(r"\s{2,}").expect("re");
        let ws_re = Regex::new(r"\s+").expect("re");

        if let Some(reg_list) = opts.registered_assets.filter(|a| !a.is_empty()) {
            let mut registered_canonical: BTreeMap<String, String> = BTreeMap::new();
            for raw_name in reg_list {
                let name = raw_name.trim();
                if name.is_empty() {
                    continue;
                }
                let lower = name.to_lowercase();
                let no_ext = regex_replace_all(&ext_re, &lower, "");
                registered_canonical
                    .entry(name.to_string())
                    .or_insert_with(|| name.to_string());
                registered_canonical
                    .entry(lower)
                    .or_insert_with(|| name.to_string());
                if !no_ext.is_empty() {
                    registered_canonical
                        .entry(no_ext)
                        .or_insert_with(|| name.to_string());
                }
            }
            for cmd in &img_cmds {
                let lower = cmd.to_lowercase();
                let no_ext = regex_replace_all(&ext_re, &lower, "");
                let exact_hit = registered_canonical
                    .get(cmd)
                    .or_else(|| registered_canonical.get(&lower))
                    .or_else(|| registered_canonical.get(&no_ext));
                if exact_hit.is_none() {
                    let suggested = lookup_asset_token_with_fallback(cmd, |k| {
                        registered_canonical.get(k).cloned()
                    });
                    if !suggested.is_empty() {
                        invalid_details.push(format!("\"{cmd}\" -> \"{suggested}\""));
                    } else {
                        invalid_details.push(format!("\"{cmd}\""));
                    }
                }
            }
        } else {
            for cmd in &img_cmds {
                if ws2_re.find(cmd).is_some() {
                    let clean = regex_replace_all(&ws_re, cmd, " ").trim().to_string();
                    invalid_details.push(format!("\"{cmd}\" -> \"{clean}\""));
                }
            }
        }

        if !invalid_details.is_empty() {
            issues.push(DraftAuditIssue {
                code: "asset_invalid_tag".into(),
                message: format!(
                    "Image tag(s) did not match exact registered asset names or contained malformed double spaces ({}). Copy exact registered asset filenames verbatim without adding stage numbers to single-entry keywords or inserting double spaces.",
                    invalid_details.into_iter().take(4).collect::<Vec<_>>().join("; ")
                ),
            });
        }

        if opts.intimate_asset_mode {
            let active_sex_re = Regex::with_flags(
                r"(?:삽입|질내|질\s*안|질구|애널|후배위|기승위|정상위|대면좌위|입위|수면간|윤간|난교|쓰리썸|쓰리섬|포썸|그룹\s*(?:성교|섹스|플레이)|다인\s*(?:성교|섹스|플레이)|단체\s*(?:성교|섹스|플레이)|하렘\s*(?:성교|섹스|플레이)|양구멍|동시\s*삽입|앞뒤로\s*(?:찔|박|삽입|물고|채우)|이라마치오|아라마치오|딥쓰롯|구강성교|펠라|커닐링구스|파이즈리|수음|핸드잡|풋잡|자위|딜도|바이브|진동기|애널비즈|스팽킹|유두|가슴.{0,8}(?:주무|만지|움켜|빨|쓰다듬|애무)|손가락.{0,8}(?:넣|찔|문질|자극)|허리를\s*(?:밀|움직|흔들|쳐올)|사정|절정|정액|자지|보지|성기|애무|blowjob|fellatio|handjob|footjob|paizuri|cunnilingus|penetration|cowgirl|doggy|missionary|analsex|fingering|dildo|vibrator|analbeads|spanking|masturbat|tribadism|gangbang|threesome|foursome|group\s*sex|orgy|spitroast|double\s*penetration|mfm|ffm|mmf|fmm|fmf|fff|mmff|harem\s*sex|deepthroat|irrumatio|(?:3|4|5)\s*[pP]\b|sleepsex|breast[\s_-]?caress|ejaculat|orgasm|thrusting|乱交|輪姦|グループセックス|二穴同時)",
                "i",
            )
            .expect("re");
            if active_sex_re.find(&visible_draft).is_some() {
                let nsfw_tag_re = Regex::with_flags(
                    r"(?:sex|cowgirl|missionary|doggy|standing[\s_.-]?sex|spooning|mating|fullnelson|blowjob|fellatio|handjob|footjob|cunnilingus|fingering|paizuri|irrumatio|deepthroat|69position|kiss|breast[\s_.-]?(?:grab|caress|fondl|play|suck)|nipple|vibrator|dildo|anal|spanking|straddle|suspended|masturbation|gangbang|sleepsex|pregnant|(?:^|[\s_.-])p[mdc]_[1-4](?:$|[\s_.-])|\.cum\b|aftercum|bukkake|tribadism|creampie|group[\s_.-]?(?:sex|play|fuck|oral|blowjob|cum|bukkake|creampie|action|scene)|double[\s_.-]?(?:penetration|blowjob|fellatio|handjob|paizuri|oral|vaginal|anal|sex)|threesome|3some|foursome|4some|orgy|spitroast|harem|sandwich|trio|(?:^|[\s_.-])(?:group|mfm|ffm|mmf|fmm|fmf|fff|mmff|3p|4p|5p|dp)(?:$|[\s_.-]|[1-4]))",
                    "i",
                )
                .expect("re");
                let has_nsfw_tag = img_cmds.iter().any(|cmd| nsfw_tag_re.find(cmd).is_some());
                if !has_nsfw_tag {
                    issues.push(DraftAuditIssue {
                        code: "intimate_asset_sfw_fallback".into(),
                        message: format!(
                            "Active sexual beat used only generic SFW expression or idle tags ({}). Replace them with exact matching NSFW act/position/stage/climax asset tags registered in the active character card or lorebook protocol (obeying its authorized NSFW outfit/segment mapping, exact spelling, progression numbers or climax suffixes, and file extensions).",
                            img_cmds.iter().take(4).cloned().collect::<Vec<_>>().join(", ")
                        ),
                    });
                }

                let group_sex_prose_re = Regex::with_flags(
                    r"(?:쓰리썸|쓰리섬|포썸|윤간|난교|그룹\s*(?:성교|섹스|플레이)|다인\s*(?:성교|섹스|플레이)|단체\s*(?:성교|섹스|플레이)|하렘\s*(?:성교|섹스|플레이)|양구멍|이혈|동시\s*삽입|앞뒤로\s*(?:찔|박|삽입|밀어\s*넣|물고|채우)|번갈아\s*(?:삽입|박|찔)|(?:두|세|네)\s*명(?:이|과)\s*(?:동시에|함께|번갈아|양쪽에서|앞뒤에서).{0,18}(?:삽입|애무|빨|박|흔들|성교|섹스|정사)|(?:3|4|5)\s*[pP]\b|\b(?:threesome|foursome|group\s*sex|gangbang|orgy|spitroast(?:ing|ed)?|double\s*penetration|mfm|ffm|mmf|fmm|fmf|fff|mmff|3some|4some|harem\s*sex|sandwich\s*sex|two\s+cocks?\s+at\s+once|both\s+holes\s+(?:filled|penetrated))\b|乱交|輪姦|グループセックス|ハーレムセックス|二穴同時|前後から(?:突|挿|貫))",
                    "i",
                )
                .expect("re");
                if group_sex_prose_re.find(&visible_draft).is_some() {
                    let group_asset_tag_re = Regex::with_flags(
                        r"(?:group[\s_.-]?(?:sex|play|fuck|oral|blowjob|cum|bukkake|creampie|action|scene)|double[\s_.-]?(?:penetration|blowjob|fellatio|handjob|paizuri|oral|vaginal|anal|sex)|gangbang|threesome|3some|foursome|4some|orgy|spitroast|harem|sandwich|trio|(?:^|[\s_.-])(?:group|mfm|ffm|mmf|fmm|fmf|fff|mmff|3p|4p|5p|dp)(?:$|[\s_.-]|[1-4]))",
                        "i",
                    )
                    .expect("re");
                    if let Some(reg_list) = opts.registered_assets.filter(|a| !a.is_empty()) {
                        let registered_group_assets: Vec<&str> = reg_list
                            .iter()
                            .map(|s| s.trim())
                            .filter(|s| !s.is_empty() && group_asset_tag_re.find(s).is_some())
                            .collect();
                        if !registered_group_assets.is_empty()
                            && !img_cmds
                                .iter()
                                .any(|cmd| group_asset_tag_re.find(cmd).is_some())
                        {
                            issues.push(DraftAuditIssue {
                                code: "intimate_asset_group_mismatch".into(),
                                message: format!(
                                    "Active group/multi-participant sexual beat used only 1-on-1 or non-group asset tags ({}), even though the active card/lorebook registers group-sex assets (e.g., {}). Replace them with the exact matching registered group/multi-partner NSFW asset tag(s).",
                                    img_cmds.iter().take(4).cloned().collect::<Vec<_>>().join(", "),
                                    registered_group_assets.into_iter().take(6).collect::<Vec<_>>().join(", ")
                                ),
                            });
                        }
                    }
                }
            }
        }
    }

    // 8) Mouth-occupied fluent speech causality check (irrumatio / deep oral / gag / lip-locked kiss)
    {
        let para_sep_re = Regex::new(r"\r?\n\s*\r?\n").expect("re");
        let kiss_obs_re = Regex::with_flags(
            r#"(?:입술(?:을|이)\s*(?:[^\s.!?"“”']+\s+){0,2}(?:겹친\s*채|맞댄\s*채|포갠\s*채|삼키며|탐하며|붙인\s*채)|혀(?:를|가)\s*(?:[^\s.!?"“”']+\s+){0,2}(?:섞으며|얽히며|밀어\s*넣으며|휘저으며|탐하며)|키스(?:를\s*(?:[^\s.!?"“”']+\s+){0,2}나누며|하는\s*동안|한\s*채|하며\s*입술을)|입맞춤(?:을\s*(?:[^\s.!?"“”']+\s+){0,2}나누며|하는\s*동안|한\s*채)|\b(?:lips\s+(?:still\s+)?(?:locked|pressed\s+together|sealed)|tongues?\s+(?:tangled|entwined|sliding\s+inside)|mid[- ]?kiss|while\s+kissing|kissing\s+(?:her|him|them)\s+deeply)\b|唇を(?:重ねたまま|塞いだまま|合わせたまま)|舌を(?:絡めながら|絡ませたまま|押し込みながら)|キス(?:しながら|したまま))"#,
            "i",
        )
        .expect("re");
        let deep_oral_obs_re = Regex::with_flags(
            r#"(?:이라마치오|아라마치오|딥쓰롯|목구멍(?:까지|\s*안쪽(?:까지|으로)?|\s*깊숙이|을|에|으로)?\s*(?:[^\s.!?"“”']+\s+){0,2}(?:찔|박|밀어|채우|처박|쑤셔|관통)|입\s*안(?:을|에|으로)?\s*(?:[^\s.!?"“”']+\s+){0,2}(?:밀어\s*넣|처박|쑤셔|채우|물고|머금고|삼킨\s*채)|성기(?:를|가)\s*(?:[^\s.!?"“”']+\s+){0,2}(?:입|목구멍)|재갈(?:을|이)\s*(?:물|채)|입을\s*(?:틀어막|손으로\s*막)|\b(?:irrumatio|deepthroat(?:ing|ed)?|throat[- ]?fuck(?:ing|ed)?|rammed\s+(?:down|into)\s+(?:her|his|their)\s+throat|mouth\s+(?:stuffed|filled|gagged|occupied)\s+(?:with|by)|gagged\s+(?:with|by)|hand\s+clamped\s+over\s+(?:her|his|their)\s+mouth)\b|イラマチオ|ディープスロート|喉奥(?:まで|に|を)(?:突|押し込|貫)|口(?:の中|を)(?:塞|いっぱいに|含んだまま|咥えたまま)|猿轡)"#,
            "i",
        )
        .expect("re");
        let oral_release_re = Regex::with_flags(
            r"(?:입술(?:을|이)\s*(?:떼|떨어|풀|거두)|입에서\s*(?:빼|빠져|거두|뽑|놓)|목구멍에서\s*(?:빼|빠져|뽑)|재갈(?:을|이)\s*(?:풀|빼|벗)|손(?:을|이)\s*(?:떼|거두|치우|풀)|고개를\s*(?:돌려|젖혀|빼)|몸을\s*(?:물리|떼)|\b(?:pulled\s+(?:out|back|away)|broke\s+(?:the\s+)?kiss|parted\s+(?:their|her|his)\s+lips|released\s+(?:her|his|their)\s+(?:mouth|jaw|lips)|removed\s+the\s+gag|slipped\s+out\s+of\s+(?:her|his|their)\s+mouth|withdrew)\b|唇を(?:離|はな|解)|口から(?:抜|引き抜|離)|猿轡を(?:外|解)|手を(?:離|退け))",
            "i",
        )
        .expect("re");
        let muffled_re = Regex::with_flags(
            r"(?:으읍|으극|으으|우욱|흐읍|흐극|응읍|커흑|쿨럭|끅|음음|으응|아읍|흐응|응으|으븝|우읍|흡|됴|듀|셰|키슈|하랑|\b(?:mm+p?h|ghk|urk|hngh|nngh|mngh|gack)\b|んっ|んむ|うぐ|むぐ|ふぐ|げほ|んぶ|んふ)",
            "i",
        )
        .expect("re");
        let quote_re = Regex::new(r#"(?:["“]([^"”\n]{2,160})["”]|[「『]([^」』\n]{2,160})[」』])"#)
            .expect("re");

        let mut suspect_quotes: Vec<String> = Vec::new();
        let mut saw_deep_oral = false;
        let mut saw_kiss = false;

        for para in split_with_regex(&para_sep_re, &visible_draft) {
            let kiss_m = kiss_obs_re.find(para);
            let deep_m = deep_oral_obs_re.find(para);
            let obs_start = match (kiss_m, deep_m) {
                (Some(km), Some(dm)) => {
                    if dm.start() <= km.start() {
                        saw_deep_oral = true;
                        dm.end()
                    } else {
                        saw_kiss = true;
                        km.end()
                    }
                }
                (None, Some(dm)) => {
                    saw_deep_oral = true;
                    dm.end()
                }
                (Some(km), None) => {
                    saw_kiss = true;
                    km.end()
                }
                (None, None) => continue,
            };

            let mut capped_end = (obs_start + 260).min(para.len());
            while capped_end > obs_start && !para.is_char_boundary(capped_end) {
                capped_end -= 1;
            }
            let window_end = oral_release_re
                .find(&para[obs_start..])
                .map(|rm| (obs_start + rm.start()).min(capped_end))
                .unwrap_or(capped_end);
            let window = &para[obs_start..window_end];

            for qm in quote_re.find_iter(window) {
                let q = qm
                    .group(1)
                    .or_else(|| qm.group(2))
                    .map(|r| window[r].trim())
                    .unwrap_or("");
                if q.is_empty() || muffled_re.find(q).is_some() {
                    continue;
                }
                let has_cjk_or_hangul = q.chars().any(|c| {
                    ('\u{AC00}'..='\u{D7A3}').contains(&c)
                        || ('\u{3040}'..='\u{30FF}').contains(&c)
                        || ('\u{4E00}'..='\u{9FFF}').contains(&c)
                });
                let core_chars = q
                    .chars()
                    .filter(|c| {
                        ('\u{AC00}'..='\u{D7A3}').contains(c)
                            || ('\u{3040}'..='\u{30FF}').contains(c)
                            || ('\u{4E00}'..='\u{9FFF}').contains(c)
                            || c.is_ascii_alphabetic()
                    })
                    .count();
                let break_count = q
                    .chars()
                    .filter(|&c| matches!(c, '…' | ',' | '—' | '-'))
                    .count();

                if has_cjk_or_hangul {
                    if core_chars < 6 {
                        continue;
                    }
                } else {
                    let ascii_words = q.split_whitespace().count();
                    if core_chars < 12 || ascii_words < 3 {
                        continue;
                    }
                }
                if core_chars <= 10 && break_count >= 2 {
                    continue;
                }

                suspect_quotes.push(format!("\"{}\"", truncate_chars(q, 36)));
                if suspect_quotes.len() >= 2 {
                    break;
                }
            }
            if suspect_quotes.len() >= 2 {
                break;
            }
        }

        if !suspect_quotes.is_empty() {
            let mode_note = match (saw_deep_oral, saw_kiss) {
                (true, _) => "During deep oral / irrumatio / gag obstruction, zero crisp words are physically possible from the obstructed mouth — emit only choked/gagging/muffled sounds until an explicit withdrawal or release beat restores airflow.",
                (false, true) => "During a lip-locked kiss, neither speaker can utter crisp fluent sentences — either show an explicit lip-separation beat first, or collapse the obstructed speech into slurred/muffled fragments.",
                (false, false) => "",
            };
            issues.push(DraftAuditIssue {
                code: "mouth_occupied_fluent_speech".into(),
                message: format!(
                    "Physically impossible fluent dialogue while mouth/lips/throat are occupied ({}). {mode_note} Keep any clearly unobstructed partner line intact.",
                    suspect_quotes.join("; ")
                ),
            });
        }
    }

    // 8b) Smooth, calm, uninterrupted spoken dialogue during active thrusting
    {
        let sexual_context_re = Regex::with_flags(
            r"(?:삽입|관통|추삽|허리짓|피스톤|박아|처박|쑤셔|질\s*안|질내|보지|자지|귀두|성기|자궁|애액|정액|사정|전라|나체|알몸|후배위|뒤치기|정상위|기승위|측위|대면좌위|신음|교성|쾌감|절정|질\s*벽|내벽|안쪽\s*벽|\b(?:penetrat(?:ion|ing|ed)|thrust(?:ing|s)?\s+(?:into|inside)|cock|pussy|vagina|cum|ejaculat(?:ion|ed|ing)|orgasm|moan(?:ing|ed)?|doggystyle|missionary|cowgirl|naked|nude)\b|挿入|ピストン|膣|精液|射精|絶頂|喘ぎ|正常位|後背位)",
            "i",
        )
        .expect("re");
        let has_sexual_context = opts.intimate_asset_mode
            || sexual_context_re.find(opts.user_text).is_some()
            || sexual_context_re.find(opts.prev_assistant_text).is_some()
            || sexual_context_re.find(&visible_draft).is_some();

        if has_sexual_context {
            let active_thrust_re = Regex::with_flags(
                r#"(?:허리(?:를|가)\s*(?:[^\s.!?"“”']+\s+){0,3}(?:움직이|흔들|부딪|처박|박아|짓누르|밀어\s*넣|퍼부|격렬)|허리\s*움직임|허리짓|추삽|피스톤|(?:안쪽|질\s*안|보지|자궁|항문|뒤)(?:을|를|에|으로|까지)?\s*(?:[^\s.!?"“”']+\s+){0,2}(?:찌르|찔러|박아|처박|쑤시|쑤셔|관통|파고들|부딪히|밀어\s*넣|쳐올리)|깊숙이\s*(?:찌르|찔러|박아|처박|밀어\s*넣|쳐올리)|\b(?:thrust(?:ing|s)?\s+(?:in(?:to|side)?|deep|hard|faster|again|steadily)|pounding\s+(?:in(?:to)?|her|him)|driving\s+(?:into|deep(?:er)?\s+into)|pumping\s+(?:into|in\s+and\s+out)|slamming\s+(?:into|his\s+hips))\b|腰を(?:動かし|振|打ち付け|叩きつけ|押し付け)|ピストン|奥(?:を|まで|に)(?:突い|突き|貫|押し込))"#,
                "i",
            )
            .expect("re");
            let thrust_stop_re = Regex::with_flags(
                r"(?:움직임(?:이|을)\s*(?:멈췄|멈추|멎었|멎고|거두)|허리(?:를|가)\s*(?:멈췄|멈추|멎었)|(?:안에서|몸에서|질에서)\s*(?:빼냈|빠져나왔|뽑아냈)|물러났|물러섰|몸을\s*떼|\b(?:stopped\s+(?:moving|thrusting)|stilled\s+inside|pulled\s+out|slipped\s+out|withdrew\s+from)\b|動きを止め|腰を止め|引き抜い|抜け落ち)",
                "i",
            )
            .expect("re");
            let para_sep_re = Regex::new(r"\r?\n\s*\r?\n").expect("re");
            let quote_re =
                Regex::new(r#"(?:["“]([^"”\n]{2,200})["”]|[「『]([^」』\n]{2,200})[」』])"#)
                    .expect("re");
            let vocal_cue_re = Regex::with_flags(
                r"(?:으으+음|으으+응|으응|으읍|흐읍|흐읏|하읏|아읏|응읏|으읏|으윽|으극|크윽|커억|으으+(?:$|[^가-힣])|아앙|하앙|흐앙|아악|으악|아흐|하아|흐아|하앗|아앗|아아+|으긋|끄응|흐윽|으흑|허억|흐으|아으|하으|(?:^|[^가-힣])(?:읏|앗|흑|흣|헉|윽|악|큿|으(?=[….\-—!,]))(?:$|[^가-힣])|\b(?:ah+|aah+|hah+|ngh+|mgh+|mm+h?|uh+|oh+|ugh+|nngh+|ghk|hngh|ghh+|urgh+|argh+|kgh+|grh+|hn+gh?)\b|あっ|あぁ|んっ|んぁ|はぁ|はっ|ひっ|くっ|うっ|ふぁ|やっ|いっ|ぁっ|ぐっ|ぎっ|あがっ|うぅ)",
                "i",
            )
            .expect("re");
            let stutter_re = Regex::new(
                r"(?:([가-힣])[,.…\s-]{1,3}\1|\b([A-Za-z]{1,3})[-—]\2|([ぁ-んァ-ヶ])[、。…っ\s-]{1,2}\3|っ[、。…!！])",
            )
            .expect("re");
            let breath_break_re = Regex::new(r"(?:…|\.{2,}|—|--)").expect("re");

            let mut in_active_thrust = active_thrust_re.find(opts.user_text).is_some()
                && thrust_stop_re.find(opts.user_text).is_none();
            let mut active_spans: Vec<&str> = Vec::new();

            for para in split_with_regex(&para_sep_re, &visible_draft) {
                let mut pos = 0usize;
                while pos < para.len() {
                    if in_active_thrust {
                        if let Some(stop_m) = thrust_stop_re.find(&para[pos..]) {
                            if stop_m.start() > 0 {
                                active_spans.push(&para[pos..pos + stop_m.start()]);
                            }
                            pos += stop_m.end();
                            in_active_thrust = false;
                        } else {
                            active_spans.push(&para[pos..]);
                            break;
                        }
                    } else if let Some(start_m) = active_thrust_re.find(&para[pos..]) {
                        pos += start_m.end();
                        in_active_thrust = true;
                    } else {
                        break;
                    }
                }
            }

            let mut substantive_quotes = 0usize;
            let mut fractured_dialogue_quotes = 0usize;
            let mut smooth_quotes: Vec<String> = Vec::new();
            let mut max_smooth_is_long = false;

            for span in active_spans {
                for qm in quote_re.find_iter(span) {
                    let q = qm
                        .group(1)
                        .or_else(|| qm.group(2))
                        .map(|r| span[r].trim())
                        .unwrap_or("");
                    if q.is_empty() || q.contains([':', '{', '}', '[', ']']) {
                        continue;
                    }
                    let has_cjk_or_hangul = q.chars().any(|c| {
                        ('\u{AC00}'..='\u{D7A3}').contains(&c)
                            || ('\u{3040}'..='\u{30FF}').contains(&c)
                            || ('\u{4E00}'..='\u{9FFF}').contains(&c)
                    });
                    let count_core_chars = |s: &str| -> usize {
                        s.chars()
                            .filter(|c| {
                                ('\u{AC00}'..='\u{D7A3}').contains(c)
                                    || ('\u{3040}'..='\u{30FF}').contains(c)
                                    || ('\u{4E00}'..='\u{9FFF}').contains(c)
                                    || c.is_ascii_alphabetic()
                            })
                            .count()
                    };
                    let core_chars = count_core_chars(q);
                    let ascii_words = q.split_whitespace().count();
                    if has_cjk_or_hangul {
                        if core_chars < 6 {
                            continue;
                        }
                    } else if core_chars < 14 || ascii_words < 3 {
                        continue;
                    }

                    // Skip pure moan-only quotes (no substantive words left once vocalizations are stripped)
                    let stripped_vocal = regex_replace_all(&vocal_cue_re, q, " ");
                    let stripped_core = count_core_chars(&stripped_vocal);
                    let stripped_ascii_words = stripped_vocal
                        .split_whitespace()
                        .filter(|w| w.chars().any(|c| c.is_ascii_alphabetic()))
                        .count();
                    if has_cjk_or_hangul {
                        if stripped_core < 4 {
                            continue;
                        }
                    } else if stripped_core < 8 || stripped_ascii_words < 2 {
                        continue;
                    }

                    substantive_quotes += 1;
                    let has_vocal = vocal_cue_re.find(q).is_some();
                    let has_stutter = stutter_re.find(q).is_some();
                    let has_breath_break = breath_break_re.find(q).is_some();

                    if has_vocal || has_stutter {
                        fractured_dialogue_quotes += 1;
                    } else if !has_breath_break {
                        if (has_cjk_or_hangul && core_chars >= 18)
                            || (!has_cjk_or_hangul && ascii_words >= 7)
                        {
                            max_smooth_is_long = true;
                        }
                        if smooth_quotes.len() < 3 {
                            smooth_quotes.push(format!("\"{}\"", truncate_chars(q, 36)));
                        }
                    }
                }
            }

            let trigger = if opts.is_rp_mode {
                smooth_quotes.len() >= 2
                    || max_smooth_is_long
                    || (substantive_quotes >= 2 && fractured_dialogue_quotes == 0)
            } else {
                fractured_dialogue_quotes == 0
                    && (smooth_quotes.len() >= 2 || max_smooth_is_long || substantive_quotes >= 2)
            };

            if trigger {
                let sample = if smooth_quotes.is_empty() {
                    "calm/ellipsis-only mid-thrust lines with zero hitches or vocalizations"
                        .to_string()
                } else {
                    smooth_quotes.join("; ")
                };
                issues.push(DraftAuditIssue {
                    code: "mid_thrust_smooth_dialogue".into(),
                    message: format!(
                        "Smooth, calm, uninterrupted spoken dialogue during active thrusting ({sample}). Break INSIDE the receiving speaker's mid-thrust sentences themselves with thrust-jarred hitches, stuttered syllables, gasps, pain winces, whimpers, or moans (use hard strained/pain cues like \"윽/으윽/크윽\" for resistance/pain, or breathy cues like \"하아/흐읏\" when arousal/stimulation is present — never stamping one stock erotic moan into resistance or non-pleasure beats); emitting a standalone moan line elsewhere does NOT excuse smooth mid-thrust sentences. Keep any clearly un-thrusted/non-receiving speaker's lines intact."
                    ),
                });
            }

            // 8c) Erotic/pleasure-coded moans injected into non-penetration resistance, straining, or post-disengagement beats
            let active_stim_re = Regex::with_flags(
                r#"(?:허리(?:를|가)\s*(?:[^\s.!?"“”']+\s+){0,3}(?:움직이|흔들|부딪|처박|박아|짓누르|밀어\s*넣|퍼부|격렬)|허리\s*움직임|허리짓|추삽|피스톤|(?:안쪽|질\s*안|보지|자궁|항문|클리|유두|젖꼭지|가슴)(?:을|를|에|으로|까지)?\s*(?:[^\s.!?"“”']+\s+){0,2}(?:찌르|찔러|박아|처박|쑤시|쑤셔|관통|파고들|부딪히|밀어\s*넣|쳐올리|애무|주무르|주물|핥|빨|만지|문지|비비|자극)|깊숙이\s*(?:찌르|찔러|박아|처박|밀어\s*넣|쳐올리)|손가락(?:을|이)\s*(?:[^\s.!?"“”']+\s+){0,2}(?:넣|파고들|휘저)|혀(?:를|가)\s*(?:[^\s.!?"“”']+\s+){0,2}(?:파고들|핥|문지|감)|오르가즘|절정|가버|\b(?:thrust(?:ing|s)?\s+(?:in(?:to|side)?|deep|hard|faster|again)|pounding\s+(?:in(?:to)?|her|him)|driving\s+(?:into|deep)|penetrat(?:ing|ed)|finger(?:ing|ed)|lick(?:ing|ed)|suck(?:ing|ed)|fondl(?:ing|ed)|grop(?:ing|ed)|orgasm|climax)\b|腰を(?:動かし|振|打ち付け)|ピストン|挿入|愛撫|舐め|絶頂)"#,
                "i",
            )
            .expect("re");
            let stim_stop_re = Regex::with_flags(
                r"(?:움직임(?:이|을)\s*(?:멈췄|멈추|멎었|거두)|허리(?:를|가)\s*(?:멈췄|멈추|멎었)|(?:안에서|몸에서|질에서)\s*(?:빼냈|빠져나왔|뽑아냈)|몸을\s*(?:빼|떼|물리|일으키)|기어\s*(?:나와|나가|가)|떨어져|벗어났|물러났|물러섰|\b(?:stopped\s+(?:moving|thrusting)|pulled\s+out|pulled\s+away|crawled\s+away|withdrew|broke\s+free)\b|動きを止め|腰を止め|引き抜い|抜け落ち|離れ)",
                "i",
            )
            .expect("re");
            let strict_erotic_moan_re = Regex::with_flags(
                r"(?:하읏|아읏|흐읏|응읏|으읏|아앙|하앙|흐앙|하앗|아앗|흐응|あんっ|はぁっ|ふぁっ)",
                "i",
            )
            .expect("re");
            let soft_erotic_moan_re = Regex::with_flags(
                r"(?:(?:^|[^가-힣])(?:읏|흐으+)(?:$|[^가-힣])|\b(?:aah+|mm+h+|ooh+)\b)",
                "i",
            )
            .expect("re");
            let resistance_cue_re = Regex::with_flags(
                r"(?:놔|놓아|놓으라고|치워|비켜|꺼져|나가|오지\s*마|다가오지|손\s*떼|하지\s*마|그만|안\s*돼|싫어|건드리지\s*마|버티|밀어|밀쳐|힘을\s*주|발버둥|몸부림|저항|뿌리치|비틀|움켜쥐|붙잡|억누르|짓누르|벌리|오므리|막아|걷어차|\b(?:let\s+go|get\s+off|get\s+out|back\s+off|don't\s+touch|stop\s+it|push(?:ed|ing)?\s+(?:him|her|back|away)|shov(?:ed|ing)|struggl(?:ed|ing)|resist(?:ed|ing)|pr(?:y|ied|ying)|brac(?:ed|ing)|wrestl(?:ed|ing)|thrash(?:ed|ing)|pin(?:ned|ning)\s+down|spread(?:ing)?\s+(?:her|his|their)\s+legs)\b|離して|触るな|近づくな|出てい|やめろ|やめて|どいて|抵抗|振り払|押し返|暴れ|踏ん張|押さえつけ|脚を開)",
                "i",
            )
            .expect("re");

            let mut in_active_stim = active_stim_re.find(opts.user_text).is_some()
                && stim_stop_re.find(opts.user_text).is_none();
            let user_has_resistance = resistance_cue_re.find(opts.user_text).is_some();
            let mut non_stim_spans: Vec<(&str, &str)> = Vec::new();

            for para in split_with_regex(&para_sep_re, &visible_draft) {
                let mut pos = 0usize;
                while pos < para.len() {
                    if in_active_stim {
                        if let Some(stop_m) = stim_stop_re.find(&para[pos..]) {
                            pos += stop_m.end();
                            in_active_stim = false;
                        } else {
                            break;
                        }
                    } else if let Some(start_m) = active_stim_re.find(&para[pos..]) {
                        if start_m.start() > 0 {
                            non_stim_spans.push((&para[pos..pos + start_m.start()], para));
                        }
                        pos += start_m.end();
                        in_active_stim = true;
                    } else {
                        non_stim_spans.push((&para[pos..], para));
                        break;
                    }
                }
            }

            let mut mismatched_quotes: Vec<String> = Vec::new();
            for (span, para) in non_stim_spans {
                let ctx_resistance = user_has_resistance || resistance_cue_re.find(para).is_some();
                for qm in quote_re.find_iter(span) {
                    let q = qm
                        .group(1)
                        .or_else(|| qm.group(2))
                        .map(|r| span[r].trim())
                        .unwrap_or("");
                    if q.is_empty() || q.contains([':', '{', '}', '[', ']']) {
                        continue;
                    }
                    let is_strict = strict_erotic_moan_re.find(q).is_some();
                    let is_soft_mismatch = !is_strict
                        && soft_erotic_moan_re.find(q).is_some()
                        && (ctx_resistance || resistance_cue_re.find(q).is_some());
                    if is_strict || is_soft_mismatch {
                        mismatched_quotes.push(format!("\"{}\"", truncate_chars(q, 36)));
                        if mismatched_quotes.len() >= 3 {
                            break;
                        }
                    }
                }
                if mismatched_quotes.len() >= 3 {
                    break;
                }
            }

            if !mismatched_quotes.is_empty() {
                issues.push(DraftAuditIssue {
                    code: "resistance_erotic_moan_mismatch".into(),
                    message: format!(
                        "Erotic/pleasure-coded moan detected during non-penetration physical struggle, resistance, or post-disengagement ({}). In resistance, straining, bracing, or angry refusal beats without active sensual stimulation, NEVER insert pleasure moans (e.g., \"하읏\", \"읏\", \"아앙\") — replace them with hard, strained effort/pain cues (e.g., \"윽\", \"으윽\", \"으…\", \"크윽\", \"악\") or harsh breath-broken refusal matching physical exertion.",
                        mismatched_quotes.join("; ")
                    ),
                });
            }
        }
    }

    // 9) Unprompted multi-day temporal continuity drift check
    {
        let user_timeskip_re = Regex::with_flags(
            r"(?:이틀|사흘|나흘|닷새|엿새|이레|며칠|일주일|한\s*주|한\s*달|다음\s*날|이튿날|\d+\s*(?:일|주|달|개월)\s*(?:뒤|후|지나|만에|경과)|\b(?:next\s+(?:day|morning|week)|days?\s+later|weeks?\s+later|months?\s+later|(?:two|three|four|five|several|\d+)\s+days?\s+(?:later|pass|passed))\b|(?:翌日|次の日|数日後|[2-9]日後))",
            "i",
        )
        .expect("re");
        if user_timeskip_re.find(opts.user_text).is_none() {
            let quote_strip_re =
                Regex::new(r#"["“][^"”\n]*["”]|[「『][^」』\n]*[」』]"#).expect("re");
            let narration_only = regex_replace_all(&quote_strip_re, &visible_draft, " ");
            let unprompted_multiday_re = Regex::with_flags(
                r"(?:(?:이틀|사흘|나흘|닷새|엿새|이레|며칠|[2-9]\s*일|\d{2,}\s*일)\s*(?:후|뒤(?:\s|,|\.|에)|이\s*(?:지났|지나|흘렀|흐른)|가\s*(?:지났|지나|흘렀|흐른))|\b(?:two|three|four|five|several|[2-9])\s+days?\s+(?:later|had\s+passed|passed)\b|(?:数日|[2-9]日)(?:後|が過ぎた|が経った))",
                "i",
            )
            .expect("re");
            if let Some(m) = unprompted_multiday_re.find(&narration_only) {
                let hit = normalize_spaces(&narration_only[m.start()..m.end()]);
                issues.push(DraftAuditIssue {
                    code: "temporal_continuity_drift".into(),
                    message: format!(
                        "Unprompted multi-day time leap detected in narration (\"{hit}\") without user time-skip direction. Remove the fabricated day jump, advance time strictly by actual on-page duration from the previous turn's clock, and never call same-day or few-hours-ago beats \"yesterday\" due to drifted memory timestamps."
                    ),
                });
            }
        }
    }

    // 10) Untagged rapid-fire ping-pong dialogue ("만담") check
    {
        let bare_quote_strip_re =
            Regex::new(r#"(?:"[^"\n]*"|“[^”\n]*”|「[^」\n]*」|『[^』\n]*』)"#).expect("re");
        let mut cur_run = 0usize;
        let mut max_bare_run = 0usize;
        for raw_line in visible_draft.split('\n') {
            let trimmed = raw_line.trim();
            if trimmed.is_empty() {
                continue;
            }
            let lower = trimmed.to_ascii_lowercase();
            if (lower.starts_with('<') && lower.ends_with('>'))
                || (trimmed.starts_with("{{") && trimmed.ends_with("}}"))
                || trimmed.starts_with("◈CG")
                || trimmed.starts_with("⏱️")
                || trimmed.starts_with('#')
                || trimmed.starts_with("---")
                || is_emoji_status_bracket_line(trimmed)
                || (trimmed.starts_with('[') && trimmed.ends_with(']'))
            {
                continue;
            }
            let is_bare_quote = trimmed.chars().count() <= 90
                && matches!(trimmed.chars().next(), Some('"' | '“' | '「' | '『'))
                && matches!(trimmed.chars().last(), Some('"' | '”' | '」' | '』'))
                && regex_replace_all(&bare_quote_strip_re, trimmed, "")
                    .trim()
                    .is_empty();
            if is_bare_quote {
                cur_run += 1;
                max_bare_run = max_bare_run.max(cur_run);
            } else {
                cur_run = 0;
            }
        }
        let limit = if opts.is_rp_mode { 3 } else { 4 };
        if max_bare_run >= limit {
            let rp_clause = if opts.is_rp_mode {
                " In RP mode, delete every fabricated {{user}} reply line and end cleanly after the NPC's grounded move."
            } else {
                ""
            };
            issues.push(DraftAuditIssue {
                code: "untagged_dialogue_pingpong".into(),
                message: format!(
                    "Untagged rapid-fire ping-pong dialogue detected ({max_bare_run} consecutive bare quote-only lines). Establish who is speaking clearly before or with each line and weave concrete physical action, posture, gaze, silence, or environmental beats between exchanges rather than running disembodied banter.{rp_clause}"
                ),
            });
        }
    }

    // 11) Untagged visible meta-planning / Chain-of-Thought leak check
    if is_narrative_meta_planning_response(draft_text)
        || strip_visible_reasoning_leak(draft_text) != draft_text
    {
        issues.push(DraftAuditIssue {
            code: "meta_planning_leak".into(),
            message: "Visible meta-planning preamble or untagged Chain-of-Thought checklist leaked into the draft. Strip all planning notes, checklists, and meta headers so the visible response opens directly with in-world scene prose.".into(),
        });
    }

    // 12) Narrator diagnostic psycho-translation formula check (L1)
    if let Some(formula_issue) = detect_narrator_diagnostic_formula(&visible_draft) {
        issues.push(formula_issue);
    }

    // 13) Sealed [[비밀]] / [[secret]] leak check against inline user/history context (L2)
    if let Some(secret_issue) = audit_draft_secret_knowledge_leaks(
        &visible_draft,
        &[opts.prev_assistant_text, opts.user_text],
        opts.user_text,
        opts.persona_name,
    ) {
        issues.push(secret_issue);
    }

    DraftAuditResult {
        ok: issues.is_empty(),
        issues,
    }
}

/// Detects narrator-side diagnostic psycho-translation formulas (e.g., `"그건 X라는 방어기제였다"`,
/// `"A의 언어에서 B는 C였다"`, `"in X's language, that meant..."`) outside spoken dialogue.
pub fn detect_narrator_diagnostic_formula(visible_prose: &str) -> Option<DraftAuditIssue> {
    if visible_prose.trim().is_empty() {
        return None;
    }
    let quote_re =
        Regex::new(r#""[^"\n]{1,400}"|“[^”\n]{1,400}”|「[^」\n]{1,400}」|『[^』\n]{1,400}』"#)
            .expect("re");
    let narration_only = regex_replace_all(&quote_re, visible_prose, " \"\" ");
    let patterns: [(&str, &str); 6] = [
        (
            r"(?:그건|그것은|이건|그\s*행동은|그\s*침묵은)\s+[^\n.!?]{1,44}(?:이라는|라는)\s*(?:뜻|의미|방패|방어벽|방어기제|번역|증거|신호)였",
            "",
        ),
        (
            r"[가-힣A-Za-z0-9_]{1,20}의\s*언어에서(?:는)?\s+[^\n.!?]{1,48}(?:였|이었|뜻이었|의미였)",
            "",
        ),
        (r"[^\n.!?]{2,36}(?:와|과)\s*같은\s*뜻이었", ""),
        (
            r"(?:그\s*말의\s*진짜\s*뜻|감정을\s*압축한\s*것이었|마음을\s*압축한\s*것이었|방어기제였다|번역이었다)",
            "",
        ),
        (
            r"\bin\s+[A-Z][A-Za-z'’-]{1,24}(?:'s|’s)\s+language,\s+[^\n.!?]{1,56}\bmeant\b",
            "i",
        ),
        (
            r"\bthat\s+was\s+(?:his|her|their)\s+(?:defense\s+mechanism|translation|shield|way\s+of\s+saying)\b",
            "i",
        ),
    ];
    let mut hits = Vec::new();
    for (pat, flags) in patterns {
        let re = if flags.is_empty() {
            Regex::new(pat).expect("valid diagnostic formula regex")
        } else {
            Regex::with_flags(pat, flags).expect("valid diagnostic formula regex")
        };
        for m in re.find_iter(&narration_only) {
            let snippet = normalize_spaces(&narration_only[m.start()..m.end()]);
            if !snippet.is_empty() && !hits.contains(&snippet) {
                hits.push(truncate_chars(&snippet, 48).to_string());
                if hits.len() >= 3 {
                    break;
                }
            }
        }
        if hits.len() >= 3 {
            break;
        }
    }
    if hits.is_empty() {
        return None;
    }
    Some(DraftAuditIssue {
        code: "diagnostic_formula_leak".into(),
        message: format!(
            "Narrator diagnostic psycho-translation formula detected ({}). Cut explanatory labels ('that meant X', 'in X's language...', 'defense mechanism') and show the subtext through physical action, unfinished replies, gaze, object handling, or silence.",
            hits.join("; ")
        ),
    })
}

pub(crate) fn tokenize_secret_audit_terms(text: &str) -> Vec<String> {
    let stopwords: BTreeSet<&str> = [
        "the",
        "and",
        "that",
        "this",
        "with",
        "from",
        "have",
        "has",
        "had",
        "was",
        "were",
        "secret",
        "hidden",
        "only",
        "user",
        "player",
        "character",
        "그리고",
        "하지만",
        "그러나",
        "그래서",
        "그는",
        "그녀는",
        "나는",
        "우리는",
        "이것",
        "저것",
        "그것",
        "사실",
        "사실은",
        "비밀",
        "몰래",
        "숨겨",
        "숨긴",
        "아무도",
        "모르는",
        "모른다",
        "유저만",
        "사용자만",
        "했다",
        "한다",
        "있다",
        "없다",
        "있는",
        "없는",
        "에서",
        "으로",
        "에게",
    ]
    .into_iter()
    .collect();
    let split_re = Regex::new(r"[^0-9A-Za-z가-힣]+").expect("re");
    let ko_particle_re = Regex::new(
        r"(?:으로서|으로써|에게서|에서는|에게는|에서|에게|으로|보다|까지|부터|처럼|밖에|마저|조차|과|와|은|는|이|가|을|를|의|에|도|만|로)$",
    )
    .expect("re");

    let mut out = Vec::new();
    for tok in split_with_regex(&split_re, &text.to_lowercase()) {
        let trimmed = tok.trim();
        if trimmed.is_empty() {
            continue;
        }
        let stem = regex_replace_all(&ko_particle_re, trimmed, "");
        let candidate = if stem.chars().count() >= 2 {
            stem.as_str()
        } else {
            trimmed
        };
        let char_len = candidate.chars().count();
        if !(2..=28).contains(&char_len) || stopwords.contains(candidate) {
            continue;
        }
        let cand_str = candidate.to_string();
        if !out.contains(&cand_str) {
            out.push(cand_str);
            if out.len() >= 16 {
                break;
            }
        }
    }
    out
}

/// Audits `visible_draft` against unrevealed `[[비밀 ...]]...[[/비밀]]` (`[[secret ...]]...[[/secret]]`)
/// blocks found in `secret_sources` (unless subsequently unlocked by `[[공개 ...]]` / `[[reveal ...]]`
/// or explicitly spoken on-page in `current_user_text`).
pub fn audit_draft_secret_knowledge_leaks(
    visible_draft: &str,
    secret_sources: &[&str],
    current_user_text: &str,
    persona_name: &str,
) -> Option<DraftAuditIssue> {
    if visible_draft.trim().is_empty() || secret_sources.is_empty() {
        return None;
    }
    let has_markup = secret_sources
        .iter()
        .any(|s| s.contains("[[비밀") || s.to_ascii_lowercase().contains("[[secret"));
    if !has_markup {
        return None;
    }

    let secret_re = Regex::with_flags(
        r"\[\[(?:비밀|secret)([^\]]*)\]\]([\s\S]*?)\[\[/\s*(?:비밀|secret)\s*\]\]",
        "i",
    )
    .expect("re");
    let reveal_re = Regex::with_flags(r"\[\[(?:공개|reveal)\s+([^\]]+)\]\]", "i").expect("re");
    let attr_re = Regex::with_flags(
        r#"([A-Za-z가-힣_]+)\s*=\s*(?:"([^"]+)"|'([^']+)'|([^\s\]]+))"#,
        "i",
    )
    .expect("re");

    struct ParsedSecret {
        id: String,
        is_public: bool,
        tokens: Vec<String>,
        revealed: bool,
    }

    let mut secrets: Vec<ParsedSecret> = Vec::new();
    let mut reveals: Vec<String> = Vec::new();
    let persona_low = persona_name.trim().to_lowercase();

    for src in secret_sources {
        if src.is_empty() {
            continue;
        }
        for m in secret_re.find_iter(src) {
            let attrs_raw = m.group(1).map_or("", |r| src[r].trim());
            let body_raw = m.group(2).map_or("", |r| src[r].trim());
            if body_raw.is_empty() {
                continue;
            }
            let mut id = String::new();
            let mut knowers = String::new();
            for am in attr_re.find_iter(attrs_raw) {
                let k = am.group(1).map_or("", |r| &attrs_raw[r]).to_lowercase();
                let v = [2, 3, 4]
                    .into_iter()
                    .find_map(|g| am.group(g).map(|r| attrs_raw[r].trim()))
                    .unwrap_or("");
                if matches!(k.as_str(), "id" | "key" | "name" | "제목") {
                    id = v.to_lowercase();
                } else if matches!(
                    k.as_str(),
                    "knowers" | "knower" | "viewer" | "누구" | "공개대상"
                ) {
                    knowers = v.to_lowercase();
                }
            }
            let is_public = !knowers.is_empty()
                && (knowers.contains("all")
                    || knowers.contains("public")
                    || knowers.contains("모두")
                    || knowers.contains("전체"));
            let _ = &persona_low;
            let tokens = tokenize_secret_audit_terms(body_raw);
            if tokens.len() >= 2 {
                secrets.push(ParsedSecret {
                    id,
                    is_public,
                    tokens,
                    revealed: false,
                });
            }
        }
        for rm in reveal_re.find_iter(src) {
            let rev_body = rm.group(1).map_or("", |r| src[r].trim()).to_lowercase();
            if !rev_body.is_empty() {
                reveals.push(rev_body);
            }
        }
    }

    if secrets.is_empty() {
        return None;
    }

    for rev in &reveals {
        let rev_tokens = tokenize_secret_audit_terms(rev);
        for sec in &mut secrets {
            if !sec.id.is_empty() && rev.contains(sec.id.as_str()) {
                sec.revealed = true;
                continue;
            }
            let overlap = sec
                .tokens
                .iter()
                .filter(|t| rev_tokens.contains(t) || rev.contains(t.as_str()))
                .count();
            if overlap >= 2 || (sec.tokens.len() == 2 && overlap >= 1 && !sec.id.is_empty()) {
                sec.revealed = true;
            }
        }
    }

    // Strip [[비밀]] blocks out of current_user_text so only overtly enacted user prose can unlock a secret on-page
    let overt_user = regex_replace_all(&secret_re, current_user_text, " ").to_lowercase();
    let draft_clean = redact_visible_secret_markup(visible_draft).to_lowercase();

    let mut leaked_terms: Vec<String> = Vec::new();
    for sec in secrets.iter().filter(|s| !s.is_public && !s.revealed) {
        let matched_in_draft: Vec<&String> = sec
            .tokens
            .iter()
            .filter(|t| draft_clean.contains(t.as_str()) && !overt_user.contains(t.as_str()))
            .collect();
        let threshold = if sec.tokens.len() >= 3 {
            2
        } else {
            sec.tokens.len()
        };
        if matched_in_draft.len() >= threshold {
            for t in matched_in_draft.into_iter().take(3) {
                if !leaked_terms.contains(t) {
                    leaked_terms.push(t.clone());
                }
            }
        }
    }

    if leaked_terms.is_empty() {
        return None;
    }

    Some(DraftAuditIssue {
        code: "secret_knowledge_leak".into(),
        message: format!(
            "Unrevealed sealed lore (`[[비밀]]` / `[[secret]]`) leaked into visible prose or dialogue ({}). Do not name unacquired hidden facts, objects, or secrets directly; render them strictly as negative space (an unopened drawer, an unread line, or an unproven impression) unless explicitly revealed on-page.",
            leaked_terms.into_iter().take(4).collect::<Vec<_>>().join(", ")
        ),
    })
}

pub(crate) fn find_first_card_status_byte_offset(
    draft_text: &str,
    card_date_re: &Regex,
    card_cg_re: &Regex,
) -> Option<usize> {
    let mut offset = 0usize;
    for segment in draft_text.split_inclusive('\n') {
        let line = segment.trim_end_matches(['\r', '\n']);
        let tr = line.trim();
        if is_emoji_status_bracket_line(tr)
            || card_date_re.find(line).is_some()
            || card_cg_re.find(line).is_some()
        {
            return Some(offset);
        }
        offset += segment.len();
    }
    None
}
