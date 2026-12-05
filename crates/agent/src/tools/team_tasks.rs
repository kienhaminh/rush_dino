use std::sync::{Arc, Weak};

use async_trait::async_trait;
use rushdino_providers::Provider;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::SqlitePool;

use rushdino_common::{AppError, Result};

use super::require_non_empty;
use crate::{
    agent_manager::{AgentManager, AgentTemplate, BotAvatarSpec},
    agent_message_store::AgentMessageStore,
    bot_tasks::{BotTaskStatus, BotTaskStore, CreateBotTaskInput, UpdateBotTaskInput},
    skill_manager::SkillManager,
    team_inbox::{SendAgentMessageInput, TeamInbox},
    team_ops::{
        create_agent_for_caller, normalize_agent_name, update_agent_for_caller,
        BotCapabilityContext, PersistTeammateInput,
    },
    tool_contract::{ToolAvailability, ToolCategory, ToolContext, ToolMetadata, TypedTool},
    tool_registry::ToolRegistry,
};

#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TeamTaskAction {
    List,
    Get,
    Create,
    Update,
    Delete,
    Dispatch,
    ListAgents,
    GetAgent,
    CreateAgent,
    UpdateAgent,
}

#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TeamTaskStatusArg {
    Backlog,
    InProgress,
    Review,
    Blocked,
    Done,
}

impl TeamTaskStatusArg {
    fn as_str(&self) -> &'static str {
        match self {
            Self::Backlog => "backlog",
            Self::InProgress => "in_progress",
            Self::Review => "review",
            Self::Blocked => "blocked",
            Self::Done => "done",
        }
    }
}

#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TeamTaskPriorityArg {
    Low,
    Medium,
    High,
    Urgent,
}

impl TeamTaskPriorityArg {
    fn as_str(&self) -> &'static str {
        match self {
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
            Self::Urgent => "urgent",
        }
    }
}

#[derive(Deserialize, JsonSchema)]
pub struct TeamTasksArgs {
    /// Operation to execute
    pub action: TeamTaskAction,
    /// Task id (for `get`, `update`, `delete`, `dispatch`) or bot id (for `get_agent`)
    pub id: Option<String>,
    /// Task title (`create`, `update`)
    pub title: Option<String>,
    /// Task details (`create`, `update`)
    pub description: Option<String>,
    /// Filter status (`list`) or target status (`create`, `update`)
    pub status: Option<TeamTaskStatusArg>,
    /// Task priority (`create`, `update`)
    pub priority: Option<TeamTaskPriorityArg>,
    /// Assigned bot id (`create`, `update`)
    pub assigned_agent: Option<String>,
    /// Column position (`update`)
    pub position: Option<i64>,
    /// Expected proof of completion (`create`, `update`)
    pub expected_proof: Option<String>,
    /// Task labels such as `build:<session_id>`
    pub labels: Option<Vec<String>>,
    /// Target bot id override for `dispatch`, or bot id for `create_agent` / `update_agent`
    pub agent_id: Option<String>,
    /// Bot name/id fallback for `create_agent` when `agent_id` is omitted
    pub name: Option<String>,
    /// Bot display name (`create_agent`, `update_agent`)
    pub display_name: Option<String>,
    /// Bot system prompt (`create_agent`, `update_agent`)
    pub system_prompt: Option<String>,
    /// Bot self-declared rules (`create_agent`, `update_agent`; pass empty string to clear)
    pub rules: Option<String>,
    /// Comma-separated skills (`create_agent`, `update_agent`)
    pub skills: Option<String>,
    /// Comma-separated tools allowlist (`create_agent`, `update_agent`; pass empty string to clear)
    pub tools: Option<String>,
    /// Bot icon emoji (`create_agent`, `update_agent`)
    pub icon: Option<String>,
    /// Bot accent color (`create_agent`, `update_agent`; pass empty string to clear)
    pub color: Option<String>,
    /// Procedural avatar configuration (`create_agent`, `update_agent`)
    pub avatar: Option<BotAvatarSpec>,
    /// Comma-separated claim tags (`create_agent`, `update_agent`)
    pub claim_tags: Option<String>,
    /// Whether the bot accepts inbox dispatches (`create_agent`, `update_agent`)
    pub inbox_enabled: Option<bool>,
    /// Model capability tier (`fast`, `balanced`, `deep`) (`create_agent`, `update_agent`)
    pub model_tier: Option<String>,
    /// Provider profile id (`create_agent`, `update_agent`; pass empty string to clear)
    pub profile_id: Option<String>,
    /// Pinned model id (`create_agent`, `update_agent`; pass empty string to clear)
    pub model: Option<String>,
    /// Reasoning effort (`off`, `minimal`, `low`, `medium`, `high`, `xhigh`, `max`, `adaptive`)
    pub effort: Option<String>,
    /// Filter assignee on `list` (`unassigned` or bot id)
    pub agent: Option<String>,
    /// Search query on `list`
    pub q: Option<String>,
}

