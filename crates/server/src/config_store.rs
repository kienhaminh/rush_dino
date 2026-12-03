//! Exclusive config and credentials store owning disk paths and the 2-tier RAII write lock.

use std::path::{Path, PathBuf};

use rushdino_common::{config::ConfigLock, AppConfig, AppError, CredentialsConfig, Result};
use tokio::sync::{Mutex, MutexGuard};

/// Owns `config.toml` and `credentials.toml` paths and serializes all writes across tasks and processes.
pub struct ConfigStore {
    config_path: PathBuf,
    credentials_path: PathBuf,
    write_lock: Mutex<()>,
}

/// RAII guard holding both the in-process async mutex and the on-disk [`ConfigLock`].
pub struct ConfigWriteGuard<'a> {
    _mem: MutexGuard<'a, ()>,
    _file: ConfigLock,
    store: &'a ConfigStore,
}

impl ConfigStore {
    pub fn new(config_path: PathBuf, credentials_path: PathBuf) -> Self {
        Self {
            config_path,
            credentials_path,
            write_lock: Mutex::new(()),
        }
    }

    pub fn config_path(&self) -> &Path {
        &self.config_path
    }

    pub fn credentials_path(&self) -> &Path {
        &self.credentials_path
    }

    pub fn load_config(&self) -> Result<AppConfig> {
        AppConfig::load_from_path(&self.config_path)
    }

    pub fn load_credentials(&self) -> Result<CredentialsConfig> {
        CredentialsConfig::load_from_path(&self.credentials_path)
    }

    pub fn load_credentials_with_env(&self) -> Result<CredentialsConfig> {
        Ok(self.load_credentials()?.with_env_fallbacks())
    }

    pub async fn lock_write(&self) -> Result<ConfigWriteGuard<'_>> {
        let mem = self.write_lock.lock().await;
        let path = self.config_path.clone();
        let file = tokio::task::spawn_blocking(move || rushdino_common::config::lock_config(&path))
            .await
            .map_err(|error| AppError::Agent(format!("configuration lock failed: {error}")))??;
        Ok(ConfigWriteGuard {
            _mem: mem,
            _file: file,
            store: self,
        })
    }
}

impl ConfigWriteGuard<'_> {
    pub fn config_path(&self) -> &Path {
        self.store.config_path()
    }

    pub fn credentials_path(&self) -> &Path {
        self.store.credentials_path()
    }

    pub fn load_config(&self) -> Result<AppConfig> {
        self.store.load_config()
    }

    pub fn save_config(&self, config: &AppConfig) -> Result<()> {
        config.save_to_path(&self.store.config_path)
    }

    pub fn load_credentials(&self) -> Result<CredentialsConfig> {
        self.store.load_credentials()
    }

    pub fn load_credentials_with_env(&self) -> Result<CredentialsConfig> {
        self.store.load_credentials_with_env()
    }

    pub fn save_credentials(&self, credentials: &CredentialsConfig) -> Result<()> {
        credentials.save_to_path(&self.store.credentials_path)
    }
}
