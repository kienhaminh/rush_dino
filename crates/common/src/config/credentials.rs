use std::{collections::HashMap, fs, path::Path};

use figment::{
    providers::{Format, Serialized, Toml},
    Figment,
};
use serde::{Deserialize, Serialize};

use super::ProfileSecrets;
use crate::{error::Result, init};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CredentialsConfig {
    #[serde(default)]
    pub profiles: HashMap<String, ProfileSecrets>,
    pub openai_api_key: Option<String>,
    pub anthropic_api_key: Option<String>,
    pub brave_api_key: Option<String>,
    pub typesafe_api_key: Option<String>,
    /// Gemini API key for image generation.
    pub gemini_api_key: Option<String>,
    /// HMAC-SHA256 API secret (hex-encoded 256-bit key).  Generated on `rushdino init`.
    pub api_secret: Option<String>,
    #[serde(default)]
    pub telegram_bot_token: Option<String>,
}

impl CredentialsConfig {
    pub fn effective_openai_key(&self) -> Option<&str> {
        if let Some(key) = self
            .openai_api_key
            .as_deref()
            .map(str::trim)
            .filter(|k| !k.is_empty())
        {
            return Some(key);
        }
        for secret in self.profiles.values() {
            if let Some(key) = secret
                .api_key
                .as_deref()
                .map(str::trim)
                .filter(|k| !k.is_empty())
            {
                if key.starts_with("sk-proj-")
                    || (key.starts_with("sk-") && !key.starts_with("sk-ant-"))
                {
                    return Some(key);
                }
            }
        }
        None
    }

    pub fn effective_anthropic_key(&self) -> Option<&str> {
        if let Some(key) = self
            .anthropic_api_key
            .as_deref()
            .map(str::trim)
            .filter(|k| !k.is_empty())
        {
            return Some(key);
        }
        for secret in self.profiles.values() {
            if let Some(key) = secret
                .api_key
                .as_deref()
                .map(str::trim)
                .filter(|k| !k.is_empty())
            {
                if key.starts_with("sk-ant-") {
                    return Some(key);
                }
            }
        }
        None
    }

    pub fn effective_openai_oauth(&self) -> Option<&str> {
        for secret in self.profiles.values() {
            if let Some(token) = secret
                .access_token
                .as_deref()
                .map(str::trim)
                .filter(|t| !t.is_empty())
            {
                if token.split('.').count() == 3 {
                    return Some(token);
                }
            }
        }
        None
    }

    pub fn effective_anthropic_oauth(&self) -> Option<&str> {
        for secret in self.profiles.values() {
            if let Some(token) = secret
                .access_token
                .as_deref()
                .map(str::trim)
                .filter(|t| !t.is_empty())
            {
                if token.starts_with("sk-ant-oat") {
                    return Some(token);
                }
            }
        }
        None
    }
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
        Ok(figment.extract()?)
    }

    /// Fill in missing credential values from well-known environment variables.
    /// Call this after `load` / `load_from_path` to support `BRAVE_API_KEY`,
    /// `OPENAI_API_KEY`, `ANTHROPIC_API_KEY`, `GEMINI_API_KEY`, and
    /// `TELEGRAM_BOT_TOKEN` env vars as
    /// fallbacks when `credentials.toml` doesn't contain them.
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
        env_fallback(&mut self.telegram_bot_token, "TELEGRAM_BOT_TOKEN");
        if let Ok(secret) = std::env::var("RUSH_DINO_API_SECRET") {
            if !secret.is_empty() {
                self.api_secret = Some(secret);
            }
        }
        self
    }

    pub fn save_to_path(&self, path: &Path) -> Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }

        let serialized = toml::to_string(self).map_err(|e| {
            crate::AppError::Validation(format!("failed to serialize credentials: {e}"))
        })?;
        let tmp_path = path.with_extension("tmp");
        // The rename replaces the owner-only file created by `init`, so the
        // replacement must be owner-only from creation or secrets become
        // readable by other local users.
        let mut options = fs::OpenOptions::new();
        options.write(true).create(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
            options.mode(0o600);
            // `mode` only applies on creation; tighten a leftover tmp file too.
            if tmp_path.exists() {
                fs::set_permissions(&tmp_path, fs::Permissions::from_mode(0o600))?;
            }
        }
        std::io::Write::write_all(&mut options.open(&tmp_path)?, serialized.as_bytes())?;
        fs::rename(tmp_path, path)?;
        Ok(())
    }
}
