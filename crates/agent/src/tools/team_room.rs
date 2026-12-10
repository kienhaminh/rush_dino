//! `team_room`: a lead opens a room for a request that needs several bots, and the bots in it
//! post, decide, and review there (docs/features/team.md#team-rooms).

use std::sync::Arc;

use async_trait::async_trait;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{json, Value};

use rushdino_common::{error::RefusalKind, AppError, Result};

use super::require_non_empty;
use crate::{
    agent_manager::MAIN_BOT_ID,
    agent_message_store::{AgentMessageStore, SendMessageOptions},
    team_ops::{normalize_agent_name, OPERATOR_ID},
    team_room::{self, OpenRoom, Plan, PlanTask, PostKind, Provenance, Rooms},
    tool_contract::{ToolCategory, ToolContext, ToolMetadata, TypedTool},
};

/// Rooms `list` returns.
const LIST_LIMIT: i64 = 20;

#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TeamRoomAction {
    /// Open a room for a request that needs several bots (you lead it).
    Open,
    /// Post an update, a question, or a note to a room you are in.
    Post,
    /// The lead's plan: decision and tasks with dependencies.
    Decide,
    /// The lead asks the members one more critique round with a question.
    ContinueDebate,
    /// The reviewer's verdict on a task.
    Review,
    /// The lead drops a task from the plan.
    DropTask,
    /// The lead stops the work early and moves to the final answer.
    Finish,
    /// The lead closes the room without an answer.
    Close,
    /// One room with its members, tasks and posts.
    Status,
    /// Your open rooms (Main: the latest rooms).
    List,
}

#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TeamRoomPostKind {
    Update,
    Question,
    Note,
}

#[derive(Deserialize, JsonSchema)]
pub struct TeamRoomArgs {
    /// Operation to execute
    pub action: TeamRoomAction,
    /// Room id (every action but `open` and `list`)
    pub room_id: Option<String>,
    /// Short room title (`open`)
    pub title: Option<String>,
    /// The request in your words: the goal, constraints, and what was asked (`open`)
    pub brief: Option<String>,
    /// How the room knows the request is done (`open`)
    pub done_criteria: Option<String>,
    /// Bots to invite, 1 to 5, not main (`open`)
    pub members: Option<Vec<String>>,
    /// false skips analysis and critique: pass `decision` and `tasks` at once (`open`; default true)
    pub discuss: Option<bool>,
    /// What you decided and why, naming any objection you overruled (`decide`, `open` without discussion)
    pub decision: Option<String>,
    /// The work split into tasks (`decide`, `open` without discussion)
    pub tasks: Option<Vec<PlanTask>>,
    /// The open question for another critique round (`continue_debate`)
    pub question: Option<String>,
    /// Task id (`review`, `drop_task`)
    pub task_id: Option<String>,
    /// The verdict: true passes the task, false sends it back (`review`)
    pub pass: Option<bool>,
    /// What you checked, and on a fail exactly what must change (`review`)
    pub notes: Option<String>,
    /// The post text (`post`)
    pub body: Option<String>,
    /// Post kind (`post`; default `update`)
    pub kind: Option<TeamRoomPostKind>,
    /// Why you finish or close early (`finish`, `close`)
    pub reason: Option<String>,
}

pub struct TeamRoomTool {
    rooms: Rooms,
}

impl TeamRoomTool {
    pub fn new(message_store: Arc<AgentMessageStore>) -> Self {
        Self {
            rooms: Rooms::new(message_store),
        }
    }

