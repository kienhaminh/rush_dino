//! One routing policy for explicit tool posts and finished turns. Call inside the post transaction.
use pulldown_cmark::{Event, Parser, Tag, TagEnd};
use rushdino_common::{AppError, Result};
use sqlx::{Row, SqliteConnection};
use uuid::Uuid;

use super::wakes::{self, AVAILABLE, GROUP_SENDER, MAX_BOT_CHAIN_WAKES};

fn names(text: &str) -> (Vec<String>, Option<String>) {
    let mut names = Vec::new();
    let mut coordinator = None;
    let mut depth = 0;
    for event in Parser::new(text) {
        match event {
            Event::Start(Tag::BlockQuote(_) | Tag::CodeBlock(_)) => depth += 1,
            Event::End(TagEnd::BlockQuote(_) | TagEnd::CodeBlock) => depth -= 1,
            Event::Text(t) if depth == 0 => {
                let plain = t.to_lowercase();
                for (i, _) in plain.match_indices('@') {
                    if plain[..i]
                        .ends_with(|c: char| c.is_alphanumeric() || matches!(c, '_' | '-' | '@'))
                    {
                        continue;
                    }
                    let name = plain[i + 1..]
                        .split(|c: char| !c.is_ascii_alphanumeric() && !matches!(c, '-' | '_'))
                        .next()
                        .unwrap_or_default();
                    if !name.is_empty() {
                        if plain[..i].trim_end().ends_with("lead:")
                            || plain[..i].trim_end().ends_with("điều phối:")
                        {
                            coordinator.get_or_insert_with(|| name.to_owned());
                        }
                        names.push(name.to_owned());
                    }
                }
            }
            _ => {}
        }
    }
    (names, coordinator)
}

/// An explicit first post starts a file discussion. Only the named participants
/// join. An unaddressed post opens a conversation with the configured default.
pub(super) async fn start_file_chat(
    conn: &mut SqliteConnection,
    group: &str,
    body: &str,
) -> Result<()> {
    let (tags, explicit) = names(body);
    let mut members: Vec<String> = Vec::new();
    if tags.is_empty() {
        members = sqlx::query_scalar("SELECT id FROM bots WHERE is_main=1")
            .fetch_all(&mut *conn)
            .await?;
    } else {
        for name in tags {
            let id: Option<String> = sqlx::query_scalar(
                "SELECT id FROM bots WHERE id=?1 OR slug=?1 COLLATE NOCASE LIMIT 1",
            )
            .bind(&name)
            .fetch_optional(&mut *conn)
            .await?;
            if let Some(id) = id {
                if explicit.as_ref() == Some(&name) {
                    members.insert(0, id);
                } else {
                    members.push(id);
                }
            }
        }
    }
    let Some(lead) = members.first() else {
        return Ok(());
    };
    let changed =
        sqlx::query("UPDATE group_chats SET lead=? WHERE id=? AND kind='file' AND lead=''")
            .bind(lead)
            .bind(group)
            .execute(&mut *conn)
            .await?;
    if changed.rows_affected() == 1 {
        for member in members {
            sqlx::query("INSERT OR IGNORE INTO group_members(group_id,bot_id) VALUES(?,?)")
                .bind(group)
                .bind(member)
                .execute(&mut *conn)
                .await?;
        }
    }
    Ok(())
}

async fn targets(
    conn: &mut SqliteConnection,
    group: &str,
    body: &str,
    author: &str,
    parent: Option<&str>,
) -> Result<Vec<String>> {
    let (tags, explicit) = names(body);
    let operator = author == "operator";
    if tags.is_empty() && !operator {
        return Ok(Vec::new());
    }
    let available: Vec<(String, String, bool)> = sqlx::query_as(&format!(
        "SELECT b.id,b.slug,g.lead=b.id FROM group_members m JOIN bots b ON b.id=m.bot_id
         JOIN group_chats g ON g.id=m.group_id WHERE m.group_id=? AND b.id<>? AND {AVAILABLE}
         ORDER BY g.lead=b.id DESC, b.slug"
    ))
    .bind(group)
    .bind(author)
    .fetch_all(&mut *conn)
    .await?;
    if tags.is_empty() {
        if let Some(parent) = parent {
            let writer: Option<String> =
                sqlx::query_scalar("SELECT author FROM group_messages WHERE group_id=? AND id=?")
                    .bind(group)
                    .bind(parent)
                    .fetch_optional(&mut *conn)
                    .await?;
            if let Some(id) = writer.filter(|id| available.iter().any(|(b, _, _)| b == id)) {
                return Ok(vec![id]);
            }
        }
        return Ok(available.into_iter().filter(|a| a.2).map(|a| a.0).collect());
    }
    let mut recipients = Vec::new();
    let mut coordinator = None;
    for tag in tags {
        if let Some((id, _, lead)) = available
            .iter()
            .find(|(id, slug, _)| slug.eq_ignore_ascii_case(&tag) || id == &tag)
        {
            if operator && (explicit.as_ref() == Some(&tag) || (*lead && coordinator.is_none())) {
                coordinator = Some(id);
            }
            if !recipients.contains(id) {
                recipients.push(id.clone());
            }
        }
    }
    if let Some(id) = coordinator {
        recipients.sort_by_key(|b| b != id);
    }
    Ok(recipients)
}

