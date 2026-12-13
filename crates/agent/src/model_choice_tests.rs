use super::*;
use rushdino_providers::{
    types::{AnthropicAuth, OpenAIAuth},
    AnthropicProvider, OpenAIHybridProvider,
};

fn provider() -> Provider {
    Provider::OpenAI(OpenAIHybridProvider::new(
        "https://api.openai.com/v1".into(),
        "gpt-6.2-sol".into(),
        OpenAIAuth::Codex {
            access_token: "test".into(),
        },
    ))
}

#[test]
fn delegation_tiers_and_pinned_agents_resolve_on_the_provider() {
    for tier in ModelTier::ALL {
        let choice = resolve_delegation_model(&provider(), tier);
        assert_eq!(choice.model, "gpt-6.2-sol");
        assert_eq!(choice.source, "delegation");
    }
    let anthropic = Provider::Anthropic(AnthropicProvider::new(
        "claude-opus-5-5".into(),
        AnthropicAuth::ApiKey {
            api_key: "test".into(),
        },
    ));
    for tier in ModelTier::ALL {
        let choice = resolve_delegation_model(&anthropic, tier);
        assert_eq!(choice.model, "claude-opus-5-5");
        assert_eq!(choice.source, "delegation");
    }
    let template: AgentTemplate = serde_json::from_value(serde_json::json!({
        "id": "8205d57a-082e-4a3c-9f63-30d848cf8e16", "slug": "specialist", "description": "", "system_prompt": "",
        "model": "gpt-6.2-astra", "model_tier": "deep"
    }))
    .unwrap();
    assert_eq!(resolve_agent_model(&template, &provider()).source, "pinned");

    let default_bot: AgentTemplate = serde_json::from_value(serde_json::json!({
        "id": "33297068-9638-404d-98eb-e730f8d09268", "slug": "researcher", "description": "", "system_prompt": "",
        "model": "gpt-6.2-sol"
    }))
    .unwrap();
    let older_openai = Provider::OpenAI(OpenAIHybridProvider::new(
        "https://api.openai.com/v1".into(),
        "gpt-6.1-terra".into(),
        OpenAIAuth::Codex {
            access_token: "test".into(),
        },
    ));
    let openai_choice = resolve_agent_model(&default_bot, &older_openai);
    assert_eq!(openai_choice.model, "gpt-6.2-sol");
    assert_eq!(openai_choice.source, "pinned");

    let anthropic_choice = resolve_agent_model(&default_bot, &anthropic);
    assert_eq!(anthropic_choice.model, "claude-opus-5-5");
    assert_eq!(anthropic_choice.source, "default");
}

#[test]
fn an_unassigned_bot_follows_the_active_provider_model() {
    let bot: AgentTemplate = serde_json::from_value(serde_json::json!({
        "id": "33297068-9638-404d-98eb-e730f8d09268", "slug": "researcher", "description": "", "system_prompt": ""
    }))
    .unwrap();
    assert_eq!(resolve_agent_model(&bot, &provider()).model, "gpt-6.2-sol");
    let anthropic = Provider::Anthropic(AnthropicProvider::new(
        "claude-opus-5-5".into(),
        AnthropicAuth::ApiKey {
            api_key: "test".into(),
        },
    ));
    let choice = resolve_agent_model(&bot, &anthropic);
    assert_eq!(choice.model, "claude-opus-5-5");
    assert_eq!(choice.source, "default");
}
