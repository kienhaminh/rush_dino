use std::path::PathBuf;

use rushdino_common::{CredentialsConfig, config::ProfileSecrets};
use rushdino_server::auth::{
    flows::OAuthTokens,
    store::{CasOutcome, CredentialStore, FileCredentialStore},
};

struct TempDir(PathBuf);

impl TempDir {
    fn new(label: &str) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "rushdino-auth-{label}-{}-{}",
            std::process::id(),
            rand::random::<u64>()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn make_tokens(access: &str, refresh: &str, expires_at: i64) -> OAuthTokens {
    OAuthTokens {
        access_token: access.to_owned(),
        refresh_token: refresh.to_owned(),
        expires_at,
    }
}

#[tokio::test]
async fn file_store_saves_loads_and_rotates_with_cas() {
    let tmp = TempDir::new("store");
    let path = tmp.0.join("credentials.toml");
    let store = FileCredentialStore::new(path.clone());

    assert!(store.load("primary").await.unwrap().is_none());

    store
        .save("primary", &make_tokens("old", "r1", 100))
        .await
        .unwrap();
    let loaded = store.load("primary").await.unwrap().unwrap();
    assert_eq!(loaded.access_token.as_deref(), Some("old"));
    assert_eq!(loaded.refresh_token.as_deref(), Some("r1"));
    assert_eq!(loaded.expires_at, Some(100));

    // Uncontested CAS rotation succeeds and updates stored tokens.
    let outcome = store
        .save_refreshed_cas("primary", "r1", &make_tokens("new", "r2", 9_999))
        .await
        .unwrap();
    assert_eq!(outcome, CasOutcome::Refreshed);
    let after = store.load("primary").await.unwrap().unwrap();
    assert_eq!(after.access_token.as_deref(), Some("new"));
    assert_eq!(after.refresh_token.as_deref(), Some("r2"));
    assert_eq!(after.expires_at, Some(9_999));

    // Stale refresh token adopts the winning rotation without overwriting it.
    let adopted = store
        .save_refreshed_cas("primary", "r1", &make_tokens("late", "r-late", 10_000))
        .await
        .unwrap();
    assert_eq!(adopted, CasOutcome::Adopted("new".to_owned()));
    assert_eq!(
        store
            .load("primary")
            .await
            .unwrap()
            .unwrap()
            .refresh_token
            .as_deref(),
        Some("r2")
    );

    // Concurrent rotation whose winning entry lacks an access token fails cleanly.
    let mut broken = CredentialsConfig::default();
    broken.profiles.insert(
        "primary".to_owned(),
        ProfileSecrets {
            access_token: None,
            refresh_token: Some("r3".to_owned()),
            token_expires_at: Some(100),
            ..Default::default()
        },
    );
    broken.save_to_path(&path).unwrap();
    assert!(
        store
            .save_refreshed_cas("primary", "r2", &make_tokens("late", "r-late", 10_000))
            .await
            .is_err()
    );

    // Disconnected profile is never recreated by a late refresh.
    CredentialsConfig::default().save_to_path(&path).unwrap();
    assert!(
        store
            .save_refreshed_cas("primary", "r2", &make_tokens("ghost", "r-ghost", 10_000))
            .await
            .is_err()
    );
    assert!(store.load("primary").await.unwrap().is_none());
}
