use std::sync::Arc;

use async_trait::async_trait;
use rushdino_providers::Provider;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::SqlitePool;

use rushdino_common::{error::RefusalKind, AppError, Result};

use super::require_non_empty;
use crate::{
    agent_manager::{AgentManager, AgentTemplate, BotAvatarSpec, MAIN_BOT_ID},
    agent_message_store::{AgentMessageState, AgentMessageStore},
    bot_tasks::{BotTask, BotTaskStatus, BotTaskStore, CreateBotTaskInput, UpdateBotTaskInput},
    skill_manager::SkillManager,
    team_board,
    team_hierarchy::{HierarchyStore, Org},
    team_inbox::{SendAgentMessageInput, TeamInbox},
    team_ops::{
        create_agent_for_caller, ensure_main_operator_turn_to, normalize_agent_name,
        update_agent_for_caller, BotCapabilityContext, PersistTeammateInput,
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
    tasks: BotTaskStore,
    hierarchy: HierarchyStore,
    pool: Arc<SqlitePool>,
    messages: Arc<AgentMessageStore>,
    agent_manager: Arc<AgentManager>,
    inbox: TeamInbox,
    /// One dispatch at a time, so a retry sees the first one's brief instead of sending another.
    dispatch_lock: tokio::sync::Mutex<()>,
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
            tasks: BotTaskStore::new(pool.clone()),
            hierarchy: HierarchyStore::new(pool.clone()),
            pool,
            messages: message_store.clone(),
            dispatch_lock: tokio::sync::Mutex::new(()),
            inbox: TeamInbox::new(message_store, agent_manager.clone()),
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

    fn prompt_guide(&self) -> Option<&str> {
        Some("Each bot has its own task board; a bot manages the boards of the bots that report to it (Main manages all). Use `team_tasks`: `my_board` for your board and your reports' boards, `claim` to start a task, `complete` to mark your task done (or review/blocked with a reason) when you finish, after which your next backlog task is handed to you; `add_note` to leave a note on a report's task without interrupting it; `split` to break a task into subtasks for your reports; `team_now` to see what every bot is doing; `request_work` to ask for work on another branch (it goes to that bot's manager); also `list`, `get`, `create`, `update`, `delete`, `dispatch`, `pause_autopull`, `list_agents`, `get_agent` (Main in operator chat may also use `create_agent`, `update_agent` and `set_reports_to`). Before starting work that may touch another bot's area, check `team_now` and agree with that bot via `message_agent` so you do not overlap.")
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
        let actor = normalize_agent_name(ctx.actor_or_main());
        let org = self.hierarchy.org().await?;
        let access = Access {
            actor: &actor,
            org: &org,
        };
        match args.action {
            TeamTaskAction::List => {
                let status = args
                    .status
                    .map(|s| BotTaskStatus::parse(s.as_str()))
                    .transpose()?;
                let items: Vec<BotTask> = self
                    .tasks
                    .list(status, args.agent.as_deref(), args.q.as_deref())
                    .await?
                    .into_iter()
                    .filter(|t| access.can_see(t))
                    .collect();
                Ok(json!({ "items": items }))
            }
            TeamTaskAction::Get => {
                let task = self.visible_task(&access, args.id).await?;
                let notes = self.tasks.notes(&task.id).await?;
                let mut value = json!(task);
                value["notes"] = json!(notes);
                Ok(value)
            }
            TeamTaskAction::Create => {
                let title = require_non_empty(args.title, "title")?;
                self.validate_assigned_agent(args.assigned_agent.as_deref())?;
                let assigned = access.default_assignee(args.assigned_agent.as_deref());
                access.check_assign(assigned.as_deref())?;
                let task = self
                    .tasks
                    .create(CreateBotTaskInput {
                        title,
                        description: args.description.unwrap_or_default(),
                        status: args.status.map(|s| s.as_str().to_owned()),
                        priority: args.priority.map(|p| p.as_str().to_owned()),
                        assigned_agent: assigned.clone(),
                        expected_proof: args.expected_proof,
                        labels: args.labels.unwrap_or_default(),
                        areas: args.areas.unwrap_or_default(),
                        parent_id: None,
                        created_by: Some(actor.clone()),
                        origin_channel_id: crate::channel_turn::channel_of_context(ctx),
                    })
                    .await?;
                self.touched_by_other(&actor, assigned.as_deref()).await;
                Ok(json!(task))
            }
            TeamTaskAction::Update => {
                let id = require_non_empty(args.id, "id")?;
                let existing = self.get_task(&id).await?;
                access.check_edit(&existing)?;
                self.validate_assigned_agent(args.assigned_agent.as_deref())?;
                if let Some(next) = args.assigned_agent.as_deref() {
                    let next = normalize_agent_name(next);
                    if existing.assigned_agent.as_deref() != Some(next.as_str()) {
                        access.check_assign(
                            Some(&next).filter(|s| !s.is_empty()).map(|s| s.as_str()),
                        )?;
                    }
                }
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
                            areas: args.areas,
                        },
                    )
                    .await?;
                self.touched_by_other(&actor, task.assigned_agent.as_deref())
                    .await;
                Ok(json!(task))
            }
            TeamTaskAction::Delete => {
                let id = require_non_empty(args.id, "id")?;
                let existing = self.get_task(&id).await?;
                access.check_delete(&existing)?;
                if !self.tasks.delete(&id).await? {
                    return Err(AppError::NotFound(format!("unknown task: {id}")));
                }
                Ok(json!({ "deleted": true, "id": id }))
            }
            TeamTaskAction::Dispatch => {
                let id = require_non_empty(args.id, "id")?;
                let _admission = self.dispatch_lock.lock().await;
                let task = self.get_task(&id).await?;
                access.check_edit(&task)?;
                let target_agent = args
                    .agent_id
                    .map(|raw| normalize_agent_name(&raw))
                    .filter(|s| !s.is_empty())
                    .or_else(|| task.assigned_agent.clone())
                    .ok_or_else(|| {
                        AppError::Validation("choose an assigned bot before dispatching".into())
                    })?;
                self.validate_assigned_agent(Some(&target_agent))?;
                if task.assigned_agent.as_deref() != Some(target_agent.as_str()) {
                    access.check_assign(Some(&target_agent))?;
                }

                // The bot is still on this task's brief: hand back that brief, not a second one.
                let open_brief = match &task.last_message_id {
                    Some(message_id)
                        if task.status == BotTaskStatus::InProgress
                            && task.assigned_agent.as_deref() == Some(target_agent.as_str()) =>
                    {
                        self.messages.get(message_id).await?.is_some_and(|msg| {
                            matches!(
                                msg.state,
                                AgentMessageState::Pending | AgentMessageState::Processing
                            )
                        })
                    }
                    _ => false,
                };
                if open_brief {
                    return Ok(json!({
                        "task": task,
                        "messageId": task.last_message_id,
                        "status": "already_dispatched",
                    }));
                }
                let delivered = self
                    .inbox
                    .send_message(
                        ctx,
                        SendAgentMessageInput {
                            to: target_agent.clone(),
                            content: team_board::task_brief(&task),
                            kind: Some("request".to_owned()),
                            expected_proof: task.expected_proof.clone(),
                            ..SendAgentMessageInput::default()
                        },
                    )
                    .await?;
                if delivered.blocked_reason.is_some() {
                    return Ok(json!({
                        "task": task,
                        "messageId": delivered.message.id,
                        "status": delivered.status,
                        "blockedReason": delivered.blocked_reason,
                    }));
                }
                let updated = self
                    .tasks
                    .mark_dispatched(&id, &target_agent, &delivered.message.id)
                    .await?;
                self.touched_by_other(&actor, Some(&target_agent)).await;
                let overlaps = self.overlaps(&updated).await;
                Ok(json!({
                    "task": updated,
                    "messageId": delivered.message.id,
                    "status": delivered.status,
                    "blockedReason": delivered.blocked_reason,
                    "possibleOverlaps": overlaps,
                }))
            }
            TeamTaskAction::ListAgents => {
                let items: Vec<Value> = self
                    .agent_manager
                    .list()
                    .into_iter()
                    .map(|a| bot_summary_in(a, &org))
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
                Ok(bot_summary_in(agent, &org))
            }
            TeamTaskAction::CreateAgent => self.persist_agent_action(ctx, args, true).await,
            TeamTaskAction::UpdateAgent => self.persist_agent_action(ctx, args, false).await,
            TeamTaskAction::MyBoard => {
                let mut bots: Vec<String> = org.branch(&actor).into_iter().collect();
                bots.sort();
                bots.retain(|b| b == &actor || org.manages(&actor, b));
                let since = (chrono::Utc::now() - chrono::Duration::hours(24))
                    .to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
                let items = self.tasks.board_for(&bots, Some(&since)).await?;
                let mut boards = serde_json::Map::new();
                for bot in &bots {
                    let mine: Vec<&BotTask> = items
                        .iter()
                        .filter(|t| t.assigned_agent.as_deref() == Some(bot.as_str()))
                        .collect();
                    if bot == &actor || !mine.is_empty() {
                        boards.insert(bot.clone(), json!(mine));
                    }
                }
                Ok(json!({
                    "me": actor,
                    "reportsTo": org.manager_of(&actor),
                    "directReports": org.reports_of(&actor),
                    "autopullPaused": self.hierarchy.autopull_paused(&actor).await?,
                    "boards": boards,
                }))
            }
            TeamTaskAction::AddNote => {
                let task = self.visible_task(&access, args.id).await?;
                access.check_edit(&task)?;
                let body = require_non_empty(args.note.or(args.description), "note")?;
                let note = self.tasks.add_note(&task.id, &actor, &body).await?;
                self.touched_by_other(&actor, task.assigned_agent.as_deref())
                    .await;
                Ok(json!(note))
            }
            TeamTaskAction::Claim => {
                let id = require_non_empty(args.id, "id")?;
                let task = self.get_task(&id).await?;
                match task.assigned_agent.as_deref() {
                    Some(holder) if holder != actor => {
                        return Err(AppError::Refused {
                            kind: RefusalKind::Conflict,
                            code: "task_held",
                            message: format!(
                                "task {id} is on {holder}'s board; message {holder} or ask {} to reassign it",
                                org.manager_of(holder).unwrap_or(MAIN_BOT_ID)
                            ),
                        });
                    }
                    Some(_) => {}
                    None if access.can_see(&task) => {}
                    None => {
                        return Err(AppError::NotFound(format!("unknown task: {id}")));
                    }
                }
                if task.status == BotTaskStatus::Done {
                    return Err(AppError::Validation(format!("task {id} is already done")));
                }
                let claimed = self
                    .tasks
                    .update(
                        &id,
                        UpdateBotTaskInput {
                            status: Some("in_progress".to_owned()),
                            assigned_agent: Some(actor.clone()),
                            areas: args.areas,
                            ..UpdateBotTaskInput::default()
                        },
                    )
                    .await?;
                let overlaps = self.overlaps(&claimed).await;
                Ok(json!({ "task": claimed, "possibleOverlaps": overlaps }))
            }
            TeamTaskAction::Complete => {
                let id = require_non_empty(args.id, "id")?;
                let task = self.get_task(&id).await?;
                if task.assigned_agent.as_deref() != Some(actor.as_str()) {
                    access.check_edit(&task)?;
                }
                let status = match args.status {
                    None | Some(TeamTaskStatusArg::Done) => "done",
                    Some(TeamTaskStatusArg::Review) => "review",
                    Some(TeamTaskStatusArg::Blocked) => "blocked",
                    Some(_) => {
                        return Err(AppError::Validation(
                            "complete takes status done, review, or blocked".to_owned(),
                        ))
                    }
                };
                if status != "done" && args.note.as_deref().is_none_or(|n| n.trim().is_empty()) {
                    return Err(AppError::Validation(format!(
                        "say why the task is {status} in `note`"
                    )));
                }
                let updated = self
                    .tasks
                    .update(
                        &id,
                        UpdateBotTaskInput {
                            status: Some(status.to_owned()),
                            ..UpdateBotTaskInput::default()
                        },
                    )
                    .await?;
                if let Some(note) = args.note.as_deref().filter(|n| !n.trim().is_empty()) {
                    self.tasks.add_note(&id, &actor, note).await?;
                }
                let next = match updated.assigned_agent.as_deref() {
                    Some(bot) if status == "done" => self.tasks.next_backlog_for(bot).await?,
                    _ => None,
                };
                Ok(json!({ "task": updated, "nextOnBoard": next }))
            }
            TeamTaskAction::TeamNow => {
                let lines = team_board::team_now_lines(&self.tasks, &self.messages, None).await?;
                Ok(json!({ "items": lines }))
            }
            TeamTaskAction::RequestWork => {
                let title = require_non_empty(args.title, "title")?;
                let target = normalize_agent_name(&require_non_empty(args.agent_id, "agent_id")?);
                self.validate_assigned_agent(Some(&target))?;
                if target == actor || org.manages(&actor, &target) {
                    return Err(AppError::Validation(format!(
                        "{target} is on your own branch: use `create` and `dispatch` instead"
                    )));
                }
                let manager = org.manager_of(&target).unwrap_or(MAIN_BOT_ID).to_owned();
                let mut content = format!(
                    "[Work request from {actor} for {target}] {title}\n\n\
                     {target} reports to you, so you decide: add it to a board in your branch with \
                     `team_tasks` `create` (and `dispatch`), or reply to {actor} why not."
                );
                if let Some(details) = args.description.as_deref().filter(|d| !d.trim().is_empty())
                {
                    content.push_str("\n\nDetails:\n");
                    content.push_str(details.trim());
                }
                let delivered = self
                    .inbox
                    .send_message(
                        ctx,
                        SendAgentMessageInput {
                            to: manager.clone(),
                            content,
                            kind: Some("request".to_owned()),
                            ..SendAgentMessageInput::default()
                        },
                    )
                    .await?;
                Ok(json!({
                    "sentTo": manager,
                    "messageId": delivered.message.id,
                    "status": delivered.status,
                    "blockedReason": delivered.blocked_reason,
                }))
            }
            TeamTaskAction::Split => {
                let id = require_non_empty(args.id, "id")?;
                let parent = self.get_task(&id).await?;
                access.check_edit(&parent)?;
                let subtasks = args.subtasks.unwrap_or_default();
                if subtasks.is_empty() || subtasks.len() > 12 {
                    return Err(AppError::Validation(
                        "split takes 1 to 12 subtasks".to_owned(),
                    ));
                }
                for sub in &subtasks {
                    self.validate_assigned_agent(sub.assigned_agent.as_deref())?;
                    let who = access.default_assignee(sub.assigned_agent.as_deref());
                    access.check_assign(who.as_deref())?;
                }
                let mut created = Vec::new();
                for sub in subtasks {
                    let who = access.default_assignee(sub.assigned_agent.as_deref());
                    let task = self
                        .tasks
                        .create(CreateBotTaskInput {
                            title: sub.title,
                            description: sub.description.unwrap_or_default(),
                            priority: Some(parent.priority.as_str().to_owned()),
                            assigned_agent: who.clone(),
                            expected_proof: None,
                            labels: parent.labels.clone(),
                            areas: sub.areas.unwrap_or_else(|| parent.areas.clone()),
                            parent_id: Some(parent.id.clone()),
                            created_by: Some(actor.clone()),
                            origin_channel_id: crate::channel_turn::channel_of_context(ctx),
                            ..CreateBotTaskInput::default()
                        })
                        .await?;
                    self.touched_by_other(&actor, who.as_deref()).await;
                    created.push(task);
                }
                let list = created
                    .iter()
                    .map(|t| {
                        format!(
                            "\"{}\" → {}",
                            t.title,
                            t.assigned_agent.as_deref().unwrap_or("unassigned")
                        )
                    })
                    .collect::<Vec<_>>()
                    .join("; ");
                self.tasks
                    .add_note(&parent.id, &actor, &format!("Split into: {list}"))
                    .await?;
                Ok(json!({ "parent": parent, "subtasks": created }))
            }
            TeamTaskAction::PauseAutopull => {
                let bot = args
                    .agent_id
                    .map(|raw| normalize_agent_name(&raw))
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| actor.clone());
                if bot != actor && !org.manages(&actor, &bot) {
                    return Err(forbidden(&format!(
                        "only {bot} or a bot above it may pause its auto-pull"
                    )));
                }
                let paused = args.paused.unwrap_or(true);
                self.hierarchy.set_autopull_paused(&bot, paused).await?;
                Ok(json!({ "agent": bot, "autopullPaused": paused }))
            }
            TeamTaskAction::SetReportsTo => {
                ensure_main_operator_turn_to(ctx, "change whom a bot reports to")?;
                let bot = normalize_agent_name(&require_non_empty(args.agent_id, "agent_id")?);
                self.validate_assigned_agent(Some(&bot))?;
                self.hierarchy
                    .set_reports_to(&bot, args.reports_to.as_deref())
                    .await?;
                let org = self.hierarchy.org().await?;
                Ok(json!({ "agent": bot, "reportsTo": org.manager_of(&bot) }))
            }
        }
    }
}

