use super::*;
use std::collections::HashSet;

use crate::orchestration::workflow_store::WorkflowStore;
use serde_json::json;
use tempfile::TempDir;

async fn setup() -> (TempDir, sqlx::SqlitePool, WorkflowStore) {
    let home = tempfile::tempdir().unwrap();
    let pool = rushdino_common::db::init_pool(&home.path().join("graphs.db"))
        .await
        .unwrap();
    rushdino_common::db::run_migrations(&pool).await.unwrap();
    // Exercise the tables and immutable triggers on every test's fresh database.
    sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM workflow_revisions")
        .fetch_one(&pool)
        .await
        .unwrap();
    let store = WorkflowStore::new(pool.clone());
    (home, pool, store)
}

async fn claim(store: &WorkflowStore) -> Result<Option<GraphLaunch>, StoreError> {
    let Some(candidate) = store.graph_ready(&std::collections::HashSet::new()).await? else {
        return Ok(None);
    };
    store.graph_claim(candidate).await
}

#[tokio::test]
async fn selection_does_not_claim_and_stale_candidates_cannot_reserve() {
    let (_home, _pool, store) = setup().await;
    let (work, _, created) = create_graph(&store, graph()).await;
    transition(
        &store,
        "owner-a",
        &work,
        GraphAction::Start,
        created["workflowVersion"].as_u64().unwrap(),
    )
    .await
    .unwrap();
    let first = store
        .graph_ready(&std::collections::HashSet::new())
        .await
        .unwrap()
        .unwrap();
    let duplicate = store
        .graph_ready(&std::collections::HashSet::new())
        .await
        .unwrap()
        .unwrap();
    let selected = store.graph_get("owner-a", &work).await.unwrap();
    assert!(selected["attempts"].as_array().unwrap().is_empty());
    let launch = store.graph_claim(first).await.unwrap().unwrap();
    assert!(store.graph_claim(duplicate).await.unwrap().is_none());
    succeed(&store, &launch, "evidence").await;
    let ready = store
        .graph_ready(&std::collections::HashSet::new())
        .await
        .unwrap()
        .unwrap();
    let current = store.graph_get("owner-a", &work).await.unwrap();
    transition(
        &store,
        "owner-a",
        &work,
        GraphAction::Pause,
        current["workflowVersion"].as_u64().unwrap(),
    )
    .await
    .unwrap();
    assert!(store.graph_claim(ready).await.unwrap().is_none());
    let paused = store.graph_get("owner-a", &work).await.unwrap();
    assert_eq!(paused["attempts"].as_array().unwrap().len(), 1);
}

/// A version 4 fork/join: `collect` feeds `left` and `right`, which `synthesize` joins.
fn graph() -> WorkflowGraph {
    serde_json::from_value(json!({
        "schemaVersion": 4,
        "objective": "Prepare an evidence-based summary",
        "criteria": ["Cover the supplied evidence", "State a supported conclusion"],
        "validator": {
            "source": "return await validateWorkflow();",
            "criteria": ["Cover the supplied evidence", "State a supported conclusion"]
        },
        "maxConcurrency": 2,
        "nodes": [
            fork_join_node("collect", &[], &[], "notes", 2),
            fork_join_node("left", &["collect"], &["notes"], "summary", 2),
            fork_join_node("right", &["collect"], &["notes"], "summary", 2),
            fork_join_node("synthesize", &["left", "right"], &["left", "right"], "summary", 1)
        ],
        "edges": [
            {"from": "collect", "to": "left", "mappings": [{"fromPointer": "/notes", "toPointer": "/notes"}]},
            {"from": "collect", "to": "right", "mappings": [{"fromPointer": "/notes", "toPointer": "/notes"}]},
            {"from": "left", "to": "synthesize", "mappings": [{"fromPointer": "/summary", "toPointer": "/left"}]},
            {"from": "right", "to": "synthesize", "mappings": [{"fromPointer": "/summary", "toPointer": "/right"}]}
        ]
    }))
    .unwrap()
}

fn fork_join_node(
    id: &str,
    depends_on: &[&str],
    inputs: &[&str],
    output: &str,
    max_attempts: u32,
) -> Value {
    let properties: serde_json::Map<String, Value> = inputs
        .iter()
        .map(|key| ((*key).to_owned(), json!({"type": "string"})))
        .collect();
    let mut input_schema =
        json!({"type": "object", "properties": properties, "additionalProperties": false});
    if !inputs.is_empty() {
        input_schema["required"] = json!(inputs);
    }
    json!({
        "id": id,
        "capability": "script",
        "script": {"source": format!("return {{{output}: '{id}'}};")},
        "validator": {
            "source": "return await validateNode();",
            "criteria": [node_criterion(id)]
        },
        "instructions": format!("Produce the {id} value."),
        "dependsOn": depends_on,
        "inputs": [],
        "outputs": [],
        "inputSchema": input_schema,
        "outputSchema": {
            "type": "object",
            "properties": {output: {"type": "string"}},
            "required": [output],
            "additionalProperties": false
        },
        "arguments": {},
        "timeoutSeconds": 120,
        "maxAttempts": max_attempts
    })
}

fn node_criterion(id: &str) -> String {
    format!("The {id} output is typed.")
}

/// Record a passing validator report for `text` under the node's output key, then finish.
async fn succeed(store: &WorkflowStore, launch: &GraphLaunch, text: &str) {
    let key = launch.node.output_schema.as_ref().unwrap()["required"][0]
        .as_str()
        .unwrap();
    let candidate = json!({ key: text }).to_string();
    let report = node_validation_report(
        &node_criterion(&launch.node.id),
        &launch.node.id,
        text,
        true,
    );
    assert!(store
        .graph_record_validation(launch, &candidate, &report)
        .await
        .unwrap());
    assert_eq!(
        store
            .graph_finish(launch, Ok(candidate), false)
            .await
            .unwrap(),
        Some("succeeded")
    );
}

fn command(
    action: GraphAction,
    expected_version: u64,
    graph: Option<WorkflowGraph>,
) -> GraphCommand {
    GraphCommand {
        action,
        command_id: uuid::Uuid::new_v4().to_string(),
        expected_version,
        graph,
        reason: None,
    }
}

fn admission() -> GraphAdmission<'static> {
    GraphAdmission {
        project_id: None,
        project_agent_id: None,
        conversation_id: "conversation-a",
        source_run_id: Some("run-a"),
        provider_profile_id: "provider-a",
        model: "model-a",
    }
}

async fn create_graph(
    store: &WorkflowStore,
    graph: WorkflowGraph,
) -> (String, GraphCommand, Value) {
    let work = format!("work_{}", uuid::Uuid::new_v4());
    let command = command(GraphAction::Create, 0, Some(graph));
    let response = store
        .graph_command("owner-a", &work, &command, Some(admission()), None)
        .await
        .unwrap();
    (work, command, response)
}

