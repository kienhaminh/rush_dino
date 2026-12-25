//! Manage Board checks from the private conversation that received the request.
use async_trait::async_trait;
use chrono::{DateTime, Duration, Utc};
use rushdino_common::{AppError, Result};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::SqlitePool;

use crate::{
    caller::TurnAuthority,
    heartbeat::{CreateGoal, HeartbeatStore},
    runtime_context::OperatorMessage,
    tool_contract::{ActionScope, ToolCategory, ToolContext, ToolMetadata, TypedTool},
};

#[derive(Clone, Copy, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum FollowUpAction {
    Create,
    List,
    Reschedule,
    Pause,
    Resume,
    Cancel,
    Enable,
    Disable,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct FollowUpArgs {
    action: FollowUpAction,
    /// Existing follow-up for reschedule, pause, resume, or cancel.
    #[serde(alias = "goal_id")]
    follow_up_id: Option<String>,
    /// Existing Board task being checked. Look it up with team_tasks if needed.
    task_id: Option<String>,
    /// Optional excerpt, retained for compatibility; authorization uses the whole operator message.
    #[serde(rename = "request")]
    #[schemars(skip)]
    _request: Option<String>,
    /// Operator message bearing the request, if more than one arrived during this turn.
    source_message_id: Option<String>,
    /// once (default) or until_assigned, which keeps reviewing hourly while unassigned.
    mode: Option<String>,
    /// Notify on unassigned or assigned. Required for create.
    notify_when: Option<String>,
    /// Relative delay from the operator message, e.g. 7200 for two hours.
    after_seconds: Option<i64>,
    /// Alternative to after_seconds, an absolute RFC 3339 timestamp with timezone.
    #[serde(alias = "at")]
    run_at: Option<String>,
}

pub struct FollowUpTool(pub SqlitePool);

/// An undelegated private operator turn, including direct desktop peer chats.
fn private_operator_turn(ctx: &ToolContext) -> bool {
    ctx.delegation_depth == 0
        && ctx.root_chat.is_none()
        && ctx.channel_receipt_id.is_none()
        && ctx.telegram_card_dm_id.is_none()
        && !ctx
            .operator_chat_id
            .as_deref()
            .is_some_and(|chat| crate::operator_chat::is_dm(&ctx.actor_id, chat))
        && !ctx.is_workspace_fenced()
        && crate::channel_turn::channel_of_context(ctx).is_none()
        && ((ctx.is_main() && ctx.turn == TurnAuthority::Main)
            || (!ctx.is_main() && ctx.turn == TurnAuthority::Agent && ctx.desktop_turn))
}

fn source(ctx: &ToolContext, id: Option<&str>) -> Result<OperatorMessage> {
    let denied =
        || AppError::Validation("follow_up requires the current private operator request".into());
    if !private_operator_turn(ctx) {
        return Err(denied());
    }
    ctx.operator_messages
        .read()
        .map_err(|_| denied())?
        .iter()
        .rev()
        .find(|m| {
            if ctx.turn == TurnAuthority::Main {
                Some(m.conversation_id.as_str()) == ctx.conversation_id.as_deref()
            } else {
                m.conversation_id == crate::operator_chat::home_id(&ctx.actor_id)
            }
        })
        .filter(|m| id.is_none_or(|id| m.id == id))
        .cloned()
        .ok_or_else(denied)
}

const AUTHORIZATION_PROMPT: &str =
    include_str!("../../../catalog/prompts/jobs/authorization/follow-up.md");

async fn authorize(
    ctx: &ToolContext,
    operator: &OperatorMessage,
    args: &FollowUpArgs,
) -> Result<()> {
    let action = match args.action {
        FollowUpAction::Create => "create",
        FollowUpAction::Reschedule => "reschedule",
        FollowUpAction::Pause => "pause",
        FollowUpAction::Resume => "resume",
        FollowUpAction::Cancel => "cancel",
        FollowUpAction::Enable => "enable_globally",
        FollowUpAction::Disable => "disable_globally",
        FollowUpAction::List => return Ok(()),
    };
    let input = json!({
        "operator_message": operator.text,
        "operator_said_at": operator.said_at.to_rfc3339(),
        "proposed_action": { "action": action, "task_id": args.task_id, "follow_up_id": args.follow_up_id,
            "mode": (args.action == FollowUpAction::Create).then(|| args.mode.as_deref().unwrap_or("once")), "notify_when": args.notify_when,
            "after_seconds": args.after_seconds, "run_at": args.run_at }
    });
    crate::operator_intent::authorize(
        ctx,
        operator,
        "follow-up",
        crate::tracing::Purpose::Heartbeat,
        AUTHORIZATION_PROMPT,
        input,
    )
    .await
}

