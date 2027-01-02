use std::time::Duration;

use rushdino_agent::provider::{
    catalog::{
        DEFAULT_ANTHROPIC_MODEL, DEFAULT_MAIN_MODEL, ModelRegistry, parse_anthropic, parse_openai,
        static_models,
    },
    types::ThinkingLevel,
};
use rushdino_common::config::Provider as ProviderKind;
use serde_json::json;

#[test]
fn static_models_include_curated_openai_and_anthropic_defaults() {
    let openai = static_models(ProviderKind::OpenAI);
    assert!(openai.iter().any(|m| m.id == DEFAULT_MAIN_MODEL));

    let anthropic = static_models(ProviderKind::Anthropic);
    assert!(anthropic.iter().any(|m| m.id == DEFAULT_ANTHROPIC_MODEL));
}

#[test]
fn parses_openai_models_response_sorted_with_free_and_context_window() {
    let payload = json!({
        "data": [
            {
                "id": "z-vendor/model-free:free",
                "name": "Free Model",
                "context_length": 128000,
                "pricing": { "prompt": "0" }
            },
            {
                "id": "a-vendor/pro",
                "name": "Pro Model",
                "context_window": 200000,
                "pricing": { "prompt": "0.000003" }
            },
            { "id": "   " }
        ]
    });

    let models = parse_openai(&payload);
    assert_eq!(models.len(), 2);
    assert_eq!(models[0].id, "a-vendor/pro");
    assert_eq!(models[0].context_window, Some(200_000));
    assert_eq!(models[0].is_free, Some(false));

    assert_eq!(models[1].id, "z-vendor/model-free:free");
    assert_eq!(models[1].context_window, Some(128_000));
    assert_eq!(models[1].is_free, Some(true));
}

#[test]
fn model_registry_caches_looks_up_and_removes_by_profile() {
    let registry = ModelRegistry::new();
    let models = static_models(ProviderKind::OpenAI);
    registry.set("profile-1", models.clone());

    assert_eq!(registry.list("profile-1").len(), models.len());
    assert_eq!(
        registry.find("profile-1", DEFAULT_MAIN_MODEL).unwrap().id,
        DEFAULT_MAIN_MODEL
    );
    assert!(registry.find("profile-1", "missing").is_none());

    registry.remove("profile-1");
    assert!(registry.list("profile-1").is_empty());

    // TTL freshness check expires stale entries while returning fresh ones.
    registry.set("profile-2", models.clone());
    assert_eq!(
        registry
            .get_fresh("profile-2", Duration::from_secs(60))
            .unwrap()
            .len(),
        models.len()
    );
    assert!(registry.get_fresh("profile-2", Duration::ZERO).is_none());
}

#[test]
fn parses_anthropic_models_reasoning_efforts_and_thinking_level_from_str() {
    let payload = json!({
        "data": [
            {
                "id": "claude-sonnet-4-5",
                "display_name": "Claude Sonnet 4.5",
                "created_at": "2026-09-29T00:00:00Z"
            },
            {
                "id": "claude-opus-4-5",
                "display_name": "Claude Opus 4.5",
                "created_at": "2026-11-01T00:00:00Z"
            }
        ]
    });
    let models = parse_anthropic(&payload);
    assert_eq!(models.len(), 2);
    assert_eq!(models[0].id, "claude-opus-4-5");
    assert_eq!(models[0].name.as_deref(), Some("Claude Opus 4.5"));
    assert!(models[0].released_at.is_some());
    assert_eq!(
        models[0].reasoning_efforts.as_deref(),
        Some(&["low".to_owned(), "medium".to_owned(), "high".to_owned()][..])
    );

    // OpenRouter supported_parameters=["reasoning"] populates reasoning_efforts
    let or_payload = json!({
        "data": [{
            "id": "openai/o3",
            "name": "o3",
            "created": 1_750_000_000,
            "supported_parameters": ["reasoning", "temperature"]
        }]
    });
    let or_models = parse_openai(&or_payload);
    assert_eq!(or_models[0].is_reasoning, Some(true));
    assert_eq!(or_models[0].released_at, Some(1_750_000_000));
    assert!(or_models[0].reasoning_efforts.is_some());

    // ThinkingLevel parsing accepts valid levels case-insensitively and rejects unknown ones
    assert_eq!(
        "HIGH".parse::<ThinkingLevel>().unwrap(),
        ThinkingLevel::High
    );
    assert_eq!("off".parse::<ThinkingLevel>().unwrap(), ThinkingLevel::Off);
    assert_eq!(
        "xhigh".parse::<ThinkingLevel>().unwrap(),
        ThinkingLevel::Xhigh
    );
    assert!("turbo".parse::<ThinkingLevel>().is_err());
}
