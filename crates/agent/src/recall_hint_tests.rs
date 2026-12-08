//! Failure modes: a hint for an unrelated message (noise every turn), a hint that imports whole
//! records instead of pointing at them, no command telling the agent how to read further, or
//! another bot's Memory in the hint.
use std::sync::Arc;

use sqlx::SqlitePool;

use super::*;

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
async fn a_related_message_gets_one_short_pointer_and_an_unrelated_one_none() {
    let pool = pool().await;
    let sources = RecallSources {
        pool: pool.as_ref(),
        scopes: RecallScopes::default(),
    };
    let related = hint(&sources, "How do invoices round their totals?")
        .await
        .expect("a related message gets a hint");
    assert!(related.contains("Memory:"), "{related}");
    assert!(related.contains("`memory` tool"), "{related}");
    assert!(
        related.contains('…'),
        "a long record is cut, not imported: {related}"
    );
    assert!(related.chars().count() < 600, "{related}");

    assert!(hint(&sources, "Write a haiku about autumn leaves")
        .await
        .is_none());
    assert!(hint(&sources, "ok").await.is_none());

    // Another bot's record never reaches this turn's hint.
    sqlx::query(
        "INSERT INTO derived_records (id,kind,subject,attribute,claim_scope,polarity,text,status,created_at,updated_at,memory_scope) \
         VALUES ('b','memory','tea','morning','global','positive','The user drinks oolong tea every morning.','active','now','now','bot:scout')",
    )
    .execute(pool.as_ref())
    .await
    .unwrap();
    assert!(hint(&sources, "Which tea does the user drink?")
        .await
        .is_none());
    let scout = RecallSources {
        pool: pool.as_ref(),
        scopes: RecallScopes {
            bot: Some("scout".into()),
            project: None,
        },
    };
    assert!(hint(&scout, "Which tea does the user drink?")
        .await
        .is_some());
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
    let hits = crate::dreaming::records::search_memory(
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
        crate::dreaming::records::search_memory(pool.as_ref(), "running builds", 5, &scopes)
            .await
            .unwrap();
    assert_eq!(stemmed[0].id, "m1");

    // Trigger UPDATE removes old text from index and indexes new text.
    sqlx::query("UPDATE derived_records SET text='Weekly cleanup rotates old logs.' WHERE id='m1'")
        .execute(pool.as_ref())
        .await
        .unwrap();
    let stale = crate::dreaming::records::search_memory(pool.as_ref(), "nightly", 5, &scopes)
        .await
        .unwrap();
    assert!(stale.iter().all(|r| r.id != "m1"));
    let updated = crate::dreaming::records::search_memory(pool.as_ref(), "rotates", 5, &scopes)
        .await
        .unwrap();
    assert_eq!(updated[0].id, "m1");

    // Trigger DELETE removes record from index.
    sqlx::query("DELETE FROM derived_records WHERE id='m1'")
        .execute(pool.as_ref())
        .await
        .unwrap();
    let after_delete =
        crate::dreaming::records::search_memory(pool.as_ref(), "rotates", 5, &scopes)
            .await
            .unwrap();
    assert!(after_delete.is_empty());
}
