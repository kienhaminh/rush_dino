use std::time::Duration;

use rushdino_auth::oauth_pkce::PendingOAuthLogin;

use super::{PendingOAuthSession, PendingOAuthStore};

fn pending_login() -> PendingOAuthLogin {
    PendingOAuthLogin {
        verifier: "verifier".to_owned(),
        state: "state".to_owned(),
        auth_url: "https://example.test/oauth".to_owned(),
    }
}

#[tokio::test]
async fn pending_oauth_store_takes_fresh_sessions_and_drops_expired_ones() {
    for (case, age_secs, fresh) in [("fresh", 0, true), ("expired", 301, false)] {
        let store = PendingOAuthStore::new();
        let created_at = std::time::Instant::now();
        store
            .insert(
                "session-1".to_owned(),
                PendingOAuthSession::from_login(
                    "profile-1".to_owned(),
                    pending_login(),
                    created_at,
                ),
            )
            .await;

        let session = store
            .take_if_fresh(
                "session-1",
                Duration::from_secs(300),
                created_at + Duration::from_secs(age_secs),
            )
            .await;

        assert_eq!(
            session.map(|session| session.profile_id).as_deref(),
            fresh.then_some("profile-1"),
            "{case}"
        );
        assert!(store.get("session-1").await.is_none(), "{case}: removed");
    }
}
