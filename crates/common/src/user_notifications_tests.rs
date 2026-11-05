use super::*;

#[tokio::test]
async fn progress_is_idempotent_bounded_and_rate_limited() {
    let home = tempfile::tempdir().unwrap();
    let pool = crate::db::open_and_migrate(&home.path().join("data.db"))
        .await
        .unwrap();
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await.unwrap();
    let first = publish_progress(&mut tx, "desktop", "run-a", "First useful update")
        .await
        .unwrap();
    assert_eq!(
        publish_progress(&mut tx, "desktop", "run-a", " First useful update ")
            .await
            .unwrap(),
        first
    );
    assert!(
        publish_progress(&mut tx, "desktop", "run-a", "Repeated chatter")
            .await
            .is_err()
    );
    assert!(publish_progress(&mut tx, "desktop", "run-b", " ")
        .await
        .is_err());
    assert!(
        publish_progress(&mut tx, "desktop", "run-b", &"x".repeat(2001))
            .await
            .is_err()
    );
    for text in ["Second useful update", "Third useful update"] {
        sqlx::query("UPDATE user_notifications SET created_at='2000-01-01T00:00:00Z'")
            .execute(&mut *tx)
            .await
            .unwrap();
        publish_progress(&mut tx, "desktop", "run-a", text)
            .await
            .unwrap();
    }
    sqlx::query("UPDATE user_notifications SET created_at='2000-01-01T00:00:00Z'")
        .execute(&mut *tx)
        .await
        .unwrap();
    assert!(
        publish_progress(&mut tx, "desktop", "run-a", "Fourth update")
            .await
            .is_err()
    );
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM user_notifications")
        .fetch_one(&mut *tx)
        .await
        .unwrap();
    assert_eq!(count, 3);
    let messages: i64 = sqlx::query_scalar("SELECT count(*) FROM messages")
        .fetch_one(&mut *tx)
        .await
        .unwrap();
    assert_eq!(
        messages, 0,
        "progress must not split model tool-call history"
    );
}

#[tokio::test]
async fn outcomes_commit_with_their_message_and_do_not_backfill_history() {
    let home = tempfile::tempdir().unwrap();
    let pool = crate::db::open_and_migrate(&home.path().join("data.db"))
        .await
        .unwrap();
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await.unwrap();
    sqlx::query("INSERT INTO messages(id,conversation_id,role,content,created_at) VALUES('outcome','desktop','assistant','The requested work finished.','2000-01-01T00:00:00Z')").execute(&mut *tx).await.unwrap();
    record_outcome(&mut tx, "outcome").await.unwrap();
    record_outcome(&mut tx, "outcome").await.unwrap();
    tx.rollback().await.unwrap();
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM user_notifications")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(count, 0);
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await.unwrap();
    sqlx::query("INSERT INTO messages(id,conversation_id,role,content,created_at) VALUES('outcome','desktop','assistant','The requested work finished.','2000-01-01T00:00:00Z')").execute(&mut *tx).await.unwrap();
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM user_notifications")
        .fetch_one(&mut *tx)
        .await
        .unwrap();
    assert_eq!(count, 0, "only newly published outcome events notify");
    record_outcome(&mut tx, "outcome").await.unwrap();
    record_outcome(&mut tx, "outcome").await.unwrap();
    let (count, text): (i64, String) =
        sqlx::query_as("SELECT count(*),text FROM user_notifications")
            .fetch_one(&mut *tx)
            .await
            .unwrap();
    assert_eq!(count, 1);
    assert_eq!(text, "The requested work finished.");
    sqlx::query("DELETE FROM messages WHERE id='outcome'")
        .execute(&mut *tx)
        .await
        .unwrap();
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM user_notifications")
        .fetch_one(&mut *tx)
        .await
        .unwrap();
    assert_eq!(count, 0, "deleting the source message retracts its intent");
}
