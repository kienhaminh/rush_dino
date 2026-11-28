//! Failure modes: a hint for an unrelated message (noise every turn), a hint that imports whole
//! records instead of pointing at them, no command telling the agent how to read further, or
//! another bot's Memory in the hint.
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
        "INSERT INTO derived_records (id,scope,kind,subject,attribute,claim_scope,polarity,text,status,created_at,updated_at,memory_scope) \
         VALUES ('b','global','memory','tea','morning','global','positive','The user drinks oolong tea every morning.','active','now','now','bot:scout')",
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
