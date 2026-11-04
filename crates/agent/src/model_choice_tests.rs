use super::*;
use rushdino_providers::{types::OpenAIAuth, OpenAIHybridProvider};

fn provider() -> Provider {
    Provider::OpenAI(OpenAIHybridProvider::new(
        "https://api.openai.com/v1".into(),
        "gpt-6.1-terra".into(),
        OpenAIAuth::ApiKey {
            api_key: "test".into(),
        },
    ))
}

#[test]
fn delegation_tier_is_chosen_per_task_without_changing_the_template() {
    let template: AgentTemplate = serde_json::from_value(serde_json::json!({
        "name": "specialist", "description": "", "system_prompt": "",
        "model": "gpt-6-astra", "model_tier": "deep"
    }))
    .unwrap();
    for (tier, expected) in [
        (ModelTier::Fast, "gpt-6-luna"),
        (ModelTier::Balanced, "gpt-6-sol"),
        (ModelTier::Deep, "gpt-6-astra"),
    ] {
        let choice = resolve_delegation_model(&provider(), tier);
        assert_eq!(choice.model, expected);
        assert_eq!(choice.source, "delegation");
    }
    assert_eq!(template.model.as_deref(), Some("gpt-6-astra"));
    assert_eq!(resolve_agent_model(&template, &provider()).source, "pinned");
}
