//! Stored channels, seats, participants and messages.

use std::collections::{HashMap, HashSet};

use chrono::Utc;
use serde::Serialize;
use sqlx::{Row, SqlitePool};
use uuid::Uuid;

use rushdino_agent::channel_turn::ChannelTools;
use rushdino_common::{AppError, Result};

use super::{platform::ChannelPlatformRegistry, InboundMessage};

pub const CHANNEL_STATES: [&str; 4] = ["pending", "active", "paused", "blocked"];
pub const SEAT_ROLES: [&str; 3] = ["lead", "member", "observer"];
pub const PARTICIPANT_ROLES: [&str; 3] = ["staff", "customer", "blocked"];

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChannelView {
    pub id: String,
    pub platform: String,
    pub external_chat_id: String,
    pub external_thread_id: String,
    pub kind: String,
    pub title: String,
    pub state: String,
    pub notes: String,
    pub conversation_id: String,
    pub created_at: String,
    pub updated_at: String,
    pub seats: Vec<ChannelSeatView>,
    pub last_message_at: Option<String>,
    pub message_count: i64,
    /// The lead's one-line headline, untrusted outside text; empty until the lead writes one.
    pub headline: String,
    /// The lead's short summary, untrusted outside text; empty until the lead writes one.
    pub summary: String,
    pub summary_updated_at: Option<String>,
    /// Incoming messages kept without a turn (docs/features/channels.md#review).
    pub held_count: i64,
    /// What the bots may use in this chat's turns: `restricted` (the default) or `full`.
    pub tools: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChannelSeatView {
    pub bot_id: String,
    pub bot_name: String,
    pub role: String,
    pub account_username: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChannelMessageView {
    pub id: String,
    pub direction: String,
    pub sender_user_id: Option<String>,
    pub sender_name: Option<String>,
    pub sender_role: Option<String>,
    pub bot_id: Option<String>,
    pub text: String,
    pub state: String,
    pub error: Option<String>,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ParticipantView {
    pub platform: String,
    pub platform_user_id: String,
    pub display_name: String,
    pub username: Option<String>,
    pub role: String,
}

/// The parts of a channel the operator may change.
#[derive(Debug, Clone, Default)]
pub struct ChannelUpdate {
    pub state: Option<String>,
    pub notes: Option<String>,
    pub tools: Option<String>,
}

pub(super) struct ChannelRow {
    pub id: String,
    pub platform: String,
    pub kind: String,
    pub title: String,
    pub state: String,
    pub notes: String,
}

/// A seated bot with its account on the channel's platform.
#[derive(Debug, Clone)]
pub(super) struct SeatAccount {
    pub bot_id: String,
    pub bot_name: String,
    pub role: String,
    pub username: Option<String>,
}

pub(super) async fn upsert_channel(
    pool: &SqlitePool,
    inbound: &InboundMessage,
) -> Result<ChannelRow> {
    let id = Uuid::new_v4().to_string();
    let now = Utc::now().to_rfc3339();
    sqlx::query(
        "INSERT OR IGNORE INTO channels \
         (id, platform, external_chat_id, external_thread_id, kind, title, state, conversation_id, created_at, updated_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, 'pending', ?7, ?8, ?8)",
    )
    .bind(&id)
    .bind(inbound.platform)
    .bind(&inbound.chat_id)
    .bind(&inbound.thread_id)
    .bind(inbound.kind.as_str())
    .bind(&inbound.title)
    .bind(rushdino_agent::channel_turn::channel_conversation_id(&id))
    .bind(&now)
    .execute(pool)
    .await?;
    if !inbound.title.trim().is_empty() {
        sqlx::query(
            "UPDATE channels SET title = ?4, updated_at = ?5 \
             WHERE platform = ?1 AND external_chat_id = ?2 AND external_thread_id = ?3 AND title <> ?4",
        )
        .bind(inbound.platform)
        .bind(&inbound.chat_id)
        .bind(&inbound.thread_id)
        .bind(&inbound.title)
        .bind(&now)
        .execute(pool)
        .await?;
    }
    let row = sqlx::query(
        "SELECT id, platform, kind, title, state, notes FROM channels \
         WHERE platform = ?1 AND external_chat_id = ?2 AND external_thread_id = ?3",
    )
    .bind(inbound.platform)
    .bind(&inbound.chat_id)
    .bind(&inbound.thread_id)
    .fetch_one(pool)
    .await?;
    Ok(ChannelRow {
        id: row.get("id"),
        platform: row.get("platform"),
        kind: row.get("kind"),
        title: row.get("title"),
        state: row.get("state"),
        notes: row.get("notes"),
    })
}

/// Seats `bot_id`: as the lead when the channel has none, else as a member.
pub(super) async fn ensure_seat(pool: &SqlitePool, channel_id: &str, bot_id: &str) -> Result<()> {
    for role in ["lead", "member"] {
        let inserted = sqlx::query(
            "INSERT OR IGNORE INTO channel_seats (channel_id, bot_id, role) \
             SELECT ?1, ?2, ?3 WHERE ?3 = 'member' \
                OR NOT EXISTS (SELECT 1 FROM channel_seats WHERE channel_id = ?1 AND role = 'lead')",
        )
        .bind(channel_id)
        .bind(bot_id)
        .bind(role)
        .execute(pool)
        .await?
        .rows_affected();
        let seated: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM channel_seats WHERE channel_id = ?1 AND bot_id = ?2)",
        )
        .bind(channel_id)
        .bind(bot_id)
        .fetch_one(pool)
        .await?;
        if inserted > 0 || seated {
            return Ok(());
        }
    }
    Ok(())
}

/// Records the sender and returns the role the operator gave them.
pub(super) async fn upsert_participant(
    pool: &SqlitePool,
    inbound: &InboundMessage,
) -> Result<String> {
    sqlx::query(
        "INSERT INTO channel_participants (platform, platform_user_id, display_name, username, role, updated_at) \
         VALUES (?1, ?2, ?3, ?4, 'customer', ?5) \
         ON CONFLICT(platform, platform_user_id) DO UPDATE SET \
            display_name = excluded.display_name, username = excluded.username, updated_at = excluded.updated_at",
    )
    .bind(inbound.platform)
    .bind(&inbound.sender_user_id)
    .bind(&inbound.sender_name)
    .bind(&inbound.sender_username)
    .bind(Utc::now().to_rfc3339())
    .execute(pool)
    .await?;
    Ok(sqlx::query_scalar(
        "SELECT role FROM channel_participants WHERE platform = ?1 AND platform_user_id = ?2",
    )
    .bind(inbound.platform)
    .bind(&inbound.sender_user_id)
    .fetch_one(pool)
    .await?)
}

pub(super) async fn insert_inbound(
    pool: &SqlitePool,
    channel_id: &str,
    platform_message_id: &str,
    sender_user_id: &str,
    sender_name: &str,
    reply_to_platform_message_id: Option<&str>,
    text: &str,
) -> Result<Option<String>> {
    let message_row_id = Uuid::new_v4().to_string();
    let now = Utc::now().to_rfc3339();
    let inserted = sqlx::query(
        "INSERT OR IGNORE INTO channel_messages \
         (id, channel_id, direction, platform_message_id, sender_user_id, sender_name, \
          reply_to_platform_message_id, text, state, created_at, updated_at) \
         VALUES (?1, ?2, 'in', ?3, ?4, ?5, ?6, ?7, 'received', ?8, ?8)",
    )
    .bind(&message_row_id)
    .bind(channel_id)
    .bind(platform_message_id)
    .bind(sender_user_id)
    .bind(sender_name)
    .bind(reply_to_platform_message_id)
    .bind(text)
    .bind(&now)
    .execute(pool)
    .await?
    .rows_affected();
    Ok((inserted > 0).then_some(message_row_id))
}

pub(crate) async fn insert_outbound(
    pool: &SqlitePool,
    channel_id: &str,
    bot_id: &str,
    text: &str,
    reply_to: Option<&str>,
    source_ref: &str,
    state: &str,
) -> Result<()> {
    let now = Utc::now().to_rfc3339();
    sqlx::query(
        "INSERT OR IGNORE INTO channel_messages \
         (id, channel_id, direction, bot_id, reply_to_platform_message_id, text, state, source_ref, created_at, updated_at) \
         VALUES (?1, ?2, 'out', ?3, ?4, ?5, ?6, ?7, ?8, ?8)",
    )
    .bind(Uuid::new_v4().to_string())
    .bind(channel_id)
    .bind(bot_id)
    .bind(reply_to)
    .bind(text.trim())
    .bind(state)
    .bind(source_ref)
    .bind(&now)
    .execute(pool)
    .await?;
    Ok(())
}

pub(super) async fn mark_inbound(
    pool: &SqlitePool,
    id: &str,
    state: &str,
    bot_id: Option<&str>,
    agent_message_id: Option<&str>,
    error: Option<&str>,
) -> Result<()> {
    sqlx::query(
        "UPDATE channel_messages SET state = ?2, bot_id = COALESCE(?3, bot_id), \
         agent_message_id = COALESCE(?4, agent_message_id), error = ?5, updated_at = ?6 WHERE id = ?1",
    )
    .bind(id)
    .bind(state)
    .bind(bot_id)
    .bind(agent_message_id)
    .bind(error)
    .bind(Utc::now().to_rfc3339())
    .execute(pool)
    .await?;
    Ok(())
}

pub(super) async fn seats_with_accounts(
    pool: &SqlitePool,
    platforms: &ChannelPlatformRegistry,
    channel_id: &str,
    platform_id: &str,
) -> Result<Vec<SeatAccount>> {
    let rows = sqlx::query(
        "SELECT s.bot_id, s.role, b.display_name \
         FROM channel_seats s JOIN bots b ON b.id = s.bot_id \
         WHERE s.channel_id = ?1 \
         ORDER BY CASE s.role WHEN 'lead' THEN 0 WHEN 'member' THEN 1 ELSE 2 END, s.created_at",
    )
    .bind(channel_id)
    .fetch_all(pool)
    .await?;
    let bot_ids: Vec<String> = rows.iter().map(|row| row.get("bot_id")).collect();
    let usernames = match platforms.get(platform_id) {
        Some(adapter) => adapter.resolve_bot_usernames(pool, &bot_ids).await?,
        None => HashMap::new(),
    };
    Ok(rows
        .into_iter()
        .map(|row| {
            let bot_id: String = row.get("bot_id");
            let name: String = row.get("display_name");
            let username = usernames.get(&bot_id).cloned();
            SeatAccount {
                bot_name: if name.trim().is_empty() {
                    bot_id.clone()
                } else {
                    name
                },
                bot_id,
                role: row.get("role"),
                username,
            }
        })
        .collect())
}

fn view_from_row(row: &sqlx::sqlite::SqliteRow) -> ChannelView {
    ChannelView {
        id: row.get("id"),
        platform: row.get("platform"),
        external_chat_id: row.get("external_chat_id"),
        external_thread_id: row.get("external_thread_id"),
        kind: row.get("kind"),
        title: row.get("title"),
        state: row.get("state"),
        notes: row.get("notes"),
        conversation_id: row.get("conversation_id"),
        created_at: row.get("created_at"),
        updated_at: row.get("updated_at"),
        seats: Vec::new(),
        last_message_at: row.get("last_message_at"),
        message_count: row.get("message_count"),
        headline: row.get("headline"),
        summary: row.get("summary"),
        summary_updated_at: row.get("summary_updated_at"),
        held_count: row.get("held_count"),
        tools: row.get("tools"),
    }
}

const CHANNEL_SELECT: &str = "SELECT c.*, \
    (SELECT MAX(created_at) FROM channel_messages m WHERE m.channel_id = c.id) AS last_message_at, \
    (SELECT COUNT(*) FROM channel_messages m WHERE m.channel_id = c.id) AS message_count, \
    (SELECT COUNT(*) FROM channel_messages m \
     WHERE m.channel_id = c.id AND m.direction = 'in' AND m.state = 'held') AS held_count \
    FROM channels c";

fn to_seat_views(seats: Vec<SeatAccount>) -> Vec<ChannelSeatView> {
    seats
        .into_iter()
        .map(|seat| ChannelSeatView {
            bot_id: seat.bot_id,
            bot_name: seat.bot_name,
            role: seat.role,
            account_username: seat.username,
        })
        .collect()
}

pub(crate) async fn list_channels(
    pool: &SqlitePool,
    platforms: &ChannelPlatformRegistry,
) -> Result<Vec<ChannelView>> {
    let rows = sqlx::query(&format!(
        "{CHANNEL_SELECT} ORDER BY CASE c.state WHEN 'pending' THEN 0 ELSE 1 END, \
         COALESCE(last_message_at, c.updated_at) DESC"
    ))
    .fetch_all(pool)
    .await?;
    if rows.is_empty() {
        return Ok(Vec::new());
    }

    let mut views: Vec<ChannelView> = rows.iter().map(view_from_row).collect();
    let seat_rows = sqlx::query(
        "SELECT s.channel_id, s.bot_id, s.role, b.display_name \
         FROM channel_seats s JOIN bots b ON b.id = s.bot_id \
         ORDER BY s.channel_id, CASE s.role WHEN 'lead' THEN 0 WHEN 'member' THEN 1 ELSE 2 END, s.created_at",
    )
    .fetch_all(pool)
    .await?;

    let platform_by_channel: HashMap<&str, &str> = views
        .iter()
        .map(|view| (view.id.as_str(), view.platform.as_str()))
        .collect();

    let mut bot_ids_by_platform: HashMap<&str, HashSet<String>> = HashMap::new();
    for row in &seat_rows {
        let channel_id: String = row.get("channel_id");
        if let Some(&platform) = platform_by_channel.get(channel_id.as_str()) {
            bot_ids_by_platform
                .entry(platform)
                .or_default()
                .insert(row.get("bot_id"));
        }
    }

    let mut usernames_by_platform: HashMap<&str, HashMap<String, String>> = HashMap::new();
    for (platform, bot_ids) in bot_ids_by_platform {
        if let Some(adapter) = platforms.get(platform) {
            let ids: Vec<String> = bot_ids.into_iter().collect();
            let resolved = adapter.resolve_bot_usernames(pool, &ids).await?;
            usernames_by_platform.insert(platform, resolved);
        }
    }

    let mut seats_by_channel: HashMap<String, Vec<ChannelSeatView>> = HashMap::new();
    for row in seat_rows {
        let channel_id: String = row.get("channel_id");
        let bot_id: String = row.get("bot_id");
        let name: String = row.get("display_name");
        let account_username = platform_by_channel
            .get(channel_id.as_str())
            .and_then(|platform| usernames_by_platform.get(platform))
            .and_then(|map| map.get(&bot_id))
            .cloned();
        seats_by_channel
            .entry(channel_id)
            .or_default()
            .push(ChannelSeatView {
                bot_name: if name.trim().is_empty() {
                    bot_id.clone()
                } else {
                    name
                },
                bot_id,
                role: row.get("role"),
                account_username,
            });
    }

    for view in &mut views {
        if let Some(seats) = seats_by_channel.remove(&view.id) {
            view.seats = seats;
        }
    }
    Ok(views)
}

pub(crate) async fn get_channel(
    pool: &SqlitePool,
    platforms: &ChannelPlatformRegistry,
    id: &str,
) -> Result<ChannelView> {
    let row = sqlx::query(&format!("{CHANNEL_SELECT} WHERE c.id = ?1"))
        .bind(id)
        .fetch_optional(pool)
        .await?
        .ok_or_else(|| AppError::NotFound(format!("channel '{id}' not found")))?;
    let mut view = view_from_row(&row);
    view.seats =
        to_seat_views(seats_with_accounts(pool, platforms, &view.id, &view.platform).await?);
    Ok(view)
}

pub(crate) async fn update_channel(
    pool: &SqlitePool,
    platforms: &ChannelPlatformRegistry,
    id: &str,
    update: ChannelUpdate,
) -> Result<ChannelView> {
    if let Some(state) = update.state.as_deref() {
        if !CHANNEL_STATES.contains(&state) {
            return Err(AppError::Validation(format!(
                "unknown channel state: {state}"
            )));
        }
    }
    if update
        .notes
        .as_deref()
        .is_some_and(|notes| notes.chars().count() > 4000)
    {
        return Err(AppError::Validation(
            "notes must be 4000 characters or fewer".into(),
        ));
    }
    if let Some(tools) = update.tools.as_deref() {
        if ChannelTools::parse(tools).is_none() {
            return Err(AppError::Validation(format!(
                "unknown channel tools: {tools}; expected restricted or full"
            )));
        }
    }
    let affected = sqlx::query(
        "UPDATE channels SET state = COALESCE(?2, state), notes = COALESCE(?3, notes), \
         tools = COALESCE(?5, tools), updated_at = ?4 WHERE id = ?1",
    )
    .bind(id)
    .bind(update.state.as_deref())
    .bind(update.notes.as_deref().map(str::trim))
    .bind(Utc::now().to_rfc3339())
    .bind(update.tools.as_deref())
    .execute(pool)
    .await?
    .rows_affected();
    if affected == 0 {
        return Err(AppError::NotFound(format!("channel '{id}' not found")));
    }
    get_channel(pool, platforms, id).await
}

/// Sets a seat's role; making a bot the lead turns the old lead into a member.
pub(crate) async fn change_seat_role(
    pool: &SqlitePool,
    channel_id: &str,
    bot_id: &str,
    role: &str,
) -> Result<()> {
    if !SEAT_ROLES.contains(&role) {
        return Err(AppError::Validation(format!("unknown seat role: {role}")));
    }
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    if role == "lead" {
        sqlx::query(
            "UPDATE channel_seats SET role = 'member' WHERE channel_id = ?1 AND role = 'lead' AND bot_id <> ?2",
        )
        .bind(channel_id)
        .bind(bot_id)
        .execute(&mut *tx)
        .await?;
    }
    let updated =
        sqlx::query("UPDATE channel_seats SET role = ?3 WHERE channel_id = ?1 AND bot_id = ?2")
            .bind(channel_id)
            .bind(bot_id)
            .bind(role)
            .execute(&mut *tx)
            .await?
            .rows_affected();
    if updated == 0 {
        return Err(AppError::NotFound(format!(
            "bot '{bot_id}' holds no seat in channel '{channel_id}'"
        )));
    }
    tx.commit().await?;
    Ok(())
}

pub(crate) async fn list_channel_messages(
    pool: &SqlitePool,
    platforms: &ChannelPlatformRegistry,
    channel_id: &str,
    limit: i64,
) -> Result<Vec<ChannelMessageView>> {
    let platform: String = sqlx::query_scalar("SELECT platform FROM channels WHERE id = ?1")
        .bind(channel_id)
        .fetch_optional(pool)
        .await?
        .ok_or_else(|| AppError::NotFound(format!("channel '{channel_id}' not found")))?;
    let operator_ids = match platforms.get(&platform) {
        Some(adapter) => adapter.operator_user_ids(pool).await?,
        None => HashSet::new(),
    };
    let rows = sqlx::query(
        "SELECT * FROM (SELECT m.id, m.direction, m.sender_user_id, m.sender_name, m.bot_id, m.text, m.state, \
                m.error, m.created_at, p.role AS participant_role \
         FROM channel_messages m JOIN channels c ON c.id = m.channel_id \
         LEFT JOIN channel_participants p ON p.platform = c.platform AND p.platform_user_id = m.sender_user_id \
         WHERE m.channel_id = ?1 ORDER BY m.created_at DESC, m.rowid DESC LIMIT ?2) ORDER BY created_at ASC",
    )
    .bind(channel_id)
    .bind(limit.clamp(1, 500))
    .fetch_all(pool)
    .await?;
    Ok(rows
        .into_iter()
        .map(|row| {
            let direction: String = row.get("direction");
            let sender_user_id: Option<String> = row.get("sender_user_id");
            let is_operator = sender_user_id
                .as_deref()
                .is_some_and(|id| operator_ids.contains(id));
            ChannelMessageView {
                id: row.get("id"),
                sender_role: (direction == "in").then(|| {
                    if is_operator {
                        "operator".to_owned()
                    } else {
                        row.get::<Option<String>, _>("participant_role")
                            .unwrap_or_else(|| "customer".to_owned())
                    }
                }),
                direction,
                sender_user_id,
                sender_name: row.get("sender_name"),
                bot_id: row.get("bot_id"),
                text: row.get("text"),
                state: row.get("state"),
                error: row.get("error"),
                created_at: row.get("created_at"),
            }
        })
        .collect())
}

pub(crate) async fn set_participant_role(
    pool: &SqlitePool,
    platform: &str,
    platform_user_id: &str,
    role: &str,
) -> Result<ParticipantView> {
    if role == "operator" {
        return Err(AppError::Validation(
            "the operator is recognised from pairing; set staff, customer or blocked".into(),
        ));
    }
    if !PARTICIPANT_ROLES.contains(&role) {
        return Err(AppError::Validation(format!(
            "unknown participant role: {role}"
        )));
    }
    let updated = sqlx::query(
        "UPDATE channel_participants SET role = ?3, updated_at = ?4 WHERE platform = ?1 AND platform_user_id = ?2",
    )
    .bind(platform)
    .bind(platform_user_id)
    .bind(role)
    .bind(Utc::now().to_rfc3339())
    .execute(pool)
    .await?
    .rows_affected();
    if updated == 0 {
        return Err(AppError::NotFound("participant not found".into()));
    }
    let row = sqlx::query(
        "SELECT platform, platform_user_id, display_name, username, role FROM channel_participants \
         WHERE platform = ?1 AND platform_user_id = ?2",
    )
    .bind(platform)
    .bind(platform_user_id)
    .fetch_one(pool)
    .await?;
    Ok(ParticipantView {
        platform: row.get("platform"),
        platform_user_id: row.get("platform_user_id"),
        display_name: row.get("display_name"),
        username: row.get("username"),
        role: row.get("role"),
    })
}
