use super::{queue_channel_notifications, queue_replies};
use sqlx::Row;

#[tokio::test]
async fn concurrent_messages_keep_their_threads_and_progress_does_not_hide_final() {
    let home = tempfile::tempdir().unwrap();
    let pool = rushdino_common::test_db::file_pool(&home.path().join("data.db"))
        .await
        .unwrap();
    for sql in [
        "INSERT INTO conversations(id,title,source,created_at,updated_at) VALUES ('conv','chat','channel','now','now')",
        "INSERT INTO channels(id,platform,external_chat_id,kind,state,conversation_id) VALUES ('c','telegram','-1','group','active','conv')",
        "INSERT INTO channel_messages(id,channel_id,direction,platform_message_id,bot_id,text,state,created_at) VALUES ('i1','c','in','101',(SELECT id FROM bots WHERE is_main=1),'first','routed','2026-01-01'),('i2','c','in','102',(SELECT id FROM bots WHERE is_main=1),'second','routed','2026-01-02')",
        "INSERT INTO runtime_runs(id,kind,state,title,provider,model,created_at,updated_at) VALUES ('r1','assistant','running','test','p','m','now','now'),('r2','assistant','running','test','p','m','now','now')",
        "INSERT INTO channel_turn_runs(run_id,inbound_id) VALUES ('r1','i1'),('r2','i2')",
        "INSERT INTO user_notifications(id,conversation_id,run_id,kind,text,created_at) VALUES ('n1','conv','r1','progress','Working','now'),('n2','conv','r2','progress','Second answer','now')",
        "INSERT INTO bot_messages(id,from_agent,to_agent,content,reply_to_message_id,created_at) VALUES ('a1',(SELECT id FROM bots WHERE is_main=1),'channel:c','First answer','i1','now'),('a2',(SELECT id FROM bots WHERE is_main=1),'channel:c','Second answer','i2','now')",
    ] {
        sqlx::query(sql).execute(&pool).await.unwrap();
    }
    // A busy outbox can see the final inbox reply before it has queued the matching notification.
    queue_replies(&pool).await.unwrap();
    queue_channel_notifications(&pool).await.unwrap();
    let rows = sqlx::query("SELECT source_ref, reply_to_platform_message_id, state FROM channel_messages WHERE direction='out' ORDER BY source_ref")
        .fetch_all(&pool).await.unwrap();
    let actual: Vec<(String, Option<String>, String)> = rows
        .iter()
        .map(|row| (row.get(0), row.get(1), row.get(2)))
        .collect();
    assert_eq!(
        actual,
        vec![
            (
                "agent_message:a1".into(),
                Some("101".into()),
                "pending".into()
            ),
            (
                "agent_message:a2".into(),
                Some("102".into()),
                "skipped".into()
            ),
            (
                "notification:n1".into(),
                Some("101".into()),
                "pending".into()
            ),
            (
                "notification:n2".into(),
                Some("102".into()),
                "pending".into()
            ),
        ]
    );
}

#[tokio::test]
async fn shared_inbound_keeps_each_bots_reply_once_and_in_the_same_thread() {
    let home = tempfile::tempdir().unwrap();
    let pool = rushdino_common::test_db::file_pool(&home.path().join("data.db"))
        .await
        .unwrap();
    for sql in [
        "INSERT INTO bots(id,slug,display_name) VALUES ('00000000-0000-4000-8000-000000000002','member','Member')",
        "INSERT INTO conversations(id,title,source,created_at,updated_at) VALUES ('conv','chat','channel','now','now')",
        "INSERT INTO channels(id,platform,external_chat_id,kind,state,conversation_id) VALUES ('c','telegram','-1','group','active','conv')",
        "INSERT INTO channel_messages(id,channel_id,direction,platform_message_id,bot_id,agent_message_id,text,state) VALUES ('i','c','in','101',(SELECT id FROM bots WHERE is_main=1),'main-turn','hello','routed')",
        "INSERT INTO channel_message_turns(inbound_id,bot_id,agent_message_id) VALUES ('i',(SELECT id FROM bots WHERE is_main=1),'main-turn'),('i','00000000-0000-4000-8000-000000000002','member-turn')",
        "INSERT INTO runtime_runs(id,kind,state,title,provider,model,created_at,updated_at) VALUES ('r','assistant','running','test','p','m','now','now')",
        "INSERT INTO channel_turn_runs(run_id,inbound_id) VALUES ('r','i')",
        "INSERT INTO user_notifications(id,conversation_id,run_id,kind,text,created_at) VALUES ('n','conv','r','progress','same answer','now')",
        "INSERT INTO bot_messages(id,from_agent,to_agent,content,reply_to_message_id,created_at) VALUES ('a1',(SELECT id FROM bots WHERE is_main=1),'channel:c','same answer','main-turn','now'),('a2','00000000-0000-4000-8000-000000000002','channel:c','same answer','member-turn','now')",
    ] {
        sqlx::query(sql).execute(&pool).await.unwrap();
    }
    queue_replies(&pool).await.unwrap();
    queue_channel_notifications(&pool).await.unwrap();
    queue_replies(&pool).await.unwrap();
    queue_channel_notifications(&pool).await.unwrap();
    let rows = sqlx::query("SELECT source_ref, reply_to_platform_message_id, state FROM channel_messages WHERE direction='out' ORDER BY source_ref")
        .fetch_all(&pool).await.unwrap();
    let actual: Vec<(String, Option<String>, String)> = rows
        .iter()
        .map(|row| (row.get(0), row.get(1), row.get(2)))
        .collect();
    assert_eq!(
        actual,
        vec![
            (
                "agent_message:a1".into(),
                Some("101".into()),
                "skipped".into()
            ),
            (
                "agent_message:a2".into(),
                Some("101".into()),
                "pending".into()
            ),
            (
                "notification:n".into(),
                Some("101".into()),
                "pending".into()
            ),
        ]
    );
}
