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
        &profile.default_model,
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
