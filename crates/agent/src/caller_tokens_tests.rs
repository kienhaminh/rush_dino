use std::time::Duration;

use super::*;

fn agent(actor: &str, conversation: &str, project: Option<&str>) -> Caller {
    Caller {
        actor: actor.into(),
        conversation: Some(conversation.into()),
        project: project.map(str::to_owned),
        ..Default::default()
    }
}

const HOUR: Duration = Duration::from_secs(3600);

#[test]
fn a_restored_execution_digest_keeps_identity_and_can_be_revoked() {
    let original = CallerTokens::new();
    let caller = agent("bronto", "desktop", Some("p1"));
    let token = original.issue(caller.clone(), HOUR);
    let saved = digest(token.secret());
    let restarted = CallerTokens::new();
    assert!(restarted.resolve(token.secret()).is_none());
    restarted.restore_digest(&saved, caller.clone()).unwrap();
    assert_eq!(restarted.resolve(token.secret()), Some(caller));
    restarted.revoke_digest(&saved);
    assert!(restarted.resolve(token.secret()).is_none());
    assert!(restarted
        .restore_digest(&saved[..31], agent("other", "elsewhere", None))
        .is_err());
}

#[test]
fn a_token_resolves_to_its_caller_only_while_its_handle_lives() {
    let tokens = CallerTokens::new();
    let caller = Caller {
        permission_policy: crate::caller::PermissionPolicy::FullAccess,
        ..agent("bronto", "desktop", Some("p1"))
    };
    let token = tokens.issue(caller.clone(), HOUR);
    let secret = token.secret().to_owned();
    assert!(
        secret.starts_with("rdct_") && secret.len() == 5 + 64,
        "{secret}"
    );
    assert_eq!(tokens.resolve(&secret), Some(caller));
    drop(token);
    assert_eq!(
        tokens.resolve(&secret),
        None,
        "a revoked token still resolves"
    );
    assert!(tokens.is_empty());
}

#[test]
fn unknown_forged_and_altered_tokens_resolve_to_nothing() {
    let tokens = CallerTokens::new();
    let token = tokens.issue(agent("bronto", "desktop", None), HOUR);
    let secret = token.secret();
    assert_eq!(tokens.resolve(""), None);
    assert_eq!(tokens.resolve("rdct_"), None);
    assert_eq!(tokens.resolve(&format!("rdct_{}", "0".repeat(64))), None);
    // The old self-reported JSON is not a token.
    assert_eq!(tokens.resolve(r#"{"actor":"bronto"}"#), None);
    let mut altered = secret.to_owned();
    let last = altered.pop().unwrap();
    altered.push(if last == '0' { '1' } else { '0' });
    assert_eq!(tokens.resolve(&altered), None);
    assert_eq!(tokens.resolve(&secret[..secret.len() - 1]), None);
    assert_eq!(tokens.resolve(&format!("{secret}0")), None);
    // Another registry (a restarted server) never knew it.
    assert_eq!(CallerTokens::new().resolve(secret), None);
}

#[test]
fn tokens_are_distinct_and_carry_their_own_caller() {
    let tokens = CallerTokens::new();
    let a = tokens.issue(agent("bronto", "desktop", Some("a")), HOUR);
    let b = tokens.issue(agent("raptor", "desktop", Some("b")), HOUR);
    assert_ne!(a.secret(), b.secret());
    assert_eq!(
        tokens.resolve(a.secret()).unwrap().project.as_deref(),
        Some("a")
    );
    assert_eq!(
        tokens.resolve(b.secret()).unwrap().project.as_deref(),
        Some("b")
    );
    drop(a);
    assert!(
        tokens.resolve(b.secret()).is_some(),
        "revoking one revoked another"
    );
}

#[test]
fn an_expired_token_resolves_to_nothing() {
    let tokens = CallerTokens::new();
    let token = tokens.issue(agent("bronto", "desktop", None), Duration::ZERO);
    // Force expiry instead of waiting out the grace.
    for entry in tokens.entries().values_mut() {
        entry.expires_at = Instant::now() - Duration::from_secs(1);
    }
    assert_eq!(tokens.resolve(token.secret()), None);
}

#[test]
fn resetting_a_conversation_and_the_kill_switch_revoke_tokens() {
    let tokens = CallerTokens::new();
    let desktop = tokens.issue(agent("main", "desktop", None), HOUR);
    let delegate = tokens.issue(
        Caller {
            root_conversation: Some("desktop".into()),
            ..agent("bronto", "inbox-bronto@desktop", None)
        },
        HOUR,
    );
    let other = tokens.issue(agent("main", "telegram-1", None), HOUR);
    assert_eq!(tokens.revoke_conversation("desktop"), 2);
    assert_eq!(tokens.resolve(desktop.secret()), None);
    assert_eq!(tokens.resolve(delegate.secret()), None);
    assert!(tokens.resolve(other.secret()).is_some());
    assert_eq!(tokens.revoke_all(), 1);
    assert_eq!(tokens.resolve(other.secret()), None);
}

#[tokio::test]
async fn engaging_the_kill_switch_revokes_every_token() {
    let tokens = CallerTokens::new();
    let (engage, engaged) = watch::channel(None);
    tokens.watch_kill_switch(engaged);
    let token = tokens.issue(agent("main", "desktop", None), HOUR);
    engage.send(Some(Instant::now())).unwrap();
    for _ in 0..100 {
        if tokens.resolve(token.secret()).is_none() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("the kill switch left a caller token live");
}

#[test]
fn redaction_hides_the_token_and_any_token_shaped_text() {
    let tokens = CallerTokens::new();
    let token = tokens.issue(agent("main", "desktop", None), HOUR);
    let foreign = format!("rdct_{}", "ab".repeat(32));
    let text = format!(
        "RUSHDINO_CALLER_TOKEN={}\nother={foreign}\nrdct_short ok",
        token.secret()
    );
    let redacted = token.redact(&text);
    assert!(!redacted.contains(token.secret()), "{redacted}");
    assert!(!redacted.contains(&foreign), "{redacted}");
    assert!(redacted.contains("rdct_short ok"), "{redacted}");
    assert_eq!(redacted.matches(REDACTED).count(), 2, "{redacted}");
    assert_eq!(redact("nothing here"), "nothing here");
    assert!(!format!("{token:?}").contains(token.secret()));
}

#[tokio::test]
async fn rapid_engage_and_release_still_revokes_tokens() {
    let safety = crate::safety::test_safety().await;
    let events = safety.kill_switch.subscribe_engagements();
    let tokens = CallerTokens::new();
    let token = tokens.issue(agent("main", "desktop", None), HOUR);
    safety.kill_switch.set(true, "test").await.unwrap();
    safety.kill_switch.set(false, "test").await.unwrap();
    let later = tokens.issue(agent("main", "desktop", None), HOUR);
    tokens.watch_kill_switch(events);
    tokio::time::timeout(Duration::from_secs(2), async {
        while tokens.resolve(token.secret()).is_some() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    assert!(tokens.resolve(later.secret()).is_some());
}
