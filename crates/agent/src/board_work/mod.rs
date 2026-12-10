//! Board work a bot does in its own turn (`team_tasks`): listing and changing tasks within its
//! board rights, handing a task's brief to a bot, claiming, completing and splitting tasks,
//! asking another branch for work, pausing auto-pull, and setting whom a bot reports to.

mod access;

use std::sync::Arc;

use serde::Serialize;
use serde_json::{Map, Value};
use sqlx::SqlitePool;

use rushdino_common::{error::RefusalKind, AppError, Result};

use crate::{
    agent_manager::{AgentManager, MAIN_BOT_ID},
    agent_message_store::{AgentMessageState, AgentMessageStore},
    bot_tasks::{
        BotTask, BotTaskNote, BotTaskStatus, BotTaskStore, CreateBotTaskInput, UpdateBotTaskInput,
    },
    team_board,
    team_hierarchy::{HierarchyStore, Org},
    team_inbox::{SendAgentMessageInput, TeamInbox},
    team_ops::{ensure_main_operator_turn_to, normalize_agent_name},
    tool_contract::ToolContext,
};

use access::Access;

/// The most subtasks one split makes.
const MAX_SUBTASKS: usize = 12;

pub(crate) struct BoardWork {
    tasks: BotTaskStore,
    hierarchy: HierarchyStore,
    pool: Arc<SqlitePool>,
    messages: Arc<AgentMessageStore>,
    agent_manager: Arc<AgentManager>,
    inbox: TeamInbox,
    /// One dispatch at a time, so a retry sees the first one's brief instead of sending another.
    dispatch_lock: tokio::sync::Mutex<()>,
}

/// A task a bot adds to a board.
pub(crate) struct NewTask {
    pub title: Option<String>,
    pub description: Option<String>,
    pub status: Option<String>,
    pub priority: Option<String>,
    pub assigned_agent: Option<String>,
    pub expected_proof: Option<String>,
    pub labels: Option<Vec<String>>,
    pub areas: Option<Vec<String>>,
}

/// One piece of a task being split.
pub(crate) struct NewSubtask {
    pub title: String,
    pub description: Option<String>,
    pub assigned_agent: Option<String>,
    pub areas: Option<Vec<String>>,
}

/// A task on another bot's board that touches the same areas.
#[derive(Serialize)]
pub(crate) struct TaskOverlap {
    pub id: String,
    pub title: String,
    pub agent: Option<String>,
    pub status: BotTaskStatus,
    pub areas: Vec<String>,
}

pub(crate) enum Dispatch {
    /// The bot is still on this task's brief; nothing new was sent.
    AlreadyDispatched { task: BotTask },
    /// The brief was held back; the task is unchanged.
    Held {
        task: BotTask,
        message_id: String,
        status: &'static str,
        blocked_reason: Option<String>,
    },
    Sent {
        task: BotTask,
        message_id: String,
        status: &'static str,
        overlaps: Vec<TaskOverlap>,
    },
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct MyBoard {
    pub me: String,
    pub reports_to: Option<String>,
    pub direct_reports: Vec<String>,
    pub autopull_paused: bool,
    pub boards: Map<String, Value>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WorkRequest {
    pub sent_to: String,
    pub message_id: String,
    pub status: &'static str,
    pub blocked_reason: Option<String>,
}

impl BoardWork {
    pub(crate) fn new(
        pool: Arc<SqlitePool>,
        message_store: Arc<AgentMessageStore>,
        agent_manager: Arc<AgentManager>,
    ) -> Self {
        Self {
            tasks: BotTaskStore::new(pool.clone()),
            hierarchy: HierarchyStore::new(pool.clone()),
            pool,
            messages: message_store.clone(),
            inbox: TeamInbox::new(message_store, agent_manager.clone()),
            agent_manager,
            dispatch_lock: tokio::sync::Mutex::new(()),
        }
    }

    /// Board work done as the bot of `ctx`.
    pub(crate) async fn for_turn<'a>(&'a self, ctx: &'a ToolContext) -> Result<BoardTurn<'a>> {
        Ok(BoardTurn {
            work: self,
            ctx,
            actor: normalize_agent_name(ctx.actor_or_main()),
            org: self.hierarchy.org().await?,
        })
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

    async fn get_task(&self, id: &str) -> Result<BotTask> {
        self.tasks
            .get(id)
            .await?
            .ok_or_else(|| AppError::NotFound(format!("unknown task: {id}")))
    }

    /// Someone other than the bot changed its board, so its auto-pull run starts over.
    async fn touched_by_other(&self, actor: &str, bot: Option<&str>) {
        if let Some(bot) = bot.filter(|b| *b != actor) {
            if let Err(error) = self.hierarchy.reset_autopull_streak(bot).await {
                tracing::warn!(%bot, %error, "could not reset auto-pull streak");
            }
        }
    }

    async fn overlaps(&self, task: &BotTask) -> Vec<TaskOverlap> {
        match team_board::flag_overlaps(self.pool.clone(), &self.messages, task).await {
            Ok(list) => list
                .into_iter()
                .map(|t| TaskOverlap {
                    id: t.id,
                    title: t.title,
                    agent: t.assigned_agent,
                    status: t.status,
                    areas: t.areas,
                })
                .collect(),
            Err(error) => {
                tracing::warn!(task = %task.id, %error, "overlap check failed");
                Vec::new()
            }
        }
    }
}

/// One turn's board work: the bot acting and the team's reporting lines.
pub(crate) struct BoardTurn<'a> {
    work: &'a BoardWork,
    ctx: &'a ToolContext,
    actor: String,
    org: Org,
}

impl BoardTurn<'_> {
    fn access(&self) -> Access<'_> {
        Access {
            actor: &self.actor,
            org: &self.org,
        }
    }

