use std::{
    collections::HashMap,
    sync::{Arc, RwLock},
    time::Duration,
};

use async_trait::async_trait;
use serde_json::Value;
use tracing::debug;

use rushdino_agent::tool_registry::Tool;
use rushdino_common::{AppError, ProviderFailure, Result};

use super::{
    protocol::{call_mcp_tool, McpDiscoveredTool, SessionCallError},
    McpServerState,
};

pub(super) fn mcp_tools(
    server_name: &str,
    tools: &[McpDiscoveredTool],
    http: &reqwest::Client,
    state: &Arc<RwLock<HashMap<String, McpServerState>>>,
) -> Vec<Arc<dyn Tool>> {
    tools
        .iter()
        .map(|tool| {
            let full_name = format!("{server_name}__{}", tool.name);
            debug!(tool = %full_name, "mcp: registering tool");
            Arc::new(McpTool {
                full_name,
                server_name: server_name.to_owned(),
                tool_name: tool.name.clone(),
                description: tool.description.clone(),
                parameters: tool.parameters.clone(),
                http: http.clone(),
                state: Arc::clone(state),
            }) as Arc<dyn Tool>
        })
        .collect()
}

/// An MCP-discovered tool wrapped to implement the agent `Tool` trait.
struct McpTool {
    /// Registered name in the ToolRegistry: `{server_name}__{tool_name}`.
    full_name: String,
    /// Server key inside `McpManager::state`.
    server_name: String,
    /// Raw tool name as reported by the MCP server.
    tool_name: String,
    description: String,
    parameters: Value,
    http: reqwest::Client,
    state: Arc<RwLock<HashMap<String, McpServerState>>>,
}

fn map_mcp_error(full_name: &str, err: anyhow::Error) -> AppError {
    match err.downcast::<AppError>() {
        Ok(failure) => failure,
        Err(e) => match e.downcast_ref::<reqwest::Error>() {
            Some(request) => {
                AppError::ProviderFailed(ProviderFailure::request(request, Duration::ZERO))
            }
            None => AppError::Agent(format!("mcp tool '{full_name}' error: {e}")),
        },
    }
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

    fn metadata(&self) -> rushdino_agent::ToolMetadata {
        rushdino_agent::ToolMetadata::mcp(&self.server_name, self.full_name.clone())
    }

    async fn execute_with_context(
        &self,
        _ctx: &rushdino_agent::ToolContext,
        args: Value,
    ) -> Result<String> {
        let (session, sse_url, auth_header) = {
            let guard = self.state.read().unwrap_or_else(|e| e.into_inner());
            let Some(entry) = guard.get(&self.server_name) else {
                return Err(AppError::Agent(format!(
                    "MCP server '{}' is no longer configured",
                    self.server_name
                )));
            };
            (
                entry.session.clone(),
                entry.config.url.clone(),
                entry.config.auth_header.clone(),
            )
        };
        if let Some(session) = session {
            match session.call_tool(&self.tool_name, args.clone()).await {
                Ok(text) => return Ok(text),
                Err(SessionCallError::Other(err)) => {
                    return Err(map_mcp_error(&self.full_name, err));
                }
                Err(SessionCallError::SessionClosed) => {}
            }
        }
        call_mcp_tool(
            &self.http,
            &sse_url,
            auth_header.as_deref(),
            &self.tool_name,
            args,
        )
        .await
        .map_err(|err| map_mcp_error(&self.full_name, err))
    }
}
