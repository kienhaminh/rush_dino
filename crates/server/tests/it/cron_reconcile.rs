//! A scheduled Workflow receipt that a crash left without a Workflow id is settled by
//! the next scheduler tick without holding up the other due jobs. Production
//! `build_app_with_state`, real migrations, HMAC, a recorded LLM at the HTTP
//! seam, and the scheduler's own `cron_runtime::tick`, called directly instead
//! of waiting for its 30 s interval. Evidence goes to
//! `$CARGO_TARGET_TMPDIR/cron_reconcile_*/`.
//!
//! Failure modes this guards:
//! - a receipt whose template is gone, or whose copy admission refuses, fails
//!   the claim, so no due job runs in that tick or any later one;
//! - such a receipt stays pending, or completes without naming the template
//!   or the uncovered criterion;
//! - the failed receipt does not count toward the job's auto-pause, or leaves
//!   the job marked running;
//! - a Workflow store outage fails the receipt for good instead of leaving it
//!   for the next tick;
//! - an unreadable job or receipt row panics or fails the whole tick;
//! - a tick settles the receipt of a run still in flight, so it completes
//!   twice and its failure counts twice.
use crate::support::{
    server::{open_db, wait_until},
    spec_flow::{approve, graph, Evidence, LOGIN},
    tool_llm::ToolHarness,
    two_part_workflow::{enable_scripts, script_graph, script_node},
};

use serde_json::{json, Value};
use sqlx::SqlitePool;
use std::sync::atomic::{AtomicBool, Ordering};

struct Scheduler {
    h: ToolHarness,
    db: SqlitePool,
    project: String,
    conversation: String,
    template: String,
    _home: tempfile::TempDir,
}

impl Scheduler {
    async fn start() -> Self {
        let home = tempfile::tempdir().expect("home");
        let h = ToolHarness::start(home.path(), enable_scripts).await;
        let db = open_db(home.path()).await;
        let (project, conversation) = h.create_project("Alpha").await;
        approve(&h, &project, &conversation, LOGIN).await;
        let template = format!("work_{}", uuid::Uuid::new_v4());
        let revision = format!("revision_{}", uuid::Uuid::new_v4());
        let owner: String =
            sqlx::query_scalar("SELECT operator_id FROM operator WHERE singleton=1")
                .fetch_one(&db)
                .await
                .expect("operator");
        let now = chrono::Utc::now().to_rfc3339();
        let graph: rushdino_common::orchestration::WorkflowGraph = serde_json::from_value(graph(
            json!([{"slug": "login", "revision": 1, "outOfScope": ["AC-3"]}]),
        ))
        .expect("historical Workflow graph");
        let digest = rushdino_common::orchestration::workflow_graph_digest(&graph)
            .expect("historical Workflow digest");
        sqlx::query("INSERT INTO works (work_id,owner_id,command_id,request,objective,criteria_json,conversation_id,admission_json,budget_limits_json,deadline_at,state,reason,work_version,event_cursor,revision_id,created_at,updated_at) VALUES (?,?,?,'Ship the login change','Ship the login change','[\"The login change ships\"]',?,'{}','{}','2099-01-01T00:00:00Z','queued','draft',1,1,?,?,?)")
            .bind(&template).bind(&owner).bind(format!("create-{template}"))
            .bind(&conversation).bind(&revision).bind(&now).bind(&now)
            .execute(&db).await.expect("historical Workflow");
        sqlx::query("INSERT INTO workflow_revisions (revision_id,owner_id,work_id,ordinal,graph_json,graph_digest,created_at) VALUES (?,?,?,1,?,?,?)")
            .bind(&revision).bind(&owner).bind(&template)
            .bind(serde_json::to_string(&graph).expect("serialize historical Workflow graph"))
            .bind(&digest)
            .bind(&now).execute(&db).await.expect("historical Workflow graph");
        sqlx::query("INSERT INTO work_project_context (work_id,project_id) VALUES (?,?)")
            .bind(&template)
            .bind(&project)
            .execute(&db)
            .await
            .expect("historical Workflow Project");
        let template_context: Option<(String, Option<String>)> = sqlx::query_as(
            "SELECT project_id, agent_id FROM work_project_context WHERE work_id = ?",
        )
        .bind(&template)
        .fetch_optional(&db)
        .await
        .expect("template Project context");
        assert_eq!(template_context, Some((project.clone(), None)));
        Self {
            h,
            db,
            project,
            conversation,
            template,
            _home: home,
        }
    }