async fn transition(
    store: &WorkflowStore,
    owner: &str,
    work: &str,
    action: GraphAction,
    expected_version: u64,
) -> Result<Value, StoreError> {
    let command = command(action, expected_version, None);
    store.graph_command(owner, work, &command, None, None).await
}

#[tokio::test]
async fn fresh_migrations_create_graph_tables_and_create_replay_revision_is_immutable() {
    let (_home, pool, store) = setup().await;
    let original_graph = graph();
    let (work, create, first) = create_graph(&store, original_graph.clone()).await;
    assert_eq!(first["workflowVersion"], 1);
    assert_eq!(first["revisionId"].as_str().unwrap().len(), 36);

    let replay = store
        .graph_command("owner-a", &work, &create, Some(admission()), None)
        .await
        .unwrap();
    assert_eq!(replay["replayed"], true);
    assert_eq!(replay["revisionId"], first["revisionId"]);
    let revision_count: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM workflow_revisions WHERE work_id=?")
            .bind(&work)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(revision_count, 1);

    let stale = transition(&store, "owner-a", &work, GraphAction::Start, 0)
        .await
        .unwrap_err();
    assert_eq!(stale.code(), "version_conflict");
    let current = store.graph_get("owner-a", &work).await.unwrap();
    let mut revised_graph = original_graph.clone();
    revised_graph.objective = "A revised evidence-based summary".into();
    let revise = command(
        GraphAction::Revise,
        current["workflowVersion"].as_u64().unwrap(),
        Some(revised_graph.clone()),
    );
    let revised = store
        .graph_command("owner-a", &work, &revise, None, None)
        .await
        .unwrap();
    assert_ne!(revised["revisionId"], first["revisionId"]);

    let old_revision: String = first["revisionId"].as_str().unwrap().to_owned();
    let old_graph_json: String =
        sqlx::query_scalar("SELECT graph_json FROM workflow_revisions WHERE revision_id=?")
            .bind(&old_revision)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(
        serde_json::from_str::<WorkflowGraph>(&old_graph_json).unwrap(),
        original_graph
    );
    let mutation = sqlx::query("UPDATE workflow_revisions SET graph_json='{}' WHERE revision_id=?")
        .bind(&old_revision)
        .execute(&pool)
        .await;
    assert!(
        mutation.is_err(),
        "revision immutability trigger must reject UPDATE"
    );
    assert_eq!(
        store.graph_get("owner-a", &work).await.unwrap()["graph"]["objective"],
        revised_graph.objective
    );
}

#[tokio::test]
async fn fork_join_dispatch_waits_for_all_inputs_and_finishes_with_verification() {
    let (_home, _pool, store) = setup().await;
    let (work, _, created) = create_graph(&store, graph()).await;
    transition(
        &store,
        "owner-a",
        &work,
        GraphAction::Start,
        created["workflowVersion"].as_u64().unwrap(),
    )
    .await
    .unwrap();

    let collect = claim(&store).await.unwrap().unwrap();
    assert_eq!(collect.node.id, "collect");
    assert_eq!(collect.inputs, json!({}));
    succeed(&store, &collect, "source notes").await;

    let left = claim(&store).await.unwrap().unwrap();
    let right = claim(&store).await.unwrap().unwrap();
    assert_eq!(
        (left.node.id.as_str(), right.node.id.as_str()),
        ("left", "right")
    );
    assert_eq!(left.inputs, json!({"notes": "source notes"}));
    assert_eq!(right.inputs, json!({"notes": "source notes"}));
    succeed(&store, &left, "left details").await;
    assert!(claim(&store).await.unwrap().is_none());
    succeed(&store, &right, "right details").await;

    let synthesize = claim(&store).await.unwrap().unwrap();
    assert_eq!(synthesize.node.id, "synthesize");
    assert_eq!(
        synthesize.inputs,
        json!({"left": "left details", "right": "right details"})
    );
    succeed(&store, &synthesize, "combined evidence").await;

    let verify = claim(&store).await.unwrap().unwrap();
    assert_eq!(verify.node.id, "__verify");
    assert_eq!(
        verify.criteria,
        [
            "Cover the supplied evidence",
            "State a supported conclusion"
        ]
    );
    let result = json!({
        "passed": true,
        "criteria": [
            {"criterion": "Cover the supplied evidence", "passed": true, "evidence": [{"nodeId":"synthesize","quote":"combined evidence"}]},
            {"criterion": "State a supported conclusion", "passed": true, "evidence": [{"nodeId":"synthesize","quote":"combined evidence"}]}
        ],
        "summary": "Both criteria have evidence."
    })
    .to_string();
    store
        .graph_finish(&verify, Ok(result), false)
        .await
        .unwrap();
    let finished = store.graph_get("owner-a", &work).await.unwrap();
    assert_eq!(finished["state"], "completed");
    assert_eq!(finished["reason"], "criteria_verified");
}

#[tokio::test]
async fn pause_stops_dispatch_and_cancel_waits_for_the_running_attempt() {
    let (_home, _pool, store) = setup().await;
    let (work, _, created) = create_graph(&store, graph()).await;
    transition(
        &store,
        "owner-a",
        &work,
        GraphAction::Start,
        created["workflowVersion"].as_u64().unwrap(),
    )
    .await
    .unwrap();
    let launch = claim(&store).await.unwrap().unwrap();
    assert_eq!(launch.node.id, "collect");

    let active = store.graph_get("owner-a", &work).await.unwrap();
    transition(
        &store,
        "owner-a",
        &work,
        GraphAction::Pause,
        active["workflowVersion"].as_u64().unwrap(),
    )
    .await
    .unwrap();
    let paused = store.graph_get("owner-a", &work).await.unwrap();
    assert_eq!(paused["state"], "waiting_for_input");
    assert_eq!(paused["reason"], "paused");
    assert!(paused["availableActions"]
        .as_array()
        .unwrap()
        .contains(&json!("cancel")));
    assert!(!paused["availableActions"]
        .as_array()
        .unwrap()
        .contains(&json!("revise")));
    assert!(claim(&store).await.unwrap().is_none());

    transition(
        &store,
        "owner-a",
        &work,
        GraphAction::Cancel,
        paused["workflowVersion"].as_u64().unwrap(),
    )
    .await
    .unwrap();
    let cancelling = store.graph_get("owner-a", &work).await.unwrap();
    assert_eq!(cancelling["state"], "cancelling");
    assert_eq!(cancelling["reason"], "waiting_for_attempts");
    assert!(claim(&store).await.unwrap().is_none());

    succeed(&store, &launch, "source notes").await;
    let cancelled = store.graph_get("owner-a", &work).await.unwrap();
    assert_eq!(cancelled["state"], "cancelled");
    assert_eq!(cancelled["reason"], "cancelled_by_operator");
}

