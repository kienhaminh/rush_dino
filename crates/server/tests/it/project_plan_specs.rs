//! A Plan bound to Specs is admitted only when it covers every criterion of
//! the approved revision, and its Verifier scores those criteria. Production
//! `build_app_with_state`, real migrations, HMAC, a recorded LLM at the HTTP
//! seam for the PM, the Plan nodes and the Verifier. Evidence goes to
//! `$CARGO_TARGET_TMPDIR/project_plan_specs/`.
//!
//! Failure modes this guards:
//! - a Plan leaves a Spec criterion uncovered and not marked out of scope;
//! - a Plan binds a stale or unknown revision, or covers a criterion the
//!   revision does not have;
//! - a Plan created in a Project conversation is not attributed to it;
//! - the Verifier never sees the Spec criteria, or sees out-of-scope ones;
//! - a failed Spec criterion leaves no Spec drift Issue, or repeats do not count;
//! - a scheduled run keeps binding the revision its template was admitted on,
//!   is not attributed to the Project, or hangs before its Verifier;
//! - a scheduled run whose Spec gained an uncovered criterion starts anyway,
//!   or fails without naming the criterion.
use std::time::Duration;

use crate::support::tool_llm::ToolHarness;

use reqwest::{Method, StatusCode};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

const LOGIN: &str = "# Login\n\n## Goal\nOperators sign in.\n\n## Scope\nPassword login only.\n\n\
## Acceptance criteria\n- AC-1: sessions expire after 30 minutes of inactivity.\n\
- AC-2: five failed attempts lock the account.\n- AC-3: lockouts are audited.\n";

struct Evidence(Vec<Value>);

impl Evidence {
    fn record(&mut self, case: &str, detail: Value) {
        let seq = self.0.len() + 1;
        self.0
            .push(json!({"seq": seq, "case": case, "detail": detail}));
    }
}

fn node(id: &str, covers: &[&str], depends_on: &[&str]) -> Value {
    json!({"id": id, "capability": "agent", "instructions": format!("Implement {id}."),
           "dependsOn": depends_on, "inputs": [], "outputs": [], "timeoutSeconds": 60,
           "maxAttempts": 1, "covers": covers})
}

fn graph(specs: Value) -> Value {
    json!({
        "schemaVersion": 2,
        "objective": "Ship the login change",
        "criteria": ["The login change ships"],
        "maxConcurrency": 1,
        "specs": specs,
        "nodes": [node("expiry", &["login#AC-1"], &[]), node("lockout", &["login#AC-2"], &["expiry"])]
    })
}

