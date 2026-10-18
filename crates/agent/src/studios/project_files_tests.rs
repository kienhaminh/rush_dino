use std::collections::BTreeMap;

use serde_json::{json, Value};

use rushdino_security::workspace_fs::digest;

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

async fn ready(store: &StudioStore, permissions: Value) -> i64 {
    ready_in(store, "music", permissions).await
}

/// Publishes a revision of `studio` asking for `permissions` and approves it
/// when it waits.
async fn ready_in(store: &StudioStore, studio: &str, permissions: Value) -> i64 {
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
            studio,
            files,
            delete: Vec::new(),
            author: "operator",
        })
        .await
        .unwrap();
    if view.status != "ready" {
        store
            .decide(studio, view.revision, Decision::Approve, "local")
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

/// A write with no base digest.
async fn write(
    store: &StudioStore,
    session: &str,
    revision: i64,
    path: &str,
    content: &str,
) -> Result<ProjectFileWritten> {
    store
        .project_file_write("music", session, revision, path, content, None)
        .await
}

/// A validation refusal whose message says `why`.
fn invalid_because(result: Result<impl std::fmt::Debug>, why: &str) {
    match result {
        Err(AppError::Validation(message)) if message.contains(why) => {}
        other => panic!("expected a validation refusal saying {why:?}, got {other:?}"),
    }
}

fn invalid(result: Result<impl std::fmt::Debug>, what: &str) {
    assert!(
        matches!(result, Err(AppError::Validation(_))),
        "{what}: expected a validation refusal, got {result:?}"
    );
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

    let written = write(&store, &session, revision, "notes/set-list.md", "# Set\n")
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

    let replaced = write(&store, &session, revision, "notes/set-list.md", "# Set 2\n")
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
        write(&store, &unbound, revision, "a.md", "x").await,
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
        write(&store, &session, read, "brief.md", "changed").await,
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
    // `..` from the managed folder lands here.
    let outside = home.path().join("projects/album/secret.md");
    std::fs::create_dir_all(home.path().join("projects/album/library")).unwrap();
    std::fs::write(&outside, "secret").unwrap();
    for path in [
        "../secret.md",
        "a/../../secret.md",
        outside.to_str().unwrap(),
        "",
        ".git/config",
        ".env",
        ".ENV",
    ] {
        invalid(
            store
                .project_file_read("music", &session, revision, path)
                .await,
            path,
        );
        invalid(write(&store, &session, revision, path, "x").await, path);
    }
    assert_eq!(std::fs::read_to_string(&outside).unwrap(), "secret");
    let managed = home.path().join("projects/album/library");
    std::os::unix::fs::symlink(home.path().join("projects/album"), managed.join("out")).unwrap();
    invalid(
        store
            .project_file_read("music", &session, revision, "out/secret.md")
            .await,
        "linked folder",
    );
    invalid(
        write(&store, &session, revision, "out/new.md", "x").await,
        "linked folder",
    );
    assert!(!home.path().join("projects/album/new.md").exists());
}

#[tokio::test]
async fn a_linked_managed_folder_is_refused() {
    let (home, store) = store().await;
    let revision = ready(&store, json!({"projectFiles": "readwrite"})).await;
    let session = bound(&store).await;
    let elsewhere = tempfile::tempdir().unwrap();
    std::fs::write(elsewhere.path().join("secret.md"), "secret").unwrap();
    std::fs::create_dir_all(home.path().join("projects/album")).unwrap();
    std::os::unix::fs::symlink(elsewhere.path(), home.path().join("projects/album/library"))
        .unwrap();
    invalid(
        store
            .project_file_read("music", &session, revision, "secret.md")
            .await,
        "read through a linked library",
    );
    invalid(
        store.project_files_list("music", &session, revision).await,
        "list through a linked library",
    );
    invalid(
        write(&store, &session, revision, "new.md", "x").await,
        "write through a linked library",
    );
    assert!(!elsewhere.path().join("new.md").exists());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn concurrent_first_writes_share_the_new_managed_folder() {
    let (home, store) = store().await;
    let revision = ready(&store, json!({"projectFiles": "readwrite"})).await;
    let session = bound(&store).await;
    let writes = (0..32).map(|n| {
        let (store, session) = (&store, &session);
        async move { write(store, session, revision, &format!("n/{n}.md"), "x").await }
    });
    for written in futures::future::join_all(writes).await {
        written.unwrap();
    }
    let library = home.path().join("projects/album/library/n");
    assert_eq!(std::fs::read_dir(library).unwrap().count(), 32);
}

#[test]
fn guarded_folders_match_under_unicode_case_folding() {
    let home = tempfile::tempdir().unwrap();
    let managed = home.path().join("projects/album");
    for name in [
        "library/specs/a.md",
        "LIBRARY/SPECS/a.md",
        "l\u{131}brary/\u{17f}pecs/a.md",
    ] {
        assert!(
            crate::specs::protected(home.path(), &managed.join(name)),
            "{name}"
        );
    }
    assert!(crate::library::uploads::contains(
        home.path(),
        &managed.join("library/UPLOAD\u{17f}/a.pdf")
    ));
    assert!(!crate::specs::protected(
        home.path(),
        &managed.join("library/spec/a.md")
    ));
    assert!(!crate::specs::protected(
        home.path(),
        &managed.join("library/specs2/a.md")
    ));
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
        "Specs/new.md",
        "SPECS/tour.md",
        "uploads/rider.pdf",
        "uploads/new.txt",
        "Uploads/new.txt",
        // APFS folds Unicode case: `ſpecs` is the `specs` folder.
        "\u{17f}pecs/tour.md",
        "\u{17f}pecs/seed.md",
        "upload\u{17f}/new.txt",
    ] {
        refused_with(
            write(&store, &session, revision, path, "x").await,
            READ_ONLY,
        );
    }
    assert_eq!(
        std::fs::read_to_string(managed.join("specs/tour.md")).unwrap(),
        "approved"
    );
    write(&store, &session, revision, "specs/tour.draft.md", "draft")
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
async fn content_is_bounded_regular_utf8_text() {
    let (home, store) = store().await;
    let revision = ready(&store, json!({"projectFiles": "readwrite"})).await;
    let session = bound(&store).await;
    let big = "a".repeat(MAX_PROJECT_FILE_BYTES + 1);
    invalid(
        write(&store, &session, revision, "big.md", &big).await,
        "oversized write",
    );
    let managed = home.path().join("projects/album/library");
    std::fs::create_dir_all(managed.join("folder")).unwrap();
    std::fs::write(managed.join("big.md"), &big).unwrap();
    invalid_because(
        store
            .project_file_read("music", &session, revision, "big.md")
            .await,
        "at most 1048576 bytes",
    );
    std::fs::write(managed.join("cover.png"), [0xff, 0xd8, 0x00]).unwrap();
    invalid(
        store
            .project_file_read("music", &session, revision, "cover.png")
            .await,
        "binary read",
    );
    invalid_because(
        store
            .project_file_read("music", &session, revision, "folder")
            .await,
        "is not a regular file",
    );
    invalid_because(
        write(&store, &session, revision, "folder", "x").await,
        "is not a regular file",
    );
    assert!(matches!(
        store
            .project_file_read("music", &session, revision, "missing.md")
            .await,
        Err(AppError::NotFound(_))
    ));
}

#[tokio::test]
async fn a_base_digest_refuses_a_lost_update() {
    let (home, store) = store().await;
    let revision = ready(&store, json!({"projectFiles": "readwrite"})).await;
    let session = bound(&store).await;
    let read = write(&store, &session, revision, "set.md", "app\n")
        .await
        .unwrap();
    let on_disk = home.path().join("projects/album/library/set.md");
    std::fs::write(&on_disk, "agent\n").unwrap();
    let stale = store
        .project_file_write(
            "music",
            &session,
            revision,
            "set.md",
            "app again\n",
            Some(&read.digest),
        )
        .await;
    match stale {
        Err(AppError::Refused { code, message, .. }) => {
            assert_eq!(code, CHANGED);
            let current = rushdino_security::workspace_fs::digest(b"agent\n");
            assert!(message.contains(&current), "{message}");
        }
        other => panic!("expected a conflict, got {other:?}"),
    }
    assert_eq!(std::fs::read_to_string(&on_disk).unwrap(), "agent\n");
    let current = store
        .project_file_read("music", &session, revision, "set.md")
        .await
        .unwrap();
    store
        .project_file_write(
            "music",
            &session,
            revision,
            "set.md",
            "merged\n",
            Some(&current.digest),
        )
        .await
        .unwrap();
    refused_with(
        store
            .project_file_write(
                "music",
                &session,
                revision,
                "gone.md",
                "x",
                Some(&current.digest),
            )
            .await,
        CHANGED,
    );
}

#[tokio::test]
async fn listing_counts_files_and_reports_truncation() {
    let (home, store) = store().await;
    let revision = ready(&store, json!({"projectFiles": "read"})).await;
    let session = bound(&store).await;
    let managed = home.path().join("projects/album/library");
    for dir in 0..10 {
        std::fs::create_dir_all(managed.join(format!("d{dir}"))).unwrap();
    }
    for file in 0..MAX_LISTED - 5 {
        std::fs::write(managed.join(format!("d{}/f{file}.md", file % 10)), "").unwrap();
    }
    let listing = store
        .project_files_list("music", &session, revision)
        .await
        .unwrap();
    assert_eq!(
        listing.entries.len(),
        MAX_LISTED - 5,
        "directories are not counted"
    );
    assert!(!listing.truncated);
    for file in 0..10 {
        std::fs::write(managed.join(format!("extra{file}.md")), "").unwrap();
    }
    let listing = store
        .project_files_list("music", &session, revision)
        .await
        .unwrap();
    assert_eq!(listing.entries.len(), MAX_LISTED);
    assert!(listing.truncated);
}

#[tokio::test]
async fn a_session_of_another_studio_is_not_found() {
    let (_home, store) = store().await;
    let revision = ready(&store, json!({"projectFiles": "read"})).await;
    let other = ready_in(&store, "other", json!({"projectFiles": "read"})).await;
    let session = bound(&store).await;
    match store.project_files_list("other", &session, other).await {
        Err(AppError::NotFound(message)) => assert!(message.contains("session"), "{message}"),
        other => panic!("expected the session to be missing, got {other:?}"),
    }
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

/// A root on a fresh managed folder and the path `notes.md` in it.
fn race_root() -> (
    tempfile::TempDir,
    WorkspaceRoot,
    RelPath,
    std::path::PathBuf,
) {
    let home = tempfile::tempdir().unwrap();
    let root = managed_root(home.path(), "album", true).unwrap().unwrap();
    let relative = root.relative("notes.md").unwrap();
    let file = home.path().join("projects/album/library/notes.md");
    (home, root, relative, file)
}

#[test]
fn a_file_removed_before_the_replace_is_a_conflict_or_a_retry() {
    let (_home, root, relative, file) = race_root();
    std::fs::write(&file, "v1").unwrap();
    let base = digest(b"v1");
    let removed = replace_text(&root, &relative, Some(&base), b"mine", |_| {
        std::fs::remove_file(&file).unwrap()
    });
    refused_with(removed, CHANGED);
    assert!(!file.exists());

    std::fs::write(&file, "v1").unwrap();
    let written = replace_text(&root, &relative, None, b"mine", |attempt| {
        if attempt == 0 {
            std::fs::remove_file(&file).unwrap()
        }
    })
    .unwrap();
    assert!(written.created);
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "mine");
}

#[test]
fn a_write_without_a_base_retries_one_race_only() {
    let (_home, root, relative, file) = race_root();
    std::fs::write(&file, "v1").unwrap();
    let written = replace_text(&root, &relative, None, b"mine", |attempt| {
        if attempt == 0 {
            std::fs::write(&file, "theirs").unwrap()
        }
    })
    .unwrap();
    assert!(!written.created);
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "mine");

    let mut n = 0;
    let lost = replace_text(&root, &relative, None, b"again", |_| {
        n += 1;
        std::fs::write(&file, format!("theirs {n}")).unwrap()
    });
    refused_with(lost, CHANGED);
    assert_eq!(n, 2);
}

#[test]
fn a_conflict_names_the_current_digest_when_known() {
    let (_home, root, relative, file) = race_root();
    std::fs::write(&file, "v1").unwrap();
    let error = replace_text(&root, &relative, Some(&digest(b"v0")), b"mine", |_| {})
        .unwrap_err()
        .to_string();
    assert!(error.contains(&digest(b"v1")), "{error}");
    std::fs::remove_file(&file).unwrap();
    // Created by another writer on each attempt: no digest was ever read.
    let error = replace_text(&root, &relative, None, b"mine", |attempt| {
        if attempt == 0 {
            std::fs::write(&file, "theirs").unwrap()
        } else {
            std::fs::remove_file(&file).unwrap();
            std::fs::write(&file, "theirs again").unwrap()
        }
    })
    .unwrap_err()
    .to_string();
    assert!(error.contains("changed since it was read"), "{error}");
    assert!(!error.contains("no longer exists"), "{error}");
}

#[test]
fn a_listing_stops_at_its_walk_limit() {
    let (home, root, _, _) = race_root();
    let managed = home.path().join("projects/album/library");
    for dir in 0..4 {
        std::fs::create_dir(managed.join(format!("d{dir}"))).unwrap();
    }
    std::fs::write(managed.join("d3/late.md"), "").unwrap();
    let full = listing(&root, 10, 10).unwrap();
    assert_eq!(full.entries.len(), 1);
    assert!(!full.truncated);
    // Four folders fill a walk of four: the file is never reached.
    let cut = listing(&root, 10, 4).unwrap();
    assert!(cut.entries.is_empty());
    assert!(cut.truncated);
}

#[test]
fn the_read_only_check_follows_the_pinned_root_not_the_path() {
    let (home, root, _, _) = race_root();
    let projects = home.path().join("projects/album");
    std::fs::create_dir_all(projects.join("library/specs")).unwrap();
    std::fs::write(projects.join("library/specs/tour.md"), "approved").unwrap();
    // Swap the library for a link once the root is open.
    let elsewhere = tempfile::tempdir().unwrap();
    std::fs::rename(projects.join("library"), projects.join("moved")).unwrap();
    std::os::unix::fs::symlink(elsewhere.path(), projects.join("library")).unwrap();
    for path in ["specs/tour.md", "\u{17f}pecs/new.md", "uploads/new.txt"] {
        let relative = root.relative(path).unwrap();
        refused_with(
            replace_text(&root, &relative, None, b"x", |_| {}),
            READ_ONLY,
        );
    }
    assert_eq!(
        std::fs::read_to_string(projects.join("moved/specs/tour.md")).unwrap(),
        "approved"
    );
    let draft = root.relative("specs/tour.draft.md").unwrap();
    replace_text(&root, &draft, None, b"draft", |_| {}).unwrap();
}

#[test]
fn a_conflict_says_what_is_known_of_the_file() {
    let message = |error: AppError| match error {
        AppError::Refused { code, message, .. } => {
            assert_eq!(code, CHANGED);
            message
        }
        other => panic!("expected a refusal, got {other:?}"),
    };
    let unknown = message(changed("a.md", None));
    assert_eq!(unknown, "Project file a.md changed since it was read");
    let known = message(changed("a.md", Some("abc")));
    assert!(known.ends_with("its current digest is abc"), "{known}");
    assert_eq!(
        message(vanished("a.md")),
        "Project file a.md no longer exists"
    );
}
