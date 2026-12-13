//! The steps of a room and the server side that moves it from one step to the next.
//!
//! Every public entry point takes [`ROOM_GUARD`], so a tool call, the end of a turn and the
//! heartbeat never move the same room at once. Internal helpers never take it.

use std::{
    collections::{HashMap, HashSet},
    fmt::Write as _,
    sync::Arc,
};

use schemars::JsonSchema;
use serde::Deserialize;
use sqlx::SqlitePool;
use uuid::Uuid;

use rushdino_common::{error::RefusalKind, AppError, Result};

use super::{
    clip, store, Outcome, Phase, Post, PostKind, Purpose, ReviewState, Room, RoomTask, RoomView,
    Wake, WakeState, BARRIER_TIMEOUT_MINUTES, MAX_DEBATE_ROUNDS, MAX_MEMBERS, MAX_NUDGES,
    MAX_OPEN_ROOMS_PER_LEAD, MAX_POST_CHARS, MAX_REWORK, MAX_ROOM_POSTS, MAX_ROOM_TASKS,
    MAX_ROOM_WAKES, ROOM_KIND, ROOM_SENDER,
};
use crate::{
    agent_message_store::{AgentMessage, AgentMessageState, AgentMessageStore, SendMessageOptions},
    bot_tasks::{
        BotTaskPriority, BotTaskStatus, BotTaskStore, CreateBotTaskInput, UpdateBotTaskInput,
    },
    team_hierarchy::HierarchyStore,
    team_ops::{normalize_agent_name, OPERATOR_ID},
};

/// One room moves at a time (see the module doc).
static ROOM_GUARD: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// Longest room title kept.
const MAX_TITLE_CHARS: usize = 120;

/// Where the room's work came from; copied onto every wake and onto the final answer.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Provenance {
    pub mission_id: Option<String>,
    pub root_chat_conversation_id: Option<String>,
    pub root_run_id: Option<String>,
}

/// A request to open a room.
#[derive(Debug, Clone, Default)]
pub struct OpenRoom {
    pub lead: String,
    /// Who gets the final answer: `operator`, `main`, or a bot.
    pub requester: String,
    /// The inbox message the lead was answering when it opened the room.
    pub requester_message_id: Option<String>,
    pub title: String,
    pub brief: String,
    pub done_criteria: String,
    pub members: Vec<String>,
    /// Analyses and critique first; false goes straight to `plan`.
    pub discuss: bool,
    pub plan: Option<Plan>,
    pub provenance: Provenance,
}

/// The lead's decision: what it chose, and the work split into tasks.
#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
pub struct Plan {
    /// What you decided and why, in a few lines; name any objection you overruled.
    pub decision: String,
    /// The work split into tasks. Empty when no work is needed beyond the discussion.
    #[serde(default)]
    pub tasks: Vec<PlanTask>,
}

#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
pub struct PlanTask {
    /// Short key other tasks name in `depends_on` (default `t1`, `t2`, ...).
    pub key: Option<String>,
    pub title: String,
    pub description: Option<String>,
    /// The bot that does the task.
    pub assignee: String,
    /// Keys (or task ids) of tasks that must be done first.
    #[serde(default)]
    pub depends_on: Vec<String>,
    /// Modules, folders or topics the task may touch.
    #[serde(default)]
    pub areas: Vec<String>,
    /// How the assignee shows the task is done.
    pub expected_proof: Option<String>,
    /// The bot that checks the result; omit to let the room pick one, `none` for no review.
    pub reviewer: Option<String>,
    pub priority: Option<BotTaskPriority>,
}

/// Opens, moves and reads team rooms.
#[derive(Clone)]
pub struct Rooms {
    messages: Arc<AgentMessageStore>,
}

impl Rooms {
    pub fn new(messages: Arc<AgentMessageStore>) -> Self {
        Self { messages }
    }

    pub(crate) fn pool(&self) -> &SqlitePool {
        self.messages.pool().as_ref()
    }

    fn board(&self) -> BotTaskStore {
        BotTaskStore::new(self.messages.pool().clone())
    }

    // ---- reads ----------------------------------------------------------------------------

    pub async fn view(&self, room_id: &str) -> Result<Option<RoomView>> {
        let Some(room) = store::get_room(self.pool(), room_id).await? else {
            return Ok(None);
        };
        Ok(Some(self.view_of(room).await?))
    }

    async fn view_of(&self, room: Room) -> Result<RoomView> {
        let members = store::members(self.pool(), &room.id).await?;
        let tasks = store::room_tasks(self.messages.pool(), &room.id).await?;
        let posts = store::posts(self.pool(), &room.id).await?;
        Ok(RoomView {
            room,
            members,
            tasks,
            posts,
        })
    }

    /// The rooms started from one chat, oldest first.
    pub async fn list_for_chat(&self, conversation_id: &str, limit: i64) -> Result<Vec<RoomView>> {
        let mut out = Vec::new();
        for room in store::rooms_for_chat(self.pool(), conversation_id, limit).await? {
            out.push(self.view_of(room).await?);
        }
        Ok(out)
    }

    /// The latest rooms, oldest first.
    pub async fn list_recent(&self, limit: i64) -> Result<Vec<Room>> {
        store::recent_rooms(self.pool(), limit).await
    }

    /// Open rooms `bot` leads or belongs to.
    pub async fn open_rooms_for(&self, bot: &str) -> Result<Vec<Room>> {
        store::open_rooms_for_bot(
            self.pool(),
            &rushdino_common::bot_identity::resolve(self.pool(), bot).await?,
        )
        .await
    }

    /// The room Main is working on in chat `conversation_id` right now, if any.
    pub async fn main_room_turn_in(&self, conversation_id: &str) -> Result<Option<String>> {
        store::main_room_wake_in(self.pool(), conversation_id).await
    }

    /// The inbox message `bot` is working on in `conversation_id`, as `(id, sender)`.
    pub async fn current_inbox_message(
        &self,
        bot: &str,
        conversation_id: &str,
    ) -> Result<Option<(String, String)>> {
        store::current_inbox_message(self.pool(), bot, conversation_id).await
    }

    // ---- actions --------------------------------------------------------------------------

