use std::sync::Arc;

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
    board_work::{BoardWork, Dispatch, NewSubtask, NewTask},
    bot_tasks::{BotTaskStatus, UpdateBotTaskInput},
    skill_manager::SkillManager,
    team_hierarchy::{HierarchyStore, Org},
    team_ops::{
        create_agent_for_caller, normalize_agent_name, update_agent_for_caller,
        BotCapabilityContext, PersistTeammateInput,
    },
    tool_contract::{ToolCategory, ToolContext, ToolMetadata, TypedTool},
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
    /// Your own board, and for a manager the boards of every bot below it.
    MyBoard,
    /// Leave a note on a task without changing it; the assignee reads it at its next turn.
    AddNote,
    /// Take a task and start it (one holder per task).
    Claim,
    /// Mark your task done, review, or blocked, with a result note.
    Complete,
    /// What every bot is doing now, and requests waiting between bots.
    TeamNow,
    /// Ask for work on another branch: goes to that bot's manager to decide.
    RequestWork,
    /// Split a task into subtasks for bots you manage.
    Split,
    /// Pause or resume a bot pulling its next task by itself.
    PauseAutopull,
    /// Set whom a bot reports to (Main in operator chat only).
    SetReportsTo,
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
    /// Note text (`add_note`) or result note (`complete`)
    pub note: Option<String>,
    /// Work areas such as `desktop/chat` or a folder (`create`, `update`, `claim`)
    pub areas: Option<Vec<String>>,
    /// Manager bot id (`set_reports_to`, `create_agent`, `update_agent`; `main` for top level)
    pub reports_to: Option<String>,
    /// `pause_autopull`: true pauses, false resumes
    pub paused: Option<bool>,
    /// Subtasks for `split`
    pub subtasks: Option<Vec<SubtaskArg>>,
}

#[derive(Deserialize, JsonSchema)]
pub struct SubtaskArg {
    pub title: String,
    #[serde(default)]
    pub description: Option<String>,
    /// Bot that will do it (yourself or a bot below you)
    #[serde(default)]
    pub assigned_agent: Option<String>,
    #[serde(default)]
    pub areas: Option<Vec<String>>,
}

