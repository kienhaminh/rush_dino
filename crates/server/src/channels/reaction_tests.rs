use super::*;
use rushdino_agent::caller::TurnAuthority;

#[test]
fn validates_a_single_native_reaction() {
    assert_eq!(standard_emoji("❤️").unwrap(), "❤");
    assert_eq!(standard_emoji("❤️‍🔥").unwrap(), "❤‍🔥");
    for invalid in ["", "nice!", "👍🔥", "👍🏽", "⭐"] {
        assert!(standard_emoji(invalid).is_err(), "{invalid}");
    }
}

#[tokio::test]
async fn only_the_processing_speaking_seat_can_react_to_its_visible_human_message() {
    let pool = rushdino_common::test_db::memory_pool().await.unwrap();
    for sql in [
        "INSERT INTO bots(id,slug) VALUES ('00000000-0000-4000-8000-000000000016','egg'),('00000000-0000-4000-8000-000000000017','zu')",
        "INSERT INTO bot_telegram_connections(agent_id,enabled) VALUES ('00000000-0000-4000-8000-000000000016',1),('00000000-0000-4000-8000-000000000017',1)",
        "INSERT INTO channels(id,platform,external_chat_id,external_thread_id,kind,state,conversation_id)
         VALUES ('topic','telegram','-42','7','topic','active','channel-topic')",
        "INSERT INTO channel_seats(channel_id,bot_id,role) VALUES ('topic','00000000-0000-4000-8000-000000000016','member'),('topic','00000000-0000-4000-8000-000000000017','lead')",
        "INSERT INTO channel_messages(id,channel_id,direction,platform_message_id,sender_user_id,text,state)
         VALUES ('post','topic','in','102','43','hello','routed')",
        "INSERT INTO bot_messages(id,from_agent,to_agent,content,state,created_at)
         VALUES ('turn','channel:topic','00000000-0000-4000-8000-000000000016','hello','processing','now')",
        "INSERT INTO channel_message_turns(inbound_id,bot_id,agent_message_id) VALUES ('post','00000000-0000-4000-8000-000000000016','turn')",
    ] {
        sqlx::query(sql).execute(&pool).await.unwrap();
    }
    let ctx = ToolContext {
        actor_id: "00000000-0000-4000-8000-000000000016".into(),
        conversation_id: Some("inbox-00000000-0000-4000-8000-000000000016@channel-topic".into()),
        channel_receipt_id: Some("turn".into()),
        ..Default::default()
    };
    assert_eq!(
        reaction_target(&pool, &ctx).await.unwrap(),
        ("-42".into(), "102".into())
    );
    for invalid in [
        ToolContext {
            actor_id: "00000000-0000-4000-8000-000000000017".into(),
            ..ctx.clone()
        },
        ToolContext {
            conversation_id: Some("channel-other".into()),
            ..ctx.clone()
        },
        ToolContext {
            channel_receipt_id: None,
            ..ctx.clone()
        },
        ToolContext {
            turn: TurnAuthority::Background,
            ..ctx.clone()
        },
    ] {
        assert!(matches!(
            reaction_target(&pool, &invalid).await,
            Err(AppError::Refused { .. })
        ));
    }
    for mutation in [
        "UPDATE bot_messages SET state='processed'",
        "UPDATE channel_seats SET role='observer' WHERE bot_id='00000000-0000-4000-8000-000000000016'",
        "UPDATE channels SET state='paused'",
        "UPDATE bot_telegram_connections SET enabled=0",
        "INSERT INTO channel_participants(platform,platform_user_id,role) VALUES ('telegram','43','blocked')",
        "UPDATE channel_messages SET direction='out',state='sent'",
    ] {
        // The fixture uses one in-memory SQLite connection. Restore the same valid turn after each case.
        sqlx::query("SAVEPOINT test_case").execute(&pool).await.unwrap();
        sqlx::query(mutation).execute(&pool).await.unwrap();
        assert!(matches!(reaction_target(&pool, &ctx).await, Err(AppError::Refused { .. })), "{mutation}");
        sqlx::query("ROLLBACK TO test_case").execute(&pool).await.unwrap();
        sqlx::query("RELEASE test_case").execute(&pool).await.unwrap();
    }
}
