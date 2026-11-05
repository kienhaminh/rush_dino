use crate::orchestration::workflow_store::WorkflowStore;
use rushdino_agent::WorkflowOutcome;
use rushdino_common::orchestration::WorkflowGraph;
use serde_json::{json, Value};
use sqlx::SqlitePool;
use tempfile::TempDir;

use super::super::{GraphAction, GraphAdmission, GraphCommand};

const CONVERSATION: &str = "conversation-a";
const OWNER: &str = "owner-a";

async fn setup() -> (TempDir, SqlitePool, WorkflowStore) {
    let home = tempfile::tempdir().unwrap();
    let pool = rushdino_common::db::init_pool(&home.path().join("delivery.db"))
        .await
        .unwrap();
    rushdino_common::db::run_migrations(&pool).await.unwrap();
    let at = crate::orchestration::workflow_store::now_rfc3339_millis();
    sqlx::query("INSERT INTO conversations (id,title,kind,owner_id,source,created_at,updated_at) VALUES (?,?,'user',?,'desktop',?,?)")
        .bind(CONVERSATION)
        .bind("Workflow delivery test")
        .bind(OWNER)
        .bind(&at)
        .bind(&at)
        .execute(&pool)
        .await
        .unwrap();
    let store = WorkflowStore::new(pool.clone());
    (home, pool, store)
}

const NODE_CRITERION: &str = "The collected notes are typed.";
const NOTES: &str = "The source provides useful notes.";

fn graph(objective: impl Into<String>) -> WorkflowGraph {
    let criteria = [
        "Mention the provided source",
        "Reach a supported conclusion",
    ];
    serde_json::from_value(json!({
        "schemaVersion": 4,
        "objective": objective.into(),
        "criteria": criteria,
        "validator": {"source": "return await validateWorkflow();", "criteria": criteria},
        "maxConcurrency": 1,
        "nodes": [{
            "id": "collect",
            "capability": "script",
            "script": {"source": "return {notes: 'collected'};"},
            "validator": {"source": "return await validateNode();", "criteria": [NODE_CRITERION]},
            "instructions": "Collect the supplied source details.",
            "dependsOn": [],
            "inputs": [],
            "outputs": [],
            "inputSchema": {"type": "object", "properties": {}, "additionalProperties": false},
            "outputSchema": {
                "type": "object",
                "properties": {"notes": {"type": "string"}},
                "required": ["notes"],
                "additionalProperties": false
            },
            "arguments": {},
            "timeoutSeconds": 120,
            "maxAttempts": 2
        }]
    }))
    .unwrap()
}

/// Validate and finish the `collect` script node with the notes the verdicts quote.
async fn collect_notes(store: &WorkflowStore) {
    let collect = claim(store).await;
    assert_eq!(collect.node.id, "collect");
    let candidate = json!({"notes": NOTES}).to_string();
    let report = json!({
        "passed": true,
        "criteria": [{"criterion": NODE_CRITERION, "passed": true, "evidence": [{"nodeId": "collect", "quote": NOTES}]}],
        "summary": "validated"
    })
    .to_string();
    assert!(store
        .graph_record_validation(&collect, &candidate, &report)
        .await
        .unwrap());
    assert_eq!(
        store
            .graph_finish(&collect, Ok(candidate), false)
            .await
            .unwrap(),
        Some("succeeded")
    );
}

async fn create_and_start(store: &WorkflowStore, objective: impl Into<String>) -> String {
    let work = format!("work_{}", uuid::Uuid::new_v4());
    let create = GraphCommand {
        action: GraphAction::Create,
        command_id: uuid::Uuid::new_v4().to_string(),
        expected_version: 0,
        graph: Some(graph(objective)),
        reason: None,
    };
    let created = store
        .graph_command(
            OWNER,
            &work,
            &create,
            Some(GraphAdmission {
                project_id: None,
                project_agent_id: None,
                conversation_id: CONVERSATION,
                source_run_id: Some("source-run"),
                provider_profile_id: "provider-a",
                model: "model-a",
            }),
            None,
        )
        .await
        .unwrap();
    transition(
        store,
        &work,
        GraphAction::Start,
        created["workflowVersion"].clone(),
    )
    .await;
    work
}

