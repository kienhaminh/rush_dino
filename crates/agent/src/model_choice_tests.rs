use rushdino_providers::types::{AnthropicAuth, OpenAIAuth, ProviderConfig};

use super::*;

fn openai() -> Provider {
    Provider::from_config(&ProviderConfig::OpenAI {
        auth: OpenAIAuth::ApiKey {
            api_key: "k".into(),
        },
        model: "gpt-6-sol".into(),
        base_url: None,
    })
    .unwrap()
}

fn anthropic() -> Provider {
    Provider::from_config(&ProviderConfig::Anthropic {
        model: "claude-sonnet-5".into(),
        auth: AnthropicAuth::ApiKey {
            api_key: "k".into(),
        },
        base_url: None,
    })
    .unwrap()
}

fn local() -> Provider {
    Provider::from_config(&ProviderConfig::Ollama {
        base_url: "http://localhost:11434/v1".into(),
        model: "llama3.2:latest".into(),
        api_key: None,
    })
    .unwrap()
}

fn agent(model: Option<&str>, tier: Option<&str>) -> AgentTemplate {
    AgentTemplate {
        name: "probe".into(),
        description: "probe".into(),
        system_prompt: String::new(),
        icon: None,
        tools: None,
        skills: None,
        color: None,
        model: model.map(str::to_owned),
        model_tier: tier.map(str::to_owned),
        inbox_enabled: false,
        claim_tags: None,
        temperament: None,
        sandbox_policy: None,
    }
}

// Ways this can go wrong, written before the tests: a pin loses to a tier; a tier loses to the
// default; an agent with neither stops inheriting; a stored tier no longer valid breaks the turn;
// the same agent runs on a model of another provider after the profile changes.

#[test]
fn a_pinned_model_beats_a_tier_which_beats_the_default() {
    let provider = openai();
    let pinned = resolve_agent_model(&agent(Some("gpt-4.1"), Some("deep")), &provider);
    assert_eq!(
        (pinned.model.as_str(), pinned.source),
        ("gpt-4.1", "pinned")
    );
    let tiered = resolve_agent_model(&agent(None, Some("deep")), &provider);
    assert_eq!(
        (tiered.model.as_str(), tiered.source),
        ("gpt-6-astra", "tier")
    );
    let inherited = resolve_agent_model(&agent(None, None), &provider);
    assert_eq!(
        (inherited.model.as_str(), inherited.source),
        ("gpt-6-sol", "default")
    );
}

#[test]
fn only_an_agent_with_a_choice_overrides_the_profile_model() {
    let provider = openai();
    assert_eq!(model_override(&agent(None, None), &provider), None);
    assert_eq!(
        model_override(&agent(None, Some("fast")), &provider).as_deref(),
        Some("gpt-6-luna")
    );
    assert_eq!(
        model_override(&agent(Some("gpt-4.1"), None), &provider).as_deref(),
        Some("gpt-4.1")
    );
}

#[test]
fn the_same_agent_runs_on_the_model_of_whichever_profile_is_active() {
    let work = agent(None, Some("balanced"));
    assert_eq!(resolve_agent_model(&work, &openai()).model, "gpt-6-sol");
    assert_eq!(
        resolve_agent_model(&work, &anthropic()).model,
        "claude-sonnet-5"
    );
    let local = resolve_agent_model(&work, &local());
    assert_eq!(local.model, "llama3.2:latest");
    assert_eq!(
        local.source, "tier",
        "a local profile still reports the tier, with a reason"
    );
    assert!(local.reason.contains("local"), "{}", local.reason);

    let deep = agent(None, Some("deep"));
    assert_eq!(resolve_agent_model(&deep, &openai()).model, "gpt-6-astra");
    assert_eq!(
        resolve_agent_model(&deep, &anthropic()).model,
        "claude-fable-5-1"
    );
}

#[test]
fn a_tier_that_is_not_valid_falls_back_to_the_default_instead_of_failing_the_turn() {
    let choice = resolve_agent_model(&agent(None, Some("medium")), &openai());
    assert_eq!(
        (choice.model.as_str(), choice.source),
        ("gpt-6-sol", "default")
    );
    let blank = resolve_agent_model(&agent(Some("  "), None), &openai());
    assert_eq!(blank.source, "default");
}
