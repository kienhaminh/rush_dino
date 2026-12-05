use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Provider {
    OpenAI,
    OpenRouter,
    Anthropic,
    Antigravity,
    OpenCode,
    /// Vercel AI Gateway: an OpenAI-compatible router across many vendors' models.
    Vercel,
}

impl Provider {
    /// OpenAI and Anthropic connect only by subscription sign-in or a ready local CLI, never by API key.
    pub fn signs_in_only(&self) -> bool {
        matches!(self, Provider::OpenAI | Provider::Anthropic)
    }

    pub fn display_name(&self) -> &'static str {
        match self {
            Provider::OpenAI => "OpenAI",
            Provider::Anthropic => "Anthropic",
            Provider::Antigravity => "Antigravity",
            Provider::OpenRouter => "OpenRouter",
            Provider::OpenCode => "OpenCode",
            Provider::Vercel => "Vercel AI Gateway",
        }
    }

    /// Whether `kind` may connect with `auth_method`.
    pub fn check_connection(&self, auth_method: &AuthMethod) -> std::result::Result<(), String> {
        match (self, auth_method) {
            (Provider::Antigravity, AuthMethod::Cli) => Ok(()),
            (Provider::Antigravity, _) => Err(
                "Antigravity connects only through the local `agy` CLI (sign in with `agy` on this machine)."
                    .to_owned(),
            ),
            (Provider::OpenAI | Provider::Anthropic, AuthMethod::OAuth | AuthMethod::Cli) => Ok(()),
            (Provider::OpenAI | Provider::Anthropic, AuthMethod::ApiKey) => Err(format!(
                "{} connects only by subscription sign-in or local CLI, not an API key. \
                 Sign in from Settings › Providers in the RushDino desktop app.",
                self.display_name()
            )),
            (Provider::OpenRouter | Provider::Vercel, AuthMethod::ApiKey) => Ok(()),
            (Provider::OpenRouter | Provider::Vercel, _) => {
                Err(format!("{} requires API-key authentication.", self.display_name()))
            }
            (Provider::OpenCode, AuthMethod::ApiKey | AuthMethod::Cli) => Ok(()),
            (Provider::OpenCode, AuthMethod::OAuth) => {
                Err("OpenCode connects by API key or local `opencode` CLI.".to_owned())
            }
        }
    }
}

pub const CLI_PROFILE_PREFIX: &str = "cli:";

pub fn is_cli_profile_id(id: &str) -> bool {
    id.starts_with(CLI_PROFILE_PREFIX)
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum AuthMethod {
    ApiKey,
    OAuth,
    Cli,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ProviderProfile {
    pub id: String,
    pub name: String,
    pub provider_kind: Provider,
    pub auth_method: AuthMethod,
    pub base_url: Option<String>,
}

impl ProviderProfile {
    /// Fails, telling the operator to sign in, when this saved profile is an OpenAI or Anthropic
    /// API-key connection: such a profile still loads but is never used.
    pub fn require_usable(&self) -> crate::Result<()> {
        if self.is_test_mock() {
            return Ok(());
        }
        self.provider_kind
            .check_connection(&self.auth_method)
            .map_err(crate::AppError::Provider)?;
        if self.provider_kind.signs_in_only() && self.auth_method == AuthMethod::OAuth {
            self.sign_in_endpoint().map_err(crate::AppError::Provider)?;
        }
        Ok(())
    }
}

impl ProviderProfile {
    /// Where a subscription sign-in token may go: `None` for the provider's official endpoint,
    /// or a test build's loopback mock. A saved base URL naming any other host is refused.
    pub fn sign_in_endpoint(&self) -> std::result::Result<Option<String>, String> {
        let Some(url) = self
            .base_url
            .as_deref()
            .map(str::trim)
            .filter(|u| !u.is_empty())
        else {
            return Ok(None);
        };
        if self.is_test_mock() {
            return Ok(Some(url.to_owned()));
        }
        let hosts: &[&str] = match self.provider_kind {
            Provider::Anthropic => &["api.anthropic.com"],
            Provider::OpenAI => &["chatgpt.com", "api.openai.com"],
            _ => return Ok(Some(url.to_owned())),
        };
        let official = reqwest::Url::parse(url).is_ok_and(|parsed| {
            parsed.scheme() == "https"
                && parsed.username().is_empty()
                && parsed.password().is_none()
                && parsed.port().is_none()
                && parsed.host_str().is_some_and(|host| hosts.contains(&host))
        });
        if official {
            Ok(None)
        } else {
            Err(format!(
                "{} sign-in connects only to {} over HTTPS; remove the custom base URL \
                 from profile '{}'.",
                self.provider_kind.display_name(),
                hosts.join(" or "),
                self.name
            ))
        }
    }
}

impl ProviderProfile {
    /// Test builds stand a loopback mock in for an OpenAI or Anthropic sign-in account that serves
    /// any model; always false in shipped builds, and never true for an API key.
    pub fn is_test_mock(&self) -> bool {
        #[cfg(feature = "test-support")]
        {
            self.provider_kind.signs_in_only()
                && self.auth_method == AuthMethod::OAuth
                && self.base_url.as_deref().is_some_and(is_loopback_url)
        }
        #[cfg(not(feature = "test-support"))]
        {
            false
        }
    }
}

/// Whether `url` is a plain-HTTP loopback address, the only place a test mock may listen.
#[cfg(feature = "test-support")]
pub fn is_loopback_url(url: &str) -> bool {
    // Parsed, not prefix-matched: `http://localhost:9@evil.example` is evil.example.
    let Ok(url) = reqwest::Url::parse(url.trim()) else {
        return false;
    };
    url.scheme() == "http"
        && url.username().is_empty()
        && url.password().is_none()
        && matches!(url.host_str(), Some("127.0.0.1" | "localhost"))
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

/// A provider profile to add, as the Settings form and `rushdino configure` submit it.
#[derive(Debug, Clone, Deserialize)]
pub struct NewProfile {
    pub name: String,
    pub provider_kind: Provider,
    pub auth_method: AuthMethod,
    pub base_url: Option<String>,
    pub api_key: Option<String>,
}

impl NewProfile {
    pub fn validate(&self) -> crate::Result<()> {
        use crate::AppError;
        if self.auth_method == AuthMethod::Cli || self.provider_kind == Provider::Antigravity {
            return Err(AppError::Validation(
                "Local CLI providers are discovered automatically and cannot be added manually"
                    .into(),
            ));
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
            Provider::OpenAI | Provider::Anthropic => self
                .provider_kind
                .check_connection(&self.auth_method)
                .map_err(AppError::Validation)?,
            Provider::Antigravity => unreachable!("handled above"),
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

#[cfg(test)]
#[path = "provider_tests.rs"]
mod tests;
