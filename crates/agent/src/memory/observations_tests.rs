//! Failure modes: a reprocessed source adds a second record; a stored record can be edited or
//! deleted; search returns records
//! that share no query term, loses an older full match behind many newer partial ones, keeps
//! older equal matches over newer ones, finds nothing for a query of only short words, or
//! misses content SQLite cannot fold or match (a Kelvin sign, a NUL character).
use std::sync::Arc;

use super::*;

async fn store() -> ObservationStore {
    let pool = rushdino_common::test_db::memory_pool()
        .await
        .expect("memory db");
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
        .search_unconsolidated("deploy", 2, &crate::memory_scope::RecallScopes::default())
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
        .append(note(
            "unconsolidated-general",
            "deploy unconsolidated general",
        ))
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
        .search_unconsolidated("deploy", 10, &crate::memory_scope::RecallScopes::default())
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
async fn space_note_observation_never_leaks_to_other_space_or_non_space_chat() {
    let store = store().await;
    let pool = store.pool().clone();
    sqlx::query(
        "INSERT INTO spaces (id, name, path) VALUES ('sp-a', 'A', '/tmp/a'), ('sp-b', 'B', '/tmp/b')",
    )
    .execute(pool.as_ref())
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO space_files (id, space_id, path, conversation_id, mission_id) \
         VALUES ('sf-a', 'sp-a', 'a.md', 'conv-space-a', 'space-file-a')",
    )
    .execute(pool.as_ref())
    .await
    .unwrap();
    store
        .append(NewObservation {
            source_id: "space-a-note".to_owned(),
            provenance: Provenance::Agent,
            kind: ObservationKind::AgentNote,
            signal: None,
            content: "deploy secret token rule for space alpha".to_owned(),
            evidence: Evidence {
                conversation_id: Some("conv-space-a".to_owned()),
                agent_id: Some("scout".to_owned()),
                ..Evidence::default()
            },
        })
        .await
        .unwrap();

    let hits = |bot: Option<&str>, project: Option<&str>| {
        let store = &store;
        let scopes = crate::memory_scope::RecallScopes {
            bot: bot.map(str::to_owned),
            project: project.map(str::to_owned),
        };
        async move {
            store
                .search_unconsolidated("deploy", 10, &scopes)
                .await
                .unwrap()
                .into_iter()
                .map(|o| o.source_id)
                .collect::<Vec<_>>()
        }
    };
    assert_eq!(hits(Some("scout"), Some("sp-a")).await, ["space-a-note"]);
    assert!(hits(Some("scout"), Some("sp-b")).await.is_empty());
    assert!(hits(Some("scout"), None).await.is_empty());
    assert!(hits(Some("other"), Some("sp-a")).await.is_empty());

    // Delegated peer Space observations (`inbox-scout@conv-space-a`) must stay fenced to sp-a.
    store
        .append(NewObservation {
            source_id: "space-a-peer-note".to_owned(),
            provenance: Provenance::Agent,
            kind: ObservationKind::AgentNote,
            signal: None,
            content: "deploy peer note inside space alpha".to_owned(),
            evidence: Evidence {
                conversation_id: Some("inbox-scout@conv-space-a".to_owned()),
                ..Evidence::default()
            },
        })
        .await
        .unwrap();
    let mut sp_a_hits = hits(Some("scout"), Some("sp-a")).await;
    sp_a_hits.sort();
    assert_eq!(sp_a_hits, ["space-a-note", "space-a-peer-note"]);
    assert!(hits(Some("scout"), Some("sp-b")).await.is_empty());
    assert!(hits(Some("scout"), None).await.is_empty());
    assert!(hits(None, None).await.is_empty());

    // Archiving the space_files row must keep both direct and delegated observations fenced to sp-a.
    sqlx::query("UPDATE space_files SET archived_at = '2026-12-22T00:00:00Z' WHERE id = 'sf-a'")
        .execute(pool.as_ref())
        .await
        .unwrap();
    let mut archived_hits = hits(Some("scout"), Some("sp-a")).await;
    archived_hits.sort();
    assert_eq!(archived_hits, ["space-a-note", "space-a-peer-note"]);
    assert!(hits(Some("scout"), Some("sp-b")).await.is_empty());
    assert!(hits(Some("scout"), None).await.is_empty());
    assert!(hits(None, None).await.is_empty());
}
