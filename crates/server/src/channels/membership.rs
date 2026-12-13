//! Group and topic membership comes from Telegram updates and the messages an account receives.

use chrono::Utc;
use rushdino_common::Result;
use sqlx::{Row, SqlitePool};
use uuid::Uuid;

use super::{records::ChannelRow, ChannelKind};

#[derive(Clone, Copy)]
pub(super) struct ObservedChat<'a> {
    pub platform: &'a str,
    pub chat_id: &'a str,
    pub thread_id: &'a str,
    pub kind: ChannelKind,
    pub title: &'a str,
}

pub(super) async fn observe_chat(
    pool: &SqlitePool,
    chat: ObservedChat<'_>,
    bot_id: &str,
    operator_invite: bool,
) -> Result<ChannelRow> {
    let ObservedChat {
        platform,
        chat_id,
        thread_id,
        kind,
        title,
    } = chat;
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let id = Uuid::new_v4().to_string();
    let now = Utc::now().to_rfc3339();
    sqlx::query(
        "INSERT OR IGNORE INTO channels \
         (id, platform, external_chat_id, external_thread_id, kind, title, state, conversation_id, created_at, updated_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, COALESCE((SELECT state FROM channels \
             WHERE ?5 = 'topic' AND platform = ?2 AND external_chat_id = ?3 \
             AND external_thread_id = '' AND kind = 'group'), 'pending'), ?7, ?8, ?8)",
    )
    .bind(&id)
    .bind(platform)
    .bind(chat_id)
    .bind(thread_id)
    .bind(kind.as_str())
    .bind(title)
    .bind(rushdino_agent::channel_turn::channel_conversation_id(&id))
    .bind(&now)
    .execute(&mut *tx)
    .await?;
    if operator_invite {
        // Another account can hear the group's first message before the join update arrives.
        sqlx::query(
            "UPDATE channels SET state='active', updated_at=?3 \
             WHERE platform=?1 AND external_chat_id=?2 AND state='pending' AND kind IN ('group','topic') \
             AND EXISTS (SELECT 1 FROM channels g WHERE g.platform=?1 AND g.external_chat_id=?2 \
                         AND g.kind='group' AND g.state IN ('pending','active'))",
        )
        .bind(platform)
        .bind(chat_id)
        .bind(&now)
        .execute(&mut *tx)
        .await?;
    } else if platform == "telegram" && kind != ChannelKind::Dm {
        // A chat returning from the archive needs a new invitation. Adding a second
        // bot to a group that already has a seat keeps its current review state.
        sqlx::query(
            "UPDATE channels SET state='pending', updated_at=?3 \
             WHERE platform=?1 AND external_chat_id=?2 AND kind IN ('group','topic') AND state='active' \
             AND NOT EXISTS (SELECT 1 FROM channels c JOIN channel_seats s ON s.channel_id=c.id \
                             WHERE c.platform=?1 AND c.external_chat_id=?2 AND c.kind IN ('group','topic'))",
        )
        .bind(platform)
        .bind(chat_id)
        .bind(&now)
        .execute(&mut *tx)
        .await?;
    }
    if !title.trim().is_empty() {
        sqlx::query(
            "UPDATE channels SET title = ?4, updated_at = ?5 \
             WHERE platform = ?1 AND external_chat_id = ?2 AND external_thread_id = ?3 AND title <> ?4",
        )
        .bind(platform)
        .bind(chat_id)
        .bind(thread_id)
        .bind(title)
        .bind(&now)
        .execute(&mut *tx)
        .await?;
    }
    let row = sqlx::query(
        "SELECT id, platform, kind, title, state, notes FROM channels \
         WHERE platform = ?1 AND external_chat_id = ?2 AND external_thread_id = ?3",
    )
    .bind(platform)
    .bind(chat_id)
    .bind(thread_id)
    .fetch_one(&mut *tx)
    .await?;
    let channel = ChannelRow {
        id: row.get("id"),
        platform: row.get("platform"),
        kind: row.get("kind"),
        title: row.get("title"),
        state: row.get("state"),
        notes: row.get("notes"),
    };
    if kind == ChannelKind::Topic {
        // Inherit group seats missing from this topic. Its explicitly assigned roles win.
        sqlx::query(
            "INSERT OR IGNORE INTO channel_seats(channel_id, bot_id, role)
             SELECT ?1, s.bot_id, CASE WHEN s.role='lead' AND EXISTS
               (SELECT 1 FROM channel_seats WHERE channel_id=?1 AND role='lead')
               THEN 'member' ELSE s.role END
             FROM channel_seats s JOIN channels c ON c.id=s.channel_id
             WHERE c.platform=?2 AND c.external_chat_id=?3 AND c.kind='group'",
        )
        .bind(&channel.id)
        .bind(platform)
        .bind(chat_id)
        .execute(&mut *tx)
        .await?;
    }
    let inserted = sqlx::query(
        "INSERT OR IGNORE INTO channel_seats(channel_id, bot_id, role)
         VALUES (?1, ?2, CASE WHEN EXISTS (SELECT 1 FROM channel_seats WHERE channel_id=?1)
                              THEN 'member' ELSE 'lead' END)",
    )
    .bind(&channel.id)
    .bind(bot_id)
    .execute(&mut *tx)
    .await?
    .rows_affected();
    if kind == ChannelKind::Group && inserted > 0 {
        // A join is group-wide, including topics that were discovered earlier.
        sqlx::query(
            "INSERT OR IGNORE INTO channel_seats(channel_id, bot_id, role)
             SELECT c.id, ?1, CASE WHEN EXISTS (SELECT 1 FROM channel_seats s WHERE s.channel_id=c.id)
                                   THEN 'member' ELSE 'lead' END
             FROM channels c WHERE c.platform=?2 AND c.external_chat_id=?3 AND c.kind='topic'",
        ).bind(bot_id).bind(platform).bind(chat_id).execute(&mut *tx).await?;
    }
    tx.commit().await?;
    Ok(channel)
}

