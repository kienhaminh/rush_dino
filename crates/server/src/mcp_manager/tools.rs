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
    auth::SignInRequired,
    client::{call_once, McpDiscoveredTool},
    legacy_sse::SessionCallError,
    tool_headers::HeaderParam,
    McpConnectionStatus, McpServerState,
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
    if let Some(reason) = err.downcast_ref::<SignInRequired>() {
        return AppError::Agent(format!(
            "mcp tool '{full_name}' cannot run until the operator signs in again ({reason}); ask them to sign in under Settings › Connectors"
        ));
    }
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

    fn open_to(&self, bot: &str) -> bool {
        self.state
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .get(&self.server_name)
            .is_some_and(|entry| entry.config.open_to(bot))
    }

    async fn execute_with_context(
        &self,
        ctx: &rushdino_agent::ToolContext,
        args: Value,
    ) -> Result<String> {
        let (client, config, era, auth) = {
            let guard = self.state.read().unwrap_or_else(|e| e.into_inner());
            let Some(entry) = guard.get(&self.server_name) else {
                return Err(AppError::Agent(format!(
                    "MCP server '{}' is no longer configured",
                    self.server_name
                )));
            };
            if !entry.config.open_to(ctx.actor_or_main()) {
                return Err(AppError::Agent(format!(
                    "the operator has not turned on '{}' for this bot",
                    self.server_name
                )));
            }
            (
                entry.client.clone(),
                entry.config.clone(),
                entry.era,
                entry.auth.clone(),
            )
        };
        if let Some(client) = client {
            match client
                .call_tool(&self.tool_name, &self.headers, args.clone())
                .await
            {
                Ok(text) => return Ok(text),
                Err(SessionCallError::Other(err)) => {
                    self.note_sign_in_required(&err);
                    return Err(map_mcp_error(&self.full_name, err));
                }
                Err(SessionCallError::SessionClosed) => {}
            }
        }
        call_once(
            &self.http,
            &config,
            &auth,
            era,
            &self.tool_name,
            &self.headers,
            args,
        )
        .await
        .map_err(|err| {
            self.note_sign_in_required(&err);
            map_mcp_error(&self.full_name, err)
        })
    }
}

impl McpTool {
    /// A call that found the sign-in gone shows it on the server's status at once.
    fn note_sign_in_required(&self, err: &anyhow::Error) {
        let Some(reason) = err.downcast_ref::<SignInRequired>() else {
            return;
        };
        if let Some(entry) = self
            .state
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .get_mut(&self.server_name)
        {
            entry.status = McpConnectionStatus::SignInRequired {
                message: reason.to_string(),
            };
        }
    }
}
