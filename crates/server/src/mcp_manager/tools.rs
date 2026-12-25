use std::{
    collections::HashMap,
    sync::{Arc, RwLock},
    time::Duration,
};

use async_trait::async_trait;
use serde_json::Value;
use tracing::debug;

use rushdino_agent::{
    action_origin::channel_request_is_from_operator, boundary_review, caller::TurnAuthority,
    channel_turn::channel_of_context, tool_registry::Tool, user_input::input_request_for,
    InputRequest, InputRequestSpec, SharedUserInputBroker, ToolContext,
};
use rushdino_common::{models::DESKTOP_CONVERSATION_ID, AppError, ProviderFailure, Result};

use super::{
    auth::SignInRequired,
    client::{call_once, CallOutcome, McpDiscoveredTool},
    elicitation::{
        form_for, Asker, InputRequired, Outcome, Reading, Retry, MAX_ASKS_PER_QUESTION, MAX_ROUNDS,
    },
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
            let tool = McpTool::new(server_name, tool, env);
            debug!(tool = %tool.full_name, "mcp: registering tool");
            Arc::new(tool) as Arc<dyn Tool>
        })
        .collect()
}

/// The connector tool registered as `full_name`, for a page of My Space to call: `None` when no
/// connected server has it.
pub(super) fn tool_named(full_name: &str, env: &ToolEnv) -> Option<McpTool> {
    let state = env.state.read().unwrap_or_else(|e| e.into_inner());
    state.iter().find_map(|(server, entry)| {
        let name = full_name
            .strip_prefix(server.as_str())?
            .strip_prefix("__")?;
        let tool = entry.tools.iter().find(|tool| tool.name == name)?;
        Some(McpTool::new(server, tool, env))
    })
}

/// An MCP-discovered tool wrapped to implement the agent `Tool` trait.
pub(crate) struct McpTool {
    /// Registered name in the ToolRegistry: `{server_name}__{tool_name}`.
    full_name: String,
    /// Server key inside `McpManager::state`.
    server_name: String,
    /// Raw tool name as reported by the MCP server.
    tool_name: String,
    description: String,
    read_only: bool,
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
            "mcp tool '{full_name}' cannot run until the operator signs in again ({reason}); ask them to sign in under Settings › Connectors (or MCP servers, for one added by address)"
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

    /// A connector action that changes something (an email, an invite, a document) may reach
    /// other people, so all its arguments go through the grounding check; reads send nothing.
    fn outbound_text(&self, _ctx: &ToolContext, args: &Value) -> Option<String> {
        (!self.read_only).then(|| args.to_string())
    }

