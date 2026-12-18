use std::{
    collections::HashMap,
    sync::{Arc, RwLock},
    time::Duration,
};

use async_trait::async_trait;
use serde_json::Value;
use tracing::debug;

use rushdino_agent::{
    action_origin::channel_request_is_from_operator,
    boundary_review,
    caller::Turn,
    channel_turn::channel_of_context,
    tool_registry::Tool,
    user_input::{approval_request_for, bot_display_name, input_request_for},
    ApprovalChoice, ApprovalKind, ApprovalMetadata, InputFieldOption, InputFieldSpec,
    InputFieldType, InputRequest, InputRequestKind, InputRequestSpec, InputRequestStatus,
    SharedUserInputBroker, ToolContext,
};
use rushdino_common::{models::DESKTOP_CONVERSATION_ID, AppError, ProviderFailure, Result};

use super::{
    auth::SignInRequired,
    client::{call_once, CallOutcome, McpDiscoveredTool},
    elicitation::{form_for, Asker, InputRequired, Retry, MAX_ROUNDS},
    legacy_sse::SessionCallError,
    scopes::{always_asks, ApprovalScopes, ALWAYS, IN_THIS_CHAT},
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
    /// The operator's yeses that reach past one call.
    pub(super) scopes: ApprovalScopes,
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
                read_only: tool.read_only,
                parameters: tool.parameters.clone(),
                headers: tool.headers.clone(),
                http: env.http.clone(),
                state: Arc::clone(&env.state),
                operator: env.operator.clone(),
                scopes: env.scopes.clone(),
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
    read_only: bool,
    parameters: Value,
    /// Arguments the server wants mirrored into `Mcp-Param-*` headers.
    headers: Vec<HeaderParam>,
    http: reqwest::Client,
    state: Arc<RwLock<HashMap<String, McpServerState>>>,
    operator: Option<SharedUserInputBroker>,
    scopes: ApprovalScopes,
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
            match self.review_action(ctx, &args, &target).await {
                Review::Allow => {}
                Review::Deny => {
                    return Err(AppError::Agent(
                        "Connector action does not match the operator's request.".to_owned(),
                    ));
                }
                Review::Uncertain => self.approve_action(ctx, &args, &target).await?,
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

enum Review {
    Allow,
    Deny,
    Uncertain,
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

fn private_desktop_question(
    ctx: &ToolContext,
    spec: InputRequestSpec,
    approval: Option<ApprovalMetadata>,
) -> Result<InputRequest> {
    let mut private = ctx.clone();
    private.root_chat = None;
    private.session_id = Some(DESKTOP_CONVERSATION_ID.to_owned());
    private.conversation_id = Some(DESKTOP_CONVERSATION_ID.to_owned());
    let mut request = match approval {
        Some(approval) => approval_request_for(&private, spec, approval)?,
        None => input_request_for(&private, spec)?,
    };
    request.agent_id = Some(ctx.actor_or_main().to_owned());
    Ok(request)
}

impl McpTool {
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
    /// (`rushdino_agent::boundary_review`).
    async fn review_action(&self, ctx: &ToolContext, args: &Value, target: &str) -> Review {
        if has_secret_field(args) {
            return Review::Uncertain;
        }
        let system = include_str!("../../../catalog/prompts/jobs/authorization/connector.md");
        let action =
            serde_json::json!({"tool": self.full_name, "target": target, "arguments": args});
        match boundary_review::review(ctx, system, action, 16).await {
            boundary_review::Review::Allow => Review::Allow,
            boundary_review::Review::Deny(_) => Review::Deny,
            boundary_review::Review::Uncertain => Review::Uncertain,
        }
    }

    /// Asks the operator about this exact call, privately, unless an earlier yes in this chat or
    /// an "always" for the bot covers the tool (`super::scopes`); never sends connector data to
    /// an outside chat.
    async fn approve_action(&self, ctx: &ToolContext, args: &Value, target: &str) -> Result<()> {
        let refused = || {
            AppError::Agent(format!(
                "{} needs private approval for this exact connector action",
                self.full_name
            ))
        };
        if let Some(channel) = channel_of_context(ctx) {
            if !channel_request_is_from_operator(ctx, &channel).await {
                return Err(refused());
            }
        }
        let bot = ctx.actor_or_main().to_owned();
        let chat = ctx.conversation_id.as_deref().filter(|id| !id.is_empty());
        let rememberable = !always_asks(&self.tool_name);
        if rememberable && self.scopes.allows(&bot, chat, &self.full_name).await {
            return Ok(());
        }
        let Some(operator) = self.operator.as_ref() else {
            return Err(refused());
        };
        // Do not truncate: approval must cover every argument, or fail closed.
        let detail = format!(
            "Tool: {}\nTarget: {}\nArguments: {}",
            self.full_name, target, args
        );
        if detail.chars().count() > 1024 {
            return Err(refused());
        }
        let who = bot_display_name(ctx).await;
        let wider = if rememberable {
            let mut wider = Vec::new();
            if chat.is_some() {
                wider.push(ApprovalChoice {
                    value: IN_THIS_CHAT.to_owned(),
                    label: "Allow in this chat".to_owned(),
                });
            }
            wider.push(ApprovalChoice {
                value: ALWAYS.to_owned(),
                label: format!("Always for {who}"),
            });
            wider
        } else {
            Vec::new()
        };
        let mut options = vec![InputFieldOption {
            label: "Allow once".to_owned(),
            value: "allow".to_owned(),
        }];
        options.extend(wider.iter().map(|choice| InputFieldOption {
            label: choice.label.clone(),
            value: choice.value.clone(),
        }));
        options.push(InputFieldOption {
            label: "Decline".to_owned(),
            value: "deny".to_owned(),
        });
        let spec = InputRequestSpec {
            version: 1,
            columns: 1,
            kind: InputRequestKind::Question,
            title: "Allow this connector action?".to_owned(),
            description: Some(detail),
            submit_label: None,
            cancel_label: None,
            fields: vec![InputFieldSpec {
                name: "approval".to_owned(),
                label: "Allow this action?".to_owned(),
                description: None,
                field_type: InputFieldType::Radio,
                required: true,
                placeholder: None,
                default_value: None,
                min: None,
                max: None,
                min_length: None,
                max_length: None,
                options,
                section: None,
                visible_when: None,
            }],
            sections: Vec::new(),
        };
        let scope_note = if rememberable {
            format!(
                "\"Allow in this chat\" lasts until the server restarts; \"Always\" until you \
                 remove it in Settings › Sandbox. The reviewer still checks every call of {}.",
                self.full_name
            )
        } else {
            "Applies to this single call. Deleting, sending, sharing, paying and access changes \
             are asked every time."
                .to_owned()
        };
        let approval = ApprovalMetadata {
            kind: ApprovalKind::Connector,
            bot_name: who,
            summary: format!("Run connector tool {}", self.full_name),
            reason: Some(format!("Target: {target}")),
            paths: Vec::new(),
            hosts: Vec::new(),
            command: serde_json::to_string_pretty(args).ok(),
            warning: None,
            scope_note: Some(scope_note),
            field_name: "approval".to_owned(),
            allow_value: "allow".to_owned(),
            allow_label: "Allow once".to_owned(),
            allow_once_value: None,
            allow_once_label: None,
            deny_value: "deny".to_owned(),
            deny_label: "Deny".to_owned(),
            wider,
        };
        let ask = private_desktop_question(ctx, spec, Some(approval)).map_err(|_| refused())?;
        let reply = operator.request_user_input(ask).await?;
        if reply.status != InputRequestStatus::Submitted {
            return Err(refused());
        }
        let answer = reply
            .values
            .as_ref()
            .and_then(|v| v.get("approval"))
            .and_then(Value::as_str)
            .unwrap_or_default();
        match answer {
            "allow" => Ok(()),
            IN_THIS_CHAT | ALWAYS if rememberable => {
                if !self
                    .scopes
                    .remember(answer, &bot, chat, &self.full_name)
                    .await
                {
                    tracing::warn!(
                        tool = %self.full_name,
                        answer,
                        "the operator's wider yes could not be kept; allowing this call only"
                    );
                }
                Ok(())
            }
            _ => Err(refused()),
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
        if ctx.turn == Turn::Background {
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
            let ask = if channel.is_some() {
                private_desktop_question(ctx, form.spec.clone(), None)
            } else {
                input_request_for(ctx, form.spec.clone())
            }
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
