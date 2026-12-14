// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt

use super::*;

#[test]
fn sanitize_strips_secrets_and_preserves_unknown_fields() {
    let raw = serde_json::json!({
        "activeProfileId": "p1",
        "customFutureField": { "nested": 42 },
        "profiles": [{
            "id": "p1",
            "name": "Test",
            "providerType": "openai_compat",
            "baseUrl": "https://api.openai.com/v1/chat/completions",
            "apiKey": "sk-secret-1234567890",
            "model": "gpt-4.1"
        }],
        "translator": {
            "apiKey": "gem-secret-abcdef1234"
        }
    });
    let cfg: RelayConfig = serde_json::from_value(raw).unwrap();
    assert_eq!(cfg.extra.get("customFutureField").unwrap()["nested"], 42);

    let sanitized = sanitize_config_for_client(&cfg);
    assert!(sanitized["profiles"][0].get("apiKey").is_none());
    assert_eq!(sanitized["profiles"][0]["hasKey"], true);
    assert_eq!(sanitized["profiles"][0]["keyPreview"], "sk-s...7890");
    assert!(sanitized["translator"].get("apiKey").is_none());
    assert_eq!(sanitized["translator"]["hasKey"], true);
    assert_eq!(sanitized["translator"]["keyPreview"], "gem-...1234");
}

#[test]
fn load_real_workspace_config_if_present() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    if root.join(CONFIG_FILE).exists() {
        let cfg = load_config(&root);
        assert!(!cfg.profiles.is_empty());
        let roundtrip = serde_json::to_value(&cfg).unwrap();
        assert!(roundtrip.is_object());
    }
}

#[test]
fn lenient_config_loading_and_38_provider_detection() {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("rs_cfg_lenient_{nanos}"));
    std::fs::create_dir_all(&dir).unwrap();

    let legacy_json = serde_json::json!({
        "activeProfileId": "p-groq",
        "auxProfileId": null,
        "remoteDirectOnly": null,
        "remoteToggleValues": {
            "toggle_a": 1,
            "toggle_null": null
        },
        "imageGen": {
            "width": 1024.0,
            "steps": "28",
            "scale": "5.5",
            "varietyPlus": "true"
        },
        "translator": {
            "enabled": "false",
            "profileId": null
        },
        "profiles": [
            {
                "id": "p-together",
                "name": "Together",
                "provider": null,
                "providerType": "openai_compat",
                "baseUrl": "https://api.together.xyz/v1/chat/completions",
                "apiKey": "tgp-secret-key-9999",
                "model": "llama-3.3-70b"
            },
            {
                "id": "p-zai-coding",
                "name": "ZAI",
                "providerType": "openai_compat",
                "baseUrl": "https://api.z.ai/api/coding/paas/v4/chat/completions",
                "apiKey": "zai-key",
                "model": "glm-4.7"
            }
        ]
    });
    std::fs::write(
        dir.join(CONFIG_FILE),
        serde_json::to_string_pretty(&legacy_json).unwrap(),
    )
    .unwrap();

    let cfg = load_config(&dir);
    assert_eq!(cfg.active_profile_id, "p-groq");
    assert_eq!(cfg.aux_profile_id, "inherit");
    assert!(cfg.remote_direct_only);
    assert!(cfg.direct_guards_enabled);
    assert!(RelayConfig::default().direct_guards_enabled);

    let guards_off_val = serde_json::json!({ "directGuardsEnabled": false });
    let guards_off_cfg: RelayConfig = serde_json::from_value(guards_off_val).unwrap();
    assert!(!guards_off_cfg.direct_guards_enabled);
    assert_eq!(cfg.image_gen.width, 1024);
    assert_eq!(cfg.image_gen.steps, 28);
    assert!((cfg.image_gen.scale - 5.5).abs() < 1e-6);
    assert!(cfg.image_gen.variety_plus);
    assert_eq!(
        cfg.remote_toggle_values.get("toggle_a").map(String::as_str),
        Some("1")
    );
    assert!(!cfg.remote_toggle_values.contains_key("toggle_null"));
    assert_eq!(cfg.profiles.len(), 2);

    let sanitized = sanitize_config_for_client(&cfg);
    assert_eq!(sanitized["profiles"][0]["provider"], "together");
    assert_eq!(sanitized["profiles"][1]["provider"], "z-ai-coding");
    assert_eq!(
        detect_provider_preset_id(
            None,
            "openai_compat",
            "https://api.cerebras.ai/v1/chat/completions"
        ),
        "cerebras"
    );
    assert_eq!(
        detect_provider_preset_id(
            None,
            "openai_compat",
            "https://api.moonshot.ai/v1/chat/completions"
        ),
        "kimi"
    );

    let ts = crate::iso_utc_now();
    assert!(ts.ends_with('Z') && ts.contains('T') && ts.len() == 24);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn embedding_config_defaults_normalization_sanitization_and_readiness() {
    let def = EmbeddingConfig::default();
    assert_eq!(def.provider, "openai");
    assert_eq!(def.model, "text-embedding-3-small");
    assert_eq!(def.timeout_ms, 30_000);
    assert!(!is_embedding_configured(&def));

    let mut ollama_cfg = EmbeddingConfig {
        provider: "ollama".to_string(),
        base_url: String::new(),
        api_key: String::new(),
        model: "nomic-embed-text".to_string(),
        timeout_ms: 100,
        extra: Default::default(),
    };
    normalize_embedding_config(&mut ollama_cfg);
    assert_eq!(ollama_cfg.base_url, "http://localhost:11434/api/embed");
    assert_eq!(ollama_cfg.timeout_ms, 1_000);
    assert!(is_embedding_configured(&ollama_cfg));

    let mut gem_cfg = EmbeddingConfig {
        provider: "Google AI".to_string(),
        base_url: String::new(),
        api_key: "AIzaSy-secret-key-1234".to_string(),
        model: "gemini-embedding-001".to_string(),
        timeout_ms: 0,
        extra: Default::default(),
    };
    normalize_embedding_config(&mut gem_cfg);
    assert_eq!(gem_cfg.provider, "gemini");
    assert_eq!(gem_cfg.timeout_ms, 30_000);
    assert!(is_embedding_configured(&gem_cfg));

    let mut vertex_cfg = EmbeddingConfig {
        provider: "vertex-gemini".to_string(),
        base_url: String::new(),
        api_key: "{\"client_email\":\"a@b.iam.gserviceaccount.com\"}".to_string(),
        model: "text-embedding-005".to_string(),
        timeout_ms: 999_999,
        extra: Default::default(),
    };
    normalize_embedding_config(&mut vertex_cfg);
    assert_eq!(vertex_cfg.provider, "vertex");
    assert_eq!(vertex_cfg.timeout_ms, 600_000);
    assert!(!is_embedding_configured(&vertex_cfg));
    vertex_cfg.base_url = "https://us-central1-aiplatform.googleapis.com/v1/projects/p/locations/us-central1/publishers/google/models/text-embedding-005:predict".to_string();
    assert!(is_embedding_configured(&vertex_cfg));

    let custom_cfg = EmbeddingConfig {
        provider: "custom".to_string(),
        base_url: "http://127.0.0.1:9000/v1".to_string(),
        api_key: String::new(),
        model: String::new(),
        timeout_ms: 30_000,
        extra: Default::default(),
    };
    assert!(is_embedding_configured(&custom_cfg));

    let relay = RelayConfig {
        embedding: gem_cfg,
        ..RelayConfig::default()
    };
    let sanitized = sanitize_config_for_client(&relay);
    assert!(sanitized["embedding"].get("apiKey").is_none());
    assert_eq!(sanitized["embedding"]["hasKey"], true);
    assert_eq!(sanitized["embedding"]["keyPreview"], "AIza...1234");
    assert_eq!(sanitized["embedding"]["configured"], true);
}

