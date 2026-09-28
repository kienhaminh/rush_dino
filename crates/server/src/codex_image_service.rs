use std::{
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use rushdino_common::{
    config::{AuthMethod, Provider, ProviderProfile},
    provider_failure::{ProviderErrorKind, ProviderFailure},
    AppConfig, AppError, CredentialsConfig, Result,
};
use serde_json::Value;
use tokio::sync::Mutex;

use crate::{
    codex_images::{self, CodexImageAuth},
    coding_agents::CodingAgentProbe,
};

pub(crate) struct CodexImageService {
    config_path: PathBuf,
    credentials_path: PathBuf,
    active: Mutex<()>,
}

impl CodexImageService {
    pub fn new(config_path: PathBuf, credentials_path: PathBuf) -> Self {
        Self {
            config_path,
            credentials_path,
            active: Mutex::new(()),
        }
    }

    fn source(&self) -> Result<Option<(ProviderProfile, CredentialsConfig)>> {
        let config = AppConfig::load_from_path(&self.config_path)?;
        let credentials = CredentialsConfig::load_from_path(&self.credentials_path)
            .map_err(|_| reconnect("credentials could not be loaded"))?;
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

    pub async fn available(&self) -> Result<bool> {
        Ok(cfg!(target_os = "macos") && self.source()?.is_some())
    }

    async fn auth(&self) -> Result<CodexImageAuth> {
        let _lock = crate::provider_runtime::OPENAI_OAUTH_REFRESH_LOCK
            .lock()
            .await;
        let (profile, mut credentials) = self
            .source()?
            .ok_or_else(|| reconnect("no connected OpenAI OAuth profile"))?;
        let secret = credentials
            .profiles
            .get_mut(&profile.id)
            .expect("selected OAuth profile");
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
                .ok_or_else(|| reconnect("OAuth has expired"))?;
            let client = reqwest::Client::builder()
                .timeout(std::time::Duration::from_secs(15))
                .build()
                .map_err(|_| reconnect("OAuth refresh is unavailable"))?;
            let tokens = rushdino_auth::refresh_access_token(&client, refresh)
                .await
                .map_err(|_| reconnect("OAuth could not be refreshed"))?;
            secret.access_token = Some(tokens.access_token);
            secret.refresh_token = Some(tokens.refresh_token);
            secret.token_expires_at = Some(tokens.expires_at);
            let updated = secret.clone();
            let mut latest = CredentialsConfig::load_from_path(&self.credentials_path)
                .map_err(|_| reconnect("credentials could not be loaded"))?;
            latest.profiles.insert(profile.id.clone(), updated);
            latest.save_to_path(&self.credentials_path)?;
        }
        let token = credentials.profiles[&profile.id]
            .access_token
            .as_deref()
            .unwrap_or_default()
            .trim();
        let part = token
            .split('.')
            .nth(1)
            .ok_or_else(|| reconnect("OAuth token is invalid"))?;
        let decoded = URL_SAFE_NO_PAD
            .decode(part)
            .map_err(|_| reconnect("OAuth token is invalid"))?;
        let claims: Value =
            serde_json::from_slice(&decoded).map_err(|_| reconnect("OAuth token is invalid"))?;
        let auth = &claims["https://api.openai.com/auth"];
        let account = auth["chatgpt_account_id"]
            .as_str()
            .filter(|id| !id.is_empty())
            .ok_or_else(|| reconnect("OAuth account is unavailable"))?;
        Ok(CodexImageAuth {
            access_token: token.to_owned(),
            account_id: account.to_owned(),
            plan_type: auth["chatgpt_plan_type"].as_str().map(str::to_owned),
        })
    }

    pub async fn generate(
        &self,
        probe: &CodingAgentProbe,
        request: rushdino_agent::system_broker::ImageGenerationRequest,
    ) -> Result<Vec<u8>> {
        if !cfg!(target_os = "macos") {
            return Err(unavailable(
                "Codex image generation requires macOS process confinement",
            ));
        }
        let _active = self.active.lock().await;
        let auth = self.auth().await?;
        let config = AppConfig::load_from_path(&self.config_path)?;
        let configured = CodingAgentProbe::from_config(&config.coding_agents);
        let binary = configured.locate("codex").or_else(|| probe.locate("codex"))
            .ok_or_else(|| unavailable("Codex CLI is required for OpenAI OAuth image generation. Install Codex CLI, then retry."))?;
        codex_images::generate(
            Path::new(&binary),
            auth,
            &request.prompt,
            &request.resolution,
            request.aspect_ratio.as_deref(),
        )
        .await
    }
}

fn reconnect(reason: &str) -> AppError {
    AppError::ProviderFailed(ProviderFailure {
        kind: ProviderErrorKind::Rejected,
        http_status: Some(401),
        message: format!("Codex image generation: {reason}. Connect OpenAI again in Settings."),
    })
}

fn unavailable(message: &str) -> AppError {
    AppError::ProviderFailed(ProviderFailure {
        kind: ProviderErrorKind::Unavailable,
        http_status: None,
        message: message.into(),
    })
}
