//! Data types for plugins, skills, and concrete Rust tool registration callbacks.
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::tool_registry::ToolRegistry;

/// Context supplied when an enabled plugin attaches its runtime tools to a turn's [`ToolRegistry`].
#[derive(Debug, Clone)]
pub struct PluginContext {
    pub work_dir: PathBuf,
    pub bot_id: String,
}

impl PluginContext {
    pub fn new(work_dir: impl Into<PathBuf>, bot_id: impl Into<String>) -> Self {
        Self {
            work_dir: work_dir.into(),
            bot_id: bot_id.into(),
        }
    }
}

/// Concrete registration function for a plugin's Rust tools (no wrapper trait required).
pub type ToolRegistrar = fn(&mut ToolRegistry, &PluginContext);

/// Built-in or local plugin paired with its persisted installation and activation state.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginRecord {
    pub id: String,
    pub name: String,
    pub version: String,
    pub description: String,
    pub category: String,
    pub source: String,
    pub built_in: bool,
    pub default_enabled: bool,
    pub tools: Vec<String>,
    pub views: Vec<String>,
    pub installed: bool,
    pub enabled: bool,
    pub skills: Vec<String>,
    pub connector_count: usize,
    pub installed_at: Option<String>,
}

/// One discoverable skill from core, user skills, or an enabled plugin.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SkillRecord {
    pub name: String,
    pub description: String,
    pub instructions: String,
    pub path: String,
    pub category: String,
    pub tags: Vec<String>,
    pub tools: Vec<String>,
    pub is_built_in: bool,
    pub enabled: bool,
    pub plugin_id: Option<String>,
    pub references: Vec<String>,
}

/// Input payload for creating or updating a standalone user skill under `~/.rushdino/skills/`.
#[derive(Debug, Clone)]
pub struct NewSkill {
    pub name: String,
    pub description: String,
    pub instructions: String,
    pub category: Option<String>,
    pub tags: Vec<String>,
}