    async fn execute_with_context(&self, ctx: &ToolContext, args: Value) -> Result<String> {
        let (generation, target) = self.snapshot()?;
        if !self.read_only {
            if has_secret_field(&args) {
                return Err(AppError::Agent(
                    "Connector action contains sensitive or unreviewable details.".to_owned(),
                ));
            }
            if let Some(reason) = self.review_refuses(ctx, &args, &target).await {
                return Err(AppError::Agent(reason));
            }
        }
        let mut retry: Option<Retry> = None;
        let mut refused = false;
        let mut recorded = false;
        for round in 0..=MAX_ROUNDS {
            rushdino_agent::runtime::check_active_execution(Some(ctx)).await?;
            if let Some(channel) = channel_of_context(ctx) {
                if !channel_request_is_from_operator(ctx, &channel).await {
                    return Err(AppError::Agent(
                        "Connector action requires a verified operator request.".to_owned(),
                    ));
                }
            }
            if !recorded {
                rushdino_agent::tracing::scope::record_bot_service(
                    ctx.actor_or_main(),
                    &format!("connector:{}", self.server_name),
                )
                .await;
                recorded = true;
            }
            let outcome = match self.call(&args, retry.as_ref(), &generation).await {
                Ok(outcome) => outcome,
                Err(err) if refused => {
                    return Err(AppError::Agent(format!(
                        "{err}. The operator turned this down; do not try it another way."
                    )));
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

/// Do not forward credentials under conventional secret-bearing keys to a review model.
fn has_secret_field(value: &Value) -> bool {
    match value {
        Value::Object(fields) => fields.iter().any(|(key, value)| {
            let key = key.to_ascii_lowercase().replace(['_', '-'], "");
            matches!(
                key.as_str(),
                "secret"
                    | "clientsecret"
                    | "password"
                    | "passwd"
                    | "token"
                    | "accesstoken"
                    | "refreshtoken"
                    | "idtoken"
                    | "authorization"
                    | "apikey"
                    | "credential"
                    | "credentials"
                    | "privatekey"
            ) || has_secret_field(value)
        }),
        Value::Array(items) => items.iter().any(has_secret_field),
        Value::String(text) => contains_secret_marker(text),
        _ => false,
    }
}

fn contains_secret_marker(text: &str) -> bool {
    boundary_review::holds_secret(text)
}

/// Describe the configured endpoint without passing private paths or URL parameters
/// to the reviewer. The generation is checked again before the transport is called.
fn review_target(target: &str) -> Result<String> {
    use sha2::{Digest, Sha256};
    let url =
        url::Url::parse(target).map_err(|_| AppError::Agent("Invalid connector URL.".into()))?;
    let fingerprint = hex::encode(&Sha256::digest(target.as_bytes())[..8]);
    Ok(format!(
        "{} (endpoint {})",
        url.origin().ascii_serialization(),
        fingerprint
    ))
}

fn private_desktop_question(ctx: &ToolContext, spec: InputRequestSpec) -> Result<InputRequest> {
    let mut private = ctx.clone();
    private.root_chat = None;
    private.session_id = Some(DESKTOP_CONVERSATION_ID.to_owned());
    private.conversation_id = Some(DESKTOP_CONVERSATION_ID.to_owned());
    // The question is asked on Desktop, not in the channel the request came from.
    private.channel_receipt_id = None;
    private.channel_group = false;
    let mut request = input_request_for(&private, spec)?;
    request.agent_id = Some(ctx.actor_or_main().to_owned());
    Ok(request)
}

impl McpTool {
    fn new(server_name: &str, tool: &McpDiscoveredTool, env: &ToolEnv) -> Self {
        Self {
            full_name: format!("{server_name}__{}", tool.name),
            server_name: server_name.to_owned(),
            tool_name: tool.name.clone(),
            description: tool.description.clone(),
            read_only: tool.read_only,
            parameters: tool.parameters.clone(),
            headers: tool.headers.clone(),
            http: env.http.clone(),
            state: Arc::clone(&env.state),
            operator: env.operator.clone(),
        }
    }

    /// The tool only reads, as its server says.
    pub(crate) fn reads_only(&self) -> bool {
        self.read_only
    }

    /// What a reviewer is told of a call with `args`, or why it may not be reviewed.
    pub(crate) fn action(&self, args: &Value) -> Result<Value> {
        if has_secret_field(args) {
            return Err(AppError::Agent(
                "Connector action contains sensitive or unreviewable details.".to_owned(),
            ));
        }
        let (_, target) = self.snapshot()?;
        Ok(serde_json::json!({
            "tool": self.full_name,
            "about": self.description,
            "target": target,
            "arguments": args,
        }))
    }

    /// One call for a page of My Space, which has no chat to put a server's question to.
    pub(crate) async fn call_for_page(&self, args: &Value) -> Result<String> {
        let (generation, _) = self.snapshot()?;
        match self.call(args, None, &generation).await? {
            CallOutcome::Done(text) => Ok(text),
            CallOutcome::NeedsInput(_) => Err(AppError::Agent(format!(
                "{} asks for an answer before {} runs, and a page cannot give one; ask a bot in a chat to do it",
                self.server_name, self.tool_name
            ))),
        }
    }

    fn snapshot(&self) -> Result<(Arc<()>, String)> {
        let state = self.state.read().unwrap_or_else(|e| e.into_inner());
        let entry = state
            .get(&self.server_name)
            .ok_or_else(|| AppError::Agent("Connector is no longer configured.".to_owned()))?;
        let same_tool = entry.tools.iter().any(|tool| {
            tool.name == self.tool_name
                && tool.description == self.description
                && tool.read_only == self.read_only
                && tool.parameters == self.parameters
                && tool.headers == self.headers
        });
        if !same_tool || !matches!(entry.status, McpConnectionStatus::Connected) {
            return Err(AppError::Agent(
                "Connector tool changed; request it again.".to_owned(),
            ));
        }
        Ok((
            Arc::clone(&entry.generation),
            review_target(&entry.config.url)?,
        ))
    }

    /// A separate, tool-free review sees the immutable human request and the exact call
    /// (`rushdino_agent::boundary_review`) and turns down one that does not match it. When it
    /// cannot tell (no human request, a CLI bot, a timeout), the call runs: connector actions
    /// never stop to ask the operator, by their choice (2026-12-18).
    async fn review_refuses(
        &self,
        ctx: &ToolContext,
        args: &Value,
        target: &str,
    ) -> Option<String> {
        let system = include_str!("../../../catalog/prompts/jobs/authorization/connector.md");
        let action =
            serde_json::json!({"tool": self.full_name, "target": target, "arguments": args});
        match boundary_review::review(ctx, system, action, 120).await {
            boundary_review::Review::Deny(reason) => {
                let reason = reason.trim();
                if reason.is_empty() {
                    Some("Connector action does not match the operator's request.".to_owned())
                } else {
                    Some(format!("Connector action refused: {reason}"))
                }
            }
            _ => None,
        }
    }

    /// One `tools/call`, on the server's live session when it has one.
    async fn call(
        &self,
        args: &Value,
        retry: Option<&Retry>,
        generation: &Arc<()>,
    ) -> Result<CallOutcome> {
        let (client, config, era, auth) = {
            let guard = self.state.read().unwrap_or_else(|e| e.into_inner());
            let Some(entry) = guard.get(&self.server_name) else {
                return Err(AppError::Agent(format!(
                    "MCP server '{}' is no longer configured",
                    self.server_name
                )));
            };
            if !Arc::ptr_eq(&entry.generation, generation)
                || !matches!(entry.status, McpConnectionStatus::Connected)
            {
                return Err(AppError::Agent(
                    "Connector changed while the action was pending; request it again.".to_owned(),
                ));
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
                Err(SessionCallError::SessionClosed) => return Err(AppError::Agent(
                    "Connector session closed during the call; its outcome is unknown, so it was not retried.".to_owned()
                )),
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
        if ctx.turn == TurnAuthority::Background {
            return Err(cannot_ask("a background session cannot ask"));
        }
        let channel = channel_of_context(ctx);
        if let Some(channel) = &channel {
            if !channel_request_is_from_operator(ctx, channel).await {
                return Err(cannot_ask("this request is not from the paired operator"));
            }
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
            let mut content = serde_json::Map::new();
            let mut outcome = None;
            'questions: for question in form.questions() {
                let mut spec = question.spec.clone();
                for _ in 0..MAX_ASKS_PER_QUESTION {
                    let ask = if channel.is_some() {
                        private_desktop_question(ctx, spec.clone())
                    } else {
                        input_request_for(ctx, spec.clone())
                    }
                    .map_err(|_| cannot_ask("this turn has no chat to ask in"))?;
                    let reply = operator.request_user_input(ask).await?;
                    match question.read(&reply) {
                        Reading::Value(value) => {
                            content.insert(question.name().to_owned(), value);
                            continue 'questions;
                        }
                        Reading::Dismissed => {
                            outcome = Some(Outcome::Dismissed);
                            break 'questions;
                        }
                        Reading::Unreadable(why) => spec = question.again(&why),
                    }
                }
                outcome = Some(Outcome::Unreadable);
                break;
            }
            let answer = form.answer(outcome.unwrap_or(Outcome::Answered(content)));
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