async fn transition(store: &WorkflowStore, work: &str, action: GraphAction, version: Value) {
    let command = GraphCommand {
        action,
        command_id: uuid::Uuid::new_v4().to_string(),
        expected_version: version.as_u64().unwrap(),
        graph: None,
        reason: None,
    };
    store
        .graph_command(OWNER, work, &command, None, None)
        .await
        .unwrap();
}

async fn claim(store: &WorkflowStore) -> crate::orchestration::workflow_store::graph::GraphLaunch {
    let candidate = store
        .graph_ready(&std::collections::HashSet::new())
        .await
        .unwrap()
        .unwrap();
    store.graph_claim(candidate).await.unwrap().unwrap()
}

async fn finish_with_verdict(store: &WorkflowStore, work: &str, verdict: Value) {
    collect_notes(store).await;
    let verify = claim(store).await;
    assert_eq!(verify.node.id, "__verify");
    store
        .graph_finish(&verify, Ok(verdict.to_string()), false)
        .await
        .unwrap();
    assert_eq!(
        store.graph_get(OWNER, work).await.unwrap()["state"],
        "completed"
    );
}

async fn content_for(frames: &[Value], work: &str) -> String {
    frames
        .iter()
        .find(|frame| frame["workflow_id"] == work)
        .unwrap()["content"]
        .as_str()
        .unwrap()
        .to_owned()
}

#[tokio::test]
async fn failed_verification_delivery_explains_the_summary_and_unmet_criterion() {
    let (_home, pool, store) = setup().await;
    let work = create_and_start(&store, "Prepare a source summary").await;
    assert!(store.graph_publish().await.unwrap().is_empty());
    collect_notes(&store).await;
    let verify = claim(&store).await;
    let mut summary =
        "The evidence supports the source description but not the conclusion.".to_owned();
    summary.push_str(&" Additional review detail.".repeat(100));
    let verdict = json!({
        "passed": false,
        "summary": summary,
        "criteria": [
            {"criterion": "Mention the provided source", "passed": true, "evidence": [{"nodeId":"collect","quote":"useful notes"}]},
            {"criterion": "Reach a supported conclusion", "passed": false, "evidence": []}
        ]
    });
    store
        .graph_finish(&verify, Ok(verdict.to_string()), false)
        .await
        .unwrap();
    let status: String = sqlx::query_scalar(
        "SELECT status FROM workflow_attempts WHERE work_id=? AND node_id='__verify' ORDER BY ordinal ASC LIMIT 1",
    )
    .bind(&work)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(status, "failed");

    tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    let failed = store.graph_get(OWNER, &work).await.unwrap();
    transition(
        &store,
        &work,
        GraphAction::Retry,
        failed["workflowVersion"].clone(),
    )
    .await;
    let retry = claim(&store).await;
    assert_eq!(retry.node.id, "__verify");
    let retry_summary = "The retry confirmed both criteria.";
    let retry_verdict = json!({
        "passed": true,
        "summary": retry_summary,
        "criteria": [
            {"criterion": "Mention the provided source", "passed": true, "evidence": [{"nodeId":"collect","quote":"useful notes"}]},
            {"criterion": "Reach a supported conclusion", "passed": true, "evidence": [{"nodeId":"collect","quote":"useful notes"}]}
        ]
    });
    store
        .graph_finish(&retry, Ok(retry_verdict.to_string()), false)
        .await
        .unwrap();

    let frames = store.graph_publish().await.unwrap();
    assert_eq!(frames.len(), 2);
    let content = content_for(&frames, &work).await;
    assert!(content.contains("[Prepare a source summary](rushdino://workflows/"));
    assert!(
        content.contains("The evidence supports the source description"),
        "{content}"
    );
    assert!(content.contains("Reach a supported conclusion"));
    assert!(content.contains("could not confirm success"));
    assert!(!content.contains("Status:"));
    assert!(!content.contains("node_failed"));
    assert!(!content.contains("verification_failed"));
    assert!(content.chars().count() < 1_200, "{content}");
    let completed_content = frames
        .iter()
        .map(|frame| frame["content"].as_str().unwrap())
        .find(|content| content.contains("completed successfully"))
        .unwrap();
    assert!(completed_content.contains(retry_summary));
}

