//! Model-facing tool declarations compiled from `crates/catalog/tools/` by `build.rs`.
use std::sync::LazyLock;

pub struct ToolSpec {
    pub name: &'static str,
    pub description: &'static str,
    pub parameters: LazyLock<serde_json::Value>,
}

pub struct Discovery {
    pub summary: &'static str,
    pub aliases: &'static [&'static str],
    pub keywords: &'static str,
    pub examples: &'static [&'static str],
}

include!(concat!(env!("OUT_DIR"), "/tool_catalog.rs"));