fn due_at(args: &FollowUpArgs, base: DateTime<Utc>, recurring: bool) -> Result<DateTime<Utc>> {
    let due = match (&args.run_at, args.after_seconds) {
        (Some(run_at), None) => DateTime::parse_from_rfc3339(run_at)
            .map_err(|_| {
                AppError::Validation("run_at requires a timestamp with a timezone".into())
            })?
            .with_timezone(&Utc),
        (None, None) if recurring => crate::heartbeat::next_review(base),
        (None, Some(delay)) => Duration::try_seconds(delay)
            .and_then(|span| base.checked_add_signed(span))
            .ok_or_else(|| AppError::Validation("delay is outside the supported range".into()))?,
        _ => {
            return Err(AppError::Validation(
                "provide either at or after_seconds".into(),
            ))
        }
    };
    if due < base {
        return Err(AppError::Validation(
            "follow-up cannot precede its request".into(),
        ));
    }
    Ok(due)
}

#[async_trait]
impl TypedTool for FollowUpTool {
    type Args = FollowUpArgs;
    type Output = Value;

    const SPEC: &'static crate::tool_catalog::ToolSpec = &crate::tool_catalog::FOLLOW_UP;
    fn metadata(&self) -> ToolMetadata {
        ToolMetadata::builtin(Self::SPEC.name, ToolCategory::Agents)
    }
    /// Only an eligible private operator turn may schedule checks.
    fn offered(&self, ctx: &ToolContext) -> bool {
        private_operator_turn(ctx)
    }
    fn action_scope(&self, args: &Value) -> ActionScope {
        match args.get("action").and_then(Value::as_str) {
            Some("enable" | "disable") => ActionScope::Workspace,
            Some("create" | "list" | "reschedule" | "pause" | "resume" | "cancel") => {
                ActionScope::Conversation
            }
            _ => ActionScope::Workspace,
        }
    }

    async fn call(&self, ctx: &ToolContext, args: Self::Args) -> Result<Value> {
        let operator = source(ctx, args.source_message_id.as_deref())?;
        let chat = &operator.conversation_id;
        if ctx.turn != TurnAuthority::Main
            && matches!(
                args.action,
                FollowUpAction::Enable | FollowUpAction::Disable
            )
        {
            return Err(AppError::Validation(
                "only Main can change global scheduling".into(),
            ));
        }
        let store = HeartbeatStore::new(self.0.clone());
        if ctx.turn != TurnAuthority::Main {
            store.require_peer_source(&ctx.actor_id, &operator).await?;
        }
        if args.action != FollowUpAction::List {
            store.require_chat(chat).await?;
            authorize(ctx, &operator, &args).await?;
        }
        let follow_up_id = || {
            args.follow_up_id
                .as_deref()
                .filter(|s| !s.trim().is_empty())
                .ok_or_else(|| AppError::Validation("follow_up_id is required".into()))
        };
        let goal = match args.action {
            FollowUpAction::Create => {
                let mode = args.mode.as_deref().unwrap_or("once");
                let due = due_at(&args, operator.said_at, mode == "until_assigned")?;
                let task = args
                    .task_id
                    .as_deref()
                    .filter(|s| !s.trim().is_empty())
                    .ok_or_else(|| AppError::Validation("task_id is required".into()))?;
                let request = operator.text.trim();
                if request.is_empty() {
                    return Err(AppError::Validation("operator request is empty".into()));
                }
                let condition = args
                    .notify_when
                    .as_deref()
                    .ok_or_else(|| AppError::Validation("notify_when is required".into()))?;
                let key = rushdino_common::digest::sha256_null_delimited(&[
                    &operator.id,
                    task,
                    mode,
                    condition,
                    request,
                ]);
                let key = if ctx.turn == TurnAuthority::Agent {
                    format!(
                        "peer-v1:{}",
                        serde_json::to_string(&(&operator.id, &key)).map_err(|e| {
                            AppError::Agent(format!("invalid follow-up source: {e}"))
                        })?
                    )
                } else {
                    key
                };
                store
                    .create(CreateGoal {
                        request_key: key,
                        chat_id: chat.clone(),
                        task_id: task.to_owned(),
                        request: request.to_owned(),
                        mode: mode.to_owned(),
                        condition: condition.to_owned(),
                        wake_at: due,
                    })
                    .await?
            }
            FollowUpAction::List => {
                return Ok(
                    json!({"enabled":store.enabled().await?, "goals":store.list(chat).await?,
                         "recent_checks":store.recent_checks(chat).await?}),
                )
            }
            FollowUpAction::Enable | FollowUpAction::Disable => {
                let enabled = matches!(args.action, FollowUpAction::Enable);
                store.set_enabled(chat, enabled).await?;
                return Ok(json!({"enabled":enabled}));
            }
            FollowUpAction::Reschedule => {
                store
                    .reschedule(
                        chat,
                        follow_up_id()?,
                        due_at(&args, operator.said_at, false)?,
                    )
                    .await?
            }
            FollowUpAction::Pause => store.set_status(chat, follow_up_id()?, "paused").await?,
            FollowUpAction::Resume => store.set_status(chat, follow_up_id()?, "active").await?,
            FollowUpAction::Cancel => store.set_status(chat, follow_up_id()?, "cancelled").await?,
        };
        Ok(
            json!({"goal":goal, "enabled":store.enabled().await?, "requires_desktop_open":rushdino_common::server_lifetime::desktop_bound()}),
        )
    }
}

#[cfg(test)]
mod tests;
