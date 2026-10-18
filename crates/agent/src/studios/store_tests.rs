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
    assert!(store.activate("music", 2).await.is_err());
    assert!(store.file("music", 2, "index.html").await.is_err());
    assert!(store
        .decide("music", 2, Decision::Approve, "operator")
        .await
        .is_err());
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
    for bundle in [
        files(&[("index.html", "no manifest")]),
        files(&[("studio.json", &manifest(&[]))]),
        files(&[
            ("studio.json", &manifest(&[])),
            ("index.html", "x"),
            ("../x", "y"),
        ]),
        files(&[("studio.json", "{}"), ("index.html", "x")]),
    ] {
        assert!(store.publish(publish("music", bundle)).await.is_err());
    }
    assert!(store
        .publish(publish("Bad Slug", files(&[])))
        .await
        .is_err());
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
    assert!(store.publish(removing_entry).await.is_err());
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
    assert!(store.delete("music").await.is_err());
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
