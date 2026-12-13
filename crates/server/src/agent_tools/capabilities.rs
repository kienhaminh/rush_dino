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
            "guidance": "In direct desktop chat, use bash with target=client and command=capabilities to check for Codex. If available, request codex exec <plain text task> on that client. Each request needs approval. Codex can only inspect a verified linked desktop folder. Do not retry on another host. Use server tools for server files."
        }))
    }
}

#[cfg(test)]
#[path = "capabilities_tests.rs"]
mod tests;
