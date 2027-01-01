use std::{path::PathBuf, sync::Arc, time::Duration};

use async_trait::async_trait;
use rushdino_common::{
    CredentialsConfig, Result,
    config::{AuthMethod, ProfileSecrets, Provider, ProviderProfile},
};
use rushdino_server::auth::{
    cache::{CachedTokenSource, TokenRefresher, needs_refresh},
    flows::OAuthTokens,
    store::{CredentialStore, FileCredentialStore},
};
use tokio::sync::Notify;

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

fn openai_profile() -> ProviderProfile {
    ProviderProfile {
        id: "primary".into(),
        name: "Primary".into(),
        provider_kind: Provider::OpenAI,
        auth_method: AuthMethod::OAuth,
        base_url: None,
    }
}

struct GateRefresher {
    started: Arc<Notify>,
    release: Arc<Notify>,
}

#[async_trait]
impl TokenRefresher for GateRefresher {
    async fn refresh(&self, _provider: &Provider, refresh_token: &str) -> Result<OAuthTokens> {
        assert_eq!(refresh_token, "old-refresh");
        self.started.notify_one();
        self.release.notified().await;
        Ok(OAuthTokens {
            access_token: "rotated-access".into(),
            refresh_token: "rotated-refresh".into(),
            expires_at: rushdino_common::time::unix_secs() as i64 + 3600,
        })
    }
}

#[test]
fn proactive_refresh_window_triggers_within_300_seconds() {
    let now = 1_700_000_000;
    assert!(needs_refresh(Some(now + 299), now));
    assert!(needs_refresh(Some(now + 300), now));
    assert!(!needs_refresh(Some(now + 301), now));
    assert!(!needs_refresh(None, now));
}

#[tokio::test]
async fn caches_valid_token_and_invalidates_on_change_or_disconnect() {
    let tmp = TempDir::new("cache");
    let path = tmp.0.join("credentials.toml");
    let mut credentials = CredentialsConfig::default();
    credentials.profiles.insert(
        "primary".into(),
        ProfileSecrets {
            access_token: Some("token-v1".into()),
            refresh_token: Some("refresh-1".into()),
            token_expires_at: Some(i64::MAX),
            ..Default::default()
        },
    );
    credentials.save_to_path(&path).unwrap();

    let source = CachedTokenSource::new(openai_profile(), path.clone());
    assert_eq!(source.valid_token().await.unwrap(), "token-v1");
    assert_eq!(source.valid_token().await.unwrap(), "token-v1");

    let mut updated = CredentialsConfig::default();
    updated.profiles.insert(
        "primary".into(),
        ProfileSecrets {
            access_token: Some("token-v2-longer".into()),
            refresh_token: Some("refresh-2".into()),
            token_expires_at: Some(i64::MAX),
            ..Default::default()
        },
    );
    updated.save_to_path(&path).unwrap();
    assert_eq!(source.valid_token().await.unwrap(), "token-v2-longer");

    CredentialsConfig::default().save_to_path(&path).unwrap();
    let err = source.valid_token().await.unwrap_err().to_string();
    assert!(err.contains("not signed in"), "{err}");
}

#[tokio::test]
async fn rotation_persists_even_when_caller_is_cancelled() {
    let tmp = TempDir::new("cancel-refresh");
    let path = tmp.0.join("credentials.toml");
    let store = Arc::new(FileCredentialStore::new(path.clone()));
    store
        .save(
            "primary",
            &OAuthTokens {
                access_token: "old-access".into(),
                refresh_token: "old-refresh".into(),
                expires_at: 100,
            },
        )
        .await
        .unwrap();

    let started = Arc::new(Notify::new());
    let release = Arc::new(Notify::new());
    let refresher = Arc::new(GateRefresher {
        started: Arc::clone(&started),
        release: Arc::clone(&release),
    });
    let source = Arc::new(CachedTokenSource::with_store_and_refresher(
        openai_profile(),
        store.clone(),
        refresher,
    ));

    let caller = {
        let source = Arc::clone(&source);
        tokio::spawn(async move { source.valid_token().await })
    };

    tokio::time::timeout(Duration::from_secs(2), started.notified())
        .await
        .expect("refresh should start");
    caller.abort();
    assert!(caller.await.unwrap_err().is_cancelled());

    release.notify_one();
    tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            if store
                .load("primary")
                .await
                .unwrap()
                .and_then(|t| t.refresh_token)
                .as_deref()
                == Some("rotated-refresh")
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("rotated token must persist after caller cancellation");

    assert_eq!(source.valid_token().await.unwrap(), "rotated-access");
}
