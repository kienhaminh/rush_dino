use serde::{Deserialize, Serialize};

/// A connector template bundled in a plugin manifest (Phase 2 wiring).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PluginConnectorTemplate {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
}

/// JSON manifest (`plugin.json`) describing a RushDino plugin package.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PluginManifest {
    pub id: String,
    pub name: String,
    pub version: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub category: String,
    #[serde(default)]
    pub skills: Vec<String>,
    #[serde(default)]
    pub tools: Vec<String>,
    #[serde(default)]
    pub views: Vec<String>,
    #[serde(default)]
    pub connectors: Vec<PluginConnectorTemplate>,
}
