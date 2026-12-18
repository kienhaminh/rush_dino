use super::{
    wakes, CreateGroup, Delivery, Group, GroupMessage, GroupView, Groups, Member, PostMessage,
    UpdateGroup,
};
use rushdino_common::{AppError, Result};
use sqlx::{Row, SqliteConnection};
use uuid::Uuid;

fn invalid(s: impl Into<String>) -> AppError {
    AppError::Validation(s.into())
}
fn now() -> String {
    chrono::Utc::now().to_rfc3339()
}
fn id() -> String {
    Uuid::new_v4().to_string()
}
fn title(s: &str) -> Result<&str> {
    let s = s.trim();
    if s.is_empty() || s.chars().count() > 200 {
        return Err(invalid("title must contain 1 to 200 characters"));
    }
    Ok(s)
}
async fn bot(conn: &mut SqliteConnection, selector: &str) -> Result<String> {
    sqlx::query_scalar::<_, String>(
        "SELECT id FROM bots WHERE id = ?1 OR slug = ?1 COLLATE NOCASE LIMIT 1",
    )
    .bind(selector)
    .fetch_optional(conn)
    .await?
    .ok_or_else(|| AppError::NotFound(format!("bot {selector}")))
}
async fn space(conn: &mut SqliteConnection, value: Option<&str>) -> Result<Option<String>> {
    let Some(value) = value.map(str::trim).filter(|v| !v.is_empty()) else {
        return Ok(None);
    };
    let exists: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM spaces WHERE id = ?1)")
        .bind(value)
        .fetch_one(conn)
        .await?;
    if !exists {
        return Err(AppError::NotFound(format!("space {value}")));
    }
    Ok(Some(value.to_owned()))
}
// The desktop refreshes the sidebar regularly. Read all visible rosters in one snapshot.
async fn rosters(conn: &mut SqliteConnection, actor: &str, id: Option<&str>) -> Result<Vec<Group>> {
    let rows=sqlx::query(
        "SELECT g.id,g.title,g.lead,g.space_id,g.created_at,g.updated_at,b.id AS bot_id,b.slug,b.display_name
         FROM group_chats g JOIN group_members m ON m.group_id=g.id JOIN bots b ON b.id=m.bot_id
         WHERE (?1 IS NULL OR g.id=?1) AND (?2='operator' OR EXISTS (
             SELECT 1 FROM group_members own WHERE own.group_id=g.id AND own.bot_id=?2))
         ORDER BY g.updated_at DESC,g.id,b.slug,b.id")
         .bind(id).bind(actor).fetch_all(conn).await?;
    let mut groups: Vec<Group> = Vec::new();
    for row in rows {
        let id: &str = row.get("id");
        if groups.last().is_none_or(|g| g.id != id) {
            groups.push(Group {
                id: id.to_owned(),
                title: row.get("title"),
                lead: row.get("lead"),
                space_id: row.get("space_id"),
                created_at: row.get("created_at"),
                updated_at: row.get("updated_at"),
                members: Vec::new(),
            });
        }
        if let Some(g) = groups.last_mut() {
            g.members.push(Member {
                id: row.get("bot_id"),
                slug: row.get("slug"),
                display_name: row.get("display_name"),
            });
        }
    }
    Ok(groups)
}

async fn group(conn: &mut SqliteConnection, id: &str) -> Result<Group> {
    rosters(conn, "operator", Some(id))
        .await?
        .pop()
        .ok_or_else(|| AppError::NotFound(format!("group {id}")))
}
fn can_read(group: &Group, actor: &str) -> Result<()> {
    if actor == "operator" || group.members.iter().any(|m| m.id == actor) {
        Ok(())
    } else {
        Err(AppError::forbidden(
            "group_forbidden",
            "group membership required",
        ))
    }
}
fn can_manage(group: &Group, actor: &str) -> Result<()> {
    if actor == "operator" || actor == group.lead {
        Ok(())
    } else {
        Err(AppError::forbidden(
            "group_forbidden",
            "only the operator or group lead may manage the group",
        ))
    }
}
async fn message(
    conn: &mut SqliteConnection,
    row: sqlx::sqlite::SqliteRow,
) -> Result<GroupMessage> {
    let id: String = row.get("id");
    let deliveries = sqlx::query("SELECT w.bot_id,a.state,a.failure_reason FROM group_wakes w JOIN agent_messages a ON a.id=w.message_id WHERE w.group_message_id=?1 ORDER BY w.bot_id").bind(&id).fetch_all(conn).await?.into_iter().map(|r| Delivery { bot_id:r.get("bot_id"),state:r.get("state"),error:r.get("failure_reason") }).collect();
    Ok(GroupMessage {
        id,
        group_id: row.get("group_id"),
        seq: row.get("seq"),
        author: row.get("author"),
        body: row.get("body"),
        parent_id: row.get("parent_id"),
        silent: row.get("silent"),
        created_at: row.get("created_at"),
        deliveries,
    })
}
const MESSAGE_COLUMNS: &str = "id,group_id,seq,author,body,parent_id,silent,created_at";

pub(super) async fn list(this: &Groups, actor: &str) -> Result<Vec<Group>> {
    let mut conn = this.messages.pool().acquire().await?;
    rosters(&mut conn, actor, None).await
}
pub(super) async fn get(
    this: &Groups,
    actor: &str,
    id: &str,
    before: Option<i64>,
    limit: i64,
) -> Result<GroupView> {
    // Check membership and read messages from the same SQLite snapshot.
    let mut conn = this.messages.pool().begin().await?;
    let group = group(&mut conn, id).await?;
    can_read(&group, actor)?;
    let limit = limit.clamp(1, 100);
    let rows = sqlx::query(&format!("SELECT {MESSAGE_COLUMNS} FROM group_messages WHERE group_id=?1 AND (?2 IS NULL OR seq<?2) ORDER BY seq DESC LIMIT ?3")).bind(id).bind(before).bind(limit+1).fetch_all(&mut *conn).await?;
    let has_more = rows.len() > limit as usize;
    let mut messages: Vec<GroupMessage> = rows
        .into_iter()
        .take(limit as usize)
        .map(|row| GroupMessage {
            id: row.get("id"),
            group_id: row.get("group_id"),
            seq: row.get("seq"),
            author: row.get("author"),
            body: row.get("body"),
            parent_id: row.get("parent_id"),
            silent: row.get("silent"),
            created_at: row.get("created_at"),
            deliveries: Vec::new(),
        })
        .collect();
    if let (Some(newest), Some(oldest)) = (messages.first(), messages.last()) {
        let deliveries = sqlx::query("SELECT w.group_message_id,w.bot_id,a.state,a.failure_reason FROM group_wakes w JOIN group_messages m ON m.id=w.group_message_id JOIN agent_messages a ON a.id=w.message_id WHERE m.group_id=?1 AND m.seq BETWEEN ?2 AND ?3 ORDER BY w.bot_id")
            .bind(id).bind(oldest.seq).bind(newest.seq).fetch_all(&mut *conn).await?;
        let mut by_post: std::collections::HashMap<String, Vec<Delivery>> =
            std::collections::HashMap::new();
        for row in deliveries {
            by_post
                .entry(row.get("group_message_id"))
                .or_default()
                .push(Delivery {
                    bot_id: row.get("bot_id"),
                    state: row.get("state"),
                    error: row.get("failure_reason"),
                });
        }
        for post in &mut messages {
            post.deliveries = by_post.remove(&post.id).unwrap_or_default();
        }
    }
    conn.commit().await?;
    messages.reverse();
    Ok(GroupView {
        group,
        messages,
        has_more,
    })
}
pub(super) async fn create(this: &Groups, actor: &str, req: CreateGroup) -> Result<Group> {
    let title = title(&req.title)?;
    let mut tx = this.messages.pool().begin_with("BEGIN IMMEDIATE").await?;
    let lead = bot(
        &mut tx,
        if req.lead.trim().is_empty() {
            "main"
        } else {
            req.lead.trim()
        },
    )
    .await?;
    let space = space(&mut tx, req.space_id.as_deref()).await?;
    let mut members = vec![lead.clone()];
    if actor != "operator" {
        members.push(bot(&mut tx, actor).await?);
    }
    for selector in req.members {
        members.push(bot(&mut tx, &selector).await?);
    }
    members.sort();
    members.dedup();
    let id = id();
    let now = now();
    sqlx::query("INSERT INTO group_chats(id,title,lead,space_id,created_at,updated_at) VALUES(?1,?2,?3,?4,?5,?5)").bind(&id).bind(title).bind(lead).bind(space).bind(&now).execute(&mut *tx).await?;
    for member in members {
        sqlx::query("INSERT INTO group_members(group_id,bot_id) VALUES(?1,?2)")
            .bind(&id)
            .bind(member)
            .execute(&mut *tx)
            .await?;
    }
    let result = group(&mut tx, &id).await?;
    tx.commit().await?;
    Ok(result)
}
pub(super) async fn update(
    this: &Groups,
    actor: &str,
    id: &str,
    req: UpdateGroup,
) -> Result<Group> {
    let mut tx = this.messages.pool().begin_with("BEGIN IMMEDIATE").await?;
    let old = group(&mut tx, id).await?;
    can_manage(&old, actor)?;
    let new_title = match req.title.as_deref() {
        Some(s) => title(s)?.to_owned(),
        None => old.title,
    };
    let new_lead = match req.lead {
        Some(s) => bot(&mut tx, &s).await?,
        None => old.lead,
    };
    let new_space = match req.space_id {
        Some(s) => space(&mut tx, Some(&s)).await?,
        None => old.space_id,
    };
    for selector in req.add {
        let b = bot(&mut tx, &selector).await?;
        sqlx::query("INSERT OR IGNORE INTO group_members(group_id,bot_id) VALUES(?1,?2)")
            .bind(id)
            .bind(b)
            .execute(&mut *tx)
            .await?;
    }
    sqlx::query("INSERT OR IGNORE INTO group_members(group_id,bot_id) VALUES(?1,?2)")
        .bind(id)
        .bind(&new_lead)
        .execute(&mut *tx)
        .await?;
    for selector in req.remove {
        let b = bot(&mut tx, &selector).await?;
        if b == new_lead {
            return Err(invalid("cannot remove the group lead"));
        }
        sqlx::query("UPDATE group_wakes SET cancelled=1 WHERE group_id=?1 AND bot_id=?2")
            .bind(id)
            .bind(&b)
            .execute(&mut *tx)
            .await?;
        sqlx::query("UPDATE agent_messages SET state='failed', failure_reason='removed from group' WHERE state IN ('pending','processing') AND id IN (SELECT message_id FROM group_wakes WHERE group_id=?1 AND bot_id=?2)").bind(id).bind(&b).execute(&mut *tx).await?;
        sqlx::query("DELETE FROM group_members WHERE group_id=?1 AND bot_id=?2")
            .bind(id)
            .bind(b)
            .execute(&mut *tx)
            .await?;
    }
    sqlx::query("UPDATE group_chats SET title=?2,lead=?3,space_id=?4,updated_at=?5 WHERE id=?1")
        .bind(id)
        .bind(new_title)
        .bind(new_lead)
        .bind(new_space)
        .bind(now())
        .execute(&mut *tx)
        .await?;
    let result = group(&mut tx, id).await?;
    tx.commit().await?;
    Ok(result)
}
pub(super) async fn post(
    this: &Groups,
    actor: &str,
    id: &str,
    req: PostMessage,
) -> Result<GroupMessage> {
    let body = req.body.trim();
    if body.is_empty() || body.chars().count() > 32_000 {
        return Err(invalid("message must contain 1 to 32000 characters"));
    }
    let silent = req.silent;
    let request_id = req
        .request_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let mut tx = this.messages.pool().begin_with("BEGIN IMMEDIATE").await?;
    let g = group(&mut tx, id).await?;
    can_read(&g, actor)?;
    if let Some(request_id) = request_id {
        if let Some(row) = sqlx::query(&format!("SELECT {MESSAGE_COLUMNS} FROM group_messages WHERE group_id=?1 AND author=?2 AND request_id=?3")).bind(id).bind(actor).bind(request_id).fetch_optional(&mut *tx).await? {
            let previous_body: &str = row.get("body");
            let previous_parent: Option<String> = row.get("parent_id");
            let previous_silent: bool = row.get("silent");
            if previous_body != body || previous_parent != req.parent_id || previous_silent != silent {
                return Err(AppError::Conflict("request ID was already used for a different message".into()));
            }
            let result = message(&mut tx,row).await?; tx.commit().await?; return Ok(result);
        }
    }
    if let Some(parent) = &req.parent_id {
        let exists: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM group_messages WHERE id=?1 AND group_id=?2)",
        )
        .bind(parent)
        .bind(id)
        .fetch_one(&mut *tx)
        .await?;
        if !exists {
            return Err(invalid("parent message does not belong to this group"));
        }
    }
    let targets = if silent {
        Vec::new()
    } else {
        wakes::recipients(&mut tx, id, body, actor, req.parent_id.as_deref()).await?
    };
    let post = self::id();
    let now = now();
    let root = (!silent).then_some(post.as_str());
    sqlx::query("INSERT INTO group_messages(id,group_id,seq,author,body,parent_id,root_operator_id,request_id,silent,created_at) SELECT ?1,?2,COALESCE(MAX(seq),0)+1,?3,?4,?5,?6,?7,?8,?9 FROM group_messages WHERE group_id=?2")
        .bind(&post).bind(id).bind(actor).bind(body).bind(&req.parent_id).bind(root).bind(request_id).bind(silent).bind(&now).execute(&mut *tx).await?;
    let extractor = rushdino_context::AnchorExtractor::default();
    rushdino_context::sync_group_message_in(
        &mut tx,
        &rushdino_context::GroupMessageGraphRecord {
            id: post.clone(),
            group_id: id.to_owned(),
            author: actor.to_owned(),
            body: body.to_owned(),
            parent_id: req.parent_id.clone(),
            created_at: now.clone(),
        },
        &extractor,
    )
    .await?;
    if !targets.is_empty() {
        wakes::enqueue(&mut tx, id, &post, &post, &targets).await?;
    }
    sqlx::query("UPDATE group_chats SET updated_at=?2 WHERE id=?1")
        .bind(id)
        .bind(now)
        .execute(&mut *tx)
        .await?;
    let row = sqlx::query(&format!(
        "SELECT {MESSAGE_COLUMNS} FROM group_messages WHERE id=?1"
    ))
    .bind(&post)
    .fetch_one(&mut *tx)
    .await?;
    let result = message(&mut tx, row).await?;
    tx.commit().await?;
    if !targets.is_empty() {
        this.messages.notify_pending();
    }
    Ok(result)
}
