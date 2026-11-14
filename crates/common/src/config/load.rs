use std::{fs, path::Path};

use figment::{
    providers::{Env, Format, Serialized, Toml},
    Figment,
};

use serde::Deserialize;

use super::{AppConfig, ChatModelChoice, LocalClisConfig};
use crate::{error::Result, init};

/// What older configs said about models before a profile stopped having a default one.
#[derive(Deserialize, Default)]
#[serde(default)]
struct LegacyModels {
    profiles: Vec<LegacyProfile>,
    chat_model_choice: Option<LegacyChoice>,
    openai: LegacyModel,
    anthropic: LegacyModel,
}

#[derive(Deserialize)]
struct LegacyProfile {
    id: String,
    #[serde(default)]
    default_model: Option<String>,
}

#[derive(Deserialize)]
struct LegacyChoice {
    profile_id: String,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct LegacyModel {
    model: String,
}

impl LegacyModels {
    /// The model `profile_id` used to run when nothing picked one.
    fn default_for(&self, profile_id: &str) -> Option<String> {
        let model = match profile_id.to_ascii_lowercase().as_str() {
            "openai" => Some(self.openai.model.as_str()),
            "anthropic" => Some(self.anthropic.model.as_str()),
            _ => self
                .profiles
                .iter()
                .find(|profile| profile.id == profile_id)
                .and_then(|profile| profile.default_model.as_deref()),
        }?;
        let model = model.trim();
        (!model.is_empty()).then(|| model.to_owned())
    }

    /// The chat choice that keeps an older config chatting with the model it used: the
    /// default model of the profile it picked, else of its first profile when it never picked.
    fn chat_model_choice(&self) -> Option<ChatModelChoice> {
        let profile_id = match &self.chat_model_choice {
            Some(choice) => choice.profile_id.clone(),
            None => self
                .profiles
                .iter()
                .find(|profile| profile.default_model.is_some())?
                .id
                .clone(),
        };
        Some(ChatModelChoice {
            model: self.default_for(&profile_id)?,
            profile_id,
        })
    }
}

impl AppConfig {
    pub fn load() -> Result<Self> {
        let home = init::default_home_dir();
        let config_path = home.join("config.toml");
        Self::load_from_path(&config_path)
    }

    pub fn load_from_path(path: &Path) -> Result<Self> {
        let supplied = Figment::new()
            .merge(Toml::file(path))
            .merge(Env::prefixed("RUSHDINO_").split("__"));
        let figment = Figment::from(Serialized::defaults(Self::default())).merge(supplied.clone());
        let mut config: Self =
            figment
                .extract()
                .map_err(|error| match unsupported_profile(&supplied, path) {
                    Some(message) => figment::Error::from(message),
                    None => with_recovery_hint(error, path),
                })?;
        if config.chat_model_choice.is_none() {
            config.chat_model_choice = figment
                .extract::<LegacyModels>()
                .unwrap_or_default()
                .chat_model_choice();
        }
        if config.local_clis == LocalClisConfig::default() {
            if let Ok(legacy) = figment.extract::<LegacyClis>() {
                config.local_clis = legacy.coding_agents;
            }
        }
        Ok(config)
    }

    pub fn save_to_path(&self, path: &Path) -> Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let serialized = toml::to_string(self)
            .map_err(|e| crate::AppError::Validation(format!("failed to serialize config: {e}")))?;
        let tmp_path = path.with_extension("tmp");
        fs::write(&tmp_path, &serialized)?;
        fs::rename(&tmp_path, path)?;
        Ok(())
    }
}

/// The `[coding_agents]` section configs carried before external coding agents were removed.
#[derive(Deserialize)]
struct LegacyClis {
    #[serde(default)]
    coding_agents: LocalClisConfig,
}

#[cfg(test)]
#[path = "load_tests.rs"]
mod tests;

/// Names the first saved profile whose provider kind this build does not have.
fn unsupported_profile(supplied: &Figment, path: &Path) -> Option<String> {
    #[derive(Deserialize)]
    struct SavedProfile {
        id: String,
        provider_kind: String,
    }
    let saved: Vec<SavedProfile> = supplied.extract_inner("profiles").ok()?;
    let profile = saved.into_iter().find(|profile| {
        let kind = serde::de::value::StrDeserializer::<serde::de::value::Error>::new(
            &profile.provider_kind,
        );
        super::Provider::deserialize(kind).is_err()
    })?;
    Some(format!(
        "provider profile \"{}\" uses provider_kind \"{}\", which is no longer supported. \
         Remove that [[profiles]] entry from {}, then add a supported provider with \
         `rushdino configure --provider`",
        profile.id,
        profile.provider_kind,
        path.display()
    ))
}

fn with_recovery_hint(error: figment::Error, path: &Path) -> figment::Error {
    let from_file = matches!(
        error
            .metadata
            .as_ref()
            .and_then(|metadata| metadata.source.as_ref()),
        Some(figment::Source::File(_))
    );
    if !from_file {
        return error;
    }
    figment::Error::from(format!(
        "{error}. Fix {} by hand, or move it aside and run `rushdino init` to write a fresh one",
        path.display()
    ))
}
