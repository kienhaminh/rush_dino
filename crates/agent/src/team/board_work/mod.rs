//! Board work a bot does in its own turn (`team_tasks`): listing and changing tasks within its
//! board rights, handing a task's brief to a bot, claiming, completing and splitting tasks,
//! asking another branch for work, pausing auto-pull, and setting whom a bot reports to.

mod access;
mod confirmation;

use std::{collections::HashSet, sync::Arc};

use serde::Serialize;
use serde_json::{Map, Value};
use sqlx::SqlitePool;

use rushdino_common::{error::RefusalKind, AppError, Result};

use crate::{
    agent_manager::AgentManager,
    agent_message_store::{AgentMessageState, AgentMessageStore},
    bot_tasks::{
        BotTask, BotTaskNote, BotTaskStatus, BotTaskStore, CreateBotTaskInput, Report,
        UpdateBotTaskInput,
    },
    team_board,
    team_hierarchy::{BoardGrant, HierarchyStore, Org},
    team_inbox::{SendAgentMessageInput, TeamInbox},
    team_ops::normalize_agent_name,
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
#[derive(Default)]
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
pub(crate) struct MyBoard {
    pub me: String,
    pub reports_to: Option<String>,
    pub direct_reports: Vec<String>,
    pub autopull_paused: bool,
    pub boards: Map<String, Value>,
    pub temporary_access: Vec<BoardGrant>,
}

#[derive(Serialize)]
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
        let actor = if ctx.is_main() {
            self.agent_manager.get_main().id
        } else {
            self.resolve_bot(ctx.actor_or_main())?
        };
        let grants = self.hierarchy.active_board_grants(&actor).await?;
        Ok(BoardTurn {
            work: self,
            ctx,
            actor,
            org: self.hierarchy.org().await?,
            grants,
        })
    }

    fn resolve_bot(&self, raw: &str) -> Result<String> {
        self.agent_manager
            .get(raw)
            .map(|bot| bot.id)
            .ok_or_else(|| AppError::Validation(format!("unknown agent: {raw}")))
    }

    fn resolve_optional_bot(&self, raw: Option<&str>) -> Result<Option<String>> {
        raw.filter(|s| !s.trim().is_empty())
            .map(|s| self.resolve_bot(s))
            .transpose()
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
    grants: Vec<BoardGrant>,
}