/// In-process Kanban board (`bot_tasks`) and bot roster/definition tool.
pub struct TeamTasksTool {
    tasks: BotTaskStore,
    agent_manager: Arc<AgentManager>,
    inbox: TeamInbox,
    tool_registry: Option<Weak<ToolRegistry>>,
    skills: Option<Arc<SkillManager>>,
    provider: Option<Arc<Provider>>,
}

impl TeamTasksTool {
    pub fn new(
        pool: Arc<SqlitePool>,
        message_store: Arc<AgentMessageStore>,
        agent_manager: Arc<AgentManager>,
    ) -> Self {
        Self {
            tasks: BotTaskStore::new(pool),
            inbox: TeamInbox::new(message_store, agent_manager.clone()),
            agent_manager,
            tool_registry: None,
            skills: None,
            provider: None,
        }
    }

    pub fn with_capabilities(
        mut self,
        tool_registry: Weak<ToolRegistry>,
        skills: Arc<SkillManager>,
        provider: Option<Arc<Provider>>,
    ) -> Self {
        self.tool_registry = Some(tool_registry);
        self.skills = Some(skills);
        self.provider = provider;
        self
    }

    fn validate_assigned_agent(&self, raw: Option<&str>) -> Result<()> {
        let Some(agent) = raw.map(normalize_agent_name).filter(|s| !s.is_empty()) else {
            return Ok(());
        };
        if self.agent_manager.get(&agent).is_none() {
            return Err(AppError::Validation(format!("unknown agent: {agent}")));
        }
        Ok(())
    }

    async fn persist_agent_action(
        &self,
        ctx: &ToolContext,
        args: TeamTasksArgs,
        create: bool,
    ) -> Result<Value> {
        let raw_name = if create {
            args.agent_id.or(args.name)
        } else {
            args.agent_id
        };
        let name = require_non_empty(raw_name, "agent_id")?;
        let input = PersistTeammateInput {
            name,
            display_name: args.display_name,
            description: args.description,
            system_prompt: args.system_prompt.unwrap_or_default(),
            rules: args.rules,
            icon: args.icon,
            tools: args.tools,
            skills: args.skills,
            color: args.color,
            avatar: args.avatar,
            inbox_enabled: args.inbox_enabled,
            claim_tags: args.claim_tags,
            profile_id: args.profile_id,
            model: args.model,
            model_tier: args.model_tier,
            effort: args.effort,
            ..PersistTeammateInput::default()
        };
        let registry_arc = self.tool_registry.as_ref().and_then(Weak::upgrade);
        let caps = BotCapabilityContext {
            tool_registry: registry_arc.as_deref(),
            skill_manager: self.skills.as_deref(),
            provider: self.provider.as_deref(),
        };
        let saved = if create {
            create_agent_for_caller(ctx, &self.agent_manager, caps, input).await?
        } else {
            update_agent_for_caller(ctx, &self.agent_manager, caps, input).await?
        };
        Ok(bot_summary(saved))
    }
}

#[async_trait]
impl TypedTool for TeamTasksTool {
    type Args = TeamTasksArgs;
    type Output = Value;

    fn name(&self) -> &str {
        "team_tasks"
    }

    fn metadata(&self) -> ToolMetadata {
        ToolMetadata::builtin(
            "team_tasks",
            ToolCategory::Registered,
            ToolAvailability::BaseBot,
        )
    }

    fn concurrency_safe_for_args(&self, args: &Value) -> bool {
        matches!(
            args.get("action").and_then(Value::as_str),
            Some("list" | "get" | "list_agents" | "get_agent")
        )
    }

    fn description(&self) -> &str {
        "Manage shared Kanban board tasks (`backlog`, `in_progress`, `review`, `blocked`, `done`), \
         inspect available team bots (`list_agents`, `get_agent`), and (for Main in operator chat) \
         create or update bot definitions (`create_agent`, `update_agent`)."
    }

