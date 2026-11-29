use std::sync::Arc;

use rushdino_agent::{background_processes::BackgroundProcesses, tool_registry::Tool, AgentRuntime};
use rushdino_common::error::RefusalKind;
use rushdino_common::AppError;
use rushdino_space::SpaceLedger;
use serde_json::{json, Value};

use crate::spaces::build::worktrees;

use super::BuildSpaceTool;

#[tokio::test]
async fn build_space_tool_schema_and_roundtrip_work() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("data.db");
    let pool = Arc::new(rushdino_common::test_db::file_pool(&db_path).await.unwrap());
    let spaces_dir = dir.path().join("spaces");
    let (pkg, _) = rushdino_space::install_package_from_source("builtin:build", &spaces_dir)
        .await
        .unwrap();
    let ledger = SpaceLedger::new((*pool).clone(), &db_path, vec![Arc::new(pkg)])
        .await
        .unwrap();
    ledger.install("build").await.unwrap();

    let runtime = Arc::new(AgentRuntime::new(pool.clone()));
    let bg = BackgroundProcesses::new(dir.path().to_path_buf());
    let tool = BuildSpaceTool::new(pool.clone(), runtime, bg);
    assert_eq!(tool.name(), "build_space");
    let params = tool.parameters();
    let props = params["properties"].as_object().unwrap();
    assert!(props.contains_key("repo_id"));
    assert!(props.contains_key("force"));
    assert!(props.contains_key("pinned"));
    assert!(props.contains_key("name"));
    assert!(!props.contains_key("trashed"));
    assert!(!props.contains_key("project_id"));

    let repo_dir = dir.path().join("repo");
    std::fs::create_dir_all(&repo_dir).unwrap();
    let init = std::process::Command::new("git")
        .args(["init", "-b", "main"])
        .current_dir(&repo_dir)
        .output()
        .unwrap();
    assert!(init.status.success(), "{:?}", init);
    std::fs::write(repo_dir.join("README.md"), "# Demo\n").unwrap();
    for args in [
        &["config", "user.email", "test@example.com"][..],
        &["config", "user.name", "Test"][..],
        &["add", "README.md"][..],
        &["commit", "-m", "init"][..],
    ] {
        let out = std::process::Command::new("git")
            .args(args)
            .current_dir(&repo_dir)
            .output()
            .unwrap();
        assert!(out.status.success(), "{:?}", out);
    }

    let repo_dir = repo_dir.canonicalize().unwrap();

    sqlx::query(
        "INSERT INTO build_repos (id, name, path, default_branch, created_at, updated_at) \
         VALUES ('r1', 'demo', ?1, 'main', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')",
    )
    .bind(repo_dir.to_string_lossy().as_ref())
    .execute(pool.as_ref())
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO build_sessions (id, title, repo_id, repo_path, base_branch, conversation_id, mission_id, status, summary, created_at, updated_at) \
         VALUES ('s1', 'Init', 'r1', ?1, 'main', 'c1', 'm1', 'intake', '', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')",
    )
    .bind(repo_dir.to_string_lossy().as_ref())
    .execute(pool.as_ref())
    .await
    .unwrap();

    let repos: Value =
        serde_json::from_str(&tool.execute(json!({ "action": "list_repos" })).await.unwrap())
            .unwrap();
    assert_eq!(repos["items"][0]["id"], "r1");

    let renamed: Value = serde_json::from_str(
        &tool
            .execute(json!({ "action": "rename_repo", "id": "r1", "name": "Demo Renamed" }))
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(renamed["name"], "Demo Renamed");

    let pinned_repo: Value = serde_json::from_str(
        &tool
            .execute(json!({ "action": "pin_repo", "id": "r1", "pinned": true }))
            .await
            .unwrap(),
    )
    .unwrap();
    assert!(pinned_repo["pinnedAt"].is_string());

    let updated: Value = serde_json::from_str(
        &tool
            .execute(json!({
                "action": "update_session",
                "id": "s1",
                "status": "building",
                "summary": "Working"
            }))
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(updated["status"], "building");
    assert_eq!(updated["summary"], "Working");

    let pinned_sess: Value = serde_json::from_str(
        &tool
            .execute(json!({ "action": "pin_session", "id": "s1", "pinned": true }))
            .await
            .unwrap(),
    )
    .unwrap();
    assert!(pinned_sess["pinnedAt"].is_string());

    let git_status: Value = serde_json::from_str(
        &tool
            .execute(json!({ "action": "session_git", "id": "s1" }))
            .await
            .unwrap(),
    )
    .unwrap();
    assert!(git_status.get("changes").is_some());

    let sessions: Value = serde_json::from_str(
        &tool
            .execute(json!({ "action": "list_sessions", "repo_id": "r1" }))
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(sessions["items"][0]["id"], "s1");

    // Worktree deletion refuses on uncommitted changes unless force=true.
    let branch = "build/dirty-s2";
    let wt = worktrees::create(&repo_dir, "dirty-s2", branch)
        .unwrap()
        .expect("repo worktree created");
    sqlx::query(
        "INSERT INTO build_sessions (id, title, repo_id, repo_path, base_branch, branch_name, conversation_id, mission_id, status, summary, created_at, updated_at, worktree_path) \
         VALUES ('s2', 'Dirty test', 'r1', ?1, 'main', ?2, 'c2', 'm2', 'done', '', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z', ?3)",
    )
    .bind(repo_dir.to_string_lossy().as_ref())
    .bind(branch)
    .bind(wt.path.to_string_lossy().as_ref())
    .execute(pool.as_ref())
    .await
    .unwrap();
    std::fs::write(wt.path.join("dirty.txt"), "uncommitted\n").unwrap();

    let refused = tool
        .execute(json!({ "action": "delete_session", "id": "s2" }))
        .await
        .unwrap_err();
    assert!(matches!(
        refused,
        AppError::Refused {
            kind: RefusalKind::Conflict,
            code: "worktree_has_changes",
            ..
        }
    ));
    assert!(wt.path.exists());

    let deleted: Value = serde_json::from_str(
        &tool
            .execute(json!({ "action": "delete_session", "id": "s2", "force": true }))
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(deleted, json!({ "deleted": true, "id": "s2" }));
    assert!(!wt.path.exists());

    let deleted_clean: Value = serde_json::from_str(
        &tool
            .execute(json!({ "action": "delete_session", "id": "s1" }))
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(deleted_clean, json!({ "deleted": true, "id": "s1" }));

    let err = tool
        .execute(json!({ "action": "bogus" }))
        .await
        .unwrap_err();
    assert!(err.to_string().contains("unknown build action"));
}
