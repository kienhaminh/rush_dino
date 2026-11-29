use std::{collections::HashMap, fs, path::Path};

use figment::{
    providers::{Format, Serialized, Toml},
    Figment,
};
use serde::{Deserialize, Serialize};

use super::{AuthMethod, ProfileSecrets, Provider, ProviderProfile};
use crate::{error::Result, init};

/// The single-bot Telegram token key used up to v0.1.3.
const LEGACY_TELEGRAM_TOKEN_KEY: &str = "telegram_bot_token";
/// Main's bot id, which owned the single-bot Telegram connection.
const MAIN_TELEGRAM_BOT: &str = "main";

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CredentialsConfig {
    #[serde(default)]
    pub profiles: HashMap<String, ProfileSecrets>,
    #[serde(default)]
    pub telegram_bot_tokens: HashMap<String, String>,
    pub openai_api_key: Option<String>,
    pub anthropic_api_key: Option<String>,
    pub brave_api_key: Option<String>,
    pub typesafe_api_key: Option<String>,
    /// Gemini API key for image generation.
    pub gemini_api_key: Option<String>,
    /// The operator's HMAC-SHA256 API secret (hex-encoded 256-bit key). `rushdino init` or the
    /// server's first start writes it when it is missing (ADR 0063).
    pub api_secret: Option<String>,
}

impl CredentialsConfig {
    /// The secret `method` uses for `kind`: the top-level API key, else the first matching profile's.
    pub fn secret_for<'a>(
        &'a self,
        profiles: &[ProviderProfile],
        kind: &Provider,
        method: &AuthMethod,
    ) -> Option<&'a str> {
        let top_level = match (kind, method) {
            (Provider::OpenAI, AuthMethod::ApiKey) => self.openai_api_key.as_ref(),
            (Provider::Anthropic, AuthMethod::ApiKey) => self.anthropic_api_key.as_ref(),
            _ => None,
        };
        non_empty(top_level).or_else(|| {
            profiles
                .iter()
                .filter(|profile| profile.provider_kind == *kind && profile.auth_method == *method)
                .find_map(|profile| {
                    let secrets = self.profiles.get(&profile.id)?;
                    non_empty(match method {
                        AuthMethod::ApiKey => secrets.api_key.as_ref(),
                        AuthMethod::OAuth => secrets.access_token.as_ref(),
                    })
                })
        })
    }
}

/// The variable that supplies the operator's HMAC secret when `credentials.toml` has none; agent
/// shells never inherit it (ADR 0061).
pub const API_SECRET_ENV: &str = "RUSH_DINO_API_SECRET";

fn non_empty(value: Option<&String>) -> Option<&str> {
    value
        .map(|value| value.trim())
        .filter(|value| !value.is_empty())
}

impl CredentialsConfig {
    pub fn load() -> Result<Self> {
        let home = init::default_home_dir();
        let path = home.join("credentials.toml");
        Ok(Self::load_from_path(&path)?.with_env_fallbacks())
    }

    pub fn load_from_path(path: &Path) -> Result<Self> {
        if !path.exists() {
            return Ok(Self::default());
        }
        let figment = Figment::from(Serialized::defaults(Self::default())).merge(Toml::file(path));
        let mut credentials: Self = figment.extract()?;
        credentials.adopt_legacy_telegram_token(
            figment
                .extract_inner::<String>(LEGACY_TELEGRAM_TOKEN_KEY)
                .ok(),
        );
        Ok(credentials)
    }

    /// Up to v0.1.3 one Telegram bot served Main, its token under `telegram_bot_token`. That
    /// token now belongs to Main's per-bot entry; the next save writes it there and drops the old
    /// key. An entry already set for Main wins.
    fn adopt_legacy_telegram_token(&mut self, legacy: Option<String>) {
        let Some(token) = legacy.map(|token| token.trim().to_owned()) else {
            return;
        };
        if token.is_empty() {
            return;
        }
        self.telegram_bot_tokens
            .entry(MAIN_TELEGRAM_BOT.to_owned())
            .or_insert(token);
    }

