//! A Workflow bound to Specs is admitted only when it covers every criterion of
//! the approved revision, and its Verifier scores those criteria. Production
//! `build_app_with_state`, real migrations, HMAC, a recorded LLM at the HTTP
//! seam for the PM, the Workflow nodes and the Verifier. Evidence goes to
//! `$CARGO_TARGET_TMPDIR/project_workflow_specs/`.
//!
//! Failure modes this guards:
//! - a Workflow leaves a Spec criterion uncovered and not marked out of scope;
//! - a Workflow binds a stale or unknown revision, or covers a criterion the
//!   revision does not have;
//! - a Workflow created by a Project PM through Main loses its Project attribution;
//! - the Verifier never sees the Spec criteria, or sees out-of-scope ones;
//! - a failed Spec criterion leaves no Spec drift Issue, or repeats do not count;
//! - a scheduled run keeps binding the revision its template was admitted on,
//!   is not attributed to the Project, or hangs before its Verifier;
//! - a scheduled run whose Spec gained an uncovered criterion starts anyway,
//!   or fails without naming the criterion;
//! - a scheduled run fails because its Spec dropped a criterion the source
//!   Workflow covers or marks out of scope.
use crate::support::{
    spec_flow::{
        approve, create_workflow, graph, last_verifier_criteria, start, wait_terminal, Evidence,
        LOGIN,
    },
    tool_llm::ToolHarness,
};

use reqwest::{Method, StatusCode};
use serde_json::{json, Value};

