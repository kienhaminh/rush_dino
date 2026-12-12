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
    assert_eq!(context_window_for_model("gpt-6.3-astra"), Some(1_050_000));
    assert_eq!(
        context_budget("gpt-6.3-astra", DEFAULT_CONTEXT_CAP),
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
fn live_lookup_overrides_static_and_unlisted_windows_within_cap() {
    let lookup = ContextWindowLookup::new(|id| match id {
        "openrouter/small-model" => Some(64_000),
        "openrouter/huge-model" => Some(1_000_000),
        _ => None,
    });
    assert_eq!(
        context_budget_with("openrouter/small-model", DEFAULT_CONTEXT_CAP, Some(&lookup)),
        64_000
    );
    assert_eq!(
        context_budget_with("openrouter/huge-model", DEFAULT_CONTEXT_CAP, Some(&lookup)),
        DEFAULT_CONTEXT_CAP
    );
    assert_eq!(
        context_budget_with("claude-opus-5-5", 2_000_000, Some(&lookup)),
        1_000_000
    );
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
    for model in get_static_models(Provider::OpenAI) {
        assert_eq!(reasoning_efforts(&Provider::OpenAI, &model.id), all);
        assert!(is_choosable(&Provider::OpenAI, &model.id));
        assert_eq!(turn_output_tokens(&model.id), LARGE_TURN_OUTPUT_TOKENS);
    }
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
    assert_eq!(
        ids(Provider::OpenAI),
        ["gpt-6.3-astra", "gpt-6.2-astra", "gpt-6.2-sol"]
    );
    assert_eq!(ids(Provider::Anthropic), ["claude-opus-5-5"]);
    assert!(is_choosable(&Provider::OpenAI, "gpt-6.2-astra"));
    for retired in [
        "gpt-6.1-terra",
        "gpt-6.1-sol",
        "gpt-6-astra",
        "gpt-6-sol",
        "gpt-6-luna",
        "gpt-5.6-luna",
    ] {
        assert!(!is_choosable(&Provider::OpenAI, retired));
        assert!(reasoning_efforts(&Provider::OpenAI, retired).is_empty());
        assert_eq!(turn_output_tokens(retired), DEFAULT_TURN_OUTPUT_TOKENS);
    }
    assert!(!is_choosable(&Provider::Anthropic, "claude-sonnet-5-5"));
    assert!(is_choosable(&Provider::OpenRouter, "openrouter/auto"));
    assert!(is_choosable(&Provider::OpenCode, "unlisted-live-model"));
}

#[test]
fn turn_output_cap_is_large_only_for_models_known_to_take_it() {
    assert_eq!(
        turn_output_tokens("claude-opus-5-5"),
        LARGE_TURN_OUTPUT_TOKENS
    );
    assert_eq!(
        turn_output_tokens("claude-sonnet-5-5-20261101"),
        LARGE_TURN_OUTPUT_TOKENS
    );
    assert_eq!(
        turn_output_tokens(" gpt-6.3-astra "),
        LARGE_TURN_OUTPUT_TOKENS
    );
    assert_eq!(
        turn_output_tokens("claude-3-5-haiku"),
        DEFAULT_TURN_OUTPUT_TOKENS
    );
    assert_eq!(
        turn_output_tokens("llama3.3:70b"),
        DEFAULT_TURN_OUTPUT_TOKENS
    );
    assert_eq!(turn_output_tokens(""), DEFAULT_TURN_OUTPUT_TOKENS);
}