    /// Whether Jev can run: a non-blank TypeSafe key.
    pub fn has_typesafe_key(&self) -> bool {
        self.typesafe_api_key
            .as_deref()
            .is_some_and(|key| !key.trim().is_empty())
    }

    /// Fill in missing credential values from well-known environment variables.
    /// Call this after `load` / `load_from_path` to support `BRAVE_API_KEY`,
    /// `OPENAI_API_KEY`, `ANTHROPIC_API_KEY`, and
    /// `GEMINI_API_KEY` env vars as fallbacks when `credentials.toml` doesn't contain them.
    pub fn with_env_fallbacks(mut self) -> Self {
        let env_fallback = |field: &mut Option<String>, var: &str| {
            if field.as_deref().unwrap_or_default().is_empty() {
                if let Ok(val) = std::env::var(var) {
                    if !val.is_empty() {
                        *field = Some(val);
                    }
                }
            }
        };
        env_fallback(&mut self.brave_api_key, "BRAVE_API_KEY");
        env_fallback(&mut self.typesafe_api_key, "TYPESAFE_API_KEY");
        env_fallback(&mut self.openai_api_key, "OPENAI_API_KEY");
        env_fallback(&mut self.anthropic_api_key, "ANTHROPIC_API_KEY");
        env_fallback(&mut self.gemini_api_key, "GEMINI_API_KEY");
        if let Ok(secret) = std::env::var(API_SECRET_ENV) {
            if !secret.is_empty() {
                self.api_secret = Some(secret);
            }
        }
        self
    }

    /// The non-blank API secret.
    pub fn api_secret(&self) -> Option<&str> {
        non_empty(self.api_secret.as_ref())
    }

    /// Writes a fresh random API secret to the credentials file at `path` unless it already holds
    /// one, and returns the file's secret. The file stays owner-only; the secret is never logged.
    pub fn ensure_api_secret_at(path: &Path) -> Result<String> {
        #[cfg(windows)]
        if path.exists() {
            crate::windows_permissions::secure_existing_file(path)?;
        }
        let mut credentials = Self::load_from_path(path)?;
        if let Some(secret) = credentials.api_secret() {
            return Ok(secret.to_owned());
        }
        let secret = hex::encode(rand::random::<[u8; 32]>());
        credentials.api_secret = Some(secret.clone());
        credentials.save_to_path(path)?;
        tracing::info!(path = %path.display(), "wrote a new operator API secret");
        Ok(secret)
    }

    pub fn save_to_path(&self, path: &Path) -> Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
            #[cfg(windows)]
            crate::windows_permissions::secure_directory(parent)?;
        }

        #[cfg(windows)]
        match fs::symlink_metadata(path) {
            Ok(_) => crate::windows_permissions::secure_existing_file(path)?,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error.into()),
        }

        let serialized = toml::to_string(self).map_err(|e| {
            crate::AppError::Validation(format!("failed to serialize credentials: {e}"))
        })?;
        let tmp_path = path.with_extension("tmp");
        // The rename replaces the owner-only file created by `init`, so the
        // replacement must be owner-only from creation or secrets become
        // readable by other local users.
        let mut options = fs::OpenOptions::new();
        options.write(true).create(true);
        #[cfg(unix)]
        options.truncate(true);
        #[cfg(windows)]
        crate::windows_permissions::credential_file_options(&mut options);
        #[cfg(unix)]
        {
            use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
            options.mode(0o600);
            // `mode` only applies on creation; tighten a leftover tmp file too.
            if tmp_path.exists() {
                fs::set_permissions(&tmp_path, fs::Permissions::from_mode(0o600))?;
            }
        }
        let mut file = options.open(&tmp_path)?;
        #[cfg(windows)]
        {
            crate::windows_permissions::secure_file(&file)?;
            file.set_len(0)?;
        }
        std::io::Write::write_all(&mut file, serialized.as_bytes())?;
        drop(file);
        fs::rename(tmp_path, path)?;
        #[cfg(windows)]
        crate::windows_permissions::secure_existing_file(path)?;
        Ok(())
    }
}

#[cfg(test)]
#[path = "credentials_tests.rs"]
mod tests;
