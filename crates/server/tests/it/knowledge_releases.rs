use crate::support::tool_llm::ToolHarness;
use reqwest::Method;
use serde_json::json;
use std::fs;

#[tokio::test]
async fn legacy_folders_cannot_be_published_or_reimported() {
    let home = tempfile::tempdir().unwrap();
    let external = tempfile::tempdir().unwrap();
    let h = ToolHarness::start(home.path(), |_| {}).await;
    // A legacy OKF folder must remain read-only even with a valid linked report.
    fs::write(
        external.path().join("index.md"),
        "---\nokf_version: \"0.3\"\ntitle: Budget\ndescription: Test reports\n---\n[Report](report.md)\n",
    )
    .unwrap();
    fs::write(
        external.path().join("report.md"),
        "---\ntype: Report\ntitle: Estimate\ndescription: Test budget\n---\nBudget is 12.\n",
    )
    .unwrap();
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
