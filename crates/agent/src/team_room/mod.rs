//! Team rooms (docs/features/team.md#team-rooms): a lead bot and the bots it invites work one
//! request through fixed steps the server drives. The lead writes a brief; every member writes
//! its own analysis before seeing the others'; members critique each other for at most two
//! rounds; the lead decides and splits the work into board tasks that wait for each other; tasks
//! run in parallel and a second bot reviews each one; the lead gives one answer.
//!
//! Each step reaches a bot as an inbox wake from [`ROOM_SENDER`], so wakes queue, run, retry and
//! show presence like any inbox work. The bot's final answer of that turn is its post in the
//! room; nothing is sent back to the sender. Room traffic never goes through `message_agent`,
//! so the pair limit between two bots does not apply to it; a room has its own budget instead.

mod bot_turn;
mod flow;
mod prompt;
mod store;

use serde::{Deserialize, Serialize};

pub use bot_turn::RoomDraft;
pub use flow::{OpenRoom, Plan, PlanTask, Provenance, Rooms};

use crate::bot_tasks::BotTask;

/// The inbox sender of every room wake.
pub const ROOM_SENDER: &str = "system:room";
/// The inbox message kind of a room wake.
pub const ROOM_KIND: &str = "room";
/// Bots a lead may invite; with the lead a room holds at most six.
pub const MAX_MEMBERS: usize = 5;
/// Critique rounds after the analyses.
pub const MAX_DEBATE_ROUNDS: i64 = 2;
/// How long an analysis or critique step waits for slow bots before it moves on without them.
pub const BARRIER_TIMEOUT_MINUTES: i64 = 10;
/// Member turns one room may start (analyses, critiques, tasks, reviews).
pub const MAX_ROOM_WAKES: i64 = 40;
/// Posts one room may hold.
pub const MAX_ROOM_POSTS: i64 = 60;
/// Times a reviewer may send one task back before it is blocked for the lead.
pub const MAX_REWORK: i64 = 2;
/// Board tasks one room may create.
pub const MAX_ROOM_TASKS: usize = 20;
/// Rooms one lead may have open at once.
pub const MAX_OPEN_ROOMS_PER_LEAD: i64 = 3;
/// Reminders a lead gets after a decide turn that ended without a decision.
const MAX_NUDGES: i64 = 1;
/// Longest post body kept; longer final answers are cut.
const MAX_POST_CHARS: usize = 8_000;

pub fn is_room_sender(sender: &str) -> bool {
    sender == ROOM_SENDER
}

/// The input of a room wake's turn: the room, the posts that step needs, and what to do. `None`
/// when `message_id` is not a room wake.
pub async fn turn_input(
    pool: &std::sync::Arc<sqlx::SqlitePool>,
    message_id: &str,
) -> rushdino_common::Result<Option<String>> {
    prompt::turn_input(pool, message_id).await
}

/// Where a room is in its run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    Analyze,
    Debate,
    Decide,
    Work,
    Deliver,
    Closed,
}

impl Phase {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Analyze => "analyze",
            Self::Debate => "debate",
            Self::Decide => "decide",
            Self::Work => "work",
            Self::Deliver => "deliver",
            Self::Closed => "closed",
        }
    }

    fn parse(raw: &str) -> Self {
        match raw {
            "analyze" => Self::Analyze,
            "debate" => Self::Debate,
            "decide" => Self::Decide,
            "work" => Self::Work,
            "deliver" => Self::Deliver,
            _ => Self::Closed,
        }
    }
}

/// How a room ended; `open` while it runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    Open,
    Delivered,
    Cancelled,
    Failed,
}

impl Outcome {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Open => "open",
            Self::Delivered => "delivered",
            Self::Cancelled => "cancelled",
            Self::Failed => "failed",
        }
    }

    fn parse(raw: &str) -> Self {
        match raw {
            "delivered" => Self::Delivered,
            "cancelled" => Self::Cancelled,
            "failed" => Self::Failed,
            _ => Self::Open,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PostKind {
    Brief,
    Analysis,
    Critique,
    Decision,
    Update,
    Question,
    Result,
    Review,
    Note,
    Answer,
}

impl PostKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Brief => "brief",
            Self::Analysis => "analysis",
            Self::Critique => "critique",
            Self::Decision => "decision",
            Self::Update => "update",
            Self::Question => "question",
            Self::Result => "result",
            Self::Review => "review",
            Self::Note => "note",
            Self::Answer => "answer",
        }
    }

    fn parse(raw: &str) -> Self {
        match raw {
            "brief" => Self::Brief,
            "analysis" => Self::Analysis,
            "critique" => Self::Critique,
            "decision" => Self::Decision,
            "update" => Self::Update,
            "question" => Self::Question,
            "result" => Self::Result,
            "review" => Self::Review,
            "answer" => Self::Answer,
            _ => Self::Note,
        }
    }
}

