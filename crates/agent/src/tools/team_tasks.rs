use std::sync::Arc;

use async_trait::async_trait;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::SqlitePool;

use rushdino_common::{AppError, Result};

use super::require_non_empty;
use crate::{
    agent_manager::AgentManager,
    agent_message_store::AgentMessageStore,
    board_work::{BoardWork, Dispatch, NewSubtask, NewTask},
    bot_tasks::{BotTaskPriority, BotTaskStatus, UpdateBotTaskInput},
    team_ops::{normalize_agent_name, BotSummary},
    tool_contract::{snake_case_keys, ToolCategory, ToolContext, ToolMetadata, TypedTool},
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
    /// List Main and teammates, including descriptions, claim tags and assigned skill names.
    ListAgents,
    /// Look up a bot by id, including its assigned skill names.
    GetAgent,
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
    pub priority: Option<BotTaskPriority>,
    /// Assigned bot id (`create`, `update`)
    pub assigned_agent: Option<String>,
    /// Column position (`update`)
    pub position: Option<i64>,
    /// Expected proof of completion (`create`, `update`)
    pub expected_proof: Option<String>,
    /// Task labels such as `build:<session_id>`
    pub labels: Option<Vec<String>>,
    /// Bot id: target override for `dispatch`, the branch's bot for `request_work`, the bot for
    /// `pause_autopull`
    pub agent_id: Option<String>,
    /// Filter assignee on `list` (`unassigned` or bot id)
    pub agent: Option<String>,
    /// Search query on `list`
    pub q: Option<String>,
    /// Note text (`add_note`) or result note (`complete`)
    pub note: Option<String>,
    /// Work areas such as `desktop/chat` or a folder (`create`, `update`, `claim`)
    pub areas: Option<Vec<String>>,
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

/// In-process Kanban board (`bot_tasks`) and bot roster tool.
pub struct TeamTasksTool {
    board: BoardWork,
    agent_manager: Arc<AgentManager>,
}

impl TeamTasksTool {
    pub fn new(
        pool: Arc<SqlitePool>,
        message_store: Arc<AgentMessageStore>,
        agent_manager: Arc<AgentManager>,
    ) -> Self {
        Self {
            board: BoardWork::new(pool, message_store, agent_manager.clone()),
            agent_manager,
        }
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
        "Manage shared Kanban board tasks (`backlog`, `in_progress`, `review`, `blocked`, `done`) \
         and discover Main and teammates with `list_agents` or `get_agent` (id, description, \
         claim tags, assigned skills). Use `skill_load` to read an assigned skill's instructions."
    }

    async fn call(&self, ctx: &ToolContext, args: Self::Args) -> Result<Self::Output> {
        // Tasks and notes are the board's HTTP records, serialized in camelCase.
        self.run(ctx, args).await.map(snake_case_keys)
    }
}

impl TeamTasksTool {
    async fn run(&self, ctx: &ToolContext, args: TeamTasksArgs) -> Result<Value> {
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
                    "message_id": task.last_message_id,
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
                    "message_id": message_id,
                    "status": status,
                    "blocked_reason": blocked_reason,
                }),
                Dispatch::Sent {
                    task,
                    message_id,
                    status,
                    overlaps,
                } => json!({
                    "task": task,
                    "message_id": message_id,
                    "status": status,
                    "blocked_reason": null,
                    "possible_overlaps": overlaps,
                }),
            }),
            TeamTaskAction::ListAgents => {
                let items: Vec<Value> = std::iter::once(self.agent_manager.get_main())
                    .chain(self.agent_manager.list())
                    .map(|a| json!(BotSummary::of(a, board.org())))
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
                Ok(json!(BotSummary::of(agent, board.org())))
            }
            TeamTaskAction::MyBoard => Ok(json!(board.my_board().await?)),
            TeamTaskAction::AddNote => {
                let note = board
                    .add_note(args.id, args.note.or(args.description))
                    .await?;
                Ok(json!(note))
            }
            TeamTaskAction::Claim => {
                let (task, overlaps) = board.claim(args.id, args.areas).await?;
                Ok(json!({ "task": task, "possible_overlaps": overlaps }))
            }
            TeamTaskAction::Complete => {
                let status = args.status.map(|s| s.as_str());
                let (task, next) = board.complete(args.id, status, args.note).await?;
                Ok(json!({ "task": task, "next_on_board": next }))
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
                Ok(json!({ "agent": bot, "autopull_paused": paused }))
            }
        }
    }
}

#[cfg(test)]
#[path = "team_tasks_tests.rs"]
mod tests;
