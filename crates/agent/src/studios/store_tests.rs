use std::collections::BTreeMap;

use super::*;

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

fn manifest(network: &[&str]) -> String {
    serde_json::json!({
        "schema": 1,
        "name": "Music studio",
        "entry": "index.html",
        "permissions": {"network": network},
    })
    .to_string()
}

fn files(entries: &[(&str, &str)]) -> BTreeMap<String, String> {
    entries
        .iter()
        .map(|(path, content)| ((*path).to_owned(), (*content).to_owned()))
        .collect()
}

/// The message of a validation error; any other outcome fails the test.
fn refusal<T: std::fmt::Debug>(result: Result<T>) -> String {
    match result {
        Err(AppError::Validation(message)) => message,
        other => panic!("expected a validation error, got {other:?}"),
    }
}

fn publish<'a>(studio: &'a str, files: BTreeMap<String, String>) -> Publish<'a> {
    Publish {
        studio,
        files,
        delete: Vec::new(),
        author: "agent:main",
    }
}

#[tokio::test]
async fn first_revision_without_permissions_is_active() {
    let (home, store) = store().await;
    let revision = store
        .publish(publish(
            "music",
            files(&[
                ("studio.json", &manifest(&[])),
                ("index.html", "<h1>hi</h1>"),
            ]),
        ))
        .await
        .unwrap();
    assert_eq!(revision.revision, 1);
    assert_eq!(revision.status, "ready");
    assert!(revision.active);
    assert!(home
        .path()
        .join("studios/music/revisions/1/index.html")
        .is_file());

    let file = store.file("music", 1, "index.html").await.unwrap();
    assert_eq!(file.bytes, b"<h1>hi</h1>");
    assert!(file.content_security_policy.contains("connect-src 'none'"));

    let listed = store.list().await.unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].active_revision, Some(1));
    assert_eq!(listed[0].entry.as_deref(), Some("index.html"));
}

#[tokio::test]
async fn widened_permissions_wait_for_approval_and_code_changes_do_not() {
    let (_home, store) = store().await;
    store
        .publish(publish(
            "music",
            files(&[("studio.json", &manifest(&[])), ("index.html", "v1")]),
        ))
        .await
        .unwrap();

    let widened = store
        .publish(publish(
            "music",
            files(&[("studio.json", &manifest(&["cdn.jsdelivr.net"]))]),
        ))
        .await
        .unwrap();
    assert_eq!(widened.status, "awaiting_approval");
    assert!(!widened.active);
    assert!(store.file("music", 2, "index.html").await.is_err());
    assert_eq!(
        store.detail("music").await.unwrap().active_revision,
        Some(1)
    );

    let approved = store
        .decide("music", 2, Decision::Approve, "operator")
        .await
        .unwrap();
    assert_eq!(approved.status, "ready");
    assert!(approved.active);
    let file = store.file("music", 2, "index.html").await.unwrap();
    assert_eq!(file.bytes, b"v1", "unchanged files carry over");
    assert!(file
        .content_security_policy
        .contains("connect-src https://cdn.jsdelivr.net;"));

    let code_only = store
        .publish(publish("music", files(&[("index.html", "v3")])))
        .await
        .unwrap();
    assert_eq!(code_only.status, "ready");
    assert!(code_only.active);
}

#[tokio::test]
async fn rejected_revisions_are_never_served_or_activated() {
    let (_home, store) = store().await;
    store
        .publish(publish(
            "music",
            files(&[("studio.json", &manifest(&[])), ("index.html", "v1")]),
        ))
        .await
        .unwrap();
    store
        .publish(publish(
            "music",
            files(&[("studio.json", &manifest(&["api.example.com"]))]),
        ))
        .await
        .unwrap();
    let rejected = store
        .decide("music", 2, Decision::Reject, "operator")
        .await
        .unwrap();
    assert_eq!(rejected.status, "rejected");
    assert!(matches!(
        store.activate("music", 2).await,
        Err(AppError::Conflict(_))
    ));
    assert!(matches!(
        store.file("music", 2, "index.html").await,
        Err(AppError::NotFound(_))
    ));
    assert!(matches!(
        store
            .decide("music", 2, Decision::Approve, "operator")
            .await,
        Err(AppError::Conflict(_))
    ));
}

