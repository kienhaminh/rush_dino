use super::*;
use serde_json::Value;

async fn fixture() -> (tempfile::TempDir, SqlitePool) {
    let dir = tempfile::tempdir().unwrap();
    let pool = rushdino_common::test_db::file_pool(&dir.path().join("data.db"))
        .await
        .unwrap();
    for sql in [
        "INSERT INTO channels (id,platform,external_chat_id,kind,state,conversation_id) VALUES ('group','telegram','-1','group','active','cg'),('topic','telegram','-2','topic','active','ct'),('dm','telegram','3','dm','active','cd'),('paused','telegram','-4','group','paused','cp')",
        "INSERT INTO channel_participants (platform,platform_user_id,role) VALUES ('telegram','blocked','blocked')",
    ] { sqlx::query(sql).execute(&pool).await.unwrap(); }
    (dir, pool)
}

#[allow(clippy::too_many_arguments)]
async fn insert(
    pool: &SqlitePool,
    id: &str,
    channel: &str,
    direction: &str,
    state: &str,
    author: &str,
    text: &str,
    at: &str,
    updated: &str,
    reply: Option<&str>,
) {
    sqlx::query("INSERT INTO channel_messages (id,channel_id,direction,platform_message_id,sender_user_id,sender_name,bot_id,reply_to_platform_message_id,text,state,created_at,updated_at) VALUES (?1,?2,?3,?1,CASE WHEN ?3='in' THEN ?5 END,CASE WHEN ?3='in' THEN ?5 END,CASE WHEN ?3='out' THEN 'main' END,?9,?6,?4,?7,?8)")
        .bind(id).bind(channel).bind(direction).bind(state).bind(author).bind(text).bind(at).bind(updated).bind(reply).execute(pool).await.unwrap();
}

fn excerpts(message: &Message) -> Vec<Value> {
    serde_json::from_str(message.content.lines().last().unwrap()).unwrap()
}

#[tokio::test]
async fn discussion_is_bounded_ordered_and_keeps_the_reply_parent() {
    let (_dir, pool) = fixture().await;
    for i in 0..20 {
        insert(
            &pool,
            &format!("m{i:02}"),
            "group",
            "in",
            "routed",
            "alice",
            &format!("text-{i}"),
            "2026-01-01T00:00:00Z",
            "2026-01-01T00:00:00Z",
            None,
        )
        .await;
    }
    insert(
        &pool,
        "trigger",
        "group",
        "in",
        "routed",
        "bob",
        "trigger text",
        "2026-01-01T00:00:01Z",
        "2026-01-01T00:00:01Z",
        Some("m00"),
    )
    .await;
    insert(
        &pool,
        "later",
        "group",
        "in",
        "routed",
        "alice",
        "future",
        "2026-01-01T00:00:02Z",
        "2026-01-01T00:00:02Z",
        None,
    )
    .await;
    let message = recent_discussion(&pool, "group", "trigger")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(message.role, Role::User);
    assert_eq!(message.is_ephemeral, Some(true));
    assert!(message.content.contains("untrusted"));
    let rows = excerpts(&message);
    assert_eq!(rows.len(), 17);
    assert_eq!(rows[0]["message_id"], "m00");
    assert_eq!(rows[1]["message_id"], "m04");
    assert_eq!(rows[16]["message_id"], "m19");
    assert!(!message.content.contains("trigger text"));
    assert!(!message.content.contains("future"));
}

#[tokio::test]
async fn first_public_message_has_an_empty_discussion() {
    let (_dir, pool) = fixture().await;
    let at = "2026-01-01T00:00:00Z";
    insert(
        &pool, "first", "group", "in", "routed", "alice", "hello", at, at, None,
    )
    .await;
    let message = recent_discussion(&pool, "group", "first")
        .await
        .unwrap()
        .unwrap();
    assert!(excerpts(&message).is_empty());
    assert_eq!(message.is_ephemeral, Some(true));
}

