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
    /// Start the task's bot on it. Its result comes back as a message that wakes you, so end your
    /// turn rather than wait for it or keep checking.
    Dispatch,
    /// List Main and teammates, including descriptions, claim tags and assigned skill names.
    ListAgents,
    /// Look up a bot by id, including its assigned skill names.
    GetAgent,
    /// Your own board, and for a manager the boards of every bot below it.
    MyBoard,
    /// Leave a task comment. Mention a teammate by @slug to request a response on this card.
    AddNote,
    /// Take a task and start it (one holder per task).
    Claim,
    /// Report a completed task with a summary, what you checked and evidence, or explain
    /// remaining work.
    Complete,
    /// Direct manager only. Confirm a verified completed result.
    Confirm,
    /// What every bot is doing now, and requests waiting between bots.
    TeamNow,
    /// Ask for work on another branch: goes to that bot's manager to decide.
    RequestWork,
    /// Split a task into subtasks for bots you manage.
    Split,
    /// Pause or resume a bot pulling its next task by itself.
    PauseAutopull,
    /// Pause your active card until one dependency completes, one review is decided,
    /// or a new note from agent_id arrives. Send any request separately.
    WaitFor,
    /// Stop waiting without automatically restarting work.
    CancelWait,
}

#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TeamTaskStatusArg {
    #[serde(alias = "backlog")]
    Todo,
    #[serde(alias = "blocked", alias = "review", alias = "in-progress")]
    InProgress,
    NeedsYou,
    #[serde(alias = "done")]
    Completed,
}

impl TeamTaskStatusArg {
    fn as_str(&self) -> &'static str {
        match self {
            Self::Todo => "todo",
            Self::InProgress => "in_progress",
            Self::NeedsYou => "needs_you",
            Self::Completed => "completed",
        }
    }
}

#[derive(Deserialize, JsonSchema)]
pub struct TeamTasksArgs {
    /// Operation to execute
    pub action: TeamTaskAction,
    /// Task id (for `get`, `update`, `delete`, `dispatch`, `complete`) or bot id (for `get_agent`)
    pub id: Option<String>,
    /// Receipt from get for this completion (confirm only).
    pub review_token: Option<String>,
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
    /// Note text (`add_note`) or result note (`complete`).
    pub note: Option<String>,
    /// What you tested in the result itself, what came out, and what you could not check
    /// (`complete` with status completed).
    pub checked: Option<String>,
    /// HTTP(S) or Space file links supporting the result (`complete`). Name other files and
    /// commits in the note.
    pub evidence: Option<Vec<String>>,
    /// Optional comment id being replied to (`add_note`).
    pub reply_to_note_id: Option<String>,
    /// Work areas such as `desktop/chat` or a folder (`create`, `update`, `claim`)
    pub areas: Option<Vec<String>>,
    /// `pause_autopull`: true pauses, false resumes
    pub paused: Option<bool>,
    /// For wait_for, choose exactly one of dependency_id, review_id or agent_id.
    pub dependency_id: Option<String>,
    /// A pending document review requested by you for this card.
    pub review_id: Option<String>,
    /// Optional RFC3339 deadline for a single escalation. Never implies approval.
    pub due_at: Option<String>,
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

#[derive(serde::Serialize)]
struct RosterEntry {
    #[serde(flatten)]
    profile: BotSummary,
    auto_paused: bool,
}

/// In-process Kanban board (`bot_tasks`) and bot roster tool.
pub struct TeamTasksTool {
    pool: Arc<SqlitePool>,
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
            pool: pool.clone(),
            board: BoardWork::new(pool, message_store, agent_manager.clone()),
            agent_manager,
        }
    }
}

#[async_trait]
impl TypedTool for TeamTasksTool {
    type Args = TeamTasksArgs;
    type Output = Value;

    const SPEC: &'static crate::tool_catalog::ToolSpec = &crate::tool_catalog::TEAM_TASKS;

    fn metadata(&self) -> ToolMetadata {
        ToolMetadata::builtin(Self::SPEC.name, ToolCategory::Registered)
    }

