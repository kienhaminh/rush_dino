use rushdino_common::pricing::estimate_cost_usd;

use super::*;

const PROFILES: [(ProviderKind, AuthMethod, &str); 3] = [
    (ProviderKind::OpenAI, AuthMethod::ApiKey, "openai"),
    (ProviderKind::OpenAI, AuthMethod::OAuth, "openai"),
    (ProviderKind::Anthropic, AuthMethod::ApiKey, "anthropic"),
];

#[test]
fn every_tier_resolves_to_a_model_the_catalog_lists() {
    for (kind, auth, _) in PROFILES {
        for tier in ModelTier::ALL {
            let resolved = resolve_tier(&kind, &auth, tier, "profile-default");
            assert_ne!(
                resolved.model, "profile-default",
                "{kind:?} {auth:?} {tier:?}: {}",
                resolved.reason
            );
            assert!(get_static_models_for_auth(kind.clone(), &auth)
                .iter()
                .any(|m| m.id == resolved.model));
        }
    }
}

#[test]
fn tiers_rise_in_cost_so_fast_is_never_the_expensive_one() {
    for (kind, auth, label) in PROFILES {
        let cost = |tier| {
            let model = resolve_tier(&kind, &auth, tier, "x").model;
            let (input, output) = estimate_cost_usd(label, &model, 1_000_000, 1_000_000);
            input + output
        };
        let (fast, balanced, deep) = (
            cost(ModelTier::Fast),
            cost(ModelTier::Balanced),
            cost(ModelTier::Deep),
        );
        assert!(fast > 0.0, "{kind:?}: the fast model is priced");
        assert!(
            fast < balanced && balanced < deep,
            "{kind:?} {auth:?}: {fast} {balanced} {deep}"
        );
    }
}

#[test]
fn a_local_profile_uses_its_own_model_for_every_tier() {
    for tier in ModelTier::ALL {
        let resolved = resolve_tier(
            &ProviderKind::Ollama,
            &AuthMethod::None,
            tier,
            "llama3.2:latest",
        );
        assert_eq!(resolved.model, "llama3.2:latest");
        assert!(resolved.reason.contains("local"), "{}", resolved.reason);
    }
}

#[test]
fn tier_names_are_exact_but_forgiving_about_case_and_space() {
    assert_eq!(ModelTier::parse(" Deep "), Some(ModelTier::Deep));
    assert_eq!(ModelTier::parse("fast"), Some(ModelTier::Fast));
    for bad in ["", "medium", "deeper", "balanced,fast"] {
        assert_eq!(ModelTier::parse(bad), None, "{bad:?}");
    }
    assert_eq!(
        serde_json::to_string(&ModelTier::Balanced).unwrap(),
        "\"balanced\""
    );
}

#[test]
fn a_pinned_name_must_be_in_the_provider_catalog_but_a_local_one_may_be_anything() {
    assert!(check_pinned_model(&ProviderKind::OpenAI, &AuthMethod::ApiKey, "gpt-6-sol").is_ok());
    assert!(check_pinned_model(
        &ProviderKind::Anthropic,
        &AuthMethod::ApiKey,
        "claude-sonnet-5"
    )
    .is_ok());
    let refusal =
        check_pinned_model(&ProviderKind::Anthropic, &AuthMethod::ApiKey, "gpt-6-sol").unwrap_err();
    assert!(
        refusal.contains("model tier") && refusal.contains("claude-sonnet-5"),
        "{refusal}"
    );
    assert!(
        check_pinned_model(&ProviderKind::OpenAI, &AuthMethod::ApiKey, "made-up-model").is_err()
    );
    assert!(check_pinned_model(&ProviderKind::Ollama, &AuthMethod::None, "my-local:13b").is_ok());
    for bad in ["", "  ", "two\nlines"] {
        assert!(
            check_pinned_model(&ProviderKind::Ollama, &AuthMethod::None, bad).is_err(),
            "{bad:?}"
        );
    }
}