    /// Opens a room: the brief is posted and every member is woken to write its analysis, or,
    /// without discussion, the lead's plan is applied at once.
    pub async fn open(&self, req: OpenRoom) -> Result<RoomView> {
        let _guard = ROOM_GUARD.lock().await;
        let lead = rushdino_common::bot_identity::resolve(self.pool(), &req.lead).await?;
        let title = required(&req.title, "title")?;
        let brief = required(&req.brief, "brief")?;
        if brief.chars().count() > MAX_POST_CHARS {
            return Err(invalid(format!(
                "brief must be at most {MAX_POST_CHARS} characters"
            )));
        }
        if lead
            != rushdino_common::bot_identity::main_id(self.pool())
                .await?
                .as_str()
        {
            self.require_inbox_bot(&lead).await?;
        }
        let mut members: Vec<String> = Vec::new();
        for raw in &req.members {
            if raw.trim().is_empty() {
                continue;
            }
            let bot = rushdino_common::bot_identity::resolve(self.pool(), raw).await?;
            if members.contains(&bot) {
                continue;
            }
            if bot == lead {
                return Err(invalid(format!("{bot} leads the room; invite other bots")));
            }
            if bot
                == rushdino_common::bot_identity::main_id(self.pool())
                    .await?
                    .as_str()
            {
                return Err(invalid(
                    "main cannot join a room as a member; invite teammates".to_owned(),
                ));
            }
            self.require_inbox_bot(&bot).await?;
            members.push(bot);
        }
        if members.len() > MAX_MEMBERS {
            return Err(invalid(format!(
                "invite at most {MAX_MEMBERS} bots to one room"
            )));
        }
        if req.discuss && members.is_empty() {
            return Err(invalid(
                "invite at least one bot to discuss, or pass a plan with discuss false".to_owned(),
            ));
        }
        if !req.discuss && req.plan.is_none() {
            return Err(invalid(
                "a room without discussion needs the plan: pass decision and tasks".to_owned(),
            ));
        }
        if store::open_rooms_led_by(self.pool(), &lead).await? >= MAX_OPEN_ROOMS_PER_LEAD {
            return Err(AppError::Conflict(format!(
                "{lead} already leads {MAX_OPEN_ROOMS_PER_LEAD} open rooms; finish or close one first"
            )));
        }
        if let Some(plan) = &req.plan {
            // Checked before anything is written, so a bad plan opens no room.
            let room = Room::draft(&lead);
            self.check_plan(&room, &members, plan).await?;
        }

        let now = super::now();
        let room = Room {
            id: Uuid::new_v4().to_string(),
            title: clip(title, MAX_TITLE_CHARS),
            lead: lead.clone(),
            requester: match req.requester.trim() {
                "" | OPERATOR_ID => OPERATOR_ID.to_owned(),
                requester => rushdino_common::bot_identity::resolve(self.pool(), requester).await?,
            },
            requester_message_id: req.requester_message_id.clone(),
            brief: brief.to_owned(),
            done_criteria: req.done_criteria.trim().to_owned(),
            phase: if req.discuss {
                Phase::Analyze
            } else {
                Phase::Decide
            },
            round: 0,
            outcome: Outcome::Open,
            decision: None,
            nudges: 0,
            mission_id: req.provenance.mission_id.clone(),
            root_chat_conversation_id: req.provenance.root_chat_conversation_id.clone(),
            root_run_id: req.provenance.root_run_id.clone(),
            phase_started_at: now.clone(),
            created_at: now.clone(),
            updated_at: now.clone(),
            closed_at: None,
        };
        store::insert_room(self.pool(), &room).await?;
        store::insert_member(self.pool(), &room.id, &lead, "lead").await?;
        for bot in &members {
            store::insert_member(self.pool(), &room.id, bot, "member").await?;
        }
        let mut brief_post = brief.to_owned();
        if !room.done_criteria.is_empty() {
            let _ = write!(brief_post, "\n\nDone when: {}", room.done_criteria);
        }
        store::insert_post(
            self.pool(),
            &room.id,
            &lead,
            PostKind::Brief,
            0,
            None,
            &brief_post,
        )
        .await?;

        if req.discuss {
            for bot in &members {
                self.queue_wake(
                    &room,
                    bot,
                    Purpose::Analyze,
                    0,
                    None,
                    format!(
                        "Team room \"{}\": write your own analysis of the brief.",
                        room.title
                    ),
                )
                .await?;
            }
        } else if let Some(plan) = req.plan {
            self.apply_plan(&room, plan).await?;
        }
        self.require_view(&room.id).await
    }

    /// The lead's decision: tasks are created on the board with their dependencies and
    /// reviewers, and the ones that wait for nothing start. Allowed while the room discusses
    /// (the discussion stops), while it decides, and while it works (the tasks are added).
    pub async fn decide(&self, room_id: &str, actor: &str, plan: Plan) -> Result<RoomView> {
        let _guard = ROOM_GUARD.lock().await;
        let room = self.require_room(room_id).await?;
        require_lead(
            &room,
            &rushdino_common::bot_identity::resolve(self.pool(), actor).await?,
        )?;
        match room.phase {
            Phase::Analyze | Phase::Debate | Phase::Decide | Phase::Work => {}
            Phase::Deliver | Phase::Closed => {
                return Err(AppError::Conflict(format!(
                    "room {} is {}; it takes no new plan",
                    room.id,
                    room.phase.as_str()
                )))
            }
        }
        let members: Vec<String> = store::members(self.pool(), &room.id)
            .await?
            .into_iter()
            .map(|m| m.bot_id)
            .collect();
        self.check_plan(&room, &members, &plan).await?;
        if matches!(room.phase, Phase::Analyze | Phase::Debate) {
            let mut skipped = Vec::new();
            for purpose in [Purpose::Analyze, Purpose::Critique] {
                skipped.extend(
                    store::skip_pending_wakes(
                        self.pool(),
                        &room.id,
                        Some(purpose),
                        "the room's lead decided before this step ran",
                    )
                    .await?,
                );
            }
            if !skipped.is_empty() {
                self.note(
                    &room,
                    &format!(
                        "The lead decided without waiting for {}.",
                        skipped.join(", ")
                    ),
                )
                .await?;
            }
        }
        self.apply_plan(&room, plan).await?;
        self.require_view(&room.id).await
    }

    /// One more critique round with the lead's question, while the lead decides.
    pub async fn continue_debate(
        &self,
        room_id: &str,
        actor: &str,
        question: &str,
    ) -> Result<RoomView> {
        let _guard = ROOM_GUARD.lock().await;
        let room = self.require_room(room_id).await?;
        require_lead(
            &room,
            &rushdino_common::bot_identity::resolve(self.pool(), actor).await?,
        )?;
        if room.phase != Phase::Decide {
            return Err(AppError::Conflict(format!(
                "room {} is {}; another critique round can only start while you decide",
                room.id,
                room.phase.as_str()
            )));
        }
        if room.round >= MAX_DEBATE_ROUNDS {
            return Err(AppError::Conflict(format!(
                "the room already had {MAX_DEBATE_ROUNDS} critique rounds; decide now"
            )));
        }
        let question = required(question, "question")?;
        self.check_post_budget(&room).await?;
        store::insert_post(
            self.pool(),
            &room.id,
            &room.lead,
            PostKind::Question,
            room.round + 1,
            None,
            &clip(question, MAX_POST_CHARS),
        )
        .await?;
        self.enter_debate(&room, room.round + 1).await?;
        self.require_view(&room.id).await
    }

    /// A reviewer's verdict on a task: passed tasks are done; failed ones go back to their
    /// assignee with the notes, at most [`MAX_REWORK`] times before the lead is asked.
    pub async fn review(
        &self,
        actor: &str,
        task_id: &str,
        pass: bool,
        notes: &str,
    ) -> Result<RoomView> {
        let _guard = ROOM_GUARD.lock().await;
        let actor = rushdino_common::bot_identity::resolve(self.pool(), actor).await?;
        let Some(task) = store::room_task(self.messages.pool(), task_id).await? else {
            return Err(AppError::NotFound(format!("no room task {task_id}")));
        };
        let room_id = store::room_of_task(self.pool(), task_id)
            .await?
            .ok_or_else(|| AppError::NotFound(format!("no room task {task_id}")))?;
        let room = self.require_room(&room_id).await?;
        if room.phase == Phase::Closed {
            return Err(AppError::Conflict(format!("room {} is closed", room.id)));
        }
        if task.reviewer.as_deref() != Some(actor.as_str()) && room.lead != actor {
            return Err(forbidden(
                "not_room_reviewer",
                format!(
                    "only {} (the reviewer) or the lead reviews \"{}\"",
                    task.reviewer.as_deref().unwrap_or("the lead"),
                    task.task.title
                ),
            ));
        }
        if task.review_state != ReviewState::Pending {
            return Err(AppError::Conflict(format!(
                "\"{}\" is not waiting for a review",
                task.task.title
            )));
        }
        let notes = notes.trim();
        if !pass && notes.is_empty() {
            return Err(invalid(
                "say what must change in notes when the review fails".to_owned(),
            ));
        }
        self.settle_review(&room, &task, &actor, pass, notes)
            .await?;
        if room.phase == Phase::Work {
            self.advance_work(&room).await?;
        }
        self.require_view(&room.id).await
    }