    /// Who the room answers, and the message the lead was answering: the operator for Main,
    /// otherwise the sender of the inbox message the bot is working on.
    async fn requester(&self, ctx: &ToolContext, actor: &str) -> Result<(String, Option<String>)> {
        let conversation = ctx.conversation_id.as_deref().unwrap_or_default();
        if actor == MAIN_BOT_ID {
            if let Some(room) = self.rooms.main_room_turn_in(conversation).await? {
                return Err(conflict(format!(
                    "this turn is a step of room {room}; work in that room instead of opening another"
                )));
            }
            return Ok((OPERATOR_ID.to_owned(), None));
        }
        let Some((message_id, from)) = self
            .rooms
            .current_inbox_message(actor, conversation)
            .await?
        else {
            return Ok((OPERATOR_ID.to_owned(), None));
        };
        if team_room::is_room_sender(&from) {
            return Err(conflict(
                "a room step cannot open another room; post to your room instead".to_owned(),
            ));
        }
        if crate::channel_turn::channel_of_sender(&from).is_some() {
            return Err(AppError::Refused {
                kind: RefusalKind::Forbidden,
                code: "room_from_channel",
                message: "rooms cannot be opened from an outside channel turn yet".to_owned(),
            });
        }
        let operator_like = from == OPERATOR_ID
            || from == "user"
            || from == "loop"
            || from.starts_with("system:")
            || crate::event_triggers::trigger_of_sender(&from).is_some();
        let requester = if operator_like {
            OPERATOR_ID.to_owned()
        } else {
            from
        };
        Ok((requester, Some(message_id)))
    }
}

#[async_trait]
impl TypedTool for TeamRoomTool {
    type Args = TeamRoomArgs;
    type Output = Value;

    fn name(&self) -> &str {
        "team_room"
    }

    fn prompt_guide(&self) -> Option<&str> {
        Some("When a request needs several bots to think it through together (unclear scope, real trade-offs, or work that splits across areas), open a team room with `team_room` `open` instead of messaging bots one by one: you lead it, write the brief and the done criteria, and invite 2 to 5 bots whose skills fit. Each writes its own analysis, they critique each other, the room wakes you to `decide` the plan and split it into tasks with `depends_on`, the room starts the tasks, gets each one reviewed, and wakes you for blocked tasks and for the one final answer. A clear, small request needs no room. When a room wakes you, its input says what that step needs; follow it.")
    }

    fn metadata(&self) -> ToolMetadata {
        ToolMetadata::builtin("team_room", ToolCategory::Agents)
    }

    fn concurrency_safe_for_args(&self, args: &Value) -> bool {
        matches!(
            args.get("action").and_then(Value::as_str),
            Some("status" | "list")
        )
    }

    fn description(&self) -> &str {
        "Work a request as a team: `open` a room (you lead) with the bots to invite; each writes its \
         own analysis, they critique each other, you `decide` the plan and split it into tasks that \
         wait for each other, the server starts and reviews them, and you give one final answer. Bots \
         in a room `post` updates or questions, reviewers `review`, the lead may `continue_debate`, \
         `drop_task`, `finish` or `close`; anyone in it reads `status`; `list` shows your rooms."
    }