#[tokio::test]
async fn completed_verification_summary_is_delivered_once_without_mutating_events() {
    let (_home, pool, store) = setup().await;
    let work = create_and_start(&store, "Prepare a verified summary").await;
    let verdict = json!({
        "passed": true,
        "summary": "Both criteria are supported by cited source notes.",
        "criteria": [
            {"criterion": "Mention the provided source", "passed": true, "evidence": [{"nodeId":"collect","quote":"useful notes"}]},
            {"criterion": "Reach a supported conclusion", "passed": true, "evidence": [{"nodeId":"collect","quote":"useful notes"}]}
        ]
    });
    finish_with_verdict(&store, &work, verdict).await;
    let event_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM work_events WHERE work_id=?")
        .bind(&work)
        .fetch_one(&pool)
        .await
        .unwrap();

    let frames = store.graph_publish().await.unwrap();
    let content = content_for(&frames, &work).await;
    assert!(content.contains("completed successfully"));
    assert!(content.contains("Result:\n\nThe source provides useful notes."));
    assert!(content.contains("Both criteria are supported by cited source notes."));
    assert!(store.graph_publish().await.unwrap().is_empty());

    let after_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM work_events WHERE work_id=?")
        .bind(&work)
        .fetch_one(&pool)
        .await
        .unwrap();
    let receipts: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM workflow_result_messages WHERE work_id=?")
            .bind(&work)
            .fetch_one(&pool)
            .await
            .unwrap();
    let transcript_count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM messages WHERE conversation_id=? AND id LIKE 'plan-result-%'",
    )
    .bind(CONVERSATION)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(event_count, after_count);
    assert_eq!(receipts, 1);
    assert_eq!(transcript_count, 1);
    let notifications: i64 = sqlx::query_scalar("SELECT count(*) FROM user_notifications n JOIN workflow_result_messages d ON d.message_id=n.message_id WHERE d.work_id=? AND n.kind='outcome'")
        .bind(&work).fetch_one(&pool).await.unwrap();
    assert_eq!(
        notifications, 1,
        "replayed publication must keep one origin-linked notification"
    );
}

#[tokio::test]
async fn long_legacy_objective_is_a_short_safe_markdown_link_label() {
    let (_home, _pool, store) = setup().await;
    let objective = format!("[legacy] \\\n{}", "word ".repeat(40));
    let work = create_and_start(&store, objective).await;
    let failed_node = claim(&store).await;
    store
        .graph_finish(&failed_node, Err("private provider detail".into()), false)
        .await
        .unwrap();
    let frames = store.graph_publish().await.unwrap();
    let content = content_for(&frames, &work).await;
    let link_end = content.find("](rushdino://workflows/").unwrap();
    let label = &content[1..link_end];
    assert!(label.chars().count() <= 60, "{label}");
    assert!(!label.contains('\n'));
    assert!(
        !label
            .chars()
            .any(|character| matches!(character, '[' | ']' | '\\' | '*' | '_' | '`' | '~')),
        "{label}"
    );
    assert!(label.starts_with("legacy word"), "{label}");
    assert!(
        label.ends_with("word…"),
        "truncation should stop at a word boundary: {label}"
    );
    assert!(!content.contains("private provider detail"));
}

#[tokio::test]
async fn missing_or_malformed_verifier_output_uses_a_safe_failure_explanation() {
    let (_home, _pool, store) = setup().await;

    let missing_work = create_and_start(&store, "Workflow without verifier output").await;
    let collect = claim(&store).await;
    store
        .graph_finish(&collect, Err("PRIVATE_PROVIDER_ERROR".into()), false)
        .await
        .unwrap();

    let malformed_work = create_and_start(&store, "Workflow with malformed verifier output").await;
    collect_notes(&store).await;
    let verify = claim(&store).await;
    store
        .graph_finish(
            &verify,
            Ok("PRIVATE_MALFORMED_VERIFIER_OUTPUT".into()),
            false,
        )
        .await
        .unwrap();

    let frames = store.graph_publish().await.unwrap();
    for work in [&missing_work, &malformed_work] {
        let content = content_for(&frames, work).await;
        assert!(content.contains("did not complete successfully"));
        assert!(content.contains("Open the workflow to review what happened"));
        assert!(content.contains(&format!("rushdino://workflows/{work}")));
        assert!(!content.contains("PRIVATE_"));
        assert!(!content.contains("node_failed"));
        assert!(!content.contains("verification_failed"));
    }
}