    /// A post by a member: a progress update, a question, or a note.
    pub async fn post(
        &self,
        room_id: &str,
        actor: &str,
        kind: PostKind,
        body: &str,
    ) -> Result<Post> {
        let _guard = ROOM_GUARD.lock().await;
        let actor = rushdino_common::bot_identity::resolve(self.pool(), actor).await?;
        let room = self.require_room(room_id).await?;
        if room.phase == Phase::Closed {
            return Err(AppError::Conflict(format!("room {} is closed", room.id)));
        }
        if !matches!(kind, PostKind::Update | PostKind::Question | PostKind::Note) {
            return Err(invalid(
                "post kind must be update, question or note".to_owned(),
            ));
        }
        let is_member = store::members(self.pool(), &room.id)
            .await?
            .iter()
            .any(|m| m.bot_id == actor);
        if !is_member
            && actor
                != rushdino_common::bot_identity::main_id(self.pool())
                    .await?
                    .as_str()
        {
            return Err(forbidden(
                "not_room_member",
                format!("{actor} is not in room {}", room.id),
            ));
        }
        self.check_post_budget(&room).await?;
        let body = required(body, "body")?;
        let task_id = self.task_held_by(&room, &actor).await?;
        store::insert_post(
            self.pool(),
            &room.id,
            &actor,
            kind,
            room.round,
            task_id.as_deref(),
            &clip(body, MAX_POST_CHARS),
        )
        .await
    }

    /// The lead drops a task from the plan; tasks that waited for it no longer do.
    pub async fn drop_task(&self, room_id: &str, actor: &str, task_id: &str) -> Result<RoomView> {
        let _guard = ROOM_GUARD.lock().await;
        let room = self.require_room(room_id).await?;
        require_lead(
            &room,
            &rushdino_common::bot_identity::resolve(self.pool(), actor).await?,
        )?;
        let in_room =
            store::room_of_task(self.pool(), task_id).await?.as_deref() == Some(room.id.as_str());
        let task = store::room_task(self.messages.pool(), task_id).await?;
        let Some(task) = task.filter(|_| in_room) else {
            return Err(AppError::NotFound(format!(
                "task {task_id} is not in room {}",
                room.id
            )));
        };
        store::skip_task_wakes(self.pool(), task_id, "the room's lead dropped this task").await?;
        self.board().delete(task_id).await?;
        self.note(&room, &format!("The lead dropped \"{}\".", task.task.title))
            .await?;
        if room.phase == Phase::Work {
            self.advance_work(&room).await?;
        }
        self.require_view(&room.id).await
    }

    /// The lead stops the work early and moves to the final answer with what is done.
    pub async fn finish(&self, room_id: &str, actor: &str, reason: &str) -> Result<RoomView> {
        let _guard = ROOM_GUARD.lock().await;
        let room = self.require_room(room_id).await?;
        require_lead(
            &room,
            &rushdino_common::bot_identity::resolve(self.pool(), actor).await?,
        )?;
        if matches!(room.phase, Phase::Deliver | Phase::Closed) {
            return Err(AppError::Conflict(format!(
                "room {} is already {}",
                room.id,
                room.phase.as_str()
            )));
        }
        self.skip_member_wakes(&room, "the room's lead finished the work early")
            .await?;
        let reason = reason.trim();
        self.note(
            &room,
            &if reason.is_empty() {
                "The lead finished the work early.".to_owned()
            } else {
                format!("The lead finished the work early: {reason}")
            },
        )
        .await?;
        self.enter_deliver(&room).await?;
        self.require_view(&room.id).await
    }

    /// The lead (or Main) closes the room without an answer.
    pub async fn close(&self, room_id: &str, actor: &str, reason: &str) -> Result<RoomView> {
        let _guard = ROOM_GUARD.lock().await;
        let actor = rushdino_common::bot_identity::resolve(self.pool(), actor).await?;
        let room = self.require_room(room_id).await?;
        if actor != room.lead
            && actor
                != rushdino_common::bot_identity::main_id(self.pool())
                    .await?
                    .as_str()
        {
            return Err(forbidden(
                "not_room_lead",
                format!(
                    "only {} (the lead) or main closes room {}",
                    room.lead, room.id
                ),
            ));
        }
        if room.phase == Phase::Closed {
            return self.require_view(&room.id).await;
        }
        store::skip_pending_wakes(self.pool(), &room.id, None, "the room was closed").await?;
        let reason = reason.trim();
        self.note(
            &room,
            &if reason.is_empty() {
                format!("Closed by {actor}.")
            } else {
                format!("Closed by {actor}: {reason}")
            },
        )
        .await?;
        self.close_with(&room, Outcome::Cancelled).await?;
        self.require_view(&room.id).await
    }

    // ---- turn hooks -----------------------------------------------------------------------

    /// The end of a room wake's turn: the bot's final answer becomes its post for that step, and
    /// the room moves on. Runs before the inbox message is marked processed, so the heartbeat
    /// never mistakes a finished turn for a lost one. Does nothing for other messages.
    pub async fn after_turn(&self, message: &AgentMessage, agent: &str, text: &str) -> Result<()> {
        let _guard = ROOM_GUARD.lock().await;
        let Some(wake) = store::get_wake(self.pool(), &message.id).await? else {
            return Ok(());
        };
        let Some(room) = store::get_room(self.pool(), &wake.room_id).await? else {
            return Ok(());
        };
        let agent = normalize_agent_name(agent);
        let body = clip(text, MAX_POST_CHARS);
        let mut advance = true;
        match wake.purpose {
            Purpose::Analyze => {
                self.post_output(
                    &room,
                    &agent,
                    PostKind::Analysis,
                    0,
                    None,
                    &body,
                    "analysis",
                )
                .await?;
            }
            Purpose::Critique => {
                self.post_output(
                    &room,
                    &agent,
                    PostKind::Critique,
                    wake.round,
                    None,
                    &body,
                    "critique",
                )
                .await?;
            }
            Purpose::Decide => {
                if room.phase == Phase::Decide && wake.state == WakeState::Pending {
                    store::finish_wake(self.pool(), &wake.message_id, WakeState::Done).await?;
                    self.undecided_turn(&room, &body).await?;
                    return Ok(());
                }
            }
            Purpose::Replan => {
                if !body.is_empty() {
                    store::insert_post(
                        self.pool(),
                        &room.id,
                        &agent,
                        PostKind::Note,
                        room.round,
                        wake.task_id.as_deref(),
                        &body,
                    )
                    .await?;
                }
            }
            Purpose::Work => {
                let body = if body.is_empty() {
                    "(no result text)".to_owned()
                } else {
                    body
                };
                store::insert_post(
                    self.pool(),
                    &room.id,
                    &agent,
                    PostKind::Result,
                    room.round,
                    wake.task_id.as_deref(),
                    &body,
                )
                .await?;
            }
            Purpose::Review => {
                if let Some(task_id) = wake.task_id.as_deref() {
                    if let Some(task) = store::room_task(self.messages.pool(), task_id).await? {
                        if task.review_state == ReviewState::Pending && room.phase != Phase::Closed
                        {
                            let notes = if body.is_empty() {
                                "the reviewer gave no verdict".to_owned()
                            } else {
                                format!("no verdict given; the reviewer wrote: {body}")
                            };
                            self.settle_review(&room, &task, &agent, true, &notes)
                                .await?;
                        }
                    }
                }
            }
            Purpose::Deliver => {
                advance = false;
                if room.phase != Phase::Closed {
                    let answer = if body.is_empty() {
                        "(the lead gave no answer)".to_owned()
                    } else {
                        body
                    };
                    store::insert_post(
                        self.pool(),
                        &room.id,
                        &agent,
                        PostKind::Answer,
                        room.round,
                        None,
                        &answer,
                    )
                    .await?;
                    self.close_with(&room, Outcome::Delivered).await?;
                    self.report_to_requester(&room, &answer).await?;
                }
            }
        }
        store::finish_wake(self.pool(), &wake.message_id, WakeState::Done).await?;
        if advance {
            self.advance(&room.id).await?;
        }
        Ok(())
    }

