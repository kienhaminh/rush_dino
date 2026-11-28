pub mod types;
pub use types::*;

use std::path::{Path, PathBuf};

use thiserror::Error;

#[derive(Debug, Error)]
pub enum PolicyError {
    #[error("failed to read policy file {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("failed to parse policy file {path}: {source}")]
    Parse {
        path: PathBuf,
        #[source]
        source: serde_yaml::Error,
    },
    #[error("{0}")]
    Policy(String),
}

impl SandboxPolicy {
    /// Loads a YAML `SandboxPolicy`, expanding leading `~` in filesystem rules.
    pub fn load(path: &Path) -> Result<Self, PolicyError> {
        let raw = std::fs::read_to_string(path).map_err(|source| PolicyError::Io {
            path: path.to_owned(),
            source,
        })?;

        let mut policy: SandboxPolicy =
            serde_yaml::from_str(&raw).map_err(|source| PolicyError::Parse {
                path: path.to_owned(),
                source,
            })?;

        expand_tilde_in_policy(&mut policy)?;

        Ok(policy)
    }

    pub fn load_for_agent(agents_dir: &Path, agent_id: &str) -> Result<Option<Self>, PolicyError> {
        let policy_path = agents_dir.join(agent_id).join("sandbox.yaml");

        if !policy_path.exists() {
            return Ok(None);
        }

        Self::load(&policy_path).map(Some)
    }
}

fn expand_tilde(path: &Path) -> Result<PathBuf, PolicyError> {
    let s = path.to_string_lossy();
    if s.starts_with('~') {
        let home = dirs::home_dir().ok_or_else(|| {
            PolicyError::Policy(
                "user home directory unavailable; cannot expand '~' in policy paths".to_string(),
            )
        })?;
        let without_tilde = s.trim_start_matches('~');
        let mut expanded = home.into_os_string();
        expanded.push(without_tilde);
        Ok(PathBuf::from(expanded))
    } else {
        Ok(path.to_owned())
    }
}

fn expand_tilde_in_policy(policy: &mut SandboxPolicy) -> Result<(), PolicyError> {
    let fs = &mut policy.sandbox.filesystem;

    for rule in &mut fs.allow {
        rule.path = expand_tilde(&rule.path)?;
    }

    for deny_path in &mut fs.deny {
        *deny_path = expand_tilde(deny_path)?;
    }

    Ok(())
}

#[cfg(test)]
#[path = "mod_tests.rs"]
mod tests;
