use super::*;
use crate::types::{AnthropicAuth, OpenAIAuth};

#[test]
fn tier_catalog_is_only_used_for_official_endpoints() {
    let cases = [
        (
            ProviderConfig::OpenAI {
                auth: OpenAIAuth::Codex {
                    access_token: "token".into(),
                },
                model: "chosen-model".into(),
                base_url: None,
            },
            "gpt-6.3-astra",
            "gpt-6.3-astra",
        ),
        (
            ProviderConfig::Anthropic {
                auth: AnthropicAuth::ApiKey {
                    api_key: "key".into(),
                },
                model: "chosen-model".into(),
                base_url: Some("https://api.anthropic.com/".into()),
            },
            "claude-opus-5-5",
            "claude-opus-5-5",
        ),
    ];
    for (config, fast, balanced) in cases {
        let official = ProviderService::from_config(&config).unwrap();
        assert_eq!(official.resolve_tier(ModelTier::Fast).model, fast);
        assert_eq!(official.resolve_tier(ModelTier::Balanced).model, balanced);
        assert_eq!(official.resolve_tier(ModelTier::Deep).model, balanced);
        assert!(official.tier_of(balanced).is_some());
        assert_eq!(
            official.cap_tier(ModelTier::Deep, balanced),
            ModelTier::Fast
        );

        let custom_config = match config {
            ProviderConfig::OpenAI { auth, model, .. } => ProviderConfig::OpenAI {
                auth,
                model,
                // Only a test build's loopback mock gives a sign-in OpenAI profile an endpoint.
                base_url: Some("http://127.0.0.1:9/v1".into()),
            },
            ProviderConfig::Anthropic { auth, model, .. } => ProviderConfig::Anthropic {
                auth,
                model,
                base_url: Some("https://custom.example".into()),
            },
            _ => unreachable!(),
        };
        let custom = ProviderService::from_config(&custom_config).unwrap();
        for tier in ModelTier::ALL {
            assert_eq!(custom.resolve_tier(tier).model, "chosen-model");
        }
        assert_eq!(custom.tier_of(balanced), None);
        assert_eq!(custom.cap_tier(ModelTier::Deep, balanced), ModelTier::Deep);
    }
}

#[test]
fn has_custom_endpoint_detects_non_default_openrouter_vercel_and_opencode_urls() {
    let official_openrouter = ProviderService::from_config(&ProviderConfig::OpenRouter {
        model: "m".into(),
        api_key: "k".into(),
        base_url: None,
    })
    .unwrap();
    assert!(!official_openrouter.has_custom_endpoint());

    let custom_openrouter = ProviderService::from_config(&ProviderConfig::OpenRouter {
        model: "m".into(),
        api_key: "k".into(),
        base_url: Some("https://proxy.example.com/v1/".into()),
    })
    .unwrap();
    assert!(custom_openrouter.has_custom_endpoint());

    let official_vercel = ProviderService::from_config(&ProviderConfig::Vercel {
        model: "m".into(),
        api_key: "k".into(),
        base_url: Some("https://ai-gateway.vercel.sh/v1/".into()),
    })
    .unwrap();
    assert!(!official_vercel.has_custom_endpoint());

    let custom_vercel = ProviderService::from_config(&ProviderConfig::Vercel {
        model: "m".into(),
        api_key: "k".into(),
        base_url: Some("https://custom.vercel.example/v1".into()),
    })
    .unwrap();
    assert!(custom_vercel.has_custom_endpoint());

    let official_opencode_zen = ProviderService::from_config(&ProviderConfig::OpenCode {
        model: "glm-5.3".into(),
        api_key: "k".into(),
        base_url: None,
        routes: Default::default(),
    })
    .unwrap();
    assert!(!official_opencode_zen.has_custom_endpoint());

    let official_opencode_go = ProviderService::from_config(&ProviderConfig::OpenCode {
        model: "glm-5.3".into(),
        api_key: "k".into(),
        base_url: Some("https://opencode.ai/inference/go/".into()),
        routes: Default::default(),
    })
    .unwrap();
    assert!(!official_opencode_go.has_custom_endpoint());

    let custom_opencode = ProviderService::from_config(&ProviderConfig::OpenCode {
        model: "glm-5.3".into(),
        api_key: "k".into(),
        base_url: Some("https://custom.opencode.example/inference".into()),
        routes: Default::default(),
    })
    .unwrap();
    assert!(custom_opencode.has_custom_endpoint());
}

#[test]
fn supports_native_audio_matches_audio_capable_models_only() {
    let openrouter = |model: &str| {
        ProviderService::from_config(&ProviderConfig::OpenRouter {
            model: model.into(),
            api_key: "k".into(),
            base_url: None,
        })
        .unwrap()
    };
    let vercel = |model: &str| {
        ProviderService::from_config(&ProviderConfig::Vercel {
            model: model.into(),
            api_key: "k".into(),
            base_url: None,
        })
        .unwrap()
    };
    assert!(openrouter("google/gemini-2.5-flash").supports_native_audio());
    assert!(openrouter("google/gemini-3-flash-preview").supports_native_audio());
    assert!(openrouter("openai/gpt-4o-audio-preview").supports_native_audio());
    assert!(openrouter("openai/gpt-4o-mini-audio-preview").supports_native_audio());
    assert!(openrouter("openai/gpt-audio").supports_native_audio());
    assert!(vercel("mistral/voxtral-small").supports_native_audio());
    assert!(vercel("alibaba/qwen2.5-omni-7b").supports_native_audio());
    assert!(openrouter("qwen/qwen-omni-turbo").supports_native_audio());

    assert!(!openrouter("anthropic/claude-sonnet-4-6").supports_native_audio());
    assert!(!vercel("openai/gpt-5").supports_native_audio());

    let anthropic = ProviderService::from_config(&ProviderConfig::Anthropic {
        auth: AnthropicAuth::ApiKey {
            api_key: "k".into(),
        },
        model: "claude-sonnet-4-6".into(),
        base_url: None,
    })
    .unwrap();
    assert!(!anthropic.supports_native_audio());

    let openai = ProviderService::from_config(&ProviderConfig::OpenAI {
        auth: OpenAIAuth::Codex {
            access_token: "token".into(),
        },
        model: "gpt-5-codex".into(),
        base_url: None,
    })
    .unwrap();
    assert!(!openai.supports_native_audio());
    assert!(openai.supports_tool_audio("gpt-6.3-astra"));
    assert!(!openai.supports_tool_audio("gpt-6.2-astra"));
    assert!(!openai.supports_tool_audio("gpt-6.3-astra-preview"));
    assert!(openrouter("openai/gpt-5").supports_tool_audio("google/gemini-2.5-flash"));
    assert!(!vercel("google/gemini-2.5-flash").supports_tool_audio("openai/gpt-5"));

    let cli = ProviderService::from_config(&ProviderConfig::CliHeadless {
        backend: types::CliBackendKind::OpenCode,
        binary: "opencode".into(),
        home: std::env::temp_dir(),
        model: "google/gemini-2.5-flash".into(),
    })
    .unwrap();
    assert!(cli.supports_native_audio());
    assert!(!cli.supports_tool_audio(cli.model()));
}
