//! Failure modes: a reprocessed source adds a second record; a stored record can be edited or
//! deleted; search returns records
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

fn note(source: &str, content: &str) -> NewObservation {
    NewObservation {
        source_id: source.to_owned(),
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
    let first = store.append(note("s1", "tabs")).await.unwrap();
    let again = store.append(note("s1", "spaces")).await.unwrap();
    assert_eq!(first.id, again.id);
    assert_eq!(again.content, "tabs");
    assert_eq!(store.list_since(0, 10).await.unwrap().len(), 1);
}

#[tokio::test]
async fn records_cannot_be_edited_or_deleted() {
    let store = store().await;
    store.append(note("s1", "tabs")).await.unwrap();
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
async fn search_matches_literal_terms_unicode_and_whole_short_words() {
    let store = store().await;
    for (source, content) in [
        ("tabs", "The user prefers tabs over spaces"),
        ("deploy", "Deploys run on Fridays"),
        ("vi", "Đừng dùng spaces"),
        ("kelvin", "Report in \u{212A}elvin"),
        ("nul", "prefix\0use tabs"),
        ("go", "We use Go."),
        ("good", "A good while ago we used Google"),
        ("both", "CI and CD run on every push"),
        ("ci", "CI is slow today"),
    ] {
        store.append(note(source, content)).await.unwrap();
    }
    let cases: &[(&str, &[&str])] = &[
        ("Which TABS?", &["nul", "tabs"]),
        ("kubernetes", &[]),
        ("  ", &[]),
        ("%", &[]),
        ("đừng", &["vi"]),
        ("kelvin", &["kelvin"]),
        ("Go", &["go"]),
        ("CI CD", &["both", "ci"]),
    ];
    let scopes = crate::memory_scope::RecallScopes::default();
    for (query, expected) in cases {
        let found = store
            .search_unconsolidated(query, 10, &scopes)
            .await
            .unwrap();
        assert_eq!(
            found
                .iter()
                .map(|hit| hit.source_id.as_str())
                .collect::<Vec<_>>(),
            *expected,
            "query {query:?}"
        );
    }
}

#[tokio::test]
async fn an_older_record_matching_every_term_outranks_many_newer_partial_matches() {
    let store = store().await;
    let full = store
        .append(note("full", "Staging deploys need the release checklist"))
        .await
        .unwrap();
    for index in 0..250 {
        store
            .append(note(&format!("n{index}"), "staging is warm"))
            .await
            .unwrap();
    }
    let found = store
        .search_unconsolidated(
            "staging release checklist",
            5,
            &crate::memory_scope::RecallScopes::default(),
        )
        .await
        .unwrap();
    assert_eq!(
        found.first().map(|hit| hit.id.as_str()),
        Some(full.id.as_str())
    );
    assert_eq!(found.len(), 5);
}

#[tokio::test]
async fn a_full_match_in_non_ascii_capitals_outranks_newer_partial_matches() {
    let store = store().await;
    let full = store
        .append(note("full", "Cache rules for the ÉCOLE site"))
        .await
        .unwrap();
    for index in 0..10 {
        store
            .append(note(&format!("n{index}"), "cache is warm"))
            .await
            .unwrap();
    }
    let found = store
        .search_unconsolidated(
            "école cache",
            5,
            &crate::memory_scope::RecallScopes::default(),
        )
        .await
        .unwrap();
    assert_eq!(
        found.first().map(|hit| hit.id.as_str()),
        Some(full.id.as_str())
    );
}

#[tokio::test]
async fn among_equal_matches_the_newest_records_are_kept() {
    let store = store().await;
    for source in ["old", "mid", "new"] {
        store
            .append(note(source, "Deploy on Fridays"))
            .await
            .unwrap();
    }
    let found = store
        .search_unconsolidated(
            "deploy",
            2,
            &crate::memory_scope::RecallScopes::default(),
        )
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

#[tokio::test]
async fn search_unconsolidated_filters_past_checkpoint_and_respects_scopes() {
    let store = store().await;
    let pool = store.pool().clone();

    let consolidated = store
        .append(note("old-consolidated", "deploy consolidated checklist"))
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO dream_checkpoints (singleton, message_rowid, tool_rowid, observation_sequence, updated_at) \
         VALUES (1, 0, 0, ?1, 'now') \
         ON CONFLICT(singleton) DO UPDATE SET observation_sequence = excluded.observation_sequence",
    )
    .bind(consolidated.sequence)
    .execute(pool.as_ref())
    .await
    .unwrap();

    store
        .append(note("unconsolidated-general", "deploy unconsolidated general"))
        .await
        .unwrap();
    store
        .append(NewObservation {
            source_id: "scout-obs".to_owned(),
            provenance: Provenance::Agent,
            kind: ObservationKind::AgentNote,
            signal: None,
            content: "deploy scout private".to_owned(),
            evidence: Evidence {
                conversation_id: Some("inbox-scout@desktop".to_owned()),
                ..Evidence::default()
            },
        })
        .await
        .unwrap();
    store
        .append(NewObservation {
            source_id: "builder-agent-id".to_owned(),
            provenance: Provenance::Agent,
            kind: ObservationKind::AgentNote,
            signal: None,
            content: "deploy builder private".to_owned(),
            evidence: Evidence {
                agent_id: Some("builder".to_owned()),
                ..Evidence::default()
            },
        })
        .await
        .unwrap();
    store
        .append(NewObservation {
            source_id: "channel-obs".to_owned(),
            provenance: Provenance::ThirdParty,
            kind: ObservationKind::Feedback,
            signal: None,
            content: "deploy channel outside".to_owned(),
            evidence: Evidence {
                conversation_id: Some("channel-tg1".to_owned()),
                ..Evidence::default()
            },
        })
        .await
        .unwrap();

    let default_hits: Vec<String> = store
        .search_unconsolidated(
            "deploy",
            10,
            &crate::memory_scope::RecallScopes::default(),
        )
        .await
        .unwrap()
        .into_iter()
        .map(|o| o.source_id)
        .collect();
    assert_eq!(default_hits, ["unconsolidated-general"]);

    let mut scout_hits: Vec<String> = store
        .search_unconsolidated(
            "deploy",
            10,
            &crate::memory_scope::RecallScopes {
                bot: Some("scout".to_owned()),
                project: None,
            },
        )
        .await
        .unwrap()
        .into_iter()
        .map(|o| o.source_id)
        .collect();
    scout_hits.sort();
    assert_eq!(scout_hits, ["scout-obs", "unconsolidated-general"]);
}

#[tokio::test]
async fn a_result_saved_from_an_ordinary_chat_leaves_that_chat_out_of_the_space() {
    let store = store().await;
    let pool = store.pool().clone();
    sqlx::query("INSERT INTO spaces (id, name, path) VALUES ('sp1', 'App', '/tmp/app')")
        .execute(pool.as_ref())
        .await
        .unwrap();
    // A bot saved a Result from the operator's Main chat; an old Build Session chat was imported.
    sqlx::query(
        "INSERT INTO space_results (id, space_id, title, path, bot_id, conversation_id) VALUES \
         ('r1', 'sp1', 'Report', 'report.md', 'writer', 'main-chat'), \
         ('r2', 'sp1', 'Old session', NULL, NULL, 'session-chat')",
    )
    .execute(pool.as_ref())
    .await
    .unwrap();
    for (source, conversation) in [("main-obs", "main-chat"), ("session-obs", "session-chat")] {
        store
            .append(NewObservation {
                source_id: source.to_owned(),
                provenance: Provenance::User,
                kind: ObservationKind::AgentNote,
                signal: None,
                content: format!("deploy note from {conversation}"),
                evidence: Evidence {
                    conversation_id: Some(conversation.to_owned()),
                    ..Evidence::default()
                },
            })
            .await
            .unwrap();
    }
    let hits = |project: Option<&str>| {
        let store = &store;
        let scopes = crate::memory_scope::RecallScopes {
            bot: None,
            project: project.map(str::to_owned),
        };
        async move {
            let mut ids: Vec<String> = store
                .search_unconsolidated("deploy", 10, &scopes)
                .await
                .unwrap()
                .into_iter()
                .map(|o| o.source_id)
                .collect();
            ids.sort();
            ids
        }
    };
    assert_eq!(hits(None).await, ["main-obs"]);
    assert_eq!(hits(Some("sp1")).await, ["main-obs", "session-obs"]);
}
