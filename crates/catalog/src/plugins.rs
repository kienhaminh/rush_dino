//! Official installable plugin bundles compiled from `crates/catalog/plugins/`.

#[path = "plugin_manifest.rs"]
mod plugin_manifest;
pub use plugin_manifest::{PluginBotTemplate, PluginConnectorTemplate, PluginManifest};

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
