use super::*;

#[test]
fn all_tiers_stay_at_or_above_configured_floor() {
    for (kind, expected) in [
        (ProviderKind::OpenAI, "gpt-6.3-astra"),
        (ProviderKind::Anthropic, "claude-opus-5-5"),
    ] {
        for auth in [AuthMethod::ApiKey, AuthMethod::OAuth] {
            for tier in ModelTier::ALL {
                let resolved = resolve_tier(&kind, &auth, tier, "fallback-model");
                assert_eq!(resolved.model, expected, "{kind:?} {auth:?} {tier:?}");
            }
            assert!(tier_of(&kind, &auth, expected).is_some());
            assert_eq!(tier_of(&kind, &auth, "gpt-4.1"), None);
            assert_eq!(
                cap_tier(&kind, &auth, ModelTier::Deep, expected),
                ModelTier::Fast
            );
            assert_eq!(
                cap_tier(&kind, &auth, ModelTier::Deep, "gpt-4.1"),
                ModelTier::Deep
            );
        }
    }
}