/// In-process Kanban board (`bot_tasks`) and bot roster/definition tool.
pub struct TeamTasksTool {
    board: BoardWork,
    hierarchy: HierarchyStore,
    messages: Arc<AgentMessageStore>,
    agent_manager: Arc<AgentManager>,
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
            board: BoardWork::new(pool.clone(), message_store.clone(), agent_manager.clone()),
            hierarchy: HierarchyStore::new(pool),
            messages: message_store,
            agent_manager,
            skills: None,
            provider: None,
        }
    }

    pub fn with_capabilities(
        mut self,
        skills: Arc<SkillManager>,
        provider: Option<Arc<Provider>>,
    ) -> Self {
        self.skills = Some(skills);
        self.provider = provider;
        self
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
        let caps = BotCapabilityContext {
            skill_manager: self.skills.as_deref(),
            provider: self.provider.as_deref(),
        };
        let reports_to = args.reports_to;
        let saved = if create {
            let saved = create_agent_for_caller(ctx, &self.agent_manager, caps, input).await?;
            crate::bot_greeting::queue_or_warn(&self.messages, &saved).await;
            saved
        } else {
            update_agent_for_caller(ctx, &self.agent_manager, caps, input).await?
        };
        if let Some(manager) = reports_to.as_deref() {
            self.hierarchy
                .set_reports_to(&saved.name, Some(manager))
                .await?;
        }
        let org = self.hierarchy.org().await?;
        Ok(bot_summary_in(saved, &org))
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
        ToolMetadata::builtin("team_tasks", ToolCategory::Registered)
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
        let board = self.board.for_turn(ctx).await?;
        match args.action {
            TeamTaskAction::List => {
                let status = args
                    .status
                    .map(|s| BotTaskStatus::parse(s.as_str()))
                    .transpose()?;
                let items = board
                    .list(status, args.agent.as_deref(), args.q.as_deref())
                    .await?;
                Ok(json!({ "items": items }))
            }
            TeamTaskAction::Get => {
                let (task, notes) = board.get(args.id).await?;
                let mut value = json!(task);
                value["notes"] = json!(notes);
                Ok(value)
            }
            TeamTaskAction::Create => {
                let task = board
                    .create(NewTask {
                        title: args.title,
                        description: args.description,
                        status: args.status.map(|s| s.as_str().to_owned()),
                        priority: args.priority.map(|p| p.as_str().to_owned()),
                        assigned_agent: args.assigned_agent,
                        expected_proof: args.expected_proof,
                        labels: args.labels,
                        areas: args.areas,
                    })
                    .await?;
                Ok(json!(task))
            }
            TeamTaskAction::Update => {
                let task = board
                    .update(
                        args.id,
                        UpdateBotTaskInput {
                            title: args.title,
                            description: args.description,
                            status: args.status.map(|s| s.as_str().to_owned()),
                            priority: args.priority.map(|p| p.as_str().to_owned()),
                            assigned_agent: args.assigned_agent,
                            position: args.position,
                            expected_proof: args.expected_proof,
                            labels: args.labels,
                            areas: args.areas,
                        },
                    )
                    .await?;
                Ok(json!(task))
            }
            TeamTaskAction::Delete => {
                let id = board.delete(args.id).await?;
                Ok(json!({ "deleted": true, "id": id }))
            }
            TeamTaskAction::Dispatch => Ok(match board.dispatch(args.id, args.agent_id).await? {
                Dispatch::AlreadyDispatched { task } => json!({
                    "messageId": task.last_message_id,
                    "task": task,
                    "status": "already_dispatched",
                }),
                Dispatch::Held {
                    task,
                    message_id,
                    status,
                    blocked_reason,
                } => json!({
                    "task": task,
                    "messageId": message_id,
                    "status": status,
                    "blockedReason": blocked_reason,
                }),
                Dispatch::Sent {
                    task,
                    message_id,
                    status,
                    overlaps,
                } => json!({
                    "task": task,
                    "messageId": message_id,
                    "status": status,
                    "blockedReason": null,
                    "possibleOverlaps": overlaps,
                }),
            }),
            TeamTaskAction::ListAgents => {
                let items: Vec<Value> = self
                    .agent_manager
                    .list()
                    .into_iter()
                    .map(|a| bot_summary_in(a, board.org()))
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
                Ok(bot_summary_in(agent, board.org()))
            }
            TeamTaskAction::CreateAgent => self.persist_agent_action(ctx, args, true).await,
            TeamTaskAction::UpdateAgent => self.persist_agent_action(ctx, args, false).await,
            TeamTaskAction::MyBoard => Ok(json!(board.my_board().await?)),
            TeamTaskAction::AddNote => {
                let note = board
                    .add_note(args.id, args.note.or(args.description))
                    .await?;
                Ok(json!(note))
            }
            TeamTaskAction::Claim => {
                let (task, overlaps) = board.claim(args.id, args.areas).await?;
                Ok(json!({ "task": task, "possibleOverlaps": overlaps }))
            }
            TeamTaskAction::Complete => {
                let status = args.status.map(|s| s.as_str());
                let (task, next) = board.complete(args.id, status, args.note).await?;
                Ok(json!({ "task": task, "nextOnBoard": next }))
            }
            TeamTaskAction::TeamNow => Ok(json!({ "items": board.team_now().await? })),
            TeamTaskAction::RequestWork => Ok(json!(
                board
                    .request_work(args.title, args.agent_id, args.description.as_deref())
                    .await?
            )),
            TeamTaskAction::Split => {
                let subtasks = args
                    .subtasks
                    .unwrap_or_default()
                    .into_iter()
                    .map(|sub| NewSubtask {
                        title: sub.title,
                        description: sub.description,
                        assigned_agent: sub.assigned_agent,
                        areas: sub.areas,
                    })
                    .collect();
                let (parent, created) = board.split(args.id, subtasks).await?;
                Ok(json!({ "parent": parent, "subtasks": created }))
            }
            TeamTaskAction::PauseAutopull => {
                let (bot, paused) = board.pause_autopull(args.agent_id, args.paused).await?;
                Ok(json!({ "agent": bot, "autopullPaused": paused }))
            }
            TeamTaskAction::SetReportsTo => {
                let (bot, manager) = board
                    .set_reports_to(args.agent_id, args.reports_to.as_deref())
                    .await?;
                Ok(json!({ "agent": bot, "reportsTo": manager }))
            }
        }
    }
}

fn bot_summary_in(agent: AgentTemplate, org: &Org) -> Value {
    let reports_to = org.manager_of(&agent.name).map(str::to_owned);
    let direct_reports = org.reports_of(&agent.name);
    json!({
        "reportsTo": reports_to,
        "directReports": direct_reports,
        "id": agent.name,
        "displayName": agent.display_name,
        "description": agent.description,
        "rules": agent.rules,
        "icon": agent.icon,
        "color": agent.color,
        "avatar": agent.avatar,
        "claimTags": agent.claim_tags,
        "skills": agent.skills,
        "inboxEnabled": agent.inbox_enabled,
        "modelTier": agent.model_tier,
        "profileId": agent.profile_id,
        "model": agent.model,
        "effort": agent.effort,
    })
}

#[cfg(test)]
#[path = "team_tasks_tests.rs"]
mod tests;