    /// The heartbeat: picks up turns that ended without the room hearing of it, moves analysis
    /// and critique on without bots that take longer than [`BARRIER_TIMEOUT_MINUTES`], and
    /// re-checks working rooms so board edits made elsewhere (a task moved or reassigned) count.
    pub async fn tick(&self) -> Result<()> {
        let _guard = ROOM_GUARD.lock().await;
        for (wake, state, reason) in store::stale_wakes(self.pool()).await? {
            match state.as_deref() {
                Some("processed") => {
                    store::finish_wake(self.pool(), &wake.message_id, WakeState::Done).await?;
                    if let Some(room) = store::get_room(self.pool(), &wake.room_id).await? {
                        self.note(
                            &room,
                            &format!(
                                "{}'s {} turn ended without a post.",
                                wake.bot_id,
                                wake.purpose.as_str()
                            ),
                        )
                        .await?;
                        if wake.purpose == Purpose::Decide && room.phase == Phase::Decide {
                            self.undecided_turn(&room, "").await?;
                        } else if wake.purpose == Purpose::Deliver {
                            self.close_with(&room, Outcome::Failed).await?;
                        } else {
                            self.advance(&room.id).await?;
                        }
                    }
                }
                _ => {
                    let reason = reason.unwrap_or_else(|| "its inbox message is gone".to_owned());
                    let cancelled = reason == crate::inbox_dispatcher::OPERATOR_CANCELLED;
                    self.fail_wake(&wake, &reason, cancelled).await?;
                }
            }
        }

        let cutoff = chrono::Utc::now() - chrono::Duration::minutes(BARRIER_TIMEOUT_MINUTES);
        for room in store::rooms_in_phases(self.pool(), &[Phase::Analyze, Phase::Debate]).await? {
            let started = chrono::DateTime::parse_from_rfc3339(&room.phase_started_at)
                .map(|t| t.with_timezone(&chrono::Utc))
                .unwrap_or_else(|_| chrono::Utc::now());
            if started > cutoff {
                continue;
            }
            let purpose = if room.phase == Phase::Analyze {
                Purpose::Analyze
            } else {
                Purpose::Critique
            };
            let late = store::skip_pending_wakes(
                self.pool(),
                &room.id,
                Some(purpose),
                "the room moved on without this step",
            )
            .await?;
            if !late.is_empty() {
                self.note(
                    &room,
                    &format!(
                        "Moved on without {} after {BARRIER_TIMEOUT_MINUTES} minutes.",
                        late.join(", ")
                    ),
                )
                .await?;
            }
            self.advance(&room.id).await?;
        }

        for room in store::rooms_in_phases(self.pool(), &[Phase::Work]).await? {
            self.advance_work(&room).await?;
        }
        Ok(())
    }

    // ---- moving between steps -------------------------------------------------------------

    async fn advance(&self, room_id: &str) -> Result<()> {
        let Some(room) = store::get_room(self.pool(), room_id).await? else {
            return Ok(());
        };
        match room.phase {
            Phase::Analyze => {
                if store::pending_wakes(self.pool(), &room.id, Some(Purpose::Analyze))
                    .await?
                    .is_empty()
                {
                    let analyses = store::posts(self.pool(), &room.id)
                        .await?
                        .iter()
                        .filter(|p| p.kind == PostKind::Analysis)
                        .count();
                    if analyses >= 2 {
                        self.enter_debate(&room, 1).await?;
                    } else {
                        self.enter_decide(&room).await?;
                    }
                }
            }
            Phase::Debate => {
                if store::pending_wakes(self.pool(), &room.id, Some(Purpose::Critique))
                    .await?
                    .is_empty()
                {
                    self.enter_decide(&room).await?;
                }
            }
            Phase::Work => self.advance_work(&room).await?,
            Phase::Decide | Phase::Deliver | Phase::Closed => {}
        }
        Ok(())
    }

    async fn enter_debate(&self, room: &Room, round: i64) -> Result<()> {
        store::set_phase(self.pool(), &room.id, Phase::Debate, round).await?;
        let room = self.require_room(&room.id).await?;
        let mut queued = 0;
        for member in store::members(self.pool(), &room.id).await? {
            if member.role != "member" {
                continue;
            }
            let sent = self
                .queue_wake(
                    &room,
                    &member.bot_id,
                    Purpose::Critique,
                    round,
                    None,
                    format!("Team room \"{}\": critique round {round}.", room.title),
                )
                .await?;
            if sent.is_none() {
                break;
            }
            queued += 1;
        }
        if queued == 0 {
            self.note(
                &room,
                "No critique round: the room has used its turn budget.",
            )
            .await?;
            self.enter_decide(&room).await?;
        }
        Ok(())
    }

    async fn enter_decide(&self, room: &Room) -> Result<()> {
        store::set_phase(self.pool(), &room.id, Phase::Decide, room.round).await?;
        let room = self.require_room(&room.id).await?;
        self.queue_wake(
            &room,
            &room.lead,
            Purpose::Decide,
            room.round,
            None,
            format!(
                "Team room \"{}\": decide the plan and split the work.",
                room.title
            ),
        )
        .await?;
        Ok(())
    }

    async fn enter_deliver(&self, room: &Room) -> Result<()> {
        store::set_phase(self.pool(), &room.id, Phase::Deliver, room.round).await?;
        let room = self.require_room(&room.id).await?;
        self.queue_wake(
            &room,
            &room.lead,
            Purpose::Deliver,
            room.round,
            None,
            format!(
                "Team room \"{}\": check the work and give the final answer.",
                room.title
            ),
        )
        .await?;
        Ok(())
    }

