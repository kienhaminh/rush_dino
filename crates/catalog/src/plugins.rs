//! Built-in plugin bundles compiled from `crates/catalog/plugins/`.

#[path = "plugin_manifest.rs"]
mod plugin_manifest;
pub use plugin_manifest::{PluginConnectorTemplate, PluginManifest};

/// One file embedded inside a catalog plugin.
pub struct CatalogPluginFile {
    /// Relative path inside the plugin directory (e.g. `plugin.json`, `skills/foo/SKILL.md`).
    pub path: &'static str,
    pub contents: &'static [u8],
}

/// A built-in plugin compiled from `crates/catalog/plugins/<id>/`.
pub struct CatalogPlugin {
    pub id: &'static str,
    pub name: &'static str,
    pub version: &'static str,
    pub description: &'static str,
    pub category: &'static str,
    pub skills: &'static [&'static str],
    pub tools: &'static [&'static str],
    pub views: &'static [&'static str],
    pub manifest_json: &'static str,
    pub files: &'static [CatalogPluginFile],
}

include!(concat!(env!("OUT_DIR"), "/plugins.rs"));

/// Look up a built-in plugin by ID.
pub fn find_plugin(id: &str) -> Option<&'static CatalogPlugin> {
    PLUGINS.iter().find(|plugin| plugin.id == id)
}

/// Built-in packages are active until explicitly disabled. Local packages never
/// gain default activation by declaring a tool or view.
pub fn default_enabled(id: &str) -> bool {
    matches!(
        id,
        "board"
            | "space"
            | "video"
            | "design-studio"
            | "software-factory"
            | "documents"
            | "browser"
            | "computer-use"
            | "music"
            | "telegram"
    )
}

/// Only compiled declarations own runtime tools. An installed manifest cannot
/// reassign a core tool or claim another plugin's tools.
pub fn tool_plugin(name: &str) -> Option<&'static str> {
    PLUGINS
        .iter()
        .find(|plugin| plugin.tools.contains(&name))
        .map(|plugin| plugin.id)
}

#[test]
fn builtin_packages_match_compiled_manifests() {
    let mut skills = std::collections::BTreeSet::new();
    for plugin in PLUGINS {
        let manifest: PluginManifest = serde_json::from_str(plugin.manifest_json).unwrap();
        assert_eq!(manifest.tools, plugin.tools);
        assert_eq!(manifest.views, plugin.views);
        assert_eq!(
            default_enabled(plugin.id),
            !matches!(plugin.id, "product-marketing" | "web-platform")
        );
        for &name in plugin.skills {
            assert!(
                skills.insert(name) && !crate::skills::is_bundled(name),
                "{name}"
            );
        }
        for &name in plugin.tools {
            assert_eq!(tool_plugin(name), Some(plugin.id));
            assert_eq!(crate::tools::lookup(name).unwrap().name, name);
        }
    }
    assert!(!default_enabled("custom"));
    assert_eq!(tool_plugin("read"), None);
    assert_eq!(tool_plugin("generate_image"), Some("design-studio"));
}
