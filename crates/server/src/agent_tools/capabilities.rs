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

    fn name(&self) -> &str {
        "capabilities"
    }

    fn description(&self) -> &str {
        "Explain how to request coding CLI work on the operator's client."
    }

    fn metadata(&self) -> ToolMetadata {
        ToolMetadata::server_core("capabilities", ToolCategory::Registered)
            .with_concurrency_safe(true)
    }

    async fn call(&self, _ctx: &ToolContext, _args: Self::Args) -> Result<Self::Output> {
        Ok(serde_json::json!({
            "guidance": "For coding CLI work in direct desktop chat, use bash with target=client and command=capabilities, then command=codex exec <plain text task> if available. Each request requires operator approval. Do not retry on the server or another host if unavailable, declined, or failed. Work on server Spaces directly with server tools."
        }))
    }
}

#[cfg(test)]
#[path = "capabilities_tests.rs"]
mod tests;