    /// A decide turn that ended without `decide` or `continue_debate`: one reminder, then the
    /// turn's text is taken as the decision and the room goes to the answer.
    async fn undecided_turn(&self, room: &Room, text: &str) -> Result<()> {
        if room.nudges < MAX_NUDGES {
            store::bump_nudges(self.pool(), &room.id).await?;
            let room = self.require_room(&room.id).await?;
            self.queue_wake(
                &room,
                &room.lead,
                Purpose::Decide,
                room.round,
                None,
                format!(
                    "Team room \"{}\": your last turn ended without a decision; decide now.",
                    room.title
                ),
            )
            .await?;
            return Ok(());
        }
        let decision = if text.trim().is_empty() {
            "The lead ended its turns without a plan.".to_owned()
        } else {
            text.trim().to_owned()
        };
        store::set_decision(self.pool(), &room.id, &decision).await?;
        store::insert_post(
            self.pool(),
            &room.id,
            &room.lead,
            PostKind::Decision,
            room.round,
            None,
            &decision,
        )
        .await?;
        self.enter_deliver(room).await
    }

    /// Settles reviews and blocked tasks, starts every task whose dependencies are done, and
    /// moves to the answer once all tasks are done.
    async fn advance_work(&self, room: &Room) -> Result<()> {
        let board = self.board();
        for task in store::room_tasks(self.messages.pool(), &room.id).await? {
            match task.task.status {
                BotTaskStatus::Done | BotTaskStatus::Review => {
                    if task.reviewer.is_some() && task.review_state != ReviewState::Passed {
                        self.start_review(room, &task).await?;
                    } else if task.task.status == BotTaskStatus::Review {
                        set_status(&board, &task.task.id, BotTaskStatus::Done).await?;
                    }
                }
                BotTaskStatus::Blocked => {
                    if !task.blocked_notified {
                        store::set_blocked_notified(self.pool(), &task.task.id, true).await?;
                        self.queue_wake(
                            room,
                            &room.lead,
                            Purpose::Replan,
                            room.round,
                            Some(&task.task.id),
                            format!(
                                "Team room \"{}\": \"{}\" is blocked; decide how to go on.",
                                room.title, task.task.title
                            ),
                        )
                        .await?;
                    }
                }
                BotTaskStatus::Backlog | BotTaskStatus::InProgress => {
                    if task.blocked_notified {
                        store::set_blocked_notified(self.pool(), &task.task.id, false).await?;
                    }
                }
            }
        }

        let tasks = store::room_tasks(self.messages.pool(), &room.id).await?;
        let finished: HashSet<&str> = tasks
            .iter()
            .filter(|t| is_finished(t))
            .map(|t| t.task.id.as_str())
            .collect();
        let known: HashSet<&str> = tasks.iter().map(|t| t.task.id.as_str()).collect();
        for task in &tasks {
            if task.task.status != BotTaskStatus::Backlog {
                continue;
            }
            // A dependency that was dropped no longer holds anything back.
            let ready = task
                .depends_on
                .iter()
                .all(|dep| finished.contains(dep.as_str()) || !known.contains(dep.as_str()));
            if ready && !self.dispatch_work(room, task).await? {
                self.note(
                    room,
                    "The room has used its turn budget; going to the answer with the work done so far.",
                )
                .await?;
                self.skip_member_wakes(room, "the room ran out of turns")
                    .await?;
                return self.enter_deliver(room).await;
            }
        }
        if tasks.iter().all(is_finished) {
            self.enter_deliver(room).await?;
        }
        Ok(())
    }

    /// Starts a ready task: in progress for its assignee, carried by a new wake. False when the
    /// room has no member turns left.
    async fn dispatch_work(&self, room: &Room, task: &RoomTask) -> Result<bool> {
        let Some(assignee) = task.task.assigned_agent.clone() else {
            set_status(&self.board(), &task.task.id, BotTaskStatus::Blocked).await?;
            return Ok(true);
        };
        if store::member_wake_count(self.pool(), &room.id).await? >= MAX_ROOM_WAKES {
            return Ok(false);
        }
        let id = Uuid::new_v4().to_string();
        if !store::start_task(self.pool(), &task.task.id, &assignee, &id).await? {
            return Ok(true);
        }
        self.send_wake(
            room,
            &id,
            &assignee,
            Purpose::Work,
            room.round,
            Some(&task.task.id),
            format!(
                "Team room \"{}\": your task \"{}\".",
                room.title, task.task.title
            ),
        )
        .await?;
        Ok(true)
    }

    async fn start_review(&self, room: &Room, task: &RoomTask) -> Result<()> {
        let Some(reviewer) = task.reviewer.as_deref() else {
            return Ok(());
        };
        if !store::claim_review(self.pool(), &task.task.id).await? {
            return Ok(());
        }
        if task.task.status != BotTaskStatus::Review {
            set_status(&self.board(), &task.task.id, BotTaskStatus::Review).await?;
        }
        let sent = self
            .queue_wake(
                room,
                reviewer,
                Purpose::Review,
                room.round,
                Some(&task.task.id),
                format!(
                    "Team room \"{}\": review \"{}\" by {}.",
                    room.title,
                    task.task.title,
                    task.task.assigned_agent.as_deref().unwrap_or("?")
                ),
            )
            .await?;
        if sent.is_none() {
            store::set_review_state(self.pool(), &task.task.id, ReviewState::Passed).await?;
            set_status(&self.board(), &task.task.id, BotTaskStatus::Done).await?;
            self.note(
                room,
                &format!(
                    "\"{}\" was not reviewed: the room has used its turn budget.",
                    task.task.title
                ),
            )
            .await?;
        }
        Ok(())
    }

    async fn settle_review(
        &self,
        room: &Room,
        task: &RoomTask,
        actor: &str,
        pass: bool,
        notes: &str,
    ) -> Result<()> {
        let board = self.board();
        let verdict = if pass { "PASS" } else { "CHANGES NEEDED" };
        let body = if notes.is_empty() {
            format!("{verdict}: \"{}\"", task.task.title)
        } else {
            format!("{verdict}: \"{}\": {notes}", task.task.title)
        };
        store::insert_post(
            self.pool(),
            &room.id,
            actor,
            PostKind::Review,
            room.round,
            Some(&task.task.id),
            &clip(&body, MAX_POST_CHARS),
        )
        .await?;
        if pass {
            store::set_review_state(self.pool(), &task.task.id, ReviewState::Passed).await?;
            set_status(&board, &task.task.id, BotTaskStatus::Done).await?;
            return Ok(());
        }
        let rounds = store::bump_review_rounds(self.pool(), &task.task.id).await?;
        let note = clip(&format!("Review by {actor}: {notes}"), 1_900);
        board.add_note(&task.task.id, actor, &note).await?;
        if rounds > MAX_REWORK {
            store::set_review_state(self.pool(), &task.task.id, ReviewState::Failed).await?;
            set_status(&board, &task.task.id, BotTaskStatus::Blocked).await?;
        } else {
            store::set_review_state(self.pool(), &task.task.id, ReviewState::None).await?;
            set_status(&board, &task.task.id, BotTaskStatus::Backlog).await?;
        }
        Ok(())
    }

