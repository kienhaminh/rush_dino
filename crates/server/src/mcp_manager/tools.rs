use std::{sync::Arc, time::Duration};

use async_trait::async_trait;
use serde_json::Value;
use tracing::debug;

use rushdino_agent::tool_registry::Tool;
use rushdino_common::{AppError, McpServerConfig, ProviderFailure, Result};

use super::protocol::{call_mcp_tool, McpDiscoveredTool};

pub(super) fn mcp_tools(
    server_name: &str,
    config: &McpServerConfig,
    tools: &[McpDiscoveredTool],
    http: &reqwest::Client,
) -> Vec<Arc<dyn Tool>> {
    tools
        .iter()
        .map(|tool| {
            let full_name = format!("{server_name}__{}", tool.name);
            debug!(tool = %full_name, "mcp: registering tool");
            Arc::new(McpTool {
                full_name,
                tool_name: tool.name.clone(),
                description: tool.description.clone(),
                parameters: tool.parameters.clone(),
                sse_url: config.url.clone(),
                auth_header: config.auth_header.clone(),
                http: http.clone(),
            }) as Arc<dyn Tool>
        })
        .collect()
}

/// An MCP-discovered tool wrapped to implement the agent `Tool` trait.
struct McpTool {
    /// Registered name in the ToolRegistry: `{server_name}__{tool_name}`.
    full_name: String,
    /// Raw tool name as reported by the MCP server.
    tool_name: String,
    description: String,
    parameters: Value,
    /// Full SSE URL of the originating server.
    sse_url: String,
    auth_header: Option<String>,
    http: reqwest::Client,
}

#[async_trait]
impl Tool for McpTool {
    fn name(&self) -> &str {
        &self.full_name
    }

    fn description(&self) -> &str {
        &self.description
    }

    fn parameters(&self) -> Value {
        self.parameters.clone()
    }

    async fn execute(&self, args: Value) -> Result<String> {
        call_mcp_tool(
            &self.http,
            &self.sse_url,
            self.auth_header.as_deref(),
            &self.tool_name,
            args,
        )
        .await
        .map_err(|e| match e.downcast::<AppError>() {
            Ok(failure) => failure,
            Err(e) => match e.downcast_ref::<reqwest::Error>() {
                Some(request) => {
                    AppError::ProviderFailed(ProviderFailure::request(request, Duration::ZERO))
                }
                None => AppError::Agent(format!("mcp tool '{}' error: {e}", self.full_name)),
            },
        })
    }
}
