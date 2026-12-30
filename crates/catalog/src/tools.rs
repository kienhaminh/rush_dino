//! Model-facing tool declarations compiled from core and plugin YAML by `build.rs`.
use std::sync::OnceLock;

type Labels = &'static [(&'static str, &'static str)];

/// Only the wording that differs from the base tool. Access is decided by the agent.
pub struct ContextWording {
    pub description: &'static str,
    pub fields: Labels,
    pub actions: Labels,
}

pub struct ToolSpec {
    pub name: &'static str,
    pub description: &'static str,
    pub fields: Labels,
    pub choices: &'static [(&'static str, Labels)],
    schema: OnceLock<serde_json::Value>,
}

impl ToolSpec {
    pub const fn new(
        name: &'static str,
        description: &'static str,
        fields: Labels,
        choices: &'static [(&'static str, Labels)],
    ) -> Self {
        Self {
            name,
            description,
            fields,
            choices,
            schema: OnceLock::new(),
        }
    }

    /// Cache the full schema only. Each turn narrows its own copy.
    pub fn cached_parameters(
        &self,
        generate: impl FnOnce() -> serde_json::Value,
    ) -> serde_json::Value {
        self.schema.get_or_init(generate).clone()
    }
}

include!(concat!(env!("OUT_DIR"), "/tool_catalog.rs"));

#[test]
fn manage_bots_points_to_a_bundled_skill() {
    assert!(crate::skills::is_bundled("manage-bots"));
    assert!(MANAGE_BOTS.description.contains("manage-bots"));
}

#[test]
fn workspace_catalog_has_one_entry_for_each_supported_tool() {
    let mut files: Vec<_> = std::fs::read_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/tools"))
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    for plugin in crate::plugins::PLUGINS {
        files.extend(
            plugin
                .files
                .iter()
                .filter_map(|file| file.path.strip_prefix("tools/").map(str::to_owned)),
        );
    }
    files.sort();
    let expected = [
        "bash",
        "browser_user",
        "canvas",
        "channel_profile",
        "channel_roles",
        "channel_send",
        "documents",
        "computer_use",
        "generate_image",
        "group_chat",
        "history",
        "manage_bots",
        "memory",
        "message_bot",
        "music",
        "read",
        "routines",
        "runtime",
        "send_user",
        "skills",
        "space",
        "tasks",
        "tool_search",
        "update_plan",
        "video",
        "view_image",
        "web_fetch",
        "web_search",
    ]
    .map(|name| format!("{name}.yaml"));
    assert_eq!(files, expected);
}
