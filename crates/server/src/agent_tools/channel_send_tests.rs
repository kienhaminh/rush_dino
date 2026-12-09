use super::*;
use rushdino_agent::{
    runtime_context::{RootChat, ToolExecutionContext},
    tool_contract::Tool,
};

async fn pool_with_channels() -> (tempfile::TempDir, Arc<SqlitePool>) {
    let dir = tempfile::tempdir().unwrap();
    let pool = Arc::new(
        rushdino_common::test_db::file_pool(&dir.path().join("data.db"))
            .await
            .unwrap(),
    );
    for sql in [
        "INSERT OR IGNORE INTO bots (id, display_name) VALUES ('sales', 'Sales')",
        "INSERT OR IGNORE INTO bots (id, display_name) VALUES ('watcher', 'Watcher')",
        "INSERT INTO channels (id, platform, external_chat_id, kind, title, state, conversation_id) \
         VALUES ('vip', 'telegram', '-100', 'group', 'VIP', 'active', 'channel-vip')",
        "INSERT INTO channels (id, platform, external_chat_id, kind, title, state, conversation_id) \
         VALUES ('other', 'telegram', '-200', 'group', 'Other', 'active', 'channel-other')",
        "INSERT INTO channels (id, platform, external_chat_id, kind, title, state, conversation_id) \
         VALUES ('held', 'telegram', '-300', 'group', 'Held', 'pending', 'channel-held')",
        "INSERT INTO channel_seats (channel_id, bot_id, role) VALUES ('vip', 'sales', 'lead')",
        "INSERT INTO channel_seats (channel_id, bot_id, role) VALUES ('other', 'sales', 'lead')",
        "INSERT INTO channel_seats (channel_id, bot_id, role) VALUES ('held', 'sales', 'lead')",
        "INSERT INTO channel_seats (channel_id, bot_id, role) VALUES ('vip', 'watcher', 'observer')",
    ] {
        sqlx::query(sql).execute(pool.as_ref()).await.unwrap();
    }
    (dir, pool)
}

fn office_turn(actor: &str) -> ToolExecutionContext {
    ToolExecutionContext {
        actor_id: actor.to_owned(),
        conversation_id: Some("desktop".to_owned()),
        turn: Turn::Agent,
        ..Default::default()
    }
}

fn channel_turn(actor: &str, channel: &str) -> ToolExecutionContext {
    ToolExecutionContext {
        actor_id: actor.to_owned(),
        conversation_id: Some(format!("inbox-{actor}@channel-{channel}")),
        root_chat: Some(RootChat {
            session_id: Some(format!("channel-{channel}")),
            conversation_id: format!("channel-{channel}"),
        }),
        turn: Turn::Agent,
        ..Default::default()
    }
}

async fn queued(pool: &SqlitePool, channel: &str) -> Vec<(String, String)> {
    sqlx::query_as(
        "SELECT bot_id, text FROM channel_messages WHERE channel_id = ?1 AND direction = 'out' AND state = 'pending'",
    )
    .bind(channel)
    .fetch_all(pool)
    .await
    .unwrap()
}

#[tokio::test]
async fn invalid_captions_do_not_queue_partial_messages() {
    let (dir, pool) = pool_with_channels().await;
    let tool = ChannelSendTool::new(
        pool.clone(),
        dir.path().into(),
        Default::default(),
        Default::default(),
    );
    for (args, reason) in [
        (
            json!({"caption": "missing attachment"}),
            "requires a media attachment",
        ),
        (
            json!({"caption": "one", "text": "two", "media": {"kind": "video", "file_id": "id"}}),
            "different messages",
        ),
        (
            json!({"caption": "x".repeat(1025), "media": {"kind": "photo", "file_id": "id"}}),
            "1024",
        ),
    ] {
        let err = tool
            .execute_with_context(&channel_turn("sales", "vip"), args)
            .await
            .unwrap_err();
        assert!(err.to_string().contains(reason), "{err}");
    }
    assert!(queued(&pool, "vip").await.is_empty());
}

#[tokio::test]
async fn an_office_turn_posts_into_a_seated_channel() {
    let (dir, pool) = pool_with_channels().await;
    let tool = ChannelSendTool::new(
        pool.clone(),
        dir.path().into(),
        Default::default(),
        Default::default(),
    );
    let out = tool
        .execute_with_context(
            &office_turn("sales"),
            json!({ "channel_id": "vip", "text": "New delivery date: Friday" }),
        )
        .await
        .unwrap();
    assert!(out.contains("\"queued\":true"), "{out}");
    assert_eq!(
        queued(&pool, "vip").await,
        [("sales".to_owned(), "New delivery date: Friday".to_owned())]
    );
}

#[tokio::test]
async fn listing_shows_only_the_callers_seats() {
    let (dir, pool) = pool_with_channels().await;
    let tool = ChannelSendTool::new(
        pool,
        dir.path().into(),
        Default::default(),
        Default::default(),
    );
    let out = tool
        .execute_with_context(&office_turn("sales"), json!({}))
        .await
        .unwrap();
    assert!(
        out.contains("\"vip\"") && out.contains("\"other\""),
        "{out}"
    );
    let own = tool
        .execute_with_context(&channel_turn("sales", "vip"), json!({}))
        .await
        .unwrap();
    assert!(
        own.contains("\"vip\"") && !own.contains("\"other\""),
        "{own}"
    );
}

#[tokio::test]
async fn a_channel_turn_cannot_post_into_another_channel() {
    let (dir, pool) = pool_with_channels().await;
    let tool = ChannelSendTool::new(
        pool.clone(),
        dir.path().into(),
        Default::default(),
        Default::default(),
    );
    for args in [
        json!({ "channel_id": "other", "text": "leak" }),
        json!({ "channel_id": "paired_dm", "media": { "kind": "photo", "file_id": "id" } }),
    ] {
        let err = tool
            .execute_with_context(&channel_turn("sales", "vip"), args)
            .await
            .unwrap_err();
        assert!(err.to_string().contains("same channel"), "{err}");
    }
    assert!(queued(&pool, "other").await.is_empty());
}

#[tokio::test]
async fn observers_unseated_bots_and_inactive_channels_are_refused() {
    let (dir, pool) = pool_with_channels().await;
    let tool = ChannelSendTool::new(
        pool.clone(),
        dir.path().into(),
        Default::default(),
        Default::default(),
    );
    for (actor, channel, expected) in [
        ("watcher", "vip", "observer"),
        ("watcher", "other", "no seat"),
        ("sales", "held", "pending"),
    ] {
        let err = tool
            .execute_with_context(
                &office_turn(actor),
                json!({ "channel_id": channel, "text": "hi" }),
            )
            .await
            .unwrap_err();
        assert!(
            err.to_string().contains(expected),
            "{actor}/{channel}: {err}"
        );
    }
    let background = tool
        .execute_with_context(
            &ToolExecutionContext {
                turn: Turn::Background,
                ..office_turn("sales")
            },
            json!({ "channel_id": "vip", "text": "hi" }),
        )
        .await
        .unwrap_err();
    assert!(background.to_string().contains("background"));
}