/// Why a room woke a bot.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Purpose {
    Analyze,
    Critique,
    Decide,
    Work,
    Review,
    Replan,
    Deliver,
}

impl Purpose {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Analyze => "analyze",
            Self::Critique => "critique",
            Self::Decide => "decide",
            Self::Work => "work",
            Self::Review => "review",
            Self::Replan => "replan",
            Self::Deliver => "deliver",
        }
    }

    fn parse(raw: &str) -> Self {
        match raw {
            "analyze" => Self::Analyze,
            "critique" => Self::Critique,
            "decide" => Self::Decide,
            "work" => Self::Work,
            "review" => Self::Review,
            "replan" => Self::Replan,
            _ => Self::Deliver,
        }
    }

    /// Steps only the lead takes; they never count against the member budget.
    fn is_lead_step(self) -> bool {
        matches!(self, Self::Decide | Self::Replan | Self::Deliver)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReviewState {
    None,
    Pending,
    Passed,
    Failed,
}

impl ReviewState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Pending => "pending",
            Self::Passed => "passed",
            Self::Failed => "failed",
        }
    }

    fn parse(raw: &str) -> Self {
        match raw {
            "pending" => Self::Pending,
            "passed" => Self::Passed,
            "failed" => Self::Failed,
            _ => Self::None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WakeState {
    Pending,
    Done,
    Skipped,
    Failed,
}

impl WakeState {
    fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Done => "done",
            Self::Skipped => "skipped",
            Self::Failed => "failed",
        }
    }

    fn parse(raw: &str) -> Self {
        match raw {
            "pending" => Self::Pending,
            "done" => Self::Done,
            "skipped" => Self::Skipped,
            _ => Self::Failed,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Room {
    pub id: String,
    pub title: String,
    pub lead: String,
    pub requester: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub requester_message_id: Option<String>,
    pub brief: String,
    pub done_criteria: String,
    pub phase: Phase,
    pub round: i64,
    pub outcome: Outcome,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub decision: Option<String>,
    #[serde(skip)]
    nudges: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mission_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub root_chat_conversation_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub root_run_id: Option<String>,
    pub phase_started_at: String,
    pub created_at: String,
    pub updated_at: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub closed_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Member {
    pub bot_id: String,
    pub role: String,
    #[serde(skip)]
    seen_seq: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Post {
    pub id: String,
    pub seq: i64,
    pub author: String,
    pub kind: PostKind,
    pub round: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub task_id: Option<String>,
    pub body: String,
    pub created_at: String,
}

/// A board task the room created, with the room's facts about it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RoomTask {
    #[serde(flatten)]
    pub task: BotTask,
    pub key: String,
    pub depends_on: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reviewer: Option<String>,
    pub review_state: ReviewState,
    pub review_rounds: i64,
    #[serde(skip)]
    blocked_notified: bool,
}

/// A room with its members, tasks and posts, as the app and the `status` action show it.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RoomView {
    #[serde(flatten)]
    pub room: Room,
    pub members: Vec<Member>,
    pub tasks: Vec<RoomTask>,
    pub posts: Vec<Post>,
}

/// One inbox wake a room sent.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Wake {
    message_id: String,
    room_id: String,
    bot_id: String,
    purpose: Purpose,
    round: i64,
    task_id: Option<String>,
    state: WakeState,
}

fn now() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

/// `text` cut to at most `max` characters, marked when cut.
fn clip(text: &str, max: usize) -> String {
    let text = text.trim();
    if text.chars().count() <= max {
        return text.to_owned();
    }
    let mut out: String = text.chars().take(max).collect();
    out.push_str(" […]");
    out
}

#[cfg(test)]
#[path = "team_room_tests.rs"]
mod tests;
