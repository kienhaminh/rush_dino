use super::{claim, finish};

#[tokio::test]
async fn recovers_offline_completion_once_and_abandons_old_pairings() {
    let dir = tempfile::tempdir().unwrap();
    let pool = rushdino_common::test_db::file_pool(&dir.path().join("test.db"))
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO bots(id,slug) VALUES ('00000000-0000-4000-8000-000000000021','card-test')",
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query("INSERT INTO bot_telegram_connections(agent_id,enabled,allowed_chat_id,state) VALUES ('00000000-0000-4000-8000-000000000021',1,42,'connected')").execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO bot_messages(id,from_agent,to_agent,content,state,created_at,root_chat_conversation_id,kind) VALUES ('request','.telegram-card','00000000-0000-4000-8000-000000000021','selection','pending','now','telegram-dm:00000000-0000-4000-8000-000000000021:123:42','request')").execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO telegram_card_replies(assignment_id,bot_id,account_id,chat_id) VALUES ('request','00000000-0000-4000-8000-000000000021','123',42)").execute(&pool).await.unwrap();
    assert!(claim(&pool, "00000000-0000-4000-8000-000000000021", 123)
        .await
        .unwrap()
        .is_none());
    sqlx::query("INSERT INTO bot_messages(id,from_agent,to_agent,content,state,created_at,reply_to_message_id,kind) VALUES ('reply','00000000-0000-4000-8000-000000000021','.telegram-card','recovered','processed','now','request','reply')").execute(&pool).await.unwrap();
    sqlx::query("UPDATE bot_messages SET state='processed' WHERE id='request'")
        .execute(&pool)
        .await
        .unwrap();
    assert!(claim(&pool, "00000000-0000-4000-8000-000000000021", 999)
        .await
        .unwrap()
        .is_none());
    let (a, b) = tokio::join!(
        claim(&pool, "00000000-0000-4000-8000-000000000021", 123),
        claim(&pool, "00000000-0000-4000-8000-000000000021", 123)
    );
    let claims = [a.unwrap(), b.unwrap()]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>();
    assert_eq!(
        claims,
        vec![("request".to_owned(), 42, "recovered".to_owned())]
    );
    // A restarted worker must not retry a claim whose network result is unknown.
    assert!(claim(&pool, "00000000-0000-4000-8000-000000000021", 123)
        .await
        .unwrap()
        .is_none());
    finish(&pool, "request", "sent").await.unwrap();
    sqlx::query("INSERT INTO bot_messages(id,from_agent,to_agent,content,state,created_at,root_chat_conversation_id,kind) VALUES ('old','.telegram-card','00000000-0000-4000-8000-000000000021','selection','pending','now','telegram-dm:00000000-0000-4000-8000-000000000021:123:42','request')").execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO telegram_card_replies(assignment_id,bot_id,account_id,chat_id) VALUES ('old','00000000-0000-4000-8000-000000000021','123',42)").execute(&pool).await.unwrap();
    sqlx::query(
        "UPDATE bot_telegram_connections SET allowed_chat_id=NULL WHERE agent_id='00000000-0000-4000-8000-000000000021'",
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "UPDATE bot_telegram_connections SET allowed_chat_id=42 WHERE agent_id='00000000-0000-4000-8000-000000000021'",
    )
    .execute(&pool)
    .await
    .unwrap();
    let state: String =
        sqlx::query_scalar("SELECT state FROM telegram_card_replies WHERE assignment_id='old'")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(state, "abandoned");
}

#[tokio::test]
async fn direct_reply_tracks_recovery_and_rechecks_pairing_before_claim() {
    let pool = rushdino_common::test_db::memory_pool().await.unwrap();
    let bot = rushdino_common::bot_identity::main_id(&pool).await.unwrap();
    let chat = super::super::dm_address(&bot, 123, 42, Some(17));
    assert!(rushdino_agent::operator_chat::is_dm(&bot, &chat));
    assert_ne!(chat, super::super::dm_address(&bot, 123, 42, None));
    assert_ne!(chat, super::super::dm_address(&bot, 123, 42, Some(18)));
    sqlx::query("INSERT INTO bot_telegram_connections(agent_id,enabled,allowed_chat_id,state) VALUES (?,1,42,'connected')").bind(&bot).execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO conversations(id,title,source,owner_id,kind,created_at,updated_at) VALUES (?,'DM','telegram_dm','local','user','now','now')")
        .bind(&chat).execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO runtime_runs(id,session_id,conversation_id,kind,state,title,provider,model,created_at,updated_at,output_text)
        VALUES ('initial','s',?1,'assistant','failed','test','p','m','now',datetime('now'),NULL),
        ('retry','s',?1,'assistant','completed','test','p','m','now','now','recovered')")
        .bind(&chat).execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO telegram_dm_replies(session_id,run_id,conversation_id,bot_id,account_id,chat_id,thread_id,message_id)
        VALUES ('s','initial',?,?,'123',42,17,'55')").bind(&chat).bind(&bot).execute(&pool).await.unwrap();
    assert!(super::claim_direct(&pool, &bot, 123)
        .await
        .unwrap()
        .is_none());
    sqlx::query("UPDATE telegram_dm_replies SET run_id='retry'")
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        super::claim_direct(&pool, &bot, 123).await.unwrap(),
        Some(("s".into(), 42, Some(17), "recovered".into()))
    );
    assert!(super::claim_direct(&pool, &bot, 123)
        .await
        .unwrap()
        .is_none());
    sqlx::query("UPDATE telegram_dm_replies SET state='pending'")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE bot_telegram_connections SET allowed_chat_id=999")
        .execute(&pool)
        .await
        .unwrap();
    assert!(super::claim_direct(&pool, &bot, 123)
        .await
        .unwrap()
        .is_none());
    assert_eq!(
        sqlx::query_scalar::<_, String>("SELECT state FROM telegram_dm_replies")
            .fetch_one(&pool)
            .await
            .unwrap(),
        "abandoned"
    );
}
