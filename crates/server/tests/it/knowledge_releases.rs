use crate::support::tool_llm::ToolHarness;
use reqwest::Method;
use serde_json::json;
use std::{fs, path::Path};

fn copy_tree(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for e in fs::read_dir(from).unwrap() {
        let e = e.unwrap();
        let dest = to.join(e.file_name());
        if e.file_type().unwrap().is_dir() {
            copy_tree(&e.path(), &dest);
        } else {
            fs::copy(e.path(), dest).unwrap();
        }
    }
}

#[tokio::test]
async fn legacy_folders_cannot_be_published_or_reimported() {
    let home = tempfile::tempdir().unwrap();
    let external = tempfile::tempdir().unwrap();
    let h = ToolHarness::start(home.path(), |_| {}).await;
    let sample =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/research/examples/okf-context-hub");
    copy_tree(&sample, external.path());
    let root = external.path().canonicalize().unwrap();
    let pool = h.state.pool();
    sqlx::query("INSERT INTO spaces(id,name,path) VALUES ('sample','Test',?)")
        .bind(root.to_string_lossy().as_ref())
        .execute(pool.as_ref())
        .await
        .unwrap();
    let (status, r) = h
        .api
        .call(
            Method::POST,
            "/api/spaces/sample/knowledge/releases",
            Some(json!({})),
        )
        .await;
    assert!(status.is_client_error(), "{r}");
    let (status, _) = h
        .api
        .call(Method::POST, "/api/knowledge/import", Some(json!({})))
        .await;
    assert!(status.is_client_error());
    let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM knowledge_releases")
        .fetch_one(pool.as_ref())
        .await
        .unwrap();
    assert_eq!(count, 0);
    assert!(!home.path().join("space-files").exists());
}
