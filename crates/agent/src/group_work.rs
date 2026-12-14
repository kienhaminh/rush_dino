//! Group membership and shared Kanban work.
use crate::groups::Groups;
use rushdino_common::{AppError, Result};
use serde_json::{json, Value};
use sqlx::{Row, SqliteConnection, SqlitePool};

pub(crate) async fn check_task_members(
    conn: &mut SqliteConnection,
    group: &str,
    creator: &str,
    assigned: Option<&str>,
) -> Result<()> {
    let exists: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM group_chats WHERE id=?)")
        .bind(group)
        .fetch_one(&mut *conn)
        .await?;
    if !exists {
        return Err(AppError::NotFound("Unknown group".into()));
    }
    for actor in std::iter::once(creator)
        .filter(|id| *id != "operator")
        .chain(assigned)
    {
        let member: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM group_members WHERE group_id=? AND bot_id=?)",
        )
        .bind(group)
        .bind(actor)
        .fetch_one(&mut *conn)
        .await?;
        if !member {
            return Err(AppError::forbidden(
                "group_task_member",
                "Only group members can create or receive group tasks",
            ));
        }
    }
    Ok(())
}

impl Groups {
    /// Shared by desktop and group_chat. Authorize history access before loading linked work.
    pub async fn detail(
        &self,
        actor: &str,
        id: &str,
        before: Option<i64>,
        limit: i64,
    ) -> Result<Value> {
        let chat = self.get(actor, id, before, limit).await?;
        let tasks = sqlx::query(
            "SELECT id,title,status,assigned_agent FROM bot_tasks WHERE origin_group_id=?1
             ORDER BY updated_at DESC, id LIMIT 200")
            .bind(id).fetch_all(self.pool().as_ref()).await?
            .into_iter().map(|r|json!({"id":r.get::<String,_>("id"),"title":r.get::<String,_>("title"),
                "status":r.get::<String,_>("status"),"assignedAgent":r.get::<Option<String>,_>("assigned_agent")})).collect::<Vec<_>>();
        let mut result = json!(chat);
        result["tasks"] = Value::Array(tasks);
        Ok(result)
    }
}

/// The delivery, current assignee and membership must all still agree.
pub(crate) async fn active_group_card(
    pool: &SqlitePool,
    bot: &str,
    receipt: &str,
) -> Result<Option<(String, String)>> {
    Ok(sqlx::query_as(
        "SELECT t.origin_group_id,t.id FROM agent_messages a
         JOIN bot_tasks t ON t.last_message_id=a.id AND t.assigned_agent=a.to_agent
         JOIN group_members m ON m.group_id=t.origin_group_id AND m.bot_id=t.assigned_agent
         WHERE a.id=? AND a.to_agent=? AND a.state='processing' AND a.loop_id IS NULL
           AND t.status='in_progress'",
    )
    .bind(receipt)
    .bind(bot)
    .fetch_optional(pool)
    .await?)
}

pub(crate) async fn attach_discussion(
    pool: &SqlitePool,
    message: &crate::agent_message_store::AgentMessage,
    prompt: &mut String,
) -> Result<bool> {
    if message.loop_id.is_some() || message.reply_to_message_id.is_some() {
        return Ok(false);
    }
    let Some((group, _)) = active_group_card(pool, &message.to_agent, &message.id).await? else {
        return Ok(false);
    };
    let peers: Vec<String> = sqlx::query_scalar(
        "SELECT '@' || b.slug FROM group_members m JOIN bots b ON b.id=m.bot_id
         WHERE m.group_id=? AND m.bot_id<>? ORDER BY b.slug",
    )
    .bind(group)
    .bind(&message.to_agent)
    .fetch_all(pool)
    .await?;
    if !peers.is_empty() {
        prompt.push_str(&format!(
            "\n\nThis card belongs to a group with {}. To consult teammates before completing the card, use group_chat (get to read the group, send_message to share context or ask for input, optionally targeting @slug). Ask only if useful. Keep private context out of the group.",
            peers.join(", ")
        ));
    }
    prompt.push_str("\nFor this card use group_chat complete_task with status and a one-line result in body. Omit group_id for all group_chat calls on this card.");
    Ok(true)
}
