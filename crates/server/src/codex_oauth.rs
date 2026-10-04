use std::{
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};

use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use rushdino_common::{
    config::{AuthMethod, Provider, ProviderProfile},
    provider_failure::{ProviderErrorKind, ProviderFailure},
    AppConfig, AppError, CredentialsConfig, Result,
};
use serde_json::Value;

pub(crate) struct CodexOAuthSource {
    config_path: PathBuf,
    credentials_path: PathBuf,
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(crate) struct CodexOAuthAuth {
    pub access_token: String,
    pub account_id: String,
    pub plan_type: Option<String>,
}

impl CodexOAuthSource {
    pub(crate) fn new(config_path: PathBuf, credentials_path: PathBuf) -> Self {
        Self {
            config_path,
            credentials_path,
        }
    }

    pub(crate) fn has_connected_profile(&self, feature: &str) -> Result<bool> {
        Ok(self.selected(feature)?.is_some())
    }

    fn selected(&self, feature: &str) -> Result<Option<(ProviderProfile, CredentialsConfig)>> {
        let config = AppConfig::load_from_path(&self.config_path)?;
        let credentials = CredentialsConfig::load_from_path(&self.credentials_path)
            .map_err(|_| reconnect(feature, "credentials could not be loaded"))?;
        let mut profiles: Vec<_> = config
            .profiles
            .iter()
            .filter(|profile| {
                profile.provider_kind == Provider::OpenAI
                    && profile.auth_method == AuthMethod::OAuth
                    && credentials
                        .profiles
                        .get(&profile.id)
                        .and_then(|secret| secret.access_token.as_deref())
                        .is_some_and(|token| !token.trim().is_empty())
            })
            .collect();
        profiles.sort_by(|a, b| {
            let a_default = config.default_profile_id.as_deref() == Some(&a.id);
            let b_default = config.default_profile_id.as_deref() == Some(&b.id);
            b_default.cmp(&a_default).then_with(|| a.id.cmp(&b.id))
        });
        Ok(profiles
            .first()
            .map(|profile| ((*profile).clone(), credentials)))
    }

    pub(crate) async fn auth(&self, feature: &str) -> Result<CodexOAuthAuth> {
        let _lock = crate::provider_runtime::OPENAI_OAUTH_REFRESH_LOCK
            .lock()
            .await;
        let (profile, mut credentials) = self
            .selected(feature)?
            .ok_or_else(|| reconnect(feature, "no connected OpenAI OAuth profile"))?;
        let secret = credentials
            .profiles
            .get(&profile.id)
            .cloned()
            .ok_or_else(|| reconnect(feature, "OAuth credentials are unavailable"))?;
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs() as i64;
        if secret.token_expires_at.is_some_and(|expiry| expiry <= now) {
            let refresh = secret
                .refresh_token
                .as_deref()
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .ok_or_else(|| reconnect(feature, "OAuth has expired"))?;
            let client = reqwest::Client::builder()
                .timeout(std::time::Duration::from_secs(15))
                .build()
                .map_err(|_| reconnect(feature, "OAuth refresh is unavailable"))?;
            let tokens = rushdino_auth::refresh_access_token(&client, refresh)
                .await
                .map_err(|_| reconnect(feature, "OAuth could not be refreshed"))?;
            let mut latest = CredentialsConfig::load_from_path(&self.credentials_path)
                .map_err(|_| reconnect(feature, "credentials could not be loaded"))?;
            let latest_secret = latest
                .profiles
                .get(&profile.id)
                .ok_or_else(|| reconnect(feature, "OAuth credentials changed"))?;
            if latest_secret.refresh_token.as_deref() == Some(refresh) {
                let target = latest
                    .profiles
                    .get_mut(&profile.id)
                    .expect("selected OAuth profile remains present");
                target.access_token = Some(tokens.access_token);
                target.refresh_token = Some(tokens.refresh_token);
                target.token_expires_at = Some(tokens.expires_at);
                latest
                    .save_to_path(&self.credentials_path)
                    .map_err(|_| reconnect(feature, "refreshed credentials could not be saved"))?;
                credentials = latest;
            } else {
                credentials = latest;
            }
        }
        let token = credentials
            .profiles
            .get(&profile.id)
            .and_then(|secret| secret.access_token.as_deref())
            .map(str::trim)
            .filter(|token| !token.is_empty())
            .ok_or_else(|| reconnect(feature, "OAuth access token is unavailable"))?;
        if token.len() > 64 * 1024 {
            return Err(reconnect(feature, "OAuth token is invalid"));
        }
        let part = token
            .split('.')
            .nth(1)
            .ok_or_else(|| reconnect(feature, "OAuth token is invalid"))?;
        let decoded = URL_SAFE_NO_PAD
            .decode(part)
            .map_err(|_| reconnect(feature, "OAuth token is invalid"))?;
        let claims: Value = serde_json::from_slice(&decoded)
            .map_err(|_| reconnect(feature, "OAuth token is invalid"))?;
        let auth = &claims["https://api.openai.com/auth"];
        let account = auth["chatgpt_account_id"]
            .as_str()
            .filter(|id| !id.is_empty() && id.len() <= 1024)
            .ok_or_else(|| reconnect(feature, "OAuth account is unavailable"))?;
        let plan_type = auth["chatgpt_plan_type"]
            .as_str()
            .filter(|value| value.len() <= 128)
            .map(str::to_owned);
        Ok(CodexOAuthAuth {
            access_token: token.to_owned(),
            account_id: account.to_owned(),
            plan_type,
        })
    }
}

fn reconnect(feature: &str, reason: &str) -> AppError {
    AppError::ProviderFailed(ProviderFailure {
        kind: ProviderErrorKind::Rejected,
        http_status: Some(401),
        message: format!("Codex {feature}: {reason}. Connect OpenAI again in Settings."),
    })
}