    /// The team's reporting lines, as this turn read them.
    pub(crate) fn org(&self) -> &Org {
        &self.org
    }

    /// A task the actor may see; others' tasks read as unknown.
    async fn visible_task(&self, id: Option<String>) -> Result<BotTask> {
        let id = required(id, "id")?;
        let task = self.work.get_task(&id).await?;
        if !self.access().can_see(&task) {
            return Err(AppError::NotFound(format!("unknown task: {id}")));
        }
        Ok(task)
    }

    pub(crate) async fn list(
        &self,
        status: Option<BotTaskStatus>,
        agent: Option<&str>,
        q: Option<&str>,
    ) -> Result<Vec<BotTask>> {
        let access = self.access();
        Ok(self
            .work
            .tasks
            .list(status, agent, q)
            .await?
            .into_iter()
            .filter(|t| access.can_see(t))
            .collect())
    }

    pub(crate) async fn get(&self, id: Option<String>) -> Result<(BotTask, Vec<BotTaskNote>)> {
        let task = self.visible_task(id).await?;
        let notes = self.work.tasks.notes(&task.id).await?;
        Ok((task, notes))
    }

    pub(crate) async fn create(&self, new: NewTask) -> Result<BotTask> {
        let title = required(new.title, "title")?;
        self.work
            .validate_assigned_agent(new.assigned_agent.as_deref())?;
        let access = self.access();
        let assigned = access.default_assignee(new.assigned_agent.as_deref());
        access.check_assign(assigned.as_deref())?;
        let task = self
            .work
            .tasks
            .create(CreateBotTaskInput {
                title,
                description: new.description.unwrap_or_default(),
                status: new.status,
                priority: new.priority,
                assigned_agent: assigned.clone(),
                expected_proof: new.expected_proof,
                labels: new.labels.unwrap_or_default(),
                areas: new.areas.unwrap_or_default(),
                parent_id: None,
                created_by: Some(self.actor.clone()),
                origin_channel_id: crate::channel_turn::channel_of_context(self.ctx),
            })
            .await?;
        self.work
            .touched_by_other(&self.actor, assigned.as_deref())
            .await;
        Ok(task)
    }

    pub(crate) async fn update(
        &self,
        id: Option<String>,
        change: UpdateBotTaskInput,
    ) -> Result<BotTask> {
        let id = required(id, "id")?;
        let existing = self.work.get_task(&id).await?;
        let access = self.access();
        access.check_edit(&existing)?;
        self.work
            .validate_assigned_agent(change.assigned_agent.as_deref())?;
        if let Some(next) = change.assigned_agent.as_deref() {
            let next = normalize_agent_name(next);
            if existing.assigned_agent.as_deref() != Some(next.as_str()) {
                access.check_assign(Some(&next).filter(|s| !s.is_empty()).map(|s| s.as_str()))?;
            }
        }
        let task = self.work.tasks.update(&id, change).await?;
        self.work
            .touched_by_other(&self.actor, task.assigned_agent.as_deref())
            .await;
        Ok(task)
    }