    async fn fail_wake(&self, wake: &Wake, error: &str, cancelled: bool) -> Result<()> {
        if wake.state != WakeState::Pending {
            return Ok(());
        }
        store::finish_wake(self.pool(), &wake.message_id, WakeState::Failed).await?;
        let Some(room) = store::get_room(self.pool(), &wake.room_id).await? else {
            return Ok(());
        };
        if room.phase == Phase::Closed {
            return Ok(());
        }
        let why = if cancelled {
            "it was stopped".to_owned()
        } else {
            clip(error, 300)
        };
        match wake.purpose {
            Purpose::Analyze | Purpose::Critique => {
                self.note(
                    &room,
                    &format!(
                        "{} could not post its {}: {why}",
                        wake.bot_id,
                        wake.purpose.as_str()
                    ),
                )
                .await?;
                self.advance(&room.id).await?;
            }
            Purpose::Work => {
                let _ = self
                    .board()
                    .sync_from_message(&wake.message_id, BotTaskStatus::Blocked)
                    .await?;
                self.note(&room, &format!("{}'s task turn failed: {why}", wake.bot_id))
                    .await?;
                if room.phase == Phase::Work {
                    self.advance_work(&room).await?;
                }
            }
            Purpose::Review => {
                if let Some(task) = match wake.task_id.as_deref() {
                    Some(id) => store::room_task(self.messages.pool(), id).await?,
                    None => None,
                } {
                    if task.review_state == ReviewState::Pending {
                        self.settle_review(
                            &room,
                            &task,
                            &wake.bot_id,
                            true,
                            &format!("the review could not run ({why}); passed without it"),
                        )
                        .await?;
                    }
                }
                if room.phase == Phase::Work {
                    self.advance_work(&room).await?;
                }
            }
            Purpose::Decide | Purpose::Replan | Purpose::Deliver => {
                self.skip_member_wakes(&room, "the room's lead could not go on")
                    .await?;
                self.note(
                    &room,
                    &format!("The lead's {} turn failed: {why}", wake.purpose.as_str()),
                )
                .await?;
                let outcome = if cancelled {
                    Outcome::Cancelled
                } else {
                    Outcome::Failed
                };
                self.close_with(&room, outcome).await?;
                if !cancelled {
                    self.report_to_requester(
                        &room,
                        &format!(
                            "The team room \"{}\" stopped: the lead's {} turn failed ({why}).",
                            room.title,
                            wake.purpose.as_str()
                        ),
                    )
                    .await?;
                }
            }
        }
        Ok(())
    }

    // ---- plan -----------------------------------------------------------------------------

    /// Everything `apply_plan` would refuse, checked before anything is written.
    async fn check_plan(&self, room: &Room, members: &[String], plan: &Plan) -> Result<()> {
        self.resolve_plan(room, members, plan).await.map(|_| ())
    }

    async fn resolve_plan(
        &self,
        room: &Room,
        members: &[String],
        plan: &Plan,
    ) -> Result<Vec<ResolvedTask>> {
        required(&plan.decision, "decision")?;
        let existing = if room.id.is_empty() {
            Vec::new()
        } else {
            store::room_tasks(self.messages.pool(), &room.id).await?
        };
        if existing.len() + plan.tasks.len() > MAX_ROOM_TASKS {
            return Err(invalid(format!(
                "one room holds at most {MAX_ROOM_TASKS} tasks"
            )));
        }
        let org = HierarchyStore::new(self.messages.pool().clone())
            .org()
            .await?;

        let mut keys: HashMap<String, usize> = HashMap::new();
        let existing_keys: HashMap<String, String> = existing
            .iter()
            .map(|t| (t.key.clone(), t.task.id.clone()))
            .collect();
        let existing_ids: HashSet<&str> = existing.iter().map(|t| t.task.id.as_str()).collect();
        let mut out = Vec::with_capacity(plan.tasks.len());
        let mut review_load: HashMap<String, usize> = HashMap::new();
        for task in &existing {
            if let Some(reviewer) = &task.reviewer {
                *review_load.entry(reviewer.clone()).or_default() += 1;
            }
        }
        for (i, task) in plan.tasks.iter().enumerate() {
            let key = task
                .key
                .as_deref()
                .map(|k| k.trim().to_ascii_lowercase())
                .filter(|k| !k.is_empty())
                .unwrap_or_else(|| format!("t{}", existing.len() + i + 1));
            if existing_keys.contains_key(&key) || keys.insert(key.clone(), i).is_some() {
                return Err(invalid(format!("task key {key} is used twice")));
            }
            let title = required(&task.title, "task title")?;
            if title.chars().count() > 200 {
                return Err(invalid(format!(
                    "task title \"{key}\" is over 200 characters"
                )));
            }
            if task.assignee.trim().is_empty() {
                return Err(invalid(format!("task {key} needs an assignee")));
            }
            let assignee =
                rushdino_common::bot_identity::resolve(self.pool(), &task.assignee).await?;
            if assignee
                == rushdino_common::bot_identity::main_id(self.pool())
                    .await?
                    .as_str()
            {
                return Err(invalid(format!(
                    "task {key}: room tasks go to teammates, not main"
                )));
            }
            self.require_inbox_bot(&assignee).await?;
            let allowed = room.lead
                == rushdino_common::bot_identity::main_id(self.pool())
                    .await?
                    .as_str()
                || assignee == room.lead
                || members.contains(&assignee)
                || org.manages(&room.lead, &assignee);
            if !allowed {
                return Err(forbidden(
                    "outside_your_branch",
                    format!(
                        "{} neither manages {assignee} nor has it in the room; ask its manager with \
                         `team_tasks` `request_work`",
                        room.lead
                    ),
                ));
            }
            out.push(ResolvedTask {
                key,
                assignee,
                reviewer: None,
                depends_on: Vec::new(),
            });
        }

        // Dependencies: a key of this plan, a key or id of a task already in the room.
        for (i, task) in plan.tasks.iter().enumerate() {
            let mut deps = Vec::new();
            for raw in &task.depends_on {
                let dep = raw.trim().to_ascii_lowercase();
                if dep.is_empty() {
                    continue;
                }
                let resolved = if let Some(&j) = keys.get(&dep) {
                    if j == i {
                        return Err(invalid(format!("task {} depends on itself", out[i].key)));
                    }
                    Dep::New(j)
                } else if let Some(id) = existing_keys.get(&dep) {
                    Dep::Existing(id.clone())
                } else if existing_ids.contains(raw.trim()) {
                    Dep::Existing(raw.trim().to_owned())
                } else {
                    return Err(invalid(format!(
                        "task {} depends on {raw}, which is not a task key in this plan or room",
                        out[i].key
                    )));
                };
                if !deps.contains(&resolved) {
                    deps.push(resolved);
                }
            }
            out[i].depends_on = deps;
        }
        if let Some(key) = first_cycle(&out) {
            return Err(invalid(format!(
                "task {key} waits for itself through its dependencies"
            )));
        }

        // Reviewers: the one named, or the member with the fewest reviews who is not the
        // assignee, or the lead when it is a teammate. `none` skips the review.
        let main_id = rushdino_common::bot_identity::main_id(self.pool()).await?;
        let mut candidates: Vec<String> = members
            .iter()
            .filter(|m| m.as_str() != room.lead && m.as_str() != main_id)
            .cloned()
            .collect();
        for task in &out {
            if !candidates.contains(&task.assignee) && task.assignee != room.lead {
                candidates.push(task.assignee.clone());
            }
        }
        for (i, task) in plan.tasks.iter().enumerate() {
            let assignee = out[i].assignee.clone();
            let reviewer = match task.reviewer.as_deref().map(str::trim) {
                Some(raw) if raw.eq_ignore_ascii_case("none") => None,
                Some(raw) if !raw.is_empty() => {
                    let reviewer = rushdino_common::bot_identity::resolve(self.pool(), raw).await?;
                    if reviewer == assignee {
                        return Err(invalid(format!(
                            "task {}: the assignee cannot review its own work",
                            out[i].key
                        )));
                    }
                    if reviewer
                        == rushdino_common::bot_identity::main_id(self.pool())
                            .await?
                            .as_str()
                    {
                        return Err(invalid(format!(
                            "task {}: pick a teammate as reviewer, not main",
                            out[i].key
                        )));
                    }
                    self.require_inbox_bot(&reviewer).await?;
                    Some(reviewer)
                }
                _ => candidates
                    .iter()
                    .filter(|c| **c != assignee)
                    .min_by_key(|c| review_load.get(*c).copied().unwrap_or(0))
                    .cloned()
                    .or_else(|| {
                        (room.lead != main_id && room.lead != assignee).then(|| room.lead.clone())
                    }),
            };
            if let Some(reviewer) = &reviewer {
                *review_load.entry(reviewer.clone()).or_default() += 1;
            }
            out[i].reviewer = reviewer;
        }
        Ok(out)
    }

