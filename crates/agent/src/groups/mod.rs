//! Persistent group conversations between the operator and bots.

mod store;
pub mod wakes;

use crate::agent_message_store::AgentMessageStore;
use rushdino_common::Result;
use serde::{Deserialize, Serialize};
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
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GroupView {
    pub group: Group,
    pub messages: Vec<GroupMessage>,
    pub has_more: bool,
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
        store::post(self, actor, id, req).await
    }
}

#[cfg(test)]
mod store_tests;
