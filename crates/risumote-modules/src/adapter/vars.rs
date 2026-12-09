// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! Global variable computation for Lua turn contexts.

#[allow(unused_imports)]
use super::*;

impl ModuleAdapter {
    pub(crate) async fn compute_global_vars(
        &self,
        char_obj: Option<&Value>,
        chat_obj: Option<&Value>,
        modules: &[Value],
        db_globals: &HashMap<String, String>,
    ) -> HashMap<String, String> {
        let mut out = HashMap::new();
        let t_ctx = self.host.get_toggle_context().await;
        if !t_ctx.preset_toggle_syntax.is_empty() || !t_ctx.preset_default_variables.is_empty() {
            apply_toggle_syntax_defaults(
                &t_ctx.preset_toggle_syntax,
                &t_ctx.preset_default_variables,
                &mut out,
            );
        }
        for m in modules {
            if let Some(syn) = m.get("customModuleToggle").and_then(Value::as_str) {
                if !syn.is_empty() {
                    apply_toggle_syntax_defaults(syn, "", &mut out);
                }
            }
        }
        if let Some(syn) = char_obj
            .and_then(|c| c.get("customModuleToggle"))
            .and_then(Value::as_str)
        {
            if !syn.is_empty() {
                apply_toggle_syntax_defaults(syn, "", &mut out);
            }
        }
        for (k, v) in db_globals {
            assign_both_toggle_keys(&mut out, k, v);
        }
        for (k, v) in &t_ctx.global_toggle_values {
            assign_both_toggle_keys(&mut out, k, v);
        }
        let remote_toggles = self.host.get_remote_toggle_values().await;
        for (k, v) in &remote_toggles {
            if !k.is_empty() {
                assign_both_toggle_keys(&mut out, k, v);
            }
        }
        let use_local = chat_obj
            .and_then(|c| c.get("useLocallySetGlobalVariables"))
            .and_then(Value::as_bool)
            .unwrap_or(false)
            || t_ctx.use_local;
        if use_local {
            for (k, v) in &t_ctx.local_toggle_values {
                if !k.is_empty() {
                    assign_both_toggle_keys(&mut out, k, v);
                }
            }
            if let Some(gl) = chat_obj
                .and_then(|c| c.get("GLGlobalVariables"))
                .and_then(Value::as_object)
            {
                for (k, v) in gl {
                    if !k.is_empty() && !v.is_null() {
                        assign_both_toggle_keys(&mut out, k, &value_to_string(v));
                    }
                }
            }
        }
        out
    }
}
