use super::*;

use crate::orchestration::work_store::WorkStore;
use serde_json::json;
use tempfile::TempDir;

async fn setup() -> (TempDir, sqlx::SqlitePool, WorkStore) {
    let home = tempfile::tempdir().unwrap();
    let pool = rushdino_common::db::init_pool(&home.path().join("graphs.db"))
        .await
        .unwrap();
    rushdino_common::db::run_migrations(&pool).await.unwrap();
    // Exercise the tables and immutable triggers on every test's fresh database.
    sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM orchestration_graph_revisions")
        .fetch_one(&pool)
        .await
        .unwrap();
    let store = WorkStore::new(pool.clone());
    (home, pool, store)
}

fn graph() -> WorkflowGraph {
    use rushdino_common::orchestration::{WorkflowGraphCapability::Agent, WorkflowNode};
    WorkflowGraph {
        schema_version: 2,
        objective: "Prepare an evidence-based summary".into(),
        criteria: vec![
            "Cover the supplied evidence".into(),
            "State a supported conclusion".into(),
        ],
        max_concurrency: 2,
        nodes: vec![
            WorkflowNode {
                id: "collect".into(),
                capability: Agent,
                agent_id: None,
                instructions: "Collect evidence from the source material.".into(),
                depends_on: vec![],
                inputs: vec![],
                outputs: vec!["source-notes".into()],
                timeout_seconds: 120,
                max_attempts: 2,
            },
            WorkflowNode {
                id: "left".into(),
                capability: Agent,
                agent_id: None,
                instructions: "Summarize the first evidence group.".into(),
                depends_on: vec!["collect".into()],
                inputs: vec!["source-notes".into()],
                outputs: vec!["left-summary".into()],
                timeout_seconds: 120,
                max_attempts: 2,
            },
            WorkflowNode {
                id: "right".into(),
                capability: Agent,
                agent_id: None,
                instructions: "Summarize the second evidence group.".into(),
                depends_on: vec!["collect".into()],
                inputs: vec!["source-notes".into()],
                outputs: vec!["right-summary".into()],
                timeout_seconds: 120,
                max_attempts: 2,
            },
            WorkflowNode {
                id: "synthesize".into(),
                capability: Agent,
                agent_id: None,
                instructions: "Join both summaries and check the criteria.".into(),
                depends_on: vec!["left".into(), "right".into()],
                inputs: vec!["left-summary".into(), "right-summary".into()],
                outputs: vec!["final-summary".into()],
                timeout_seconds: 180,
                max_attempts: 1,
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
    }
}

fn admission() -> GraphAdmission<'static> {
    GraphAdmission {
        conversation_id: "conversation-a",
        source_run_id: Some("run-a"),
        provider_profile_id: "provider-a",
        model: "model-a",
    }
}

async fn create_graph(store: &WorkStore, graph: WorkflowGraph) -> (String, GraphCommand, Value) {
    let work = format!("work_{}", uuid::Uuid::new_v4());
    let command = command(GraphAction::Create, 0, Some(graph));
    let response = store
        .graph_command("owner-a", &work, &command, Some(admission()))
        .await
        .unwrap();
    (work, command, response)
}

async fn transition(
    store: &WorkStore,
    owner: &str,
    work: &str,
    action: GraphAction,
    expected_version: u64,
) -> Result<Value, StoreError> {
    let command = command(action, expected_version, None);
    store.graph_command(owner, work, &command, None).await
}

#[tokio::test]
async fn fresh_migrations_create_graph_tables_and_create_replay_revision_is_immutable() {
    let (_home, pool, store) = setup().await;
    assert!(store.coding_queue().await.unwrap().is_empty());
    let original_graph = graph();
    let (work, create, first) = create_graph(&store, original_graph.clone()).await;
    assert!(
        store.coding_queue().await.unwrap().is_empty(),
        "pilot dispatcher must not claim a graph draft"
    );
    assert_eq!(first["workVersion"], 1);
    assert_eq!(first["revisionId"].as_str().unwrap().len(), 36);

    let replay = store
        .graph_command("owner-a", &work, &create, Some(admission()))
        .await
        .unwrap();
    assert_eq!(replay["replayed"], true);
    assert_eq!(replay["revisionId"], first["revisionId"]);
    let revision_count: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM orchestration_graph_revisions WHERE work_id=?")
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
        current["workVersion"].as_u64().unwrap(),
        Some(revised_graph.clone()),
    );
    let revised = store
        .graph_command("owner-a", &work, &revise, None)
        .await
        .unwrap();
    assert_ne!(revised["revisionId"], first["revisionId"]);

    let old_revision: String = first["revisionId"].as_str().unwrap().to_owned();
    let old_graph_json: String = sqlx::query_scalar(
        "SELECT graph_json FROM orchestration_graph_revisions WHERE revision_id=?",
    )
    .bind(&old_revision)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(
        serde_json::from_str::<WorkflowGraph>(&old_graph_json).unwrap(),
        original_graph
    );
    let mutation =
        sqlx::query("UPDATE orchestration_graph_revisions SET graph_json='{}' WHERE revision_id=?")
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
        created["workVersion"].as_u64().unwrap(),
    )
    .await
    .unwrap();

    let collect = store.graph_claim().await.unwrap().unwrap();
    assert_eq!(collect.node.id, "collect");
    assert_eq!(collect.inputs["outputs"], json!({}));
    store
        .graph_finish(&collect, Ok(("source notes".into(), Some(10))), false)
        .await
        .unwrap();

    let left = store.graph_claim().await.unwrap().unwrap();
    let right = store.graph_claim().await.unwrap().unwrap();
    assert_eq!(
        (left.node.id.as_str(), right.node.id.as_str()),
        ("left", "right")
    );
    assert_eq!(left.inputs["outputs"]["source-notes"], "source notes");
    assert_eq!(right.inputs["outputs"]["source-notes"], "source notes");
    store
        .graph_finish(&left, Ok(("left details".into(), Some(12))), false)
        .await
        .unwrap();
    assert!(store.graph_claim().await.unwrap().is_none());
    store
        .graph_finish(&right, Ok(("right details".into(), Some(12))), false)
        .await
        .unwrap();

    let synthesize = store.graph_claim().await.unwrap().unwrap();
    assert_eq!(synthesize.node.id, "synthesize");
    assert_eq!(synthesize.inputs["outputs"]["left-summary"], "left details");
    assert_eq!(
        synthesize.inputs["outputs"]["right-summary"],
        "right details"
    );
    store
        .graph_finish(
            &synthesize,
            Ok(("combined evidence".into(), Some(15))),
            false,
        )
        .await
        .unwrap();

    let verify = store.graph_claim().await.unwrap().unwrap();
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
        .graph_finish(&verify, Ok((result, Some(5))), false)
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
        created["workVersion"].as_u64().unwrap(),
    )
    .await
    .unwrap();
    let launch = store.graph_claim().await.unwrap().unwrap();
    assert_eq!(launch.node.id, "collect");

    let active = store.graph_get("owner-a", &work).await.unwrap();
    transition(
        &store,
        "owner-a",
        &work,
        GraphAction::Pause,
        active["workVersion"].as_u64().unwrap(),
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
    assert!(store.graph_claim().await.unwrap().is_none());

    transition(
        &store,
        "owner-a",
        &work,
        GraphAction::Cancel,
        paused["workVersion"].as_u64().unwrap(),
    )
    .await
    .unwrap();
    let cancelling = store.graph_get("owner-a", &work).await.unwrap();
    assert_eq!(cancelling["state"], "cancelling");
    assert_eq!(cancelling["reason"], "waiting_for_attempts");
    assert!(store.graph_claim().await.unwrap().is_none());

    store
        .graph_finish(&launch, Ok(("source notes".into(), Some(10))), false)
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
        created["workVersion"].as_u64().unwrap(),
    )
    .await
    .unwrap();
    let launch = store.graph_claim().await.unwrap().unwrap();

    store.graph_recover().await.unwrap();
    let attempt_status: String =
        sqlx::query_scalar("SELECT status FROM orchestration_graph_attempts WHERE attempt_id=?")
            .bind(&launch.attempt_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    let reservation_status: String = sqlx::query_scalar(
        "SELECT status FROM orchestration_budget_ledger WHERE work_id=? AND reservation_id=?",
    )
    .bind(&work)
    .bind(&launch.attempt_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    let recovered = store.graph_get("owner-a", &work).await.unwrap();
    let budget = store.get_work("owner-a", &work).await.unwrap().unwrap()["budget"].clone();
    assert_eq!(attempt_status, "unknown");
    assert_eq!(reservation_status, "unknown");
    assert_eq!(budget["tokensReserved"], NODE_TOKEN_LIMIT);
    assert_eq!(budget["tokensUnknown"], true);
    assert_eq!(recovered["state"], "unknown");
    assert_eq!(recovered["reason"], "interrupted_node");
}

#[tokio::test]
async fn graph_get_is_owner_scoped_and_list_does_not_leak_other_owners() {
    let (_home, _pool, store) = setup().await;
    let (work, _, _) = create_graph(&store, graph()).await;
    assert_eq!(
        store.graph_get("owner-a", &work).await.unwrap()["workId"],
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
        created["workVersion"].as_u64().unwrap(),
    )
    .await
    .unwrap();
    let launch = store.graph_claim().await.unwrap().unwrap();
    let active = store.graph_get("owner-a", &work).await.unwrap();
    transition(
        &store,
        "owner-a",
        &work,
        GraphAction::Cancel,
        active["workVersion"].as_u64().unwrap(),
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
        sqlx::query_scalar("SELECT status FROM orchestration_budget_ledger WHERE reservation_id=?")
            .bind(&launch.attempt_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(status, "released");
}

#[tokio::test]
async fn historical_feedback_keeps_original_revision_and_is_persisted_once() {
    let (_home, pool, store) = setup().await;
    sqlx::query("INSERT INTO conversations (id,title,kind,owner_id,source,created_at,updated_at) VALUES ('conversation-a','Desktop','user','local','desktop','now','now')").execute(&pool).await.unwrap();
    let (work, _, created) = create_graph(&store, graph()).await;
    let started = transition(
        &store,
        "owner-a",
        &work,
        GraphAction::Start,
        created["workVersion"].as_u64().unwrap(),
    )
    .await
    .unwrap();
    let paused = transition(
        &store,
        "owner-a",
        &work,
        GraphAction::Pause,
        started["workVersion"].as_u64().unwrap(),
    )
    .await
    .unwrap();
    let mut revised = graph();
    revised.objective = "New objective after pausing".into();
    store
        .graph_command(
            "owner-a",
            &work,
            &command(
                GraphAction::Revise,
                paused["workVersion"].as_u64().unwrap(),
                Some(revised),
            ),
            None,
        )
        .await
        .unwrap();
    let frames = store.graph_publish().await.unwrap();
    assert_eq!(frames.len(), 1);
    let content = frames[0]["content"].as_str().unwrap();
    assert!(content.contains("Prepare an evidence-based summary"));
    assert!(!content.contains("New objective"));
    assert!(store.graph_publish().await.unwrap().is_empty());
    let count: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM messages WHERE conversation_id='conversation-a'")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(count, 1);
    assert!(store.graph_claim_delivery().await.unwrap().is_none());
}

#[tokio::test]
async fn failed_verifier_retry_is_bounded_and_deadline_cannot_be_revived() {
    let (_home, pool, store) = setup().await;
    let mut plan = graph();
    plan.nodes.truncate(1);
    let (work, _, created) = create_graph(&store, plan).await;
    transition(
        &store,
        "owner-a",
        &work,
        GraphAction::Start,
        created["workVersion"].as_u64().unwrap(),
    )
    .await
    .unwrap();
    let first = store.graph_claim().await.unwrap().unwrap();
    store
        .graph_finish(&first, Ok(("evidence".into(), Some(10))), false)
        .await
        .unwrap();
    let verifier = store.graph_claim().await.unwrap().unwrap();
    store
        .graph_finish(
            &verifier,
            Ok(("not valid evidence".into(), Some(10))),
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
        failed["workVersion"].as_u64().unwrap(),
    )
    .await
    .unwrap();
    let retry = store.graph_claim().await.unwrap().unwrap();
    assert_eq!(retry.node.id, "__verify");
    sqlx::query(
        "UPDATE orchestration_works SET state='failed',reason='deadline_expired' WHERE work_id=?",
    )
    .bind(&work)
    .execute(&pool)
    .await
    .unwrap();
    assert!(store.graph_claim().await.unwrap().is_none());
    let output=json!({"passed":true,"criteria":[{"criterion":"Cover the supplied evidence","passed":true,"evidence":[{"nodeId":"collect","quote":"evidence"}]},{"criterion":"State a supported conclusion","passed":true,"evidence":[{"nodeId":"collect","quote":"evidence"}]}],"summary":"summary"}).to_string();
    store
        .graph_finish(&retry, Ok((output, Some(10))), false)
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

#[tokio::test]
async fn operator_can_discard_unknown_content_result_without_erasing_usage() {
    let (_home, _pool, store) = setup().await;
    let (work, _, created) = create_graph(&store, graph()).await;
    transition(
        &store,
        "owner-a",
        &work,
        GraphAction::Start,
        created["workVersion"].as_u64().unwrap(),
    )
    .await
    .unwrap();
    store.graph_claim().await.unwrap().unwrap();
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
        unknown["workVersion"].as_u64().unwrap(),
    )
    .await
    .unwrap();
    let reconciled = store.graph_get("owner-a", &work).await.unwrap();
    assert_eq!(reconciled["state"], "failed");
    assert!(reconciled["availableActions"]
        .as_array()
        .unwrap()
        .contains(&json!("retry")));
    let budget = store.get_work("owner-a", &work).await.unwrap().unwrap()["budget"].clone();
    assert_eq!(budget["tokensReserved"], NODE_TOKEN_LIMIT);
    assert_eq!(budget["tokensUnknown"], true);
    assert_eq!(budget["activeProcesses"], 0);
}

#[tokio::test]
async fn outbox_preserves_thread_and_retries_only_proven_no_send() {
    let (_home, pool, store) = setup().await;
    sqlx::query("INSERT INTO conversations (id,title,kind,owner_id,source,created_at,updated_at) VALUES ('conversation-a','Telegram','user','local','telegram','now','now')").execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO gateway_sessions (id,owner_id,channel_id,sender_id,external_thread_id,conversation_id,last_active) VALUES ('session','local','telegram','chat-9','topic-7','conversation-a','now')").execute(&pool).await.unwrap();
    let (work, _, created) = create_graph(&store, graph()).await;
    transition(
        &store,
        "owner-a",
        &work,
        GraphAction::Cancel,
        created["workVersion"].as_u64().unwrap(),
    )
    .await
    .unwrap();
    store.graph_publish().await.unwrap();
    let delivery = store.graph_claim_delivery().await.unwrap().unwrap();
    assert_eq!(delivery["workId"], work);
    assert_eq!(delivery["conversationId"], "conversation-a");
    assert_eq!(delivery["recipient"], "chat-9");
    assert_eq!(delivery["threadId"], "topic-7");
    let id = delivery["messageId"].as_str().unwrap();
    store
        .graph_retry_delivery(id, "adapter unavailable; no send attempted")
        .await
        .unwrap();
    assert!(
        store.graph_claim_delivery().await.unwrap().is_none(),
        "retry must back off"
    );
    sqlx::query(
        "UPDATE orchestration_graph_deliveries SET next_attempt_at=NULL WHERE message_id=?",
    )
    .bind(id)
    .execute(&pool)
    .await
    .unwrap();
    assert_eq!(
        store.graph_claim_delivery().await.unwrap().unwrap()["messageId"],
        id
    );
    store
        .graph_finish_delivery(id, Some("transport acknowledgement lost"))
        .await
        .unwrap();
    assert!(
        store.graph_claim_delivery().await.unwrap().is_none(),
        "unknown send must not be duplicated"
    );
    assert!(store.graph_publish().await.unwrap().is_empty());
    let detail = store.graph_get("owner-a", &work).await.unwrap();
    assert_eq!(detail["deliveries"][0]["status"], "unknown");
}