#[tokio::test]
async fn delete_before_delivery_skips_workflow_receipt_and_keeps_existing_chat() {
    let (_home, pool, store) = setup().await;
    let work = create_and_start(&store, "Keep the source conversation").await;
    let verdict = json!({
        "passed": true,
        "summary": "The source supports the conclusion.",
        "criteria": [
            {"criterion": "Mention the provided source", "passed": true, "evidence": [{"nodeId":"collect","quote":"useful notes"}]},
            {"criterion": "Reach a supported conclusion", "passed": true, "evidence": [{"nodeId":"collect","quote":"useful notes"}]}
        ]
    });
    finish_with_verdict(&store, &work, verdict).await;

    sqlx::query(
        "INSERT INTO messages (id,conversation_id,role,content,created_at) \
         VALUES ('existing-chat',?,'user','Retain this conversation message','now')",
    )
    .bind(CONVERSATION)
    .execute(&pool)
    .await
    .unwrap();
    let pending_terminal_event: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM work_events e \
         WHERE e.work_id=? AND e.event_type='workflow_state' \
           AND json_extract(e.payload_json,'$.state')='completed' \
           AND NOT EXISTS (SELECT 1 FROM workflow_result_messages r \
                           WHERE r.work_id=e.work_id AND r.event_cursor=e.cursor)",
    )
    .bind(&work)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(pending_terminal_event, 1);

    let detail = store.graph_get(OWNER, &work).await.unwrap();
    store
        .graph_delete(OWNER, &work, detail["workflowVersion"].as_u64().unwrap())
        .await
        .unwrap();

    assert!(store.graph_publish().await.unwrap().is_empty());
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM messages WHERE id='existing-chat'")
            .fetch_one(&pool)
            .await
            .unwrap(),
        1
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>(
            "SELECT COUNT(*) FROM messages WHERE id LIKE 'plan-result-%' AND conversation_id=?",
        )
        .bind(CONVERSATION)
        .fetch_one(&pool)
        .await
        .unwrap(),
        0
    );
}

async fn completed_workflow(store: &WorkflowStore) -> String {
    let work = create_and_start(store, "Prepare a verified summary").await;
    let verdict = json!({
        "passed": true,
        "summary": "Both criteria are supported.",
        "criteria": [
            {"criterion": "Mention the provided source", "passed": true, "evidence": [{"nodeId":"collect","quote":"useful notes"}]},
            {"criterion": "Reach a supported conclusion", "passed": true, "evidence": [{"nodeId":"collect","quote":"useful notes"}]}
        ]
    });
    finish_with_verdict(store, &work, verdict).await;
    work
}

#[tokio::test]
async fn completed_workflows_wait_for_dino_to_write_the_report() {
    use super::WorkflowReport;
    let (_home, pool, store) = setup().await;
    sqlx::query("INSERT INTO messages (id,conversation_id,role,content,created_at) VALUES ('u1',?,'user','Tóm tắt giúp tôi nhé','2026-01-01T00:00:00.000Z')")
        .bind(CONVERSATION)
        .execute(&pool)
        .await
        .unwrap();
    let work = completed_workflow(&store).await;

    let mut reports = std::collections::HashMap::new();
    let (frames, requests) = store.graph_publish_with(Some(&reports)).await.unwrap();
    assert!(frames.is_empty(), "nothing is posted before the report");
    let request = &requests[0];
    assert_eq!(request.objective, "Prepare a verified summary");
    assert_eq!(request.user_text.as_deref(), Some("Tóm tắt giúp tôi nhé"));
    assert!(request.draft.contains("The source provides useful notes."));
    assert!(request.draft.contains("Both criteria are supported."));

    reports.insert(request.key.clone(), WorkflowReport::Writing);
    let (frames, requests) = store.graph_publish_with(Some(&reports)).await.unwrap();
    assert!(frames.is_empty() && requests.is_empty());

    reports.insert(
        request.key.clone(),
        WorkflowReport::Written("Xong rồi: nguồn có ghi chú hữu ích.".into()),
    );
    let (frames, _) = store.graph_publish_with(Some(&reports)).await.unwrap();
    let content = content_for(&frames, &work).await;
    assert_eq!(content, "Xong rồi: nguồn có ghi chú hữu ích.");
    assert!(!content.contains("Result:"));
}

#[tokio::test]
async fn an_unavailable_report_falls_back_to_the_plain_result() {
    use super::WorkflowReport;
    let (_home, _pool, store) = setup().await;
    let work = completed_workflow(&store).await;
    let (_, requests) = store
        .graph_publish_with(Some(&Default::default()))
        .await
        .unwrap();
    let reports =
        std::collections::HashMap::from([(requests[0].key.clone(), WorkflowReport::Unavailable)]);
    let (frames, _) = store.graph_publish_with(Some(&reports)).await.unwrap();
    let content = content_for(&frames, &work).await;
    assert!(content.contains("Result:\n\nThe source provides useful notes."));
}

