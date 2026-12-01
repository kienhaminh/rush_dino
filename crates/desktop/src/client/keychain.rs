use std::sync::Arc;

use anyhow::{Context, Result};

const KEYCHAIN_SERVICE: &str = "rushdino-desktop";

/// Stores operator HMAC secrets outside plaintext config files.
pub trait SecretStore: Send + Sync {
    fn save_secret(&self, profile_id: &str, secret_hex: &str) -> Result<()>;
    fn load_secret(&self, profile_id: &str) -> Result<Option<String>>;
    fn delete_secret(&self, profile_id: &str) -> Result<()>;
}

#[derive(Debug, Default)]
pub struct OsKeychainStore;

impl SecretStore for OsKeychainStore {
    fn save_secret(&self, profile_id: &str, secret_hex: &str) -> Result<()> {
        let entry = keyring::Entry::new(KEYCHAIN_SERVICE, profile_id)
            .context("failed to initialize OS keychain entry")?;
        entry
            .set_password(secret_hex)
            .context("failed to save server credential in OS keychain")
    }

    fn load_secret(&self, profile_id: &str) -> Result<Option<String>> {
        let entry = keyring::Entry::new(KEYCHAIN_SERVICE, profile_id)
            .context("failed to initialize OS keychain entry")?;
        match entry.get_password() {
            Ok(secret) => Ok(Some(secret)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(err) => Err(err).context("failed to read server credential from OS keychain"),
        }
    }

    fn delete_secret(&self, profile_id: &str) -> Result<()> {
        let entry = keyring::Entry::new(KEYCHAIN_SERVICE, profile_id)
            .context("failed to initialize OS keychain entry")?;
        match entry.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(err) => Err(err).context("failed to delete server credential from OS keychain"),
        }
    }
}

pub fn default_secret_store() -> Arc<dyn SecretStore> {
    Arc::new(OsKeychainStore)
}
