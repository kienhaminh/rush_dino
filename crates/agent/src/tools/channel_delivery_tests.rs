use super::*;
use crate::tool_contract::Tool;
use rushdino_common::AppError;
use serde_json::json;

#[tokio::test]
async fn delivery_choice_is_bound_to_live_receipt_and_visible_topic() {
    let dir = tempfile::tempdir().unwrap();
    let pool = Arc::new(
        rushdino_common::test_db::file_pool(&dir.path().join("data.db"))
            .await
            .unwrap(),
    );
    for sql in [
        "INSERT INTO bots (id,display_name) VALUES ('alice','Alice'),('bob','Bob'),('watch','Watch'),('disabled','Disabled')",
        "UPDATE bots SET inbox_enabled=0 WHERE id='disabled'",
        "INSERT INTO bot_telegram_connections (agent_id,enabled) VALUES ('alice',1),('bob',1),('watch',1),('disabled',1)",
        "INSERT INTO channels (id,platform,external_chat_id,kind,state,conversation_id) VALUES ('group','telegram','-1','group','active','channel-group'),('other','telegram','-2','group','active','channel-other')",
        "INSERT INTO channel_seats (channel_id,bot_id,role) VALUES ('group','alice','lead'),('group','bob','member'),('group','watch','observer'),('group','disabled','member')",
        "INSERT INTO channel_messages (id,channel_id,direction,platform_message_id,sender_user_id,text,state) VALUES ('trigger','group','in','12','human','hi','routed'),('other-msg','other','in','13','human','private','routed')",
        "INSERT INTO agent_messages (id,from_agent,to_agent,content,state,created_at) VALUES ('receipt','channel:group','alice','hi','processing','now')",
        "INSERT INTO channel_message_turns (inbound_id,bot_id,agent_message_id) VALUES ('trigger','alice','receipt')",
    ] { sqlx::query(sql).execute(pool.as_ref()).await.unwrap(); }
    let tool = ChannelDeliveryTool::new(pool.clone());
    let ctx = ToolContext {
        actor_id: "alice".into(),
        conversation_id: Some("channel-group".into()),
        channel_receipt_id: Some("receipt".into()),
        channel_group: true,
        ..Default::default()
    };
    tool.execute_with_context(
        &ctx,
        json!({"next_bot_id":"bob", "reply_to_message_id":"12"}),
    )
    .await
    .unwrap();
    let read = || async {
        sqlx::query_as::<_, (Option<String>,Option<String>)>("SELECT next_bot_id, reply_to_message_id FROM channel_delivery_choices WHERE receipt_id='receipt'").fetch_one(pool.as_ref()).await.unwrap()
    };
    assert_eq!(read().await, (Some("bob".into()), Some("12".into())));
    for args in [
        json!({"next_bot_id":"alice"}),
        json!({"next_bot_id":"watch"}),
        json!({"next_bot_id":"disabled"}),
        json!({"next_bot_id":"missing"}),
        json!({"reply_to_message_id":"13"}),
        json!({"reply_to_message_id":"0"}),
    ] {
        assert!(tool.execute_with_context(&ctx, args).await.is_err());
    }
    assert_eq!(read().await, (Some("bob".into()), Some("12".into())));
    tool.execute_with_context(&ctx, json!({"reply_to_message_id":"12"}))
        .await
        .unwrap();
    assert_eq!(read().await, (None, Some("12".into())));
    tool.execute_with_context(&ctx, json!({})).await.unwrap();
    assert_eq!(read().await, (None, None));
    let wrong_actor = ToolContext {
        actor_id: "bob".into(),
        ..ctx.clone()
    };
    assert!(tool
        .execute_with_context(&wrong_actor, json!({}))
        .await
        .is_err());
    let no_receipt = ToolContext {
        channel_receipt_id: None,
        ..ctx.clone()
    };
    assert!(matches!(
        tool.execute_with_context(&no_receipt, json!({})).await,
        Err(AppError::Refused {
            code: "channel_delivery_not_available",
            ..
        })
    ));
    assert!(Tool::offered(&tool, &ctx) && !Tool::offered(&tool, &no_receipt));
    let dm = ToolContext {
        channel_group: false,
        ..ctx.clone()
    };
    assert!(!Tool::offered(&tool, &dm));
    sqlx::query("UPDATE agent_messages SET state='processed' WHERE id='receipt'")
        .execute(pool.as_ref())
        .await
        .unwrap();
    assert!(tool.execute_with_context(&ctx, json!({})).await.is_err());
    sqlx::query("UPDATE agent_messages SET state='processing' WHERE id='receipt'")
        .execute(pool.as_ref())
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO channel_messages (id,channel_id,direction,platform_message_id,sender_user_id,text,state)
         VALUES ('root','group','in','11','human','Introduce yourselves','routed')",
    )
    .execute(pool.as_ref())
    .await
    .unwrap();
    sqlx::query(
        "UPDATE channel_messages SET direction='out',state='sent',bot_id='bob',next_bot_id='alice',discussion_root_id='root' WHERE id='trigger'",
    )
    .execute(pool.as_ref())
    .await
    .unwrap();
    tool.execute_with_context(&ctx, json!({"reply_to_message_id":"12"}))
        .await
        .unwrap();
    assert_eq!(read().await, (None, Some("12".into())));
}
