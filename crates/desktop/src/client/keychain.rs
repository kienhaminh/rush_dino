use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use anyhow::{Context, Result};

const KEYCHAIN_SERVICE: &str = "rushdino-desktop";

/// Keep the service/account identity stable. macOS shows the item's label in access dialogs.
#[cfg(target_os = "macos")]
fn apply_display_label(profile_id: &str) {
    use security_framework::item::{ItemClass, ItemSearchOptions, ItemUpdateOptions, update_item};
    use security_framework::os::macos::keychain::{SecKeychain, SecPreferencesDomain};

    let Ok(keychain) = SecKeychain::default_for_domain(SecPreferencesDomain::User) else {
        return;
    };
    let mut search = ItemSearchOptions::new();
    search
        .keychains(&[keychain])
        .class(ItemClass::generic_password())
        .service(KEYCHAIN_SERVICE)
        .account(profile_id)
        .label(KEYCHAIN_SERVICE);
    let mut attributes = ItemUpdateOptions::new();
    attributes.set_label(crate::macos_app::APP_NAME);
    // This cosmetic migration is optional. An absent legacy label is the usual case.
    let _ = update_item(&search, &attributes);
}

/// File beside `servers.json` where debug builds keep server credentials.
pub const DEBUG_KEYS_FILE_NAME: &str = "dev-device-keys.json";

/// Where this build keeps server credentials, for messages shown to the operator.
pub const SECRET_STORE_LABEL: &str = if cfg!(debug_assertions) {
    "this debug build's key file"
} else {
    "your OS keychain"
};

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
            .context("failed to save server credential in OS keychain")?;
        #[cfg(target_os = "macos")]
        apply_display_label(profile_id);
        Ok(())
    }

    fn load_secret(&self, profile_id: &str) -> Result<Option<String>> {
        let entry = keyring::Entry::new(KEYCHAIN_SERVICE, profile_id)
            .context("failed to initialize OS keychain entry")?;
        match entry.get_password() {
            Ok(secret) => {
                #[cfg(target_os = "macos")]
                apply_display_label(profile_id);
                Ok(Some(secret))
            }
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

/// Keeps credentials in a JSON file only the current user can read. Debug builds use it because
/// macOS ties keychain access to the binary's signature, and every rebuild of an ad-hoc signed
/// debug binary has a new one, so each read would ask for the login password again.
pub struct FileSecretStore {
    path: PathBuf,
    /// Read once when the file has nothing for a profile, so a profile that an earlier build saved
    /// there keeps working without pairing again. Never written or deleted through this store.
    earlier: Option<Arc<dyn SecretStore>>,
    lock: Mutex<()>,
}

impl FileSecretStore {
    pub fn new(path: PathBuf, earlier: Option<Arc<dyn SecretStore>>) -> Self {
        Self {
            path,
            earlier,
            lock: Mutex::new(()),
        }
    }

    fn read(&self) -> Result<BTreeMap<String, String>> {
        match fs::read(&self.path) {
            Ok(bytes) => serde_json::from_slice(&bytes)
                .with_context(|| format!("{} is not valid JSON", self.path.display())),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(BTreeMap::new()),
            Err(err) => Err(err).with_context(|| format!("failed to read {}", self.path.display())),
        }
    }

    fn write(&self, secrets: &BTreeMap<String, String>) -> Result<()> {
        if let Some(parent) = self.path.parent() {
            fs::create_dir_all(parent)?;
        }
        let tmp = self.path.with_extension("json.tmp");
        let _ = fs::remove_file(&tmp);
        let mut options = fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        let mut file = options
            .open(&tmp)
            .with_context(|| format!("failed to create {}", tmp.display()))?;
        file.write_all(&serde_json::to_vec_pretty(secrets)?)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&tmp, &self.path)
            .with_context(|| format!("failed to replace {}", self.path.display()))
    }
}

impl SecretStore for FileSecretStore {
    fn save_secret(&self, profile_id: &str, secret_hex: &str) -> Result<()> {
        let _guard = self
            .lock
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let mut secrets = self.read()?;
        secrets.insert(profile_id.to_owned(), secret_hex.to_owned());
        self.write(&secrets)
    }

    fn load_secret(&self, profile_id: &str) -> Result<Option<String>> {
        let _guard = self
            .lock
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let mut secrets = self.read()?;
        if let Some(secret) = secrets.get(profile_id) {
            return Ok(Some(secret.clone()));
        }
        let Some(earlier) = &self.earlier else {
            return Ok(None);
        };
        let Some(secret) = earlier.load_secret(profile_id)? else {
            return Ok(None);
        };
        secrets.insert(profile_id.to_owned(), secret.clone());
        self.write(&secrets)?;
        Ok(Some(secret))
    }

    fn delete_secret(&self, profile_id: &str) -> Result<()> {
        let _guard = self
            .lock
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let mut secrets = self.read()?;
        if secrets.remove(profile_id).is_some() {
            self.write(&secrets)?;
        }
        Ok(())
    }
}

/// Release builds keep credentials in the OS keychain. Debug builds keep them in
/// [`DEBUG_KEYS_FILE_NAME`] beside `servers.json`, copying a profile's key out of the keychain the
/// first time they need it.
pub fn default_secret_store() -> Arc<dyn SecretStore> {
    if cfg!(debug_assertions) {
        let path = super::profiles::servers_file_path().with_file_name(DEBUG_KEYS_FILE_NAME);
        Arc::new(FileSecretStore::new(path, Some(Arc::new(OsKeychainStore))))
    } else {
        Arc::new(OsKeychainStore)
    }
}

#[cfg(test)]
#[path = "keychain_tests.rs"]
mod tests;
