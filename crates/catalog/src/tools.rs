//! Model-facing tool declarations compiled from `crates/catalog/tools/` by `build.rs`.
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

pub struct Discovery {
    pub summary: &'static str,
    pub aliases: &'static [&'static str],
    pub keywords: &'static str,
    pub examples: &'static [&'static str],
}

include!(concat!(env!("OUT_DIR"), "/tool_catalog.rs"));

#[test]
fn manage_bots_points_to_a_bundled_skill() {
    assert!(crate::skills::is_bundled("manage-bots"));
    assert!(MANAGE_BOTS.description.contains("manage-bots"));
}
