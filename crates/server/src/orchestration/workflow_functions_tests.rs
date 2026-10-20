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

/// The Software Factory Delivery template is a version 3 graph; templates and schema 3 are retired.
#[test]
fn delivery_template_graph_is_refused_as_a_retired_schema() {
    let payload: Value = serde_json::from_str(include_str!(
        "../../../../docs/workflows/software-factory/02-delivery.template.json"
    ))
    .unwrap();
    let mut graph: WorkflowGraph = serde_json::from_value(payload["graph"].clone()).unwrap();
    graph.input_schema = Some(payload["inputSchema"].clone());
    let diagnostics =
        rushdino_common::orchestration::validate_workflow_template(&graph).unwrap_err();
    assert_eq!(
        diagnostics[0].code, "graph_schema_retired",
        "{diagnostics:?}"
    );
}