#[test]
fn separate_models_and_parameters_normalization_and_sanitization() {
    assert_eq!(canonical_aux_mode("model"), "model");
    assert_eq!(canonical_aux_mode(""), "model");
    assert_eq!(canonical_aux_mode("memory"), "memory");
    assert_eq!(canonical_aux_mode("HypaMemory"), "memory");
    assert_eq!(canonical_aux_mode("emotion"), "emotion");
    assert_eq!(canonical_aux_mode("translator"), "translate");
    assert_eq!(canonical_aux_mode("custom_unknown"), "otherAx");

    let mut cfg = RelayConfig {
        aux_profile_id: "maru:legacy-aux".to_string(),
        ..RelayConfig::default()
    };
    normalize_separate_models(&mut cfg);
    assert_eq!(cfg.separate_models.other_ax, "maru:legacy-aux");
    assert_eq!(cfg.separate_models.memory, "inherit");
    assert_eq!(cfg.separate_models.emotion, "inherit");
    assert_eq!(cfg.separate_models.translate, "inherit");
    assert_eq!(cfg.separate_model_id_for_mode("otherAx"), "maru:legacy-aux");

    cfg.separate_parameters.memory.temperature = Some(0.25);
    cfg.separate_parameters.memory.max_tokens = Some(1024);
    assert!(cfg.separate_params_for_mode("memory").is_none());
    cfg.separate_parameters_enabled = true;
    let mem_params = cfg
        .separate_params_for_mode("memory")
        .expect("enabled memory separate params");
    assert_eq!(mem_params.temperature, Some(0.25));
    assert_eq!(mem_params.max_tokens, Some(1024));
    assert!(cfg.separate_params_for_mode("emotion").is_none());
    assert!(cfg.separate_params_for_mode("model").is_none());

    let sanitized = sanitize_config_for_client(&cfg);
    assert_eq!(sanitized["separateModels"]["otherAx"], "maru:legacy-aux");
    assert_eq!(sanitized["separateParametersEnabled"], true);
    assert_eq!(
        sanitized["separateParameters"]["memory"]["temperature"],
        0.25
    );
    assert_eq!(sanitized["separateParameters"]["memory"]["maxTokens"], 1024);
}
