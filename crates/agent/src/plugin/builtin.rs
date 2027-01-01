//! Built-in plugins (`crates/agent/plugins/`) and core skills (`crates/agent/skills/`)
//! embedded directly into the binary at build time.

/// One file embedded inside a built-in plugin or core skill.
pub(crate) struct BuiltinFile {
    /// Relative path inside the bundle directory (e.g. `SKILL.md`, `references/guide.md`).
    pub(crate) path: &'static str,
    pub(crate) contents: &'static [u8],
}

/// A built-in plugin compiled from `crates/agent/plugins/<id>/`.
pub(crate) struct BuiltinPlugin {
    pub(crate) id: &'static str,
    pub(crate) name: &'static str,
    pub(crate) version: &'static str,
    pub(crate) description: &'static str,
    pub(crate) category: &'static str,
    pub(crate) default_enabled: bool,
    pub(crate) skills: &'static [&'static str],
    pub(crate) tools: &'static [&'static str],
    pub(crate) views: &'static [&'static str],
    pub(crate) files: &'static [BuiltinFile],
}

/// A built-in core skill compiled from `crates/agent/skills/<name>/`.
pub(crate) struct BuiltinSkill {
    pub(crate) name: &'static str,
    pub(crate) files: &'static [BuiltinFile],
}

include!(concat!(env!("OUT_DIR"), "/core_skills.rs"));
include!(concat!(env!("OUT_DIR"), "/plugins.rs"));

/// Looks up a built-in plugin by ID.
pub(crate) fn find_plugin(id: &str) -> Option<&'static BuiltinPlugin> {
    PLUGINS.iter().find(|plugin| plugin.id == id)
}

/// Looks up a built-in core skill by name.
pub(crate) fn find_core_skill(name: &str) -> Option<&'static BuiltinSkill> {
    CORE_SKILLS.iter().find(|skill| skill.name == name)
}

/// Whether `name` is one of the embedded built-in core skills.
pub(crate) fn is_bundled(name: &str) -> bool {
    find_core_skill(name).is_some()
}