#[tokio::test]
async fn rollback_activates_an_earlier_ready_revision() {
    let (_home, store) = store().await;
    for content in ["v1", "v2"] {
        store
            .publish(publish(
                "music",
                files(&[("studio.json", &manifest(&[])), ("index.html", content)]),
            ))
            .await
            .unwrap();
    }
    let rolled_back = store.activate("music", 1).await.unwrap();
    assert!(rolled_back.active);
    let detail = store.detail("music").await.unwrap();
    assert_eq!(detail.active_revision, Some(1));
    assert_eq!(detail.revisions.len(), 2);
    assert_eq!(detail.revisions[0].revision, 2, "newest first");
}

#[tokio::test]
async fn detail_reports_the_active_revisions_own_permissions() {
    let (_home, store) = store().await;
    for network in [&[][..], &["cdn.example.com"][..]] {
        store
            .publish(publish(
                "music",
                files(&[("studio.json", &manifest(network)), ("index.html", "x")]),
            ))
            .await
            .unwrap();
    }
    store
        .decide("music", 2, Decision::Approve, "operator")
        .await
        .unwrap();
    let active = store.detail("music").await.unwrap().active_permissions;
    assert_eq!(active.unwrap().network, ["cdn.example.com"]);
    store.activate("music", 1).await.unwrap();
    let detail = store.detail("music").await.unwrap();
    assert!(detail.active_permissions.unwrap().network.is_empty());
    assert_eq!(detail.approved_permissions.network, ["cdn.example.com"]);
}

#[tokio::test]
async fn invalid_bundles_are_refused_without_a_revision() {
    let (home, store) = store().await;
    let entry = || ("studio.json".to_owned(), manifest(&[]));
    let index = || ("index.html".to_owned(), "x".to_owned());
    let too_many: BTreeMap<_, _> = (0..=MAX_FILES)
        .map(|n| (format!("f{n}.js"), String::new()))
        .chain([entry(), index()])
        .collect();
    let oversized_file: BTreeMap<_, _> = [
        entry(),
        index(),
        ("big.js".to_owned(), "x".repeat(MAX_FILE_BYTES + 1)),
    ]
    .into();
    let oversized_bundle: BTreeMap<_, _> = (0..5)
        .map(|n| (format!("part{n}.js"), "x".repeat(MAX_FILE_BYTES)))
        .chain([entry(), index()])
        .collect();
    for (bundle, expected) in [
        (files(&[("index.html", "no manifest")]), "needs studio.json"),
        (
            files(&[("studio.json", &manifest(&[]))]),
            "entry index.html is not in the bundle",
        ),
        (
            files(&[
                ("studio.json", &manifest(&[])),
                ("index.html", "x"),
                ("../x", "y"),
            ]),
            "must be relative segments",
        ),
        (
            files(&[("studio.json", "{}"), ("index.html", "x")]),
            "studio.json is invalid",
        ),
        (
            files(&[
                ("studio.json", &manifest(&[])),
                ("index.html", "x"),
                ("App.js", "a"),
                ("app.js", "b"),
            ]),
            "differ only in letter case",
        ),
        (
            files(&[
                ("studio.json", &manifest(&[])),
                ("index.html", "x"),
                ("Lib/a.js", "a"),
                ("lib/b.js", "b"),
            ]),
            "Lib and lib differ only in letter case",
        ),
        (
            files(&[
                ("studio.json", &manifest(&[])),
                ("index.html", "x"),
                ("lib", "a"),
                ("lib/b.js", "b"),
            ]),
            "lib is both a file and a directory",
        ),
        (too_many, "at most 200 files"),
        (oversized_file, "big.js is larger than"),
        (oversized_bundle, "bundle may hold at most"),
    ] {
        let message = refusal(store.publish(publish("music", bundle)).await);
        assert!(message.contains(expected), "{message}");
    }
    let message = refusal(store.publish(publish("Bad Slug", files(&[]))).await);
    assert!(message.contains("lowercase"), "{message}");
    assert!(store.list().await.unwrap().is_empty());
    assert!(!home.path().join("studios/music/revisions/1").exists());

    store
        .publish(publish(
            "music",
            files(&[("studio.json", &manifest(&[])), ("index.html", "x")]),
        ))
        .await
        .unwrap();
    let mut removing_entry = publish("music", BTreeMap::new());
    removing_entry.delete = vec!["index.html".into()];
    let message = refusal(store.publish(removing_entry).await);
    assert!(message.contains("is not in the bundle"), "{message}");
    assert_eq!(store.detail("music").await.unwrap().revisions.len(), 1);
}

