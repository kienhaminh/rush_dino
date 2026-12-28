//! Stored channels, seats, participants and messages.

use std::collections::{HashMap, HashSet};

use chrono::Utc;
use serde::Serialize;
use sqlx::{Row, SqlitePool};
use uuid::Uuid;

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
    /// The one-line headline the chat's speaking bots keep in its memory, untrusted outside
    /// text; empty until one writes it.
    pub headline: String,
    /// Incoming messages kept without a turn (docs/features/channels.md#review).
    pub held_count: i64,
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
    pub slug: String,
    pub role: String,
    pub username: Option<String>,
}

/// A callback is not evidence of a new join; only an existing speaking seat can receive it.
pub(super) async fn existing_card_channel(
    pool: &SqlitePool,
    id: &str,
    inbound: &InboundMessage,
) -> Result<Option<ChannelRow>> {
    let row = sqlx::query(
        "SELECT c.id, c.platform, c.kind, c.title, c.state, c.notes FROM channels c \
         JOIN channel_seats s ON s.channel_id=c.id AND s.bot_id=?5 AND s.role IN ('lead','member') \
         WHERE c.id=?1 AND c.platform=?2 AND c.external_chat_id=?3 AND c.external_thread_id=?4 AND c.kind=?6",
    ).bind(id).bind(inbound.platform).bind(&inbound.chat_id).bind(&inbound.thread_id)
        .bind(&inbound.bot_id).bind(inbound.kind.as_str()).fetch_optional(pool).await?;
    Ok(row.map(|row| ChannelRow {
        id: row.get("id"),
        platform: row.get("platform"),
        kind: row.get("kind"),
        title: row.get("title"),
        state: row.get("state"),
        notes: row.get("notes"),
    }))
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

pub(super) async fn record_inbound(
    pool: &SqlitePool,
    channel_id: &str,
    inbound: &InboundMessage,
    hold_reason: Option<&str>,
    per_account: bool,
) -> Result<Option<String>> {
    let message_row_id = Uuid::new_v4().to_string();
    let now = Utc::now().to_rfc3339();
    let inserted = sqlx::query(
        "INSERT OR IGNORE INTO channel_messages \
         (id, channel_id, direction, platform_message_id, sender_user_id, sender_name, \
          reply_to_platform_message_id, text, state, created_at, updated_at, error, per_account_turns, indirect) \
         VALUES (?1, ?2, 'in', ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?9, ?10, ?11, ?12)",
    )
    .bind(&message_row_id)
    .bind(channel_id)
    .bind(&inbound.message_id)
    .bind(&inbound.sender_user_id)
    .bind(&inbound.sender_name)
    .bind(inbound.reply_to_message_id.as_deref())
    .bind(&inbound.text)
    .bind(if hold_reason.is_some() { "held" } else { "received" })
    .bind(&now)
    .bind(hold_reason)
    .bind(per_account)
    .bind(inbound.indirect)
    .execute(pool)
    .await?
    .rows_affected();
    if inserted > 0 {
        return Ok(Some(message_row_id));
    }
    if hold_reason.is_some() {
        return Ok(None);
    }
    // A bot may be the second account to receive a group message, or may be
    // retrying after its inbox write failed. Never reopen a held message.
    Ok(sqlx::query_scalar(
        "SELECT m.id FROM channel_messages m WHERE m.channel_id=?1 AND m.direction='in' \
         AND m.platform_message_id=?2 AND (m.state='received' OR \
           (m.state IN ('routed', 'skipped') AND ?3 AND m.per_account_turns=1 AND NOT EXISTS ( \
              SELECT 1 FROM channel_message_turns t WHERE t.inbound_id=m.id AND t.bot_id=?4)))",
    )
    .bind(channel_id)
    .bind(&inbound.message_id)
    .bind(per_account)
    .bind(&inbound.bot_id)
    .fetch_optional(pool)
    .await?)
}

pub(super) async fn mark_inbound_skipped(pool: &SqlitePool, message_row_id: &str) -> Result<()> {
    sqlx::query(
        "UPDATE channel_messages SET state = 'skipped', updated_at = ?2 \
         WHERE id = ?1 AND direction = 'in' AND state = 'received'",
    )
    .bind(message_row_id)
    .bind(Utc::now().to_rfc3339())
    .execute(pool)
    .await?;
    Ok(())
}

#[derive(Default)]
pub(super) struct Outbound<'a> {
    pub channel_id: &'a str,
    pub bot_id: &'a str,
    pub text: &'a str,
    pub trigger_message_id: Option<&'a str>,
    pub root_id: Option<&'a str>,
    pub next_bot_id: Option<&'a str>,
    pub telegram_reply_to: Option<&'a str>,
}

