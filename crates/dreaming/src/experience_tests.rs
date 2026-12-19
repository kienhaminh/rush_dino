use rushdino_agent::memory::experience::search;

use super::{portable, save};

#[tokio::test]
async fn lessons_are_bot_scoped_deduplicated_and_processed_atomically() {
    let dir = tempfile::tempdir().unwrap();
    let pool = rushdino_common::db::open_and_migrate(&dir.path().join("data.db"))
        .await
        .unwrap();
    sqlx::query("INSERT INTO bots (id,slug) VALUES ('aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa','a'), ('bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb','b')")
        .execute(&pool).await.unwrap();
    save(
        &pool,
        "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa",
        "one",
        Some("Check assumptions before choosing an approach."),
    )
    .await
    .unwrap();
    save(
        &pool,
        "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa",
        "one",
        Some("A retry must not add a different lesson."),
    )
    .await
    .unwrap();
    save(
        &pool,
        "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa",
        "two",
        Some("check assumptions before choosing an approach."),
    )
    .await
    .unwrap();
    save(
        &pool,
        "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb",
        "one",
        Some("Compare alternatives against the stated constraints."),
    )
    .await
    .unwrap();
    save(&pool, "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa", "empty", None)
        .await
        .unwrap();
    assert_eq!(
        search(
            &pool,
            "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa",
            "assumptions",
            10
        )
        .await
        .unwrap()
        .len(),
        1
    );
    assert_eq!(
        search(
            &pool,
            "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb",
            "alternatives",
            10
        )
        .await
        .unwrap(),
        ["Compare alternatives against the stated constraints."]
    );
    assert!(search(&pool, "c", "alternatives", 10)
        .await
        .unwrap()
        .is_empty());
    assert_eq!(
        search(
            &pool,
            "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa",
            "assumptions",
            5
        )
        .await
        .unwrap()
        .len(),
        1
    );
    assert!(search(
        &pool,
        "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb",
        "assumptions",
        5
    )
    .await
    .unwrap()
    .is_empty());
    assert!(
        search(&pool, "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa", "%", 5)
            .await
            .unwrap()
            .is_empty()
    );
    let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM bot_experience_processed")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(count, 4);
    let links: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM bot_experience_processed WHERE bot_id='aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa' AND lesson='Check assumptions before choosing an approach.'").fetch_one(&pool).await.unwrap();
    assert_eq!(links, 2);

    sqlx::query("CREATE TRIGGER deny_lesson BEFORE INSERT ON bot_personal_lessons BEGIN SELECT RAISE(ABORT, 'denied'); END").execute(&pool).await.unwrap();
    assert!(save(
        &pool,
        "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa",
        "failed",
        Some("A different lesson.")
    )
    .await
    .is_err());
    let count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM bot_experience_processed WHERE request_id='failed'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(count, 0);
    sqlx::query("DELETE FROM bots WHERE id='bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb'")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO bots (id,slug) VALUES ('cccccccc-cccc-4ccc-8ccc-cccccccccccc','b')")
        .execute(&pool)
        .await
        .unwrap();
    save(&pool, "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb", "late", None)
        .await
        .unwrap();
    assert!(search(
        &pool,
        "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb",
        "alternatives",
        10
    )
    .await
    .unwrap()
    .is_empty());
    let count: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM bot_experience_processed WHERE bot_id='bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb'")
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
