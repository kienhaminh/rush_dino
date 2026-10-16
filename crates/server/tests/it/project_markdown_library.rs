use crate::support::tool_llm::ToolHarness;
use reqwest::Method;
use serde_json::json;
use std::path::Path;

fn write(path: &Path, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn linked_markdown_is_listed_read_and_refreshed_into_search() {
    let home = tempfile::tempdir().unwrap();
    let repo = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    let h = ToolHarness::start(home.path(), |_| {}).await;
    write(
        &repo.path().join("docs/Guide.MARKDOWN"),
        "moonstone discoveries",
    );
    write(
        &repo.path().join(".agents/AGENTS.md"),
        "agent moonstone policy",
    );
    write(&repo.path().join("draft.txt"), "moonstone not markdown");
    write(
        &repo.path().join("node_modules/no.md"),
        "moonstone excluded",
    );
    write(&outside.path().join("secret.md"), "moonstone outside");
    #[cfg(unix)]
    std::os::unix::fs::symlink(outside.path(), repo.path().join("escape")).unwrap();
    std::process::Command::new("git")
        .current_dir(repo.path())
        .args(["init", "-q"])
        .status()
        .unwrap();
    write(&repo.path().join(".gitignore"), "ignored.md\n");
    write(&repo.path().join("ignored.md"), "moonstone ignored");

    let (project, _) = h.create_project("Docs").await;
    h.api
        .post(
            &format!("/api/projects/{project}/folders"),
            json!({"path":repo.path()}),
        )
        .await;
    let created = h
        .api
        .post(
            "/api/projects",
            json!({"name": "Automatic Markdown", "path": repo.path()}),
        )
        .await;
    let automatic_count: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM library_files WHERE project_id = ?")
            .bind(created["id"].as_str().unwrap())
            .fetch_one(h.state.pool().as_ref())
            .await
            .unwrap();
    assert_eq!(
        automatic_count, 2,
        "project creation indexes only eligible Markdown before any search"
    );
    let project_session = format!("project-main-{project}");
    let indexed: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM library_files WHERE project_id = ? AND path LIKE '%Guide.MARKDOWN'",
    )
    .bind(&project)
    .fetch_one(h.state.pool().as_ref())
    .await
    .unwrap();
    assert_eq!(indexed, 1, "linking a folder indexes Markdown immediately");
    let found = h
        .tool(
            &project_session,
            "library_search",
            json!({"query":"moonstone"}),
        )
        .await;
    assert!(found.contains("Guide.MARKDOWN"), "{found}");

    let listed = h
        .api
        .get(&format!("/api/projects/{project}/library/documents"))
        .await;
    let body = listed;
    let paths: Vec<_> = body["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| x["path"].as_str().unwrap())
        .collect();
    assert!(paths.contains(&"docs/Guide.MARKDOWN"));
    assert!(paths.contains(&".agents/AGENTS.md"));
    assert!(!paths
        .iter()
        .any(|p| p.contains("ignored") || p.contains("node_modules") || p.ends_with(".txt")));
    assert!(!paths.iter().any(|p| p.starts_with("escape/")));

    let root = body["items"][0]["root"].as_str().unwrap();
    let read = h
        .api
        .get(&format!(
            "/api/projects/{project}/library/documents/text?root={root}&path=docs%2FGuide.MARKDOWN"
        ))
        .await;
    assert!(read["text"]
        .as_str()
        .unwrap()
        .contains("moonstone discoveries"));
    let (status, _) = h
        .api
        .call(
            Method::GET,
            &format!(
                "/api/projects/{project}/library/documents/text?root={root}&path=..%2Fsecret.md"
            ),
            None,
        )
        .await;
    assert!(!status.is_success());

    let (other_status, other) = h
        .api
        .call(
            Method::POST,
            "/api/projects",
            Some(json!({"name":"Separate root"})),
        )
        .await;
    assert_eq!(other_status, reqwest::StatusCode::CREATED);
    let other_project = other["id"].as_str().unwrap();
    let (status, _) = h
        .api
        .call(
            Method::GET,
            &format!("/api/projects/{other_project}/library/documents/text?root={root}&path=docs%2FGuide.MARKDOWN"),
            None,
        )
        .await;
    assert!(!status.is_success());

    let (_, other_session) = h.create_project("Other").await;
    let found = h
        .tool(
            &other_session,
            "library_search",
            json!({"query":"moonstone"}),
        )
        .await;
    assert!(!found.contains("Guide.MARKDOWN"));
    write(
        &repo.path().join("docs/Guide.MARKDOWN"),
        "changed quartz content",
    );
    let _refreshed = h
        .api
        .get(&format!("/api/projects/{project}/library/documents"))
        .await;
    let found = h
        .tool(
            &project_session,
            "library_search",
            json!({"query":"quartz"}),
        )
        .await;
    assert!(found.contains("Guide.MARKDOWN"), "{found}");

    std::fs::remove_file(repo.path().join("docs/Guide.MARKDOWN")).unwrap();
    let _refreshed = h
        .api
        .get(&format!("/api/projects/{project}/library/documents"))
        .await;
    let found = h
        .tool(
            &project_session,
            "library_search",
            json!({"query":"quartz"}),
        )
        .await;
    assert!(!found.contains("Guide.MARKDOWN"), "{found}");

    let missing_path = home.path().join("missing-linked-folder");
    std::fs::create_dir(&missing_path).unwrap();
    let (status, missing) = h
        .api
        .call(
            Method::POST,
            "/api/projects",
            Some(json!({"name":"Folder disappears after registration", "path":missing_path})),
        )
        .await;
    assert_eq!(status, reqwest::StatusCode::CREATED, "{missing}");
    let missing_id = missing["id"].as_str().unwrap();
    std::fs::remove_dir(&missing_path).unwrap();
    let listing = h
        .api
        .get(&format!("/api/projects/{missing_id}/library/documents"))
        .await;
    assert!(!listing["warnings"].as_array().unwrap().is_empty());
}
