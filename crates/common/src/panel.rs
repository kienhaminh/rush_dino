use std::collections::{BTreeMap, HashMap, HashSet};

use chrono::DateTime;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::{AppError, Result};

pub const PANEL_VERSION: u32 = 1;
pub const PANEL_LIBRARY_ID: &str = "rushdino";
pub const PANEL_LIBRARY_VERSION: &str = "1";
pub const MAX_PANEL_SOURCE_BYTES: usize = 64 * 1024;
pub const MAX_PANEL_DOCUMENT_BYTES: usize = 256 * 1024;
pub const MAX_PANEL_BINDINGS: usize = 3;
pub const MAX_PANEL_ROWS: usize = 200;
pub const MAX_PANEL_BINDING_NAME_BYTES: usize = 32;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum PanelEntityType {
    Project,
    Task,
    Workflow,
}

impl PanelEntityType {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Project => "project",
            Self::Task => "task",
            Self::Workflow => "workflow",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::Project => "Projects",
            Self::Task => "Tasks",
            Self::Workflow => "Workflows",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PanelRow {
    pub id: String,
    pub label: String,
    pub status: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PanelCount {
    pub label: String,
    pub value: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PanelBinding {
    pub title: String,
    pub entity_type: PanelEntityType,
    pub rows: Vec<PanelRow>,
    pub counts: Vec<PanelCount>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PanelAction {
    pub id: String,
    pub label: String,
    pub entity_type: PanelEntityType,
    pub entity_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PanelDocument {
    pub version: u32,
    pub library_id: String,
    pub library_version: String,
    pub panel_id: String,
    pub source: String,
    pub source_hash: String,
    pub snapshot_at: String,
    pub fallback_text: String,
    pub scope_project_id: Option<String>,
    pub data_bindings: BTreeMap<String, PanelBinding>,
    pub actions: Vec<PanelAction>,
}

pub fn binding_name_is_valid(name: &str) -> bool {
    if name.is_empty() || name.len() > MAX_PANEL_BINDING_NAME_BYTES || !name.is_ascii() {
        return false;
    }
    let mut bytes = name.bytes();
    let Some(first) = bytes.next() else {
        return false;
    };
    (first.is_ascii_alphabetic() || first == b'_')
        && bytes.all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
}

pub fn source_hash(source: &str) -> String {
    format!("{:x}", Sha256::digest(source.as_bytes()))
}

impl PanelDocument {
    pub fn validate(&self) -> Result<()> {
        if self.version != PANEL_VERSION
            || self.library_id != PANEL_LIBRARY_ID
            || self.library_version != PANEL_LIBRARY_VERSION
        {
            return Err(AppError::Validation(
                "unsupported OpenUI panel version".to_owned(),
            ));
        }
        if self.panel_id.trim().is_empty() || self.panel_id.len() > 128 {
            return Err(AppError::Validation("invalid OpenUI panel id".to_owned()));
        }
        if self.source.is_empty() || self.source.len() > MAX_PANEL_SOURCE_BYTES {
            return Err(AppError::Validation(format!(
                "OpenUI source must contain 1 to {MAX_PANEL_SOURCE_BYTES} bytes"
            )));
        }
        if self.source_hash != source_hash(&self.source) {
            return Err(AppError::Validation(
                "OpenUI source hash does not match source".to_owned(),
            ));
        }
        if DateTime::parse_from_rfc3339(&self.snapshot_at).is_err() {
            return Err(AppError::Validation(
                "OpenUI snapshotAt must be RFC3339".to_owned(),
            ));
        }
        if self.fallback_text.trim().is_empty() {
            return Err(AppError::Validation(
                "OpenUI fallbackText is required".to_owned(),
            ));
        }
        if self.data_bindings.len() > MAX_PANEL_BINDINGS {
            return Err(AppError::Validation(format!(
                "OpenUI supports at most {MAX_PANEL_BINDINGS} bindings"
            )));
        }

        let mut row_count = 0;
        let mut expected_actions = HashMap::new();
        for (name, binding) in &self.data_bindings {
            if !binding_name_is_valid(name) || binding.title.trim().is_empty() {
                return Err(AppError::Validation(
                    "invalid OpenUI binding name or title".to_owned(),
                ));
            }
            row_count += binding.rows.len();
            for row in &binding.rows {
                if row.id.trim().is_empty()
                    || row.label.trim().is_empty()
                    || row.status.trim().is_empty()
                {
                    return Err(AppError::Validation(
                        "OpenUI rows require id, label, and status".to_owned(),
                    ));
                }
                let action = PanelAction {
                    id: format!("{name}:{}", row.id),
                    label: row.label.clone(),
                    entity_type: binding.entity_type,
                    entity_id: row.id.clone(),
                };
                if expected_actions.insert(action.id.clone(), action).is_some() {
                    return Err(AppError::Validation(
                        "OpenUI row action ids must be unique".to_owned(),
                    ));
                }
            }
            if binding
                .counts
                .iter()
                .any(|count| count.label.trim().is_empty())
            {
                return Err(AppError::Validation(
                    "OpenUI count labels cannot be empty".to_owned(),
                ));
            }
        }
        if row_count > MAX_PANEL_ROWS {
            return Err(AppError::Validation(format!(
                "OpenUI supports at most {MAX_PANEL_ROWS} rows"
            )));
        }
        if self.actions.len() != expected_actions.len() {
            return Err(AppError::Validation(
                "OpenUI actions must match snapshot rows".to_owned(),
            ));
        }
        let mut actual_ids = HashSet::new();
        for action in &self.actions {
            if !actual_ids.insert(action.id.as_str())
                || expected_actions.get(&action.id) != Some(action)
            {
                return Err(AppError::Validation(
                    "OpenUI actions must be generated from snapshot rows".to_owned(),
                ));
            }
        }

        let bytes = serde_json::to_vec(self)
            .map_err(|error| AppError::Validation(format!("invalid OpenUI document: {error}")))?;
        if bytes.len() > MAX_PANEL_DOCUMENT_BYTES {
            return Err(AppError::Validation(format!(
                "OpenUI document exceeds {MAX_PANEL_DOCUMENT_BYTES} bytes"
            )));
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "panel_tests.rs"]
mod tests;
