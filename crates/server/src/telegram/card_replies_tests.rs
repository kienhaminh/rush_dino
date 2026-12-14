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
    sqlx::query("INSERT INTO agent_messages(id,from_agent,to_agent,content,state,created_at,root_chat_conversation_id,kind) VALUES ('request','.telegram-card','00000000-0000-4000-8000-000000000021','selection','pending','now','telegram-dm:00000000-0000-4000-8000-000000000021:123:42','request')").execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO telegram_card_replies(assignment_id,bot_id,account_id,chat_id) VALUES ('request','00000000-0000-4000-8000-000000000021','123',42)").execute(&pool).await.unwrap();
    assert!(claim(&pool, "00000000-0000-4000-8000-000000000021", 123)
        .await
        .unwrap()
        .is_none());
    sqlx::query("INSERT INTO agent_messages(id,from_agent,to_agent,content,state,created_at,reply_to_message_id,kind) VALUES ('reply','00000000-0000-4000-8000-000000000021','.telegram-card','recovered','processed','now','request','reply')").execute(&pool).await.unwrap();
    sqlx::query("UPDATE agent_messages SET state='processed' WHERE id='request'")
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
    sqlx::query("INSERT INTO agent_messages(id,from_agent,to_agent,content,state,created_at,root_chat_conversation_id,kind) VALUES ('old','.telegram-card','00000000-0000-4000-8000-000000000021','selection','pending','now','telegram-dm:00000000-0000-4000-8000-000000000021:123:42','request')").execute(&pool).await.unwrap();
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
