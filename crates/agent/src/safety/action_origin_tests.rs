use super::*;
use std::sync::Arc;

#[tokio::test]
async fn operator_authority_requires_the_current_direct_receipt() {
    let dir = tempfile::tempdir().unwrap();
    let pool = Arc::new(
        rushdino_common::test_db::file_pool(&dir.path().join("data.db"))
            .await
            .unwrap(),
    );
    for sql in [
        "INSERT INTO bots(id,slug) VALUES ('11111111-1111-4111-8111-111111111111','alice'),('22222222-2222-4222-8222-222222222222','pairing')",
        "INSERT INTO bot_telegram_connections(agent_id,enabled,allowed_chat_id) VALUES ('11111111-1111-4111-8111-111111111111',1,NULL),('22222222-2222-4222-8222-222222222222',1,42)",
        "INSERT INTO channels(id,platform,external_chat_id,kind,state,conversation_id) VALUES ('group','telegram','-1','group','active','channel-group')",
        "INSERT INTO channel_seats(channel_id,bot_id,role) VALUES ('group','11111111-1111-4111-8111-111111111111','member')",
        "INSERT INTO channel_messages(id,channel_id,direction,sender_user_id,text,state,bot_id,agent_message_id) VALUES ('in','group','in','42','hello','routed','11111111-1111-4111-8111-111111111111','receipt')",
        "INSERT INTO agent_messages(id,from_agent,to_agent,content,state,created_at) VALUES ('receipt','channel:group','11111111-1111-4111-8111-111111111111','hello','processing','now')",
        "INSERT INTO channel_message_turns(inbound_id,bot_id,agent_message_id) VALUES ('in','11111111-1111-4111-8111-111111111111','receipt')",
    ] { sqlx::query(sql).execute(pool.as_ref()).await.unwrap(); }
    let ctx = ToolExecutionContext {
        actor_id: "11111111-1111-4111-8111-111111111111".into(),
        conversation_id: Some("channel-group".into()),
        channel_receipt_id: Some("receipt".into()),
        run_pool: Some(pool.clone()),
        ..Default::default()
    };
    assert!(channel_request_is_from_operator(&ctx, "group").await);
    let mut delegated = ctx.clone();
    delegated.delegation_depth = 1;
    assert!(!channel_request_is_from_operator(&delegated, "group").await);
    assert!(!channel_request_is_from_operator(&ctx, "other").await);
    for (change, restore) in [
        ("UPDATE channel_messages SET indirect=1", "UPDATE channel_messages SET indirect=0"),
        ("UPDATE channel_messages SET platform_message_id='callback:57'", "UPDATE channel_messages SET platform_message_id='57'"),
        ("UPDATE channel_messages SET sender_user_id='43'", "UPDATE channel_messages SET sender_user_id='42'"),
        ("UPDATE channel_messages SET state='held'", "UPDATE channel_messages SET state='routed'"),
        ("UPDATE channel_messages SET direction='out'", "UPDATE channel_messages SET direction='in'"),
        ("UPDATE channel_seats SET role='observer'", "UPDATE channel_seats SET role='member'"),
        ("UPDATE agent_messages SET state='processed'", "UPDATE agent_messages SET state='processing'"),
        ("UPDATE bot_telegram_connections SET enabled=0 WHERE agent_id='22222222-2222-4222-8222-222222222222'", "UPDATE bot_telegram_connections SET enabled=1 WHERE agent_id='22222222-2222-4222-8222-222222222222'"),
        ("UPDATE bot_telegram_connections SET allowed_chat_id=43 WHERE agent_id='22222222-2222-4222-8222-222222222222'", "UPDATE bot_telegram_connections SET allowed_chat_id=42 WHERE agent_id='22222222-2222-4222-8222-222222222222'"),
        ("INSERT INTO channel_participants(platform,platform_user_id,role) VALUES ('telegram','42','blocked')", "DELETE FROM channel_participants"),
    ] {
        sqlx::query(change).execute(pool.as_ref()).await.unwrap();
        assert!(!channel_request_is_from_operator(&ctx, "group").await, "{change}");
        sqlx::query(restore).execute(pool.as_ref()).await.unwrap();
    }
    sqlx::query("DELETE FROM channel_message_turns")
        .execute(pool.as_ref())
        .await
        .unwrap();
    assert!(channel_request_is_from_operator(&ctx, "group").await);
    sqlx::query("UPDATE channel_messages SET bot_id=NULL")
        .execute(pool.as_ref())
        .await
        .unwrap();
    assert!(!channel_request_is_from_operator(&ctx, "group").await);
}