    async fn call(&self, ctx: &ToolContext, args: Self::Args) -> Result<Self::Output> {
        let actor = normalize_agent_name(ctx.actor_or_main());
        let room_id = || require_non_empty(args.room_id.clone(), "room_id");
        match args.action {
            TeamRoomAction::Open => {
                let (requester, requester_message_id) = self.requester(ctx, &actor).await?;
                let context = SendMessageOptions::default().with_execution_context(ctx);
                let discuss = args.discuss.unwrap_or(true);
                let plan = if args.decision.is_some() || args.tasks.is_some() {
                    Some(Plan {
                        decision: args.decision.clone().unwrap_or_default(),
                        tasks: args.tasks.clone().unwrap_or_default(),
                    })
                } else {
                    None
                };
                if discuss && plan.is_some() {
                    return Err(AppError::Validation(
                        "with discussion the plan comes later, from `decide`; pass discuss false to \
                         give the plan now"
                            .to_owned(),
                    ));
                }
                let view = self
                    .rooms
                    .open(OpenRoom {
                        lead: actor,
                        requester,
                        requester_message_id,
                        title: require_non_empty(args.title, "title")?,
                        brief: require_non_empty(args.brief, "brief")?,
                        done_criteria: args.done_criteria.unwrap_or_default(),
                        members: args.members.unwrap_or_default(),
                        discuss,
                        plan,
                        provenance: Provenance {
                            mission_id: context.mission_id,
                            root_chat_conversation_id: context.root_chat_conversation_id,
                            root_run_id: context.root_run_id,
                        },
                    })
                    .await?;
                Ok(json!({
                    "room": view,
                    "next": if discuss {
                        "The members are writing their analyses. The room wakes you to decide once \
                         they have posted and critiqued; end this turn now with one short line \
                         saying the team is on it."
                    } else {
                        "The tasks that wait for nothing have started. The room wakes you for blocked \
                         tasks and for the final answer; end this turn now with one short line."
                    }
                }))
            }
            TeamRoomAction::Post => {
                let kind = match args.kind {
                    None | Some(TeamRoomPostKind::Update) => PostKind::Update,
                    Some(TeamRoomPostKind::Question) => PostKind::Question,
                    Some(TeamRoomPostKind::Note) => PostKind::Note,
                };
                let body = require_non_empty(args.body, "body")?;
                let post = self.rooms.post(&room_id()?, &actor, kind, &body).await?;
                Ok(json!({ "post": post }))
            }
            TeamRoomAction::Decide => {
                let plan = Plan {
                    decision: require_non_empty(args.decision, "decision")?,
                    tasks: args.tasks.unwrap_or_default(),
                };
                let view = self.rooms.decide(&room_id()?, &actor, plan).await?;
                Ok(json!({
                    "room": view,
                    "next": "Tasks that wait for nothing have started. The room wakes you for blocked \
                             tasks and for the final answer."
                }))
            }
            TeamRoomAction::ContinueDebate => {
                let question = require_non_empty(args.question, "question")?;
                let view = self
                    .rooms
                    .continue_debate(&room_id()?, &actor, &question)
                    .await?;
                Ok(json!({
                    "room": view,
                    "next": "The members are critiquing again; the room wakes you to decide."
                }))
            }
            TeamRoomAction::Review => {
                let task_id = require_non_empty(args.task_id, "task_id")?;
                let pass = args.pass.ok_or_else(|| {
                    AppError::Validation("pass is required: true or false".to_owned())
                })?;
                let notes = args.notes.unwrap_or_default();
                let view = self.rooms.review(&actor, &task_id, pass, &notes).await?;
                Ok(json!({ "room": view }))
            }
            TeamRoomAction::DropTask => {
                let task_id = require_non_empty(args.task_id, "task_id")?;
                let view = self.rooms.drop_task(&room_id()?, &actor, &task_id).await?;
                Ok(json!({ "room": view }))
            }
            TeamRoomAction::Finish => {
                let view = self
                    .rooms
                    .finish(
                        &room_id()?,
                        &actor,
                        args.reason.as_deref().unwrap_or_default(),
                    )
                    .await?;
                Ok(json!({
                    "room": view,
                    "next": "The room wakes you to write the final answer."
                }))
            }
            TeamRoomAction::Close => {
                let view = self
                    .rooms
                    .close(
                        &room_id()?,
                        &actor,
                        args.reason.as_deref().unwrap_or_default(),
                    )
                    .await?;
                Ok(json!({ "room": view }))
            }
            TeamRoomAction::Status => {
                let view = self
                    .rooms
                    .view(&room_id()?)
                    .await?
                    .ok_or_else(|| AppError::NotFound("no such team room".to_owned()))?;
                let member = actor == MAIN_BOT_ID || view.members.iter().any(|m| m.bot_id == actor);
                if !member {
                    return Err(AppError::Refused {
                        kind: RefusalKind::Forbidden,
                        code: "not_room_member",
                        message: format!("{actor} is not in room {}", view.room.id),
                    });
                }
                Ok(json!({ "room": view }))
            }
            TeamRoomAction::List => {
                let rooms = if actor == MAIN_BOT_ID {
                    self.rooms.list_recent(LIST_LIMIT).await?
                } else {
                    self.rooms.open_rooms_for(&actor).await?
                };
                Ok(json!({ "rooms": rooms }))
            }
        }
    }
}

fn conflict(message: String) -> AppError {
    AppError::Refused {
        kind: RefusalKind::Conflict,
        code: "room_step",
        message,
    }
}