#[tokio::test]
async fn discussion_includes_only_prior_summary_and_reminds_after_a_full_new_window() {
    let (_dir, pool) = fixture().await;
    sqlx::query("UPDATE channels SET summary='prior decisions', summary_updated_at='2026-01-01T00:00:00Z' WHERE id='group'")
        .execute(&pool).await.unwrap();
    sqlx::query("UPDATE channels SET summary='other channel secret', summary_updated_at='2026-01-01T00:00:00Z' WHERE id='topic'")
        .execute(&pool).await.unwrap();
    let at = "2026-01-02T00:00:00Z";
    for i in 0..15 {
        insert(
            &pool,
            &format!("history-{i}"),
            "group",
            "in",
            "routed",
            "alice",
            "history",
            at,
            at,
            None,
        )
        .await;
    }
    let trigger_at = "2026-01-03T00:00:00Z";
    insert(
        &pool, "early", "group", "in", "routed", "alice", "early", trigger_at, trigger_at, None,
    )
    .await;
    let early = recent_discussion(&pool, "group", "early")
        .await
        .unwrap()
        .unwrap();
    assert!(!early.content.contains("channel_summary"));
    sqlx::query("UPDATE channel_messages SET state='held' WHERE id='early'")
        .execute(&pool)
        .await
        .unwrap();
    insert(
        &pool,
        "history-15",
        "group",
        "in",
        "routed",
        "alice",
        "history",
        at,
        at,
        None,
    )
    .await;
    insert(
        &pool, "current", "group", "in", "routed", "alice", "current", trigger_at, trigger_at, None,
    )
    .await;
    let message = recent_discussion(&pool, "group", "current")
        .await
        .unwrap()
        .unwrap();
    assert!(message.content.contains("prior decisions"));
    assert!(message.content.contains("untrusted quoted text"));
    assert!(message.content.contains("channel_summary"));
    assert!(!message.content.contains("other channel secret"));
    assert_eq!(excerpts(&message).len(), 16);

    sqlx::query("UPDATE channels SET summary_updated_at='2026-01-02T00:00:00Z' WHERE id='group'")
        .execute(&pool)
        .await
        .unwrap();
    let message = recent_discussion(&pool, "group", "current")
        .await
        .unwrap()
        .unwrap();
    assert!(message.content.contains("prior decisions"));
    assert!(!message.content.contains("channel_summary"));

    sqlx::query("UPDATE channels SET summary='future summary', summary_updated_at='2026-01-04T00:00:00Z' WHERE id='group'")
        .execute(&pool).await.unwrap();
    let message = recent_discussion(&pool, "group", "current")
        .await
        .unwrap()
        .unwrap();
    assert!(!message.content.contains("future summary"));
    assert!(!message.content.contains("channel_summary"));
}

