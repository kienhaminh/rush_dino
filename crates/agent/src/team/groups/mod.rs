//! Persistent group conversations between the operator and bots, who split the work themselves.

pub(crate) mod hearing;
pub(crate) mod parts;
pub(crate) mod rounds;
mod store;
pub mod wakes;

use crate::agent_message_store::AgentMessageStore;
use rushdino_common::{chat_prompt, Result};
use serde::{Deserialize, Serialize};
use sqlx::{Row, SqliteConnection};
use std::sync::Arc;

pub use parts::working_areas;
pub use wakes::{is_group_sender, turn_input};

#[derive(Debug, Clone, Default, Deserialize, schemars::JsonSchema)]
#[serde(default, rename_all = "camelCase")]
pub struct CreateGroup {
    pub title: String,
    pub lead: String,
    pub members: Vec<String>,
    #[serde(alias = "space_id")]
    pub space_id: Option<String>,
}
#[derive(Debug, Clone, Default, Deserialize, schemars::JsonSchema)]
#[serde(default, rename_all = "camelCase")]
pub struct UpdateGroup {
    pub title: Option<String>,
    pub lead: Option<String>,
    pub add: Vec<String>,
    pub remove: Vec<String>,
    #[serde(alias = "space_id")]
    pub space_id: Option<String>,
}
#[derive(Debug, Clone, Default, Deserialize, schemars::JsonSchema)]
#[serde(default, rename_all = "camelCase")]
pub struct PostMessage {
    pub body: String,
    #[serde(alias = "parent_id")]
    pub parent_id: Option<String>,
    pub silent: bool,
    #[serde(alias = "request_id")]
    pub request_id: Option<String>,
}
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Member {
    pub id: String,
    pub slug: String,
    pub display_name: String,
}
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Group {
    pub id: String,
    pub title: String,
    pub lead: String,
    pub space_id: Option<String>,
    pub created_at: String,
    pub updated_at: String,
    pub members: Vec<Member>,
}
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Delivery {
    pub bot_id: String,
    pub state: String,
    pub error: Option<String>,
}
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GroupMessage {
    pub id: String,
    pub group_id: String,
    pub seq: i64,
    pub author: String,
    pub body: String,
    pub parent_id: Option<String>,
    pub silent: bool,
    pub created_at: String,
    pub deliveries: Vec<Delivery>,
}
/// A part of the work and who holds it.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GroupPart {
    pub id: String,
    pub title: String,
    pub status: String,
    pub owner: Option<String>,
    /// Titles of the parts it waits for.
    pub after: Vec<String>,
}
/// A bot with a turn queued or running.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GroupTurn {
    pub bot_id: String,
    /// `pending`, `processing`, or `retrying`: it failed, and starts again shortly.
    pub state: String,
    /// The part this turn works on.
    pub task_id: Option<String>,
}
/// Where the newest message's work stands.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GroupRound {
    pub id: String,
    /// `open`, `pausing`, `paused` (out of turns, asks the operator), `stopped` or `done`.
    pub state: String,
    /// The group is still choosing who speaks.
    pub listening: bool,
    pub parts: Vec<GroupPart>,
    pub working: Vec<GroupTurn>,
}
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GroupView {
    pub group: Group,
    pub messages: Vec<GroupMessage>,
    pub has_more: bool,
    pub round: Option<GroupRound>,
}

/// The mission of a file's chat, so its turns work on that file. Other groups have none.
pub(crate) async fn mission(conn: &mut SqliteConnection, group: &str) -> Result<Option<String>> {
    Ok(
        sqlx::query_scalar("SELECT mission_id FROM space_files WHERE group_id=?")
            .bind(group)
            .fetch_optional(conn)
            .await?,
    )
}

/// What a file's chat is about, for its turns.
async fn file_card(conn: &mut SqliteConnection, group: &str) -> Result<Option<String>> {
    Ok(sqlx::query(
        "SELECT f.path,s.name,s.id FROM space_files f JOIN spaces s ON s.id=f.space_id WHERE f.group_id=?",
    )
    .bind(group)
    .fetch_optional(conn)
    .await?
    .map(|row| {
        format!(
            chat_prompt!(group.file),
            path = row.get::<String, _>("path"),
            space = row.get::<String, _>("name"),
            id = row.get::<String, _>("id"),
        )
    }))
}

#[derive(Clone)]
pub struct Groups {
    pub(super) messages: Arc<AgentMessageStore>,
}
impl Groups {
    pub fn new(messages: Arc<AgentMessageStore>) -> Self {
        Self { messages }
    }
    pub fn pool(&self) -> &Arc<sqlx::SqlitePool> {
        self.messages.pool()
    }

    pub async fn list(&self, actor: &str) -> Result<Vec<Group>> {
        store::list(self, actor).await
    }
    pub async fn get(
        &self,
        actor: &str,
        id: &str,
        before: Option<i64>,
        limit: i64,
    ) -> Result<GroupView> {
        store::get(self, actor, id, before, limit).await
    }
    pub async fn create(&self, actor: &str, req: CreateGroup) -> Result<Group> {
        store::create(self, actor, req).await
    }
    pub async fn update(&self, actor: &str, id: &str, req: UpdateGroup) -> Result<Group> {
        store::update(self, actor, id, req).await
    }
    pub async fn post(&self, actor: &str, id: &str, req: PostMessage) -> Result<GroupMessage> {
        store::post(self, actor, id, req, false).await
    }
    /// A message a member posts while its turn in the group goes on: it wakes only whom it
    /// names, or the teammate it replies to.
    pub(crate) async fn say(
        &self,
        actor: &str,
        id: &str,
        req: PostMessage,
    ) -> Result<GroupMessage> {
        store::post(self, actor, id, req, true).await
    }
    /// Stops every bot in the group. Returns the runs to abort.
    pub async fn stop(&self, id: &str) -> Result<Vec<String>> {
        rounds::stop(&self.messages, id).await
    }
    /// The chat of a file, made on first use with every bot in it.
    pub async fn for_file(&self, file_id: &str) -> Result<String> {
        store::for_file(self, file_id).await
    }
}

#[cfg(test)]
mod store_tests;
