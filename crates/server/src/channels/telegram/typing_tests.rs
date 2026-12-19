use axum::{extract::State, routing::post, Json, Router};
use serde_json::Value;
use std::{sync::Arc, time::Duration};
use tokio::sync::{mpsc, oneshot};

use super::*;

#[tokio::test]
async fn typing_repeats_for_work_and_stops_when_work_finishes() {
    let (tx, mut rx) = mpsc::unbounded_channel();
    let app = Router::new().route("/bot123:secret/sendChatAction", post(
        |State(tx): State<mpsc::UnboundedSender<Value>>, Json(body): Json<Value>| async move {
            let _ = tx.send(body);
            // An API failure must not affect the turn.
            axum::http::StatusCode::INTERNAL_SERVER_ERROR
        }
    )).with_state(tx);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let dir = tempfile::tempdir().unwrap();
    let manager = Arc::new(TelegramManager::new(
        dir.path().join("credentials.json"),
        Arc::new(rushdino_security::SecretRedactor::new(vec![])),
    ));
    *manager.api_base.write().await = format!("http://{address}");
    let (done, wait) = oneshot::channel::<()>();
    let task = tokio::spawn(while_processing(
        Arc::downgrade(&manager),
        "123:secret".to_owned(),
        -42,
        Some(17),
        async move {
            let _ = wait.await;
            "reply"
        },
    ));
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
    for sql in [
        "INSERT INTO bots(id,slug,display_name) VALUES ('00000000-0000-4000-8000-000000000020','peer','Peer')",
        "INSERT INTO channels(id,platform,external_chat_id,external_thread_id,kind,state,conversation_id) VALUES ('group','telegram','-1','','group','active','cg'),('topic','telegram','-1','17','topic','active','ct'),('paused','telegram','-2','','group','paused','cp')",
        "INSERT INTO channel_seats(channel_id,bot_id,role) VALUES ('group',(SELECT id FROM bots WHERE is_main=1),'lead'),('topic','00000000-0000-4000-8000-000000000020','member'),('paused',(SELECT id FROM bots WHERE is_main=1),'lead')",
        "INSERT INTO channel_messages(id,channel_id,direction,text,state) VALUES ('g','group','in','x','routed'),('t','topic','out','x','sent'),('p','paused','in','x','routed'),('held','group','in','x','held')",
        "INSERT INTO agent_messages(id,from_agent,to_agent,content,state,created_at) VALUES ('a','channel:group',(SELECT id FROM bots WHERE is_main=1),'x','processing','now'),('b','channel:topic','00000000-0000-4000-8000-000000000020','x','processing','now'),('c','channel:paused',(SELECT id FROM bots WHERE is_main=1),'x','processing','now'),('d','channel:group',(SELECT id FROM bots WHERE is_main=1),'x','pending','now')",
        "INSERT INTO channel_message_turns(inbound_id,bot_id,agent_message_id) VALUES ('g',(SELECT id FROM bots WHERE is_main=1),'a'),('t','00000000-0000-4000-8000-000000000020','b'),('p',(SELECT id FROM bots WHERE is_main=1),'c'),('held',(SELECT id FROM bots WHERE is_main=1),'d')",
    ] { sqlx::query(sql).execute(&pool).await.unwrap(); }
    assert_eq!(
        active_targets(&pool, &main_id, "42").await.unwrap(),
        vec![("-1".into(), "".into())]
    );
    assert_eq!(
        active_targets(&pool, "00000000-0000-4000-8000-000000000020", "43")
            .await
            .unwrap(),
        vec![("-1".into(), "17".into())]
    );
    sqlx::query(
        "UPDATE channel_seats SET role='observer' WHERE channel_id='topic' AND bot_id='00000000-0000-4000-8000-000000000020'",
    )
    .execute(&pool)
    .await
    .unwrap();
    assert!(
        active_targets(&pool, "00000000-0000-4000-8000-000000000020", "43")
            .await
            .unwrap()
            .is_empty()
    );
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
    ] { sqlx::query(sql).execute(&pool).await.unwrap(); }
    assert_eq!(
        active_targets(&pool, &main_id, "42").await.unwrap(),
        vec![("777".into(), "".into())]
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
    let result = while_processing(Arc::downgrade(&manager), token.clone(), 5, None, async {
        "[NO_REPLY]"
    })
    .await;
    assert_eq!(result, "[NO_REPLY]");
    assert!(tokio::time::timeout(Duration::from_millis(100), rx.recv())
        .await
        .is_err());
    let task = tokio::spawn(while_processing(
        Arc::downgrade(&manager),
        token,
        5,
        None,
        std::future::pending::<()>(),
    ));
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
