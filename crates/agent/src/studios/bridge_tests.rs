use std::collections::BTreeMap;

use serde_json::json;

use super::*;
use crate::studios::{Publish, StudioStore};

async fn store() -> (tempfile::TempDir, StudioStore) {
    let home = tempfile::tempdir().unwrap();
    let pool = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    rushdino_common::db::run_migrations(&pool).await.unwrap();
    let store = StudioStore::new(pool, home.path().to_path_buf());
    (home, store)
}

async fn publish(store: &StudioStore, permissions: serde_json::Value) -> i64 {
    let manifest = json!({
        "schema": 1,
        "name": "Music studio",
        "entry": "index.html",
        "permissions": permissions,
        "actions": [{"name": "addTrack"}],
    });
    let files = BTreeMap::from([
        ("studio.json".to_owned(), manifest.to_string()),
        ("index.html".to_owned(), "<h1>hi</h1>".to_owned()),
    ]);
    store
        .publish(Publish {
            studio: "music",
            files,
            delete: Vec::new(),
            author: "operator",
        })
        .await
        .unwrap()
        .revision
}

/// A ready revision with storage and agent: the operator approves the first.
async fn bridged(store: &StudioStore) -> i64 {
    let revision = publish(store, json!({"storage": true, "agent": true})).await;
    store
        .decide(
            "music",
            revision,
            crate::studios::Decision::Approve,
            "local",
        )
        .await
        .unwrap();
    revision
}

async fn add_project(store: &StudioStore, id: &str) {
    sqlx::query(
        "INSERT INTO projects (id, name, created_at, updated_at) VALUES (?, ?, 'now', 'now')",
    )
    .bind(id)
    .bind(id)
    .execute(&store.pool)
    .await
    .unwrap();
}

#[tokio::test]
async fn storage_round_trips_values_in_the_studio_data_directory() {
    let (home, store) = store().await;
    let revision = bridged(&store).await;
    assert_eq!(
        store.storage_get("music", revision, "song").await.unwrap(),
        None
    );
    store
        .storage_set("music", revision, "song", Some(json!({"tempo": 120})))
        .await
        .unwrap();
    store
        .storage_set("music", revision, "tracks.v1", Some(json!(["bass"])))
        .await
        .unwrap();
    assert_eq!(
        store.storage_get("music", revision, "song").await.unwrap(),
        Some(json!({"tempo": 120}))
    );
    let listed = store.storage_list("music", revision).await.unwrap();
    let keys: Vec<&str> = listed.iter().map(|entry| entry.key.as_str()).collect();
    assert_eq!(keys, ["song", "tracks.v1"]);
    assert!(listed[0].bytes > 0);
    assert!(home.path().join("studios/music/data/song").is_file());

    store
        .storage_set("music", revision, "song", None)
        .await
        .unwrap();
    assert_eq!(
        store.storage_get("music", revision, "song").await.unwrap(),
        None
    );
    assert_eq!(
        store.storage_list("music", revision).await.unwrap().len(),
        1
    );

    store.delete("music").await.unwrap();
    assert!(!home.path().join("studios/music/data").exists());
}

#[tokio::test]
async fn storage_needs_the_permission_on_a_ready_revision() {
    let (_home, store) = store().await;
    let plain = publish(&store, json!({})).await;
    let refused = store
        .storage_set("music", plain, "song", Some(json!(1)))
        .await
        .unwrap_err();
    assert!(
        matches!(
            refused,
            AppError::Refused {
                code: PERMISSION_MISSING,
                ..
            }
        ),
        "{refused:?}"
    );

    let pending = publish(&store, json!({"storage": true})).await;
    assert!(
        store.storage_get("music", pending, "song").await.is_err(),
        "a revision awaiting approval has no bridge"
    );
    assert!(store.storage_list("music", 99).await.is_err());
    assert!(store.storage_list("other", 1).await.is_err());
}

#[tokio::test]
async fn storage_refuses_bad_keys_and_oversized_values() {
    let (_home, store) = store().await;
    let revision = bridged(&store).await;
    for key in ["", ".hidden", "a/b", "../x", "a b", &"k".repeat(129)] {
        assert!(
            store
                .storage_set("music", revision, key, Some(json!(1)))
                .await
                .is_err(),
            "{key:?}"
        );
    }
    let big = "x".repeat(MAX_STORAGE_VALUE_BYTES);
    assert!(store
        .storage_set("music", revision, "big", Some(json!(big)))
        .await
        .is_err());
}

