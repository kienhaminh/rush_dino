use super::trust_state::*;
use super::types::{ActionCategory, TrustLevel};
use tempfile::TempDir;

#[test]
fn denial_resets_counter_and_keeps_the_level() {
    for start in [
        TrustLevel::Untrusted,
        TrustLevel::Supervised,
        TrustLevel::Trusted,
    ] {
        let mut state = TrustState::new("agent-1");
        state.set_level(ActionCategory::Bash, start);
        state.record_approval(ActionCategory::Bash);
        state.record_approval(ActionCategory::Bash);

        state.record_denial(ActionCategory::Bash);

        assert_eq!(state.level(ActionCategory::Bash), start);
        assert_eq!(state.consecutive_approvals(ActionCategory::Bash), 0);
    }
}

#[test]
fn promotion_is_suggested_at_each_levels_threshold() {
    for (level, category, threshold) in [
        (TrustLevel::Untrusted, ActionCategory::Bash, Some(5)),
        (TrustLevel::Supervised, ActionCategory::Network, Some(10)),
        (TrustLevel::Trusted, ActionCategory::Bash, None),
    ] {
        let mut state = TrustState::new("agent-1");
        state.set_level(category, level);
        let below = threshold.unwrap_or(20) - 1;
        for _ in 0..below {
            state.record_approval(category);
        }
        assert!(!state.should_suggest_promotion(category), "{level:?}");
        state.record_approval(category);
        assert_eq!(
            state.should_suggest_promotion(category),
            threshold.is_some(),
            "{level:?}"
        );
    }
}

#[test]
fn save_and_load_roundtrip() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("trust.json");

    let mut state = TrustState::new("agent-1");
    state.set_level(ActionCategory::Bash, TrustLevel::Supervised);
    state.add_pattern(ActionCategory::Bash, "git *".to_string());
    state.record_approval(ActionCategory::Bash);
    state.save(&path).unwrap();

    let loaded = TrustState::load(&path).unwrap();
    assert_eq!(loaded.level(ActionCategory::Bash), TrustLevel::Supervised);
    assert_eq!(loaded.consecutive_approvals(ActionCategory::Bash), 1);
    assert!(loaded.matches_pattern(ActionCategory::Bash, "git status"));
}
