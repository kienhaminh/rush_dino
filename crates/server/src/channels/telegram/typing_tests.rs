use axum::{extract::State, routing::post, Json, Router};
use serde_json::Value;
use std::{sync::Arc, time::Duration};
use tokio::sync::{mpsc, oneshot};

use super::*;

#[tokio::test]
async fn typing_fires_only_while_visible_reply_text_streams_and_pauses_on_reset() {
    let (tx, mut rx) = mpsc::unbounded_channel();
    let app = Router::new()
        .route(
            "/bot123:secret/sendChatAction",
            post(
                |State(tx): State<mpsc::UnboundedSender<Value>>, Json(body): Json<Value>| async move {
                    let _ = tx.send(body);
                    // An API failure must not affect the turn.
                    axum::http::StatusCode::INTERNAL_SERVER_ERROR
                },
            ),
        )
        .with_state(tx);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let dir = tempfile::tempdir().unwrap();
    let manager = Arc::new(TelegramManager::new(
        dir.path().join("credentials.json"),
        Arc::new(rushdino_security::SecretRedactor::new(vec![])),
    ));
    *manager.api_base.write().await = format!("http://{address}");
    let bus = Arc::new(LiveStreamBus::new());
    let (done, wait) = oneshot::channel::<()>();
    let task = tokio::spawn(while_writing_reply(
        Arc::downgrade(&manager),
        "123:secret".to_owned(),
        -42,
        Some(17),
        Arc::clone(&bus),
        "conv-1".to_owned(),
        async move {
            let _ = wait.await;
            "reply"
        },
    ));

    // Idle and thinking tokens must not trigger typing.
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(rx.try_recv().is_err());
    bus.publish_thinking("conv-1", "r1", "planning search...");
    assert!(tokio::time::timeout(Duration::from_millis(150), rx.recv())
        .await
        .is_err());

    // First visible text delta triggers typing immediately and renews after RENEW.
    bus.publish_text("conv-1", "r1", "Hello");
    for _ in 0..2 {
        let body = tokio::time::timeout(Duration::from_secs(5), rx.recv())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            body,
            serde_json::json!({"chat_id": -42, "message_thread_id": 17, "action": "typing"})
        );
    }

    // Reset (e.g. tool call start) pauses typing until text resumes.
    bus.reset("conv-1", "r1");
    assert!(tokio::time::timeout(Duration::from_millis(4200), rx.recv())
        .await
        .is_err());

    // Resuming visible text immediately sends typing again.
    bus.publish_text("conv-1", "r1", "Done searching!");
    let body = tokio::time::timeout(Duration::from_secs(2), rx.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        body,
        serde_json::json!({"chat_id": -42, "message_thread_id": 17, "action": "typing"})
    );

    done.send(()).unwrap();
    assert_eq!(task.await.unwrap(), "reply");
    assert!(tokio::time::timeout(Duration::from_millis(4200), rx.recv())
        .await
        .is_err());
    server.abort();
}