    /// Deletes the task and returns its id.
    pub(crate) async fn delete(&self, id: Option<String>) -> Result<String> {
        let id = required(id, "id")?;
        let existing = self.work.get_task(&id).await?;
        self.access().check_delete(&existing)?;
        if !self.work.tasks.delete(&id).await? {
            return Err(AppError::NotFound(format!("unknown task: {id}")));
        }
        Ok(id)
    }

    /// Hands the task's brief to `agent_id`, or to the bot it is assigned to.
    pub(crate) async fn dispatch(
        &self,
        id: Option<String>,
        agent_id: Option<String>,
    ) -> Result<Dispatch> {
        let id = required(id, "id")?;
        let _admission = self.work.dispatch_lock.lock().await;
        let task = self.work.get_task(&id).await?;
        let access = self.access();
        access.check_edit(&task)?;
        let target_agent = agent_id
            .map(|raw| normalize_agent_name(&raw))
            .filter(|s| !s.is_empty())
            .or_else(|| task.assigned_agent.clone())
            .ok_or_else(|| {
                AppError::Validation("choose an assigned bot before dispatching".into())
            })?;
        self.work.validate_assigned_agent(Some(&target_agent))?;
        if task.assigned_agent.as_deref() != Some(target_agent.as_str()) {
            access.check_assign(Some(&target_agent))?;
        }

        // The bot is still on this task's brief: hand back that brief, not a second one.
        let open_brief = match &task.last_message_id {
            Some(message_id)
                if task.status == BotTaskStatus::InProgress
                    && task.assigned_agent.as_deref() == Some(target_agent.as_str()) =>
            {
                self.work
                    .messages
                    .get(message_id)
                    .await?
                    .is_some_and(|msg| {
                        matches!(
                            msg.state,
                            AgentMessageState::Pending | AgentMessageState::Processing
                        )
                    })
            }
            _ => false,
        };
        if open_brief {
            return Ok(Dispatch::AlreadyDispatched { task });
        }
        let delivered = self
            .work
            .inbox
            .send_message(
                self.ctx,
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
            return Ok(Dispatch::Held {
                task,
                message_id: delivered.message.id,
                status: delivered.status,
                blocked_reason: delivered.blocked_reason,
            });
        }
        let updated = self
            .work
            .tasks
            .mark_dispatched(&id, &target_agent, &delivered.message.id)
            .await?;
        self.work
            .touched_by_other(&self.actor, Some(&target_agent))
            .await;
        let overlaps = self.work.overlaps(&updated).await;
        Ok(Dispatch::Sent {
            task: updated,
            message_id: delivered.message.id,
            status: delivered.status,
            overlaps,
        })
    }

    /// The bot's own board and, for a manager, the boards of every bot below it.
    pub(crate) async fn my_board(&self) -> Result<MyBoard> {
        let actor = &self.actor;
        let mut bots: Vec<String> = self.org.branch(actor).into_iter().collect();
        bots.sort();
        bots.retain(|b| b == actor || self.org.manages(actor, b));
        let since = (chrono::Utc::now() - chrono::Duration::hours(24))
            .to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
        let items = self.work.tasks.board_for(&bots, Some(&since)).await?;
        let mut boards = Map::new();
        for bot in &bots {
            let mine: Vec<&BotTask> = items
                .iter()
                .filter(|t| t.assigned_agent.as_deref() == Some(bot.as_str()))
                .collect();
            if bot == actor || !mine.is_empty() {
                boards.insert(bot.clone(), serde_json::json!(mine));
            }
        }
        Ok(MyBoard {
            me: actor.clone(),
            reports_to: self.org.manager_of(actor).map(str::to_owned),
            direct_reports: self.org.reports_of(actor),
            autopull_paused: self.work.hierarchy.autopull_paused(actor).await?,
            boards,
        })
    }

