use std::path::PathBuf;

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
        profiles.sort_by(|a, b| a.id.cmp(&b.id));
        Ok(profiles
            .first()
            .map(|profile| ((*profile).clone(), credentials)))
    }

    pub(crate) async fn auth(&self, feature: &str) -> Result<CodexOAuthAuth> {
        let (profile, mut credentials) = self
            .selected(feature)?
            .ok_or_else(|| reconnect(feature, "no connected OpenAI OAuth profile"))?;
        let token =
            rushdino_auth::valid_access_token(&profile, &mut credentials, &self.credentials_path)
                .await
                .map_err(|_| reconnect(feature, "OAuth has expired"))?;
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
            access_token: token,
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