impl BoardTurn<'_> {
    fn access(&self) -> Access<'_> {
        Access {
            actor: &self.actor,
            org: &self.org,
            grants: &self.grants,
        }
    }

    /// The team's reporting lines, as this turn read them.
    pub(crate) fn org(&self) -> &Org {
        &self.org
    }

    /// Failure pauses hold inbox delivery even if the bot's inbox is enabled.
    /// Read once per roster request, separately from board auto-pull preferences.
    pub(crate) async fn auto_paused_agents(&self) -> Result<HashSet<String>> {
        Ok(sqlx::query_scalar(
            "SELECT item_id FROM auto_pause WHERE item_kind = 'agent' AND paused_reason IS NOT NULL",
        )
        .fetch_all(self.work.pool.as_ref())
        .await?
        .into_iter()
        .collect())
    }

    /// A task the actor may see, or that a comment asked it about; others' tasks read as unknown.
    async fn visible_task(&self, id: Option<String>) -> Result<BotTask> {
        let id = required(id, "id")?;
        let task = self.work.get_task(&id).await?;
        if !self.access().can_see(&task) && !self.work.tasks.is_named_on(&id, &self.actor).await? {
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
        let agent = self.work.resolve_optional_bot(agent)?;
        Ok(self
            .work
            .tasks
            .list(status, agent.as_deref(), q)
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
        let group = self
            .ctx
            .conversation_id
            .as_deref()
            .and_then(crate::groups::wakes::group_of_conversation);
        self.create_in_group(new, group).await
    }

    /// A part of a group's work for the actor or another member. Being in the group is what
    /// allows it, not the reporting lines.
    pub(crate) async fn create_part(
        &self,
        group: &str,
        title: String,
        description: String,
        owner: Option<&str>,
        area: Option<String>,
    ) -> Result<BotTask> {
        let owner = match owner {
            Some(owner) => self.work.resolve_bot(owner)?,
            None => self.actor.clone(),
        };
        let task = self
            .work
            .tasks
            .create_in_group(
                CreateBotTaskInput {
                    title,
                    description,
                    assigned_agent: Some(owner.clone()),
                    created_by: Some(self.actor.clone()),
                    areas: area.into_iter().collect(),
                    ..Default::default()
                },
                Some(group),
            )
            .await?;
        self.work.touched_by_other(&self.actor, Some(&owner)).await;
        Ok(task)
    }

    pub(crate) async fn create_in_group(
        &self,
        new: NewTask,
        group: Option<&str>,
    ) -> Result<BotTask> {
        let title = required(new.title, "title")?;
        let assigned = self
            .work
            .resolve_optional_bot(new.assigned_agent.as_deref())?;
        let access = self.access();
        let assigned = access.default_assignee(assigned.as_deref());
        access.check_assign(assigned.as_deref())?;
        let task = self
            .work
            .tasks
            .create_in_group(
                CreateBotTaskInput {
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
                },
                group,
            )
            .await?;
        self.work
            .touched_by_other(&self.actor, assigned.as_deref())
            .await;
        Ok(task)
    }

    pub(crate) async fn update(
        &self,
        id: Option<String>,
        mut change: UpdateBotTaskInput,
    ) -> Result<BotTask> {
        let id = required(id, "id")?;
        let existing = self.work.get_task(&id).await?;
        let access = self.access();
        access.check_edit(&existing)?;
        change.assigned_agent = match change.assigned_agent.as_deref() {
            Some(raw) if raw.trim().is_empty() => Some(String::new()),
            raw => self.work.resolve_optional_bot(raw)?,
        };
        if let Some(next) = change.assigned_agent.as_deref() {
            let next = normalize_agent_name(next);
            if existing.assigned_agent.as_deref() != Some(next.as_str()) {
                access.check_native_edit(&existing)?;
                access.check_assign(Some(&next).filter(|s| !s.is_empty()).map(|s| s.as_str()))?;
            }
        }
        let status = change.status.as_deref().map(BotTaskStatus::parse);
        if status.transpose()? == Some(BotTaskStatus::Completed) {
            crate::task_evidence::ask_for_check(&self.work.pool, &id).await?;
        }
        let task = self.work.tasks.update(&id, change).await?;
        self.request_review(&existing, &task).await?;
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
        access.check_native_edit(&task)?;
        let target_agent = self
            .work
            .resolve_optional_bot(agent_id.as_deref())?
            .or_else(|| task.assigned_agent.clone())
            .ok_or_else(|| {
                AppError::Validation("choose an assigned bot before dispatching".into())
            })?;
        let target_agent = self.work.resolve_bot(&target_agent)?;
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
        if open_brief
            || (task.assigned_agent.as_deref() == Some(target_agent.as_str())
                && self.work.tasks.has_active_wait(&id).await?)
        {
            return Ok(Dispatch::AlreadyDispatched { task });
        }
        let is_group = self.work.tasks.is_group_task(&id).await?;
        let delivered = self
            .work
            .inbox
            .send_with_task(
                self.ctx,
                SendAgentMessageInput {
                    to: target_agent.clone(),
                    content: team_board::task_brief_for_card(&task, is_group),
                    kind: Some("request".to_owned()),
                    expected_proof: task.expected_proof.clone(),
                    ..SendAgentMessageInput::default()
                },
                Some(&id),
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
        let updated = self.work.get_task(&id).await?;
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
        bots.extend(self.grants.iter().map(|grant| grant.board.clone()));
        bots.sort();
        bots.dedup();
        let since = (chrono::Utc::now() - chrono::Duration::hours(24))
            .to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
        let items = self.work.tasks.board_for(&bots, Some(&since)).await?;
        let mut boards = Map::new();
        for bot in &bots {
            let mine: Vec<&BotTask> = items
                .iter()
                .filter(|t| {
                    t.assigned_agent.as_deref() == Some(bot.as_str()) && self.access().can_see(t)
                })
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
            temporary_access: self.grants.clone(),
        })
    }

    pub(crate) async fn add_note(
        &self,
        id: Option<String>,
        note: Option<String>,
        reply_to_note_id: Option<String>,
    ) -> Result<BotTaskNote> {
        let task = self.visible_task(id).await?;
        let body = required(note, "note")?;
        let reply_to = reply_to_note_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        let parent_author = match reply_to.as_deref() {
            Some(parent_id) => Some(
                self.work
                    .tasks
                    .get_note(&task.id, parent_id)
                    .await?
                    .ok_or_else(|| {
                        AppError::Validation(format!("unknown parent comment: {parent_id}"))
                    })?
                    .author,
            ),
            None => None,
        };
        let mentions = team_board::parse_comment_mentions(self.work.pool.as_ref(), &body).await?;
        let note = self
            .work
            .tasks
            .add_note_detailed(
                &task.id,
                &self.actor,
                &body,
                "comment",
                reply_to.as_deref(),
                mentions.clone(),
            )
            .await?;
        self.work
            .touched_by_other(&self.actor, task.assigned_agent.as_deref())
            .await;

        let (targets, _) = team_board::resolve_comment_wake_targets(
            &task,
            &self.actor,
            &mentions,
            parent_author.as_deref(),
        );
        if !targets.is_empty() {
            let waiting_owner =
                crate::task_waits::note_resume_owner(&self.work.pool, &note).await?;
            let author_label = self
                .work
                .agent_manager
                .get(&self.actor)
                .map(|b| b.label())
                .unwrap_or_else(|| self.actor.clone());
            for target in targets {
                if waiting_owner.as_ref() == Some(&target) {
                    continue;
                }
                let Some(bot) = self.work.agent_manager.get(&target) else {
                    continue;
                };
                if !(bot.is_main || bot.inbox_enabled) {
                    continue;
                }
                let brief = team_board::comment_wake_brief(
                    self.work.pool.as_ref(),
                    &task,
                    &bot.id,
                    &author_label,
                    &note.body,
                )
                .await?;
                let _ = self
                    .work
                    .messages
                    .send_structured(crate::agent_message_store::SendMessageOptions {
                        from: team_board::BOARD_SENDER.to_owned(),
                        to: bot.id,
                        content: brief,
                        state: AgentMessageState::Pending,
                        kind: Some("handoff".to_owned()),
                        mission_id: self.ctx.mission_id.clone(),
                        root_chat_conversation_id: self.ctx.conversation_id.clone(),
                        root_run_id: self.ctx.run_id.clone(),
                        hop_count: Some(self.ctx.hop_count.saturating_add(1)),
                        ..Default::default()
                    })
                    .await?;
            }
        }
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
                        self.org.manager_of(holder).unwrap_or(self.org.main_id())
                    ),
                });
            }
            Some(_) => {}
            None if self.access().can_see(&task) => {}
            None => {
                return Err(AppError::NotFound(format!("unknown task: {id}")));
            }
        }
        if task.status == BotTaskStatus::Completed {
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

    /// Record a result or a reason for pausing, then suggest the next task on completion.
    pub(crate) async fn complete(
        &self,
        id: Option<String>,
        status: Option<&str>,
        note: Option<String>,
        checked: Option<String>,
        evidence: Vec<String>,
    ) -> Result<(BotTask, Option<BotTask>)> {
        let id = required(id, "id")?;
        let task = self.work.get_task(&id).await?;
        if task.assigned_agent.as_deref() != Some(self.actor.as_str()) {
            self.access().check_edit(&task)?;
        }
        let status = BotTaskStatus::parse(status.unwrap_or("completed"))?;
        if status == BotTaskStatus::Todo {
            return Err(AppError::Validation(
                "complete takes completed, in_progress or needs_you".into(),
            ));
        }
        let updated = if status == BotTaskStatus::Completed {
            crate::task_evidence::validate(&evidence)?;
            if checked.as_deref().is_none_or(|text| text.trim().is_empty()) {
                crate::task_evidence::ask_for_check(&self.work.pool, &id).await?;
            }
            let report = Report {
                summary: note.as_deref(),
                checked: checked.as_deref(),
                evidence: &evidence,
            };
            self.work.tasks.complete(&id, &self.actor, report).await?
        } else {
            let note = required(note, "note")?;
            if !evidence.is_empty() {
                return Err(AppError::Validation(
                    "Evidence goes with status completed. To report progress, leave it out.".into(),
                ));
            }
            self.work
                .tasks
                .update(
                    &id,
                    UpdateBotTaskInput {
                        status: Some(status.as_str().to_owned()),
                        ..Default::default()
                    },
                )
                .await?;
            self.add_note(Some(id), Some(note), None).await?;
            self.work.get_task(&task.id).await?
        };
        self.request_review(&task, &updated).await?;
        let next = match updated.assigned_agent.as_deref() {
            Some(bot) if status == BotTaskStatus::Completed => {
                self.work.tasks.next_backlog_for(bot).await?
            }
            _ => None,
        };
        Ok((updated, next))
    }

    /// What every bot is doing now, and requests waiting between bots.
    pub(crate) async fn team_now(&self) -> Result<Vec<String>> {
        team_board::team_now_lines(&self.work.tasks, &self.work.messages).await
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
        let target = self.work.resolve_bot(&required(agent_id, "agent_id")?)?;
        if &target == actor || self.org.manages(actor, &target) {
            return Err(AppError::Validation(format!(
                "{target} is on your own branch: use `create` and `dispatch` instead"
            )));
        }
        let manager = self
            .org
            .manager_of(&target)
            .unwrap_or(self.org.main_id())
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
        access.check_native_edit(&parent)?;
        if subtasks.is_empty() || subtasks.len() > MAX_SUBTASKS {
            return Err(AppError::Validation(format!(
                "split takes 1 to {MAX_SUBTASKS} subtasks"
            )));
        }
        let mut resolved = Vec::with_capacity(subtasks.len());
        for sub in &subtasks {
            let who = self
                .work
                .resolve_optional_bot(sub.assigned_agent.as_deref())?;
            let who = access.default_assignee(who.as_deref());
            access.check_assign(who.as_deref())?;
            resolved.push(who);
        }
        let mut created = Vec::new();
        for (sub, who) in subtasks.into_iter().zip(resolved) {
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
        let bot = self
            .work
            .resolve_optional_bot(agent_id.as_deref())?
            .unwrap_or_else(|| self.actor.clone());
        self.access().check_pause_autopull(&bot)?;
        let paused = paused.unwrap_or(true);
        self.work
            .hierarchy
            .set_autopull_paused(&bot, paused)
            .await?;
        Ok((bot, paused))
    }
}

fn required(value: Option<String>, key: &str) -> Result<String> {
    value
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| AppError::Validation(format!("{key} is required")))
}
