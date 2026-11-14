//! Failure modes: a hint for an unrelated message (noise every turn), a hint that imports whole
//! records instead of pointing at them, or no
//! command telling the agent how to read further.
use std::sync::Arc;

use sqlx::SqlitePool;

use super::*;

async fn pool() -> Arc<SqlitePool> {
    let pool = Arc::new(rushdino_common::test_db::memory_pool().await.unwrap());
    sqlx::query(
        "INSERT INTO derived_records (id,scope,kind,subject,attribute,claim_scope,polarity,text,status,created_at,updated_at) \
         VALUES ('a','global','memory','invoices','rounding','global','positive',?,'active','now','now')",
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
    let home = tempfile::tempdir().unwrap();
    let pool = pool().await;
    let memory = MemoryManager::new(home.path().to_path_buf());
    let sources = RecallSources {
        pool: pool.as_ref(),
        memory: &memory,
    };
    let related = hint(&sources, "How do invoices round their totals?")
        .await
        .expect("a related message gets a hint");
    assert!(related.contains("Memory:"), "{related}");
    assert!(related.contains("rushdino memory search"), "{related}");
    assert!(
        related.contains('…'),
        "a long record is cut, not imported: {related}"
    );
    assert!(related.chars().count() < 600, "{related}");

    assert!(hint(&sources, "Write a haiku about autumn leaves")
        .await
        .is_none());
    assert!(hint(&sources, "ok").await.is_none());

    // A memory file line counts when no distilled record relates.
    std::fs::write(
        home.path().join("MEMORY.md"),
        "The user drinks oolong tea every morning.\n",
    )
    .unwrap();
    let tea = hint(&sources, "Which tea does the user drink?")
        .await
        .expect("a memory-file line relates");
    assert!(tea.contains("MEMORY.md"), "{tea}");
}
