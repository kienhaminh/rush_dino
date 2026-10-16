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
    store.graph_claim(candidate, None).await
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
    let launch = store.graph_claim(first, None).await.unwrap().unwrap();
    assert!(store.graph_claim(duplicate, None).await.unwrap().is_none());
    store
        .graph_finish(&launch, Ok(("evidence".into(), Some((10, 2)))), false)
        .await
        .unwrap();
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
    assert!(store.graph_claim(ready, None).await.unwrap().is_none());
    let paused = store.graph_get("owner-a", &work).await.unwrap();
    assert_eq!(paused["attempts"].as_array().unwrap().len(), 1);
    let budget = store.budget_summary("owner-a", &work).await.unwrap();
    assert_eq!(budget["attemptsConsumed"], 1, "{budget}");
    assert_eq!(budget["activeProcesses"], 0, "{budget}");
}

fn graph() -> WorkflowGraph {
    use rushdino_common::orchestration::{WorkflowGraphCapability::Agent, WorkflowNode};
    WorkflowGraph {
        validator: None,
        input: serde_json::json!({}),
        input_schema: None,
        edges: Vec::new(),
        schema_version: 2,
        objective: "Prepare an evidence-based summary".into(),
        criteria: vec![
            "Cover the supplied evidence".into(),
            "State a supported conclusion".into(),
        ],
        max_concurrency: 2,
        specs: Vec::new(),
        nodes: vec![
            WorkflowNode {
                script: None,
                validator: None,
                function: None,
                input_schema: None,
                output_schema: None,
                arguments: serde_json::json!({}),
                id: "collect".into(),
                capability: Agent,
                agent_id: None,
                instructions: "Collect evidence from the source material.".into(),
                depends_on: vec![],
                inputs: vec![],
                outputs: vec!["source-notes".into()],
                timeout_seconds: 120,
                max_attempts: 2,
                covers: Vec::new(),
            },
            WorkflowNode {
                script: None,
                validator: None,
                function: None,
                input_schema: None,
                output_schema: None,
                arguments: serde_json::json!({}),
                id: "left".into(),
                capability: Agent,
                agent_id: None,
                instructions: "Summarize the first evidence group.".into(),
                depends_on: vec!["collect".into()],
                inputs: vec!["source-notes".into()],
                outputs: vec!["left-summary".into()],
                timeout_seconds: 120,
                max_attempts: 2,
                covers: Vec::new(),
            },
            WorkflowNode {
                script: None,
                validator: None,
                function: None,
                input_schema: None,
                output_schema: None,
                arguments: serde_json::json!({}),
                id: "right".into(),
                capability: Agent,
                agent_id: None,
                instructions: "Summarize the second evidence group.".into(),
                depends_on: vec!["collect".into()],
                inputs: vec!["source-notes".into()],
                outputs: vec!["right-summary".into()],
                timeout_seconds: 120,
                max_attempts: 2,
                covers: Vec::new(),
            },
            WorkflowNode {
                script: None,
                validator: None,
                function: None,
                input_schema: None,
                output_schema: None,
                arguments: serde_json::json!({}),
                id: "synthesize".into(),
                capability: Agent,
                agent_id: None,
                instructions: "Join both summaries and check the criteria.".into(),
                depends_on: vec!["left".into(), "right".into()],
                inputs: vec!["left-summary".into(), "right-summary".into()],
                outputs: vec!["final-summary".into()],
                timeout_seconds: 180,
                max_attempts: 1,
                covers: Vec::new(),
            },
        ],
    }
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
    assert_eq!(collect.inputs["outputs"], json!({}));
    store
        .graph_finish(&collect, Ok(("source notes".into(), Some((10, 0)))), false)
        .await
        .unwrap();

    let left = claim(&store).await.unwrap().unwrap();
    let right = claim(&store).await.unwrap().unwrap();
    assert_eq!(
        (left.node.id.as_str(), right.node.id.as_str()),
        ("left", "right")
    );
    assert_eq!(left.inputs["outputs"]["source-notes"], "source notes");
    assert_eq!(right.inputs["outputs"]["source-notes"], "source notes");
    store
        .graph_finish(&left, Ok(("left details".into(), Some((12, 0)))), false)
        .await
        .unwrap();
    assert!(claim(&store).await.unwrap().is_none());
    store
        .graph_finish(&right, Ok(("right details".into(), Some((12, 0)))), false)
        .await
        .unwrap();

    let synthesize = claim(&store).await.unwrap().unwrap();
    assert_eq!(synthesize.node.id, "synthesize");
    assert_eq!(synthesize.inputs["outputs"]["left-summary"], "left details");
    assert_eq!(
        synthesize.inputs["outputs"]["right-summary"],
        "right details"
    );
    store
        .graph_finish(
            &synthesize,
            Ok(("combined evidence".into(), Some((15, 0)))),
            false,
        )
        .await
        .unwrap();

    let verify = claim(&store).await.unwrap().unwrap();
    assert_eq!(verify.node.id, "__verify");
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
        .graph_finish(&verify, Ok((result, Some((5, 0)))), false)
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

    store
        .graph_finish(&launch, Ok(("source notes".into(), Some((10, 0)))), false)
        .await
        .unwrap();
    let cancelled = store.graph_get("owner-a", &work).await.unwrap();
    assert_eq!(cancelled["state"], "cancelled");
    assert_eq!(cancelled["reason"], "cancelled_by_operator");
}

