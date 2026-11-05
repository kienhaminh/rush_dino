//! Scheduled Tasks use an approved Workflow and retain their run receipts.
use crate::support::{
    server::wait_until,
    spec_flow::Evidence,
    tool_llm::ToolHarness,
    two_part_workflow::{enable_scripts, script_graph, script_node},
};
use reqwest::{Method, StatusCode};
use serde_json::{json, Value};

const CRITERION: &str = "The scheduled check returns its evidence";

async fn start(home: &std::path::Path) -> ToolHarness {
    ToolHarness::start_with_credentials(
        home,
        |config| {
            enable_scripts(config);
            config.profiles[0].provider_kind = rushdino_common::config::Provider::OpenAI;
            config.profiles[0].auth_method = rushdino_common::config::AuthMethod::ApiKey;
            config.profiles[0].base_url = config.profiles[0]
                .base_url
                .as_ref()
                .map(|base| format!("{base}/v1"));
        },
        |credentials| {
            credentials.profiles.insert(
                "recorded".into(),
                rushdino_common::config::ProfileSecrets {
                    api_key: Some("test-key".into()),
                    ..Default::default()
                },
            );
        },
    )
    .await
}

async fn create_project(h: &ToolHarness, home: &std::path::Path, name: &str) -> (String, String) {
    let path = home.join(format!("project-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&path).expect("Project workspace");
    let created = h
        .api
        .post("/api/projects", json!({"name":name,"path":path}))
        .await;
    let id = created["id"]
        .as_str()
        .unwrap_or_else(|| panic!("Project: {created}"))
        .to_owned();
    let conversation = format!("project-main-{id}");
    (id, conversation)
}

async fn workflow(h: &ToolHarness, pass: bool, approve: bool) -> String {
    let mut graph = script_graph(
        "Run the scheduled check",
        &[CRITERION],
        vec![script_node("check", &[], "Scheduled evidence", 60)],
    );
    if !pass {
        graph["validator"]["source"] = json!("return {passed:false, summary:'Check failed', criteria:input.criteria.map(criterion => ({criterion, passed:false, evidence:[]}))};");
    }
    let process = h
        .api
        .post(
            "/api/processes",
            json!({
                "expectedVersion":0, "name":format!("Scheduled {}", uuid::Uuid::new_v4()),
                "purpose":"Run a scheduled check", "instructions":"Run the fixed check",
                "completionCriteria":[CRITERION], "enabled":true, "maxNodes":4,
                "mode":"fixed", "validator":graph["validator"], "graph":graph
            }),
        )
        .await;
    let id = process["id"]
        .as_str()
        .unwrap_or_else(|| panic!("process: {process}"))
        .to_owned();
    if approve {
        let approved = h
            .api
            .post(
                &format!("/api/processes/{id}/approve"),
                json!({"expectedVersion":1}),
            )
            .await;
        assert_eq!(approved["reviewState"], "approved", "{approved}");
    }
    id
}

fn target(project: &str, workflow: &str) -> Value {
    json!({"kind":"task", "project_id":project, "title":"Scheduled check",
        "request":"Run the scheduled check", "criteria":[CRITERION], "workflow_id":workflow})
}

async fn create_job(h: &ToolHarness, target: Value) -> String {
    let job = h
        .api
        .post(
            "/api/cron",
            json!({"name":"Scheduled check", "enabled":true,
        "schedule":{"kind":"every", "interval_seconds":3600}, "target":target}),
        )
        .await;
    job["id"]
        .as_str()
        .unwrap_or_else(|| panic!("cron job: {job}"))
        .to_owned()
}

async fn due(h: &ToolHarness, job: &str) {
    sqlx::query("UPDATE cron_jobs SET next_run_at=? WHERE id=?")
        .bind((chrono::Utc::now() - chrono::Duration::minutes(1)).to_rfc3339())
        .bind(job)
        .execute(h.state.pool().as_ref())
        .await
        .expect("make job due");
    rushdino_server::cron_runtime::tick(&h.state.engine().expect("engine")).await;
}

async fn runs(h: &ToolHarness, job: &str) -> Vec<Value> {
    let body = h.api.get(&format!("/api/cron/{job}/runs")).await;
    body["items"].as_array().expect("run history").clone()
}

async fn task_for_run(h: &ToolHarness, job: &str, count: usize) -> (Value, Value) {
    let run = wait_until("scheduled Task receipt", || async {
        let found = runs(h, job).await;
        (found.len() == count && found[0]["taskId"].is_string()).then(|| found[0].clone())
    })
    .await;
    let id = run["taskId"].as_str().unwrap();
    let task = wait_until("scheduled Task to settle", || async {
        let task = h.api.get(&format!("/api/tasks/{id}")).await;
        matches!(
            task["state"].as_str(),
            Some("completed" | "needs_attention" | "cancelled")
        )
        .then_some(task)
    })
    .await;
    (run, task)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn scheduled_occurrences_start_distinct_tasks_with_the_selected_workflow() {
    let home = tempfile::tempdir().unwrap();
    let h = start(home.path()).await;
    let (project, _) = create_project(&h, home.path(), "Scheduled Tasks").await;
    let process = workflow(&h, true, true).await;
    let job = create_job(&h, target(&project, &process)).await;
    let mut evidence = Evidence(Vec::new());
    let mut ids = Vec::new();
    let mut workflows = Vec::new();
    for occurrence in 1..=2 {
        due(&h, &job).await;
        let (run, task) = task_for_run(&h, &job, occurrence).await;
        assert_eq!(run["triggerKind"], "schedule", "{run}");
        assert_eq!(task["state"], "completed", "{task}");
        assert_eq!(task["projectId"], project, "{task}");
        assert_eq!(task["title"], "Scheduled check", "{task}");
        assert_eq!(task["request"], "Run the scheduled check", "{task}");
        assert_eq!(task["criteria"], json!([CRITERION]), "{task}");
        assert_eq!(task["workflowSelection"], "pinned", "{task}");
        assert_eq!(task["preferredProcessId"], process, "{task}");
        assert!(task["phases"][0]["workflowId"].is_string(), "{task}");
        workflows.push(task["phases"][0]["workflowId"].as_str().unwrap().to_owned());
        ids.push(task["id"].as_str().unwrap().to_owned());
        evidence.record(
            &format!("occurrence_{occurrence}"),
            json!({"run":run,"task":task}),
        );
        rushdino_server::cron_runtime::tick(&h.state.engine().unwrap()).await;
        wait_until("completed receipt", || async {
            let all = runs(&h, &job).await;
            all.iter()
                .find(|r| {
                    r["taskId"] == ids.last().unwrap().as_str() && r["completedAt"].is_string()
                })
                .cloned()
        })
        .await;
        if occurrence == 1 {
            // Recreate the crash window after Task creation but before the receipt links it.
            sqlx::query("UPDATE cron_job_runs SET task_id=NULL,status='running',completed_at=NULL WHERE id=?")
                .bind(run["id"].as_str().unwrap())
                .execute(h.state.pool().as_ref()).await.expect("restore pending receipt");
            let (other_project, _) =
                create_project(&h, home.path(), "Changed schedule target").await;
            sqlx::query("UPDATE cron_jobs SET target_payload=? WHERE id=?")
                .bind(target(&other_project, &process).to_string())
                .bind(&job)
                .execute(h.state.pool().as_ref())
                .await
                .expect("change schedule after receipt");
            rushdino_server::cron_runtime::tick(&h.state.engine().unwrap()).await;
            let recovered = runs(&h, &job).await;
            assert_eq!(recovered.len(), 1, "{recovered:?}");
            assert_eq!(recovered[0]["taskId"], ids[0], "{recovered:?}");
            let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM tasks WHERE project_id=?")
                .bind(&project)
                .fetch_one(h.state.pool().as_ref())
                .await
                .expect("count Tasks");
            assert_eq!(count, 1, "replaying a receipt must not create another Task");
            let other_count: i64 =
                sqlx::query_scalar("SELECT COUNT(*) FROM tasks WHERE project_id=?")
                    .bind(&other_project)
                    .fetch_one(h.state.pool().as_ref())
                    .await
                    .expect("count other Tasks");
            assert_eq!(
                other_count, 0,
                "replay must retain the original receipt target"
            );
            sqlx::query("UPDATE cron_jobs SET target_payload=? WHERE id=?")
                .bind(target(&project, &process).to_string())
                .bind(&job)
                .execute(h.state.pool().as_ref())
                .await
                .expect("restore schedule target");
            evidence.record("recovered_receipt", json!(recovered));
        }
    }
    assert_ne!(ids[0], ids[1]);

    // A persisted pre-migration schedule and its completed Workflow receipt remain readable.
    let legacy_job = uuid::Uuid::new_v4().to_string();
    let legacy_run = uuid::Uuid::new_v4().to_string();
    let original_workflow = workflows.last().unwrap();
    let payload = json!({"kind":"workflow_run", "workflow_id":original_workflow}).to_string();
    sqlx::query("INSERT INTO cron_jobs (id,name,description,schedule_kind,schedule_payload,timezone,target_kind,target_payload,work_id,enabled,reentrant,state,created_at,updated_at) SELECT ?,name,description,schedule_kind,schedule_payload,timezone,'workflow_run',?,?,1,reentrant,'active',created_at,updated_at FROM cron_jobs WHERE id=?")
        .bind(&legacy_job).bind(payload).bind(original_workflow).bind(&job)
        .execute(h.state.pool().as_ref()).await.expect("legacy schedule");
    let now = chrono::Utc::now().to_rfc3339();
    sqlx::query("INSERT INTO cron_job_runs (id,job_id,status,trigger_kind,work_id,started_at,completed_at,created_at) VALUES (?,?,'ok','schedule',?,?,?,?)")
        .bind(&legacy_run).bind(&legacy_job).bind(original_workflow).bind(&now).bind(&now).bind(&now)
        .execute(h.state.pool().as_ref()).await.expect("historical receipt");
    let history = runs(&h, &legacy_job).await;
    assert_eq!(history.len(), 1, "{history:?}");
    assert_eq!(history[0]["id"], legacy_run);
    assert_eq!(history[0]["workflowId"], original_workflow.as_str());
    let before: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM works")
        .fetch_one(h.state.pool().as_ref())
        .await
        .unwrap();
    let (status, response) = h
        .api
        .call(Method::POST, &format!("/api/cron/{legacy_job}/run"), None)
        .await;
    assert!(!status.is_success(), "legacy schedule ran: {response}");
    let after: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM works")
        .fetch_one(h.state.pool().as_ref())
        .await
        .unwrap();
    assert_eq!(
        after, before,
        "legacy schedule created another standalone Workflow"
    );
    evidence.record(
        "legacy_history",
        json!({"history":history,"runResponse":response}),
    );
    evidence.write("cron_task_occurrences", "cron_task_automation::scheduled_occurrences_start_distinct_tasks_with_the_selected_workflow");
    h.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn attention_keeps_the_receipt_open_and_blocks_the_next_occurrence() {
    let home = tempfile::tempdir().unwrap();
    let h = start(home.path()).await;
    let (project, _) = create_project(&h, home.path(), "Scheduled attention").await;
    let process = workflow(&h, false, true).await;
    let job = create_job(&h, target(&project, &process)).await;
    due(&h, &job).await;
    let (run, task) = task_for_run(&h, &job, 1).await;
    assert_eq!(task["state"], "needs_attention", "{task}");
    due(&h, &job).await;
    let after = runs(&h, &job).await;
    assert_eq!(after.len(), 1, "{after:?}");
    assert_eq!(after[0]["id"], run["id"]);
    assert!(after[0]["completedAt"].is_null(), "{after:?}");
    let (status, refused) = h
        .api
        .call(Method::DELETE, &format!("/api/cron/{job}"), None)
        .await;
    assert_eq!(
        status,
        StatusCode::CONFLICT,
        "pending receipt allowed deletion: {refused}"
    );
    let retained = h.api.get(&format!("/api/cron/{job}")).await;
    assert_eq!(retained["job"]["id"], job, "{retained}");
    assert_eq!(runs(&h, &job).await[0]["id"], run["id"]);
    let task_id = task["id"].as_str().unwrap();
    assert_eq!(
        h.api.get(&format!("/api/tasks/{task_id}")).await["state"],
        "needs_attention"
    );

    let empty = create_job(&h, target(&project, &process)).await;
    let (status, deleted) = h
        .api
        .call(Method::DELETE, &format!("/api/cron/{empty}"), None)
        .await;
    assert_eq!(status, StatusCode::OK, "empty job deletion: {deleted}");
    let (status, cancel) = h.api.call(Method::POST, &format!("/api/tasks/{task_id}/commands"),
        Some(json!({"commandId":"cancel-scheduled-task", "expectedVersion":task["version"], "action":"cancel"}))).await;
    assert!(status.is_success(), "cancel Task: {status} {cancel}");
    wait_until("Task cancellation and receipt settlement", || async {
        rushdino_server::cron_runtime::tick(&h.state.engine().unwrap()).await;
        let current = h.api.get(&format!("/api/tasks/{task_id}")).await;
        let history = runs(&h, &job).await;
        (current["state"] == "cancelled"
            && history.len() == 1
            && history[0]["completedAt"].is_string())
        .then_some(history)
    })
    .await;
    let (status, deleted) = h
        .api
        .call(Method::DELETE, &format!("/api/cron/{job}"), None)
        .await;
    assert_eq!(status, StatusCode::OK, "settled job deletion: {deleted}");
    assert_eq!(deleted["deleted"], true);
    assert_eq!(
        h.api.get(&format!("/api/tasks/{task_id}")).await["state"],
        "cancelled"
    );
    let mut evidence = Evidence(Vec::new());
    evidence.record(
        "attention",
        json!({"task":task,"runs":after,"deleteRefused":refused,"deleteAfterSettlement":deleted}),
    );
    evidence.write(
        "cron_task_attention",
        "cron_task_automation::attention_keeps_the_receipt_open_and_blocks_the_next_occurrence",
    );
    h.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn scheduling_requires_an_existing_project_and_approved_workflow() {
    let home = tempfile::tempdir().unwrap();
    let h = start(home.path()).await;
    let (project, _) = create_project(&h, home.path(), "Schedule validation").await;
    let draft = workflow(&h, true, false).await;
    let approved = workflow(&h, true, true).await;
    for invalid in [
        target(&project, &draft),
        target("missing-project", &approved),
    ] {
        let (status, body) = h.api.call(Method::POST, "/api/cron", Some(json!({
            "name":"Invalid", "enabled":true, "schedule":{"kind":"every", "interval_seconds":3600}, "target":invalid
        }))).await;
        assert!(status.is_client_error(), "{status}: {body}");
    }
    let (status, body) = h.api.call(Method::POST, "/api/cron", Some(json!({
        "name":"Legacy", "enabled":true, "schedule":{"kind":"every", "interval_seconds":3600},
        "target":{"kind":"workflow_run","workflow_id":approved}
    }))).await;
    assert!(
        status.is_client_error(),
        "new legacy Workflow schedule accepted: {status} {body}"
    );
    assert_ne!(status, StatusCode::INTERNAL_SERVER_ERROR);
    h.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_project_caller_cannot_read_another_projects_schedule_or_runs() {
    use rushdino_agent::caller::Caller;

    let home = tempfile::tempdir().unwrap();
    let h = start(home.path()).await;
    let (project_a, conversation) = create_project(&h, home.path(), "Schedule access A").await;
    let (project_b, _) = create_project(&h, home.path(), "Schedule access B").await;
    let process = workflow(&h, true, true).await;
    let a = create_job(&h, target(&project_a, &process)).await;
    let mut secret_target = target(&project_b, &process);
    secret_target["request"] = json!("private-project-b-schedule");
    let b = create_job(&h, secret_target).await;
    due(&h, &b).await;
    let (b_receipt, _) = task_for_run(&h, &b, 1).await;
    let token = crate::support::caller_token(
        &h.state,
        Caller {
            actor: "stego".into(),
            conversation: Some(conversation),
            project: Some(project_a),
            ..Default::default()
        },
    );
    let (status, list) = h
        .api
        .call_as(token.secret(), Method::GET, "/api/cron", Value::Null)
        .await;
    assert_eq!(status, StatusCode::OK, "{list}");
    let items = list["items"].as_array().expect("schedule list");
    assert!(items.iter().any(|item| item["id"] == a), "{list}");
    assert!(!items.iter().any(|item| item["id"] == b), "{list}");
    assert!(
        !list.to_string().contains("private-project-b-schedule"),
        "{list}"
    );
    for suffix in ["", "/runs"] {
        let (status, body) = h
            .api
            .call_as(
                token.secret(),
                Method::GET,
                &format!("/api/cron/{a}{suffix}"),
                Value::Null,
            )
            .await;
        assert_eq!(status, StatusCode::OK, "own schedule {suffix}: {body}");
        let (status, body) = h
            .api
            .call_as(
                token.secret(),
                Method::GET,
                &format!("/api/cron/{b}{suffix}"),
                Value::Null,
            )
            .await;
        assert!(
            status == StatusCode::FORBIDDEN || status == StatusCode::NOT_FOUND,
            "other schedule {suffix}: {status} {body}"
        );
        assert!(
            !body.to_string().contains("private-project-b-schedule"),
            "{body}"
        );
        assert!(
            !body.to_string().contains(b_receipt["id"].as_str().unwrap()),
            "{body}"
        );
    }
    let mut evidence = Evidence(Vec::new());
    evidence.record("project_a_list", list);
    evidence.write(
        "cron_task_project_scope",
        "cron_task_automation::a_project_caller_cannot_read_another_projects_schedule_or_runs",
    );
    h.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn workflow_disabled_before_firing_settles_the_receipt_without_duplicates() {
    let home = tempfile::tempdir().unwrap();
    let h = start(home.path()).await;
    let (project, _) = create_project(&h, home.path(), "Disabled scheduled Workflow").await;
    let process = workflow(&h, true, true).await;
    let job = create_job(&h, target(&project, &process)).await;
    let graph = script_graph(
        "Run the scheduled check",
        &[CRITERION],
        vec![script_node("check", &[], "Scheduled evidence", 60)],
    );
    let (status, disabled) = h.api.call(Method::PUT, &format!("/api/processes/{process}"), Some(json!({
        "expectedVersion":1, "name":"Disabled scheduled check", "purpose":"Run a scheduled check",
        "instructions":"Run the fixed check", "completionCriteria":[CRITERION], "enabled":false,
        "maxNodes":4, "mode":"fixed", "validator":graph["validator"], "graph":graph
    }))).await;
    assert_eq!(status, StatusCode::OK, "{disabled}");
    let approved = h
        .api
        .post(
            &format!("/api/processes/{process}/approve"),
            json!({"expectedVersion":2}),
        )
        .await;
    assert_eq!(approved["reviewState"], "approved", "{approved}");
    assert_eq!(approved["enabled"], false, "{approved}");
    due(&h, &job).await;
    let receipt = wait_until("disabled Workflow receipt to settle", || async {
        rushdino_server::cron_runtime::tick(&h.state.engine().unwrap()).await;
        let found = runs(&h, &job).await;
        found.into_iter().find(|run| run["completedAt"].is_string())
    })
    .await;
    assert_eq!(receipt["status"], "error", "{receipt}");
    assert!(
        receipt["error"]
            .as_str()
            .is_some_and(|error| error.to_ascii_lowercase().contains("disabled")),
        "{receipt}"
    );
    for _ in 0..2 {
        rushdino_server::cron_runtime::tick(&h.state.engine().unwrap()).await;
    }
    let history = runs(&h, &job).await;
    assert_eq!(history.len(), 1, "{history:?}");
    assert_eq!(history[0]["id"], receipt["id"]);
    let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM tasks WHERE project_id=?")
        .bind(&project)
        .fetch_one(h.state.pool().as_ref())
        .await
        .expect("count Tasks");
    assert!(count <= 1, "recovery duplicated Task: {count}");
    let detail = h.api.get(&format!("/api/cron/{job}")).await;
    assert_ne!(detail["job"]["state"], "running", "{detail}");
    let mut evidence = Evidence(Vec::new());
    evidence.record(
        "disabled_workflow",
        json!({"receipt":receipt,"job":detail["job"],"taskCount":count}),
    );
    evidence.write("cron_task_disabled_workflow", "cron_task_automation::workflow_disabled_before_firing_settles_the_receipt_without_duplicates");
    h.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn reentrant_schedule_recovers_a_claim_with_an_older_attention_receipt() {
    let home = tempfile::tempdir().unwrap();
    let h = start(home.path()).await;
    let (project, _) = create_project(&h, home.path(), "Reentrant recovery").await;
    let process = workflow(&h, false, true).await;
    let created = h.api.post("/api/cron", json!({
        "name":"Reentrant recovery", "enabled":true, "reentrant":true,
        "schedule":{"kind":"every", "interval_seconds":3600}, "target":target(&project, &process)
    })).await;
    let job = created["id"].as_str().expect("job id").to_owned();
    assert_eq!(created["reentrant"], true, "{created}");
    due(&h, &job).await;
    let (first_run, first_task) = task_for_run(&h, &job, 1).await;
    assert_eq!(first_task["state"], "needs_attention", "{first_task}");
    assert!(first_run["completedAt"].is_null(), "{first_run}");
    let first_id = first_task["id"].as_str().unwrap().to_owned();

    // Claim the next due occurrence, then stop before begin_run writes its receipt.
    sqlx::query("UPDATE cron_jobs SET next_run_at=? WHERE id=?")
        .bind((chrono::Utc::now() - chrono::Duration::minutes(1)).to_rfc3339())
        .bind(&job)
        .execute(h.state.pool().as_ref())
        .await
        .expect("next occurrence due");
    let claimed = h
        .state
        .engine()
        .unwrap()
        .claim_due_cron_jobs(8)
        .await
        .expect("claim due job");
    assert!(claimed.iter().any(|item| item.id == job), "job not claimed");
    let before = h.api.get(&format!("/api/cron/{job}")).await;
    assert_eq!(before["job"]["state"], "running", "{before}");
    assert_eq!(
        runs(&h, &job).await.len(),
        1,
        "claim should precede its receipt"
    );
    h.stop().await;

    let reopened = start(home.path()).await;
    let second = wait_until("reentrant schedule to run after restart", || async {
        rushdino_server::cron_runtime::tick(&reopened.state.engine().unwrap()).await;
        let history = runs(&reopened, &job).await;
        history
            .into_iter()
            .find(|run| run["id"] != first_run["id"] && run["taskId"].is_string())
    })
    .await;
    let second_id = second["taskId"].as_str().unwrap();
    assert_ne!(second_id, first_id);
    let first_after = reopened.api.get(&format!("/api/tasks/{first_id}")).await;
    assert_eq!(first_after["state"], "needs_attention", "{first_after}");
    let history = runs(&reopened, &job).await;
    assert_eq!(history.len(), 2, "{history:?}");
    assert_eq!(
        history
            .iter()
            .filter(|run| run["taskId"] == first_id)
            .count(),
        1,
        "{history:?}"
    );
    let task_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM tasks WHERE project_id=?")
        .bind(&project)
        .fetch_one(reopened.state.pool().as_ref())
        .await
        .expect("count Tasks");
    assert_eq!(task_count, 2, "restart must not duplicate the first Task");
    let mut evidence = Evidence(Vec::new());
    evidence.record("before_restart", before);
    evidence.record(
        "after_restart",
        json!({"runs":history,"firstTask":first_after,"taskCount":task_count}),
    );
    evidence.write(
        "cron_task_reentrant_recovery",
        "cron_task_automation::reentrant_schedule_recovers_a_claim_with_an_older_attention_receipt",
    );
    reopened.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn manual_agent_turn_does_not_block_other_cron_requests() {
    use std::time::Duration;

    let home = tempfile::tempdir().unwrap();
    let h = start(home.path()).await;
    let marker = "cron-held-provider-request";
    let job = create_job(&h, json!({"kind":"agent_turn", "message":marker})).await;
    let barrier = h.llm.pause_request_containing(marker);
    let run = async {
        h.api
            .call(Method::POST, &format!("/api/cron/{job}/run"), None)
            .await
    };
    let concurrent = async {
        tokio::time::timeout(Duration::from_secs(10), barrier.wait_for_request())
            .await
            .expect("agent turn reached provider");
        let observed = tokio::time::timeout(
            Duration::from_secs(10),
            h.api.call(Method::GET, &format!("/api/cron/{job}"), None),
        )
        .await;
        barrier.release();
        observed
    };
    let ((run_status, result), concurrent_result) = tokio::join!(run, concurrent);
    let (status, detail) = concurrent_result.expect("cron read blocked while provider was waiting");
    assert_eq!(status, StatusCode::OK, "{detail}");
    assert_eq!(detail["job"]["id"], job, "{detail}");
    assert!(run_status.is_success(), "{run_status}: {result}");
    let mut evidence = Evidence(Vec::new());
    evidence.record("concurrent_read", detail);
    evidence.record("manual_run", result);
    evidence.write(
        "cron_task_concurrent_agent_turn",
        "cron_task_automation::manual_agent_turn_does_not_block_other_cron_requests",
    );
    h.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn changed_target_releases_a_scheduler_claim_and_runs_the_new_target() {
    let home = tempfile::tempdir().unwrap();
    let h = start(home.path()).await;
    let (old_project, _) = create_project(&h, home.path(), "Original schedule scope").await;
    let (new_project, _) = create_project(&h, home.path(), "New schedule scope").await;
    let process = workflow(&h, true, true).await;
    let job = create_job(&h, target(&old_project, &process)).await;
    sqlx::query("UPDATE cron_jobs SET next_run_at=? WHERE id=?")
        .bind((chrono::Utc::now() - chrono::Duration::minutes(1)).to_rfc3339())
        .bind(&job)
        .execute(h.state.pool().as_ref())
        .await
        .expect("job due");
    let engine = h.state.engine().unwrap();
    let claim = engine
        .claim_due_cron_jobs(8)
        .await
        .expect("claim due job")
        .into_iter()
        .find(|item| item.id == job)
        .expect("claimed job");
    assert_eq!(
        h.api.get(&format!("/api/cron/{job}")).await["job"]["state"],
        "running"
    );

    // Change the claimed schedule through the public update API before dispatch.
    let (status, changed) = h
        .api
        .call(
            Method::PATCH,
            &format!("/api/cron/{job}"),
            Some(json!({"target":target(&new_project, &process)})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{changed}");
    // Advance the schedule clock and obtain a distinct claim for the changed target.
    sqlx::query("UPDATE cron_jobs SET next_run_at=? WHERE id=?")
        .bind((chrono::Utc::now() - chrono::Duration::minutes(1)).to_rfc3339())
        .bind(&job)
        .execute(h.state.pool().as_ref())
        .await
        .expect("updated job due");
    let current = engine
        .claim_due_cron_jobs(8)
        .await
        .expect("claim updated job")
        .into_iter()
        .find(|item| item.id == job)
        .expect("updated claim");
    let refused = engine
        .run_claimed_cron_job(claim)
        .await
        .expect_err("a stale claim must not dispatch");
    assert!(!refused.to_string().is_empty());
    assert!(
        runs(&h, &job).await.is_empty(),
        "stale claim must not write a receipt"
    );
    let state = h.api.get(&format!("/api/cron/{job}")).await;
    assert_eq!(
        state["job"]["state"], "running",
        "stale claim released current claim: {state}"
    );
    engine
        .run_claimed_cron_job(current)
        .await
        .expect("updated claim must remain runnable");
    let (run, task) = task_for_run(&h, &job, 1).await;
    assert_eq!(task["projectId"], new_project, "{task}");
    let old_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM tasks WHERE project_id=?")
        .bind(&old_project)
        .fetch_one(h.state.pool().as_ref())
        .await
        .expect("old scope Tasks");
    let new_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM tasks WHERE project_id=?")
        .bind(&new_project)
        .fetch_one(h.state.pool().as_ref())
        .await
        .expect("new scope Tasks");
    assert_eq!((old_count, new_count), (0, 1));
    let mut evidence = Evidence(Vec::new());
    evidence.record("current_claim_after_stale_dispatch", state);
    evidence.record(
        "new_target",
        json!({"run":run,"task":task,"oldCount":old_count,"newCount":new_count}),
    );
    evidence.write(
        "cron_task_changed_claim",
        "cron_task_automation::changed_target_releases_a_scheduler_claim_and_runs_the_new_target",
    );
    h.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn legacy_caller_policy_does_not_block_scheduled_task_admission() {
    use rushdino_agent::caller::{Caller, PermissionPolicy, Turn};
    let home = tempfile::tempdir().unwrap();
    let h = start(home.path()).await;
    let (project, conversation) = create_project(&h, home.path(), "Legacy policy").await;
    let process = workflow(&h, true, true).await;
    for policy in [PermissionPolicy::AutoReview, PermissionPolicy::FullAccess] {
        let token = crate::support::caller_token(
            &h.state,
            Caller {
                actor: "main".into(),
                turn: Turn::Main,
                conversation: Some(conversation.clone()),
                project: Some(project.clone()),
                permission_policy: policy,
                ..Default::default()
            },
        );
        let (status, body) = h
            .api
            .call_as(
                token.secret(),
                Method::POST,
                "/api/cron",
                json!({
                    "name":"Legacy policy schedule", "enabled":true,
                    "schedule":{"kind":"every", "interval_seconds":3600},
                    "target":target(&project, &process)
                }),
            )
            .await;
        assert!(status.is_success(), "{policy:?}: {status} {body}");
    }
    h.stop().await;
}
