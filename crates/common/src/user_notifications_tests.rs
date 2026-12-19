use super::*;

#[tokio::test]
async fn completion_links_the_last_sent_message_even_within_one_millisecond() {
    let home = tempfile::tempdir().unwrap();
    let pool = crate::db::open_and_migrate(&home.path().join("data.db"))
        .await
        .unwrap();
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await.unwrap();
    sqlx::query("INSERT INTO messages(id,conversation_id,role,content,created_at) VALUES('completion','desktop','assistant','Latest','2026-11-13T05:00:01+00:00')")
        .execute(&mut *tx).await.unwrap();
    for (id, at, text) in [
        ("z-first", "2026-11-13T05:00:00.123100+00:00", "First"),
        ("b-second", "2026-11-13T05:00:00.123200+00:00", "Second"),
        ("a-last", "2026-11-13T05:00:00.123200+00:00", "**Latest**"),
    ] {
        sqlx::query("INSERT INTO user_notifications(id,conversation_id,run_id,kind,text,created_at) VALUES(?,'desktop','run','progress',?,?)")
            .bind(id).bind(text).bind(at).execute(&mut *tx).await.unwrap();
    }
    let mut completion = Message {
        rich_content: Some(RichContent::from_markdown("_Latest_")),
        ..Message::new("completion", crate::models::Role::Assistant, "Latest")
    };
    link_progress_final(&mut tx, "desktop", "run", &completion)
        .await
        .unwrap();
    let linked: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM user_notifications WHERE final_message_id IS NOT NULL",
    )
    .fetch_one(&mut *tx)
    .await
    .unwrap();
    assert_eq!(
        linked, 0,
        "equal fallback text is not the same rich message"
    );
    completion.rich_content = Some(RichContent::from_markdown("**Latest**"));
    link_progress_final(&mut tx, "desktop", "run", &completion)
        .await
        .unwrap();
    let linked: Vec<String> =
        sqlx::query_scalar("SELECT id FROM user_notifications WHERE final_message_id='completion'")
            .fetch_all(&mut *tx)
            .await
            .unwrap();
    assert_eq!(linked, ["a-last"]);
}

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

#[tokio::test]
async fn completion_replaces_matching_progress_notification_when_final_has_ui_widget() {
    let home = tempfile::tempdir().unwrap();
    let pool = crate::db::open_and_migrate(&home.path().join("data.db"))
        .await
        .unwrap();
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await.unwrap();

    // Desktop conversation: distinct earlier update stays, matching UI text update is deleted.
    sqlx::query("INSERT INTO messages(id,conversation_id,role,content,created_at) VALUES('final-ui','desktop','assistant','Adjust the slider.','2026-11-13T05:00:01+00:00')")
        .execute(&mut *tx)
        .await
        .unwrap();
    for (id, at, text) in [
        (
            "p-early",
            "2026-11-13T05:00:00.100+00:00",
            "Working on it...",
        ),
        (
            "p-match",
            "2026-11-13T05:00:00.200+00:00",
            "Adjust the slider.",
        ),
    ] {
        sqlx::query("INSERT INTO user_notifications(id,conversation_id,run_id,kind,text,created_at) VALUES(?,'desktop','run-ui','progress',?,?)")
            .bind(id)
            .bind(text)
            .bind(at)
            .execute(&mut *tx)
            .await
            .unwrap();
    }
    let mut rich = RichContent::from_markdown("Adjust the slider.");
    rich.blocks.push(RichContentBlock::UiWidget {
        id: "ui:1".into(),
        title: "Estimator".into(),
        spec: serde_json::json!({"blocks": [{"type": "divider"}]}),
        summary: "Interactive estimator".into(),
    });
    let final_desktop = Message {
        rich_content: Some(rich.clone()),
        ..Message::new(
            "final-ui",
            crate::models::Role::Assistant,
            "Adjust the slider.",
        )
    };
    link_progress_final(&mut tx, "desktop", "run-ui", &final_desktop)
        .await
        .unwrap();

    let remaining: Vec<String> = sqlx::query_scalar(
        "SELECT id FROM user_notifications WHERE conversation_id='desktop' ORDER BY created_at",
    )
    .fetch_all(&mut *tx)
    .await
    .unwrap();
    assert_eq!(remaining, ["p-early"]);

    // Channel conversation: matching progress row is linked via final_message_id rather than deleted.
    sqlx::query("INSERT INTO conversations(id,title,kind,source,created_at,updated_at) VALUES('tg-1','Telegram','user','channel','2026-11-13T05:00:00Z','2026-11-13T05:00:00Z')")
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query("INSERT INTO channels(id,platform,external_chat_id,kind,conversation_id) VALUES('chan-1','telegram','123','dm','tg-1')")
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query("INSERT INTO messages(id,conversation_id,role,content,created_at) VALUES('final-tg','tg-1','assistant','Adjust the slider.','2026-11-13T05:00:01+00:00')")
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query("INSERT INTO user_notifications(id,conversation_id,run_id,kind,text,created_at) VALUES('p-tg','tg-1','run-tg','progress','Adjust the slider.','2026-11-13T05:00:00.200+00:00')")
        .execute(&mut *tx)
        .await
        .unwrap();
    let final_tg = Message {
        rich_content: Some(rich),
        ..Message::new(
            "final-tg",
            crate::models::Role::Assistant,
            "Adjust the slider.",
        )
    };
    link_progress_final(&mut tx, "tg-1", "run-tg", &final_tg)
        .await
        .unwrap();

    let linked: Option<String> =
        sqlx::query_scalar("SELECT final_message_id FROM user_notifications WHERE id='p-tg'")
            .fetch_one(&mut *tx)
            .await
            .unwrap();
    assert_eq!(linked.as_deref(), Some("final-tg"));
}