async fn approve(h: &ToolHarness, project: &str, conversation: &str, content: &str) {
    h.tool(
        conversation,
        "spec",
        json!({"action": "draft", "slug": "login", "title": "Login", "content": content}),
    )
    .await;
    let submitted: Value = serde_json::from_str(
        &h.tool(
            conversation,
            "spec",
            json!({"action": "submit", "slug": "login"}),
        )
        .await,
    )
    .unwrap();
    let revision = submitted["revision"]["id"].as_str().unwrap();
    let (status, body) = h
        .api
        .call(
            Method::POST,
            &format!("/api/projects/{project}/specs/login/revisions/{revision}/decision"),
            Some(json!({"decision": "approve"})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
}

async fn create_plan(h: &ToolHarness, conversation: &str, specs: Value) -> String {
    let created = h
        .tool(
            conversation,
            "plan",
            json!({"action": "create", "graph": graph(specs)}),
        )
        .await;
    let created: Value = serde_json::from_str(&created).unwrap_or_else(|_| panic!("{created}"));
    created["planId"].as_str().expect("plan id").to_owned()
}

async fn wait_terminal(h: &ToolHarness, id: &str) -> Value {
    for _ in 0..400 {
        let plan = h.api.get(&format!("/api/plans/{id}")).await;
        if matches!(plan["state"].as_str(), Some("completed" | "failed")) {
            return plan;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("plan {id} did not finish");
}

fn write_evidence(folder: &str, test: &str, evidence: &Evidence) {
    let dir = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(folder);
    std::fs::create_dir_all(&dir).expect("evidence dir");
    let manifest = json!({
        "test": test,
        "os": std::env::consts::OS,
        "arch": std::env::consts::ARCH,
        "model": "recorded OpenAI-compatible stream (no live inference)",
        "runtimeHome": "disposable tempdirs, removed after the test",
        "events": evidence.0.len(),
    });
    let events: String = evidence.0.iter().map(|e| format!("{e}\n")).collect();
    let files = [
        (
            "manifest.json",
            serde_json::to_string_pretty(&manifest).unwrap() + "\n",
        ),
        ("events.jsonl", events),
        (
            "REPLAY.txt",
            format!("cargo test -p rushdino-server --test it project_plan_specs::{test} -- --nocapture\n"),
        ),
    ];
    let mut sums = String::new();
    for (name, content) in &files {
        std::fs::write(dir.join(name), content).expect("write evidence");
        sums.push_str(&format!(
            "{:x}  {name}\n",
            Sha256::digest(content.as_bytes())
        ));
    }
    std::fs::write(dir.join("SHA256SUMS"), sums).expect("write sums");
}

async fn run_plan(h: &ToolHarness, conversation: &str, specs: Value) -> Value {
    let id = create_plan(h, conversation, specs).await;
    let plan = h.api.get(&format!("/api/plans/{id}")).await;
    h.api
        .call(
            Method::POST,
            &format!("/api/plans/{id}/commands"),
            Some(json!({"action": "start", "commandId": format!("start-{id}"), "expectedVersion": plan["planVersion"]})),
        )
        .await;
    wait_terminal(h, &id).await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn plans_cover_their_specs_and_verify_them() {
    let mut evidence = Evidence(Vec::new());
    let home = tempfile::tempdir().expect("home");
    let h = ToolHarness::start(home.path(), |_| {}).await;
    let (a, conv_a) = h.create_project("Alpha").await;

    approve(&h, &a, &conv_a, LOGIN).await;

    // Admission refuses a Plan that does not match the approved revision.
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
                "plan",
                json!({"action": "create", "graph": graph(specs)}),
            )
            .await;
        evidence.record(&format!("refused.{case}"), json!(refused));
        assert!(refused.contains(expected), "{case}: {refused}");
    }
    let plans = h.api.get(&format!("/api/projects/{a}/plans")).await;
    assert_eq!(plans["items"].as_array().map(Vec::len), Some(0), "{plans}");

    // A failed Spec criterion raises Spec drift; repeats count.
    let bound = json!([{"slug": "login", "revision": 1, "outOfScope": ["AC-3"]}]);
    *h.llm.fail_criteria_with.lock().unwrap() = Some("AC-2".into());
    for run in 1..=2 {
        let plan = run_plan(&h, &conv_a, bound.clone()).await;
        evidence.record(&format!("drift.run{run}"), plan.clone());
        assert_eq!(plan["state"], "failed", "{plan}");
        let detail = h.api.get(&format!("/api/projects/{a}/specs/login")).await;
        assert_eq!(detail["drift"][0]["criterion"], "AC-2", "{detail}");
        assert_eq!(detail["drift"][0]["occurrences"], run);
    }
    let verifier = h
        .llm
        .plan_requests
        .lock()
        .unwrap()
        .iter()
        .rev()
        .find(|r| {
            r["instructions"]
                .as_str()
                .unwrap_or_default()
                .starts_with("Evaluate")
        })
        .cloned()
        .expect("verifier request");
    evidence.record("verifier.criteria", verifier["criteria"].clone());
    assert_eq!(
        verifier["criteria"],
        json!([
            "The login change ships",
            "Spec login r1: AC-1: sessions expire after 30 minutes of inactivity.",
            "Spec login r1: AC-2: five failed attempts lock the account."
        ])
    );

    *h.llm.fail_criteria_with.lock().unwrap() = None;
    let plan = run_plan(&h, &conv_a, bound).await;
    evidence.record("verified", plan.clone());
    assert_eq!(plan["state"], "completed", "{plan}");
    let plans = h.api.get(&format!("/api/projects/{a}/plans")).await;
    assert_eq!(plans["items"].as_array().map(Vec::len), Some(3), "{plans}");
    let specs = h.api.get(&format!("/api/projects/{a}/specs")).await;
    assert_eq!(specs["items"][0]["drift"], 2);

    write_evidence(
        "project_plan_specs",
        "plans_cover_their_specs_and_verify_them",
        &evidence,
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn scheduled_runs_bind_the_current_revision() {
    let mut evidence = Evidence(Vec::new());
    let home = tempfile::tempdir().expect("home");
    let h = ToolHarness::start(home.path(), |_| {}).await;
    let (a, conv_a) = h.create_project("Alpha").await;
    approve(&h, &a, &conv_a, LOGIN).await;

    let template = create_plan(
        &h,
        &conv_a,
        json!([{"slug": "login", "revision": 1, "outOfScope": ["AC-3"]}]),
    )
    .await;
    let mut jobs = Vec::new();
    for name in ["nightly login check", "weekly login check"] {
        let job = h
            .api
            .post(
                "/api/cron",
                json!({
                    "name": name,
                    "schedule": {"kind": "at", "run_at": "2099-01-01T00:00:00Z"},
                    "target": {"kind": "plan_run", "plan_id": template},
                }),
            )
            .await;
        jobs.push(job["id"].as_str().expect("cron job id").to_owned());
    }
    let (job, later) = (&jobs[0], &jobs[1]);

    // r2 rewords a criterion under the same ids: the copy binds r2 and verifies it.
    approve(&h, &a, &conv_a, &LOGIN.replace("30 minutes", "15 minutes")).await;
    let (status, run) = h
        .api
        .call(Method::POST, &format!("/api/cron/{job}/run"), None)
        .await;
    evidence.record("rebound.run", run.clone());
    assert_eq!(status, StatusCode::OK, "{run}");
    let scheduled = run["planId"].as_str().expect("scheduled plan").to_owned();
    let detail = h.api.get(&format!("/api/plans/{scheduled}")).await;
    evidence.record("rebound.plan", detail["graph"]["specs"].clone());
    assert_eq!(detail["graph"]["specs"][0]["revision"], 2, "{detail}");
    let plans = h.api.get(&format!("/api/projects/{a}/plans")).await;
    assert!(
        plans["items"]
            .as_array()
            .is_some_and(|items| items.iter().any(|p| p["planId"] == scheduled.as_str())),
        "{plans}"
    );
    let finished = wait_terminal(&h, &scheduled).await;
    evidence.record("rebound.finished", finished["state"].clone());
    assert_eq!(finished["state"], "completed", "{finished}");
    let verifier = h
        .llm
        .plan_requests
        .lock()
        .unwrap()
        .iter()
        .rev()
        .find(|r| {
            r["instructions"]
                .as_str()
                .unwrap_or_default()
                .starts_with("Evaluate")
        })
        .cloned()
        .expect("verifier request");
    evidence.record("rebound.verifier", verifier["criteria"].clone());
    assert!(
        verifier["criteria"].as_array().is_some_and(|c| c
            .iter()
            .any(|c| c == "Spec login r2: AC-1: sessions expire after 15 minutes of inactivity.")),
        "{verifier}"
    );

    // r3 adds a criterion the source Plan does not cover: the run fails naming it.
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

    write_evidence(
        "project_plan_specs_scheduled",
        "scheduled_runs_bind_the_current_revision",
        &evidence,
    );
}