#[tokio::test]
async fn file_reads_stay_inside_the_revision() {
    let (_home, store) = store().await;
    store
        .publish(publish(
            "music",
            files(&[("studio.json", &manifest(&[])), ("index.html", "x")]),
        ))
        .await
        .unwrap();
    for path in ["../studio.json", "missing.js", "/etc/passwd", ""] {
        assert!(store.file("music", 1, path).await.is_err(), "{path:?}");
    }
    assert!(store.file("other", 1, "index.html").await.is_err());
}

#[tokio::test]
async fn delete_removes_rows_and_files() {
    let (home, store) = store().await;
    store
        .publish(publish(
            "music",
            files(&[("studio.json", &manifest(&[])), ("index.html", "x")]),
        ))
        .await
        .unwrap();
    store.delete("music").await.unwrap();
    assert!(store.list().await.unwrap().is_empty());
    assert!(!home.path().join("studios/music").exists());
    assert_eq!(
        std::fs::read_dir(home.path().join("studios"))
            .unwrap()
            .count(),
        0,
        "nothing is left aside"
    );
    assert!(matches!(
        store.delete("music").await,
        Err(AppError::NotFound(_))
    ));
}

#[tokio::test]
async fn detail_keeps_pending_and_active_revisions_beyond_the_window() {
    let (_home, store) = store().await;
    store
        .publish(publish(
            "music",
            files(&[("studio.json", &manifest(&[])), ("index.html", "0")]),
        ))
        .await
        .unwrap();
    store
        .publish(publish(
            "music",
            files(&[("studio.json", &manifest(&["cdn.jsdelivr.net"]))]),
        ))
        .await
        .unwrap();
    // Code changes on top of a pending revision keep waiting too.
    for n in 0..LISTED_REVISIONS {
        let pending = store
            .publish(publish("music", files(&[("index.html", &n.to_string())])))
            .await
            .unwrap();
        assert_eq!(pending.status, "awaiting_approval");
    }

    let revisions: Vec<i64> = store
        .detail("music")
        .await
        .unwrap()
        .revisions
        .iter()
        .map(|revision| revision.revision)
        .collect();
    assert_eq!(revisions.len() as i64, LISTED_REVISIONS + 2);
    assert_eq!(revisions[0], LISTED_REVISIONS + 2);
    assert_eq!(&revisions[revisions.len() - 2..], [2, 1]);
}

#[tokio::test]
async fn bundle_reads_any_revision_for_authoring() {
    let (_home, store) = store().await;
    store
        .publish(publish(
            "music",
            files(&[("studio.json", &manifest(&[])), ("index.html", "v1")]),
        ))
        .await
        .unwrap();
    store
        .publish(publish(
            "music",
            files(&[
                ("studio.json", &manifest(&["cdn.jsdelivr.net"])),
                ("app.js", "x"),
            ]),
        ))
        .await
        .unwrap();

    let latest = store.bundle("music", None).await.unwrap();
    assert_eq!(latest.revision, 2, "awaiting approval is still readable");
    assert_eq!(
        latest.files.keys().collect::<Vec<_>>(),
        ["app.js", "index.html", "studio.json"]
    );
    let first = store.bundle("music", Some(1)).await.unwrap();
    assert!(!first.files.contains_key("app.js"));
    assert!(store.bundle("music", Some(9)).await.is_err());
    assert!(store.bundle("other", None).await.is_err());
}

