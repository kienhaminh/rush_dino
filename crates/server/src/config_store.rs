//! Exclusive config and credentials store owning disk paths and the 2-tier RAII write lock.

use std::{
    path::{Path, PathBuf},
    sync::{Arc, RwLock},
    time::SystemTime,
};

use rushdino_common::{config::ConfigLock, AppConfig, AppError, CredentialsConfig, Result};
use tokio::sync::{Mutex, MutexGuard};

#[derive(Clone)]
struct CachedCredentials {
    stamp: Option<(SystemTime, u64)>,
    credentials: Arc<CredentialsConfig>,
    env_key: [Option<String>; 7],
    with_env: Arc<CredentialsConfig>,
}

fn file_stamp(path: &Path) -> Option<(SystemTime, u64)> {
    let meta = std::fs::metadata(path).ok()?;
    let mtime = meta.modified().ok()?;
    Some((mtime, meta.len()))
}

fn current_env_key() -> [Option<String>; 7] {
    [
        std::env::var("TINYFISH_API_KEY").ok(),
        std::env::var("TYPESAFE_API_KEY").ok(),
        std::env::var("GEMINI_API_KEY").ok(),
        std::env::var("OPENAI_DECISIONS_API_KEY").ok(),
        std::env::var("OPENAI_API_KEY").ok(),
        std::env::var("OPENAI_BASE_URL").ok(),
        std::env::var(rushdino_common::config::API_SECRET_ENV).ok(),
    ]
}

/// Owns `config.toml` and `credentials.toml` paths and serializes all writes across tasks and processes.
pub struct ConfigStore {
    config_path: PathBuf,
    credentials_path: PathBuf,
    write_lock: Mutex<()>,
    credentials_cache: RwLock<Option<CachedCredentials>>,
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
            credentials_cache: RwLock::new(None),
        }
    }

    pub fn config_path(&self) -> &Path {
        &self.config_path
    }

    pub fn credentials_path(&self) -> &Path {
        &self.credentials_path
    }

    pub(crate) fn credentials_stamp(&self) -> Option<(SystemTime, u64)> {
        file_stamp(&self.credentials_path)
    }

    pub fn load_config(&self) -> Result<AppConfig> {
        AppConfig::load_from_path(&self.config_path)
    }

    pub fn load_credentials(&self) -> Result<CredentialsConfig> {
        Ok((*self.load_credentials_cached()?).clone())
    }

    pub fn load_credentials_with_env(&self) -> Result<CredentialsConfig> {
        Ok((*self.load_credentials_with_env_cached()?).clone())
    }

    /// Returns an `(mtime, len)`-validated `Arc<CredentialsConfig>` without re-parsing TOML on unchanged reads.
    pub fn load_credentials_cached(&self) -> Result<Arc<CredentialsConfig>> {
        let stamp = file_stamp(&self.credentials_path);
        {
            let guard = self
                .credentials_cache
                .read()
                .unwrap_or_else(|e| e.into_inner());
            if let Some(cached) = guard.as_ref() {
                if cached.stamp == stamp {
                    return Ok(cached.credentials.clone());
                }
            }
        }
        let mut guard = self
            .credentials_cache
            .write()
            .unwrap_or_else(|e| e.into_inner());
        let stamp = file_stamp(&self.credentials_path);
        if let Some(cached) = guard.as_ref() {
            if cached.stamp == stamp {
                return Ok(cached.credentials.clone());
            }
        }
        let loaded = CredentialsConfig::load_from_path(&self.credentials_path)?;
        let credentials = Arc::new(loaded.clone());
        let env_key = current_env_key();
        let with_env = Arc::new(loaded.with_env_fallbacks());
        *guard = Some(CachedCredentials {
            stamp,
            credentials: credentials.clone(),
            env_key,
            with_env,
        });
        Ok(credentials)
    }

    /// Returns an `(mtime, len)`-validated `Arc<CredentialsConfig>` with env fallbacks applied.
    pub fn load_credentials_with_env_cached(&self) -> Result<Arc<CredentialsConfig>> {
        let stamp = file_stamp(&self.credentials_path);
        let env_key = current_env_key();
        {
            let guard = self
                .credentials_cache
                .read()
                .unwrap_or_else(|e| e.into_inner());
            if let Some(cached) = guard.as_ref() {
                if cached.stamp == stamp && cached.env_key == env_key {
                    return Ok(cached.with_env.clone());
                }
            }
        }
        let mut guard = self
            .credentials_cache
            .write()
            .unwrap_or_else(|e| e.into_inner());
        let stamp = file_stamp(&self.credentials_path);
        let env_key = current_env_key();
        if let Some(cached) = guard.as_ref() {
            if cached.stamp == stamp {
                if cached.env_key == env_key {
                    return Ok(cached.with_env.clone());
                }
                let with_env = Arc::new((*cached.credentials).clone().with_env_fallbacks());
                *guard = Some(CachedCredentials {
                    stamp,
                    credentials: cached.credentials.clone(),
                    env_key,
                    with_env: with_env.clone(),
                });
                return Ok(with_env);
            }
        }
        let loaded = CredentialsConfig::load_from_path(&self.credentials_path)?;
        let credentials = Arc::new(loaded.clone());
        let with_env = Arc::new(loaded.with_env_fallbacks());
        *guard = Some(CachedCredentials {
            stamp,
            credentials,
            env_key,
            with_env: with_env.clone(),
        });
        Ok(with_env)
    }

    fn update_credentials_cache(&self, credentials: &CredentialsConfig) {
        let stamp = file_stamp(&self.credentials_path);
        let env_key = current_env_key();
        let creds_arc = Arc::new(credentials.clone());
        let with_env = Arc::new(credentials.clone().with_env_fallbacks());
        *self
            .credentials_cache
            .write()
            .unwrap_or_else(|e| e.into_inner()) = Some(CachedCredentials {
            stamp,
            credentials: creds_arc,
            env_key,
            with_env,
        });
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
        CredentialsConfig::load_from_path(&self.store.credentials_path)
    }

    pub fn load_credentials_with_env(&self) -> Result<CredentialsConfig> {
        Ok(self.load_credentials()?.with_env_fallbacks())
    }

    pub fn save_credentials(&self, credentials: &CredentialsConfig) -> Result<()> {
        credentials.save_to_path(&self.store.credentials_path)?;
        self.store.update_credentials_cache(credentials);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn credentials_cache_reuses_arc_and_refreshes_on_save() {
        let dir = tempfile::tempdir().unwrap();
        let config_path = dir.path().join("config.toml");
        let creds_path = dir.path().join("credentials.toml");
        AppConfig::default().save_to_path(&config_path).unwrap();
        let initial = CredentialsConfig {
            api_secret: Some("secret-one".to_owned()),
            ..Default::default()
        };
        initial.save_to_path(&creds_path).unwrap();

        let store = ConfigStore::new(config_path, creds_path);
        let first = store.load_credentials_cached().unwrap();
        let second = store.load_credentials_cached().unwrap();
        assert!(Arc::ptr_eq(&first, &second));
        assert_eq!(first.api_secret.as_deref(), Some("secret-one"));

        let guard = store.lock_write().await.unwrap();
        let mut updated = guard.load_credentials().unwrap();
        updated.api_secret = Some("secret-two".to_owned());
        guard.save_credentials(&updated).unwrap();
        drop(guard);

        let third = store.load_credentials_cached().unwrap();
        assert!(!Arc::ptr_eq(&first, &third));
        assert_eq!(third.api_secret.as_deref(), Some("secret-two"));
    }
}
