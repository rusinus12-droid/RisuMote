// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! Built-in translator core and persistent `.risumote-translations.json` store.

mod engine;
mod store;

pub use engine::{
    parse_marked_translation_segments, resolve_translator_profile, translate_segments,
    translate_segments_with_profile, translate_text, translate_text_with_profile,
};
pub use store::{
    is_valid_translation_key, TranslationStore, TRANSLATIONS_FILE, TRANSLATION_CHUNK_SIZE,
    TRANSLATION_MAX_SEGMENTS, TRANSLATION_MAX_TOTAL_CHARS,
};

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn marked_segments_parse_and_missing_slot() {
        let parsed = parse_marked_translation_segments("⟦1⟧ 안녕\n⟦3⟧ 세상", 3);
        assert_eq!(parsed, vec![Some("안녕".into()), None, Some("세상".into())]);
    }

    #[test]
    fn translation_store_persists_and_reloads() {
        let dir = std::env::temp_dir().join(format!(
            "rs-tr-test-{}",
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        fs::create_dir_all(&dir).unwrap();
        let file = dir.join(TRANSLATIONS_FILE);

        let s1 = TranslationStore::new(Some(file.clone()), 100, false);
        assert!(s1.set("key_abcdef12", vec!["첫 번째".into(), "두 번째".into()]));
        assert!(!s1.set("bad", vec!["x".into()]));

        let s2 = TranslationStore::new(Some(file.clone()), 100, false);
        assert_eq!(
            s2.get("key_abcdef12"),
            Some(vec!["첫 번째".to_string(), "두 번째".to_string()])
        );
        let found = s2.lookup(&["key_abcdef12".into(), "missing_key123".into()]);
        assert_eq!(found.len(), 1);

        let _ = fs::remove_dir_all(&dir);
    }
}