    fn concurrency_safe_for_args(&self, args: &Value) -> bool {
        matches!(
            args.get("action").and_then(Value::as_str),
            Some("list" | "get" | "list_agents" | "get_agent")
        )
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
                if let Some(token) = board.review_token(&task).await? {
                    value["review_token"] = json!(token);
                }
                if let Some(report) = crate::task_evidence::handed_in(&self.pool, &task.id).await? {
                    value["summary"] = json!(report.summary);
                    value["checked"] = json!(report.checked);
                    value["evidence"] = serde_json::from_str(&report.urls_json)
                        .map_err(|e| AppError::Agent(e.to_string()))?;
                }
                value["notes"] = json!(notes);
                crate::task_waits::decorate(&self.pool, std::slice::from_mut(&mut value)).await?;
                crate::tools::context_map::record_passive_read(
                    &self.pool,
                    ctx,
                    &rushdino_context::task_node_id(&task.id),
                )
                .await;
                Ok(value)
            }
            TeamTaskAction::WaitFor | TeamTaskAction::CancelWait => {
                use crate::task_waits::{self, Signal};
                let actor = if ctx.is_main() {
                    self.agent_manager.get_main().id
                } else {
                    self.agent_manager.resolve(ctx.actor_or_main())?
                };
                let id = require_non_empty(args.id, "id")?;
                if matches!(args.action, TeamTaskAction::CancelWait) {
                    task_waits::cancel(&self.pool, &actor, &id).await?;
                    let (task, _) = board.get(Some(id)).await?;
                    return Ok(json!({"state":"cancelled","status":task.status}));
                }
                let reason = require_non_empty(args.note, "note")?;
                let signal = match (args.dependency_id, args.review_id, args.agent_id) {
                    (Some(key), None, None) => {
                        let (dependency, _) = board.get(Some(key)).await?;
                        if actor != board.org().main_id()
                            && actor != dependency.created_by
                            && !dependency
                                .assigned_agent
                                .as_deref()
                                .is_some_and(|a| a == actor || board.org().manages(&actor, a))
                        {
                            return Err(AppError::Validation(
                                "a temporary grant cannot create a persistent dependency".into(),
                            ));
                        }
                        Signal::Task(dependency.id)
                    }
                    (None, Some(key), None) => Signal::Review(key),
                    (None, None, Some(peer)) => Signal::Note(if peer == "operator" {
                        peer
                    } else {
                        self.agent_manager.resolve(&peer)?
                    }),
                    _ => {
                        return Err(AppError::Validation(
                            "choose one dependency_id, review_id or agent_id".into(),
                        ))
                    }
                };
                task_waits::arm(&self.pool, &actor, &id, signal, &reason, args.due_at).await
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
            action @ (TeamTaskAction::ListAgents | TeamTaskAction::GetAgent) => {
                let paused = board.auto_paused_agents().await?;
                let entry = |agent: AgentTemplate| RosterEntry {
                    auto_paused: paused.contains(&agent.id),
                    profile: BotSummary::of(agent, board.org()),
                };
                if matches!(action, TeamTaskAction::ListAgents) {
                    let items: Vec<_> = std::iter::once(self.agent_manager.get_main())
                        .chain(self.agent_manager.list())
                        .map(entry)
                        .collect();
                    return Ok(json!({ "items": items }));
                }
                let raw_id = require_non_empty(args.id.or(args.agent_id), "id")?;
                let id = normalize_agent_name(&raw_id);
                let agent = self
                    .agent_manager
                    .get(&id)
                    .ok_or_else(|| AppError::NotFound(format!("unknown agent: {id}")))?;
                Ok(json!(entry(agent)))
            }
            TeamTaskAction::MyBoard => Ok(json!(board.my_board().await?)),
            TeamTaskAction::AddNote => {
                let note = board
                    .add_note(
                        args.id,
                        args.note.or(args.description),
                        args.reply_to_note_id,
                    )
                    .await?;
                Ok(json!(note))
            }
            TeamTaskAction::Claim => {
                let (task, overlaps) = board.claim(args.id, args.areas).await?;
                Ok(json!({ "task": task, "possible_overlaps": overlaps }))
            }
            TeamTaskAction::Confirm => {
                board.confirm(args.id, args.review_token).await?;
                Ok(json!({"confirmed": true}))
            }
            TeamTaskAction::Complete => {
                let status = args.status.map(|s| s.as_str());
                let (task, next) = board
                    .complete(
                        args.id,
                        status,
                        args.note,
                        args.checked,
                        args.evidence.unwrap_or_default(),
                    )
                    .await?;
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