#[tokio::test]
async fn crash_recovery_keeps_the_unknown_attempt() {
    let (_home, pool, store) = setup().await;
    let (work, _, created) = create_graph(&store, graph()).await;
    transition(
        &store,
        "owner-a",
        &work,
        GraphAction::Start,
        created["workflowVersion"].as_u64().unwrap(),
    )
    .await
    .unwrap();
    let launch = claim(&store).await.unwrap().unwrap();

    store.graph_recover().await.unwrap();
    let attempt_status: String =
        sqlx::query_scalar("SELECT status FROM workflow_attempts WHERE attempt_id=?")
            .bind(&launch.attempt_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    let recovered = store.graph_get("owner-a", &work).await.unwrap();
    assert_eq!(attempt_status, "unknown");
    assert_eq!(recovered["state"], "unknown");
    assert_eq!(recovered["reason"], "interrupted_node");
}

#[tokio::test]
async fn kill_switch_recovery_preserves_legacy_agent_session_uncertainty() {
    let (_home, pool, store) = setup().await;
    let work = start_graph(&store, graph()).await;
    // Admission no longer accepts v3; restore an interrupted historical revision.
    let legacy = json!({
        "schemaVersion": 3,
        "objective": "Legacy session",
        "criteria": ["Complete the session"],
        "maxConcurrency": 1,
        "nodes": [{
            "id": "collect", "capability": "agent_session", "instructions": "Work",
            "dependsOn": [], "inputs": [], "outputs": [],
            "timeoutSeconds": 60, "maxAttempts": 1
        }]
    });
    let legacy_graph: WorkflowGraph = serde_json::from_value(legacy.clone()).unwrap();
    let revision = uuid::Uuid::new_v4().to_string();
    sqlx::query("INSERT INTO workflow_revisions (revision_id,owner_id,work_id,ordinal,graph_json,graph_digest,created_at) VALUES (?,'owner-a',?,2,?,?,?)")
        .bind(&revision)
        .bind(&work)
        .bind(legacy.to_string())
        .bind(rushdino_common::orchestration::workflow_graph_digest(&legacy_graph).unwrap())
        .bind(now_rfc3339_millis())
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE works SET revision_id=? WHERE work_id=?")
        .bind(&revision)
        .bind(&work)
        .execute(&pool)
        .await
        .unwrap();
    let attempt = uuid::Uuid::new_v4().to_string();
    sqlx::query("INSERT INTO workflow_attempts (attempt_id,owner_id,work_id,revision_id,node_id,ordinal,status,input_json,started_at) VALUES (?,'owner-a',?,?,'collect',1,'running','{}',?)")
        .bind(&attempt).bind(&work).bind(&revision).bind(now_rfc3339_millis())
        .execute(&pool).await.unwrap();
    store.graph_pause_for_kill_switch().await.unwrap();

    store.graph_recover().await.unwrap();
    let status: String =
        sqlx::query_scalar("SELECT status FROM workflow_attempts WHERE attempt_id=?")
            .bind(&attempt)
            .fetch_one(&pool)
            .await
            .unwrap();
    let recovered = store.graph_get("owner-a", &work).await.unwrap();
    assert_eq!(status, "unknown");
    assert_eq!(recovered["state"], "unknown");
    assert_eq!(recovered["reason"], "interrupted_node");
}

#[tokio::test]
async fn kill_switch_recovery_keeps_interrupted_script_effects_unknown() {
    let (_home, pool, store) = setup().await;
    let work = start_graph(&store, script_graph()).await;
    let launch = claim_script(&store).await;

    assert_eq!(
        store.graph_pause_for_kill_switch().await.unwrap(),
        vec![work.clone()]
    );
    store.graph_recover().await.unwrap();

    let attempt_status: String =
        sqlx::query_scalar("SELECT status FROM workflow_attempts WHERE attempt_id=?")
            .bind(&launch.attempt_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    let recovered = store.graph_get("owner-a", &work).await.unwrap();
    assert_eq!(attempt_status, "unknown");
    assert_eq!(recovered["state"], "unknown");
    assert!(recovered["availableActions"]
        .as_array()
        .unwrap()
        .contains(&json!("reconcile")));
}

#[tokio::test]
async fn graph_get_is_owner_scoped_and_list_does_not_leak_other_owners() {
    let (_home, _pool, store) = setup().await;
    let (work, _, _) = create_graph(&store, graph()).await;
    assert_eq!(
        store.graph_get("owner-a", &work).await.unwrap()["workflowId"],
        work
    );
    assert_eq!(
        store.graph_get("owner-b", &work).await.unwrap_err().code(),
        "not_found"
    );
    assert_eq!(
        store
            .graph_list_filtered("owner-a", None, None, None)
            .await
            .unwrap()["items"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert!(store
        .graph_list_filtered("owner-b", None, None, None)
        .await
        .unwrap()["items"]
        .as_array()
        .unwrap()
        .is_empty());
}

#[tokio::test]
async fn cancellation_preflight_preserves_cancel() {
    let (_home, _pool, store) = setup().await;
    let (work, _, created) = create_graph(&store, graph()).await;
    transition(
        &store,
        "owner-a",
        &work,
        GraphAction::Start,
        created["workflowVersion"].as_u64().unwrap(),
    )
    .await
    .unwrap();
    let launch = claim(&store).await.unwrap().unwrap();
    let active = store.graph_get("owner-a", &work).await.unwrap();
    transition(
        &store,
        "owner-a",
        &work,
        GraphAction::Cancel,
        active["workflowVersion"].as_u64().unwrap(),
    )
    .await
    .unwrap();
    store
        .graph_no_launch(&launch, "profile_unavailable")
        .await
        .unwrap();
    assert_eq!(
        store.graph_get("owner-a", &work).await.unwrap()["state"],
        "cancelled"
    );
}

#[tokio::test]
async fn failed_verifier_retry_is_bounded_and_deadline_cannot_be_revived() {
    let (_home, pool, store) = setup().await;
    let mut workflow = graph();
    workflow.nodes.truncate(1);
    workflow.edges.clear();
    let (work, _, created) = create_graph(&store, workflow).await;
    transition(
        &store,
        "owner-a",
        &work,
        GraphAction::Start,
        created["workflowVersion"].as_u64().unwrap(),
    )
    .await
    .unwrap();
    let first = claim(&store).await.unwrap().unwrap();
    succeed(&store, &first, "evidence").await;
    let verifier = claim(&store).await.unwrap().unwrap();
    store
        .graph_finish(&verifier, Ok("not valid evidence".into()), false)
        .await
        .unwrap();
    let failed = store.graph_get("owner-a", &work).await.unwrap();
    assert_eq!(failed["state"], "failed");
    transition(
        &store,
        "owner-a",
        &work,
        GraphAction::Retry,
        failed["workflowVersion"].as_u64().unwrap(),
    )
    .await
    .unwrap();
    let retry = claim(&store).await.unwrap().unwrap();
    assert_eq!(retry.node.id, "__verify");
    sqlx::query("UPDATE works SET state='failed',reason='deadline_expired' WHERE work_id=?")
        .bind(&work)
        .execute(&pool)
        .await
        .unwrap();
    assert!(claim(&store).await.unwrap().is_none());
    let output=json!({"passed":true,"criteria":[{"criterion":"Cover the supplied evidence","passed":true,"evidence":[{"nodeId":"collect","quote":"evidence"}]},{"criterion":"State a supported conclusion","passed":true,"evidence":[{"nodeId":"collect","quote":"evidence"}]}],"summary":"summary"}).to_string();
    store.graph_finish(&retry, Ok(output), false).await.unwrap();
    let ended = store.graph_get("owner-a", &work).await.unwrap();
    assert_eq!(ended["state"], "failed");
    assert_eq!(ended["reason"], "deadline_expired");
    assert!(!ended["availableActions"]
        .as_array()
        .unwrap()
        .contains(&json!("retry")));
}

#[test]
fn verification_passes_only_on_evidenced_criteria_quoting_the_supplied_output() {
    const DRAFT: &str = "Version 2 launches Friday.";
    const GAP: &str = "The no-modifications gap remains.";
    const ESCAPED: &str = "{\"summary\":\"The required\\nevidence is \\\"missing\\\".\"}";
    // (case, output, overall passed, criterion passed, evidence nodeId, quote, expected)
    let cases: [(&str, &str, bool, bool, &str, &str, bool); 10] = [
        (
            "quote from supplied output",
            DRAFT,
            true,
            true,
            "out",
            DRAFT,
            true,
        ),
        (
            "quote not in output",
            DRAFT,
            true,
            true,
            "out",
            "It launches Monday.",
            false,
        ),
        (
            "quote from unknown node",
            DRAFT,
            true,
            true,
            "unknown",
            DRAFT,
            false,
        ),
        (
            "evidenced criterion overrides failed overall flag",
            GAP,
            false,
            true,
            "out",
            GAP,
            true,
        ),
        (
            "failed criterion overrides passed overall flag",
            GAP,
            true,
            false,
            "out",
            GAP,
            false,
        ),
        (
            "case-insensitive quote",
            ESCAPED,
            true,
            true,
            "out",
            "the required evidence",
            true,
        ),
        (
            "whitespace-tolerant quote",
            ESCAPED,
            true,
            true,
            "out",
            "The  required\nevidence",
            true,
        ),
        (
            "JSON-unescaped quote",
            ESCAPED,
            true,
            true,
            "out",
            "evidence is \"missing\"",
            true,
        ),
        (
            "quote with a new word",
            ESCAPED,
            true,
            true,
            "out",
            "the required proof",
            false,
        ),
        (
            "quote absent from output",
            ESCAPED,
            true,
            true,
            "out",
            "No Project files are modified.",
            false,
        ),
    ];
    let criteria = vec!["Criterion".to_owned()];
    for (case, output, overall, passed, node, quote, expected) in cases {
        let inputs = json!({"outputs":{"out":output}});
        let verdict = json!({"passed":overall,"summary":"summary","criteria":[{"criterion":"Criterion","passed":passed,"evidence":[{"nodeId":node,"quote":quote}]}]});
        assert_eq!(
            super::dispatch::verification_passed(&verdict.to_string(), &criteria, &inputs),
            expected,
            "{case}"
        );
    }
}

#[tokio::test]
async fn operator_can_discard_unknown_content_result_without_erasing_usage() {
    let (_home, _pool, store) = setup().await;
    let (work, _, created) = create_graph(&store, graph()).await;
    transition(
        &store,
        "owner-a",
        &work,
        GraphAction::Start,
        created["workflowVersion"].as_u64().unwrap(),
    )
    .await
    .unwrap();
    claim(&store).await.unwrap().unwrap();
    store.graph_recover().await.unwrap();
    let unknown = store.graph_get("owner-a", &work).await.unwrap();
    assert!(unknown["availableActions"]
        .as_array()
        .unwrap()
        .contains(&json!("reconcile")));
    transition(
        &store,
        "owner-a",
        &work,
        GraphAction::Reconcile,
        unknown["workflowVersion"].as_u64().unwrap(),
    )
    .await
    .unwrap();
    let reconciled = store.graph_get("owner-a", &work).await.unwrap();
    assert_eq!(reconciled["state"], "failed");
    assert!(reconciled["availableActions"]
        .as_array()
        .unwrap()
        .contains(&json!("retry")));
}

#[tokio::test]
async fn workflow_delete_requires_owner_current_version_and_no_running_or_unknown_attempts() {
    let (_home, _pool, store) = setup().await;
    let (work, _, created) = create_graph(&store, graph()).await;
    let initial_version = created["workflowVersion"].as_u64().unwrap();
    assert!(
        store.graph_get("owner-a", &work).await.unwrap()["availableActions"]
            .as_array()
            .unwrap()
            .contains(&json!("delete"))
    );

    assert_eq!(
        store
            .graph_delete("owner-b", &work, initial_version)
            .await
            .unwrap_err()
            .code(),
        "not_found"
    );
    assert_eq!(
        store
            .graph_delete("owner-a", &work, initial_version - 1)
            .await
            .unwrap_err()
            .code(),
        "version_conflict"
    );

    let started = transition(
        &store,
        "owner-a",
        &work,
        GraphAction::Start,
        initial_version,
    )
    .await
    .unwrap();
    let launch = claim(&store).await.unwrap().unwrap();
    let active = store.graph_get("owner-a", &work).await.unwrap();
    assert!(!active["availableActions"]
        .as_array()
        .unwrap()
        .contains(&json!("delete")));
    assert_eq!(
        store
            .graph_delete(
                "owner-a",
                &work,
                active["workflowVersion"].as_u64().unwrap(),
            )
            .await
            .unwrap_err()
            .code(),
        "attempts_still_active"
    );

    store.graph_recover().await.unwrap();
    let unknown = store.graph_get("owner-a", &work).await.unwrap();
    assert_eq!(unknown["state"], "unknown");
    assert!(!unknown["availableActions"]
        .as_array()
        .unwrap()
        .contains(&json!("delete")));
    assert_eq!(
        store
            .graph_delete(
                "owner-a",
                &work,
                unknown["workflowVersion"].as_u64().unwrap(),
            )
            .await
            .unwrap_err()
            .code(),
        "attempts_still_active"
    );
    assert_eq!(started["state"], "executing");
    assert_eq!(launch.workflow_id, work);
}

#[tokio::test]
async fn workflow_delete_hides_terminal_work_and_preserves_accounting_and_chat_history() {
    let (_home, pool, store) = setup().await;
    let (work, _, created) = create_graph(&store, graph()).await;
    sqlx::query(
        "INSERT INTO conversations (id,title,source,created_at,updated_at) \
         VALUES ('conversation-a','Workflow conversation','test','now','now')",
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO messages (id,conversation_id,role,content,created_at) \
         VALUES ('message-a','conversation-a','user','Keep this conversation','now')",
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query("INSERT INTO projects (id,name,created_at,updated_at) VALUES ('project-a','Project','now','now')")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO work_project_context (work_id,project_id) VALUES (?, 'project-a')")
        .bind(&work)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO project_workflows (project_id,work_id,created_at) VALUES ('project-a',?,'now')",
    )
    .bind(&work)
    .execute(&pool)
    .await
    .unwrap();

    transition(
        &store,
        "owner-a",
        &work,
        GraphAction::Start,
        created["workflowVersion"].as_u64().unwrap(),
    )
    .await
    .unwrap();
    let launch = claim(&store).await.unwrap().unwrap();
    store
        .graph_no_launch(&launch, "provider_unavailable")
        .await
        .unwrap();
    let terminal = store.graph_get("owner-a", &work).await.unwrap();
    assert_eq!(terminal["state"], "failed");
    assert!(terminal["availableActions"]
        .as_array()
        .unwrap()
        .contains(&json!("delete")));

    let history_before: (i64, i64, i64, i64) = sqlx::query_as(
        "SELECT \
            (SELECT COUNT(*) FROM work_command_receipts WHERE work_id=?), \
            (SELECT COUNT(*) FROM workflow_revisions WHERE work_id=?), \
            (SELECT COUNT(*) FROM workflow_attempts WHERE work_id=?), \
            (SELECT COUNT(*) FROM work_events WHERE work_id=?)",
    )
    .bind(&work)
    .bind(&work)
    .bind(&work)
    .bind(&work)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert!(history_before.2 > 0);

    store
        .graph_delete(
            "owner-a",
            &work,
            terminal["workflowVersion"].as_u64().unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(
        store.graph_get("owner-a", &work).await.unwrap_err().code(),
        "not_found"
    );
    assert!(store
        .graph_list_filtered("owner-a", None, None, None)
        .await
        .unwrap()["items"]
        .as_array()
        .unwrap()
        .is_empty());
    assert_eq!(
        store
            .graph_events("owner-a", &work, 0, 10)
            .await
            .unwrap_err()
            .code(),
        "not_found"
    );
    let history_after: (i64, i64, i64, i64) = sqlx::query_as(
        "SELECT \
            (SELECT COUNT(*) FROM work_command_receipts WHERE work_id=?), \
            (SELECT COUNT(*) FROM workflow_revisions WHERE work_id=?), \
            (SELECT COUNT(*) FROM workflow_attempts WHERE work_id=?), \
            (SELECT COUNT(*) FROM work_events WHERE work_id=?)",
    )
    .bind(&work)
    .bind(&work)
    .bind(&work)
    .bind(&work)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(history_after.0, history_before.0);
    assert_eq!(history_after.1, history_before.1);
    assert_eq!(history_after.2, history_before.2);
    assert_eq!(history_after.3, history_before.3 + 1);
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM messages WHERE id='message-a'")
            .fetch_one(&pool)
            .await
            .unwrap(),
        1
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM project_workflows WHERE work_id=?")
            .bind(&work)
            .fetch_one(&pool)
            .await
            .unwrap(),
        0
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM work_project_context WHERE work_id=?")
            .bind(&work)
            .fetch_one(&pool)
            .await
            .unwrap(),
        0
    );
}

fn script_graph() -> WorkflowGraph {
    serde_json::from_value(json!({
        "schemaVersion": 4,
        "objective": "Run and validate a typed script workflow",
        "criteria": ["The final result is ready."],
        "validator": {
            "source": "return await validateFinal();",
            "criteria": ["The final result is ready."]
        },
        "maxConcurrency": 1,
        "nodes": [
            {
                "id": "source",
                "capability": "script",
                "script": {"source": "return {value: 'candidate output'};"},
                "validator": {
                    "source": "return await validateSource();",
                    "criteria": ["The source output is a typed object."]
                },
                "instructions": "Produce a typed source value for the consumer.",
                "dependsOn": [],
                "inputs": [],
                "outputs": [],
                "inputSchema": {"type": "object", "properties": {}, "additionalProperties": false},
                "outputSchema": {
                    "type": "object",
                    "properties": {"value": {"type": "string"}},
                    "required": ["value"],
                    "additionalProperties": false
                },
                "arguments": {},
                "timeoutSeconds": 60,
                "maxAttempts": 1
            },
            {
                "id": "consumer",
                "capability": "script",
                "script": {"source": "return {result: input.value};"},
                "validator": {
                    "source": "return await validateConsumer();",
                    "criteria": ["The consumer retained the value."]
                },
                "instructions": "Use the source value to produce a validated result.",
                "dependsOn": ["source"],
                "inputs": [],
                "outputs": [],
                "inputSchema": {
                    "type": "object",
                    "properties": {"value": {"type": "string"}},
                    "required": ["value"],
                    "additionalProperties": false
                },
                "outputSchema": {
                    "type": "object",
                    "properties": {"result": {"type": "string"}},
                    "required": ["result"],
                    "additionalProperties": false
                },
                "arguments": {},
                "timeoutSeconds": 60,
                "maxAttempts": 1
            }
        ],
        "edges": [
            {
                "from": "source",
                "to": "consumer",
                "mappings": [{"fromPointer": "/value", "toPointer": "/value"}]
            }
        ]
    }))
    .unwrap()
}

fn node_validation_report(criterion: &str, node_id: &str, quote: &str, passed: bool) -> String {
    json!({
        "passed": passed,
        "criteria": [{
            "criterion": criterion,
            "passed": passed,
            "evidence": [{"nodeId": node_id, "quote": quote}]
        }],
        "summary": if passed { "validated" } else { "validation failed" }
    })
    .to_string()
}

async fn start_graph(store: &WorkflowStore, graph: WorkflowGraph) -> String {
    let (work, _, created) = create_graph(store, graph).await;
    transition(
        store,
        "owner-a",
        &work,
        GraphAction::Start,
        created["workflowVersion"].as_u64().unwrap(),
    )
    .await
    .unwrap();
    work
}

async fn claim_script(store: &WorkflowStore) -> GraphLaunch {
    let candidate = store
        .graph_ready_scripts(&HashSet::new())
        .await
        .unwrap()
        .unwrap();
    store.graph_claim(candidate).await.unwrap().unwrap()
}

#[tokio::test]
async fn rejected_script_validation_is_durable_and_blocks_dependent_nodes() {
    let (_home, _pool, store) = setup().await;
    let work = start_graph(&store, script_graph()).await;
    let launch = claim_script(&store).await;
    assert_eq!(launch.node.id, "source");
    let candidate = r#"{"value":"candidate output"}"#;
    let report = node_validation_report(
        "The source output is a typed object.",
        "source",
        "candidate output",
        false,
    );

    assert!(!store
        .graph_record_validation(&launch, candidate, &report)
        .await
        .unwrap());
    assert_eq!(
        store
            .graph_finish(&launch, Ok(candidate.into()), false)
            .await
            .unwrap(),
        Some("failed")
    );

    let detail = store.graph_get("owner-a", &work).await.unwrap();
    assert_eq!(detail["state"], "failed");
    assert_eq!(
        detail["attempts"][0]["nodeValidation"],
        serde_json::from_str::<Value>(&report).unwrap()
    );
    assert!(store
        .graph_ready_scripts(&HashSet::new())
        .await
        .unwrap()
        .is_none());
}

#[tokio::test]
async fn script_success_requires_a_persisted_matching_validator_report_and_runs_workflow_script() {
    let (_home, _pool, store) = setup().await;
    let graph = script_graph();
    let workflow_validator_source = graph.validator.as_ref().unwrap().source.clone();
    let work = start_graph(&store, graph).await;

    let source = claim_script(&store).await;
    assert_eq!(source.node.id, "source");
    let candidate = r#"{"value":"candidate output"}"#;
    let report = node_validation_report(
        "The source output is a typed object.",
        "source",
        "candidate output",
        true,
    );
    assert!(store
        .graph_record_validation(&source, candidate, &report)
        .await
        .unwrap());
    assert_eq!(
        store
            .graph_finish(&source, Ok(candidate.into()), false)
            .await
            .unwrap(),
        Some("succeeded")
    );

    let consumer = claim_script(&store).await;
    assert_eq!(consumer.node.id, "consumer");
    let consumer_candidate = r#"{"result":"candidate output"}"#;
    let consumer_report = node_validation_report(
        "The consumer retained the value.",
        "consumer",
        "candidate output",
        true,
    );
    assert!(store
        .graph_record_validation(&consumer, consumer_candidate, &consumer_report)
        .await
        .unwrap());
    store
        .graph_finish(&consumer, Ok(consumer_candidate.into()), false)
        .await
        .unwrap();

    let verify = claim_script(&store).await;
    assert_eq!(verify.node.id, "__verify");
    assert_eq!(
        verify.node.script.as_ref().unwrap().source,
        workflow_validator_source
    );
    assert!(verify.node.validator.is_none());
    assert_eq!(verify.criteria, ["The final result is ready."]);
    let verdict = json!({
        "passed": true,
        "criteria": [{
            "criterion": "The final result is ready.",
            "passed": true,
            "evidence": [{"nodeId": "consumer", "quote": "candidate output"}]
        }],
        "summary": "The final result is ready."
    })
    .to_string();
    store
        .graph_finish(&verify, Ok(verdict), false)
        .await
        .unwrap();

    let detail = store.graph_get("owner-a", &work).await.unwrap();
    assert_eq!(detail["state"], "completed");
    assert_eq!(detail["attempts"][0]["nodeValidation"]["passed"], true);
    assert_eq!(detail["attempts"][1]["nodeValidation"]["passed"], true);
    assert!(detail["attempts"][2]["nodeValidation"].is_null());
}

#[tokio::test]
async fn task_batch_verifier_receives_only_validated_prior_outputs_with_batch_namespaces() {
    let (_home, pool, store) = setup().await;
    let prior_graph = script_graph();
    let prior_graph_json = serde_json::to_string(&prior_graph).unwrap();
    let current_graph = script_graph();
    let current_graph_json = serde_json::to_string(&current_graph).unwrap();
    let prior_work = start_graph(&store, prior_graph).await;

    let source = claim_script(&store).await;
    let prior_source = r#"{"value":"candidate output"}"#;
    assert!(store
        .graph_record_validation(
            &source,
            prior_source,
            &node_validation_report(
                "The source output is a typed object.",
                "source",
                "candidate output",
                true,
            ),
        )
        .await
        .unwrap());
    store
        .graph_finish(&source, Ok(prior_source.into()), false)
        .await
        .unwrap();
    let consumer = claim_script(&store).await;
    let prior_consumer = r#"{"result":"candidate output"}"#;
    assert!(store
        .graph_record_validation(
            &consumer,
            prior_consumer,
            &node_validation_report(
                "The consumer retained the value.",
                "consumer",
                "candidate output",
                true,
            ),
        )
        .await
        .unwrap());
    store
        .graph_finish(&consumer, Ok(prior_consumer.into()), false)
        .await
        .unwrap();
    let prior_verifier = claim_script(&store).await;
    store
        .graph_finish(
            &prior_verifier,
            Err("force a new adaptive batch".into()),
            false,
        )
        .await
        .unwrap();

    // Retire the prior batch before creating a runnable next batch so the
    // scheduler cannot select attempts from both graphs in unspecified order.
    let current_work = start_graph(&store, current_graph).await;
    let now = chrono::Utc::now().to_rfc3339();
    sqlx::query("INSERT INTO tasks(task_id,owner_id,create_command_id,create_payload_digest,version,title,request,criteria_json,project_id,state,created_at,updated_at) VALUES('task-batches','owner-a','create-batches','digest',0,'Batch validation','Test prior outputs','[]','project-a','running',?,?)")
        .bind(&now)
        .bind(&now)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO task_phases(phase_id,owner_id,task_id,ordinal,graph_json,workflow_id,state,created_at,updated_at) VALUES('phase-batches','owner-a','task-batches',0,?,?,'running',?,?)")
        .bind(&prior_graph_json)
        .bind(&prior_work)
        .bind(&now)
        .bind(&now)
        .execute(&pool)
        .await
        .unwrap();
    for (ordinal, workflow_id, graph_json) in [
        (0_i64, prior_work.as_str(), prior_graph_json.as_str()),
        (1_i64, current_work.as_str(), current_graph_json.as_str()),
    ] {
        sqlx::query("INSERT INTO task_script_batches(phase_id,owner_id,task_id,ordinal,workflow_id,graph_json,created_at) VALUES('phase-batches','owner-a','task-batches',?,?,?,?)")
            .bind(ordinal)
            .bind(workflow_id)
            .bind(graph_json)
            .bind(&now)
            .execute(&pool)
            .await
            .unwrap();
    }

    for (node_id, candidate, criterion) in [
        (
            "source",
            r#"{"value":"candidate output"}"#,
            "The source output is a typed object.",
        ),
        (
            "consumer",
            r#"{"result":"candidate output"}"#,
            "The consumer retained the value.",
        ),
    ] {
        let launch = claim_script(&store).await;
        assert_eq!(launch.node.id, node_id);
        assert!(store
            .graph_record_validation(
                &launch,
                candidate,
                &node_validation_report(criterion, node_id, "candidate output", true),
            )
            .await
            .unwrap());
        store
            .graph_finish(&launch, Ok(candidate.into()), false)
            .await
            .unwrap();
    }
    let verifier = claim_script(&store).await;
    assert_eq!(verifier.inputs["outputs"]["batch0_source"], prior_source);
    assert_eq!(
        verifier.inputs["outputs"]["batch0_consumer"],
        prior_consumer
    );
    assert_eq!(
        verifier.inputs["outputs"]["source"],
        r#"{"value":"candidate output"}"#
    );
    let verdict = json!({
        "passed": true,
        "criteria": [{
            "criterion": "The final result is ready.",
            "passed": true,
            "evidence": [{"nodeId": "batch0_consumer", "quote": "candidate output"}]
        }],
        "summary": "The final result is ready."
    })
    .to_string();
    assert_eq!(
        store
            .graph_finish(&verifier, Ok(verdict), false)
            .await
            .unwrap(),
        Some("succeeded")
    );
    assert_eq!(
        store.graph_get("owner-a", &current_work).await.unwrap()["state"],
        "completed"
    );
}

#[tokio::test]
async fn graph_finish_cannot_bypass_script_validation_or_change_its_candidate() {
    let (_home, _pool, store) = setup().await;
    let work = start_graph(&store, script_graph()).await;
    let launch = claim_script(&store).await;
    let candidate = r#"{"value":"candidate output"}"#;
    let changed_candidate = r#"{"value":"different output"}"#;
    let report = node_validation_report(
        "The source output is a typed object.",
        "source",
        "candidate output",
        true,
    );
    assert!(store
        .graph_record_validation(&launch, candidate, &report)
        .await
        .unwrap());
    assert_eq!(
        store
            .graph_finish(&launch, Ok(changed_candidate.into()), false)
            .await
            .unwrap(),
        Some("failed")
    );
    assert_eq!(
        store.graph_get("owner-a", &work).await.unwrap()["state"],
        "failed"
    );
}

#[tokio::test]
async fn script_candidate_without_a_durable_validator_report_cannot_succeed() {
    let (_home, _pool, store) = setup().await;
    let work = start_graph(&store, script_graph()).await;
    let launch = claim_script(&store).await;
    let candidate = r#"{"value":"candidate output"}"#;

    assert_eq!(
        store
            .graph_finish(&launch, Ok(candidate.into()), false)
            .await
            .unwrap(),
        Some("failed")
    );
    let detail = store.graph_get("owner-a", &work).await.unwrap();
    assert_eq!(detail["state"], "failed");
    assert_eq!(detail["attempts"][0]["nodeValidation"], Value::Null);
}

#[tokio::test]
async fn task_project_binding_is_atomic_and_part_of_create_identity() {
    let (_home, pool, store) = setup().await;
    let command = command(GraphAction::Create, 0, Some(graph()));
    let mut bound = admission();
    bound.project_id = Some("missing-project");
    assert!(store
        .graph_command("owner-a", "bound-task", &command, Some(bound), None)
        .await
        .is_err());
    assert!(store.graph_get("owner-a", "bound-task").await.is_err());
    sqlx::query("INSERT INTO projects(id,name,created_at,updated_at) VALUES('project-a','A','now','now'),('project-b','B','now','now')")
        .execute(&pool).await.unwrap();
    let binding = || {
        let mut a = admission();
        a.project_id = Some("project-a");
        a
    };
    let created = store
        .graph_command("owner-a", "bound-task", &command, Some(binding()), None)
        .await
        .unwrap();
    assert_eq!(created["replayed"], false);
    assert_eq!(
        store.graph_get("owner-a", "bound-task").await.unwrap()["projectId"],
        "project-a"
    );
    assert_eq!(
        store
            .graph_command("owner-a", "bound-task", &command, Some(binding()), None)
            .await
            .unwrap()["replayed"],
        true
    );
    let mut changed = binding();
    changed.project_id = Some("project-b");
    assert!(store
        .graph_command("owner-a", "bound-task", &command, Some(changed), None)
        .await
        .is_err());
}

#[tokio::test]
async fn task_filters_precede_limit_and_use_the_current_revision() {
    let (_home, pool, store) = setup().await;
    sqlx::query(
        "INSERT INTO projects(id,name,created_at,updated_at) VALUES('project-a','A','now','now')",
    )
    .execute(&pool)
    .await
    .unwrap();
    let create = command(GraphAction::Create, 0, Some(graph()));
    let mut a = admission();
    a.project_id = Some("project-a");
    store
        .graph_command("owner-a", "old-task", &create, Some(a), None)
        .await
        .unwrap();
    let mut revised = graph();
    revised.nodes.truncate(1);
    revised.edges.clear();
    store
        .graph_command(
            "owner-a",
            "old-task",
            &command(GraphAction::Revise, 1, Some(revised)),
            None,
            None,
        )
        .await
        .unwrap();
    for _ in 0..205 {
        create_graph(&store, graph()).await;
    }
    let all = store
        .graph_list_filtered("owner-a", None, None, None)
        .await
        .unwrap();
    assert_eq!(all["items"].as_array().unwrap().len(), 200);
    let filtered = store
        .graph_list_filtered("owner-a", None, Some("project-a"), None)
        .await
        .unwrap();
    assert_eq!(filtered["items"].as_array().unwrap().len(), 1);
    assert_eq!(filtered["items"][0]["workflowId"], "old-task");
    assert_eq!(filtered["items"][0]["nodeCount"], 1);
}

#[tokio::test]
async fn task_legacy_receipt_replay_recovers_binding_without_accepting_changes() {
    let (_home, pool, store) = setup().await;
    sqlx::query("INSERT INTO projects(id,name,created_at,updated_at) VALUES('project-a','A','now','now'),('project-b','B','now','now')")
        .execute(&pool).await.unwrap();
    let create = command(GraphAction::Create, 0, Some(graph()));
    store
        .graph_command("owner-a", "legacy-task", &create, Some(admission()), None)
        .await
        .unwrap();
    let mut bound = admission();
    bound.project_id = Some("project-a");
    let replay = store
        .graph_command("owner-a", "legacy-task", &create, Some(bound), None)
        .await
        .unwrap();
    assert_eq!(replay["replayed"], true);
    assert_eq!(
        store.graph_get("owner-a", "legacy-task").await.unwrap()["projectId"],
        "project-a"
    );
    let mut changed = admission();
    changed.project_id = Some("project-b");
    assert!(store
        .graph_command("owner-a", "legacy-task", &create, Some(changed), None)
        .await
        .is_err());
    let mut altered = create.clone();
    altered.graph.as_mut().unwrap().objective = "changed".into();
    let mut bound = admission();
    bound.project_id = Some("project-a");
    assert!(store
        .graph_command("owner-a", "legacy-task", &altered, Some(bound), None)
        .await
        .is_err());
}

#[tokio::test]
async fn task_cancellation_fences_an_already_selected_script_candidate() {
    let (_home, pool, store) = setup().await;
    let graph = script_graph();
    let encoded = serde_json::to_string(&graph).unwrap();
    let work = start_graph(&store, graph).await;
    let now = chrono::Utc::now().to_rfc3339();
    sqlx::query("INSERT INTO tasks(task_id,owner_id,create_command_id,create_payload_digest,version,title,request,criteria_json,project_id,state,created_at,updated_at) VALUES('cancel-race','owner-a','cancel-race','digest',0,'Cancel','Cancel before claim','[]','project-a','running',?,?)").bind(&now).bind(&now).execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO task_phases(phase_id,owner_id,task_id,ordinal,graph_json,workflow_id,state,created_at,updated_at) VALUES('cancel-race-phase','owner-a','cancel-race',0,?,?,'running',?,?)").bind(encoded).bind(&work).bind(&now).bind(&now).execute(&pool).await.unwrap();
    let candidate = store
        .graph_ready_scripts(&HashSet::new())
        .await
        .unwrap()
        .unwrap();
    sqlx::query("UPDATE tasks SET state='cancelling' WHERE task_id='cancel-race'")
        .execute(&pool)
        .await
        .unwrap();
    assert!(store.graph_claim(candidate).await.unwrap().is_none());
    assert!(
        store.graph_get("owner-a", &work).await.unwrap()["attempts"]
            .as_array()
            .unwrap()
            .is_empty(),
        "cancellation must stop admission before any attempt is created"
    );
}

#[tokio::test]
async fn workflow_attempt_limit_counts_recorded_attempts() {
    let (_home, pool, store) = setup().await;
    let (work, _, created) = create_graph(&store, graph()).await;
    sqlx::raw_sql("DROP TRIGGER works_admission_immutable")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query(
        "UPDATE works SET budget_limits_json=json_set(budget_limits_json,'$.max_attempts',1) \
         WHERE work_id=?",
    )
    .bind(&work)
    .execute(&pool)
    .await
    .unwrap();
    transition(
        &store,
        "owner-a",
        &work,
        GraphAction::Start,
        created["workflowVersion"].as_u64().unwrap(),
    )
    .await
    .unwrap();
    let first = claim(&store).await.unwrap().unwrap();
    store
        .graph_finish(&first, Err("provider failed".into()), false)
        .await
        .unwrap();
    let failed = store.graph_get("owner-a", &work).await.unwrap();
    assert_eq!(failed["reason"], "node_failed", "{failed}");
    transition(
        &store,
        "owner-a",
        &work,
        GraphAction::Retry,
        failed["workflowVersion"].as_u64().unwrap(),
    )
    .await
    .unwrap();
    assert!(claim(&store).await.unwrap().is_none());
    let detail = store.graph_get("owner-a", &work).await.unwrap();
    assert_eq!(detail["state"], "failed", "{detail}");
    assert_eq!(detail["reason"], "attempt_limit_reached", "{detail}");
    assert_eq!(detail["attempts"].as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn workflow_spent_usd_sums_its_trace_span_costs() {
    let (_home, pool, store) = setup().await;
    let (work, _, _) = create_graph(&store, graph()).await;
    for (span, cost) in [("call-a", 300_000), ("call-b", 200_000)] {
        sqlx::query(
            "INSERT INTO trace_spans (span_id,trace_id,kind,name,status,workflow_id,cost_micro_usd, \
             started_at,created_at) VALUES (?,'trace','llm_call','llm_call','ok',?,?,'t','t')",
        )
        .bind(span)
        .bind(&work)
        .bind(cost)
        .execute(&pool)
        .await
        .unwrap();
    }
    let detail = store.graph_get("owner-a", &work).await.unwrap();
    assert_eq!(detail["spentUsd"], 0.5, "{detail}");
    assert!(detail.get("budgetUsd").is_none(), "{detail}");
}

#[test]
fn stored_limit_snapshots_with_removed_budget_fields_still_decode() {
    let stored = json!({
        "id": "workflow_default", "max_attempts": 128, "max_tokens": 4_194_304,
        "max_wall_time_seconds": 86_400, "max_planning_attempts": 1,
        "max_active_processes": 4, "max_workflow_nodes": 32, "max_output_bytes": 65_536,
        "max_artifact_bytes": 2_097_152, "max_cost_usd": 5.0
    });
    let limits: rushdino_common::WorkflowLimits = serde_json::from_value(stored).unwrap();
    assert_eq!(limits.max_attempts, 128);
    assert_eq!(limits.max_workflow_nodes, 32);
}

#[tokio::test]
async fn dispatcher_fails_a_retired_v2_work_and_still_dispatches_v4_work() {
    let (_home, pool, store) = setup().await;
    let retired = start_graph(&store, graph()).await;
    let current = start_graph(&store, graph()).await;
    // Admission refuses version 2, so the stored revision is written directly.
    let legacy = json!({
        "schemaVersion": 2,
        "objective": "A legacy agent summary",
        "criteria": ["Summarize the notes"],
        "maxConcurrency": 1,
        "nodes": [{
            "id": "summary", "capability": "agent", "instructions": "Summarize the notes.",
            "dependsOn": [], "inputs": [], "outputs": ["summary"],
            "timeoutSeconds": 60, "maxAttempts": 1
        }]
    });
    let legacy_graph: WorkflowGraph = serde_json::from_value(legacy.clone()).unwrap();
    let revision = uuid::Uuid::new_v4().to_string();
    sqlx::query("INSERT INTO workflow_revisions (revision_id,owner_id,work_id,ordinal,graph_json,graph_digest,created_at) VALUES (?,'owner-a',?,2,?,?,?)")
        .bind(&revision)
        .bind(&retired)
        .bind(legacy.to_string())
        .bind(rushdino_common::orchestration::workflow_graph_digest(&legacy_graph).unwrap())
        .bind(now_rfc3339_millis())
        .execute(&pool)
        .await
        .unwrap();
    // The retired work sorts first so the pass meets it before the v4 work.
    sqlx::query(
        "UPDATE works SET revision_id=?,updated_at='2000-01-01T00:00:00.000Z' WHERE work_id=?",
    )
    .bind(&revision)
    .bind(&retired)
    .execute(&pool)
    .await
    .unwrap();

    let launch = claim(&store).await.unwrap().unwrap();
    assert_eq!(launch.workflow_id, current);
    assert_eq!(launch.node.id, "collect");
    let failed = store.graph_get("owner-a", &retired).await.unwrap();
    assert_eq!(failed["state"], "failed", "{failed}");
    assert_eq!(failed["reason"], "graph_schema_retired", "{failed}");
    assert!(failed["attempts"].as_array().unwrap().is_empty());
}
