use super::*;
use rushdino_agent::caller::TurnAuthority;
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
        "INSERT INTO bots (id, slug, display_name) VALUES ('00000000-0000-4000-8000-000000000011', 'sales', 'Sales')",
        "INSERT INTO bots (id, slug, display_name) VALUES ('00000000-0000-4000-8000-000000000013', 'watcher', 'Watcher')",
        "INSERT INTO channels (id, platform, external_chat_id, kind, title, state, conversation_id) \
         VALUES ('vip', 'telegram', '-100', 'group', 'VIP', 'active', 'channel-vip')",
        "INSERT INTO channels (id, platform, external_chat_id, kind, title, state, conversation_id) \
         VALUES ('other', 'telegram', '-200', 'group', 'Other', 'active', 'channel-other')",
        "INSERT INTO channels (id, platform, external_chat_id, kind, title, state, conversation_id) \
         VALUES ('held', 'telegram', '-300', 'group', 'Held', 'pending', 'channel-held')",
        "INSERT INTO channel_seats (channel_id, bot_id, role) VALUES ('vip', '00000000-0000-4000-8000-000000000011', 'lead')",
        "INSERT INTO channel_seats (channel_id, bot_id, role) VALUES ('other', '00000000-0000-4000-8000-000000000011', 'lead')",
        "INSERT INTO channel_seats (channel_id, bot_id, role) VALUES ('held', '00000000-0000-4000-8000-000000000011', 'lead')",
        "INSERT INTO channel_seats (channel_id, bot_id, role) VALUES ('vip', '00000000-0000-4000-8000-000000000013', 'observer')",
    ] {
        sqlx::query(sql).execute(pool.as_ref()).await.unwrap();
    }
    (dir, pool)
}

