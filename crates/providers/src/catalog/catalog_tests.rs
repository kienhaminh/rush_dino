use super::*;

#[test]
fn a_smaller_model_window_is_the_budget() {
    assert_eq!(context_budget("gpt-4o", DEFAULT_CONTEXT_CAP), 128_000);
}

#[test]
fn a_larger_model_window_is_capped() {
    assert_eq!(context_window_for_model("gpt-6-astra"), Some(1_050_000));
    assert_eq!(
        context_budget("gpt-6-astra", DEFAULT_CONTEXT_CAP),
        DEFAULT_CONTEXT_CAP
    );
}

#[test]
fn an_unknown_model_uses_the_cap() {
    assert_eq!(
        context_budget("unlisted-model", DEFAULT_CONTEXT_CAP),
        272_000
    );
    assert_eq!(context_budget("unlisted-model", 12_000), 12_000);
}

#[test]
fn reasoning_efforts_are_model_specific() {
    use crate::types::ThinkingLevel;
    assert!(reasoning_efforts(&Provider::OpenAI, "gpt-4.1").is_empty());
    assert!(reasoning_efforts(&Provider::OpenAI, "unknown").is_empty());
    assert_eq!(
        reasoning_efforts(&Provider::OpenAI, "gpt-5-pro"),
        vec![ThinkingLevel::High]
    );
    assert!(reasoning_efforts(&Provider::OpenAI, "gpt-6.2-sol").contains(&ThinkingLevel::Max));
    assert!(reasoning_efforts(&Provider::OpenAI, "gpt-6.1-sol").contains(&ThinkingLevel::Max));
    assert!(
        !reasoning_efforts(&Provider::Anthropic, "claude-opus-4-6").contains(&ThinkingLevel::Xhigh)
    );
    assert!(
        reasoning_efforts(&Provider::Anthropic, "claude-opus-4-6").contains(&ThinkingLevel::Max)
    );
    assert!(reasoning_efforts(&Provider::Anthropic, "claude-sonnet-5-5")
        .contains(&ThinkingLevel::Xhigh));
    assert_eq!(
        reasoning_efforts(&Provider::Anthropic, "claude-fable-5-2"),
        vec![
            ThinkingLevel::Low,
            ThinkingLevel::Medium,
            ThinkingLevel::High,
            ThinkingLevel::Xhigh,
            ThinkingLevel::Max,
        ]
    );
    assert!(reasoning_efforts(&Provider::Anthropic, "claude-3-5-sonnet-20241022").is_empty());
}

#[test]
fn catalog_includes_current_models_without_duplicates() {
    for (provider, ids) in [
        (
            Provider::OpenAI,
            vec![
                "gpt-6.2-sol",
                "gpt-6.1-sol",
                "gpt-6.1-terra",
                "gpt-6-luna",
                "gpt-6-astra",
            ],
        ),
        (
            Provider::Anthropic,
            vec![
                "claude-fable-5-2",
                "claude-opus-5-5",
                "claude-sonnet-5-5",
                "claude-haiku-5-5",
                "claude-fable-5-1",
            ],
        ),
    ] {
        for auth in [AuthMethod::ApiKey, AuthMethod::OAuth] {
            let models = get_static_models_for_auth(provider.clone(), &auth);
            for id in &ids {
                assert_eq!(models.iter().filter(|m| m.id == *id).count(), 1, "{id}");
            }
        }
    }
    assert_eq!(
        context_window_for_model("claude-fable-5-2"),
        Some(1_000_000)
    );
}
