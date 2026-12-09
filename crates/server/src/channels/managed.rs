//! What bots may change about a channel (docs/features/channels.md): the lead's headline and
//! summary from its own channel's turns, and seat and people roles from Main's operator turns.

use std::collections::{HashMap, HashSet};

use chrono::Utc;
use serde::Serialize;
use sqlx::{Row, SqlitePool};

use rushdino_agent::{
    caller::Turn, channel_turn::channel_of_context, runtime_context::ToolExecutionContext,
    team_ops::ensure_main_operator_turn_to,
};
use rushdino_common::{error::RefusalKind, AppError, Result};

use super::{
    records::{change_seat_role, set_participant_role},
    review::{channel_people, one_line},
};

pub const HEADLINE_MAX_CHARS: usize = 80;
pub const SUMMARY_MAX_CHARS: usize = 600;

/// Names and titles from outside, as Main sees them in an operator turn: one line, short.
const OUTSIDE_NAME_CHARS: usize = 64;
const ROLES_ACTION: &str = "list or change channel roles";

/// A channel's headline and summary: untrusted text the lead wrote from the chat.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChannelSummaryView {
    pub channel_id: String,
    pub headline: String,
    pub summary: String,
    pub updated_at: Option<String>,
}

/// A channel as Main sees it when managing roles: no headline or summary, which strangers shape.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ManagedChannel {
    pub channel_id: String,
    pub platform: String,
    pub kind: String,
    pub title: String,
    pub state: String,
    pub seats: Vec<ManagedSeat>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ManagedSeat {
    pub bot_id: String,
    pub bot_name: String,
    pub role: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ManagedPerson {
    pub platform: String,
    pub user_id: String,
    pub name: String,
    pub username: Option<String>,
    pub role: String,
}

/// Only Main in an operator conversation reads or changes channel roles; never a channel turn.
pub(crate) fn ensure_roles_caller(ctx: &ToolExecutionContext) -> Result<()> {
    ensure_main_operator_turn_to(ctx, ROLES_ACTION)
}

fn refused(code: &'static str, message: &str) -> AppError {
    AppError::Refused {
        kind: RefusalKind::Forbidden,
        code,
        message: message.to_owned(),
    }
}

/// Plain text on one line: control and invisible formatting characters (bidi overrides,
/// zero-width marks) and Markdown emphasis or code markers dropped, whitespace collapsed.
pub(crate) fn plain_text(raw: &str) -> String {
    let kept: String = raw
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .filter(|c| !is_invisible_format(*c) && *c != '`')
        .collect();
    let kept = kept.replace("**", "").replace("__", "");
    let line = kept.split_whitespace().collect::<Vec<_>>().join(" ");
    line.trim_start_matches(['#', '>', ' ']).to_owned()
}

fn is_invisible_format(c: char) -> bool {
    matches!(
        c,
        '\u{00AD}'
            | '\u{061C}'
            | '\u{180E}'
            | '\u{200B}'..='\u{200F}'
            | '\u{202A}'..='\u{202E}'
            | '\u{2060}'..='\u{2064}'
            | '\u{2066}'..='\u{2069}'
            | '\u{FEFF}'
    )
}

/// The channel whose summary a turn may touch: only a turn that came from that channel.
fn own_channel(ctx: &ToolExecutionContext) -> Result<String> {
    if ctx.turn == Turn::Background {
        return Err(refused(
            "background_turn_read_only",
            "a background session cannot read or write channel summaries",
        ));
    }
    channel_of_context(ctx).ok_or_else(|| {
        refused(
            "channel_turn_required",
            "only a turn from an outside channel can read or write that channel's summary",
        )
    })
}

async fn seat_of(pool: &SqlitePool, channel_id: &str, bot_id: &str) -> Result<Option<String>> {
    Ok(
        sqlx::query_scalar("SELECT role FROM channel_seats WHERE channel_id = ?1 AND bot_id = ?2")
            .bind(channel_id)
            .bind(bot_id)
            .fetch_optional(pool)
            .await?,
    )
}

async fn summary_of(pool: &SqlitePool, channel_id: &str) -> Result<ChannelSummaryView> {
    let row =
        sqlx::query("SELECT headline, summary, summary_updated_at FROM channels WHERE id = ?1")
            .bind(channel_id)
            .fetch_optional(pool)
            .await?
            .ok_or_else(|| AppError::NotFound(format!("channel '{channel_id}' not found")))?;
    Ok(ChannelSummaryView {
        channel_id: channel_id.to_owned(),
        headline: row.get("headline"),
        summary: row.get("summary"),
        updated_at: row.get("summary_updated_at"),
    })
}

/// The summary of the channel a turn came from, for any bot seated there.
pub(crate) async fn read_summary(
    pool: &SqlitePool,
    ctx: &ToolExecutionContext,
) -> Result<ChannelSummaryView> {
    let channel_id = own_channel(ctx)?;
    if seat_of(pool, &channel_id, ctx.actor_id.trim())
        .await?
        .is_none()
    {
        return Err(refused(
            "channel_seat_required",
            "you hold no seat in this channel",
        ));
    }
    summary_of(pool, &channel_id).await
}

/// Writes the headline and summary of the channel a turn came from; only its lead may.
pub(crate) async fn write_summary(
    pool: &SqlitePool,
    ctx: &ToolExecutionContext,
    headline: &str,
    summary: &str,
) -> Result<ChannelSummaryView> {
    let channel_id = own_channel(ctx)?;
    if seat_of(pool, &channel_id, ctx.actor_id.trim())
        .await?
        .as_deref()
        != Some("lead")
    {
        return Err(refused(
            "channel_lead_required",
            "only the lead seat writes this channel's summary",
        ));
    }
    let headline = plain_text(headline);
    let summary = plain_text(summary);
    for (field, text, max) in [
        ("headline", &headline, HEADLINE_MAX_CHARS),
        ("summary", &summary, SUMMARY_MAX_CHARS),
    ] {
        let count = text.chars().count();
        if count == 0 || count > max {
            return Err(AppError::Validation(format!(
                "{field} must be 1 to {max} characters of plain text (got {count})"
            )));
        }
    }
    sqlx::query(
        "UPDATE channels SET headline = ?2, summary = ?3, summary_updated_at = ?4 WHERE id = ?1",
    )
    .bind(&channel_id)
    .bind(&headline)
    .bind(&summary)
    .bind(Utc::now().to_rfc3339())
    .execute(pool)
    .await?;
    summary_of(pool, &channel_id).await
}

async fn seats_of(
    pool: &SqlitePool,
    channel_id: Option<&str>,
) -> Result<Vec<(String, ManagedSeat)>> {
    let rows = sqlx::query(
        "SELECT s.channel_id, s.bot_id, s.role, b.display_name \
         FROM channel_seats s JOIN bots b ON b.id = s.bot_id \
         WHERE ?1 IS NULL OR s.channel_id = ?1 \
         ORDER BY s.channel_id, CASE s.role WHEN 'lead' THEN 0 WHEN 'member' THEN 1 ELSE 2 END, s.created_at",
    )
    .bind(channel_id)
    .fetch_all(pool)
    .await?;
    Ok(rows
        .into_iter()
        .map(|row| {
            let bot_id: String = row.get("bot_id");
            let name: Option<String> = row.get("display_name");
            (
                row.get("channel_id"),
                ManagedSeat {
                    bot_name: name
                        .filter(|name| !name.trim().is_empty())
                        .unwrap_or_else(|| bot_id.clone()),
                    bot_id,
                    role: row.get("role"),
                },
            )
        })
        .collect())
}

fn managed_channel(row: &sqlx::sqlite::SqliteRow, seats: Vec<ManagedSeat>) -> ManagedChannel {
    ManagedChannel {
        channel_id: row.get("id"),
        platform: row.get("platform"),
        kind: row.get("kind"),
        title: one_line(&row.get::<String, _>("title"), OUTSIDE_NAME_CHARS),
        state: row.get("state"),
        seats,
    }
}

/// Every channel with its seats, for Main in an operator turn.
pub(crate) async fn list_channels_for_main(
    pool: &SqlitePool,
    ctx: &ToolExecutionContext,
) -> Result<Vec<ManagedChannel>> {
    ensure_roles_caller(ctx)?;
    let rows = sqlx::query(
        "SELECT id, platform, kind, title, state FROM current_channels ORDER BY updated_at DESC LIMIT 200",
    )
    .fetch_all(pool)
    .await?;
    let mut seats: HashMap<String, Vec<ManagedSeat>> = HashMap::new();
    for (channel_id, seat) in seats_of(pool, None).await? {
        seats.entry(channel_id).or_default().push(seat);
    }
    Ok(rows
        .iter()
        .map(|row| {
            let own = seats
                .remove(&row.get::<String, _>("id"))
                .unwrap_or_default();
            managed_channel(row, own)
        })
        .collect())
}

/// The people who wrote in a channel, and the operator, for Main in an operator turn.
pub(crate) async fn people_for_main(
    pool: &SqlitePool,
    ctx: &ToolExecutionContext,
    channel_id: &str,
    operator_ids: &HashSet<String>,
) -> Result<Vec<ManagedPerson>> {
    ensure_roles_caller(ctx)?;
    Ok(channel_people(pool, channel_id, operator_ids)
        .await?
        .into_iter()
        .map(|person| ManagedPerson {
            platform: person.platform,
            user_id: person.platform_user_id,
            name: one_line(&person.display_name, OUTSIDE_NAME_CHARS),
            username: person
                .username
                .map(|username| one_line(&username, OUTSIDE_NAME_CHARS)),
            role: person.role,
        })
        .collect())
}

/// Sets a seat's role for Main in an operator turn; making a bot the lead demotes the old lead.
pub(crate) async fn set_seat_for_main(
    pool: &SqlitePool,
    ctx: &ToolExecutionContext,
    channel_id: &str,
    bot_id: &str,
    role: &str,
) -> Result<ManagedChannel> {
    ensure_roles_caller(ctx)?;
    let bot_id = rushdino_agent::team_ops::normalize_agent_name(bot_id);
    change_seat_role(pool, channel_id, &bot_id, role.trim()).await?;
    let row = sqlx::query("SELECT id, platform, kind, title, state FROM channels WHERE id = ?1")
        .bind(channel_id)
        .fetch_one(pool)
        .await?;
    let seats = seats_of(pool, Some(channel_id)).await?;
    Ok(managed_channel(
        &row,
        seats.into_iter().map(|(_, seat)| seat).collect(),
    ))
}

/// Sets a person's platform-wide role for Main in an operator turn. The operator's own role comes
/// from pairing and is never set.
pub(crate) async fn set_person_for_main(
    pool: &SqlitePool,
    ctx: &ToolExecutionContext,
    platform: &str,
    user_id: &str,
    role: &str,
    operator_ids: &HashSet<String>,
) -> Result<ManagedPerson> {
    ensure_roles_caller(ctx)?;
    if operator_ids.contains(user_id) {
        return Err(AppError::Validation(
            "the operator is recognised from pairing; their role is not set".into(),
        ));
    }
    let person = set_participant_role(pool, platform, user_id, role.trim()).await?;
    Ok(ManagedPerson {
        platform: person.platform,
        user_id: person.platform_user_id,
        name: one_line(&person.display_name, OUTSIDE_NAME_CHARS),
        username: person
            .username
            .map(|username| one_line(&username, OUTSIDE_NAME_CHARS)),
        role: person.role,
    })
}

#[cfg(test)]
#[path = "managed_tests.rs"]
mod tests;
