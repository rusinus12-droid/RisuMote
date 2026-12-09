// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! QuickJS error formatting and job draining.

#[allow(unused_imports)]
use super::*;

pub(crate) fn qjs_val_to_error_string(exc: QjsVal<'_>) -> String {
    if let Some(obj) = exc.as_object() {
        let msg = obj.get::<_, String>("message").ok().unwrap_or_default();
        let name = obj
            .get::<_, String>("name")
            .ok()
            .unwrap_or_else(|| "Error".to_string());
        let stack = obj.get::<_, String>("stack").ok().unwrap_or_default();
        let header = if msg.is_empty() {
            name.clone()
        } else {
            format!("{name}: {msg}")
        };
        let trimmed_stack = stack.trim();
        if !trimmed_stack.is_empty() {
            if trimmed_stack.starts_with(&header) || trimmed_stack.starts_with(&format!("{name}:"))
            {
                return trimmed_stack.to_string();
            }
            return format!("{header}\n{trimmed_stack}");
        }
        if !msg.is_empty() {
            return header;
        }
    }
    if let Some(s) = exc.as_string().and_then(|s| s.to_string().ok()) {
        return s;
    }
    "JavaScript Exception".to_string()
}

pub(crate) fn qjs_err_to_string(ctx: &Ctx<'_>, err: QjsError) -> String {
    match err {
        QjsError::Exception => qjs_val_to_error_string(ctx.catch()),
        other => other.to_string(),
    }
}

pub(crate) fn extract_eval_script_snippet(script: &str, text: &str) -> Option<String> {
    let idx = text.find("eval_script:")?;
    let rest = &text[idx + "eval_script:".len()..];
    let (line_str, col_part) = rest.split_once(':')?;
    let line_digits: String = line_str
        .chars()
        .take_while(|c| c.is_ascii_digit())
        .collect();
    let col_digits: String = col_part
        .chars()
        .take_while(|c| c.is_ascii_digit())
        .collect();
    let line_num: usize = line_digits.parse().ok()?;
    let col_num: usize = col_digits.parse().ok()?;
    if line_num == 0 || col_num == 0 {
        return None;
    }
    let line_text = script.lines().nth(line_num - 1)?;
    let char_count = line_text.chars().count();
    let col_idx = (col_num - 1).min(char_count);
    let start_char = col_idx.saturating_sub(80);
    let end_char = (col_idx + 80).min(char_count);
    let byte_pos = |target_char: usize| -> usize {
        if target_char == 0 {
            0
        } else if target_char >= char_count {
            line_text.len()
        } else {
            line_text
                .char_indices()
                .nth(target_char)
                .map(|(b, _)| b)
                .unwrap_or(line_text.len())
        }
    };
    let start_byte = byte_pos(start_char);
    let mid_byte = byte_pos(col_idx);
    let end_byte = byte_pos(end_char);
    let clean = |s: &str| s.replace(['\r', '\n', '\t'], " ");
    let before = clean(&line_text[start_byte..mid_byte]);
    let after = clean(&line_text[mid_byte..end_byte]);
    Some(format!(
        "[src eval_script:{line_num}:{col_num}] {before}⟪HERE⟫{after}"
    ))
}

pub(crate) fn drain_jobs(ctx: &Context, deadline_ms: &Arc<AtomicU64>, script: &str) {
    ctx.with(|c| {
        for _ in 0..256 {
            deadline_ms.store(epoch_ms_u64() + SYNC_CPU_TIMEOUT_MS, Ordering::Relaxed);
            let res = c.drain_jobs();
            deadline_ms.store(0, Ordering::Relaxed);
            match res {
                Ok(()) => break,
                Err(job_err) => {
                    let err_str = match job_err.into_value(&c) {
                        Ok(exc) => qjs_val_to_error_string(exc),
                        Err(e) => e.to_string(),
                    };
                    if let Some(snippet) = extract_eval_script_snippet(script, &err_str) {
                        tracing::warn!(error = %err_str, snippet = %snippet, "QuickJS pending job threw exception");
                    } else {
                        tracing::warn!(error = %err_str, "QuickJS pending job threw exception");
                    }
                }
            }
        }
    });
}
