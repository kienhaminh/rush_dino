use super::*;

#[tokio::test]
async fn only_one_sender_claims_a_chunk_and_uncertain_chunks_hold_only_their_own_message() {
    let home = tempfile::tempdir().unwrap();
    let path = home.path().join("delivery.db");
    let pool = rushdino_common::db::open_and_migrate(&path).await.unwrap();
    let now = Utc::now().to_rfc3339();
    for (id, kind, chunk) in [
        ("first", "notification:a", 0),
        ("remainder", "notification:a", 1),
        ("next", "notification:b", 0),
    ] {
        sqlx::query("INSERT INTO telegram_outbox(id,bot_id,chat_id,user_id,kind,chunk_index,text,next_attempt_at,created_at,updated_at) VALUES(?,1,2,2,?,?,?, ?,?,?)")
            .bind(id).bind(kind).bind(chunk).bind(id).bind(&now).bind(&now).bind(&now).execute(&pool).await.unwrap();
    }
    let initial = list_pending_outbox(&pool, 1).await.unwrap();
    assert_eq!(
        initial
            .iter()
            .map(|row| row.id.as_str())
            .collect::<Vec<_>>(),
        vec!["first"]
    );
    let (a, b) = tokio::join!(
        claim_outbox(&pool, "first", 0),
        claim_outbox(&pool, "first", 0)
    );
    assert_eq!(usize::from(a.unwrap()) + usize::from(b.unwrap()), 1);
    pool.close().await;
    let pool = rushdino_common::db::open_and_migrate(&path).await.unwrap();
    let next = list_pending_outbox(&pool, 1).await.unwrap();
    assert_eq!(
        next.iter().map(|row| row.id.as_str()).collect::<Vec<_>>(),
        vec!["next"]
    );
    mark_outbox_sent(&pool, "first").await.unwrap();
    assert_eq!(
        list_pending_outbox(&pool, 1).await.unwrap()[0].id,
        "remainder"
    );
    assert!(claim_outbox(&pool, "remainder", 0).await.unwrap());
    cancel_outbox(&pool, "remainder", "revoked").await.unwrap();
    let state: String =
        sqlx::query_scalar("SELECT state FROM telegram_outbox WHERE id='remainder'")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(
        state, "uncertain",
        "a later cancellation must not erase a potentially delivered attempt"
    );
    retry_outbox(&pool, "remainder", 1, "rate limited", Some(1))
        .await
        .unwrap();
    let state: String =
        sqlx::query_scalar("SELECT state FROM telegram_outbox WHERE id='remainder'")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(state, "pending");
    assert!(
        !claim_outbox(&pool, "remainder", 0).await.unwrap(),
        "stale worker must not bypass the retry delay"
    );
    assert!(
        !claim_outbox(&pool, "remainder", 1).await.unwrap(),
        "fresh worker must honor the retry delay too"
    );
    sqlx::query(
        "UPDATE telegram_outbox SET next_attempt_at='2000-01-01T00:00:00Z' WHERE id='remainder'",
    )
    .execute(&pool)
    .await
    .unwrap();
    assert!(!claim_outbox(&pool, "remainder", 0).await.unwrap());
    assert!(claim_outbox(&pool, "remainder", 1).await.unwrap());
    let attempts: i64 =
        sqlx::query_scalar("SELECT attempts FROM telegram_outbox WHERE id='remainder'")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(attempts, 2);
    mark_outbox_sent(&pool, "remainder").await.unwrap();
    assert_eq!(list_pending_outbox(&pool, 1).await.unwrap()[0].id, "next");
}

