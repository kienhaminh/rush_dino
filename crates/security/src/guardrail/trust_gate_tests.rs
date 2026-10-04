use super::trust_gate::*;
use super::trust_state::TrustState;
use super::types::*;
use std::sync::{Arc, Mutex};

fn make_action(category: ActionCategory, description: &str) -> GuardrailAction {
    GuardrailAction {
        category,
        description: description.to_string(),
        raw_content: description.to_string(),
        source_tag: SourceTag::LocalFile,
        session_id: "session-1".to_string(),
        agent_id: "agent-1".to_string(),
    }
}

#[test]
fn gate_decision_follows_trust_level_and_patterns() {
    for (level, pattern, command, allowed) in [
        (TrustLevel::Untrusted, None, "rm -rf /tmp/test", false),
        (TrustLevel::Trusted, None, "rm -rf /tmp/test", true),
        (TrustLevel::Supervised, Some("git *"), "git status", true),
        (TrustLevel::Supervised, Some("git *"), "npm install", false),
    ] {
        let state = Arc::new(Mutex::new(TrustState::new("agent-1")));
        {
            let mut s = state.lock().unwrap();
            s.set_level(ActionCategory::Bash, level);
            if let Some(pattern) = pattern {
                s.add_pattern(ActionCategory::Bash, pattern.to_string());
            }
        }
        let decision = TrustGate::new(state).check(&make_action(ActionCategory::Bash, command));
        if allowed {
            assert_eq!(decision, FilterDecision::Allow, "{level:?} {command}");
        } else {
            assert!(
                matches!(decision, FilterDecision::NeedsApproval(_)),
                "{level:?} {command}: {decision:?}"
            );
        }
    }
}
#[test]
fn records_denial_in_state() {
    let state = Arc::new(Mutex::new(TrustState::new("agent-1")));
    {
        let mut s = state.lock().unwrap();
        s.set_level(ActionCategory::Bash, TrustLevel::Supervised);
    }
    let gate = TrustGate::new(state.clone());
    let action = make_action(ActionCategory::Bash, "bad-command");
    gate.record_user_decision(&action, false);
    let s = state.lock().unwrap();
    assert_eq!(s.level(ActionCategory::Bash), TrustLevel::Supervised);
}