/// Takes a Workflow through Dino's report: nothing is posted while it is being
/// written, and the written report is posted verbatim.
async fn report_round_trip(
    store: &WorkflowStore,
    work: &str,
    report: &str,
) -> super::ReportRequest {
    use super::WorkflowReport;
    let mut reports = std::collections::HashMap::new();
    let (frames, mut requests) = store.graph_publish_with(Some(&reports)).await.unwrap();
    assert!(frames.is_empty(), "nothing is posted before the report");
    assert_eq!(requests.len(), 1);
    let request = requests.remove(0);
    reports.insert(request.key.clone(), WorkflowReport::Writing);
    let (frames, requests) = store.graph_publish_with(Some(&reports)).await.unwrap();
    assert!(frames.is_empty() && requests.is_empty());
    reports.insert(request.key.clone(), WorkflowReport::Written(report.into()));
    let (frames, _) = store.graph_publish_with(Some(&reports)).await.unwrap();
    assert_eq!(content_for(&frames, work).await, report);
    request
}

async fn add_user_message(pool: &SqlitePool, content: &str) {
    sqlx::query("INSERT INTO messages (id,conversation_id,role,content,created_at) VALUES ('u1',?,'user',?,'2026-01-01T00:00:00.000Z')")
        .bind(CONVERSATION)
        .bind(content)
        .execute(pool)
        .await
        .unwrap();
}

#[tokio::test]
async fn failed_workflows_are_reported_by_dino_without_provider_detail() {
    let (_home, pool, store) = setup().await;
    add_user_message(&pool, "Làm giúp tôi nhé").await;
    let work = create_and_start(&store, "So sánh Bun và Node").await;
    let collect = claim(&store).await;
    store
        .graph_finish(&collect, Err("PRIVATE_PROVIDER_ERROR".into()), false)
        .await
        .unwrap();

    let request = report_round_trip(&store, &work, "Workflow không chạy xong.").await;
    assert_eq!(request.outcome, WorkflowOutcome::Failed);
    assert_eq!(request.objective, "So sánh Bun và Node");
    assert_eq!(request.user_text.as_deref(), Some("Làm giúp tôi nhé"));
    assert!(request.draft.contains("did not complete successfully"));
    assert!(request.draft.contains("its step collect failed"));
    assert!(!request.draft.contains("PRIVATE_"));
    assert!(!request.draft.contains("rushdino://"));
}

#[tokio::test]
async fn failed_verification_gives_dino_the_review_and_unmet_criteria() {
    let (_home, _pool, store) = setup().await;
    let work = create_and_start(&store, "Prepare a verified summary").await;
    collect_notes(&store).await;
    let verify = claim(&store).await;
    let verdict = json!({
        "passed": false,
        "summary": "The conclusion is not supported.",
        "criteria": [
            {"criterion": "Mention the provided source", "passed": true, "evidence": [{"nodeId":"collect","quote":"useful notes"}]},
            {"criterion": "Reach a supported conclusion", "passed": false, "evidence": []}
        ]
    });
    store
        .graph_finish(&verify, Ok(verdict.to_string()), false)
        .await
        .unwrap();

    let request = report_round_trip(&store, &work, "Chưa xác nhận được kết luận.").await;
    assert_eq!(request.outcome, WorkflowOutcome::Failed);
    assert!(request.draft.contains("The conclusion is not supported."));
    assert!(request.draft.contains("- Reach a supported conclusion"));
}

#[tokio::test]
async fn cancelled_workflows_are_reported_by_dino() {
    let (_home, _pool, store) = setup().await;
    let work = create_and_start(&store, "So sánh Bun và Node").await;
    let version = store.graph_get(OWNER, &work).await.unwrap()["workflowVersion"].clone();
    transition(&store, &work, GraphAction::Cancel, version).await;

    let request = report_round_trip(&store, &work, "Đã huỷ workflow.").await;
    assert_eq!(request.outcome, WorkflowOutcome::Cancelled);
    assert_eq!(request.draft, "This workflow was cancelled.");
}