#[tokio::test]
async fn crash_recovery_keeps_unknown_attempt_and_its_budget_hold() {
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
    let reservation_status: String = sqlx::query_scalar(
        "SELECT status FROM work_budget_ledger WHERE work_id=? AND reservation_id=?",
    )
    .bind(&work)
    .bind(&launch.attempt_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    let recovered = store.graph_get("owner-a", &work).await.unwrap();
    let budget = store.budget_summary("owner-a", &work).await.unwrap();
    assert_eq!(attempt_status, "unknown");
    assert_eq!(reservation_status, "unknown");
    assert_eq!(budget["tokensReserved"], NODE_TOKEN_LIMIT);
    assert_eq!(budget["tokensUnknown"], true);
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
        store.graph_list("owner-a", None).await.unwrap()["items"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert!(store.graph_list("owner-b", None).await.unwrap()["items"]
        .as_array()
        .unwrap()
        .is_empty());
}

#[tokio::test]
async fn cancellation_preflight_releases_budget_and_preserves_cancel() {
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
    let status: String =
        sqlx::query_scalar("SELECT status FROM work_budget_ledger WHERE reservation_id=?")
            .bind(&launch.attempt_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(status, "released");
}

#[tokio::test]
async fn failed_verifier_retry_is_bounded_and_deadline_cannot_be_revived() {
    let (_home, pool, store) = setup().await;
    let mut workflow = graph();
    workflow.nodes.truncate(1);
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
    store
        .graph_finish(&first, Ok(("evidence".into(), Some((10, 0)))), false)
        .await
        .unwrap();
    let verifier = claim(&store).await.unwrap().unwrap();
    store
        .graph_finish(
            &verifier,
            Ok(("not valid evidence".into(), Some((10, 0)))),
            false,
        )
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
    store
        .graph_finish(&retry, Ok((output, Some((10, 0)))), false)
        .await
        .unwrap();
    let ended = store.graph_get("owner-a", &work).await.unwrap();
    assert_eq!(ended["state"], "failed");
    assert_eq!(ended["reason"], "deadline_expired");
    assert!(!ended["availableActions"]
        .as_array()
        .unwrap()
        .contains(&json!("retry")));
}

#[test]
fn verification_requires_quotes_from_the_supplied_output() {
    let criteria = vec!["Accurate summary".to_owned()];
    let inputs = json!({"outputs":{"draft":"Version 2 launches Friday."}});
    let mut verdict = json!({"passed":true,"summary":"Ready","criteria":[{"criterion":"Accurate summary","passed":true,"evidence":[{"nodeId":"draft","quote":"Version 2 launches Friday."}]}]});
    assert!(super::dispatch::verification_passed(
        &verdict.to_string(),
        &criteria,
        &inputs
    ));
    verdict["criteria"][0]["evidence"][0]["quote"] = json!("It launches Monday.");
    assert!(!super::dispatch::verification_passed(
        &verdict.to_string(),
        &criteria,
        &inputs
    ));
    verdict["criteria"][0]["evidence"][0]["quote"] = json!("Version 2 launches Friday.");
    verdict["criteria"][0]["evidence"][0]["nodeId"] = json!("unknown");
    assert!(!super::dispatch::verification_passed(
        &verdict.to_string(),
        &criteria,
        &inputs
    ));
}

#[test]
fn verification_follows_the_evidenced_criteria_not_a_contradicting_overall_flag() {
    let criteria = vec!["Gap reported".to_owned()];
    let inputs = json!({"outputs":{"check":"The no-modifications gap remains."}});
    let mut verdict = json!({"passed":false,"summary":"Gap stays open","criteria":[{"criterion":"Gap reported","passed":true,"evidence":[{"nodeId":"check","quote":"The no-modifications gap remains."}]}]});
    assert!(super::dispatch::verification_passed(
        &verdict.to_string(),
        &criteria,
        &inputs
    ));
    verdict["criteria"][0]["passed"] = json!(false);
    verdict["passed"] = json!(true);
    assert!(!super::dispatch::verification_passed(
        &verdict.to_string(),
        &criteria,
        &inputs
    ));
}

#[test]
fn verification_quotes_tolerate_case_spacing_and_json_escapes_but_not_new_words() {
    let criteria = vec!["Gap reported".to_owned()];
    let inputs = json!({"outputs":{"check":"{\"summary\":\"The required\\nevidence is \\\"missing\\\".\"}"}});
    let verdict = |quote: &str| {
        json!({"passed":true,"summary":"Ready","criteria":[{"criterion":"Gap reported","passed":true,"evidence":[{"nodeId":"check","quote":quote}]}]}).to_string()
    };
    for quote in [
        "the required evidence",
        "The  required\nevidence",
        "evidence is \"missing\"",
    ] {
        assert!(
            super::dispatch::verification_passed(&verdict(quote), &criteria, &inputs),
            "{quote}"
        );
    }
    for quote in ["the required proof", "No Project files are modified."] {
        assert!(
            !super::dispatch::verification_passed(&verdict(quote), &criteria, &inputs),
            "{quote}"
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
    let budget = store.budget_summary("owner-a", &work).await.unwrap();
    assert_eq!(budget["tokensReserved"], NODE_TOKEN_LIMIT);
    assert_eq!(budget["tokensUnknown"], true);
    assert_eq!(budget["activeProcesses"], 0);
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

    let history_before: (i64, i64, i64, i64, i64) = sqlx::query_as(
        "SELECT \
            (SELECT COUNT(*) FROM work_command_receipts WHERE work_id=?), \
            (SELECT COUNT(*) FROM workflow_revisions WHERE work_id=?), \
            (SELECT COUNT(*) FROM workflow_attempts WHERE work_id=?), \
            (SELECT COUNT(*) FROM work_budget_ledger WHERE work_id=?), \
            (SELECT COUNT(*) FROM work_events WHERE work_id=?)",
    )
    .bind(&work)
    .bind(&work)
    .bind(&work)
    .bind(&work)
    .bind(&work)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert!(history_before.2 > 0 && history_before.3 > 0);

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
    assert!(store.graph_list("owner-a", None).await.unwrap()["items"]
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
    let history_after: (i64, i64, i64, i64, i64) = sqlx::query_as(
        "SELECT \
            (SELECT COUNT(*) FROM work_command_receipts WHERE work_id=?), \
            (SELECT COUNT(*) FROM workflow_revisions WHERE work_id=?), \
            (SELECT COUNT(*) FROM workflow_attempts WHERE work_id=?), \
            (SELECT COUNT(*) FROM work_budget_ledger WHERE work_id=?), \
            (SELECT COUNT(*) FROM work_events WHERE work_id=?)",
    )
    .bind(&work)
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
    assert_eq!(history_after.3, history_before.3);
    assert_eq!(history_after.4, history_before.4 + 1);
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
    store.graph_claim(candidate, None).await.unwrap().unwrap()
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
            .graph_finish(&launch, Ok((candidate.into(), Some((0, 0)))), false)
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
    assert_eq!(
        store.budget_summary("owner-a", &work).await.unwrap()["tokensReserved"],
        0
    );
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
            .graph_finish(&source, Ok((candidate.into(), Some((0, 0)))), false)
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
        .graph_finish(
            &consumer,
            Ok((consumer_candidate.into(), Some((0, 0)))),
            false,
        )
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
        .graph_finish(&verify, Ok((verdict, Some((0, 0)))), false)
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
        .graph_finish(&source, Ok((prior_source.into(), Some((0, 0)))), false)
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
        .graph_finish(&consumer, Ok((prior_consumer.into(), Some((0, 0)))), false)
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
        let quote = if node_id == "source" {
            "candidate output"
        } else {
            "candidate output"
        };
        assert!(store
            .graph_record_validation(
                &launch,
                candidate,
                &node_validation_report(criterion, node_id, quote, true),
            )
            .await
            .unwrap());
        store
            .graph_finish(&launch, Ok((candidate.into(), Some((0, 0)))), false)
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
            .graph_finish(&verifier, Ok((verdict, Some((0, 0)))), false)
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
            .graph_finish(&launch, Ok((changed_candidate.into(), Some((0, 0)))), false)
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
            .graph_finish(&launch, Ok((candidate.into(), Some((0, 0)))), false)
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
async fn task_filters_precede_limit_and_use_current_revision_agents() {
    let (_home, pool, store) = setup().await;
    sqlx::query(
        "INSERT INTO projects(id,name,created_at,updated_at) VALUES('project-a','A','now','now')",
    )
    .execute(&pool)
    .await
    .unwrap();
    let mut assigned = graph();
    assigned.nodes[0].agent_id = Some("old-agent".into());
    let create = command(GraphAction::Create, 0, Some(assigned.clone()));
    let mut a = admission();
    a.project_id = Some("project-a");
    store
        .graph_command("owner-a", "old-task", &create, Some(a), None)
        .await
        .unwrap();
    assigned.nodes[0].agent_id = Some("current-agent".into());
    store
        .graph_command(
            "owner-a",
            "old-task",
            &command(GraphAction::Revise, 1, Some(assigned)),
            None,
            None,
        )
        .await
        .unwrap();
    for _ in 0..205 {
        create_graph(&store, graph()).await;
    }
    let all = store.graph_list("owner-a", None).await.unwrap();
    assert_eq!(all["items"].as_array().unwrap().len(), 200);
    let filtered = store
        .graph_list_filtered("owner-a", None, Some("project-a"), Some("current-agent"))
        .await
        .unwrap();
    assert_eq!(filtered["items"].as_array().unwrap().len(), 1);
    assert_eq!(filtered["items"][0]["workflowId"], "old-task");
    assert_eq!(filtered["items"][0]["nodeCount"], 4);
    assert!(store
        .graph_list_filtered("owner-a", None, None, Some("old-agent"))
        .await
        .unwrap()["items"]
        .as_array()
        .unwrap()
        .is_empty());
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
    assert!(store.graph_claim(candidate, None).await.unwrap().is_none());
    assert!(
        store.graph_get("owner-a", &work).await.unwrap()["attempts"]
            .as_array()
            .unwrap()
            .is_empty(),
        "cancellation must stop admission before any attempt or reservation is created"
    );
}

fn per_token_price(_: &str, _: &str, prompt: u64, completion: u64) -> Option<f64> {
    Some((prompt + completion) as f64 / 1_000_000.0)
}

async fn spend_ledger(pool: &sqlx::SqlitePool) -> rushdino_agent::spend::SpendLedger {
    rushdino_agent::spend::SpendLedger::new(
        pool.clone(),
        rushdino_common::config::LimitsConfig::default(),
        per_token_price,
        std::sync::Arc::new(
            rushdino_agent::safety::KillSwitch::load(pool.clone())
                .await
                .unwrap(),
        ),
    )
}

fn priced_call(
    id: &str,
    origin: rushdino_agent::spend::Origin,
    source: &str,
    tokens: u64,
) -> rushdino_agent::spend::SpendRequest {
    rushdino_agent::spend::SpendRequest {
        reservation_id: id.into(),
        origin,
        source_id: Some(source.into()),
        provider: "openai".into(),
        model: "priced".into(),
        subscription: false,
        prompt_tokens: tokens,
        completion_tokens: 0,
    }
}

async fn settle_tokens(spend: &rushdino_agent::spend::SpendLedger, id: &str, tokens: u64) {
    spend
        .settle(
            id,
            rushdino_agent::spend::Settlement::Finished {
                usage: Some((tokens, 0)),
            },
        )
        .await
        .unwrap();
}

#[tokio::test]
async fn workflow_reservations_are_not_capped_by_tokens() {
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
    let mut tx = pool.begin().await.unwrap();
    for index in 0..8 {
        let request = super::super::ReservationRequest {
            reservation_id: format!("session-{index}"),
            kind: "graph_node".into(),
            tokens: 1_048_576,
            estimated_cost_usd: None,
            process_slots: 0,
            planning: false,
            deadline: chrono::Utc::now() + chrono::Duration::seconds(60),
        };
        super::super::ledger::reserve_tx(&mut tx, "owner-a", &work, &request)
            .await
            .unwrap();
    }
}

#[tokio::test]
async fn priced_task_and_workflow_calls_are_metered_without_a_usd_budget() {
    use rushdino_agent::spend::{Decision, Origin};
    let (_home, pool, store) = setup().await;
    let (work, _, _) = create_graph(&store, graph()).await;
    let at = now_rfc3339_millis();
    sqlx::query("INSERT INTO tasks (task_id,owner_id,create_command_id,create_payload_digest,version,title,request,criteria_json,project_id,state,created_at,updated_at) VALUES ('task-a','owner-a','create-a','digest',1,'Title','Request','[]','project-a','running',?,?)")
        .bind(&at).bind(&at).execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO task_phases (phase_id,owner_id,task_id,ordinal,workflow_id,state,created_at,updated_at) VALUES ('phase-a','owner-a','task-a',0,?,'running',?,?)")
        .bind(&work).bind(&at).bind(&at).execute(&pool).await.unwrap();
    let spend = spend_ledger(&pool).await;

    for (id, origin, source, tokens) in [
        ("planner", Origin::Task, "task-a", 600_000),
        ("node", Origin::WorkflowNode, work.as_str(), 300_000),
        ("replan", Origin::Task, "task-a", 200_000),
        ("next-node", Origin::WorkflowNode, work.as_str(), 200_000),
    ] {
        let call = priced_call(id, origin, source, tokens);
        assert_eq!(spend.reserve(&call).await.unwrap(), Decision::Allow, "{id}");
        settle_tokens(&spend, id, tokens).await;
    }
    let detail = store.graph_get("owner-a", &work).await.unwrap();
    assert_eq!(detail["spentUsd"], 0.5, "{detail}");
    assert!(detail.get("budgetUsd").is_none(), "{detail}");
    let settled: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM spend_ledger WHERE status='completed' AND actual_cost_micro_usd > 0",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(settled, 4);
}

#[test]
fn stored_budget_snapshots_with_token_ceilings_still_decode() {
    let stored = json!({
        "id": "workflow_default", "max_attempts": 128, "max_tokens": 4_194_304,
        "max_wall_time_seconds": 86_400, "max_planning_attempts": 1,
        "max_active_processes": 4, "max_workflow_nodes": 32, "max_output_bytes": 65_536,
        "max_artifact_bytes": 2_097_152
    });
    let budget: rushdino_common::PilotBudget = serde_json::from_value(stored).unwrap();
    assert_eq!(budget.max_tokens, 4_194_304);
}
