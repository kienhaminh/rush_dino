use super::*;
use crate::db;

#[tokio::test]
async fn identities_are_stable_across_concurrency_and_distinct_across_lifetimes() {
    let dir = tempfile::tempdir().unwrap();
    let pool = db::init_pool(&dir.path().join("identities.db"))
        .await
        .unwrap();
    db::run_migrations(&pool).await.unwrap();

    let old = "11111111-1111-4111-8111-111111111111";
    let new = "22222222-2222-4222-8222-222222222222";
    sqlx::query("INSERT INTO bots (id, slug) VALUES (?1, 'scout')")
        .bind(old)
        .execute(&pool)
        .await
        .unwrap();
    let (a, b, c) = tokio::join!(
        resolve(&pool, old, "desktop"),
        resolve(&pool, old, "desktop"),
        resolve(&pool, old, "desktop"),
    );
    let first = a.unwrap();
    assert_eq!(first, b.unwrap());
    assert_eq!(first, c.unwrap());
    assert_ne!(
        first.service_identity_id,
        resolve(&pool, old, "telegram")
            .await
            .unwrap()
            .service_identity_id
    );
    assert!(resolve(&pool, "missing", "desktop").await.is_err());

    record_trace(&pool, "trace-1", &first).await.unwrap();
    record_trace(&pool, "trace-1", &first).await.unwrap();
    let mut invalid = first.clone();
    invalid.service_key = "telegram".into();
    assert!(record_trace(&pool, "trace-1", &invalid).await.is_err());

    sqlx::query("DELETE FROM bots WHERE id = ?1")
        .bind(old)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO bots (id, slug) VALUES (?1, 'scout')")
        .bind(new)
        .execute(&pool)
        .await
        .unwrap();
    let fresh = list_for_bot(&pool, new).await.unwrap();
    assert_ne!(first.account_id, fresh.account_id);
    assert!(fresh.items.is_empty());
    assert!(list_for_bot(&pool, "missing").await.is_err());
    let second = resolve(&pool, new, "desktop").await.unwrap();
    assert_ne!(first.account_id, second.account_id);
    assert_ne!(first.service_identity_id, second.service_identity_id);
    assert_eq!(
        resolve_for_account(&pool, &first.account_id, "desktop")
            .await
            .unwrap(),
        first
    );
    let old_provider = resolve_for_account(&pool, &first.account_id, "provider:openai")
        .await
        .unwrap();
    assert_eq!(old_provider.account_id, first.account_id);
    assert!(resolve_for_account(&pool, "unknown-account", "desktop")
        .await
        .is_err());
    record_trace(&pool, "trace-2", &first).await.unwrap();
    let count: i64 =
        sqlx::query_scalar("SELECT count(*) FROM trace_bot_services WHERE account_id = ?1")
            .bind(&first.account_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(count, 2);
}
