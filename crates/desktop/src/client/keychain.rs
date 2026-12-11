use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use anyhow::{Context, Result};

#[cfg(not(target_os = "macos"))]
const KEYCHAIN_SERVICE: &str = "rushdino-desktop";

#[cfg(any(target_os = "macos", test))]
const DEVICE_KEYS_FILE_NAME: &str = "device-keys.json";

#[cfg(not(target_os = "macos"))]
const DEBUG_KEYS_FILE_NAME: &str = "dev-device-keys.json";

/// Where this build keeps server credentials, for messages shown to the operator.
pub const SECRET_STORE_LABEL: &str = if cfg!(target_os = "macos") {
    "this computer's private key file"
} else if cfg!(debug_assertions) {
    "this debug build's key file"
} else {
    "your OS keychain"
};

/// Stores a profile’s signing credential separately from its connection settings.
pub trait SecretStore: Send + Sync {
    fn save_secret(&self, profile_id: &str, secret_hex: &str) -> Result<()>;
    fn load_secret(&self, profile_id: &str) -> Result<Option<String>>;
    fn delete_secret(&self, profile_id: &str) -> Result<()>;
}

#[cfg(not(target_os = "macos"))]
#[derive(Debug, Default)]
pub struct OsKeychainStore;

#[cfg(not(target_os = "macos"))]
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

/// Keeps credentials in a JSON file only the current user can read.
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

    #[cfg(target_os = "macos")]
    fn process_lock(&self) -> Result<fs::File> {
        use std::os::unix::fs::OpenOptionsExt;

        if let Some(parent) = self.path.parent() {
            fs::create_dir_all(parent)?;
        }
        let file = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .custom_flags(libc::O_NOFOLLOW)
            .mode(0o600)
            .open(self.path.with_extension("lock"))?;
        file.lock().context("failed to lock credential file")?;
        Ok(file)
    }

    fn read(&self) -> Result<BTreeMap<String, String>> {
        #[cfg(target_os = "macos")]
        {
            use std::io::Read;
            use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
            let file = fs::OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_NOFOLLOW)
                .open(&self.path);
            let mut file = match file {
                Ok(file) => file,
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                    return Ok(BTreeMap::new());
                }
                Err(err) => return Err(err).context("failed to open credential file"),
            };
            if file.metadata()?.permissions().mode() & 0o777 != 0o600 {
                file.set_permissions(fs::Permissions::from_mode(0o600))?;
            }
            let mut bytes = Vec::new();
            file.read_to_end(&mut bytes)?;
            serde_json::from_slice(&bytes)
                .with_context(|| format!("{} is not valid JSON", self.path.display()))
        }
        #[cfg(not(target_os = "macos"))]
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
        #[cfg(target_os = "macos")]
        {
            let parent = self
                .path
                .parent()
                .unwrap_or_else(|| std::path::Path::new("."));
            let mut file = tempfile::NamedTempFile::new_in(parent)?;
            file.write_all(&serde_json::to_vec_pretty(secrets)?)?;
            file.as_file().sync_all()?;
            file.persist(&self.path)
                .with_context(|| format!("failed to replace {}", self.path.display()))?;
            Ok(())
        }
        #[cfg(not(target_os = "macos"))]
        {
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
}

impl SecretStore for FileSecretStore {
    fn save_secret(&self, profile_id: &str, secret_hex: &str) -> Result<()> {
        let _guard = self
            .lock
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        #[cfg(target_os = "macos")]
        let _process_guard = self.process_lock()?;
        let mut secrets = self.read()?;
        secrets.insert(profile_id.to_owned(), secret_hex.to_owned());
        self.write(&secrets)
    }

    fn load_secret(&self, profile_id: &str) -> Result<Option<String>> {
        let _guard = self
            .lock
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        #[cfg(target_os = "macos")]
        let _process_guard = self.process_lock()?;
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
        #[cfg(target_os = "macos")]
        let _process_guard = self.process_lock()?;
        let mut secrets = self.read()?;
        if secrets.remove(profile_id).is_some() {
            self.write(&secrets)?;
        }
        Ok(())
    }
}

/// On macOS both build types use device-keys.json, with no Keychain fallback.
/// Other platforms retain their existing OS store and debug-file behavior.
pub fn default_secret_store() -> Arc<dyn SecretStore> {
    secret_store_for_path(super::profiles::servers_file_path())
}

fn secret_store_for_path(servers_path: PathBuf) -> Arc<dyn SecretStore> {
    #[cfg(target_os = "macos")]
    {
        Arc::new(FileSecretStore::new(
            servers_path.with_file_name(DEVICE_KEYS_FILE_NAME),
            None,
        ))
    }
    #[cfg(not(target_os = "macos"))]
    {
        if cfg!(debug_assertions) {
            let path = servers_path.with_file_name(DEBUG_KEYS_FILE_NAME);
            Arc::new(FileSecretStore::new(path, Some(Arc::new(OsKeychainStore))))
        } else {
            Arc::new(OsKeychainStore)
        }
    }
}

#[cfg(test)]
#[path = "keychain_tests.rs"]
mod tests;
