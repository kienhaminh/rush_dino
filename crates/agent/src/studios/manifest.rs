//! `studio.json`: a Studio bundle's entry point and the permissions it asks
//! for. Permissions, not code, are what the operator approves (ADR 0035).
use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use rushdino_common::{AppError, Result};

pub const MANIFEST_FILE: &str = "studio.json";
const MAX_DOMAINS: usize = 20;
const MAX_PATH_LEN: usize = 200;
const MAX_PATH_DEPTH: usize = 8;
const MAX_ACTIONS: usize = 40;
const MAX_ACTION_NAME: usize = 64;
const MAX_ACTION_DESCRIPTION: usize = 500;
const MAX_ACTION_INPUT_BYTES: usize = 8 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Manifest {
    pub schema: u32,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    pub entry: String,
    #[serde(default)]
    pub permissions: Permissions,
    /// Studio actions the app handles and agents in its session may call.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub actions: Vec<ActionSpec>,
}

/// Fields default to off so approved sets stored before a field existed
/// still parse.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Permissions {
    /// Hosts the Studio may load from and connect to over HTTPS.
    #[serde(default)]
    pub network: Vec<String>,
    /// Bridge `storage.*` in the Studio's own `data/` directory.
    #[serde(default)]
    pub storage: bool,
    /// Bridge `agent.send`: messages that admit Runs in the Studio session.
    #[serde(default)]
    pub agent: bool,
    /// Bridge `files.*` in the managed folder of the session's Project.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_files: Option<ProjectFiles>,
}

/// Ordered by reach: `readwrite` includes `read`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ProjectFiles {
    Read,
    ReadWrite,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ActionSpec {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// JSON Schema of the action's input; always an object schema.
    #[serde(default = "object_schema")]
    pub input: serde_json::Value,
}

fn object_schema() -> serde_json::Value {
    serde_json::json!({"type": "object"})
}

impl Manifest {
    pub fn parse(json: &str) -> Result<Self> {
        let mut manifest: Self = serde_json::from_str(json)
            .map_err(|e| AppError::Validation(format!("{MANIFEST_FILE} is invalid: {e}")))?;
        if manifest.schema != 1 {
            return Err(AppError::Validation(format!(
                "{MANIFEST_FILE} schema must be 1, not {}",
                manifest.schema
            )));
        }
        manifest.name = manifest.name.trim().to_owned();
        if manifest.name.is_empty() || manifest.name.chars().count() > 80 {
            return Err(AppError::Validation(format!(
                "{MANIFEST_FILE} name must be 1 to 80 characters"
            )));
        }
        validate_path(&manifest.entry)?;
        if !manifest.entry.ends_with(".html") {
            return Err(AppError::Validation(format!(
                "{MANIFEST_FILE} entry must be an .html file"
            )));
        }
        manifest.permissions = manifest.permissions.normalized()?;
        validate_actions(&manifest.actions)?;
        Ok(manifest)
    }

    pub fn action(&self, name: &str) -> Option<&ActionSpec> {
        self.actions.iter().find(|action| action.name == name)
    }
}

fn validate_actions(actions: &[ActionSpec]) -> Result<()> {
    if actions.len() > MAX_ACTIONS {
        return Err(AppError::Validation(format!(
            "a Studio may declare at most {MAX_ACTIONS} actions"
        )));
    }
    let mut names = BTreeSet::new();
    for action in actions {
        let name = &action.name;
        let valid = name.len() <= MAX_ACTION_NAME
            && name.starts_with(|c: char| c.is_ascii_alphabetic())
            && name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
        if !valid {
            return Err(AppError::Validation(format!(
                "action name {name:?} must start with a letter and use letters, digits, '_' \
                 or '-'"
            )));
        }
        if !names.insert(name.as_str()) {
            return Err(AppError::Validation(format!(
                "action {name} is declared twice"
            )));
        }
        if action
            .description
            .as_ref()
            .is_some_and(|d| d.chars().count() > MAX_ACTION_DESCRIPTION)
        {
            return Err(AppError::Validation(format!(
                "action {name} description is longer than {MAX_ACTION_DESCRIPTION} characters"
            )));
        }
        let object = action.input.as_object().is_some_and(|schema| {
            schema.get("type").and_then(serde_json::Value::as_str) == Some("object")
        });
        if !object || action.input.to_string().len() > MAX_ACTION_INPUT_BYTES {
            return Err(AppError::Validation(format!(
                "action {name} input must be an object JSON Schema of at most \
                 {MAX_ACTION_INPUT_BYTES} bytes"
            )));
        }
    }
    Ok(())
}

