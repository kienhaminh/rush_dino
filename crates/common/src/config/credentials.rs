use std::{
    collections::HashMap,
    fs,
    path::Path,
    sync::atomic::{AtomicU64, Ordering},
};

use serde::{Deserialize, Serialize};

use super::{AuthMethod, McpOAuthClient, McpOAuthGrant, ProfileSecrets, Provider, ProviderProfile};
use crate::{error::Result, init, AppError};

static CREDENTIALS_WRITE_GEN: AtomicU64 = AtomicU64::new(0);

/// The single-bot Telegram token key used up to v0.1.3.
const LEGACY_TELEGRAM_TOKEN_KEY: &str = "telegram_bot_token";
/// Main's bot id, which owned the single-bot Telegram connection.
const MAIN_TELEGRAM_BOT: &str = "main";

/// Sentinel used when returning masked credential fields over the API or ignoring unchanged values on PATCH.
pub const REDACTED_SECRET: &str = "***";

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CredentialsConfig {
    #[serde(default)]
    pub profiles: HashMap<String, ProfileSecrets>,
    #[serde(default)]
    pub telegram_bot_tokens: HashMap<String, String>,
    /// TinyFish API key for web search (TinySearch).
    pub tinyfish_api_key: Option<String>,
    pub typesafe_api_key: Option<String>,
    /// Gemini API key for image generation.
    pub gemini_api_key: Option<String>,
    /// Optional OpenAI API key used only for Decisions enrichment.
    pub openai_decisions_api_key: Option<String>,
    /// The operator's HMAC-SHA256 API secret (hex-encoded 256-bit key). `rushdino init` or the
    /// server's first start writes it when it is missing (ADR 0063).
    pub api_secret: Option<String>,
    /// OAuth clients the operator registered themselves, by authorization server issuer.
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub mcp_oauth_clients: HashMap<String, McpOAuthClient>,
    /// MCP connector sign-ins, by connector name. Only the connector routes write them.
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub mcp_oauth: HashMap<String, McpOAuthGrant>,
}