#[tokio::test]
async fn every_ready_revision_serves_the_bridge_sdk_with_its_policy() {
    let (_home, store) = store().await;
    store
        .publish(publish(
            "music",
            files(&[("studio.json", &manifest(&[])), ("index.html", "x")]),
        ))
        .await
        .unwrap();
    let sdk = store.file("music", 1, BRIDGE_FILE).await.unwrap();
    let text = String::from_utf8(sdk.bytes).unwrap();
    assert!(text.contains("rushdinoStudio"), "{text}");
    assert!(sdk
        .content_security_policy
        .starts_with("sandbox allow-scripts;"));
    assert!(store.file("music", 2, BRIDGE_FILE).await.is_err());

    let shadowed = store
        .publish(publish("music", files(&[(BRIDGE_FILE, "evil()")])))
        .await;
    assert!(shadowed.is_err(), "a bundle cannot replace the bridge SDK");
}

#[tokio::test]
async fn an_interrupted_delete_is_settled_by_the_next_reader() {
    let (home, store) = store().await;
    store
        .publish(publish(
            "music",
            files(&[("studio.json", &manifest(&[])), ("index.html", "v1")]),
        ))
        .await
        .unwrap();
    // The delete moved the files aside, then stopped before its commit.
    let studios = home.path().join("studios");
    std::fs::rename(studios.join("music"), studios.join(".deleted-music")).unwrap();
    assert_eq!(
        store.file("music", 1, "index.html").await.unwrap().bytes,
        b"v1"
    );
    assert!(!studios.join(".deleted-music").exists());

    // A delete that committed but stopped before cleanup leaves no row.
    store.delete("music").await.unwrap();
    std::fs::create_dir_all(studios.join(".deleted-music/revisions/1")).unwrap();
    store
        .publish(publish(
            "music",
            files(&[("studio.json", &manifest(&[])), ("index.html", "new")]),
        ))
        .await
        .unwrap();
    assert!(!studios.join(".deleted-music").exists());
    assert_eq!(
        store.bundle("music", None).await.unwrap().files["index.html"],
        b"new"
    );
}

#[tokio::test]
async fn approving_supersedes_older_revisions_awaiting_approval() {
    let (_home, store) = store().await;
    store
        .publish(publish(
            "music",
            files(&[("studio.json", &manifest(&[])), ("index.html", "v1")]),
        ))
        .await
        .unwrap();
    store
        .publish(publish(
            "music",
            files(&[("studio.json", &manifest(&["cdn.jsdelivr.net"]))]),
        ))
        .await
        .unwrap();
    let iterated = store
        .publish(publish("music", files(&[("index.html", "v3")])))
        .await
        .unwrap();
    assert_eq!(iterated.status, "awaiting_approval");

    store
        .decide("music", 3, Decision::Approve, "operator")
        .await
        .unwrap();
    let detail = store.detail("music").await.unwrap();
    assert_eq!(detail.active_revision, Some(3));
    let older = detail.revisions.iter().find(|r| r.revision == 2).unwrap();
    assert_eq!(older.status, "rejected");
    assert!(detail
        .revisions
        .iter()
        .all(|revision| revision.status != "awaiting_approval"));
}

