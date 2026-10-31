//! Failure modes: a hint for an unrelated message (noise every turn), a hint that imports whole
//! records instead of pointing at them, another Project's item reaching a Project turn, or no
//! command telling the agent how to read further.
use std::sync::Arc;

use sqlx::SqlitePool;

use super::*;

async fn pool() -> Arc<SqlitePool> {
    let pool = Arc::new(
        sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap(),
    );
    rushdino_common::db::run_migrations(&pool).await.unwrap();
    sqlx::query(
        "INSERT INTO projects (id,name,created_at,updated_at) \
         VALUES ('p1','Billing','now','now'), ('p2','Shop','now','now')",
    )
    .execute(pool.as_ref())
    .await
    .unwrap();
    for (id, scope, text) in [
        (
            "a",
            "p1",
            &format!(
                "Invoices round totals to whole dollars. {}",
                "x".repeat(400)
            ),
        ),
        (
            "b",
            "p2",
            &"Shop invoices round totals to whole yen.".to_owned(),
        ),
    ] {
        sqlx::query(
            "INSERT INTO derived_records (id,scope,kind,subject,attribute,claim_scope,polarity,text,status,created_at,updated_at) \
             VALUES (?,?,'memory','invoices','rounding',?,'positive',?,'active','now','now')",
        )
        .bind(id)
        .bind(scope)
        .bind(scope)
        .bind(text)
        .execute(pool.as_ref())
        .await
        .unwrap();
    }
    pool
}

#[tokio::test]
async fn a_related_message_gets_one_short_pointer_and_an_unrelated_one_none() {
    let home = tempfile::tempdir().unwrap();
    let pool = pool().await;
    let memory = MemoryManager::new(home.path().to_path_buf());
    let library = Library::new((*pool).clone(), home.path().to_path_buf(), None);
    let sources = RecallSources {
        pool: pool.as_ref(),
        memory: &memory,
        library: &library,
        graph: None,
    };
    let in_billing = ProjectScope::Project("p1".into());

    let hint = hint(&sources, "How do invoices round their totals?", &in_billing)
        .await
        .expect("a related message gets a hint");
    assert!(hint.contains("Memory [Project Billing]"), "{hint}");
    assert!(hint.contains("rushdino memory search"), "{hint}");
    assert!(
        hint.contains('…'),
        "a long record is cut, not imported: {hint}"
    );
    assert!(hint.chars().count() < 600, "{hint}");
    assert!(!hint.contains("yen"), "another Project leaked: {hint}");

    assert!(
        hint_for(&sources, "Write a haiku about autumn leaves", &in_billing)
            .await
            .is_none()
    );
    assert!(hint_for(&sources, "ok", &in_billing).await.is_none());

    // A memory file line counts when no distilled record relates.
    std::fs::write(
        home.path().join("MEMORY.md"),
        "The user drinks oolong tea every morning.\n",
    )
    .unwrap();
    let tea = hint_for(
        &sources,
        "Which tea does the user drink?",
        &ProjectScope::Main,
    )
    .await
    .expect("a memory-file line relates");
    assert!(tea.contains("MEMORY.md"), "{tea}");
}

async fn hint_for(
    sources: &RecallSources<'_>,
    message: &str,
    scope: &ProjectScope,
) -> Option<String> {
    hint(sources, message, scope).await
}
