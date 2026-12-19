//! Account identity is the server profile id, never a provider name or an email.
//! A CLI has its own login slot. Its status does not prove which OAuth account owns it.
use rushdino_common::{
    config::{AuthMethod, Provider, ProviderProfile, RemoteMode},
    AppConfig, CredentialsConfig,
};

use crate::provider_profiles::saved_access_token;

pub(crate) struct ServerCli {
    pub id: &'static str,
    pub profile_id: &'static str,
    pub provider: Provider,
    pub name: &'static str,
}

pub(crate) static SERVER_CLIS: [ServerCli; 4] = [
    ServerCli {
        id: "codex",
        profile_id: "cli:codex",
        provider: Provider::OpenAI,
        name: "Codex CLI",
    },
    ServerCli {
        id: "claude",
        profile_id: "cli:claude",
        provider: Provider::Anthropic,
        name: "Claude Code",
    },
    ServerCli {
        id: "antigravity",
        profile_id: "cli:antigravity",
        provider: Provider::Antigravity,
        name: "Antigravity",
    },
    ServerCli {
        id: "opencode",
        profile_id: "cli:opencode",
        provider: Provider::OpenCode,
        name: "OpenCode CLI",
    },
];

/// Authentication records belonging to a provider. The profile id, and not a display
/// label, keys the account's model choice, credentials and quota. A CLI login remains
/// independent until the backend can establish a shared account identity.
pub(crate) struct ProviderAccounts<'a> {
    pub cli: &'static ServerCli,
    subscriptions: Vec<&'a ProviderProfile>,
    selected_cli: bool,
}

impl<'a> ProviderAccounts<'a> {
    pub fn all(config: &'a AppConfig) -> impl Iterator<Item = Self> + 'a {
        let selected = config
            .chat_model_choice
            .as_ref()
            .map(|choice| choice.profile_id.as_str());
        SERVER_CLIS.iter().map(move |cli| {
            let subscriptions = config
                .profiles
                .iter()
                .filter(|profile| {
                    profile.provider_kind == cli.provider
                        && profile.provider_kind.signs_in_only()
                        && profile.auth_method == AuthMethod::OAuth
                })
                .collect();
            Self {
                cli,
                subscriptions,
                selected_cli: selected == Some(cli.profile_id),
            }
        })
    }

    /// A pending OAuth flow must not remove the working CLI from the model picker.
    pub fn offer_cli(&self, credentials: &CredentialsConfig) -> bool {
        self.selected_cli
            || !self.subscriptions.iter().any(|p| {
                p.require_usable().is_ok() && saved_access_token(credentials, &p.id).is_some()
            })
    }

    pub fn track_cli(&self, credentials: &CredentialsConfig, remote: RemoteMode) -> bool {
        self.selected_cli || (remote == RemoteMode::Off && self.offer_cli(credentials))
    }
}

/// Try the selected account first. A legacy CLI default prefers direct subscriptions
/// for that provider. Explicit per-bot profile pins bypass Auto entirely.
pub(super) fn auto_candidates(config: &AppConfig) -> Vec<&str> {
    let selected = config
        .chat_model_choice
        .as_ref()
        .map(|choice| choice.profile_id.as_str());
    let mut preferred = Vec::new();
    let mut others = Vec::new();
    let mut fallback = Vec::new();
    for accounts in ProviderAccounts::all(config) {
        // OpenCode supports foreground bootstrap separately, not inherited subscriptions.
        if accounts.cli.provider == Provider::OpenCode {
            continue;
        }
        for profile in accounts.subscriptions {
            if accounts.selected_cli || selected == Some(profile.id.as_str()) {
                preferred.push(profile.id.as_str());
            } else {
                others.push(profile.id.as_str());
            }
        }
        if accounts.selected_cli {
            preferred.push(accounts.cli.profile_id);
        } else if config.remote.mode == RemoteMode::Off {
            fallback.push(accounts.cli.profile_id);
        }
    }
    preferred.extend(others);
    preferred.extend(fallback);
    preferred
}

#[cfg(test)]
mod tests {
    use super::*;
    use rushdino_common::config::{ChatModelChoice, ProfileSecrets};

    #[test]
    fn auto_preserves_distinct_profiles_with_the_same_name_and_prioritizes_direct_auth() {
        let account = |id: &str, provider_kind| ProviderProfile {
            id: id.into(),
            name: "Same label".into(),
            provider_kind,
            auth_method: AuthMethod::OAuth,
            base_url: None,
        };
        let mut config = AppConfig {
            profiles: vec![
                account("work", Provider::Anthropic),
                account("personal", Provider::Anthropic),
                account("other", Provider::OpenAI),
            ],
            ..Default::default()
        };
        let select = |id: &str| {
            Some(ChatModelChoice {
                profile_id: id.into(),
                model: "model".into(),
            })
        };
        config.chat_model_choice = select("personal");
        assert_eq!(
            &auto_candidates(&config)[..3],
            ["personal", "other", "work"]
        );
        config.chat_model_choice = select("cli:claude");
        config.remote.mode = RemoteMode::Edge;
        assert_eq!(
            auto_candidates(&config),
            ["work", "personal", "cli:claude", "other"]
        );

        let mut credentials = CredentialsConfig::default();
        credentials.profiles.insert(
            "work".into(),
            ProfileSecrets {
                access_token: Some("fixture".into()),
                ..Default::default()
            },
        );
        let offered = |config: &AppConfig| {
            ProviderAccounts::all(config)
                .filter(|a| a.offer_cli(&credentials))
                .map(|a| a.cli.id)
                .collect::<Vec<_>>()
        };
        assert!(offered(&config).contains(&"claude"));
        config.chat_model_choice = select("work");
        assert!(!offered(&config).contains(&"claude"));
        assert!(offered(&config).contains(&"codex"));
    }
}
