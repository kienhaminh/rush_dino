use super::*;

#[test]
fn a_smaller_model_window_is_the_budget() {
    assert_eq!(context_budget("claude-opus-5-5", 2_000_000), 1_000_000);
    // OpenCode's bundled catalog still sizes its own models.
    assert_eq!(
        context_budget("gpt-5.3-codex-spark", DEFAULT_CONTEXT_CAP),
        128_000
    );
}

#[test]
fn a_larger_model_window_is_capped() {
    assert_eq!(context_window_for_model("gpt-6.2-astra"), Some(1_050_000));
    assert_eq!(
        context_budget("gpt-6.2-astra", DEFAULT_CONTEXT_CAP),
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
    let all = vec![
        ThinkingLevel::Low,
        ThinkingLevel::Medium,
        ThinkingLevel::High,
        ThinkingLevel::Xhigh,
        ThinkingLevel::Max,
    ];
    assert_eq!(reasoning_efforts(&Provider::OpenAI, "gpt-6.2-sol"), all);
    assert_eq!(reasoning_efforts(&Provider::OpenAI, "gpt-6.2-astra"), all);
    assert_eq!(
        reasoning_efforts(&Provider::Anthropic, "claude-opus-5-5"),
        all
    );
    assert!(reasoning_efforts(&Provider::OpenAI, "unknown").is_empty());
    assert!(reasoning_efforts(&Provider::OpenRouter, "gpt-6.2-sol").is_empty());
}

// Failure cases: a retired model still listed or choosable for OpenAI or Anthropic, or the
// curation narrowing a provider whose catalog is live.
#[test]
fn openai_and_anthropic_catalogs_are_curated() {
    let ids = |kind| -> Vec<String> {
        get_static_models(kind)
            .into_iter()
            .map(|model| model.id)
            .collect()
    };
    assert_eq!(ids(Provider::OpenAI), ["gpt-6.2-sol", "gpt-6.2-astra"]);
    assert_eq!(ids(Provider::Anthropic), ["claude-opus-5-5"]);
    assert!(is_choosable(&Provider::OpenAI, "gpt-6.2-astra"));
    assert!(!is_choosable(&Provider::OpenAI, "gpt-6.1-sol"));
    assert!(!is_choosable(&Provider::Anthropic, "claude-sonnet-5-5"));
    assert!(is_choosable(&Provider::OpenRouter, "openrouter/auto"));
    assert!(is_choosable(&Provider::OpenCode, "unlisted-live-model"));
}
