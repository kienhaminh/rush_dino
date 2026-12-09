use std::{
    collections::HashMap,
    sync::{Arc, RwLock},
    time::Duration,
};

use async_trait::async_trait;
use serde_json::Value;
use tracing::debug;

use rushdino_agent::{
    caller::Turn, channel_turn::channel_of_context, tool_registry::Tool,
    tools::request_user_input::input_request_for, SharedUserInputBroker, ToolContext,
};
use rushdino_common::{AppError, ProviderFailure, Result};

use super::{
    auth::SignInRequired,
    client::{call_once, CallOutcome, McpDiscoveredTool},
    elicitation::{form_for, Asker, InputRequired, Retry, MAX_ROUNDS},
    legacy_sse::SessionCallError,
    tool_headers::HeaderParam,
    McpConnectionStatus, McpServerState,
};

/// What the tools of every server share.
#[derive(Clone)]
pub(super) struct ToolEnv {
    pub(super) http: reqwest::Client,
    pub(super) state: Arc<RwLock<HashMap<String, McpServerState>>>,
    /// Where a server's questions go.
    pub(super) operator: Option<SharedUserInputBroker>,
}

pub(super) fn mcp_tools(
    server_name: &str,
    tools: &[McpDiscoveredTool],
    env: &ToolEnv,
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
                http: env.http.clone(),
                state: Arc::clone(&env.state),
                operator: env.operator.clone(),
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
    operator: Option<SharedUserInputBroker>,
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

    async fn execute_with_context(&self, ctx: &ToolContext, args: Value) -> Result<String> {
        let mut retry: Option<Retry> = None;
        let mut refused = false;
        for round in 0..=MAX_ROUNDS {
            let outcome = match self.call(ctx, &args, retry.as_ref()).await {
                Ok(outcome) => outcome,
                Err(err) if refused => {
                    return Err(AppError::Agent(format!(
                        "{err}. The operator turned this down; do not try it another way."
                    )))
                }
                Err(err) => return Err(err),
            };
            let needed = match outcome {
                CallOutcome::Done(text) => return Ok(text),
                CallOutcome::NeedsInput(needed) => needed,
            };
            if round == MAX_ROUNDS {
                return Err(AppError::Agent(format!(
                    "mcp tool '{}' still asks for input after {MAX_ROUNDS} answers; giving up",
                    self.full_name
                )));
            }
            let (next, said_no) = self.ask_operator(ctx, needed).await?;
            refused |= said_no;
            retry = Some(next);
        }
        unreachable!("the loop returns by its last round")
    }
}

impl McpTool {
    /// One `tools/call`, on the server's live session when it has one.
    async fn call(
        &self,
        ctx: &ToolContext,
        args: &Value,
        retry: Option<&Retry>,
    ) -> Result<CallOutcome> {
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
                .call_tool(&self.tool_name, &self.headers, args.clone(), retry)
                .await
            {
                Ok(outcome) => return Ok(outcome),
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
            args.clone(),
            retry,
        )
        .await
        .map_err(|err| {
            self.note_sign_in_required(&err);
            map_mcp_error(&self.full_name, err)
        })
    }

    /// Puts each of the server's questions to the operator, in the chat the turn's work came
    /// from, and returns the retry with their answers and whether they said no. Nothing is
    /// answered for them, and no answer is kept for a later call.
    async fn ask_operator(
        &self,
        ctx: &ToolContext,
        needed: InputRequired,
    ) -> Result<(Retry, bool)> {
        let server = self.server_name.as_str();
        let cannot_ask = |why: &str| {
            AppError::Agent(format!(
                "{server} needs the operator's answer before {} runs (such as an approval), \
                 and {why}; ask the operator from a chat to run it",
                self.tool_name
            ))
        };
        let mut retry = Retry {
            responses: serde_json::Map::new(),
            state: needed.state,
        };
        if needed.requests.is_empty() {
            return Ok((retry, false));
        }
        if ctx.turn == Turn::Background {
            return Err(cannot_ask("a background session cannot ask"));
        }
        if channel_of_context(ctx).is_some() {
            return Err(cannot_ask("a turn from an outside chat cannot ask"));
        }
        let Some(operator) = self.operator.as_ref() else {
            return Err(cannot_ask("the operator cannot be asked from here"));
        };
        let asker = Asker {
            bot: ctx.actor_or_main(),
            server,
            tool: &self.tool_name,
        };
        let mut refused = false;
        for (key, request) in &needed.requests {
            let form = form_for(&asker, key, request).map_err(AppError::Agent)?;
            let ask = input_request_for(ctx, form.spec.clone())
                .map_err(|_| cannot_ask("this turn has no chat to ask in"))?;
            let reply = operator.request_user_input(ask).await?;
            let answer = form.answer(&reply);
            refused |= answer.refused;
            retry.responses.insert(key.clone(), answer.result);
        }
        Ok((retry, refused))
    }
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

#[cfg(test)]
#[path = "tools_tests.rs"]
mod tests;
