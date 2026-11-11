use serde_json::json;

use super::script_outcome;

#[tokio::test]
async fn a_waiting_state_query_does_not_starve_the_execution_releasing_its_connection() {
    use std::{
        collections::HashSet,
        sync::{Arc, Mutex},
        time::Duration,
    };
    use super::{Execution, GraphDispatcher, GraphLaunch, WorkflowStore};

    let pool = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .acquire_timeout(Duration::from_millis(200))
        .connect("sqlite::memory:")
        .await
        .unwrap();
    rushdino_common::db::run_migrations(&pool).await.unwrap();
    let safety = Arc::new(
        rushdino_agent::safety::Safety::load(pool.clone(), 3)
            .await
            .unwrap(),
    );
    let dispatcher = GraphDispatcher {
        store: WorkflowStore::new(pool.clone()),
        safety,
        preparing: Mutex::new(HashSet::new()),
        commands: None,
        script_traces: rushdino_agent::tracing::TraceStore::disabled(Arc::new(pool.clone())),
        reports: Arc::default(),
    };
    let launch = GraphLaunch {
        owner: "local".into(),
        workflow_id: "waiting-work".into(),
        revision_id: "revision".into(),
        attempt_id: "attempt".into(),
        node: serde_json::from_value(
            json!({"id":"node", "capability":"script", "instructions":"Return result",
            "dependsOn":[], "timeoutSeconds":30, "maxAttempts":1}),
        )
        .unwrap(),
        objective: "Finish the in-flight operation".into(),
        criteria: vec![],
        inputs: json!({}),
    };
    let connection = pool.acquire().await.unwrap();
    let run = async move {
        tokio::time::sleep(Duration::from_millis(20)).await;
        drop(connection);
        Ok("settled".to_owned())
    };
    let result = tokio::time::timeout(
        Duration::from_secs(1),
        dispatcher.execute_effectful(&launch, run),
    )
    .await
    .expect("execution keeps progressing during the state query");
    match result {
        Execution::Finished {
            result: Ok(output),
            uncertain: false,
        } => assert_eq!(output, "settled"),
        Execution::Finished { result, uncertain } => {
            panic!("execution was interrupted: {result:?}, uncertain={uncertain}")
        }
        Execution::Killed => panic!("kill switch was not engaged"),
    }
}

#[test]
fn a_script_that_never_ran_names_the_command_error() {
    let error = script_outcome(&json!({
        "status": "failed",
        "error": {
            "code": "sandbox_unavailable",
            "message": "the confined process backend is unavailable",
            "details": {"reason": "the Supervisor helper changed since it was verified"}
        }
    }))
    .unwrap_err()
    .to_string();
    assert!(
        error.contains(
            "sandbox_unavailable: the confined process backend is unavailable \
             (the Supervisor helper changed since it was verified)"
        ),
        "{error}"
    );
}

#[test]
fn a_failed_child_keeps_its_reason() {
    let error = script_outcome(&json!({
        "status": "failed",
        "error": "script or a required child did not succeed: a.txt not fully read"
    }))
    .unwrap_err()
    .to_string();
    assert!(error.contains("failed: a.txt not fully read"), "{error}");
}
