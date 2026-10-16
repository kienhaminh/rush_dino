use std::{fs, path::Path};

use figment::{
    providers::{Env, Format, Serialized, Toml},
    Figment,
};

use super::AppConfig;
use crate::{error::Result, init};

impl AppConfig {
    pub fn load() -> Result<Self> {
        let home = init::default_home_dir();
        let config_path = home.join("config.toml");
        Self::load_from_path(&config_path)
    }

    pub fn load_from_path(path: &Path) -> Result<Self> {
        let mut config: Self = Figment::from(Serialized::defaults(Self::default()))
            .merge(Toml::file(path))
            .merge(Env::prefixed("RUSHDINO_").split("__"))
            .extract()
            .map_err(|error| with_recovery_hint(error, path))?;
        for tool in &mut config.capabilities.disabled_tools {
            if tool == "plan" {
                *tool = "workflow".to_owned();
            }
        }
        for skill in &mut config.capabilities.disabled_skills {
            if skill == "plan-orchestration" {
                *skill = "workflow-orchestration".to_owned();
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

#[cfg(test)]
#[path = "load_tests.rs"]
mod tests;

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