    async fn call(&self, ctx: &ToolContext, args: Self::Args) -> Result<Self::Output> {
        match args.action {
            TeamTaskAction::List => {
                let status = args
                    .status
                    .map(|s| BotTaskStatus::parse(s.as_str()))
                    .transpose()?;
                let items = self
                    .tasks
                    .list(status, args.agent.as_deref(), args.q.as_deref())
                    .await?;
                Ok(json!({ "items": items }))
            }
            TeamTaskAction::Get => {
                let id = require_non_empty(args.id, "id")?;
                let task = self
                    .tasks
                    .get(&id)
                    .await?
                    .ok_or_else(|| AppError::NotFound(format!("unknown task: {id}")))?;
                Ok(json!(task))
            }
            TeamTaskAction::Create => {
                let title = require_non_empty(args.title, "title")?;
                self.validate_assigned_agent(args.assigned_agent.as_deref())?;
                let task = self
                    .tasks
                    .create(CreateBotTaskInput {
                        title,
                        description: args.description.unwrap_or_default(),
                        status: args.status.map(|s| s.as_str().to_owned()),
                        priority: args.priority.map(|p| p.as_str().to_owned()),
                        assigned_agent: args.assigned_agent,
                        expected_proof: args.expected_proof,
                        labels: args.labels.unwrap_or_default(),
                        created_by: Some(ctx.actor_or_main().to_owned()),
                        origin_channel_id: crate::channel_turn::channel_of_context(ctx),
                    })
                    .await?;
                Ok(json!(task))
            }
            TeamTaskAction::Update => {
                let id = require_non_empty(args.id, "id")?;
                self.validate_assigned_agent(args.assigned_agent.as_deref())?;
                let task = self
                    .tasks
                    .update(
                        &id,
                        UpdateBotTaskInput {
                            title: args.title,
                            description: args.description,
                            status: args.status.map(|s| s.as_str().to_owned()),
                            priority: args.priority.map(|p| p.as_str().to_owned()),
                            assigned_agent: args.assigned_agent,
                            position: args.position,
                            expected_proof: args.expected_proof,
                            labels: args.labels,
                        },
                    )
                    .await?;
                Ok(json!(task))
            }
            TeamTaskAction::Delete => {
                let id = require_non_empty(args.id, "id")?;
                if !self.tasks.delete(&id).await? {
                    return Err(AppError::NotFound(format!("unknown task: {id}")));
                }
                Ok(json!({ "deleted": true, "id": id }))
            }
            TeamTaskAction::Dispatch => {
                let id = require_non_empty(args.id, "id")?;
                let task = self
                    .tasks
                    .get(&id)
                    .await?
                    .ok_or_else(|| AppError::NotFound(format!("unknown task: {id}")))?;
                let target_agent = args
                    .agent_id
                    .map(|raw| normalize_agent_name(&raw))
                    .filter(|s| !s.is_empty())
                    .or_else(|| task.assigned_agent.clone())
                    .ok_or_else(|| {
                        AppError::Validation("choose an assigned bot before dispatching".into())
                    })?;
                self.validate_assigned_agent(Some(&target_agent))?;

                let mut prompt = format!("[Board task: {}]", task.title);
                if !task.description.trim().is_empty() {
                    prompt.push_str("\n\n");
                    prompt.push_str(task.description.trim());
                }
                if let Some(proof) = task
                    .expected_proof
                    .as_deref()
                    .filter(|s| !s.trim().is_empty())
                {
                    prompt.push_str("\n\nExpected proof: ");
                    prompt.push_str(proof);
                }

                let delivered = self
                    .inbox
                    .send_message(
                        ctx,
                        SendAgentMessageInput {
                            to: target_agent.clone(),
                            content: prompt,
                            kind: Some("request".to_owned()),
                            expected_proof: task.expected_proof.clone(),
                            ..SendAgentMessageInput::default()
                        },
                    )
                    .await?;
                let updated = self
                    .tasks
                    .mark_dispatched(&id, &target_agent, &delivered.message.id)
                    .await?;
                Ok(json!({
                    "task": updated,
                    "messageId": delivered.message.id,
                    "status": delivered.status,
                    "blockedReason": delivered.blocked_reason,
                }))
            }
            TeamTaskAction::ListAgents => {
                let items: Vec<Value> = self
                    .agent_manager
                    .list()
                    .into_iter()
                    .map(bot_summary)
                    .collect();
                Ok(json!({ "items": items }))
            }
            TeamTaskAction::GetAgent => {
                let raw_id = require_non_empty(args.id, "id")?;
                let id = normalize_agent_name(&raw_id);
                let agent = self
                    .agent_manager
                    .get(&id)
                    .ok_or_else(|| AppError::NotFound(format!("unknown agent: {id}")))?;
                Ok(bot_summary(agent))
            }
            TeamTaskAction::CreateAgent => self.persist_agent_action(ctx, args, true).await,
            TeamTaskAction::UpdateAgent => self.persist_agent_action(ctx, args, false).await,
        }
    }
}

fn bot_summary(agent: AgentTemplate) -> Value {
    json!({
        "id": agent.name,
        "displayName": agent.display_name,
        "description": agent.description,
        "rules": agent.rules,
        "icon": agent.icon,
        "color": agent.color,
        "avatar": agent.avatar,
        "claimTags": agent.claim_tags,
        "tools": agent.tools,
        "skills": agent.skills,
        "inboxEnabled": agent.inbox_enabled,
        "modelTier": agent.model_tier,
        "profileId": agent.profile_id,
        "model": agent.model,
        "effort": agent.effort,
        "spaceId": agent.space_id,
        "spaceLead": agent.space_lead,
    })
}

#[cfg(test)]
#[path = "team_tasks_tests.rs"]
mod tests;
