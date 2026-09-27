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
//! - a failed Spec criterion leaves no Spec drift Issue, or repeats do not count.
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

async fn run_plan(h: &ToolHarness, conversation: &str, specs: Value) -> Value {
    let created = h
        .tool(
            conversation,
            "plan",
            json!({"action": "create", "graph": graph(specs)}),
        )
        .await;
    let created: Value = serde_json::from_str(&created).unwrap_or_else(|_| panic!("{created}"));
    let id = created["planId"].as_str().expect("plan id").to_owned();
    let plan = h.api.get(&format!("/api/plans/{id}")).await;
    h.api
        .call(
            Method::POST,
            &format!("/api/plans/{id}/commands"),
            Some(json!({"action": "start", "commandId": format!("start-{id}"), "expectedVersion": plan["planVersion"]})),
        )
        .await;
    for _ in 0..400 {
        let plan = h.api.get(&format!("/api/plans/{id}")).await;
        if matches!(plan["state"].as_str(), Some("completed" | "failed")) {
            return plan;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("plan {id} did not finish");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn plans_cover_their_specs_and_verify_them() {
    let mut evidence = Evidence(Vec::new());
    let home = tempfile::tempdir().expect("home");
    let h = ToolHarness::start(home.path(), |_| {}).await;
    let (a, conv_a) = h.create_project("Alpha").await;

    h.tool(
        &conv_a,
        "spec",
        json!({"action": "draft", "slug": "login", "title": "Login", "content": LOGIN}),
    )
    .await;
    let submitted: Value = serde_json::from_str(
        &h.tool(
            &conv_a,
            "spec",
            json!({"action": "submit", "slug": "login"}),
        )
        .await,
    )
    .unwrap();
    let revision = submitted["revision"]["id"].as_str().unwrap();
    let (status, _) = h
        .api
        .call(
            Method::POST,
            &format!("/api/projects/{a}/specs/login/revisions/{revision}/decision"),
            Some(json!({"decision": "approve"})),
        )
        .await;
    assert_eq!(status, StatusCode::OK);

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

    let dir = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("project_plan_specs");
    std::fs::create_dir_all(&dir).expect("evidence dir");
    let manifest = json!({
        "test": "plans_cover_their_specs_and_verify_them",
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
            "cargo test -p rushdino-server --test it project_plan_specs:: -- --nocapture\n"
                .to_owned(),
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
