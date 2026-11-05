//! Workflow definition deletion through the signed CLI and production server.
use crate::support::{
    cli, free_port, head_commit, start_server, write_evidence, write_home, Evidence, Http,
};
use serde_json::json;

const SECRET: &str = "workflow-deletion-test-secret";

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn workflow_delete_preserves_runs_and_run_delete_is_unavailable() {
    let home_dir = tempfile::tempdir().expect("home");
    let home = home_dir.path();
    let port = free_port();
    let config = write_home(home, port, SECRET, None);
    let server = start_server(home, config).await;
    let http = Http::new(port, Some(SECRET));
    let mut evidence = Evidence::default();

    let validator = json!({"source":"return {passed: true, summary: 'ok', criteria: []};", "criteria":["Done"]});
    let schema =
        json!({"type":"object", "properties":{}, "required":[], "additionalProperties":false});
    let graph = json!({"schemaVersion":4, "objective":"Review", "criteria":["Done"], "maxConcurrency":1,
        "nodes":[{"id":"review", "capability":"script", "instructions":"Review", "dependsOn":[], "inputs":[], "outputs":[], "timeoutSeconds":60, "maxAttempts":1,
            "script":{"source":"return {};"}, "validator":validator, "inputSchema":schema, "outputSchema":schema}],
        "edges":[], "validator":validator});
    let (status, definition) = http.post("/api/processes", &json!({
        "name":"Review", "purpose":"Review", "instructions":"Review", "completionCriteria":["Done"],
        "enabled":true, "maxNodes":4, "mode":"fixed", "graph":graph, "validator":validator, "expectedVersion":0
    })).await;
    assert!(status == 200 || status == 201, "{status}: {definition}");
    let definition_id = definition["id"].as_str().expect("definition id");

    let pool = server.state.pool();
    let owner: String = sqlx::query_scalar("SELECT operator_id FROM operator WHERE singleton=1")
        .fetch_one(pool.as_ref())
        .await
        .expect("operator");
    for version in 1..=2 {
        let update = json!({
            "name":"Review", "purpose":"Review", "instructions":"Review", "completionCriteria":["Done"],
            "enabled":true, "maxNodes":4, "mode":"fixed", "graph":graph, "validator":validator, "expectedVersion":version
        });
        let (status, result) = http
            .send(
                "PUT",
                &format!("/api/processes/{definition_id}"),
                Some(update.to_string().into_bytes()),
            )
            .await;
        assert_eq!(status, 200, "{result}");
    }
    sqlx::query("INSERT INTO works (work_id,owner_id,command_id,request,objective,criteria_json,admission_json,budget_limits_json,deadline_at,state,reason,work_version,event_cursor,revision_id,created_at,updated_at) VALUES ('delete-run',?,'delete-command','Review','Review','[]','{}','{}','2099-01-01T00:00:00Z','completed','completed',7,1,'delete-revision','2026-01-01T00:00:00Z','2026-01-01T00:00:00Z')")
        .bind(&owner).execute(pool.as_ref()).await.expect("seed run");
    let typed_graph = serde_json::from_value(graph.clone()).expect("graph");
    let digest =
        rushdino_common::orchestration::workflow_graph_digest(&typed_graph).expect("digest");
    sqlx::query("INSERT INTO workflow_revisions (revision_id,owner_id,work_id,ordinal,graph_json,graph_digest,created_at) VALUES ('delete-revision',?,'delete-run',1,?,?,'2026-01-01T00:00:00Z')")
        .bind(&owner).bind(graph.to_string()).bind(digest).execute(pool.as_ref()).await.expect("seed revision");

    let args = ["workflow", "delete", definition_id, "--json"];
    let deleted = cli(home, &args).await;
    evidence.cli("delete_definition", &args, &deleted);
    assert_eq!(deleted.code, 0, "{}", deleted.stderr);
    assert_eq!(
        deleted.envelope(),
        json!({"id":definition_id,"deleted":true})
    );
    let (status, _) = http.get("/api/workflows/delete-run").await;
    assert_eq!(status, 200, "deleting a definition must not delete a run");
    let missing = cli(home, &args).await;
    evidence.cli("repeat_definition_delete", &args, &missing);
    assert_ne!(missing.code, 0);
    assert!(missing.stdout.trim().is_empty(), "{}", missing.stdout);

    let args = ["workflow", "run", "delete", "delete-run", "--json"];
    let rejected = cli(home, &args).await;
    evidence.cli("reject_run_delete", &args, &rejected);
    assert_ne!(rejected.code, 0);
    assert!(
        rejected.stderr.contains("unrecognized subcommand"),
        "{}",
        rejected.stderr
    );
    let (status, _) = http
        .send("DELETE", "/api/workflows/delete-run", Some(b"{}".to_vec()))
        .await;
    assert_eq!(status, 405, "the API must not delete runs either");
    let (status, _) = http.get("/api/workflows/delete-run").await;
    assert_eq!(status, 200, "the run must remain available");

    server.stop().await;
    write_evidence(
        "workflow_deletion",
        &json!({"test":"workflow_deletion", "commit":head_commit()}),
        &evidence.events,
        "cargo test -p rushdino-cli --test it workflow_deletion::\n",
        &[],
    );
}