impl Outbound<'_> {
    pub(super) async fn queue(&self, pool: &SqlitePool, source: &str, state: &str) -> Result<()> {
        let now = Utc::now().to_rfc3339();
        // When a final matches an explicit progress post, attach the handoff to that
        // same post even if it already shipped. Never re-send it or change its state.
        sqlx::query(
            "INSERT INTO channel_messages
             (id, channel_id, direction, bot_id, reply_to_platform_message_id, text, state, source_ref,
              created_at, updated_at, discussion_root_id, next_bot_id, telegram_reply_to)
             VALUES (?1,?2,'out',?3,?4,?5,?6,?7,?8,?8,?9,?10,?11)
             ON CONFLICT(source_ref) DO UPDATE SET discussion_root_id=excluded.discussion_root_id,
                 next_bot_id=excluded.next_bot_id, telegram_reply_to=CASE WHEN channel_messages.state='pending'
                     THEN excluded.telegram_reply_to ELSE channel_messages.telegram_reply_to END
             WHERE channel_messages.discussion_root_id IS NULL AND excluded.discussion_root_id IS NOT NULL",
        )
        .bind(Uuid::new_v4().to_string())
        .bind(self.channel_id)
        .bind(self.bot_id)
        .bind(self.trigger_message_id)
        .bind(self.text.trim())
        .bind(state)
        .bind(source)
        .bind(now)
        .bind(self.root_id)
        .bind(self.next_bot_id)
        .bind(self.telegram_reply_to)
        .execute(pool)
        .await?;
        Ok(())
    }
}

pub(super) async fn seats_with_accounts(
    pool: &SqlitePool,
    platforms: &ChannelPlatformRegistry,
    channel_id: &str,
    platform_id: &str,
) -> Result<Vec<SeatAccount>> {
    let rows = sqlx::query(
        "SELECT s.bot_id, s.role, b.display_name, b.slug \
         FROM channel_seats s JOIN bots b ON b.id = s.bot_id \
         WHERE s.channel_id = ?1 \
         ORDER BY CASE s.role WHEN 'lead' THEN 0 WHEN 'member' THEN 1 ELSE 2 END, s.created_at, s.bot_id",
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
                slug: row.get("slug"),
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
        held_count: row.get("held_count"),
    }
}

const CHANNEL_SELECT: &str = "SELECT c.*, \
    (SELECT MAX(created_at) FROM channel_messages m WHERE m.channel_id = c.id) AS last_message_at, \
    (SELECT COUNT(*) FROM channel_messages m WHERE m.channel_id = c.id) AS message_count, \
    (SELECT COUNT(*) FROM channel_messages m \
     WHERE m.channel_id = c.id AND m.direction = 'in' AND m.state = 'held') AS held_count \
    FROM current_channels c";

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
         ORDER BY s.channel_id, CASE s.role WHEN 'lead' THEN 0 WHEN 'member' THEN 1 ELSE 2 END, s.created_at, s.bot_id",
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
    let affected = sqlx::query(
        "UPDATE channels SET state = COALESCE(?2, state), notes = COALESCE(?3, notes), \
         updated_at = ?4 WHERE id = (SELECT id FROM current_channels WHERE id = ?1)",
    )
    .bind(id)
    .bind(update.state.as_deref())
    .bind(update.notes.as_deref().map(str::trim))
    .bind(Utc::now().to_rfc3339())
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
    expected: &[(String, String)],
) -> Result<()> {
    if !SEAT_ROLES.contains(&role) {
        return Err(AppError::Validation(format!("unknown seat role: {role}")));
    }
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let actual: Vec<(String, String)> =
        sqlx::query_as("SELECT bot_id,role FROM channel_seats WHERE channel_id=? ORDER BY bot_id")
            .bind(channel_id)
            .fetch_all(&mut *tx)
            .await?;
    if actual != expected {
        return Err(AppError::Conflict(
            "Channel roles changed during review".into(),
        ));
    }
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
    version: &str,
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
        "UPDATE channel_participants SET role = ?3, updated_at = ?4 WHERE platform = ?1 AND platform_user_id = ?2 AND updated_at=?5",
    )
    .bind(platform)
    .bind(platform_user_id)
    .bind(role)
    .bind(Utc::now().to_rfc3339()).bind(version)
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