#[tokio::test]
async fn only_processing_receipts_for_selected_bot_and_active_chat_are_targets() {
    let home = tempfile::tempdir().unwrap();
    let pool = rushdino_common::test_db::file_pool(&home.path().join("db"))
        .await
        .unwrap();
    let main_id = rushdino_common::bot_identity::main_id(&pool).await.unwrap();
    let peer_id = "00000000-0000-4000-8000-000000000020";
    for sql in [
        "INSERT INTO bots(id,slug,display_name) VALUES ('00000000-0000-4000-8000-000000000020','peer','Peer')",
        "INSERT INTO channels(id,platform,external_chat_id,external_thread_id,kind,state,conversation_id) VALUES ('group','telegram','-1','','group','active','cg'),('topic','telegram','-1','17','topic','active','ct'),('paused','telegram','-2','','group','paused','cp')",
        "INSERT INTO channel_seats(channel_id,bot_id,role) VALUES ('group',(SELECT id FROM bots WHERE is_main=1),'lead'),('topic','00000000-0000-4000-8000-000000000020','member'),('paused',(SELECT id FROM bots WHERE is_main=1),'lead')",
        "INSERT INTO channel_messages(id,channel_id,direction,text,state) VALUES ('g','group','in','x','routed'),('t','topic','out','x','sent'),('p','paused','in','x','routed'),('held','group','in','x','held')",
        "INSERT INTO agent_messages(id,from_agent,to_agent,content,state,created_at,queue_key) VALUES \
         ('a','channel:group',(SELECT id FROM bots WHERE is_main=1),'x','processing','now',''),\
         ('b','channel:topic','00000000-0000-4000-8000-000000000020','x','processing','now','00000000-0000-4000-8000-000000000020@channel-topic'),\
         ('c','channel:paused',(SELECT id FROM bots WHERE is_main=1),'x','processing','now',''),\
         ('d','channel:group',(SELECT id FROM bots WHERE is_main=1),'x','pending','now','')",
        "INSERT INTO channel_message_turns(inbound_id,bot_id,agent_message_id) VALUES ('g',(SELECT id FROM bots WHERE is_main=1),'a'),('t','00000000-0000-4000-8000-000000000020','b'),('p',(SELECT id FROM bots WHERE is_main=1),'c'),('held',(SELECT id FROM bots WHERE is_main=1),'d')",
    ] {
        sqlx::query(sql).execute(&pool).await.unwrap();
    }
    assert_eq!(
        active_targets(&pool, &main_id, "42").await.unwrap(),
        vec![ActiveTarget {
            chat_id: "-1".into(),
            thread_id: "".into(),
            stream_conversation_id: "cg".into(),
        }]
    );
    assert_eq!(
        active_targets(&pool, peer_id, "43").await.unwrap(),
        vec![ActiveTarget {
            chat_id: "-1".into(),
            thread_id: "17".into(),
            stream_conversation_id: rushdino_agent::agent_message_store::inbox_conversation_id(
                peer_id,
                "00000000-0000-4000-8000-000000000020@channel-topic",
            ),
        }]
    );
    sqlx::query(
        "UPDATE channel_seats SET role='observer' WHERE channel_id='topic' AND bot_id='00000000-0000-4000-8000-000000000020'",
    )
    .execute(&pool)
    .await
    .unwrap();
    assert!(active_targets(&pool, peer_id, "43")
        .await
        .unwrap()
        .is_empty());
    sqlx::query("UPDATE agent_messages SET state='processed' WHERE id='a'")
        .execute(&pool)
        .await
        .unwrap();
    assert!(active_targets(&pool, &main_id, "42")
        .await
        .unwrap()
        .is_empty());
    for sql in [
        "INSERT INTO bot_telegram_connections(agent_id,enabled,allowed_chat_id) VALUES ((SELECT id FROM bots WHERE is_main=1),1,777)",
        "INSERT INTO agent_messages(id,from_agent,to_agent,content,state,created_at) VALUES ('click','.telegram-card',(SELECT id FROM bots WHERE is_main=1),'Choice','processing','now')",
        "INSERT INTO telegram_card_replies(assignment_id,bot_id,account_id,chat_id) VALUES ('click',(SELECT id FROM bots WHERE is_main=1),'42',777)",
    ] {
        sqlx::query(sql).execute(&pool).await.unwrap();
    }
    assert_eq!(
        active_targets(&pool, &main_id, "42").await.unwrap(),
        vec![ActiveTarget {
            chat_id: "777".into(),
            thread_id: "".into(),
            stream_conversation_id: "desktop".into(),
        }]
    );
    assert!(active_targets(&pool, &main_id, "43")
        .await
        .unwrap()
        .is_empty());
    sqlx::query("UPDATE agent_messages SET state='processed' WHERE id='click'")
        .execute(&pool)
        .await
        .unwrap();
    assert!(active_targets(&pool, &main_id, "42")
        .await
        .unwrap()
        .is_empty());
}

#[tokio::test]
async fn finished_or_cancelled_work_does_not_continue_indicators() {
    let (tx, mut rx) = mpsc::unbounded_channel();
    let app = Router::new()
        .route(
            "/bot123:secret/sendChatAction",
            post(|State(tx): State<mpsc::UnboundedSender<()>>| async move {
                let _ = tx.send(());
            }),
        )
        .with_state(tx);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let home = tempfile::tempdir().unwrap();
    let manager = Arc::new(TelegramManager::new(
        home.path().join("credentials.json"),
        Arc::new(rushdino_security::SecretRedactor::new(vec![])),
    ));
    *manager.api_base.write().await = format!("http://{address}");
    let token = "123:secret".to_owned();
    let bus = Arc::new(LiveStreamBus::new());
    let result = while_writing_reply(
        Arc::downgrade(&manager),
        token.clone(),
        5,
        None,
        Arc::clone(&bus),
        "conv-silent".to_owned(),
        async { "[NO_REPLY]" },
    )
    .await;
    assert_eq!(result, "[NO_REPLY]");
    assert!(tokio::time::timeout(Duration::from_millis(100), rx.recv())
        .await
        .is_err());

    let task = tokio::spawn(while_writing_reply(
        Arc::downgrade(&manager),
        token,
        5,
        None,
        Arc::clone(&bus),
        "conv-cancel".to_owned(),
        std::future::pending::<()>(),
    ));
    tokio::time::sleep(Duration::from_millis(50)).await;
    bus.publish_text("conv-cancel", "r1", "Writing");
    tokio::time::timeout(Duration::from_secs(2), rx.recv())
        .await
        .unwrap()
        .unwrap();
    task.abort();
    let _ = task.await;
    assert!(tokio::time::timeout(Duration::from_millis(4200), rx.recv())
        .await
        .is_err());
    server.abort();
}