impl Permissions {
    fn normalized(self) -> Result<Self> {
        let mut network = BTreeSet::new();
        for domain in self.network {
            let domain = domain.trim().to_ascii_lowercase();
            validate_domain(&domain)?;
            network.insert(domain);
        }
        if network.len() > MAX_DOMAINS {
            return Err(AppError::Validation(format!(
                "a Studio may list at most {MAX_DOMAINS} network domains"
            )));
        }
        Ok(Self {
            network: network.into_iter().collect(),
            ..self
        })
    }

    /// Whether these permissions ask for nothing outside `approved`.
    pub fn within(&self, approved: &Self) -> bool {
        self.network.iter().all(|d| approved.network.contains(d))
            && (!self.storage || approved.storage)
            && (!self.agent || approved.agent)
            && self.project_files <= approved.project_files
    }

    pub fn union(&self, other: &Self) -> Self {
        let network: BTreeSet<&String> = self.network.iter().chain(&other.network).collect();
        Self {
            network: network.into_iter().cloned().collect(),
            storage: self.storage || other.storage,
            agent: self.agent || other.agent,
            project_files: self.project_files.max(other.project_files),
        }
    }

    /// The policy every Studio document is served with. `sandbox` keeps the
    /// document in an opaque origin even when opened outside its frame.
    pub fn content_security_policy(&self) -> String {
        let hosts: String = self
            .network
            .iter()
            .map(|domain| format!(" https://{domain}"))
            .collect();
        let connect = if hosts.is_empty() {
            " 'none'".to_owned()
        } else {
            hosts.clone()
        };
        format!(
            "sandbox allow-scripts; default-src 'none'; script-src 'self' 'unsafe-inline'{hosts}; \
             style-src 'self' 'unsafe-inline'{hosts}; img-src 'self' data: blob:{hosts}; \
             media-src 'self' data: blob:{hosts}; font-src 'self' data:{hosts}; \
             connect-src{connect}; worker-src blob:; frame-src 'none'; base-uri 'none'; \
             form-action 'none'; frame-ancestors 'self'"
        )
    }
}

fn validate_domain(domain: &str) -> Result<()> {
    let labels: Vec<&str> = domain.split('.').collect();
    let valid = domain.len() <= 253
        && labels.len() >= 2
        && labels.iter().all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        })
        && labels
            .last()
            .is_some_and(|tld| tld.bytes().any(|b| b.is_ascii_lowercase()));
    if valid {
        Ok(())
    } else {
        Err(AppError::Validation(format!(
            "network domain {domain:?} must be a plain host name such as cdn.example.com"
        )))
    }
}

/// A bundle file path: relative segments of letters, digits, `.`, `_` and
/// `-`, none hidden.
pub fn validate_path(path: &str) -> Result<()> {
    let segments: Vec<&str> = path.split('/').collect();
    let valid = !path.is_empty()
        && path.len() <= MAX_PATH_LEN
        && segments.len() <= MAX_PATH_DEPTH
        && segments.iter().all(|segment| {
            !segment.is_empty()
                && !segment.starts_with('.')
                && segment
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
        });
    if valid {
        Ok(())
    } else {
        Err(AppError::Validation(format!(
            "Studio file path {path:?} must be relative segments of letters, digits, '.', '_' \
             and '-', none starting with '.'"
        )))
    }
}

#[cfg(test)]
#[path = "manifest_tests.rs"]
mod tests;
