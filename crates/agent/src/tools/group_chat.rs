//! Long-lived group chats. Bot authorship and access always come from the turn.
use std::sync::Arc;

use async_trait::async_trait;
use rushdino_common::{AppError, Result};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{json, Value};

use super::require_non_empty;
use crate::{
    agent_manager::AgentManager,
    agent_message_store::AgentMessageStore,
    board_work::{BoardWork, Dispatch, NewTask},
    groups::{parts, wakes::group_of_conversation, CreateGroup, Groups, PostMessage, UpdateGroup},
    team_ops::{is_main_operator_turn, is_peer_operator_turn},
    tool_contract::{snake_case_keys, ToolCategory, ToolContext, ToolMetadata, TypedTool},
};

#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
enum Action {
    List,
    Get,
    Create,
    Update,
    SendMessage,
    /// In a group turn the task is a part of its work and starts by itself.
    CreateTask,
    /// Record the outcome of your own part, or of the currently dispatched group card.
    CompleteTask,
}

#[derive(Deserialize, JsonSchema)]
pub struct GroupChatArgs {
    action: Action,
    /// Required except when creating, listing or working inside the current group.
    group_id: Option<String>,
    /// Group or task title.
    title: Option<String>,
    /// Task details.
    description: Option<String>,
    /// A member's bot ID or slug, subject to normal board permissions. In a group turn, any
    /// member; you unless you name someone.
    assignee: Option<String>,
    /// IDs of parts that must be done before this one starts (`create_task` in a group turn).
    after: Option<Vec<String>>,
    /// The place in the shared file this part works on, named as the file names it: a track, a
    /// section, a heading, a frame, a clip (`create_task`). Your cursor rests there.
    area: Option<String>,
    /// Your part to complete, when you hold several.
    task_id: Option<String>,
    /// Bot managing membership and group settings. Defaults to the creator.
    lead: Option<String>,
    /// Initial members, by bot ID or slug.
    members: Option<Vec<String>>,
    /// Members to invite on update.
    add: Option<Vec<String>>,
    /// Members to remove on update. Transfer leadership before removing the lead.
    remove: Option<Vec<String>>,
    /// Shared Space ID. An empty string unlinks it on update.
    space_id: Option<String>,
    /// Required for complete_task: completed, in_progress or needs_you.
    status: Option<String>,
    /// Message to send, or a one-line result for complete_task.
    body: Option<String>,
    /// What you tested in the result itself, what came out, and what you could not check
    /// (`complete_task` with status completed).
    checked: Option<String>,
    /// HTTP(S) or Space file links supporting the result (`complete_task`). Name other files
    /// and commits in `body`.
    evidence: Option<Vec<String>>,
    /// Message ID when posting a reply.
    parent_id: Option<String>,
    /// Read messages older than this sequence number.
    before: Option<i64>,
    limit: Option<i64>,
}

pub struct GroupChatTool {
    groups: Groups,
    board: BoardWork,
}

impl GroupChatTool {
    pub fn new(messages: Arc<AgentMessageStore>, manager: Arc<AgentManager>) -> Self {
        Self {
            groups: Groups::new(messages.clone()),
            board: BoardWork::new(messages.pool().clone(), messages, manager),
        }
    }
}

fn current_group(ctx: &ToolContext) -> Option<&str> {
    ctx.conversation_id
        .as_deref()
        .and_then(group_of_conversation)
}

fn internal_assignment(ctx: &ToolContext) -> bool {
    ctx.internal_peer_assignment
        && ctx.turn == crate::caller::Turn::Agent
        && !ctx.actor_id.is_empty()
        && !ctx.is_main()
        && ctx.delegation_depth == 0
        && ctx.channel_receipt_id.is_none()
        && !ctx.channel_group
        && ctx.telegram_card_dm_id.is_none()
        && crate::channel_turn::channel_of_context(ctx).is_none()
}

#[async_trait]
impl TypedTool for GroupChatTool {
    type Args = GroupChatArgs;
    type Output = Value;

    const SPEC: &'static crate::tool_catalog::ToolSpec = &crate::tool_catalog::GROUP_CHAT;

    fn metadata(&self) -> ToolMetadata {
        ToolMetadata::builtin(Self::SPEC.name, ToolCategory::Agents)
    }

    fn concurrency_safe_for_args(&self, args: &Value) -> bool {
        matches!(
            args.get("action").and_then(Value::as_str),
            Some("get" | "list")
        )
    }

    fn offered(&self, ctx: &ToolContext) -> bool {
        is_main_operator_turn(ctx)
            || is_peer_operator_turn(ctx)
            || internal_assignment(ctx)
            || ((current_group(ctx).is_some() || ctx.group_task_receipt.is_some())
                && ctx.delegation_depth == 0
                && ctx.turn != crate::caller::Turn::Background
                && ctx.channel_receipt_id.is_none()
                && !ctx.channel_group
                && ctx.telegram_card_dm_id.is_none()
                && crate::channel_turn::channel_of_context(ctx).is_none())
    }

