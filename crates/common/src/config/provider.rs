use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Provider {
    Ollama,
    OpenAI,
    OpenRouter,
    Anthropic,
    OpenCode,
    /// Vercel AI Gateway: an OpenAI-compatible router across many vendors' models.
    Vercel,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum AuthMethod {
    ApiKey,
    OAuth,
    None,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ProviderProfile {
    pub id: String,
    pub name: String,
    pub provider_kind: Provider,
    pub auth_method: AuthMethod,
    pub default_model: String,
    pub base_url: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct ProfileSecrets {
    pub api_key: Option<String>,
    pub access_token: Option<String>,
    pub refresh_token: Option<String>,
    pub token_expires_at: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProviderModelConfig {
    pub model: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OllamaConfig {
    pub base_url: String,
    pub model: String,
}

/// A provider profile to add, as the Settings form and `rushdino configure` submit it.
#[derive(Debug, Clone, Deserialize)]
pub struct NewProfile {
    pub name: String,
    pub provider_kind: Provider,
    pub auth_method: AuthMethod,
    pub default_model: String,
    pub base_url: Option<String>,
    pub api_key: Option<String>,
}

impl NewProfile {
    pub fn validate(&self) -> crate::Result<()> {
        use crate::AppError;
        if self.default_model.trim().is_empty() {
            return Err(AppError::Validation("default_model is required".to_owned()));
        }
        let has_key = !self
            .api_key
            .as_deref()
            .map(str::trim)
            .unwrap_or("")
            .is_empty();
        match self.provider_kind {
            Provider::OpenRouter => {
                if self.auth_method != AuthMethod::ApiKey || !has_key {
                    return Err(AppError::Validation(
                        "OpenRouter requires an API key".into(),
                    ));
                }
            }
            Provider::OpenCode => {
                if self.auth_method != AuthMethod::ApiKey || !has_key {
                    return Err(AppError::Validation("OpenCode requires an API key".into()));
                }
            }
            Provider::Vercel => {
                if self.auth_method != AuthMethod::ApiKey || !has_key {
                    return Err(AppError::Validation(
                        "Vercel AI Gateway requires an API key".into(),
                    ));
                }
            }
            Provider::Ollama => {
                if self.auth_method == AuthMethod::OAuth {
                    return Err(AppError::Validation(
                        "ollama profiles do not support OAuth".to_owned(),
                    ));
                }
            }
            Provider::OpenAI | Provider::Anthropic => match self.auth_method {
                AuthMethod::ApiKey if !has_key => {
                    return Err(AppError::Validation(
                        "API key is required for API-key profiles".to_owned(),
                    ));
                }
                AuthMethod::ApiKey | AuthMethod::OAuth => {}
                AuthMethod::None => {
                    return Err(AppError::Validation(
                        "provider profiles must use API key or OAuth authentication".to_owned(),
                    ));
                }
            },
        }
        Ok(())
    }

    /// Adds the profile under a new id and stores its key with the profile's secrets.
    pub fn add_to(
        self,
        id: String,
        config: &mut super::AppConfig,
        credentials: &mut super::CredentialsConfig,
    ) -> ProviderProfile {
        let profile = ProviderProfile {
            id: id.clone(),
            name: self.name,
            provider_kind: self.provider_kind,
            auth_method: self.auth_method,
            default_model: self.default_model,
            base_url: self.base_url,
        };
        config.profiles.push(profile.clone());
        if let Some(api_key) = self.api_key {
            credentials.profiles.insert(
                id,
                ProfileSecrets {
                    api_key: Some(api_key),
                    ..Default::default()
                },
            );
        }
        profile
    }
}
