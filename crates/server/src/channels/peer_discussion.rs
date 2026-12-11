//! Deliver an addressed, confirmed public post to a peer through the same channel inbox.
use rushdino_agent::{agent_manager::MAIN_BOT_ID, ChannelTurnInput};
use rushdino_common::Result;
use sqlx::{Row, SqlitePool};

use crate::runtime_state::RuntimeState;

use super::{
    card::{self, CardInput, TelegramGroupMessage},
    records::{self, ChannelRow},
    routing::Attention,
    ChannelPlatformRegistry,
};

/// Models normally choose the next speaker with channel_delivery. Also recognize a
/// question that explicitly addresses one bot by its name or Telegram handle.
pub(super) async fn addressed_question(
    pool: &SqlitePool,
    channel: &str,
    speaker: &str,
    text: &str,
) -> Result<Option<String>> {
    if !text.contains(['?', '？', '؟']) {
        return Ok(None);
    }
    let seats: Vec<(String, String, Option<String>)> = sqlx::query_as(
        "SELECT b.id,b.display_name,t.bot_username FROM channel_seats s
         JOIN bots b ON b.id=s.bot_id JOIN bot_telegram_connections t ON t.agent_id=b.id AND t.enabled=1
         WHERE s.channel_id=?1 AND s.bot_id<>?2 AND s.role IN ('lead','member')",
    )
    .bind(channel).bind(speaker).fetch_all(pool).await?;
    let text = text.to_lowercase();
    let mut named = seats.iter().filter(|(id, name, handle)| {
        [Some(id.as_str()), Some(name.as_str()), handle.as_deref()]
            .into_iter()
            .flatten()
            .any(|name| directly_addressed(&text, name))
    });
    let first = named.next();
    Ok(first
        .filter(|_| named.next().is_none())
        .map(|seat| seat.0.clone()))
}

fn directly_addressed(text: &str, name: &str) -> bool {
    let name = name.trim().trim_start_matches('@').to_lowercase();
    if name.is_empty() {
        return false;
    }
    let word = |c: char| c.is_alphanumeric() || c == '_';
    text.match_indices(&name).any(|(at, _)| {
        let before = &text[..at];
        let after = &text[at + name.len()..];
        if before.chars().next_back().is_some_and(word) || after.chars().next().is_some_and(word) {
            return false;
        }
        before.ends_with('@')
            || before.trim().is_empty()
            || after
                .trim_start()
                .starts_with([',', ':', '，', '？', '?', '؟'])
    })
}

pub(super) async fn dispatch(
    runtime: &RuntimeState,
    platforms: &ChannelPlatformRegistry,
) -> Result<()> {
    let Some(engine) = runtime.engine_opt() else {
        return Ok(());
    };
    let pool = runtime.pool();
    let posts = sqlx::query(
        "SELECT m.id,m.bot_id,m.next_bot_id,m.platform_message_id,m.telegram_reply_to,m.text,
                c.id AS channel_id,c.platform,c.kind,c.title,c.state,c.notes
         FROM channel_messages m JOIN channels c ON c.id=m.channel_id
         WHERE m.direction='out' AND m.state='sent' AND m.peer_wake_done=0 AND m.next_bot_id IS NOT NULL
         ORDER BY m.updated_at LIMIT 50",
    ).fetch_all(pool.as_ref()).await?;
    for row in posts {
        let id: String = row.get("id");
        let target: String = row.get("next_bot_id");
        let channel = ChannelRow {
            id: row.get("channel_id"),
            platform: row.get("platform"),
            kind: row.get("kind"),
            title: row.get("title"),
            state: row.get("state"),
            notes: row.get("notes"),
        };
        let seats =
            records::seats_with_accounts(&pool, platforms, &channel.id, &channel.platform).await?;
        let sender_id: Option<&str> = row.get("bot_id");
        let sender = seats.iter().find(|s| Some(s.bot_id.as_str()) == sender_id);
        let known = target == MAIN_BOT_ID || engine.agent_manager().get(&target).is_some();
        if let (Some(sender), Some(message_id)) =
            (sender, row.get::<Option<&str>, _>("platform_message_id"))
        {
            if known
                && channel.state == "active"
                && seats
                    .iter()
                    .any(|s| s.bot_id == target && s.role != "observer")
            {
                let card = card::build(&CardInput {
                    platform: platforms.get(&channel.platform).map(|p| p.as_ref()),
                    channel: &channel,
                    seats: &seats,
                    bot_id: &target,
                    sender_name: &sender.bot_name,
                    sender_username: sender.username.as_deref(),
                    sender_role: "bot",
                    attention: Some(Attention::Peer),
                    telegram_group: Some(TelegramGroupMessage {
                        message_id,
                        reply_to_message_id: row.get("telegram_reply_to"),
                        sender_user_id: &sender.bot_id,
                    }),
                });
                // A temporary failure on one account must not delay other conversations.
                if let Err(error) = engine
                    .enqueue_channel_turn_once(ChannelTurnInput {
                        channel_id: &channel.id,
                        inbound_id: &id,
                        channel_title: &channel.title,
                        bot_id: &target,
                        text: row.get("text"),
                        card: &card,
                    })
                    .await
                {
                    tracing::warn!(post_id=%id, bot_id=%target, %error, "could not admit public peer turn");
                    continue;
                }
            }
        }
        // A restart before this write retries the existing per-post/seat receipt.
        sqlx::query("UPDATE channel_messages SET peer_wake_done=1 WHERE id=?")
            .bind(&id)
            .execute(pool.as_ref())
            .await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_named_question_reaches_one_speaking_peer() {
        let dir = tempfile::tempdir().unwrap();
        let pool = rushdino_common::test_db::file_pool(&dir.path().join("data.db"))
            .await
            .unwrap();
        for sql in [
            "INSERT INTO bots (id,display_name) VALUES ('egg','Egg'),('zu','Zulius'),('ann','Ann')",
            "INSERT INTO channels (id,platform,kind,external_chat_id,conversation_id,state) VALUES ('group','telegram','group','-12','channel-group','active')",
            "INSERT INTO channel_seats (channel_id,bot_id,role) VALUES ('group','egg','lead'),('group','zu','member'),('group','ann','member')",
            "INSERT INTO bot_telegram_connections (agent_id,enabled,bot_username) VALUES ('zu',1,'zulius_bot'),('ann',1,'ann_bot')",
        ] { sqlx::query(sql).execute(&pool).await.unwrap(); }
        for (message, expected) in [
            ("Còn Zulius, bạn thích gì?", Some("zu")),
            ("ý @zulius_bot thì sao?", Some("zu")),
            ("Rất vui được biết Zulius!", None),
            ("@zulius_bot, @ann_bot, cả hai nghĩ sao?", None),
            ("Anna, bạn nghĩ sao?", None),
        ] {
            assert_eq!(
                addressed_question(&pool, "group", "egg", message)
                    .await
                    .unwrap()
                    .as_deref(),
                expected
            );
        }
    }
}
