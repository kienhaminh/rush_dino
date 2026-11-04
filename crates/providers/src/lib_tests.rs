use super::*;
use crate::types::{AnthropicAuth, OpenAIAuth};

#[test]
fn tier_catalog_is_only_used_for_official_endpoints() {
    let cases = [
        (
            ProviderConfig::OpenAI {
                auth: OpenAIAuth::ApiKey {
                    api_key: "key".into(),
                },
                model: "chosen-model".into(),
                base_url: Some(" https://api.openai.com/v1/ ".into()),
            },
            "gpt-6-luna",
            "gpt-6-sol",
        ),
        (
            ProviderConfig::Anthropic {
                auth: AnthropicAuth::ApiKey {
                    api_key: "key".into(),
                },
                model: "chosen-model".into(),
                base_url: Some("https://api.anthropic.com/".into()),
            },
            "claude-haiku-4-5-20251001",
            "claude-sonnet-5",
        ),
    ];
    for (config, fast, balanced) in cases {
        let official = ProviderService::from_config(&config).unwrap();
        assert_eq!(official.resolve_tier(ModelTier::Fast).model, fast);
        assert_eq!(official.tier_of(balanced), Some(ModelTier::Balanced));
        assert_eq!(
            official.cap_tier(ModelTier::Deep, balanced),
            ModelTier::Balanced
        );
        assert!(official.check_pinned_model("chosen-model").is_err());

        let custom_config = match config {
            ProviderConfig::OpenAI { auth, model, .. } => ProviderConfig::OpenAI {
                auth,
                model,
                base_url: Some("https://custom.example/v1".into()),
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
        assert!(custom.check_pinned_model("another-model").is_ok());
        assert!(custom.check_pinned_model("  ").is_err());
        assert!(custom.check_pinned_model("model\nother").is_err());
    }
}
