//! Failure modes: a reprocessed source adds a second record; a stored record can be edited or
//! deleted; one scope's records leak into another's list or search; search returns records
//! that share no query term.
use std::sync::Arc;

use rushdino_common::db::run_migrations;
use sqlx::SqlitePool;

use super::*;

async fn store() -> ObservationStore {
    let pool = SqlitePool::connect(":memory:").await.expect("sqlite");
    run_migrations(&pool).await.expect("migrations");
    ObservationStore::new(Arc::new(pool))
}

fn note(source: &str, project: Option<&str>, content: &str) -> NewObservation {
    NewObservation {
        source_id: source.to_owned(),
        project_id: project.map(str::to_owned),
        provenance: Provenance::Agent,
        kind: ObservationKind::AgentNote,
        signal: None,
        content: content.to_owned(),
        evidence: Evidence::default(),
    }
}

#[tokio::test]
async fn reprocessing_a_source_keeps_one_record() {
    let store = store().await;
    let first = store.append(note("s1", None, "tabs")).await.unwrap();
    let again = store.append(note("s1", None, "spaces")).await.unwrap();
    assert_eq!(first.id, again.id);
    assert_eq!(again.content, "tabs");
    assert_eq!(store.list_since(None, 0, 10).await.unwrap().len(), 1);
}

#[tokio::test]
async fn records_cannot_be_edited_or_deleted() {
    let store = store().await;
    store.append(note("s1", None, "tabs")).await.unwrap();
    let pool = store.pool.clone();
    assert!(sqlx::query("UPDATE observations SET content='x'")
        .execute(pool.as_ref())
        .await
        .is_err());
    assert!(sqlx::query("DELETE FROM observations")
        .execute(pool.as_ref())
        .await
        .is_err());
}

#[tokio::test]
async fn scopes_stay_separate() {
    let store = store().await;
    let global = store
        .append(note("g", None, "release notes style"))
        .await
        .unwrap();
    store
        .append(note("p", Some("alpha"), "release checklist"))
        .await
        .unwrap();
    let listed = store.list_since(None, 0, 10).await.unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].id, global.id);
    assert!(store
        .list_since(None, global.sequence, 10)
        .await
        .unwrap()
        .is_empty());
    let found = store
        .search_unconsolidated(Some("alpha"), "release", 10)
        .await
        .unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].project_id.as_deref(), Some("alpha"));
}

#[tokio::test]
async fn search_needs_a_shared_term() {
    let store = store().await;
    store
        .append(note("a", None, "The user prefers tabs over spaces"))
        .await
        .unwrap();
    store
        .append(note("b", None, "Deploys run on Fridays"))
        .await
        .unwrap();
    let found = store
        .search_unconsolidated(None, "Which TABS?", 10)
        .await
        .unwrap();
    assert_eq!(found.len(), 1);
    assert!(found[0].content.contains("tabs"));
    assert!(store
        .search_unconsolidated(None, "kubernetes", 10)
        .await
        .unwrap()
        .is_empty());
}