impl CredentialsConfig {
    /// The secret `method` uses for `kind`: the first matching profile's.
    pub fn secret_for<'a>(
        &'a self,
        profiles: &[ProviderProfile],
        kind: &Provider,
        method: &AuthMethod,
    ) -> Option<&'a str> {
        profiles
            .iter()
            .filter(|profile| profile.provider_kind == *kind && profile.auth_method == *method)
            .find_map(|profile| {
                let secrets = self.profiles.get(&profile.id)?;
                non_empty(match method {
                    AuthMethod::ApiKey => secrets.api_key.as_ref(),
                    AuthMethod::OAuth => secrets.access_token.as_ref(),
                    AuthMethod::Cli => None,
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

fn decisions_env_key(
    dedicated: Option<String>,
    openai: Option<String>,
    base_url: Option<String>,
) -> Option<String> {
    let usable = |value: Option<String>| value.filter(|v| !v.trim().is_empty());
    usable(dedicated).or_else(|| {
        let base = base_url.as_deref().unwrap_or_default().trim();
        if base.is_empty()
            || base == "https://api.openai.com/v1"
            || base == "https://api.openai.com/v1/"
        {
            usable(openai)
        } else {
            None
        }
    })
}

impl CredentialsConfig {
    pub fn load() -> Result<Self> {
        let home = init::default_home_dir();
        let path = home.join("credentials.toml");
        Ok(Self::load_from_path(&path)?.with_env_fallbacks())
    }

    /// Monotonic counter incremented whenever [`Self::save_to_path`] persists credentials in-process.
    pub fn write_generation() -> u64 {
        CREDENTIALS_WRITE_GEN.load(Ordering::Acquire)
    }

    pub fn load_from_path(path: &Path) -> Result<Self> {
        let raw = match fs::read_to_string(path) {
            Ok(raw) => raw,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok(Self::default());
            }
            Err(error) => return Err(error.into()),
        };
        let mut credentials: Self = toml::from_str(&raw).map_err(|error| {
            AppError::Config(Box::new(figment::Error::from(format!(
                "failed to parse credentials at {}: {error}",
                path.display()
            ))))
        })?;
        if raw.contains(LEGACY_TELEGRAM_TOKEN_KEY) {
            #[derive(Deserialize)]
            struct LegacyTelegramToken {
                telegram_bot_token: Option<String>,
            }
            if let Ok(legacy) = toml::from_str::<LegacyTelegramToken>(&raw) {
                credentials.adopt_legacy_telegram_token(legacy.telegram_bot_token);
            }
        }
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
    /// Call after loading to apply tool-key environment fallbacks. Decisions accepts a dedicated
    /// key, or `OPENAI_API_KEY` only when `OPENAI_BASE_URL` names the default official endpoint.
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
        env_fallback(&mut self.tinyfish_api_key, "TINYFISH_API_KEY");
        env_fallback(&mut self.typesafe_api_key, "TYPESAFE_API_KEY");
        env_fallback(&mut self.gemini_api_key, "GEMINI_API_KEY");
        if non_empty(self.openai_decisions_api_key.as_ref()).is_none() {
            self.openai_decisions_api_key = decisions_env_key(
                std::env::var("OPENAI_DECISIONS_API_KEY").ok(),
                std::env::var("OPENAI_API_KEY").ok(),
                std::env::var("OPENAI_BASE_URL").ok(),
            );
        }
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
        let _lock = super::lock_config(&path.with_file_name("config.toml"))?;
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
        let tmp_path = path.with_extension(format!("{:032x}.tmp", rand::random::<u128>()));
        // The rename replaces the owner-only file created by `init`, so the
        // replacement must be owner-only from creation or secrets become
        // readable by other local users.
        let write_result = (|| -> Result<()> {
            let mut options = fs::OpenOptions::new();
            options.write(true).create_new(true);
            #[cfg(windows)]
            crate::windows_permissions::credential_file_options(&mut options);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                options.mode(0o600);
            }
            let mut file = options.open(&tmp_path)?;
            #[cfg(windows)]
            {
                crate::windows_permissions::secure_file(&file)?;
            }
            std::io::Write::write_all(&mut file, serialized.as_bytes())?;
            file.sync_all()?;
            drop(file);
            fs::rename(&tmp_path, path)?;
            #[cfg(windows)]
            crate::windows_permissions::secure_existing_file(path)?;
            Ok(())
        })();
        if write_result.is_err() {
            let _ = fs::remove_file(&tmp_path);
        } else {
            CREDENTIALS_WRITE_GEN.fetch_add(1, Ordering::Release);
        }
        write_result
    }

    /// Every non-empty credential secret held in this config, trimmed for redaction matching.
    pub fn secret_values(&self) -> Vec<String> {
        let mut secrets = Vec::new();
        for key in [
            self.tinyfish_api_key.as_ref(),
            self.typesafe_api_key.as_ref(),
            self.gemini_api_key.as_ref(),
            self.openai_decisions_api_key.as_ref(),
            self.api_secret.as_ref(),
        ] {
            if let Some(value) = non_empty(key) {
                secrets.push(value.to_owned());
            }
        }
        for profile in self.profiles.values() {
            for key in [
                profile.api_key.as_ref(),
                profile.access_token.as_ref(),
                profile.refresh_token.as_ref(),
            ] {
                if let Some(value) = non_empty(key) {
                    secrets.push(value.to_owned());
                }
            }
        }
        for token in self.telegram_bot_tokens.values() {
            let trimmed = token.trim();
            if !trimmed.is_empty() {
                secrets.push(trimmed.to_owned());
            }
        }
        for client in self.mcp_oauth_clients.values() {
            if let Some(secret) = non_empty(client.client_secret.as_ref()) {
                secrets.push(secret.to_owned());
            }
        }
        for grant in self.mcp_oauth.values() {
            secrets.extend(grant.secrets().map(str::to_owned));
        }
        secrets
    }

    /// Serializes credentials with all secret fields masked by [`REDACTED_SECRET`], preserving non-secret
    /// metadata such as `token_expires_at`.
    pub fn masked_json(&self) -> serde_json::Value {
        let mut value = serde_json::to_value(self)
            .unwrap_or_else(|_| serde_json::Value::Object(Default::default()));
        let top_level_secret_fields = [
            "tinyfish_api_key",
            "typesafe_api_key",
            "gemini_api_key",
            "openai_decisions_api_key",
            "api_secret",
        ];
        let profile_secret_fields = ["api_key", "access_token", "refresh_token"];

        if let serde_json::Value::Object(ref mut map) = value {
            for field in &top_level_secret_fields {
                if let Some(entry) = map.get_mut(*field) {
                    if !entry.is_null() {
                        *entry = serde_json::Value::String(REDACTED_SECRET.to_owned());
                    }
                }
            }
            if let Some(serde_json::Value::Object(ref mut profiles_map)) = map.get_mut("profiles") {
                for profile_entry in profiles_map.values_mut() {
                    if let serde_json::Value::Object(ref mut profile) = profile_entry {
                        for field in &profile_secret_fields {
                            if let Some(entry) = profile.get_mut(*field) {
                                if !entry.is_null() {
                                    *entry = serde_json::Value::String(REDACTED_SECRET.to_owned());
                                }
                            }
                        }
                    }
                }
            }
            if let Some(serde_json::Value::Object(ref mut tokens_map)) =
                map.get_mut("telegram_bot_tokens")
            {
                for entry in tokens_map.values_mut() {
                    if !entry.is_null() {
                        *entry = serde_json::Value::String(REDACTED_SECRET.to_owned());
                    }
                }
            }
            for (section, fields) in [
                ("mcp_oauth_clients", &["client_secret"][..]),
                (
                    "mcp_oauth",
                    &["access_token", "refresh_token", "client_secret"][..],
                ),
            ] {
                let Some(serde_json::Value::Object(entries)) = map.get_mut(section) else {
                    continue;
                };
                for entry in entries.values_mut() {
                    let serde_json::Value::Object(entry) = entry else {
                        continue;
                    };
                    for field in fields {
                        if let Some(value) = entry.get_mut(*field) {
                            if !value.is_null() {
                                *value = serde_json::Value::String(REDACTED_SECRET.to_owned());
                            }
                        }
                    }
                }
            }
        }
        value
    }
}

#[cfg(test)]
#[path = "credentials_tests.rs"]
mod tests;
