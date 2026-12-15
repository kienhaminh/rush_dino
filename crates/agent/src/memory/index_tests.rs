use sqlx::SqlitePool;
use std::sync::Arc;

async fn pool() -> Arc<SqlitePool> {
    let pool = Arc::new(rushdino_common::test_db::memory_pool().await.unwrap());
    sqlx::query(
        "INSERT INTO derived_records (id,kind,subject,attribute,claim_scope,polarity,text,status,created_at,updated_at) \
         VALUES ('a','memory','invoices','rounding','global','positive',?,'active','now','now')",
    )
    .bind(format!(
        "Invoices round totals to whole dollars. {}",
        "x".repeat(400)
    ))
    .execute(pool.as_ref())
    .await
    .unwrap();
    pool
}

#[tokio::test]
async fn fts5_search_ranks_bm25_tracks_triggers_and_sanitizes_operators() {
    let pool = pool().await;
    let scopes = vec!["general".to_owned()];

    // Trigger INSERT & stemming (`running` -> `run`).
    sqlx::query(
        "INSERT INTO derived_records (id,kind,subject,attribute,claim_scope,polarity,text,status,created_at,updated_at) \
         VALUES ('m1','memory','builds','schedule','global','positive','Nightly builds run sequentially.','active','2026-01-01T00:00:00Z','2026-01-01T00:00:00Z')",
    )
    .execute(pool.as_ref())
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO derived_records (id,kind,subject,attribute,claim_scope,polarity,text,status,created_at,updated_at) \
         VALUES ('m2','memory','deploy','pipeline','global','positive','The deploy script prepares release archives for staging servers.','active','2026-01-01T00:00:00Z','2026-01-02T00:00:00Z')",
    )
    .execute(pool.as_ref())
    .await
    .unwrap();

    // FTS5 operator keywords & quotes should not error.
    let hits = crate::memory::derived_records::search_memory(
        pool.as_ref(),
        "\"running\" AND OR NOT deploy archive?",
        5,
        &scopes,
    )
    .await
    .unwrap();
    assert!(!hits.is_empty());

    // Stemmed search `"running"` matches `"run"`.
    let stemmed =
        crate::memory::derived_records::search_memory(pool.as_ref(), "running builds", 5, &scopes)
            .await
            .unwrap();
    assert_eq!(stemmed[0].id, "m1");

    // Trigger UPDATE removes old text from index and indexes new text.
    sqlx::query("UPDATE derived_records SET text='Weekly cleanup rotates old logs.' WHERE id='m1'")
        .execute(pool.as_ref())
        .await
        .unwrap();
    let stale = crate::memory::derived_records::search_memory(pool.as_ref(), "nightly", 5, &scopes)
        .await
        .unwrap();
    assert!(stale.iter().all(|r| r.id != "m1"));
    let updated =
        crate::memory::derived_records::search_memory(pool.as_ref(), "rotates", 5, &scopes)
            .await
            .unwrap();
    assert_eq!(updated[0].id, "m1");

    // Trigger DELETE removes record from index.
    sqlx::query("DELETE FROM derived_records WHERE id='m1'")
        .execute(pool.as_ref())
        .await
        .unwrap();
    let after_delete =
        crate::memory::derived_records::search_memory(pool.as_ref(), "rotates", 5, &scopes)
            .await
            .unwrap();
    assert!(after_delete.is_empty());
}