    async fn job(&self, name: &str, target: Value, schedule: Value) -> String {
        let job = self
            .h
            .api
            .post(
                "/api/cron",
                json!({"name": name, "schedule": schedule, "target": target, "enabled": true}),
            )
            .await;
        job["id"]
            .as_str()
            .unwrap_or_else(|| panic!("cron job id: {job}"))
            .to_owned()
    }

    async fn template_job(&self, name: &str) -> String {
        let id = uuid::Uuid::new_v4().to_string();
        let now = chrono::Utc::now().to_rfc3339();
        sqlx::query("INSERT INTO cron_jobs (id,name,description,schedule_kind,schedule_payload,target_kind,target_payload,work_id,enabled,reentrant,state,next_run_at,created_at,updated_at) VALUES (?,?,'','at',?,'workflow_run',?,?,1,0,'active',?,?,?)")
            .bind(&id).bind(name)
            .bind(json!({"kind": "at", "run_at": "2099-01-01T00:00:00Z"}).to_string())
            .bind(json!({"kind": "workflow_run", "workflow_id": self.template}).to_string())
            .bind(&self.template).bind("2099-01-01T00:00:00Z").bind(&now).bind(&now)
            .execute(&self.db).await.expect("historical cron job");
        id
    }

    /// Leaves the receipt `begin_run` writes before the Workflow is copied.
    async fn crash_before_dispatch(&self, job: &str) -> String {
        let run = uuid::Uuid::new_v4().to_string();
        let now = chrono::Utc::now().to_rfc3339();
        sqlx::query(
            "INSERT INTO cron_job_runs (id, job_id, status, trigger_kind, started_at, created_at) \
             VALUES (?1, ?2, 'running', 'schedule', ?3, ?3)",
        )
        .bind(&run)
        .bind(job)
        .bind(&now)
        .execute(&self.db)
        .await
        .expect("pending receipt");
        sqlx::query("UPDATE cron_jobs SET state='running', last_run_at=?1 WHERE id=?2")
            .bind(&now)
            .bind(job)
            .execute(&self.db)
            .await
            .expect("job running");
        run
    }

    async fn due_ping(&self, name: &str) -> String {
        let job = self
            .job(
                name,
                json!({"kind": "agent_turn", "message": "ping", "title": "Hourly ping"}),
                json!({"kind": "every", "interval_seconds": 3600}),
            )
            .await;
        sqlx::query("UPDATE cron_jobs SET next_run_at=? WHERE id=?")
            .bind((chrono::Utc::now() - chrono::Duration::minutes(1)).to_rfc3339())
            .bind(&job)
            .execute(&self.db)
            .await
            .expect("make ping due");
        job
    }

    async fn tick(&self) {
        let engine = self.h.state.engine().expect("engine");
        rushdino_server::cron_runtime::tick(&engine).await;
    }

    async fn runs(&self, job: &str) -> Vec<Value> {
        let runs = self.h.api.get(&format!("/api/cron/{job}/runs")).await;
        runs["items"].as_array().cloned().unwrap_or_default()
    }

    async fn receipt(&self, job: &str, run: &str) -> Value {
        let runs = self.runs(job).await;
        runs.iter()
            .find(|r| r["id"] == run)
            .cloned()
            .unwrap_or_else(|| panic!("receipt {run}: {runs:?}"))
    }

    async fn ping_ran(&self, job: &str) -> Value {
        wait_until("the due ping to run in the same tick", || async {
            self.runs(job)
                .await
                .into_iter()
                .find(|run| run["triggerKind"] == "schedule" && run["status"] == "ok")
        })
        .await
    }