#[tokio::test]
async fn storage_total_is_capped_but_replacing_a_value_frees_its_space() {
    let (_home, store) = store().await;
    let revision = bridged(&store).await;
    let chunk = json!("x".repeat(MAX_STORAGE_VALUE_BYTES - 16));
    let fits = MAX_STORAGE_BYTES / MAX_STORAGE_VALUE_BYTES;
    for i in 0..fits {
        store
            .storage_set("music", revision, &format!("k{i}"), Some(chunk.clone()))
            .await
            .unwrap();
    }
    let full = store
        .storage_set("music", revision, "one-more", Some(chunk.clone()))
        .await
        .unwrap_err();
    assert!(full.to_string().contains("storage"), "{full}");
    store
        .storage_set("music", revision, "k0", Some(chunk))
        .await
        .expect("replacing a value counts only the difference");
}

#[tokio::test]
async fn one_session_per_studio_and_project() {
    let (_home, store) = store().await;
    bridged(&store).await;
    add_project(&store, "album").await;
    let unbound = store.open_session("music", None).await.unwrap();
    assert_eq!(unbound.studio_id, "music");
    assert_eq!(unbound.project_id, None);
    assert_eq!(
        store
            .open_session("music", None)
            .await
            .unwrap()
            .conversation_id,
        unbound.conversation_id
    );
    let bound = store.open_session("music", Some("album")).await.unwrap();
    assert_ne!(bound.conversation_id, unbound.conversation_id);
    assert_eq!(bound.project_id.as_deref(), Some("album"));

    let (source, kind, project): (String, String, Option<String>) =
        sqlx::query_as("SELECT source, kind, project_id FROM conversations WHERE id = ?")
            .bind(&bound.conversation_id)
            .fetch_one(&store.pool)
            .await
            .unwrap();
    assert_eq!(
        (source.as_str(), kind.as_str(), project.as_deref()),
        (STUDIO_SESSION_SOURCE, "user", Some("album"))
    );
    assert_eq!(
        store
            .session_by_conversation(&bound.conversation_id)
            .await
            .unwrap()
            .unwrap()
            .project_id
            .as_deref(),
        Some("album")
    );
    assert!(store
        .session_by_conversation("desktop")
        .await
        .unwrap()
        .is_none());

    assert!(store.open_session("music", Some("missing")).await.is_err());
    assert!(store.open_session("nope", None).await.is_err());
}

#[tokio::test]
async fn published_state_is_bounded_and_read_back() {
    let (_home, store) = store().await;
    let revision = bridged(&store).await;
    let session = store.open_session("music", None).await.unwrap();
    assert_eq!(session.state, None);
    store
        .publish_state(
            "music",
            &session.conversation_id,
            revision,
            json!({"tracks": ["bass"], "tempo": 120}),
        )
        .await
        .unwrap();
    let read = store
        .session_by_conversation(&session.conversation_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(read.state, Some(json!({"tracks": ["bass"], "tempo": 120})));
    assert_eq!(read.state_revision, Some(revision));
    assert!(read.state_updated_at.is_some());

    let huge = json!("x".repeat(MAX_STATE_BYTES));
    assert!(store
        .publish_state("music", &session.conversation_id, revision, huge)
        .await
        .is_err());
    assert!(
        store
            .publish_state("music", "desktop", revision, json!({}))
            .await
            .is_err(),
        "state belongs to a session of this Studio"
    );
}

#[tokio::test]
async fn agent_messages_need_the_agent_permission() {
    let (_home, store) = store().await;
    let plain = publish(&store, json!({})).await;
    assert!(matches!(
        store
            .require_permission("music", plain, Bridge::Agent)
            .await,
        Err(AppError::Refused {
            code: PERMISSION_MISSING,
            ..
        })
    ));
    let revision = bridged(&store).await;
    store
        .require_permission("music", revision, Bridge::Agent)
        .await
        .unwrap();
}

#[tokio::test]
async fn active_manifest_lists_declared_actions() {
    let (_home, store) = store().await;
    assert!(store.active_manifest("music").await.is_err());
    let revision = publish(&store, json!({})).await;
    let (active, manifest) = store.active_manifest("music").await.unwrap();
    assert_eq!(active, revision);
    assert_eq!(manifest.actions[0].name, "addTrack");
}