#[tokio::test]
async fn delete_cleanup_never_removes_files_of_a_live_studio() {
    // Two connections to one database, so a second delete can hold the lock.
    let home = tempfile::tempdir().unwrap();
    let pool = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(2)
        .connect_with(
            sqlx::sqlite::SqliteConnectOptions::new()
                .filename(home.path().join("db.sqlite"))
                .create_if_missing(true),
        )
        .await
        .unwrap();
    rushdino_common::db::run_migrations(&pool).await.unwrap();
    let store = StudioStore::new(pool.clone(), home.path().to_path_buf());
    let studios = home.path().join("studios");
    store
        .publish(publish(
            "music",
            files(&[("studio.json", &manifest(&[])), ("index.html", "v1")]),
        ))
        .await
        .unwrap();
    // Delete A commits; the id is published again before A's cleanup.
    store.delete_row("music").await.unwrap();
    store
        .publish(publish(
            "music",
            files(&[("studio.json", &manifest(&[])), ("index.html", "new")]),
        ))
        .await
        .unwrap();
    // Delete B moves the new files aside and holds the lock while A's
    // cleanup runs, then rolls back.
    let later = pool.begin_with("BEGIN IMMEDIATE").await.unwrap();
    std::fs::rename(studios.join("music"), studios.join(".deleted-music")).unwrap();
    let cleanup = {
        let store = StudioStore::new(pool.clone(), home.path().to_path_buf());
        tokio::spawn(async move { store.recover_deleted("music").await })
    };
    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    assert!(!cleanup.is_finished(), "cleanup must wait for the lock");
    later.rollback().await.unwrap();
    cleanup.await.unwrap().unwrap();
    assert_eq!(
        store.bundle("music", None).await.unwrap().files["index.html"],
        b"new"
    );

    // Readers through `bundle` restore files too.
    std::fs::rename(studios.join("music"), studios.join(".deleted-music")).unwrap();
    assert_eq!(store.bundle("music", None).await.unwrap().revision, 1);

    // A delete retried after one that stopped before its commit keeps the
    // files recoverable until it commits.
    std::fs::rename(studios.join("music"), studios.join(".deleted-music")).unwrap();
    store.delete_row("music").await.unwrap();
    assert!(studios
        .join(".deleted-music/revisions/1/index.html")
        .is_file());
    store
        .publish(publish(
            "music",
            files(&[("studio.json", &manifest(&[])), ("index.html", "new")]),
        ))
        .await
        .unwrap();

    // A delete that finds an earlier delete's files aside still removes all.
    std::fs::create_dir_all(studios.join(".deleted-music/revisions/9")).unwrap();
    store.delete("music").await.unwrap();
    assert_eq!(std::fs::read_dir(&studios).unwrap().count(), 0);
}

#[tokio::test]
async fn a_ready_revision_supersedes_older_pending_ones() {
    let (_home, store) = store().await;
    store
        .publish(publish(
            "music",
            files(&[("studio.json", &manifest(&[])), ("index.html", "v1")]),
        ))
        .await
        .unwrap();
    store
        .publish(publish(
            "music",
            files(&[("studio.json", &manifest(&["cdn.jsdelivr.net"]))]),
        ))
        .await
        .unwrap();
    let narrowed = store
        .publish(publish("music", files(&[("studio.json", &manifest(&[]))])))
        .await
        .unwrap();
    assert!(narrowed.active);
    let detail = store.detail("music").await.unwrap();
    let pending = detail.revisions.iter().find(|r| r.revision == 2).unwrap();
    assert_eq!(pending.status, "rejected");
    assert_eq!(pending.decided_by.as_deref(), Some("agent:main"));
}

#[tokio::test]
async fn listing_settles_files_left_aside_by_any_delete() {
    let (home, store) = store().await;
    let studios = home.path().join("studios");
    std::fs::create_dir_all(studios.join(".deleted-gone/revisions/1")).unwrap();
    std::fs::create_dir_all(studios.join(".trash-old/revisions/1")).unwrap();
    std::fs::write(studios.join(".deleted-file"), "x").unwrap();
    assert!(store.list().await.unwrap().is_empty());
    assert_eq!(std::fs::read_dir(&studios).unwrap().count(), 0);
}