async fn run_workflow(h: &ToolHarness, conversation: &str, specs: Value) -> Value {
    let id = create_workflow(h, conversation, specs).await;
    start(h, &id).await;
    wait_terminal(h, &id).await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn plans_cover_their_specs_and_verify_them() {
    let mut evidence = Evidence(Vec::new());
    let home = tempfile::tempdir().expect("home");
    let h = ToolHarness::start(home.path(), |_| {}).await;
    let (a, conv_a) = h.create_project("Alpha").await;

    approve(&h, &a, &conv_a, LOGIN).await;

    // Admission refuses a Workflow that does not match the approved revision.
    for (case, specs, expected) in [
        (
            "uncovered",
            json!([{"slug": "login", "revision": 1}]),
            "AC-3 covered by no node",
        ),
        (
            "stale",
            json!([{"slug": "login", "revision": 2}]),
            "approved at r1, not r2",
        ),
        (
            "unknown_criterion",
            json!([{"slug": "login", "revision": 1, "outOfScope": ["AC-3", "AC-9"]}]),
            "has no AC-9",
        ),
        (
            "unknown_spec",
            json!([{"slug": "billing", "revision": 1}]),
            "spec_cover_invalid",
        ),
    ] {
        let refused = h
            .tool(
                &conv_a,
                "workflow",
                json!({"action": "create", "graph": graph(specs)}),
            )
            .await;
        evidence.record(&format!("refused.{case}"), json!(refused));
        assert!(refused.contains(expected), "{case}: {refused}");
    }
    let workflows = h.api.get(&format!("/api/projects/{a}/workflows")).await;
    assert_eq!(
        workflows["items"].as_array().map(Vec::len),
        Some(0),
        "{workflows}"
    );

    // A failed Spec criterion raises Spec drift; repeats count.
    let bound = json!([{"slug": "login", "revision": 1, "outOfScope": ["AC-3"]}]);
    *h.llm.fail_criteria_with.lock().unwrap() = Some("AC-2".into());
    for run in 1..=2 {
        let workflow = run_workflow(&h, &conv_a, bound.clone()).await;
        evidence.record(&format!("drift.run{run}"), workflow.clone());
        assert_eq!(workflow["state"], "failed", "{workflow}");
        let detail = h.api.get(&format!("/api/projects/{a}/specs/login")).await;
        assert_eq!(detail["drift"][0]["criterion"], "AC-2", "{detail}");
        assert_eq!(detail["drift"][0]["occurrences"], run);
    }
    let verifier = last_verifier_criteria(&h);
    evidence.record("verifier.criteria", verifier.clone());
    assert_eq!(
        verifier,
        json!([
            "The login change ships",
            "Spec login r1: AC-1: sessions expire after 30 minutes of inactivity.",
            "Spec login r1: AC-2: five failed attempts lock the account."
        ])
    );

    *h.llm.fail_criteria_with.lock().unwrap() = None;
    let workflow = run_workflow(&h, &conv_a, bound).await;
    evidence.record("verified", workflow.clone());
    assert_eq!(workflow["state"], "completed", "{workflow}");
    let workflows = h.api.get(&format!("/api/projects/{a}/workflows")).await;
    assert_eq!(
        workflows["items"].as_array().map(Vec::len),
        Some(3),
        "{workflows}"
    );
    let specs = h.api.get(&format!("/api/projects/{a}/specs")).await;
    assert_eq!(specs["items"][0]["drift"], 2);

    evidence.write(
        "project_workflow_specs",
        "project_workflow_specs::plans_cover_their_specs_and_verify_them",
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn scheduled_runs_bind_the_current_revision() {
    let mut evidence = Evidence(Vec::new());
    let home = tempfile::tempdir().expect("home");
    let h = ToolHarness::start(home.path(), |_| {}).await;
    let (a, conv_a) = h.create_project("Alpha").await;
    approve(&h, &a, &conv_a, LOGIN).await;

    let template = create_workflow(
        &h,
        &conv_a,
        json!([{"slug": "login", "revision": 1, "outOfScope": ["AC-3"]}]),
    )
    .await;
    let template_context: (String, Option<String>) =
        sqlx::query_as("SELECT project_id, agent_id FROM work_project_context WHERE work_id = ?")
            .bind(&template)
            .fetch_one(h.state.pool().as_ref())
            .await
            .expect("template Project context");
    assert_eq!(template_context, (a.clone(), Some("rex".to_owned())));
    let mut jobs = Vec::new();
    for name in [
        "nightly login check",
        "weekly login check",
        "monthly login check",
    ] {
        let job = h
            .api
            .post(
                "/api/cron",
                json!({
                    "name": name,
                    "schedule": {"kind": "at", "run_at": "2099-01-01T00:00:00Z"},
                    "target": {"kind": "workflow_run", "workflow_id": template},
                }),
            )
            .await;
        jobs.push(job["id"].as_str().expect("cron job id").to_owned());
    }
    let (job, later, last) = (&jobs[0], &jobs[1], &jobs[2]);

    // r2 rewords a criterion under the same ids: the copy binds r2 and verifies it.
    approve(&h, &a, &conv_a, &LOGIN.replace("30 minutes", "15 minutes")).await;
    let (status, run) = h
        .api
        .call(Method::POST, &format!("/api/cron/{job}/run"), None)
        .await;
    evidence.record("rebound.run", run.clone());
    assert_eq!(status, StatusCode::OK, "{run}");
    let scheduled = run["workflowId"]
        .as_str()
        .expect("scheduled workflow")
        .to_owned();
    let scheduled_context: (String, Option<String>) =
        sqlx::query_as("SELECT project_id, agent_id FROM work_project_context WHERE work_id = ?")
            .bind(&scheduled)
            .fetch_one(h.state.pool().as_ref())
            .await
            .expect("scheduled Workflow Project context");
    assert_eq!(scheduled_context, (a.clone(), Some("rex".to_owned())));
    let detail = h.api.get(&format!("/api/workflows/{scheduled}")).await;
    evidence.record("rebound.workflow", detail["graph"]["specs"].clone());
    assert_eq!(detail["graph"]["specs"][0]["revision"], 2, "{detail}");
    let workflows = h.api.get(&format!("/api/projects/{a}/workflows")).await;
    assert!(
        workflows["items"]
            .as_array()
            .is_some_and(|items| items.iter().any(|p| p["workflowId"] == scheduled.as_str())),
        "{workflows}"
    );
    let finished = wait_terminal(&h, &scheduled).await;
    evidence.record("rebound.finished", finished["state"].clone());
    assert_eq!(finished["state"], "completed", "{finished}");
    let verifier = last_verifier_criteria(&h);
    evidence.record("rebound.verifier", verifier.clone());
    assert!(
        verifier.as_array().is_some_and(|c| c
            .iter()
            .any(|c| c == "Spec login r2: AC-1: sessions expire after 15 minutes of inactivity.")),
        "{verifier}"
    );

    // r3 adds a criterion the source Workflow does not cover: the run fails naming it.
    approve(
        &h,
        &a,
        &conv_a,
        &format!("{LOGIN}- AC-4: unlocks are audited.\n"),
    )
    .await;
    let (status, refused) = h
        .api
        .call(Method::POST, &format!("/api/cron/{later}/run"), None)
        .await;
    evidence.record("uncovered.run", refused.clone());
    assert_eq!(status, StatusCode::BAD_REQUEST, "{refused}");
    assert!(refused.to_string().contains("AC-4"), "{refused}");
    let runs = h.api.get(&format!("/api/cron/{later}/runs")).await;
    evidence.record("uncovered.runs", runs.clone());
    let latest = runs["items"][0].clone();
    assert_eq!(latest["status"], "error", "{runs}");
    assert!(
        latest["error"]
            .as_str()
            .is_some_and(|e| e.contains("AC-4") && e.contains(&template)),
        "{runs}"
    );

    // r4 drops AC-3 and AC-4: references to them fall away and the run starts.
    let dropped = LOGIN.replace("- AC-3: lockouts are audited.\n", "");
    approve(&h, &a, &conv_a, &dropped).await;
    let (status, run) = h
        .api
        .call(Method::POST, &format!("/api/cron/{last}/run"), None)
        .await;
    evidence.record("dropped.run", run.clone());
    assert_eq!(status, StatusCode::OK, "{run}");
    let dropped_plan = run["workflowId"]
        .as_str()
        .expect("scheduled workflow")
        .to_owned();
    let detail = h.api.get(&format!("/api/workflows/{dropped_plan}")).await;
    evidence.record("dropped.workflow", detail["graph"]["specs"].clone());
    assert_eq!(detail["graph"]["specs"][0]["revision"], 4, "{detail}");
    assert!(
        detail["graph"]["specs"][0]["outOfScope"].is_null(),
        "{detail}"
    );

    evidence.write(
        "project_workflow_specs_scheduled",
        "project_workflow_specs::scheduled_runs_bind_the_current_revision",
    );
}
