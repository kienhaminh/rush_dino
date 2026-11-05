//! The last connection test of each provider profile, kept in the data directory so every
//! client shows the same status. A result belongs to the profile settings it tested; it is
//! dropped when they change, and holds no URLs or credentials.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
};

use rushdino_common::config::ProviderProfile;
use serde::{Deserialize, Serialize};
use tokio::sync::Mutex;

static WRITE: Mutex<()> = Mutex::const_new(());
static TYPESAFE_WRITE: Mutex<()> = Mutex::const_new(());

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectionCheck {
    pub connected: bool,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// Milliseconds since the Unix epoch.
    pub checked_at: i64,
}

#[derive(Serialize, Deserialize)]
struct Saved {
    fingerprint: String,
    #[serde(flatten)]
    check: ConnectionCheck,
}

fn path(data_dir: &Path) -> PathBuf {
    data_dir.join("provider-connections.json")
}

fn fingerprint(profile: &ProviderProfile) -> String {
    let settings = serde_json::to_string(&(
        &profile.provider_kind,
        &profile.auth_method,
        &profile.base_url,
    ))
    .unwrap_or_default();
    rushdino_common::digest::sha256_hex(settings)
}

async fn load(path: &Path) -> HashMap<String, Saved> {
    tokio::fs::read(path)
        .await
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

async fn update(data_dir: &Path, change: impl FnOnce(&mut HashMap<String, Saved>)) {
    let _guard = WRITE.lock().await;
    let path = path(data_dir);
    let mut saved = load(&path).await;
    change(&mut saved);
    let persist = async {
        tokio::fs::create_dir_all(data_dir).await?;
        let temporary = path.with_extension(format!("{}.tmp", uuid::Uuid::new_v4()));
        tokio::fs::write(
            &temporary,
            serde_json::to_vec(&saved).map_err(std::io::Error::other)?,
        )
        .await?;
        if let Err(error) = tokio::fs::rename(&temporary, &path).await {
            let _ = tokio::fs::remove_file(&temporary).await;
            return Err(error);
        }
        Ok::<_, std::io::Error>(())
    };
    if let Err(error) = persist.await {
        tracing::warn!(%error, "could not save provider connection checks");
    }
}

/// The last check of `profile`, if one was made with its current settings.
pub(crate) async fn read(data_dir: &Path, profile: &ProviderProfile) -> Option<ConnectionCheck> {
    let mut saved = load(&path(data_dir)).await;
    saved
        .remove(&profile.id)
        .filter(|saved| saved.fingerprint == fingerprint(profile))
        .map(|saved| saved.check)
}

pub(crate) async fn record(data_dir: &Path, profile: &ProviderProfile, check: ConnectionCheck) {
    let saved = Saved {
        fingerprint: fingerprint(profile),
        check,
    };
    update(data_dir, |all| {
        all.insert(profile.id.clone(), saved);
    })
    .await;
}

/// Forgets the check of a profile whose credentials or settings were replaced or removed.
pub(crate) async fn clear(data_dir: &Path, profile_id: &str) {
    update(data_dir, |all| {
        all.remove(profile_id);
    })
    .await;
}

fn typesafe_fingerprint(key: Option<&str>) -> String {
    let endpoint = std::env::var("TYPESAFE_ENDPOINT").unwrap_or_default();
    rushdino_common::digest::sha256_hex(format!("{}\0{endpoint}", key.unwrap_or_default()))
}

pub(crate) async fn read_typesafe(data_dir: &Path, key: Option<&str>) -> Option<ConnectionCheck> {
    let path = data_dir.join("typesafe-connection.json");
    let saved: Saved = serde_json::from_slice(&tokio::fs::read(path).await.ok()?).ok()?;
    (saved.fingerprint == typesafe_fingerprint(key)).then_some(saved.check)
}

pub(crate) async fn test_typesafe(
    data_dir: &Path,
    credentials_path: &Path,
) -> rushdino_common::Result<ConnectionCheck> {
    let _guard = TYPESAFE_WRITE.lock().await;
    let credentials =
        rushdino_common::CredentialsConfig::load_from_path(credentials_path)?.with_env_fallbacks();
    let key = credentials.typesafe_api_key.as_deref();
    let result = tokio::time::timeout(std::time::Duration::from_secs(15), async {
        let key = key.filter(|key| !key.trim().is_empty()).ok_or(())?;
        let client = rushdino_common::jev::JevClient::new(key).map_err(|_| ())?;
        client
            .command_risk("pwd", None, None)
            .await
            .map_err(|_| ())?;
        Ok::<(), ()>(())
    })
    .await;
    let connected = matches!(result, Ok(Ok(())));
    let message = if connected {
        "Connection successful. TypeSafe Decision was verified."
    } else if key.is_none_or(|key| key.trim().is_empty()) {
        "Connection test failed. Add a TypeSafe API key."
    } else {
        "Connection test failed. Check the TypeSafe API key and try again."
    };
    let check = ConnectionCheck {
        connected,
        message: message.to_owned(),
        model: None,
        checked_at: chrono::Utc::now().timestamp_millis(),
    };
    let saved = Saved {
        fingerprint: typesafe_fingerprint(key),
        check: check.clone(),
    };
    let path = data_dir.join("typesafe-connection.json");
    let persist = async {
        tokio::fs::create_dir_all(data_dir).await?;
        let temporary = path.with_extension(format!("{}.tmp", uuid::Uuid::new_v4()));
        tokio::fs::write(
            &temporary,
            serde_json::to_vec(&saved).map_err(std::io::Error::other)?,
        )
        .await?;
        if let Err(error) = tokio::fs::rename(&temporary, &path).await {
            let _ = tokio::fs::remove_file(&temporary).await;
            return Err(error);
        }
        Ok::<_, std::io::Error>(())
    };
    if let Err(error) = persist.await {
        tracing::warn!(%error, "could not save TypeSafe connection check");
    }
    Ok(check)
}

/// Forgets the previous test after credentials are changed.
pub(crate) async fn clear_typesafe(data_dir: &Path) {
    let _guard = TYPESAFE_WRITE.lock().await;
    match tokio::fs::remove_file(data_dir.join("typesafe-connection.json")).await {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
            tracing::warn!(%error, "could not clear TypeSafe connection check");
        }
        _ => {}
    }
}