pub(super) async fn dispatch(conn: &mut SqliteConnection, post: &str) -> Result<bool> {
    let row=sqlx::query("SELECT group_id,author,body,parent_id,root_operator_id FROM group_messages WHERE id=? AND silent=0")
        .bind(post).fetch_one(&mut *conn).await?;
    let group: &str = row.get("group_id");
    let chain: &str = row.get("root_operator_id");
    let author: &str = row.get("author");
    let body: &str = row.get("body");
    if sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS(SELECT 1 FROM group_mention_stops WHERE group_id=? AND mention_chain_id=?)",
    )
    .bind(group)
    .bind(chain)
    .fetch_one(&mut *conn)
    .await?
    {
        return Err(AppError::Conflict(wakes::STOPPED.into()));
    }
    let recipients = targets(conn, group, body, author, row.get("parent_id")).await?;
    if recipients.is_empty() && author == "operator" {
        notice(
            conn,
            chain,
            group,
            post,
            "No available recipient. Mention an available group member to continue.",
        )
        .await?;
        return Ok(false);
    }
    let mut used: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM group_mention_grants WHERE mention_chain_id=?")
            .bind(chain)
            .fetch_one(&mut *conn)
            .await?;
    let mut woke = false;
    for bot in recipients {
        let repeated=author!="operator" && sqlx::query_scalar::<_,bool>(
            "SELECT EXISTS(SELECT 1 FROM group_mention_grants g JOIN group_messages m ON m.id=g.source_message_id
             WHERE g.mention_chain_id=? AND g.bot_id=? AND m.author=? AND lower(trim(m.body))=lower(trim(?)) AND m.id<>?)")
            .bind(chain).bind(&bot).bind(author).bind(body).bind(post).fetch_one(&mut *conn).await?;
        if repeated || used >= MAX_BOT_CHAIN_WAKES {
            let reason = if repeated {
                "Repeated mention skipped. Send a new instruction to continue."
            } else {
                "Discussion reached 12 turns. Send a new instruction to continue."
            };
            notice(conn, chain, group, post, reason).await?;
            continue;
        }
        if sqlx::query("INSERT OR IGNORE INTO group_mention_grants VALUES(?,?,?,?,?)")
            .bind(chain)
            .bind(post)
            .bind(&bot)
            .bind(group)
            .bind(author == "operator" && !woke)
            .execute(&mut *conn)
            .await?
            .rows_affected()
            == 1
        {
            wakes::wake_bot(conn, group, &bot, post, chain).await?;
            used += 1;
            woke = true;
        }
    }
    Ok(woke)
}

async fn notice(
    conn: &mut SqliteConnection,
    chain: &str,
    group: &str,
    post: &str,
    reason: &str,
) -> Result<()> {
    if sqlx::query("INSERT OR IGNORE INTO group_mention_notices VALUES(?,?)")
        .bind(chain)
        .bind(reason)
        .execute(&mut *conn)
        .await?
        .rows_affected()
        == 1
    {
        sqlx::query("INSERT INTO group_messages(id,group_id,seq,author,body,parent_id,root_operator_id,silent,created_at)
                 SELECT ?,?,COALESCE(MAX(seq),0)+1,?,?,?,?,1,? FROM group_messages WHERE group_id=?")
                 .bind(Uuid::new_v4().to_string()).bind(group).bind(GROUP_SENDER).bind(reason).bind(post)
                 .bind(chain).bind(chrono::Utc::now().to_rfc3339()).bind(group).execute(&mut *conn).await?;
    }
    Ok(())
}