#[tokio::test]
async fn paused_workflows_are_reported_by_dino_with_the_reason() {
    let (_home, _pool, store) = setup().await;
    let work = create_and_start(&store, "So sánh Bun và Node").await;
    let version = store.graph_get(OWNER, &work).await.unwrap()["workflowVersion"].clone();
    transition(&store, &work, GraphAction::Pause, version).await;

    let request = report_round_trip(&store, &work, "Workflow đang tạm dừng.").await;
    assert_eq!(request.outcome, WorkflowOutcome::Paused);
    assert!(request.draft.contains("paused and needs attention"));
    assert!(request.draft.contains("It was paused on request."));
}

#[tokio::test]
async fn an_unavailable_report_keeps_the_template_for_every_outcome() {
    use super::WorkflowReport;
    let (_home, _pool, store) = setup().await;
    let cancelled = create_and_start(&store, "Cancel me").await;
    let version = store.graph_get(OWNER, &cancelled).await.unwrap()["workflowVersion"].clone();
    transition(&store, &cancelled, GraphAction::Cancel, version).await;
    let paused = create_and_start(&store, "Pause me").await;
    let version = store.graph_get(OWNER, &paused).await.unwrap()["workflowVersion"].clone();
    transition(&store, &paused, GraphAction::Pause, version).await;

    let (_, requests) = store
        .graph_publish_with(Some(&Default::default()))
        .await
        .unwrap();
    let reports = requests
        .iter()
        .map(|request| (request.key.clone(), WorkflowReport::Unavailable))
        .collect();
    let (frames, _) = store.graph_publish_with(Some(&reports)).await.unwrap();
    let content = content_for(&frames, &cancelled).await;
    assert!(content.starts_with("[Cancel me](rushdino://workflows/"));
    assert!(content.ends_with("\n\nThis workflow was cancelled."));
    let content = content_for(&frames, &paused).await;
    assert!(content.starts_with("[Pause me](rushdino://workflows/"));
    assert!(content.contains("This workflow is paused and needs attention."));
}

#[test]
fn result_text_shows_the_prose_of_a_structured_output() {
    use super::result_text;
    assert_eq!(result_text("Plain notes."), "Plain notes.");
    assert_eq!(result_text("\"Quoted notes.\""), "Quoted notes.");
    assert_eq!(
        result_text(&json!({"findings": "- one\n- two"}).to_string()),
        "- one\n- two"
    );
    assert_eq!(
        result_text(&json!({"answer": "Use WAL.", "sources": ["https://a"]}).to_string()),
        "answer: Use WAL.\n\nsources:\nhttps://a"
    );
    assert_eq!(
        result_text(&json!({"recommendations": ["- one", "- two"]}).to_string()),
        "- one\n- two"
    );
}

#[test]
fn long_results_are_cut_and_point_to_the_workflow() {
    use super::{bounded_result, RESULT_LIMIT};
    let long = "word ".repeat(RESULT_LIMIT);
    let bounded = bounded_result(&long);
    assert!(bounded.chars().count() < RESULT_LIMIT + 80);
    assert!(bounded.ends_with("Open the workflow for the full result."));
    assert_eq!(bounded_result("short"), "short");
}

#[tokio::test]
async fn task_child_outcomes_do_not_create_independent_notifications() {
    let (_home, pool, store) = setup().await;
    let work = completed_workflow(&store).await;
    sqlx::query("INSERT INTO tasks(task_id,owner_id,create_command_id,create_payload_digest,version,title,request,criteria_json,project_id,state,created_at,updated_at) VALUES('task-child',?,'child-create','digest',0,'Task','Task','[]','project','running','now','now')").bind(OWNER).execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO task_phases(phase_id,owner_id,task_id,ordinal,state,created_at,updated_at) VALUES('phase-child',?,'task-child',0,'running','now','now')").bind(OWNER).execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO task_script_batches(phase_id,owner_id,task_id,ordinal,workflow_id,graph_json,created_at) VALUES('phase-child',?,'task-child',0,?,'{}','now')").bind(OWNER).bind(&work).execute(&pool).await.unwrap();
    store.graph_publish().await.unwrap();
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM user_notifications n JOIN workflow_result_messages d ON d.message_id=n.message_id WHERE d.work_id=?").bind(&work).fetch_one(&pool).await.unwrap();
    assert_eq!(count, 0);
    assert!(store.graph_publish().await.unwrap().is_empty());
}
