//! `team_room`: a lead opens a room for a request that needs several bots, and the bots in it
//! post, decide, and review there (docs/features/team.md#team-rooms).

use std::sync::Arc;

use async_trait::async_trait;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{json, Value};

use rushdino_common::{AppError, Result};

use super::require_non_empty;
use crate::{
    agent_message_store::AgentMessageStore,
    team_ops::normalize_agent_name,
    team_room::{Plan, PlanTask, PostKind, RoomDraft, Rooms},
    tool_contract::{snake_case_keys, ToolCategory, ToolContext, ToolMetadata, TypedTool},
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
}

#[async_trait]
impl TypedTool for TeamRoomTool {
    type Args = TeamRoomArgs;
    type Output = Value;

    fn name(&self) -> &str {
        "team_room"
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
        "Use it when a request needs several bots to think it through together (unclear scope, real \
         trade-offs, or work that splits across areas) instead of messaging them one by one; a clear, \
         small request needs no room. Work it as a team: `open` a room (you lead) with the bots to invite; each writes its \
         own analysis, they critique each other, you `decide` the plan and split it into tasks that \
         wait for each other, the server starts and reviews them, and you give one final answer. Bots \
         in a room `post` updates or questions, reviewers `review`, the lead may `continue_debate`, \
         `drop_task`, `finish` or `close`; anyone in it reads `status`; `list` shows your rooms."
    }

    async fn call(&self, ctx: &ToolContext, args: Self::Args) -> Result<Self::Output> {
        // Rooms, tasks and posts are the HTTP records, serialized in camelCase.
        self.run(ctx, args).await.map(snake_case_keys)
    }
}

impl TeamRoomTool {
    async fn run(&self, ctx: &ToolContext, args: TeamRoomArgs) -> Result<Value> {
        let actor = normalize_agent_name(ctx.actor_or_main());
        let room_id = || require_non_empty(args.room_id.clone(), "room_id");
        match args.action {
            TeamRoomAction::Open => {
                let discuss = args.discuss.unwrap_or(true);
                let view = self
                    .rooms
                    .open_from_turn(
                        ctx,
                        actor,
                        RoomDraft {
                            title: args.title,
                            brief: args.brief,
                            done_criteria: args.done_criteria,
                            members: args.members,
                            discuss: args.discuss,
                            decision: args.decision,
                            tasks: args.tasks,
                        },
                    )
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
                let view = self.rooms.view_for(&room_id()?, &actor).await?;
                Ok(json!({ "room": view }))
            }
            TeamRoomAction::List => {
                let rooms = self.rooms.rooms_for(&actor, LIST_LIMIT).await?;
                Ok(json!({ "rooms": rooms }))
            }
        }
    }
}
