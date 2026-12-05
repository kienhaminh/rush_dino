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
        "name": "specialist", "description": "", "system_prompt": "",
        "model": "gpt-6.2-astra", "model_tier": "deep"
    }))
    .unwrap();
    assert_eq!(resolve_agent_model(&template, &provider()).source, "pinned");

    let default_bot: AgentTemplate = serde_json::from_value(serde_json::json!({
        "name": "researcher", "description": "", "system_prompt": "",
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
fn a_new_bot_gets_the_connected_providers_default_model() {
    assert_eq!(default_bot_model(&provider()), "gpt-6.2-sol");
    let anthropic = Provider::Anthropic(AnthropicProvider::new(
        "claude-opus-5-5".into(),
        AnthropicAuth::ApiKey {
            api_key: "test".into(),
        },
    ));
    assert_eq!(default_bot_model(&anthropic), "claude-opus-5-5");
}