fn office_turn(actor: &str) -> ToolExecutionContext {
    ToolExecutionContext {
        actor_id: actor.to_owned(),
        conversation_id: Some("desktop".to_owned()),
        turn: TurnAuthority::Agent,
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
        turn: TurnAuthority::Agent,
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
        (
            json!({"text": "x".repeat(4001), "buttons": [[{"text": "Yes", "value": "yes"}]]}),
            "one message",
        ),
    ] {
        let err = tool
            .execute_with_context(
                &channel_turn("00000000-0000-4000-8000-000000000011", "vip"),
                args,
            )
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
            &office_turn("00000000-0000-4000-8000-000000000011"),
            json!({ "channel_id": "vip", "text": "New delivery date: Friday" }),
        )
        .await
        .unwrap();
    let out: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(out["queued"], true, "{out}");
    assert_eq!(out["channel_id"], "vip", "{out}");
    assert_eq!(
        queued(&pool, "vip").await,
        [(
            "00000000-0000-4000-8000-000000000011".to_owned(),
            "New delivery date: Friday".to_owned()
        )]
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
        .execute_with_context(
            &office_turn("00000000-0000-4000-8000-000000000011"),
            json!({"list_channels": true}),
        )
        .await
        .unwrap();
    assert!(
        out.contains("\"vip\"") && out.contains("\"other\""),
        "{out}"
    );
    let own = tool
        .execute_with_context(
            &channel_turn("00000000-0000-4000-8000-000000000011", "vip"),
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
            .execute_with_context(
                &channel_turn("00000000-0000-4000-8000-000000000011", "vip"),
                args,
            )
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
        ("00000000-0000-4000-8000-000000000013", "vip", "observer"),
        ("00000000-0000-4000-8000-000000000013", "other", "no seat"),
        ("00000000-0000-4000-8000-000000000011", "held", "pending"),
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
                turn: TurnAuthority::Background,
                ..office_turn("00000000-0000-4000-8000-000000000011")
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
        .join("agents/00000000-0000-4000-8000-000000000011/workspace");
    std::fs::create_dir_all(&workspace).unwrap();
    let path = workspace.join("generated.png");
    image::RgbImage::new(2, 2).save(&path).unwrap();
    let images = Arc::new(GeneratedChannelImages::default());
    let mut ctx = channel_turn("00000000-0000-4000-8000-000000000011", "vip");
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
        "INSERT INTO bot_telegram_connections(agent_id,enabled,allowed_chat_id) VALUES ('00000000-0000-4000-8000-000000000011',1,42)",
        "INSERT INTO channel_messages(id,channel_id,direction,sender_user_id,text,state,bot_id,agent_message_id) VALUES ('in','vip','in','42','hello','routed','00000000-0000-4000-8000-000000000011','receipt')",
        "INSERT INTO bot_messages(id,from_agent,to_agent,content,state,created_at) VALUES ('receipt','channel:vip','00000000-0000-4000-8000-000000000011','hello','processing','now')",
        "INSERT INTO channel_message_turns(inbound_id,bot_id,agent_message_id) VALUES ('in','00000000-0000-4000-8000-000000000011','receipt')",
    ] { sqlx::query(sql).execute(pool.as_ref()).await.unwrap(); }
    assert!(tool.execute_with_context(&ctx, photo()).await.is_ok());
    assert!(tool
        .execute_with_context(
            &ctx,
            json!({"media": {"kind":"photo", "file_id":"private-id"}})
        )
        .await
        .is_ok());
    sqlx::query("UPDATE bot_telegram_connections SET allowed_chat_id=43 WHERE agent_id='00000000-0000-4000-8000-000000000011'")
        .execute(pool.as_ref())
        .await
        .unwrap();
    assert!(tool.execute_with_context(&ctx, photo()).await.is_err());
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
    let mut ctx = office_turn("00000000-0000-4000-8000-000000000011");
    ctx.telegram_card_dm_id = Some("telegram-dm:00000000-0000-4000-8000-000000000011:42:7".into());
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

#[tokio::test]
async fn immediate_messages_are_scoped_and_edits_require_own_delivery_receipts() {
    use crate::channels::{ChannelPlatform, ChannelPlatformRegistry, DeliveryError};
    use std::collections::{HashMap, HashSet};
    struct Telegram;
    #[async_trait::async_trait]
    impl ChannelPlatform for Telegram {
        fn id(&self) -> &'static str {
            "telegram"
        }
        fn max_message_len(&self) -> usize {
            4000
        }
        fn format_hint(&self) -> String {
            String::new()
        }
        fn telegram_account_id(&self, _: &str) -> Option<u64> {
            Some(123)
        }
        async fn deliver(
            &self,
            _: &str,
            _: &str,
            _: &str,
            _: Option<&str>,
            _: &str,
        ) -> std::result::Result<Option<String>, DeliveryError> {
            unreachable!()
        }
        async fn send_interactive(
            &self,
            _: &str,
            _: u64,
            _: &str,
            _: &str,
            _: Option<&str>,
            _: &str,
        ) -> std::result::Result<String, DeliveryError> {
            Ok("99".into())
        }
        async fn edit_text(
            &self,
            _: &str,
            _: u64,
            _: &str,
            _: &str,
            _: &str,
        ) -> std::result::Result<(), DeliveryError> {
            Ok(())
        }
        async fn set_pin(
            &self,
            _: &str,
            _: u64,
            _: &str,
            _: &str,
            _: bool,
        ) -> std::result::Result<(), DeliveryError> {
            Ok(())
        }
        async fn send_poll(
            &self,
            _: &str,
            _: u64,
            _: &str,
            _: &str,
            _: &str,
            _: &[String],
        ) -> std::result::Result<String, DeliveryError> {
            Ok("101".into())
        }
        async fn resolve_bot_usernames(
            &self,
            _: &SqlitePool,
            _: &[String],
        ) -> Result<HashMap<String, String>> {
            Ok(HashMap::new())
        }
        async fn is_operator(&self, _: &SqlitePool, _: &str) -> Result<bool> {
            Ok(false)
        }
        async fn operator_user_ids(&self, _: &SqlitePool) -> Result<HashSet<String>> {
            Ok(HashSet::new())
        }
    }
    let (dir, pool) = pool_with_channels().await;
    let mut registry = ChannelPlatformRegistry::new();
    registry.register(Arc::new(Telegram));
    let platforms: ChannelPlatformSlot = Default::default();
    assert!(platforms.set(Arc::new(registry)).is_ok());
    let tool = ChannelSendTool::new(
        pool.clone(),
        dir.path().into(),
        platforms,
        Default::default(),
    );
    let turn = channel_turn("00000000-0000-4000-8000-000000000011", "vip");
    let sent: Value = serde_json::from_str(
        &tool
            .execute_with_context(&turn, json!({"text":"Starting", "deliver_now":true}))
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(sent["message_id"], "99");
    let edited: Value = serde_json::from_str(
        &tool
            .execute_with_context(&turn, json!({"text":"Finished", "edit_message_id":"99"}))
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(edited["edited"], true);
    let text: String =
        sqlx::query_scalar("SELECT text FROM channel_messages WHERE platform_message_id='99'")
            .fetch_one(pool.as_ref())
            .await
            .unwrap();
    assert_eq!(text, "Finished");
    assert!(tool
        .execute_with_context(&turn, json!({"text":"No", "edit_message_id":"98"}))
        .await
        .is_err());
    assert!(tool
        .execute_with_context(
            &channel_turn("00000000-0000-4000-8000-000000000011", "other"),
            json!({"text":"No", "edit_message_id":"99"})
        )
        .await
        .is_err());
    assert!(tool
        .execute_with_context(
            &office_turn("00000000-0000-4000-8000-000000000011"),
            json!({"channel_id":"vip", "text":"No", "deliver_now":true})
        )
        .await
        .is_err());
    assert!(tool
        .execute_with_context(&turn, json!({"text":"No", "reply_to_message_id":"98"}))
        .await
        .is_err());
    for args in [
        json!({"text":"Choose", "poll_options":["yes"]}),
        json!({"text":"Choose", "poll_options":["yes", " yes "]}),
        json!({"text":"Choose", "poll_options":["yes", "no"], "deliver_now":true}),
        json!({"text":"Choose", "poll_options":["yes", "no"]}),
    ] {
        assert!(tool.execute_with_context(&turn, args).await.is_err());
    }
    for sql in [
        "UPDATE bots SET inbox_enabled=1 WHERE id='00000000-0000-4000-8000-000000000011'",
        "INSERT INTO bot_telegram_connections(agent_id,enabled) VALUES ('00000000-0000-4000-8000-000000000011',1)",
        "INSERT INTO channel_messages(id,channel_id,direction,platform_message_id,sender_user_id,text,state,bot_id) VALUES ('trigger','vip','in','12','42','hello','routed','00000000-0000-4000-8000-000000000011')",
        "INSERT INTO bot_messages(id,from_agent,to_agent,content,state,created_at,kind) VALUES ('receipt','channel:vip','00000000-0000-4000-8000-000000000011','hello','processing','now','request')",
        "INSERT INTO channel_message_turns(inbound_id,bot_id,agent_message_id) VALUES ('trigger','00000000-0000-4000-8000-000000000011','receipt')",
    ] { sqlx::query(sql).execute(pool.as_ref()).await.unwrap(); }
    let mut live_turn = turn.clone();
    live_turn.channel_receipt_id = Some("receipt".into());
    let result: Value = serde_json::from_str(
        &tool
            .execute_with_context(
                &live_turn,
                json!({"text":"Choose", "poll_options":["yes", "no"]}),
            )
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(result["message_id"], "101");
    let mut operator_turn = live_turn.clone();
    operator_turn.run_pool = Some(pool.clone());
    assert!(tool
        .execute_with_context(&operator_turn, json!({"pin_message_id":"12"}))
        .await
        .is_err());
    sqlx::query("UPDATE bot_telegram_connections SET allowed_chat_id=42 WHERE agent_id='00000000-0000-4000-8000-000000000011'")
        .execute(pool.as_ref())
        .await
        .unwrap();
    let pinned: Value = serde_json::from_str(
        &tool
            .execute_with_context(&operator_turn, json!({"pin_message_id":"12"}))
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(pinned["pinned"], true);
    let unpinned: Value = serde_json::from_str(
        &tool
            .execute_with_context(&operator_turn, json!({"unpin_message_id":"12"}))
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(unpinned["unpinned"], true);
    for args in [
        json!({"pin_message_id":"98"}),
        json!({"pin_message_id":"0"}),
        json!({"pin_message_id":"12", "unpin_message_id":"12"}),
        json!({"pin_message_id":"12", "text":"hello"}),
        json!({"pin_message_id":"12", "list_channels":true}),
    ] {
        assert!(tool
            .execute_with_context(&operator_turn, args)
            .await
            .is_err());
    }
    let mut delegated = operator_turn.clone();
    delegated.delegation_depth = 1;
    assert!(tool
        .execute_with_context(&delegated, json!({"pin_message_id":"12"}))
        .await
        .is_err());
    sqlx::query("UPDATE channel_messages SET indirect=1 WHERE id='trigger'")
        .execute(pool.as_ref())
        .await
        .unwrap();
    assert!(tool
        .execute_with_context(&operator_turn, json!({"unpin_message_id":"12"}))
        .await
        .is_err());
    sqlx::query("UPDATE channel_messages SET indirect=0 WHERE id='trigger'")
        .execute(pool.as_ref())
        .await
        .unwrap();
    sqlx::query(
        "UPDATE channel_seats SET role='observer' WHERE channel_id='vip' AND bot_id='00000000-0000-4000-8000-000000000011'",
    )
    .execute(pool.as_ref())
    .await
    .unwrap();
    assert!(tool
        .execute_with_context(&operator_turn, json!({"pin_message_id":"12"}))
        .await
        .is_err());
}

#[tokio::test]
async fn posts_to_shared_chats_are_checked_and_the_operators_dm_is_not() {
    let (dir, pool) = pool_with_channels().await;
    let tool = ChannelSendTool::new(
        pool,
        dir.path().into(),
        Default::default(),
        Default::default(),
    );
    let post = json!({
        "text": "Notes: https://notes.example/q4",
        "caption": "call +84901234567",
        "media": {"url": "https://cdn.example/a.png"},
        "buttons": [[{"text": "Docs", "url": "https://docs.example"}, {"text": "Yes", "value": "yes"}]],
        "poll_options": ["Mail ann@example.com", "Skip"]
    });
    let outbound = Tool::outbound_text(&tool, &channel_turn("sales", "vip"), &post).unwrap();
    for part in [
        "https://notes.example/q4",
        "+84901234567",
        "https://cdn.example/a.png",
        "https://docs.example",
        "ann@example.com",
    ] {
        assert!(outbound.contains(part), "{part} missing from {outbound}");
    }
    // Into a named channel from anywhere, including the desktop.
    let mut named = post.clone();
    named["channel_id"] = json!("vip");
    assert!(Tool::outbound_text(&tool, &office_turn("sales"), &named).is_some());
    // The operator's own paired DM, by name or as the current chat, is not checked.
    let mut dm = post.clone();
    dm["channel_id"] = json!("paired_dm");
    assert_eq!(
        Tool::outbound_text(&tool, &channel_turn("sales", "vip"), &dm),
        None
    );
    let dm_turn = ToolExecutionContext {
        conversation_id: Some("inbox-sales@telegram-dm:sales:1:777".to_owned()),
        ..office_turn("sales")
    };
    assert_eq!(Tool::outbound_text(&tool, &dm_turn, &post), None);
    // Nothing to show: nothing to check.
    assert_eq!(
        Tool::outbound_text(
            &tool,
            &channel_turn("sales", "vip"),
            &json!({"pin_message_id": "9"})
        ),
        None
    );
}

#[tokio::test]
async fn delivery_choice_and_reaction_modes_validate_exclusivity_and_live_receipt() {
    let dir = tempfile::tempdir().unwrap();
    let pool = Arc::new(
        rushdino_common::test_db::file_pool(&dir.path().join("data.db"))
            .await
            .unwrap(),
    );
    for sql in [
        "INSERT INTO bots (id,slug,display_name) VALUES ('11111111-1111-4111-8111-111111111111','alice','Alice'),('22222222-2222-4222-8222-222222222222','bob','Bob'),('33333333-3333-4333-8333-333333333333','watch','Watch')",
        "INSERT INTO bot_telegram_connections (agent_id,enabled) VALUES ('11111111-1111-4111-8111-111111111111',1),('22222222-2222-4222-8222-222222222222',1),('33333333-3333-4333-8333-333333333333',1)",
        "INSERT INTO channels (id,platform,external_chat_id,kind,state,conversation_id) VALUES ('group','telegram','-1','group','active','channel-group'),('other','telegram','-2','group','active','channel-other')",
        "INSERT INTO channel_seats (channel_id,bot_id,role) VALUES ('group','11111111-1111-4111-8111-111111111111','lead'),('group','22222222-2222-4222-8222-222222222222','member'),('group','33333333-3333-4333-8333-333333333333','observer')",
        "INSERT INTO channel_messages (id,channel_id,direction,platform_message_id,sender_user_id,text,state) VALUES ('trigger','group','in','12','human','hi','routed'),('other-msg','other','in','13','human','private','routed')",
        "INSERT INTO bot_messages (id,from_agent,to_agent,content,state,created_at) VALUES ('receipt','channel:group','11111111-1111-4111-8111-111111111111','hi','processing','now')",
        "INSERT INTO channel_message_turns (inbound_id,bot_id,agent_message_id) VALUES ('trigger','11111111-1111-4111-8111-111111111111','receipt')",
    ] {
        sqlx::query(sql).execute(pool.as_ref()).await.unwrap();
    }
    let tool = ChannelSendTool::new(
        pool.clone(),
        dir.path().into(),
        Default::default(),
        Default::default(),
    );
    let ctx = ToolExecutionContext {
        actor_id: "11111111-1111-4111-8111-111111111111".into(),
        conversation_id: Some("channel-group".into()),
        channel_receipt_id: Some("receipt".into()),
        channel_group: true,
        turn: TurnAuthority::Agent,
        ..Default::default()
    };

    // Combining react_emoji or next_bot_id with post fields is rejected.
    assert!(tool
        .execute_with_context(&ctx, json!({"react_emoji": "👍", "text": "hi"}))
        .await
        .is_err());
    assert!(tool
        .execute_with_context(
            &ctx,
            json!({"next_bot_id": "22222222-2222-4222-8222-222222222222", "text": "hi"})
        )
        .await
        .is_err());
    assert!(tool
        .execute_with_context(&ctx, json!({"list_channels": true, "react_emoji": "👍"}))
        .await
        .is_err());

    // Delivery choice mode works without post fields and binds to the live receipt.
    let res = tool
        .execute_with_context(
            &ctx,
            json!({"next_bot_id": "22222222-2222-4222-8222-222222222222", "reply_to_message_id": "12"}),
        )
        .await
        .unwrap();
    let val: Value = serde_json::from_str(&res).unwrap();
    assert_eq!(val["saved"], true);
    let read = || async {
        sqlx::query_as::<_, (Option<String>, Option<String>)>(
            "SELECT next_bot_id, reply_to_message_id FROM channel_delivery_choices WHERE receipt_id='receipt'",
        )
        .fetch_one(pool.as_ref())
        .await
        .unwrap()
    };
    assert_eq!(
        read().await,
        (
            Some("22222222-2222-4222-8222-222222222222".into()),
            Some("12".into())
        )
    );
    // Reply-to alone updates delivery choice without posting.
    tool.execute_with_context(&ctx, json!({"reply_to_message_id": "12"}))
        .await
        .unwrap();
    assert_eq!(read().await, (None, Some("12".into())));
    // Invalid target or missing receipt is rejected.
    for args in [
        json!({"next_bot_id": "11111111-1111-4111-8111-111111111111"}),
        json!({"next_bot_id": "33333333-3333-4333-8333-333333333333"}),
        json!({"reply_to_message_id": "13"}),
    ] {
        assert!(tool.execute_with_context(&ctx, args).await.is_err());
    }
    let no_receipt = ToolExecutionContext {
        channel_receipt_id: None,
        ..ctx.clone()
    };
    assert!(tool
        .execute_with_context(&no_receipt, json!({"reply_to_message_id": "12"}))
        .await
        .is_err());
}