#[tokio::test]
async fn mtproto_claim_survives_crash_with_same_random_id_and_keeps_transports_separate() {
    let home = tempfile::tempdir().unwrap();
    let path = home.path().join("mtproto.db");
    let pool = rushdino_common::db::open_and_migrate(&path).await.unwrap();
    let now = Utc::now().to_rfc3339();
    for (id, kind, chunk, transport, state) in [
        ("mt-first", "notification:one", 0, None, "pending"),
        ("mt-rest", "notification:one", 1, None, "pending"),
        ("bot-uncertain", "result", 0, Some("bot_api"), "uncertain"),
        (
            "bot-pending",
            "notification:other",
            0,
            Some("bot_api"),
            "pending",
        ),
        (
            "mt-other",
            "notification:second",
            0,
            Some("mtproto"),
            "pending",
        ),
    ] {
        sqlx::query("INSERT INTO telegram_outbox(id,bot_id,chat_id,user_id,kind,chunk_index,text,state,delivery_transport,next_attempt_at,created_at,updated_at) VALUES(?,1,2,2,?,?,?,?,?,?,?,?)")
            .bind(id).bind(kind).bind(chunk).bind(id).bind(state).bind(transport).bind(&now).bind(&now).bind(&now).execute(&pool).await.unwrap();
    }
    let (first, concurrent) = tokio::join!(
        claim_mtproto_outbox(&pool, "mt-first", 0),
        claim_mtproto_outbox(&pool, "mt-first", 0)
    );
    let ids: Vec<i64> = [first.unwrap(), concurrent.unwrap()]
        .into_iter()
        .flatten()
        .collect();
    assert_eq!(ids.len(), 1);
    assert_ne!(ids[0], 0);
    for statement in [
        "UPDATE telegram_outbox SET text='changed' WHERE id='mt-first'",
        "UPDATE telegram_outbox SET delivery_transport='bot_api' WHERE id='mt-first'",
        "UPDATE telegram_outbox SET mtproto_random_id=mtproto_random_id+1 WHERE id='mt-first'",
    ] {
        assert!(
            sqlx::query(statement).execute(&pool).await.is_err(),
            "{statement}"
        );
    }
    let collision =
        sqlx::query("INSERT INTO telegram_outbox(id,bot_id,chat_id,user_id,kind,chunk_index,text,state,delivery_transport,mtproto_random_id,next_attempt_at,created_at,updated_at) VALUES('collision',1,3,3,'result',0,'duplicate','pending','mtproto',?,'now','now','now')")
            .bind(ids[0])
            .execute(&pool)
            .await;
    assert!(
        collision.is_err(),
        "a bot cannot reuse an MTProto random ID"
    );
    let due = list_pending_outbox_for_transport(&pool, 1, "mtproto")
        .await
        .unwrap();
    assert_eq!(
        due.iter().map(|row| row.id.as_str()).collect::<Vec<_>>(),
        vec!["mt-other"]
    );
    let bot = list_pending_outbox(&pool, 1).await.unwrap();
    assert!(bot
        .iter()
        .all(|row| row.id != "mt-first" && row.id != "mt-other"));
    pool.close().await;
    let pool = rushdino_common::db::open_and_migrate(&path).await.unwrap();
    recover_mtproto_outbox(&pool).await.unwrap();
    assert!(!claim_outbox(&pool, "mt-first", 1).await.unwrap());
    let reused = claim_mtproto_outbox(&pool, "mt-first", 1)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(reused, ids[0]);
    assert!(!claim_outbox(&pool, "mt-first", 2).await.unwrap());
    mark_outbox_sent(&pool, "mt-first").await.unwrap();
    let rest = list_pending_outbox_for_transport(&pool, 1, "mtproto")
        .await
        .unwrap();
    assert_eq!(rest[0].id, "mt-rest");
    let rest_id = claim_mtproto_outbox(&pool, "mt-rest", 0)
        .await
        .unwrap()
        .unwrap();
    assert_ne!(reused, rest_id);
    retry_outbox(&pool, "mt-rest", 1, "temporary failure", Some(1))
        .await
        .unwrap();
    assert!(claim_mtproto_outbox(&pool, "mt-rest", 1)
        .await
        .unwrap()
        .is_none());
    sqlx::query(
        "UPDATE telegram_outbox SET next_attempt_at='2000-01-01T00:00:00Z' WHERE id='mt-rest'",
    )
    .execute(&pool)
    .await
    .unwrap();
    assert_eq!(
        claim_mtproto_outbox(&pool, "mt-rest", 1).await.unwrap(),
        Some(rest_id)
    );
    retry_outbox(&pool, "mt-rest", 2, "Telegram flood wait", Some(7200))
        .await
        .unwrap();
    let delay: f64 = sqlx::query_scalar("SELECT (julianday(next_attempt_at)-julianday(updated_at))*86400 FROM telegram_outbox WHERE id='mt-rest'").fetch_one(&pool).await.unwrap();
    assert!(delay >= 7199.0, "flood wait shortened to {delay} seconds");
    assert!(claim_mtproto_outbox(&pool, "mt-rest", 2)
        .await
        .unwrap()
        .is_none());
    let legacy: (String, String) = sqlx::query_as(
        "SELECT state,delivery_transport FROM telegram_outbox WHERE id='bot-uncertain'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(legacy, ("uncertain".into(), "bot_api".into()));
    assert!(claim_mtproto_outbox(&pool, "bot-uncertain", 0)
        .await
        .unwrap()
        .is_none());
    pool.close().await;
}

#[tokio::test]
async fn migration_pins_existing_pending_and_uncertain_rows_to_bot_api() {
    static ALL: sqlx::migrate::Migrator = sqlx::migrate!("../common/migrations");
    let prior = sqlx::migrate::Migrator {
        migrations: ALL
            .iter()
            .filter(|migration| migration.version < 20261105060000)
            .cloned()
            .collect::<Vec<_>>()
            .into(),
        ignore_missing: ALL.ignore_missing,
        locking: ALL.locking,
        no_tx: ALL.no_tx,
    };
    let home = tempfile::tempdir().unwrap();
    let pool = rushdino_common::db::init_pool(&home.path().join("old.db"))
        .await
        .unwrap();
    prior.run(&pool).await.unwrap();
    for state in ["pending", "uncertain"] {
        sqlx::query("INSERT INTO telegram_outbox(id,bot_id,chat_id,user_id,kind,chunk_index,text,state,next_attempt_at,created_at,updated_at) VALUES(?,1,2,2,'result',0,?,?,'2000-01-01T00:00:00Z','now','now')")
            .bind(state).bind(state).bind(state).execute(&pool).await.unwrap();
    }
    rushdino_common::db::run_migrations(&pool).await.unwrap();
    let rows: Vec<(String, String, Option<i64>)> = sqlx::query_as(
        "SELECT state,delivery_transport,mtproto_random_id FROM telegram_outbox ORDER BY state",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(
        rows,
        vec![
            ("pending".into(), "bot_api".into(), None),
            ("uncertain".into(), "bot_api".into(), None)
        ]
    );
    assert!(claim_mtproto_outbox(&pool, "pending", 0)
        .await
        .unwrap()
        .is_none());
    recover_mtproto_outbox(&pool).await.unwrap();
    let state: String =
        sqlx::query_scalar("SELECT state FROM telegram_outbox WHERE id='uncertain'")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(state, "uncertain");
    pool.close().await;
}

#[tokio::test]
async fn switching_transports_holds_retrying_message_chunks_but_not_other_messages() {
    let home = tempfile::tempdir().unwrap();
    let pool = rushdino_common::db::open_and_migrate(&home.path().join("switch.db"))
        .await
        .unwrap();
    let now = Utc::now().to_rfc3339();
    for (id, update, chunk) in [("first", 1, 0), ("remainder", 1, 1), ("independent", 2, 0)] {
        sqlx::query("INSERT INTO telegram_outbox(id,bot_id,chat_id,user_id,update_id,kind,chunk_index,text,next_attempt_at,created_at,updated_at) VALUES(?,1,2,2,?,'result',?,?, ?,?,?)")
            .bind(id).bind(update).bind(chunk).bind(id).bind(&now).bind(&now).bind(&now).execute(&pool).await.unwrap();
    }
    let random_id = claim_mtproto_outbox(&pool, "first", 0)
        .await
        .unwrap()
        .unwrap();
    retry_outbox(&pool, "first", 1, "retry", Some(1))
        .await
        .unwrap();
    let ready = list_pending_outbox_for_transport(&pool, 1, "bot_api")
        .await
        .unwrap();
    assert_eq!(
        ready
            .iter()
            .map(|item| item.id.as_str())
            .collect::<Vec<_>>(),
        vec!["independent"]
    );
    assert!(claim_outbox(&pool, "independent", 0).await.unwrap());
    mark_outbox_sent(&pool, "independent").await.unwrap();
    assert!(list_pending_outbox_for_transport(&pool, 1, "bot_api")
        .await
        .unwrap()
        .is_empty());
    sqlx::query(
        "UPDATE telegram_outbox SET next_attempt_at='2000-01-01T00:00:00Z' WHERE id='first'",
    )
    .execute(&pool)
    .await
    .unwrap();
    assert_eq!(
        claim_mtproto_outbox(&pool, "first", 1).await.unwrap(),
        Some(random_id)
    );
    mark_outbox_sent(&pool, "first").await.unwrap();
    let ready = list_pending_outbox_for_transport(&pool, 1, "bot_api")
        .await
        .unwrap();
    assert_eq!(
        ready
            .iter()
            .map(|item| item.id.as_str())
            .collect::<Vec<_>>(),
        vec!["remainder"]
    );
    pool.close().await;
}
