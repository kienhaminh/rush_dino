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
    let tool = BuildSpaceTool::new(
        crate::spaces::build::BuildStore::new(pool.clone()),
        runtime,
        bg,
    );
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
    assert!(err.to_string().contains("unknown variant `bogus`"), "{err}");
}

#[tokio::test]
async fn dino_names_threads_and_the_overview_counts_their_tasks() {
    use rushdino_agent::runtime_context::ToolExecutionContext;

    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("data.db");
    let pool = Arc::new(rushdino_common::test_db::file_pool(&db_path).await.unwrap());
    let (pkg, _) =
        rushdino_space::install_package_from_source("builtin:build", &dir.path().join("spaces"))
            .await
            .unwrap();
    let ledger = SpaceLedger::new((*pool).clone(), &db_path, vec![Arc::new(pkg)])
        .await
        .unwrap();
    ledger.install("build").await.unwrap();
    sqlx::query(
        "INSERT INTO build_sessions (id, title, repo_path, conversation_id, mission_id) \
         VALUES ('s1', 'Fix', '/tmp', 'c1', 'm1')",
    )
    .execute(pool.as_ref())
    .await
    .unwrap();
    let runtime = Arc::new(AgentRuntime::new(pool.clone()));
    let tool = BuildSpaceTool::new(
        crate::spaces::build::BuildStore::new(pool.clone()),
        runtime,
        BackgroundProcesses::new(dir.path().to_path_buf()),
    );
    let as_bot = |actor: &str, mission: Option<&str>, args: Value| {
        let ctx = ToolExecutionContext {
            actor_id: actor.to_owned(),
            mission_id: mission.map(str::to_owned),
            ..Default::default()
        };
        let tool = &tool;
        async move { tool.execute_with_context(&ctx, args).await }
    };

    let refused = as_bot(
        "build-lead",
        Some("m1"),
        json!({ "action": "create_thread", "id": "s1", "name": "Upload state" }),
    )
    .await
    .unwrap_err();
    assert!(
        matches!(
            refused,
            AppError::Refused {
                kind: RefusalKind::Forbidden,
                code: "thread_writer_not_dino",
                ..
            }
        ),
        "{refused:?}"
    );
    // No execution context at all is not Dino either.
    assert!(tool
        .execute(json!({ "action": "create_thread", "id": "s1", "name": "Upload state" }))
        .await
        .is_err());

    let created: Value = serde_json::from_str(
        &as_bot(
            "main",
            Some("m1"),
            json!({ "action": "create_thread", "id": "s1", "name": "Upload state", "description": "Keep send disabled." }),
        )
        .await
        .unwrap(),
    )
    .unwrap();
    let thread_id = created["id"].as_str().unwrap().to_owned();
    assert_eq!(created["description"], "Keep send disabled.");

    sqlx::query(
        "INSERT INTO bot_tasks (id, title, status, labels_json, created_at, updated_at) \
         VALUES ('t1', 'Disable send', 'in_progress', ?1, '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')",
    )
    .bind(json!(["build:s1", format!("build-thread:{thread_id}")]).to_string())
    .execute(pool.as_ref())
    .await
    .unwrap();

    let renamed: Value = serde_json::from_str(
        &as_bot(
            "main",
            Some("m1"),
            json!({ "action": "update_thread", "id": "s1", "thread_id": thread_id, "name": "Uploads" }),
        )
        .await
        .unwrap(),
    )
    .unwrap();
    assert_eq!(renamed["name"], "Uploads");

    // Any bot reads the overview.
    let overview: Value = serde_json::from_str(
        &as_bot(
            "build-engineer",
            Some("m1"),
            json!({ "action": "overview", "id": "s1" }),
        )
        .await
        .unwrap(),
    )
    .unwrap();
    assert_eq!(overview["threads"][0]["name"], "Uploads");
    assert_eq!(overview["threads"][0]["total"], 1);
    assert_eq!(overview["running"][0]["threadId"], thread_id.as_str());

    let deleted: Value = serde_json::from_str(
        &as_bot(
            "main",
            Some("m1"),
            json!({ "action": "delete_thread", "id": "s1", "thread_id": thread_id }),
        )
        .await
        .unwrap(),
    )
    .unwrap();
    assert_eq!(deleted["deleted"], true);
}
