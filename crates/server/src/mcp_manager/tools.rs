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
    client::{call_once, McpDiscoveredTool},
    legacy_sse::SessionCallError,
    tool_headers::HeaderParam,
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
                headers: tool.headers.clone(),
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
    /// Arguments the server wants mirrored into `Mcp-Param-*` headers.
    headers: Vec<HeaderParam>,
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
        let (client, config, era) = {
            let guard = self.state.read().unwrap_or_else(|e| e.into_inner());
            let Some(entry) = guard.get(&self.server_name) else {
                return Err(AppError::Agent(format!(
                    "MCP server '{}' is no longer configured",
                    self.server_name
                )));
            };
            (entry.client.clone(), entry.config.clone(), entry.era)
        };
        if let Some(client) = client {
            match client
                .call_tool(&self.tool_name, &self.headers, args.clone())
                .await
            {
                Ok(text) => return Ok(text),
                Err(SessionCallError::Other(err)) => {
                    return Err(map_mcp_error(&self.full_name, err));
                }
                Err(SessionCallError::SessionClosed) => {}
            }
        }
        call_once(
            &self.http,
            &config,
            era,
            &self.tool_name,
            &self.headers,
            args,
        )
        .await
        .map_err(|err| map_mcp_error(&self.full_name, err))
    }
}