    async fn call(&self, ctx: &ToolContext, args: Self::Args) -> Result<Value> {
        let current = current_group(ctx);
        let receipt = ctx.group_task_receipt.as_deref();
        if !self.offered(ctx)
            || (internal_assignment(ctx)
                && !is_main_operator_turn(ctx)
                && !is_peer_operator_turn(ctx)
                && receipt.is_none()
                && current.is_none()
                && !matches!(
                    args.action,
                    Action::List | Action::Get | Action::Create | Action::SendMessage
                ))
            || (receipt.is_some()
                && !matches!(
                    args.action,
                    Action::Get | Action::SendMessage | Action::CompleteTask
                ))
            || current.is_some_and(|group| {
                (receipt.is_none() && matches!(args.action, Action::Create))
                    || args.group_id.as_deref().is_some_and(|id| id != group)
            })
        {
            return Err(AppError::forbidden(
                "group_scope",
                "A group turn works in its own group. A group card only allows get, send_message and complete_task.",
            ));
        }
        let actor =
            rushdino_common::bot_identity::resolve(self.groups.pool(), ctx.actor_or_main()).await?;
        let card = if let Some(receipt) = receipt {
            let card = crate::group_work::active_group_card(self.groups.pool(), &actor, receipt)
                .await?
                .filter(|(id, _)| {
                    args.group_id
                        .as_ref()
                        .is_none_or(|requested| requested == id)
                })
                .ok_or_else(|| {
                    AppError::forbidden("group_scope", "Use the active card's group only")
                })?;
            Some(card)
        } else {
            None
        };
        let in_turn = current.map(str::to_owned);
        let current = in_turn
            .clone()
            .or_else(|| card.as_ref().map(|(group, _)| group.clone()));
        let current = current.as_deref();
        let id = || {
            require_non_empty(
                args.group_id.clone().or_else(|| current.map(str::to_owned)),
                "group_id",
            )
        };
        // A group turn completes its own part; a dispatched card is bound by its receipt.
        let card = match (card, current) {
            (None, Some(group)) if matches!(args.action, Action::CompleteTask) => {
                parts::under_way(self.groups.pool(), group, &actor, args.task_id.as_deref())
                    .await?
                    .map(|task| (group.to_owned(), task))
            }
            (card, _) => card,
        };
        let value = match args.action {
            Action::List => {
                let items = match current {
                    Some(group) => vec![self.groups.get(&actor, group, None, 1).await?.group],
                    None => self.groups.list(&actor).await?,
                };
                json!({"items":items})
            }
            Action::Get => {
                let detail = self
                    .groups
                    .detail(
                        &actor,
                        &id()?,
                        args.before,
                        args.limit.unwrap_or(20).clamp(1, 50),
                    )
                    .await?;
                if let Some(last_id) = detail["messages"]
                    .as_array()
                    .and_then(|arr| arr.last())
                    .and_then(|m| m["id"].as_str())
                {
                    crate::tools::context_map::record_passive_read(
                        self.groups.pool(),
                        ctx,
                        &rushdino_context::gmsg_node_id(last_id),
                    )
                    .await;
                }
                detail
            }
            Action::Create => json!(
                self.groups
                    .create(
                        &actor,
                        CreateGroup {
                            title: require_non_empty(args.title, "title")?,
                            lead: args.lead.unwrap_or_else(|| actor.clone()),
                            members: args.members.unwrap_or_default(),
                            space_id: args.space_id,
                        }
                    )
                    .await?
            ),
            Action::Update => json!(
                self.groups
                    .update(
                        &actor,
                        &id()?,
                        UpdateGroup {
                            title: args.title,
                            lead: args.lead,
                            add: args.add.unwrap_or_default(),
                            remove: args.remove.unwrap_or_default(),
                            space_id: args.space_id,
                        }
                    )
                    .await?
            ),
            Action::SendMessage => {
                let group = id()?;
                let message = PostMessage {
                    body: require_non_empty(args.body, "body")?,
                    parent_id: args.parent_id,
                    silent: false,
                    request_id: ctx.tool_call_id.as_ref().map(|id| format!("tool:{id}")),
                };
                json!(match in_turn {
                    Some(_) => self.groups.say(&actor, &group, message).await?,
                    None => self.groups.post(&actor, &group, message).await?,
                })
            }
            Action::CompleteTask => {
                let (_, task_id) = card.ok_or_else(|| {
                    AppError::forbidden("group_scope", "You hold no part or card under way here")
                })?;
                let status = require_non_empty(args.status, "status")?;
                let note = require_non_empty(args.body, "body")?;
                let (task, _) = self
                    .board
                    .for_turn(ctx)
                    .await?
                    .complete(
                        Some(task_id),
                        Some(&status),
                        Some(note),
                        args.checked,
                        args.evidence.unwrap_or_default(),
                    )
                    .await?;
                json!({"id":task.id, "status":task.status})
            }
            Action::CreateTask => {
                let board = self.board.for_turn(ctx).await?;
                let title = require_non_empty(args.title, "title")?;
                let after = args.after.unwrap_or_default();
                match in_turn {
                    Some(group) => {
                        let run = ctx.run_id.as_deref();
                        let round =
                            parts::check_new(self.groups.pool(), &group, run, &title, &after)
                                .await?;
                        let task = board
                            .create_part(
                                &group,
                                title,
                                args.description.unwrap_or_default(),
                                args.assignee.as_deref(),
                                args.area,
                            )
                            .await?;
                        parts::add(self.groups.pool(), &round, &task.id, &after).await?;
                        json!(task)
                    }
                    None => {
                        if !after.is_empty() {
                            return Err(AppError::Validation(
                                "after works inside a group turn only".into(),
                            ));
                        }
                        let task = NewTask {
                            title: Some(title),
                            description: args.description,
                            assigned_agent: args.assignee,
                            ..Default::default()
                        };
                        let task = board.create_in_group(task, Some(&id()?)).await?;
                        match task.assigned_agent {
                            // A card with an owner starts at once.
                            Some(_) => match board.dispatch(Some(task.id), None).await? {
                                Dispatch::AlreadyDispatched { task }
                                | Dispatch::Held { task, .. }
                                | Dispatch::Sent { task, .. } => json!(task),
                            },
                            None => json!(task),
                        }
                    }
                }
            }
        };
        Ok(snake_case_keys(value))
    }
}
