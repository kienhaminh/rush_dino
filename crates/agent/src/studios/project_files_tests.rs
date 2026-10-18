use std::collections::BTreeMap;

use serde_json::{json, Value};

use super::*;
use crate::studios::{bridge::PERMISSION_MISSING, Decision, Publish, StudioStore};

async fn store() -> (tempfile::TempDir, StudioStore) {
    let home = tempfile::tempdir().unwrap();
    let pool = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    rushdino_common::db::run_migrations(&pool).await.unwrap();
    sqlx::query(
        "INSERT INTO projects (id, name, created_at, updated_at) VALUES ('album', 'Album', 'now', 'now')",
    )
    .execute(&pool)
    .await
    .unwrap();
    let store = StudioStore::new(pool, home.path().to_path_buf());
    (home, store)
}

/// Publishes a revision asking for `permissions` and approves it when it waits.
async fn ready(store: &StudioStore, permissions: Value) -> i64 {
    let manifest = json!({
        "schema": 1,
        "name": "Music studio",
        "entry": "index.html",
        "permissions": permissions,
    });
    let files = BTreeMap::from([
        ("studio.json".to_owned(), manifest.to_string()),
        ("index.html".to_owned(), "<h1>hi</h1>".to_owned()),
    ]);
    let view = store
        .publish(Publish {
            studio: "music",
            files,
            delete: Vec::new(),
            author: "operator",
        })
        .await
        .unwrap();
    if view.status != "ready" {
        store
            .decide("music", view.revision, Decision::Approve, "local")
            .await
            .unwrap();
    }
    view.revision
}

async fn bound(store: &StudioStore) -> String {
    store
        .open_session("music", Some("album"))
        .await
        .unwrap()
        .conversation_id
}

fn refused_with(result: Result<impl std::fmt::Debug>, expected: &str) {
    match result {
        Err(AppError::Refused { code, .. }) => assert_eq!(code, expected),
        other => panic!("expected refusal {expected}, got {other:?}"),
    }
}

#[tokio::test]
async fn readwrite_round_trips_text_in_the_managed_folder() {
    let (home, store) = store().await;
    let revision = ready(&store, json!({"projectFiles": "readwrite"})).await;
    let session = bound(&store).await;

    let written = store
        .project_file_write("music", &session, revision, "notes/set-list.md", "# Set\n")
        .await
        .unwrap();
    assert!(written.created);
    let on_disk = home.path().join("projects/album/library/notes/set-list.md");
    assert_eq!(std::fs::read_to_string(on_disk).unwrap(), "# Set\n");

    let read = store
        .project_file_read("music", &session, revision, "notes/set-list.md")
        .await
        .unwrap();
    assert_eq!(read.content, "# Set\n");
    assert_eq!(read.digest, written.digest);

    let replaced = store
        .project_file_write(
            "music",
            &session,
            revision,
            "notes/set-list.md",
            "# Set 2\n",
        )
        .await
        .unwrap();
    assert!(!replaced.created);
    assert_ne!(replaced.digest, written.digest);

    let listing = store
        .project_files_list("music", &session, revision)
        .await
        .unwrap();
    assert_eq!(
        listing
            .entries
            .iter()
            .map(|entry| (entry.path.as_str(), entry.bytes))
            .collect::<Vec<_>>(),
        vec![("notes/set-list.md", 8)]
    );
    assert!(!listing.truncated);
}

#[tokio::test]
async fn an_unbound_session_has_no_project_files() {
    let (_home, store) = store().await;
    let revision = ready(&store, json!({"projectFiles": "readwrite"})).await;
    let unbound = store
        .open_session("music", None)
        .await
        .unwrap()
        .conversation_id;
    refused_with(
        store.project_files_list("music", &unbound, revision).await,
        SESSION_UNBOUND,
    );
    refused_with(
        store
            .project_file_read("music", &unbound, revision, "a.md")
            .await,
        SESSION_UNBOUND,
    );
    refused_with(
        store
            .project_file_write("music", &unbound, revision, "a.md", "x")
            .await,
        SESSION_UNBOUND,
    );
}

#[tokio::test]
async fn read_access_reads_but_never_writes() {
    let (home, store) = store().await;
    let none = ready(&store, json!({})).await;
    let read = ready(&store, json!({"projectFiles": "read"})).await;
    let session = bound(&store).await;
    let managed = home.path().join("projects/album/library");
    std::fs::create_dir_all(&managed).unwrap();
    std::fs::write(managed.join("brief.md"), "brief").unwrap();

    refused_with(
        store.project_files_list("music", &session, none).await,
        PERMISSION_MISSING,
    );
    assert_eq!(
        store
            .project_file_read("music", &session, read, "brief.md")
            .await
            .unwrap()
            .content,
        "brief"
    );
    refused_with(
        store
            .project_file_write("music", &session, read, "brief.md", "changed")
            .await,
        PERMISSION_MISSING,
    );
    assert_eq!(
        std::fs::read_to_string(managed.join("brief.md")).unwrap(),
        "brief"
    );
}

