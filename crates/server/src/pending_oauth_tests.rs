use std::time::Duration;

use rushdino_auth::oauth_pkce::PendingOAuthLogin;

use super::{OAuthOutcome, PendingOAuthSession, PendingOAuthStore};

fn pending_login() -> PendingOAuthLogin {
    PendingOAuthLogin {
        verifier: "verifier".to_owned(),
        state: "state".to_owned(),
        auth_url: "https://example.test/oauth".to_owned(),
    }
}

#[test]
fn pending_oauth_store_takes_fresh_sessions_and_drops_expired_ones() {
    for (case, age_secs, fresh) in [("fresh", 0, true), ("expired", 301, false)] {
        let store = PendingOAuthStore::new();
        let created_at = std::time::Instant::now();
        store.insert(
            "session-1".to_owned(),
            PendingOAuthSession::from_login(
                "profile-1".to_owned(),
                pending_login(),
                created_at,
            ),
        );

        let session = store.take_if_fresh(
            "session-1",
            Duration::from_secs(300),
            created_at + Duration::from_secs(age_secs),
        );

        assert_eq!(
            session.map(|session| session.profile_id).as_deref(),
            fresh.then_some("profile-1"),
            "{case}"
        );
        assert!(store.get("session-1").is_none(), "{case}: removed");
    }
}

#[test]
fn pending_oauth_store_bounds_outcomes_and_handles_clock_skew() {
    let store = PendingOAuthStore::new();
    let created_at = std::time::Instant::now();
    store.insert(
        "skew".to_owned(),
        PendingOAuthSession::from_login(
            "profile-1".to_owned(),
            pending_login(),
            created_at,
        ),
    );
    // Earlier timestamp must not panic and must not silently treat session as expired.
    let session = store.take_if_fresh(
        "skew",
        Duration::from_secs(300),
        created_at - Duration::from_secs(5),
    );
    assert!(session.is_some());

    for idx in 0..80 {
        store.record_outcome(format!("sess-{idx}"), OAuthOutcome::Connected);
    }
    assert!(store.outcomes.len() <= 64);
}

#[test]
fn pending_openrouter_oauth_store_take_if_active_requires_completing_and_freshness() {
    use super::{PendingOpenRouterOAuthSession, PendingOpenRouterOAuthStore, OPENROUTER_OAUTH_TTL};

    let store = PendingOpenRouterOAuthStore::new();
    let now = std::time::Instant::now();
    store.insert(
        "or-1".to_owned(),
        PendingOpenRouterOAuthSession {
            profile_id: "openrouter-1".to_owned(),
            verifier: "v".to_owned(),
            state: "s".to_owned(),
            callback_url: "http://127.0.0.1/cb".to_owned(),
            created_at: now,
            completing: false,
        },
    );

    // Non-completing session must not be taken.
    assert!(store.take_if_active("or-1").is_err());

    assert!(store
        .begin_completion("or-1", OPENROUTER_OAUTH_TTL, now)
        .is_some());
    // Double completion is rejected.
    assert!(store
        .begin_completion("or-1", OPENROUTER_OAUTH_TTL, now)
        .is_none());

    let taken = store
        .take_if_active("or-1")
        .expect("active completing session should be taken once");
    assert_eq!(taken.profile_id, "openrouter-1");
    assert!(
        store.take_if_active("or-1").is_err(),
        "taken session must not be returned a second time"
    );

    // Expired session is rejected even when marked completing.
    store.insert(
        "or-expired".to_owned(),
        PendingOpenRouterOAuthSession {
            profile_id: "openrouter-1".to_owned(),
            verifier: "v".to_owned(),
            state: "s".to_owned(),
            callback_url: "http://127.0.0.1/cb".to_owned(),
            created_at: now - OPENROUTER_OAUTH_TTL - Duration::from_secs(1),
            completing: true,
        },
    );
    assert!(store.take_if_active("or-expired").is_err());
}