    /// Asserts the stalled receipt failed naming `expected`, counted once, and
    /// freed the job.
    async fn assert_failed(
        &self,
        case: &str,
        evidence: &mut Evidence,
        job: &str,
        run: &str,
        expected: &[&str],
    ) {
        let receipt = self.receipt(job, run).await;
        evidence.record("stalled.receipt", receipt.clone());
        assert_eq!(receipt["status"], "error", "{case}: {receipt}");
        assert!(receipt["completedAt"].is_string(), "{case}: {receipt}");
        assert!(receipt["workflowId"].is_null(), "{case}: {receipt}");
        let error = receipt["error"].as_str().unwrap_or_default();
        for part in expected {
            assert!(
                error.contains(part),
                "{case}: {part} missing from {receipt}"
            );
        }
        let detail = self.h.api.get(&format!("/api/cron/{job}")).await;
        evidence.record("stalled.job", detail["job"].clone());
        assert_eq!(detail["job"]["consecutiveFailures"], 1, "{case}: {detail}");
        assert_eq!(detail["job"]["state"], "error", "{case}: {detail}");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_template_that_cannot_be_copied_does_not_stall_the_scheduler() {
    for case in ["missing_template", "refused_copy"] {
        let mut evidence = Evidence(Vec::new());
        let s = Scheduler::start().await;
        let stalled = s.template_job("nightly login check").await;
        let expected = if case == "missing_template" {
            sqlx::query(
                "UPDATE cron_jobs SET work_id=?1, target_payload=json_set(target_payload, '$.workflow_id', ?1) \
                 WHERE id=?2",
            )
            .bind("work_gone")
            .bind(&stalled)
            .execute(&s.db)
            .await
            .expect("drop template");
            vec!["work_gone".to_owned()]
        } else {
            approve(
                &s.h,
                &s.project,
                &s.conversation,
                &format!("{LOGIN}- AC-4: unlocks are audited.\n"),
            )
            .await;
            vec!["AC-4".to_owned(), s.template.clone()]
        };
        let run = s.crash_before_dispatch(&stalled).await;
        let ping = s.due_ping("hourly ping").await;

        s.tick().await;

        let expected: Vec<&str> = expected.iter().map(String::as_str).collect();
        evidence.record("case", json!(case));
        s.assert_failed(case, &mut evidence, &stalled, &run, &expected)
            .await;
        let ran = s.ping_ran(&ping).await;
        evidence.record("healthy.run", ran);
        evidence.write(
            &format!("cron_reconcile_{case}"),
            "cron_reconcile::a_template_that_cannot_be_copied_does_not_stall_the_scheduler",
        );
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_workflow_store_outage_leaves_the_receipt_for_the_next_tick() {
    let mut evidence = Evidence(Vec::new());
    let s = Scheduler::start().await;
    let job = s.template_job("nightly login check").await;
    let run = s.crash_before_dispatch(&job).await;

    let rename = |from: &str, to: &str| format!("ALTER TABLE {from} RENAME TO {to}");
    sqlx::query(&rename(
        "work_command_receipts",
        "work_command_receipts_away",
    ))
    .execute(&s.db)
    .await
    .expect("take the Workflow store down");
    s.tick().await;
    sqlx::query(&rename(
        "work_command_receipts_away",
        "work_command_receipts",
    ))
    .execute(&s.db)
    .await
    .expect("bring the Workflow store back");

    let held = s.receipt(&job, &run).await;
    evidence.record("locked.receipt", held.clone());
    assert_eq!(held["status"], "running", "{held}");
    assert!(held["workflowId"].is_null(), "{held}");
    assert!(held["completedAt"].is_null(), "{held}");
    let detail = s.h.api.get(&format!("/api/cron/{job}")).await;
    evidence.record("locked.job", detail["job"].clone());
    assert_eq!(detail["job"]["consecutiveFailures"], 0, "{detail}");

    s.tick().await;
    let resumed = s.receipt(&job, &run).await;
    evidence.record("released.receipt", resumed.clone());
    assert!(resumed["workflowId"].is_string(), "{resumed}");
    let scheduled_context: (String, Option<String>) =
        sqlx::query_as("SELECT project_id, agent_id FROM work_project_context WHERE work_id = ?")
            .bind(
                resumed["workflowId"]
                    .as_str()
                    .expect("scheduled workflow id"),
            )
            .fetch_one(&s.db)
            .await
            .expect("scheduled Workflow Project context");
    assert_eq!(scheduled_context, (s.project.clone(), None));
    evidence.write(
        "cron_reconcile_workflow_store_outage",
        "cron_reconcile::a_workflow_store_outage_leaves_the_receipt_for_the_next_tick",
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn unreadable_cron_rows_do_not_stall_the_scheduler() {
    let mut evidence = Evidence(Vec::new());
    let s = Scheduler::start().await;
    let mismatched = s.template_job("nightly login check").await;
    let mismatched_run = s.crash_before_dispatch(&mismatched).await;
    sqlx::query(
        "UPDATE cron_jobs SET target_payload='{\"kind\":\"agent_turn\",\"message\":\"x\"}' WHERE id=?",
    )
    .bind(&mismatched)
    .execute(&s.db)
    .await
    .expect("garble the workflow-run job");
    let garbled = s.due_ping("garbled ping").await;
    sqlx::query(
        "UPDATE cron_jobs SET target_payload='{\"kind\":\"unknown\"}', next_run_at=? WHERE id=?",
    )
    .bind((chrono::Utc::now() - chrono::Duration::minutes(2)).to_rfc3339())
    .bind(&garbled)
    .execute(&s.db)
    .await
    .expect("garble the job");
    let ping = s.due_ping("hourly ping").await;
    let rows: Vec<(String, String, Option<String>, String)> =
        sqlx::query_as("SELECT id, state, work_id, target_payload FROM cron_jobs ORDER BY id")
            .fetch_all(&s.db)
            .await
            .expect("cron rows");
    evidence.record("unreadable.rows", json!(rows));

    s.tick().await;

    let ran = s.ping_ran(&ping).await;
    evidence.record("healthy.run", ran);
    let (status, completed): (String, Option<String>) =
        sqlx::query_as("SELECT status, completed_at FROM cron_job_runs WHERE id=?")
            .bind(&mismatched_run)
            .fetch_one(&s.db)
            .await
            .expect("mismatched receipt");
    evidence.record(
        "unreadable.receipt",
        json!({"status": status, "completedAt": completed}),
    );
    assert_eq!((status.as_str(), completed), ("running", None));
    evidence.write(
        "cron_reconcile_unreadable_rows",
        "cron_reconcile::unreadable_cron_rows_do_not_stall_the_scheduler",
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_tick_during_a_manual_run_leaves_its_receipt_to_the_run() {
    let mut evidence = Evidence(Vec::new());
    let s = Scheduler::start().await;
    let criteria = "The scheduled check returns evidence";
    let graph = script_graph(
        "Run the scheduled check",
        &[criteria],
        vec![script_node("check", &[], "Evidence", 60)],
    );
    let process = s
        .h
        .api
        .post(
            "/api/processes",
            json!({
                "expectedVersion": 0, "name": "Scheduled check", "purpose": "Run the check",
                "instructions": "Run the check", "completionCriteria": [criteria], "enabled": true,
                "maxNodes": 4, "mode": "fixed", "validator": graph["validator"], "graph": graph
            }),
        )
        .await;
    let process_id = process["id"].as_str().expect("process id");
    let approved =
        s.h.api
            .post(
                &format!("/api/processes/{process_id}/approve"),
                json!({"expectedVersion": 1}),
            )
            .await;
    assert_eq!(approved["reviewState"], "approved", "{approved}");
    let project =
        s.h.api
            .post(
                "/api/projects",
                json!({"name":"Scheduled Task", "path":s._home.path()}),
            )
            .await;
    let project_id = project["id"].as_str().expect("scheduled Task Project");

    for attempt in 0..20 {
        let target = json!({"kind":"task", "project_id":project_id, "title":"Scheduled check",
            "request":"Run the check", "criteria":[criteria], "workflow_id":process_id});
        let job = s
            .job(
                &format!("check {attempt}"),
                target.clone(),
                json!({"kind":"at", "run_at":"2099-01-01T00:00:00Z"}),
            )
            .await;
        let mut invalid = target;
        invalid["project_id"] = json!("project_missing");
        sqlx::query("UPDATE cron_jobs SET target_payload=? WHERE id=?")
            .bind(invalid.to_string())
            .bind(&job)
            .execute(&s.db)
            .await
            .expect("remove target Project");
        let done = AtomicBool::new(false);
        let run = async {
            let ran =
                s.h.api
                    .call(reqwest::Method::POST, &format!("/api/cron/{job}/run"), None)
                    .await;
            done.store(true, Ordering::SeqCst);
            ran
        };
        let ticks = async {
            let mut ticks = 0;
            while !done.load(Ordering::SeqCst) {
                s.tick().await;
                ticks += 1;
            }
            ticks
        };
        let ((status, body), ticks) = tokio::join!(run, ticks);
        assert!(!status.is_success(), "{status} {body}");

        let runs = s.runs(&job).await;
        let detail = s.h.api.get(&format!("/api/cron/{job}")).await;
        evidence.record(
            &format!("attempt{attempt}"),
            json!({"ticks": ticks, "runs": runs, "job": detail["job"]}),
        );
        assert_eq!(runs.len(), 1, "{runs:?}");
        assert_eq!(runs[0]["status"], "error", "{runs:?}");
        assert!(
            runs[0]["error"]
                .as_str()
                .is_some_and(|e| e.contains("Project")),
            "{runs:?}"
        );
        assert_eq!(detail["job"]["consecutiveFailures"], 1, "{detail}");
        assert_eq!(
            detail["job"]["failingRunIds"],
            json!([runs[0]["id"]]),
            "{detail}"
        );
    }
    evidence.write(
        "cron_reconcile_manual_run_race",
        "cron_reconcile::a_tick_during_a_manual_run_leaves_its_receipt_to_the_run",
    );
}
