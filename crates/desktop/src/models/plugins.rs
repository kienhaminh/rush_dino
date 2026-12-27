//! Plugin catalog and installation state rendered on the Plugins page.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct PluginRecord {
    pub id: String,
    pub name: String,
    pub version: String,
    pub description: String,
    pub category: String,
    pub source: String,
    pub official: bool,
    pub installed: bool,
    pub enabled: bool,
    pub skills: Vec<String>,
    pub connector_count: usize,
    pub bot_template_count: usize,
    pub installed_at: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct PluginsListResponse {
    pub items: Vec<PluginRecord>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallPluginRequest {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdatePluginRequest {
    pub enabled: bool,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub enum PluginsLoad {
    #[default]
    Idle,
    Loading,
    Ready(Vec<PluginRecord>),
    Failed(String),
}

#[derive(Debug, Clone, Default)]
pub struct PluginsData {
    pub items: PluginsLoad,
    pub busy: Option<String>,
    pub error: Option<String>,
    generation: u64,
}

impl PluginsData {
    pub fn begin_load(&mut self) -> u64 {
        self.generation += 1;
        if matches!(self.items, PluginsLoad::Idle | PluginsLoad::Failed(_)) {
            self.items = PluginsLoad::Loading;
        }
        self.generation
    }

    pub fn is_current(&self, generation: u64) -> bool {
        self.generation == generation
    }
}