impl TeamTasksTool {
    async fn get_task(&self, id: &str) -> Result<BotTask> {
        self.tasks
            .get(id)
            .await?
            .ok_or_else(|| AppError::NotFound(format!("unknown task: {id}")))
    }

    /// A task the actor may see; others' tasks read as unknown.
    async fn visible_task(&self, access: &Access<'_>, id: Option<String>) -> Result<BotTask> {
        let id = require_non_empty(id, "id")?;
        let task = self.get_task(&id).await?;
        if !access.can_see(&task) {
            return Err(AppError::NotFound(format!("unknown task: {id}")));
        }
        Ok(task)
    }

    /// Someone other than the bot changed its board, so its auto-pull run starts over.
    async fn touched_by_other(&self, actor: &str, bot: Option<&str>) {
        if let Some(bot) = bot.filter(|b| *b != actor) {
            if let Err(error) = self.hierarchy.reset_autopull_streak(bot).await {
                tracing::warn!(%bot, %error, "could not reset auto-pull streak");
            }
        }
    }

    async fn overlaps(&self, task: &BotTask) -> Vec<Value> {
        match team_board::flag_overlaps(self.pool.clone(), &self.messages, task).await {
            Ok(list) => list
                .into_iter()
                .map(|t| {
                    json!({
                        "id": t.id,
                        "title": t.title,
                        "agent": t.assigned_agent,
                        "status": t.status,
                        "areas": t.areas,
                    })
                })
                .collect(),
            Err(error) => {
                tracing::warn!(task = %task.id, %error, "overlap check failed");
                Vec::new()
            }
        }
    }
}

