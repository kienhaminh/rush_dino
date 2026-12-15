//! Guidance for coding CLI requests from bot turns.

use async_trait::async_trait;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::Value;

use rushdino_agent::{ToolCategory, ToolContext, ToolMetadata, TypedTool};
use rushdino_common::Result;

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CapabilitiesArgs {}

pub struct CapabilitiesTool;

#[async_trait]
impl TypedTool for CapabilitiesTool {
    type Args = CapabilitiesArgs;
    type Output = Value;

    const SPEC: &'static rushdino_agent::tool_catalog::ToolSpec =
        &rushdino_agent::tool_catalog::CAPABILITIES;

    fn metadata(&self) -> ToolMetadata {
        ToolMetadata::server_core(Self::SPEC.name, ToolCategory::Registered)
            .with_concurrency_safe(true)
    }

    async fn call(&self, _ctx: &ToolContext, _args: Self::Args) -> Result<Self::Output> {
        Ok(serde_json::json!({
            "guidance": include_str!("../../../catalog/prompts/tools/capabilities.md")
        }))
    }
}

#[cfg(test)]
#[path = "capabilities_tests.rs"]
mod tests;
