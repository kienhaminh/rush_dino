//! Failure modes: a reprocessed source adds a second record; a stored record can be edited or
//! deleted; one scope's records leak into another's list or search; search returns records
//! that share no query term, loses an older full match behind many newer partial ones, keeps
//! older equal matches over newer ones, finds nothing for a query of only short words, or
//! misses content SQLite cannot fold or match (a Kelvin sign, a NUL character).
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

#[tokio::test]
async fn an_older_record_matching_every_term_outranks_many_newer_partial_matches() {
    let store = store().await;
    let full = store
        .append(note(
            "full",
            None,
            "Staging deploys need the release checklist",
        ))
        .await
        .unwrap();
    for index in 0..250 {
        store
            .append(note(&format!("n{index}"), None, "staging is warm"))
            .await
            .unwrap();
    }
    let found = store
        .search_unconsolidated(None, "staging release checklist", 5)
        .await
        .unwrap();
    assert_eq!(
        found.first().map(|hit| hit.id.as_str()),
        Some(full.id.as_str())
    );
    assert_eq!(found.len(), 5);
}

#[tokio::test]
async fn a_query_of_only_short_words_matches_it_literally() {
    let store = store().await;
    store.append(note("go", None, "Use Go")).await.unwrap();
    store
        .append(note("ci", None, "CI runs on every push"))
        .await
        .unwrap();
    let found = store.search_unconsolidated(None, "Go", 10).await.unwrap();
    assert_eq!(
        found
            .iter()
            .map(|hit| hit.source_id.as_str())
            .collect::<Vec<_>>(),
        ["go"]
    );
    assert!(store
        .search_unconsolidated(None, "  ", 10)
        .await
        .unwrap()
        .is_empty());
}

#[tokio::test]
async fn a_full_match_in_non_ascii_capitals_outranks_newer_partial_matches() {
    let store = store().await;
    let full = store
        .append(note("full", None, "Cache rules for the ÉCOLE site"))
        .await
        .unwrap();
    for index in 0..10 {
        store
            .append(note(&format!("n{index}"), None, "cache is warm"))
            .await
            .unwrap();
    }
    let found = store
        .search_unconsolidated(None, "école cache", 5)
        .await
        .unwrap();
    assert_eq!(
        found.first().map(|hit| hit.id.as_str()),
        Some(full.id.as_str())
    );
}

#[tokio::test]
async fn a_lowercase_query_finds_content_in_non_ascii_capitals() {
    let store = store().await;
    store
        .append(note("vi", None, "Đừng dùng tabs"))
        .await
        .unwrap();
    let found = store.search_unconsolidated(None, "đừng", 10).await.unwrap();
    assert_eq!(found.len(), 1);
}

#[tokio::test]
async fn a_wildcard_character_in_a_query_is_not_a_wildcard() {
    let store = store().await;
    store
        .append(note("go", None, "Use Go, then CI."))
        .await
        .unwrap();
    assert!(store
        .search_unconsolidated(None, "%", 10)
        .await
        .unwrap()
        .is_empty());
}

#[tokio::test]
async fn a_short_word_matches_only_whole_words() {
    let store = store().await;
    store.append(note("go", None, "We use Go.")).await.unwrap();
    store
        .append(note("good", None, "A good while ago we used Google"))
        .await
        .unwrap();
    let found = store.search_unconsolidated(None, "Go", 10).await.unwrap();
    assert_eq!(
        found
            .iter()
            .map(|hit| hit.source_id.as_str())
            .collect::<Vec<_>>(),
        ["go"]
    );
}

#[tokio::test]
async fn each_short_word_of_a_query_counts_on_its_own() {
    let store = store().await;
    store
        .append(note("both", None, "CI and CD run on every push"))
        .await
        .unwrap();
    store
        .append(note("ci", None, "CI is slow today"))
        .await
        .unwrap();
    let found = store
        .search_unconsolidated(None, "CI CD", 10)
        .await
        .unwrap();
    assert_eq!(
        found
            .iter()
            .map(|hit| hit.source_id.as_str())
            .collect::<Vec<_>>(),
        ["both", "ci"]
    );
}

#[tokio::test]
async fn content_whose_lowercase_is_ascii_is_found() {
    let store = store().await;
    store
        .append(note("kelvin", None, "Report in \u{212A}elvin"))
        .await
        .unwrap();
    let found = store
        .search_unconsolidated(None, "kelvin", 10)
        .await
        .unwrap();
    assert_eq!(found.len(), 1);
}

#[tokio::test]
async fn content_holding_a_nul_character_is_found() {
    let store = store().await;
    store
        .append(note("nul", None, "prefix\0use tabs"))
        .await
        .unwrap();
    let found = store.search_unconsolidated(None, "tabs", 10).await.unwrap();
    assert_eq!(found.len(), 1);
}

#[tokio::test]
async fn among_equal_matches_the_newest_records_are_kept() {
    let store = store().await;
    for source in ["old", "mid", "new"] {
        store
            .append(note(source, None, "Deploy on Fridays"))
            .await
            .unwrap();
    }
    let found = store
        .search_unconsolidated(None, "deploy", 2)
        .await
        .unwrap();
    assert_eq!(
        found
            .iter()
            .map(|hit| hit.source_id.as_str())
            .collect::<Vec<_>>(),
        ["new", "mid"]
    );
}