/// Board rights of the calling bot: it sees and edits its own board and the boards of bots
/// below it; Main sees and edits all. Messaging any bot stays open to everyone.
struct Access<'a> {
    actor: &'a str,
    org: &'a Org,
}

impl Access<'_> {
    fn is_root(&self) -> bool {
        self.actor == MAIN_BOT_ID || self.actor == crate::team_hierarchy::OPERATOR
    }

    fn owns_branch_of(&self, bot: &str) -> bool {
        bot == self.actor || self.org.manages(self.actor, bot)
    }

    fn can_see(&self, task: &BotTask) -> bool {
        if self.is_root() || task.created_by == self.actor {
            return true;
        }
        task.assigned_agent
            .as_deref()
            .is_some_and(|bot| self.owns_branch_of(bot))
    }

    fn check_edit(&self, task: &BotTask) -> Result<()> {
        if self.can_see(task) {
            return Ok(());
        }
        let holder = task.assigned_agent.as_deref().unwrap_or("another bot");
        Err(forbidden(&format!(
            "task {} is on {holder}'s board, outside your branch; message {holder} or use `request_work`",
            task.id
        )))
    }

    fn check_delete(&self, task: &BotTask) -> Result<()> {
        let manages_holder = task
            .assigned_agent
            .as_deref()
            .is_some_and(|bot| self.org.manages(self.actor, bot));
        if self.is_root() || task.created_by == self.actor || manages_holder {
            return Ok(());
        }
        Err(forbidden(&format!(
            "only whoever created task {} or a bot above its holder may delete it",
            task.id
        )))
    }

    /// Unassigned new work lands on the caller's own board unless Main creates it.
    fn default_assignee(&self, raw: Option<&str>) -> Option<String> {
        raw.map(normalize_agent_name)
            .filter(|s| !s.is_empty())
            .or_else(|| (!self.is_root()).then(|| self.actor.to_owned()))
    }

    fn check_assign(&self, bot: Option<&str>) -> Result<()> {
        match bot {
            None => Ok(()),
            Some(_) if self.is_root() => Ok(()),
            Some(bot) if self.owns_branch_of(bot) => Ok(()),
            Some(bot) => Err(forbidden(&format!(
                "{bot} is not below you; use `request_work` so {}'s manager decides",
                bot
            ))),
        }
    }
}

fn forbidden(message: &str) -> AppError {
    AppError::Refused {
        kind: RefusalKind::Forbidden,
        code: "outside_your_branch",
        message: message.to_owned(),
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
