use super::*;
use rushdino_agent::caller::Turn;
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
async fn invalid_sends_do_not_queue_partial_messages() {
    let (dir, pool) = pool_with_channels().await;
    let tool = ChannelSendTool::new(
        pool.clone(),
        dir.path().into(),
        Default::default(),
        Default::default(),
    );
    for (args, reason) in [
        (json!({}), "give text, media or buttons"),
        (json!({"channel_id": "vip"}), "give text, media or buttons"),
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
        (
            json!({"text": "x".repeat(1025), "media": {"kind": "photo", "file_id": "id"}}),
            "1024",
        ),
        (
            json!({"list_channels": true, "text": "hi"}),
            "send without it",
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
    let out: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(out["queued"], true, "{out}");
    assert_eq!(out["channel_id"], "vip", "{out}");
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
        .execute_with_context(&office_turn("sales"), json!({"list_channels": true}))
        .await
        .unwrap();
    assert!(
        out.contains("\"vip\"") && out.contains("\"other\""),
        "{out}"
    );
    let own = tool
        .execute_with_context(
            &channel_turn("sales", "vip"),
            json!({"list_channels": true}),
        )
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

#[tokio::test]
async fn channel_media_requires_owner_or_unchanged_image_generated_in_this_turn() {
    use rushdino_agent::images::GeneratedChannelImages;
    use sha2::{Digest, Sha256};
    let (dir, pool) = pool_with_channels().await;
    let workspace = dir
        .path()
        .canonicalize()
        .unwrap()
        .join("agents/sales/workspace");
    std::fs::create_dir_all(&workspace).unwrap();
    let path = workspace.join("generated.png");
    image::RgbImage::new(2, 2).save(&path).unwrap();
    let images = Arc::new(GeneratedChannelImages::default());
    let mut ctx = channel_turn("sales", "vip");
    ctx.workspace_override = Some(workspace.clone());
    ctx.channel_receipt_id = Some("receipt".into());
    ctx.run_pool = Some(pool.clone());
    ctx.generated_channel_images = Some(images.clone());
    let tool = ChannelSendTool::new(
        pool.clone(),
        dir.path().into(),
        Default::default(),
        Default::default(),
    );
    let photo = || json!({"media": {"kind":"photo", "path":"generated.png"}});
    assert!(tool.execute_with_context(&ctx, photo()).await.is_err());
    assert!(tool
        .execute_with_context(
            &ctx,
            json!({"media": {"kind":"photo", "file_id":"private-id"}})
        )
        .await
        .is_err());
    assert!(tool
        .execute_with_context(
            &ctx,
            json!({"media": {"kind":"photo", "url":"https://example.com/image.png"}})
        )
        .await
        .is_ok());
    images.record(
        path.clone(),
        Sha256::digest(std::fs::read(&path).unwrap()).into(),
    );
    assert!(tool.execute_with_context(&ctx, photo()).await.is_ok());
    image::RgbImage::from_pixel(2, 2, image::Rgb([42, 0, 0]))
        .save(&path)
        .unwrap();
    assert!(tool.execute_with_context(&ctx, photo()).await.is_err());
    let mut next_turn = ctx.clone();
    next_turn.generated_channel_images = Some(Arc::new(GeneratedChannelImages::default()));
    assert!(tool
        .execute_with_context(&next_turn, photo())
        .await
        .is_err());
    for sql in [
        "INSERT INTO bot_telegram_connections(agent_id,enabled,allowed_chat_id) VALUES ('sales',1,42)",
        "INSERT INTO channel_messages(id,channel_id,direction,sender_user_id,text,state,bot_id,agent_message_id) VALUES ('in','vip','in','42','hello','routed','sales','receipt')",
        "INSERT INTO agent_messages(id,from_agent,to_agent,content,state,created_at) VALUES ('receipt','channel:vip','sales','hello','processing','now')",
        "INSERT INTO channel_message_turns(inbound_id,bot_id,agent_message_id) VALUES ('in','sales','receipt')",
    ] { sqlx::query(sql).execute(pool.as_ref()).await.unwrap(); }
    assert!(tool.execute_with_context(&ctx, photo()).await.is_ok());
    assert!(tool
        .execute_with_context(
            &ctx,
            json!({"media": {"kind":"photo", "file_id":"private-id"}})
        )
        .await
        .is_ok());
    sqlx::query("UPDATE bot_telegram_connections SET allowed_chat_id=43 WHERE agent_id='sales'")
        .execute(pool.as_ref())
        .await
        .unwrap();
    assert!(tool.execute_with_context(&ctx, photo()).await.is_err());
}

#[tokio::test]
async fn card_too_long_is_rejected_without_queueing() {
    let (dir, pool) = pool_with_channels().await;
    let tool = ChannelSendTool::new(
        pool.clone(),
        dir.path().into(),
        Default::default(),
        Default::default(),
    );
    let error = tool
        .execute_with_context(
            &channel_turn("sales", "vip"),
            json!({
                "text": "x".repeat(4001), "buttons": [[{"text": "Yes", "value": "yes"}]]
            }),
        )
        .await
        .unwrap_err();
    assert!(error.to_string().contains("one message"), "{error}");
    assert!(queued(&pool, "vip").await.is_empty());
}

#[tokio::test]
async fn paired_card_response_is_confined_to_its_dm_and_cannot_send_private_files() {
    let (dir, pool) = pool_with_channels().await;
    let tool = ChannelSendTool::new(
        pool,
        dir.path().into(),
        Default::default(),
        Default::default(),
    );
    let mut ctx = office_turn("sales");
    ctx.telegram_card_dm_id = Some("telegram-dm:sales:42:7".into());
    for (args, expected) in [
        (
            json!({"channel_id":"vip","text":"hello"}),
            "only send to its Telegram DM",
        ),
        (
            json!({"media":{"kind":"photo","path":"private.png"}}),
            "cannot send private files",
        ),
        (
            json!({"media":{"kind":"photo","file_id":"private-id"}}),
            "cannot send private files",
        ),
        (
            json!({"media":{"kind":"photo","url":"https://example.com/photo.png"}}),
            "Telegram is unavailable",
        ),
    ] {
        let error = tool.execute_with_context(&ctx, args).await.unwrap_err();
        assert!(error.to_string().contains(expected), "{error}");
    }
}