    async fn apply_plan(&self, room: &Room, plan: Plan) -> Result<()> {
        let members: Vec<String> = store::members(self.pool(), &room.id)
            .await?
            .into_iter()
            .map(|m| m.bot_id)
            .collect();
        let resolved = self.resolve_plan(room, &members, &plan).await?;
        let board = self.board();
        let mut ids: Vec<String> = Vec::with_capacity(resolved.len());
        for (task, plan_task) in resolved.iter().zip(&plan.tasks) {
            let created = board
                .create(CreateBotTaskInput {
                    title: plan_task.title.trim().to_owned(),
                    description: plan_task.description.clone().unwrap_or_default(),
                    status: Some(BotTaskStatus::Backlog.as_str().to_owned()),
                    priority: plan_task.priority.map(|p| p.as_str().to_owned()),
                    assigned_agent: Some(task.assignee.clone()),
                    expected_proof: plan_task.expected_proof.clone(),
                    labels: vec![format!("room:{}", room.id)],
                    created_by: Some(room.lead.clone()),
                    areas: plan_task.areas.clone(),
                    ..CreateBotTaskInput::default()
                })
                .await?;
            ids.push(created.id);
        }
        let mut lines = Vec::with_capacity(resolved.len());
        for (i, task) in resolved.iter().enumerate() {
            let deps: Vec<String> = task
                .depends_on
                .iter()
                .map(|dep| match dep {
                    Dep::New(j) => ids[*j].clone(),
                    Dep::Existing(id) => id.clone(),
                })
                .collect();
            store::insert_room_task(
                self.pool(),
                &ids[i],
                &room.id,
                &task.key,
                &deps,
                task.reviewer.as_deref(),
            )
            .await?;
            store::insert_member(self.pool(), &room.id, &task.assignee, "member").await?;
            if let Some(reviewer) = &task.reviewer {
                store::insert_member(self.pool(), &room.id, reviewer, "member").await?;
            }
            let mut line = format!(
                "- {} \"{}\" → {}",
                task.key,
                plan.tasks[i].title.trim(),
                task.assignee
            );
            let dep_keys: Vec<String> = task
                .depends_on
                .iter()
                .map(|dep| match dep {
                    Dep::New(j) => resolved[*j].key.clone(),
                    Dep::Existing(id) => id.clone(),
                })
                .collect();
            if !dep_keys.is_empty() {
                let _ = write!(line, " (after {})", dep_keys.join(", "));
            }
            if let Some(reviewer) = &task.reviewer {
                let _ = write!(line, "; review: {reviewer}");
            }
            lines.push(line);
        }
        let decision = plan.decision.trim();
        let combined = match room.decision.as_deref() {
            Some(prev) if !prev.trim().is_empty() => format!("{prev}\n\n{decision}"),
            _ => decision.to_owned(),
        };
        store::set_decision(self.pool(), &room.id, &combined).await?;
        let mut post = decision.to_owned();
        if !lines.is_empty() {
            let _ = write!(post, "\n\nTasks:\n{}", lines.join("\n"));
        }
        store::insert_post(
            self.pool(),
            &room.id,
            &room.lead,
            PostKind::Decision,
            room.round,
            None,
            &clip(&post, MAX_POST_CHARS),
        )
        .await?;
        if room.phase != Phase::Work {
            store::set_phase(self.pool(), &room.id, Phase::Work, room.round).await?;
        }
        let room = self.require_room(&room.id).await?;
        self.advance_work(&room).await
    }

    // ---- helpers --------------------------------------------------------------------------

    async fn queue_wake(
        &self,
        room: &Room,
        bot: &str,
        purpose: Purpose,
        round: i64,
        task_id: Option<&str>,
        content: String,
    ) -> Result<Option<String>> {
        if !purpose.is_lead_step()
            && store::member_wake_count(self.pool(), &room.id).await? >= MAX_ROOM_WAKES
        {
            return Ok(None);
        }
        let id = Uuid::new_v4().to_string();
        self.send_wake(room, &id, bot, purpose, round, task_id, content)
            .await?;
        Ok(Some(id))
    }

    /// Records the wake, then queues its inbox message under the same id, so the turn always
    /// finds its wake.
    #[allow(clippy::too_many_arguments)]
    async fn send_wake(
        &self,
        room: &Room,
        id: &str,
        bot: &str,
        purpose: Purpose,
        round: i64,
        task_id: Option<&str>,
        content: String,
    ) -> Result<()> {
        store::insert_wake(
            self.pool(),
            &Wake {
                message_id: id.to_owned(),
                room_id: room.id.clone(),
                bot_id: bot.to_owned(),
                purpose,
                round,
                task_id: task_id.map(str::to_owned),
                state: WakeState::Pending,
            },
        )
        .await?;
        self.messages
            .send_structured(SendMessageOptions {
                id: Some(id.to_owned()),
                from: ROOM_SENDER.to_owned(),
                to: bot.to_owned(),
                content,
                state: AgentMessageState::Pending,
                kind: Some(ROOM_KIND.to_owned()),
                mission_id: room.mission_id.clone(),
                root_chat_conversation_id: room.root_chat_conversation_id.clone(),
                root_run_id: room.root_run_id.clone(),
                hop_count: Some(0),
                ..Default::default()
            })
            .await?;
        Ok(())
    }

    /// Stops the member steps still waiting to run.
    async fn skip_member_wakes(&self, room: &Room, reason: &str) -> Result<()> {
        for purpose in [
            Purpose::Analyze,
            Purpose::Critique,
            Purpose::Work,
            Purpose::Review,
        ] {
            store::skip_pending_wakes(self.pool(), &room.id, Some(purpose), reason).await?;
        }
        Ok(())
    }