/// Drop one departing bot's seats, or every seat if Telegram confirmed the group was deleted.
pub(crate) async fn remove_group_seats(
    pool: &SqlitePool,
    chat_id: &str,
    bot_id: Option<&str>,
) -> Result<()> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let led_channels: Vec<String> = sqlx::query_scalar(
        "SELECT s.channel_id FROM channel_seats s JOIN channels c ON c.id = s.channel_id \
         WHERE s.bot_id = ?1 AND s.role = 'lead' AND c.platform = 'telegram' \
         AND c.external_chat_id = ?2 AND c.kind IN ('group', 'topic')",
    )
    .bind(bot_id)
    .bind(chat_id)
    .fetch_all(&mut *tx)
    .await?;
    sqlx::query(
        "UPDATE channel_messages SET state = 'failed', error = ?4, \
         next_attempt_at = NULL, updated_at = ?3 WHERE direction = 'out' AND state = 'pending' \
         AND (?1 IS NULL OR bot_id = ?1) AND channel_id IN (SELECT id FROM channels WHERE platform = 'telegram' \
         AND external_chat_id = ?2 AND kind IN ('group', 'topic'))",
    )
    .bind(bot_id)
    .bind(chat_id)
    .bind(chrono::Utc::now().to_rfc3339())
    .bind(if bot_id.is_some() { "bot left the channel" } else { "group was deleted" })
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "DELETE FROM channel_seats WHERE (?1 IS NULL OR bot_id = ?1) AND channel_id IN \
         (SELECT id FROM channels WHERE platform = 'telegram' AND external_chat_id = ?2 AND kind IN ('group', 'topic'))",
    ).bind(bot_id).bind(chat_id).execute(&mut *tx).await?;
    for channel_id in led_channels {
        sqlx::query(
            "UPDATE channel_seats SET role = 'lead' WHERE channel_id = ?1 AND bot_id = \
             (SELECT bot_id FROM channel_seats WHERE channel_id = ?1 AND role = 'member' \
             ORDER BY created_at, bot_id LIMIT 1)",
        )
        .bind(channel_id)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const GROUP: ObservedChat<'static> = ObservedChat {
        platform: "telegram",
        chat_id: "-5",
        thread_id: "",
        kind: ChannelKind::Group,
        title: "Orders",
    };
    const TOPIC: ObservedChat<'static> = ObservedChat {
        thread_id: "7",
        kind: ChannelKind::Topic,
        title: "Delivery",
        ..GROUP
    };

    #[tokio::test]
    async fn operator_invite_activates_previously_discovered_group_and_pending_topics() {
        let pool = rushdino_common::test_db::memory_pool().await.unwrap();
        let main_id = rushdino_common::bot_identity::main_id(&pool).await.unwrap();
        let group = observe_chat(&pool, GROUP, &main_id, false).await.unwrap();
        assert_eq!(group.state, "pending");
        let topic = observe_chat(&pool, TOPIC, &main_id, false).await.unwrap();
        assert_eq!(topic.state, "pending");
        sqlx::query("UPDATE channels SET state='paused' WHERE id=?")
            .bind(&group.id)
            .execute(&pool)
            .await
            .unwrap();
        let group = observe_chat(&pool, GROUP, &main_id, true).await.unwrap();
        assert_eq!(group.state, "paused");
        let topic = observe_chat(&pool, TOPIC, &main_id, false).await.unwrap();
        assert_eq!(topic.state, "pending");
        sqlx::query("UPDATE channels SET state='pending' WHERE id=?")
            .bind(&group.id)
            .execute(&pool)
            .await
            .unwrap();
        let group = observe_chat(&pool, GROUP, &main_id, true).await.unwrap();
        let topic = observe_chat(&pool, TOPIC, &main_id, false).await.unwrap();
        assert_eq!(group.state, "active");
        assert_eq!(topic.state, "active");

        remove_group_seats(&pool, "-5", Some(&main_id))
            .await
            .unwrap();
        // A message from a previously active topic is not proof of who invited the bot back.
        let returned_topic = observe_chat(&pool, TOPIC, &main_id, false).await.unwrap();
        assert_eq!(returned_topic.id, topic.id);
        assert_eq!(returned_topic.state, "pending");
        let returned_group = observe_chat(&pool, GROUP, &main_id, false).await.unwrap();
        assert_eq!(returned_group.id, group.id);
        assert_eq!(returned_group.state, "pending");
    }

    #[tokio::test]
    async fn topics_inherit_group_seats_and_keep_their_own_roles_on_departure() {
        let pool = rushdino_common::test_db::memory_pool().await.unwrap();
        let main_id = rushdino_common::bot_identity::main_id(&pool).await.unwrap();
        sqlx::query("INSERT INTO bots(id,slug) VALUES ('00000000-0000-4000-8000-000000000011','sales'),('00000000-0000-4000-8000-000000000012','support')")
            .execute(&pool)
            .await
            .unwrap();
        for bot in [&main_id, "00000000-0000-4000-8000-000000000011"] {
            observe_chat(&pool, GROUP, bot, true).await.unwrap();
        }
        // The member's account discovers a topic first. The group's lead still leads it.
        let topic = observe_chat(&pool, TOPIC, "00000000-0000-4000-8000-000000000011", false)
            .await
            .unwrap();
        assert_eq!(topic.state, "active");
        let roles = || {
            sqlx::query_as::<_, (String, String)>(
                "SELECT bot_id,role FROM channel_seats WHERE channel_id=? ORDER BY bot_id",
            )
            .bind(&topic.id)
            .fetch_all(&pool)
        };
        let mut expected = vec![
            (main_id.clone(), "lead".into()),
            (
                "00000000-0000-4000-8000-000000000011".into(),
                "member".into(),
            ),
        ];
        expected.sort();
        assert_eq!(roles().await.unwrap(), expected);
        sqlx::query(
            "UPDATE channel_seats SET role='observer' WHERE channel_id=? AND bot_id='00000000-0000-4000-8000-000000000011'",
        )
        .bind(&topic.id)
        .execute(&pool)
        .await
        .unwrap();
        observe_chat(&pool, GROUP, "00000000-0000-4000-8000-000000000012", false)
            .await
            .unwrap();
        remove_group_seats(&pool, "-5", Some(&main_id))
            .await
            .unwrap();
        observe_chat(&pool, TOPIC, "00000000-0000-4000-8000-000000000011", false)
            .await
            .unwrap();
        assert_eq!(
            roles().await.unwrap(),
            [
                (
                    "00000000-0000-4000-8000-000000000011".into(),
                    "observer".into()
                ),
                ("00000000-0000-4000-8000-000000000012".into(), "lead".into())
            ]
        );
    }
}