    pub(crate) async fn add_note(
        &self,
        id: Option<String>,
        note: Option<String>,
    ) -> Result<BotTaskNote> {
        let task = self.visible_task(id).await?;
        self.access().check_edit(&task)?;
        let body = required(note, "note")?;
        let note = self
            .work
            .tasks
            .add_note(&task.id, &self.actor, &body)
            .await?;
        self.work
            .touched_by_other(&self.actor, task.assigned_agent.as_deref())
            .await;
        Ok(note)
    }

    /// Takes the task and starts it; one holder per task.
    pub(crate) async fn claim(
        &self,
        id: Option<String>,
        areas: Option<Vec<String>>,
    ) -> Result<(BotTask, Vec<TaskOverlap>)> {
        let id = required(id, "id")?;
        let task = self.work.get_task(&id).await?;
        match task.assigned_agent.as_deref() {
            Some(holder) if holder != self.actor => {
                return Err(AppError::Refused {
                    kind: RefusalKind::Conflict,
                    code: "task_held",
                    message: format!(
                        "task {id} is on {holder}'s board; message {holder} or ask {} to reassign it",
                        self.org.manager_of(holder).unwrap_or(MAIN_BOT_ID)
                    ),
                });
            }
            Some(_) => {}
            None if self.access().can_see(&task) => {}
            None => {
                return Err(AppError::NotFound(format!("unknown task: {id}")));
            }
        }
        if task.status == BotTaskStatus::Done {
            return Err(AppError::Validation(format!("task {id} is already done")));
        }
        let claimed = self
            .work
            .tasks
            .update(
                &id,
                UpdateBotTaskInput {
                    status: Some("in_progress".to_owned()),
                    assigned_agent: Some(self.actor.clone()),
                    areas,
                    ..UpdateBotTaskInput::default()
                },
            )
            .await?;
        let overlaps = self.work.overlaps(&claimed).await;
        Ok((claimed, overlaps))
    }

    /// Marks the task `done` (default), `review` or `blocked`; the last two need a `note`
    /// saying why. Returns the task and, once done, the holder's next backlog task.
    pub(crate) async fn complete(
        &self,
        id: Option<String>,
        status: Option<&str>,
        note: Option<String>,
    ) -> Result<(BotTask, Option<BotTask>)> {
        let id = required(id, "id")?;
        let task = self.work.get_task(&id).await?;
        if task.assigned_agent.as_deref() != Some(self.actor.as_str()) {
            self.access().check_edit(&task)?;
        }
        let status = match status {
            None | Some("done") => "done",
            Some("review") => "review",
            Some("blocked") => "blocked",
            Some(_) => {
                return Err(AppError::Validation(
                    "complete takes status done, review, or blocked".to_owned(),
                ))
            }
        };
        if status != "done" && note.as_deref().is_none_or(|n| n.trim().is_empty()) {
            return Err(AppError::Validation(format!(
                "say why the task is {status} in `note`"
            )));
        }
        let updated = self
            .work
            .tasks
            .update(
                &id,
                UpdateBotTaskInput {
                    status: Some(status.to_owned()),
                    ..UpdateBotTaskInput::default()
                },
            )
            .await?;
        if let Some(note) = note.as_deref().filter(|n| !n.trim().is_empty()) {
            self.work.tasks.add_note(&id, &self.actor, note).await?;
        }
        let next = match updated.assigned_agent.as_deref() {
            Some(bot) if status == "done" => self.work.tasks.next_backlog_for(bot).await?,
            _ => None,
        };
        Ok((updated, next))
    }

    /// What every bot is doing now, and requests waiting between bots.
    pub(crate) async fn team_now(&self) -> Result<Vec<String>> {
        team_board::team_now_lines(&self.work.tasks, &self.work.messages, None).await
    }

