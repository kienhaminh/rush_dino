use super::*;
use serde_json::json;

#[tokio::test]
async fn functions_read_only_the_bound_project_and_reject_path_escape() {
    let home = tempfile::tempdir().unwrap();
    let pool = rushdino_common::db::init_pool(&home.path().join("test.db"))
        .await
        .unwrap();
    rushdino_common::db::run_migrations(&pool).await.unwrap();
    for project in ["project-a", "project-b"] {
        sqlx::query("INSERT INTO projects(id,name,created_at,updated_at) VALUES(?,?, 'now','now')")
            .bind(project)
            .bind(project)
            .execute(&pool)
            .await
            .unwrap();
        let library = rushdino_agent::library::managed_dir(home.path(), project);
        std::fs::create_dir_all(&library).unwrap();
        std::fs::write(library.join("notes.md"), format!("Notes for {project}")).unwrap();
    }
    let input = json!({"path":"notes.md"});
    let output = execute(
        &pool,
        home.path(),
        Some("project-a"),
        "library.read",
        &input,
    )
    .await
    .unwrap();
    assert_eq!(output["content"], "Notes for project-a");
    assert!(execute(&pool, home.path(), None, "library.read", &input)
        .await
        .is_err());
    assert!(execute(
        &pool,
        home.path(),
        Some("project-a"),
        "library.read",
        &json!({"path":"../../project-b/library/notes.md"})
    )
    .await
    .is_err());
    assert!(execute(
        &pool,
        home.path(),
        Some("project-a"),
        "shell.exec",
        &json!({})
    )
    .await
    .is_err());
    #[cfg(unix)]
    {
        let a = rushdino_agent::library::managed_dir(home.path(), "project-a");
        let b = rushdino_agent::library::managed_dir(home.path(), "project-b");
        std::os::unix::fs::symlink(b.join("notes.md"), a.join("foreign.md")).unwrap();
        assert!(execute(
            &pool,
            home.path(),
            Some("project-a"),
            "library.read",
            &json!({"path":"foreign.md"})
        )
        .await
        .is_err());
    }
}

/// The Software Factory Delivery template builds in a runtime-owned environment rather than a
/// worktree its agents create by instruction, and releases it after the draft PR.
#[test]
fn delivery_template_prepares_its_checkout_as_an_environment() {
    let payload: Value = serde_json::from_str(include_str!(
        "../../../../docs/workflows/software-factory/02-delivery.template.json"
    ))
    .unwrap();
    let mut graph: WorkflowGraph = serde_json::from_value(payload["graph"].clone()).unwrap();
    graph.input_schema = Some(payload["inputSchema"].clone());
    rushdino_common::orchestration::validate_workflow_template(&graph)
        .unwrap_or_else(|diagnostics| panic!("{diagnostics:?}"));
    validate(&graph).unwrap();

    let nodes = payload["graph"]["nodes"].as_array().unwrap();
    let node = |id: &str| {
        nodes
            .iter()
            .find(|node| node["id"] == id)
            .unwrap_or_else(|| panic!("missing node {id}"))
    };
    let prepare = node("prepare");
    assert_eq!(prepare["capability"], "function");
    assert_eq!(prepare["function"], "environment.create");
    // Setup (600 s) and the service's readiness (1800 s) both fit in the node's deadline.
    assert!(prepare["timeoutSeconds"].as_u64().unwrap() >= 2400);
    let release = node("release");
    assert_eq!(release["function"], "environment.release");
    assert!(release["dependsOn"]
        .as_array()
        .unwrap()
        .contains(&json!("draft_pr")));

    let edges = payload["graph"]["edges"].as_array().unwrap();
    assert!(
        edges.iter().any(|edge| edge["from"] == "draft_pr"
            && edge["to"] == "release"
            && edge["mappings"] == json!([{"fromPointer": "/pr_url", "toPointer": "/prUrl"}])),
        "release records the draft PR on the environment"
    );
    for session in nodes
        .iter()
        .filter(|node| node["capability"] == "agent_session")
    {
        let id = session["id"].as_str().unwrap();
        let instructions = session["instructions"].as_str().unwrap();
        assert!(
            !instructions.contains("git worktree") && !instructions.contains("/Users/"),
            "{id} still creates its own checkout or names a local path"
        );
        assert!(
            edges.iter().any(|edge| edge["from"] == "prepare"
                && edge["to"] == id
                && edge["mappings"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|mapping| mapping["toPointer"] == "/environment/id")),
            "{id} does not work in the prepared environment"
        );
    }
}
