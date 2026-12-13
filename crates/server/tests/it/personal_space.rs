//! The desktop's first + New action must work without an existing folder or local link.
use crate::support::tool_llm::ToolHarness;
use reqwest::{Method, StatusCode};
use serde_json::json;

#[tokio::test]
async fn home_actions_share_one_managed_root_and_leave_existing_folders_alone() {
    let home = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
    let h = ToolHarness::start(home.path(), |_| {}).await;
    let previous = h.api.post("/api/spaces", json!({"name":"My Space"})).await;
    let (status, root) = h.api.call(Method::PUT, "/api/spaces/personal", None).await;
    assert_eq!(status, StatusCode::OK, "{root}");
    let id = root["id"].as_str().unwrap();
    assert_ne!(root["id"], previous["id"]);
    assert_eq!(root["managed"], true);
    let route = format!("/api/spaces/{id}");
    h.api
        .post(
            &format!("{route}/folders"),
            json!({"parentPath":"","name":"Research"}),
        )
        .await;
    for (kind, name) in [
        ("doc", "Untitled.md"),
        ("canvas", "Untitled.canvas"),
        ("video", "Untitled.rdvideo"),
    ] {
        let file = h
            .api
            .post(
                &format!("{route}/files"),
                json!({"parentPath":"","kind":kind,"name":name}),
            )
            .await;
        assert_eq!(file["path"], name);
    }
    let linked = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
    let source = linked.path().join("brief.txt");
    std::fs::write(&source, "original").unwrap();
    let other = h
        .api
        .post("/api/spaces", json!({"path": linked.path()}))
        .await;
    assert_ne!(other["id"], id);
    assert_eq!(other["managed"], false);
    h.api
        .post(
            &format!("{route}/import"),
            json!({"parentPath":"","sources":[source]}),
        )
        .await;
    assert_eq!(std::fs::read_to_string(&source).unwrap(), "original");
    let (status, reopened) = h.api.call(Method::PUT, "/api/spaces/personal", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(reopened["id"], id);
    let tree = h.api.get(&format!("{route}/tree")).await;
    let entries = tree["entries"].as_array().unwrap();
    for path in [
        "Research",
        "brief.txt",
        "Untitled.md",
        "Untitled.canvas",
        "Untitled.rdvideo",
    ] {
        assert!(entries.iter().any(|entry| entry["path"] == path), "{tree}");
    }
    let original = h
        .api
        .get(&format!(
            "/api/spaces/{}/tree",
            previous["id"].as_str().unwrap()
        ))
        .await;
    assert_eq!(original["entries"], json!([]));
}
