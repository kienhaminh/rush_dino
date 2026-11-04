//! Project management through the signed CLI and a production server.
use crate::support::{
    Evidence, Http, cli, free_port, head_commit, start_server, write_evidence, write_home,
};
use serde_json::{Value, json};

const SECRET: &str = "project-management-test-secret";

async fn call(home: &std::path::Path, evidence: &mut Evidence, name: &str, args: &[&str]) -> Value {
    let output = cli(home, args).await;
    evidence.cli(name, args, &output);
    assert_eq!(output.code, 0, "{args:?}: {}", output.stderr);
    output.envelope()
}

fn workflow_ids(value: &Value) -> Vec<&str> {
    value["items"]
        .as_array()
        .expect("workflow items")
        .iter()
        .map(|item| item["workflowId"].as_str().expect("workflow id"))
        .collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn project_management_commands_preserve_scope_and_persist_changes() {
    let home_dir = tempfile::tempdir().expect("home");
    let home = home_dir.path();
    let port = free_port();
    let config = write_home(home, port, SECRET, None);
    let server = start_server(home, config).await;
    let http = Http::new(port, Some(SECRET));
    let mut evidence = Evidence::default();
    let (status, first) = http.post("/api/projects", &json!({"name":"First"})).await;
    assert_eq!(status, 201, "{first}");
    let first = first["id"].as_str().unwrap().to_owned();
    let (status, second) = http.post("/api/projects", &json!({"name":"Second"})).await;
    assert_eq!(status, 201, "{second}");
    let second = second["id"].as_str().unwrap().to_owned();

    for (value, expected) in [("true", true), ("false", false)] {
        call(
            home,
            &mut evidence,
            "update_isolated",
            &["projects", "update", &first, "--isolated", value, "--json"],
        )
        .await;
        let project = call(
            home,
            &mut evidence,
            "get_project",
            &["projects", "get", &first, "--json"],
        )
        .await;
        assert_eq!(project["project"]["isolated"], expected, "{project}");
        assert_eq!(project["project"]["name"], "First", "{project}");
    }
    let invalid_args = [
        "projects",
        "update",
        &first,
        "--isolated",
        "maybe",
        "--json",
    ];
    let invalid = cli(home, &invalid_args).await;
    evidence.cli("invalid_boolean", &invalid_args, &invalid);
    assert_ne!(invalid.code, 0, "invalid boolean accepted");

    let schema =
        json!({"type":"object", "properties":{}, "required":[], "additionalProperties":false});
    let validator = json!({"source":"return {passed: true, summary: 'ok', criteria: []};", "criteria":["The note is written"]});
    let graph = json!({"schemaVersion":4, "objective":"Write a note", "criteria":["The note is written"], "maxConcurrency":1,
        "nodes":[{"id":"note", "capability":"script", "instructions":"Write a note", "dependsOn":[], "inputs":[], "outputs":[], "timeoutSeconds":60, "maxAttempts":1,
            "script":{"source":"return {};"}, "validator":validator, "inputSchema":schema, "outputSchema":schema}],
        "edges":[], "validator":validator});
    let graph_file = home.join("graph.json");
    std::fs::write(&graph_file, graph.to_string()).expect("write graph");
    let graph_file = graph_file.to_str().expect("utf-8 graph path");
    let (status, runs_before) = http.send("GET", "/api/workflows", None).await;
    assert_eq!(status, 200, "{runs_before}");
    let (status, definitions_before) = http.send("GET", "/api/processes", None).await;
    assert_eq!(status, 200, "{definitions_before}");
    let invalid_args = [
        "workflow",
        "create",
        "--project",
        &first,
        "--file",
        graph_file,
        "--json",
    ];
    let invalid = cli(home, &invalid_args).await;
    evidence.cli(
        "reject_project_scoped_workflow_create",
        &invalid_args,
        &invalid,
    );
    assert_ne!(invalid.code, 0, "project-scoped creation accepted");
    assert!(invalid.stderr.contains("--project"), "{}", invalid.stderr);
    let (status, runs_after) = http.send("GET", "/api/workflows", None).await;
    assert_eq!(status, 200, "{runs_after}");
    assert_eq!(
        runs_after, runs_before,
        "rejected command created a workflow run"
    );
    let (status, definitions_after) = http.send("GET", "/api/processes", None).await;
    assert_eq!(status, 200, "{definitions_after}");
    assert_eq!(
        definitions_after, definitions_before,
        "rejected command created a definition"
    );

    // A previously persisted Workflow remains linkable after standalone creation is retired.
    let pool = server.state.pool();
    let owner: String = sqlx::query_scalar("SELECT operator_id FROM operator WHERE singleton=1")
        .fetch_one(pool.as_ref())
        .await
        .expect("operator");
    let workflow_id = "legacy-workflow";
    sqlx::query("INSERT INTO works (work_id,owner_id,command_id,request,objective,criteria_json,admission_json,budget_limits_json,deadline_at,state,reason,work_version,event_cursor,revision_id,created_at,updated_at) VALUES ('legacy-workflow',?,'legacy-command','Write a note','Write a note','[]','{}','{}','2099-01-01T00:00:00Z','completed','completed',1,1,'legacy-revision','2026-01-01T00:00:00Z','2026-01-01T00:00:00Z')")
        .bind(&owner).execute(pool.as_ref()).await.expect("seed historical work");
    let parsed_graph: rushdino_common::orchestration::WorkflowGraph =
        serde_json::from_value(graph.clone()).expect("parse historical graph");
    let digest = rushdino_common::orchestration::workflow_graph_digest(&parsed_graph)
        .expect("digest historical graph");
    sqlx::query("INSERT INTO workflow_revisions (revision_id,owner_id,work_id,ordinal,graph_json,graph_digest,created_at) VALUES ('legacy-revision',?,'legacy-workflow',1,?,?,'2026-01-01T00:00:00Z')")
        .bind(&owner).bind(graph.to_string()).bind(digest).execute(pool.as_ref()).await.expect("seed historical graph");
    let run = call(
        home,
        &mut evidence,
        "get_historical_workflow_run",
        &["workflow", "run", "get", workflow_id, "--json"],
    )
    .await;
    assert_eq!(run["workflowId"], workflow_id, "{run}");
    assert_eq!(run["objective"], "Write a note", "{run}");
    assert_eq!(run["state"], "completed", "{run}");
    let linked = call(
        home,
        &mut evidence,
        "link_initial_workflow",
        &[
            "projects",
            "workflow",
            "link",
            &first,
            workflow_id,
            "--json",
        ],
    )
    .await;
    assert_eq!(linked["ok"], true, "{linked}");
    let listing = call(
        home,
        &mut evidence,
        "initial_workflows",
        &["projects", "workflow", "list", &first, "--json"],
    )
    .await;
    assert_eq!(workflow_ids(&listing), [workflow_id]);
    let listing = call(
        home,
        &mut evidence,
        "other_workflows",
        &["projects", "workflow", "list", &second, "--json"],
    )
    .await;
    assert!(workflow_ids(&listing).is_empty(), "{listing}");
    for _ in 0..2 {
        let linked = call(
            home,
            &mut evidence,
            "link",
            &[
                "projects",
                "workflow",
                "link",
                &second,
                workflow_id,
                "--json",
            ],
        )
        .await;
        assert_eq!(linked["ok"], true, "{linked}");
    }
    let listing = call(
        home,
        &mut evidence,
        "linked_workflows",
        &["projects", "workflow", "list", &second, "--json"],
    )
    .await;
    assert_eq!(workflow_ids(&listing), [workflow_id]);
    let unlinked = call(
        home,
        &mut evidence,
        "unlink",
        &[
            "projects",
            "workflow",
            "unlink",
            &second,
            workflow_id,
            "--json",
        ],
    )
    .await;
    assert_eq!(unlinked["ok"], true, "{unlinked}");
    let listing = call(
        home,
        &mut evidence,
        "unlinked_workflows",
        &["projects", "workflow", "list", &second, "--json"],
    )
    .await;
    assert!(workflow_ids(&listing).is_empty(), "{listing}");
    let listing = call(
        home,
        &mut evidence,
        "original_workflows",
        &["projects", "workflow", "list", &first, "--json"],
    )
    .await;
    assert_eq!(workflow_ids(&listing), [workflow_id]);
    let missing_args = [
        "projects",
        "workflow",
        "link",
        &second,
        "missing-workflow",
        "--json",
    ];
    let missing = cli(home, &missing_args).await;
    evidence.cli("missing_workflow", &missing_args, &missing);
    assert_ne!(missing.code, 0, "missing workflow accepted");

    for (project, title) in [
        (&first, "First conversation"),
        (&second, "Second conversation"),
    ] {
        let (status, conversation) = http
            .post(
                "/api/conversations",
                &json!({"title":title, "source":"mobile"}),
            )
            .await;
        assert_eq!(status, 200, "{conversation}");
        sqlx::query("UPDATE conversations SET project_id = ? WHERE id = ?")
            .bind(project)
            .bind(conversation["id"].as_str().unwrap())
            .execute(server.state.pool().as_ref())
            .await
            .expect("bind conversation fixture");
    }
    let conversations = call(
        home,
        &mut evidence,
        "conversations",
        &["projects", "conversation", "list", &first, "--json"],
    )
    .await;
    let titles: Vec<&str> = conversations["items"]
        .as_array()
        .expect("conversation items")
        .iter()
        .filter_map(|item| item["title"].as_str())
        .collect();
    assert!(titles.contains(&"First conversation"), "{conversations}");
    assert!(!titles.contains(&"Second conversation"), "{conversations}");
    let unknown_args = [
        "projects",
        "conversation",
        "list",
        "missing-project",
        "--json",
    ];
    let unknown = cli(home, &unknown_args).await;
    evidence.cli("missing_project", &unknown_args, &unknown);
    assert_ne!(unknown.code, 0, "missing project accepted");

    server.stop().await;
    let dir = write_evidence(
        "project_management",
        &json!({"test":"project_management", "commit":head_commit()}),
        &evidence.events,
        "cargo test -p rushdino-cli --test it project_management::\n",
        &[],
    );
    eprintln!("evidence: {}", dir.display());
}
