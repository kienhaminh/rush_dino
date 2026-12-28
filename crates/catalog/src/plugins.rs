//! Official installable plugin bundles compiled from `crates/catalog/plugins/`.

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

/// A bot template bundled in a plugin manifest (Phase 2 wiring).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PluginBotTemplate {
    pub slug: String,
    pub display_name: String,
    pub team_role: String,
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
    pub connectors: Vec<PluginConnectorTemplate>,
    #[serde(default)]
    pub bot_templates: Vec<PluginBotTemplate>,
}

/// One file embedded inside a catalog plugin.
pub struct CatalogPluginFile {
    /// Relative path inside the plugin directory (e.g. `plugin.json`, `skills/foo/SKILL.md`).
    pub path: &'static str,
    pub contents: &'static [u8],
}

/// An official plugin compiled from `crates/catalog/plugins/<id>/`.
pub struct CatalogPlugin {
    pub id: &'static str,
    pub name: &'static str,
    pub version: &'static str,
    pub description: &'static str,
    pub category: &'static str,
    pub skills: &'static [&'static str],
    pub manifest_json: &'static str,
    pub files: &'static [CatalogPluginFile],
}

include!(concat!(env!("OUT_DIR"), "/plugins.rs"));

/// Look up an official catalog plugin by ID.
pub fn find_plugin(id: &str) -> Option<&'static CatalogPlugin> {
    PLUGINS.iter().find(|plugin| plugin.id == id)
}