    /// Closes the room. Tasks of the plan that never started are taken off the board, since
    /// only the room would ever start them.
    async fn close_with(&self, room: &Room, outcome: Outcome) -> Result<()> {
        store::close_room(self.pool(), &room.id, outcome).await?;
        let board = self.board();
        let mut dropped = Vec::new();
        for task in store::room_tasks(self.messages.pool(), &room.id).await? {
            if task.task.status == BotTaskStatus::Backlog && task.task.last_message_id.is_none() {
                board.delete(&task.task.id).await?;
                dropped.push(format!("\"{}\"", task.task.title));
            }
        }
        if !dropped.is_empty() {
            self.note(
                room,
                &format!(
                    "Tasks that never started were taken off the board: {}.",
                    dropped.join(", ")
                ),
            )
            .await?;
        }
        Ok(())
    }

    /// Sends the room's answer to whoever asked, unless Main leads: Main's answer turn is in
    /// the operator's chat already.
    async fn report_to_requester(&self, room: &Room, text: &str) -> Result<()> {
        if room.lead
            == rushdino_common::bot_identity::main_id(self.pool())
                .await?
                .as_str()
        {
            return Ok(());
        }
        let requester = room.requester.as_str();
        let wakes_requester = requester
            == rushdino_common::bot_identity::main_id(self.pool())
                .await?
                .as_str()
            || (requester != OPERATOR_ID
                && store::bot_inbox(self.pool(), requester).await? == Some(true));
        let to = if wakes_requester || requester == OPERATOR_ID {
            requester.to_owned()
        } else {
            OPERATOR_ID.to_owned()
        };
        self.messages
            .send_structured(SendMessageOptions {
                from: room.lead.clone(),
                to,
                content: text.to_owned(),
                state: if wakes_requester {
                    AgentMessageState::Pending
                } else {
                    AgentMessageState::Processed
                },
                reply_to_message_id: room.requester_message_id.clone(),
                kind: Some("deliverable".to_owned()),
                mission_id: room.mission_id.clone(),
                root_chat_conversation_id: room.root_chat_conversation_id.clone(),
                root_run_id: room.root_run_id.clone(),
                hop_count: Some(1),
                ..Default::default()
            })
            .await?;
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    async fn post_output(
        &self,
        room: &Room,
        agent: &str,
        kind: PostKind,
        round: i64,
        task_id: Option<&str>,
        body: &str,
        what: &str,
    ) -> Result<()> {
        if body.is_empty() {
            return self
                .note(room, &format!("{agent} ended its turn without an {what}."))
                .await;
        }
        store::insert_post(self.pool(), &room.id, agent, kind, round, task_id, body).await?;
        Ok(())
    }

    /// A note from the room itself.
    async fn note(&self, room: &Room, body: &str) -> Result<()> {
        store::insert_post(
            self.pool(),
            &room.id,
            ROOM_SENDER,
            PostKind::Note,
            room.round,
            None,
            body,
        )
        .await?;
        Ok(())
    }

    async fn check_post_budget(&self, room: &Room) -> Result<()> {
        if store::post_count(self.pool(), &room.id).await? >= MAX_ROOM_POSTS {
            return Err(AppError::Conflict(format!(
                "room {} holds {MAX_ROOM_POSTS} posts already; keep the rest for your final answer",
                room.id
            )));
        }
        Ok(())
    }

    /// The room task `bot` is working on right now, if any.
    async fn task_held_by(&self, room: &Room, bot: &str) -> Result<Option<String>> {
        Ok(store::room_tasks(self.messages.pool(), &room.id)
            .await?
            .into_iter()
            .find(|t| {
                t.task.status == BotTaskStatus::InProgress
                    && t.task.assigned_agent.as_deref() == Some(bot)
            })
            .map(|t| t.task.id))
    }

    async fn require_room(&self, room_id: &str) -> Result<Room> {
        store::get_room(self.pool(), room_id.trim())
            .await?
            .ok_or_else(|| AppError::NotFound(format!("no team room {room_id}")))
    }

    async fn require_view(&self, room_id: &str) -> Result<RoomView> {
        self.view(room_id)
            .await?
            .ok_or_else(|| AppError::NotFound(format!("no team room {room_id}")))
    }

    async fn require_inbox_bot(&self, bot: &str) -> Result<()> {
        match store::bot_inbox(self.pool(), bot).await? {
            Some(true) => Ok(()),
            Some(false) => Err(invalid(format!("{bot} has its inbox turned off"))),
            None => Err(invalid(format!("no bot named {bot}"))),
        }
    }
}

impl Room {
    /// A room not yet written, for checking a plan before `open` writes anything.
    fn draft(lead: &str) -> Self {
        Self {
            id: String::new(),
            title: String::new(),
            lead: lead.to_owned(),
            requester: String::new(),
            requester_message_id: None,
            brief: String::new(),
            done_criteria: String::new(),
            phase: Phase::Decide,
            round: 0,
            outcome: Outcome::Open,
            decision: None,
            nudges: 0,
            mission_id: None,
            root_chat_conversation_id: None,
            root_run_id: None,
            phase_started_at: String::new(),
            created_at: String::new(),
            updated_at: String::new(),
            closed_at: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Dep {
    /// Another task of the same plan, by position.
    New(usize),
    /// A task already in the room, by id.
    Existing(String),
}

struct ResolvedTask {
    key: String,
    assignee: String,
    reviewer: Option<String>,
    depends_on: Vec<Dep>,
}

/// The key of a task in a dependency cycle among new tasks, if any.
fn first_cycle(tasks: &[ResolvedTask]) -> Option<String> {
    // 0 = not visited, 1 = on the path, 2 = done.
    fn visit(i: usize, tasks: &[ResolvedTask], marks: &mut [u8]) -> bool {
        match marks[i] {
            1 => return true,
            2 => return false,
            _ => {}
        }
        marks[i] = 1;
        for dep in &tasks[i].depends_on {
            if let Dep::New(j) = dep {
                if visit(*j, tasks, marks) {
                    return true;
                }
            }
        }
        marks[i] = 2;
        false
    }
    let mut marks = vec![0u8; tasks.len()];
    (0..tasks.len())
        .find(|&i| visit(i, tasks, &mut marks))
        .map(|i| tasks[i].key.clone())
}

/// Done, and passed its review when it has a reviewer.
fn is_finished(task: &RoomTask) -> bool {
    task.task.status == BotTaskStatus::Done
        && (task.reviewer.is_none() || task.review_state == ReviewState::Passed)
}

async fn set_status(board: &BotTaskStore, task_id: &str, status: BotTaskStatus) -> Result<()> {
    board
        .update(
            task_id,
            UpdateBotTaskInput {
                status: Some(status.as_str().to_owned()),
                ..UpdateBotTaskInput::default()
            },
        )
        .await?;
    Ok(())
}

fn require_lead(room: &Room, actor: &str) -> Result<()> {
    if normalize_agent_name(actor) == room.lead {
        Ok(())
    } else {
        Err(forbidden(
            "not_room_lead",
            format!(
                "only {} (the lead) can do this in room {}",
                room.lead, room.id
            ),
        ))
    }
}

fn required<'a>(value: &'a str, field: &str) -> Result<&'a str> {
    let value = value.trim();
    if value.is_empty() {
        Err(invalid(format!("{field} is required")))
    } else {
        Ok(value)
    }
}

fn invalid(message: String) -> AppError {
    AppError::Validation(message)
}

fn forbidden(code: &'static str, message: String) -> AppError {
    AppError::Refused {
        kind: RefusalKind::Forbidden,
        code,
        message,
    }
}
