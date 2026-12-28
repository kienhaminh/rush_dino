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
    groups::{
        wakes::group_of_conversation, CreateGroup, Groups, PostMessage, PostOrigin, UpdateGroup,
    },
    team_ops::is_operator_turn,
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
}

#[derive(Deserialize, JsonSchema)]
pub struct GroupChatArgs {
    action: Action,
    /// Required except when creating, listing or working inside the current group.
    group_id: Option<String>,
    /// Group title.
    title: Option<String>,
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
    /// Message to send.
    body: Option<String>,
    /// Message ID when posting a reply.
    parent_id: Option<String>,
    /// Read messages older than this sequence number.
    before: Option<i64>,
    limit: Option<i64>,
}

pub struct GroupChatTool {
    groups: Groups,
    _manager: Arc<AgentManager>,
}

impl GroupChatTool {
    pub fn new(messages: Arc<AgentMessageStore>, manager: Arc<AgentManager>) -> Self {
        Self {
            groups: Groups::new(messages),
            _manager: manager,
        }
    }
}

fn current_group(ctx: &ToolContext) -> Option<&str> {
    ctx.conversation_id
        .as_deref()
        .and_then(group_of_conversation)
}

fn new_peer_message(ctx: &ToolContext) -> bool {
    ctx.internal_peer_message == Some(crate::runtime_context::PeerMessage::New)
        && ctx.turn == crate::caller::TurnAuthority::Agent
        && !ctx.actor_id.is_empty()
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
        is_operator_turn(ctx)
            || new_peer_message(ctx)
            || (current_group(ctx).is_some()
                && ctx.delegation_depth == 0
                && ctx.turn != crate::caller::TurnAuthority::Background
                && ctx.channel_receipt_id.is_none()
                && !ctx.channel_group
                && ctx.telegram_card_dm_id.is_none()
                && crate::channel_turn::channel_of_context(ctx).is_none())
    }

    async fn call(&self, ctx: &ToolContext, args: Self::Args) -> Result<Value> {
        let current = current_group(ctx);
        if !self.offered(ctx)
            || (new_peer_message(ctx)
                && !is_operator_turn(ctx)
                && current.is_none()
                && !matches!(
                    args.action,
                    Action::List | Action::Get | Action::Create | Action::SendMessage
                ))
            || current.is_some_and(|group| {
                matches!(args.action, Action::Create)
                    || args.group_id.as_deref().is_some_and(|id| id != group)
            })
        {
            return Err(AppError::forbidden(
                "group_scope",
                "A group turn works in its own group only.",
            ));
        }
        let actor = rushdino_common::bot_identity::resolve(self.groups.pool(), ctx.actor()).await?;
        let id = || {
            require_non_empty(
                args.group_id.clone().or_else(|| current.map(str::to_owned)),
                "group_id",
            )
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
                let view = self
                    .groups
                    .get(
                        &actor,
                        &id()?,
                        args.before,
                        args.limit.unwrap_or(20).clamp(1, 50),
                    )
                    .await?;
                json!(view)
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
                let request = ctx
                    .operator_messages
                    .read()
                    .map_err(|_| AppError::Agent("Operator context unavailable".into()))?
                    .first()
                    .map(|m| m.id.clone());
                let origin = if current.is_some() {
                    PostOrigin::GroupRun(
                        ctx.run_id
                            .as_deref()
                            .ok_or_else(|| AppError::Conflict("Missing active group run".into()))?,
                    )
                } else {
                    PostOrigin::Request(
                        request
                            .as_deref()
                            .or(ctx.root_run_id.as_deref())
                            .or(ctx.run_id.as_deref())
                            .ok_or_else(|| {
                                AppError::Conflict("Missing group request origin".into())
                            })?,
                    )
                };
                json!(
                    self.groups
                        .post_from_turn(&actor, &group, message, origin)
                        .await?
                )
            }
        };
        Ok(snake_case_keys(value))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime_context::PeerMessage;

    #[test]
    fn replies_cannot_open_groups_or_discover_device_skills() {
        let mut ctx = ToolContext {
            actor_id: "peer".into(),
            internal_peer_message: Some(PeerMessage::New),
            ..Default::default()
        };
        assert!(new_peer_message(&ctx));
        assert!(crate::tools::skill_search::allows_device_skills(&ctx));
        ctx.internal_peer_message = Some(PeerMessage::FollowUp);
        assert!(!new_peer_message(&ctx));
        assert!(!crate::tools::skill_search::allows_device_skills(&ctx));
    }
}