#[tokio::test]
async fn files_stay_inside_the_managed_folder() {
    let (home, store) = store().await;
    let revision = ready(&store, json!({"projectFiles": "readwrite"})).await;
    let session = bound(&store).await;
    std::fs::create_dir_all(home.path().join("projects")).unwrap();
    std::fs::write(home.path().join("projects/secret.md"), "secret").unwrap();
    for path in [
        "../secret.md",
        "/etc/hosts",
        "",
        ".git/config",
        ".env",
        "a/../../secret.md",
    ] {
        assert!(
            store
                .project_file_read("music", &session, revision, path)
                .await
                .is_err(),
            "read {path:?} should be refused"
        );
        assert!(
            store
                .project_file_write("music", &session, revision, path, "x")
                .await
                .is_err(),
            "write {path:?} should be refused"
        );
    }
    let managed = home.path().join("projects/album/library");
    std::fs::create_dir_all(&managed).unwrap();
    std::os::unix::fs::symlink(home.path().join("projects"), managed.join("out")).unwrap();
    assert!(store
        .project_file_read("music", &session, revision, "out/secret.md")
        .await
        .is_err());
    assert!(store
        .project_file_write("music", &session, revision, "out/new.md", "x")
        .await
        .is_err());
    assert!(!home.path().join("projects/new.md").exists());
}

#[tokio::test]
async fn approved_specs_and_uploads_are_read_only() {
    let (home, store) = store().await;
    let revision = ready(&store, json!({"projectFiles": "readwrite"})).await;
    let session = bound(&store).await;
    let managed = home.path().join("projects/album/library");
    std::fs::create_dir_all(managed.join("specs")).unwrap();
    std::fs::create_dir_all(managed.join("uploads")).unwrap();
    std::fs::write(managed.join("specs/tour.md"), "approved").unwrap();
    std::fs::write(managed.join("uploads/rider.pdf"), "pdf").unwrap();

    for path in [
        "specs/tour.md",
        "specs/new.md",
        "uploads/rider.pdf",
        "uploads/new.txt",
    ] {
        refused_with(
            store
                .project_file_write("music", &session, revision, path, "x")
                .await,
            READ_ONLY,
        );
    }
    assert_eq!(
        std::fs::read_to_string(managed.join("specs/tour.md")).unwrap(),
        "approved"
    );
    store
        .project_file_write("music", &session, revision, "specs/tour.draft.md", "draft")
        .await
        .unwrap();
    assert_eq!(
        store
            .project_file_read("music", &session, revision, "specs/tour.md")
            .await
            .unwrap()
            .content,
        "approved"
    );
}

#[tokio::test]
async fn content_is_bounded_utf8_text() {
    let (home, store) = store().await;
    let revision = ready(&store, json!({"projectFiles": "readwrite"})).await;
    let session = bound(&store).await;
    let big = "a".repeat(MAX_PROJECT_FILE_BYTES + 1);
    assert!(store
        .project_file_write("music", &session, revision, "big.md", &big)
        .await
        .is_err());
    let managed = home.path().join("projects/album/library");
    std::fs::create_dir_all(&managed).unwrap();
    std::fs::write(managed.join("cover.png"), [0xff, 0xd8, 0x00]).unwrap();
    assert!(store
        .project_file_read("music", &session, revision, "cover.png")
        .await
        .is_err());
    assert!(matches!(
        store
            .project_file_read("music", &session, revision, "missing.md")
            .await,
        Err(AppError::NotFound(_))
    ));
}

#[tokio::test]
async fn a_session_of_another_studio_is_not_found() {
    let (_home, store) = store().await;
    let revision = ready(&store, json!({"projectFiles": "read"})).await;
    let session = bound(&store).await;
    assert!(matches!(
        store.project_files_list("other", &session, revision).await,
        Err(AppError::NotFound(_))
    ));
    assert!(matches!(
        store
            .project_files_list("music", "no-such-conversation", revision)
            .await,
        Err(AppError::NotFound(_))
    ));
}

#[tokio::test]
async fn a_project_without_a_managed_folder_lists_nothing() {
    let (_home, store) = store().await;
    let revision = ready(&store, json!({"projectFiles": "read"})).await;
    let session = bound(&store).await;
    let listing = store
        .project_files_list("music", &session, revision)
        .await
        .unwrap();
    assert!(listing.entries.is_empty());
}
