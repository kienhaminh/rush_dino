//! Persistent group conversations between the operator and bots.

mod mentions;
mod store;
pub mod wakes;

use crate::agent_message_store::AgentMessageStore;
use rushdino_common::{chat_prompt, Result};
use serde::{Deserialize, Serialize};
use sqlx::{Row, SqliteConnection};
use std::sync::Arc;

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
/// A bot with a turn queued or running.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GroupTurn {
    pub bot_id: String,
    /// `pending` or `processing`.
    pub state: String,
}
/// Live group activity summary (wire-compatible with older Desktop clients).
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GroupRound {
    pub id: String,
    pub state: String,
    pub listening: bool,
    pub parts: Vec<serde_json::Value>,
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
        store::post(self, actor, id, req, None).await
    }
    pub(crate) async fn post_from_turn(
        &self,
        actor: &str,
        id: &str,
        req: PostMessage,
        origin: PostOrigin<'_>,
    ) -> Result<GroupMessage> {
        store::post(self, actor, id, req, Some(origin)).await
    }
    /// Stops every bot in the group. Returns the runs to abort.
    pub async fn stop(&self, id: &str) -> Result<Vec<String>> {
        wakes::stop(&self.messages, id).await
    }
    /// The chat of a file, made on first use with every bot in it.
    pub async fn for_file(&self, file_id: &str) -> Result<String> {
        store::for_file(self, file_id).await
    }
}

#[cfg(test)]
mod store_tests;

pub(crate) enum PostOrigin<'a> {
    GroupRun(&'a str),
    Request(&'a str),
    Task(&'a str),
}

/// Only an operator post in this exact group can confer task authority.
pub async fn task_source(
    pool: &sqlx::SqlitePool,
    run_id: &str,
) -> Result<Option<(String, String, bool)>> {
    Ok(sqlx::query_as("SELECT w.group_id,p.id,EXISTS(SELECT 1 FROM group_mention_grants g
        WHERE g.mention_chain_id=w.root_operator_id AND g.source_message_id=p.id AND g.bot_id=w.bot_id AND g.coordinator=1)
        FROM active_group_wakes w JOIN group_messages p ON p.group_id=w.group_id AND p.id=w.root_operator_id
        WHERE w.run_id=? AND p.author='operator' AND w.group_message_id=p.id").bind(run_id).fetch_optional(pool).await?)
}

pub async fn deliver_task(
    pool: &sqlx::SqlitePool,
    group: &str,
    bot: &str,
    source: &str,
    delivery_id: &str,
    text: &str,
) -> Result<()> {
    let groups = Groups::new(Arc::new(AgentMessageStore::new(Arc::new(pool.clone()))));
    groups
        .post_from_turn(
            bot,
            group,
            PostMessage {
                body: text.into(),
                parent_id: Some(source.into()),
                silent: true,
                request_id: Some(format!("task:{delivery_id}")),
            },
            PostOrigin::Task(delivery_id),
        )
        .await?;
    Ok(())
}