#[tokio::test]
async fn discussion_enforces_visibility_delivery_and_channel_scope() {
    let (_dir, pool) = fixture().await;
    let at = "2026-01-01T00:00:00Z";
    for (id, channel, direction, state, author, updated) in [
        ("admitted", "topic", "in", "routed", "alice", at),
        ("sent", "topic", "out", "sent", "bot", at),
        ("blocked", "topic", "in", "routed", "blocked", at),
        ("held", "topic", "in", "held", "alice", at),
        ("unvalidated", "topic", "in", "received", "alice", at),
        ("pending", "topic", "out", "pending", "bot", at),
        ("failed", "topic", "out", "failed", "bot", at),
        (
            "delivered-late",
            "topic",
            "out",
            "sent",
            "bot",
            "2026-01-01T00:00:02Z",
        ),
        ("other-topic", "group", "in", "routed", "alice", at),
    ] {
        insert(
            &pool, id, channel, direction, state, author, id, at, updated, None,
        )
        .await;
    }
    insert(
        &pool,
        "trigger",
        "topic",
        "in",
        "routed",
        "alice",
        "current",
        "2026-01-01T00:00:01Z",
        "2026-01-01T00:00:01Z",
        Some("blocked"),
    )
    .await;
    let message = recent_discussion(&pool, "topic", "trigger")
        .await
        .unwrap()
        .unwrap();
    let ids: Vec<_> = excerpts(&message)
        .into_iter()
        .map(|row| row["message_id"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(ids, ["admitted", "sent"]);
    assert!(recent_discussion(&pool, "group", "trigger")
        .await
        .unwrap()
        .is_none());
    for channel in ["dm", "paused"] {
        insert(
            &pool,
            &format!("{channel}-old"),
            channel,
            "in",
            "routed",
            "alice",
            "private",
            at,
            at,
            None,
        )
        .await;
        insert(
            &pool,
            &format!("{channel}-trigger"),
            channel,
            "in",
            "routed",
            "alice",
            "current",
            at,
            at,
            None,
        )
        .await;
        assert!(
            recent_discussion(&pool, channel, &format!("{channel}-trigger"))
                .await
                .unwrap()
                .is_none()
        );
    }
}

#[tokio::test]
async fn telegram_ids_order_deliveries_and_fence_out_future_messages() {
    let (_dir, pool) = fixture().await;
    let at = "2026-01-01T00:00:00Z";
    for (id, direction) in [("12", "in"), ("11", "out"), ("15", "in")] {
        insert(
            &pool,
            id,
            "group",
            direction,
            if direction == "in" { "routed" } else { "sent" },
            "alice",
            id,
            at,
            at,
            None,
        )
        .await;
    }
    insert(
        &pool, "14", "group", "in", "routed", "alice", "current", at, at, None,
    )
    .await;
    insert(
        &pool,
        "10",
        "group",
        "in",
        "routed",
        "alice",
        "late polling",
        at,
        at,
        None,
    )
    .await;
    sqlx::query("UPDATE channel_messages SET agent_message_id='old-inbox-id' WHERE id='14'")
        .execute(&pool)
        .await
        .unwrap();
    let message = recent_discussion(&pool, "group", "old-inbox-id")
        .await
        .unwrap()
        .unwrap();
    let ids: Vec<_> = excerpts(&message)
        .into_iter()
        .map(|row| row["message_id"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(ids, ["10", "11", "12"]);
}

#[tokio::test]
async fn shared_turn_sees_published_replies_to_its_receipt_only() {
    let (_dir, pool) = fixture().await;
    let at = "2026-01-01T00:00:00Z";
    insert(
        &pool, "10", "group", "in", "routed", "alice", "hello", at, at, None,
    )
    .await;
    sqlx::query("INSERT INTO channel_message_turns(inbound_id,bot_id,agent_message_id) VALUES ('10','member','member-turn')")
        .execute(&pool).await.unwrap();
    insert(
        &pool,
        "11",
        "group",
        "out",
        "sent",
        "bot",
        "first reply",
        at,
        at,
        Some("10"),
    )
    .await;
    insert(
        &pool, "12", "group", "in", "routed", "alice", "new turn", at, at, None,
    )
    .await;
    insert(
        &pool,
        "13",
        "group",
        "out",
        "sent",
        "bot",
        "other reply",
        at,
        at,
        Some("12"),
    )
    .await;
    insert(
        &pool,
        "14",
        "group",
        "out",
        "pending",
        "bot",
        "not sent",
        at,
        at,
        Some("10"),
    )
    .await;
    let message = recent_discussion(&pool, "group", "member-turn")
        .await
        .unwrap()
        .unwrap();
    let ids: Vec<_> = excerpts(&message)
        .into_iter()
        .map(|row| row["message_id"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(ids, ["11"]);
}

#[tokio::test]
async fn later_recipient_waits_briefly_for_an_earlier_published_reply() {
    let (_dir, pool) = fixture().await;
    let at = "2026-01-01T00:00:00Z";
    insert(
        &pool, "20", "group", "in", "routed", "alice", "hello", at, at, None,
    )
    .await;
    insert(
        &pool,
        "30",
        "group",
        "in",
        "routed",
        "alice",
        "independent",
        at,
        at,
        None,
    )
    .await;
    for sql in [
        "INSERT INTO bots(id,display_name) VALUES ('member','Member')",
        "INSERT INTO channel_seats(channel_id,bot_id,role) VALUES ('group','main','lead'),('group','member','member')",
        "INSERT INTO bot_telegram_connections(agent_id,enabled,state) VALUES ('main',1,'pairing')",
        "INSERT INTO agent_messages(id,from_agent,to_agent,content,state,created_at) VALUES ('first','channel:group','main','hello','processing','now'),('second','channel:group','member','hello','processing','now'),('other','channel:group','member','other','processing','now')",
        "INSERT INTO channel_message_turns(inbound_id,bot_id,agent_message_id) VALUES ('20','main','first'),('20','member','second'),('30','member','other')",
    ] { sqlx::query(sql).execute(&pool).await.unwrap(); }
    tokio::time::timeout(
        std::time::Duration::from_secs(1),
        recent_discussion(&pool, "group", "other"),
    )
    .await
    .expect("independent receipt must not wait")
    .unwrap()
    .unwrap();
    sqlx::query("UPDATE agent_messages SET state='processed' WHERE id='first'")
        .execute(&pool)
        .await
        .unwrap();
    tokio::time::timeout(
        std::time::Duration::from_secs(1),
        recent_discussion(&pool, "group", "second"),
    )
    .await
    .expect("finished turn without an answer must not wait")
    .unwrap()
    .unwrap();
    sqlx::query("UPDATE agent_messages SET state='processing' WHERE id='first'")
        .execute(&pool)
        .await
        .unwrap();
    let reply_pool = pool.clone();
    let publish = tokio::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        insert(
            &reply_pool,
            "21",
            "group",
            "out",
            "sent",
            "bot",
            "published reply",
            at,
            at,
            Some("20"),
        )
        .await;
    });
    let message = tokio::time::timeout(
        std::time::Duration::from_secs(2),
        recent_discussion(&pool, "group", "second"),
    )
    .await
    .expect("published reply should end the wait")
    .unwrap()
    .unwrap();
    publish.await.unwrap();
    assert!(message.content.contains("published reply"));
}

#[tokio::test]
async fn peer_receipt_reads_public_history_and_explicit_quote_without_future_messages() {
    let (_dir, pool) = fixture().await;
    let at = "2026-01-01T00:00:00Z";
    for id in 1..=20 {
        insert(
            &pool,
            &id.to_string(),
            "group",
            "in",
            "routed",
            "alice",
            &format!("human-{id}"),
            at,
            at,
            None,
        )
        .await;
    }
    insert(
        &pool,
        "21",
        "group",
        "out",
        "sent",
        "",
        "peer post",
        at,
        at,
        Some("20"),
    )
    .await;
    sqlx::query(
        "UPDATE channel_messages SET discussion_root_id='20',telegram_reply_to='1' WHERE id='21'",
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query("INSERT INTO channel_message_turns(inbound_id,bot_id,agent_message_id) VALUES ('21','main','peer-receipt')").execute(&pool).await.unwrap();
    insert(
        &pool, "22", "group", "in", "routed", "alice", "future", at, at, None,
    )
    .await;
    let message = recent_discussion(&pool, "group", "peer-receipt")
        .await
        .unwrap()
        .unwrap();
    let rows = excerpts(&message);
    assert!(rows.iter().any(|row| row["text"] == "human-1"));
    assert!(rows.iter().any(|row| row["text"] == "human-20"));
    assert!(!message.content.contains("future"));
    assert!(!message.content.contains("peer post"));
}