    /// Asks for work on another branch: the request goes to the target bot's manager.
    pub(crate) async fn request_work(
        &self,
        title: Option<String>,
        agent_id: Option<String>,
        description: Option<&str>,
    ) -> Result<WorkRequest> {
        let actor = &self.actor;
        let title = required(title, "title")?;
        let target = normalize_agent_name(&required(agent_id, "agent_id")?);
        self.work.validate_assigned_agent(Some(&target))?;
        if &target == actor || self.org.manages(actor, &target) {
            return Err(AppError::Validation(format!(
                "{target} is on your own branch: use `create` and `dispatch` instead"
            )));
        }
        let manager = self
            .org
            .manager_of(&target)
            .unwrap_or(MAIN_BOT_ID)
            .to_owned();
        let mut content = format!(
            "[Work request from {actor} for {target}] {title}\n\n\
             {target} reports to you, so you decide: add it to a board in your branch with \
             `team_tasks` `create` (and `dispatch`), or reply to {actor} why not."
        );
        if let Some(details) = description.filter(|d| !d.trim().is_empty()) {
            content.push_str("\n\nDetails:\n");
            content.push_str(details.trim());
        }
        let delivered = self
            .work
            .inbox
            .send_message(
                self.ctx,
                SendAgentMessageInput {
                    to: manager.clone(),
                    content,
                    kind: Some("request".to_owned()),
                    ..SendAgentMessageInput::default()
                },
            )
            .await?;
        Ok(WorkRequest {
            sent_to: manager,
            message_id: delivered.message.id,
            status: delivered.status,
            blocked_reason: delivered.blocked_reason,
        })
    }

    /// Splits a task into 1 to 12 subtasks for the bot itself or bots below it.
    pub(crate) async fn split(
        &self,
        id: Option<String>,
        subtasks: Vec<NewSubtask>,
    ) -> Result<(BotTask, Vec<BotTask>)> {
        let id = required(id, "id")?;
        let parent = self.work.get_task(&id).await?;
        let access = self.access();
        access.check_edit(&parent)?;
        if subtasks.is_empty() || subtasks.len() > MAX_SUBTASKS {
            return Err(AppError::Validation(format!(
                "split takes 1 to {MAX_SUBTASKS} subtasks"
            )));
        }
        for sub in &subtasks {
            self.work
                .validate_assigned_agent(sub.assigned_agent.as_deref())?;
            let who = access.default_assignee(sub.assigned_agent.as_deref());
            access.check_assign(who.as_deref())?;
        }
        let mut created = Vec::new();
        for sub in subtasks {
            let who = access.default_assignee(sub.assigned_agent.as_deref());
            let task = self
                .work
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
                    created_by: Some(self.actor.clone()),
                    origin_channel_id: crate::channel_turn::channel_of_context(self.ctx),
                    ..CreateBotTaskInput::default()
                })
                .await?;
            self.work
                .touched_by_other(&self.actor, who.as_deref())
                .await;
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
        self.work
            .tasks
            .add_note(&parent.id, &self.actor, &format!("Split into: {list}"))
            .await?;
        Ok((parent, created))
    }

    /// Pauses (default) or resumes `agent_id`'s auto-pull, the bot itself by default.
    /// Returns the bot and whether it is now paused.
    pub(crate) async fn pause_autopull(
        &self,
        agent_id: Option<String>,
        paused: Option<bool>,
    ) -> Result<(String, bool)> {
        let bot = agent_id
            .map(|raw| normalize_agent_name(&raw))
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| self.actor.clone());
        self.access().check_pause_autopull(&bot)?;
        let paused = paused.unwrap_or(true);
        self.work
            .hierarchy
            .set_autopull_paused(&bot, paused)
            .await?;
        Ok((bot, paused))
    }

    /// Sets whom `agent_id` reports to (Main in operator chat only). Returns the bot and its
    /// manager now.
    pub(crate) async fn set_reports_to(
        &self,
        agent_id: Option<String>,
        reports_to: Option<&str>,
    ) -> Result<(String, Option<String>)> {
        ensure_main_operator_turn_to(self.ctx, "change whom a bot reports to")?;
        let bot = normalize_agent_name(&required(agent_id, "agent_id")?);
        self.work.validate_assigned_agent(Some(&bot))?;
        self.work.hierarchy.set_reports_to(&bot, reports_to).await?;
        let org = self.work.hierarchy.org().await?;
        let manager = org.manager_of(&bot).map(str::to_owned);
        Ok((bot, manager))
    }
}

fn required(value: Option<String>, key: &str) -> Result<String> {
    value
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| AppError::Validation(format!("{key} is required")))
}
