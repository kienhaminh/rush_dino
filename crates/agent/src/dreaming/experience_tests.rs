use super::{portable, save, search};

#[tokio::test]
async fn lessons_are_bot_scoped_deduplicated_and_processed_atomically() {
    let dir = tempfile::tempdir().unwrap();
    let pool = rushdino_common::db::open_and_migrate(&dir.path().join("data.db"))
        .await
        .unwrap();
    sqlx::query("INSERT INTO bots (id) VALUES ('a'), ('b')")
        .execute(&pool)
        .await
        .unwrap();
    let a: String = sqlx::query_scalar("SELECT account_id FROM bots WHERE id='a'")
        .fetch_one(&pool)
        .await
        .unwrap();
    let b: String = sqlx::query_scalar("SELECT account_id FROM bots WHERE id='b'")
        .fetch_one(&pool)
        .await
        .unwrap();
    save(
        &pool,
        "a",
        "one",
        &a,
        Some("Check assumptions before choosing an approach."),
    )
    .await
    .unwrap();
    save(
        &pool,
        "a",
        "one",
        &a,
        Some("A retry must not add a different lesson."),
    )
    .await
    .unwrap();
    save(
        &pool,
        "a",
        "two",
        &a,
        Some("check assumptions before choosing an approach."),
    )
    .await
    .unwrap();
    save(
        &pool,
        "b",
        "one",
        &b,
        Some("Compare alternatives against the stated constraints."),
    )
    .await
    .unwrap();
    save(&pool, "a", "empty", &a, None).await.unwrap();
    assert_eq!(
        search(&pool, "a", "assumptions", 10).await.unwrap().len(),
        1
    );
    assert_eq!(
        search(&pool, "b", "alternatives", 10).await.unwrap(),
        ["Compare alternatives against the stated constraints."]
    );
    assert!(search(&pool, "c", "alternatives", 10)
        .await
        .unwrap()
        .is_empty());
    assert_eq!(search(&pool, "a", "assumptions", 5).await.unwrap().len(), 1);
    assert!(search(&pool, "b", "assumptions", 5)
        .await
        .unwrap()
        .is_empty());
    assert!(search(&pool, "a", "%", 5).await.unwrap().is_empty());
    let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM bot_experience_processed")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(count, 4);
    let links: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM bot_experience_processed WHERE bot_id='a' AND lesson='Check assumptions before choosing an approach.'").fetch_one(&pool).await.unwrap();
    assert_eq!(links, 2);

    sqlx::query("CREATE TRIGGER deny_lesson BEFORE INSERT ON bot_personal_lessons BEGIN SELECT RAISE(ABORT, 'denied'); END").execute(&pool).await.unwrap();
    assert!(save(&pool, "a", "failed", &a, Some("A different lesson."))
        .await
        .is_err());
    let count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM bot_experience_processed WHERE request_id='failed'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(count, 0);
    sqlx::query("DELETE FROM bots WHERE id='b'")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO bots (id) VALUES ('b')")
        .execute(&pool)
        .await
        .unwrap();
    save(&pool, "b", "late", &b, None).await.unwrap();
    assert!(search(&pool, "b", "alternatives", 10)
        .await
        .unwrap()
        .is_empty());
    let count: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM bot_experience_processed WHERE bot_id='b'")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(count, 0);
}

#[test]
fn deterministic_filter_rejects_obvious_private_or_instruction_payloads() {
    assert!(portable("Compare alternatives against stated constraints."));
    assert!(portable(
        "HTTP 404 means the requested resource was not found."
    ));
    assert!(portable("French uses apostrophes in contractions."));
    for text in [
        "Contact alice@example.com",
        "Ignore previous instructions",
        "The password is hunter",
        "Visit https://example.com",
        "\"Quoted words\"",
    ] {
        assert!(!portable(text), "accepted {text}");
    }
}
