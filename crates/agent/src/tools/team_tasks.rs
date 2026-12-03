use std::sync::Arc;

use async_trait::async_trait;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::SqlitePool;

use rushdino_common::{AppError, Result};

use super::require_non_empty;
use crate::{
    agent_manager::{AgentManager, AgentTemplate},
    agent_message_store::AgentMessageStore,
    bot_tasks::{BotTaskStatus, BotTaskStore, CreateBotTaskInput, UpdateBotTaskInput},
    team_inbox::{SendAgentMessageInput, TeamInbox},
    team_ops::normalize_agent_name,
    tool_contract::{ToolAvailability, ToolCategory, ToolContext, ToolMetadata, TypedTool},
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
    /// Target bot id override for `dispatch`
    pub agent_id: Option<String>,
    /// Filter assignee on `list` (`unassigned` or bot id)
    pub agent: Option<String>,
    /// Search query on `list`
    pub q: Option<String>,
}

/// In-process Kanban board (`bot_tasks`) and read-only bot roster tool.
pub struct TeamTasksTool {
    tasks: BotTaskStore,
    agent_manager: Arc<AgentManager>,
    inbox: TeamInbox,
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
        }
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

    fn description(&self) -> &str {
        "Manage shared Kanban board tasks (`backlog`, `in_progress`, `review`, `blocked`, `done`) \
         and inspect available team bots without leaving the backend."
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
        "claimTags": agent.claim_tags,
        "tools": agent.tools,
        "skills": agent.skills,
        "inboxEnabled": agent.inbox_enabled,
    })
}

#[cfg(test)]
#[path = "team_tasks_tests.rs"]
mod tests;
